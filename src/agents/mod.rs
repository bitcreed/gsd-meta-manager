//! The agent observer: which GSD agents run in a project's worktrees now. It must not disturb them:
//! no disk write, no prune, fetch, gc, ref write or index refresh, no process inspection or runtime
//! invocation of its own, transcripts never read.
//! Never reads `$TMPDIR`, `WAVE_WORKTREE_MANIFEST` or `waves.json`. `tests/agents_scan.rs` enforces
//! the no-write rule.
//! [`AgentLiveness`] says nothing about a driver run; its run lock does.

pub mod adapters;
pub mod fixers;
pub mod processes;
pub mod unmerged;
pub mod waves;
pub mod workstream_scope;
pub mod worktree_phases;
pub mod worktree_plans;
pub mod worktrees;

use std::collections::{BTreeSet, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use adapters::{AdapterReport, AgentAdapter, ChildAgent, CoreSnapshot, Enrichment};
use processes::ProcessEvidence;
use worktrees::BranchPlan;

use crate::session_detector::{NoProcessProbe, ProcessProbe};
use crate::state_reader::disk_status;
use crate::state_reader::phase_identity::IdentityContext;
use crate::text::Untrusted;

/// `Unknown` means nothing was established, never dead or stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentLiveness {
    /// Activity within [`LIVE_SECS`].
    Live,
    /// Activity within [`IDLE_SECS`], but not within [`LIVE_SECS`].
    Idle,
    /// The runtime released the worktree lock and either a SUMMARY exists in
    /// the worktree or activity stopped more than [`LIVE_SECS`] ago.
    Finished,
    /// No activity for more than [`IDLE_SECS`] and nothing says it finished.
    Stalled,
    /// Recorded as ended, or inactive longer than [`MAX_AGENT_AGE_SECS`] (an aborted run's
    /// leftover); listed, but ignored by the dashboard summary.
    Ended,
    #[default]
    Unknown,
}

impl AgentLiveness {
    /// `Finished` is done work: it counts inside a running ladder or fix run but never switches one
    /// on, so an aborted run's leftovers do not hide the project's status.
    pub fn is_running(self) -> bool {
        matches!(self, AgentLiveness::Live | AgentLiveness::Idle)
    }
}

/// Activity at most this many seconds old is `Live`.
pub const LIVE_SECS: u64 = 120;
/// Activity at most this many seconds old (and older than [`LIVE_SECS`]) is `Idle`.
pub const IDLE_SECS: u64 = 600;
/// A day of inactivity is over; an agent still writing its transcript is never aged out.
pub const MAX_AGENT_AGE_SECS: u64 = 86_400;

/// Seconds from `then` to `now`; a `then` in the future is age 0.
fn age_secs(then: SystemTime, now: SystemTime) -> u64 {
    now.duration_since(then).map(|d| d.as_secs()).unwrap_or(0)
}

/// The one classifier every row and child goes through.
fn classify_facts(
    ended: bool,
    last_activity: Option<SystemTime>,
    lock_released: Option<bool>,
    summary_in_worktree: bool,
    evidence: ProcessEvidence,
    now: SystemTime,
) -> AgentLiveness {
    // A runtime process working in the worktree is fresher evidence than any recorded fact.
    if evidence == ProcessEvidence::RuntimeInside {
        return AgentLiveness::Live;
    }
    if ended {
        return AgentLiveness::Ended;
    }
    // The lock owner is gone, so every agent of its session is over, whatever else says.
    if evidence == ProcessEvidence::OwnerGone {
        return AgentLiveness::Ended;
    }
    let Some(last) = last_activity else {
        return AgentLiveness::Unknown;
    };
    let age = age_secs(last, now);
    // An aborted run's leftover is over whatever its lock says; strictly greater, like the other
    // bounds.
    if age > MAX_AGENT_AGE_SECS {
        return AgentLiveness::Ended;
    }
    if lock_released == Some(true) && (summary_in_worktree || age > LIVE_SECS) {
        return AgentLiveness::Finished;
    }
    if age <= LIVE_SECS {
        AgentLiveness::Live
    } else if age <= IDLE_SECS {
        AgentLiveness::Idle
    } else {
        AgentLiveness::Stalled
    }
}

/// [`classify_observed`] with no process evidence: the mtime-only answer.
pub fn classify_liveness(
    facts: Option<&Enrichment>,
    summary_in_worktree: bool,
    now: SystemTime,
) -> AgentLiveness {
    classify_observed(facts, summary_in_worktree, ProcessEvidence::Unknown, now)
}

