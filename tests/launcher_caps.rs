#![cfg(target_os = "linux")]
// ============================================================================
// The hard caps and the launch-end verdicts, through the REAL binary (Phase 28,
// plan 28-05; LNCH-03, LNCH-05 revocation half; D-12..D-16, D-23).
//
// `systemd-run`, `bwrap`, `systemctl` and `claude` are the fakes of
// `tests/launcher_support`, so this runs on any runner: it proves the launcher's
// decisions (what it denies, when it kills, how it labels a launch end), not the
// kernel's. The live L1-L5 runs against a real scope are the 28-09 harness.
//
// VERIFICATION writes are made with explicit mtimes 50 s apart (`File::set_modified`),
// so the Phase 27 coalescing window (45 s) never needs a real wait (RESEARCH §7).
// ============================================================================

#[path = "launcher_support/mod.rs"]
mod launcher_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat};

use gsd_meta_manager::driver::lock::run_lock_path;
use launcher_support::{
    wait_until, write_executable, Fixture, DEADLINE, RUN_ID, WELL_MANNERED_SCENARIO,
};

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A driver that starts, announces itself and then answers gate requests the test
/// drops into the recording directory: `gate_<n>.json` in, `gate_<n>.out` and
/// `gate_<n>.done` out. It never ends the run itself, so only a cap or a stop can.
const RELAY_SCENARIO: &str = r#"
driverctl log start --mode headless --loop-mode loop
touch "$FAKE_CLAUDE_DIR/started"
n=1
while true; do
  if [ -f "$FAKE_CLAUDE_DIR/gate_$n.json" ]; then
    driverctl hook < "$FAKE_CLAUDE_DIR/gate_$n.json" > "$FAKE_CLAUDE_DIR/gate_$n.out"
    touch "$FAKE_CLAUDE_DIR/gate_$n.done"
    n=$((n + 1))
  fi
  sleep 0.1
done
"#;

/// A gate payload as Claude Code sends it: a driver-level `Agent` dispatch.
fn gate_payload(prompt: &str) -> String {
    serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "session_id": "s1",
        "tool_input": {"prompt": prompt},
    })
    .to_string()
}

/// Ask the running driver (the relay scenario) to put `prompt` to the gate and
/// return what the hook printed. A driver that has ended will not answer any more,
/// so that ends the wait too.
fn ask_gate(fx: &Fixture, n: u32, prompt: &str) -> String {
    let rec = fx.rec_dir();
    // The relay takes the request as soon as the file exists: it must appear whole.
    let draft = rec.join(format!("gate_{n}.draft"));
    fs::write(&draft, gate_payload(prompt)).expect("gate request");
    fs::rename(&draft, rec.join(format!("gate_{n}.json"))).expect("hand over the gate request");
    let done = rec.join(format!("gate_{n}.done"));
    wait_until(DEADLINE, || done.exists() || !fx.any_driver_alive());
    assert!(
        done.exists(),
        "the driver never answered gate request {n}:\n{}",
        fx.log()
    );
    fs::read_to_string(rec.join(format!("gate_{n}.out"))).unwrap_or_default()
}

/// Write a `gaps_found` VERIFICATION.md for `phase` whose mtime is `round * 50` s
/// after a point in the past, with content that differs per round.
fn write_gaps(project: &Path, phase: u32, round: u32) {
    let dir = project.join(format!(".planning/phases/{phase:02}-x"));
    fs::create_dir_all(&dir).expect("phase dir");
    let path = dir.join(format!("{phase:02}-VERIFICATION.md"));
    fs::write(
        &path,
        format!("---\nstatus: gaps_found\n---\nround {round}\n"),
    )
    .expect("write VERIFICATION.md");
    let base = SystemTime::now() - Duration::from_secs(10_000);
    let mtime = base + Duration::from_secs(50 * u64::from(round));
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("reopen VERIFICATION.md")
        .set_modified(mtime)
        .expect("set the mtime");
}

/// Write gap round `round` of `phase` and wait until the launcher has logged it.
fn observe_gap_round(fx: &Fixture, phase: u32, round: u32) {
    write_gaps(fx.project(), phase, round);
    let want = format!("RUN | gap-observed | phase={phase} | count={round} |");
    assert!(
        wait_until(DEADLINE, || fx.log().contains(&want)),
        "round {round} of phase {phase} was never observed:\n{}",
        fx.log()
    );
}

/// Holds back every `systemctl stop` of a fixture until it is released.
struct HeldStop {
    marker: PathBuf,
}

