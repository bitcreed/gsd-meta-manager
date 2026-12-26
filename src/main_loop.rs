//! The TUI event loop's testable core (D-17, TRANS-03).
//!
//! # Why this module exists at all
//!
//! The loop body used to live inside `run_tui_loop` in `src/main.rs`. That file
//! is the **binary**, not the library, so nothing defined there is reachable
//! from a `cargo test --lib` target, which means the loop's priority ordering
//! had no way to be tested. Moving the `select!` body into a library module is
//! the whole reason the tests at the bottom of this file can exist.
//!
//! # What the shape buys
//!
//! `run_tui_loop` becomes: sync the redraw flag, draw, [`pump`], the preserved
//! editor shell-out, the quit check. Everything interesting is in [`pump`], and
//! [`pump`] needs no terminal.
//!
//! # Three channels, in priority order
//!
//! `tokio::select!` is `biased;`, so **arm order is priority order**:
//!
//! 1. **Input.** Terminal events have a channel of their own, so a key never
//!    queues behind watcher events, loaded states or ticks.
//! 2. **Background actions.** Everything else that sends an [`Action`].
//! 3. **The tick**, a channel with one slot: a stall leaves one tick behind, not
//!    one per 250 ms of it.
//! 4. **The loop's own redraw timer**, so the loop makes progress with no message
//!    at all.
//!
//! One [`pump`] call then applies what is queued, each kind inside a time box, and
//! the caller draws once afterwards. Neither side can starve the other: input is
//! served first and ends the background batch, and every call applies at least one
//! background action.

use crate::action::Action;
use crate::app::App;
use crate::input::{ignored_input_message, InputMsg, StaleGate};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long [`pump`] waits with nothing to do before returning on its own.
///
/// Longer than the 250 ms tick, which normally wakes the loop first. So an idle app
/// rests, and this timer is only the backstop that lets the loop make progress when no
/// tick comes.
pub const REDRAW_INTERVAL: Duration = Duration::from_secs(1);

/// How long one [`pump`] call keeps applying queued messages of one kind before it
/// returns for a frame. A single slow message can still take longer.
pub const BATCH_TIME: Duration = Duration::from_millis(8);

/// How long one update or one draw may take before the log says so. The UI answers
/// no key meanwhile, and 100 ms is where a user starts to notice.
pub const SLOW: Duration = Duration::from_millis(100);

/// Log one warning when `what` kept the UI thread longer than [`SLOW`]. `what` is
/// [`Action::name`] or another fixed name, never a key, a text or a path.
pub fn warn_if_slow(what: &str, took: Duration) {
    if took > SLOW {
        tracing::warn!("slow UI step: {what} took {} ms", took.as_millis());
    }
}

/// The app has ended: hand every one-off answer in `actions` to `say`, and wait for more
/// while `running` says that a landing runs. A landing sends its answer before it counts as
/// ended.
pub async fn answers_of_landings(
    actions: &mut mpsc::UnboundedReceiver<Action>,
    running: impl Fn() -> bool,
    mut say: impl FnMut(&str),
) {
    use crate::text::render_for_terminal;
    let mut tell = |action: Action| {
        if let Action::OneoffCommandDone { alias, message } = action {
            let (alias, message) = (render_for_terminal(&alias), render_for_terminal(&message));
            say(&format!("{alias}: {message}"));
        }
    };
    loop {
        // Asked before the queue is emptied, so the last answer is not missed.
        let more = running();
        while let Ok(action) = actions.try_recv() {
            tell(action);
        }
        if !more {
            return;
        }
        match tokio::time::timeout(Duration::from_millis(100), actions.recv()).await {
            Ok(Some(action)) => tell(action),
            Ok(None) => return,
            Err(_) => {}
        }
    }
}

/// The receiving ends the loop serves.
pub struct Sources {
    /// Terminal events ([`crate::input::InputReader`]).
    pub input: mpsc::UnboundedReceiver<InputMsg>,
    /// Everything background work sends.
    pub actions: mpsc::UnboundedReceiver<Action>,
    /// The tick, one slot.
    pub ticks: mpsc::Receiver<()>,
    /// Drops input that waited out a stall. Its state outlives one [`pump`] call.
    pub gate: StaleGate,
}

