use anyhow::{anyhow, bail, Context};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::bounded_output::wait_until;
use crate::config::Config;
use crate::registry::{Alias, AliasRefusal};
use crate::text::terminal_capped;

/// `git init` writes a few small files; only a dead mount or a hanging git template
/// hook takes this long.
const GIT_LIMIT: Duration = Duration::from_secs(30);

/// A hook may clone a template or ask a server, but `q` waits for it.
const HOOK_LIMIT: Duration = Duration::from_secs(120);

/// How long a killed command is given to be gone. One that is stuck in the kernel
/// does not die, and waiting for it without a limit would hang the app after all.
const KILL_WAIT: Duration = Duration::from_secs(5);

/// How long `ps` may take to list the processes to kill.
#[cfg(unix)]
const PS_LIMIT: Duration = Duration::from_secs(5);

/// How often a waiting step looks whether the app is being ended.
const LOOK_FOR_END: Duration = Duration::from_millis(100);

/// The creations of this process.
static CREATIONS: Creations = Creations::new();

/// What the end of the app has to know about the creations that are under way.
struct Creations {
    ending: AtomicBool,
    running: AtomicUsize,
}

/// Counts one creation for as long as it lives.
struct Running<'a>(&'a Creations);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Creations {
    const fn new() -> Self {
        Self {
            ending: AtomicBool::new(false),
            running: AtomicUsize::new(0),
        }
    }

    fn enter(&self) -> Running<'_> {
        self.running.fetch_add(1, Ordering::SeqCst);
        Running(self)
    }

    fn is_ending(&self) -> bool {
        self.ending.load(Ordering::SeqCst)
    }

    /// The thread of each creation kills its own step, because only there the pid is
    /// sure to be still that of the step.
    fn stop(&self) {
        self.ending.store(true, Ordering::SeqCst);
        // `ps`, the wait for the killed command, and some time to notice.
        let deadline = Instant::now() + Duration::from_secs(12);
        while self.running.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Stop every creation that is under way, with everything its step started, and let no
/// further step begin. For a process that is about to end without waiting for them: a
/// step has a process group of its own, so a Ctrl-C in the terminal does not reach it,
/// and its time limit ends with the app.
///
/// Blocking, for a few seconds at most.
pub fn stop_all() {
    CREATIONS.stop();
}

/// Expand tilde in a path string to the user's home directory.
pub fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"))
    } else if let Some(rest) = path.strip_prefix("~/") {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("~"))
            .join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Resolve a user-provided path string: expand tilde, then resolve relative paths
/// against the current directory. Does NOT canonicalize (directory may not exist yet).
pub fn resolve_path(input: &str) -> PathBuf {
    let expanded = expand_tilde(input.trim());
    if expanded.is_relative() {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(expanded)
    } else {
        expanded
    }
}

/// The alias a project named `name` is registered under, or why it cannot have one.
pub fn alias_for(name: &str) -> Result<Alias, AliasRefusal> {
    Alias::new(&name.to_lowercase().replace(' ', "-"))
}

/// Create a new GSD project: run the pre-create hook, create the directory, run
/// `git init`, run the post-create hook. The first step that fails ends it. A folder
/// that is registered in `config` is refused before the first step.
///
/// Blocking, but for a limited time: `git init` has [`GIT_LIMIT`] and each hook
/// [`HOOK_LIMIT`]. A step that runs longer is killed with everything it started.
pub fn create_project(
    name: &str,
    alias: &Alias,
    path: &Path,
    config: &Config,
) -> anyhow::Result<()> {
    create_project_within(name, alias, path, config, HOOK_LIMIT, &CREATIONS)
}

fn create_project_within(
    name: &str,
    alias: &Alias,
    path: &Path,
    config: &Config,
    hook_limit: Duration,
    creations: &Creations,
) -> anyhow::Result<()> {
    let _running = creations.enter();
    let hooks = &config.preferences.hooks;
    let alias = alias.as_str();
    crate::registry::refuse_registered_folder(config, path)?;

    if let Some(ref hook_cmd) = hooks.pre_create {
        execute_hook(hook_cmd, name, path, alias, hook_limit, creations)
            .context("Pre-create hook failed")?;
    }

    std::fs::create_dir_all(path)
        .with_context(|| format!("Failed to create directory: {}", path.display()))?;

    let stderr = tempfile::tempfile().ok();
    run_within(
        Command::new("git").arg("init").current_dir(path),
        stderr.as_ref(),
        GIT_LIMIT,
        creations,
    )
    .context("git init failed")?;

    if let Some(ref hook_cmd) = hooks.post_create {
        execute_hook(hook_cmd, name, path, alias, hook_limit, creations)
            .context("Post-create hook failed")?;
    }

    Ok(())
}

