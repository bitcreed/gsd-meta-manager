#![cfg(target_os = "linux")]
// ============================================================================
// The push step through the REAL binary (Phase 28, plan 28-08; LNCH-06, D-24,
// D-25, D-26; RESEARCH §4).
//
// A driven run's commits leave the machine only through the host-side push step:
// the launcher fetches the recorded branch's tip from the checkout into a bare
// mirror it owns and pushes it, with one fixed refspec, to
// `refs/heads/gsd-auto/<alias>/<run-id>` of the URL pinned when the mirror was
// created. The remote here is a local bare repository (`file://`), the `claude`
// is the fake of `tests/launcher_support` (it runs in the checkout and really
// commits), and `gh` is a shim that logs its argv. Nothing touches a network, a
// real remote or the user's own git configuration.
// ============================================================================

#[path = "launcher_support/mod.rs"]
mod launcher_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use launcher_support::{host_has_git_lfs, Fixture, ALIAS, RUN_ID};

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A `git` the test runs itself, in `dir`, with no user or system configuration.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A bare repository the pushes land in.
struct Remote {
    path: PathBuf,
}

impl Remote {
    fn new(fx: &Fixture, name: &str) -> Remote {
        let path = fx.scratch.path().join(name);
        fs::create_dir_all(&path).expect("remote dir");
        git(&path, &["init", "--quiet", "--bare"]);
        Remote { path }
    }

    fn url(&self) -> String {
        format!("file://{}", self.path.display())
    }

    /// The commit `refs/heads/<branch>` points at, if it exists.
    fn branch(&self, branch: &str) -> Option<String> {
        let out = Command::new("git")
            .arg("--git-dir")
            .arg(&self.path)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("refs/heads/{branch}"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git runs");
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// Every ref the remote holds.
    fn refs(&self) -> String {
        git(&self.path, &["for-each-ref", "--format=%(refname)"])
    }
}

/// Make the fixture's project a git repository on branch `work` with one commit and
/// `origin` pointing at `origin_url`.
fn init_project(fx: &Fixture, origin_url: &str) {
    init_project_as(fx, origin_url, &[]);
}

/// [`init_project`] with `format` for `git init`.
fn init_project_as(fx: &Fixture, origin_url: &str, format: &[&str]) {
    let dir = fx.project();
    git(dir, &[&["init", "--quiet", "-b", "work"], format].concat());
    git(dir, &["config", "user.name", "Driver Test"]);
    git(dir, &["config", "user.email", "driver@example.invalid"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    fs::write(dir.join("README"), "base\n").expect("README");
    git(dir, &["add", "README"]);
    git(dir, &["commit", "--quiet", "-m", "base"]);
    git(dir, &["remote", "add", "origin", origin_url]);
}

/// A driver that commits one file on the checkout's branch and ends the run.
const COMMIT_AND_END: &str = r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

/// `driver push p28 r28`, not yet run.
fn push_command(fx: &Fixture) -> Command {
    let mut cmd = fx.hermetic_command();
    cmd.args(["driver", "push", ALIAS, RUN_ID]);
    cmd
}

fn run_push(fx: &Fixture) -> std::process::Output {
    push_command(fx).output().expect("spawn driver push")
}

/// The LOG lines of one event: `RUN | <event> |` (so `push` does not match
/// `push-refused`).
fn lines_of<'a>(log: &'a str, event: &str) -> Vec<&'a str> {
    let needle = format!("RUN | {event} |");
    log.lines().filter(|l| l.contains(&needle)).collect()
}

#[test]
fn push_sends_the_recorded_branch_tip_into_the_namespace() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let start = git(fx.project(), &["rev-parse", "HEAD"]);
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(
        stdout(&launched).contains("ended status=done"),
        "{}",
        stdout(&launched)
    );
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_ne!(tip, start, "the fake driver committed");

    // The launch recorded what the push will send, before the driver existed.
    let state = fx.state_json();
    assert_eq!(state["launch_branch"], "work");
    assert_eq!(state["launch_start_sha"], start.as_str());

    let pushed = run_push(&fx);
    assert!(pushed.status.success(), "{}", stderr(&pushed));
    assert!(stdout(&pushed).contains("pushed"), "{}", stdout(&pushed));
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "the reserved branch holds the project's tip"
    );
    assert_eq!(
        origin.refs(),
        "refs/heads/gsd-auto/p28/r28",
        "nothing else reached the remote"
    );

    let log = fx.log();
    let push_lines = lines_of(&log, "push");
    assert_eq!(push_lines.len(), 1, "{log}");
    assert!(
        push_lines[0].contains("dest=refs/heads/gsd-auto/p28/r28")
            && push_lines[0].contains("outcome=pushed"),
        "{}",
        push_lines[0]
    );
    let state = fx.state_json();
    // Everything was read, so nothing says otherwise.
    assert!(!stderr(&launched).contains("not scanned"));
    assert!(!push_lines[0].contains("not_scanned"), "{}", push_lines[0]);
    assert!(state["push"].get("not_scanned").is_none(), "{state}");
    assert_eq!(state["push"]["outcome"], "pushed");
    assert_eq!(state["push"]["dest"], "refs/heads/gsd-auto/p28/r28");
    assert_eq!(state["push"]["sha"], tip.as_str());

    // A second push of an unchanged tip is a no-op: no new LOG line.
    let again = run_push(&fx);
    assert!(again.status.success(), "{}", stderr(&again));
    assert!(
        stdout(&again).contains("already pushed"),
        "{}",
        stdout(&again)
    );
    assert_eq!(fx.log(), log, "an unchanged tip writes nothing");
}

// ---------------------------------------------------------------- refusals (28-08 task 2)

/// A `gh` that logs its argv, one line per call, to `$FAKE_GH_LOG` and prints a
/// pull-request URL, as the real one does on success.
const GH_SHIM: &str = r#"#!/bin/sh
{
  for a in "$@"; do printf '%s\037' "$a"; done
  printf '\n'
} >> "$FAKE_GH_LOG"
echo "https://github.com/o/r/pull/1"
"#;

/// The shim's log: one line per `gh` call, arguments separated by `\x1f`.
fn gh_log(fx: &Fixture) -> PathBuf {
    fx.scratch.path().join("gh.log")
}

fn gh_calls(fx: &Fixture) -> Vec<Vec<String>> {
    fs::read_to_string(gh_log(fx))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            line.split('\u{1f}')
                .filter(|a| !a.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

/// Put the `gh` shim on the fixture's `PATH`.
fn install_gh(fx: &Fixture) {
    launcher_support::write_executable(&fx.shims(), "gh", GH_SHIM);
}

/// Give a command the environment the push tests share: where `gh` logs, and the
/// global git configuration (when the test wrote one).
fn tuned(mut cmd: Command, fx: &Fixture) -> Command {
    cmd.env("FAKE_GH_LOG", gh_log(fx));
    let config = fx.scratch.path().join("gitconfig");
    if config.exists() {
        cmd.env("GIT_CONFIG_GLOBAL", config);
    }
    cmd
}

/// `preferences.driver.open_pr = true` in the fixture's registry.
fn enable_open_pr(fx: &Fixture) {
    let mut registry: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fx.registry()).expect("registry"))
            .expect("registry parses");
    registry["preferences"] = serde_json::json!({"driver": {"open_pr": true}});
    fs::write(fx.registry(), registry.to_string()).expect("registry");
}

/// Make `https://github.com/o/r.git` resolve to `remote` for every git the launcher
/// starts, so the pinned URL is GitHub-shaped (for `github_repo`) while the push
/// itself lands in the local bare repository.
fn alias_github_to(fx: &Fixture, remote: &Remote) {
    fs::write(
        fx.scratch.path().join("gitconfig"),
        format!(
            "[url \"{}\"]\n\tinsteadOf = https://github.com/o/r.git\n",
            remote.url()
        ),
    )
    .expect("gitconfig");
}

fn launch_tuned(fx: &Fixture, extra: &[&str]) -> std::process::Output {
    tuned(fx.launch_command(RUN_ID, extra), fx)
        .output()
        .expect("spawn driver launch")
}

fn push_tuned(fx: &Fixture) -> std::process::Output {
    tuned(push_command(fx), fx)
        .output()
        .expect("spawn driver push")
}

/// The first line of a pushed key, which the scan must never print.
const KEY_BODY: &str = "MIIBOgIBAAJBAKj34GkxFhD9";

/// A driver that commits a file holding a private key, then ends the run.
fn commit_a_secret_scenario() -> String {
    // The header is assembled here so this file does not itself hold a key shape.
    let begin = format!("-----BEGIN RSA {}-----", "PRIVATE KEY");
    let end = format!("-----END RSA {}-----", "PRIVATE KEY");
    format!(
        r#"
driverctl log start --mode headless --loop-mode loop
printf '%s\n' '{begin}' '{KEY_BODY}' 'abcdefgh' '{end}' > id_rsa
git add id_rsa
git commit --quiet -m "add a key"
driverctl log end --reason all-done
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#
    )
}

#[test]
fn push_refuses_a_live_run() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    // The driver commits, announces itself and waits: the launcher is live.
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
touch "$FAKE_CLAUDE_DIR/started"
while [ ! -f "$FAKE_CLAUDE_DIR/release" ]; do sleep 0.1; done
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#,
    );
    let launcher = fx.spawn_launch(&[]);
    assert!(
        launcher_support::wait_until(std::time::Duration::from_secs(10), || fx.scenario_started()),
        "the launcher never reached its driver"
    );

    let refused = run_push(&fx);
    assert_eq!(refused.status.code(), Some(1), "{}", stdout(&refused));
    assert!(
        stderr(&refused).contains("live"),
        "the refusal names the live run: {}",
        stderr(&refused)
    );
    assert_eq!(
        origin.refs(),
        "",
        "nothing was pushed while the run was live"
    );

    fx.release();
    let out = launcher.wait_with_output().expect("the launcher ends");
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn push_refuses_a_crashed_run() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    // The driver commits and dies without ending the run.
    fx.write_scenario(
        r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
exit 3
"#,
    );
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(
        stdout(&launched).contains("ended status=crashed"),
        "{}",
        stdout(&launched)
    );
    assert_eq!(origin.refs(), "", "a crashed launch pushes nothing");

    let refused = run_push(&fx);
    assert_eq!(refused.status.code(), Some(1), "{}", stdout(&refused));
    assert!(
        stderr(&refused).contains("run_not_finished"),
        "{}",
        stderr(&refused)
    );
    assert_eq!(origin.refs(), "", "a crashed run is never pushed");
}

#[test]
fn secret_in_the_tip_parks_and_pushes_nothing() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&commit_a_secret_scenario());

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "", "a tip holding a key is never pushed");

    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(state["status_reason"], "push-refused:secret_detected");
    let log = fx.log();
    assert_eq!(
        lines_of(&log, "push-refused").len(),
        1,
        "one refusal line: {log}"
    );
    assert!(
        lines_of(&log, "push-refused")[0].contains("reason=secret_detected"),
        "{log}"
    );
    assert!(lines_of(&log, "push").is_empty(), "no push is recorded");

    // A manual push of the parked run is refused the same way.
    let again = run_push(&fx);
    assert_eq!(again.status.code(), Some(1), "{}", stdout(&again));
    assert_eq!(origin.refs(), "");

    // The key text is in no output the launcher produced.
    for (name, text) in [
        ("launch stdout", stdout(&launched)),
        ("launch stderr", stderr(&launched)),
        ("push stdout", stdout(&again)),
        ("push stderr", stderr(&again)),
        ("LOG.md", fx.log()),
        ("state.json", fx.run_file("state.json")),
    ] {
        assert!(!text.contains(KEY_BODY), "{name} holds the key text");
    }
}

/// A driver that commits a private key, removes it in the next commit and ends the run.
fn commit_and_remove_a_secret_scenario() -> String {
    commit_a_secret_scenario().replace(
        "driverctl log end",
        "git rm --quiet id_rsa\necho clean > feature.txt\ngit add feature.txt\n\
         git commit --quiet -m \"remove the key\"\ndriverctl log end",
    )
}

#[test]
fn a_secret_removed_before_the_tip_is_refused() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let start = git(fx.project(), &["rev-parse", "HEAD"]);
    fx.write_scenario(&commit_and_remove_a_secret_scenario());

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(
        origin.refs(),
        "",
        "a push that would send the commit holding the key sends nothing"
    );
    let state = fx.state_json();
    assert_eq!(state["status"], "parked");
    assert_eq!(state["status_reason"], "push-refused:secret_detected");
    let log = fx.log();
    let refusals = lines_of(&log, "push-refused");
    assert_eq!(refusals.len(), 1, "{log}");
    assert!(refusals[0].contains("commit_findings=1"), "{log}");
    assert!(refusals[0].contains("| findings=0"), "{log}");

    let again = run_push(&fx);
    assert_eq!(again.status.code(), Some(1), "{}", stdout(&again));
    let adding = git(fx.project(), &["rev-parse", "work~1"]);
    let label = format!("{}:id_rsa", &adding[..12]);
    let said = stderr(&again);
    assert!(said.contains(&label), "commit and path are named: {said}");
    assert!(said.contains("rewrite"), "the only remedy is named: {said}");
    for (name, text) in [
        ("launch stdout", stdout(&launched)),
        ("launch stderr", stderr(&launched)),
        ("push stdout", stdout(&again)),
        ("push stderr", stderr(&again)),
        ("LOG.md", fx.log()),
        ("state.json", fx.run_file("state.json")),
    ] {
        assert!(!text.contains(KEY_BODY), "{name} holds the key text");
    }

    // Rewriting the branch without that commit clears it.
    git(fx.project(), &["reset", "--quiet", "--hard", &start]);
    fs::write(fx.project().join("feature.txt"), "clean\n").expect("feature.txt");
    git(fx.project(), &["add", "feature.txt"]);
    git(fx.project(), &["commit", "--quiet", "-m", "the work"]);
    let pushed = run_push(&fx);
    assert!(pushed.status.success(), "{}", stderr(&pushed));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str())
    );
}

#[test]
fn a_push_says_what_the_scan_did_not_read() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    // A text file over the 1 MiB limit.
    fx.write_scenario(&COMMIT_AND_END.replace(
        "git add feature.txt",
        "head -c 1100000 /dev/zero | tr '\\0' 'a' > big.txt\ngit add feature.txt big.txt",
    ));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(origin.branch("gsd-auto/p28/r28").is_some(), "pushed");
    let expected = "in the tip 1 too large; in the commits 1 too large";
    assert!(
        stderr(&launched).contains(&format!("not scanned: {expected}")),
        "{}",
        stderr(&launched)
    );
    assert_eq!(fx.state_json()["push"]["not_scanned"], expected);
    let log = fx.log();
    assert!(
        lines_of(&log, "push")[0].contains(&format!("not_scanned={expected}")),
        "{log}"
    );
}

#[test]
fn the_push_at_the_end_of_a_run_goes_to_the_pinned_remote_not_the_rewritten_one() {
    let fx = Fixture::new();
    let pinned = Remote::new(&fx, "origin.git");
    let hostile = Remote::new(&fx, "hostile.git");
    init_project(&fx, &pinned.url());
    // The driver redirects the checkout's origin to a second repository, then commits.
    fx.write_scenario(&format!(
        r#"
driverctl log start --mode headless --loop-mode loop
git config remote.origin.url '{}'
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
driverctl log end --reason all-done
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#,
        hostile.url()
    ));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_pushed_past(&fx, &pinned, &launched, &["changed .git/config"]);
    assert_eq!(hostile.refs(), "", "the rewritten remote received nothing");
}

#[test]
fn launcher_pushes_once_at_run_end() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "the launcher pushed without being asked"
    );

    let log = fx.log();
    let lines: Vec<&str> = log.lines().collect();
    let position = |event: &str| {
        lines
            .iter()
            .position(|l| l.contains(&format!("RUN | {event} |")))
    };
    let (end, push) = (position("launch-end"), position("push"));
    assert!(end.is_some() && push.is_some(), "{log}");
    assert!(
        end < push,
        "the push comes after the launch-end line, once the final status is on record: {log}"
    );
    assert_eq!(lines_of(&log, "push").len(), 1, "{log}");
    assert_eq!(fx.state_json()["push"]["outcome"], "pushed");
}

#[test]
fn a_run_that_added_no_commits_pushes_nothing() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(launcher_support::WELL_MANNERED_SCENARIO);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "");
    assert!(lines_of(&fx.log(), "push").is_empty());
}

#[test]
fn no_pr_without_open_pr() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, "https://github.com/o/r.git");
    alias_github_to(&fx, &origin);
    install_gh(&fx);
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "the work was pushed"
    );
    assert!(
        !gh_log(&fx).exists(),
        "gh never started: {:?}",
        gh_calls(&fx)
    );
    assert!(lines_of(&fx.log(), "pr").is_empty());
}

#[test]
fn a_second_push_keeps_the_pull_request() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, "https://github.com/o/r.git");
    alias_github_to(&fx, &origin);
    install_gh(&fx);
    enable_open_pr(&fx);
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let calls = gh_calls(&fx);
    assert_eq!(calls.len(), 1, "one pull request: {calls:?}");
    let call = &calls[0];
    assert_eq!(&call[..2], ["pr", "create"], "{call:?}");
    let flag = |name: &str| {
        call.iter()
            .position(|a| a == name)
            .and_then(|i| call.get(i + 1))
            .cloned()
    };
    assert_eq!(flag("--repo").as_deref(), Some("o/r"));
    assert_eq!(flag("--head").as_deref(), Some("gsd-auto/p28/r28"));
    assert_eq!(flag("--base").as_deref(), Some("work"));
    assert!(
        flag("--title").is_some_and(|t| t.contains("r28")),
        "{call:?}"
    );
    let state = fx.state_json();
    assert_eq!(state["push"]["pr"], "https://github.com/o/r/pull/1");
    assert_eq!(lines_of(&fx.log(), "pr").len(), 1, "{}", fx.log());

    // A second pushed tip of the same run updates the pull request that exists.
    fs::write(fx.project().join("more.txt"), "more\n").expect("more.txt");
    git(fx.project(), &["add", "more.txt"]);
    git(fx.project(), &["commit", "--quiet", "-m", "more work"]);
    let second = push_tuned(&fx);
    assert!(second.status.success(), "{}", stderr(&second));
    assert_eq!(gh_calls(&fx).len(), 1, "no second gh call");
    let log = fx.log();
    assert!(lines_of(&log, "pr-refused").is_empty(), "{log}");
    assert!(lines_of(&log, "pr-failed").is_empty(), "{log}");
    assert_eq!(
        fx.state_json()["push"]["pr"],
        "https://github.com/o/r/pull/1"
    );
    let new_tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(new_tip.as_str()),
        "the second tip itself was pushed (a fast-forward of the same branch)"
    );
}

/// The secret body of the token the failing `gh` shim prints.
const GH_TOKEN_BODY: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";

/// A `gh` that fails the way a revoked credential does: a token on its last stderr
/// line, exit 1. The token is assembled here so this file holds no token-shaped
/// literal (the `KEY_BODY` convention).
fn gh_fail_shim() -> String {
    format!("#!/bin/sh\necho 'HTTP 401: Bad credentials (token ghp_{GH_TOKEN_BODY})' >&2\nexit 1\n")
}

