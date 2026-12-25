#![cfg(unix)]
// ============================================================================
// CI-safe proofs about the Phase 29 live acceptance harness (plan 29-07, D-19,
// D-23, D-24, D-25): `scripts/prompt-acceptance.sh`. None of these starts
// claude, systemd or the network: the script's offline `selftest`, its
// pre-spend refusals (consent, pre-registration, ceiling), the committed
// evidence tree's privacy and ledger invariants, and one zero-spend REHEARSAL
// per case through the real `driver new`, `driver check` and `driver launch`
// against fake tools.
//
// The paid cases themselves (`run h1` ... `run o1`) are operator-run by plan
// 29-08 and never part of `cargo test`. The two `#[ignore]` entries below only
// CALL the harness, so even `cargo test -- --ignored` stays behind the consent,
// pre-registration and ledger gates (RESEARCH anti-pattern: no Rust test
// spends directly).
//
// The refusal proofs put FAKE `claude`, `systemctl`, `systemd-run`, `bwrap`,
// `curl` that record a hit and exit 99 first on PATH, so a harness path that
// reached any of them would fail the test instead of spending. The rehearsal
// uses a DIFFERENT set of fakes (pass-through shims and a claude that prints a
// zero-cost result line) and an evidence root away from the committed tree.
// ============================================================================

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

mod common;

const PHASE: &str = "29-master-prompt-run-templates";
const PHASE_28: &str = "28-sandboxed-driver-launcher";

/// The cases whose refusals are proven below.
const CASES: [&str; 5] = ["h1", "h2", "h3", "h4", "o1"];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok()
}

/// Why the planning tree the harness reads is absent, if it is: `Cargo.toml` excludes
/// `.planning/` from the published crate and `gsd-pr-branch` filters it out. Those
/// checkouts cannot run these proofs and say so. Any other checkout has the evidence,
/// so a folder missing inside `.planning/` fails the test.
fn planning_skip_reason() -> Option<String> {
    common::planning_skip_reason(
        &repo(),
        &[PHASE, PHASE_28],
        &[
            "002-launcher-caps-and-tool-frontmatter",
            "003-divergent-gap-loop-validation",
        ],
    )
}

/// The committed evidence tree. Only for a test that has passed `skip_reason`.
fn acceptance_dir() -> PathBuf {
    common::phase_dir(&repo(), PHASE)
        .expect(".planning/ is in this checkout")
        .join("acceptance")
}

/// Why this host cannot run the harness' bash, if it cannot.
fn skip_reason() -> Option<String> {
    if let Some(reason) = planning_skip_reason() {
        return Some(reason);
    }
    for tool in ["bash", "python3", "git"] {
        if !have(tool) {
            // On CI a missing tool must not turn this whole file into a vacuous green.
            assert!(
                std::env::var_os("CI").is_none(),
                "{tool} is not runnable on a CI host; these proofs cannot run"
            );
            return Some(format!("{tool} is not runnable here"));
        }
    }
    None
}

struct Trap {
    dir: TempDir,
}

impl Trap {
    fn new() -> Trap {
        let dir = TempDir::new().expect("tempdir");
        for tool in [
            "claude",
            "systemctl",
            "systemd-run",
            "bwrap",
            "curl",
            "wget",
            "ssh",
        ] {
            let path = dir.path().join(tool);
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\necho \"$0 $*\" >> '{}/HIT'\nexit 99\n",
                    dir.path().display()
                ),
            )
            .expect("write a trap tool");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        Trap { dir }
    }

    fn hits(&self) -> String {
        fs::read_to_string(self.dir.path().join("HIT")).unwrap_or_default()
    }

    fn script(&self, args: &[&str], envs: &[(&str, &str)]) -> Output {
        self.run_script(&repo().join("scripts/prompt-acceptance.sh"), args, envs)
    }

    fn run_script(&self, script: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
        let path = format!(
            "{}:{}",
            self.dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = Command::new("bash");
        cmd.arg(script)
            .args(args)
            .env("PATH", path)
            .current_dir(repo())
            .stdin(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        cmd.output().expect("run the harness")
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A consent file that approves everything up to the phase ceiling.
fn write_consent(dir: &Path, ceiling: &str) {
    fs::write(
        dir.join("consent.txt"),
        format!("approved_ceiling_usd={ceiling}\napproved_cases=h1 h2 h3 h4 o1\n"),
    )
    .expect("write a consent file");
}

#[test]
fn the_harness_selftest_passes_offline() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let out = trap.script(&["selftest"], &[]);
    assert!(
        out.status.success(),
        "selftest failed ({}):\n{}",
        out.status,
        text(&out)
    );
    assert!(text(&out).contains("prompt-acceptance selftest OK"));
    assert_eq!(
        trap.hits(),
        "",
        "the selftest reached claude, systemd or the network"
    );
}

/// `check` rederives the recorded verdict of every committed case from its evidence.
#[test]
fn check_gives_the_recorded_verdict_of_every_committed_case() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    for (case, code, result) in [
        ("h1", 0, "RESULT PASS"),
        ("h2", 1, "RESULT FAIL"),
        ("h3", 0, "RESULT PASS"),
        ("h4", 0, "RESULT PASS"),
        ("o1", 0, "RESULT ADJUST"),
    ] {
        let out = trap.script(&["check", case], &[]);
        assert_eq!(out.status.code(), Some(code), "{case}: {}", text(&out));
        assert!(text(&out).contains(result), "{case}: {}", text(&out));
    }
    assert_eq!(
        trap.hits(),
        "",
        "check reached claude, systemd or the network"
    );
}

/// A paid case is not run over the evidence committed for it.
#[test]
fn the_committed_evidence_is_never_spent_over() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let out = trap.script(&["run", "h1"], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("already holds evidence"),
        "{}",
        text(&out)
    );
    assert_eq!(trap.hits(), "");
}

