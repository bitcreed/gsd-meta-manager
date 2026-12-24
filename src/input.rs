//! The TUI's terminal input reader, and the one helper that hands the terminal
//! to an interactive child (quick 261103-tn4).
//!
//! Root cause this module exists for: crossterm's `EventStream` runs a
//! background std thread that loops a blocking poll and READS tty bytes, and it
//! is never joined (dropping the stream only flags the thread). An editor
//! launched from the TUI therefore raced that thread for every keystroke, and
//! each byte the TUI won was swallowed, so the editor saw about every other key.
//!
//! The reader here is app-owned instead: one std thread that polls crossterm
//! with a short timeout. The invariant is that once [`InputReader::suspend`]
//! returns, no thread in this process is inside a tty poll or read, and none
//! starts until [`InputReader::resume`]. Every in-TUI shell-out that gives the
//! terminal to a child goes through [`run_with_terminal_suspended`].

use crate::action::Action;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// How long one `poll` may block. It bounds how long [`InputReader::suspend`]
/// can wait for the thread to come back to its park point.
const POLL_TIMEOUT: Duration = Duration::from_millis(50);

/// The longest [`InputReader::suspend`] waits for the reader. The reader normally
/// answers within one [`POLL_TIMEOUT`]; one that hangs in the terminal library must
/// not hang the app with it.
const SUSPEND_LIMIT: Duration = Duration::from_secs(2);

/// What the terminal side tells the app, on a channel of its own.
#[derive(Debug, Clone)]
pub enum InputMsg {
    Event {
        /// When it was read from the terminal.
        read_at: Instant,
        action: Box<Action>,
    },
    /// The terminal is gone and no event will follow. Carries the reason, for the log.
    TerminalLost(String),
}

/// The longest a terminal event may wait for the app before it counts as stale.
pub const STALE_AFTER: Duration = Duration::from_millis(750);

/// Decides which terminal events that waited out a stall are still acted on.
///
/// The user typed them at a screen that did not answer, so what they would do now
/// is not what they were meant for: a freeze of half a minute used to replay every
/// key into whatever screen came up. The rules:
///
/// * Ctrl-C and a resize are never dropped.
/// * In a text field a stale character, Backspace or paste is kept: it is what was
///   typed.
/// * Every other stale key and every stale mouse event is dropped, a stale Enter in a
///   text field included.
/// * After a dropped event every later stale one is dropped too, until a fresh one
///   arrives: it was meant for what the dropped one would have led to.
#[derive(Debug, Default)]
pub struct StaleGate {
    /// The last event was dropped.
    dropping: bool,
    /// Events dropped and not reported yet.
    ignored: usize,
}

impl StaleGate {
    /// Whether an event that waited `age` is acted on. `captures_text` is the top
    /// screen's answer ([`crate::ui::screens::Screen::captures_text`]).
    pub fn admits(&mut self, age: Duration, action: &Action, captures_text: bool) -> bool {
        if is_always_kept(action) {
            return true;
        }
        if age <= STALE_AFTER {
            self.dropping = false;
            return true;
        }
        if !self.dropping && captures_text && is_text(action) {
            return true;
        }
        self.dropping = true;
        self.ignored += 1;
        false
    }

    /// The number of dropped events once their burst is over, which is when a fresh
    /// event arrived or no more input waits. Each event is reported once.
    pub fn take_ignored(&mut self, input_waits: bool) -> Option<usize> {
        if self.ignored == 0 || (self.dropping && input_waits) {
            return None;
        }
        Some(std::mem::take(&mut self.ignored))
    }
}

/// What the status line says about `count` dropped events.
pub fn ignored_input_message(count: usize) -> String {
    let what = if count == 1 { "input" } else { "inputs" };
    format!("Ignored {count} {what} from while the app was busy")
}

fn is_always_kept(action: &Action) -> bool {
    match action {
        Action::Resize => true,
        Action::RawKey(key) => {
            key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
        }
        _ => false,
    }
}