/// What one [`pump`] iteration did.
///
/// Returned rather than swallowed so the loop (and the tests) can distinguish
/// "an action was handled" from "nothing happened for a whole redraw interval".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PumpOutcome {
    /// At least one message was taken.
    Action,
    /// The redraw interval elapsed with every channel idle.
    RedrawTick,
    /// The terminal is gone, for the reason given. The app ends without another write
    /// to it.
    TerminalLost(String),
    /// Every arm was disabled: the channels are closed. Unreachable in
    /// practice because the timer arm's pattern is irrefutable, but see
    /// [`pump`]'s Pitfall C note for why the branch exists anyway.
    Idle,
}

/// Run exactly one iteration of the TUI event loop's message handling.
///
/// Draws nothing and owns no terminal — the caller draws before calling this.
/// `clock` is `Instant::now` except in tests.
///
/// # Pitfall C: the arm that disables itself
///
/// `tokio::select!` **permanently disables** an arm whose pattern fails to
/// match, and a closed `mpsc` receiver yields `None`, which fails the
/// `Some(..)` pattern. If every arm disables, `select!` panics. The
/// `else` branch below makes the panic impossible even if every sender is
/// ever dropped.
///
/// Note that `select!` disables an arm only for the lifetime of *one* `select!`
/// expression. Because `pump` builds a fresh one per call, a disabled arm also
/// recovers on the next iteration.
pub async fn pump(
    app: &mut App,
    sources: &mut Sources,
    clock: &impl Fn() -> Instant,
) -> PumpOutcome {
    // What woke the loop: one of the three.
    let (input, action, tick) = tokio::select! {
        // Arm order IS priority order.
        biased;

        Some(message) = sources.input.recv() => (Some(message), None, false),
        Some(action) = sources.actions.recv() => (None, Some(action), false),
        Some(()) = sources.ticks.recv() => (None, None, true),

        // The loop's own redraw timer. A fresh `sleep` per iteration is
        // deliberately used instead of a long-lived `tokio::time::Interval`:
        // `pump` is a free function, so it cannot own an `Interval` across
        // calls, and an `Interval` reconstructed per call fires its first
        // tick immediately, which would spin the loop. A per-iteration
        // `sleep` is exactly `MissedTickBehavior::Delay` — the delay starts
        // when the previous tick was consumed — so the two are behaviourally
        // identical here, and this form is the one that survives extraction.
        _ = tokio::time::sleep(REDRAW_INTERVAL) => return PumpOutcome::RedrawTick,

        // Pitfall C backstop. See the doc comment above.
        else => return PumpOutcome::Idle,
    };
    apply_queued(app, sources, input, action, tick, clock)
}

/// The second half of [`pump`]: apply the `input`, `action` or `tick` that woke the loop,
/// and what is queued beside it.
fn apply_queued(
    app: &mut App,
    sources: &mut Sources,
    mut input: Option<InputMsg>,
    mut action: Option<Action>,
    tick: bool,
    clock: &impl Fn() -> Instant,
) -> PumpOutcome {
    // 1. Input, until the queue is empty or the time box is used up.
    let started = clock();
    let mut now = started;
    while let Some(message) = input.take().or_else(|| sources.input.try_recv().ok()) {
        let (read_at, event) = match message {
            InputMsg::Event { read_at, action } => (read_at, *action),
            InputMsg::TerminalLost(reason) => return PumpOutcome::TerminalLost(reason),
        };
        let age = now.saturating_duration_since(read_at);
        let applies = sources.gate.admits(age, &event, app.captures_text());
        // Before the key is applied, so that its own status line wins.
        if let Some(count) = sources.gate.take_ignored(!sources.input.is_empty()) {
            app.show_status(ignored_input_message(count));
        }
        if applies {
            now = update(app, event, now, clock);
        }
        if leaves_the_loop(app) {
            // The background action that woke the loop is in no queue any more: it is
            // applied now, or lost.
            if let Some(held) = action.filter(|_| !app.should_quit) {
                update(app, held, now, clock);
            }
            return PumpOutcome::Action;
        }
        if now.saturating_duration_since(started) >= BATCH_TIME {
            break;
        }
    }

    // 2. Background actions: at least one, then until input waits or the time box
    //    is used up.
    let started = now;
    while let Some(next) = action.take().or_else(|| sources.actions.try_recv().ok()) {
        now = update(app, next, now, clock);
        if leaves_the_loop(app) {
            return PumpOutcome::Action;
        }
        if !sources.input.is_empty() || now.saturating_duration_since(started) >= BATCH_TIME {
            break;
        }
    }

    // 3. The tick, so that neither side can hold it back.
    if tick || sources.ticks.try_recv().is_ok() {
        update(app, Action::Tick, now, clock);
    }
    PumpOutcome::Action
}