impl HeldStop {
    /// Put a `systemctl` in front of the fixture's own one. A `stop` waits while the
    /// marker file exists; then, like every other verb at once, it runs the real shim
    /// (which finds its pid files next to itself). The marker goes with the fixture's
    /// scratch directory, so a failed test leaves no waiting stop behind.
    fn install(fx: &Fixture) -> Self {
        let shims = fx.shims();
        fs::rename(shims.join("systemctl"), shims.join("systemctl-real")).expect("move the shim");
        let marker = shims.join("hold-stop");
        fs::write(&marker, "").expect("hold the stop");
        write_executable(
            &shims,
            "systemctl",
            r#"#!/bin/sh
SHIMS=$(dirname "$0")
verb=$1
[ "$verb" = "--user" ] && verb=$2
if [ "$verb" = "stop" ]; then
  while [ -e "$SHIMS/hold-stop" ]; do sleep 0.1; done
fi
exec "$SHIMS/systemctl-real" "$@"
"#,
        );
        HeldStop { marker }
    }

    fn release(self) {
        fs::remove_file(&self.marker).expect("release the stop");
    }
}

/// Seconds as the wall-clock cap shows them: minutes with one decimal.
fn display_minutes(secs: f64) -> f64 {
    (secs / 60.0 * 10.0).round() / 10.0
}

/// A `state.json` as an earlier launch would have left it, with `key` at `value`.
fn seed_state(fx: &Fixture, key: &str, value: serde_json::Value) -> Vec<u8> {
    let mut state = serde_json::json!({
        "schema": 1,
        "run_id": RUN_ID,
        "project_root": fx.project(),
    });
    state[key] = value;
    let bytes = serde_json::to_vec(&state).expect("state.json");
    fs::write(fx.run_dir.join("state.json"), &bytes).expect("seed state.json");
    bytes
}

/// The state of a run that already used `secs` active seconds (the launcher-owned
/// `active_seconds` key).
fn seed_active_seconds(fx: &Fixture, secs: f64) -> Vec<u8> {
    seed_state(fx, "active_seconds", secs.into())
}

/// Nothing was written and nothing was started: no lock file, no log, `state.json` as
/// it was, no launcher state directory, no driver.
fn assert_nothing_started(fx: &Fixture, state_bytes: &[u8]) {
    assert!(!run_lock_path(&fx.run_dir).exists());
    assert!(!fx.run_dir.join("LOG.md").exists());
    assert_eq!(
        fs::read(fx.run_dir.join("state.json")).unwrap(),
        state_bytes
    );
    assert!(!fx.state_dir().exists(), "no launcher state directory");
    let shim = fx.shim_log();
    assert!(!shim.contains("systemd-run --user"), "{shim}");
    assert!(!shim.contains("claude -p"), "{shim}");
}

fn gap_lines(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains("RUN | gap-observed"))
        .collect()
}

fn cap_tripped_lines(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains("RUN | cap-tripped"))
        .collect()
}

#[test]
fn dispatch_cap_denies_the_fourth_dispatch() {
    let fx = Fixture::new();
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
for n in 1 2 3 4; do
  printf '%s' '{"hook_event_name":"PreToolUse","tool_name":"Agent","session_id":"s1","tool_input":{"prompt":"run phase 1"}}' | driverctl hook > "$FAKE_CLAUDE_DIR/hook_$n.txt"
done
driverctl log end --reason stop
printf '%s\n' '{"type":"result","subtype":"success"}'
"#,
    );

    let out = fx.launch(&["--cap-dispatches", "3"]);
    assert!(out.status.success(), "{}", stderr(&out));

    for n in 1..=3 {
        let printed = fx.recorded(&format!("hook_{n}.txt"));
        assert!(
            !printed.contains("LAUNCHER CAP"),
            "dispatch {n} is allowed: {printed}"
        );
    }
    let fourth = fx.recorded("hook_4.txt");
    assert!(
        fourth.contains("LAUNCHER CAP: dispatch cap reached (3/3)"),
        "{fourth}"
    );

    let log = fx.log();
    let denied: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("RUN | dispatch-denied"))
        .collect();
    assert_eq!(denied.len(), 1, "{log}");
    assert!(
        denied[0].contains("reason=dispatch cap reached (3/3)."),
        "{}",
        denied[0]
    );
    let state = fx.state_json();
    assert_eq!(state["denied_dispatches"], 1);
    assert_eq!(state["hook_dispatches"], 3);
    assert_eq!(state["caps"]["dispatches"]["used"], 3);
}