/// A key that only edits text, or a paste.
fn is_text(action: &Action) -> bool {
    match action {
        Action::Paste(_) => true,
        Action::RawKey(key) => {
            matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace)
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        }
        _ => false,
    }
}

/// A pasted text as the one line a text field takes: its lines joined by a space, empty
/// ones left out, and without control characters.
pub fn pasted_line(text: &str) -> String {
    let lines: Vec<String> = text
        .split(['\r', '\n'])
        .map(|line| line.chars().filter(|c| !c.is_control()).collect())
        .filter(|line: &String| !line.is_empty())
        .collect();
    lines.join(" ")
}

/// Where the reader gets terminal events. A seam so a test can stand in for the
/// tty and count every poll/read.
pub trait InputSource: Send + 'static {
    /// Wait up to `timeout` for an event; `true` when one is ready to `read`.
    fn poll(&mut self, timeout: Duration) -> std::io::Result<bool>;
    /// Read the ready event.
    fn read(&mut self) -> std::io::Result<Event>;
}

/// The real tty, through crossterm's global reader.
///
/// On Unix stdin is asked for a hang-up before every call into crossterm: on a
/// terminal that is gone crossterm 0.29 loops inside `poll` and never returns.
pub struct CrosstermSource {
    /// Stdin is a terminal whose hang-up can be seen. Otherwise crossterm reads
    /// `/dev/tty` and is asked directly.
    #[cfg(unix)]
    sees_hang_up: bool,
}

impl CrosstermSource {
    pub fn from_stdin() -> Self {
        Self {
            #[cfg(unix)]
            sees_hang_up: std::io::IsTerminal::is_terminal(&std::io::stdin()),
        }
    }
}

/// What a look at a terminal without reading from it says.
#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum Look {
    Alive,
    /// This system cannot poll a terminal (macOS answers so for some devices).
    CannotTell,
}

/// Wait up to `wait` for input on `fd`. A hang-up is an error. A signal ends the wait
/// early, which is how a resize arrives.
#[cfg(unix)]
fn look(fd: std::os::fd::BorrowedFd<'_>, wait: Duration) -> std::io::Result<Look> {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    let wait = Timespec::try_from(wait).map_err(std::io::Error::other)?;
    let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
    match poll(&mut fds, Some(&wait)) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(e) => return Err(e.into()),
    }
    let seen = fds[0].revents();
    if seen.contains(PollFlags::NVAL) {
        return Ok(Look::CannotTell);
    }
    if seen.intersects(PollFlags::HUP | PollFlags::ERR) {
        return Err(std::io::Error::other("the terminal hung up"));
    }
    Ok(Look::Alive)
}

/// Whether the terminal on stdin is known to be gone.
pub fn terminal_is_gone() -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        look(std::io::stdin().as_fd(), Duration::ZERO).is_err()
    }
    #[cfg(not(unix))]
    false
}

impl InputSource for CrosstermSource {
    fn poll(&mut self, timeout: Duration) -> std::io::Result<bool> {
        #[cfg(unix)]
        if self.sees_hang_up {
            use std::os::fd::AsFd;
            // Events crossterm already holds first, then the wait.
            for wait in [Duration::ZERO, timeout] {
                if look(std::io::stdin().as_fd(), wait)? == Look::CannotTell {
                    self.sees_hang_up = false;
                    return crossterm::event::poll(timeout);
                }
                if crossterm::event::poll(Duration::ZERO)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        crossterm::event::poll(timeout)
    }

    fn read(&mut self) -> std::io::Result<Event> {
        crossterm::event::read()
    }
}

fn map_event_to_action(event: Event) -> Option<Action> {
    match event {
        Event::Key(key_event) => {
            // Only handle key press events, not release or repeat
            if key_event.kind == KeyEventKind::Press {
                Some(Action::RawKey(key_event))
            } else {
                None
            }
        }
        Event::Resize(_w, _h) => Some(Action::Resize),
        Event::Paste(text) => Some(Action::Paste(text)),
        // Mouse capture turns on any-motion tracking, and `pump` serves input
        // first. So only a left press and vertical wheel steps are forwarded;
        // everything else is dropped here (quick 260926-dyf, T-dyf-01).
        Event::Mouse(m) => crate::ui::mouse::routed(&m).map(|_| Action::Mouse(m)),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Run,
    Suspend,
    Stop,
}

struct Control {
    mode: Mode,
    /// The thread is waiting at its park point, outside any poll/read.
    parked: bool,
    /// The thread has ended (normal return, error or panic).
    exited: bool,
}

type Shared = Arc<(Mutex<Control>, Condvar)>;

fn lock(m: &Mutex<Control>) -> MutexGuard<'_, Control> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets `exited` when the reader thread ends, however it ends, so `suspend`
/// never waits on a dead thread. A reader that panicked reports the terminal as lost:
/// an app nobody can type into must not stay open.
struct ExitGuard(Shared, UnboundedSender<InputMsg>);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let reason = "the input reader panicked".to_string();
            let _ = self.1.send(InputMsg::TerminalLost(reason));
        }
        lock(&self.0 .0).exited = true;
        self.0 .1.notify_all();
    }
}

