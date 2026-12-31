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
//!    tree of the tip, one over every commit, blob and file name the push adds
//!    ([`history`]), since a push sends those too. What it adds is what the remote does not have,
//!    whoever committed it and in whichever run, so the remote is asked for its
//!    branches and tags first ([`remote`]). When it cannot be asked, nothing is pushed.
//!    From the remote is fetched only what makes the scan shorter, and a fetch that does
//!    not finish means that more is scanned. A hit in either scan pushes nothing and parks
//!    the run. What a scan left unread is counted, shown and recorded; it does not block.
//! 4. **Only when the run is finished** (`done`, `parked` or `stopped`) and nobody
//!    holds its lock. The launcher runs [`push_run`] once at run end while it still
//!    holds the lock; `driver push` is the same step for a finished run.
//!
//! What the runs of a driver left in the project's git files is listed and logged
//! ([`planted`]), and it stops nothing, with one exception: git data that is not the
//! project's own ([`own_git`]). git would follow it into another repository and send that
//! one's commits. So before the first git reads the checkout, and again after the tip was
//! fetched, the project's git data is asked for; the refusal names the entry and the way out.
//! Each time two questions come first, because whatever still writes there could change the answer:
//! whether the scopes of the run are gone ([`scope`]), and whether another driver run is or may
//! be at work in the project or in one around it ([`planted::across_runs::live_beside`]).
//!
//! Of the checkout a push reads the recorded branch and its commits, with `for-each-ref`,
//! `ls-remote` and `fetch`. The first takes its settings from a folder of this program, and
//! the git that answers the other two gets no transport while anything was found, so none of
//! them starts what the checkout names. Their source is the git directory itself, and git
//! looks for no other one.
//!
//! Every `git` and `gh` this module starts goes through [`super::process`], the one
//! launcher spawn file. Synchronous, like the rest of the launcher: never call it
//! from an `async fn`.

pub(crate) mod agent_clone;
mod history;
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
use crate::state_reader::driver_frontmatter::RunStatus;
use crate::state_reader::git_host_dir::HostGitDir;
use crate::state_reader::git_ops::{GIT_HARDENING, GIT_REPO_ENV};

/// The bare mirror's directory name under `<driver-root>/<hash8(project)>/`.
pub const MIRROR_DIR: &str = "mirror.git";

/// The `state.json` key holding the branch the first launch recorded.
pub const KEY_LAUNCH_BRANCH: &str = "launch_branch";

/// The `state.json` key holding the commit the first launch started from. Not set when the
/// project had none.
pub const KEY_LAUNCH_START_SHA: &str = "launch_start_sha";

/// The `state.json` key that is `true` when the first launch recorded neither of the two, because
/// the project's git data was not its own then. The next launch records the branch.
pub const KEY_LAUNCH_UNREAD: &str = "launch_git_data_unread";

/// The mirror config key that pins the push URL.
const PUSH_URL_KEY: &str = "gsdmm.pushUrl";

/// The most characters of one captured child stderr line that are persisted.
const MAX_CAPTURED_LINE_CHARS: usize = 512;

/// The transports a launcher `git` may use. `ext::` (run a command) is not one.
const ALLOWED_PROTOCOLS: &str = "file:git:http:https:ssh";

/// Reads and local writes (`config`, `rev-parse`, `init`, `worktree`).
pub(crate) const GIT_QUICK: Duration = Duration::from_secs(30);

/// Fetching the tip from the checkout into the mirror, and asking the remote what it has.
pub(crate) const GIT_FETCH: Duration = Duration::from_secs(120);

/// The push to the remote (D-25: 300 s), and all fetches from it before that together.
const GIT_PUSH: Duration = Duration::from_secs(300);

/// `gh pr create` (D-26).
const GH_BUDGET: Duration = Duration::from_secs(120);

/// What the push step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// The tip was sent to `dest`; `sha` is the full commit id.
    Pushed { dest: String, sha: String },
    /// The tip is the one the last push sent, and the run's branch on the remote has it:
    /// nothing was done.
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

/// A multi-pack-index may name a pack by a path, so a read of a repository an agent wrote in
/// does not use one. It is no part of [`GIT_HARDENING`]: maintenance in the user's project has
/// to see that index.
const NO_MULTI_PACK_INDEX: [&str; 2] = ["-c", "core.multiPackIndex=false"];

/// Each commit has the parents and the content it was made with, whatever replace refs and
/// grafts the repository has. An empty name means no file of grafts; with one that is there and
/// empty, such as `/dev/null`, git prints a hint on stderr.
///
/// Without the grafts git takes what only a graft holds for garbage, so a command with these
/// that writes in the user's project also has [`NO_MAINTENANCE`].
pub(crate) const COMMITS_AS_THEY_ARE: &[(&str, &str)] =
    &[("GIT_NO_REPLACE_OBJECTS", "1"), ("GIT_GRAFT_FILE", "")];

