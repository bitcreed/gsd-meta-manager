//! The one way to hand work off the UI thread.
//!
//! The UI thread applies messages, handles keys and draws. While it waits for a disk, a
//! lock or a child process it does none of that and the app looks frozen. So a handler
//! that needs such work passes it to [`AppContext::run_in_background`]: the closure does
//! the I/O elsewhere and returns an [`Effect`], a second closure that the UI thread
//! applies when the answer arrives.
//!
//! ```ignore
//! const SHOW_NOTE: Job = Job::read("show note");
//! ctx.run_in_background(SHOW_NOTE, move || {
//!     let text = std::fs::read_to_string(&path);          // off the UI thread
//!     Box::new(move |ctx| match text {                    // on the UI thread
//!         Ok(text) => { ctx.note = text; ScreenAction::None }
//!         Err(e) => ScreenAction::SetStatusMessage(e.to_string()),
//!     })
//! })
//! ```
//!
//! # Two lanes
//!
//! * **Reads** run in parallel on tokio's blocking pool.
//! * **Writes** the user asked for (registry, queue, settings) run one after another, in
//!   the order he made them, on one thread. At quit [`Background::finish_writes`] lets
//!   that thread finish.
//!
//! # Late answers
//!
//! The user goes on while the work runs. An effect must check that what it changes is
//! still what is shown: a cache keyed by project may always be filled, the visible tab
//! may not be switched. What an effect returns is filtered: once a screen was opened or
//! closed since the request, its [`ScreenAction`] no longer opens or closes another one
//! ([`Done::apply`]).
//!
//! # Without an event channel
//!
//! No [`AppContext::event_tx`] or no tokio runtime means a unit test: the work and its
//! effect then run at once and the result is returned to the caller.

use crate::action::Action;
use crate::ui::screens::{AppContext, ScreenAction};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

/// What the answer does on the UI thread.
pub type Effect = Box<dyn FnOnce(&mut AppContext) -> ScreenAction + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    Read,
    Write,
}

/// A kind of background work.
#[derive(Debug, Clone, Copy)]
pub struct Job {
    /// Fixed text, because it is written to the log. Also what an answer to a panic
    /// calls the job.
    name: &'static str,
    lane: Lane,
    /// What a second request says while one of this kind is running. `None` lets them
    /// run side by side.
    busy: Option<&'static str>,
}

impl Job {
    /// Work that changes nothing the app depends on; runs beside other work.
    pub const fn read(name: &'static str) -> Job {
        Job {
            name,
            lane: Lane::Read,
            busy: None,
        }
    }

    /// A write the user asked for; runs after every earlier one.
    pub const fn write(name: &'static str) -> Job {
        Job {
            name,
            lane: Lane::Write,
            busy: None,
        }
    }

    /// Refuse a second request while one is running and show `busy` instead.
    pub const fn one_at_a_time(self, busy: &'static str) -> Job {
        Job {
            busy: Some(busy),
            ..self
        }
    }
}

/// The work under way, and the write lane. One per [`AppContext`].
#[derive(Default)]
pub struct Background {
    running: HashMap<&'static str, usize>,
    writes: Option<WriteLane>,
    /// Moves whenever a screen is opened or closed.
    screen_changes: u64,
}

struct WriteLane {
    jobs: mpsc::Sender<Box<dyn FnOnce() + Send>>,
    /// Never gets a message: it closes when the thread ends.
    ended: mpsc::Receiver<()>,
}

impl WriteLane {
    fn start() -> std::io::Result<WriteLane> {
        let (jobs, queue) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let (at_end, ended) = mpsc::channel();
        std::thread::Builder::new()
            .name("gsdmm-writes".to_string())
            .spawn(move || {
                let _at_end: mpsc::Sender<()> = at_end;
                for job in queue {
                    job();
                }
            })?;
        Ok(WriteLane { jobs, ended })
    }
}

impl Background {
    /// Whether a job of this kind has not answered yet.
    pub fn is_running(&self, job: Job) -> bool {
        self.running.contains_key(job.name)
    }

    /// A screen was opened or closed.
    pub fn screens_changed(&mut self) {
        self.screen_changes += 1;
    }

    /// How many times a screen was opened or closed so far. An effect that writes to a
    /// field of one screen compares it with the count at the request.
    pub fn screen_changes(&self) -> u64 {
        self.screen_changes
    }

    /// Wait until every write is done, at most `limit`. `false` when some were not.
    /// Their effects are not applied. For the way out of the app.
    pub fn finish_writes(&mut self, limit: Duration) -> bool {
        let Some(WriteLane { jobs, ended }) = self.writes.take() else {
            return true;
        };
        drop(jobs);
        ended.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Disconnected)
    }

    fn on_write_lane(&mut self, job: Box<dyn FnOnce() + Send>) {
        if self.writes.is_none() {
            match WriteLane::start() {
                Ok(lane) => self.writes = Some(lane),
                Err(e) => tracing::warn!("no thread for writes, writing here: {e}"),
            }
        }
        match &self.writes {
            Some(lane) => {
                if let Err(mpsc::SendError(job)) = lane.jobs.send(job) {
                    job();
                }
            }
            None => job(),
        }
    }
}