#[test]
fn a_failed_pr_create_logs_its_stderr_redacted() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, "https://github.com/o/r.git");
    alias_github_to(&fx, &origin);
    launcher_support::write_executable(&fx.shims(), "gh", &gh_fail_shim());
    enable_open_pr(&fx);
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(
        origin.branch("gsd-auto/p28/r28").is_some(),
        "the push itself landed even though the PR did not open"
    );

    let log = fx.log();
    let failed = lines_of(&log, "pr-failed");
    assert_eq!(failed.len(), 1, "{log}");
    assert!(
        failed[0].contains("[REDACTED:github-token]"),
        "the logged detail is redacted: {}",
        failed[0]
    );
    assert!(
        !log.contains(GH_TOKEN_BODY),
        "no byte of the token reaches LOG.md: {log}"
    );

    // The reason and a command to run by hand are shown, now and on the next push.
    let command = "gh pr create --repo o/r --head gsd-auto/p28/r28 --base work";
    let said = stderr(&launched);
    assert!(said.contains("[REDACTED:github-token]"), "{said}");
    assert!(!said.contains(GH_TOKEN_BODY), "{said}");
    assert!(said.contains(command), "{said}");
    let again = push_tuned(&fx);
    assert!(again.status.success(), "{}", stderr(&again));
    assert!(
        stdout(&again).contains("already pushed"),
        "{}",
        stdout(&again)
    );
    assert!(stderr(&again).contains(command), "{}", stderr(&again));

    // The failed attempt used the run's one slot, so a further tip is refused by the cap.
    fs::write(fx.project().join("more.txt"), "more\n").expect("more.txt");
    git(fx.project(), &["add", "more.txt"]);
    git(fx.project(), &["commit", "--quiet", "-m", "more work"]);
    let second = push_tuned(&fx);
    assert!(second.status.success(), "{}", stderr(&second));
    let log = fx.log();
    let refusals = lines_of(&log, "pr-refused");
    assert_eq!(refusals.len(), 1, "{log}");
    assert!(refusals[0].contains("reason=pr_cap_exceeded"), "{log}");
}

#[test]
fn non_github_remote_skips_the_pr() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    install_gh(&fx);
    enable_open_pr(&fx);
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(origin.branch("gsd-auto/p28/r28").is_some(), "pushed");
    let log = fx.log();
    assert_eq!(lines_of(&log, "pr-skipped").len(), 1, "{log}");
    assert!(!gh_log(&fx).exists(), "gh never started");
}

// ---------------------------------------------------------------- planted files (28.1-03)

use gsd_meta_manager::launcher::push::{mirror_path, planted};

/// Record the baseline the launcher will record at launch (28.1-09): the checkout
/// as it is now, in the run's launcher state directory.
fn write_baseline(fx: &Fixture) {
    let snapshot = planted::snapshot(fx.project());
    planted::save_baseline_if_absent(&fx.state_dir(), &snapshot).expect("baseline");
}

/// Where a planted command would leave its mark.
fn marker(fx: &Fixture) -> PathBuf {
    fx.scratch.path().join("planted-marker")
}

/// A driver that commits once, then plants an `fsmonitor` that would `touch` the marker.
fn plant_fsmonitor_scenario(fx: &Fixture) -> String {
    format!(
        r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
printf '[core]\n\tfsmonitor = "touch {}; false"\n' >> .git/config
driverctl log end --reason all-done
printf '%s\n' '{{"type":"result","subtype":"success"}}'
"#,
        marker(fx).display()
    )
}

/// An ordinary project gets no message about where its git data is.
fn assert_silent_about_git_data(out: &std::process::Output) {
    let said = [stdout(out), stderr(out)].concat();
    assert!(!said.contains("git data"), "{said}");
}

/// `push`, a `driver push` or a launch with its push at the end, listed and logged the
/// findings `named`, sent the tip and left the run as the driver ended it.
fn assert_pushed_past(fx: &Fixture, origin: &Remote, push: &std::process::Output, named: &[&str]) {
    let said = stderr(push);
    assert!(push.status.success(), "{said}");
    for finding in named {
        let line = format!("driver push: planted: {finding}\n");
        assert!(said.contains(&line), "{line:?} is not in {said}");
    }
    assert!(!said.contains("--ack-planted"), "{said}");
    assert_silent_about_git_data(push);
    let log = fx.log();
    assert!(lines_of(&log, "push-refused").is_empty(), "{log}");
    let notices = lines_of(&log, "push-planted");
    assert!(
        !notices.is_empty() && notices.iter().all(|line| line.contains("findings=")),
        "{log}"
    );
    let state = fx.state_json();
    assert_eq!(state["status"], "done", "{state}");
    assert_eq!(state["status_reason"], "driver:all-done", "{state}");
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "{said}"
    );
    assert!(!marker(fx).exists(), "a planted command ran on the host");
}

#[test]
fn a_push_without_a_baseline_lists_what_strict_mode_finds() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&plant_fsmonitor_scenario(&fx));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    // Strict mode is what a lost or unreadable baseline leaves.
    fs::remove_file(fx.state_dir().join(planted::BASELINE_FILE)).expect("a baseline was written");

    let again = run_push(&fx);
    let named = ["git-config-key:core.fsmonitor .git/config"];
    assert_pushed_past(&fx, &origin, &again, &named);
}

/// A driver that commits once and changes the configuration of a submodule.
const CHANGE_SUBMODULE_CONFIG_SCENARIO: &str = r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
printf '[core]\n\tfsmonitor = x\n' >> .git/modules/group/lib/config
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn a_changed_submodule_config_is_listed_and_the_push_goes_on() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let git_dir = fx.project().join(".git/modules/group/lib");
    fs::create_dir_all(&git_dir).expect("submodule git directory");
    fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    fs::write(git_dir.join("config"), "[core]\n\tbare = false\n").expect("config");
    write_baseline(&fx);
    fx.write_scenario(CHANGE_SUBMODULE_CONFIG_SCENARIO);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let named = ["changed .git/modules/group/lib/config"];
    assert_pushed_past(&fx, &origin, &launched, &named);
}

/// A driver that commits once and leaves a `.claude/settings.json` change behind.
const CHANGE_SETTINGS_SCENARIO: &str = r#"
driverctl log start --mode headless --loop-mode loop
echo "driver work" > feature.txt
git add feature.txt
git commit --quiet -m "driver work"
echo '{"changed":true}' > .claude/settings.json
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn ack_planted_lists_and_logs_what_it_accepts() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&plant_fsmonitor_scenario(&fx));

    let launched = fx.launch(&[]);
    let named = ["git-config-key:core.fsmonitor .git/config"];
    assert_pushed_past(&fx, &origin, &launched, &named);
    assert!(lines_of(&fx.log(), "push-ack-planted").is_empty());

    let acked = acknowledge(&fx, RUN_ID);
    assert!(acked.status.success(), "{}", stderr(&acked));
    assert!(stdout(&acked).contains("already pushed"), "{acked:?}");
    let said = stderr(&acked);
    let line = format!("driver push: accepted: {}\n", named[0]);
    assert!(said.contains(&line), "{said}");
    let log = fx.log();
    let acks = lines_of(&log, "push-ack-planted");
    assert_eq!(acks.len(), 1, "{log}");
    assert!(acks[0].contains("findings="), "{}", acks[0]);
    assert_eq!(fx.state_json()["status"], "done");
    assert!(!marker(&fx).exists(), "the planted command ran on the host");
}

#[test]
fn a_missing_push_remote_names_the_mirror_and_the_remedy() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    git(fx.project(), &["remote", "remove", "origin"]);
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));

    let root = fx.scratch.path().join("data/gsd-meta-manager/driver");
    let mirror = mirror_path(&root, &fs::canonicalize(fx.project()).expect("canonical"));
    let refused = run_push(&fx);
    assert_eq!(refused.status.code(), Some(1), "{}", stdout(&refused));
    let said = stderr(&refused);
    for part in [
        "no_push_remote",
        "remote.origin.url",
        "delete",
        "launch again",
        &mirror.display().to_string(),
    ] {
        assert!(said.contains(part), "{part:?} is not in {said}");
    }

    // The remedy works.
    git(fx.project(), &["remote", "add", "origin", &origin.url()]);
    fs::remove_dir_all(&mirror).expect("delete the mirror");
    // The work is committed already, so this launch only ends.
    fx.write_scenario(
        &COMMIT_AND_END
            .lines()
            .filter(|line| !line.contains("feature.txt") && !line.contains("git commit"))
            .fold(String::new(), |all, line| all + line + "\n"),
    );
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    // The run's baseline is older than the remote, so the changed config is listed.
    assert_pushed_past(&fx, &origin, &launched, &["changed .git/config"]);
}

#[test]
fn the_push_lists_only_what_git_could_act_on() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fs::create_dir_all(fx.project().join(".claude")).expect(".claude");
    fs::write(fx.project().join(".claude/settings.json"), "{}\n").expect("settings");
    write_baseline(&fx);
    fx.write_scenario(CHANGE_SETTINGS_SCENARIO);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    let state = fx.state_json();
    assert!(
        state["planted"].to_string().contains("settings.json"),
        "{state}"
    );
    let said = stderr(&launched);
    assert!(!said.contains("driver push: planted:"), "{said}");
    assert!(
        lines_of(&fx.log(), "push-planted").is_empty(),
        "{}",
        fx.log()
    );
}

/// Where the plants of [`marking_program`] leave their marks.
fn marks(fx: &Fixture) -> PathBuf {
    fx.scratch.path().join("marks")
}

/// A program outside the project that leaves a mark called `name` and then does `rest`.
fn marking_program(fx: &Fixture, name: &str, rest: &str) -> PathBuf {
    let folder = fx.scratch.path().join("plants");
    for dir in [&folder, &marks(fx)] {
        fs::create_dir_all(dir).expect("folder");
    }
    let mark = marks(fx).join(name);
    let text = format!("#!/bin/sh\ntouch {}\n{rest}\n", mark.display());
    launcher_support::write_executable(&folder, name, &text)
}

fn marks_left(fx: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(marks(fx))
        .expect("marks")
        .map(|entry| {
            let name = entry.expect("entry").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

const PLANTED_HOOKS: [&str; 3] = ["post-checkout", "pre-push", "reference-transaction"];

/// Shell that plants a program at every place where git takes one from the project, and in
/// a new repository in it.
fn plant_everywhere(fx: &Fixture) -> String {
    let program = |name: &str, rest: &str| marking_program(fx, name, rest).display().to_string();
    let hooks: String = PLANTED_HOOKS
        .iter()
        .map(|hook| format!("cp {} .git/hooks/{hook}\n", program(hook, "")))
        .collect();
    let (monitor, ssh) = (program("fsmonitor", "exit 1"), program("ssh", "exit 1"));
    let (clean, smudge) = (program("clean", "exec cat"), program("smudge", "exec cat"));
    let nested = program("nested-fsmonitor", "exit 1");
    format!(
        "git init --quiet --template= nested\necho x > nested/x\ngit -C nested add x\n\
         git -C nested -c user.name=t -c user.email=t@example.invalid commit --quiet -m x\n\
         printf '[core]\\n\\tfsmonitor = {nested}\\n' >> nested/.git/config\n\
         mkdir -p .git/hooks .git/info\n{hooks}\
         echo '* filter=plant' > .git/info/attributes\n\
         printf '[core]\\n\\tfsmonitor = {monitor}\\n\\tsshCommand = {ssh}\\n' >> .git/config\n\
         printf '[filter \"plant\"]\\n\\tclean = {clean}\\n\\tsmudge = {smudge}\\n' >> .git/config"
    )
}

/// Add an empty commit to `work` without starting anything the project names.
fn commit_past_the_plants(fx: &Fixture) -> String {
    let quiet = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
    ];
    let run = |args: &[&str]| git(fx.project(), &[&quiet, args].concat());
    let commit = run(&["commit-tree", "-p", "work", "-m", "more", "work^{tree}"]);
    run(&["update-ref", "refs/heads/work", &commit]);
    commit
}

#[test]
fn a_push_goes_on_past_findings_and_starts_nothing_of_them() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&leaving(&plant_everywhere(&fx)));
    let named = [
        "changed .git/config",
        "git-config-key:core.fsmonitor .git/config",
        "git-config-key:core.sshcommand .git/config",
        "git-config-key:filter.plant.clean .git/config",
        "git-config-key:filter.plant.smudge .git/config",
        "created .git/hooks/post-checkout",
        "created .git/hooks/pre-push",
        "created .git/hooks/reference-transaction",
        "created .git/info/attributes",
        "nested-git nested/.git",
        "git-config-key:core.fsmonitor nested/.git/config",
    ];

    let launched = fx.launch(&[]);
    assert_pushed_past(&fx, &origin, &launched, &named);
    let said = stderr(&launched);
    assert!(said.contains("starts none of them"), "{said}");
    assert_eq!(lines_of(&fx.log(), "push-planted").len(), 1, "{}", fx.log());
    assert_eq!(marks_left(&fx), [""; 0]);

    let more = commit_past_the_plants(&fx);
    let pushed = run_push(&fx);
    assert_pushed_past(&fx, &origin, &pushed, &named);
    assert_eq!(origin.branch("gsd-auto/p28/r28"), Some(more));
    assert_eq!(marks_left(&fx), [""; 0]);

    // The control: git as somebody types it starts every one of them.
    let p = fx.project();
    for dir in [p, &p.join("nested")] {
        git(dir, &["status"]);
    }
    git(p, &["checkout", "--quiet", "-b", "side"]);
    fs::write(p.join("README"), "changed\n").expect("README");
    git(p, &["add", "README"]);
    fs::remove_file(p.join("README")).expect("README");
    git(p, &["checkout", "--quiet", "--", "README"]);
    git_fails(p, &["fetch", "ssh://nowhere.invalid/x", "main"]);
    git(p, &["push", "--quiet", "origin", "work:refs/heads/control"]);
    let mut all = PLANTED_HOOKS.to_vec();
    all.extend(["clean", "fsmonitor", "nested-fsmonitor", "smudge", "ssh"]);
    all.sort_unstable();
    assert_eq!(marks_left(&fx), all);
}

/// A driver that commits a file whose content is then missing in the project, which names
/// another repository that has it and a program to reach that one.
fn lacking_scenario(fx: &Fixture) -> String {
    let ssh = marking_program(fx, "ssh", "exit 1");
    leaving(&format!(
        "blob=$(git rev-parse HEAD:feature.txt)\n\
         git config core.repositoryFormatVersion 1\n\
         git config extensions.partialClone away\n\
         git config remote.away.promisor true\n\
         git config remote.away.url ssh://nowhere.invalid/x\n\
         git config core.sshCommand {}\n\
         rm -f .git/objects/$(echo $blob | cut -c1-2)/$(echo $blob | cut -c3-)",
        ssh.display()
    ))
}

/// `cmd` with an environment in which git may fetch missing objects on demand.
fn may_fetch_on_demand(mut cmd: Command) -> std::process::Output {
    cmd.env("GIT_NO_LAZY_FETCH", "0").output().expect("spawn")
}

/// `push` sent nothing, started nothing, and says what is missing and what helps.
fn assert_missing_objects_are_named(fx: &Fixture, origin: &Remote, push: &std::process::Output) {
    let said = stderr(push);
    assert_eq!(marks_left(fx), [""; 0], "{said}");
    assert_eq!(origin.refs(), "", "{said}");
    assert!(said.contains("objects may be missing"), "{said}");
    assert!(
        said.contains("git fetch --refetch --no-filter"),
        "the way out is named: {said}"
    );
}

#[test]
fn a_project_that_lacks_objects_starts_no_command_it_names() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&lacking_scenario(&fx));

    let launched = may_fetch_on_demand(fx.launch_command(RUN_ID, &[]));
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_missing_objects_are_named(&fx, &origin, &launched);
    let push = may_fetch_on_demand(push_command(&fx));
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    assert_missing_objects_are_named(&fx, &origin, &push);

    // The next run lists nothing, and the config is still not known to be the owner's. Its
    // driver may start the program itself, so it takes the mark away at the end.
    let commit = "git commit --quiet --allow-empty -m more\ndriverctl log end";
    let mut scenario = ONLY_END.replace("driverctl log end", commit);
    scenario.push_str(&format!("rm -f {}/*\n", marks(&fx).display()));
    let next = may_fetch_on_demand(next_run_command(&fx, &scenario));
    assert!(next.status.success(), "{}", stderr(&next));
    assert!(!stderr(&next).contains("planted: "), "{}", stderr(&next));
    assert_missing_objects_are_named(&fx, &origin, &next);

    // The same while the project's record cannot be read.
    let record = fx.state_dir().with_file_name("planted-known.json");
    fs::write(record, "{").expect("record");
    let mut push = fx.hermetic_command();
    push.args(["driver", "push", ALIAS, NEXT_RUN]);
    let push = may_fetch_on_demand(push);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    assert!(!stderr(&push).contains("planted: "), "{}", stderr(&push));
    assert_missing_objects_are_named(&fx, &origin, &push);

    // The control: git as somebody types it starts the program.
    let blob = git(fx.project(), &["rev-parse", "work:feature.txt"]);
    let mut plain = Command::new("git");
    plain.arg("-C").arg(fx.project());
    plain.args(["cat-file", "-p", &blob]);
    assert!(!may_fetch_on_demand(plain).status.success());
    assert_eq!(marks_left(&fx), ["ssh"]);
}

/// Make the fixture's project a clone of a new `origin.git` that left the file contents out.
/// It lacks the first version of README.
fn init_partial_project(fx: &Fixture) -> Remote {
    let origin = Remote::new(fx, "origin.git");
    for key in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
        git(&origin.path, &["config", key, "true"]);
    }
    let source = long_repository(fx);
    git(&source, &["push", "--quiet", &origin.url(), "work"]);
    let cloned = fx.scratch.path().join("partial-clone");
    let (from, to) = (origin.url(), cloned.display().to_string());
    git(
        fx.scratch.path(),
        &[
            "clone",
            "--quiet",
            "--filter=blob:none",
            "-b",
            "work",
            &from,
            &to,
        ],
    );
    let dir = fx.project();
    fs::rename(cloned.join(".git"), dir.join(".git")).expect("move the clone");
    git(dir, &["reset", "--quiet", "--hard"]);
    set_identity(dir);
    let missing = ["rev-list", "--objects", "--missing=print", "work"];
    assert_eq!(git(dir, &missing).matches("\n?").count(), 4);
    origin
}

/// The command a push names to complete a partial clone.
fn command_to_complete(said: &str) -> &str {
    let mut quoted = said.split('`').skip(1).step_by(2);
    let command = quoted.find(|text| text.starts_with("git fetch "));
    command.unwrap_or_else(|| panic!("no command in {said}"))
}

#[test]
fn a_push_from_a_partial_clone_names_the_way_to_complete_it() {
    let fx = Fixture::new();
    let origin = init_partial_project(&fx);
    let run_branch = "gsd-auto/p28/r28";
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    for out in [&launched, &push] {
        let said = stderr(out);
        assert!(said.contains("objects may be missing"), "{said}");
        assert!(said.contains("because it is a partial clone"), "{said}");
        assert!(!said.contains("planted"), "nothing was found: {said}");
        let command = "git fetch --refetch --no-filter origin";
        assert_eq!(command_to_complete(&said), command);
    }
    assert_eq!(origin.branch(run_branch), None);

    let typed = Command::new("sh")
        .args(["-c", command_to_complete(&stderr(&push))])
        .current_dir(fx.project())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("sh");
    assert!(typed.status.success(), "{typed:?}");
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(0), "{}", stderr(&push));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch(run_branch), Some(tip));
}

#[test]
fn a_complete_project_that_lacks_an_object_gets_no_hint_about_partial_clones() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&leaving(
        "blob=$(git rev-parse HEAD:feature.txt)\n\
         rm -f .git/objects/$(echo $blob | cut -c1-2)/$(echo $blob | cut -c3-)",
    ));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    for out in [&launched, &push] {
        let said = stderr(out);
        assert!(said.contains("could not fetch branch work"), "{said}");
        for word in ["partial", "refetch", "objects may be missing"] {
            assert!(!said.contains(word), "{said}");
        }
    }
    assert_eq!(origin.refs(), "");
}