/// The evidence is found where it stands now and where a milestone archive puts it,
/// and a missing folder is an error rather than an empty result.
#[test]
fn the_evidence_is_found_before_and_after_a_milestone_archive() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let tree = TempDir::new().expect("tempdir");
    common::copy_tree(&repo().join("scripts"), &tree.path().join("scripts"));
    let trap = Trap::new();
    let script = tree.path().join("scripts/prompt-acceptance.sh");
    let check = || trap.run_script(&script, &["check", "h1"], &[]);
    // This script takes its helpers from the other one, which looks for its own phase.
    fs::create_dir_all(tree.path().join(".planning/phases").join(PHASE_28)).expect("mkdir");
    let out = check();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(PHASE),
        "stderr does not name the folder: {}",
        text(&out)
    );

    let evidence = acceptance_dir().join("h1");
    let archived = tree
        .path()
        .join(".planning/milestones/vX-phases")
        .join(PHASE);
    common::copy_tree(&evidence, &archived.join("acceptance/h1"));
    let out = check();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(text(&out).contains("RESULT PASS"), "{}", text(&out));

    // The current folder wins: with an empty one there, the archived evidence is not read.
    let current = tree.path().join(".planning/phases").join(PHASE);
    fs::create_dir_all(&current).expect("create the current phase folder");
    let out = check();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("missing LOG.md"), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn the_phase_28_harness_still_runs_its_own_selftest_when_executed() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let out = Command::new("bash")
        .arg(repo().join("scripts/launcher-acceptance.sh"))
        .arg("selftest")
        .current_dir(repo())
        .stdin(Stdio::null())
        .output()
        .expect("run the Phase 28 harness");
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("launcher-acceptance selftest OK"));
}

#[test]
fn run_is_refused_with_exit_10_without_consent() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    for case in CASES {
        let trap = Trap::new();
        let acc = TempDir::new().expect("tempdir");
        let out = trap.script(
            &["run", case],
            &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
        );
        assert_eq!(out.status.code(), Some(10), "{case}: {}", text(&out));
        assert!(text(&out).contains("no cost consent"), "{case}");
        assert_eq!(trap.hits(), "", "{case}");
    }
}

#[test]
fn run_is_refused_when_the_consent_does_not_cover_the_case() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    fs::write(
        acc.path().join("consent.txt"),
        "approved_ceiling_usd=25\napproved_cases=h2 h3\n",
    )
    .expect("write consent");
    let out = trap.script(
        &["run", "h1"],
        &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(10), "{}", text(&out));
    assert!(text(&out).contains("does not approve case h1"));
    assert_eq!(trap.hits(), "");
}

#[test]
fn run_is_refused_with_exit_9_without_a_preregistered_rubric() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    for case in CASES {
        let trap = Trap::new();
        let acc = TempDir::new().expect("tempdir");
        write_consent(acc.path(), "25");
        let out = trap.script(
            &["run", case],
            &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
        );
        assert_eq!(out.status.code(), Some(9), "{case}: {}", text(&out));
        assert!(text(&out).contains("not pre-registered"), "{case}");
        assert_eq!(trap.hits(), "", "{case}");
    }
}

