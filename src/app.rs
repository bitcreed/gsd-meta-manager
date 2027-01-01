use crate::action::Action;
use crate::agents::ScanCursor;
use crate::background::{spawn_detached, Job, Spot};
use crate::change_tracker::ChangeTracker;
use crate::config::{self, Config};
use crate::registry;
use crate::session_detector::ClaudeSession;
use crate::state_reader::summary::ProjectSummary;
use crate::state_reader::{self, ProjectPresence, ProjectState};
use crate::ui::screens::normal::NormalScreen;
use crate::ui::screens::{AppContext, Screen, ScreenAction};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::widgets::TableState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum DetailSubView {
    /// The default tab of the detail view.
    #[default]
    RoadmapViz,
    /// The tab labelled `Phases`.
    Pipeline,
    Backlog,
    GitHistory,
    Queue,
    Sessions,
    /// The Sessions tab's `Agents` sub-view, not a tab of its own. Observe only: no key acts on an
    /// agent.
    Agents,
    /// The Docs tab's `Milestones` sub-view, not a tab of its own; shares Docs' index with
    /// [`Self::Browse`].
    Archive,
    Defaults,
    /// The Docs tab's `Files` sub-view, the `.planning/` browser and Docs' default.
    Browse,
    /// Run list, run detail and live output.
    Driver,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FilterColumn {
    All,
    Name,
    Phase,
    Status,
    /// Rows satisfying [`crate::ui::screens::needs_human`]. A predicate, not a column: `/h` alone
    /// lists every project waiting on a human.
    NeedsHuman,
    /// A predicate like [`FilterColumn::NeedsHuman`]. `None` is any lane, `Some` keeps rows with a
    /// count in that lane; `blocked` is not a lane.
    OwnerWork(Option<crate::ui::screens::owner::OwnerLane>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatusCategory {
    Active,
    Idle,
    Blocked,
    Complete,
    Unknown,
}

/// The suffix grammar is `term/x`; `y` takes an optional lane (`/y test`, `/yt`). The search prompt
/// adds its own `/`, so `//h` on screen is `/h` stored.
pub fn parse_filter(input: &str) -> (String, FilterColumn) {
    use crate::ui::screens::owner::OwnerLane;
    // Lane words and short forms match before bare `/y`; any other word after `/y ` is a plain
    // term.
    for (suffix, lane) in [
        ("/y test", Some(OwnerLane::Test)),
        ("/y decide", Some(OwnerLane::Decide)),
        ("/y fix", Some(OwnerLane::Fix)),
        ("/yt", Some(OwnerLane::Test)),
        ("/yd", Some(OwnerLane::Decide)),
        ("/yf", Some(OwnerLane::Fix)),
        ("/y", None),
    ] {
        if let Some(term) = input.strip_suffix(suffix) {
            return (term.to_string(), FilterColumn::OwnerWork(lane));
        }
    }
    if let Some(term) = input.strip_suffix("/p") {
        (term.to_string(), FilterColumn::Phase)
    } else if let Some(term) = input.strip_suffix("/n") {
        (term.to_string(), FilterColumn::Name)
    } else if let Some(term) = input.strip_suffix("/s") {
        (term.to_string(), FilterColumn::Status)
    } else if let Some(term) = input.strip_suffix("/h") {
        (term.to_string(), FilterColumn::NeedsHuman)
    } else {
        (input.to_string(), FilterColumn::All)
    }
}

/// The age is recomputed at render, so only a live selected run on the Driver tab needs a frame
/// each tick; reads only the cache.
pub fn launcher_heartbeat_redraw_wanted(
    top_screen_name: &str,
    sub_view: Option<&DetailSubView>,
    cache: Option<&crate::ui::screens::ProjectViewCache>,
) -> bool {
    driver_tab_is_on_top(top_screen_name, sub_view)
        && crate::ui::screens::driver_run::selected_run_is_live(cache)
}

/// Shared by the heartbeat repaint and the run-list rescan. The rescan must not require a live run:
/// a run that just ended is when the list goes stale.
pub fn driver_tab_is_on_top(top_screen_name: &str, sub_view: Option<&DetailSubView>) -> bool {
    top_screen_name == crate::ui::screens::detail::DetailScreen::NAME
        && matches!(sub_view, Some(DetailSubView::Driver))
}

/// Blocking (run listing and lock probes), so never on the render thread. A project without runs
/// still gets an entry, so the handler's wholesale replacement is what clears markers.
pub fn launcher_markers_for(
    projects: &HashMap<String, crate::config::RegisteredProject>,
    now: std::time::SystemTime,
) -> HashMap<String, crate::ui::screens::driver_run::LauncherMarker> {
    projects
        .iter()
        .map(|(alias, project)| {
            let entries = crate::state_reader::driver_frontmatter::list_driver_runs(
                &project.path,
                crate::ui::screens::LAUNCHER_RUNS_LISTED,
            );
            (
                alias.clone(),
                crate::ui::screens::driver_run::launcher_marker(&entries, now),
            )
        })
        .collect()
}

/// A canonical gsd-core status (`STATUS_LIFECYCLE_ENUM`) or free text; checks run from most to
/// least important, as free text can name several.
pub fn classify_status(status: &str) -> StatusCategory {
    // Only milestone-terminal statuses are Complete; `All phases complete` still awaits audit and
    // completion, so it is Idle.
    if state_reader::state_md::is_milestone_terminal(status) {
        return StatusCategory::Complete;
    }
    if state_reader::state_md::is_all_phases_complete(status) {
        return StatusCategory::Idle;
    }
    let s = status.to_lowercase();
    // For what is also part of a word that says the opposite: `unblocked`, `inactive`.
    let has_word = |word: &str| s.split(|c: char| !c.is_alphanumeric()).any(|w| w == word);
    if has_word("blocked") {
        StatusCategory::Blocked
    } else if has_word("paused") {
        // Before the rest, which can name what was paused.
        StatusCategory::Idle
    } else if s.contains("executing") || has_word("active") || s.contains("in progress") {
        StatusCategory::Active
    } else if has_word("discussing")
        || s.contains("human_needed")
        || s.contains("human needed")
        || s.contains("ready for verification")
        || s.contains("verifying")
    {
        // gsd-core's awaiting-verification, discussion and human-verification statuses: a user step
        // is next, so Idle, never Complete or Unknown.
        StatusCategory::Idle
    } else if s.contains("complete") || s.contains("done") {
        StatusCategory::Complete
    } else if s.contains("idle") || s.contains("ready") || s.contains("plan") {
        StatusCategory::Idle
    } else {
        StatusCategory::Unknown
    }
}

/// Higher wins when a project's scopes disagree.
fn status_precedence(category: &StatusCategory) -> u8 {
    match category {
        StatusCategory::Blocked => 4,
        StatusCategory::Active => 3,
        StatusCategory::Idle => 2,
        StatusCategory::Unknown => 1,
        StatusCategory::Complete => 0,
    }
}

/// Highest of root `STATE.md` and every workstream: Blocked > Active > Idle > Unknown > Complete,
/// so done means every scope is. Pure: safe to call per frame.
pub fn project_status_category(state: &ProjectState) -> StatusCategory {
    let mut best = classify_status(&state.status);
    for ws in &state.workstreams {
        let candidate = classify_status(&ws.state.status);
        if status_precedence(&candidate) > status_precedence(&best) {
            best = candidate;
        }
    }
    best
}

/// Deliberately not a phase: a wrong number that looks right is worse than an admission.
pub const UNREADABLE_STATE_LABEL: &str = "! STATE.md unreadable";

/// Prefixed when STATE.md parsed only after an in-memory repair: a fixed file might show another
/// value.
pub const RECOVERED_STATE_MARKER: &str = "~ ";

/// A missing folder makes every count a default, so no phase is guessed. The filter matches this
/// text (`/missing`).
pub const MISSING_FOLDER_LABEL: &str = "(missing)";

/// Distinct from [`MISSING_FOLDER_LABEL`]: a different fix. A just-created project shows it until
/// GSD writes `.planning/`.
pub const NO_PLANNING_LABEL: &str = "(no .planning)";

/// Names the fault's line when known, never an invented one. The column is left to the detail pane.
pub fn unreadable_state_label(
    position: Option<crate::state_reader::state_md::FrontmatterFaultPosition>,
) -> String {
    match position {
        Some(p) => format!("{UNREADABLE_STATE_LABEL} (line {})", p.line),
        None => UNREADABLE_STATE_LABEL.to_string(),
    }
}

pub fn format_phase_display(state: &ProjectState) -> String {
    let facts = PhaseFacts {
        presence: state.presence,
        unreadable: state.state_md_unreadable,
        fault_position: state.state_md_fault_position,
        recovered: state.state_md_recovered,
        phase_name: &state.current_phase_name,
        completed: state.completed_phases,
        total: state.total_phases,
        milestone: &state.milestone,
    };
    document_phase_display(&facts, || Some(numbered_phase_label(state))).unwrap_or_default()
}

/// `None` when the label needs the project's phases, which a summary does not read.
pub fn summary_phase_display(summary: &ProjectSummary) -> Option<String> {
    let facts = PhaseFacts {
        presence: summary.presence,
        unreadable: summary.state_md_unreadable,
        fault_position: summary.state_md_fault_position,
        recovered: summary.state_md_recovered,
        phase_name: &summary.current_phase_name,
        completed: summary.completed_phases,
        total: summary.total_phases,
        milestone: &summary.milestone,
    };
    document_phase_display(&facts, || None)
}

struct PhaseFacts<'a> {
    presence: ProjectPresence,
    unreadable: bool,
    fault_position: Option<crate::state_reader::state_md::FrontmatterFaultPosition>,
    recovered: bool,
    phase_name: &'a str,
    completed: u32,
    total: u32,
    milestone: &'a str,
}

/// `numbered` is asked only when the documents name no phase and no finished milestone.
fn document_phase_display(
    facts: &PhaseFacts,
    numbered: impl FnOnce() -> Option<String>,
) -> Option<String> {
    // A missing project has no phase; this outranks the unreadable and recovered branches.
    match facts.presence {
        ProjectPresence::FolderMissing => return Some(MISSING_FOLDER_LABEL.to_string()),
        ProjectPresence::NoPlanning => return Some(NO_PLANNING_LABEL.to_string()),
        ProjectPresence::Present => {}
    }
    // A count-derived label while STATE.md is unreadable would be a guess that looks like fact.
    if facts.unreadable {
        return Some(unreadable_state_label(facts.fault_position));
    }
    // STATE.md's `current_phase_name` is more accurate than the count-derived label.
    let label = if !facts.phase_name.is_empty() {
        facts.phase_name.to_string()
    } else if facts.completed >= facts.total && facts.total > 0 {
        if facts.milestone.is_empty() {
            "Complete".to_string()
        } else {
            format!("{} Complete", facts.milestone)
        }
    } else {
        numbered()?
    };
    if facts.recovered {
        return Some(format!("{RECOVERED_STATE_MARKER}{label}"));
    }
    Some(label)
}

/// The label of the active phase, for a project whose documents do not name it.
fn numbered_phase_label(state: &ProjectState) -> String {
    // A custom or bracket phase is no `PhaseNum`: draw the id the project writes. A numeric id
    // keeps its `P`.
    let active_id = state.active_phase_id();
    if crate::state_reader::phase_num::PhaseNum::parse(&active_id).is_none() {
        let phase_name = state
            .roadmap_phase(&active_id)
            .map(|p| p.name.as_str())
            .unwrap_or("Unknown");
        let shown = state.identity.phase_label(&active_id);
        return format!("{shown}: {phase_name}");
    }
    let phase_num = state.active_phase_number();
    let phase_name = state
        .phases
        .iter()
        .find(|p| {
            crate::state_reader::phase_num::PhaseNum::parse(&p.number).as_ref() == Some(&phase_num)
        })
        .map(|p| p.name.as_str())
        .unwrap_or("Unknown");
    format!("P{}: {}", phase_num, phase_name)
}

/// `ws*` for the workstream `.planning/active-workstream` names, else `ws`; used on every screen.
pub fn workstream_marker(ws: &crate::state_reader::workstreams::WorkstreamState) -> &'static str {
    if ws.active {
        "ws*"
    } else {
        "ws"
    }
}

/// STATE.md's `milestone`, else the directory name. Third-party text: the caller escapes it.
pub fn workstream_milestone_label(ws: &crate::state_reader::workstreams::WorkstreamState) -> &str {
    let milestone = ws.state.milestone.trim();
    if milestone.is_empty() {
        ws.name.as_str()
    } else {
        milestone
    }
}

/// E.g. `ws v0.14`. Third-party text: the caller escapes it.
pub fn workstream_tag(ws: &crate::state_reader::workstreams::WorkstreamState) -> String {
    format!(
        "{} {}",
        workstream_marker(ws),
        workstream_milestone_label(ws)
    )
}

/// `ws v0.14 P26: Name`, a line of its own because a count in the phase label gets clipped; the
/// identifying words come first. Unreadable or repaired STATE.md shows as in
/// [`format_phase_display`].
/// Third-party text: the caller escapes it.
pub fn format_workstream_display(
    ws: &crate::state_reader::workstreams::WorkstreamState,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    let marker = workstream_marker(ws);
    let label = workstream_milestone_label(ws);
    if ws.state.state_md_unreadable {
        return format!(
            "{marker} {label} {}",
            unreadable_state_label(ws.state.state_md_fault_position)
        );
    }
    let recovered = if ws.state.state_md_recovered {
        RECOVERED_STATE_MARKER
    } else {
        ""
    };
    // A numeric focus draws `P5`; a custom or bracket one as the project writes it.
    match ws.focus_phase_id(now) {
        Some(id) => {
            let name = ws
                .focus_phase(now)
                .map(|phase| phase.name.as_str())
                .unwrap_or("Unknown");
            let shown = ws.state.identity.phase_label(&id);
            format!("{marker} {recovered}{label} {shown}: {name}")
        }
        None => format!("{marker} {recovered}{label}"),
    }
}

/// Built by `src/main.rs`, so the library, not the loop, decides what a failed editor means for an
/// edit temp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorExit {
    Success,
    /// The status as displayed.
    Failed(String),
    /// The program and the error.
    SpawnError(String),
}

/// Keyed by temp path in [`App::edit_sessions`]. The apply checks the live body against `base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSession {
    pub alias: String,
    pub run_id: String,
    pub run_dir: PathBuf,
    pub base: String,
    /// Part of the new-run flow: once applied or unchanged, `driver check` runs and the launch form
    /// follows.
    pub then_launch: bool,
}

/// The Driver tab's two process-facing calls, injectable because `launch` re-executes `current_exe`
/// (a unit test would start the test binary). The real path is proven in
/// `tests/driver_tab_launch_e2e.rs`. `detect` runs `bwrap`, `systemd-run`, `systemctl` and `claude
/// --version`.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy)]
pub struct LaunchSeams {
    pub launch: fn(
        &crate::launcher::run::LaunchOptions,
        Option<&Path>,
    ) -> Result<u32, crate::launcher::LauncherError>,
    pub detect: fn() -> crate::launcher::host::HostCaps,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Default for LaunchSeams {
    fn default() -> Self {
        Self {
            launch: crate::launcher::run::launch_detached,
            detect: crate::launcher::host::detect,
        }
    }
}

/// A seam like [`LaunchSeams`], as the real one re-executes this binary; separate so tests building
/// that struct stay unchanged.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy)]
pub struct OneoffSeams {
    pub run: fn(
        &crate::oneoff::launch::OneoffOptions,
        Option<&Path>,
    ) -> Result<crate::oneoff::launch::Started, crate::launcher::LauncherError>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Default for OneoffSeams {
    fn default() -> Self {
        Self {
            run: crate::oneoff::launch::run_detached,
        }
    }
}

/// News, not an answer, so it only replaces another line of its kind.
const UPDATED: &str = "Updated: ";

/// The longest a message stays on the status line.
const LONGEST_STATUS: std::time::Duration = std::time::Duration::from_secs(12);

/// How long `text` stays on the status line: 3 s, and a second more for every 15
/// characters beyond 40, because a long line takes longer to read.
fn status_lifetime(text: &str) -> std::time::Duration {
    let extra = text.chars().count().saturating_sub(40) / 15;
    let secs = u64::try_from(extra).unwrap_or(u64::MAX).saturating_add(3);
    std::time::Duration::from_secs(secs).min(LONGEST_STATUS)
}

/// For work that ran on for a while, when the user may look away: it stays [`LONGEST_STATUS`], its
/// stamp set ahead of now.
fn lasting_status(text: String) -> Option<(String, std::time::Instant)> {
    let now = std::time::Instant::now();
    let extra = LONGEST_STATUS.saturating_sub(status_lifetime(&text));
    Some((text, now.checked_add(extra).unwrap_or(now)))
}

/// Removed by the answer.
const OPENING_EDIT: &str = "Opening DIRECTION.md...";
const APPLYING_EDIT: &str = "Applying the edit...";
const CREATING_RUN: &str = "Creating the run...";
const WRITING_DIFF: &str = "Writing the merge diff...";

pub struct App {
    pub should_quit: bool,
    pub needs_redraw: bool,
    pub ctx: AppContext,
    pub screen_stack: Vec<Box<dyn Screen>>,
    pub active_sessions: Vec<ClaudeSession>,
    pub session_poll_counter: u32,
    /// File to open in $EDITOR after suspending the TUI, at the 1-based line if given (see
    /// [`editor_args`]).
    pub pending_editor: Option<(PathBuf, Option<usize>)>,
    /// Written by the main loop after the next frame, never from `render` or a key handler.
    pub pending_osc52: Option<String>,
    /// Stop flags of this App's landings by `<alias>/<run-id>`, set by a stop or quit.
    pub oneoff_landings: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
        >,
    >,
    /// Ends the cleanup scan ([`App::start_oneoff_recycle`]) before its next project.
    recycle_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Pending DIRECTION.md edits by temp path; [`App::after_editor`] applies them.
    pub edit_sessions: HashMap<PathBuf, EditSession>,
    /// Temps whose editor did not open because the user was elsewhere; the next `e` opens them.
    prepared_edits: std::collections::HashSet<PathBuf>,
    /// Runs whose next editor session belongs to the new-run flow, until the flow ends.
    pub new_run_flow: std::collections::HashSet<(String, String)>,
    /// Aliases whose change fell inside the 500 ms re-parse window: a burst's last write is often
    /// the one the digest needs, so the tick re-parses them after it.
    pub reparse_pending: std::collections::HashSet<String>,
    /// UTC hour of the last owner-age sweep; see [`App::sweep_owner_ages`].
    pub owner_age_hour: Option<i64>,
    /// `(modified, length)` of `config.json` last seen; the session poll adopts the file only when
    /// it moves. Only one job looks at a time.
    config_stamp: std::sync::Arc<std::sync::Mutex<Option<(std::time::SystemTime, u64)>>>,
    /// A session poll has not answered yet, so no second one is started.
    session_poll_in_flight: bool,
    /// A launcher-marker scan has not answered yet.
    marker_scan_in_flight: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub launch_seams: LaunchSeams,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub oneoff_seams: OneoffSeams,
    /// From `preferences.mouse`, flipped by `M`; the main loop applies it to the terminal.
    pub mouse_capture: bool,
    /// Reset by every key press.
    click_tracker: crate::ui::mouse::ClickTracker,
    /// The keys and clicks so far ([`Spot::Inputs`]).
    inputs: u64,
}

/// The argv that opens `path`, at `line` for editors with known syntax. An unknown editor gets the
/// path alone: a guessed `+N` could open a file named `+N`.
pub fn editor_args(
    editor: &str,
    path: &std::path::Path,
    line: Option<usize>,
) -> Vec<std::ffi::OsString> {
    use std::ffi::OsString;
    let Some(line) = line.filter(|n| *n > 0) else {
        return vec![path.as_os_str().to_owned()];
    };
    let name = std::path::Path::new(editor)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let with_suffix = || {
        let mut arg = path.as_os_str().to_owned();
        arg.push(format!(":{line}"));
        arg
    };
    match name.as_str() {
        "vi" | "vim" | "nvim" | "view" | "gvim" | "vis" | "nano" | "pico" | "emacs"
        | "emacsclient" | "kak" | "micro" | "joe" | "jed" | "ne" | "mg" => {
            vec![
                OsString::from(format!("+{line}")),
                path.as_os_str().to_owned(),
            ]
        }
        "code" | "code-insiders" | "codium" | "vscodium" | "cursor" => {
            vec![OsString::from("-g"), with_suffix()]
        }
        "hx" | "helix" | "subl" | "zed" => vec![with_suffix()],
        _ => vec![path.as_os_str().to_owned()],
    }
}

/// `$VISUAL`/`$EDITOR` may carry arguments: like git, an existing file or a string without shell
/// characters is the program, anything else runs `sh -c '<editor> "$@"'`.
/// The path is never interpolated into the script, only passed as argv, so a hostile directory name
/// runs nothing.
/// Builds no `Command` (spawn allowlist). An empty string is `vi`.
pub fn editor_command(
    editor: &str,
    path: &std::path::Path,
    line: Option<usize>,
) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
    use std::ffi::OsString;
    let editor = match editor.trim() {
        "" => "vi",
        trimmed => trimmed,
    };
    #[cfg(unix)]
    if !std::path::Path::new(editor).is_file() && editor.contains(is_shell_special) {
        let mut argv = vec![
            OsString::from("-c"),
            OsString::from(format!("{editor} \"$@\"")),
            OsString::from(editor),
        ];
        argv.extend(editor_args(first_word(editor), path, line));
        return (OsString::from("sh"), argv);
    }
    (OsString::from(editor), editor_args(editor, path, line))
}

/// Git's shell-special set: a string holding any of these is handed to `sh`.
#[cfg(unix)]
fn is_shell_special(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '|' | '&'
                | ';'
                | '<'
                | '>'
                | '('
                | ')'
                | '$'
                | '`'
                | '\\'
                | '"'
                | '\''
                | '*'
                | '?'
                | '['
                | '#'
                | '~'
                | '='
                | '%'
        )
}

/// The first word of an editor string, surrounding quotes removed: `code -w` is
/// `code`, `"/opt/My Editors/nvim" -u NONE` is `/opt/My Editors/nvim`.
#[cfg(unix)]
fn first_word(editor: &str) -> &str {
    let editor = editor.trim_start();
    for quote in ['"', '\''] {
        if let Some(rest) = editor.strip_prefix(quote) {
            return rest.split(quote).next().unwrap_or(rest);
        }
    }
    editor.split_whitespace().next().unwrap_or(editor)
}

/// How often the viewer's tail looks at the run's files when nothing is new.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const ONEOFF_TAIL_POLL: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct TailSpec {
    alias: String,
    run_id: String,
    epoch: u64,
    /// The run dir, or its `land/<n>` attempt dir.
    stream_dir: PathBuf,
    /// The run dir's parent, for the liveness re-read.
    project_dir: PathBuf,
    /// `None` for the run's own stream.
    attempt: Option<u32>,
}

/// Blocking I/O, so on its own thread: replays then follows until cancelled, the channel closes or
/// the finished run is drained. A resolver attempt is live while the land lock is held and it is
/// the newest.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn oneoff_tail_loop(
    spec: &TailSpec,
    mut info: crate::ui::screens::oneoff_viewer::RunInfo,
    cancel: &std::sync::atomic::AtomicBool,
    tx: &UnboundedSender<Action>,
) {
    use crate::oneoff::store::{read_view, LiveState};
    use crate::oneoff::stream::{FollowBatch, Follower, Meter};
    use std::sync::atomic::Ordering;

    let mut follower = Follower::new(&spec.stream_dir);
    let mut last: Option<(Meter, crate::ui::screens::oneoff_viewer::RunInfo)> = None;
    let mut meter = Meter::default();
    let mut tick: u64 = 0;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let finished_before = matches!(info.live, LiveState::Finished | LiveState::Crashed);
        let batch = follower.poll().unwrap_or_else(|_| FollowBatch {
            lines: Vec::new(),
            meter: meter.clone(),
        });
        meter = batch.meter.clone();
        if tick & 3 == 0 {
            if let Some(view) = read_view(&spec.project_dir, &spec.run_id) {
                match spec.attempt {
                    None => {
                        info.live = view.live;
                        info.ended_at = view.record.ended_at.clone();
                        info.soft_cap_usd = view.record.soft_cap_usd;
                        info.soft_cap_hit_at = view.record.soft_cap_hit_at.clone();
                    }
                    Some(n) => {
                        info.live = resolver_live(&view, n);
                    }
                }
            }
        }
        tick += 1;
        let drained = batch.lines.is_empty();
        let done = finished_before && drained;
        let current = (meter.clone(), info.clone());
        if !drained || done || last.as_ref() != Some(&current) {
            let sent = tx.send(Action::OneoffStreamBatch {
                alias: spec.alias.clone(),
                run_id: spec.run_id.clone(),
                epoch: spec.epoch,
                lines: batch.lines,
                meter: meter.clone(),
                info: info.clone(),
                done,
            });
            if sent.is_err() {
                return;
            }
            last = Some(current);
        }
        if done {
            return;
        }
        if drained {
            std::thread::sleep(ONEOFF_TAIL_POLL);
        }
    }
}

/// A resolver's liveness is its run's land lock: live only if landing and `n` is newest.
fn resolver_live(
    view: &crate::oneoff::store::OneoffView,
    n: u32,
) -> crate::oneoff::store::LiveState {
    use crate::oneoff::store::LiveState;
    // A `--from master` resume's resolver runs while the run is still preparing.
    let resume_merge_runs = view.live == LiveState::Preparing
        && view.record.resumed_from.is_some()
        && view.land_attempts.last() == Some(&n);
    if (view.landing && view.land_attempts.last() == Some(&n)) || resume_merge_runs {
        LiveState::Running
    } else {
        LiveState::Finished
    }
}

impl App {
    /// Re-reads cached files that were edited, and the project's Backlog, so no stale text is
    /// shown.
    pub fn refresh_after_editor(&mut self, edited: &std::path::Path) {
        const REREAD: Job = Job::read("reread edited file");
        self.needs_redraw = true;
        let projects = self.ctx.config.projects.iter();
        let edited_in: Vec<String> = projects
            .filter(|(_, project)| edited.starts_with(project.path.join(".planning")))
            .map(|(alias, _)| alias.clone())
            .collect();
        for alias in edited_in {
            self.ctx.schedule_backlog_refresh(&alias);
        }
        let caches = &self.ctx.view_cache;
        if !caches.values().any(|cache| cache.shows_file(edited)) {
            return;
        }
        let edited = edited.to_path_buf();
        let action = self.ctx.run_in_background(REREAD, move || {
            let text = crate::browser::read_md_file(&edited);
            Box::new(move |ctx| {
                for cache in ctx.view_cache.values_mut() {
                    cache.replace_file_text(&edited, &text);
                }
                ScreenAction::None
            })
        });
        self.process_screen_action(action);
    }

    /// A clean exit dispatches the apply off the render thread; a failed editor writes nothing and
    /// keeps the temp. A GUI editor that returns at once reads as "no changes".
    pub fn after_editor(&mut self, path: &Path, exit: EditorExit) {
        self.refresh_after_editor(path);
        let Some(session) = self.edit_sessions.get(path).cloned() else {
            return;
        };
        match exit {
            EditorExit::Success => {
                self.start_apply(path.to_path_buf(), &session, false);
            }
            EditorExit::Failed(status) | EditorExit::SpawnError(status) => {
                self.edit_sessions.remove(path);
                // An editor failure ends the new-run flow with the run left unlaunched.
                self.new_run_flow
                    .remove(&(session.alias.clone(), session.run_id.clone()));
                self.ctx.error_message = Some(
                    crate::ui::screens::driver_steer::editor_failed_message(&status, path),
                );
                self.needs_redraw = true;
            }
        }
    }

    /// The temp stays until the library says it was applied or unchanged.
    fn start_apply(&mut self, temp: PathBuf, session: &EditSession, accept_lint: bool) {
        // The apply writes DIRECTION.md, so it keeps its own refusal.
        if !crate::ui::screens::driver_steer::can_steer() {
            self.refuse_steering(
                crate::ui::screens::driver_steer::STEERING_UNSUPPORTED_PLATFORM.to_string(),
            );
            return;
        }
        let Some(tx) = self.ctx.event_tx.clone() else {
            self.refuse_steering(format!(
                "Could not write DIRECTION.md for '{}': this session has no event channel. Nothing was written. Your text is kept at {}.",
                crate::text::render_for_terminal(&session.alias),
                crate::text::render_for_terminal(&temp.display().to_string())
            ));
            return;
        };
        self.say_waiting(APPLYING_EDIT);
        let session = session.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = crate::driver::steer::apply_edit(
                &session.run_dir,
                &temp,
                &session.base,
                accept_lint,
            );
            let _ = tx.send(Action::DriverEditDone {
                alias: session.alias,
                run_id: session.run_id,
                temp,
                outcome,
            });
        });
    }

    pub fn new(config_path: PathBuf) -> anyhow::Result<Self> {
        // Plain `load_config`, as the first frame waits for it; stale worktree entries are pruned
        // in the background ([`App::start_housekeeping`]).
        let config = config::load_config(&config_path)?;
        Ok(Self::from_config(config, config_path))
    }

    /// An `App` with an empty config and no disk access, so tests do not depend on what the machine
    /// has registered.
    pub fn new_for_test() -> Self {
        let mut app = Self::from_config(Config::new(), PathBuf::from("/nonexistent/config.json"));
        // On in this fixture, or test verdicts would depend on whether
        // `GSDMM_EXPERIMENTAL_FEATURES` is exported. Flag-off tests set it false.
        app.ctx.experimental = true;
        app
    }

    fn from_config(config: Config, config_path: PathBuf) -> Self {
        let mouse_capture = config.preferences.mouse;
        let mut table_state = TableState::default();
        if !config.projects.is_empty() {
            table_state.select(Some(0));
        }

        let mut ctx = AppContext {
            config,
            config_path,
            project_states: HashMap::new(),
            table_state,
            filtered_aliases: Vec::new(),
            filter_text: String::new(),
            change_tracker: ChangeTracker::new(),
            detail_sub_view_per_project: HashMap::new(),
            view_cache: HashMap::new(),
            status_message: None,
            error_message: None,
            event_tx: None,
            reparse_dispatches: 0,
            owner_digests: HashMap::new(),
            owner_digest_failed: std::collections::HashSet::new(),
            owner_ack_busy: std::collections::HashSet::new(),
            owner_copy_busy: false,
            inbox_view: crate::ui::screens::inbox::InboxViewState::default(),
            settle_pending: Default::default(),
            recent_launches: Default::default(),
            agent_views: HashMap::new(),
            agents_scans: Default::default(),
            sort_mode: crate::ui::screens::SortMode::default(),
            watcher: None,
            last_refresh: HashMap::new(),
            loads: Default::default(),
            suggestion_index: 0,
            input_buffer: String::new(),
            needs_redraw: true,
            active_sessions: Vec::new(),
            session_locations: Default::default(),
            archive_cache: crate::archive::ArchiveCache::default(),
            // The one production read of `GSDMM_EXPERIMENTAL_FEATURES`.
            experimental: crate::experimental::experimental_features_enabled(),
            background: Default::default(),
        };
        ctx.filtered_aliases = ctx.sorted_aliases();
        let stamp = config_stamp(&ctx.config_path);

        App {
            should_quit: false,
            needs_redraw: true,
            ctx,
            screen_stack: vec![Box::new(NormalScreen::new())],
            active_sessions: Vec::new(),
            session_poll_counter: 0,
            pending_editor: None,
            pending_osc52: None,
            oneoff_landings: Default::default(),
            recycle_stop: Default::default(),
            edit_sessions: HashMap::new(),
            prepared_edits: Default::default(),
            new_run_flow: std::collections::HashSet::new(),
            reparse_pending: std::collections::HashSet::new(),
            owner_age_hour: None,
            config_stamp: std::sync::Arc::new(std::sync::Mutex::new(stamp)),
            session_poll_in_flight: false,
            marker_scan_in_flight: false,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            launch_seams: LaunchSeams::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            oneoff_seams: OneoffSeams::default(),
            mouse_capture,
            click_tracker: crate::ui::mouse::ClickTracker::default(),
            inputs: 0,
        }
    }

    /// The only place a full re-parse is scheduled; tests count `ctx.reparse_dispatches`, so route
    /// any new site through here. Runs on the loader pool, never two parses of one alias at once.
    /// Counted here so the count is synchronous.
    fn schedule_reparse(&mut self, alias: &str, project_path: &Path) {
        let stale_days = self.ctx.config.preferences.owner_stale_days();
        let Some(loader) = self.ctx.loader() else {
            return;
        };
        loader.submit(|queue| queue.request_reparse(alias, project_path, stale_days));
        self.ctx.reparse_dispatches += 1;
        self.ctx
            .last_refresh
            .insert(alias.to_string(), std::time::Instant::now());
    }

    /// 500 ms from the last dispatch.
    const REPARSE_WINDOW: std::time::Duration = std::time::Duration::from_millis(500);

    fn reparse_window_open(&self, alias: &str, now: std::time::Instant) -> bool {
        self.ctx
            .last_refresh
            .get(alias)
            .is_some_and(|last| now.saturating_duration_since(*last) < Self::REPARSE_WINDOW)
    }

    /// Through [`Self::schedule_reparse`], the only dispatch site.
    fn flush_pending_reparses(&mut self, now: std::time::Instant) {
        if self.reparse_pending.is_empty() {
            return;
        }
        let due: Vec<String> = self
            .reparse_pending
            .iter()
            .filter(|alias| !self.reparse_window_open(alias, now))
            .cloned()
            .collect();
        for alias in due {
            self.reparse_pending.remove(&alias);
            if let Some(path) = self.ctx.config.projects.get(&alias).map(|p| p.path.clone()) {
                self.schedule_reparse(&alias, &path);
            }
        }
    }

    /// Digest ages are whole days counted at read time and re-read only on a file change, so once
    /// per UTC hour projects showing an age are re-parsed. The first call only records the hour.
    fn sweep_owner_ages(&mut self, now: chrono::DateTime<chrono::Utc>) {
        let hour = now.timestamp().div_euclid(3600);
        match self.owner_age_hour.replace(hour) {
            Some(last) if last != hour => {}
            _ => return,
        }
        let due: Vec<(String, PathBuf)> = self
            .ctx
            .config
            .projects
            .iter()
            .filter(|(alias, _)| {
                self.ctx
                    .owner_digest(alias)
                    .is_some_and(|d| !d.groups.is_empty() || d.hidden.todos > 0)
            })
            .map(|(alias, project)| (alias.clone(), project.path.clone()))
            .collect();
        for (alias, path) in due {
            self.schedule_reparse(&alias, &path);
        }
    }

    /// The topmost screen's project, else the selected row: an open view keeps its project when the
    /// dashboard selects another row.
    fn project_on_screen(&self) -> Option<String> {
        let open = self.open_project().map(str::to_owned);
        open.or_else(|| self.ctx.selected_alias())
    }

    fn open_project(&self) -> Option<&str> {
        let mut screens = self.screen_stack.iter().rev();
        screens.find_map(|screen| screen.project_alias())
    }

    fn launcher_heartbeat_redraw_due(&self) -> bool {
        let Some(top) = self.screen_stack.last() else {
            return false;
        };
        let Some(alias) = self.project_on_screen() else {
            return false;
        };
        launcher_heartbeat_redraw_wanted(
            top.name(),
            self.ctx.detail_sub_view_per_project.get(&alias),
            self.ctx.view_cache.get(&alias),
        )
    }

    fn settle_pending_redraw_due(&self) -> bool {
        !self.ctx.settle_pending.is_empty()
            && self.screen_stack.last().is_some_and(|top| {
                top.name() == "inbox"
                    || top.name() == crate::ui::screens::detail::DetailScreen::NAME
            })
    }

    /// A `SIGKILL` emits no file event, so without this a crashed run keeps its `running` glyph.
    /// Only for the visible Driver tab (fleet-sized cost otherwise), and skipped while a listing
    /// still runs.
    fn rescan_driver_tab_if_open(&mut self) {
        let Some(top) = self.screen_stack.last() else {
            return;
        };
        let Some(alias) = self.project_on_screen() else {
            return;
        };
        if !driver_tab_is_on_top(top.name(), self.ctx.detail_sub_view_per_project.get(&alias)) {
            return;
        }
        let Some(path) = self.ctx.config.projects.get(&alias).map(|p| p.path.clone()) else {
            return;
        };
        let listing_runs = self
            .ctx
            .view_cache
            .get(&alias)
            .is_some_and(|cache| cache.launcher_listing.strong_count() > 0);
        if listing_runs {
            return;
        }
        // A SIGKILLed lock emits no file event; this turns the run into `crashed`.
        self.ctx.schedule_launcher_refresh(&alias, &path);
    }

    /// Refuses visibly, never a bare `return`.
    fn project_path_for(&mut self, alias: &str) -> Option<PathBuf> {
        match self.ctx.config.projects.get(alias) {
            Some(project) => Some(project.path.clone()),
            None => {
                self.ctx.error_message = Some(format!("No registered project named '{alias}'"));
                self.needs_redraw = true;
                None
            }
        }
    }

    /// Same `stop_run` as the `driver stop` CLI, on `spawn_blocking` as it waits up to a minute.
    /// Experimental only.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn stop_launcher_run(&mut self, alias: &str, run_id: &str) {
        if !self.ctx.experimental {
            return;
        }
        let Some(path) = self.project_path_for(alias) else {
            return;
        };
        // A stop whose result cannot be reported must be refused visibly.
        let Some(tx) = &self.ctx.event_tx else {
            self.ctx.error_message = Some(format!(
                "Could not stop the launcher run on '{alias}': this session has no event channel."
            ));
            self.needs_redraw = true;
            return;
        };
        let tx = tx.clone();
        let alias_for_task = alias.to_string();
        let run_id_for_task = run_id.to_string();

        tokio::task::spawn_blocking(move || {
            let report = match crate::launcher::stop::stop_run(
                &path,
                &run_id_for_task,
                std::time::Duration::from_secs(60),
            ) {
                Ok(report) => report.to_string(),
                Err(error) => error.to_string(),
            };
            let _ = tx.send(Action::LauncherStopped {
                alias: alias_for_task,
                run_id: run_id_for_task,
                report,
            });
        });

        self.show_status(
            crate::text::render_for_terminal(&format!("Stopping launcher run {run_id} on {alias}"))
                .to_string(),
        );
    }

    /// Experimental gate, registered project, plain-directory run id and reply channel; a refusal
    /// says nothing was started.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn launch_target(
        &mut self,
        alias: &str,
        run_id: &str,
    ) -> Option<(PathBuf, PathBuf, UnboundedSender<Action>)> {
        if !self.ctx.experimental {
            return None;
        }
        let project = self.project_path_for(alias)?;
        let Some(run_dir) = Self::launcher_run_dir(&project, run_id) else {
            self.refuse_steering(format!(
                "Could not launch '{}': it is not a run directory name. Nothing was started.",
                crate::text::render_for_terminal(run_id)
            ));
            return None;
        };
        let Some(tx) = self.ctx.event_tx.clone() else {
            self.refuse_steering(format!(
                "Could not launch {}: this session has no event channel. Nothing was started.",
                crate::text::render_for_terminal(run_id)
            ));
            return None;
        };
        Some((project, run_dir, tx))
    }

    /// From `driver.egress`; a malformed entry refuses the launch and the caller starts nothing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn egress_allow_for(&mut self, alias: &str, refusal: &str) -> Option<Vec<String>> {
        match self.ctx.config.egress_allowlist_for(alias) {
            Ok(hosts) => Some(hosts),
            Err(error) => {
                let error = crate::text::render_for_terminal(&error);
                self.show_status(format!("{refusal}: {error}"));
                None
            }
        }
    }

    /// Host check and `driver check` lint off the render thread; probes go through the `detect`
    /// seam.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn request_launch_preflight(&mut self, alias: &str, run_id: &str) {
        let Some((_project, run_dir, tx)) = self.launch_target(alias, run_id) else {
            return;
        };
        let detect = self.launch_seams.detect;
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        let _ = spawn_detached("preflight", move || {
            let caps = detect();
            let preflight = crate::ui::screens::driver_launch::launch_preflight(&run_dir, &caps);
            let _ = tx.send(Action::DriverLaunchPreflighted {
                alias,
                run_id,
                preflight,
            });
        });
    }

    /// Same options as `driver launch`, through the detached `launch` seam on `spawn_blocking`.
    /// Registry reads happen first; closing the TUI never stops the run.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn request_launch(&mut self, alias: &str, run_id: &str, mut args: crate::cli::LaunchArgs) {
        let Some((project, _run_dir, tx)) = self.launch_target(alias, run_id) else {
            return;
        };
        // The id and project are the ones the form named, whatever the arguments carry.
        args.run_id = run_id.to_string();
        args.project = alias.to_string();
        let open_pr = self.ctx.config.preferences.driver_open_pr();
        let opt_in = self
            .ctx
            .config
            .projects
            .get(alias)
            .and_then(|project| project.driver_opt_in.clone());
        let Some(egress_allow) = self.egress_allow_for(
            alias,
            &format!("Not launching {}", crate::text::render_for_terminal(run_id)),
        ) else {
            return;
        };
        let config_path = self.ctx.config_path.clone();
        let launch = self.launch_seams.launch;
        let (alias_for_task, run_id_for_task) = (alias.to_string(), run_id.to_string());
        tokio::task::spawn_blocking(move || {
            let options = crate::ui::screens::driver_launch::launch_options_for(
                &alias_for_task,
                &project,
                &args,
                open_pr,
                opt_in.as_ref(),
                egress_allow,
            );
            let result = launch(&options, Some(&config_path)).map_err(|error| {
                crate::ui::screens::driver_launch::launch_error_copy(&run_id_for_task, &error)
            });
            let _ = tx.send(Action::DriverLaunched {
                alias: alias_for_task,
                run_id: run_id_for_task,
                result,
            });
        });
        self.show_status(format!(
            "Launching {} on {}",
            crate::text::render_for_terminal(run_id),
            crate::text::render_for_terminal(alias)
        ));
    }

    /// Also re-reads the Driver tab's one-off status.
    fn finish_oneoff(&mut self, alias: &str, message: &str) {
        self.ctx.status_message =
            lasting_status(crate::text::render_for_terminal(message).to_string());
        if let Some(path) = self.ctx.config.projects.get(alias).map(|p| p.path.clone()) {
            self.ctx.schedule_launcher_refresh(alias, &path);
        }
        self.needs_redraw = true;
    }

    /// Opens the viewer and starts one background tail, which stops when the viewer drops or the
    /// stream is drained.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn open_oneoff_viewer(&mut self, alias: &str, run_id: &str, attempt: Option<u32>) {
        use crate::ui::screens::oneoff_viewer::{OneoffStream, OneoffViewerScreen, RunInfo};
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::Arc;

        static EPOCH: AtomicU64 = AtomicU64::new(0);
        let Some((_, tx)) = self.oneoff_target(alias) else {
            return;
        };
        let Some(view) = self
            .ctx
            .view_cache
            .get(alias)
            .and_then(|cache| cache.oneoff_runs.iter().find(|v| v.record.run_id == run_id))
            .cloned()
        else {
            self.show_status("No such one-off run to view; press T to list the runs".to_owned());
            return;
        };
        if let Some(n) = attempt {
            if !view.land_attempts.contains(&n) {
                self.show_status("That run has no such resolver session".to_owned());
                return;
            }
        }
        let info = match attempt {
            None => RunInfo {
                live: view.live,
                hard_usd: view.record.max_budget_usd,
                started_at: view.record.started_at.clone(),
                ended_at: view.record.ended_at.clone(),
                soft_cap_usd: view.record.soft_cap_usd,
                soft_cap_hit_at: view.record.soft_cap_hit_at.clone(),
            },
            // A resolver has no soft cap; the run's budget is the meter's denominator.
            Some(n) => RunInfo {
                live: resolver_live(&view, n),
                hard_usd: view.record.max_budget_usd,
                started_at: view.record.started_at.clone(),
                ended_at: None,
                soft_cap_usd: None,
                soft_cap_hit_at: None,
            },
        };
        let epoch = EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
        let run_id = view.record.run_id.clone();
        let stream_dir = match attempt {
            None => view.run_dir.clone(),
            Some(n) => view
                .run_dir
                .join(crate::oneoff::LAND_DIR)
                .join(n.to_string()),
        };
        self.ctx
            .view_cache
            .entry(alias.to_owned())
            .or_default()
            .oneoff_stream = Some(
            OneoffStream::new(run_id.clone(), epoch, stream_dir.clone(), info.clone())
                .with_attempt(attempt),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        self.open_screen(Box::new(OneoffViewerScreen::new(
            alias.to_owned(),
            epoch,
            Arc::clone(&cancel),
        )));
        self.needs_redraw = true;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let spec = TailSpec {
                alias: alias.to_owned(),
                run_id,
                epoch,
                stream_dir,
                project_dir: view
                    .run_dir
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default(),
                attempt,
            };
            let _ = spawn_detached("tail", move || {
                oneoff_tail_loop(&spec, info, &cancel, &tx);
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (run_id, stream_dir, info, cancel, tx);
    }

    /// The run, merge commit and conflicted files come from the cache; git runs on a background
    /// thread.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_diff(&mut self, alias: &str, run_id: &str) {
        let Some((project, tx)) = self.oneoff_target(alias) else {
            return;
        };
        let landing = self
            .ctx
            .view_cache
            .get(alias)
            .and_then(|cache| cache.oneoff_runs.iter().find(|v| v.record.run_id == run_id))
            .and_then(|view| view.record.last_merge_landing().cloned());
        let Some((sha, conflicted)) = landing.and_then(|l| l.merge_sha.map(|s| (s, l.conflicted)))
        else {
            let _ = tx.send(Action::OneoffDiffLoaded {
                alias: alias.to_owned(),
                run_id: run_id.to_owned(),
                result: Err("this run has no merge commit to show".to_owned()),
            });
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let alias = alias.to_owned();
            let run_id = run_id.to_owned();
            let _ = spawn_detached("diff", move || {
                let result = crate::oneoff::land::merge_diff(&project, &sha, &conflicted);
                let _ = tx.send(Action::OneoffDiffLoaded {
                    alias,
                    run_id,
                    result,
                });
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (project, sha, conflicted);
    }

    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_diff_export(&mut self, alias: &str, run_id: &str) {
        let Some((project, tx)) = self.oneoff_target(alias) else {
            return;
        };
        let found = self
            .ctx
            .view_cache
            .get(alias)
            .and_then(|cache| cache.oneoff_runs.iter().find(|v| v.record.run_id == run_id))
            .and_then(|view| {
                view.record
                    .last_merge_landing()
                    .and_then(|l| l.merge_sha.clone())
                    .map(|sha| (sha, view.run_dir.clone()))
            });
        let Some((sha, run_dir)) = found else {
            let _ = tx.send(Action::OneoffDiffExported {
                alias: alias.to_owned(),
                run_id: run_id.to_owned(),
                result: Err("this run has no merge commit to export".to_owned()),
            });
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let alias = alias.to_owned();
            let run_id = run_id.to_owned();
            self.say_waiting(WRITING_DIFF);
            tokio::task::spawn_blocking(move || {
                let result = crate::oneoff::land::export_merge_diff(&project, &run_dir, &sha);
                let _ = tx.send(Action::OneoffDiffExported {
                    alias,
                    run_id,
                    result,
                });
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (project, sha, run_dir);
    }

    /// Kept only for the viewer that asked.
    #[allow(clippy::too_many_arguments)]
    fn oneoff_stream_batch(
        &mut self,
        alias: &str,
        run_id: &str,
        epoch: u64,
        lines: Vec<String>,
        meter: crate::oneoff::stream::Meter,
        info: crate::ui::screens::oneoff_viewer::RunInfo,
        done: bool,
    ) {
        if !self.ctx.experimental {
            return;
        }
        if let Some(stream) = self
            .ctx
            .view_cache
            .get_mut(alias)
            .and_then(|cache| cache.oneoff_stream.as_mut())
            .filter(|s| s.epoch == epoch && s.run_id == run_id)
        {
            stream.push(lines);
            stream.meter = meter;
            stream.info = info;
            stream.done = done;
            self.needs_redraw = true;
        }
    }

    /// The viewer's composer: put a request in the run's inbox, off the render thread.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_inject(
        &mut self,
        alias: &str,
        run_dir: PathBuf,
        request: crate::oneoff::inbox::InboxRequest,
    ) {
        let Some((_, tx)) = self.oneoff_target(alias) else {
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use crate::oneoff::inbox::{send_message, set_soft_cap, InboxRequest};
            let alias = alias.to_owned();
            tokio::task::spawn_blocking(move || {
                let run_id = run_dir
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let result = match request {
                    InboxRequest::Message { text } => send_message(&run_dir, &text)
                        .map(|_| format!("Message queued for {run_id}")),
                    InboxRequest::SoftCap { usd } => set_soft_cap(&run_dir, usd)
                        .map(|_| format!("Soft cap request queued for {run_id}")),
                }
                .map_err(|e| e.to_string());
                let _ = tx.send(Action::OneoffInjectDone { alias, result });
            });
        }
    }

    /// Refuses visibly when the surfaces are off, the platform cannot run one-offs, or project or
    /// channel is missing.
    fn oneoff_target(
        &mut self,
        alias: &str,
    ) -> Option<(PathBuf, tokio::sync::mpsc::UnboundedSender<Action>)> {
        if !self.ctx.experimental {
            return None;
        }
        if !crate::ui::screens::driver_steer::can_steer() {
            self.show_status(
                crate::ui::screens::driver_steer::STEERING_UNSUPPORTED_PLATFORM.to_string(),
            );
            return None;
        }
        let path = self.project_path_for(alias)?;
        let Some(tx) = self.ctx.event_tx.clone() else {
            self.ctx.error_message = Some(format!(
                "Could not reach the one-off seam for '{alias}': this session has no event channel."
            ));
            self.needs_redraw = true;
            return None;
        };
        Some((path, tx))
    }

    fn request_oneoff_todos(&mut self, alias: &str) {
        let Some((path, tx)) = self.oneoff_target(alias) else {
            return;
        };
        let alias = alias.to_string();
        let _ = spawn_detached("todos", move || {
            let todos = crate::oneoff::todos::list_pending(&path).map_err(|e| e.to_string());
            let _ = tx.send(Action::OneoffTodosListed { alias, todos });
        });
    }

    /// Registry reads happen here; the TUI never offers `--unsandboxed`.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_run(
        &mut self,
        alias: &str,
        mode: crate::oneoff::Mode,
        task: crate::oneoff::TaskSpec,
        model: String,
    ) {
        let Some((project, tx)) = self.oneoff_target(alias) else {
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let Some(egress_allow) = self.egress_allow_for(alias, "Not starting a one-off") else {
                return;
            };
            let defaults = crate::cli::task_run_defaults();
            // The number is already validated; naming the item keeps this from replacing a more
            // specific message.
            let starting = match &task {
                crate::oneoff::TaskSpec::Backlog { number, .. } => format!(
                    "Starting one-off {} for backlog {} on {}...",
                    mode.command(),
                    crate::text::render_for_terminal(number),
                    crate::text::render_for_terminal(alias)
                ),
                _ => format!(
                    "Starting a one-off on {}",
                    crate::text::render_for_terminal(alias)
                ),
            };
            let options = crate::oneoff::launch::OneoffOptions {
                resume: None,
                project,
                alias: alias.to_string(),
                mode,
                task,
                model,
                max_budget_usd: defaults.max_budget_usd,
                cap_minutes: defaults.cap_minutes,
                unsandboxed: false,
                run_id: None,
                egress_allow,
            };
            let config_path = self.ctx.config_path.clone();
            let run = self.oneoff_seams.run;
            let alias_for_task = alias.to_string();
            tokio::task::spawn_blocking(move || {
                let result = run(&options, Some(&config_path))
                    .map(|started| started.run_id)
                    .map_err(|error| error.to_string());
                let _ = tx.send(Action::OneoffRunStarted {
                    alias: alias_for_task,
                    result,
                });
            });
            self.show_status(starting);
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (project, tx);
    }

    /// Run once at TUI start: dead runs become `crashed` with their work preserved, landed runs
    /// lose their clone, orphan dirs and old records go. Off the render thread; inert with the flag
    /// off; quitting stops it between projects.
    pub fn start_oneoff_recycle(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            if !self.ctx.experimental {
                return;
            }
            let Some(tx) = self.ctx.event_tx.clone() else {
                return;
            };
            let projects: Vec<(String, PathBuf)> = self
                .ctx
                .config
                .projects
                .iter()
                .map(|(alias, p)| (alias.clone(), p.path.clone()))
                .collect();
            if projects.is_empty() {
                return;
            }
            let stop = std::sync::Arc::clone(&self.recycle_stop);
            tokio::task::spawn_blocking(move || {
                scan_oneoffs(&projects, &stop, |action| {
                    let _ = tx.send(action);
                });
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = self;
    }

    /// Stops this App's landings and the cleanup scan, which the runtime would otherwise wait for.
    /// Returns whether a landing runs; each still answers.
    pub fn stop_oneoff_work(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.recycle_stop.store(true, Ordering::SeqCst);
        let landings = self.oneoff_landings.lock();
        let landings = landings.unwrap_or_else(std::sync::PoisonError::into_inner);
        for flag in landings.values() {
            flag.store(true, Ordering::SeqCst);
        }
        !landings.is_empty()
    }

    /// Resume as a new detached run.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_resume(
        &mut self,
        alias: &str,
        run_id: String,
        from: crate::oneoff::resume::ResumeFrom,
    ) {
        let Some((project, tx)) = self.oneoff_target(alias) else {
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let Some(egress_allow) = self.egress_allow_for(alias, "Not resuming") else {
                return;
            };
            let config_path = self.ctx.config_path.clone();
            let alias_for_task = alias.to_string();
            tokio::task::spawn_blocking(move || {
                // A paused landing is retried by `u` through the merge question, never from here.
                let result = crate::oneoff::resume::start(
                    &project,
                    &alias_for_task,
                    Some(&run_id),
                    Some(from),
                    None,
                    false,
                    egress_allow.clone(),
                    true,
                    Some(&config_path),
                    &|| Ok(crate::oneoff::land::LandOptions::new(egress_allow.clone())),
                );
                let message = match result {
                    Ok(crate::oneoff::resume::ResumeStarted::Run { old, new, from, .. }) => {
                        format!("{old} resumed as {new} (from {})", from.word())
                    }
                    Ok(crate::oneoff::resume::ResumeStarted::Landing { message, .. }) => message,
                    Err(why) => format!("resume refused: {}", why.replace('\n', "; ")),
                };
                let _ = tx.send(Action::OneoffCommandDone {
                    alias: alias_for_task,
                    message,
                });
            });
            self.show_status(format!(
                "Resuming a one-off on {}...",
                crate::text::render_for_terminal(alias)
            ));
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (project, tx, run_id, from);
    }

    /// A confirmed landing or kill from the `T` popup, on `spawn_blocking`.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    fn request_oneoff_command(
        &mut self,
        alias: &str,
        run_id: Option<String>,
        command: crate::oneoff::OneoffCommand,
        unrelated: Vec<String>,
    ) {
        let Some((project, tx)) = self.oneoff_target(alias) else {
            return;
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use crate::oneoff::OneoffCommand;
            // A merge may need a conflict-resolver session, which uses the project's egress
            // allowlist.
            let egress_allow = if command == OneoffCommand::Merge {
                match self.egress_allow_for(alias, "Not merging") {
                    Some(hosts) => hosts,
                    None => return,
                }
            } else {
                Vec::new()
            };
            let alias_for_task = alias.to_string();
            let landings = std::sync::Arc::clone(&self.oneoff_landings);
            let landing_key = format!("{alias}/{}", run_id.clone().unwrap_or_default());
            // Quitting sets the flag and waits; if the process is ended meanwhile, bwrap's
            // `--die-with-parent` ends the resolver.
            let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            if command == OneoffCommand::Merge {
                let mut map = landings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if map.contains_key(&landing_key) {
                    drop(map);
                    self.show_status("This one-off is being merged already".to_owned());
                    return;
                }
                map.insert(landing_key.clone(), std::sync::Arc::clone(&flag));
            }
            let answer = OneoffAnswer {
                tx,
                alias: alias.to_string(),
                message: format!(
                    "{} ended without an answer; look at the run before you try again",
                    command.verb()
                ),
                landing: (command == OneoffCommand::Merge)
                    .then(|| (std::sync::Arc::clone(&landings), landing_key.clone())),
            };
            tokio::task::spawn_blocking(move || {
                use crate::oneoff::cancel::{StopBy, StopKind};
                use crate::oneoff::launch::StopTarget;
                let id = run_id.unwrap_or_default();
                let stop_with = |kind: StopKind, target: StopTarget| {
                    // A hard cut or kill sets the flag; a pause waits for the attempt to end.
                    if target == StopTarget::Landing && kind != StopKind::Pause {
                        if let Ok(map) = landings.lock() {
                            if let Some(flag) = map.get(&landing_key) {
                                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                        }
                    }
                    // A landing request returns at once; a run pause waits up to 10 s for the
                    // launcher, a hard cut or kill for the run to end.
                    let wait = if target == StopTarget::Landing {
                        std::time::Duration::ZERO
                    } else if kind == StopKind::Pause {
                        std::time::Duration::from_secs(10)
                    } else {
                        std::time::Duration::from_secs(60)
                    };
                    match crate::oneoff::launch::stop(
                        &project,
                        (!id.is_empty()).then_some(id.as_str()),
                        kind,
                        StopBy::Tui,
                        target,
                        wait,
                    ) {
                        // A refused or unconfirmed pause must show as a failure.
                        Ok(outcome) if outcome.is_refusal() => Err(outcome.message()),
                        Ok(outcome) => Ok(outcome.message()),
                        Err(error) => Err(error.to_string()),
                    }
                };
                let result = match command {
                    OneoffCommand::Merge => {
                        let mut opts = crate::oneoff::land::LandOptions::new(egress_allow);
                        opts.user_stop = std::sync::Arc::clone(&flag);
                        answer.send(landing_answer(crate::oneoff::land::merge(
                            &project, &id, &opts,
                        )));
                        return;
                    }
                    OneoffCommand::Push => match crate::launcher::config_dir::driver_root() {
                        Some(root) => {
                            crate::oneoff::land::push(&project, &alias_for_task, &id, &root)
                        }
                        None => Err("no per-user data directory is available".to_owned()),
                    },
                    OneoffCommand::Discard => {
                        discard_and_tell(&project, &alias_for_task, &id, &unrelated, &answer.tx)
                    }
                    OneoffCommand::Stop => stop_with(StopKind::Hard, StopTarget::Run),
                    OneoffCommand::Kill => stop_with(StopKind::Kill, StopTarget::Run),
                    OneoffCommand::Pause => stop_with(StopKind::Pause, StopTarget::Run),
                    OneoffCommand::StopLanding => stop_with(StopKind::Hard, StopTarget::Landing),
                    OneoffCommand::KillLanding => stop_with(StopKind::Kill, StopTarget::Landing),
                    OneoffCommand::PauseLanding => stop_with(StopKind::Pause, StopTarget::Landing),
                };
                answer.send(match result {
                    Ok(done) => done.replace('\n', "; "),
                    Err(why) => format!("{} refused: {}", command.verb(), why.replace('\n', "; ")),
                });
            });
            self.show_status(format!(
                "One-off {} on {}...",
                command.verb(),
                crate::text::render_for_terminal(alias)
            ));
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (project, tx);
    }

    /// Same `create_run_dir` as `driver new`; `Exists` is its own failure so the input stays open.
    fn request_new_run(&mut self, alias: &str, slug: &str) {
        if !self.ctx.experimental {
            return;
        }
        if !crate::ui::screens::driver_steer::can_steer() {
            self.refuse_steering(
                crate::ui::screens::driver_steer::STEERING_UNSUPPORTED_PLATFORM.to_string(),
            );
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let Some(project) = self.ctx.config.projects.get(alias).map(|p| p.path.clone()) else {
                self.refuse_new_run("this project is no longer registered. Nothing was created.");
                return;
            };
            let Some(tx) = self.ctx.event_tx.clone() else {
                self.refuse_new_run("this session has no event channel. Nothing was created.");
                return;
            };
            self.say_waiting(CREATING_RUN);
            let (alias, slug) = (alias.to_string(), slug.to_string());
            tokio::task::spawn_blocking(move || {
                use crate::action::NewRunFailure;
                use crate::driver_templates::{create_run_dir, mint_run_id, NewRunError};
                let now = chrono::Utc::now();
                let result = match create_run_dir(&project, &slug, now) {
                    Ok(run) => Ok(run.run_id),
                    Err(NewRunError::Exists(_)) => Err(NewRunFailure::Exists(
                        mint_run_id(&slug, now).unwrap_or_else(|_| slug.clone()),
                    )),
                    Err(other) => Err(NewRunFailure::Other(other.to_string())),
                };
                let _ = tx.send(Action::DriverNewRunCreated {
                    alias,
                    slug,
                    result,
                });
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (alias, slug);
    }

    /// Close the slug input, which would otherwise wait forever, and say why.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn refuse_new_run(&mut self, why: &str) {
        if self.top_screen_name() == "driver_slug_input" {
            self.close_screen();
        }
        self.ctx.error_message = Some(crate::ui::screens::driver_launch::create_failed_copy(why));
        self.needs_redraw = true;
    }

    /// While the input still waits: a created run is selected and opened in the editor as the
    /// new-run flow; an existing id keeps the input open. Otherwise the answer is only said.
    fn finish_new_run(
        &mut self,
        alias: &str,
        slug: &str,
        result: Result<String, crate::action::NewRunFailure>,
    ) {
        use crate::action::NewRunFailure;
        use crate::ui::screens::driver_launch::{
            create_failed_copy, created_copy, late_created_copy, late_exists_copy, NewRunStatus,
        };
        self.ctx.stop_saying(CREATING_RUN);
        self.needs_redraw = true;
        let top = self.screen_stack.last();
        let waited = top.is_some_and(|top| top.waits_for_new_run(alias, slug));
        match result {
            Err(NewRunFailure::Exists(run_id)) if waited => {
                self.ctx
                    .view_cache
                    .entry(alias.to_string())
                    .or_default()
                    .new_run_status = Some(NewRunStatus::Exists(run_id));
            }
            Err(NewRunFailure::Exists(run_id)) => {
                self.ctx.status_message = lasting_status(late_exists_copy(&run_id));
            }
            Err(NewRunFailure::Other(error)) => {
                if waited {
                    self.close_screen();
                }
                self.ctx.error_message = Some(create_failed_copy(&error));
            }
            Ok(run_id) => {
                if let Some(path) = self.ctx.config.projects.get(alias).map(|p| p.path.clone()) {
                    self.ctx.schedule_launcher_refresh(alias, &path);
                }
                if !waited {
                    self.ctx.status_message = lasting_status(late_created_copy(&run_id));
                    return;
                }
                self.close_screen();
                self.new_run_flow
                    .insert((alias.to_string(), run_id.clone()));
                let cache = self.ctx.view_cache.entry(alias.to_string()).or_default();
                cache.new_run_status = None;
                cache.launcher_selected_id = Some(run_id.clone());
                self.show_status(created_copy(&run_id));
                self.request_edit(alias, &run_id);
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn request_new_run_check(&mut self, alias: &str, run_id: &str) {
        let Some((_project, run_dir, tx)) = self.launch_target(alias, run_id) else {
            return;
        };
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        let _ = spawn_detached("check", move || {
            use crate::driver_templates::lint::lint_direction;
            let problems = match crate::driver::steer::read_direction(&run_dir) {
                Ok(text) => {
                    // The editor shows the body alone, so findings are numbered from its first
                    // line, as `apply_edit` does.
                    let report =
                        lint_direction(crate::driver::direction::split_frontmatter(&text).1);
                    report.problems.iter().map(ToString::to_string).collect()
                }
                Err(error) => vec![format!("DIRECTION.md could not be read: {error}")],
            };
            let _ = tx.send(Action::DriverNewRunChecked {
                alias,
                run_id,
                problems,
            });
        });
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn request_new_run_check(&mut self, _alias: &str, _run_id: &str) {
        self.refuse_steering(
            crate::ui::screens::driver_steer::STEERING_UNSUPPORTED_PLATFORM.to_string(),
        );
    }

    /// Problems open the `Check DIRECTION.md` popup, a clean body the launch form. With the run off
    /// screen neither opens and the status line names the key to go on.
    fn finish_new_run_check(&mut self, alias: &str, run_id: &str, problems: Vec<String>) {
        use crate::ui::screens::driver_launch::{
            late_check_copy, LaunchForm, LaunchFormScreen, LaunchKind, LintPopupScreen,
        };
        if !self.run_is_on_screen(alias, run_id) {
            self.new_run_flow
                .remove(&(alias.to_string(), run_id.to_string()));
            self.ctx.status_message = lasting_status(late_check_copy(run_id, problems.len()));
            self.needs_redraw = true;
            return;
        }
        if !problems.is_empty() {
            self.open_screen(Box::new(LintPopupScreen::new(
                alias.to_string(),
                run_id.to_string(),
                problems,
            )));
            self.needs_redraw = true;
            return;
        }
        // The flow's editing is over: a later `e` on this run is an ordinary edit.
        self.new_run_flow
            .remove(&(alias.to_string(), run_id.to_string()));
        self.ctx
            .view_cache
            .entry(alias.to_string())
            .or_default()
            .launch_preflight = None;
        self.open_screen(Box::new(LaunchFormScreen::new(
            alias.to_string(),
            run_id.to_string(),
            LaunchKind::Launch,
            LaunchForm::fresh(),
        )));
        self.update(Action::DriverLaunchPreflightRequested {
            alias: alias.to_string(),
            run_id: run_id.to_string(),
        });
        self.needs_redraw = true;
    }

    fn finish_launch(&mut self, alias: &str, run_id: &str, result: Result<u32, String>) {
        match result {
            Ok(_pid) => {
                self.new_run_flow
                    .remove(&(alias.to_string(), run_id.to_string()));
                self.show_status(format!(
                    "{}: launched {}. It runs detached and keeps running if you close this TUI.",
                    crate::text::render_for_terminal(alias),
                    crate::text::render_for_terminal(run_id)
                ));
            }
            Err(copy) => self.ctx.error_message = Some(copy),
        }
        if let Some(path) = self.ctx.config.projects.get(alias).map(|p| p.path.clone()) {
            self.ctx.schedule_launcher_refresh(alias, &path);
        }
        self.needs_redraw = true;
    }

    /// The id comes from a listing or watcher path, so it is validated before naming a directory.
    fn launcher_run_dir(project: &std::path::Path, run_id: &str) -> Option<PathBuf> {
        crate::state_reader::driver_frontmatter::is_plain_run_id(run_id).then(|| {
            project
                .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
                .join(run_id)
        })
    }

    /// A write that cannot be reported or made says so and writes nothing.
    fn refuse_steering(&mut self, message: String) {
        self.ctx.error_message = Some(message);
        self.needs_redraw = true;
    }

    /// Neither Linux nor macOS: say so and start nothing.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn refuse_unsupported_launch(&mut self) {
        self.ctx.error_message = Some(format!(
            "{} Nothing was started.",
            crate::launcher::LauncherError::UnsupportedPlatform
        ));
        self.needs_redraw = true;
    }

    /// Experimental gate (silent), supported platform, registered project, plain-directory run id
    /// and reply channel; other failures are refused visibly.
    fn steering_target(
        &mut self,
        alias: &str,
        run_id: &str,
    ) -> Option<(PathBuf, UnboundedSender<Action>)> {
        if !self.ctx.experimental {
            return None;
        }
        if !crate::ui::screens::driver_steer::can_steer() {
            self.refuse_steering(
                crate::ui::screens::driver_steer::STEERING_UNSUPPORTED_PLATFORM.to_string(),
            );
            return None;
        }
        let path = self.project_path_for(alias)?;
        let Some(run_dir) = Self::launcher_run_dir(&path, run_id) else {
            self.refuse_steering(format!(
                "Could not write DIRECTION.md: '{}' is not a run directory name. Nothing was written.",
                crate::text::render_for_terminal(run_id)
            ));
            return None;
        };
        let Some(tx) = self.ctx.event_tx.clone() else {
            self.refuse_steering(format!(
                "Could not write DIRECTION.md for '{}': this session has no event channel. Nothing was written.",
                crate::text::render_for_terminal(alias)
            ));
            return None;
        };
        Some((run_dir, tx))
    }

    /// One of the Driver tab's two DIRECTION.md writes: `steer::steer_run` under `DIRECTION.lock`,
    /// keeping the `---` tool block byte-identical.
    fn request_steer(&mut self, alias: &str, run_id: &str, op: crate::driver::steer::SteerOp) {
        let Some((run_dir, tx)) = self.steering_target(alias, run_id) else {
            return;
        };
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        tokio::task::spawn_blocking(move || {
            let outcome = crate::driver::steer::steer_run(&run_dir, &op);
            let _ = tx.send(Action::DriverSteered {
                alias,
                run_id,
                op,
                outcome,
            });
        });
    }

    /// Makes the body-only edit temp; a stale one is never overwritten. `DIRECTION.lock` is not
    /// held: it guards single writes, not a session. Returns whether an answer will come.
    fn request_edit(&mut self, alias: &str, run_id: &str) -> bool {
        let Some((run_dir, tx)) = self.steering_target(alias, run_id) else {
            return false;
        };
        let temp = run_dir.join(crate::driver::steer::EDIT_TEMP_NAME);
        if self.prepared_edits.remove(&temp) && self.edit_sessions.contains_key(&temp) {
            self.pending_editor = Some((temp, None));
            self.needs_redraw = true;
            return false;
        }
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        tokio::task::spawn_blocking(move || {
            use crate::driver::steer::{prepare_edit, PrepareError};
            let action = match prepare_edit(&run_dir) {
                Ok(prepared) => Action::DriverEditReady {
                    alias,
                    run_id,
                    temp: prepared.temp,
                    base: prepared.base,
                },
                Err(PrepareError::StaleTemp(temp)) => Action::DriverEditStale {
                    alias,
                    run_id,
                    temp,
                },
                Err(PrepareError::Read(error) | PrepareError::Create(error)) => {
                    Action::DriverEditFailed {
                        alias,
                        run_id,
                        error,
                    }
                }
            };
            let _ = tx.send(action);
        });
        true
    }

    /// Reads the live body now as the new base; the user's text is untouched and saving it replaces
    /// what changed.
    fn request_reopen(&mut self, alias: &str, run_id: &str) {
        let Some((run_dir, tx)) = self.steering_target(alias, run_id) else {
            return;
        };
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        let started = spawn_detached("reopen", move || {
            let temp = run_dir.join(crate::driver::steer::EDIT_TEMP_NAME);
            let kept = std::fs::symlink_metadata(&temp).is_ok_and(|m| m.file_type().is_file());
            let action = if !kept {
                Action::DriverEditFailed {
                    alias,
                    run_id,
                    error: "the kept text is no longer there".to_string(),
                }
            } else {
                match crate::driver::steer::live_body(&run_dir) {
                    Ok(base) => Action::DriverEditReady {
                        alias,
                        run_id,
                        temp,
                        base,
                    },
                    Err(error) => Action::DriverEditFailed {
                        alias,
                        run_id,
                        error,
                    },
                }
            };
            let _ = tx.send(action);
        });
        if started {
            self.say_waiting(OPENING_EDIT);
        }
    }

    /// The path comes from the run directory, never the action, so only `<run>/.DIRECTION.md.edit`
    /// can go.
    fn request_discard(&mut self, alias: &str, run_id: &str) {
        let Some((run_dir, tx)) = self.steering_target(alias, run_id) else {
            return;
        };
        self.edit_sessions
            .retain(|_, session| !(session.alias == alias && session.run_id == run_id));
        self.prepared_edits
            .remove(&run_dir.join(crate::driver::steer::EDIT_TEMP_NAME));
        self.new_run_flow
            .remove(&(alias.to_string(), run_id.to_string()));
        let (alias, run_id) = (alias.to_string(), run_id.to_string());
        tokio::task::spawn_blocking(move || {
            let error = crate::driver::steer::discard_edit(&run_dir).err();
            let _ = tx.send(Action::DriverEditDiscarded {
                alias,
                run_id,
                error,
            });
        });
    }

    /// Only an applied or unchanged edit ends the session; others keep the temp. With the run off
    /// screen no screen opens and the next `e` finds the text.
    fn finish_edit(
        &mut self,
        alias: &str,
        run_id: &str,
        temp: PathBuf,
        outcome: crate::driver::steer::EditOutcome,
    ) {
        use crate::driver::steer::EditOutcome;
        use crate::ui::screens::driver_steer::{
            edit_done_message, edit_kept_copy, ChooserReason, EditChooserScreen,
            EditLintConfirmScreen,
        };
        self.ctx.stop_saying(APPLYING_EDIT);
        // Read before the session is dropped.
        let then_launch = self
            .edit_sessions
            .get(&temp)
            .is_some_and(|session| session.then_launch);
        let asks = matches!(
            outcome,
            EditOutcome::Conflict | EditOutcome::Insane | EditOutcome::LintProblems(_)
        );
        if asks && !self.run_is_on_screen(alias, run_id) {
            self.edit_sessions.remove(&temp);
            self.ctx.status_message = lasting_status(edit_kept_copy(run_id));
            self.needs_redraw = true;
            return;
        }
        match &outcome {
            EditOutcome::Conflict | EditOutcome::Insane => {
                self.edit_sessions.remove(&temp);
                let reason = if matches!(outcome, EditOutcome::Conflict) {
                    ChooserReason::Conflict
                } else {
                    ChooserReason::Insane
                };
                self.open_screen(Box::new(EditChooserScreen::new(
                    alias.to_string(),
                    run_id.to_string(),
                    temp,
                    reason,
                )));
            }
            EditOutcome::LintProblems(findings) => {
                self.open_screen(Box::new(EditLintConfirmScreen::new(
                    alias.to_string(),
                    run_id.to_string(),
                    temp,
                    findings.clone(),
                )));
            }
            other => {
                self.edit_sessions.remove(&temp);
                if let Some((text, is_error)) =
                    edit_done_message(other, &temp, self.run_is_live(alias, run_id))
                {
                    if is_error {
                        self.ctx.error_message = Some(text);
                    } else {
                        self.show_status(text);
                    }
                }
                if !matches!(other, EditOutcome::Failed(_)) {
                    if let Some(path) = self.ctx.config.projects.get(alias).map(|p| p.path.clone())
                    {
                        self.ctx.schedule_selected_run_refresh(alias, &path, run_id);
                    }
                    if then_launch {
                        self.request_new_run_check(alias, run_id);
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    /// As of the last listing; unlisted or unreadable counts as not running.
    fn run_is_live(&self, alias: &str, run_id: &str) -> bool {
        let cache = self.ctx.view_cache.get(alias);
        cache
            .and_then(|cache| cache.launcher_runs.iter().find(|(id, _)| id == run_id))
            .and_then(|(_, entry)| entry.as_ref().ok())
            .is_some_and(|view| crate::ui::screens::driver_run::is_live(&view.derived))
    }

    /// Only then may an answer open a screen or the editor. The selection counts, not the listing,
    /// as a new run is not listed yet.
    fn run_is_on_screen(&self, alias: &str, run_id: &str) -> bool {
        let sub_view = self.ctx.detail_sub_view_per_project.get(alias);
        let cache = self.ctx.view_cache.get(alias);
        driver_tab_is_on_top(self.top_screen_name(), sub_view)
            && self.project_on_screen().as_deref() == Some(alias)
            && !self.captures_text()
            && cache.and_then(|cache| cache.launcher_selected_id.as_deref()) == Some(run_id)
    }

    /// Until the answer removes it.
    fn say_waiting(&mut self, line: &str) {
        self.ctx.status_message = lasting_status(line.to_string());
        self.needs_redraw = true;
    }

    /// Says the file was written, never that the driver applied it; the re-read shows `{word}
    /// (pending)`.
    fn finish_steer(
        &mut self,
        alias: &str,
        run_id: &str,
        op: &crate::driver::steer::SteerOp,
        outcome: &crate::driver::steer::SteerOutcome,
    ) {
        use crate::driver::steer::SteerOp;
        let live = self.run_is_live(alias, run_id);
        // Valid only while the cached tail is for this run.
        let park_rule = match op {
            SteerOp::Answer { item, .. } => self
                .ctx
                .view_cache
                .get(alias)
                .filter(|cache| cache.launcher_log.run_id == run_id)
                .and_then(|cache| cache.launcher_log.park_rules.get(item))
                .cloned(),
            _ => None,
        };
        let (text, is_error) = crate::ui::screens::driver_steer::steered_message(
            op,
            outcome,
            live,
            park_rule.as_deref(),
        );
        match op {
            SteerOp::Answer { item, text: answer } if is_error => {
                self.give_answer_back(alias, run_id, item, answer, park_rule, text);
            }
            _ if is_error => self.ctx.error_message = Some(text),
            _ => {
                if let (SteerOp::Answer { item, .. }, Some(cache)) =
                    (op, self.ctx.view_cache.get_mut(alias))
                {
                    let written = (run_id.to_string(), item.clone());
                    cache.answer_drafts.remove(&written);
                }
                self.show_status(text);
            }
        }
        if let Some(path) = self.ctx.config.projects.get(alias).map(|p| p.path.clone()) {
            self.ctx.schedule_selected_run_refresh(alias, &path, run_id);
        }
        self.needs_redraw = true;
    }

    /// Reopens the input if the run is still on screen with nothing over it; else the text waits
    /// for the next `a`.
    fn give_answer_back(
        &mut self,
        alias: &str,
        run_id: &str,
        item: &str,
        answer: &str,
        park_rule: Option<String>,
        error: String,
    ) {
        use crate::ui::screens::driver_run::{steer_target, SteerTarget};
        let still_there = self.run_is_on_screen(alias, run_id)
            && matches!(
                steer_target(self.ctx.view_cache.get(alias)),
                SteerTarget::Run { run_id: shown, .. } if shown == run_id
            );
        if still_there {
            let input = crate::ui::screens::driver_steer::AnswerScreen::new(
                alias.to_string(),
                run_id.to_string(),
                item.to_string(),
                park_rule,
            );
            self.open_screen(Box::new(input.with_text(answer.to_string(), Some(error))));
            return;
        }
        // Without a cache the project is gone, and nothing can be kept for it.
        let kept = self.ctx.view_cache.get_mut(alias).map(|cache| {
            let place = (run_id.to_string(), item.to_string());
            cache.answer_drafts.insert(place, answer.to_string());
            format!(
                "Your answer to {} ({}) is kept for [a]. ",
                crate::text::render_for_terminal(item),
                crate::text::render_for_terminal(run_id),
            )
        });
        self.ctx.error_message = Some(kept.unwrap_or_default() + &error);
    }

    /// Exactly one status message, after the first load. The gsd-core path goes only to the log,
    /// never the TUI.
    pub fn announce_gsd_install_with(
        &mut self,
        global: &state_reader::gsd_install::GsdInstallStatus,
    ) {
        use state_reader::gsd_install::{startup_summary, GsdInstallStatus};
        let text = startup_summary(
            global,
            self.ctx.project_states.values().map(|s| &s.gsd_install),
        );
        match global {
            GsdInstallStatus::Found(install) => tracing::info!(
                gsd_core_dir = %install.gsd_core_dir.display(),
                summary = %text,
                "installed gsd-core detected",
            ),
            GsdInstallStatus::NotFound => {
                tracing::info!(summary = %text, "no global gsd-core install found")
            }
        }
        self.show_status(text);
    }

    /// At most one at a time (`in_flight`, with `catch_unwind` so it always answers), so a wedged
    /// tmux or herdr cannot stack threads.
    pub fn dispatch_session_locations(&mut self) {
        if self.ctx.session_locations.in_flight {
            return;
        }
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };
        let sessions = self.ctx.active_sessions.clone();
        self.ctx.session_locations.in_flight = spawn_detached("locate", move || {
            let locations = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::multiplexer::locate_sessions(&sessions)
            }))
            .unwrap_or_default();
            let _ = tx.send(Action::SessionLocationsResolved { locations });
        });
    }

    /// One at a time; the answer clears the flag.
    pub(crate) fn poll_sessions(&mut self) {
        if self.session_poll_in_flight {
            return;
        }
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };
        self.session_poll_in_flight = spawn_detached("sessions", move || {
            // Always answers, so the flag cannot stick.
            let sessions = std::panic::catch_unwind(crate::session_detector::detect_sessions)
                .unwrap_or_default();
            let _ = tx.send(Action::SessionsDetected { sessions });
        });
    }

    /// One scan at a time, so a hung disk holds one thread. Nothing is read with the flag off.
    fn scan_launcher_markers(&mut self) {
        if !self.ctx.experimental || self.marker_scan_in_flight {
            return;
        }
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };
        let projects = self.ctx.config.projects.clone();
        self.marker_scan_in_flight = spawn_detached("markers", move || {
            // Always answers, so the flag cannot stick.
            let launcher_markers = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                launcher_markers_for(&projects, std::time::SystemTime::now())
            }))
            .unwrap_or_default();
            let _ = tx.send(Action::LauncherMarkersRescanned { launcher_markers });
        });
    }

    /// Each project answers on its own; the open project goes first, then unanswered ones. On a
    /// detached thread: the runtime's wait for a blocking task could keep `q` from ending the
    /// process.
    pub(crate) fn start_agents_scan(&mut self) {
        if self.ctx.agents_scans.is_running() {
            return;
        }
        let Some(tx) = self.ctx.event_tx.clone() else {
            return;
        };
        let open = self.open_project();
        let mut projects = self.ctx.projects_with_first(open);
        projects.sort_by_key(|(alias, _)| {
            Some(alias.as_str()) != open && self.ctx.agents_scans.has_answered(alias)
        });
        let covered = projects.clone();
        let cursor = Arc::new(ScanCursor::default());
        let shared = Arc::clone(&cursor);
        let started = spawn_detached("agents", move || {
            let scan = std::panic::AssertUnwindSafe(|| {
                // Off Linux it answers "unknown" and the scan goes by file times.
                let probe = crate::session_detector::process_probe();
                let now = std::time::SystemTime::now();
                let answer = |alias: &str, root: &Path, agents| {
                    let _ = tx.send(Action::AgentsScanned {
                        alias: alias.to_owned(),
                        root: root.to_owned(),
                        agents: Box::new(agents),
                    });
                };
                crate::agents::scan_projects_guarded(
                    &projects,
                    probe.as_ref(),
                    now,
                    &cursor,
                    answer,
                );
            });
            // The end is always sent, so a scan cannot stay running.
            let _ = std::panic::catch_unwind(scan);
            let _ = tx.send(Action::AgentsScanEnded);
        });
        if started {
            self.ctx.agents_scans.begin(covered, shared);
        }
    }

    /// The wave model is derived here, never at render; without a state the answer is kept and
    /// shown when it arrives.
    pub(crate) fn show_agents(&mut self, alias: &str, agents: crate::agents::ProjectAgents) {
        // No entry when there is nothing to show. Unmerged work, worktree-held plans, worktree-only
        // phases and a workstream's non-empty lists all count as something.
        let nothing = agents.rows.is_empty()
            && agents.worktreeless.is_empty()
            && agents.unmerged.is_empty()
            && agents.worktree_plans.is_empty()
            && agents.worktree_phases.is_empty()
            && agents.workstreams.is_empty();
        let view = (!nothing).then(|| {
            let none = ProjectState::default();
            let state = self.ctx.project_states.get(alias).unwrap_or(&none);
            crate::agents::waves::derive(&agents, state)
        });
        if !self.ctx.project_states.contains_key(alias) {
            self.ctx.agents_scans.keep_early(alias, agents);
        }
        if self.ctx.agent_views.get(alias) == view.as_ref() {
            return;
        }
        // The count only: agent-authored text never reaches a log.
        let rows = view.as_ref().map_or(0, |view| view.agents.len());
        tracing::debug!(rows, "agents scan applied");
        // Phase selections are held by phase before the views change.
        crate::ui::screens::detail::hold_phase_selections(&mut self.ctx);
        match view {
            Some(view) => self.ctx.agent_views.insert(alias.to_owned(), view),
            None => self.ctx.agent_views.remove(alias),
        };
        self.needs_redraw = true;
    }

    /// Re-read only when the stamp moves; a missing or unparsable file is not adopted. Queued with
    /// the writes so its answer cannot overtake a later one.
    fn reload_config_if_changed(&mut self) {
        const RELOAD: Job = Job::read_in_order("reload registry");
        if self.ctx.background.is_running(RELOAD) {
            return;
        }
        let path = self.ctx.config_path.clone();
        let last_stamp = self.config_stamp.clone();
        let action = self.ctx.run_in_background(RELOAD, move || {
            let fresh = changed_config(&path, &last_stamp)
                .map(|config| (serde_json::to_value(&config), config));
            Box::new(move |ctx| {
                let Some((fresh_json, fresh)) = fresh else {
                    return ScreenAction::None;
                };
                let same = matches!(
                    (fresh_json, serde_json::to_value(&ctx.config)),
                    (Ok(a), Ok(b)) if a == b
                );
                if !same {
                    ctx.adopt_config(fresh);
                }
                ScreenAction::None
            })
        });
        self.process_screen_action(action);
    }

    /// Additions are applied to `config.json` as on disk now ([`config::update_config`]), so
    /// another process's edits survive. If it cannot be read or written, the project is registered
    /// in memory for this session.
    pub fn auto_register_new_sessions(&mut self) {
        self.auto_register_new_sessions_using(registry::auto_register_from_sessions);
    }

    /// Injectable so tests can register roots the production guards refuse.
    fn auto_register_new_sessions_using(&mut self, register: RegisterFromSessions) {
        const REGISTER: Job = Job::write("register sessions");
        // The next session poll comes in five seconds.
        if self.active_sessions.is_empty() || self.ctx.background.is_running(REGISTER) {
            return;
        }
        let sessions = self.active_sessions.clone();
        let path = self.ctx.config_path.clone();
        // Probe a copy first, so an idle poll does no config I/O.
        let mut probe = self.ctx.config.clone();
        let action = self.ctx.run_in_background(REGISTER, move || {
            let probed = register(&mut probe, &sessions);
            if probed.is_empty() {
                return Box::new(|_| ScreenAction::None);
            }
            let updated = config::update_config(&path, |config| {
                Ok::<_, std::convert::Infallible>(register(config, &sessions))
            });
            let (fresh, added) = match updated {
                Ok((fresh, Ok(added))) => (fresh, added),
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "auto-register: config update failed; registering in memory only",
                    );
                    // The in-memory registration still helps this session.
                    (probe, probed)
                }
            };
            Box::new(move |ctx| {
                ctx.adopt_config(fresh);
                for (alias, path) in &added {
                    tracing::info!(
                        alias = %alias,
                        path = %path.display(),
                        "Auto-registered GSD project from active agent session",
                    );
                    ctx.status_message = Some((
                        format!("Auto-registered: {alias}"),
                        std::time::Instant::now(),
                    ));
                }
                ScreenAction::None
            })
        });
        self.process_screen_action(action);
    }

    fn note_where_the_user_is(&mut self) {
        if !self.ctx.background.is_awaiting() {
            return;
        }
        let top = self.screen_stack.last();
        let spot = top.and_then(|top| top.spot(&self.ctx));
        let spot = spot.map_or(Spot::Inputs(self.inputs), Spot::Named);
        let text_field = self.captures_text();
        self.ctx.background.user_is_at(spot, text_field);
    }

    pub fn update(&mut self, action: Action) {
        // Before anything moves: whatever the message before asked for was asked here.
        self.note_where_the_user_is();
        match action {
            Action::Tick => {
                if let Some((text, instant)) = &self.ctx.status_message {
                    if instant.elapsed() > status_lifetime(text) {
                        self.ctx.status_message = None;
                        self.needs_redraw = true;
                    }
                }
                if self.ctx.status_message.is_none() {
                    if let Some(waiting) = self.ctx.background.waiting() {
                        self.show_status(waiting);
                    }
                }

                // The age differs every tick, so gate on a live run on the Driver tab, or an idle
                // dashboard repaints forever.
                if self.launcher_heartbeat_redraw_due() {
                    self.needs_redraw = true;
                }

                // The settle spinner and timer move by themselves; redraw only while the badge's
                // host is on top.
                if self.ctx.settle_pending.expire(std::time::Instant::now()) {
                    self.needs_redraw = true;
                }
                if self.settle_pending_redraw_due() {
                    self.needs_redraw = true;
                }

                // The same for what the top screen's last frame drew: the worktree scan
                // line. A screen without it is not repainted.
                if self.screen_stack.last().is_some_and(|top| top.animates()) {
                    self.needs_redraw = true;
                }

                // The trailing edge of the 500 ms re-parse dedup.
                self.flush_pending_reparses(std::time::Instant::now());

                // A startup line that waited for another message to expire.
                self.announce_install_when_due();

                // Every 20 ticks (~5 s).
                self.session_poll_counter += 1;
                if self.session_poll_counter >= 20 {
                    self.session_poll_counter = 0;
                    self.poll_sessions();

                    // Rides this counter, never a timer of its own: two timers would double the
                    // syscalls and blur how stale the dashboard is. On a thread, as it does
                    // synchronous fs work.
                    self.scan_launcher_markers();

                    // A lock released by a kill makes no file event.
                    self.rescan_driver_tab_if_open();

                    // Rides this counter too: no watcher on `~/.claude` or agent worktrees, which
                    // would add inotify trees for no freshness.
                    self.start_agents_scan();

                    // Adopt a `config.json` another process changed.
                    self.reload_config_if_changed();

                    // Memory only, so no thread needed.
                    self.prune_driver_maps();

                    // At most one re-parse per aged project per UTC hour.
                    self.sweep_owner_ages(chrono::Utc::now());
                }
            }
            Action::RawKey(key_event) => {
                self.handle_key(key_event.code, key_event.modifiers);
            }
            Action::Paste(text) => self.paste(&text),
            Action::BackgroundDone(done) => {
                let action = done.apply(&mut self.ctx);
                self.process_screen_action(action);
                self.needs_redraw = true;
            }
            Action::Mouse(mouse_event) => {
                self.handle_mouse(mouse_event, std::time::Instant::now());
            }
            Action::Resize => {
                self.needs_redraw = true;
            }
            Action::FileChanged {
                project_path,
                changed_path,
            } => {
                // One folder can be registered under several aliases.
                let projects = self.ctx.config.projects.iter();
                let aliases: Vec<String> = projects
                    .filter(|(_, project)| project.path == project_path)
                    .map(|(alias, _)| alias.clone())
                    .collect();
                for alias in aliases {
                    self.on_file_change(&alias, &project_path, &changed_path);
                }
            }
            Action::WatchFailed {
                project_path,
                error,
            } => {
                let mut projects = self.ctx.config.projects.iter();
                if let Some((alias, _)) = projects.find(|(_, p)| p.path == project_path) {
                    let text = format!(
                        "Cannot watch {}, checking it every {} seconds: {}",
                        crate::text::render_for_terminal(alias),
                        crate::watcher::UNWATCHED_CHECK.as_secs(),
                        crate::text::render_for_terminal(&error)
                    );
                    self.show_status(text);
                }
            }
            Action::ProjectStateLoaded {
                alias,
                state,
                digest,
            } => {
                // A result read from a path the alias no longer has.
                if !self.ctx.is_registered_at(&alias, &state.project_root) {
                    return;
                }
                // Only a real change notifies; unrelated `.planning/` writes do not.
                let first = !self.ctx.project_states.contains_key(&alias);
                let changed = match self.ctx.project_states.get(&alias) {
                    Some(old_state) => {
                        self.ctx
                            .change_tracker
                            .detect_changes(&alias, old_state, &state);
                        *old_state != *state
                    }
                    None => true,
                };
                self.ctx.project_states.insert(alias.clone(), *state);
                self.settle_first_load(&alias);
                self.ctx.loads.unranked.remove(&alias);
                // A digest-only change redraws but never posts `Updated:`. No digest for a missing
                // project or a reader panic, so it never reads as clean; a missing one on a
                // storable alias marks it unreadable.
                let mut digest_changed = match digest {
                    Some(digest) if self.ctx.owner_digest_storable(&alias) => {
                        let differs = self.ctx.owner_digests.get(&alias) != Some(&*digest);
                        self.ctx.owner_digests.insert(alias.clone(), *digest);
                        differs | self.ctx.owner_digest_failed.remove(&alias)
                    }
                    None if self.ctx.owner_digest_storable(&alias) => {
                        let removed = self.ctx.owner_digests.remove(&alias).is_some();
                        self.ctx.owner_digest_failed.insert(alias.clone()) | removed
                    }
                    _ => self.ctx.owner_digests.remove(&alias).is_some(),
                };
                if !self.ctx.owner_digest_storable(&alias) {
                    digest_changed |= self.ctx.owner_digest_failed.remove(&alias);
                }
                // The reparse is what a pending settle waits on.
                crate::ui::screens::settle_pending::on_refresh(
                    &mut self.ctx,
                    &alias,
                    std::time::Instant::now(),
                );
                if changed || digest_changed {
                    self.ctx.recompute_filtered_aliases();
                    crate::ui::screens::inbox::reanchor(&mut self.ctx);
                    self.needs_redraw = true;
                }
                let status = self.ctx.status_message.as_ref();
                let free = status.is_none_or(|(text, _)| text.starts_with(UPDATED));
                if changed && !first && free {
                    self.show_status(format!("{UPDATED}{alias}"));
                }
            }
            // Startup answers: `src/startup.rs`.
            Action::InitialStateLoaded { alias, state } => self.on_initial_state(&alias, *state),
            Action::ProjectSummaryLoaded { alias, summary } => self.on_summary(&alias, *summary),
            Action::ProjectLoadFailed { alias, root } => self.on_load_failed(&alias, &root),
            Action::WorktreesPruned { entries } => self.on_worktrees_pruned(entries),
            Action::InstallDetected { global } => self.on_install_detected(global),
            Action::GitLogLoaded {
                alias,
                root,
                log,
                planning_only,
            } => {
                if !self.ctx.is_registered_at(&alias, &root) {
                    return;
                }
                let cache = self.ctx.view_cache.entry(alias).or_default();
                // The filter was switched since: the log for it is still being read.
                if planning_only != cache.git_planning_only {
                    return;
                }
                cache.loading_git = false;
                match log {
                    Ok(entries) => cache.show_git_log(entries),
                    Err(reason) => cache.git_error = Some(reason),
                }
                self.needs_redraw = true;
            }
            Action::PlanningGitignoreProbed { alias, ignored } => {
                // An unknown alias must not create a cache entry.
                if let Some(cache) = self.ctx.view_cache.get_mut(&alias) {
                    cache.defaults_planning_gitignored = Some(ignored);
                    self.needs_redraw = true;
                }
            }
            Action::GitCommitDetailLoaded {
                alias,
                root,
                hash,
                detail,
            } => {
                if !self.ctx.is_registered_at(&alias, &root) {
                    return;
                }
                let cache = self.ctx.view_cache.entry(alias).or_default();
                // The hash guard lives on the cache, so the pane's state has one writer.
                cache.apply_loaded_commit_detail(&hash, detail);
                self.needs_redraw = true;
            }
            Action::SessionsDetected { sessions } => {
                self.session_poll_in_flight = false;
                self.active_sessions = sessions.clone();
                self.ctx.active_sessions = sessions;
                self.auto_register_new_sessions();
                self.dispatch_session_locations();
                self.needs_redraw = true;
            }
            Action::SessionLocationsResolved { locations } => {
                // First and unconditionally: the in-flight resolution has ended.
                self.ctx.session_locations.in_flight = false;
                if self.ctx.session_locations.entries != locations {
                    self.ctx.session_locations.entries = locations;
                    self.needs_redraw = true;
                }
            }
            Action::CreateProjectResult {
                alias,
                path,
                selected,
                success,
                error,
            } => {
                let name = alias.as_str().to_string();
                if success {
                    self.ctx.error_message = None;
                    // Applied to `config.json` as on disk now, so another process's edits are kept.
                    const REGISTER: Job = Job::write("register created project");
                    // Hooks can run for minutes; a moved cursor must not let the next key act on an
                    // unchosen project.
                    let still_there = move |ctx: &AppContext| {
                        selected.is_none() || ctx.selected_alias() == selected
                    };
                    let untouched = self.top_screen_name() == "normal"
                        && !self.captures_text()
                        && still_there(&self.ctx);
                    let action = self.ctx.update_registry(
                        REGISTER,
                        move |config| {
                            registry::add_project_unchecked(config, &alias, &path)
                                .map_err(|e| anyhow::anyhow!("Failed to register: {e:#}"))
                        },
                        move |ctx, ()| {
                            ctx.status_message = Some((
                                format!("Created project \"{name}\""),
                                std::time::Instant::now(),
                            ));
                            ctx.recompute_filtered_aliases();
                            let row = ctx.filtered_aliases.iter().position(|a| *a == name);
                            let stayed =
                                untouched && !ctx.background.answer_is_late() && still_there(ctx);
                            if let (Some(row), true) = (row, stayed) {
                                ctx.table_state.select(Some(row));
                            }
                            ScreenAction::None
                        },
                    );
                    self.process_screen_action(action);
                    self.needs_redraw = true;
                } else {
                    // The input buffer now belongs to another screen.
                    let error = error.as_deref().unwrap_or("unknown error");
                    self.ctx.status_message =
                        lasting_status(format!("Could not create \"{name}\": {error}"));
                    self.needs_redraw = true;
                }
            }
            Action::ArchiveMilestonesDiscovered {
                alias,
                root,
                milestones,
                release_maps,
            } => {
                if !self.ctx.is_registered_at(&alias, &root) {
                    return;
                }
                let cache = self.ctx.view_cache.entry(alias).or_default();
                // The one place these directory names reach the cache.
                cache.archive_milestones = milestones
                    .into_iter()
                    .map(crate::text::Untrusted::from_untrusted_source)
                    .collect();
                cache.archive_listed = true;
                // Replaced, never merged: a deleted map must drop its badge.
                cache.archive_release_maps = release_maps;
                // An in-place refresh (`schedule_archive_refresh`) can shrink
                // the list under the cursor; keep the cursor on a real row.
                let last = cache.archive_milestones.len().saturating_sub(1);
                cache.archive_selected[0] = cache.archive_selected[0].min(last);
                cache.archive_loading = false;
                self.needs_redraw = true;
            }
            Action::ArchiveLoaded {
                alias,
                root,
                milestone,
                data,
            } => {
                if !self.ctx.is_registered_at(&alias, &root) {
                    return;
                }
                let cache = self.ctx.view_cache.entry(alias.clone()).or_default();
                let old = self.ctx.archive_cache.get(&alias, &milestone);
                cache.follow_archive_listing(&milestone, old, &data);
                cache.archive_loading = false;
                self.ctx.archive_cache.insert(alias, milestone, data);
                self.needs_redraw = true;
            }
            // Replaced wholesale, as the scan is authoritative; redraw only when a marker changed.
            Action::LauncherMarkersRescanned { launcher_markers } => {
                self.marker_scan_in_flight = false;
                if self.ctx.apply_launcher_markers(&launcher_markers) {
                    self.ctx.recompute_filtered_aliases();
                    self.needs_redraw = true;
                }
            }
            // `AgentView` carries the scan instant, so a project with agents redraws per scan,
            // which advances the age column.
            Action::AgentsScanned {
                alias,
                root,
                agents,
            } => {
                // A removed or re-pathed project must not take this answer.
                if !self.ctx.is_registered_at(&alias, &root) {
                    return;
                }
                if self.ctx.agents_scans.mark_answered(&alias) {
                    self.needs_redraw = true;
                }
                self.show_agents(&alias, *agents);
            }
            Action::AgentsScanEnded => self.ctx.agents_scans.finish(),
            // Stop through the same library function as the `driver stop` CLI.
            Action::LauncherStopRequested { alias, run_id } => {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                self.stop_launcher_run(&alias, &run_id);
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                {
                    let _ = (alias, run_id);
                    self.ctx.error_message =
                        Some(crate::launcher::LauncherError::UnsupportedPlatform.to_string());
                    self.needs_redraw = true;
                }
            }
            // Re-list so the row's status catches up.
            Action::LauncherStopped {
                alias,
                run_id: _,
                report,
            } => {
                // The report embeds a status word read from `state.json` (run-dir content).
                let line =
                    crate::text::render_for_terminal(&format!("{alias}: {report}")).to_string();
                self.ctx.status_message = lasting_status(line);
                if let Some(path) = self.ctx.config.projects.get(&alias).map(|p| p.path.clone()) {
                    self.ctx.schedule_launcher_refresh(&alias, &path);
                }
                self.needs_redraw = true;
            }
            // The outcome carries gsd-core's refusal line and a file name, so it is escaped.
            Action::OwnerAcknowledged {
                alias,
                file,
                outcome,
            } => {
                self.ctx.owner_ack_busy.remove(&(alias, file));
                self.ctx.status_message =
                    lasting_status(crate::text::render_for_terminal(&outcome).to_string());
                self.needs_redraw = true;
            }
            // Escaped like every off-thread status line.
            Action::ClipboardCopied { outcome } => {
                self.ctx.owner_copy_busy = false;
                self.show_status(crate::text::render_for_terminal(&outcome).to_string());
            }
            // The key handler touched no file; the write runs off thread.
            Action::DriverSteerRequested { alias, run_id, op } => {
                self.request_steer(&alias, &run_id, op);
            }
            Action::DriverSteered {
                alias,
                run_id,
                op,
                outcome,
            } => {
                self.finish_steer(&alias, &run_id, &op, &outcome);
            }
            // The library holds the no-clobber rule; unsupported platforms are refused in
            // `steering_target`.
            Action::DriverEditRequested { alias, run_id } => {
                if self.request_edit(&alias, &run_id) {
                    self.say_waiting(OPENING_EDIT);
                }
            }
            Action::DriverEditReady {
                alias,
                run_id,
                temp,
                base,
            } => {
                self.ctx.stop_saying(OPENING_EDIT);
                let run_dir = self
                    .ctx
                    .config
                    .projects
                    .get(&alias)
                    .and_then(|project| Self::launcher_run_dir(&project.path, &run_id));
                if let Some(run_dir) = run_dir {
                    let on_screen = self.run_is_on_screen(&alias, &run_id);
                    let late = crate::ui::screens::driver_steer::editor_not_opened_copy(&run_id);
                    let then_launch = self.new_run_flow.contains(&(alias.clone(), run_id.clone()));
                    self.edit_sessions.insert(
                        temp.clone(),
                        EditSession {
                            alias,
                            run_id,
                            run_dir,
                            base,
                            then_launch,
                        },
                    );
                    if on_screen {
                        self.prepared_edits.remove(&temp);
                        self.pending_editor = Some((temp, None));
                    } else {
                        self.prepared_edits.insert(temp);
                        self.ctx.status_message = lasting_status(late);
                    }
                    self.needs_redraw = true;
                }
            }
            Action::DriverEditStale {
                alias,
                run_id,
                temp,
            } => {
                use crate::ui::screens::driver_steer::{
                    edit_kept_copy, ChooserReason, EditChooserScreen,
                };
                self.ctx.stop_saying(OPENING_EDIT);
                if self.run_is_on_screen(&alias, &run_id) {
                    self.open_screen(Box::new(EditChooserScreen::new(
                        alias,
                        run_id,
                        temp,
                        ChooserReason::Stale,
                    )));
                } else {
                    self.ctx.status_message = lasting_status(edit_kept_copy(&run_id));
                }
                self.needs_redraw = true;
            }
            Action::DriverEditFailed {
                alias,
                run_id,
                error,
            } => {
                self.ctx.stop_saying(OPENING_EDIT);
                // No editor opens, so the new-run flow ends here.
                self.new_run_flow.remove(&(alias, run_id));
                self.ctx.error_message = Some(format!(
                    "Could not start the edit: {}. DIRECTION.md was not changed.",
                    crate::text::render_for_terminal(&error)
                ));
                self.needs_redraw = true;
            }
            Action::DriverEditReopen {
                alias,
                run_id,
                temp: _,
            } => {
                self.request_reopen(&alias, &run_id);
            }
            Action::DriverEditApply { temp, accept_lint } => {
                match self.edit_sessions.get(&temp).cloned() {
                    Some(session) => self.start_apply(temp, &session, accept_lint),
                    None => {
                        self.ctx.error_message = Some(
                            "That edit is no longer open, so nothing was applied. Press [e] to start again."
                                .to_string(),
                        );
                        self.needs_redraw = true;
                    }
                }
            }
            Action::DriverEditDone {
                alias,
                run_id,
                temp,
                outcome,
            } => {
                self.finish_edit(&alias, &run_id, temp, outcome);
            }
            Action::DriverEditDiscard {
                alias,
                run_id,
                temp: _,
            } => {
                self.request_discard(&alias, &run_id);
            }
            Action::DriverEditDiscarded {
                alias: _,
                run_id: _,
                error,
            } => {
                match error {
                    None => {
                        self.show_status(
                            "Discarded your edit. DIRECTION.md was not changed.".to_string(),
                        );
                    }
                    Some(error) => {
                        self.ctx.error_message = Some(format!(
                            "Could not discard your edit: {}. DIRECTION.md was not changed.",
                            crate::text::render_for_terminal(&error)
                        ));
                    }
                }
                self.needs_redraw = true;
            }
            // Unsupported platforms say so and start nothing.
            Action::DriverLaunchPreflightRequested { alias, run_id } => {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                self.request_launch_preflight(&alias, &run_id);
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                {
                    let _ = (alias, run_id);
                    self.refuse_unsupported_launch();
                }
            }
            Action::DriverLaunchPreflighted {
                alias,
                run_id,
                preflight,
            } => {
                self.ctx
                    .view_cache
                    .entry(alias)
                    .or_default()
                    .launch_preflight = Some((run_id, preflight));
                self.needs_redraw = true;
            }
            Action::DriverLaunchRequested {
                alias,
                run_id,
                args,
            } => {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                self.request_launch(&alias, &run_id, args);
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                {
                    let _ = (alias, run_id, args);
                    self.refuse_unsupported_launch();
                }
            }
            Action::DriverLaunched {
                alias,
                run_id,
                result,
            } => {
                self.finish_launch(&alias, &run_id, result);
            }
            // All inert with the experimental flag off; reads, launch and landings run on
            // `spawn_blocking`.
            Action::OneoffTodosRequested { alias } => self.request_oneoff_todos(&alias),
            Action::OneoffTodosListed { alias, todos } => {
                if self.ctx.experimental {
                    self.ctx.view_cache.entry(alias).or_default().oneoff_todos = Some(todos);
                    self.needs_redraw = true;
                }
            }
            Action::OneoffStatusRefreshed {
                alias,
                runs,
                folders,
            } => {
                if self.ctx.experimental {
                    let cache = self.ctx.view_cache.entry(alias).or_default();
                    cache.oneoff_runs = runs;
                    cache.oneoff_folders = folders;
                    self.needs_redraw = true;
                }
            }
            Action::OneoffViewerOpen {
                alias,
                run_id,
                attempt,
            } => self.open_oneoff_viewer(&alias, &run_id, attempt),
            Action::OneoffDiffRequested { alias, run_id } => {
                self.request_oneoff_diff(&alias, &run_id)
            }
            Action::OneoffDiffLoaded {
                alias,
                run_id,
                result,
            } => {
                if self.ctx.experimental {
                    self.ctx.view_cache.entry(alias).or_default().oneoff_diff =
                        Some((run_id, result));
                    self.needs_redraw = true;
                }
            }
            Action::OneoffDiffExportRequested { alias, run_id } => {
                self.request_oneoff_diff_export(&alias, &run_id)
            }
            Action::OneoffDiffExported {
                alias,
                run_id,
                result,
            } => {
                self.ctx.stop_saying(WRITING_DIFF);
                // The export can take minutes; an editor opening over something else would take its
                // keys.
                let still_shown = self
                    .screen_stack
                    .last()
                    .is_some_and(|top| top.shows_merge_diff(&alias, &run_id));
                match result {
                    Ok(path) if still_shown => self.pending_editor = Some((path, None)),
                    Ok(path) => {
                        self.ctx.status_message = lasting_status(format!(
                            "The merge diff of {} is in {}",
                            crate::text::render_for_terminal(&run_id),
                            crate::text::render_for_terminal(&path.display().to_string())
                        ));
                    }
                    Err(why) => {
                        self.ctx.status_message = lasting_status(format!(
                            "merge diff export failed: {}",
                            crate::text::render_for_terminal(&why)
                        ));
                    }
                }
                self.needs_redraw = true;
            }
            Action::OneoffStreamBatch {
                alias,
                run_id,
                epoch,
                lines,
                meter,
                info,
                done,
            } => self.oneoff_stream_batch(&alias, &run_id, epoch, lines, meter, info, done),
            Action::OneoffInjectRequested {
                alias,
                run_dir,
                request,
            } => self.request_oneoff_inject(&alias, run_dir, request),
            Action::OneoffInjectDone { alias, result } => {
                if self.ctx.experimental {
                    let message = match result {
                        Ok(done) => done,
                        Err(why) => format!("Not sent to {alias}: {why}"),
                    };
                    self.show_status(crate::text::render_for_terminal(&message).to_string());
                }
            }
            Action::OneoffRunRequested {
                alias,
                mode,
                task,
                model,
            } => self.request_oneoff_run(&alias, mode, task, model),
            Action::OneoffCommandRequested {
                alias,
                run_id,
                command,
                unrelated,
            } => self.request_oneoff_command(&alias, run_id, command, unrelated),
            Action::OneoffDiscardRefused {
                alias,
                run_id,
                unreadable,
            } => {
                if self.ctx.experimental {
                    let cache = self.ctx.view_cache.entry(alias).or_default();
                    let is_of_run = |(run, _): &(String, _)| *run == run_id;
                    if !unreadable.is_empty() {
                        cache.oneoff_unreadable = Some((run_id, unreadable));
                    } else if cache.oneoff_unreadable.as_ref().is_some_and(is_of_run) {
                        cache.oneoff_unreadable = None;
                    }
                }
            }
            Action::OneoffResumeRequested {
                alias,
                run_id,
                from,
            } => self.request_oneoff_resume(&alias, run_id, from),
            Action::OneoffRunStarted { alias, result } => {
                if self.ctx.experimental {
                    let message = match result {
                        Ok(run_id) => format!("One-off {run_id} started on {alias}"),
                        Err(why) => format!("One-off not started on {alias}: {why}"),
                    };
                    self.finish_oneoff(&alias, &message);
                }
            }
            Action::OneoffCommandDone { alias, message } => {
                if self.ctx.experimental {
                    self.finish_oneoff(&alias, &format!("{alias}: {message}"));
                }
            }
            Action::OneoffScanned { alias } => {
                // A listing still on its way may have been read during the scan.
                let project = self.ctx.config.projects.get(&alias);
                let path = project.map(|project| project.path.clone());
                if let (true, Some(path)) = (self.ctx.experimental, path) {
                    self.ctx.schedule_launcher_refresh(&alias, &path);
                }
            }
            Action::OneoffRecycled { summary, warnings } => {
                for warning in &warnings {
                    tracing::warn!(
                        "one-off cleanup: {}",
                        crate::text::render_for_terminal(warning)
                    );
                }
                if let (true, Some(text)) = (self.ctx.experimental, summary) {
                    self.show_status(text);
                }
            }
            Action::DriverNewRunRequested { alias, slug } => {
                self.request_new_run(&alias, &slug);
            }
            Action::DriverNewRunCreated {
                alias,
                slug,
                result,
            } => {
                self.finish_new_run(&alias, &slug, result);
            }
            Action::DriverNewRunChecked {
                alias,
                run_id,
                problems,
            } => {
                self.finish_new_run_check(&alias, &run_id, problems);
            }
            Action::DriverNewRunLeft { alias, run_id } => {
                self.new_run_flow.remove(&(alias, run_id.clone()));
                self.show_status(crate::ui::screens::driver_launch::left_unlaunched_copy(
                    &run_id,
                ));
            }
            // One producer, replaced and never merged.
            Action::LauncherRunsRefreshed {
                alias,
                launcher_runs,
                detail,
                log,
            } => {
                let alias_for_marker = alias.clone();
                let cache = self.ctx.view_cache.entry(alias).or_default();
                // Pinned to the run id, not the index; if the run is gone, the index is clamped.
                let before = cache.launcher_selected_id.clone();
                cache.launcher_selected = crate::ui::screens::driver_run::pinned_index(
                    &launcher_runs,
                    before.as_deref(),
                    cache.launcher_selected,
                );
                cache.launcher_selected_id = launcher_runs
                    .get(cache.launcher_selected)
                    .map(|(run_id, _)| run_id.clone());
                if cache.launcher_selected_id != before {
                    // The selected run is another one: its cursor starts over.
                    cache.launcher_item_cursor = None;
                }
                cache.launcher_runs = launcher_runs;
                cache.launcher_listed = true;
                // A stale result is dropped.
                crate::ui::screens::driver_run::store_detail(cache, detail);
                // Applied only if it started at the tail's cursor, so no line shows twice.
                if let Some(log) = log {
                    crate::ui::screens::driver_run::apply_log_read(cache, *log);
                }
                if self
                    .ctx
                    .refresh_launcher_marker_from_cache(&alias_for_marker)
                {
                    self.ctx.recompute_filtered_aliases();
                }
                self.needs_redraw = true;
            }
            // A failed read, or a run not listed yet, triggers a full re-listing.
            Action::LauncherRunRefreshed {
                alias,
                run_id,
                detail,
                log,
            } => {
                let cache = self.ctx.view_cache.entry(alias.clone()).or_default();
                // Log first: a re-listing must start from the advanced cursor.
                if let Some(log) = log {
                    crate::ui::screens::driver_run::apply_log_read(cache, *log);
                }
                let row = cache
                    .launcher_runs
                    .iter()
                    .position(|(listed, _)| *listed == run_id);
                match (detail, row) {
                    (Ok(detail), Some(row)) => {
                        cache.launcher_runs[row].1 = Ok(detail.view.clone());
                        crate::ui::screens::driver_run::store_detail(cache, Some(detail));
                    }
                    _ => {
                        if let Some(path) =
                            self.ctx.config.projects.get(&alias).map(|p| p.path.clone())
                        {
                            self.ctx.schedule_launcher_refresh(&alias, &path);
                        }
                    }
                }
                if self.ctx.refresh_launcher_marker_from_cache(&alias) {
                    self.ctx.recompute_filtered_aliases();
                }
                self.needs_redraw = true;
            }
            // Fills only a registered alias without a digest; a reparse digest is never older.
            // Relies on removal dropping the digest. Never a status message.
            Action::OwnerDigestLoaded { alias, digest } => {
                if self.ctx.owner_digest_storable(&alias)
                    && !self.ctx.owner_digests.contains_key(&alias)
                {
                    self.ctx.owner_digest_failed.remove(&alias);
                    self.ctx.loads.unranked.remove(&alias);
                    self.ctx.owner_digests.insert(alias, *digest);
                    self.ctx.recompute_filtered_aliases();
                    crate::ui::screens::inbox::reanchor(&mut self.ctx);
                    self.needs_redraw = true;
                }
            }
            // The digest will not arrive, so the inbox says `unreadable`, not `loading`.
            Action::OwnerDigestFailed { alias } => {
                if self.ctx.loads.unranked.remove(&alias) {
                    self.ctx.recompute_filtered_aliases();
                }
                if self.ctx.owner_digest_storable(&alias)
                    && !self.ctx.owner_digests.contains_key(&alias)
                    && self.ctx.owner_digest_failed.insert(alias)
                {
                    self.needs_redraw = true;
                }
            }
            // Only a registered alias, so a late scan leaves no cache entry.
            Action::LauncherMarkerScanned { alias, marker } => {
                if self.ctx.experimental && self.ctx.config.projects.contains_key(&alias) {
                    let cache = self.ctx.view_cache.entry(alias).or_default();
                    if cache.launcher_marker != Some(marker) {
                        cache.launcher_marker = Some(marker);
                        self.ctx.recompute_filtered_aliases();
                        self.needs_redraw = true;
                    }
                }
            }
        }
    }

    fn on_file_change(&mut self, alias: &str, project_path: &Path, changed_path: &Path) {
        // Before the re-parse window check, so a running driver's writes cannot hold back a
        // STATE.md re-parse.
        match crate::journal::classify_change(project_path, changed_path) {
            // Only what shows the run is re-read.
            crate::journal::ChangeKind::DriverRun { run_id } => {
                let on_top = self.screen_stack.last().is_some_and(|top| {
                    driver_tab_is_on_top(
                        top.name(),
                        self.ctx.detail_sub_view_per_project.get(alias),
                    )
                });
                if on_top && self.project_on_screen().as_deref() == Some(alias) {
                    // The selected run is re-read alone; any other refreshes the listing.
                    let selected = self
                        .ctx
                        .view_cache
                        .get(alias)
                        .and_then(|cache| cache.launcher_selected_id.as_deref());
                    if selected == Some(run_id.as_str()) {
                        self.ctx
                            .schedule_selected_run_refresh(alias, project_path, &run_id);
                    } else {
                        self.ctx.schedule_launcher_refresh(alias, project_path);
                    }
                } else {
                    // Tab not open: only the dashboard marker is refreshed.
                    self.ctx.schedule_launcher_marker(alias, project_path);
                }
            }
            // The splice temps, `state.json`, the locks, editor swap files: nothing
            // reads them.
            crate::journal::ChangeKind::Ignored => {}
            crate::journal::ChangeKind::Planning => {
                // Ahead of the window, which would hold back a burst's last write (the one that
                // matters for archiving).
                self.ctx.schedule_archive_refresh(alias, project_path);
                // For the same reasons; only for an opened Backlog tab.
                self.ctx.schedule_backlog_refresh(alias);

                // Remembered, so that the tick re-parses the alias once the window
                // has passed.
                if self.reparse_window_open(alias, std::time::Instant::now()) {
                    self.reparse_pending.insert(alias.to_string());
                    return;
                }

                self.reparse_pending.remove(alias);
                self.schedule_reparse(alias, project_path);
            }
        }
    }

    /// `registry::remove_project` cannot reach these alias-keyed maps, so an unregistered alias
    /// would keep its entries for the process's life. Runs in the 20-tick block, never its own
    /// timer.
    fn prune_driver_maps(&mut self) {
        let registered = &self.ctx.config.projects;
        // `view_cache` holds per-alias driver state too (launcher rows, LOG tail).
        self.ctx
            .view_cache
            .retain(|alias, _| registered.contains_key(alias));
        // Backstop for `AppContext::forget_project`.
        self.ctx
            .last_refresh
            .retain(|alias, _| registered.contains_key(alias));
        // A removed project must not be ranked on.
        self.ctx
            .owner_digests
            .retain(|alias, _| registered.contains_key(alias));
        // A removed project's `settling…` must not outlive it.
        self.ctx.settle_pending.retain_registered(registered);
        // Backstop for `forget_project`.
        self.ctx
            .loads
            .retain(|alias| registered.contains_key(alias));
        // Unreadable marks follow their digests.
        self.ctx
            .owner_digest_failed
            .retain(|alias| registered.contains_key(alias));
        self.ctx
            .archive_cache
            .retain_aliases(|alias| registered.contains_key(alias));
        self.ctx
            .change_tracker
            .retain(|alias| registered.contains_key(alias));
        self.ctx
            .agents_scans
            .retain(|alias| registered.contains_key(alias));
        self.ctx
            .agent_views
            .retain(|alias, _| registered.contains_key(alias));
    }

    /// Ignored while capture is off; reaches only the top screen.
    pub fn handle_mouse(&mut self, event: crossterm::event::MouseEvent, now: std::time::Instant) {
        use crate::ui::mouse::{routed, MouseInput, Routed};
        if !self.mouse_capture {
            return;
        }
        let input = match routed(&event) {
            Some(Routed::Click { column, row }) => MouseInput::Click {
                column,
                row,
                double: self.click_tracker.register(now, column, row),
            },
            Some(Routed::Wheel { column, row, down }) => MouseInput::Wheel { column, row, down },
            None => return,
        };
        self.inputs += 1;
        if let Some(screen) = self.screen_stack.last_mut() {
            let action = screen.handle_mouse(input, &mut self.ctx);
            self.process_screen_action(action);
        }
        self.load_shown_first();
        self.needs_redraw = true;
    }

    /// At launch, as if the user pressed Enter on the row: it drives the overview's own Enter so
    /// Esc and behavior cannot drift. `false` unless the overview is the only screen and lists
    /// `alias`.
    pub fn open_project_view(&mut self, alias: &str) -> bool {
        if self.screen_stack.len() != 1 {
            return false;
        }
        let Some(index) = self.ctx.filtered_aliases.iter().position(|a| a == alias) else {
            return false;
        };
        self.ctx.table_state.select(Some(index));
        self.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        self.screen_stack
            .last()
            .is_some_and(|top| top.name() == crate::ui::screens::detail::DetailScreen::NAME)
    }

    /// Whether the top screen has a text field.
    pub fn captures_text(&self) -> bool {
        self.screen_stack
            .last()
            .is_some_and(|screen| screen.captures_text(&self.ctx))
    }

    /// The one place a screen opens after startup, so background answers can tell the user moved
    /// on; a running agents scan takes its project next.
    fn open_screen(&mut self, screen: Box<dyn Screen>) {
        if let Some(alias) = screen.project_alias() {
            self.ctx.scan_next(alias);
        }
        self.screen_stack.push(screen);
        self.ctx.background.screens_changed();
    }

    fn close_screen(&mut self) {
        self.screen_stack.pop();
        self.ctx.background.screens_changed();
    }

    pub fn top_screen_name(&self) -> &str {
        self.screen_stack.last().map_or("nothing", |top| top.name())
    }

    pub fn show_status(&mut self, text: String) {
        self.ctx.status_message = Some((text, std::time::Instant::now()));
        self.needs_redraw = true;
    }

    fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        // A key between two presses means no double-click.
        self.click_tracker.reset();
        self.inputs += 1;
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        if let Some(screen) = self.screen_stack.last_mut() {
            // Before the screen handles the key, so an error this key causes stays.
            if screen.shows_error() && self.ctx.error_message.take().is_some() {
                self.needs_redraw = true;
            }
            let action = screen.handle_key(code, modifiers, &mut self.ctx);
            self.process_screen_action(action);
        }
        self.load_shown_first();
    }

    /// Have the project the user looks at loaded before the others.
    fn load_shown_first(&mut self) {
        if let Some(alias) = self.project_on_screen() {
            self.ctx.load_first(&alias);
        }
    }

    /// Pasted text goes into the text field as one line, or nowhere: it is never a command.
    fn paste(&mut self, text: &str) {
        let line = crate::input::pasted_line(text);
        if line.is_empty() || !self.captures_text() {
            return;
        }
        if let Some(screen) = self.screen_stack.last_mut() {
            if screen.paste(&line, &mut self.ctx) {
                self.inputs += 1;
                self.needs_redraw = true;
                return;
            }
        }
        for c in line.chars() {
            // Checked every time: a character can close the field and the rest must not reach the
            // screen behind.
            if !self.captures_text() {
                return;
            }
            self.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    pub(crate) fn process_screen_action(&mut self, action: ScreenAction) {
        match action {
            ScreenAction::None => {}
            ScreenAction::Push(screen) => {
                self.open_screen(screen);
                self.needs_redraw = true;
            }
            // The root screen is never removed, so a `Replace` from it is a `Push`.
            ScreenAction::Replace(screen) => {
                if self.screen_stack.len() > 1 {
                    self.close_screen();
                }
                self.open_screen(screen);
                self.needs_redraw = true;
            }
            ScreenAction::Pop => {
                if self.screen_stack.len() > 1 {
                    self.close_screen();
                    self.needs_redraw = true;
                }
            }
            ScreenAction::Quit => {
                self.should_quit = true;
            }
            ScreenAction::SetStatusMessage(msg) => {
                self.show_status(msg);
            }
            ScreenAction::SuspendAndEdit(path, line) => {
                self.pending_editor = Some((path, line));
            }
            ScreenAction::DispatchAction(action) => {
                if let Some(tx) = &self.ctx.event_tx {
                    let _ = tx.send(*action);
                }
            }
            // Held for the main loop to write after the frame.
            ScreenAction::WriteOsc52(sequence) => {
                self.pending_osc52 = Some(sequence);
                self.needs_redraw = true;
            }
            // Runtime only; `config.json` is not written.
            ScreenAction::ToggleMouseCapture => {
                self.mouse_capture = !self.mouse_capture;
                self.show_status(
                    crate::ui::mouse::mouse_status_text(self.mouse_capture).to_string(),
                );
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
type Landings = std::sync::Mutex<HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>>;

/// Sent on drop, so also after a panic; only then does a landing stop counting as running.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct OneoffAnswer {
    tx: tokio::sync::mpsc::UnboundedSender<Action>,
    alias: String,
    message: String,
    /// The entry in [`App::oneoff_landings`] of a merge.
    landing: Option<(std::sync::Arc<Landings>, String)>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl OneoffAnswer {
    fn send(mut self, message: String) {
        self.message = message;
    }

    fn deliver(&mut self) {
        let _ = self.tx.send(Action::OneoffCommandDone {
            alias: std::mem::take(&mut self.alias),
            message: std::mem::take(&mut self.message),
        });
        if let Some((landings, key)) = self.landing.take() {
            let landings = landings.lock();
            let mut landings = landings.unwrap_or_else(std::sync::PoisonError::into_inner);
            landings.remove(&key);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for OneoffAnswer {
    fn drop(&mut self) {
        self.deliver();
    }
}

/// What the status line says of a landing. One that moved the branch, or may have, was not
/// refused.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn landing_answer(landed: Result<String, crate::oneoff::land::NotLanded>) -> String {
    match landed {
        Ok(done) => done.replace('\n', "; "),
        Err(not_landed) => {
            let ended = match not_landed.is_unrecorded {
                true => "not recorded",
                false => "refused",
            };
            format!("merge {ended}: {}", not_landed.why.replace('\n', "; "))
        }
    }
}

/// Discard the run `run_id` of `project` with the owner's word about the processes
/// `unrelated`, and send which processes nobody can look at were in the way. Blocks.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn discard_and_tell(
    project: &Path,
    alias: &str,
    run_id: &str,
    unrelated: &[String],
    tx: &tokio::sync::mpsc::UnboundedSender<Action>,
) -> Result<String, String> {
    let ended = crate::oneoff::land::discard(project, run_id, unrelated);
    let (ended, unreadable) = match ended {
        Ok(done) => (Ok(done), Vec::new()),
        Err(refused) if refused.unreadable.is_empty() => (Err(refused.why), Vec::new()),
        Err(refused) => {
            let why = format!(
                "{}; press D on the run again to answer for them",
                refused.why
            );
            (Err(why), refused.unreadable)
        }
    };
    let _ = tx.send(Action::OneoffDiscardRefused {
        alias: alias.to_owned(),
        run_id: run_id.to_owned(),
        unreadable,
    });
    ended
}

/// Sends [`Action::OneoffScanned`] per project with run folders, then one
/// [`Action::OneoffRecycled`]. Blocks.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn scan_oneoffs(
    projects: &[(String, PathBuf)],
    stop: &std::sync::atomic::AtomicBool,
    mut tell: impl FnMut(Action),
) {
    use crate::oneoff::store::{project_dir_for, run_ids_newest_first};
    let has_runs = |project: &Path| {
        project_dir_for(project).is_some_and(|dir| !run_ids_newest_first(&dir).is_empty())
    };
    let mut total = crate::oneoff::recycle::RecycleReport::default();
    for_each_until_stopped(projects, stop, |(alias, project)| {
        let had_runs = has_runs(project);
        total.absorb(crate::oneoff::recycle::recycle_project(project));
        // The scan can also give a run folder its name back.
        if had_runs || has_runs(project) {
            tell(Action::OneoffScanned {
                alias: alias.clone(),
            });
        }
    });
    tell(Action::OneoffRecycled {
        summary: total.summary(),
        warnings: total.warnings,
    });
}

/// Call `visit` for one project after the other until `stop` is set.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn for_each_until_stopped<T>(
    projects: &[T],
    stop: &std::sync::atomic::AtomicBool,
    mut visit: impl FnMut(&T),
) {
    for project in projects {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        visit(project);
    }
}

/// A session auto-registration function: what
/// [`App::auto_register_new_sessions_using`] runs on a probe copy and again on the
/// config read from disk.
type RegisterFromSessions = fn(&mut Config, &[ClaudeSession]) -> Vec<(String, PathBuf)>;

/// The config at `path` when its stamp differs from `last_stamp`, which is updated.
/// `None` when it did not change, is missing or cannot be read.
fn changed_config(
    path: &Path,
    last_stamp: &std::sync::Mutex<Option<(std::time::SystemTime, u64)>>,
) -> Option<Config> {
    let stamp = config_stamp(path);
    let mut last_stamp = last_stamp
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if stamp == *last_stamp {
        return None;
    }
    *last_stamp = stamp;
    stamp?;
    match config::load_config(path) {
        Ok(fresh) => Some(fresh),
        Err(e) => {
            tracing::warn!(
                error = %e,
                "registry: config.json changed on disk but could not be loaded; \
                 keeping the in-memory registry",
            );
            None
        }
    }
}

/// `(modified, length)` of the file at `path`, or `None` when either is
/// unavailable. The change detector behind [`App::reload_config_if_changed`].
fn config_stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::testing::{connect, wait_loaded};
    use crate::state_reader::roadmap_md::RoadmapPhase;

    /// Only the edited file's cache is re-read.
    #[test]
    fn editor_exit_reloads_browser_file_cache() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.md");
        std::fs::write(&f, "old").unwrap();
        let mut app = App::new_for_test();
        let cache = app.ctx.view_cache.entry("p".into()).or_default();
        cache.browser_file_content = Some("old".into());
        cache.browser_file_path = Some(f.clone());
        std::fs::write(&f, "new").unwrap();
        app.refresh_after_editor(&dir.path().join("other.md"));
        assert_eq!(
            app.ctx.view_cache["p"].browser_file_content.as_deref(),
            Some("old")
        );
        app.refresh_after_editor(&f);
        assert_eq!(
            app.ctx.view_cache["p"].browser_file_content.as_deref(),
            Some("new")
        );
        assert!(app.needs_redraw);
    }

    /// Apply what arrives until `done`.
    async fn update_until(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        done: impl Fn(&App) -> bool,
    ) {
        while !done(app) {
            let action = next_action(rx).await.expect("the answer never arrived");
            app.update(action);
        }
    }

    fn backlog_len(app: &App) -> usize {
        app.ctx.view_cache[OBS_ALIAS].backlog_items.len()
    }

    #[tokio::test]
    async fn a_planning_change_reloads_a_loaded_backlog() {
        let dir = tempfile::tempdir().unwrap();
        let phases = dir.path().join(".planning/phases");
        let add = |name: &str| std::fs::create_dir_all(phases.join(name)).unwrap();
        let changed = || Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/ROADMAP.md"),
        };
        add("999.1-one");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(changed());
        let cache = app.ctx.view_cache.get(OBS_ALIAS);
        assert!(
            cache.is_none_or(|cache| !cache.loading_backlog),
            "nobody has opened it"
        );

        app.handle_key(KeyCode::Char('3'), KeyModifiers::NONE);
        update_until(&mut app, &mut rx, |app| backlog_len(app) == 1).await;
        // These fall inside the re-parse window.
        for (name, len) in [("999.2-two", 2), ("999.3-three", 3)] {
            add(name);
            app.update(changed());
            assert!(app.reparse_pending.contains(OBS_ALIAS));
            update_until(&mut app, &mut rx, |app| backlog_len(app) == len).await;
        }
        // Also when the last item goes, and one comes to an empty list.
        std::fs::remove_dir_all(&phases).unwrap();
        app.update(changed());
        update_until(&mut app, &mut rx, |app| backlog_len(app) == 0).await;
        add("999.4-four");
        app.update(changed());
        update_until(&mut app, &mut rx, |app| backlog_len(app) == 1).await;
    }

    #[tokio::test]
    async fn an_item_edited_from_the_backlog_pane_shows_its_new_text() {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        std::fs::create_dir_all(planning.join("phases/999.1-one")).unwrap();
        let roadmap = planning.join("ROADMAP.md");
        let write = |goal: &str| {
            let text = format!("## Backlog\n\n### Phase 999.1: One (BACKLOG)\n\n{goal}\n");
            std::fs::write(&roadmap, text).unwrap();
        };
        write("the old goal");
        let shows = |app: &App, goal: &str| {
            let item = app.ctx.view_cache[OBS_ALIAS].backlog_items.first();
            item.and_then(|item| item.content.as_ref())
                .is_some_and(|text| text.as_raw_for_logic_only().contains(goal))
        };
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.handle_key(KeyCode::Char('3'), KeyModifiers::NONE);
        update_until(&mut app, &mut rx, |app| backlog_len(app) == 1).await;
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        update_until(&mut app, &mut rx, |app| shows(app, "the old goal")).await;

        write("the new goal");
        app.refresh_after_editor(&roadmap);
        update_until(&mut app, &mut rx, |app| shows(app, "the new goal")).await;
    }

    /// Only the edited file's cache is re-read.
    #[test]
    fn editor_exit_reloads_archive_file_cache() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.md");
        std::fs::write(&f, "old").unwrap();
        let mut app = App::new_for_test();
        let cache = app.ctx.view_cache.entry("p".into()).or_default();
        cache.archive_file_content = Some("old".into());
        cache.archive_file_path = Some(f.clone());
        std::fs::write(&f, "new").unwrap();
        app.refresh_after_editor(&dir.path().join("other.md"));
        assert_eq!(
            app.ctx.view_cache["p"].archive_file_content.as_deref(),
            Some("old")
        );
        app.refresh_after_editor(&f);
        assert_eq!(
            app.ctx.view_cache["p"].archive_file_content.as_deref(),
            Some("new")
        );
        assert!(app.needs_redraw);
    }

    /// The startup line is exactly `startup_summary`'s text.
    #[test]
    fn announce_gsd_install_sets_the_startup_summary() {
        use crate::state_reader::config_json::GSD_CORE_SYNCED_TREE_VERSION;
        use crate::state_reader::gsd_install::{detect_gsd_install, startup_summary, InstallRoots};
        let home = tempfile::tempdir().unwrap();
        let core = home.path().join(".claude/gsd-core");
        std::fs::create_dir_all(&core).unwrap();
        std::fs::write(core.join("VERSION"), GSD_CORE_SYNCED_TREE_VERSION).unwrap();
        let project = tempfile::tempdir().unwrap();
        let local = project.path().join(".codex/gsd-core");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("VERSION"), "0.1.0").unwrap();
        let roots = InstallRoots {
            home: Some(home.path().to_path_buf()),
            ..Default::default()
        };

        let mut app = App::new_for_test();
        app.ctx.project_states.insert(
            "local".to_string(),
            ProjectState {
                gsd_install: detect_gsd_install(Some(project.path()), &roots),
                ..Default::default()
            },
        );
        app.ctx
            .project_states
            .insert("plain".to_string(), ProjectState::default());
        app.ctx.status_message = None;
        app.needs_redraw = false;

        app.announce_gsd_install_with(&detect_gsd_install(None, &roots));

        let expected = startup_summary(
            &detect_gsd_install(None, &roots),
            app.ctx.project_states.values().map(|s| &s.gsd_install),
        );
        let (text, _) = app
            .ctx
            .status_message
            .clone()
            .expect("a status message is set");
        assert_eq!(text, expected);
        assert!(
            text.starts_with(&format!(
                "GSD {GSD_CORE_SYNCED_TREE_VERSION} (global Claude)"
            )),
            "{text}"
        );
        assert!(
            text.ends_with("1 project uses a project-local GSD"),
            "{text}"
        );
        assert!(app.needs_redraw);
    }

    /// The line reaches the editor in its own syntax.
    #[test]
    fn editor_args_positions_known_editors_and_leaves_unknown_ones_alone() {
        use std::ffi::OsString;
        let p = std::path::Path::new("/r/.planning/ROADMAP.md");
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            editor_args("nvim", p, Some(42)),
            os(&["+42", "/r/.planning/ROADMAP.md"])
        );
        assert_eq!(
            editor_args("/usr/bin/vim", p, Some(7)),
            os(&["+7", "/r/.planning/ROADMAP.md"])
        );
        assert_eq!(
            editor_args("nano", p, Some(3)),
            os(&["+3", "/r/.planning/ROADMAP.md"])
        );
        assert_eq!(
            editor_args("code", p, Some(9)),
            os(&["-g", "/r/.planning/ROADMAP.md:9"])
        );
        assert_eq!(
            editor_args("hx", p, Some(5)),
            os(&["/r/.planning/ROADMAP.md:5"])
        );
        // Unknown editor: path only, never a guessed flag.
        assert_eq!(
            editor_args("ed", p, Some(5)),
            os(&["/r/.planning/ROADMAP.md"])
        );
        // No line (or a nonsensical 0): path only, whatever the editor.
        assert_eq!(
            editor_args("nvim", p, None),
            os(&["/r/.planning/ROADMAP.md"])
        );
        assert_eq!(
            editor_args("nvim", p, Some(0)),
            os(&["/r/.planning/ROADMAP.md"])
        );
    }

    /// A bare program is spawned directly.
    #[test]
    fn editor_command_runs_a_bare_program_directly() {
        use std::ffi::OsString;
        let p = std::path::Path::new("/r/.planning/DIRECTION.md");
        assert_eq!(
            editor_command("nvim", p, Some(42)),
            (
                OsString::from("nvim"),
                vec![
                    OsString::from("+42"),
                    OsString::from("/r/.planning/DIRECTION.md")
                ]
            )
        );
        assert_eq!(
            editor_command("", p, None),
            (
                OsString::from("vi"),
                vec![OsString::from("/r/.planning/DIRECTION.md")]
            ),
            "an empty editor string is `vi`"
        );
    }

    /// git's `prepare_shell_cmd` rule: an editor string with arguments runs through `sh -c`.
    #[cfg(unix)]
    #[test]
    fn editor_command_wraps_an_editor_with_arguments_in_sh() {
        use std::ffi::OsString;
        let p = std::path::Path::new("/r/.planning/DIRECTION.md");
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            editor_command("code -w", p, Some(7)),
            (
                OsString::from("sh"),
                os(&[
                    "-c",
                    "code -w \"$@\"",
                    "code -w",
                    "-g",
                    "/r/.planning/DIRECTION.md:7"
                ])
            )
        );
        assert_eq!(
            editor_command("emacs -nw", p, None),
            (
                OsString::from("sh"),
                os(&[
                    "-c",
                    "emacs -nw \"$@\"",
                    "emacs -nw",
                    "/r/.planning/DIRECTION.md"
                ])
            )
        );
    }

    /// The path is only ever a separate argv element after `$0`, never part of the script.
    #[cfg(unix)]
    #[test]
    fn editor_command_never_puts_the_path_in_the_shell_script() {
        let hostile = "/runs/$(touch PWNED);`id`'\"x/DIRECTION.md";
        let p = std::path::Path::new(hostile);
        for editor in [
            "code -w",
            "nvim -u NONE",
            "'/opt/My Ed/ed' --wait",
            "emacs -nw",
        ] {
            for line in [None, Some(3)] {
                let (program, argv) = editor_command(editor, p, line);
                assert_eq!(program, std::ffi::OsString::from("sh"), "{editor}");
                assert_eq!(argv[0], std::ffi::OsString::from("-c"), "{editor}");
                let script = argv[1].to_string_lossy().into_owned();
                assert_eq!(script, format!("{editor} \"$@\""), "{editor}");
                assert!(!script.contains("PWNED"), "{script}");
                assert_eq!(
                    argv[2],
                    std::ffi::OsString::from(editor),
                    "$0 is the editor"
                );
                assert!(
                    argv[3..]
                        .iter()
                        .any(|a| a.to_string_lossy().contains(hostile)),
                    "the path rides as its own argv element: {argv:?}"
                );
            }
        }
    }

    /// Line positioning is keyed on the file name of the first word.
    #[cfg(unix)]
    #[test]
    fn editor_command_positions_the_line_for_the_first_word() {
        use std::ffi::OsString;
        let p = std::path::Path::new("/r/DIRECTION.md");
        let tail = |editor: &str, line: usize| {
            let (_, argv) = editor_command(editor, p, Some(line));
            argv[3..].to_vec()
        };
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(tail("nvim -u NONE", 3), os(&["+3", "/r/DIRECTION.md"]));
        assert_eq!(tail("code -w", 9), os(&["-g", "/r/DIRECTION.md:9"]));
        assert_eq!(
            tail("/usr/local/bin/code --wait", 4),
            os(&["-g", "/r/DIRECTION.md:4"])
        );
        assert_eq!(
            tail("\"/opt/My Editors/nvim\" -u NONE", 2),
            os(&["+2", "/r/DIRECTION.md"]),
            "a quoted first word is unquoted before it is keyed"
        );
        assert_eq!(
            tail("ed -s", 5),
            os(&["/r/DIRECTION.md"]),
            "an unknown editor never gets a guessed flag"
        );
    }

    #[test]
    fn an_unreadable_state_md_is_admitted_not_guessed_around() {
        // STATE.md frontmatter lost while ROADMAP counts exist: no confident phase.
        let state = ProjectState {
            state_md_unreadable: true,
            state_md_fault: Some(crate::state_reader::state_md::FrontmatterFault::NotAMapping),
            completed_phases: 2,
            total_phases: 8,
            phases: vec![RoadmapPhase {
                number: "3".to_string(),
                name: "Vertical Slice".to_string(),
                description: String::new(),
                completed: false,
                total_plans: 0,
                completed_plans: 0,
                depends_on: Vec::new(),
            }],
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), UNREADABLE_STATE_LABEL);
    }

    /// A folder without `.planning/` gets its own marker, as the fix differs.
    #[test]
    fn folder_presence_no_planning_shows_its_own_marker() {
        let state = ProjectState {
            presence: ProjectPresence::NoPlanning,
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), "(no .planning)");
    }

    /// A missing folder outranks the unreadable and recovered branches.
    #[test]
    fn folder_presence_marker_outranks_unreadable_and_recovered() {
        let unreadable = ProjectState {
            presence: ProjectPresence::FolderMissing,
            state_md_unreadable: true,
            ..Default::default()
        };
        assert_eq!(format_phase_display(&unreadable), MISSING_FOLDER_LABEL);

        let recovered = ProjectState {
            presence: ProjectPresence::FolderMissing,
            state_md_recovered: true,
            ..Default::default()
        };
        let cell = format_phase_display(&recovered);
        assert_eq!(cell, MISSING_FOLDER_LABEL);
        assert!(!cell.starts_with(RECOVERED_STATE_MARKER));

        let present = format_phase_display(&ProjectState::default());
        assert!(!present.contains(MISSING_FOLDER_LABEL));
        assert!(!present.contains(NO_PLANNING_LABEL));
    }

    /// Only the line number crosses into the cell, no parser vocabulary.
    #[test]
    fn an_unreadable_state_md_with_a_located_fault_names_its_file_line() {
        let state = ProjectState {
            state_md_unreadable: true,
            state_md_fault: Some(crate::state_reader::state_md::FrontmatterFault::InvalidYaml),
            state_md_fault_position: Some(
                crate::state_reader::state_md::FrontmatterFaultPosition {
                    line: 7,
                    column: 218,
                },
            ),
            ..Default::default()
        };
        let cell = format_phase_display(&state);
        assert_eq!(cell, "! STATE.md unreadable (line 7)");
        for parser_word in ["mapping values", "serde", "yaml", "YAML", "context"] {
            assert!(
                !cell.contains(parser_word),
                "the parser's vocabulary must not reach the cell: {cell:?}"
            );
        }
        // The column is left to the detail pane.
        assert!(!cell.contains("218"));
    }

    /// A fault the parser could not locate renders the bare constant. An
    /// invented line number would be worse than none.
    #[test]
    fn an_unlocated_fault_renders_the_bare_unreadable_label() {
        assert_eq!(unreadable_state_label(None), UNREADABLE_STATE_LABEL);
    }

    /// Repaired: the phase is known, but the cell must read neither unreadable nor clean.
    #[test]
    fn a_recovered_state_md_renders_neither_the_plain_label_nor_the_unreadable_one() {
        let state = ProjectState {
            state_md_recovered: true,
            current_phase_name: "Routine Event Logging".to_string(),
            ..Default::default()
        };
        let cell = format_phase_display(&state);
        assert_ne!(cell, UNREADABLE_STATE_LABEL);
        assert_ne!(
            cell, "Routine Event Logging",
            "a repaired document must not present as a clean one"
        );
        assert_eq!(cell, "~ Routine Event Logging");
        let clean = ProjectState {
            current_phase_name: "Routine Event Logging".to_string(),
            ..Default::default()
        };
        assert_eq!(format_phase_display(&clean), "Routine Event Logging");
    }

    #[test]
    fn an_absent_state_md_still_renders_a_phase() {
        // Nothing failed to read, so the count-derived label is legitimate.
        let state = ProjectState {
            state_md_unreadable: false,
            completed_phases: 2,
            total_phases: 8,
            phases: vec![RoadmapPhase {
                number: "3".to_string(),
                name: "Vertical Slice".to_string(),
                description: String::new(),
                completed: false,
                total_plans: 0,
                completed_plans: 0,
                depends_on: Vec::new(),
            }],
            ..Default::default()
        };
        assert_ne!(format_phase_display(&state), UNREADABLE_STATE_LABEL);
    }

    use crate::state_reader::workstreams::WorkstreamState;

    /// A workstream with the given roadmap phases `(number, name)`.
    fn workstream(
        name: &str,
        milestone: &str,
        phases: &[(&str, &str)],
        declared: Option<u32>,
    ) -> WorkstreamState {
        WorkstreamState {
            name: name.to_string(),
            active: false,
            claim: None,
            state: ProjectState {
                milestone: milestone.to_string(),
                state_md_phase_number: declared.map(crate::state_reader::phase_num::PhaseNum::from),
                phases: phases
                    .iter()
                    .map(|(number, name)| RoadmapPhase {
                        number: (*number).to_string(),
                        name: (*name).to_string(),
                        description: String::new(),
                        completed: false,
                        total_plans: 0,
                        completed_plans: 0,
                        depends_on: Vec::new(),
                    })
                    .collect(),
                ..Default::default()
            },
        }
    }

    /// Milestone and phase number precede the name, so a narrow column clips only the name.
    #[test]
    fn a_workstream_line_leads_with_its_milestone_and_phase_number() {
        let ws = workstream(
            "v0-14-voice-assistant",
            "v0.14",
            &[("25", "Conversation Memory"), ("26", "Push-to-Talk Voice")],
            Some(26),
        );
        let line = format_workstream_display(&ws, chrono::Utc::now());
        assert_eq!(line, "ws v0.14 P26: Push-to-Talk Voice");
        assert!(line.find("v0.14").unwrap() < line.find("Push-to-Talk").unwrap());
    }

    /// With the claim lapsed the line names the phase being built (28), not the directory-less
    /// frontier (27). A live claim still leads.
    #[test]
    fn a_lapsed_workstream_line_names_its_real_unfinished_phase() {
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        let now = chrono::Utc::now();
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(&planning, now);
        let state = crate::state_reader::parse_project_state(&planning);
        let find = |name: &str| {
            state
                .workstreams
                .iter()
                .find(|w| w.name == name)
                .unwrap_or_else(|| panic!("{name} was not loaded"))
        };
        let (v14, v13) = (find("v0-14-voice-assistant"), find("v0-13-public-beta"));
        let lapsed = now + crate::state_reader::workstreams::MILESTONE_CLAIM_TTL;

        assert_eq!(
            format_workstream_display(v14, now),
            "ws v0.14 P26: Push-to-Talk Voice"
        );
        assert_eq!(
            format_workstream_display(v14, lapsed),
            "ws v0.14 P28: Mechanic Toolbox, Full Data Access and Voice-Started Actions"
        );
        assert_eq!(
            format_workstream_display(v13, lapsed),
            "ws v0.13 P22: Play Release Readiness"
        );
    }

    #[test]
    fn the_active_workstream_is_marked_and_a_milestone_less_one_shows_its_directory() {
        let mut ws = workstream("alpha", "", &[("1", "Foundation")], Some(1));
        assert_eq!(
            format_workstream_display(&ws, chrono::Utc::now()),
            "ws alpha P1: Foundation"
        );
        ws.active = true;
        assert_eq!(
            format_workstream_display(&ws, chrono::Utc::now()),
            "ws* alpha P1: Foundation"
        );
    }

    /// A workstream without roadmap phases still draws a line.
    #[test]
    fn a_workstream_without_roadmap_phases_still_gets_a_line() {
        let ws = workstream("beta", "v0.9", &[], None);
        assert_eq!(
            format_workstream_display(&ws, chrono::Utc::now()),
            "ws v0.9"
        );
    }

    /// A phase the roadmap cannot name draws `Unknown`, as the project's own
    /// cell does, rather than a blank.
    #[test]
    fn an_unrecognised_active_phase_draws_unknown() {
        let ws = workstream("gamma", "v0.8", &[("1", "One")], Some(5));
        // Declared 5 is above the roadmap: max(declared, frontier) = 5, which the roadmap does not
        // list.
        assert_eq!(
            format_workstream_display(&ws, chrono::Utc::now()),
            "ws v0.8 P5: Unknown"
        );
    }

    /// An unreadable STATE.md says so; a repaired one carries the marker.
    #[test]
    fn an_unreadable_or_repaired_workstream_state_md_is_admitted() {
        let mut ws = workstream("delta", "v0.7", &[("3", "Slice")], Some(3));
        ws.state.state_md_unreadable = true;
        let line = format_workstream_display(&ws, chrono::Utc::now());
        assert_eq!(line, format!("ws v0.7 {UNREADABLE_STATE_LABEL}"));
        assert!(!line.contains("P3"), "{line}");

        let mut ws = workstream("delta", "v0.7", &[("3", "Slice")], Some(3));
        ws.state.state_md_recovered = true;
        assert_eq!(
            format_workstream_display(&ws, chrono::Utc::now()),
            format!("ws {RECOVERED_STATE_MARKER}v0.7 P3: Slice")
        );
    }

    #[test]
    fn test_format_phase_display_completed_milestone() {
        let state = ProjectState {
            completed_phases: 4,
            total_phases: 4,
            milestone: "v1.0".to_string(),
            phases: vec![],
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), "v1.0 Complete");
    }

    #[test]
    fn test_format_phase_display_completed_no_milestone() {
        let state = ProjectState {
            completed_phases: 4,
            total_phases: 4,
            milestone: "".to_string(),
            phases: vec![],
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), "Complete");
    }

    #[test]
    fn test_format_phase_display_in_progress() {
        let state = ProjectState {
            completed_phases: 1,
            total_phases: 4,
            milestone: "v1.0".to_string(),
            phases: vec![
                RoadmapPhase {
                    number: "1".to_string(),
                    name: "Foundation".to_string(),
                    description: String::new(),
                    completed: true,
                    total_plans: 0,
                    completed_plans: 0,
                    depends_on: Vec::new(),
                },
                RoadmapPhase {
                    number: "2".to_string(),
                    name: "Dashboard".to_string(),
                    description: String::new(),
                    completed: false,
                    total_plans: 0,
                    completed_plans: 0,
                    depends_on: Vec::new(),
                },
            ],
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), "P2: Dashboard");
    }

    /// A temp project with `.planning/` files written from `(relative path, body)`.
    fn identity_project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (rel, body) in files {
            let path = dir.path().join(".planning").join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        dir
    }

    const CUSTOM_ROADMAP: &str = "# Roadmap\n\n## Phases\n\n\
         - [ ] **Phase AUTH: Login** - sign in\n\
         - [ ] **Phase BILLING: Billing** - pay\n\n\
         ### Phase AUTH: Login\n\n**Goal**: sign in\n\n\
         ### Phase BILLING: Billing\n\n**Goal**: pay\n";

    const BRACKET_ROADMAP: &str = "# Roadmap\n\n\
         ## [GSD.01] v1.0\n\n- [ ] **[GSD.01] 05: Old** - a\n\n\
         ### [GSD.01] 05: Old\n\n**Goal**: old\n\n\
         ## [GSD.02] v2.0\n\n\
         - [x] **[GSD.02] 01: Setup** - b\n- [ ] **[GSD.02] 05: Real work** - c\n\n\
         ### [GSD.02] 01: Setup\n\n**Goal**: setup\n\n\
         ### [GSD.02] 05: Real work\n\n**Goal**: real\n";

    #[test]
    fn a_custom_project_s_dashboard_label_names_its_active_phase_by_its_id() {
        let dir = identity_project(&[
            (
                "config.json",
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            ),
            ("ROADMAP.md", CUSTOM_ROADMAP),
            (
                "STATE.md",
                "---\nstatus: Ready to plan\ncurrent_phase: AUTH\n---\n\n# State\n",
            ),
            ("phases/CCM-AUTH-login/AUTH-CONTEXT.md", "# Context\n"),
        ]);
        let state = state_reader::parse_project_state(&dir.path().join(".planning"));
        assert_eq!(format_phase_display(&state), "AUTH: Login");
    }

    #[test]
    fn a_custom_workstream_line_names_its_focus_phase_by_its_id() {
        let lock = format!(
            "{{\"phase\":\"PRODUCT-BOUNDARY\",\"session\":\"s\",\"pid\":1,\"updated_at\":{}}}",
            chrono::Utc::now().timestamp_millis()
        );
        let dir = identity_project(&[
            (
                "config.json",
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            ),
            ("STATE.md", "---\nstatus: executing\nmilestone: v1.0\n---\n"),
            (
                "workstreams/ws/ROADMAP.md",
                "# Roadmap\n\n### Phase AUTH: Login\n\n**Goal:** a\n\n\
                 ### Phase PRODUCT-BOUNDARY: Boundary\n\n**Goal:** b\n",
            ),
            (
                "workstreams/ws/STATE.md",
                "---\nstatus: executing\nmilestone: v1.0\n---\n",
            ),
            ("workstreams/ws/milestone.lock", lock.as_str()),
        ]);
        let state = state_reader::parse_project_state(&dir.path().join(".planning"));
        let ws = &state.workstreams[0];
        let line = format_workstream_display(ws, chrono::Utc::now());
        assert!(line.ends_with(" PRODUCT-BOUNDARY: Boundary"), "{line:?}");
    }

    #[test]
    fn a_bracket_project_s_dashboard_label_draws_the_display_form() {
        let dir = identity_project(&[
            (
                "config.json",
                r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            ),
            ("ROADMAP.md", BRACKET_ROADMAP),
            (
                "STATE.md",
                "---\nmilestone: v2.0\nstatus: executing\ncurrent_phase: 05\n---\n\n# State\n",
            ),
            (
                "phases/GSD.02-05-real-work/05-01-PLAN.md",
                "---\nphase: x\n---\n",
            ),
        ]);
        let state = state_reader::parse_project_state(&dir.path().join(".planning"));
        assert_eq!(format_phase_display(&state), "[GSD.02] 05: Real work");
    }

    #[test]
    fn test_classify_status_milestone_terminal_is_complete() {
        assert_eq!(
            classify_status("v1.5.0 milestone complete"),
            StatusCategory::Complete
        );
        assert_eq!(
            classify_status("Awaiting next milestone"),
            StatusCategory::Complete
        );
    }

    #[test]
    fn test_classify_status_all_phases_complete_is_idle() {
        // Intermediate state, not Complete.
        assert_eq!(classify_status("All phases complete"), StatusCategory::Idle);
    }

    #[test]
    fn test_classify_status_ordinary_unchanged() {
        assert_eq!(classify_status("executing"), StatusCategory::Active);
        assert_eq!(classify_status("blocked"), StatusCategory::Blocked);
        assert_eq!(classify_status("ready to plan"), StatusCategory::Idle);
        assert_eq!(classify_status("shipped"), StatusCategory::Unknown);
        assert_eq!(classify_status("phase complete"), StatusCategory::Complete);
    }

    #[test]
    fn test_classify_status_awaiting_verification_is_idle() {
        // Body wording written by gsd-core fde7d4e80 `nextPhaseWording`.
        assert_eq!(
            classify_status("Phase complete — ready for verification"),
            StatusCategory::Idle
        );
        // The frontmatter `status:` value: gsd-core's `STATUS_EXACT_TOKENS` normalizes the wording
        // above to `verifying`.
        assert_eq!(classify_status("verifying"), StatusCategory::Idle);
        // Upstream's anchored `verifying phase N` form.
        assert_eq!(classify_status("Verifying phase 5"), StatusCategory::Idle);
        // ASCII-hyphen variant passes through the exact-token normalizer verbatim.
        assert_eq!(
            classify_status("Phase complete - ready for verification"),
            StatusCategory::Idle
        );
        // Blocked keeps precedence over awaiting-verification.
        assert_eq!(
            classify_status("blocked — ready for verification"),
            StatusCategory::Blocked
        );
    }

    #[test]
    fn test_classify_status_ready_to_execute_is_idle() {
        assert_eq!(classify_status("Ready to execute"), StatusCategory::Idle);
    }

    fn ws_with_status(status: &str) -> crate::state_reader::workstreams::WorkstreamState {
        crate::state_reader::workstreams::WorkstreamState {
            state: ProjectState {
                status: status.to_string(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn project_with(root: &str, workstreams: &[&str]) -> ProjectState {
        ProjectState {
            status: root.to_string(),
            workstreams: workstreams.iter().map(|s| ws_with_status(s)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn ws_aggregate_sentriq_root_is_complete_but_project_is_active() {
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let state = crate::state_reader::parse_project_state(&planning);
        assert_eq!(classify_status(&state.status), StatusCategory::Complete);
        assert_eq!(project_status_category(&state), StatusCategory::Active);
    }

    #[test]
    fn ws_aggregate_flat_project_equals_classify_status() {
        for status in [
            "executing",
            "blocked",
            "ready to plan",
            "phase_complete",
            "verifying",
            "v1.5.0 milestone complete",
            "shipped",
            "",
        ] {
            let state = project_with(status, &[]);
            assert_eq!(
                project_status_category(&state),
                classify_status(status),
                "flat parity for {status:?}"
            );
        }
    }

    #[test]
    fn ws_aggregate_precedence_table() {
        let cases: Vec<(&str, Vec<&str>, StatusCategory)> = vec![
            ("phase_complete", vec!["shipped"], StatusCategory::Unknown),
            ("executing", vec!["blocked"], StatusCategory::Blocked),
            ("ready to plan", vec!["executing"], StatusCategory::Active),
            ("shipped", vec!["ready to plan"], StatusCategory::Idle),
            (
                "phase_complete",
                vec!["phase_complete", "phase_complete"],
                StatusCategory::Complete,
            ),
            (
                "phase_complete",
                vec!["ready to plan", "executing", "shipped"],
                StatusCategory::Active,
            ),
        ];
        for (root, wss, want) in cases {
            let forward = project_with(root, &wss);
            assert_eq!(project_status_category(&forward), want, "{root} + {wss:?}");
            let mut rev = wss.clone();
            rev.reverse();
            let backward = project_with(root, &rev);
            assert_eq!(
                project_status_category(&backward),
                want,
                "order independent: {root} + {rev:?}"
            );
        }
    }

    #[test]
    fn test_format_phase_display_prefers_current_phase_name() {
        let state = ProjectState {
            current_phase_name: "Live State".to_string(),
            completed_phases: 2,
            total_phases: 4,
            phases: vec![],
            ..Default::default()
        };
        assert_eq!(format_phase_display(&state), "Live State");
    }

    // Re-parses are counted in a per-`App` `u64`, not a static: tests run as threads and would
    // share it.
    // Deliberately no wall-clock assertions (flaky on loaded runners). `#[tokio::test]` is
    // required: the schedulers call `spawn_blocking`.

    const OBS_ALIAS: &str = "proj";
    const OBS_RUN: &str = "2026-07-29T09-00-00Z-a3f9";

    /// One `App` with one project and a live `event_tx`: without a sender `schedule_reparse`
    /// returns early and the count reads zero for the wrong reason.
    fn obs_app(root: &std::path::Path) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        use crate::config::RegisteredProject;

        let mut app = App::new_for_test();
        app.ctx.config.projects.insert(
            OBS_ALIAS.to_string(),
            RegisteredProject {
                path: root.to_path_buf(),
                added: "2026-07-29".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        // Fixture dates age, so a ten-year fold threshold keeps rows out of the Stale fold.
        app.ctx
            .config
            .preferences
            .extra
            .insert("owner".to_owned(), serde_json::json!({"fold_days": 3650}));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        app.ctx.event_tx = Some(tx);
        (app, rx)
    }

    fn rescanned(markers: Vec<(&str, crate::ui::screens::driver_run::LauncherMarker)>) -> Action {
        Action::LauncherMarkersRescanned {
            launcher_markers: markers
                .into_iter()
                .map(|(alias, marker)| (alias.to_string(), marker))
                .collect(),
        }
    }

    /// A marker of `class`, holding the run lock only when it is `Driven`.
    fn marker_of(
        class: crate::ui::screens::driver_run::MarkerClass,
    ) -> crate::ui::screens::driver_run::LauncherMarker {
        crate::ui::screens::driver_run::LauncherMarker {
            class: Some(class),
            any_live: class == crate::ui::screens::driver_run::MarkerClass::Driven,
        }
    }

    /// A legacy `meta-manager/runs/<id>/` write is `Ignored`: no tail, re-parse or dedup entry.
    fn journal_change(root: &std::path::Path) -> Action {
        Action::FileChanged {
            project_path: root.to_path_buf(),
            changed_path: root.join(format!(
                ".planning/meta-manager/runs/{OBS_RUN}/journal.jsonl"
            )),
        }
    }

    fn planning_change(root: &std::path::Path) -> Action {
        Action::FileChanged {
            project_path: root.to_path_buf(),
            changed_path: root.join(".planning/STATE.md"),
        }
    }

    #[tokio::test]
    async fn watch_failed_says_which_project_is_only_checked_now_and_then() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let failed = |path: &std::path::Path| Action::WatchFailed {
            project_path: path.to_path_buf(),
            error: "no space\u{1b}[2J left".to_string(),
        };

        app.update(failed(&dir.path().join("unknown")));
        assert!(app.ctx.status_message.is_none(), "not a registered project");

        app.needs_redraw = false;
        app.update(failed(dir.path()));
        let (text, _) = app.ctx.status_message.clone().expect("a status line");
        assert!(text.contains(OBS_ALIAS), "{text}");
        assert!(text.contains("every 10 seconds"), "{text}");
        assert!(text.contains("no space"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(app.needs_redraw);
    }

    #[tokio::test]
    async fn journal_appends_never_trigger_a_full_reparse() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let (mut app, _rx) = obs_app(root);

        let before = app.ctx.reparse_dispatches;
        for _ in 0..500 {
            app.update(journal_change(root));
        }

        assert_eq!(
            app.ctx.reparse_dispatches,
            before,
            "OBS-06: five hundred journal appends leaked {} full re-parses",
            app.ctx.reparse_dispatches - before
        );
    }

    // Control arm: asserting zero alone would pass with `FileChanged` dropped entirely.
    #[tokio::test]
    async fn a_planning_write_still_triggers_a_reparse() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let (mut app, _rx) = obs_app(root);

        let before = app.ctx.reparse_dispatches;
        app.update(planning_change(root));

        assert_eq!(
            app.ctx.reparse_dispatches,
            before + 1,
            "a planning write must still schedule exactly one re-parse, got {}",
            app.ctx.reparse_dispatches
        );
    }

    #[tokio::test]
    async fn the_driver_route_leaves_the_refresh_dedup_map_untouched() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let (mut app, _rx) = obs_app(root);

        for _ in 0..10 {
            app.update(journal_change(root));
        }
        assert!(
            app.ctx.last_refresh.is_empty(),
            "D-14: the driver route must not touch the 500ms dedup map, or a \
             journal append could suppress a genuine state refresh"
        );

        app.update(planning_change(root));
        assert!(app.ctx.last_refresh.contains_key(OBS_ALIAS));
    }

    #[tokio::test]
    async fn a_marker_rescan_replaces_the_marker_rather_than_merging_it() {
        use crate::ui::screens::driver_run::MarkerClass;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        app.update(rescanned(vec![(
            OBS_ALIAS,
            marker_of(MarkerClass::Crashed),
        )]));
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS].launcher_marker,
            Some(marker_of(MarkerClass::Crashed))
        );

        // A scan expresses a gone run by omitting it; a merge would keep the crashed badge forever.
        app.update(rescanned(Vec::new()));
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS].launcher_marker, None,
            "the scan is authoritative: a marker it no longer returns must be \
             cleared, not merged"
        );
    }

    #[tokio::test]
    async fn an_unchanged_marker_rescan_does_not_request_a_redraw() {
        use crate::ui::screens::driver_run::MarkerClass;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        app.update(rescanned(vec![(OBS_ALIAS, marker_of(MarkerClass::Driven))]));

        // Without the equality guard each 5 s scan would repaint.
        app.needs_redraw = false;
        app.update(rescanned(vec![(OBS_ALIAS, marker_of(MarkerClass::Driven))]));
        assert!(
            !app.needs_redraw,
            "an identical scan result must not request a redraw"
        );

        app.update(rescanned(vec![(
            OBS_ALIAS,
            marker_of(MarkerClass::Crashed),
        )]));
        assert!(
            app.needs_redraw,
            "a run going from driven to crashed must request a redraw, or the guard \
             above is suppressing genuine updates too"
        );
    }

    #[tokio::test]
    async fn a_tick_repaints_only_when_the_driver_tab_is_watching_a_live_launcher_run() {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, DerivedStatus, DriverRunView, RunStatus,
        };

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));
        let frontmatter = parse_driver_frontmatter(include_str!(
            "../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        {
            let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
            cache.launcher_runs = vec![(
                "20261020-a".to_string(),
                Ok(DriverRunView {
                    frontmatter,
                    derived: DerivedStatus::AsWritten(RunStatus::Running),
                }),
            )];
            cache.launcher_listed = true;
        }

        // The dashboard is on top and no tab is selected: an idle tick.
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(
            !app.needs_redraw,
            "an idle tick must not repaint — this is the CPU burn D-21 names"
        );

        // Now a detail view on the Driver tab, over the same live run.
        app.screen_stack
            .push(Box::new(crate::ui::screens::detail::DetailScreen::new(
                OBS_ALIAS.to_string(),
            )));
        app.ctx
            .detail_sub_view_per_project
            .insert(OBS_ALIAS.to_string(), DetailSubView::Driver);

        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(
            app.needs_redraw,
            "the heartbeat age must advance where it can actually be seen"
        );
    }

    fn app_on_the_driver_tab(
        root: &std::path::Path,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let (mut app, rx) = obs_app(root);
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));
        app.screen_stack
            .push(Box::new(crate::ui::screens::detail::DetailScreen::new(
                OBS_ALIAS.to_string(),
            )));
        app.ctx
            .detail_sub_view_per_project
            .insert(OBS_ALIAS.to_string(), DetailSubView::Driver);
        (app, rx)
    }

    /// The rescan gate is visibility, not liveness: a run that just ended is when the list goes
    /// stale.
    #[test]
    fn the_rescan_gate_is_visibility_and_deliberately_not_liveness() {
        use crate::ui::screens::detail::DetailScreen;

        assert!(driver_tab_is_on_top(
            DetailScreen::NAME,
            Some(&DetailSubView::Driver)
        ));
        assert!(!driver_tab_is_on_top(
            "normal",
            Some(&DetailSubView::Driver)
        ));
        assert!(!driver_tab_is_on_top(
            DetailScreen::NAME,
            Some(&DetailSubView::Pipeline)
        ));
        assert!(!driver_tab_is_on_top(DetailScreen::NAME, None));

        // And a tab with NO live run still satisfies it, where the heartbeat
        // gate does not.
        let empty = crate::ui::screens::ProjectViewCache::default();
        assert!(!launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            Some(&DetailSubView::Driver),
            Some(&empty)
        ));
        assert!(driver_tab_is_on_top(
            DetailScreen::NAME,
            Some(&DetailSubView::Driver)
        ));
    }

    /// A frame is wanted every tick only while the Driver tab shows a live run.
    #[test]
    fn the_launcher_heartbeat_gate_truth_table() {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, DerivedStatus, DriverRunView, RunStatus,
        };
        use crate::ui::screens::detail::DetailScreen;
        use crate::ui::screens::ProjectViewCache;

        let cache_with = |derived: DerivedStatus| {
            let frontmatter = parse_driver_frontmatter(include_str!(
                "../tests/fixtures/driverctl/direction/s003-run1b.md"
            ))
            .expect("the spike fixture parses");
            ProjectViewCache {
                launcher_runs: vec![(
                    "20261020-a".to_string(),
                    Ok(DriverRunView {
                        frontmatter,
                        derived,
                    }),
                )],
                launcher_listed: true,
                ..ProjectViewCache::default()
            }
        };
        let live = cache_with(DerivedStatus::AsWritten(RunStatus::Running));
        let starting = cache_with(DerivedStatus::AsWritten(RunStatus::Starting));
        let driver = Some(&DetailSubView::Driver);

        assert!(launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            driver,
            Some(&live)
        ));
        assert!(launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            driver,
            Some(&starting)
        ));
        // Not on the Driver tab, or not on the detail screen.
        assert!(!launcher_heartbeat_redraw_wanted(
            "normal",
            driver,
            Some(&live)
        ));
        assert!(!launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            Some(&DetailSubView::Pipeline),
            Some(&live)
        ));
        assert!(!launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            None,
            Some(&live)
        ));
        // A run that is not live has a frozen age: no frame.
        for derived in [
            DerivedStatus::Crashed {
                written: RunStatus::Running,
            },
            DerivedStatus::NotLaunched,
            DerivedStatus::LivenessUnknown {
                written: RunStatus::Running,
            },
            DerivedStatus::AsWritten(RunStatus::Done),
            DerivedStatus::AsWritten(RunStatus::Parked),
        ] {
            let cache = cache_with(derived.clone());
            assert!(
                !launcher_heartbeat_redraw_wanted(DetailScreen::NAME, driver, Some(&cache)),
                "{derived:?}"
            );
        }
        // No cache or an empty one: nothing to age.
        assert!(!launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            driver,
            None
        ));
        assert!(!launcher_heartbeat_redraw_wanted(
            DetailScreen::NAME,
            driver,
            Some(&ProjectViewCache::default())
        ));
    }

    /// The tick turns the gate into a redraw request, and only for a live selected run.
    #[tokio::test]
    async fn launcher_view_a_tick_redraws_for_a_live_selected_run_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        // `write_items_run` writes a paused run, so a tick draws nothing.
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(!app.needs_redraw, "a paused run has a frozen age");

        // Make the selected row live and tick again.
        let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).expect("the cache");
        if let Ok(view) = &mut cache.launcher_runs[0].1 {
            view.derived = crate::state_reader::driver_frontmatter::DerivedStatus::AsWritten(
                crate::state_reader::driver_frontmatter::RunStatus::Running,
            );
        }
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(app.needs_redraw, "a live run's age advances every tick");
    }

    /// A `SIGKILL` releases the lock without a file event; only the rescan moves the run off
    /// `running`.
    #[tokio::test]
    async fn the_driver_tab_rescans_on_the_existing_twenty_tick_block() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());

        // Nothing fires before the 20th tick.
        for _ in 0..19 {
            app.update(Action::Tick);
        }
        while let Ok(action) = rx.try_recv() {
            assert!(
                !matches!(action, Action::LauncherRunsRefreshed { .. }),
                "the rescan must ride the EXISTING counter — a scan before the \
                 twentieth tick means it got a timer of its own"
            );
        }

        app.update(Action::Tick);
        assert!(
            launcher_listing_reported(&mut rx).await.is_some(),
            "the twentieth tick must re-list the launcher runs while the Driver \
             tab is open"
        );
    }

    /// Drain `rx` until the launcher listing reports back, and return its rows.
    async fn launcher_listing_reported(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
    ) -> Option<Vec<crate::state_reader::driver_frontmatter::DriverRunEntry>> {
        for _ in 0..200 {
            while let Ok(action) = rx.try_recv() {
                if let Action::LauncherRunsRefreshed { launcher_runs, .. } = action {
                    return Some(launcher_runs);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        None
    }

    /// Only the slow tick can turn a SIGKILLed run into `crashed` while the tab is open.
    #[tokio::test]
    async fn launcher_view_the_slow_tick_schedules_the_launcher_refresh() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());

        for _ in 0..19 {
            app.update(Action::Tick);
        }
        while let Ok(action) = rx.try_recv() {
            assert!(
                !matches!(action, Action::LauncherRunsRefreshed { .. }),
                "the launcher refresh must ride the existing 20-tick block"
            );
        }
        app.update(Action::Tick);
        let rows = launcher_listing_reported(&mut rx)
            .await
            .expect("the twentieth tick must re-list the launcher runs");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, LAUNCHER_RUN);
    }

    /// No event channel means a visible refusal.
    #[tokio::test]
    async fn launcher_view_a_refresh_without_an_event_channel_refuses_visibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.event_tx = None;
        app.needs_redraw = false;
        app.ctx.schedule_launcher_refresh(OBS_ALIAS, dir.path());
        let message = app.ctx.error_message.clone().expect("a visible refusal");
        assert!(message.contains(OBS_ALIAS), "{message}");
    }

    fn run_file_change(root: &std::path::Path, file: &str) -> Action {
        Action::FileChanged {
            project_path: root.to_path_buf(),
            changed_path: root
                .join(".planning/meta-manager/drivers")
                .join(LAUNCHER_RUN)
                .join(file),
        }
    }

    /// A launcher run's files refresh the launcher list, never the project.
    #[tokio::test]
    async fn launcher_view_a_driver_run_event_refreshes_without_a_reparse() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());

        app.update(run_file_change(dir.path(), "DIRECTION.md"));

        let rows = launcher_listing_reported(&mut rx)
            .await
            .expect("an event under the run directory must re-list the launcher runs");
        assert_eq!(rows[0].0, LAUNCHER_RUN);
        assert_eq!(app.ctx.reparse_dispatches, 0, "no full project re-parse");
        assert!(
            !app.ctx.last_refresh.contains_key(OBS_ALIAS),
            "the driver route must not share the planning route's 500 ms dedup"
        );
    }

    /// A tab that is not open schedules only the one-project marker scan.
    #[tokio::test]
    async fn launcher_view_a_driver_run_event_with_the_tab_closed_schedules_only_the_marker_scan() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));

        app.update(run_file_change(dir.path(), "LOG.md"));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        while let Ok(action) = rx.try_recv() {
            assert!(
                matches!(action, Action::LauncherMarkerScanned { .. }),
                "the dashboard is on top: only the marker scan may follow, got {action:?}"
            );
        }
        assert_eq!(app.ctx.reparse_dispatches, 0);
    }

    /// `state.json` is rewritten every heartbeat; it must cost no listing or re-parse.
    #[tokio::test]
    async fn launcher_view_a_state_json_event_schedules_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());

        for file in ["state.json", ".DIRECTION.md.fm.abc", "launcher.lock"] {
            app.update(run_file_change(dir.path(), file));
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "an Ignored path schedules no work");
        assert_eq!(app.ctx.reparse_dispatches, 0);
        assert!(app.ctx.last_refresh.is_empty());
    }

    /// Wait for the launcher listing the last event scheduled and feed it to the app,
    /// as the event loop does.
    async fn deliver_launcher_refresh(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
    ) {
        loop {
            match next_action(rx).await {
                Some(
                    action @ (Action::LauncherRunsRefreshed { .. }
                    | Action::LauncherRunRefreshed { .. }),
                ) => {
                    app.update(action);
                    return;
                }
                Some(_) => {}
                None => panic!("the launcher listing never reported"),
            }
        }
    }

    /// A run whose file says `running` reads `crashed` while its lock is free and `running` once
    /// held.
    #[cfg(unix)]
    #[tokio::test]
    async fn launcher_view_a_free_lock_reads_crashed_and_a_held_lock_reads_running() {
        use crate::driver::lock::{acquire_at, run_lock_path};
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, RunStatus, DRIVER_RUNS_REL,
        };

        let dir = tempfile::tempdir().expect("temp dir");
        let run_dir = dir.path().join(DRIVER_RUNS_REL).join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).expect("run dir");
        let mut frontmatter = parse_driver_frontmatter(include_str!(
            "../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        frontmatter.run_id = LAUNCHER_RUN.to_string();
        frontmatter.status = RunStatus::Running;
        frontmatter.status_reason = None;
        frontmatter.launches = 1;
        // Heartbeats are refreshed, as the fixture's stamps are fixed dates.
        crate::ui::screens::driver_run::refresh_heartbeats(&mut frontmatter);
        std::fs::write(
            run_dir.join("DIRECTION.md"),
            format!(
                "{}{}",
                frontmatter.emit(),
                crate::driver_templates::DIRECTION_TEMPLATE
            ),
        )
        .expect("DIRECTION.md");

        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;

        // 1. The lock is free: the file says running, the lock says nobody is.
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("\u{2717} crashed"), "{text}");
        assert!(!text.contains("\u{29EB} running"), "{text}");

        // 2. The lock is held by this test: the same bytes now read running.
        let _lock = acquire_at(&run_lock_path(&run_dir), LAUNCHER_RUN, std::process::id())
            .expect("the test takes the run lock");
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("\u{29EB} running"), "{text}");
        assert!(!text.contains("\u{2717} crashed"), "{text}");
        assert_eq!(app.ctx.reparse_dispatches, 0, "no project re-parse");
    }

    /// Body lists I-01 and I-02; frontmatter records I-01 as parked and I-09 (absent from the body)
    /// as done.
    fn write_items_run(root: &std::path::Path, extra_body: &str) {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, ItemState, ItemStateEntry, ItemStates, RunStatus,
            DRIVER_RUNS_REL,
        };
        let run_dir = root.join(DRIVER_RUNS_REL).join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).expect("run dir");
        let mut frontmatter = parse_driver_frontmatter(include_str!(
            "../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        frontmatter.run_id = LAUNCHER_RUN.to_string();
        frontmatter.status = RunStatus::Paused;
        frontmatter.item_states = ItemStates(vec![
            (
                "I-01".to_string(),
                ItemStateEntry {
                    state: ItemState::Parked,
                    dispatches: 2,
                    outcome: Some("needs a socket path".to_string()),
                },
            ),
            (
                "I-09".to_string(),
                ItemStateEntry {
                    state: ItemState::Done,
                    dispatches: 1,
                    outcome: None,
                },
            ),
        ]);
        let body = format!(
            "\n# Driver direction: x\n\n## Direction\n\n- control: run\n\n## Items\n\n\
             ### I-01 first thing\n\n- hold: false\n\n### I-02 second thing\n\n- hold: false\n{extra_body}"
        );
        std::fs::write(
            run_dir.join("DIRECTION.md"),
            format!("{}{body}", frontmatter.emit()),
        )
        .expect("DIRECTION.md");
    }

    /// Body items and frontmatter states merge into one list; the cursor starts on the parked item;
    /// an edit re-reads only the selected run.
    #[tokio::test]
    async fn launcher_view_items_merge_body_and_frontmatter() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;

        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        let row = |needle: &str| {
            text.lines()
                .find(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("no row contains {needle:?}:\n{text}"))
                .to_string()
        };
        assert!(
            row("I-01 \u{2762} parked").contains("> I-01"),
            "the cursor starts on the parked item:\n{text}"
        );
        assert!(
            row("I-02 \u{2219} unseen").contains("second thing"),
            "{text}"
        );
        let nine = row("I-09 \u{25CD} done");
        assert!(nine.contains("[not in DIRECTION]"), "{nine}");
        assert!(row("I-01 parked").contains("needs a socket path"), "{text}");
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS]
                .launcher_item_cursor
                .as_deref(),
            Some("I-01")
        );

        // The next event names the SELECTED run: one run is re-read, no re-listing.
        write_items_run(dir.path(), "\n### I-03 third thing\n\n- hold: true\n");
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        let refreshed = next_action(&mut rx).await;
        match &refreshed {
            Some(Action::LauncherRunRefreshed { run_id, detail, .. }) => {
                assert_eq!(run_id, LAUNCHER_RUN);
                assert_eq!(detail.as_ref().expect("the run reads").items.len(), 3);
            }
            other => panic!("expected the single-run refresh, got {other:?}"),
        }
        app.update(refreshed.expect("checked above"));
        let text = render_top_screen(&app);
        let three = text
            .lines()
            .find(|l| l.contains("I-03"))
            .expect("the new item");
        assert!(
            three.contains("hold") && three.contains("third thing"),
            "{text}"
        );
        assert_eq!(app.ctx.reparse_dispatches, 0, "no project re-parse");
    }

    /// Only new LOG.md bytes are read; a read whose `from_offset` is not the tail's cursor is
    /// discarded.
    #[tokio::test]
    async fn launcher_log_appends_arrive_once_through_the_refresh_actions() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let log_path = dir
            .path()
            .join(".planning/meta-manager/drivers")
            .join(LAUNCHER_RUN)
            .join("LOG.md");
        let preamble = crate::driver_templates::LOG_TEMPLATE
            .replace(crate::driver_templates::RUN_ID_TOKEN, LAUNCHER_RUN);
        let event = |n: u32| format!("- 2026-10-20T14:02:1{n}Z | I-01 | tick | n={n}\n");
        std::fs::write(&log_path, format!("{preamble}{}{}", event(1), event(2))).unwrap();

        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(run_file_change(dir.path(), "LOG.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let log_lines = |app: &App| app.ctx.view_cache[OBS_ALIAS].launcher_log.ring.len();
        assert_eq!(log_lines(&app), 2, "the preamble is not an event");
        let first_end = app.ctx.view_cache[OBS_ALIAS].launcher_log.cursor.offset;

        // One more event, delivered by the single-run refresh a LOG.md event causes.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log_path)
            .unwrap()
            .write_all(event(3).as_bytes())
            .unwrap();
        app.update(run_file_change(dir.path(), "LOG.md"));
        let refreshed = next_action(&mut rx).await.expect("a single-run refresh");
        let Action::LauncherRunRefreshed {
            log: Some(read), ..
        } = &refreshed
        else {
            panic!("expected the single-run refresh with a log read, got {refreshed:?}");
        };
        assert_eq!(
            read.from_offset, first_end,
            "it started where the tail stood"
        );
        assert_eq!(read.lines.len(), 1, "only the new bytes were read");
        let duplicate = refreshed.clone();
        app.update(refreshed);
        assert_eq!(log_lines(&app), 3);

        // The same read delivered again started at the OLD cursor: discarded.
        app.update(duplicate);
        assert_eq!(log_lines(&app), 3, "no line is shown twice");
    }

    /// A single-run refresh for a run that is not the selected one is dropped, and a
    /// failed read is answered by a re-listing.
    #[tokio::test]
    async fn launcher_view_a_single_run_result_for_another_run_is_not_stored() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let stored = app.ctx.view_cache[OBS_ALIAS]
            .launcher_detail
            .clone()
            .expect("the selected run's detail was stored");

        let mut other = (*stored).clone();
        other.run_id = "20261018-other".to_string();
        let row_before = app.ctx.view_cache[OBS_ALIAS].launcher_runs.len();
        app.update(Action::LauncherRunRefreshed {
            alias: OBS_ALIAS.to_string(),
            run_id: "20261018-other".to_string(),
            detail: Ok(Box::new(other)),
            log: None,
        });
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert_eq!(cache.launcher_runs.len(), row_before);
        assert_eq!(
            cache.launcher_detail.as_deref().map(|d| d.run_id.as_str()),
            Some(LAUNCHER_RUN),
            "a result for another run must not replace the selected run's detail"
        );
        drop(rx);
    }

    /// The gate refuses without an open Driver tab.
    #[tokio::test]
    async fn a_tick_with_no_driver_tab_open_schedules_no_scan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));

        for _ in 0..40 {
            app.update(Action::Tick);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        while let Ok(action) = rx.try_recv() {
            assert!(
                !matches!(action, Action::LauncherRunsRefreshed { .. }),
                "the dashboard is on top; nothing is looking at a run list"
            );
        }
    }

    /// Driver payloads live on `ProjectViewCache`, so that map must be pruned too.
    #[tokio::test]
    async fn pruning_drops_the_view_cache_for_an_unregistered_alias() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        for alias in ["gone", OBS_ALIAS] {
            let cache = app.ctx.view_cache.entry(alias.to_string()).or_default();
            cache.launcher_selected = 2;
            cache.launcher_selected_id = Some("20261019-a".to_string());
            app.ctx.owner_digests.insert(
                alias.to_string(),
                crate::state_reader::owner_items::OwnerDigest::default(),
            );
        }

        app.prune_driver_maps();

        assert!(
            !app.ctx.owner_digests.contains_key("gone"),
            "an unregistered project's owner digest must be pruned with the other \
             alias-keyed maps"
        );
        assert!(app.ctx.owner_digests.contains_key(OBS_ALIAS));

        assert!(
            !app.ctx.view_cache.contains_key("gone"),
            "view state for an unregistered project describes something the user \
             can no longer open"
        );

        // Control arm: a registered alias keeps its cache.
        let kept = app
            .ctx
            .view_cache
            .get(OBS_ALIAS)
            .expect("a registered alias keeps its view cache");
        assert_eq!(kept.launcher_selected, 2);
        assert_eq!(
            kept.launcher_selected_id.as_deref(),
            Some("20261019-a"),
            "the prune must not clear a live cache's contents"
        );
    }

    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).expect("create dir");
        for entry in std::fs::read_dir(from).expect("read dir") {
            let entry = entry.expect("dir entry");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).expect("copy file");
            }
        }
    }

    /// A synthetic fixture project copied under `root`.
    fn copy_owner_fixture(name: &str, root: &std::path::Path) {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/owner")
            .join(name)
            .join(".planning");
        copy_tree(&src, &root.join(".planning"));
    }

    /// Receive until a `ProjectStateLoaded` arrives, hand it to `app`.
    async fn deliver_reparse(app: &mut App, rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let wait = async {
            loop {
                let action = rx.recv().await.expect("the channel stays open");
                if matches!(action, Action::ProjectStateLoaded { .. }) {
                    return action;
                }
            }
        };
        let action = tokio::time::timeout(std::time::Duration::from_secs(10), wait)
            .await
            .expect("a ProjectStateLoaded within 10 s");
        app.update(action);
    }

    /// A watcher refresh puts a fresh digest in the map.
    #[tokio::test]
    async fn a_watcher_refresh_delivers_a_fresh_owner_digest() {
        use crate::ui::screens::owner::{owner_numbers, you_cell_line};
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        copy_owner_fixture("uat-pending", root);
        let (mut app, mut rx) = obs_app(root);

        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        let first = app
            .ctx
            .owner_digests
            .get(OBS_ALIAS)
            .expect("the first refresh delivers a digest")
            .clone();
        assert!(first.test > 0, "the fixture has pending checks");
        let first_cell = you_cell_line(Some(&owner_numbers(&first)), 21);

        let uat = root.join(".planning/phases/01-alpha/01-UAT.md");
        let text = std::fs::read_to_string(&uat).expect("read the UAT file");
        assert!(text.contains("result: pending"));
        std::fs::write(&uat, text.replacen("result: pending", "result: pass", 1))
            .expect("rewrite the UAT file");
        app.ctx.last_refresh.remove(OBS_ALIAS);

        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        let second = app
            .ctx
            .owner_digests
            .get(OBS_ALIAS)
            .expect("the second refresh delivers a digest");
        assert_eq!(second.test, first.test - 1, "one pending check was passed");
        let second_cell = you_cell_line(Some(&owner_numbers(second)), 21);
        assert_ne!(first_cell, second_cell, "the You cell text changes");
    }

    /// A settle's badge steps on the watcher reparse alone, and the tick drops the done line after
    /// its linger.
    #[tokio::test]
    async fn a_reparse_steps_the_pending_settle_and_the_tick_expires_it() {
        use crate::ui::screens::owner_settle::{
            launch_and_track, resolve_draft, Outcome, SettleChoice, SettlePlan,
        };
        use crate::ui::screens::settle_pending::{Stage, LINGER};
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        copy_owner_fixture("uat-pending", root);
        let (mut app, mut rx) = obs_app(root);
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;

        let row = crate::ui::screens::inbox::stop_rows(&app.ctx).remove(0);
        let draft = resolve_draft(&app.ctx, OBS_ALIAS, &row.src.key, None)().expect("a draft");
        let plan = SettlePlan {
            draft,
            choice: SettleChoice {
                outcome: Outcome::WontDo,
                reason: String::new(),
                move_to: None,
            },
        };
        launch_and_track(&mut app.ctx, &plan);
        let done = crate::background::testing::next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));
        assert_eq!(app.ctx.settle_pending.len(), 1);
        assert_eq!(app.ctx.settle_pending.entries()[0].stage, Stage::Launched);

        // GSD records both checks; the watcher's reparse lands.
        let uat = root.join(".planning/phases/01-alpha/01-UAT.md");
        let text = std::fs::read_to_string(&uat).expect("read the UAT file");
        let text = text
            .replacen(
                "result: pending",
                "result: skipped\nreason: Deferred follow-up: will not do.",
                1,
            )
            .replacen(
                "result: [pending]",
                "result: skipped\nreason: Deferred follow-up: will not do.",
                1,
            );
        std::fs::write(&uat, text).expect("rewrite the UAT file");
        app.ctx.last_refresh.remove(OBS_ALIAS);
        app.needs_redraw = false;
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        let done = crate::background::testing::next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));
        assert!(matches!(
            app.ctx.settle_pending.entries()[0].stage,
            Stage::Done { .. }
        ));
        assert!(app.needs_redraw, "the step redraws without a key press");

        // The tick: a done line inside its linger stays, one past it goes.
        app.update(Action::Tick);
        assert_eq!(app.ctx.settle_pending.len(), 1);
        let past = std::time::Instant::now()
            .checked_sub(LINGER + std::time::Duration::from_millis(1))
            .expect("an instant two seconds ago");
        app.ctx.settle_pending.entries_mut()[0].stage = Stage::Done { since: past };
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(app.ctx.settle_pending.is_empty());
        assert!(app.needs_redraw);
    }

    /// Ticks repaint for a pending settle only while the inbox or detail view is on top.
    #[tokio::test]
    async fn the_tick_redraws_a_pending_settle_only_on_its_hosts() {
        use crate::ui::screens::settle_pending::PendingSettle;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .settle_pending
            .insert(PendingSettle::for_alias_test(OBS_ALIAS));
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(!app.needs_redraw, "the dashboard is not a host");
        app.screen_stack
            .push(Box::new(crate::ui::screens::inbox::InboxScreen::new()));
        app.update(Action::Tick);
        assert!(app.needs_redraw, "the inbox repaints its spinner");
        app.needs_redraw = false;
        app.ctx.settle_pending = Default::default();
        app.update(Action::Tick);
        assert!(!app.needs_redraw, "nothing pending, nothing to repaint");
    }

    /// The project-wide state of `alias` as the inbox reads it.
    fn inbox_state(app: &App, alias: &str) -> crate::ui::screens::inbox::DigestState {
        crate::ui::screens::inbox::digest_state(&app.ctx, alias)
    }

    /// A panicked first fill reads `unreadable`; any later digest clears it.
    #[tokio::test]
    async fn a_failed_owner_digest_reads_unreadable_until_one_arrives() {
        use crate::state_reader::owner_items::OwnerDigest;
        use crate::ui::screens::inbox::DigestState;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Loading);

        app.needs_redraw = false;
        app.update(Action::OwnerDigestFailed {
            alias: OBS_ALIAS.to_string(),
        });
        assert!(app.ctx.owner_digest_failed.contains(OBS_ALIAS));
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Unreadable);
        assert!(
            app.needs_redraw,
            "the header changes, so the screen redraws"
        );

        // An unregistered alias never enters the set.
        app.update(Action::OwnerDigestFailed {
            alias: "gone".to_string(),
        });
        assert!(!app.ctx.owner_digest_failed.contains("gone"));

        // A digest from the first fill clears it.
        app.update(Action::OwnerDigestLoaded {
            alias: OBS_ALIAS.to_string(),
            digest: Box::new(OwnerDigest::default()),
        });
        assert!(app.ctx.owner_digest_failed.is_empty());
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Loaded);

        // A failure after a digest is held does not hide the digest.
        app.update(Action::OwnerDigestFailed {
            alias: OBS_ALIAS.to_string(),
        });
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Loaded);
    }

    /// A reparse with `digest: None` marks the project unreadable until one delivers a digest; a
    /// gone folder is unreadable through its presence.
    #[tokio::test]
    async fn a_panicked_reparse_marks_the_project_unreadable() {
        use crate::state_reader::owner_items::OwnerDigest;
        use crate::ui::screens::inbox::DigestState;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let state = crate::state_reader::ProjectState::default();
        app.ctx
            .owner_digests
            .insert(OBS_ALIAS.to_string(), OwnerDigest::default());
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Loaded);

        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(state.clone()),
            digest: None,
        });
        assert!(!app.ctx.owner_digests.contains_key(OBS_ALIAS));
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Unreadable);

        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(state.clone()),
            digest: Some(Box::new(OwnerDigest::default())),
        });
        assert!(app.ctx.owner_digest_failed.is_empty());
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Loaded);

        let mut gone = state;
        gone.presence = crate::state_reader::ProjectPresence::FolderMissing;
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(gone),
            digest: None,
        });
        assert_eq!(inbox_state(&app, OBS_ALIAS), DigestState::Unreadable);
        assert!(
            app.ctx.owner_digest_failed.is_empty(),
            "the presence says it; the set holds only storable aliases"
        );
    }

    /// Removing a project prunes its unreadable mark.
    #[tokio::test]
    async fn unregistering_prunes_the_failed_set() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::OwnerDigestFailed {
            alias: OBS_ALIAS.to_string(),
        });
        assert!(app.ctx.owner_digest_failed.contains(OBS_ALIAS));
        app.ctx.config.projects.remove(OBS_ALIAS);
        app.prune_driver_maps();
        assert!(app.ctx.owner_digest_failed.is_empty());
    }

    /// A temp project with two pending UAT phases (`01-alpha`, `02-beta`).
    fn two_phase_project(root: &std::path::Path) {
        copy_owner_fixture("uat-pending", root);
        let uat = std::fs::read_to_string(root.join(".planning/phases/01-alpha/01-UAT.md"))
            .expect("read the UAT");
        let beta = root.join(".planning/phases/02-beta");
        std::fs::create_dir_all(&beta).expect("create phase dir");
        std::fs::write(beta.join("02-UAT.md"), uat.replace("Phase 01", "Phase 02"))
            .expect("write the second UAT");
        // The reader walks the roadmap's phases: list the second one too.
        let roadmap = root.join(".planning/ROADMAP.md");
        let mut text = std::fs::read_to_string(&roadmap).expect("read the roadmap");
        text = text.replace(
            "### Phase 01: Alpha",
            "- [ ] **Phase 02: Beta** - the second phase of this fixture\n\n### Phase 01: Alpha",
        );
        text.push_str("\n### Phase 02: Beta\n\n**Goal**: a second row\n**Depends on**: Phase 01\n");
        std::fs::write(&roadmap, text).expect("write the roadmap");
    }

    /// Rewrite the UAT of `phase_dir` and let the watcher refresh land.
    async fn refresh_after(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        root: &std::path::Path,
        file: &str,
        edit: impl FnOnce(&str) -> String,
    ) {
        let path = root.join(file);
        let text = std::fs::read_to_string(&path).expect("read the file");
        std::fs::write(&path, edit(&text)).expect("rewrite the file");
        app.ctx.last_refresh.remove(OBS_ALIAS);
        app.update(planning_change(root));
        deliver_reparse(app, rx).await;
    }

    /// The phases of the visible inbox rows, in order.
    fn inbox_phases(app: &App) -> Vec<String> {
        crate::ui::screens::inbox::visible_rows(&app.ctx)
            .iter()
            .map(|row| row.src.group.phase.clone())
            .collect()
    }

    /// Put the inbox cursor on the row of `phase`.
    fn cursor_on(app: &mut App, phase: &str) {
        use crate::ui::screens::inbox::{visible_rows, InboxStop};
        let rows = visible_rows(&app.ctx);
        let at = rows
            .iter()
            .position(|row| row.src.group.phase == phase)
            .expect("a row for the phase");
        app.ctx.inbox_view.cursor = Some(InboxStop::Row(rows[at].key()));
        app.ctx.inbox_view.cursor_index = at;
    }

    /// The phase of the row the cursor resolves to now.
    fn cursor_phase(app: &App) -> Option<String> {
        use crate::ui::screens::inbox::{cursor_pos, stop_rows};
        let rows = stop_rows(&app.ctx);
        cursor_pos(&app.ctx, &rows)
            .and_then(|at| rows.get(at))
            .map(|row| row.src.group.phase.clone())
    }

    /// A passed UAT leaves the inbox on the next refresh; a cursor on it moves to the next row,
    /// else the previous.
    #[tokio::test]
    async fn sc3_a_passed_uat_leaves_the_inbox_and_the_cursor_moves_on() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        two_phase_project(root);
        let (mut app, mut rx) = obs_app(root);
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        assert_eq!(inbox_phases(&app), ["01", "02"], "both phases wait");

        let pass_all = |text: &str| {
            text.replace("result: [pending]", "result: pass")
                .replace("result: pending", "result: pass")
        };
        // The cursor rests on the first row; it passes: the cursor moves to the
        // row that took its place, the next one.
        cursor_on(&mut app, "01");
        refresh_after(
            &mut app,
            &mut rx,
            root,
            ".planning/phases/01-alpha/01-UAT.md",
            pass_all,
        )
        .await;
        let after = inbox_phases(&app);
        assert!(!after.contains(&"01".to_owned()), "{after:?}");
        assert_eq!(cursor_phase(&app).as_deref(), Some("02"));

        // The last row passes: the inbox is empty and there is no cursor.
        refresh_after(
            &mut app,
            &mut rx,
            root,
            ".planning/phases/02-beta/02-UAT.md",
            pass_all,
        )
        .await;
        assert!(inbox_phases(&app).is_empty());
        assert_eq!(cursor_phase(&app), None);
        assert_eq!(app.ctx.inbox_view.cursor, None);
    }

    /// The last of two rows passes and the cursor falls back to the previous.
    #[tokio::test]
    async fn sc3_the_cursor_falls_back_to_the_previous_row_when_the_last_one_passes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        two_phase_project(root);
        let (mut app, mut rx) = obs_app(root);
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        cursor_on(&mut app, "02");
        refresh_after(
            &mut app,
            &mut rx,
            root,
            ".planning/phases/02-beta/02-UAT.md",
            |text| {
                text.replace("result: [pending]", "result: pass")
                    .replace("result: pending", "result: pass")
            },
        )
        .await;
        assert_eq!(inbox_phases(&app), ["01"]);
        assert_eq!(cursor_phase(&app).as_deref(), Some("01"));
    }

    /// A project with two phases that wait for the owner, a plan in each, and two backlog
    /// items, all loaded. The dashboard is on screen.
    async fn row_key_app(
        root: &std::path::Path,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        copy_owner_fixture("stale-fold", root);
        let planning = root.join(".planning");
        let plans = planning.join("phases/01-ledger");
        std::fs::copy(plans.join("01-01-PLAN.md"), plans.join("01-02-PLAN.md")).unwrap();
        let state = "---\nstatus: in_progress\nmilestone: v1.0\n---\n\n# State\n";
        std::fs::write(planning.join("STATE.md"), state).unwrap();
        let mut roadmap = std::fs::read_to_string(planning.join("ROADMAP.md")).unwrap();
        roadmap.push_str("\n## Backlog\n");
        for (number, name) in [("999.1", "one"), ("999.2", "two")] {
            roadmap.push_str(&format!(
                "\n### Phase {number}: {name} (BACKLOG)\n\nThe goal.\n"
            ));
            let folder = planning.join(format!("phases/{number}-{name}"));
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();

        let (mut app, mut rx) = app_on_the_driver_tab(root);
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        app.handle_key(KeyCode::Char('3'), KeyModifiers::NONE);
        update_until(&mut app, &mut rx, |app| backlog_len(app) == 2).await;
        app.handle_key(KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(app.top_screen_name(), "normal");
        (app, rx)
    }

    /// What a row key has led to: the screen over `screens` others, the editor, a copy or a
    /// run.
    fn did(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        screens: usize,
    ) -> Option<String> {
        if app.screen_stack.len() > screens {
            return Some(app.top_screen_name().to_owned());
        }
        if app.pending_editor.take().is_some() {
            return Some("editor".to_owned());
        }
        if app.pending_osc52.take().is_some() {
            return Some("copy".to_owned());
        }
        while let Ok(action) = rx.try_recv() {
            if matches!(action, Action::OneoffRunRequested { .. }) {
                return Some("run".to_owned());
            }
        }
        None
    }

    /// If the cursor moves on or a menu opens before the answer, the answer is dropped and the
    /// status line says so.
    #[tokio::test]
    async fn a_late_answer_of_a_row_key_opens_nothing_and_says_so() {
        use crate::ui::screens::detail::DetailScreen;
        use crate::ui::screens::inbox::{visible_rows, InboxScreen};
        use KeyCode::{Char, Enter, Esc};
        type Open = fn(&mut App);
        let inbox: Open = |app| {
            app.screen_stack.push(Box::new(InboxScreen::new()));
            cursor_on(app, "01");
        };
        let owner: Open = |app| {
            let key = visible_rows(&app.ctx)[0].src.key.clone();
            let screen = DetailScreen::opened_on_owner(OBS_ALIAS.to_owned(), &key, &mut app.ctx);
            assert!(screen.owner_focused());
            app.screen_stack.push(Box::new(screen));
        };
        let plans: Open = |app| {
            let screen = DetailScreen::opened_on(
                OBS_ALIAS.to_owned(),
                DetailSubView::Pipeline,
                &mut app.ctx,
            );
            app.screen_stack.push(Box::new(screen));
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        };
        let backlog: Open = |app| {
            let screen =
                DetailScreen::opened_on(OBS_ALIAS.to_owned(), DetailSubView::Backlog, &mut app.ctx);
            app.screen_stack.push(Box::new(screen));
        };
        let item: Open = |app| {
            let screen =
                DetailScreen::opened_on(OBS_ALIAS.to_owned(), DetailSubView::Backlog, &mut app.ctx);
            app.screen_stack.push(Box::new(screen));
            app.handle_key(Enter, KeyModifiers::NONE);
        };
        // The keys that move away, and those that move away and back.
        type Moves<'a> = (&'a [&'a [KeyCode]], &'a [KeyCode]);
        let row: Moves = (
            &[&[Char('j')], &[Enter], &[Char('?')]],
            &[Char('j'), Char('k')],
        );
        let plain: Moves = (&[&[Char('j')], &[Char('?')]], &[Char('j'), Char('k')]);
        let pane: Moves = (&[&[Esc], &[Char('?')]], &[Esc, Enter]);
        let cases: [(&str, Open, Moves, char, &str, &str); 12] = [
            (
                "inbox",
                inbox,
                row,
                'o',
                "Opening the file",
                "owner_file_view",
            ),
            (
                "inbox",
                inbox,
                row,
                'A',
                "Preparing to acknowledge",
                "ack_confirm",
            ),
            (
                "inbox",
                inbox,
                row,
                'x',
                "Preparing to settle",
                "settle_chooser",
            ),
            ("inbox", inbox, row, 'y', "Copying", "copy"),
            (
                "owner",
                owner,
                row,
                'o',
                "Opening the file",
                "owner_file_view",
            ),
            (
                "owner",
                owner,
                row,
                'A',
                "Preparing to acknowledge",
                "ack_confirm",
            ),
            (
                "owner",
                owner,
                row,
                'x',
                "Preparing to settle",
                "settle_chooser",
            ),
            ("owner", owner, row, 'y', "Copying", "copy"),
            (
                "plans",
                plans,
                plain,
                'e',
                "Looking for the file to edit",
                "editor",
            ),
            (
                "item",
                item,
                pane,
                'e',
                "Looking for the file to edit",
                "editor",
            ),
            ("item", item, pane, 't', "Reading the backlog item", "run"),
            (
                "backlog",
                backlog,
                plain,
                't',
                "Reading the backlog item",
                "run",
            ),
        ];
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = row_key_app(dir.path()).await;
        for (place, open, (leaves, back), key, waiting, does) in cases {
            if key == 't' && !crate::ui::screens::driver_steer::can_steer() {
                continue;
            }
            let away = leaves.iter().map(|keys| (*keys, false));
            for (moves, stays) in away.chain([(&[][..], true), (back, true)]) {
                let case = format!("{place} {key} {moves:?}");
                app.screen_stack.truncate(1);
                app.ctx.inbox_view = Default::default();
                let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
                cache.backlog_selected = 0;
                cache.backlog_expanded = false;
                cache.waves_cursor = None;
                while rx.try_recv().is_ok() {}
                open(&mut app);
                // The Owner block learns its rows from a draw.
                render_top_screen(&app);
                app.ctx.status_message = None;

                press_key(&mut app, Char(key));
                let line = format!("{waiting}...");
                assert_eq!(said(&app), Some(line.as_str()), "{case}");
                for code in moves {
                    press_key(&mut app, *code);
                }
                let screens = app.screen_stack.len();
                while app.ctx.background.waiting().is_some() {
                    let done = crate::background::testing::next_done(&mut rx).await;
                    app.update(Action::BackgroundDone(done));
                }

                let did = did(&mut app, &mut rx, screens);
                let late = format!("{waiting}: you moved on, nothing was done");
                if !stays {
                    assert_eq!(did, None, "{case}");
                    assert_eq!(said(&app), Some(late.as_str()), "{case}");
                    continue;
                }
                assert_ne!(said(&app), Some(late.as_str()), "{case}");
                // The answer looks for gsd-tools on its own thread, where a test cannot
                // give it one.
                if key == 'A' && did.is_none() {
                    let said = said(&app).unwrap_or_default();
                    assert!(said.contains("gsd-tools"), "{case}: {said}");
                    continue;
                }
                assert_eq!(did.as_deref(), Some(does), "{case}: {:?}", said(&app));
            }
        }
    }

    fn press_key(app: &mut App, code: KeyCode) {
        app.update(Action::RawKey(crossterm::event::KeyEvent::new(
            code,
            KeyModifiers::NONE,
        )));
    }

    fn said(app: &App) -> Option<&str> {
        let status = app.ctx.status_message.as_ref();
        status.map(|(text, _)| text.as_str())
    }

    /// A matching `audit_acknowledged` marker removes the file from the inbox; stripping it brings
    /// it back.
    #[tokio::test]
    async fn sc3_an_acknowledged_file_leaves_the_inbox() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        copy_owner_fixture("uat-ack-match", root);
        let uat = root.join(".planning/phases/01-alpha/01-UAT.md");
        let acknowledged = std::fs::read_to_string(&uat).expect("read the UAT");
        // The same file without its marker: the owner has not acknowledged it.
        let bare: String = {
            let mut skip = false;
            acknowledged
                .lines()
                .filter(|line| {
                    if line.starts_with("audit_acknowledged:") {
                        skip = true;
                        return false;
                    }
                    if skip && line.starts_with("  ") {
                        return false;
                    }
                    skip = false;
                    true
                })
                .collect::<Vec<_>>()
                .join("\n")
                + "\n"
        };
        std::fs::write(&uat, &bare).expect("strip the marker");
        let (mut app, mut rx) = obs_app(root);
        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        assert_eq!(inbox_phases(&app), ["01"], "unacknowledged work is listed");
        cursor_on(&mut app, "01");

        // A `/gsd-audit-uat` acknowledgement removes the row.
        refresh_after(
            &mut app,
            &mut rx,
            root,
            ".planning/phases/01-alpha/01-UAT.md",
            |_| acknowledged.clone(),
        )
        .await;
        assert!(inbox_phases(&app).is_empty(), "{:?}", inbox_phases(&app));
        assert_eq!(cursor_phase(&app), None);

        // Without the marker it is back, and the cursor can rest on it again.
        refresh_after(
            &mut app,
            &mut rx,
            root,
            ".planning/phases/01-alpha/01-UAT.md",
            |_| bare.clone(),
        )
        .await;
        assert_eq!(inbox_phases(&app), ["01"]);
    }

    /// A write the 500 ms dedup drops is re-parsed by the first tick after the window.
    #[tokio::test]
    async fn a_write_inside_the_reparse_window_is_reparsed_on_a_later_tick() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        copy_owner_fixture("uat-pending", root);
        let (mut app, mut rx) = obs_app(root);

        app.update(planning_change(root));
        deliver_reparse(&mut app, &mut rx).await;
        let first = app.ctx.owner_digests[OBS_ALIAS].test;
        let dispatched = app.ctx.reparse_dispatches;

        let uat = root.join(".planning/phases/01-alpha/01-UAT.md");
        let text = std::fs::read_to_string(&uat).expect("read the UAT file");
        std::fs::write(&uat, text.replacen("result: pending", "result: pass", 1))
            .expect("rewrite the UAT file");
        // The previous re-parse just started: this write is inside its window.
        app.ctx
            .last_refresh
            .insert(OBS_ALIAS.to_string(), std::time::Instant::now());
        app.update(planning_change(root));
        assert_eq!(app.ctx.reparse_dispatches, dispatched, "the dedup holds");
        assert!(app.reparse_pending.contains(OBS_ALIAS), "but remembers");
        app.update(Action::Tick);
        assert_eq!(
            app.ctx.reparse_dispatches, dispatched,
            "not before the window has passed"
        );

        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_millis(600))
            .expect("an instant 600 ms ago");
        app.ctx.last_refresh.insert(OBS_ALIAS.to_string(), past);
        app.update(Action::Tick);
        assert_eq!(
            app.ctx.reparse_dispatches,
            dispatched + 1,
            "the trailing edge"
        );
        assert!(app.reparse_pending.is_empty());
        deliver_reparse(&mut app, &mut rx).await;
        assert_eq!(
            app.ctx.owner_digests[OBS_ALIAS].test,
            first - 1,
            "the dropped write reached the digest"
        );

        app.update(Action::Tick);
        assert_eq!(
            app.ctx.reparse_dispatches,
            dispatched + 1,
            "one trailing re-parse, not one per tick"
        );
    }

    /// Ages are counted at read time, so only digests with ages are re-parsed, once per UTC hour.
    #[tokio::test]
    async fn the_owner_age_sweep_re_parses_aged_digests_once_an_hour() {
        use crate::config::RegisteredProject;
        use crate::state_reader::owner_items::{Hidden, OwnerDigest};
        use chrono::TimeZone;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.config.projects.insert(
            "clean".to_string(),
            RegisteredProject {
                path: dir.path().join("clean"),
                added: "2026-07-29".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        app.ctx.owner_digests.insert(
            OBS_ALIAS.to_string(),
            OwnerDigest {
                hidden: Hidden {
                    todos: 2,
                    todos_oldest_days: Some(3),
                    ..Hidden::default()
                },
                ..OwnerDigest::default()
            },
        );
        app.ctx
            .owner_digests
            .insert("clean".to_string(), OwnerDigest::default());

        let t0 = chrono::Utc
            .with_ymd_and_hms(2026, 11, 14, 9, 5, 0)
            .single()
            .expect("a valid instant");
        let before = app.ctx.reparse_dispatches;
        app.sweep_owner_ages(t0);
        assert_eq!(
            app.ctx.reparse_dispatches, before,
            "the first sweep records"
        );
        app.sweep_owner_ages(t0 + chrono::Duration::minutes(50));
        assert_eq!(app.ctx.reparse_dispatches, before, "same hour");
        app.sweep_owner_ages(t0 + chrono::Duration::minutes(60));
        assert_eq!(
            app.ctx.reparse_dispatches,
            before + 1,
            "the next hour re-parses the aged project only"
        );
        assert!(app.ctx.last_refresh.contains_key(OBS_ALIAS));
        assert!(!app.ctx.last_refresh.contains_key("clean"));
        app.sweep_owner_ages(t0 + chrono::Duration::minutes(70));
        assert_eq!(app.ctx.reparse_dispatches, before + 1, "once per hour");
    }

    /// A digest-only change never posts `Updated:`.
    #[tokio::test]
    async fn a_digest_only_change_redraws_without_an_updated_message() {
        use crate::state_reader::owner_items::OwnerDigest;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let state = crate::state_reader::ProjectState::default();
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), state.clone());
        app.ctx
            .owner_digests
            .insert(OBS_ALIAS.to_string(), OwnerDigest::default());
        app.needs_redraw = false;
        app.ctx.status_message = None;

        let changed = OwnerDigest {
            test: 3,
            ..OwnerDigest::default()
        };
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(state.clone()),
            digest: Some(Box::new(changed.clone())),
        });
        assert_eq!(app.ctx.owner_digests[OBS_ALIAS], changed);
        assert!(app.needs_redraw, "a digest change redraws");
        assert!(
            app.ctx.status_message.is_none(),
            "a digest-only change must not post an Updated message"
        );

        let mut moved = state;
        moved.paused = true;
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(moved),
            digest: Some(Box::new(changed)),
        });
        let message = app.ctx.status_message.as_ref().map(|(m, _)| m.as_str());
        assert_eq!(message, Some("Updated: proj"));
    }

    /// New owner work moves the project up without an `Updated:` message.
    #[tokio::test]
    async fn a_digest_only_change_re_sorts_under_attention_first() {
        use crate::config::RegisteredProject;
        use crate::state_reader::owner_items::OwnerDigest;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.config.projects.insert(
            "alpha".to_string(),
            RegisteredProject {
                path: dir.path().to_path_buf(),
                added: "2026-07-29".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        let state = crate::state_reader::ProjectState::default();
        for alias in ["alpha", OBS_ALIAS] {
            app.ctx
                .project_states
                .insert(alias.to_string(), state.clone());
            app.ctx
                .owner_digests
                .insert(alias.to_string(), OwnerDigest::default());
        }
        app.ctx.sort_mode = crate::ui::screens::SortMode::AttentionFirst;
        app.ctx.recompute_filtered_aliases();
        assert_eq!(app.ctx.filtered_aliases, ["alpha", OBS_ALIAS]);
        app.ctx.status_message = None;

        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(state),
            digest: Some(Box::new(OwnerDigest {
                test: 1,
                ..OwnerDigest::default()
            })),
        });
        assert_eq!(
            app.ctx.filtered_aliases,
            [OBS_ALIAS, "alpha"],
            "the digest alone moved the project to the owner-work rank"
        );
        assert!(
            app.ctx.status_message.is_none(),
            "no Updated: message for a digest-only change"
        );
    }

    /// The digest-only first fill arrives without a re-parse and without a message.
    #[tokio::test]
    async fn a_first_fill_digest_arrives_without_a_reparse() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        copy_owner_fixture("uat-pending", root);
        let (mut app, mut rx) = obs_app(root);
        app.ctx.project_states.insert(
            OBS_ALIAS.to_string(),
            state_reader::parse_project_state(&root.join(".planning")),
        );

        let before = app.ctx.reparse_dispatches;
        app.ctx.schedule_owner_digest(OBS_ALIAS, root);
        assert_eq!(
            app.ctx.reparse_dispatches, before,
            "no re-parse is scheduled"
        );

        let action = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("an OwnerDigestLoaded within 10 s")
            .expect("the channel stays open");
        assert!(matches!(action, Action::OwnerDigestLoaded { .. }));
        app.update(action);

        assert!(app.ctx.owner_digests[OBS_ALIAS].test > 0);
        assert!(app.ctx.status_message.is_none());
        assert_eq!(app.ctx.reparse_dispatches, before);
    }

    /// The subjects on the Git tab.
    fn git_subjects(app: &App) -> Vec<String> {
        let entries = &app.ctx.view_cache[OBS_ALIAS].git_entries;
        entries
            .iter()
            .map(|entry| entry.message.shown().to_string())
            .collect()
    }

    /// A log of commits whose hash and subject are the same word.
    fn git_log_of(commits: &[&str]) -> Vec<crate::state_reader::git_ops::GitLogEntry> {
        let field = |text: &str| crate::text::Untrusted::from_untrusted_source(text.to_string());
        let entry = |commit: &&str| crate::state_reader::git_ops::GitLogEntry {
            hash: field(commit),
            date: field("2026-12-25"),
            author: field("Human"),
            co_authors: None,
            graph: String::new(),
            message: field(commit),
        };
        commits.iter().map(entry).collect()
    }

    #[tokio::test]
    async fn coming_back_to_the_git_tab_reads_the_log_again() {
        use crate::state_reader::git_ops::{git_ok, repo_with_commit};
        let Some(repo) = repo_with_commit() else {
            return;
        };
        let (mut app, mut rx) = app_on_the_driver_tab(repo.path());
        let press = |app: &mut App, key| app.handle_key(KeyCode::Char(key), KeyModifiers::NONE);
        press(&mut app, '4');
        update_until(&mut app, &mut rx, |app| git_subjects(app).len() == 1).await;
        let first = git_subjects(&app);

        press(&mut app, '3');
        let commit = ["commit", "--allow-empty", "-m", "made meanwhile"];
        assert!(git_ok(repo.path(), &commit));
        press(&mut app, '4');
        assert_eq!(git_subjects(&app), first, "the old rows stay until then");
        update_until(&mut app, &mut rx, |app| git_subjects(app).len() == 2).await;
        assert_eq!(git_subjects(&app)[0], "made meanwhile");
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert_eq!(cache.git_selected, 1, "the cursor stays on its commit");
    }

    #[tokio::test]
    async fn an_answer_for_the_other_filter_is_dropped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
        cache.git_planning_only = true;
        cache.loading_git = true;
        let answer = |commits: &[&str], planning_only| Action::GitLogLoaded {
            alias: OBS_ALIAS.to_string(),
            root: Default::default(),
            log: Ok(git_log_of(commits)),
            planning_only,
        };

        app.update(answer(&["a", "b"], false));
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert!(cache.git_planning_only, "the filter stays");
        assert!(cache.loading_git, "the wanted answer is still coming");
        assert!(cache.git_entries.is_empty());

        app.update(answer(&["b"], true));
        assert_eq!(git_subjects(&app), ["b"]);
        assert!(!app.ctx.view_cache[OBS_ALIAS].loading_git);
        // The first one again, late: the same.
        app.update(answer(&["a", "b"], false));
        assert_eq!(git_subjects(&app), ["b"]);
        assert!(app.ctx.view_cache[OBS_ALIAS].git_planning_only);
    }

    #[tokio::test]
    async fn a_failed_reload_keeps_the_rows_and_says_why() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
        let reason = crate::text::Untrusted::from_untrusted_source("fatal: broken".to_string());
        for log in [Ok(git_log_of(&["a", "b"])), Err(reason)] {
            app.update(Action::GitLogLoaded {
                alias: OBS_ALIAS.to_string(),
                root: Default::default(),
                log,
                planning_only: false,
            });
        }
        assert_eq!(git_subjects(&app), ["a", "b"]);
        assert!(app.ctx.view_cache[OBS_ALIAS].git_error.is_some());
    }

    #[tokio::test]
    async fn a_failed_git_log_keeps_its_reason_until_a_load_succeeds() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
        cache.loading_git = true;

        let reason = crate::text::Untrusted::from_untrusted_source("fatal: broken".to_string());
        app.update(Action::GitLogLoaded {
            alias: OBS_ALIAS.to_string(),
            root: Default::default(),
            log: Err(reason),
            planning_only: false,
        });
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert!(!cache.loading_git);
        let shown = cache.git_error.as_ref().map(|e| e.shown().to_string());
        assert_eq!(shown.as_deref(), Some("fatal: broken"));

        app.update(Action::GitLogLoaded {
            alias: OBS_ALIAS.to_string(),
            root: Default::default(),
            log: Ok(Vec::new()),
            planning_only: false,
        });
        assert!(app.ctx.view_cache[OBS_ALIAS].git_error.is_none());
    }

    /// The gitignore probe never creates a cache for an alias without one.
    #[tokio::test]
    async fn a_planning_gitignore_answer_lands_in_its_alias_cache() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .view_cache
            .insert(OBS_ALIAS.to_string(), Default::default());
        app.needs_redraw = false;
        app.update(Action::PlanningGitignoreProbed {
            alias: OBS_ALIAS.to_string(),
            ignored: true,
        });
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS].defaults_planning_gitignored,
            Some(true)
        );
        assert!(app.needs_redraw);

        app.update(Action::PlanningGitignoreProbed {
            alias: "no-such-alias".to_string(),
            ignored: true,
        });
        assert!(!app.ctx.view_cache.contains_key("no-such-alias"));
    }

    /// A reparse digest is always newer than a first-fill one.
    #[tokio::test]
    async fn a_first_fill_never_replaces_a_reparse_digest() {
        use crate::state_reader::owner_items::OwnerDigest;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let d1 = OwnerDigest {
            test: 1,
            ..OwnerDigest::default()
        };
        let d2 = OwnerDigest {
            test: 2,
            ..OwnerDigest::default()
        };
        app.ctx
            .owner_digests
            .insert(OBS_ALIAS.to_string(), d1.clone());
        app.update(Action::OwnerDigestLoaded {
            alias: OBS_ALIAS.to_string(),
            digest: Box::new(d2),
        });
        assert_eq!(app.ctx.owner_digests[OBS_ALIAS], d1);
    }

    /// A gone project holds no digest, so its `You` cell stays empty rather than clean, with no
    /// rank or count.
    #[tokio::test]
    async fn a_project_without_planning_holds_no_owner_digest() {
        use crate::state_reader::owner_items::OwnerDigest;
        use crate::ui::screens::owner::{owner_numbers, owner_totals, you_cell_line};
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let present = ProjectState::default();
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(present),
            digest: Some(Box::new(OwnerDigest {
                test: 2,
                ..OwnerDigest::default()
            })),
        });
        assert_eq!(app.ctx.owner_digests[OBS_ALIAS].test, 2, "the control arm");

        for presence in [ProjectPresence::NoPlanning, ProjectPresence::FolderMissing] {
            app.needs_redraw = false;
            app.update(Action::ProjectStateLoaded {
                alias: OBS_ALIAS.to_string(),
                state: Box::new(ProjectState {
                    presence,
                    ..ProjectState::default()
                }),
                digest: Some(Box::new(OwnerDigest::default())),
            });
            assert!(
                !app.ctx.owner_digests.contains_key(OBS_ALIAS),
                "{presence:?}: the reader's empty digest must not be stored"
            );
            app.update(Action::OwnerDigestLoaded {
                alias: OBS_ALIAS.to_string(),
                digest: Box::new(OwnerDigest::default()),
            });
            assert!(
                !app.ctx.owner_digests.contains_key(OBS_ALIAS),
                "{presence:?}: nor a first fill"
            );
            let cell = you_cell_line(
                app.ctx
                    .owner_digests
                    .get(OBS_ALIAS)
                    .map(owner_numbers)
                    .as_ref(),
                21,
            );
            assert!(
                !cell.spans.iter().any(|s| s.content.contains('\u{b7}')),
                "{presence:?}: an absent value, never the clean dot"
            );
            app.ctx.recompute_filtered_aliases();
            assert_eq!(app.ctx.filtered_aliases, [OBS_ALIAS]);
            let totals = owner_totals(app.ctx.summary_owner_rows());
            assert_eq!(
                (totals.visible, totals.pending),
                (0, 0),
                "{presence:?}: neither a clean row nor one loading forever"
            );
        }
    }

    /// A reader panic still delivers the state, with no digest (unknown, not clean).
    #[tokio::test]
    async fn an_owner_reader_panic_still_delivers_the_project_state() {
        use crate::state_reader::owner_items::OwnerDigest;
        let caught = AppContext::guarded_owner_digest(OBS_ALIAS, || {
            panic!("a synthetic reader panic");
        });
        assert_eq!(caught, None, "the panic is caught, not propagated");
        let read = AppContext::guarded_owner_digest(OBS_ALIAS, || OwnerDigest {
            test: 1,
            ..OwnerDigest::default()
        });
        assert_eq!(read.map(|d| d.test), Some(1), "the control arm");

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(ProjectState::default()),
            digest: Some(Box::new(OwnerDigest {
                test: 2,
                ..OwnerDigest::default()
            })),
        });
        assert!(app.ctx.owner_digests.contains_key(OBS_ALIAS));
        app.needs_redraw = false;

        let moved = ProjectState {
            paused: true,
            ..ProjectState::default()
        };
        app.update(Action::ProjectStateLoaded {
            alias: OBS_ALIAS.to_string(),
            state: Box::new(moved),
            digest: caught.map(Box::new),
        });
        assert!(
            app.ctx.project_states[OBS_ALIAS].paused,
            "the parsed state lands although the reader panicked"
        );
        assert!(
            !app.ctx.owner_digests.contains_key(OBS_ALIAS),
            "unknown numbers: no digest, never the previous moment"
        );
        assert!(app.needs_redraw);
    }

    #[tokio::test]
    async fn a_first_fill_for_an_unregistered_alias_is_dropped() {
        use crate::state_reader::owner_items::OwnerDigest;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::OwnerDigestLoaded {
            alias: "gone".to_string(),
            digest: Box::new(OwnerDigest::default()),
        });
        assert!(!app.ctx.owner_digests.contains_key("gone"));
        app.update(Action::OwnerDigestLoaded {
            alias: OBS_ALIAS.to_string(),
            digest: Box::new(OwnerDigest::default()),
        });
        assert!(
            app.ctx.owner_digests.contains_key(OBS_ALIAS),
            "the control arm: a registered alias is filled"
        );
    }

    /// An unreadable launcher run row: enough to be listed, no file needed.
    fn launcher_entry(id: &str) -> crate::state_reader::driver_frontmatter::DriverRunEntry {
        (
            id.to_string(),
            Err(
                crate::state_reader::driver_frontmatter::FrontmatterError::Io {
                    detail: "x".to_string(),
                },
            ),
        )
    }

    fn launcher_refreshed(ids: &[&str]) -> Action {
        Action::LauncherRunsRefreshed {
            alias: OBS_ALIAS.to_string(),
            launcher_runs: ids.iter().map(|id| launcher_entry(id)).collect(),
            detail: None,
            log: None,
        }
    }

    #[tokio::test]
    async fn a_run_list_result_replaces_the_launcher_runs_never_merges() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        app.update(launcher_refreshed(&["20261019-a", "20261018-b"]));
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].launcher_runs.len(), 2);
        assert!(
            app.ctx.view_cache[OBS_ALIAS].launcher_listed,
            "the first listing must clear the Loading state"
        );
        app.update(launcher_refreshed(&["20261019-a"]));
        let ids: Vec<&str> = app.ctx.view_cache[OBS_ALIAS]
            .launcher_runs
            .iter()
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(ids, ["20261019-a"], "a run gone from disk must disappear");
    }

    /// Selection is pinned to the run id: a newer run landing above the selected
    /// one must not move the selection onto a different run.
    #[tokio::test]
    async fn launcher_view_a_newer_run_above_the_selection_keeps_the_same_run_selected() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(launcher_refreshed(&["20261019-a", "20261018-b"]));
        {
            let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
            cache.launcher_selected = 1;
            cache.launcher_selected_id = Some("20261018-b".to_string());
        }

        app.update(launcher_refreshed(&[
            "20261020-new",
            "20261019-a",
            "20261018-b",
        ]));
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert_eq!(cache.launcher_selected, 2, "still on 20261018-b");
        assert_eq!(cache.launcher_selected_id.as_deref(), Some("20261018-b"));

        // The selected run vanishing clamps the index into range and re-pins.
        app.update(launcher_refreshed(&["20261020-new"]));
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert_eq!(cache.launcher_selected, 0);
        assert_eq!(cache.launcher_selected_id.as_deref(), Some("20261020-new"));
    }

    const LAUNCHER_RUN: &str = "20261019-0042-abcd";

    /// An empty run dir: the lock reads free and `stop_run` reports `NotRunning` without touching
    /// systemd.
    fn launcher_project(root: &std::path::Path) {
        std::fs::create_dir_all(
            root.join(".planning/meta-manager/drivers")
                .join(LAUNCHER_RUN),
        )
        .expect("run dir");
    }

    async fn next_action(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Option<Action> {
        tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .ok()
            .flatten()
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_stop_requested_runs_the_shared_stop_and_reports_through_launcher_stopped() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = obs_app(dir.path());

        app.update(Action::LauncherStopRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
        });

        let Some(Action::LauncherStopped {
            alias,
            run_id,
            report,
        }) = next_action(&mut rx).await
        else {
            panic!("the stop must report through LauncherStopped");
        };
        assert_eq!((alias.as_str(), run_id.as_str()), (OBS_ALIAS, LAUNCHER_RUN));
        assert_eq!(report, "the run is not running");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_stop_of_a_run_that_is_not_there_reports_the_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = obs_app(dir.path());

        app.update(Action::LauncherStopRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: "20261019-missing".to_string(),
        });

        let Some(Action::LauncherStopped { report, .. }) = next_action(&mut rx).await else {
            panic!("a failed stop is still reported");
        };
        assert!(report.starts_with("invalid run: "), "{report}");
    }

    #[tokio::test]
    async fn launcher_stop_requested_for_an_unregistered_alias_refuses_visibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        app.needs_redraw = false;

        app.update(Action::LauncherStopRequested {
            alias: "nobody".to_string(),
            run_id: LAUNCHER_RUN.to_string(),
        });

        let message = app.ctx.error_message.clone().expect("a visible refusal");
        assert!(message.contains("nobody"), "{message}");
        assert!(app.needs_redraw);
        assert!(rx.try_recv().is_err(), "nothing is dispatched");
    }

    #[tokio::test]
    async fn launcher_stop_requested_without_an_event_channel_refuses_visibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx.event_tx = None;

        app.update(Action::LauncherStopRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
        });

        let message = app.ctx.error_message.clone().expect("a visible refusal");
        assert!(message.contains("event channel"), "{message}");
    }

    #[tokio::test]
    async fn launcher_stop_does_nothing_where_the_driver_tab_does_not_exist() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.experimental = false;

        app.update(Action::LauncherStopRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
        });

        assert!(app.ctx.error_message.is_none());
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "no stop was started");
    }

    #[tokio::test]
    async fn launcher_stop_stopped_sets_the_status_line_and_relists_the_launcher_runs() {
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = obs_app(dir.path());
        app.needs_redraw = false;

        app.update(Action::LauncherStopped {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            report: "stopped the launcher (pid 7); the run is now stopped".to_string(),
        });

        let (text, _) = app.ctx.status_message.clone().expect("status line");
        assert_eq!(
            text,
            format!("{OBS_ALIAS}: stopped the launcher (pid 7); the run is now stopped")
        );
        assert!(app.needs_redraw);

        // The listing follows, as the stop changed the derived status.
        let mut launcher = None;
        while launcher.is_none() {
            match next_action(&mut rx).await {
                Some(Action::LauncherRunsRefreshed {
                    alias,
                    launcher_runs,
                    ..
                }) => launcher = Some((alias, launcher_runs)),
                Some(_) => {}
                None => panic!("a re-list of the launcher runs must follow"),
            }
        }
        let (alias, launcher_runs) = launcher.unwrap();
        assert_eq!(alias, OBS_ALIAS);
        assert_eq!(launcher_runs.len(), 1);
        assert_eq!(launcher_runs[0].0, LAUNCHER_RUN);
    }

    /// The acknowledge answer sets the escaped status line and clears only its `(alias, file)`.
    #[test]
    fn owner_acknowledged_sets_the_status_and_clears_busy() {
        let mut app = App::new_for_test();
        app.ctx
            .owner_ack_busy
            .insert(("p".to_string(), "03-UAT.md".to_string()));
        app.ctx
            .owner_ack_busy
            .insert(("p".to_string(), "04-UAT.md".to_string()));
        app.needs_redraw = false;
        app.update(Action::OwnerAcknowledged {
            alias: "p".to_string(),
            file: "03-UAT.md".to_string(),
            outcome: "Acknowledge failed: bad\u{1b}[2J line".to_string(),
        });
        let (text, _) = app.ctx.status_message.clone().expect("status line");
        assert!(text.starts_with("Acknowledge failed: bad"), "{text:?}");
        let stamp = app.ctx.status_message.as_ref().expect("status line").1;
        assert!(
            stamp > std::time::Instant::now() + std::time::Duration::from_secs(5),
            "the outcome outlives the usual 3 s"
        );
        app.update(Action::Tick);
        assert!(app.ctx.status_message.is_some(), "a tick keeps it");
        assert!(!text.chars().any(char::is_control), "{text:?}");
        assert!(app.needs_redraw);
        assert_eq!(
            app.ctx.owner_ack_busy.iter().collect::<Vec<_>>(),
            [&("p".to_string(), "04-UAT.md".to_string())],
            "only the answered file leaves the busy set"
        );
    }

    #[test]
    fn a_failed_create_project_result_stays_readable_on_the_dashboard() {
        let mut app = App::new_for_test();
        app.ctx.input_buffer = "typed meanwhile".to_string();
        app.update(Action::CreateProjectResult {
            alias: registry::Alias::new("demo").unwrap(),
            path: PathBuf::from("/tmp/demo"),
            selected: None,
            success: false,
            error: Some("Pre-create hook failed: exit status: 3: exit 3".to_string()),
        });
        let line = "Could not create \"demo\": Pre-create hook failed: exit status: 3: exit 3";
        assert!(render_top_screen(&app).contains(line));

        // As if more than the usual 3 s had passed.
        let (_, stamp) = app.ctx.status_message.as_mut().expect("status line");
        *stamp -= std::time::Duration::from_millis(3100);
        app.update(Action::Tick);
        assert!(render_top_screen(&app).contains(line));
        assert_eq!(app.ctx.input_buffer, "typed meanwhile");
    }

    /// `WriteOsc52` is held for the main loop and asks for a redraw so the frame precedes it.
    #[test]
    fn a_write_osc52_action_is_held_for_the_main_loop() {
        let mut app = App::new_for_test();
        app.needs_redraw = false;
        assert!(app.pending_osc52.is_none());
        let sequence = crate::clipboard::osc52("a\nb\n");
        app.process_screen_action(ScreenAction::WriteOsc52(sequence.clone()));
        assert_eq!(app.pending_osc52.as_deref(), Some(sequence.as_str()));
        assert!(app.needs_redraw);
        assert_eq!(app.pending_osc52.take(), Some(sequence));
        assert!(app.pending_osc52.is_none());
    }

    #[test]
    fn clipboard_copied_sets_the_status() {
        let mut app = App::new_for_test();
        app.needs_redraw = false;
        app.update(Action::ClipboardCopied {
            outcome: "Copied 7 lines via wl-copy".to_string(),
        });
        let (text, _) = app.ctx.status_message.clone().expect("status line");
        assert_eq!(text, "Copied 7 lines via wl-copy");
        assert!(app.needs_redraw);
        app.update(Action::ClipboardCopied {
            outcome: "Copy failed: x\u{1b}[2J".to_string(),
        });
        let (text, _) = app.ctx.status_message.clone().expect("status line");
        assert!(text.starts_with("Copy failed: x"), "{text:?}");
        assert!(!text.chars().any(char::is_control), "{text:?}");
    }

    #[test]
    fn launcher_stop_stopped_strips_terminal_controls_from_the_report() {
        let mut app = App::new_for_test();
        app.update(Action::LauncherStopped {
            alias: "p".to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            report: "bad\u{1b}[2Jreport".to_string(),
        });
        let (text, _) = app.ctx.status_message.clone().expect("status line");
        assert!(!text.chars().any(char::is_control), "{text:?}");
    }

    #[tokio::test]
    async fn launcher_stop_a_shorter_launcher_list_clamps_the_highlight() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .view_cache
            .entry(OBS_ALIAS.to_string())
            .or_default()
            .launcher_selected = 5;

        app.update(launcher_refreshed(&["20261019-a"]));
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].launcher_selected, 0);

        app.update(launcher_refreshed(&[]));
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].launcher_selected, 0);
    }

    /// The Driver sub-view round-trips through both `detail.rs` mappings.
    #[test]
    fn the_driver_sub_view_is_the_last_tab_index_in_both_directions() {
        use crate::ui::screens::detail::{sub_view_from_index, tab_index};

        // The literal is the point: key map and tab bar assume index 8.
        assert_eq!(tab_index(&DetailSubView::Driver), 8);
        assert_eq!(sub_view_from_index(8, true), DetailSubView::Driver);
        // An out-of-range index lands on the Roadmap tab.
        assert_eq!(sub_view_from_index(9, true), DetailSubView::RoadmapViz);
    }

    /// Removal prunes the driver maps at once.
    #[tokio::test]
    async fn removing_a_project_interactively_clears_its_per_alias_maps() {
        use crate::ui::screens::delete_confirm::DeleteConfirmScreen;
        use crate::ui::screens::Screen;
        use crossterm::event::{KeyCode, KeyModifiers};

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        // The removal re-reads `config.json`, so it must exist or removal returns before cleanup.
        app.ctx.config_path = dir.path().join("config.json");
        crate::config::save_config(&app.ctx.config, &app.ctx.config_path).unwrap();

        app.ctx
            .last_refresh
            .insert(OBS_ALIAS.to_string(), std::time::Instant::now());

        let mut screen = DeleteConfirmScreen::new(OBS_ALIAS.to_string());
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut app.ctx);
        assert!(app.ctx.config.projects.contains_key(OBS_ALIAS));
        let done = crate::background::testing::next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));

        assert!(
            !app.ctx.config.projects.contains_key(OBS_ALIAS),
            "the removal itself must have happened, or the rest is vacuous"
        );
        assert!(
            app.ctx.error_message.is_none(),
            "unexpected failure: {:?}",
            app.ctx.error_message
        );
        assert!(
            !app.ctx.last_refresh.contains_key(OBS_ALIAS),
            "last_refresh leaked past an interactive removal"
        );
    }

    /// The exhaustive destructuring below fails to compile when `AppContext` gains a field, forcing
    /// a decision whether `prune_driver_maps` must cover it.
    #[tokio::test]
    async fn every_per_alias_map_is_pruned() {
        const GONE: &str = "gone";

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        // Both a registered and an unknown alias, so no assertion passes by emptying the map.
        for alias in [GONE, OBS_ALIAS] {
            // Launcher payloads live in `view_cache` and inherit its prune.
            let cache = app.ctx.view_cache.entry(alias.to_string()).or_default();
            cache.launcher_selected = 1;
            app.ctx
                .last_refresh
                .insert(alias.to_string(), std::time::Instant::now());
            app.ctx.owner_digests.insert(
                alias.to_string(),
                crate::state_reader::owner_items::OwnerDigest::default(),
            );
            app.ctx.owner_digest_failed.insert(alias.to_string());
            app.ctx.agents_scans.mark_answered(alias);
            let view = crate::agents::waves::derive(&live_executor(), &ProjectState::default());
            app.ctx.agent_views.insert(alias.to_string(), view);
            app.ctx.loads.pending.insert(alias.to_string());
            app.ctx.loads.failed.insert(alias.to_string());
            app.ctx.loads.unranked.insert(alias.to_string());
            app.ctx.loads.summaries.insert(
                alias.to_string(),
                ProjectSummary::read_summary(std::path::Path::new("/nonexistent/.planning")),
            );
            app.ctx
                .settle_pending
                .insert(crate::ui::screens::settle_pending::PendingSettle::for_alias_test(alias));
            app.ctx.change_tracker.detect_changes(
                alias,
                &ProjectState::default(),
                &ProjectState {
                    status: "executing".to_string(),
                    ..Default::default()
                },
            );
            // Keyed alias, then milestone.
            app.ctx.archive_cache.insert(
                alias.to_string(),
                "v1.0".to_string(),
                crate::archive::MilestoneArchive {
                    version: "v1.0".to_string(),
                    top_level_files: Vec::new(),
                    phases: Vec::new(),
                },
            );
        }

        app.prune_driver_maps();

        // Destructured exhaustively so a new field is a compile error until classified.
        let crate::ui::screens::AppContext {
            // Alias-keyed: every one of these must be pruned, and each is asserted
            // below.
            view_cache,
            last_refresh,
            archive_cache,
            change_tracker,
            owner_digests,
            owner_digest_failed,
            agent_views,

            // Deliberately not pruned: `project_states` mirrors the registry (cleared by
            // `forget_project`); `detail_sub_view_per_project` is rewritten on every tab switch.
            project_states: _,
            detail_sub_view_per_project: _,
            // Holds alias-keyed marks: pruned, asserted below.
            agents_scans,

            // Not alias-keyed: scalars, handles and single values.
            experimental: _,
            // Keyed by job name, a fixed set.
            background: _,
            config: _,
            config_path: _,
            table_state: _,
            filtered_aliases: _,
            filter_text: _,
            status_message: _,
            error_message: _,
            event_tx: _,
            reparse_dispatches: _,
            sort_mode: _,
            watcher: _,
            suggestion_index: _,
            input_buffer: _,
            needs_redraw: _,
            active_sessions: _,
            // PID-keyed (a session's multiplexer location), not per alias.
            session_locations: _,
            // One value, not a map: a vanished row stops resolving and the cursor clamps, so
            // nothing to prune.
            inbox_view: _,
            // Keyed by (alias, file) but drained by its own answer, even after a runner panic.
            owner_ack_busy: _,
            // One flag, not a map: the copy's answer clears it.
            owner_copy_busy: _,
            settle_pending,
            // Alias-keyed, but entries last seconds and `forget_project` drops removed aliases.
            recent_launches: _,
            loads,
        } = &app.ctx;

        assert!(!view_cache.contains_key(GONE), "view_cache leaked");
        assert!(!agent_views.contains_key(GONE), "agent_views leaked");
        assert!(agent_views.contains_key(OBS_ALIAS));
        assert!(!agents_scans.has_answered(GONE), "agents_scans leaked");
        assert!(agents_scans.has_answered(OBS_ALIAS));
        assert!(!last_refresh.contains_key(GONE), "last_refresh leaked");
        assert!(!archive_cache.has_alias(GONE), "archive_cache leaked");
        assert!(
            change_tracker.latest_change(GONE).is_none(),
            "change_tracker leaked"
        );
        assert!(change_tracker.latest_change(OBS_ALIAS).is_some());
        assert!(!owner_digests.contains_key(GONE), "owner_digests leaked");
        assert!(!owner_digest_failed.contains(GONE), "failed set leaked");
        for marks in [&loads.pending, &loads.failed, &loads.unranked] {
            assert!(!marks.contains(GONE), "a loader mark leaked");
            assert!(marks.contains(OBS_ALIAS));
        }
        assert!(!loads.summaries.contains_key(GONE), "a summary leaked");
        assert!(loads.summaries.contains_key(OBS_ALIAS));
        assert_eq!(
            settle_pending.len(),
            1,
            "settle_pending: the gone alias's entry is dropped, the registered one kept"
        );
        assert!(
            settle_pending
                .entries()
                .iter()
                .all(|e| e.alias == OBS_ALIAS),
            "settle_pending leaked"
        );
        assert!(owner_digest_failed.contains(OBS_ALIAS));

        // Control arm: the registered alias kept everything.
        assert!(last_refresh.contains_key(OBS_ALIAS));
        assert!(owner_digests.contains_key(OBS_ALIAS));
        assert!(archive_cache.get(OBS_ALIAS, "v1.0").is_some());
        let kept = view_cache
            .get(OBS_ALIAS)
            .expect("a registered alias keeps its view cache");
        assert_eq!(kept.launcher_selected, 1);
    }

    // The Archive tab's drill-in across refreshes is driven through the real `App` (keys, channel,
    // ticks, render), as drill-in, tick and prune only fail together.

    /// Archive fixture: `v1.1` and `v1.2` archived, `v1.2` carrying one
    /// top-level file and one phase directory named `phase_dir`.
    fn archive_fixture(root: &std::path::Path, phase_dir: &str) {
        let milestones = root.join(".planning/milestones");
        let phase = milestones.join("v1.2-phases").join(phase_dir);
        std::fs::create_dir_all(&phase).expect("phase dir");
        std::fs::write(milestones.join("v1.1-ROADMAP.md"), "# v1.1\n").expect("v1.1 roadmap");
        std::fs::write(milestones.join("v1.2-ROADMAP.md"), "# v1.2\n").expect("v1.2 roadmap");
        std::fs::write(phase.join("01-PLAN.md"), "plan\n").expect("phase plan");
    }

    /// `8` for Docs, then `m` for Milestones, through `App::update` so discovery runs on the real
    /// channel.
    fn open_docs_milestones(app: &mut App, alias: &str) {
        let screen = crate::ui::screens::detail::DetailScreen::opened_on(
            alias.to_string(),
            DetailSubView::Browse,
            &mut app.ctx,
        );
        app.screen_stack.push(Box::new(screen));
        press(app, KeyCode::Char('m'));
    }

    fn press(app: &mut App, code: KeyCode) {
        app.update(Action::RawKey(crossterm::event::KeyEvent::new(
            code,
            KeyModifiers::NONE,
        )));
    }

    /// Only archive actions are applied: `SessionsDetected` would register this machine's sessions.
    /// `false` if nothing wanted arrives in 2 s.
    async fn pump_archive_until(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        wanted: impl Fn(&Action) -> bool,
    ) -> bool {
        loop {
            let next = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await;
            let Ok(Some(action)) = next else {
                return false;
            };
            let is_wanted = wanted(&action);
            if matches!(
                action,
                Action::ArchiveLoaded { .. } | Action::ArchiveMilestonesDiscovered { .. }
            ) {
                app.update(action);
            }
            if is_wanted {
                return true;
            }
        }
    }

    fn is_discovery_for(alias: &'static str) -> impl Fn(&Action) -> bool {
        move |action| matches!(action, Action::ArchiveMilestonesDiscovered { alias: a, .. } if a == alias)
    }

    fn is_load_for(alias: &'static str, milestone: &'static str) -> impl Fn(&Action) -> bool {
        move |action| {
            matches!(
                action,
                Action::ArchiveLoaded { alias: a, milestone: m, .. } if a == alias && m == milestone
            )
        }
    }

    /// Draw the top of the screen stack into a `TestBackend` and join the cells.
    fn render_top_screen(app: &App) -> String {
        render_top_screen_at(app, 120, 30)
    }

    fn render_top_screen_at(app: &App, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("TestBackend terminal");
        terminal
            .draw(|frame| {
                app.screen_stack
                    .last()
                    .expect("a screen on the stack")
                    .render(frame, frame.area(), &app.ctx)
            })
            .expect("draw the top screen");
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        buffer
                            .cell((x, y))
                            .map(|cell| cell.symbol())
                            .unwrap_or(" ")
                            .to_string()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `8`, `m`, `Down`, `Enter`.
    async fn drill_into_v1_2(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        alias: &'static str,
    ) -> bool {
        open_docs_milestones(app, alias);
        assert!(
            pump_archive_until(app, rx, is_discovery_for(alias)).await,
            "milestone discovery for {alias} never arrived"
        );
        press(app, KeyCode::Down);
        press(app, KeyCode::Enter);
        pump_archive_until(app, rx, is_load_for(alias, "v1.2")).await
    }

    /// The drill-in keeps its content across the 20-tick block (detection, reconciliation, prune).
    #[tokio::test]
    async fn archive_milestone_view_keeps_its_content_across_the_periodic_prune() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let (mut app, mut rx) = obs_app(dir.path());

        assert!(
            drill_into_v1_2(&mut app, &mut rx, OBS_ALIAS).await,
            "the v1.2 load never arrived"
        );
        let before = render_top_screen(&app);
        assert!(before.contains("Archive > v1.2"), "{before}");
        assert!(before.contains("Phase 01: Core Flow"), "{before}");
        assert!(!before.contains("Loading..."), "{before}");

        // Two passes of the 20-tick block, so surviving only the first prune is not enough.
        for pass in 1..=2 {
            for _ in 0..20 {
                app.update(Action::Tick);
            }
            let after = render_top_screen(&app);
            assert!(
                !after.contains("Loading..."),
                "Archive > v1.2 flipped back to Loading... after 20-tick pass {pass}:\n{after}"
            );
            assert!(after.contains("Phase 01: Core Flow"), "{after}");
        }
    }

    /// Two projects that archived a `v1.2` each see their own: the cache is keyed by alias, then
    /// milestone.
    #[tokio::test]
    async fn the_same_milestone_version_in_two_projects_does_not_share_a_cache_entry() {
        use crate::config::RegisteredProject;
        const OTHER: &str = "other";

        let first = tempfile::tempdir().expect("temp dir");
        let second = tempfile::tempdir().expect("temp dir");
        archive_fixture(first.path(), "01-alpha-work");
        archive_fixture(second.path(), "01-bravo-work");
        let (mut app, mut rx) = obs_app(first.path());
        app.ctx.config.projects.insert(
            OTHER.to_string(),
            RegisteredProject {
                path: second.path().to_path_buf(),
                added: "2026-09-23".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );

        assert!(drill_into_v1_2(&mut app, &mut rx, OBS_ALIAS).await);
        let first_view = render_top_screen(&app);
        assert!(first_view.contains("Phase 01: Alpha Work"), "{first_view}");

        app.screen_stack.pop();
        let loaded = drill_into_v1_2(&mut app, &mut rx, OTHER).await;
        let second_view = render_top_screen(&app);
        assert!(
            second_view.contains("Phase 01: Bravo Work") && !second_view.contains("Alpha Work"),
            "project `{OTHER}`'s Archive > v1.2 must show its own phases \
             (its load arrived: {loaded}):\n{second_view}"
        );
    }

    /// The registry of `app` with `OBS_ALIAS` at `root`, adopted as after a change of
    /// `config.json`.
    fn move_project_to(app: &mut App, root: &std::path::Path) {
        let mut fresh = app.ctx.config.clone();
        fresh.projects.get_mut(OBS_ALIAS).expect("registered").path = root.to_path_buf();
        app.ctx.adopt_config(fresh);
    }

    #[tokio::test]
    async fn a_project_at_a_new_path_shows_only_the_new_folder() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let folder = |root: &std::path::Path, phase: &str, version: &str, file: &str| {
            archive_fixture(root, phase);
            let planning = root.join(".planning");
            let roadmap = planning.join(format!("milestones/{version}-ROADMAP.md"));
            std::fs::write(roadmap, "# x\n").unwrap();
            std::fs::write(planning.join(file), "# x\n").unwrap();
        };
        folder(old.path(), "01-alpha-work", "v1.3", "ALPHA.md");
        folder(new.path(), "01-bravo-work", "v1.4", "BRAVO.md");
        let (mut app, mut rx) = app_on_the_driver_tab(old.path());
        let state = crate::state_reader::parse_project_state(&old.path().join(".planning"));
        app.ctx.project_states.insert(OBS_ALIAS.to_string(), state);

        for (root, file, version, phase, others) in [
            (
                old.path(),
                "ALPHA.md",
                "v1.3",
                "Alpha Work",
                ["BRAVO.md", "v1.4", "Bravo Work"],
            ),
            (
                new.path(),
                "BRAVO.md",
                "v1.4",
                "Bravo Work",
                ["ALPHA.md", "v1.3", "Alpha Work"],
            ),
        ] {
            if root == new.path() {
                move_project_to(&mut app, root);
                update_until(&mut app, &mut rx, |app| {
                    app.ctx.project_states.contains_key(OBS_ALIAS)
                })
                .await;
            }
            let mut frames = String::new();
            for (keys, wanted) in [
                (vec![KeyCode::Char('8')], file),
                (vec![KeyCode::Char('m')], version),
                (vec![KeyCode::Down, KeyCode::Enter], phase),
            ] {
                for key in keys {
                    press(&mut app, key);
                }
                while !render_top_screen(&app).contains(wanted) {
                    let Some(action) = next_action(&mut rx).await else {
                        panic!("no {wanted}:\n{}", render_top_screen(&app));
                    };
                    app.update(action);
                }
                frames += &render_top_screen(&app);
            }
            for other in others {
                assert!(!frames.contains(other), "{other}:\n{frames}");
            }
        }
    }

    #[tokio::test]
    async fn a_late_answer_for_the_old_path_is_dropped() {
        use crate::archive::{ArchiveDepth, MilestoneArchive};
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let answers = |alias: &str, root: &std::path::Path| {
            let (alias, root) = (alias.to_string(), root.to_path_buf());
            let detail = crate::state_reader::git_ops::GitCommitDetail {
                hash: crate::text::Untrusted::from_untrusted_source("a".to_string()),
                body: Vec::new(),
                stat: Default::default(),
            };
            [
                Action::GitLogLoaded {
                    alias: alias.clone(),
                    root: root.clone(),
                    log: Ok(git_log_of(&["a", "b"])),
                    planning_only: false,
                },
                Action::GitCommitDetailLoaded {
                    alias: alias.clone(),
                    root: root.clone(),
                    hash: "a".to_string(),
                    detail: Ok(detail),
                },
                Action::ArchiveMilestonesDiscovered {
                    alias: alias.clone(),
                    root: root.clone(),
                    milestones: vec!["v1.0".to_string()],
                    release_maps: Default::default(),
                },
                Action::ArchiveLoaded {
                    alias,
                    root,
                    milestone: "v1.0".to_string(),
                    data: MilestoneArchive {
                        version: "v1.0".to_string(),
                        top_level_files: Vec::new(),
                        phases: Vec::new(),
                    },
                },
            ]
        };
        let (mut app, _rx) = obs_app(old.path());
        move_project_to(&mut app, new.path());
        let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
        cache.git_entries = git_log_of(&["a"]);
        cache.loading_git = true;
        cache.pending_commit_detail = Some("a".to_string());
        cache.archive_loading = true;
        cache.archive_depth = ArchiveDepth::MilestoneList;

        for late in answers(OBS_ALIAS, old.path()) {
            app.update(late);
            let cache = &app.ctx.view_cache[OBS_ALIAS];
            assert_eq!(cache.git_entries.len(), 1);
            assert!(cache.git_commit_detail.is_none());
            assert!(cache.archive_milestones.is_empty());
            assert!(!app.ctx.archive_cache.has_alias(OBS_ALIAS));
            assert!(cache.loading_git && cache.archive_loading);
            assert!(cache.pending_commit_detail.is_some());
        }
        for current in answers(OBS_ALIAS, new.path()) {
            app.update(current);
        }
        let cache = &app.ctx.view_cache[OBS_ALIAS];
        assert_eq!(cache.git_entries.len(), 2);
        assert!(cache.git_commit_detail.is_some());
        assert_eq!(cache.archive_milestones.len(), 1);
        assert!(app.ctx.archive_cache.has_alias(OBS_ALIAS));
        assert!(!cache.loading_git && !cache.archive_loading);
        assert!(cache.pending_commit_detail.is_none());

        for unknown in answers("gone", old.path()) {
            app.update(unknown);
        }
        assert!(!app.ctx.view_cache.contains_key("gone"));
        assert!(!app.ctx.archive_cache.has_alias("gone"));
    }

    /// A change under `.planning/` reloads the open archive in place, never via `Loading...`.
    /// Reported as `STATE.md`: the watcher sends only the batch's first path, so gating on
    /// `milestones/` would miss writes.
    #[tokio::test]
    async fn archive_milestone_view_reloads_in_place_when_planning_files_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let (mut app, mut rx) = obs_app(dir.path());
        assert!(drill_into_v1_2(&mut app, &mut rx, OBS_ALIAS).await);

        let late = dir
            .path()
            .join(".planning/milestones/v1.2-phases/02-late-addition");
        std::fs::create_dir_all(&late).expect("late phase dir");
        std::fs::write(late.join("02-PLAN.md"), "plan\n").expect("late plan");

        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/STATE.md"),
        });

        let during = render_top_screen(&app);
        assert!(
            during.contains("Phase 01: Core Flow") && !during.contains("Loading..."),
            "the open archive must keep its content while the reload is in flight:\n{during}"
        );

        assert!(
            pump_archive_until(&mut app, &mut rx, is_load_for(OBS_ALIAS, "v1.2")).await,
            "a planning change scheduled no reload of the open archive"
        );
        let after = render_top_screen(&app);
        assert!(after.contains("Phase 02: Late Addition"), "{after}");
        assert!(after.contains("Phase 01: Core Flow"), "{after}");
        assert!(!after.contains("Loading..."), "{after}");
    }

    /// The listing of a milestone is replaced while one of its files, or its phase's file
    /// list, is on screen: the tab stays on that phase and file.
    #[test]
    fn a_reloaded_archive_keeps_the_open_phase_and_file() {
        use crate::archive::{ArchiveDepth, ArchiveFile, MilestoneArchive, PhaseArchive};
        let file = |path: &str| {
            let path = std::path::PathBuf::from(path);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            ArchiveFile {
                name: crate::text::Untrusted::from_untrusted_source(name),
                path,
            }
        };
        let listing = |top: &[&str], phases: &[(&str, &[&str])]| MilestoneArchive {
            version: "v1".into(),
            top_level_files: top.iter().map(|f| file(f)).collect(),
            phases: phases
                .iter()
                .map(|(number, files)| PhaseArchive {
                    number: crate::state_reader::phase_num::PhaseNum::parse(number).unwrap(),
                    name: crate::text::Untrusted::from_untrusted_source(format!("p{number}")),
                    display_name: crate::text::Untrusted::from_untrusted_source(format!(
                        "Phase {number}: P"
                    )),
                    files: files.iter().map(|f| file(f)).collect(),
                })
                .collect(),
        };
        let plan = "/p/26/26-02-PLAN.md";
        let phases = |phase_idx| ArchiveDepth::FileList {
            milestone: "v1".into(),
            phase_idx,
        };
        let view = |phase_idx, file_idx| ArchiveDepth::FileView {
            milestone: "v1".into(),
            phase_idx,
            file_idx,
        };
        let list = ArchiveDepth::PhaseList {
            milestone: "v1".into(),
        };
        // (depth, listing rows) after `new` replaced the first listing under `open`.
        let reload = |open: &ArchiveDepth, path: &str, new: MilestoneArchive| {
            let mut app = App::new_for_test();
            app.ctx.config.projects.insert(
                "p".into(),
                crate::config::RegisteredProject {
                    path: "/p".into(),
                    added: "2026-12-25".into(),
                    driver_opt_in: None,
                    extra: Default::default(),
                },
            );
            app.ctx.archive_cache.insert(
                "p".into(),
                "v1".into(),
                listing(&["/p/R.md"], &[("26", &["/p/26/26-01-PLAN.md", plan])]),
            );
            let cache = app.ctx.view_cache.entry("p".into()).or_default();
            cache.archive_depth = open.clone();
            cache.archive_selected = [0, 1, 1, 0];
            cache.archive_file_path = Some(path.into());
            app.update(Action::ArchiveLoaded {
                alias: "p".into(),
                root: Default::default(),
                milestone: "v1".into(),
                data: new,
            });
            let cache = &app.ctx.view_cache["p"];
            (cache.archive_depth.clone(), cache.archive_selected)
        };
        let grown = || {
            let old: &[&str] = &["/p/26/26-01-PLAN.md", "/p/26/26-01-SUMMARY.md", plan];
            listing(
                &["/p/A.md", "/p/R.md"],
                &[("25.1", &["/p/25.1/a.md"]), ("26", old)],
            )
        };
        let without_file = || {
            listing(
                &["/p/R.md"],
                &[("25", &[]), ("26", &["/p/26/26-01-PLAN.md"])],
            )
        };
        let without_phase = || listing(&["/p/R.md"], &[("25", &["/p/25/x.md"])]);

        assert_eq!(
            reload(&view(Some(0), 1), plan, grown()),
            (view(Some(1), 2), [0, 3, 2, 0])
        );
        assert_eq!(reload(&phases(0), plan, grown()).0, phases(1));
        assert_eq!(reload(&phases(0), plan, grown()).1[1], 3, "Esc lands on it");
        assert_eq!(
            reload(&view(None, 0), "/p/R.md", grown()),
            (view(None, 1), [0, 1, 1, 0])
        );

        assert_eq!(
            reload(&view(Some(0), 1), plan, without_file()),
            (phases(1), [0, 2, 0, 0])
        );
        for open in [view(Some(0), 1), phases(0)] {
            assert_eq!(reload(&open, plan, without_phase()).0, list);
        }
        let empty = || listing(&[], &[]);
        assert_eq!(
            reload(&view(None, 0), "/p/R.md", empty()),
            (list, [0, 0, 1, 0])
        );
    }

    /// The milestone list reloads in place too.
    #[tokio::test]
    async fn the_archive_milestone_list_picks_up_a_newly_archived_milestone_in_place() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let (mut app, mut rx) = obs_app(dir.path());
        open_docs_milestones(&mut app, OBS_ALIAS);
        assert!(pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await);
        assert!(!render_top_screen(&app).contains("v1.3"));

        std::fs::write(
            dir.path().join(".planning/milestones/v1.3-ROADMAP.md"),
            "# v1.3\n",
        )
        .expect("archive v1.3");
        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/STATE.md"),
        });
        assert!(
            pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await,
            "a planning change scheduled no re-discovery of the listed milestones"
        );
        let after = render_top_screen(&app);
        assert!(after.contains("v1.3"), "{after}");
        assert!(!after.contains("Loading..."), "{after}");
    }

    #[tokio::test]
    async fn an_empty_archive_tab_picks_up_the_first_milestone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let planning = dir.path().join(".planning");
        std::fs::create_dir(&planning).expect("planning dir");
        let (mut app, mut rx) = obs_app(dir.path());
        open_docs_milestones(&mut app, OBS_ALIAS);
        assert!(pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await);
        let before = render_top_screen(&app);
        assert!(before.contains("No archived milestones found."), "{before}");

        std::fs::create_dir(planning.join("milestones")).expect("milestones dir");
        std::fs::write(planning.join("milestones/v1.0-ROADMAP.md"), "# v1.0\n").expect("v1.0");
        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: planning.join("STATE.md"),
        });
        assert!(
            pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await,
            "a planning change scheduled no discovery for the open, empty tab"
        );
        let after = render_top_screen(&app);
        assert!(after.contains("v1.0"), "{after}");
    }

    /// The rendered Docs › Milestones row (a line) that contains `version`.
    fn milestone_row<'a>(screen: &'a str, version: &str) -> &'a str {
        screen
            .lines()
            .find(|line| line.contains(version))
            .unwrap_or_else(|| panic!("no row for {version}:\n{screen}"))
    }

    /// A `<version>-RELEASE-MAP.json` as gsd-core 1.24.0 writes it shows as a badge on its row;
    /// none without a map.
    #[tokio::test]
    async fn the_archive_milestone_list_shows_a_release_map_badge_from_the_archived_map() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        std::fs::write(
            dir.path()
                .join(".planning/milestones/v1.2-RELEASE-MAP.json"),
            crate::archive::RELEASE_MAP_FIXTURE_GSD_1_24_0,
        )
        .expect("release map");
        let (mut app, mut rx) = obs_app(dir.path());
        open_docs_milestones(&mut app, OBS_ALIAS);
        assert!(pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await);

        let screen = render_top_screen(&app);
        let v12 = milestone_row(&screen, "v1.2");
        assert!(v12.contains("release map: 3 repos, 2 tagged"), "{screen}");
        let v11 = milestone_row(&screen, "v1.1");
        assert!(!v11.contains("release map"), "{screen}");
    }

    /// Each discovery replaces the badge map wholesale.
    #[tokio::test]
    async fn release_map_badges_follow_planning_changes_in_place() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let milestones = dir.path().join(".planning/milestones");
        std::fs::write(
            milestones.join("v1.2-RELEASE-MAP.json"),
            crate::archive::RELEASE_MAP_FIXTURE_GSD_1_24_0,
        )
        .expect("release map");
        let (mut app, mut rx) = obs_app(dir.path());
        open_docs_milestones(&mut app, OBS_ALIAS);
        assert!(pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await);

        // A corrupt map appears for v1.1; v1.2 keeps its counts.
        std::fs::write(milestones.join("v1.1-RELEASE-MAP.json"), "{not json").expect("corrupt map");
        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/STATE.md"),
        });
        assert!(
            pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await,
            "a planning change scheduled no re-discovery"
        );
        let screen = render_top_screen(&app);
        assert!(
            milestone_row(&screen, "v1.1").contains("release map unreadable"),
            "{screen}"
        );
        assert!(
            milestone_row(&screen, "v1.2").contains("release map: 3 repos, 2 tagged"),
            "{screen}"
        );

        // Deleting v1.2's map drops its badge.
        std::fs::remove_file(milestones.join("v1.2-RELEASE-MAP.json")).expect("remove map");
        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/STATE.md"),
        });
        assert!(pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await);
        let screen = render_top_screen(&app);
        assert!(
            !milestone_row(&screen, "v1.2").contains("release map"),
            "{screen}"
        );
        assert!(
            milestone_row(&screen, "v1.1").contains("release map unreadable"),
            "{screen}"
        );
    }

    /// A shrinking in-place reload leaves the cursor on a real row.
    #[tokio::test]
    async fn an_in_place_reload_that_shrinks_the_listing_keeps_the_cursor_on_a_row() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let (mut app, mut rx) = obs_app(dir.path());
        assert!(drill_into_v1_2(&mut app, &mut rx, OBS_ALIAS).await);

        // Rows: [v1.2-ROADMAP.md, Phase 01]. Put the cursor on the phase, the
        // last row, then archive-edit the phase away.
        press(&mut app, KeyCode::Down);
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].archive_selected[1], 1);
        std::fs::remove_dir_all(
            dir.path()
                .join(".planning/milestones/v1.2-phases/01-core-flow"),
        )
        .expect("remove the phase");

        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir.path().join(".planning/STATE.md"),
        });
        assert!(pump_archive_until(&mut app, &mut rx, is_load_for(OBS_ALIAS, "v1.2")).await);

        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS].archive_selected[1], 0,
            "one row is left, so the cursor must be on row 0"
        );
        let after = render_top_screen(&app);
        assert!(after.contains(">   v1.2-ROADMAP.md"), "{after}");
        assert!(!after.contains("Core Flow"), "{after}");
    }

    /// `Enter` on the collapsed shipped-milestones row lands on Docs › Milestones with discovery
    /// scheduled.
    #[tokio::test]
    async fn enter_on_the_shipped_milestones_row_opens_docs_milestones() {
        let dir = tempfile::tempdir().expect("temp dir");
        archive_fixture(dir.path(), "01-core-flow");
        let planning = dir.path().join(".planning");
        std::fs::write(
            planning.join("ROADMAP.md"),
            "# Roadmap\n\n\
             ## Milestones\n\n\
             - \u{2705} **v1.1 First** -- Phases 1-2 (shipped 2026-01-10)\n\
             - \u{2705} **v1.2 Second** -- Phases 3-4 (shipped 2026-02-10)\n\
             - \u{1F6A7} **v1.3 Third** -- Phases 5-6 (in progress)\n\n\
             ## Phases\n\n\
             - [x] **Phase 1: One** - first\n\
             - [x] **Phase 2: Two** - second\n\
             - [x] **Phase 3: Three** - third\n\
             - [x] **Phase 4: Four** - fourth\n\
             - [ ] **Phase 5: Five** - fifth\n\
             - [ ] **Phase 6: Six** - sixth\n\n\
             ### Phase 5: Five\n**Goal**: the fifth\n\n\
             ### Phase 6: Six\n**Goal**: the sixth\n**Depends on**: Phase 5\n",
        )
        .expect("ROADMAP.md");
        std::fs::write(
            planning.join("STATE.md"),
            "---\nmilestone: v1.3\nmilestone_name: Third\ncurrent_phase: 5\nstatus: planning\n---\n\n# Project State\n",
        )
        .expect("STATE.md");
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.project_states.insert(
            OBS_ALIAS.to_string(),
            crate::state_reader::parse_project_state(&planning),
        );

        let screen = crate::ui::screens::detail::DetailScreen::opened_on(
            OBS_ALIAS.to_string(),
            DetailSubView::RoadmapViz,
            &mut app.ctx,
        );
        app.screen_stack.push(Box::new(screen));
        // `g` puts the cursor on the first row: the shipped summary.
        press(&mut app, KeyCode::Char('g'));
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            app.ctx.detail_sub_view_per_project.get(OBS_ALIAS),
            Some(&DetailSubView::Archive)
        );
        assert!(
            pump_archive_until(&mut app, &mut rx, is_discovery_for(OBS_ALIAS)).await,
            "milestone discovery for {OBS_ALIAS} never arrived"
        );
        let after = render_top_screen(&app);
        assert!(after.contains("[Milestones]"), "{after}");
        assert!(after.contains("v1.2"), "{after}");
    }

    /// A `ProjectState` whose phase 13 has three plans in two waves — w1:
    /// 13-01, w2: 13-02 and 13-03 — with 13-01's SUMMARY paired in main.
    fn wave_state() -> ProjectState {
        use crate::state_reader::disk_status::DiskInference;
        use crate::state_reader::plan_waves::PlanWave;

        let mut state = ProjectState::default();
        state.phase_disk_statuses.insert(
            "13".to_string(),
            DiskInference {
                plan_waves: vec![
                    PlanWave {
                        wave: Some(1),
                        plans: vec!["13-01".to_string()],
                    },
                    PlanWave {
                        wave: Some(2),
                        plans: vec!["13-02".to_string(), "13-03".to_string()],
                    },
                ],
                summarized_plans: vec!["13-01".to_string()],
                plan_count: 3,
                summary_count: 1,
                ..Default::default()
            },
        );
        state
    }

    /// The answer of a scan for `alias`, about the folder it is registered at now.
    fn scan_answer(app: &App, alias: &str, agents: crate::agents::ProjectAgents) -> Action {
        let project = app.ctx.config.projects.get(alias);
        Action::AgentsScanned {
            alias: alias.to_string(),
            root: project.map_or_else(PathBuf::new, |project| project.path.clone()),
            agents: Box::new(agents),
        }
    }

    /// What a scan finds in a project with one `Live` executor worktree on plan 13-02.
    fn live_executor() -> crate::agents::ProjectAgents {
        use crate::agents::{waves::PlanRef, AgentLiveness, AgentRow, ProjectAgents};

        let row = AgentRow {
            path: PathBuf::from("/nonexistent/.claude/worktrees/agent-a1b2c3d4"),
            liveness: AgentLiveness::Live,
            plan: PlanRef::from_id("13-02"),
            ..Default::default()
        };
        ProjectAgents {
            rows: vec![row],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        }
    }

    fn live_executor_scan(app: &App, alias: &str) -> Action {
        scan_answer(app, alias, live_executor())
    }

    #[tokio::test]
    async fn an_agents_scan_reaches_the_dashboard_status_cell() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), wave_state());

        app.update(live_executor_scan(&app, OBS_ALIAS));
        app.ctx.recompute_filtered_aliases();

        assert!(
            app.ctx.agent_views.contains_key(OBS_ALIAS),
            "the handler must derive a view for a registered alias with a row"
        );
        let screen = render_top_screen(&app);
        // 120 columns gives a 13-cell Status column: the fourth form (12 cells) fits, the 17-cell
        // third does not.
        assert!(
            screen.contains("w2/2 \u{2219} 1 run"),
            "the Status cell must carry the fitted agent summary:\n{screen}"
        );
        assert!(
            !screen.contains("w2/2 \u{2219} 1 run \u{2219}"),
            "a wider form must never be clipped into the cell:\n{screen}"
        );
    }

    /// Unmerged work without agent rows still gets a view, shown as `∆N`.
    #[tokio::test]
    async fn an_unmerged_only_scan_reaches_the_dashboard_status_cell() {
        use crate::agents::unmerged::{UnmergedItem, UnmergedKey, UnmergedState};
        use crate::agents::{waves::PlanRef, ProjectAgents};

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), wave_state());

        let item = UnmergedItem {
            key: UnmergedKey::Plan(PlanRef::from_id("13-02").expect("valid id")),
            worktree: PathBuf::from("/nonexistent/wt"),
            branch: None,
            short_ref: crate::text::Untrusted::from_untrusted_source("a1b2c3d".into()),
            commits_ahead: Some(1),
            dirty: Some(0),
            state: UnmergedState::AwaitingMerge,
        };
        let agents = ProjectAgents {
            unmerged: vec![item],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        app.ctx.recompute_filtered_aliases();

        assert!(
            app.ctx.agent_views.contains_key(OBS_ALIAS),
            "unmerged work alone must give the alias a view"
        );
        let screen = render_top_screen(&app);
        assert!(
            screen.contains("\u{2206}1"),
            "the Status cell must carry the unmerged count:\n{screen}"
        );
    }

    /// Worktree-held plans alone give a view, but the Status cell stays unchanged.
    #[tokio::test]
    async fn a_worktree_plans_only_scan_gets_a_view_but_leaves_the_status_cell_alone() {
        use crate::agents::worktree_plans::WorktreePlans;
        use crate::agents::ProjectAgents;
        use crate::text::Untrusted;

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), wave_state());
        app.ctx.recompute_filtered_aliases();
        let before = render_top_screen(&app);

        let wp = WorktreePlans {
            key: "15".to_string(),
            worktree: PathBuf::from("/nonexistent/lanes-15"),
            phase_dir: PathBuf::from("/nonexistent/lanes-15/.planning/phases/15-x"),
            worktree_name: Untrusted::from_untrusted_source("lanes-15".into()),
            branch: Some(Untrusted::from_untrusted_source("gsd/phase-15".into())),
            short_ref: Untrusted::from_untrusted_source("phase-15".into()),
            others: 0,
            inference: Default::default(),
        };
        let agents = ProjectAgents {
            worktree_plans: vec![wp.clone()],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        app.ctx.recompute_filtered_aliases();

        let view = app
            .ctx
            .agent_views
            .get(OBS_ALIAS)
            .expect("worktree plans alone must give the alias a view");
        assert_eq!(view.worktree_plans, vec![wp]);
        assert_eq!(
            render_top_screen(&app),
            before,
            "the dashboard row must be byte-identical"
        );
    }

    /// Data in one workstream's lists gives a view, and the Status cell does not move.
    #[tokio::test]
    async fn agents_scan_keeps_a_project_whose_only_worktree_work_is_in_a_workstream() {
        use crate::agents::unmerged::{UnmergedItem, UnmergedKey, UnmergedState};
        use crate::agents::{waves::PlanRef, ProjectAgents, WorkstreamAgents};
        use crate::state_reader::workstreams::WorkstreamState;

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let mut state = wave_state();
        state.workstreams.push(WorkstreamState {
            name: "v0-14-voice".to_string(),
            ..Default::default()
        });
        app.ctx.project_states.insert(OBS_ALIAS.to_string(), state);
        app.ctx.recompute_filtered_aliases();
        let before = render_top_screen(&app);

        let item = UnmergedItem {
            key: UnmergedKey::Plan(PlanRef::from_id("28-02").expect("valid id")),
            worktree: PathBuf::from("/nonexistent/wt"),
            branch: None,
            short_ref: crate::text::Untrusted::from_untrusted_source("a1b2c3d".into()),
            commits_ahead: Some(1),
            dirty: Some(0),
            state: UnmergedState::AwaitingMerge,
        };
        let agents = ProjectAgents {
            workstreams: vec![WorkstreamAgents {
                name: "v0-14-voice".to_string(),
                unmerged: vec![item],
                ..Default::default()
            }],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        app.ctx.recompute_filtered_aliases();

        let view = app
            .ctx
            .agent_views
            .get(OBS_ALIAS)
            .expect("workstream-only work must give the alias a view");
        assert!(view.workstreams.contains_key("v0-14-voice"));
        assert_eq!(view.unmerged_in_phase("28"), 0, "never the project's");
        assert_eq!(
            render_top_screen(&app),
            before,
            "the dashboard row must be byte-identical"
        );
    }

    /// A scan whose only find is a phase a worktree holds without plans gives the alias a
    /// view: the Roadmap, the Phases tab and the Status cell show it.
    #[tokio::test]
    async fn a_worktree_phase_only_scan_gets_a_view() {
        use crate::agents::worktree_phases::{WorktreePhase, WorktreeStage};
        use crate::text::Untrusted;

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), wave_state());
        let phase = WorktreePhase {
            id: "42".to_string(),
            name: Untrusted::from_untrusted_source("the-sample-record".into()),
            stage: WorktreeStage::Context,
            plans_done: 0,
            plans_total: 0,
            worktree: PathBuf::from("/nonexistent/period"),
            short_ref: Untrusted::from_untrusted_source("sample-tracker".into()),
            state: crate::agents::unmerged::UnmergedState::AwaitingMerge,
        };
        let agents = crate::agents::ProjectAgents {
            worktree_phases: vec![phase.clone()],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        app.ctx.recompute_filtered_aliases();

        let view = app.ctx.agent_views.get(OBS_ALIAS);
        let view = view.expect("a worktree-only phase alone must give the alias a view");
        assert_eq!(view.worktree_phases, vec![phase]);
        let screen = render_top_screen(&app);
        assert!(screen.contains("1 wt phase"), "{screen}");
    }

    /// Phase `id` that only a worktree holds, without plans.
    fn context_phase(id: &str) -> crate::agents::worktree_phases::WorktreePhase {
        use crate::text::Untrusted;
        crate::agents::worktree_phases::WorktreePhase {
            id: id.to_string(),
            name: Untrusted::from_untrusted_source("new-work".into()),
            stage: crate::agents::worktree_phases::WorktreeStage::Context,
            plans_done: 0,
            plans_total: 0,
            worktree: PathBuf::from("/nonexistent/tide"),
            short_ref: Untrusted::from_untrusted_source("tide".into()),
            state: crate::agents::unmerged::UnmergedState::AwaitingMerge,
        }
    }

    /// The dashboard before and after a scan that found `own` phases in the project and
    /// phases 71 and 72 in the workstream `v3-tide-tables`, which main has or has not.
    fn dashboard_with_tide_tables(
        own: Vec<crate::agents::worktree_phases::WorktreePhase>,
        worktree_only: bool,
    ) -> (String, String) {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let mut state = wave_state();
        if !worktree_only {
            state
                .workstreams
                .push(crate::state_reader::workstreams::WorkstreamState {
                    name: "v3-tide-tables".to_string(),
                    ..Default::default()
                });
        }
        app.ctx.project_states.insert(OBS_ALIAS.to_string(), state);
        app.ctx.recompute_filtered_aliases();
        let before = render_top_screen(&app);
        let agents = crate::agents::ProjectAgents {
            worktree_phases: own,
            workstreams: vec![crate::agents::WorkstreamAgents {
                name: "v3-tide-tables".to_string(),
                worktree_only,
                worktree_phases: vec![context_phase("71"), context_phase("72")],
                ..Default::default()
            }],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        app.ctx.recompute_filtered_aliases();
        (before, render_top_screen(&app))
    }

    /// Phases of a workstream main lacks count in the Status cell; a main workstream has its own
    /// line.
    #[tokio::test]
    async fn the_status_cell_counts_worktree_only_workstream_phases() {
        let (_, screen) = dashboard_with_tide_tables(Vec::new(), true);
        assert!(screen.contains("2 wt phases"), "{screen}");
        let (_, screen) = dashboard_with_tide_tables(vec![context_phase("42")], true);
        assert!(screen.contains("3 wt phases"), "{screen}");
        let (before, screen) = dashboard_with_tide_tables(Vec::new(), false);
        assert_eq!(screen, before);
    }

    /// A main folder whose roadmap stops at phase 41.
    fn main_with_two_phases() -> tempfile::TempDir {
        let main = tempfile::tempdir().expect("main");
        let planning = main.path().join(".planning");
        std::fs::create_dir_all(planning.join("phases")).expect("main phases");
        let roadmap = "# Roadmap\n\n## Phases\n\n- [x] **Phase 40: One** - a\n\
                       - [ ] **Phase 41: Two** - b\n";
        std::fs::write(planning.join("ROADMAP.md"), roadmap).expect("roadmap");
        main
    }

    /// Write `plans` plans of phase `number` to `phase_dir`, the first `done` of them with
    /// a summary.
    fn put_plans(phase_dir: &std::path::Path, number: u32, plans: u32, done: u32) {
        std::fs::create_dir_all(phase_dir).expect("holder phase");
        for n in 1..=plans {
            let plan = format!("---\nwave: {n}\n---\n\n<objective>\nStep {n}\n</objective>\n");
            std::fs::write(phase_dir.join(format!("{number}-0{n}-PLAN.md")), plan).expect("plan");
            if n <= done {
                let summary = phase_dir.join(format!("{number}-0{n}-SUMMARY.md"));
                std::fs::write(summary, "---\nstatus: complete\n---\n").expect("summary");
            }
        }
    }

    /// The core scan of `main` with one linked worktree, `holder`, on `sample-tracker`.
    fn core_with_holder(
        main: &std::path::Path,
        holder: &std::path::Path,
    ) -> crate::agents::worktrees::CoreScan {
        use crate::agents::worktrees::{CoreScan, CoreWorktree};
        CoreScan {
            main_worktree: Some(main.to_path_buf()),
            base_sha: None,
            worktrees: vec![CoreWorktree {
                path: holder.to_path_buf(),
                branch: Some(crate::text::Untrusted::from_untrusted_source(
                    "sample-tracker".into(),
                )),
                locked: None,
                prunable: false,
                agent_pattern: false,
                agent_id: None,
                branch_plan: None,
                ledger_plans: Vec::new(),
            }],
            project_rel: PathBuf::new(),
        }
    }

    /// The app on the Roadmap of `main` after the scan answered with `agents`.
    fn app_on_roadmap(
        main: &std::path::Path,
        agents: crate::agents::ProjectAgents,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let (mut app, rx) = obs_app(main);
        let state = crate::state_reader::parse_project_state(&main.join(".planning"));
        app.ctx.project_states.insert(OBS_ALIAS.to_string(), state);
        let screen = crate::ui::screens::detail::DetailScreen::opened_on(
            OBS_ALIAS.to_string(),
            DetailSubView::RoadmapViz,
            &mut app.ctx,
        );
        app.screen_stack.push(Box::new(screen));
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        (app, rx)
    }

    /// From the scan's detectors to the drawn screen: Enter on the Roadmap opens the worktree-only
    /// phase 42 with all four plans.
    #[tokio::test]
    async fn enter_on_a_worktree_only_phase_lists_its_plans() {
        use crate::agents::{worktree_phases, worktree_plans, ProjectAgents};

        let main = main_with_two_phases();
        let holder = tempfile::tempdir().expect("holder");
        let phase_dir = holder.path().join(".planning/phases/42-the-sample-record");
        put_plans(&phase_dir, 42, 4, 4);
        let core = core_with_holder(main.path(), holder.path());
        let agents = ProjectAgents {
            worktree_phases: worktree_phases::detect(&core, &[], main.path()),
            worktree_plans: worktree_plans::detect(&core, main.path()),
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };

        let before = crate::state_reader::parse_project_state(&main.path().join(".planning"));
        let (mut app, _rx) = app_on_roadmap(main.path(), agents);
        press(&mut app, KeyCode::Char('G'));
        press(&mut app, KeyCode::Enter);

        let drawn = render_top_screen_at(&app, 140, 40);
        assert!(drawn.contains("Phase 42: the-sample-record"), "{drawn}");
        let row = drawn.lines().find(|line| line.contains("> P42:"));
        let row = row.unwrap_or_else(|| panic!("no selected row:\n{drawn}"));
        assert!(row.contains("@sample-tracker"), "{drawn}");
        assert!(
            drawn.contains("only on worktree @sample-tracker"),
            "{drawn}"
        );
        for plan in ["42-01", "42-02", "42-03", "42-04"] {
            assert!(drawn.contains(plan), "{plan} is missing:\n{drawn}");
        }
        assert_eq!(app.ctx.project_states[OBS_ALIAS], before);
    }

    /// A worktree-only workstream draws a Roadmap band and opens on the Phases tab; the project's
    /// own state is unchanged.
    #[tokio::test]
    async fn enter_on_a_worktree_only_workstream_phase_lists_its_plans() {
        use crate::agents::{
            unmerged, workstream_scope, worktree_phases, worktree_plans, ProjectAgents,
            WorkstreamAgents,
        };

        let main = main_with_two_phases();
        // The milestone gives the project's phases a band, which comes before the
        // workstream's.
        let state = "---\nmilestone: v2.0\nmilestone_name: Harbor\n---\n";
        std::fs::write(main.path().join(".planning/STATE.md"), state).expect("state");
        let holder = tempfile::tempdir().expect("holder");
        let phases = holder
            .path()
            .join(".planning/workstreams/v3-tide-tables/phases");
        put_plans(&phases.join("71-harbor-map"), 71, 2, 2);
        put_plans(&phases.join("72-surge-alerts"), 72, 1, 0);
        let core = core_with_holder(main.path(), holder.path());
        let names = workstream_scope::worktree_only_names(&core, main.path(), &[]);
        let workstreams = names.into_iter().map(|name| {
            let rel = std::path::Path::new(".planning/workstreams").join(&name);
            WorkstreamAgents {
                name,
                worktree_only: true,
                unmerged: unmerged::detect_in(&core, &[], main.path(), &rel),
                worktree_phases: worktree_phases::detect_in(&core, &[], main.path(), &rel),
                worktree_plans: worktree_plans::detect_in(&core, main.path(), &rel),
            }
        });
        let agents = ProjectAgents {
            workstreams: workstreams.collect(),
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };

        let before = crate::state_reader::parse_project_state(&main.path().join(".planning"));
        let (mut app, _rx) = app_on_roadmap(main.path(), agents);
        press(&mut app, KeyCode::Char('G'));
        for (phase, back) in [
            ("72  surge-alerts", KeyCode::Char('k')),
            ("71  harbor-map", KeyCode::Char('j')),
        ] {
            let drawn = render_top_screen_at(&app, 140, 40);
            assert!(drawn.contains("\u{25be} ws v3-tide-tables"), "{drawn}");
            let row = drawn.lines().find(|line| line.contains(phase));
            let row = row.unwrap_or_else(|| panic!("{phase} is missing:\n{drawn}"));
            assert!(
                row.contains('\u{25ba}'),
                "{phase} is not selected:\n{drawn}"
            );
            assert!(drawn.contains("@sample-"), "{phase}:\n{drawn}");
            press(&mut app, back);
        }
        press(&mut app, KeyCode::Enter);

        let drawn = render_top_screen_at(&app, 140, 40);
        let row = drawn.lines().find(|line| line.contains("> ws v3-tide"));
        let row = row.unwrap_or_else(|| panic!("no selected row:\n{drawn}"));
        assert!(row.contains("P72:"), "{drawn}");
        for text in [
            "only on worktree @sample-tracker",
            "workstream v3-tide-tables",
            "72-01",
        ] {
            assert!(drawn.contains(text), "{text} is missing:\n{drawn}");
        }
        assert_eq!(app.ctx.project_states[OBS_ALIAS], before);
    }

    /// A scan that puts a phase above the selected row leaves the selection where it was.
    #[tokio::test]
    async fn a_scan_that_adds_a_row_keeps_an_untouched_selection() {
        use crate::agents::worktree_phases::{WorktreePhase, WorktreeStage};
        use crate::state_reader::{parse_project_state, workstreams::WorkstreamState};
        use crate::text::Untrusted;

        let dir = tempfile::tempdir().expect("temp dir");
        let roadmap = "# Roadmap\n\n## Phases\n\n- [ ] **Phase 5: Beta** - a\n\
                       - [ ] **Phase 6: Later** - b\n";
        std::fs::write(dir.path().join("ROADMAP.md"), roadmap).expect("roadmap");
        let (mut app, _rx) = obs_app(dir.path());
        let state = crate::state_reader::ProjectState {
            workstreams: vec![WorkstreamState {
                name: "v2".to_string(),
                state: parse_project_state(dir.path()),
                ..Default::default()
            }],
            ..Default::default()
        };
        app.ctx.project_states.insert(OBS_ALIAS.to_string(), state);
        let screen = crate::ui::screens::detail::DetailScreen::opened_on(
            OBS_ALIAS.to_string(),
            DetailSubView::Pipeline,
            &mut app.ctx,
        );
        app.screen_stack.push(Box::new(screen));
        let selected = |app: &App| {
            let drawn = render_top_screen(app);
            let row = drawn.lines().find(|line| line.contains("> "));
            row.unwrap_or_else(|| panic!("no selected row:\n{drawn}"))
                .to_string()
        };
        assert!(selected(&app).contains("P5: Beta"));

        let agents = crate::agents::ProjectAgents {
            worktree_phases: vec![WorktreePhase {
                id: "42".to_string(),
                name: Untrusted::from_untrusted_source("new-work".into()),
                stage: WorktreeStage::Context,
                plans_done: 0,
                plans_total: 0,
                worktree: PathBuf::from("/nonexistent/lanes"),
                short_ref: Untrusted::from_untrusted_source("lanes".into()),
                state: crate::agents::unmerged::UnmergedState::AwaitingMerge,
            }],
            scanned_at: Some(std::time::SystemTime::UNIX_EPOCH),
            ..Default::default()
        };
        app.update(scan_answer(&app, OBS_ALIAS, agents));
        let drawn = render_top_screen(&app);
        assert!(drawn.contains("P42: new-work"), "{drawn}");
        assert!(selected(&app).contains("P5: Beta"), "{drawn}");
    }

    /// Drains other actions of the 20-tick block; `None` if the scan's end does not come `within`.
    async fn next_agents_scan(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        within: std::time::Duration,
    ) -> Option<Vec<Action>> {
        tokio::time::timeout(within, async {
            let mut scan = Vec::new();
            while let Some(action) = rx.recv().await {
                match action {
                    Action::AgentsScanned { .. } => scan.push(action),
                    Action::AgentsScanEnded => {
                        scan.push(action);
                        return Some(scan);
                    }
                    _ => {}
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
    }

    /// The aliases a scan answered for, in the order of its answers.
    fn answered_aliases(scan: &[Action]) -> Vec<&str> {
        let answers = scan.iter().filter_map(|action| match action {
            Action::AgentsScanned { alias, .. } => Some(alias.as_str()),
            _ => None,
        });
        answers.collect()
    }

    #[tokio::test]
    async fn the_agents_scan_rides_the_session_poll_counter() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());

        for _ in 0..19 {
            app.update(Action::Tick);
        }
        assert!(
            !app.ctx.agents_scans.is_running(),
            "no scan before the 20th tick: the scan has no timer of its own"
        );
        app.update(Action::Tick);
        assert!(
            app.ctx.agents_scans.is_running(),
            "the 20th tick starts the scan"
        );

        let scan = next_agents_scan(&mut rx, std::time::Duration::from_secs(60))
            .await
            .expect("the scan ends");
        assert_eq!(
            answered_aliases(&scan),
            [OBS_ALIAS],
            "the scan covers the registered projects"
        );

        for action in scan {
            assert!(app.ctx.agents_scans.is_running(), "only its end ends it");
            app.update(action);
        }
        assert!(!app.ctx.agents_scans.is_running());
        assert!(
            app.ctx.agent_views.is_empty(),
            "a non-git directory has no agent rows, so no view"
        );
    }

    #[tokio::test]
    async fn no_second_agents_scan_spawns_while_one_is_in_flight() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.agents_scans.begin(Vec::new(), Default::default());

        for _ in 0..20 {
            app.update(Action::Tick);
        }

        assert!(
            next_agents_scan(&mut rx, std::time::Duration::from_millis(500))
                .await
                .is_none(),
            "a scan already in flight must not be joined by a second one"
        );
        assert!(app.ctx.agents_scans.is_running(), "only its end ends it");
    }

    /// An app on the dashboard with a project in a folder of its own for each of `aliases`.
    fn app_with_folders(
        root: &std::path::Path,
        aliases: &[&str],
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let (mut app, rx) = obs_app(root);
        app.ctx.config.projects.clear();
        for alias in aliases {
            let path = root.join(alias);
            std::fs::create_dir_all(&path).expect("a project folder");
            let entry = registered(&path, "2026-01-01");
            app.ctx.config.projects.insert(alias.to_string(), entry);
        }
        app.ctx.recompute_filtered_aliases();
        (app, rx)
    }

    fn detail_of(app: &mut App, alias: &str) -> Box<dyn Screen> {
        let tab = DetailSubView::Pipeline;
        let ctx = &mut app.ctx;
        Box::new(crate::ui::screens::detail::DetailScreen::opened_on(
            alias.to_string(),
            tab,
            ctx,
        ))
    }

    #[tokio::test]
    async fn agents_scan_takes_the_open_project_then_the_unanswered_ones() {
        let dir = tempfile::tempdir().expect("temp dir");
        for (open, want) in [
            (Some("echo"), ["echo", "charlie", "delta", "alpha", "bravo"]),
            // A selected row is no open project.
            (None, ["charlie", "delta", "alpha", "bravo", "echo"]),
        ] {
            let aliases = ["alpha", "bravo", "charlie", "delta", "echo"];
            let (mut app, mut rx) = app_with_folders(dir.path(), &aliases);
            for alias in ["alpha", "bravo", "echo"] {
                app.ctx.agents_scans.mark_answered(alias);
            }
            app.ctx.table_state.select(Some(0));
            assert_eq!(app.ctx.selected_alias().as_deref(), Some("alpha"));
            if let Some(alias) = open {
                let screen = detail_of(&mut app, alias);
                app.screen_stack.push(screen);
            }

            app.start_agents_scan();
            let scan = next_agents_scan(&mut rx, std::time::Duration::from_secs(60))
                .await
                .expect("the scan ends");
            assert_eq!(answered_aliases(&scan), want, "{open:?} is open");
        }
    }

    #[tokio::test]
    async fn agents_scan_brings_an_opened_project_forward() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = app_with_folders(dir.path(), &["alpha", "bravo", "charlie", "delta"]);
        let mut covered = ["alpha", "bravo", "charlie", "delta"]
            .map(|alias| (alias.to_string(), dir.path().join(alias)));
        covered[3].1 = dir.path().join("before");
        let cursor = Arc::new(ScanCursor::default());
        app.ctx
            .agents_scans
            .begin(covered.to_vec(), Arc::clone(&cursor));
        app.ctx.agents_scans.mark_answered("bravo");

        for (alias, asked) in [
            ("charlie", Some(2)),
            ("bravo", None), // has an answer
            ("delta", None), // the scan covers its old folder
        ] {
            let screen = detail_of(&mut app, alias);
            app.open_screen(screen);
            assert_eq!(cursor.take_asked(), asked, "{alias}");
        }
        assert_eq!(Arc::strong_count(&cursor), 2, "no second scan took over");

        app.update(Action::AgentsScanEnded);
        let screen = detail_of(&mut app, "charlie");
        app.open_screen(screen);
        assert_eq!(cursor.take_asked(), None, "no scan runs");
        assert!(!app.ctx.agents_scans.is_running(), "opening starts none");
    }

    /// Two registered projects, `proj` and `other`, with a view each and a running scan of
    /// both.
    fn two_projects_being_scanned(
        root: &std::path::Path,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let (mut app, rx) = obs_app(root);
        let entry = registered(&root.join("other"), "2026-01-01");
        app.ctx.config.projects.insert("other".to_string(), entry);
        for alias in [OBS_ALIAS, "other"] {
            app.ctx
                .project_states
                .insert(alias.to_string(), wave_state());
            app.update(live_executor_scan(&app, alias));
        }
        let projects = app.ctx.config.projects.iter();
        let covered = projects.map(|(alias, project)| (alias.clone(), project.path.clone()));
        app.ctx
            .agents_scans
            .begin(covered.collect(), Default::default());
        app.needs_redraw = false;
        (app, rx)
    }

    #[test]
    fn agents_scan_answers_are_applied_one_by_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = two_projects_being_scanned(dir.path());
        let before = app.ctx.agent_views.clone();

        let mut agents = live_executor();
        agents.rows.push(agents.rows[0].clone());
        app.update(scan_answer(&app, OBS_ALIAS, agents));

        assert_eq!(app.ctx.agent_views[OBS_ALIAS].agents.len(), 2);
        assert_eq!(
            app.ctx.agent_views["other"], before["other"],
            "the scan has not reached it"
        );
        assert!(app.needs_redraw);
        assert!(app.ctx.agents_scans.is_running(), "it goes on");

        app.update(Action::AgentsScanEnded);
        assert!(!app.ctx.agents_scans.is_running());
    }

    #[test]
    fn agents_scan_empty_answer_removes_only_its_own_view() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = two_projects_being_scanned(dir.path());
        let before = app.ctx.agent_views.clone();

        app.update(scan_answer(&app, OBS_ALIAS, Default::default()));

        assert!(!app.ctx.agent_views.contains_key(OBS_ALIAS));
        assert_eq!(app.ctx.agent_views["other"], before["other"]);
        assert!(app.needs_redraw);
    }

    #[test]
    fn agents_scan_answer_for_a_removed_or_moved_project_is_dropped() {
        let dir = tempfile::tempdir().expect("temp dir");
        for moved in [false, true] {
            let (mut app, _rx) = two_projects_being_scanned(dir.path());
            app.ctx.agents_scans.forget("other");
            let late = live_executor_scan(&app, "other");
            let mut fresh = app.ctx.config.clone();
            if moved {
                let project = fresh.projects.get_mut("other").expect("registered");
                project.path = dir.path().join("elsewhere");
            } else {
                fresh.projects.remove("other");
            }
            app.ctx.adopt_config(fresh);
            app.needs_redraw = false;

            app.update(late);
            assert!(!app.ctx.agent_views.contains_key("other"), "{moved}");
            assert!(!app.ctx.agents_scans.has_answered("other"), "{moved}");
            assert!(!app.needs_redraw, "{moved}");

            if moved {
                app.update(live_executor_scan(&app, "other"));
                assert!(app.ctx.agent_views.contains_key("other"), "the new folder");
                assert!(app.ctx.agents_scans.has_answered("other"));
            }
        }
    }

    /// The first answer is joined with the state when it arrives, without another scan.
    #[tokio::test]
    async fn agents_scan_answer_before_the_state_is_joined_with_it() {
        for initial in [true, false] {
            let dir = tempfile::tempdir().expect("temp dir");
            let (mut app, _rx) = obs_app(dir.path());
            app.update(live_executor_scan(&app, OBS_ALIAS));
            app.update(Action::AgentsScanEnded);
            let view = &app.ctx.agent_views[OBS_ALIAS];
            assert_eq!(view.agents.len(), 1, "shown at once");
            assert!(view.waves.is_empty(), "main's plans are not known yet");

            let alias = OBS_ALIAS.to_string();
            let mut state = wave_state();
            state.project_root = dir.path().to_path_buf();
            app.update(if initial {
                Action::InitialStateLoaded {
                    alias,
                    state: Box::new(state),
                }
            } else {
                Action::ProjectStateLoaded {
                    alias,
                    state: Box::new(state),
                    digest: None,
                }
            });
            assert_eq!(app.ctx.agent_views[OBS_ALIAS].waves.len(), 2);
            assert!(!app.ctx.agents_scans.is_running(), "no second scan");
            let screen = render_top_screen(&app);
            assert!(screen.contains("w2/2 \u{2219} 1 run"), "{screen}");
        }
    }

    #[test]
    fn agents_scan_answer_kept_for_the_state_goes_with_the_project() {
        let dir = tempfile::tempdir().expect("temp dir");
        for moved in [false, true] {
            let (mut app, _rx) = obs_app(dir.path());
            app.update(live_executor_scan(&app, OBS_ALIAS));
            let mut fresh = app.ctx.config.clone();
            let project = fresh.projects.remove(OBS_ALIAS).expect("registered");
            app.ctx.adopt_config(fresh.clone());
            if moved {
                let path = dir.path().join("elsewhere");
                let project = crate::config::RegisteredProject { path, ..project };
                fresh.projects.insert(OBS_ALIAS.to_string(), project);
                app.ctx.adopt_config(fresh);
            }
            assert!(app.ctx.agents_scans.take_early(OBS_ALIAS).is_none());
        }
        // Backstop for a removal that bypasses the adoption.
        let (mut app, _rx) = obs_app(dir.path());
        app.update(live_executor_scan(&app, OBS_ALIAS));
        app.ctx.config.projects.remove(OBS_ALIAS);
        app.prune_driver_maps();
        assert!(app.ctx.agents_scans.take_early(OBS_ALIAS).is_none());
    }

    /// What a panic outside all projects leaves: the end without an answer.
    #[tokio::test]
    async fn agents_scan_end_alone_keeps_every_view() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = two_projects_being_scanned(dir.path());
        let before = app.ctx.agent_views.clone();

        app.update(Action::AgentsScanEnded);

        assert_eq!(app.ctx.agent_views, before);
        assert!(!app.needs_redraw);
        assert!(!app.ctx.agents_scans.is_running());
        twenty_ticks(&mut app);
        assert!(app.ctx.agents_scans.is_running(), "the next one can start");
    }

    #[test]
    fn an_unchanged_agents_scan_does_not_request_a_redraw() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.ctx
            .project_states
            .insert(OBS_ALIAS.to_string(), wave_state());

        app.needs_redraw = false;
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert!(
            app.needs_redraw,
            "control arm: the first scan with an agent changes the map"
        );

        app.needs_redraw = false;
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert!(
            !app.needs_redraw,
            "the same scan applied again must not repaint the frame"
        );
    }

    #[test]
    fn an_agents_scan_for_an_unregistered_alias_is_dropped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());

        app.update(live_executor_scan(&app, "gone"));

        assert!(
            app.ctx.agent_views.is_empty(),
            "an alias the registry does not hold must not come back through a scan"
        );

        // Control arm: the same scan for the registered alias does land.
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert_eq!(
            app.ctx.agent_views.keys().collect::<Vec<_>>(),
            vec![OBS_ALIAS]
        );
    }

    #[test]
    fn a_project_with_no_agent_rows_gets_no_view() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert!(app.ctx.agent_views.contains_key(OBS_ALIAS));

        // The agents ended: the scan reports the project with nothing in it.
        app.needs_redraw = false;
        app.update(scan_answer(&app, OBS_ALIAS, Default::default()));

        assert!(app.ctx.agent_views.is_empty());
        assert!(app.needs_redraw, "the row reverts, so the frame repaints");
    }

    const WAITING: &str = "Waiting to scan worktrees \u{2026}";
    const SCANNING: &str = "Scanning worktrees \u{2026}";

    /// Give `alias` a roadmap of two phases and open it on `tab`, above whatever is open.
    fn open_two_phases(app: &mut App, alias: &str, tab: DetailSubView) {
        let dir = tempfile::tempdir().expect("temp dir");
        let roadmap = "# Roadmap\n\n## Phases\n\n- [ ] **Phase 5: Beta** - a\n\
                       - [ ] **Phase 6: Later** - b\n";
        std::fs::write(dir.path().join("ROADMAP.md"), roadmap).expect("roadmap");
        let state = crate::state_reader::parse_project_state(dir.path());
        app.ctx.project_states.insert(alias.to_string(), state);
        let screen = crate::ui::screens::detail::DetailScreen::opened_on(
            alias.to_string(),
            tab,
            &mut app.ctx,
        );
        app.screen_stack.push(Box::new(screen));
    }

    /// The row right below the last phase of the Phases list.
    fn row_below_the_phases(app: &App) -> String {
        let drawn = render_top_screen(app);
        let last = drawn.lines().position(|row| row.contains("P6: Later"));
        let last = last.unwrap_or_else(|| panic!("no last phase:\n{drawn}"));
        drawn.lines().nth(last + 1).unwrap_or_default().to_string()
    }

    fn has_scan_line(app: &App) -> bool {
        let drawn = render_top_screen(app);
        drawn.contains("to scan worktrees") || drawn.contains("Scanning ")
    }

    /// Whether the next tick asks for a redraw of the frame that is on screen now.
    fn tick_redraws(app: &mut App) -> bool {
        render_top_screen(app);
        app.needs_redraw = false;
        app.update(Action::Tick);
        app.needs_redraw
    }

    fn twenty_ticks(app: &mut App) {
        for _ in 0..20 {
            app.update(Action::Tick);
        }
    }

    #[tokio::test]
    async fn scan_line_shows_below_the_phases_until_the_first_result() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::Pipeline);
        let row = row_below_the_phases(&app);
        assert!(row.contains(WAITING), "{row:?}");

        twenty_ticks(&mut app);
        let scan = next_agents_scan(&mut rx, std::time::Duration::from_secs(60))
            .await
            .expect("the scan ends");
        let [answer, end] = scan.try_into().expect("one answer, then the end");
        let row = row_below_the_phases(&app);
        assert!(row.contains(SCANNING), "{row:?}");

        app.needs_redraw = false;
        app.update(answer);
        assert!(app.needs_redraw, "the line has to leave the screen");
        assert!(!has_scan_line(&app));
        assert!(app.ctx.agent_views.is_empty(), "nothing to show, no view");

        app.update(end);
        twenty_ticks(&mut app);
        assert!(app.ctx.agents_scans.is_running(), "a rescan runs");
        assert!(!has_scan_line(&app));
    }

    #[tokio::test]
    async fn scan_line_shows_on_the_roadmap_until_the_first_result() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::RoadmapViz);
        assert!(render_top_screen(&app).contains(WAITING));
        assert!(tick_redraws(&mut app));

        twenty_ticks(&mut app);
        app.needs_redraw = false;
        app.update(scan_answer(&app, OBS_ALIAS, Default::default()));
        assert!(app.needs_redraw);
        assert!(!has_scan_line(&app));
        assert!(!tick_redraws(&mut app));
    }

    #[tokio::test]
    async fn scan_line_goes_when_the_scan_panicked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::Pipeline);
        twenty_ticks(&mut app);
        assert!(has_scan_line(&app));

        // A project whose scan panicked answers with nothing.
        app.needs_redraw = false;
        app.update(scan_answer(&app, OBS_ALIAS, Default::default()));
        assert!(app.needs_redraw);
        assert!(!has_scan_line(&app));
    }

    #[tokio::test]
    async fn scan_line_needs_an_event_sender() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::Pipeline);
        assert!(has_scan_line(&app), "control arm: with a sender");

        app.ctx.event_tx = None;
        assert!(!has_scan_line(&app));
        assert!(!tick_redraws(&mut app));
    }

    #[tokio::test]
    async fn scan_line_comes_back_for_an_added_or_moved_project() {
        const OTHER: &str = "other";
        let dirs = [(); 3].map(|()| tempfile::tempdir().expect("temp dir"));
        let [old, new, other] = dirs.each_ref().map(|dir| dir.path());
        let (mut app, _rx) = obs_app(old);
        let answer = |app: &mut App| {
            let aliases: Vec<String> = app.ctx.config.projects.keys().cloned().collect();
            for alias in aliases {
                app.update(scan_answer(app, &alias, Default::default()));
            }
            app.update(Action::AgentsScanEnded);
        };
        // The line on the Phases tab of `alias`, whose state the adoption may have dropped.
        let shows = |app: &mut App, alias: &str| {
            open_two_phases(app, alias, DetailSubView::Pipeline);
            let shows = has_scan_line(app);
            app.screen_stack.pop();
            shows
        };
        twenty_ticks(&mut app);
        answer(&mut app);
        assert!(!shows(&mut app, OBS_ALIAS));

        // A new alias, and the same one removed and added again.
        let without = app.ctx.config.clone();
        let mut with = without.clone();
        let entry = registered(other, "2026-01-01");
        with.projects.insert(OTHER.to_string(), entry);
        for _ in 0..2 {
            app.ctx.adopt_config(with.clone());
            assert!(shows(&mut app, OTHER));
            assert!(!shows(&mut app, OBS_ALIAS), "it has had its answer");
            twenty_ticks(&mut app);
            answer(&mut app);
            assert!(!shows(&mut app, OTHER));
            app.ctx.adopt_config(without.clone());
        }

        // Another path, while a scan of the old one runs.
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert!(app.ctx.agent_views.contains_key(OBS_ALIAS));
        twenty_ticks(&mut app);
        let late = live_executor_scan(&app, OBS_ALIAS);
        move_project_to(&mut app, new);
        assert!(
            !app.ctx.agent_views.contains_key(OBS_ALIAS),
            "the old path's view goes at once"
        );
        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::Pipeline);
        assert!(row_below_the_phases(&app).contains(WAITING));
        app.update(late);
        app.update(Action::AgentsScanEnded);
        assert!(row_below_the_phases(&app).contains(WAITING));
        assert!(!app.ctx.agent_views.contains_key(OBS_ALIAS));

        twenty_ticks(&mut app);
        app.update(live_executor_scan(&app, OBS_ALIAS));
        assert!(!has_scan_line(&app));
        assert!(app.ctx.agent_views.contains_key(OBS_ALIAS));
    }

    #[tokio::test]
    async fn scan_line_repaints_on_the_tick_only_while_it_is_drawn() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        assert!(!tick_redraws(&mut app), "the dashboard");

        open_two_phases(&mut app, OBS_ALIAS, DetailSubView::Pipeline);
        assert!(tick_redraws(&mut app), "the line is on screen");

        let help = crate::ui::screens::help::HelpScreen::new();
        app.screen_stack.push(Box::new(help));
        assert!(!tick_redraws(&mut app), "the help is on top");
        app.screen_stack.pop();

        let tabs = &mut app.ctx.detail_sub_view_per_project;
        tabs.insert(OBS_ALIAS.to_string(), DetailSubView::Backlog);
        assert!(!tick_redraws(&mut app), "another tab");
        let tabs = &mut app.ctx.detail_sub_view_per_project;
        tabs.insert(OBS_ALIAS.to_string(), DetailSubView::Pipeline);
        assert!(tick_redraws(&mut app));

        // A focused Waves pane takes the whole tab of a narrow terminal.
        let state = app.ctx.project_states.get_mut(OBS_ALIAS).expect("a state");
        let inference = wave_state().phase_disk_statuses["13"].clone();
        state.phase_disk_statuses.insert("5".to_string(), inference);
        let narrow_tick = |app: &mut App| {
            render_top_screen_at(app, 80, 24);
            app.needs_redraw = false;
            app.update(Action::Tick);
            app.needs_redraw
        };
        assert!(narrow_tick(&mut app), "the list is beside the pane");
        press(&mut app, KeyCode::Right);
        assert!(!render_top_screen_at(&app, 80, 24).contains("P6: Later"));
        assert!(!narrow_tick(&mut app), "no list, no line");
        press(&mut app, KeyCode::Left);
        assert!(narrow_tick(&mut app));

        app.ctx.agents_scans.mark_answered(OBS_ALIAS);
        assert!(!tick_redraws(&mut app), "the first result is in");
    }

    fn mouse_app(aliases: &[&str]) -> App {
        use crate::config::RegisteredProject;
        let mut app = App::new_for_test();
        for alias in aliases {
            app.ctx.config.projects.insert(
                (*alias).to_string(),
                RegisteredProject {
                    path: PathBuf::from("/nonexistent").join(alias),
                    added: "2026-09-26".to_string(),
                    driver_opt_in: None,
                    extra: Default::default(),
                },
            );
        }
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));
        app
    }

    /// Draw the app exactly as the binary does and return the terminal row that
    /// shows `needle`.
    fn mouse_draw_and_find(app: &mut App, needle: &str) -> u16 {
        use ratatui::backend::TestBackend;
        let mut terminal =
            ratatui::Terminal::new(TestBackend::new(100, 30)).expect("TestBackend terminal");
        terminal
            .draw(|frame| crate::ui::render(frame, app))
            .expect("draw");
        let buf = terminal.backend().buffer().clone();
        (0..30u16)
            .find(|&y| {
                (0..100u16)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .contains(needle)
            })
            .expect("the row is drawn")
    }

    fn left_press(column: u16, row: u16) -> Action {
        Action::Mouse(crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    #[test]
    fn mouse_toggle_key_flips_capture_and_says_so() {
        let mut app = App::new_for_test();
        assert!(app.mouse_capture, "the default config turns capture on");
        press(&mut app, KeyCode::Char('M'));
        assert!(!app.mouse_capture);
        let msg = app
            .ctx
            .status_message
            .as_ref()
            .map(|(m, _)| m.clone())
            .unwrap_or_default();
        assert!(msg.contains("Mouse off"), "{msg}");
        press(&mut app, KeyCode::Char('M'));
        assert!(app.mouse_capture);
        let msg = app
            .ctx
            .status_message
            .as_ref()
            .map(|(m, _)| m.clone())
            .unwrap_or_default();
        assert!(msg.contains("Shift+drag"), "{msg}");

        // In the `/` search, `M` is text.
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('M'));
        assert_eq!(app.ctx.filter_text, "M");
        assert!(app.mouse_capture, "a typed M must not toggle capture");
    }

    #[test]
    fn mouse_preference_false_starts_with_capture_off() {
        let mut config = Config::new();
        config.preferences.mouse = false;
        let app = App::from_config(config, PathBuf::from("/nonexistent/config.json"));
        assert!(!app.mouse_capture);
    }

    #[test]
    fn mouse_events_are_ignored_while_capture_is_off() {
        let mut app = mouse_app(&["proja", "projb", "projc"]);
        let row = mouse_draw_and_find(&mut app, "projc");
        app.mouse_capture = false;
        app.update(left_press(5, row));
        assert_eq!(app.ctx.table_state.selected(), Some(0));
        // And with capture on, the same press selects it.
        app.mouse_capture = true;
        app.update(left_press(5, row));
        assert_eq!(app.ctx.table_state.selected(), Some(2));
    }

    #[test]
    fn launch_target_open_project_view_puts_the_detail_view_on_top() {
        let mut app = mouse_app(&["proja", "projb", "projc"]);
        assert!(app.open_project_view("projb"), "a registered alias opens");
        assert_eq!(app.screen_stack.len(), 2, "overview + project view");
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some(crate::ui::screens::detail::DetailScreen::NAME)
        );
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("projb"));
    }

    #[test]
    fn launch_target_esc_matches_a_drilled_in_detail_view() {
        fn esc_presses_to_overview(app: &mut App) -> usize {
            let mut presses = 0;
            while app.screen_stack.len() > 1 && presses < 5 {
                press(app, KeyCode::Esc);
                presses += 1;
            }
            presses
        }

        let mut launched = mouse_app(&["proja", "projb", "projc"]);
        assert!(launched.open_project_view("projb"));

        let mut drilled = mouse_app(&["proja", "projb", "projc"]);
        press(&mut drilled, KeyCode::Char('j'));
        press(&mut drilled, KeyCode::Enter);
        assert_eq!(drilled.screen_stack.len(), 2, "j + Enter drilled in");

        let launched_presses = esc_presses_to_overview(&mut launched);
        let drilled_presses = esc_presses_to_overview(&mut drilled);
        assert_eq!(launched.screen_stack.len(), 1, "Esc reached the overview");
        assert_eq!(drilled.screen_stack.len(), 1, "Esc reached the overview");
        assert_eq!(
            launched_presses, drilled_presses,
            "a launched project view must take exactly as many Esc presses as a drilled-in one"
        );
        for app in [&launched, &drilled] {
            assert_eq!(app.ctx.table_state.selected(), Some(1));
            assert_eq!(app.ctx.selected_alias().as_deref(), Some("projb"));
        }
    }

    #[test]
    fn launch_target_open_project_view_refuses_an_absent_alias() {
        let mut app = mouse_app(&["proja", "projb", "projc"]);
        assert!(!app.open_project_view("absent"));
        assert_eq!(app.screen_stack.len(), 1, "nothing was pushed");
    }

    #[test]
    fn mouse_app_turns_a_quick_second_press_into_enter() {
        let mut app = mouse_app(&["proja", "projb", "projc"]);
        let row = mouse_draw_and_find(&mut app, "projc");
        app.update(left_press(5, row));
        app.update(left_press(5, row));
        assert_eq!(
            app.screen_stack.len(),
            2,
            "the double-click opened the detail view"
        );
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("detail")
        );

        // A key between the two presses prevents the double.
        let mut app = mouse_app(&["proja", "projb", "projc"]);
        let row = mouse_draw_and_find(&mut app, "projc");
        app.update(left_press(5, row));
        press(&mut app, KeyCode::Char('j'));
        app.update(left_press(5, row));
        assert_eq!(app.screen_stack.len(), 1);
        assert_eq!(app.ctx.table_state.selected(), Some(2));
    }

    /// Says `running` but its lock is not held (the launcher died); heartbeats are fresh.
    #[cfg(unix)]
    fn write_dead_launcher_run(root: &std::path::Path, run_id: &str) {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, RunStatus, DRIVER_RUNS_REL,
        };
        let run_dir = root.join(DRIVER_RUNS_REL).join(run_id);
        std::fs::create_dir_all(&run_dir).expect("run dir");
        let mut frontmatter = parse_driver_frontmatter(include_str!(
            "../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        frontmatter.run_id = run_id.to_string();
        frontmatter.status = RunStatus::Running;
        frontmatter.status_reason = None;
        frontmatter.launches = 1;
        crate::ui::screens::driver_run::refresh_heartbeats(&mut frontmatter);
        std::fs::write(
            run_dir.join("DIRECTION.md"),
            format!(
                "{}{}",
                frontmatter.emit(),
                crate::driver_templates::DIRECTION_TEMPLATE
            ),
        )
        .expect("DIRECTION.md");
    }

    /// An `App` with two registered projects, `alpha` and `beta`, rooted at the given
    /// directories.
    #[cfg(unix)]
    fn two_project_app(alpha: &std::path::Path, beta: &std::path::Path) -> App {
        use crate::config::RegisteredProject;
        let mut app = App::new_for_test();
        for (alias, root) in [("alpha", alpha), ("beta", beta)] {
            app.ctx.config.projects.insert(
                alias.to_string(),
                RegisteredProject {
                    path: root.to_path_buf(),
                    added: "2026-07-29".to_string(),
                    driver_opt_in: None,
                    extra: Default::default(),
                },
            );
        }
        app.ctx.recompute_filtered_aliases();
        app
    }

    /// A dead launcher run shows `✗ ` on its row and is the only row `//h` lists; unchanged with
    /// the flag off.
    #[cfg(unix)]
    #[tokio::test]
    async fn launcher_marker_a_crashed_run_lights_the_badge_and_the_h_filter() {
        let alpha = tempfile::tempdir().expect("alpha dir");
        let beta = tempfile::tempdir().expect("beta dir");
        write_dead_launcher_run(alpha.path(), LAUNCHER_RUN);
        let mut app = two_project_app(alpha.path(), beta.path());

        // Before the first scan lands nothing is guessed: no badge, nothing listed.
        app.ctx.filter_text = "/h".to_string();
        app.ctx.recompute_filtered_aliases();
        assert!(app.ctx.filtered_aliases.is_empty());
        assert_eq!(
            crate::ui::screens::normal::row_badge(&app.ctx, "alpha"),
            None
        );

        let markers = launcher_markers_for(&app.ctx.config.projects, std::time::SystemTime::now());
        app.update(Action::LauncherMarkersRescanned {
            launcher_markers: markers,
        });

        let badge = crate::ui::screens::normal::row_badge(&app.ctx, "alpha").expect("a badge");
        assert_eq!(badge.glyph, "\u{2717} ");
        assert_eq!(badge.color, ratatui::style::Color::Red);
        assert_eq!(badge.modifier, ratatui::style::Modifier::BOLD);
        assert_eq!(
            crate::ui::screens::normal::row_badge(&app.ctx, "beta"),
            None
        );
        // The handler recomputed the filtered rows when the marker moved.
        assert_eq!(app.ctx.filtered_aliases, vec!["alpha".to_string()]);
        assert!(app.ctx.needs_attention_for("alpha"));
        assert!(!app.ctx.needs_attention_for("beta"));

        // Flag off: no launcher surface, so neither the badge nor the filter changes.
        app.ctx.experimental = false;
        app.ctx.recompute_filtered_aliases();
        assert_eq!(
            crate::ui::screens::normal::row_badge(&app.ctx, "alpha"),
            None
        );
        assert!(app.ctx.filtered_aliases.is_empty());
        assert!(!app.ctx.needs_attention_for("alpha"));
    }

    /// On the twentieth tick with the flag on the scan carries the marker and no second scan starts
    /// before it is applied; flag off, nothing is read.
    #[cfg(unix)]
    #[tokio::test]
    async fn launcher_marker_the_slow_tick_scans_only_with_the_flag_on() {
        use std::time::{Duration, Instant};
        let alpha = tempfile::tempdir().expect("alpha dir");
        let beta = tempfile::tempdir().expect("beta dir");
        write_dead_launcher_run(alpha.path(), LAUNCHER_RUN);
        let mut app = two_project_app(alpha.path(), beta.path());
        let mut rx = connect(&mut app);
        let due_tick = |app: &mut App| {
            app.session_poll_counter = 19;
            app.update(Action::Tick);
        };

        app.ctx.experimental = false;
        due_tick(&mut app);
        assert!(!app.marker_scan_in_flight, "no scan with the flag off");

        app.ctx.experimental = true;
        due_tick(&mut app);
        due_tick(&mut app);
        assert!(app.marker_scan_in_flight);
        let mut scans = Vec::new();
        let limit = Instant::now() + Duration::from_secs(20);
        while scans.is_empty() {
            assert!(Instant::now() < limit, "the slow tick scans the markers");
            tokio::time::sleep(Duration::from_millis(10)).await;
            while let Ok(action) = rx.try_recv() {
                if matches!(action, Action::LauncherMarkersRescanned { .. }) {
                    scans.push(action);
                }
            }
        }
        assert_eq!(scans.len(), 1, "one scan at a time");
        let Some(Action::LauncherMarkersRescanned { launcher_markers }) = scans.pop() else {
            unreachable!()
        };
        assert_eq!(
            launcher_markers.get("alpha").and_then(|m| m.class),
            Some(crate::ui::screens::driver_run::MarkerClass::Crashed)
        );
        assert_eq!(launcher_markers.get("beta").and_then(|m| m.class), None);
        app.update(Action::LauncherMarkersRescanned { launcher_markers });
        assert!(!app.marker_scan_in_flight, "the answer allows the next one");
    }

    /// While an answer is out, slow ticks start no second scan. The whole list of answers is
    /// compared, so an unguarded new scan fails too. An answer left in the channel stands for a
    /// hung scan.
    #[tokio::test]
    async fn the_slow_tick_starts_no_scan_while_its_last_one_runs() {
        use std::time::{Duration, Instant};

        /// The actions that arrive until each of `names` was seen, at most 20 s, and those
        /// of another `more` after that.
        async fn collect(
            rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
            names: &[&str],
            more: Duration,
        ) -> Vec<Action> {
            let mut seen: Vec<Action> = Vec::new();
            let mut until = Instant::now() + Duration::from_secs(20);
            let mut complete = false;
            while Instant::now() < until {
                while let Ok(action) = rx.try_recv() {
                    seen.push(action);
                }
                if !complete && names.iter().all(|n| seen.iter().any(|a| a.name() == *n)) {
                    complete = true;
                    until = Instant::now() + more;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            seen
        }
        fn sorted_names(actions: &[Action]) -> Vec<&'static str> {
            let mut names: Vec<_> = actions.iter().map(Action::name).collect();
            names.sort_unstable();
            names
        }

        const SCANS: [&str; 5] = [
            "AgentsScanEnded",
            "AgentsScanned",
            "LauncherMarkersRescanned",
            "SessionsDetected",
            "reload registry",
        ];
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let hung_listing = std::sync::Arc::new(());
        app.ctx
            .view_cache
            .entry(OBS_ALIAS.to_string())
            .or_default()
            .launcher_listing = std::sync::Arc::downgrade(&hung_listing);
        let slow_tick = |app: &mut App| {
            app.session_poll_counter = 19;
            app.update(Action::Tick);
        };

        for _ in 0..3 {
            slow_tick(&mut app);
        }
        let answers = collect(&mut rx, &SCANS, Duration::from_millis(500)).await;
        assert_eq!(
            sorted_names(&answers),
            SCANS,
            "three slow ticks start each scan once, and no listing beside the hung one"
        );

        // Never the real `SessionsDetected`: its handler would register this machine's projects.
        app.update(Action::LauncherMarkersRescanned {
            launcher_markers: HashMap::new(),
        });
        app.update(Action::AgentsScanEnded);
        app.update(Action::SessionsDetected { sessions: vec![] });
        for action in answers {
            if matches!(action, Action::BackgroundDone(_)) {
                app.update(action);
            }
        }
        drop(hung_listing);
        slow_tick(&mut app);
        let expected = [&SCANS[..], &["LauncherRunsRefreshed"]].concat();
        let again = sorted_names(&collect(&mut rx, &expected, Duration::ZERO).await);
        for scan in expected {
            assert!(
                again.contains(&scan),
                "a scan that ended allows the next {scan}: {again:?}"
            );
        }
    }

    /// The listing's thread alone holds the mark; retried because it can end first.
    #[test]
    fn a_running_listing_is_marked_until_its_thread_ends() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().expect("temp dir");
        launcher_project(dir.path());
        let (mut app, _rx) = obs_app(dir.path());
        let running = |app: &App| {
            app.ctx.view_cache[OBS_ALIAS]
                .launcher_listing
                .strong_count()
        };

        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            app.ctx.schedule_launcher_refresh(OBS_ALIAS, dir.path());
            if running(&app) > 0 {
                break;
            }
            assert!(Instant::now() < limit, "a running listing is marked");
        }
        let limit = Instant::now() + Duration::from_secs(20);
        while running(&app) > 0 {
            assert!(Instant::now() < limit, "an ended listing is not marked");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `SessionsDetected` starts one off-thread location resolution; the result
    /// arrives as `SessionLocationsResolved`, whose handler ends the run.
    #[tokio::test]
    async fn session_locations_resolve_after_sessions_detected_and_clear_the_in_flight_flag() {
        let mut app = App::new_for_test();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.ctx.event_tx = Some(tx);

        app.update(Action::SessionsDetected { sessions: vec![] });
        assert!(app.ctx.session_locations.in_flight, "set before the spawn");

        let resolved = loop {
            match tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
                .await
                .expect("a SessionLocationsResolved arrives")
                .expect("the channel stays open")
            {
                Action::SessionLocationsResolved { locations } => break locations,
                _ => continue,
            }
        };
        assert!(resolved.is_empty());
        app.update(Action::SessionLocationsResolved {
            locations: resolved,
        });
        assert!(
            !app.ctx.session_locations.in_flight,
            "cleared by the handler"
        );
    }

    /// While a resolution is in flight a second `SessionsDetected` starts none,
    /// so a wedged multiplexer CLI cannot stack blocking threads.
    #[tokio::test]
    async fn session_locations_do_not_stack_while_one_is_in_flight() {
        let mut app = App::new_for_test();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.ctx.event_tx = Some(tx);
        app.ctx.session_locations.in_flight = true;

        app.update(Action::SessionsDetected { sessions: vec![] });

        let got = tokio::time::timeout(std::time::Duration::from_millis(200), async {
            loop {
                match rx.recv().await {
                    Some(Action::SessionLocationsResolved { .. }) => return true,
                    Some(_) => continue,
                    None => return false,
                }
            }
        })
        .await;
        assert!(got.is_err(), "no resolution was dispatched");
        assert!(
            app.ctx.session_locations.in_flight,
            "the flag is left alone"
        );
    }

    /// A `DriverRun` event off the Driver tab triggers one marker scan, no listing or re-parse;
    /// flag off, nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn launcher_marker_a_driver_run_event_off_the_tab_rescans_the_one_project() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_dead_launcher_run(dir.path(), LAUNCHER_RUN);
        let (mut app, mut rx) = obs_app(dir.path());
        app.ctx.recompute_filtered_aliases();
        app.ctx.table_state.select(Some(0));

        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        let mut scanned = None;
        while let Some(action) = next_action(&mut rx).await {
            match action {
                Action::LauncherMarkerScanned { .. } => {
                    scanned = Some(action);
                    break;
                }
                Action::LauncherRunsRefreshed { .. } | Action::LauncherRunRefreshed { .. } => {
                    panic!("the tab is closed: no launcher listing may be scheduled")
                }
                _ => {}
            }
        }
        app.update(scanned.expect("the marker scan reports"));
        let marker = app.ctx.view_cache[OBS_ALIAS]
            .launcher_marker
            .expect("a marker");
        assert_eq!(
            marker.class,
            Some(crate::ui::screens::driver_run::MarkerClass::Crashed)
        );
        assert!(!marker.any_live);
        assert_eq!(
            crate::ui::screens::normal::row_badge(&app.ctx, OBS_ALIAS).map(|b| b.glyph),
            Some("\u{2717} ")
        );
        assert_eq!(app.ctx.reparse_dispatches, 0);

        // Flag off: no launcher scan is scheduled at all.
        app.ctx.experimental = false;
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "no launcher surface, no scan");
    }

    /// With the Driver tab on top the refresh handlers recompute the marker from the
    /// rows they just stored, so no second listing is needed for the dashboard.
    #[cfg(unix)]
    #[tokio::test]
    async fn launcher_marker_the_open_tab_recomputes_the_marker_from_its_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_dead_launcher_run(dir.path(), LAUNCHER_RUN);
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());

        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS]
                .launcher_marker
                .and_then(|m| m.class),
            Some(crate::ui::screens::driver_run::MarkerClass::Crashed)
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        while let Ok(action) = rx.try_recv() {
            assert!(
                !matches!(action, Action::LauncherMarkerScanned { .. }),
                "the open tab needs no separate marker scan"
            );
        }
    }

    /// A late marker scan for a project that has since been removed leaves no cache
    /// entry behind, and one that changes nothing does not redraw.
    #[tokio::test]
    async fn launcher_marker_a_scan_for_an_unregistered_project_is_dropped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        let marker = crate::ui::screens::driver_run::LauncherMarker {
            class: Some(crate::ui::screens::driver_run::MarkerClass::Stale),
            any_live: true,
        };
        app.update(Action::LauncherMarkerScanned {
            alias: "gone".to_string(),
            marker,
        });
        assert!(!app.ctx.view_cache.contains_key("gone"));

        app.needs_redraw = false;
        app.update(Action::LauncherMarkerScanned {
            alias: OBS_ALIAS.to_string(),
            marker,
        });
        assert!(app.needs_redraw);
        app.needs_redraw = false;
        app.update(Action::LauncherMarkerScanned {
            alias: OBS_ALIAS.to_string(),
            marker,
        });
        assert!(!app.needs_redraw, "an unchanged marker repaints nothing");
    }

    /// Skips other actions. Linux and macOS only like its callers, or dead code elsewhere under `-D
    /// warnings`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn next_matching(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        pick: impl Fn(&Action) -> bool,
    ) -> Action {
        loop {
            match next_action(rx).await {
                Some(action) if pick(&action) => return action,
                Some(_) => {}
                None => panic!("the awaited action never arrived"),
            }
        }
    }

    /// A launcher run that is `running` in its frontmatter, with the template body, so
    /// `control: run` is both written and echoed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn write_live_run(root: &std::path::Path) -> (std::path::PathBuf, String) {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, RunStatus, DRIVER_RUNS_REL,
        };
        let run_dir = root.join(DRIVER_RUNS_REL).join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).expect("run dir");
        let mut frontmatter = parse_driver_frontmatter(include_str!(
            "../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        frontmatter.run_id = LAUNCHER_RUN.to_string();
        frontmatter.status = RunStatus::Running;
        frontmatter.status_reason = None;
        frontmatter.control = Some("run".to_string());
        crate::ui::screens::driver_run::refresh_heartbeats(&mut frontmatter);
        let block = frontmatter.emit();
        std::fs::write(
            run_dir.join("DIRECTION.md"),
            format!("{block}{}", crate::driver_templates::DIRECTION_TEMPLATE),
        )
        .expect("DIRECTION.md");
        (run_dir, block)
    }

    /// `c` then `p` writes `control: pause` to the body only, the status says written, and the
    /// header reads `pause (pending)`, never `paused`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_c_then_p_shows_pending() {
        use crate::driver::lock::{acquire_at, run_lock_path};
        let dir = tempfile::tempdir().expect("temp dir");
        let (run_dir, block) = write_live_run(dir.path());
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let _lock = acquire_at(&run_lock_path(&run_dir), LAUNCHER_RUN, std::process::id())
            .expect("the test takes the run lock");

        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("\u{29EB} running"), "a live run:\n{text}");
        assert!(!text.contains("(pending)"), "nothing pending yet:\n{text}");

        // `c` opens the chooser, `p` dispatches and pops.
        app.handle_key(KeyCode::Char('c'), KeyModifiers::NONE);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("driver_control")
        );
        let text = render_top_screen(&app);
        assert!(text.contains("control (now: run)>"), "{text}");
        app.handle_key(KeyCode::Char('p'), KeyModifiers::NONE);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("detail")
        );
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverSteerRequested { .. })
        })
        .await;
        app.update(request);
        let steered = next_matching(&mut rx, |a| matches!(a, Action::DriverSteered { .. })).await;
        let Action::DriverSteered { outcome, .. } = &steered else {
            unreachable!()
        };
        assert_eq!(
            *outcome,
            crate::driver::steer::SteerOutcome::Written {
                lock_timed_out: false
            }
        );
        app.update(steered);
        let (status, _) = app.ctx.status_message.clone().expect("a status message");
        assert_eq!(
            status,
            "control: pause written to DIRECTION.md. The driver applies it before its next dispatch."
        );

        // The write reached the body and only the body.
        let written = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let (fm, body) = crate::driver::direction::split_frontmatter(&written);
        assert_eq!(fm, Some(block.as_str()));
        assert_eq!(
            crate::driver::direction::parse_direction(body)
                .control
                .as_deref(),
            Some("pause")
        );

        // The finished write scheduled a re-read of the selected run: the header
        // shows the pending word, never `paused`.
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("pause (pending)"), "{text}");
        assert!(!text.contains("paused"), "{text}");
        assert!(!text.contains("stopped"), "{text}");
        assert_eq!(app.ctx.reparse_dispatches, 0, "no project re-parse");
    }

    /// Without the write primitive every steering request is refused and nothing written.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    #[test]
    fn launcher_steer_an_unsupported_platform_build_refuses_with_the_read_only_copy() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::DriverSteerRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            op: crate::driver::steer::SteerOp::SetControl("pause".to_string()),
        });
        assert_eq!(
            app.ctx.error_message.as_deref(),
            Some("read-only: steering needs Linux or macOS")
        );
    }

    /// No event channel: refused visibly, nothing written.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_without_an_event_channel_refuses_visibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (run_dir, block) = write_live_run(dir.path());
        let (mut app, rx) = obs_app(dir.path());
        drop(rx);
        app.ctx.event_tx = None;
        app.update(Action::DriverSteerRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            op: crate::driver::steer::SteerOp::SetControl("pause".to_string()),
        });
        let message = app.ctx.error_message.clone().expect("a visible refusal");
        assert!(message.contains("Nothing was written"), "{message}");
        let text = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        assert!(text.starts_with(&block));
        assert_eq!(
            crate::driver::direction::parse_direction(
                crate::driver::direction::split_frontmatter(&text).1
            )
            .control
            .as_deref(),
            Some("run")
        );
    }

    /// A run id that is not a plain directory name never names a directory.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_run_id_with_a_separator_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = obs_app(dir.path());
        app.update(Action::DriverSteerRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: "../escape".to_string(),
            op: crate::driver::steer::SteerOp::SetControl("pause".to_string()),
        });
        let message = app.ctx.error_message.clone().expect("a visible refusal");
        assert!(message.contains("not a run directory name"), "{message}");
        assert!(rx.try_recv().is_err(), "nothing was scheduled");
    }

    /// `a` on a parked item writes `- answer:` and `- hold: false` into its segment only; a park
    /// rule an answer does not lift is named.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_then_enter_answers_the_parked_item_and_warns_about_the_rule() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let run_dir = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        let before = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let (fm_before, body_before) = crate::driver::direction::split_frontmatter(&before);
        let ids_before: Vec<String> = crate::driver::steer::read_items(body_before)
            .into_iter()
            .map(|i| i.id)
            .collect();

        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        // The LOG recorded that I-01 parked by a rule an answer does not lift.
        {
            let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).expect("cache");
            cache.launcher_log.run_id = LAUNCHER_RUN.to_string();
            cache
                .launcher_log
                .park_rules
                .insert("I-01".to_string(), "gap-rounds".to_string());
        }

        app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("driver_answer")
        );
        let text = render_top_screen(&app);
        assert!(
            text.contains("I-01 is parked by gap-rounds: an answer alone will not resume it."),
            "{text}"
        );
        for ch in "raise the budget".chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("detail")
        );
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverSteerRequested { .. })
        })
        .await;
        app.update(request);
        let steered = next_matching(&mut rx, |a| matches!(a, Action::DriverSteered { .. })).await;
        app.update(steered);

        let (status, _) = app.ctx.status_message.clone().expect("a status message");
        assert!(
            status.starts_with("I-01 answered; gap-rounds parks it: [e] budget, [R] caps."),
            "{status}"
        );
        let after = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let (fm_after, body_after) = crate::driver::direction::split_frontmatter(&after);
        assert_eq!(fm_after, fm_before, "the tool block is byte-identical");
        let items = crate::driver::steer::read_items(body_after);
        assert_eq!(
            items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
            ids_before,
            "every item survives"
        );
        assert_eq!(items[0].answer.as_deref(), Some("raise the budget"));
        assert_eq!(items[0].hold.as_deref(), Some("false"));
        assert_eq!(items[1].answer, None, "the other item is untouched");
    }

    /// The Driver tab on an items run whose detail is loaded, and the run's DIRECTION.md.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn answer_fixture(
        root: &std::path::Path,
        extra_body: &str,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>, PathBuf) {
        write_items_run(root, extra_body);
        let (mut app, mut rx) = app_on_the_driver_tab(root);
        app.update(run_file_change(root, "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let direction = root
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN)
            .join("DIRECTION.md");
        (app, rx, direction)
    }

    /// Type `text` and Enter, and hand the request to the App.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn send_answer(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        text: &str,
    ) -> Action {
        for ch in text.chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.top_screen_name(), "detail", "the input closes at once");
        next_matching(rx, |a| matches!(a, Action::DriverSteerRequested { .. })).await
    }

    /// Run the write `request` asks for and return its outcome, not applied yet.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn steered(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        request: Action,
    ) -> Action {
        app.update(request);
        next_matching(rx, |a| matches!(a, Action::DriverSteered { .. })).await
    }

    /// Refused write (heading renamed): the answer returns with the reason.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_failed_answer_comes_back_with_its_text() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, direction) = answer_fixture(dir.path(), "").await;
        let before = std::fs::read_to_string(&direction).unwrap();

        app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        let request = send_answer(&mut app, &mut rx, "use the second socket").await;
        let renamed = before.replace("### I-01", "### I-41");
        assert_ne!(renamed, before);
        std::fs::write(&direction, renamed).unwrap();
        let outcome = steered(&mut app, &mut rx, request).await;
        app.update(outcome);

        assert_eq!(app.top_screen_name(), "driver_answer");
        let text = render_top_screen(&app);
        assert!(text.contains("use the second socket_"), "{text}");
        assert!(text.contains("Nothing was written: I-01"), "{text}");
        assert_eq!(app.ctx.error_message, None);

        std::fs::write(&direction, &before).unwrap();
        let request = send_answer(&mut app, &mut rx, "").await;
        let outcome = steered(&mut app, &mut rx, request).await;
        app.update(outcome);
        assert_eq!(app.top_screen_name(), "detail");
        let after = std::fs::read_to_string(&direction).unwrap();
        let body = crate::driver::direction::split_frontmatter(&after).1;
        let items = crate::driver::steer::read_items(body);
        assert_eq!(items[0].answer.as_deref(), Some("use the second socket"));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    type Move = fn(&mut App);

    /// The ways to leave the selected run of the Driver tab, each with the way back.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn elsewhere() -> [(&'static str, Move, Move); 3] {
        [
            (
                "another tab",
                |app| {
                    let tabs = &mut app.ctx.detail_sub_view_per_project;
                    tabs.insert(OBS_ALIAS.to_string(), DetailSubView::Queue);
                },
                |app| {
                    let tabs = &mut app.ctx.detail_sub_view_per_project;
                    tabs.insert(OBS_ALIAS.to_string(), DetailSubView::Driver);
                },
            ),
            (
                "another run",
                |app| {
                    let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
                    let mut other = cache.launcher_runs[0].clone();
                    other.0 = "20260101-other".to_string();
                    cache.launcher_runs.push(other);
                    cache.launcher_selected = 1;
                    cache.launcher_selected_id = Some("20260101-other".to_string());
                },
                |app| {
                    let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
                    cache.launcher_selected = 0;
                    cache.launcher_selected_id = Some(LAUNCHER_RUN.to_string());
                },
            ),
            (
                "another screen",
                |app| app.handle_key(KeyCode::Char('c'), KeyModifiers::NONE),
                |app| app.handle_key(KeyCode::Esc, KeyModifiers::NONE),
            ),
        ]
    }

    /// The failed answer's text waits for the next `a` on that item of that run; nothing on screen
    /// changes.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_failed_answer_waits_while_the_user_is_elsewhere() {
        use crate::driver::steer::SteerOutcome;
        for (place, leave, come_back) in elsewhere() {
            let dir = tempfile::tempdir().expect("temp dir");
            let extra = "\n### I-03 third thing\n\n- hold: true\n";
            let (mut app, mut rx, _) = answer_fixture(dir.path(), extra).await;
            app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
            let request = send_answer(&mut app, &mut rx, "use the second socket").await;
            let Action::DriverSteerRequested { alias, run_id, op } = request else {
                unreachable!()
            };
            leave(&mut app);
            let (screens, top) = (app.screen_stack.len(), app.top_screen_name().to_string());
            app.update(Action::DriverSteered {
                alias,
                run_id,
                op,
                outcome: SteerOutcome::Failed("disk full".to_string()),
            });
            assert_eq!(app.screen_stack.len(), screens, "{place}");
            assert_eq!(app.top_screen_name(), top, "{place}");
            let error = app.ctx.error_message.clone().expect("an error message");
            let kept = format!("Your answer to I-01 ({LAUNCHER_RUN}) is kept for [a]. ");
            assert!(error.starts_with(&kept), "{place}: {error}");
            assert!(error.contains("disk full"), "{place}: {error}");

            come_back(&mut app);
            // Another item opens empty.
            for _ in 0..2 {
                app.handle_key(KeyCode::Char(']'), KeyModifiers::NONE);
            }
            app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
            let text = render_top_screen(&app);
            assert!(text.contains("Answer I-03> _"), "{place}:\n{text}");
            app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
            for _ in 0..2 {
                app.handle_key(KeyCode::Char('['), KeyModifiers::NONE);
            }
            // The item of the answer opens with it, and after Esc empty again.
            for typed in ["use the second socket", ""] {
                app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
                let text = render_top_screen(&app);
                let row = format!("Answer I-01> {typed}_");
                assert!(text.contains(&row), "{place}:\n{text}");
                app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_written_answer_drops_its_draft() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _) = answer_fixture(dir.path(), "").await;
        app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        let request = send_answer(&mut app, &mut rx, "yes").await;
        let draft = |item: &str| (LAUNCHER_RUN.to_string(), item.to_string());
        let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
        for item in ["I-01", "I-02"] {
            cache.answer_drafts.insert(draft(item), "old".to_string());
        }
        let outcome = steered(&mut app, &mut rx, request).await;
        app.update(outcome);
        let drafts = &app.ctx.view_cache[OBS_ALIAS].answer_drafts;
        assert_eq!(drafts.keys().collect::<Vec<_>>(), [&draft("I-02")]);
    }

    /// `u` writes `hold: false` at once for the held cursor item, with no screen between.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_u_takes_the_held_item_off_hold() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "\n### I-03 third thing\n\n- hold: true\n");
        let run_dir = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        // Move the cursor from the parked I-01 to the held I-03.
        for _ in 0..2 {
            app.handle_key(KeyCode::Char(']'), KeyModifiers::NONE);
        }
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS]
                .launcher_item_cursor
                .as_deref(),
            Some("I-03")
        );
        app.handle_key(KeyCode::Char('u'), KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverSteerRequested { .. })
        })
        .await;
        app.update(request);
        let steered = next_matching(&mut rx, |a| matches!(a, Action::DriverSteered { .. })).await;
        app.update(steered);
        assert_eq!(
            app.ctx.status_message.clone().expect("a status message").0,
            "I-03 off hold. It applies at the next launch ([R])."
        );
        let text = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let items =
            crate::driver::steer::read_items(crate::driver::direction::split_frontmatter(&text).1);
        assert_eq!(items[2].id, "I-03");
        assert!(!items[2].is_on_hold());
    }

    /// A failed write is shown as an error that says nothing changed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_steer_a_refused_write_is_an_error_not_a_success() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_items_run(dir.path(), "");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.update(Action::DriverSteerRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            op: crate::driver::steer::SteerOp::Unhold {
                item: "I-77".to_string(),
            },
        });
        let steered = next_matching(&mut rx, |a| matches!(a, Action::DriverSteered { .. })).await;
        app.update(steered);
        let message = app.ctx.error_message.clone().expect("an error message");
        assert!(
            message.starts_with("Nothing was written: I-77"),
            "{message}"
        );
        assert!(app.ctx.status_message.is_none(), "not reported as success");
    }

    /// The path of run `LAUNCHER_RUN`'s edit temp under `root`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn edit_temp(root: &std::path::Path) -> PathBuf {
        root.join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN)
            .join(crate::driver::steer::EDIT_TEMP_NAME)
    }

    /// A launcher run holding a lint-clean body (so an edit applies without the
    /// confirmation), the tab open on it with its detail loaded.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn edit_fixture(
        root: &std::path::Path,
    ) -> (
        App,
        tokio::sync::mpsc::UnboundedReceiver<Action>,
        PathBuf,
        String,
    ) {
        let run_dir = root
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).unwrap();
        let block = crate::driver::steer::tests::write_run(
            &run_dir,
            &crate::driver::steer::tests::clean_body(),
        );
        let (mut app, mut rx) = app_on_the_driver_tab(root);
        app.update(run_file_change(root, "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        (app, rx, run_dir, block)
    }

    /// `e`, through the key handler and the App, until the editor would open: the
    /// temp exists, holds the body, and `pending_editor` names it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn open_the_editor(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
    ) -> PathBuf {
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        let request = next_matching(rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
        app.update(request);
        let ready = next_matching(rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        let (temp, line) = app.pending_editor.take().expect("the editor is requested");
        assert_eq!(line, None);
        temp
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_e_hands_the_body_only_temp_to_the_editor_and_applies_a_clean_save() {
        clean_save(
            false,
            "DIRECTION.md updated. It applies at the next launch ([R]).",
        )
        .await;
        clean_save(
            true,
            "DIRECTION.md updated. The driver re-reads it before its next dispatch.",
        )
        .await;
    }

    /// Edit and save a clean body, `live` with the run lock held, and expect `status`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn clean_save(live: bool, status: &str) {
        use crate::driver::lock::{acquire_at, run_lock_path};
        use crate::state_reader::driver_frontmatter::{parse_driver_frontmatter, RunStatus};
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, mut block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let _lock = live.then(|| {
            let mut frontmatter = parse_driver_frontmatter(&block).expect("the block parses");
            frontmatter.status = RunStatus::Running;
            block = frontmatter.emit();
            let text = format!("{block}{clean}");
            std::fs::write(run_dir.join("DIRECTION.md"), text).expect("DIRECTION.md");
            acquire_at(&run_lock_path(&run_dir), LAUNCHER_RUN, std::process::id())
                .expect("the test takes the run lock")
        });
        if live {
            app.update(run_file_change(dir.path(), "DIRECTION.md"));
            deliver_launcher_refresh(&mut app, &mut rx).await;
        }

        let temp = open_the_editor(&mut app, &mut rx).await;
        assert_eq!(temp, edit_temp(dir.path()));
        assert_eq!(std::fs::read_to_string(&temp).unwrap(), clean);
        let session = app.edit_sessions.get(&temp).expect("a session").clone();
        assert_eq!(session.base, clean);
        assert_eq!(session.run_dir, run_dir);

        // The editor's save is simulated: no process is spawned in src/.
        let edited = clean.replace("Prove the edit flow.", "Prove the edit flow twice.");
        std::fs::write(&temp, &edited).unwrap();
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);

        assert_eq!(app.ctx.status_message.clone().expect("status").0, status);
        let text = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let (fm, body) = crate::driver::direction::split_frontmatter(&text);
        assert_eq!(fm, Some(block.as_str()), "the tool block is byte-identical");
        assert_eq!(body, edited);
        assert!(!temp.exists(), "an applied temp is removed");
        assert!(app.edit_sessions.is_empty(), "and the session ends");
        // The run is re-read, so the new body shows without waiting for the watcher.
        assert!(matches!(
            next_matching(&mut rx, |a| matches!(
                a,
                Action::LauncherRunRefreshed { .. }
            ))
            .await,
            Action::LauncherRunRefreshed { .. }
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_save_that_changed_nothing_writes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
        let before = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let temp = open_the_editor(&mut app, &mut rx).await;
        // A GUI editor that returns at once looks exactly like this.
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        assert_eq!(
            app.ctx.status_message.clone().expect("status").0,
            "No changes to DIRECTION.md. Nothing was written."
        );
        assert!(!temp.exists());
        assert_eq!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap(),
            before
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_failed_editor_keeps_the_temp_and_writes_nothing() {
        for exit in [
            EditorExit::Failed("exit status: 1".to_string()),
            EditorExit::SpawnError("nano: No such file or directory (os error 2)".to_string()),
        ] {
            let dir = tempfile::tempdir().expect("temp dir");
            let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
            let before = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
            let temp = open_the_editor(&mut app, &mut rx).await;
            let edited = crate::driver::steer::tests::clean_body().replace("Prove it", "Mine");
            std::fs::write(&temp, &edited).unwrap();

            let status = match &exit {
                EditorExit::Failed(s) | EditorExit::SpawnError(s) => s.clone(),
                EditorExit::Success => unreachable!(),
            };
            app.after_editor(&temp, exit);
            assert_eq!(
                app.ctx.error_message.clone().expect("a message"),
                format!(
                    "The editor exited with {status}. Nothing was written. Your text is kept at {}.",
                    temp.display()
                )
            );
            assert!(temp.exists(), "the user's text is kept");
            assert_eq!(std::fs::read_to_string(&temp).unwrap(), edited);
            assert_eq!(
                std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap(),
                before,
                "nothing was written"
            );
            assert!(app.edit_sessions.is_empty());
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            while let Ok(action) = rx.try_recv() {
                assert!(
                    !matches!(action, Action::DriverEditDone { .. }),
                    "a failed editor dispatches no apply"
                );
            }
        }
    }

    /// Every editor, chooser or popup answer while the user is elsewhere: the text stays and the
    /// next `e` offers it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_late_answer_opens_nothing_and_says_so() {
        use crate::driver::steer::EditOutcome;
        type Answer = fn(PathBuf) -> Action;
        fn done(temp: PathBuf, outcome: EditOutcome) -> Action {
            Action::DriverEditDone {
                alias: OBS_ALIAS.to_string(),
                run_id: LAUNCHER_RUN.to_string(),
                temp,
                outcome,
            }
        }
        fn checked(problems: &[&str]) -> Action {
            Action::DriverNewRunChecked {
                alias: OBS_ALIAS.to_string(),
                run_id: LAUNCHER_RUN.to_string(),
                problems: problems.iter().map(ToString::to_string).collect(),
            }
        }
        const KEPT: &str = "your edit is kept, not applied: [e]";
        // The answer, its line, and what it opens when the run is on screen.
        let answers: [(&str, Answer, &str, &str); 8] = [
            (
                "ready",
                |temp| Action::DriverEditReady {
                    alias: OBS_ALIAS.to_string(),
                    run_id: LAUNCHER_RUN.to_string(),
                    temp,
                    base: crate::driver::steer::tests::clean_body(),
                },
                "editor not opened, you moved on: [e]",
                "detail",
            ),
            (
                "stale",
                |temp| Action::DriverEditStale {
                    alias: OBS_ALIAS.to_string(),
                    run_id: LAUNCHER_RUN.to_string(),
                    temp,
                },
                KEPT,
                "driver_edit_chooser",
            ),
            (
                "conflict",
                |temp| done(temp, EditOutcome::Conflict),
                KEPT,
                "driver_edit_chooser",
            ),
            (
                "insane",
                |temp| done(temp, EditOutcome::Insane),
                KEPT,
                "driver_edit_chooser",
            ),
            (
                "problems",
                |temp| done(temp, EditOutcome::LintProblems(vec!["one".to_string()])),
                KEPT,
                "driver_edit_confirm",
            ),
            (
                "checked",
                |_| checked(&[]),
                "no problems found, not launched: [R]",
                "driver_launch_form",
            ),
            (
                "checked with one problem",
                |_| checked(&["one"]),
                "check found 1 problem, not launched: [e]",
                "driver_lint_popup",
            ),
            (
                "checked with problems",
                |_| checked(&["one", "two"]),
                "check found 2 problems, not launched: [e]",
                "driver_lint_popup",
            ),
        ];
        for (answer, action, line, opens) in answers {
            let stay: (&str, Move, Move) = ("the same run", |_| {}, |_| {});
            for (at, (place, leave, _)) in [stay].into_iter().chain(elsewhere()).enumerate() {
                let case = format!("{answer}, {place}");
                let dir = tempfile::tempdir().expect("temp dir");
                let (mut app, mut rx, _, _) = edit_fixture(dir.path()).await;
                let temp = edit_temp(dir.path());
                std::fs::write(&temp, "my text").unwrap();
                let flow = (OBS_ALIAS.to_string(), LAUNCHER_RUN.to_string());
                if answer.starts_with("checked") {
                    app.new_run_flow.insert(flow);
                }
                leave(&mut app);
                let (screens, top) = (app.screen_stack.len(), top_screen_name(&app));
                app.update(action(temp.clone()));
                if at == 0 {
                    assert_eq!(top_screen_name(&app), opens, "{case}");
                    assert_eq!(app.pending_editor.is_some(), answer == "ready", "{case}");
                    continue;
                }
                assert_eq!(app.pending_editor, None, "{case}");
                assert_eq!(app.screen_stack.len(), screens, "{case}");
                assert_eq!(top_screen_name(&app), top, "{case}");
                let line = format!("{LAUNCHER_RUN}: {line}");
                assert_eq!(said(&app), Some(line.as_str()), "{case}");
                assert!(line.chars().count() <= 62, "{line}");
                assert!(app.new_run_flow.is_empty(), "{case}");
                assert_eq!(std::fs::read_to_string(&temp).unwrap(), "my text");
                if answer == "ready" {
                    continue;
                }

                // Back on the run, `e` finds the text.
                app.screen_stack.truncate(2);
                let tabs = &mut app.ctx.detail_sub_view_per_project;
                tabs.insert(OBS_ALIAS.to_string(), DetailSubView::Driver);
                let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
                cache.launcher_selected = 0;
                cache.launcher_selected_id = Some(LAUNCHER_RUN.to_string());
                app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
                for _ in 0..2 {
                    let next = next_matching(&mut rx, |a| {
                        matches!(
                            a,
                            Action::DriverEditRequested { .. } | Action::DriverEditStale { .. }
                        )
                    });
                    let next = next.await;
                    app.update(next);
                }
                assert_eq!(top_screen_name(&app), "driver_edit_chooser", "{case}");
            }
        }
    }

    /// The next `e` opens the prepared text, not as an old session, and checks its save against the
    /// body it came from.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_an_editor_that_did_not_open_opens_with_the_next_e() {
        for (place, leave, come_back) in elsewhere() {
            let dir = tempfile::tempdir().expect("temp dir");
            let (mut app, mut rx, run_dir, block) = edit_fixture(dir.path()).await;
            app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
            let request =
                next_matching(&mut rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
            app.update(request);
            leave(&mut app);
            let ready =
                next_matching(&mut rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
            app.update(ready);
            assert_eq!(app.pending_editor, None, "{place}");

            come_back(&mut app);
            app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
            let request =
                next_matching(&mut rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
            app.update(request);
            let (temp, line) = app.pending_editor.take().expect("the editor is requested");
            assert_eq!((&temp, line), (&edit_temp(dir.path()), None), "{place}");
            assert_eq!(app.top_screen_name(), "detail", "{place}");

            // The run was edited elsewhere since.
            let clean = crate::driver::steer::tests::clean_body();
            let theirs = clean.replace("Prove the edit flow.", "Something else.");
            std::fs::write(run_dir.join("DIRECTION.md"), format!("{block}{theirs}")).unwrap();
            let mine = clean.replace("Prove the edit flow.", "Mine.");
            std::fs::write(&temp, &mine).unwrap();
            app.after_editor(&temp, EditorExit::Success);
            let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
            app.update(done);
            assert_eq!(app.top_screen_name(), "driver_edit_chooser", "{place}");
            let direction = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
            assert!(direction.ends_with(&theirs), "{place}: {direction}");
            assert_eq!(std::fs::read_to_string(&temp).unwrap(), mine, "{place}");
        }
    }

    /// From the key to the answer the status line says what the Driver tab waits for.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_the_status_line_says_what_is_awaited() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('x'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverNewRunRequested { .. })
        });
        let request = request.await;
        app.update(request);
        assert_eq!(said(&app), Some("Creating the run..."));
        let created =
            next_matching(&mut rx, |a| matches!(a, Action::DriverNewRunCreated { .. })).await;
        app.update(created);
        let line = said(&app).unwrap_or_default().to_owned();
        assert!(line.starts_with("Created run "), "{line}");
        let ready = next_matching(&mut rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        assert_eq!(said(&app), Some(line.as_str()), "the run is still named");

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _, _) = edit_fixture(dir.path()).await;
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        let request =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
        app.update(request);
        assert_eq!(said(&app), Some("Opening DIRECTION.md..."));
        let ready = next_matching(&mut rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        assert_eq!(said(&app), None, "the answer removes it");
        let (temp, _) = app.pending_editor.take().expect("the editor is requested");
        std::fs::write(&temp, "no sections").unwrap();
        app.after_editor(&temp, EditorExit::Success);
        assert_eq!(said(&app), Some("Applying the edit..."));
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        assert_eq!(app.top_screen_name(), "driver_edit_chooser");
        assert_eq!(said(&app), None, "the answer removes it");
        app.handle_key(KeyCode::Char('r'), KeyModifiers::NONE);
        let request =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditReopen { .. })).await;
        app.update(request);
        assert_eq!(said(&app), Some("Opening DIRECTION.md..."));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_path_that_is_not_a_session_is_only_refreshed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _run_dir, _block) = edit_fixture(dir.path()).await;
        app.after_editor(&dir.path().join("notes.md"), EditorExit::Success);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            rx.try_recv().is_err(),
            "no apply for a file we did not prepare"
        );
        assert!(app.ctx.error_message.is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_conflict_opens_the_chooser_and_reopen_rebases_on_the_live_body() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let temp = open_the_editor(&mut app, &mut rx).await;
        let mine = clean.replace("Prove it", "My title");
        std::fs::write(&temp, &mine).unwrap();

        // Someone else saves while the editor is open.
        let racing = clean.replace("It works.", "It works!");
        crate::driver::direction::write_body(&run_dir, |_| racing.clone()).unwrap();

        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("driver_edit_chooser")
        );
        let text = render_top_screen(&app);
        assert!(
            text.contains("Not applied: DIRECTION.md changed while you were editing."),
            "{text}"
        );
        assert!(temp.exists(), "the user's text is kept");
        assert!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md"))
                .unwrap()
                .ends_with(&racing),
            "the other change stands"
        );

        // `r`: the kept text is opened again against the body as it is NOW.
        app.handle_key(KeyCode::Char('r'), KeyModifiers::NONE);
        let reopen = next_matching(&mut rx, |a| matches!(a, Action::DriverEditReopen { .. })).await;
        app.update(reopen);
        let ready = next_matching(&mut rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        let (reopened, _) = app.pending_editor.take().expect("the editor opens again");
        assert_eq!(reopened, temp);
        assert_eq!(
            app.edit_sessions[&temp].base, racing,
            "the live body is the new base"
        );
        assert_eq!(
            std::fs::read_to_string(&temp).unwrap(),
            mine,
            "the text is untouched"
        );

        // Saving now replaces the other change, which is what the chooser said.
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        let text = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        let (fm, body) = crate::driver::direction::split_frontmatter(&text);
        assert_eq!(fm, Some(block.as_str()));
        assert_eq!(body, mine);
        assert!(!temp.exists());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_discard_removes_only_the_temp() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let temp = open_the_editor(&mut app, &mut rx).await;
        std::fs::write(&temp, clean.replace("Prove it", "Mine")).unwrap();
        crate::driver::direction::write_body(&run_dir, |_| clean.replace("It works.", "Theirs"))
            .unwrap();
        let live = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);

        app.handle_key(KeyCode::Char('d'), KeyModifiers::NONE);
        let discard =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditDiscard { .. })).await;
        app.update(discard);
        let discarded =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditDiscarded { .. })).await;
        app.update(discarded);
        assert!(!temp.exists());
        assert_eq!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap(),
            live,
            "DIRECTION.md is untouched"
        );
        assert_eq!(
            app.ctx.status_message.clone().expect("status").0,
            "Discarded your edit. DIRECTION.md was not changed."
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_lint_problems_ask_first_and_y_applies() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let temp = open_the_editor(&mut app, &mut rx).await;
        // The template's placeholders are `driver check` problems.
        let placeholders = clean.replace(
            "Prove the edit flow.",
            "{one or two sentences: what this run is for}",
        );
        std::fs::write(&temp, &placeholders).unwrap();

        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("driver_edit_confirm")
        );
        let text = render_top_screen(&app);
        assert!(text.contains("Apply this edit?"), "{text}");
        assert!(text.contains("driver check found"), "{text}");
        assert!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md"))
                .unwrap()
                .ends_with(&clean),
            "nothing was written yet"
        );
        assert!(
            app.edit_sessions.contains_key(&temp),
            "the session waits for the answer"
        );

        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        let apply = next_matching(&mut rx, |a| matches!(a, Action::DriverEditApply { .. })).await;
        app.update(apply);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        assert!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md"))
                .unwrap()
                .ends_with(&placeholders),
            "applied anyway"
        );
        assert!(!temp.exists());
        assert!(app.edit_sessions.is_empty());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_declining_the_lint_confirmation_opens_the_chooser_and_keeps_the_temp() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let temp = open_the_editor(&mut app, &mut rx).await;
        std::fs::write(
            &temp,
            clean.replace(
                "Prove the edit flow.",
                "{one or two sentences: what this run is for}",
            ),
        )
        .unwrap();
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        app.handle_key(KeyCode::Char('n'), KeyModifiers::NONE);
        assert_eq!(
            app.screen_stack
                .last()
                .map(|s| s.name().to_string())
                .as_deref(),
            Some("driver_edit_chooser")
        );
        assert!(temp.exists());
        assert!(std::fs::read_to_string(run_dir.join("DIRECTION.md"))
            .unwrap()
            .ends_with(&clean));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_an_edit_without_the_section_headers_is_not_applied() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir, _block) = edit_fixture(dir.path()).await;
        let clean = crate::driver::steer::tests::clean_body();
        let temp = open_the_editor(&mut app, &mut rx).await;
        std::fs::write(&temp, clean.replace("## Items", "## Things")).unwrap();
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        let text = render_top_screen(&app);
        assert!(
            text.contains(
                "Not applied: the edited body is missing \"## Direction\" or \"## Items\"."
            ),
            "{text}"
        );
        assert!(temp.exists());
        assert!(std::fs::read_to_string(run_dir.join("DIRECTION.md"))
            .unwrap()
            .ends_with(&clean));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_a_temp_left_by_a_crashed_tui_is_never_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _run_dir, _block) = edit_fixture(dir.path()).await;
        let temp = edit_temp(dir.path());
        std::fs::write(&temp, "the user's unsaved text").unwrap();
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        let request =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
        app.update(request);
        let stale = next_matching(&mut rx, |a| matches!(a, Action::DriverEditStale { .. })).await;
        app.update(stale);
        assert!(app.pending_editor.is_none(), "no editor is opened");
        assert_eq!(
            std::fs::read_to_string(&temp).unwrap(),
            "the user's unsaved text"
        );
        let text = render_top_screen(&app);
        // The path is cut from the left to fit the row; its tail names the run.
        assert!(text.contains("A previous edit was not applied: "), "{text}");
        assert!(
            text.contains(&format!("{LAUNCHER_RUN}/.DIRECTION.md.edit.")),
            "{text}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_edit_apply_for_an_unknown_session_is_refused_visibly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx, _run_dir, _block) = edit_fixture(dir.path()).await;
        app.update(Action::DriverEditApply {
            temp: dir.path().join("nope"),
            accept_lint: true,
        });
        let message = app.ctx.error_message.clone().expect("a refusal");
        assert!(message.contains("no longer open"), "{message}");
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    #[test]
    fn launcher_edit_an_unsupported_platform_build_refuses_with_the_read_only_copy() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::DriverEditRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
        });
        assert_eq!(
            app.ctx.error_message.as_deref(),
            Some("read-only: steering needs Linux or macOS")
        );
        assert!(app.pending_editor.is_none());
    }

    /// A `static` because the seam is a `fn` pointer called on a `spawn_blocking` thread; tests
    /// filter by project path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    type RecordedLaunch = (crate::launcher::run::LaunchOptions, Option<PathBuf>);

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    static RECORDED_LAUNCHES: std::sync::Mutex<Vec<RecordedLaunch>> =
        std::sync::Mutex::new(Vec::new());

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fake_launch(
        options: &crate::launcher::run::LaunchOptions,
        config: Option<&Path>,
    ) -> Result<u32, crate::launcher::LauncherError> {
        RECORDED_LAUNCHES
            .lock()
            .expect("the recorder")
            .push((options.clone(), config.map(Path::to_path_buf)));
        Ok(4242)
    }

    /// A host that passes every check, with the minimum claude.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fake_detect_ready() -> crate::launcher::host::HostCaps {
        crate::launcher::host::HostCaps {
            missing: Vec::new(),
            claude_version: Some((2, 1, 295)),
            claude_problem: None,
            overlay: true,
        }
    }

    /// The launches the fake seam recorded for the project at `root`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn launches_for(root: &Path) -> Vec<RecordedLaunch> {
        RECORDED_LAUNCHES
            .lock()
            .expect("the recorder")
            .iter()
            .filter(|(options, _)| options.project == root)
            .cloned()
            .collect()
    }

    /// An `App` on the Driver tab over a crashed-looking launcher run holding a lint-clean
    /// body, with the fake launch seam and a host that passes, the run listed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn launch_fixture(
        root: &Path,
    ) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>, PathBuf) {
        let run_dir = root
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).unwrap();
        crate::driver::steer::tests::write_run(
            &run_dir,
            &crate::driver::steer::tests::clean_body(),
        );
        let (mut app, mut rx) = app_on_the_driver_tab(root);
        app.launch_seams = LaunchSeams {
            launch: fake_launch,
            detect: fake_detect_ready,
        };
        app.update(run_file_change(root, "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        (app, rx, run_dir)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn top_screen_name(app: &App) -> String {
        app.screen_stack
            .last()
            .map(|s| s.name().to_string())
            .unwrap_or_default()
    }

    /// `R`, through the key handler and the App, until the form has its host check.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn open_the_launch_form(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
    ) {
        app.handle_key(KeyCode::Char('R'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(app), "driver_launch_form");
        let request = next_matching(rx, |a| {
            matches!(a, Action::DriverLaunchPreflightRequested { .. })
        })
        .await;
        app.update(request);
        let preflighted =
            next_matching(rx, |a| matches!(a, Action::DriverLaunchPreflighted { .. })).await;
        app.update(preflighted);
    }

    /// `R` on a crashed run opens a prefilled form; `y` relaunches the same run id, sandboxed, with
    /// the recorded caps and registry path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_r_then_y_relaunches_the_same_run_through_the_seam() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _run_dir) = launch_fixture(dir.path()).await;

        // Before the host check answers, the form says so and `y` does nothing.
        app.handle_key(KeyCode::Char('R'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        let loading = render_top_screen(&app);
        assert!(loading.contains("Sandbox: Loading..."), "{loading}");
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_launch_form", "y is inert");
        assert!(launches_for(dir.path()).is_empty());
        // The first request is still in flight; its answer is for the same run.
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");

        open_the_launch_form(&mut app, &mut rx).await;
        let form = render_top_screen(&app);
        assert!(form.contains("Launch driver run"), "{form}");
        assert!(form.contains(LAUNCHER_RUN), "{form}");
        assert!(
            form.contains("dispatches      10"),
            "the recorded cap:\n{form}"
        );
        assert!(
            form.contains("minutes         90"),
            "the recorded cap:\n{form}"
        );
        assert!(
            form.contains("Sandbox: bwrap + systemd scope (host check passed)"),
            "{form}"
        );

        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail", "the form closes on y");
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverLaunchRequested { .. })
        })
        .await;
        app.update(request);
        let launched = next_matching(&mut rx, |a| matches!(a, Action::DriverLaunched { .. })).await;
        let Action::DriverLaunched { result, .. } = &launched else {
            unreachable!()
        };
        assert_eq!(*result, Ok(4242));
        app.update(launched);

        let calls = launches_for(dir.path());
        assert_eq!(calls.len(), 1, "exactly one launch: {calls:?}");
        let (options, config) = &calls[0];
        assert_eq!(options.run_id, LAUNCHER_RUN);
        assert_eq!(options.alias, OBS_ALIAS);
        assert!(!options.unsandboxed);
        assert_eq!(options.prompt_file, None);
        assert_eq!(options.model, "opus");
        assert_eq!(options.limits.dispatches, Some(10));
        assert_eq!(options.limits.wall_clock_min, Some(90.0));
        assert_eq!(options.limits.gap_rounds, Some(2));
        assert_eq!(config.as_deref(), Some(app.ctx.config_path.as_path()));
        let (status, _) = app.ctx.status_message.clone().expect("a status message");
        assert_eq!(
            status,
            format!(
                "{OBS_ALIAS}: launched {LAUNCHER_RUN}. It runs detached and keeps running if you close this TUI."
            )
        );
        // The rows are re-listed so the run's status catches up.
        deliver_launcher_refresh(&mut app, &mut rx).await;
    }

    /// A failed launch is an error that names the run and says nothing was started.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_a_failed_launch_says_nothing_was_started() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx, _run_dir) = launch_fixture(dir.path()).await;
        let copy = crate::ui::screens::driver_launch::launch_error_copy(
            LAUNCHER_RUN,
            &crate::launcher::LauncherError::Locked {
                detail: "held".to_string(),
            },
        );
        app.update(Action::DriverLaunched {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            result: Err(copy.clone()),
        });
        assert_eq!(app.ctx.error_message.as_deref(), Some(copy.as_str()));
        assert!(copy.contains(LAUNCHER_RUN) && copy.ends_with("Nothing was started."));
        assert!(app.ctx.status_message.is_none());
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    #[test]
    fn launcher_launch_an_unsupported_platform_build_refuses_and_starts_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = obs_app(dir.path());
        app.update(Action::DriverLaunchRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: LAUNCHER_RUN.to_string(),
            args: crate::cli::launch_defaults(),
        });
        let message = app.ctx.error_message.clone().expect("a refusal");
        assert!(message.ends_with("Nothing was started."), "{message}");
    }

    /// A host that lacks `bwrap` but has a new enough claude.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fake_detect_degraded() -> crate::launcher::host::HostCaps {
        crate::launcher::host::HostCaps {
            missing: vec!["bwrap".to_string()],
            claude_version: Some((2, 1, 295)),
            claude_problem: None,
            overlay: false,
        }
    }

    /// A host whose claude is older than the hook field the gate relies on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fake_detect_old_claude() -> crate::launcher::host::HostCaps {
        crate::launcher::host::HostCaps {
            missing: Vec::new(),
            claude_version: Some((2, 0, 1)),
            claude_problem: None,
            overlay: true,
        }
    }

    /// Whether any `DriverLaunchRequested` is waiting on the channel.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn no_launch_requested(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> bool {
        let mut none = true;
        while let Ok(action) = rx.try_recv() {
            none &= !matches!(action, Action::DriverLaunchRequested { .. });
        }
        none
    }

    /// Without `bwrap`, `y` launches nothing; only `U` then `y` launches unsandboxed, once, and
    /// nothing is remembered.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_a_degraded_host_launches_unsandboxed_only_through_the_second_confirmation(
    ) {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _run_dir) = launch_fixture(dir.path()).await;
        app.launch_seams.detect = fake_detect_degraded;

        open_the_launch_form(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(
            text.contains("Sandbox unavailable: missing bwrap."),
            "{text}"
        );
        assert!(
            text.contains("[U] launch UNSANDBOXED instead (asks again)"),
            "{text}"
        );
        // y: nothing launches; the form stays open and says why.
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        assert!(no_launch_requested(&mut rx));
        let text = render_top_screen(&app);
        assert!(
            text.contains("Launch refused: this host cannot sandbox the driver (missing: bwrap)."),
            "{text}"
        );

        // U then n: back to the tab, nothing launched.
        app.handle_key(KeyCode::Char('U'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(&app), "driver_launch_unsandboxed");
        let text = render_top_screen(&app);
        assert!(text.contains("Launch UNSANDBOXED"), "{text}");
        assert!(text.contains("WITHOUT a sandbox?"), "{text}");
        app.handle_key(KeyCode::Char('n'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
        assert!(no_launch_requested(&mut rx));
        assert!(launches_for(dir.path()).is_empty());

        // U then y: exactly one launch, unsandboxed.
        open_the_launch_form(&mut app, &mut rx).await;
        app.handle_key(KeyCode::Char('U'), KeyModifiers::SHIFT);
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverLaunchRequested { .. })
        })
        .await;
        app.update(request);
        let launched = next_matching(&mut rx, |a| matches!(a, Action::DriverLaunched { .. })).await;
        app.update(launched);
        let calls = launches_for(dir.path());
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].0.unsandboxed);
        assert_eq!(calls[0].0.run_id, LAUNCHER_RUN);

        // The next form is sandboxed again, and y on the same degraded host is refused.
        open_the_launch_form(&mut app, &mut rx).await;
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        assert!(no_launch_requested(&mut rx));
        assert_eq!(launches_for(dir.path()).len(), 1, "no second launch");
    }

    /// An old claude is refused in both postures.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_an_old_claude_is_refused_without_an_unsandboxed_offer() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, _run_dir) = launch_fixture(dir.path()).await;
        app.launch_seams.detect = fake_detect_old_claude;
        open_the_launch_form(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(
            text.contains("Launch refused: Claude Code 2.0.1 is older than"),
            "{text}"
        );
        assert!(!text.contains("[U]"), "{text}");
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('U'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        assert!(no_launch_requested(&mut rx));
        assert!(launches_for(dir.path()).is_empty());
    }

    /// Unfilled placeholders are `driver check` problems that block `y`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_template_placeholders_block_y() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir) = launch_fixture(dir.path()).await;
        crate::driver::steer::tests::write_run(
            &run_dir,
            crate::driver_templates::DIRECTION_TEMPLATE,
        );
        open_the_launch_form(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("driver check found"), "{text}");
        assert!(text.contains("before launching."), "{text}");
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        assert!(no_launch_requested(&mut rx));
        assert!(launches_for(dir.path()).is_empty());
    }

    /// A body that says `control: pause` blocks `y`; `c` closes the form and opens the
    /// control chooser, and nothing is written for the user.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_a_paused_body_blocks_y_and_c_opens_the_chooser() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir) = launch_fixture(dir.path()).await;
        let paused =
            crate::driver::steer::set_control(&crate::driver::steer::tests::clean_body(), "pause")
                .expect("a control write");
        crate::driver::steer::tests::write_run(&run_dir, &paused);
        let before = std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap();
        open_the_launch_form(&mut app, &mut rx).await;
        let text = render_top_screen(&app);
        assert!(text.contains("control is pause:"), "{text}");
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        app.handle_key(KeyCode::Char('c'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_control");
        assert!(no_launch_requested(&mut rx));
        assert_eq!(
            std::fs::read_to_string(run_dir.join("DIRECTION.md")).unwrap(),
            before,
            "nothing writes control: run automatically"
        );
    }

    /// `R` on a run that is running opens no form and says why.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_r_refuses_a_running_run() {
        use crate::driver::lock::{acquire_at, run_lock_path};
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx, run_dir) = launch_fixture(dir.path()).await;
        // The file says `running`, and a held lock agrees: the run is running.
        write_dead_launcher_run(dir.path(), LAUNCHER_RUN);
        let _lock = acquire_at(&run_lock_path(&run_dir), LAUNCHER_RUN, std::process::id())
            .expect("the test takes the run lock");
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        app.handle_key(KeyCode::Char('R'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(&app), "detail", "no form for a running run");
        let (status, _) = app.ctx.status_message.clone().expect("a status message");
        assert_eq!(
            status,
            format!("{LAUNCHER_RUN} is still running (its run lock is held). Stop it first.")
        );
        assert!(no_launch_requested(&mut rx));
        drop(_lock);

        // Lower-case r never opens the launch form.
        app.handle_key(KeyCode::Char('r'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
    }

    /// `R` on a never-launched run opens the same form with the CLI defaults.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_launch_r_on_a_new_run_opens_the_form_with_the_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let run_dir = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).unwrap();
        // `driver new`'s tool block (status starting, launches 0) over a clean body.
        let run = crate::driver_templates::create_run_dir(dir.path(), "newer", chrono::Utc::now())
            .expect("a new run");
        let text = std::fs::read_to_string(&run.direction).unwrap();
        let block = crate::driver::direction::split_frontmatter(&text)
            .0
            .expect("a tool block")
            .to_string();
        std::fs::write(
            &run.direction,
            format!("{block}{}", crate::driver::steer::tests::clean_body()),
        )
        .unwrap();
        std::fs::remove_dir_all(&run_dir).unwrap();

        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.launch_seams = LaunchSeams {
            launch: fake_launch,
            detect: fake_detect_ready,
        };
        // The watcher reports paths under the registered project path. `run.direction`
        // is canonical, which differs from the temp dir on macOS (`/var` is a link to
        // `/private/var`), so the event path is rebuilt from the project path.
        app.update(Action::FileChanged {
            project_path: dir.path().to_path_buf(),
            changed_path: dir
                .path()
                .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
                .join(&run.run_id)
                .join("DIRECTION.md"),
        });
        deliver_launcher_refresh(&mut app, &mut rx).await;
        open_the_launch_form(&mut app, &mut rx).await;
        let form = render_top_screen(&app);
        assert!(form.contains(&run.run_id), "{form}");
        assert!(form.contains("dispatches      10"), "{form}");
        assert!(form.contains("minutes         60"), "{form}");
        assert!(form.contains("gap rounds      2 per phase"), "{form}");
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverLaunchRequested { .. })
        })
        .await;
        app.update(request);
        let launched = next_matching(&mut rx, |a| matches!(a, Action::DriverLaunched { .. })).await;
        app.update(launched);
        let calls = launches_for(dir.path());
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0].0.run_id, run.run_id);
        assert_eq!(calls[0].0.limits.wall_clock_min, Some(60.0));
    }

    /// Today's UTC date, as the run id the slug input previews.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn today() -> String {
        chrono::Utc::now().format("%Y%m%d").to_string()
    }

    /// A GSD project (`.planning/` exists) on the Driver tab, nothing listed yet, with
    /// the fake launch seams.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn new_run_app(root: &Path) -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        std::fs::create_dir_all(root.join(".planning")).unwrap();
        let (mut app, rx) = app_on_the_driver_tab(root);
        app.launch_seams = LaunchSeams {
            launch: fake_launch,
            detect: fake_detect_ready,
        };
        (app, rx)
    }

    /// `s`, a slug, Enter, and the App's answer: the run exists, the slug input is gone
    /// and the editor is about to open on the new run's body. Returns the run id and the
    /// edit temp's path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn create_a_run(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        slug: &str,
    ) -> (String, PathBuf) {
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(app), "driver_slug_input");
        for c in slug.chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        let request =
            next_matching(rx, |a| matches!(a, Action::DriverNewRunRequested { .. })).await;
        app.update(request);
        let created = next_matching(rx, |a| matches!(a, Action::DriverNewRunCreated { .. })).await;
        let Action::DriverNewRunCreated { result, .. } = &created else {
            unreachable!()
        };
        let run_id = result.clone().expect("the run is created");
        app.update(created);
        assert_eq!(top_screen_name(app), "detail", "the slug input is gone");
        let ready = next_matching(rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        let (temp, line) = app.pending_editor.take().expect("the editor is requested");
        assert_eq!(line, None);
        (run_id, temp)
    }

    /// The editor "exits" with the temp as it is, and the apply and the check are driven
    /// to their answers.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn finish_the_editor(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        temp: &Path,
    ) {
        app.after_editor(temp, EditorExit::Success);
        let done = next_matching(rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        let checked = next_matching(rx, |a| matches!(a, Action::DriverNewRunChecked { .. })).await;
        app.update(checked);
    }

    /// `s` creates, the editor opens, a bad body opens the check popup, a clean one the launch
    /// form. Zero spend.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_s_creates_edits_checks_and_launches() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (run_id, temp) = create_a_run(&mut app, &mut rx, "tab").await;
        assert_eq!(run_id, format!("{}-tab", today()));

        let run_dir = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(&run_id);
        assert!(run_dir.join("DIRECTION.md").is_file());
        assert!(run_dir.join("LOG.md").is_file());
        assert_eq!(
            temp,
            run_dir.join(crate::driver::steer::EDIT_TEMP_NAME),
            "the body-only edit temp of the new run"
        );
        assert_eq!(
            app.ctx.view_cache[OBS_ALIAS]
                .launcher_selected_id
                .as_deref(),
            Some(run_id.as_str()),
            "the new run is selected"
        );
        assert_eq!(
            app.ctx.status_message.clone().expect("a status message").0,
            format!("Created run {run_id}. It is checked before launch.")
        );
        let session = app.edit_sessions.get(&temp).expect("a session");
        assert!(session.then_launch, "the edit belongs to the new-run flow");

        // The editor leaves the template as it was: placeholders are problems.
        finish_the_editor(&mut app, &mut rx, &temp).await;
        assert_eq!(top_screen_name(&app), "driver_lint_popup");
        let text = render_top_screen(&app);
        assert!(text.contains("Check DIRECTION.md"), "{text}");
        assert!(text.contains("Launch is blocked until they are"), "{text}");
        assert!(
            app.new_run_flow
                .contains(&(OBS_ALIAS.to_string(), run_id.clone())),
            "the flow is not over"
        );

        // y: the editor opens again, still the flow's.
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
        let request =
            next_matching(&mut rx, |a| matches!(a, Action::DriverEditRequested { .. })).await;
        app.update(request);
        let ready = next_matching(&mut rx, |a| matches!(a, Action::DriverEditReady { .. })).await;
        app.update(ready);
        let (temp, _) = app
            .pending_editor
            .take()
            .expect("the editor is requested again");
        assert!(app.edit_sessions.get(&temp).expect("a session").then_launch);

        // This time the user writes a clean body.
        std::fs::write(&temp, crate::driver::steer::tests::clean_body()).unwrap();
        finish_the_editor(&mut app, &mut rx, &temp).await;
        assert_eq!(top_screen_name(&app), "driver_launch_form");
        assert!(
            app.new_run_flow.is_empty(),
            "a clean check ends the editing half of the flow"
        );
        let preflighted = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverLaunchPreflighted { .. })
        })
        .await;
        app.update(preflighted);
        let form = render_top_screen(&app);
        assert!(form.contains(&run_id), "{form}");
        assert!(form.contains("Sandbox: bwrap + systemd scope"), "{form}");
        assert!(form.contains("dispatches      10"), "the defaults:\n{form}");

        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverLaunchRequested { .. })
        })
        .await;
        app.update(request);
        let launched = next_matching(&mut rx, |a| matches!(a, Action::DriverLaunched { .. })).await;
        app.update(launched);
        let calls = launches_for(dir.path());
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0].0.run_id, run_id);
        assert!(!calls[0].0.unsandboxed);
    }

    /// `n` on the popup leaves the run created and unlaunched, says so and ends the flow.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_n_leaves_the_run_unlaunched() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (run_id, temp) = create_a_run(&mut app, &mut rx, "keep").await;
        finish_the_editor(&mut app, &mut rx, &temp).await;
        assert_eq!(top_screen_name(&app), "driver_lint_popup");
        app.handle_key(KeyCode::Char('n'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
        let left = next_matching(&mut rx, |a| matches!(a, Action::DriverNewRunLeft { .. })).await;
        app.update(left);
        assert_eq!(
            app.ctx.status_message.clone().expect("a status message").0,
            format!("{run_id} created, not launched: [R] launches it.")
        );
        assert!(app.new_run_flow.is_empty());
        assert!(no_launch_requested(&mut rx));
        assert!(launches_for(dir.path()).is_empty());
    }

    /// A second `s` with the same slug on the same day finds the run: the input stays
    /// open with the buffer, says so, and the existing run is not touched.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_the_same_slug_twice_says_the_run_exists_and_keeps_the_buffer() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (run_id, _temp) = create_a_run(&mut app, &mut rx, "twice").await;
        let direction = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(&run_id)
            .join("DIRECTION.md");
        let before = std::fs::read_to_string(&direction).unwrap();

        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        for c in "twice".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverNewRunRequested { .. })
        })
        .await;
        app.update(request);
        let created =
            next_matching(&mut rx, |a| matches!(a, Action::DriverNewRunCreated { .. })).await;
        let Action::DriverNewRunCreated { result, .. } = &created else {
            unreachable!()
        };
        assert_eq!(
            *result,
            Err(crate::action::NewRunFailure::Exists(run_id.clone()))
        );
        app.update(created);
        assert_eq!(
            top_screen_name(&app),
            "driver_slug_input",
            "the input stays open"
        );
        let text = render_top_screen(&app);
        assert!(
            text.contains("New run slug> twice_"),
            "the buffer is kept:\n{text}"
        );
        assert!(
            text.contains(&format!(
                "A run named {run_id} already exists. Pick another slug."
            )),
            "{text}"
        );
        assert_eq!(
            std::fs::read_to_string(&direction).unwrap(),
            before,
            "never overwritten"
        );
        // Esc closes it.
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "detail");
    }

    /// Any other creation failure closes the input and says why.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn launcher_new_run_another_failure_closes_the_input_and_says_why() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, _rx) = new_run_app(dir.path());
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_slug_input");
        app.handle_key(KeyCode::Char('x'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        app.update(Action::DriverNewRunCreated {
            alias: OBS_ALIAS.to_string(),
            slug: "x".to_string(),
            result: Err(crate::action::NewRunFailure::Other("disk full".to_string())),
        });
        assert_eq!(top_screen_name(&app), "detail");
        assert_eq!(
            app.ctx.error_message.as_deref(),
            Some("Could not create the run: disk full")
        );
        assert!(app.new_run_flow.is_empty());
    }

    /// A closed or re-used slug input is left alone: no selection change, no editor.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_a_late_answer_leaves_the_input_and_the_selection_alone() {
        use crate::action::NewRunFailure;
        use KeyCode::{Char, Enter, Esc};
        let places: [(&str, &[KeyCode], &str); 4] = [
            ("closed", &[Esc], "detail"),
            (
                "another slug",
                &[Esc, Char('s'), Char('y')],
                "driver_slug_input",
            ),
            (
                "another slug asked for",
                &[Esc, Char('s'), Char('y'), Enter],
                "driver_slug_input",
            ),
            ("the dashboard", &[Esc, Char('q')], "normal"),
        ];
        let run = LAUNCHER_RUN.to_string();
        let answers = [
            (
                Ok(run.clone()),
                Some(format!("{run} created, not opened: [e] edits it.")),
                None,
            ),
            (
                Err(NewRunFailure::Exists(run.clone())),
                Some(format!("{run} exists already, nothing was created.")),
                None,
            ),
            (
                Err(NewRunFailure::Other("disk full".to_string())),
                None,
                Some("Could not create the run: disk full"),
            ),
        ];
        for (place, keys, top) in places {
            for (result, status, error) in answers.clone() {
                let case = format!("{place}, {result:?}");
                let dir = tempfile::tempdir().expect("temp dir");
                let (mut app, mut rx) = new_run_app(dir.path());
                let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string());
                cache.or_default().launcher_selected_id = Some("before".to_string());
                for code in [Char('s'), Char('x'), Enter] {
                    app.handle_key(code, KeyModifiers::NONE);
                }
                for code in keys {
                    app.handle_key(*code, KeyModifiers::NONE);
                }
                let shown = render_top_screen(&app);
                app.update(Action::DriverNewRunCreated {
                    alias: OBS_ALIAS.to_string(),
                    slug: "x".to_string(),
                    result,
                });
                assert_eq!(top_screen_name(&app), top, "{case}");
                let cache = &app.ctx.view_cache[OBS_ALIAS];
                assert_eq!(
                    cache.launcher_selected_id.as_deref(),
                    Some("before"),
                    "{case}"
                );
                assert_eq!(cache.new_run_status, None, "{case}");
                assert_eq!(said(&app), status.as_deref(), "{case}");
                assert!(said(&app).unwrap_or_default().len() <= 62, "{case}");
                assert_eq!(app.ctx.error_message.as_deref(), error, "{case}");
                assert!(app.new_run_flow.is_empty(), "{case}");
                if top == "driver_slug_input" {
                    let row = |text: &str| {
                        let row = text.lines().find(|line| line.contains("New run slug> "));
                        row.expect("the input").to_owned()
                    };
                    assert_eq!(row(&render_top_screen(&app)), row(&shown), "{case}");
                }
                while let Ok(action) = rx.try_recv() {
                    assert!(!matches!(action, Action::DriverEditReady { .. }), "{case}");
                }
            }
        }
    }

    /// A new-run request refused up front closes the input and says why, never leaving Enter dead.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn launcher_new_run_a_refused_request_closes_the_slug_input() {
        let dir = tempfile::tempdir().expect("temp dir");

        // The alias the request names is not registered.
        let (mut app, _rx) = new_run_app(dir.path());
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_slug_input");
        app.update(Action::DriverNewRunRequested {
            alias: "ghost".to_string(),
            slug: "x".to_string(),
        });
        assert_eq!(top_screen_name(&app), "detail", "the input is closed");
        let message = app.ctx.error_message.clone().expect("an error");
        assert!(
            message.starts_with("Could not create the run: "),
            "{message}"
        );
        assert!(message.contains("Nothing was created."), "{message}");

        // A session with no event channel cannot hear the answer.
        let (mut app, _rx) = new_run_app(dir.path());
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&app), "driver_slug_input");
        app.ctx.event_tx = None;
        app.update(Action::DriverNewRunRequested {
            alias: OBS_ALIAS.to_string(),
            slug: "x".to_string(),
        });
        assert_eq!(top_screen_name(&app), "detail", "the input is closed");
        let message = app.ctx.error_message.clone().expect("an error");
        assert!(message.contains("Nothing was created."), "{message}");
        assert!(
            !dir.path()
                .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
                .exists(),
            "nothing was created"
        );
    }

    /// Findings are numbered from the first body line, as the body-only temp shows them.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_check_numbers_lint_lines_like_the_editor() {
        use crate::driver::direction::split_frontmatter;
        use crate::driver_templates::lint::lint_direction;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (run_id, temp) = create_a_run(&mut app, &mut rx, "nums").await;
        app.after_editor(&temp, EditorExit::Success);
        let done = next_matching(&mut rx, |a| matches!(a, Action::DriverEditDone { .. })).await;
        app.update(done);
        let checked =
            next_matching(&mut rx, |a| matches!(a, Action::DriverNewRunChecked { .. })).await;
        let Action::DriverNewRunChecked { problems, .. } = &checked else {
            unreachable!()
        };
        let text = std::fs::read_to_string(
            dir.path()
                .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
                .join(&run_id)
                .join("DIRECTION.md"),
        )
        .unwrap();
        let (frontmatter, body) = split_frontmatter(&text);
        assert!(frontmatter.is_some(), "the run has a tool block");
        let editor: Vec<String> = lint_direction(body)
            .problems
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(
            !editor.is_empty(),
            "the template's placeholders are problems"
        );
        assert_ne!(
            lint_direction(&text).problems[0].to_string(),
            editor[0],
            "the whole-file numbering differs by the tool block"
        );
        assert_eq!(*problems, editor);
    }

    /// A project that is not a GSD project (no `.planning/`) is refused by the creation
    /// itself, with nothing created.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_a_directory_that_is_not_a_gsd_project_creates_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        for c in "nope".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        let request = next_matching(&mut rx, |a| {
            matches!(a, Action::DriverNewRunRequested { .. })
        })
        .await;
        app.update(request);
        let created =
            next_matching(&mut rx, |a| matches!(a, Action::DriverNewRunCreated { .. })).await;
        app.update(created);
        assert_eq!(top_screen_name(&app), "detail");
        let message = app.ctx.error_message.clone().expect("an error");
        assert!(
            message.starts_with("Could not create the run: "),
            "{message}"
        );
        assert!(message.contains("not a GSD project"), "{message}");
        assert!(
            !dir.path().join(".planning").exists(),
            "nothing was created"
        );
    }

    /// A failed editor ends the flow with the run left unlaunched.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_an_editor_failure_ends_the_flow() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (_run_id, temp) = create_a_run(&mut app, &mut rx, "fails").await;
        app.after_editor(&temp, EditorExit::Failed("exit status: 1".to_string()));
        assert!(app.new_run_flow.is_empty());
        assert!(app.edit_sessions.is_empty());
        let message = app.ctx.error_message.clone().expect("a message");
        assert!(
            message.starts_with("The editor exited with exit status: 1."),
            "{message}"
        );
        assert!(temp.exists(), "the text is kept");
    }

    /// The footer names `[R]elaunch` on a crashed row and `[R]launch` on a never-launched
    /// one, and `s` never opens the legacy start flow.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_new_run_the_footer_names_launch_or_relaunch_for_the_selected_row() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (app, _rx, _run_dir) = launch_fixture(dir.path()).await;
        let crashed = render_top_screen(&app);
        assert!(crashed.contains("[R]elaunch"), "{crashed}");
        assert!(crashed.contains("[s]tart"), "{crashed}");
        drop(app);

        let dir = tempfile::tempdir().expect("temp dir");
        let (mut app, mut rx) = new_run_app(dir.path());
        let (_run_id, _temp) = create_a_run(&mut app, &mut rx, "fresh").await;
        // Ask for a listing rather than waiting for `create_a_run`'s: that one races the editor's
        // prepare and may be skipped with the other actions.
        let project = app.ctx.config.projects[OBS_ALIAS].path.clone();
        app.ctx.schedule_launcher_refresh(OBS_ALIAS, &project);
        deliver_launcher_refresh(&mut app, &mut rx).await;
        let fresh = render_top_screen(&app);
        assert!(fresh.contains("[R]launch"), "{fresh}");
        assert!(!fresh.contains("[R]elaunch"), "{fresh}");

        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert_ne!(
            top_screen_name(&app),
            "driver_start",
            "s never opens the legacy flow"
        );
        assert_eq!(top_screen_name(&app), "driver_slug_input");
    }

    /// The Driver tab's keys shadow no global key, keep their meaning where other tabs bind them,
    /// and lower-case `r` never opens the launch form.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn launcher_view_driver_keys_shadow_no_global_key() {
        use crate::ui::screens::detail::DetailScreen;

        let dir = tempfile::tempdir().expect("temp dir");
        let run_dir = dir
            .path()
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(LAUNCHER_RUN);
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::create_dir_all(dir.path().join(".planning")).unwrap();
        crate::driver::steer::tests::write_run(
            &run_dir,
            &crate::driver::steer::tests::clean_body(),
        );

        // A fresh App on `tab`, with the launcher run listed and selected.
        let fresh = |tab: DetailSubView| -> (App, tokio::sync::mpsc::UnboundedReceiver<Action>) {
            let (mut app, rx) = obs_app(dir.path());
            app.ctx.recompute_filtered_aliases();
            app.ctx.table_state.select(Some(0));
            app.screen_stack
                .push(Box::new(DetailScreen::new(OBS_ALIAS.to_string())));
            app.ctx
                .detail_sub_view_per_project
                .insert(OBS_ALIAS.to_string(), tab);
            let view = crate::state_reader::driver_frontmatter::read_driver_run(&run_dir)
                .expect("the run reads");
            let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_string()).or_default();
            cache.launcher_runs = vec![(LAUNCHER_RUN.to_string(), Ok(view))];
            cache.launcher_listed = true;
            cache.launcher_selected_id = Some(LAUNCHER_RUN.to_string());
            (app, rx)
        };
        // What a key leaves behind: the top screen, whether the app is quitting, the mouse
        // state, and whether the tab bar has focus (its footer).
        let observe = |app: &App| {
            (
                top_screen_name(app),
                app.should_quit,
                app.mouse_capture,
                render_top_screen(app).contains("[\u{2193}/Enter]open"),
            )
        };
        let sub_view = |app: &App| app.ctx.detail_sub_view_per_project.get(OBS_ALIAS).cloned();

        // (a) Tab-independent detail keys act as on other tabs.
        for key in ['q', '?', 'M', 'D', '1', '2', '3', '4', '5', '6', '7', '8'] {
            let modifiers = if key.is_ascii_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            let (mut driver, _rx1) = fresh(DetailSubView::Driver);
            let (mut other, _rx2) = fresh(DetailSubView::GitHistory);
            driver.handle_key(KeyCode::Char(key), modifiers);
            other.handle_key(KeyCode::Char(key), modifiers);
            assert_eq!(
                observe(&driver),
                observe(&other),
                "{key:?} acts differently on the Driver tab"
            );
            if key.is_ascii_digit() || key == 'D' {
                // A tab jump lands on the same tab from either side.
                assert_eq!(
                    sub_view(&driver),
                    sub_view(&other),
                    "{key:?} lands elsewhere"
                );
            } else {
                // Everything else leaves the tab it was pressed on exactly where it was.
                assert_eq!(sub_view(&driver), Some(DetailSubView::Driver), "{key:?}");
                assert_eq!(sub_view(&other), Some(DetailSubView::GitHistory), "{key:?}");
            }
        }
        // Ctrl+C still quits from the Driver tab and opens nothing.
        let (mut driver, _rx) = fresh(DetailSubView::Driver);
        driver.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(driver.should_quit);
        assert!(
            driver
                .screen_stack
                .iter()
                .all(|s| s.name() != "driver_control"),
            "Ctrl+C must not open the control chooser"
        );

        // (b) `[` / `]` switch the Sessions / Agents sub-tab, `a` adds to the queue.
        let (mut sessions, _rx) = fresh(DetailSubView::Sessions);
        sessions.handle_key(KeyCode::Char(']'), KeyModifiers::NONE);
        assert_eq!(
            sessions.ctx.detail_sub_view_per_project.get(OBS_ALIAS),
            Some(&DetailSubView::Agents)
        );
        sessions.handle_key(KeyCode::Char('['), KeyModifiers::NONE);
        assert_eq!(
            sessions.ctx.detail_sub_view_per_project.get(OBS_ALIAS),
            Some(&DetailSubView::Sessions)
        );
        let (mut queue, _rx) = fresh(DetailSubView::Queue);
        queue.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(
            top_screen_name(&queue),
            "enqueue",
            "`a` on Queue still adds"
        );
        // On a tab that binds none of the seven, none of them reaches a Driver screen or
        // sets a Driver status copy.
        for key in ['c', 'a', 'u', 'R', 'L', '[', ']'] {
            let (mut other, _rx) = fresh(DetailSubView::GitHistory);
            other.handle_key(KeyCode::Char(key), KeyModifiers::NONE);
            let name = top_screen_name(&other);
            assert!(
                !matches!(
                    name.as_str(),
                    "driver_control" | "driver_answer" | "driver_launch_form" | "driver_slug_input"
                ),
                "`{key}` opened {name} on GitHistory"
            );
            assert!(
                other.ctx.status_message.is_none(),
                "`{key}` set a status on GitHistory"
            );
            assert!(other.ctx.error_message.is_none());
        }

        // (c) Lower-case `r` on the Driver tab never opens the launch form; `R` does.
        let (mut driver, _rx) = fresh(DetailSubView::Driver);
        driver.handle_key(KeyCode::Char('r'), KeyModifiers::NONE);
        assert_eq!(top_screen_name(&driver), "detail");
        driver.handle_key(KeyCode::Char('R'), KeyModifiers::SHIFT);
        assert_eq!(top_screen_name(&driver), "driver_launch_form");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    static RECORDED_ONEOFFS: std::sync::Mutex<
        Vec<(crate::oneoff::launch::OneoffOptions, Option<PathBuf>)>,
    > = std::sync::Mutex::new(Vec::new());

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn fake_oneoff(
        options: &crate::oneoff::launch::OneoffOptions,
        config: Option<&Path>,
    ) -> Result<crate::oneoff::launch::Started, crate::launcher::LauncherError> {
        RECORDED_ONEOFFS
            .lock()
            .expect("the recorder")
            .push((options.clone(), config.map(Path::to_path_buf)));
        Ok(crate::oneoff::launch::Started {
            run_id: "oneoff-20261103-000000".to_owned(),
            pid: 4242,
            log: PathBuf::from("/x/launch.log"),
        })
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_confirmed_one_off_goes_through_the_seam_with_the_cli_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.oneoff_seams = OneoffSeams { run: fake_oneoff };
        app.update(Action::OneoffRunRequested {
            alias: OBS_ALIAS.to_string(),
            mode: crate::oneoff::Mode::Fast,
            task: crate::oneoff::TaskSpec::Text("fix x".to_owned()),
            model: "sonnet".to_owned(),
        });
        let started =
            next_matching(&mut rx, |a| matches!(a, Action::OneoffRunStarted { .. })).await;
        let Action::OneoffRunStarted { result, .. } = &started else {
            unreachable!()
        };
        assert_eq!(result.as_deref(), Ok("oneoff-20261103-000000"));
        let recorded = RECORDED_ONEOFFS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(o, _)| o.task == crate::oneoff::TaskSpec::Text("fix x".to_owned()))
            .cloned()
            .expect("the seam was called");
        let defaults = crate::cli::task_run_defaults();
        let (options, config) = recorded;
        assert_eq!(options.alias, OBS_ALIAS);
        assert_eq!(options.mode, crate::oneoff::Mode::Fast);
        assert_eq!(options.model, "sonnet");
        assert_eq!(options.max_budget_usd, defaults.max_budget_usd);
        assert_eq!(options.cap_minutes, defaults.cap_minutes);
        assert!(!options.unsandboxed, "the TUI never offers --unsandboxed");
        assert_eq!(config.as_deref(), Some(app.ctx.config_path.as_path()));
        app.update(started);
        let message = app
            .ctx
            .status_message
            .clone()
            .map(|(t, _)| t)
            .unwrap_or_default();
        assert!(message.contains("started"), "{message}");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn backlog_one_off_start_status_names_the_item() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.oneoff_seams = OneoffSeams { run: fake_oneoff };
        let task = crate::oneoff::TaskSpec::Backlog {
            number: "999.1".to_owned(),
            title: "Backlog seam item".to_owned(),
            entry: "### Phase 999.1: Backlog seam item\n\nbody".to_owned(),
        };
        app.update(Action::OneoffRunRequested {
            alias: OBS_ALIAS.to_string(),
            mode: crate::oneoff::Mode::Quick,
            task: task.clone(),
            model: "opus".to_owned(),
        });
        let message = app
            .ctx
            .status_message
            .clone()
            .map(|(t, _)| t)
            .unwrap_or_default();
        assert!(message.contains("backlog 999.1"), "{message}");
        assert!(message.contains("/gsd-quick"), "{message}");
        let _ = next_matching(&mut rx, |a| matches!(a, Action::OneoffRunStarted { .. })).await;
        let (options, _) = RECORDED_ONEOFFS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(o, _)| o.task == task)
            .cloned()
            .expect("the seam was called with the backlog task");
        let defaults = crate::cli::task_run_defaults();
        assert_eq!(options.mode, crate::oneoff::Mode::Quick);
        assert_eq!(options.max_budget_usd, defaults.max_budget_usd);
        assert_eq!(options.cap_minutes, defaults.cap_minutes);
    }

    #[test]
    fn one_off_results_fill_the_view_cache_and_are_inert_with_the_flag_off() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        let todos = crate::oneoff::todos::PendingTodos {
            todos: vec![crate::oneoff::todos::PendingTodo {
                file_name: "a.md".to_owned(),
                title: "A".to_owned(),
            }],
            older: 0,
        };
        app.ctx.experimental = false;
        app.update(Action::OneoffTodosListed {
            alias: OBS_ALIAS.to_string(),
            todos: Ok(todos.clone()),
        });
        assert!(app
            .ctx
            .view_cache
            .get(OBS_ALIAS)
            .is_none_or(|c| c.oneoff_todos.is_none()));
        app.update(Action::OneoffRunRequested {
            alias: OBS_ALIAS.to_string(),
            mode: crate::oneoff::Mode::Quick,
            task: crate::oneoff::TaskSpec::Text("x".to_owned()),
            model: "opus".to_owned(),
        });
        assert!(app.ctx.status_message.is_none(), "inert with the flag off");

        app.ctx.experimental = true;
        app.update(Action::OneoffTodosListed {
            alias: OBS_ALIAS.to_string(),
            todos: Ok(todos.clone()),
        });
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].oneoff_todos, Some(Ok(todos)));
        let view = crate::ui::screens::oneoff::tests::finished_view("x");
        let folder = crate::oneoff::store::RunFolder {
            id: "oneoff-20260101-100000".to_owned(),
            path: PathBuf::from("/runs/oneoff-20260101-100000"),
            reason: "it has no record".to_owned(),
        };
        app.update(Action::OneoffStatusRefreshed {
            alias: OBS_ALIAS.to_string(),
            folders: vec![folder.clone()],
            runs: vec![view.clone()],
        });
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].oneoff_runs, vec![view]);
        assert_eq!(app.ctx.view_cache[OBS_ALIAS].oneoff_folders, vec![folder]);
    }

    /// A run with a resolved merge landing, in the project's cache.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn cached_resolved_run(app: &mut App) -> String {
        use crate::oneoff::store::{Landing, LandingKind, MergeHow};
        let mut view = crate::ui::screens::oneoff::tests::finished_view("x");
        view.land_attempts = vec![1, 2];
        view.record.landed.push(Landing {
            kind: LandingKind::Merged,
            at: "2026-11-03T11:00:00Z".to_owned(),
            detail: "main".to_owned(),
            how: Some(MergeHow::Resolved),
            merge_sha: Some("0123456789abcdef0123456789abcdef01234567".to_owned()),
            conflicted: vec!["shared.txt".to_owned()],
            attempts: vec!["land/1".to_owned()],
            range: None,
            target_tip: None,
            hooks_not_run: Vec::new(),
        });
        let id = view.record.run_id.clone();
        app.ctx
            .view_cache
            .entry(OBS_ALIAS.to_string())
            .or_default()
            .oneoff_runs = vec![view];
        id
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_merge_diff_is_read_off_the_render_thread_and_kept_under_its_run() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let id = cached_resolved_run(&mut app);

        // The flag off: nothing is asked and nothing is stored.
        app.ctx.experimental = false;
        app.update(Action::OneoffDiffRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: id.clone(),
        });
        app.update(Action::OneoffDiffLoaded {
            alias: OBS_ALIAS.to_string(),
            run_id: id.clone(),
            result: Ok(vec!["x".to_owned()]),
        });
        assert!(app.ctx.view_cache[OBS_ALIAS].oneoff_diff.is_none());
        assert!(rx.try_recv().is_err(), "inert with the flag off");

        app.ctx.experimental = true;
        // Not a git repository, so the blocking read answers an error through the channel.
        app.update(Action::OneoffDiffRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: id.clone(),
        });
        assert!(app.ctx.view_cache[OBS_ALIAS].oneoff_diff.is_none());
        let loaded = next_matching(&mut rx, |a| matches!(a, Action::OneoffDiffLoaded { .. })).await;
        let Action::OneoffDiffLoaded { run_id, result, .. } = &loaded else {
            unreachable!()
        };
        assert_eq!(run_id, &id);
        assert!(result.is_err(), "{result:?}");
        app.update(loaded);
        let (stored, result) = app.ctx.view_cache[OBS_ALIAS].oneoff_diff.clone().unwrap();
        assert_eq!(stored, id);
        assert!(result.is_err());
    }

    #[test]
    fn a_recycle_answer_sets_one_status_line_only_when_it_did_something() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;
        app.ctx.status_message = None;
        app.update(Action::OneoffRecycled {
            summary: None,
            warnings: vec!["x: kept the clone".to_owned()],
        });
        assert!(app.ctx.status_message.is_none());
        app.update(Action::OneoffRecycled {
            summary: Some("one-off cleanup: recovered 1 crashed run(s)".to_owned()),
            warnings: Vec::new(),
        });
        assert!(app
            .ctx
            .status_message
            .as_ref()
            .is_some_and(|(m, _)| m.contains("recovered 1 crashed")));
        // With the flag off the answer is ignored.
        app.ctx.status_message = None;
        app.ctx.experimental = false;
        app.update(Action::OneoffRecycled {
            summary: Some("one-off cleanup: x".to_owned()),
            warnings: Vec::new(),
        });
        assert!(app.ctx.status_message.is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_startup_recycle_scan_runs_only_with_the_flag_on_and_answers_once() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = false;
        app.start_oneoff_recycle();
        // Flag off: nothing was spawned, so nothing arrives.
        let none = tokio::time::timeout(std::time::Duration::from_millis(300), async {
            loop {
                match rx.recv().await {
                    Some(Action::OneoffRecycled { .. }) => return true,
                    Some(_) => {}
                    None => return false,
                }
            }
        })
        .await;
        assert!(none.is_err() || none == Ok(false), "{none:?}");
        app.ctx.experimental = true;
        app.start_oneoff_recycle();
        next_matching(&mut rx, |a| matches!(a, Action::OneoffRecycled { .. })).await;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_scan_answers_for_each_project_that_has_runs() {
        use crate::oneoff::testing::{World, RUN};
        use std::sync::atomic::{AtomicBool, Ordering};
        let world = World::new();
        world.finished_run(RUN);
        let without = tempfile::tempdir().unwrap();
        let project = |alias: &str, path: &Path| (alias.to_owned(), path.to_path_buf());
        let projects = [
            project("none", without.path()),
            project("one", &world.project),
            project("other", &world.project),
        ];
        let scan = |stop_after_one: bool| {
            let stop = AtomicBool::new(false);
            let mut told = Vec::new();
            scan_oneoffs(&projects, &stop, |action| {
                told.push(match action {
                    Action::OneoffScanned { alias } => {
                        stop.store(stop_after_one, Ordering::SeqCst);
                        alias
                    }
                    Action::OneoffRecycled { .. } => "the end".to_owned(),
                    other => panic!("{other:?}"),
                });
            });
            told
        };
        assert_eq!(scan(false), ["one", "other", "the end"]);
        assert_eq!(scan(true), ["one", "the end"]);
    }

    /// A list that was read while the scan held the lock of a run shows a landing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_list_is_read_again_when_the_scan_is_done_with_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let mut view = crate::ui::screens::oneoff::tests::finished_view("x");
        view.landing = true;
        let cache = app.ctx.view_cache.entry(OBS_ALIAS.to_owned()).or_default();
        cache.oneoff_runs = vec![view];
        let scanned = |app: &mut App, alias: &str| {
            app.update(Action::OneoffScanned {
                alias: alias.to_owned(),
            });
        };
        let mark = |app: &App| app.ctx.view_cache[OBS_ALIAS].launcher_listing.clone();
        let before = mark(&app);
        app.ctx.experimental = false;
        scanned(&mut app, OBS_ALIAS);
        app.ctx.experimental = true;
        scanned(&mut app, "not registered");
        assert!(before.ptr_eq(&mark(&app)), "nothing is read");
        assert!(!app.ctx.view_cache.contains_key("not registered"));

        scanned(&mut app, OBS_ALIAS);
        assert!(!before.ptr_eq(&mark(&app)), "the list is read");
        let is_list = |a: &Action| matches!(a, Action::OneoffStatusRefreshed { .. });
        let list = next_matching(&mut rx, is_list).await;
        app.update(list);
        let runs = &app.ctx.view_cache[OBS_ALIAS].oneoff_runs;
        assert!(runs.iter().all(|run| !run.landing), "{runs:?}");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn stopping_a_landing_this_app_started_sets_its_flag_but_a_pause_does_not() {
        use crate::oneoff::OneoffCommand;
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;
        let id = "oneoff-20261103-142233";
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        app.oneoff_landings
            .lock()
            .unwrap()
            .insert(format!("{OBS_ALIAS}/{id}"), std::sync::Arc::clone(&flag));
        let ask = |app: &mut App, command| {
            app.update(Action::OneoffCommandRequested {
                alias: OBS_ALIAS.to_string(),
                run_id: Some(id.to_owned()),
                command,
                unrelated: Vec::new(),
            });
        };
        // A pause waits for the attempt to end: the flag stays down.
        ask(&mut app, OneoffCommand::PauseLanding);
        next_matching(&mut rx, |a| matches!(a, Action::OneoffCommandDone { .. })).await;
        assert!(!flag.load(std::sync::atomic::Ordering::SeqCst));
        // A hard cut and a kill set it, whatever the request file's fate.
        ask(&mut app, OneoffCommand::StopLanding);
        next_matching(&mut rx, |a| matches!(a, Action::OneoffCommandDone { .. })).await;
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
        flag.store(false, std::sync::atomic::Ordering::SeqCst);
        ask(&mut app, OneoffCommand::KillLanding);
        next_matching(&mut rx, |a| matches!(a, Action::OneoffCommandDone { .. })).await;
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// Every discard says before its answer which processes were in the way.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_discard_answers_twice_and_the_message_comes_last() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;
        app.update(Action::OneoffCommandRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: Some("no run id".to_owned()),
            command: crate::oneoff::OneoffCommand::Discard,
            unrelated: Vec::new(),
        });
        let is_answer = |a: &Action| {
            matches!(
                a,
                Action::OneoffDiscardRefused { .. } | Action::OneoffCommandDone { .. }
            )
        };
        let first = next_matching(&mut rx, is_answer).await;
        assert!(
            matches!(&first, Action::OneoffDiscardRefused { run_id, unreadable, .. }
                if run_id == "no run id" && unreadable.is_empty()),
            "{first:?}"
        );
        let second = next_matching(&mut rx, is_answer).await;
        assert!(
            matches!(second, Action::OneoffCommandDone { .. }),
            "{second:?}"
        );
    }

    /// A refused discard stays known until that run has another answer; it opens nothing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_refused_discard_is_remembered_for_its_run_until_the_next_one() {
        use crate::oneoff::occupants::stand_in;
        use crate::oneoff::testing::{World, RUN};
        let world = World::new();
        world.finished_run(RUN);
        let (mut app, _rx) = app_on_the_driver_tab(&world.project);
        app.ctx.experimental = true;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let there = ["agent (pid 7)", "my shell (pid 8)"];
        let mut discard = |run: &str, unrelated: &[String]| {
            let discard = || discard_and_tell(&world.project, OBS_ALIAS, run, unrelated, &tx);
            let ended = stand_in::unreadable(&there, discard);
            (ended, rx.try_recv().expect("it says who was in the way"))
        };
        let known = |app: &App| {
            let cache = app.ctx.view_cache.get(OBS_ALIAS);
            cache.and_then(|cache| cache.oneoff_unreadable.clone())
        };

        let (ended, told) = discard(RUN, &[]);
        let why = ended.unwrap_err();
        assert!(why.contains("nothing was discarded"), "{why}");
        assert!(
            why.ends_with("press D on the run again to answer for them"),
            "{why}"
        );
        let screens = app.screen_stack.len();
        app.ctx.experimental = false;
        app.update(told.clone());
        assert_eq!(known(&app), None, "without the flag nothing is kept");
        app.ctx.experimental = true;
        app.update(told);
        assert_eq!(app.screen_stack.len(), screens, "it opens nothing");
        let there = there.map(str::to_owned).to_vec();
        assert_eq!(known(&app), Some((RUN.to_owned(), there.clone())));

        // An answer for another run changes nothing.
        let (ended, told) = discard("oneoff-20260101-090000", &[]);
        assert!(!ended.unwrap_err().contains("press D"));
        app.update(told);
        assert_eq!(known(&app), Some((RUN.to_owned(), there.clone())));

        let (ended, told) = discard(RUN, &there);
        assert!(ended.unwrap().contains("discarded"));
        app.update(told);
        assert_eq!(known(&app), None);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_status_line_says_that_the_diff_is_written_until_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let run_id = cached_resolved_run(&mut app);
        app.update(Action::OneoffDiffExportRequested {
            alias: OBS_ALIAS.to_string(),
            run_id,
        });
        assert_eq!(said(&app), Some("Writing the merge diff..."));
        let exported = next_matching(&mut rx, |a| matches!(a, Action::OneoffDiffExported { .. }));
        let exported = exported.await;
        app.update(exported);
        let line = said(&app).expect("the folder is no repository");
        assert!(line.contains("export failed"), "{line}");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn an_exported_diff_opens_in_the_editor_and_a_failed_export_only_says_so() {
        use crate::ui::screens::oneoff::OneoffScreen;
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        let id = cached_resolved_run(&mut app);
        let path = dir.path().join("merge-0123456789ab.diff");
        let export = |app: &mut App, run_id: &str, result: Result<PathBuf, String>| {
            app.ctx.status_message = None;
            app.update(Action::OneoffDiffExported {
                alias: OBS_ALIAS.to_string(),
                run_id: run_id.to_owned(),
                result,
            });
            app.pending_editor.take()
        };
        let runs = || Box::new(OneoffScreen::list(OBS_ALIAS.to_owned()));

        app.open_screen(runs());
        app.handle_key(KeyCode::Char('d'), KeyModifiers::NONE);
        assert_eq!(export(&mut app, &id, Err("disk full".to_owned())), None);
        assert!(status_text(&app).contains("disk full"));
        let opened = export(&mut app, &id, Ok(path.clone()));
        assert_eq!(opened, Some((path.clone(), None)));
        assert_eq!(status_text(&app), "");

        let only_says_where = |app: &mut App, run_id: &str, case: &str| {
            assert_eq!(export(app, run_id, Ok(path.clone())), None, "{case}");
            let text = status_text(app);
            assert!(text.contains(run_id), "{case}: {text}");
            assert!(text.contains(&path.display().to_string()), "{case}: {text}");
        };
        only_says_where(&mut app, "oneoff-20261103-000001", "another run's diff");
        app.open_screen(runs());
        only_says_where(&mut app, &id, "a screen above the diff");
        app.close_screen();
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.top_screen_name(), "oneoff");
        only_says_where(&mut app, &id, "the summary of the run");
        app.close_screen();
        only_says_where(&mut app, &id, "no popup");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_run_without_a_merge_gets_an_error_answer_instead_of_a_git_read() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        app.ctx
            .view_cache
            .entry(OBS_ALIAS.to_string())
            .or_default()
            .oneoff_runs = vec![crate::ui::screens::oneoff::tests::finished_view("x")];
        app.update(Action::OneoffDiffRequested {
            alias: OBS_ALIAS.to_string(),
            run_id: "oneoff-20261103-142233".to_owned(),
        });
        let loaded = rx.try_recv().expect("answered at once, no blocking task");
        assert!(matches!(
            loaded,
            Action::OneoffDiffLoaded { result: Err(why), .. } if why.contains("no merge commit")
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_viewer_opens_only_on_a_cached_run_and_a_real_resolver_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        let id = cached_resolved_run(&mut app);
        let depth = app.screen_stack.len();
        let refused = |app: &App| {
            app.ctx
                .status_message
                .as_ref()
                .map(|(m, _)| m.clone())
                .unwrap_or_default()
        };

        app.update(Action::OneoffViewerOpen {
            alias: OBS_ALIAS.to_string(),
            run_id: "oneoff-20261103-000001".to_owned(),
            attempt: None,
        });
        assert!(
            refused(&app).contains("No such one-off run"),
            "{}",
            refused(&app)
        );
        app.ctx.status_message = None;
        app.update(Action::OneoffViewerOpen {
            alias: OBS_ALIAS.to_string(),
            run_id: id,
            attempt: Some(7),
        });
        assert!(
            refused(&app).contains("no such resolver"),
            "{}",
            refused(&app)
        );
        assert_eq!(app.screen_stack.len(), depth, "no viewer was opened");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_viewer_follows_the_chosen_resolver_attempt_dir() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        let id = cached_resolved_run(&mut app);
        let depth = app.screen_stack.len();
        app.update(Action::OneoffViewerOpen {
            alias: OBS_ALIAS.to_string(),
            run_id: id,
            attempt: Some(2),
        });
        assert_eq!(app.screen_stack.len(), depth + 1);
        let stream = app.ctx.view_cache[OBS_ALIAS]
            .oneoff_stream
            .as_ref()
            .unwrap();
        assert_eq!(stream.attempt, Some(2));
        assert!(stream.run_dir.ends_with("land/2"), "{:?}", stream.run_dir);
        // No landing is in progress, so the finished resolver session is not live.
        assert_eq!(stream.info.live, crate::oneoff::store::LiveState::Finished);
        assert_eq!(stream.info.soft_cap_usd, None);
    }

    fn registered(path: &Path, added: &str) -> crate::config::RegisteredProject {
        crate::config::RegisteredProject {
            path: path.to_path_buf(),
            added: added.to_owned(),
            driver_opt_in: None,
            extra: Default::default(),
        }
    }

    /// Write a registry holding `aliases`, each at `root/<alias>`, to `root/config.json`.
    fn seed_registry(root: &Path, aliases: &[(&str, &str)]) -> PathBuf {
        let mut config = Config::new();
        for (alias, added) in aliases {
            let dir = root.join(alias);
            std::fs::create_dir_all(&dir).unwrap();
            config
                .projects
                .insert((*alias).to_owned(), registered(&dir, added));
        }
        let path = root.join("config.json");
        crate::config::save_config(&config, &path).unwrap();
        path
    }

    /// What another process (the CLI, a second TUI) does to the file.
    fn other_writer(root: &Path, config_path: &Path, remove: &str, add: (&str, &str)) {
        let mut config = crate::config::load_config(config_path).unwrap();
        config.projects.remove(remove);
        let dir = root.join(add.0);
        std::fs::create_dir_all(&dir).unwrap();
        config
            .projects
            .insert(add.0.to_owned(), registered(&dir, add.1));
        crate::config::save_config(&config, config_path).unwrap();
    }

    fn sorted_keys(config: &Config) -> Vec<String> {
        let mut keys: Vec<String> = config.projects.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// A session whose cwd is a GSD-marked project root named `name` under `root`.
    fn marked_session(root: &Path, name: &str) -> ClaudeSession {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join(".planning")).unwrap();
        std::fs::write(dir.join(".planning/STATE.md"), "# State\n").unwrap();
        ClaudeSession {
            pid: 1,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir: dir,
            start_time: None,
            tty: None,
        }
    }

    /// The public entry refuses every tempdir root, so tests inject this.
    fn register_without_the_temp_guard(
        config: &mut Config,
        sessions: &[ClaudeSession],
    ) -> Vec<(String, PathBuf)> {
        registry::auto_register_from_sessions_with_temp_root(config, sessions, None)
    }

    #[test]
    fn auto_registration_keeps_registry_edits_another_process_made() {
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01"), ("b", "2026-01-01")]);
        let mut app = App::new(path.clone()).unwrap();
        // Another process removes `a` and adds `c` while this TUI runs.
        other_writer(dir.path(), &path, "a", ("c", "2026-02-02"));

        let mut rx = connect(&mut app);
        app.active_sessions = vec![marked_session(dir.path(), "fresh-proj")];
        app.auto_register_new_sessions_using(register_without_the_temp_guard);

        let on_disk = crate::config::load_config(&path).unwrap();
        assert_eq!(sorted_keys(&on_disk), ["b", "c", "fresh-proj"]);
        assert_eq!(on_disk.projects["c"].added, "2026-02-02");
        assert!(!on_disk.projects.contains_key("a"));
        assert_eq!(sorted_keys(&app.ctx.config), sorted_keys(&on_disk));
        wait_loaded(&mut app, &mut rx, &["fresh-proj", "c"]);
        assert!(!app.ctx.project_states.contains_key("a"));
        assert_eq!(
            app.ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Auto-registered: fresh-proj")
        );
    }

    /// A project removed while its registration is pending must not return when its state arrives.
    #[tokio::test]
    async fn a_project_removed_while_it_is_being_read_does_not_come_back() {
        use crate::background::testing::{connect, next_done};
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01")]);
        let mut app = App::new(path.clone()).unwrap();
        let mut rx = connect(&mut app.ctx);

        app.active_sessions = vec![marked_session(dir.path(), "fresh-proj")];
        app.auto_register_new_sessions_using(register_without_the_temp_guard);
        assert_eq!(sorted_keys(&app.ctx.config), ["a"], "returns at once");
        let remove = Job::write("test remove");
        let action = app.ctx.update_registry(
            remove,
            |config| Ok(config.projects.remove("fresh-proj").is_some()),
            |_, was_there| {
                assert!(was_there, "the registration was written first");
                ScreenAction::None
            },
        );
        assert!(matches!(action, ScreenAction::None));

        for _ in 0..2 {
            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
        }
        let on_disk = crate::config::load_config(&path).unwrap();
        assert_eq!(sorted_keys(&on_disk), ["a"]);
        assert_eq!(sorted_keys(&app.ctx.config), ["a"]);
        assert!(!app.ctx.project_states.contains_key("fresh-proj"));
    }

    #[test]
    fn auto_registration_still_registers_in_memory_when_the_config_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::create_dir(&path).unwrap();
        let mut app = App::new_for_test();
        app.ctx.config_path = path.clone();
        let mut rx = connect(&mut app);

        app.active_sessions = vec![marked_session(dir.path(), "fresh-proj")];
        app.auto_register_new_sessions_using(register_without_the_temp_guard);

        assert!(app.ctx.config.projects.contains_key("fresh-proj"));
        wait_loaded(&mut app, &mut rx, &["fresh-proj"]);
        assert!(path.is_dir(), "the unreadable path was left alone");
    }

    #[test]
    fn the_session_poll_adopts_a_registry_another_process_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01")]);
        let mut app = App::new(path.clone()).unwrap();
        assert!(app.ctx.config.projects.contains_key("a"));

        // The longer entry moves the file length even within one coarse mtime tick.
        other_writer(dir.path(), &path, "a", ("c-longer", "2026-02-02"));
        let mut rx = connect(&mut app);
        app.reload_config_if_changed();

        assert_eq!(sorted_keys(&app.ctx.config), ["c-longer"]);
        wait_loaded(&mut app, &mut rx, &["c-longer"]);
        assert!(!app.ctx.project_states.contains_key("a"));

        // The file is unchanged now: a second call reloads nothing.
        app.ctx
            .config
            .projects
            .insert("sentinel".to_owned(), registered(dir.path(), "x"));
        app.reload_config_if_changed();
        assert!(app.ctx.config.projects.contains_key("sentinel"));
    }

    #[test]
    fn a_registry_that_vanishes_or_stops_parsing_is_not_adopted() {
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01")]);
        let mut app = App::new(path.clone()).unwrap();

        std::fs::write(&path, "{ this is not json, and it is longer than before").unwrap();
        app.reload_config_if_changed();
        assert_eq!(sorted_keys(&app.ctx.config), ["a"]);

        std::fs::remove_file(&path).unwrap();
        app.reload_config_if_changed();
        assert_eq!(sorted_keys(&app.ctx.config), ["a"]);
    }

    /// The frame at 80x24 with every run of white space as one space, so a sentence
    /// that wraps is still one sentence.
    fn joined_frame(app: &App) -> String {
        let frame = render_top_screen_at(app, 80, 24);
        frame.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_refused_remove_says_why_on_the_dashboard() {
        use crate::ui::screens::driver_run::{LauncherMarker, MarkerClass};
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01"), ("b", "2026-01-01")]);
        let mut app = App::new(path).unwrap();
        app.ctx.experimental = true;
        let marker = LauncherMarker {
            class: Some(MarkerClass::Driven),
            any_live: true,
        };
        let cache = app.ctx.view_cache.entry("a".to_owned()).or_default();
        cache.launcher_marker = Some(marker);

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(app.top_screen_name(), "normal");
        assert!(app.ctx.config.projects.contains_key("a"));
        let frame = joined_frame(&app);
        assert!(frame.contains("has a live driver run"), "{frame}");

        app.needs_redraw = false;
        app.ctx.needs_redraw = false;
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("b"));
        assert!(app.needs_redraw || app.ctx.needs_redraw);
        for _ in 0..2 {
            let frame = joined_frame(&app);
            assert!(!frame.contains("has a live driver run"), "{frame}");
            app.update(Action::Tick);
        }
    }

    #[test]
    fn a_failed_registry_write_replaces_the_pending_status() {
        let dir = tempfile::tempdir().unwrap();
        let path = seed_registry(dir.path(), &[("a", "2026-01-01"), ("b", "2026-01-01")]);
        let mut app = App::new(path.clone()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));
        let frame = joined_frame(&app);
        assert!(frame.contains("Failed to save config"), "{frame}");
        assert!(frame.contains("line 1 column"), "the cause: {frame}");
        assert!(!frame.contains("Removing"), "{frame}");

        press(&mut app, KeyCode::Char('j'));
        let frame = joined_frame(&app);
        assert!(!frame.contains("Failed to save config"), "{frame}");
        assert!(!frame.contains("Removing"), "{frame}");
    }

    #[test]
    fn an_error_that_arrives_under_a_popup_waits_for_its_screen() {
        let mut app = App::new_for_test();
        press(&mut app, KeyCode::Char('?'));
        assert_eq!(app.top_screen_name(), "help");
        app.ctx.error_message = Some("the disk is full".to_owned());

        press(&mut app, KeyCode::Esc);
        assert_eq!(app.top_screen_name(), "normal");
        let frame = joined_frame(&app);
        assert!(frame.contains("the disk is full"), "{frame}");
    }

    /// The search footer stays while an error is live, so no key there may clear it.
    #[test]
    fn a_key_in_the_search_does_not_clear_an_error() {
        let mut app = App::new_for_test();
        press(&mut app, KeyCode::Char('/'));
        app.ctx.error_message = Some("the disk is full".to_owned());
        press(&mut app, KeyCode::Char('x'));
        assert!(!joined_frame(&app).contains("the disk is full"));
        press(&mut app, KeyCode::Enter);
        let frame = joined_frame(&app);
        assert!(frame.contains("the disk is full"), "{frame}");
    }

    /// Let `secs` pass for the status line, up to and with the next tick.
    fn pass(app: &mut App, secs: u64) {
        if let Some((_, stamp)) = app.ctx.status_message.as_mut() {
            *stamp -= std::time::Duration::from_secs(secs);
        }
        app.update(Action::Tick);
    }

    fn status_text(app: &App) -> &str {
        let status = app.ctx.status_message.as_ref();
        status.map_or("", |(text, _)| text.as_str())
    }

    /// A re-parse of `alias` that answers with something new.
    fn changed_state(alias: &str, status: &str) -> Action {
        Action::ProjectStateLoaded {
            alias: alias.to_owned(),
            state: Box::new(ProjectState {
                status: status.to_owned(),
                ..Default::default()
            }),
            digest: None,
        }
    }

    #[test]
    fn the_result_of_a_merge_outlives_the_news_of_other_projects() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = obs_app(dir.path());
        for alias in ["other", "third"] {
            let entry = registered(&dir.path().join(alias), "2026-01-01");
            app.ctx.config.projects.insert(alias.to_owned(), entry);
            let state = ProjectState::default();
            app.ctx.project_states.insert(alias.to_owned(), state);
        }
        app.ctx.recompute_filtered_aliases();

        let why = "merge refused: the checkout has uncommitted changes";
        app.update(Action::OneoffCommandDone {
            alias: OBS_ALIAS.to_owned(),
            message: why.to_owned(),
        });
        app.update(changed_state("other", "executing"));
        pass(&mut app, 5);
        let frame = render_top_screen(&app);
        assert!(frame.contains(why), "{frame}");
        pass(&mut app, 8);
        let frame = render_top_screen(&app);
        assert!(!frame.contains(why), "{frame}");

        app.update(changed_state("other", "verifying"));
        assert_eq!(status_text(&app), "Updated: other");
        app.update(changed_state("third", "executing"));
        assert_eq!(status_text(&app), "Updated: third");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_landing_is_called_refused_only_when_the_branch_did_not_move() {
        use crate::oneoff::land::NotLanded;
        let answer = |why: &str, is_unrecorded| {
            let why = why.to_owned();
            landing_answer(Err(NotLanded { why, is_unrecorded }))
        };
        assert_eq!(
            answer("the branch main was updated\nland it again", true),
            "merge not recorded: the branch main was updated; land it again"
        );
        assert_eq!(
            answer("the checkout has uncommitted changes", false),
            "merge refused: the checkout has uncommitted changes"
        );
        assert_eq!(landing_answer(Ok("a\nb".to_owned())), "a; b");
    }

    #[test]
    fn a_status_line_stays_longer_the_longer_it_is() {
        for (chars, secs) in [(0, 3), (40, 3), (54, 3), (55, 4), (175, 12), (400, 12)] {
            // Two bytes each: characters count, not bytes.
            let text = "\u{e4}".repeat(chars);
            let expected = std::time::Duration::from_secs(secs);
            assert_eq!(status_lifetime(&text), expected, "{chars} characters");
        }

        let mut app = App::new_for_test();
        app.show_status("x".repeat(150));
        pass(&mut app, 9);
        assert_eq!(status_text(&app).len(), 150);
        pass(&mut app, 2);
        assert_eq!(status_text(&app), "");

        app.ctx.status_message = lasting_status("x".repeat(400));
        pass(&mut app, 11);
        assert_eq!(status_text(&app).len(), 400);
        pass(&mut app, 2);
        assert_eq!(status_text(&app), "", "no message stays longer than 12 s");
    }

    #[test]
    fn the_result_of_a_stop_and_a_failed_export_last() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = obs_app(dir.path());
        for (action, text) in [
            (
                Action::LauncherStopped {
                    alias: OBS_ALIAS.to_owned(),
                    run_id: LAUNCHER_RUN.to_owned(),
                    report: "stopped".to_owned(),
                },
                "proj: stopped",
            ),
            (
                Action::OneoffDiffExported {
                    alias: OBS_ALIAS.to_owned(),
                    run_id: "oneoff-20261103-142233".to_owned(),
                    result: Err("disk full".to_owned()),
                },
                "merge diff export failed: disk full",
            ),
        ] {
            app.update(action);
            pass(&mut app, 10);
            assert_eq!(status_text(&app), text);
        }
    }

    #[test]
    fn a_change_reaches_every_alias_of_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".planning")).unwrap();
        let (mut app, _rx) = obs_app(dir.path());
        let projects = &mut app.ctx.config.projects;
        projects.insert("twin".to_owned(), registered(dir.path(), "2026-01-01"));
        projects.insert(
            "other".to_owned(),
            registered(&dir.path().join("other"), "2026-01-01"),
        );
        let both = || std::collections::HashSet::from([OBS_ALIAS.to_owned(), "twin".to_owned()]);

        app.update(planning_change(dir.path()));
        assert_eq!(app.ctx.reparse_dispatches, 2);
        let parsed: std::collections::HashSet<String> =
            app.ctx.last_refresh.keys().cloned().collect();
        assert_eq!(parsed, both());

        // Inside the window whatever the machine does: it starts now.
        for stamp in app.ctx.last_refresh.values_mut() {
            *stamp = std::time::Instant::now();
        }
        app.update(planning_change(dir.path()));
        assert_eq!(app.ctx.reparse_dispatches, 2);
        assert_eq!(app.reparse_pending, both());
    }

    /// Wait until the watcher reports a change of `root`.
    async fn change_of(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>, root: &Path) {
        while let Some(action) = rx.recv().await {
            let here = |path: &Path| path == root;
            if matches!(&action, Action::FileChanged { project_path, .. } if here(project_path)) {
                return;
            }
        }
    }

    /// Change `root` until the watcher says so.
    async fn wait_for_change(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        root: &Path,
    ) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut n = 0;
        while std::time::Instant::now() < deadline {
            n += 1;
            std::fs::write(root.join(".planning/STATE.md"), n.to_string()).unwrap();
            let limit = std::time::Duration::from_secs(1);
            if tokio::time::timeout(limit, change_of(rx, root))
                .await
                .is_ok()
            {
                return true;
            }
        }
        false
    }

    #[tokio::test]
    async fn removing_one_alias_keeps_the_watch_of_the_other() {
        let dir = tempfile::tempdir().unwrap();
        // The watcher reports the paths it was given; a link in the temp path stays out.
        let root = dir.path().canonicalize().unwrap();
        let [shared, later, last] = ["shared", "later", "last"].map(|name| root.join(name));
        for project in [&shared, &later, &last] {
            std::fs::create_dir_all(project.join(".planning")).unwrap();
        }
        let registry = |entries: &[(&str, &PathBuf)]| {
            let mut config = Config::new();
            for (alias, path) in entries {
                let entry = registered(path, "2026-01-01");
                config.projects.insert((*alias).to_owned(), entry);
            }
            config
        };
        let mut app = App::new_for_test();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.ctx.watcher = Some(crate::watcher::FileWatcher::new(tx).unwrap());
        app.ctx
            .adopt_config(registry(&[("one", &shared), ("two", &shared)]));
        assert!(wait_for_change(&mut rx, &shared).await);

        // The watcher works in order: when it reports `later`, it has done all that the
        // removal asked for.
        app.ctx
            .adopt_config(registry(&[("one", &shared), ("later", &later)]));
        assert!(wait_for_change(&mut rx, &later).await);
        while rx.try_recv().is_ok() {}
        assert!(wait_for_change(&mut rx, &shared).await, "the watch is gone");

        // The last alias takes the watch with it.
        app.ctx.adopt_config(registry(&[("last", &last)]));
        assert!(wait_for_change(&mut rx, &last).await);
        while rx.try_recv().is_ok() {}
        // A file of its own: the report of an earlier write can still be on its way.
        let new = shared.join(".planning/ROADMAP.md");
        std::fs::write(&new, "x").unwrap();
        let report_of_new = async {
            while let Some(action) = rx.recv().await {
                if matches!(&action, Action::FileChanged { changed_path, .. } if *changed_path == new)
                {
                    return;
                }
            }
        };
        let limit = std::time::Duration::from_secs(1);
        let reported = tokio::time::timeout(limit, report_of_new).await;
        assert!(reported.is_err(), "nobody has this folder any more");
    }

    #[tokio::test]
    async fn the_open_driver_tab_stays_live_when_its_project_leaves_the_filter() {
        use crate::state_reader::driver_frontmatter::{DerivedStatus, RunStatus};
        let dir = tempfile::tempdir().unwrap();
        write_items_run(dir.path(), "");
        let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
        let other = registered(&dir.path().join("other"), "2026-01-01");
        app.ctx.config.projects.insert("other".to_owned(), other);
        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        deliver_launcher_refresh(&mut app, &mut rx).await;
        app.ctx.filter_text = "other/n".to_owned();
        app.ctx.recompute_filtered_aliases();
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("other"));

        app.update(run_file_change(dir.path(), "DIRECTION.md"));
        loop {
            match next_action(&mut rx).await.expect("the run is read again") {
                Action::LauncherRunRefreshed { alias, .. } => {
                    assert_eq!(alias, OBS_ALIAS);
                    break;
                }
                Action::LauncherMarkerScanned { .. } => panic!("only the marker was read"),
                _ => {}
            }
        }

        let cache = app.ctx.view_cache.get_mut(OBS_ALIAS).unwrap();
        let view = cache.launcher_runs[0].1.as_mut().unwrap();
        view.derived = DerivedStatus::AsWritten(RunStatus::Running);
        app.needs_redraw = false;
        app.update(Action::Tick);
        assert!(app.needs_redraw, "the age of the heartbeat moves");

        for _ in 0..19 {
            app.update(Action::Tick);
        }
        let listed = launcher_listing_reported(&mut rx).await;
        assert!(listed.is_some(), "the slow tick lists the runs");
    }

    #[test]
    fn a_failed_edit_start_ends_the_new_run_flow() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = obs_app(dir.path());
        for run_id in ["20261020-a", "20261020-b"] {
            app.new_run_flow
                .insert((OBS_ALIAS.to_owned(), run_id.to_owned()));
        }
        app.update(Action::DriverEditFailed {
            alias: OBS_ALIAS.to_owned(),
            run_id: "20261020-a".to_owned(),
            error: "disk full".to_owned(),
        });
        for (run_id, then_launch) in [("20261020-a", false), ("20261020-b", true)] {
            let temp = dir.path().join(run_id);
            app.update(Action::DriverEditReady {
                alias: OBS_ALIAS.to_owned(),
                run_id: run_id.to_owned(),
                temp: temp.clone(),
                base: String::new(),
            });
            assert_eq!(
                app.edit_sessions[&temp].then_launch, then_launch,
                "{run_id}"
            );
        }
    }

    #[tokio::test]
    async fn a_created_project_is_selected_only_where_it_was_asked_for() {
        type Step = fn(&mut App);
        let nothing: Step = |_| {};
        let down: Step = |app| press(app, KeyCode::Char('j'));
        let open: Step = |app| press(app, KeyCode::Enter);
        let help: Step = |app| press(app, KeyCode::Char('?'));
        let two: &[(&str, &str)] = &[("a", "2026-01-01"), ("b", "2026-01-01")];
        // What the user does while the project is created, and while it is registered.
        for (case, rows, creating, registering, selected) in [
            ("nothing", two, nothing, nothing, "new"),
            ("an empty registry", &[][..], nothing, nothing, "new"),
            ("another row", two, down, nothing, "b"),
            ("another row, late", two, nothing, down, "b"),
            ("a project view", two, open, nothing, "a"),
            ("a screen, late", two, nothing, help, "a"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = App::new(seed_registry(dir.path(), rows)).unwrap();
            let mut rx = connect(&mut app);
            let path = dir.path().join("new");
            std::fs::create_dir_all(&path).unwrap();
            let asked_at = app.ctx.selected_alias();
            creating(&mut app);
            app.update(Action::CreateProjectResult {
                alias: registry::Alias::new("new").unwrap(),
                path,
                selected: asked_at,
                success: true,
                error: None,
            });
            registering(&mut app);
            update_until(&mut app, &mut rx, |app| {
                app.ctx.config.projects.contains_key("new")
            })
            .await;
            assert_eq!(
                app.ctx.selected_alias().as_deref(),
                Some(selected),
                "{case}"
            );
            assert_eq!(status_text(&app), "Created project \"new\"", "{case}");
        }
    }

    #[test]
    fn classify_status_knows_every_canonical_status() {
        for (status, category) in [
            // gsd-core's STATUS_LIFECYCLE_ENUM.
            ("unknown", StatusCategory::Unknown),
            ("paused", StatusCategory::Idle),
            ("executing", StatusCategory::Active),
            ("planning", StatusCategory::Idle),
            ("planned", StatusCategory::Idle),
            ("Planned", StatusCategory::Idle),
            ("discussing", StatusCategory::Idle),
            ("verifying", StatusCategory::Idle),
            ("completed", StatusCategory::Complete),
            ("human_needed", StatusCategory::Idle),
            ("Human needed: phase 4 complete", StatusCategory::Idle),
            ("Paused after phase 3 complete", StatusCategory::Idle),
        ] {
            assert_eq!(classify_status(status), category, "{status}");
        }
    }

    #[test]
    fn blocked_and_active_are_matched_as_words() {
        for (status, category) in [
            (
                "Blocked: active phase needs a decision",
                StatusCategory::Blocked,
            ),
            (
                "Executing phase 4 (blocked on API key)",
                StatusCategory::Blocked,
            ),
            (
                "Executing phase 5, phase 4 unblocked",
                StatusCategory::Active,
            ),
            ("active", StatusCategory::Active),
            ("inactive", StatusCategory::Unknown),
        ] {
            assert_eq!(classify_status(status), category, "{status}");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn quitting_stops_every_landing_and_the_cleanup_scan() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let projects = [PathBuf::from("/a"), PathBuf::from("/b")];
        let app = App::new_for_test();
        let mut visited = Vec::new();
        for_each_until_stopped(&projects, &app.recycle_stop, |project| {
            visited.push(project.to_path_buf());
            app.stop_oneoff_work();
        });
        assert_eq!(visited, projects[..1], "it ends with the project it is at");
        for_each_until_stopped(&projects, &app.recycle_stop, |_| panic!("stopped"));

        assert!(!app.stop_oneoff_work(), "no landing runs");
        let flags = ["a/run", "b/run"].map(|key| {
            let flag = std::sync::Arc::new(AtomicBool::new(false));
            let mut landings = app.oneoff_landings.lock().unwrap();
            landings.insert(key.to_owned(), std::sync::Arc::clone(&flag));
            flag
        });
        assert!(app.stop_oneoff_work());
        assert!(flags.iter().all(|flag| flag.load(Ordering::SeqCst)));
    }

    /// A landing that panics still answers, and then no longer counts as running.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_landing_that_panics_answers_and_no_longer_counts_as_running() {
        let app = App::new_for_test();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let landings = std::sync::Arc::clone(&app.oneoff_landings);
        let flag = Default::default();
        landings.lock().unwrap().insert("a/run".to_owned(), flag);
        let answer = OneoffAnswer {
            tx,
            alias: "a".to_owned(),
            message: "no answer".to_owned(),
            landing: Some((landings, "a/run".to_owned())),
        };
        let landing = std::thread::spawn(move || {
            let _answer = answer;
            panic!("on purpose");
        });
        assert!(landing.join().is_err());
        assert!(!app.stop_oneoff_work());
        let answer = rx.try_recv();
        assert!(
            matches!(&answer, Ok(Action::OneoffCommandDone { message, .. }) if message == "no answer"),
            "{answer:?}"
        );
    }

    /// The first landing keeps its stop flag when the same run is merged once more.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_run_that_is_being_merged_is_not_merged_a_second_time() {
        const RUN: &str = "oneoff-20261103-142233";
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _rx) = app_on_the_driver_tab(dir.path());
        app.ctx.experimental = true;
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let key = format!("{OBS_ALIAS}/{RUN}");
        let landings = std::sync::Arc::clone(&app.oneoff_landings);
        landings
            .lock()
            .unwrap()
            .insert(key.clone(), std::sync::Arc::clone(&flag));
        app.update(Action::OneoffCommandRequested {
            alias: OBS_ALIAS.to_owned(),
            run_id: Some(RUN.to_owned()),
            command: crate::oneoff::OneoffCommand::Merge,
            unrelated: Vec::new(),
        });
        assert_eq!(status_text(&app), "This one-off is being merged already");
        let landings = landings.lock().unwrap();
        assert!(std::sync::Arc::ptr_eq(&landings[&key], &flag));
    }

    /// Every kind of launch takes the project's egress list, and none starts with a
    /// malformed one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_malformed_egress_list_refuses_every_launch() {
        use crate::oneoff::resume::ResumeFrom;
        const ONEOFF: &str = "oneoff-20261103-142233";
        let alias = || OBS_ALIAS.to_owned();
        for (request, refusal) in [
            (
                Action::DriverLaunchRequested {
                    alias: alias(),
                    run_id: LAUNCHER_RUN.to_owned(),
                    args: crate::cli::launch_defaults(),
                },
                format!("Not launching {LAUNCHER_RUN}"),
            ),
            (
                Action::OneoffRunRequested {
                    alias: alias(),
                    mode: crate::oneoff::Mode::Fast,
                    task: crate::oneoff::TaskSpec::Text("fix x".to_owned()),
                    model: "sonnet".to_owned(),
                },
                "Not starting a one-off".to_owned(),
            ),
            (
                Action::OneoffResumeRequested {
                    alias: alias(),
                    run_id: ONEOFF.to_owned(),
                    from: ResumeFrom::Branch,
                },
                "Not resuming".to_owned(),
            ),
            (
                Action::OneoffCommandRequested {
                    alias: alias(),
                    run_id: Some(ONEOFF.to_owned()),
                    command: crate::oneoff::OneoffCommand::Merge,
                    unrelated: Vec::new(),
                },
                "Not merging".to_owned(),
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, mut rx) = app_on_the_driver_tab(dir.path());
            app.launch_seams.launch = fake_launch;
            app.oneoff_seams = OneoffSeams { run: fake_oneoff };
            let project = app.ctx.config.projects.get_mut(OBS_ALIAS).unwrap();
            let malformed = serde_json::json!("api.example.com");
            project.extra.insert("driver".to_owned(), malformed);

            app.needs_redraw = false;
            app.update(request);
            let text = status_text(&app);
            let expected = format!("{refusal}: projects.{OBS_ALIAS}.");
            assert!(text.starts_with(&expected), "{text}");
            assert!(text.ends_with("must be an object"), "{text}");
            assert!(app.needs_redraw);
            assert!(app.oneoff_landings.lock().unwrap().is_empty());

            // Work that had started would hold a sender and answer.
            drop(app);
            let limit = std::time::Duration::from_secs(20);
            let answer = tokio::time::timeout(limit, rx.recv()).await;
            assert!(matches!(answer, Ok(None)), "{refusal}: {answer:?}");
        }
    }
}