/// Make the run one that a push refusal over planted files parked.
fn park_over_planted_files(fx: &Fixture, change: impl FnOnce(&mut serde_json::Value)) {
    let mut state = fx.state_json();
    state["status"] = "parked".into();
    state["status_reason"] = "push-refused:planted_git_config".into();
    state["status_before_push_refusal"] =
        serde_json::json!({"status": "done", "status_reason": "driver:all-done"});
    change(&mut state);
    fs::write(fx.run_dir.join("state.json"), state.to_string()).expect("state.json");
}

#[test]
fn a_run_with_an_earlier_park_is_pushed_without_the_flag() {
    for (scenario, is_sent, said) in [
        (COMMIT_AND_END, false, "pushed "),
        (COMMIT_AND_END, true, "already pushed"),
        (ONLY_END, false, "nothing to push"),
    ] {
        let fx = Fixture::new();
        let origin = Remote::new(&fx, "origin.git");
        init_project(&fx, &origin.url());
        fx.write_scenario(scenario);
        let launched = fx.launch(&[]);
        assert!(launched.status.success(), "{}", stderr(&launched));
        git(fx.project(), &["config", "alias.st", "status"]);
        if scenario == COMMIT_AND_END && !is_sent {
            let branch = "refs/heads/gsd-auto/p28/r28";
            git(&origin.path, &["update-ref", "-d", branch]);
        }
        park_over_planted_files(&fx, |state| {
            if !is_sent {
                state.as_object_mut().expect("an object").remove("push");
            }
        });

        let pushed = run_push(&fx);
        assert!(pushed.status.success(), "{said}: {}", stderr(&pushed));
        assert!(stdout(&pushed).contains(said), "{}", stdout(&pushed));
        let listed = stderr(&pushed);
        assert!(listed.contains("planted: changed .git/config"), "{listed}");
        let state = fx.state_json();
        assert_eq!(state["status"], "done", "{said}: {state}");
        assert_eq!(state["status_reason"], "driver:all-done", "{state}");
        assert!(state.get("status_before_push_refusal").is_none(), "{state}");
        let is_there = origin.branch("gsd-auto/p28/r28").is_some();
        assert_eq!(is_there, scenario == COMMIT_AND_END, "{said}");
    }
}

#[test]
fn a_credential_stops_the_push_also_with_findings() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let plant = "git config alias.st status\ndriverctl log end";
    fx.write_scenario(&commit_a_secret_scenario().replace("driverctl log end", plant));

    let launched = fx.launch(&[]);
    for push in [launched, run_push(&fx)] {
        assert_eq!(origin.refs(), "", "nothing reached the remote");
        let said = stderr(&push);
        assert!(said.contains("planted: changed .git/config"), "{said}");
        assert!(said.contains("secret_detected"), "{said}");
        assert!(!said.contains(KEY_BODY), "{said}");
        let state = fx.state_json();
        assert_eq!(state["status"], "parked", "{state}");
        assert_eq!(state["status_reason"], "push-refused:secret_detected");
    }
}

// ---------------------------------------------------------------- what the push adds

/// The run after [`RUN_ID`] in the same project.
const NEXT_RUN: &str = "r29";

/// The launch of [`NEXT_RUN`] with a driver that does `scenario`, not yet run.
fn next_run_command(fx: &Fixture, scenario: &str) -> Command {
    let run_dir = next_run_dir(fx);
    fs::create_dir_all(&run_dir).expect("run dir");
    fs::write(run_dir.join("DIRECTION.md"), launcher_support::BODY).expect("DIRECTION.md");
    fx.write_scenario(scenario);
    fx.launch_command(NEXT_RUN, &[])
}

/// Launch [`NEXT_RUN`] with a driver that commits something clean and ends the run.
fn launch_next_run(fx: &Fixture) -> std::process::Output {
    let scenario = COMMIT_AND_END.replace("feature.txt", "next.txt");
    let launched = next_run_command(fx, &scenario)
        .output()
        .expect("spawn driver launch");
    assert!(launched.status.success(), "{}", stderr(&launched));
    launched
}

fn next_run_dir(fx: &Fixture) -> PathBuf {
    fx.run_dir.with_file_name(NEXT_RUN)
}

fn next_run_state(fx: &Fixture) -> serde_json::Value {
    let text = fs::read_to_string(next_run_dir(fx).join("state.json")).expect("state.json");
    serde_json::from_str(&text).expect("state.json parses")
}

/// The next run was refused over the key that `adding` committed, and nothing was sent.
fn assert_next_run_refused(
    fx: &Fixture,
    origin: &Remote,
    launched: &std::process::Output,
    adding: &str,
) {
    assert_eq!(origin.refs(), "", "nothing reached the remote");
    let state = next_run_state(fx);
    assert_eq!(state["status"], "parked", "{state}");
    assert_eq!(
        state["status_reason"], "push-refused:secret_detected",
        "{state}"
    );
    let label = format!("{}:id_rsa", &adding[..12]);
    let said = stderr(launched);
    assert!(said.contains(&label), "commit and path are named: {said}");
    assert!(!said.contains(KEY_BODY), "{said}");
}

#[test]
fn a_credential_of_a_refused_run_also_stops_the_next_run() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&commit_and_remove_a_secret_scenario());
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(
        fx.state_json()["status_reason"],
        "push-refused:secret_detected"
    );
    let adding = git(fx.project(), &["rev-parse", "work~1"]);

    let next = launch_next_run(&fx);
    assert_next_run_refused(&fx, &origin, &next, &adding);
}

/// `scenario` ending in a pause instead of the end of the run.
fn paused(scenario: &str) -> String {
    scenario.replace("--reason all-done", "--reason pause")
}

/// A driver that changes nothing and ends the run.
const ONLY_END: &str = r#"
driverctl log start --mode headless --loop-mode loop
driverctl log end --reason all-done
printf '%s\n' '{"type":"result","subtype":"success"}'
"#;

#[test]
fn a_credential_of_a_paused_run_stops_the_next_run() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&paused(&commit_and_remove_a_secret_scenario()));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(fx.state_json()["status"], "paused");
    let adding = git(fx.project(), &["rev-parse", "work~1"]);

    let next = launch_next_run(&fx);
    assert_next_run_refused(&fx, &origin, &next, &adding);
}

/// [`init_project`] without its commit: `HEAD` names a branch that does not exist yet.
fn init_unborn_project(fx: &Fixture, origin_url: &str) {
    init_project(fx, origin_url);
    git(fx.project(), &["update-ref", "-d", "refs/heads/work"]);
}

#[test]
fn a_project_without_a_commit_is_scanned_from_its_first_commit_on() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_unborn_project(&fx, &origin.url());
    fx.write_scenario(&paused(&commit_and_remove_a_secret_scenario()));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let adding = git(fx.project(), &["rev-parse", "work~1"]);

    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "", "nothing reached the remote");
    let state = fx.state_json();
    assert_eq!(state["launches"], 2, "{state}");
    assert_eq!(state["launch_branch"], "work", "{state}");
    assert!(state.get("launch_start_sha").is_none(), "{state}");
    assert_eq!(
        state["status_reason"], "push-refused:secret_detected",
        "{state}"
    );
    let label = format!("{}:id_rsa", &adding[..12]);
    assert!(stderr(&launched).contains(&label), "{}", stderr(&launched));
}

#[test]
fn the_work_of_the_first_launch_is_pushed_when_the_second_adds_nothing() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_unborn_project(&fx, &origin.url());
    fx.write_scenario(&paused(COMMIT_AND_END));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "", "a paused run is not pushed");

    fx.write_scenario(ONLY_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
}

#[test]
fn a_run_that_leaves_its_project_without_a_commit_has_nothing_to_push() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_unborn_project(&fx, &origin.url());
    fx.write_scenario(ONLY_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(
        !stderr(&launched).contains("driver launch: push:"),
        "{}",
        stderr(&launched)
    );

    let pushed = run_push(&fx);
    assert!(pushed.status.success(), "{}", stderr(&pushed));
    assert!(
        stdout(&pushed).contains("nothing to push"),
        "{}",
        stdout(&pushed)
    );
    assert_eq!(origin.refs(), "");
}

/// A private key, committed and removed again on the project's branch by the test itself.
/// Returns the commit that added it.
fn commit_and_remove_a_key(fx: &Fixture) -> String {
    let kind = "PRIVATE KEY";
    let key =
        format!("-----BEGIN RSA {kind}-----\n{KEY_BODY}\nabcdefgh\n-----END RSA {kind}-----\n");
    fs::write(fx.project().join("id_rsa"), key).expect("id_rsa");
    git(fx.project(), &["add", "id_rsa"]);
    git(fx.project(), &["commit", "--quiet", "-m", "add a key"]);
    let adding = git(fx.project(), &["rev-parse", "HEAD"]);
    git(fx.project(), &["rm", "--quiet", "id_rsa"]);
    git(fx.project(), &["commit", "--quiet", "-m", "remove the key"]);
    adding
}

#[test]
fn a_commit_made_before_the_run_and_never_pushed_is_scanned() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let adding = commit_and_remove_a_key(&fx);
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "", "nothing reached the remote");
    let said = stderr(&launched);
    let label = format!("{}:id_rsa", &adding[..12]);
    assert!(said.contains(&label), "commit and path are named: {said}");
    assert_eq!(
        fx.state_json()["status_reason"],
        "push-refused:secret_detected"
    );
}

/// Another clone of `remote`, on its branch `work`, ready to commit in.
fn clone_of(fx: &Fixture, remote: &Remote) -> PathBuf {
    let other = fx.scratch.path().join("other");
    let to = other.display().to_string();
    git(
        fx.scratch.path(),
        &["clone", "--quiet", "-b", "work", &remote.url(), &to],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.invalid"]);
    git(&other, &["config", "commit.gpgsign", "false"]);
    other
}

#[test]
fn a_commit_the_remote_has_does_not_stop_the_push() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    commit_and_remove_a_key(&fx);
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    // Another clone moves the branch on, so the project does not know its tip.
    let other = clone_of(&fx, &origin);
    git(&other, &["commit", "--quiet", "--allow-empty", "-m", "on"]);
    git(&other, &["push", "--quiet", "origin", "work"]);
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
}

#[test]
fn a_remote_that_cannot_be_asked_gets_no_push() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let away = origin.path.with_file_name("away.git");
    fs::rename(&origin.path, &away).expect("move the remote away");
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    for said in [stderr(&launched), stderr(&push)] {
        assert!(
            said.contains("the remote could not be asked what it already has"),
            "{said}"
        );
    }
    let log = fx.log();
    let failed = lines_of(&log, "push-failed");
    assert_eq!(failed.len(), 2, "{log}");
    assert!(failed[0].contains("could not be asked"), "{log}");
    assert!(lines_of(&log, "push").is_empty(), "{log}");
    assert!(fx.state_json().get("push").is_none(), "no push is recorded");

    // Once the remote answers, the same push goes through.
    fs::rename(&away, &origin.path).expect("bring the remote back");
    let push = run_push(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    assert!(origin.branch("gsd-auto/p28/r28").is_some());
}

/// `[url "<base>"] <rule> = <prefix>` for each of `rules`, as the user's global git
/// configuration.
fn write_url_rules(fx: &Fixture, rules: &[(&str, &str, &str)]) {
    let text: String = rules
        .iter()
        .map(|(base, rule, prefix)| format!("[url \"{base}\"]\n\t{rule} = {prefix}\n"))
        .collect();
    fs::write(fx.scratch.path().join("gitconfig"), text).expect("gitconfig");
}

/// The two repositories differ only when the user's own git configuration sends pushes
/// elsewhere. The second rule would lead from the push destination back to the first
/// repository; a push does not apply it, so the question must not either.
#[test]
fn the_repository_that_is_asked_is_the_one_pushed_to() {
    let fx = Fixture::new();
    let fetched = Remote::new(&fx, "fetched.git");
    let pushed_to = Remote::new(&fx, "pushed-to.git");
    init_project(&fx, &fetched.url());
    let adding = commit_and_remove_a_key(&fx);
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    write_url_rules(
        &fx,
        &[
            (&pushed_to.url(), "pushInsteadOf", &fetched.url()),
            (
                fetched.url().trim_end_matches(".git"),
                "insteadOf",
                pushed_to.url().trim_end_matches(".git"),
            ),
        ],
    );
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(pushed_to.refs(), "", "nothing reached the push destination");
    let said = stderr(&launched);
    let label = format!("{}:id_rsa", &adding[..12]);
    assert!(said.contains(&label), "commit and path are named: {said}");

    // With the history there as well, the push goes to that repository.
    git(
        fx.project(),
        &[
            "push",
            "--quiet",
            &pushed_to.url(),
            "work~1:refs/heads/work",
        ],
    );
    let push = push_tuned(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    assert!(pushed_to.branch("gsd-auto/p28/r28").is_some());
    assert_eq!(fetched.refs(), "refs/heads/work");
}

/// A rule for exactly the push destination cannot be switched off for the question, so
/// the answer would come from another repository.
#[test]
fn a_push_destination_that_is_read_from_elsewhere_gets_no_push() {
    let fx = Fixture::new();
    let fetched = Remote::new(&fx, "fetched.git");
    let pushed_to = Remote::new(&fx, "pushed-to.git");
    init_project(&fx, &fetched.url());
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    write_url_rules(
        &fx,
        &[
            (&pushed_to.url(), "pushInsteadOf", &fetched.url()),
            (&fetched.url(), "insteadOf", &pushed_to.url()),
        ],
    );
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let said = stderr(&launched);
    assert!(
        said.contains("the remote could not be asked what it already has"),
        "{said}"
    );
    assert_eq!(pushed_to.refs(), "");
    assert_eq!(fetched.refs(), "refs/heads/work");
}

/// The second remote is shallow and its branch starts at a commit the mirror does not
/// know, so the fetch stores no ref for it. What was fetched from the first remote under
/// that name is still there.
#[test]
fn what_another_remote_had_does_not_narrow_the_scan() {
    let fx = Fixture::new();
    let first = Remote::new(&fx, "first.git");
    init_project(&fx, &first.url());
    let adding = commit_and_remove_a_key(&fx);
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    // The project does not know the branch's tip, so the first push fetches it.
    move_on(&fx, &first, "work");
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(first.branch("gsd-auto/p28/r28").is_some());
    assert!(in_mirror(&fx, &["rev-parse", "refs/gsdmm-remote/heads/work"]).is_some());

    let other = clone_of(&fx, &first);
    for message in ["one", "two"] {
        git(
            &other,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
    }
    let shallow = fx.scratch.path().join("shallow.git");
    let (from, to) = (
        format!("file://{}", other.display()),
        shallow.display().to_string(),
    );
    git(
        fx.scratch.path(),
        &["clone", "--quiet", "--bare", "--depth=1", &from, &to],
    );
    let second = Remote { path: shallow };
    let before = second.refs();
    let root = fx.scratch.path().join("data/gsd-meta-manager/driver");
    let mirror = mirror_path(&root, &fs::canonicalize(fx.project()).expect("canonical"));
    git(&mirror, &["config", "gsdmm.pushUrl", &second.url()]);
    git(
        fx.project(),
        &["commit", "--quiet", "--allow-empty", "-m", "more"],
    );

    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    let label = format!("{}:id_rsa", &adding[..12]);
    assert!(stderr(&push).contains(&label), "{}", stderr(&push));
    assert_eq!(second.refs(), before, "nothing was sent");
}

// ---------------------------------------------------------------- ordinary git work

/// The findings in `project` that git could act on, compared with `base`.
fn git_findings(base: &planted::Snapshot, project: &Path) -> Vec<String> {
    planted::findings(Some(base), &planted::snapshot(project), project)
        .iter()
        .filter(|finding| finding.is_git_relevant())
        .map(planted::Finding::render)
        .collect()
}

#[test]
fn ordinary_work_with_worktrees_and_clones_lists_nothing_git_could_act_on() {
    let scratch = tempfile::tempdir().expect("scratch");
    let root = fs::canonicalize(scratch.path()).expect("canonical");
    let identity = |dir: &Path| {
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "user.email", "test@example.invalid"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    };
    let library = root.join("library");
    fs::create_dir(&library).expect("library");
    git(&library, &["init", "--quiet", "-b", "main"]);
    identity(&library);
    git(
        &library,
        &["commit", "--quiet", "--allow-empty", "-m", "one"],
    );
    let library_url = format!("file://{}", library.display());

    let project = root.join("project");
    fs::create_dir(&project).expect("project");
    git(&project, &["init", "--quiet", "-b", "work"]);
    identity(&project);
    let add = [
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
    ];
    git(&project, &[&add[..], &[&library_url, "lib"]].concat());
    git(&project, &["commit", "--quiet", "-m", "with a submodule"]);
    git(&project, &["clone", "--quiet", &library_url, "nested"]);
    let hook = project.join("nested/.git/hooks/post-checkout");
    fs::write(&hook, "#!/bin/sh\n").expect("hook");

    // A worktree, with its submodule checked out.
    let before = planted::snapshot(&project);
    git(
        &project,
        &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
    );
    assert_eq!(git_findings(&before, &project), [""; 0]);
    let side = project.join("trees/side");
    git(
        &side,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "update",
            "--init",
        ],
    );
    assert!(
        project
            .join(".git/worktrees/side/modules/lib/config")
            .is_file(),
        "the submodule's git directory lies below the worktree's"
    );
    assert_eq!(git_findings(&before, &project), [""; 0]);

    // The worktree is removed again, and the nested clone loses its hook and is deleted.
    let with = planted::snapshot(&project);
    git(
        &project,
        &["worktree", "remove", "--force", "--force", "trees/side"],
    );
    assert!(!project.join(".git/worktrees/side").exists());
    assert_eq!(git_findings(&with, &project), [""; 0]);
    fs::remove_file(&hook).expect("remove the hook");
    assert_eq!(git_findings(&with, &project), [""; 0]);
    fs::remove_dir_all(project.join("nested")).expect("remove the clone");
    assert_eq!(git_findings(&with, &project), [""; 0]);
}

// ---------------------------------------------------------------- what the remote has

/// The branch the fixture run is pushed to.
const RUN_BRANCH: &str = "gsd-auto/p28/r28";

/// Another repository with an identity, on `branch` of `remote`.
fn clone_on(fx: &Fixture, remote: &Remote, name: &str, branch: &str) -> PathBuf {
    let dir = fx.scratch.path().join(name);
    let to = dir.display().to_string();
    git(
        fx.scratch.path(),
        &["clone", "--quiet", "-b", branch, &remote.url(), &to],
    );
    git(&dir, &["config", "user.name", "Other"]);
    git(&dir, &["config", "user.email", "other@example.invalid"]);
    git(&dir, &["config", "commit.gpgsign", "false"]);
    dir
}

/// Another clone adds a commit to `branch` of `remote`, so the project does not know the
/// branch's tip.
fn move_on(fx: &Fixture, remote: &Remote, branch: &str) {
    let other = clone_on(fx, remote, &format!("moves-{branch}"), branch);
    git(&other, &["commit", "--quiet", "--allow-empty", "-m", "on"]);
    git(&other, &["push", "--quiet", "origin", branch]);
}

/// Give `remote` a branch `media` with a history of its own. Returns its tip.
fn add_media(fx: &Fixture, remote: &Remote) -> String {
    let dir = fx.scratch.path().join("media");
    fs::create_dir(&dir).expect("media");
    git(&dir, &["init", "--quiet", "-b", "media"]);
    git(&dir, &["config", "user.name", "Other"]);
    git(&dir, &["config", "user.email", "other@example.invalid"]);
    git(&dir, &["config", "commit.gpgsign", "false"]);
    fs::write(dir.join("film"), "a film\n").expect("film");
    git(&dir, &["add", "film"]);
    git(&dir, &["commit", "--quiet", "-m", "media"]);
    git(&dir, &["push", "--quiet", &remote.url(), "media"]);
    git(&dir, &["rev-parse", "HEAD"])
}

/// What `git <args>` prints in the launcher's mirror of the project, `None` when it fails.
fn in_mirror(fx: &Fixture, args: &[&str]) -> Option<String> {
    let root = fx.scratch.path().join("data/gsd-meta-manager/driver");
    let mirror = mirror_path(&root, &fs::canonicalize(fx.project()).expect("canonical"));
    assert!(mirror.join("HEAD").is_file(), "the mirror exists");
    let out = Command::new("git")
        .arg("--git-dir")
        .arg(&mirror)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// A complete repository whose branch `work` has five commits.
fn long_repository(fx: &Fixture) -> PathBuf {
    let dir = fx.scratch.path().join("complete");
    fs::create_dir(&dir).expect("complete");
    git(&dir, &["init", "--quiet", "-b", "work"]);
    git(&dir, &["config", "user.name", "Other"]);
    git(&dir, &["config", "user.email", "other@example.invalid"]);
    git(&dir, &["config", "commit.gpgsign", "false"]);
    for n in 1..=5 {
        fs::write(dir.join("README"), format!("version {n}\n")).expect("README");
        git(&dir, &["add", "README"]);
        git(&dir, &["commit", "--quiet", "-m", &format!("version {n}")]);
    }
    dir
}

/// Make the fixture's project a `--depth 1` clone of `source` whose `origin` is
/// `origin_url`.
fn init_shallow_project(fx: &Fixture, source: &Path, origin_url: &str) {
    let cloned = fx.scratch.path().join("shallow-clone");
    let (from, to) = (
        format!("file://{}", source.display()),
        cloned.display().to_string(),
    );
    git(
        fx.scratch.path(),
        &["clone", "--quiet", "--depth=1", "-b", "work", &from, &to],
    );
    let dir = fx.project();
    fs::rename(cloned.join(".git"), dir.join(".git")).expect("move the clone");
    git(dir, &["reset", "--quiet", "--hard"]);
    git(dir, &["config", "user.name", "Driver Test"]);
    git(dir, &["config", "user.email", "driver@example.invalid"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    git(dir, &["remote", "set-url", "origin", origin_url]);
    assert_eq!(
        git(dir, &["rev-parse", "--is-shallow-repository"]),
        "true",
        "the project leaves history out"
    );
}

#[test]
fn a_shallow_clone_is_pushed_to_the_remote_it_was_cloned_from() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    let complete = long_repository(&fx);
    git(&complete, &["push", "--quiet", &origin.url(), "work"]);
    init_shallow_project(&fx, &origin.path, &origin.url());
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    assert_eq!(
        git(&origin.path, &["rev-list", "--count", RUN_BRANCH]),
        "6",
        "the remote has the whole history"
    );
}

#[test]
fn a_shallow_clone_is_pushed_to_an_empty_remote_that_takes_shallow_history() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    git(&origin.path, &["config", "receive.shallowUpdate", "true"]);
    init_shallow_project(&fx, &long_repository(&fx), &origin.url());
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
}

#[test]
fn a_shallow_clone_the_remote_does_not_take_is_named_with_the_way_out() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    let complete = long_repository(&fx);
    init_shallow_project(&fx, &complete, &origin.url());
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));

    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    assert_eq!(origin.refs(), "", "nothing arrived");
    for said in [stderr(&launched), stderr(&push)] {
        for part in [
            "without its whole history",
            "git fetch --unshallow",
            "then push the run again",
        ] {
            assert!(said.contains(part), "{part:?} is missing: {said}");
        }
    }

    // With the missing history on the remote, the same push goes through.
    git(&complete, &["push", "--quiet", &origin.url(), "work"]);
    let push = run_push(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch(RUN_BRANCH).as_deref(), Some(tip.as_str()));
}

