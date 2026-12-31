//! `q` ends the real binary, whatever is going on in the background, and nothing the user
//! asked to be saved is lost (quick 261222-pum).
//!
//! A named pipe that nobody writes to blocks its reader forever. Each test first sees that
//! the reader is there, so the app really has work that will not end.
#![cfg(target_os = "linux")]

mod common;

use common::pty::{App, Fifo, Setup};
use rustix::process::{kill_process, Pid, Signal};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Far less than the blocked work takes, which is forever, and enough for a busy machine.
const SOON: Duration = Duration::from_secs(20);

fn quits_cleanly(app: &mut App) {
    let status = app.quit(SOON);
    assert_eq!(status.code(), Some(0), "{}", app.log());
    app.wait_for(b"\x1b[?1049l");
}

#[test]
fn a_file_view_that_is_still_reading_does_not_hold_the_app() {
    let mut setup = Setup::new();
    let planning = setup.project("a");
    let file = Fifo::new(&planning.join("phases/01-core/NOTES.md"));
    let mut app = setup.start(&["a"]);
    // Docs opens on the directory of the active phase; the file is all there is in it.
    let _blocked = app.type_until(&["8", "\r"], "reading the file", || {
        file.reader_is_blocked()
    });
    quits_cleanly(&mut app);
}

/// Project files are read without blocking, so a pipe in the place of one is no work that
/// hangs.
#[test]
fn a_state_file_that_is_a_pipe_does_not_hold_the_app() {
    let mut setup = Setup::new();
    let state = setup.project("a").join("STATE.md");
    std::fs::remove_file(&state).unwrap();
    let file = Fifo::new(&state);
    let mut app = setup.start(&[]);
    app.wait_until_it_runs();
    quits_cleanly(&mut app);
    assert!(
        file.reader_is_blocked().is_none(),
        "somebody still reads it"
    );
}

#[test]
fn a_session_poll_that_hangs_does_not_hold_the_app() {
    let mut setup = Setup::new();
    setup.project("a");
    let process = setup.processes().join("1");
    std::fs::create_dir(&process).unwrap();
    let file = Fifo::new(&process.join("comm"));
    let mut app = setup.start(&[]);
    let _blocked = app.type_until(&[], "listing the processes", || file.reader_is_blocked());
    quits_cleanly(&mut app);
}

/// A read of git data takes its settings from a folder in the temporary directory. The
/// thread of a scan is not waited for, so the app itself has to delete that folder.
#[test]
fn quitting_during_a_git_read_leaves_no_folder() {
    leaves_no_folder(|app| {
        app.quit(SOON);
    });
}

#[test]
fn a_terminate_signal_during_a_git_read_leaves_no_folder() {
    leaves_no_folder(|app| {
        let pid = Pid::from_raw(app.child.id() as i32).unwrap();
        kill_process(pid, Signal::TERM).unwrap();
    });
}

#[test]
fn a_closed_terminal_during_a_git_read_leaves_no_folder() {
    leaves_no_folder(|app| app.hang_up());
}

/// Start the app on a project with a worktree whose read never ends, `end` it, and look at
/// its temporary directory.
fn leaves_no_folder(end: impl FnOnce(&mut App)) {
    let mut setup = Setup::new();
    let planning = setup.project("a");
    let project = planning.parent().unwrap();
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .arg("-C")
            .arg(project)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}: {done:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "first"]);
    git(&[
        "worktree",
        "add",
        "-q",
        ".claude/worktrees/agent-0123456789abcdef",
    ]);
    // Only the scan reads a worktree, and only such a read has `GIT_WORK_TREE`.
    let reader = setup.home.path().join("reader");
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap();
    let script = format!(
        "if [ -n \"$GIT_WORK_TREE\" ]; then echo $$ > '{0}.new'; mv '{0}.new' '{0}'; \
         exec sleep 600; fi\nexec '{1}' \"$@\"",
        reader.display(),
        real.display()
    );
    setup.program("git", &script);

    let folders = |home: &Path| -> Vec<String> {
        std::fs::read_dir(home.join("tmp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("gsd-meta-manager-git-"))
            .collect()
    };
    let mut app = setup.start(&["a"]);
    let git_pid = app.type_until(&[], "reading the worktree", || {
        let pid = std::fs::read_to_string(&reader).ok()?;
        Pid::from_raw(pid.trim().parse().ok()?)
    });
    assert_ne!(folders(app.home.path()), Vec::<String>::new());
    end(&mut app);
    let status = app.exit();
    // git is still at its read: the folder did not go because the read was given up.
    let still_reading = kill_process(git_pid, Signal::KILL).is_ok();
    assert_eq!(status.code(), Some(0), "{}", app.log());
    assert!(still_reading, "the read ended before the app did");
    assert_eq!(folders(app.home.path()), Vec::<String>::new());
}

/// Without this mode a paste arrives as keys, and as commands.
#[test]
fn bracketed_paste_is_on_while_the_app_runs() {
    let mut app = Setup::new().start(&[]);
    app.wait_for(b"\x1b[?2004h");
    let status = app.quit(SOON);
    assert_eq!(status.code(), Some(0), "{}", app.log());
    app.wait_for(b"\x1b[?2004l");
}

/// The save runs the user's gsd-tools, here one that takes a second.
#[test]
fn a_setting_that_is_being_saved_is_saved_before_the_app_ends() {
    let mut setup = Setup::new();
    let config = setup.project("a").join("config.json");
    std::fs::write(&config, "{}").unwrap();
    let started = setup.home.path().join("started");
    let script = format!(
        "touch '{}'\nsleep 1\necho '{{\"mode\":\"saved\"}}' > '{}'",
        started.display(),
        config.display()
    );
    setup.program("gsd-tools", &script);
    let mut app = setup.start(&["a"]);
    // The Config tab; open the choices of its first row, take the next one.
    app.type_until(&["7", "\r", "j", "\r"], "saving a setting", || {
        started.exists().then_some(())
    });
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "{}");
    quits_cleanly(&mut app);
    let saved = std::fs::read_to_string(&config).unwrap();
    assert!(saved.contains("saved"), "{saved}");
}

