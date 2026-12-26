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
//! # Where a job runs, and what the end of the app waits for
//!
//! Quitting must be instant, and it must not lose what the user asked for. So every kind
//! of job says what it is:
//!
//! * [`Job::read`] only looks. It has a thread of its own ([`spawn_detached`]) and ends
//!   with the process.
//! * [`Job::act`] does something outside the app: it opens a session, starts a program.
//!   It runs on tokio's blocking pool, and the runtime waits for the pool. So it needs a
//!   time limit.
//! * [`Job::write`] changes the registry, a queue or a settings file. Writes run one after
//!   another, in the order the user made them, on one thread. Every way out of the app
//!   waits for them ([`PendingWrites`]), also the one with a limit ([`exit_after`]).
//! * [`Job::read_in_order`] only looks, but takes its turn among the writes, so it sees
//!   what they wrote. The end of the app does not wait for it.
//!
//! # Late answers
//!
//! The user goes on while the work runs, and the keys he types meanwhile are meant for
//! what he sees. So an answer opens a question or does something only while he is still
//! where he asked: the same screen, tab, project and row, and no text field open
//! ([`Place`]). A screen says where he is through [`Screen::spot`].
//!
//! * A job whose answer opens or does something gets [`Job::answers_in_place`]. The status
//!   line says what it waits for. An answer that comes too late is not applied at all, and
//!   the status line says so.
//! * Any other answer is applied wherever the user is: a cache keyed by project may always
//!   be filled, and the outcome of a write has to be said. A part of it that needs the user
//!   to be there asks [`Background::answer_is_late`]. What a late one returns is still
//!   filtered: it opens, closes and starts nothing ([`Done::apply`]).
//!
//! The test `late_answer_guard` lists every request with what its answer does.
//!
//! [`Screen::spot`]: crate::ui::screens::Screen::spot
//!
//! # Without an event channel
//!
//! No [`AppContext::event_tx`] or no tokio runtime means a unit test: the work and its
//! effect then run at once and the result is returned to the caller.

use crate::action::Action;
use crate::ui::screens::{AppContext, ScreenAction};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// What the answer does on the UI thread.
pub type Effect = Box<dyn FnOnce(&mut AppContext) -> ScreenAction + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Act,
    Write,
    ReadInOrder,
}

/// A kind of background work.
#[derive(Debug, Clone, Copy)]
pub struct Job {
    /// Fixed text, because it is written to the log. Also what an answer to a panic
    /// calls the job.
    name: &'static str,
    kind: Kind,
    /// What a second request says while one of this kind is running. `None` lets them
    /// run side by side.
    busy: Option<&'static str>,
    /// What the user waits for, when the answer counts only where he asked for it.
    waiting: Option<&'static str>,
}

/// What the status line says when an answer came too late, after what was waited for.
const MOVED_ON: &str = ": you moved on, nothing was done";

/// The cells the status line has beside the tabs of a project at 80 columns.
const STATUS_CELLS: usize = 62;

impl Job {
    const fn new(name: &'static str, kind: Kind) -> Job {
        Job {
            name,
            kind,
            busy: None,
            waiting: None,
        }
    }

    /// Work that changes nothing; runs beside other work and ends with the app.
    pub const fn read(name: &'static str) -> Job {
        Job::new(name, Kind::Read)
    }

    /// Work that does something outside the app; runs beside other work. The end of the
    /// app waits for it, so it must have a time limit.
    pub const fn act(name: &'static str) -> Job {
        Job::new(name, Kind::Act)
    }

    /// A write the user asked for; runs after every earlier one, and before the app ends.
    pub const fn write(name: &'static str) -> Job {
        Job::new(name, Kind::Write)
    }

    /// Work that changes nothing but has to see every write asked for before it.
    pub const fn read_in_order(name: &'static str) -> Job {
        Job::new(name, Kind::ReadInOrder)
    }

    /// Refuse a second request while one is running and show `busy` instead.
    pub const fn one_at_a_time(self, busy: &'static str) -> Job {
        Job {
            busy: Some(busy),
            ..self
        }
    }

    /// Apply the answer only while the user is where he asked for it (see "Late answers" in
    /// the module text). `waiting` is what the app is doing, without punctuation:
    /// `Looking at the projects`.
    pub const fn answers_in_place(self, waiting: &'static str) -> Job {
        assert!(waiting.len() + MOVED_ON.len() <= STATUS_CELLS);
        Job {
            waiting: Some(waiting),
            ..self
        }
    }
}