#[test]
fn a_zero_dispatch_cap_is_a_usage_error() {
    let fx = Fixture::new();
    fx.write_scenario(WELL_MANNERED_SCENARIO);
    let out = fx.launch(&["--cap-dispatches", "0"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("--cap-dispatches"),
        "{}",
        stderr(&out)
    );
    assert!(!run_lock_path(&fx.run_dir).exists());
}

#[test]
fn gap_cap_denies_at_limit_plus_one_and_kills_at_limit_plus_two() {
    let fx = Fixture::new();
    fx.write_scenario(RELAY_SCENARIO);
    let mut launcher = fx.spawn_launch(&["--cap-gap-rounds", "2", "--cap-dispatches", "50"]);
    fx.wait_for_driver(&mut launcher);

    // Three gap rounds: the count reaches L + 1 = 3.
    for round in 1..=3 {
        observe_gap_round(&fx, 1, round);
    }

    // At count 3 = L + 1 a dispatch naming phase 1 is denied; one naming phase 2 is not.
    let denied = ask_gate(&fx, 1, "/gsd-plan-phase 1 --gaps");
    assert!(
        denied.contains("LAUNCHER CAP: phase 1 has failed verification 3 times (gap-round cap 2)"),
        "{denied}"
    );
    let allowed = ask_gate(&fx, 2, "run phase 2 now");
    assert!(!allowed.contains("LAUNCHER CAP"), "{allowed}");
    assert!(
        cap_tripped_lines(&fx.log()).is_empty(),
        "no kill below L + 2:\n{}",
        fx.log()
    );

    // Rescanning the unchanged file adds no round (Phase 27 digest dedupe). A rescan
    // that changes nothing leaves no trace, so two rounds of phase 2 prove that it
    // ran: one scan reads every phase and judges them in path order in one call, so
    // the scan that logs a phase 2 round has judged the unchanged phase 1 file just
    // before. Two scans, because the second round is written after the first is
    // logged. Phase 2 stays below every limit (it would be denied at 3).
    observe_gap_round(&fx, 2, 1);
    observe_gap_round(&fx, 2, 2);
    let log = fx.log();
    let phase_1 = gap_lines(&log)
        .into_iter()
        .filter(|l| l.contains("| phase=1 |"))
        .count();
    assert_eq!(phase_1, 3, "{log}");
    assert_eq!(gap_lines(&log).len(), 5, "{log}");

    // The fourth round is L + 2: the whole scope is killed.
    write_gaps(fx.project(), 1, 4);
    let out = launcher
        .wait_with_output()
        .expect("the launcher ends after the kill");
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("ended status=stopped reason=launcher-cap:gap_rounds"),
        "{}",
        stdout(&out)
    );

    let log = fx.log();
    let tripped = cap_tripped_lines(&log);
    assert_eq!(tripped.len(), 1, "{log}");
    assert!(
        tripped[0]
            .ends_with("RUN | cap-tripped | cap=gap_rounds | used=4 | limit=2 | action=kill-scope"),
        "{}",
        tripped[0]
    );
    let denials: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("RUN | dispatch-denied"))
        .collect();
    assert_eq!(denials.len(), 1, "{log}");
    assert!(
        denials[0].contains("reason=phase 1 has failed verification 3 times (gap-round cap 2)"),
        "{}",
        denials[0]
    );
    assert!(
        fx.shim_log()
            .lines()
            .any(|l| l.starts_with("systemctl --user stop gsdmm-driver-r28-")),
        "the scope was stopped:\n{}",
        fx.shim_log()
    );
    assert!(!fx.any_driver_alive(), "no process of the scope survives");
    let state = fx.state_json();
    assert_eq!(state["status"], "stopped");
    assert_eq!(state["status_reason"], "launcher-cap:gap_rounds");
    // The cap-tripped line precedes the launch end (T-28-17).
    let trip_at = log.find("RUN | cap-tripped").expect("cap-tripped");
    let end_at = log.rfind("RUN | launch-end").expect("launch-end");
    assert!(trip_at < end_at, "{log}");
}

