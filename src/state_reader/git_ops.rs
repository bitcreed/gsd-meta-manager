use super::disk_status::{read_text_file, read_text_file_capped};
use super::git_host_dir::HostGitDir;
use crate::text::Untrusted;
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Config overrides every `git` this program starts on its own account carries, placed
/// before the subcommand: the config-exec keys git lets a command line override for the
/// subcommands it runs, so a planted `core.fsmonitor`, `core.hooksPath` or `core.pager`
/// in a repository a driver wrote cannot steer them (D-24 A4) `[inferred — audit]`.
///
/// Used by the two builders, [`git_read_command`] for this module and
/// `launcher::push::git_call` for the launcher. It lives here because this module also
/// builds where `src/launcher` does not. `tests/spawn_seam_guard.rs` fails on a git
/// start that uses neither builder and is not a named exception.
pub(crate) const GIT_HARDENING: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.pager=cat",
];

/// The `GIT_*` variables that point git at a repository other than the one its arguments
/// name. Every git this program starts for a project loses them first.
pub(crate) const GIT_REPO_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// A project's current git `HEAD` commit sha, in full.
///
/// Synchronous by design. The run snapshot that called it from a blocking closure
/// was retired in Phase 31, and its only remaining callers are tests, a retirement
/// candidate tracked in todo 2026-10-28-retire-test-only-executor-remnants.md.
/// Built on [`git_read_raw`].
///
/// Returns `None` — never an error — when the directory is not a git
/// repository, has no commits yet, or git is unavailable. A project that is
/// simply not under version control is a normal case, not a failure. Never
/// panics.
pub fn head_sha(project_root: &Path) -> Option<String> {
    git_read(project_root, &["rev-parse", "HEAD"])
}

/// The `git status` of [`is_dirty`] and [`dirty_count`]. Submodules are left out: git
/// would run a `status` of its own in each of them.
const STATUS_ARGS: &[&str] = &["status", "--porcelain", "--ignore-submodules=all"];

/// Whether a project's working tree carries any uncommitted change.
///
/// **Untracked files count as dirty.** `git status --porcelain` reports them by
/// default, and an agent that creates a new file without committing it has
/// unambiguously changed the project — which is exactly the corroboration
/// signal the run delta wants. Changes inside a submodule are not counted.
///
/// Synchronous, and built on [`git_read_raw`], like [`head_sha`]. Returns
/// `None` — never an error — when the directory is not a git repository, git
/// is unavailable, or the project's own configuration defines a filter. Never panics.
pub fn is_dirty(project_root: &Path) -> Option<bool> {
    let read = git_project_read(project_root, STATUS_ARGS).ok()?;
    let output = read.comparing_files()?.output().ok()?;
    let listed = !output.stdout.trim_ascii().is_empty();
    output.status.success().then_some(listed)
}

// ============================================================================
// The dry-run preview half (D-22)
//
// Three read-only questions a preview has to answer before an autonomous agent
// with push rights starts: what branch is checked out, what a commit from this
// working tree would capture, and what refspecs a push would produce. All three
// are answered from local reads alone.
//
// These extend this module rather than starting a second git wrapper, and they
// follow the conventions the module already documents: `-C <root>` rather than
// `current_dir`, plain values rather than `Result`, never panics. They are
// synchronous for the same reason `head_sha` is, and follow the same rule: a
// caller on an async runtime puts them on a blocking thread (`spawn_blocking`). The dry-run path is a CLI foreground invocation (D-24), so
// it calls them directly.
// ============================================================================

/// Run `git --no-optional-locks -C <root> <args>` and hand back its raw stdout.
///
/// **`--no-optional-locks` is load-bearing, not hygiene.** `git diff` calls
/// `refresh_index_quietly()`, which will opportunistically *write* `.git/index`
/// when it finds entries that are stat-dirty but content-identical. That is a
/// git write performed by a read — precisely what D-23 promises never happens
/// during a preview — and because such a rewrite leaves the index the same
/// length, a fingerprint that compared only file sizes would not even catch it.
/// Setting the flag makes "zero git writes" true by construction rather than by
/// luck. The environment variable `GIT_OPTIONAL_LOCKS=0` is set as well: the
/// two are the same instruction to git, and both are set so the no-lock
/// property survives an edit that drops either one (Phase 25 D-B02 names both,
/// because this wrapper now also reads live agent worktrees whose index a
/// running agent is using).
///
/// Raw rather than trimmed because `git diff --stat` renders aligned columns
/// with a leading space per line; trimming the blob would silently unalign the
/// first line of a preview whose whole job is to be read by a human.
///
/// `None` on a non-zero exit, an unreadable repository, or a missing git.
/// Never panics.
///
/// `pub(crate)` rather than private so every in-crate git read has **this**
/// shape - the `--no-optional-locks` flag and the failure-as-data return are the
/// two properties that keep a read from mutating the repository it is judging.
/// A second copy of this three-line function elsewhere would be a second place
/// for one of those properties to go missing, and it would not be the spawn-seam
/// allowlist entry that noticed.
pub(crate) fn git_read_raw(project_root: &Path, args: &[&str]) -> Option<String> {
    let output = git_project_read(project_root, args).ok()?.output().ok()?;

    if !output.status.success() {
        return None;
    }

    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The one place a read-only git invocation is spelled: `git <GIT_HARDENING> -c
/// safe.bareRepository=explicit -c log.showSignature=false --no-optional-locks -C <dir>
/// <args…>` under `GIT_OPTIONAL_LOCKS=0`, without the variables of [`GIT_REPO_ENV`]. A
/// read ([`GitRead`]) and a question to the repository itself ([`RepositoryQuestion`])
/// are both built on it, and there is no third kind, so neither the hardening nor the
/// no-lock property can go missing.
///
/// `safe.bareRepository=explicit`: a project's git data is read only from its `.git`.
/// Without it, git also takes a folder that holds a HEAD, `objects` and `refs` for a
/// repository and applies the config in it. A linked worktree of a bare repository is
/// read as before; an older git ignores the key.
///
/// `log.showSignature=false`, because a user's `true` puts the signature check into the
/// output of `log` and `show`, where it reads as part of the commit message. It also
/// keeps git from starting a signature program for each commit.
fn git_read_command(dir: &Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    for name in GIT_REPO_ENV {
        command.env_remove(name);
    }
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(GIT_HARDENING)
        .args(["-c", "safe.bareRepository=explicit"])
        .args(["-c", "log.showSignature=false"])
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args);
    command
}

/// What this module asks the repository itself, with the repository's own configuration.
/// None of these commands starts a program, whatever the configuration names, and the
/// list is closed: every other read takes its settings from a [`HostGitDir`].
#[derive(Debug, Clone, Copy)]
pub(super) enum RepositoryQuestion<'a> {
    /// The worktrees, with NUL-separated records.
    WorktreesNul,
    /// The worktrees, one line per record.
    Worktrees,
    /// The git directory and the common one.
    GitDirs,
    /// The git directory, or why git does not read the repository.
    GitDir,
    /// The value of a configuration key.
    Value(&'a str),
    /// All values of a configuration key.
    Values(&'a str),
    /// The names of the remotes.
    Remotes,
    /// The URL of a remote.
    RemoteUrl(&'a str),
    /// The repository's own settings, with the files they include.
    Settings,
    /// The settings of the worktree itself.
    WorktreeSettings,
}

impl<'a> RepositoryQuestion<'a> {
    fn args(self) -> Vec<&'a str> {
        match self {
            Self::WorktreesNul => vec!["worktree", "list", "--porcelain", "-z"],
            Self::Worktrees => vec!["worktree", "list", "--porcelain"],
            Self::GitDirs => vec!["rev-parse", "--git-dir", "--git-common-dir"],
            Self::GitDir => vec!["rev-parse", "--git-dir"],
            Self::Value(key) => vec!["config", "--get", key],
            Self::Values(key) => vec!["config", "--get-all", key],
            Self::Remotes => vec!["remote"],
            Self::RemoteUrl(remote) => vec!["remote", "get-url", remote],
            Self::Settings => vec!["config", "--local", "--includes", "--null", "--list"],
            Self::WorktreeSettings => {
                vec!["config", "--worktree", "--includes", "--null", "--list"]
            }
        }
    }
}

/// What git answers in the project at `project_root` to `question`, within
/// [`AGENT_GIT_BUDGET`]. A failure is an error with git's reason.
///
/// An error, and no git, when the `.git` directory holds a `commondir`
/// ([`nearest_dot_git`]).
pub(super) fn ask_repository(
    project_root: &Path,
    question: RepositoryQuestion,
) -> anyhow::Result<Vec<u8>> {
    nearest_dot_git(project_root)?;
    let mut command = git_read_command(project_root, &question.args());
    let output = crate::bounded_output::output_within(&mut command, AGENT_GIT_BUDGET)
        .with_context(|| format!("git {}", question.args().join(" ")))?;
    anyhow::ensure!(output.status.success(), git_reason(&output.stderr));
    Ok(output.stdout)
}

/// [`ask_repository`] as text without the blanks around it. `None` also for an empty
/// answer.
fn ask_text(project_root: &Path, question: RepositoryQuestion) -> Option<String> {
    let answer = ask_repository(project_root, question).ok()?;
    let answer = String::from_utf8_lossy(&answer).trim().to_owned();
    (!answer.is_empty()).then_some(answer)
}

/// A read of git data: the command, and the folder it takes its settings from. The folder
/// is deleted once git has ended.
struct GitRead {
    command: std::process::Command,
    settings: HostGitDir,
}

impl GitRead {
    fn new(dir: &Path, args: &[&str], settings: HostGitDir) -> GitRead {
        let mut command = git_read_command(dir, args);
        command.envs(settings.env());
        GitRead { command, settings }
    }

    /// The read, if its answer compares files with the index and git can do that here
    /// ([`HostGitDir::can_compare_files`]).
    fn comparing_files(self) -> Option<GitRead> {
        self.settings.can_compare_files().then_some(self)
    }

    fn output(mut self) -> std::io::Result<std::process::Output> {
        self.command.output()
    }

    /// The stdout, or `None` when git fails or outlives `budget`.
    fn stdout_within(mut self, budget: Duration) -> Option<String> {
        let output = crate::bounded_output::stdout_within(&mut self.command, budget)?;

        if !output.status.success() {
            return None;
        }

        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Whether git exits with 0 within `budget`. `None` when it could not be asked.
    fn exits_with_zero(mut self, budget: Duration) -> Option<bool> {
        let output = crate::bounded_output::stdout_within(&mut self.command, budget)?;
        Some(output.status.code()? == 0)
    }

    /// Why the read failed, for the user, from what git printed. Where the project is a
    /// partial clone that comes first: a missing object is the usual reason then.
    fn failure(is_partial_clone: bool, stderr: &[u8]) -> String {
        let before = if is_partial_clone {
            "the project is a partial clone; objects it lacks are not fetched: "
        } else {
            ""
        };
        format!("{before}{}", git_reason(stderr))
    }

    /// [`output`](Self::output) for a caller on the runtime.
    async fn output_async(self) -> std::io::Result<std::process::Output> {
        tokio::process::Command::from(self.command).output().await
    }
}

/// A read of the project at `project_root` itself. git takes the settings from a
/// [`HostGitDir`], and the objects from the repository's own common directory.
///
/// An error, and no git, when the folder cannot be made, and when `.git` holds a
/// `commondir` ([`nearest_dot_git`]).
///
/// `GIT_DIR` is not set on purpose. With it git skips its check that the repository
/// belongs to the current user; without it git still makes it.
fn git_project_read(project_root: &Path, args: &[&str]) -> anyhow::Result<GitRead> {
    let settings = HostGitDir::for_project(project_root)?;
    Ok(GitRead::new(project_root, args, settings))
}

/// [`git_project_read`] on a thread of its own, for a caller on the runtime: making the
/// folder reads files and may ask git. Quitting does not wait for that thread.
fn project_read_on_a_thread(
    project_root: &Path,
    args: &[&str],
) -> anyhow::Result<tokio::sync::oneshot::Receiver<anyhow::Result<GitRead>>> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let root = project_root.to_path_buf();
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let started = crate::background::spawn_detached("git-read", move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // Nobody waits any more when the receiver is gone.
        let _ = sender.send(git_project_read(&root, &args));
    });
    anyhow::ensure!(started, "could not start a thread for a git read");
    Ok(receiver)
}