/// The name prefix of every detached thread the TUI starts.
pub const BACKGROUND_THREAD_PREFIX: &str = "gsd-bg-";

/// Start `task` on a thread that ends with the process, for work that only reads: the
/// tokio runtime waits on exit for every blocking task that has started, and `q` must not
/// wait for a disk or a scan.
///
/// `false` when no thread could be started. A flag that waits for an answer of the task
/// must then not be set.
#[must_use = "without a thread the task never answers"]
pub fn spawn_detached(name: &str, task: impl FnOnce() + Send + 'static) -> bool {
    let spawned = std::thread::Builder::new()
        .name(format!("{BACKGROUND_THREAD_PREFIX}{name}"))
        .spawn(task);
    if let Err(e) = &spawned {
        tracing::error!(thread = name, error = %e, "could not start a thread");
    }
    spawned.is_ok()
}

/// How many writes were asked for and are not done.
#[derive(Clone, Default)]
pub struct PendingWrites(Arc<(Mutex<usize>, Condvar)>);

impl PendingWrites {
    fn count(&self) -> MutexGuard<'_, usize> {
        self.0 .0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self) -> PendingWrite {
        *self.count() += 1;
        PendingWrite(self.clone())
    }

    /// Wait until every write is done. There is no limit: each one has its own or is plain
    /// file work.
    pub fn wait(&self) {
        let done = self.0 .1.wait_while(self.count(), |count| *count > 0);
        drop(done.unwrap_or_else(PoisonError::into_inner));
    }

    /// Wait when the returned guard is dropped, whichever way that happens.
    pub fn wait_on_drop(&self) -> impl Drop {
        struct Wait(PendingWrites);
        impl Drop for Wait {
            fn drop(&mut self) {
                self.0.wait();
            }
        }
        Wait(self.clone())
    }
}

/// One write that is not done, until it is dropped.
struct PendingWrite(PendingWrites);

impl Drop for PendingWrite {
    fn drop(&mut self) {
        *self.0.count() -= 1;
        self.0 .0 .1.notify_all();
    }
}

/// End the process with `exit` after `limit`, but never in the middle of a write.
pub fn exit_after(limit: Duration, writes: &PendingWrites, exit: impl FnOnce()) {
    std::thread::sleep(limit);
    writes.wait();
    exit();
}

/// Where the user is: which screen is on top, what is selected on it, and whether a text
/// field is open. It is only compared. It holds text of a project, so it has no `Debug` and
/// is never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    /// How many times a screen was opened or closed. A screen that was closed and opened
    /// again is another one.
    screens: u64,
    spot: Spot,
    text_field: bool,
}

/// What is selected on the top screen.
#[derive(Clone, PartialEq, Eq)]
pub enum Spot {
    /// What the screen says about itself.
    Named(String),
    /// The screen says nothing. Then every key and click counts as having moved on, and
    /// this is how many there were.
    Inputs(u64),
}

/// A request that has not answered.
struct Request {
    id: u64,
    waiting: Option<&'static str>,
    /// Where the user asked. Empty until the next message: only then is everything done that
    /// the key with the request does.
    place: Option<Place>,
}

/// The status line while an answer is awaited.
fn waiting_line(waiting: &str) -> String {
    format!("{waiting}...")
}

/// The work under way, and the write lane. One per [`AppContext`].
#[derive(Default)]
pub struct Background {
    running: HashMap<&'static str, usize>,
    /// In the order they were made.
    requests: Vec<Request>,
    last_request: u64,
    /// Where the user is now.
    here: Option<Place>,
    /// The answer that is being applied is late.
    late: bool,
    lane: Option<mpsc::Sender<LaneJob>>,
    writes: PendingWrites,
    /// Moves whenever a screen is opened or closed.
    screen_changes: u64,
}

type LaneJob = Box<dyn FnOnce() + Send>;