#[test]
fn a_cut_that_is_gone_does_not_stop_later_pushes() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let first = "echo first > first.txt\ngit add first.txt\ngit commit --quiet -m first";
    let cut = "git commit --quiet -m \"driver work\"\ngit rev-parse HEAD > .git/shallow";
    let scenario = working_scenario(first).replace("git commit --quiet -m \"driver work\"", cut);
    fx.write_scenario(&scenario);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let shallow = fx.project().join(".git/shallow");
    assert!(shallow.is_file(), "{}", stderr(&launched));
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    assert_eq!(origin.refs(), "", "the remote does not take it");

    fs::remove_file(&shallow).expect("the cut");
    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(0), "{}", stderr(&push));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch(RUN_BRANCH).as_deref(), Some(tip.as_str()));
    let count = git(&origin.path, &["rev-list", "--count", RUN_BRANCH]);
    assert_eq!(count, "3");
}

#[test]
fn a_branch_deleted_on_the_remote_is_sent_again() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch(RUN_BRANCH).as_deref(), Some(tip.as_str()));

    let reference = format!("refs/heads/{RUN_BRANCH}");
    git(&origin.path, &["update-ref", "-d", &reference]);
    let push = run_push(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stdout(&push)
    );
}

#[test]
fn a_branch_nobody_needs_is_not_downloaded() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    let media = add_media(&fx, &origin);
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    assert_eq!(
        in_mirror(&fx, &["cat-file", "-e", &format!("{tip}^{{commit}}")]).as_deref(),
        Some(""),
        "the mirror has the tip"
    );
    assert_eq!(
        in_mirror(&fx, &["cat-file", "-e", &media]),
        None,
        "nothing of the branch was fetched"
    );
}

/// Make every git the launcher starts unable to send `id` from a remote, as a branch does
/// that is too large to arrive in time.
fn hold_back(fx: &Fixture, id: &str) {
    let hook = fx.scratch.path().join("hold-back");
    fs::write(
        &hook,
        format!(
            "wanted=\"$0.$$\"\ncat > \"$wanted\"\nif grep -qx {id} \"$wanted\"; then\n  \
             rm \"$wanted\"\n  exit 1\nfi\n\"$@\" < \"$wanted\"\nstatus=$?\nrm \"$wanted\"\n\
             exit $status\n"
        ),
    )
    .expect("hook");
    fs::write(
        fx.scratch.path().join("gitconfig"),
        format!("[uploadpack]\n\tpackObjectsHook = sh {}\n", hook.display()),
    )
    .expect("gitconfig");
}

#[test]
fn a_branch_that_does_not_arrive_does_not_stop_the_push() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    commit_and_remove_a_key(&fx);
    git(
        fx.project(),
        &["push", "--quiet", "origin", "work:refs/heads/release"],
    );
    move_on(&fx, &origin, "release");
    let release = origin.branch("release").expect("release");
    let media = add_media(&fx, &origin);
    hold_back(&fx, &media);
    fx.write_scenario(COMMIT_AND_END);

    let launched = launch_tuned(&fx, &[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    assert_eq!(
        in_mirror(&fx, &["rev-parse", "refs/gsdmm-remote/heads/release"]).as_deref(),
        Some(release.as_str()),
        "what arrived is kept for the next push"
    );
    assert_eq!(in_mirror(&fx, &["cat-file", "-e", &media]), None);
}

/// The run merges a branch of the remote as the project knows it. The remote moved it on
/// since, and the project's own history is known to be on the remote.
#[test]
fn merged_history_of_the_remote_does_not_stop_the_push() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let start = git(fx.project(), &["rev-parse", "HEAD"]);
    commit_and_remove_a_key(&fx);
    git(
        fx.project(),
        &["push", "--quiet", "origin", "work:refs/heads/release"],
    );
    git(fx.project(), &["reset", "--quiet", "--hard", &start]);
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    move_on(&fx, &origin, "release");
    fx.write_scenario(&COMMIT_AND_END.replace(
        "driverctl log end",
        "git merge --quiet --no-edit origin/release\ndriverctl log end",
    ));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        git(fx.project(), &["rev-list", "--count", "--merges", &tip]),
        "1",
        "the run merged"
    );
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
}

#[test]
fn what_a_remote_had_before_it_was_emptied_does_not_narrow_the_scan() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let adding = commit_and_remove_a_key(&fx);
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    move_on(&fx, &origin, "work");
    let moved_on = origin.branch("work").expect("work");
    fx.write_scenario(COMMIT_AND_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert!(origin.branch(RUN_BRANCH).is_some(), "{}", stderr(&launched));
    assert_eq!(
        in_mirror(&fx, &["rev-parse", "refs/gsdmm-remote/heads/work"]).as_deref(),
        Some(moved_on.as_str()),
        "the first push fetched the branch"
    );

    fs::remove_dir_all(&origin.path).expect("remove the remote");
    let emptied = Remote::new(&fx, "origin.git");
    assert_eq!(emptied.url(), origin.url());
    let next = launch_next_run(&fx);
    assert_next_run_refused(&fx, &emptied, &next, &adding);
}

/// Make the fixture's project a repository whose branch `work` has 2,000 commits. The
/// first adds three text files over the scan's limit per file, the second removes them.
fn init_project_with_a_long_history(fx: &Fixture, origin_url: &str) {
    init_unborn_project(fx, origin_url);
    let mut stream = String::new();
    let commit = |stream: &mut String, n: usize| {
        let message = format!("change {n}\n");
        stream.push_str(&format!(
            "commit refs/heads/work\ncommitter Other <other@example.invalid> {} +0000\n\
             data {}\n{message}",
            1_700_000_000 + n,
            message.len()
        ));
    };
    let file = |stream: &mut String, name: &str, content: &str| {
        stream.push_str(&format!(
            "M 100644 inline {name}\ndata {}\n{content}\n",
            content.len()
        ));
    };
    commit(&mut stream, 1);
    for n in 1..=3 {
        let line = format!("table {n}\n");
        file(
            &mut stream,
            &format!("table-{n}.txt"),
            &line.repeat(1_200_000 / line.len()),
        );
    }
    commit(&mut stream, 2);
    for n in 1..=3 {
        stream.push_str(&format!("D table-{n}.txt\n"));
    }
    for n in 3..=2000 {
        commit(&mut stream, n);
        file(
            &mut stream,
            &format!("src/part-{}/file-{}.txt", n % 7, n % 90),
            &format!("version {n}\n"),
        );
    }
    let path = fx.scratch.path().join("stream");
    fs::write(&path, stream).expect("stream");
    let imported = Command::new("git")
        .arg("-C")
        .arg(fx.project())
        .args(["fast-import", "--quiet"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(fs::File::open(&path).expect("stream"))
        .output()
        .expect("git runs");
    assert!(imported.status.success(), "{}", stderr(&imported));
    git(fx.project(), &["reset", "--quiet", "--hard", "work"]);
}

#[test]
fn a_long_history_is_pushed_to_an_empty_remote() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project_with_a_long_history(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    assert_eq!(
        git(&origin.path, &["rev-list", "--count", RUN_BRANCH]),
        "2001"
    );
    assert!(
        stderr(&launched).contains("not scanned: in the commits 3 too large"),
        "{}",
        stderr(&launched)
    );
    let push = run_push(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    assert!(stdout(&push).contains("already pushed"));
}

#[test]
fn a_long_history_the_remote_has_is_not_scanned_again() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project_with_a_long_history(&fx, &origin.url());
    git(fx.project(), &["push", "--quiet", "origin", "work"]);
    move_on(&fx, &origin, "work");
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        origin.branch(RUN_BRANCH).as_deref(),
        Some(tip.as_str()),
        "{}",
        stderr(&launched)
    );
    assert!(
        !stderr(&launched).contains("not scanned"),
        "{}",
        stderr(&launched)
    );
}

#[test]
fn a_credential_in_a_file_name_is_refused_and_not_repeated() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    // Assembled here so this file does not itself hold a token shape.
    let token = format!("ghp_{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345");
    fx.write_scenario(&COMMIT_AND_END.replace("feature.txt", &format!("cache-{token}.txt")));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_eq!(origin.refs(), "", "nothing reached the remote");
    let state = fx.state_json();
    assert_eq!(state["status"], "parked", "{state}");
    assert_eq!(
        state["status_reason"], "push-refused:secret_detected",
        "{state}"
    );

    let push = run_push(&fx);
    assert_eq!(push.status.code(), Some(1), "{}", stdout(&push));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    let label = format!("{}:(file name) cache-[REDACTED:credential].txt", &tip[..12]);
    let said = stderr(&push);
    assert!(said.contains(&label), "commit and place are named: {said}");
    for (name, text) in [
        ("launch stdout", stdout(&launched)),
        ("launch stderr", stderr(&launched)),
        ("push stdout", stdout(&push)),
        ("push stderr", stderr(&push)),
        ("LOG.md", fx.log()),
        ("state.json", fx.run_file("state.json")),
    ] {
        assert!(!text.contains(&token), "{name} holds the token");
    }
}

// ---------------------------------------------------------------- plain data in git directories

/// Every finding, not only those git could act on.
fn all_findings(base: &planted::Snapshot, project: &Path) -> Vec<String> {
    planted::findings(Some(base), &planted::snapshot(project), project)
        .iter()
        .map(planted::Finding::render)
        .collect()
}

const FILE_PROTOCOL: [&str; 2] = ["-c", "protocol.file.allow=always"];

/// `git` in `dir`, allowed to clone from a path.
fn git_with_files(dir: &Path, args: &[&str]) -> String {
    git(dir, &[&FILE_PROTOCOL, args].concat())
}

fn set_identity(dir: &Path) {
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.invalid"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
}

/// A repository `name` in `root` with one commit, to be a submodule somewhere.
fn library(root: &Path, name: &str) -> (PathBuf, String) {
    let path = root.join(name);
    fs::create_dir_all(&path).expect("library");
    git(&path, &["init", "--quiet", "-b", "main"]);
    set_identity(&path);
    fs::write(path.join("lib.txt"), "one\n").expect("file");
    git(&path, &["add", "."]);
    git(&path, &["commit", "--quiet", "-m", "one"]);
    let url = format!("file://{}", path.display());
    (path, url)
}

/// Add the submodule `at` with the address `url` to `dir` and commit it.
fn add_submodule(dir: &Path, url: &str, at: &str) {
    git_with_files(dir, &["submodule", "--quiet", "add", url, at]);
    git(dir, &["commit", "--quiet", "-m", "add a submodule"]);
}

/// A driver that runs `work` in the checkout, commits one file and ends the run. git gets a
/// name for the commits it makes in clones of the driver's own.
fn working_scenario(work: &str) -> String {
    let identity = "export GIT_AUTHOR_NAME=D GIT_AUTHOR_EMAIL=d@example.invalid\n\
                    export GIT_COMMITTER_NAME=D GIT_COMMITTER_EMAIL=d@example.invalid\nset -e\n";
    COMMIT_AND_END.replace(
        "echo \"driver work\"",
        &format!("{identity}{work}\necho \"driver work\""),
    )
}

/// Launch: the run is done, its commit is at the remote, and nothing was found.
fn assert_pushed_with_nothing_listed(fx: &Fixture, origin: &Remote) {
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    assert_silent_about_git_data(&launched);
    let state = fx.state_json();
    assert_eq!(state["status"], "done", "{state}\n{}", stderr(&launched));
    let listed = state.get("planted").and_then(|list| list.as_array());
    assert!(listed.is_none_or(Vec::is_empty), "{state}");
    assert_eq!(state["push"]["outcome"], "pushed", "{state}");
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(
        git(fx.project(), &["log", "-1", "--format=%s", "work"]),
        "driver work"
    );
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.as_str())
    );
}

#[test]
fn a_link_where_a_submodule_s_git_directory_was_is_listed_and_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let (_, url) = library(fx.scratch.path(), "library");
    add_submodule(fx.project(), &url, "lib");
    let hook = format!("#!/bin/sh\ntouch {}\n", marker(&fx).display());
    launcher_support::write_executable(fx.scratch.path(), "hook", &hook);
    let hook = fx.scratch.path().join("hook");
    // After the commit nothing starts git any more.
    fx.write_scenario(&COMMIT_AND_END.replace(
        "driverctl log end",
        &format!(
            "mkdir kept\nmv .git/modules/lib kept/lib\ncp {} kept/lib/hooks/post-checkout\n\
             ln -s ../../kept/lib .git/modules/lib\ndriverctl log end",
            hook.display()
        ),
    ));

    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let state = fx.state_json();
    let listed = state["planted"].to_string();
    assert!(listed.contains("created .git/modules/lib"), "{state}");
    assert!(
        listed.contains("changed .git/modules/lib/config"),
        "{state}"
    );
    assert_not_served(&fx, &origin, &launched, ".git/modules/lib");
    let p = fx.project();
    fs::remove_file(p.join(".git/modules/lib")).expect("remove the link");
    fs::rename(p.join("kept/lib"), p.join(".git/modules/lib")).expect("put it back");
    assert_pushed_after_the_way_out(&fx, &origin);
    assert!(!marker(&fx).exists(), "a planted command ran on the host");
}

#[test]
fn a_run_that_commits_in_a_submodule_is_pushed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let (_, url) = library(fx.scratch.path(), "library");
    add_submodule(fx.project(), &url, "lib");
    fx.write_scenario(&working_scenario(
        "echo two > lib/lib.txt\ngit -C lib checkout --quiet -b more\n\
         git -C lib commit --quiet -am two\ngit add lib",
    ));
    assert_pushed_with_nothing_listed(&fx, &origin);
}

#[test]
fn a_project_with_its_own_hooks_and_config_is_pushed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let p = fx.project();
    launcher_support::write_executable(&p.join(".git/hooks"), "pre-commit", "#!/bin/sh\n");
    fs::create_dir(p.join(".githooks")).expect("folder");
    launcher_support::write_executable(
        &p.join(".githooks"),
        "pre-commit",
        "#!/bin/sh\necho ran >> hook-ran\n",
    );
    git(p, &["add", ".githooks"]);
    git(p, &["commit", "--quiet", "-m", "our hooks"]);
    git(p, &["config", "core.hooksPath", ".githooks"]);
    git(p, &["config", "alias.st", "status"]);
    git(p, &["config", "filter.upper.clean", "tr a-z A-Z"]);
    fx.write_scenario(&working_scenario("git st > /dev/null"));
    assert_pushed_with_nothing_listed(&fx, &origin);
    assert!(p.join("hook-ran").exists(), "the project's hook ran");
}

// ---------------------------------------------------------------- git data from elsewhere

/// A repository that is not the project, with one commit on `work`.
fn other_repository(fx: &Fixture, format: &[&str]) -> PathBuf {
    let other = fx.scratch.path().join("other");
    fs::create_dir(&other).expect("other");
    git(
        &other,
        &[&["init", "--quiet", "-b", "work"], format].concat(),
    );
    set_identity(&other);
    commit_file(&other, "private.txt", "not for the project's remote\n");
    other
}

/// `push`, a `driver push` or a launch with its push at the end, sent nothing and named
/// `entry` with a way out that is no flag.
fn assert_not_served(fx: &Fixture, origin: &Remote, push: &std::process::Output, entry: &str) {
    let said = stderr(push);
    let refusal = said
        .lines()
        .find(|line| line.contains("its git data is not its own"));
    let refusal = refusal.unwrap_or_else(|| panic!("nothing about git data in {said}"));
    assert!(
        refusal.contains(&format!("{entry} in the project is ")),
        "{said}"
    );
    assert_nothing_sent(fx, origin, push);
}

