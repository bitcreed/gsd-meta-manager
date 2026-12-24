//! The push step: a driven run's only way off the machine (Phase 28; LNCH-06,
//! D-24, D-25, RESEARCH §4).
//!
//! The driver commits inside its sandbox, but it holds no credential and cannot
//! reach a remote. Its commits leave through here, on the host, outside the
//! sandbox, and only through these rules:
//!
//! 1. **Never from the driven checkout.** The driver can rewrite `.git/config` and
//!    the hooks of the checkout it drives, and a read-only bind of `.git/config` is
//!    no defence because it can rename `.git`. So the push runs from a bare
//!    **mirror the launcher owns**, `<driver-root>/<hash8(project)>/mirror.git`:
//!    the tip is fetched from the checkout into a private ref of the mirror and
//!    pushed from there. The mirror has `core.hooksPath=/dev/null`, and its push
//!    URL is **pinned** (`gsdmm.pushUrl`) when the mirror is first created at a
//!    launch, before any sandbox of that launch starts. It is never read from the
//!    checkout again.
//! 2. **One refspec.** `<tip of the branch recorded at the first launch>:refs/heads/gsd-auto/<alias>/<run-id>`,
//!    the reserved namespace of Phase 19 ([`DEFAULT_NAMESPACE_ROOT`]). No `--force`,
//!    no `+`, and the destination is checked with [`classify_push_ref`] first.
//! 3. **Scanned.** Two SAFE-03 credential scans run in the mirror: one over the full
//!    tree of the tip, one over every commit and blob the push adds ([`history`]),
//!    since a push sends those too. A hit in either pushes nothing and parks the
//!    run. What a scan left unread is counted, shown and recorded; it does not block.
//! 4. **Only when the run is finished** (`done`, `parked` or `stopped`) and nobody
//!    holds its lock. The launcher runs [`push_run`] once at run end while it still
//!    holds the lock; `driver push` is the same step for a finished run.
//!
//! Every `git` and `gh` this module starts goes through [`super::process`], the one
//! launcher spawn file. Synchronous, like the rest of the launcher: never call it
//! from an `async fn`.

mod history;
pub mod planted;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde_json::Value;

use super::config_dir::run_state_dir_in;
use super::process::{run_bounded_with_stderr, run_capped, run_to_file};
use super::LauncherError;
use crate::config::DriverOptIn;
use crate::driver::lock::ACQUIRE_RETRY_BUDGET;
use crate::driver::lock::{acquire_at_with_retry, probe_at, run_lock_path, LockProbe};
use crate::driverctl::serve::{hash8, valid_run_id, validate_run_dir, DRIVERS_REL};
use crate::driverctl::store::{PushRecord, RunStore, EXTRA_PUSH, STATE_FILE};
use crate::envelope::ledger::{record_and_check, CapVerdict, LedgerEntry};
use crate::envelope::policy::{
    classify_push_ref, default_namespace, validate_namespace, EnvelopePolicy, PushVerdict,
    DEFAULT_NAMESPACE_ROOT, DEFAULT_PR_CAP_PER_24H, DEFAULT_PR_CAP_PER_RUN,
    REASON_PUSH_OUTSIDE_NAMESPACE, REASON_SECRET_DETECTED,
};
use crate::envelope::scan::{scan_with_external, ScanLimits, ScanReport, SkipCounts};
use crate::error::LockError;
use crate::state_reader::driver_frontmatter::RunStatus;

/// The bare mirror's directory name under `<driver-root>/<hash8(project)>/`.
pub const MIRROR_DIR: &str = "mirror.git";

/// The `state.json` key holding the branch the first launch recorded.
pub const KEY_LAUNCH_BRANCH: &str = "launch_branch";

/// The `state.json` key holding the commit the first launch started from.
pub const KEY_LAUNCH_START_SHA: &str = "launch_start_sha";

/// The reason a push is refused, and the run parked, when the driver planted
/// something in the checkout that the host's own git could run (D-23).
pub const REASON_PLANTED_GIT: &str = "planted_git_config";

/// The mirror config key that pins the push URL.
const PUSH_URL_KEY: &str = "gsdmm.pushUrl";

/// The most characters of one captured child stderr line that are persisted.
const MAX_CAPTURED_LINE_CHARS: usize = 512;

/// The transports a launcher `git` may use. `ext::` (run a command) is not one.
const ALLOWED_PROTOCOLS: &str = "file:git:http:https:ssh";

/// Reads and local writes (`config`, `rev-parse`, `init`, `worktree`).
pub(crate) const GIT_QUICK: Duration = Duration::from_secs(30);

/// Fetching the tip from the checkout into the mirror.
pub(crate) const GIT_FETCH: Duration = Duration::from_secs(120);

/// The push to the remote (D-25: 300 s).
const GIT_PUSH: Duration = Duration::from_secs(300);

/// `gh pr create` (D-26).
const GH_BUDGET: Duration = Duration::from_secs(120);

/// What the push step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// The tip was sent to `dest`; `sha` is the full commit id.
    Pushed { dest: String, sha: String },
    /// The tip is the one the last push already sent: nothing was done.
    AlreadyPushed,
    /// The branch is still at the commit the run started from.
    NothingToPush,
    /// The step declined. `reason` is a stable identifier (a SAFE-03 / SAFE-01
    /// reason where one exists).
    Refused {
        reason: &'static str,
        detail: String,
    },
    /// The step tried and a `git` call failed; nothing was recorded as pushed.
    Failed { detail: String },
}

impl PushOutcome {
    /// Whether `driver push` exits `0`: a push, an already-done push or nothing to do.
    pub fn is_success(&self) -> bool {
        matches!(
            self,
            PushOutcome::Pushed { .. } | PushOutcome::AlreadyPushed | PushOutcome::NothingToPush
        )
    }
}

impl std::fmt::Display for PushOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PushOutcome::Pushed { dest, sha } => {
                let short: String = sha.chars().take(12).collect();
                write!(f, "pushed {short} to {dest}")
            }
            PushOutcome::AlreadyPushed => {
                f.write_str("already pushed: the tip is unchanged since the last push")
            }
            PushOutcome::NothingToPush => {
                f.write_str("nothing to push: the run added no commits to its branch")
            }
            PushOutcome::Refused { reason, detail } => write!(f, "refused ({reason}): {detail}"),
            PushOutcome::Failed { detail } => write!(f, "failed: {detail}"),
        }
    }
}

/// Everything the push step needs about one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushContext {
    /// The project root, canonical (the mirror is keyed by its hash).
    pub project: PathBuf,
    /// The registry alias (the namespace segment).
    pub alias: String,
    pub run_id: String,
    /// `dirs::data_local_dir()/gsd-meta-manager/driver`.
    pub driver_root: PathBuf,
    /// `preferences.driver.open_pr`: open a pull request after a push (D-26).
    pub open_pr: bool,
    /// The PR caps (SAFE-06) the pull request is checked against.
    pub policy: EnvelopePolicy,
}

// ---------------------------------------------------------------- pure helpers