/// Order: runtime inside → `Live`; `ended` or owner gone → `Ended`; no activity → `Unknown`; over
/// [`MAX_AGENT_AGE_SECS`] → `Ended`; lock released plus SUMMARY or over [`LIVE_SECS`] → `Finished`;
/// else by age. `Unknown` and `OwnerAlive` evidence change nothing.
pub fn classify_observed(
    facts: Option<&Enrichment>,
    summary_in_worktree: bool,
    evidence: ProcessEvidence,
    now: SystemTime,
) -> AgentLiveness {
    let Some(facts) = facts else {
        return match evidence {
            ProcessEvidence::RuntimeInside => AgentLiveness::Live,
            ProcessEvidence::OwnerGone => AgentLiveness::Ended,
            ProcessEvidence::Unknown | ProcessEvidence::OwnerAlive => AgentLiveness::Unknown,
        };
    };
    classify_facts(
        facts.ended,
        facts.last_activity,
        facts.lock_released,
        summary_in_worktree,
        evidence,
        now,
    )
}

/// A child has no lock of its own.
fn classify_child(mut child: ChildAgent, now: SystemTime) -> ChildAgent {
    child.liveness = classify_facts(
        child.ended,
        child.last_activity,
        None,
        false,
        ProcessEvidence::Unknown,
        now,
    );
    child
}

/// One agent worktree, with git's counts and whatever an adapter added.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentRow {
    pub path: PathBuf,
    pub branch: Option<Untrusted>,
    /// The validated agent id from the path or branch.
    pub agent_id: Option<String>,
    /// Plan id and spawn time from a Codex-style branch.
    pub branch_plan: Option<BranchPlan>,
    /// Plan id from GSD's ledger file (confirmation only).
    pub ledger_plan: Option<String>,
    pub locked: bool,
    /// Whether git reports the worktree prunable (its directory is gone).
    pub prunable: bool,
    /// Commits the worktree's HEAD carries beyond the main worktree's HEAD;
    /// `None` renders as `?`.
    pub commits_ahead: Option<u32>,
    /// Paths `git status --porcelain` reports; `None` renders as `?`.
    pub dirty: Option<u32>,
    /// The name of the adapter whose facts this row carries.
    pub adapter: Option<&'static str>,
    pub agent_type: Option<Untrusted>,
    pub description: Option<Untrusted>,
    pub last_activity: Option<SystemTime>,
    pub liveness: AgentLiveness,
    pub children: Vec<ChildAgent>,
    /// `None` for quick tasks and fixers: no tier yielded a plan id.
    pub plan: Option<waves::PlanRef>,
    /// This worktree holds the plan's SUMMARY: finished but not merged.
    pub summary_in_worktree: bool,
    /// Resolved at scan time; `None` for the project or an unattributed row. Never drawn.
    pub workstream: Option<String>,
}

/// One project's agents, as of one scan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectAgents {
    /// Agent worktree rows, sorted by path.
    pub rows: Vec<AgentRow>,
    /// Live agents with no worktree of their own, sorted by type then description.
    pub worktreeless: Vec<ChildAgent>,
    pub main_worktree: Option<PathBuf>,
    /// The base commit counts are measured from.
    pub base_sha: Option<String>,
    pub scanned_at: Option<SystemTime>,
    /// The code-review fix-run estimate ([`fixers::estimate`]); `None` unless
    /// a running (`Live` or `Idle`) unattributed `gsd-code-fixer` row exists.
    pub fixer_estimate: Option<fixers::FixerEstimate>,
    /// Finished work on any non-prunable linked worktree whose SUMMARY main lacks, sorted by key.
    pub unmerged: Vec<unmerged::UnmergedItem>,
    /// Roadmap phases that exist only in a linked worktree
    /// ([`worktree_phases::detect`]), sorted by phase number.
    pub worktree_phases: Vec<worktree_phases::WorktreePhase>,
    /// Phases whose plans only a linked worktree holds; display only, never merged into
    /// `ProjectState`.
    pub worktree_plans: Vec<worktree_plans::WorktreePlans>,
    /// Per workstream with something to list, sorted by name; never mixed with the project's lists
    /// above.
    pub workstreams: Vec<WorkstreamAgents>,
}

