//! The push step, a run's only way off the machine. It runs on the host from a launcher-owned bare
//! mirror with a push URL pinned before any sandbox existed, never from the driven checkout, whose
//! config and hooks the driver can rewrite.
//! One refspec into `refs/heads/gsd-auto/<alias>/<run-id>`, never forced, only for a finished,
//! unlocked run, after credential scans of the tip and every added commit.
//! Git data that is not the project's own is refused: git would push another repository's commits.
//! Synchronous: never call it from an `async fn`.

pub(crate) mod agent_clone;
mod history;
mod lfs;
pub(crate) mod own_git;
pub mod planted;
mod remote;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub(crate) use agent_clone::git_in_clone;
use anyhow::Context;
use chrono::{SecondsFormat, Utc};
use lfs::NotSent;
use own_git::{own_project_data, OwnGitData, UPLOAD_PACK_OF_PROJECT};
use regex::Regex;
use remote::Remote;
use serde_json::Value;

use super::config_dir::{run_state_dir_in, shell_quote};
use super::process::{
    run_bounded_with_stderr, run_bounded_with_stderr_env, run_capped, run_to_file,
};
use super::{scope, LauncherError};
use crate::bounded_output::BoundedOutput;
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
use crate::oneoff::lfs::Source;
use crate::state_reader::driver_frontmatter::RunStatus;
use crate::state_reader::git_host_dir::HostGitDir;
use crate::state_reader::git_ops::{GIT_HARDENING, GIT_REPO_ENV};

pub const MIRROR_DIR: &str = "mirror.git";

pub const KEY_LAUNCH_BRANCH: &str = "launch_branch";

/// Not set when the project had no commit.
pub const KEY_LAUNCH_START_SHA: &str = "launch_start_sha";

/// `true` when the first launch recorded neither because the git data was not the project's own;
/// the next launch records the branch.
pub const KEY_LAUNCH_UNREAD: &str = "launch_git_data_unread";

const PUSH_URL_KEY: &str = "gsdmm.pushUrl";

/// Where the LFS objects of a push go, recorded and kept as the push URL is.
const LFS_URL_KEY: &str = "gsdmm.lfsUrl";

const MAX_CAPTURED_LINE_CHARS: usize = 512;

/// `ext::` (run a command) is deliberately not one.
const ALLOWED_PROTOCOLS: &str = "file:git:http:https:ssh";

const TRANSPORT_ENV: [(&str, &str); 2] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ALLOW_PROTOCOL", ALLOWED_PROTOCOLS),
];

/// Reads and local writes (`config`, `rev-parse`, `init`, `worktree`).
pub(crate) const GIT_QUICK: Duration = Duration::from_secs(30);

/// Fetching the tip from the checkout into the mirror, and asking the remote what it has.
pub(crate) const GIT_FETCH: Duration = Duration::from_secs(120);

/// The push, and all fetches from the remote before it together.
const GIT_PUSH: Duration = Duration::from_secs(300);

/// `gh pr create`.
const GH_BUDGET: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// `sha` is the full commit id.
    Pushed { dest: String, sha: String },
    /// The tip is the one the last push sent, and the run's branch on the remote has it:
    /// nothing was done.
    AlreadyPushed,
    /// The branch is still at the commit the run started from, or it still has none.
    NothingToPush,
    /// The step declined; `reason` is a stable identifier.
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
            PushOutcome::AlreadyPushed => f.write_str(
                "already pushed: the tip is unchanged since the last push, and the remote has it",
            ),
            PushOutcome::NothingToPush => {
                f.write_str("nothing to push: the run added no commits to its branch")
            }
            PushOutcome::Refused { reason, detail } => write!(f, "refused ({reason}): {detail}"),
            PushOutcome::Failed { detail } => write!(f, "failed: {detail}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushContext {
    /// Canonical: the mirror is keyed by its hash.
    pub project: PathBuf,
    /// The namespace segment.
    pub alias: String,
    pub run_id: String,
    /// `dirs::data_local_dir()/gsd-meta-manager/driver`.
    pub driver_root: PathBuf,
    /// `preferences.driver.open_pr`: open a pull request after a push.
    pub open_pr: bool,
    pub policy: EnvelopePolicy,
}

/// The opt-in's caps, else the defaults.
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

/// Recognized: `git@github.com:o/r`, `ssh://git@github.com/o/r`,
/// `https://[user[:password]@]github.com/o/r`, with optional `.git` and `/`.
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

/// The namespace refusal; `Err` carries the reason.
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

/// What git would accept from `symbolic-ref`, minus anything that could end the ref or start an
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

/// Not option-shaped, not the `ext::` command transport, one line.
pub(crate) fn plausible_url(url: &str) -> bool {
    !url.is_empty()
        && url.len() <= 2048
        && !url.starts_with('-')
        && !url.to_ascii_lowercase().starts_with("ext::")
        && !url.chars().any(char::is_control)
}

/// Removes URL user information: git's error lines quote the URL, and the push URL may carry a
/// credential.
pub fn redact_urls(text: &str) -> String {
    static USERINFO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"://[^/@\s]+@").expect("static regex"));
    USERINFO.replace_all(text, "://").into_owned()
}

/// URL userinfo, then tokens and paths, then the cap: capping first could cut a token so the
/// patterns miss it.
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

/// A multi-pack-index may name a pack by path, so reads of an agent-written repository ignore it.
/// Not in [`GIT_HARDENING`]: maintenance in the user's project must see it.
const NO_MULTI_PACK_INDEX: [&str; 2] = ["-c", "core.multiPackIndex=false"];

/// Ignore replace refs and grafts (an empty name; `/dev/null` makes git print a hint). git then
/// treats graft-only objects as garbage, so a write in the user's project also needs
/// [`NO_MAINTENANCE`].
pub(crate) const COMMITS_AS_THEY_ARE: &[(&str, &str)] =
    &[("GIT_NO_REPLACE_OBJECTS", "1"), ("GIT_GRAFT_FILE", "")];

/// A commit-graph restates parents and trees, so decisions on agent-writable repos are read without
/// it. Not in [`GIT_HARDENING`]: the dashboard only shows, and only our git writes the mirror.
pub(crate) const NO_COMMIT_GRAPH: &[&str] = &["-c", "core.commitGraph=false"];

pub(crate) const NO_MAINTENANCE: &[&str] = &["-c", "maintenance.auto=false", "-c", "gc.auto=0"];

pub(crate) struct GitRun {
    pub(crate) success: bool,
    pub(crate) stdout: String,
    /// The last non-empty stderr line, or why there is none.
    pub(crate) last_error: String,
}

impl GitRun {
    /// The failed run of a call for which git was not run.
    pub(crate) fn not_run(why: &str) -> GitRun {
        GitRun {
            success: false,
            stdout: String::new(),
            last_error: redact_captured(why),
        }
    }
}

fn hardened_git_args(args: Vec<OsString>) -> Vec<OsString> {
    let mut full = os(GIT_HARDENING);
    full.extend(args);
    full
}

/// For steps on the mirror and driver-written tip: host git config off, or a `.gitattributes` in
/// that tree could run host-defined filters. Fetch and push keep it (credentials,
/// `safe.directory`).
const MIRROR_ONLY_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
];

/// Read-only subcommands, run with settings from a [`HostGitDir`]. `status` is deliberately not
/// one: it must see the same changed files as the user's own merge.
const PROJECT_READS: &[&str] = &[
    "cat-file",
    "diff",
    "for-each-ref",
    "log",
    "ls-files",
    "merge-base",
    "rev-list",
    "rev-parse",
    "show",
    "symbolic-ref",
];

/// With these `rev-parse` says where the repository is, so its real git directory is used.
const ASKS_THE_REPOSITORY: &[&str] = &[
    "--absolute-git-dir",
    "--git-common-dir",
    "--git-dir",
    "--git-path",
    "--show-toplevel",
];

fn read_project(args: &[OsString]) -> Option<&Path> {
    let [flag, dir, rest @ ..] = args else {
        return None;
    };
    if flag != "-C" {
        return None;
    }
    let at = subcommand_at(rest)?;
    let named = |word: &OsStr, list: &[&str]| list.iter().any(|name| word == *name);
    let asks_the_repository = rest[at] == "rev-parse"
        && rest[at + 1..]
            .iter()
            .any(|word| named(word, ASKS_THE_REPOSITORY));
    (named(&rest[at], PROJECT_READS) && !asks_the_repository).then_some(Path::new(dir))
}

/// Where the subcommand stands in `words`, the arguments behind `-C <dir>`.
fn subcommand_at(words: &[impl AsRef<OsStr>]) -> Option<usize> {
    let mut at = 0;
    loop {
        let word = words.get(at)?.as_ref();
        at += match word.as_encoded_bytes() {
            b"-c" => 2,
            [b'-', ..] => 1,
            _ => return Some(at),
        };
    }
}

