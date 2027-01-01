//! `task run|status|stop|land` end to end on the fake systemd-run / bwrap /
//! systemctl / claude harness (quick 261103-f5y, Task 2). No real agent and no
//! network: the fake agent runs a scenario script in the clone.

#![cfg(unix)]

mod launcher_support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use gsd_meta_manager::driverctl::serve::hash8;
use gsd_meta_manager::state_reader::driver_frontmatter::DRIVER_RUNS_REL;
use launcher_support::{
    host_has_git_lfs, misstate_commit, wait_until, write_executable, Fixture, ALIAS,
};
use serde_json::Value;

const TODO: &str = "2026-11-03-demo.md";
const SUMMARY: &str = ".planning/quick/261103-abc-demo/261103-abc-SUMMARY.md";

/// `git` in `dir` with a fixed identity and no host configuration.
fn git(dir: &Path, args: &[&str]) -> Output {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    out
}

fn git_text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8_lossy(&git(dir, args).stdout)
        .trim()
        .to_owned()
}

/// A fixture whose project is a git repository with one committed pending todo.
fn fixture() -> Fixture {
    prepared(Fixture::new())
}

/// `fx` with its project made a git repository holding one committed pending todo.
fn prepared(fx: Fixture) -> Fixture {
    let project = fx.project();
    let pending = project.join(".planning/todos/pending");
    fs::create_dir_all(&pending).unwrap();
    fs::write(
        pending.join(TODO),
        "---\ntitle: \"Demo the one-off\"\n---\n\n## Problem\nx\n",
    )
    .unwrap();
    git(project, &["init", "-q", "-b", "main"]);
    git(project, &["add", "-A"]);
    git(project, &["commit", "-qm", "init"]);
    fx
}

/// `gsd-meta-manager task <args...>` under the fixture's hermetic environment.
fn task(fx: &Fixture, args: &[&str]) -> Command {
    let mut cmd = fx.hermetic_command();
    // Fake scenarios that end a turn without writing a report must not wait the
    // production 120 s idle settle (every e2e launch goes through here).
    cmd.env("GSDMM_ONEOFF_IDLE_SETTLE_SECS", "1");
    // A git-lfs that the machine has set up for everyone stays out of it.
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.arg("task").args(args);
    cmd
}

fn run(fx: &Fixture, args: &[&str]) -> Output {
    task(fx, args).output().expect("the binary runs")
}

fn project_dir(fx: &Fixture) -> PathBuf {
    let canonical = fs::canonicalize(fx.project()).unwrap();
    fx.scratch
        .path()
        .join("data/gsd-meta-manager/oneoff")
        .join(hash8(&canonical))
}

fn run_dir(fx: &Fixture, id: &str) -> PathBuf {
    project_dir(fx).join(id)
}