#[test]
fn wall_clock_cap_kills_the_scope() {
    let fx = Fixture::new();
    // The sleep outlasts every deadline here: only the cap can end the run.
    fx.write_scenario(
        "driverctl log start --mode headless --loop-mode loop\n\
         touch \"$FAKE_CLAUDE_DIR/started\"\n\
         sleep 600\n",
    );

    // 0.05 min = 3 s of active wall clock.
    let out = fx.launch(&["--cap-minutes", "0.05"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("ended status=stopped reason=launcher-cap:wall_clock_min"),
        "{}",
        stdout(&out)
    );

    let log = fx.log();
    let tripped = cap_tripped_lines(&log);
    assert_eq!(tripped.len(), 1, "{log}");
    let used_at_trip: f64 = tripped[0]
        .split_once("cap=wall_clock_min | used=")
        .and_then(|(_, rest)| rest.strip_suffix(" | limit=0.05 | action=kill-scope"))
        .and_then(|used| used.parse().ok())
        .unwrap_or_else(|| panic!("{}", tripped[0]));
    let state = fx.state_json();
    assert_eq!(state["status"], "stopped");
    assert_eq!(state["status_reason"], "launcher-cap:wall_clock_min");
    let active = state["active_seconds"].as_f64().expect("active_seconds");
    assert!(
        (3.0..30.0).contains(&active),
        "the run was killed soon after its 3 s: {active}"
    );
    // Measured against the recorded seconds, not against a fast machine: the record
    // is written once more after the scope stop, so it is never below the value at
    // the trip. For a run under 9 s both are exactly 0.1.
    let used = display_minutes(active);
    assert_eq!(state["caps"]["wall_clock_min"]["used"], used);
    assert!(
        (0.1..=used).contains(&used_at_trip),
        "used at the trip is between 0.1 and the final {used}: {}",
        tripped[0]
    );

    // D-13: ceil(3.0) + 300 as the systemd backstop.
    let unit_line = fx
        .shim_log()
        .lines()
        .find(|l| l.starts_with("systemd-run --user"))
        .map(str::to_owned)
        .expect("a systemd-run line");
    assert!(
        unit_line.contains("-p RuntimeMaxSec=303 "),
        "RuntimeMaxSec is ceil(remaining) + 300: {unit_line}"
    );
    assert!(!fx.any_driver_alive());
}

#[test]
fn runtime_max_sec_counts_the_active_seconds_the_run_already_used() {
    let fx = Fixture::new();
    // 10 min cap, 590.5 s already used: 9.5 s left -> ceil = 10, + 300.
    seed_active_seconds(&fx, 590.5);
    fx.write_scenario(launcher_support::WELL_MANNERED_SCENARIO);
    let out = fx.launch(&["--cap-minutes", "10"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let unit_line = fx
        .shim_log()
        .lines()
        .find(|l| l.starts_with("systemd-run --user"))
        .map(str::to_owned)
        .expect("a systemd-run line");
    assert!(unit_line.contains("-p RuntimeMaxSec=310 "), "{unit_line}");
    // The launch's own seconds are added to the earlier ones and persisted.
    let active = fx.state_json()["active_seconds"].as_f64().unwrap();
    assert!(active >= 590.5, "{active}");
}

#[test]
fn exhausted_wall_clock_refuses_the_launch() {
    let fx = Fixture::new();
    let state_bytes = seed_active_seconds(&fx, 700.0);
    fx.write_scenario(launcher_support::WELL_MANNERED_SCENARIO);

    // 10 min = 600 s, 700 s used.
    let out = fx.launch(&["--cap-minutes", "10"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("cap exhausted"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("raise --cap-minutes"),
        "{}",
        stderr(&out)
    );
    assert_nothing_started(&fx, &state_bytes);

    // Exactly at the cap is also nothing left (remaining <= 0) ...
    seed_active_seconds(&fx, 600.0);
    let at_cap = fx.launch(&["--cap-minutes", "10"]);
    assert_eq!(at_cap.status.code(), Some(1), "{}", stderr(&at_cap));
    // ... and a raised cap launches again.
    seed_active_seconds(&fx, 700.0);
    let raised = fx.launch(&["--cap-minutes", "20"]);
    assert!(raised.status.success(), "{}", stderr(&raised));
}

#[test]
fn a_used_up_dispatch_cap_refuses_the_launch() {
    let fx = Fixture::new();
    let state_bytes = seed_state(&fx, "hook_dispatches", 10.into());
    fx.write_scenario(WELL_MANNERED_SCENARIO);

    // The default cap is 10.
    let out = fx.launch(&[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("cap exhausted"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("raise --cap-dispatches"),
        "{}",
        stderr(&out)
    );
    assert_nothing_started(&fx, &state_bytes);

    let raised = fx.launch(&["--cap-dispatches", "11"]);
    assert!(raised.status.success(), "{}", stderr(&raised));
}

/// The refusal comes from the command itself, so it reaches the caller's terminal and
/// leaves no state directory of a detached launcher behind.
#[test]
fn a_used_up_cap_refuses_a_detached_launch_before_it_detaches() {
    let fx = Fixture::new();
    let state_bytes = seed_state(&fx, "hook_dispatches", 10.into());
    fx.write_scenario(WELL_MANNERED_SCENARIO);

    // No `--foreground`: the launcher would detach. The default cap is 10.
    let out = fx
        .launch_command_raw(launcher_support::ALIAS, RUN_ID, &[])
        .output()
        .expect("spawn driver launch");
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("cap exhausted"), "{}", stderr(&out));
    assert_nothing_started(&fx, &state_bytes);
}

/// An item left running needs its recovery decision, and then nothing is open: the driver
/// has work to do without a dispatch.
#[test]
fn a_run_that_only_needs_closing_is_closed_at_its_dispatch_cap() {
    let fx = Fixture::new();
    let state = serde_json::json!({
        "schema": 1,
        "run_id": RUN_ID,
        "project_root": fx.project(),
        "status": "running",
        "launches": 1,
        "hook_dispatches": 3,
        "items": {"I-01": {"state": "running"}, "I-02": {"state": "done"}},
    });
    fs::write(fx.run_dir.join("state.json"), state.to_string()).expect("seed state.json");
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
driverctl log recovered --item I-01 --action done --reason "it was finished"
driverctl log status --item I-01 --state done --outcome ok
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#,
    );

    let out = fx.launch(&["--cap-dispatches", "3"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let state = fx.state_json();
    assert_eq!(state["launches"], 2, "{state}");
    assert_eq!(state["status"], "done", "{}", fx.log());
    assert_eq!(state["items"]["I-01"]["state"], "done", "{state}");
    assert_eq!(state["hook_dispatches"], 3, "{state}");
}

/// A fresh-per-item driver that uses one dispatch on I-01, settles `$SETTLED` and ends
/// its context; a second one only ends the run.
fn one_item_scenario(settled: &[&str]) -> String {
    let settle: String = settled
        .iter()
        .map(|id| format!("  driverctl log status --item {id} --state done --outcome ok\n"))
        .collect();
    format!(
        r#"
driverctl log start --mode headless --loop-mode fresh-per-item
if [ ! -e "$FAKE_CLAUDE_DIR/first" ]; then
  touch "$FAKE_CLAUDE_DIR/first"
  printf '%s' '{}' | driverctl hook > "$FAKE_CLAUDE_DIR/hook.txt"
{settle}  driverctl log end --reason fresh-exit
else
  driverctl log end --reason all-done
fi
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#,
        gate_payload("run phase 1")
    )
}

#[test]
fn a_fresh_exit_with_no_dispatch_left_starts_no_further_session() {
    let fx = Fixture::new();
    fx.write_scenario(&one_item_scenario(&["I-01"]));
    let out = fx.launch(&["--loop-mode", "fresh-per-item", "--cap-dispatches", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));

    // I-02 is open and could never be dispatched.
    let log = fx.log();
    assert_eq!(launch_lines(&log), 1, "{log}");
    let tripped = cap_tripped_lines(&log);
    assert_eq!(tripped.len(), 1, "{log}");
    assert!(
        tripped[0].contains("cap=dispatches | used=1 | limit=1"),
        "{}",
        tripped[0]
    );
    let state = fx.state_json();
    assert_eq!(state["status"], "stopped");
    assert_eq!(state["status_reason"], "launcher-cap:dispatches");
}

#[test]
fn a_fresh_exit_with_no_dispatch_left_lets_a_finished_run_end_as_done() {
    let fx = Fixture::new();
    fx.write_scenario(&one_item_scenario(&["I-01", "I-02"]));
    let out = fx.launch(&["--loop-mode", "fresh-per-item", "--cap-dispatches", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let log = fx.log();
    assert_eq!(launch_lines(&log), 2, "{log}");
    assert!(cap_tripped_lines(&log).is_empty(), "{log}");
    assert_eq!(fx.state_json()["status"], "done", "{log}");
}

#[test]
fn a_tripped_run_denies_every_later_dispatch_before_the_scope_has_exited() {
    let fx = Fixture::new();
    // The scope stop is held until the gate has answered, so the run is alive (and
    // answering) after `cap-tripped` is recorded, and it does not matter whether the
    // 3 s cap trips before or after the driver is up. The limit left is the
    // launcher's own 60 s for the stop. Once released, the stop meets a driver that
    // ignores SIGTERM.
    let held = HeldStop::install(&fx);
    fx.write_scenario(&format!("trap '' TERM\n{RELAY_SCENARIO}"));
    let mut launcher = fx.spawn_launch(&["--cap-minutes", "0.05", "--cap-dispatches", "50"]);
    fx.wait_for_driver(&mut launcher);
    assert!(
        wait_until(DEADLINE, || !cap_tripped_lines(&fx.log()).is_empty()),
        "the wall clock never tripped:\n{}",
        fx.log()
    );

    let printed = ask_gate(&fx, 1, "any dispatch at all");
    assert!(
        printed.contains("LAUNCHER CAP: run stopped by launcher cap wall_clock_min"),
        "{printed}"
    );
    held.release();

    let out = launcher.wait_with_output().expect("the launcher ends");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(cap_tripped_lines(&fx.log()).len(), 1, "{}", fx.log());
    assert_eq!(
        fx.state_json()["status_reason"],
        "launcher-cap:wall_clock_min"
    );
}

// ---------------------------------------------------------------- launch-end verdicts

fn epoch_now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_secs(),
    )
    .expect("fits")
}

fn launch_lines(log: &str) -> usize {
    log.lines().filter(|l| l.contains("RUN | launch |")).count()
}

/// The host `~/.claude/.credentials.json` the host-token path reads, expiring in
/// `expires_in_s` seconds. The refresh token is a decoy no code may ever read.
fn write_host_credentials(fx: &Fixture, access: &str, expires_in_s: i64) {
    write_credentials_at(&fx.home().join(".claude"), access, expires_in_s);
}

/// `<dir>/.credentials.json` as [`write_host_credentials`] writes it, for any
/// Claude root (`$CLAUDE_CONFIG_DIR` included).
fn write_credentials_at(dir: &Path, access: &str, expires_in_s: i64) {
    fs::create_dir_all(dir).expect("host claude dir");
    fs::write(
        dir.join(".credentials.json"),
        serde_json::json!({"claudeAiOauth": {
            "accessToken": access,
            "refreshToken": "rt-decoy-must-never-appear",
            "expiresAt": (epoch_now() + expires_in_s) * 1000,
        }})
        .to_string(),
    )
    .expect("host credentials");
}

/// A driver that records the token it was given, rewrites the host credentials the
/// way a host refresh would (`at-host-<n+1>`, valid for `next_expiry_s` more
/// seconds) and ends with an authentication-failure result.
fn revoked_scenario(next_expiry_s: i64) -> String {
    revoked_scenario_writing(next_expiry_s, "$HOME/.claude/.credentials.json")
}

/// [`revoked_scenario`] writing the rotated token to `creds_file` (shell text).
fn revoked_scenario_writing(next_expiry_s: i64, creds_file: &str) -> String {
    format!(
        r#"
n=$(cat "$FAKE_CLAUDE_DIR/count" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "$FAKE_CLAUDE_DIR/count"
printf '%s\n' "$CLAUDE_CODE_OAUTH_TOKEN" >> "$FAKE_CLAUDE_DIR/tokens.txt"
exp=$((($(date +%s) + {next_expiry_s}) * 1000))
printf '{{"claudeAiOauth":{{"accessToken":"at-host-%s","refreshToken":"rt-decoy-must-never-appear","expiresAt":%s}}}}' "$((n + 1))" "$exp" > "{creds_file}"
printf '%s\n' '{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth token revoked"}}'
exit 1
"#
    )
}

#[test]
fn rate_limited_launch_parks_without_retry() {
    let fx = Fixture::new();
    let reset = epoch_now() + 3600;
    fx.write_scenario(&format!(
        r#"
driverctl log start --mode headless --loop-mode loop
printf '%s\n' '{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour","resetsAt":{reset}}}}}'
printf '%s\n' '{{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"api_error","result":"usage limit reached"}}'
exit 1
"#
    ));

    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));

    let resets_at = DateTime::from_timestamp(reset, 0)
        .expect("a timestamp")
        .to_rfc3339_opts(SecondsFormat::Secs, true);
    let want = format!("rate-limit: window=five_hour resets_at={resets_at}");
    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(state["status_reason"], want.as_str());
    assert!(
        stdout(&out).contains(&format!("ended status=parked reason={want}")),
        "{}",
        stdout(&out)
    );
    let log = fx.log();
    assert_eq!(launch_lines(&log), 1, "a parked run is not retried:\n{log}");
    assert!(
        log.contains(&format!("RUN | launch-end | status=parked | reason={want}")),
        "{log}"
    );
    assert!(!log.contains("auth-relaunch"), "{log}");
}

#[test]
fn a_terminal_reason_naming_a_rate_limit_parks_with_an_unknown_window() {
    let fx = Fixture::new();
    fx.write_scenario(
        r#"
printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"api_error: rate_limit","result":"x"}'
exit 1
"#,
    );
    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(
        state["status_reason"],
        "rate-limit: window=unknown resets_at=unknown"
    );
}

#[test]
fn an_allowed_quota_event_does_not_park_a_crash() {
    let fx = Fixture::new();
    fx.write_scenario(
        r#"
printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","resetsAt":1900000000}}'
exit 1
"#,
    );
    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fx.state_json()["status"], "crashed");
}

#[test]
fn revoked_host_token_relaunches_twice_then_parks() {
    let fx = Fixture::new();
    fx.write_token(None);
    write_host_credentials(&fx, "at-host-1", 3600);
    fx.write_scenario(&revoked_scenario(3600));

    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));

    let log = fx.log();
    assert!(
        log.contains("RUN | auth-relaunch | attempt=1 | source=host"),
        "{log}"
    );
    assert!(
        log.contains("RUN | auth-relaunch | attempt=2 | source=host"),
        "{log}"
    );
    assert!(!log.contains("attempt=3"), "{log}");
    assert_eq!(launch_lines(&log), 3, "{log}");
    let state = fx.state_json();
    assert_eq!(state["status"], "parked", "never crashed:\n{log}");
    assert_eq!(
        state["status_reason"],
        "auth: host token rejected after 2 relaunches"
    );
    assert_eq!(state["auth_relaunches"], 2);
    assert_eq!(state["launches"], 3);

    // 28.1 D-04: a sandboxed driver holds the dummy token on every launch; the
    // host token each launch's egress server uses is the launcher's alone ...
    let dummy = gsd_meta_manager::launcher::sandbox::DUMMY_OAUTH_TOKEN;
    assert_eq!(
        fx.recorded("tokens.txt"),
        format!("{dummy}\n{dummy}\n{dummy}\n")
    );
    // ... and neither it nor the refresh token reached any record.
    for secret in ["at-host", "rt-decoy"] {
        assert!(!log.contains(secret), "{log}");
        assert!(!fx.run_file("state.json").contains(secret));
        assert!(!fx.run_file("DIRECTION.md").contains(secret));
    }
    assert!(!fx.any_driver_alive());
}

#[test]
fn an_unsandboxed_relaunch_re_reads_the_hosts_current_access_token() {
    // The degraded posture (D-27) keeps the real token in the driver's
    // environment, so the re-read of the host's CURRENT token on each auth
    // relaunch (D-23) is observable there.
    let fx = Fixture::new();
    fx.write_token(None);
    write_host_credentials(&fx, "at-host-1", 3600);
    fx.write_scenario(&revoked_scenario(3600));

    let out = fx.launch(&["--unsandboxed"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(launch_lines(&fx.log()), 3, "{}", fx.log());
    assert_eq!(
        fx.recorded("tokens.txt"),
        "at-host-1\nat-host-2\nat-host-3\n"
    );
}

#[test]
fn an_unsandboxed_launch_takes_the_host_token_from_claude_config_dir() {
    // quick 261113-dck: the host-token fallback, the auth relaunch re-read and the
    // egress provider follow `$CLAUDE_CONFIG_DIR`, never the decoy in `~/.claude`.
    let fx = Fixture::new();
    fx.write_token(None);
    let profile = fx.home().join(".local/share/claude-profiles/work");
    write_credentials_at(&profile, "at-host-1", 3600);
    write_credentials_at(&fx.home().join(".claude"), "at-decoy-default", 3600);
    fx.write_scenario(&revoked_scenario_writing(
        3600,
        &profile.join(".credentials.json").display().to_string(),
    ));

    let out = fx
        .launch_command(RUN_ID, &["--unsandboxed"])
        .env("CLAUDE_CONFIG_DIR", &profile)
        .output()
        .expect("the binary is built and spawnable");
    assert!(out.status.success(), "{}", stderr(&out));
    let log = fx.log();
    assert_eq!(launch_lines(&log), 3, "{log}");
    assert_eq!(
        fx.recorded("tokens.txt"),
        "at-host-1\nat-host-2\nat-host-3\n"
    );
    assert!(!fx.recorded("tokens.txt").contains("at-decoy"));
    assert!(!log.contains("at-decoy"), "{log}");
}

#[test]
fn an_unsandboxed_launch_seeds_from_claude_config_dir() {
    // quick 261113-dck: the per-run config links and settings come from
    // `$CLAUDE_CONFIG_DIR`, not from `~/.claude`.
    let fx = Fixture::new();
    let profile = fx.home().join(".local/share/claude-profiles/work");
    fs::create_dir_all(profile.join("agents")).expect("profile agents");
    fs::write(profile.join("settings.json"), r#"{"gsdmmProbe":"profile"}"#).expect("settings");
    let default = fx.home().join(".claude");
    fs::create_dir_all(&default).expect("default root");
    fs::write(default.join("settings.json"), r#"{"gsdmmProbe":"default"}"#).expect("settings");
    fx.write_scenario(WELL_MANNERED_SCENARIO);

    let out = fx
        .launch_command(RUN_ID, &["--unsandboxed"])
        .env("CLAUDE_CONFIG_DIR", &profile)
        .output()
        .expect("the binary is built and spawnable");
    assert!(out.status.success(), "{}", stderr(&out));

    let cfg = fx.config_dir();
    assert_eq!(
        fs::read_link(cfg.join("agents")).expect("agents is a link"),
        profile.join("agents")
    );
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(cfg.join("settings.json")).expect("settings.json"))
            .expect("json");
    assert_eq!(settings["gsdmmProbe"], "profile", "{settings}");
}

#[test]
fn a_host_token_about_to_expire_is_not_relaunched_with() {
    let fx = Fixture::new();
    fx.write_token(None);
    write_host_credentials(&fx, "at-host-1", 3600);
    // The "refreshed" host token has 60 s left: under the 5 minute floor.
    fx.write_scenario(&revoked_scenario(60));

    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(
        state["status_reason"],
        "auth: host token has expired or expires within 5 minutes; refresh the host login"
    );
    assert_eq!(launch_lines(&fx.log()), 1, "{}", fx.log());
}

#[test]
fn revoked_stored_token_parks_without_relaunch() {
    let fx = Fixture::new();
    // The default fixture stores a token; the same scenario rewrites the host file
    // too, which a stored-token run must ignore.
    write_host_credentials(&fx, "at-host-1", 3600);
    fx.write_scenario(&revoked_scenario(3600));

    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));

    let log = fx.log();
    assert_eq!(launch_lines(&log), 1, "{log}");
    assert!(!log.contains("auth-relaunch"), "{log}");
    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(
        state["status_reason"],
        "auth: stored token rejected \u{2014} rerun driver auth setup"
    );
    // The stored token is the egress server's; the sandboxed driver holds the dummy.
    assert_eq!(
        fx.recorded("tokens.txt"),
        format!(
            "{}\n",
            gsd_meta_manager::launcher::sandbox::DUMMY_OAUTH_TOKEN
        )
    );
}

#[test]
fn clean_exit_with_unreported_dispatch_is_stalled() {
    let fx = Fixture::new();
    // run1b-shaped: the driver dispatches a worker, never sees its report, ends its
    // turn cleanly with a successful result.
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
driverctl log dispatched --item I-01 --step plan
printf '%s\n' '{"type":"result","subtype":"success"}'
exit 0
"#,
    );
    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let state = fx.state_json();
    assert_eq!(state["status"], "stalled");
    let reason = state["status_reason"].as_str().expect("a reason");
    assert!(
        reason.contains("I-01") && reason.contains("not a crash"),
        "{reason}"
    );
    assert_eq!(launch_lines(&fx.log()), 1);
}

#[test]
fn a_dying_driver_without_run_end_is_crashed() {
    let fx = Fixture::new();
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
exit 3
"#,
    );
    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let state = fx.state_json();
    assert_eq!(state["status"], "crashed");
    assert_eq!(state["status_reason"], "driver exited rc=3 without RUN end");
}

#[test]
fn a_fresh_exit_relaunches_and_a_user_stop_still_beats_it() {
    let fx = Fixture::new();
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode fresh-per-item
n=$(cat "$FAKE_CLAUDE_DIR/count" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "$FAKE_CLAUDE_DIR/count"
if [ "$n" -lt 2 ]; then
  driverctl log end --reason fresh-exit
  printf '%s\n' '{"type":"result","subtype":"success"}'
  exit 0
fi
touch "$FAKE_CLAUDE_DIR/started"
sleep 600
"#,
    );
    let mut launcher = fx.spawn_launch(&["--loop-mode", "fresh-per-item"]);
    // Only the second launch announces itself.
    fx.wait_for_driver(&mut launcher);
    assert_eq!(launch_lines(&fx.log()), 2, "{}", fx.log());
    let stop = fx
        .stop_command(RUN_ID, &[])
        .output()
        .expect("spawn driver stop");
    assert!(stop.status.success(), "{}", stderr(&stop));
    let out = launcher.wait_with_output().expect("the launcher ends");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fx.state_json()["status_reason"], "stop:user");
}