/// The thread that writes. It ends when the sender is gone and the queue is empty.
fn start_lane() -> std::io::Result<mpsc::Sender<LaneJob>> {
    let (jobs, queue) = mpsc::channel::<LaneJob>();
    std::thread::Builder::new()
        .name("gsdmm-writes".to_string())
        .spawn(move || {
            for job in queue {
                job();
            }
        })?;
    Ok(jobs)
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

    /// How many times a screen was opened or closed so far. An effect that fills a text
    /// field compares it with the count at the request, beside the text of the field.
    pub fn screen_changes(&self) -> u64 {
        self.screen_changes
    }

    /// Whether an answer is awaited, so that it matters where the user is.
    pub fn is_awaiting(&self) -> bool {
        !self.requests.is_empty()
    }

    /// The user is at `spot` of the top screen. Told before every message, so a request
    /// that has no place yet was made by the message before and gets this one.
    pub fn user_is_at(&mut self, spot: Spot, text_field: bool) {
        let here = Place {
            screens: self.screen_changes,
            spot,
            text_field,
        };
        for request in &mut self.requests {
            request.place.get_or_insert_with(|| here.clone());
        }
        self.here = Some(here);
    }

    /// The status line of the newest request the user waits for.
    pub fn waiting(&self) -> Option<String> {
        let mut newest = self.requests.iter().rev();
        newest.find_map(|request| request.waiting).map(waiting_line)
    }

    /// Whether the answer whose effect runs now came after the user had moved on.
    pub fn answer_is_late(&self) -> bool {
        self.late
    }

    /// The writes that are not done, for whoever ends the app. Their effects are not
    /// applied then.
    pub fn writes(&self) -> PendingWrites {
        self.writes.clone()
    }

    fn in_lane(&mut self, job: LaneJob) {
        if self.lane.is_none() {
            match start_lane() {
                Ok(lane) => self.lane = Some(lane),
                Err(e) => tracing::warn!("no thread for writes, writing here: {e}"),
            }
        }
        match &self.lane {
            Some(lane) => {
                if let Err(mpsc::SendError(job)) = lane.send(job) {
                    job();
                }
            }
            None => job(),
        }
    }

    /// A job of this kind has answered, or never will.
    fn ended(&mut self, name: &'static str) {
        if let Some(count) = self.running.get_mut(name) {
            *count -= 1;
            if *count == 0 {
                self.running.remove(name);
            }
        }
    }
}

/// An answer on its way to the UI thread, inside [`Action::BackgroundDone`].
///
/// `Action` is `Clone` and an effect can only run once, so the clones share one cell.
#[derive(Clone)]
pub struct Done {
    name: &'static str,
    /// The [`Request`] it answers.
    request: u64,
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

    /// Run the effect and return what the app still has to do. When the user is no longer
    /// where he asked, the effect of a job that [answers in place](Job::answers_in_place)
    /// does not run, and what another one returns is reduced to a status line: anything else
    /// was meant for where he was.
    pub fn apply(self, ctx: &mut AppContext) -> ScreenAction {
        let background = &mut ctx.background;
        background.ended(self.name);
        let requests = &mut background.requests;
        let at = requests.iter().position(|made| made.id == self.request);
        let request = at.map(|at| requests.remove(at));
        let effect = self
            .effect
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (Some(effect), Some(request)) = (effect, request) else {
            return ScreenAction::None;
        };
        let moved = request.place.is_some() && request.place != background.here;
        let typing = background.here.as_ref().is_some_and(|at| at.text_field);
        let late = moved || (request.waiting.is_some() && typing);
        if let Some(waiting) = request.waiting {
            ctx.stop_saying(&waiting_line(waiting));
            if late {
                return ScreenAction::SetStatusMessage(format!("{waiting}{MOVED_ON}"));
            }
        }
        ctx.background.late = late;
        let action = effect(ctx);
        ctx.background.late = false;
        // Without a wildcard, so that a new action does not compile until it is sorted.
        match action {
            action @ (ScreenAction::None | ScreenAction::SetStatusMessage(_)) => action,
            action @ (ScreenAction::Push(_)
            | ScreenAction::Replace(_)
            | ScreenAction::Pop
            | ScreenAction::Quit
            | ScreenAction::SuspendAndEdit(..)
            | ScreenAction::DispatchAction(_)
            | ScreenAction::ToggleMouseCapture
            | ScreenAction::WriteOsc52(_)) => {
                if late {
                    ScreenAction::None
                } else {
                    action
                }
            }
        }
    }
}

