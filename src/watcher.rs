// STATE-05: GSD hooks could push state updates via FIFO, signal, or socket.
// However, file-watching already covers all state change scenarios since GSD
// writes to .planning/ files on every state transition. Hook-based push adds
// complexity without meaningful benefit. The EventBus architecture supports
// adding additional event sources if hooks are ever needed.

use crate::action::Action;
use crate::journal::{classify_change, ChangeKind};
use notify::event::{AccessKind, AccessMode, EventKind};
use notify::RecursiveMode;
use notify_debouncer_full::{
    new_debouncer, DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache,
};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// The watched `.planning/` directories, shared with the debouncer's callback.
type Roots = Arc<Mutex<BTreeSet<PathBuf>>>;

/// Watches `.planning/` directories for filesystem changes and sends
/// `Action::FileChanged` events through the EventBus channel.
pub struct FileWatcher {
    debouncer: Debouncer<notify::RecommendedWatcher, RecommendedCache>,
    roots: Roots,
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

/// The actions one debounce batch stands for.
///
/// When the kernel's event queue overflowed, events are missing and nobody knows
/// which, so every watched directory is reported as changed instead. Without that a
/// missed write would never be repaired: nothing re-parses an unchanged project.
fn actions_for(events: &[DebouncedEvent], roots: &BTreeSet<PathBuf>) -> Vec<Action> {
    if events.iter().any(|event| event.need_rescan()) {
        return roots.iter().filter_map(|dir| root_changed(dir)).collect();
    }
    let paths = events
        .iter()
        .filter(|event| changes_something(&event.kind))
        .flat_map(|event| event.paths.iter());
    batch_actions(paths.map(PathBuf::as_path))
}

/// The change event for a whole `.planning/` directory. It classifies as a planning
/// change, which is a full re-parse.
fn root_changed(planning_dir: &Path) -> Option<Action> {
    Some(Action::FileChanged {
        project_path: planning_dir.parent()?.to_path_buf(),
        changed_path: planning_dir.to_path_buf(),
    })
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
    pub fn new(tx: UnboundedSender<Action>) -> anyhow::Result<Self> {
        let roots = Roots::default();
        let watched = Arc::clone(&roots);
        let debouncer = new_debouncer(
            Duration::from_millis(200),
            None,
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    let actions = {
                        let watched = watched.lock().unwrap_or_else(PoisonError::into_inner);
                        actions_for(&events, &watched)
                    };
                    for action in actions {
                        let _ = tx.send(action);
                    }
                }
                Err(errors) => {
                    for error in errors {
                        tracing::warn!("File watcher error: {}", error);
                    }
                }
            },
        )?;

        Ok(Self { debouncer, roots })
    }

    fn roots(&self) -> std::sync::MutexGuard<'_, BTreeSet<PathBuf>> {
        self.roots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start watching a `.planning/` directory recursively.
    pub fn watch(&mut self, planning_dir: &Path) -> anyhow::Result<()> {
        self.debouncer
            .watch(planning_dir, RecursiveMode::Recursive)
            .map_err(|e| {
                tracing::warn!("Failed to watch {}: {}", planning_dir.display(), e);
                anyhow::anyhow!("Failed to watch {}: {}", planning_dir.display(), e)
            })?;
        self.roots().insert(planning_dir.to_path_buf());
        Ok(())
    }

    /// Stop watching a `.planning/` directory.
    pub fn unwatch(&mut self, planning_dir: &Path) -> anyhow::Result<()> {
        self.roots().remove(planning_dir);
        self.debouncer.unwatch(planning_dir).map_err(|e| {
            tracing::warn!("Failed to unwatch {}: {}", planning_dir.display(), e);
            anyhow::anyhow!("Failed to unwatch {}: {}", planning_dir.display(), e)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
        use notify::event::{
            CreateKind, DataChange, MetadataKind, ModifyKind, RemoveKind, RenameMode,
        };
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
    /// what else was lost: every root is reported once.
    #[test]
    fn an_overflow_reports_every_watched_root() {
        let roots: BTreeSet<PathBuf> = ["/a/.planning", "/b/.planning"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let overflow = DebouncedEvent::new(
            notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            std::time::Instant::now(),
        );
        let write = event(
            EventKind::Create(notify::event::CreateKind::File),
            "/a/.planning/STATE.md",
        );

        let actions = actions_for(&[overflow, write.clone()], &roots);
        assert_eq!(
            changed_paths(&actions),
            vec![Path::new("/a/.planning"), Path::new("/b/.planning")]
        );
        assert_eq!(
            classify_change(Path::new("/a"), Path::new("/a/.planning")),
            ChangeKind::Planning,
            "a whole-directory report must be a re-parse"
        );

        let actions = actions_for(&[write], &roots);
        assert_eq!(
            changed_paths(&actions),
            vec![Path::new("/a/.planning/STATE.md")]
        );
    }

    /// Tests with a real inotify watcher.
    #[cfg(target_os = "linux")]
    mod live {
        use super::*;
        use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

        pub(super) const LONG: Duration = Duration::from_secs(20);

        pub(super) fn next(rx: &mut UnboundedReceiver<Action>, limit: Duration) -> Option<PathBuf> {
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

        /// Swallow the rest of a burst: until nothing arrives for a second.
        pub(super) fn drain(rx: &mut UnboundedReceiver<Action>) {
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
        pub(super) fn wait_until_watched(planning: &Path, rx: &mut UnboundedReceiver<Action>) {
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
    }
}