/// A commit-graph states the parents, the tree and the date of a commit a second time, and git
/// takes them from there when it has one. So a question whose answer decides something is asked
/// without it, where an agent may have written. It is no part of [`GIT_HARDENING`]: the
/// dashboard only shows, and only the program's own git writes in the mirror.
pub(crate) const NO_COMMIT_GRAPH: &[&str] = &["-c", "core.commitGraph=false"];

/// A command starts no maintenance when it ends.
pub(crate) const NO_MAINTENANCE: &[&str] = &["-c", "maintenance.auto=false", "-c", "gc.auto=0"];

/// What one `git` call came to.
pub(crate) struct GitRun {
    pub(crate) success: bool,
    pub(crate) stdout: String,
    /// The last non-empty stderr line, or why the call produced none.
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

/// The subcommands that only read a project. git takes their settings from a
/// [`HostGitDir`], as for the reads of the dashboard.
///
/// `status` is not one of them. The landings of a one-off ask it directly before the
/// user's own merge in his project, which applies the settings of the project too, and the
/// two must see the same files as changed. `config`, `worktree list` and the questions of
/// [`ASKS_THE_REPOSITORY`] are for the repository itself; none of them starts a program.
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

/// The options with which `rev-parse` says where the repository is. Its git directory is
/// then the real one.
const ASKS_THE_REPOSITORY: &[&str] = &[
    "--absolute-git-dir",
    "--git-common-dir",
    "--git-dir",
    "--git-path",
    "--show-toplevel",
];

/// The project that `-C <dir> <args...>` reads, if its subcommand is one of
/// [`PROJECT_READS`].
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
    let call = match git_call(args, more_env) {
        Ok(call) => call,
        Err(run) => return run,
    };
    let ended = run_bounded_with_stderr("git", &call.args, None, &call.env(), budget);
    git_run_of(ended, budget)
}

/// [`git`] in a sandbox where only the git directories of `own` can be written. A name in them
/// that leads elsewhere when git writes is refused by the file system, with git's own text.
/// `own` has to be [contained](OwnGitData::is_contained), and `bwrap` has to work here.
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

/// The arguments of `bwrap` before those of the git that [`git_writing_only_in`] runs. When its
/// budget is over only `bwrap` is killed, and git ends with it.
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

/// What a `git` that was given `budget` came to.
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

/// One launcher `git` before it starts. Keep it until git has ended: the folder that a
/// read of a project takes its settings from is deleted with it.
struct GitCall<'a> {
    args: Vec<OsString>,
    env: Vec<(&'a str, &'a str)>,
    /// The folder's variables, as text.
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

/// The argument vector and environment every launcher `git` carries (the hardening
/// prefix, `GIT_TERMINAL_PROMPT=0`, the protocol allowlist, [`COMMITS_AS_THEY_ARE`], plus
/// `more_env`), and for a read of a project ([`read_project`]) the folder with its settings:
/// one builder, so [`git_with_env`], [`git_capped`] and the file-bound calls cannot drift
/// apart.
///
/// The error is the failed run of a read whose folder could not be made: git is not run.
/// A call with `more_env` is for the mirror or for a clone an agent wrote, not for a
/// project; a clone's folder comes with that environment ([`agent_clone`]).
fn git_call<'a>(
    args: Vec<OsString>,
    more_env: &[(&'a str, &'a str)],
) -> Result<GitCall<'a>, GitRun> {
    let mut env: Vec<(&str, &str)> = vec![
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ALLOW_PROTOCOL", ALLOWED_PROTOCOLS),
    ];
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

/// The folder with the settings for a read of `project`, and its variables as text.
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

/// [`git`] whose stdout goes straight into `out` (C-21); `stdout` of the result is
/// empty.
pub(crate) fn git_to_file(args: Vec<OsString>, out: fs::File, budget: Duration) -> GitRun {
    git_files(args, &[], None, out, budget)
}

