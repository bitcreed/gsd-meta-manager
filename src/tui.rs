//! Terminal setup and teardown, including mouse capture (quick 260926-dyf).
//!
//! Mouse-reporting modes are global terminal state that outlives the process,
//! so every path that hands the terminal back — normal exit, the panic hook and
//! the editor handoff ([`Handoff`]) — turns capture OFF first (D-05, T-dyf-02).

use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use gsd_meta_manager::input::TerminalHandoff;
use gsd_meta_manager::loader::BACKGROUND_THREAD_PREFIX;
use ratatui::DefaultTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether mouse capture is currently ON in the terminal (the APPLIED state;
/// `App::mouse_capture` is the desired one).
static MOUSE_CAPTURED: AtomicBool = AtomicBool::new(false);

/// Enter the alternate screen and raw mode, and install this module's panic
/// hook in front of ratatui's.
///
/// `ratatui::init` installs its own restore panic hook on EVERY call (the
/// editor handoff calls this again), so this one goes on top every time too: it
/// must run FIRST. Mouse capture goes off before ratatui restores the terminal,
/// and then the previous hook runs (ratatui's restore, then color_eyre's
/// report).
///
/// A panic on one of the TUI's detached background threads goes to the log
/// only: it is caught there or ends that thread alone, while the TUI keeps
/// running and needs its terminal (quick 261222-ih3, T-ih3-02).
pub fn init() -> DefaultTerminal {
    let terminal = ratatui::init();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let on_background_thread = std::thread::current()
            .name()
            .is_some_and(|name| name.starts_with(BACKGROUND_THREAD_PREFIX));
        if on_background_thread {
            tracing::error!("a background thread panicked: {info}");
            return;
        }
        if MOUSE_CAPTURED.swap(false, Ordering::SeqCst) {
            let _ = execute!(std::io::stdout(), DisableMouseCapture);
        }
        previous(info);
    }));
    terminal
}

/// Leave the TUI: capture off (when on), then ratatui's restore.
pub fn restore() {
    if MOUSE_CAPTURED.swap(false, Ordering::SeqCst) {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
    }
    ratatui::restore();
}

/// Turn terminal mouse capture on or off; the flag is recorded only on
/// success.
pub fn set_mouse_capture(on: bool) -> std::io::Result<()> {
    if on {
        execute!(std::io::stdout(), EnableMouseCapture)?;
    } else {
        execute!(std::io::stdout(), DisableMouseCapture)?;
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
}

impl<'a> Handoff<'a> {
    pub fn new(terminal: &'a mut DefaultTerminal) -> Self {
        Self {
            terminal,
            mouse_was_on: false,
        }
    }
}

impl TerminalHandoff for Handoff<'_> {
    /// D-05: mouse capture goes off before the terminal is handed to the child
    /// (`restore` disables it), and comes back on reclaim only if it was on.
    fn release_terminal(&mut self) {
        self.mouse_was_on = mouse_captured();
        restore();
    }

    fn reclaim_terminal(&mut self) {
        *self.terminal = init();
        if self.mouse_was_on {
            // Errors are left to the loop's sync at the top, which retries
            // and reports.
            let _ = set_mouse_capture(true);
        }
    }
}
