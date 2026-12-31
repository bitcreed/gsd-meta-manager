use crate::state_reader::git_ops::{GitCommitDetail, GitLogEntry};
use crate::state_reader::owner_items::OwnerDigest;
use crate::state_reader::ProjectState;
use crossterm::event::KeyEvent;

/// Why creating a new run produced no run directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewRunFailure {
    /// The run id (carried) already exists; nothing was written.
    Exists(String),
    /// Anything else, already worded for the status line.
    Other(String),
}

#[derive(Debug, Clone)]
pub enum Action {
    Tick,
    RawKey(KeyEvent),
    /// Only left press and vertical wheel steps: `ui::mouse::routed` drops the rest before the
    /// input channel.
    Mouse(crossterm::event::MouseEvent),
    /// One pasted text, line breaks and all.
    Paste(String),
    Resize,
    /// A watched path under `.planning/` changed. `project_path` keys the alias lookup;
    /// `changed_path` lets `journal::classify_change` spare a full parse per journal append.
    FileChanged {
        project_path: std::path::PathBuf,
        changed_path: std::path::PathBuf,
    },
    /// The system refuses to watch this `.planning/`; it is checked every 10 s instead. Sent once.
    WatchFailed {
        /// The directory containing `.planning/`.
        project_path: std::path::PathBuf,
        error: String,
    },
    CreateProjectResult {
        alias: crate::registry::Alias,
        path: std::path::PathBuf,
        /// The dashboard row that was selected when the user confirmed the creation.
        selected: Option<String>,
        success: bool,
        error: Option<String>,
    },
    ProjectStateLoaded {
        alias: String,
        // Boxed: ProjectState dwarfs every other variant (clippy::large_enum_variant)
        state: Box<ProjectState>,
        /// Computed right after the parse; `None` when the owner reader panicked (the state still
        /// arrives). Boxed like `state`.
        digest: Option<Box<OwnerDigest>>,
    },
    /// A project's first full parse (startup or new registration). Silent; the digest follows as
    /// [`Action::OwnerDigestLoaded`].
    InitialStateLoaded {
        alias: String,
        state: Box<ProjectState>,
    },
    /// STATE.md and ROADMAP.md alone: the row's first values, dropped when a full state exists.
    ProjectSummaryLoaded {
        alias: String,
        summary: Box<crate::state_reader::summary::ProjectSummary>,
    },
    /// The full parse panicked; an earlier state stays, else the project reads `load failed`.
    ProjectLoadFailed {
        alias: String,
        root: std::path::PathBuf,
    },
    /// Stale git-worktree entries found at startup; the handler removes each `(alias, path)` from
    /// the on-disk registry only while it still has that path.
    WorktreesPruned {
        entries: Vec<(String, std::path::PathBuf)>,
    },
    InstallDetected {
        global: crate::state_reader::gsd_install::GsdInstallStatus,
    },
    /// The Git tab's log arrived, or the reason it could not be read.
    GitLogLoaded {
        alias: String,
        /// The path the answer was read from; refused if the alias stands for another folder by
        /// then.
        root: std::path::PathBuf,
        log: Result<Vec<GitLogEntry>, crate::text::Untrusted>,
        planning_only: bool,
    },
    /// Whether `.planning` is ignored by git, for the Config tab (gsd-core #4071's commit_docs
    /// rung).
    PlanningGitignoreProbed {
        alias: String,
        ignored: bool,
    },
    /// One commit's message and file stat, loaded together so they cannot arrive under different
    /// selections. `hash` is the one asked for, so a late answer for a row scrolled past is
    /// dropped.
    GitCommitDetailLoaded {
        alias: String,
        /// As in [`Action::GitLogLoaded`].
        root: std::path::PathBuf,
        hash: String,
        detail: Result<GitCommitDetail, crate::text::Untrusted>,
    },
    SessionsDetected {
        sessions: Vec<crate::session_detector::ClaudeSession>,
    },
    /// Each session's multiplexer location; replaces the PID-keyed cache wholesale.
    SessionLocationsResolved {
        locations: crate::multiplexer::ResolvedLocations,
    },
    ArchiveMilestonesDiscovered {
        alias: String,
        /// As in [`Action::GitLogLoaded`].
        root: std::path::PathBuf,
        milestones: Vec<String>,
        /// Release-map badge per milestone key; no entry means no map on disk.
        release_maps: std::collections::HashMap<String, crate::archive::ReleaseMapBadge>,
    },
    ArchiveLoaded {
        alias: String,
        /// As in [`Action::GitLogLoaded`].
        root: std::path::PathBuf,
        milestone: String,
        data: crate::archive::MilestoneArchive,
    },
    /// The whole, authoritative scan: the handler replaces, so a project missing from it has no
    /// launcher runs.
    LauncherMarkersRescanned {
        /// Per alias: the highest of crashed, parked, driven, stale and unknown, and whether a run
        /// lock is held. Rescanned every 20 ticks, as a SIGKILLed launcher emits no file event.
        /// Never sent with the experimental flag off.
        launcher_markers:
            std::collections::HashMap<String, crate::ui::screens::driver_run::LauncherMarker>,
    },
    /// Authoritative for this project alone. `root` is the folder scanned; the alias may have moved
    /// since. Plain data so `Action` stays `Clone`; boxed to keep the enum small.
    AgentsScanned {
        alias: String,
        root: std::path::PathBuf,
        agents: Box<crate::agents::ProjectAgents>,
    },
    /// Always follows the scan's last answer, even after a panic: only this lets the next scan
    /// start.
    AgentsScanEnded,
    /// Replaced, never merged. Status comes from the run lock, so a SIGKILLed launcher reads
    /// crashed on the next listing. Only `AppContext::schedule_launcher_refresh` produces these
    /// rows.
    LauncherRunsRefreshed {
        alias: String,
        launcher_runs: Vec<crate::state_reader::driver_frontmatter::DriverRunEntry>,
        /// The selected run's `DIRECTION.md`; `None` if unreadable. Applied only while
        /// `detail.run_id` is still selected.
        detail: Option<Box<crate::ui::screens::driver_run::RunDetail>>,
        /// Appended `LOG.md` text; applied only if the cached cursor is still where the read
        /// started.
        log: Option<Box<crate::ui::screens::driver_run::LogRead>>,
    },
    /// A watcher event re-reads only the selected run instead of all twenty; on `Err` the handler
    /// re-lists, which yields the unreadable row.
    LauncherRunRefreshed {
        alias: String,
        run_id: String,
        detail: Result<Box<crate::ui::screens::driver_run::RunDetail>, String>,
        /// The run's `LOG.md` delta, read in the same task.
        log: Option<Box<crate::ui::screens::driver_run::LogRead>>,
    },
    /// A watcher event re-scanned one project's marker while its Driver tab is not on top; the
    /// 20-tick scan still replaces all.
    LauncherMarkerScanned {
        alias: String,
        marker: crate::ui::screens::driver_run::LauncherMarker,
    },
    /// First owner digest without a re-parse. Fills only a registered alias that has none: a digest
    /// from `ProjectStateLoaded` is never older.
    OwnerDigestLoaded {
        alias: String,
        digest: Box<OwnerDigest>,
    },
    /// The digest-only first fill panicked: the inbox shows the project as unreadable instead of
    /// loading forever.
    OwnerDigestFailed {
        alias: String,
    },
    /// Confirmed stop of a launcher run; `launcher::stop::stop_run` runs off the render thread (it
    /// waits on a lock and on `systemctl`). The id is the one the confirmation named.
    LauncherStopRequested {
        alias: String,
        run_id: String,
    },
    /// The rendered `StopReport` or error.
    LauncherStopped {
        alias: String,
        run_id: String,
        report: String,
    },
    /// The handler escapes `outcome` and clears the busy entry keyed `(alias, file)`, `file` being
    /// project-relative.
    OwnerAcknowledged {
        alias: String,
        file: String,
        outcome: String,
    },
    /// `outcome` is the whole status line, escaped by the handler.
    ClipboardCopied {
        outcome: String,
    },
    /// A screen asked for a `DIRECTION.md` body edit; the handler runs `driver::steer::steer_run`
    /// off the render thread (under `DIRECTION.lock`).
    DriverSteerRequested {
        alias: String,
        run_id: String,
        op: crate::driver::steer::SteerOp,
    },
    /// A steering write finished; the handler words `outcome` and re-reads the run.
    DriverSteered {
        alias: String,
        run_id: String,
        op: crate::driver::steer::SteerOp,
        outcome: crate::driver::steer::SteerOutcome,
    },
    /// `e` on a readable run: make the body-only edit temp off the render thread.
    DriverEditRequested {
        alias: String,
        run_id: String,
    },
    /// The apply is checked against `base`, the body the temp was written from (after a re-open,
    /// the live body).
    DriverEditReady {
        alias: String,
        run_id: String,
        temp: std::path::PathBuf,
        base: String,
    },
    /// A temp from an unapplied edit exists and is left untouched: re-open, discard or keep.
    DriverEditStale {
        alias: String,
        run_id: String,
        temp: std::path::PathBuf,
    },
    /// The temp could not be made; `DIRECTION.md` was not changed.
    DriverEditFailed {
        alias: String,
        run_id: String,
        error: String,
    },
    /// Re-open the kept text against the live body, which becomes the new base.
    DriverEditReopen {
        alias: String,
        run_id: String,
        temp: std::path::PathBuf,
    },
    /// `y` in the lint confirmation: apply although `driver check` reported problems.
    DriverEditApply {
        temp: std::path::PathBuf,
        accept_lint: bool,
    },
    /// An apply finished. `outcome` decides the status line or the screen shown.
    DriverEditDone {
        alias: String,
        run_id: String,
        temp: std::path::PathBuf,
        outcome: crate::driver::steer::EditOutcome,
    },
    /// `d` in the edit chooser: delete the kept temp. The path removed is built from
    /// the run directory, not taken from `temp`.
    DriverEditDiscard {
        alias: String,
        run_id: String,
        temp: std::path::PathBuf,
    },
    /// The discard finished: `error` is `None` when the temp is gone.
    DriverEditDiscarded {
        alias: String,
        run_id: String,
        error: Option<String>,
    },
    /// Run the host check and `driver check` lint off the UI thread; `y` does nothing until
    /// answered.
    DriverLaunchPreflightRequested {
        alias: String,
        run_id: String,
    },
    /// Stored under the run id it was computed for.
    DriverLaunchPreflighted {
        alias: String,
        run_id: String,
        preflight: crate::ui::screens::driver_launch::LaunchPreflight,
    },
    /// Confirmed `driver launch` arguments (`unsandboxed` only from the separate confirmation). The
    /// run it starts outlives this process.
    DriverLaunchRequested {
        alias: String,
        run_id: String,
        args: crate::cli::LaunchArgs,
    },
    /// The run id is minted from today's UTC date; the directory is created by the same function as
    /// `driver new`.
    DriverNewRunRequested {
        alias: String,
        slug: String,
    },
    /// An existing id is its own failure, so the input stays open with the buffer kept.
    DriverNewRunCreated {
        alias: String,
        slug: String,
        result: Result<String, NewRunFailure>,
    },
    /// `driver check` ran over the edited DIRECTION.md; its problems block the launch.
    DriverNewRunChecked {
        alias: String,
        run_id: String,
        problems: Vec<String>,
    },
    /// `n` on the `Check DIRECTION.md` popup: the run stays created, not launched.
    DriverNewRunLeft {
        alias: String,
        run_id: String,
    },
    /// `Ok`: the daemon's pid. Every `Err` message says nothing was started.
    DriverLaunched {
        alias: String,
        run_id: String,
        result: Result<u32, String>,
    },
    /// `t`: list the pending todos off the render thread.
    OneoffTodosRequested {
        alias: String,
    },
    /// The pending todos, or why they could not be listed.
    OneoffTodosListed {
        alias: String,
        todos: Result<crate::oneoff::todos::PendingTodos, String>,
    },
    /// Confirm popup's Enter: start a detached one-off off the render thread.
    OneoffRunRequested {
        alias: String,
        mode: crate::oneoff::Mode,
        task: crate::oneoff::TaskSpec,
        model: String,
    },
    /// A one-off start finished: `Ok` carries the run id, `Err` the reason.
    OneoffRunStarted {
        alias: String,
        result: Result<String, String>,
    },
    /// A confirmed merge, push, discard or stop from the `T` popup.
    OneoffCommandRequested {
        alias: String,
        run_id: Option<String>,
        command: crate::oneoff::OneoffCommand,
        /// For a discard: processes nobody can inspect that the owner says are unrelated to the
        /// run. Empty otherwise.
        unrelated: Vec<String>,
    },
    /// Sent before [`Action::OneoffCommandDone`]: the uninspectable processes a discard was refused
    /// for; the next `D` asks about them.
    OneoffDiscardRefused {
        alias: String,
        run_id: String,
        unreadable: Vec<String>,
    },
    /// `u` then `b` or `M`: continue a paused, stopped or killed run as a new run, from its branch
    /// or after merging the checkout's branch in.
    OneoffResumeRequested {
        alias: String,
        run_id: String,
        from: crate::oneoff::resume::ResumeFrom,
    },
    /// The startup scan held each run's land lock, which a listing reads as landing, so read the
    /// list again.
    OneoffScanned {
        alias: String,
    },
    /// `summary` is the status line (`None` if nothing was done); `warnings`, what was kept or
    /// could not be done, are logged.
    OneoffRecycled {
        summary: Option<String>,
        warnings: Vec<String>,
    },
    /// A one-off command finished; `message` is its outcome, already worded.
    OneoffCommandDone {
        alias: String,
        message: String,
    },
    /// `v` / `r`: open the live viewer of a run, or of its conflict-resolver attempt `land/<n>`,
    /// and start its tail.
    OneoffViewerOpen {
        alias: String,
        run_id: String,
        attempt: Option<u32>,
    },
    /// `d`: read the run's landed merge diff off the render thread.
    OneoffDiffRequested {
        alias: String,
        run_id: String,
    },
    /// The merge diff of `run_id` (capped lines), or why it could not be read.
    OneoffDiffLoaded {
        alias: String,
        run_id: String,
        result: Result<Vec<String>, String>,
    },
    /// `o`: write the full merge diff to a file, git's stdout straight into it.
    OneoffDiffExportRequested {
        alias: String,
        run_id: String,
    },
    /// The full merge diff is at this path (the app opens it in `$EDITOR`), or why not.
    OneoffDiffExported {
        alias: String,
        run_id: String,
        result: Result<std::path::PathBuf, String>,
    },
    /// The viewer's tail found new lines (never read on the render thread).
    OneoffStreamBatch {
        alias: String,
        run_id: String,
        epoch: u64,
        lines: Vec<String>,
        meter: crate::oneoff::stream::Meter,
        info: crate::ui::screens::oneoff_viewer::RunInfo,
        done: bool,
    },
    /// Put the composer's request in the run's inbox off the render thread.
    OneoffInjectRequested {
        alias: String,
        run_dir: std::path::PathBuf,
        request: crate::oneoff::inbox::InboxRequest,
    },
    /// An injection reached the inbox (`Ok`: the request id) or was refused.
    OneoffInjectDone {
        alias: String,
        result: Result<String, String>,
    },
    /// The one-off runs, newest first, and run folders without a readable record.
    OneoffStatusRefreshed {
        alias: String,
        runs: Vec<crate::oneoff::store::OneoffView>,
        folders: Vec<crate::oneoff::store::RunFolder>,
    },
    /// Work handed off with [`AppContext::run_in_background`] is done.
    ///
    /// [`AppContext::run_in_background`]: crate::ui::screens::AppContext::run_in_background
    BackgroundDone(crate::background::Done),
}