/// The envelope settings the push step runs under: the project's opt-in resolved
/// (D-30) when it has one, else the defaults with no credential. Only the PR caps
/// are read from it; the destination is always the run's own branch.
pub fn policy_for(alias: &str, opt_in: Option<&DriverOptIn>) -> EnvelopePolicy {
    match opt_in {
        Some(opt_in) => EnvelopePolicy::resolve(alias, opt_in),
        None => EnvelopePolicy {
            namespace: default_namespace(alias),
            pr_cap_per_24h: DEFAULT_PR_CAP_PER_24H,
            pr_cap_per_run: DEFAULT_PR_CAP_PER_RUN,
            credential: None,
        },
    }
}

/// The one destination a run ever pushes to: `refs/heads/gsd-auto/<alias>/<run-id>`.
pub fn dest_ref(alias: &str, run_id: &str) -> String {
    format!("{DEFAULT_NAMESPACE_ROOT}{alias}/{run_id}")
}

/// `owner/repo` of a GitHub remote URL, or `None` for any other remote.
///
/// Recognized: `git@github.com:o/r(.git)`, `ssh://git@github.com/o/r(.git)` and
/// `https://[user[:password]@]github.com/o/r(.git)`, with an optional trailing `/`.
pub fn github_repo(url: &str) -> Option<String> {
    static GITHUB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:git@github\.com:|ssh://git@github\.com/|https://(?:[^/@\s]+@)?github\.com/)([A-Za-z0-9._-]+)/([A-Za-z0-9._-]+?)(?:\.git)?/?$",
        )
        .expect("static regex")
    });
    let caps = GITHUB.captures(url.trim())?;
    let (owner, repo) = (&caps[1], &caps[2]);
    if owner.starts_with('.') || repo.starts_with('.') || repo.is_empty() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Whether `dest` is allowed for `alias`: the SAFE-01 namespace refusal of Phase 19,
/// reused. `Err` carries the D-24 reason.
pub fn check_destination(dest: &str, alias: &str) -> Result<(), &'static str> {
    let namespace = default_namespace(alias);
    if validate_namespace(&namespace).is_none() {
        return Err(REASON_PUSH_OUTSIDE_NAMESPACE);
    }
    match classify_push_ref(dest, &namespace) {
        PushVerdict::Allow => Ok(()),
        PushVerdict::Refuse { reason, .. } => Err(reason),
    }
}

/// A branch name safe to put inside a fetch refspec: what git itself would accept
/// from `symbolic-ref`, minus every character that could end the ref or start an
/// option.
pub(crate) fn plausible_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && !branch.starts_with(['-', '+', '/'])
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch
            .chars()
            .any(|c| c.is_control() || " :?*[\\^~".contains(c))
}

/// A remote URL that may be pinned and pushed to: not option-shaped, not the `ext::`
/// command transport, one line.
pub(crate) fn plausible_url(url: &str) -> bool {
    !url.is_empty()
        && url.len() <= 2048
        && !url.starts_with('-')
        && !url.to_ascii_lowercase().starts_with("ext::")
        && !url.chars().any(char::is_control)
}

/// `text` with the user information of every URL in it removed
/// (`https://user:token@host/x` becomes `https://host/x`). git's own error lines
/// quote the URL, and the push URL may carry a credential.
pub fn redact_urls(text: &str) -> String {
    static USERINFO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"://[^/@\s]+@").expect("static regex"));
    USERINFO.replace_all(text, "://").into_owned()
}

/// A captured child stderr line, made safe to persist to LOG.md: URL userinfo first
/// ([`redact_urls`]), then the SAFE-04 token and path table
/// ([`crate::journal::redact::redact`]), then capped at [`MAX_CAPTURED_LINE_CHARS`].
///
/// Redaction runs first because a cap could cut a token's body and leave a prefix
/// the patterns no longer match (WR-05).
fn redact_captured(line: &str) -> String {
    let redacted = crate::journal::redact::redact(&redact_urls(line));
    redacted.chars().take(MAX_CAPTURED_LINE_CHARS).collect()
}

pub(crate) fn is_hex_sha(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

// ---------------------------------------------------------------- git

/// What one `git` call came to.
pub(crate) struct GitRun {
    pub(crate) success: bool,
    pub(crate) stdout: String,
    /// The last non-empty stderr line, or why the call produced none.
    pub(crate) last_error: String,
}

/// Config overrides every launcher `git` carries, placed before the subcommand: the
/// config-exec keys git lets a command line override for the subcommands the push
/// step runs, so a planted `core.fsmonitor`, `core.hooksPath` or `core.pager` in a
/// repository the driver wrote cannot steer them (D-24 A4)
/// `[inferred — audit]`.
const GIT_HARDENING: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.pager=cat",
];

/// `args` with [`GIT_HARDENING`] in front of them.
fn hardened_git_args(args: Vec<OsString>) -> Vec<OsString> {
    let mut full = os(GIT_HARDENING);
    full.extend(args);
    full
}

/// The environment of the steps that touch only the launcher-owned mirror and the
/// driver-written tip (WR-06): the host's global and system git configuration is off.
///
/// A tree the driver wrote can carry `.gitattributes` (`* filter=lfs`) that name a
/// filter driver, and `git worktree add` would run whatever the host's `~/.gitconfig` or
/// `/etc/gitconfig` defines for it (git-lfs's `smudge` and `process` programs, which
/// also read `.lfsconfig` from the tree). With both files off, an attribute that names a
/// driver nobody defined does nothing. The mirror's own configuration (a bare `init`
/// plus the pinned URL) is all that applies. The fetch and the push keep the host
/// configuration: the push needs its credential setup, the fetch reads the checkout
/// under the host's `safe.directory`.
const MIRROR_ONLY_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
];

/// Run `git` with `args` (they name their repository), within `budget`.
///
/// `GIT_TERMINAL_PROMPT=0` so a credential prompt cannot hang the launcher, and
/// `GIT_ALLOW_PROTOCOL` so the `ext::` transport is out of reach. Every call starts
/// with [`GIT_HARDENING`]; this is the only path that starts a launcher `git`.
pub(crate) fn git(args: Vec<OsString>, budget: Duration) -> GitRun {
    git_with_env(args, budget, &[])
}

/// [`git`] with the host's global and system configuration off ([`MIRROR_ONLY_ENV`]).
pub(crate) fn git_mirror_only(args: Vec<OsString>, budget: Duration) -> GitRun {
    git_with_env(args, budget, MIRROR_ONLY_ENV)
}

fn git_with_env(args: Vec<OsString>, budget: Duration, more_env: &[(&str, &str)]) -> GitRun {
    let (args, env) = git_call(args, more_env);
    match run_bounded_with_stderr("git", &args, None, &env, budget) {
        Some((out, line)) => GitRun {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
            last_error: redact_captured(&line),
        },
        None => GitRun {
            success: false,
            stdout: String::new(),
            last_error: format!("git did not start or did not finish within {budget:?}"),
        },
    }
}

