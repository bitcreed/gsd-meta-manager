//! How the TUI starts: a first frame from the registry alone, then everything
//! else in the background (quick 261222-ih3).
//!
//! `src/main.rs` calls these in order:
//!
//! 1. `App::new` reads `config.json`, [`App::resolve_launch`] finds the launch
//!    target.
//! 2. [`App::prepare_first_frame`] opens it. Then the first frame is drawn. No
//!    project file was read so far (D-01).
//! 3. [`App::start_loader`] queues the projects: the launch target first, then
//!    the others ([`crate::loader`]).
//! 4. [`App::start_housekeeping`] starts the work that is not about a project's
//!    state, on detached threads (D-05): stale worktree entries, the installed
//!    gsd-core, running sessions, the file watcher.
//!
//! Each step answers with an `Action`; `App::update` delegates those here.
//! Detached std threads rather than tokio blocking tasks, because the runtime
//! waits on exit for every blocking task that has started and `q` must be
//! instant.

use crate::action::Action;
use crate::app::App;
use crate::config::{self, Config};
use crate::launch_target::{self, LaunchTargetError};
use crate::loader::BACKGROUND_THREAD_PREFIX;
use crate::registry;
use crate::state_reader::gsd_install::{detect_gsd_install, GsdInstallStatus, InstallRoots};
use crate::state_reader::summary::ProjectSummary;
use crate::state_reader::ProjectState;
use crate::ui::screens::AppContext;
use crate::watcher::FileWatcher;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Instant;

impl App {
    /// Resolve the command line's project target to a registered alias,
    /// registering an unregistered GSD project folder on the way.
    ///
    /// The outer error is a registry that cannot be read or written, the inner
    /// one a target that names no project.
    ///
    /// Stale git-worktree entries are pruned in the background after the first
    /// frame. Only when one could change this answer is that done here first: the
    /// target resolved to such an entry, or registering the folder was refused
    /// (a stale entry may hold its alias). On the normal way only the one resolved
    /// path is probed [inferred].
    pub fn resolve_launch(
        &mut self,
        target: &str,
        cwd: &Path,
    ) -> anyhow::Result<Result<String, LaunchTargetError>> {
        let first = self.resolve_or_register(target, cwd)?;
        let pruning_may_change_it = match &first {
            Ok(alias) => registry::is_prunable_worktree_entry(&self.ctx.config, alias),
            Err(LaunchTargetError::Unregistered { .. }) => true,
            // Pruning only removes entries, so it cannot make a target appear.
            Err(LaunchTargetError::NotFound { .. }) => false,
        };
        if !pruning_may_change_it {
            return Ok(first);
        }
        let (config, _pruned) = registry::load_config_pruning_worktrees(&self.ctx.config_path)?;
        self.ctx.config = config;
        self.resolve_or_register(target, cwd)
    }

    fn resolve_or_register(
        &mut self,
        target: &str,
        cwd: &Path,
    ) -> anyhow::Result<Result<String, LaunchTargetError>> {
        let refused = match launch_target::resolve_launch_target(&self.ctx.config, target, cwd) {
            Err(LaunchTargetError::Unregistered { target, path }) => (target, path),
            answer => return Ok(answer),
        };
        let (target, path) = refused;
        // Applied to `config.json` as it is on disk now (quick 261125-kfc), not
        // written from the copy `App::new` loaded. The result goes straight into
        // `ctx.config`, not through `adopt_config`: nothing per project exists yet.
        let (fresh, Ok(registered)) = config::update_config(&self.ctx.config_path, |config| {
            Ok::<_, Infallible>(launch_target::auto_register(config, &path))
        })?;
        self.ctx.config = fresh;
        Ok(registered.ok_or(LaunchTargetError::Unregistered { target, path }))
    }

    /// Everything the first frame needs, from the registry alone: every project
    /// is marked as loading and the launch target's view is open.
    ///
    /// The view opens through the overview's own Enter path, so Esc behaves as if
    /// the user had drilled in (quick 260930-vvk, D-05).
    pub fn prepare_first_frame(&mut self, launch: Option<&str>) {
        self.ctx.loads.pending = self.ctx.config.projects.keys().cloned().collect();
        self.ctx.loads.unranked = self.ctx.loads.pending.clone();
        self.ctx.recompute_filtered_aliases();
        let Some(alias) = launch else {
            return;
        };
        if self.open_project_view(alias) {
            return;
        }
        let shown = crate::text::render_for_terminal(alias);
        tracing::warn!("launch target {shown} resolved but its project view could not be opened");
        self.ctx.status_message =
            Some((format!("Could not open project '{shown}'"), Instant::now()));
    }