/// [`git_project_read`] for a caller on the runtime.
async fn project_read(project_root: &Path, args: &[&str]) -> anyhow::Result<GitRead> {
    project_read_on_a_thread(project_root, args)?
        .await
        .context("the thread of a git read ended without an answer")?
        // The whole chain in one line: the screen shows only that.
        .map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// A read in `worktree`, or `None`, and no git, unless `worktree` belongs to the
/// repository of the project at `project_root`.
///
/// A running agent can write its worktree and the worktree's entry in the project's git
/// directory, so neither decides which repository is read. The rule, checked with file
/// reads only:
///
/// * the worktree's `.git` is a regular file whose `gitdir:` names
///   `<common>/worktrees/<name>`, `<common>` being the project's own git directory
///   ([`project_git_dirs`]);
/// * the `commondir` there is a regular file that leads back to `<common>`;
/// * the worktree can have no configuration of its own: there is no `config.worktree`,
///   and `<common>/config` does not mention `extensions.worktreeConfig`, without which
///   git reads no such file.
///
/// The settings come from a [`HostGitDir`] of the project. `GIT_DIR`,
/// `GIT_OBJECT_DIRECTORY` and `GIT_WORK_TREE` are set from the project's path, so a
/// `.git` that changes after the check is not followed either. With `GIT_DIR` set git no
/// longer checks whom the repository belongs to; the worktrees are only known from a
/// listing of the project ([`worktree_list_porcelain`]), which passed that check.
fn git_worktree_read(project_root: &Path, worktree: &Path, args: &[&str]) -> Option<GitRead> {
    let dirs = project_git_dirs(project_root)?;
    let common = &dirs.common;
    let real_common = common.canonicalize().ok()?;

    let admin = read_gitdir_pointer(&worktree.join(".git"))?
        .canonicalize()
        .ok()?;
    if admin.parent()? != real_common.join("worktrees") {
        return None;
    }
    let commondir = admin.join(read_pointer_file(&admin.join("commondir"))?);
    if commondir.canonicalize().ok()? != real_common {
        return None;
    }

    let absent = |path: &Path| {
        std::fs::symlink_metadata(path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let config = read_text_file(common.join("config")).ok()?;
    if !absent(&admin.join("config.worktree"))
        || config.to_ascii_lowercase().contains("worktreeconfig")
    {
        return None;
    }

    // Spelled from the project's path: the canonical paths above are for comparing only,
    // because git does not open the form `canonicalize` gives on Windows.
    let git_dir = common.join("worktrees").join(admin.file_name()?);
    let settings = HostGitDir::for_repository(project_root, &dirs).ok()?;
    let mut read = GitRead::new(worktree, args, settings);
    read.command
        .env("GIT_DIR", git_dir)
        .env("GIT_WORK_TREE", worktree);
    Some(read)
}

/// The `.git` git finds for a project ([`nearest_dot_git`]).
enum DotGit {
    /// A directory, or a link to one.
    Dir(PathBuf),
    /// Anything else, a pointer file as a rule.
    Pointer(PathBuf),
}

/// What `read` gives, `None` when there is nothing at the path. Every other failure is an
/// error that names `path`.
fn if_there<T>(path: &Path, read: std::io::Result<T>) -> anyhow::Result<Option<T>> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match read {
        Ok(found) => Ok(Some(found)),
        Err(error) if matches!(error.kind(), NotFound | NotADirectory) => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot look at {}", path.display())),
    }
}

/// The nearest `.git` at or above `project_root`, past a directory without a `HEAD`, as
/// git looks for it.
///
/// An error when it is a directory that holds a `commondir`: git writes that file only for
/// linked worktrees, and in a main checkout it would lend git another repository's data.
fn nearest_dot_git(project_root: &Path) -> anyhow::Result<Option<DotGit>> {
    // Git walks up the real path, not the symlinks the project was registered through.
    // On Windows `canonicalize` gives a form git does not open.
    let root = if cfg!(windows) {
        std::path::absolute(project_root)
    } else {
        project_root.canonicalize()
    };
    let Some(root) = if_there(project_root, root)? else {
        return Ok(None);
    };
    let exists =
        |path: &Path| if_there(path, std::fs::symlink_metadata(path)).map(|found| found.is_some());
    for dir in root.ancestors() {
        let dot_git = dir.join(".git");
        let Some(meta) = if_there(&dot_git, std::fs::metadata(&dot_git))? else {
            continue;
        };
        if !meta.is_dir() {
            return Ok(Some(DotGit::Pointer(dot_git)));
        }
        if !exists(&dot_git.join("HEAD"))? {
            continue;
        }
        let commondir = dot_git.join("commondir");
        anyhow::ensure!(
            !exists(&commondir)?,
            "{} exists. A main checkout has no such file, so git is not run here.",
            commondir.display()
        );
        return Ok(Some(DotGit::Dir(dot_git)));
    }
    Ok(None)
}

/// Where a repository keeps its data.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct GitDirs {
    /// The git directory of the checkout.
    pub git_dir: PathBuf,
    /// The one its worktrees share. The same, except in a linked worktree.
    pub common: PathBuf,
}

/// The git directories of the project at `project_root`: its `.git` directory, or where
/// its `.git` file leads. `None` when there is no repository. A pointer that cannot be
/// followed is an error that names it.
pub(super) fn git_dirs(project_root: &Path) -> anyhow::Result<Option<GitDirs>> {
    nearest_dot_git(project_root)?
        .map(|dot_git| dirs_of(&dot_git))
        .transpose()
}

fn dirs_of(dot_git: &DotGit) -> anyhow::Result<GitDirs> {
    let file = match dot_git {
        DotGit::Dir(dir) => {
            return Ok(GitDirs {
                git_dir: dir.clone(),
                common: dir.clone(),
            })
        }
        DotGit::Pointer(file) => file,
    };
    let unusable = |file: &Path| format!("{} does not name a git directory", file.display());
    let git_dir = read_gitdir_pointer(file).with_context(|| unusable(file))?;
    let commondir = git_dir.join("commondir");
    let common = match if_there(&commondir, std::fs::symlink_metadata(&commondir))? {
        Some(_) => {
            git_dir.join(read_pointer_file(&commondir).with_context(|| unusable(&commondir))?)
        }
        None => git_dir.clone(),
    };
    Ok(GitDirs { git_dir, common })
}

/// [`git_dirs`] for the reads in the project's worktrees.
///
/// `None` when there is none, and when `.git` is a file or a link and leads to a place
/// inside the folder that holds it: an agent in the project can write both.
fn project_git_dirs(project_root: &Path) -> Option<GitDirs> {
    let found = nearest_dot_git(project_root).ok()??;
    let dirs = dirs_of(&found).ok()?;
    let (DotGit::Dir(dot_git) | DotGit::Pointer(dot_git)) = &found;
    let is_real_dir = std::fs::symlink_metadata(dot_git).ok()?.is_dir();
    let inside = dirs
        .common
        .canonicalize()
        .ok()?
        .starts_with(dot_git.parent()?.canonicalize().ok()?);
    (is_real_dir || !inside).then_some(dirs)
}

/// Where the `gitdir:` line of the `.git` file at `path` leads. A relative one starts at
/// the file's folder.
fn read_gitdir_pointer(path: &Path) -> Option<PathBuf> {
    let text = read_pointer_file(path)?;
    let target = text.strip_prefix("gitdir: ")?;
    Some(path.parent()?.join(target))
}

/// The content of one of git's pointer files without its line end, or `None` when it is
/// empty, unreadable or not a regular file. A symlink is not one.
fn read_pointer_file(path: &Path) -> Option<String> {
    /// Longer than any path a system opens.
    const POINTER_READ_CAP: u64 = 4096;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let text = read_text_file_capped(path, POINTER_READ_CAP).ok()?;
    let text = text.trim_end_matches(['\n', '\r']);
    (!text.is_empty()).then(|| text.to_owned())
}

/// How long one git read of the agents scan may take before it is killed and
/// read as a failure (Phase 25 review WR-02).
///
/// The agents scan runs on a blocking task and is re-spawned only after its
/// result arrives, so a `git status` that never returns — a stuck mount, a
/// file system that stopped answering — used to freeze the scan for the rest of the
/// session. Ten seconds is far above any healthy read of these commands (a
/// `status` of a large worktree on a cold cache takes a few seconds) and still
/// short enough that a wedged worktree costs one late scan rather than every
/// later one. A read that runs out renders as `?`, like any other git failure
/// (D-C16) [inferred budget].
pub(crate) const AGENT_GIT_BUDGET: Duration = Duration::from_secs(10);

/// [`git_read_raw`], killed after `budget` (Phase 25 review WR-02).
///
/// The same command, the same no-lock flags and the same failure-as-`None`
/// contract; a read that outlives `budget` is one more failure. Stdout is
/// drained while git runs ([`crate::bounded_output::stdout_within`]), so a
/// large answer is never mistaken for a hang.
pub(crate) fn git_read_raw_within(
    project_root: &Path,
    args: &[&str],
    budget: Duration,
) -> Option<String> {
    git_project_read(project_root, args)
        .ok()?
        .stdout_within(budget)
}

/// How long [`planning_dir_gitignored`] may take before it is killed and the
/// answer is unknown (quick task 261201-89j) [inferred budget]. `git check-ignore`
/// reads no index and answers from the ignore files alone, so a healthy run
/// takes milliseconds; five seconds only bounds a wedged mount.
pub(crate) const PLANNING_GITIGNORE_BUDGET: Duration = Duration::from_secs(5);

/// Is `.planning` ignored by git in the project rooted at `project_root`?
///
/// A port of upstream's `isGitIgnored(cwd, '.planning/')` (gsd-core v1.24.0
/// `src/config-loader.cts:403-415`), which the `commit_docs` rung at
/// `:1226-1233` consults: the path is passed without its trailing slash
/// (#2206), and exit code 0 means ignored while every other one (1 not
/// ignored, 128 not a repository) means not ignored, as upstream tests
/// `exitCode === 0`. `None` when git could not be asked: it is missing, it
/// exceeded the budget, or the read got no settings. `--no-index` reads no index, and
/// [`git_read_command`] adds `--no-optional-locks`. Synchronous, like the rest
/// of this section: a caller on the runtime uses `spawn_blocking`.
pub(crate) fn planning_dir_gitignored(project_root: &Path) -> Option<bool> {
    let args = ["check-ignore", "-q", "--no-index", "--", ".planning"];
    git_project_read(project_root, &args)
        .ok()?
        .exits_with_zero(PLANNING_GITIGNORE_BUDGET)
}

/// `(git_dir, common_dir)` for the repository `root` is in, via
/// `git rev-parse --git-dir --git-common-dir`.
///
/// **The registry's fallback for gitfiles its structural read cannot classify**
/// (quick 260925-x0v): `crate::registry::linked_worktree_main` reads `.git` /
/// `commondir` itself and only lands here when that read is inconclusive. The
/// two differ exactly in a linked worktree. A question to the repository itself
/// ([`RepositoryQuestion`]); `None` on a failure.
///
/// git reports each path relative to the `-C` directory when it is not
/// absolute, so each is resolved against `root` and canonicalized (falling back
/// to the joined path).
pub(crate) fn git_dir_pair(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let raw = ask_text(root, RepositoryQuestion::GitDirs)?;
    let lines: Vec<&str> = raw.lines().map(str::trim).collect();
    let [git_dir, common_dir] = lines.as_slice() else {
        return None;
    };
    if git_dir.is_empty() || common_dir.is_empty() {
        return None;
    }
    let resolve = |value: &str| {
        let joined = root.join(value);
        joined.canonicalize().unwrap_or(joined)
    };
    Some((resolve(git_dir), resolve(common_dir)))
}

/// [`git_read_raw`] trimmed, with an empty answer reported as `None`.
///
/// git exits 0 with empty stdout for plenty of questions whose honest answer is
/// "nothing" — an unset config key under `--get-all`, a ref namespace with no
/// entries — so an empty string is folded into `None` at the one place rather
/// than at every call site.
fn git_read(project_root: &Path, args: &[&str]) -> Option<String> {
    let raw = git_read_raw(project_root, args)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

/// One `git config --get <key>` value, or `None` when the key is unset.
fn config_get(project_root: &Path, key: &str) -> Option<String> {
    ask_text(project_root, RepositoryQuestion::Value(key))
}

/// Every `git config --get-all <key>` value, in the order git reports them.
///
/// Empty rather than `None` for an unset key: the caller's question is always
/// "how many are configured", and zero is a perfectly good answer.
fn config_get_all(project_root: &Path, key: &str) -> Vec<String> {
    ask_text(project_root, RepositoryQuestion::Values(key))
        .map(|out| {
            out.lines()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The short name of the branch `HEAD` points at.
///
/// **`None` is a real answer here, not a failure.** A detached `HEAD` genuinely
/// has no branch to push, and reporting that as "no refspec" is the honest
/// preview — the alternative, guessing a branch name, would show the user a push
/// that cannot happen. `None` equally covers an empty repository and a directory
/// that is not a repository at all. Never panics.
pub fn current_branch(project_root: &Path) -> Option<String> {
    git_read(
        project_root,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
    )
}

/// What a commit from this working tree would capture, in git's own words.
///
/// Two lists, kept separate on purpose. `git diff --stat HEAD` renders the
/// tracked delta and **does not list untracked files at all**, so a preview that
/// merged the two — or reported only the first — would silently under-report
/// exactly the files a fresh agent is most likely to have created.
///
/// Deliberately **not** folded into [`GitDiffStat`]. That type models a *parsed*
/// numeric summary of a commit range for the dashboard; this one carries git's
/// own rendered stat lines verbatim for a human-readable preview. Parsing them
/// and re-rendering them would only add a way to be wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkingTreeStat {
    /// `git diff --stat HEAD` output, one entry per line, trailing whitespace
    /// stripped and blank lines dropped. Verbatim otherwise.
    pub stat_lines: Vec<String>,
    /// Paths reported by `git ls-files --others --exclude-standard` — untracked
    /// and *not* gitignored, because a gitignored file is not something a
    /// `git add -A` would sweep up.
    pub untracked: Vec<String>,
}

/// The working-tree state a run would inherit and could commit (D-22.2).
///
/// You cannot know the diff of a command you have not run, so what is previewed
/// is the state that is actually computable: what is already modified and what
/// is already untracked. That answers the question the user has — *"if this run
/// does `git add -A && git commit`, what goes in?"* Changes inside a submodule are not
/// listed.
///
/// Both reads are read-only. The value is empty where there is no repository, and has no
/// stat lines where there is no commit. `None` when git could not say: a read failed, or
/// the project's own configuration defines a filter. Never panics.
pub fn working_tree_stat(project_root: &Path) -> Option<WorkingTreeStat> {
    if git_dirs(project_root).ok()?.is_none() {
        return Some(WorkingTreeStat::default());
    }
    let lines = |raw: String| -> Vec<String> {
        raw.lines()
            .map(|line| line.trim_end().to_string())
            .filter(|line| !line.trim().is_empty())
            .collect()
    };
    let changed = ["diff", "--stat", "--ignore-submodules=all", "HEAD"];
    let read = git_project_read(project_root, &changed)
        .ok()?
        .comparing_files()?;
    let output = read.output().ok()?;
    let stat_lines = if output.status.success() {
        lines(String::from_utf8_lossy(&output.stdout).into_owned())
    } else if has_no_commit(project_root) {
        Vec::new()
    } else {
        return None;
    };
    let others = ["ls-files", "--others", "--exclude-standard"];
    Some(WorkingTreeStat {
        stat_lines,
        untracked: lines(git_read_raw(project_root, &others)?),
    })
}

/// Whether HEAD names a branch that git says does not exist yet. `false` when git could
/// not say.
fn has_no_commit(project_root: &Path) -> bool {
    let Some(branch) = git_read(project_root, &["symbolic-ref", "--quiet", "HEAD"]) else {
        return false;
    };
    let args = ["for-each-ref", "--format=%(refname)", &branch];
    let listed = git_read_raw(project_root, &args);
    listed.is_some_and(|refs| !refs.lines().any(|name| name == branch))
}

/// What a push from this repository would send, as far as local config knows.
///
/// Every field is advisory *preview* data. `refspecs` empty with `note` set is a
/// complete and honest answer — "nothing would be pushed, and here is why" — and
/// is never the same thing as "we could not work it out".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushPreview {
    /// The remote a push would target, or `None` when none could be resolved.
    pub remote: Option<String>,
    /// That remote's URL **verbatim**, never normalised or rewritten — the user
    /// needs to recognise their own remote.
    pub url: Option<String>,
    /// Fully-qualified `<src>:<dst>` lines, never a bare branch name: the whole
    /// point of the preview is that the destination is visible.
    pub refspecs: Vec<String>,
    /// Why the list looks the way it does, when that is not self-evident.
    pub note: Option<String>,
}

/// The refspecs a `git push` from this state would produce — computed
/// **entirely from local git config, never by invoking git's push subcommand in
/// any form, including `--dry-run`** (D-22.3).
///
/// That prohibition is the first thing stated here because it is the single most
/// likely thing a later reader will "improve". `git push --dry-run` contacts the
/// network, needs credentials, and makes the preview non-deterministic and
/// untestable in CI — three properties this function exists to avoid.
///
/// The computation, in order:
///
/// 1. [`current_branch`]. A detached `HEAD` has no refspec, with a note saying so.
/// 2. The remote: `branch.<b>.remote`, then `remote.pushDefault`, then `origin`
///    **only if** `git remote` actually lists it. An unresolvable remote yields
///    `remote: None` and a note — guessing a remote that does not exist would
///    report a push that cannot happen.
/// 3. The URL, verbatim.
/// 4. `remote.<r>.push`, which when configured is **authoritative** and ends the
///    computation; `push.default` is not consulted.
/// 5. Otherwise `push.default`, defaulting to `simple`.
///
/// Never panics; every failure degrades to a note.
pub fn push_refspecs(project_root: &Path) -> PushPreview {
    let mut preview = PushPreview::default();

    let Some(branch) = current_branch(project_root) else {
        preview.note = Some(
            "HEAD is detached (or this is not a repository with commits), so there is no \
             branch to push and no refspec to preview."
                .to_string(),
        );
        return preview;
    };

    let remote = config_get(project_root, &format!("branch.{branch}.remote"))
        .or_else(|| config_get(project_root, "remote.pushDefault"))
        .or_else(|| {
            // `origin` is a convention, not a guarantee, so it is only used when
            // the repository actually has a remote by that name.
            let remotes = ask_text(project_root, RepositoryQuestion::Remotes)?;
            remotes
                .lines()
                .any(|line| line.trim() == "origin")
                .then(|| "origin".to_string())
        });

    let Some(remote) = remote else {
        preview.note = Some(format!(
            "No remote is configured for branch `{branch}` (no `branch.{branch}.remote`, no \
             `remote.pushDefault`, and no remote named `origin`), so a push from this state \
             would fail."
        ));
        return preview;
    };

    preview.url = ask_text(project_root, RepositoryQuestion::RemoteUrl(&remote));
    preview.remote = Some(remote.clone());

    let explicit = config_get_all(project_root, &format!("remote.{remote}.push"));
    if !explicit.is_empty() {
        preview.note = Some(format!(
            "These refspecs come from `remote.{remote}.push`, which is authoritative — \
             `push.default` is not consulted when it is set."
        ));
        preview.refspecs = explicit;
        return preview;
    }

    // `simple` has been git's own default since 2.0, so this is git's documented
    // behaviour for an unset key rather than a guess of ours.
    let mode = config_get(project_root, "push.default").unwrap_or_else(|| "simple".to_string());
    let upstream = config_get(project_root, &format!("branch.{branch}.merge"));
    let upstream_short = upstream
        .as_deref()
        .map(|reference| reference.trim_start_matches("refs/heads/").to_string());

    match mode.as_str() {
        "simple" => match (&upstream, &upstream_short) {
            (Some(reference), Some(short)) if *short == branch => {
                preview.refspecs = vec![format!("refs/heads/{branch}:{reference}")];
                preview.note = Some(format!(
                    "`push.default` is `simple` and the upstream `{reference}` has the same \
                     name as the local branch, which is the case `simple` allows."
                ));
            }
            (Some(reference), _) => {
                preview.note = Some(format!(
                    "`push.default` is `simple` and the upstream is `{reference}`, whose name \
                     differs from the local branch `{branch}`. `simple` refuses this case — \
                     that refusal is the safety property the mode exists for — so nothing \
                     would be pushed."
                ));
            }
            (None, _) => {
                preview.refspecs = vec![format!("refs/heads/{branch}:refs/heads/{branch}")];
                preview.note = Some(format!(
                    "`push.default` is `simple` and branch `{branch}` has no configured \
                     upstream, so this is the central-workflow arm: the same name on the \
                     remote."
                ));
            }
        },
        // `tracking` is git's deprecated alias for `upstream`; both are accepted
        // in a config file, so both are understood here.
        "upstream" | "tracking" => match &upstream {
            Some(reference) => {
                preview.refspecs = vec![format!("refs/heads/{branch}:{reference}")];
                preview.note = Some(format!(
                    "`push.default` is `{mode}`, so the push follows branch `{branch}`'s \
                     configured upstream."
                ));
            }
            None => {
                preview.note = Some(format!(
                    "`push.default` is `{mode}` but branch `{branch}` has no configured \
                     upstream, so a push would be refused and nothing would be sent."
                ));
            }
        },
        "current" => {
            preview.refspecs = vec![format!("refs/heads/{branch}:refs/heads/{branch}")];
            preview.note = Some(format!(
                "`push.default` is `current`, so branch `{branch}` goes to the same name on \
                 `{remote}` regardless of any upstream."
            ));
        }
        "matching" => {
            let names = |args: [&str; 3]| -> Option<Vec<String>> {
                let raw = git_read_raw(project_root, &args)?;
                let names = raw.lines().map(str::trim).filter(|name| !name.is_empty());
                Some(names.map(str::to_owned).collect())
            };
            let remote_prefix = format!("refs/remotes/{remote}/");
            let locals = names(["for-each-ref", "--format=%(refname:short)", "refs/heads"]);
            let tracked = names([
                "for-each-ref",
                "--format=%(refname)",
                remote_prefix.trim_end_matches('/'),
            ]);
            let (Some(locals), Some(tracked)) = (locals, tracked) else {
                preview.note = Some(format!(
                    "`push.default` is `matching`, and git could not list the branches of \
                     this repository and of `{remote}`, so what would be pushed is unknown."
                ));
                return preview;
            };
            let on_remote = |local: &String| {
                let same = |name: &String| name.strip_prefix(&remote_prefix) == Some(local);
                tracked.iter().any(same)
            };

            preview.refspecs = locals
                .iter()
                .filter(|local| on_remote(local))
                .map(|local| format!("refs/heads/{local}:refs/heads/{local}"))
                .collect();
            preview.note = Some(format!(
                "`push.default` is `matching`, which pushes **every** local branch that also \
                 exists on `{remote}` — not only the current one. That is the blast radius, \
                 so all of them are listed."
            ));
        }
        "nothing" => {
            preview.note = Some(
                "`push.default` is `nothing`, so a bare `git push` sends no refspec at all."
                    .to_string(),
            );
        }
        other => {
            // Forward compatibility, the same posture the config and journal
            // readers take: carry an unrecognised value through verbatim rather
            // than failing on it.
            preview.note = Some(format!(
                "`push.default` is `{other}`, which this build does not recognise, so no \
                 refspec is previewed. The value is reported verbatim rather than guessed at."
            ));
        }
    }

    preview
}

// ============================================================================
// Agent-worktree reads (Phase 25)
//
// Three read-only questions the agent observer (`crate::agents`) asks of a
// project and of each of its agent worktrees: which worktrees exist, how many
// commits a worktree's HEAD carries beyond the main worktree's HEAD, and how
// many paths it has changed. A running agent owns those worktrees, so no call
// takes an optional lock (D-B02): a `git status` that refreshed the index of a
// live agent's worktree, or took its `index.lock`, would be the observer
// perturbing the thing it observes. For the same reason a read in a worktree is
// built by `git_worktree_read`, which runs git only in a worktree of the
// project's own repository. Every call is also killed after
// [`AGENT_GIT_BUDGET`] (WR-02), so one wedged worktree cannot freeze the agents
// scan for the session.
//
// Failure is data: every helper answers `None` rather than erroring, and the
// caller renders that as `?` (D-C16).
// ============================================================================

/// `git worktree list --porcelain` output, raw, plus which record separator it
/// uses.
///
/// `raw` is untrimmed, because under `-z` the record separator is NUL and a
/// trailing empty record is how the last block ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PorcelainListing {
    pub raw: String,
    /// `true` for `-z` output (NUL-separated records); `false` for the
    /// newline-separated fallback older git produces.
    pub nul_separated: bool,
}

/// The project's worktrees, as git's porcelain listing.
///
/// Tries `worktree list --porcelain -z` first and, when that fails, retries
/// without `-z`: git older than 2.36 has no `-z` for this command, and the
/// newline form is still parseable (C-quoted paths aside). `None` when both
/// fail — not a repository, or no git. Never panics.
pub(crate) fn worktree_list_porcelain(project_root: &Path) -> Option<PorcelainListing> {
    let ask = |question| {
        let raw = ask_repository(project_root, question).ok()?;
        Some(String::from_utf8_lossy(&raw).into_owned())
    };
    if let Some(raw) = ask(RepositoryQuestion::WorktreesNul) {
        return Some(PorcelainListing {
            raw,
            nul_separated: true,
        });
    }
    ask(RepositoryQuestion::Worktrees).map(|raw| PorcelainListing {
        raw,
        nul_separated: false,
    })
}

/// The raw stdout of one git read in `worktree` ([`git_worktree_read`]), within
/// [`AGENT_GIT_BUDGET`].
fn read_in_worktree(project_root: &Path, worktree: &Path, args: &[&str]) -> Option<String> {
    git_worktree_read(project_root, worktree, args)?.stdout_within(AGENT_GIT_BUDGET)
}

/// Whether `s` is a full git object id: 40 (SHA-1) or 64 (SHA-256) lowercase
/// hex characters, and nothing else.
pub(crate) fn is_full_hex_sha(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// How many commits `worktree`'s HEAD carries beyond `base_sha`, `worktree` being one of
/// `project_root`'s own ([`git_worktree_read`]).
///
/// **`base_sha` is refused unless it is a full lowercase hex object id**, and
/// then git is not run at all. The value is formatted into an argument, so a
/// string such as `--output=x` must never reach argv as an option; a ref name
/// such as `HEAD~1` is refused too, because the only base this module means is
/// the main worktree's resolved HEAD. The worktree side is always the literal
/// `HEAD` inside `-C <worktree>`, so no branch name ever reaches argv (D-C04).
///
/// `None` when the worktree is not the project's own, when git fails or when its
/// output does not parse as `u32` — never a wrapped or saturated number (D-C16).
pub(crate) fn commits_ahead(project_root: &Path, worktree: &Path, base_sha: &str) -> Option<u32> {
    if !is_full_hex_sha(base_sha) {
        return None;
    }
    let range = format!("{base_sha}..HEAD");
    let raw = read_in_worktree(project_root, worktree, &["rev-list", "--count", &range])?;
    raw.trim().parse::<u32>().ok()
}

/// How many paths `git status --porcelain` reports in `worktree` — modified,
/// staged and untracked alike, changes inside a submodule left out.
///
/// It takes no optional lock and never refreshes the worktree's index. `None`
/// when `worktree` is not one of `project_root`'s own ([`git_worktree_read`]),
/// when git fails, when the project's own configuration defines a filter
/// ([`HostGitDir::can_compare_files`]) or when the count does not fit a `u32`.
pub(crate) fn dirty_count(project_root: &Path, worktree: &Path) -> Option<u32> {
    let read = git_worktree_read(project_root, worktree, STATUS_ARGS)?;
    let raw = read.comparing_files()?.stdout_within(AGENT_GIT_BUDGET)?;
    let lines = raw.lines().filter(|line| !line.trim().is_empty()).count();
    u32::try_from(lines).ok()
}

/// The subjects of at most `max` commits in `range`, newest first, read in the project
/// itself. [`worktree_log_subjects`] is the same for one of its worktrees.
///
/// **`range` is refused unless it is exactly `HEAD` or a full lowercase hex
/// object id followed by `..HEAD`**, and then git is not run at all — the same
/// rule, for the same reason, as [`commits_ahead`]: the value reaches argv, so
/// `--all`, `--output=x` or a ref name must never get there. The count is
/// bounded by `-n<max>`.
///
/// `None` when refused and when git fails (D-C16). An empty range is an empty list.
/// Blank subject lines are dropped.
pub(crate) fn log_subjects(project_root: &Path, range: &str, max: u32) -> Option<Vec<String>> {
    subjects_with(range, max, |args| {
        git_read_raw_within(project_root, args, AGENT_GIT_BUDGET)
    })
}

/// [`log_subjects`] in `worktree`, one of `project_root`'s own. `None` when it is not
/// ([`git_worktree_read`]).
pub(crate) fn worktree_log_subjects(
    project_root: &Path,
    worktree: &Path,
    range: &str,
    max: u32,
) -> Option<Vec<String>> {
    subjects_with(range, max, |args| {
        read_in_worktree(project_root, worktree, args)
    })
}

/// The range check and the line filter of the two subject readers around `read`.
fn subjects_with(
    range: &str,
    max: u32,
    read: impl FnOnce(&[&str]) -> Option<String>,
) -> Option<Vec<String>> {
    let allowed = range == "HEAD" || range.strip_suffix("..HEAD").is_some_and(is_full_hex_sha);
    if !allowed {
        return None;
    }
    let limit = format!("-n{max}");
    let raw = read(&["log", "--format=%s", &limit, range])?;
    let subjects = raw.lines().filter(|line| !line.trim().is_empty());
    Some(subjects.map(str::to_string).collect())
}

/// One row of a THIRD-PARTY repository's `git log`, in a type that cannot reach
/// a terminal cell unescaped.
///
/// **Every field is [`crate::text::Untrusted`], and that is the mechanism**
/// (D-21-10, T-21-23-01). This tool exists to watch other people's
/// repositories, so a commit subject here is attacker-controlled in the
/// strongest sense available — and a commit subject is the canonical Trojan
/// Source carrier (CVE-2021-42574). Until round 9 these were bare `String`s
/// rendered raw through a `List`/`ListItem`, which (measured per widget family)
/// PRESERVES `U+202E` and `U+00AD` all the way into a cell.
///
/// The retype is what makes the render sites compile errors rather than sites a
/// reader has to find: `Untrusted` implements no `Display`, `AsRef<str>`,
/// `Deref`, `Borrow<str>` or `Into<Cow<'_, str>>`, so `Span::raw(&entry.message)`
/// does not compile and `entry.message.shown()` is the only ergonomic
/// resolution. Where a field is genuinely wanted raw — the `git show` argument —
/// the call reads `as_raw_for_logic_only()` and is visible in a diff.
///
/// **Public-API note (D-21-10, `costly`).** These fields are `pub` on a crate
/// published to crates.io, so this is a semver-breaking change and lands in the
/// next minor. Fully revertible from git; no on-disk format changes.
#[derive(Debug, Clone)]
pub struct GitLogEntry {
    pub hash: crate::text::Untrusted,
    pub date: crate::text::Untrusted,
    pub author: crate::text::Untrusted,
    pub message: crate::text::Untrusted,
    /// Every `Co-authored-by` trailer value on this commit, names only, joined
    /// `", "` — or `None` when the commit carries no such trailer.
    ///
    /// **The case-insensitive match is GIT's, not ours** (QD-02). The format
    /// string asks for `%(trailers:key=Co-authored-by,...)`, and git's own
    /// trailer matcher is case-insensitive on the key, so `Co-Authored-By:`,
    /// `co-authored-by:` and every other spelling in the wild arrive here
    /// already matched. There is deliberately no hand-rolled key matcher; a
    /// second matcher would be a second thing to keep in agreement with git.
    ///
    /// **No known-model filter, and that is a decision** (QD-03). Every
    /// co-author is shown, model or human. A name list ("show it only if it
    /// looks like a model") is a closed list that is correct the day it lands
    /// and silent on the seventh name — the exact shape phase 19 DELETED
    /// rather than extended (D-08/19-11).
    ///
    /// `None` rather than an empty `Untrusted` on purpose: the render site
    /// branches on presence to decide whether to emit the column AND its
    /// separator, and an empty string would draw a dangling `"  ()"`.
    pub co_authors: Option<crate::text::Untrusted>,
    /// gitk-style lane glyphs for this row (`◍` commit, `◦` merge commit, `│` a parallel
    /// line of history, `╮` `╭` a lane opened by a merge, `╯` a lane joining back), padded
    /// to one width across the whole log so the hash column stays aligned.
    ///
    /// **Not [`crate::text::Untrusted`], deliberately:** this string is
    /// synthesised by `assign_lanes` from a fixed box-drawing alphabet. Not one byte
    /// of it comes from git output, so there is nothing to escape. It is EMPTY
    /// for every row when the log is linear (no information to draw), and for
    /// entries not produced by [`load_git_log`].
    pub graph: String,
}

/// One commit's full message plus its touched-file stat, loaded together.
///
/// One value rather than two actions, because the Enter arm wants both halves
/// of the same commit and two independent loads can land in either order under
/// two different selections (QD-07).
///
/// `hash` is [`crate::text::Untrusted`] even though it is only ever COMPARED.
/// Storing it as a bare `String` would leave a raw carrier in a struct whose
/// other fields are typed, and a later reader could render it without the
/// compiler asking — the same reasoning [`GitLogEntry`] records.
#[derive(Debug, Clone)]
pub struct GitCommitDetail {
    pub hash: crate::text::Untrusted,
    /// The commit message, ONE CARRIER PER LINE (QD-08).
    ///
    /// Not one `Untrusted` holding the whole body: measured,
    /// `crate::text::strip_terminal_controls` replaces every character below
    /// `0x20` — newline included — with the control replacement glyph, so a
    /// whole multi-line body in one carrier renders as a single glyph-joined
    /// line. Splitting at the producer is also what stops a body from
    /// smuggling a fake row into the pane (T-vr1-03).
    pub body: Vec<crate::text::Untrusted>,
    pub stat: GitDiffStat,
}

/// What a commit changed against its first parent.
///
/// **Public-API note.** `file_stats` holds file names of a third-party repository, so its
/// lines are [`crate::text::Untrusted`], as the fields of [`GitLogEntry`] are. The field is
/// `pub` on a crate published to crates.io: its type is semver-relevant.
#[derive(Debug, Clone, Default)]
pub struct GitDiffStat {
    pub files_changed: u32,
    pub insertions: u32,
    pub deletions: u32,
    /// git's `<file> | <count> <bar>` lines, one per file.
    pub file_stats: Vec<crate::text::Untrusted>,
}

/// Load git log entries for a project.
/// If `planning_only` is true, only shows commits touching `.planning/` files.
///
/// A repository without commits and a folder without a repository are an empty log. Every
/// other failure is an error that carries git's own reason ([`GitRead::failure`]).
pub async fn load_git_log(
    project_path: &Path,
    planning_only: bool,
    limit: usize,
) -> anyhow::Result<Vec<GitLogEntry>> {
    let max_count = format!("--max-count={limit}");
    let mut args = vec![
        "log",
        max_count.as_str(),
        // The trailer field sits BEFORE `%s`, not after (QD-11, T-vr1-02).
        // Keeping the subject LAST means `splitn(5, ..)` hands it every
        // remaining byte, so a crafted `\x1f` inside a third-party subject
        // cannot shift the hash, date, author or trailer slices along by one.
        //
        // Trailer values are joined by RECORD separator `\x1e`, so the UNIT
        // separator keeps its one job of splitting the five fields.
        // `--topo-order` guarantees every child precedes its parents, which
        // the lane assignment in `assign_lanes` depends on.
        "--topo-order",
        // The graph ids go FIRST as one `\x1f`-terminated field (`%H %P`, hex
        // and spaces only), so the existing five-field tail (subject last) is
        // untouched and `parse_git_log_line` still owns it.
        "--format=%H %P\x1f%h\x1f%ad\x1f%an\x1f%(trailers:key=Co-authored-by,valueonly,separator=%x1e)\x1f%s",
        "--date=short",
    ];

    if planning_only {
        // Path-limited history rewrites parents; `--parents` makes `%P` report
        // the REWRITTEN ones, so lanes connect the commits actually listed.
        args.extend(["--parents", "--", ".planning/"]);
    }

    // Untranslated messages, because `nothing_to_list` tells two of them apart.
    let mut read = project_read(project_path, &args).await?;
    read.command.env("LC_ALL", "C");
    let is_partial_clone = read.settings.is_partial_clone();
    let output = read.output_async().await?;

    if !output.status.success() {
        anyhow::ensure!(
            nothing_to_list(&output.stderr),
            GitRead::failure(is_partial_clone, &output.stderr)
        );
        return Ok(Vec::new());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut entries = Vec::new();
    let mut ids: Vec<(String, Vec<String>)> = Vec::new();
    for line in stdout.lines().filter(|l| !l.is_empty()) {
        let Some((id_field, rest)) = line.split_once('\x1f') else {
            continue;
        };
        let Some(entry) = parse_git_log_line(rest) else {
            continue;
        };
        let mut it = id_field.split_whitespace().map(str::to_string);
        let Some(id) = it.next() else { continue };
        ids.push((id, it.collect()));
        entries.push(entry);
    }

    for (entry, graph) in entries.iter_mut().zip(assign_lanes(&ids)) {
        entry.graph = graph;
    }

    Ok(entries)
}

/// Whether a `git log` that printed `stderr` failed only because there is nothing to list:
/// no commit yet, or no repository.
fn nothing_to_list(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr);
    text.contains("does not have any commits yet") || text.contains("not a git repository (or any")
}

/// What a failed git command printed on stderr, as one line.
///
/// All of git's lines are kept, joined with spaces: it states the cause and the command
/// that fixes it on different ones. At most 500 characters of them.
fn git_reason(stderr: &[u8]) -> String {
    const REASON_CAP: usize = 500;
    let stderr = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return "git gave no reason".to_owned();
    }
    lines.join(" ").chars().take(REASON_CAP).collect()
}

/// Lane glyphs, in the rounded style of `git-graph`. One cell per lane.
pub(crate) const GRAPH_COMMIT: char = '\u{25CD}'; // ◍
pub(crate) const GRAPH_MERGE: char = '\u{25E6}'; // ◦ (a commit with several parents)
pub(crate) const GRAPH_VERTICAL: char = '\u{2502}'; // │
pub(crate) const GRAPH_HORIZONTAL: char = '\u{2500}'; // ─
pub(crate) const GRAPH_CROSS: char = '\u{253C}'; // ┼
pub(crate) const GRAPH_OPEN_RIGHT: char = '\u{256E}'; // ╮ a lane opened right of the commit
pub(crate) const GRAPH_OPEN_LEFT: char = '\u{256D}'; // ╭ a lane opened left of the commit
pub(crate) const GRAPH_JOIN: char = '\u{256F}'; // ╯ a lane joining back

/// Widest graph column drawn, in lanes. Beyond this the rightmost lanes are
/// clipped rather than eating the subject's width.
const MAX_GRAPH_LANES: usize = 8;

/// Compute gitk-style lane glyphs for a topologically ordered log.
///
/// `commits` is `(full id, parent ids)` newest first, children before parents.
/// Returns one string per commit, all padded to the same width. A lane holds the
/// id it is waiting for; a commit takes the first lane waiting for it (extra
/// lanes waiting for it draw [`GRAPH_JOIN`] and close), hands its lane to its first
/// parent, and opens a new lane ([`GRAPH_OPEN_RIGHT`] or [`GRAPH_OPEN_LEFT`]) for every
/// further parent not already awaited.
///
/// Returns all-empty strings when no row needs more than one lane (a linear
/// history carries no information, and drawing it would only shift the
/// columns).
pub(crate) fn assign_lanes(commits: &[(String, Vec<String>)]) -> Vec<String> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows: Vec<Vec<char>> = Vec::with_capacity(commits.len());
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(commits.len());

    fn free_slot(lanes: &mut Vec<Option<String>>) -> usize {
        match lanes.iter().position(Option::is_none) {
            Some(s) => s,
            None => {
                lanes.push(None);
                lanes.len() - 1
            }
        }
    }

    for (id, parents) in commits {
        let matching: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.as_deref() == Some(id.as_str()))
            .map(|(i, _)| i)
            .collect();
        let col = match matching.first() {
            Some(&c) => c,
            None => free_slot(&mut lanes),
        };

        let mut glyphs: Vec<char> = lanes
            .iter()
            .map(|l| if l.is_some() { GRAPH_VERTICAL } else { ' ' })
            .collect();
        for &m in matching.iter().skip(1) {
            glyphs[m] = GRAPH_JOIN;
        }
        glyphs[col] = if parents.len() > 1 {
            GRAPH_MERGE
        } else {
            GRAPH_COMMIT
        };
        let mut span = (col, col);

        for &m in &matching {
            lanes[m] = None;
        }
        for &m in matching.iter().skip(1) {
            span = (span.0.min(m), span.1.max(m));
        }
        let mut parents_iter = parents.iter();
        if let Some(first) = parents_iter.next() {
            lanes[col] = Some(first.clone());
        }
        for p in parents_iter {
            if lanes.iter().any(|l| l.as_deref() == Some(p.as_str())) {
                continue;
            }
            let slot = free_slot(&mut lanes);
            lanes[slot] = Some(p.clone());
            if slot >= glyphs.len() {
                glyphs.resize(slot + 1, ' ');
            }
            glyphs[slot] = if slot > col {
                GRAPH_OPEN_RIGHT
            } else {
                GRAPH_OPEN_LEFT
            };
            span = (span.0.min(slot), span.1.max(slot));
        }
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        // A horizontal run joins the commit to every lane it forks or merges,
        // crossing any unrelated lane between (`┼`), as git-graph draws it.
        for cell in glyphs.iter_mut().take(span.1).skip(span.0 + 1) {
            *cell = match *cell {
                ' ' => GRAPH_HORIZONTAL,
                GRAPH_VERTICAL => GRAPH_CROSS,
                c => c,
            };
        }
        spans.push(span);
        rows.push(glyphs);
    }

    let width = rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .min(MAX_GRAPH_LANES);
    if rows.iter().map(Vec::len).max().unwrap_or(0) <= 1 {
        return vec![String::new(); commits.len()];
    }
    rows.into_iter()
        .zip(spans)
        .map(|(mut g, (lo, hi))| {
            if g.len() > width {
                // Keep the commit marker visible even when its lane is clipped.
                if g.iter()
                    .position(|&c| c == GRAPH_COMMIT || c == GRAPH_MERGE)
                    .is_some_and(|i| i >= width)
                {
                    g[width - 1] = GRAPH_COMMIT;
                }
                g.truncate(width);
            }
            g.resize(width, ' ');
            let mut out = String::with_capacity(width * 4);
            for (i, c) in g.into_iter().enumerate() {
                if i > 0 {
                    out.push(if i > lo && i <= hi {
                        GRAPH_HORIZONTAL
                    } else {
                        ' '
                    });
                }
                out.push(c);
            }
            out
        })
        .collect()
}