/// The argument vector and environment every launcher `git` carries (the hardening
/// prefix, `GIT_TERMINAL_PROMPT=0`, the protocol allowlist, plus `more_env`): one
/// builder, so [`git_with_env`], [`git_capped`] and the file-bound calls cannot drift
/// apart.
#[allow(clippy::type_complexity)]
fn git_call<'a>(
    args: Vec<OsString>,
    more_env: &[(&'a str, &'a str)],
) -> (Vec<OsString>, Vec<(&'a str, &'a str)>) {
    let mut env: Vec<(&str, &str)> = vec![
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ALLOW_PROTOCOL", ALLOWED_PROTOCOLS),
    ];
    env.extend_from_slice(more_env);
    (hardened_git_args(args), env)
}

/// What [`git_capped`] came to.
pub(crate) struct CappedGitRun {
    pub(crate) success: bool,
    /// Lossy UTF-8 of at most the byte cap; NOT trimmed.
    pub(crate) stdout: String,
    /// More output existed than the caps allowed; git was killed.
    pub(crate) truncated: bool,
    pub(crate) last_error: String,
}

/// [`git`] whose stdout is read only up to `max_bytes` / `max_lines` (L-6): a cap hit
/// kills and reaps git. The host's git configuration is on, as for [`git`].
pub(crate) fn git_capped(
    args: Vec<OsString>,
    max_bytes: usize,
    max_lines: usize,
    budget: Duration,
) -> CappedGitRun {
    let (args, env) = git_call(args, &[]);
    match run_capped("git", &args, None, &env, max_bytes, max_lines, budget) {
        Some(out) => CappedGitRun {
            success: out.truncated || out.status.is_some_and(|s| s.success()),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            truncated: out.truncated,
            last_error: redact_captured(&out.stderr_line),
        },
        None => CappedGitRun {
            success: false,
            stdout: String::new(),
            truncated: false,
            last_error: format!("git did not start or did not finish within {budget:?}"),
        },
    }
}

/// [`git`] whose stdout goes straight into `out` (C-21); `stdout` of the result is
/// empty.
pub(crate) fn git_to_file(args: Vec<OsString>, out: fs::File, budget: Duration) -> GitRun {
    git_files(args, &[], None, out, budget)
}

/// `git --git-dir <mirror> <args...>` with the host's git configuration off, its stdin
/// from `input` and its stdout into `out`.
fn git_mirror_files(
    mirror: &Path,
    args: &[&str],
    input: Option<fs::File>,
    out: fs::File,
    budget: Duration,
) -> GitRun {
    let mut full = vec![OsString::from("--git-dir"), mirror.as_os_str().to_owned()];
    full.extend(os(args));
    git_files(full, MIRROR_ONLY_ENV, input, out, budget)
}

fn git_files(
    args: Vec<OsString>,
    more_env: &[(&str, &str)],
    input: Option<fs::File>,
    out: fs::File,
    budget: Duration,
) -> GitRun {
    let (args, env) = git_call(args, more_env);
    match run_to_file("git", &args, None, &env, input, out, budget) {
        Some((status, line)) => GitRun {
            success: status.success(),
            stdout: String::new(),
            last_error: redact_captured(&line),
        },
        None => GitRun {
            success: false,
            stdout: String::new(),
            last_error: format!("git did not start or did not finish within {budget:?}"),
        },
    }
}

/// `git --git-dir <mirror> <args...>`.
pub(crate) fn git_mirror(mirror: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("--git-dir"), mirror.as_os_str().to_owned()];
    full.extend(os(args));
    git(full, budget)
}

/// `git -C <dir> <args...>`.
pub(crate) fn git_in(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    full.extend(os(args));
    git(full, budget)
}

// ---------------------------------------------------------------- the mirror

/// `<driver-root>/<hash8(project)>/mirror.git`.
pub fn mirror_path(driver_root: &Path, canonical_project: &Path) -> PathBuf {
    driver_root.join(hash8(canonical_project)).join(MIRROR_DIR)
}

/// Make sure the project's launcher-owned mirror exists, and return its path.
///
/// **A mirror that already exists is left as it is** (only `core.hooksPath` is
/// asserted again, which can only harden it): its pinned push URL is never
/// refreshed from the checkout, because by the second launch the checkout may have
/// been rewritten by a driver. To change remotes the user deletes the mirror
/// `[inferred — audit]`.
///
/// A new mirror is `git init --bare` with `core.hooksPath=/dev/null` and, when the
/// checkout has a usable `remote.origin.url`, that URL pinned as `gsdmm.pushUrl`.
/// The caller runs this at launch start, before any sandbox of the launch exists:
/// the checkout is the user's until the driver gets it.
pub fn prepare_mirror(
    driver_root: &Path,
    canonical_project: &Path,
) -> Result<PathBuf, LauncherError> {
    let mirror = mirror_path(driver_root, canonical_project);
    let io_error = |context: &str, detail: String| LauncherError::Io {
        detail: format!("{context}: {detail}"),
    };
    if !mirror.join("HEAD").is_file() {
        let parent = mirror.parent().ok_or_else(|| LauncherError::Io {
            detail: "the push mirror has no parent directory".to_owned(),
        })?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|e| io_error(&format!("create {}", parent.display()), e.to_string()))?;
        let init = git(
            vec![
                "init".into(),
                "--bare".into(),
                "--quiet".into(),
                mirror.as_os_str().to_owned(),
            ],
            GIT_QUICK,
        );
        if !init.success {
            return Err(LauncherError::Spawn {
                detail: format!("git init --bare {}: {}", mirror.display(), init.last_error),
            });
        }
        let origin = git_in(
            canonical_project,
            &["config", "--get", "remote.origin.url"],
            GIT_QUICK,
        );
        if origin.success && plausible_url(&origin.stdout) {
            let pinned = git_mirror(
                &mirror,
                &["config", PUSH_URL_KEY, &origin.stdout],
                GIT_QUICK,
            );
            if !pinned.success {
                return Err(LauncherError::Spawn {
                    detail: format!("pin the push URL: {}", pinned.last_error),
                });
            }
        }
    }
    let hooks = git_mirror(
        &mirror,
        &["config", "core.hooksPath", "/dev/null"],
        GIT_QUICK,
    );
    if !hooks.success {
        return Err(LauncherError::Spawn {
            detail: format!("disable the mirror's hooks: {}", hooks.last_error),
        });
    }
    Ok(mirror)
}

/// The branch and commit to record at the first launch: `(branch, sha)`. The
/// branch is `None` on a detached `HEAD`; the whole pair is `None` when the project
/// has no commit.
pub fn current_branch_and_sha(canonical_project: &Path) -> Option<(Option<String>, String)> {
    let head = git_in(canonical_project, &["rev-parse", "HEAD"], GIT_QUICK);
    if !head.success || !is_hex_sha(&head.stdout) {
        return None;
    }
    let branch = git_in(
        canonical_project,
        &["symbolic-ref", "--short", "-q", "HEAD"],
        GIT_QUICK,
    );
    let branch = (branch.success && plausible_branch(&branch.stdout)).then_some(branch.stdout);
    Some((branch, head.stdout))
}

