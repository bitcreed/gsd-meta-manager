//! The TUI's project loader: one priority queue, a few worker threads.
//!
//! Everything the TUI parses on behalf of a project goes through here: the
//! startup batch, the re-parse after a file change and the digest-only first
//! fill of the owner inbox.
//!
//! * [`Queue`] decides what runs next. It owns no thread and does no I/O, so
//!   every ordering rule is a plain unit test.
//! * [`LoaderPool`] is 2 to 4 detached std threads that take jobs from it. They
//!   are not tokio blocking tasks on purpose: the runtime waits on exit for
//!   every blocking task that has started, and quitting must not wait for a
//!   parse nobody will see.
//! * [`Loads`] is what `AppContext` holds: the pool plus which projects are
//!   still loading and which failed to.
//!
//! The rules (quick 261222-ih3, D-02, D-03):
//!
//! 1. A promoted project comes first, the latest promotion before earlier ones.
//! 2. Then summaries, then first full parses, then digests, then re-parses,
//!    each in the order they were asked for.
//! 3. One project never has two jobs running. Requests made while its parse
//!    runs collapse into one more parse after it.

use crate::action::Action;
use crate::state_reader::gsd_install::GsdInstallStatus;
use crate::state_reader::summary::ProjectSummary;
use crate::state_reader::ProjectState;
use crate::ui::screens::{AppContext, ScreenAction};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc::UnboundedSender;

/// The name prefix of every detached background thread the TUI starts.
///
/// The panic hook in `src/tui.rs` reads it: a panic on such a thread is caught
/// or ends that thread alone, so it must not hand the terminal back.
pub const BACKGROUND_THREAD_PREFIX: &str = "gsd-bg-";

/// What a [`Job`] reads.
#[derive(Debug, Clone)]
pub enum JobKind {
    /// What the dashboard row can show from STATE.md and ROADMAP.md alone.
    Summary,
    /// The full parse. `initial` marks a project's first one, whose answer is
    /// silent; a re-parse brings the owner digest with it.
    Full { initial: bool },
    /// The owner digest, read against an already parsed state.
    Digest(Box<ProjectState>),
}

/// One unit of work for a worker.
#[derive(Debug, Clone)]
pub struct Job {
    pub alias: String,
    /// The registered project root, not `.planning/`.
    pub root: PathBuf,
    /// `preferences.owner.stale_days` when the job was asked for.
    pub stale_days: u32,
    pub kind: JobKind,
}

/// What is queued for one project. Never empty while it is in the map.
#[derive(Debug)]
struct Waiting {
    root: PathBuf,
    stale_days: u32,
    /// The sequence number of the request, here and below.
    summary: Option<u64>,
    /// `(initial, sequence)`.
    full: Option<(bool, u64)>,
    digest: Option<(u64, Box<ProjectState>)>,
}

impl Waiting {
    fn is_empty(&self) -> bool {
        self.summary.is_none() && self.full.is_none() && self.digest.is_none()
    }

