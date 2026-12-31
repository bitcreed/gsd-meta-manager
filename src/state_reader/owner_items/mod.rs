//! The owner's open items from `.planning/`, process-free; the caller supplies `now`. [`scan`]
//! ports gsd-core's `cmdAuditUat`, [`read_owner_digest`] adds the owner's rules.
//! Fail-safe: what cannot be read or parsed is reported as unreadable, never as clean.

mod context;
mod debug;
mod deferred;
mod frontmatter;
mod gate;
mod handoff;
mod labels;
pub(super) mod markdown;
mod rules;
mod scan;
mod todos;
mod triage;
mod uat;
mod verification;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use chrono::{DateTime, Utc};

use super::phase_identity;
use super::phase_num::PhaseIdConvention;
use super::ProjectState;

// The launch path re-validates the tokens it builds an argv from.
pub(crate) use rules::{
    command_phase, command_token, is_command_token, is_phase_argument, is_workstream_name,
    scope_state,
};
pub(crate) use scan::{dir_token, subdirectories};

/// `leadingStatusKeyword` (gsd-core #7046): `resolved: see 3` closes; `resolved-pending`,
/// `**resolved**` and `not resolved` stay open.
fn leading_status_keyword(raw: &str) -> String {
    uat::js_trim(raw)
        .split(|c: char| {
            uat::js_space(c) || matches!(c, ',' | ';' | ':' | '(' | '\u{2014}' | '\u{2013}')
        })
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// Only this column is read for a leading keyword; any other cell closes a row only when it holds
/// the closing word alone.
fn status_column(header: &[String]) -> Option<usize> {
    header.iter().position(|cell| {
        let name = uat::js_trim(cell).replace('*', "");
        ["status", "result", "state"]
            .iter()
            .any(|word| name.eq_ignore_ascii_case(word))
    })
}

/// The item's name is a role handoff's continue-here file path, not a check.
pub const CONTINUE_HERE_RESULT: &str = "continue_here";

/// The item's name is a fresh autopause pending record. The resume hook is about to take the
/// handoff, so no resume command is offered.
pub const AUTOPAUSE_PENDING_RESULT: &str = "autopause_pending";

pub(crate) const AUTOPAUSE_IN_FLIGHT_REASON: &str = "autopause resume in flight";

/// Read from the file's basename; role slots and the legacy pair have a command.
pub(crate) fn handoff_no_command_reason(group: &OwnerGroup) -> Option<&'static str> {
    if group.kind != Kind::Handoff {
        return None;
    }
    if group
        .items
        .iter()
        .any(|item| item.result == AUTOPAUSE_PENDING_RESULT)
    {
        return Some(AUTOPAUSE_IN_FLIGHT_REASON);
    }
    let name = group.file.rsplit('/').next().unwrap_or(&group.file);
    super::session_handoffs::classify_keyed_handoff_name(name)?.no_command_reason()
}

pub use labels::{label_counts, labels_of, Label, LabelCounts};
#[cfg(test)]
pub(crate) use triage::TRIAGE_CALLS;
pub use triage::{
    is_owner_row, next_actions, outside_gate, ranked_checks, ranks_as_closing, stale_totals,
    triage_entries, LaneCounts, NextAction, StaleTotals, TriageEntry, NEXT_LIMIT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuditKind {
    Uat,
    Verification,
    Deferred,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The current milestone's active phase directories.
    Current,
    /// An archived milestone. `rank` is the upstream archive enumeration order.
    Archived { label: String, rank: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// Larger than the 1 MiB read cap.
    TooLarge,
    /// Not a regular file (a FIFO, a device, a directory).
    NotRegular,
    /// A VERIFICATION status outside the closed set (carries the value).
    OutOfSetStatus(String),
    Io,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Row,
    Gap,
    GapTable,
    HumanVerification,
    VerificationGap,
    Deferred,
}

/// Upstream's `categorizeItem` tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    ServerBlocked,
    DeviceNeeded,
    BuildNeeded,
    ThirdParty,
    Blocked,
    Deferred,
    SkippedUnresolved,
    Pending,
    HumanUat,
    Issue,
    Unknown,
}

impl Category {
    /// The token upstream's `audit-uat` prints.
    pub fn as_str(&self) -> &'static str {
        match self {
            Category::ServerBlocked => "server_blocked",
            Category::DeviceNeeded => "device_needed",
            Category::BuildNeeded => "build_needed",
            Category::ThirdParty => "third_party",
            Category::Blocked => "blocked",
            Category::Deferred => "deferred",
            Category::SkippedUnresolved => "skipped_unresolved",
            Category::Pending => "pending",
            Category::HumanUat => "human_uat",
            Category::Issue => "issue",
            Category::Unknown => "unknown",
        }
    }
}

