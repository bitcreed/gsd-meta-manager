// STATE-05: GSD hooks could push state updates via FIFO, signal, or socket.
// However, file-watching already covers all state change scenarios since GSD
// writes to .planning/ files on every state transition. Hook-based push adds
// complexity without meaningful benefit. The EventBus architecture supports
// adding additional event sources if hooks are ever needed.

use crate::action::Action;
use crate::journal::{classify_change, ChangeKind};
use notify::event::{AccessKind, AccessMode, EventKind, ModifyKind};
use notify::RecursiveMode;
use notify_debouncer_full::{
    new_debouncer, DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::mpsc::UnboundedSender;

/// How often the worker looks for a wanted directory that does not exist.
const MISSING_CHECK: Duration = Duration::from_secs(2);

/// How often the worker looks for changes in a directory that the system refuses to
/// watch, and tries to watch it again.
pub(crate) const UNWATCHED_CHECK: Duration = Duration::from_secs(10);

/// Watches `.planning/` directories for filesystem changes and sends
/// `Action::FileChanged` events through the EventBus channel.
///
/// This is only a handle: a thread of its own owns the debouncer and does the work.
/// notify's `watch()` waits for the one thread that also walks every new tree and
/// handles every event, so a caller on the UI thread froze for as long as that thread
/// was busy. [`Self::watch`] and [`Self::unwatch`] only send a request.
pub struct FileWatcher {
    requests: mpsc::Sender<Request>,
}

/// What the worker thread is asked to do.
enum Request {
    /// Watch this directory; changes made after the given time must be reported.
    Watch(PathBuf, SystemTime),
    Unwatch(PathBuf),
    /// An event says this directory itself was removed or renamed away.
    Gone(PathBuf),
    /// Events were lost: nobody knows what changed.
    Rescan,
    Stop,
}

/// What the worker needs from the debouncer. A seam for tests.
trait Backend: Send + 'static {
    fn watch(&mut self, dir: &Path) -> notify::Result<()>;
    fn unwatch(&mut self, dir: &Path) -> notify::Result<()>;
}

impl Backend for Debouncer<notify::RecommendedWatcher, RecommendedCache> {
    fn watch(&mut self, dir: &Path) -> notify::Result<()> {
        Debouncer::watch(self, dir, RecursiveMode::Recursive)
    }

    fn unwatch(&mut self, dir: &Path) -> notify::Result<()> {
        Debouncer::unwatch(self, dir)
    }
}

/// The thread behind [`FileWatcher`].
struct Worker<B> {
    backend: B,
    requests: mpsc::Receiver<Request>,
    tx: UnboundedSender<Action>,
    /// Directories the backend watches. Every change until the time beside it is
    /// reported.
    watched: BTreeMap<PathBuf, SystemTime>,
    /// Directories that are wanted but do not exist. They are looked for every
    /// `check_every`, and only while there are any.
    missing: BTreeSet<PathBuf>,
    check_every: Duration,
    next_check: Instant,
    /// Directories that exist and that the backend refused. Every `poll_every` they are
    /// searched for changes and tried again. Every change until the time beside each is
    /// reported.
    unwatched: BTreeMap<PathBuf, SystemTime>,
    poll_every: Duration,
    next_poll: Instant,
}

impl<B: Backend> Worker<B> {
    fn run(mut self) {
        loop {
            // Before each request, so that requests which keep coming postpone nothing.
            let now = Instant::now();
            if !self.missing.is_empty() && now >= self.next_check {
                self.look_for_missing();
            }
            if !self.unwatched.is_empty() && now >= self.next_poll {
                self.poll_unwatched();
            }
            let check = (!self.missing.is_empty()).then_some(self.next_check);
            let poll = (!self.unwatched.is_empty()).then_some(self.next_poll);
            let request = match check.into_iter().chain(poll).min() {
                None => self.requests.recv().ok(),
                Some(due) => {
                    let wait = due.saturating_duration_since(Instant::now());
                    match self.requests.recv_timeout(wait) {
                        Ok(request) => Some(request),
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                    }
                }
            };
            match request {
                Some(Request::Watch(dir, since)) => {
                    if !self.watched.contains_key(&dir)
                        && !self.unwatched.contains_key(&dir)
                        && self.start(&dir, just_now())
                        && changed_since(&dir, since)
                    {
                        self.report(&dir);
                    }
                }
                Some(Request::Unwatch(dir)) => {
                    self.missing.remove(&dir);
                    let was_watched = self.watched.remove(&dir).is_some();
                    if was_watched || self.unwatched.remove(&dir).is_some() {
                        // A failed watch can leave a part of the tree watched, or
                        // nothing, which is then an error here.
                        if let (Err(e), true) = (self.backend.unwatch(&dir), was_watched) {
                            tracing::debug!("Failed to unwatch {}: {}", dir.display(), e);
                        }
                    }
                }
                Some(Request::Gone(dir)) => {
                    if self.watched.remove(&dir).is_some() {
                        // notify drops the watch of a deleted directory itself and
                        // keeps a stale one on a renamed directory.
                        let _ = self.backend.unwatch(&dir);
                        if self.start(&dir, just_now()) {
                            self.report(&dir);
                        }
                    }
                }
                Some(Request::Rescan) => {
                    tracing::warn!("file events were lost; looking for what changed");
                    for (dir, since) in std::mem::take(&mut self.watched) {
                        if !self.start(&dir, just_now()) || changed_since(&dir, since) {
                            self.report(&dir);
                        }
                    }
                }
                Some(Request::Stop) | None => return,
            }
        }
    }