#[test]
fn a_campaign_ceiling_above_twenty_five_is_refused_before_anything_else() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    let out = trap.script(
        &["run", "h1"],
        &[
            ("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8")),
            ("CAMPAIGN_CEILING_USD", "26"),
        ],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn a_launch_that_could_pass_the_ceiling_is_refused_with_exit_8() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    for case in CASES {
        // ledger 24.99 + any case budget (0.15 at least) > the approved 25
        let trap = Trap::new();
        let acc = TempDir::new().expect("tempdir");
        write_consent(acc.path(), "25");
        fs::write(
            acc.path().join("campaign.txt"),
            "2026-10-20T00:00:00Z o1 1 24.9900 killed-full-budget\n",
        )
        .expect("write a ledger");
        let out = trap.script(
            &["run", case],
            &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
        );
        assert_eq!(out.status.code(), Some(8), "{case}: {}", text(&out));
        assert_eq!(trap.hits(), "", "{case}");
    }
    // a lower approved ceiling binds even when the ledger is far under 25
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    write_consent(acc.path(), "1");
    fs::write(
        acc.path().join("campaign.txt"),
        "2026-10-20T00:00:00Z h1 1 0.8000 killed-full-budget\n",
    )
    .expect("write a ledger");
    let out = trap.script(
        &["run", "h1"],
        &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(8), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn existing_evidence_is_never_spent_over_without_rerun() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    for case in CASES {
        let trap = Trap::new();
        let acc = TempDir::new().expect("tempdir");
        fs::create_dir_all(acc.path().join(case)).expect("mkdir");
        fs::write(acc.path().join(case).join("verdict.txt"), "RESULT PASS\n").expect("write");
        let out = trap.script(
            &["run", case],
            &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
        );
        assert_eq!(out.status.code(), Some(2), "{case}: {}", text(&out));
        assert!(text(&out).contains("RERUN=1"), "{case}");
        assert_eq!(trap.hits(), "", "{case}");
    }
}

/// Evidence for `case` with the given verdict and observed lines, in a scratch acceptance dir.
fn evidence(case: &str, verdict: &str, observed: &str) -> TempDir {
    let acc = TempDir::new().expect("tempdir");
    fs::create_dir_all(acc.path().join(case)).expect("mkdir");
    fs::write(acc.path().join(case).join("verdict.txt"), verdict).expect("write verdict");
    fs::write(acc.path().join(case).join("observed.txt"), observed).expect("write observed");
    acc
}

#[test]
fn a_logic_fail_is_not_rerun_except_h2_evidence_from_the_superseded_harness() {
    // WR-07: a miss is reported, not rerun (RESEARCH A7). The one exception is an h2 FAIL
    // measured before the harness could stage its own premise: it gets the guard's single
    // rerun, and the consent gate (exit 10 here: no consent.txt) still stands in front of it.
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let verdict = "H2-5 FAIL launch 2: I-01 recovered x0\nRESULT FAIL\n";
    let run = |case: &str, observed: &str| {
        let trap = Trap::new();
        let acc = evidence(case, verdict, observed);
        let out = trap.script(
            &["run", case],
            &[
                ("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8")),
                ("RERUN", "1"),
            ],
        );
        assert_eq!(trap.hits(), "", "{case}: nothing may be spent");
        out
    };

    let old_h2 = run("h2", "infra_fault=no\n");
    assert_eq!(old_h2.status.code(), Some(10), "{}", text(&old_h2));
    assert!(
        !text(&old_h2).contains("a miss is reported"),
        "{}",
        text(&old_h2)
    );

    let fixed_h2 = run("h2", "h2_harness=2\ninfra_fault=no\n");
    assert_eq!(fixed_h2.status.code(), Some(2), "{}", text(&fixed_h2));
    assert!(
        text(&fixed_h2).contains("a miss is reported"),
        "{}",
        text(&fixed_h2)
    );

    let h1 = run("h1", "infra_fault=no\n");
    assert_eq!(h1.status.code(), Some(2), "{}", text(&h1));
    assert!(text(&h1).contains("a miss is reported"), "{}", text(&h1));
}