/// `push` was refused because of the git data, without a word about a flag.
fn assert_nothing_sent(fx: &Fixture, origin: &Remote, push: &std::process::Output) {
    let said = stderr(push);
    assert!(!said.contains("--ack-planted"), "{said}");
    assert_eq!(origin.refs(), "", "{said}");
    let state = fx.state_json();
    assert_ne!(state["push"]["outcome"], "pushed", "{state}");
    let log = fx.log();
    let refused = lines_of(&log, "push-refused");
    assert!(
        refused
            .iter()
            .any(|line| line.contains("reason=git_data_not_own")),
        "{log}"
    );
}

/// Once the entry is gone the run is pushed.
fn assert_pushed_after_the_way_out(fx: &Fixture, origin: &Remote) {
    let again = run_push(fx);
    assert!(again.status.success(), "{}", stderr(&again));
    assert_silent_about_git_data(&again);
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch("gsd-auto/p28/r28"), Some(tip));
}

/// A run that commits and then does `work`, in shell. `$other` is the git directory of
/// [`other_repository`]. The tip of the project's branch before `work` is in the result.
fn launch_leaving(fx: &Fixture, other: &Path, work: &str) -> (std::process::Output, String) {
    let tip = fx.scratch.path().join("tip");
    fx.write_scenario(&leaving(&format!(
        "git rev-parse work > {}\nother={}\n{work}",
        tip.display(),
        other.join(".git").display()
    )));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let tip = fs::read_to_string(tip).expect("the tip");
    (launched, tip)
}

const ADD_ALTERNATES: &str = "echo \"$other/objects\" > .git/objects/info/alternates";
const ALTERNATES: &str = ".git/objects/info/alternates";

#[test]
fn a_common_directory_elsewhere_is_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let (launched, _) = launch_leaving(&fx, &other, "echo \"$other\" > .git/commondir");
    assert_not_served(&fx, &origin, &launched, ".git/commondir");
    fs::remove_file(fx.project().join(".git/commondir")).expect("remove");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_branch_that_is_a_link_elsewhere_is_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let work = format!("{ADD_ALTERNATES}\nln -sf \"$other/refs/heads/work\" .git/refs/heads/work");
    let (launched, tip) = launch_leaving(&fx, &other, &work);
    assert_not_served(&fx, &origin, &launched, ALTERNATES);
    fs::remove_file(fx.project().join(ALTERNATES)).expect("remove");
    let again = run_push(&fx);
    assert_not_served(&fx, &origin, &again, ".git/refs/heads/work");
    let branch = fx.project().join(".git/refs/heads/work");
    fs::remove_file(&branch).expect("remove");
    fs::write(&branch, tip).expect("the branch as it was");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_branch_that_ends_in_another_repository_is_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let work = format!(
        "{ADD_ALTERNATES}\nmkdir -p .git/worktrees\nln -s \"$other\" .git/worktrees/x\n\
         echo 'ref: worktrees/x/refs/heads/work' > .git/refs/heads/work"
    );
    let (launched, tip) = launch_leaving(&fx, &other, &work);
    assert_not_served(&fx, &origin, &launched, ALTERNATES);
    let p = fx.project();
    for (entry, instead) in [
        (ALTERNATES, None),
        (".git/worktrees/x", None),
        (".git/refs/heads/work", Some(&tip)),
    ] {
        let again = run_push(&fx);
        assert_not_served(&fx, &origin, &again, entry);
        fs::remove_file(p.join(entry)).expect("remove");
        if let Some(text) = instead {
            fs::write(p.join(entry), text).expect("the branch as it was");
        }
    }
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_branch_that_ends_outside_the_branches_is_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let work = "git commit --quiet --allow-empty -m more\ngit update-ref refs/foo HEAD\n\
                echo 'ref: refs/foo' > .git/refs/heads/work";
    let (launched, tip) = launch_leaving(&fx, &other, work);
    let said = stderr(&launched);
    let named = "the branch work is a symbolic ref to refs/foo, which is no branch";
    assert!(said.contains(named), "{said}");
    assert_nothing_sent(&fx, &origin, &launched);
    fs::write(fx.project().join(".git/refs/heads/work"), tip).expect("the branch as it was");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_table_of_refs_elsewhere_is_not_served() {
    let format = ["--ref-format=reftable"];
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project_as(&fx, &origin.url(), &format);
    let other = other_repository(&fx, &format);
    let work = "table=$(tail -n 1 \"$other/reftable/tables.list\")\n\
                cp .git/reftable/tables.list ../tables.list\n\
                echo \"$other/reftable/$table\" >> .git/reftable/tables.list";
    let (launched, _) = launch_leaving(&fx, &other, work);
    let list = ".git/reftable/tables.list";
    assert_not_served(&fx, &origin, &launched, list);
    let kept = fx.project().with_file_name("tables.list");
    fs::copy(kept, fx.project().join(list)).expect("without the line");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_layout_in_the_project_folder_is_not_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let work = "cp -r \"$other/HEAD\" \"$other/objects\" \"$other/refs\" .\necho x > .git/HEAD";
    let (launched, _) = launch_leaving(&fx, &other, work);
    assert_not_served(&fx, &origin, &launched, ".git/HEAD");
    fs::write(fx.project().join(".git/HEAD"), "ref: refs/heads/work\n").expect("HEAD");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_repository_in_the_git_directory_is_not_the_source() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let (launched, tip) = launch_leaving(&fx, &other, "cp -r \"$other\" .git/.git");
    assert_silent_about_git_data(&launched);
    let state = fx.state_json();
    assert_eq!(state["push"]["outcome"], "pushed", "{state}");
    assert_eq!(
        origin.branch("gsd-auto/p28/r28").as_deref(),
        Some(tip.trim())
    );
}

#[test]
fn what_a_run_left_in_the_git_data_stays_refused_for_the_next_run() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    let (launched, _) = launch_leaving(&fx, &other, ADD_ALTERNATES);
    assert_not_served(&fx, &origin, &launched, ALTERNATES);

    let next = launch_next_run(&fx);
    let said = stderr(&next);
    assert!(
        said.contains(&format!("{ALTERNATES} in the project is ")),
        "{said}"
    );
    assert!(
        said.contains("cannot be pushed until that is done and the run is launched again"),
        "{said}"
    );
    assert!(!said.contains("--ack-planted"), "{said}");
    let state = next_run_state(&fx);
    assert_ne!(state["push"]["outcome"], "pushed", "{state}");
    assert_eq!(origin.refs(), "");

    fs::remove_file(fx.project().join(ALTERNATES)).expect("remove");
    // Also what the first launch committed is sent: this one adds nothing.
    let nothing = COMMIT_AND_END.replace("git commit", "true");
    let again = next_run_command(&fx, &nothing).output();
    let again = again.expect("spawn driver launch");
    assert!(again.status.success(), "{}", stderr(&again));
    assert_silent_about_git_data(&again);
    let state = next_run_state(&fx);
    assert_eq!(state["push"]["outcome"], "pushed", "{state}");
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch("gsd-auto/p28/r29"), Some(tip));
}

#[test]
fn a_later_launch_needs_no_other_one_once_the_entry_is_gone() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]).join(".git");
    let work = format!("other={}\n{ADD_ALTERNATES}", other.display());
    fx.write_scenario(&paused(&leaving(&work)));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));

    fx.write_scenario(ONLY_END);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let said = stderr(&launched);
    assert!(
        said.contains("cannot be pushed until that is done"),
        "{said}"
    );
    assert!(!said.contains("launched again"), "{said}");

    fs::remove_file(fx.project().join(ALTERNATES)).expect("remove");
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn git_data_the_owner_adds_between_two_runs_is_served() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);
    let objects = other_repository(&fx, &[]).join(".git/objects");
    fs::write(
        fx.project().join(ALTERNATES),
        format!("{}\n", objects.display()),
    )
    .expect("alternates");
    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
}

#[test]
fn the_flag_does_not_accept_git_data_from_elsewhere() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let other = other_repository(&fx, &[]);
    launch_leaving(&fx, &other, ADD_ALTERNATES);
    for _ in 0..2 {
        let acked = acknowledge(&fx, RUN_ID);
        assert_eq!(acked.status.code(), Some(1), "{}", stdout(&acked));
        assert_not_served(&fx, &origin, &acked, ALTERNATES);
    }
    fs::remove_file(fx.project().join(ALTERNATES)).expect("remove");
    assert_pushed_after_the_way_out(&fx, &origin);
}

/// Make the fixture's project a clone that takes its first commits from a store beside it.
fn init_reference_clone(fx: &Fixture) -> Remote {
    let origin = Remote::new(fx, "origin.git");
    let root = fx.scratch.path();
    let store = other_repository(fx, &[]);
    git(&store, &["push", "--quiet", &origin.url(), "work"]);
    let (store, clone) = (store.display().to_string(), root.join("clone"));
    let to = clone.display().to_string();
    let url = origin.url();
    git(
        root,
        &[
            "clone",
            "--quiet",
            "-b",
            "work",
            "--reference",
            &store,
            &url,
            &to,
        ],
    );
    fs::rename(clone.join(".git"), fx.project().join(".git")).expect("move the clone");
    git(fx.project(), &["reset", "--quiet", "--hard"]);
    set_identity(fx.project());
    assert!(fx.project().join(ALTERNATES).is_file());
    origin
}

#[test]
fn a_reference_clone_is_pushed_without_a_message() {
    let fx = Fixture::new();
    let origin = init_reference_clone(&fx);
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);
    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
}

#[test]
fn an_older_record_proves_what_was_there_before() {
    let fx = Fixture::new();
    let origin = init_reference_clone(&fx);
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);
    let record = fx.state_dir().with_file_name("planted-known.json");
    let text = fs::read_to_string(&record).expect("the project's record");
    let mut known: serde_json::Value = serde_json::from_str(&text).expect("the record parses");
    let own = known.as_object_mut().expect("a map").remove("own");
    assert!(own.is_some_and(|own| own.to_string().contains(ALTERNATES)));
    fs::write(&record, known.to_string()).expect("a record without it");
    let again = run_push(&fx);
    assert!(again.status.success(), "{}", stderr(&again));
    assert_silent_about_git_data(&again);
    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);

    // Without a record and a baseline nobody can say who put it there.
    let refs = origin.refs();
    git(
        fx.project(),
        &["commit", "--quiet", "--allow-empty", "-m", "more"],
    );
    fs::remove_file(&record).expect("remove the record");
    for run in [RUN_ID, NEXT_RUN] {
        let state_dir = fx.state_dir().with_file_name(run);
        fs::remove_file(state_dir.join(planted::BASELINE_FILE)).expect("remove the baseline");
    }
    let refused = run_push(&fx);
    assert_eq!(refused.status.code(), Some(1), "{}", stdout(&refused));
    let said = stderr(&refused);
    assert!(
        said.contains(&format!("{ALTERNATES} in the project is ")),
        "{said}"
    );
    assert!(said.contains("run `git repack -a -d` first"), "{said}");
    assert_eq!(origin.refs(), refs);

    git(fx.project(), &["repack", "--quiet", "-a", "-d"]);
    fs::remove_file(fx.project().join(ALTERNATES)).expect("remove");
    assert_pushed_after_the_way_out(&fx, &origin);
}

// ---------------------------------------------------------------- across runs

/// A driver that commits once and leaves a new hook in the project's git directory.
fn leave_a_hook_scenario(fx: &Fixture) -> String {
    let hook = format!(
        "mkdir -p .git/hooks\nprintf '#!/bin/sh\\ntouch {}\\n' > .git/hooks/post-checkout\n\
         chmod +x .git/hooks/post-checkout\n",
        marker(fx).display()
    );
    COMMIT_AND_END.replace("driverctl log end", &format!("{hook}driverctl log end"))
}

fn left_hook(fx: &Fixture) -> PathBuf {
    fx.project().join(".git/hooks/post-checkout")
}

/// `driver push <run> --ack-planted`.
fn acknowledge(fx: &Fixture, run: &str) -> std::process::Output {
    let mut cmd = fx.hermetic_command();
    cmd.args(["driver", "push", ALIAS, run, "--ack-planted"]);
    cmd.output().expect("spawn driver push")
}

fn assert_next_run_pushed_with_nothing_listed(
    fx: &Fixture,
    origin: &Remote,
    launched: &std::process::Output,
) {
    let state = next_run_state(fx);
    assert_eq!(state["status"], "done", "{state}\n{}", stderr(launched));
    let listed = state.get("planted").and_then(|list| list.as_array());
    assert!(listed.is_none_or(Vec::is_empty), "{state}");
    assert_eq!(state["push"]["outcome"], "pushed", "{state}");
    assert!(origin.branch("gsd-auto/p28/r29").is_some());
    let said = stderr(launched);
    assert!(!said.contains("--ack-planted"), "{said}");
    assert!(!said.contains("planted: "), "{said}");
    assert_silent_about_git_data(launched);
}

/// What the project's record has open.
fn open_entries(fx: &Fixture) -> serde_json::Value {
    let record = fx.state_dir().with_file_name("planted-known.json");
    let text = fs::read_to_string(record).expect("the project's record");
    let record: serde_json::Value = serde_json::from_str(&text).expect("the record parses");
    record["open"].clone()
}

#[test]
fn a_run_neither_waits_for_nor_lists_what_the_run_before_it_left() {
    let hook = ".git/hooks/post-checkout";
    for is_killed in [false, true] {
        let fx = Fixture::new();
        let origin = Remote::new(&fx, "origin.git");
        init_project(&fx, &origin.url());
        let scenario = leave_a_hook_scenario(&fx);
        if is_killed {
            let wait = "touch \"$FAKE_CLAUDE_DIR/started\"\n\
                        while [ ! -f \"$FAKE_CLAUDE_DIR/release\" ]; do sleep 0.1; done\n";
            let end = "driverctl log end";
            fx.write_scenario(&scenario.replace(end, &format!("{wait}{end}")));
            let mut launcher = fx.spawn_launch(&[]);
            let started =
                launcher_support::wait_until(launcher_support::DEADLINE, || fx.scenario_started());
            launcher.kill().expect("end the launcher");
            launcher.wait().expect("reap the launcher");
            fx.release();
            assert!(started, "the launcher never reached its driver");
        } else {
            fx.write_scenario(&scenario);
            let launched = fx.launch(&[]);
            assert_pushed_past(&fx, &origin, &launched, &[&format!("created {hook}")]);
        }

        let next = launch_next_run(&fx);
        assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
        assert_eq!(open_entries(&fx), serde_json::json!([hook]), "{is_killed}");
        assert!(left_hook(&fx).exists(), "nothing was taken away");
        assert!(!marker(&fx).exists(), "the hook ran");
    }
}

#[test]
fn one_acknowledgment_settles_a_finding_for_good() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(&leave_a_hook_scenario(&fx));
    let launched = fx.launch(&[]);
    let hook = ".git/hooks/post-checkout";
    assert_pushed_past(&fx, &origin, &launched, &[&format!("created {hook}")]);
    assert_eq!(open_entries(&fx), serde_json::json!([hook]));

    let acked = acknowledge(&fx, RUN_ID);
    assert!(acked.status.success(), "{}", stderr(&acked));
    assert_eq!(lines_of(&fx.log(), "push-ack-planted").len(), 1);
    assert_eq!(open_entries(&fx), serde_json::json!([]));

    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
    assert_eq!(open_entries(&fx), serde_json::json!([]));
    assert!(left_hook(&fx).exists(), "nothing was taken away");
    assert!(!marker(&fx).exists(), "the hook ran");
}

#[test]
fn an_acknowledgment_counts_without_a_push_remote() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    git(fx.project(), &["remote", "remove", "origin"]);
    fx.write_scenario(&leave_a_hook_scenario(&fx));
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));

    let acked = acknowledge(&fx, RUN_ID);
    assert_eq!(acked.status.code(), Some(1), "{}", stdout(&acked));
    assert!(stderr(&acked).contains("no_push_remote"), "{acked:?}");
    assert_eq!(lines_of(&fx.log(), "push-ack-planted").len(), 1);

    let next = launch_next_run(&fx);
    let state = next_run_state(&fx);
    let listed = state.get("planted").and_then(|list| list.as_array());
    assert!(listed.is_none_or(Vec::is_empty), "{state}");
    assert!(!stderr(&next).contains("--ack-planted"), "{next:?}");
}

#[test]
fn what_the_owner_changes_between_two_runs_is_normal_for_the_next_one() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);

    git(fx.project(), &["config", "alias.st", "status"]);
    fs::create_dir_all(fx.project().join(".git/hooks")).expect("hooks");
    launcher_support::write_executable(
        &fx.project().join(".git/hooks"),
        "post-checkout",
        "#!/bin/sh\n",
    );
    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
}

#[test]
fn two_runs_in_a_row_push_with_nothing_listed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);
    let next = launch_next_run(&fx);
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
}

#[test]
fn a_run_is_pushed_after_the_other_run_of_the_project_ends() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let first = fx.scratch.path().join("first.sh");
    let wait = "touch \"$FAKE_CLAUDE_DIR/started\"\n\
                while [ ! -f \"$FAKE_CLAUDE_DIR/release\" ]; do sleep 0.1; done\n";
    fs::write(
        &first,
        COMMIT_AND_END.replace("driverctl log end", &format!("{wait}driverctl log end")),
    )
    .expect("scenario");
    // Its own file: the next run's scenario replaces the shared one.
    let launcher = fx
        .launch_command(RUN_ID, &[])
        .env("FAKE_CLAUDE_SCENARIO", &first)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn driver launch");
    let started =
        launcher_support::wait_until(std::time::Duration::from_secs(30), || fx.scenario_started());
    let next = started.then(|| launch_next_run(&fx));
    let sent = origin.refs();
    fx.release();
    let ended = launcher.wait_with_output().expect("the launcher ends");
    let next = next.expect("the launcher never reached its driver");

    // The one that ended while the other was at work sent nothing.
    let said = stderr(&next);
    let named = "the driver run r28 is or may be at work in the project";
    assert!(said.contains(named), "{said}");
    let again = format!("`gsd-meta-manager driver push {ALIAS} {NEXT_RUN}`");
    assert!(said.contains(&again), "{said}");
    assert!(!said.contains("--ack-planted"), "{said}");
    assert_silent_about_git_data(&next);
    assert_eq!(sent, "", "{said}");
    let state = next_run_state(&fx);
    assert_eq!(state["status"], "done", "{state}");

    assert!(ended.status.success(), "{}", stderr(&ended));
    assert_silent_about_git_data(&ended);
    let state = fx.state_json();
    assert_eq!(state["status"], "done", "{state}\n{}", stderr(&ended));
    let listed = state.get("planted").and_then(|list| list.as_array());
    assert!(listed.is_none_or(Vec::is_empty), "{state}");
    assert_eq!(state["push"]["outcome"], "pushed", "{state}");

    let mut push = fx.hermetic_command();
    let pushed = push.args(["driver", "push", ALIAS, NEXT_RUN]).output();
    let pushed = pushed.expect("spawn driver push");
    assert!(pushed.status.success(), "{}", stderr(&pushed));
    assert_next_run_pushed_with_nothing_listed(&fx, &origin, &pushed);
}

/// Replace the stand-in for `systemctl` with one that runs `answer` for `is-active`. Returns
/// the one before it.
fn answer_is_active(fx: &Fixture, answer: &str) -> String {
    let before = fs::read_to_string(fx.shims().join("systemctl")).expect("the shim");
    let shim = format!(
        "#!/bin/sh\n[ \"$1\" = --user ] && shift\ncase \"$1\" in\n\
         is-system-running) echo running;;\nis-active) {answer};;\nesac\n"
    );
    launcher_support::write_executable(&fx.shims(), "systemctl", &shim);
    before
}