/// VERIFICATION mapping-entry fields beyond the oracle; a blank or non-scalar value reads as
/// absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryFields {
    pub test: Option<String>,
    pub truth: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub expected: Option<String>,
    pub why_human: Option<String>,
}

/// One open check as upstream reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditItem {
    pub origin: Origin,
    pub test: Option<String>,
    pub name: String,
    pub expected: Option<String>,
    pub result: String,
    pub category: Category,
    pub reason: Option<String>,
    pub blocked_by: Option<String>,
    /// Set for a VERIFICATION mapping entry; `None` for every other item.
    pub fields: Option<EntryFields>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditFile {
    /// POSIX path relative to the project root.
    pub rel_path: String,
    pub kind: AuditKind,
    pub scope: Scope,
    /// The workstream directory name, `None` for the project's own tree.
    pub workstream: Option<String>,
    /// The phase directory's leading token.
    pub phase: String,
    pub phase_dir: String,
    /// Lower-cased frontmatter `status`, `unknown` when absent.
    pub status: String,
    /// Basenames the frontmatter `source` names.
    pub source: Vec<String>,
    pub updated: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub acknowledged: bool,
    /// Rows the parser could not turn into items (upstream's `unparsed_blocks`).
    pub unparsed_blocks: usize,
    pub unreadable: Option<Unreadable>,
    pub items: Vec<AuditItem>,
}

/// What parsing one document produced: everything of an [`AuditFile`] that depends on
/// the text alone, not on where the file lives.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedFile {
    pub status: String,
    pub source: Vec<String>,
    pub updated: Option<DateTime<Utc>>,
    pub acknowledged: bool,
    pub unparsed_blocks: usize,
    pub unreadable: Option<Unreadable>,
    pub items: Vec<AuditItem>,
}

/// What identifies one version of a file's content: its modification time and length,
/// read from the handle the text was (or would be) read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheKey {
    pub mtime: Option<SystemTime>,
    pub len: u64,
}

/// A parse result as the cache holds it: `None` for a document that contributes
/// nothing (a passed VERIFICATION), which is worth remembering too.
pub(crate) type Parsed = Option<ParsedFile>;

type CacheMap<K, V> = HashMap<(PathBuf, K), (CacheKey, Arc<V>)>;

/// The most entries the process-wide cache holds before it starts over.
const CACHE_MAX_ENTRIES: usize = 8192;