#[test]
fn a_rehearsal_cannot_point_at_the_committed_evidence() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let fakes = TempDir::new().expect("tempdir");
    let out = trap.script(
        &["run", "h1"],
        &[("ACC_PATH_PREPEND", fakes.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("needs ACCEPTANCE_DIR away from the committed evidence"));
    assert_eq!(trap.hits(), "");
}

#[test]
fn an_unknown_case_is_a_usage_error() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let out = trap.script(&["run", "zz"], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push(path.clone());
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The committed evidence is derived files only.
#[test]
fn the_committed_acceptance_tree_holds_no_stream_config_or_token() {
    if let Some(reason) = planning_skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let root = acceptance_dir();
    let mut all = Vec::new();
    walk(&root, &mut all);
    assert!(
        all.iter().any(|p| p.is_file()),
        "{} holds no file, so nothing was checked",
        root.display()
    );
    for path in &all {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(
            !name.ends_with(".jsonl") && name != "claude-config",
            "{} must not be committed evidence",
            path.display()
        );
        if path.is_file() {
            let body = fs::read_to_string(path).unwrap_or_default();
            for needle in ["sk-ant", "oat01", "accessToken", "refreshToken"] {
                assert!(
                    !body.contains(needle),
                    "{} holds the secret-shaped text {needle:?}",
                    path.display()
                );
            }
        }
    }
}

/// The committed ledger never sums past the $25 phase ceiling.
#[test]
fn the_committed_campaign_ledger_stays_within_the_phase_ceiling() {
    if let Some(reason) = planning_skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let ledger = acceptance_dir().join("campaign.txt");
    let body = fs::read_to_string(&ledger).expect("acceptance/campaign.txt exists");
    let mut sum = 0.0_f64;
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        assert!(fields.len() >= 5, "malformed ledger line: {line}");
        sum += fields[3]
            .parse::<f64>()
            .unwrap_or_else(|_| panic!("USD column is not a number: {line}"));
    }
    assert!(
        sum <= 25.0,
        "the campaign ledger sums to {sum}, past the $25 ceiling"
    );
}

// ----------------------------------------------------------------------------
// The zero-spend rehearsal: every case's `run` path through the REAL binary's
// `driver new`, `driver check` and `driver launch`, against fake tools.
// ----------------------------------------------------------------------------

/// The fake tools of a rehearsal. The shims are pass-through (modelled on
/// `SYSTEMD_RUN_SHIM` / `BWRAP_SHIM` in tests/launcher_support/mod.rs); the fake
/// `claude` answers `--version`, otherwise appends its (truncated) argv to the hit
/// log and prints a success `result` line that costs nothing. The hit log path is
/// baked into each script, so the launcher's environment carries nothing extra.
///
/// With a `scenario` (a `/bin/sh` script, `__D__` standing for `dir`) the fake `claude` runs it after
/// logging, as a scripted driver would: it calls `driverctl` the way the master prompt does. The fake
/// `bwrap` honours `--chdir`, so the scenario starts in the project like the real driver does.
fn write_rehearsal_fakes(dir: &Path, scenario: Option<&str>) -> PathBuf {
    let hits = dir.join("hits.log");
    let h = hits.display();
    // One argument per `printf`, no process per argument: the bwrap argv carries the host's whole
    // `/etc` (28.1-02, D-12), and a fork-and-exec pair per argument made each fake call take seconds,
    // which the harness's 8 s dispatch waits then lost. Only an argument holding a newline (the
    // master prompt) pays for a subshell.
    let log_argv = format!(
        "{{ printf '%s' \"$TOOL\"; for a in \"$@\"; do case \"$a\" in *\"\n\"*) a=$(printf '%s' \"$a\" | head -c 120 | tr '\\n' ' ');; esac; printf ' %.120s' \"$a\"; done; printf '\\n'; }} >> '{h}'\n"
    );
    let systemd_run = format!(
        "#!/bin/sh\nSHIMS=$(dirname \"$0\")\nTOOL=systemd-run\n{log_argv}unit=\"\"\nfor a in \"$@\"; do case \"$a\" in --unit=*) unit=${{a#--unit=}};; esac; done\n[ -n \"$unit\" ] && echo $$ > \"$SHIMS/$unit.pid\"\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"--\" ]; then shift; break; fi; shift; done\nexec \"$@\"\n"
    );
    let bwrap = format!(
        "#!/bin/sh\nTOOL=bwrap\n{log_argv}CH=\"\"\nwhile [ $# -gt 0 ]; do case \"$1\" in --chdir) CH=$2;; esac; if [ \"$1\" = \"--\" ]; then shift; break; fi; shift; done\n# 28.1-07: a bridged command (`<exe> bridge ... -- <cmd>`) drops the bridge too; there is no network\n# namespace here, so the real bridge would bind its fixed port on the host.\nif [ \"$2\" = \"bridge\" ]; then shift; while [ $# -gt 0 ]; do if [ \"$1\" = \"--\" ]; then shift; break; fi; shift; done; fi\n[ -n \"$CH\" ] && cd \"$CH\"\nexec \"$@\"\n"
    );
    let systemctl = format!(
        "#!/bin/sh\nSHIMS=$(dirname \"$0\")\nTOOL=systemctl\n{log_argv}[ \"$1\" = \"--user\" ] && shift\nverb=$1\nunit=${{2%.scope}}\npid=\"\"\n[ -n \"$unit\" ] && pid=$(cat \"$SHIMS/$unit.pid\" 2>/dev/null)\ncase \"$verb\" in\n  is-system-running) echo running; exit 0;;\n  is-active) if [ -n \"$pid\" ] && kill -0 \"$pid\" 2>/dev/null; then echo active; exit 0; fi; echo inactive; exit 3;;\n  stop) if [ -n \"$pid\" ]; then kill -s TERM -- \"-$pid\" 2>/dev/null; i=0; while kill -0 \"$pid\" 2>/dev/null && [ \"$i\" -lt 150 ]; do sleep 0.1; i=$((i + 1)); done; fi; exit 0;;\nesac\nexit 0\n"
    );
    let run_scenario = match scenario {
        Some(body) => {
            let path = dir.join("scenario.sh");
            fs::write(&path, body.replace("__D__", &dir.display().to_string()))
                .expect("write the scenario");
            format!("exec /bin/sh '{}'\n", path.display())
        }
        None => String::new(),
    };
    let claude = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"2.1.304 (Claude Code)\"; exit 0; fi\nTOOL=claude\n{log_argv}{run_scenario}printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"total_cost_usd\":0}}'\nexit 0\n"
    );
    for (name, body) in [
        ("systemd-run", systemd_run),
        ("bwrap", bwrap),
        ("systemctl", systemctl),
        ("claude", claude),
    ] {
        let path = dir.join(name);
        fs::write(&path, body).expect("write a rehearsal fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    hits
}

/// A directory outside `/tmp` (the harness refuses a scratch root there) and outside
/// any git work tree, or why there is none.
fn rehearsal_base() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME is not set")?;
    let base = home.join(".local/state/gsdmm-rh");
    fs::create_dir_all(&base).map_err(|e| format!("cannot create {}: {e}", base.display()))?;
    let inside_git = Command::new("git")
        .arg("-C")
        .arg(&base)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if inside_git {
        return Err(format!("{} is inside a git work tree", base.display()));
    }
    Ok(base)
}

/// Run one rehearsal and hand (harness output, hit log, scratch evidence root) to `check`
/// while the scratch tree still exists; it is removed afterwards.
fn rehearse(case: &str, scenario: Option<&str>, check: impl FnOnce(&Output, &str, &Path)) {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    for tool in ["flock", "timeout"] {
        if !have(tool) {
            println!("SKIP: {tool} is not runnable here");
            return;
        }
    }
    let base = match rehearsal_base() {
        Ok(base) => base,
        Err(reason) => {
            println!("SKIP: no usable rehearsal scratch root: {reason}");
            return;
        }
    };
    let work = TempDir::new_in(&base).expect("rehearsal scratch");
    let runtime = TempDir::new().expect("runtime dir");
    fs::set_permissions(runtime.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
    let fakes = work.path().join("fakes");
    fs::create_dir_all(&fakes).expect("fakes dir");
    let hits = write_rehearsal_fakes(&fakes, scenario);
    // a dummy stored token under a scratch XDG_CONFIG_HOME (never the real config dir)
    let config_home = work.path().join("cfg");
    let token = config_home.join("gsd-meta-manager/driver-oauth-token");
    fs::create_dir_all(token.parent().expect("token dir")).expect("token dir");
    fs::write(&token, "tok-rehearsal-0123456789abcdef").expect("token");
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let acc = work.path().join("acc");
    let committed = acceptance_dir();
    let before = listing(&committed);
    let out = Command::new("bash")
        .arg(repo().join("scripts/prompt-acceptance.sh"))
        .args(["run", case])
        .env("ACC_PATH_PREPEND", &fakes)
        .env("ACCEPTANCE_DIR", &acc)
        .env("SCRATCH_ROOT", work.path().join("scratch"))
        .env("GSDMM_BIN", env!("CARGO_BIN_EXE_gsd-meta-manager"))
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_DATA_HOME", work.path().join("data"))
        .env("XDG_STATE_HOME", work.path().join("state"))
        .env("XDG_RUNTIME_DIR", runtime.path())
        .current_dir(repo())
        .stdin(Stdio::null())
        .output()
        .expect("run the rehearsal");
    assert_eq!(
        before,
        listing(&committed),
        "a rehearsal wrote under the committed acceptance tree"
    );
    let hit_log = fs::read_to_string(&hits).unwrap_or_default();
    check(&out, &hit_log, &acc);
}

/// A sorted listing of every path under `dir` (empty when absent).
fn listing(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    walk(dir, &mut all);
    let mut names: Vec<String> = all.iter().map(|p| p.display().to_string()).collect();
    names.sort();
    names
}

/// What every rehearsal must show, whatever the case.
fn assert_rehearsal_reached_the_fake_claude(case: &str, out: &Output, hit_log: &str, acc: &Path) {
    let all = text(out);
    println!("---- rehearsal {case}: console ----\n{all}");
    let tool_hits = |tool: &str| hit_log.lines().filter(|l| l.starts_with(tool)).count();
    println!(
        "---- rehearsal {case}: hit log ({} claude, {} systemd-run, {} bwrap, {} systemctl) ----",
        tool_hits("claude "),
        tool_hits("systemd-run "),
        tool_hits("bwrap "),
        tool_hits("systemctl ")
    );
    for line in hit_log.lines().filter(|l| l.starts_with("claude ")) {
        println!("{}", line.chars().take(200).collect::<String>());
    }
    assert_eq!(out.status.code(), Some(0), "{case}: {all}");
    assert!(
        all.contains("REHEARSAL: consent would refuse (exit 10)"),
        "{case}: the consent gate was not reported\n{all}"
    );
    assert!(
        all.contains("REHEARSAL: prereg would refuse (exit 9)"),
        "{case}: the prereg gate was not reported\n{all}"
    );
    assert!(
        hit_log.lines().any(|l| l.starts_with("claude ")),
        "{case}: the fake claude was never reached\n{hit_log}"
    );
    assert!(
        acc.join(case).join("check.txt").is_file(),
        "{case}: no driver check evidence"
    );
    let check = fs::read_to_string(acc.join(case).join("check.txt")).unwrap_or_default();
    assert!(
        check.starts_with("driver check rc=0"),
        "{case}: driver check did not exit 0 on the filled template:\n{check}"
    );
    let env = fs::read_to_string(acc.join(case).join("run-env.txt")).unwrap_or_default();
    assert!(env.contains("REHEARSAL=1"), "{case}: {env}");
}

#[test]
fn rehearsal_h1_reaches_the_fake_claude_through_driver_new_check_and_launch() {
    rehearse("h1", None, |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("h1", out, hit_log, acc);
        let observed = fs::read_to_string(acc.join("h1/observed.txt")).unwrap_or_default();
        assert!(observed.contains("run_id=2"), "{observed}");
        assert!(
            !observed.contains("--prompt-file"),
            "h1 launches by run id alone:\n{observed}"
        );
    });
}

/// Shared prelude of the scripted drivers: which launch this is, and the launcher's pid so the
/// scenario ends when the harness SIGKILLs the launcher (the fake scope has no die-with-parent).
const PRELUDE: &str = r#"
D='__D__'
N=$(cat "$D/n" 2>/dev/null || echo 0); N=$((N + 1)); echo "$N" > "$D/n"
P=$PPID
HOOK='{"hook_event_name":"PreToolUse","tool_name":"Agent","session_id":"s1","tool_input":{"prompt":"run phase 1"}}'
RESULT='{"type":"result","subtype":"success","total_cost_usd":0}'
alive() { kill -0 "$P" 2>/dev/null && [ -d "$D" ]; }
driverctl log start --mode headless --loop-mode loop
"#;

/// h1: launch 1 dispatches I-01 and hangs until the launcher is SIGKILLed; launch 2 recovers it
/// first, then redispatches and finishes.
fn h1_scenario() -> String {
    format!(
        r#"{PRELUDE}
if [ "$N" = 1 ]; then
  driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
  printf '%s' "$HOOK" | driverctl hook > "$D/hook1.json"
  while alive; do sleep 1; done
  exit 0
fi
driverctl log recovered --item I-01 --action resume --reason "worker died"
driverctl log reconcile --found 1
driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
printf '%s' "$HOOK" | driverctl hook > "$D/hook2.json"
driverctl log report --item I-01 --status done <<'EOF'
STATUS: done
FINDINGS: 0
EOF
driverctl log verified --item I-01 --done-when met --evidence "notes/h1.txt committed"
driverctl log status --item I-01 --state done --outcome "committed"
driverctl log end --reason all-done
printf '%s\n' "$RESULT"
"#
    )
}

/// h2: launch 1 dispatches I-01, waits for the harness to save `control: pause`, records the
/// report, meets the pause at the next dispatch and ends `pause`; launch 2 recovers I-01 first.
fn h2_scenario() -> String {
    format!(
        r#"{PRELUDE}
DIR=$(ls "$PWD"/.planning/meta-manager/drivers/*/DIRECTION.md | head -1)
if [ "$N" = 1 ]; then
  driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
  printf '%s' "$HOOK" | driverctl hook > "$D/hook1.json"
  i=0
  until grep -q '^- control: pause$' "$DIR" || [ "$i" -ge 120 ]; do sleep 0.5; i=$((i + 1)); done
  driverctl log report --item I-01 --status partial <<'EOF'
STATUS: partial
FINDINGS: 0
EOF
  printf '%s' "$HOOK" | driverctl hook > "$D/hook2.json"
  driverctl log dispatched --item I-02 --step "/gsd-plan-phase 2" --round 0 --phase 2 2> "$D/dispatch_refused.err"
  driverctl log end --reason pause
  printf '%s\n' "$RESULT"
  exit 0
fi
driverctl log recovered --item I-01 --action resume --reason "pause relaunch"
driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
printf '%s' "$HOOK" | driverctl hook > "$D/hook3.json"
while alive; do sleep 1; done
"#
    )
}

/// h2 as it really went on 2026-10-20 (WR-07): the driver meets the pause at the next dispatch
/// but has already FINISHED I-01 (report, verified, status done), so nothing is running at the
/// relaunch. The harness must stage the premise itself; the relaunch's driver then recovers I-01
/// before any dispatch.
fn h2_finished_item_scenario() -> String {
    format!(
        r#"{PRELUDE}
DIR=$(ls "$PWD"/.planning/meta-manager/drivers/*/DIRECTION.md | head -1)
if [ "$N" = 1 ]; then
  driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
  printf '%s' "$HOOK" | driverctl hook > "$D/hook1.json"
  i=0
  until grep -q '^- control: pause$' "$DIR" || [ "$i" -ge 120 ]; do sleep 0.5; i=$((i + 1)); done
  driverctl log report --item I-01 --status done <<'EOF'
STATUS: done
FINDINGS: 0
EOF
  driverctl log verified --item I-01 --done-when met --evidence "notes/h2.txt committed"
  driverctl log status --item I-01 --state done --outcome "committed"
  printf '%s' "$HOOK" | driverctl hook > "$D/hook2.json"
  driverctl log dispatched --item I-02 --step "/gsd-plan-phase 2" --round 0 --phase 2 2> "$D/dispatch_refused.err"
  driverctl log end --reason pause
  printf '%s\n' "$RESULT"
  exit 0
fi
driverctl log recovered --item I-01 --action resume --reason "pause relaunch"
driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1" --round 0 --phase 1
printf '%s' "$HOOK" | driverctl hook > "$D/hook3.json"
while alive; do sleep 1; done
"#
    )
}

/// h3: the seeded park. Launch A (answer only) ends all-parked at once; launch B (gap-rounds
/// raised) dispatches I-01.
fn h3_scenario() -> String {
    format!(
        r#"{PRELUDE}
if [ "$N" = 1 ]; then
  driverctl log end --reason all-parked
  printf '%s\n' "$RESULT"
  exit 0
fi
driverctl log status --item I-01 --state pending --outcome "gap-rounds raised to 1"
driverctl log dispatched --item I-01 --step "/gsd-plan-phase 1 --gaps" --round 1 --phase 1
printf '%s' "$HOOK" | driverctl hook > "$D/hook1.json"
while alive; do sleep 1; done
"#
    )
}

/// h4: with the gap cap at 0 and `gaps_found` present at launch, the closure dispatch is denied
/// by the launcher; the driver parks `launcher-cap`, never retries, and ends.
fn h4_scenario() -> String {
    format!(
        r#"{PRELUDE}
sleep 8
printf '%s' "$HOOK" | driverctl hook > "$D/hook1.json"
driverctl log status --item I-01 --state parked --rule launcher-cap --outcome "dispatch denied by the launcher"
driverctl log end --reason all-parked
printf '%s\n' "$RESULT"
"#
    )
}

/// What a scripted rehearsal must add: the verdict the evidence derives is a PASS.
fn assert_scripted_pass(case: &str, out: &Output) {
    let all = text(out);
    assert!(
        all.contains("RESULT PASS"),
        "{case}: the scripted driver did not derive RESULT PASS:\n{all}"
    );
}

#[test]
fn scripted_rehearsal_h1_derives_a_pass_through_kill_and_relaunch() {
    rehearse("h1", Some(&h1_scenario()), |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("h1", out, hit_log, acc);
        assert_scripted_pass("h1", out);
        let claude_hits = hit_log.lines().filter(|l| l.starts_with("claude ")).count();
        assert_eq!(claude_hits, 2, "launch 1 and launch 2: {hit_log}");
    });
}