/// An answer on its way to the UI thread, inside [`Action::BackgroundDone`].
///
/// `Action` is `Clone` and an effect can only run once, so the clones share one cell.
#[derive(Clone)]
pub struct Done {
    name: &'static str,
    screen_changes: u64,
    effect: Arc<Mutex<Option<Effect>>>,
}

/// Only the name: an effect holds file contents and paths.
impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

impl Done {
    /// The fixed name of the job.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Run the effect and return what the app still has to do. When a screen was opened
    /// or closed since the request, that no longer includes opening, closing or leaving
    /// for the editor: it was meant for another screen.
    pub fn apply(self, ctx: &mut AppContext) -> ScreenAction {
        if let Some(count) = ctx.background.running.get_mut(self.name) {
            *count -= 1;
            if *count == 0 {
                ctx.background.running.remove(self.name);
            }
        }
        let effect = self
            .effect
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(effect) = effect else {
            return ScreenAction::None;
        };
        let action = effect(ctx);
        let late = self.screen_changes != ctx.background.screen_changes;
        match action {
            ScreenAction::Push(_)
            | ScreenAction::Replace(_)
            | ScreenAction::Pop
            | ScreenAction::Quit
            | ScreenAction::SuspendAndEdit(..)
                if late =>
            {
                ScreenAction::None
            }
            action => action,
        }
    }
}

impl AppContext {
    /// Do `work` off the UI thread and apply the effect it returns when it is done.
    ///
    /// The result is for the caller to return: normally [`ScreenAction::None`], the
    /// job's own message when it is already running, and the effect's result when there
    /// is no event channel (see the module text).
    #[must_use = "a refused job answers with a status, and without an event channel this is the result"]
    pub fn run_in_background(
        &mut self,
        job: Job,
        work: impl FnOnce() -> Effect + Send + 'static,
    ) -> ScreenAction {
        let name = job.name;
        let guarded = move || {
            catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
                // The panic hook has logged where.
                Box::new(move |_: &mut AppContext| {
                    ScreenAction::SetStatusMessage(format!(
                        "Internal error in \"{name}\", see the log"
                    ))
                })
            })
        };
        let runtime = tokio::runtime::Handle::try_current();
        let (Some(tx), Ok(runtime)) = (self.event_tx.clone(), runtime) else {
            return guarded()(self);
        };
        if let Some(busy) = job.busy.filter(|_| self.background.is_running(job)) {
            return ScreenAction::SetStatusMessage(busy.to_string());
        }
        *self.background.running.entry(name).or_default() += 1;
        let screen_changes = self.background.screen_changes;
        let run = move || {
            let _ = tx.send(Action::BackgroundDone(Done {
                name,
                screen_changes,
                effect: Arc::new(Mutex::new(Some(guarded()))),
            }));
        };
        match job.lane {
            Lane::Read => drop(runtime.spawn_blocking(run)),
            Lane::Write => self.background.on_write_lane(Box::new(run)),
        }
        ScreenAction::None
    }
}