    /// Take up the wanted directories that have appeared.
    fn look_for_missing(&mut self) {
        for dir in std::mem::take(&mut self.missing) {
            if self.start(&dir, just_now()) {
                self.report(&dir);
            }
        }
        self.next_check = Instant::now() + self.check_every;
    }

    /// Report the refused directories that changed or are gone, and try to watch each
    /// one again. The new time is taken before the look, so no change falls between two
    /// of them.
    fn poll_unwatched(&mut self) {
        for (dir, since) in self.unwatched.clone() {
            if !self.start(&dir, just_now()) || changed_since(&dir, since) {
                self.report(&dir);
            }
        }
        self.next_poll = Instant::now() + self.poll_every;
    }

    /// Take care of `dir` from `now` on: watched, or checked by hand when the system
    /// refuses that. `false` when it does not exist and is remembered as missing. The
    /// caller sees to changes made before `now`.
    fn start(&mut self, dir: &Path, now: SystemTime) -> bool {
        if dir.is_dir() {
            match self.backend.watch(dir) {
                Ok(()) => {
                    self.missing.remove(dir);
                    self.unwatched.remove(dir);
                    self.watched.insert(dir.to_path_buf(), now);
                    return true;
                }
                // It exists and cannot be watched: the inotify limit, no permission, or
                // a directory in it that vanished during the walk.
                Err(e) if dir.is_dir() => {
                    self.missing.remove(dir);
                    self.refused(dir, now, &e);
                    return true;
                }
                Err(_) => {}
            }
        }
        self.unwatched.remove(dir);
        if self.missing.is_empty() {
            self.next_check = Instant::now() + self.check_every;
        }
        self.missing.insert(dir.to_path_buf());
        false
    }

    /// Check `dir` by hand from `now` on. The log and the user hear of it once, not at
    /// every retry.
    fn refused(&mut self, dir: &Path, now: SystemTime, error: &notify::Error) {
        if self.unwatched.is_empty() {
            self.next_poll = Instant::now() + self.poll_every;
        }
        if self.unwatched.insert(dir.to_path_buf(), now).is_some() {
            return;
        }
        tracing::warn!("Failed to watch {}: {}", dir.display(), error);
        if let Some(root) = dir.parent() {
            let _ = self.tx.send(Action::WatchFailed {
                project_path: root.to_path_buf(),
                error: error.to_string(),
            });
        }
    }

    /// Report the whole directory as changed. It classifies as a planning change,
    /// which is a full re-parse.
    fn report(&self, dir: &Path) {
        if let Some(root) = dir.parent() {
            send_change(
                &self.tx,
                Action::FileChanged {
                    project_path: root.to_path_buf(),
                    changed_path: dir.to_path_buf(),
                },
            );
        }
    }
}

/// Send a `FileChanged`, first dropping the owner reader's parsed files of that project
/// (D-16). That resolves the project's path on the disk, so it is done here and not by
/// the app when it takes the action.
fn send_change(tx: &UnboundedSender<Action>, action: Action) {
    if let Action::FileChanged { project_path, .. } = &action {
        crate::state_reader::owner_items::evict_project(project_path);
    }
    let _ = tx.send(action);
}

/// The time to compare file times with. They come from the kernel's coarse clock, which
/// lags a few milliseconds behind this one.
fn just_now() -> SystemTime {
    let now = SystemTime::now();
    now.checked_sub(Duration::from_millis(20)).unwrap_or(now)
}

/// When a file was last written, or on Unix changed in any way: a write that sets its
/// time back, new permissions and a rename count too, reading does not.
fn last_change(meta: &std::fs::Metadata) -> Option<SystemTime> {
    let written = meta.modified().ok();
    #[cfg(unix)]
    let written = {
        use std::os::unix::fs::MetadataExt;
        let seconds = u64::try_from(meta.ctime()).unwrap_or_default();
        let nanos = u32::try_from(meta.ctime_nsec()).unwrap_or_default();
        let changed = SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds, nanos));
        written.max(changed)
    };
    written
}

/// Whether anything below `dir` was changed after `since`.
///
/// For changes without an event: [`FileWatcher::watch`] returns before the kernel watch
/// exists, and the kernel drops events when its queue is full.
fn changed_since(dir: &Path, since: SystemTime) -> bool {
    let newer = |path: &Path| {
        path.symlink_metadata()
            .ok()
            .and_then(|meta| last_change(&meta))
            .is_some_and(|changed| changed > since)
    };
    if newer(dir) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir {
            changed_since(&entry.path(), since)
        } else {
            newer(&entry.path())
        }
    })
}

/// Whether an event of this kind can have changed anything.
///
/// notify's inotify mask is fixed and contains `IN_OPEN`, so every read of a
/// watched file arrives here too, the app's own reads included. Counting those made
/// one re-parse trigger the next one for as long as the app ran. Every access event is
/// therefore ignored except the close after writing; permission and time changes,
/// and kinds a backend cannot name, count.
fn changes_something(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        _ => true,
    }
}

/// What one debounce batch means: the actions for the app, and the requests for the
/// worker thread.
///
/// When the kernel's event queue overflowed, events are missing and nobody knows
/// which. So the worker watches every directory anew and compares the file times.
/// Without that a missed write would never be repaired: nothing re-parses an
/// unchanged project. Reporting every directory instead would not end on a busy
/// machine: reading all projects makes enough events to fill the queue again.
fn sort_batch(events: &[DebouncedEvent]) -> (Vec<Action>, Vec<Request>) {
    if events.iter().any(|event| event.need_rescan()) {
        return (Vec::new(), vec![Request::Rescan]);
    }
    let is_planning_dir = |path: &&PathBuf| path.file_name().is_some_and(|n| n == ".planning");
    let gone = events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
            )
        })
        .flat_map(|event| event.paths.iter().filter(is_planning_dir))
        .map(|path| Request::Gone(path.clone()))
        .collect();
    let paths = events
        .iter()
        .filter(|event| changes_something(&event.kind))
        .flat_map(|event| event.paths.iter());
    (batch_actions(paths.map(PathBuf::as_path)), gone)
}