    /// Queue every project for its first load, the launch target in front. One
    /// submission, so no worker takes another project before the promotion.
    pub fn start_loader(&mut self, launch: Option<&str>) {
        let stale_days = self.ctx.config.preferences.owner_stale_days();
        let projects = self.ctx.projects_launch_first(launch);
        let Some(loader) = self.ctx.loader() else {
            return;
        };
        loader.submit(|queue| {
            for (alias, root) in &projects {
                queue.request_summary(alias, root, stale_days);
                queue.request_initial(alias, root, stale_days);
            }
            if let Some(alias) = launch {
                queue.promote(alias);
            }
        });
    }

    /// Start what is not about any one project's state. Nothing here blocks.
    pub fn start_housekeeping(&self, launch: Option<&str>) {
        // The one-off cleanup writes, so it stays on the blocking pool, whose
        // started tasks finish before the process ends.
        self.start_oneoff_recycle();
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };

        let registered = self.ctx.config.clone();
        let probes = tx.clone();
        spawn_detached("probes", move || {
            // Only probed here: the registry is written on the UI thread alone.
            let entries = registry::prune_worktree_entries(&mut registered.clone())
                .into_iter()
                .map(|entry| (entry.alias, entry.path))
                .collect();
            let _ = probes.send(Action::WorktreesPruned { entries });
            let global = detect_gsd_install(None, &InstallRoots::from_env());
            let _ = probes.send(Action::InstallDetected { global });
            let sessions = crate::session_detector::detect_sessions();
            let _ = probes.send(Action::SessionsDetected { sessions });
        });

