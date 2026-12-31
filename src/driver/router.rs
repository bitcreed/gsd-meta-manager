//! Observed project state to next GSD command. Pure (no I/O, model or clock), and
//! `ProjectState::phase_disk_statuses` is indexed, never iterated, so the same state gives the same
//! choice.
//! An uncovered state parks, never guesses. `WAITING.json` is deliberately unread: nothing writes
//! it. `--research-phase` is never emitted: it plans nothing, so it would be re-selected forever.

use crate::state_reader::disk_status::{DiskInference, DiskStatus};
use crate::state_reader::state_md;
use crate::state_reader::ProjectState;

pub const REASON_NO_RULE: &str = "router_no_rule";
/// The roadmap does not corroborate the target phase, so the router will not act on its disk
/// inference.
pub const REASON_STATE_UNVERIFIED: &str = "router_state_unverified";
pub const REASON_DEPENDENCY_UNSATISFIED: &str = "router_dependency_unsatisfied";

/// A recorded pause (STATE.md `paused_at`, or a role-less legacy `HANDOFF.json`), as gsd-core
/// `next.md` Gate 0. It parks because `/gsd-resume-work` is never emitted.
pub const REASON_GATE_PAUSED: &str = "gate_paused";
pub const REASON_GATE_VERIFICATION_HUMAN_NEEDED: &str = "gate_verification_human_needed";
/// Upstream routes this to `/gsd-plan-phase <N> --gaps`; deliberately parked here, under its own
/// reason so those parks can be counted.
pub const REASON_GATE_VERIFICATION_GAPS_FOUND: &str = "gate_verification_gaps_found";
/// The verification artifact is older than the summaries.
pub const REASON_GATE_VERIFICATION_STALE: &str = "gate_verification_stale";
pub const REASON_GATE_VERIFICATION_MISSING: &str = "gate_verification_missing";
pub const REASON_GATE_VERIFICATION_UNKNOWN: &str = "gate_verification_unknown";
/// gsd-core 1.15.0's `unparseable` key: the frontmatter block is not YAML, which re-running
/// execute-phase cannot fix.
pub const REASON_GATE_VERIFICATION_UNPARSEABLE: &str = "gate_verification_unparseable";
/// The staleness check could not run, which is not the same as finding nothing stale.
pub const REASON_GATE_STALE_CHECK_INDETERMINATE: &str = "gate_stale_check_indeterminate";
pub const REASON_GATE_UAT_OUTSTANDING: &str = "gate_uat_outstanding";
/// A non-empty `.planning/.continue-here.md`.
pub const REASON_GATE_CONTINUE_HERE_PROJECT: &str = "gate_continue_here_project";
/// A blocking-severity `.continue-here.md` row in the phase directory.
pub const REASON_GATE_CONTINUE_HERE_PHASE_BLOCKING: &str = "gate_continue_here_phase_blocking";
/// STATE.md declares the project `error` or `failed`.
pub const REASON_GATE_STATE_ERROR: &str = "gate_state_error";
/// STATE.md's Deferred Verification table names the phase.
pub const REASON_GATE_DEFERRED_VERIFICATION: &str = "gate_deferred_verification";
/// Summaries exist, but fewer than the plan count.
pub const REASON_GATE_PHASE_PARTIAL: &str = "gate_phase_partial";
/// `*-CONTEXT-DRAFT.md` without CONTEXT.md: gsd-core (v1.26.0) sends it back to an interactive
/// discussion and ends an unattended chain there.
pub const REASON_GATE_CONTEXT_DRAFT: &str = "gate_context_draft";

/// A closed set, separate from `crate::envelope::policy::ParkReason`. An uncovered case parks as
/// [`RouterReason::NoRule`], never under a new string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouterReason {
    NoRule,
    StateUnverified,
    DependencyUnsatisfied,
    GatePaused,
    GateVerificationHumanNeeded,
    /// Its own arm, so the cost of always-parking is measurable.
    GateVerificationGapsFound,
    GateVerificationStale,
    GateVerificationMissing,
    GateVerificationUnknown,
    /// Upstream 1.15.0's `unparseable`, 1:1.
    GateVerificationUnparseable,
    /// "Could not check" is not "checked, nothing is stale".
    GateStaleCheckIndeterminate,
    GateUatOutstanding,
    GateContinueHereProject,
    GateContinueHerePhaseBlocking,
    GateStateError,
    GateDeferredVerification,
    GatePhasePartial,
    GateContextDraft,
}

impl RouterReason {
    /// No wildcard, so a new reason is a compile error here.
    pub fn as_str(&self) -> &'static str {
        match self {
            RouterReason::NoRule => REASON_NO_RULE,
            RouterReason::StateUnverified => REASON_STATE_UNVERIFIED,
            RouterReason::DependencyUnsatisfied => REASON_DEPENDENCY_UNSATISFIED,
            RouterReason::GatePaused => REASON_GATE_PAUSED,
            RouterReason::GateVerificationHumanNeeded => REASON_GATE_VERIFICATION_HUMAN_NEEDED,
            RouterReason::GateVerificationGapsFound => REASON_GATE_VERIFICATION_GAPS_FOUND,
            RouterReason::GateVerificationStale => REASON_GATE_VERIFICATION_STALE,
            RouterReason::GateVerificationMissing => REASON_GATE_VERIFICATION_MISSING,
            RouterReason::GateVerificationUnknown => REASON_GATE_VERIFICATION_UNKNOWN,
            RouterReason::GateVerificationUnparseable => REASON_GATE_VERIFICATION_UNPARSEABLE,
            RouterReason::GateStaleCheckIndeterminate => REASON_GATE_STALE_CHECK_INDETERMINATE,
            RouterReason::GateUatOutstanding => REASON_GATE_UAT_OUTSTANDING,
            RouterReason::GateContinueHereProject => REASON_GATE_CONTINUE_HERE_PROJECT,
            RouterReason::GateContinueHerePhaseBlocking => REASON_GATE_CONTINUE_HERE_PHASE_BLOCKING,
            RouterReason::GateStateError => REASON_GATE_STATE_ERROR,
            RouterReason::GateDeferredVerification => REASON_GATE_DEFERRED_VERIFICATION,
            RouterReason::GatePhasePartial => REASON_GATE_PHASE_PARTIAL,
            RouterReason::GateContextDraft => REASON_GATE_CONTEXT_DRAFT,
        }
    }

    /// Declared as data so a test can enumerate the taxonomy.
    pub const ALL: &'static [RouterReason] = &[
        RouterReason::NoRule,
        RouterReason::StateUnverified,
        RouterReason::DependencyUnsatisfied,
        RouterReason::GatePaused,
        RouterReason::GateVerificationHumanNeeded,
        RouterReason::GateVerificationGapsFound,
        RouterReason::GateVerificationStale,
        RouterReason::GateVerificationMissing,
        RouterReason::GateVerificationUnknown,
        RouterReason::GateVerificationUnparseable,
        RouterReason::GateStaleCheckIndeterminate,
        RouterReason::GateUatOutstanding,
        RouterReason::GateContinueHereProject,
        RouterReason::GateContinueHerePhaseBlocking,
        RouterReason::GateStateError,
        RouterReason::GateDeferredVerification,
        RouterReason::GatePhasePartial,
        RouterReason::GateContextDraft,
    ];
}

/// No wildcard where it is matched. Every payload is one token from typed state, never artifact
/// text, so no agent prose reaches a command choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Run {
        /// The command, e.g. `/gsd-plan-phase 20`.
        command: String,
        /// From a closed set, never composed from anything the agent wrote.
        rationale: &'static str,
    },
    Park {
        reason: RouterReason,
        /// A phase number or status name, never a sentence or artifact content.
        detail: String,
    },
    /// The target's verification status is `passed`. Checked after every gate, so an open gate is
    /// never reported as victory.
    GoalMet,
    /// Like [`Decision::Park`] with [`RouterReason::NoRule`], but carries the observed status.
    NoRule {
        /// The observed disk status, as its stable identifier.
        observed: String,
    },
}

pub const RATIONALE_READY_TO_DISCUSS: &str =
    "the phase has no artifacts yet and its declared dependencies are satisfied, \
     so gathering context is the next step";

/// A closed set keeps agent output out of the rationale by construction.
pub const RATIONALE_READY_TO_PLAN: &str =
    "the phase has context or research on disk and no plans, so planning is the next step";

pub const RATIONALE_READY_TO_EXECUTE: &str =
    "the phase has plans and no summaries and its declared dependencies are \
     satisfied, so executing is the next step";

pub const COMMAND_DISCUSS_PHASE: &str = "/gsd-discuss-phase";
pub const COMMAND_PLAN_PHASE: &str = "/gsd-plan-phase";
pub const COMMAND_EXECUTE_PHASE: &str = "/gsd-execute-phase";

