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
//!    since a push sends those too. What it adds is what the remote does not have,
//!    whoever committed it and in whichever run, so the remote is asked for its
//!    branches and tags first ([`fetch_remote_refs`]). When it cannot be asked,
//!    nothing is pushed. A hit in either scan pushes nothing and parks the run. What a
//!    scan left unread is counted, shown and recorded; it does not block.
//! 4. **Only when the run is finished** (`done`, `parked` or `stopped`) and nobody
//!    holds its lock. The launcher runs [`push_run`] once at run end while it still
//!    holds the lock; `driver push` is the same step for a finished run.
//!
//! Every `git` and `gh` this module starts goes through [`super::process`], the one
//! launcher spawn file. Synchronous, like the rest of the launcher: never call it
//! from an `async fn`.

mod history;
pub mod planted;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde_json::Value;

use super::config_dir::{run_state_dir_in, shell_quote};
use super::process::{run_bounded_with_stderr, run_capped, run_to_file};
use super::LauncherError;
use crate::config::DriverOptIn;
use crate::driver::lock::ACQUIRE_RETRY_BUDGET;
use crate::driver::lock::{acquire_at_with_retry, probe_at, run_lock_path, LockProbe};
use crate::driverctl::serve::{hash8, valid_run_id, validate_run_dir, DRIVERS_REL};
use crate::driverctl::store::{PushRecord, RunStore, EXTRA_PUSH, PUSH_REFUSED_PREFIX, STATE_FILE};
use crate::envelope::ledger::{record_and_check, CapVerdict, LedgerEntry};
use crate::envelope::policy::{
    classify_push_ref, default_namespace, validate_namespace, EnvelopePolicy, PushVerdict,
    DEFAULT_NAMESPACE_ROOT, DEFAULT_PR_CAP_PER_24H, DEFAULT_PR_CAP_PER_RUN,
    REASON_PUSH_OUTSIDE_NAMESPACE, REASON_SECRET_DETECTED,
};
use crate::envelope::scan::{scan_with_external, ScanLimits, ScanReport, SkipCounts};
use crate::error::LockError;
use crate::state_reader::driver_frontmatter::RunStatus;
use crate::state_reader::git_ops::GIT_HARDENING;

/// The bare mirror's directory name under `<driver-root>/<hash8(project)>/`.
pub const MIRROR_DIR: &str = "mirror.git";

/// The `state.json` key holding the branch the first launch recorded.
pub const KEY_LAUNCH_BRANCH: &str = "launch_branch";

/// The `state.json` key holding the commit the first launch started from. Not set when the
/// project had none.
pub const KEY_LAUNCH_START_SHA: &str = "launch_start_sha";

/// The reason a push is refused, and the run parked, when the driver planted
/// something in the checkout that the host's own git could run (D-23).
pub const REASON_PLANTED_GIT: &str = "planted_git_config";

/// The mirror config key that pins the push URL.
const PUSH_URL_KEY: &str = "gsdmm.pushUrl";

/// The remote of the mirror that [`fetch_remote_refs`] asks, and the key of its URL.
const REMOTE_NAME: &str = "gsdmm";
const REMOTE_URL_KEY: &str = "remote.gsdmm.url";

/// Where the mirror keeps the branches and tags the push destination named, below
/// `heads/` and `tags/`. They stay there between pushes, so only new objects are fetched.
const REMOTE_REFS: &str = "refs/gsdmm-remote";

/// Carries the URL [`fetch_remote_refs`] reads from into git's configuration.
const DESTINATION_ENV: &str = "GSDMM_PUSH_DESTINATION";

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
    /// The branch is still at the commit the run started from, or it still has none.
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