/// Parse ONE `git log` line in this module's format into an entry.
///
/// A free function rather than the closure it used to be so the parse is
/// testable without spawning git — the arity branch below is the whole point
/// and it needs to be exercised for a shape this build's own format string no
/// longer produces.
///
/// **Two arities, deliberately** (QD-11). The guard here was `parts.len() == 4`
/// and nothing else, so raising the format to five fields without this branch
/// would have dropped EVERY line and emptied the whole tab — silently, since a
/// log with no rows is indistinguishable from a repository with no commits. Five
/// parts is today's shape; four is the pre-trailer shape (an older git, or a
/// half-rolled-out build) and yields `co_authors: None`; anything else is still
/// dropped.
///
/// This stays THE one producer. Wrapping here rather than at each consumer is
/// what makes the carrier's guarantee structural: there is no other route from
/// `git log` stdout into a [`GitLogEntry`].
fn parse_git_log_line(line: &str) -> Option<GitLogEntry> {
    let parts: Vec<&str> = line.splitn(5, '\x1f').collect();
    match parts.len() {
        5 => Some(GitLogEntry {
            hash: Untrusted::from_untrusted_source(parts[0].to_string()),
            date: Untrusted::from_untrusted_source(parts[1].to_string()),
            author: Untrusted::from_untrusted_source(parts[2].to_string()),
            co_authors: parse_co_authors(parts[3]),
            message: Untrusted::from_untrusted_source(parts[4].to_string()),
            graph: String::new(),
        }),
        4 => Some(GitLogEntry {
            hash: Untrusted::from_untrusted_source(parts[0].to_string()),
            date: Untrusted::from_untrusted_source(parts[1].to_string()),
            author: Untrusted::from_untrusted_source(parts[2].to_string()),
            co_authors: None,
            message: Untrusted::from_untrusted_source(parts[3].to_string()),
            graph: String::new(),
        }),
        _ => None,
    }
}