#[cfg(test)]
thread_local! {
    /// Cache hits seen by this thread, so a test can assert that a second scan read
    /// nothing from disk.
    pub(crate) static CACHE_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Parses by canonical path, valid while the [`CacheKey`] is unchanged. The lock is never held
/// across I/O or parsing, and a poisoned one only disables the cache.
pub(crate) struct ParseCache<K, V> {
    map: Mutex<CacheMap<K, V>>,
    max_entries: usize,
}

impl<K: Copy + Eq + std::hash::Hash, V> ParseCache<K, V> {
    pub(crate) fn new(max_entries: usize) -> Self {
        ParseCache {
            map: Mutex::new(HashMap::new()),
            max_entries,
        }
    }

    pub(crate) fn get(&self, path: &Path, kind: K, key: CacheKey) -> Option<Arc<V>> {
        let map = self.map.lock().ok()?;
        let (stored, parsed) = map.get(&(path.to_path_buf(), kind))?;
        let hit = (*stored == key).then(|| Arc::clone(parsed));
        #[cfg(test)]
        if hit.is_some() {
            CACHE_HITS.with(|hits| hits.set(hits.get() + 1));
        }
        hit
    }

    /// An insert into a full map clears it first.
    pub(crate) fn insert(&self, path: PathBuf, kind: K, key: CacheKey, parsed: Arc<V>) {
        let Ok(mut map) = self.map.lock() else {
            return;
        };
        let entry = (path, kind);
        if map.len() >= self.max_entries && !map.contains_key(&entry) {
            map.clear();
        }
        map.insert(entry, (key, parsed));
    }

    pub(crate) fn evict_under(&self, root: &Path) {
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|(path, _), _| !path.starts_with(root));
    }

    /// Poison the lock the way a panicking holder would.
    #[cfg(test)]
    pub(crate) fn hold_lock_and_panic(&self) {
        let _held = self.map.lock().ok();
        panic!("poisoning the parse cache lock on purpose");
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

static PARSE_CACHE: LazyLock<ParseCache<AuditKind, Parsed>> =
    LazyLock::new(|| ParseCache::new(CACHE_MAX_ENTRIES));

/// A separate map per value type, so each has the kind key `()`.
pub(crate) static CONTEXT_CACHE: LazyLock<ParseCache<(), context::ParsedContext>> =
    LazyLock::new(|| ParseCache::new(CACHE_MAX_ENTRIES));

pub(crate) static OPEN_CACHE: LazyLock<ParseCache<(), debug::ParsedSession>> =
    LazyLock::new(|| ParseCache::new(CACHE_MAX_ENTRIES));

/// A map removal only: nothing is read, so the watcher can call it on any change.
pub fn evict_project(root: &Path) {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    PARSE_CACHE.evict_under(&root);
    OPEN_CACHE.evict_under(&root);
    CONTEXT_CACHE.evict_under(&root);
}

/// Layer A: every audit file of the project, process-free, sorted by `rel_path`.
pub fn scan(planning_dir: &Path, state: &ProjectState) -> Vec<AuditFile> {
    scan::scan_planning(&PARSE_CACHE, planning_dir, state)
}

/// One debug session as Layer A reads it (`.planning/debug/<slug>.md`).
#[derive(Debug, Clone, PartialEq)]
pub struct DebugSession {
    /// POSIX path relative to the project root.
    pub rel_path: String,
    /// The file name without `.md`.
    pub slug: String,
    /// Lower-cased frontmatter `status`, not trimmed; `unknown` when absent.
    pub status: String,
    pub trigger: Option<String>,
    /// First line of the `## Current Focus` section.
    pub hypothesis: Option<String>,
    pub updated: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub acknowledged: bool,
    pub unreadable: Option<Unreadable>,
    /// The frontmatter fence is closed but its YAML was rejected (Layer B input).
    pub fm_unparseable: bool,
    /// A column-0 `status:` line recovered from such a fence (Layer B input, never
    /// compared with the oracle).
    pub recovered_status: Option<String>,
}

/// A list entry with its wrapped, nested and lazy continuation lines folded in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    /// The sanitized first line, list marker included (the item name).
    pub first_line: String,
    /// Every sanitized line of the entry joined with one space (what the answered
    /// filter reads).
    pub folded: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextFile {
    /// POSIX path relative to the project root.
    pub rel_path: String,
    /// `Current` for an active phase directory (of any milestone), else the archive.
    pub scope: Scope,
    /// The workstream directory name, `None` for the project's own tree.
    pub workstream: Option<String>,
    /// The phase directory's leading token.
    pub phase: String,
    pub phase_dir: String,
    /// Whether the phase belongs to the current milestone of its own tree (false for
    /// an archived file).
    pub in_current_milestone: bool,
    /// The complete, sanitized question list (the digest input).
    pub questions: Vec<String>,
    /// Lower-cased frontmatter `status`, `unknown` when absent.
    pub status: String,
    pub updated: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub acknowledged: bool,
    pub unreadable: Option<Unreadable>,
    /// The phase directory holds a PLAN or SUMMARY file; never compared with the oracle.
    pub phase_planned: bool,
    /// Never compared with the oracle: `questions` stays its line list.
    pub entries: Vec<ContextEntry>,
}

/// Layer A for the open signals: what `audit-open` reports besides UAT files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenScan {
    pub debug_sessions: Vec<DebugSession>,
    pub context_files: Vec<ContextFile>,
}

pub fn scan_open(planning_dir: &Path, state: &ProjectState) -> OpenScan {
    OpenScan {
        debug_sessions: debug::scan_debug_sessions(planning_dir),
        context_files: context::scan_context_questions(planning_dir, state),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Test,
    Decide,
    Fix,
    Blocked,
    Deferred,
}

impl Lane {
    pub fn as_str(&self) -> &'static str {
        match self {
            Lane::Test => "test",
            Lane::Decide => "decide",
            Lane::Fix => "fix",
            Lane::Blocked => "blocked",
            Lane::Deferred => "deferred",
        }
    }

    pub(crate) fn order(&self) -> u8 {
        match self {
            Lane::Test => 0,
            Lane::Decide => 1,
            Lane::Fix => 2,
            Lane::Blocked => 3,
            Lane::Deferred => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Uat,
    Verification,
    Deferred,
    Debug,
    Handoff,
    Checkpoint,
    ContextQuestions,
    /// A workstream whose milestone shipped: it awaits a next milestone or its
    /// own close (`/gsd-workstreams complete`).
    WorkstreamIdle,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Uat => "uat",
            Kind::Verification => "verification",
            Kind::Deferred => "deferred",
            Kind::Debug => "debug",
            Kind::Handoff => "handoff",
            Kind::Checkpoint => "checkpoint",
            Kind::ContextQuestions => "context_questions",
            Kind::WorkstreamIdle => "workstream_idle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerGap {
    pub name: String,
    pub result: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerItem {
    pub id: String,
    pub test: Option<String>,
    pub name: String,
    pub expected: Option<String>,
    pub result: String,
    pub category: Category,
    pub reason: Option<String>,
    pub blocked_by: Option<String>,
    pub gaps: Vec<OwnerGap>,
    /// Why the check needs a human, from a VERIFICATION `human_verification` entry.
    pub why_human: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupCounts {
    pub checks: usize,
    /// Items whose result is issue, failed or partial.
    pub failed: usize,
    /// Merged plus standalone gap items.
    pub gaps: usize,
    /// Unparsed blocks, or 1 for a file that could not be read or classified.
    pub unreadable: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunVerb {
    VerifyWork,
    PlanPhaseGaps,
    Debug,
    ResumeWork,
    /// `/gsd-new-milestone --ws <name>`: the next milestone of an idle workstream.
    NewMilestone,
    /// `/gsd-workstreams complete <name>`: close an idle workstream. The name is
    /// the command's positional argument, held in `workstream`.
    CompleteWorkstream,
}

/// `Display` is the only place the slash commands are spelled; phase and workstream are already
/// validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCommand {
    pub verb: RunVerb,
    pub phase: Option<String>,
    pub workstream: Option<String>,
    /// The role slot `/gsd-resume-work` claims (`--role <role_id>`), already
    /// checked by `is_role_id`; the launch path re-checks it.
    pub role: Option<String>,
}

impl std::fmt::Display for RunCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let phase = self.phase.as_deref().unwrap_or_default();
        match self.verb {
            RunVerb::VerifyWork => write!(f, "/gsd-verify-work {phase}")?,
            RunVerb::PlanPhaseGaps => write!(f, "/gsd-plan-phase {phase} --gaps")?,
            RunVerb::Debug => write!(f, "/gsd-debug")?,
            RunVerb::ResumeWork => write!(f, "/gsd-resume-work")?,
            RunVerb::NewMilestone => write!(f, "/gsd-new-milestone")?,
            RunVerb::CompleteWorkstream => {
                // The name is positional here, never `--ws`.
                write!(f, "/gsd-workstreams complete")?;
                if let Some(ws) = &self.workstream {
                    write!(f, " {ws}")?;
                }
                return Ok(());
            }
        }
        if let Some(ws) = &self.workstream {
            write!(f, " --ws {ws}")?;
        }
        // Last: upstream's `--role` takes everything after it.
        if let Some(role) = &self.role {
            write!(f, " --role {role}")?;
        }
        Ok(())
    }
}

/// One (file, lane) pair of the inbox.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerGroup {
    pub lane: Lane,
    pub kind: Kind,
    pub scope: Scope,
    pub workstream: Option<String>,
    pub phase: String,
    pub phase_name: String,
    pub file: String,
    pub file_status: String,
    pub closes_phase: bool,
    pub bookkeeping_only: bool,
    pub acknowledged: bool,
    pub age_days: Option<i64>,
    pub stale: bool,
    /// `command` is always its `Display`; the launch path reads `run`.
    pub run: Option<RunCommand>,
    pub command: Option<String>,
    pub supersedes: Vec<String>,
    pub counts: GroupCounts,
    pub items: Vec<OwnerItem>,
}

/// What the lanes do not list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hidden {
    pub deferred: usize,
    pub acknowledged_files: usize,
    pub noise: usize,
    /// Pending todos (at most 200), 0 when the pending folder could not be read.
    pub todos: usize,
    /// Whole days since the oldest pending todo; `None` without todos.
    pub todos_oldest_days: Option<i64>,
    /// Listing the pending todos failed (`todos` is then 0, not "clean").
    pub todos_unreadable: bool,
    /// CONTEXT questions of phases that already have a PLAN or SUMMARY: counted, never listed.
    pub planned_questions: usize,
}

/// Item counts of archived groups. In `fix` and `decide` a file that cannot be read,
/// or a failed report that lists nothing, counts as one: it is never clean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArchivedCounts {
    pub test: usize,
    pub blocked: usize,
    pub fix: usize,
    pub decide: usize,
}

