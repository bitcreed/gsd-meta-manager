pub mod backlog;
pub mod config_json;
pub mod config_secrets;
pub mod config_set;
pub mod disk_status;
pub mod driver_frontmatter;
mod fence;
pub(crate) mod git_host_dir;
pub use git_host_dir::close_git_folders;
pub mod git_ops;
pub mod gsd_install;
pub mod owner_items;
pub mod phase_identity;
pub mod phase_num;
pub mod plan_waves;
pub mod queue_md;
mod review_ledger;
pub mod roadmap_md;
pub mod session_handoffs;
pub mod state_md;
pub mod summary;
pub mod workstreams;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Whether the registered folder still exists as a GSD project, so a moved one does not read like
/// an unreadable `STATE.md`. An enum, not a `String`: `tests/spawn_seam_guard.rs` counts the free
/// `String` fields of [`ProjectState`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectPresence {
    #[default]
    Present,
    NoPlanning,
    /// The project folder itself is gone (or is not a directory).
    FolderMissing,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectState {
    pub status: String,
    /// `current_phase_name` from STATE.md frontmatter; empty when absent.
    pub current_phase_name: String,
    pub total_phases: u32,
    pub completed_phases: u32,
    pub total_plans: u32,
    pub completed_plans: u32,
    pub milestone: String,
    pub backlog_count: u32,
    pub phases: Vec<roadmap_md::RoadmapPhase>,
    /// Drawn by the Roadmap graph. Labels are `Untrusted`: third-party text reaches a cell only
    /// through `shown()`.
    pub milestones: Vec<roadmap_md::RoadmapMilestone>,
    /// `#### Build phase N` placeholders, display-only. Not in `phases`: GSD does not count them,
    /// so the driver must not target one.
    pub planned_phases: Vec<roadmap_md::RoadmapPhase>,
    /// Phases folded into closed-milestone `<details>`, display-only. Not in `phases`: with no
    /// directory they would take the current-phase cell and become driver goal targets.
    pub shipped_phases: Vec<roadmap_md::RoadmapPhase>,
    /// `**Goal**:` texts by `phase_key`, display-only and deliberately kept out of every
    /// model-facing prompt.
    pub phase_goals: HashMap<String, crate::text::Untrusted>,
    /// STATE.md's `milestone_name`; titles a synthetic band for a milestone the roadmap does not
    /// list. `Untrusted`: third-party text.
    pub milestone_name: Option<crate::text::Untrusted>,
    pub queued_actions: Vec<queue_md::QueuedAction>,
    /// Per-phase disk inference keyed by phase number (e.g., "01", "05")
    pub phase_disk_statuses: HashMap<String, disk_status::DiskInference>,
    /// Disk inference of the first phase not yet `Executed` (implementation, not verification),
    /// else of the last phase.
    pub current_phase_status: Option<disk_status::DiskInference>,
    /// The phase number [`Self::current_phase_status`] describes; `completed_phases + 1` would lag
    /// with ROADMAP's `## Progress` table. `None` without phases or for a non-numeric id (`M-2`).
    pub current_phase_number: Option<phase_num::PhaseNum>,
    /// STATE.md's numeric `current_phase`: the only source that can name a phase active before it
    /// has artifacts. [`Self::active_phase_number`] never lets it fall below the disk frontier.
    pub state_md_phase_number: Option<phase_num::PhaseNum>,
    /// A handoff that is not stale exists (legacy or gsd-core v1.24.0 per-session file), whichever
    /// session wrote it: the dashboard is an observer.
    pub paused: bool,
    /// From the newest current handoff (ties: the legacy pair, then the byte-first name); `None`
    /// when all are stale.
    pub pause_context: Option<String>,
    /// The newest stale handoff, set only when none is current, so it implies `!paused`. Ignored
    /// because its `next_action` is about a past state.
    pub stale_handoff: Option<StaleHandoff>,
    /// The legacy pair exists and is stale, even when a per-session handoff pauses the project and
    /// clears [`Self::stale_handoff`].
    pub legacy_handoff_stale: bool,
    /// An `.planning/async-jobs/` manifest's plan has no SUMMARY yet: waiting on an external job,
    /// not stuck.
    pub external_job_waiting: bool,
    /// Filesystem root of the project (the directory containing `.planning/`).
    pub project_root: PathBuf,
    /// A non-empty or unreadable `.planning/.continue-here.md`: a hard stop only `--force` bypasses
    /// (gsd-core `next.md`). An emptied file is a leftover.
    pub continue_here_present: bool,
    /// A pause the launched, role-less session would own (gsd-core #6797): a legacy `HANDOFF.json`
    /// naming no valid role, or STATE.md `paused_at`, stale or not.
    /// Follows symlinks and reads more than upstream's 256 KiB: deliberately diverging toward
    /// parking.
    pub pause_recorded: bool,
    /// Phases with a `## Deferred Verification` row in STATE.md.
    pub deferred_verification_phases: Vec<String>,
    /// GSD 1.8.0 workstreams; empty for flat projects, and one level deep only.
    pub workstreams: Vec<workstreams::WorkstreamState>,
    /// STATE.md exists but could not be read. Distinct from absent: every field defaults either
    /// way, and the phase shown would be confidently wrong.
    pub state_md_unreadable: bool,
    /// Our own classification, never the parser's message, which could quote third-party text.
    pub state_md_fault: Option<state_md::FrontmatterFault>,
    /// File-relative and 1-based. Numbers, not a `String`, so no third-party text crosses into the
    /// UI.
    pub state_md_fault_position: Option<state_md::FrontmatterFaultPosition>,
    /// Read only after an in-memory repair; the file is unchanged and a strict reader would still
    /// refuse it. A `bool`, so no parser text crosses.
    pub state_md_recovered: bool,
    pub presence: ProjectPresence,
    /// The installed gsd-core this project would load, from `VERSION` file reads only.
    pub gsd_install: gsd_install::GsdInstallStatus,
    /// Stored so later comparisons of written phase references read them the way this snapshot did.
    pub phase_id_convention: phase_num::PhaseIdConvention,
    /// Config, declared custom ids and `.phase-id` markers, resolved once per parse; holds only ids
    /// that passed `phase_identity::is_clean_id`.
    pub identity: phase_identity::IdentityContext,
    /// STATE.md's `current_phase` as a declared custom id (validated, never raw text); `None`
    /// otherwise, numeric ones included.
    pub state_md_phase_id: Option<String>,
    /// The non-numeric twin of [`Self::current_phase_number`].
    pub current_phase_id: Option<String>,
}

impl ProjectState {
    /// The roadmap entry a written id names, ignoring padding (`07.1` = `7.1`). Look up every id
    /// not taken from `phases` here, not with `==`. A bare bracket token is qualified with the
    /// active milestone.
    pub fn roadmap_phase(&self, id: &str) -> Option<&roadmap_md::RoadmapPhase> {
        self.phases
            .iter()
            .find(|phase| self.identity.same(&phase.number, id))
            .or_else(|| {
                if !self.identity.is_bracket() {
                    return None;
                }
                let resolved = self.identity.resolve(id)?;
                self.phases
                    .iter()
                    .find(|phase| self.identity.same(&phase.number, &resolved))
            })
    }

    /// Disk inference for a written id, resolved through [`Self::roadmap_phase`] unless it hits a
    /// key exactly.
    pub fn disk_status_for(&self, id: &str) -> Option<&disk_status::DiskInference> {
        self.phase_disk_statuses.get(id).or_else(|| {
            self.roadmap_phase(id)
                .and_then(|phase| self.phase_disk_statuses.get(&phase.number))
        })
    }

    /// The larger of STATE.md's `current_phase` and the disk frontier: STATE.md may lead the disk
    /// but never drag it back.
    /// `completed_phases + 1` only when both are absent, as it counts just what was marked
    /// complete.
    pub fn active_phase_number(&self) -> phase_num::PhaseNum {
        match (&self.state_md_phase_number, &self.current_phase_number) {
            (Some(declared), Some(frontier)) => declared.max(frontier).clone(),
            (Some(declared), None) => declared.clone(),
            (None, Some(frontier)) => frontier.clone(),
            (None, None) => phase_num::PhaseNum::from(self.completed_phases + 1),
        }
    }

    /// [`Self::active_phase_number`] as an id string, widened to custom ids: the larger of
    /// STATE.md's phase and the disk frontier.
    pub fn active_phase_id(&self) -> String {
        if self.state_md_phase_id.is_none() && self.current_phase_id.is_none() {
            return self.active_phase_number().to_string();
        }
        let declared = self
            .state_md_phase_id
            .clone()
            .or_else(|| self.state_md_phase_number.as_ref().map(ToString::to_string));
        let frontier = self
            .current_phase_id
            .clone()
            .or_else(|| self.current_phase_number.as_ref().map(ToString::to_string));
        match (declared, frontier) {
            (Some(declared), Some(frontier)) => {
                if self.identity.cmp(&declared, &frontier) == std::cmp::Ordering::Greater {
                    declared
                } else {
                    frontier
                }
            }
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => self.active_phase_number().to_string(),
        }
    }

    /// `(None, self)` first, then each workstream in name order.
    pub fn scopes(
        &self,
    ) -> impl Iterator<Item = (Option<&workstreams::WorkstreamState>, &ProjectState)> {
        std::iter::once((None, self)).chain(self.workstreams.iter().map(|ws| (Some(ws), &ws.state)))
    }

    /// [`Self::phases`], then the planned phases no GSD phase holds; `true` marks a planned one.
    pub fn roadmap_entries(&self) -> Vec<(&roadmap_md::RoadmapPhase, bool)> {
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        self.phases
            .iter()
            .map(|p| (p, false))
            .chain(self.planned_phases.iter().map(|p| (p, true)))
            .filter(|(p, _)| seen.insert(phase_num::phase_key(&p.number)))
            .collect()
    }

    /// With an active milestone: its phases and unbanded ones. Without one: unbanded phases only.
    pub fn in_current_milestone(&self, phase_id: &str) -> bool {
        let active = roadmap_md::active_milestone_index(&self.milestones, &self.milestone);
        let own = roadmap_md::live_milestone_index_of(&self.milestones, active, phase_id);
        match active {
            Some(active) => own.is_none() || own == Some(active),
            None => own.is_none(),
        }
    }

    /// When the roadmap names no phase for the current milestone (`--reset-phase-numbers` can leave
    /// them in a shipped range), the shipped milestones' unarchived phases stand in while one is
    /// open.
    pub fn current_milestone_phases(&self) -> Vec<&roadmap_md::RoadmapPhase> {
        let own: Vec<&roadmap_md::RoadmapPhase> = self
            .roadmap_entries()
            .into_iter()
            .map(|(p, _)| p)
            .filter(|p| self.in_current_milestone(&p.number))
            .collect();
        if !own.is_empty() {
            return own;
        }
        let active = roadmap_md::active_milestone_index(&self.milestones, &self.milestone);
        let shipped = roadmap_md::shipped_milestones(&self.milestones, &self.milestone);
        // Only a phase read from an archive is Complete without a verification.
        let archived = |p: &roadmap_md::RoadmapPhase| {
            self.phase_disk_statuses.get(&p.number).is_some_and(|disk| {
                disk.status == disk_status::DiskStatus::Complete
                    && disk.verification_status == disk_status::VerificationStatus::Missing
            })
        };
        let stand_in: Vec<&roadmap_md::RoadmapPhase> = self
            .phases
            .iter()
            .filter(|p| !archived(p))
            .filter(|p| {
                roadmap_md::live_milestone_index_of(&self.milestones, active, &p.number)
                    .is_some_and(|at| shipped[at])
            })
            .collect();
        if stand_in.iter().all(|p| p.completed) {
            return Vec::new();
        }
        stand_in
    }

    /// Over [`Self::current_milestone_phases`]; without parsable phases the STATE.md / `##
    /// Progress` counts answer, clamped to done <= total.
    pub fn phase_progress(&self) -> PhaseProgress {
        let scope = self.current_milestone_phases();
        if scope.is_empty() {
            return PhaseProgress {
                done: self.completed_phases.min(self.total_phases),
                total: self.total_phases,
            };
        }
        let done = scope
            .iter()
            .filter(|p| phase_is_done(&p.number, p.completed, &self.phase_disk_statuses))
            .count();
        PhaseProgress {
            done: done as u32,
            total: scope.len() as u32,
        }
    }

    pub fn phase_marker(&self, phase: &roadmap_md::RoadmapPhase) -> PhaseMarker {
        // A custom project's active phase may be non-numeric, which `PhaseNum` cannot compare.
        let active_id = self.active_phase_id();
        if phase_num::PhaseNum::parse(&active_id).is_none() {
            return PhaseMarker::decide_id(
                &phase.number,
                phase.completed,
                &self.phase_disk_statuses,
                &active_id,
                &self.identity,
            );
        }
        PhaseMarker::decide(
            &phase.number,
            phase.completed,
            &self.phase_disk_statuses,
            &self.active_phase_number(),
        )
    }
}

/// One decision for project and workstream rows. "Done" and "current" both come from the disk,
/// since ROADMAP checkboxes go stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseMarker {
    Done,
    Current,
    Future,
}

impl PhaseMarker {
    /// Current outranks done, or a finished phase still named current would leave the roadmap
    /// without `*`.
    pub fn decide(
        phase_number: &str,
        roadmap_completed: bool,
        disk_statuses: &HashMap<String, disk_status::DiskInference>,
        active_phase_number: &phase_num::PhaseNum,
    ) -> PhaseMarker {
        // Numeric, so a zero-padded `04` matches phase 4.
        if phase_num::PhaseNum::parse(phase_number).as_ref() == Some(active_phase_number) {
            return PhaseMarker::Current;
        }
        if phase_is_done(phase_number, roadmap_completed, disk_statuses) {
            return PhaseMarker::Done;
        }
        PhaseMarker::Future
    }