/// Read one event if one comes within [`POLL_TIMEOUT`].
fn next_event(source: &mut impl InputSource) -> std::io::Result<Option<Event>> {
    if source.poll(POLL_TIMEOUT)? {
        source.read().map(Some)
    } else {
        Ok(None)
    }
}

/// Handle to the reader thread.
pub struct InputReader {
    shared: Shared,
}

impl InputReader {
    /// Start the reader thread; mapped events are sent on `tx`.
    pub fn spawn<S: InputSource>(
        mut source: S,
        tx: UnboundedSender<InputMsg>,
    ) -> std::io::Result<InputReader> {
        let shared: Shared = Arc::new((
            Mutex::new(Control {
                mode: Mode::Run,
                parked: false,
                exited: false,
            }),
            Condvar::new(),
        ));
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("gsdmm-input".to_string())
            .spawn(move || {
                let _guard = ExitGuard(Arc::clone(&thread_shared), tx.clone());
                let (mutex, cvar) = &*thread_shared;
                loop {
                    {
                        let mut ctl = lock(mutex);
                        loop {
                            match ctl.mode {
                                Mode::Stop => return,
                                Mode::Suspend => {
                                    ctl.parked = true;
                                    cvar.notify_all();
                                    ctl = cvar.wait(ctl).unwrap_or_else(PoisonError::into_inner);
                                }
                                Mode::Run => {
                                    ctl.parked = false;
                                    break;
                                }
                            }
                        }
                    }
                    match next_event(&mut source) {
                        Ok(None) => {}
                        Ok(Some(event)) => {
                            let read_at = Instant::now();
                            if let Some(action) = map_event_to_action(event).map(Box::new) {
                                if tx.send(InputMsg::Event { read_at, action }).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(InputMsg::TerminalLost(e.to_string()));
                            return;
                        }
                    }
                }
            })?;
        Ok(InputReader { shared })
    }

    /// Park the reader and wait until it is outside any poll/read (or has
    /// exited). After this returns nothing in the process reads the tty until
    /// [`InputReader::resume`], unless the reader hangs: then this gives up after
    /// two seconds and says so in the log.
    pub fn suspend(&self) {
        let (mutex, cvar) = &*self.shared;
        let mut ctl = lock(mutex);
        ctl.mode = Mode::Suspend;
        cvar.notify_all();
        let (_ctl, waited) = cvar
            .wait_timeout_while(ctl, SUSPEND_LIMIT, |ctl| !(ctl.parked || ctl.exited))
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            tracing::warn!("the input reader did not stop, going on without it");
        }
    }

    /// Let the reader poll again. Does not wait, and does not drain what
    /// crossterm buffered.
    pub fn resume(&self) {
        let (mutex, cvar) = &*self.shared;
        lock(mutex).mode = Mode::Run;
        cvar.notify_all();
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        let (mutex, cvar) = &*self.shared;
        lock(mutex).mode = Mode::Stop;
        cvar.notify_all();
    }
}