/// The `Co-authored-by` trailer field as a single displayable value.
///
/// Input is git's `valueonly` rendering of every matched trailer, joined by
/// `\x1e`. Each value is conventionally `Name <address>`; the address is
/// dropped because a row has no width to spend on it and the name is what
/// answers "who wrote this". A value with no `<` is taken whole, since a
/// trailer whose author left the address off is still an author.
///
/// Deduplicated on the LOWERCASED form while preserving first-seen order
/// (QD-01): the same collaborator spelled two ways is one collaborator, and
/// order is the order git recorded rather than an order this function invents.
fn parse_co_authors(field: &str) -> Option<Untrusted> {
    let mut seen: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();

    for value in field.split('\x1e') {
        let name = match value.find('<') {
            Some(idx) => &value[..idx],
            None => value,
        }
        .trim();

        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        names.push(name.to_string());
    }

    if names.is_empty() {
        None
    } else {
        Some(Untrusted::from_untrusted_source(names.join(", ")))
    }
}

/// Load one commit's full message AND its diff stat, in one value.
///
/// Two subprocesses, one action (QD-07): `git show -s --format=%B` for the
/// message and the existing [`load_diff_stat`] for the files. When one of them
/// fails, the error carries git's own reason.
///
/// `hash` arrives RAW and goes out as an argv element — a lookup, not something
/// a human reads. An escaped hash would name no commit.
pub async fn load_commit_detail(
    project_path: &Path,
    hash: &str,
) -> anyhow::Result<GitCommitDetail> {
    let args = ["show", "-s", "--format=%B", hash];
    let read = project_read(project_path, &args).await?;
    let is_partial_clone = read.settings.is_partial_clone();
    let output = read.output_async().await?;

    anyhow::ensure!(
        output.status.success(),
        GitRead::failure(is_partial_clone, &output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = stdout.lines().collect();
    // `%B` ends with the message's own trailing newline, so `lines()`
    // would otherwise hand the pane a blank tail row per newline.
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let body = lines
        .into_iter()
        .map(|line| Untrusted::from_untrusted_source(line.to_string()))
        .collect();

    let stat = load_diff_stat(project_path, hash).await?;

    Ok(GitCommitDetail {
        hash: Untrusted::from_untrusted_source(hash.to_string()),
        body,
        stat,
    })
}

/// Load the diff stat of one commit against its first parent. The root commit is compared
/// with an empty tree. A `git show` that fails is an error with git's reason.
///
/// `git show` and not `git diff-tree`: with `-m --first-parent` the latter still prints one
/// stat per parent of a merge, and its `--diff-merges=first-parent` needs git 2.31.
pub async fn load_diff_stat(project_path: &Path, hash: &str) -> anyhow::Result<GitDiffStat> {
    let args = [
        "show",
        "--root",
        "-m",
        "--first-parent",
        "--stat",
        "--format=",
        "--no-color",
        hash,
    ];
    let read = project_read(project_path, &args).await?;
    let is_partial_clone = read.settings.is_partial_clone();
    let output = read.output_async().await?;

    anyhow::ensure!(
        output.status.success(),
        GitRead::failure(is_partial_clone, &output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();

    if lines.is_empty() {
        return Ok(GitDiffStat::default());
    }

    let mut stat = GitDiffStat::default();

    // Last line is the summary: " N files changed, N insertions(+), N deletions(-)"
    // All other lines are per-file stats
    let last_line = lines[lines.len() - 1];
    stat.file_stats = lines[..lines.len().saturating_sub(1)]
        .iter()
        .map(|s| Untrusted::from_untrusted_source(s.to_string()))
        .collect();

    // Parse summary line
    for part in last_line.split(',') {
        let part = part.trim();
        if part.contains("file") && part.contains("changed") {
            if let Some(n) = part.split_whitespace().next().and_then(|s| s.parse().ok()) {
                stat.files_changed = n;
            }
        } else if part.contains("insertion") {
            if let Some(n) = part.split_whitespace().next().and_then(|s| s.parse().ok()) {
                stat.insertions = n;
            }
        } else if part.contains("deletion") {
            if let Some(n) = part.split_whitespace().next().and_then(|s| s.parse().ok()) {
                stat.deletions = n;
            }
        }
    }

    Ok(stat)
}

#[cfg(all(test, unix))]
pub(crate) use tests::CommandRepo;
#[cfg(test)]
pub(crate) use tests::{git_ok, repo_with_commit};

#[cfg(test)]
mod tests {
    use super::super::git_host_dir::{config_from, settings_of, COPIED_KEYS};
    use super::*;
    use std::process::Command;
    use std::sync::Arc;

    /// Initialize a git repo with one commit in `dir`. Returns `false` if the
    /// sandbox forbids git init/commit (e.g. no writable identity), so callers
    /// can skip gracefully rather than fail.
    fn try_init_repo_with_commit(dir: &Path) -> bool {
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .ok()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };

        if !git(&["init"]) {
            return false;
        }
        // Use local (repo-scoped) identity so we don't depend on global config.
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test User"]);

        if std::fs::write(dir.join("file.txt"), "hello").is_err() {
            return false;
        }
        if !git(&["add", "file.txt"]) {
            return false;
        }
        git(&["commit", "-m", "initial commit"])
    }

    #[cfg(unix)]
    #[test]
    fn a_dirty_check_does_not_run_the_repositorys_fsmonitor() {
        let repo = tempfile::tempdir().unwrap();
        if !try_init_repo_with_commit(repo.path()) {
            // Sandbox forbids git commit: skip gracefully.
            return;
        }
        let marker = repo.path().join("marker");
        let config = repo.path().join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(&format!(
            "[core]\n\tfsmonitor = \"touch {}; false\"\n",
            marker.display()
        ));
        std::fs::write(&config, text).unwrap();
        assert_eq!(is_dirty(repo.path()), Some(false));
        assert!(head_sha(repo.path()).is_some());
        assert!(!marker.exists(), "the repository's fsmonitor ran");
    }

    /// Only a repository's `.git` is read, not a folder that is laid out like one.
    #[tokio::test]
    async fn a_project_folder_laid_out_as_a_repository_is_not_read() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let others = tempfile::tempdir().unwrap();
        let bare = others.path().join("bare");
        let worktree = others.path().join("worktree");
        let path = |path: &Path| path.to_str().unwrap().to_string();
        assert!(git_ok(
            root,
            &["clone", "--quiet", "--bare", ".", &path(&bare)]
        ));
        assert!(git_ok(
            &bare,
            &["worktree", "add", "--quiet", "-b", "wt", &path(&worktree)]
        ));

        for (dir, read) in [(root, true), (&*worktree, true), (&*bare, false)] {
            assert_eq!(head_sha(dir).is_some(), read, "{dir:?}");
            let subjects = log_subjects(dir, "HEAD", 5);
            assert_eq!(subjects.is_some_and(|s| !s.is_empty()), read, "{dir:?}");
            // A folder that git may not read is a failed log, with git's reason.
            match load_git_log(dir, false, 5).await {
                Ok(log) => assert!(read && !log.is_empty(), "{dir:?}"),
                Err(error) => assert!(!read, "{dir:?}: {error}"),
            }
        }
    }

    /// Quick task 261201-89j: the probe is `git check-ignore -q --no-index --
    /// .planning`, true only for exit 0.
    #[test]
    fn planning_dir_gitignored_follows_git_check_ignore() {
        let init = |dir: &Path| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .arg("init")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        let ignored = tempfile::tempdir().unwrap();
        if !init(ignored.path()) {
            // Sandbox forbids git init: skip gracefully.
            return;
        }
        std::fs::create_dir(ignored.path().join(".planning")).unwrap();
        std::fs::write(ignored.path().join(".gitignore"), ".planning/\n").unwrap();
        assert_eq!(planning_dir_gitignored(ignored.path()), Some(true));

        // A repo-level negation outranks any user-level excludes file, so the
        // result does not depend on the developer's machine.
        let tracked = tempfile::tempdir().unwrap();
        assert!(init(tracked.path()));
        std::fs::create_dir(tracked.path().join(".planning")).unwrap();
        std::fs::write(tracked.path().join(".gitignore"), "!.planning/\n").unwrap();
        assert_eq!(planning_dir_gitignored(tracked.path()), Some(false));

        let not_a_repo = tempfile::tempdir().unwrap();
        assert_eq!(planning_dir_gitignored(not_a_repo.path()), Some(false));

        std::fs::write(ignored.path().join(".git/commondir"), ".\n").unwrap();
        let answer = planning_dir_gitignored(ignored.path());
        assert_eq!(answer, None, "git was not asked");
    }

    #[test]
    fn git_dir_pair_differs_only_in_a_linked_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let main = root.join("main");
        std::fs::create_dir_all(&main).unwrap();
        if !try_init_repo_with_commit(&main) {
            // Sandbox forbids git commit — skip gracefully.
            return;
        }
        let added = Command::new("git")
            .arg("-C")
            .arg(&main)
            .args([
                "worktree",
                "add",
                "--quiet",
                "-b",
                "wt",
                ".claude/worktrees/agent-x",
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        assert!(added, "git worktree add");
        let worktree = main.join(".claude/worktrees/agent-x");

        let (git_dir, common) = git_dir_pair(&main).expect("main has a git dir pair");
        assert_eq!(git_dir, common, "main worktree: git dir is the common dir");
        assert_eq!(common, main.join(".git"));

        let (git_dir, common) = git_dir_pair(&worktree).expect("worktree has a git dir pair");
        assert_ne!(git_dir, common, "linked worktree: the two differ");
        assert_eq!(common, main.join(".git"));

        assert_eq!(git_dir_pair(&root), None, "not a repository");
    }

    // ========================================================================
    // The run-delta git half (D-11)
    // ========================================================================

    #[test]
    fn head_sha_and_is_dirty_report_a_clean_repo_with_one_commit() {
        let tmp =
            std::env::temp_dir().join(format!("gsd_git_ops_test_headclean_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        if !try_init_repo_with_commit(&tmp) {
            // Sandbox forbids git commit — skip gracefully.
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }

        let sha = head_sha(&tmp);
        assert!(
            sha.as_deref().is_some_and(|s| s.len() >= 7),
            "expected a HEAD sha in a repo with one commit, got: {sha:?}"
        );
        assert_eq!(
            is_dirty(&tmp),
            Some(false),
            "a freshly committed tree is clean"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_untracked_file_flips_the_dirty_flag() {
        let tmp =
            std::env::temp_dir().join(format!("gsd_git_ops_test_dirty_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        if !try_init_repo_with_commit(&tmp) {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }

        assert_eq!(is_dirty(&tmp), Some(false), "clean before the write");
        std::fs::write(tmp.join("untracked.txt"), "new work").unwrap();
        assert_eq!(
            is_dirty(&tmp),
            Some(true),
            "an untracked file is a change the agent made and must read as dirty"
        );

        // The sha must NOT move for an uncommitted change — the two signals are
        // independent.
        let sha_before = head_sha(&tmp);
        assert!(sha_before.is_some(), "the repo still has its commit");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn both_new_helpers_return_none_for_a_non_git_dir_without_erroring() {
        let tmp =
            std::env::temp_dir().join(format!("gsd_git_ops_test_headnogit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        assert!(
            head_sha(&tmp).is_none(),
            "a directory that is not a repository has no HEAD"
        );
        assert!(
            is_dirty(&tmp).is_none(),
            "an unknown dirty state is None, never a fabricated false"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    // ========================================================================
    // The dry-run preview half (D-22)
    //
    // Each test builds a real temporary repository and sets the specific config
    // keys under test with `git -C <root> config`, never by hand-editing
    // `.git/config` — the point is to exercise the same reader git itself would.
    // ========================================================================

    /// Run one git command in `dir`, reporting only whether it succeeded.
    pub(crate) fn git_ok(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .ok()
            .map(|out| out.status.success())
            .unwrap_or(false)
    }

    /// A repository with one commit, or `None` when the sandbox forbids git.
    pub(crate) fn repo_with_commit() -> Option<tempfile::TempDir> {
        let dir = tempfile::TempDir::new().ok()?;
        if !try_init_repo_with_commit(dir.path()) {
            return None;
        }
        Some(dir)
    }

    #[test]
    fn push_refspecs_renders_the_upstream_pair_under_push_default_simple() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let branch = current_branch(root).expect("a fresh repo with a commit is on a branch");

        assert!(git_ok(
            root,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/demo.git"
            ]
        ));
        assert!(git_ok(
            root,
            &["config", &format!("branch.{branch}.remote"), "origin"]
        ));
        assert!(git_ok(
            root,
            &[
                "config",
                &format!("branch.{branch}.merge"),
                &format!("refs/heads/{branch}"),
            ]
        ));
        assert!(git_ok(root, &["config", "push.default", "simple"]));

        let preview = push_refspecs(root);

        assert_eq!(
            preview.remote.as_deref(),
            Some("origin"),
            "the remote is read from branch.{branch}.remote"
        );
        assert_eq!(
            preview.url.as_deref(),
            Some("https://example.invalid/demo.git"),
            "the URL is carried verbatim so the user recognises their own remote"
        );
        assert_eq!(
            preview.refspecs,
            vec![format!("refs/heads/{branch}:refs/heads/{branch}")],
            "a same-named upstream under `simple` renders the fully-qualified pair"
        );
        assert!(
            preview.refspecs[0].starts_with("refs/heads/") && preview.refspecs[0].contains(':'),
            "never a bare branch name — the destination has to be visible"
        );
    }

    #[test]
    fn push_refspecs_reports_a_detached_head_as_having_no_refspec() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        assert!(git_ok(
            root,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/demo.git"
            ]
        ));
        assert!(git_ok(root, &["checkout", "--detach"]));

        assert!(
            current_branch(root).is_none(),
            "a detached HEAD has no branch, and None is the honest answer"
        );

        let preview = push_refspecs(root);
        assert!(
            preview.refspecs.is_empty(),
            "there is no branch to push, so there is no refspec: {:?}",
            preview.refspecs
        );
        assert!(
            preview.note.is_some(),
            "an empty list without a reason reads as a missing section"
        );
    }

    #[test]
    fn push_refspecs_reports_no_remote_rather_than_guessing_origin() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        // Deliberately no `git remote add`.

        let preview = push_refspecs(root);
        assert_eq!(
            preview.remote, None,
            "guessing `origin` when no remote exists would report a push that cannot happen"
        );
        assert!(preview.url.is_none(), "no remote means no URL");
        assert!(preview.refspecs.is_empty(), "and no refspec");
        assert!(
            preview
                .note
                .as_deref()
                .is_some_and(|note| note.contains("no remote") || note.contains("No remote")),
            "the note has to say a push would fail, got: {:?}",
            preview.note
        );
    }

    #[test]
    fn push_refspecs_prefers_an_explicit_remote_push_refspec_over_push_default() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let branch = current_branch(root).expect("a fresh repo with a commit is on a branch");

        assert!(git_ok(
            root,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/demo.git"
            ]
        ));
        assert!(git_ok(
            root,
            &["config", &format!("branch.{branch}.remote"), "origin"]
        ));
        assert!(git_ok(
            root,
            &[
                "config",
                &format!("branch.{branch}.merge"),
                &format!("refs/heads/{branch}"),
            ]
        ));
        // `simple` would have rendered `<b>:<b>`; the explicit refspec must win.
        assert!(git_ok(root, &["config", "push.default", "simple"]));
        assert!(git_ok(
            root,
            &[
                "config",
                "--add",
                "remote.origin.push",
                &format!("refs/heads/{branch}:refs/heads/deploy"),
            ]
        ));

        let preview = push_refspecs(root);
        assert_eq!(
            preview.refspecs,
            vec![format!("refs/heads/{branch}:refs/heads/deploy")],
            "an explicit remote.<r>.push is authoritative and push.default is not consulted"
        );
        assert!(
            preview
                .note
                .as_deref()
                .is_some_and(|note| note.contains("remote.origin.push")),
            "the note has to say where the refspecs came from, got: {:?}",
            preview.note
        );
    }

    #[test]
    fn working_tree_stat_lists_untracked_files_separately_from_the_stat() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();

        std::fs::write(root.join("file.txt"), "hello, and then some more").unwrap();
        std::fs::write(root.join("untracked.txt"), "brand new").unwrap();

        let stat = working_tree_stat(root).expect("git can say");
        let rendered = stat.stat_lines.join("\n");

        assert!(
            rendered.contains("file.txt"),
            "the tracked modification belongs in the stat, got: {rendered:?}"
        );
        assert!(
            !rendered.contains("untracked.txt"),
            "`git diff --stat` does not list untracked files, and this test is what proves \
             the preview does not silently rely on it doing so; got: {rendered:?}"
        );
        assert_eq!(
            stat.untracked,
            vec!["untracked.txt".to_string()],
            "the untracked list is where a file a `git add -A` would sweep up shows up"
        );
    }

    #[test]
    fn working_tree_stat_is_empty_rather_than_erroring_for_a_non_git_dir() {
        let tmp = tempfile::TempDir::new().expect("temp dir");

        let stat = working_tree_stat(tmp.path());
        assert_eq!(
            stat,
            Some(WorkingTreeStat::default()),
            "a directory that is not a repository has an empty preview, never an error"
        );
        assert!(current_branch(tmp.path()).is_none(), "and no branch either");
    }

    // ========================================================================
    // The co-author trailer and the commit body (260916-vr1)
    //
    // The pure-parser arms take a hand-built log line, so they need no repo and
    // run everywhere. The two real-repo arms exist for the one claim a
    // hand-built line CANNOT make: that git's own `%(trailers:key=...)`
    // matching is what supplies the case-insensitivity (QD-02), not a matcher
    // of ours. Those skip gracefully where the sandbox forbids `git commit`.
    // ========================================================================

    /// Initialize a repo in `dir` with one commit carrying `message` verbatim.
    ///
    /// `try_init_repo_with_commit`'s message is fixed, and these tests turn on
    /// what is IN the message — a trailer block, a multi-line body — so the
    /// message has to be the parameter.
    fn try_init_repo_with_message(dir: &Path, message: &str) -> bool {
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .ok()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };

        if !git(&["init"]) {
            return false;
        }
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test User"]);

        if std::fs::write(dir.join("file.txt"), "hello").is_err() {
            return false;
        }
        if !git(&["add", "file.txt"]) {
            return false;
        }
        git(&["commit", "-m", message])
    }

    /// A repository whose single commit carries `message`, or `None` when the
    /// sandbox forbids git.
    fn repo_with_message(message: &str) -> Option<tempfile::TempDir> {
        let dir = tempfile::TempDir::new().ok()?;
        if !try_init_repo_with_message(dir.path(), message) {
            return None;
        }
        Some(dir)
    }

    #[tokio::test]
    async fn a_co_authored_by_trailer_is_parsed_case_insensitively_from_a_real_repo() {
        // The SPELLING here is the point: `Co-Authored-By`, not the lowercase
        // `Co-authored-by` the format string asks for. Nothing in this codebase
        // lowercases it — git's trailer matcher does (QD-02). If that ever
        // stopped being true this arm goes red and the fix is the format
        // string, not a matcher of ours.
        let Some(repo) = repo_with_message(
            "subject line\n\nCo-Authored-By: Claude Opus 5 <noreply@anthropic.com>\n",
        ) else {
            return;
        };

        let entries = load_git_log(repo.path(), false, 10)
            .await
            .expect("git log in a real repo");
        let entry = entries.first().expect("one commit");

        let shown = entry
            .co_authors
            .as_ref()
            .map(|c| c.shown().to_string())
            .unwrap_or_default();
        assert_eq!(
            shown, "Claude Opus 5",
            "the trailer value's name survives and its address is discarded"
        );
        assert_eq!(
            entry.message.shown().to_string(),
            "subject line",
            "the subject stays LAST in the format, so it is unaffected by the new field"
        );
    }

    #[tokio::test]
    async fn a_commit_with_no_trailer_parses_to_no_co_authors() {
        let Some(repo) = repo_with_message("a commit nobody co-authored") else {
            return;
        };

        let entries = load_git_log(repo.path(), false, 10)
            .await
            .expect("git log in a real repo");
        let entry = entries.first().expect("one commit");

        assert!(
            entry.co_authors.is_none(),
            "an absent trailer is None, never an empty string that would render \
             a dangling separator"
        );
    }

    #[test]
    fn two_co_authored_by_trailers_are_deduped_and_joined() {
        let line = format!(
            "abc1234\x1f2026-09-17\x1fHuman\x1f{}\x1fthe subject",
            "Claude Opus 5 <a@example.com>\x1eGPT Five <b@example.com>\x1eclaude opus 5 <c@example.com>"
        );
        let entry = parse_git_log_line(&line).expect("a five-field line parses");

        assert_eq!(
            entry
                .co_authors
                .as_ref()
                .map(|c| c.shown().to_string())
                .unwrap_or_default(),
            "Claude Opus 5, GPT Five",
            "both names, first-seen order, and the case-differing repeat folded away"
        );
    }

    #[test]
    fn a_four_field_log_line_still_parses() {
        // The arity guard used to be `parts.len() == 4` and nothing else.
        // Bumping the format to five fields without this branch would have
        // emptied the WHOLE log on any git that did not emit the trailer field
        // (QD-11) — the failure mode being guarded here is silence, not an
        // error message.
        let line = "abc1234\x1f2026-09-17\x1fHuman\x1fthe subject";
        let entry = parse_git_log_line(line).expect("a four-field line still parses");

        assert_eq!(entry.message.shown().to_string(), "the subject");
        assert!(entry.co_authors.is_none());

        assert!(
            parse_git_log_line("abc1234\x1f2026-09-17\x1fHuman").is_none(),
            "three fields is still dropped"
        );
    }

    #[tokio::test]
    async fn a_commit_body_is_carried_one_untrusted_per_line() {
        let Some(repo) = repo_with_message("subject\n\nfirst body line\nsecond body line") else {
            return;
        };

        let head = head_sha(repo.path()).expect("a repo with one commit has a HEAD");
        let detail = load_commit_detail(repo.path(), &head)
            .await
            .expect("git show in a real repo");

        let shown: Vec<String> = detail.body.iter().map(|l| l.shown().to_string()).collect();
        assert_eq!(
            shown,
            vec![
                "subject".to_string(),
                String::new(),
                "first body line".to_string(),
                "second body line".to_string(),
            ],
            "four lines, one carrier each — and no trailing blank from %B's newline"
        );

        // The reason the split happens at the PRODUCER: `strip_terminal_controls`
        // replaces every char below 0x20, newline included, so a whole body in
        // one carrier renders as a single glyph-joined line (QD-08).
        for line in &shown {
            assert!(
                !line.contains(crate::text::CONTROL_REPLACEMENT),
                "a line that still held a newline would show the control \
                 replacement glyph instead: {line:?}"
            );
        }
    }

    // ========================================================================
    // Agent-worktree reads (Phase 25)
    // ========================================================================

    /// A project with one agent worktree that is one commit ahead and holds one
    /// untracked file.
    struct WorktreeFixture {
        tmp: tempfile::TempDir,
        root: PathBuf,
        worktree: PathBuf,
        base: String,
    }

    impl WorktreeFixture {
        /// `None` when the sandbox forbids git.
        fn new() -> Option<Self> {
            Self::with_init(|_| vec!["init".to_owned()])
        }

        /// `init` gives the `git init` arguments for the temp directory. The project is
        /// `<temp directory>/project`.
        fn with_init(init: impl FnOnce(&Path) -> Vec<String>) -> Option<Self> {
            let tmp = tempfile::tempdir().ok()?;
            let top = tmp.path().canonicalize().ok()?;
            let root = top.join("project");
            std::fs::create_dir(&root).ok()?;
            let init = init(&top);
            let init: Vec<&str> = init.iter().map(String::as_str).collect();
            // The second `git init` inside only reinitializes the repository.
            if !git_ok(&root, &init) || !try_init_repo_with_commit(&root) {
                return None;
            }
            let base = head_sha(&root).expect("a repo with one commit has a HEAD");
            let worktree = root.join(".claude/worktrees/agent-x");
            let path = worktree.to_str().expect("a UTF-8 temp path");
            assert!(git_ok(
                &root,
                &["worktree", "add", "--quiet", "-b", "wt", path]
            ));
            std::fs::write(worktree.join("a.txt"), "a").unwrap();
            assert!(git_ok(&worktree, &["add", "a.txt"]));
            assert!(git_ok(&worktree, &["commit", "-m", "ahead", "--quiet"]));
            std::fs::write(worktree.join("new.txt"), "new").unwrap();
            Some(Self {
                tmp,
                root,
                worktree,
                base,
            })
        }

        /// The worktree's directory below the project's `.git/worktrees`.
        fn admin(&self) -> PathBuf {
            self.root.join(".git/worktrees/agent-x")
        }

        /// Commits ahead, dirty count and commit subjects of the worktree.
        fn read(&self) -> (Option<u32>, Option<u32>, Option<Vec<String>>) {
            (
                commits_ahead(&self.root, &self.worktree, &self.base),
                dirty_count(&self.root, &self.worktree),
                worktree_log_subjects(
                    &self.root,
                    &self.worktree,
                    &format!("{}..HEAD", self.base),
                    50,
                ),
            )
        }
    }

    /// What [`WorktreeFixture::read`] gives for the untouched worktree.
    fn read_in_full() -> (Option<u32>, Option<u32>, Option<Vec<String>>) {
        (Some(1), Some(1), Some(vec!["ahead".to_owned()]))
    }

    #[test]
    fn a_worktree_of_the_project_is_read() {
        let Some(fx) = WorktreeFixture::new() else {
            return;
        };
        assert_eq!(fx.read(), read_in_full(), "git's own absolute pointer");

        std::fs::write(
            fx.worktree.join(".git"),
            "gitdir: ../../../.git/worktrees/agent-x\n",
        )
        .unwrap();
        assert_eq!(fx.read(), read_in_full(), "the same pointer, relative");
    }

    #[cfg(unix)]
    #[test]
    fn a_worktree_of_a_project_registered_through_a_symlink_is_read() {
        let Some(mut fx) = WorktreeFixture::new() else {
            return;
        };
        let link = fx.tmp.path().join("link");
        std::os::unix::fs::symlink(&fx.root, &link).unwrap();
        fx.root = link;
        assert_eq!(fx.read(), read_in_full());
    }

    #[cfg(unix)]
    #[test]
    fn a_worktree_that_is_not_the_projects_own_is_not_read() {
        type Change = fn(&WorktreeFixture);
        let cases: &[(&str, Change)] = &[
            ("`.git` is a directory", |fx| {
                std::fs::remove_file(fx.worktree.join(".git")).unwrap();
                assert!(try_init_repo_with_commit(&fx.worktree));
            }),
            ("`.git` is a symlink", |fx| {
                let pointer = fx.worktree.join(".git");
                let moved = fx.tmp.path().join("pointer");
                std::fs::rename(&pointer, &moved).unwrap();
                std::os::unix::fs::symlink(&moved, &pointer).unwrap();
            }),
            ("`.git` names another repository", |fx| {
                let other = fx.tmp.path().join("other");
                std::fs::create_dir(&other).unwrap();
                assert!(try_init_repo_with_commit(&other));
                std::fs::write(
                    fx.worktree.join(".git"),
                    format!("gitdir: {}\n", other.join(".git").display()),
                )
                .unwrap();
            }),
            ("`commondir` names another directory", |fx| {
                let other = fx.tmp.path().join("other");
                std::fs::create_dir(&other).unwrap();
                assert!(try_init_repo_with_commit(&other));
                std::fs::write(
                    fx.admin().join("commondir"),
                    format!("{}\n", other.join(".git").display()),
                )
                .unwrap();
            }),
            ("a `config.worktree`", |fx| {
                std::fs::write(fx.admin().join("config.worktree"), "").unwrap();
            }),
            ("the repository allows a `config.worktree`", |fx| {
                assert!(git_ok(
                    &fx.root,
                    &["config", "extensions.worktreeConfig", "true"]
                ));
            }),
            ("a `commondir` in the project's `.git`", |fx| {
                std::fs::write(fx.root.join(".git/commondir"), ".\n").unwrap();
            }),
        ];
        let mut read_anyway = Vec::new();
        for (name, change) in cases {
            let Some(fx) = WorktreeFixture::new() else {
                return;
            };
            assert_eq!(fx.read(), read_in_full(), "before the change: {name}");
            change(&fx);
            let read = fx.read();
            if read != (None, None, None) {
                read_anyway.push((name, read));
            }
        }
        assert!(read_anyway.is_empty(), "{read_anyway:#?}");
    }

    #[test]
    fn a_project_whose_git_dir_is_elsewhere_has_its_own_expected_dir() {
        let separate = |dir: PathBuf| {
            vec![
                "init".to_owned(),
                format!("--separate-git-dir={}", dir.display()),
            ]
        };
        let Some(outside) = WorktreeFixture::with_init(|top| separate(top.join("gitdir"))) else {
            return;
        };
        assert!(outside.root.join(".git").is_file(), "`.git` is a pointer");
        assert!(outside.tmp.path().join("gitdir/HEAD").is_file());
        assert_eq!(outside.read(), read_in_full(), "outside the project");

        let inside = WorktreeFixture::with_init(|top| separate(top.join("project/gitdir")))
            .expect("git worked a moment ago");
        assert_eq!(
            inside.read(),
            (None, None, None),
            "inside the project folder"
        );
        assert_eq!(
            head_sha(&inside.root),
            Some(inside.base.clone()),
            "the project itself is read either way"
        );
    }

    #[test]
    fn a_redirected_main_git_dir_is_not_read() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        assert!(head_sha(root).is_some());
        std::fs::write(root.join(".git/commondir"), ".\n").unwrap();
        assert_eq!(head_sha(root), None);
        assert_eq!(worktree_list_porcelain(root), None);
        assert_eq!(log_subjects(root, "HEAD", 50), None);
        assert_eq!(working_tree_stat(root), None);
    }

    #[test]
    fn worktree_reads_are_pinned_and_project_reads_keep_gits_ownership_check() {
        let Some(fx) = WorktreeFixture::new() else {
            return;
        };
        let env = |read: &GitRead, name: &str| {
            read.command
                .get_envs()
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| value)
                .map(|value| {
                    Path::new(value)
                        .canonicalize()
                        .expect("the variable names an existing path")
                })
        };
        let objects = fx.root.join(".git/objects");

        let worktree =
            git_worktree_read(&fx.root, &fx.worktree, STATUS_ARGS).expect("the project's own");
        assert_eq!(env(&worktree, "GIT_DIR"), Some(fx.admin()));
        assert_eq!(env(&worktree, "GIT_WORK_TREE"), Some(fx.worktree.clone()));

        // With GIT_DIR set, git does not check whom the repository belongs to.
        let project = git_project_read(&fx.root, STATUS_ARGS).expect("a plain checkout");
        assert_eq!(env(&project, "GIT_DIR"), None);
        assert_eq!(env(&project, "GIT_WORK_TREE"), None);

        for read in [&worktree, &project] {
            assert_eq!(env(read, "GIT_OBJECT_DIRECTORY"), Some(objects.clone()));
            let folder = env(read, "GIT_COMMON_DIR").expect("a folder of our own");
            assert!(!folder.starts_with(&fx.root), "{folder:?}");
            let listed = keys_of(&folder.join("config"));
            assert!(!listed.is_empty(), "git init writes some of the keys");
            for key in listed {
                let same = |copied: &&str| copied.eq_ignore_ascii_case(&key);
                assert!(COPIED_KEYS.iter().any(same), "{key} is copied");
            }

            let args: Vec<&str> = read.command.get_args().filter_map(|a| a.to_str()).collect();
            assert!(args.starts_with(GIT_HARDENING), "{args:?}");
            assert!(args.contains(&"log.showSignature=false"), "{args:?}");
            assert!(args.contains(&"--ignore-submodules=all"), "{args:?}");
        }
        let folder = env(&project, "GIT_COMMON_DIR").unwrap();
        drop(project);
        assert!(!folder.exists(), "the folder goes with the read");
    }

    /// The names of the keys in the configuration file at `path`, as git reads it.
    fn keys_of(path: &Path) -> Vec<String> {
        let out = Command::new("git")
            .args(["config", "--name-only", "--list", "--file"])
            .arg(path)
            .output()
            .expect("run git");
        assert!(out.status.success(), "{}", git_reason(&out.stderr));
        let names = String::from_utf8(out.stdout).unwrap();
        names.lines().map(str::to_owned).collect()
    }

    #[test]
    fn copied_values_come_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        let every_byte: Vec<u8> = (1..=127).collect();
        for value in [
            &b"plain"[..],
            b"",
            b" blanks around ",
            b"a \"quoted\" \\ value\\",
            b"two\nlines\tand a tab\n",
            b"# no comment ; here",
            b"a\r\nb\r",
            b"[core]",
            b"\xc3\xbc \xff",
            &every_byte,
        ] {
            let answer = [&b"core.excludesfile\n"[..], value, b"\0"].concat();
            std::fs::write(&file, config_from(&answer).unwrap()).unwrap();
            let out = Command::new("git")
                .args(["config", "--file"])
                .arg(&file)
                .args(["--null", "--get", "core.excludesfile"])
                .output()
                .expect("run git");
            let wanted = [value, b"\0"].concat();
            assert_eq!(out.stdout, wanted, "{}", String::from_utf8_lossy(value));
        }
    }

    #[test]
    fn the_settings_are_asked_for_once_per_state_of_the_configuration() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let dirs = git_dirs(root).unwrap().expect("a repository");
        let settings = || settings_of(root, &dirs).expect("the settings");
        let first = settings();
        assert!(Arc::ptr_eq(&first, &settings()), "an unchanged config");

        assert!(git_ok(root, &["config", "core.quotePath", "false"]));
        let second = settings();
        assert_ne!(first, second, "a changed config");
        assert!(Arc::ptr_eq(&second, &settings()), "and unchanged again");

        std::fs::write(root.join("more"), "[core]\n\tabbrev = 9\n").unwrap();
        assert!(git_ok(root, &["config", "Include.path", "../more"]));
        let third = settings();
        assert!(
            !Arc::ptr_eq(&third, &settings()),
            "another file decides too"
        );
        std::fs::write(root.join("more"), "[core]\n\tabbrev = 12\n").unwrap();
        assert_ne!(third, settings(), "the change of the other file is seen");
    }

    /// A repository whose configuration names one command wherever git takes one. The
    /// command makes a marker file.
    #[cfg(unix)]
    pub(crate) struct CommandRepo {
        dir: tempfile::TempDir,
        /// The object of `file.txt` in the last commit. It is not in the repository.
        pub(crate) lost: String,
    }

    /// The keys that take a command, `m` for each name the user chooses.
    #[cfg(unix)]
    const COMMAND_KEYS: &[&str] = &[
        "alias.m",
        "browser.m.cmd",
        "core.alternateRefsCommand",
        "core.askPass",
        "core.editor",
        "core.fsmonitor",
        "core.gitProxy",
        "core.pager",
        "core.sshCommand",
        "credential.helper",
        "diff.external",
        "diff.m.command",
        "diff.m.textconv",
        "difftool.m.cmd",
        "filter.m.clean",
        "filter.m.process",
        "filter.m.smudge",
        "gc.recentObjectsHook",
        "gpg.openpgp.program",
        "gpg.program",
        "gpg.ssh.defaultKeyCommand",
        "gpg.ssh.program",
        "gpg.x509.program",
        "guitool.m.cmd",
        "help.browser",
        "hook.m.command",
        "instaweb.browser",
        "interactive.diffFilter",
        "man.m.cmd",
        "merge.m.driver",
        "mergetool.m.cmd",
        "pager.cat-file",
        "pager.config",
        "pager.diff",
        "pager.for-each-ref",
        "pager.log",
        "pager.ls-files",
        "pager.merge-base",
        "pager.remote",
        "pager.rev-list",
        "pager.rev-parse",
        "pager.show",
        "pager.symbolic-ref",
        "pager.worktree",
        "remote.m.vcs",
        "remote.origin.receivepack",
        "remote.origin.uploadpack",
        "sendemail.ccCmd",
        "sendemail.headerCmd",
        "sendemail.toCmd",
        "sequence.editor",
        "trailer.m.cmd",
        "trailer.m.command",
        "uploadpack.packObjectsHook",
        "web.browser",
    ];

    #[cfg(unix)]
    impl CommandRepo {
        /// `None` when the sandbox forbids git.
        pub(crate) fn new() -> Option<CommandRepo> {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().ok()?;
            let top = dir.path().canonicalize().ok()?;
            let root = top.join("project");
            std::fs::create_dir(&root).unwrap();
            if !try_init_repo_with_commit(&root) {
                return None;
            }
            std::fs::write(root.join(".gitattributes"), "* filter=m diff=m merge=m\n").unwrap();
            std::fs::write(root.join("file.txt"), "second").unwrap();
            for args in [
                &["add", "."][..],
                &["commit", "-m", "second"],
                &["remote", "add", "origin", "/"],
                &["config", "remote.origin.promisor", "true"],
                &["config", "hook.m.event", "post-index-change"],
                &["config", "log.showSignature", "true"],
                &["config", "extensions.worktreeConfig", "true"],
            ] {
                assert!(git_ok(&root, args), "{args:?}");
            }
            let lost = git_read(&root, &["rev-parse", "HEAD:file.txt"]).expect("the blob");
            let (folder, name) = lost.split_at(2);
            std::fs::remove_file(root.join(".git/objects").join(folder).join(name)).unwrap();
            // Another size than the one in the index, so git has to read the file.
            std::fs::write(root.join("file.txt"), "changed since").unwrap();

            let command = top.join("mark");
            let script = "#!/bin/sh\n: > \"$(dirname \"$0\")/marker\"\n";
            std::fs::write(&command, script).unwrap();
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&command, executable).unwrap();
            let hooks = root.join(".git/hooks");
            for hook in [
                "post-index-change",
                "reference-transaction",
                "post-checkout",
            ] {
                let _ = std::fs::remove_file(hooks.join(hook));
                std::os::unix::fs::symlink(&command, hooks.join(hook)).unwrap();
            }
            let mut settings = String::new();
            for key in COMMAND_KEYS {
                let (start, name) = key.rsplit_once('.').unwrap();
                let section = match start.split_once('.') {
                    Some((section, sub)) => format!("{section} \"{sub}\""),
                    None => start.to_owned(),
                };
                settings.push_str(&format!("[{section}]\n\t{name} = {}\n", command.display()));
            }
            let git_dir = root.join(".git");
            let own = std::fs::read_to_string(git_dir.join("config")).unwrap();
            std::fs::write(git_dir.join("config"), own + &settings).unwrap();
            std::fs::write(git_dir.join("config.worktree"), settings).unwrap();
            Some(CommandRepo { dir, lost })
        }

        pub(crate) fn root(&self) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join("project")
        }

        /// Whether the command ran since the last call.
        pub(crate) fn command_ran(&self) -> bool {
            std::fs::remove_file(self.dir.path().join("marker")).is_ok()
        }

        /// The control: a plain `git status` runs the command.
        pub(crate) fn assert_plain_git_runs_the_command(&self) {
            self.command_ran();
            git_ok(&self.root(), &["status"]);
            assert!(self.command_ran(), "plain git did not run the command");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_read_of_an_object_that_is_not_there_starts_no_program() {
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        repo.assert_plain_git_runs_the_command();
        let root = repo.root();
        assert_eq!(git_read_raw(&root, &["cat-file", "-p", &repo.lost]), None);
        assert!(!repo.command_ran());
        assert!(git_read_raw(&root, &["cat-file", "-p", "HEAD"]).is_some());
        assert!(!repo.command_ran());
        git_ok(&root, &["cat-file", "-p", &repo.lost]);
        assert!(repo.command_ran(), "plain git asks the remote");
    }

    #[cfg(unix)]
    #[test]
    fn questions_to_the_real_repository_start_no_program() {
        use RepositoryQuestion::*;
        let Some(repo) = CommandRepo::new() else {
            return;
        };
        repo.assert_plain_git_runs_the_command();
        // A new question does not compile without a place in this chain.
        let next = |question| match question {
            WorktreesNul => Some(Worktrees),
            Worktrees => Some(GitDirs),
            GitDirs => Some(GitDir),
            GitDir => Some(Value("remote.origin.url")),
            Value(_) => Some(Values("remote.origin.uploadpack")),
            Values(_) => Some(Remotes),
            Remotes => Some(RemoteUrl("origin")),
            RemoteUrl(_) => Some(Settings),
            Settings => Some(WorktreeSettings),
            WorktreeSettings => None,
        };
        for question in std::iter::successors(Some(WorktreesNul), |question| next(*question)) {
            let answer = ask_repository(&repo.root(), question);
            assert!(!repo.command_ran(), "{question:?} ran the command");
            match answer {
                Ok(answer) => assert!(!answer.is_empty(), "{question:?}"),
                Err(error) => panic!("{question:?}: {error:#}"),
            }
        }
        repo.assert_plain_git_runs_the_command();
    }

    #[test]
    fn a_change_inside_a_submodule_is_not_counted() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        // A repository in the index of another one is a submodule to git, with or
        // without a `.gitmodules`.
        std::fs::create_dir(root.join("sub")).unwrap();
        assert!(try_init_repo_with_commit(&root.join("sub")));
        assert!(git_ok(root, &["add", "sub"]));
        assert!(git_ok(root, &["commit", "-m", "submodule", "--quiet"]));
        std::fs::write(root.join("sub/file.txt"), "changed").unwrap();

        assert_eq!(is_dirty(root), Some(false));
        let stat = working_tree_stat(root).expect("git can say");
        assert_eq!(stat.stat_lines, Vec::<String>::new());
    }

    #[test]
    fn commits_ahead_refuses_a_base_that_is_not_a_full_hex_sha() {
        let Some(fx) = WorktreeFixture::new() else {
            return;
        };
        let ahead = |base: &str| commits_ahead(&fx.root, &fx.worktree, base);

        // One assertion per refused value: each is something git itself would
        // happily accept, which is exactly why it must not reach argv.
        assert_eq!(ahead("HEAD~1"), None, "a ref expression");
        assert_eq!(ahead("--output=x"), None, "an option");
        assert_eq!(ahead(&fx.base[..39]), None, "39 hex chars");
        assert_eq!(ahead(&fx.base.to_uppercase()), None, "uppercase hex");
        assert_eq!(ahead(""), None, "empty");

        assert_eq!(
            ahead(&fx.base),
            Some(1),
            "the first commit's full sha is one behind HEAD"
        );
    }

    #[test]
    fn dirty_count_counts_modified_and_untracked_files() {
        let Some(fx) = WorktreeFixture::new() else {
            return;
        };
        std::fs::remove_file(fx.worktree.join("new.txt")).unwrap();
        assert_eq!(
            dirty_count(&fx.root, &fx.worktree),
            Some(0),
            "a fresh commit is clean"
        );

        std::fs::write(fx.worktree.join("file.txt"), "changed").unwrap();
        std::fs::write(fx.worktree.join("new.txt"), "untracked").unwrap();
        assert_eq!(
            dirty_count(&fx.root, &fx.worktree),
            Some(2),
            "one modified tracked file plus one untracked file"
        );

        let not_git = tempfile::TempDir::new().unwrap();
        assert_eq!(
            dirty_count(not_git.path(), not_git.path()),
            None,
            "not a repository"
        );
    }

    #[test]
    fn log_subjects_refuses_a_range_that_is_not_head_or_a_hex_base() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        // Each is a range git itself would accept, which is exactly why it must
        // not reach argv: a ref name, an option, a relative ref, a short sha.
        for range in [
            "main",
            "--all",
            "HEAD~3..HEAD",
            "abc..HEAD",
            "--output=x..HEAD",
        ] {
            assert_eq!(
                log_subjects(repo.path(), range, 50),
                None,
                "{range} must be refused"
            );
            assert_eq!(
                worktree_log_subjects(repo.path(), repo.path(), range, 50),
                None,
                "{range} must be refused in a worktree"
            );
        }
    }

    #[test]
    fn log_subjects_reads_newest_first() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let first = head_sha(repo.path()).expect("a repo with one commit has a HEAD");
        for (file, subject) in [
            ("a.txt", "feat(13-17): add a"),
            ("b.txt", "docs(13-17): summary"),
        ] {
            std::fs::write(repo.path().join(file), subject).unwrap();
            assert!(git_ok(repo.path(), &["add", file]));
            assert!(git_ok(repo.path(), &["commit", "-m", subject, "--quiet"]));
        }

        assert_eq!(
            log_subjects(repo.path(), &format!("{first}..HEAD"), 50),
            Some(vec![
                "docs(13-17): summary".to_string(),
                "feat(13-17): add a".to_string()
            ]),
            "the two commits beyond the base, newest first"
        );
        assert_eq!(
            log_subjects(repo.path(), "HEAD", 1),
            Some(vec!["docs(13-17): summary".to_string()]),
            "-n bounds the count"
        );
        assert_eq!(
            log_subjects(repo.path(), "HEAD", 50).map(|all| all.len()),
            Some(3),
            "HEAD reaches the initial commit too"
        );
    }

    // ========================================================================
    // The diff stat and the failures of the Git tab
    // ========================================================================

    #[tokio::test]
    async fn the_diff_stat_of_a_merge_is_against_its_first_parent() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let main = current_branch(root).expect("a fresh repo with a commit is on a branch");
        let commit = |name: &str, body: &str| {
            std::fs::write(root.join(name), body).unwrap();
            assert!(git_ok(root, &["add", name]));
            assert!(git_ok(root, &["commit", "-m", name, "--quiet"]));
        };
        assert!(git_ok(root, &["checkout", "--quiet", "-b", "side"]));
        commit("side.txt", "one line\n");
        assert!(git_ok(root, &["checkout", "--quiet", &main]));
        commit("main.txt", "a line\nand another\n");
        assert!(git_ok(
            root,
            &["merge", "--quiet", "--no-ff", "-m", "merge", "side"]
        ));

        let head = head_sha(root).expect("HEAD is the merge");
        let stat = load_diff_stat(root, &head).await.expect("git show");
        assert_eq!(
            (stat.files_changed, stat.insertions, stat.deletions),
            (1, 1, 0),
            "{stat:?}"
        );
        assert_eq!(stat.file_stats.len(), 1, "{stat:?}");
        assert!(format!("{stat:?}").contains("side.txt"), "{stat:?}");
    }

    #[tokio::test]
    async fn the_diff_stat_of_the_root_commit_lists_its_files() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let head = head_sha(repo.path()).expect("a repo with one commit has a HEAD");
        let stat = load_diff_stat(repo.path(), &head).await.expect("git show");
        assert_eq!(
            (stat.files_changed, stat.insertions, stat.deletions),
            (1, 1, 0),
            "{stat:?}"
        );
        assert_eq!(stat.file_stats.len(), 1, "{stat:?}");
        assert!(format!("{stat:?}").contains("file.txt"), "{stat:?}");
    }

    #[tokio::test]
    async fn a_log_failure_carries_gits_reason() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let branch = current_branch(root).expect("a fresh repo with a commit is on a branch");
        std::fs::write(root.join(".git/refs/heads").join(branch), "no hash\n").unwrap();
        let error = load_git_log(root, false, 10).await.unwrap_err().to_string();
        assert!(error.contains("broken"), "{error}");

        let redirected = repo_with_commit().expect("git worked a moment ago");
        std::fs::write(redirected.path().join(".git/commondir"), ".\n").unwrap();
        let error = load_git_log(redirected.path(), false, 10)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("commondir"), "{error}");
    }

    #[tokio::test]
    async fn a_commit_that_cannot_be_shown_is_an_error_with_gits_reason() {
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let root = repo.path();
        let unknown = "0123456789012345678901234567890123456789";
        let error = load_commit_detail(root, unknown).await.unwrap_err();
        assert!(error.to_string().contains(unknown), "{error}");

        // The commit is there and its message can be read, but not the file it adds.
        let blob = git_read_raw(root, &["rev-parse", "HEAD:file.txt"]).expect("the blob");
        let (dir, file) = blob.trim().split_at(2);
        std::fs::remove_file(root.join(".git/objects").join(dir).join(file)).unwrap();
        let head = head_sha(root).expect("a repo with one commit has a HEAD");
        let error = load_commit_detail(root, &head).await.unwrap_err();
        assert!(error.to_string().contains(blob.trim()), "{error}");
    }

    #[tokio::test]
    async fn no_commits_and_no_repository_are_an_empty_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = load_git_log(dir.path(), false, 10).await;
        assert!(log.expect("no repository").is_empty());

        if git_ok(dir.path(), &["init"]) {
            let log = load_git_log(dir.path(), false, 10).await;
            assert!(log.expect("an unborn branch").is_empty());
        }
    }

    fn c(id: &str, parents: &[&str]) -> (String, Vec<String>) {
        (
            id.to_string(),
            parents.iter().map(|p| p.to_string()).collect(),
        )
    }

    #[test]
    fn lanes_linear_history_draws_nothing() {
        let g = assign_lanes(&[c("a", &["b"]), c("b", &["c"]), c("c", &[])]);
        assert!(g.iter().all(String::is_empty));
    }

    #[test]
    fn lanes_merge_opens_and_closes_a_side_track() {
        let g = assign_lanes(&[
            c("m", &["b", "s"]),
            c("s", &["base"]),
            c("b", &["base"]),
            c("base", &[]),
        ]);
        assert_eq!(
            g,
            vec![
                "\u{25E6}\u{2500}\u{256E}",
                "\u{2502} \u{25CD}",
                "\u{25CD} \u{2502}",
                "\u{25CD}\u{2500}\u{256F}"
            ]
        );
    }

    #[tokio::test]
    async fn load_git_log_draws_a_real_merge() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let run = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(p)
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["commit", "-q", "--allow-empty", "-m", "base"]);
        run(&["checkout", "-q", "-b", "side"]);
        run(&["commit", "-q", "--allow-empty", "-m", "side work"]);
        run(&["checkout", "-q", "main"]);
        run(&["commit", "-q", "--allow-empty", "-m", "main work"]);
        run(&["merge", "-q", "--no-ff", "side", "-m", "merge side"]);
        let entries = load_git_log(p, false, 50).await.unwrap();
        assert_eq!(entries.len(), 4);
        assert!(entries[0].graph.starts_with(GRAPH_MERGE));
        assert!(
            entries[0].graph.contains(GRAPH_OPEN_RIGHT),
            "merge row opens a lane: {:?}",
            entries[0].graph
        );
        let w = entries[0].graph.chars().count();
        assert!(entries.iter().all(|e| e.graph.chars().count() == w));
    }
}