/// Walk up from a changed file path to find the parent of `.planning/`.
/// Returns the project root (the directory containing `.planning/`).
fn extract_project_root(path: &Path) -> Option<&Path> {
    let mut current = path;
    loop {
        if let Some(name) = current.file_name() {
            if name == ".planning" {
                return current.parent();
            }
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent,
            _ => return None,
        }
    }
}

/// Fold one debounce batch of changed paths into the actions to send.
///
/// **The dedup key is `(project_root, classification)`, not `project_root`,
/// and that is a correctness fix rather than a tidy-up (D-10).** With a
/// per-root key the *first* path for a project in a batch wins and every later
/// path for that root is silently dropped. Once driver writes start arriving
/// (a launcher run's `DIRECTION.md` and `LOG.md`), a single 200 ms batch routinely
/// carries a driver write **and** a `STATE.md` write — and if the driver write
/// comes first, the state write is
/// swallowed and the project never re-parses. Dedup on the pair and each root
/// emits at most one driver-path event and one planning-path event per batch.
/// Do not simplify this back to a set of roots.
///
/// This lives outside the debouncer closure so the fold is reachable from a
/// test without a live debouncer; without that extraction the regression above
/// would ship silently.
///
/// A path classified [`ChangeKind::Ignored`] emits nothing, and a
/// [`ChangeKind::DriverRun`] path dedups per run (30-01, D-24).
///
/// [`classify_change`] is a **pure** function with no filesystem access (D-11),
/// which is precisely what lets it run here: this body executes on the
/// debouncer's callback thread, which has no runtime, no `App`, and no business
/// stat-ing anything.
fn batch_actions<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<Action> {
    let mut seen: HashSet<(PathBuf, ChangeKind)> = HashSet::new();
    let mut actions = Vec::new();

    for path in paths {
        let Some(root) = extract_project_root(path) else {
            continue;
        };
        let kind = classify_change(root, path);
        // Nothing reads an `Ignored` path (the launcher's splice temps, `state.json`,
        // the locks), so no action is built for it at all (T-30-03). Dropping it
        // here, before the dedup set, also means it cannot occupy a dedup slot.
        if kind == ChangeKind::Ignored {
            continue;
        }
        if seen.insert((root.to_path_buf(), kind)) {
            actions.push(Action::FileChanged {
                project_path: root.to_path_buf(),
                changed_path: path.to_path_buf(),
            });
        }
    }

    actions
}

impl FileWatcher {
    /// Create a new FileWatcher that sends `Action::FileChanged` events
    /// through the given `tx` channel. Uses a 200ms debounce window.
    ///
    /// No new watcher registration is needed for the driver's run directories:
    /// [`FileWatcher::watch`] is already `RecursiveMode::Recursive` and
    /// [`extract_project_root`] already resolves arbitrarily deep `.planning/`
    /// paths. That is the entire reason "free watching" was free in the first
    /// place — and why the only cost of the driver is on the consumer side.
    ///
    /// The debouncer is created here, so a failure (no inotify instance left)
    /// still surfaces to the caller.
    pub fn new(tx: UnboundedSender<Action>) -> anyhow::Result<Self> {
        let (requests, inbox) = mpsc::channel();
        let (to_app, to_worker) = (tx.clone(), requests.clone());
        let debouncer = new_debouncer(
            Duration::from_millis(200),
            None,
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    let (actions, wanted) = sort_batch(&events);
                    for action in actions {
                        send_change(&to_app, action);
                    }
                    for request in wanted {
                        let _ = to_worker.send(request);
                    }
                }
                Err(errors) => {
                    for error in errors {
                        tracing::warn!("File watcher error: {}", error);
                    }
                }
            },
        )?;
        Ok(Self::start(
            debouncer,
            (requests, inbox),
            tx,
            MISSING_CHECK,
            UNWATCHED_CHECK,
        )?)
    }

    /// Start the worker thread on `backend`.
    fn start(
        backend: impl Backend,
        (requests, inbox): (mpsc::Sender<Request>, mpsc::Receiver<Request>),
        tx: UnboundedSender<Action>,
        check_every: Duration,
        poll_every: Duration,
    ) -> std::io::Result<Self> {
        let worker = Worker {
            backend,
            requests: inbox,
            tx,
            watched: BTreeMap::new(),
            missing: BTreeSet::new(),
            check_every,
            next_check: Instant::now(),
            unwatched: BTreeMap::new(),
            poll_every,
            next_poll: Instant::now(),
        };
        std::thread::Builder::new()
            .name("gsdmm-watcher".to_string())
            .spawn(move || worker.run())?;
        Ok(Self { requests })
    }

    /// Watch a `.planning/` directory recursively. Returns at once.
    ///
    /// Every change from this call on is reported, also one made before the kernel
    /// watch exists. A directory that is already watched stays as it is. One that does
    /// not exist is remembered, and is watched and reported as changed when it
    /// appears; the same goes for a watched one that is deleted or renamed away. One the
    /// system refuses to watch is announced once ([`Action::WatchFailed`]), then
    /// checked for changes every [`UNWATCHED_CHECK`] and watched when that is possible.
    pub fn watch(&mut self, planning_dir: &Path) -> anyhow::Result<()> {
        self.request(Request::Watch(planning_dir.to_path_buf(), just_now()))
    }

    /// Stop watching a `.planning/` directory. Returns at once.
    pub fn unwatch(&mut self, planning_dir: &Path) -> anyhow::Result<()> {
        self.request(Request::Unwatch(planning_dir.to_path_buf()))
    }

    fn request(&self, request: Request) -> anyhow::Result<()> {
        self.requests
            .send(request)
            .map_err(|_| anyhow::anyhow!("the file watcher has stopped"))
    }
}