/// RESEARCH A1 (the offline gate for plan 29-07's H3/H4): a `status: gaps_found`
/// VERIFICATION.md that exists BEFORE the launch is not baseline. The launcher's
/// per-tick scan counts it on the first tick, so `gap-observed | phase=1 | count=1`
/// is in LOG.md before a driver that waits for it sends its first hook. A harness
/// that wants a gap round counted therefore pre-writes the file; one that wants a
/// clean count must not leave a stale `gaps_found` file in the project.
#[test]
fn a_gaps_found_file_present_at_launch_is_counted_on_the_first_tick() {
    let fx = Fixture::new();
    write_gaps(fx.project(), 1, 1);
    let log_path = fx.run_dir.join("LOG.md");
    // 1200 rounds of 0.1 s: as long as `DEADLINE`, and only to end a hang.
    fx.write_scenario(&format!(
        r#"
D="$FAKE_CLAUDE_DIR"
driverctl log start --mode headless --loop-mode loop
seen=no
i=0
while [ "$i" -lt 1200 ]; do
  if grep -q 'RUN | gap-observed' '{log}'; then seen=yes; break; fi
  sleep 0.1
  i=$((i + 1))
done
echo "$seen" > "$D/gap_seen_before_hook"
printf '%s' '{{"hook_event_name":"PreToolUse","tool_name":"Agent","session_id":"s1","tool_input":{{"prompt":"run phase 1"}}}}' | driverctl hook > "$D/hook_out.txt"
driverctl log end --reason stop
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#,
        log = log_path.display()
    ));
    let out = fx.launch(&[]);
    assert!(out.status.success(), "{}", stderr(&out));

    assert_eq!(
        fx.recorded("gap_seen_before_hook").trim(),
        "yes",
        "the pre-existing gaps_found file was not counted before the first hook:\n{}",
        fx.log()
    );
    let log = fx.log();
    let want = "RUN | gap-observed | phase=1 | count=1 |";
    assert_eq!(gap_lines(&log).len(), 1, "{log}");
    assert!(
        log.contains(want),
        "no `{want}` for the file present at launch:\n{log}"
    );
}