    /// [`Self::decide`] for an id string: `auth` draws the `AUTH` row.
    pub fn decide_id(
        phase_number: &str,
        roadmap_completed: bool,
        disk_statuses: &HashMap<String, disk_status::DiskInference>,
        active_id: &str,
        identity: &phase_identity::IdentityContext,
    ) -> PhaseMarker {
        if identity.same(phase_number, active_id) {
            return PhaseMarker::Current;
        }
        if phase_is_done(phase_number, roadmap_completed, disk_statuses) {
            return PhaseMarker::Done;
        }
        PhaseMarker::Future
    }
}

/// Disk status `>= Executed`, the same threshold the frontier uses; the ROADMAP checkbox only
/// without a directory or disk entry.
pub fn phase_is_done(
    phase_number: &str,
    roadmap_completed: bool,
    disk_statuses: &HashMap<String, disk_status::DiskInference>,
) -> bool {
    match disk_statuses.get(phase_number) {
        Some(inf) if inf.status != disk_status::DiskStatus::NoDirectory => {
            inf.status >= disk_status::DiskStatus::Executed
        }
        _ => roadmap_completed,
    }
}

/// Current milestone only; the dashboard cell and the Roadmap header both read this, so they agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhaseProgress {
    pub done: u32,
    pub total: u32,
}

/// ROADMAP's plan checklist first, else the directory's PLAN/SUMMARY counts (GSD may leave
/// `**Plans**: TBD`).
pub fn phase_plan_counts(
    phase: &roadmap_md::RoadmapPhase,
    disk_statuses: &HashMap<String, disk_status::DiskInference>,
) -> Option<(u32, u32)> {
    if phase.total_plans > 0 {
        return Some((phase.completed_plans, phase.total_plans));
    }
    disk_statuses
        .get(&phase.number)
        .filter(|inf| inf.plan_count > 0)
        .map(|inf| (inf.summary_count.min(inf.plan_count), inf.plan_count))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleHandoffReason {
    /// The handoff names a phase numerically lower than STATE.md's declared
    /// `current_phase`.
    PhaseBehind,
    /// STATE.md's `last_updated` is later than the handoff's written time
    /// plus [`HANDOFF_STALE_GRACE_SECS`].
    StateNewer,
}

/// A handoff ignored as stale. Reader-generated values only, so safe for a terminal cell.
#[derive(Debug, Clone, PartialEq)]
pub struct StaleHandoff {
    pub phase: Option<phase_num::PhaseNum>,
    pub state_phase: Option<phase_num::PhaseNum>,
    /// When the handoff was written: its JSON `timestamp`, else its mtime.
    pub written: Option<chrono::DateTime<chrono::Utc>>,
    pub reason: StaleHandoffReason,
    /// A non-numeric id resolved by `phase_from_prose`, never the handoff's own text.
    pub phase_id: Option<String>,
    /// STATE.md's declared `current_phase` as the same kind of reader-validated
    /// id ([`ProjectState::state_md_phase_id`]).
    pub state_phase_id: Option<String>,
}

/// Absorbs same-session STATE writes and hand-written timestamps off by tens of minutes; real stale
/// gaps run from 20 hours to months.
const HANDOFF_STALE_GRACE_SECS: i64 = 3600;

#[derive(Debug, Clone, PartialEq)]
struct HandoffFile {
    /// `next_action` (JSON) or the first non-heading line (MD).
    context: Option<String>,
    /// The JSON `phase` (string or number), normalised; never set for MD.
    phase: Option<phase_num::PhaseNum>,
    /// The JSON `phase` as a reader-validated non-numeric id (a declared custom
    /// id or a qualified bracket key), see [`handoff_phase_id`]; never set for MD.
    phase_id: Option<String>,
    /// The JSON `timestamp` (RFC 3339) when parseable, else the file mtime.
    written: Option<chrono::DateTime<chrono::Utc>>,
}

fn file_mtime(path: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(chrono::DateTime::<chrono::Utc>::from)
}

/// Accepts `12`, `"04"`, `18.1` and `"Phase 12"`. Milestone-prefixed reads the whole `M-NN` id, so
/// `3-02` is not phase 3.
fn handoff_phase(
    value: &serde_json::Value,
    convention: phase_num::PhaseIdConvention,
) -> Option<phase_num::PhaseNum> {
    let text = match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => return None,
    };
    roadmap_md::extract_phase_id(&text, convention).and_then(|id| phase_num::PhaseNum::parse(&id))
}

/// Only an id the identity layer validates; free text is never stored as an id.
fn handoff_phase_id(
    value: &serde_json::Value,
    identity: &phase_identity::IdentityContext,
) -> Option<String> {
    let text = match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => return None,
    };
    identity
        .phase_from_prose(&text)
        .filter(|id| phase_num::PhaseNum::parse(id).is_none())
}

/// `written` stays `None` without a parseable `timestamp`; the caller falls back to mtime.
fn handoff_from_json(
    val: &serde_json::Value,
    identity: &phase_identity::IdentityContext,
) -> HandoffFile {
    let convention = identity.config.convention;
    HandoffFile {
        context: val
            .get("next_action")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        phase: val.get("phase").and_then(|v| handoff_phase(v, convention)),
        phase_id: val.get("phase").and_then(|v| handoff_phase_id(v, identity)),
        written: val
            .get("timestamp")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok())
            .map(|t| t.with_timezone(&chrono::Utc)),
    }
}

/// gsd-core v1.24.0 per-session handoffs, at most [`session_handoffs::KEYED_HANDOFF_ENTRY_CAP`]
/// names; only regular, non-symlink JSON objects up to 256 KiB.
fn keyed_handoffs(
    planning_dir: &Path,
    identity: &phase_identity::IdentityContext,
) -> Vec<HandoffFile> {
    session_handoffs::keyed_handoff_names(planning_dir)
        .into_iter()
        .filter_map(|name| {
            let path = planning_dir.join(name);
            let body = session_handoffs::read_keyed_handoff(&path)?;
            let mut handoff = handoff_from_json(&serde_json::Value::Object(body), identity);
            if handoff.written.is_none() {
                handoff.written = file_mtime(&path);
            }
            Some(handoff)
        })
        .collect()
}

/// Skips headings and a closed leading frontmatter block.
pub(super) fn first_content_line(text: &str) -> Option<&str> {
    let start = fence::locate(text)
        .filter(|block| block.closed)
        .map_or(0, |block| block.after);
    text[start..]
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
}

/// `HANDOFF.json` wins over `.md`; an empty file is no pause, invalid JSON still is. The declared
/// `timestamp` beats mtime, which a later touch moves.
fn detect_handoff(
    planning_dir: &Path,
    identity: &phase_identity::IdentityContext,
) -> Option<HandoffFile> {
    let json_path = planning_dir.join("HANDOFF.json");
    if let Ok(content) = disk_status::read_text_file(&json_path) {
        if !content.trim().is_empty() {
            // Non-empty but invalid JSON -- still paused, no context
            let mut handoff = serde_json::from_str::<serde_json::Value>(&content)
                .map(|val| handoff_from_json(&val, identity))
                .unwrap_or(HandoffFile {
                    context: None,
                    phase: None,
                    phase_id: None,
                    written: None,
                });
            if handoff.written.is_none() {
                handoff.written = file_mtime(&json_path);
            }
            return Some(handoff);
        }
    }

    let md_path = planning_dir.join("HANDOFF.md");
    if let Ok(content) = disk_status::read_text_file(&md_path) {
        if !content.trim().is_empty() {
            return Some(HandoffFile {
                context: first_content_line(&content).map(str::to_string),
                phase: None,
                phase_id: None,
                written: file_mtime(&md_path),
            });
        }
    }

    None
}

/// Stale when the phase is behind STATE.md's declared `current_phase` (not the disk frontier, which
/// may lead a phase still being verified), or STATE.md is newer past the grace.
/// The handoff's `status` is ignored: GSD always writes `paused`.
fn handoff_staleness(
    handoff_phase: Option<&phase_num::PhaseNum>,
    handoff_written: Option<chrono::DateTime<chrono::Utc>>,
    state_phase: Option<&phase_num::PhaseNum>,
    state_last_updated: Option<chrono::DateTime<chrono::Utc>>,
) -> Option<StaleHandoffReason> {
    if let (Some(handoff), Some(state)) = (handoff_phase, state_phase) {
        if handoff < state {
            return Some(StaleHandoffReason::PhaseBehind);
        }
    }
    if let (Some(written), Some(updated)) = (handoff_written, state_last_updated) {
        if updated > written + chrono::Duration::seconds(HANDOFF_STALE_GRACE_SECS) {
            return Some(StaleHandoffReason::StateNewer);
        }
    }
    None
}

/// [`handoff_staleness`], comparing phases by [`phase_identity::IdentityContext::cmp`] when either
/// side carries a custom or bracket id.
fn handoff_staleness_in(
    handoff: (Option<&phase_num::PhaseNum>, Option<&str>),
    handoff_written: Option<chrono::DateTime<chrono::Utc>>,
    state: (Option<&phase_num::PhaseNum>, Option<&str>),
    state_last_updated: Option<chrono::DateTime<chrono::Utc>>,
    identity: &phase_identity::IdentityContext,
) -> Option<StaleHandoffReason> {
    if handoff.1.is_none() && state.1.is_none() {
        return handoff_staleness(handoff.0, handoff_written, state.0, state_last_updated);
    }
    let side = |id: Option<&str>, num: Option<&phase_num::PhaseNum>| {
        id.map(str::to_string)
            .or_else(|| num.map(ToString::to_string))
    };
    if let (Some(h), Some(s)) = (side(handoff.1, handoff.0), side(state.1, state.0)) {
        if identity.cmp(&h, &s) == std::cmp::Ordering::Less {
            return Some(StaleHandoffReason::PhaseBehind);
        }
    }
    // Only the timestamp rule: the phases are already judged.
    handoff_staleness(None, handoff_written, None, state_last_updated)
}

/// Only the exact string `milestone-prefixed` opts in; a workstream's own value beats the root's.
/// Logs nothing: a config value can be a secret.
pub(crate) fn phase_id_convention(planning_dir: &Path) -> phase_num::PhaseIdConvention {
    phase_identity_config(planning_dir).convention
}

/// From the project's config only, never global defaults; a workstream's value beats the root's per
/// key.
/// Logs nothing: a config value can be a secret.
pub(crate) fn phase_identity_config(planning_dir: &Path) -> phase_identity::IdentityConfig {
    fn read(dir: &Path) -> Option<serde_json::Value> {
        let raw = disk_status::read_text_file(dir.join("config.json")).ok()?;
        serde_json::from_str(&raw).ok()
    }
    fn string(config: &Option<serde_json::Value>, key: &str) -> Option<String> {
        config
            .as_ref()?
            .get(key)?
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    }

    let own = read(planning_dir);
    let in_workstreams = planning_dir
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == "workstreams");
    let root = if in_workstreams {
        planning_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(read)
    } else {
        None
    };
    let pick = |key: &str| string(&own, key).or_else(|| string(&root, key));
    phase_identity::IdentityConfig {
        convention: phase_num::PhaseIdConvention::from_config_value(
            pick("phase_id_convention").as_deref(),
        ),
        naming: phase_identity::PhaseNaming::from_config_value(pick("phase_naming").as_deref()),
        project_code: pick("project_code"),
    }
}

/// gsd-core v1.24.0 ownership: the new, role-less session owns only a JSON object naming no valid
/// `role_id` (lowercase slug, at most 80 characters).
fn legacy_handoff_is_a_new_sessions_pause(content: &str) -> bool {
    let Ok(serde_json::Value::Object(body)) = serde_json::from_str::<serde_json::Value>(content)
    else {
        return false;
    };
    let names_a_role = body
        .get("role_id")
        .and_then(|v| v.as_str())
        .is_some_and(session_handoffs::is_role_id);
    !names_a_role
}

/// Never panics on missing or malformed files.
pub fn parse_project_state(planning_dir: &Path) -> ProjectState {
    parse_project_state_with(planning_dir, &gsd_install::InstallRoots::from_env())
}

