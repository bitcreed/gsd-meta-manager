//! Terminal setup and teardown, including mouse capture (quick 260926-dyf).
//!
//! Mouse-reporting modes are global terminal state that outlives the process,
//! so every path that hands the terminal back (normal exit, the panic hook and
//! the editor handoff, [`Handoff`]) turns capture OFF first (D-05, T-dyf-02).
//!
//! # The terminal can go away at any time
//!
//! A closed window or a dropped connection makes every write fail, to stdout and to
//! stderr. `ratatui::init` and `ratatui::restore` then print or panic, and a panic
//! inside their panic hook aborts the process. So nothing here prints: setup and
//! teardown return their errors, and there is one panic hook that checks stderr before
//! it lets the report be printed.

use crossterm::cursor::Show;
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use gsd_meta_manager::background::{exit_after, PendingWrites};
use gsd_meta_manager::input::TerminalHandoff;
use ratatui::backend::CrosstermBackend;
use ratatui::{DefaultTerminal, Terminal};
use std::io::{stderr, stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use std::thread::ThreadId;
use std::time::Duration;

/// Whether mouse capture is currently ON in the terminal (the APPLIED state;
/// `App::mouse_capture` is the desired one).
static MOUSE_CAPTURED: AtomicBool = AtomicBool::new(false);

/// Whether the TUI owns the screen.
static ACTIVE: AtomicBool = AtomicBool::new(false);

static PANIC_HOOK: Once = Once::new();

/// The thread that draws. A panic anywhere else does not end the app.
static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();

/// What the process must not end in the middle of.
static WRITES: OnceLock<PendingWrites> = OnceLock::new();

/// How long the app may take to end once its terminal is gone. A write that is still
/// running then is waited for all the same.
const EXIT_LIMIT: Duration = Duration::from_secs(10);

/// Enter the alternate screen and raw mode, and install the panic hook once.
pub fn init() -> std::io::Result<DefaultTerminal> {
    let _ = UI_THREAD.set(std::thread::current().id());
    PANIC_HOOK.call_once(install_panic_hook);
    enable_raw_mode()?;
    let entered = execute!(stdout(), EnterAlternateScreen)
        .and_then(|()| Terminal::new(CrosstermBackend::new(stdout())));
    ACTIVE.store(true, Ordering::SeqCst);
    if entered.is_err() {
        let _ = restore();
    }
    entered
}

/// Whether [`init`] was not followed by a [`restore`] yet.
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// A panic on the UI thread restores the terminal and then prints the report
/// (color_eyre's hook). A panic on any other thread is only logged: the app runs on,
/// and a report or a restore would wreck its screen.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        if UI_THREAD.get() != Some(&std::thread::current().id()) {
            return;
        }
        let _ = restore();
        // The report is printed with `eprintln!`, which panics on a dead stderr, and
        // a panic in here aborts. Unwinding would print there too.
        if stderr().write_all(b"\n").is_err() {
            exit_after(Duration::ZERO, &writes(), || std::process::exit(101));
        }
        previous(info);
    }));
}

/// Leave the TUI: capture off (when on), raw mode off, back to the normal screen with
/// its cursor. Every step is tried; the first error is returned.
pub fn restore() -> std::io::Result<()> {
    ACTIVE.store(false, Ordering::SeqCst);
    let mouse = if MOUSE_CAPTURED.swap(false, Ordering::SeqCst) {
        execute!(stdout(), DisableMouseCapture)
    } else {
        Ok(())
    };
    let raw = disable_raw_mode();
    let screen = execute!(stdout(), LeaveAlternateScreen, Show);
    mouse.and(raw).and(screen)
}

/// From now on [`limit_exit`] and the panic hook wait for `writes` before they end the
/// process.
pub fn wait_before_exit(writes: PendingWrites) {
    let _ = WRITES.set(writes);
}

fn writes() -> PendingWrites {
    WRITES.get().cloned().unwrap_or_default()
}

/// End the process in [`EXIT_LIMIT`] if it has not ended by then. For a lost terminal:
/// nobody can see or close the app any more, so it must not hang on the way out.
pub fn limit_exit() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("gsdmm-exit-limit".to_string())
            .spawn(|| {
                exit_after(EXIT_LIMIT, &writes(), || {
                    tracing::warn!("still busy long after the terminal went away, exiting");
                    std::process::exit(0);
                });
            });
    });
}

/// Turn terminal mouse capture on or off; the flag is recorded only on
/// success.
pub fn set_mouse_capture(on: bool) -> std::io::Result<()> {
    if on {
        execute!(stdout(), EnableMouseCapture)?;
    } else {
        execute!(stdout(), DisableMouseCapture)?;
    }
    MOUSE_CAPTURED.store(on, Ordering::SeqCst);
    Ok(())
}

/// Whether capture is currently on in the terminal.
pub fn mouse_captured() -> bool {
    MOUSE_CAPTURED.load(Ordering::SeqCst)
}

/// The production [`TerminalHandoff`]: gives the terminal to an interactive
/// child (the editor) and takes it back.
pub struct Handoff<'a> {
    terminal: &'a mut DefaultTerminal,
    mouse_was_on: bool,
    /// Why the terminal could not be taken back.
    pub lost: Option<std::io::Error>,
}

impl<'a> Handoff<'a> {
    pub fn new(terminal: &'a mut DefaultTerminal) -> Self {
        Self {
            terminal,
            mouse_was_on: false,
            lost: None,
        }
    }
}

impl TerminalHandoff for Handoff<'_> {
    /// D-05: mouse capture goes off before the terminal is handed to the child
    /// (`restore` disables it), and comes back on reclaim only if it was on.
    fn release_terminal(&mut self) {
        self.mouse_was_on = mouse_captured();
        if let Err(e) = restore() {
            tracing::warn!("could not restore the terminal for the editor: {e}");
        }
    }

    fn reclaim_terminal(&mut self) {
        match init() {
            Ok(terminal) => *self.terminal = terminal,
            Err(e) => {
                self.lost = Some(e);
                return;
            }
        }
        if self.mouse_was_on {
            // Errors are left to the loop's sync at the top, which retries
            // and reports.
            let _ = set_mouse_capture(true);
        }
    }
}