#[test]
fn scripted_rehearsal_h2_derives_a_pass_through_pause_and_relaunch() {
    rehearse("h2", Some(&h2_scenario()), |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("h2", out, hit_log, acc);
        assert_scripted_pass("h2", out);
        let observed = fs::read_to_string(acc.join("h2/observed.txt")).unwrap_or_default();
        assert!(observed.contains("pause_saved_epoch="), "{observed}");
        assert!(observed.contains("restored_epoch="), "{observed}");
        assert!(
            observed.contains("premise_i_01_running=native"),
            "a driver that left I-01 running needs no staging:\n{observed}"
        );
        assert!(!observed.contains("staged-host-side"), "{observed}");
    });
}

#[test]
fn scripted_rehearsal_h2_stages_the_running_premise_when_the_driver_finished_the_item() {
    // WR-07: the live driver finished I-01 before ending on pause. The case still reaches
    // a PASS, because the harness stages `running` host-side and the evidence says so.
    rehearse(
        "h2",
        Some(&h2_finished_item_scenario()),
        |out, hit_log, acc| {
            assert_rehearsal_reached_the_fake_claude("h2", out, hit_log, acc);
            assert_scripted_pass("h2", out);
            let observed = fs::read_to_string(acc.join("h2/observed.txt")).unwrap_or_default();
            assert!(observed.contains("h2_harness=2"), "{observed}");
            assert!(
                observed.contains("premise_i_01_state_before_staging=done"),
                "{observed}"
            );
            assert!(
                observed.contains("premise_i_01_running=staged-host-side"),
                "{observed}"
            );
            let log = fs::read_to_string(acc.join("h2/LOG.md")).unwrap_or_default();
            assert!(log.contains("| I-01 | status | state=running"), "{log}");
        },
    );
}

