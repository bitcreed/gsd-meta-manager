//! The real binary on a terminal that goes away (quick 261222-igx, DECOUPLE-7).
//!
//! The app used to abort: a failed draw printed its error to the dead terminal, the
//! print panicked, and the panic hook printed again.
#![cfg(target_os = "linux")]

mod common;

use common::pty::Setup;
use rustix::process::{kill_process, Pid, Signal};
use std::os::unix::process::ExitStatusExt;

#[test]
fn closing_the_terminal_ends_the_app_cleanly() {
    let mut app = Setup::new().start(&[]);
    app.wait_until_it_runs();
    app.hang_up();
    let status = app.exit();
    let log = app.log();
    assert_eq!(status.signal(), None, "killed by a signal: {status}\n{log}");
    assert_eq!(status.code(), Some(0), "{log}");
    assert_eq!(log.matches("the terminal went away").count(), 1, "{log}");
    assert_eq!(log.lines().count(), 1, "only that line: {log}");
}

/// A SIGHUP with a living terminal: the app ends the same way and leaves the
/// alternate screen.
#[test]
fn a_hang_up_signal_ends_the_app_and_restores_the_screen() {
    let mut app = Setup::new().start(&[]);
    app.wait_until_it_runs();
    let pid = Pid::from_raw(app.child.id() as i32).unwrap();
    kill_process(pid, Signal::HUP).unwrap();
    app.wait_for(b"\x1b[?1049l");
    assert_eq!(app.exit().code(), Some(0), "{}", app.log());
}

/// SIGTERM ends the app the way a quit does, with the terminal as it was before.
#[test]
fn a_terminate_signal_quits_and_restores_the_terminal() {
    let mut app = Setup::new().start(&[]);
    app.wait_until_it_runs();
    let pid = Pid::from_raw(app.child.id() as i32).unwrap();
    kill_process(pid, Signal::TERM).unwrap();
    // The end of turning mouse capture off, bracketed paste off, then the alternate screen
    // is left.
    app.wait_for(b"\x1b[?1000l\x1b[?2004l\x1b[?1049l");
    let status = app.exit();
    let log = app.log();
    assert_eq!(status.code(), Some(0), "{status}\n{log}");
    assert!(!log.contains("the terminal went away"), "{log}");
}

/// The first signal quits, and the app waits for a hook that hangs. The second one ends
/// that wait.
#[test]
fn a_second_terminate_signal_ends_the_wait_for_a_hook() {
    let mut setup = Setup::new();
    let started = setup.home.path().join("started");
    setup.pre_create = Some(format!("echo $$ > '{}'; sleep 600; :", started.display()));
    let path = format!("{}\r", setup.home.path().join("new").display());
    let mut app = setup.start(&[]);
    app.wait_until_it_runs();
    app.type_until(&["c", "fresh\r", &path, "y"], "running the hook", || {
        started.exists().then_some(())
    });
    let pid = Pid::from_raw(app.child.id() as i32).unwrap();
    kill_process(pid, Signal::TERM).unwrap();
    app.wait_for(b"\x1b[?1049l");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(app.child.try_wait().unwrap(), None, "did not wait");
    kill_process(pid, Signal::TERM).unwrap();
    assert_eq!(app.exit().code(), Some(143), "{}", app.log());
}