/// Run a hook through `sh` with the `GSD_PROJECT_*` variables set. The error names the
/// hook last, because the status line cuts a long text at its end.
fn execute_hook(
    hook_cmd: &str,
    name: &str,
    path: &Path,
    alias: &str,
    limit: Duration,
    creations: &Creations,
) -> anyhow::Result<()> {
    run_within(
        Command::new("sh")
            .arg("-c")
            .arg(hook_cmd)
            .env("GSD_PROJECT_NAME", name)
            .env("GSD_PROJECT_PATH", path.as_os_str())
            .env("GSD_PROJECT_ALIAS", alias),
        // What a hook writes may hold a secret, so it stays out of the message.
        None,
        limit,
        creations,
    )
    .map_err(|err| anyhow!("{err:#}: {hook_cmd}"))
}

/// Run `command` for at most `limit`, without input and with its output dropped. Any
/// end but a success is an error. With a file for `stderr`, the error ends with the last
/// line in it, escaped.
///
/// There is no pipe on purpose: a background process that a finished command leaves
/// behind would hold it open. Such a process is left alone.
fn run_within(
    command: &mut Command,
    stderr: Option<&File>,
    limit: Duration,
    creations: &Creations,
) -> anyhow::Result<()> {
    let into = stderr.and_then(|file| file.try_clone().ok());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(into.map_or_else(Stdio::null, Stdio::from));
    run_to_the_end(command, limit, creations).map_err(|err| match stderr.and_then(last_line) {
        Some(line) => anyhow!("{err:#}: {line}"),
        None => err,
    })
}

/// The last line with text in the last 4 KiB of `file`, escaped and cut for the terminal.
fn last_line(mut file: &File) -> Option<String> {
    const TAIL: u64 = 4096;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL).read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let line = tail.lines().rev().find(|line| !line.trim().is_empty())?;
    Some(terminal_capped(line.trim()))
}

/// [`run_within`] for a command whose streams are set.
fn run_to_the_end(
    command: &mut Command,
    limit: Duration,
    creations: &Creations,
) -> anyhow::Result<()> {
    if creations.is_ending() {
        bail!("not started, because the app is ending");
    }
    let deadline = Instant::now() + limit;
    let (mut child, tree) = Tree::start(command).context("could not be started")?;

    let reason = loop {
        let next_look = Instant::now() + LOOK_FOR_END;
        match wait_until(&mut child, deadline.min(next_look)) {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => bail!("{status}"),
            Ok(None) if creations.is_ending() => break "the app is ending".to_string(),
            Ok(None) if Instant::now() < deadline => {}
            Ok(None) => break format!("still running after {} s", limit.as_secs()),
            Err(err) => break format!("waiting for it failed ({err})"),
        }
    };
    // Without the command: a hook may hold a secret.
    tracing::warn!("a step of a project creation is being stopped: {reason}");
    tree.kill(&child);
    let _ = child.kill();
    match wait_until(&mut child, Instant::now() + KILL_WAIT) {
        Ok(Some(_)) => bail!("{reason}, so it was stopped"),
        _ => bail!("{reason} and could not be stopped"),
    }
}

/// A command and everything it starts.
///
/// The command leads a process group of its own, but the group is not all of it: a
/// shell with job control, `timeout` and `setsid` put their children into other groups.
/// Those are found through the parent links.
///
/// What this cannot find is a process in a group of its own whose parent has already
/// ended, a real daemon. It keeps running, and nothing here waits for it.
#[cfg(unix)]
struct Tree;

#[cfg(unix)]
impl Tree {
    fn start(command: &mut Command) -> std::io::Result<(Child, Self)> {
        use std::os::unix::process::CommandExt;
        Ok((command.process_group(0).spawn()?, Self))
    }