impl Action {
    /// A static name for the log, so nothing the action carries (a typed key included) can reach
    /// it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::BackgroundDone(done) => done.name(),
            Self::Tick => "Tick",
            Self::RawKey(..) => "RawKey",
            Self::Mouse(..) => "Mouse",
            Self::Paste(..) => "Paste",
            Self::Resize => "Resize",
            Self::FileChanged { .. } => "FileChanged",
            Self::WatchFailed { .. } => "WatchFailed",
            Self::CreateProjectResult { .. } => "CreateProjectResult",
            Self::ProjectStateLoaded { .. } => "ProjectStateLoaded",
            Self::InitialStateLoaded { .. } => "InitialStateLoaded",
            Self::ProjectSummaryLoaded { .. } => "ProjectSummaryLoaded",
            Self::ProjectLoadFailed { .. } => "ProjectLoadFailed",
            Self::WorktreesPruned { .. } => "WorktreesPruned",
            Self::InstallDetected { .. } => "InstallDetected",
            Self::GitLogLoaded { .. } => "GitLogLoaded",
            Self::PlanningGitignoreProbed { .. } => "PlanningGitignoreProbed",
            Self::GitCommitDetailLoaded { .. } => "GitCommitDetailLoaded",
            Self::SessionsDetected { .. } => "SessionsDetected",
            Self::SessionLocationsResolved { .. } => "SessionLocationsResolved",
            Self::ArchiveMilestonesDiscovered { .. } => "ArchiveMilestonesDiscovered",
            Self::ArchiveLoaded { .. } => "ArchiveLoaded",
            Self::LauncherMarkersRescanned { .. } => "LauncherMarkersRescanned",
            Self::AgentsScanned { .. } => "AgentsScanned",
            Self::AgentsScanEnded => "AgentsScanEnded",
            Self::LauncherRunsRefreshed { .. } => "LauncherRunsRefreshed",
            Self::LauncherRunRefreshed { .. } => "LauncherRunRefreshed",
            Self::LauncherMarkerScanned { .. } => "LauncherMarkerScanned",
            Self::OwnerDigestLoaded { .. } => "OwnerDigestLoaded",
            Self::OwnerDigestFailed { .. } => "OwnerDigestFailed",
            Self::LauncherStopRequested { .. } => "LauncherStopRequested",
            Self::LauncherStopped { .. } => "LauncherStopped",
            Self::OwnerAcknowledged { .. } => "OwnerAcknowledged",
            Self::ClipboardCopied { .. } => "ClipboardCopied",
            Self::DriverSteerRequested { .. } => "DriverSteerRequested",
            Self::DriverSteered { .. } => "DriverSteered",
            Self::DriverEditRequested { .. } => "DriverEditRequested",
            Self::DriverEditReady { .. } => "DriverEditReady",
            Self::DriverEditStale { .. } => "DriverEditStale",
            Self::DriverEditFailed { .. } => "DriverEditFailed",
            Self::DriverEditReopen { .. } => "DriverEditReopen",
            Self::DriverEditApply { .. } => "DriverEditApply",
            Self::DriverEditDone { .. } => "DriverEditDone",
            Self::DriverEditDiscard { .. } => "DriverEditDiscard",
            Self::DriverEditDiscarded { .. } => "DriverEditDiscarded",
            Self::DriverLaunchPreflightRequested { .. } => "DriverLaunchPreflightRequested",
            Self::DriverLaunchPreflighted { .. } => "DriverLaunchPreflighted",
            Self::DriverLaunchRequested { .. } => "DriverLaunchRequested",
            Self::DriverNewRunRequested { .. } => "DriverNewRunRequested",
            Self::DriverNewRunCreated { .. } => "DriverNewRunCreated",
            Self::DriverNewRunChecked { .. } => "DriverNewRunChecked",
            Self::DriverNewRunLeft { .. } => "DriverNewRunLeft",
            Self::DriverLaunched { .. } => "DriverLaunched",
            Self::OneoffTodosRequested { .. } => "OneoffTodosRequested",
            Self::OneoffTodosListed { .. } => "OneoffTodosListed",
            Self::OneoffRunRequested { .. } => "OneoffRunRequested",
            Self::OneoffRunStarted { .. } => "OneoffRunStarted",
            Self::OneoffCommandRequested { .. } => "OneoffCommandRequested",
            Self::OneoffDiscardRefused { .. } => "OneoffDiscardRefused",
            Self::OneoffResumeRequested { .. } => "OneoffResumeRequested",
            Self::OneoffScanned { .. } => "OneoffScanned",
            Self::OneoffRecycled { .. } => "OneoffRecycled",
            Self::OneoffCommandDone { .. } => "OneoffCommandDone",
            Self::OneoffViewerOpen { .. } => "OneoffViewerOpen",
            Self::OneoffDiffRequested { .. } => "OneoffDiffRequested",
            Self::OneoffDiffLoaded { .. } => "OneoffDiffLoaded",
            Self::OneoffDiffExportRequested { .. } => "OneoffDiffExportRequested",
            Self::OneoffDiffExported { .. } => "OneoffDiffExported",
            Self::OneoffStreamBatch { .. } => "OneoffStreamBatch",
            Self::OneoffInjectRequested { .. } => "OneoffInjectRequested",
            Self::OneoffInjectDone { .. } => "OneoffInjectDone",
            Self::OneoffStatusRefreshed { .. } => "OneoffStatusRefreshed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_new_variant_is_plain_data_so_action_stays_clone() {
        // Fails here if a later field breaks `Clone`.
        let refreshed = Action::LauncherRunsRefreshed {
            alias: "proj".to_string(),
            launcher_runs: Vec::new(),
            detail: None,
            log: None,
        };
        assert!(matches!(
            refreshed.clone(),
            Action::LauncherRunsRefreshed { .. }
        ));