/// `GIT_TERMINAL_PROMPT=0` so a prompt cannot hang the launcher, no `ext::` transport, always
/// [`GIT_HARDENING`]: the only path that starts a launcher `git`.
pub(crate) fn git(args: Vec<OsString>, budget: Duration) -> GitRun {
    git_with_env(args, budget, &[])
}

pub(crate) fn git_mirror_only(args: Vec<OsString>, budget: Duration) -> GitRun {
    git_with_env(args, budget, MIRROR_ONLY_ENV)
}

fn git_with_env(args: Vec<OsString>, budget: Duration, more_env: &[(&str, &str)]) -> GitRun {
    let call = match git_call(args, more_env) {
        Ok(call) => call,
        Err(run) => return run,
    };
    let ended = run_bounded_with_stderr("git", &call.args, None, &call.env(), budget);
    git_run_of(ended, budget)
}

/// Only the git directories of `own` are writable, so a name leading elsewhere is refused by the
/// file system. `own` must be [contained](OwnGitData::is_contained) and `bwrap` work.
pub(crate) fn git_writing_only_in(
    own: &OwnGitData,
    args: Vec<OsString>,
    budget: Duration,
) -> GitRun {
    let call = match git_call(args, &[]) {
        Ok(call) => call,
        Err(run) => return run,
    };
    let mut args = writing_only_in(own);
    args.extend(call.args.iter().cloned());
    // These variables are taken only from a program named git, and here that is `bwrap`.
    let ended =
        run_bounded_with_stderr_env("bwrap", &args, None, GIT_REPO_ENV, &call.env(), budget);
    git_run_of(ended, budget)
}

/// When the budget is over only `bwrap` is killed, and git ends with it.
fn writing_only_in(own: &OwnGitData) -> Vec<OsString> {
    let mut args = os(&["--ro-bind", "/", "/", "--dev", "/dev"]);
    let is_inside = own.git_dir.starts_with(&own.common_dir);
    let git_dir = (!is_inside).then_some(&own.git_dir);
    for dir in [Some(&own.common_dir), git_dir].into_iter().flatten() {
        args.extend(["--bind".into(), dir.into(), dir.into()]);
    }
    args.extend(os(&["--die-with-parent", "--", "git"]));
    args
}

fn git_run_of(ended: Option<(BoundedOutput, String)>, budget: Duration) -> GitRun {
    match ended {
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

/// Keep until git has ended: a project read's settings folder is deleted with it.
struct GitCall<'a> {
    args: Vec<OsString>,
    env: Vec<(&'a str, &'a str)>,
    settings_env: Vec<(&'static str, String)>,
    _settings: Option<HostGitDir>,
}

impl GitCall<'_> {
    fn env(&self) -> Vec<(&str, &str)> {
        let own = self.settings_env.iter();
        let own = own.map(|(name, value)| (*name, value.as_str()));
        self.env.iter().copied().chain(own).collect()
    }
}

/// One builder, so all git calls carry the same hardening. `Err` means the settings folder could
/// not be made and git is not run; calls with `more_env` are for the mirror or an agent's clone.
fn git_call<'a>(
    args: Vec<OsString>,
    more_env: &[(&'a str, &'a str)],
) -> Result<GitCall<'a>, GitRun> {
    let mut env: Vec<(&str, &str)> = TRANSPORT_ENV.to_vec();
    env.extend_from_slice(COMMITS_AS_THEY_ARE);
    env.extend_from_slice(more_env);
    let project = read_project(&args).filter(|_| more_env.is_empty());
    let (settings, settings_env) = match project.map(project_settings).transpose() {
        Ok(made) => made.map_or((None, Vec::new()), |(made, env)| (Some(made), env)),
        Err(error) => return Err(GitRun::not_run(&format!("{error:#}"))),
    };
    let args = match settings {
        Some(_) => {
            let mut full = os(&NO_MULTI_PACK_INDEX);
            full.extend(os(NO_COMMIT_GRAPH));
            full.extend(args);
            full
        }
        None => args,
    };
    Ok(GitCall {
        args: hardened_git_args(args),
        env,
        settings_env,
        _settings: settings,
    })
}