/// Install roots injected, so no test reads the real HOME, `CLAUDE_CONFIG_DIR` or `CODEX_HOME`.
pub fn parse_project_state_with(
    planning_dir: &Path,
    roots: &gsd_install::InstallRoots,
) -> ProjectState {
    // STATE.md, ROADMAP.md and the presence check: the step the dashboard's early
    // summary shares, so the two cannot disagree.
    let summary::Documents {
        mut state,
        roadmap_text,
        identity_config,
        declared_milestone,
        state_last_updated,
        state_md_current_phase_text,
    } = summary::read_documents(planning_dir);

    state.gsd_install = gsd_install::detect_gsd_install(Some(&state.project_root), roots);

    // A marker that cannot be read is a stop all the same: only a missing file says nothing stops
    // the project.
    let marker_path = planning_dir.join(".continue-here.md");
    state.continue_here_present = match disk_status::read_text_file(&marker_path) {
        Ok(content) => !content.trim().is_empty(),
        Err(error) => {
            let unreadable = state.presence == ProjectPresence::Present
                && error.kind() != std::io::ErrorKind::NotFound;
            if unreadable {
                tracing::warn!("Unreadable {}: {}", marker_path.display(), error);
            }
            unreadable
        }
    };

    // Keyed handoffs belong to other sessions and are not read here.
    if disk_status::read_text_file(planning_dir.join("HANDOFF.json"))
        .is_ok_and(|content| legacy_handoff_is_a_new_sessions_pause(&content))
    {
        state.pause_recorded = true;
    }

    // Resolved once per snapshot, so every id reader agrees.
    let convention = identity_config.convention;
    let scan_mode = identity_config.scan_mode();
    state.phase_id_convention = convention;
    state.identity = phase_identity::IdentityContext::build(
        identity_config,
        roadmap_text.as_deref(),
        planning_dir,
        &declared_milestone,
    );
    if let Some(content) = roadmap_text {
        state.phases = roadmap_md::parse_roadmap_phases(&content, scan_mode);
        state.planned_phases = roadmap_md::parse_planned_build_phases(&content, scan_mode);
        state.shipped_phases = roadmap_md::parse_shipped_phases(&content, scan_mode);
        state.phase_goals = roadmap_md::parse_phase_goals(&content, scan_mode);
        state.milestones =
            roadmap_md::roadmap_milestones_in(&content, scan_mode, &declared_milestone);
    }

    let mut current_phase_inference: Option<disk_status::DiskInference> = None;
    let mut current_phase_number: Option<phase_num::PhaseNum> = None;
    let mut current_phase_id: Option<String> = None;
    // Only a custom or bracket frontier can be non-numeric.
    let frontier_id = |identity: &phase_identity::IdentityContext, number: &str| {
        let custom = identity.is_custom() && phase_num::PhaseNum::parse(number).is_none();
        let bracket = identity.is_bracket() && phase_identity::bracket_key(number).is_some();
        (custom || bracket).then(|| number.to_string())
    };
    // A bracket key of the active milestone reads as its `PP[.SS]` token.
    let frontier_number = |identity: &phase_identity::IdentityContext, number: &str| {
        if identity.is_bracket() && phase_identity::bracket_key(number).is_some() {
            return identity
                .bracket_bare_token(number)
                .and_then(|token| phase_num::PhaseNum::parse(&token));
        }
        phase_num::PhaseNum::parse(number)
    };
    // A bracket phase of another milestone, or with no active milestone, is never the frontier.
    let in_frontier_scope = |identity: &phase_identity::IdentityContext, number: &str| {
        !identity.is_bracket()
            || phase_identity::bracket_key(number).is_none()
            || identity.bracket_bare_token(number).is_some()
    };
    let listings = disk_status::PhaseListings::new(planning_dir);
    for phase in &state.phases {
        let inference =
            disk_status::infer_phase_status_in(&listings, &phase.number, &state.identity);
        state
            .phase_disk_statuses
            .insert(phase.number.clone(), inference);
        // First phase whose implementation, not verification, is unfinished: GSD advances
        // `current_phase` on execution.
        if current_phase_inference.is_none()
            && in_frontier_scope(&state.identity, &phase.number)
            && !phase_is_done(&phase.number, phase.completed, &state.phase_disk_statuses)
        {
            current_phase_inference = state.phase_disk_statuses.get(&phase.number).cloned();
            current_phase_number = frontier_number(&state.identity, &phase.number);
            current_phase_id = frontier_id(&state.identity, &phase.number);
        }
    }
    // All implemented: the last phase, even if it awaits verification.
    if current_phase_inference.is_none() && !state.phases.is_empty() {
        if let Some(last) = state
            .phases
            .iter()
            .rev()
            .find(|phase| in_frontier_scope(&state.identity, &phase.number))
        {
            current_phase_inference = state.phase_disk_statuses.get(&last.number).cloned();
            current_phase_number = frontier_number(&state.identity, &last.number);
            current_phase_id = frontier_id(&state.identity, &last.number);
        }
    }
    state.current_phase_status = current_phase_inference;
    state.current_phase_number = current_phase_number;
    state.current_phase_id = current_phase_id;
    // Text naming no declared id is no phase (upstream `parsePhaseFromProse`).
    if state.identity.is_custom() {
        state.state_md_phase_id = state_md_current_phase_text
            .as_deref()
            .and_then(|text| state.identity.phase_from_prose(text))
            .filter(|id| {
                phase_num::PhaseNum::parse(id).is_none() && state.identity.is_declared(id)
            });
    }
    // A bare `05` resolves to the active milestone's qualified key (`GSD.02-05`).
    if state.identity.is_bracket() {
        state.state_md_phase_id = state_md_current_phase_text
            .as_deref()
            .and_then(|text| state.identity.phase_from_prose(text))
            .filter(|id| phase_identity::bracket_key(id).is_some());
    }

    state.backlog_count = count_backlog_items(planning_dir);

    state.queued_actions = queue_md::load_queue(planning_dir);

    // Staleness is decided once, here, so every consumer agrees. Any current candidate pauses and
    // the newest speaks (ties: the earlier one).
    let mut candidates: Vec<HandoffFile> = Vec::new();
    candidates.extend(detect_handoff(planning_dir, &state.identity));
    let legacy_present = !candidates.is_empty();
    candidates.extend(keyed_handoffs(planning_dir, &state.identity));
    let judged: Vec<(HandoffFile, Option<StaleHandoffReason>)> = candidates
        .into_iter()
        .map(|handoff| {
            let verdict = handoff_staleness_in(
                (handoff.phase.as_ref(), handoff.phase_id.as_deref()),
                handoff.written,
                (
                    state.state_md_phase_number.as_ref(),
                    state.state_md_phase_id.as_deref(),
                ),
                state_last_updated,
                &state.identity,
            );
            (handoff, verdict)
        })
        .collect();
    state.legacy_handoff_stale = legacy_present && judged[0].1.is_some();
    // `max_by_key` returns the LAST maximum: fold explicitly so a tie keeps
    // the earlier candidate.
    let newest = |want_stale: bool| {
        judged
            .iter()
            .filter(|(_, verdict)| verdict.is_some() == want_stale)
            .fold(
                None::<&(HandoffFile, Option<StaleHandoffReason>)>,
                |best, cand| match best {
                    Some(b) if cand.0.written <= b.0.written => Some(b),
                    _ => Some(cand),
                },
            )
    };
    if let Some((handoff, _)) = newest(false) {
        state.paused = true;
        state.pause_context = handoff.context.clone();
    } else if let Some((handoff, Some(reason))) = newest(true) {
        state.paused = false;
        state.pause_context = None;
        state.stale_handoff = Some(StaleHandoff {
            phase: handoff.phase.clone(),
            state_phase: state.state_md_phase_number.clone(),
            written: handoff.written,
            reason: *reason,
            phase_id: handoff.phase_id.clone(),
            state_phase_id: state.state_md_phase_id.clone(),
        });
    }

    state.external_job_waiting = detect_async_jobs(planning_dir, &listings);

    // Skipped inside a workstream, which bounds recursion to one level.
    let inside_workstream = planning_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("workstreams");
    if !inside_workstream {
        state.workstreams = workstreams::load_workstreams(planning_dir);
    }

    state
}

/// A manifest stays after its job: it counts only while its plan has no SUMMARY, and always when
/// unreadable.
fn detect_async_jobs(planning_dir: &Path, listings: &disk_status::PhaseListings) -> bool {
    let Ok(entries) = std::fs::read_dir(planning_dir.join("async-jobs")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        entry.file_type().is_ok_and(|kind| kind.is_file())
            && path.extension().is_some_and(|ext| ext == "json")
            && !job_plan_is_closed(&path, listings)
    })
}