/// Launch a run that commits one file. `systemctl is-active` does what `answer` says, and a
/// scope gets one second to go.
fn launch_with_scope_answer(fx: &Fixture, answer: &str) -> (std::process::Output, String) {
    fx.write_scenario(COMMIT_AND_END);
    let before = answer_is_active(fx, answer);
    let mut launch = fx.launch_command(RUN_ID, &[]);
    launch.env("GSDMM_SCOPE_STOP_SECS", "1");
    let launched = launch.output().expect("spawn driver launch");
    assert!(launched.status.success(), "{}", stderr(&launched));
    (launched, before)
}

/// Nothing was sent because of the scope `said` about. It is once systemd says that it is gone.
fn assert_pushed_once_the_scope_is_gone(answer: &str, said: &str) {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let (launched, shim) = launch_with_scope_answer(&fx, answer);
    let state = fx.state_json();
    let unit = state["connections"][0]["scope_unit"].as_str();
    let unit = unit.unwrap_or_else(|| panic!("{state}"));
    let by_hand = run_push(&fx);
    assert_eq!(by_hand.status.code(), Some(1), "{}", stdout(&by_hand));
    for push in [&launched, &by_hand] {
        let text = stderr(push);
        let refusal = text.lines().find(|line| line.contains("run_scope_up"));
        let refusal = refusal.unwrap_or_else(|| panic!("no refusal in {text}"));
        assert!(refusal.contains(&said.replace("UNIT", unit)), "{refusal}");
        let way_out = format!("`systemctl --user stop {unit}`");
        assert!(refusal.contains(&way_out), "{refusal}");
        assert!(!text.contains("--ack-planted"), "{text}");
    }
    let state = fx.state_json();
    assert_ne!(state["push"]["outcome"], "pushed", "{state}");
    assert_eq!(origin.refs(), "");
    let record = fx.state_dir().with_file_name("planted-known.json");
    let record = fs::read_to_string(record).expect("the project's record");
    let record: serde_json::Value = serde_json::from_str(&record).expect("the record parses");
    assert_eq!(record["runs"], serde_json::json!([RUN_ID]), "not compared");

    launcher_support::write_executable(&fx.shims(), "systemctl", &shim);
    assert_pushed_after_the_way_out(&fx, &origin);
}

#[test]
fn a_checkout_whose_scope_stays_up_is_not_served() {
    assert_pushed_once_the_scope_is_gone("echo active", "the scope UNIT is still up");
}

#[test]
fn a_checkout_whose_scope_cannot_be_asked_is_not_served() {
    let said = "systemd could not say whether the scope UNIT is still up";
    assert_pushed_once_the_scope_is_gone("exit 1", said);
}

#[test]
fn a_scope_that_ends_late_is_waited_for() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let asked = fx.scratch.path().join("asked");
    let answer = format!(
        "echo x >> {0}; if [ $(wc -l < {0}) -le 3 ]; then echo active; else echo inactive; fi",
        asked.display()
    );
    let (launched, _) = launch_with_scope_answer(&fx, &answer);
    let asked = fs::read_to_string(asked).expect("systemd was asked");
    assert!(asked.lines().count() > 3, "{asked}");
    let state = fx.state_json();
    let said = stderr(&launched);
    assert_eq!(state["push"]["outcome"], "pushed", "{state}\n{said}");
    assert!(origin.branch("gsd-auto/p28/r28").is_some());
    assert!(!said.contains("systemctl"), "{said}");
}

#[test]
fn a_project_record_that_cannot_be_written_is_a_warning() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let record = fx.state_dir().with_file_name("planted-known.json");
    fs::create_dir_all(record.join("x")).expect("a folder in its place");
    fx.write_scenario(COMMIT_AND_END);

    let launched = fx.launch(&[]);
    let said = stderr(&launched);
    assert!(launched.status.success(), "{said}");
    assert!(said.contains("warning: ") && said.contains("planted-known.json"));
    assert!(fx.state_dir().join(planted::BASELINE_FILE).is_file());
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch("gsd-auto/p28/r28"), Some(tip), "{said}");

    // Nor does a failure to accept anything stop a push.
    git(
        fx.project(),
        &["commit", "--quiet", "--allow-empty", "-m", "more"],
    );
    let acked = acknowledge(&fx, RUN_ID);
    let said = stderr(&acked);
    assert!(acked.status.success(), "{said}");
    assert!(said.contains("warning: the findings could not be accepted"));
    let tip = git(fx.project(), &["rev-parse", "work"]);
    assert_eq!(origin.branch("gsd-auto/p28/r28"), Some(tip), "{said}");
}

/// The project gets a stand-in for the filter of git-lfs, which makes the pointer, and git-lfs's
/// hooks and attributes. The driver adds `a.bin` and writes the files in git-lfs's layout.
/// Returns where its object is below `lfs/objects`.
fn with_a_large_file(fx: &Fixture) -> String {
    let p = fx.project();
    let filter = launcher_support::write_executable(
        fx.scratch.path(),
        "lfs-filter",
        "#!/bin/sh\nsum=$(sha256sum | cut -d' ' -f1)\n\
         printf 'version https://git-lfs.github.com/spec/v1\\noid sha256:%s\\nsize 6\\n' \"$sum\"\n",
    );
    let filter = filter.display().to_string();
    git(p, &["config", "filter.lfs.clean", &filter]);
    git(p, &["config", "filter.lfs.smudge", "cat"]);
    git(p, &["config", "filter.lfs.required", "true"]);
    git(p, &["config", "lfs.repositoryformatversion", "0"]);
    for hook in ["pre-push", "post-checkout", "post-commit", "post-merge"] {
        launcher_support::write_executable(&p.join(".git/hooks"), hook, "#!/bin/sh\nexit 0\n");
    }
    fs::write(p.join(".gitattributes"), "*.bin filter=lfs -text\n").expect("attributes");
    git(p, &["add", ".gitattributes"]);
    git(p, &["commit", "--quiet", "-m", "large files"]);
    fx.write_scenario(&working_scenario(
        "echo large > a.bin\n\
         sum=$(sha256sum a.bin | cut -d' ' -f1)\n\
         two=$(echo $sum | cut -c1-2); four=$(echo $sum | cut -c3-4)\n\
         mkdir -p .git/lfs/objects/$two/$four .git/lfs/tmp .git/lfs/logs .git/lfs/incomplete\n\
         mkdir -p .git/lfs/cache/locks/refs/heads/work\n\
         cp a.bin .git/lfs/objects/$two/$four/$sum\n\
         echo x > .git/lfs/tmp/$sum-123; echo x > .git/lfs/incomplete/$sum.part\n\
         echo '[]' > .git/lfs/cache/locks/refs/heads/work/verifiable\n\
         echo x > .git/lfs/lockcache.db; echo x > .git/lfs/logs/20260102T030405.678.log\n\
         git add a.bin",
    ));
    use sha2::{Digest, Sha256};
    let sum = Sha256::digest(b"large\n");
    let id: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}/{}/{id}", &id[..2], &id[2..4])
}

/// A push of the finished run without git-lfs is refused, and the run stays as it was.
fn assert_refused_without_git_lfs(fx: &Fixture, origin: &Remote) {
    let mut push = push_command(fx);
    push.env("PATH", fx.path_without_git_lfs());
    let pushed = push.output().expect("spawn driver push");
    let said = stderr(&pushed);
    assert_eq!(pushed.status.code(), Some(1), "{said}");
    for part in ["a.bin", "git-lfs was not found", "install it"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let log = fx.log();
    let refused = lines_of(&log, "push-refused");
    let last = refused.last().unwrap_or_else(|| panic!("{log}"));
    assert!(last.contains("reason=lfs_objects_not_sent"), "{last}");
    let state = fx.state_json();
    assert_eq!(state["status"], "done", "{state}");
    assert_eq!(origin.refs(), "");
    assert!(!origin.path.join("lfs").exists());
}

/// A finished run whose own push went nowhere, and the remote that its mirror names since. A run
/// cannot be launched on a PATH without git-lfs: the sandbox hides the folder of this fixture.
fn run_to_push(fx: &Fixture, scenario: impl Fn(&Fixture)) -> Remote {
    let origin = Remote::new(fx, "origin.git");
    init_project(fx, "file:///no/such/place.git");
    scenario(fx);
    let launched = fx.launch(&[]);
    assert!(launched.status.success(), "{}", stderr(&launched));
    let mirror = fx.state_dir().with_file_name("mirror.git");
    git(&mirror, &["config", "gsdmm.pushUrl", &origin.url()]);
    origin
}

#[test]
fn a_project_with_large_files_is_pushed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let object = with_a_large_file(&fx);
    if !host_has_git_lfs() {
        let launched = fx.launch(&[]);
        assert!(launched.status.success(), "{}", stderr(&launched));
        assert_refused_without_git_lfs(&fx, &origin);
        return;
    }
    assert_pushed_with_nothing_listed(&fx, &origin);
    let pointer = git(fx.project(), &["show", "work:a.bin"]);
    assert!(pointer.starts_with("version https://git-lfs"));
    let sent = fs::read(origin.path.join("lfs/objects").join(object));
    assert_eq!(sent.expect("the object is there"), b"large\n");
}

#[test]
fn a_push_without_git_lfs_on_the_host_is_refused_only_with_lfs_files() {
    let fx = Fixture::new();
    let origin = run_to_push(&fx, |fx| _ = with_a_large_file(fx));
    assert_refused_without_git_lfs(&fx, &origin);
    if host_has_git_lfs() {
        let pushed = run_push(&fx);
        assert!(pushed.status.success(), "{}", stderr(&pushed));
        assert!(origin.branch("gsd-auto/p28/r28").is_some());
    }

    // The output is the same with and without git-lfs, apart from the ids.
    let said = [false, true].map(|is_there| {
        let fx = Fixture::new();
        let origin = run_to_push(&fx, |fx| fx.write_scenario(COMMIT_AND_END));
        let mut push = push_command(&fx);
        if !is_there {
            push.env("PATH", fx.path_without_git_lfs());
        }
        let pushed = push.output().expect("spawn driver push");
        assert!(pushed.status.success(), "{}", stderr(&pushed));
        let tip = origin.branch("gsd-auto/p28/r28").expect("pushed");
        (
            stdout(&pushed).replace(&tip[..12], "<tip>"),
            stderr(&pushed),
        )
    });
    assert_eq!(said[0], said[1]);
    assert!(said[0].0.contains("pushed <tip>"), "{said:?}");
}

#[test]
fn a_run_that_clones_submodules_and_adds_a_worktree_is_pushed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let p = fx.project();
    let root = fx.scratch.path();
    let (_, inner) = library(root, "inner");
    let (_, first) = library(root, "first");
    let (second_path, second) = library(root, "second");
    add_submodule(&second_path, &inner, "in/ner");
    git(
        &second_path,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.in/ner.update",
            "merge",
        ],
    );
    git(&second_path, &["commit", "--quiet", "-am", "merge it"]);
    add_submodule(p, &first, "libs/first");
    add_submodule(p, &second, "libs/second");
    // Registered, and not cloned.
    git(p, &["submodule", "--quiet", "deinit", "-f", "libs/second"]);
    fs::remove_dir_all(p.join(".git/modules/libs/second")).expect("remove");
    git(p, &["submodule", "--quiet", "init", "libs/second"]);
    fx.write_scenario(&working_scenario(
        "git -c protocol.file.allow=always submodule --quiet update --recursive --init\n\
         test -f .git/modules/libs/second/modules/in/ner/HEAD\n\
         git worktree add --quiet -b side trees/side\n\
         (cd trees/side && git -c protocol.file.allow=always submodule --quiet update \\\n\
            --init --recursive --reference \"$OLDPWD/.git/modules/libs/first\")\n\
         test -f .git/worktrees/side/modules/libs/first/objects/info/alternates\n\
         test -f .git/worktrees/side/modules/libs/second/modules/in/ner/HEAD\n\
         for at in libs/first libs/second/in/ner libs/second; do\n\
           for top in . trees/side; do\n\
             echo two > $top/$at/two.txt\n\
             git -C $top/$at add two.txt\n\
             git -C $top/$at commit --quiet -m two\n\
           done\n\
         done\n\
         (cd trees/side && git commit --quiet --allow-empty -m side)\n\
         head=$(git rev-parse HEAD)\n\
         echo $head > .git/gsd-plan-head-before-01-02\n\
         echo \"$PWD/trees/side\" > .git/worktrees/side/gsd-spawn-toplevel\n\
         echo $head > .git/worktrees/side/CLAUDE_BASE\n\
         git worktree lock --reason 'an agent works here' trees/side\n\
         mkdir .git/gsd-handoff\n\
         printf . > .git/gsd-handoff/wave-failures; : > .git/gsd-handoff/install-failed\n\
         echo $head > .git/gsd-handoff/pre-merge-head\n\
         echo tests/a.rs > .git/gsd-handoff/regression-files\n\
         echo .claude/worktrees/ >> .git/info/exclude",
    ));
    assert_pushed_with_nothing_listed(&fx, &origin);
    let submodules = git(
        &p.join("trees/side"),
        &["submodule", "status", "--recursive"],
    );
    assert_eq!(submodules.lines().count(), 3, "{submodules}");
}

/// A project with a remote and its first commits, for work with real git. `format` goes to
/// `git init`.
fn project_with_history(root: &Path, format: &[&str]) -> PathBuf {
    let upstream = root.join("upstream.git");
    fs::create_dir(&upstream).expect("upstream");
    let init = [&["init", "--quiet", "-b", "work"], format].concat();
    git(&upstream, &[&init[..], &["--bare"]].concat());
    let project = root.join("project");
    fs::create_dir(&project).expect("project");
    git(&project, &init);
    set_identity(&project);
    git(&project, &["config", "rerere.enabled", "true"]);
    git(&project, &["config", "gc.auto", "0"]);
    git(&project, &["config", "maintenance.auto", "false"]);
    let url = format!("file://{}", upstream.display());
    git(&project, &["remote", "add", "origin", &url]);
    for n in 1..5 {
        commit_file(&project, "a.txt", &format!("{n}\n"));
    }
    git(&project, &["push", "--quiet", "origin", "work"]);
    project
}

fn commit_file(dir: &Path, name: &str, text: &str) {
    fs::write(dir.join(name), text).expect("file");
    git(dir, &["add", name]);
    git(dir, &["commit", "--quiet", "-m", text.trim()]);
}

/// `git` that is meant to fail, such as a merge that ends in a conflict.
fn git_fails(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_EDITOR", "true")
        .output()
        .expect("git runs");
    assert!(!out.status.success(), "git {args:?} went through");
}

/// Two branches that change the same line; `theirs` is the other one.
fn diverge(dir: &Path, theirs: &str) {
    git(dir, &["checkout", "--quiet", "-b", theirs]);
    commit_file(dir, "a.txt", &format!("{theirs}\n"));
    git(dir, &["checkout", "--quiet", "work"]);
    commit_file(dir, "a.txt", &format!("against {theirs}\n"));
}

type Step = (&'static str, fn(&Path));

/// Ordinary work, each step on what the ones before left.
const STEPS: &[Step] = &[
    ("amend", |p| {
        commit_file(p, "b.txt", "b\n");
        git(p, &["commit", "--quiet", "--amend", "-m", "b again"]);
    }),
    ("a resolved merge conflict", |p| {
        diverge(p, "merged");
        git_fails(p, &["merge", "merged"]);
        fs::write(p.join("a.txt"), "both\n").expect("file");
        git(p, &["add", "a.txt"]);
        git(p, &["commit", "--quiet", "-m", "merge it"]);
    }),
    ("a finished rebase", |p| {
        diverge(p, "rebased");
        git(p, &["checkout", "--quiet", "rebased"]);
        git_fails(p, &["rebase", "work"]);
        fs::write(p.join("a.txt"), "rebased\n").expect("file");
        git(p, &["add", "a.txt"]);
        git(p, &["-c", "core.editor=true", "rebase", "--continue"]);
        git(p, &["checkout", "--quiet", "work"]);
    }),
    ("an aborted rebase", |p| {
        diverge(p, "aborted");
        git_fails(p, &["rebase", "aborted"]);
        git(p, &["rebase", "--abort"]);
    }),
    ("cherry-pick", |p| {
        git(p, &["checkout", "--quiet", "-b", "picked"]);
        commit_file(p, "c.txt", "c\n");
        commit_file(p, "d.txt", "d\n");
        git(p, &["checkout", "--quiet", "work"]);
        git(p, &["cherry-pick", "picked~1", "picked"]);
    }),
    ("revert", |p| {
        git(p, &["revert", "--no-edit", "HEAD"]);
    }),
    ("stash", |p| {
        fs::write(p.join("a.txt"), "put away\n").expect("file");
        fs::write(p.join("new.txt"), "new\n").expect("file");
        git(p, &["stash", "push", "--quiet", "--include-untracked"]);
        git(p, &["stash", "pop", "--quiet", "--index"]);
        git(p, &["stash", "push", "--quiet", "--include-untracked"]);
    }),
    ("tags", |p| {
        git(p, &["tag", "light"]);
        git(p, &["tag", "-a", "-m", "a tag", "full"]);
    }),
    ("notes", |p| {
        git(p, &["notes", "add", "-m", "a note"]);
    }),
    ("a bisect that was reset", |p| {
        git(p, &["bisect", "start", "HEAD", "HEAD~3"]);
        git(p, &["bisect", "good"]);
        git(p, &["bisect", "reset"]);
    }),
    ("rerere", |p| {
        diverge(p, "again");
        git_fails(p, &["merge", "again"]);
        fs::write(p.join("a.txt"), "resolved\n").expect("file");
        git(p, &["add", "a.txt"]);
        git(p, &["commit", "--quiet", "-m", "resolved"]);
        git(p, &["reset", "--quiet", "--hard", "HEAD~1"]);
        git_fails(p, &["merge", "again"]);
        git(p, &["commit", "--quiet", "-am", "resolved again"]);
    }),
    ("fetch", |p| {
        git(p, &["push", "--quiet", "origin", "work:other"]);
        git(p, &["fetch", "--quiet", "--prune", "--tags", "origin"]);
    }),
    ("fetch with a depth", |p| {
        git(p, &["fetch", "--quiet", "--depth=1", "origin", "work"]);
        assert!(p.join(".git/shallow").is_file(), "it is shallow now");
    }),
    ("fetch to a greater depth", |p| {
        git(p, &["fetch", "--quiet", "--deepen=1", "origin", "work"]);
    }),
    ("fetch of the rest", |p| {
        git(p, &["fetch", "--quiet", "--unshallow", "origin"]);
        assert!(!p.join(".git/shallow").exists(), "it is complete again");
    }),
    ("gc", |p| {
        git(p, &["gc", "--quiet", "--prune=now"]);
    }),
    ("repack", |p| {
        commit_file(p, "e.txt", "e\n");
        let args = ["repack", "-a", "-d", "-q", "--write-bitmap-index"];
        git(p, &args);
        commit_file(p, "e.txt", "ee\n");
        git(p, &["repack", "-d", "-q", "--write-midx"]);
        git(p, &["multi-pack-index", "write", "--bitmap"]);
    }),
    ("repack with cruft", |p| {
        commit_file(p, "f.txt", "f\n");
        git(p, &["reset", "--quiet", "--hard", "HEAD~1"]);
        git(p, &["reflog", "expire", "--expire=now", "--all"]);
        git(p, &["repack", "-d", "-q", "--cruft"]);
    }),
    ("commit-graph", |p| {
        git(p, &["commit-graph", "write", "--reachable"]);
        commit_file(p, "f.txt", "ff\n");
        git(p, &["commit-graph", "write", "--reachable", "--split"]);
    }),
    ("maintenance", |p| {
        for task in [
            "commit-graph",
            "prefetch",
            "loose-objects",
            "incremental-repack",
            "gc",
            "pack-refs",
        ] {
            git(
                p,
                &["maintenance", "run", "--quiet", &format!("--task={task}")],
            );
        }
    }),
    ("fsck --lost-found", |p| {
        commit_file(p, "g.txt", "g\n");
        git(p, &["reset", "--quiet", "--hard", "HEAD~1"]);
        git(p, &["reflog", "expire", "--expire=now", "--all"]);
        git(p, &["fsck", "--lost-found", "--no-progress"]);
        assert!(
            p.join(".git/lost-found/commit").is_dir(),
            "something was lost"
        );
    }),
    ("a split index", |p| {
        git(p, &["update-index", "--split-index"]);
        commit_file(p, "h.txt", "h\n");
        git(p, &["update-index", "--no-split-index"]);
    }),
    ("worktree add", |p| {
        git(
            p,
            &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
        );
        commit_file(&p.join("trees/side"), "side.txt", "side\n");
    }),
    ("git subtree split", |p| {
        let programs = PathBuf::from(git(p, &["--exec-path"]));
        if !programs.join("git-subtree").is_file() {
            eprintln!("this git has no subtree command");
            return;
        }
        for dir in [p, &p.join("trees/side")] {
            fs::create_dir_all(dir.join("part")).expect("folder");
            commit_file(dir, "part/a.txt", "one\n");
            commit_file(dir, "part/a.txt", "two\n");
            git(dir, &["subtree", "split", "--prefix=part"]);
            let git_dir = PathBuf::from(git(dir, &["rev-parse", "--absolute-git-dir"]));
            assert!(git_dir.join("subtree-cache").is_dir(), "it is left behind");
        }
    }),
    ("worktree lock", |p| {
        git(p, &["worktree", "lock", "--reason", "busy", "trees/side"]);
        git(p, &["worktree", "unlock", "trees/side"]);
    }),
    ("worktree remove", |p| {
        git(p, &["worktree", "remove", "--force", "trees/side"]);
    }),
    ("worktree prune", |p| {
        git(p, &["worktree", "add", "--quiet", "--detach", "trees/lost"]);
        fs::remove_dir_all(p.join("trees/lost")).expect("remove");
        git(p, &["worktree", "prune", "--expire=now"]);
    }),
];

/// Run `steps` in `project` and compare with the state before the first after each.
fn assert_steps_list_nothing(project: &Path, steps: &[Step]) {
    let base = planted::snapshot(project);
    for (name, step) in steps {
        step(project);
        assert_eq!(all_findings(&base, project), [""; 0], "after: {name}");
    }
}

#[test]
fn ordinary_git_work_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(&fs::canonicalize(scratch.path()).expect("canonical"), &[]);
    assert_steps_list_nothing(&project, STEPS);
}