    /// `(class, sequence)` of the most urgent request; lower runs sooner.
    fn urgency(&self) -> Option<(u8, u64)> {
        [
            self.summary.map(|seq| (0, seq)),
            self.full
                .map(|(initial, seq)| (if initial { 1 } else { 3 }, seq)),
            self.digest.as_ref().map(|(seq, _)| (2, *seq)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// The loader's work list, keyed by alias. Thread-free: see the module doc for
/// the order [`Queue::next`] follows.
#[derive(Debug, Default)]
pub struct Queue {
    waiting: HashMap<String, Waiting>,
    /// Aliases a worker has a job for right now.
    running: HashSet<String>,
    /// Aliases whose full parse was handed out: a summary would come too late.
    full_started: HashSet<String>,
    /// Latest promotion last.
    promoted: Vec<String>,
    sequence: u64,
}

impl Queue {
    fn entry(&mut self, alias: &str, root: &Path, stale_days: u32) -> (&mut Waiting, u64) {
        self.sequence += 1;
        let waiting = self
            .waiting
            .entry(alias.to_string())
            .or_insert_with(|| Waiting {
                root: root.to_path_buf(),
                stale_days,
                summary: None,
                full: None,
                digest: None,
            });
        waiting.root = root.to_path_buf();
        waiting.stale_days = stale_days;
        (waiting, self.sequence)
    }

    /// Ask for a summary. Dropped once a full parse of `alias` was handed out.
    pub fn request_summary(&mut self, alias: &str, root: &Path, stale_days: u32) {
        if self.full_started.contains(alias) {
            return;
        }
        let (waiting, sequence) = self.entry(alias, root, stale_days);
        waiting.summary.get_or_insert(sequence);
    }

    /// Ask for a project's first full parse. A full parse that is already queued
    /// answers it.
    pub fn request_initial(&mut self, alias: &str, root: &Path, stale_days: u32) {
        let (waiting, sequence) = self.entry(alias, root, stale_days);
        waiting.full.get_or_insert((true, sequence));
    }

    /// Ask for a re-parse. A queued full parse becomes that re-parse and keeps
    /// its place among the re-parses; while one runs, any number of requests is
    /// one more parse after it.
    pub fn request_reparse(&mut self, alias: &str, root: &Path, stale_days: u32) {
        let (waiting, sequence) = self.entry(alias, root, stale_days);
        waiting.full.get_or_insert((false, sequence)).0 = false;
    }

    /// Ask for the owner digest of `state`. It replaces a queued one, whose
    /// state is older.
    pub fn request_digest(
        &mut self,
        alias: &str,
        root: &Path,
        stale_days: u32,
        state: ProjectState,
    ) {
        let (waiting, sequence) = self.entry(alias, root, stale_days);
        let sequence = waiting.digest.as_ref().map_or(sequence, |(seq, _)| *seq);
        waiting.digest = Some((sequence, Box::new(state)));
    }

    /// Move `alias` to the front. It only reorders: an alias with nothing queued
    /// or running is left alone. The promotion lasts until the project's digest
    /// is handed out, so an opened project does not fall back behind the others
    /// between its parse and its digest.
    pub fn promote(&mut self, alias: &str) {
        if !self.waiting.contains_key(alias) && !self.running.contains(alias) {
            return;
        }
        self.promoted.retain(|a| a != alias);
        self.promoted.push(alias.to_string());
    }

    /// Drop everything queued for `alias` (it left the registry). A job already
    /// running still ends with [`Queue::finish`].
    pub fn forget(&mut self, alias: &str) {
        self.waiting.remove(alias);
        self.full_started.remove(alias);
        self.promoted.retain(|a| a != alias);
    }

    /// Hand out the next job, or `None` when every queued project already has one
    /// running.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Job> {
        let runnable = |alias: &String| !self.running.contains(alias);
        let promoted = self
            .promoted
            .iter()
            .rev()
            .find(|alias| self.waiting.contains_key(*alias) && runnable(alias))
            .cloned();
        let is_promoted = promoted.is_some();
        let alias = promoted.or_else(|| {
            self.waiting
                .iter()
                .filter(|(alias, _)| runnable(alias))
                .filter_map(|(alias, waiting)| Some((waiting.urgency()?, alias)))
                .min()
                .map(|(_, alias)| alias.clone())
        })?;

        let waiting = self.waiting.get_mut(&alias)?;
        // A promoted project's full parse comes first: it answers its summary too.
        let class = if is_promoted && waiting.full.is_some() {
            1
        } else {
            waiting.urgency()?.0
        };
        let kind = match class {
            0 => {
                waiting.summary = None;
                JobKind::Summary
            }
            2 => JobKind::Digest(waiting.digest.take()?.1),
            _ => JobKind::Full {
                initial: waiting.full.take()?.0,
            },
        };
        let job = Job {
            alias: alias.clone(),
            root: waiting.root.clone(),
            stale_days: waiting.stale_days,
            kind,
        };
        if matches!(job.kind, JobKind::Full { .. }) {
            waiting.summary = None;
            self.full_started.insert(alias.clone());
        }
        if waiting.is_empty() {
            self.waiting.remove(&alias);
        }
        // The digest is the last thing a promoted project waits for, and a
        // re-parse brings its own.
        if matches!(
            job.kind,
            JobKind::Digest(_) | JobKind::Full { initial: false }
        ) {
            self.promoted.retain(|a| *a != alias);
        }
        self.running.insert(alias);
        Some(job)
    }

    /// The job handed out for `alias` has ended and its answer was sent.
    pub fn finish(&mut self, alias: &str) {
        self.running.remove(alias);
    }
}

/// What a worker runs for a job. `None` sends nothing.
pub(crate) type Reader = Arc<dyn Fn(&Job) -> Option<Action> + Send + Sync>;

struct PoolState {
    queue: Queue,
    stopped: bool,
}

struct Shared {
    state: Mutex<PoolState>,
    wake: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, PoolState> {
        // A panic never happens under this lock (the reader runs outside it), and
        // the queue would still be consistent if one did.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The worker threads and the queue they share. Dropping it tells them to stop
/// after their current job; nothing waits for them.
pub struct LoaderPool {
    shared: Arc<Shared>,
}

impl LoaderPool {
    pub(crate) fn spawn(workers: usize, reader: Reader, tx: UnboundedSender<Action>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(PoolState {
                queue: Queue::default(),
                stopped: false,
            }),
            wake: Condvar::new(),
        });
        for n in 0..workers {
            let (shared, reader, tx) = (shared.clone(), reader.clone(), tx.clone());
            let spawned = std::thread::Builder::new()
                .name(format!("{BACKGROUND_THREAD_PREFIX}load-{n}"))
                .spawn(move || work(&shared, &reader, &tx));
            if let Err(e) = spawned {
                tracing::error!(error = %e, "loader: could not start a worker thread");
            }
        }
        Self { shared }
    }

    /// Change the queue and wake the workers. One call is atomic: no worker takes
    /// a job between two requests made in the same `change`.
    pub fn submit(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.shared.state().queue);
        self.shared.wake.notify_all();
    }
}

impl Drop for LoaderPool {
    fn drop(&mut self) {
        self.shared.state().stopped = true;
        self.shared.wake.notify_all();
    }
}

/// Few on purpose: the box usually runs agents next to the TUI.
fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |n| n.get() / 4)
        .clamp(2, 4)
}