/// Hands the real terminal to a child and takes it back.
pub trait TerminalHandoff {
    /// Leave raw mode / the alternate screen (and mouse capture).
    fn release_terminal(&mut self);
    /// Re-enter them.
    fn reclaim_terminal(&mut self);
}

/// Run `child` with the terminal released and the input reader parked.
///
/// Every in-TUI shell-out that hands the terminal to a child must use this. The
/// reader is suspended BEFORE raw mode is left and resumed only AFTER raw mode is
/// re-entered. It blocks the calling thread for at most one poll interval plus
/// the child, the same way the editor's `status()` already blocks the runtime
/// thread.
pub fn run_with_terminal_suspended<R>(
    input: &InputReader,
    terminal: &mut impl TerminalHandoff,
    child: impl FnOnce() -> R,
) -> R {
    input.suspend();
    terminal.release_terminal();
    let result = child();
    terminal.reclaim_terminal();
    input.resume();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use tokio::sync::mpsc::{self, UnboundedReceiver};

    /// State shared between the test and the fake tty.
    #[derive(Default)]
    struct Fake {
        calls: AtomicUsize,
        released: AtomicBool,
        violations: AtomicUsize,
        queue: Mutex<VecDeque<Event>>,
        in_poll: AtomicBool,
        poll_delay_ms: AtomicU64,
        fail: AtomicBool,
    }

    impl Fake {
        fn new() -> Arc<Fake> {
            let f = Fake::default();
            f.poll_delay_ms.store(1, Ordering::SeqCst);
            Arc::new(f)
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
        fn violations(&self) -> usize {
            self.violations.load(Ordering::SeqCst)
        }
        fn check_released(&self) {
            if self.released.load(Ordering::SeqCst) {
                self.violations.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    struct FakeSource(Arc<Fake>);

    impl InputSource for FakeSource {
        fn poll(&mut self, _timeout: Duration) -> std::io::Result<bool> {
            let f = &self.0;
            f.calls.fetch_add(1, Ordering::SeqCst);
            f.check_released();
            if f.fail.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("fake tty gone"));
            }
            let ready = !f.queue.lock().unwrap().is_empty();
            if !ready {
                f.in_poll.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(
                    f.poll_delay_ms.load(Ordering::SeqCst),
                ));
                f.in_poll.store(false, Ordering::SeqCst);
            }
            f.check_released();
            Ok(ready)
        }

        fn read(&mut self) -> std::io::Result<Event> {
            let f = &self.0;
            f.calls.fetch_add(1, Ordering::SeqCst);
            f.check_released();
            f.queue
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| std::io::Error::other("read with empty queue"))
        }
    }

    struct FakeHandoff(Arc<Fake>);

    impl TerminalHandoff for FakeHandoff {
        fn release_terminal(&mut self) {
            self.0.released.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
        }
        fn reclaim_terminal(&mut self) {
            std::thread::sleep(Duration::from_millis(20));
            self.0.released.store(false, Ordering::SeqCst);
        }
    }

    fn start(fake: &Arc<Fake>) -> (InputReader, UnboundedReceiver<InputMsg>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let reader = InputReader::spawn(FakeSource(Arc::clone(fake)), tx).unwrap();
        (reader, rx)
    }

    fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn recv_key(rx: &mut UnboundedReceiver<InputMsg>) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(message) = rx.try_recv() {
                let InputMsg::Event { read_at, action } = message else {
                    return false;
                };
                assert!(read_at <= Instant::now());
                return matches!(*action, Action::RawKey(_));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    fn key_a() -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
    }

    /// The next message, or a failure after 2 s.
    fn recv(rx: &mut UnboundedReceiver<InputMsg>) -> InputMsg {
        let mut got = None;
        wait_until("a message from the reader", || {
            got = rx.try_recv().ok();
            got.is_some()
        });
        got.unwrap()
    }

    #[test]
    fn a_read_error_reports_the_lost_terminal() {
        let fake = Fake::new();
        let (reader, mut rx) = start(&fake);
        fake.fail.store(true, Ordering::SeqCst);
        match recv(&mut rx) {
            InputMsg::TerminalLost(reason) => assert_eq!(reason, "fake tty gone"),
            other => panic!("{other:?}"),
        }
        reader.suspend();
    }

    #[test]
    fn a_panicking_reader_reports_the_lost_terminal() {
        struct Panics;
        impl InputSource for Panics {
            fn poll(&mut self, _timeout: Duration) -> std::io::Result<bool> {
                panic!("a panic this test wants");
            }
            fn read(&mut self) -> std::io::Result<Event> {
                unreachable!()
            }
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let reader = InputReader::spawn(Panics, tx).unwrap();
        assert!(matches!(recv(&mut rx), InputMsg::TerminalLost(_)));
        reader.suspend();
    }

    #[cfg(unix)]
    #[test]
    fn a_hang_up_is_seen_as_a_lost_terminal() {
        use std::os::fd::AsFd;
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(look(ours.as_fd(), Duration::ZERO).unwrap(), Look::Alive);
        drop(theirs);
        let e = look(ours.as_fd(), Duration::from_secs(5)).unwrap_err();
        assert_eq!(e.to_string(), "the terminal hung up");
    }

    #[test]
    fn suspend_gives_up_on_a_reader_that_hangs() {
        let fake = Fake::new();
        fake.poll_delay_ms.store(4_000, Ordering::SeqCst);
        let (reader, _rx) = start(&fake);
        wait_until("the reader to be in its poll", || {
            fake.in_poll.load(Ordering::SeqCst)
        });
        let started = Instant::now();
        reader.suspend();
        let took = started.elapsed();
        assert!(took >= SUSPEND_LIMIT, "{took:?}");
        assert!(took < Duration::from_millis(3_900), "{took:?}");
    }

    const STALE: Duration = Duration::from_millis(751);

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Action {
        Action::RawKey(KeyEvent::new(code, modifiers))
    }

    fn plain(code: KeyCode) -> Action {
        press(code, KeyModifiers::NONE)
    }

    #[test]
    fn a_stale_command_key_is_dropped_and_counted() {
        let mut gate = StaleGate::default();
        for code in [KeyCode::Char('j'), KeyCode::Char('y'), KeyCode::Enter] {
            assert!(!gate.admits(STALE, &plain(code), false), "{code:?}");
        }
        assert_eq!(gate.take_ignored(false), Some(3));
    }

    #[test]
    fn a_fresh_key_is_applied() {
        let mut gate = StaleGate::default();
        for code in [KeyCode::Char('j'), KeyCode::Char('y'), KeyCode::Enter] {
            assert!(gate.admits(STALE_AFTER, &plain(code), false), "{code:?}");
        }
        assert_eq!(gate.take_ignored(false), None);
    }

    #[test]
    fn ctrl_c_is_applied_at_any_age() {
        let mut gate = StaleGate::default();
        let ctrl_c = press(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(gate.admits(Duration::from_secs(60), &ctrl_c, false));
        assert!(!gate.admits(STALE, &plain(KeyCode::Esc), true));
        assert!(gate.admits(STALE, &ctrl_c, true), "also inside a burst");
        assert!(
            !gate.admits(STALE, &plain(KeyCode::Char('c')), false),
            "a plain c is a key like any other"
        );
    }

    #[test]
    fn stale_text_is_kept_in_a_text_field() {
        let mut gate = StaleGate::default();
        for (code, modifiers) in [
            (KeyCode::Char('a'), KeyModifiers::NONE),
            (KeyCode::Char('A'), KeyModifiers::SHIFT),
            (KeyCode::Char(' '), KeyModifiers::NONE),
            (KeyCode::Backspace, KeyModifiers::NONE),
        ] {
            assert!(
                gate.admits(STALE, &press(code, modifiers), true),
                "{code:?}"
            );
        }
        assert_eq!(gate.take_ignored(false), None);
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            let mut gate = StaleGate::default();
            assert!(!gate.admits(STALE, &press(KeyCode::Char('a'), modifiers), true));
        }
    }

    /// The Enter would have closed the field, so the text after it was never meant for
    /// it.
    #[test]
    fn a_stale_enter_in_a_text_field_is_dropped_and_ends_the_burst() {
        for code in [KeyCode::Enter, KeyCode::Esc, KeyCode::Tab, KeyCode::Left] {
            let mut gate = StaleGate::default();
            assert!(gate.admits(STALE, &plain(KeyCode::Char('a')), true));
            assert!(!gate.admits(STALE, &plain(code), true), "{code:?}");
            assert!(!gate.admits(STALE, &plain(KeyCode::Char('b')), true));
            assert!(
                gate.admits(Duration::ZERO, &plain(KeyCode::Char('c')), true),
                "a fresh key ends the burst"
            );
            assert!(
                gate.admits(STALE, &plain(KeyCode::Char('d')), true),
                "and stale text counts again after it"
            );
            assert_eq!(gate.take_ignored(true), Some(2));
        }
    }

    #[test]
    fn a_stale_mouse_event_is_dropped() {
        let click = Action::Mouse(crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        let mut gate = StaleGate::default();
        assert!(gate.admits(Duration::ZERO, &click, true));
        assert!(!gate.admits(STALE, &click, true));
        assert_eq!(gate.take_ignored(false), Some(1));
    }

    #[test]
    fn a_resize_is_never_dropped() {
        let mut gate = StaleGate::default();
        assert!(!gate.admits(STALE, &plain(KeyCode::Enter), false));
        assert!(gate.admits(Duration::from_secs(60), &Action::Resize, false));
    }

    #[test]
    fn the_count_is_shown_once_per_burst() {
        let mut gate = StaleGate::default();
        assert!(!gate.admits(STALE, &plain(KeyCode::Char('j')), false));
        assert_eq!(gate.take_ignored(true), None, "more input waits");
        assert!(!gate.admits(STALE, &plain(KeyCode::Char('j')), false));
        assert_eq!(gate.take_ignored(false), Some(2));
        assert_eq!(gate.take_ignored(false), None);
        assert_eq!(
            ignored_input_message(1),
            "Ignored 1 input from while the app was busy"
        );
        assert_eq!(
            ignored_input_message(4),
            "Ignored 4 inputs from while the app was busy"
        );
    }

    #[test]
    fn a_pasted_line_break_does_not_submit_the_field() {
        let mut app = crate::app::App::new_for_test();
        let screen = crate::ui::screens::enqueue::EnqueueScreen::new("a".to_string());
        app.process_screen_action(crate::ui::screens::ScreenAction::Push(Box::new(screen)));
        let paste = Event::Paste("one\r\n\ntwo".to_string());
        let action = map_event_to_action(paste).expect("a paste reaches the app");
        app.update(action);
        assert_eq!(app.ctx.input_buffer, "one two");
        assert_eq!(app.top_screen_name(), "enqueue");
    }

    #[test]
    fn a_paste_without_a_text_field_does_nothing() {
        let mut app = crate::app::App::new_for_test();
        app.update(Action::Paste("q".to_string()));
        assert!(!app.should_quit);
    }

    #[test]
    fn a_pasted_text_becomes_one_line() {
        for (pasted, line) in [
            ("one\r\n\ntwo", "one two"),
            ("\nabc\n", "abc"),
            ("a b", "a b"),
            ("a\u{1b}[31m\tb\u{7f}", "a[31mb"),
            ("\r\n", ""),
        ] {
            assert_eq!(pasted_line(pasted), line, "{pasted:?}");
        }
    }

    #[test]
    fn a_stale_paste_is_kept_in_a_text_field_only() {
        let paste = Action::Paste("text".to_string());
        let mut gate = StaleGate::default();
        assert!(gate.admits(STALE, &paste, true));
        assert_eq!(gate.take_ignored(false), None);
        assert!(!gate.admits(STALE, &paste, false));
        assert_eq!(gate.take_ignored(false), Some(1));
    }

    const CHILD: Duration = Duration::from_millis(200);

    #[test]
    fn no_tty_read_while_a_shelled_out_child_owns_the_terminal() {
        let fake = Fake::new();
        let (reader, mut rx) = start(&fake);
        wait_until("first poll", || fake.calls() > 0);

        let mut handoff = FakeHandoff(Arc::clone(&fake));
        let (at_start, at_end, saw_released) =
            run_with_terminal_suspended(&reader, &mut handoff, || {
                let at_start = fake.calls();
                let saw_released = fake.released.load(Ordering::SeqCst);
                std::thread::sleep(CHILD);
                (at_start, fake.calls(), saw_released)
            });

        assert!(saw_released, "the child must see the terminal released");
        assert_eq!(
            at_start, at_end,
            "tty poll/read calls while the child owned the terminal"
        );
        assert_eq!(
            fake.violations(),
            0,
            "a poll/read overlapped the released-terminal window"
        );

        // Input comes back after the helper returns.
        let before = fake.calls();
        fake.queue.lock().unwrap().push_back(key_a());
        assert!(recv_key(&mut rx), "a key typed after resume must arrive");
        assert!(fake.calls() > before, "polling must resume");
    }

    #[test]
    fn the_harness_sees_tty_reads_when_a_shell_out_skips_the_reader() {
        // The old main.rs order: release -> child -> reclaim, reader untouched.
        let fake = Fake::new();
        let (_reader, _rx) = start(&fake);
        wait_until("first poll", || fake.calls() > 0);

        let mut handoff = FakeHandoff(Arc::clone(&fake));
        handoff.release_terminal();
        let at_start = fake.calls();
        wait_until("a tty read while the terminal is released", || {
            fake.calls() > at_start && fake.violations() > 0
        });
        let at_end = fake.calls();
        handoff.reclaim_terminal();

        assert!(
            at_end > at_start,
            "the harness must see tty reads from a reader nobody suspended"
        );
        assert!(fake.violations() > 0);
    }

    #[test]
    fn suspend_waits_for_an_in_flight_poll_to_finish() {
        let fake = Fake::new();
        fake.poll_delay_ms.store(100, Ordering::SeqCst);
        let (reader, _rx) = start(&fake);
        wait_until("a poll in flight", || fake.in_poll.load(Ordering::SeqCst));

        reader.suspend();
        assert!(
            !fake.in_poll.load(Ordering::SeqCst),
            "suspend returned while a poll was still in flight"
        );
        let parked_at = fake.calls();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.calls(), parked_at, "the reader polled while suspended");

        reader.resume();
        wait_until("polling to resume", || fake.calls() > parked_at);
    }

    #[test]
    fn suspend_returns_when_the_reader_has_exited() {
        let fake = Fake::new();
        fake.fail.store(true, Ordering::SeqCst);
        let (reader, _rx) = start(&fake);

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handoff_fake = Arc::clone(&fake);
        std::thread::spawn(move || {
            let mut handoff = FakeHandoff(handoff_fake);
            let ran = run_with_terminal_suspended(&reader, &mut handoff, || true);
            let _ = done_tx.send(ran);
        });
        let ran = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("run_with_terminal_suspended hung on a dead reader");
        assert!(ran, "the child must still run when the tty reader has died");
    }

    #[test]
    fn dropping_the_reader_stops_polling() {
        let fake = Fake::new();
        let (reader, _rx) = start(&fake);
        wait_until("first poll", || fake.calls() > 0);

        drop(reader);
        // The reader thread owns the only other clone, inside its `FakeSource`, and
        // drops it when the thread returns. A count of 1 therefore means the thread
        // has exited, which is the property, because `Drop` does not join.
        wait_until("the reader thread to exit", || {
            Arc::strong_count(&fake) == 1
        });
        let settled = fake.calls();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(fake.calls(), settled, "polling continued after drop");
    }
}