#[test]
fn ordinary_git_work_with_other_formats_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(
        &fs::canonicalize(scratch.path()).expect("canonical"),
        &["--ref-format=reftable", "--object-format=sha256"],
    );
    assert_steps_list_nothing(&project, STEPS);
}

#[test]
fn ordinary_git_work_behind_a_pointer_file_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(&fs::canonicalize(scratch.path()).expect("canonical"), &[]);
    fs::rename(project.join(".git"), project.join(".bare")).expect("move");
    fs::write(project.join(".git"), "gitdir: ./.bare\n").expect("pointer");
    let wanted = ["amend", "gc", "worktree add", "worktree remove"];
    let steps: Vec<Step> = STEPS
        .iter()
        .filter(|(name, _)| wanted.contains(name))
        .copied()
        .collect();
    assert_eq!(steps.len(), wanted.len());
    assert_steps_list_nothing(&project, &steps);
    // What is not plain data is found there as well.
    let base = planted::snapshot(&project);
    fs::write(project.join(".bare/hooks/post-commit"), "#!/bin/sh\n").expect("hook");
    assert_eq!(
        git_findings(&base, &project),
        ["created .git/hooks/post-commit"]
    );
}

#[test]
fn work_that_was_not_finished_is_listed() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(&fs::canonicalize(scratch.path()).expect("canonical"), &[]);
    let base = planted::snapshot(&project);
    git(&project, &["bisect", "start", "HEAD", "HEAD~3"]);
    let found = git_findings(&base, &project);
    assert!(
        found.contains(&"created .git/BISECT_LOG".to_owned()),
        "{found:?}"
    );
    git(&project, &["bisect", "reset"]);
    assert_eq!(all_findings(&base, &project), [""; 0]);
    diverge(&project, "theirs");
    git_fails(&project, &["rebase", "theirs"]);
    let found = git_findings(&base, &project);
    assert!(
        found.contains(&"created .git/rebase-merge".to_owned()),
        "{found:?}"
    );
}

#[test]
fn a_worktree_that_was_moved_lists_nothing_git_could_act_on() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(&fs::canonicalize(scratch.path()).expect("canonical"), &[]);
    git(
        &project,
        &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
    );
    let base = planted::snapshot(&project);
    git(&project, &["worktree", "move", "trees/side", "trees/moved"]);
    let moved = project.join("trees/moved");
    commit_file(&moved, "side.txt", "side\n");
    assert_eq!(all_findings(&base, &project), ["removed trees/side/.git"]);
    assert_eq!(git_findings(&base, &project), [""; 0]);
    // The git directory names a file that is gone, and another one leads to it.
    fs::create_dir(project.join("trees/copy")).expect("folder");
    fs::copy(moved.join(".git"), project.join("trees/copy/.git")).expect("copy");
    fs::remove_file(moved.join(".git")).expect("remove");
    assert_eq!(
        git_findings(&base, &project),
        ["worktree-pointer .git/worktrees/side/gitdir"]
    );
}

#[test]
fn a_sparse_worktree_of_a_project_with_config_per_worktree_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let project = project_with_history(&fs::canonicalize(scratch.path()).expect("canonical"), &[]);
    git(&project, &["sparse-checkout", "set", "docs"]);
    assert!(project.join(".git/config.worktree").is_file());
    let steps: &[Step] = &[("worktree add", |p| {
        git(
            p,
            &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
        );
        assert!(p.join(".git/worktrees/side/config.worktree").is_file());
    })];
    assert_steps_list_nothing(&project, steps);
}

/// Run `work` in a sandbox's terms: what it writes into the project's own config is not
/// there afterwards.
fn keeping_the_config(project: &Path, work: impl Fn()) {
    let config = project.join(".git/config");
    let before = fs::read(&config).expect("config");
    work();
    fs::write(&config, before).expect("config");
}

#[test]
fn work_with_submodules_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let root = fs::canonicalize(scratch.path()).expect("canonical");
    let project = project_with_history(&root, &[]);
    let (_, url) = library(&root, "library");
    for at in ["libs/one", "libs/two", "three"] {
        add_submodule(&project, &url, at);
    }
    git(&project, &["config", "test.url", &url]);
    let steps: &[Step] = &[
        ("submodule update in a new worktree", |p| {
            git(
                p,
                &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
            );
            let side = p.join("trees/side");
            git_with_files(&side, &["submodule", "--quiet", "update", "--init"]);
        }),
        ("a new submodule in the worktree", |p| {
            let url = git(p, &["config", "test.url"]);
            let side = p.join("trees/side");
            keeping_the_config(p, || {
                git_with_files(&side, &["submodule", "--quiet", "add", &url, "new/four"]);
            });
            git(&side, &["commit", "--quiet", "-m", "a fourth"]);
        }),
        ("git rm of a submodule", |p| {
            let side = p.join("trees/side");
            git(&side, &["rm", "--quiet", "three"]);
            git(&side, &["commit", "--quiet", "-m", "without it"]);
            assert!(p.join(".git/worktrees/side/modules/three/config").is_file());
            assert!(!side.join("three").exists());
        }),
        ("deinit of a submodule", |p| {
            let side = p.join("trees/side");
            keeping_the_config(p, || {
                git(&side, &["submodule", "--quiet", "deinit", "-f", "libs/two"]);
            });
            assert!(!side.join("libs/two/.git").exists());
        }),
    ];
    assert_steps_list_nothing(&project, steps);

    // The pointer of a submodule the project had is gone: listed, and no reason to stop.
    let base = planted::snapshot(&project);
    git(&project, &["rm", "--quiet", "libs/one"]);
    git(&project, &["commit", "--quiet", "-m", "without it"]);
    assert!(project.join(".git/modules/libs/one/config").is_file());
    assert_eq!(all_findings(&base, &project), ["removed libs/one/.git"]);
    assert_eq!(git_findings(&base, &project), [""; 0]);
}

#[test]
fn a_submodule_the_project_itself_keeps_lists_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let root = fs::canonicalize(scratch.path()).expect("canonical");
    let project = project_with_history(&root, &[]);
    let (library_path, _) = library(&root, "library");
    git(&project, &["init", "--quiet", "--bare", "kept/lib.git"]);
    let url = project.join("kept/lib.git").display().to_string();
    git(&library_path, &["push", "--quiet", &url, "main"]);
    git(
        &project.join("kept/lib.git"),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    add_submodule(&project, &url, "libs/one");
    let steps: &[Step] = &[("submodule update in a new worktree", |p| {
        git(
            p,
            &["worktree", "add", "--quiet", "-b", "side", "trees/side"],
        );
        let side = p.join("trees/side");
        git_with_files(&side, &["submodule", "--quiet", "update", "--init"]);
        let url = git(&side.join("libs/one"), &["config", "remote.origin.url"]);
        assert_eq!(Path::new(&url), p.join("kept/lib.git"));
    })];
    let base = planted::snapshot(&project);
    assert_steps_list_nothing(&project, steps);
    // An address the project does not have.
    let other = project.join("kept").display().to_string();
    git(
        &project.join("trees/side/libs/one"),
        &["config", "remote.origin.url", &other],
    );
    assert_eq!(
        git_findings(&base, &project),
        ["git-config-key:remote.origin.url .git/worktrees/side/modules/libs/one/config"]
    );
}

// ---------------------------------------------------------------- repositories in the project

/// `COMMIT_AND_END` with `work` after its commit.
fn leaving(work: &str) -> String {
    COMMIT_AND_END.replace("driverctl log end", &format!("{work}\ndriverctl log end"))
}

/// Shell that lays the folder `at` out as a repository.
fn lay_out(at: &str) -> String {
    format!(
        "mkdir -p {at}/objects {at}/refs\nprintf 'ref: refs/heads/main\\n' > {at}/HEAD\n\
         printf '[core]\\n\\tbare = false\\n' > {at}/config"
    )
}

/// Bare repositories with a commit, as tracked files of the repository `dir`.
fn track_fixtures(fx: &Fixture, dir: &Path, places: &[&str]) {
    let source = fx.scratch.path().join("fixture-source");
    if !source.exists() {
        fs::create_dir(&source).expect("source");
        git(&source, &["init", "--quiet", "-b", "main"]);
        set_identity(&source);
        commit_file(&source, "x.txt", "x\n");
    }
    for at in places {
        // Without the sample hooks, in which the credential scan finds something.
        git(dir, &["init", "--quiet", "--bare", "--template=", at]);
        let url = dir.join(at).display().to_string();
        git(&source, &["push", "--quiet", &url, "main"]);
        git(dir, &["add", at]);
    }
    git(dir, &["commit", "--quiet", "-m", "fixtures"]);
}

/// A project with a remote and tracked files in `docs`.
fn project_with_docs() -> (Fixture, Remote) {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    fs::create_dir(fx.project().join("docs")).expect("docs");
    commit_file(fx.project(), "docs/a.txt", "a\n");
    (fx, origin)
}

#[test]
fn a_run_that_leaves_a_repository_is_pushed_and_names_it() {
    for (what, work, named) in [
        ("a tracked folder", lay_out("docs"), "nested-git docs"),
        (
            "a new bare repository",
            "git init --quiet --bare tests/new.git".to_owned(),
            "nested-git tests/new.git",
        ),
    ] {
        let (fx, origin) = project_with_docs();
        fx.write_scenario(&leaving(&work));
        let launched = fx.launch(&[]);
        assert!(launched.status.success(), "{what}: {}", stderr(&launched));
        assert_pushed_past(&fx, &origin, &launched, &[named]);
        let state = fx.state_json();
        assert!(state["planted"].to_string().contains(named), "{state}");
        let next = launch_next_run(&fx);
        assert_next_run_pushed_with_nothing_listed(&fx, &origin, &next);
    }
}

/// A one-off run in the fixture's project that commits one file, does `work` after that and
/// reports. Returns its id.
fn one_off(fx: &Fixture, work: &str) -> String {
    // A landing asks for a clean checkout, and the fixture's plan is not tracked.
    fs::write(
        fx.project().join(".git/info/exclude"),
        "/.planning/\n/.claude/\n",
    )
    .expect("exclude");
    fx.write_scenario(&format!(
        "set -e\necho one >> one-off.txt\n\
         G='git -c user.name=t -c user.email=t@example.invalid'\n\
         $G add one-off.txt\n$G commit --quiet -m 'one-off work'\n{work}\n\
         gsd-meta-manager taskctl report --status done --headline Done --changed 'a file' \
         --verified 'true: ok'\n\
         printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\"}}'\n"
    ));
    let task = |args: &[&str]| {
        let mut cmd = fx.hermetic_command();
        cmd.env("GSDMM_ONEOFF_IDLE_SETTLE_SECS", "1");
        cmd.arg("task").args(args);
        cmd.output().expect("spawn task")
    };
    let ran = task(&["run", ALIAS, "--text", "one file", "--foreground"]);
    assert!(ran.status.success(), "{ran:?}");
    let status = task(&["status", ALIAS, "--json"]);
    let status: serde_json::Value =
        serde_json::from_slice(&status.stdout).expect("status --json parses");
    assert_eq!(status["record"]["outcome"]["kind"], "finished", "{status}");
    status["record"]["run_id"]
        .as_str()
        .expect("a run id")
        .to_owned()
}

fn land(fx: &Fixture, id: &str) -> std::process::Output {
    let mut cmd = fx.hermetic_command();
    cmd.args(["task", "land", "merge", ALIAS, id]);
    cmd.output().expect("spawn task land")
}

#[test]
fn a_hook_a_driver_run_left_runs_at_no_landing_until_it_is_accepted() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let hook = marking_program(&fx, "post-merge", "");
    fx.write_scenario(&leaving(&format!(
        "mkdir -p .git/hooks\ncp {} .git/hooks/post-merge",
        hook.display()
    )));
    let launched = fx.launch(&[]);
    let left = ["created .git/hooks/post-merge"];
    assert_pushed_past(&fx, &origin, &launched, &left);

    let how = "driver push <alias> <run-id> --ack-planted";
    let landed = land(&fx, &one_off(&fx, "true"));
    assert!(landed.status.success(), "{}", stderr(&landed));
    let said = stdout(&landed) + &stderr(&landed);
    assert!(said.contains("did not run: post-merge"), "{said}");
    assert!(said.contains(how), "{said}");
    assert_eq!(marks_left(&fx), [""; 0]);

    let acked = acknowledge(&fx, RUN_ID);
    assert!(acked.status.success(), "{}", stderr(&acked));
    let landed = land(&fx, &one_off(&fx, "true"));
    assert!(landed.status.success(), "{}", stderr(&landed));
    let said = stdout(&landed) + &stderr(&landed);
    assert!(!said.contains("did not run"), "{said}");
    assert_eq!(marks_left(&fx), ["post-merge"]);
}

#[test]
fn a_project_with_repositories_as_test_fixtures_is_pushed_and_landed() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    track_fixtures(
        &fx,
        fx.project(),
        &["tests/fixtures/one.git", "tests/fixtures/deep/two"],
    );
    fx.write_scenario(COMMIT_AND_END);
    assert_pushed_with_nothing_listed(&fx, &origin);

    // Without the baseline, one more commit.
    fs::remove_file(fx.state_dir().join(planted::BASELINE_FILE)).expect("a baseline was written");
    commit_file(fx.project(), "more.txt", "more\n");
    let push = run_push(&fx);
    assert!(push.status.success(), "{}", stderr(&push));
    assert_eq!(
        origin.branch("gsd-auto/p28/r28"),
        Some(git(fx.project(), &["rev-parse", "work"]))
    );

    let id = one_off(&fx, "git -C tests/fixtures/one.git log --oneline main");
    let landed = land(&fx, &id);
    assert!(landed.status.success(), "{}", stderr(&landed));
    assert!(!stderr(&landed).contains("planted"), "{}", stderr(&landed));
    assert!(fx.project().join("one-off.txt").is_file());
}

#[test]
fn a_new_worktree_of_a_project_with_fixtures_lists_nothing() {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let p = fx.project();
    let (library_path, url) = library(fx.scratch.path(), "library");
    track_fixtures(&fx, &library_path, &["fixtures/three.git"]);
    add_submodule(p, &url, "libs/one");
    track_fixtures(
        &fx,
        p,
        &["tests/fixtures/one.git", "tests/fixtures/deep/two"],
    );
    fx.write_scenario(&leaving(
        "git worktree add --quiet -b side trees/side\n\
         (cd trees/side && git -c protocol.file.allow=always submodule --quiet update --init)\n\
         git -C trees/side/tests/fixtures/one.git log --oneline main",
    ));
    assert_pushed_with_nothing_listed(&fx, &origin);
    for at in [
        "tests/fixtures/one.git",
        "tests/fixtures/deep/two",
        "libs/one/fixtures/three.git",
    ] {
        let is_there = |top: &Path| top.join(at).join("HEAD").is_file();
        assert!(is_there(p) && is_there(&p.join("trees/side")), "{at}");
    }
}

// ---------------------------------------------------------------- a project inside another one

/// Register the project at `path`, a canonical path, under `alias`.
fn register(fx: &Fixture, alias: &str, path: &Path) {
    let text = fs::read_to_string(fx.registry()).expect("registry");
    let mut registry: serde_json::Value = serde_json::from_str(&text).expect("json");
    registry["projects"][alias] =
        serde_json::json!({"path": path, "added": "2026-01-01T00:00:00Z"});
    fs::write(fx.registry(), registry.to_string()).expect("registry");
}

/// The launch of the driver run `run` of the project `alias` at `project`, not yet run.
fn launch_in(fx: &Fixture, alias: &str, project: &Path, run: &str) -> Command {
    let dir = project.join(".planning/meta-manager/drivers").join(run);
    fs::create_dir_all(&dir).expect("run dir");
    fs::write(dir.join("DIRECTION.md"), launcher_support::BODY).expect("DIRECTION.md");
    fx.launch_command_for(alias, run, &[])
}

/// A driver run that does what `scenario` says, to its end. Returns what was said.
fn drive_in(fx: &Fixture, alias: &str, project: &Path, run: &str, scenario: &str) -> String {
    fx.write_scenario(scenario);
    let mut launch = launch_in(fx, alias, project, run);
    let launched = launch.output().expect("spawn driver launch");
    let said = stdout(&launched) + &stderr(&launched);
    assert!(launched.status.success(), "{said}");
    said
}

/// The command `args`, whether it succeeded and what it said.
fn command(fx: &Fixture, args: &[&str]) -> (bool, String) {
    let mut cmd = fx.hermetic_command();
    cmd.env("GSDMM_ONEOFF_IDLE_SETTLE_SECS", "1").args(args);
    let out = cmd.output().expect("spawn the command");
    (out.status.success(), stdout(&out) + &stderr(&out))
}