fn work(shared: &Shared, reader: &Reader, tx: &UnboundedSender<Action>) {
    loop {
        let job = {
            let mut state = shared.state();
            loop {
                if state.stopped {
                    return;
                }
                if let Some(job) = state.queue.next() {
                    break job;
                }
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reader(&job)))
            .unwrap_or_else(|_| {
                tracing::error!(alias = %job.alias, "loader: reading the project panicked");
                panicked(&job)
            });
        // Sent before `finish`, so the answers for one project arrive in order.
        if answer.is_some_and(|action| tx.send(action).is_err()) {
            return;
        }
        shared.state().queue.finish(&job.alias);
        shared.wake.notify_all();
    }
}

/// The answer for a job whose reader panicked. A summary that fails says nothing:
/// the full parse after it decides.
fn panicked(job: &Job) -> Option<Action> {
    match job.kind {
        JobKind::Summary => None,
        JobKind::Full { .. } => Some(Action::ProjectLoadFailed {
            alias: job.alias.clone(),
            root: job.root.clone(),
        }),
        JobKind::Digest(_) => Some(Action::OwnerDigestFailed {
            alias: job.alias.clone(),
        }),
    }
}

/// The production reader: files only, nothing in a project is written.
pub(crate) fn read_job(job: &Job) -> Option<Action> {
    let planning_dir = job.root.join(".planning");
    // The owner reader has its own guard, so its panic never loses a parsed state
    // (WR-04).
    let digest_of = |state: &ProjectState| {
        AppContext::guarded_owner_digest(&job.alias, || {
            crate::state_reader::owner_items::read_owner_digest(
                &planning_dir,
                state,
                chrono::Utc::now(),
                job.stale_days,
            )
        })
        .map(Box::new)
    };
    let alias = job.alias.clone();
    Some(match &job.kind {
        JobKind::Summary => Action::ProjectSummaryLoaded {
            alias,
            summary: Box::new(ProjectSummary::read_summary(&planning_dir)),
        },
        JobKind::Full { initial: true } => Action::InitialStateLoaded {
            alias,
            state: Box::new(crate::state_reader::parse_project_state(&planning_dir)),
        },
        JobKind::Full { initial: false } => {
            let state = crate::state_reader::parse_project_state(&planning_dir);
            let digest = digest_of(&state);
            Action::ProjectStateLoaded {
                alias,
                state: Box::new(state),
                digest,
            }
        }
        JobKind::Digest(state) => match digest_of(state) {
            Some(digest) => Action::OwnerDigestLoaded { alias, digest },
            None => Action::OwnerDigestFailed { alias },
        },
    })
}