        let projects = self.ctx.projects_launch_first(launch);
        let slot = self.ctx.loads.watcher_slot.clone();
        spawn_detached("watch", move || {
            let result = watch_all(&tx, projects).map(|(watcher, watched)| {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(watcher);
                watched
            });
            let _ = tx.send(Action::WatcherReady { result });
        });
    }

    /// `InitialStateLoaded`: store a project's first state, silently, and ask for
    /// its owner digest.
    ///
    /// A state that is already there is newer and stays: a re-parse brought it, or
    /// an edit of the queue, which brings no digest.
    pub(crate) fn on_initial_state(&mut self, alias: &str, state: ProjectState) {
        if !self.ctx.is_registered_at(alias, &state.project_root) {
            return;
        }
        let root = state.project_root.clone();
        if !self.ctx.project_states.contains_key(alias) {
            // Without a state there was no digest of this project: one that is here
            // belongs to an earlier registration of the alias, and would refuse the
            // new one.
            self.ctx.owner_digests.remove(alias);
            self.ctx.owner_digest_failed.remove(alias);
            self.ctx.project_states.insert(alias.to_string(), state);
        }
        self.settle_first_load(alias);
        if self.ctx.owner_state_unavailable(alias) {
            // No digest will come for a folder that is gone (WR-01).
            self.ctx.loads.unranked.remove(alias);
        } else if !self.ctx.owner_digests.contains_key(alias) {
            self.ctx.schedule_owner_digest(alias, &root);
        }
        self.ctx.recompute_filtered_aliases();
        crate::ui::screens::inbox::reanchor(&mut self.ctx);
        self.needs_redraw = true;
    }

    /// A first state for `alias` arrived, by whichever route: it is neither
    /// loading nor failed any more.
    pub(crate) fn settle_first_load(&mut self, alias: &str) {
        self.ctx.loads.pending.remove(alias);
        self.ctx.loads.failed.remove(alias);
        self.ctx.loads.summaries.remove(alias);
        crate::ui::screens::detail::open_docs_when_loaded(alias, &mut self.ctx);
    }

    /// `ProjectSummaryLoaded`: early values for a row that has none. One that comes
    /// after the full state is stale and is dropped.
    pub(crate) fn on_summary(&mut self, alias: &str, summary: ProjectSummary) {
        if !self.ctx.is_registered_at(alias, &summary.project_root)
            || self.ctx.project_states.contains_key(alias)
        {
            return;
        }
        self.ctx.loads.summaries.insert(alias.to_string(), summary);
        self.ctx.recompute_filtered_aliases();
        self.needs_redraw = true;
    }

    /// `ProjectLoadFailed`: the parse panicked. An earlier state stays on screen;
    /// without one the project reads `load failed` until a later parse succeeds.
    pub(crate) fn on_load_failed(&mut self, alias: &str, root: &Path) {
        if !self.ctx.is_registered_at(alias, root) || self.ctx.project_states.contains_key(alias) {
            return;
        }
        self.ctx.loads.pending.remove(alias);
        self.ctx.loads.unranked.remove(alias);
        self.ctx.loads.failed.insert(alias.to_string());
        // No digest is on its way either: the inbox says `unreadable`.
        self.ctx.owner_digest_failed.insert(alias.to_string());
        self.ctx.recompute_filtered_aliases();
        self.needs_redraw = true;
    }

    /// `WorktreesPruned`: remove the probed entries from the registry, as it is on
    /// disk now. An alias that points elsewhere by now is kept.
    pub(crate) fn on_worktrees_pruned(&mut self, entries: &[(String, PathBuf)]) {
        if entries.is_empty() {
            return;
        }
        let prune = |config: &mut Config| {
            for (alias, path) in entries {
                if config.projects.get(alias).is_some_and(|p| p.path == *path) {
                    config.projects.remove(alias);
                    // RAW alias: a log line is a machine record.
                    tracing::warn!(
                        alias = %alias,
                        path = %path.display(),
                        "registry: pruned worktree entry from config",
                    );
                }
            }
        };
        let fresh = match config::update_config(&self.ctx.config_path, |config| {
            prune(config);
            Ok::<_, Infallible>(())
        }) {
            Ok((fresh, _)) => fresh,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "registry: failed to save config after pruning worktree entries",
                );
                let mut fresh = self.ctx.config.clone();
                prune(&mut fresh);
                fresh
            }
        };
        self.ctx.adopt_config(fresh);
        self.needs_redraw = true;
    }

    /// `WatcherReady`: take the watcher over, bring it in line with a registry
    /// that may have changed meanwhile, and re-parse every watched project once.
    ///
    /// The re-parse closes the gap between a project's first parse and its watch:
    /// a file changed in between would otherwise stay unseen until the next change
    /// [inferred].
    pub(crate) fn on_watcher_ready(&mut self, result: Result<Vec<(String, PathBuf)>, String>) {
        let watched = match result {
            Ok(watched) => watched,
            Err(e) => {
                tracing::error!(error = %e, "file watcher could not be created");
                self.ctx.status_message = Some((
                    format!("File watching unavailable, changes will not show: {e}"),
                    Instant::now(),
                ));
                self.needs_redraw = true;
                return;
            }
        };
        let watcher = self
            .ctx
            .loads
            .watcher_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(mut watcher) = watcher else {
            return;
        };

        let projects = &self.ctx.config.projects;
        for (_, root) in &watched {
            if !projects.values().any(|p| p.path == *root) {
                let _ = watcher.unwatch(&root.join(".planning"));
            }
        }
        for (alias, project) in projects {
            let known = watched.iter().any(|(_, root)| *root == project.path);
            if known || watch_project(&mut watcher, &project.path) {
                self.reparse_pending.insert(alias.clone());
            }
        }
        self.ctx.watcher = Some(watcher);
    }

    /// Post the startup line about the installed gsd-core once the global install
    /// is known and the startup batch has drained: project-local installs come
    /// from the loaded states. It waits for a visible message to expire rather
    /// than replace it [inferred].
    pub(crate) fn announce_install_when_due(&mut self) {
        if !self.ctx.loads.pending.is_empty() || self.ctx.status_message.is_some() {
            return;
        }
        if let Some(global) = self.ctx.loads.install.take() {
            self.announce_gsd_install_with(&global);
        }
    }

    /// `InstallDetected`.
    pub(crate) fn on_install_detected(&mut self, global: GsdInstallStatus) {
        self.ctx.loads.install = Some(global);
        self.announce_install_when_due();
    }
}

impl AppContext {
    /// Every registered `(alias, root)`, the launch target first, the others in
    /// the dashboard's alphabetical order.
    fn projects_launch_first(&self, launch: Option<&str>) -> Vec<(String, PathBuf)> {
        let mut projects: Vec<(String, PathBuf)> = self
            .config
            .projects
            .iter()
            .map(|(alias, project)| (alias.clone(), project.path.clone()))
            .collect();
        projects.sort_by_cached_key(|(alias, _)| {
            (Some(alias.as_str()) != launch, alias.to_lowercase())
        });
        projects
    }

    /// Whether a background result read from `root` still describes `alias`: the
    /// alias is registered, at that path (T-ih3-05).
    ///
    /// An empty root claims no place. The parser never produces one; a
    /// hand-built `ProjectState::default()` has it.
    pub(crate) fn is_registered_at(&self, alias: &str, root: &Path) -> bool {
        self.config
            .projects
            .get(alias)
            .is_some_and(|project| root.as_os_str().is_empty() || project.path == root)
    }
}

/// Run `task` on a detached thread. Only for work that reads: quitting ends the
/// process in the middle of it.
pub(crate) fn spawn_detached(name: &str, task: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name(format!("{BACKGROUND_THREAD_PREFIX}{name}"))
        .spawn(task);
    if let Err(e) = spawned {
        tracing::error!(thread = name, error = %e, "startup: could not start a thread");
    }
}