impl ArchivedCounts {
    /// Every archived item, in all four lanes: what `Old debt` counts.
    pub fn total(&self) -> usize {
        self.test + self.blocked + self.fix + self.decide
    }
}

/// The phases that hold each lane's counted work; not emitted in JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanePhases {
    pub test: Vec<String>,
    pub decide: Vec<String>,
    pub fix: Vec<String>,
    pub blocked: Vec<String>,
}

/// Which open phases of the current milestone close after which owner work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClosesAfter {
    pub test: usize,
    pub decide: usize,
    /// Failed checks and unreadable files, as the JSON prints them. The text counts
    /// the phases in `lane_phases.fix` instead.
    pub fix: usize,
    pub blocked: usize,
    /// Open current-milestone phases with at least one plan, in phase order.
    pub phases_open: Vec<String>,
    /// Open current-milestone phases without any plan on disk.
    pub not_built: Vec<String>,
    pub lane_phases: LanePhases,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnerDigest {
    pub groups: Vec<OwnerGroup>,
    pub test: usize,
    /// Open decisions: debug sessions awaiting confirmation, handoffs, checkpoints and
    /// open CONTEXT questions.
    pub decide: usize,
    pub fix_phases: usize,
    /// Open debug investigations (root-scoped, never counted as phases).
    pub fix_debug: usize,
    pub blocked: usize,
    pub closeable_phases: usize,
    pub archived: ArchivedCounts,
    pub superseded: usize,
    pub hidden: Hidden,
    pub closes_after: ClosesAfter,
    /// Lets a renderer show bracket phases as gsd-core does; one per digest, shared by workstreams.
    pub phase_convention: PhaseIdConvention,
}