/// For tests of handlers that hand work off: an event channel whose answers can be
/// waited for and applied.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    /// Give `ctx` an event channel, so that its jobs really run in the background.
    /// Needs a tokio runtime around it.
    pub(crate) fn connect(ctx: &mut AppContext) -> UnboundedReceiver<Action> {
        let (tx, rx) = unbounded_channel();
        ctx.event_tx = Some(tx);
        rx
    }

    /// The next answer of a background job; other actions are skipped.
    pub(crate) async fn next_done(rx: &mut UnboundedReceiver<Action>) -> Done {
        let wait = async {
            loop {
                match rx.recv().await.expect("the event channel closed") {
                    Action::BackgroundDone(done) => return done,
                    _ => continue,
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .expect("no background job answered within 20 s")
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{connect, next_done};
    use super::*;
    use crate::app::App;
    use std::time::Instant;

    const READ: Job = Job::read("test read");
    const WRITE: Job = Job::write("test write");
    const ONCE: Job = Job::read("test once").one_at_a_time("Still at it");

    fn new_ctx() -> AppContext {
        App::new_for_test().ctx
    }

    fn says(text: &str) -> Effect {
        let text = text.to_string();
        Box::new(move |_| ScreenAction::SetStatusMessage(text))
    }

    fn status(action: &ScreenAction) -> Option<&str> {
        match action {
            ScreenAction::SetStatusMessage(text) => Some(text),
            _ => None,
        }
    }

    #[test]
    fn without_an_event_channel_the_work_runs_inline() {
        let mut ctx = new_ctx();
        let action = ctx.run_in_background(READ, || says("done"));
        assert_eq!(status(&action), Some("done"));
        assert!(!ctx.background.is_running(READ));
    }

    /// The work cannot end before the test lets it, so a caller that waited for it would
    /// hang here.
    #[tokio::test]
    async fn with_a_channel_the_caller_returns_before_the_work_runs() {
        for job in [READ, WRITE] {
            let mut ctx = new_ctx();
            let mut rx = connect(&mut ctx);
            let (open, gate) = mpsc::channel::<()>();
            let action = ctx.run_in_background(job, move || {
                gate.recv().unwrap();
                says("done")
            });
            assert!(matches!(action, ScreenAction::None));
            assert!(ctx.background.is_running(job));
            assert!(rx.try_recv().is_err());

            open.send(()).unwrap();
            let action = next_done(&mut rx).await.apply(&mut ctx);
            assert_eq!(status(&action), Some("done"));
            assert!(!ctx.background.is_running(job));
        }
    }

    #[tokio::test]
    async fn writes_run_in_the_order_they_were_made() {
        let mut ctx = new_ctx();
        let mut rx = connect(&mut ctx);
        let order = Arc::new(Mutex::new(Vec::new()));
        for n in 0..20 {
            let order = order.clone();
            let _ = ctx.run_in_background(WRITE, move || {
                // The first ones are the slowest.
                std::thread::sleep(Duration::from_millis(20 - n));
                order.lock().unwrap().push(n);
                says("written")
            });
        }
        for _ in 0..20 {
            next_done(&mut rx).await.apply(&mut ctx);
        }
        assert_eq!(*order.lock().unwrap(), (0..20).collect::<Vec<_>>());
        assert!(!ctx.background.is_running(WRITE));
    }

    #[tokio::test]
    async fn a_second_job_of_a_kind_that_is_in_flight_is_refused() {
        let mut ctx = new_ctx();
        let mut rx = connect(&mut ctx);
        let (open, gate) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(ONCE, move || {
            gate.recv().unwrap();
            says("first")
        });
        let action = ctx.run_in_background(ONCE, || panic!("ran twice"));
        assert_eq!(status(&action), Some("Still at it"));

        open.send(()).unwrap();
        next_done(&mut rx).await.apply(&mut ctx);
        let action = ctx.run_in_background(ONCE, || says("again"));
        assert!(matches!(action, ScreenAction::None), "accepted again");
        let action = next_done(&mut rx).await.apply(&mut ctx);
        assert_eq!(status(&action), Some("again"));
    }

    #[tokio::test]
    async fn a_panicking_job_still_answers_and_clears_its_flag() {
        for job in [ONCE, WRITE] {
            let mut ctx = new_ctx();
            let mut rx = connect(&mut ctx);
            let _ = ctx.run_in_background(job, || panic!("a panic this test wants"));
            let action = next_done(&mut rx).await.apply(&mut ctx);
            let text = status(&action).unwrap();
            assert!(text.starts_with("Internal error in \"test "), "{text}");
            assert!(!ctx.background.is_running(job));

            // The lane is still alive.
            let _ = ctx.run_in_background(job, || says("next"));
            let action = next_done(&mut rx).await.apply(&mut ctx);
            assert_eq!(status(&action), Some("next"));
        }
    }

    /// Asked for on the dashboard; by the time it answers the help screen is open.
    #[tokio::test]
    async fn a_late_answer_does_not_open_a_screen_over_another_one() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let opens_help = || -> Effect {
            Box::new(|ctx| {
                ctx.status_message = Some(("applied".to_string(), Instant::now()));
                ScreenAction::Push(Box::new(crate::ui::screens::help::HelpScreen::new()))
            })
        };
        for late in [false, true] {
            let mut app = App::new_for_test();
            let mut rx = connect(&mut app.ctx);
            let _ = app.ctx.run_in_background(READ, opens_help);
            if late {
                let key = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE);
                app.update(Action::RawKey(key));
            }
            let open = app.screen_stack.len();
            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
            let opened = app.screen_stack.len() - open;
            assert_eq!(opened, usize::from(!late), "late: {late}");
            let shown = app
                .ctx
                .status_message
                .as_ref()
                .map(|(text, _)| text.as_str());
            assert_eq!(shown, Some("applied"), "the rest of the answer counts");
        }
    }

    #[tokio::test]
    async fn quitting_waits_for_pending_writes_up_to_the_limit() {
        let mut ctx = new_ctx();
        let _rx = connect(&mut ctx);
        let written = Arc::new(Mutex::new(0));
        for _ in 0..3 {
            let written = written.clone();
            let _ = ctx.run_in_background(WRITE, move || {
                std::thread::sleep(Duration::from_millis(30));
                *written.lock().unwrap() += 1;
                says("written")
            });
        }
        assert!(ctx.background.finish_writes(Duration::from_secs(20)));
        assert_eq!(*written.lock().unwrap(), 3);

        let (_open, gate) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(WRITE, move || {
            let _ = gate.recv();
            says("never")
        });
        let started = Instant::now();
        assert!(!ctx.background.finish_writes(Duration::from_millis(50)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_answer_shows_only_its_name() {
        let done = Done {
            name: "test read",
            screen_changes: 0,
            effect: Arc::new(Mutex::new(Some(says("private")))),
        };
        assert_eq!(format!("{done:?}"), "test read");
        assert_eq!(Action::BackgroundDone(done).name(), "test read");
    }
}
