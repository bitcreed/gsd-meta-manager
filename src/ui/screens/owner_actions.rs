//! The actions the Owner inbox and the Owner block share. Argv comes only from the typed
//! [`RunCommand`], re-validated at launch (CWE-88); nothing is typed into a live session.
//! `A` writes nothing itself: only gsd-core's acknowledge command does, after an explicit Yes in a
//! popup that defaults to No.

use crate::background::Job;
use crate::session_detector::{ClaudeSession, SessionKind};
use crate::state_reader::owner_items::{
    dir_token, handoff_no_command_reason, is_command_token, is_phase_argument, is_workstream_name,
    scope_state, subdirectories, Kind, Lane, OwnerDigest, OwnerGroup, OwnerItem, RunCommand,
    RunVerb, Scope, CONTINUE_HERE_RESULT,
};
use crate::state_reader::phase_num::{PhaseIdConvention, PhaseNum};
use crate::state_reader::queue_md::GsdToolsCmd;
use crate::state_reader::ProjectState;
use crate::ui::screens::{AppContext, ScreenAction};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::ack_confirm::{AckConfirmScreen, AckHost};
use super::detail::shown;
use super::inbox::InboxKey;
use super::owner_block::GroupKey;
use super::owner_file_view::OwnerFileViewScreen;

/// The session list refreshes every 5 s and a scan may take 2 s: until the app sees the new
/// session, `v` would launch another one.
const RELAUNCH_HOLD: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Default)]
pub struct RecentLaunches(HashMap<InboxKey, Instant>);

impl RecentLaunches {
    /// Also drops expired rows.
    pub(crate) fn record(&mut self, row: InboxKey, now: Instant) {
        self.0.retain(|_, launched| is_held(*launched, now));
        self.0.insert(row, now);
    }

    /// Whether `row` was launched so recently that `v` must not launch it again.
    pub(crate) fn holds(&self, row: &InboxKey, now: Instant) -> bool {
        self.0
            .get(row)
            .is_some_and(|launched| is_held(*launched, now))
    }

    /// Drop the rows of project `alias`.
    pub(crate) fn forget(&mut self, alias: &str) {
        self.0.retain(|row, _| row.alias != alias);
    }
}

fn is_held(launched: Instant, now: Instant) -> bool {
    now.saturating_duration_since(launched) < RELAUNCH_HOLD
}

#[derive(Debug, Clone)]
pub(crate) struct RunPlan {
    pub alias: String,
    pub key: GroupKey,
    /// The project path: the child's cwd, never part of the argv.
    pub cwd: PathBuf,
    pub command: RunCommand,
    /// A live session whose working directory is exactly the project path.
    pub live_session: Option<ClaudeSession>,
}

impl RunPlan {
    /// The row, not the command, identifies where `v` was pressed: two debug rows of a project
    /// share a command.
    pub(crate) fn row(&self) -> InboxKey {
        InboxKey {
            alias: self.alias.clone(),
            key: self.key.clone(),
        }
    }

    /// As the owner types it: Codex spells a GSD command with `$` where Claude has `/`.
    pub(crate) fn typed_command(&self) -> String {
        let command = self.command.to_string();
        let codex = self
            .live_session
            .as_ref()
            .is_some_and(|session| session.kind == SessionKind::Codex);
        match command.strip_prefix('/') {
            Some(rest) if codex => format!("${rest}"),
            _ => command,
        }
    }
}

fn takes_phase(verb: RunVerb) -> bool {
    matches!(verb, RunVerb::VerifyWork | RunVerb::PlanPhaseGaps)
}

/// `Err` is the status line that says why nothing starts.
pub(crate) fn run_plan(
    ctx: &AppContext,
    alias: &str,
    group: &OwnerGroup,
) -> Result<RunPlan, String> {
    if group.lane == Lane::Blocked {
        return Err("No command for BLOCKED work: unblock it first".to_owned());
    }
    let no_command = || "No command for this row".to_owned();
    // `run` comes first: a row can count a file as not understood and still name what to run.
    let command = match group.run.clone() {
        Some(command) => command,
        None if group.counts.unreadable > 0 => {
            return Err("No command: the source file is unreadable".to_owned())
        }
        None => {
            return Err(handoff_no_command_reason(group)
                .map_or_else(no_command, |reason| format!("No command: {reason}")))
        }
    };
    if takes_phase(command.verb) {
        let token = command.phase.as_deref().ok_or_else(no_command)?;
        // CWE-88: every phase argv element is re-validated, whoever built the command.
        if !is_phase_argument(token) {
            return Err(format!(
                "Refused: {token} is not a safe phase token; nothing started"
            ));
        }
    }
    if let Some(name) = command.workstream.as_deref() {
        if !is_workstream_name(name) {
            return Err(format!(
                "Refused: {name} is not a safe workstream name; nothing started"
            ));
        }
    }
    if let Some(role) = command.role.as_deref() {
        if !crate::state_reader::session_handoffs::is_role_id(role) {
            return Err(format!(
                "Refused: {role} is not a safe role id; nothing started"
            ));
        }
    }
    let project = ctx.config.projects.get(alias).ok_or_else(no_command)?;
    // Exact path equality: a sibling that merely shares the path as a string prefix is another
    // project.
    let live_in_project = |kind: SessionKind| {
        ctx.active_sessions
            .iter()
            .find(|session| session.kind == kind && session.working_dir == project.path)
    };
    // A Claude command, so a Claude session comes before a Codex one.
    let live_session = live_in_project(SessionKind::Claude)
        .or_else(|| live_in_project(SessionKind::Codex))
        .cloned();
    Ok(RunPlan {
        alias: alias.to_owned(),
        key: GroupKey::of(group),
        cwd: project.path.clone(),
        command,
        live_session,
    })
}

/// Adds what to type to a successful focus message (`Switched to ...`); any other text passes
/// through.
pub(crate) fn focus_status(focus_message: String, typed: &str) -> String {
    if focus_message.starts_with(crate::multiplexer::FOCUS_OK_PREFIX) {
        format!("{focus_message} \u{b7} type {typed}")
    } else {
        focus_message
    }
}

fn launched_status(plan: &RunPlan) -> String {
    format!("Launched {} in {}", plan.command, plan.alias)
}

/// Focus the live session or launch a new one. Called only from [`run_in_background`]; tests pass
/// [`run_group`] a recording closure.
fn launch_real(plan: &RunPlan) -> String {
    // Under test the plan is recorded and nothing starts.
    #[cfg(test)]
    {
        RUN_LAUNCHES.with(|launches| launches.borrow_mut().push(plan.clone()));
        if let Some(answer) = NEXT_LAUNCH_ANSWER.with(|next| next.borrow_mut().take()) {
            return answer;
        }
        match &plan.live_session {
            Some(_) => focus_status(
                format!("{} {}", crate::multiplexer::FOCUS_OK_PREFIX, plan.alias),
                &plan.typed_command(),
            ),
            None => launched_status(plan),
        }
    }
    #[cfg(not(test))]
    {
        launch_run_real(plan)
    }
}

/// `v` in a key arm; the launch runs off the UI thread. A held key repeats, so a row just launched
/// is ignored for [`RELAUNCH_HOLD`], until the app sees the new session.
pub(crate) fn run_in_background(
    ctx: &mut AppContext,
    press: impl FnOnce(&mut AppContext, &mut dyn FnMut(&RunPlan) -> String) -> ScreenAction,
) -> ScreenAction {
    let mut chosen = None;
    let action = press(ctx, &mut |plan| {
        chosen = Some(plan.clone());
        format!("Starting {} in {}", plan.command, plan.alias)
    });
    let Some(plan) = chosen else {
        return action;
    };
    let row = plan.row();
    if ctx.recent_launches.holds(&row, Instant::now()) {
        return ScreenAction::SetStatusMessage(format!(
            "Already launched {} in {}",
            plan.command, plan.alias
        ));
    }
    super::session_open::launch_row(ctx, row, move || {
        let status = launch_real(&plan);
        let started = plan.live_session.is_none()
            && super::session_open::launch_started(&status, &launched_status(&plan));
        (status, started)
    })
}

#[cfg(not(test))]
fn launch_run_real(plan: &RunPlan) -> String {
    use super::detail::{owner_mux_argv, owner_terminal_argv, resolve_launch_plan};
    if let Some(session) = &plan.live_session {
        let message = crate::multiplexer::focus_message(session, &plan.alias);
        return focus_status(message, &plan.typed_command());
    }
    let launch_plan = resolve_launch_plan();
    crate::multiplexer::launch(
        &launch_plan,
        &plan.cwd,
        owner_mux_argv(&plan.command),
        &|term| owner_terminal_argv(term, &plan.command),
        &launched_status(plan),
    )
}