impl OwnerDigest {
    /// `[GSD.02] 05` for a bracket group, else `None`. Display only: never an identity, key, path
    /// or command argument.
    pub fn display_id(&self, group: &OwnerGroup) -> Option<String> {
        phase_identity::display_for(self.phase_convention, &group.phase)
    }

    /// Display only (bracket keys as `[GSD.02] 05`); the digest keeps its keys.
    pub fn display_gate(&self) -> ClosesAfter {
        let shown = |list: &[String]| -> Vec<String> {
            list.iter()
                .map(|phase| {
                    phase_identity::display_for(self.phase_convention, phase)
                        .unwrap_or_else(|| phase.clone())
                })
                .collect()
        };
        // Destructured whole, so a phase list added to the gate later is a compile
        // error here rather than a header that silently keeps canonical keys.
        let ClosesAfter {
            test,
            decide,
            fix,
            blocked,
            phases_open,
            not_built,
            lane_phases:
                LanePhases {
                    test: test_phases,
                    decide: decide_phases,
                    fix: fix_phases,
                    blocked: blocked_phases,
                },
        } = &self.closes_after;
        ClosesAfter {
            test: *test,
            decide: *decide,
            fix: *fix,
            blocked: *blocked,
            phases_open: shown(phases_open),
            not_built: shown(not_built),
            lane_phases: LanePhases {
                test: shown(test_phases),
                decide: shown(decide_phases),
                fix: shown(fix_phases),
                blocked: shown(blocked_phases),
            },
        }
    }
}