fn status(fx: &Fixture) -> Value {
    let out = run(fx, &["status", ALIAS, "--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).expect("status --json parses")
}

/// Wait until the latest run is finished and its lock is free.
fn wait_finished(fx: &Fixture) -> Value {
    let mut last = Value::Null;
    let done = wait_until(Duration::from_secs(60), || {
        let out = run(fx, &["status", ALIAS, "--json"]);
        if !out.status.success() {
            return false;
        }
        last = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        last["live"] == "finished"
    });
    assert!(done, "the run never finished: {last}");
    last
}

const QUICK_SCENARIO: &str = r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
mkdir -p .planning/quick/261103-abc-demo
echo summary > .planning/quick/261103-abc-demo/261103-abc-SUMMARY.md
$G add -A
$G commit -qm "docs: summary"
mkdir -p .planning/todos/completed
$G mv .planning/todos/pending/2026-11-03-demo.md .planning/todos/completed/2026-11-03-demo.md
$G commit -qm "chore: todo done"
if gsd-meta-manager taskctl report --status done --headline "" 2>/dev/null; then echo "bad args accepted" >&2; exit 9; fi
gsd-meta-manager taskctl report --status done --headline "Did the demo" --changed "the summary" --verified "true: ok"
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

/// Run the quick scenario on the todo, detached, and wait for it to finish.
fn quick_run(fx: &Fixture) -> (String, Value) {
    fx.write_scenario(QUICK_SCENARIO);
    let out = run(fx, &["run", ALIAS, "--todo", TODO]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let id = stdout
        .split_whitespace()
        .find(|w| w.starts_with("oneoff-"))
        .unwrap_or_else(|| panic!("no run id in {stdout}"))
        .to_owned();
    let status = wait_finished(fx);
    assert_eq!(status["record"]["run_id"], id.as_str());
    (id, status)
}

fn first_object_file(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let kind = entry.file_type().ok()?;
        if kind.is_file() {
            return Some(path);
        }
        if kind.is_dir() {
            if let Some(found) = first_object_file(&path) {
                return Some(found);
            }
        }
    }
    None
}

#[test]
fn a_detached_quick_run_on_a_todo_reports_records_and_merges() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let record = &status["record"];
    assert_eq!(record["report_source"]["kind"], "agent", "{record}");
    assert_eq!(record["report"]["status"], "done");
    assert_eq!(record["commits"], 2);
    assert_eq!(record["summary_path"], SUMMARY);
    assert_eq!(record["outcome"]["kind"], "finished");

    let dir = run_dir(&fx, &id);
    let stream = fs::read_to_string(dir.join("stream.jsonl")).unwrap();
    assert!(stream.contains(r#""subtype":"success""#), "{stream}");
    let prompt = fx.recorded("prompt.txt");
    assert!(prompt.starts_with("/gsd-quick "), "{prompt}");
    assert!(
        prompt.contains("details: .planning/todos/pending/"),
        "{prompt}"
    );
    let argv = fx.recorded("argv.txt");
    assert!(argv.contains("--max-budget-usd"), "{argv}");
    assert!(argv.contains("--setting-sources"), "{argv}");
    let shims = fx.shim_log();
    assert!(shims.contains("RuntimeMaxSec="), "{shims}");
    let report = dir.join("report").display().to_string();
    assert!(
        shims.contains(&format!("--bind {report} {report}")),
        "{shims}"
    );
    assert!(!shims.contains("launcher.lock"), "{shims}");
    assert!(!shims.contains("gsdmm-driverctl/oneoff"), "{shims}");
    // The default fixture lives under /tmp, so the data and config roots are not masked.
    let data_root = fx.scratch.path().join("data/gsd-meta-manager");
    assert!(
        !shims.contains(&format!("--tmpfs {}", data_root.display())),
        "{shims}"
    );
    assert!(!dir.join("claude-config/bin/driverctl").exists());
    assert!(dir.join("claude-config/bin/gsd-meta-manager").exists());
    let object = first_object_file(&dir.join("work/.git/objects")).expect("an object file");
    assert_eq!(fs::metadata(&object).unwrap().nlink(), 1, "{object:?}");

    // (b) merge, then discard.
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(
        git_text(fx.project(), &["rev-parse", "HEAD"]),
        record["head"].as_str().unwrap()
    );
    assert!(fx
        .project()
        .join(".planning/todos/completed")
        .join(TODO)
        .exists());
    let after = status_of(&fx);
    assert_eq!(after["record"]["landed"][0]["kind"], "merged");
    // klf C-15: the landing records its range and clears the deleted branch.
    let landing = &after["record"]["landed"][0];
    assert_eq!(landing["how"], "ff", "{landing}");
    assert_eq!(landing["merge_sha"], record["head"], "{landing}");
    assert_eq!(
        landing["range"],
        format!(
            "{}..{}",
            record["base"].as_str().unwrap(),
            record["head"].as_str().unwrap()
        ),
        "the checkout was at the run's base: {landing}"
    );
    assert!(after["record"]["tracked_branch"].is_null(), "{after}");
    assert_eq!(after["record"]["tracking_note"], "deleted after landing");
    let text = run(&fx, &["status", ALIAS, "--run-id", &id]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(
        text.contains("branch:    none (deleted after landing)"),
        "{text}"
    );
    assert!(text.contains("range "), "{text}");
    let discarded = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(discarded.status.code(), Some(0), "{discarded:?}");
    assert!(!dir.exists());
}

fn status_of(fx: &Fixture) -> Value {
    status(fx)
}

#[test]
fn a_merge_is_refused_on_a_dirty_checkout() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let before = git_text(fx.project(), &["rev-parse", "HEAD"]);

    fs::write(fx.project().join("untracked.txt"), "x").unwrap();
    let dirty = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_ne!(dirty.status.code(), Some(0), "{dirty:?}");
    assert!(
        String::from_utf8_lossy(&dirty.stderr).contains("untracked"),
        "{dirty:?}"
    );
    assert_eq!(git_text(fx.project(), &["rev-parse", "HEAD"]), before);
    // Nothing was merged, so the tracked branch stays.
    assert!(branch_head(fx.project(), &id).is_some());
}

#[test]
fn a_push_lands_on_the_reserved_branch_once() {
    let fx = fixture();
    let origin = fx.scratch.path().join("origin.git");
    git(fx.scratch.path(), &["init", "-q", "--bare", "origin.git"]);
    git(
        fx.project(),
        &["remote", "add", "origin", &origin.display().to_string()],
    );
    let (id, status) = quick_run(&fx);
    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(
        git_text(&origin, &["rev-parse", &dest]),
        status["record"]["head"].as_str().unwrap()
    );
    let again = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert!(
        String::from_utf8_lossy(&again.stdout).contains("already pushed"),
        "{again:?}"
    );
}

#[test]
fn a_one_off_push_scans_every_commit_it_sends() {
    let fx = fixture();
    let origin = with_origin(&fx);
    // The key header is assembled here so this file holds no key shape.
    let kind = "PRIVATE KEY";
    let body = "MIIBOgIBAAJBAKj34GkxFhD9";
    fx.write_scenario(&format!(
        r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
printf '%s\n' '-----BEGIN RSA {kind}-----' '{body}' '-----END RSA {kind}-----' > id_rsa
$G add id_rsa
$G commit -qm "add"
$G rm -q id_rsa
$G commit -qm "remove"
printf '#!/bin/sh\n' > .git/hooks/pre-push
chmod +x .git/hooks/pre-push
gsd-meta-manager taskctl report --status done --headline "Did it" --changed "x" --verified "true: ok"
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#
    ));
    let out = run(&fx, &["run", ALIAS, "--todo", TODO]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    let finished = wait_finished(&fx);
    assert_eq!(finished["record"]["commits"], 2, "{finished}");
    let note = note_of(&finished["record"], "the run's clone").unwrap_or_default();
    assert!(note.contains(".git/hooks/pre-push"), "{finished}");

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(1), "{pushed:?}");
    let said = String::from_utf8_lossy(&pushed.stderr);
    assert!(said.contains("rewrite the run's branch"), "{said}");
    assert!(said.contains(":id_rsa:1"), "commit and path: {said}");
    assert!(!said.contains(body), "{said}");
    assert_eq!(git_text(&origin, &["for-each-ref"]), "");
}

#[test]
fn no_report_is_synthesized_from_the_outcome() {
    let fx = fixture();
    fx.write_scenario(
        "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"error_max_budget_usd\"}'\nexit 1\n",
    );
    let out = run(&fx, &["run", ALIAS, "--text", "do x", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let record = &status(&fx)["record"];
    assert_eq!(record["outcome"]["kind"], "over_budget", "{record}");
    assert_eq!(record["report_source"]["kind"], "synthesized");
    assert_eq!(record["report"]["status"], "failed");
}

#[test]
fn a_fast_run_has_the_fast_prompt_and_no_summary() {
    let fx = fixture();
    fx.write_scenario("printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\"}'\n");
    let out = run(
        &fx,
        &[
            "run",
            ALIAS,
            "--mode",
            "fast",
            "--text",
            "x",
            "--foreground",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(fx.recorded("prompt.txt").starts_with("/gsd-fast x"));
    let record = &status(&fx)["record"];
    assert!(record["summary_path"].is_null(), "{record}");
    assert_eq!(record["report_source"]["kind"], "synthesized");
    assert_eq!(record["report"]["status"], "partial");
}

/// `fx` plus a committed ROADMAP.md with two backlog entries and their directories
/// (quick 261103-ubn).
fn with_backlog(fx: Fixture) -> Fixture {
    let project = fx.project();
    fs::write(
        project.join(".planning/ROADMAP.md"),
        "# Roadmap\n\n## Backlog\n\n\
         ### Phase 999.3: Demo backlog item (BACKLOG)\n\n\
         **Goal:** Make the demo work end to end.\n\n\
         #### Notes\n\n\
         - [ ] TBD\n\
         - Mind the second body line.\n\n\
         ### Phase 999.4: Other item (BACKLOG)\n\n\
         **Goal:** Something unrelated to the demo.\n",
    )
    .unwrap();
    for dir in ["999.3-demo-backlog-item", "999.4-other-item"] {
        let path = project.join(".planning/phases").join(dir);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join(".gitkeep"), "").unwrap();
    }
    git(project, &["add", "-A"]);
    git(project, &["commit", "-qm", "backlog"]);
    fx
}

#[test]
fn a_detached_backlog_run_carries_the_item_entry_and_nothing_else() {
    let fx = with_backlog(fixture());
    fx.write_scenario("printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\"}'\n");
    let out = run(&fx, &["run", ALIAS, "--backlog", "999.3"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let status = wait_finished(&fx);
    let prompt = fx.recorded("prompt.txt");
    assert!(
        // The harness records a prompt with its newlines escaped.
        prompt.starts_with("/gsd-quick Implement backlog item 999.3: Demo backlog item\\n"),
        "{prompt}"
    );
    for needle in [
        "### Phase 999.3: Demo backlog item (BACKLOG)",
        "**Goal:** Make the demo work end to end.",
        "#### Notes",
        "- [ ] TBD",
        "- Mind the second body line.",
        "<<< BEGIN BACKLOG ENTRY 999.3 >>>",
        "<<< END BACKLOG ENTRY 999.3 >>>",
        "If and only if the status is done",
        "### Phase 999.3:",
        ".planning/phases/999.3-*",
    ] {
        assert!(prompt.contains(needle), "{needle:?} missing from {prompt}");
    }
    assert!(!prompt.contains("999.4"), "{prompt}");
    assert!(!prompt.contains("Something unrelated"), "{prompt}");
    let task = &status["record"]["task"];
    assert_eq!(task["kind"], "backlog", "{task}");
    assert_eq!(task["spec"]["number"], "999.3", "{task}");
}

#[test]
fn an_unknown_backlog_item_is_refused_before_any_agent_starts() {
    let fx = with_backlog(fixture());
    let out = run(&fx, &["run", ALIAS, "--backlog", "999.9", "--foreground"]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("is not an item"), "{stderr}");
    assert!(!fx.rec_dir().join("prompt.txt").exists());
}

/// Waits for `release`, then commits a file named after its own pid and reports done.
const PARALLEL_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started-$$"
while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
G="git -c user.name=t -c user.email=t@example.com"
echo work > "file-$$.txt"
$G add -A
$G commit -qm "work $$"
gsd-meta-manager taskctl report --status done --headline "Did $$" --verified "true: ok"
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

/// How many scenarios have started (each touches `started-<pid>`).
fn started_count(fx: &Fixture) -> usize {
    fs::read_dir(fx.rec_dir())
        .map(|dir| {
            dir.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("started-"))
                .count()
        })
        .unwrap_or(0)
}

/// The run id `task run` printed.
fn started_id(out: &Output) -> String {
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .split_whitespace()
        .find(|w| w.starts_with("oneoff-"))
        .unwrap_or_else(|| panic!("no run id in {out:?}"))
        .to_owned()
}

fn status_of_run(fx: &Fixture, id: &str) -> Value {
    let out = run(fx, &["status", ALIAS, "--run-id", id, "--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).expect("status --json parses")
}

/// Wait until run `id` is finished and its lock is free.
fn wait_run_finished(fx: &Fixture, id: &str) -> Value {
    let mut last = Value::Null;
    let done = wait_until(Duration::from_secs(60), || {
        let out = run(fx, &["status", ALIAS, "--run-id", id, "--json"]);
        if !out.status.success() {
            return false;
        }
        last = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        last["live"] == "finished"
    });
    assert!(done, "run {id} never finished: {last}");
    last
}

fn branch_head(project: &Path, id: &str) -> Option<String> {
    let out = Command::new("git")
        .current_dir(project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/gsd-oneoff/{id}^{{commit}}"),
        ])
        .output()
        .expect("git runs");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[test]
fn two_concurrent_runs_on_one_project_run_and_are_tracked() {
    let fx = fixture();
    fx.write_scenario(PARALLEL_SCENARIO);
    let spawn = |text: &str| {
        task(&fx, &["run", ALIAS, "--text", text])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    // Both are started at the same moment: the run dir is claimed by an atomic mkdir.
    let (first, second) = (spawn("alpha"), spawn("beta"));
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    let (a, b) = (started_id(&first), started_id(&second));
    assert_ne!(a, b, "two simultaneous launches shared an id");
    assert!(
        wait_until(Duration::from_secs(30), || started_count(&fx) == 2),
        "both scenarios must be running at once"
    );
    for id in [&a, &b] {
        assert_eq!(status_of_run(&fx, id)["live"], "running", "{id}");
    }

    // No verb guesses between live runs.
    let status = run(&fx, &["status", ALIAS]);
    assert_eq!(status.status.code(), Some(1), "{status:?}");
    let stop = run(&fx, &["stop", ALIAS]);
    assert_eq!(stop.status.code(), Some(1), "{stop:?}");
    for out in [&status, &stop] {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&a) && stderr.contains(&b), "{out:?}");
        assert!(stderr.contains("--run-id"), "{out:?}");
    }
    let listed = run(&fx, &["list", ALIAS, "--json"]);
    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let ids: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["record"]["run_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2, "{listed}");
    assert!(ids.contains(&a.as_str()) && ids.contains(&b.as_str()));

    fs::write(fx.rec_dir().join("release"), "").unwrap();
    for id in [&a, &b] {
        let done = wait_run_finished(&fx, id);
        let head = done["record"]["head"].as_str().unwrap();
        assert_eq!(done["record"]["commits"], 1, "{done}");
        assert_eq!(
            done["record"]["tracked_branch"],
            format!("refs/heads/gsd-oneoff/{id}"),
            "{done}"
        );
        assert_eq!(branch_head(fx.project(), id).as_deref(), Some(head), "{id}");
    }
    let unmerged = git_text(fx.project(), &["branch", "--no-merged"]);
    assert!(
        unmerged.contains(&format!("gsd-oneoff/{a}"))
            && unmerged.contains(&format!("gsd-oneoff/{b}")),
        "{unmerged}"
    );

    // A fast-forward landing deletes the tracked branch of the run it landed.
    let merged = run(&fx, &["land", "merge", ALIAS, &a]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(branch_head(fx.project(), &a), None, "{merged:?}");
    assert!(branch_head(fx.project(), &b).is_some());
    let a_after = status_of_run(&fx, &a);
    assert!(a_after["record"]["tracked_branch"].is_null(), "{a_after}");
    assert_eq!(a_after["record"]["tracking_note"], "deleted after landing");
    let landing = &a_after["record"]["landed"][0];
    assert_eq!(landing["how"], "ff");
    assert_eq!(landing["merge_sha"], a_after["record"]["head"]);
    assert!(landing["range"]
        .as_str()
        .unwrap()
        .ends_with(a_after["record"]["head"].as_str().unwrap()));
    let b_after = status_of_run(&fx, &b);
    assert_eq!(
        b_after["record"]["tracked_branch"],
        format!("refs/heads/gsd-oneoff/{b}"),
        "an unlanded run keeps its branch"
    );
    // The finished runs no longer need an id: the newest is the default.
    assert_eq!(run(&fx, &["status", ALIAS]).status.code(), Some(0));
}

#[test]
fn a_finished_run_is_tracked_as_a_branch_and_discard_deletes_it() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    assert_eq!(
        branch_head(fx.project(), &id).as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        status["record"]["tracked_branch"],
        format!("refs/heads/gsd-oneoff/{id}")
    );
    let shown = run(&fx, &["status", ALIAS]);
    assert!(
        String::from_utf8_lossy(&shown.stdout)
            .contains(&format!("branch:    gsd-oneoff/{id} @ {}", &head[..12])),
        "{shown:?}"
    );
    let discarded = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(discarded.status.code(), Some(0), "{discarded:?}");
    assert!(
        String::from_utf8_lossy(&discarded.stdout).contains("deleted branch"),
        "{discarded:?}"
    );
    assert_eq!(branch_head(fx.project(), &id), None);
    assert!(!run_dir(&fx, &id).exists());

    // A branch that no longer points at the recorded head is left alone.
    let (moved, _) = quick_run(&fx);
    let init = git_text(fx.project(), &["rev-parse", "HEAD"]);
    git(
        fx.project(),
        &[
            "update-ref",
            &format!("refs/heads/gsd-oneoff/{moved}"),
            &init,
        ],
    );
    let left = run(&fx, &["land", "discard", ALIAS, &moved]);
    assert_eq!(left.status.code(), Some(0), "{left:?}");
    assert!(
        String::from_utf8_lossy(&left.stdout).contains(&format!("left branch gsd-oneoff/{moved}")),
        "{left:?}"
    );
    assert_eq!(
        branch_head(fx.project(), &moved).as_deref(),
        Some(init.as_str())
    );
    assert!(!run_dir(&fx, &moved).exists());
}

#[test]
fn discard_refuses_while_the_run_branch_is_checked_out() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    let branch = format!("gsd-oneoff/{id}");
    let project = fs::canonicalize(fx.project()).unwrap();

    // In the project itself, then in a linked worktree: refused, naming the path.
    let refused_at = |path: &Path| {
        let out = run(&fx, &["land", "discard", ALIAS, &id]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&branch), "{out:?}");
        assert!(stderr.contains(path.to_str().unwrap()), "{out:?}");
        assert!(stderr.contains("nothing was discarded"), "{out:?}");
        assert_eq!(branch_head(&project, &id).as_deref(), Some(head.as_str()));
        assert!(run_dir(&fx, &id).is_dir());
    };
    git(&project, &["switch", "-q", &branch]);
    refused_at(&project);
    assert_eq!(git_text(&project, &["rev-parse", "HEAD"]), head);

    git(&project, &["switch", "-q", "main"]);
    let linked = fx.scratch.path().join("linked-worktree");
    git(
        &project,
        &["worktree", "add", "-q", linked.to_str().unwrap(), &branch],
    );
    let linked = fs::canonicalize(&linked).unwrap();
    refused_at(&linked);
    assert_eq!(git_text(&linked, &["rev-parse", "HEAD"]), head);

    git(&project, &["worktree", "remove", linked.to_str().unwrap()]);
    let out = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(branch_head(&project, &id), None);
    assert!(!run_dir(&fx, &id).exists());
}

// ------------------------------------------ what a session leaves in its clone for git

/// The programs [`Plants::lines`] has a clone name, by the marker each writes.
const PLANTED: &[&str] = &[
    "clean",
    "docs-fsmonitor",
    "fsmonitor",
    "post-checkout",
    "post-index-change",
    "reference-transaction",
    "smudge",
    "ssh",
];

/// Programs that write a marker when they run, in a folder outside of every clone.
struct Plants {
    dir: PathBuf,
}

impl Plants {
    /// `name` tells the plants of one clone from those of another.
    fn new(fx: &Fixture, name: &str) -> Plants {
        let dir = fx.scratch.path().join(format!("plants-{name}"));
        fs::create_dir_all(dir.join("ran")).unwrap();
        for program in PLANTED {
            let then = match *program {
                "clean" | "smudge" => "exec cat",
                name if name.ends_with("fsmonitor") || name == "ssh" => "exit 1",
                _ => "exit 0",
            };
            let marker = dir.join("ran").join(program);
            let body = format!("#!/bin/sh\n: > '{}'\n{then}\n", marker.display());
            write_executable(&dir, program, &body);
        }
        Plants { dir }
    }

    /// Shell lines that leave in the clone they run in: a repository `docs`, a filter for
    /// every file together with a file that git has to look at again, `core.fsmonitor`,
    /// `core.sshCommand` and three hooks. No git may run there after them.
    fn lines(&self) -> String {
        format!(
            r#"
P='{}'
FIRST=$(git ls-files | head -n 1)
git init -q docs
echo docs > docs/page.txt
git -C docs add page.txt
git -C docs -c user.name=t -c user.email=t@example.com commit -qm docs
git -C docs config core.fsmonitor "$P/docs-fsmonitor"
git config filter.planted.clean "$P/clean"
git config filter.planted.smudge "$P/smudge"
git config core.sshCommand "$P/ssh"
git config core.fsmonitor "$P/fsmonitor"
mkdir -p .git/info .git/hooks
echo '* filter=planted' > .git/info/attributes
touch -t 200101010000 "$FIRST"
for hook in post-checkout post-index-change reference-transaction; do
  cp "$P/$hook" ".git/hooks/$hook"
done
"#,
            self.dir.display()
        )
    }

    /// The programs that ran since the last call.
    fn ran(&self) -> Vec<String> {
        let mut found: Vec<String> = fs::read_dir(self.dir.join("ran"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        found.sort();
        for name in &found {
            fs::remove_file(self.dir.join("ran").join(name)).unwrap();
        }
        found
    }

    /// The control: plain git in `clone` runs every one of the programs.
    fn assert_plain_git_runs_them(&self, clone: &Path) {
        let file = git_text(clone, &["ls-files"]);
        let file = file.lines().next().unwrap();
        // The program's own `status` may have looked at the file and recorded its time.
        make_two_hours_old(&clone.join(file));
        for args in [
            &["status"][..],
            &["checkout", "-q", "-b", "control"],
            &["fetch", "ssh://host.invalid/repository"],
        ] {
            plain_git(clone, args);
        }
        fs::remove_file(clone.join(file)).unwrap();
        plain_git(clone, &["checkout", "-q", "HEAD", "--", file]);
        plain_git(&clone.join("docs"), &["status"]);
        assert_eq!(self.ran(), PLANTED, "the control");
    }
}

/// git as somebody types it in `dir`: what the repository names counts. It may fail.
fn plain_git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "0")
        .args(args)
        .output()
        .expect("git runs")
}

/// The one line about findings in `place` among the record's warnings.
fn note_of(record: &Value, place: &str) -> Option<String> {
    let warnings = record["warnings"].as_array().unwrap();
    let of_place = format!("{NOTE_START}{place}: ");
    let mut found = warnings
        .iter()
        .filter_map(Value::as_str)
        .filter(|line| line.starts_with(&of_place));
    let note = found.next().map(str::to_owned);
    assert_eq!(found.next(), None, "{record}");
    note
}

/// Whether a line of the output `said` lists the finding `name`.
fn lists(said: &str, name: &str) -> bool {
    let mut found = said.lines().filter_map(|line| line.split_once("planted: "));
    found.any(|(_, finding)| finding.starts_with(name))
}

/// How a line about findings in the record begins, the place after it.
const NOTE_START: &str = "entries that git could act on in ";

/// The commit a scenario makes before it leaves something behind.
const COMMITS_AND_REPORTS: &str = r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
echo made > made.txt
$G add made.txt
$G commit -qm made
gsd-meta-manager taskctl report --status done --headline "Made it" --verified "true: ok"
"#;

const ENDS: &str = r#"
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn findings_in_the_clone_are_a_note_for_settling_push_and_merge() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let plants = Plants::new(&fx, "run");
    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{}{ENDS}", plants.lines()));
    let out = run(&fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let record = status(&fx)["record"].clone();
    let id = record["run_id"].as_str().unwrap().to_owned();
    let clone = run_dir(&fx, &id).join("work");
    assert!(
        clone.join("docs/.git/index").is_file(),
        "the plants are there"
    );
    let head = record["head"]
        .as_str()
        .unwrap_or_else(|| panic!("{record}"));
    assert_eq!(record["commits"], 1, "{record}");
    assert_eq!(
        record["tracked_branch"],
        format!("refs/heads/gsd-oneoff/{id}"),
        "{record}"
    );
    assert!(record["tracking_note"].is_null(), "{record}");
    let named = [
        "created .git/hooks/post-checkout",
        "git-config-key:core.fsmonitor",
        "git-config-key:core.sshcommand",
        "nested-git docs",
    ];
    let note = note_of(&record, "the run's clone").unwrap_or_else(|| panic!("{record}"));
    for name in named {
        assert!(note.contains(name), "{name}: {note}");
    }
    assert_eq!(plants.ran(), [""; 0], "settling");

    let listed = |out: &Output| {
        let said = stdout_of(out);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        for name in named {
            assert!(lists(&said, name), "{name}: {said}");
        }
    };
    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    listed(&pushed);
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(git_text(&origin, &["rev-parse", &dest]), head);
    assert_eq!(plants.ran(), [""; 0], "the push");
    let again = run(&fx, &["land", "push", ALIAS, &id]);
    listed(&again);
    assert!(stdout_of(&again).contains("already pushed"), "{again:?}");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    listed(&merged);
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    let after = status_of_run(&fx, &id)["record"].clone();
    assert_eq!(note_of(&after, "the run's clone"), Some(note), "{after}");
    assert_eq!(after["landed"][1]["kind"], "merged", "{after}");
    assert_eq!(plants.ran(), [""; 0], "the merge");
    assert!(clone.is_dir(), "a clone with findings stays: {merged:?}");
    plants.assert_plain_git_runs_them(&clone);
}

/// Shell lines that make the clone they run in a partial one that lacks the content of
/// `file`: git there gets it with the program `ssh`.
fn loses_an_object(file: &str, ssh: &Path) -> String {
    format!(
        r#"
lost=$(git rev-parse HEAD:{file})
rm -f ".git/objects/$(echo "$lost" | cut -c1-2)/$(echo "$lost" | cut -c3-)"
git config core.repositoryFormatVersion 1
git config extensions.partialClone origin
git config remote.origin.promisor true
git config remote.origin.url ssh://host.invalid/repository
git config core.sshCommand '{}'
"#,
        ssh.display()
    )
}

/// `task <args...>` with a git that fetches a missing object on demand, as one does that
/// does not know `GIT_NO_LAZY_FETCH`.
fn run_lazy(fx: &Fixture, args: &[&str]) -> Output {
    let mut command = task(fx, args);
    command.env("GIT_NO_LAZY_FETCH", "0");
    command.output().expect("the binary runs")
}

#[test]
fn a_clone_that_lacks_objects_starts_no_command_it_names() {
    for moved in [false, true] {
        let fx = with_identity(fixture());
        let origin = with_origin(&fx);
        let plants = Plants::new(&fx, "run");
        let loses = loses_an_object("made.txt", &plants.dir.join("ssh"));
        fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{loses}{ENDS}"));
        let out = run_lazy(&fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let record = status(&fx)["record"].clone();
        let id = record["run_id"].as_str().unwrap().to_owned();
        let clone = run_dir(&fx, &id).join("work");
        assert_eq!(
            record["head"],
            git_text(&clone, &["rev-parse", "HEAD"]),
            "{record}"
        );
        assert_eq!(record["commits"], 1, "{record}");
        assert!(record["tracked_branch"].is_null(), "{record}");
        let note = record["tracking_note"].as_str().unwrap_or_default();
        assert!(
            note.contains("could not fetch the run's branch"),
            "{record}"
        );

        if moved {
            fs::write(fx.project().join("other.txt"), "x").unwrap();
            git(fx.project(), &["add", "other.txt"]);
            git(fx.project(), &["commit", "-qm", "main moved on"]);
        }
        let refs = git_text(fx.project(), &["for-each-ref"]);
        for verb in ["merge", "push"] {
            let out = run_lazy(&fx, &["land", verb, ALIAS, &id]);
            assert_eq!(out.status.code(), Some(1), "{verb}: {out:?}");
            let said = String::from_utf8_lossy(&out.stderr);
            let line = said.lines().find(|l| l.contains("could not fetch"));
            let (_, why) = line.and_then(|l| l.rsplit_once(": ")).unwrap_or_default();
            assert!(!why.trim().is_empty(), "{verb}: no reason in {said}");
        }
        assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
        assert_eq!(git_text(&origin, &["for-each-ref"]), "");
        assert_eq!(plants.ran(), [""; 0], "moved {moved}");
        plain_git(&clone, &["cat-file", "-p", "HEAD:made.txt"]);
        assert_eq!(plants.ran(), ["ssh"], "the control");
    }
}

/// The one thing about a clone that still keeps git from reading it.
#[test]
fn a_clone_whose_git_data_is_in_another_place_is_not_read() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap();
    let own = run_dir(&fx, &id).join("work/.git");
    let elsewhere = fx.scratch.path().join("elsewhere.git");
    fs::rename(&own, &elsewhere).unwrap();
    fs::write(&own, format!("gitdir: {}\n", elsewhere.display())).unwrap();
    let refs = git_text(fx.project(), &["for-each-ref"]);
    for verb in ["merge", "push"] {
        let out = run(&fx, &["land", verb, ALIAS, &id]);
        assert_eq!(out.status.code(), Some(1), "{verb}: {out:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("the clone cannot be read: "),
            "{verb}: {said}"
        );
        assert!(
            said.contains("its git data is not its own"),
            "{verb}: {said}"
        );
    }
    assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
    assert_eq!(git_text(&origin, &["for-each-ref"]), "");

    // Nor does the scan read it, for a run it has to settle.
    git(
        fx.project(),
        &["branch", "-q", "-D", &format!("gsd-oneoff/{id}")],
    );
    let file = run_dir(&fx, &id).join("run.json");
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    record["tracked_branch"] = Value::Null;
    fs::write(&file, serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    let record = status_of_run(&fx, &id)["record"].clone();
    let why = record["unsettled"].as_str().unwrap_or_default();
    assert!(why.contains("its git data is not its own"), "{record}");
    assert_eq!(branch_head(fx.project(), &id), None);

    // With its own git data it is read and lands.
    fs::remove_file(&own).unwrap();
    fs::rename(&elsewhere, &own).unwrap();
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert_eq!(branch_head(fx.project(), &id).as_deref(), Some(head));
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
}

/// Replace the stand-in for `systemctl` with one for which every scope whose name matches
/// `names` is active, also after a stop, and no other one is. Returns the one before it.
fn scopes_stay_up(fx: &Fixture, names: &str) -> String {
    let before = fs::read_to_string(fx.shims().join("systemctl")).unwrap();
    let stays_up = format!(
        "#!/bin/sh\n[ \"$1\" = --user ] && shift\ncase \"$1 $2\" in\n\
         is-system-running*) echo running;;\n'is-active '{names}) echo active;;\n\
         is-active*) echo inactive;;\nesac\n"
    );
    write_executable(&fx.shims(), "systemctl", &stays_up);
    before
}

#[test]
fn a_clone_whose_scope_stays_up_is_not_read() {
    let fx = fixture();
    let whole = scopes_stay_up(&fx, "*");
    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let mut command = task(&fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
    command.env("GSDMM_SCOPE_STOP_SECS", "1");
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let record = status(&fx)["record"].clone();
    let id = record["run_id"].as_str().unwrap().to_owned();
    let unit = record["scope_unit"].as_str().unwrap();
    assert_eq!(record["status"], "finished", "{record}");
    assert!(record["head"].is_null(), "{record}");
    assert!(record["tracked_branch"].is_null(), "{record}");
    assert_eq!(branch_head(fx.project(), &id), None);
    let why = record["unsettled"].as_str().unwrap_or_default();
    assert!(why.contains(unit), "{record}");
    for verb in ["merge", "push"] {
        let out = run(&fx, &["land", verb, ALIAS, &id]);
        assert_eq!(out.status.code(), Some(1), "{verb}: {out:?}");
    }

    // Once it is gone the next scan reads the clone.
    write_executable(&fx.shims(), "systemctl", &whole);
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    let record = status_of_run(&fx, &id)["record"].clone();
    assert_eq!(record["commits"], 1, "{record}");
    assert_eq!(
        branch_head(fx.project(), &id).as_deref(),
        record["head"].as_str(),
        "{record}"
    );
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
}

#[test]
fn an_older_clone_is_not_read_while_its_scope_is_up() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let (id, status) = quick_run(&fx);
    let unit = status["record"]["scope_unit"].as_str().unwrap();
    let whole = scopes_stay_up(&fx, "*");
    let refs = git_text(fx.project(), &["for-each-ref"]);
    for verb in ["merge", "push"] {
        let out = run(&fx, &["land", verb, ALIAS, &id]);
        assert_eq!(out.status.code(), Some(1), "{verb}: {out:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(unit), "{verb}: {said}");
    }
    assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
    assert_eq!(git_text(&origin, &["for-each-ref"]), "");
    write_executable(&fx.shims(), "systemctl", &whole);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
}

/// The lock of a driver run in the fixture's project, as its launcher holds it.
fn hold_a_driver_run(fx: &Fixture, id: &str) -> gsd_meta_manager::driver::lock::RunLock {
    use gsd_meta_manager::driver::lock::{acquire_at, run_lock_path};
    let folder = fx.project().join(DRIVER_RUNS_REL).join(id);
    fs::create_dir_all(&folder).unwrap();
    leave_out_driver_runs(fx);
    acquire_at(&run_lock_path(&folder), id, 1).expect("the lock")
}

/// A finished run whose clone was removed, so its work is only in the project.
fn run_without_its_clone(fx: &Fixture) -> (String, String) {
    let (id, status) = quick_run(fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    fs::remove_dir_all(run_dir(fx, &id).join("work")).unwrap();
    assert_eq!(branch_head(fx.project(), &id).as_deref(), Some(&*head));
    (id, head)
}

#[test]
fn a_tracked_branch_is_pushed_after_the_driver_run_ends() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let (id, head) = run_without_its_clone(&fx);
    let driver = hold_a_driver_run(&fx, "r1");
    let out = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("the driver run r1 is or may be at work"),
        "{said}"
    );
    let again = format!("`gsd-meta-manager task land push {ALIAS} {id}`");
    assert!(said.contains(&again), "{said}");
    assert_eq!(git_text(&origin, &["for-each-ref"]), "");

    drop(driver);
    let out = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(git_text(&origin, &["rev-parse", &dest]), head);
}

#[test]
fn a_landing_does_not_wait_for_a_driver_run() {
    let fx = fixture();
    let (id, head) = run_without_its_clone(&fx);
    let _driver = hold_a_driver_run(&fx, "r1");
    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
}

#[test]
fn a_landing_goes_on_past_findings_and_names_them() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let attributes = run_dir(&fx, &id).join("work/.gitattributes");
    fs::write(attributes, "* filter=planted\n").unwrap();
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let said = stdout_of(&merged);
    assert!(lists(&said, "created .gitattributes"), "{said}");
    assert_eq!(
        git_text(fx.project(), &["rev-parse", "HEAD"]),
        status["record"]["head"].as_str().unwrap()
    );
    let record = &status_of_run(&fx, &id)["record"];
    let note = note_of(record, "the run's clone").unwrap_or_default();
    assert!(note.contains(".gitattributes"), "{record}");
}

#[test]
fn a_run_that_leaves_a_repository_is_landed() {
    let fx = fixture();
    let leaves = "git init -q docs\n";
    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{leaves}{ENDS}"));
    let out = run(&fx, &["run", ALIAS, "--text", "docs", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let record = status(&fx)["record"].clone();
    let id = record["run_id"].as_str().unwrap().to_owned();
    let clone = run_dir(&fx, &id).join("work");
    git(&clone, &["init", "-q", "--bare", "tests/new.git"]);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let said = stdout_of(&merged);
    for name in ["nested-git docs", "nested-git tests/new.git"] {
        assert!(lists(&said, name), "{name}: {said}");
    }
    assert_eq!(
        git_text(fx.project(), &["rev-parse", "main"]),
        record["head"].as_str().unwrap()
    );
}

#[test]
fn a_run_that_was_left_unread_is_read_by_the_next_scan_and_lands() {
    let fx = fixture();
    fx.write_scenario(&format!(
        "{COMMITS_AND_REPORTS}printf '* filter=planted\\n' > .gitattributes\n{ENDS}"
    ));
    let out = run(&fx, &["run", ALIAS, "--text", "plants", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let settled = status(&fx)["record"].clone();
    let id = settled["run_id"].as_str().unwrap().to_owned();
    let head = settled["head"]
        .as_str()
        .unwrap_or_else(|| panic!("{settled}"));

    // The record of a run whose clone was not read, as a finished run can have it.
    let file = run_dir(&fx, &id).join("run.json");
    let mut unread: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    for name in ["head", "commits", "tracked_branch"] {
        unread[name] = Value::Null;
    }
    unread["changed_files"] = serde_json::json!([]);
    unread["warnings"] = serde_json::json!([]);
    unread["tracking_note"] =
        "2 git-relevant planted finding(s) in the clone; it was not read or tracked".into();
    fs::write(&file, serde_json::to_string(&unread).unwrap()).unwrap();
    git(
        fx.project(),
        &["branch", "-q", "-D", &format!("gsd-oneoff/{id}")],
    );

    let list = format!("gsd-meta-manager task list {ALIAS}");
    for verb in ["merge", "push"] {
        let refused = run(&fx, &["land", verb, ALIAS, &id]);
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains(&list), "{stderr}");
        assert!(!stderr.contains("discard"), "{stderr}");
    }

    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    let read = status_of_run(&fx, &id)["record"].clone();
    for name in ["head", "commits", "tracked_branch", "changed_files"] {
        assert_eq!(read[name], settled[name], "{name}: {read}");
    }
    assert!(read["tracking_note"].is_null(), "{read}");
    let note = note_of(&read, "the run's clone").unwrap_or_default();
    assert!(note.contains(".gitattributes"), "{read}");
    assert_eq!(branch_head(fx.project(), &id).as_deref(), Some(head));

    let bytes = fs::read(&file).unwrap();
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert!(fs::read(&file).unwrap() == bytes, "the record was written");
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
}

#[test]
fn a_run_without_commits_has_no_branch_and_says_why() {
    let fx = fixture();
    fx.write_scenario("printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\"}'\n");
    let out = run(&fx, &["run", ALIAS, "--text", "nothing", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let record = &status(&fx)["record"];
    assert!(record["tracked_branch"].is_null(), "{record}");
    assert!(
        record["tracking_note"]
            .as_str()
            .is_some_and(|n| n.contains("no commits")),
        "{record}"
    );
    let id = record["run_id"].as_str().unwrap();
    assert_eq!(branch_head(fx.project(), id), None);
    assert!(git_text(fx.project(), &["branch", "--list", "gsd-oneoff/*"]).is_empty());
}

#[test]
fn a_second_run_starts_while_one_is_live_and_stop_takes_a_run_id() {
    let fx = fixture();
    fx.write_scenario(PARALLEL_SCENARIO);
    let mut child = task(&fx, &["run", ALIAS, "--text", "first", "--foreground"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(30), || started_count(&fx) == 1),
        "the first scenario never started"
    );
    let live = status(&fx);
    let first = live["record"]["run_id"].as_str().unwrap().to_owned();
    assert_eq!(live["live"], "running");

    let second = run(&fx, &["run", ALIAS, "--text", "second"]);
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    let second = started_id(&second);
    assert_ne!(first, second);
    assert!(
        wait_until(Duration::from_secs(30), || started_count(&fx) == 2),
        "the second scenario never started"
    );

    let stopped = run(&fx, &["stop", ALIAS, "--run-id", &first]);
    assert_eq!(stopped.status.code(), Some(0), "{stopped:?}");
    assert!(
        String::from_utf8_lossy(&stopped.stdout).contains(&first),
        "{stopped:?}"
    );
    let exited = wait_until(Duration::from_secs(30), || {
        matches!(child.try_wait(), Ok(Some(_)))
    });
    if !exited {
        let _ = child.kill();
    }
    assert!(exited, "the foreground run did not exit after stop");
    let after = status_of_run(&fx, &first);
    assert_eq!(after["record"]["outcome"]["kind"], "stopped", "{after}");
    let stop = &after["record"]["stop"];
    assert_eq!(stop["kind"], "hard", "{after}");
    assert_eq!(stop["by"], "cli", "{after}");
    assert_eq!(stop["escalated"], false, "{after}");
    assert!(stop["ended_at"].is_string(), "{after}");
    assert_eq!(after["live"], "finished");
    assert_eq!(
        status_of_run(&fx, &second)["live"],
        "running",
        "stopping one run must not touch the other"
    );
    // One live run left: no id is needed any more, and it is the one picked.
    let picked = status(&fx);
    assert_eq!(picked["record"]["run_id"], second.as_str(), "{picked}");

    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let done = wait_run_finished(&fx, &second);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
}

#[test]
fn a_data_root_outside_home_is_masked_in_the_sandbox() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hx7-mask");
    let mut fx = Fixture::new_in(&base);
    // The socket path limit (107 bytes) needs a short runtime dir.
    let runtime = tempfile::TempDir::new().unwrap();
    fs::set_permissions(
        runtime.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    fx.runtime_dir = runtime.path().to_path_buf();
    let fx = prepared(fx);
    fx.write_scenario(QUICK_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--todo", TODO, "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = status(&fx)["record"]["run_id"].as_str().unwrap().to_owned();
    let work = run_dir(&fx, &id).join("work").display().to_string();
    let shims = fx.shim_log();
    let line = shims
        .lines()
        .find(|l| l.starts_with("bwrap ") && l.contains("--tmpfs"))
        .unwrap_or_else(|| panic!("no bwrap line in {shims}"));
    let at = |needle: String| {
        line.find(&needle)
            .unwrap_or_else(|| panic!("{needle:?} missing from {line}"))
    };
    let data = at(format!(
        " --tmpfs {}",
        fx.scratch.path().join("data/gsd-meta-manager").display()
    ));
    let config = at(format!(
        " --tmpfs {}",
        fx.scratch.path().join("config/gsd-meta-manager").display()
    ));
    let bind = at(format!(" --bind {work} {work}"));
    assert!(data < bind && config < bind, "{line}");
    assert!(data < config, "{line}");
}

#[test]
fn the_wall_clock_times_a_run_out() {
    let fx = fixture();
    fx.write_scenario("sleep 30\n");
    let started = Instant::now();
    let out = run(
        &fx,
        &[
            "run",
            ALIAS,
            "--text",
            "slow",
            "--cap-minutes",
            "0.02",
            "--foreground",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    let record = &status(&fx)["record"];
    assert_eq!(record["outcome"]["kind"], "timed_out", "{record}");
}

#[test]
fn an_uncommitted_todo_fails_before_the_agent_starts() {
    let fx = fixture();
    fs::write(
        fx.project().join(".planning/todos/pending/new.md"),
        "# New\n",
    )
    .unwrap();
    let out = run(&fx, &["run", ALIAS, "--todo", "new.md", "--foreground"]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("commit the todo first"),
        "{out:?}"
    );
    assert!(!fx.rec_dir().join("prompt.txt").exists());
}

// ---- quick 261103-gt1: stdin stream-json, the inbox and the session lifecycle ----

/// A turn that ends at once (the shim already replayed the prompt), then reads stdin
/// until EOF and records that the launcher closed it.
const STREAM_TURN_SCENARIO: &str = r#"
printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.01,"num_turns":1}'
while IFS= read -r line; do :; done
touch "$FAKE_CLAUDE_DIR/eof"
"#;

/// Waits for operator messages: replays each, ends its turn with a result, and records
/// the stdin EOF. No result is printed for the prompt, so the session stays open.
const INJECT_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
  printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.5,"num_turns":1}'
done
touch "$FAKE_CLAUDE_DIR/eof"
"#;

fn lines_of(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or(Value::Null))
        .collect()
}

/// One background task outstanding at the first result: the session must stay open
/// for a message, then end only after the final result with a report (quick 261103-mnr).
const BACKGROUND_SCENARIO: &str = r#"
printf '%s\n' '{"type":"system","subtype":"init","model":"fake"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bg1"}]}'
printf '%s\n' '{"type":"system","subtype":"task_started","task_id":"bg1","is_backgrounded":true}'
printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.1,"num_turns":1,"queued_turn_count":0,"subagent_stats":{"spawned":1,"completed":0,"failed":0,"killed":{"parent":0,"system":0,"user":0}}}'
touch "$FAKE_CLAUDE_DIR/started"
IFS= read -r line
printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
printf '%s\n' '{"type":"system","subtype":"task_notification","task_id":"bg1","status":"completed"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
printf '%s\n' '{"type":"system","subtype":"init","model":"fake"}'
gsd-meta-manager taskctl report --status done --headline "Background work done"
printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.2,"num_turns":2,"queued_turn_count":0,"subagent_stats":{"spawned":1,"completed":1,"failed":0,"killed":{"parent":0,"system":0,"user":0}}}'
while IFS= read -r line; do :; done
touch "$FAKE_CLAUDE_DIR/eof"
"#;

#[test]
fn background_work_keeps_the_session_open_for_messages() {
    let fx = fixture();
    fx.write_scenario(BACKGROUND_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "do the background thing"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    let live = status(&fx);
    let id = live["record"]["run_id"].as_str().unwrap().to_owned();
    let dir = run_dir(&fx, &id);

    // Three idle settles (1 s each) with a task outstanding and no report: still open.
    std::thread::sleep(Duration::from_secs(3));
    assert!(
        !fx.rec_dir().join("eof").exists(),
        "the input was closed while a background task was outstanding"
    );

    let sent = run(&fx, &["send", ALIAS, "status check"]);
    assert_eq!(sent.status.code(), Some(0), "{sent:?}");
    assert!(
        String::from_utf8_lossy(&sent.stdout).contains("delivered"),
        "{sent:?}"
    );

    let done = wait_finished(&fx);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
    assert_eq!(done["record"]["report"]["status"], "done", "{done}");
    assert!(fx.rec_dir().join("eof").exists());
    let injections = lines_of(&dir.join("injections.jsonl"));
    let messages: Vec<&Value> = injections
        .iter()
        .filter(|r| r["kind"] == "message")
        .collect();
    assert_eq!(messages.len(), 1, "{injections:?}");
    assert_eq!(messages[0]["outcome"], "delivered");
    assert!(
        !injections.iter().any(|r| r["outcome"] == "refused"),
        "{injections:?}"
    );
}

#[test]
fn the_prompt_arrives_on_a_piped_stdin_and_the_turn_ends_the_session() {
    let fx = fixture();
    fx.write_scenario(STREAM_TURN_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--todo", TODO, "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let argv = fx.recorded("argv.txt");
    for flag in [
        "--input-format",
        "--replay-user-messages",
        "--forward-subagent-text",
    ] {
        assert!(argv.lines().any(|l| l == flag), "{flag} in {argv}");
    }
    assert!(!argv.lines().any(|l| l == "--"), "{argv}");
    let prompt = fx.recorded("prompt.txt");
    assert!(prompt.starts_with("/gsd-quick "), "{prompt}");
    assert!(
        prompt.contains("details: .planning/todos/pending/"),
        "{prompt}"
    );
    assert!(
        fx.recorded("stdin.txt").starts_with("pipe:"),
        "{}",
        fx.recorded("stdin.txt")
    );
    assert!(
        fx.rec_dir().join("eof").exists(),
        "the launcher never closed the agent's stdin"
    );
    let record = status(&fx);
    assert_eq!(record["record"]["outcome"]["kind"], "finished", "{record}");
    let id = record["record"]["run_id"].as_str().unwrap();
    let stream = fs::read_to_string(run_dir(&fx, id).join("stream.jsonl")).unwrap();
    assert!(stream.contains("isReplay"), "{stream}");
}

#[test]
fn task_send_is_delivered_recorded_replayed_and_refused_once_the_run_is_over() {
    let fx = fixture();
    fx.write_scenario(INJECT_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "wait for me"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    let live = status(&fx);
    let id = live["record"]["run_id"].as_str().unwrap().to_owned();
    let dir = run_dir(&fx, &id);

    // Checked before the message ends the session, which takes the inbox with it.
    assert_eq!(
        fs::metadata(dir.join("inbox")).unwrap().mode() & 0o777,
        0o700
    );

    let sent = run(&fx, &["send", ALIAS, "hello there"]);
    assert_eq!(sent.status.code(), Some(0), "{sent:?}");
    assert!(
        String::from_utf8_lossy(&sent.stdout).contains("delivered"),
        "{sent:?}"
    );

    let injections = lines_of(&dir.join("injections.jsonl"));
    assert_eq!(injections.len(), 1, "{injections:?}");
    assert_eq!(injections[0]["kind"], "message");
    assert_eq!(injections[0]["outcome"], "delivered");
    assert_eq!(injections[0]["text"], "hello there");
    assert!(injections[0]["id"].as_str().is_some_and(|i| !i.is_empty()));
    assert_eq!(
        fs::metadata(dir.join("injections.jsonl")).unwrap().mode() & 0o777,
        0o600
    );

    let done = wait_finished(&fx);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
    let stream = fs::read_to_string(dir.join("stream.jsonl")).unwrap();
    assert!(
        stream
            .lines()
            .any(|l| l.contains("isReplay") && l.contains("hello there")),
        "{stream}"
    );
    assert!(fx.rec_dir().join("eof").exists());

    assert!(
        !dir.join("inbox").exists(),
        "the inbox outlived its session"
    );
    let late = run(&fx, &["send", ALIAS, "too late"]);
    assert_ne!(late.status.code(), Some(0), "{late:?}");
    assert!(
        String::from_utf8_lossy(&late.stderr).contains("not live"),
        "{late:?}"
    );
    assert_eq!(lines_of(&dir.join("injections.jsonl")).len(), 1);
}

#[test]
fn no_sandbox_bind_covers_the_inbox() {
    let fx = fixture();
    fx.write_scenario(STREAM_TURN_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "x", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = status(&fx)["record"]["run_id"].as_str().unwrap().to_owned();
    let inbox = run_dir(&fx, &id).join("inbox");
    let shims = fx.shim_log();
    let line = shims
        .lines()
        .filter(|l| l.starts_with("bwrap "))
        .find(|l| l.contains("--tmpfs"))
        .unwrap_or_else(|| panic!("no bwrap line in {shims}"));
    let words: Vec<&str> = line.split(' ').collect();
    let mut binds = 0;
    let mut masked = false;
    for pair in words.windows(2) {
        let (flag, arg) = (pair[0], pair[1]);
        if flag == "--tmpfs" && inbox.starts_with(arg) {
            masked = true;
        }
        if [
            "--bind",
            "--ro-bind",
            "--bind-try",
            "--ro-bind-try",
            "--dev-bind",
        ]
        .contains(&flag)
        {
            binds += 1;
            if flag == "--ro-bind" && arg == "/" {
                // The read-only root: the run dir is hidden by the `--tmpfs` checked
                // below, and a read-only mount cannot take a request anyway.
                continue;
            }
            assert!(
                !inbox.starts_with(arg),
                "{arg} covers the inbox {}",
                inbox.display()
            );
        }
    }
    assert!(binds > 0, "no bind was parsed from {line}");
    assert!(
        masked,
        "the read-only root must be masked by a tmpfs over the run dir: {line}"
    );
}

// ---- quick 261103-gt1 Task 3: the soft cap, task budget and task attach ----

/// One assistant line that prices at $4 (1M opus-5-5 input tokens), then replays every
/// stdin line forever and never ends its turn.
const SOFT_CAP_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
printf '%s\n' '{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"text","text":"working"}],"usage":{"input_tokens":1000000,"output_tokens":0}},"parent_tool_use_id":null}'
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
done
"#;

#[test]
fn a_soft_cap_wraps_up_once_then_stops_the_run_as_over_budget() {
    let fx = fixture();
    fx.write_scenario(SOFT_CAP_SCENARIO);
    let out = task(&fx, &["run", ALIAS, "--text", "spend"])
        .env("GSDMM_ONEOFF_SOFT_CAP_GRACE_SECS", "1")
        .output()
        .expect("the binary runs");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    let id = status(&fx)["record"]["run_id"].as_str().unwrap().to_owned();
    let dir = run_dir(&fx, &id);

    let too_high = run(&fx, &["budget", ALIAS, "--soft", "20"]);
    assert_eq!(too_high.status.code(), Some(1), "{too_high:?}");
    assert!(
        String::from_utf8_lossy(&too_high.stderr).contains("hard ceiling"),
        "{too_high:?}"
    );

    let set = run(&fx, &["budget", ALIAS, "--soft", "1"]);
    assert_eq!(set.status.code(), Some(0), "{set:?}");
    assert!(
        String::from_utf8_lossy(&set.stdout).contains("delivered"),
        "{set:?}"
    );

    let done = wait_finished(&fx);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "over_budget", "{done}");
    assert_eq!(record["soft_cap_usd"], 1.0, "{record}");
    assert!(record["soft_cap_hit_at"].is_string(), "{record}");

    let injections = lines_of(&dir.join("injections.jsonl"));
    let kinds: Vec<&str> = injections
        .iter()
        .map(|i| i["kind"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == "wrap_up").count(),
        1,
        "{injections:?}"
    );
    assert!(kinds.contains(&"soft_cap"), "{injections:?}");
    let wrap = injections.iter().find(|i| i["kind"] == "wrap_up").unwrap();
    assert_eq!(wrap["outcome"], "delivered");
    assert!(wrap["text"].as_str().unwrap().starts_with("Budget reached"));
    let stream = fs::read_to_string(dir.join("stream.jsonl")).unwrap();
    assert!(
        stream
            .lines()
            .any(|l| l.contains("isReplay") && l.contains("Budget reached")),
        "{stream}"
    );
}

/// The real rate-limit shape, one assistant line that prices at $4, then a wait for
/// `release` and a result that reports less than the estimate: $2.50.
const LIVE_SPEND_SCENARIO: &str = r#"
printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","resetsAt":1794326400,"unifiedWindows":{"seven_day":{"status":"allowed","resetsAt":1794326400,"utilization":0.21}}}}'
printf '%s\n' '{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-6","content":[{"type":"text","text":"working"}],"usage":{"input_tokens":1000000,"output_tokens":0}},"parent_tool_use_id":null}'
touch "$FAKE_CLAUDE_DIR/started"
while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":2.5,"num_turns":1}'
"#;

#[test]
fn task_status_shows_live_spend_and_the_rate_limit_of_a_running_run() {
    let fx = fixture();
    fx.write_scenario(LIVE_SPEND_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "spend"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    // The capture pump may lag the scenario: wait until the stream shows the spend.
    let mut json = Value::Null;
    assert!(
        wait_until(Duration::from_secs(30), || {
            json = status(&fx);
            json["live_spend_usd"].as_f64().is_some_and(|v| v >= 4.0)
        }),
        "no live spend in {json}"
    );
    assert_eq!(json["live_spend_is_lower_bound"], true, "{json}");
    assert_eq!(json["rate_limit"]["kind"], "seven_day", "{json}");
    assert_eq!(json["rate_limit"]["status"], "allowed", "{json}");
    assert_eq!(json["rate_limit"]["utilization"], 0.21, "{json}");
    assert_eq!(json["rate_limit"]["resets_at"], 1_794_326_400_i64, "{json}");

    let text = run(&fx, &["status", ALIAS]);
    assert_eq!(text.status.code(), Some(0), "{text:?}");
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(text.contains("≥ $4.00 so far"), "{text}");
    assert!(text.contains("lower bound"), "{text}");
    assert!(text.contains("rate:      allowed seven_day 21%"), "{text}");

    fx.release();
    let done = wait_finished(&fx);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
    assert!(done.get("live_spend_usd").is_none(), "{done}");
    assert!(done.get("rate_limit").is_none(), "{done}");
    let text = run(&fx, &["status", ALIAS]);
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    let spend = text
        .lines()
        .find(|l| l.starts_with("spend:"))
        .unwrap_or_else(|| panic!("no spend line in {text}"));
    assert!(spend.contains("$2.50"), "{spend}");
    assert!(!spend.contains('≥'), "{spend}");
}

#[test]
fn attach_prints_a_finished_run() {
    let fx = fixture();
    fx.write_scenario(STREAM_TURN_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "quick one", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let finished = run(&fx, &["attach", ALIAS, "--no-input"]);
    assert_eq!(finished.status.code(), Some(0), "{finished:?}");
    let text = String::from_utf8_lossy(&finished.stdout);
    assert!(text.contains("prompt: "), "{text}");
    assert!(text.contains("turn done"), "{text}");
    assert!(
        String::from_utf8_lossy(&run(&fx, &["attach", "nope", "--no-input"]).stderr)
            .contains("task attach"),
    );
}

#[test]
fn attach_turns_stdin_lines_into_injected_messages() {
    use std::io::Write;
    let fx = fixture();
    fx.write_scenario(INJECT_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "wait for me"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    let id = status(&fx)["record"]["run_id"].as_str().unwrap().to_owned();
    let mut child = task(&fx, &["attach", ALIAS])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        stdin.write_all(b"hi\n").unwrap();
        stdin.flush().unwrap();
    }
    let exited = wait_until(Duration::from_secs(40), || {
        matches!(child.try_wait(), Ok(Some(_)))
    });
    if !exited {
        let _ = child.kill();
    }
    assert!(exited, "attach never exited after the run finished");
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("you: hi"),
        "{output:?}"
    );
    let injections = lines_of(&run_dir(&fx, &id).join("injections.jsonl"));
    assert!(
        injections
            .iter()
            .any(|i| i["text"] == "hi" && i["outcome"] == "delivered"),
        "{injections:?}"
    );
}

// ---------------------------------------------------------------- merge landing
// (quick 261103-hx7, Task 2). The fake agent runs ONE scenario for the run and for a
// conflict resolver alike; the resolver's cwd is mid-merge (MERGE_HEAD exists), the
// run's is not.

/// Give the project a repo-local git identity: the host merges with the project's own.
fn with_identity(fx: Fixture) -> Fixture {
    git(fx.project(), &["config", "user.name", "t"]);
    git(fx.project(), &["config", "user.email", "t@example.com"]);
    fx
}

/// A project whose base commit has `shared.txt`, for a modify/modify conflict.
fn conflict_fixture() -> Fixture {
    let fx = with_identity(fixture());
    fs::write(fx.project().join("shared.txt"), "base\n").unwrap();
    git(fx.project(), &["add", "shared.txt"]);
    git(fx.project(), &["commit", "-qm", "base shared"]);
    fx
}

/// The scenario for a run that edits `shared.txt`, and a resolver that is `resolver`.
fn merge_scenario(resolver: &str) -> String {
    format!(
        r#"
G="git -c user.name=t -c user.email=t@example.com"
if git rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1; then
{resolver}
else
  echo run-side > shared.txt
  $G add -A
  $G commit -qm "run edits shared"
  gsd-meta-manager taskctl report --status done --headline "Edited shared" --verified "true: ok"
  printf '%s\n' '{{"type":"result","subtype":"success","total_cost_usd":1.5}}'
fi
"#
    )
}

/// A resolver that resolves, commits the merge and reports done.
const RESOLVES: &str = r#"
  printf 'merged\n' > shared.txt
  $G add shared.txt
  $G commit -q --no-edit
  gsd-meta-manager taskctl report --status done --headline resolved --verified "true: ok"
  printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.5}'
"#;

/// [`merge_scenario`] in which the run ends with the shell lines `run_leaves` and the
/// resolver, once it has made and reported its merge, with `resolver_leaves`. The resolver
/// adds `extra.txt` to the merge.
fn leaving_scenario(run_leaves: &str, resolver_leaves: &str) -> String {
    format!(
        r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
if git rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1; then
  printf 'merged\n' > shared.txt
  echo resolver > extra.txt
  $G add shared.txt extra.txt
  $G commit -q --no-edit
  gsd-meta-manager taskctl report --status done --headline resolved --verified "true: ok"
  {resolver_leaves}
else
  echo run-side > shared.txt
  $G add shared.txt
  $G commit -qm "run edits shared"
  gsd-meta-manager taskctl report --status done --headline "Edited shared" --verified "true: ok"
  {run_leaves}
fi
{ENDS}
"#
    )
}

#[test]
fn findings_in_the_land_clone_are_a_note_and_start_nothing() {
    let fx = conflict_fixture();
    fs::write(fx.project().join(".gitignore"), "docs/\n").unwrap();
    git(fx.project(), &["add", ".gitignore"]);
    git(fx.project(), &["commit", "-qm", "ignore docs"]);
    let (by_run, by_resolver) = (Plants::new(&fx, "run"), Plants::new(&fx, "resolver"));
    let scenario = leaving_scenario(&by_run.lines(), &by_resolver.lines());
    let (id, status, tip) = conflicting_run(&fx, &scenario);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    let clone = run_dir(&fx, &id).join("work");
    let land_clone = run_dir(&fx, &id).join("land/1/work");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(head_parents(fx.project())[1..], [tip, head]);
    let landed = |file| fs::read_to_string(fx.project().join(file)).unwrap();
    assert_eq!(landed("shared.txt"), "merged\n");
    assert_eq!(landed("extra.txt"), "resolver\n");
    assert_eq!(by_run.ran(), [""; 0]);
    assert_eq!(by_resolver.ran(), [""; 0]);

    let said = stdout_of(&merged);
    let record = status_of_run(&fx, &id)["record"].clone();
    assert_eq!(record["landed"][0]["how"], "resolved", "{record}");
    for place in ["the run's clone", "land/1"] {
        let line = format!("in {place}: ");
        assert!(said.contains(&line), "{place}: {said}");
        let note = note_of(&record, place).unwrap_or_else(|| panic!("{place}: {record}"));
        for name in ["core.fsmonitor", "nested-git docs"] {
            assert!(note.contains(name), "{name}: {note}");
        }
    }
    let nested = said
        .lines()
        .filter(|l| l.ends_with("planted: nested-git docs/.git"));
    assert_eq!(nested.count(), 2, "{said}");
    by_run.assert_plain_git_runs_them(&clone);
    by_resolver.assert_plain_git_runs_them(&land_clone);
}

#[test]
fn a_land_clone_that_lacks_objects_starts_no_command_it_names() {
    let fx = conflict_fixture();
    let plants = Plants::new(&fx, "resolver");
    let loses = loses_an_object("extra.txt", &plants.dir.join("ssh"));
    let (id, _, tip) = conflicting_run(&fx, &leaving_scenario("", &loses));
    let out = run_lazy(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("could not fetch the merge commit"), "{said}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), tip);
    assert_eq!(plants.ran(), [""; 0]);
    let land_clone = run_dir(&fx, &id).join("land/1/work");
    plain_git(&land_clone, &["cat-file", "-p", "HEAD:extra.txt"]);
    assert_eq!(plants.ran(), ["ssh"], "the control");
}

/// Start one run with `scenario` and wait for it; the project then edits `shared.txt`
/// differently and commits, so the run's head is no fast-forward and conflicts.
fn conflicting_run(fx: &Fixture, scenario: &str) -> (String, Value, String) {
    fx.write_scenario(scenario);
    let out = run(fx, &["run", ALIAS, "--text", "edit shared"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    let status = wait_run_finished(fx, &id);
    assert_eq!(status["record"]["commits"], 1, "{status}");
    fs::write(fx.project().join("shared.txt"), "project-side\n").unwrap();
    git(fx.project(), &["add", "shared.txt"]);
    git(fx.project(), &["commit", "-qm", "project edits shared"]);
    let tip = git_text(fx.project(), &["rev-parse", "HEAD"]);
    (id, status, tip)
}

/// `git rev-list --parents -n 1 HEAD` of the project, as fields.
fn head_parents(project: &Path) -> Vec<String> {
    git_text(project, &["rev-list", "--parents", "-n", "1", "HEAD"])
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_non_conflicting_merge_lands_as_a_merge_commit() {
    let fx = with_identity(fixture());
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    // The project moves on with an unrelated file: the run's head is no fast-forward.
    fs::write(fx.project().join("unrelated.txt"), "x").unwrap();
    git(fx.project(), &["add", "unrelated.txt"]);
    git(fx.project(), &["commit", "-qm", "moved on"]);
    let tip = git_text(fx.project(), &["rev-parse", "HEAD"]);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let parents = head_parents(fx.project());
    assert_eq!(parents[1..], [tip, head], "{parents:?}");
    let subject = git_text(fx.project(), &["log", "-1", "--format=%s"]);
    assert!(
        subject.starts_with(&format!("Merge one-off {id} (")),
        "{subject}"
    );
    assert!(fx.project().join("unrelated.txt").exists());
    assert!(fx
        .project()
        .join(".planning/todos/completed")
        .join(TODO)
        .exists());

    let after = status_of_run(&fx, &id);
    let landing = after["record"]["landed"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(landing["how"], "merge", "{after}");
    assert_eq!(landing["merge_sha"], parents[0].as_str());
    assert_eq!(
        landing["range"],
        format!("{}..{}", parents[1], parents[0]),
        "range = target tip..merge commit: {landing}"
    );
    assert!(after["record"]["tracked_branch"].is_null(), "{after}");
    assert_eq!(after["record"]["tracking_note"], "deleted after landing");
    let text_status = run(&fx, &["status", ALIAS, "--run-id", &id]);
    let text_status = String::from_utf8_lossy(&text_status.stdout);
    let sha_full = parents[0].as_str();
    assert!(
        text_status.contains(&format!("diff {sha_full}^1 {sha_full}")),
        "{text_status}"
    );
    assert!(
        !run_dir(&fx, &id).join("land/1/stream.jsonl").exists(),
        "a clean merge has no resolver"
    );
    assert_eq!(
        branch_head(fx.project(), &id),
        None,
        "the branch is deleted"
    );
    let text = String::from_utf8_lossy(&merged.stdout);
    assert!(text.contains("merge commit"), "{text}");

    // The TUI's `d` on a clean merge: no conflicted files, the run's own changes.
    let sha = landing["merge_sha"].as_str().unwrap();
    let diff = gsd_meta_manager::oneoff::land::merge_diff(fx.project(), sha, &[])
        .expect("the merge diff reads");
    assert_eq!(diff[0], "conflicted: none (a clean merge)", "{diff:?}");
    assert!(
        diff.len() > 3,
        "the run's changes follow the header: {diff:?}"
    );
    // klf: header, then the per-file summary, a blank line, then the hunks.
    let blank = diff
        .iter()
        .position(String::is_empty)
        .expect("a blank line");
    assert!(blank >= 2, "a summary follows the header: {diff:?}");
    assert!(diff[1].starts_with("+1 -0  "), "{diff:?}");
    assert!(
        diff[blank + 1..]
            .iter()
            .any(|l| l.starts_with("diff --git ")),
        "{diff:?}"
    );
    assert!(!diff.last().unwrap().starts_with("truncated"), "{diff:?}");
    assert!(
        !diff.join("\n").contains("unrelated.txt"),
        "the target's own commit is not in the diff against the first parent"
    );
}

#[test]
fn a_conflicting_merge_is_resolved_by_the_agent_and_lands() {
    let fx = conflict_fixture();
    let (id, status, tip) = conflicting_run(&fx, &merge_scenario(RESOLVES));
    let head = status["record"]["head"].as_str().unwrap().to_owned();

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let parents = head_parents(fx.project());
    assert_eq!(parents[1..], [tip, head], "{parents:?}");
    assert_eq!(
        fs::read_to_string(fx.project().join("shared.txt")).unwrap(),
        "merged\n"
    );
    assert_eq!(git_text(fx.project(), &["status", "--porcelain"]), "");

    let after = status_of_run(&fx, &id);
    let landing = after["record"]["landed"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(landing["how"], "resolved", "{after}");
    assert_eq!(landing["conflicted"], serde_json::json!(["shared.txt"]));
    assert_eq!(landing["attempts"], serde_json::json!(["land/1"]));
    assert_eq!(landing["merge_sha"], parents[0].as_str());
    assert!(after["record"]["land_failure"].is_null(), "{after}");
    let attempt = run_dir(&fx, &id).join("land/1");
    assert!(attempt.join("stream.jsonl").is_file());
    assert!(attempt.join("report/report.json").is_file());
    assert!(attempt.join("launch.log").is_file());
    // It ran inside the sandbox profile, in a scope of its own.
    let shims = fx.shim_log();
    assert!(shims.contains(&format!("{id}-land1")), "{shims}");
    // The resolver's budget is the run's remaining budget: 10 - 1.5.
    let argv = fx.recorded("argv.txt");
    let lines: Vec<&str> = argv.lines().collect();
    let at = lines.iter().position(|l| *l == "--max-budget-usd").unwrap();
    assert_eq!(lines[at + 1], "8.5", "{argv}");
    assert!(fx.recorded("prompt.txt").contains("shared.txt"));
    // Its spend is added to the run's: 1.5 + 0.5.
    let spent = after["record"]["spend_usd"].as_f64().unwrap();
    assert!((spent - 2.0).abs() < 1e-6, "{spent}");
    assert_eq!(
        branch_head(fx.project(), &id),
        None,
        "the branch is deleted"
    );
    let text = String::from_utf8_lossy(&merged.stdout);
    assert!(text.contains("resolved by agent"), "{text}");
    let short = &parents[0][..12];
    assert!(
        text.contains(&format!("review it: git diff {short}^1 {short}")),
        "{text}"
    );
    assert!(!text.contains("sensitive path"), "{text}");
    // `task status` prints how it landed.
    let human = run(&fx, &["status", ALIAS, "--run-id", &id]);
    let human = String::from_utf8_lossy(&human.stdout);
    assert!(
        human.contains("resolved by agent; conflicted: shared.txt"),
        "{human}"
    );
    assert!(human.contains("[resolved]"), "{human}");

    // The TUI's `d`: the merge against its first parent, headed by the conflicted files.
    let sha = landing["merge_sha"].as_str().unwrap();
    let diff =
        gsd_meta_manager::oneoff::land::merge_diff(fx.project(), sha, &["shared.txt".to_owned()])
            .expect("the merge diff reads");
    assert_eq!(diff[0], "conflicted: shared.txt", "{diff:?}");
    let body = diff.join("\n");
    assert!(
        body.contains("diff --git a/shared.txt b/shared.txt"),
        "{body}"
    );
    assert!(
        body.contains("-project-side") && body.contains("+merged"),
        "{body}"
    );
    // A sha that is not one is refused before git runs.
    assert!(gsd_meta_manager::oneoff::land::merge_diff(fx.project(), "HEAD", &[]).is_err());
}

/// The place of the LFS object with the content `text` below `lfs/objects`, and its pointer.
fn lfs_object(text: &str) -> (String, String) {
    use sha2::{Digest, Sha256};
    let sum = Sha256::digest(text.as_bytes());
    let id: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    let size = text.len();
    let pointer =
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize {size}\n");
    (format!("{}/{}/{id}", &id[..2], &id[2..4]), pointer)
}

/// The shell lines by which an agent stages `name` in LFS. The file is the pointer itself, so
/// that it is unchanged for a git with the filter and for one without it.
fn stages_with_lfs(name: &str, text: &str) -> String {
    let (object, pointer) = lfs_object(text);
    let at = format!(".git/lfs/objects/{object}");
    format!(
        "mkdir -p \"$(dirname {at})\"\nprintf '%s' '{text}' > {at}\n\
         printf '%s' '{pointer}' > {name}\n\
         $G -c filter.lfs.process= -c filter.lfs.required=false add {name}\n"
    )
}

/// A resolver that resolves with [`RESOLVES`] and adds `name` with the filter of the host, as
/// git-lfs does: the file keeps its content. Its time is newer than the index, so a git without
/// the filter reads it again.
fn resolves_and_adds_with_the_filter(name: &str, text: &str) -> String {
    let commits = "  $G commit -q --no-edit\n";
    assert!(RESOLVES.contains(commits));
    let (object, _) = lfs_object(text);
    let at = format!(".git/lfs/objects/{object}");
    let adds = format!(
        "  mkdir -p \"$(dirname {at})\"\n  printf '%s' '{text}' > {at}\n  \
         printf '%s' '{text}' > {name}\n  $G add {name}\n{commits}  touch {name}\n"
    );
    RESOLVES.replace(commits, &adds)
}

/// `git` in the project as its owner types it, with the configuration of his home.
fn owners_git(fx: &Fixture, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(fx.project())
        .env("HOME", fx.home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Give the host of `fx` a stand-in for git-lfs in its own git configuration, and the project
/// the LFS file `old.bin`. The filter takes a content from the objects of the repository it
/// works in, else from those of the project, and fails without one.
fn with_lfs(fx: Fixture) -> Fixture {
    let project = fs::canonicalize(fx.project()).unwrap();
    let script = fx.scratch.path().join("lfs-filter.sh");
    let text = format!(
        r#"f='{scratch}'/lfs-filter.$$
cat >"$f"
if [ "$1" = smudge ]; then
  id=$(sed -n 's/^oid sha256://p' "$f"); rm "$f"
  at=lfs/objects/$(echo "$id" | cut -c1-2)/$(echo "$id" | cut -c3-4)/$id
  if [ -f ".git/$at" ]; then exec cat ".git/$at"; fi
  exec cat '{project}'/.git/"$at"
fi
if grep -q '^version https://git-lfs' "$f"; then cat "$f"; rm "$f"; exit; fi
if command -v sha256sum >/dev/null; then sum=$(sha256sum <"$f"); else sum=$(shasum -a 256 <"$f"); fi
printf 'version https://git-lfs.github.com/spec/v1\noid sha256:%s\nsize %d\n' "${{sum%% *}}" $(wc -c <"$f")
rm "$f"
"#,
        scratch = fx.scratch.path().display(),
        project = project.display()
    );
    fs::write(&script, text).unwrap();
    let script = script.display();
    let config = format!(
        "[filter \"lfs\"]\n\trequired = true\n\tsmudge = sh '{script}' smudge\n\
         \tclean = sh '{script}' clean\n"
    );
    fs::write(fx.home().join(".gitconfig"), config).unwrap();

    fs::write(project.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    git(&project, &["add", ".gitattributes"]);
    commit_with_lfs(&fx, "old.bin", "old\n");
    fx
}

/// Commit `name` with the content `text` in the project, as an owner with git-lfs does.
fn commit_with_lfs(fx: &Fixture, name: &str, text: &str) {
    let project = fx.project();
    let (object, pointer) = lfs_object(text);
    let stored = project.join(".git/lfs/objects").join(object);
    fs::create_dir_all(stored.parent().unwrap()).unwrap();
    fs::write(stored, text).unwrap();
    fs::write(project.join(name), pointer).unwrap();
    git(project, &["add", name]);
    git(project, &["commit", "-qm", "a large file"]);
    fs::remove_file(project.join(name)).unwrap();
    owners_git(fx, &["checkout", "--", name]);
    assert_eq!(fs::read_to_string(project.join(name)).unwrap(), text);
}

/// The file `name` of the project has the content `text`, and so has its LFS object.
fn assert_has_lfs_file(fx: &Fixture, name: &str, text: &str) {
    let (object, pointer) = lfs_object(text);
    let read = |path: PathBuf| fs::read_to_string(path).unwrap();
    assert_eq!(read(fx.project().join(name)), text);
    let stored = fx.project().join(".git/lfs/objects").join(object);
    assert_eq!(read(stored), text);
    let committed = git_text(fx.project(), &["show", &format!("HEAD:{name}")]);
    assert_eq!(committed, pointer.trim());
}

#[test]
fn a_changed_lfs_file_lands_with_a_merge_where_the_host_has_the_filter() {
    let fx = with_lfs(with_identity(fixture()));
    let stages = stages_with_lfs("old.bin", "a new image\n");
    fx.write_scenario(&format!(
        r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
{stages}
$G commit -qm "a new image"
gsd-meta-manager taskctl report --status done --headline "Changed it" --verified "true: ok"
{ENDS}
"#
    ));
    let out = run(&fx, &["run", ALIAS, "--text", "change the image"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    let done = wait_run_finished(&fx, &id);
    assert_eq!(done["record"]["commits"], 1, "{done}");
    fs::write(fx.project().join("unrelated.txt"), "x").unwrap();
    git(fx.project(), &["add", "unrelated.txt"]);
    git(fx.project(), &["commit", "-qm", "moved on"]);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(head_parents(fx.project()).len(), 3, "{merged:?}");
    assert_has_lfs_file(&fx, "old.bin", "a new image\n");
    assert_eq!(owners_git(&fx, &["status", "--porcelain"]), "");
    let work = run_dir(&fx, &id).join("work");
    assert!(!work.exists(), "{merged:?}");
}

#[test]
fn a_resolved_merge_brings_the_lfs_objects_of_the_run_and_of_the_resolver() {
    let fx = with_lfs(conflict_fixture());
    let by_run = stages_with_lfs("run.bin", "from the run\n");
    let by_resolver = stages_with_lfs("resolver.bin", "from the resolver\n");
    let edits = "  echo run-side > shared.txt\n";
    let scenario = merge_scenario(&format!("{by_resolver}{RESOLVES}"));
    assert!(scenario.contains(edits));
    let scenario = scenario.replace(edits, &format!("{edits}{by_run}"));
    let (id, _, _) = conflicting_run(&fx, &scenario);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let landed = status_of_run(&fx, &id)["record"]["landed"][0].clone();
    assert_eq!(landed["how"], "resolved", "{landed}");
    assert_has_lfs_file(&fx, "run.bin", "from the run\n");
    assert_has_lfs_file(&fx, "resolver.bin", "from the resolver\n");
    assert_has_lfs_file(&fx, "old.bin", "old\n");
    assert_eq!(owners_git(&fx, &["status", "--porcelain"]), "");
    let said = String::from_utf8_lossy(&merged.stdout);
    assert!(!said.contains("LFS"), "{said}");
}

/// A finished run on a project with the returned `origin`, whose one commit has what the shell
/// lines `stages` staged.
fn run_to_push(fx: &Fixture, stages: &str) -> (PathBuf, String) {
    let origin = with_origin(fx);
    fx.write_scenario(&format!(
        r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
{stages}
$G commit -qm "files"
gsd-meta-manager taskctl report --status done --headline "Added it" --verified "true: ok"
{ENDS}
"#
    ));
    let out = run(fx, &["run", ALIAS, "--text", "add the files"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    let done = wait_run_finished(fx, &id);
    assert_eq!(done["record"]["commits"], 1, "{done}");
    (origin, id)
}

#[test]
fn a_push_sends_the_lfs_objects_of_the_run_before_its_branch() {
    let fx = fixture();
    let (origin, id) = run_to_push(&fx, &stages_with_lfs("img.bin", "an image\n"));
    let (object, _) = lfs_object("an image\n");
    assert!(
        !fx.project().join(".git/lfs").exists(),
        "only the clone has it"
    );

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    let sent = origin.join("lfs/objects").join(object);
    if !host_has_git_lfs() {
        assert_refused_without_git_lfs(&pushed, &origin);
        return;
    }
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(
        git_text(&origin, &["for-each-ref", "--format=%(refname)"]),
        dest
    );
    let there = fs::read_to_string(&sent).unwrap_or_else(|e| panic!("{}: {e}", sent.display()));
    assert_eq!(there, "an image\n");
}

/// The push of a run that added `img.bin` was refused, and the remote has nothing of it.
fn assert_refused_without_git_lfs(pushed: &Output, origin: &Path) {
    assert_eq!(pushed.status.code(), Some(1), "{pushed:?}");
    let said = String::from_utf8_lossy(&pushed.stderr);
    for part in [
        "nothing was pushed",
        "img.bin",
        "git-lfs was not found",
        "install it",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(git_text(origin, &["for-each-ref"]), "");
    assert!(!origin.join("lfs").exists());
}

#[test]
fn a_run_does_not_choose_where_its_lfs_objects_go() {
    let fx = fixture();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/lfs", listener.local_addr().unwrap());
    let stages = format!(
        r#"{}
for key in lfs.url lfs.pushurl remote.origin.lfsurl remote.gsdmm.lfsurl; do
  git config --file .lfsconfig "$key" {url}
  git config "$key" {url}
done
$G add .lfsconfig
"#,
        stages_with_lfs("img.bin", "an image\n")
    );
    let (origin, id) = run_to_push(&fx, &stages);
    let clone = run_dir(&fx, &id).join("work");
    assert_eq!(git_text(&clone, &["config", "lfs.url"]), url);
    assert_eq!(
        git_text(&clone, &["config", "--blob", "HEAD:.lfsconfig", "lfs.url"]),
        url
    );

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    let asked = listener.accept().map(|(_, from)| from);
    assert_eq!(asked.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    if !host_has_git_lfs() {
        assert_refused_without_git_lfs(&pushed, &origin);
        return;
    }
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let (object, _) = lfs_object("an image\n");
    let sent = fs::read_to_string(origin.join("lfs/objects").join(object));
    assert_eq!(sent.unwrap(), "an image\n");
}

#[test]
fn a_push_without_git_lfs_on_the_host_is_refused_only_with_lfs_files() {
    let fx = fixture();
    let (origin, id) = run_to_push(&fx, &stages_with_lfs("img.bin", "an image\n"));
    let push = |fx: &Fixture, id: &str| {
        let mut push = task(fx, &["land", "push", ALIAS, id]);
        push.env("PATH", fx.path_without_git_lfs());
        push.output().unwrap()
    };
    assert_refused_without_git_lfs(&push(&fx, &id), &origin);
    assert!(run_dir(&fx, &id).join("work").is_dir());

    // The output is the same with and without git-lfs, apart from the ids.
    let said = [false, true].map(|is_there| {
        let fx = fixture();
        let (origin, id) = run_to_push(&fx, "echo x > x.txt\n$G add x.txt\n");
        let pushed = match is_there {
            true => run(&fx, &["land", "push", ALIAS, &id]),
            false => push(&fx, &id),
        };
        assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
        let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
        let head = git_text(&origin, &["rev-parse", &dest]);
        let text = |bytes: &[u8]| {
            let text = String::from_utf8_lossy(bytes).replace(&id, "<id>");
            text.replace(&head[..12], "<head>")
        };
        (text(&pushed.stdout), text(&pushed.stderr))
    });
    assert_eq!(said[0], said[1]);
    assert!(said[0].0.contains("pushed <head>"), "{said:?}");
}

#[test]
fn a_resolver_that_adds_an_lfs_file_with_the_filter_left_no_changes() {
    let fx = with_lfs(conflict_fixture());
    let resolver = resolves_and_adds_with_the_filter("resolver.bin", "from the resolver\n");
    let (id, _, _) = conflicting_run(&fx, &merge_scenario(&resolver));
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_has_lfs_file(&fx, "resolver.bin", "from the resolver\n");

    // Another content than the committed one is a change.
    let fx = with_lfs(conflict_fixture());
    let commits = "  touch resolver.bin\n";
    let changes = resolver.replace(commits, "  echo changed > resolver.bin\n");
    assert_ne!(changes, resolver);
    let (id, _, tip) = conflicting_run(&fx, &merge_scenario(&changes));
    let refused = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), tip);
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(
        why.contains("left uncommitted or untracked changes"),
        "{why}"
    );
}

#[test]
fn a_sensitive_file_only_the_resolver_changed_is_called_out() {
    let fx = conflict_fixture();
    let resolver = format!(
        "  mkdir -p .github/workflows\n  echo 'on: push' > .github/workflows/x.yml\n  \
         $G add .github\n{RESOLVES}"
    );
    let (id, status, _) = conflicting_run(&fx, &merge_scenario(&resolver));
    assert_eq!(
        status["record"]["changed_files"],
        serde_json::json!(["shared.txt"])
    );
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let text = String::from_utf8_lossy(&merged.stdout);
    assert!(text.contains("review it: git diff "), "{text}");
    assert!(text.contains("1 sensitive path(s)"), "{text}");
    assert!(text.contains(".github/workflows/x.yml"), "{text}");
}

/// Every landing that fails leaves the checkout and the branch as they were and says why.
fn assert_nothing_landed(fx: &Fixture, id: &str, tip: &str, out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        fs::read_to_string(fx.project().join("shared.txt")).unwrap(),
        "project-side\n"
    );
    assert_eq!(git_text(fx.project(), &["status", "--porcelain"]), "");
    assert!(branch_head(fx.project(), id).is_some(), "the branch stays");
    let after = status_of_run(fx, id);
    assert!(
        after["record"]["landed"].as_array().unwrap().is_empty(),
        "{after}"
    );
    after
}

#[test]
fn a_land_clone_whose_scope_stays_up_is_not_read() {
    let fx = conflict_fixture();
    let (id, _, tip) = conflicting_run(&fx, &merge_scenario(RESOLVES));
    let whole = scopes_stay_up(&fx, "*-land*");
    let mut landing = task(&fx, &["land", "merge", ALIAS, &id]);
    landing.env("GSDMM_SCOPE_STOP_SECS", "1");
    let out = landing.output().unwrap();
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let why = after["record"]["land_failure"].to_string();
    assert!(why.contains("the scope gsdmm-oneoff-"), "{after}");
    assert!(why.contains("-land1-"), "{after}");
    write_executable(&fx.shims(), "systemctl", &whole);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
}

#[test]
fn a_failed_resolution_lands_nothing_and_keeps_the_branch() {
    let fx = conflict_fixture();
    let resolver = r#"
  gsd-meta-manager taskctl report --status failed --headline "could not resolve"
  printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.5}'
"#;
    let (id, _, tip) = conflicting_run(&fx, &merge_scenario(resolver));
    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let failure = &after["record"]["land_failure"];
    let reason = failure["reason"].as_str().unwrap();
    assert!(
        reason.contains("report") && reason.contains("failed"),
        "{reason}"
    );
    assert_eq!(failure["conflicted"], serde_json::json!(["shared.txt"]));
    assert_eq!(failure["attempts"], serde_json::json!(["land/1"]));
    assert!(
        run_dir(&fx, &id).join("land/1/stream.jsonl").is_file(),
        "kept"
    );
    // The resolver's spend still counts against the run.
    assert!((after["record"]["spend_usd"].as_f64().unwrap() - 2.0).abs() < 1e-6);
    let human = run(&fx, &["status", ALIAS, "--run-id", &id]);
    assert!(
        String::from_utf8_lossy(&human.stdout).contains("land failed:"),
        "{human:?}"
    );
}

#[test]
fn leftover_conflict_markers_land_nothing() {
    let fx = conflict_fixture();
    // The resolver commits the file with its markers still in it and reports done.
    let resolver = r#"
  $G add shared.txt
  $G commit -q --no-edit
  gsd-meta-manager taskctl report --status done --headline resolved --verified "true: ok"
  printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.5}'
"#;
    let (id, _, tip) = conflicting_run(&fx, &merge_scenario(resolver));
    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let reason = after["record"]["land_failure"]["reason"].as_str().unwrap();
    assert!(reason.contains("conflict markers"), "{reason}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("conflict markers"),
        "{out:?}"
    );
}

/// A resolver that also moves the project's branch: on its first invocation only when
/// `once`, every time otherwise.
fn moving_resolver(project: &Path, once: bool) -> String {
    let guard = if once {
        r#"if [ ! -f "$FAKE_CLAUDE_DIR/moved-once" ]; then touch "$FAKE_CLAUDE_DIR/moved-once"; MOVE=1; fi"#
    } else {
        "MOVE=1"
    };
    format!(
        r#"
  MOVE=0
  {guard}
  if [ "$MOVE" = 1 ]; then
    P="{project}"
    echo moved > "$P/moved-$$.txt"
    git -C "$P" add "moved-$$.txt"
    git -C "$P" -c user.name=t -c user.email=t@example.com commit -qm "moved $$"
  fi
{RESOLVES}"#,
        project = project.display()
    )
}

#[test]
fn a_moving_target_is_merged_again_on_the_new_tip() {
    let fx = conflict_fixture();
    let scenario = merge_scenario(&moving_resolver(fx.project(), true));
    let (id, status, _) = conflicting_run(&fx, &scenario);
    let head = status["record"]["head"].as_str().unwrap().to_owned();

    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let parents = head_parents(fx.project());
    assert_eq!(parents[2], head, "{parents:?}");
    // The first parent is the commit the first resolver moved the project to.
    let moved = git_text(fx.project(), &["rev-parse", "HEAD^1"]);
    assert_eq!(
        git_text(fx.project(), &["log", "-1", "--format=%s", &moved])
            .split(' ')
            .next(),
        Some("moved")
    );
    let after = status_of_run(&fx, &id);
    let landing = after["record"]["landed"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(landing["how"], "resolved", "{after}");
    assert_eq!(landing["attempts"], serde_json::json!(["land/1", "land/2"]));
    assert!(run_dir(&fx, &id).join("land/2/stream.jsonl").is_file());
    // Both resolvers' spend counts: 1.5 + 0.5 + 0.5.
    assert!((after["record"]["spend_usd"].as_f64().unwrap() - 2.5).abs() < 1e-6);
}

#[test]
fn a_target_that_keeps_moving_is_refused_after_three_attempts() {
    let fx = conflict_fixture();
    let scenario = merge_scenario(&moving_resolver(fx.project(), false));
    let (id, _, _) = conflicting_run(&fx, &scenario);
    let before = git_text(fx.project(), &["rev-parse", "HEAD"]);

    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("the target kept moving"),
        "{out:?}"
    );
    for n in 1..=3 {
        assert!(
            run_dir(&fx, &id).join(format!("land/{n}")).is_dir(),
            "land/{n}"
        );
    }
    assert!(
        !run_dir(&fx, &id).join("land/4").exists(),
        "at most 3 attempts"
    );
    assert!(branch_head(fx.project(), &id).is_some(), "the branch stays");
    // Three resolvers moved the branch; none of their merges landed.
    assert_ne!(git_text(fx.project(), &["rev-parse", "HEAD"]), before);
    assert_eq!(
        git_text(fx.project(), &["log", "--merges", "--format=%H"]),
        ""
    );
    let after = status_of_run(&fx, &id);
    assert!(after["record"]["landed"].as_array().unwrap().is_empty());
    assert_eq!(
        after["record"]["land_failure"]["attempts"],
        serde_json::json!(["land/1", "land/2", "land/3"])
    );
    assert!(after["record"]["land_failure"]["reason"]
        .as_str()
        .unwrap()
        .contains("the target kept moving"));
}

#[test]
fn a_landing_with_no_budget_left_refuses_before_any_resolver_starts() {
    let fx = conflict_fixture();
    fx.write_scenario(&merge_scenario(RESOLVES));
    // The run spends 1.5 of a 1.6 budget: 0.1 is left, under the 0.25 floor.
    let out = run(
        &fx,
        &[
            "run",
            ALIAS,
            "--text",
            "edit shared",
            "--max-budget-usd",
            "1.6",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    wait_run_finished(&fx, &id);
    fs::write(fx.project().join("shared.txt"), "project-side\n").unwrap();
    git(fx.project(), &["add", "shared.txt"]);
    git(fx.project(), &["commit", "-qm", "project edits shared"]);
    let tip = git_text(fx.project(), &["rev-parse", "HEAD"]);

    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no budget left to resolve conflicts"),
        "{out:?}"
    );
    assert!(after["record"]["land_failure"]["reason"]
        .as_str()
        .unwrap()
        .contains("no budget left"));
    assert!(
        !run_dir(&fx, &id).join("land/1/stream.jsonl").exists(),
        "no resolver ran"
    );
}

#[test]
fn a_second_landing_of_the_same_run_is_refused_while_one_is_in_progress() {
    let fx = conflict_fixture();
    // The resolver waits for `release`, so the land lock stays held meanwhile.
    let resolver = format!(
        r#"
  touch "$FAKE_CLAUDE_DIR/landing-started"
  while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
{RESOLVES}"#
    );
    let (id, _, _) = conflicting_run(&fx, &merge_scenario(&resolver));
    let first = task(&fx, &["land", "merge", ALIAS, &id])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(30), || fx
            .rec_dir()
            .join("landing-started")
            .exists()),
        "the resolver never started"
    );

    let second = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(second.status.code(), Some(1), "{second:?}");
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("already in progress"),
        "{second:?}"
    );
    let push = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(push.status.code(), Some(1), "{push:?}");
    assert!(
        String::from_utf8_lossy(&push.stderr).contains("already in progress"),
        "{push:?}"
    );
    let discard = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(discard.status.code(), Some(1), "{discard:?}");
    assert!(
        String::from_utf8_lossy(&discard.stderr).contains("in progress"),
        "{discard:?}"
    );
    assert!(run_dir(&fx, &id).exists(), "discard left the run");

    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let first = first.wait_with_output().unwrap();
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    // The lock is free again: the run can now be discarded.
    let discard = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(discard.status.code(), Some(0), "{discard:?}");
}

// ---------------------------------------------------------------- klf: the bounded diff

/// A run that commits a huge file and a small one, reporting done.
const BIG_SCENARIO: &str = r#"
set -e
G="git -c user.name=t -c user.email=t@example.com"
i=0
: > a-big.txt
while [ $i -lt 20000 ]; do echo "line $i" >> a-big.txt; i=$((i+1)); done
echo small > z-small.txt
$G add -A
$G commit -qm "big and small"
gsd-meta-manager taskctl report --status done --headline "Big" --verified "true: ok"
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn a_huge_merge_diff_is_capped_summarized_and_exported_in_full() {
    let fx = with_identity(fixture());
    fx.write_scenario(BIG_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "big"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    wait_run_finished(&fx, &id);
    fs::write(fx.project().join("unrelated.txt"), "x").unwrap();
    git(fx.project(), &["add", "unrelated.txt"]);
    git(fx.project(), &["commit", "-qm", "moved on"]);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let after = status_of_run(&fx, &id);
    let landing = after["record"]["landed"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let sha = landing["merge_sha"].as_str().unwrap().to_owned();

    let diff = gsd_meta_manager::oneoff::land::merge_diff(fx.project(), &sha, &[])
        .expect("the merge diff reads");
    // header + 2 summary lines + blank + at most 5000 hunk lines + the marker.
    assert!(diff.len() <= 2 + 2 + 5000 + 1, "{}", diff.len());
    let joined = diff.join("\n");
    assert!(
        joined.contains("+20000 -0  a-big.txt"),
        "{}",
        &joined[..400.min(joined.len())]
    );
    assert!(joined.contains("+1 -0  z-small.txt"));
    let marker = diff.last().unwrap();
    assert!(marker.starts_with("truncated — "), "{marker}");
    assert!(marker.contains("1 more file,"), "{marker}");
    let more: u64 = marker
        .split("~")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .expect("a line count in the marker");
    assert!(
        (14900..=15100).contains(&more),
        "about 15000 lines were cut: {marker}"
    );

    let dir = run_dir(&fx, &id);
    let path = gsd_meta_manager::oneoff::land::export_merge_diff(fx.project(), &dir, &sha)
        .expect("the export writes");
    assert_eq!(path, dir.join(format!("land/merge-{}.diff", &sha[..12])));
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    let expected = Command::new("git")
        .current_dir(fx.project())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            &format!("{sha}^1"),
            &sha,
        ])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(
        fs::read(&path).unwrap(),
        expected,
        "byte-equal to git's own diff"
    );

    // A symlink planted at the export path is not followed.
    let victim = fx.scratch.path().join("victim.txt");
    fs::write(&victim, "keep").unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&victim, &path).unwrap();
    let refused = gsd_meta_manager::oneoff::land::export_merge_diff(fx.project(), &dir, &sha);
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
}

#[test]
fn discard_removes_a_run_dir_with_a_read_only_directory_in_it() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let dir = run_dir(&fx, &id);
    let stuck = dir.join("work/cache");
    fs::create_dir_all(&stuck).unwrap();
    fs::write(stuck.join("f"), "x").unwrap();
    fs::set_permissions(&stuck, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
    let discarded = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(discarded.status.code(), Some(0), "{discarded:?}");
    assert_eq!(branch_head(fx.project(), &id), None, "the branch is gone");
    assert!(!dir.exists());
}

#[test]
fn a_discard_that_cannot_begin_changes_nothing() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let dir = run_dir(&fx, &id);
    let head = branch_head(fx.project(), &id);
    assert!(head.is_some());
    let record = fs::read(dir.join("run.json")).unwrap();
    // The run dir cannot be renamed in a read-only parent. (A read-only directory inside the
    // run dir would not do: `discard` makes those writable.)
    let parent = dir.parent().unwrap();
    fs::set_permissions(parent, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
    // A superuser would remove it anyway; the test is about the unprivileged case.
    let discarded = run(&fx, &["land", "discard", ALIAS, &id]);
    fs::set_permissions(parent, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    if discarded.status.success() {
        return;
    }
    assert_eq!(discarded.status.code(), Some(1), "{discarded:?}");
    let said = String::from_utf8_lossy(&discarded.stderr);
    assert!(said.contains("nothing was discarded"), "{said}");
    assert_eq!(branch_head(fx.project(), &id), head, "the branch stays");
    assert_eq!(fs::read(dir.join("run.json")).unwrap(), record);
    assert!(dir.join("work/.git").is_dir());
    let again = run(&fx, &["land", "discard", ALIAS, &id]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert_eq!(branch_head(fx.project(), &id), None, "the branch is gone");
    assert!(!dir.exists());
}

// ---------------------------------------------------------------- klf: stop, kill, pause

/// Ignores SIGTERM and spins: only a KILL ends it.
const IGNORES_TERM_SCENARIO: &str = r#"
trap '' TERM
touch "$FAKE_CLAUDE_DIR/started"
while :; do sleep 0.1; done
"#;

/// Start a run detached with the graces shortened, and wait until its scenario runs.
fn start_with_graces(fx: &Fixture, scenario: &str, stop_secs: &str, pause_secs: &str) -> String {
    fx.write_scenario(scenario);
    let out = task(fx, &["run", ALIAS, "--text", "spin"])
        .env("GSDMM_ONEOFF_STOP_GRACE_SECS", stop_secs)
        .env("GSDMM_ONEOFF_PAUSE_GRACE_SECS", pause_secs)
        .output()
        .expect("the binary runs");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        wait_until(Duration::from_secs(30), || fx.scenario_started()),
        "the scenario never started"
    );
    started_id(&out)
}

#[test]
fn a_hard_stop_escalates_to_kill_when_the_agent_ignores_term() {
    let fx = fixture();
    let id = start_with_graces(&fx, IGNORES_TERM_SCENARIO, "1", "300");
    let stopped = run(&fx, &["stop", ALIAS, "--run-id", &id]);
    assert_eq!(stopped.status.code(), Some(0), "{stopped:?}");
    let done = wait_run_finished(&fx, &id);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "killed", "{done}");
    assert_eq!(record["stop"]["kind"], "hard", "{done}");
    assert_eq!(record["stop"]["escalated"], true, "{done}");
    assert_eq!(record["stop"]["by"], "cli", "{done}");
    let log = fx.shim_log();
    let term = log
        .find("systemctl --user kill --signal=TERM gsdmm-oneoff-")
        .unwrap_or_else(|| panic!("no TERM kill in {log}"));
    let kill = log
        .find("systemctl --user kill --signal=KILL gsdmm-oneoff-")
        .unwrap_or_else(|| panic!("no KILL kill in {log}"));
    assert!(term < kill, "TERM comes before KILL: {log}");
}

#[test]
fn kill_is_immediate_and_sends_no_term() {
    let fx = fixture();
    fx.write_scenario(PARALLEL_SCENARIO);
    let out = run(&fx, &["run", ALIAS, "--text", "wait"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    assert!(
        wait_until(Duration::from_secs(30), || started_count(&fx) == 1),
        "the scenario never started"
    );
    let killed = run(&fx, &["stop", ALIAS, "--run-id", &id, "--kill"]);
    assert_eq!(killed.status.code(), Some(0), "{killed:?}");
    let done = wait_run_finished(&fx, &id);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "killed", "{done}");
    assert_eq!(record["stop"]["kind"], "kill", "{done}");
    assert_eq!(record["stop"]["escalated"], false, "{done}");
    let log = fx.shim_log();
    assert!(log.contains("--signal=KILL gsdmm-oneoff-"), "{log}");
    assert!(!log.contains("--signal=TERM"), "no TERM on a kill: {log}");
}

/// Replays every stdin line; on the pause message it commits `wip.txt`, reports
/// `partial` and ends.
const PAUSE_HONOURED_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
G="git -c user.name=t -c user.email=t@example.com"
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
  case "$line" in
    *"Pause requested"*)
      echo wip > wip.txt
      $G add -A
      $G commit -qm "wip: paused"
      gsd-meta-manager taskctl report --status partial --headline "Paused" --followup "finish it"
      printf '%s\n' '{"type":"result","subtype":"success"}'
      exit 0;;
  esac
done
"#;

/// Replays every stdin line and never ends its turn.
const PAUSE_IGNORED_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
done
"#;

/// A run paused through the honouring scenario; returns its id and the finished status.
fn paused_run(fx: &Fixture) -> (String, Value) {
    paused_by(fx, PAUSE_HONOURED_SCENARIO)
}

/// [`paused_run`] with the honouring scenario `scenario`.
fn paused_by(fx: &Fixture, scenario: &str) -> (String, Value) {
    let id = start_with_graces(fx, scenario, "5", "60");
    let paused = run(
        fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "30",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    let done = wait_run_finished(fx, &id);
    (id, done)
}

/// Reports `done` and ends its turn at once; the launcher then closes its stdin (the
/// report is present and nothing is outstanding). It records the EOF, then waits for
/// `release` and exits.
const REPORTS_THEN_WAITS_SCENARIO: &str = r#"
gsd-meta-manager taskctl report --status done --headline "Done early"
printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.01,"num_turns":1}'
while IFS= read -r line; do :; done
touch "$FAKE_CLAUDE_DIR/eof"
touch "$FAKE_CLAUDE_DIR/started"
while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
"#;

#[test]
fn a_pause_refused_because_the_session_is_ending_exits_non_zero_and_is_withdrawn() {
    let fx = fixture();
    let id = start_with_graces(&fx, REPORTS_THEN_WAITS_SCENARIO, "1", "1");
    assert!(
        fx.rec_dir().join("eof").exists(),
        "the input was not closed"
    );
    let paused = run(
        &fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "10",
        ],
    );
    assert_eq!(paused.status.code(), Some(1), "{paused:?}");
    let stderr = String::from_utf8_lossy(&paused.stderr);
    assert!(stderr.contains("could not be delivered"), "{stderr}");
    assert!(stderr.contains("the session is ending"), "{stderr}");
    assert!(stderr.contains("without --pause"), "{stderr}");

    let dir = run_dir(&fx, &id);
    let pauses: Vec<Value> = lines_of(&dir.join("injections.jsonl"))
        .into_iter()
        .filter(|r| r["kind"] == "pause")
        .collect();
    assert_eq!(pauses.len(), 1, "{pauses:?}");
    assert_eq!(pauses[0]["outcome"], "refused", "{pauses:?}");
    let live = status(&fx);
    assert_eq!(
        live["record"]["stop"]["refused"], "the session is ending",
        "{live}"
    );
    let text = String::from_utf8_lossy(&run(&fx, &["status", ALIAS]).stdout).into_owned();
    assert!(text.contains("pause refused"), "{text}");

    // Past the 1 s pause grace: a withdrawn pause cuts nothing.
    std::thread::sleep(Duration::from_secs(3));
    fx.release();
    let done = wait_run_finished(&fx, &id);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "finished", "{done}");
    assert_eq!(record["report"]["status"], "done", "{done}");
    assert_eq!(record["stop"]["kind"], "pause", "{done}");
    assert_eq!(record["stop"]["refused"], "the session is ending", "{done}");
    assert!(
        !fx.shim_log().contains("--signal=TERM"),
        "{}",
        fx.shim_log()
    );
}

/// Answers the pause with a `done` report: the work was finished anyway.
const PAUSE_ANSWERED_DONE_SCENARIO: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
  case "$line" in
    *"Pause requested"*)
      gsd-meta-manager taskctl report --status done --headline "Finished anyway"
      printf '%s\n' '{"type":"result","subtype":"success"}'
      exit 0;;
  esac
done
"#;

#[test]
fn a_done_report_after_a_pause_request_ends_finished_not_paused() {
    let fx = fixture();
    let id = start_with_graces(&fx, PAUSE_ANSWERED_DONE_SCENARIO, "5", "60");
    let paused = run(
        &fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "30",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    let done = wait_run_finished(&fx, &id);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "finished", "{done}");
    assert_eq!(record["report"]["status"], "done", "{done}");
    assert_eq!(record["stop"]["kind"], "pause", "{done}");
    let pauses: Vec<Value> = lines_of(&run_dir(&fx, &id).join("injections.jsonl"))
        .into_iter()
        .filter(|r| r["kind"] == "pause")
        .collect();
    assert_eq!(pauses.len(), 1, "{pauses:?}");
    assert_eq!(pauses[0]["outcome"], "delivered", "{pauses:?}");
}

#[test]
fn a_paused_run_commits_its_wip_reports_partial_and_is_tracked() {
    let fx = fixture();
    let (id, done) = paused_run(&fx);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "paused", "{done}");
    assert_eq!(record["report"]["status"], "partial", "{done}");
    assert_eq!(record["report_source"]["kind"], "agent", "{done}");
    assert_eq!(record["stop"]["kind"], "pause", "{done}");
    assert_eq!(record["stop"]["escalated"], false, "{done}");
    assert_eq!(
        record["tracked_branch"],
        format!("refs/heads/gsd-oneoff/{id}"),
        "{done}"
    );
    assert_eq!(
        branch_head(fx.project(), &id).as_deref(),
        record["head"].as_str(),
        "{done}"
    );
    let dir = run_dir(&fx, &id);
    let injections = lines_of(&dir.join("injections.jsonl"));
    let pauses: Vec<&Value> = injections.iter().filter(|i| i["kind"] == "pause").collect();
    assert_eq!(pauses.len(), 1, "{injections:?}");
    assert_eq!(pauses[0]["outcome"], "delivered");
    assert!(pauses[0]["text"]
        .as_str()
        .unwrap()
        .contains("taskctl report --status partial"));
    let stream = fs::read_to_string(dir.join("stream.jsonl")).unwrap();
    assert!(stream.contains("Pause requested"), "{stream}");
}

#[test]
fn a_pause_the_agent_ignores_is_cut_after_its_grace() {
    let fx = fixture();
    let id = start_with_graces(&fx, PAUSE_IGNORED_SCENARIO, "1", "1");
    let paused = run(
        &fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "30",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    let done = wait_run_finished(&fx, &id);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "killed", "{done}");
    assert_eq!(record["stop"]["kind"], "pause", "{done}");
    assert_eq!(record["stop"]["escalated"], true, "{done}");
}

/// A conflicting run whose resolver announces itself and waits for `release`, then runs
/// `then`.
fn waiting_resolver(then: &str) -> String {
    merge_scenario(&format!(
        r#"
  touch "$FAKE_CLAUDE_DIR/resolver-started"
  while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
{then}
"#
    ))
}

/// Spawn `task land merge` as a child and wait until its resolver runs.
fn landing_child(fx: &Fixture, id: &str) -> std::process::Child {
    let child = task(fx, &["land", "merge", ALIAS, id])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(60), || fx
            .rec_dir()
            .join("resolver-started")
            .exists()),
        "the resolver never started"
    );
    child
}

#[test]
fn stopping_a_resolver_lands_nothing_and_keeps_the_branch() {
    let fx = conflict_fixture();
    let (id, _, tip) = conflicting_run(&fx, &waiting_resolver(RESOLVES));
    let child = landing_child(&fx, &id);
    let stopped = run(&fx, &["stop", ALIAS, "--run-id", &id]);
    assert_eq!(stopped.status.code(), Some(0), "{stopped:?}");
    assert!(
        String::from_utf8_lossy(&stopped.stdout).contains("landing"),
        "it says it stopped the landing: {stopped:?}"
    );
    let out = child.wait_with_output().unwrap();
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let failure = &after["record"]["land_failure"];
    assert_eq!(failure["reason"], "stopped by user", "{after}");
    assert_eq!(failure["stop"], "hard", "{after}");
}

#[test]
fn pausing_a_resolver_lands_nothing_even_when_it_resolves() {
    let fx = conflict_fixture();
    let (id, _, tip) = conflicting_run(&fx, &waiting_resolver(RESOLVES));
    let child = landing_child(&fx, &id);
    let paused = run(
        &fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "0",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let out = child.wait_with_output().unwrap();
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let failure = &after["record"]["land_failure"];
    assert_eq!(failure["reason"], "paused", "{after}");
    assert_eq!(failure["stop"], "pause", "{after}");
    let attempts: Vec<_> = fs::read_dir(run_dir(&fx, &id).join("land"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    assert_eq!(attempts.len(), 1, "no further attempt starts: {attempts:?}");

    // `task resume` on a run whose landing was paused retries the landing and refuses
    // `--from`; a stale request does not stop it: the landing clears it with its lock.
    let refused = run(&fx, &["resume", ALIAS, "--run-id", &id, "--from", "branch"]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("retries the landing"),
        "{refused:?}"
    );
    let again = run(&fx, &["resume", ALIAS, "--run-id", &id]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert_eq!(
        fs::read_to_string(fx.project().join("shared.txt")).unwrap(),
        "merged\n"
    );
}

// ---------------------------------------------------------------- klf: resume

/// The resumed run: records the log it can see, then commits a file and reports done once
/// released. A conflict resolver (MERGE_HEAD exists) resolves with `resolver`.
fn resumed_scenario(resolver: &str) -> String {
    format!(
        r#"
G="git -c user.name=t -c user.email=t@example.com"
if git rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1; then
{resolver}
else
  touch "$FAKE_CLAUDE_DIR/agent-session"
  git log --format=%s > "$FAKE_CLAUDE_DIR/resumed-log.txt"
  while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
  echo more > more.txt
  $G add -A
  $G commit -qm "resumed work"
  gsd-meta-manager taskctl report --status done --headline "Finished it" --verified "true: ok"
  printf '%s\n' '{{"type":"result","subtype":"success"}}'
fi
"#
    )
}

/// The id after `resumed as ` in a `task resume` line.
fn resumed_id(out: &Output) -> String {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut words = stdout.split_whitespace();
    while let Some(word) = words.next() {
        if word == "as" {
            if let Some(id) = words.next().filter(|w| w.starts_with("oneoff-")) {
                return id.to_owned();
            }
        }
    }
    panic!("no resumed id in {out:?}");
}

#[test]
fn a_paused_run_resumes_from_its_branch_as_a_new_run() {
    let fx = fixture();
    let (old, paused) = paused_run(&fx);
    let old_head = paused["record"]["head"].as_str().unwrap().to_owned();
    fx.write_scenario(&resumed_scenario("  :"));
    let out = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    assert_ne!(new, old);
    assert!(
        wait_until(Duration::from_secs(30), || fx
            .rec_dir()
            .join("agent-session")
            .exists()),
        "the resumed session never started"
    );

    let live = status_of_run(&fx, &new);
    assert_eq!(live["record"]["resumed_from"], old.as_str(), "{live}");
    assert_eq!(live["record"]["base"], old_head.as_str(), "{live}");
    let old_after = status_of_run(&fx, &old);
    assert_eq!(
        old_after["record"]["resumed_by"],
        new.as_str(),
        "{old_after}"
    );

    // The session is a fresh one, primed with the old task, report and log.
    let prompt = fx.recorded("prompt.txt");
    assert!(prompt.contains(&old), "{prompt}");
    assert!(prompt.contains("Paused"), "{prompt}");
    assert!(prompt.contains("finish it"), "{prompt}");
    assert!(prompt.contains("wip: paused"), "{prompt}");
    assert!(
        fx.recorded("resumed-log.txt").contains("wip: paused"),
        "the new clone starts at the old head"
    );

    // A second resume of the old run, and a resume of the live new one, are refused.
    let again = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(again.status.code(), Some(1), "{again:?}");
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("already resumed"),
        "{again:?}"
    );
    let live_resume = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &new, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(live_resume.status.code(), Some(1), "{live_resume:?}");
    assert!(
        String::from_utf8_lossy(&live_resume.stderr).contains("still live"),
        "{live_resume:?}"
    );
    let listed = run(&fx, &["list", ALIAS]);
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains(&format!("resumed as {new}")),
        "{listed:?}"
    );

    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let done = wait_run_finished(&fx, &new);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
    assert_eq!(done["record"]["commits"], 1, "{done}");
    // Both runs' commits land together; the old run no longer counts as to land.
    let merged = run(&fx, &["land", "merge", ALIAS, &new]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let log = git_text(fx.project(), &["log", "--format=%s"]);
    assert!(
        log.contains("wip: paused") && log.contains("resumed work"),
        "{log}"
    );
}

#[test]
fn resume_from_master_merges_the_checkout_tip_into_the_run_first() {
    let fx = with_identity(fixture());
    let (old, paused) = paused_run(&fx);
    let old_head = paused["record"]["head"].as_str().unwrap().to_owned();
    fs::write(fx.project().join("other.txt"), "x").unwrap();
    git(fx.project(), &["add", "other.txt"]);
    git(fx.project(), &["commit", "-qm", "main moved on"]);
    let tip = git_text(fx.project(), &["rev-parse", "HEAD"]);

    fx.write_scenario(&resumed_scenario("  :"));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let out = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "master", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let done = wait_run_finished(&fx, &new);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "finished", "{done}");
    assert_eq!(record["resume_merge"]["how"], "merge", "{done}");
    let base = record["base"].as_str().unwrap();
    assert_eq!(record["resume_merge"]["merge_sha"], base, "{done}");
    let parents: Vec<String> = git_text(fx.project(), &["rev-list", "--parents", "-n", "1", base])
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    assert_eq!(parents[1..], [old_head, tip], "{parents:?}");
    let text = run(&fx, &["status", ALIAS, "--run-id", &new]);
    assert!(
        String::from_utf8_lossy(&text.stdout).contains("resume:    merged main as"),
        "{text:?}"
    );

    // mnr D-04: the landing names what landed: the old run's wip commit, the host merge
    // commit and the resumed commit. qqm I-05: the agent made two of them (the wip commit
    // of the run it continued counts); the host merge commit is not the agent's.
    let landed = run(&fx, &["land", "merge", ALIAS, &new]);
    assert_eq!(landed.status.code(), Some(0), "{landed:?}");
    let landed = String::from_utf8_lossy(&landed.stdout);
    assert!(
        landed.contains(&format!("landed 3 commit(s) of {new}")),
        "{landed}"
    );
    assert!(landed.contains("(2 by the agent"), "{landed}");
}

/// A pause that commits a conflicting edit of `shared.txt`.
const PAUSE_EDITS_SHARED: &str = r#"
touch "$FAKE_CLAUDE_DIR/started"
G="git -c user.name=t -c user.email=t@example.com"
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/^{/{"isReplay":true,/'
  case "$line" in
    *"Pause requested"*)
      echo run-side > shared.txt
      $G add -A
      $G commit -qm "wip: shared"
      gsd-meta-manager taskctl report --status partial --headline "Paused" --followup "finish it"
      printf '%s\n' '{"type":"result","subtype":"success"}'
      exit 0;;
  esac
done
"#;

/// A paused run on a conflict fixture, then `main` edits the same file.
fn paused_conflicting_run(fx: &Fixture) -> String {
    let id = start_with_graces(fx, PAUSE_EDITS_SHARED, "5", "60");
    let paused = run(
        fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "30",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    wait_run_finished(fx, &id);
    fs::write(fx.project().join("shared.txt"), "project-side\n").unwrap();
    git(fx.project(), &["add", "shared.txt"]);
    git(fx.project(), &["commit", "-qm", "project edits shared"]);
    // `start_with_graces` waits for the scenario's `started` marker; clear it.
    let _ = fs::remove_file(fx.rec_dir().join("started"));
    id
}

#[test]
fn a_conflicting_resume_from_master_is_resolved_by_the_agent() {
    let fx = conflict_fixture();
    let old = paused_conflicting_run(&fx);
    fx.write_scenario(&resumed_scenario(RESOLVES));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let out = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "master", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let done = wait_run_finished(&fx, &new);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "finished", "{done}");
    assert_eq!(record["resume_merge"]["how"], "resolved", "{done}");
    assert_eq!(
        record["resume_merge"]["conflicted"],
        serde_json::json!(["shared.txt"]),
        "{done}"
    );
    assert_eq!(
        record["resume_merge"]["attempts"],
        serde_json::json!(["land/1"]),
        "{done}"
    );
    assert!(
        fx.rec_dir().join("agent-session").exists(),
        "the agent session ran after the resume merge"
    );
    // The resolver's spend is on the new run.
    assert!(record["spend_usd"].as_f64().unwrap() >= 0.5, "{done}");
}

#[test]
fn a_run_whose_scope_is_up_is_not_resumed() {
    let fx = fixture();
    let (id, status) = paused_run(&fx);
    let unit = status["record"]["scope_unit"].as_str().unwrap();
    let whole = scopes_stay_up(&fx, "*");
    let args = ["resume", ALIAS, "--run-id", &id, "--from", "branch"];
    let refused = run(&fx, &args);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains(unit), "{said}");
    assert!(status_of_run(&fx, &id)["record"]["resumed_by"].is_null());
    write_executable(&fx.shims(), "systemctl", &whole);
    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let resumed = run(&fx, &args);
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
}

/// Resume the run `old` from the checkout's branch with a resolver that is `resolver`, and
/// wait for the new run. Returns its id and record.
fn resumed_from_the_checkout(fx: &Fixture, old: &str, resolver: &str) -> (String, Value) {
    fx.write_scenario(&resumed_scenario(resolver));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let out = run(
        fx,
        &[
            "resume", ALIAS, "--run-id", old, "--from", "master", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let record = wait_run_finished(fx, &new)["record"].clone();
    assert_eq!(record["outcome"]["kind"], "finished", "{record}");
    assert_eq!(record["commits"], 1, "{record}");
    (new, record)
}

/// [`PAUSE_HONOURED_SCENARIO`] in which the agent runs the shell lines `work` instead of writing
/// `wip.txt`.
fn pausing_after(work: &str) -> String {
    let writes = "      echo wip > wip.txt\n";
    assert!(PAUSE_HONOURED_SCENARIO.contains(writes));
    PAUSE_HONOURED_SCENARIO.replace(writes, work)
}

/// [`resumed_scenario`] in which the agent first keeps what it finds: its `.bin` files, and the
/// status of a git without any filter.
fn looking_scenario(resolver: &str) -> String {
    let begins = "  touch \"$FAKE_CLAUDE_DIR/agent-session\"\n";
    let looks = "  mkdir \"$FAKE_CLAUDE_DIR/found\"\n  cp ./*.bin \"$FAKE_CLAUDE_DIR/found\"\n  \
                 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git status --porcelain \
                 > \"$FAKE_CLAUDE_DIR/plain-status.txt\" 2>&1\n";
    let scenario = resumed_scenario(resolver);
    assert!(scenario.contains(begins));
    scenario.replace(begins, &format!("{looks}{begins}"))
}

/// Resume the run `old` with [`looking_scenario`], and wait for the new run. Returns its id and
/// record.
fn resumed_with_a_look(fx: &Fixture, old: &str, from: &str, resolver: &str) -> (String, Value) {
    fx.write_scenario(&looking_scenario(resolver));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let args = ["resume", ALIAS, "--run-id", old, "--from", from, "--detach"];
    let out = run(fx, &args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let record = wait_run_finished(fx, &new)["record"].clone();
    assert_eq!(record["outcome"]["kind"], "finished", "{record}");
    (new, record)
}

/// The agent found the `.bin` files `expected` with these contents, and no changed file.
fn assert_found(fx: &Fixture, expected: &[(&str, &str)]) {
    let found = fx.rec_dir().join("found");
    for (name, text) in expected {
        let read = fs::read_to_string(found.join(name)).unwrap();
        assert_eq!(read, *text, "{name}");
    }
    assert_eq!(fs::read_dir(&found).unwrap().count(), expected.len());
    assert_eq!(fx.recorded("plain-status.txt"), "");
}

/// Land the run `new`, which continues `old`. Both clones go, which needs their objects in the
/// project.
fn land_resumed(fx: &Fixture, old: &str, new: &str) {
    let merged = run(fx, &["land", "merge", ALIAS, new]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    for id in [old, new] {
        assert!(!run_dir(fx, id).join("work").exists(), "{id}: {merged:?}");
    }
}

#[test]
fn a_resumed_run_finds_the_lfs_files_of_the_run_it_continues() {
    let fx = with_lfs(with_identity(fixture()));
    let changes = stages_with_lfs("old.bin", "changed\n");
    let adds = stages_with_lfs("new.bin", "added\n");
    let (old, _) = paused_by(&fx, &pausing_after(&format!("{changes}{adds}")));
    let (new, record) = resumed_with_a_look(&fx, &old, "branch", "  :");
    assert_found(&fx, &[("old.bin", "changed\n"), ("new.bin", "added\n")]);
    assert!(!record["warnings"].to_string().contains("LFS"), "{record}");

    land_resumed(&fx, &old, &new);
    assert_has_lfs_file(&fx, "old.bin", "changed\n");
    assert_has_lfs_file(&fx, "new.bin", "added\n");
    assert!(fx.project().join("more.txt").is_file());
    assert_eq!(owners_git(&fx, &["status", "--porcelain"]), "");
}

#[test]
fn a_resume_from_the_checkout_finds_the_lfs_files_of_both_sides() {
    let fx = with_lfs(with_identity(fixture()));
    let changes = stages_with_lfs("old.bin", "changed\n");
    let adds = stages_with_lfs("new.bin", "added\n");
    let (old, _) = paused_by(&fx, &pausing_after(&format!("{changes}{adds}")));
    commit_with_lfs(&fx, "main.bin", "from main\n");
    let (new, record) = resumed_with_a_look(&fx, &old, "master", "  :");
    assert_eq!(record["resume_merge"]["how"], "merge", "{record}");
    let files = [
        ("old.bin", "changed\n"),
        ("new.bin", "added\n"),
        ("main.bin", "from main\n"),
    ];
    assert_found(&fx, &files);
    assert!(!record["warnings"].to_string().contains("LFS"), "{record}");

    land_resumed(&fx, &old, &new);
    for (name, text) in files {
        assert_has_lfs_file(&fx, name, text);
    }
    assert_eq!(owners_git(&fx, &["status", "--porcelain"]), "");
}

#[test]
fn a_resume_with_a_resolver_finds_its_lfs_files_too() {
    let (name, text) = ("resolver.bin", "from the resolver\n");
    let as_pointer = format!("{}{RESOLVES}", stages_with_lfs(name, text));
    let with_the_filter = resolves_and_adds_with_the_filter(name, text);
    for (own, resolver) in [
        (None, RESOLVES.to_owned()),
        (Some((name, text)), as_pointer),
        (Some((name, text)), with_the_filter),
    ] {
        let fx = with_lfs(conflict_fixture());
        let old = paused_conflicting_run(&fx);
        let (new, record) = resumed_with_a_look(&fx, &old, "master", &resolver);
        assert_eq!(record["resume_merge"]["how"], "resolved", "{record}");
        let files: Vec<_> = [("old.bin", "old\n")].into_iter().chain(own).collect();
        assert_found(&fx, &files);
        assert!(!record["warnings"].to_string().contains("LFS"), "{record}");

        land_resumed(&fx, &old, &new);
        for (name, text) in files {
            assert_has_lfs_file(&fx, name, text);
        }
    }
}

#[test]
fn a_resume_without_the_lfs_filter_finds_pointers_and_keeps_the_objects() {
    for from in ["branch", "master"] {
        let fx = with_lfs(with_identity(fixture()));
        fs::write(fx.home().join(".gitconfig"), "").unwrap();
        owners_git(&fx, &["checkout", "--", "old.bin"]);
        let changes = stages_with_lfs("old.bin", "changed\n");
        let (old, _) = paused_by(&fx, &pausing_after(&changes));
        fs::write(fx.project().join("other.txt"), "x").unwrap();
        if from == "master" {
            git(fx.project(), &["add", "other.txt"]);
            git(fx.project(), &["commit", "-qm", "moved on"]);
        } else {
            fs::remove_file(fx.project().join("other.txt")).unwrap();
        }
        let (new, record) = resumed_with_a_look(&fx, &old, from, "  :");
        let (object, pointer) = lfs_object("changed\n");
        assert_found(&fx, &[("old.bin", &pointer)]);
        assert!(!record["warnings"].to_string().contains("LFS"), "{record}");
        let stored = Path::new(".git/lfs/objects").join(object);
        let brought = run_dir(&fx, &new).join("work").join(&stored);
        assert_eq!(fs::read_to_string(brought).unwrap(), "changed\n");

        land_resumed(&fx, &old, &new);
        let landed = fx.project().join(stored);
        assert_eq!(fs::read_to_string(landed).unwrap(), "changed\n");
    }
}

#[test]
fn a_resumed_run_says_which_lfs_object_nobody_has() {
    let fx = with_lfs(with_identity(fixture()));
    let (object, pointer) = lfs_object("lost\n");
    let adds = stages_with_lfs("lost.bin", "lost\n");
    let loses = format!("{adds}rm .git/lfs/objects/{object}\n");
    let (old, _) = paused_by(&fx, &pausing_after(&loses));
    let (new, _) = resumed_with_a_look(&fx, &old, "branch", "  :");
    assert_found(&fx, &[("old.bin", "old\n"), ("lost.bin", &pointer)]);
    let id = object.rsplit('/').next().unwrap();
    let said = stdout_of(&run(&fx, &["status", ALIAS, "--run-id", &new]));
    let line = format!("LFS object {id} (lost.bin) was not put into the new clone: ");
    assert!(said.contains(&line), "{said}");
}

#[test]
fn a_resume_starts_nothing_that_the_lfs_settings_of_the_old_commits_name() {
    for from in ["branch", "master"] {
        let fx = with_lfs(with_identity(fixture()));
        let mark = fx.scratch.path().join("mark");
        // Once the session is there, only the agent's own git starts it.
        let session = fx.rec_dir().join("agent-session");
        let filter = format!(
            "\"[ -e '{}' ] || touch '{}'; cat\"",
            session.display(),
            mark.display()
        );
        let config = fx.home().join(".gitconfig");
        let marks = format!(
            "{}[filter \"mark\"]\n\tsmudge = {filter}\n\tclean = {filter}\n",
            fs::read_to_string(&config).unwrap()
        );
        fs::write(config, marks).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let adds = stages_with_lfs("new.bin", "added\n");
        let names = format!(
            "echo '*.txt filter=mark' >> .gitattributes\necho text > a.txt\n\
             printf '[lfs]\\n\\turl = http://127.0.0.1:{port}/\\n' > .lfsconfig\n"
        );
        let (old, _) = paused_by(&fx, &pausing_after(&format!("{adds}{names}")));
        if from == "master" {
            commit_with_lfs(&fx, "main.bin", "from main\n");
        }
        fs::remove_file(&mark).expect("the agent's git started it");
        let (new, _) = resumed_with_a_look(&fx, &old, from, "  :");
        let found = fs::read_to_string(fx.rec_dir().join("found/new.bin")).unwrap();
        assert_eq!(found, "added\n");
        assert_eq!(fx.recorded("plain-status.txt"), "");
        assert!(!mark.exists(), "{from}");
        let asked = listener.accept().expect_err("nobody asks there");
        assert_eq!(asked.kind(), std::io::ErrorKind::WouldBlock);

        fs::remove_file(session).unwrap();
        let merged = run(&fx, &["land", "merge", ALIAS, &new]);
        assert_eq!(merged.status.code(), Some(0), "{merged:?}");
        assert!(
            mark.exists(),
            "the control: the owner's checkout has the filter"
        );
    }
}

#[test]
fn what_a_resolver_wrote_in_a_resume_is_a_finding() {
    let fx = conflict_fixture();
    let old = paused_conflicting_run(&fx);
    let resolver = format!(
        "  printf '#!/bin/sh\\n' > .git/hooks/pre-push\n  chmod +x .git/hooks/pre-push\n{RESOLVES}"
    );
    let (new, record) = resumed_from_the_checkout(&fx, &old, &resolver);
    assert_eq!(record["resume_merge"]["how"], "resolved", "{record}");
    let note = note_of(&record, "the run's clone").unwrap_or_default();
    assert!(note.contains("created .git/hooks/pre-push"), "{record}");

    let merged = run(&fx, &["land", "merge", ALIAS, &new]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(
        git_text(fx.project(), &["rev-parse", "main"]),
        record["head"].as_str().unwrap()
    );
    assert!(run_dir(&fx, &new).join("work").is_dir(), "{merged:?}");
    let kept = status_of_run(&fx, &new)["record"]["kept"].clone();
    let reason = kept[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("created .git/hooks/pre-push"), "{kept}");
}

#[test]
fn what_the_checkout_brought_into_a_resume_is_no_finding() {
    for conflicts in [false, true] {
        let fx = conflict_fixture();
        let old = if conflicts {
            paused_conflicting_run(&fx)
        } else {
            paused_run(&fx).0
        };
        fs::write(fx.project().join(".gitattributes"), "*.bin binary\n").unwrap();
        git(fx.project(), &["add", ".gitattributes"]);
        git(fx.project(), &["commit", "-qm", "attributes"]);
        let (new, record) = resumed_from_the_checkout(&fx, &old, RESOLVES);
        let how = if conflicts { "resolved" } else { "merge" };
        assert_eq!(record["resume_merge"]["how"], how, "{record}");
        assert_eq!(note_of(&record, "the run's clone"), None, "{how}: {record}");

        let merged = run(&fx, &["land", "merge", ALIAS, &new]);
        assert_eq!(merged.status.code(), Some(0), "{merged:?}");
        assert!(!run_dir(&fx, &new).join("work").exists(), "{merged:?}");
    }
}

#[test]
fn a_failing_resume_merge_ends_the_run_failed_and_never_strands_its_predecessor() {
    let fx = conflict_fixture();
    let old = paused_conflicting_run(&fx);
    let failing = r#"
  gsd-meta-manager taskctl report --status failed --headline "could not resolve"
  printf '%s\n' '{"type":"result","subtype":"success","total_cost_usd":0.5}'
"#;
    fx.write_scenario(&resumed_scenario(failing));
    let out = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "master", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let done = wait_run_finished(&fx, &new);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "failed", "{done}");
    assert!(record["resume_merge"]["failure"].is_string(), "{done}");
    assert!(
        !fx.rec_dir().join("agent-session").exists(),
        "no agent session after a failed resume merge"
    );
    // The old run can be resumed again.
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let again = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    // Its daemon works in the fixture's folder, so it has to end before the folder goes.
    wait_run_finished(&fx, &resumed_id(&again));
}

#[test]
fn a_resume_that_fails_before_its_session_does_not_strand_the_old_run() {
    let fx = conflict_fixture();
    let old = paused_conflicting_run(&fx);
    fx.write_scenario(&resumed_scenario(RESOLVES));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    // The resolver reports $0.50, which leaves too little for the agent session.
    let out = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "master", "--budget", "0.6", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let done = wait_run_finished(&fx, &new);
    let record = &done["record"];
    assert_eq!(record["outcome"]["kind"], "failed", "{done}");
    assert!(
        record["outcome"]["detail"]
            .as_str()
            .unwrap()
            .contains("no budget left after the resume merge"),
        "{done}"
    );
    assert!(record["head"].is_null(), "{done}");
    assert!(record["resume_merge"]["failure"].is_null(), "{done}");
    let again = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    // Its daemon works in the fixture's folder, so it has to end before the folder goes.
    wait_run_finished(&fx, &resumed_id(&again));
}

// ---------------------------------------------------------------- o2r: land target, slim

/// The total size in bytes of everything under `dir`, symlinks counted as links.
fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let meta = fs::symlink_metadata(entry.path()).unwrap();
        total += meta.len();
        if meta.is_dir() {
            total += dir_size(&entry.path());
        }
    }
    total
}

/// The stdout and stderr of `out`, lossily.
fn texts(out: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The run landed and nothing of `gsd-oneoff/<id>` is left, in git or on record.
fn assert_tracked_branch_deleted(fx: &Fixture, id: &str, record: &Value) {
    assert_eq!(branch_head(fx.project(), id), None, "{record}");
    assert!(record["tracked_branch"].is_null(), "{record}");
    assert_eq!(record["tracking_note"], "deleted after landing", "{record}");
}

#[test]
fn a_landing_runs_the_hooks_from_the_start_of_the_run_and_names_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let fx = fixture();
    let noted = |name: &str| fx.scratch.path().join(format!("{name}-ran"));
    let hook = |name: &str| {
        let path = fx.project().join(".git/hooks").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!("#!/bin/sh\n: >'{}'\n", noted(name).display()),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    hook("post-merge");
    let (id, _) = quick_run(&fx);
    let record = run_dir(&fx, &id).join("project-hooks.json");
    let mode = fs::metadata(&record).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    hook("reference-transaction");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert!(noted("post-merge").exists(), "{merged:?}");
    assert!(!noted("reference-transaction").exists(), "{merged:?}");
    let why = "reference-transaction: it was not there when the run was started";
    let said = texts(&merged);
    assert!(said.contains(&format!("did not run: {why}")), "{said}");
    assert!(record.exists(), "a slimmed run keeps it");
    let shown = texts(&run(&fx, &["status", ALIAS, "--run-id", &id]));
    assert!(shown.contains(&format!("hook not run: {why}")), "{shown}");
}

#[test]
fn a_run_lands_into_the_dispatch_branch_and_its_clone_is_slimmed() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    let base = status["record"]["base"].as_str().unwrap().to_owned();
    assert_eq!(status["record"]["dispatch_branch"], "main", "{status}");
    assert_eq!(status["record"]["dispatch_tip"], base.as_str(), "{status}");
    assert_eq!(status["record"]["dispatch_detached"], false, "{status}");

    // The project moves to another branch, with an untracked file in its tree.
    git(fx.project(), &["switch", "-q", "-c", "side"]);
    fs::write(fx.project().join("untracked.txt"), "mine").unwrap();
    let side_tip = git_text(fx.project(), &["rev-parse", "HEAD"]);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    assert_eq!(
        git_text(fx.project(), &["branch", "--show-current"]),
        "side",
        "the checked-out branch is untouched"
    );
    assert_eq!(git_text(fx.project(), &["rev-parse", "side"]), side_tip);
    assert_eq!(
        fs::read_to_string(fx.project().join("untracked.txt")).unwrap(),
        "mine"
    );
    assert!(
        !fx.project().join("2026-11-03-demo.md").exists()
            && !fx.project().join(".planning/quick").exists(),
        "the working tree was not touched"
    );

    let after = status_of_run(&fx, &id);
    let record = &after["record"];
    assert_eq!(record["landed"][0]["detail"], "main", "{record}");
    assert_eq!(record["landed"][0]["how"], "ff", "{record}");
    assert!(record["pruned"]["at"].is_string(), "{record}");
    assert!(
        record["pruned"]["note"]
            .as_str()
            .unwrap()
            .contains("after landing"),
        "{record}"
    );
    assert_tracked_branch_deleted(&fx, &id, record);
    let dir = run_dir(&fx, &id);
    assert!(!dir.join("work").exists(), "the clone is gone");
    assert!(dir.join("run.json").is_file());
    assert!(dir.join("summary.md").is_file(), "the SUMMARY copy is kept");
    assert!(dir.join("report/report.json").is_file());
    assert!(dir.join("stream.jsonl").is_file());
    let size = dir_size(&dir);
    assert!(size < 1_000_000, "the slimmed run dir is {size} bytes");

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let list = texts(&list);
    assert!(list.contains(&id) && list.contains("→ main"), "{list}");
    let human = run(&fx, &["status", ALIAS, "--run-id", &id]);
    let human = texts(&human);
    assert!(human.contains("target:    main"), "{human}");
    assert!(
        human.contains("clone:     removed after landing in main"),
        "{human}"
    );
    let out = String::from_utf8_lossy(&merged.stdout);
    assert!(out.contains("working tree was not touched"), "{out}");
    assert!(out.contains("removed the run's clone"), "{out}");
}

#[test]
fn a_merge_commit_lands_into_a_dispatch_branch_that_is_not_checked_out() {
    let fx = with_identity(fixture());
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    // `main` moves on without conflict, then another branch is checked out.
    fs::write(fx.project().join("unrelated.txt"), "x").unwrap();
    git(fx.project(), &["add", "unrelated.txt"]);
    git(fx.project(), &["commit", "-qm", "moved on"]);
    let tip = git_text(fx.project(), &["rev-parse", "HEAD"]);
    git(fx.project(), &["switch", "-q", "-c", "side"]);
    let porcelain = git_text(fx.project(), &["status", "--porcelain"]);

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let parents: Vec<String> =
        git_text(fx.project(), &["rev-list", "--parents", "-n", "1", "main"])
            .split_whitespace()
            .map(str::to_owned)
            .collect();
    assert_eq!(parents[1..], [tip.clone(), head], "{parents:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "side"]), tip);
    assert_eq!(
        git_text(fx.project(), &["branch", "--show-current"]),
        "side"
    );
    assert_eq!(
        git_text(fx.project(), &["status", "--porcelain"]),
        porcelain
    );
    assert!(!fx.project().join(".planning/quick").exists());
    let after = status_of_run(&fx, &id);
    assert_eq!(after["record"]["landed"][0]["how"], "merge", "{after}");
    assert_eq!(after["record"]["landed"][0]["detail"], "main", "{after}");
    assert_tracked_branch_deleted(&fx, &id, &after["record"]);
}

#[test]
fn a_tracked_branch_that_cannot_be_deleted_is_shown_and_deleted_later() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    let other = fx.scratch.path().join("run-wt").display().to_string();
    let branch = format!("gsd-oneoff/{id}");
    git(
        fx.project(),
        &["worktree", "add", "-q", other.as_str(), branch.as_str()],
    );
    let status_text = || texts(&run(&fx, &["status", ALIAS, "--run-id", &id]));

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let reason = "the tracked branch was not deleted";
    assert!(texts(&merged).contains(reason), "{merged:?}");
    assert_eq!(branch_head(fx.project(), &id), Some(head));
    let shown = status_text();
    let line = shown.lines().find(|l| l.starts_with("branch:")).unwrap();
    assert!(line.contains(&branch) && line.contains(reason), "{line}");

    // The branch is free again, and the record is one an older version left: no reason.
    git(fx.project(), &["worktree", "remove", other.as_str()]);
    let path = run_dir(&fx, &id).join("run.json");
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["tracking_note"] = Value::Null;
    fs::write(&path, record.to_string()).unwrap();
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    assert!(
        texts(&list).contains(&format!("{id}: deleted its tracked branch")),
        "{list:?}"
    );
    assert_tracked_branch_deleted(&fx, &id, &status_of_run(&fx, &id)["record"]);
    let shown = status_text();
    assert!(
        shown.contains("branch:    none (deleted after landing)"),
        "{shown}"
    );
}

#[test]
fn the_dispatch_branch_checked_out_in_another_worktree_is_refused() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    git(fx.project(), &["switch", "-q", "-c", "side"]);
    let other = fx.scratch.path().join("other-wt");
    git(
        fx.project(),
        &[
            "worktree",
            "add",
            "-q",
            &other.display().to_string(),
            "main",
        ],
    );
    let main_before = git_text(fx.project(), &["rev-parse", "main"]);

    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("other-wt"), "{err}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), main_before);
    assert!(run_dir(&fx, &id).join("work").is_dir(), "the clone stays");
    let after = status_of_run(&fx, &id);
    assert!(after["record"]["landed"].as_array().unwrap().is_empty());
    assert!(after["record"]["pruned"].is_null(), "{after}");
}

#[test]
fn a_legacy_record_lands_into_the_checked_out_branch() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    // Strip the fields quick 261103-o2r added: the record is now a legacy one.
    let path = run_dir(&fx, &id).join("run.json");
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let object = record.as_object_mut().unwrap();
    for key in ["dispatch_branch", "dispatch_tip", "dispatch_detached"] {
        object.remove(key);
    }
    fs::write(&path, record.to_string()).unwrap();
    git(fx.project(), &["switch", "-q", "-c", "side"]);
    let main_before = git_text(fx.project(), &["rev-parse", "main"]);

    let list = texts(&run(&fx, &["list", ALIAS]));
    assert!(list.contains("→ checked-out branch (legacy)"), "{list}");
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "side"]), head);
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), main_before);
    let after = status_of_run(&fx, &id);
    assert_eq!(after["record"]["landed"][0]["detail"], "side", "{after}");
}

#[test]
fn a_detached_dispatch_needs_into_and_a_deleted_branch_is_refused() {
    let fx = fixture();
    git(fx.project(), &["checkout", "-q", "--detach"]);
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    assert_eq!(status["record"]["dispatch_detached"], true, "{status}");
    assert!(status["record"]["dispatch_branch"].is_null(), "{status}");

    let refused = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("--into"),
        "{refused:?}"
    );
    let list = texts(&run(&fx, &["list", ALIAS]));
    assert!(list.contains("→ detached @"), "{list}");

    // A name that is not a local branch is refused too.
    let missing = run(&fx, &["land", "merge", ALIAS, &id, "--into", "nowhere"]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    let option_shaped = run(&fx, &["land", "merge", ALIAS, &id, "--into=-x"]);
    assert_eq!(option_shaped.status.code(), Some(1), "{option_shaped:?}");

    let landed = run(&fx, &["land", "merge", ALIAS, &id, "--into", "main"]);
    assert_eq!(landed.status.code(), Some(0), "{landed:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);

    // A branch deleted after dispatch refuses with the hint, and `--into` overrides it.
    git(fx.project(), &["switch", "-q", "main"]);
    fx.write_scenario(&merge_scenario(RESOLVES));
    let started = run(&fx, &["run", ALIAS, "--text", "again"]);
    assert_eq!(started.status.code(), Some(0), "{started:?}");
    let second = started_id(&started);
    wait_run_finished(&fx, &second);
    git(fx.project(), &["switch", "-q", "-c", "side"]);
    git(fx.project(), &["branch", "-q", "-D", "main"]);
    let gone = run(&fx, &["land", "merge", ALIAS, &second]);
    assert_eq!(gone.status.code(), Some(1), "{gone:?}");
    let err = String::from_utf8_lossy(&gone.stderr);
    assert!(
        err.contains("no longer exists") && err.contains("--into"),
        "{err}"
    );
    let over = run(&fx, &["land", "merge", ALIAS, &second, "--into", "side"]);
    assert_eq!(over.status.code(), Some(0), "{over:?}");
}

/// Give the project a bare `origin` the push verbs can reach (before any run starts: the
/// mirror pins the remote when the run is made).
fn with_origin(fx: &Fixture) -> PathBuf {
    let origin = fx.scratch.path().join("origin.git");
    git(fx.scratch.path(), &["init", "-q", "--bare", "origin.git"]);
    git(
        fx.project(),
        &["remote", "add", "origin", &origin.display().to_string()],
    );
    origin
}

#[test]
fn slimmed_after_push_and_merged_later_from_the_tracked_branch() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(git_text(&origin, &["rev-parse", &dest]), head);
    let out = String::from_utf8_lossy(&pushed.stdout);
    assert!(out.contains("removed the run's clone"), "{out}");
    let dir = run_dir(&fx, &id);
    assert!(!dir.join("work").exists(), "the clone is gone");
    assert_eq!(
        branch_head(fx.project(), &id).as_deref(),
        Some(head.as_str())
    );
    let after = status_of_run(&fx, &id);
    assert!(
        after["record"]["pruned"]["note"]
            .as_str()
            .unwrap()
            .starts_with("removed after push to"),
        "{after}"
    );
    assert_eq!(after["record"]["landed"][0]["kind"], "pushed", "{after}");
    assert!(dir_size(&dir) < 1_000_000);

    let again = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert!(
        String::from_utf8_lossy(&again.stdout).contains("already pushed"),
        "{again:?}"
    );

    // The slimmed run still lands, from the tracked branch.
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    assert_eq!(
        branch_head(fx.project(), &id),
        None,
        "the branch is deleted"
    );
    let landed = status_of_run(&fx, &id);
    assert_eq!(landed["record"]["landed"][1]["how"], "ff", "{landed}");
    assert!(landed["record"]["pruned"].is_object());
}

#[test]
fn slimmed_run_lands_a_conflict_through_the_resolver_from_the_tracked_branch() {
    let fx = conflict_fixture();
    with_origin(&fx);
    let (id, status, tip) = conflicting_run(&fx, &merge_scenario(RESOLVES));
    let head = status["record"]["head"].as_str().unwrap().to_owned();

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    assert!(!run_dir(&fx, &id).join("work").exists());

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let parents = head_parents(fx.project());
    assert_eq!(parents[1..], [tip, head], "{parents:?}");
    assert_eq!(
        fs::read_to_string(fx.project().join("shared.txt")).unwrap(),
        "merged\n"
    );
    let after = status_of_run(&fx, &id);
    let landing = after["record"]["landed"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(landing["how"], "resolved", "{after}");
    // The resolver attempt that landed keeps its small files, and nothing bulky.
    let attempt = run_dir(&fx, &id).join("land/1");
    assert!(attempt.join("stream.jsonl").is_file());
    assert!(attempt.join("report/report.json").is_file());
    assert!(!attempt.join("work").exists(), "the land clone is gone");
    assert!(dir_size(&run_dir(&fx, &id)) < 1_000_000);
}

#[test]
fn slimmed_push_keeps_the_clone_without_a_tracked_branch() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    git(
        fx.project(),
        &["branch", "-q", "-D", &format!("gsd-oneoff/{id}")],
    );

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    assert_eq!(git_text(&origin, &["rev-parse", &dest]), head);
    let out = String::from_utf8_lossy(&pushed.stdout);
    assert!(out.contains("kept the run's clone"), "{out}");
    assert!(
        run_dir(&fx, &id).join("work").is_dir(),
        "the only copy of the work stays"
    );
    assert!(status_of_run(&fx, &id)["record"]["pruned"].is_null());
}

#[test]
fn slimmed_merge_then_push_is_refused_with_where_the_work_is() {
    let fx = fixture();
    with_origin(&fx);
    let (id, _) = quick_run(&fx);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert!(!run_dir(&fx, &id).join("work").exists());

    let pushed = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(pushed.status.code(), Some(1), "{pushed:?}");
    let err = String::from_utf8_lossy(&pushed.stderr);
    assert!(err.contains("its work is in main"), "{err}");
    // And a second merge says the same instead of failing obscurely.
    let again = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(again.status.code(), Some(1), "{again:?}");
}

// ---------------------------------------------------------------- o2r: crash recovery

/// Commits, signals that it did and then waits to be killed.
const CRASH_SCENARIO: &str = r#"
G="git -c user.name=t -c user.email=t@example.com"
echo work > crash.txt
$G add -A
$G commit -qm "work before the crash"
touch "$FAKE_CLAUDE_DIR/committed"
while :; do sleep 0.1; done
"#;

/// `kill -KILL pid` (and its group), ignoring a process that is already gone.
fn sigkill(pid: &str) {
    for target in [pid.to_owned(), format!("-{pid}")] {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &target])
            .stderr(Stdio::null())
            .status();
    }
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Start a run that commits and waits, then kill its daemon and its scope: the launcher
/// died. Returns the run id and the clone's head at the moment of death.
fn crashed_run(fx: &Fixture) -> (String, String) {
    fx.write_scenario(CRASH_SCENARIO);
    let _ = fs::remove_file(fx.rec_dir().join("committed"));
    let out = run(fx, &["run", ALIAS, "--text", "crash"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let id = started_id(&out);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let daemon = stdout
        .split("(pid ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .unwrap_or_else(|| panic!("no pid in {stdout}"))
        .to_owned();
    assert!(
        wait_until(Duration::from_secs(30), || fx
            .rec_dir()
            .join("committed")
            .exists()),
        "the scenario never committed"
    );
    let record: Value =
        serde_json::from_str(&fs::read_to_string(run_dir(fx, &id).join("run.json")).unwrap())
            .unwrap();
    let unit = record["scope_unit"]
        .as_str()
        .unwrap_or_else(|| panic!("no scope unit in {record}"))
        .trim_end_matches(".scope")
        .to_owned();
    let scope_pid = fs::read_to_string(fx.shims().join(format!("{unit}.pid")))
        .unwrap()
        .trim()
        .to_owned();
    let head = git_text(&run_dir(fx, &id).join("work"), &["rev-parse", "HEAD"]);
    sigkill(&daemon);
    sigkill(&scope_pid);
    assert!(
        wait_until(Duration::from_secs(30), || !alive(&daemon)
            && !alive(&scope_pid)),
        "the run did not die"
    );
    // The record still says it runs; its lock is free: the state `status` calls crashed.
    assert!(
        wait_until(Duration::from_secs(30), || {
            let out = run(fx, &["status", ALIAS, "--run-id", &id, "--json"]);
            serde_json::from_slice::<Value>(&out.stdout).is_ok_and(|v| v["live"] == "crashed")
        }),
        "the run never read as crashed"
    );
    (id, head)
}

#[test]
fn recycle_a_crashed_run_is_finished_tracked_and_slimmed() {
    let fx = fixture();
    let (id, head) = crashed_run(&fx);

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let err = String::from_utf8_lossy(&list.stderr);
    assert!(err.contains("recovered 1 crashed run"), "{err}");

    let after = status_of_run(&fx, &id);
    let record = &after["record"];
    assert_eq!(record["status"], "finished", "{record}");
    assert_eq!(record["outcome"]["kind"], "crashed", "{record}");
    assert_eq!(record["report_source"]["kind"], "synthesized", "{record}");
    assert_eq!(record["report"]["status"], "failed", "{record}");
    assert_eq!(record["head"], head.as_str(), "{record}");
    assert_eq!(
        record["tracked_branch"],
        format!("refs/heads/gsd-oneoff/{id}"),
        "{record}"
    );
    assert_eq!(
        branch_head(fx.project(), &id).as_deref(),
        Some(head.as_str())
    );
    assert!(record["pruned"]["note"]
        .as_str()
        .unwrap()
        .contains("crash recovery"));
    assert!(
        !run_dir(&fx, &id).join("work").exists(),
        "the clone is gone"
    );
    assert!(dir_size(&run_dir(&fx, &id)) < 1_000_000);

    // A second pass has nothing left to do.
    let again = run(&fx, &["list", ALIAS]);
    assert!(
        !String::from_utf8_lossy(&again.stderr).contains("recovered"),
        "{again:?}"
    );

    // The recovered work lands from the tracked branch.
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
}

/// A `sleep` a test started, which ends with it.
struct Sleeper(std::process::Child);

impl Sleeper {
    fn in_dir(dir: &Path) -> Sleeper {
        let mut sleep = Command::new("sleep");
        Sleeper(sleep.arg("300").current_dir(dir).spawn().unwrap())
    }

    /// One that works in `dir` and that no other process of the same user can look at,
    /// because nobody may read its program.
    #[cfg(target_os = "linux")]
    fn unreadable(dir: &Path) -> Sleeper {
        let bin = dir.join("unreadable-bin");
        fs::create_dir(&bin).unwrap();
        // The name of the file is the one it is called by: some systems have one program for
        // all tools. `cp` writes it, so that no process of this test has it open for writing.
        let program = bin.join("sleep");
        for (tool, args) in [("cp", ["-L", "/bin/sleep"]), ("chmod", ["--", "0111"])] {
            let done = Command::new(tool).args(args).arg(&program).status();
            assert!(done.unwrap().success(), "{tool}");
        }
        let mut sleep = Command::new(program);
        Sleeper(sleep.arg("300").current_dir(dir).spawn().unwrap())
    }

    fn pid(&self) -> String {
        self.0.id().to_string()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn discard_changes_nothing_while_the_run_may_still_be_at_work() {
    for crashed in [true, false] {
        let fx = fixture();
        let id = if crashed {
            crashed_run(&fx).0
        } else {
            quick_run(&fx).0
        };
        let dir = run_dir(&fx, &id);
        let record = fs::read(dir.join("run.json")).unwrap();
        let unit = serde_json::from_slice::<Value>(&record).unwrap()["scope_unit"].clone();
        let unit = unit.as_str().unwrap().to_owned();
        let branch = branch_head(fx.project(), &id);
        assert_eq!(branch.is_some(), !crashed);
        let refused = |why: &str, sleeper: &Sleeper| {
            // The owner's word does not cover any of this.
            let word = format!("sleep (pid {})", sleeper.pid());
            for flag in [&[][..], &["--unrelated-process", &word]] {
                let out = run(&fx, &[&["land", "discard", ALIAS, &id], flag].concat());
                assert_eq!(out.status.code(), Some(1), "{why}: {out:?}");
                let said = String::from_utf8_lossy(&out.stderr);
                assert!(said.contains(why), "{why}: {said}");
                assert!(said.contains("nothing was discarded"), "{said}");
                assert!(!said.contains("--unrelated-process"), "{said}");
                assert_eq!(fs::read(dir.join("run.json")).unwrap(), record, "{why}");
                assert!(dir.join("work/.git").is_dir(), "{why}");
                assert_eq!(branch_head(fx.project(), &id), branch, "{why}");
            }
        };

        // The stand-in for systemctl takes a scope for active while this process lives.
        let of_scope = fx
            .shims()
            .join(format!("{}.pid", unit.trim_end_matches(".scope")));
        let before = fs::read(&of_scope).unwrap();
        let sleeper = Sleeper::in_dir(fx.scratch.path());
        fs::write(&of_scope, sleeper.pid()).unwrap();
        refused(&format!("the run's scope {unit} is still active"), &sleeper);
        fs::write(&of_scope, before).unwrap();

        let systemctl = fx.shims().join("systemctl");
        let whole = fs::read(&systemctl).unwrap();
        fs::write(&systemctl, "#!/bin/sh\nexit 1\n").unwrap();
        refused(
            &format!("cannot tell whether the run's scope {unit}"),
            &sleeper,
        );
        drop(sleeper);
        fs::write(&systemctl, whole).unwrap();

        let sleeper = Sleeper::in_dir(&dir.join("work"));
        refused(&format!("sleep (pid {}) works in", sleeper.pid()), &sleeper);
        drop(sleeper);
        let out = run(&fx, &["land", "discard", ALIAS, &id]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(!dir.exists());
        assert_eq!(branch_head(fx.project(), &id), None);
    }
}

/// Other processes of the machine can be unreadable as well, and new ones can come up between
/// two commands: what the refusal prints says which.
#[cfg(target_os = "linux")]
#[test]
fn discard_goes_on_with_the_owners_word_about_a_process_nobody_can_look_at() {
    if rustix::process::geteuid().is_root() {
        eprintln!("not tested: a superuser can look at every process");
        return;
    }
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let dir = run_dir(&fx, &id);
    let file = dir.join("run.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    record["scope_unit"] = Value::Null;
    fs::write(&file, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    let before = fs::read(&file).unwrap();
    let branch = branch_head(fx.project(), &id);
    assert!(branch.is_some());

    let sleeper = Sleeper::unreadable(fx.scratch.path());
    let who = format!("sleep (pid {})", sleeper.pid());
    let mut out = run(&fx, &["land", "discard", ALIAS, &id]);
    for _ in 0..10 {
        if out.status.success() {
            break;
        }
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(said.contains("cannot tell whether "), "{said}");
        assert!(said.contains("nothing was discarded"), "{said}");
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(dir.join("work/.git").is_dir());
        assert_eq!(branch_head(fx.project(), &id), branch);
        let command = said
            .lines()
            .find_map(|line| Some(&line[line.find("gsd-meta-manager task land discard")?..]))
            .unwrap_or_else(|| panic!("no command in {said}"));
        assert!(
            command.contains(&format!("--unrelated-process '{who}'")),
            "{said}"
        );
        out = paste(&fx, command);
    }
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(alive(&sleeper.pid()));
    assert!(!dir.exists());
    assert_eq!(branch_head(fx.project(), &id), None);
}

#[test]
fn recycle_an_interrupted_slim_is_finished_by_the_next_scan() {
    let fx = fixture();
    let (id, _) = crashed_run(&fx);
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let record = &status_of_run(&fx, &id)["record"];
    assert!(!record["pruned"].is_null(), "{record}");
    assert_eq!(record["landed"], serde_json::json!([]), "{record}");
    // What a slim killed while it deletes the clone leaves behind.
    let aside = run_dir(&fx, &id).join("work.removing");
    fs::create_dir_all(aside.join("src")).unwrap();
    fs::write(aside.join("src/a.rs"), "x").unwrap();
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    assert!(!aside.exists(), "{list:?}");
    assert!(run_dir(&fx, &id).join("run.json").is_file());
}

#[test]
fn recycle_a_crashed_run_with_a_planted_file_keeps_its_clone() {
    let fx = fixture();
    let (id, head) = crashed_run(&fx);
    // A git-relevant file the agent planted after the launch baseline.
    let clone = run_dir(&fx, &id).join("work");
    fs::write(clone.join(".gitattributes"), "* filter=planted\n").unwrap();

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let record = status_of_run(&fx, &id)["record"].clone();
    assert_eq!(record["status"], "finished", "{record}");
    assert_eq!(record["outcome"]["kind"], "crashed", "{record}");
    assert_eq!(record["head"], head, "{record}");
    assert_eq!(record["commits"], 1, "{record}");
    assert_eq!(branch_head(fx.project(), &id), Some(head.clone()));
    let note = note_of(&record, "the run's clone").unwrap_or_default();
    assert!(note.contains(".gitattributes"), "{record}");
    // The commits are safe, but nobody can check the rest of the clone.
    assert!(clone.is_dir(), "{list:?}");
    assert!(record["pruned"].is_null(), "{record}");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    assert!(clone.is_dir(), "{merged:?}");
    let kept = status_of_run(&fx, &id)["record"]["kept"].clone();
    assert_eq!(kept[0]["clone"], "work", "{kept}");
    let reason = kept[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("planted"), "{kept}");
}

#[test]
fn recycle_a_crashed_run_can_be_resumed() {
    let fx = fixture();
    let (id, _) = crashed_run(&fx);
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    fx.write_scenario(CRASH_SCENARIO);
    let _ = fs::remove_file(fx.rec_dir().join("committed"));
    let resumed = run(
        &fx,
        &[
            "resume", ALIAS, "--run-id", &id, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    let new_id = String::from_utf8_lossy(&resumed.stdout)
        .split_whitespace()
        .rfind(|w| w.starts_with("oneoff-"))
        .map(|w| w.trim_end_matches([',', ')', '.', ':']).to_owned())
        .unwrap_or_default();
    assert!(!new_id.is_empty() && new_id != id, "{resumed:?}");
    let stop = run(&fx, &["stop", ALIAS, "--run-id", &new_id]);
    assert_eq!(stop.status.code(), Some(0), "{stop:?}");
}

#[test]
fn recycle_an_orphan_run_dir_is_preserved_then_removed() {
    let fx = fixture();
    let projects = project_dir(&fx);
    fs::create_dir_all(&projects).unwrap();
    let orphan = "oneoff-20200101-000000";
    let young = "oneoff-20200101-000001";
    let dir = projects.join(orphan);
    fs::create_dir(&dir).unwrap();
    git(
        &projects,
        &[
            "clone",
            "-q",
            "--no-hardlinks",
            &fx.project().display().to_string(),
            &dir.join("work").display().to_string(),
        ],
    );
    let work = dir.join("work");
    git(
        &work,
        &["switch", "-q", "-c", &format!("gsd-oneoff/{orphan}")],
    );
    fs::write(work.join("orphan.txt"), "left behind").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "orphan work"]);
    let tip = git_text(&work, &["rev-parse", "HEAD"]);
    // A run whose record is damaged is not an orphan, however old it is.
    let damaged = "oneoff-20200101-000002";
    let damaged_dir = projects.join(damaged);
    fs::create_dir(&damaged_dir).unwrap();
    fs::write(damaged_dir.join("run.json"), "{\"schema\": 1,").unwrap();
    // A young orphan dir and a directory that is no run id at all are left alone.
    fs::create_dir(projects.join(young)).unwrap();
    fs::create_dir(projects.join("notes")).unwrap();
    // Both are older than an hour (the directory last: its entries change it).
    let two_hours_ago = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
    for old in [&dir, &damaged_dir] {
        fs::File::open(old)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
    }

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    assert_eq!(
        branch_head(fx.project(), orphan).as_deref(),
        Some(tip.as_str()),
        "{list:?}"
    );
    assert!(!dir.exists(), "{list:?}");
    assert!(projects.join(young).is_dir());
    assert!(projects.join("notes").is_dir());
    let err = String::from_utf8_lossy(&list.stderr);
    assert!(err.contains("orphan"), "{err}");
    assert!(damaged_dir.join("run.json").is_file(), "{list:?}");
    assert!(
        err.lines()
            .any(|l| l.contains(damaged) && l.contains("run.json")),
        "{err}"
    );
    let status = run(&fx, &["status", ALIAS, "--run-id", damaged]);
    assert_eq!(status.status.code(), Some(1), "{status:?}");
    let err = String::from_utf8_lossy(&status.stderr);
    assert!(err.contains("cannot be read"), "{err}");
}

#[test]
fn recycle_an_orphan_with_findings_is_preserved_and_its_folder_kept() {
    let fx = fixture();
    let (orphan, dir) = old_orphan(&fx);
    let work = dir.join("work");
    git(
        &work,
        &["switch", "-q", "-c", &format!("gsd-oneoff/{orphan}")],
    );
    fs::write(work.join("orphan.txt"), "left behind").unwrap();
    git(&work, &["add", "orphan.txt"]);
    git(&work, &["commit", "-qm", "orphan work"]);
    let tip = git_text(&work, &["rev-parse", "HEAD"]);
    let plants = Plants::new(&fx, "orphan");
    let planted = Command::new("sh")
        .current_dir(&work)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-ec", &plants.lines()])
        .status();
    assert!(planted.unwrap().success());
    make_two_hours_old(&dir);

    // The folder stays: at first the repository in the clone is the reason, then the rest.
    let scan = |reason: &str| {
        let list = run(&fx, &["list", ALIAS]);
        assert_eq!(list.status.code(), Some(0), "{list:?}");
        assert_eq!(branch_head(fx.project(), orphan), Some(tip.clone()));
        assert!(work.join("orphan.txt").is_file(), "{list:?}");
        let err = String::from_utf8_lossy(&list.stderr);
        let kept = err
            .lines()
            .find(|line| line.contains("kept the orphan dir"));
        assert!(kept.is_some_and(|line| line.contains(reason)), "{err}");
        assert_eq!(plants.ran(), [""; 0], "{reason}");
    };
    scan("another repository inside, docs");
    let refs = git_text(fx.project(), &["for-each-ref"]);
    scan("another repository inside, docs");
    assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
    let docs = fx.scratch.path().join("docs");
    fs::rename(work.join("docs"), &docs).unwrap();
    scan("planted finding(s) in the clone (");
    fs::rename(docs, work.join("docs")).unwrap();
    plants.assert_plain_git_runs_them(&work);
}

// ---------------------------------------------------------------- kept clones

/// What `out` printed to stdout.
fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The command printed after `word` in `text`.
fn printed_command(text: &str, word: &str) -> String {
    let mut found = text.lines().filter_map(|l| l.trim().strip_prefix(word));
    let command = found
        .next()
        .unwrap_or_else(|| panic!("no {word} in {text}"));
    assert_eq!(found.next(), None, "{text}");
    command.trim().to_owned()
}

/// Run a printed command line in a shell, as the user would paste it.
fn paste(fx: &Fixture, line: &str) -> Output {
    use std::os::unix::fs::PermissionsExt;
    let bin = fx.scratch.path().join("pasted-bin");
    fs::create_dir_all(&bin).unwrap();
    let program = bin.join("gsd-meta-manager");
    let text = format!(
        "#!/bin/sh\nexec '{}' --config '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_gsd-meta-manager"),
        fx.registry().display()
    );
    fs::write(&program, text).unwrap();
    fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
    let hermetic = fx.hermetic_command();
    let mut shell = Command::new("/bin/sh");
    shell.env_clear().args(["-c", line]).stdin(Stdio::null());
    for (name, value) in hermetic.get_envs() {
        if let Some(value) = value {
            shell.env(name, value);
        }
    }
    let path = format!("{}:{}:/usr/bin:/bin", bin.display(), fx.shims().display());
    shell.env("PATH", path).output().unwrap()
}

/// `task list` shows the kept clone or folder of `id` with `reason`, today and tomorrow, and
/// the command it prints removes it.
fn assert_listed_until_removed(fx: &Fixture, id: &str, reason: &str) {
    let lists = [(); 2].map(|()| {
        let list = run(fx, &["list", ALIAS]);
        assert_eq!(list.status.code(), Some(0), "{list:?}");
        let text = stdout_of(&list);
        assert!(text.contains(id) && text.contains(reason), "{text}");
        text
    });
    assert_eq!(lists[0], lists[1], "nothing changed in between");
    assert!(run_dir(fx, id).is_dir());
    let gone = paste(fx, &printed_command(&lists[1], "remove:"));
    assert_eq!(gone.status.code(), Some(0), "{gone:?}");
    assert!(!run_dir(fx, id).exists(), "{gone:?}");
    let list = run(fx, &["list", ALIAS]);
    assert_eq!(stdout_of(&list).trim(), "task list: no one-off runs");
}

#[test]
fn a_kept_clone_of_a_landed_run_is_shown_until_it_is_removed() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let work = run_dir(&fx, &id).join("work");

    // Before the landing there is one too, and nothing is wrong with it.
    let list = stdout_of(&run(&fx, &["list", ALIAS]));
    assert!(list.contains("the run has not landed yet"), "{list}");

    fs::write(work.join("left over.txt"), "nowhere else").unwrap();
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");

    let status = stdout_of(&run(&fx, &["status", ALIAS]));
    let path = work.display().to_string();
    assert!(status.contains(&path), "{status}");
    assert!(status.contains("left over.txt"), "{status}");
    let again = paste(&fx, &printed_command(&status, "show:"));
    assert_eq!(stdout_of(&again), status);
    printed_command(&status, "remove:");

    let value = status_of_run(&fx, &id);
    assert_eq!(value["clones"][0]["path"], path.as_str(), "{value}");
    let reason = value["clones"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("left over.txt"), "{value}");
    assert_listed_until_removed(&fx, &id, reason);
}

/// Once what kept the clone is gone, the next look removes it and forgets the reason.
#[test]
fn a_kept_clone_goes_once_nothing_is_lost_with_it() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let extra = run_dir(&fx, &id).join("work/extra.txt");
    fs::write(&extra, "nowhere else").unwrap();
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let kept = status_of_run(&fx, &id);
    assert_eq!(kept["record"]["kept"][0]["clone"], "work", "{kept}");

    fs::remove_file(&extra).unwrap();
    let list = stdout_of(&run(&fx, &["list", ALIAS]));
    assert!(!list.contains("extra.txt"), "{list}");
    let after = status_of_run(&fx, &id);
    assert_eq!(after["clones"], serde_json::json!([]), "{after}");
    assert_eq!(after["record"]["kept"], serde_json::json!([]), "{after}");
}

#[test]
fn a_kept_clone_of_a_crashed_run_is_shown_until_it_is_removed() {
    let fx = fixture();
    let (id, _) = crashed_run(&fx);
    fs::write(run_dir(&fx, &id).join("work/half.txt"), "half done").unwrap();
    assert_listed_until_removed(&fx, &id, "half.txt");
}

/// A run folder that is hours old, with a clone of the project and no record.
fn old_orphan(fx: &Fixture) -> (&'static str, PathBuf) {
    let id = "oneoff-20200101-000000";
    let dir = run_dir(fx, id);
    fs::create_dir_all(&dir).unwrap();
    let (from, to) = (fx.project().display().to_string(), dir.join("work"));
    let to = to.display().to_string();
    git(&dir, &["clone", "-q", "--no-hardlinks", &from, &to]);
    (id, dir)
}

fn make_two_hours_old(path: &Path) {
    let two_hours_ago = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
    let file = fs::File::open(path).unwrap();
    file.set_modified(two_hours_ago).unwrap();
}

#[test]
fn an_orphan_is_not_read_while_its_scope_is_up() {
    let fx = fixture();
    let (id, dir) = old_orphan(&fx);
    let work = dir.join("work");
    git(&work, &["switch", "-qc", &format!("gsd-oneoff/{id}")]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "more"]);
    let tip = git_text(&work, &["rev-parse", "HEAD"]);
    make_two_hours_old(&dir);
    let whole = scopes_stay_up(&fx, "*");
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    assert!(texts(&list).contains("scope gsdmm-oneoff-"), "{list:?}");
    assert_eq!(branch_head(fx.project(), id), None);
    assert!(work.is_dir());

    write_executable(&fx.shims(), "systemctl", &whole);
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert_eq!(branch_head(fx.project(), id), Some(tip));
    assert!(!dir.exists());
}

#[test]
fn a_kept_folder_of_an_orphan_is_shown_until_it_is_removed() {
    let fx = fixture();
    let (id, dir) = old_orphan(&fx);
    fs::write(dir.join("work/orphan.txt"), "nowhere else").unwrap();
    make_two_hours_old(&dir);

    let list = run(&fx, &["list", ALIAS, "--json"]);
    let value: Value = serde_json::from_slice(&list.stdout).unwrap();
    assert!(value[0]["record"].is_null(), "{value}");
    assert_eq!(value[0]["id"], id);
    assert_eq!(value[0]["path"], dir.display().to_string());
    let reason = value[0]["reason"].as_str().unwrap();
    assert!(reason.contains("orphan.txt"), "{value}");
    assert_listed_until_removed(&fx, id, reason);
}

#[test]
fn a_kept_folder_with_an_unreadable_record_is_shown_until_it_is_removed() {
    let fx = fixture();
    let (id, dir) = old_orphan(&fx);
    fs::write(dir.join("run.json"), "{\"schema\": 1,").unwrap();
    make_two_hours_old(&dir);

    // Named or not: the folder is not nothing.
    for args in [
        &["status", ALIAS, "--run-id", id][..],
        &["status", ALIAS][..],
    ] {
        let status = run(&fx, args);
        assert_eq!(status.status.code(), Some(1), "{status:?}");
        let err = String::from_utf8_lossy(&status.stderr);
        assert!(err.contains("cannot be read"), "{err}");
        assert!(err.contains(&dir.display().to_string()), "{err}");
        printed_command(&err, "remove:");
    }
    assert_listed_until_removed(&fx, id, "its record cannot be read");
}

// ---------------------------------------------------------------- pd7: already landed

/// Merge the run's tracked branch into `main` by hand with a `--no-ff` merge commit, then
/// leave an untracked file in the checkout. Returns the merge commit.
fn merge_by_hand(fx: &Fixture, id: &str) -> String {
    git(
        fx.project(),
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "manual",
            &format!("gsd-oneoff/{id}"),
        ],
    );
    fs::write(fx.project().join("untracked.txt"), "mine").unwrap();
    git_text(fx.project(), &["rev-parse", "HEAD"])
}

fn lock_files(fx: &Fixture) -> Vec<PathBuf> {
    fs::read_dir(project_dir(fx))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("land.lock"))
        .filter(|p| p.exists())
        .collect()
}

#[test]
fn already_landed_merge_records_slims_and_deletes_the_branch() {
    let fx = fixture();
    let (id, status) = quick_run(&fx);
    let head = status["record"]["head"].as_str().unwrap().to_owned();
    let manual = merge_by_hand(&fx, &id);
    assert_ne!(manual, head, "a real merge commit");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let out = texts(&merged);
    assert!(
        out.contains("already in main") && out.contains("recorded as landed"),
        "{out}"
    );
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), manual);
    assert_eq!(
        fs::read_to_string(fx.project().join("untracked.txt")).unwrap(),
        "mine",
        "the checkout is untouched"
    );

    let after = status_of_run(&fx, &id);
    let record = &after["record"];
    let landing = &record["landed"][0];
    assert_eq!(landing["kind"], "already-landed", "{record}");
    assert_eq!(landing["detail"], "main", "{record}");
    assert_eq!(landing["merge_sha"], manual.as_str(), "{record}");
    assert_eq!(landing["target_tip"], manual.as_str(), "{record}");
    assert!(record["land_failure"].is_null(), "{record}");
    assert!(record["pruned"]["at"].is_string(), "{record}");
    let branches = git_text(fx.project(), &["branch", "--list", "gsd-oneoff/*"]);
    assert!(
        branches.is_empty(),
        "the tracked branch is gone: {branches}"
    );
    let dir = run_dir(&fx, &id);
    assert!(!dir.join("work").exists(), "the clone is gone");
    assert!(dir_size(&dir) < 1_000_000);
    assert!(!dir.join("land.lock").exists(), "no land.lock is left");

    let again = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(again.status.code(), Some(1), "{again:?}");
}

#[test]
fn already_landed_shows_in_list_and_status() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let manual = merge_by_hand(&fx, &id);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");

    let list = texts(&run(&fx, &["list", ALIAS]));
    assert!(
        list.contains(&id) && list.contains("already-landed"),
        "{list}"
    );
    let human = texts(&run(&fx, &["status", ALIAS, "--run-id", &id]));
    assert!(human.contains("landed:    already-landed"), "{human}");
    assert!(
        human.contains(&format!("contained by {}", &manual[..12])),
        "{human}"
    );
    assert!(
        !human.contains("merge commit") && !human.contains("diff:"),
        "{human}"
    );
}

#[test]
fn already_landed_runs_are_recorded_by_the_scan() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let manual = merge_by_hand(&fx, &id);

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let stderr = String::from_utf8_lossy(&list.stderr).into_owned();
    assert!(
        stderr.contains(&id) && stderr.contains("recorded as landed"),
        "{stderr}"
    );
    let after = status_of_run(&fx, &id);
    let record = &after["record"];
    assert_eq!(record["landed"][0]["kind"], "already-landed", "{record}");
    assert_eq!(
        record["landed"][0]["merge_sha"],
        manual.as_str(),
        "{record}"
    );
    assert!(record["pruned"]["at"].is_string(), "{record}");
    assert!(git_text(fx.project(), &["branch", "--list", "gsd-oneoff/*"]).is_empty());
    let dir = run_dir(&fx, &id);
    assert!(!dir.join("work").exists());
    assert!(!dir.join("land.lock").exists());

    // A second scan changes nothing and creates no lock.
    let record_text = fs::read_to_string(dir.join("run.json")).unwrap();
    let again = run(&fx, &["list", ALIAS]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert_eq!(
        fs::read_to_string(dir.join("run.json")).unwrap(),
        record_text
    );
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));
}

#[test]
fn the_scan_leaves_an_unlanded_run_alone() {
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    // Work that is not in `main`: nothing to record.
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let after = status_of_run(&fx, &id);
    assert!(after["record"]["landed"].as_array().unwrap().is_empty());
    assert!(branch_head(fx.project(), &id).is_some());
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));
}

#[test]
fn no_land_lock_is_left_after_a_landing_a_refusal_or_a_scan() {
    // A normal fast-forward landing.
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));

    // A refused landing (dirty checkout).
    let fx = fixture();
    let (id, _) = quick_run(&fx);
    fs::write(fx.project().join("untracked.txt"), "x").unwrap();
    let refused = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_ne!(refused.status.code(), Some(0), "{refused:?}");
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));

    // A scan over an unlanded finished run, twice.
    for _ in 0..2 {
        let list = run(&fx, &["list", ALIAS]);
        assert_eq!(list.status.code(), Some(0), "{list:?}");
        assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));
    }
}