/// Where a project's first load stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPhase {
    /// Its state has not arrived yet. Nothing about the project is known, so
    /// nothing may be claimed: not `unknown`, not `0`, not "missing".
    Loading,
    /// The parse panicked and there is no earlier state to show.
    Failed,
    /// A state arrived, or none is on its way (the alias is not registered).
    Settled,
}

/// The loading side of `AppContext`.
#[derive(Default)]
pub struct Loads {
    /// Created on first use from `event_tx` (see `AppContext::loader`).
    pub(crate) pool: Option<LoaderPool>,
    /// The projects of the startup batch that have neither loaded nor failed.
    /// Projects registered later never enter it.
    pub(crate) pending: HashSet<String>,
    /// Projects whose parse panicked before any state arrived. A later parse that
    /// succeeds clears the mark.
    pub(crate) failed: HashSet<String>,
    /// The projects of the startup batch whose attention rank is not known yet: the
    /// owner digest counts, and it arrives after the state. The dashboard keeps its
    /// alphabetical order until this is empty, then ranks once.
    pub(crate) unranked: HashSet<String>,
    /// The early values of projects that have no full state yet.
    pub(crate) summaries: HashMap<String, ProjectSummary>,
    /// The global gsd-core install, held until it is announced.
    pub(crate) install: Option<GsdInstallStatus>,
}

impl Loads {
    /// Drop everything held for an alias that left the registry.
    pub(crate) fn forget(&mut self, alias: &str) {
        self.pending.remove(alias);
        self.failed.remove(alias);
        self.unranked.remove(alias);
        self.summaries.remove(alias);
        if let Some(pool) = &self.pool {
            pool.submit(|queue| queue.forget(alias));
        }
    }

    /// The same for every alias `registered` rejects.
    pub(crate) fn retain(&mut self, registered: impl Fn(&str) -> bool) {
        self.pending.retain(|alias| registered(alias));
        self.failed.retain(|alias| registered(alias));
        self.unranked.retain(|alias| registered(alias));
        self.summaries.retain(|alias, _| registered(alias));
    }
}

impl AppContext {
    /// The loader, started on first use. `None` without an event channel, which
    /// only tests lack.
    pub(crate) fn loader(&mut self) -> Option<&LoaderPool> {
        let tx = self.event_tx.as_ref()?;
        Some(self.loads.pool.get_or_insert_with(|| {
            LoaderPool::spawn(worker_count(), Arc::new(read_job), tx.clone())
        }))
    }

    /// Queue a project's first load: the summary, then the full parse.
    pub(crate) fn request_first_load(&mut self, alias: &str, root: &Path) {
        let stale_days = self.config.preferences.owner_stale_days();
        let Some(loader) = self.loader() else {
            return;
        };
        loader.submit(|queue| {
            queue.request_summary(alias, root, stale_days);
            queue.request_initial(alias, root, stale_days);
        });
    }

    /// Move the selected (or open) project to the front of the queue while its
    /// state is missing. Runs after every key and click; it never adds work.
    pub(crate) fn load_selected_first(&mut self) {
        let Some(alias) = self.selected_alias() else {
            return;
        };
        if self.load_phase(&alias) == LoadPhase::Settled {
            return;
        }
        if let Some(pool) = &self.loads.pool {
            pool.submit(|queue| queue.promote(&alias));
        }
    }

    /// What a key that needs the state of `alias` answers when there is none. Nothing
    /// when no load is outstanding: then what the key looks for is not there.
    pub(crate) fn not_loaded(&self, alias: &str) -> ScreenAction {
        let why = match self.load_phase(alias) {
            LoadPhase::Loading => "This project is still loading",
            LoadPhase::Failed => "This project could not be loaded",
            LoadPhase::Settled => return ScreenAction::None,
        };
        ScreenAction::SetStatusMessage(why.to_string())
    }