/// `now` and `stale_days` come from the caller. Lists the phase directories again on purpose: a
/// listing carried over from the parse could miss a newer file, and the repeat costs a few percent.
pub fn read_owner_digest(
    planning_dir: &Path,
    state: &ProjectState,
    now: DateTime<Utc>,
    stale_days: u32,
) -> OwnerDigest {
    let pause = rules::PauseScan {
        handoffs: handoff::read_handoffs(planning_dir, state),
        checkpoints: handoff::read_checkpoints(planning_dir, state),
    };
    let mut digest = rules::build_digest_with(
        scan(planning_dir, state),
        scan_open(planning_dir, state),
        pause,
        state,
        now,
        stale_days,
    );
    let stats = todos::todo_stats(planning_dir.parent().unwrap_or(planning_dir), now);
    digest.hidden.todos = stats.count;
    digest.hidden.todos_oldest_days = stats.oldest_days;
    digest.hidden.todos_unreadable = stats.unreadable;
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_no_command_reason_reads_the_file_name() {
        let group = |kind: Kind, file: &str| OwnerGroup {
            lane: Lane::Decide,
            kind,
            scope: Scope::Current,
            workstream: None,
            phase: String::new(),
            phase_name: String::new(),
            file: file.to_owned(),
            file_status: "paused".to_owned(),
            closes_phase: false,
            bookkeeping_only: false,
            acknowledged: false,
            age_days: None,
            stale: false,
            run: None,
            command: None,
            supersedes: Vec::new(),
            counts: GroupCounts::default(),
            items: Vec::new(),
        };
        let reason = |kind, file| handoff_no_command_reason(&group(kind, file));
        assert_eq!(
            reason(Kind::Handoff, ".planning/HANDOFF.s1.json"),
            Some("only the pausing session resumes it")
        );
        assert_eq!(
            reason(Kind::Handoff, ".planning/HANDOFF.claimed.reviewer.s2.json"),
            Some("claimed by another session")
        );
        for file in [
            ".planning/HANDOFF.latest.coordinator.json",
            ".planning/HANDOFF.json",
            ".planning/workstreams/a/HANDOFF.json",
        ] {
            assert_eq!(reason(Kind::Handoff, file), None, "{file}");
        }
        assert_eq!(reason(Kind::Checkpoint, ".planning/HANDOFF.s1.json"), None);
    }

    #[test]
    fn run_command_display_spells_every_shape() {
        let run = |verb, phase: Option<&str>, ws: Option<&str>| {
            RunCommand {
                verb,
                phase: phase.map(str::to_owned),
                workstream: ws.map(str::to_owned),
                role: None,
            }
            .to_string()
        };
        assert_eq!(
            run(RunVerb::VerifyWork, Some("24"), None),
            "/gsd-verify-work 24"
        );
        assert_eq!(
            run(RunVerb::VerifyWork, Some("24"), Some("ws1")),
            "/gsd-verify-work 24 --ws ws1"
        );
        assert_eq!(
            run(RunVerb::PlanPhaseGaps, Some("16"), None),
            "/gsd-plan-phase 16 --gaps"
        );
        assert_eq!(
            run(RunVerb::PlanPhaseGaps, Some("16"), Some("ws1")),
            "/gsd-plan-phase 16 --gaps --ws ws1"
        );
        assert_eq!(
            run(RunVerb::NewMilestone, None, Some("ws1")),
            "/gsd-new-milestone --ws ws1"
        );
        assert_eq!(
            run(RunVerb::CompleteWorkstream, None, Some("ws1")),
            "/gsd-workstreams complete ws1"
        );
        assert_eq!(run(RunVerb::Debug, None, None), "/gsd-debug");
        assert_eq!(run(RunVerb::ResumeWork, None, None), "/gsd-resume-work");
        assert_eq!(
            run(RunVerb::ResumeWork, None, Some("ws1")),
            "/gsd-resume-work --ws ws1"
        );
        assert_eq!(
            RunCommand {
                verb: RunVerb::ResumeWork,
                phase: None,
                workstream: None,
                role: Some("coordinator".to_owned()),
            }
            .to_string(),
            "/gsd-resume-work --role coordinator"
        );
    }

    #[test]
    fn category_tokens_are_upstreams() {
        let all = [
            (Category::ServerBlocked, "server_blocked"),
            (Category::DeviceNeeded, "device_needed"),
            (Category::BuildNeeded, "build_needed"),
            (Category::ThirdParty, "third_party"),
            (Category::Blocked, "blocked"),
            (Category::Deferred, "deferred"),
            (Category::SkippedUnresolved, "skipped_unresolved"),
            (Category::Pending, "pending"),
            (Category::HumanUat, "human_uat"),
            (Category::Issue, "issue"),
            (Category::Unknown, "unknown"),
        ];
        for (category, token) in all {
            assert_eq!(category.as_str(), token);
        }
    }

    #[test]
    fn kind_tokens_are_the_schema_tokens() {
        let all = [
            (Kind::Uat, "uat"),
            (Kind::Verification, "verification"),
            (Kind::Deferred, "deferred"),
            (Kind::Debug, "debug"),
            (Kind::Handoff, "handoff"),
            (Kind::Checkpoint, "checkpoint"),
            (Kind::ContextQuestions, "context_questions"),
            (Kind::WorkstreamIdle, "workstream_idle"),
        ];
        for (kind, token) in all {
            assert_eq!(kind.as_str(), token);
        }
    }

    #[test]
    fn lane_order_matches_the_d20_sort() {
        let mut lanes = [
            Lane::Deferred,
            Lane::Blocked,
            Lane::Fix,
            Lane::Decide,
            Lane::Test,
        ];
        lanes.sort_by_key(Lane::order);
        let names: Vec<&str> = lanes.iter().map(Lane::as_str).collect();
        assert_eq!(names, ["test", "decide", "fix", "blocked", "deferred"]);
    }

    #[test]
    fn the_leading_status_keyword_ends_at_upstreams_delimiters_only() {
        for closed in [
            "resolved",
            "Resolved 2026-11-27 \u{2014} abc",
            "resolved, see 3",
            "resolved; done",
            "resolved: x",
            "resolved(x)",
            "resolved\u{2013}x",
            "  resolved\u{a0}later",
        ] {
            assert_eq!(leading_status_keyword(closed), "resolved", "{closed:?}");
        }
        for open in [
            "resolved-pending",
            "resolved.",
            "resolved/x",
            "**resolved**",
            "not resolved",
            "",
        ] {
            assert_ne!(leading_status_keyword(open), "resolved", "{open:?}");
        }
    }
}