/// One workstream's agents-scan lists: what [`ProjectAgents`] carries for the
/// project, detected inside `.planning/workstreams/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkstreamAgents {
    /// Third-party text, drawn only when `worktree_only`; the renderer escapes it.
    pub name: String,
    /// No copy in main: its phases come from linked worktrees alone.
    pub worktree_only: bool,
    /// See [`ProjectAgents::unmerged`].
    pub unmerged: Vec<unmerged::UnmergedItem>,
    /// See [`ProjectAgents::worktree_phases`].
    pub worktree_phases: Vec<worktree_phases::WorktreePhase>,
    /// See [`ProjectAgents::worktree_plans`].
    pub worktree_plans: Vec<worktree_plans::WorktreePlans>,
}

/// Run one adapter, turning a panic into an empty report.
fn run_adapter(
    adapter: &dyn AgentAdapter,
    snap: &CoreSnapshot<'_>,
) -> (&'static str, AdapterReport) {
    let name = catch_unwind(AssertUnwindSafe(|| adapter.name())).unwrap_or("<unnamed adapter>");
    match catch_unwind(AssertUnwindSafe(|| adapter.enrich(snap))) {
        Ok(report) => (name, report),
        Err(_) => {
            tracing::warn!(
                adapter = name,
                "agent adapter panicked; its facts are dropped for this scan"
            );
            (name, AdapterReport::default())
        }
    }
}

/// Only entry names are read; FIX and GAPCLOSURE summaries never pair. An unreadable directory is
/// `false`.
fn worktree_holds_summary(
    phase_dir: &Path,
    plan: &waves::PlanRef,
    identity: &IdentityContext,
) -> bool {
    let Ok(entries) = std::fs::read_dir(phase_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        if name.contains("-FIX-") || name.ends_with("-GAPCLOSURE-SUMMARY.md") {
            return false;
        }
        name.strip_suffix("-SUMMARY.md")
            .and_then(|stem| waves::plan_ref_of_stem(identity, stem))
            .is_some_and(|found| found == *plan)
    })
}

/// First claim wins; only `Live` worktree-less agents are kept. Public so tests can feed a
/// test-only adapter. No process evidence.
pub fn scan_project_with(
    project_root: &Path,
    adapters: &[Box<dyn AgentAdapter>],
    now: SystemTime,
) -> ProjectAgents {
    scan_project_with_probe(project_root, adapters, &NoProcessProbe, now)
}