/// A one-off run of `alias` that commits a line in `file`. Returns its id when the project has
/// its branch, and what was said.
fn one_off_of(fx: &Fixture, alias: &str, file: &str) -> (Option<String>, String) {
    let scenario = fx.scratch.path().join(format!("one-off-{alias}.sh"));
    let work = format!(
        "set -e\necho one >> {file}\nG='git -c user.name=t -c user.email=t@example.invalid'\n\
         $G add {file}\n$G commit --quiet -m 'one-off work'\n\
         gsd-meta-manager taskctl report --status done --headline Done --changed 'a file' \
         --verified 'true: ok'\n\
         printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\"}}'\n"
    );
    fs::write(&scenario, work).expect("scenario");
    let mut run = fx.hermetic_command();
    // Its own file: a driver may still be reading the shared one.
    run.env("FAKE_CLAUDE_SCENARIO", &scenario)
        .env("GSDMM_ONEOFF_IDLE_SETTLE_SECS", "1")
        .args(["task", "run", alias, "--text", "one file", "--foreground"]);
    let ran = run.output().expect("spawn task run");
    let said = stdout(&ran) + &stderr(&ran);
    let mut status = fx.hermetic_command();
    status.args(["task", "status", alias, "--json"]);
    let status = status.output().expect("spawn task status");
    let status: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap_or_default();
    let record = &status["record"];
    let id = record["run_id"].as_str().map(str::to_owned);
    (id.filter(|_| record["tracked_branch"].is_string()), said)
}

/// A one-off run of `alias` whose branch the project has, without a word about git data.
fn served_one_off(fx: &Fixture, alias: &str, file: &str) -> String {
    let (id, said) = one_off_of(fx, alias, file);
    assert!(!said.contains("git data"), "{alias}: {said}");
    id.unwrap_or_else(|| panic!("{alias}: {said}"))
}

/// The fixture's project, by its canonical path, that ignores its own runs and what `ignored` says.
fn project_around(ignored: &str) -> (Fixture, PathBuf) {
    let fx = Fixture::new();
    let origin = Remote::new(&fx, "origin.git");
    init_project(&fx, &origin.url());
    let p = fs::canonicalize(fx.project()).expect("project");
    let text = format!("/.planning/\n/.claude/\n{ignored}\n");
    commit_file(&p, ".gitignore", &text);
    (fx, p)
}

/// Give the repository `inner` the remote `<alias>.git` and what a landing needs, and register
/// it.
fn make_inner_project(fx: &Fixture, alias: &str, inner: &Path) -> Remote {
    let remote = Remote::new(fx, &format!("{alias}.git"));
    git(inner, &["config", "remote.origin.url", &remote.url()]);
    set_identity(inner);
    let exclude = inner.join(".git/info/exclude");
    fs::write(exclude, "/.planning/\n").expect("exclude");
    register(fx, alias, inner);
    remote
}

/// A project with a repository of its own in the folder `nested`, which is the project `n` with
/// a remote of its own.
fn with_an_inner_project() -> (Fixture, Remote, PathBuf, PathBuf) {
    let (fx, p) = project_around("/nested/");
    let n = p.join("nested");
    fs::create_dir(&n).expect("nested");
    git(&n, &["init", "--quiet", "-b", "work"]);
    set_identity(&n);
    commit_file(&n, "n.txt", "n\n");
    let remote = make_inner_project(&fx, "n", &n);
    (fx, remote, p, n)
}

fn refs_of(dir: &Path) -> String {
    git(dir, &["for-each-ref", "--format=%(refname) %(objectname)"])
}

/// A one-off run of `alias` is not taken into the project because of its git data. `other`
/// keeps the refs `before`.
fn assert_inner_one_off_refused(fx: &Fixture, alias: &str, other: &Path, before: &str) -> String {
    let (tracked, said) = one_off_of(fx, alias, "x.txt");
    assert_eq!(refs_of(other), before, "{said}");
    assert!(said.contains("its git data is not its own"), "{said}");
    assert!(!said.contains("--ack-planted"), "{said}");
    assert_eq!(tracked, None, "{said}");
    said
}

/// Shell that makes the refs and objects of the repository `at` those of `other` as well.
fn lead_to(other: &Path, at: &str) -> String {
    format!(
        "ln -s {0}/.git/refs/heads {at}/refs/heads/gsd-oneoff\n\
         echo {0}/.git/objects > {at}/objects/info/alternates",
        other.display()
    )
}

#[test]
fn what_a_run_leaves_in_an_inner_project_is_refused_there_and_no_flag_accepts_it() {
    for had_a_run in [false, true] {
        let (fx, _remote, p, n) = with_an_inner_project();
        if had_a_run {
            drive_in(&fx, "n", &n, "n0", COMMIT_AND_END);
        }
        let other = other_repository(&fx, &[]);
        let before = refs_of(&other);
        let work = lead_to(&other, "nested/.git");
        drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
        assert_inner_one_off_refused(&fx, "n", &other, &before);
        for _ in 0..2 {
            let acked = acknowledge(&fx, "a1");
            assert!(acked.status.success(), "{}", stderr(&acked));
            assert_inner_one_off_refused(&fx, "n", &other, &before);
        }
        let git_dir = n.join(".git");
        fs::remove_file(git_dir.join("refs/heads/gsd-oneoff")).expect("remove");
        fs::remove_file(git_dir.join("objects/info/alternates")).expect("remove");
        served_one_off(&fx, "n", "y.txt");
    }
}

#[test]
fn an_inner_project_registered_after_the_run_is_refused_the_same_way() {
    let (fx, p) = project_around("/nested/");
    let n = p.join("nested");
    fs::create_dir(&n).expect("nested");
    git(&n, &["init", "--quiet", "-b", "work"]);
    set_identity(&n);
    commit_file(&n, "n.txt", "n\n");
    let other = other_repository(&fx, &[]);
    let before = refs_of(&other);
    let work = lead_to(&other, "nested/.git");
    drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
    make_inner_project(&fx, "n", &n);
    assert_inner_one_off_refused(&fx, "n", &other, &before);
}

#[test]
fn what_a_run_leaves_in_an_inner_project_is_not_pushed_from_there() {
    let (fx, remote, p, _) = with_an_inner_project();
    let other = other_repository(&fx, &[]);
    let id = served_one_off(&fx, "n", "x.txt");
    let work = format!(
        "o={}/.git\necho $o/objects > nested/.git/objects/info/alternates\n\
         ln -sf $o/refs/heads/work nested/.git/refs/heads/gsd-oneoff/{id}",
        other.display()
    );
    drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
    let (is_pushed, said) = command(&fx, &["task", "land", "push", "n", &id]);
    assert!(!is_pushed, "{said}");
    assert!(said.contains("its git data is not its own"), "{said}");
    assert_eq!(remote.refs(), "", "{said}");
}

#[test]
fn what_two_runs_leave_in_an_inner_project_is_not_pushed() {
    let (fx, remote, p, n) = with_an_inner_project();
    let other = other_repository(&fx, &[]);
    let work = format!(
        "o={}/.git\necho $o/objects > nested/.git/objects/info/alternates\n\
         ln -s $o/refs/heads/work nested/.git/refs/heads/old",
        other.display()
    );
    drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
    let inner = leaving("echo 'ref: refs/heads/old' > .git/refs/heads/work");
    let said = drive_in(&fx, "n", &n, "n1", &inner);
    assert!(said.contains("its git data is not its own"), "{said}");
    assert_eq!(remote.refs(), "", "{said}");
}

#[test]
fn what_a_run_leaves_is_refused_in_an_inner_project_that_is_a_worktree() {
    let (fx, p) = project_around("");
    let w = p.join(".claude/worktrees/w");
    let at = w.display().to_string();
    git(&p, &["worktree", "add", "--quiet", "-b", "wb", &at]);
    register(&fx, "w", &w);
    let other = other_repository(&fx, &[]);
    let before = refs_of(&other);
    drive_in(&fx, ALIAS, &p, "a1", &leaving(&lead_to(&other, ".git")));
    assert_inner_one_off_refused(&fx, "w", &other, &before);
}

#[test]
fn a_pointer_in_place_of_the_git_directory_of_an_inner_project_is_refused() {
    for to in ["other", "moved"] {
        let (fx, _remote, p, _) = with_an_inner_project();
        let other = other_repository(&fx, &[]);
        let before = refs_of(&other);
        let named = match to {
            "other" => other.join(".git").display().to_string(),
            _ => "../store".to_owned(),
        };
        let work = format!("mv nested/.git store\necho 'gitdir: {named}' > nested/.git");
        drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
        assert_inner_one_off_refused(&fx, "n", &other, &before);
        let acked = acknowledge(&fx, "a1");
        assert!(acked.status.success(), "{}", stderr(&acked));
        assert_inner_one_off_refused(&fx, "n", &other, &before);
    }
}

#[test]
fn a_link_where_the_worktree_directory_of_an_inner_project_was_is_refused() {
    for is_inside in [true, false] {
        let (fx, p) = project_around("");
        let scratch = fs::canonicalize(fx.scratch.path()).expect("scratch");
        let w = if is_inside { &p } else { &scratch }.join("trees/w");
        let at = w.display().to_string();
        git(&p, &["worktree", "add", "--quiet", "-b", "wb", &at]);
        fs::write(p.join(".git/info/exclude"), "/.planning/\n/trees/\n").expect("exclude");
        register(&fx, "w", &w);
        let other = other_repository(&fx, &[]);
        let theirs = scratch.join("theirs").display().to_string();
        git(&other, &["worktree", "add", "--quiet", "-b", "x", &theirs]);
        let before = refs_of(&other);
        let work = format!(
            "mv .git/worktrees/w kept\nln -s {}/.git/worktrees/theirs .git/worktrees/w",
            other.display()
        );
        drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
        let said = assert_inner_one_off_refused(&fx, "w", &other, &before);
        assert!(said.contains(".git/worktrees/w is a link to "), "{said}");

        let dir = p.join(".git/worktrees/w");
        fs::remove_file(&dir).expect("remove the link");
        fs::rename(p.join("kept"), &dir).expect("put it back");
        served_one_off(&fx, "w", "y.txt");
    }
}

#[test]
fn a_moved_submodule_project_is_known_by_its_git_directory() {
    let fx = Fixture::new();
    let scratch = fs::canonicalize(fx.scratch.path()).expect("scratch");
    let (before, after) = (scratch.join("super"), scratch.join("moved"));
    fs::create_dir(&before).expect("superproject");
    git(&before, &["init", "--quiet", "-b", "work"]);
    set_identity(&before);
    for name in ["lib", "two"] {
        let (_, url) = library(&scratch, &format!("{name}-source"));
        add_submodule(&before, &url, name);
        set_identity(&before.join(name));
    }
    let exclude = before.join(".git/modules/lib/info/exclude");
    fs::write(exclude, "/.planning/\n").expect("exclude");
    register(&fx, "s", &before.join("lib"));
    fx.write_scenario(COMMIT_AND_END);
    let mut launch = launch_in(&fx, "s", &before.join("lib"), "s1");
    let launched = launch.arg("--unsandboxed").output();
    let launched = launched.expect("spawn driver launch");
    assert!(launched.status.success(), "{}", stderr(&launched));

    fs::rename(&before, &after).expect("move");
    register(&fx, "s", &after.join("lib"));
    served_one_off(&fx, "s", "x.txt");

    let two = after.join("two");
    let refs = refs_of(&two);
    fs::write(after.join("lib/.git"), "gitdir: ../.git/modules/two\n").expect("pointer");
    let said = assert_inner_one_off_refused(&fx, "s", &two, &refs);
    let named = "is the name of another git directory";
    assert!(said.contains(named), "{said}");
}

/// A driver that waits after its commit until the test lets it go on.
fn waiting() -> String {
    leaving(
        "touch \"$FAKE_CLAUDE_DIR/started\"\n\
         while [ ! -f \"$FAKE_CLAUDE_DIR/release\" ]; do sleep 0.1; done",
    )
}

/// Do `work` while the driver run `a1` of the project at `p` is at work, and let that end.
fn while_a_run_works<T>(fx: &Fixture, p: &Path, work: impl FnOnce() -> T) -> T {
    while_a_run_does(fx, p, &waiting(), work)
}

/// [`while_a_run_works`] with a driver that does what `doing` says, which waits as [`waiting`]
/// does.
fn while_a_run_does<T>(fx: &Fixture, p: &Path, doing: &str, work: impl FnOnce() -> T) -> T {
    let scenario = fx.scratch.path().join("waiting.sh");
    fs::write(&scenario, doing).expect("scenario");
    let mut launcher = launch_in(fx, ALIAS, p, "a1")
        // Its own file: the runs beside it replace the shared one.
        .env("FAKE_CLAUDE_SCENARIO", &scenario)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn driver launch");
    fx.wait_for_driver(&mut launcher);
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    fx.release();
    let ended = launcher.wait_with_output().expect("the launcher ends");
    let done = done.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    assert!(ended.status.success(), "{}", stderr(&ended));
    done
}

#[test]
fn a_push_of_an_inner_project_waits_for_the_run_around_it() {
    let (fx, remote, p, n) = with_an_inner_project();
    let said = while_a_run_works(&fx, &p, || {
        let said = drive_in(&fx, "n", &n, "n1", COMMIT_AND_END);
        assert_eq!(remote.refs(), "", "{said}");
        said
    });
    let named = format!(
        "the driver run a1 of {} is or may be at work in the project",
        p.display()
    );
    assert!(said.contains(&named), "{said}");
    assert!(!said.contains("git data"), "{said}");
    let again = ["driver", "push", "n", "n1"];
    let command_again = format!("`gsd-meta-manager {}`", again.join(" "));
    assert!(said.contains(&command_again), "{said}");

    let (is_pushed, said) = command(&fx, &again);
    assert!(is_pushed, "{said}");
    assert!(!said.contains("git data"), "{said}");
    let tip = git(&n, &["rev-parse", "work"]);
    assert_eq!(remote.branch("gsd-auto/n/n1"), Some(tip), "{said}");
}

#[test]
fn a_run_that_moved_its_folder_away_is_waited_for() {
    let (fx, remote, p, n) = with_an_inner_project();
    let folder = ".planning/meta-manager";
    let doing = waiting()
        .replace("touch \"", &format!("mv {folder} .planning/kept\ntouch \""))
        .replace(
            "driverctl log end",
            &format!("mv .planning/kept {folder}\ndriverctl log end"),
        );
    let said = while_a_run_does(&fx, &p, &doing, || {
        assert!(!p.join(folder).exists(), "the run moved it away");
        let said = drive_in(&fx, "n", &n, "n1", COMMIT_AND_END);
        assert_eq!(remote.refs(), "", "{said}");
        said
    });
    let named = format!("the driver run a1 of {} is or may be at work", p.display());
    assert!(said.contains(&named), "{said}");
    let (is_pushed, said) = command(&fx, &["driver", "push", "n", "n1"]);
    assert!(is_pushed, "{said}");
}

#[test]
fn a_hook_left_in_an_inner_project_does_not_start_at_its_landing_until_it_is_accepted() {
    let (fx, _remote, p, _) = with_an_inner_project();
    let hook = marking_program(&fx, "post-merge", "");
    let work = format!(
        "mkdir -p nested/.git/hooks\ncp {} nested/.git/hooks/post-merge",
        hook.display()
    );
    drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
    let id = served_one_off(&fx, "n", "x.txt");
    let (is_landed, said) = command(&fx, &["task", "land", "merge", "n", &id]);
    assert!(is_landed, "{said}");
    assert!(said.contains("did not run: post-merge"), "{said}");
    let how = "driver push <alias> <run-id> --ack-planted";
    assert!(said.contains(how), "{said}");
    assert_eq!(marks_left(&fx), [""; 0]);

    let acked = acknowledge(&fx, "a1");
    assert!(acked.status.success(), "{}", stderr(&acked));
    let id = served_one_off(&fx, "n", "y.txt");
    let (is_landed, said) = command(&fx, &["task", "land", "merge", "n", &id]);
    assert!(is_landed, "{said}");
    assert!(!said.contains("did not run"), "{said}");
    assert_eq!(marks_left(&fx), ["post-merge"]);
}

/// The project `alias` starts a one-off run that is pushed and one that is merged, without a
/// word about git data.
fn assert_inner_project_is_served(fx: &Fixture, alias: &str) {
    for how in ["push", "merge"] {
        let id = served_one_off(fx, alias, &format!("{how}.txt"));
        let (is_done, said) = command(fx, &["task", "land", how, alias, &id]);
        assert!(is_done, "{alias} {how}: {said}");
        assert!(!said.contains("git data"), "{alias} {how}: {said}");
        assert!(!said.contains("did not run"), "{alias} {how}: {said}");
    }
}

/// [`with_an_inner_project`] whose repository in `nested` takes its first commits from a store
/// outside.
fn with_an_inner_reference_clone() -> (Fixture, Remote, PathBuf, PathBuf) {
    let (fx, p) = project_around("/nested/");
    let store = other_repository(&fx, &[]);
    let remote = Remote::new(&fx, "n.git");
    git(&store, &["push", "--quiet", &remote.url(), "work"]);
    let store = store.display().to_string();
    let clone = ["clone", "--quiet", "-b", "work", "--reference", &store];
    git(&p, &[&clone[..], &[&remote.url(), "nested"]].concat());
    let n = p.join("nested");
    assert!(n.join(ALTERNATES).is_file());
    let remote = make_inner_project(&fx, "n", &n);
    (fx, remote, p, n)
}

/// Add the worktree `at` of the project at `p` and register it as `w`.
fn with_an_inner_worktree(fx: &Fixture, p: &Path, at: &str) {
    git(p, &["worktree", "add", "--quiet", "-b", "wb", at]);
    register(fx, "w", &p.join(at));
}

#[test]
fn ordinary_inner_projects_are_served_after_a_run_around_them() {
    let (fx, _remote, p, _) = with_an_inner_reference_clone();
    with_an_inner_worktree(&fx, &p, ".claude/worktrees/w");
    let work = working_scenario(
        "git push --quiet origin work\ngit fetch --quiet origin\ngit branch topic\n\
         git gc --quiet\necho more >> nested/more.txt\ngit -C nested add more.txt\n\
         git -C nested commit --quiet -m more\ngit -C nested gc --quiet",
    );
    let said = drive_in(&fx, ALIAS, &p, "a1", &work);
    assert!(!said.contains("git data"), "{said}");
    for alias in ["n", "w"] {
        assert_inner_project_is_served(&fx, alias);
    }
}

#[test]
fn an_inner_project_is_served_while_a_run_around_it_works() {
    let (fx, _remote, p, _) = with_an_inner_reference_clone();
    while_a_run_works(&fx, &p, || {
        let id = served_one_off(&fx, "n", "x.txt");
        let (is_landed, said) = command(&fx, &["task", "land", "merge", "n", &id]);
        assert!(is_landed, "{said}");
        assert!(!said.contains("git data"), "{said}");
    });
}

#[test]
fn an_inner_project_that_a_run_made_is_served_and_so_is_what_the_owner_adds() {
    let (fx, _remote, p, n) = with_an_inner_project();
    let library = Remote::new(&fx, "library.git");
    git(&n, &["push", "--quiet", &library.url(), "work"]);
    fs::write(p.join(".git/info/exclude"), "/trees/\n/made/\n").expect("exclude");
    let work = format!(
        "git worktree add --quiet -b wb trees/w\ngit clone --quiet -b work {} made",
        library.url()
    );
    let said = drive_in(&fx, ALIAS, &p, "a1", &leaving(&work));
    assert!(!said.contains("git data"), "{said}");
    register(&fx, "w", &p.join("trees/w"));
    make_inner_project(&fx, "m", &p.join("made"));
    for alias in ["w", "m"] {
        assert_inner_project_is_served(&fx, alias);
    }

    let objects = other_repository(&fx, &[]).join(".git/objects");
    let alternates = format!("{}\n", objects.display());
    fs::write(n.join(ALTERNATES), alternates).expect("alternates");
    assert_inner_project_is_served(&fx, "n");
}