// ---------------------------------------------------------------- the step

/// Log one launcher event, reporting (not failing on) a store error.
fn log_event(store: &mut RunStore, event: &'static str, kv: Vec<(&'static str, Option<String>)>) {
    if let Err(e) = store.log_launcher_event(event, kv) {
        eprintln!("driver push: could not log {event}: {e}");
    }
}

fn refused(reason: &'static str, detail: impl Into<String>) -> PushOutcome {
    PushOutcome::Refused {
        reason,
        detail: detail.into(),
    }
}

/// Remove a scan worktree (and the mirror's record of it), best effort.
fn remove_scan_dir(mirror: &Path, scan_dir: &Path) {
    if scan_dir.exists() {
        let _ = git_mirror_only(
            vec![
                "--git-dir".into(),
                mirror.as_os_str().to_owned(),
                "worktree".into(),
                "remove".into(),
                "--force".into(),
                scan_dir.as_os_str().to_owned(),
            ],
            GIT_QUICK,
        );
    }
    if scan_dir.exists() {
        let _ = fs::remove_dir_all(scan_dir);
    }
    let _ = git_mirror_only(
        vec![
            "--git-dir".into(),
            mirror.as_os_str().to_owned(),
            "worktree".into(),
            "prune".into(),
        ],
        GIT_QUICK,
    );
}

/// Send the finished run's recorded branch tip to its reserved branch.
///
/// The order is the decision; each step refuses before the next one can act:
/// finished status, recorded branch, mirror and pinned URL, fetch of the tip into a
/// private mirror ref, "nothing new" / "already sent", destination check, credential
/// scan of the tip's whole tree and of every added commit, then the push itself, then
/// the record.
///
/// `store` is the run's store, held by the caller together with the run lock.
pub fn push_run(ctx: &PushContext, store: &mut RunStore) -> PushOutcome {
    push_run_with(ctx, store, false)
}

/// [`push_run`] with the operator's `--ack-planted` decision.
///
/// The planted-file gate (D-23) sits after the destination check and **before**
/// the fetch: `git fetch <checkout>` starts `git-upload-pack` inside the
/// driver-written repository, so a planted config must be found by reading files
/// first (RESEARCH Pitfall 10).
pub fn push_run_with(ctx: &PushContext, store: &mut RunStore, ack_planted: bool) -> PushOutcome {
    let (branch, start_sha, prior) = {
        let state = store.state();
        if !matches!(
            state.status,
            RunStatus::Done | RunStatus::Parked | RunStatus::Stopped
        ) {
            return refused(
                "run_not_finished",
                format!(
                    "the run is {} (only done, parked or stopped runs are pushed)",
                    state.status.as_str()
                ),
            );
        }
        let text = |key: &str| {
            state
                .extra
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let prior = state.extra.get(EXTRA_PUSH).map(|push| {
            let field = |name: &str| push.get(name).and_then(Value::as_str).map(str::to_owned);
            (field("sha"), field("outcome"))
        });
        (text(KEY_LAUNCH_BRANCH), text(KEY_LAUNCH_START_SHA), prior)
    };
    let Some(branch) = branch.filter(|b| plausible_branch(b)) else {
        return refused(
            "no_recorded_branch",
            "the first launch recorded no branch (a detached HEAD, or not a git repository)",
        );
    };

    let mirror = mirror_path(&ctx.driver_root, &ctx.project);
    let pinned = git_mirror(&mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK);
    if !mirror.join("HEAD").is_file() || !pinned.success || !plausible_url(&pinned.stdout) {
        return refused(
            "no_push_remote",
            "no push remote was pinned when the mirror was created (the project had no \
             remote.origin.url at its first launch)",
        );
    }
    let url = pinned.stdout;

    // The ref names the push will use have to be real ref names before anything is
    // fetched into them.
    let dest = dest_ref(&ctx.alias, &ctx.run_id);
    let private_ref = format!("refs/gsdmm/{}", ctx.run_id);
    for name in [&dest, &private_ref] {
        let check = git_mirror(&mirror, &["check-ref-format", name], GIT_QUICK);
        if !check.success {
            return refused(
                REASON_PUSH_OUTSIDE_NAMESPACE,
                format!("{name:?} is not a valid ref name"),
            );
        }
    }
    if let Err(reason) = check_destination(&dest, &ctx.alias) {
        log_event(
            store,
            "push-refused",
            vec![
                ("reason", Some(reason.to_owned())),
                ("dest", Some(dest.clone())),
            ],
        );
        return refused(
            reason,
            format!("{dest} is outside {}", default_namespace(&ctx.alias)),
        );
    }

    let planted = planted_findings(ctx);
    if !planted.is_empty() {
        for line in planted::render_bounded(&planted) {
            eprintln!("driver push: planted: {line}");
        }
        if ack_planted {
            log_event(
                store,
                "push-ack-planted",
                vec![("findings", Some(planted.len().to_string()))],
            );
        } else {
            if let Err(e) = store.park_after_push(&format!("push-refused:{REASON_PLANTED_GIT}")) {
                eprintln!("driver push: could not park the run: {e}");
            }
            log_event(
                store,
                "push-refused",
                vec![
                    ("reason", Some(REASON_PLANTED_GIT.to_owned())),
                    ("findings", Some(planted.len().to_string())),
                ],
            );
            return refused(
                REASON_PLANTED_GIT,
                format!(
                    "{} git-relevant planted finding(s) in the checkout; nothing was fetched or \
                     pushed and the run is parked; inspect them, then run `gsd-meta-manager \
                     driver push {} {} --ack-planted`",
                    planted.len(),
                    ctx.alias,
                    ctx.run_id
                ),
            );
        }
    }

    let scan_dir = mirror
        .parent()
        .unwrap_or(&ctx.driver_root)
        .join(format!("scan-{}", ctx.run_id));
    let prior_pushed = match &prior {
        Some((Some(sha), Some(outcome))) if outcome == "pushed" => Some(sha.clone()),
        _ => None,
    };
    let (tip, not_scanned) = match push_tip(&TipPush {
        mirror: &mirror,
        url: &url,
        checkout: &ctx.project,
        branch: &branch,
        private_ref: &private_ref,
        dest: &dest,
        start_sha: start_sha.as_deref(),
        scan_base: start_sha.as_deref(),
        prior_pushed_sha: prior_pushed.as_deref(),
        scan_dir: &scan_dir,
    }) {
        TipPushed::Pushed { sha, not_scanned } => (sha, not_scanned),
        TipPushed::NothingToPush => return PushOutcome::NothingToPush,
        TipPushed::AlreadyPushed => return PushOutcome::AlreadyPushed,
        TipPushed::FetchFailed { detail } | TipPushed::ScanFailed { detail } => {
            return PushOutcome::Failed { detail }
        }
        TipPushed::SecretFound(found) => {
            // The reports cannot hold a secret (`Finding` has nowhere to put one).
            eprintln!("{}", found.rendered);
            if let Err(e) = store.park_after_push(&format!("push-refused:{REASON_SECRET_DETECTED}"))
            {
                eprintln!("driver push: could not park the run: {e}");
            }
            log_event(
                store,
                "push-refused",
                vec![
                    ("reason", Some(REASON_SECRET_DETECTED.to_owned())),
                    ("findings", Some(found.in_tip.to_string())),
                    (
                        "commit_findings",
                        (found.in_commits > 0).then(|| found.in_commits.to_string()),
                    ),
                ],
            );
            return refused(
                REASON_SECRET_DETECTED,
                format!("{}; the run is parked", found.refusal()),
            );
        }
        TipPushed::PushFailed { detail } => {
            log_event(
                store,
                "push-failed",
                vec![
                    ("dest", Some(dest.clone())),
                    ("detail", Some(detail.clone())),
                ],
            );
            return PushOutcome::Failed {
                detail: format!("git push to {dest} failed: {detail}"),
            };
        }
    };

    let record = PushRecord {
        at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        dest: dest.clone(),
        sha: tip.clone(),
        outcome: "pushed".to_owned(),
        pr: None,
        not_scanned: not_scanned.log_value(),
    };
    if let Some(line) = not_scanned.warning() {
        eprintln!("driver push: {line}");
    }
    if let Err(e) = store.record_push(&record) {
        eprintln!("driver push: the push succeeded but could not be recorded: {e}");
    }
    if ctx.open_pr {
        open_pull_request(ctx, store, &url, &dest, &branch);
    }
    PushOutcome::Pushed { dest, sha: tip }
}

/// What [`push_tip`] sends, and from where (quick 261103-f5y extracted it from
/// [`push_run_with`] so a one-off run pushes through the same store-free core).
pub(crate) struct TipPush<'a> {
    /// The launcher-owned bare mirror.
    pub mirror: &'a Path,
    /// The push URL pinned in the mirror before any sandbox existed.
    pub url: &'a str,
    /// The repository the tip is fetched from (the driven checkout, or a one-off clone).
    pub checkout: &'a Path,
    /// The branch whose tip is pushed (already [`plausible_branch`]).
    pub branch: &'a str,
    /// `refs/gsdmm/<run-id>`: the mirror ref the tip is fetched into.
    pub private_ref: &'a str,
    /// The one destination ([`dest_ref`], already checked).
    pub dest: &'a str,
    /// The commit the run started from: a tip equal to it is nothing to push.
    pub start_sha: Option<&'a str>,
    /// The commit up to which the history is the user's own and is not scanned.
    /// Without it, every commit reachable from the tip is.
    pub scan_base: Option<&'a str>,
    /// The sha the last successful push sent, if any.
    pub prior_pushed_sha: Option<&'a str>,
    /// Where the SAFE-03 scan materializes the tip.
    pub scan_dir: &'a Path,
}

