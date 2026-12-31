//! Terminal setup and teardown. Mouse capture and bracketed paste outlive the process, so every
//! path that hands the terminal back turns them off first.
//! A closed terminal makes every write fail, `ratatui::init` and `restore` then panic, and a panic
//! in their hook aborts: nothing here prints.

use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use gsd_meta_manager::background::{exit_after, PendingWrites};
use gsd_meta_manager::input::TerminalHandoff;
use gsd_meta_manager::state_reader::close_git_folders;
use ratatui::backend::CrosstermBackend;
use ratatui::{DefaultTerminal, Terminal};
use std::io::{stderr, stdout, Write};
#[cfg(unix)]
use std::sync::atomic::AtomicI32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use std::thread::ThreadId;
use std::time::Duration;

/// The applied state; `App::mouse_capture` is the desired one.
static MOUSE_CAPTURED: AtomicBool = AtomicBool::new(false);

/// Whether the TUI owns the screen.
static ACTIVE: AtomicBool = AtomicBool::new(false);

static PANIC_HOOK: Once = Once::new();

/// The thread that draws. A panic anywhere else does not end the app.
static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();

/// What the process must not end in the middle of.
static WRITES: OnceLock<PendingWrites> = OnceLock::new();

/// For a lost terminal; a write still running is waited for all the same.
const EXIT_LIMIT: Duration = Duration::from_secs(10);

/// Ends what a detached git read would leave behind, when dropped: for every way out of
/// `main` that returns or unwinds.
pub struct CloseOnEnd;

impl Drop for CloseOnEnd {
    fn drop(&mut self) {
        close_git_folders();
    }
}

/// `std::process::exit` for the TUI, which [`CloseOnEnd`] does not see.
fn end_process(code: i32) -> ! {
    close_git_folders();
    std::process::exit(code);
}

pub fn init() -> std::io::Result<DefaultTerminal> {
    let _ = UI_THREAD.set(std::thread::current().id());
    PANIC_HOOK.call_once(install_panic_hook);
    enable_raw_mode()?;
    let entered = execute!(stdout(), EnterAlternateScreen)
        .and_then(|()| Terminal::new(CrosstermBackend::new(stdout())));
    ACTIVE.store(true, Ordering::SeqCst);
    if entered.is_err() {
        let _ = restore();
    } else if let Err(e) = execute!(stdout(), EnableBracketedPaste) {
        // An old Windows console has no such mode.
        tracing::warn!("a paste will arrive as keys: {e}");
    }
    entered
}

/// Whether [`init`] was not followed by a [`restore`] yet.
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// A panic off the UI thread is only logged: the app runs on, and a report or restore would wreck
/// its screen.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        if UI_THREAD.get() != Some(&std::thread::current().id()) {
            return;
        }
        let _ = restore();
        // The report uses `eprintln!`, which panics on a dead stderr, and a panic here aborts;
        // unwinding would print there too.
        if stderr().write_all(b"\n").is_err() {
            exit_after(Duration::ZERO, &writes(), || end_process(101));
        }
        previous(info);
    }));
}

/// Every step is tried; the first error is returned, except bracketed paste's, which some terminals
/// lack.
pub fn restore() -> std::io::Result<()> {
    ACTIVE.store(false, Ordering::SeqCst);
    let mouse = if MOUSE_CAPTURED.swap(false, Ordering::SeqCst) {
        execute!(stdout(), DisableMouseCapture)
    } else {
        Ok(())
    };
    let _ = execute!(stdout(), DisableBracketedPaste);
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

/// For a lost terminal: nobody can close the app, so it must not hang on the way out.
pub fn limit_exit() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("gsdmm-exit-limit".to_string())
            .spawn(|| {
                exit_after(EXIT_LIMIT, &writes(), || {
                    tracing::warn!("still busy long after the terminal went away, exiting");
                    gsd_meta_manager::project_creator::stop_all();
                    end_process(0);
                });
            });
    });
}

/// The exit code for the SIGINT or SIGTERM that came during the wait, 0 without one.
#[cfg(unix)]
static INTERRUPTED: AtomicI32 = AtomicI32::new(0);

/// Ctrl-C and SIGTERM end the wait for a project creation but first stop its hook, which they do
/// not reach. Own thread and runtime: the app's runtime is the one waiting and serves no signals.
#[cfg(unix)]
pub fn stop_creations_when_interrupted() {
    use tokio::signal::unix::{signal, SignalKind};
    let wait = || -> std::io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let code = runtime.block_on(async {
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            std::io::Result::Ok(tokio::select! {
                _ = interrupt.recv() => 130,
                _ = terminate.recv() => 143,
            })
        })?;
        INTERRUPTED.store(code, Ordering::SeqCst);
        gsd_meta_manager::project_creator::stop_all();
        end_process(code);
    };
    let started = std::thread::Builder::new()
        .name("gsdmm-interrupt".to_string())
        .spawn(move || {
            if let Err(e) = wait() {
                tracing::warn!("cannot listen for Ctrl-C: {e}");
            }
        });
    if let Err(e) = started {
        tracing::warn!("cannot listen for Ctrl-C: {e}");
    }
}

/// End the process with the code of the interruption if there was one. The wait can be
/// over before the thread that stopped it gets to do that.
#[cfg(unix)]
pub fn exit_if_interrupted() {
    let code = INTERRUPTED.load(Ordering::SeqCst);
    if code != 0 {
        end_process(code);
    }
}

/// The flag is recorded only on success.
pub fn set_mouse_capture(on: bool) -> std::io::Result<()> {
    if on {
        execute!(stdout(), EnableMouseCapture)?;
    } else {
        execute!(stdout(), DisableMouseCapture)?;
    }
    MOUSE_CAPTURED.store(on, Ordering::SeqCst);
    Ok(())
}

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
    /// `restore` turns mouse capture off for the child; reclaim turns it on only if it was on.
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