/// [`scan_project_with`] plus process evidence per agent row from `probe`.
pub fn scan_project_with_probe(
    project_root: &Path,
    adapters: &[Box<dyn AgentAdapter>],
    probe: &dyn ProcessProbe,
    now: SystemTime,
) -> ProjectAgents {
    let core = worktrees::scan_worktrees(project_root);
    let mut roots: Vec<PathBuf> = vec![project_root.to_path_buf()];
    if let Ok(canonical) = std::fs::canonicalize(project_root) {
        roots.push(canonical);
    }
    roots.extend(core.main_worktree.iter().cloned());
    roots.extend(core.worktrees.iter().map(|wt| wt.path.clone()));
    let snap = CoreSnapshot {
        project_root,
        main_worktree: core.main_worktree.as_deref(),
        worktrees: &core.worktrees,
        now,
    };

    let mut claims: Vec<Option<(&'static str, Enrichment)>> = vec![None; core.worktrees.len()];
    let mut worktreeless = Vec::new();
    for adapter in adapters {
        let (name, report) = run_adapter(adapter.as_ref(), &snap);
        for (index, facts) in report.per_worktree {
            if let Some(slot) = claims.get_mut(index) {
                if slot.is_none() {
                    *slot = Some((name, facts));
                }
            }
        }
        worktreeless.extend(report.worktreeless);
    }

    let base_sha = core.base_sha.as_deref();
    let planning = project_root.join(".planning");
    let mut workstream_names = workstream_scope::names(&planning);
    // Workstreams of an unmerged branch are scopes like the project's own, so an
    // agent on one of their plans is not attributed to the project.
    let worktree_only =
        workstream_scope::worktree_only_names(&core, project_root, &workstream_names);
    workstream_names.extend(worktree_only.iter().cloned());
    workstream_names.sort();
    // Read once per scan; custom and bracket ids are looked up through it.
    let scopes = workstream_scope::ScopeIdentities::load(&planning, &workstream_names);
    let identity = scopes.get(None);
    // The phases a worktree-only workstream took from the project stay the project's: in
    // the lists below, and for the agents that work on them.
    let moved: HashMap<&str, BTreeSet<String>> = worktree_only
        .iter()
        .map(|name| {
            let phases = workstream_scope::moved_phases(&core, project_root, name, identity);
            (name.as_str(), phases)
        })
        .collect();
    let is_moved = |workstream: &str, phase: &str| {
        moved
            .get(workstream)
            .is_some_and(|phases| phases.contains(&identity.key(phase)))
    };
    // `None` when main has no directory for it; each pair is looked up once per scan.
    let mut phase_dirs: HashMap<(Option<String>, waves::PlanPhase), Option<PathBuf>> =
        HashMap::new();
    let mut rows: Vec<AgentRow> = core
        .worktrees
        .iter()
        .zip(claims)
        .filter(|(wt, claim)| wt.agent_pattern || claim.is_some())
        .map(|(wt, claim)| {
            let (commits_ahead, dirty) = worktrees::worktree_counts(project_root, wt, base_sha);
            let facts = claim.as_ref().map(|(_, facts)| facts);
            // Attribution before classification: the SUMMARY check is keyed on the plan.
            let description = facts
                .and_then(|f| f.description.as_ref())
                .map(Untrusted::as_raw_for_logic_only);
            let branch_plan = wt.branch_plan.as_ref().map(|bp| bp.plan.as_str());
            // The first ledger name that is a plan of this project; a junk name
            // before it hides nothing.
            let ledger_plan = wt
                .ledger_plans
                .iter()
                .find(|name| waves::PlanRef::from_scope(identity, name).is_some())
                .cloned();
            // Tiers 1-3 cost nothing; only a row they leave unattributed pays for one `git log`
            // (tier 4) before the ledger (tier 5).
            let plan = waves::attribute_with(identity, description, branch_plan, None, None)
                .or_else(|| {
                    let scope = base_sha
                        .and_then(|base| worktrees::commit_subjects(project_root, wt, base))
                        .and_then(|subjects| waves::commit_scope_plan_with(identity, &subjects));
                    waves::attribute_with(
                        identity,
                        description,
                        branch_plan,
                        scope.as_deref(),
                        ledger_plan.as_deref(),
                    )
                });
            let wt_planning = core.in_checkout(&wt.path, Path::new(".planning"));
            // From names and directory listings only; a project without workstreams reads nothing.
            let workstream = plan.as_ref().and_then(|plan| {
                let branch = wt.branch.as_ref().map(Untrusted::as_raw_for_logic_only);
                let texts: Vec<&str> = description.into_iter().chain(branch).collect();
                let phase = plan.phase.to_string();
                let names: Vec<String> = workstream_names
                    .iter()
                    .filter(|name| !is_moved(name, &phase))
                    .cloned()
                    .collect();
                workstream_scope::resolve_with(
                    plan,
                    &texts,
                    &wt_planning,
                    &planning,
                    &names,
                    &scopes,
                )
            });
            // The SUMMARY is looked for in the same scope of the worktree as main's phase
            // directory.
            let summary_in_worktree = plan.as_ref().is_some_and(|plan| {
                let main_scope = workstream_scope::scope_planning(&planning, workstream.as_deref());
                let relative = phase_dirs
                    .entry((workstream.clone(), plan.phase.clone()))
                    .or_insert_with(|| {
                        disk_status::find_phase_dir_with(
                            &main_scope,
                            &plan.phase.padded(),
                            scopes.get(workstream.as_deref()),
                        )
                        .and_then(|dir| dir.strip_prefix(&main_scope).ok().map(Path::to_path_buf))
                    });
                let wt_scope =
                    workstream_scope::scope_planning(&wt_planning, workstream.as_deref());
                !wt.prunable
                    && relative.as_deref().is_some_and(|relative| {
                        worktree_holds_summary(
                            &wt_scope.join(relative),
                            plan,
                            scopes.get(workstream.as_deref()),
                        )
                    })
            });
            let evidence = processes::worktree_evidence(wt, probe, &roots);
            let liveness = classify_observed(facts, summary_in_worktree, evidence, now);
            let mut row = AgentRow {
                plan,
                workstream,
                summary_in_worktree,
                path: wt.path.clone(),
                branch: wt.branch.clone(),
                agent_id: wt.agent_id.clone(),
                branch_plan: wt.branch_plan.clone(),
                ledger_plan,
                locked: wt.locked.is_some(),
                prunable: wt.prunable,
                commits_ahead,
                dirty,
                liveness,
                ..AgentRow::default()
            };
            if let Some((name, facts)) = claim {
                row.adapter = Some(name);
                row.agent_type = facts.agent_type;
                row.description = facts.description;
                row.last_activity = facts.last_activity;
                row.children = facts
                    .children
                    .into_iter()
                    .map(|child| classify_child(child, now))
                    .collect();
            }
            row
        })
        .collect();
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    // Git counts only for a holder that is not already an agent row.
    let unmerged = unmerged::detect(&core, &rows, project_root);
    let worktree_phases = worktree_phases::detect(&core, &rows, project_root);
    let worktree_plans = worktree_plans::detect(&core, project_root);
    let workstreams: Vec<WorkstreamAgents> = workstream_names
        .iter()
        .filter_map(|name| {
            let rel = Path::new(".planning").join("workstreams").join(name);
            let mut entry = WorkstreamAgents {
                name: name.clone(),
                worktree_only: worktree_only.contains(name),
                unmerged: unmerged::detect_in(&core, &rows, project_root, &rel),
                worktree_phases: worktree_phases::detect_in(&core, &rows, project_root, &rel),
                worktree_plans: worktree_plans::detect_in(&core, project_root, &rel),
            };
            entry.unmerged.retain(|item| match &item.key {
                unmerged::UnmergedKey::Plan(plan) => !is_moved(name, &plan.phase.to_string()),
                unmerged::UnmergedKey::Quick(_) => true,
            });
            entry
                .worktree_phases
                .retain(|phase| !is_moved(name, &phase.id));
            entry
                .worktree_plans
                .retain(|plans| !is_moved(name, &plans.key));
            let empty = entry.unmerged.is_empty()
                && entry.worktree_phases.is_empty()
                && entry.worktree_plans.is_empty();
            (!empty).then_some(entry)
        })
        .collect();

    let raw = |value: &Option<Untrusted>| {
        value
            .as_ref()
            .map(|v| v.as_raw_for_logic_only().to_string())
    };
    let mut worktreeless: Vec<ChildAgent> = worktreeless
        .into_iter()
        .map(|child| classify_child(child, now))
        .filter(|child| child.liveness == AgentLiveness::Live)
        .collect();
    worktreeless.sort_by(|a, b| {
        (raw(&a.agent_type), raw(&a.description)).cmp(&(raw(&b.agent_type), raw(&b.description)))
    });

    let fixer_estimate = fixers::estimate(
        project_root,
        core.main_worktree.as_deref(),
        core.base_sha.as_deref(),
        &rows,
        &workstream_names,
        &scopes,
    );

    ProjectAgents {
        rows,
        worktreeless,
        main_worktree: core.main_worktree.clone(),
        base_sha: core.base_sha.clone(),
        scanned_at: Some(now),
        fixer_estimate,
        unmerged,
        worktree_phases,
        worktree_plans,
        workstreams,
    }
}

/// Shared by the scanning and the UI thread: atomics, so the UI never waits; `Relaxed` suffices as
/// the numbers guard nothing.
#[derive(Debug, Default)]
pub struct ScanCursor {
    /// The project being scanned, counted from 1; 0 before the first one.
    at: AtomicUsize,
    /// The project asked for, counted from 1; 0 for none.
    next: AtomicUsize,
}

impl ScanCursor {
    /// The project being scanned, or the last one once the scan is done. `None` before the
    /// first one.
    pub fn at(&self) -> Option<usize> {
        self.at.load(Ordering::Relaxed).checked_sub(1)
    }

    pub(crate) fn set_at(&self, index: usize) {
        self.at.store(index + 1, Ordering::Relaxed);
    }

    /// Scan `index` next, unless already done; replaces a pending request.
    pub fn ask_for(&self, index: usize) {
        self.next.store(index + 1, Ordering::Relaxed);
    }

    /// The project asked for, once per request.
    pub(crate) fn take_asked(&self) -> Option<usize> {
        self.next.swap(0, Ordering::Relaxed).checked_sub(1)
    }
}

/// Each project gets exactly one answer, in order, except that one `cursor` asks for comes next. A
/// panic yields an empty result for that project and the rest go on. `probe` is one process
/// snapshot for the whole scan; `cursor` is fresh per scan.
pub fn scan_projects_guarded(
    projects: &[(String, PathBuf)],
    probe: &dyn ProcessProbe,
    now: SystemTime,
    cursor: &ScanCursor,
    mut answer: impl FnMut(&str, &Path, ProjectAgents),
) {
    let adapters = catch_unwind(adapters::registered_adapters).unwrap_or_else(|_| {
        tracing::warn!("constructing the agent adapters panicked; scanning with none");
        Vec::new()
    });
    let mut to_do: Vec<usize> = (0..projects.len()).collect();
    while !to_do.is_empty() {
        let asked = cursor.take_asked();
        let turn = asked.and_then(|asked| to_do.iter().position(|index| *index == asked));
        let index = to_do.remove(turn.unwrap_or(0));
        cursor.set_at(index);
        let (alias, path) = &projects[index];
        let scan = catch_unwind(AssertUnwindSafe(|| {
            scan_project_with_probe(path, &adapters, probe, now)
        }));
        let agents = scan.unwrap_or_else(|_| {
            tracing::warn!(alias = %alias, "agent scan panicked; this project reports no agents this scan");
            ProjectAgents::default()
        });
        answer(alias, path, agents);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(now: SystemTime, age_secs: i64) -> Option<SystemTime> {
        Some(if age_secs >= 0 {
            now - Duration::from_secs(age_secs.unsigned_abs())
        } else {
            now + Duration::from_secs(age_secs.unsigned_abs())
        })
    }

    fn facts(now: SystemTime, age_secs: i64, lock_released: Option<bool>) -> Enrichment {
        Enrichment {
            last_activity: at(now, age_secs),
            lock_released,
            ..Enrichment::default()
        }
    }

    #[test]
    fn liveness_thresholds_at_and_one_second_past_each_boundary() {
        let now = SystemTime::now();
        let c = |age| classify_liveness(Some(&facts(now, age, None)), false, now);
        assert_eq!(c(0), AgentLiveness::Live);
        assert_eq!(c(120), AgentLiveness::Live);
        assert_eq!(c(121), AgentLiveness::Idle);
        assert_eq!(c(600), AgentLiveness::Idle);
        assert_eq!(c(601), AgentLiveness::Stalled);
        assert_eq!(LIVE_SECS, 120);
        assert_eq!(IDLE_SECS, 600);
    }

    #[test]
    fn a_future_mtime_is_age_zero() {
        let now = SystemTime::now();
        assert_eq!(
            classify_liveness(Some(&facts(now, -30, None)), false, now),
            AgentLiveness::Live
        );
    }

    #[test]
    fn ended_wins_over_every_other_fact() {
        let now = SystemTime::now();
        let mut f = facts(now, 0, Some(true));
        f.ended = true;
        assert_eq!(classify_liveness(Some(&f), true, now), AgentLiveness::Ended);
    }

    #[test]
    fn finished_needs_a_released_lock_and_a_summary_or_staleness() {
        let now = SystemTime::now();
        let c = |age, lock, summary| classify_liveness(Some(&facts(now, age, lock)), summary, now);
        assert_eq!(
            c(30, Some(true), false),
            AgentLiveness::Live,
            "fresh, no SUMMARY"
        );
        assert_eq!(
            c(30, Some(true), true),
            AgentLiveness::Finished,
            "SUMMARY in worktree"
        );
        assert_eq!(
            c(121, Some(true), false),
            AgentLiveness::Finished,
            "stale after release"
        );
        assert_eq!(
            c(601, Some(false), false),
            AgentLiveness::Stalled,
            "lock held"
        );
        assert_eq!(c(601, None, false), AgentLiveness::Stalled, "lock unknown");
    }

    /// At exactly [`MAX_AGENT_AGE_SECS`] a leftover still reads `Finished` or `Stalled`.
    #[test]
    fn an_agent_silent_past_the_age_bound_reads_ended() {
        assert_eq!(MAX_AGENT_AGE_SECS, 86_400);
        let now = SystemTime::now();
        let bound = i64::try_from(MAX_AGENT_AGE_SECS).expect("the bound fits an i64");
        let c = |age, lock, summary| classify_liveness(Some(&facts(now, age, lock)), summary, now);

        assert_eq!(c(bound, Some(true), false), AgentLiveness::Finished);
        assert_eq!(c(bound, Some(true), true), AgentLiveness::Finished);
        assert_eq!(c(bound, Some(false), false), AgentLiveness::Stalled);
        assert_eq!(c(bound, None, false), AgentLiveness::Stalled);

        let past = bound + 1;
        assert_eq!(c(past, Some(true), false), AgentLiveness::Ended, "released");
        assert_eq!(
            c(past, Some(true), true),
            AgentLiveness::Ended,
            "released, SUMMARY in worktree"
        );
        assert_eq!(c(past, Some(false), false), AgentLiveness::Ended, "held");
        assert_eq!(c(past, None, false), AgentLiveness::Ended, "lock unknown");

        let child = ChildAgent {
            last_activity: at(now, past),
            ..ChildAgent::default()
        };
        assert_eq!(classify_child(child, now).liveness, AgentLiveness::Ended);
    }

    /// Only a `Live` or `Idle` agent is running.
    #[test]
    fn only_live_and_idle_are_running() {
        use AgentLiveness::*;
        for (liveness, running) in [
            (Live, true),
            (Idle, true),
            (Finished, false),
            (Stalled, false),
            (Ended, false),
            (Unknown, false),
        ] {
            assert_eq!(liveness.is_running(), running, "{liveness:?}");
        }
    }

    /// Every (facts, summary) combination of the process-evidence grid.
    fn evidence_grid(now: SystemTime) -> Vec<(Option<Enrichment>, bool)> {
        let mut grid = Vec::new();
        for summary in [false, true] {
            grid.push((None, summary));
            grid.push((Some(Enrichment::default()), summary));
            for age in [0, 120, 121, 600, 601, 86_400, 86_401] {
                for lock in [None, Some(false), Some(true)] {
                    grid.push((Some(facts(now, age, lock)), summary));
                    let mut ended = facts(now, age, lock);
                    ended.ended = true;
                    grid.push((Some(ended), summary));
                }
            }
        }
        grid
    }

    /// An unknown or live owner never changes the mtime-only answer.
    #[test]
    fn unknown_and_owner_alive_equal_the_mtime_only_classifier() {
        let now = SystemTime::now();
        for (f, summary) in evidence_grid(now) {
            let expected = classify_liveness(f.as_ref(), summary, now);
            for evidence in [ProcessEvidence::Unknown, ProcessEvidence::OwnerAlive] {
                assert_eq!(
                    classify_observed(f.as_ref(), summary, evidence, now),
                    expected,
                    "{evidence:?} {f:?} summary={summary}"
                );
            }
        }
    }

    /// A gone owner ends every agent of its session, whatever the mtime says.
    #[test]
    fn owner_gone_is_ended_for_every_combination() {
        let now = SystemTime::now();
        for (f, summary) in evidence_grid(now) {
            assert_eq!(
                classify_observed(f.as_ref(), summary, ProcessEvidence::OwnerGone, now),
                AgentLiveness::Ended,
                "{f:?} summary={summary}"
            );
        }
    }

    /// A process working in the worktree right now reads `Live`, whatever the
    /// recorded facts say.
    #[test]
    fn runtime_inside_is_live_for_every_combination() {
        let now = SystemTime::now();
        for (f, summary) in evidence_grid(now) {
            assert_eq!(
                classify_observed(f.as_ref(), summary, ProcessEvidence::RuntimeInside, now),
                AgentLiveness::Live,
                "{f:?} summary={summary}"
            );
        }
        let stale = facts(now, 86_401, None);
        let mut ended = facts(now, 0, None);
        ended.ended = true;
        let released = facts(now, 30, Some(true));
        for (name, f, summary) in [
            ("no facts", None, false),
            ("stale past the age bound", Some(&stale), false),
            ("ended", Some(&ended), false),
            ("released lock with a SUMMARY", Some(&released), true),
        ] {
            assert_eq!(
                classify_observed(f, summary, ProcessEvidence::RuntimeInside, now),
                AgentLiveness::Live,
                "{name}"
            );
        }
    }

    #[test]
    fn no_adapter_data_is_unknown_never_stalled() {
        let now = SystemTime::now();
        assert_eq!(classify_liveness(None, false, now), AgentLiveness::Unknown);
        assert_eq!(
            classify_liveness(Some(&Enrichment::default()), false, now),
            AgentLiveness::Unknown,
            "facts without a last_activity establish nothing"
        );
        assert_eq!(AgentLiveness::default(), AgentLiveness::Unknown);
    }
}