/// [`git_to_file`] with `input` as its stdin.
pub(crate) fn git_from_file(
    args: Vec<OsString>,
    input: fs::File,
    out: fs::File,
    budget: Duration,
) -> GitRun {
    git_files(args, &[], Some(input), out, budget)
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
/// finished status, recorded branch, mirror and pinned URL, destination check, the checkout as
/// a source ([`project_as_source`]: the run's scopes gone, no other driver run at work, own git
/// data), "nothing new", the question what the remote has, "already sent", fetch of the tip into
/// a private mirror ref, once more the checkout as a source, credential scan of the tip's whole
/// tree and of every commit the remote lacks, then the push itself, then the record. What the
/// planted-file check finds is listed after the first look at the source and refuses nothing.
///
/// `store` is the run's store, held by the caller together with the run lock.
pub fn push_run(ctx: &PushContext, store: &mut RunStore) -> PushOutcome {
    push_run_with(ctx, store, false)
}

/// [`push_run`] with the operator's `--ack-planted` decision.
///
/// The decision is recorded first ([`accept_planted`]), so it also counts when nothing can be
/// pushed. It changes nothing about whether the push goes.
///
/// The checkout is compared before the tip is looked up and fetched: both start
/// `git-upload-pack` in it, and whether that one may use a transport depends on what was found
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
    if let Err(not_served) = source() {
        return refuse_source(store, not_served);
    }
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
    // D-26: one pull request per run. A later push updates it, so its URL is kept.
    let prior_pr = prior.and_then(|(_, _, pr)| pr);
    let (tip, not_scanned) = match push_tip(&TipPush {
        mirror: &mirror,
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

/// The project's checkout as the source of a push, asked for anew each time: no process of
/// this run, of another driver run or of a run in a project around it may still write there,
/// and the git data has to be the project's own.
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

/// Refuse a push whose source may not be served. The run keeps its status: once the reason is
/// gone the same push goes.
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
    /// A stable identifier.
    pub reason: &'static str,
    /// The entry or the run in the way, and the way out.
    pub detail: String,
}

impl NotServed {
    /// The driver run `other` is or may be at work there. `again` is the command for this push.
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

    /// The git data there is not its own.
    pub fn git_data(detail: String) -> NotServed {
        NotServed {
            reason: "git_data_not_own",
            detail,
        }
    }
}

/// What follows git's own reason for a failed fetch when `project` is a partial clone, or git
/// cannot say whether it is one: the way to complete it. git's reason does not say that an
/// object is missing. Empty for every other project.
///
/// The owner runs the command, which uses the settings of the project. Unless `is_known` says
/// that they are his ([`planted_in`]), he is told to look at them first.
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

/// What [`push_tip`] sends, and from where. A one-off run pushes through the same core.
pub(crate) struct TipPush<'a> {
    /// The launcher-owned bare mirror.
    pub mirror: &'a Path,
    /// The push URL pinned in the mirror before any sandbox existed.
    pub url: &'a str,
    /// The repository the tip is fetched from (the driven checkout, or a one-off clone), if it
    /// may be read. [`push_tip`] asks right before it reads there, and again before it uses
    /// what arrived.
    pub source: &'a dyn Fn() -> Result<OwnGitData, NotServed>,
    /// Whether the git on that side may use a transport, as its own config says. `false` where
    /// that config may be an agent's: both reads of it, the lookup of the branch and the fetch,
    /// then start nothing there ([`agent_clone::UPLOAD_PACK_WITHOUT_PROTOCOL`]). Only a git
    /// before 2.45 uses one to fetch an object it does not have. A later one fetches none while
    /// it serves, so the push of a partial clone fails there either way
    /// ([`missing_objects_hint`]).
    pub may_complete_itself: bool,
    /// The option of both reads when the source is a clone the launcher made
    /// ([`agent_clone::upload_pack_of_clone`]). A checkout has none: where its history is cut
    /// is for its own `shallow` file to say. A cut there can only hide commits, and those are
    /// not sent either.
    pub upload_pack: Option<&'a OsStr>,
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
    /// pushed when the remote's branch has it. It excludes nothing from the scan either.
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
    /// The tip is what the last push sent, and `dest` on the remote has it.
    AlreadyPushed,
    /// A SAFE-03 scan found credentials; nothing was pushed.
    SecretFound(SecretFound),
    /// The checkout may not be read; nothing was pushed.
    NotServed(NotServed),
    /// The branch could not be read or fetched from the checkout (the full message).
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
    /// Findings in the commits, blobs and file names the push would add.
    pub in_commits: usize,
    /// The branches and tags of the remote that the scan of the commits had to do
    /// without, because they could not be fetched.
    pub not_fetched: usize,
    /// Both scan reports (they cannot hold a secret).
    pub rendered: String,
}

/// `report` with every path in it fit to be shown ([`history::path_for_report`]).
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

/// The store-free core of a push: look up the tip of `branch` in the checkout, stop when
/// it is the start commit, ask the remote what it has ([`Remote::ask`]), stop when it has
/// what the last push sent, fetch the tip into the mirror's private ref, scan its whole
/// tree and every commit and blob the remote lacks (SAFE-03), then push it to `dest` from
/// the mirror to the pinned URL, one fixed refspec, no force. A remote that cannot be asked
/// ends in [`TipPushed::PushFailed`], with nothing scanned or sent. The destination check is
/// the caller's and comes first.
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
    let (commits, not_fetched) = match scan_added(req, &tip, &mut remote, deadline, temp_dir) {
        Ok(scanned) => scanned,
        Err(detail) => return commits_unread(detail),
    };
    if !report.is_clean() || !commits.is_clean() {
        return TipPushed::SecretFound(SecretFound::of(&report, &commits, not_fetched));
    }

    // The one push: a fixed refspec, no force, from the mirror, to the pinned URL.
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

/// Why a remote did not take the commits of a shallow clone, and what to do about it.
const SHALLOW_REFUSED: &str = "the project was cloned without its whole history, and the \
    remote does not have the part that is missing: fetch it from where the project was cloned \
    (`git fetch --unshallow <url>`), push the project's branch to the remote, then push the run \
    again";

/// Delete the private ref that [`fetch_tip`] wrote, best effort: every fetch replaces it.
fn forget_the_fetched_tip(req: &TipPush<'_>) {
    let args = ["update-ref", "--no-deref", "-d", req.private_ref];
    let _ = git_mirror(req.mirror, &args, GIT_QUICK);
}

/// `git --git-dir <mirror> <command...> <git directory> <what>`: a read of the checkout,
/// which gets no transport unless it may complete itself.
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

/// The arguments of the lookup in [`checkout_tip`]. Only the second version of the protocol
/// says where a symbolic ref other than HEAD ends.
fn lookup_args(req: &TipPush<'_>, source: &OwnGitData) -> Vec<OsString> {
    let command = ["-c", "protocol.version=2", "ls-remote", "--symref"];
    read_of_the_checkout(req, source, &command, format!("refs/heads/{}", req.branch))
}

/// The arguments of the fetch in [`fetch_tip`].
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

/// The commit `branch` points to in the checkout, as git there names it.
///
/// A branch may be another name of a branch. One that ends anywhere else is not served: git
/// also follows a name that is no ref, and in a reftable only git sees that.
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

/// Fetch the branch from the checkout into the private ref, which then has to be at `tip`.
///
/// Of a shallow clone the mirror takes over where the history was cut off. The scan and the
/// push both work on the mirror, so the push sends nothing the scan did not list. Without
/// `--update-shallow` git leaves the ref as it was and still exits 0.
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

/// Scan the commits, blobs and names the push adds. Returns the report and how many refs of the
/// remote were still missing when that mattered.
///
/// The commits after `scan_base` are the run's own and are read in any case. So nothing is
/// fetched when `scan_base` is known to be on the remote already. Otherwise the run's branch
/// and the default branch of the remote usually show it. Everything else is fetched only
/// when the result could change with it: for a finding, which may be in a commit the remote
/// has, and for older history that was not read.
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

/// The push URL pinned in `mirror`, if it is a usable one.
pub(crate) fn pinned_push_url(mirror: &Path) -> Option<String> {
    if !mirror.join("HEAD").is_file() {
        return None;
    }
    let pinned = git_mirror(mirror, &["config", "--get", PUSH_URL_KEY], GIT_QUICK);
    (pinned.success && plausible_url(&pinned.stdout)).then_some(pinned.stdout)
}

/// The findings in the checkout now that git could act on, compared with the run's baseline
/// (strict mode without one), and whether the git there may complete itself
/// ([`TipPush::may_complete_itself`]). Reads files only.
///
/// It may when its config is known to be the owner's: the run has a baseline, nothing was
/// found, and no run of the project left anything open. A record of the project that cannot be
/// used does not show that.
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

/// Accept what the runs of the project left open ([`planted::across_runs::accept`]), and log
/// it. The push does not depend on it, so a failure is a warning.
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
    use crate::state_reader::git_ops::CommandRepo;

    /// A `git` in `dir` through the module's own spawn path (the launcher spawns
    /// only from `process.rs`, tests included).
    fn git_ok(dir: &Path, args: &[&str]) {
        let run = git_in(dir, args, GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
    }

    /// What `git <args>` prints in `dir`.
    fn git_says(dir: &Path, args: &[&str]) -> String {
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
    struct PushSetup {
        dir: tempfile::TempDir,
        start: String,
        mirror: PathBuf,
    }

    const RUN_REF: &str = "refs/heads/gsd-auto/a/r";

    impl PushSetup {
        fn new() -> PushSetup {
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

        fn identify(repo: &Path) {
            git_ok(repo, &["config", "user.name", "t"]);
            git_ok(repo, &["config", "user.email", "t@example.invalid"]);
            git_ok(repo, &["config", "commit.gpgsign", "false"]);
        }

        fn project(&self) -> PathBuf {
            self.dir.path().join("project")
        }

        fn remote(&self) -> PathBuf {
            self.dir.path().join("remote.git")
        }

        /// Add a file called `name` to `repo` and return the commit.
        fn commit(repo: &Path, name: &str) -> String {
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
            push_tip(&TipPush {
                mirror: &self.mirror,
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