    /// `child` must not have been waited for successfully, so its pid is still its own.
    fn kill(&self, child: &Child) {
        // Before the first signal: a child of a dead process has lost its parent link.
        // One `-o` per column, because POSIX takes all that follows a `=` as the title.
        let table = crate::bounded_output::stdout_within(
            Command::new("ps").args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "pgid="]),
            PS_LIMIT,
        );
        let table = table.map_or_else(String::new, |ps| {
            String::from_utf8_lossy(&ps.stdout).into_owned()
        });
        let mut groups = groups_below(&table, child.id());
        groups.insert(child.id());
        groups.remove(&rustix::process::getpgrp().as_raw_pid().unsigned_abs());
        for group in groups {
            // It may have ended by itself in the meantime.
            let _ = crate::driver::kill::signal_group(group, rustix::process::Signal::KILL);
        }
    }
}

/// The process groups of `root` and all its descendants, from lines of `pid ppid pgid`.
#[cfg(unix)]
fn groups_below(table: &str, root: u32) -> std::collections::BTreeSet<u32> {
    let rows: Vec<[u32; 3]> = table
        .lines()
        .filter_map(|line| {
            let numbers: Result<Vec<u32>, _> = line.split_whitespace().map(str::parse).collect();
            numbers.ok()?.try_into().ok()
        })
        .collect();
    let mut tree = std::collections::BTreeSet::from([root]);
    loop {
        let known = tree.len();
        for [pid, parent, _] in &rows {
            if tree.contains(parent) {
                tree.insert(*pid);
            }
        }
        if tree.len() == known {
            break;
        }
    }
    rows.iter()
        .filter(|[pid, ..]| tree.contains(pid))
        .map(|[.., group]| *group)
        .collect()
}

/// A command and everything it starts, held together by a Job Object.
///
/// The job has no limit that ends it when its handle is closed: the background process
/// of a finished hook lives on. What the command starts in the moment between its own
/// start and its assignment is not in the job.
#[cfg(windows)]
struct Tree {
    job: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
impl Tree {
    fn start(command: &mut Command) -> std::io::Result<(Child, Self)> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};

        // SAFETY: both arguments may be null: default security, no name.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `job` was just created, is not null, and nothing else owns it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };

        let child = command.spawn()?;
        // SAFETY: `job` and `child` own their handles, and both are alive here.
        let assigned =
            unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) };
        if assigned == 0 {
            // Also when the command has already ended. `run_within` kills the command
            // itself in any case.
            let err = std::io::Error::last_os_error();
            tracing::warn!("a step of a project creation runs outside its job: {err}");
        }
        Ok((child, Self { job }))
    }

    fn kill(&self, _child: &Child) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;

        // SAFETY: `self.job` owns the handle, so it is open.
        let ended = unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
        if ended == 0 {
            let err = std::io::Error::last_os_error();
            tracing::warn!("the job of a project creation could not be ended: {err}");
        }
    }
}

/// What Tab makes of a partial path.
#[derive(Debug, PartialEq, Eq)]
pub struct Completion {
    /// The path as far as it is certain: with a `/` at the end for one match, else the
    /// longest beginning that all matches share.
    pub text: String,
    /// How many folders match.
    pub matches: usize,
}

/// Complete a partial path to the folders it can mean, with the tilde expanded. The
/// folders inside a folder are offered only after its slash. `None` when nothing matches
/// or the folder cannot be read.
pub fn tab_complete_path(partial: &str) -> Option<Completion> {
    let expanded = expand_tilde(partial).into_os_string().into_string().ok()?;
    let (folder, prefix) = split_at_name(&expanded);
    // No listing holds these: the home folder may have siblings that begin like it.
    if partial == "~" || prefix == ".." {
        let text = format!("{expanded}/");
        return Some(Completion { text, matches: 1 });
    }
    let listed = if folder.is_empty() { "." } else { folder };
    let names: Vec<String> = std::fs::read_dir(listed)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            // The field could not hold another name.
            let name = entry.file_name().into_string().ok()?;
            // `is_dir` follows a symlink to its folder.
            (name.starts_with(prefix) && entry.path().is_dir()).then_some(name)
        })
        .collect();
    let slash = if names.len() == 1 { "/" } else { "" };
    let shared = shared_beginning(&names)?;
    Some(Completion {
        text: format!("{folder}{shared}{slash}"),
        matches: names.len(),
    })
}

/// `path` as the folder to search, with its separator, and the beginning of a name in it.
/// The folder is empty for a name in the current one.
fn split_at_name(path: &str) -> (&str, &str) {
    // Every separator is ASCII, so the next byte begins a character.
    let name = path.rfind(std::path::is_separator).map_or(0, |at| at + 1);
    path.split_at(name)
}