/// Watch every project's `.planning/` in the order given. Returns the watcher
/// with the projects it watches.
fn watch_all(
    tx: &tokio::sync::mpsc::UnboundedSender<Action>,
    projects: Vec<(String, PathBuf)>,
) -> Result<(FileWatcher, Vec<(String, PathBuf)>), String> {
    let mut watcher = FileWatcher::new(tx.clone()).map_err(|e| e.to_string())?;
    let watched = projects
        .into_iter()
        .filter(|(_, root)| watch_project(&mut watcher, root))
        .collect();
    Ok((watcher, watched))
}

/// Watch `root`'s `.planning/` when there is one. A refused watch is logged by
/// the watcher.
fn watch_project(watcher: &mut FileWatcher, root: &Path) -> bool {
    let planning_dir = root.join(".planning");
    planning_dir.is_dir() && watcher.watch(&planning_dir).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RegisteredProject;
    use crate::loader::{Job, JobKind, LoadPhase, LoaderPool, Reader};
    use crate::registry::worktree_fixture::fake_linked_worktree;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::sync::{mpsc, Arc, Mutex};
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    fn registered(path: &Path) -> RegisteredProject {
        RegisteredProject {
            path: path.to_path_buf(),
            added: "2026-12-22".to_string(),
            driver_opt_in: None,
            extra: Default::default(),
        }
    }

    /// A small real project: one phase, status `executing`.
    fn write_project(root: &Path) {
        let planning = root.join(".planning");
        std::fs::create_dir_all(planning.join("phases/01-core")).unwrap();
        std::fs::write(
            planning.join("STATE.md"),
            "---\ngsd_state_version: 1.0\nmilestone: v1.0\nstatus: executing\n\
             current_phase: 1\ncurrent_phase_name: Core\nprogress:\n  total_phases: 1\n\
             \x20 completed_phases: 0\n---\n\n# State\n",
        )
        .unwrap();
        std::fs::write(
            planning.join("ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase 1: Core** - the first phase\n",
        )
        .unwrap();
    }

    /// An app on a scratch registry holding `aliases`, each a real project.
    /// It has no event channel yet: `main` sets one after the first frame.
    fn app_with(root: &Path, aliases: &[&str]) -> App {
        let mut config = Config::new();
        for alias in aliases {
            let path = root.join(alias);
            write_project(&path);
            config
                .projects
                .insert((*alias).to_string(), registered(&path));
        }
        let config_path = root.join("config.json");
        config::save_config(&config, &config_path).unwrap();
        App::new(config_path).unwrap()
    }

    /// Give `app` an event channel and a pool of one worker running `reader`.
    fn connect(app: &mut App, reader: Reader) -> UnboundedReceiver<Action> {
        let (tx, rx) = unbounded_channel();
        app.ctx.loads.pool = Some(LoaderPool::spawn(1, reader, tx.clone()));
        app.ctx.event_tx = Some(tx);
        rx
    }

    fn draw(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, app))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn press(app: &mut App, code: KeyCode) {
        app.update(Action::RawKey(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    /// Leave the project view: Esc steps from its content to the tab bar, then out.
    fn leave_detail(app: &mut App) {
        press(app, KeyCode::Esc);
        press(app, KeyCode::Esc);
        assert_eq!(app.screen_stack.len(), 1, "back on the dashboard");
    }

    /// The cells of `alias`'s dashboard row, without the borders.
    fn row<'a>(screen: &'a str, alias: &str) -> &'a str {
        screen
            .lines()
            .find(|line| line.contains(alias))
            .unwrap_or_else(|| panic!("no row for {alias} in\n{screen}"))
            .trim_matches(|c| c == '\u{2502}' || c == ' ')
    }

    /// D-04: a row that is only not loaded yet claims nothing.
    fn assert_row_is_loading(screen: &str, alias: &str) {
        let row = row(screen, alias);
        assert!(row.contains("loading"), "{row}");
        for wrong in ["?", "unknown", " - ", " 0", "0/0"] {
            assert!(!row.contains(wrong), "{wrong:?} in {row:?}");
        }
    }

    /// D-04 for the project view: a tab whose content comes from the project's state
    /// says that it is loading, and no tab says that something is missing.
    fn assert_no_tab_claims_anything(app: &mut App) {
        for (digit, from_state) in [
            ('1', true),
            ('2', true),
            ('4', false),
            ('5', true),
            ('6', false),
            ('7', false),
            ('8', true),
        ] {
            press(app, KeyCode::Char(digit));
            let screen = draw(app);
            for wrong in [
                "No state data",
                "No phases",
                "Queue empty",
                "(empty directory)",
            ] {
                assert!(!screen.contains(wrong), "tab {digit}: {wrong}\n{screen}");
            }
            assert!(
                !from_state || screen.contains("Loading..."),
                "tab {digit}\n{screen}"
            );
        }
    }

    /// Everything the workers sent, until nothing comes for a while.
    fn settle(app: &mut App, rx: &mut UnboundedReceiver<Action>, until: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        while !until(app) {
            assert!(Instant::now() < deadline, "the loads did not land in time");
            match rx.try_recv() {
                Ok(action) => {
                    app.update(action);
                    if let Some((message, _)) = &app.ctx.status_message {
                        assert!(!message.starts_with("Updated:"), "{message}");
                    }
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
    }

    /// D-01, D-02, D-04, D-07: with every worker blocked the first frame is drawn
    /// and the keys work, and the job the worker blocks on is the launch target's
    /// full parse.
    #[test]
    fn first_frame_renders_and_keys_work_while_nothing_has_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["alder", "birch", "cedar", "zebra"]);

        // What `main` does before the first frame: no channel, no pool.
        app.prepare_first_frame(Some("zebra"));
        let first = draw(&mut app);
        assert!(first.contains("zebra"), "{first}");
        assert!(app.ctx.project_states.is_empty());
        assert!(app.ctx.loads.pool.is_none(), "nothing was read for it");

        let (jobs_tx, jobs) = mpsc::channel::<Job>();
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let reader: Reader = Arc::new(move |job: &Job| {
            jobs_tx.send(job.clone()).unwrap();
            // Blocks until the test releases; afterwards the sender is gone and
            // every receive returns at once.
            let _ = gate.lock().unwrap().recv();
            crate::loader::read(job)
        });
        let mut rx = connect(&mut app, reader);
        app.start_loader(Some("zebra"));

        let job = jobs
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        assert_eq!(job.alias, "zebra", "the launch target is read first");
        assert!(matches!(job.kind, JobKind::Full { initial: true }));

        // The worker is blocked now. Everything below runs without a state.
        assert_eq!(app.screen_stack.last().unwrap().name(), "detail");
        leave_detail(&mut app);
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("zebra"));
        let overview = draw(&mut app);
        for alias in ["alder", "birch", "cedar", "zebra"] {
            assert_row_is_loading(&overview, alias);
        }
        assert!(overview.contains("4 loading"), "{overview}");

        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("alder"));
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("birch"));
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("alder"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.screen_stack.last().unwrap().name(), "detail");
        assert!(draw(&mut app).contains("alder"));
        // The History tab starts its git job on the runtime.
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let entered = runtime.enter();
        assert_no_tab_claims_anything(&mut app);
        drop(entered);
        leave_detail(&mut app);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.should_quit);
        app.should_quit = false;
        assert!(app.ctx.project_states.is_empty(), "nothing had loaded");
        assert!(jobs.try_recv().is_err(), "one worker, one job");

        drop(release);
        settle(&mut app, &mut rx, |app| {
            app.ctx.project_states.len() == 4 && app.ctx.owner_digests.len() == 4
        });
        assert!(app.ctx.loads.pending.is_empty());
        assert!(app.ctx.status_message.is_none(), "first loads are silent");
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("alder"));
        assert_eq!(
            app.ctx.filtered_aliases,
            ["alder", "birch", "cedar", "zebra"]
        );
        let loaded = draw(&mut app);
        assert!(!loaded.contains("loading"), "{loaded}");
        assert!(row(&loaded, "zebra").contains("Core"), "{loaded}");
    }

    /// The aliases a worker takes, in order, as `S`ummary, `F`ull and `D`igest jobs.
    /// Every job waits for one message (or for the end) of the returned sender.
    fn stepped_reader() -> (Reader, mpsc::Receiver<String>, mpsc::Sender<()>) {
        let (jobs_tx, jobs) = mpsc::channel();
        let (step, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let reader: Reader = Arc::new(move |job: &Job| {
            let kind = match job.kind {
                JobKind::Summary => 'S',
                JobKind::Full { .. } => 'F',
                JobKind::Digest(_) => 'D',
            };
            jobs_tx.send(format!("{kind} {}", job.alias)).unwrap();
            let _ = gate.lock().unwrap().recv();
            crate::loader::read(job)
        });
        (reader, jobs, step)
    }

    /// D-02: without a launch target every row gets its summary before any project
    /// is parsed, and the project the cursor is on is loaded next.
    #[test]
    fn summaries_come_first_and_the_selected_project_jumps_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["proj-a", "proj-b", "proj-c", "proj-d"]);
        app.prepare_first_frame(None);
        let (reader, jobs, step) = stepped_reader();
        let mut rx = connect(&mut app, reader);
        app.start_loader(None);
        let next = || {
            jobs.recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
        };
        assert_eq!(next(), "S proj-a");
        for expected in ["S proj-b", "S proj-c", "S proj-d", "F proj-a"] {
            step.send(()).unwrap();
            assert_eq!(next(), expected);
        }

        // The four summaries are in: Phase and Status are filled, the rest waits.
        settle(&mut app, &mut rx, |app| app.ctx.loads.summaries.len() == 4);
        assert!(app.ctx.project_states.is_empty());
        let screen = draw(&mut app);
        for alias in ["proj-a", "proj-b", "proj-c", "proj-d"] {
            let row = row(&screen, alias);
            assert!(row.contains("Core") && row.contains("executing"), "{row}");
            assert!(row.contains(crate::ui::glyphs::MIDLINE_ELLIPSIS), "{row}");
        }
        assert!(screen.contains("4 loading"), "{screen}");
        assert!(screen.contains("4 active"), "{screen}");

        // The cursor moves to `d` while `a` is being read: `d` is next, not `b`.
        for _ in 0..3 {
            press(&mut app, KeyCode::Char('j'));
        }
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("proj-d"));
        step.send(()).unwrap();
        assert_eq!(next(), "F proj-d");

        drop(step);
        settle(&mut app, &mut rx, |app| {
            app.ctx.owner_digests.len() == 4 && app.ctx.loads.pending.is_empty()
        });
        assert!(app.ctx.loads.summaries.is_empty(), "replaced by the states");
        assert!(app.ctx.loads.unranked.is_empty());
        let screen = draw(&mut app);
        assert!(row(&screen, "proj-a").contains("Core"), "{screen}");
        assert!(!screen.contains("loading"), "{screen}");
    }

    /// D-04: results that arrive one after the other never reorder the rows; the
    /// attention order is applied once, and the selection follows its project.
    #[test]
    fn attention_order_is_applied_once_when_the_batch_is_ranked() {
        let dir = tempfile::tempdir().unwrap();
        let aliases = ["a", "b", "c", "gone"];
        let mut app = app_with(dir.path(), &aliases);
        std::fs::remove_dir_all(dir.path().join("gone")).unwrap();
        app.ctx.sort_mode = crate::ui::screens::SortMode::AttentionFirst;
        app.prepare_first_frame(None);
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("a"));

        // `c` needs a human: with its state alone it would jump to the top.
        let state = |alias: &str| {
            let mut state =
                crate::state_reader::parse_project_state(&dir.path().join(alias).join(".planning"));
            state.paused = alias == "c";
            Box::new(state)
        };
        for alias in ["c", "gone", "b", "a"] {
            app.update(Action::InitialStateLoaded {
                alias: alias.to_string(),
                state: state(alias),
            });
            assert_eq!(
                app.ctx.filtered_aliases, aliases,
                "after the state of {alias}"
            );
        }
        assert_eq!(
            app.ctx.loads.unranked.len(),
            3,
            "a missing folder has no digest"
        );
        for alias in ["c", "b"] {
            app.update(Action::OwnerDigestLoaded {
                alias: alias.to_string(),
                digest: Default::default(),
            });
            assert_eq!(
                app.ctx.filtered_aliases, aliases,
                "after the digest of {alias}"
            );
        }
        app.update(Action::OwnerDigestFailed {
            alias: "a".to_string(),
        });
        assert_eq!(app.ctx.filtered_aliases[0], "c", "ranked at last");
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("a"));
    }

    /// The Docs tab opens on the active phase's directory, which only the state
    /// knows: opened early, it fills in when the state lands.
    #[test]
    fn a_docs_tab_opened_early_fills_in_when_the_state_lands() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a"]);
        let plan = dir.path().join("a/.planning/phases/01-core/01-01-PLAN.md");
        std::fs::write(plan, "# Plan\n").unwrap();
        app.prepare_first_frame(Some("a"));
        app.ctx
            .detail_sub_view_per_project
            .insert("a".to_string(), crate::app::DetailSubView::Browse);
        let early = draw(&mut app);
        assert!(early.contains("Loading..."), "{early}");
        let planning = dir.path().join("a/.planning");
        app.update(Action::InitialStateLoaded {
            alias: "a".to_string(),
            state: Box::new(crate::state_reader::parse_project_state(&planning)),
        });
        let loaded = draw(&mut app);
        assert!(loaded.contains("01-01-PLAN.md"), "{loaded}");
        assert!(!loaded.contains("Loading..."), "{loaded}");
    }

    /// T-ih3-02: a parse that panics is `load failed`, not loading forever, the
    /// next project still loads, and a later parse clears the mark.
    #[test]
    fn a_panicking_parse_reads_as_failed_and_the_next_project_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["bad", "good"]);
        app.prepare_first_frame(None);
        let reader: Reader = Arc::new(|job: &Job| {
            let first = matches!(job.kind, JobKind::Full { initial: true });
            assert!(job.alias != "bad" || !first, "a synthetic panic");
            crate::loader::read(job)
        });
        let mut rx = connect(&mut app, reader);
        app.start_loader(None);
        settle(&mut app, &mut rx, |app| app.ctx.loads.pending.is_empty());

        assert_eq!(app.ctx.load_phase("bad"), LoadPhase::Failed);
        assert_eq!(app.ctx.load_phase("good"), LoadPhase::Settled);
        let screen = draw(&mut app);
        assert!(row(&screen, "bad").contains("load failed"), "{screen}");
        assert!(!screen.contains("loading"), "{screen}");

        app.update(Action::FileChanged {
            project_path: dir.path().join("bad"),
            changed_path: dir.path().join("bad/.planning/STATE.md"),
        });
        settle(&mut app, &mut rx, |app| {
            app.ctx.project_states.contains_key("bad")
        });
        assert_eq!(app.ctx.load_phase("bad"), LoadPhase::Settled);
        assert!(app.ctx.status_message.is_none(), "a first state is silent");
    }

    /// A result read from a path the alias no longer points to is dropped, and a
    /// late first load never replaces a newer state.
    #[test]
    fn late_and_misplaced_results_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a"]);
        app.prepare_first_frame(None);
        let state = |root: &str, status: &str| {
            Box::new(ProjectState {
                project_root: dir.path().join(root),
                status: status.to_string(),
                ..Default::default()
            })
        };
        app.update(Action::InitialStateLoaded {
            alias: "a".to_string(),
            state: state("elsewhere", "wrong"),
        });
        app.update(Action::ProjectStateLoaded {
            alias: "a".to_string(),
            state: state("elsewhere", "wrong"),
            digest: None,
        });
        app.update(Action::ProjectLoadFailed {
            alias: "a".to_string(),
            root: dir.path().join("elsewhere"),
        });
        app.update(Action::InitialStateLoaded {
            alias: "gone".to_string(),
            state: state("gone", "wrong"),
        });
        let summary = |root: &str| Action::ProjectSummaryLoaded {
            alias: "a".to_string(),
            summary: Box::new(ProjectSummary::read(
                &dir.path().join(root).join(".planning"),
            )),
        };
        app.update(summary("elsewhere"));
        assert!(app.ctx.loads.summaries.is_empty());
        assert!(app.ctx.project_states.is_empty());
        assert_eq!(app.ctx.load_phase("a"), LoadPhase::Loading);

        app.update(Action::ProjectStateLoaded {
            alias: "a".to_string(),
            state: state("a", "newer"),
            digest: None,
        });
        assert!(app.ctx.status_message.is_none(), "a first state is silent");
        app.update(Action::InitialStateLoaded {
            alias: "a".to_string(),
            state: state("a", "older"),
        });
        app.update(summary("a"));
        assert!(app.ctx.loads.summaries.is_empty(), "a stale summary");
        assert_eq!(app.ctx.project_states["a"].status, "newer");
        app.update(Action::ProjectLoadFailed {
            alias: "a".to_string(),
            root: dir.path().join("a"),
        });
        assert_eq!(app.ctx.project_states["a"].status, "newer");
        assert_eq!(app.ctx.load_phase("a"), LoadPhase::Settled);
    }

    /// T-ih3-01: `App::new` probes and writes nothing; the background result then
    /// removes exactly the entry it probed, on the registry as it is on disk.
    #[test]
    fn worktree_entries_are_pruned_after_startup_and_only_where_probed() {
        let dir = tempfile::tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(dir.path());
        let config_path = dir.path().join("config.json");
        let mut config = Config::new();
        for (alias, path) in [("main", &main), ("stale", &worktree), ("moved", &worktree)] {
            config.projects.insert(alias.to_string(), registered(path));
        }
        config::save_config(&config, &config_path).unwrap();
        let before = std::fs::read(&config_path).unwrap();

        let mut app = App::new(config_path.clone()).unwrap();
        app.prepare_first_frame(None);
        assert_eq!(app.ctx.config.projects.len(), 3);
        assert_eq!(std::fs::read(&config_path).unwrap(), before);

        let entries: Vec<(String, PathBuf)> =
            registry::prune_worktree_entries(&mut app.ctx.config.clone())
                .into_iter()
                .map(|entry| (entry.alias, entry.path))
                .collect();
        assert_eq!(entries.len(), 2, "both entries are probed as stale");
        // Another process points `moved` somewhere else before the result lands.
        config.projects.get_mut("moved").unwrap().path = main.join("elsewhere");
        config::save_config(&config, &config_path).unwrap();

        app.update(Action::WorktreesPruned { entries });
        let on_disk = config::load_config(&config_path).unwrap();
        for config in [&on_disk, &app.ctx.config] {
            let mut aliases: Vec<&String> = config.projects.keys().collect();
            aliases.sort();
            assert_eq!(aliases, ["main", "moved"]);
        }
        assert!(!app.ctx.loads.pending.contains("stale"));
    }

    /// The launch target is resolved as before: a target that is itself a stale
    /// worktree entry resolves to the project behind it, and an alias held by one
    /// does not block registering a folder of that name.
    #[test]
    fn a_launch_target_that_hits_a_stale_entry_is_resolved_after_a_prune() {
        let dir = tempfile::tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(dir.path());
        let config_path = dir.path().join("config.json");
        let mut config = Config::new();
        config
            .projects
            .insert("main".to_string(), registered(&main));
        config
            .projects
            .insert("fresh".to_string(), registered(&worktree));
        config::save_config(&config, &config_path).unwrap();

        let mut app = App::new(config_path.clone()).unwrap();
        let target = worktree.display().to_string();
        let resolved = app.resolve_launch(&target, dir.path()).unwrap();
        assert_eq!(resolved, Ok("main".to_string()), "the worktree's project");
        assert!(!app.ctx.config.projects.contains_key("fresh"));

        config::save_config(&config, &config_path).unwrap();
        let mut app = App::new(config_path.clone()).unwrap();
        let fresh = dir.path().join("fresh");
        write_project(&fresh);
        let resolved = app
            .resolve_launch(&fresh.display().to_string(), dir.path())
            .unwrap();
        assert_eq!(resolved, Ok("fresh".to_string()));
        let on_disk = config::load_config(&config_path).unwrap();
        assert_eq!(
            on_disk.projects["fresh"].path,
            fresh.canonicalize().unwrap()
        );
    }

    /// `WatcherReady`: a project registered meanwhile is watched too, every
    /// watched project is re-parsed once, and a watcher that failed is a message.
    #[test]
    fn a_finished_watcher_is_taken_over_and_a_failed_one_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a", "b"]);
        let (tx, _rx) = unbounded_channel();
        let projects = app.ctx.projects_launch_first(Some("b"));
        assert_eq!(projects[0].0, "b", "the launch target is watched first");
        let (watcher, watched) = watch_all(&tx, projects).unwrap();
        assert_eq!(watched.len(), 2);
        *app.ctx.loads.watcher_slot.lock().unwrap() = Some(watcher);

        app.ctx.config.projects.remove("a");
        let late = dir.path().join("late");
        write_project(&late);
        app.ctx
            .config
            .projects
            .insert("late".to_string(), registered(&late));
        let bare = dir.path().join("bare");
        std::fs::create_dir(&bare).unwrap();
        app.ctx
            .config
            .projects
            .insert("bare".to_string(), registered(&bare));
        app.update(Action::WatcherReady {
            result: Ok(watched),
        });
        assert!(app.ctx.watcher.is_some());
        let mut pending: Vec<&String> = app.reparse_pending.iter().collect();
        pending.sort();
        assert_eq!(pending, ["b", "late"], "`bare` has nothing to watch");

        app.update(Action::WatcherReady {
            result: Err("too many open files".to_string()),
        });
        let (message, _) = app.ctx.status_message.as_ref().unwrap();
        assert!(message.contains("too many open files"), "{message}");
    }

    /// The startup line waits for the batch, because the project-local installs
    /// come from it, and never replaces a visible message.
    #[test]
    fn the_install_line_waits_for_the_batch_and_for_a_visible_message() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a"]);
        app.prepare_first_frame(None);
        app.update(Action::InstallDetected {
            global: GsdInstallStatus::NotFound,
        });
        app.ctx.status_message = None;
        app.update(Action::Tick);
        assert!(app.ctx.status_message.is_none(), "`a` is still loading");

        let shown = ("Auto-registered: b".to_string(), Instant::now());
        app.ctx.status_message = Some(shown);
        app.update(Action::ProjectLoadFailed {
            alias: "a".to_string(),
            root: dir.path().join("a"),
        });
        app.update(Action::Tick);
        let message = |app: &App| app.ctx.status_message.as_ref().map(|(m, _)| m.clone());
        assert_eq!(message(&app).as_deref(), Some("Auto-registered: b"));

        app.ctx.status_message = None;
        app.update(Action::Tick);
        assert!(message(&app).is_some_and(|m| m.contains("GSD")));
        app.ctx.status_message = None;
        app.update(Action::Tick);
        assert_eq!(message(&app), None, "announced once");
    }
}