// ---------------------------------------------------------------- qqm: resume chain, run.lock

/// A paused run resumed from its branch, the resumed run finished. Returns the old and
/// the new run id.
fn finished_resume_chain(fx: &Fixture) -> (String, String) {
    let (old, _) = paused_run(fx);
    fx.write_scenario(&resumed_scenario("  :"));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let out = run(
        fx,
        &[
            "resume", ALIAS, "--run-id", &old, "--from", "branch", "--detach",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let done = wait_run_finished(fx, &new);
    assert_eq!(done["record"]["outcome"]["kind"], "finished", "{done}");
    (old, new)
}

/// A predecessor that is closed out: recorded `already-landed` in `main`, pruned, its
/// clone, branch and locks gone.
fn assert_closed_out(fx: &Fixture, old: &str) {
    let after = status_of_run(fx, old);
    let record = &after["record"];
    assert_eq!(record["landed"][0]["kind"], "already-landed", "{record}");
    assert_eq!(record["landed"][0]["detail"], "main", "{record}");
    assert!(record["pruned"]["at"].is_string(), "{record}");
    let dir = run_dir(fx, old);
    assert!(!dir.join("work").exists(), "the clone is gone");
    assert!(!dir.join("run.lock").exists(), "no run.lock");
    assert!(!dir.join("land.lock").exists(), "no land.lock");
    assert!(dir_size(&dir) < 1_000_000, "{}", dir_size(&dir));
    assert_eq!(branch_head(fx.project(), old), None, "the branch is gone");
}

#[test]
fn resume_chain_landing_closes_out_the_predecessor() {
    let fx = fixture();
    let (old, new) = finished_resume_chain(&fx);
    assert!(
        branch_head(fx.project(), &old).is_some(),
        "the predecessor keeps its branch until the successor lands"
    );

    let merged = run(&fx, &["land", "merge", ALIAS, &new]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let out = String::from_utf8_lossy(&merged.stdout).into_owned();
    // I-05: both runs' commits are the agent's.
    assert!(
        out.contains(&format!("landed 2 commit(s) of {new}")),
        "{out}"
    );
    assert!(!out.contains("by the agent"), "{out}");
    assert!(
        out.contains(&old) && out.contains("recorded as landed"),
        "{out}"
    );
    assert_closed_out(&fx, &old);

    // The scan has nothing left to do.
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    assert!(!texts(&list).contains("has not landed"), "{list:?}");
    let record_text = fs::read_to_string(run_dir(&fx, &old).join("run.json")).unwrap();
    let again = run(&fx, &["list", ALIAS]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert_eq!(
        fs::read_to_string(run_dir(&fx, &old).join("run.json")).unwrap(),
        record_text
    );
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));
}

#[test]
fn resume_chain_predecessor_left_by_an_older_landing_is_closed_by_the_scan() {
    let fx = fixture();
    let (old, new) = finished_resume_chain(&fx);

    // The predecessor's land lock is held, so the landing leaves it alone: the state an
    // older build left behind (the successor merged, the predecessor whole).
    let held = gsd_meta_manager::driver::lock::acquire_at(
        &run_dir(&fx, &old).join("land.lock"),
        &old,
        std::process::id(),
    )
    .expect("the test takes the predecessor's land lock");
    let merged = run(&fx, &["land", "merge", ALIAS, &new]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    let before = status_of_run(&fx, &old);
    assert!(
        before["record"]["landed"].as_array().unwrap().is_empty(),
        "{before}"
    );
    assert!(run_dir(&fx, &old).join("work").exists());
    assert!(branch_head(fx.project(), &old).is_some());
    drop(held);
    // The test's own guard left the file behind; a scan or a landing owns it from here.
    let _ = fs::remove_file(run_dir(&fx, &old).join("land.lock"));

    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let stderr = String::from_utf8_lossy(&list.stderr).into_owned();
    assert!(
        stderr.contains(&old) && stderr.contains("recorded as landed"),
        "{stderr}"
    );
    assert!(!stderr.contains("has not landed"), "{stderr}");
    assert_closed_out(&fx, &old);

    let record_text = fs::read_to_string(run_dir(&fx, &old).join("run.json")).unwrap();
    let again = run(&fx, &["list", ALIAS]);
    assert_eq!(again.status.code(), Some(0), "{again:?}");
    assert_eq!(
        fs::read_to_string(run_dir(&fx, &old).join("run.json")).unwrap(),
        record_text
    );
    assert!(lock_files(&fx).is_empty(), "{:?}", lock_files(&fx));
}

#[test]
fn resume_chain_discarded_successor_keeps_the_predecessor() {
    let fx = fixture();
    let (old, new) = finished_resume_chain(&fx);
    let old_head = status_of_run(&fx, &old)["record"]["head"]
        .as_str()
        .unwrap()
        .to_owned();

    let discarded = run(&fx, &["land", "discard", ALIAS, &new]);
    assert_eq!(discarded.status.code(), Some(0), "{discarded:?}");
    let list = run(&fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let stderr = String::from_utf8_lossy(&list.stderr).into_owned();
    assert!(!stderr.contains("has not landed"), "{stderr}");
    assert!(!stderr.contains("recorded as landed"), "{stderr}");

    let after = status_of_run(&fx, &old);
    let record = &after["record"];
    assert!(record["landed"].as_array().unwrap().is_empty(), "{record}");
    assert!(record["pruned"].is_null(), "{record}");
    assert!(run_dir(&fx, &old).join("work").exists());
    assert_eq!(
        branch_head(fx.project(), &old).as_deref(),
        Some(old_head.as_str())
    );
}

#[test]
fn run_lock_is_removed_when_a_run_ends() {
    let fx = fixture();
    // No `list` or `status` has scanned since the run finished.
    let id = start_with_graces(&fx, PAUSE_HONOURED_SCENARIO, "5", "60");
    assert!(
        run_dir(&fx, &id).join("run.lock").exists(),
        "a live run holds its lock"
    );
    let paused = run(
        &fx,
        &[
            "stop",
            ALIAS,
            "--run-id",
            &id,
            "--pause",
            "--wait-secs",
            "30",
        ],
    );
    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
    assert!(
        wait_until(Duration::from_secs(30), || !run_dir(&fx, &id)
            .join("run.lock")
            .exists()),
        "the paused run left its run.lock"
    );
    let done = wait_run_finished(&fx, &id);
    assert_eq!(done["live"], "finished", "{done}");

    let fx = fixture();
    let (id, _) = quick_run(&fx);
    assert!(!run_dir(&fx, &id).join("run.lock").exists());
}

/// A landing in a process group of its own, as a terminal starts it, that was
/// interrupted while git checks files out.
struct SlowLanding {
    fx: Fixture,
    id: String,
    head: String,
    child: std::process::Child,
}

impl SlowLanding {
    /// The project's checkout pipes the run's summary through a script that waits for
    /// [`SlowLanding::go_on`]. The landing is started and git waits there.
    fn start() -> SlowLanding {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::CommandExt;
        let fx = fixture();
        let (id, status) = quick_run(&fx);
        let head = status["record"]["head"].as_str().unwrap().to_owned();
        let script = fx.scratch.path().join("smudge.sh");
        let rec = fx.rec_dir().display().to_string();
        // It ends with the folder of the test, too.
        let text = format!(
            "#!/bin/sh\ntouch '{rec}/smudging'\n\
             while [ -d '{rec}' ] && [ ! -e '{rec}/go' ]; do sleep 0.05; done\nexec cat\n"
        );
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let attributes = format!("{SUMMARY} filter=slow\n");
        fs::create_dir_all(fx.project().join(".git/info")).unwrap();
        fs::write(fx.project().join(".git/info/attributes"), attributes).unwrap();
        let smudge = script.to_str().unwrap();
        git(fx.project(), &["config", "filter.slow.smudge", smudge]);
        let child = task(&fx, &["land", "merge", ALIAS, &id])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let landing = SlowLanding {
            fx,
            id,
            head,
            child,
        };
        let smudging = landing.fx.rec_dir().join("smudging");
        assert!(
            wait_until(Duration::from_secs(60), || smudging.exists()),
            "git never checked the summary out"
        );
        landing
    }

    /// What Ctrl-C does: INT for every process of the landing's group.
    fn interrupt(&self) {
        let group = format!("-{}", self.child.id());
        let _ = Command::new("kill")
            .args(["-INT", "--", &group])
            .stderr(Stdio::null())
            .status();
    }

    fn go_on(&self) {
        fs::write(self.fx.rec_dir().join("go"), "").unwrap();
    }

    fn main(&self) -> String {
        git_text(self.fx.project(), &["rev-parse", "refs/heads/main"])
    }

    fn assert_whole_checkout(&self) {
        assert_eq!(self.main(), self.head);
        let status = git_text(self.fx.project(), &["status", "--porcelain"]);
        assert_eq!(status, "");
        assert!(self.fx.project().join(SUMMARY).exists());
    }
}

#[test]
fn ctrl_c_does_not_cut_a_fast_forward_short() {
    let mut landing = SlowLanding::start();
    landing.interrupt();
    landing.go_on();
    let mut ended = None;
    assert!(
        wait_until(Duration::from_secs(60), || {
            ended = landing.child.try_wait().unwrap();
            ended.is_some()
        }),
        "the landing did not end"
    );
    landing.assert_whole_checkout();
    assert_eq!(ended.unwrap().code(), Some(0));
    let record = &status_of_run(&landing.fx, &landing.id)["record"];
    assert_eq!(record["landed"][0]["how"], "ff", "{record}");
}

#[test]
fn a_second_ctrl_c_leaves_git_to_finish_and_the_scan_records_the_landing() {
    let mut landing = SlowLanding::start();
    let before = landing.main();
    // Two that arrive at once count as one, so it goes on until the landing has ended.
    let mut ended = None;
    assert!(
        wait_until(Duration::from_secs(60), || {
            landing.interrupt();
            ended = landing.child.try_wait().unwrap();
            ended.is_some()
        }),
        "the landing did not end"
    );
    assert_eq!(ended.unwrap().code(), Some(1));
    let mut said = String::new();
    let stderr = landing.child.stderr.as_mut().unwrap();
    std::io::Read::read_to_string(stderr, &mut said).unwrap();
    assert!(said.contains("still at work"), "{said}");
    assert_eq!(landing.main(), before);
    let record = &status_of_run(&landing.fx, &landing.id)["record"];
    assert_eq!(record["landed"], serde_json::json!([]), "{record}");

    landing.go_on();
    assert!(
        wait_until(Duration::from_secs(60), || landing.main() == landing.head),
        "git did not finish"
    );
    landing.assert_whole_checkout();
    let list = run(&landing.fx, &["list", ALIAS]);
    assert_eq!(list.status.code(), Some(0), "{list:?}");
    let record = &status_of_run(&landing.fx, &landing.id)["record"];
    assert_eq!(record["landed"][0]["kind"], "already-landed", "{record}");
}

// ---------------------------------------------------------------- git data from elsewhere

const ALTERNATES: &str = ".git/objects/info/alternates";

/// A repository that is not the project, with one commit on `work`.
fn other_repository(fx: &Fixture) -> PathBuf {
    let other = fx.scratch.path().join("other");
    fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q", "-b", "work"]);
    fs::write(other.join("private.txt"), "not for the project\n").unwrap();
    git(&other, &["add", "private.txt"]);
    git(&other, &["commit", "-qm", "private"]);
    other
}

/// Every file below `dir` with its content.
fn content(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(content(&path));
        } else {
            found.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
    found.sort();
    found
}

/// [`fixture`] with the files of a driver run left out of the commit, so that the checkout is
/// clean after one.
fn fixture_to_drive() -> Fixture {
    let fx = fixture();
    git(fx.project(), &["rm", "-rq", "--cached", DRIVER_RUNS_REL]);
    git(fx.project(), &["commit", "-q", "--amend", "--no-edit"]);
    fx
}

/// A driver run in the project of [`fixture_to_drive`] that ends after the shell lines `work`, so from now on the
/// project is one an agent worked in.
fn drive(fx: &Fixture, work: &str) {
    drive_and_look_at_nothing(fx, work);
    assert_eq!(git_text(fx.project(), &["status", "--porcelain"]), "");
}

/// Have git ignore the files of driver runs, in the project's own list.
fn leave_out_driver_runs(fx: &Fixture) {
    let exclude = common_dir(fx).join("info/exclude");
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    fs::write(exclude, format!("{DRIVER_RUNS_REL}\n")).unwrap();
}

/// The common git directory of the project, canonical.
fn common_dir(fx: &Fixture) -> PathBuf {
    let shared = git_text(fx.project(), &["rev-parse", "--git-common-dir"]);
    fs::canonicalize(fx.project().join(shared)).unwrap()
}

/// [`drive`] without a git of the test afterwards.
fn drive_and_look_at_nothing(fx: &Fixture, work: &str) {
    drive_with(fx, &[], work);
}

/// [`drive_and_look_at_nothing`] with options of the launch.
fn drive_with(fx: &Fixture, options: &[&str], work: &str) {
    leave_out_driver_runs(fx);
    fx.write_scenario(&format!(
        "set -e\ndriverctl log start --mode headless --loop-mode loop\n{work}\n\
         touch \"$FAKE_CLAUDE_DIR/driven\"\ndriverctl log end --reason all-done\n{ENDS}"
    ));
    let launched = fx.launch(options);
    assert!(launched.status.success(), "{launched:?}");
    assert!(fx.rec_dir().join("driven").exists(), "{launched:?}");
}

/// Run `scenario` to its end as a task and return the run's id and record.
fn finished_run(fx: &Fixture, scenario: &str) -> (String, Value) {
    fx.write_scenario(scenario);
    let out = run(fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_silent_about_git_data(&out);
    let record = status(fx)["record"].clone();
    (record["run_id"].as_str().unwrap().to_owned(), record)
}

/// An ordinary project gets no message about where its git data is.
fn assert_silent_about_git_data(out: &Output) {
    let said = texts(out);
    assert!(!said.contains("git data"), "{said}");
}

/// `said` names `entry` of `whose` git data, and a way out that is no flag.
fn assert_names_the_lead(said: &str, whose: &str, entry: &str) {
    assert!(said.contains("its git data is not its own"), "{said}");
    let named = format!("{entry} in the {whose} is ");
    assert!(said.contains(&named), "{named:?} is not in {said}");
    assert!(!said.contains("--ack-planted"), "{said}");
}

/// The clone of the finished run `id` was not read: nothing of it is recorded, tracked, landed
/// or pushed, and each command names `entry`.
fn assert_clone_not_read(fx: &Fixture, origin: &Path, id: &str, entry: &str) {
    let refs = git_text(fx.project(), &["for-each-ref"]);
    assert_eq!(run(fx, &["list", ALIAS]).status.code(), Some(0));
    let record = status_of_run(fx, id)["record"].clone();
    assert!(record["head"].is_null(), "{record}");
    assert!(record["tracked_branch"].is_null(), "{record}");
    assert_eq!(branch_head(fx.project(), id), None);
    let why = record["unsettled"].as_str().unwrap_or_default();
    assert_names_the_lead(why, "clone", entry);
    for verb in ["merge", "push"] {
        let out = run(fx, &["land", verb, ALIAS, id]);
        assert_eq!(out.status.code(), Some(1), "{verb}: {out:?}");
    }
    assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
    assert_eq!(git_text(origin, &["for-each-ref"]), "");
}

/// The run `id` is pushed to `origin` and landed in the checkout, without a word about git data.
fn assert_pushed_and_landed(fx: &Fixture, origin: &Path, id: &str) {
    let head = branch_head(fx.project(), id).expect("the tracked branch");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    for verb in ["push", "merge"] {
        let out = run(fx, &["land", verb, ALIAS, id]);
        assert_eq!(out.status.code(), Some(0), "{verb}: {out:?}");
        assert_silent_about_git_data(&out);
        assert_eq!(git_text(origin, &["rev-parse", &dest]), head);
    }
    assert_eq!(git_text(fx.project(), &["rev-parse", "HEAD"]), head);
}

#[test]
fn a_work_branch_that_ends_elsewhere_is_not_recorded_tracked_or_pushed() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let other = other_repository(&fx);
    let private = git_text(&other, &["rev-parse", "work"]);
    let before = content(&other);
    let leaves = format!(
        "other={}\nbranch=$(git symbolic-ref HEAD)\n\
         git rev-parse HEAD > \"$FAKE_CLAUDE_DIR/made\"\n\
         echo \"$other/objects\" > {ALTERNATES}\n\
         mkdir -p .git/worktrees\nln -s \"$other\" .git/worktrees/x\n\
         echo 'ref: worktrees/x/refs/heads/work' > \".git/$branch\"\n",
        other.join(".git").display()
    );
    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{leaves}{ENDS}"));
    let clone = run_dir(&fx, &id).join("work");
    let branch = format!(".git/refs/heads/gsd-oneoff/{id}");
    assert_eq!(
        plain_git(&clone, &["rev-parse", "HEAD"]).stdout,
        format!("{private}\n").into_bytes(),
        "the control"
    );

    assert_clone_not_read(&fx, &origin, &id, ALTERNATES);
    fs::remove_file(clone.join(ALTERNATES)).unwrap();
    assert_clone_not_read(&fx, &origin, &id, ".git/worktrees/x");
    fs::remove_file(clone.join(".git/worktrees/x")).unwrap();
    assert_clone_not_read(&fx, &origin, &id, &branch);
    let absent = Command::new("git")
        .current_dir(fx.project())
        .args(["cat-file", "-e", &private])
        .output()
        .unwrap();
    assert!(!absent.status.success(), "{absent:?}");
    assert_eq!(content(&other), before);

    // With its own git data the run is read by the next scan.
    fs::write(clone.join(branch), fx.recorded("made")).unwrap();
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert_pushed_and_landed(&fx, &origin, &id);
}

#[test]
fn objects_from_elsewhere_in_a_clone_are_not_read() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let other = other_repository(&fx);
    let leaves = format!(
        "echo {} > {ALTERNATES}\n",
        other.join(".git/objects").display()
    );
    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{leaves}{ENDS}"));
    assert_clone_not_read(&fx, &origin, &id, ALTERNATES);

    fs::remove_file(run_dir(&fx, &id).join("work").join(ALTERNATES)).unwrap();
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert_pushed_and_landed(&fx, &origin, &id);
}

#[test]
fn a_resolver_clone_that_leads_elsewhere_is_not_written() {
    let fx = conflict_fixture();
    let other = other_repository(&fx);
    let leaves = format!(
        "mkdir -p .git/worktrees .git/refs/gsdmm\nln -s {} .git/worktrees/x\n\
         echo 'ref: worktrees/x/refs/heads/work' > .git/refs/gsdmm/land",
        other.join(".git").display()
    );
    let (id, _, tip) = conflicting_run(&fx, &leaving_scenario("", &leaves));
    let before = content(&other);
    let out = run(&fx, &["land", "merge", ALIAS, &id]);
    let after = assert_nothing_landed(&fx, &id, &tip, &out);
    let why = after["record"]["land_failure"].to_string();
    assert_names_the_lead(&why, "clone", ".git/worktrees/x");
    assert_eq!(content(&other), before);

    // A resolver that leaves the clone's git data as it is lands the same run.
    fx.write_scenario(&leaving_scenario("", ""));
    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
}

/// The clones of all runs of the project.
fn clones(fx: &Fixture) -> Vec<PathBuf> {
    let runs = fs::read_dir(project_dir(fx)).unwrap();
    let mut found: Vec<_> = runs
        .map(|entry| entry.unwrap().path().join("work"))
        .filter(|work| work.exists())
        .collect();
    found.sort();
    found
}

#[test]
fn a_project_with_git_data_from_elsewhere_is_not_cloned_or_landed_into() {
    let fx = fixture_to_drive();
    let origin = with_origin(&fx);
    let (paused, _) = paused_run(&fx);
    let (tracked, head) = run_without_its_clone(&fx);
    let (with_clone, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let other = other_repository(&fx);
    drive(
        &fx,
        &format!(
            "echo {} > {ALTERNATES}",
            other.join(".git/objects").display()
        ),
    );
    let refs = git_text(fx.project(), &["for-each-ref"]);
    let before = clones(&fx);
    assert_eq!(before.len(), 2, "{before:?}");

    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{ENDS}"));
    for args in [
        &["run", ALIAS, "--text", "make it", "--foreground"][..],
        &["resume", ALIAS, "--run-id", &paused, "--from", "branch"],
        &["resume", ALIAS, "--run-id", &paused, "--from", "master"],
        &["land", "merge", ALIAS, &with_clone],
        &["land", "merge", ALIAS, &tracked],
        &["land", "push", ALIAS, &with_clone],
        &["land", "push", ALIAS, &tracked],
    ] {
        let out = run(&fx, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert_names_the_lead(&texts(&out), "project", ALTERNATES);
        assert_eq!(clones(&fx), before, "{args:?}");
    }
    assert_eq!(run(&fx, &["list", ALIAS]).status.code(), Some(0));
    assert_eq!(clones(&fx), before);
    assert_eq!(git_text(fx.project(), &["for-each-ref"]), refs);
    assert_eq!(git_text(&origin, &["for-each-ref"]), "");

    fs::remove_file(fx.project().join(ALTERNATES)).unwrap();
    let pushed = run(&fx, &["land", "push", ALIAS, &tracked]);
    assert_eq!(pushed.status.code(), Some(0), "{pushed:?}");
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{tracked}");
    assert_eq!(git_text(&origin, &["rev-parse", &dest]), head);
    let merged = run(&fx, &["land", "merge", ALIAS, &with_clone]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(
        git_text(fx.project(), &["rev-parse", "main"]),
        record["head"].as_str().unwrap()
    );
}

/// Where the owner keeps the git data is not for the program to judge.
#[test]
fn a_project_no_driver_worked_in_is_served_as_it_is() {
    let fx = fixture();
    let origin = with_origin(&fx);
    let other = other_repository(&fx);
    let own = fx.project().join(".git");
    let places = fx.scratch.path().join("places");
    fs::create_dir(&places).unwrap();
    git(fx.project(), &["pack-refs", "--all"]);
    for name in ["logs", "packed-refs"] {
        fs::rename(own.join(name), places.join(name)).unwrap();
        std::os::unix::fs::symlink(places.join(name), own.join(name)).unwrap();
    }
    let objects = other.join(".git/objects").display().to_string();
    fs::write(fx.project().join(ALTERNATES), objects + "\n").unwrap();

    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    assert_pushed_and_landed(&fx, &origin, &id);
    assert!(fs::symlink_metadata(own.join("logs")).unwrap().is_symlink());
}

/// Make the project a clone that takes its first commits from a store beside it.
fn as_reference_clone(fx: &Fixture) -> PathBuf {
    let root = fx.scratch.path();
    let (origin, store, clone) = (
        root.join("origin.git"),
        root.join("store.git"),
        root.join("reference-clone"),
    );
    let project = fx.project().display().to_string();
    git(root, &["clone", "-q", "--bare", &project, "store.git"]);
    git(root, &["init", "-q", "--bare", "origin.git"]);
    let [from, reference, to] = [&origin, &store, &clone].map(|p| p.display().to_string());
    git(&store, &["push", "-q", &from, "main"]);
    git(
        root,
        &[
            "clone",
            "-q",
            "-b",
            "main",
            "--reference",
            &reference,
            &from,
            &to,
        ],
    );
    fs::remove_dir_all(fx.project().join(".git")).unwrap();
    fs::rename(clone.join(".git"), fx.project().join(".git")).unwrap();
    git(fx.project(), &["reset", "-q", "--hard"]);
    assert!(fx.project().join(ALTERNATES).is_file());
    origin
}

#[test]
fn a_task_in_a_reference_clone_is_landed_and_pushed() {
    let fx = fixture_to_drive();
    let origin = as_reference_clone(&fx);
    drive(&fx, "");
    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let clone = run_dir(&fx, &id).join("work");
    assert!(clone.join(ALTERNATES).is_file(), "the store is shared");
    assert_pushed_and_landed(&fx, &origin, &id);
}

/// Put the git directory of the project in the scratch folder, where a `.git` file names it.
fn with_a_separate_git_dir(fx: &Fixture) {
    let place = fx.scratch.path().join("git-data").display().to_string();
    git(fx.project(), &["init", "-q", "--separate-git-dir", &place]);
    assert!(fx.project().join(".git").is_file());
}

/// Make the project a worktree of a repository in the scratch folder.
fn as_linked_worktree(fx: &Fixture) {
    let main = fx.scratch.path().join("main");
    fs::create_dir(&main).unwrap();
    for entry in fs::read_dir(fx.project()).unwrap() {
        let entry = entry.unwrap();
        fs::rename(entry.path(), main.join(entry.file_name())).unwrap();
    }
    let project = fx.project().display().to_string();
    git(&main, &["worktree", "add", "-q", "-b", "feature", &project]);
    assert!(fx.project().join(".git").is_file());
}

#[test]
fn a_task_in_a_linked_worktree_is_landed_and_pushed() {
    let fx = fixture();
    as_linked_worktree(&fx);
    let origin = with_origin(&fx);
    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    assert_pushed_and_landed(&fx, &origin, &id);
}

#[test]
fn a_task_in_a_project_whose_git_directory_is_elsewhere_is_landed_and_pushed() {
    for layout in ["a link", "a separate git directory", "a submodule"] {
        let fx = fixture();
        let dot_git = fx.project().join(".git");
        match layout {
            "a link" => {
                let place = fx.scratch.path().join("git-data");
                fs::rename(&dot_git, &place).unwrap();
                std::os::unix::fs::symlink(&place, &dot_git).unwrap();
            }
            "a separate git directory" => with_a_separate_git_dir(&fx),
            _ => {
                let modules = fx.scratch.path().join("super/.git/modules");
                fs::create_dir_all(&modules).unwrap();
                let place = modules.join("project");
                let root = fx.project().display().to_string();
                git(fx.project(), &["config", "core.worktree", &root]);
                fs::rename(&dot_git, &place).unwrap();
                fs::write(&dot_git, format!("gitdir: {}\n", place.display())).unwrap();
            }
        }
        let origin = with_origin(&fx);
        let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
        assert_pushed_and_landed(&fx, &origin, &id);
    }
}

#[test]
fn a_task_that_adds_a_worktree_and_a_submodule_is_landed_and_pushed() {
    let fx = fixture_to_drive();
    let origin = with_origin(&fx);
    let library = other_repository(&fx);
    // What a project has besides its commits: a hook, a clone of another project, large files.
    let project = fx.project();
    let hook_ran = fx.scratch.path().join("hook-ran");
    let hook = format!("#!/bin/sh\ntouch {}\n", hook_ran.display());
    write_executable(&project.join(".git/hooks"), "post-merge", &hook);
    fs::write(project.join(".gitignore"), "/vendor/\n").unwrap();
    git(project, &["init", "-q", "vendor/nested"]);
    fs::write(project.join("vendor/large.bin"), vec![b'x'; 24 << 20]).unwrap();
    fs::write(project.join("data.bin"), vec![b'x'; 12 << 20]).unwrap();
    git(project, &["add", ".gitignore", "data.bin"]);
    git(project, &["commit", "-qm", "data"]);
    drive(&fx, "");

    let adds = format!(
        "$G worktree add -q -b side vendor/beside\n\
         $G -c protocol.file.allow=always submodule --quiet add {} library\n\
         $G commit -qm 'add a library'\n",
        library.display()
    );
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{adds}{ENDS}"));
    assert_eq!(record["commits"], 2, "{record}");
    let clone = run_dir(&fx, &id).join("work");
    assert!(clone.join(".git/worktrees/beside").is_dir());
    assert!(clone.join(".git/modules/library").is_dir());
    assert_pushed_and_landed(&fx, &origin, &id);
    assert!(project.join(".gitmodules").is_file());
    assert!(hook_ran.exists(), "the project's hook ran");
}

#[test]
fn a_clone_without_a_record_is_read_with_the_projects_alternates() {
    let fx = fixture_to_drive();
    let origin = as_reference_clone(&fx);
    drive(&fx, "");
    let (first, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let record = run_dir(&fx, &first).join("own-git.json");
    fs::remove_file(&record).unwrap();

    let merged = run(&fx, &["land", "merge", ALIAS, &first]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_silent_about_git_data(&merged);

    // What the project does not have may be from the agent.
    let (second, _) = finished_run(
        &fx,
        &format!("{COMMITS_AND_REPORTS}{ENDS}").replace("made.txt", "second.txt"),
    );
    let dir = run_dir(&fx, &second);
    fs::remove_file(dir.join("own-git.json")).unwrap();
    let list = dir.join("work").join(ALTERNATES);
    let before = fs::read_to_string(&list).unwrap();
    let other = other_repository(&fx).join(".git/objects");
    fs::write(&list, format!("{before}{}\n", other.display())).unwrap();
    let pushed = run(&fx, &["land", "push", ALIAS, &second]);
    assert_eq!(pushed.status.code(), Some(1), "{pushed:?}");
    let said = texts(&pushed);
    assert_names_the_lead(&said, "clone", ALTERNATES);
    assert!(said.contains("/other/.git/objects"), "{said}");

    fs::write(&list, before).unwrap();
    assert_pushed_and_landed(&fx, &origin, &second);
}

// ---------------------------------------------------------------- history as it is

/// The shell lines of a resolver that resolves the conflict and commits with the first head as
/// the only parent. `$made` is the commit, `$first` and `$second` are the two heads.
const COMMITS_WITH_ONE_PARENT: &str = r#"
  printf 'merged\n' > shared.txt
  $G add shared.txt
  first=$(git rev-parse HEAD)
  second=$(git rev-parse MERGE_HEAD)
  git merge --quit
  $G commit -qm resolved
  made=$(git rev-parse HEAD)
"#;

/// A graft that gives `$made` both heads as its parents.
const GRAFTS_BOTH_PARENTS: &str = r#"
  mkdir -p .git/info
  echo "$made $first $second" > .git/info/grafts
"#;

const RESOLVER_REPORTS: &str = r#"
  gsd-meta-manager taskctl report --status done --headline resolved --verified "true: ok"
  printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn a_merge_lands_only_with_the_parents_it_really_has() {
    let replaced = "git replace --graft \"$made\" \"$first\" \"$second\"\n";
    let third = r#"
  tree=$(git rev-parse HEAD^{tree})
  other=$($G commit-tree -m other "$tree")
  made=$($G commit-tree -p "$first" -p "$second" -p "$other" -m three "$tree")
  git reset -q --soft "$made"
  git replace "$made" "$($G commit-tree -p "$first" -p "$second" -m two "$tree")"
"#;
    for (row, says) in [
        ("a graft", GRAFTS_BOTH_PARENTS),
        ("a replace ref", replaced),
        ("a third parent", third),
    ] {
        let fx = conflict_fixture();
        let resolver = format!("{COMMITS_WITH_ONE_PARENT}{says}{RESOLVER_REPORTS}");
        let (id, status, tip) = conflicting_run(&fx, &merge_scenario(&resolver));
        let head = status["record"]["head"].as_str().unwrap().to_owned();
        let out = run(&fx, &["land", "merge", ALIAS, &id]);
        let shown = head_parents(&run_dir(&fx, &id).join("land/1/work"));
        assert_eq!(shown[1..], [tip.clone(), head], "the control, {row}");
        let said = texts(&out);
        assert!(
            said.contains("did not commit a merge of the two heads"),
            "{row}: {said}"
        );
        assert_nothing_landed(&fx, &id, &tip, &out);
        assert!(run_dir(&fx, &id).join("work").is_dir(), "{row}");
    }
}

#[test]
fn a_resume_starts_only_from_a_real_merge() {
    let fx = conflict_fixture();
    let old = paused_conflicting_run(&fx);
    let resolver = format!("{COMMITS_WITH_ONE_PARENT}{GRAFTS_BOTH_PARENTS}{RESOLVER_REPORTS}");
    fx.write_scenario(&resumed_scenario(&resolver));
    fs::write(fx.rec_dir().join("release"), "").unwrap();
    let args = ["resume", ALIAS, "--run-id", &old, "--from", "master"];
    let out = run(&fx, &[&args[..], &["--detach"]].concat());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let new = resumed_id(&out);
    let record = wait_run_finished(&fx, &new)["record"].clone();
    assert_eq!(record["outcome"]["kind"], "failed", "{record}");
    let shown = head_parents(&run_dir(&fx, &new).join("work"));
    assert_eq!(shown.len(), 3, "the control");
    let why = record["resume_merge"]["failure"].as_str().unwrap();
    assert!(
        why.contains("did not commit a merge of the two heads"),
        "{why}"
    );
    assert!(!fx.rec_dir().join("agent-session").exists(), "{record}");
}

#[test]
fn nothing_is_written_into_a_clone_to_land_from_it() {
    let folder = "git update-ref refs/gsdmm/land/x HEAD\n";
    let symbolic = r#"
  keep=$($G commit-tree -p HEAD -m keep HEAD^{tree})
  git branch keep "$keep"
  echo "$keep" > "$FAKE_CLAUDE_DIR/keep"
  git symbolic-ref refs/gsdmm/land refs/heads/keep
"#;
    for (row, leaves) in [("a folder", folder), ("a symbolic ref", symbolic)] {
        let fx = conflict_fixture();
        let (id, status, tip) = conflicting_run(&fx, &leaving_scenario("", leaves));
        let head = status["record"]["head"].as_str().unwrap().to_owned();
        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{row}: {merged:?}");
        assert_eq!(head_parents(fx.project())[1..], [tip, head], "{row}");
        if leaves == symbolic {
            // The project lacks the commit, so the clone with it stays.
            let clone = run_dir(&fx, &id).join("land/1/work");
            let keep = git_text(&clone, &["rev-parse", "keep"]);
            assert_eq!(keep, fx.recorded("keep").trim());
        }
    }
}

/// Commit `name` to the project, `later` seconds from now.
fn commit_later(fx: &Fixture, name: &str, later: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let date = format!("@{} +0000", now.as_secs() + later);
    fs::write(fx.project().join(name), name).unwrap();
    git(fx.project(), &["add", name]);
    let committed = Command::new("git")
        .current_dir(fx.project())
        .envs([("GIT_COMMITTER_DATE", &date), ("GIT_AUTHOR_DATE", &date)])
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["commit", "-qm", name])
        .status();
    assert!(committed.unwrap().success());
}

/// Whether plain git in `dir` takes `old` for an ancestor of `new`.
fn plain_is_ancestor(dir: &Path, old: &str, new: &str) -> bool {
    let asked = Command::new("git")
        .current_dir(dir)
        .args(["merge-base", "--is-ancestor", old, new])
        .output();
    asked.unwrap().status.success()
}

#[test]
fn a_history_the_project_is_told_wrong_is_no_landing() {
    type Tells = fn(&Path, &str, &str, &str);
    let graft: Tells = |project, commit, parent, head| {
        fs::create_dir_all(project.join(".git/info")).unwrap();
        let line = format!("{commit} {parent} {head}\n");
        fs::write(project.join(".git/info/grafts"), line).unwrap();
    };
    let replace: Tells = |project, commit, parent, head| {
        git(project, &["replace", "--graft", commit, parent, head]);
    };
    let graph: Tells = |project, commit, parent, head| {
        misstate_commit(&project.join(".git"), commit, &[parent, head], None);
    };
    for (row, tells) in [
        ("a graft", graft),
        ("a replace ref", replace),
        ("a commit-graph", graph),
    ] {
        let fx = with_identity(fixture());
        let (id, status) = quick_run(&fx);
        let head = status["record"]["head"].as_str().unwrap().to_owned();
        for n in 1..=4 {
            commit_later(&fx, &format!("later-{n}"), n);
        }
        let of = |name: &str| git_text(fx.project(), &["rev-parse", name]);
        let tip = of("main");
        tells(fx.project(), &of("main~1"), &of("main~2"), &head);
        assert!(
            plain_is_ancestor(fx.project(), &head, "main"),
            "the control, {row}"
        );

        let list = run(&fx, &["list", ALIAS]);
        assert_eq!(list.status.code(), Some(0), "{row}: {list:?}");
        let record = status_of_run(&fx, &id)["record"].clone();
        assert_eq!(record["landed"], serde_json::json!([]), "{row}: {record}");

        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{row}: {merged:?}");
        assert_eq!(head_parents(fx.project())[1..], [tip, head], "{row}");
    }
}

/// How many packs the repository at `git_dir` has.
fn packs(git_dir: &Path) -> usize {
    let files = fs::read_dir(git_dir.join("objects/pack")).unwrap();
    let is_pack = |path: &Path| path.extension().is_some_and(|e| e == "pack");
    files
        .filter(|f| is_pack(&f.as_ref().unwrap().path()))
        .count()
}

#[test]
fn a_landing_leaves_history_that_only_a_graft_holds() {
    let fx = with_identity(fixture());
    let project = fx.project();
    let tree = git_text(project, &["rev-parse", "HEAD^{tree}"]);
    let made = |message: &str| git_text(project, &["commit-tree", "-m", message, &tree]);
    let (old, other) = (made("old"), made("other"));
    let root = git_text(project, &["rev-parse", "HEAD"]);
    fs::create_dir_all(project.join(".git/info")).unwrap();
    fs::write(project.join(".git/info/grafts"), format!("{root} {old}\n")).unwrap();
    git(project, &["repack", "-q", "-a", "-d"]);
    git(project, &["replace", &root, &other]);
    fs::write(project.join("more.txt"), "more\n").unwrap();
    git(project, &["add", "more.txt"]);
    git(project, &["commit", "-qm", "more"]);
    git(project, &["repack", "-q", "-d"]);
    git(project, &["prune-packed", "-q"]);
    // Named, because newer versions of git have another default that packs less.
    for (key, value) in [
        ("maintenance.strategy", "gc"),
        ("gc.autoPackLimit", "1"),
        ("gc.autoDetach", "false"),
        ("gc.pruneExpire", "now"),
    ] {
        git(project, &["config", key, value]);
    }
    let git_dir = project.join(".git");
    assert_eq!(packs(&git_dir), 2);
    let copy = fx.scratch.path().join("copy.git");
    let copied = Command::new("cp")
        .arg("-a")
        .args([&git_dir, &copy])
        .status();
    assert!(copied.unwrap().success());

    let is_silent = |out: &Output| {
        let said = texts(out).to_lowercase();
        for word in ["graft", "replace", "hint:", "packing"] {
            assert!(!said.contains(word), "{word}: {said}");
        }
    };
    let scenario = format!("{COMMITS_AND_REPORTS}{ENDS}");
    for (how, file) in [("ff", "made.txt"), ("merge", "second.txt")] {
        let (id, _) = finished_run(&fx, &scenario.replace("made.txt", file));
        if how == "merge" {
            fs::write(project.join("owner.txt"), "owner\n").unwrap();
            git(project, &["add", "owner.txt"]);
            let quiet = ["-c", "maintenance.auto=false", "-c", "gc.auto=0"];
            git(project, &[&quiet[..], &["commit", "-qm", "owner"]].concat());
        }
        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{merged:?}");
        is_silent(&merged);
        let record = status_of_run(&fx, &id)["record"].clone();
        assert_eq!(record["landed"][0]["how"], how, "{record}");
        git(project, &["cat-file", "-e", &old]);
        assert_eq!(packs(&git_dir), 2, "{how}");
    }

    let from = git_dir.display().to_string();
    git(&copy, &["fetch", "-q", &from, "main"]);
    assert_eq!(packs(&copy), 1, "the control");
}

#[test]
fn a_commit_only_the_clone_has_keeps_it_whatever_its_commit_graph_says() {
    let fx = fixture();
    let side = r#"
base=$(git rev-parse HEAD~1)
side=$(GIT_COMMITTER_DATE="@1000000000 +0000" $G commit-tree -p "$base" -m side "$base^{tree}")
git update-ref --create-reflog refs/heads/side "$side"
"#;
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{side}{ENDS}"));
    let clone = run_dir(&fx, &id).join("work");
    let of = |name: &str| git_text(&clone, &["rev-parse", name]);
    let (head, side) = (record["head"].as_str().unwrap(), of("side"));
    misstate_commit(&clone.join(".git"), head, &[&of("HEAD~1"), &side], None);
    let shown = git_text(&clone, &["rev-list", "--parents", "-n", "1", head]);
    assert!(shown.ends_with(&side), "the control: {shown}");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    assert!(clone.is_dir(), "{merged:?}");
    let kept = status_of_run(&fx, &id)["record"]["kept"].clone();
    let reason = kept[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains(&side[..12]), "{kept}");
}

#[test]
fn a_staged_change_is_seen_whatever_the_commit_graph_says() {
    let fx = fixture();
    let (id, _) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let project = fx.project();
    fs::write(project.join("staged.txt"), "the owner's\n").unwrap();
    git(project, &["add", "staged.txt"]);
    let (tip, tree) = (
        git_text(project, &["rev-parse", "main"]),
        git_text(project, &["write-tree"]),
    );
    misstate_commit(&project.join(".git"), &tip, &[], Some(&tree));
    let plain = git_text(project, &["status", "--porcelain"]);
    assert_eq!(plain, "", "the control");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(1), "{merged:?}");
    let said = texts(&merged);
    assert!(said.contains("uncommitted or untracked changes"), "{said}");
    assert_eq!(git_text(project, &["rev-parse", "main"]), tip);
}

#[test]
fn a_run_is_not_tracked_through_a_symbolic_ref() {
    let fx = fixture();
    let made = format!(
        "git -C '{}' symbolic-ref \"$(git symbolic-ref HEAD)\" refs/heads/elsewhere\n",
        fx.project().display()
    );
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{made}{ENDS}"));
    let head = record["head"].as_str().unwrap();
    let branches = git_text(fx.project(), &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(branches, "refs/heads/main");
    assert!(record["tracked_branch"].is_null(), "{record}");
    let note = record["tracking_note"].as_str().unwrap();
    assert!(note.contains("dangling symref"), "{note}");

    let merged = run(&fx, &["land", "merge", ALIAS, &id]);
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
    let branches = git_text(fx.project(), &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(branches, "refs/heads/main");
}

#[test]
fn a_cut_in_the_history_of_a_clone_hides_nothing() {
    let shallow = "git rev-parse HEAD > .git/shallow\n";
    let graft = "mkdir -p .git/info\ngit rev-parse HEAD > .git/info/grafts\n";
    let commits = COMMITS_AND_REPORTS.replace(
        "gsd-meta-manager",
        "for n in 2 3; do echo $n > made-$n.txt; $G add .; $G commit -qm $n; done\n\
         gsd-meta-manager",
    );
    for (row, leaves) in [
        ("shallow", shallow),
        ("a graft", graft),
        ("a commit-graph", ""),
    ] {
        let fx = fixture();
        let origin = with_origin(&fx);
        let (id, record) = finished_run(&fx, &format!("{commits}{leaves}{ENDS}"));
        let head = record["head"].as_str().unwrap();
        let clone = run_dir(&fx, &id).join("work");
        if leaves.is_empty() {
            misstate_commit(&clone.join(".git"), head, &[], None);
        }
        let count = |dir: &Path, name: &str| git_text(dir, &["rev-list", "--count", name]);
        assert_eq!(count(&clone, "HEAD"), "1", "the control, {row}");

        assert_eq!(record["commits"], 3, "{row}: {record}");
        let tracked = format!("refs/heads/gsd-oneoff/{id}");
        assert_eq!(record["tracked_branch"], tracked, "{row}: {record}");
        assert_eq!(count(fx.project(), &tracked), "4", "{row}");
        let pushed = run(&fx, &["land", "push", ALIAS, &id]);
        assert_eq!(pushed.status.code(), Some(0), "{row}: {pushed:?}");
        let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
        assert_eq!(count(&origin, &dest), "4", "{row}");
        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{row}: {merged:?}");
        assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), head);
        assert_eq!(count(fx.project(), "main"), "4", "{row}");
    }
}

/// Make the project a clone that has only the last of its commits, and return the repository
/// that has them all.
fn as_shallow_clone(fx: &Fixture) -> PathBuf {
    let root = fx.scratch.path();
    for name in ["one.txt", "two.txt"] {
        fs::write(fx.project().join(name), name).unwrap();
        git(fx.project(), &["add", name]);
        git(fx.project(), &["commit", "-qm", name]);
    }
    let project = fx.project().display().to_string();
    git(root, &["clone", "-q", "--bare", &project, "whole.git"]);
    let whole = root.join("whole.git");
    let from = format!("file://{}", whole.display());
    git(root, &["clone", "-q", "--depth=1", &from, "shallow"]);
    fs::remove_dir_all(fx.project().join(".git")).unwrap();
    fs::rename(root.join("shallow/.git"), fx.project().join(".git")).unwrap();
    git(fx.project(), &["reset", "-q", "--hard"]);
    assert_eq!(
        git_text(fx.project(), &["rev-list", "--count", "HEAD"]),
        "1"
    );
    whole
}

#[test]
fn a_one_off_in_a_shallow_project_is_landed() {
    for has_records in [true, false] {
        let fx = fixture();
        let whole = as_shallow_clone(&fx);
        let fx = with_identity(fx);
        let project = fx.project();
        let scenario = format!("{COMMITS_AND_REPORTS}{ENDS}");
        for (row, how) in [("ff", "ff"), ("merge", "merge"), ("made whole", "ff")] {
            let file = format!("{}.txt", row.replace(' ', "-"));
            let (id, record) = finished_run(&fx, &scenario.replace("made.txt", &file));
            assert_eq!(record["commits"], 1, "{row}: {record}");
            assert!(record["tracked_branch"].is_string(), "{row}: {record}");
            match row {
                "merge" => {
                    fs::write(project.join("owner.txt"), "owner\n").unwrap();
                    git(project, &["add", "owner.txt"]);
                    git(project, &["commit", "-qm", "owner"]);
                }
                "made whole" => {
                    let from = whole.display().to_string();
                    git(project, &["fetch", "-q", "--unshallow", &from, "main"]);
                    assert!(!project.join(".git/shallow").exists());
                }
                _ => {}
            }
            // An older clone has none. What the project has says then where it was cut.
            if !has_records && row != "made whole" {
                for name in ["own-git.json", "own-shallow"] {
                    fs::remove_file(run_dir(&fx, &id).join(name)).unwrap();
                }
            }
            let merged = run(&fx, &["land", "merge", ALIAS, &id]);
            assert_eq!(merged.status.code(), Some(0), "{row}: {merged:?}");
            let said = texts(&merged).to_lowercase();
            for word in ["shallow", "warning", "history"] {
                assert!(!said.contains(word), "{row}: {word}: {said}");
            }
            let record = status_of_run(&fx, &id)["record"].clone();
            assert_eq!(record["landed"][0]["how"], how, "{row}: {record}");
            assert!(
                !run_dir(&fx, &id).join("work").exists(),
                "{row}: {merged:?}"
            );
        }
    }
}

// ---------------------------------------------------------------- submodules of the project

/// Settings of the user with which git looks into submodules wherever it can.
const LOOKS_INTO_SUBMODULES: &str = "[submodule]\n\trecurse = true\n\
    [diff]\n\tsubmodule = diff\n\tignoreSubmodules = none\n\
    [status]\n\tsubmoduleSummary = true\n\
    [merge]\n\tautoStash = true\n\
    [fetch]\n\trecurseSubmodules = true\n";

/// Commit a repository in the project at `library`, as a submodule or only as its commit.
fn add_library(fx: &Fixture, is_listed: bool) {
    let (project, source) = (fx.project(), other_repository(fx));
    let source = source.display().to_string();
    let allowed = ["-c", "protocol.file.allow=always"];
    let add: &[&str] = match is_listed {
        true => &["submodule", "--quiet", "add", &source, "library"],
        false => &["clone", "-q", &source, "library"],
    };
    git(project, &[&allowed, add].concat());
    git(project, &["add", "library"]);
    git(project, &["commit", "-qm", "add a library"]);
    assert_eq!(project.join(".gitmodules").exists(), is_listed);
}

/// Shell lines of a driver run that has the repository at `library` name the `clean` of
/// `plants` as a filter, for a file git has to read again.
fn filter_in_the_library(plants: &Plants) -> String {
    format!(
        "at=$(git -C library rev-parse --absolute-git-dir)\n\
         git -C library config filter.planted.clean '{}'\nmkdir -p \"$at/info\"\n\
         echo '* filter=planted' > \"$at/info/attributes\"\n\
         touch -t 200101010000 library/private.txt",
        plants.dir.join("clean").display()
    )
}

/// Commit in the repository at `library`. Returns the commit.
fn move_library(fx: &Fixture) -> String {
    let library = fx.project().join("library");
    git(&library, &["commit", "-q", "--allow-empty", "-m", "more"]);
    git_text(&library, &["rev-parse", "HEAD"])
}

fn assert_no_program_of_the_library_at_a_landing(is_listed: bool) {
    for moved_on in [false, true] {
        let fx = with_identity(fixture_to_drive());
        let project = fx.project();
        add_library(&fx, is_listed);
        fs::write(fx.home().join(".gitconfig"), LOOKS_INTO_SUBMODULES).unwrap();
        let plants = Plants::new(&fx, "library");
        drive_and_look_at_nothing(&fx, &filter_in_the_library(&plants));
        assert_eq!(plants.ran(), [""; 0], "the driver run");
        let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
        assert_eq!(plants.ran(), [""; 0], "the run");
        let head = record["head"].as_str().unwrap();
        if moved_on {
            fs::write(project.join("unrelated.txt"), "x").unwrap();
            git(project, &["add", "unrelated.txt"]);
            git(project, &["commit", "-qm", "moved on"]);
            // The commit looked into the library.
            plants.ran();
            make_two_hours_old(&project.join("library/private.txt"));
        }

        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{merged:?}");
        assert_eq!(plants.ran(), [""; 0], "the landing, moved on: {moved_on}");
        let how = &status_of_run(&fx, &id)["record"]["landed"][0]["how"];
        assert_eq!(*how, if moved_on { "merge" } else { "ff" });
        let parents = head_parents(project);
        assert!(parents.iter().any(|id| id == head), "{parents:?}");
        assert!(project.join("made.txt").is_file());

        plain_git(project, &["status"]);
        assert_eq!(plants.ran(), ["clean"], "the control");
    }
}

#[test]
fn a_landing_starts_no_program_of_a_submodule() {
    assert_no_program_of_the_library_at_a_landing(true);
}

#[test]
fn a_landing_starts_no_program_of_a_nested_repository() {
    assert_no_program_of_the_library_at_a_landing(false);
}

/// `land merge` of the run `id` stops at a checkout that is not clean, and `main` stays.
fn assert_stopped_by_a_change(fx: &Fixture, id: &str) {
    let main = git_text(fx.project(), &["rev-parse", "main"]);
    let out = run(fx, &["land", "merge", ALIAS, id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = texts(&out);
    assert!(said.contains("uncommitted or untracked changes"), "{said}");
    assert_eq!(git_text(fx.project(), &["rev-parse", "main"]), main);
}

/// `land merge` of the run `id` fast-forwards `main` and says nothing about the checkout.
fn assert_landed_as_usual(fx: &Fixture, id: &str, record: &Value) {
    let out = run(fx, &["land", "merge", ALIAS, id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let said = texts(&out);
    for word in ["library", "submodule", "uncommitted"] {
        assert!(!said.contains(word), "{said}");
    }
    let main = git_text(fx.project(), &["rev-parse", "main"]);
    assert_eq!(record["head"], main.as_str());
}

#[test]
fn a_moved_submodule_commit_stops_a_landing() {
    let fx = fixture();
    add_library(&fx, true);
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    move_library(&fx);
    assert_stopped_by_a_change(&fx, &id);
    git(fx.project(), &["add", "library"]);
    assert_stopped_by_a_change(&fx, &id);

    git(fx.project(), &["reset", "-q", "--", "library"]);
    let library = fx.project().join("library");
    git(&library, &["reset", "-q", "--hard", "HEAD~1"]);
    assert_landed_as_usual(&fx, &id, &record);
}

#[test]
fn a_submodule_the_owner_ignores_does_not_stop_a_landing() {
    let fx = fixture();
    add_library(&fx, true);
    let project = fx.project();
    let ignore = ["-f", ".gitmodules", "submodule.library.ignore", "all"];
    git(project, &[&["config"], &ignore[..]].concat());
    git(project, &["commit", "-q", "-m", "ignore it", ".gitmodules"]);
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let there = move_library(&fx);
    let staged = format!("160000,{there},library");
    git(project, &["update-index", "--cacheinfo", &staged]);
    assert_stopped_by_a_change(&fx, &id);

    git(project, &["reset", "-q", "--", "library"]);
    assert_landed_as_usual(&fx, &id, &record);
    let library = project.join("library");
    assert_eq!(git_text(&library, &["rev-parse", "HEAD"]), there);
}

#[test]
fn changed_files_in_a_submodule_do_not_stop_a_landing() {
    let fx = fixture();
    add_library(&fx, true);
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let library = fx.project().join("library");
    fs::write(library.join("private.txt"), "changed\n").unwrap();
    fs::write(library.join("new.txt"), "new\n").unwrap();
    assert_landed_as_usual(&fx, &id, &record);
    let status = git_text(&library, &["status", "--porcelain"]);
    assert_eq!(status, "M private.txt\n?? new.txt");
    let changed = fs::read_to_string(library.join("private.txt")).unwrap();
    assert_eq!(changed, "changed\n");
}

// ---------------------------------------------------------------- a partial clone as project

/// Make the project a clone that left the file contents out and lacks an old version of a
/// file. Returns its origin.
fn as_partial_clone(fx: &Fixture) -> PathBuf {
    let (root, project) = (fx.scratch.path(), fx.project());
    fs::write(project.join("old.txt"), "the old version\n").unwrap();
    git(project, &["add", "old.txt"]);
    git(project, &["commit", "-qm", "old"]);
    fs::write(project.join("old.txt"), "the new version\n").unwrap();
    git(project, &["commit", "-qam", "new"]);
    let from = project.display().to_string();
    git(root, &["clone", "-q", "--bare", &from, "origin.git"]);
    let origin = root.join("origin.git");
    for key in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
        git(&origin, &["config", key, "true"]);
    }
    let url = format!("file://{}", origin.display());
    git(
        root,
        &["clone", "-q", "--filter=blob:none", &url, "partial-clone"],
    );
    fs::remove_dir_all(project.join(".git")).unwrap();
    fs::rename(root.join("partial-clone/.git"), project.join(".git")).unwrap();
    git(project, &["reset", "-q", "--hard"]);
    origin
}

#[test]
fn a_task_of_a_partial_clone_is_pushed_after_its_objects_are_fetched() {
    let fx = fixture();
    let origin = as_partial_clone(&fx);
    let old = git_text(&origin, &["rev-parse", "main~1:old.txt"]);
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let dest = format!("refs/heads/gsd-auto/{ALIAS}/{id}");
    let refs = git_text(&origin, &["for-each-ref"]);

    let out = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = texts(&out);
    assert!(said.contains("objects may be missing"), "{said}");
    let command = "git fetch --refetch --no-filter origin";
    assert!(said.contains(&format!("`{command}`")), "{said}");
    assert_eq!(git_text(&origin, &["for-each-ref"]), refs);

    let words: Vec<&str> = command.split(' ').skip(1).collect();
    git(fx.project(), &words);
    let clone = run_dir(&fx, &id).join("work");
    let lacks_it = !plain_git(&clone, &["cat-file", "-e", &old])
        .status
        .success();
    assert!(lacks_it, "the clone was made before");
    let out = run(&fx, &["land", "push", ALIAS, &id]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let pushed = git_text(&origin, &["rev-parse", &dest]);
    assert_eq!(record["head"], pushed.as_str());
}

// ---------------------------------------------------------------- git beside a driver run

/// The sandbox program of this machine, when it can start here. In the fixture's `PATH` a
/// stand-in is in front of it.
fn real_bwrap() -> Option<&'static str> {
    // As the launcher asks whether it works.
    let probe = "--unshare-pid --unshare-net --unshare-ipc --unshare-uts --ro-bind / / --dev /dev \
                 -- true";
    ["/usr/bin/bwrap", "/bin/bwrap"].into_iter().find(|bwrap| {
        let out = Command::new(bwrap).args(probe.split(' ')).output();
        out.is_ok_and(|out| out.status.success())
    })
}

/// Behind the arguments of one call in the list of [`git_runs_in_a_real_sandbox`].
const CALL_ENDS: &str = "=call-ends=\n";

/// Have the real sandbox run every git that the program starts in one, and write down its
/// arguments ([`confined`]). `false` on a machine where it cannot start.
fn git_runs_in_a_real_sandbox(fx: &Fixture) -> bool {
    let Some(bwrap) = real_bwrap() else {
        eprintln!("skipped: no bwrap that can start here");
        return false;
    };
    let stand_in = fs::read_to_string(fx.shims().join("bwrap")).unwrap();
    let git_goes_on = format!(
        "#!/bin/sh\nis_next= program=\nfor a in \"$@\"; do\n  \
         [ -n \"$is_next\" ] && program=$a && break\n  [ \"$a\" = -- ] && is_next=1\ndone\n\
         if [ \"$program\" = git ]; then\n  \
         printf '%s\\n' \"$@\" {} >> \"$FAKE_CLAUDE_DIR/confined\"\n  \
         exec {bwrap} \"$@\"\nfi\n",
        CALL_ENDS.trim_end()
    );
    let body = stand_in.replacen("#!/bin/sh\n", &git_goes_on, 1);
    assert_ne!(body, stand_in);
    write_executable(&fx.shims(), "bwrap", &body);
    true
}

/// The arguments of the sandbox for each git that ran in it, and those of git.
fn confined(fx: &Fixture) -> Vec<(Vec<String>, Vec<String>)> {
    let split = |call: &str| {
        let words: Vec<String> = call.lines().map(str::to_owned).collect();
        let at = words.iter().position(|word| word == "--").unwrap();
        (words[..at].to_vec(), words[at + 2..].to_vec())
    };
    let calls = fx.recorded("confined");
    let calls = calls.split_terminator(CALL_ENDS);
    calls.map(|call| split(call.trim_start())).collect()
}

/// Run the shell lines `then` in place of the git that the program starts in the project with
/// arguments that match the shell pattern `when`. They have its arguments, and `$project`. In
/// the sandbox they can write only where git can.
fn at_the_start_of_git(fx: &Fixture, when: &str, then: &str) {
    let project = fx.project().display();
    let body = format!(
        "#!/bin/sh\nproject={project}\ncase \"$* \" in *\"$project \"*{when}*)\n{then}\n;; esac\n\
         exec /usr/bin/git \"$@\"\n"
    );
    write_executable(&fx.shims(), "git", &body);
}

fn no_shim_for_git(fx: &Fixture) {
    fs::remove_file(fx.shims().join("git")).unwrap();
}

/// Every file below `dir` with its content, by its path below it.
fn content_below(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let below = |(path, bytes): (PathBuf, Vec<u8>)| {
        let path = path.strip_prefix(dir).unwrap().to_owned();
        (path, bytes)
    };
    content(dir).into_iter().map(below).collect()
}

/// Put the driver run `id` into the project's record as one that was launched and not compared
/// yet. What leads out of the git data from now on is not the owner's.
fn list_a_driver_run(fx: &Fixture, id: &str) {
    let state_dir = fx.state_dir();
    let record = state_dir.parent().unwrap().join("planted-known.json");
    let mut known: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(known["runs"], serde_json::json!([]));
    known["runs"] = serde_json::json!([id]);
    fs::write(record, known.to_string()).unwrap();
}

/// A driver run at work, as its launcher leaves the project's record and the run's lock.
fn driver_run_at_work(fx: &Fixture) -> gsd_meta_manager::driver::lock::RunLock {
    list_a_driver_run(fx, "r1");
    hold_a_driver_run(fx, "r1")
}

/// A fixture in which a driver run ended, so that the project has a record.
fn driven_fixture() -> Fixture {
    let fx = fixture_to_drive();
    drive(&fx, "");
    fx
}

#[test]
fn a_runs_branch_is_made_only_in_the_projects_own_git_directory() {
    let goes_again = "/usr/bin/git \"$@\"\nended=$?\nrm \"$link\"\nexit $ended";
    let has_the_name = "git rev-parse HEAD > \"$other/refs/heads/${branch##*/}\"\n";
    for (row, afterwards, before) in [
        ("the link stays", "", ""),
        ("the link is gone again", goes_again, ""),
        ("the name is taken there", "", has_the_name),
    ] {
        let fx = driven_fixture();
        if !git_runs_in_a_real_sandbox(&fx) {
            return;
        }
        let other = other_repository(&fx).join(".git");
        let link = fx.project().join(".git/refs/heads/gsd-oneoff");
        let copy = fx.rec_dir().join("before");
        let _driver = driver_run_at_work(&fx);
        let leads_away = format!(
            "link=$project/.git/refs/heads/gsd-oneoff\nln -s {}/refs/heads \"$link\"\n{afterwards}",
            other.display()
        );
        at_the_start_of_git(&fx, "\"update-ref \"*\": track \"", &leads_away);
        let leaves = format!(
            "other={}\nbranch=$(git symbolic-ref HEAD)\n{before}cp -a \"$other\" {}\n",
            other.display(),
            copy.display()
        );
        let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{leaves}{ENDS}"));
        no_shim_for_git(&fx);

        assert_eq!(content_below(&other), content_below(&copy), "{row}");
        assert!(record["tracked_branch"].is_null(), "{row}: {record}");
        let note = record["tracking_note"].as_str().unwrap_or_default();
        assert!(note.contains("could not make the branch"), "{row}: {note}");
        assert!(note.contains("Read-only file system"), "{row}: {note}");
        assert_eq!(link.is_symlink(), afterwards.is_empty(), "{row}");
        let _ = fs::remove_file(&link);
        let merged = run(&fx, &["land", "merge", ALIAS, &id]);
        assert_eq!(merged.status.code(), Some(0), "{row}: {merged:?}");
        let main = git_text(fx.project(), &["rev-parse", "main"]);
        assert_eq!(record["head"], main.as_str(), "{row}");
        assert_eq!(content_below(&other), content_below(&copy), "{row}");
        // What starts the owner's filters and hooks may write where they do.
        for (_, git) in confined(&fx) {
            let words = ["status", "merge"];
            assert!(!git.iter().any(|arg| words.contains(&&**arg)), "{git:?}");
        }
    }
}

#[test]
fn a_run_is_tracked_while_a_driver_run_is_at_work() {
    for row in ["plain", "a linked worktree", "a separate git directory"] {
        let fx = fixture_to_drive();
        match row {
            "a linked worktree" => {
                as_linked_worktree(&fx);
                // git does not know the files of the driver run.
                let runs = Path::new(DRIVER_RUNS_REL);
                let folder = fx.project().join(runs.parent().unwrap());
                fs::create_dir_all(&folder).unwrap();
                let moved = fx.scratch.path().join("main").join(runs);
                fs::rename(moved, fx.project().join(runs)).unwrap();
            }
            "a separate git directory" => with_a_separate_git_dir(&fx),
            _ => {}
        }
        // A sandboxed one is refused where the git directory is not in the project.
        let options: &[&str] = if row == "plain" {
            &[]
        } else {
            &["--unsandboxed"]
        };
        drive_with(&fx, options, "");
        if !git_runs_in_a_real_sandbox(&fx) {
            return;
        }
        let other = other_repository(&fx).join(".git");
        let before = content(&other);
        let _driver = driver_run_at_work(&fx);
        let scenario = format!("unset GIT_DIR\n{COMMITS_AND_REPORTS}{ENDS}");
        fx.write_scenario(&scenario);
        let mut command = task(&fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
        if row == "plain" {
            command.env("GIT_DIR", &other);
        }
        let out = command.output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{row}: {out:?}");
        assert_silent_about_git_data(&out);
        let record = status(&fx)["record"].clone();
        let id = record["run_id"].as_str().unwrap();
        assert!(record["tracking_note"].is_null(), "{row}: {record}");
        let head = branch_head(fx.project(), id);
        assert!(head.is_some(), "{row}: {record}");
        assert_eq!(record["head"].as_str(), head.as_deref(), "{row}");
        assert_eq!(content(&other), before, "{row}");

        let calls = confined(&fx);
        let common = common_dir(&fx).display().to_string();
        for (sandbox, git) in &calls {
            let bound: Vec<&[String]> = sandbox
                .windows(3)
                .filter(|words| words[0] == "--bind")
                .map(|words| &words[1..])
                .collect();
            assert_eq!(bound, [[common.clone(), common.clone()]], "{row}: {git:?}");
        }
        for word in ["fetch", "update-ref"] {
            let has_it = |(_, git): &(_, Vec<String>)| git.iter().any(|arg| arg == word);
            assert!(calls.iter().any(has_it), "{row}: {word}: {calls:?}");
        }
    }
}

#[test]
fn git_does_not_write_when_an_entry_changes_while_the_config_is_read() {
    let fx = driven_fixture();
    // It is over, and nobody compared what it left.
    list_a_driver_run(&fx, "r1");
    let other = other_repository(&fx).join(".git");
    let before = content(&other);
    let leads_away = format!(
        "seen=$FAKE_CLAUDE_DIR/fetched\ncase \"$*\" in\n*\" fetch \"*) touch \"$seen\" ;;\n\
         *\" config --list \"*) if [ -e \"$seen\" ]; then\n\
         rm \"$seen\"\nln -s {}/refs/heads \"$project/.git/refs/heads/gsd-oneoff\"\nfi ;;\nesac",
        other.display()
    );
    at_the_start_of_git(&fx, "", &leads_away);
    fx.write_scenario(&format!("{COMMITS_AND_REPORTS}{ENDS}"));
    let out = run(&fx, &["run", ALIAS, "--text", "make it", "--foreground"]);
    no_shim_for_git(&fx);
    assert_eq!(out.status.code(), Some(0), "{out:?}");

    assert_eq!(content(&other), before);
    let record = status(&fx)["record"].clone();
    assert!(record["tracked_branch"].is_null(), "{record}");
    let note = record["tracking_note"].as_str().unwrap_or_default();
    assert_names_the_lead(note, "project", ".git/refs/heads/gsd-oneoff");
}

#[test]
fn a_landing_moves_a_branch_only_in_the_projects_own_git_directory() {
    let fx = driven_fixture();
    if !git_runs_in_a_real_sandbox(&fx) {
        return;
    }
    let (project, scratch) = (fx.project(), fx.scratch.path());
    git(project, &["branch", "release/next"]);
    let from = project.display().to_string();
    git(scratch, &["clone", "-q", &from, "second"]);
    let second = scratch.join("second");
    git(&second, &["branch", "release/next", "main"]);
    let second = second.join(".git");
    let before = content(&second);
    let _driver = driver_run_at_work(&fx);
    let (id, record) = finished_run(&fx, &format!("{COMMITS_AND_REPORTS}{ENDS}"));

    let leads_away = format!(
        "mv \"$project/.git/refs/heads/release\" \"$project/.git/release\"\n\
         ln -s {}/refs/heads/release \"$project/.git/refs/heads/release\"",
        second.display()
    );
    let when = "\"update-ref \"*\"refs/heads/release/next \"";
    at_the_start_of_git(&fx, when, &leads_away);
    let land = ["land", "merge", ALIAS, &id, "--into", "release/next"];
    let out = run(&fx, &land);
    no_shim_for_git(&fx);
    let link = project.join(".git/refs/heads/release");
    assert!(link.is_symlink(), "{out:?}");
    assert_eq!(content(&second), before);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = texts(&out);
    for part in ["Read-only file system", "nothing changed"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(!said.contains("moved"), "{said}");

    fs::remove_file(&link).unwrap();
    fs::rename(project.join(".git/release"), &link).unwrap();
    let out = run(&fx, &land);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let next = git_text(project, &["rev-parse", "release/next"]);
    assert_eq!(record["head"], next.as_str());
    assert_eq!(content(&second), before);
}