/// Everything the router may emit. `/gsd-verify-work` is deliberately absent: a human runs it to
/// unpark. Ship, autonomous, progress and the like are unreachable by construction;
/// `tests/driver_router_table.rs` proves the list exact.
pub const SAFE_COMMAND_ALPHABET: &[&str] = &[
    COMMAND_DISCUSS_PHASE,
    COMMAND_PLAN_PHASE,
    COMMAND_EXECUTE_PHASE,
];

/// Every emitted verb passes through here, so none is outside [`SAFE_COMMAND_ALPHABET`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouterAction {
    Discuss,
    Plan,
    Execute,
}

impl RouterAction {
    /// Exhaustive, so a fourth action is a deliberate widening of the alphabet.
    pub fn verb(self) -> &'static str {
        match self {
            RouterAction::Discuss => COMMAND_DISCUSS_PHASE,
            RouterAction::Plan => COMMAND_PLAN_PHASE,
            RouterAction::Execute => COMMAND_EXECUTE_PHASE,
        }
    }

    /// `phase` is validated as one plain path component (dry runs too), so no flag, second command
    /// or path gets in. The one place a command is composed.
    pub(crate) fn command_for(self, phase: &str) -> String {
        format!("{} {phase}", self.verb())
    }

    /// Walked by the both-directions guard.
    pub const ALL: &'static [RouterAction] = &[
        RouterAction::Discuss,
        RouterAction::Plan,
        RouterAction::Execute,
    ];
}

/// Data, not match arms, so a test can enumerate it: a rule without a test row, or the reverse,
/// fails the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleRow {
    /// Exactly one row per status, so row order never matters.
    pub observed: DiskStatus,
    pub action: RouterAction,
    /// Withhold the action while a declared dependency is incomplete. As upstream, `plan` rows have
    /// no such condition.
    pub requires_dependencies: bool,
    pub rationale: &'static str,
}

/// GSD's own forward-motion table, checked against the runtime by
/// `tests/driver_router_conformance.rs`. `partial` and `executed` are resolved by [`gate_for`];
/// `complete` is goal-met.
pub const RULE_TABLE: &[RuleRow] = &[
    RuleRow {
        observed: DiskStatus::NoDirectory,
        action: RouterAction::Discuss,
        requires_dependencies: true,
        rationale: RATIONALE_READY_TO_DISCUSS,
    },
    RuleRow {
        observed: DiskStatus::Empty,
        action: RouterAction::Discuss,
        requires_dependencies: true,
        rationale: RATIONALE_READY_TO_DISCUSS,
    },
    RuleRow {
        observed: DiskStatus::Discussed,
        action: RouterAction::Plan,
        requires_dependencies: false,
        rationale: RATIONALE_READY_TO_PLAN,
    },
    RuleRow {
        observed: DiskStatus::Researched,
        action: RouterAction::Plan,
        requires_dependencies: false,
        rationale: RATIONALE_READY_TO_PLAN,
    },
    RuleRow {
        observed: DiskStatus::Planned,
        action: RouterAction::Execute,
        requires_dependencies: true,
        rationale: RATIONALE_READY_TO_EXECUTE,
    },
];

/// GSD's own spelling, so a park record names the state the runtime names.
pub fn status_token(status: DiskStatus) -> &'static str {
    match status {
        DiskStatus::NoDirectory => "no_directory",
        DiskStatus::Empty => "empty",
        DiskStatus::Discussed => "discussed",
        DiskStatus::Researched => "researched",
        DiskStatus::Planned => "planned",
        DiskStatus::Partial => "partial",
        DiskStatus::Executed => "executed",
        DiskStatus::Complete => "complete",
    }
}

/// A roadmap phase with no disk inference. Not `no_directory`, which is an observation GSD routes
/// forward from: this is no observation, so it parks.
pub const OBSERVED_NO_INFERENCE: &str = "no_disk_inference";

/// Reads only the typed status from the verification frontmatter, so nothing the agent asserts
/// reaches it.
pub fn is_goal_met(inference: &DiskInference) -> bool {
    inference.verification_status.is_passed()
}

/// The first gate on the target. All park, so the order only picks the reason. Verification gates
/// apply to `executed` only: earlier, a missing report means "not yet".
/// The detail is a validated phase number or fixed token, never STATE.md or agent text: the journal
/// gets committed.
fn gate_for(
    state: &ProjectState,
    target_phase: &str,
    inference: &DiskInference,
) -> Option<(RouterReason, String)> {
    // A pause precedes everything, even a handoff the dashboard reads as stale. The detail is a
    // fixed token.
    if state.pause_recorded {
        return Some((RouterReason::GatePaused, "recorded_pause".to_string()));
    }

    // `is_error_status` matches exactly `error` or `failed`, so the detail is one of two known
    // tokens.
    if state_md::is_error_status(&state.status) {
        let token = if state.status.trim().eq_ignore_ascii_case("failed") {
            "failed"
        } else {
            "error"
        };
        return Some((RouterReason::GateStateError, token.to_string()));
    }

    if state.continue_here_present {
        return Some((
            RouterReason::GateContinueHereProject,
            // A fixed token, not the marker's contents.
            "project_root".to_string(),
        ));
    }

    if inference.status == DiskStatus::Executed {
        if let Some(reason) = verification_gate(inference) {
            return Some((reason, target_phase.to_string()));
        }
    }

    if inference.status == DiskStatus::Partial {
        return Some((RouterReason::GatePhasePartial, target_phase.to_string()));
    }

    // A blocking-severity ROW, never the file's existence: a stale marker with only `advisory` rows
    // would park every run forever.
    if inference.continue_here_blocking {
        return Some((
            RouterReason::GateContinueHerePhaseBlocking,
            target_phase.to_string(),
        ));
    }

    if inference.uat_status.is_upstream_blocking() {
        return Some((RouterReason::GateUatOutstanding, target_phase.to_string()));
    }

    // Both sides are reduced to the phase id: the cell may say `19`, `Phase 19` or `**19**`, and a
    // raw match would silently never fire.
    let convention = state.phase_id_convention;
    let target_id = phase_identity(target_phase, &state.identity, convention);
    if state
        .deferred_verification_phases
        .iter()
        .any(|phase| phase_identity(phase, &state.identity, convention) == target_id)
    {
        return Some((
            RouterReason::GateDeferredVerification,
            target_phase.to_string(),
        ));
    }

    // A phase past planning keeps its own answer: its draft is a leftover.
    if inference.has_context_draft
        && RULE_TABLE
            .iter()
            .any(|row| row.observed == inference.status)
    {
        return Some((RouterReason::GateContextDraft, target_phase.to_string()));
    }

    None
}

/// The id a written phase reference names; unrecognized text keeps its bytes. Pad-insensitive
/// (`07.1` is `7.1`); a milestone-prefixed id stays whole (`3-02` must not gate `3-01`); custom and
/// bracket use the identity context.
fn phase_identity(
    text: &str,
    identity: &crate::state_reader::phase_identity::IdentityContext,
    convention: crate::state_reader::phase_num::PhaseIdConvention,
) -> String {
    if identity.is_custom() || identity.is_bracket() {
        // Emphasis and a heading mark around the cell (`**AUTH**`, `#19`) are not
        // part of the id, as `extract_phase_id` strips them on the other path.
        let clean = text.replace(['*', '`', '~'], "");
        let clean = clean.trim().trim_start_matches('#').trim_start();
        return match identity.phase_from_prose(clean) {
            Some(id) => identity.key(&id),
            None => text.to_string(),
        };
    }
    match crate::state_reader::roadmap_md::extract_phase_id(text, convention) {
        Some(id) => crate::state_reader::phase_num::phase_key(&id),
        None => text.to_string(),
    }
}

/// No artifact is `missing`; one that yielded no status is "could not check". Both park; the split
/// only informs the journal.
fn verification_gate(inference: &DiskInference) -> Option<RouterReason> {
    use crate::state_reader::disk_status::VerificationStatus;

    match &inference.verification_status {
        // Upstream checks `gaps_found` before a newer SUMMARY. Its fingerprint staleness is not
        // derived here; both statuses park.
        VerificationStatus::GapsFound => Some(RouterReason::GateVerificationGapsFound),
        VerificationStatus::Stale => Some(RouterReason::GateVerificationStale),
        VerificationStatus::HumanNeeded => Some(RouterReason::GateVerificationHumanNeeded),
        VerificationStatus::Missing => Some(if inference.has_verification {
            RouterReason::GateStaleCheckIndeterminate
        } else {
            RouterReason::GateVerificationMissing
        }),
        VerificationStatus::Unknown(_) => Some(RouterReason::GateVerificationUnknown),
        VerificationStatus::Unparseable => Some(RouterReason::GateVerificationUnparseable),
        // The only status that is not a gate. An `executed` phase cannot carry it: the reader
        // promotes it to `complete`.
        VerificationStatus::Passed => None,
    }
}