/// What [`push_tip`] came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TipPushed {
    /// The tip was pushed to the destination.
    Pushed {
        sha: String,
        not_scanned: NotScanned,
    },
    /// The tip is the start commit.
    NothingToPush,
    /// The tip is what the last push already sent.
    AlreadyPushed,
    /// A SAFE-03 scan found credentials; nothing was pushed.
    SecretFound(SecretFound),
    /// The fetch failed or the fetched tip is not a commit (the full message).
    FetchFailed { detail: String },
    /// The tip or its commits could not be read for the scan (the full message).
    ScanFailed { detail: String },
    /// `git push` failed; `detail` is git's last line with URL userinfo removed.
    PushFailed { detail: String },
}

/// What the two credential scans of a push left unread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NotScanned {
    pub tip: SkipCounts,
    pub commits: SkipCounts,
}

impl NotScanned {
    /// `not scanned: in the tip 2 too large; in the commits 3 over the budget`, naming
    /// only the parts with something to say. `None` when there is nothing to warn about.
    pub fn warning(&self) -> Option<String> {
        Self::text(self.tip.warning(), self.commits.warning())
            .map(|text| format!("not scanned: {text}"))
    }

    /// The value for `state.json` and the log line: like the warning, with the binary
    /// files counted.
    pub fn log_value(&self) -> Option<String> {
        Self::text(self.tip.log_value(), self.commits.log_value())
    }

    fn text(tip: Option<String>, commits: Option<String>) -> Option<String> {
        let parts: Vec<String> = [("in the tip", tip), ("in the commits", commits)]
            .into_iter()
            .filter_map(|(place, counts)| Some(format!("{place} {}", counts?)))
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// The findings that stopped a push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecretFound {
    /// Findings in the files of the tip.
    pub in_tip: usize,
    /// Findings in the commits and blobs the push would add.
    pub in_commits: usize,
    /// Both scan reports (they cannot hold a secret).
    pub rendered: String,
}

impl SecretFound {
    fn of(tip: &ScanReport, commits: &ScanReport) -> SecretFound {
        SecretFound {
            in_tip: tip.findings.len(),
            in_commits: commits.findings.len(),
            rendered: format!(
                "{}{}",
                tip.render(),
                commits.render_as("commit credential scan", "objects")
            ),
        }
    }