/// `plan_id` is compared exactly, as gsd-core does; one that could name a file elsewhere is not
/// looked up.
fn job_plan_is_closed(path: &Path, listings: &disk_status::PhaseListings) -> bool {
    let manifest = disk_status::read_text_file(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    manifest
        .as_ref()
        .and_then(|manifest| manifest.get("plan_id")?.as_str())
        .filter(|id| !id.is_empty() && !id.contains(['/', '\\']))
        .is_some_and(|id| listings.any_dir_holds(&format!("{id}-SUMMARY.md")))
}

/// Uses [`backlog::count_backlog_dirs`], so the count matches the Backlog tab's rows.
pub fn count_backlog_items(planning_dir: &Path) -> u32 {
    backlog::count_backlog_dirs(planning_dir) as u32
}

/// Phases 8-12 verified, phase 13 part-way, and a stale phase-12 HANDOFF.
#[cfg(test)]
pub(crate) fn write_ttbook_phase13_fixture(planning: &Path) {
    use std::fs;
    fs::create_dir_all(planning).unwrap();
    fs::write(
        planning.join("ROADMAP.md"),
        include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-ROADMAP.md"),
    )
    .unwrap();
    fs::write(
        planning.join("STATE.md"),
        include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-STATE.md"),
    )
    .unwrap();
    fs::write(
        planning.join("HANDOFF.json"),
        include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-HANDOFF.json"),
    )
    .unwrap();
    for (num, slug) in [
        ("08", "a"),
        ("09", "b"),
        ("10", "c"),
        ("11", "d"),
        ("12", "e"),
    ] {
        let dir = planning.join("phases").join(format!("{num}-{slug}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{num}-01-PLAN.md")), "# plan\n").unwrap();
        fs::write(dir.join(format!("{num}-01-SUMMARY.md")), "# summary\n").unwrap();
        // Written last, so no SUMMARY is newer than it (a stale verification).
        fs::write(
            dir.join(format!("{num}-VERIFICATION.md")),
            "---\nstatus: passed\n---\n",
        )
        .unwrap();
    }
    let dir = planning.join("phases").join("13-f");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("13-01-PLAN.md"), "# plan\n").unwrap();
    fs::write(dir.join("13-02-PLAN.md"), "# plan\n").unwrap();
    fs::write(dir.join("13-01-SUMMARY.md"), "# summary\n").unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::format_phase_display;
    use std::fs;
    use tempfile::TempDir;

    const LEGACY: phase_num::PhaseIdConvention = phase_num::PhaseIdConvention::Legacy;

    fn pn(s: &str) -> phase_num::PhaseNum {
        phase_num::PhaseNum::parse(s).unwrap()
    }

    fn ts(s: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    fn set_mtime(path: &Path, when: chrono::DateTime<chrono::Utc>) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::from(when))
            .unwrap();
    }

    #[test]
    fn stale_handoff_phase_behind_regardless_of_times() {
        let t = ts("2026-09-25T00:00:00Z");
        assert_eq!(
            handoff_staleness(Some(&pn("12")), Some(t), Some(&pn("13")), Some(t)),
            Some(StaleHandoffReason::PhaseBehind)
        );
        // Handoff written long after STATE: still behind.
        assert_eq!(
            handoff_staleness(
                Some(&pn("12")),
                Some(ts("2026-12-01T00:00:00Z")),
                Some(&pn("13")),
                Some(t)
            ),
            Some(StaleHandoffReason::PhaseBehind)
        );
    }

    #[test]
    fn stale_handoff_state_newer_beyond_grace() {
        assert_eq!(
            handoff_staleness(
                Some(&pn("13")),
                Some(ts("2026-09-25T00:00:00Z")),
                Some(&pn("13")),
                Some(ts("2026-09-25T02:00:00Z"))
            ),
            Some(StaleHandoffReason::StateNewer)
        );
    }

    #[test]
    fn stale_handoff_state_newer_within_grace_is_current() {
        assert_eq!(
            handoff_staleness(
                Some(&pn("13")),
                Some(ts("2026-09-25T00:00:00Z")),
                Some(&pn("13")),
                Some(ts("2026-09-25T00:10:00Z"))
            ),
            None
        );
    }

    #[test]
    fn stale_handoff_phase_ahead_is_not_behind() {
        assert_eq!(
            handoff_staleness(
                Some(&pn("21")),
                Some(ts("2026-09-25T00:00:00Z")),
                Some(&pn("19")),
                Some(ts("2026-09-01T00:00:00Z"))
            ),
            None
        );
    }

    #[test]
    fn stale_handoff_no_inputs_is_current() {
        assert_eq!(handoff_staleness(None, None, None, None), None);
    }

    #[test]
    fn stale_handoff_both_rules_report_phase_behind() {
        assert_eq!(
            handoff_staleness(
                Some(&pn("7.1")),
                Some(ts("2026-01-01T00:00:00Z")),
                Some(&pn("08")),
                Some(ts("2026-09-01T00:00:00Z"))
            ),
            Some(StaleHandoffReason::PhaseBehind)
        );
    }

    #[test]
    fn handoff_phase_accepts_strings_numbers_and_prefixes() {
        use serde_json::json;
        assert_eq!(handoff_phase(&json!("12"), LEGACY), Some(pn("12")));
        assert_eq!(handoff_phase(&json!("04"), LEGACY), Some(pn("4")));
        assert_eq!(handoff_phase(&json!("18.1"), LEGACY), Some(pn("18.1")));
        assert_eq!(handoff_phase(&json!("Phase 12"), LEGACY), Some(pn("12")));
        assert_eq!(handoff_phase(&json!(12), LEGACY), Some(pn("12")));
        assert_eq!(handoff_phase(&json!("TBD"), LEGACY), None);
        assert_eq!(handoff_phase(&json!(null), LEGACY), None);
    }

    /// gsd-core #7010: a quoted YAML null `current_phase` is no phase, so no
    /// `Phase null` label is drawn and no phase number is carried.
    #[test]
    fn a_quoted_null_current_phase_draws_no_phase_null_label() {
        for value in ["\"null\"", "'~'", "\"NULL\"", "\"\"", "\"  \""] {
            let td = make_planning(&[(
                "STATE.md",
                &format!("---\nstatus: executing\ncurrent_phase: {value}\n---\n"),
            )]);
            let state = parse_project_state(&td.path().join(".planning"));
            assert_eq!(format_phase_display(&state), "P1: Unknown", "{value}");
            assert_eq!(state.state_md_phase_number, None, "{value}");
        }
        // The padded spelling reads its number.
        let td = make_planning(&[(
            "STATE.md",
            "---\nstatus: executing\ncurrent_phase: \" 12 \"\n---\n",
        )]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(format_phase_display(&state), "P12: Unknown");
        assert_eq!(state.state_md_phase_number, Some(pn("12")));
    }

    #[test]
    fn stale_handoff_json_phase_behind_state_is_not_paused() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: 13\n---\n",
            ),
            (
                "HANDOFF.json",
                "{\"phase\":\"12\",\"next_action\":\"Dispatch /gsd-discuss-phase 12\"}",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        let stale = state.stale_handoff.expect("stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::PhaseBehind);
        assert_eq!(stale.phase, Some(pn("12")));
        assert_eq!(stale.state_phase, Some(pn("13")));
    }

    /// A legacy `HANDOFF.json` naming no role, or `paused_at`, records a pause, stale or not.
    #[test]
    fn a_handoff_json_or_paused_at_records_a_pause_even_when_stale() {
        let pause = |files: &[(&str, &str)]| {
            let td = make_planning(files);
            parse_project_state(&td.path().join(".planning"))
        };
        let state = pause(&[
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: 13\n---\n",
            ),
            ("HANDOFF.json", "{\"phase\":\"12\",\"next_action\":\"x\"}"),
        ]);
        assert!(!state.paused, "the dashboard reads this handoff as stale");
        assert!(state.pause_recorded, "upstream still routes it to resume");

        let state = pause(&[("HANDOFF.json", "{\"next_action\":\"x\"}")]);
        assert!(state.pause_recorded);

        let state = pause(&[("HANDOFF.json", "  \n")]);
        assert!(
            !state.pause_recorded,
            "a whitespace-only handoff is a leftover"
        );

        let state = pause(&[(
            "STATE.md",
            "---\nstatus: executing\npaused_at: 2026-11-20\n---\n",
        )]);
        assert!(state.pause_recorded);

        let state = pause(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        assert!(!state.pause_recorded);
    }

    /// The launched session is new and role-less, so only its own handoff pauses it.
    #[test]
    fn pause_recorded_follows_session_ownership_of_gsd_core_v1_24_0() {
        let recorded = |files: &[(&str, &str)]| {
            let td = make_planning(files);
            parse_project_state(&td.path().join(".planning"))
        };
        for (body, expected) in [
            (r#"{"next_action":"x"}"#, true),
            ("{}", true),
            (r#"{"role_id":"reviewer","next_action":"x"}"#, false),
            (r#"{"role_id":"Not A Slug"}"#, true),
            (r#"{"role_id":7}"#, true),
            ("not json", false),
            ("[1,2]", false),
        ] {
            let state = recorded(&[("HANDOFF.json", body)]);
            assert_eq!(state.pause_recorded, expected, "legacy HANDOFF.json {body}");
        }
        // To the dashboard, a legacy file naming a role is a pause too.
        let state = recorded(&[(
            "HANDOFF.json",
            r#"{"role_id":"reviewer","next_action":"x"}"#,
        )]);
        assert!(state.paused && !state.pause_recorded);

        // Keyed handoffs pause the dashboard, not the router.
        for name in [
            "HANDOFF.sess-abc123.json",
            "HANDOFF.latest.reviewer.json",
            "HANDOFF.claimed.reviewer.sess-abc123.json",
        ] {
            let state = recorded(&[(name, r#"{"next_action":"x"}"#)]);
            assert!(!state.pause_recorded, "{name}");
            assert!(state.paused, "{name}");
            assert_eq!(state.pause_context.as_deref(), Some("x"), "{name}");
            assert!(state.stale_handoff.is_none(), "{name}");
        }

        let state = recorded(&[(
            "STATE.md",
            "---\nstatus: executing\npaused_at: 2026-11-20\n---\n",
        )]);
        assert!(state.pause_recorded);
    }

    fn parsed(files: &[(&str, &str)]) -> (TempDir, ProjectState) {
        let td = make_planning(files);
        let state = parse_project_state(&td.path().join(".planning"));
        (td, state)
    }

    /// The invariant every fold fixture keeps: a stale hint implies not paused.
    fn assert_stale_implies_not_paused(state: &ProjectState) {
        assert!(
            state.stale_handoff.is_none() || (!state.paused && state.pause_context.is_none()),
            "stale_handoff Some must imply !paused and no context"
        );
    }

    #[test]
    fn a_non_object_or_non_grammar_keyed_handoff_does_not_pause() {
        for (name, body) in [
            ("HANDOFF.s1.json", "[1]"),
            ("HANDOFF.s1.json", "not json"),
            ("HANDOFF.s1.json", ""),
            ("HANDOFF.s1.json.bak", r#"{"next_action":"x"}"#),
            ("HANDOFF.latest.json", r#"{"next_action":"x"}"#),
        ] {
            let (_td, state) = parsed(&[(name, body)]);
            assert!(!state.paused, "{name} {body:?}");
            assert!(state.stale_handoff.is_none(), "{name} {body:?}");
            assert!(!state.pause_recorded, "{name} {body:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_keyed_handoff_does_not_pause() {
        let td = make_planning(&[("elsewhere.txt", r#"{"next_action":"x"}"#)]);
        let planning = td.path().join(".planning");
        std::os::unix::fs::symlink(
            planning.join("elsewhere.txt"),
            planning.join("HANDOFF.s1.json"),
        )
        .unwrap();
        let state = parse_project_state(&planning);
        assert!(!state.paused);
        assert!(state.stale_handoff.is_none());
    }

    #[test]
    fn the_newest_current_handoff_speaks() {
        let at = |when: &str, action: &str| {
            format!(r#"{{"timestamp":"{when}","next_action":"{action}"}}"#)
        };
        // A keyed handoff written later than the legacy one speaks.
        let (_td, state) = parsed(&[
            ("HANDOFF.json", &at("2026-11-30T10:00:00Z", "legacy")),
            ("HANDOFF.s1.json", &at("2026-11-30T11:00:00Z", "keyed")),
        ]);
        assert_eq!(state.pause_context.as_deref(), Some("keyed"));
        // Swapped: the legacy one speaks.
        let (_td, state) = parsed(&[
            ("HANDOFF.json", &at("2026-11-30T11:00:00Z", "legacy")),
            ("HANDOFF.s1.json", &at("2026-11-30T10:00:00Z", "keyed")),
        ]);
        assert_eq!(state.pause_context.as_deref(), Some("legacy"));
        // Equal timestamps: the legacy pair wins.
        let (_td, state) = parsed(&[
            ("HANDOFF.json", &at("2026-11-30T10:00:00Z", "legacy")),
            ("HANDOFF.s1.json", &at("2026-11-30T10:00:00Z", "keyed")),
        ]);
        assert_eq!(state.pause_context.as_deref(), Some("legacy"));
        // Two keyed files with equal timestamps: the byte-order-first name.
        let (_td, state) = parsed(&[
            ("HANDOFF.s2.json", &at("2026-11-30T10:00:00Z", "second")),
            ("HANDOFF.s1.json", &at("2026-11-30T10:00:00Z", "first")),
        ]);
        assert_eq!(state.pause_context.as_deref(), Some("first"));
        assert!(state.paused);
        assert_stale_implies_not_paused(&state);
    }

    #[test]
    fn a_keyed_handoff_is_judged_stale_on_its_own() {
        let state_md = (
            "STATE.md",
            "---\nstatus: executing\ncurrent_phase: 13\n---\n",
        );
        // Stale alone: not paused, hint names the keyed handoff.
        let (_td, state) = parsed(&[
            state_md,
            ("HANDOFF.s1.json", r#"{"phase":"12","next_action":"old"}"#),
        ]);
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        let stale = state.stale_handoff.clone().expect("stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::PhaseBehind);
        assert_eq!(stale.phase, Some(pn("12")));
        assert!(!state.legacy_handoff_stale, "no legacy handoff");
        assert_stale_implies_not_paused(&state);

        // A current keyed handoff beside it pauses and clears the hint.
        let (_td, state) = parsed(&[
            state_md,
            ("HANDOFF.s1.json", r#"{"phase":"12","next_action":"old"}"#),
            ("HANDOFF.s2.json", r#"{"phase":"13","next_action":"now"}"#),
        ]);
        assert!(state.paused);
        assert_eq!(state.pause_context.as_deref(), Some("now"));
        assert!(state.stale_handoff.is_none());
        assert_stale_implies_not_paused(&state);

        // Two stale candidates: the hint carries the newer one's written time.
        let (_td, state) = parsed(&[
            state_md,
            (
                "HANDOFF.json",
                r#"{"phase":"11","timestamp":"2026-11-01T00:00:00Z"}"#,
            ),
            (
                "HANDOFF.s1.json",
                r#"{"phase":"12","timestamp":"2026-11-02T00:00:00Z"}"#,
            ),
        ]);
        assert!(!state.paused);
        let stale = state.stale_handoff.clone().expect("stale handoff");
        assert_eq!(stale.written, Some(ts("2026-11-02T00:00:00Z")));
        assert!(state.legacy_handoff_stale);
        assert_stale_implies_not_paused(&state);
    }

    #[test]
    fn a_stale_legacy_handoff_stays_flagged_when_a_current_keyed_one_pauses() {
        let (_td, state) = parsed(&[
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: 13\n---\n",
            ),
            ("HANDOFF.json", r#"{"phase":"12","next_action":"old"}"#),
            (
                "HANDOFF.latest.reviewer.json",
                r#"{"phase":"13","next_action":"now"}"#,
            ),
        ]);
        assert!(state.paused);
        assert!(state.stale_handoff.is_none());
        assert!(state.legacy_handoff_stale);
        assert_stale_implies_not_paused(&state);

        let (_td, state) = parsed(&[
            ("HANDOFF.json", r#"{"next_action":"current"}"#),
            ("HANDOFF.s1.json", r#"{"next_action":"x"}"#),
        ]);
        assert!(!state.legacy_handoff_stale, "a current legacy file");
        let (_td, state) = parsed(&[("HANDOFF.s1.json", r#"{"next_action":"x"}"#)]);
        assert!(!state.legacy_handoff_stale, "no legacy file");
    }

    #[test]
    fn only_the_first_64_keyed_names_are_read() {
        let mut files: Vec<(String, String)> = (0..64)
            .map(|i| (format!("HANDOFF.a{i:02}.json"), "[]".to_string()))
            .collect();
        files.push((
            "HANDOFF.b.json".to_string(),
            r#"{"next_action":"late"}"#.to_string(),
        ));
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_str()))
            .collect();
        let td = make_planning(&refs);
        let planning = td.path().join(".planning");
        // `b` is the 65th name: beyond the bound, never read.
        let state = parse_project_state(&planning);
        assert!(!state.paused, "the 65th name is not read");

        // Dropping one refused name brings it into the first 64.
        fs::remove_file(planning.join("HANDOFF.a63.json")).unwrap();
        let state = parse_project_state(&planning);
        assert!(state.paused);
        assert_eq!(state.pause_context.as_deref(), Some("late"));

        // The legacy pair is read outside the bound.
        fs::write(planning.join("HANDOFF.b.json"), "[]").unwrap();
        fs::write(planning.join("HANDOFF.a63.json"), "[]").unwrap();
        fs::write(planning.join("HANDOFF.json"), r#"{"next_action":"legacy"}"#).unwrap();
        let state = parse_project_state(&planning);
        assert!(state.paused);
        assert_eq!(state.pause_context.as_deref(), Some("legacy"));
    }

    /// A FIFO `HANDOFF.json` must not park the reader: `inbox` and `status` parse every project.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_handoff_json_fifo_does_not_block_the_parse_and_records_no_pause() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let planning = td.path().join(".planning");
        mkfifo(&planning.join("HANDOFF.json"));
        let state = within_5s(move || parse_project_state(&planning));
        assert!(!state.pause_recorded);
        assert!(!state.paused);
    }

    /// The parse reads projects that belong to somebody else, so no file name in one may
    /// park it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_under_any_name_the_parse_reads_does_not_block_it() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        const STATE: (&str, &str) = ("STATE.md", "---\nstatus: executing\n---\n");
        const ROADMAP: (&str, &str) = ("ROADMAP.md", "# Roadmap\n\n- [ ] **Phase 1: Alpha** - x\n");
        const ITEM: &str = "999.1-idea";
        for name in [
            "STATE.md",
            "ROADMAP.md",
            "HANDOFF.md",
            ".continue-here.md",
            "config.json",
            "QUEUE.md",
            "meta-manager/QUEUE.md",
            "active-workstream",
            "workstreams/alpha/milestone.lock",
            "phases/999.1-idea/notes.md",
            "async-jobs/job.json",
        ] {
            println!("{name}");
            let mut files = vec![STATE, ROADMAP, ("workstreams/alpha/STATE.md", STATE.1)];
            files.retain(|(file, _)| *file != name);
            let td = make_planning(&files);
            let planning = td.path().join(".planning");
            fs::create_dir_all(planning.join(name).parent().unwrap()).unwrap();
            mkfifo(&planning.join(name));
            within_5s(move || {
                parse_project_state(&planning);
                queue_md::load_queue(&planning);
                backlog::parse_backlog_items(&planning);
                backlog::load_backlog_content(&planning, ITEM);
                backlog::backlog_dispatch_entry(&planning, ITEM);
                backlog::backlog_edit_target(&planning, ITEM, None);
            });
        }

        // A custom-naming project reads both documents for its identity too.
        for name in ["STATE.md", "ROADMAP.md"] {
            println!("custom naming, {name}");
            let td = make_planning(&[("config.json", r#"{"phase_naming":"custom"}"#)]);
            let planning = td.path().join(".planning");
            mkfifo(&planning.join(name));
            assert!(within_5s(move || {
                phase_identity::IdentityContext::load(&planning).is_custom()
            }));
        }

        println!("the defaults file");
        let td = TempDir::new().unwrap();
        let defaults = td.path().join("defaults.json");
        mkfifo(&defaults);
        assert!(within_5s(move || config_json::load_config_file(&defaults)).is_err());
    }

    #[test]
    fn a_state_md_above_one_mib_still_loads() {
        let state_md = format!("---\nstatus: executing\n---\n{}", "x".repeat((1 << 20) + 1));
        let td = make_planning(&[("STATE.md", &state_md), (".continue-here.md", "resume\n")]);
        let planning = td.path().join(".planning");
        let state = parse_project_state(&planning);
        assert_eq!(state.status, "executing");
        assert!(state.continue_here_present);

        let marker = fs::File::create(planning.join(".continue-here.md")).unwrap();
        marker.set_len((1 << 20) + 1).unwrap();
        assert!(parse_project_state(&planning).continue_here_present);
    }

    #[test]
    fn a_root_marker_stops_the_router_unless_it_is_absent_or_blank() {
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let planning = td.path().join(".planning");
        let present = || parse_project_state(&planning).continue_here_present;
        assert!(!present(), "absent");
        let above_the_limit = vec![b'x'; (1 << 20) + 1];
        for (content, wanted) in [
            (&b"resume here\n"[..], true),
            (&above_the_limit, true),
            (b"resume \xff\n", true),
            (b"", false),
            (b" \n\t\n", false),
        ] {
            fs::write(planning.join(".continue-here.md"), content).unwrap();
            assert_eq!(present(), wanted, "{} bytes", content.len());
        }
    }

    #[test]
    fn a_project_without_a_planning_folder_has_no_root_marker() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        assert!(!parse_project_state(&planning).continue_here_present);
        fs::write(&planning, "a file").unwrap();
        assert!(!parse_project_state(&planning).continue_here_present);
    }

    #[test]
    fn a_blank_behind_the_opening_line_of_state_md_costs_neither_status_nor_pause() {
        let td = make_planning(&[(
            "STATE.md",
            "--- \nstatus: executing\npaused_at: \"2026-01-01T00:00:00Z\"\n---\n# State\n",
        )]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.status, "executing");
        assert!(state.pause_recorded);
        assert!(!state.state_md_unreadable);
    }

    #[test]
    fn stale_handoff_json_timestamp_older_than_state_is_not_paused() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: 12\nlast_updated: \"2026-09-25T22:34:52.070Z\"\n---\n",
            ),
            (
                "HANDOFF.json",
                "{\"phase\":\"12\",\"timestamp\":\"2026-09-24T21:30:00-05:00\",\"next_action\":\"x\"}",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        let stale = state.stale_handoff.expect("stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::StateNewer);
        assert_eq!(stale.written, Some(ts("2026-09-25T02:30:00Z")));
    }

    #[test]
    fn current_handoff_json_timestamp_after_state_still_pauses() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: 12\nlast_updated: \"2026-09-25T22:34:52.070Z\"\n---\n",
            ),
            (
                "HANDOFF.json",
                "{\"phase\":\"12\",\"timestamp\":\"2026-09-26T08:00:00Z\",\"next_action\":\"Resume 12-04\"}",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert_eq!(state.pause_context.as_deref(), Some("Resume 12-04"));
        assert!(state.stale_handoff.is_none());
    }

    #[test]
    fn stale_handoff_json_without_timestamp_falls_back_to_mtime() {
        let state_md = "---\nstatus: executing\nlast_updated: \"2026-01-01T00:00:00Z\"\n---\n";
        let td = make_planning(&[
            ("STATE.md", state_md),
            ("HANDOFF.json", "{\"next_action\":\"Resume\"}"),
        ]);
        let planning = td.path().join(".planning");
        // Natural (now) mtime: after STATE, so still a current pause.
        let state = parse_project_state(&planning);
        assert!(state.paused);
        assert!(state.stale_handoff.is_none());

        set_mtime(&planning.join("HANDOFF.json"), ts("2020-01-01T00:00:00Z"));
        let state = parse_project_state(&planning);
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        let stale = state.stale_handoff.expect("stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::StateNewer);
        assert_eq!(stale.written, Some(ts("2020-01-01T00:00:00Z")));
    }

    #[test]
    fn stale_handoff_md_uses_mtime() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nstatus: executing\nlast_updated: \"2026-01-01T00:00:00Z\"\n---\n",
            ),
            ("HANDOFF.md", "# Handoff\n\nPick up at plan 14-02\n"),
        ]);
        let planning = td.path().join(".planning");
        set_mtime(&planning.join("HANDOFF.md"), ts("2020-01-01T00:00:00Z"));
        let state = parse_project_state(&planning);
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        assert_eq!(
            state.stale_handoff.map(|s| s.reason),
            Some(StaleHandoffReason::StateNewer)
        );
    }

    fn disk(status: disk_status::DiskStatus) -> disk_status::DiskInference {
        disk_status::DiskInference {
            status,
            ..Default::default()
        }
    }

    #[test]
    fn phase_is_done_reads_disk_then_checkbox() {
        use disk_status::DiskStatus as S;
        let mut map = HashMap::new();
        for (id, st) in [
            ("1", S::Executed),
            ("2", S::Complete),
            ("3", S::Partial),
            ("4", S::Planned),
            ("5", S::NoDirectory),
        ] {
            map.insert(id.to_string(), disk(st));
        }
        assert!(phase_is_done("1", false, &map));
        assert!(phase_is_done("2", false, &map));
        assert!(!phase_is_done("3", true, &map));
        assert!(!phase_is_done("4", true, &map));
        // NoDirectory and a missing entry fall back to the checkbox.
        assert!(phase_is_done("5", true, &map));
        assert!(!phase_is_done("5", false, &map));
        assert!(phase_is_done("6", true, &map));
        assert!(!phase_is_done("6", false, &map));
        // The marker still ranks Current above Done.
        assert_eq!(
            PhaseMarker::decide("1", false, &map, &pn("1")),
            PhaseMarker::Current
        );
        assert_eq!(
            PhaseMarker::decide("1", false, &map, &pn("9")),
            PhaseMarker::Done
        );
        assert_eq!(
            PhaseMarker::decide("3", true, &map, &pn("9")),
            PhaseMarker::Future
        );
    }

    #[test]
    fn human_needed_verification_still_counts_as_done() {
        // HumanNeeded is a verification outcome on an Executed phase.
        let mut map = HashMap::new();
        map.insert(
            "1".to_string(),
            disk_status::DiskInference {
                status: disk_status::DiskStatus::Executed,
                verification_status: disk_status::VerificationStatus::HumanNeeded,
                ..Default::default()
            },
        );
        assert!(phase_is_done("1", false, &map));
    }

    #[test]
    fn ttbook_phase13_phase_progress_is_5_of_6() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write_ttbook_phase13_fixture(&planning);
        let state = parse_project_state(&planning);
        assert_eq!((state.completed_phases, state.total_phases), (4, 6));
        // Future milestones' placeholders exist but are out of scope.
        assert_eq!(state.planned_phases.len(), 5);
        assert_eq!(state.roadmap_entries().len(), 11);
        assert!(state
            .planned_phases
            .iter()
            .all(|p| !state.in_current_milestone(&p.number)));
        assert_eq!(state.phase_progress(), PhaseProgress { done: 5, total: 6 });
    }

    #[test]
    fn a_finished_milestone_whose_last_phase_is_current_reads_n_of_n() {
        let roadmap = "# Roadmap\n\n## Phases\n\n\
                       - [x] **Phase 1: One** - a\n\
                       - [x] **Phase 2: Two** - b\n";
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nstatus: verifying\ncurrent_phase: 2\n---\n",
            ),
            ("ROADMAP.md", roadmap),
            ("phases/01-one/01-01-PLAN.md", "# p\n"),
            ("phases/01-one/01-01-SUMMARY.md", "# s\n"),
            ("phases/02-two/02-01-PLAN.md", "# p\n"),
            ("phases/02-two/02-01-SUMMARY.md", "# s\n"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.phases.len(), 2);
        assert_eq!(state.phase_marker(&state.phases[1]), PhaseMarker::Current);
        assert_eq!(state.phase_progress(), PhaseProgress { done: 2, total: 2 });
    }

    #[test]
    fn phase_progress_falls_back_to_bookkeeping_without_roadmap_phases() {
        let state = ProjectState {
            completed_phases: 7,
            total_phases: 5,
            ..Default::default()
        };
        assert_eq!(state.phase_progress(), PhaseProgress { done: 5, total: 5 });
        let state = ProjectState {
            completed_phases: 2,
            total_phases: 5,
            ..Default::default()
        };
        assert_eq!(state.phase_progress(), PhaseProgress { done: 2, total: 5 });
    }

    #[test]
    fn a_roadmap_without_milestones_counts_every_phase() {
        let roadmap = "# Roadmap\n\n## Phases\n\n\
                       - [x] **Phase 1: One** - a\n\
                       - [ ] **Phase 2: Two** - b\n\
                       - [ ] **Phase 3: Three** - c\n";
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("ROADMAP.md", roadmap),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.milestones.is_empty());
        assert_eq!(state.phase_progress(), PhaseProgress { done: 1, total: 3 });
    }

    #[test]
    fn ttbook_phase13_fixture_handoff_is_stale_phase_behind() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write_ttbook_phase13_fixture(&planning);
        let state = parse_project_state(&planning);
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
        let stale = state.stale_handoff.expect("stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::PhaseBehind);
        assert_eq!(stale.phase, Some(pn("12")));
        assert_eq!(stale.state_phase, Some(pn("13")));
    }

    /// `files` are relative to `.planning/`; keep the returned TempDir alive.
    fn make_planning(files: &[(&str, &str)]) -> TempDir {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(&planning).unwrap();
        for (rel, content) in files {
            let path = planning.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, content).unwrap();
        }
        td
    }

    #[test]
    fn folder_presence_is_folder_missing_when_root_is_gone() {
        let td = TempDir::new().unwrap();
        let gone = td.path().join("never-created");
        let state = parse_project_state(&gone.join(".planning"));
        assert_eq!(state.presence, ProjectPresence::FolderMissing);
        assert_eq!(state.status, "unknown");
        assert_eq!(state.project_root, gone);
    }

    #[test]
    fn folder_presence_is_no_planning_when_root_exists_without_planning() {
        let td = TempDir::new().unwrap();
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.presence, ProjectPresence::NoPlanning);
    }

    #[test]
    fn parse_project_state_with_detects_a_project_local_gsd_install() {
        use gsd_install::{
            DetectedInstall, GsdInstallStatus, GsdVersion, InstallRoots, InstallRuntime,
            InstallScope, InstalledVersion,
        };
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let core = td.path().join(".claude/gsd-core");
        std::fs::create_dir_all(&core).unwrap();
        // The installer writes the bare version with no trailing newline.
        std::fs::write(core.join("VERSION"), config_json::GSD_CORE_SYNCED_VERSION).unwrap();

        let state =
            parse_project_state_with(&td.path().join(".planning"), &InstallRoots::default());
        assert_eq!(
            state.gsd_install,
            GsdInstallStatus::Found(DetectedInstall {
                runtime: InstallRuntime::Claude,
                scope: InstallScope::ProjectLocal,
                gsd_core_dir: core,
                version: InstalledVersion::Parsed(
                    GsdVersion::parse(config_json::GSD_CORE_SYNCED_VERSION).unwrap()
                ),
            })
        );
    }

    #[test]
    fn folder_presence_is_present_for_a_real_planning_dir() {
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.presence, ProjectPresence::Present);
    }

    #[test]
    fn test_frontmatter_current_phase_name_flows_into_state() {
        let td = make_planning(&[(
            "STATE.md",
            "---\nstatus: executing\ncurrent_phase: 14\ncurrent_phase_name: Live State\ncurrent_plan: \"0.3\"\n---\n",
        )]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.current_phase_name, "Live State");
        // The label prefers the explicit frontmatter phase name.
        assert_eq!(format_phase_display(&state), "Live State");
        assert_eq!(state.project_root, td.path());
    }

    #[test]
    fn test_frontmatter_current_phase_number_fallback() {
        // Only current_phase present (no name): the label carries the number.
        let td = make_planning(&[(
            "STATE.md",
            "---\nstatus: executing\ncurrent_phase: 14\n---\n",
        )]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(format_phase_display(&state), "P14: Unknown");
    }

    #[test]
    fn test_progress_table_overrides_frontmatter_counts() {
        let state_md = "---\nstatus: executing\nprogress:\n  total_phases: 9\n  completed_phases: 9\n  total_plans: 20\n  completed_plans: 20\n---\n";
        let roadmap = "## Progress\n\n| Phase | Plans Complete | Status | Completed |\n| --- | --- | --- | --- |\n| 1. Alpha | 2/2 | Complete | ✅ |\n| 2. Beta | 1/3 | In Progress | |\n";
        let td = make_planning(&[("STATE.md", state_md), ("ROADMAP.md", roadmap)]);
        let state = parse_project_state(&td.path().join(".planning"));
        // The ## Progress table is authoritative and overrides the frontmatter.
        assert_eq!(state.total_phases, 2);
        assert_eq!(state.completed_phases, 1);
        assert_eq!(state.total_plans, 5);
        assert_eq!(state.completed_plans, 3);
    }

    const ROADMAP_5165: &str = "# Roadmap\n\n## Milestones\n\n\
        - \u{2705} **v1.0 Alpha** - Phases 1-2\n\
        - \u{1F6A7} **v1.1 Beta** - Phases 3-4 (in progress)\n\n\
        ## Progress\n\n\
        | Phase | Milestone | Plans Complete | Status | Completed |\n\
        | --- | --- | --- | --- | --- |\n\
        | 1. A | v1.0 | 2/2 | Complete | x |\n\
        | 2. B | v1.0 | 3/3 | Complete | x |\n\
        | 3. C | v1.1 | 1/1 | Complete | x |\n\
        | 4. D | v1.1 | 0/2 | Planned | |\n";

    fn state_md_5165(milestone_line: &str) -> String {
        format!(
            "---\n{milestone_line}status: executing\nprogress:\n  total_phases: 9\n  completed_phases: 9\n  total_plans: 20\n  completed_plans: 20\n---\n"
        )
    }

    #[test]
    fn progress_5165_milestone_grouped_roadmap_counts_only_the_current_milestone() {
        // STATE.md names the milestone: its rows alone are counted.
        let td = make_planning(&[
            ("STATE.md", &state_md_5165("milestone: v1.1\n")),
            ("ROADMAP.md", ROADMAP_5165),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.total_phases, 2);
        assert_eq!(state.completed_phases, 1);
        assert_eq!(state.total_plans, 3);
        assert_eq!(state.completed_plans, 1);

        // STATE.md lacks `milestone:`: the roadmap's in-progress milestone fills in.
        let td = make_planning(&[
            ("STATE.md", &state_md_5165("")),
            ("ROADMAP.md", ROADMAP_5165),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.milestone, "v1.1 Beta");
        assert_eq!(state.total_phases, 2);
        assert_eq!(state.completed_phases, 1);
        assert_eq!(state.total_plans, 3);
        assert_eq!(state.completed_plans, 1);

        // A milestone the table has no row for keeps the frontmatter counts.
        let td = make_planning(&[
            ("STATE.md", &state_md_5165("milestone: v9\n")),
            ("ROADMAP.md", ROADMAP_5165),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.total_phases, 9);
        assert_eq!(state.completed_phases, 9);
        assert_eq!(state.total_plans, 20);
        assert_eq!(state.completed_plans, 20);
    }

    #[test]
    fn parse_project_state_reads_roadmap_milestones() {
        let roadmap = "# Roadmap\n\n## Milestones\n\n\
            - 🚧 **v2.0 Next** - Phases 1-3 (in progress)\n\n\
            ## Phases\n\n- [ ] **Phase 1: Alpha** - a\n";
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("ROADMAP.md", roadmap),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.milestones.len(), 1);
        assert_eq!(
            state.milestones[0].label.as_raw_for_logic_only(),
            "v2.0 Next"
        );
        assert!(state.milestones[0].contains("1"));
    }

    /// `#### Build phase N` headings reach `planned_phases`, never `phases`.
    #[test]
    fn parse_project_state_reads_planned_build_phases() {
        let td = make_planning(&[
            (
                "STATE.md",
                include_str!("../../tests/fixtures/roadmaps/ttbook-STATE.md"),
            ),
            (
                "ROADMAP.md",
                include_str!("../../tests/fixtures/roadmaps/ttbook-ROADMAP.md"),
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        let gsd: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(gsd, ["8", "9", "10", "11", "12", "13"]);
        let planned: Vec<&str> = state
            .planned_phases
            .iter()
            .map(|p| p.number.as_str())
            .collect();
        assert_eq!(planned, ["14", "15", "16", "17", "18"]);
    }

    /// Closed-milestone collapses reach `shipped_phases` only.
    #[test]
    fn parse_project_state_keeps_shipped_phases_out_of_the_gsd_facing_state() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nmilestone: v2.0\nstatus: executing\ncurrent_phase: 13\n---\n# Project State\n",
            ),
            (
                "ROADMAP.md",
                include_str!("../../tests/fixtures/roadmap-shapes/v1-era-ROADMAP.md"),
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        let gsd: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(gsd, ["12", "13", "13.1", "14", "16"]);
        let shipped: Vec<&str> = state
            .shipped_phases
            .iter()
            .map(|p| p.number.as_str())
            .collect();
        assert_eq!(
            shipped,
            ["1", "2", "2.1", "3", "4", "5", "6", "07", "08", "9", "10", "11"]
        );
        assert_eq!(state.current_phase_number, phase_num::PhaseNum::parse("13"));
        for p in &state.shipped_phases {
            assert!(
                !state.phase_disk_statuses.contains_key(&p.number),
                "shipped {} was disk-inferred",
                p.number
            );
        }
        assert_eq!(state.phase_progress().total, 5);
    }

    #[test]
    fn a_ticked_phase_without_a_directory_is_not_the_frontier() {
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "ROADMAP.md",
                "# Roadmap\n\n- [x] **Phase 1: Alpha** - skipped\n- [ ] **Phase 2: Beta** - open\n",
            ),
            ("phases/02-beta/02-01-PLAN.md", "# Plan\n"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.current_phase_number, phase_num::PhaseNum::parse("2"));
        assert_eq!(
            Some(state.active_phase_number()),
            phase_num::PhaseNum::parse("2")
        );
    }

    /// After `--reset-phase-numbers`, an archived `[x] Phase 1` never completes the current `Phase
    /// 1`.
    #[test]
    fn a_renumbered_current_phase_is_not_completed_by_its_shipped_namesake() {
        let td = make_planning(&[
            (
                "STATE.md",
                "---\nmilestone: v2.0\nstatus: executing\n---\n# Project State\n",
            ),
            ("ROADMAP.md", RENUMBERED_ROADMAP),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.phases.len(), 1);
        assert_eq!(state.phases[0].name, "New One");
        assert!(!state.phases[0].completed);
        assert_eq!(state.shipped_phases.len(), 1);
        assert_eq!(state.shipped_phases[0].name, "Old One");
        assert!(state.shipped_phases[0].completed);
        // Both milestones declare phase 1; the open one is the current one's.
        assert!(state.in_current_milestone("1"));
        assert_eq!(state.phase_progress(), PhaseProgress { done: 0, total: 1 });
    }

    /// A shipped milestone's range holds the live phases, and the current milestone has
    /// none of its own.
    #[test]
    fn open_phases_in_a_shipped_range_count_while_the_current_milestone_names_none() {
        let numbers_with = |state_milestone: &str, bullets: &str, phases: &str, dir: &str| {
            let state_md = format!("---\n{state_milestone}status: executing\n---\n");
            let roadmap = format!("# Roadmap\n\n## Milestones\n\n{bullets}\n## Phases\n\n{phases}");
            let td = make_planning(&[("STATE.md", &state_md), ("ROADMAP.md", &roadmap)]);
            fs::create_dir_all(td.path().join(".planning").join(dir)).unwrap();
            let state = parse_project_state(&td.path().join(".planning"));
            state
                .current_milestone_phases()
                .iter()
                .map(|p| p.number.clone())
                .collect::<Vec<_>>()
        };
        let numbers = |state: &str, bullets: &str, phases: &str| {
            numbers_with(state, bullets, phases, "phases")
        };
        let v1 = "- \u{2705} **v1.0 Old** - Phases 1-2 (shipped)\n";
        let v2 = "- \u{1F6A7} **v2.0 New** - Phases 3-4 (in progress)\n";
        let v3 = "- \u{1F4CB} **v3.0 Later** - Phases 1-2 (planned)\n";
        let open = "- [x] **Phase 1: A** - a\n- [ ] **Phase 2: B** - b\n";
        let done = "- [x] **Phase 1: A** - a\n- [x] **Phase 2: B** - b\n";
        let own = "- [ ] **Phase 3: C** - c\n";
        let state = "milestone: v2.0\n";
        assert_eq!(numbers(state, v1, open), ["1", "2"]);
        assert_eq!(
            numbers_with(state, v1, open, "milestones/v1.0-phases/01-a"),
            ["2"],
            "phase 1 shipped"
        );
        assert_eq!(numbers(state, v1, done), [""; 0], "nothing is open");
        assert_eq!(numbers("", v1, open), [""; 0], "no current milestone");
        assert_eq!(numbers(state, v3, open), [""; 0], "a planned milestone");
        assert_eq!(
            numbers(state, &format!("{v1}{v2}"), &format!("{open}{own}")),
            ["3"],
            "the current milestone has phases"
        );
    }

    /// A roadmap renumbered by GSD's `--reset-phase-numbers`: the shipped
    /// v1.0 and the current v2.0 both have a `Phase 1`.
    const RENUMBERED_ROADMAP: &str = "# Roadmap\n\n## Milestones\n\n\
        - \u{2705} **v1.0 Old** - Phases 1-1 (shipped 2026-01-01)\n\
        - \u{1F6A7} **v2.0 New** - Phases 1-1 (in progress)\n\n\
        ## Phases\n\n<details>\n\
        <summary>\u{2705} v1.0 Old (Phases 1-1) - SHIPPED 2026-01-01</summary>\n\n\
        - [x] Phase 1: Old One (2/2 plans) \u{2014} completed 2026-01-01\n\n</details>\n\n\
        - [ ] **Phase 1: New One** - fresh\n\n## Phase Details\n\n### Phase 1: New One\n\n\
        **Depends on**: Nothing\n";

    /// `milestone_name` written after the `progress:` block still reaches `ProjectState`.
    #[test]
    fn parse_project_state_reads_milestone_name_after_progress() {
        let td = make_planning(&[
            (
                "STATE.md",
                include_str!("../../tests/fixtures/roadmaps/sentriq-STATE.md"),
            ),
            (
                "ROADMAP.md",
                include_str!("../../tests/fixtures/roadmaps/sentriq-ROADMAP.md"),
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.milestone, "v0.12");
        assert_eq!(
            state
                .milestone_name
                .as_ref()
                .map(|m| m.as_raw_for_logic_only()),
            Some("Actuation Routines")
        );

        let td = make_planning(&[(
            "STATE.md",
            "---\nstatus: executing\nmilestone_name: \n---\n",
        )]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.milestone_name, None, "an empty value is no name");
    }

    #[test]
    fn parse_project_state_reads_phase_goals() {
        let td = make_planning(&[
            (
                "STATE.md",
                include_str!("../../tests/fixtures/roadmaps/daily-vow-STATE.md"),
            ),
            (
                "ROADMAP.md",
                include_str!("../../tests/fixtures/roadmaps/daily-vow-ROADMAP.md"),
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        let goal = state.phase_goals.get("23").expect("phase 23 has a goal");
        assert!(goal
            .as_raw_for_logic_only()
            .starts_with("(sanitised) The user can see"));
        assert_eq!(state.phase_goals.len(), 6);
    }

    /// A letter-suffixed phase id (gsd-core #4830) reads end to end.
    #[test]
    fn letter_suffixed_phase_reads_end_to_end() {
        let roadmap = "# Roadmap\n\n## Phases\n\n\
            - [ ] **Phase 12A: Twelve** - twelve\n\
            - [ ] **Phase 23A.1.2: Letter** - letter\n\n\
            ## Phase Details\n\n\
            ### Phase 12A: Twelve\n\n\
            **Goal**: twelve goal\n\n\
            ### Phase 23A.1.2: Letter\n\n\
            **Goal**: letter-suffixed goal\n\
            **Depends on**: Phase 12A\n\n\
            Plans:\n\
            - [x] 23A.1.2-01-PLAN.md — one\n";
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("ROADMAP.md", roadmap),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        let phase = state
            .roadmap_phase("23A.1.2")
            .expect("the letter-suffixed phase is a roadmap row");
        assert_eq!(phase.name, "Letter");
        assert_eq!((phase.total_plans, phase.completed_plans), (1, 1));
        assert_eq!(phase.depends_on, ["12A"]);
        assert_eq!(
            state
                .phase_goals
                .get("23A.1.2")
                .map(|g| g.as_raw_for_logic_only()),
            Some("letter-suffixed goal")
        );
    }

    #[test]
    fn test_no_progress_table_uses_frontmatter_counts() {
        let state_md = "---\nstatus: executing\nprogress:\n  total_phases: 4\n  completed_phases: 2\n  total_plans: 8\n  completed_plans: 5\n---\n";
        let roadmap = "# Roadmap\n\n- [ ] **Phase 1: Alpha** - no progress table\n";
        let td = make_planning(&[("STATE.md", state_md), ("ROADMAP.md", roadmap)]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.total_phases, 4);
        assert_eq!(state.completed_phases, 2);
        assert_eq!(state.total_plans, 8);
        assert_eq!(state.completed_plans, 5);
    }

    #[test]
    fn test_async_jobs_sets_external_job_waiting() {
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("async-jobs/job1.json", "{\"id\":\"job1\"}"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.external_job_waiting);
    }

    #[test]
    fn a_job_whose_plan_has_its_summary_is_not_waited_for() {
        const SUMMARY: &str = "phases/02-build/02-01-SUMMARY.md";
        const ARCHIVED: &str = "milestones/v1.0-phases/02-build/02-01-SUMMARY.md";
        const FINISHED: &str = r#"{"plan_id":"02-01","status":"done"}"#;
        const OPEN: &str = r#"{"plan_id":"02-02"}"#;
        let waiting = |summary: &str, manifests: &[&str]| {
            let names: Vec<String> = (0..manifests.len())
                .map(|i| format!("async-jobs/{i}.json"))
                .collect();
            let mut files = vec![
                ("STATE.md", "---\nstatus: executing\n---\n"),
                (summary, "# Summary\n"),
            ];
            files.extend(
                names
                    .iter()
                    .map(String::as_str)
                    .zip(manifests.iter().copied()),
            );
            let td = make_planning(&files);
            parse_project_state(&td.path().join(".planning")).external_job_waiting
        };

        assert!(!waiting(SUMMARY, &[FINISHED]), "an active phase");
        assert!(!waiting(ARCHIVED, &[FINISHED]), "an archived phase");
        assert!(waiting(SUMMARY, &[OPEN]), "no SUMMARY of its plan");
        assert!(waiting(SUMMARY, &[FINISHED, OPEN]), "one of two is open");
        assert!(waiting(SUMMARY, &["not json"]), "not JSON");
        assert!(waiting(SUMMARY, &["{}"]), "no plan_id");
        assert!(waiting(SUMMARY, &[r#"{"plan_id":""}"#]), "an empty plan_id");
        assert!(
            waiting(SUMMARY, &[r#"{"plan_id":"../02-build/02-01"}"#]),
            "a path separator"
        );
    }

    #[test]
    fn test_no_async_jobs_means_not_waiting() {
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.external_job_waiting);
    }

    #[test]
    fn test_handoff_md_non_empty_sets_paused() {
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "HANDOFF.md",
                "# Handoff\n\nPick up at plan 14-02\n\nmore detail\n",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert_eq!(
            state.pause_context.as_deref(),
            Some("Pick up at plan 14-02")
        );
    }

    #[test]
    fn test_handoff_json_non_empty_sets_paused_with_context() {
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "HANDOFF.json",
                "{\"next_action\":\"Run /gsd-execute-phase 14\"}",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert_eq!(
            state.pause_context.as_deref(),
            Some("Run /gsd-execute-phase 14")
        );
    }

    #[test]
    fn a_handoff_md_with_frontmatter_pauses_with_its_first_line() {
        for (text, context) in [
            (
                "---\nstatus: paused\n---\n\n# Handoff\n\nResume at step 3\n",
                Some("Resume at step 3"),
            ),
            ("---\nstatus: paused\n---\n", None),
        ] {
            let td = make_planning(&[
                ("STATE.md", "---\nstatus: executing\n---\n"),
                ("HANDOFF.md", text),
            ]);
            let state = parse_project_state(&td.path().join(".planning"));
            assert!(state.paused, "{text:?}");
            assert_eq!(state.pause_context.as_deref(), context, "{text:?}");
        }
    }

    #[test]
    fn test_handoff_md_whitespace_only_is_not_paused() {
        // A whitespace-only file is no pause.
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("HANDOFF.md", "   \n\t\n  \n"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
    }

    #[test]
    fn test_no_handoff_file_is_not_paused() {
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.paused);
        assert!(state.pause_context.is_none());
    }

    #[test]
    fn test_handoff_json_invalid_is_paused_without_context() {
        // The badge never depends on JSON parsing.
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("HANDOFF.json", "{not valid json at all"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert!(state.pause_context.is_none());
    }

    #[test]
    fn test_milestone_terminal_renders_complete() {
        let state_md = "---\nstatus: v1.5.0 milestone complete\nmilestone: v1.5.0\nprogress:\n  total_phases: 5\n  completed_phases: 5\n---\n";
        let td = make_planning(&[("STATE.md", state_md)]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(format_phase_display(&state), "v1.5.0 Complete");
    }

    #[test]
    fn test_legacy_project_preserves_prior_behavior() {
        let state_md = "---\nstatus: planning\nmilestone: v1.0\nstopped_at: Phase 1 context gathered\nprogress:\n  total_phases: 4\n  completed_phases: 0\n  total_plans: 0\n  completed_plans: 0\n---\n";
        let td = make_planning(&[("STATE.md", state_md)]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.status, "planning");
        assert_eq!(state.total_phases, 4);
        assert_eq!(state.completed_phases, 0);
        assert_eq!(format_phase_display(&state), "P1: Unknown");
        assert_eq!(state.current_phase_name, "");
        assert!(!state.external_job_waiting);
        assert_eq!(state.project_root, td.path());
    }

    #[test]
    fn test_workstreams_populated_on_project_state() {
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "workstreams/alpha/STATE.md",
                "---\nstatus: executing\n---\n",
            ),
            ("workstreams/beta/STATE.md", "---\nstatus: planning\n---\n"),
            ("active-workstream", "alpha\n"),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.workstreams.len(), 2);
        assert!(state
            .workstreams
            .iter()
            .all(|w| w.state.workstreams.is_empty()));
        assert!(
            state
                .workstreams
                .iter()
                .find(|w| w.name == "alpha")
                .unwrap()
                .active
        );
    }

    #[test]
    fn test_flat_project_has_empty_workstreams() {
        let td = make_planning(&[("STATE.md", "---\nstatus: executing\n---\n")]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.workstreams.is_empty());
    }

    const MP_ROADMAP: &str = "# Roadmap\n\n## Phases\n\n\
        - [ ] **Phase 3: Gamma** - bare\n\
        - [ ] **Phase 3-01: Alpha** - first\n\
        - [ ] **Phase 3-02: Beta** - second\n";

    fn mp_tree(config: Option<&str>) -> TempDir {
        let mut files = vec![
            ("STATE.md", "---\nstatus: executing\n---\n"),
            ("ROADMAP.md", MP_ROADMAP),
            ("phases/03-01-alpha/03-01-01-PLAN.md", "# Plan\n"),
            ("phases/03-02-beta/03-02-01-PLAN.md", "# Plan\n"),
        ];
        if let Some(config) = config {
            files.push(("config.json", config));
        }
        make_planning(&files)
    }

    #[test]
    fn milestone_prefixed_handoff_phase_reads_the_whole_m_nn_id() {
        use serde_json::json;
        let mp = phase_num::PhaseIdConvention::MilestonePrefixed;
        assert_eq!(handoff_phase(&json!("3-02"), mp), Some(pn("3-02")));
        assert_eq!(handoff_phase(&json!("3-02"), LEGACY), Some(pn("3")));

        // End to end: a handoff for the current M-NN phase is not behind it.
        let handoff = "{\"phase\": \"3-02\", \"next_action\": \"x\"}";
        let state_md = "---\nstatus: executing\ncurrent_phase: \"3-02\"\n---\n";
        let td = make_planning(&[
            ("STATE.md", state_md),
            ("ROADMAP.md", MP_ROADMAP),
            ("HANDOFF.json", handoff),
            (
                "config.json",
                "{\"phase_id_convention\": \"milestone-prefixed\"}",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(
            state.phase_id_convention,
            phase_num::PhaseIdConvention::MilestonePrefixed
        );
        assert_eq!(state.stale_handoff, None);
        assert!(state.paused);

        // Legacy reads the same handoff as phase 3, behind STATE's 3-02.
        let td = make_planning(&[
            ("STATE.md", state_md),
            ("ROADMAP.md", MP_ROADMAP),
            ("HANDOFF.json", handoff),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.phase_id_convention, LEGACY);
        assert!(state.stale_handoff.is_some());
        assert!(!state.paused);
    }

    #[test]
    fn a_milestone_prefixed_project_reads_m_nn_phases_and_their_directories() {
        let td = mp_tree(Some("{\"phase_id_convention\": \"milestone-prefixed\"}"));
        let state = parse_project_state(&td.path().join(".planning"));
        let numbers: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["3", "3-01", "3-02"]);
        let status = |id: &str| state.phase_disk_statuses[id].status;
        assert_eq!(status("3"), disk_status::DiskStatus::NoDirectory);
        assert_eq!(status("3-01"), disk_status::DiskStatus::Planned);
        assert_eq!(status("3-02"), disk_status::DiskStatus::Planned);
    }

    #[test]
    fn the_default_convention_reads_a_milestone_prefixed_tree_as_phase_numbers() {
        let td = mp_tree(None);
        let state = parse_project_state(&td.path().join(".planning"));
        let numbers: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["3"]);
        // Both `03-*` directories claim phase 3, so it has neither; gsd-core refuses
        // the number as well.
        let three = &state.phase_disk_statuses["3"];
        assert_eq!(
            (three.status, three.ambiguous_dirs),
            (disk_status::DiskStatus::NoDirectory, 2)
        );
    }

    #[test]
    fn an_unreadable_or_other_convention_config_is_legacy() {
        for config in [
            "not json",
            "{}",
            "{\"phase_id_convention\": \"\"}",
            "{\"phase_id_convention\": \"sequential\"}",
            "{\"phase_id_convention\": \"Bracket\"}",
            "{\"phase_id_convention\": \"BRACKET\"}",
            "{\"phase_id_convention\": \"Milestone-Prefixed\"}",
            "{\"phase_id_convention\": 7}",
        ] {
            let td = mp_tree(Some(config));
            assert_eq!(
                phase_id_convention(&td.path().join(".planning")),
                phase_num::PhaseIdConvention::Legacy,
                "{config}"
            );
        }
        // Only the exact string `bracket` opts in.
        let td = mp_tree(Some("{\"phase_id_convention\": \"bracket\"}"));
        assert_eq!(
            phase_id_convention(&td.path().join(".planning")),
            phase_num::PhaseIdConvention::Bracket
        );
    }

    #[test]
    fn a_workstream_inherits_the_root_milestone_prefixed_convention() {
        use phase_num::PhaseIdConvention::{Legacy, MilestonePrefixed};
        let td = TempDir::new().unwrap();
        let root = td.path().join(".planning");
        fs::create_dir_all(root.join("workstreams/ws")).unwrap();
        fs::write(
            root.join("config.json"),
            "{\"phase_id_convention\": \"milestone-prefixed\"}",
        )
        .unwrap();
        let ws = root.join("workstreams/ws");
        assert_eq!(phase_id_convention(&ws), MilestonePrefixed, "no own config");

        fs::write(ws.join("config.json"), "{\"other\": 1}").unwrap();
        assert_eq!(phase_id_convention(&ws), MilestonePrefixed, "key absent");

        fs::write(
            ws.join("config.json"),
            "{\"phase_id_convention\": \"sequential\"}",
        )
        .unwrap();
        assert_eq!(phase_id_convention(&ws), Legacy, "the workstream wins");

        // A directory whose parent is not `workstreams` never reads upward.
        let other = root.join("elsewhere/ws");
        fs::create_dir_all(&other).unwrap();
        assert_eq!(phase_id_convention(&other), Legacy);
        assert_eq!(phase_id_convention(&root), MilestonePrefixed);
    }

    #[test]
    fn the_identity_config_reads_naming_and_project_code_with_the_convention() {
        use phase_identity::PhaseNaming::{Custom, Sequential};
        let read = |config: &str| {
            let td = mp_tree(Some(config));
            phase_identity_config(&td.path().join(".planning"))
        };
        let custom = read("{\"phase_naming\":\"custom\",\"project_code\":\"CCM\"}");
        assert_eq!(custom.naming, Custom);
        assert_eq!(custom.project_code.as_deref(), Some("CCM"));
        assert_eq!(read("{\"phase_naming\":\"Custom\"}").naming, Custom);
        for none in [
            "{}",
            "not json",
            "{\"phase_naming\":\"sequential\"}",
            "{\"phase_naming\":7}",
        ] {
            assert_eq!(read(none).naming, Sequential, "{none}");
            assert_eq!(read(none).project_code, None, "{none}");
        }
        assert_eq!(read("{\"project_code\":7}").project_code, None);
        assert_eq!(read("{\"project_code\":\"\"}").project_code, None);
        assert_eq!(
            read("{\"project_code\":\"ccm\"}").project_code.as_deref(),
            Some("ccm"),
            "kept verbatim"
        );
        // One read answers all three keys.
        let all = read(
            "{\"phase_id_convention\":\"milestone-prefixed\",\"phase_naming\":\"custom\",\"project_code\":\"X\"}",
        );
        assert_eq!(
            all.convention,
            phase_num::PhaseIdConvention::MilestonePrefixed
        );
        assert_eq!(all.naming, Custom);
    }

    #[test]
    fn a_workstream_inherits_the_root_naming_and_project_code_per_key() {
        use phase_identity::PhaseNaming::{Custom, Sequential};
        let td = TempDir::new().unwrap();
        let root = td.path().join(".planning");
        let ws = root.join("workstreams/ws");
        fs::create_dir_all(&ws).unwrap();
        fs::write(
            root.join("config.json"),
            "{\"phase_naming\":\"custom\",\"project_code\":\"ROOT\"}",
        )
        .unwrap();
        let inherited = phase_identity_config(&ws);
        assert_eq!(inherited.naming, Custom, "no own config");
        assert_eq!(inherited.project_code.as_deref(), Some("ROOT"));

        fs::write(ws.join("config.json"), "{\"project_code\":\"WS\"}").unwrap();
        let mixed = phase_identity_config(&ws);
        assert_eq!(mixed.naming, Custom, "the naming key is absent: the root's");
        assert_eq!(
            mixed.project_code.as_deref(),
            Some("WS"),
            "the workstream wins"
        );

        fs::write(ws.join("config.json"), "{\"phase_naming\":\"sequential\"}").unwrap();
        assert_eq!(phase_identity_config(&ws).naming, Sequential);
        assert_eq!(phase_identity_config(&root).naming, Custom);
    }

    /// A custom project: headings `AUTH`, `BILLING` and `2` (in that order),
    /// `files` under `.planning/phases/`, and `state_extra` frontmatter lines.
    fn custom_project(config: &str, state_extra: &str, files: &[(&str, &str)]) -> TempDir {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("phases")).unwrap();
        fs::write(planning.join("config.json"), config).unwrap();
        fs::write(
            planning.join("ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n\
             - [ ] **Phase AUTH: Login** - a\n- [ ] **Phase BILLING: Pay** - b\n- [ ] **Phase 2: Two** - c\n\n\
             ### Phase AUTH: Login\n\n**Goal**: g\n\n\
             ### Phase BILLING: Pay\n\n**Goal**: g\n\n\
             ### Phase 2: Two\n\n**Goal**: g\n",
        )
        .unwrap();
        fs::write(
            planning.join("STATE.md"),
            format!("---\nstatus: in_progress\n{state_extra}---\n\n# State\n"),
        )
        .unwrap();
        for (rel, body) in files {
            let path = planning.join("phases").join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        td
    }

    const CUSTOM_CODE: &str = "{\"phase_naming\":\"custom\",\"project_code\":\"CCM\"}";

    #[test]
    fn a_custom_state_phase_resolves_to_the_declared_id() {
        for text in ["AUTH", "auth", "CCM-AUTH", "Phase AUTH"] {
            let td = custom_project(CUSTOM_CODE, &format!("current_phase: \"{text}\"\n"), &[]);
            let state = parse_project_state(&td.path().join(".planning"));
            assert_eq!(state.state_md_phase_id.as_deref(), Some("AUTH"), "{text}");
            assert_eq!(state.state_md_phase_number, None, "{text}");
        }
        // A numeric declaration stays numeric.
        let td = custom_project(CUSTOM_CODE, "current_phase: 2\n", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_number, phase_num::PhaseNum::parse("2"));
        assert_eq!(state.state_md_phase_id, None);
        // Text naming no declared id is no phase.
        let td = custom_project(CUSTOM_CODE, "current_phase: complete\n", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_id, None);
        // A project that is not custom never carries a custom id.
        let td = custom_project("{}", "current_phase: auth\n", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_id, None);
        assert_eq!(state.current_phase_id, None);
    }

    #[test]
    fn a_custom_frontier_is_the_active_phase_never_the_completed_count() {
        let td = custom_project(
            CUSTOM_CODE,
            "",
            &[("CCM-AUTH-login/AUTH-01-PLAN.md", "---\nphase: x\n---\n")],
        );
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.current_phase_id.as_deref(), Some("AUTH"));
        assert_eq!(state.state_md_phase_id, None);
        assert_eq!(state.active_phase_id(), "AUTH");
        assert_eq!(
            state.active_phase_number().to_string(),
            "1",
            "the numeric accessor still answers the arithmetic, unchanged"
        );
        let auth = state.roadmap_phase("auth").expect("the AUTH row");
        assert_eq!(state.phase_marker(auth), PhaseMarker::Current);
        let billing = state.roadmap_phase("BILLING").expect("the BILLING row");
        assert_eq!(state.phase_marker(billing), PhaseMarker::Future);
    }

    #[test]
    fn the_larger_of_state_and_frontier_is_active_under_the_declared_order() {
        let planned = [("CCM-AUTH-login/AUTH-01-PLAN.md", "---\nphase: x\n---\n")];
        let td = custom_project(CUSTOM_CODE, "current_phase: BILLING\n", &planned);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_id.as_deref(), Some("BILLING"));
        assert_eq!(state.current_phase_id.as_deref(), Some("AUTH"));
        assert_eq!(
            state.active_phase_id(),
            "BILLING",
            "STATE may lead the disk"
        );
        let billing = state.roadmap_phase("BILLING").unwrap();
        assert_eq!(state.phase_marker(billing), PhaseMarker::Current);

        // STATE behind the frontier never drags it back.
        let td = custom_project(CUSTOM_CODE, "current_phase: AUTH\n", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_id.as_deref(), Some("AUTH"));
        assert_eq!(state.active_phase_id(), "AUTH");
    }

    #[test]
    fn active_phase_id_is_the_numeric_accessor_when_no_id_is_carried() {
        let td = mp_tree(None);
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(
            state.active_phase_id(),
            state.active_phase_number().to_string()
        );
        let state = ProjectState {
            completed_phases: 3,
            ..Default::default()
        };
        assert_eq!(state.active_phase_id(), "4");
        assert_eq!(state.identity, phase_identity::IdentityContext::default());
    }

    fn write_handoff(td: &TempDir, json: &str) {
        fs::write(td.path().join(".planning/HANDOFF.json"), json).unwrap();
    }

    #[test]
    fn a_bracket_handoff_for_an_earlier_phase_is_judged_stale_through_the_identity_order() {
        let td = bracket_project(BRACKET_CODE, "current_phase: 06\n", &[]);
        write_handoff(&td, "{\"phase\":\"05\",\"next_action\":\"x\"}");
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.paused);
        let stale = state.stale_handoff.expect("a stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::PhaseBehind);
        assert_eq!(stale.phase_id.as_deref(), Some("GSD.02-05"));
        assert_eq!(stale.state_phase_id.as_deref(), Some("GSD.02-06"));
        // A handoff for the current phase is current.
        let td = bracket_project(BRACKET_CODE, "current_phase: 05\n", &[]);
        write_handoff(&td, "{\"phase\":\"05\",\"next_action\":\"x\"}");
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert!(state.stale_handoff.is_none());
    }

    #[test]
    fn a_custom_handoff_behind_the_state_phase_is_judged_by_declared_order() {
        // `AUTH` is declared before `BILLING`, so a handoff for AUTH is behind.
        let td = custom_project(CUSTOM_CODE, "current_phase: BILLING\n", &[]);
        write_handoff(&td, "{\"phase\":\"AUTH\",\"next_action\":\"x\"}");
        let state = parse_project_state(&td.path().join(".planning"));
        let stale = state.stale_handoff.expect("a stale handoff");
        assert_eq!(stale.reason, StaleHandoffReason::PhaseBehind);
        assert_eq!(stale.phase_id.as_deref(), Some("AUTH"));
        assert_eq!(stale.state_phase_id.as_deref(), Some("BILLING"));
        // The reverse is not stale.
        let td = custom_project(CUSTOM_CODE, "current_phase: AUTH\n", &[]);
        write_handoff(&td, "{\"phase\":\"BILLING\",\"next_action\":\"x\"}");
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(state.paused);
        assert!(state.stale_handoff.is_none());
    }

    #[test]
    fn a_name_only_bracket_milestone_is_the_current_milestone_for_its_own_phases_only() {
        let td = bracket_project(BRACKET_CODE, "", &[]);
        fs::write(
            td.path().join(".planning/ROADMAP.md"),
            "# Roadmap\n\n## [GSD.01] Setup\n\n### [GSD.01] 05: Old\n\n\
             ## [GSD.02] Foundation\n\n### [GSD.02] 01: Real\n\n### Phase 12: Window\n\n\
             ## [GSD.02] Foundation (Phase Details)\n\n### [GSD.02] 05: More\n\n\
             ## [GSD.03] Next\n\n### [GSD.03] 01: Later\n",
        )
        .unwrap();
        let state = parse_project_state(&td.path().join(".planning"));
        for current in ["GSD.02-01", "GSD.02-05", "12"] {
            assert!(state.in_current_milestone(current), "{current}");
        }
        for other in ["GSD.01-05", "GSD.03-01"] {
            assert!(!state.in_current_milestone(other), "{other}");
        }
        // The phase list reads every milestone, scoped per milestone.
        let numbers: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(
            numbers,
            ["GSD.01-05", "GSD.02-01", "12", "GSD.02-05", "GSD.03-01"]
        );
    }

    #[test]
    fn a_handoff_phase_that_names_no_declared_id_is_never_stored() {
        // Only an id the identity layer validated is carried.
        let td = custom_project(CUSTOM_CODE, "current_phase: BILLING\n", &[]);
        for text in ["x;y", "GHOST", "$(rm -rf)", "complete"] {
            write_handoff(
                &td,
                &format!("{{\"phase\":\"{text}\",\"next_action\":\"x\"}}"),
            );
            let state = parse_project_state(&td.path().join(".planning"));
            assert!(
                state.stale_handoff.is_none(),
                "{text}: no phase, so no PhaseBehind"
            );
        }
        let identity = phase_identity::IdentityContext::default();
        assert_eq!(handoff_phase_id(&serde_json::json!("x;y"), &identity), None);
        // A numeric id is the numeric field's business, never an id.
        assert_eq!(handoff_phase_id(&serde_json::json!(12), &identity), None);
    }

    const BRACKET_CODE: &str = "{\"phase_id_convention\":\"bracket\",\"project_code\":\"GSD\"}";
    const PLAN_FILE: &str = "---\nphase: x\n---\n\n# Plan\n";
    const SUMMARY_FILE: &str = "---\nphase: x\nstatus: complete\n---\n\n# Summary\n";

    /// `[GSD.01] 05` in `v1.0`; `[GSD.02] 01` and `05` in the active `v2.0`.
    fn bracket_project(config: &str, state_extra: &str, files: &[(&str, &str)]) -> TempDir {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("phases")).unwrap();
        fs::write(planning.join("config.json"), config).unwrap();
        fs::write(
            planning.join("ROADMAP.md"),
            "# Roadmap\n\n## [GSD.01] v1.0\n\n\
             - [ ] **[GSD.01] 05: Old** - a\n\n\
             ### [GSD.01] 05: Old\n\n**Goal**: old goal\n\n\
             ## [GSD.02] v2.0\n\n\
             - [ ] **[GSD.02] 01: Setup** - b\n- [ ] **[GSD.02] 05: Real work** - c\n\n\
             ### [GSD.02] 01: Setup\n\n**Goal**: setup goal\n\n\
             ### [GSD.02] 05: Real work\n\n**Goal**: real goal\n",
        )
        .unwrap();
        fs::write(
            planning.join("STATE.md"),
            format!("---\nmilestone: v2.0\nstatus: executing\n{state_extra}---\n\n# State\n"),
        )
        .unwrap();
        for (rel, body) in files {
            let path = planning.join("phases").join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        td
    }

    #[test]
    fn a_bracket_phase_is_stored_by_its_qualified_key_per_milestone() {
        let td = bracket_project(BRACKET_CODE, "", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        let numbers: Vec<&str> = state.phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["GSD.01-05", "GSD.02-01", "GSD.02-05"]);
        assert_eq!(state.identity.active_milestone.as_deref(), Some("GSD.02"));
        assert_eq!(
            state.phase_id_convention,
            phase_num::PhaseIdConvention::Bracket
        );
        // The two `05`s never merge, and each keeps its own name and goal.
        let real = state.roadmap_phase("GSD.02-05").unwrap();
        assert_eq!(real.name, "Real work");
        assert_eq!(
            state
                .phase_goals
                .get("GSD.02-05")
                .map(|g| g.as_raw_for_logic_only()),
            Some("real goal")
        );
        assert_eq!(
            state
                .phase_goals
                .get("GSD.01-05")
                .map(|g| g.as_raw_for_logic_only()),
            Some("old goal")
        );
        // The milestone section is found by its `vX.Y` heading, so STATE's
        // `milestone: v2.0` makes exactly its keys current.
        assert!(state.in_current_milestone("GSD.02-05"));
        assert!(state.in_current_milestone("GSD.02-01"));
        assert!(!state.in_current_milestone("GSD.01-05"));
    }

    #[test]
    fn a_bare_bracket_token_names_the_active_milestone_s_phase() {
        let td = bracket_project(BRACKET_CODE, "", &[]);
        let state = parse_project_state(&td.path().join(".planning"));
        let number = |id: &str| state.roadmap_phase(id).map(|p| p.number.as_str());
        for bare in ["05", "5", "GSD.02-05", "gsd.02-5", "GSD.02-05-real-work"] {
            assert_eq!(number(bare), Some("GSD.02-05"), "{bare}");
        }
        assert_eq!(number("GSD.01-05"), Some("GSD.01-05"));
        // The display form is no identity, and a malformed id names none.
        for none in ["[GSD.02] 05", "GSD.2-05", "05A", "07", "05.03.07"] {
            assert_eq!(number(none), None, "{none}");
        }
    }

    #[test]
    fn a_bracket_project_without_an_active_milestone_resolves_no_bare_token() {
        for (config, state_extra) in [
            // No project code: no `CODE.MM`.
            ("{\"phase_id_convention\":\"bracket\"}", ""),
            // A STATE milestone that does not parse.
            (BRACKET_CODE, "milestone: next\n"),
        ] {
            let td = bracket_project(config, state_extra, &[]);
            let state = parse_project_state(&td.path().join(".planning"));
            assert_eq!(state.identity.active_milestone, None, "{config}");
            assert!(state.roadmap_phase("05").is_none(), "{config}");
            // A qualified id still names its phase.
            assert!(state.roadmap_phase("GSD.02-05").is_some(), "{config}");
        }
    }

    #[test]
    fn a_bare_bracket_token_reads_its_own_milestone_s_directory() {
        let td = bracket_project(
            BRACKET_CODE,
            "",
            &[
                ("GSD.01-05-old/05-01-PLAN.md", PLAN_FILE),
                ("GSD.02-05-real-work/05-01-PLAN.md", PLAN_FILE),
            ],
        );
        let planning = td.path().join(".planning");
        let state = parse_project_state(&planning);
        for id in ["05", "GSD.02-05"] {
            assert_eq!(
                state.disk_status_for(id).map(|i| i.status),
                Some(disk_status::DiskStatus::Planned),
                "{id}"
            );
            let dir = disk_status::find_phase_dir_with(&planning, id, &state.identity)
                .unwrap_or_else(|| panic!("{id} finds a directory"));
            assert!(dir.ends_with("GSD.02-05-real-work"), "{id}: {dir:?}");
        }
        let old = disk_status::find_phase_dir_with(&planning, "GSD.01-05", &state.identity)
            .expect("a qualified query reaches another milestone");
        assert!(old.ends_with("GSD.01-05-old"));
        // A phase with no directory of its own never borrows a sibling's.
        assert_eq!(
            state.disk_status_for("GSD.02-01").map(|i| i.status),
            Some(disk_status::DiskStatus::NoDirectory)
        );
    }

    #[test]
    fn a_bracket_current_phase_resolves_against_the_active_milestone() {
        let td = bracket_project(
            BRACKET_CODE,
            "current_phase: 05\n",
            &[
                ("GSD.02-01-setup/01-01-PLAN.md", PLAN_FILE),
                ("GSD.02-01-setup/01-01-SUMMARY.md", SUMMARY_FILE),
                ("GSD.02-05-real-work/05-01-PLAN.md", PLAN_FILE),
            ],
        );
        let state = parse_project_state(&td.path().join(".planning"));
        assert_eq!(state.state_md_phase_id.as_deref(), Some("GSD.02-05"));
        // The in-milestone number stays what STATE.md wrote.
        assert_eq!(state.state_md_phase_number, phase_num::PhaseNum::parse("5"));
        // The frontier skips the other milestone's undirectoried `GSD.01-05`
        // and the executed `GSD.02-01`: it is the planned `GSD.02-05`.
        assert_eq!(state.current_phase_id.as_deref(), Some("GSD.02-05"));
        assert_eq!(state.current_phase_number, phase_num::PhaseNum::parse("5"));
        assert_eq!(state.active_phase_id(), "GSD.02-05");
        let real = state.roadmap_phase("05").unwrap();
        assert_eq!(state.phase_marker(real), PhaseMarker::Current);
        let setup = state.roadmap_phase("01").unwrap();
        assert_eq!(state.phase_marker(setup), PhaseMarker::Done);
    }

    #[test]
    fn bracket_wins_over_custom_naming() {
        let config = "{\"phase_id_convention\":\"bracket\",\"phase_naming\":\"custom\",\"project_code\":\"GSD\"}";
        let td = bracket_project(
            config,
            "",
            &[
                ("GSD.02-05-real-work/.phase-id", "AUTH\n"),
                ("GSD.02-05-real-work/05-01-PLAN.md", PLAN_FILE),
            ],
        );
        let state = parse_project_state(&td.path().join(".planning"));
        assert!(!state.identity.is_custom());
        assert!(state.identity.markers.is_empty(), "no .phase-id is read");
        assert!(state.identity.declared.is_empty());
        assert_eq!(state.phases.len(), 3);
        assert_eq!(
            state.disk_status_for("05").map(|i| i.status),
            Some(disk_status::DiskStatus::Planned)
        );
    }
}