/// The PR caps the push step runs under: the project's opt-in resolved (D-30) when it
/// has one, else the defaults. The destination is always the run's own branch, and
/// `git push` uses the host's own credentials.
pub fn policy_for(opt_in: Option<&DriverOptIn>) -> EnvelopePolicy {
    match opt_in {
        Some(opt_in) => EnvelopePolicy::resolve(opt_in),
        None => EnvelopePolicy {
            pr_cap_per_24h: DEFAULT_PR_CAP_PER_24H,
            pr_cap_per_run: DEFAULT_PR_CAP_PER_RUN,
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

/// The environment of a read in a clone a sandboxed agent wrote: [`MIRROR_ONLY_ENV`], and
/// git fetches no missing object on demand.
const AGENT_CLONE_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
];

/// `git -C <dir> <args...>` in a clone a sandboxed agent wrote: hardened, the host's
/// global and system configuration off, lazy fetches off ([`AGENT_CLONE_ENV`]). The one
/// wrapper for such clones.
///
/// It is the second line of defense. git older than 2.45 ignores `GIT_NO_LAZY_FETCH`, so
/// the planted-file gate ([`planted`]) runs before the first call in a clone an agent has
/// written to, and a clone with a git-relevant finding is not read at all. The variable
/// is not part of [`git_call`]: that also serves the user's own project, which may be a
/// partial clone and then needs lazy fetches.
pub(crate) fn git_in_clone(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    full.extend(os(args));
    git_with_env(full, budget, AGENT_CLONE_ENV)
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
/// checkout has a usable push URL ([`checkout_push_url`]), that URL pinned as
/// `gsdmm.pushUrl`. It is built beside its final place and renamed as the last step, so
/// an interrupted setup is repeated by the next launch instead of passing for a mirror
/// without a URL. The caller runs this at launch start, before any sandbox of the
/// launch exists: the checkout is the user's until the driver gets it.
pub fn prepare_mirror(
    driver_root: &Path,
    canonical_project: &Path,
) -> Result<PathBuf, LauncherError> {
    let mirror = mirror_path(driver_root, canonical_project);
    if !mirror.join("HEAD").is_file() {
        build_mirror(&mirror, canonical_project)?;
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

/// The local branch `HEAD` of `dir` points at, by its name below `refs/heads/`. `None` on a
/// detached `HEAD` and on a ref outside `refs/heads/`.
///
/// The one reader of the checked-out branch. It reads the full ref: git lengthens the short
/// form to `heads/<name>` when a tag has the branch's name, and a comparison with that would
/// miss that the branch is checked out.
pub(crate) fn head_branch(dir: &Path) -> Option<String> {
    let head = git_in(dir, &["symbolic-ref", "-q", "HEAD"], GIT_QUICK);
    if !head.success {
        return None;
    }
    head.stdout.strip_prefix("refs/heads/").map(str::to_owned)
}

/// Build the mirror in a temporary directory beside `mirror`, then rename it there.
fn build_mirror(mirror: &Path, canonical_project: &Path) -> Result<(), LauncherError> {
    let io_error = |context: String, e: std::io::Error| LauncherError::Io {
        detail: format!("{context}: {e}"),
    };
    let parent = mirror.parent().ok_or_else(|| LauncherError::Io {
        detail: "the push mirror has no parent directory".to_owned(),
    })?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|e| io_error(format!("create {}", parent.display()), e))?;
    let staging = tempfile::Builder::new()
        .prefix("mirror-setup-")
        .tempdir_in(parent)
        .map_err(|e| io_error(format!("create a directory in {}", parent.display()), e))?;
    let staged = staging.path().join(MIRROR_DIR);
    let init = git(
        vec![
            "init".into(),
            "--bare".into(),
            "--quiet".into(),
            staged.as_os_str().to_owned(),
        ],
        GIT_QUICK,
    );
    if !init.success {
        return Err(LauncherError::Spawn {
            detail: format!("git init --bare {}: {}", staged.display(), init.last_error),
        });
    }
    if let Some(url) = checkout_push_url(canonical_project)? {
        let pinned = git_mirror(&staged, &["config", PUSH_URL_KEY, &url], GIT_QUICK);
        if !pinned.success {
            return Err(LauncherError::Spawn {
                detail: format!("pin the push URL: {}", pinned.last_error),
            });
        }
    }
    let Err(first) = fs::rename(&staged, mirror) else {
        return Ok(());
    };
    // Another launch finished its mirror first: use that one.
    if mirror.join("HEAD").is_file() {
        return Ok(());
    }
    // What is there has no `HEAD`, so it is the rest of an interrupted setup.
    fs::rename(mirror, staging.path().join("leftover"))
        .and_then(|()| fs::rename(&staged, mirror))
        .map_err(|e| io_error(format!("install {} ({first})", mirror.display()), e))
}

/// The URL git itself pushes `origin` to: `remote.origin.pushurl` when it is set (the
/// last one of several), else `remote.origin.url`.
///
/// A pushurl that is set but not usable gives none: the fetch URL would name a
/// repository the user did not choose to push to. The values are read as written.
/// `git remote get-url --push` would apply the user's `insteadOf` rewrites, which can
/// hold a credential and which git applies at push time anyway. A read that fails is an
/// error, so the setup is repeated.
fn checkout_push_url(canonical_project: &Path) -> Result<Option<String>, LauncherError> {
    for key in ["remote.origin.pushurl", "remote.origin.url"] {
        let read = git_in(
            canonical_project,
            &["config", "--default", "", "--get", key],
            GIT_QUICK,
        );
        if !read.success {
            return Err(LauncherError::Spawn {
                detail: format!("read {key} of the project: {}", read.last_error),
            });
        }
        if !read.stdout.is_empty() {
            return Ok(plausible_url(&read.stdout).then_some(read.stdout));
        }
    }
    Ok(None)
}

/// Why a mirror without a pinned URL cannot push, and what to do about it.
pub(crate) fn no_push_remote_detail(mirror: &Path) -> String {
    format!(
        "no push URL was pinned when the push mirror was made at the project's first \
         launch; set remote.origin.url in the project, delete {} and launch again",
        mirror.display()
    )
}

/// The checked-out branch of a project without a commit, if the branch may be pushed.
/// `None` also when git could not say whether there is one.
pub(crate) fn unborn_branch(canonical_project: &Path) -> Option<String> {
    head_branch(canonical_project)
        .filter(|name| plausible_branch(name))
        .filter(|name| branch_is_absent(canonical_project, name))
}

/// Whether git says that `branch` does not exist in `checkout`. `false` when it could not
/// say.
fn branch_is_absent(checkout: &Path, branch: &str) -> bool {
    let reference = format!("refs/heads/{branch}");
    let listed = git_in(
        checkout,
        &["for-each-ref", "--format=%(refname)", &reference],
        GIT_QUICK,
    );
    listed.success && !listed.stdout.lines().any(|name| name == reference)
}

/// The branch and commit to record at the first launch: `(branch, sha)`. The
/// branch is `None` on a detached `HEAD`; the whole pair is `None` when the project
/// has no commit.
pub fn current_branch_and_sha(canonical_project: &Path) -> Option<(Option<String>, String)> {
    let head = git_in(canonical_project, &["rev-parse", "HEAD"], GIT_QUICK);
    if !head.success || !is_hex_sha(&head.stdout) {
        return None;
    }
    let branch = head_branch(canonical_project).filter(|name| plausible_branch(name));
    Some((branch, head.stdout))
}

// ---------------------------------------------------------------- the step

/// Log one launcher event, reporting (not failing on) a store error.
fn log_event(store: &mut RunStore, event: &'static str, kv: Vec<(&'static str, Option<String>)>) {
    if let Err(e) = store.log_launcher_event(event, kv) {
        eprintln!("driver push: could not log {event}: {e}");
    }
}

/// Park the run over a push refusal, reporting (not failing on) a store error.
fn park(store: &mut RunStore, reason: &str) {
    if let Err(e) = store.park_after_push(&format!("{PUSH_REFUSED_PREFIX}{reason}")) {
        eprintln!("driver push: could not park the run: {e}");
    }
}

/// Undo [`park`] for a push that got past the checks with nothing left to send.
fn lift_park(store: &mut RunStore) {
    if let Err(e) = store.lift_push_park() {
        eprintln!("driver push: could not restore the status of the run: {e}");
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
/// finished status, recorded branch, mirror and pinned URL, destination check, fetch of
/// the tip into a private mirror ref, "nothing new" / "already sent", the remote's own
/// branches and tags, credential scan of the tip's whole tree and of every commit the
/// remote lacks, then the push itself, then the record.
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
            (field("sha"), field("outcome"), field("pr"))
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
    let Some(url) = pinned_push_url(&mirror) else {
        return refused("no_push_remote", no_push_remote_detail(&mirror));
    };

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
            park(store, REASON_PLANTED_GIT);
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

    // The first launch found a branch without a commit, and it still has none.
    if start_sha.is_none() && branch_is_absent(&ctx.project, &branch) {
        lift_park(store);
        return PushOutcome::NothingToPush;
    }

    let scan_dir = mirror
        .parent()
        .unwrap_or(&ctx.driver_root)
        .join(format!("scan-{}", ctx.run_id));
    let prior_pushed = match &prior {
        Some((Some(sha), Some(outcome), _)) if outcome == "pushed" => Some(sha.clone()),
        _ => None,
    };
    // D-26: one pull request per run. A later push updates it, so its URL is kept.
    let prior_pr = prior.and_then(|(_, _, pr)| pr);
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
        TipPushed::NothingToPush => {
            lift_park(store);
            return PushOutcome::NothingToPush;
        }
        TipPushed::AlreadyPushed => {
            lift_park(store);
            if let (true, None, Some(repo)) = (ctx.open_pr, &prior_pr, github_repo(&url)) {
                eprintln!(
                    "driver push: no pull request is recorded for this run; open it with: {}",
                    pr_command(&repo, head_of(&dest), &branch)
                );
            }
            return PushOutcome::AlreadyPushed;
        }
        TipPushed::FetchFailed { detail } | TipPushed::ScanFailed { detail } => {
            return PushOutcome::Failed { detail }
        }
        TipPushed::SecretFound(found) => {
            // The reports cannot hold a secret (`Finding` has nowhere to put one).
            eprintln!("{}", found.rendered);
            park(store, REASON_SECRET_DETECTED);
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
        pr: prior_pr.clone(),
        not_scanned: not_scanned.log_value(),
    };
    if let Some(line) = not_scanned.warning() {
        eprintln!("driver push: {line}");
    }
    if let Err(e) = store.record_push(&record) {
        eprintln!("driver push: the push succeeded but could not be recorded: {e}");
    }
    if ctx.open_pr && prior_pr.is_none() {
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
    /// The commit the work of the run started from. What came after it is scanned first,
    /// so that a long history cannot use up the budget before it. It excludes nothing.
    pub scan_base: Option<&'a str>,
    /// The sha the last successful push sent, if any: a tip equal to it is already
    /// pushed. It excludes nothing from the scan either.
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
    /// `git push` failed, or the remote could not be asked what it has; `detail` ends in
    /// git's last line with URL userinfo removed.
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
/// pushed, ask the remote what it has ([`fetch_remote_refs`]), scan the tip's whole tree
/// and every commit and blob the remote lacks (SAFE-03), then push it to `dest` from the
/// mirror to the pinned URL, one fixed refspec, no force. A remote that cannot be asked
/// ends in [`TipPushed::PushFailed`], with nothing scanned or sent. The planted-file gate
/// and the destination checks are the caller's and come first.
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

    let mirror = req.mirror;
    if let Err(detail) = fetch_remote_refs(mirror, req.url) {
        return TipPushed::PushFailed {
            detail: format!(
                "the remote could not be asked what it already has (nothing was pushed): {detail}"
            ),
        };
    }

    // SAFE-03: the whole tree of the tip first, then what leads up to it.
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
    let temp_dir = scan_dir.parent().unwrap_or(mirror);
    let commits =
        match history::scan_commits(mirror, &tip, req.scan_base, ScanLimits::default(), temp_dir) {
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

/// Copy the branches and tags of the push destination into [`REMOTE_REFS`], replacing what
/// an earlier push found there. They say what the remote already has, so an `Err` means
/// that this is not known and nothing may be pushed. It names the failed step and git's
/// last line, both without URL userinfo.
///
/// The destination is the one `git push <url>` resolves to: the host's `pushInsteadOf`
/// and `insteadOf` rules apply to it, once. git reads those for a configured remote only,
/// so the pinned URL is written into the mirror's own configuration for the question; the
/// push itself still names the pinned URL.
fn fetch_remote_refs(mirror: &Path, url: &str) -> Result<(), String> {
    let done = |step: &str, run: GitRun| {
        if run.success {
            Ok(run.stdout)
        } else {
            Err(format!("{step}: {}", run.last_error))
        }
    };
    let quick = |step: &str, args: &[&str]| done(step, git_mirror(mirror, args, GIT_QUICK));

    let asked_last = quick(
        "read the remote that was asked last",
        &[
            "config",
            "--local",
            "--default",
            "",
            "--get",
            REMOTE_URL_KEY,
        ],
    )?;
    if asked_last != url {
        // What another remote has says nothing about this one. Gone before the new URL is
        // on record, so an interruption between the two is made up for by the next push.
        let refs = quick(
            "list the refs of the remote that was asked last",
            &["for-each-ref", "--format=%(refname)", REMOTE_REFS],
        )?;
        for name in refs.lines() {
            quick(
                "drop a ref of the remote that was asked last",
                &["update-ref", "--no-deref", "-d", name],
            )?;
        }
        quick(
            "record the remote",
            &["config", "--local", "--replace-all", REMOTE_URL_KEY, url],
        )?;
    }
    let destination = quick(
        "resolve the push URL",
        &["remote", "get-url", "--push", REMOTE_NAME],
    )?;
    if !plausible_url(&destination) {
        return Err("the push URL does not resolve to a usable one".to_owned());
    }

    // The rewrite rules have been applied, and reading from the result would apply the
    // `insteadOf` ones once more. The longest match wins, so a rule for the whole URL that
    // changes nothing keeps it.
    let keep = format!("--config-env=url.{destination}.insteadOf={DESTINATION_ENV}");
    let env = [(DESTINATION_ENV, destination.as_str())];
    let at_destination = |args: &[&str], budget: Duration| {
        let mut full = os(&[&keep, "--git-dir"]);
        full.push(mirror.as_os_str().to_owned());
        full.extend(os(args));
        git_with_env(full, budget, &env)
    };
    // Except against another rule for exactly this URL.
    let read_from = done(
        "resolve the URL to read from",
        at_destination(&["ls-remote", "--get-url", &destination], GIT_QUICK),
    )?;
    if read_from != destination {
        return Err("git reads from another repository than it pushes to".to_owned());
    }
    let fetch = at_destination(
        &[
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "--no-recurse-submodules",
            &destination,
            &format!("+refs/heads/*:{REMOTE_REFS}/heads/*"),
            &format!("+refs/tags/*:{REMOTE_REFS}/tags/*"),
        ],
        GIT_PUSH,
    );
    done("fetch its branches and tags", fetch).map(drop)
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

/// The branch name of a destination ref.
fn head_of(dest: &str) -> &str {
    dest.strip_prefix("refs/heads/").unwrap_or(dest)
}

/// The command that opens the run's pull request by hand.
fn pr_command(repo: &str, head: &str, base: &str) -> String {
    let word = |value: &str| {
        let plain = !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c));
        if plain {
            value.to_owned()
        } else {
            shell_quote(OsStr::new(value))
        }
    };
    format!(
        "gh pr create --repo {} --head {} --base {}",
        word(repo),
        word(head),
        word(base)
    )
}

/// Open at most one pull request for a push, with `gh` on the host (D-26).
///
/// Only called with `driver.open_pr` on and no pull request recorded yet. A remote that
/// is not GitHub is skipped (`pr-skipped`). The attempt is recorded in the SAFE-06 ledger BEFORE
/// `gh` starts and the cap's verdict decides whether it does: over the per-run or
/// the rolling-window cap the PR is refused (`pr-refused`) and `gh` never starts.
/// A ledger that cannot be used refuses too (fail closed). When `gh` fails, the reason
/// and the command to run by hand go to stderr, because the attempt has used the run's
/// slot in the ledger. Every outcome is a LOG line; none of them changes whether the
/// push itself succeeded.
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

    let head = head_of(dest);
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
        None => {
            eprintln!(
                "driver push: the pull request was not opened: {detail}; open it with: {}",
                pr_command(&repo, head, base_branch)
            );
            log_event(store, "pr-failed", vec![("detail", Some(detail))]);
        }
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
    fn a_clone_read_never_fetches_lazily_and_a_project_read_still_may() {
        let repo = tempfile::tempdir().expect("repo");
        git_ok(repo.path(), &["init", "--quiet"]);
        let show = [
            "-c",
            "alias.show-env=!echo \"lazy=${GIT_NO_LAZY_FETCH-unset}\"",
            "show-env",
        ];
        let clone = git_in_clone(repo.path(), &show, GIT_QUICK);
        assert!(clone.success, "{}", clone.last_error);
        assert_eq!(clone.stdout, "lazy=1");
        let project = git_in(repo.path(), &show, GIT_QUICK);
        assert!(project.success, "{}", project.last_error);
        assert_eq!(project.stdout, "lazy=unset");
        // Everything a mirror-only call switches off is off here too.
        assert!(MIRROR_ONLY_ENV.iter().all(|v| AGENT_CLONE_ENV.contains(v)));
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

    /// A driver root and a project with these `git config` values.
    fn root_and_project(config: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir) {
        let root = tempfile::tempdir().expect("root");
        let project = tempfile::tempdir().expect("project");
        git_ok(project.path(), &["init", "--quiet"]);
        for (key, value) in config {
            git_ok(project.path(), &["config", key, value]);
        }
        (root, project)
    }

    #[test]
    fn a_pushurl_is_pinned_before_the_fetch_url() {
        let url = ("remote.origin.url", "https://github.com/up/r.git");
        for (pushurl, pinned) in [
            (None, Some("https://github.com/up/r.git")),
            (
                Some("https://github.com/fork/r.git"),
                Some("https://github.com/fork/r.git"),
            ),
            // Never the fetch URL in its place: that is another repository.
            (Some("ext::sh -c id"), None),
        ] {
            let mut config = vec![url];
            config.extend(pushurl.map(|value| ("remote.origin.pushurl", value)));
            let (root, project) = root_and_project(&config);
            let mirror = prepare_mirror(root.path(), project.path()).expect("mirror");
            assert_eq!(pinned_push_url(&mirror).as_deref(), pinned, "{pushurl:?}");
        }
    }

    #[test]
    fn an_interrupted_mirror_setup_is_repeated_and_leaves_nothing_behind() {
        let (root, project) =
            root_and_project(&[("remote.origin.url", "https://github.com/o/r.git")]);
        let mirror = mirror_path(root.path(), project.path());
        let parent = mirror.parent().expect("parent").to_owned();
        // A directory without `HEAD` where the mirror goes, and an abandoned staging one.
        fs::create_dir_all(mirror.join("objects")).expect("leftover");
        fs::create_dir_all(parent.join("mirror-setup-old/mirror.git")).expect("staging");
        prepare_mirror(root.path(), project.path()).expect("mirror");
        assert_eq!(
            pinned_push_url(&mirror).as_deref(),
            Some("https://github.com/o/r.git")
        );
        let mut names: Vec<_> = fs::read_dir(&parent)
            .expect("parent")
            .map(|e| e.expect("entry").file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["mirror-setup-old", MIRROR_DIR]);
    }

    #[test]
    fn a_pull_request_command_quotes_what_a_shell_would_read() {
        assert_eq!(
            pr_command("o/r", "gsd-auto/p28/r28", "work"),
            "gh pr create --repo o/r --head gsd-auto/p28/r28 --base work"
        );
        assert_eq!(
            pr_command("o/r", "h", "a$(id)'b"),
            "gh pr create --repo o/r --head h --base 'a$(id)'\\''b'"
        );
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