/// Ctrl-C ends the wait for a hanging hook. The hook has a process group of its own, so
/// the app has to stop it.
#[test]
fn ctrl_c_after_quitting_stops_a_hanging_hook() {
    let mut setup = Setup::new();
    let started = setup.home.path().join("started");
    setup.pre_create = Some(format!("echo $$ > '{}'; sleep 600; :", started.display()));
    let new = setup.home.path().join("new");
    let mut app = setup.start(&[]);
    app.wait_until_it_runs();
    let path = format!("{}\r", new.display());
    let hook = app.type_until(&["c", "fresh\r", &path, "y"], "running the hook", || {
        std::fs::read_to_string(&started)
            .ok()?
            .trim()
            .parse::<i32>()
            .ok()
    });
    app.type_keys("q");
    app.wait_for(b"\x1b[?1049l");
    // The app is waiting for the hook now.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(app.child.try_wait().unwrap(), None, "did not wait");

    let pid = |raw| rustix::process::Pid::from_raw(raw).unwrap();
    let app_pid = pid(app.child.id() as i32);
    rustix::process::kill_process(app_pid, rustix::process::Signal::INT).unwrap();
    assert_eq!(app.exit().code(), Some(130), "{}", app.log());
    // A killed process is there until its new parent has collected it.
    let deadline = Instant::now() + SOON;
    while rustix::process::test_kill_process_group(pid(hook)).is_ok() {
        assert!(Instant::now() < deadline, "the hook is still running");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!new.exists());
}

/// git in `dir` without the host's configuration.
fn git(dir: &Path, args: &[&str]) -> String {
    let run = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(run.status.success(), "git {args:?}: {run:?}");
    String::from_utf8(run.stdout).unwrap().trim().to_owned()
}

const RUN: &str = "oneoff-20260101-100000";

/// A project with a finished one-off run that can be landed.
struct Landing {
    setup: Setup,
    project: PathBuf,
    run_dir: PathBuf,
    /// The commit the run made.
    head: String,
}

impl Landing {
    fn new() -> Landing {
        Landing::with_hook(false)
    }

