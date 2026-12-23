//! `q` ends the real binary, whatever is going on in the background, and nothing the user
//! asked to be saved is lost (quick 261222-pum).
//!
//! A named pipe that nobody writes to blocks its reader forever. Each test first sees that
//! the reader is there, so the app really has work that will not end.
#![cfg(target_os = "linux")]

mod common;

use common::pty::{App, Fifo, Setup};
use std::time::Duration;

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

#[test]
fn a_project_that_is_still_loading_does_not_hold_the_app() {
    let mut setup = Setup::new();
    let state = setup.project("a").join("STATE.md");
    std::fs::remove_file(&state).unwrap();
    let file = Fifo::new(&state);
    let mut app = setup.start(&[]);
    let _blocked = app.type_until(&[], "reading STATE.md", || file.reader_is_blocked());
    quits_cleanly(&mut app);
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