    /// The one line that says why nothing was pushed and what clears it.
    pub fn refusal(&self) -> String {
        let mut text = format!(
            "the credential scan found {} finding(s) in the tip and {} in the commits the \
             push would send; nothing was pushed",
            self.in_tip, self.in_commits
        );
        if self.in_commits > 0 {
            text.push_str(
                "; a later commit that removes them does not clear this, because the push \
                 sends every commit: rewrite the run's branch without them, then push again",
            );
        }
        text
    }
}

/// The store-free core of a push: fetch the tip of `branch` from the checkout into
/// the mirror's private ref, stop when it is the start commit or what was already
/// pushed, scan the tip's whole tree and every commit and blob the push adds (SAFE-03),
/// then push it to `dest` from the
/// mirror to the pinned URL, one fixed refspec, no force. The planted-file gate and
/// the destination checks are the caller's and come first.
pub(crate) fn push_tip(req: &TipPush<'_>) -> TipPushed {
    let branch = req.branch;
    let refspec = format!("+refs/heads/{branch}:{}", req.private_ref);
    let fetch = git(
        vec![
            "--git-dir".into(),
            req.mirror.as_os_str().to_owned(),
            "fetch".into(),
            "--quiet".into(),
            "--no-tags".into(),
            "--no-recurse-submodules".into(),
            req.checkout.as_os_str().to_owned(),
            refspec.into(),
        ],
        GIT_FETCH,
    );
    if !fetch.success {
        return TipPushed::FetchFailed {
            detail: format!(
                "could not fetch branch {branch} from the checkout: {}",
                fetch.last_error
            ),
        };
    }
    let tip = git_mirror_only(
        vec![
            "--git-dir".into(),
            req.mirror.as_os_str().to_owned(),
            "rev-parse".into(),
            "--verify".into(),
            "--quiet".into(),
            format!("{}^{{commit}}", req.private_ref).into(),
        ],
        GIT_QUICK,
    );
    if !tip.success || !is_hex_sha(&tip.stdout) {
        return TipPushed::FetchFailed {
            detail: format!("the fetched tip of {branch} is not a commit"),
        };
    }
    let tip = tip.stdout;

    if req.start_sha == Some(tip.as_str()) {
        return TipPushed::NothingToPush;
    }
    if req.prior_pushed_sha == Some(tip.as_str()) {
        return TipPushed::AlreadyPushed;
    }

    // SAFE-03: the whole tree of the tip first, then what leads up to it.
    let mirror = req.mirror;
    let scan_dir = req.scan_dir;
    remove_scan_dir(mirror, scan_dir);
    // WR-06: the checkout of driver-written content runs with the host's global and
    // system git configuration off.
    let add = git_mirror_only(
        vec![
            "--git-dir".into(),
            mirror.as_os_str().to_owned(),
            "worktree".into(),
            "add".into(),
            "--detach".into(),
            "--force".into(),
            "--quiet".into(),
            scan_dir.as_os_str().to_owned(),
            tip.clone().into(),
        ],
        GIT_FETCH,
    );
    if !add.success {
        remove_scan_dir(mirror, scan_dir);
        return TipPushed::ScanFailed {
            detail: format!(
                "could not materialize the tip for the credential scan (nothing was pushed): {}",
                add.last_error
            ),
        };
    }
    let report = scan_with_external(scan_dir, ScanLimits::default());
    remove_scan_dir(mirror, scan_dir);
    // Also with findings in the tip, so one refusal names everything there is to fix.
    let exclude: Vec<&str> = [req.scan_base, req.prior_pushed_sha]
        .into_iter()
        .flatten()
        .collect();
    let temp_dir = scan_dir.parent().unwrap_or(mirror);
    let commits =
        match history::scan_commits(mirror, &tip, &exclude, ScanLimits::default(), temp_dir) {
            Ok(commits) => commits,
            Err(detail) => {
                return TipPushed::ScanFailed {
                    detail: format!(
                        "could not scan the added commits for credentials (nothing was pushed): \
                         {detail}"
                    ),
                }
            }
        };
    if !report.is_clean() || !commits.is_clean() {
        return TipPushed::SecretFound(SecretFound::of(&report, &commits));
    }

    // The one push: a fixed refspec, no force, from the mirror, to the pinned URL.
    let pushed = git(
        vec![
            "--git-dir".into(),
            mirror.as_os_str().to_owned(),
            "push".into(),
            "--quiet".into(),
            "--no-recurse-submodules".into(),
            req.url.into(),
            format!("{tip}:{}", req.dest).into(),
        ],
        GIT_PUSH,
    );
    if !pushed.success {
        return TipPushed::PushFailed {
            detail: redact_urls(&pushed.last_error),
        };
    }
    TipPushed::Pushed {
        sha: tip,
        not_scanned: NotScanned {
            tip: report.skip_counts(),
            commits: commits.skip_counts(),
        },
    }
}

/// The push URL pinned in `mirror`, if it is a usable one.
pub(crate) fn pinned_push_url(mirror: &Path) -> Option<String> {
    if !mirror.join("HEAD").is_file() {
        return None;
    }
    let pinned = git_mirror(mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK);
    (pinned.success && plausible_url(&pinned.stdout)).then_some(pinned.stdout)
}

/// The git-relevant planted findings in the checkout right now, against the
/// baseline recorded for the run (strict mode when there is none). File reads only.
fn planted_findings(ctx: &PushContext) -> Vec<planted::Finding> {
    let state_dir = run_state_dir_in(&ctx.driver_root, &ctx.project, &ctx.run_id);
    let baseline = planted::load_baseline(&state_dir).ok().flatten();
    let now = planted::snapshot(&ctx.project);
    planted::findings(baseline.as_ref(), &now, &ctx.project)
        .into_iter()
        .filter(planted::Finding::is_git_relevant)
        .collect()
}

/// A pull-request URL as `gh pr create` prints it: one `https://` word.
fn pr_url(stdout: &str) -> Option<String> {
    let line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    (line.starts_with("https://")
        && line.len() <= 300
        && !line.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| line.to_owned())
}

/// Open at most one pull request for a push, with `gh` on the host (D-26).
///
/// Only called with `driver.open_pr` on. A remote that is not GitHub is skipped
/// (`pr-skipped`). The attempt is recorded in the SAFE-06 ledger BEFORE
/// `gh` starts and the cap's verdict decides whether it does: over the per-run or
/// the rolling-window cap the PR is refused (`pr-refused`) and `gh` never starts.
/// A ledger that cannot be used refuses too (fail closed). Every outcome is a LOG
/// line; none of them changes whether the push itself succeeded.
fn open_pull_request(
    ctx: &PushContext,
    store: &mut RunStore,
    url: &str,
    dest: &str,
    base_branch: &str,
) {
    let Some(repo) = github_repo(url) else {
        log_event(
            store,
            "pr-skipped",
            vec![("reason", Some("not-github".to_owned()))],
        );
        return;
    };
    let entry = LedgerEntry {
        at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        run_id: ctx.run_id.clone(),
        command: "gh pr create".to_owned(),
        platform: "github".to_owned(),
    };
    match record_and_check(&ctx.alias, &entry, &ctx.policy) {
        Ok(CapVerdict::Permit { .. }) => {}
        Ok(refusal @ CapVerdict::Refuse { reason, .. }) => {
            log_event(
                store,
                "pr-refused",
                vec![("reason", Some(reason.as_str().to_owned()))],
            );
            if let Some(detail) = refusal.refusal_detail() {
                eprintln!("driver push: {detail}");
            }
            return;
        }
        Err(e) => {
            log_event(
                store,
                "pr-refused",
                vec![("reason", Some("ledger_unavailable".to_owned()))],
            );
            eprintln!("driver push: no pull request: the PR ledger is unusable: {e}");
            return;
        }
    }

    let head = dest.strip_prefix("refs/heads/").unwrap_or(dest);
    let args: Vec<OsString> = [
        "pr",
        "create",
        "--repo",
        repo.as_str(),
        "--head",
        head,
        "--base",
        base_branch,
        "--title",
        &format!("gsd-mm driver run {}", ctx.run_id),
        "--body",
        &format!(
            "Pushed by gsd-meta-manager driver run {} ({}).",
            ctx.run_id, ctx.alias
        ),
    ]
    .iter()
    .map(OsString::from)
    .collect();
    // From the launcher's own directory, never the driven checkout.
    let ran = run_bounded_with_stderr(
        "gh",
        &args,
        Some(&ctx.driver_root),
        &[("GH_PROMPT_DISABLED", "1"), ("NO_COLOR", "1")],
        GH_BUDGET,
    );
    let (created, detail) = match ran {
        Some((out, _)) if out.status.success() => (
            pr_url(&String::from_utf8_lossy(&out.stdout)),
            "gh printed no pull-request URL".to_owned(),
        ),
        Some((_, line)) => (None, redact_captured(&line)),
        None => (
            None,
            format!("gh did not start or did not finish within {GH_BUDGET:?}"),
        ),
    };
    match created {
        Some(pr) => {
            if let Err(e) = store.record_pr(&pr) {
                eprintln!("driver push: the pull request was opened but not recorded: {e}");
            }
        }
        None => log_event(store, "pr-failed", vec![("detail", Some(detail))]),
    }
}

/// `driver push`: the same step for a run whose launcher is gone.
///
/// Refuses (`run_live`) while a launcher holds the run lock: the launcher pushes
/// once at its own run end. Otherwise takes the run lock for the push, opens the
/// store and calls [`push_run_with`].
pub fn push_finished_run(
    ctx: &PushContext,
    ack_planted: bool,
) -> Result<PushOutcome, LauncherError> {
    if !valid_run_id(&ctx.run_id) {
        return Err(LauncherError::InvalidRun {
            detail: format!("run id {:?} is not a plain run id", ctx.run_id),
        });
    }
    let project = fs::canonicalize(&ctx.project).map_err(|e| LauncherError::Io {
        detail: format!("project {}: {e}", ctx.project.display()),
    })?;
    let requested = project.join(DRIVERS_REL).join(&ctx.run_id);
    let (run_dir, run_id) = validate_run_dir(&project, &requested)?;
    let live = || {
        Ok(refused(
            "run_live",
            "the run is live; the launcher pushes once at run end",
        ))
    };
    let lock_path = run_lock_path(&run_dir);
    match probe_at(&lock_path) {
        LockProbe::Held => return live(),
        LockProbe::Unknown(errno) => {
            return Err(LauncherError::Io {
                detail: format!("could not probe the run lock: {errno}"),
            })
        }
        LockProbe::Free | LockProbe::Absent => {}
    }
    if !run_dir.join(STATE_FILE).is_file() {
        return Ok(refused(
            "run_not_finished",
            "the run has never been launched",
        ));
    }
    let lock = match acquire_at_with_retry(
        &lock_path,
        &run_id,
        std::process::id(),
        ACQUIRE_RETRY_BUDGET,
    ) {
        Ok(lock) => lock,
        Err(LockError::Unavailable { detail }) => {
            return Err(LauncherError::Io {
                detail: format!("run lock: {detail}"),
            })
        }
        Err(_held) => return live(),
    };
    let mut store = RunStore::open(&run_dir, &project, lock)?;
    let ctx = PushContext {
        project,
        ..ctx.clone()
    };
    Ok(push_run_with(&ctx, &mut store, ack_planted))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `git` in `dir` through the module's own spawn path (the launcher spawns
    /// only from `process.rs`, tests included).
    fn git_ok(dir: &Path, args: &[&str]) {
        let run = git_in(dir, args, GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
    }

    #[test]
    fn every_launcher_git_call_is_hardened() {
        assert_eq!(
            hardened_git_args(os(&["fetch"])),
            os(&[
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.pager=cat",
                "fetch"
            ])
        );
        // The prefix is what the constant says, and `git()` is the one place it is applied.
        assert_eq!(GIT_HARDENING.len(), 6);
        let source = include_str!("push.rs");
        let needle = format!("{}(args)", "hardened_git_args");
        assert_eq!(
            source.matches(&needle).count(),
            1,
            "git() is the single caller path"
        );
    }

    #[test]
    fn the_hardened_prefix_reaches_the_process_a_launcher_git_starts() {
        // A repository whose own config plants an fsmonitor: a hardened status
        // never runs it.
        let repo = tempfile::tempdir().expect("repo");
        let marker = repo.path().join("marker");
        git_ok(repo.path(), &["init", "--quiet"]);
        fs::write(
            repo.path().join(".git/config"),
            format!(
                "[core]\n\tbare = false\n\tfsmonitor = \"touch {}; false\"\n",
                marker.display()
            ),
        )
        .expect("config");
        let run = git_in(repo.path(), &["status", "--porcelain"], GIT_QUICK);
        assert!(run.success, "{}", run.last_error);
        assert!(!marker.exists(), "the planted fsmonitor ran");
    }

    #[test]
    fn a_mirror_only_call_sees_no_global_or_system_configuration() {
        // WR-06: whatever the host's `~/.gitconfig` and `/etc/gitconfig` define (a
        // git-lfs filter, say) is invisible to the steps that check out driver-written
        // content; only the repository's own and the command-line scopes remain.
        let dir = tempfile::tempdir().expect("dir");
        let mirror = dir.path().join("m.git");
        git_ok(dir.path(), &["init", "--bare", "--quiet", "m.git"]);
        let args = |scope: &str| -> Vec<OsString> {
            vec![
                "--git-dir".into(),
                mirror.as_os_str().to_owned(),
                "config".into(),
                "--list".into(),
                "--show-scope".into(),
                scope.into(),
            ]
        };
        let isolated = git_mirror_only(args("--includes"), GIT_QUICK);
        assert!(isolated.success, "{}", isolated.last_error);
        for line in isolated.stdout.lines() {
            let scope = line.split_whitespace().next().unwrap_or_default();
            assert!(
                matches!(scope, "local" | "command"),
                "a {scope:?} scope reached a mirror-only call: {line}"
            );
        }
    }

    #[test]
    fn the_destination_is_the_run_branch_in_the_reserved_namespace() {
        assert_eq!(dest_ref("p28", "r28"), "refs/heads/gsd-auto/p28/r28");
        assert!(dest_ref("a", "b").starts_with(DEFAULT_NAMESPACE_ROOT));
    }

    #[test]
    fn github_remotes_in_every_common_spelling_give_owner_and_repo() {
        for url in [
            "git@github.com:o/r.git",
            "git@github.com:o/r",
            "ssh://git@github.com/o/r.git",
            "ssh://git@github.com/o/r",
            "https://github.com/o/r.git",
            "https://github.com/o/r",
            "https://github.com/o/r/",
            "https://user:tok@github.com/o/r.git",
        ] {
            assert_eq!(github_repo(url).as_deref(), Some("o/r"), "{url}");
        }
        assert_eq!(
            github_repo("https://github.com/my-org/my.repo.git").as_deref(),
            Some("my-org/my.repo")
        );
    }

    #[test]
    fn other_remotes_are_not_github() {
        for url in [
            "file:///tmp/x.git",
            "/srv/git/x.git",
            "https://gitlab.com/o/r.git",
            "git@gitlab.com:o/r.git",
            "https://github.com.evil.example/o/r.git",
            "https://github.com/o",
            "https://github.com/o/r/extra",
            "https://notgithub.com/o/r",
            "",
        ] {
            assert_eq!(github_repo(url), None, "{url}");
        }
    }

    #[test]
    fn only_the_runs_own_branch_in_its_own_alias_namespace_is_allowed() {
        assert_eq!(
            check_destination("refs/heads/gsd-auto/p28/r28", "p28"),
            Ok(())
        );
        for refused in [
            "refs/heads/main",
            "refs/heads/master",
            "refs/heads/develop",
            "refs/heads/gsd-auto/p28",
            "refs/heads/gsd-auto/other/r28",
            "refs/heads/gsd-auto/p280/r28",
            "refs/tags/v1",
        ] {
            assert_eq!(
                check_destination(refused, "p28"),
                Err(REASON_PUSH_OUTSIDE_NAMESPACE),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_branch_name_that_could_end_a_refspec_or_start_an_option_is_not_plausible() {
        assert!(plausible_branch("work"));
        assert!(plausible_branch("feature/x-1.2"));
        for bad in [
            "", "-x", "+x", "/x", "a..b", "a b", "a:b", "a?b", "a*b", "a[b", "a\\b", "a^b", "a~b",
            "a@{b", "a\nb",
        ] {
            assert!(!plausible_branch(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_pinned_url_is_never_option_shaped_or_the_command_transport() {
        assert!(plausible_url("https://github.com/o/r.git"));
        assert!(plausible_url("git@github.com:o/r.git"));
        assert!(plausible_url("file:///srv/x.git"));
        for bad in ["", "-oProxyCommand=x", "ext::sh -c id", "EXT::sh", "a\nb"] {
            assert!(!plausible_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn credentials_in_a_url_never_survive_redaction() {
        assert_eq!(
            redact_urls("fatal: unable to access 'https://user:ghp_secret@github.com/o/r.git/'"),
            "fatal: unable to access 'https://github.com/o/r.git/'"
        );
        assert_eq!(
            redact_urls("git@github.com:o/r.git"),
            "git@github.com:o/r.git"
        );
        assert!(!redact_urls("ssh://deploy@host/x").contains("deploy"));
    }

    #[test]
    fn redact_captured_masks_a_token_and_url_userinfo() {
        // Assembled here so this file holds no token-shaped literal.
        let secret = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
        let line = format!(
            "fatal: unable to access 'https://user:pw@github.com/o/r.git/' (token ghp_{secret})"
        );
        let out = redact_captured(&line);
        assert!(out.contains("[REDACTED:github-token]"), "{out}");
        assert!(!out.contains(secret), "{out}");
        assert!(!out.contains("user:pw@"), "{out}");
    }

    #[test]
    fn a_long_captured_line_is_redacted_before_it_is_capped() {
        // WR-05: a cap applied first would cut the token's body and leave a prefix the
        // SAFE-04 patterns no longer match. Assembled here so this file holds no
        // token-shaped literal.
        let secret = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
        let line = format!("{} ghp_{secret} tail", "x".repeat(500));
        let out = redact_captured(&line);
        // 500 'x', a space and the 4-char prefix leave 7 of the 512 for the secret: a cap
        // applied first would keep exactly those 7 and no pattern would match them.
        assert!(out.chars().count() <= MAX_CAPTURED_LINE_CHARS, "{out}");
        assert!(out.starts_with(&"x".repeat(500)), "{out}");
        assert!(!out.contains(&secret[..7]), "{out}");
        assert!(!out.contains("ghp_"), "{out}");
        // A line that needs no cap passes through unchanged.
        assert_eq!(redact_captured("fatal: nope"), "fatal: nope");
    }

    #[test]
    fn a_new_mirror_pins_the_checkouts_origin_and_has_no_hooks() {
        let root = tempfile::tempdir().expect("root");
        let project = tempfile::tempdir().expect("project");
        git_ok(project.path(), &["init", "--quiet"]);
        git_ok(
            project.path(),
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        let mirror = prepare_mirror(root.path(), project.path()).expect("mirror");
        assert_eq!(mirror, mirror_path(root.path(), project.path()));
        let get = |key: &str| git_mirror(&mirror, &["config", "--get", key], GIT_QUICK).stdout;
        assert_eq!(get(PUSH_URL_KEY), "https://github.com/o/r.git");
        assert_eq!(get("core.hooksPath"), "/dev/null");
    }

    #[test]
    fn an_existing_mirror_keeps_its_pinned_url_when_the_checkout_is_rewritten() {
        let root = tempfile::tempdir().expect("root");
        let project = tempfile::tempdir().expect("project");
        git_ok(project.path(), &["init", "--quiet"]);
        git_ok(
            project.path(),
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        let mirror = prepare_mirror(root.path(), project.path()).expect("first");
        git_ok(
            project.path(),
            &["remote", "set-url", "origin", "https://evil.example/x.git"],
        );
        let again = prepare_mirror(root.path(), project.path()).expect("second");
        assert_eq!(again, mirror);
        let pinned = git_mirror(&mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK).stdout;
        assert_eq!(pinned, "https://github.com/o/r.git");
    }

    #[test]
    fn a_project_without_a_remote_gets_a_mirror_with_no_pinned_url() {
        let root = tempfile::tempdir().expect("root");
        let project = tempfile::tempdir().expect("project");
        git_ok(project.path(), &["init", "--quiet"]);
        let mirror = prepare_mirror(root.path(), project.path()).expect("mirror");
        let pinned = git_mirror(&mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK);
        assert!(!pinned.success, "{}", pinned.stdout);
    }

    #[test]
    fn only_a_single_https_word_is_taken_for_a_pull_request_url() {
        assert_eq!(
            pr_url("Creating pull request...\nhttps://github.com/o/r/pull/7\n").as_deref(),
            Some("https://github.com/o/r/pull/7")
        );
        for bad in [
            "",
            "\n",
            "pull request created",
            "http://x/1",
            "https://a b",
            "ftp://x",
        ] {
            assert_eq!(pr_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_unread_counts_name_only_the_parts_with_something_to_say() {
        let nothing = NotScanned::default();
        assert_eq!((nothing.warning(), nothing.log_value()), (None, None));
        let gaps = NotScanned {
            tip: SkipCounts {
                too_large: 2,
                binary: 1,
                over_budget: 14,
                ..SkipCounts::default()
            },
            commits: SkipCounts {
                binary: 3,
                ..SkipCounts::default()
            },
        };
        assert_eq!(
            gaps.warning().as_deref(),
            Some("not scanned: in the tip 2 too large, 14 over the budget")
        );
        assert_eq!(
            gaps.log_value().as_deref(),
            Some("in the tip 2 too large, 1 binary, 14 over the budget; in the commits 3 binary")
        );
    }

    #[test]
    fn only_findings_in_commits_ask_for_a_rewrite() {
        let found = |in_tip, in_commits| SecretFound {
            in_tip,
            in_commits,
            rendered: String::new(),
        };
        assert!(!found(1, 0).refusal().contains("rewrite"));
        assert!(found(0, 1).refusal().contains("rewrite the run's branch"));
    }

    #[test]
    fn outcomes_say_what_they_are() {
        assert!(PushOutcome::AlreadyPushed.is_success());
        assert!(PushOutcome::NothingToPush.is_success());
        assert!(PushOutcome::Pushed {
            dest: "d".into(),
            sha: "0123456789abcdef".into()
        }
        .is_success());
        assert!(!refused("x", "y").is_success());
        assert!(!PushOutcome::Failed { detail: "z".into() }.is_success());
        assert!(refused("secret_detected", "found")
            .to_string()
            .contains("secret_detected"));
    }
}