impl AppContext {
    /// Remove `line` from the status line, unless something else was said since.
    pub(crate) fn stop_saying(&mut self, line: &str) {
        if self
            .status_message
            .as_ref()
            .is_some_and(|(text, _)| text == line)
        {
            self.status_message = None;
            self.needs_redraw = true;
        }
    }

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
        self.background.last_request += 1;
        let request = self.background.last_request;
        self.background.requests.push(Request {
            id: request,
            waiting: job.waiting,
            place: None,
        });
        let run = move || {
            let _ = tx.send(Action::BackgroundDone(Done {
                name,
                request,
                effect: Arc::new(Mutex::new(Some(guarded()))),
            }));
        };
        match job.kind {
            Kind::Read => {
                if !spawn_detached("read", run) {
                    self.background.ended(name);
                    self.background.requests.pop();
                    let text = format!("Could not start \"{name}\", see the log");
                    return ScreenAction::SetStatusMessage(text);
                }
            }
            Kind::Act => drop(runtime.spawn_blocking(run)),
            Kind::Write => {
                let pending = self.background.writes.add();
                self.background.in_lane(Box::new(move || {
                    run();
                    drop(pending);
                }));
            }
            Kind::ReadInOrder => self.background.in_lane(Box::new(run)),
        }
        if let Some(waiting) = job.waiting {
            self.status_message = Some((waiting_line(waiting), Instant::now()));
            self.needs_redraw = true;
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

    const READ: Job = Job::read("test read");
    const WRITE: Job = Job::write("test write");
    const ACT: Job = Job::act("test act");
    const IN_ORDER: Job = Job::read_in_order("test read in order");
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
        for job in [READ, ACT, WRITE, IN_ORDER] {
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
        for job in [ONCE, ACT, WRITE] {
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

    /// The dashboard, a job of each kind, and what the user did before it answered.
    #[tokio::test]
    async fn an_answer_in_place_is_not_applied_anywhere_else() {
        let dashboard = || Spot::Named("the first row".to_string());
        let other = || Spot::Named("the second row".to_string());
        let screen = |ctx: &mut AppContext| ctx.background.screens_changed();
        let nothing = |_: &mut AppContext| {};
        type Change = fn(&mut AppContext);
        let places: [(&str, Change, Spot, bool, bool); 5] = [
            ("the same place", nothing, dashboard(), false, true),
            ("another row", nothing, other(), false, false),
            ("another screen", screen, dashboard(), false, false),
            ("a text field", nothing, dashboard(), true, false),
            (
                "a key on a silent screen",
                nothing,
                Spot::Inputs(1),
                false,
                false,
            ),
        ];
        for job in [READ, ACT, WRITE, IN_ORDER] {
            for (place, change, spot, typing, applied) in &places {
                let mut ctx = new_ctx();
                let mut rx = connect(&mut ctx);
                let _ = ctx.run_in_background(job.answers_in_place("Looking"), || {
                    Box::new(|ctx| {
                        ctx.error_message = Some("applied".to_string());
                        ScreenAction::Pop
                    })
                });
                let said = |ctx: &AppContext| ctx.status_message.as_ref().map(|s| s.0.clone());
                assert_eq!(said(&ctx).as_deref(), Some("Looking..."));
                assert_eq!(ctx.background.waiting().as_deref(), Some("Looking..."));
                assert!(ctx.background.is_awaiting());
                ctx.background.user_is_at(dashboard(), false);
                change(&mut ctx);
                ctx.background.user_is_at(spot.clone(), *typing);

                let action = next_done(&mut rx).await.apply(&mut ctx);
                assert_eq!(matches!(action, ScreenAction::Pop), *applied, "{place}");
                assert_eq!(ctx.error_message.is_some(), *applied, "{place}");
                let late = "Looking: you moved on, nothing was done";
                assert_eq!(status(&action), (!applied).then_some(late), "{place}");
                assert_eq!(said(&ctx), None, "the waiting line is gone: {place}");
                assert!(!ctx.background.is_awaiting(), "{place}");
                assert!(!ctx.background.is_running(job), "{place}");
            }
        }
    }

    /// A field that was open when the job was asked for says nothing about where the user
    /// is, but a question would still be answered by what he types.
    #[tokio::test]
    async fn a_question_never_opens_over_a_text_field() {
        for (job, applied) in [(READ, true), (READ.answers_in_place("Looking"), false)] {
            let mut ctx = new_ctx();
            let mut rx = connect(&mut ctx);
            let _ = ctx.run_in_background(job, || Box::new(|_| ScreenAction::Pop));
            for _ in 0..2 {
                ctx.background.user_is_at(Spot::Inputs(0), true);
            }
            let action = next_done(&mut rx).await.apply(&mut ctx);
            assert_eq!(matches!(action, ScreenAction::Pop), applied);
        }
    }

    /// Something else on the status line stays, and a job that is refused leaves neither a
    /// line nor a request behind.
    #[tokio::test]
    async fn the_waiting_line_belongs_to_the_job_that_runs() {
        const ASK: Job = ONCE.answers_in_place("Looking");
        let mut ctx = new_ctx();
        let mut rx = connect(&mut ctx);
        let _ = ctx.run_in_background(ASK, || says("done"));
        ctx.status_message = Some(("something else".to_string(), Instant::now()));
        let action = ctx.run_in_background(ASK, || says("twice"));
        assert_eq!(status(&action), Some("Still at it"));
        next_done(&mut rx).await.apply(&mut ctx);
        let line = ctx.status_message.as_ref().map(|(text, _)| text.as_str());
        assert_eq!(line, Some("something else"));
        assert!(!ctx.background.is_awaiting());
    }

    /// Runs `wait` on a thread; the receiver hears when it is over.
    fn waiting(wait: impl FnOnce() + Send + 'static) -> mpsc::Receiver<()> {
        let (over, heard) = mpsc::channel();
        std::thread::spawn(move || {
            wait();
            let _ = over.send(());
        });
        heard
    }

    const LONG: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn quitting_waits_for_every_queued_write() {
        let mut ctx = new_ctx();
        let _rx = connect(&mut ctx);
        let written = Arc::new(Mutex::new(Vec::new()));
        let (open, gate) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(WRITE, move || {
            gate.recv().unwrap();
            says("first")
        });
        for n in 0..3 {
            let written = written.clone();
            let _ = ctx.run_in_background(WRITE, move || {
                written.lock().unwrap().push(n);
                says("written")
            });
        }
        let writes = ctx.background.writes();
        // Quitting drops everything else.
        drop(ctx);
        let quit = waiting(move || drop(writes.wait_on_drop()));
        let early = quit.recv_timeout(Duration::from_millis(100));
        assert!(early.is_err(), "it did not wait");
        open.send(()).unwrap();
        quit.recv_timeout(LONG).expect("the writes are done");
        assert_eq!(*written.lock().unwrap(), [0, 1, 2]);
    }

    #[tokio::test]
    async fn quitting_does_not_wait_for_what_only_reads() {
        let mut ctx = new_ctx();
        let _rx = connect(&mut ctx);
        let mut gates = Vec::new();
        for job in [READ, IN_ORDER] {
            let (open, gate) = mpsc::channel::<()>();
            gates.push(open);
            let _ = ctx.run_in_background(job, move || {
                let _ = gate.recv();
                says("read")
            });
        }
        let writes = ctx.background.writes();
        waiting(move || writes.wait())
            .recv_timeout(LONG)
            .expect("nothing is being written");
    }

    /// A write that waits behind a read in the lane is still waited for, and one that
    /// panics counts as done.
    #[tokio::test]
    async fn a_write_is_waited_for_wherever_it_is_and_however_it_ends() {
        let mut ctx = new_ctx();
        let _rx = connect(&mut ctx);
        let (open, gate) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(IN_ORDER, move || {
            let _ = gate.recv();
            says("read")
        });
        let _ = ctx.run_in_background(WRITE, || panic!("a panic this test wants"));
        let writes = ctx.background.writes();
        let quit = waiting(move || writes.wait());
        assert!(quit.recv_timeout(Duration::from_millis(100)).is_err());
        open.send(()).unwrap();
        quit.recv_timeout(LONG).expect("the lane is empty");
    }

    /// The terminal is gone and the time is up.
    #[tokio::test]
    async fn the_exit_with_a_limit_lets_a_running_write_finish() {
        let mut ctx = new_ctx();
        let _rx = connect(&mut ctx);
        let (_never, forever) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(READ, move || {
            let _ = forever.recv();
            says("read")
        });
        let exit = |writes: PendingWrites| {
            let (exited, heard) = mpsc::channel();
            std::thread::spawn(move || {
                exit_after(Duration::from_millis(1), &writes, || {
                    exited.send(()).unwrap()
                })
            });
            heard
        };
        exit(ctx.background.writes())
            .recv_timeout(LONG)
            .expect("a read does not hold it");

        let (open, gate) = mpsc::channel::<()>();
        let _ = ctx.run_in_background(WRITE, move || {
            let _ = gate.recv();
            says("written")
        });
        let exited = exit(ctx.background.writes());
        assert!(exited.recv_timeout(Duration::from_millis(100)).is_err());
        open.send(()).unwrap();
        exited.recv_timeout(LONG).expect("the write is done");
    }

    #[test]
    fn the_answer_shows_only_its_name() {
        let done = Done {
            name: "test read",
            request: 0,
            effect: Arc::new(Mutex::new(Some(says("private")))),
        };
        assert_eq!(format!("{done:?}"), "test read");
        assert_eq!(Action::BackgroundDone(done).name(), "test read");
    }
}