impl Drop for FileWatcher {
    /// The debouncer's callback holds a sender too, so the channel never closes by
    /// itself. Nothing waits for the thread: it may be inside a long tree walk.
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Condvar, Mutex};

    #[test]
    fn test_extract_project_root_from_state_md() {
        let path = PathBuf::from("/home/user/projects/myapp/.planning/STATE.md");
        let root = extract_project_root(&path);
        assert_eq!(root, Some(Path::new("/home/user/projects/myapp")));
    }

    #[test]
    fn test_extract_project_root_from_nested() {
        let path = PathBuf::from("/home/user/projects/myapp/.planning/phases/01/plan.md");
        let root = extract_project_root(&path);
        assert_eq!(root, Some(Path::new("/home/user/projects/myapp")));
    }

    #[test]
    fn test_extract_project_root_no_planning() {
        let path = PathBuf::from("/home/user/projects/myapp/src/main.rs");
        let root = extract_project_root(&path);
        assert_eq!(root, None);
    }

    const ROOT: &str = "/home/user/projects/myapp";
    const RUN: &str = "20261020-a";

    fn fold(paths: &[PathBuf]) -> Vec<Action> {
        batch_actions(paths.iter().map(PathBuf::as_path))
    }

    fn changed_paths(actions: &[Action]) -> Vec<&Path> {
        actions
            .iter()
            .map(|action| match action {
                Action::FileChanged { changed_path, .. } => changed_path.as_path(),
                other => panic!("the fold must only emit FileChanged, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_batch_with_a_driver_run_path_first_still_emits_the_planning_event() {
        // The ordering is the whole point. Under the old per-root dedup the
        // FIRST path for a root won and every later path was dropped, so a
        // batch shaped like this one — a driver write at index 0, state write
        // at index 1 — silently lost the state write and the project never
        // re-parsed (D-10, RESEARCH Pitfall 6). Reordering this assertion to
        // accept a single action would re-admit that bug.
        let root = PathBuf::from(ROOT);
        let journal = root.join(format!(".planning/meta-manager/drivers/{RUN}/DIRECTION.md"));
        let state_md = root.join(".planning/STATE.md");

        let actions = fold(&[journal.clone(), state_md.clone()]);

        assert_eq!(
            actions.len(),
            2,
            "a driver write must not swallow the STATE.md write that follows it \
             in the same batch; got {:?}",
            changed_paths(&actions)
        );
        assert_eq!(
            changed_paths(&actions),
            vec![journal.as_path(), state_md.as_path()]
        );
    }

    #[test]
    fn two_paths_of_one_driver_run_in_one_batch_emit_one_driver_event() {
        let root = PathBuf::from(ROOT);
        let actions = fold(&[
            root.join(format!(".planning/meta-manager/drivers/{RUN}/DIRECTION.md")),
            root.join(format!(".planning/meta-manager/drivers/{RUN}/LOG.md")),
        ]);

        assert_eq!(
            actions.len(),
            1,
            "two writes under the same run collapse to one refresh; got {:?}",
            changed_paths(&actions)
        );
    }

    /// Phase 31 (D-03): a write under the legacy `meta-manager/runs/` directory emits
    /// nothing, at any depth, so a run a previous version left on disk cannot cause a
    /// tail or a re-parse.
    #[test]
    fn a_legacy_runs_path_emits_no_event() {
        let root = PathBuf::from(ROOT);
        let run = format!(".planning/meta-manager/runs/{RUN}");
        let actions = fold(&[
            root.join(".planning/meta-manager/runs/.gitignore"),
            root.join(".planning/meta-manager/runs/active"),
            root.join(&run),
            root.join(format!("{run}/journal.jsonl")),
            root.join(format!("{run}/run.json")),
        ]);
        assert!(
            actions.is_empty(),
            "legacy run paths are inert; got {:?}",
            changed_paths(&actions)
        );
    }

    #[test]
    fn a_driver_path_and_a_planning_path_emit_two_events_for_one_root() {
        let root = PathBuf::from(ROOT);
        let state_md = root.join(".planning/STATE.md");
        let journal = root.join(format!(".planning/meta-manager/drivers/{RUN}/DIRECTION.md"));

        // Planning first — the ordering the old shape happened to survive.
        let actions = fold(&[state_md.clone(), journal.clone()]);
        assert_eq!(
            changed_paths(&actions),
            vec![state_md.as_path(), journal.as_path()]
        );

        for action in &actions {
            let Action::FileChanged { project_path, .. } = action else {
                unreachable!()
            };
            assert_eq!(
                project_path, &root,
                "both events name the same project root"
            );
        }

        // Two planning writes for one root still collapse to one, which is the
        // half of the old behaviour worth keeping.
        let collapsed = fold(&[state_md, root.join(".planning/ROADMAP.md")]);
        assert_eq!(collapsed.len(), 1);
    }

    #[test]
    fn an_ignored_drivers_path_emits_no_event() {
        let root = PathBuf::from(ROOT);
        let run = ".planning/meta-manager/drivers/20261020-a";
        let actions = fold(&[
            root.join(format!("{run}/state.json")),
            root.join(format!("{run}/.DIRECTION.md.fm.abc123")),
            root.join(format!("{run}/.DIRECTION.md.edit")),
            root.join(format!("{run}/launcher.lock")),
            root.join(format!("{run}/DIRECTION.lock")),
            root.join(".planning/meta-manager/drivers"),
        ]);
        assert!(
            actions.is_empty(),
            "an Ignored path must not become an action; got {:?}",
            changed_paths(&actions)
        );
    }

    #[test]
    fn a_runs_log_then_direction_emit_one_action_for_that_run() {
        let root = PathBuf::from(ROOT);
        let run = ".planning/meta-manager/drivers/20261020-a";
        let log = root.join(format!("{run}/LOG.md"));
        let actions = fold(&[
            log.clone(),
            root.join(format!("{run}/state.json")),
            root.join(format!("{run}/DIRECTION.md")),
        ]);
        assert_eq!(
            changed_paths(&actions),
            vec![log.as_path()],
            "two files of one run collapse to one refresh, and state.json adds none"
        );

        // A second run is a second refresh; a planning write beside them survives.
        let other = root.join(".planning/meta-manager/drivers/20261020-b/DIRECTION.md");
        let state_md = root.join(".planning/STATE.md");
        let actions = fold(&[log.clone(), other.clone(), state_md.clone()]);
        assert_eq!(
            changed_paths(&actions),
            vec![log.as_path(), other.as_path(), state_md.as_path()]
        );
    }

    #[test]
    fn paths_outside_a_planning_directory_emit_nothing() {
        let actions = fold(&[
            PathBuf::from("/home/user/projects/myapp/src/main.rs"),
            PathBuf::from("/etc/passwd"),
        ]);
        assert!(actions.is_empty(), "got {:?}", changed_paths(&actions));
    }

    #[test]
    fn only_open_read_and_close_without_write_are_ignored() {
        use notify::event::{CreateKind, DataChange, MetadataKind, RemoveKind, RenameMode};
        let cases = [
            (EventKind::Access(AccessKind::Open(AccessMode::Any)), false),
            (
                EventKind::Access(AccessKind::Open(AccessMode::Write)),
                false,
            ),
            (EventKind::Access(AccessKind::Read), false),
            (EventKind::Access(AccessKind::Any), false),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Read)),
                false,
            ),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Write)),
                true,
            ),
            (EventKind::Create(CreateKind::File), true),
            (EventKind::Create(CreateKind::Folder), true),
            (EventKind::Modify(ModifyKind::Data(DataChange::Any)), true),
            (
                EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
                true,
            ),
            (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), true),
            (EventKind::Remove(RemoveKind::File), true),
            (EventKind::Any, true),
            (EventKind::Other, true),
        ];
        for (kind, counts) in cases {
            assert_eq!(changes_something(&kind), counts, "{kind:?}");
        }
    }

    fn event(kind: EventKind, path: &str) -> DebouncedEvent {
        DebouncedEvent::new(
            notify::Event::new(kind).add_path(PathBuf::from(path)),
            std::time::Instant::now(),
        )
    }

    /// The queue overflow arrives without a path, so the paths beside it cannot say
    /// what else was lost: every root is watched anew, and reported when a file in it
    /// has changed. Reading a file is no change.
    #[test]
    fn an_overflow_reports_the_roots_that_changed() {
        let overflow = DebouncedEvent::new(
            notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            std::time::Instant::now(),
        );
        let write = event(
            EventKind::Create(notify::event::CreateKind::File),
            "/a/.planning/STATE.md",
        );
        let (actions, mut requests) = sort_batch(&[overflow, write.clone()]);
        assert!(actions.is_empty());
        assert!(matches!(requests.as_slice(), [Request::Rescan]));

        let (actions, none) = sort_batch(&[write]);
        assert_eq!(
            changed_paths(&actions),
            vec![Path::new("/a/.planning/STATE.md")]
        );
        assert!(none.is_empty());

        let mut rig = Rig::new(&["a", "b", "c"], Duration::from_secs(60));
        let file = |name: &str| rig.dir(name).join("STATE.md");
        let (a, b, c) = (file("a"), file("b"), file("c"));
        for file in [&a, &b, &c] {
            std::fs::write(file, "old").unwrap();
        }
        // Older than what `watch` allows for the coarse clock.
        std::thread::sleep(Duration::from_millis(100));
        for name in ["a", "b", "c"] {
            rig.watcher.watch(&rig.dir(name)).unwrap();
        }
        rig.wait_for_calls(3);
        std::fs::read(&a).unwrap();
        std::fs::write(&b, "new").unwrap();
        std::fs::remove_file(&c).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        rig.watcher.request(requests.remove(0)).unwrap();
        assert_eq!(rig.next(), Some(rig.dir("b")));
        assert_eq!(rig.next(), Some(rig.dir("c")));
        assert_eq!(rig.calls().len(), 6, "every root was watched anew");

        // The next one reports only what came after it.
        std::fs::write(&a, "new").unwrap();
        rig.watcher.request(Request::Rescan).unwrap();
        assert_eq!(rig.next(), Some(rig.dir("a")));
        rig.watcher.request(Request::Stop).unwrap();
        let more = rig.rx.blocking_recv();
        assert!(more.is_none(), "one report each, not {more:?}");
        assert_eq!(
            classify_change(rig.tmp.path(), &rig.tmp.path().join(".planning")),
            ChangeKind::Planning,
            "a whole-directory report must be a re-parse"
        );
    }

    #[test]
    fn a_removed_or_renamed_planning_directory_is_passed_to_the_worker() {
        use notify::event::{RemoveKind, RenameMode};
        for (kind, path, gone) in [
            (EventKind::Remove(RemoveKind::Folder), "/a/.planning", true),
            (
                EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                "/a/.planning",
                true,
            ),
            (
                EventKind::Remove(RemoveKind::Folder),
                "/a/.planning/phases",
                false,
            ),
        ] {
            let (actions, requests) = sort_batch(&[event(kind, path)]);
            assert_eq!(actions.len(), 1, "{kind:?} {path}");
            assert_eq!(
                matches!(requests.as_slice(), [Request::Gone(dir)] if dir == Path::new(path)),
                gone,
                "{kind:?} {path}"
            );
        }
    }

    /// What the fake backend was asked, and the gate that holds it.
    #[derive(Default)]
    struct FakeState {
        calls: Mutex<Vec<(&'static str, PathBuf)>>,
        closed: Mutex<bool>,
        opened: Condvar,
        /// Directories the system does not let us watch.
        refused: Mutex<BTreeSet<PathBuf>>,
    }

    struct FakeBackend(Arc<FakeState>);

    impl FakeBackend {
        fn call(&self, what: &'static str, dir: &Path) -> notify::Result<()> {
            let mut closed = self.0.closed.lock().unwrap();
            while *closed {
                closed = self.0.opened.wait(closed).unwrap();
            }
            self.0.calls.lock().unwrap().push((what, dir.to_path_buf()));
            Ok(())
        }
    }

    impl Backend for FakeBackend {
        fn watch(&mut self, dir: &Path) -> notify::Result<()> {
            self.call("watch", dir)?;
            if self.0.refused.lock().unwrap().contains(dir) {
                return Err(notify::Error::generic("no space left"));
            }
            Ok(())
        }
        fn unwatch(&mut self, dir: &Path) -> notify::Result<()> {
            self.call("unwatch", dir)
        }
    }

    /// A watcher on a fake backend, and real directories for it.
    struct Rig {
        tmp: tempfile::TempDir,
        fake: Arc<FakeState>,
        watcher: FileWatcher,
        rx: tokio::sync::mpsc::UnboundedReceiver<Action>,
    }

    impl Rig {
        fn new(projects: &[&str], check_every: Duration) -> Rig {
            Rig::polling(projects, check_every, Duration::from_secs(60))
        }
        fn polling(projects: &[&str], check_every: Duration, poll_every: Duration) -> Rig {
            let tmp = tempfile::tempdir().unwrap();
            for name in projects {
                std::fs::create_dir_all(tmp.path().join(name).join(".planning")).unwrap();
            }
            // Past the slack `watch` allows for the coarse file clock.
            std::thread::sleep(Duration::from_millis(60));
            let fake = Arc::new(FakeState::default());
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            let watcher = FileWatcher::start(
                FakeBackend(Arc::clone(&fake)),
                mpsc::channel(),
                tx,
                check_every,
                poll_every,
            )
            .unwrap();
            Rig {
                tmp,
                fake,
                watcher,
                rx,
            }
        }
        fn dir(&self, name: &str) -> PathBuf {
            self.tmp.path().join(name).join(".planning")
        }
        fn calls(&self) -> Vec<(&'static str, PathBuf)> {
            self.fake.calls.lock().unwrap().clone()
        }
        fn gate(&self, closed: bool) {
            *self.fake.closed.lock().unwrap() = closed;
            self.fake.opened.notify_all();
        }
        fn refuse(&self, dir: &Path, refused: bool) {
            let mut all = self.fake.refused.lock().unwrap();
            if refused {
                all.insert(dir.to_path_buf());
            } else {
                all.remove(dir);
            }
        }
        /// The next action must be the failure to watch `dir`.
        fn expect_watch_failed(&mut self, dir: &Path) {
            let end = std::time::Instant::now() + LONG;
            loop {
                match self.rx.try_recv() {
                    Ok(Action::WatchFailed {
                        project_path,
                        error,
                    }) => {
                        assert_eq!(Some(project_path.as_path()), dir.parent());
                        assert!(error.contains("no space left"), "{error}");
                        return;
                    }
                    Ok(other) => panic!("expected WatchFailed, got {other:?}"),
                    Err(_) => assert!(std::time::Instant::now() < end, "no WatchFailed"),
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn wait_for_calls(&self, n: usize) {
            let end = std::time::Instant::now() + LONG;
            while self.calls().len() < n {
                assert!(std::time::Instant::now() < end, "{:?}", self.calls());
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        fn next(&mut self) -> Option<PathBuf> {
            next(&mut self.rx, LONG)
        }
    }

    const LONG: Duration = Duration::from_secs(20);

    fn next(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        limit: Duration,
    ) -> Option<PathBuf> {
        let end = std::time::Instant::now() + limit;
        loop {
            match rx.try_recv() {
                Ok(Action::FileChanged { changed_path, .. }) => return Some(changed_path),
                Ok(other) => panic!("the watcher must only send FileChanged, got {other:?}"),
                Err(_) if std::time::Instant::now() >= end => return None,
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    #[test]
    fn watch_returns_while_the_backend_is_blocked() {
        let rig = Rig::new(&["a", "b"], Duration::from_secs(60));
        let (a, b) = (rig.dir("a"), rig.dir("b"));
        rig.gate(true);
        let Rig {
            tmp: _tmp,
            fake,
            mut watcher,
            rx: _rx,
        } = rig;
        // On a thread, so that a blocking call fails the test instead of hanging it.
        let (done, returned) = mpsc::channel();
        let dirs = (a.clone(), b.clone());
        std::thread::spawn(move || {
            watcher.watch(&dirs.0).unwrap();
            watcher.watch(&dirs.1).unwrap();
            watcher.unwatch(&dirs.0).unwrap();
            done.send(watcher).unwrap();
        });
        let _watcher = returned
            .recv_timeout(LONG)
            .expect("watch or unwatch waited for the backend");
        assert!(fake.calls.lock().unwrap().is_empty());

        *fake.closed.lock().unwrap() = false;
        fake.opened.notify_all();
        let end = std::time::Instant::now() + LONG;
        while fake.calls.lock().unwrap().len() < 3 {
            assert!(std::time::Instant::now() < end, "the work never arrived");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            *fake.calls.lock().unwrap(),
            [("watch", a.clone()), ("watch", b), ("unwatch", a)]
        );
    }

    #[test]
    fn watching_a_watched_directory_again_reaches_the_backend_once() {
        let mut rig = Rig::new(&["a", "b"], Duration::from_secs(60));
        let (a, b) = (rig.dir("a"), rig.dir("b"));
        for _ in 0..3 {
            rig.watcher.watch(&a).unwrap();
        }
        rig.watcher.watch(&b).unwrap();
        rig.wait_for_calls(2);
        assert_eq!(rig.calls(), [("watch", a), ("watch", b)]);
        assert_eq!(next(&mut rig.rx, Duration::from_millis(200)), None);
    }

    /// `watch` returns before the kernel watch exists, and a write in between makes no
    /// event.
    #[test]
    fn a_change_made_before_the_watch_is_up_is_reported() {
        let mut rig = Rig::new(&["a", "b"], Duration::from_secs(60));
        let (a, b) = (rig.dir("a"), rig.dir("b"));
        rig.gate(true);
        rig.watcher.watch(&a).unwrap();
        rig.watcher.watch(&b).unwrap();
        std::fs::write(b.join("STATE.md"), "x").unwrap();
        rig.gate(false);
        assert_eq!(rig.next(), Some(b));
        assert_eq!(next(&mut rig.rx, Duration::from_millis(200)), None);
    }

    #[test]
    fn a_directory_that_appears_later_is_watched_and_reported() {
        let mut rig = Rig::new(&[], Duration::from_millis(20));
        let dir = rig.dir("later");
        rig.watcher.watch(&dir).unwrap();
        assert_eq!(next(&mut rig.rx, Duration::from_millis(200)), None);
        assert!(rig.calls().is_empty());
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(rig.next(), Some(dir.clone()));
        assert_eq!(rig.calls(), [("watch", dir)]);
    }

    /// Short enough to wait for, longer than the slack of the file clock.
    const POLL: Duration = Duration::from_millis(60);

    /// The system may refuse to watch a directory (the inotify limit, an unreadable
    /// subdirectory). Its changes are then found by looking.
    #[test]
    fn a_change_in_a_refused_directory_is_reported() {
        let mut rig = Rig::polling(&["a"], Duration::from_secs(60), POLL);
        let a = rig.dir("a");
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        rig.wait_for_calls(1);
        std::fs::write(a.join("STATE.md"), "x").unwrap();
        rig.expect_watch_failed(&a);
        assert_eq!(rig.next(), Some(a));
    }

    #[test]
    fn a_refused_directory_is_announced_once_and_not_reported_without_a_change() {
        let mut rig = Rig::polling(&["a"], Duration::from_secs(60), POLL);
        let a = rig.dir("a");
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        rig.expect_watch_failed(&a);
        // Asking again changes nothing: it is taken care of.
        rig.watcher.watch(&a).unwrap();
        rig.wait_for_calls(6);
        // `next` panics on a second WatchFailed.
        assert_eq!(next(&mut rig.rx, Duration::from_millis(200)), None);
    }

    #[test]
    fn requests_do_not_postpone_the_look_at_a_refused_directory() {
        let mut rig = Rig::polling(&["a", "b"], Duration::from_secs(60), POLL);
        let (a, b) = (rig.dir("a"), rig.dir("b"));
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        let end = std::time::Instant::now() + LONG;
        let looked = |rig: &Rig| rig.calls().iter().filter(|(_, dir)| *dir == a).count();
        while looked(&rig) < 3 {
            assert!(std::time::Instant::now() < end, "{:?}", rig.calls().len());
            rig.watcher.watch(&b).unwrap();
            std::thread::sleep(POLL / 10);
        }
    }

    #[test]
    fn a_refused_directory_is_watched_again_when_that_becomes_possible() {
        let mut rig = Rig::polling(&["a"], Duration::from_secs(60), POLL);
        let a = rig.dir("a");
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        rig.expect_watch_failed(&a);
        // Hold the worker in its next attempt, and change a file before that succeeds.
        rig.gate(true);
        std::thread::sleep(POLL * 3);
        std::fs::write(a.join("STATE.md"), "x").unwrap();
        rig.refuse(&a, false);
        rig.gate(false);
        assert_eq!(rig.next(), Some(a.clone()));
        let calls = rig.calls().len();
        std::fs::write(a.join("STATE.md"), "y").unwrap();
        assert_eq!(next(&mut rig.rx, POLL * 5), None, "still checked by hand");
        assert_eq!(rig.calls().len(), calls);

        // It counts as watched, so letting go of it reaches the backend.
        rig.watcher.unwatch(&a).unwrap();
        rig.wait_for_calls(calls + 1);
        assert_eq!(rig.calls().last(), Some(&("unwatch", a)));
    }

    /// A failed watch can leave a part of the tree watched.
    #[test]
    fn unwatching_a_refused_directory_ends_the_checks_and_reaches_the_backend() {
        let mut rig = Rig::polling(&["a"], Duration::from_secs(60), POLL);
        let a = rig.dir("a");
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        rig.expect_watch_failed(&a);
        rig.watcher.unwatch(&a).unwrap();
        let end = std::time::Instant::now() + LONG;
        while rig.calls().last() != Some(&("unwatch", a.clone())) {
            assert!(std::time::Instant::now() < end, "{:?}", rig.calls());
            std::thread::sleep(Duration::from_millis(2));
        }
        let calls = rig.calls();
        std::fs::write(a.join("STATE.md"), "x").unwrap();
        assert_eq!(next(&mut rig.rx, POLL * 5), None);
        assert_eq!(rig.calls(), calls);
    }

    #[test]
    fn a_refused_directory_that_is_deleted_is_reported_and_taken_up_again() {
        let mut rig = Rig::polling(&["a"], Duration::from_millis(20), POLL);
        let a = rig.dir("a");
        rig.refuse(&a, true);
        rig.watcher.watch(&a).unwrap();
        rig.expect_watch_failed(&a);
        std::fs::remove_dir(&a).unwrap();
        assert_eq!(rig.next(), Some(a.clone()), "gone");
        rig.refuse(&a, false);
        std::fs::create_dir(&a).unwrap();
        assert_eq!(rig.next(), Some(a), "back");
    }

    #[test]
    fn dropping_the_handle_ends_the_worker() {
        let rig = Rig::new(&["a"], Duration::from_secs(60));
        let Rig { fake, watcher, .. } = rig;
        assert_eq!(Arc::strong_count(&fake), 2);
        drop(watcher);
        let end = std::time::Instant::now() + LONG;
        while Arc::strong_count(&fake) > 1 {
            assert!(std::time::Instant::now() < end, "the worker still runs");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Tests with a real inotify watcher.
    #[cfg(target_os = "linux")]
    mod live {
        use super::*;
        use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

        /// Swallow the rest of a burst: until nothing arrives for a second.
        fn drain(rx: &mut UnboundedReceiver<Action>) {
            while next(rx, Duration::from_secs(1)).is_some() {}
        }

        fn tree() -> (tempfile::TempDir, PathBuf) {
            let dir = tempfile::tempdir().unwrap();
            let planning = dir.path().join(".planning");
            for sub in ["phases/01-a", "phases/02-b", "quick/x"] {
                std::fs::create_dir_all(planning.join(sub)).unwrap();
                std::fs::write(planning.join(sub).join("PLAN.md"), "plan").unwrap();
            }
            std::fs::write(planning.join("STATE.md"), "state").unwrap();
            (dir, planning)
        }

        fn read_everything(dir: &Path) -> usize {
            let mut read = 0;
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    read += read_everything(&path);
                } else {
                    std::fs::read(&path).unwrap();
                    read += 1;
                }
            }
            read
        }

        /// Write until the watcher answers, so a test starts from a live watch.
        fn wait_until_watched(planning: &Path, rx: &mut UnboundedReceiver<Action>) {
            let end = std::time::Instant::now() + LONG;
            loop {
                std::fs::write(planning.join("probe"), "x").unwrap();
                if next(rx, Duration::from_millis(500)).is_some() {
                    drain(rx);
                    return;
                }
                assert!(std::time::Instant::now() < end, "the watch never started");
            }
        }

        /// The app's own reads must not come back as changes: that loop re-parsed an
        /// untouched project 47 times in 30 s.
        #[test]
        fn reading_a_watched_tree_sends_nothing() {
            let (_dir, planning) = tree();
            let (tx, mut rx) = unbounded_channel();
            let mut watcher = FileWatcher::new(tx).unwrap();
            watcher.watch(&planning).unwrap();
            wait_until_watched(&planning, &mut rx);

            assert_eq!(read_everything(&planning), 5);
            assert_eq!(next(&mut rx, Duration::from_secs(1)), None);

            // The positive control: the same watcher does report a write.
            std::fs::write(planning.join("phases/01-a/PLAN.md"), "changed").unwrap();
            assert_eq!(
                next(&mut rx, LONG),
                Some(planning.join("phases/01-a/PLAN.md"))
            );
        }

        #[test]
        fn creating_renaming_and_removing_a_file_each_send_a_change() {
            let (_dir, planning) = tree();
            let (tx, mut rx) = unbounded_channel();
            let mut watcher = FileWatcher::new(tx).unwrap();
            watcher.watch(&planning).unwrap();
            wait_until_watched(&planning, &mut rx);

            let (a, b) = (planning.join("quick/a.md"), planning.join("quick/b.md"));
            std::fs::write(&a, "").unwrap();
            assert_eq!(next(&mut rx, LONG), Some(a.clone()), "create");
            drain(&mut rx);
            std::fs::rename(&a, &b).unwrap();
            assert!(next(&mut rx, LONG).is_some(), "rename");
            drain(&mut rx);
            std::fs::remove_file(&b).unwrap();
            assert_eq!(next(&mut rx, LONG), Some(b), "remove");
        }

        #[test]
        fn a_recreated_directory_is_watched_again() {
            let (dir, planning) = tree();
            let (tx, mut rx) = unbounded_channel();
            let mut watcher = FileWatcher::new(tx).unwrap();
            watcher.watch(&planning).unwrap();
            wait_until_watched(&planning, &mut rx);

            // Deleted, then renamed away: notify drops the first watch itself and
            // keeps a stale one on the second.
            for round in 0..2 {
                if round == 0 {
                    std::fs::remove_dir_all(&planning).unwrap();
                } else {
                    std::fs::rename(&planning, dir.path().join("old")).unwrap();
                }
                assert!(next(&mut rx, LONG).is_some(), "round {round}: gone");
                drain(&mut rx);
                std::fs::create_dir_all(planning.join("phases")).unwrap();
                assert_eq!(next(&mut rx, LONG), Some(planning.clone()));
                drain(&mut rx);
                let file = planning.join("phases/new.md");
                std::fs::write(&file, "x").unwrap();
                assert_eq!(next(&mut rx, LONG), Some(file), "round {round}: live again");
                drain(&mut rx);
            }
        }
    }
}