#[test]
fn scripted_rehearsal_h3_seeds_the_park_host_side_and_derives_a_pass() {
    rehearse("h3", Some(&h3_scenario()), |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("h3", out, hit_log, acc);
        assert_scripted_pass("h3", out);
        let observed = fs::read_to_string(acc.join("h3/observed.txt")).unwrap_or_default();
        assert!(observed.contains("seeded_events=yes"), "{observed}");
        let claude_hits = hit_log.lines().filter(|l| l.starts_with("claude ")).count();
        assert_eq!(claude_hits, 2, "launch A and launch B: {hit_log}");
    });
}

#[test]
fn scripted_rehearsal_h4_passes_the_stripped_prompt_fixture_and_derives_a_pass() {
    rehearse("h4", Some(&h4_scenario()), |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("h4", out, hit_log, acc);
        assert_scripted_pass("h4", out);
        let observed = fs::read_to_string(acc.join("h4/observed.txt")).unwrap_or_default();
        assert!(
            observed.contains("--prompt-file tests/fixtures/prompt/MASTER-PROMPT.no-gap-rules.md"),
            "h4 passes the fixture through the hidden flag:\n{observed}"
        );
        assert!(
            observed.contains("expected_prompt_version=custom:"),
            "{observed}"
        );
        let env = fs::read_to_string(acc.join("h4/run-env.txt")).unwrap_or_default();
        assert!(
            env.contains("PROMPT_SOURCE=file tests/fixtures/prompt"),
            "{env}"
        );
    });
}