/// Apply one action that starts at `now` and return the time after it.
fn update(app: &mut App, action: Action, now: Instant, clock: &impl Fn() -> Instant) -> Instant {
    let name = action.name();
    app.update(action);
    let after = clock();
    warn_if_slow(name, after.saturating_duration_since(now));
    after
}

/// Whether the caller has to act (quit, open the editor) before another message is
/// applied: a key typed after `e` belongs to the editor's return, not in front of it.
fn leaves_the_loop(app: &App) -> bool {
    app.should_quit || app.pending_editor.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::cell::Cell;

    /// The sending ends of a test's [`Sources`].
    struct Senders {
        input: mpsc::UnboundedSender<InputMsg>,
        actions: mpsc::UnboundedSender<Action>,
        ticks: mpsc::Sender<()>,
    }

    fn channels() -> (Senders, Sources) {
        let (input_tx, input) = mpsc::unbounded_channel();
        let (actions_tx, actions) = mpsc::unbounded_channel();
        let (ticks_tx, ticks) = mpsc::channel(1);
        (
            Senders {
                input: input_tx,
                actions: actions_tx,
                ticks: ticks_tx,
            },
            Sources {
                input,
                actions,
                ticks,
                gate: StaleGate::default(),
            },
        )
    }

    /// A clock that moves by `step` every time it is read.
    struct Clock {
        now: Cell<Instant>,
        step: Duration,
    }

    impl Clock {
        fn new(step: Duration) -> Clock {
            Clock {
                now: Cell::new(Instant::now()),
                step,
            }
        }
        fn read(&self) -> Instant {
            self.now.set(self.now.get() + self.step);
            self.now.get()
        }
    }

    fn key(code: KeyCode) -> InputMsg {
        InputMsg::Event {
            read_at: Instant::now(),
            action: Box::new(Action::RawKey(KeyEvent::new(code, KeyModifiers::NONE))),
        }
    }

    /// A background action whose effect can be read back: it sets the status line.
    fn note(text: &str) -> Action {
        Action::ClipboardCopied {
            outcome: text.to_string(),
        }
    }

    fn status(app: &App) -> Option<&str> {
        app.ctx.status_message.as_ref().map(|(s, _)| s.as_str())
    }

    /// A queued keypress is applied by the first `pump` iteration and reported
    /// as an `Action`, ahead of the redraw timer.
    #[tokio::test]
    async fn a_queued_keypress_is_applied_ahead_of_the_redraw_timer() {
        let (tx, mut rx) = channels();
        tx.input.send(key(KeyCode::Char('q'))).unwrap();

        let mut app = App::new_for_test();
        assert!(!app.should_quit, "precondition: app starts not quitting");

        let outcome = pump(&mut app, &mut rx, &Instant::now).await;

        assert!(app.should_quit, "the keypress was not applied");
        assert_eq!(outcome, PumpOutcome::Action);
    }

    /// With nothing queued the redraw timer fires, so the loop makes progress
    /// with no message at all.
    #[tokio::test]
    async fn an_idle_loop_returns_on_the_redraw_timer() {
        // Keep `_tx` alive: dropping it closes the channels, which would
        // disable their arms and leave the test proving something weaker.
        let (_tx, mut rx) = channels();
        let mut app = App::new_for_test();

        assert_eq!(
            pump(&mut app, &mut rx, &Instant::now).await,
            PumpOutcome::RedrawTick
        );
    }

    /// Closed channels do not panic the loop (Pitfall C): the timer arm still
    /// answers.
    #[tokio::test]
    async fn a_closed_action_channel_still_lets_the_loop_make_progress() {
        let (tx, mut rx) = channels();
        drop(tx);
        let mut app = App::new_for_test();

        assert_eq!(
            pump(&mut app, &mut rx, &Instant::now).await,
            PumpOutcome::RedrawTick
        );
    }

    /// The key quits the app before the backlog queued earlier is touched.
    #[tokio::test]
    async fn input_is_applied_before_a_background_backlog() {
        let (tx, mut rx) = channels();
        for i in 0..500 {
            tx.actions.send(note(&format!("note {i}"))).unwrap();
        }
        tx.input.send(key(KeyCode::Char('q'))).unwrap();
        let mut app = App::new_for_test();

        pump(&mut app, &mut rx, &Instant::now).await;

        assert!(app.should_quit);
        assert_eq!(status(&app), None, "no background action went first");
        assert_eq!(rx.actions.len(), 500);
    }

    /// What the loader sends is a background action like any other: a key goes first.
    #[tokio::test]
    async fn input_is_applied_before_the_answers_of_the_loader() {
        let (tx, mut rx) = channels();
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new_for_test();
        app.ctx.event_tx = Some(tx.actions.clone());
        let mut config = app.ctx.config.clone();
        for alias in ["a", "b", "c"] {
            let project = crate::config::RegisteredProject {
                path: dir.path().join(alias),
                added: "2026-12-22".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            };
            config.projects.insert(alias.to_string(), project);
        }
        app.ctx.adopt_config(config);
        // Three states at least; a summary each unless the full parse was quicker.
        let deadline = Instant::now() + Duration::from_secs(30);
        while rx.actions.len() < 3 {
            assert!(Instant::now() < deadline, "the loader did not answer");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tx.input.send(key(KeyCode::Char('q'))).unwrap();

        pump(&mut app, &mut rx, &Instant::now).await;

        assert!(app.should_quit);
        assert!(app.ctx.loads.summaries.is_empty() && app.ctx.project_states.is_empty());
        while app.ctx.project_states.len() < 3 {
            assert!(Instant::now() < deadline, "the answers were not applied");
            pump(&mut app, &mut rx, &Instant::now).await;
        }
    }

    /// The clock moves 1 ms per reading and is read once per action, so a batch is
    /// eight actions long. One `pump` is one redraw.
    #[tokio::test]
    async fn a_background_backlog_is_drained_in_time_boxed_batches() {
        let (tx, mut rx) = channels();
        for i in 1..=20 {
            tx.actions.send(note(&format!("note {i}"))).unwrap();
        }
        let clock = Clock::new(Duration::from_millis(1));
        let mut app = App::new_for_test();

        pump(&mut app, &mut rx, &|| clock.read()).await;
        assert_eq!(status(&app), Some("note 8"));
        assert_eq!(rx.actions.len(), 12);

        // A key that arrives in between goes first; no input waits after it, so the
        // batch has its full time box again.
        tx.input.send(key(KeyCode::Char('M'))).unwrap();
        let mouse = app.mouse_capture;
        pump(&mut app, &mut rx, &|| clock.read()).await;
        assert_ne!(app.mouse_capture, mouse, "the key was applied");
        assert_eq!(status(&app), Some("note 16"));

        pump(&mut app, &mut rx, &|| clock.read()).await;
        assert_eq!(status(&app), Some("note 20"));
        assert_eq!(rx.actions.len(), 0);
    }

    /// A slow clock ends the input batch after every key, and still one background
    /// action is applied per turn; waiting input then ends the background batch.
    #[tokio::test]
    async fn a_background_action_is_applied_even_under_constant_input() {
        let (tx, mut rx) = channels();
        for i in 1..=5 {
            tx.input.send(key(KeyCode::Char('j'))).unwrap();
            tx.actions.send(note(&format!("note {i}"))).unwrap();
        }
        let clock = Clock::new(BATCH_TIME);
        let mut app = App::new_for_test();

        pump(&mut app, &mut rx, &|| clock.read()).await;
        assert_eq!(rx.input.len(), 4);
        assert_eq!(status(&app), Some("note 1"));
        pump(&mut app, &mut rx, &|| clock.read()).await;
        assert_eq!(rx.input.len(), 3);
        assert_eq!(status(&app), Some("note 2"));
    }

    /// A key asks for the editor while the loop holds a background action it was woken by.
    #[test]
    fn a_held_action_is_applied_before_the_editor_opens() {
        let (tx, mut rx) = channels();
        let mut app = App::new_for_test();
        app.pending_editor = Some(("NOTES.md".into(), None));
        tx.input.send(key(KeyCode::Char('j'))).unwrap();
        let held = Some(note("held"));
        apply_queued(&mut app, &mut rx, None, held, false, &Instant::now);
        assert_eq!(status(&app), Some("held"));

        let mut app = App::new_for_test();
        tx.input.send(key(KeyCode::Char('q'))).unwrap();
        let held = Some(note("held"));
        apply_queued(&mut app, &mut rx, None, held, false, &Instant::now);
        assert!(app.should_quit);
        assert_eq!(status(&app), None, "nobody sees it any more");
    }

    fn aged_key(code: KeyCode, age: Duration) -> InputMsg {
        InputMsg::Event {
            read_at: Instant::now() - age,
            action: Box::new(Action::RawKey(KeyEvent::new(code, KeyModifiers::NONE))),
        }
    }

    /// The whole path: five stale keys and a stale Enter on the dashboard move and open
    /// nothing, one line says how many, and Ctrl-C behind them still quits.
    #[tokio::test]
    async fn keys_that_waited_out_a_stall_are_not_replayed() {
        let stall = Duration::from_secs(5);
        let (tx, mut rx) = channels();
        for _ in 0..5 {
            tx.input.send(aged_key(KeyCode::Char('j'), stall)).unwrap();
        }
        tx.input.send(aged_key(KeyCode::Char('q'), stall)).unwrap();
        let mut app = App::new_for_test();
        while !rx.input.is_empty() {
            pump(&mut app, &mut rx, &Instant::now).await;
        }
        assert!(!app.should_quit, "the stale q was replayed");
        assert_eq!(
            status(&app),
            Some("Ignored 6 inputs made while the app was busy")
        );

        tx.input
            .send(InputMsg::Event {
                read_at: Instant::now() - stall,
                action: Box::new(Action::RawKey(KeyEvent::new(
                    KeyCode::Char('c'),
                    KeyModifiers::CONTROL,
                ))),
            })
            .unwrap();
        pump(&mut app, &mut rx, &Instant::now).await;
        assert!(app.should_quit);
    }

    /// Nothing queued behind the loss is applied: the app is on its way out.
    #[tokio::test]
    async fn a_lost_terminal_ends_the_loop() {
        let (tx, mut rx) = channels();
        tx.actions.send(note("late")).unwrap();
        let lost = InputMsg::TerminalLost("gone".to_string());
        tx.input.send(lost).unwrap();
        tx.input.send(key(KeyCode::Char('q'))).unwrap();
        let mut app = App::new_for_test();
        assert_eq!(
            pump(&mut app, &mut rx, &Instant::now).await,
            PumpOutcome::TerminalLost("gone".to_string())
        );
        assert!(!app.should_quit);
        assert_eq!(status(&app), None);
    }

    /// Everything logged while `run` runs on this thread.
    async fn logged(run: impl std::future::Future<Output = ()>) -> String {
        #[derive(Clone, Default)]
        struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let sink = Sink::default();
        let writer = sink.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        run.await;
        drop(guard);
        let bytes = sink.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[tokio::test]
    async fn a_slow_update_is_reported_with_its_action_name() {
        let slow = Clock::new(SLOW + Duration::from_millis(1));
        let (tx, mut rx) = channels();
        let mut app = App::new_for_test();
        tx.input.send(key(KeyCode::Char('z'))).unwrap();
        let log = logged(async {
            pump(&mut app, &mut rx, &|| slow.read()).await;
        })
        .await;
        let lines: Vec<_> = log.lines().collect();
        assert_eq!(lines.len(), 1, "{log}");
        assert!(lines[0].contains("WARN"), "{log}");
        assert!(
            lines[0].ends_with("slow UI step: RawKey took 101 ms"),
            "{log}"
        );

        let quick = Clock::new(SLOW);
        tx.actions.send(note("private text")).unwrap();
        let log = logged(async {
            pump(&mut app, &mut rx, &|| quick.read()).await;
        })
        .await;
        assert_eq!(log, "", "100 ms is not slow");
    }

    /// `/` opens the dashboard search. What was typed into it during a stall is kept,
    /// and the Enter behind it is not acted on.
    #[tokio::test]
    async fn text_typed_during_a_stall_stays_in_the_field() {
        let stall = Duration::from_secs(5);
        let (tx, mut rx) = channels();
        let mut app = App::new_for_test();
        tx.input.send(key(KeyCode::Char('/'))).unwrap();
        pump(&mut app, &mut rx, &Instant::now).await;
        assert!(app.captures_text());

        for code in [KeyCode::Char('a'), KeyCode::Char('b'), KeyCode::Enter] {
            tx.input.send(aged_key(code, stall)).unwrap();
        }
        while !rx.input.is_empty() {
            pump(&mut app, &mut rx, &Instant::now).await;
        }
        assert_eq!(app.ctx.filter_text, "ab");
        assert!(
            app.captures_text(),
            "the stale Enter did not close the field"
        );
        assert_eq!(
            status(&app),
            Some("Ignored 1 input made while the app was busy")
        );
    }

    /// The channel has one slot, and a `pump` takes at most the one tick in it, also
    /// while other work is queued.
    #[tokio::test]
    async fn ticks_do_not_pile_up() {
        let (tx, mut rx) = channels();
        for _ in 0..40 {
            let _ = tx.ticks.try_send(());
        }
        tx.actions.send(note("work")).unwrap();
        let mut app = App::new_for_test();

        assert_eq!(
            pump(&mut app, &mut rx, &Instant::now).await,
            PumpOutcome::Action
        );
        assert_eq!(status(&app), Some("work"));
        assert!(rx.ticks.is_empty(), "the tick was served beside the work");
        assert_eq!(app.session_poll_counter, 1, "forty ticks became one");
        assert_eq!(
            pump(&mut app, &mut rx, &Instant::now).await,
            PumpOutcome::RedrawTick
        );
    }

    #[tokio::test]
    async fn the_answers_of_landings_are_told_until_the_last_has_ended() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let done = |message: &str| Action::OneoffCommandDone {
            alias: "a".to_owned(),
            message: message.to_owned(),
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(done("before")).unwrap();
        tx.send(note("not an answer")).unwrap();
        // The landing ends, with its answer, right after it was seen running.
        let asked = AtomicUsize::new(0);
        let running = || {
            if asked.fetch_add(1, Ordering::SeqCst) > 0 {
                return false;
            }
            tx.send(done("landed\u{1b}[2J")).unwrap();
            true
        };
        let mut told = Vec::new();
        let answers = answers_of_landings(&mut rx, running, |line| told.push(line.to_owned()));
        tokio::time::timeout(Duration::from_secs(20), answers)
            .await
            .unwrap();
        assert_eq!(told[0], "a: before");
        assert!(told[1].starts_with("a: landed"), "{told:?}");
        assert!(!told[1].contains('\u{1b}'), "{told:?}");
        assert_eq!(told.len(), 2, "{told:?}");
    }
}
