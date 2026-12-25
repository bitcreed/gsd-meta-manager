//! `q` ends the real binary, whatever is going on in the background, and nothing the user
//! asked to be saved is lost (quick 261222-pum).
//!
//! A named pipe that nobody writes to blocks its reader forever. Each test first sees that
//! the reader is there, so the app really has work that will not end.
#![cfg(target_os = "linux")]

mod common;

use common::pty::{App, Fifo, Setup};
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
    let pipe = setup.home.path().join("pipe");
    let file = Fifo::new(&pipe);
    setup.program("pgrep", &format!("exec cat '{}'", pipe.display()));
    let mut app = setup.start(&[]);
    let _blocked = app.type_until(&[], "running pgrep", || file.reader_is_blocked());
    quits_cleanly(&mut app);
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
