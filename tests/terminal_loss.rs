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