/// The longest beginning that all `names` share, by characters. `None` without a name.
fn shared_beginning(names: &[String]) -> Option<&str> {
    let (first, others) = names.split_first()?;
    let shared = others.iter().fold(first.as_str(), |shared, name| {
        let same = shared.chars().zip(name.chars()).take_while(|(a, b)| a == b);
        &shared[..same.map(|(c, _)| c.len_utf8()).sum()]
    });
    Some(shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expand_tilde_home() {
        let result = expand_tilde("~");
        assert!(result != Path::new("~") || dirs::home_dir().is_none());
    }

    #[test]
    fn test_expand_tilde_subpath() {
        let result = expand_tilde("~/projects/test");
        if let Some(home) = dirs::home_dir() {
            assert_eq!(result, home.join("projects/test"));
        }
    }

    #[test]
    fn test_expand_tilde_no_tilde() {
        let result = expand_tilde("/absolute/path");
        assert_eq!(result, PathBuf::from("/absolute/path"));
    }

    #[test]
    fn test_resolve_path_absolute() {
        let result = resolve_path("/tmp/test");
        assert_eq!(result, PathBuf::from("/tmp/test"));
    }

    #[test]
    fn test_resolve_path_relative() {
        let result = resolve_path("relative/path");
        assert!(result.is_absolute());
    }

    /// The completion of `partial` in `root`, with `root` cut off again.
    fn completed(root: &Path, partial: &str) -> Option<(String, usize)> {
        let root = format!("{}/", root.display());
        let found = tab_complete_path(&format!("{root}{partial}"))?;
        let text = found.text.strip_prefix(&root).expect("below the root");
        Some((text.to_string(), found.matches))
    }

    #[test]
    fn tab_completes_folders_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for folder in ["proj/inner", "projects", "caf\u{e9}s", "caf\u{e8}s", "solo"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join("solo.txt"), "").unwrap();
        std::fs::write(root.join("file"), "").unwrap();
        let some = |text: &str, matches| Some((text.to_string(), matches));

        assert_eq!(completed(root, "fil"), None);
        assert_eq!(completed(root, "nothing/"), None);
        assert_eq!(completed(root, "solo/"), None, "an empty folder");
        assert_eq!(completed(root, "so"), some("solo/", 1));
        assert_eq!(completed(root, "solo"), some("solo/", 1));
        assert_eq!(completed(root, "p"), some("proj", 2));
        assert_eq!(completed(root, "proj"), some("proj", 2));
        assert_eq!(completed(root, "proj/"), some("proj/inner/", 1));
        // They differ inside a character of two bytes.
        assert_eq!(completed(root, "c"), some("caf", 2));
        assert_eq!(completed(root, "proj/.."), some("proj/../", 1));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("proj"), root.join("link")).unwrap();
            std::os::unix::fs::symlink(root.join("file"), root.join("no link")).unwrap();
            assert_eq!(completed(root, "li"), some("link/", 1));
            assert_eq!(completed(root, "no"), None);
        }
    }

    #[test]
    fn the_count_of_matches_has_no_limit() {
        let tmp = tempfile::tempdir().unwrap();
        for number in 0..25 {
            std::fs::create_dir(tmp.path().join(format!("app-{number}"))).unwrap();
        }
        assert_eq!(completed(tmp.path(), "a"), Some(("app-".to_string(), 25)));
        assert_eq!(completed(tmp.path(), ""), Some(("app-".to_string(), 25)));
    }

    #[test]
    fn the_home_folder_completes_to_itself() {
        let Some(home) = dirs::home_dir() else { return };
        let text = format!("{}/", home.display());
        assert_eq!(
            tab_complete_path("~"),
            Some(Completion { text, matches: 1 })
        );
    }

    /// A name without a slash is one in the current folder, which for a test is the
    /// folder of this crate.
    #[test]
    fn a_name_without_a_slash_is_searched_in_the_current_folder() {
        for (path, split) in [
            ("foo", ("", "foo")),
            ("a/b", ("a/", "b")),
            ("/x", ("/", "x")),
            ("a/b/", ("a/b/", "")),
            ("", ("", "")),
        ] {
            assert_eq!(split_at_name(path), split, "{path:?}");
        }
        let text = "tests/".to_string();
        assert_eq!(
            tab_complete_path("test"),
            Some(Completion { text, matches: 1 })
        );
    }

    #[test]
    fn the_alias_follows_from_the_name() {
        assert_eq!(alias_for("My App").unwrap().as_str(), "my-app");
        assert_eq!(
            alias_for("Bob's App").unwrap_err(),
            Alias::new("bob's-app").unwrap_err()
        );
    }

    #[cfg(unix)]
    mod limits {
        use super::*;
        use crate::config::HooksConfig;
        use std::io::ErrorKind;

        /// A FIFO that the hook opens as fd 3 and everything it starts inherits. End of
        /// file means that all of those processes are gone.
        struct Fifo {
            _dir: tempfile::TempDir,
            path: PathBuf,
            reader: std::fs::File,
        }

        impl Fifo {
            fn new() -> Self {
                use rustix::fs::{open, Mode, OFlags};
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("fifo");
                let made = Command::new("mkfifo").arg(&path).status().unwrap();
                assert!(made.success());
                // Opened before the hook, or its own open would block.
                let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
                let reader = open(&path, flags, Mode::empty()).unwrap().into();
                Self {
                    _dir: dir,
                    path,
                    reader,
                }
            }

            fn hook(&self, rest: &str) -> String {
                format!("exec 3>'{}'; {rest}", self.path.display())
            }

            /// What is in the FIFO now, and whether it is at its end.
            fn read_now(&mut self) -> (String, bool) {
                let mut text = Vec::new();
                match self.reader.read_to_end(&mut text) {
                    Ok(_) => (String::from_utf8(text).unwrap(), true),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        (String::from_utf8(text).unwrap(), false)
                    }
                    Err(e) => panic!("{e}"),
                }
            }

            /// Everything written, once every writer is gone.
            fn read_to_the_end(&mut self) -> String {
                let deadline = Instant::now() + Duration::from_secs(30);
                let mut text = String::new();
                loop {
                    let (more, end) = self.read_now();
                    text.push_str(&more);
                    if end {
                        return text;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "a process of the hook is still running"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }

        /// A config without projects that has these hooks.
        fn hooks(pre: Option<String>, post: Option<String>) -> Config {
            let mut config = Config::new();
            config.preferences.hooks = HooksConfig {
                pre_create: pre,
                post_create: post,
                ..HooksConfig::default()
            };
            config
        }

        /// Create `demo` at `path`, without a limit that matters.
        fn create_demo(path: &Path, config: &Config) -> anyhow::Result<()> {
            let limit = Duration::from_secs(60);
            create_project_within("demo", &demo(), path, config, limit, &Creations::new())
        }

        fn demo() -> Alias {
            alias_for("demo").unwrap()
        }

        #[test]
        fn a_registered_folder_is_refused_before_the_first_hook() {
            let place = tempfile::tempdir().unwrap();
            let project = place.path().join("known");
            std::fs::create_dir(&project).unwrap();
            let link = place.path().join("link");
            std::os::unix::fs::symlink(&project, &link).unwrap();
            let ran = place.path().join("ran");
            let mut config = hooks(Some(format!("touch '{}'", ran.display())), None);
            let known = Alias::new("known").unwrap();
            crate::registry::add_project_unchecked(&mut config, &known, &project).unwrap();
            for path in [&project, &link] {
                let err = create_demo(path, &config).expect_err("a second alias");
                assert_eq!(
                    format!("{err:#}"),
                    "this project is already registered as 'known'"
                );
                assert!(!ran.exists());
                assert!(!project.join(".git").exists());
            }
        }

        #[test]
        fn a_failed_git_init_says_why() {
            let place = tempfile::tempdir().unwrap();
            let project = place.path().join("a\u{202e}b");
            std::fs::create_dir(&project).unwrap();
            std::fs::write(project.join(".git"), "no git folder\n").unwrap();
            let err = format!("{:#}", create_demo(&project, &Config::new()).unwrap_err());
            assert!(
                err.starts_with("git init failed: exit status: 128: fatal: "),
                "{err:?}"
            );
            assert!(!err.contains('\u{202e}'), "{err:?}");
        }

        /// Run a pre-create hook that writes `marker` and hangs, and check that it was
        /// stopped with everything it started. On a busy machine the hook may not get
        /// to its marker in time; then it gets longer.
        fn assert_stopped(rest: &str, marker: &str) {
            for limit in [1, 4, 16, 64] {
                let mut fifo = Fifo::new();
                let hook = fifo.hook(rest);
                let place = tempfile::tempdir().unwrap();
                let project = place.path().join("demo");
                let err = create_project_within(
                    "demo",
                    &demo(),
                    &project,
                    &hooks(Some(hook.clone()), None),
                    Duration::from_secs(limit),
                    &Creations::new(),
                )
                .unwrap_err();
                if !fifo.read_to_the_end().contains(marker) {
                    continue;
                }
                assert_eq!(
                    format!("{err:#}"),
                    format!(
                        "Pre-create hook failed: still running after {limit} s, \
                         so it was stopped: {hook}"
                    )
                );
                assert!(!project.exists());
                return;
            }
            panic!("the hook never wrote its marker");
        }

        #[test]
        fn a_hanging_hook_is_stopped_with_its_background_child() {
            assert_stopped(
                "(echo grandchild >&3; exec sleep 600) & sleep 600",
                "grandchild",
            );
        }

        /// macOS has no `setsid`.
        #[cfg(target_os = "linux")]
        #[test]
        fn a_hanging_hook_is_stopped_with_a_child_in_its_own_session() {
            assert_stopped(
                "setsid sh -c 'echo own session >&3; exec sleep 600'; :",
                "own session",
            );
        }

        #[test]
        fn a_background_process_of_a_finished_hook_lives_on() {
            let mut fifo = Fifo::new();
            let hook = fifo.hook("sleep 120 & echo $! >&3");
            let place = tempfile::tempdir().unwrap();
            let created = create_demo(&place.path().join("demo"), &hooks(None, Some(hook)));
            let (pid, ended) = fifo.read_now();
            let raw: Option<i32> = pid.trim().parse().ok();
            if let Some(pid) = raw.and_then(rustix::process::Pid::from_raw) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
            created.unwrap();
            assert!(raw.is_some(), "no pid: {pid:?}");
            assert!(!ended, "the background process was gone");
            fifo.read_to_the_end();
        }

        /// The app is told to end while a hook hangs: the hook goes, and no step follows.
        #[test]
        fn stopping_the_creations_kills_a_running_hook_and_starts_no_other() {
            let creations = Creations::new();
            let mut fifo = Fifo::new();
            let hook = fifo.hook("(echo grandchild >&3; exec sleep 600) & sleep 600");
            let place = tempfile::tempdir().unwrap();
            let project = place.path().join("demo");
            let create = |hook: &str| {
                let hooks = hooks(Some(hook.to_string()), None);
                let limit = Duration::from_secs(120);
                create_project_within("demo", &demo(), &project, &hooks, limit, &creations)
            };
            let stopped = std::thread::scope(|scope| {
                let creation = scope.spawn(|| create(&hook));
                let deadline = Instant::now() + Duration::from_secs(60);
                while fifo.read_now().0.is_empty() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                creations.stop();
                assert_eq!(creations.running.load(Ordering::SeqCst), 0);
                creation.join().unwrap().unwrap_err()
            });
            fifo.read_to_the_end();
            assert_eq!(
                format!("{stopped:#}"),
                format!("Pre-create hook failed: the app is ending, so it was stopped: {hook}")
            );
            assert_eq!(
                format!("{:#}", create("true").unwrap_err()),
                "Pre-create hook failed: not started, because the app is ending: true"
            );
            assert!(!project.exists());
        }

        #[test]
        fn a_failing_hook_reports_its_exit_status_and_not_its_output() {
            let place = tempfile::tempdir().unwrap();
            let words = place.path().join("words");
            std::fs::write(&words, "to stderr").unwrap();
            let hook = format!("cat '{}' >&2; exit 3", words.display());
            let config = hooks(Some(hook.clone()), None);
            let err = create_demo(&place.path().join("demo"), &config).unwrap_err();
            assert_eq!(
                format!("{err:#}"),
                format!("Pre-create hook failed: exit status: 3: {hook}")
            );
        }

        #[test]
        fn groups_below_follows_the_parent_links() {
            let table = "\
                40 30 40\n\
                  PID PPID PGID\n\
                1 0 1\n\
                30 20 20\n\
                20 10 20\n\
                50 1 50\n\
                10 1 7\n\
                60 20\n\
                61 20 x\n\
                62 20 62 9\n\
                0 0 0\n";
            assert_eq!(groups_below(table, 20), [20, 40].into());
            assert_eq!(groups_below(table, 10), [7, 20, 40].into());
            assert!(groups_below(table, 99).is_empty());
            assert!(groups_below("", 20).is_empty());
        }
    }
}