    /// With `waits` the project has a `post-merge` hook that does [`wait_in`].
    fn with_hook(waits: bool) -> Landing {
        use gsd_meta_manager::oneoff::{hooks, store, AgentOutcome, Mode, TaskSpec};
        let mut setup = Setup::new();
        setup.experimental = true;
        let planning = setup.project("a");
        let project = std::fs::canonicalize(planning.parent().unwrap()).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        std::fs::write(project.join("a.txt"), "one\n").unwrap();
        git(&project, &["add", "-A"]);
        git(&project, &["commit", "-qm", "start"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        if waits {
            let hook = project.join(".git/hooks/post-merge");
            script(&hook, &wait_in(setup.home.path()));
        }

        let root = setup.home.path().join("data/gsd-meta-manager/oneoff");
        let run_dir = store::project_dir_in(&root, &project).join(RUN);
        std::fs::create_dir_all(&run_dir).unwrap();
        hooks::record(&project, &run_dir, &setup.home.path().join("data/driver")).unwrap();
        let work = run_dir.join("work");
        let (from, to) = (project.to_str().unwrap(), work.to_str().unwrap());
        git(&run_dir, &["clone", "-q", "--no-hardlinks", from, to]);
        git(&work, &["switch", "-q", "-c", &format!("gsd-oneoff/{RUN}")]);
        std::fs::write(work.join("b.txt"), "two\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-qm", "work"]);
        let head = git(&work, &["rev-parse", "HEAD"]);
        // The project has the branch of the run, so the scan at the start of the app has nothing
        // to settle: it would hold the lock of the run, and the list would say "landing".
        let tracked = format!("refs/heads/gsd-oneoff/{RUN}");
        let fetched = format!("{tracked}:{tracked}");
        git(&project, &["fetch", "-q", work.to_str().unwrap(), &fetched]);
        let mut record = store::RunRecord::new(
            RUN,
            "a",
            project.clone(),
            Mode::Fast,
            TaskSpec::Text("x".to_owned()),
            "agent",
            "m",
            1.0,
            10.0,
            "2026-01-01T10:00:00Z".parse().unwrap(),
        );
        record.status = store::RecordStatus::Finished;
        record.outcome = Some(AgentOutcome::Finished);
        record.base = Some(base.clone());
        record.head = Some(head.clone());
        record.commits = Some(1);
        record.dispatch_branch = Some("main".to_owned());
        record.dispatch_tip = Some(base);
        record.tracked_branch = Some(tracked);
        store::write_record(&run_dir, &record).unwrap();
        Landing {
            setup,
            project,
            run_dir,
            head,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.setup.home.path().join(name)
    }

    fn wait_here(&self) -> String {
        wait_in(self.setup.home.path())
    }

    /// Start the landing in the app, quit while it waits, and let it go on after the app
    /// has said that it waits.
    fn quit_meanwhile(self) -> (App, PathBuf, String) {
        let (reached, go) = (self.file("reached"), self.file("go"));
        let mut app = self.setup.start(&["a"]);
        // The Driver tab, its runs, merge the first one. In the list of runs `D` asks whether to
        // discard: `n` closes that question, and `y` is typed only after the one about merging.
        app.type_until_seen(&["D", "n", "T", "m"], b"Merge");
        app.type_until(&["y", "m"], "landing a run", || {
            reached.exists().then_some(())
        });
        app.type_until_seen(&["\x1b", "q"], b"\x1b[?1049l");
        app.wait_for(b"Waiting for the running merge to stop or finish");
        assert_eq!(app.child.try_wait().unwrap(), None, "did not wait");
        std::fs::write(go, "").unwrap();
        (app, self.project, self.head)
    }
}

/// Shell code that says in `home` that it was reached and then waits for the file `go` there.
fn wait_in(home: &Path) -> String {
    format!(
        "touch '{}'; while [ ! -e '{}' ]; do sleep 0.1; done",
        home.join("reached").display(),
        home.join("go").display()
    )
}

/// A script git runs for the user.
fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// The merge has begun when the user quits, so it lands, and the user reads that it did.
#[test]
fn quitting_during_a_landing_says_that_it_landed() {
    let landing = Landing::with_hook(true);
    let (mut app, project, head) = landing.quit_meanwhile();
    app.wait_for(b"landed 1 commit(s)");
    assert_eq!(app.exit().code(), Some(0), "{}", app.log());
    assert_eq!(git(&project, &["rev-parse", "main"]), head);
}

/// The user quits before the merge has begun, so nothing lands, and he reads that too.
#[test]
fn quitting_before_the_merge_of_a_landing_stops_it_and_says_so() {
    let landing = Landing::new();
    let project = landing.project.clone();
    // git runs the filter when it looks whether the checkout is clean.
    let filter = landing.file("filter.sh");
    let lock = landing.run_dir.join("land.lock");
    let text = format!(
        "if [ -e '{}' ]; then {}; fi\ncat",
        lock.display(),
        landing.wait_here()
    );
    script(&filter, &text);
    let info = project.join(".git/info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "a.txt filter=slow\n").unwrap();
    git(
        &project,
        &["config", "filter.slow.clean", filter.to_str().unwrap()],
    );
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    let before = git(&project, &["rev-parse", "main"]);
    let (mut app, project, _) = landing.quit_meanwhile();
    app.wait_for(b"the landing was stopped; nothing was merged");
    assert_eq!(app.exit().code(), Some(0), "{}", app.log());
    assert_eq!(git(&project, &["rev-parse", "main"]), before);
}