/// gsd-core `init.manager`'s rule: disk `Complete`, or a ROADMAP tick outside the current milestone
/// (archived phases have no artifacts). A live phase beats a shipped one of the same number.
fn phase_is_complete(state: &ProjectState, number: &str) -> bool {
    if state
        .disk_status_for(number)
        .is_some_and(|inference| inference.status == DiskStatus::Complete)
    {
        return true;
    }
    let mut shipped = state
        .shipped_phases
        .iter()
        .filter(|phase| state.identity.same(&phase.number, number));
    match state.roadmap_phase(number) {
        Some(live) => {
            live.completed && !state.in_current_milestone(&live.number) && shipped.next().is_none()
        }
        None => shipped.any(|phase| phase.completed),
    }
}

/// Declared by the `**Depends on**:` line, never inferred from numbering. A dependency the roadmap
/// does not declare counts as unsatisfied (fail-closed).
fn unsatisfied_dependency(state: &ProjectState, target_phase: &str) -> Option<String> {
    let target = state.roadmap_phase(target_phase)?;

    target
        .depends_on
        .iter()
        .find(|dependency| !phase_is_complete(state, dependency))
        .cloned()
}

/// `visited` guards against cycles in the hand-written roadmap.
fn reaches(state: &ProjectState, from: &str, to: &str, visited: &mut Vec<String>) -> bool {
    if visited.iter().any(|seen| state.identity.same(seen, from)) {
        return false;
    }
    visited.push(from.to_string());

    let Some(phase) = state.roadmap_phase(from) else {
        return false;
    };
    if phase
        .depends_on
        .iter()
        .any(|dependency| state.identity.same(dependency, to))
    {
        return true;
    }
    phase
        .depends_on
        .iter()
        .any(|dependency| reaches(state, dependency, to, visited))
}

/// Either direction, as upstream: a half-executed dependent of the target collides too.
fn has_dependency_relationship(state: &ProjectState, a: &str, b: &str) -> bool {
    reaches(state, a, b, &mut Vec::new()) || reaches(state, b, a, &mut Vec::new())
}

/// Upstream also withholds for phases modified in the last five minutes. Deliberately not modeled:
/// [`decide`] has no clock, and the driven agent writes those files.
fn colliding_partial_phase(state: &ProjectState, target_phase: &str) -> Option<String> {
    state
        .phases
        .iter()
        .find(|phase| {
            !state.identity.same(&phase.number, target_phase)
                && state
                    .phase_disk_statuses
                    .get(&phase.number)
                    .is_some_and(|inference| inference.status == DiskStatus::Partial)
                && has_dependency_relationship(state, target_phase, &phase.number)
        })
        .map(|phase| phase.number.clone())
}