    /// The early values of `alias`, while it has no full state.
    pub(crate) fn summary(&self, alias: &str) -> Option<&ProjectSummary> {
        if self.project_states.contains_key(alias) {
            return None;
        }
        self.loads.summaries.get(alias)
    }

    /// Where the first load of `alias` stands.
    pub fn load_phase(&self, alias: &str) -> LoadPhase {
        if self.project_states.contains_key(alias) || !self.config.projects.contains_key(alias) {
            LoadPhase::Settled
        } else if self.loads.failed.contains(alias) {
            LoadPhase::Failed
        } else {
            LoadPhase::Loading
        }
    }
}

/// For tests of code that has a project loaded: a channel and the real reader behind it.
#[cfg(test)]
pub(crate) mod testing {
    use crate::action::Action;
    use crate::app::App;
    use std::time::{Duration, Instant};
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    pub(crate) fn connect(app: &mut App) -> UnboundedReceiver<Action> {
        let (tx, rx) = unbounded_channel();
        app.ctx.event_tx = Some(tx);
        rx
    }

    /// Apply what the loader sends until every one of `aliases` has its state.
    pub(crate) fn wait_loaded(app: &mut App, rx: &mut UnboundedReceiver<Action>, aliases: &[&str]) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !aliases
            .iter()
            .all(|alias| app.ctx.project_states.contains_key(*alias))
        {
            assert!(Instant::now() < deadline, "{aliases:?} did not load");
            match rx.try_recv() {
                Ok(action) => app.update(action),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAYS: u32 = 30;

    fn root(alias: &str) -> PathBuf {
        Path::new("/p").join(alias)
    }

    fn initial(queue: &mut Queue, alias: &str) {
        queue.request_initial(alias, &root(alias), DAYS);
    }

    fn reparse(queue: &mut Queue, alias: &str) {
        queue.request_reparse(alias, &root(alias), DAYS);
    }

    fn summary(queue: &mut Queue, alias: &str) {
        queue.request_summary(alias, &root(alias), DAYS);
    }

    fn digest(queue: &mut Queue, alias: &str, status: &str) {
        let state = ProjectState {
            status: status.to_string(),
            ..Default::default()
        };
        queue.request_digest(alias, &root(alias), DAYS, state);
    }

    fn label(job: &Job) -> String {
        let kind = match &job.kind {
            JobKind::Summary => "summary".to_string(),
            JobKind::Full { initial: true } => "initial".to_string(),
            JobKind::Full { initial: false } => "reparse".to_string(),
            JobKind::Digest(state) => format!("digest({})", state.status),
        };
        format!("{} {kind}", job.alias)
    }

    /// Run everything queued one job at a time and list it.
    fn drain(queue: &mut Queue) -> Vec<String> {
        let mut order = Vec::new();
        while let Some(job) = queue.next() {
            order.push(label(&job));
            queue.finish(&job.alias);
        }
        order
    }

    #[test]
    fn classes_run_in_order_and_requests_of_one_class_first_come_first_served() {
        let mut queue = Queue::default();
        reparse(&mut queue, "z");
        digest(&mut queue, "y", "s");
        for alias in ["b", "a"] {
            initial(&mut queue, alias);
            summary(&mut queue, alias);
        }
        assert_eq!(
            drain(&mut queue),
            [
                "b summary",
                "a summary",
                "b initial",
                "a initial",
                "y digest(s)",
                "z reparse"
            ]
        );
    }

    #[test]
    fn a_promoted_project_goes_first_with_its_full_parse_and_then_its_digest() {
        let mut queue = Queue::default();
        for alias in ["a", "b", "c"] {
            summary(&mut queue, alias);
            initial(&mut queue, alias);
        }
        queue.promote("b");
        queue.promote("c");
        let job = queue.next().unwrap();
        assert_eq!(label(&job), "c initial", "the latest promotion leads");
        queue.finish("c");
        // Its digest is asked for once the state arrived; it is still promoted.
        digest(&mut queue, "c", "s");
        assert_eq!(
            drain(&mut queue),
            ["c digest(s)", "b initial", "a summary", "a initial"],
            "a full parse answers the summary of the same project"
        );
        assert!(!queue.promoted.contains(&"c".to_string()));
    }

    #[test]
    fn promoting_never_adds_work() {
        let mut queue = Queue::default();
        queue.promote("a");
        assert!(queue.next().is_none());
        initial(&mut queue, "b");
        initial(&mut queue, "a");
        assert_eq!(drain(&mut queue), ["b initial", "a initial"]);
    }

    #[test]
    fn one_project_never_has_two_jobs_running() {
        let mut queue = Queue::default();
        summary(&mut queue, "a");
        initial(&mut queue, "a");
        digest(&mut queue, "a", "s");
        queue.promote("a");
        assert_eq!(label(&queue.next().unwrap()), "a initial");
        assert!(queue.next().is_none(), "its digest waits");
        initial(&mut queue, "b");
        assert_eq!(label(&queue.next().unwrap()), "b initial", "others do not");
        queue.finish("a");
        assert_eq!(label(&queue.next().unwrap()), "a digest(s)");
    }

    #[test]
    fn requests_during_a_parse_are_one_more_parse_after_it() {
        let mut queue = Queue::default();
        reparse(&mut queue, "a");
        assert!(queue.next().is_some());
        for _ in 0..5 {
            reparse(&mut queue, "a");
        }
        assert!(queue.next().is_none());
        queue.finish("a");
        assert_eq!(drain(&mut queue), ["a reparse"]);
    }

    #[test]
    fn a_queued_first_parse_becomes_the_reparse_that_was_asked_for() {
        let mut queue = Queue::default();
        initial(&mut queue, "a");
        reparse(&mut queue, "a");
        initial(&mut queue, "a");
        assert_eq!(drain(&mut queue), ["a reparse"]);
    }

    #[test]
    fn a_summary_is_dropped_once_the_full_parse_was_handed_out() {
        let mut queue = Queue::default();
        initial(&mut queue, "a");
        assert!(queue.next().is_some());
        summary(&mut queue, "a");
        queue.finish("a");
        summary(&mut queue, "a");
        assert!(queue.next().is_none());
    }

    #[test]
    fn a_newer_digest_request_replaces_the_queued_one() {
        let mut queue = Queue::default();
        digest(&mut queue, "a", "old");
        digest(&mut queue, "b", "s");
        digest(&mut queue, "a", "new");
        assert_eq!(drain(&mut queue), ["a digest(new)", "b digest(s)"]);
    }

    #[test]
    fn forgetting_clears_the_queue_and_lets_the_alias_start_over() {
        let mut queue = Queue::default();
        initial(&mut queue, "a");
        assert!(queue.next().is_some());
        reparse(&mut queue, "a");
        queue.promote("a");
        queue.forget("a");
        // Registered again, elsewhere, while the old job still runs.
        queue.request_summary("a", Path::new("/other/a"), DAYS);
        assert!(queue.next().is_none(), "still one job per alias");
        queue.finish("a");
        let job = queue.next().unwrap();
        assert_eq!(label(&job), "a summary");
        assert_eq!(job.root, Path::new("/other/a"));
        queue.finish("a");
        assert!(queue.next().is_none());
    }

    /// The pool sends an answer per job, in order per project, and stops without
    /// being joined.
    #[test]
    fn the_pool_answers_every_job_and_survives_a_panicking_reader() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let reader: Reader = Arc::new(|job: &Job| {
            assert_ne!(job.alias, "bad", "a synthetic reader panic");
            Some(Action::OwnerDigestFailed {
                alias: job.alias.clone(),
            })
        });
        let pool = LoaderPool::spawn(1, reader, tx);
        pool.submit(|queue| {
            initial(queue, "bad");
            initial(queue, "good");
        });
        match rx.blocking_recv() {
            Some(Action::ProjectLoadFailed { alias, root: at }) => {
                assert_eq!((alias.as_str(), at), ("bad", root("bad")));
            }
            other => panic!("expected the failure first, got {other:?}"),
        }
        assert!(matches!(
            rx.blocking_recv(),
            Some(Action::OwnerDigestFailed { alias }) if alias == "good"
        ));
        drop(pool);
        assert!(
            rx.blocking_recv().is_none(),
            "the workers dropped their sender"
        );
    }

    #[test]
    fn the_pool_is_small() {
        assert!((2..=4).contains(&worker_count()));
    }
}