        let one = Action::LauncherRunRefreshed {
            alias: "proj".to_string(),
            run_id: "20261020-a".to_string(),
            detail: Err("no frontmatter block".to_string()),
            log: None,
        };
        assert!(matches!(one.clone(), Action::LauncherRunRefreshed { .. }));

        let scanned = Action::LauncherMarkerScanned {
            alias: "proj".to_string(),
            marker: crate::ui::screens::driver_run::LauncherMarker::default(),
        };
        assert!(matches!(
            scanned.clone(),
            Action::LauncherMarkerScanned { .. }
        ));

        let acknowledged = Action::OwnerAcknowledged {
            alias: "proj".to_string(),
            file: "03-UAT.md".to_string(),
            outcome: "Acknowledged 03-UAT.md via gsd-core (uncommitted)".to_string(),
        };
        assert!(matches!(
            acknowledged.clone(),
            Action::OwnerAcknowledged { .. }
        ));

        let copied = Action::ClipboardCopied {
            outcome: "Copied 1 line via wl-copy".to_string(),
        };
        assert!(matches!(copied.clone(), Action::ClipboardCopied { .. }));

        let filled = Action::OwnerDigestLoaded {
            alias: "proj".to_string(),
            digest: Box::new(OwnerDigest::default()),
        };
        assert!(matches!(filled.clone(), Action::OwnerDigestLoaded { .. }));

        let failed = Action::OwnerDigestFailed {
            alias: "proj".to_string(),
        };
        assert!(matches!(failed.clone(), Action::OwnerDigestFailed { .. }));

        let steered = Action::DriverSteered {
            alias: "proj".to_string(),
            run_id: "20261020-a".to_string(),
            op: crate::driver::steer::SteerOp::SetControl("pause".to_string()),
            outcome: crate::driver::steer::SteerOutcome::Written {
                lock_timed_out: false,
            },
        };
        assert!(matches!(steered.clone(), Action::DriverSteered { .. }));
    }

    #[test]
    fn the_name_of_a_key_action_does_not_contain_the_key() {
        use crossterm::event::{KeyCode, KeyModifiers};
        for code in [KeyCode::Char('z'), KeyCode::Char('7'), KeyCode::Enter] {
            let key = Action::RawKey(KeyEvent::new(code, KeyModifiers::CONTROL));
            assert_eq!(key.name(), "RawKey");
        }
        assert_eq!(Action::Tick.name(), "Tick");
        let copied = Action::ClipboardCopied {
            outcome: "secret".to_string(),
        };
        assert_eq!(copied.name(), "ClipboardCopied");
    }
}