/// Pure. Order: roadmap corroboration, an observation exists, gates ([`gate_for`]), goal-met,
/// [`RULE_TABLE`], else park. There is no default arm.
pub fn decide(state: &ProjectState, target_phase: &str) -> Decision {
    // Pad-insensitive (`07.1` names `7.1`); detail and command keep the argv spelling.
    let Some(roadmap_phase) = state.roadmap_phase(target_phase) else {
        return Decision::Park {
            reason: RouterReason::StateUnverified,
            // The argv phase number, validated as a plain path component: one token, not prose.
            detail: target_phase.to_string(),
        };
    };

    // An absent entry is no observation, not an observation of absence.
    let Some(inference) = state.disk_status_for(target_phase) else {
        return Decision::NoRule {
            observed: OBSERVED_NO_INFERENCE.to_string(),
        };
    };

    // Gates before any forward motion.
    if let Some((reason, detail)) = gate_for(state, target_phase, inference) {
        return Decision::Park { reason, detail };
    }

    // Goal-met is read from the verification frontmatter, never from a claim.
    if is_goal_met(inference) {
        return Decision::GoalMet;
    }

    // Exactly one row can match, so `find` is enough.
    let Some(row) = RULE_TABLE
        .iter()
        .find(|row| row.observed == inference.status)
    else {
        return Decision::NoRule {
            observed: status_token(inference.status).to_string(),
        };
    };

    if row.requires_dependencies {
        if let Some(dependency) = unsatisfied_dependency(state, target_phase) {
            return Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: dependency,
            };
        }
    }

    if row.action == RouterAction::Execute {
        if let Some(colliding) = colliding_partial_phase(state, target_phase) {
            return Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: colliding,
            };
        }
    }

    // Numeric keeps its argv spelling. A custom id is spelled as declared and never launched
    // outside `[A-Za-z0-9._-]` or with a leading `-`. Bracket spells the resolved phase; `[GSD.02]
    // 05` never reaches a command.
    let spelled = if state.identity.is_bracket()
        || (state.identity.is_custom()
            && crate::state_reader::phase_num::PhaseNum::parse(&roadmap_phase.number).is_none())
    {
        match state.identity.command_spelling(&roadmap_phase.number) {
            Some(spelling) => spelling,
            None => {
                return Decision::Park {
                    reason: RouterReason::StateUnverified,
                    detail: format!("phase id {} is not command-safe", roadmap_phase.number),
                };
            }
        }
    } else {
        target_phase.to_string()
    };

    Decision::Run {
        command: row.action.command_for(&spelled),
        rationale: row.rationale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::disk_status::{DiskInference, UatStatus, VerificationStatus};
    use crate::state_reader::phase_num::PhaseIdConvention;
    use crate::state_reader::roadmap_md::{roadmap_milestones, RoadmapPhase};

    /// The order of `statuses` is a parameter so the determinism test can vary it.
    fn state_with(numbers: &[&str], statuses: &[(&str, DiskStatus)]) -> ProjectState {
        let mut state = ProjectState {
            phases: numbers.iter().map(|number| phase(number, &[])).collect(),
            ..Default::default()
        };
        for (number, status) in statuses {
            state.phase_disk_statuses.insert(
                (*number).to_string(),
                DiskInference {
                    status: *status,
                    ..Default::default()
                },
            );
        }
        state
    }

    fn phase(number: &str, depends_on: &[&str]) -> RoadmapPhase {
        RoadmapPhase {
            number: number.to_string(),
            name: String::new(),
            description: String::new(),
            completed: false,
            total_plans: 0,
            completed_plans: 0,
            depends_on: depends_on.iter().map(|d| (*d).to_string()).collect(),
        }
    }

    /// A state whose single target phase is `Executed` with `verification`.
    fn executed_with(verification: VerificationStatus, has_verification: bool) -> ProjectState {
        let mut state = state_with(&["20"], &[]);
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Executed,
                verification_status: verification,
                has_verification,
                ..Default::default()
            },
        );
        state
    }

    fn park_reason(decision: &Decision) -> RouterReason {
        match decision {
            Decision::Park { reason, .. } => *reason,
            other => panic!("expected a park, got {other:?}"),
        }
    }

    #[test]
    fn every_covered_state_routes_to_the_command_gsd_s_own_router_emits() {
        for (status, expected) in [
            (DiskStatus::NoDirectory, "/gsd-discuss-phase 20"),
            (DiskStatus::Empty, "/gsd-discuss-phase 20"),
            (DiskStatus::Discussed, "/gsd-plan-phase 20"),
            (DiskStatus::Researched, "/gsd-plan-phase 20"),
            (DiskStatus::Planned, "/gsd-execute-phase 20"),
        ] {
            let state = state_with(&["20"], &[("20", status)]);
            match decide(&state, "20") {
                Decision::Run { command, .. } => assert_eq!(
                    command, expected,
                    "the rule table is transcribed from GSD's own router \
                     (init.cjs:2022-2079); a command that disagrees with it means \
                     this router is driving a runtime that does not exist ({status:?})"
                ),
                other => panic!("{status:?} must route forward, got {other:?}"),
            }
        }
    }

    #[test]
    fn no_two_rows_accept_the_same_observed_state() {
        for (index, row) in RULE_TABLE.iter().enumerate() {
            for other in RULE_TABLE.iter().skip(index + 1) {
                assert_ne!(
                    row.observed, other.observed,
                    "two rows accepting one observed state makes 'the same state always \
                     yields the same choice' a property of arm ORDER rather than of the \
                     table, which is exactly the guarantee DRIVE-02 asks for"
                );
            }
        }
    }

    #[test]
    fn every_rule_row_produces_a_run_and_every_action_is_produced_by_a_row() {
        let mut produced: Vec<RouterAction> = Vec::new();

        for row in RULE_TABLE {
            let state = state_with(&["20"], &[("20", row.observed)]);
            match decide(&state, "20") {
                Decision::Run { command, rationale } => {
                    assert_eq!(
                        command,
                        row.action.command_for("20"),
                        "a row must route to its own action's command"
                    );
                    assert_eq!(
                        rationale, row.rationale,
                        "a row must carry its own rationale"
                    );
                    produced.push(row.action);
                }
                other => panic!(
                    "row {:?} produced no command: {other:?}. A row that produces nothing is \
                     a table wider than the truth it describes",
                    row.observed
                ),
            }
        }

        for action in RouterAction::ALL {
            assert!(
                produced.contains(action),
                "{action:?} is a declared action no rule row produces. An action reachable \
                 from no row is dead weight in the alphabet, and the guard fails in this \
                 direction precisely so the two lists cannot drift apart"
            );
        }
    }

    #[test]
    fn every_alphabet_member_is_the_verb_of_exactly_one_action() {
        let verbs: Vec<&str> = RouterAction::ALL.iter().map(|a| a.verb()).collect();
        assert_eq!(
            verbs.len(),
            SAFE_COMMAND_ALPHABET.len(),
            "the alphabet and the action set must be the same size, or one of them is \
             describing commands the other cannot produce"
        );
        for member in SAFE_COMMAND_ALPHABET {
            assert!(
                verbs.contains(member),
                "{member} is declared safe but no action emits it"
            );
        }
        for verb in &verbs {
            assert!(
                SAFE_COMMAND_ALPHABET.contains(verb),
                "{verb} is emitted by an action but is not declared safe"
            );
        }
    }

    #[test]
    fn no_emitted_command_can_carry_a_flag_or_a_second_token() {
        for action in RouterAction::ALL {
            let command = action.command_for("20");
            assert_eq!(
                command.split_whitespace().count(),
                2,
                "an emitted command is exactly a verb and a phase number: {command}"
            );
            assert!(
                !command.contains("--"),
                "no emitted command may carry a flag. `--research-phase` in particular is \
                 research-ONLY mode: it produces no plans, leaves the phase in the same \
                 observed state, and would therefore be re-selected forever — tripping the \
                 command-repeat detector for a bug rather than a stall. Got: {command}"
            );
        }
    }

    #[test]
    fn a_target_phase_the_roadmap_does_not_declare_parks_as_unverified() {
        // Present on disk, absent from the roadmap: inferred-only state.
        let state = state_with(&["19"], &[("20", DiskStatus::Discussed)]);

        assert_eq!(
            decide(&state, "20"),
            Decision::Park {
                reason: RouterReason::StateUnverified,
                detail: "20".to_string(),
            },
            "a disk inference the roadmap does not corroborate must never produce a \
             Run. Acting on it is acting on state nothing declared, which is the \
             'refuse to act on inferred-only state' rule this arm exists for"
        );
    }

    #[test]
    fn an_empty_phases_vector_parks_rather_than_routing() {
        let state = ProjectState::default();
        assert_eq!(
            decide(&state, "20"),
            Decision::Park {
                reason: RouterReason::StateUnverified,
                detail: "20".to_string(),
            },
            "a project whose roadmap declares nothing corroborates nothing"
        );
    }

    #[test]
    fn a_declared_phase_with_no_disk_entry_at_all_parks_rather_than_panicking() {
        for state in [
            // The map is empty.
            state_with(&["20"], &[]),
            // The map holds someone else's key.
            state_with(&["19", "20"], &[("19", DiskStatus::Complete)]),
        ] {
            assert_eq!(
                decide(&state, "20"),
                Decision::NoRule {
                    observed: OBSERVED_NO_INFERENCE.to_string(),
                },
                "an absent map entry is the ABSENCE of an observation, not an observation \
                 of `no_directory`. `parse_project_state` inserts one inference per roadmap \
                 phase, so a missing key means the value did not come from that reader — and \
                 routing forward from it would be a command chosen from nothing. It must \
                 also never be an index panic: the router runs inside a detached process \
                 whose whole value is surviving its parent"
            );
        }
    }

    #[test]
    fn a_state_the_table_does_not_cover_parks_as_no_rule_naming_it() {
        // `Complete` means verification passed, so only a hand-edited tree gets here; no rule
        // covers it.
        let mut state = state_with(&["20"], &[]);
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Complete,
                verification_status: VerificationStatus::HumanNeeded,
                has_verification: true,
                ..Default::default()
            },
        );

        assert_eq!(
            decide(&state, "20"),
            Decision::NoRule {
                observed: "complete".to_string(),
            },
            // The progress command is deliberately not spelled: `tests/driver_router_table.rs`
            // scans every executable line for command tokens, messages included.
            "an uncovered state must park NAMING itself. A router that guessed here — or \
             defaulted to the progress command, which is itself a router — would hide the \
             gap in the rule table behind a plausible command that re-selects forever"
        );
    }

    #[test]
    fn an_unsatisfied_declared_dependency_parks_rather_than_routing_forward() {
        let mut state = state_with(&[], &[]);
        state.phases = vec![phase("19", &[]), phase("20", &["19"])];
        state
            .phase_disk_statuses
            .insert("19".to_string(), DiskInference::default());
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );

        assert_eq!(
            decide(&state, "20"),
            Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: "19".to_string(),
            },
            "widening the goal to cover a dependency is a human's call, not a router's. \
             Upstream gates the execute action on deps_satisfied (init.cjs:2037) and so \
             does this row"
        );
    }

    #[test]
    fn a_satisfied_dependency_routes_forward_from_either_completion_source() {
        // The dependency's own disk status is Complete.
        let mut inferred = state_with(&[], &[]);
        inferred.phases = vec![phase("19", &[]), phase("20", &["19"])];
        inferred.phase_disk_statuses.insert(
            "19".to_string(),
            DiskInference {
                status: DiskStatus::Complete,
                verification_status: VerificationStatus::Passed,
                ..Default::default()
            },
        );
        inferred.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );

        let runs = |label: &str, state: &ProjectState| match decide(state, "20") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-execute-phase 20"),
            other => panic!(
                "a dependency completed via the {label} source must satisfy the condition: \
                 treating an archived phase as unfinished makes every dependent phase \
                 permanently unroutable. Got {other:?}"
            ),
        };
        let parks = |label: &str, state: &ProjectState| {
            assert_eq!(
                decide(state, "20"),
                Decision::Park {
                    reason: RouterReason::DependencyUnsatisfied,
                    detail: "19".to_string(),
                },
                "{label}"
            );
        };
        runs("inferred", &inferred);

        // A tick on a phase of the current milestone is not a verification.
        let mut ticked = inferred.clone();
        ticked.phases[0].completed = true;
        ticked
            .phase_disk_statuses
            .insert("19".to_string(), DiskInference::default());
        parks("ticked in the current milestone, not complete", &ticked);

        // A tick in a shipped milestone, with no artifacts left to infer from.
        let mut shipped = ticked.clone();
        let archived = shipped.phases.remove(0);
        shipped.phase_disk_statuses.remove("19");
        shipped.shipped_phases = vec![archived];
        runs("shipped collapse", &shipped);
        shipped.shipped_phases[0].completed = false;
        parks("in a shipped collapse, never ticked", &shipped);

        // A shipped milestone may also list its phases without a collapse.
        let milestones = roadmap_milestones(
            "## Milestones\n\n\
             - ✅ **v1.0 First** - Phases 1-19 (shipped 2026-01-01)\n\
             - 🚧 **v2.0 Second** - Phases 20-25 (in progress)\n",
            PhaseIdConvention::Legacy,
        );
        let mut listed = ticked.clone();
        listed.milestones = milestones;
        listed.milestone = "v2.0".to_string();
        assert!(!listed.in_current_milestone("19"));
        runs("listed in a shipped milestone", &listed);

        // One number, shipped once and live again: the live phase decides.
        let mut reused = listed.clone();
        reused.shipped_phases = vec![reused.phases[0].clone()];
        parks("the live phase of a reused number is not complete", &reused);
    }

    /// Decimal and zero-padded spellings name one phase in the argv target, `Depends on` and the
    /// roadmap row.
    #[test]
    fn decimal_and_padded_phase_ids_resolve_pad_insensitively() {
        let mut state = state_with(&[], &[]);
        state.phases = vec![phase("7", &[]), phase("7.1", &["07"])];
        state.phase_disk_statuses.insert(
            "7".to_string(),
            DiskInference {
                status: DiskStatus::Complete,
                verification_status: VerificationStatus::Passed,
                ..Default::default()
            },
        );
        state.phase_disk_statuses.insert(
            "7.1".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );
        for target in ["7.1", "07.1"] {
            match decide(&state, target) {
                Decision::Run { command, .. } => {
                    assert_eq!(command, format!("/gsd-execute-phase {target}"))
                }
                other => panic!("target {target:?} must route, got {other:?}"),
            }
        }

        // A padded `Depends on` that is NOT complete still parks, naming it as written: normalizing
        // must not satisfy it.
        state
            .phase_disk_statuses
            .insert("7".to_string(), DiskInference::default());
        assert_eq!(
            decide(&state, "07.1"),
            Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: "07".to_string(),
            }
        );

        // And 7.1 is not 7: a decimal phase is not its integer parent.
        assert!(state.roadmap_phase("7").is_some_and(|p| p.number == "7"));
        assert!(state.roadmap_phase("7.2").is_none());
    }

    #[test]
    fn the_deferred_verification_gate_is_pad_insensitive_for_decimal_phases() {
        for (cell, target) in [("07.1", "7.1"), ("Phase 7.1", "07.1"), ("05", "5")] {
            let mut state = state_with(&[target], &[(target, DiskStatus::Discussed)]);
            state.deferred_verification_phases = vec![cell.to_string()];
            assert_eq!(
                park_reason(&decide(&state, target)),
                RouterReason::GateDeferredVerification,
                "a G15 row `{cell}` names phase {target}"
            );
        }
        let mut parent = state_with(&["7.1"], &[("7.1", DiskStatus::Discussed)]);
        parent.deferred_verification_phases = vec!["07".to_string()];
        assert!(
            matches!(decide(&parent, "7.1"), Decision::Run { .. }),
            "phase 7's row is not inserted phase 7.1's gate"
        );
    }

    #[test]
    fn a_dependency_naming_a_phase_the_roadmap_does_not_declare_is_unsatisfied() {
        let mut state = state_with(&[], &[]);
        state.phases = vec![phase("20", &["99"])];
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );

        assert_eq!(
            park_reason(&decide(&state, "20")),
            RouterReason::DependencyUnsatisfied,
            "a dependency on something nobody can point at is not a satisfied dependency. \
             Fail-closed is the only defensible reading when the alternative is spawning \
             an agent"
        );
    }

    #[test]
    fn a_related_partial_phase_withholds_the_execute_action() {
        let mut state = state_with(&[], &[]);
        // 21 depends on 20: the reverse direction.
        state.phases = vec![phase("20", &[]), phase("21", &["20"])];
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );
        state.phase_disk_statuses.insert(
            "21".to_string(),
            DiskInference {
                status: DiskStatus::Partial,
                ..Default::default()
            },
        );

        assert_eq!(
            decide(&state, "20"),
            Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: "21".to_string(),
            },
            "upstream's collision filter checks the dependency relationship in BOTH \
             directions (init.cjs:1986-1988): a phase that depends on the target and is \
             itself half-executed is exactly as much of a collision as a dependency of the \
             target being half-executed"
        );
    }

    #[test]
    fn an_unrelated_partial_phase_does_not_withhold_the_execute_action() {
        let mut state = state_with(&[], &[]);
        state.phases = vec![phase("20", &[]), phase("21", &[])];
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );
        state.phase_disk_statuses.insert(
            "21".to_string(),
            DiskInference {
                status: DiskStatus::Partial,
                ..Default::default()
            },
        );

        match decide(&state, "20") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-execute-phase 20"),
            other => panic!(
                "the collision filter is scoped to phases with a DECLARED dependency \
                 relationship; withholding on every partial phase anywhere in the project \
                 would stop the driver on any half-finished unrelated work. Got {other:?}"
            ),
        }
    }

    #[test]
    fn a_dependency_cycle_terminates_rather_than_recursing_forever() {
        let mut state = state_with(&[], &[]);
        // Two phases naming each other is a typo away.
        state.phases = vec![phase("20", &["21"]), phase("21", &["20"])];
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );
        state.phase_disk_statuses.insert(
            "21".to_string(),
            DiskInference {
                status: DiskStatus::Partial,
                ..Default::default()
            },
        );

        assert_eq!(
            park_reason(&decide(&state, "20")),
            RouterReason::DependencyUnsatisfied,
            "the visited guard must make a cycle terminate; a stack overflow inside a \
             detached driver is a run that leaves no terminal record at all"
        );
    }

    #[test]
    fn the_plan_rows_carry_no_dependency_condition() {
        let mut state = state_with(&[], &[]);
        state.phases = vec![phase("19", &[]), phase("20", &["19"])];
        state
            .phase_disk_statuses
            .insert("19".to_string(), DiskInference::default());
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                ..Default::default()
            },
        );

        match decide(&state, "20") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-plan-phase 20"),
            other => panic!(
                "upstream gates `execute` and `discuss` on deps_satisfied and gates `plan` \
                 on nothing (init.cjs:2046-2054). Adding a condition upstream does not have \
                 is drift in the direction that looks safe and is still drift. Got {other:?}"
            ),
        }
    }

    #[test]
    fn every_verification_status_outside_passed_yields_its_own_gate_reason() {
        let cases = [
            (
                VerificationStatus::HumanNeeded,
                true,
                RouterReason::GateVerificationHumanNeeded,
            ),
            (
                VerificationStatus::GapsFound,
                true,
                RouterReason::GateVerificationGapsFound,
            ),
            (
                VerificationStatus::Stale,
                true,
                RouterReason::GateVerificationStale,
            ),
            (
                VerificationStatus::Missing,
                false,
                RouterReason::GateVerificationMissing,
            ),
            (
                VerificationStatus::Missing,
                true,
                RouterReason::GateStaleCheckIndeterminate,
            ),
            (
                VerificationStatus::Unknown("invented".to_string()),
                true,
                RouterReason::GateVerificationUnknown,
            ),
            (
                VerificationStatus::Unparseable,
                true,
                RouterReason::GateVerificationUnparseable,
            ),
        ];

        for (status, has_verification, expected) in cases {
            let state = executed_with(status.clone(), has_verification);
            assert_eq!(
                decide(&state, "20"),
                Decision::Park {
                    reason: expected,
                    detail: "20".to_string(),
                },
                "an executed phase whose verification is {status:?} (artifact present: \
                 {has_verification}) must park under its own reason. Folding gates \
                 together is how the always-park posture stops being measurable"
            );
        }
    }

    /// A recorded pause parks before every other gate; without it each state keeps its own reason.
    #[test]
    fn a_recorded_pause_parks_before_every_other_gate() {
        assert_eq!(RouterReason::GatePaused.as_str(), REASON_GATE_PAUSED);
        assert_eq!(REASON_GATE_PAUSED, "gate_paused");
        let paused = Decision::Park {
            reason: RouterReason::GatePaused,
            detail: "recorded_pause".to_string(),
        };
        let mut plain = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        plain.pause_recorded = true;
        assert_eq!(decide(&plain, "20"), paused);

        let mut loud = executed_with(VerificationStatus::GapsFound, true);
        loud.pause_recorded = true;
        loud.status = "error".to_string();
        loud.continue_here_present = true;
        assert_eq!(decide(&loud, "20"), paused);

        loud.pause_recorded = false;
        assert_eq!(
            decide(&loud, "20"),
            Decision::Park {
                reason: RouterReason::GateStateError,
                detail: "error".to_string(),
            },
            "without a recorded pause the state keeps its own reason"
        );
    }

    #[test]
    fn the_gaps_found_reason_is_distinct_from_every_other_gate_reason() {
        for reason in RouterReason::ALL {
            if *reason == RouterReason::GateVerificationGapsFound {
                continue;
            }
            assert_ne!(
                reason.as_str(),
                REASON_GATE_VERIFICATION_GAPS_FOUND,
                "gaps_found parks under its OWN reason so the cost of the always-park \
                 posture is a count over the journals rather than a memory. Upstream routes \
                 this state to a concrete command and this router deliberately does not; \
                 that choice has to be measurable"
            );
        }
    }

    #[test]
    fn the_stale_check_indeterminate_condition_parks_rather_than_proceeding() {
        // A verification artifact exists and yielded no status: the scan ran and
        // produced no conclusion.
        let state = executed_with(VerificationStatus::Missing, true);
        let decision = decide(&state, "20");

        assert_eq!(
            park_reason(&decision),
            RouterReason::GateStaleCheckIndeterminate,
            "'could not check' is not 'checked, nothing is stale' — the upstream source \
             says so in as many words (verification.cjs:343-357), and CONTEXT.md's refusal \
             to act on uncorroborated state settles it in favour of parking"
        );
        assert!(
            !matches!(decision, Decision::Run { .. }),
            "an indeterminate staleness check must never yield a forward command"
        );
    }

    #[test]
    fn a_gate_outranks_the_forward_rule_for_the_same_phase() {
        // `partial` is a state upstream emits no action for, and next.md's
        // resume prompt for an incomplete phase defaults to Stop.
        let state = state_with(&["20"], &[("20", DiskStatus::Partial)]);
        assert_eq!(
            park_reason(&decide(&state, "20")),
            RouterReason::GatePhasePartial,
            "an interrupted execution is a human's call to resume or abandon"
        );
    }

    #[test]
    fn each_project_level_and_phase_level_gate_yields_its_own_reason() {
        let mut error = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        error.status = "error".to_string();
        assert_eq!(
            decide(&error, "20"),
            Decision::Park {
                reason: RouterReason::GateStateError,
                detail: "error".to_string(),
            }
        );

        let mut failed = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        failed.status = "Failed".to_string();
        assert_eq!(
            decide(&failed, "20"),
            Decision::Park {
                reason: RouterReason::GateStateError,
                detail: "failed".to_string(),
            },
            "the detail is a token chosen by an explicit comparison, never the project's \
             raw status text echoed into a journal users commit (SAFE-04)"
        );

        let mut root_marker = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        root_marker.continue_here_present = true;
        assert_eq!(
            decide(&root_marker, "20"),
            Decision::Park {
                reason: RouterReason::GateContinueHereProject,
                detail: "project_root".to_string(),
            }
        );

        let mut phase_marker = state_with(&["20"], &[]);
        phase_marker.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                continue_here_blocking: true,
                ..Default::default()
            },
        );
        assert_eq!(
            park_reason(&decide(&phase_marker, "20")),
            RouterReason::GateContinueHerePhaseBlocking
        );

        let mut uat = state_with(&["20"], &[]);
        uat.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                uat_status: UatStatus::Blocked,
                ..Default::default()
            },
        );
        assert_eq!(
            park_reason(&decide(&uat, "20")),
            RouterReason::GateUatOutstanding
        );

        let mut deferred = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        deferred.deferred_verification_phases = vec!["20".to_string()];
        assert_eq!(
            park_reason(&decide(&deferred, "20")),
            RouterReason::GateDeferredVerification
        );
    }

    /// Phase `20` at `status` with an undecided discussion draft.
    fn drafted(status: DiskStatus) -> ProjectState {
        let mut state = state_with(&["20"], &[]);
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status,
                has_context_draft: true,
                ..Default::default()
            },
        );
        state
    }

    #[test]
    fn an_undecided_discussion_parks_wherever_a_rule_would_move_forward() {
        for row in RULE_TABLE {
            assert_eq!(
                decide(&drafted(row.observed), "20"),
                Decision::Park {
                    reason: RouterReason::GateContextDraft,
                    detail: "20".to_string(),
                },
                "{:?}",
                row.observed
            );
        }
        // A finished phase keeps its answer: the draft is a leftover.
        let mut done = drafted(DiskStatus::Complete);
        done.phase_disk_statuses
            .get_mut("20")
            .unwrap()
            .verification_status = VerificationStatus::Passed;
        assert_eq!(decide(&done, "20"), Decision::GoalMet);
    }

    /// Two directories hold the number, so nothing was read from either. gsd-core's
    /// `init.manager` offers to discuss such a phase, never to plan or execute it.
    #[test]
    fn a_number_several_directories_hold_is_discussed_and_never_executed() {
        let mut state = state_with(&["20"], &[("20", DiskStatus::NoDirectory)]);
        state
            .phase_disk_statuses
            .get_mut("20")
            .unwrap()
            .ambiguous_dirs = 2;
        match decide(&state, "20") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-discuss-phase 20"),
            other => panic!("upstream discusses such a phase, got {other:?}"),
        }
    }

    #[test]
    fn a_uat_status_outside_the_outstanding_set_is_not_a_gate() {
        let mut state = state_with(&["20"], &[]);
        // `status: deferred` is a human's explicit decision to proceed, not an unanswered question.
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                uat_status: UatStatus::Other("deferred".to_string()),
                ..Default::default()
            },
        );
        assert!(
            matches!(decide(&state, "20"), Decision::Run { .. }),
            "a `deferred` UAT must not park the run; the outstanding set is \
             uat-predicate.cjs:30-32's and nothing wider"
        );
    }

    #[test]
    fn a_deferred_verification_row_naming_another_phase_is_not_this_phase_s_gate() {
        let mut state = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        state.deferred_verification_phases = vec!["19".to_string()];
        assert!(
            matches!(decide(&state, "20"), Decision::Run { .. }),
            "G15 names WHICH phase owes a verification; parking phase 20 on phase 19's row \
             would make one deferred verification stop every phase in the project"
        );
    }

    #[test]
    fn milestone_prefixed_g15_names_the_whole_m_nn_phase() {
        use crate::state_reader::phase_num::PhaseIdConvention;
        let build = |cell: &str| {
            let mut state = state_with(
                &["3-01", "3-02"],
                &[("3-01", DiskStatus::Planned), ("3-02", DiskStatus::Planned)],
            );
            state.phase_id_convention = PhaseIdConvention::MilestonePrefixed;
            state.deferred_verification_phases = vec![cell.to_string()];
            state
        };
        // A sibling's row does not park the target...
        let sibling = build("3-02");
        assert!(
            matches!(decide(&sibling, "3-01"), Decision::Run { .. }),
            "a row for 3-02 must not gate 3-01"
        );
        // ...but it does park its own phase.
        assert_eq!(
            park_reason(&decide(&sibling, "3-02")),
            RouterReason::GateDeferredVerification
        );
        for cell in ["03-01", "Phase 3-01"] {
            assert_eq!(
                park_reason(&decide(&build(cell), "3-01")),
                RouterReason::GateDeferredVerification,
                "a G15 row `{cell}` names phase 3-01"
            );
        }
    }

    #[test]
    fn the_deferred_verification_gate_fires_on_every_spelling_a_state_table_uses() {
        // The cell may be spelled any way; a raw match would route past a phase that owes a
        // verification.
        for cell in [
            "19",
            "Phase 19",
            "phase 19",
            "**19**",
            "#19",
            "19-gitsafe-git-blast-radius-envelope",
        ] {
            let mut state = state_with(&["19"], &[("19", DiskStatus::Discussed)]);
            state.deferred_verification_phases = vec![cell.to_string()];
            assert_eq!(
                park_reason(&decide(&state, "19")),
                RouterReason::GateDeferredVerification,
                "a G15 row written as `{cell}` names phase 19 and must gate it. A \
                 gate that fires only on one spelling fails OPEN on every other, \
                 which is worse than an absent gate: it also answers `how often \
                 did this stop a run?` with a zero unrelated to the posture"
            );
        }

        // Normalizing must not equate different phases.
        let mut other = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        other.deferred_verification_phases = vec!["Phase 19".to_string()];
        assert!(
            matches!(decide(&other, "20"), Decision::Run { .. }),
            "phase 19's row, however spelled, is not phase 20's gate"
        );
    }

    #[test]
    fn the_documented_gate_precedence_decides_when_two_gates_are_observable_at_once() {
        // The project-level hard stop outranks the phase-level gate.
        let mut both = state_with(&["20"], &[]);
        both.continue_here_present = true;
        both.deferred_verification_phases = vec!["20".to_string()];
        both.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Executed,
                verification_status: VerificationStatus::HumanNeeded,
                has_verification: true,
                uat_status: UatStatus::Pending,
                ..Default::default()
            },
        );
        assert_eq!(
            park_reason(&decide(&both, "20")),
            RouterReason::GateContinueHereProject,
            "a project-wide hard stop outranks anything about one phase (next.md:46-58)"
        );

        // With the project-level stop cleared, the verification gate outranks UAT and deferred
        // verification.
        both.continue_here_present = false;
        assert_eq!(
            park_reason(&decide(&both, "20")),
            RouterReason::GateVerificationHumanNeeded,
            "the verification status is the most specific statement about the target, and \
             every arm here parks — so precedence chooses the REASON on the terminal \
             record, never whether the run stops"
        );

        // `gaps_found` and stale are values of one field here, so the order is proved on a pair
        // that can co-occur.
        let mut gaps = executed_with(VerificationStatus::GapsFound, true);
        gaps.deferred_verification_phases = vec!["20".to_string()];
        assert_eq!(
            park_reason(&decide(&gaps, "20")),
            RouterReason::GateVerificationGapsFound,
        );
    }

    #[test]
    fn a_target_phase_whose_verification_passed_is_goal_met() {
        let mut state = state_with(&["20"], &[]);
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Complete,
                verification_status: VerificationStatus::Passed,
                has_verification: true,
                ..Default::default()
            },
        );

        assert_eq!(
            decide(&state, "20"),
            Decision::GoalMet,
            "goal-met is the target phase's verification status being `passed` — a fact \
             about bytes the verifier wrote, read by the one shared reader (CONTEXT.md \
             OQ4). It is the ONLY producer of this arm"
        );
    }

    #[test]
    fn no_verification_status_other_than_passed_can_produce_goal_met() {
        for status in [
            VerificationStatus::HumanNeeded,
            VerificationStatus::GapsFound,
            VerificationStatus::Stale,
            VerificationStatus::Missing,
            VerificationStatus::Unknown("invented".to_string()),
            VerificationStatus::Unparseable,
        ] {
            for disk in [
                DiskStatus::NoDirectory,
                DiskStatus::Empty,
                DiskStatus::Discussed,
                DiskStatus::Researched,
                DiskStatus::Planned,
                DiskStatus::Partial,
                DiskStatus::Executed,
                DiskStatus::Complete,
            ] {
                let mut state = state_with(&["20"], &[]);
                state.phase_disk_statuses.insert(
                    "20".to_string(),
                    DiskInference {
                        status: disk,
                        verification_status: status.clone(),
                        has_verification: true,
                        ..Default::default()
                    },
                );
                assert_ne!(
                    decide(&state, "20"),
                    Decision::GoalMet,
                    "only a passing verification is a met goal. Anything else is either a \
                     forward command or a gate park ({disk:?} / {status:?})"
                );
            }
        }
    }

    #[test]
    fn an_open_gate_outranks_a_passing_verification() {
        let mut state = state_with(&["20"], &[]);
        state.deferred_verification_phases = vec!["20".to_string()];
        state.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Complete,
                verification_status: VerificationStatus::Passed,
                has_verification: true,
                ..Default::default()
            },
        );

        assert_eq!(
            park_reason(&decide(&state, "20")),
            RouterReason::GateDeferredVerification,
            "a passing verification beside an open human-judgement gate is a contradiction \
             on disk. Reporting victory over the gate is precisely the failure DRIVE-05 \
             exists to prevent, so the gate wins and the run parks naming it"
        );
    }

    #[test]
    fn decide_is_insensitive_to_the_insertion_order_of_the_phase_status_map() {
        // Two insertion orders: a router reading the `HashMap` in iteration order would disagree
        // with itself.
        let forward = state_with(
            &["18", "19", "20", "21"],
            &[
                ("18", DiskStatus::Complete),
                ("19", DiskStatus::Executed),
                ("20", DiskStatus::Discussed),
                ("21", DiskStatus::Empty),
            ],
        );
        let reversed = state_with(
            &["18", "19", "20", "21"],
            &[
                ("21", DiskStatus::Empty),
                ("20", DiskStatus::Discussed),
                ("19", DiskStatus::Executed),
                ("18", DiskStatus::Complete),
            ],
        );

        let expected = Decision::Run {
            command: "/gsd-plan-phase 20".to_string(),
            rationale: RATIONALE_READY_TO_PLAN,
        };

        for iteration in 0..100 {
            assert_eq!(
                decide(&forward, "20"),
                expected,
                "iteration {iteration}: an undefined-order map iterated by a routing \
                 decision falsifies the determinism criterion in a way no single test \
                 run reveals — the same binary over the same bytes would choose \
                 differently on different days"
            );
            assert_eq!(
                decide(&reversed, "20"),
                expected,
                "iteration {iteration}: two maps holding the same entries in different \
                 insertion orders must route identically; if they do not, the router \
                 is reading the map in iteration order"
            );
        }
    }

    #[test]
    fn every_router_reason_carries_its_own_stable_identifier() {
        let mut seen: Vec<&str> = RouterReason::ALL.iter().map(RouterReason::as_str).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(
            seen.len(),
            before,
            "two reasons sharing one identifier makes the terminal record ambiguous \
             about which one fired, which is exactly what the parked: carrier exists \
             to answer"
        );
        for identifier in seen {
            assert!(
                identifier.starts_with("router_") || identifier.starts_with("gate_"),
                "a reason must be greppable by producer: `router_` marks a refusal about \
                 the rule table and `gate_` a human-judgement gate the run refused to \
                 answer. Got: {identifier}"
            );
        }
    }

    #[test]
    fn every_gate_reason_is_reachable_from_some_observable_state() {
        // Every declared arm must be produced through `decide`.
        let mut produced: Vec<RouterReason> = Vec::new();
        let mut record = |decision: Decision| {
            if let Decision::Park { reason, .. } = decision {
                produced.push(reason);
            }
        };

        record(decide(&ProjectState::default(), "20"));

        for (status, has_verification) in [
            (VerificationStatus::HumanNeeded, true),
            (VerificationStatus::GapsFound, true),
            (VerificationStatus::Stale, true),
            (VerificationStatus::Missing, false),
            (VerificationStatus::Missing, true),
            (VerificationStatus::Unknown("x".to_string()), true),
            (VerificationStatus::Unparseable, true),
        ] {
            record(decide(&executed_with(status, has_verification), "20"));
        }

        record(decide(
            &state_with(&["20"], &[("20", DiskStatus::Partial)]),
            "20",
        ));

        let mut error = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        error.status = "error".to_string();
        record(decide(&error, "20"));

        let mut root = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        root.continue_here_present = true;
        record(decide(&root, "20"));

        let mut paused = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        paused.pause_recorded = true;
        record(decide(&paused, "20"));

        let mut blocking = state_with(&["20"], &[]);
        blocking.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                continue_here_blocking: true,
                ..Default::default()
            },
        );
        record(decide(&blocking, "20"));

        let mut uat = state_with(&["20"], &[]);
        uat.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Discussed,
                uat_status: UatStatus::Failed,
                ..Default::default()
            },
        );
        record(decide(&uat, "20"));

        let mut deferred = state_with(&["20"], &[("20", DiskStatus::Discussed)]);
        deferred.deferred_verification_phases = vec!["20".to_string()];
        record(decide(&deferred, "20"));

        record(decide(&drafted(DiskStatus::Researched), "20"));

        let mut dependency = state_with(&[], &[]);
        dependency.phases = vec![phase("19", &[]), phase("20", &["19"])];
        dependency
            .phase_disk_statuses
            .insert("19".to_string(), DiskInference::default());
        dependency.phase_disk_statuses.insert(
            "20".to_string(),
            DiskInference {
                status: DiskStatus::Planned,
                ..Default::default()
            },
        );
        record(decide(&dependency, "20"));

        for reason in RouterReason::ALL {
            // `NoRule` reaches a reader through `Decision::NoRule` rather than
            // through a `Park`, and its producer is asserted by
            // `a_state_the_table_does_not_cover_parks_as_no_rule_naming_it`.
            if *reason == RouterReason::NoRule {
                continue;
            }
            assert!(
                produced.contains(reason),
                "{reason:?} is declared in the taxonomy and produced by no observable \
                 state. A reason with no producer is a stub wearing a constant's clothes, \
                 and it makes `grep {}` in the journals silently answer zero",
                reason.as_str()
            );
        }
    }

    /// A custom-naming state declaring `ids`, spelled as ROADMAP headings would.
    fn custom_state(ids: &[&str], statuses: &[(&str, DiskStatus)]) -> ProjectState {
        use crate::state_reader::phase_identity::{IdentityConfig, IdentityContext, PhaseNaming};
        let mut state = state_with(ids, statuses);
        state.identity = IdentityContext {
            config: IdentityConfig {
                naming: PhaseNaming::Custom,
                project_code: Some("CCM".to_string()),
                ..Default::default()
            },
            declared: ids.iter().map(|id| (*id).to_string()).collect(),
            ..Default::default()
        };
        state
    }

    #[test]
    fn a_custom_target_runs_with_its_declared_spelling() {
        let state = custom_state(&["AUTH", "2"], &[("AUTH", DiskStatus::NoDirectory)]);
        for target in ["AUTH", "auth", "CCM-AUTH"] {
            match decide(&state, target) {
                Decision::Run { command, .. } => {
                    assert_eq!(command, "/gsd-discuss-phase AUTH", "target {target}")
                }
                other => panic!("target {target}: expected a Run, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_numeric_target_in_a_custom_project_keeps_its_argv_spelling() {
        let state = custom_state(&["AUTH", "2"], &[("2", DiskStatus::NoDirectory)]);
        for target in ["2", "02"] {
            match decide(&state, target) {
                Decision::Run { command, .. } => {
                    assert_eq!(command, format!("/gsd-discuss-phase {target}"))
                }
                other => panic!("expected a Run, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_custom_id_that_is_not_command_safe_is_parked_and_never_launched() {
        for unsafe_id in ["AUTH$X", "-rf", "A B", "a;b", "$(x)", "caf\u{e9}"] {
            let state = custom_state(&[unsafe_id], &[(unsafe_id, DiskStatus::NoDirectory)]);
            match decide(&state, unsafe_id) {
                Decision::Park { reason, detail } => {
                    assert_eq!(reason, RouterReason::StateUnverified, "{unsafe_id}");
                    assert_eq!(
                        detail,
                        format!("phase id {unsafe_id} is not command-safe"),
                        "{unsafe_id}"
                    );
                }
                other => panic!("{unsafe_id}: expected a Park, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_custom_id_the_roadmap_does_not_declare_is_still_unverified() {
        let state = custom_state(&["AUTH"], &[("AUTH", DiskStatus::NoDirectory)]);
        match decide(&state, "GHOST") {
            Decision::Park { reason, detail } => {
                assert_eq!(reason, RouterReason::StateUnverified);
                assert_eq!(detail, "GHOST");
            }
            other => panic!("expected a Park, got {other:?}"),
        }
    }

    /// Bracket convention, project code `GSD`, STATE milestone `v2.0` (so `GSD.02` is active);
    /// `ids` are qualified keys.
    fn bracket_state(ids: &[&str], statuses: &[(&str, DiskStatus)]) -> ProjectState {
        use crate::state_reader::phase_identity::{IdentityConfig, IdentityContext};
        use crate::state_reader::phase_num::PhaseIdConvention;
        let mut state = state_with(ids, statuses);
        state.phase_id_convention = PhaseIdConvention::Bracket;
        state.identity = IdentityContext {
            config: IdentityConfig {
                convention: PhaseIdConvention::Bracket,
                project_code: Some("GSD".to_string()),
                ..Default::default()
            },
            active_milestone: Some("GSD.02".to_string()),
            ..Default::default()
        };
        state
    }

    #[test]
    fn a_bracket_target_runs_the_bare_command_gsd_core_prints_for_the_active_milestone() {
        let state = bracket_state(
            &["GSD.01-05", "GSD.02-05"],
            &[
                ("GSD.01-05", DiskStatus::Planned),
                ("GSD.02-05", DiskStatus::Planned),
            ],
        );
        // One phase, spelled any way: one decision, one command.
        for target in ["5", "05", "GSD.02-05", "gsd.02-5"] {
            match decide(&state, target) {
                Decision::Run { command, .. } => {
                    assert_eq!(command, "/gsd-execute-phase 05", "target {target}")
                }
                other => panic!("target {target}: expected a Run, got {other:?}"),
            }
        }
        // The same number in another milestone is another phase and command.
        match decide(&state, "GSD.01-05") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-execute-phase GSD.01-05"),
            other => panic!("expected a Run, got {other:?}"),
        }
    }

    #[test]
    fn a_bracket_display_form_or_unqualifiable_target_is_unverified_and_never_launched() {
        let state = bracket_state(&["GSD.02-05"], &[("GSD.02-05", DiskStatus::Planned)]);
        for target in ["[GSD.02] 05", "GSD.2-5", "07", "05A"] {
            match decide(&state, target) {
                Decision::Park { reason, detail } => {
                    assert_eq!(reason, RouterReason::StateUnverified, "{target}");
                    assert_eq!(detail, target);
                }
                other => panic!("{target}: expected a Park, got {other:?}"),
            }
        }
        // Without an active milestone a bare token resolves to nothing: the
        // router parks rather than guess, while a qualified target still runs.
        let mut no_milestone = bracket_state(&["GSD.02-05"], &[("GSD.02-05", DiskStatus::Planned)]);
        no_milestone.identity.active_milestone = None;
        assert!(matches!(
            decide(&no_milestone, "05"),
            Decision::Park {
                reason: RouterReason::StateUnverified,
                ..
            }
        ));
        match decide(&no_milestone, "GSD.02-05") {
            Decision::Run { command, .. } => {
                assert_eq!(command, "/gsd-execute-phase GSD.02-05")
            }
            other => panic!("expected a Run, got {other:?}"),
        }
    }

    #[test]
    fn a_bracket_phase_waits_for_the_qualified_phase_it_depends_on() {
        // The reader stores `[GSD.02] 05` as `GSD.02-05`; the router finds it through the identity
        // context.
        let mut state = bracket_state(
            &["GSD.02-05", "GSD.02-07"],
            &[
                ("GSD.02-05", DiskStatus::Planned),
                ("GSD.02-07", DiskStatus::Planned),
            ],
        );
        state.phases[1].depends_on = vec!["GSD.02-05".to_string()];
        assert_eq!(
            decide(&state, "07"),
            Decision::Park {
                reason: RouterReason::DependencyUnsatisfied,
                detail: "GSD.02-05".to_string(),
            }
        );
        // The same dependency, spelled with another case and padding, is the
        // same phase.
        state.phases[1].depends_on = vec!["gsd.02-5".to_string()];
        assert_eq!(
            park_reason(&decide(&state, "07")),
            RouterReason::DependencyUnsatisfied
        );
        // A tick alone does not complete a phase of the current milestone.
        state.phases[0].completed = true;
        assert_eq!(
            park_reason(&decide(&state, "07")),
            RouterReason::DependencyUnsatisfied
        );
        // Complete on disk, the dependency is satisfied and the phase routes.
        let complete = DiskInference {
            status: DiskStatus::Complete,
            ..Default::default()
        };
        state
            .phase_disk_statuses
            .insert("GSD.02-05".to_string(), complete.clone());
        match decide(&state, "07") {
            Decision::Run { command, .. } => assert_eq!(command, "/gsd-execute-phase 07"),
            other => panic!("expected a Run, got {other:?}"),
        }
        // A dependency on another milestone's phase is that phase, not `05` here.
        let mut other_milestone = bracket_state(
            &["GSD.01-05", "GSD.02-05", "GSD.02-07"],
            &[
                ("GSD.01-05", DiskStatus::Planned),
                ("GSD.02-05", DiskStatus::Planned),
                ("GSD.02-07", DiskStatus::Planned),
            ],
        );
        other_milestone
            .phase_disk_statuses
            .insert("GSD.01-05".to_string(), complete);
        other_milestone.phases[2].depends_on = vec!["GSD.01-05".to_string()];
        assert!(matches!(
            decide(&other_milestone, "07"),
            Decision::Run { .. }
        ));
    }

    #[test]
    fn a_custom_deferred_verification_row_gates_its_declared_id_in_any_spelling() {
        for cell in ["Phase AUTH", "AUTH", "auth", "CCM-AUTH", "**AUTH**"] {
            let mut state = custom_state(&["AUTH", "BILLING"], &[("AUTH", DiskStatus::Discussed)]);
            state.deferred_verification_phases = vec![cell.to_string()];
            for target in ["AUTH", "auth", "CCM-AUTH"] {
                let decision = decide(&state, target);
                assert!(
                    matches!(
                        decision,
                        Decision::Park {
                            reason: RouterReason::GateDeferredVerification,
                            ..
                        }
                    ),
                    "row `{cell}` gates target `{target}`, got {decision:?}"
                );
            }
        }
        // Another declared id's row is not this phase's gate.
        let mut other = custom_state(&["AUTH", "BILLING"], &[("AUTH", DiskStatus::Discussed)]);
        other.deferred_verification_phases = vec!["Phase BILLING".to_string()];
        assert!(matches!(decide(&other, "AUTH"), Decision::Run { .. }));
    }

    #[test]
    fn a_bracket_deferred_verification_row_gates_its_phase_in_any_spelling() {
        for cell in [
            "[GSD.02] 05: Real work",
            "[GSD.02] Phase 05",
            "Phase 05",
            "05",
        ] {
            let mut state = bracket_state(
                &["GSD.01-05", "GSD.02-05"],
                &[
                    ("GSD.01-05", DiskStatus::Discussed),
                    ("GSD.02-05", DiskStatus::Discussed),
                ],
            );
            state.deferred_verification_phases = vec![cell.to_string()];
            let decision = decide(&state, "05");
            assert!(
                matches!(
                    decision,
                    Decision::Park {
                        reason: RouterReason::GateDeferredVerification,
                        ..
                    }
                ),
                "row `{cell}` gates target 05, got {decision:?}"
            );
            // The same number in another milestone is another phase.
            assert!(
                matches!(decide(&state, "GSD.01-05"), Decision::Run { .. }),
                "row `{cell}` must not gate GSD.01-05"
            );
        }
    }

    #[test]
    fn a_bracket_project_never_puts_the_display_form_on_a_command_line() {
        let state = bracket_state(
            &["GSD.01-05", "GSD.02-05", "GSD.02-05.03"],
            &[
                ("GSD.01-05", DiskStatus::NoDirectory),
                ("GSD.02-05", DiskStatus::Discussed),
                ("GSD.02-05.03", DiskStatus::Planned),
            ],
        );
        for target in ["GSD.01-05", "GSD.02-05", "GSD.02-05.03", "05", "05.03"] {
            match decide(&state, target) {
                Decision::Run { command, .. } => {
                    assert!(!command.contains(['[', ']']), "{command}");
                    assert_eq!(command.matches(' ').count(), 1, "{command}");
                }
                other => panic!("{target}: expected a Run, got {other:?}"),
            }
        }
    }
}