#[cfg(test)]
thread_local! {
    static RUN_LAUNCHES: std::cell::RefCell<Vec<RunPlan>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static NEXT_LAUNCH_ANSWER: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn answer_next_launch(status: &str) {
    NEXT_LAUNCH_ANSWER.with(|next| *next.borrow_mut() = Some(status.to_owned()));
}

#[cfg(test)]
pub(crate) fn take_run_launches() -> Vec<RunPlan> {
    RUN_LAUNCHES.with(|launches| std::mem::take(&mut *launches.borrow_mut()))
}

/// Run `group` of `alias`: the refusal text, or whatever `launch` reports.
pub(crate) fn run_group(
    ctx: &AppContext,
    alias: &str,
    group: &OwnerGroup,
    launch: &mut dyn FnMut(&RunPlan) -> String,
) -> String {
    match run_plan(ctx, alias, group) {
        Ok(plan) => launch(&plan),
        Err(message) => message,
    }
}

/// No Control and no Alt: a raw terminal delivers Ctrl-V (the paste reflex) as `v` with CONTROL,
/// likewise Ctrl-O, Ctrl-Y and Ctrl-G. Shift is allowed (`A`).
pub(crate) fn is_plain_action_key(modifiers: crossterm::event::KeyModifiers) -> bool {
    use crossterm::event::KeyModifiers as M;
    !modifiers.intersects(M::CONTROL | M::ALT)
}

/// The viewer is for the owner's checklists, not for a log left in `.planning/`.
pub(crate) const MAX_VIEW_BYTES: u64 = 1024 * 1024;

/// `rel` comes from a project file, so it is untrusted: the canonicalized target must be a regular
/// file inside the project's `.planning/`, at most [`MAX_VIEW_BYTES`] long, else `None`.
pub(crate) fn read_owner_file(project_root: &Path, rel: &str) -> Option<String> {
    let planning = project_root.join(".planning").canonicalize().ok()?;
    let target = project_root.join(rel).canonicalize().ok()?;
    if !target.starts_with(&planning) {
        return None;
    }
    // Never blocks (a FIFO would hold the one open job for good). One handle for type check and
    // read, so a swapped or grown file cannot get past the cap.
    let file = crate::state_reader::disk_status::open_regular_file(&target).ok()?;
    let bytes = read_capped(file, MAX_VIEW_BYTES)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// `None` when `source` holds more than `cap` bytes; reads at most `cap + 1`.
fn read_capped(source: impl std::io::Read, cap: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    source
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (u64::try_from(bytes.len()).ok()? <= cap).then_some(bytes)
}

/// What is left to do for a key once its row was looked up: usually a background job whose
/// answer opens a screen.
pub(crate) type KeyJob = Box<dyn FnOnce(&mut AppContext) -> ScreenAction>;

const READ_FILE: Job = Job::read("read owner file")
    .one_at_a_time("Still opening a file")
    .answers_in_place("Opening the file");

/// Shared by `o` and Enter on a check or file line, so the containment ([`read_owner_file`]) and
/// the refusal strings exist once.
fn view_file(
    ctx: &AppContext,
    alias: &str,
    file: &str,
    line: impl FnOnce(&str) -> Option<usize> + Send + 'static,
) -> Result<KeyJob, String> {
    if file.is_empty() {
        return Err("Cannot open this row: no source file".to_owned());
    }
    let refusal = format!("Cannot open {}: not readable", shown(file));
    let Some(project) = ctx.config.projects.get(alias) else {
        return Err(refusal);
    };
    let (root, alias, file) = (project.path.clone(), alias.to_owned(), file.to_owned());
    Ok(Box::new(move |ctx| {
        ctx.run_in_background(READ_FILE, move || {
            let screen = read_owner_file(&root, &file).map(|text| {
                let screen = OwnerFileViewScreen::new(&alias, &file, &text);
                screen.at_line(line(&text))
            });
            Box::new(move |_| match screen {
                Some(screen) => ScreenAction::Push(Box::new(screen)),
                None => ScreenAction::SetStatusMessage(refusal),
            })
        })
    }))
}

/// Pure (no read): shared by [`open_target`] and the row action model, so a hint and the key cannot
/// disagree.
pub(crate) fn open_files_refusal(files: &[String]) -> Option<String> {
    let count = files.iter().filter(|f| !f.is_empty()).count();
    match count {
        1 => None,
        0 => Some("Cannot open this row: no source file".to_owned()),
        // Enter on a `file PATH` line opens that file.
        n => Some(format!(
            "{n} files behind this row: expand it and press Enter on a file line"
        )),
    }
}

/// Acknowledging is file-level, so `A` never picks one file of a merged row for the owner.
pub(crate) fn merged_ack_refusal(files: usize) -> String {
    format!("{files} files behind this row: press g to pick a file in the Owner block, then A")
}

/// `o`: the row's one source file in the read-only viewer. Called from key arms only: never read on
/// the render path, nothing spawned.
pub(crate) fn open_target(
    ctx: &AppContext,
    alias: &str,
    files: &[String],
) -> Result<KeyJob, String> {
    if let Some(message) = open_files_refusal(files) {
        return Err(message);
    }
    let files: Vec<&String> = files.iter().filter(|f| !f.is_empty()).collect();
    let [file] = files.as_slice() else {
        return Err("Cannot open this row: no source file".to_owned());
    };
    view_file(ctx, alias, file, |_| None)
}

/// Enter on a check or `file PATH` line: the viewer at the line [`target_line`] finds. Called from
/// key arms only; no editor starts.
pub(crate) fn open_at(
    ctx: &AppContext,
    alias: &str,
    file: &str,
    group: Option<&OwnerGroup>,
    item: Option<&OwnerItem>,
) -> Result<KeyJob, String> {
    let (group, item) = (group.cloned(), item.cloned());
    view_file(ctx, alias, file, move |text| {
        target_line(text, group.as_ref(), item.as_ref())
    })
}

/// A role handoff's continue-here item has its own file; else the group's.
pub(crate) fn item_open_file<'a>(group: &'a OwnerGroup, item: &'a OwnerItem) -> &'a str {
    if group.kind == Kind::Handoff && item.result == CONTINUE_HERE_RESULT {
        &item.name
    } else {
        &group.file
    }
}

/// The longest prefix of an item name [`target_line`] searches for.
const NAME_PROBE_CHARS: usize = 40;

/// Whether `line` is an ATX heading: 1 to 6 `#`, then a space or a tab.
fn heading_body(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let hashes = line.chars().take_while(|c| *c == '#').count();
    let rest = line.get(hashes..)?;
    ((1..=6).contains(&hashes) && rest.starts_with([' ', '\t'])).then_some(rest)
}

/// `rest` begins with `token` and the token ends there: a `.`, `:` or `)`,
/// whitespace, or the end of the text.
fn starts_with_token(rest: &str, token: &str) -> bool {
    rest.strip_prefix(token).is_some_and(|tail| {
        tail.chars()
            .next()
            .is_none_or(|c| matches!(c, '.' | ':' | ')') || c.is_whitespace())
    })
}

/// The `str::lines` index (the viewer's own) of the item, else of the phase heading. The readers
/// carry no line numbers, so this is a plain text search, no regex, on text a project controls. A
/// UAT matches by numbered heading first, other kinds by name: VERIFICATION synthesizes its test
/// numbers.
pub(crate) fn target_line(
    text: &str,
    group: Option<&OwnerGroup>,
    item: Option<&OwnerItem>,
) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let probe = item.or_else(|| group.and_then(|g| g.items.first()));
    if let Some(item) = probe {
        let token = item
            .test
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let heading = || {
            let token = token?;
            lines.iter().position(|line| {
                heading_body(line).is_some_and(|rest| starts_with_token(rest.trim_start(), token))
            })
        };
        let name = || {
            let first = item.name.lines().next().unwrap_or_default().trim();
            let needle: String = first.chars().take(NAME_PROBE_CHARS).collect();
            let needle = needle.trim_end();
            if needle.chars().count() < 3 {
                return None;
            }
            lines
                .iter()
                .position(|line| line.contains(needle))
                .or_else(|| {
                    let lower = needle.to_ascii_lowercase();
                    lines
                        .iter()
                        .position(|line| line.to_ascii_lowercase().contains(&lower))
                })
        };
        let numbered = || {
            let token = token?;
            lines.iter().position(|line| {
                line.trim_start()
                    .strip_prefix(token)
                    .and_then(|tail| tail.strip_prefix('.'))
                    .is_some_and(|tail| tail.starts_with(char::is_whitespace))
            })
        };
        let uat = group.is_some_and(|g| g.kind == Kind::Uat);
        let found = if uat {
            heading().or_else(name).or_else(numbered)
        } else {
            name().or_else(heading).or_else(numbered)
        };
        if found.is_some() {
            return found;
        }
    }
    let phase = group
        .map(|g| g.phase.trim())
        .filter(|p| !p.is_empty())?
        .to_ascii_lowercase();
    let wanted = format!("phase {phase}");
    lines.iter().position(|line| {
        heading_body(line).is_some_and(|rest| {
            let rest = rest.to_ascii_lowercase();
            // `phase 2` must not match a `Phase 24` heading.
            rest.match_indices(&wanted).any(|(at, _)| {
                !rest[at + wanted.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
            })
        })
    })
}

/// Spelled once in `src/`: `tests/owner_open_conformance.rs` allows only this file, on lines that
/// also name the acknowledge subcommand, so the read verb stays unreachable from the product.
pub const ACK_VERB: [&str; 2] = ["audit-open", "acknowledge"];

/// Defined on every target: the timeout status line spells it.
const ACK_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// In characters.
const ACK_LINE_CAP: usize = 120;

/// gsd-core resolves the workstream from `--ws`, `GSD_WORKSTREAM`, then a pointer keyed by session
/// variables (`SESSION_KEY_ENV_VARS`): an inherited value would send a root-scoped write into a
/// workstream's file. `GSD_PROJECT` goes too. Also removed for the Config tab's children
/// ([`run_gsd_tools`]).
pub const ACK_ENV_REMOVE: &[&str] = &[
    "GSD_WORKSTREAM",
    "GSD_PROJECT",
    "GSD_SESSION_KEY",
    "CODEX_THREAD_ID",
    "CLAUDE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SSE_PORT",
    "OPENCODE_SESSION_ID",
    "GEMINI_SESSION_ID",
    "CURSOR_SESSION_ID",
    "WINDSURF_SESSION_ID",
    "TERM_SESSION_ID",
    "WT_SESSION",
    "TMUX_PANE",
    "ZELLIJ_SESSION_NAME",
];

/// What `A` acknowledges; every argv value is validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckTarget {
    /// gsd-core's category: `uat_gaps`, `verification_gaps`, `context_questions`
    /// or `debug_sessions`.
    pub category: &'static str,
    /// The marker's milestone: the project's (or the workstream's) current one.
    pub milestone: String,
    /// The phase directory token exactly as the reader carries it (`03`, `18.1`),
    /// never the roadmap number. `None` for a debug session.
    pub phase: Option<String>,
    /// The file's basename. `None` for a debug session.
    pub file: Option<String>,
    /// A debug session's file stem. `None` for the phase-scoped categories.
    pub slug: Option<String>,
    pub archived_milestone: Option<String>,
    pub workstream: Option<String>,
    /// Project-relative, POSIX; shown to the owner, never an argv element.
    pub rel_file: String,
    /// The items the marker hides: every group of this file in every lane.
    pub items: usize,
}

impl AckTarget {
    pub fn name(&self) -> &str {
        self.file
            .as_deref()
            .or(self.slug.as_deref())
            .unwrap_or(&self.rel_file)
    }
}

pub(crate) fn basename(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Non-empty, identity alphabet only, not flag-shaped (CWE-88).
fn is_flag_value(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('-') && value.chars().all(crate::text::is_identity_char)
}

/// gsd-core labels an archive below a workstream `<workstream>/<version>` (#7419), also under
/// `--ws`. Only the group's own workstream may precede the slash.
fn is_archive_label(label: &str, workstream: Option<&str>) -> bool {
    let version = workstream
        .and_then(|ws| label.strip_prefix(ws)?.strip_prefix('/'))
        .unwrap_or(label);
    is_flag_value(version)
}

/// gsd-core has no spelling for the root, so while `.planning/active-workstream` names a workstream
/// (`active_workstream_set`) a root-scoped group is refused: the write could be redirected.
pub fn ack_target_for(
    alias: &str,
    state: &ProjectState,
    digest: &OwnerDigest,
    group: &OwnerGroup,
    active_workstream_set: bool,
) -> Result<AckTarget, String> {
    let name = basename(&group.file);
    if group.lane == Lane::Blocked {
        return Err("Cannot acknowledge a BLOCKED row: gsd-core has no category for it".to_owned());
    }
    if group.acknowledged {
        return Err(format!("Already acknowledged: {name}"));
    }
    let category = match group.kind {
        Kind::Uat => "uat_gaps",
        Kind::Verification => "verification_gaps",
        Kind::ContextQuestions => "context_questions",
        Kind::Debug => "debug_sessions",
        Kind::Handoff => {
            return Err("Cannot acknowledge a handoff: gsd-core has no category for it".to_owned())
        }
        Kind::Checkpoint => {
            return Err(
                "Cannot acknowledge a checkpoint: gsd-core has no category for it".to_owned(),
            )
        }
        Kind::Deferred => {
            return Err(
                "Cannot acknowledge deferred items: gsd-core has no category for it".to_owned(),
            )
        }
        Kind::WorkstreamIdle => {
            return Err(
                "Cannot acknowledge an idle workstream: start its next milestone or close it"
                    .to_owned(),
            )
        }
    };
    let refused =
        |what: &str, value: &str| format!("Refused: {value} is not a safe {what}; nothing started");
    if let Some(ws) = group.workstream.as_deref() {
        if !is_workstream_name(ws) {
            return Err(refused("workstream name", ws));
        }
    }
    let milestone = match group.workstream.as_deref() {
        Some(ws) => state
            .workstreams
            .iter()
            .find(|candidate| candidate.name == ws)
            .map(|candidate| candidate.state.milestone.trim().to_owned()),
        None => Some(state.milestone.trim().to_owned()),
    }
    .filter(|version| !version.is_empty())
    .ok_or_else(|| format!("Cannot acknowledge: {alias} has no known milestone version"))?;
    if !is_flag_value(&milestone) {
        return Err(refused("milestone version", &milestone));
    }
    if !is_flag_value(name) {
        return Err(refused("file name", name));
    }
    let archived_milestone = match &group.scope {
        Scope::Current => None,
        Scope::Archived { label, .. } => {
            if !is_archive_label(label, group.workstream.as_deref()) {
                return Err(refused("milestone label", label));
            }
            Some(label.clone())
        }
    };
    let (phase, file, slug) = if category == "debug_sessions" {
        let stem = name.strip_suffix(".md").unwrap_or(name);
        if !is_flag_value(stem) {
            return Err(refused("file name", stem));
        }
        (None, None, Some(stem.to_owned()))
    } else {
        let token = ack_phase_token(state, group).map_err(|bad| refused("phase token", &bad))?;
        (Some(token), Some(name.to_owned()), None)
    };
    if group.workstream.is_none() && active_workstream_set {
        return Err(format!(
            "Cannot acknowledge {name}: {alias} has an active workstream set; run it in the project"
        ));
    }
    let items = digest
        .groups
        .iter()
        .filter(|other| other.file == group.file && other.workstream == group.workstream)
        .map(|other| other.counts.checks)
        .sum();
    Ok(AckTarget {
        category,
        milestone,
        phase,
        file,
        slug,
        archived_milestone,
        workstream: group.workstream.clone(),
        rel_file: group.file.clone(),
        items,
    })
}

/// gsd-core 1.26.0 matches a directory by its leading numeric token, else its whole name, never the
/// identity. A project-code directory (`XR-03-demo`) goes by name, since `03` would name a `03-…`
/// directory beside it. `Err` carries the value for the refusal.
fn ack_phase_token(state: &ProjectState, group: &OwnerGroup) -> Result<String, String> {
    if !is_phase_argument(&group.phase) {
        return Err(group.phase.clone());
    }
    let identity = &scope_state(state, group.workstream.as_deref()).identity;
    let recognized = identity.is_custom()
        || identity.is_bracket()
        || is_command_token(&group.phase)
        || PhaseNum::parse(&group.phase).is_some();
    // `<root>/<tree>/<dir>/<file>`: the directory is the file's parent.
    let dir = group.file.rsplit('/').nth(1).unwrap_or_default();
    let token = dir_token(dir);
    if recognized && is_phase_argument(&token) {
        Ok(token)
    } else {
        Err(group.phase.clone())
    }
}

/// The directories sharing the target's leading number, which acknowledge cannot tell apart by
/// number. `None` without a phase. Reads the disk.
fn phase_dir_rivals<'a>(root: &Path, target: &'a AckTarget) -> Option<(&'a str, Vec<String>)> {
    target.phase.as_ref()?;
    // `<root>/<tree>/<dir>/<file>`: the tree is `phases`, an archive or a workstream's.
    let mut parts = target.rel_file.rsplitn(3, '/').skip(1);
    let (dir, tree) = (parts.next()?, parts.next()?);
    let token = dir_token(dir);
    let mut rivals = subdirectories(&root.join(tree));
    rivals.retain(|other| other != dir && dir_token(other) == token);
    Some((dir, rivals))
}

/// The number while one directory has it, else the directory name, which gsd-core 1.26.0 and later
/// match exactly (#7419); older ones know only the number and write nothing for a name. A shared
/// number with an unsafe directory name is refused. Reads the disk.
pub fn phase_dir_argument(root: &Path, target: &AckTarget) -> Result<Option<String>, String> {
    match phase_dir_rivals(root, target) {
        Some((dir, rivals)) if !rivals.is_empty() => {
            if is_phase_argument(dir) {
                Ok(Some(dir.to_owned()))
            } else {
                Err(format!(
                    "Cannot acknowledge {}: {dir} and {} share the number {}, and {dir} is not a \
                     safe argument",
                    target.name(),
                    rivals.join(", "),
                    dir_token(dir)
                ))
            }
        }
        _ => Ok(target.phase.clone()),
    }
}

/// One argv element per flag and per value, never an interpreter string.
pub fn ack_args(target: &AckTarget) -> Vec<String> {
    let mut args: Vec<String> = ACK_VERB.iter().map(|part| (*part).to_owned()).collect();
    let mut flag = |name: &str, value: &str| {
        args.push(format!("--{name}"));
        args.push(value.to_owned());
    };
    flag("category", target.category);
    flag("milestone", &target.milestone);
    if let Some(slug) = &target.slug {
        flag("slug", slug);
    }
    if let Some(phase) = &target.phase {
        flag("phase", phase);
    }
    if let Some(file) = &target.file {
        flag("file", file);
    }
    if let Some(label) = &target.archived_milestone {
        flag("archived-milestone", label);
    }
    if let Some(ws) = &target.workstream {
        flag("ws", ws);
    }
    args
}

/// An acknowledge ready to run: what the popup shows is what [`run_ack`] runs.
#[derive(Debug, Clone)]
pub(crate) struct AckRequest {
    pub alias: String,
    /// The project path: the child's cwd.
    pub cwd: PathBuf,
    /// `node`, or a `gsd-tools` found on PATH.
    pub program: String,
    /// The launcher's prefix (the `.cjs` path), then [`ack_args`].
    pub argv: Vec<String>,
    /// Its `phase` is the directory's number; `argv` carries `phase_argument`.
    pub target: AckTarget,
    pub phase_argument: Option<String>,
    /// So Yes can find the group again.
    pub key: InboxKey,
}

impl AckRequest {
    pub(crate) fn command_line(&self) -> Vec<&str> {
        std::iter::once(self.program.as_str())
            .chain(self.argv.iter().map(String::as_str))
            .collect()
    }
}

/// An unreadable pointer file counts as set: the safe answer is the refusal.
pub(crate) fn active_workstream_is_set(project: &Path) -> bool {
    match std::fs::read_to_string(project.join(".planning").join("active-workstream")) {
        Ok(text) => !text.trim().is_empty(),
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

pub(crate) fn on_path(path: Option<&std::ffi::OsStr>, name: &str) -> bool {
    let Some(path) = path else {
        return false;
    };
    std::env::split_paths(path)
        .any(|dir| dir.join(name).is_file() || dir.join(format!("{name}.exe")).is_file())
}

pub(crate) fn line_count(lines: usize) -> String {
    if lines == 1 {
        "1 line".to_owned()
    } else {
        format!("{lines} lines")
    }
}

/// Exactly the lines `gsd-meta-manager inbox` prints for the groups, or the refusal over 64 KiB.
pub(crate) fn copy_text(
    alias: &str,
    convention: PhaseIdConvention,
    groups: &[OwnerGroup],
) -> Result<(String, usize), String> {
    let lines: Vec<String> = groups
        .iter()
        .flat_map(|group| crate::inbox::group_checklist(alias, convention, group))
        .collect();
    finish_copy_text(lines, &list_command(groups))
}

/// `inbox --all` lists every lane, but archived or acknowledged work only on request.
fn list_command(groups: &[OwnerGroup]) -> String {
    let archived = groups
        .iter()
        .any(|group| matches!(group.scope, Scope::Archived { .. }));
    let acknowledged = groups.iter().any(|group| group.acknowledged);
    let include: Vec<&str> = [(archived, "archived"), (acknowledged, "acknowledged")]
        .into_iter()
        .filter_map(|(any, word)| any.then_some(word))
        .collect();
    if include.is_empty() {
        LIST_ALL.to_owned()
    } else {
        format!("{LIST_ALL} --include {}", include.join(","))
    }
}

const LIST_ALL: &str = "gsd-meta-manager inbox --all";

/// The lines `inbox ALIAS` prints for the entry, so a merged row copies every file's items.
pub(crate) fn copy_entry_text(
    alias: &str,
    convention: PhaseIdConvention,
    entry: &crate::state_reader::owner_items::TriageEntry,
) -> Result<(String, usize), String> {
    finish_copy_text(
        crate::inbox::entry_checklist(alias, convention, entry),
        &list_command(entry.parts()),
    )
}

/// Every registered project's archived groups (or only `only`'s), in the CLI's order.
pub(crate) fn old_debt_text(
    ctx: &AppContext,
    only: Option<&str>,
) -> Result<(String, usize), String> {
    let mut aliases: Vec<String> = match only {
        Some(alias) => vec![alias.to_owned()],
        None => ctx.config.projects.keys().cloned().collect(),
    };
    aliases.sort();
    let mut groups: Vec<(String, PhaseIdConvention, &OwnerGroup)> = Vec::new();
    for alias in aliases {
        if let Some(digest) = ctx.owner_digest(&alias) {
            groups.extend(
                digest
                    .groups
                    .iter()
                    .map(|g| (alias.clone(), digest.phase_convention, g)),
            );
        }
    }
    let lines = crate::inbox::old_debt_checklist(&groups);
    if lines.is_empty() {
        return Err("Nothing to copy: no old debt is listed".to_owned());
    }
    finish_copy_text(lines, &format!("{LIST_ALL} --include archived"))
}

/// The refusal over 64 KiB names `command`, which lists the same in a terminal.
fn finish_copy_text(lines: Vec<String>, command: &str) -> Result<(String, usize), String> {
    if lines.is_empty() {
        return Err("Nothing to copy: the group is no longer listed".to_owned());
    }
    let mut text = lines.join("\n");
    text.push('\n');
    if text.len() > crate::clipboard::MAX_COPY_BYTES {
        return Err(format!(
            "Too large to copy ({} KiB): run {command} in a terminal",
            text.len().div_ceil(1024)
        ));
    }
    Ok((text, lines.len()))
}

/// `y` on the fold line: only Old debt copies; the other folds say why not.
pub(crate) fn fold_copy(
    ctx: &mut AppContext,
    fold: Option<crate::ui::screens::owner_block::Fold>,
    only: Option<&str>,
) -> Result<ScreenAction, String> {
    use crate::ui::screens::owner_block::Fold;
    match fold {
        Some(Fold::OldDebt) => {
            let (text, lines) = old_debt_text(ctx, only)?;
            Ok(copy(ctx, text, lines))
        }
        Some(Fold::Stale) => Err("Nothing to copy: open Stale and copy one phase".to_owned()),
        Some(Fold::Acknowledged) => Err(
            "Nothing to copy: acknowledged items are hidden until their file changes".to_owned(),
        ),
        Some(Fold::Todos) => Err("Nothing to copy: todos are only counted here".to_owned()),
        None => Err("Select a group row to copy its checklist".to_owned()),
    }
}

/// A native tool on a blocking task, else OSC 52. The status claims nothing before the tool
/// answers; for OSC 52 only that it was sent.
pub(crate) fn copy(ctx: &mut AppContext, text: String, lines: usize) -> ScreenAction {
    const FIND_TOOL: Job = Job::read("find clipboard tool")
        .one_at_a_time("Already copying; wait for it to finish")
        .answers_in_place("Copying");
    ctx.run_in_background(FIND_TOOL, move || {
        let tool = crate::clipboard::pick_tool(&clipboard_probes());
        Box::new(move |ctx| {
            ctx.needs_redraw = true;
            if let Some(tool) = tool {
                start_native_copy(ctx, tool, text, lines);
                return ScreenAction::None;
            }
            ctx.status_message = Some((
                format!(
                    "Sent {} to the terminal clipboard (OSC 52; the terminal must allow it)",
                    line_count(lines)
                ),
                std::time::Instant::now(),
            ));
            ScreenAction::WriteOsc52(crate::clipboard::osc52(&text))
        })
    })
}

#[cfg(not(test))]
fn clipboard_probes() -> crate::clipboard::ClipboardProbes {
    crate::clipboard::probe()
}

#[cfg(not(test))]
fn start_native_copy(
    ctx: &mut AppContext,
    tool: crate::clipboard::Tool,
    text: String,
    lines: usize,
) {
    ctx.start_copy(tool, text, lines);
}

// No unit test reads this machine's environment or starts a real clipboard tool.
#[cfg(test)]
thread_local! {
    static SEAM_PROBES: std::cell::RefCell<Option<crate::clipboard::ClipboardProbes>> =
        const { std::cell::RefCell::new(None) };
    static SEAM_RAN: std::cell::RefCell<Vec<(crate::clipboard::Tool, String, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn force_clipboard(probes: Option<crate::clipboard::ClipboardProbes>) {
    SEAM_PROBES.with(|p| *p.borrow_mut() = probes);
    SEAM_RAN.with(|r| r.borrow_mut().clear());
}

/// The `(tool, text, lines)` the seam received, oldest first.
#[cfg(test)]
pub(crate) fn seam_ran() -> Vec<(crate::clipboard::Tool, String, usize)> {
    SEAM_RAN.with(|r| r.borrow().clone())
}

#[cfg(test)]
fn clipboard_probes() -> crate::clipboard::ClipboardProbes {
    SEAM_PROBES.with(|p| {
        p.borrow()
            .clone()
            .unwrap_or(crate::clipboard::ClipboardProbes {
                os: "linux",
                wayland_display: false,
                display: false,
                on_path: Vec::new(),
            })
    })
}

#[cfg(test)]
fn start_native_copy(
    _ctx: &mut AppContext,
    tool: crate::clipboard::Tool,
    text: String,
    lines: usize,
) {
    SEAM_RAN.with(|r| r.borrow_mut().push((tool, text, lines)));
}

#[cfg(test)]
thread_local! {
    /// Per thread, so parallel tests don't see each other's and none depends on this machine's
    /// install. `Some(None)` is "none installed".
    static FORCED_LAUNCHER: std::cell::RefCell<Option<Option<GsdToolsCmd>>> =
        const { std::cell::RefCell::new(None) };
}

/// With no event channel in `ctx` nothing goes to another thread; a status message is an `Err`.
#[cfg(test)]
pub(crate) fn opened(
    ctx: &mut AppContext,
    job: impl FnOnce(&AppContext) -> Result<KeyJob, String>,
) -> Result<ScreenAction, String> {
    match job(ctx)?(ctx) {
        ScreenAction::SetStatusMessage(message) => Err(message),
        action => Ok(action),
    }
}

#[cfg(test)]
pub(crate) fn ack_request_now(
    ctx: &AppContext,
    alias: &str,
    group: &OwnerGroup,
) -> Result<AckRequest, String> {
    ack_request(ctx, alias, group)?()
}

/// `None` is "no gsd-tools installed".
#[cfg(test)]
pub(crate) fn force_launcher(launcher: Option<GsdToolsCmd>) {
    FORCED_LAUNCHER.with(|cell| *cell.borrow_mut() = Some(launcher));
}

/// A plain `gsd-tools`: no `node`, so no PATH probe.
#[cfg(test)]
pub(crate) fn test_launcher() -> GsdToolsCmd {
    GsdToolsCmd {
        program: "gsd-tools".to_owned(),
        prefix_args: Vec::new(),
    }
}

/// [`resolve_launcher`] searches the user's install only, so the advice is a global one.
pub(crate) const GSD_TOOLS_NOT_FOUND: &str = "gsd-tools not found in your user install (a \
     project's own copy is not used). Install: npx -y @opengsd/gsd-core@latest --claude --global";

/// The user's own gsd-core install only, never one the project ships: the project is untrusted and
/// the child gets the TUI's environment. Under `cfg(test)` nothing resolves, so no test runs this
/// machine's gsd-core.
pub(crate) fn resolve_launcher() -> Option<GsdToolsCmd> {
    #[cfg(test)]
    {
        FORCED_LAUNCHER.with(|cell| cell.borrow().clone()).flatten()
    }
    #[cfg(not(test))]
    {
        crate::state_reader::queue_md::resolve_user_gsd_tools()
    }
}

fn ack_inputs<'a>(
    ctx: &'a AppContext,
    alias: &str,
) -> Result<(&'a Path, &'a ProjectState, &'a OwnerDigest), String> {
    let project = ctx
        .config
        .projects
        .get(alias)
        .ok_or_else(|| format!("Cannot acknowledge: {alias} is not a registered project"))?;
    let no_milestone = || format!("Cannot acknowledge: {alias} has no known milestone version");
    let state = ctx.project_states.get(alias).ok_or_else(no_milestone)?;
    let digest = ctx
        .owner_digest(alias)
        .ok_or_else(|| format!("Cannot acknowledge: {alias} has no owner data yet"))?;
    Ok((project.path.as_path(), state, digest))
}

/// The pure part of [`ack_request`] (no pointer file, no launcher): the row action model calls it
/// while rendering, so a hint never lists a key this refuses.
pub(crate) fn ack_refusal(ctx: &AppContext, alias: &str, group: &OwnerGroup) -> Option<String> {
    let (_, state, digest) = match ack_inputs(ctx, alias) {
        Ok(inputs) => inputs,
        Err(message) => return Some(message),
    };
    ack_target_for(alias, state, digest, group, false).err()
}

/// `Err` is the status line. The answer reads the disk and looks for gsd-tools, so it runs in the
/// background.
pub(crate) fn ack_request(
    ctx: &AppContext,
    alias: &str,
    group: &OwnerGroup,
) -> Result<impl FnOnce() -> Result<AckRequest, String> + Send + 'static, String> {
    let (path, state, digest) = ack_inputs(ctx, alias)?;
    let target = ack_target_for(alias, state, digest, group, false)?;
    let with_workstream_set = ack_target_for(alias, state, digest, group, true);
    let cwd = path.to_path_buf();
    let alias = alias.to_owned();
    let key = InboxKey {
        alias: alias.clone(),
        key: GroupKey::of(group),
    };
    Ok(move || {
        if active_workstream_is_set(&cwd) {
            with_workstream_set?;
        }
        let phase_argument = phase_dir_argument(&cwd, &target)?;
        let launcher = resolve_launcher().ok_or_else(|| GSD_TOOLS_NOT_FOUND.to_owned())?;
        if launcher.program == "node" && !on_path(std::env::var_os("PATH").as_deref(), "node") {
            return Err("Cannot acknowledge: node not found on PATH".to_owned());
        }
        let mut argv = launcher.prefix_args;
        argv.extend(ack_args(&AckTarget {
            phase: phase_argument.clone(),
            ..target.clone()
        }));
        Ok(AckRequest {
            alias,
            cwd,
            program: launcher.program,
            argv,
            target,
            phase_argument,
            key,
        })
    })
}

/// `A` from both surfaces, so refusals, busy rule and popup match. Called from key arms only;
/// starts nothing.
pub(crate) fn ack_open(
    ctx: &AppContext,
    alias: &str,
    group: &OwnerGroup,
    host: AckHost,
) -> Result<KeyJob, String> {
    const PREPARE: Job = Job::read("prepare acknowledge")
        .one_at_a_time("Still preparing the last one")
        .answers_in_place("Preparing to acknowledge");
    let request = ack_request(ctx, alias, group)?;
    Ok(Box::new(move |ctx| {
        ctx.run_in_background(PREPARE, move || {
            let request = request();
            Box::new(move |ctx| match request {
                Ok(request) => {
                    let file = (request.alias.clone(), request.target.rel_file.clone());
                    if ctx.owner_ack_busy.contains(&file) {
                        let name = request.target.name();
                        let message = format!("Already acknowledging {name}");
                        return ScreenAction::SetStatusMessage(message);
                    }
                    ScreenAction::Push(Box::new(AckConfirmScreen::new(host, request)))
                }
                Err(message) => ScreenAction::SetStatusMessage(message),
            })
        })
    }))
}

/// Yes re-checks target and `--phase` value against the current state; only the item count may
/// differ. Reads the disk: call it in the job that runs the command, so nothing comes in between.
pub(crate) fn ack_recheck(
    ctx: &AppContext,
    req: &AckRequest,
    group: &OwnerGroup,
) -> Result<impl FnOnce() -> Result<(), String> + Send + 'static, String> {
    let gone = || "Group is no longer listed; nothing acknowledged".to_owned();
    let project = ctx.config.projects.get(&req.alias).ok_or_else(gone)?;
    let state = ctx.project_states.get(&req.alias).ok_or_else(gone)?;
    let digest = ctx.owner_digest(&req.alias).ok_or_else(gone)?;
    let now = ack_target_for(&req.alias, state, digest, group, false)?;
    let with_workstream_set = ack_target_for(&req.alias, state, digest, group, true);
    let same = AckTarget {
        items: req.target.items,
        ..now
    } == req.target;
    if !same {
        return Err("The file changed since the popup opened; nothing acknowledged".to_owned());
    }
    let root = project.path.clone();
    let target = req.target.clone();
    let shown = req.phase_argument.clone();
    Ok(move || {
        if active_workstream_is_set(&root) {
            with_workstream_set?;
        }
        if phase_dir_argument(&root, &target)? == shown {
            return Ok(());
        }
        Err(match phase_dir_rivals(&root, &target) {
            Some((dir, rivals)) if !rivals.is_empty() => format!(
                "{} now shares the number of {dir}; nothing acknowledged",
                rivals.join(", ")
            ),
            _ => "The phase directories changed since the popup opened; nothing acknowledged"
                .to_owned(),
        })
    })
}

/// Exit 0 is done; else the last non-empty stderr line (gsd-tools prints a defaults warning first),
/// else the first stdout line.
pub(crate) fn ack_outcome(name: &str, success: bool, stdout: &[u8], stderr_line: &str) -> String {
    if success {
        return format!("Acknowledged {name} via gsd-core (uncommitted)");
    }
    let from_stdout = || {
        String::from_utf8_lossy(stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    let line = if stderr_line.trim().is_empty() {
        from_stdout()
    } else {
        stderr_line.trim().to_owned()
    };
    let line: String = line.chars().take(ACK_LINE_CAP).collect();
    format!("Acknowledge failed: {line}")
}

/// `(success, stdout, last non-empty stderr line)`.
pub(crate) type GsdToolsExit = (bool, Vec<u8>, String);

/// A bounded direct child with every [`ACK_ENV_REMOVE`] variable removed; shared by acknowledge and
/// the Config tab's saves. `Err` says why there is no result (not started, killed over `budget`,
/// wait failed).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn run_gsd_tools(
    program: &str,
    argv: &[String],
    cwd: &Path,
    env: &[(&str, &str)],
    budget: std::time::Duration,
) -> Result<GsdToolsExit, crate::bounded_output::BoundedFailure> {
    let args: Vec<std::ffi::OsString> = argv.iter().map(std::ffi::OsString::from).collect();
    let (output, stderr_line) = crate::launcher::process::try_run_bounded_with_stderr_env(
        program,
        &args,
        Some(cwd),
        ACK_ENV_REMOVE,
        env,
        budget,
    )?;
    Ok((output.status.success(), output.stdout, stderr_line))
}

/// The bounded runner is Linux and macOS only, like the launcher module: elsewhere the child fails
/// visibly.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn run_gsd_tools(
    _program: &str,
    _argv: &[String],
    cwd: &Path,
    _env: &[(&str, &str)],
    _budget: std::time::Duration,
) -> Result<GsdToolsExit, crate::bounded_output::BoundedFailure> {
    tracing::warn!(cwd = %cwd.display(), "running gsd-tools is not supported here");
    Ok((
        false,
        Vec::new(),
        "running gsd-core is not supported on this platform".to_owned(),
    ))
}

fn spawn_ack(
    req: &AckRequest,
    budget: std::time::Duration,
) -> Result<GsdToolsExit, crate::bounded_output::BoundedFailure> {
    run_gsd_tools(&req.program, &req.argv, &req.cwd, &[], budget)
}

/// A start failure says nothing ran; a budget overrun says nothing is confirmed.
fn ack_failure_line(
    req: &AckRequest,
    failure: crate::bounded_output::BoundedFailure,
    budget: std::time::Duration,
) -> String {
    use crate::bounded_output::BoundedFailure as F;
    match failure {
        F::TimedOut => format!(
            "Acknowledge timed out after {} s: nothing is confirmed, check git status in {}",
            budget.as_secs(),
            req.alias
        ),
        F::Spawn(kind) | F::Sink(kind) => {
            format!("Acknowledge failed: could not start gsd-tools ({kind}); nothing was run")
        }
        F::Io(kind) => format!(
            "Acknowledge failed: lost gsd-tools while it ran ({kind}); nothing is confirmed, check git status in {}",
            req.alias
        ),
    }
}

/// Blocks up to [`ACK_BUDGET`]: call only on `spawn_blocking`.
pub(crate) fn run_ack(req: &AckRequest) -> String {
    run_ack_within(req, ACK_BUDGET)
}

fn run_ack_within(req: &AckRequest, budget: std::time::Duration) -> String {
    let (success, stdout, stderr_line) = match spawn_ack(req, budget) {
        Ok(done) => done,
        Err(failure) => {
            tracing::warn!(alias = %req.alias, file = %req.target.rel_file, ?failure, "owner acknowledge did not finish");
            return ack_failure_line(req, failure, budget);
        }
    };
    if success {
        tracing::info!(alias = %req.alias, file = %req.target.rel_file, "owner acknowledge done");
    } else {
        let output: String = String::from_utf8_lossy(&stdout)
            .chars()
            .take(2000)
            .collect();
        tracing::warn!(
            alias = %req.alias,
            file = %req.target.rel_file,
            stderr = %stderr_line,
            stdout = %output,
            "owner acknowledge failed"
        );
    }
    ack_outcome(req.target.name(), success, &stdout, &stderr_line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::owner_items::GroupCounts;
    use crate::ui::screens::tests::ctx_with_aliases;

    fn group(lane: Lane, run: Option<RunCommand>) -> OwnerGroup {
        OwnerGroup {
            lane,
            kind: Kind::Uat,
            scope: Scope::Current,
            workstream: None,
            phase: "24".to_owned(),
            phase_name: "clock-faces".to_owned(),
            file: "phases/24/24-UAT.md".to_owned(),
            file_status: "partial".to_owned(),
            closes_phase: true,
            bookkeeping_only: false,
            acknowledged: false,
            age_days: Some(2),
            stale: false,
            command: run.as_ref().map(ToString::to_string),
            run,
            supersedes: Vec::new(),
            counts: GroupCounts::default(),
            items: Vec::new(),
        }
    }

    fn verify(phase: Option<&str>, ws: Option<&str>) -> RunCommand {
        RunCommand {
            verb: RunVerb::VerifyWork,
            phase: phase.map(str::to_owned),
            workstream: ws.map(str::to_owned),
            role: None,
        }
    }

    fn resume_role(role: &str) -> RunCommand {
        RunCommand {
            verb: RunVerb::ResumeWork,
            phase: None,
            workstream: None,
            role: Some(role.to_owned()),
        }
    }

    #[test]
    fn run_plan_refusals() {
        let ctx = ctx_with_aliases(&["alder-api"]);
        let mut unreadable = group(Lane::Fix, None);
        unreadable.counts.unreadable = 1;
        let mut debt = group(Lane::Test, None);
        debt.scope = Scope::Archived {
            label: "v1.0".to_owned(),
            rank: 0,
        };
        let plan_gaps_no_phase = group(
            Lane::Fix,
            Some(RunCommand {
                verb: RunVerb::PlanPhaseGaps,
                phase: None,
                workstream: None,
                role: None,
            }),
        );
        let handoff_of = |file: &str| {
            let mut g = group(Lane::Decide, None);
            g.kind = Kind::Handoff;
            g.file = file.to_owned();
            g
        };
        let cases: Vec<(OwnerGroup, &str)> = vec![
            (
                handoff_of(".planning/HANDOFF.s1.json"),
                "No command: only the pausing session resumes it",
            ),
            (
                handoff_of(".planning/HANDOFF.claimed.reviewer.s2.json"),
                "No command: claimed by another session",
            ),
            (
                handoff_of(".planning/HANDOFF.json"),
                "No command for this row",
            ),
            (
                group(Lane::Blocked, Some(verify(Some("24"), None))),
                "No command for BLOCKED work: unblock it first",
            ),
            (unreadable, "No command: the source file is unreadable"),
            (debt, "No command for this row"),
            (
                group(Lane::Test, Some(verify(None, None))),
                "No command for this row",
            ),
            (plan_gaps_no_phase, "No command for this row"),
            (
                group(Lane::Test, Some(verify(Some("1;rm"), None))),
                "Refused: 1;rm is not a safe phase token; nothing started",
            ),
            (
                group(Lane::Test, Some(verify(Some("\u{ff12}\u{ff14}"), None))),
                "Refused: \u{ff12}\u{ff14} is not a safe phase token; nothing started",
            ),
            (
                group(Lane::Test, Some(verify(Some("24"), Some("a b")))),
                "Refused: a b is not a safe workstream name; nothing started",
            ),
            (
                group(Lane::Test, Some(verify(Some("24"), Some("../x")))),
                "Refused: ../x is not a safe workstream name; nothing started",
            ),
            (
                group(Lane::Test, Some(verify(Some("24"), Some("-h")))),
                "Refused: -h is not a safe workstream name; nothing started",
            ),
            (
                group(Lane::Test, Some(verify(Some("24"), Some(".")))),
                "Refused: . is not a safe workstream name; nothing started",
            ),
            (
                group(Lane::Decide, Some(resume_role("Bad Role"))),
                "Refused: Bad Role is not a safe role id; nothing started",
            ),
        ];
        for (group, want) in cases {
            let mut launched = 0;
            let got = run_group(&ctx, "alder-api", &group, &mut |_| {
                launched += 1;
                "launched".to_owned()
            });
            assert_eq!(got, want);
            assert_eq!(launched, 0, "{want}: nothing may start");
        }
        let ok = group(Lane::Test, Some(verify(Some("24"), Some("v14"))));
        let got = run_group(&ctx, "alder-api", &ok, &mut |plan| plan.command.to_string());
        assert_eq!(got, "/gsd-verify-work 24 --ws v14");
        let role = group(Lane::Decide, Some(resume_role("coordinator")));
        let got = run_group(&ctx, "alder-api", &role, &mut |plan| {
            plan.command.to_string()
        });
        assert_eq!(got, "/gsd-resume-work --role coordinator");
        let debug = group(
            Lane::Fix,
            Some(RunCommand {
                verb: RunVerb::Debug,
                phase: None,
                workstream: None,
                role: None,
            }),
        );
        assert!(run_plan(&ctx, "alder-api", &debug).is_ok());
        assert_eq!(
            run_plan(&ctx, "nobody", &ok).unwrap_err(),
            "No command for this row"
        );
    }

    #[test]
    fn run_plan_revalidates_every_phase_argument_with_is_phase_argument() {
        // CWE-88: flag-shaped, dot-only, out-of-alphabet and display forms (`[GSD.02] 05`) never
        // launch.
        let ctx = ctx_with_aliases(&["alder-api"]);
        for ok in [
            "AUTH",
            "PRODUCT-BOUNDARY",
            "GSD.01-05",
            "05",
            "3-01",
            "07.1",
        ] {
            let g = group(Lane::Test, Some(verify(Some(ok), None)));
            let got = run_group(&ctx, "alder-api", &g, &mut |plan| plan.command.to_string());
            assert_eq!(got, format!("/gsd-verify-work {ok}"), "{ok}");
        }
        let fix = group(
            Lane::Fix,
            Some(RunCommand {
                verb: RunVerb::PlanPhaseGaps,
                phase: Some("AUTH".to_owned()),
                workstream: None,
                role: None,
            }),
        );
        let got = run_group(&ctx, "alder-api", &fix, &mut |plan| {
            plan.command.to_string()
        });
        assert_eq!(got, "/gsd-plan-phase AUTH --gaps");
        for bad in ["x;y", "-x", "..", ".", "a/b", "a b", "[GSD.02] 05", ""] {
            let g = group(Lane::Test, Some(verify(Some(bad), None)));
            let mut launched = 0;
            let got = run_group(&ctx, "alder-api", &g, &mut |_| {
                launched += 1;
                "launched".to_owned()
            });
            assert_eq!(
                got,
                format!("Refused: {bad} is not a safe phase token; nothing started"),
                "{bad:?}"
            );
            assert_eq!(launched, 0, "{bad:?}: nothing may start");
        }
    }

    /// A failed VERIFICATION with no gap counts as unreadable and still gets the planning command.
    #[test]
    fn an_empty_gaps_found_row_runs_its_command() {
        let ctx = ctx_with_aliases(&["alder-api"]);
        let mut g = group(
            Lane::Fix,
            Some(RunCommand {
                verb: RunVerb::PlanPhaseGaps,
                phase: Some("16".to_owned()),
                workstream: None,
                role: None,
            }),
        );
        g.kind = Kind::Verification;
        g.counts.unreadable = 1;
        assert!(g.items.is_empty());
        let got = run_group(&ctx, "alder-api", &g, &mut |plan| plan.command.to_string());
        assert_eq!(got, "/gsd-plan-phase 16 --gaps");
    }

    fn session_in(dir: &str) -> ClaudeSession {
        ClaudeSession {
            pid: 4242,
            kind: SessionKind::Claude,
            session_id: None,
            working_dir: PathBuf::from(dir),
            start_time: Some(1),
            tty: None,
        }
    }

    #[test]
    fn a_session_in_a_sibling_directory_is_not_focused() {
        let mut ctx = ctx_with_aliases(&["alder-api"]);
        let project = ctx.config.projects["alder-api"].path.clone();
        let sibling = format!("{}-old", project.display());
        ctx.active_sessions = vec![session_in(&sibling)];
        let g = group(Lane::Test, Some(verify(Some("24"), None)));
        let plan = run_plan(&ctx, "alder-api", &g).expect("a plan");
        assert!(plan.live_session.is_none(), "{sibling} is not {project:?}");
        ctx.active_sessions
            .push(session_in(&project.to_string_lossy()));
        let plan = run_plan(&ctx, "alder-api", &g).expect("a plan");
        assert_eq!(
            plan.live_session.map(|s| s.working_dir),
            Some(project.clone())
        );
        assert_eq!(plan.cwd, project);
    }

    #[test]
    fn a_claude_session_is_focused_before_a_codex_one() {
        let mut ctx = ctx_with_aliases(&["alder-api"]);
        let project = ctx.config.projects["alder-api"].path.clone();
        let claude = session_in(&project.to_string_lossy());
        let codex = ClaudeSession {
            pid: 77,
            kind: SessionKind::Codex,
            ..claude.clone()
        };
        let g = group(Lane::Test, Some(verify(Some("24"), Some("v14"))));
        let status =
            |plan: &RunPlan| focus_status("Switched to pane".to_owned(), &plan.typed_command());
        for sessions in [
            vec![codex.clone(), claude.clone()],
            vec![claude.clone(), codex.clone()],
        ] {
            ctx.active_sessions = sessions;
            let plan = run_plan(&ctx, "alder-api", &g).expect("a plan");
            assert_eq!(plan.live_session.as_ref().map(|s| s.pid), Some(claude.pid));
            assert_eq!(
                status(&plan),
                "Switched to pane \u{b7} type /gsd-verify-work 24 --ws v14"
            );
        }
        ctx.active_sessions = vec![codex.clone()];
        let plan = run_plan(&ctx, "alder-api", &g).expect("a plan");
        assert_eq!(plan.live_session.as_ref().map(|s| s.pid), Some(codex.pid));
        assert_eq!(
            status(&plan),
            "Switched to pane \u{b7} type $gsd-verify-work 24 --ws v14"
        );
    }

    #[test]
    fn fullwidth_digits_are_not_a_phase_token() {
        assert!(is_command_token("24"));
        assert!(!is_command_token("\u{ff12}\u{ff14}"));
        assert!(!is_command_token("\u{661}"));
        let ctx = ctx_with_aliases(&["alder-api"]);
        let g = group(Lane::Test, Some(verify(Some("\u{ff12}\u{ff14}"), None)));
        assert!(run_plan(&ctx, "alder-api", &g)
            .unwrap_err()
            .starts_with("Refused: "));
    }

    #[test]
    fn the_focus_status_shows_the_command_only_after_a_switch() {
        let cmd = "/gsd-verify-work 24";
        assert_eq!(
            focus_status("Switched to tmux pane %3".to_owned(), cmd),
            "Switched to tmux pane %3 \u{b7} type /gsd-verify-work 24"
        );
        let failed = "Tab-switching requires running inside tmux or herdr (none detected)";
        assert_eq!(focus_status(failed.to_owned(), cmd), failed);
    }

    fn project_with_uat(alias: &str) -> (tempfile::TempDir, AppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let phase = dir.path().join(".planning/phases/24-x");
        std::fs::create_dir_all(&phase).unwrap();
        std::fs::write(phase.join("24-UAT.md"), "# UAT\n\n- a check\n").unwrap();
        let mut ctx = ctx_with_aliases(&[alias]);
        ctx.config.projects.get_mut(alias).unwrap().path = dir.path().to_path_buf();
        (dir, ctx)
    }

    #[test]
    fn read_owner_file_stays_inside_planning() {
        let (dir, _ctx) = project_with_uat("alder-api");
        let root = dir.path();
        let ok = ".planning/phases/24-x/24-UAT.md";
        assert_eq!(
            read_owner_file(root, ok).as_deref(),
            Some("# UAT\n\n- a check\n")
        );
        assert_eq!(read_owner_file(root, ".planning/phases/24-x/nope.md"), None);
        assert_eq!(read_owner_file(root, ".planning/phases"), None);
        std::fs::write(root.join("outside.md"), "secret").unwrap();
        assert_eq!(read_owner_file(root, ".planning/../outside.md"), None);
        assert_eq!(read_owner_file(root, "../outside.md"), None);
        assert_eq!(read_owner_file(root, "outside.md"), None);
        let bare = tempfile::tempdir().unwrap();
        std::fs::write(bare.path().join("x.md"), "x").unwrap();
        assert_eq!(read_owner_file(bare.path(), "x.md"), None);
        let big = root.join(".planning/big.md");
        std::fs::write(&big, vec![b'a'; MAX_VIEW_BYTES as usize]).unwrap();
        assert!(read_owner_file(root, ".planning/big.md").is_some());
        std::fs::write(&big, vec![b'a'; MAX_VIEW_BYTES as usize + 1]).unwrap();
        assert_eq!(read_owner_file(root, ".planning/big.md"), None);
        std::fs::write(root.join(".planning/odd.md"), [b'o', 0xff, b'k']).unwrap();
        assert_eq!(
            read_owner_file(root, ".planning/odd.md").as_deref(),
            Some("o\u{fffd}k")
        );
    }

    /// The read itself is bounded: a growing or swapped file can outrun a size check.
    #[test]
    fn read_capped_stops_one_byte_past_the_cap() {
        assert_eq!(read_capped(&b"abc"[..], 3), Some(b"abc".to_vec()));
        assert_eq!(read_capped(&b"abcd"[..], 3), None);
        assert_eq!(read_capped(&b""[..], 0), Some(Vec::new()));
        assert_eq!(read_capped(std::io::repeat(b'a'), 1024), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_is_not_readable_and_does_not_block() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let (dir, _ctx) = project_with_uat("alder-api");
        let planning = dir.path().join(".planning");
        mkfifo(&planning.join("pipe.md"));
        std::os::unix::fs::symlink(planning.join("pipe.md"), planning.join("link.md")).unwrap();
        for rel in [".planning/pipe.md", ".planning/link.md"] {
            let root = dir.path().to_path_buf();
            assert_eq!(
                within_5s(move || read_owner_file(&root, rel)),
                None,
                "{rel}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_planning_is_not_followed() {
        let (dir, _ctx) = project_with_uat("alder-api");
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.md"), "secret").unwrap();
        let link = dir.path().join(".planning/link.md");
        std::os::unix::fs::symlink(outside.path().join("secret.md"), &link).unwrap();
        assert_eq!(read_owner_file(dir.path(), ".planning/link.md"), None);
        let inner = dir.path().join(".planning/inner.md");
        std::os::unix::fs::symlink(dir.path().join(".planning/phases/24-x/24-UAT.md"), &inner)
            .unwrap();
        assert!(read_owner_file(dir.path(), ".planning/inner.md").is_some());
        // The whole `.planning/` pointing elsewhere is not inside itself either.
        let swapped = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("a.md"), "a").unwrap();
        std::os::unix::fs::symlink(outside.path(), swapped.path().join(".planning")).unwrap();
        // Containment is relative to wherever `.planning/` really is.
        assert!(read_owner_file(swapped.path(), ".planning/a.md").is_some());
    }

    #[test]
    fn open_target_pushes_the_viewer_or_says_why_not() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        let one = vec![".planning/phases/24-x/24-UAT.md".to_owned()];
        let Ok(ScreenAction::Push(screen)) =
            opened(&mut ctx, |ctx| open_target(ctx, "alder-api", &one))
        else {
            panic!("a readable file pushes the viewer");
        };
        assert_eq!(screen.name(), "owner_file_view");
        let missing = vec![".planning/phases/24-x/gone.md".to_owned()];
        assert_eq!(
            opened(&mut ctx, |ctx| open_target(ctx, "alder-api", &missing))
                .err()
                .as_deref(),
            Some("Cannot open .planning/phases/24-x/gone.md: not readable")
        );
        assert_eq!(
            opened(&mut ctx, |ctx| open_target(ctx, "nobody", &one))
                .err()
                .as_deref(),
            Some("Cannot open .planning/phases/24-x/24-UAT.md: not readable")
        );
        let hostile = vec![".planning/\u{1b}[2J.md".to_owned()];
        let message = opened(&mut ctx, |ctx| open_target(ctx, "alder-api", &hostile))
            .err()
            .unwrap();
        assert!(!message.chars().any(char::is_control), "{message:?}");
    }

    #[test]
    fn a_blocked_row_over_two_files_points_at_the_file_lines() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        let two = vec![
            ".planning/phases/24-x/24-UAT.md".to_owned(),
            ".planning/phases/24-x/24-VERIFICATION.md".to_owned(),
        ];
        assert_eq!(
            opened(&mut ctx, |ctx| open_target(ctx, "alder-api", &two))
                .err()
                .as_deref(),
            Some("2 files behind this row: expand it and press Enter on a file line")
        );
        // Duplicates and blanks do not count as files.
        let dup = vec![".planning/phases/24-x/24-UAT.md".to_owned(), String::new()];
        assert!(opened(&mut ctx, |ctx| open_target(ctx, "alder-api", &dup)).is_ok());
    }

    fn probe_item(test: Option<&str>, name: &str) -> OwnerItem {
        OwnerItem {
            id: format!("f#{}", test.unwrap_or(name)),
            test: test.map(str::to_owned),
            name: name.to_owned(),
            expected: None,
            result: "pending".to_owned(),
            category: crate::state_reader::owner_items::Category::HumanUat,
            reason: None,
            blocked_by: None,
            gaps: Vec::new(),
            why_human: None,
        }
    }

    #[test]
    fn enter_on_a_continue_here_item_opens_that_file() {
        let mut handoff = group(Lane::Decide, None);
        handoff.kind = Kind::Handoff;
        handoff.file = ".planning/HANDOFF.latest.coordinator.json".to_owned();
        let path = ".planning/phases/04-x/.continue-here.latest.coordinator.md";
        let mut here = probe_item(None, path);
        here.result = CONTINUE_HERE_RESULT.to_owned();
        let mut action = probe_item(None, "Approve");
        action.result = "human_action".to_owned();
        assert_eq!(item_open_file(&handoff, &here), path);
        assert_eq!(item_open_file(&handoff, &action), handoff.file);
        let uat = group(Lane::Test, None);
        assert_eq!(item_open_file(&uat, &here), uat.file);
    }

    const UAT_TEXT: &str ="---\nstatus: testing\n---\n\nSummary mentions Gamma here.\n\n## Tests\n\n### 1. Alpha\nresult: pending\n\n### 3. Gamma\nresult: pending\n\n## Phase 24 notes\n";

    #[test]
    fn locator_finds_a_uat_check_by_its_numbered_heading() {
        let g = group(Lane::Test, None);
        // The summary line naming "Gamma" is above the heading: the heading wins.
        let it = probe_item(Some("3"), "Gamma");
        assert_eq!(target_line(UAT_TEXT, Some(&g), Some(&it)), Some(11));
        let one = probe_item(Some("1"), "Alpha");
        assert_eq!(target_line(UAT_TEXT, Some(&g), Some(&one)), Some(8));
        // `3` is not the prefix of `31.`.
        let text = "### 31. Other\n### 3: Real\n";
        assert_eq!(
            target_line(text, Some(&g), Some(&probe_item(Some("3"), "zz"))),
            Some(1)
        );
    }

    #[test]
    fn locator_finds_other_kinds_by_name_first() {
        let mut g = group(Lane::Fix, None);
        g.kind = Kind::Verification;
        let text = "---\nhuman_verification:\n  - test: \"Check the clock\"\n---\n\n### 1. Unrelated body heading\n";
        let it = probe_item(Some("1"), "Check the clock");
        assert_eq!(target_line(text, Some(&g), Some(&it)), Some(2));
        let gap_text = "gaps:\n  - truth: \"Clock ticks\"\n";
        let gap = probe_item(None, "Clock ticks");
        assert_eq!(target_line(gap_text, Some(&g), Some(&gap)), Some(1));
        // ASCII case does not matter, a verbatim match wins over it.
        let lower = probe_item(None, "CLOCK TICKS");
        assert_eq!(target_line(gap_text, Some(&g), Some(&lower)), Some(1));
        let both = "a clock ticks\nb Clock ticks\n";
        assert_eq!(target_line(both, Some(&g), Some(&gap)), Some(1));
    }

    #[test]
    fn locator_falls_back_to_the_first_check_the_phase_heading_then_none() {
        let mut g = group(Lane::Test, None);
        g.items = vec![
            probe_item(Some("3"), "Gamma"),
            probe_item(Some("1"), "Alpha"),
        ];
        assert_eq!(target_line(UAT_TEXT, Some(&g), None), Some(11));
        // No item match: the phase heading (and not `Phase 2`'s).
        let text = "# Intro\n\n## Phase 24 notes\n\nnothing\n";
        let missing = probe_item(Some("9"), "Not present anywhere");
        assert_eq!(target_line(text, Some(&g), Some(&missing)), Some(2));
        g.phase = "2".to_owned();
        assert_eq!(target_line(text, Some(&g), Some(&missing)), None);
        g.phase = "24".to_owned();
        g.items.clear();
        assert_eq!(target_line(text, Some(&g), None), Some(2));
        assert_eq!(target_line("plain\ntext\n", Some(&g), None), None);
        assert_eq!(target_line(text, None, None), None);
        // A short name is not searched.
        assert_eq!(
            target_line("ab\n", None, Some(&probe_item(None, "ab"))),
            None
        );
        let listed = "1. first\n3. third\n";
        assert_eq!(
            target_line(listed, None, Some(&probe_item(Some("3"), "zz"))),
            Some(1)
        );
    }

    #[test]
    fn locator_counts_lines_the_way_str_lines_does() {
        let g = group(Lane::Test, None);
        let it = probe_item(Some("3"), "Gamma");
        let lf = "a\n\n### 3. Gamma\n";
        let crlf = "a\r\n\r\n### 3. Gamma\r\n";
        assert_eq!(target_line(lf, Some(&g), Some(&it)), Some(2));
        assert_eq!(target_line(crlf, Some(&g), Some(&it)), Some(2));
    }

    #[test]
    fn enter_open_pushes_the_viewer_at_the_line_or_says_why_not() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        let file = ".planning/phases/24-x/24-UAT.md";
        let Ok(ScreenAction::Push(screen)) =
            opened(&mut ctx, |ctx| open_at(ctx, "alder-api", file, None, None))
        else {
            panic!("a readable file pushes the viewer");
        };
        assert_eq!(screen.name(), "owner_file_view");
        assert_eq!(
            opened(&mut ctx, |ctx| open_at(ctx, "alder-api", "", None, None))
                .err()
                .as_deref(),
            Some("Cannot open this row: no source file")
        );
        assert_eq!(
            opened(&mut ctx, |ctx| open_at(
                ctx,
                "alder-api",
                ".planning/gone.md",
                None,
                None
            ))
            .err()
            .as_deref(),
            Some("Cannot open .planning/gone.md: not readable")
        );
        assert_eq!(
            opened(&mut ctx, |ctx| open_at(ctx, "nobody", file, None, None))
                .err()
                .as_deref(),
            Some("Cannot open .planning/phases/24-x/24-UAT.md: not readable")
        );
        // Containment is the same read path as `o`.
        let escape = "../../../../etc/passwd";
        assert!(opened(&mut ctx, |ctx| open_at(
            ctx,
            "alder-api",
            escape,
            None,
            None
        ))
        .is_err());
    }

    use crate::state_reader::workstreams::WorkstreamState;

    fn ack_state(milestone: &str) -> ProjectState {
        ProjectState {
            milestone: milestone.to_owned(),
            workstreams: vec![WorkstreamState {
                name: "ws1".to_owned(),
                state: ProjectState {
                    milestone: "v2.1".to_owned(),
                    ..ProjectState::default()
                },
                ..WorkstreamState::default()
            }],
            ..ProjectState::default()
        }
    }

    fn ack_group(kind: Kind, phase: &str, file: &str) -> OwnerGroup {
        let mut g = group(Lane::Test, None);
        g.kind = kind;
        g.phase = phase.to_owned();
        g.file = file.to_owned();
        g.counts.checks = 2;
        g
    }

    /// Expectations never respell the verb.
    fn expect_args(rest: &[&str]) -> Vec<String> {
        ACK_VERB
            .iter()
            .chain(rest)
            .map(|part| (*part).to_owned())
            .collect()
    }

    fn args_for(state: &ProjectState, group: &OwnerGroup) -> Vec<String> {
        let digest = OwnerDigest {
            groups: vec![group.clone()],
            ..OwnerDigest::default()
        };
        let target = ack_target_for("alder-api", state, &digest, group, false)
            .unwrap_or_else(|err| panic!("{err}"));
        ack_args(&target)
    }

    #[test]
    fn ack_spells_the_phase_the_way_gsd_core_matches_a_directory() {
        use crate::state_reader::phase_identity::{IdentityConfig, IdentityContext, PhaseNaming};
        use crate::state_reader::phase_num::PhaseIdConvention;
        // gsd-core 1.24.0 matches the directory's leading numeric token, else its whole name:
        // custom and bracket groups go by directory.
        let with = |convention, naming| ProjectState {
            milestone: "v2.0".to_owned(),
            identity: IdentityContext {
                config: IdentityConfig {
                    convention,
                    naming,
                    project_code: Some("CCM".to_owned()),
                },
                ..Default::default()
            },
            ..ProjectState::default()
        };
        let phase_arg = |state: &ProjectState, group: &OwnerGroup| {
            let args = args_for(state, group);
            let at = args.iter().position(|a| a == "--phase").expect("--phase");
            args[at + 1].clone()
        };
        let custom = with(PhaseIdConvention::Legacy, PhaseNaming::Custom);
        let auth = ack_group(
            Kind::Uat,
            "AUTH",
            ".planning/phases/CCM-AUTH-login/AUTH-UAT.md",
        );
        assert_eq!(phase_arg(&custom, &auth), "CCM-AUTH-login");
        let bracket = with(PhaseIdConvention::Bracket, PhaseNaming::Sequential);
        let b = ack_group(
            Kind::Uat,
            "GSD.02-05",
            ".planning/phases/GSD.02-05-real-work/05-UAT.md",
        );
        assert_eq!(phase_arg(&bracket, &b), "GSD.02-05-real-work");
        let window = ack_group(Kind::Uat, "12", ".planning/phases/12-legacy/12-UAT.md");
        assert_eq!(
            phase_arg(&bracket, &window),
            "12",
            "a numeric group is as before"
        );
        let prefixed = with(
            PhaseIdConvention::MilestonePrefixed,
            PhaseNaming::Sequential,
        );
        let m = ack_group(
            Kind::Uat,
            "03-01",
            ".planning/phases/03-01-alpha/HUMAN-UAT.md",
        );
        assert_eq!(phase_arg(&prefixed, &m), "03");
        // A project code: the directory name, so a `03-…` directory beside it is never marked.
        let coded = with(PhaseIdConvention::Legacy, PhaseNaming::Sequential);
        for (phase, dir, want) in [
            ("03", "XR-03-demo", "XR-03-demo"),
            ("04A", "XR-04A-demo", "XR-04A-demo"),
            ("03", "03-demo", "03"),
            ("04A", "04A-demo", "04A"),
        ] {
            let file = format!(".planning/phases/{dir}/{phase}-UAT.md");
            let group = ack_group(Kind::Uat, phase, &file);
            assert_eq!(phase_arg(&coded, &group), want, "{dir}");
        }
        // Nothing unsafe becomes a flag value, in the phase or in the directory name.
        let digest = OwnerDigest::default();
        for (state, group) in [
            (
                &custom,
                ack_group(
                    Kind::Uat,
                    "AUTH$X",
                    ".planning/phases/CCM-AUTH-login/AUTH-UAT.md",
                ),
            ),
            (
                &custom,
                ack_group(
                    Kind::Uat,
                    "AUTH",
                    ".planning/phases/CCM AUTH login/AUTH-UAT.md",
                ),
            ),
            (
                &bracket,
                ack_group(
                    Kind::Uat,
                    "[GSD.02] 05",
                    ".planning/phases/GSD.02-05-x/05-UAT.md",
                ),
            ),
            (
                &ack_state("v2.0"),
                ack_group(Kind::Uat, "notoken", ".planning/phases/notoken/UAT.md"),
            ),
        ] {
            let got = ack_target_for("alder-api", state, &digest, &group, false);
            assert!(
                got.as_ref()
                    .is_err_and(|e| e.contains("is not a safe phase token")),
                "{group:?}: {got:?}"
            );
        }
    }

    #[test]
    fn ack_args_per_category() {
        let state = ack_state("v2.0");
        let uat = ack_group(Kind::Uat, "03", ".planning/phases/03-x/03-UAT.md");
        assert_eq!(
            args_for(&state, &uat),
            expect_args(&[
                "--category",
                "uat_gaps",
                "--milestone",
                "v2.0",
                "--phase",
                "03",
                "--file",
                "03-UAT.md"
            ])
        );
        // HUMAN-UAT is a UAT file in any lane; VERIFICATION and CONTEXT have their own.
        let human = ack_group(Kind::Uat, "03", ".planning/phases/03-x/03-HUMAN-UAT.md");
        assert!(args_for(&state, &human).contains(&"uat_gaps".to_owned()));
        let verification = ack_group(
            Kind::Verification,
            "03",
            ".planning/phases/03-x/03-VERIFICATION.md",
        );
        assert!(args_for(&state, &verification).contains(&"verification_gaps".to_owned()));
        let context = ack_group(
            Kind::ContextQuestions,
            "03",
            ".planning/phases/03-x/03-CONTEXT.md",
        );
        assert!(args_for(&state, &context).contains(&"context_questions".to_owned()));
        let mut old = ack_group(
            Kind::Uat,
            "00",
            ".planning/milestones/v1.0-phases/00-a/00-UAT.md",
        );
        old.scope = Scope::Archived {
            label: "v1.0".to_owned(),
            rank: 0,
        };
        assert_eq!(
            args_for(&state, &old),
            expect_args(&[
                "--category",
                "uat_gaps",
                "--milestone",
                "v2.0",
                "--phase",
                "00",
                "--file",
                "00-UAT.md",
                "--archived-milestone",
                "v1.0"
            ])
        );
        let mut stream = ack_group(
            Kind::Uat,
            "03",
            ".planning/workstreams/ws1/phases/03-x/03-UAT.md",
        );
        stream.workstream = Some("ws1".to_owned());
        assert_eq!(
            args_for(&state, &stream),
            expect_args(&[
                "--category",
                "uat_gaps",
                "--milestone",
                "v2.1",
                "--phase",
                "03",
                "--file",
                "03-UAT.md",
                "--ws",
                "ws1"
            ])
        );
        let debug = ack_group(Kind::Debug, "", ".planning/debug/tap-no-open-app.md");
        assert_eq!(
            args_for(&state, &debug),
            expect_args(&[
                "--category",
                "debug_sessions",
                "--milestone",
                "v2.0",
                "--slug",
                "tap-no-open-app"
            ])
        );
        let dotted = ack_group(Kind::Uat, "18.1", ".planning/phases/18.1-x/18.1-UAT.md");
        let args = args_for(&state, &dotted);
        assert!(args.windows(2).any(|pair| pair == ["--phase", "18.1"]));
    }

    #[test]
    fn the_item_count_is_every_group_of_the_file_in_every_lane() {
        let state = ack_state("v2.0");
        let file = ".planning/phases/03-x/03-UAT.md";
        let mut a = ack_group(Kind::Uat, "03", file);
        a.counts.checks = 3;
        let mut b = ack_group(Kind::Uat, "03", file);
        b.lane = Lane::Fix;
        b.counts.checks = 2;
        let mut blocked = ack_group(Kind::Uat, "03", file);
        blocked.lane = Lane::Blocked;
        blocked.counts.checks = 4;
        let other = ack_group(Kind::Uat, "04", ".planning/phases/04-x/04-UAT.md");
        let mut other_ws = ack_group(Kind::Uat, "03", file);
        other_ws.workstream = Some("ws1".to_owned());
        let digest = OwnerDigest {
            groups: vec![a.clone(), b, blocked, other, other_ws],
            ..OwnerDigest::default()
        };
        let target = ack_target_for("alder-api", &state, &digest, &a, false).unwrap();
        assert_eq!(target.items, 9);
    }

    #[test]
    fn ack_refusals() {
        let state = ack_state("v2.0");
        let no_milestone = ack_state("");
        let phase_file = ".planning/phases/03-x/03-UAT.md";
        let mut blocked = ack_group(Kind::Uat, "03", phase_file);
        blocked.lane = Lane::Blocked;
        let mut done = ack_group(Kind::Uat, "03", phase_file);
        done.acknowledged = true;
        let mut bad_ws = ack_group(Kind::Uat, "03", phase_file);
        bad_ws.workstream = Some("a b".to_owned());
        let mut unknown_ws = ack_group(Kind::Uat, "03", phase_file);
        unknown_ws.workstream = Some("nope".to_owned());
        let mut flag_ws = ack_group(Kind::Uat, "03", phase_file);
        flag_ws.workstream = Some("--raw".to_owned());
        let mut dots_ws = ack_group(Kind::Uat, "03", phase_file);
        dots_ws.workstream = Some("..".to_owned());
        let mut bad_label = ack_group(Kind::Uat, "03", phase_file);
        bad_label.scope = Scope::Archived {
            label: "v1 0".to_owned(),
            rank: 0,
        };
        let cases: Vec<(OwnerGroup, &ProjectState, &str)> = vec![
            (
                ack_group(Kind::Handoff, "03", ".planning/HANDOFF.json"),
                &state,
                "Cannot acknowledge a handoff: gsd-core has no category for it",
            ),
            (
                ack_group(
                    Kind::Checkpoint,
                    "03",
                    ".planning/phases/03-x/.continue-here.md",
                ),
                &state,
                "Cannot acknowledge a checkpoint: gsd-core has no category for it",
            ),
            (
                blocked,
                &state,
                "Cannot acknowledge a BLOCKED row: gsd-core has no category for it",
            ),
            (done, &state, "Already acknowledged: 03-UAT.md"),
            (
                ack_group(Kind::Uat, "03", phase_file),
                &no_milestone,
                "Cannot acknowledge: alder-api has no known milestone version",
            ),
            (
                unknown_ws,
                &state,
                "Cannot acknowledge: alder-api has no known milestone version",
            ),
            (
                ack_group(Kind::Uat, "3;x", phase_file),
                &state,
                "Refused: 3;x is not a safe phase token; nothing started",
            ),
            (
                bad_ws,
                &state,
                "Refused: a b is not a safe workstream name; nothing started",
            ),
            (
                flag_ws,
                &state,
                "Refused: --raw is not a safe workstream name; nothing started",
            ),
            (
                dots_ws,
                &state,
                "Refused: .. is not a safe workstream name; nothing started",
            ),
            (
                ack_group(Kind::Uat, "03", ".planning/phases/03-x/03 UAT.md"),
                &state,
                "Refused: 03 UAT.md is not a safe file name; nothing started",
            ),
            (
                ack_group(Kind::Debug, "", ".planning/debug/a$b.md"),
                &state,
                "Refused: a$b.md is not a safe file name; nothing started",
            ),
            (
                ack_group(Kind::Uat, "03", ".planning/phases/03-x/-x.md"),
                &state,
                "Refused: -x.md is not a safe file name; nothing started",
            ),
            (
                bad_label,
                &state,
                "Refused: v1 0 is not a safe milestone label; nothing started",
            ),
        ];
        for (group, state, want) in cases {
            let digest = OwnerDigest {
                groups: vec![group.clone()],
                ..OwnerDigest::default()
            };
            let got = ack_target_for("alder-api", state, &digest, &group, false);
            assert_eq!(got.err().as_deref(), Some(want), "{want}");
        }
        let root = ack_group(Kind::Uat, "03", phase_file);
        let digest = OwnerDigest {
            groups: vec![root.clone()],
            ..OwnerDigest::default()
        };
        assert_eq!(
            ack_target_for("alder-api", &state, &digest, &root, true)
                .err()
                .as_deref(),
            Some("Cannot acknowledge 03-UAT.md: alder-api has an active workstream set; run it in the project")
        );
        assert!(ack_target_for("alder-api", &state, &digest, &root, false).is_ok());
        let mut stream = root.clone();
        stream.workstream = Some("ws1".to_owned());
        assert!(ack_target_for("alder-api", &state, &digest, &stream, true).is_ok());
    }

    #[test]
    fn ack_request_refuses_without_a_launcher_or_a_registered_project() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        ctx.project_states.get_mut("alder-api").unwrap().milestone = "v2.0".to_owned();
        let mut digest = OwnerDigest::default();
        let g = ack_group(Kind::Uat, "24", ".planning/phases/24-x/24-UAT.md");
        digest.groups.push(g.clone());
        ctx.owner_digests.insert("alder-api".to_owned(), digest);
        force_launcher(None);
        assert_eq!(
            ack_request_now(&ctx, "alder-api", &g).err().as_deref(),
            Some(GSD_TOOLS_NOT_FOUND)
        );
        assert_eq!(
            ack_request_now(&ctx, "nobody", &g).err().as_deref(),
            Some("Cannot acknowledge: nobody is not a registered project")
        );
        force_launcher(Some(test_launcher()));
        let request = ack_request_now(&ctx, "alder-api", &g).expect("a launcher resolves");
        assert_eq!(request.program, "gsd-tools");
        assert_eq!(request.cwd, ctx.config.projects["alder-api"].path);
        assert_eq!(request.argv[..2], expect_args(&[])[..]);
    }

    fn ack_project(files: &[(&str, &str)]) -> (tempfile::TempDir, AppContext, Vec<OwnerGroup>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ctx = ctx_with_aliases(&["alder-api"]);
        ctx.config.projects.get_mut("alder-api").unwrap().path = dir.path().to_path_buf();
        ctx.project_states
            .insert("alder-api".to_owned(), ack_state("v2.0"));
        let groups: Vec<OwnerGroup> = files
            .iter()
            .map(|(phase, file)| {
                let path = dir.path().join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "x").unwrap();
                let mut g = ack_group(Kind::Uat, phase, file);
                if file.starts_with(".planning/milestones/") {
                    g.scope = Scope::Archived {
                        label: "v1.0".to_owned(),
                        rank: 0,
                    };
                }
                if file.starts_with(".planning/workstreams/") {
                    g.workstream = Some("ws1".to_owned());
                }
                g
            })
            .collect();
        ctx.owner_digests.insert(
            "alder-api".to_owned(),
            OwnerDigest {
                groups: groups.clone(),
                ..OwnerDigest::default()
            },
        );
        force_launcher(Some(test_launcher()));
        (dir, ctx, groups)
    }

    fn phase_argument_of(argv: &[String]) -> &str {
        let at = argv.iter().position(|a| a == "--phase").expect("--phase");
        &argv[at + 1]
    }

    /// A number shared by two directories names neither, so each group sends its directory name.
    #[test]
    fn an_acknowledge_names_the_directory_where_two_share_the_number() {
        for tree in [
            ".planning/phases",
            ".planning/milestones/v1.0-phases",
            ".planning/workstreams/ws1/phases",
        ] {
            for (phases, dirs) in [
                (["03-01", "03-02"], ["03-01-alpha", "03-02-beta"]),
                (["05", "05"], ["05-a", "05-b"]),
            ] {
                let files = dirs.map(|dir| format!("{tree}/{dir}/HUMAN-UAT.md"));
                let (_dir, ctx, groups) =
                    ack_project(&[(phases[0], &files[0]), (phases[1], &files[1])]);
                for (g, dir) in groups.iter().zip(dirs) {
                    let request = ack_request_now(&ctx, "alder-api", g).expect("a popup");
                    assert_eq!(phase_argument_of(&request.argv), dir);
                    let shown = request.command_line();
                    assert!(shown.windows(2).any(|w| w == ["--phase", dir]), "{shown:?}");
                    assert_eq!(
                        ack_recheck(&ctx, &request, g).expect("still listed")(),
                        Ok(())
                    );
                }
            }
        }
    }

    #[test]
    fn a_shared_number_with_an_unsafe_directory_name_is_refused() {
        let (_dir, ctx, groups) = ack_project(&[
            ("05", ".planning/phases/05-a b/HUMAN-UAT.md"),
            ("05", ".planning/phases/05-c/HUMAN-UAT.md"),
        ]);
        let refusal = ack_request_now(&ctx, "alder-api", &groups[0]).expect_err("unsafe name");
        for part in ["05-a b", "05-c", "HUMAN-UAT.md", "not a safe argument"] {
            assert!(refusal.contains(part), "{refusal}");
        }
        let request = ack_request_now(&ctx, "alder-api", &groups[1]).expect("a safe name");
        assert_eq!(phase_argument_of(&request.argv), "05-c");
    }

    #[test]
    fn an_archived_workstream_group_names_its_workstream_in_the_label() {
        let state = ack_state("v2.0");
        let target = |workstream: Option<&str>, label: &str| {
            let mut g = ack_group(
                Kind::Uat,
                "01",
                ".planning/workstreams/ws1/milestones/v0.1-phases/01-old/01-UAT.md",
            );
            g.workstream = workstream.map(str::to_owned);
            g.scope = Scope::Archived {
                label: label.to_owned(),
                rank: 0,
            };
            ack_target_for("alder-api", &state, &OwnerDigest::default(), &g, false)
        };
        let args = ack_args(&target(Some("ws1"), "ws1/v0.1").expect("its own label"));
        assert!(
            args.ends_with(&["--archived-milestone", "ws1/v0.1", "--ws", "ws1"].map(str::to_owned)),
            "{args:?}"
        );
        for (workstream, label) in [
            (None, "ws1/v0.1"),
            (Some("ws1"), "ws2/v0.1"),
            (Some("ws1"), "ws1/v0/1"),
            (Some("ws1"), "ws1/"),
            (Some("ws1"), "ws1/--raw"),
            (Some("ws1"), "ws1/v0 1"),
        ] {
            assert!(
                target(workstream, label).is_err_and(|e| e.contains("not a safe milestone label")),
                "{workstream:?} {label}"
            );
        }
    }

    #[test]
    fn an_acknowledge_goes_through_where_one_directory_has_the_number() {
        let current = ".planning/phases/03-alpha/HUMAN-UAT.md";
        let archived = ".planning/milestones/v1.0-phases/03-old/HUMAN-UAT.md";
        let (dir, mut ctx, groups) = ack_project(&[("03", current), ("03", archived)]);
        let phases = dir.path().join(".planning/phases");
        std::fs::create_dir_all(phases.join("03.1-x")).unwrap();
        std::fs::write(phases.join("03-02-file"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(phases.join("03.1-x"), phases.join("03-02-link")).unwrap();
        for g in &groups {
            let request = ack_request_now(&ctx, "alder-api", g).expect("one directory");
            assert_eq!(phase_argument_of(&request.argv), "03");
        }
        let debug = ack_group(Kind::Debug, "", ".planning/debug/slow-start.md");
        ctx.owner_digests
            .get_mut("alder-api")
            .unwrap()
            .groups
            .push(debug.clone());
        assert!(ack_request_now(&ctx, "alder-api", &debug).is_ok());
    }

    #[test]
    fn yes_is_refused_when_a_second_directory_appeared_under_the_popup() {
        let file = ".planning/phases/03-01-alpha/HUMAN-UAT.md";
        let (dir, ctx, groups) = ack_project(&[("03-01", file)]);
        let request = ack_request_now(&ctx, "alder-api", &groups[0]).expect("a popup");
        let recheck = || ack_recheck(&ctx, &request, &groups[0]).expect("still listed")();
        assert_eq!(recheck(), Ok(()));
        std::fs::create_dir_all(dir.path().join(".planning/phases/03-02-beta")).unwrap();
        let refusal = recheck().expect_err("two directories now");
        assert!(refusal.contains("03-02-beta"), "{refusal}");
        // The other way round: the popup named the directory and its rival is gone.
        let named = ack_request_now(&ctx, "alder-api", &groups[0]).expect("a popup");
        assert_eq!(phase_argument_of(&named.argv), "03-01-alpha");
        std::fs::remove_dir(dir.path().join(".planning/phases/03-02-beta")).unwrap();
        let refusal = ack_recheck(&ctx, &named, &groups[0]).expect("still listed")()
            .expect_err("the argument changed");
        assert!(
            refusal.contains("changed since the popup opened"),
            "{refusal}"
        );
    }

    #[test]
    fn node_is_looked_for_on_the_given_path_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert!(!on_path(Some(&path), "node"));
        assert!(!on_path(None, "node"));
        std::fs::write(dir.path().join("node"), "").unwrap();
        assert!(on_path(Some(&path), "node"));
    }

    #[test]
    fn the_pointer_file_decides_whether_an_active_workstream_is_set() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".planning")).unwrap();
        assert!(!active_workstream_is_set(dir.path()), "absent");
        let pointer = dir.path().join(".planning/active-workstream");
        std::fs::write(&pointer, "\n  \n").unwrap();
        assert!(!active_workstream_is_set(dir.path()), "empty");
        std::fs::write(&pointer, "ws1\n").unwrap();
        assert!(active_workstream_is_set(dir.path()), "named");
    }

    #[test]
    fn run_ack_maps_outcomes() {
        assert_eq!(
            ack_outcome("03-UAT.md", true, b"", ""),
            "Acknowledged 03-UAT.md via gsd-core (uncommitted)"
        );
        assert_eq!(
            ack_outcome(
                "03-UAT.md",
                false,
                b"",
                "no phase directory found for phase \"3\""
            ),
            "Acknowledge failed: no phase directory found for phase \"3\""
        );
        assert_eq!(
            ack_outcome("03-UAT.md", false, b"\n  refused here\nmore\n", ""),
            "Acknowledge failed: refused here"
        );
        let long = "x".repeat(300);
        let line = ack_outcome("03-UAT.md", false, b"", &long);
        assert_eq!(line, format!("Acknowledge failed: {}", "x".repeat(120)));
    }

    /// `sh` stands in for gsd-core; only the mapping over real exits, the timeout itself is covered
    /// by `process.rs`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn run_ack_runs_a_bounded_child_and_maps_its_exit() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        ctx.project_states.get_mut("alder-api").unwrap().milestone = "v2.0".to_owned();
        let g = ack_group(Kind::Uat, "24", ".planning/phases/24-x/24-UAT.md");
        ctx.owner_digests.insert(
            "alder-api".to_owned(),
            OwnerDigest {
                groups: vec![g.clone()],
                ..OwnerDigest::default()
            },
        );
        force_launcher(Some(test_launcher()));
        let mut request = ack_request_now(&ctx, "alder-api", &g).unwrap();
        request.program = "sh".to_owned();
        request.argv = vec!["-c".to_owned(), "exit 0".to_owned()];
        assert_eq!(
            run_ack(&request),
            "Acknowledged 24-UAT.md via gsd-core (uncommitted)"
        );
        request.argv = vec![
            "-c".to_owned(),
            "echo 'gsd-tools: warning: defaults' >&2; echo 'no phase directory found' >&2; exit 1"
                .to_owned(),
        ];
        assert_eq!(
            run_ack(&request),
            "Acknowledge failed: no phase directory found"
        );
    }

    /// A child that never started is not "timed out"; a real timeout names its budget.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn run_ack_tells_a_spawn_failure_from_a_timeout() {
        let (_dir, mut ctx) = project_with_uat("alder-api");
        ctx.project_states.get_mut("alder-api").unwrap().milestone = "v2.0".to_owned();
        let g = ack_group(Kind::Uat, "24", ".planning/phases/24-x/24-UAT.md");
        ctx.owner_digests.insert(
            "alder-api".to_owned(),
            OwnerDigest {
                groups: vec![g.clone()],
                ..OwnerDigest::default()
            },
        );
        force_launcher(Some(test_launcher()));
        let mut request = ack_request_now(&ctx, "alder-api", &g).unwrap();
        request.program = "/nonexistent/program".to_owned();
        let line = run_ack(&request);
        assert!(
            line.starts_with("Acknowledge failed: could not start gsd-tools"),
            "{line}"
        );
        assert!(line.ends_with("nothing was run"), "{line}");
        assert!(!line.contains("timed out"), "{line}");
        request.program = "sh".to_owned();
        request.argv = vec!["-c".to_owned(), "exit 0".to_owned()];
        request.cwd = request.cwd.join("moved-away");
        let line = run_ack(&request);
        assert!(
            line.starts_with("Acknowledge failed: could not start"),
            "{line}"
        );
        request.cwd = _dir.path().to_path_buf();
        request.argv = vec!["-c".to_owned(), "exec sleep 30".to_owned()];
        assert_eq!(
            run_ack_within(&request, std::time::Duration::from_secs(1)),
            "Acknowledge timed out after 1 s: nothing is confirmed, check git status in alder-api"
        );
    }

    fn item(name: &str) -> crate::state_reader::owner_items::OwnerItem {
        crate::state_reader::owner_items::OwnerItem {
            id: name.to_owned(),
            test: None,
            name: name.to_owned(),
            expected: None,
            result: "pending".to_owned(),
            category: crate::state_reader::owner_items::Category::HumanUat,
            reason: None,
            blocked_by: None,
            gaps: Vec::new(),
            why_human: None,
        }
    }

    /// The copy is a contiguous run inside `render_text` of the same project.
    #[test]
    fn copy_text_equals_the_cli_checklist() {
        let mut g = group(Lane::Test, Some(verify(Some("24"), None)));
        g.items = vec![item("first check"), item("second \u{1b}[2Jcheck")];
        let (text, lines) = copy_text(
            "dune-app",
            PhaseIdConvention::Legacy,
            std::slice::from_ref(&g),
        )
        .expect("text");
        assert_eq!(lines, 3);
        assert!(text.ends_with('\n'));
        assert!(!text.contains('\u{1b}'), "the CLI's terminal_capped text");
        let entry = crate::inbox::ProjectEntry {
            target: None,
            alias: Some("dune-app".to_owned()),
            path: None,
            error: None,
            milestone_version: None,
            phases_done: 0,
            phases_total: 0,
            digest: crate::state_reader::owner_items::OwnerDigest {
                groups: vec![g],
                ..Default::default()
            },
            todos: Vec::new(),
        };
        let printed = crate::inbox::render_text(&[entry], &crate::inbox::Filters::default());
        let printed: Vec<&str> = printed.lines().collect();
        let copied: Vec<&str> = text.lines().collect();
        assert!(
            printed
                .windows(copied.len())
                .any(|w| w == copied.as_slice()),
            "{printed:?} does not hold {copied:?}"
        );
    }

    /// The convention, not the id's shape, decides the bracket display (`ph [GSD.02] 05`).
    #[test]
    fn a_bracket_copy_names_the_display_form_and_matches_the_printed_inbox() {
        let mut g = group(Lane::Test, Some(verify(Some("05"), None)));
        g.phase = "GSD.02-05".to_owned();
        g.items = vec![item("first check")];
        let (text, _) =
            copy_text("brk", PhaseIdConvention::Bracket, std::slice::from_ref(&g)).expect("text");
        assert!(text.contains("ph [GSD.02] 05"), "{text}");
        assert!(!text.contains("ph GSD.02-05"), "{text}");
        let entry = crate::inbox::ProjectEntry {
            target: None,
            alias: Some("brk".to_owned()),
            path: None,
            error: None,
            milestone_version: None,
            phases_done: 0,
            phases_total: 0,
            digest: crate::state_reader::owner_items::OwnerDigest {
                groups: vec![g.clone()],
                phase_convention: PhaseIdConvention::Bracket,
                ..Default::default()
            },
            todos: Vec::new(),
        };
        let printed = crate::inbox::render_text(&[entry], &crate::inbox::Filters::default());
        let printed: Vec<&str> = printed.lines().collect();
        let copied: Vec<&str> = text.lines().collect();
        assert!(
            printed
                .windows(copied.len())
                .any(|w| w == copied.as_slice()),
            "{printed:?} does not hold {copied:?}"
        );
        let (legacy, _) =
            copy_text("brk", PhaseIdConvention::Legacy, std::slice::from_ref(&g)).expect("text");
        assert!(legacy.contains("ph GSD.02-05"), "{legacy}");
    }

    #[test]
    fn too_large_to_copy() {
        let mut g = group(Lane::Test, None);
        g.items = (0..2000)
            .map(|i| item(&format!("check number {i:04} {}", "x".repeat(60))))
            .collect();
        let refusal = |g: &OwnerGroup| {
            copy_text("p", PhaseIdConvention::Legacy, std::slice::from_ref(g))
                .expect_err("over 64 KiB")
        };
        let ends = |message: String, end: &str| {
            assert!(
                message.starts_with("Too large to copy (") && message.ends_with(end),
                "{message}"
            );
        };
        ends(
            refusal(&g),
            " KiB): run gsd-meta-manager inbox --all in a terminal",
        );
        let mut acknowledged = g.clone();
        acknowledged.acknowledged = true;
        ends(
            refusal(&acknowledged),
            "inbox --all --include acknowledged in a terminal",
        );
        g.scope = Scope::Archived {
            label: "v1.0".to_owned(),
            rank: 0,
        };
        let archived = "inbox --all --include archived in a terminal";
        ends(refusal(&g), archived);
        let mut ctx = ctx_with_aliases(&["alder-api"]);
        ctx.owner_digests.insert(
            "alder-api".to_owned(),
            OwnerDigest {
                groups: vec![g],
                ..OwnerDigest::default()
            },
        );
        ends(
            old_debt_text(&ctx, None).expect_err("over 64 KiB"),
            archived,
        );
        // One byte over the limit never prints as the limit itself.
        let just_over =
            finish_copy_text(vec!["x".repeat(crate::clipboard::MAX_COPY_BYTES)], "this");
        assert_eq!(
            just_over,
            Err("Too large to copy (65 KiB): run this in a terminal".to_owned())
        );
        force_clipboard(None);
        assert!(seam_ran().is_empty(), "nothing was sent");
        assert_eq!(
            copy_text("p", PhaseIdConvention::Legacy, &[]),
            Err("Nothing to copy: the group is no longer listed".to_owned())
        );
    }

    #[test]
    fn line_count_pluralizes() {
        assert_eq!(line_count(1), "1 line");
        assert_eq!(line_count(7), "7 lines");
    }

    /// The native path claims nothing until the tool answers; a failure is not retried over OSC 52.
    #[tokio::test]
    async fn start_copy_reports_the_tools_answer() {
        use crate::clipboard::Tool;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut ctx = ctx_with_aliases(&["p"]);
        ctx.event_tx = Some(tx);
        ctx.start_copy_with(Tool::WlCopy, "a\nb\n".to_owned(), 2, |tool, text| {
            assert_eq!((tool, text), (Tool::WlCopy, "a\nb\n"));
            Ok(())
        });
        assert!(ctx.status_message.is_none(), "no claim before the answer");
        let Some(crate::action::Action::ClipboardCopied { outcome }) = rx.recv().await else {
            panic!("the task answers");
        };
        assert_eq!(outcome, "Copied 2 lines via wl-copy");
        ctx.owner_copy_busy = false;
        ctx.start_copy_with(Tool::Xclip, "a\n".to_owned(), 1, |_, _| {
            Err("exited 3".to_owned())
        });
        let Some(crate::action::Action::ClipboardCopied { outcome }) = rx.recv().await else {
            panic!("the task answers");
        };
        assert_eq!(outcome, "Copy failed: xclip exited 3");
        ctx.owner_copy_busy = false;
        ctx.start_copy_with(Tool::Xsel, "a\n".to_owned(), 1, |_, _| {
            Err("did not finish".to_owned())
        });
        let Some(crate::action::Action::ClipboardCopied { outcome }) = rx.recv().await else {
            panic!("the task answers");
        };
        assert_eq!(outcome, "Copy failed: xsel did not finish");
        ctx.owner_copy_busy = false;
        ctx.start_copy_with(Tool::Pbcopy, "a\n".to_owned(), 1, |_, _| panic!("boom"));
        let Some(crate::action::Action::ClipboardCopied { outcome }) = rx.recv().await else {
            panic!("the task answers even when the runner panics");
        };
        assert!(outcome.starts_with("Copy failed: pbcopy"), "{outcome}");
        ctx.owner_copy_busy = false;
        ctx.start_copy_with(Tool::WlCopy, "a\n".to_owned(), 1, |_, _| Ok(()));
        ctx.start_copy_with(Tool::WlCopy, "a\n".to_owned(), 1, |_, _| panic!("not run"));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Already copying; wait for it to finish")
        );
        let Some(crate::action::Action::ClipboardCopied { outcome }) = rx.recv().await else {
            panic!("the first copy answers");
        };
        assert_eq!(outcome, "Copied 1 line via wl-copy");
        ctx.owner_copy_busy = false;
        ctx.event_tx = None;
        ctx.start_copy_with(Tool::WlCopy, "a\n".to_owned(), 1, |_, _| panic!("not run"));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Copy failed: this session has no event channel")
        );
    }

    #[test]
    fn old_debt_text_is_the_fleet_or_one_project() {
        use crate::ui::screens::owner_row_actions::fixture;
        use crate::ui::screens::tests::{ctx_with_aliases, owe};
        let mut ctx = ctx_with_aliases(&["alder-api", "birch-cli"]);
        owe(&mut ctx, "alder-api", fixture::digest());
        owe(&mut ctx, "birch-cli", fixture::digest());
        let (fleet, _) = old_debt_text(&ctx, None).expect("fleet old debt");
        let (one, _) = old_debt_text(&ctx, Some("alder-api")).expect("one project");
        assert!(
            fleet.contains("alder-api") && fleet.contains("birch-cli"),
            "{fleet}"
        );
        assert!(
            one.contains("alder-api") && !one.contains("birch-cli"),
            "{one}"
        );
        assert!(one.starts_with("OLD DEBT"), "{one}");
        assert_eq!(
            old_debt_text(&ctx, Some("nobody")).err().as_deref(),
            Some("Nothing to copy: no old debt is listed")
        );
    }

    #[test]
    fn the_open_and_merged_ack_refusals_are_pure_and_shared() {
        let one = vec!["a/1-UAT.md".to_owned()];
        let two = vec!["a/1-UAT.md".to_owned(), "a/1-VERIFICATION.md".to_owned()];
        assert_eq!(open_files_refusal(&one), None);
        assert_eq!(
            open_files_refusal(&[]).as_deref(),
            Some("Cannot open this row: no source file")
        );
        assert_eq!(
            open_files_refusal(&two).as_deref(),
            Some("2 files behind this row: expand it and press Enter on a file line")
        );
        assert_eq!(
            merged_ack_refusal(2),
            "2 files behind this row: press g to pick a file in the Owner block, then A"
        );
    }

    /// The terminal sends a held `v` as one press after the other.
    mod held_key {
        use super::*;
        use crate::ui::screens::inbox::{stop_rows, InboxScreen, InboxStop};
        use crate::ui::screens::owner_row_actions::fixture::{digest, ALIAS};
        use crate::ui::screens::tests::owe;
        use crate::ui::screens::Screen;
        use crossterm::event::{KeyCode, KeyModifiers};

        const ALREADY_24: &str = "Already launched /gsd-verify-work 24 in dune-app";

        fn inbox() -> AppContext {
            take_run_launches();
            let mut ctx = ctx_with_aliases(&[ALIAS]);
            owe(&mut ctx, ALIAS, digest());
            ctx
        }

        fn park(ctx: &mut AppContext, phase: &str) -> InboxKey {
            let rows = stop_rows(ctx);
            let at = rows
                .iter()
                .position(|row| row.src.key.phase == phase && row.fold.is_none())
                .expect("a TEST row");
            let key = rows[at].key();
            ctx.inbox_view.cursor = Some(InboxStop::Row(key.clone()));
            ctx.inbox_view.cursor_index = at;
            key
        }

        fn press_v(ctx: &mut AppContext) -> ScreenAction {
            InboxScreen::new().handle_key(KeyCode::Char('v'), KeyModifiers::NONE, ctx)
        }

        fn launched() -> Vec<String> {
            let plans = take_run_launches();
            plans.iter().map(|plan| plan.command.to_string()).collect()
        }

        fn says(action: &ScreenAction) -> Option<&str> {
            match action {
                ScreenAction::SetStatusMessage(text) => Some(text),
                _ => None,
            }
        }

        fn live_session(ctx: &AppContext) -> ClaudeSession {
            session_in(&ctx.config.projects[ALIAS].path.to_string_lossy())
        }

        #[test]
        fn a_repeated_v_on_the_same_row_launches_once() {
            let mut ctx = inbox();
            park(&mut ctx, "24");
            let presses = [(); 3].map(|()| press_v(&mut ctx));
            assert_eq!(launched(), ["/gsd-verify-work 24"]);
            assert!(matches!(presses[0], ScreenAction::None));
            for press in &presses[1..] {
                assert_eq!(says(press), Some(ALREADY_24));
            }
            // The app sees the new session: the row is still held back.
            ctx.active_sessions = vec![live_session(&ctx)];
            assert_eq!(says(&press_v(&mut ctx)), Some(ALREADY_24));
            assert!(launched().is_empty());
        }

        #[test]
        fn v_on_another_row_launches() {
            let mut ctx = inbox();
            for phase in ["24", "25", "24"] {
                park(&mut ctx, phase);
                press_v(&mut ctx);
            }
            assert_eq!(launched(), ["/gsd-verify-work 24", "/gsd-verify-work 25"]);
        }

        #[test]
        fn two_rows_with_the_same_command_are_two_rows() {
            let mut ctx = inbox();
            let debug = RunCommand {
                verb: RunVerb::Debug,
                phase: None,
                workstream: None,
                role: None,
            };
            for file in ["one", "two"] {
                let mut row = group(Lane::Fix, Some(debug.clone()));
                row.kind = Kind::Debug;
                row.file = format!(".planning/debug/{file}.md");
                run_in_background(&mut ctx, |ctx, launch| {
                    ScreenAction::SetStatusMessage(run_group(ctx, ALIAS, &row, launch))
                });
            }
            assert_eq!(launched(), ["/gsd-debug", "/gsd-debug"]);
        }

        #[test]
        fn a_failed_launch_can_be_retried_at_once() {
            for failure in [
                "Failed to launch: no such file",
                "No terminal emulator found (set $TERMINAL)",
            ] {
                let mut ctx = inbox();
                park(&mut ctx, "24");
                answer_next_launch(failure);
                press_v(&mut ctx);
                let status = ctx.status_message.as_ref().map(|(text, _)| text.as_str());
                assert_eq!(status, Some(failure));
                press_v(&mut ctx);
                assert_eq!(launched().len(), 2, "{failure}");
            }
        }

        #[test]
        fn a_session_in_another_terminal_counts_as_launched() {
            let mut ctx = inbox();
            park(&mut ctx, "24");
            answer_next_launch("tmux: could not open a session \u{2014} opened in kitty");
            press_v(&mut ctx);
            assert_eq!(says(&press_v(&mut ctx)), Some(ALREADY_24));
            assert_eq!(launched().len(), 1);
        }

        #[test]
        fn the_row_launches_again_when_the_time_is_over() {
            let mut ctx = inbox();
            let row = park(&mut ctx, "24");
            let now = Instant::now();
            let mut launches = RecentLaunches::default();
            launches.record(row.clone(), now);
            let last = RELAUNCH_HOLD - std::time::Duration::from_millis(1);
            assert!(launches.holds(&row, now));
            assert!(launches.holds(&row, now + last));
            assert!(!launches.holds(&row, now + RELAUNCH_HOLD));

            // An ignored press does not move the end.
            let start = now - RELAUNCH_HOLD / 2;
            ctx.recent_launches.record(row.clone(), start);
            assert_eq!(says(&press_v(&mut ctx)), Some(ALREADY_24));
            assert!(!ctx.recent_launches.holds(&row, start + RELAUNCH_HOLD));
            assert!(launched().is_empty());

            ctx.recent_launches.record(row, now - RELAUNCH_HOLD);
            press_v(&mut ctx);
            assert_eq!(launched(), ["/gsd-verify-work 24"]);
        }

        #[test]
        fn switching_to_a_live_session_holds_nothing_back() {
            let mut ctx = inbox();
            park(&mut ctx, "24");
            ctx.active_sessions = vec![live_session(&ctx)];
            press_v(&mut ctx);
            press_v(&mut ctx);
            let plans = take_run_launches();
            assert_eq!(plans.len(), 2);
            assert!(plans.iter().all(|plan| plan.live_session.is_some()));
        }

        #[tokio::test]
        async fn the_hold_begins_with_the_answer() {
            use crate::background::testing::{connect, next_done};
            let mut ctx = inbox();
            park(&mut ctx, "24");
            let mut rx = connect(&mut ctx);
            assert!(matches!(press_v(&mut ctx), ScreenAction::None));
            let waiting = press_v(&mut ctx);
            assert!(
                says(&waiting).is_some_and(|text| text.starts_with("Still opening a session")),
                "{:?}",
                says(&waiting)
            );
            next_done(&mut rx).await.apply(&mut ctx);
            assert_eq!(says(&press_v(&mut ctx)), Some(ALREADY_24));
        }
    }
}
