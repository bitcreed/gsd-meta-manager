//! How the TUI starts: a first frame from the registry alone, then everything
//! else in the background (quick 261222-ih3).
//!
//! `src/main.rs` calls these in order:
//!
//! 1. `App::new` reads `config.json`, [`App::resolve_launch`] finds the launch
//!    target.
//! 2. [`App::prepare_first_frame`] opens it. Then the first frame is drawn. No
//!    project file was read so far (D-01).
//! 3. [`App::start_loader`] asks for a watch of every project and then queues them
//!    for the loader ([`crate::loader`]), the launch target first in both. A change
//!    made while a project is read is therefore reported.
//! 4. [`App::start_housekeeping`] starts the work that is not about a project's
//!    state, on detached threads (D-05): stale worktree entries, the installed
//!    gsd-core, running sessions, and the first scan of the worktrees, the launch
//!    target first. That scan can answer before a project's state is there; see
//!    [`App::settle_first_load`].
//!
//! Each step answers with an `Action`; `App::update` delegates those here.
//! Detached std threads rather than tokio blocking tasks, because the runtime
//! waits on exit for every blocking task that has started and `q` must be
//! instant.

use crate::action::Action;
use crate::app::App;
use crate::background::{spawn_detached, Job};
use crate::config::{self, Config};
use crate::launch_target::{self, LaunchTargetError};
use crate::registry;
use crate::state_reader::gsd_install::{detect_gsd_install, GsdInstallStatus, InstallRoots};
use crate::state_reader::summary::ProjectSummary;
use crate::state_reader::ProjectState;
use crate::ui::screens::{AppContext, ScreenAction};
use crate::watcher::FileWatcher;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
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

    /// Watch every project, then queue it for its first load, the launch target in
    /// front. One submission, so no worker takes another project before the
    /// promotion.
    pub fn start_loader(&mut self, launch: Option<&str>) {
        let stale_days = self.ctx.config.preferences.owner_stale_days();
        let projects = self.ctx.projects_with_first(launch);
        self.watch_projects(&projects);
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

    /// Create the file watcher and ask it for every project's `.planning/`. The
    /// requests return at once; the watcher's own thread sets the watches up, and
    /// reports what was written since the request.
    fn watch_projects(&mut self, projects: &[(String, PathBuf)]) {
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };
        let watching = FileWatcher::new(tx).and_then(|mut watcher| {
            for (_, root) in projects {
                watcher.watch(&root.join(".planning"))?;
            }
            Ok(watcher)
        });
        match watching {
            Ok(watcher) => self.ctx.watcher = Some(watcher),
            Err(e) => {
                tracing::error!(error = %e, "file watcher could not be created");
                self.ctx.status_message = Some((
                    format!("File watching unavailable, changes will not show: {e}"),
                    Instant::now(),
                ));
            }
        }
    }

    /// Start what is not about any one project's state. Nothing here blocks.
    pub fn start_housekeeping(&mut self) {
        // The one-off cleanup writes, so it stays on the blocking pool, whose
        // started tasks finish before the process ends.
        self.start_oneoff_recycle();
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };

        let registered = self.ctx.config.clone();
        // Without a thread stale entries stay until the next start, and no line names the
        // installed gsd-core.
        let _ = spawn_detached("probes", move || {
            // Only probed here: every registry write goes through the write lane.
            let entries = registry::prune_worktree_entries(&mut registered.clone())
                .into_iter()
                .map(|entry| (entry.alias, entry.path))
                .collect();
            let _ = tx.send(Action::WorktreesPruned { entries });
            let global = detect_gsd_install(None, &InstallRoots::from_env());
            let _ = tx.send(Action::InstallDetected { global });
        });
        self.poll_sessions();
        self.start_agents_scan();
    }

    /// `InitialStateLoaded`: store a project's first state, silently, and ask for
    /// its owner digest.
    ///
    /// The answers for one alias arrive in the order they were read, so this state is
    /// never older than the one that is here. One can be here all the same: an alias
    /// that was removed and registered again while its first load ran gets that load's
    /// answer, and then its own.
    pub(crate) fn on_initial_state(&mut self, alias: &str, state: ProjectState) {
        if !self.ctx.is_registered_at(alias, &state.project_root) {
            return;
        }
        let root = state.project_root.clone();
        // A digest that is here belongs to an earlier registration of the alias, and
        // would refuse the new one.
        self.ctx.owner_digests.remove(alias);
        self.ctx.owner_digest_failed.remove(alias);
        self.ctx.project_states.insert(alias.to_string(), state);
        self.settle_first_load(alias);
        if self.ctx.owner_state_unavailable(alias) {
            // No digest will come for a folder that is gone (WR-01).
            self.ctx.loads.unranked.remove(alias);
        } else {
            self.ctx.schedule_owner_digest(alias, &root);
        }
        self.ctx.recompute_filtered_aliases();
        crate::ui::screens::inbox::reanchor(&mut self.ctx);
        self.needs_redraw = true;
    }

    /// A first state for `alias` arrived, by whichever route: it is neither
    /// loading nor failed any more, and an answer of the agents scan that came before the
    /// state is shown with it.
    pub(crate) fn settle_first_load(&mut self, alias: &str) {
        self.ctx.loads.pending.remove(alias);
        self.ctx.loads.failed.remove(alias);
        self.ctx.loads.summaries.remove(alias);
        if let Some(agents) = self.ctx.agents_scans.take_early(alias) {
            self.show_agents(alias, agents);
        }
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
    /// disk when the write lane gets there. An alias that points elsewhere by then is
    /// kept. If the file cannot be written they still leave the registry in memory.
    pub(crate) fn on_worktrees_pruned(&mut self, entries: Vec<(String, PathBuf)>) {
        const PRUNE: Job = Job::write("prune worktree entries");
        if entries.is_empty() {
            return;
        }
        let path = self.ctx.config_path.clone();
        let action = self.ctx.run_in_background(PRUNE, move || {
            let updated = config::update_config(&path, |config| {
                remove_entries(config, &entries);
                Ok::<_, Infallible>(())
            });
            Box::new(move |ctx| {
                let fresh = updated.map(|(fresh, _)| fresh).unwrap_or_else(|e| {
                    tracing::warn!(
                        error = %e,
                        "registry: failed to save config after pruning worktree entries",
                    );
                    let mut fresh = ctx.config.clone();
                    remove_entries(&mut fresh, &entries);
                    fresh
                });
                ctx.adopt_config(fresh);
                ScreenAction::None
            })
        });
        self.process_screen_action(action);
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
    /// Every registered `(alias, root)`, that of `first` in front, the others in
    /// the dashboard's alphabetical order.
    pub(crate) fn projects_with_first(&self, first: Option<&str>) -> Vec<(String, PathBuf)> {
        let mut projects: Vec<(String, PathBuf)> = self
            .config
            .projects
            .iter()
            .map(|(alias, project)| (alias.clone(), project.path.clone()))
            .collect();
        projects
            .sort_by_cached_key(|(alias, _)| (Some(alias.as_str()) != first, alias.to_lowercase()));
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

/// Remove each `(alias, path)` entry from `config` while it still has that path.
fn remove_entries(config: &mut Config, entries: &[(String, PathBuf)]) {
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

    /// An app on a scratch registry holding `aliases`, each a real project. It has no
    /// event channel yet.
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

    /// The first scan starts with the app and not when the tick counter first runs out.
    #[test]
    fn agents_scan_starts_with_the_housekeeping() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["alder", "birch", "cedar"]);
        let mut rx = connect(&mut app, Arc::new(crate::loader::read_job));
        // The cleanup of one-off runs writes.
        app.ctx.experimental = false;
        app.prepare_first_frame(Some("cedar"));

        app.start_housekeeping();
        assert!(app.ctx.agents_scans.is_running());

        let mut answered = Vec::new();
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        while app.ctx.agents_scans.is_running() {
            assert!(Instant::now() < deadline, "the scan did not end in time");
            match rx.try_recv() {
                Ok(action) => {
                    if let Action::AgentsScanned { alias, .. } = &action {
                        answered.push(alias.clone());
                    }
                    // The others hold what runs on this machine.
                    if action.name().starts_with("AgentsScan") {
                        app.update(action);
                    }
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
        assert_eq!(answered, ["cedar", "alder", "birch"]);
        assert_eq!(app.session_poll_counter, 0, "no tick was needed");
    }

    /// D-01, D-02, D-04, D-07: with every worker blocked the first frame is drawn
    /// and the keys work, and the job the worker blocks on is the launch target's
    /// full parse.
    #[test]
    fn first_frame_renders_and_keys_work_while_nothing_has_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["alder", "birch", "cedar", "zebra"]);

        let (jobs_tx, jobs) = mpsc::channel::<Job>();
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let reader: Reader = Arc::new(move |job: &Job| {
            jobs_tx.send(job.clone()).unwrap();
            // Blocks until the test releases; afterwards the sender is gone and
            // every receive returns at once.
            let _ = gate.lock().unwrap().recv();
            crate::loader::read_job(job)
        });
        let mut rx = connect(&mut app, reader);
        // The tabs hand their reads to it.
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _entered = runtime.enter();

        // What `main` does up to the first frame.
        app.prepare_first_frame(Some("zebra"));
        let first = draw(&mut app);
        assert!(first.contains("zebra"), "{first}");
        assert!(app.ctx.project_states.is_empty());
        assert!(jobs.try_recv().is_err(), "nothing was read for it");
        assert!(app.ctx.watcher.is_none());

        app.start_loader(Some("zebra"));
        assert!(app.ctx.watcher.is_some());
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
        assert_no_tab_claims_anything(&mut app);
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

    /// The real reader, held back after a first full parse: it reports the parse and
    /// keeps the answer until it gets one message (or the end) of the returned sender.
    fn held_reader() -> (Reader, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (parsed_tx, parsed) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let reader: Reader = Arc::new(move |job: &Job| {
            let answer = crate::loader::read_job(job);
            if matches!(job.kind, JobKind::Full { initial: true }) {
                let _ = parsed_tx.send(());
                let _ = gate.lock().unwrap().recv();
            }
            answer
        });
        (reader, parsed, release)
    }

    /// `app`'s registry with `alias` added at `path`, or without it.
    fn registry_with(app: &App, alias: &str, path: Option<&Path>) -> Config {
        let mut config = app.ctx.config.clone();
        config.projects.remove(alias);
        if let Some(path) = path {
            config.projects.insert(alias.to_string(), registered(path));
        }
        config
    }

    const LONG: std::time::Duration = std::time::Duration::from_secs(60);

    /// The watch is asked for before the project is read, at startup and for a project
    /// that is registered later. So a change made after the first read has read the file
    /// shows up by itself, and only that change is announced.
    #[test]
    fn an_edit_during_the_first_read_shows_up_without_another_edit() {
        for registered_later in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a");
            write_project(&path);
            let at_start: &[&str] = if registered_later { &[] } else { &["a"] };
            let mut app = app_with(dir.path(), at_start);
            let (reader, parsed, release) = held_reader();
            let mut rx = connect(&mut app, reader);
            app.prepare_first_frame(None);
            app.start_loader(None);
            if registered_later {
                app.ctx
                    .adopt_config(registry_with(&app, "a", Some(path.as_path())));
                assert!(app.ctx.project_states.is_empty(), "adopting reads nothing");
            }
            assert_eq!(app.ctx.load_phase("a"), LoadPhase::Loading);

            parsed.recv_timeout(LONG).unwrap();
            let state_md = path.join(".planning/STATE.md");
            let edited = std::fs::read_to_string(&state_md)
                .unwrap()
                .replace("status: executing", "status: verifying");
            std::fs::write(&state_md, edited).unwrap();
            drop(release);

            let status = |app: &App| Some(app.ctx.project_states.get("a")?.status.clone());
            let message = |app: &App| app.ctx.status_message.as_ref().map(|(m, _)| m.clone());
            let deadline = Instant::now() + LONG;
            while status(&app).as_deref() != Some("verifying") {
                assert!(
                    Instant::now() < deadline,
                    "the edit was lost, registered later: {registered_later}"
                );
                match rx.try_recv() {
                    Ok(action) => {
                        app.update(action);
                        if status(&app).as_deref() != Some("verifying") {
                            assert_eq!(message(&app), None, "a first load is silent");
                        }
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                }
            }
        }
    }

    /// A project that leaves the registry while it is read does not come back with the
    /// answer, and registered again at the same place it ends with its own answer, not
    /// with that of the earlier read.
    #[test]
    fn a_project_removed_while_it_is_read_does_not_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        for again in [false, true] {
            let mut app = app_with(dir.path(), &["a"]);
            let (reader, parsed, release) = held_reader();
            let mut rx = connect(&mut app, reader);
            app.prepare_first_frame(None);
            app.start_loader(None);
            parsed.recv_timeout(LONG).unwrap();
            app.ctx.adopt_config(registry_with(&app, "a", None));
            if again {
                std::fs::write(
                    path.join(".planning/STATE.md"),
                    "---\nstatus: verifying\n---\n",
                )
                .unwrap();
                app.ctx
                    .adopt_config(registry_with(&app, "a", Some(path.as_path())));
            }
            drop(release);

            // The answers of the first loads that were asked for: one, or two.
            let mut answers = 0;
            let deadline = Instant::now() + LONG;
            while answers < 1 + usize::from(again) {
                assert!(Instant::now() < deadline, "{answers} answers");
                let Ok(action) = rx.try_recv() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                // A re-parse the watcher asks for may take the place of the second.
                answers += usize::from(matches!(
                    action,
                    Action::InitialStateLoaded { .. } | Action::ProjectStateLoaded { .. }
                ));
                app.update(action);
            }
            let status = app.ctx.project_states.get("a").map(|s| s.status.as_str());
            assert_eq!(status, again.then_some("verifying"));
        }
    }

    /// A key that needs the state of a project that has none says so. The queue can be
    /// filled all the same, but not in a project without `.planning/`, which nobody
    /// knows about yet.
    #[test]
    fn keys_on_a_project_that_is_not_loaded_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a"]);
        let planning = dir.path().join("a/.planning");
        std::fs::remove_dir_all(&planning).unwrap();
        app.prepare_first_frame(Some("a"));
        let message = |app: &mut App| app.ctx.status_message.take().map(|(m, _)| m);
        press(&mut app, KeyCode::Char('5'));
        for (failed, expected) in [
            (false, "This project is still loading"),
            (true, "This project could not be loaded"),
        ] {
            if failed {
                app.on_load_failed("a", &dir.path().join("a"));
            }
            for key in ['x', 'J', ' ', 'e'] {
                press(&mut app, KeyCode::Char(key));
                assert_eq!(message(&mut app).as_deref(), Some(expected), "{key:?}");
                assert_eq!(app.screen_stack.last().unwrap().name(), "detail");
            }
            press(&mut app, KeyCode::Char('a'));
            assert_eq!(app.screen_stack.last().unwrap().name(), "enqueue");
            press(&mut app, KeyCode::Tab);
            assert_eq!(message(&mut app).as_deref(), Some(expected));
            press(&mut app, KeyCode::Char('x'));
            press(&mut app, KeyCode::Enter);
            let refused = message(&mut app).unwrap();
            assert!(refused.contains("Run GSD in this project"), "{refused}");
            assert!(!planning.exists(), "nothing was created");
        }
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
            crate::loader::read_job(job)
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

    #[test]
    fn the_open_project_is_loaded_first_also_when_another_row_is_selected() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["proj-a", "proj-b", "proj-c"]);
        app.prepare_first_frame(None);
        let (reader, jobs, step) = stepped_reader();
        let _rx = connect(&mut app, reader);
        app.start_loader(None);
        let next = || jobs.recv_timeout(LONG).unwrap();
        assert_eq!(next(), "S proj-a");

        let open = crate::ui::screens::detail::DetailScreen::new("proj-c".to_string());
        app.screen_stack.push(Box::new(open));
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("proj-a"));
        press(&mut app, KeyCode::Char('2'));
        step.send(()).unwrap();
        assert_eq!(next(), "F proj-c");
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
        // Every full parse of `bad` panics until the file change below: the
        // watcher can report the fixture's own writes and turn the first parse
        // into a later one.
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let reader_broken = broken.clone();
        let reader: Reader = Arc::new(move |job: &Job| {
            let full = matches!(job.kind, JobKind::Full { .. });
            let panics = reader_broken.load(std::sync::atomic::Ordering::SeqCst);
            assert!(job.alias != "bad" || !full || !panics, "a synthetic panic");
            crate::loader::read_job(job)
        });
        let mut rx = connect(&mut app, reader);
        app.start_loader(None);
        settle(&mut app, &mut rx, |app| app.ctx.loads.pending.is_empty());

        assert_eq!(app.ctx.load_phase("bad"), LoadPhase::Failed);
        assert_eq!(app.ctx.load_phase("good"), LoadPhase::Settled);
        let screen = draw(&mut app);
        assert!(row(&screen, "bad").contains("load failed"), "{screen}");
        assert!(!screen.contains("loading"), "{screen}");

        broken.store(false, std::sync::atomic::Ordering::SeqCst);
        // Such a report also opens the window that would defer this change to a tick.
        app.ctx.last_refresh.clear();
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

    /// A result read from a path the alias no longer points to is dropped, and so are
    /// early values that come after the state.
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
            summary: Box::new(ProjectSummary::read_summary(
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

    /// A registry that cannot be written still loses the stale entries in memory.
    #[test]
    fn a_prune_that_cannot_be_written_counts_for_this_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), &["a", "stale"]);
        app.prepare_first_frame(None);
        let unwritable = dir.path().join("a-directory");
        std::fs::create_dir(&unwritable).unwrap();
        app.ctx.config_path = unwritable;
        app.update(Action::WorktreesPruned {
            entries: vec![("stale".to_string(), dir.path().join("stale"))],
        });
        assert_eq!(app.ctx.config.projects.keys().collect::<Vec<_>>(), ["a"]);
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