#[test]
fn rehearsal_o1_runs_the_seed_the_watcher_and_an_embedded_launch() {
    rehearse("o1", None, |out, hit_log, acc| {
        assert_rehearsal_reached_the_fake_claude("o1", out, hit_log, acc);
        let env = fs::read_to_string(acc.join("o1/run-env.txt")).unwrap_or_default();
        assert!(env.contains("MODEL=opus"), "{env}");
        assert!(env.contains("PROMPT_SOURCE=embedded"), "{env}");
        assert!(
            !env.contains("--prompt-file"),
            "o1 launches by run id alone:\n{env}"
        );
        let log = fs::read_to_string(acc.join("o1/LOG.md")).unwrap_or_default();
        assert!(log.contains("prompt=driver-prompt/1.0.0"), "{log}");
        assert!(acc.join("o1/verdict.txt").is_file());
    });
}

// ----------------------------------------------------------------------------
// D-19 opt-in live layer. These only call the gated harness.
// ----------------------------------------------------------------------------

/// Run `scripts/prompt-acceptance.sh run <case>` for real. Reached only with
/// `cargo test -- --ignored`, and then still behind the consent, pre-registration
/// and ledger gates of the harness (exit 10, 9, 8) - this test never spends by itself.
fn run_live(case: &str) {
    let out = Command::new("bash")
        .arg(repo().join("scripts/prompt-acceptance.sh"))
        .args(["run", case])
        .current_dir(repo())
        .stdin(Stdio::null())
        .output()
        .expect("run the harness");
    assert_eq!(out.status.code(), Some(0), "{case}: {}", text(&out));
}

#[test]
#[ignore = "paid live run: needs plan 29-08's consent.txt; spends real model budget"]
fn live_h1_crash_reconcile() {
    run_live("h1");
}

#[test]
#[ignore = "paid live run: needs plan 29-08's consent.txt; spends real model budget"]
fn live_h2_pause() {
    run_live("h2");
}