fn project_settings(project: &Path) -> anyhow::Result<(HostGitDir, Vec<(&'static str, String)>)> {
    let made = HostGitDir::for_project(project)?;
    let mut env = Vec::new();
    for (name, path) in made.env() {
        let text = path
            .to_str()
            .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
        env.push((name, text.to_owned()));
    }
    Ok((made, env))
}

pub(crate) struct CappedGitRun {
    pub(crate) success: bool,
    /// Lossy UTF-8, at most the byte cap, NOT trimmed.
    pub(crate) stdout: String,
    /// More output existed than the caps allowed; git was killed.
    pub(crate) truncated: bool,
    pub(crate) last_error: String,
}

/// A cap hit kills and reaps git. The host's git configuration is on, as for [`git`].
pub(crate) fn git_capped(
    args: Vec<OsString>,
    max_bytes: usize,
    max_lines: usize,
    budget: Duration,
) -> CappedGitRun {
    let call = match git_call(args, &[]) {
        Ok(call) => call,
        Err(run) => {
            return CappedGitRun {
                success: false,
                stdout: String::new(),
                truncated: false,
                last_error: run.last_error,
            }
        }
    };
    let env = call.env();
    match run_capped("git", &call.args, None, &env, max_bytes, max_lines, budget) {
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

/// `stdout` of the result is empty.
pub(crate) fn git_to_file(args: Vec<OsString>, out: fs::File, budget: Duration) -> GitRun {
    git_files(args, &[], None, out, budget)
}

pub(crate) fn git_from_file(
    args: Vec<OsString>,
    input: fs::File,
    out: fs::File,
    budget: Duration,
) -> GitRun {
    git_files(args, &[], Some(input), out, budget)
}

/// Host git configuration off; stdin from `input`, stdout into `out`.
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
    let call = match git_call(args, more_env) {
        Ok(call) => call,
        Err(run) => return run,
    };
    match run_to_file("git", &call.args, None, &call.env(), input, out, budget) {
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

pub(crate) fn git_mirror(mirror: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("--git-dir"), mirror.as_os_str().to_owned()];
    full.extend(os(args));
    git(full, budget)
}

pub(crate) fn git_in(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    full.extend(os(args));
    git(full, budget)
}

/// `<driver-root>/<hash8(project)>/mirror.git`.
pub fn mirror_path(driver_root: &Path, canonical_project: &Path) -> PathBuf {
    driver_root.join(hash8(canonical_project)).join(MIRROR_DIR)
}

/// An existing mirror keeps its pinned push URL: by a second launch a driver may have rewritten the
/// checkout. A new one is built aside and renamed last. Call at launch start, before any sandbox
/// exists.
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

/// `None` on a detached `HEAD` or a ref outside `refs/heads/`. Reads the full ref: the short form
/// becomes `heads/<name>` when a tag shares the name.
pub(crate) fn head_branch(dir: &Path) -> Option<String> {
    let head = git_in(dir, &["symbolic-ref", "-q", "HEAD"], GIT_QUICK);
    if !head.success {
        return None;
    }
    head.stdout.strip_prefix("refs/heads/").map(str::to_owned)
}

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
    for (record, keys) in [
        (PUSH_URL_KEY, &PUSH_URL_SOURCES[..]),
        (LFS_URL_KEY, &lfs::ADDRESS_KEYS[..]),
    ] {
        let set =
            first_set(canonical_project, keys).map_err(|detail| LauncherError::Spawn { detail })?;
        let Some((_, url)) = set.filter(|(_, url)| plausible_url(url)) else {
            continue;
        };
        let pinned = git_mirror(&staged, &["config", record, &url], GIT_QUICK);
        if !pinned.success {
            return Err(LauncherError::Spawn {
                detail: format!("record {record}: {}", pinned.last_error),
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

const PUSH_URL_SOURCES: [&str; 2] = ["remote.origin.pushurl", "remote.origin.url"];

/// The first of `keys` that is set in the project, with its value (the last). The caller looks at
/// whether that is usable, and never takes a later key in place of an unusable one. Read as
/// written: `insteadOf` can hold a credential and git applies it at push anyway. A failed read is
/// an error.
fn first_set(
    project: &Path,
    keys: &[&'static str],
) -> Result<Option<(&'static str, String)>, String> {
    first_set_by(keys, "the project", |args| {
        git_in(project, &[&["config"], args].concat(), GIT_QUICK)
    })
}

/// `read` runs `git config` with more arguments. An error says that it was to read `place`.
fn first_set_by(
    keys: &[&'static str],
    place: &str,
    read: impl Fn(&[&str]) -> GitRun,
) -> Result<Option<(&'static str, String)>, String> {
    for key in keys.iter().copied() {
        let value = read(&["--default", "", "--get", key]);
        if !value.success {
            return Err(format!("read {key} of {place}: {}", value.last_error));
        }
        if !value.stdout.is_empty() {
            return Ok(Some((key, value.stdout)));
        }
    }
    Ok(None)
}

pub(crate) fn no_push_remote_detail(mirror: &Path) -> String {
    format!(
        "no push URL was pinned when the push mirror was made at the project's first \
         launch; set remote.origin.url in the project, delete {} and launch again",
        mirror.display()
    )
}

/// `None` also when git could not say.
pub(crate) fn unborn_branch(canonical_project: &Path) -> Option<String> {
    head_branch(canonical_project)
        .filter(|name| plausible_branch(name))
        .filter(|name| branch_is_absent(canonical_project, name))
}

/// `false` when git could not say.
fn branch_is_absent(checkout: &Path, branch: &str) -> bool {
    let reference = format!("refs/heads/{branch}");
    let listed = git_in(
        checkout,
        &["for-each-ref", "--format=%(refname)", &reference],
        GIT_QUICK,
    );
    listed.success && !listed.stdout.lines().any(|name| name == reference)
}

/// The branch is `None` on a detached `HEAD`; the pair is `None` without a commit.
pub fn current_branch_and_sha(canonical_project: &Path) -> Option<(Option<String>, String)> {
    let head = git_in(canonical_project, &["rev-parse", "HEAD"], GIT_QUICK);
    if !head.success || !is_hex_sha(&head.stdout) {
        return None;
    }
    let branch = head_branch(canonical_project).filter(|name| plausible_branch(name));
    Some((branch, head.stdout))
}

/// A store error is reported, not fatal.
fn log_event(store: &mut RunStore, event: &'static str, kv: Vec<(&'static str, Option<String>)>) {
    if let Err(e) = store.log_launcher_event(event, kv) {
        eprintln!("driver push: could not log {event}: {e}");
    }
}

/// A store error is reported, not fatal.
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

/// Best effort.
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

/// The order is the decision, each step refusing before the next: finished status, branch, mirror,
/// destination, source safe, remote state, fetch, source again, credential scan, push, record.
/// `store` is held with the run lock.
pub fn push_run(ctx: &PushContext, store: &mut RunStore) -> PushOutcome {
    push_run_with(ctx, store, false)
}

/// `--ack-planted` is recorded first and never changes whether the push goes. The checkout is
/// compared before any `git-upload-pack` starts there, since findings decide its transport
/// ([`planted_in`]).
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
    if ack_planted {
        accept_planted(ctx, store);
    }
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

    let source = || project_as_source(ctx);
    let lfs_sources = match source() {
        Ok(own) => [Source::of_git_dir(&own.common_dir)],
        Err(not_served) => return refuse_source(store, not_served),
    };
    let (planted, may_complete_itself) = planted_in(ctx);
    if !planted.is_empty() {
        show_findings("planted", &planted);
        eprintln!(
            "driver push: git could act on {} finding(s) in the checkout; the push goes on and \
             starts none of them",
            planted.len()
        );
        log_event(
            store,
            "push-planted",
            vec![("findings", Some(planted.len().to_string()))],
        );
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
    // One pull request per run: a later push updates it, so its URL is kept.
    let prior_pr = prior.and_then(|(_, _, pr)| pr);
    let (tip, not_scanned) = match push_tip(&TipPush {
        mirror: &mirror,
        project: &ctx.project,
        url: &url,
        source: &source,
        may_complete_itself,
        upload_pack: None,
        branch: &branch,
        private_ref: &private_ref,
        dest: &dest,
        start_sha: start_sha.as_deref(),
        scan_base: start_sha.as_deref(),
        prior_pushed_sha: prior_pushed.as_deref(),
        scan_dir: &scan_dir,
        lfs_sources: &lfs_sources,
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
        TipPushed::NotServed(not_served) => return refuse_source(store, not_served),
        TipPushed::FetchFailed { detail } => {
            let is_absent = source().is_ok() && branch_is_absent(&ctx.project, &branch);
            let hint = match is_absent {
                true => String::new(),
                false => missing_objects_hint(&ctx.project, may_complete_itself),
            };
            return PushOutcome::Failed {
                detail: format!("{detail}{hint}"),
            };
        }
        TipPushed::ScanFailed { detail } => return PushOutcome::Failed { detail },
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
        TipPushed::LfsNotSent { detail } => {
            let reason = "lfs_objects_not_sent";
            return refuse_source(store, NotServed { reason, detail });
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

/// Asked anew each time: no run of this or an enclosing project may still write there, and the git
/// data must be the project's own.
fn project_as_source(ctx: &PushContext) -> Result<OwnGitData, NotServed> {
    let run_dir = ctx.project.join(DRIVERS_REL).join(&ctx.run_id);
    scope::units_of_driver_run(&run_dir)
        .and_then(|units| scope::gone(&units))
        .map_err(|detail| NotServed {
            reason: "run_scope_up",
            detail,
        })?;
    let run_id = ctx.run_id.as_str();
    let (root, project) = (&ctx.driver_root, &ctx.project);
    if let Some(other) = planted::across_runs::live_beside(root, project, Some(run_id)) {
        let again = format!("gsd-meta-manager driver push {} {run_id}", ctx.alias);
        return Err(NotServed::beside(&other, &again));
    }
    own_project_data(&ctx.driver_root, &ctx.project).map_err(NotServed::git_data)
}

/// The run keeps its status: once the reason is gone the same push goes.
fn refuse_source(store: &mut RunStore, not_served: NotServed) -> PushOutcome {
    let NotServed { reason, detail } = not_served;
    log_event(
        store,
        "push-refused",
        vec![
            ("reason", Some(reason.to_owned())),
            ("detail", Some(detail.clone())),
        ],
    );
    refused(reason, detail)
}

/// Why nothing is read from a checkout or clone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotServed {
    pub reason: &'static str,
    /// The entry or the run in the way, and the way out.
    pub detail: String,
}

impl NotServed {
    /// `again` is the command for this push.
    pub fn beside(other: &str, again: &str) -> NotServed {
        let other = crate::text::render_for_terminal(other);
        NotServed {
            reason: "driver_run_live",
            detail: format!(
                "the driver run {other} is or may be at work in the project, so nothing is sent \
                 from there now; after it ends, run `{again}`"
            ),
        }
    }

    pub fn git_data(detail: String) -> NotServed {
        NotServed {
            reason: "git_data_not_own",
            detail,
        }
    }
}

/// git's reason for a partial clone does not say an object is missing, so say how to complete it
/// (empty otherwise). The owner runs it with the project's settings; unless `is_known`, he is told
/// to check them first.
pub(crate) fn missing_objects_hint(project: &Path, is_known: bool) -> String {
    let made = HostGitDir::for_project(project).ok();
    let because = match &made {
        Some(made) if !made.is_partial_clone() => return String::new(),
        Some(_) => "because it is a partial clone",
        None => "if it is a partial clone",
    };
    let first = match is_known {
        true => "",
        false => {
            "look at what the planted-file check found there first, because that fetch uses the \
             project's own settings, then "
        }
    };
    // A name that a shell or git would take for something else is not put into a command.
    let is_plain = |name: &&str| {
        let is_word = |c: char| c.is_ascii_alphanumeric() || "._/-".contains(c);
        name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(is_word)
    };
    let remote = made.as_ref().and_then(HostGitDir::promisor_remote);
    let remote = remote.filter(is_plain).unwrap_or("<remote>");
    format!(
        "; objects may be missing in the project, {because}, and git fetches none while it \
         serves a push: {first}run `git fetch --refetch --no-filter {remote}` in the project, \
         then push again"
    )
}

/// A one-off run pushes through the same core.
pub(crate) struct TipPush<'a> {
    pub mirror: &'a Path,
    /// Only its git config is asked, for an LFS address.
    pub project: &'a Path,
    /// The push URL pinned in the mirror before any sandbox existed.
    pub url: &'a str,
    /// `Err` if it may not be read. [`push_tip`] asks right before reading there and again before
    /// using what arrived.
    pub source: &'a dyn Fn() -> Result<OwnGitData, NotServed>,
    /// `false` where the source's config may be an agent's, so reading it starts nothing. Only git
    /// before 2.45 uses a transport to fetch a missing object while serving
    /// ([`missing_objects_hint`]).
    pub may_complete_itself: bool,
    /// For a launcher-made clone only. A checkout's own `shallow` file can only hide commits, which
    /// are not sent either.
    pub upload_pack: Option<&'a OsStr>,
    /// Already checked by [`plausible_branch`].
    pub branch: &'a str,
    /// `refs/gsdmm/<run-id>`: the mirror ref the tip is fetched into.
    pub private_ref: &'a str,
    /// Already checked ([`dest_ref`]).
    pub dest: &'a str,
    /// The commit the run started from: a tip equal to it is nothing to push.
    pub start_sha: Option<&'a str>,
    /// Commits after it are scanned first, so a long history cannot use up the budget before them.
    /// It excludes nothing.
    pub scan_base: Option<&'a str>,
    /// A tip equal to it counts as pushed only if the remote's branch has it. Excludes nothing from
    /// the scan.
    pub prior_pushed_sha: Option<&'a str>,
    /// Where the SAFE-03 scan materializes the tip.
    pub scan_dir: &'a Path,
    /// Where the LFS objects that the commits name are looked for, in this order.
    pub lfs_sources: &'a [Source],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TipPushed {
    Pushed {
        sha: String,
        not_scanned: NotScanned,
    },
    /// The tip is the start commit.
    NothingToPush,
    /// The tip is what the last push sent, and `dest` on the remote has it.
    AlreadyPushed,
    /// A scan found credentials; nothing was pushed.
    SecretFound(SecretFound),
    /// The checkout may not be read; nothing was pushed.
    NotServed(NotServed),
    /// The branch could not be read or fetched from the checkout (the full message).
    FetchFailed { detail: String },
    /// The tip or its commits could not be read for the scan (the full message).
    ScanFailed { detail: String },
    /// An LFS object could not be sent, so nothing was pushed (the full message).
    LfsNotSent { detail: String },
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
    /// `not scanned: in the tip 2 too large; in the commits 3 over the budget`; `None` when there
    /// is nothing to warn about.
    pub fn warning(&self) -> Option<String> {
        Self::text(self.tip.warning(), self.commits.warning())
            .map(|text| format!("not scanned: {text}"))
    }

    /// Like the warning, with the binary files counted.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecretFound {
    pub in_tip: usize,
    /// Findings in the commits, blobs and file names the push would add.
    pub in_commits: usize,
    /// The branches and tags of the remote that the scan of the commits had to do
    /// without, because they could not be fetched.
    pub not_fetched: usize,
    /// They cannot hold a secret.
    pub rendered: String,
}

fn with_paths_for_report(report: &ScanReport) -> ScanReport {
    let mut fit = report.clone();
    let findings = fit.findings.iter_mut().map(|finding| &mut finding.path);
    for path in findings.chain(fit.skipped.iter_mut().map(|(path, _)| path)) {
        *path = history::path_for_report(&path.to_string_lossy()).into();
    }
    fit
}

impl SecretFound {
    fn of(tip: &ScanReport, commits: &ScanReport, not_fetched: usize) -> SecretFound {
        SecretFound {
            in_tip: tip.findings.len(),
            in_commits: commits.findings.len(),
            not_fetched,
            rendered: format!(
                "{}{}",
                with_paths_for_report(tip).render(),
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
            if self.not_fetched > 0 {
                text.push_str(&format!(
                    "; {} of the remote's branches and tags could not be fetched, so it may \
                     have some of these commits already, and the next push goes on fetching",
                    self.not_fetched
                ));
            }
        }
        text
    }
}

/// Look up the tip, ask the remote, fetch into the private ref, scan the tree and missing history,
/// send the LFS objects, push one refspec without force. Stops early when nothing is new; a remote that cannot be asked
/// gets nothing. The destination check is the caller's.
pub(crate) fn push_tip(req: &TipPush<'_>) -> TipPushed {
    let source = match (req.source)() {
        Ok(source) => source,
        Err(not_served) => return TipPushed::NotServed(not_served),
    };
    let tip = match checkout_tip(req, &source) {
        Ok(tip) => tip,
        Err(result) => return result,
    };
    if req.start_sha == Some(tip.as_str()) {
        return TipPushed::NothingToPush;
    }

    let mirror = req.mirror;
    let mut remote = match Remote::ask(mirror, req.url) {
        Ok(remote) => remote,
        Err(detail) => {
            return TipPushed::PushFailed {
                detail: format!(
                    "the remote could not be asked what it already has (nothing was pushed): \
                     {detail}"
                ),
            }
        }
    };
    let sent_before = req.prior_pushed_sha == Some(tip.as_str());
    if sent_before && remote.id_of(req.dest) == Some(tip.as_str()) {
        return TipPushed::AlreadyPushed;
    }
    let fetched = fetch_tip(req, &source, &tip);
    if let Err(not_served) = (req.source)() {
        forget_the_fetched_tip(req);
        return TipPushed::NotServed(not_served);
    }
    if let Err(detail) = fetched {
        return TipPushed::FetchFailed { detail };
    }

    let deadline = Instant::now() + GIT_PUSH;
    let temp_dir = req.scan_dir.parent().unwrap_or(mirror);
    let commits_unread = |detail: String| TipPushed::ScanFailed {
        detail: format!(
            "could not scan the added commits for credentials (nothing was pushed): {detail}"
        ),
    };
    if let Err(detail) = remote.look_up(temp_dir) {
        return commits_unread(detail);
    }
    if sent_before {
        match leads_back_to(&mut remote, req.dest, &tip, mirror, deadline, temp_dir) {
            Ok(true) => return TipPushed::AlreadyPushed,
            Ok(false) => {}
            Err(detail) => return commits_unread(detail),
        }
    }

    // The whole tree of the tip first, then what leads up to it.
    let scan_dir = req.scan_dir;
    remove_scan_dir(mirror, scan_dir);
    // Driver-written content is checked out with the host's git configuration off.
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
    let (mut commits, not_fetched) = match scan_added(req, &tip, &mut remote, deadline, temp_dir) {
        Ok(scanned) => scanned,
        Err(detail) => return commits_unread(detail),
    };
    let secrets = |commits: &ScanReport| {
        TipPushed::SecretFound(SecretFound::of(&report, commits, not_fetched))
    };
    if !report.is_clean() || !commits.is_clean() {
        return secrets(&commits);
    }
    match lfs::send(req, &remote, &tip, temp_dir) {
        Ok(objects) => lfs::add_report(&mut commits, objects),
        Err(NotSent::NotServed(not_served)) => return TipPushed::NotServed(not_served),
        Err(NotSent::Because(why)) => {
            let detail = format!("nothing was pushed: {why}");
            return TipPushed::LfsNotSent { detail };
        }
    }
    if !commits.is_clean() {
        return secrets(&commits);
    }

    // A fixed refspec, no force, from the mirror, to the pinned URL.
    let pushed = git(
        vec![
            "--git-dir".into(),
            mirror.as_os_str().to_owned(),
            "push".into(),
            "--quiet".into(),
            "--porcelain".into(),
            "--no-recurse-submodules".into(),
            req.url.into(),
            format!("{tip}:{}", req.dest).into(),
        ],
        GIT_PUSH,
    );
    if !pushed.success {
        // The remote's reason is on stdout; stderr only says that a ref was not pushed.
        let detail = if pushed.stdout.contains("(shallow update not allowed)") {
            SHALLOW_REFUSED.to_owned()
        } else {
            redact_urls(&pushed.last_error)
        };
        return TipPushed::PushFailed { detail };
    }
    TipPushed::Pushed {
        sha: tip,
        not_scanned: NotScanned {
            tip: report.skip_counts(),
            commits: commits.skip_counts(),
        },
    }
}

const SHALLOW_REFUSED: &str = "the project was cloned without its whole history, and the \
    remote does not have the part that is missing: fetch it from where the project was cloned \
    (`git fetch --unshallow <url>`), push the project's branch to the remote, then push the run \
    again";

/// Delete the private ref that [`fetch_tip`] wrote, best effort: every fetch replaces it.
fn forget_the_fetched_tip(req: &TipPush<'_>) {
    let args = ["update-ref", "--no-deref", "-d", req.private_ref];
    let _ = git_mirror(req.mirror, &args, GIT_QUICK);
}

/// A read of the checkout, with no transport unless it may complete itself.
fn read_of_the_checkout(
    req: &TipPush<'_>,
    source: &OwnGitData,
    command: &[&str],
    what: String,
) -> Vec<OsString> {
    let mut args = vec!["--git-dir".into(), req.mirror.as_os_str().to_owned()];
    args.extend(os(command));
    let upload_pack = match req.upload_pack {
        Some(option) => option,
        None if req.may_complete_itself => OsStr::new(UPLOAD_PACK_OF_PROJECT),
        None => OsStr::new(agent_clone::UPLOAD_PACK_WITHOUT_PROTOCOL),
    };
    args.push(upload_pack.to_owned());
    args.push(source.git_dir.as_os_str().to_owned());
    args.push(what.into());
    args
}

/// Only protocol version 2 says where a symbolic ref other than HEAD ends.
fn lookup_args(req: &TipPush<'_>, source: &OwnGitData) -> Vec<OsString> {
    let command = ["-c", "protocol.version=2", "ls-remote", "--symref"];
    read_of_the_checkout(req, source, &command, format!("refs/heads/{}", req.branch))
}

fn fetch_args(req: &TipPush<'_>, source: &OwnGitData) -> Vec<OsString> {
    let mut command = vec![
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-recurse-submodules",
        "--update-shallow",
    ];
    // The mirror then has the cuts of the source, and none that is left from an earlier push.
    // In a whole mirror this would be an error.
    if req.mirror.join("shallow").exists() {
        command.push("--unshallow");
    }
    let refspec = format!("+refs/heads/{}:{}", req.branch, req.private_ref);
    read_of_the_checkout(req, source, &command, refspec)
}

/// A branch may alias a branch; one ending elsewhere is not served: git also follows a name that is
/// no ref, and in a reftable only git sees that.
fn checkout_tip(req: &TipPush<'_>, source: &OwnGitData) -> Result<String, TipPushed> {
    let reference = format!("refs/heads/{}", req.branch);
    let failed = |why: &str| TipPushed::FetchFailed {
        detail: format!(
            "could not fetch branch {} from the checkout: {why}",
            req.branch
        ),
    };
    let listed = git(lookup_args(req, source), GIT_FETCH);
    if !listed.success {
        return Err(failed(&listed.last_error));
    }
    // git also lists refs whose name only ends in the one asked for.
    let lines = listed.stdout.lines().filter_map(|l| l.split_once('\t'));
    let mut lines = lines.filter(|(_, name)| *name == reference);
    let mut line = lines.next();
    if let Some(end) = line.and_then(|(says, _)| says.strip_prefix("ref: ")) {
        if !end.starts_with("refs/heads/") {
            return Err(TipPushed::NotServed(NotServed::git_data(format!(
                "the branch {} is a symbolic ref to {}, which is no branch, so it is not read; \
                 delete it, or set it to the commit it should have",
                req.branch,
                crate::text::render_for_terminal(end)
            ))));
        }
        line = lines.next();
    }
    match line {
        Some((sha, _)) if is_hex_sha(sha) => Ok(sha.to_owned()),
        Some(_) => Err(failed("git named no commit for it")),
        None => Err(failed("it does not exist there")),
    }
}

/// A shallow clone's cuts come along, so the push sends nothing the scan did not list. Without
/// `--update-shallow` git leaves the ref unchanged and still exits 0.
fn fetch_tip(req: &TipPush<'_>, source: &OwnGitData, tip: &str) -> Result<(), String> {
    let branch = req.branch;
    let fetch = git(fetch_args(req, source), GIT_FETCH);
    if !fetch.success {
        return Err(format!(
            "could not fetch branch {branch} from the checkout: {}",
            fetch.last_error
        ));
    }
    let arrived = git_mirror_only(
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
    if !arrived.success || arrived.stdout != tip {
        return Err(format!(
            "branch {branch} in the checkout and what arrived in the push mirror differ \
             (nothing was pushed); push again"
        ));
    }
    Ok(())
}

/// Whether the remote's `dest` moved on from `tip`, the commit the last push sent there.
fn leads_back_to(
    remote: &mut Remote,
    dest: &str,
    tip: &str,
    mirror: &Path,
    deadline: Instant,
    temp_dir: &Path,
) -> Result<bool, String> {
    let Some(there) = remote.id_of(dest).map(str::to_owned) else {
        return Ok(false);
    };
    remote.fetch_one(dest, deadline, temp_dir)?;
    // An `Err` also says that the commit did not arrive. The push then finds out.
    Ok(history::is_reached(mirror, tip, &[there], temp_dir).unwrap_or(false))
}

/// Returns the report and how many remote refs were still missing when that mattered. Commits after
/// `scan_base` are always read; more is fetched only if it could change the result.
fn scan_added(
    req: &TipPush<'_>,
    tip: &str,
    remote: &mut Remote,
    deadline: Instant,
    temp_dir: &Path,
) -> Result<(ScanReport, usize), String> {
    let mirror = req.mirror;
    let base_is_there = |remote: &Remote| {
        req.scan_base.is_some_and(|base| {
            history::is_reached(mirror, base, &remote.known_ids(), temp_dir).unwrap_or(false)
        })
    };
    let mut covered = base_is_there(remote);
    let likely = [
        Some(format!("refs/heads/{}", req.branch)),
        remote.default_branch().map(str::to_owned),
    ];
    for name in likely.iter().flatten() {
        if !covered {
            remote.fetch_one(name, deadline, temp_dir)?;
            covered = base_is_there(remote);
        }
    }

    let scan = |remote: &Remote| {
        let known = remote.known_ids();
        history::scan_commits(
            mirror,
            tip,
            req.scan_base,
            &known,
            ScanLimits::default(),
            temp_dir,
        )
    };
    let mut commits = scan(remote);
    let enough = match &commits {
        Ok(report) => report.is_clean() && (covered || report.skip_counts().warning().is_none()),
        Err(_) => false,
    };
    let missing = remote.missing();
    if enough || missing == 0 {
        return Ok((commits?, 0));
    }
    remote.fetch_rest(deadline, temp_dir)?;
    if remote.missing() < missing {
        commits = scan(remote);
    }
    Ok((commits?, remote.missing()))
}

pub(crate) fn pinned_push_url(mirror: &Path) -> Option<String> {
    if !mirror.join("HEAD").is_file() {
        return None;
    }
    let pinned = git_mirror(mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK);
    (pinned.success && plausible_url(&pinned.stdout)).then_some(pinned.stdout)
}

/// Findings git could act on now, against the run's baseline (strict without one), and whether git
/// there may complete itself: only with a baseline, no findings and nothing left open. Reads files
/// only.
fn planted_in(ctx: &PushContext) -> (Vec<planted::Finding>, bool) {
    let state_dir = run_state_dir_in(&ctx.driver_root, &ctx.project, &ctx.run_id);
    let baseline = planted::load_baseline(&state_dir).ok().flatten();
    let now = planted::snapshot(&ctx.project);
    let mut findings = planted::findings(baseline.as_ref(), &now, &ctx.project);
    findings.retain(planted::Finding::is_git_relevant);
    let is_the_owner_s = baseline.is_some()
        && findings.is_empty()
        && planted::across_runs::open_in(&ctx.driver_root, &ctx.project, &ctx.run_id)
            .is_ok_and(|open| open.is_empty());
    (findings, is_the_owner_s)
}

fn show_findings(word: &str, found: &[planted::Finding]) {
    for line in planted::render_bounded(found) {
        eprintln!("driver push: {word}: {line}");
    }
}

/// The push does not depend on it, so a failure is a warning.
fn accept_planted(ctx: &PushContext, store: &mut RunStore) {
    match planted::across_runs::accept(&ctx.driver_root, &ctx.project, &ctx.run_id) {
        Ok(found) if found.is_empty() => {}
        Ok(found) => {
            show_findings("accepted", &found);
            log_event(
                store,
                "push-ack-planted",
                vec![("findings", Some(found.len().to_string()))],
            );
        }
        Err(e) => eprintln!(
            "driver push: warning: the findings could not be accepted ({e}); the push goes on"
        ),
    }
}

/// One `https://` word, as `gh pr create` prints it.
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

fn head_of(dest: &str) -> &str {
    dest.strip_prefix("refs/heads/").unwrap_or(dest)
}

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

/// At most one PR, GitHub only. The attempt is recorded in the ledger BEFORE `gh` starts; a reached
/// cap or unusable ledger refuses (fail closed). No outcome changes whether the push succeeded.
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

/// Refuses (`run_live`) while a launcher holds the run lock, as it pushes itself at run end;
/// otherwise takes the lock.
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
    use crate::state_reader::git_ops::CommandRepo;

    /// Goes through `process.rs`: the launcher spawns only from there, tests included.
    pub(super) fn git_ok(dir: &Path, args: &[&str]) {
        let run = git_in(dir, args, GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
    }

    pub(super) fn git_says(dir: &Path, args: &[&str]) -> String {
        let run = git_in(dir, args, GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
        run.stdout
    }

    #[test]
    fn launcher_reads_of_a_project_use_the_folder() {
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        repo.assert_plain_git_runs_the_command();
        let root = repo.root();
        let lost = repo.lost.as_str();
        for subcommand in PROJECT_READS {
            // Arguments, and whether they need the object the repository lacks.
            let (args, needs_lost): (&[&str], bool) = match *subcommand {
                "cat-file" => (&["-p", lost], true),
                "diff" => (&["HEAD~1", "HEAD"], true),
                "for-each-ref" => (&[], false),
                "log" => (&["-p"], true),
                "ls-files" => (&["--others"], false),
                "merge-base" => (&["HEAD", "HEAD~1"], false),
                "rev-list" => (&["--count", "HEAD"], false),
                "rev-parse" => (&["HEAD"], false),
                "show" => (&["HEAD"], true),
                "symbolic-ref" => (&["HEAD"], false),
                other => panic!("no arguments for {other}"),
            };
            let run = git_in(&root, &[&[*subcommand], args].concat(), GIT_QUICK);
            assert!(!repo.command_ran(), "{subcommand} ran the command");
            assert_eq!(run.success, !needs_lost, "{subcommand}: {}", run.last_error);
            assert_eq!(
                run.last_error.contains(lost),
                needs_lost,
                "{subcommand}: {}",
                run.last_error
            );
        }
        repo.assert_plain_git_runs_the_command();
    }

    #[test]
    fn launcher_questions_to_the_real_repository_start_no_program() {
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        repo.assert_plain_git_runs_the_command();
        let root = repo.root();
        let mut questions: Vec<Vec<&str>> = vec![
            vec!["config", "--default", "", "--get", "remote.origin.url"],
            vec!["config", "user.name"],
            vec!["worktree", "list", "--porcelain", "-z"],
            vec!["check-ref-format", "--branch", "side"],
        ];
        for option in ASKS_THE_REPOSITORY {
            let name = (*option == "--git-path").then_some("MERGE_HEAD");
            questions.push(["rev-parse", option].into_iter().chain(name).collect());
        }
        for args in questions {
            let run = git_in(&root, &args, GIT_QUICK);
            assert!(!repo.command_ran(), "{args:?} ran the command");
            assert!(
                run.success && !run.stdout.is_empty(),
                "{args:?}: {}",
                run.last_error
            );
        }

        let copies = tempfile::tempdir().expect("dir");
        let copy = copies.path().join("copy");
        // Without the checkout, which needs the object the repository lacks.
        let mut args = os(&["clone", "--no-hardlinks", "--quiet", "--no-checkout"]);
        args.extend([root.into_os_string(), copy.as_os_str().to_owned()]);
        let run = git(args, GIT_QUICK);
        assert!(!repo.command_ran(), "the clone ran the command");
        assert!(
            run.success && copy.join(".git/HEAD").is_file(),
            "{}",
            run.last_error
        );
        repo.assert_plain_git_runs_the_command();
    }

    #[test]
    fn a_read_whose_folder_cannot_be_made_is_a_failed_run_with_the_reason() {
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        let root = repo.root();
        let show = |what: &str| -> Vec<OsString> {
            vec![
                "-C".into(),
                root.as_os_str().to_owned(),
                "log".into(),
                what.into(),
            ]
        };
        assert!(git(show("-1"), GIT_QUICK).success);
        fs::write(root.join(".git/config"), "[core\n").expect("config");
        let run = git(show("-1"), GIT_QUICK);
        assert!(
            !run.success && run.last_error.contains("config"),
            "{}",
            run.last_error
        );
        let run = git_capped(show("-1"), 4096, 16, GIT_QUICK);
        assert!(
            !run.success && run.last_error.contains("config"),
            "{}",
            run.last_error
        );
        let out = tempfile::tempfile().expect("file");
        let run = git_to_file(show("-1"), out, GIT_QUICK);
        assert!(
            !run.success && run.last_error.contains("config"),
            "{}",
            run.last_error
        );
    }

    #[test]
    fn only_reads_of_a_project_get_a_folder() {
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        let root = repo.root();
        let names = |args: &[&str], more_env: &[(&str, &str)]| -> Vec<String> {
            let mut full = vec![OsString::from("-C"), root.as_os_str().to_owned()];
            full.extend(os(args));
            let call = git_call(full, more_env).unwrap_or_else(|run| panic!("{}", run.last_error));
            call.env()
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect()
        };
        let common = [
            "GIT_TERMINAL_PROMPT",
            "GIT_ALLOW_PROTOCOL",
            "GIT_NO_REPLACE_OBJECTS",
            "GIT_GRAFT_FILE",
        ];
        let with_folder = [&common[..], &["GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY"]].concat();
        for read in [
            &["rev-parse", "HEAD"][..],
            &["-c", "core.quotePath=false", "diff", "HEAD"],
            &["--literal-pathspecs", "ls-files"],
        ] {
            assert_eq!(names(read, &[]), with_folder, "{read:?}");
        }
        for other in [
            &["status", "--porcelain"][..],
            &["update-ref", "refs/heads/x", "HEAD"],
            &["rev-parse", "--git-path", "MERGE_HEAD"],
            &["config", "--get", "diff"],
        ] {
            assert_eq!(names(other, &[]), common, "{other:?}");
        }
        let clone: Vec<&str> = agent_clone::AGENT_CLONE_ENV
            .iter()
            .map(|(name, _)| *name)
            .collect();
        let wanted = [&common[..], &clone].concat();
        assert_eq!(
            names(&["rev-parse", "HEAD"], agent_clone::AGENT_CLONE_ENV),
            wanted
        );
        let mirror = [
            OsString::from("--git-dir"),
            root.into_os_string(),
            "log".into(),
        ];
        assert_eq!(read_project(&mirror), None);
    }

    /// A project with one commit on `work`, the bare remote that has it, and the mirror.
    pub(super) struct PushSetup {
        pub dir: tempfile::TempDir,
        pub start: String,
        pub mirror: PathBuf,
    }

    pub(super) const RUN_REF: &str = "refs/heads/gsd-auto/a/r";

    impl PushSetup {
        pub fn new() -> PushSetup {
            let dir = tempfile::tempdir().expect("dir");
            let remote = dir.path().join("remote.git");
            git_ok(dir.path(), &["init", "--bare", "--quiet", "remote.git"]);
            git_ok(dir.path(), &["init", "--quiet", "-b", "work", "project"]);
            let project = dir.path().join("project");
            Self::identify(&project);
            let url = format!("file://{}", remote.display());
            git_ok(&project, &["remote", "add", "origin", &url]);
            let start = Self::commit(&project, "README");
            git_ok(&project, &["push", "--quiet", "origin", "work"]);
            let mirror = prepare_mirror(&dir.path().join("driver"), &project).expect("mirror");
            PushSetup { dir, start, mirror }
        }

        pub fn identify(repo: &Path) {
            git_ok(repo, &["config", "user.name", "t"]);
            git_ok(repo, &["config", "user.email", "t@example.invalid"]);
            git_ok(repo, &["config", "commit.gpgsign", "false"]);
        }

        pub fn project(&self) -> PathBuf {
            self.dir.path().join("project")
        }

        pub fn remote(&self) -> PathBuf {
            self.dir.path().join("remote.git")
        }

        /// Add a file called `name` to `repo` and return the commit.
        pub fn commit(repo: &Path, name: &str) -> String {
            fs::write(repo.join(name), format!("{name}\n")).expect("file");
            git_ok(repo, &["add", name]);
            git_ok(repo, &["commit", "--quiet", "-m", name]);
            git_says(repo, &["rev-parse", "HEAD"])
        }

        /// Another clone of the remote, on `branch`.
        fn other(&self, branch: &str) -> PathBuf {
            let url = format!("file://{}", self.remote().display());
            git_ok(
                self.dir.path(),
                &["clone", "--quiet", "-b", branch, &url, "other"],
            );
            let other = self.dir.path().join("other");
            Self::identify(&other);
            other
        }

        fn source(&self) -> Result<OwnGitData, NotServed> {
            own_project_data(&self.dir.path().join("driver"), &self.project())
                .map_err(NotServed::git_data)
        }

        fn push(&self, branch: &str, prior: Option<&str>) -> TipPushed {
            self.push_with_objects_of(&[], branch, prior)
        }

        /// The LFS objects come from `clones`, then from the project.
        pub fn push_with_objects_of(
            &self,
            clones: &[PathBuf],
            branch: &str,
            prior: Option<&str>,
        ) -> TipPushed {
            let mut lfs_sources: Vec<Source> = clones.iter().map(|c| Source::of_clone(c)).collect();
            lfs_sources.push(Source::of_git_dir(&self.project().join(".git")));
            push_tip(&TipPush {
                mirror: &self.mirror,
                project: &self.project(),
                url: &pinned_push_url(&self.mirror).expect("pinned"),
                source: &|| self.source(),
                may_complete_itself: false,
                upload_pack: None,
                branch,
                private_ref: "refs/gsdmm/r",
                dest: RUN_REF,
                start_sha: Some(&self.start),
                scan_base: Some(&self.start),
                prior_pushed_sha: prior,
                scan_dir: &self.mirror.with_file_name("scan-r"),
                lfs_sources: &lfs_sources,
            })
        }

        fn pushed(&self, prior: Option<&str>) -> String {
            match self.push("work", prior) {
                TipPushed::Pushed { sha, .. } => sha,
                other => panic!("not pushed: {other:?}"),
            }
        }
    }

    /// A plain fetch leaves such a tip out, says so in a warning and succeeds.
    #[test]
    fn a_tip_with_a_shallow_merge_is_sent_and_not_taken_for_the_last_one() {
        let setup = PushSetup::new();
        let project = setup.project();
        let first = PushSetup::commit(&project, "feature");
        assert_eq!(setup.pushed(None), first);

        let other = setup.other("work");
        PushSetup::commit(&other, "one");
        PushSetup::commit(&other, "two");
        git_ok(&other, &["push", "--quiet", "origin", "work"]);
        git_ok(
            &project,
            &["fetch", "--quiet", "--depth=1", "origin", "work"],
        );
        git_ok(
            &project,
            &[
                "merge",
                "--quiet",
                "--no-edit",
                "--allow-unrelated-histories",
                "FETCH_HEAD",
            ],
        );
        let tip = git_says(&project, &["rev-parse", "work"]);

        assert_eq!(setup.pushed(Some(&first)), tip);
        assert_eq!(git_says(&setup.remote(), &["rev-parse", RUN_REF]), tip);
    }

    /// `project` has a remote that has the objects it lacks, and lacks the blob of `file`.
    /// Returns the file that is there once that remote was asked.
    fn lack(setup: &PushSetup, project: &Path, file: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = setup.dir.path();
        let (lender, asked) = (dir.join("lender.git"), dir.join("asked"));
        let to = lender.to_str().expect("path");
        git_ok(
            dir,
            &[
                "clone",
                "--quiet",
                "--bare",
                project.to_str().expect("path"),
                to,
            ],
        );
        git_ok(&lender, &["config", "uploadpack.allowFilter", "true"]);
        git_ok(
            &lender,
            &["config", "uploadpack.allowAnySHA1InWant", "true"],
        );
        let program = dir.join("lend.sh");
        let text = format!(
            "#!/bin/sh\necho >'{}'\nexec git-upload-pack \"$@\"\n",
            asked.display()
        );
        fs::write(&program, text).expect("program");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("mode");
        for (key, value) in [
            ("core.repositoryFormatVersion", "1"),
            ("extensions.partialClone", "lender"),
            ("remote.lender.promisor", "true"),
            ("remote.lender.url", to),
            ("remote.lender.uploadpack", program.to_str().expect("path")),
        ] {
            git_ok(project, &["config", key, value]);
        }
        let blob = git_says(project, &["rev-parse", &format!("HEAD:{file}")]);
        let objects = project.join(".git/objects");
        fs::remove_file(objects.join(&blob[..2]).join(&blob[2..])).expect("a loose object");
        asked
    }

    #[test]
    fn a_push_of_a_one_off_has_its_repository_ask_no_other_for_objects() {
        let setup = PushSetup::new();
        let project = setup.project();
        PushSetup::commit(&project, "feature");
        let asked = lack(&setup, &project, "feature");
        let pushed = setup.push("work", None);
        assert!(!asked.exists(), "{pushed:?}");
        assert!(
            matches!(pushed, TipPushed::FetchFailed { .. }),
            "{pushed:?}"
        );
    }

    /// `index`, a multi-pack-index of one pack, with `name` for that pack. git checks neither
    /// the name nor the hash at the end when it loads the file.
    fn with_pack_name(index: &[u8], name: &str) -> Vec<u8> {
        const HEADER: usize = 12;
        const ROW: usize = 12;
        let chunks = usize::from(index[6]);
        let row = |n: usize| &index[HEADER + n * ROW..][..ROW];
        let start = |n: usize| {
            let offset = row(n)[4..].try_into().expect("8 bytes");
            usize::try_from(u64::from_be_bytes(offset)).expect("an offset")
        };
        let mut head = index[..HEADER].to_vec();
        let mut body = Vec::new();
        let first = HEADER + (chunks + 1) * ROW;
        for n in 0..=chunks {
            head.extend_from_slice(&row(n)[..4]);
            head.extend_from_slice(&((first + body.len()) as u64).to_be_bytes());
            if n == chunks {
                body.extend_from_slice(&index[start(n)..]);
            } else if &row(n)[..4] == b"PNAM" {
                body.extend_from_slice(name.as_bytes());
                body.resize(body.len() + 4 - name.len() % 4, 0);
            } else {
                body.extend_from_slice(&index[start(n)..start(n + 1)]);
            }
        }
        [head, body].concat()
    }

    #[test]
    fn a_pack_elsewhere_that_an_index_names_is_not_served() {
        let setup = PushSetup::new();
        let (project, other) = (setup.project(), setup.dir.path().join("elsewhere"));
        git_ok(
            setup.dir.path(),
            &["init", "--quiet", "-b", "work", "elsewhere"],
        );
        PushSetup::identify(&other);
        let foreign = PushSetup::commit(&other, "private.txt");
        git_ok(&other, &["repack", "--quiet", "-a", "-d"]);
        git_ok(&other, &["multi-pack-index", "write"]);
        let packs = other.join(".git/objects/pack");
        let pack = fs::read_dir(&packs)
            .expect("packs")
            .map(|entry| entry.expect("entry").path())
            .find(|path| path.extension().is_some_and(|e| e == "idx"))
            .expect("one pack");
        let index = fs::read(packs.join("multi-pack-index")).expect("index");
        let named = format!(
            "../../../../elsewhere/.git/objects/pack/{}",
            pack.file_name().expect("name").to_string_lossy()
        );
        let at = project.join(".git/objects/pack");
        fs::write(at.join("multi-pack-index"), with_pack_name(&index, &named)).expect("write");
        fs::write(project.join(".git/refs/heads/work"), format!("{foreign}\n")).expect("ref");

        // The index is no entry that leads out of the git data. What reads it ignores it.
        let git_dir = setup.source().expect("its own").git_dir;
        let fetch = |upload_pack: &str, to: &str| {
            let mut args = vec!["--git-dir".into(), setup.mirror.as_os_str().to_owned()];
            args.extend(os(&["fetch", "--quiet", "--no-tags", upload_pack]));
            args.extend([git_dir.as_os_str().to_owned(), to.into()]);
            git(args, GIT_FETCH)
        };
        for (n, option) in [
            UPLOAD_PACK_OF_PROJECT,
            agent_clone::UPLOAD_PACK_WITHOUT_PROTOCOL,
        ]
        .into_iter()
        .enumerate()
        {
            let fetched = fetch(option, &format!("refs/heads/work:refs/x{n}"));
            assert!(!fetched.success, "{option}");
        }
        // Last: after it the mirror has the commit.
        let plain = fetch(
            "--upload-pack=git upload-pack --strict",
            "refs/heads/work:refs/control",
        );
        assert!(plain.success, "the control: {}", plain.last_error);

        let show = ["cat-file", "-p", &foreign];
        assert!(!git_in(&project, &show, GIT_QUICK).success);
        assert!(!agent_clone::git_in_clone(&project, &show, GIT_QUICK).success);
        let mut plain = vec!["--git-dir".into(), git_dir.into_os_string()];
        plain.extend(os(&show));
        let plain = git(plain, GIT_QUICK);
        assert!(plain.success, "the control: {}", plain.last_error);
    }

    #[test]
    fn a_confined_git_may_write_in_two_directories_only() {
        for (git_dir, bound) in [
            ("/data/common", "--bind /data/common /data/common"),
            (
                "/data/common/worktrees/side",
                "--bind /data/common /data/common",
            ),
            (
                "/data/common-2",
                "--bind /data/common /data/common --bind /data/common-2 /data/common-2",
            ),
        ] {
            let own = OwnGitData {
                root: "/project".into(),
                git_dir: git_dir.into(),
                common_dir: "/data/common".into(),
                is_contained: true,
            };
            let expected = format!("--ro-bind / / --dev /dev {bound} --die-with-parent -- git");
            let expected: Vec<&str> = expected.split(' ').collect();
            assert_eq!(writing_only_in(&own), os(&expected), "{git_dir}");
        }
    }

    #[test]
    fn both_reads_of_a_push_ask_no_other_repository() {
        let partial = agent_clone::PartialClone::new();
        let mirror = partial.receiver();
        let source = OwnGitData {
            root: partial.clone.clone(),
            git_dir: partial.clone.join(".git"),
            common_dir: partial.clone.join(".git"),
            is_contained: false,
        };
        type Args = fn(&TipPush<'_>, &OwnGitData) -> Vec<OsString>;
        let run = |may_complete_itself: bool, args: Args| {
            let req = TipPush {
                mirror: &mirror,
                project: &partial.clone,
                url: "file:///nowhere",
                source: &|| Ok(source.clone()),
                may_complete_itself,
                upload_pack: None,
                branch: "main",
                private_ref: "refs/gsdmm/r",
                dest: RUN_REF,
                start_sha: None,
                scan_base: None,
                prior_pushed_sha: None,
                scan_dir: &mirror.with_file_name("scan"),
                lfs_sources: &[],
            };
            let run = git_with_env(
                args(&req, &source),
                GIT_QUICK,
                &[("GIT_NO_LAZY_FETCH", "0")],
            );
            (run, partial.asked())
        };
        let (lookup, asked) = run(false, lookup_args);
        assert!(!asked, "{}", lookup.last_error);
        assert!(
            lookup.stdout.contains("refs/heads/main"),
            "{}",
            lookup.stdout
        );
        let (fetch, asked) = run(false, fetch_args);
        assert!(!asked && !fetch.success, "{}", fetch.last_error);
        assert!(run(true, lookup_args).1, "the control");
        assert!(run(true, fetch_args).1, "the control");
    }

    #[test]
    fn the_checkout_side_gets_a_protocol_only_when_nothing_was_found() {
        use planted::across_runs;
        let setup = PushSetup::new();
        let project = fs::canonicalize(setup.project()).expect("path");
        let ctx = PushContext {
            project: project.clone(),
            alias: "a".to_owned(),
            run_id: "r".to_owned(),
            driver_root: setup.dir.path().join("driver"),
            open_pr: false,
            policy: policy_for(None),
        };
        let may_complete_itself = || planted_in(&ctx).1;
        assert!(!may_complete_itself(), "without a baseline");

        across_runs::begin(&ctx.driver_root, &project, "r");
        across_runs::settle(&ctx.driver_root, &project, "r").expect("settle");
        assert!(may_complete_itself(), "compared and clean");

        let config = project.join(".git/config");
        let text = fs::read(&config).expect("config");
        git_ok(&project, &["config", "alias.st", "status"]);
        assert!(!may_complete_itself(), "with a finding");
        fs::write(&config, text).expect("as it was");
        assert!(may_complete_itself(), "clean again");

        let record = setup.mirror.with_file_name(across_runs::RECORD_FILE);
        fs::write(record, "{").expect("record");
        assert!(!may_complete_itself(), "with a record that does not parse");
    }

    #[test]
    fn a_run_branch_with_commits_on_top_is_already_pushed() {
        let setup = PushSetup::new();
        let tip = PushSetup::commit(&setup.project(), "feature");
        assert_eq!(setup.pushed(None), tip);
        assert_eq!(setup.push("work", Some(&tip)), TipPushed::AlreadyPushed);

        let branch = head_of(RUN_REF);
        let other = setup.other(branch);
        PushSetup::commit(&other, "review");
        git_ok(&other, &["push", "--quiet", "origin", branch]);
        assert_eq!(setup.push("work", Some(&tip)), TipPushed::AlreadyPushed);
    }

    #[test]
    fn a_tip_at_the_start_commit_needs_no_remote() {
        let setup = PushSetup::new();
        fs::remove_dir_all(setup.remote()).expect("remove the remote");
        assert_eq!(setup.push("work", None), TipPushed::NothingToPush);
    }

    #[test]
    fn a_branch_that_is_not_there_is_named() {
        let setup = PushSetup::new();
        let TipPushed::FetchFailed { detail } = setup.push("gone", None) else {
            panic!("a branch that does not exist was pushed");
        };
        assert!(detail.contains("branch gone"), "{detail}");
    }

    #[test]
    fn the_hint_about_missing_objects_is_for_a_partial_clone() {
        let setup = PushSetup::new();
        let project = setup.project();
        assert_eq!(missing_objects_hint(&project, true), "");
        assert_eq!(missing_objects_hint(&project, false), "");

        let look_first = "look at what the planted-file check found";
        git_ok(&project, &["config", "remote.away.promisor", "true"]);
        let known = missing_objects_hint(&project, true);
        assert!(known.contains("because it is a partial clone"), "{known}");
        assert!(known.contains("--no-filter away`"), "{known}");
        assert!(!known.contains(look_first), "{known}");
        let found = missing_objects_hint(&project, false);
        let order = found.find(look_first).zip(found.find("run `git fetch"));
        assert!(order.is_some_and(|(look, run)| look < run), "{found}");

        // No remote is named when it could be another one or is no plain word.
        git_ok(&project, &["config", "remote.other.promisor", "true"]);
        let two = missing_objects_hint(&project, true);
        assert!(two.contains("--no-filter <remote>`"), "{two}");
        for name in ["-x", "a b", "a`b", "x::y"] {
            for key in ["remote.away", "remote.other"] {
                let _ = git_in(&project, &["config", "--remove-section", key], GIT_QUICK);
            }
            let key = format!("remote.{name}.promisor");
            git_ok(&project, &["config", &key, "true"]);
            let said = missing_objects_hint(&project, true);
            assert!(said.contains("--no-filter <remote>`"), "{name}: {said}");
            let section = format!("remote.{name}");
            git_ok(&project, &["config", "--remove-section", &section]);
        }

        fs::write(project.join(".git/config"), "[core").expect("config");
        let unread = missing_objects_hint(&project, true);
        assert!(unread.contains("if it is a partial clone"), "{unread}");
        assert!(unread.contains("--no-filter <remote>`"), "{unread}");
    }

    #[test]
    fn a_branch_is_absent_only_when_git_says_so() {
        let setup = PushSetup::new();
        let project = setup.project();
        assert!(!branch_is_absent(&project, "work"));
        assert!(branch_is_absent(&project, "gone"));
        // Not even a prefix of an existing name is taken for it.
        git_ok(&project, &["branch", "topic/one"]);
        assert!(branch_is_absent(&project, "topic"));
        let nowhere = setup.dir.path().join("no-repository");
        fs::create_dir(&nowhere).expect("folder");
        assert!(!git_in(&nowhere, &["rev-parse", "HEAD"], GIT_QUICK).success);
        assert!(
            !branch_is_absent(&nowhere, "work"),
            "a git that fails has not said that the branch is absent"
        );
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
    fn every_launcher_git_reads_the_commits_as_they_are() {
        let dir = tempfile::tempdir().expect("dir");
        let repo = dir.path().join("repo");
        git_ok(dir.path(), &["init", "--quiet", "repo"]);
        PushSetup::identify(&repo);
        let [first, second, third, fourth] =
            ["1", "2", "3", "4"].map(|name| PushSetup::commit(&repo, name));
        git_ok(&repo, &["replace", "--graft", &fourth, &first]);
        let info = repo.join(".git/info");
        fs::create_dir_all(&info).expect("folder");
        fs::write(info.join("grafts"), format!("{third} {first}\n")).expect("graft");

        let git_dir = repo.join(".git");
        type Reads<'a> = &'a dyn Fn(&[&str]) -> GitRun;
        let readers: [(&str, Reads); 4] = [
            ("the project", &|args| git_in(&repo, args, GIT_QUICK)),
            ("the mirror", &|args| git_mirror(&git_dir, args, GIT_QUICK)),
            ("a clone", &|args| git_in_clone(&repo, args, GIT_QUICK)),
            ("the proof", &|args| {
                agent_clone::git_for_the_removal_proof(&repo, args, GIT_QUICK)
            }),
        ];
        for (commit, parent) in [(&third, &second), (&fourth, &third)] {
            let ask = ["rev-list", "--parents", "-n", "1", commit];
            let line = |parent: &str| format!("{commit} {parent}");
            for (name, reads) in readers {
                let run = reads(&ask);
                assert_eq!(run.stdout, line(parent), "{name}: {}", run.last_error);
                assert_eq!(run.last_error, "", "{name}");
            }
            let mut plain = os(&["-C", repo.to_str().expect("path")]);
            plain.extend(os(&ask));
            let ran = run_bounded_with_stderr("git", &plain, None, &[], GIT_QUICK);
            let said = ran.expect("git runs").0.stdout;
            assert_eq!(
                String::from_utf8_lossy(&said).trim(),
                line(&first),
                "control"
            );
        }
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
        // The host's global and system git config (a git-lfs filter, say) is invisible to checkouts
        // of driver-written content.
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
        // A cap applied first would cut the token and leave a prefix the patterns miss. Assembled
        // here so this file holds no token-shaped literal.
        let secret = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
        let line = format!("{} ghp_{secret} tail", "x".repeat(500));
        let out = redact_captured(&line);
        // 500 'x', a space and the 4-char prefix leave 7 of the 512 for the secret: capping first
        // would keep exactly those 7.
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
            not_fetched: 0,
            rendered: String::new(),
        };
        assert!(!found(1, 0).refusal().contains("rewrite"));
        assert!(found(0, 1).refusal().contains("rewrite the run's branch"));
    }

    #[test]
    fn a_report_shows_paths_without_the_credentials_in_them() {
        let token = format!("ghp_{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345");
        let finding = |path: &str, line, rule| crate::envelope::scan::Finding {
            path: path.into(),
            line,
            rule,
        };
        let mut tip = ScanReport {
            findings: vec![
                finding("docs/a-home-page.png", 7, "aws"),
                finding("src/API_KEY", 12, "env"),
                finding(&format!("cache-{token}/x.txt"), 3, "gh"),
            ],
            ..ScanReport::default()
        };
        let binary = crate::envelope::scan::SkipReason::Binary;
        tip.skip(format!("{token}.bin").into(), binary);
        let found = SecretFound::of(&tip, &ScanReport::default(), 0);
        for line in [
            "    docs/a-home-page.png:7  rule=aws\n",
            "    src/API_KEY:12  rule=env\n",
            "    cache-[REDACTED:credential]/x.txt:3  rule=gh\n",
            "    [REDACTED:credential].bin  binary",
        ] {
            assert!(
                found.rendered.contains(line),
                "{line:?}: {}",
                found.rendered
            );
        }
        assert!(!found.rendered.contains(&token));
        assert_eq!((found.in_tip, found.in_commits), (3, 0));
    }

    #[test]
    fn a_refusal_names_missing_branches_only_when_they_could_change_it() {
        let refusal = |in_tip, in_commits, not_fetched| {
            SecretFound {
                in_tip,
                in_commits,
                not_fetched,
                rendered: String::new(),
            }
            .refusal()
        };
        let missing = "2 of the remote's branches and tags could not be fetched";
        assert!(refusal(1, 1, 2).contains(missing), "{}", refusal(1, 1, 2));
        assert!(!refusal(1, 0, 2).contains("could not be fetched"));
        assert!(!refusal(0, 1, 0).contains("could not be fetched"));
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
