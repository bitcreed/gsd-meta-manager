//! The per-project wave model (AGENT-02): which wave a phase's run is in, and
//! which of its plans are running, queued, finished or done.
//!
//! **Pure.** Nothing here reads a file, runs git or looks at a clock. Every fact
//! it needs arrives already gathered: the agent rows from the scan
//! ([`super::scan_project_with`] attributes each row to a plan and stats its
//! worktree SUMMARY while it is scanning), and the plan files' own waves and
//! summaries from the disk inference the refresh already computed
//! ([`DiskInference::plan_waves`], [`DiskInference::summarized_plans`]).
//! [`derive`] therefore runs in the handler on the scan cadence and never at
//! render time — the doctrine `crate::state_reader::plan_waves` states for the
//! wave grouping it reuses.
//!
//! **Frontmatter `wave:` is the only authority on waves** (D-A10). GSD's
//! `waves.json` and the orchestrator's `WAVE_WORKTREE_MANIFEST` are never
//! consulted (D-A09), and a plan's NUMBER never orders or groups waves (D-A02):
//! plan 13-02 may run in wave 3 while 13-09 runs in wave 1.
//!
//! **Agent text is never a path.** A plan id captured from a description,
//! branch, commit subject or ledger name becomes a join key only after
//! [`PlanRef::from_id`] accepts it, which admits digits, dots between digits and
//! one dash — nothing that can walk a directory.
//!
//! **Transparency over flattery.** A plan whose SUMMARY sits only in its
//! agent's worktree is [`PlanState::Finished`], never [`PlanState::Done`]: the
//! orchestrator has not merged it, and the model always keeps the two apart.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::SystemTime;

use regex::Regex;

use super::adapters::ChildAgent;
use super::fixers::FixerEstimate;
use super::unmerged::{UnmergedItem, UnmergedKey, UnmergedState, GLYPH_UNMERGED, LABEL_UNMERGED};
use super::{AgentLiveness, AgentRow, ProjectAgents};
use crate::state_reader::disk_status::{plan_index, DiskInference};
use crate::state_reader::phase_identity::{self, IdentityContext};
use crate::state_reader::phase_num::{same_phase, PhaseNum};
use crate::state_reader::workstreams::WorkstreamState;
use crate::state_reader::ProjectState;

/// The phase half of a [`PlanRef`] (D-15, D-16): a numeric, decimal or `M-NN`
/// [`PhaseNum`], or the reader-validated id of a custom phase (`AUTH`) or the
/// qualified key of a bracket phase (`GSD.02-05`) that is not a number.
///
/// `Num` orders before `Id`, so every numeric ordering is the one `PhaseNum`
/// gave. An `Id` is only ever produced by [`IdentityContext::plan_scope`], which
/// returns a declared or canonical spelling and never the third-party text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlanPhase {
    Num(PhaseNum),
    Id(String),
}

impl PlanPhase {
    /// The phase of a reader-validated id: a [`PhaseNum`] when it parses as one,
    /// else the id as it is.
    pub fn from_id(id: &str) -> PlanPhase {
        match PhaseNum::parse(id) {
            Some(num) => PlanPhase::Num(num),
            None => PlanPhase::Id(id.to_string()),
        }
    }

    /// GSD's directory spelling: [`PhaseNum::padded`] for a number, the id as
    /// it is otherwise.
    pub fn padded(&self) -> String {
        match self {
            PlanPhase::Num(num) => num.padded(),
            PlanPhase::Id(id) => id.clone(),
        }
    }

    /// The number, when the phase is one.
    pub fn as_num(&self) -> Option<&PhaseNum> {
        match self {
            PlanPhase::Num(num) => Some(num),
            PlanPhase::Id(_) => None,
        }
    }
}

/// The canonical, unpadded spelling: [`PhaseNum`]'s for a number, the id for
/// an id. This is also what a phase lookup (`find_phase_dir_with`,
/// `roadmap_phase`) takes.
impl std::fmt::Display for PlanPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanPhase::Num(num) => write!(f, "{num}"),
            PlanPhase::Id(id) => f.write_str(id),
        }
    }
}

/// A number equals the phase only when the phase is that number.
impl PartialEq<PhaseNum> for PlanPhase {
    fn eq(&self, other: &PhaseNum) -> bool {
        matches!(self, PlanPhase::Num(num) if num == other)
    }
}

/// The other direction of [`PlanPhase`]` == `[`PhaseNum`], so `phase == plan.phase`
/// compiles with the number on the left (`ui::screens::detail`).
impl PartialEq<PlanPhase> for PhaseNum {
    fn eq(&self, other: &PlanPhase) -> bool {
        other == self
    }
}

/// A validated plan identity: the pad-insensitive join key every attribution
/// tier resolves to. `13-1` and `13-01` are one `PlanRef`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlanRef {
    pub phase: PlanPhase,
    pub plan: u32,
}

/// `^[0-9]+(\.[0-9]+)*(-[0-9]+)?$` — the only shape a captured id may have
/// before it becomes a join key (D-C10). A phase can have several decimal parts:
/// `15.2.1` is inserted into `15.2`. [`PlanRef::from_id`] additionally requires the
/// dash.
fn plan_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9]+(\.[0-9]+)*(-[0-9]+)?$").expect("static regex"))
}

/// Tier 1: GSD's own dispatch template, `Execute plan {plan} of phase {phase}`.
fn plan_of_phase_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bplan (\S+) of phase (\S+)").expect("static regex"))
}

/// Tier 2: `plan 04-06`, `plans 05-02 and 05-03` (the first one wins).
fn plan_dashed_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bplans? (\d+(?:\.\d+)*-\d+)\b").expect("static regex"))
}

/// Tier 4: a conventional-commit scope naming a plan, `feat(13-17): …`.
fn commit_scope_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z]+\((\d+(?:\.\d+)*-\d+)\):").expect("static regex"))
}

/// Tier 2 under [`reads_identity`]: `plan PRODUCT-BOUNDARY-01`,
/// `plans 05-02 and 05-03`, `plan 03-01-02`. The captured token is only a candidate: it becomes a
/// join key after [`IdentityContext::plan_scope`] resolves it.
fn plan_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bplans? ([A-Za-z0-9][A-Za-z0-9._-]*)").expect("static regex")
    })
}

/// Tier 4 under [`reads_identity`]: `feat(PRODUCT-BOUNDARY-01): …`.
fn commit_scope_wide_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^[a-z]+\(([A-Za-z0-9][A-Za-z0-9._-]*-\d+)\):").expect("static regex")
    })
}

/// Whether plan ids are read through the identity layer: a custom, bracket or
/// milestone-prefixed project. Every other project keeps the numeric-only grammar
/// byte for byte.
fn reads_identity(identity: &IdentityContext) -> bool {
    identity.is_custom() || identity.is_bracket() || identity.is_milestone_prefixed()
}

impl PlanRef {
    /// GSD's spelling: `13-02`, `07.1-03` — the phase padded, the plan two digits.
    pub fn label(&self) -> String {
        format!("{}-{:02}", self.phase.padded(), self.plan)
    }

    /// Parse a captured id. Only `^[0-9]+(\.[0-9]+)*-[0-9]+$` is accepted; the
    /// numbers then go through `disk_status::plan_index`, the same key the
    /// summary pairing uses, so `13-1` equals `13-01`. Anything else — a slug,
    /// a path, a bare plan number, an overflowing number — is `None`.
    pub fn from_id(id: &str) -> Option<PlanRef> {
        if !id.contains('-') || !plan_id_re().is_match(id) {
            return None;
        }
        let (phase, plan) = plan_index(id)?;
        Some(PlanRef {
            phase: PlanPhase::Num(phase),
            plan,
        })
    }

    /// The plan a `*-PLAN.md` / `*-SUMMARY.md` stem names (slug allowed).
    fn from_stem(stem: &str) -> Option<PlanRef> {
        let (phase, plan) = plan_index(stem)?;
        Some(PlanRef {
            phase: PlanPhase::Num(phase),
            plan,
        })
    }

    /// The plan a commit scope or plan id names under the project's identity
    /// (D-16): [`IdentityContext::plan_scope`], so a custom `{id}-NN`, an
    /// unqualified bracket `05-01` (the active milestone's `05`) and a numeric
    /// `05-01` all resolve, a milestone-prefixed `03-01-02` is plan 2 of `3-01`, and
    /// an ambiguous text (`02-01` with `SETUP-2` and `2` both declared) abstains. A
    /// numeric project answers [`PlanRef::from_id`] exactly.
    pub fn from_scope(identity: &IdentityContext, text: &str) -> Option<PlanRef> {
        if !reads_identity(identity) {
            return PlanRef::from_id(text);
        }
        let (phase, plan) = identity.plan_scope(text)?;
        Some(PlanRef {
            phase: PlanPhase::from_id(&phase),
            plan,
        })
    }
}

/// The plan a `*-PLAN.md` / `*-SUMMARY.md` stem names under the project's
/// identity. A numeric project reads the stem by its index ([`plan_index`]); a
/// custom, bracket or milestone-prefixed one reads the longest prefix of the stem
/// that is a scope (`AUTH-2-01-login` is plan 1 of `AUTH-2`, never of `AUTH`,
/// `05-01-setup` is plan 1 of the active milestone's `05`, `03-01-02-api` is plan 2
/// of `3-01`).
pub(crate) fn plan_ref_of_stem(identity: &IdentityContext, stem: &str) -> Option<PlanRef> {
    if !reads_identity(identity) {
        return PlanRef::from_stem(stem);
    }
    let mut cuts: Vec<usize> = stem.match_indices('-').map(|(at, _)| at).collect();
    cuts.push(stem.len());
    cuts.iter().rev().find_map(|&end| {
        let candidate = &stem[..end];
        let last = candidate.rsplit('-').next()?;
        if last.is_empty() || !last.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        PlanRef::from_scope(identity, candidate)
    })
}

/// [`plan_ref_of_stem`], or the bare index for a stem the identity reads as no plan.
/// For joining the ids of one pane.
pub(crate) fn plan_ref_or_index(identity: &IdentityContext, stem: &str) -> Option<PlanRef> {
    plan_ref_of_stem(identity, stem).or_else(|| PlanRef::from_stem(stem))
}

/// The plan `p` is when `stem` names it: [`plan_ref_of_stem`] without an
/// identity for a numeric ref, the owner's own stem forms for an id.
fn plan_matches_stem(p: &PlanRef, stem: &str) -> bool {
    match &p.phase {
        PlanPhase::Num(_) => PlanRef::from_stem(stem).as_ref() == Some(p),
        PlanPhase::Id(id) => {
            if let Some(number) = crate::state_reader::disk_status::plan_pair_key(stem, id) {
                return number == p.plan;
            }
            plan_of_bracket_stem(id, stem) == Some(p.plan)
        }
    }
}

/// The plan of the bracket phase `key` (`GSD.02-05`) that `stem` names: the qualified
/// stem (`GSD.02-05-01-x`), or the unqualified one (`05-01-x`) when its phase token is
/// the key's.
pub(super) fn plan_of_bracket_stem(key: &str, stem: &str) -> Option<u32> {
    let (_, token) = phase_identity::split_canonical(key)?;
    if let Some(rest) = stem.strip_prefix(&format!("{key}-")) {
        return rest.split('-').next()?.parse().ok();
    }
    let (phase, plan) = plan_index(stem)?;
    (PhaseNum::parse(&token)? == phase).then_some(plan)
}

/// The `(phase, plan)` index of a milestone-qualified bracket label
/// (`GSD.02-05-01` is (`5`, `1`)): the index of the text after `CODE.MM-`.
/// `None` for anything that does not start with such a qualifier.
fn unqualified_plan_index(id: &str) -> Option<(PhaseNum, u32)> {
    let (qualifier, rest) = id.split_once('-')?;
    let (code, milestone) = qualifier.split_once('.')?;
    let mut chars = code.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        || milestone.is_empty()
        || !milestone.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    plan_index(rest)
}

/// Whether two ids name one custom or bracket phase (a declared spelling folded
/// as the identity layer folds it, or one bracket key).
fn same_id(a: &str, b: &str) -> bool {
    if let (Some(x), Some(y)) = (
        phase_identity::bracket_key(a),
        phase_identity::bracket_key(b),
    ) {
        return x == y;
    }
    phase_identity::custom_fold(a) == phase_identity::custom_fold(b)
}

/// The one state each plan of the active phase is in (D-C10, amended by
/// RESEARCH Pattern 5 with `Finished`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlanState {
    /// Its SUMMARY is paired in the main worktree.
    Done,
    /// Not done in main, but its agent's worktree holds its SUMMARY, its
    /// agent reads `Finished`, or the scan lists it as unmerged worktree work
    /// in either state (quick 260929-szq, I-8): complete, not yet merged.
    Finished,
    /// A `Live` or `Idle` agent is attributed to it.
    Running,
    /// Every agent attributed to it is `Stalled`.
    Stalled,
    /// Anything else.
    Queued,
}

/// One plan's state as [`derive`] computed it (quick 260926-2l4, D-02).
///
/// `id` is the plan's stem exactly as the disk inference carries it
/// (`13-02-slug`), or, for a plan known only from an agent's attribution,
/// [`PlanRef::label`]. It is third-party filename text: a renderer puts it
/// through the UI's `shown()` escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStatus {
    pub id: String,
    pub state: PlanState,
}

/// One wave's plan-state counts.
///
/// `wave` is `None` for the trailing bucket of plans with no readable `wave:`,
/// which is shown but is never the current wave and never the denominator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WaveRow {
    pub wave: Option<u32>,
    pub done: u32,
    pub finished: u32,
    pub running: u32,
    pub stalled: u32,
    pub queued: u32,
    pub current: bool,
    /// Every plan of the wave with its state, in the wave's plan order. The
    /// counts above are a tally of exactly these states, so the two can never
    /// disagree. The Phases-tab Waves pane looks states up here (via
    /// [`AgentView::plan_state`]) and never re-derives them.
    pub plans: Vec<PlanStatus>,
}

impl WaveRow {
    /// `w2` for a numbered wave, `w?` for the unknown bucket — the stored
    /// number, never a position (`PlanWave::label`'s rule).
    pub fn label(&self) -> String {
        match self.wave {
            Some(n) => format!("w{n}"),
            None => "w?".to_string(),
        }
    }
}

/// One project's agents joined with its active phase's waves, as of one scan.
///
/// Everything a renderer needs, and nothing it has to compute: the dashboard
/// (25-04) and the Agents sub-view (25-05) read these fields and
/// [`AgentView::summary_forms`] only.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AgentView {
    /// The active phase when it is a number (the vote's winner, else the
    /// project's active phase); `None` for a custom or bracket phase, which
    /// [`Self::active_phase_id`] carries.
    pub active_phase: Option<PhaseNum>,
    /// The active phase as an id: the vote's winner, else
    /// `ProjectState::active_phase_id()` (never `completed_phases + 1` for a
    /// custom project). Always set by [`derive`]; for a numeric project it is
    /// `active_phase`'s canonical spelling.
    pub active_phase_id: Option<String>,
    /// [`Self::active_phase_id`] as the project writes it, when that differs
    /// from the id: the bracket display form `[GSD.02] 05` (phase 40 D-17).
    /// Display only; `None` for every numeric and custom phase.
    pub active_phase_display: Option<String>,
    /// The lowest numbered wave holding a plan not done in main.
    pub current_wave: Option<u32>,
    /// The highest numbered wave; the `w?` bucket never counts.
    pub max_wave: Option<u32>,
    /// `DiskInference.plan_count` — surviving plans only.
    pub plan_total: u32,
    pub done: u32,
    pub finished: u32,
    pub running: u32,
    pub stalled: u32,
    pub queued: u32,
    pub waves: Vec<WaveRow>,
    /// The per-plan states of a phase with no `wave:` metadata — the same
    /// plans, with the same states, the totals above count. Empty whenever
    /// `waves` is not.
    pub unwaved_plans: Vec<PlanStatus>,
    /// Agent rows in display order (liveness, then plan, then path).
    pub agents: Vec<AgentRow>,
    pub worktreeless: Vec<ChildAgent>,
    pub scanned_at: Option<SystemTime>,
    /// The code-review fix-run estimate, copied from
    /// [`ProjectAgents::fixer_estimate`]; drives the fixer summary forms.
    pub fixers: Option<FixerEstimate>,
    /// Unmerged worktree work, copied from [`ProjectAgents::unmerged`]
    /// (quick 260929-szq). Every UI surface reads this one scan-time list.
    pub unmerged: Vec<UnmergedItem>,
    /// Phases only a linked worktree holds, copied from
    /// [`ProjectAgents::worktree_phases`].
    pub worktree_phases: Vec<super::worktree_phases::WorktreePhase>,
    /// Phases whose plans only a linked worktree holds, copied from
    /// [`ProjectAgents::worktree_plans`] (quick 261014-0jv). The Phases tab and
    /// the Roadmap read this scan-time list; it never reaches `ProjectState`.
    pub worktree_plans: Vec<super::worktree_plans::WorktreePlans>,
    /// The workstream directory name this view describes; `None` for the
    /// project's own view. Identity only, never drawn.
    pub workstream: Option<String>,
    /// How this scope's phase and plan ids are read, from the state the view was
    /// derived from. A lookup by stem has to read the stem as the scan read the plans.
    pub identity: IdentityContext,
    /// Each workstream's own view, keyed by directory name (quick
    /// 261023-05i, I-1). Empty for a project with no workstream agent data and
    /// always empty inside a workstream's view. A workstream phase reads its
    /// own scope's view and never the project's bare-number one.
    pub workstreams: BTreeMap<String, AgentView>,
    /// The workstreams only a linked worktree holds, in name order: the scopes their
    /// phases are listed under. Each is empty but for its name and the project's
    /// identity, because the worktree's own planning files are not read; its phases
    /// and plans are in [`Self::workstreams`]. They stay out of
    /// [`ProjectState::workstreams`], which the driver and the inbox read: unmerged
    /// work must not steer a run in main. Always empty inside a workstream's view.
    pub worktree_workstreams: Vec<WorkstreamState>,
}

/// Strip the punctuation a sentence wraps around a captured token.
fn strip_trailing_punct(s: &str) -> &str {
    s.trim_end_matches(['.', ',', ';', ':', ')'])
}

/// Attribute one agent to a plan (D-C10), trying each source in priority order:
///
/// 1. the description, `plan X of phase Y` — a digits-only `X` means `Y-X`;
/// 2. the description, `plan(s) N-M`;
/// 3. the `p{plan}` component of a Codex-style branch (D-A06);
/// 4. the plan scope of the worktree's own commit subjects;
/// 5. GSD's `gsd-plan-head-before-*` ledger (confirmation only; often absent).
///
/// The first tier that yields a valid [`PlanRef`] wins; a tier whose capture
/// fails validation falls through to the next rather than ending the search.
///
/// The numeric-only form: [`attribute_with`] reads custom and bracket ids too.
pub fn attribute(
    description: Option<&str>,
    branch_plan: Option<&str>,
    commit_scope: Option<&str>,
    ledger_plan: Option<&str>,
) -> Option<PlanRef> {
    attribute_with(
        &IdentityContext::default(),
        description,
        branch_plan,
        commit_scope,
        ledger_plan,
    )
}

/// [`attribute`] under the project's identity (D-16, best effort).
///
/// Tiers 1, 2, 4 and 5 resolve their text through [`PlanRef::from_scope`], so a
/// custom `feat(PRODUCT-BOUNDARY-01)`, `Execute plan 01 of phase
/// PRODUCT-BOUNDARY` or `plan PRODUCT-BOUNDARY-01` attributes to plan 1 of
/// `PRODUCT-BOUNDARY`, an unqualified bracket `05-01` to the active milestone's
/// `05`, a milestone-prefixed `03-01-02` to plan 2 of `3-01`, and an ambiguous text
/// (`02-01` with `SETUP-2` and `2` declared) to nothing. Tier 3, the Codex branch's
/// `p{plan}`, stays numeric: the branch component is numeric by construction, one
/// phase and one plan. A numeric project answers [`attribute`] exactly.
pub fn attribute_with(
    identity: &IdentityContext,
    description: Option<&str>,
    branch_plan: Option<&str>,
    commit_scope: Option<&str>,
    ledger_plan: Option<&str>,
) -> Option<PlanRef> {
    let wide = reads_identity(identity);
    if let Some(desc) = description {
        if let Some(caps) = plan_of_phase_re().captures(desc) {
            let plan = strip_trailing_punct(&caps[1]);
            let phase = strip_trailing_punct(&caps[2]);
            let id = if !plan.is_empty() && plan.bytes().all(|b| b.is_ascii_digit()) {
                format!("{phase}-{plan}")
            } else {
                plan.to_string()
            };
            if let Some(found) = PlanRef::from_scope(identity, &id) {
                return Some(found);
            }
        }
        if wide {
            if let Some(caps) = plan_token_re().captures(desc) {
                if let Some(found) = PlanRef::from_scope(identity, strip_trailing_punct(&caps[1])) {
                    return Some(found);
                }
            }
        } else if let Some(caps) = plan_dashed_re().captures(desc) {
            if let Some(found) = PlanRef::from_id(&caps[1]) {
                return Some(found);
            }
        }
    }
    branch_plan
        .and_then(PlanRef::from_id)
        .or_else(|| commit_scope.and_then(|text| PlanRef::from_scope(identity, text)))
        .or_else(|| ledger_plan.and_then(|text| PlanRef::from_scope(identity, text)))
}

/// The plan named by the first subject carrying a `type(N-M):` scope, newest
/// first as `git log` lists them. `None` when no subject names a plan
/// (`fix: typo`, `chore(release): v1.8.0`).
pub fn commit_scope_plan(subjects: &[String]) -> Option<String> {
    subjects
        .iter()
        .find_map(|s| commit_scope_re().captures(s).map(|c| c[1].to_string()))
}

/// [`commit_scope_plan`] under the project's identity: a custom, bracket or
/// milestone-prefixed project also accepts a `[A-Za-z0-9._-]+-NN` scope, but only one
/// [`IdentityContext::plan_scope`] resolves (`feat(app-2)` is no plan, and an
/// ambiguous `feat(02-01)` abstains, D-16). A numeric project answers
/// [`commit_scope_plan`] exactly.
pub fn commit_scope_plan_with(identity: &IdentityContext, subjects: &[String]) -> Option<String> {
    if !reads_identity(identity) {
        return commit_scope_plan(subjects);
    }
    subjects.iter().find_map(|s| {
        let scope = commit_scope_wide_re().captures(s)?[1].to_string();
        PlanRef::from_scope(identity, &scope).map(|_| scope)
    })
}

/// Display rank: what is happening now first, what ended last.
fn liveness_rank(liveness: AgentLiveness) -> u8 {
    match liveness {
        AgentLiveness::Live => 0,
        AgentLiveness::Idle => 1,
        AgentLiveness::Finished => 2,
        AgentLiveness::Stalled => 3,
        AgentLiveness::Unknown => 4,
        AgentLiveness::Ended => 5,
    }
}

/// The total display order of agent rows: liveness rank, then plan (an
/// attributed row before an unattributed one), then path — which is unique per
/// worktree, so two derivations of one scan always order identically.
fn display_key(row: &AgentRow) -> (u8, bool, Option<&PlanRef>, &std::path::Path) {
    (
        liveness_rank(row.liveness),
        row.plan.is_none(),
        row.plan.as_ref(),
        row.path.as_path(),
    )
}

/// The disk inference for `phase`, pad-insensitively. `disk_status_for`
/// resolves through the roadmap; a map populated with another spelling of the
/// same phase (`5` for `05`) is found by the sorted key scan, so the choice is
/// deterministic whatever the `HashMap`'s order.
fn disk_for<'a>(state: &'a ProjectState, phase: &PlanPhase) -> Option<&'a DiskInference> {
    // A custom id or a bracket key resolves through the roadmap alone (its
    // spelling is the roadmap's).
    let PlanPhase::Num(phase) = phase else {
        return state.disk_status_for(&phase.to_string());
    };
    let padded = phase.padded();
    state.disk_status_for(&padded).or_else(|| {
        let mut keys: Vec<&String> = state
            .phase_disk_statuses
            .keys()
            .filter(|k| same_phase(k, &padded))
            .collect();
        keys.sort();
        keys.first().and_then(|k| state.phase_disk_statuses.get(*k))
    })
}

/// The state of one plan, from its main-worktree SUMMARY, whether the scan
/// lists it as unmerged worktree work (`listed`, either state), and the rows
/// attributed to it.
fn plan_state(done_in_main: bool, listed: bool, rows: &[&AgentRow]) -> PlanState {
    if done_in_main {
        return PlanState::Done;
    }
    if listed
        || rows
            .iter()
            .any(|r| r.summary_in_worktree || r.liveness == AgentLiveness::Finished)
    {
        return PlanState::Finished;
    }
    if rows
        .iter()
        .any(|r| matches!(r.liveness, AgentLiveness::Live | AgentLiveness::Idle))
    {
        return PlanState::Running;
    }
    if !rows.is_empty() && rows.iter().all(|r| r.liveness == AgentLiveness::Stalled) {
        return PlanState::Stalled;
    }
    PlanState::Queued
}

/// Add one plan's state to a set of counts.
fn tally(row: &mut WaveRow, state: PlanState) {
    match state {
        PlanState::Done => row.done += 1,
        PlanState::Finished => row.finished += 1,
        PlanState::Running => row.running += 1,
        PlanState::Stalled => row.stalled += 1,
        PlanState::Queued => row.queued += 1,
    }
}

/// Join one project's scan with its parsed state into an [`AgentView`].
///
/// * **Active phase (WR-01, CR-01):** a tiered vote, ties to the higher phase.
///   First the phase most attributed running (`Live` or `Idle`) rows name;
///   only when no attributed row is running, the phase most attributed
///   `Finished` or `Stalled` rows name; with neither,
///   `ProjectState::active_phase_number()`. `Ended` and `Unknown` never vote.
///   So an aborted run's leftovers from another phase never replace a live
///   wave's phase.
/// * **Plan universe:** every plan of that phase's `plan_waves` (the `w?`
///   bucket included). A phase whose plans carry no `wave:` has no waves to
///   draw; its universe is then the attributed plans plus the summarized ones.
/// * **Plan state:** see [`PlanState`]; each plan has exactly one.
/// * **Current wave:** the lowest numbered wave with a plan not `Done`.
///
/// Deterministic: two derivations of the same inputs compare equal.
///
/// **Scopes (quick 261023-05i).** The returned view is the project's: its
/// vote, plan states and wave counts read only rows with no workstream, while
/// its display list keeps every row (I-3). Each workstream that has scan data
/// or rows gets its own nested view in [`AgentView::workstreams`], derived the
/// same way from that workstream's parsed state (I-4: with no attributed row
/// its active phase falls back to that state's own).
///
/// A workstream the scan flags as only on a linked worktree, and that `state` does not
/// have, becomes a scope of its own in [`AgentView::worktree_workstreams`] with a nested
/// view, when it has a phase to show. The flag decides, not the absence from `state`:
/// while the project's state is not loaded yet, none of its workstreams are in it.
pub fn derive(agents: &ProjectAgents, state: &ProjectState) -> AgentView {
    let mut view = derive_scope(agents, state, None);
    for ws in &state.workstreams {
        if let Some(nested) = workstream_view(agents, &ws.name, &ws.state) {
            view.workstreams.insert(ws.name.clone(), nested);
        }
    }
    let worktree_only = agents
        .workstreams
        .iter()
        .filter(|entry| entry.worktree_only && !entry.worktree_phases.is_empty())
        .filter(|entry| !state.workstreams.iter().any(|ws| ws.name == entry.name));
    for entry in worktree_only {
        let scope = WorkstreamState {
            name: entry.name.clone(),
            state: ProjectState {
                identity: state.identity.clone(),
                ..ProjectState::default()
            },
            ..WorkstreamState::default()
        };
        if let Some(nested) = workstream_view(agents, &scope.name, &scope.state) {
            view.workstreams.insert(scope.name.clone(), nested);
            view.worktree_workstreams.push(scope);
        }
    }
    view
}

/// The nested view of the workstream `name`, read against `state`; `None` when the scan
/// has neither lists nor rows for it.
fn workstream_view(agents: &ProjectAgents, name: &str, state: &ProjectState) -> Option<AgentView> {
    let entry = agents.workstreams.iter().find(|w| w.name == name);
    let rows: Vec<AgentRow> = agents
        .rows
        .iter()
        .filter(|r| r.workstream.as_deref() == Some(name))
        .cloned()
        .collect();
    if entry.is_none() && rows.is_empty() {
        return None;
    }
    let scoped = ProjectAgents {
        rows,
        scanned_at: agents.scanned_at,
        unmerged: entry.map(|e| e.unmerged.clone()).unwrap_or_default(),
        worktree_phases: entry.map(|e| e.worktree_phases.clone()).unwrap_or_default(),
        worktree_plans: entry.map(|e| e.worktree_plans.clone()).unwrap_or_default(),
        ..ProjectAgents::default()
    };
    Some(derive_scope(&scoped, state, Some(name)))
}

/// One scope's view: attribution rows are those whose `workstream` equals
/// `workstream`; the display list is every row `agents` carries.
fn derive_scope(
    agents: &ProjectAgents,
    state: &ProjectState,
    workstream: Option<&str>,
) -> AgentView {
    let scope_rows = || {
        agents
            .rows
            .iter()
            .filter(move |r| r.workstream.as_deref() == workstream)
    };
    let identity = &state.identity;
    let vote = |counted: fn(AgentLiveness) -> bool| -> Option<PlanPhase> {
        let mut by_phase: Vec<(&PlanPhase, u32)> = Vec::new();
        for row in scope_rows() {
            if let (true, Some(plan)) = (counted(row.liveness), &row.plan) {
                match by_phase.iter_mut().find(|(phase, _)| **phase == plan.phase) {
                    Some((_, count)) => *count += 1,
                    None => by_phase.push((&plan.phase, 1)),
                }
            }
        }
        // The most votes wins and a tie goes to the later phase under the
        // identity order (the numeric order for a numeric project, D-05).
        by_phase
            .into_iter()
            .reduce(|best, next| match next.1.cmp(&best.1) {
                std::cmp::Ordering::Greater => next,
                std::cmp::Ordering::Less => best,
                std::cmp::Ordering::Equal => {
                    if identity.cmp(&next.0.to_string(), &best.0.to_string())
                        == std::cmp::Ordering::Greater
                    {
                        next
                    } else {
                        best
                    }
                }
            })
            .map(|(phase, _)| phase.clone())
    };
    let active = vote(|l| l.is_running())
        .or_else(|| vote(|l| matches!(l, AgentLiveness::Finished | AgentLiveness::Stalled)))
        .unwrap_or_else(|| PlanPhase::from_id(&state.active_phase_id()));
    let active_phase = active.as_num().cloned();
    let active_phase_id = Some(active.to_string());
    let active_phase_display = state.identity.display_id(&active.to_string());

    let empty = DiskInference::default();
    let di = disk_for(state, &active).unwrap_or(&empty);

    let rows_for = |plan: &PlanRef| -> Vec<&AgentRow> {
        scope_rows()
            .filter(|r| r.plan.as_ref() == Some(plan))
            .collect()
    };
    let is_listed = |plan: &PlanRef| {
        agents
            .unmerged
            .iter()
            .any(|i| matches!(&i.key, UnmergedKey::Plan(p) if p == plan))
    };
    let is_done = |stem: &str| di.summarized_plans.iter().any(|s| s == stem);
    let state_of = |stem: &str| {
        let plan = plan_ref_of_stem(identity, stem);
        let rows = plan.as_ref().map(rows_for).unwrap_or_default();
        let listed = plan.as_ref().is_some_and(is_listed);
        plan_state(is_done(stem), listed, &rows)
    };

    let mut totals = WaveRow::default();
    let mut waves: Vec<WaveRow> = Vec::new();
    let mut unwaved_plans: Vec<PlanStatus> = Vec::new();
    if di.plan_waves.is_empty() {
        // No wave metadata: count the plans something is known about, keyed by
        // PlanRef so a summarized `13-01-slug` and an agent on `13-01` are one.
        let mut universe: BTreeMap<Result<PlanRef, String>, bool> = BTreeMap::new();
        for stem in &di.summarized_plans {
            let key = plan_ref_of_stem(identity, stem).ok_or_else(|| stem.clone());
            universe.insert(key, true);
        }
        let listed_plans = agents.unmerged.iter().filter_map(|i| match &i.key {
            UnmergedKey::Plan(p) => Some(p),
            UnmergedKey::Quick(_) => None,
        });
        for plan in scope_rows()
            .filter_map(|r| r.plan.as_ref())
            .chain(listed_plans)
        {
            if plan.phase == active {
                universe.entry(Ok(plan.clone())).or_insert(false);
            }
        }
        for (key, done) in &universe {
            let rows = key.as_ref().map(rows_for).unwrap_or_default();
            let listed = key.as_ref().is_ok_and(is_listed);
            let s = plan_state(*done, listed, &rows);
            tally(&mut totals, s);
            // The summarized stem when one names this plan, else the label.
            let id = match key {
                Ok(plan) => di
                    .summarized_plans
                    .iter()
                    .find(|stem| plan_ref_of_stem(identity, stem).as_ref() == Some(plan))
                    .cloned()
                    .unwrap_or_else(|| plan.label()),
                Err(stem) => stem.clone(),
            };
            unwaved_plans.push(PlanStatus { id, state: s });
        }
    } else {
        for wave in &di.plan_waves {
            let mut row = WaveRow {
                wave: wave.wave,
                ..WaveRow::default()
            };
            for stem in &wave.plans {
                let s = state_of(stem);
                tally(&mut row, s);
                tally(&mut totals, s);
                row.plans.push(PlanStatus {
                    id: stem.clone(),
                    state: s,
                });
            }
            waves.push(row);
        }
    }

    let current_wave = waves
        .iter()
        .filter(|w| w.wave.is_some() && w.finished + w.running + w.stalled + w.queued > 0)
        .filter_map(|w| w.wave)
        .min();
    let max_wave = waves.iter().filter_map(|w| w.wave).max();
    for w in &mut waves {
        w.current = w.wave.is_some() && w.wave == current_wave;
    }

    let mut rows = agents.rows.clone();
    rows.sort_by(|a, b| display_key(a).cmp(&display_key(b)));

    AgentView {
        active_phase,
        active_phase_id,
        active_phase_display,
        current_wave,
        max_wave,
        plan_total: di.plan_count,
        done: totals.done,
        finished: totals.finished,
        running: totals.running,
        stalled: totals.stalled,
        queued: totals.queued,
        waves,
        unwaved_plans,
        agents: rows,
        worktreeless: agents.worktreeless.clone(),
        scanned_at: agents.scanned_at,
        fixers: agents.fixer_estimate.clone(),
        unmerged: agents.unmerged.clone(),
        worktree_phases: agents.worktree_phases.clone(),
        worktree_plans: agents.worktree_plans.clone(),
        workstream: workstream.map(str::to_string),
        identity: identity.clone(),
        workstreams: BTreeMap::new(),
        worktree_workstreams: Vec::new(),
    }
}

/// Wrap an active ladder with the unmerged count (I-7): the widest form gains
/// ` ∙ ∆N unmerged`, then every form gains ` ∙ ∆N`, then the narrowest form
/// stands bare. `n == 0` returns `forms` unchanged.
fn with_unmerged(forms: Vec<String>, n: u32) -> Vec<String> {
    if n == 0 || forms.is_empty() {
        return forms;
    }
    let mut out = Vec::with_capacity(forms.len() + 2);
    out.push(format!(
        "{} \u{2219} {GLYPH_UNMERGED}{n} {LABEL_UNMERGED}",
        forms[0]
    ));
    out.extend(
        forms
            .iter()
            .map(|f| format!("{f} \u{2219} {GLYPH_UNMERGED}{n}")),
    );
    out.extend(forms.last().cloned());
    out
}

impl AgentView {
    /// The worktree-held plans for `phase_number` (pad-insensitive: `09` finds
    /// key `9`), if a linked worktree holds plans main lacks (quick 261014-0jv).
    pub fn worktree_plans_for(
        &self,
        phase_number: &str,
    ) -> Option<&super::worktree_plans::WorktreePlans> {
        let key = crate::state_reader::phase_num::phase_key(phase_number);
        self.worktree_plans.iter().find(|wp| wp.key == key)
    }

    /// The plan `stem` names in this view's scope.
    pub fn plan_ref(&self, stem: &str) -> Option<PlanRef> {
        plan_ref_of_stem(&self.identity, stem)
    }

    /// The state [`derive`] computed for the plan `stem` names, looked up in
    /// the waves (or, for a phase without wave metadata, the unwaved list).
    ///
    /// Matches the exact id first, then any id with the same `NN-MM` plan
    /// index, so `13-02` finds `13-02-slug` and `13-2` finds `13-02`. In a
    /// milestone-prefixed project that index is the same for every plan of a phase,
    /// so the whole [`Self::plan_ref`] is compared instead. `None` when this view
    /// says nothing about that plan.
    pub fn plan_state(&self, stem: &str) -> Option<PlanState> {
        let all = || {
            self.waves
                .iter()
                .flat_map(|w| w.plans.iter())
                .chain(self.unwaved_plans.iter())
        };
        if let Some(found) = all().find(|p| p.id == stem) {
            return Some(found.state);
        }
        if self.identity.is_milestone_prefixed() {
            let wanted = self.plan_ref(stem)?;
            return all()
                .find(|p| self.plan_ref(&p.id).as_ref() == Some(&wanted))
                .map(|p| p.state);
        }
        if let Some(index) = plan_index(stem) {
            let by_index = all().find(|p| {
                plan_index(&p.id).as_ref() == Some(&index)
                    || unqualified_plan_index(&p.id).as_ref() == Some(&index)
            });
            if let Some(found) = by_index {
                return Some(found.state);
            }
        }
        // A plan known only from an agent carries its `PlanRef::label` (a
        // custom `AUTH-02`, a qualified bracket `GSD.02-05-01`); a stem follows
        // the label with its slug.
        all()
            .find(|p| {
                stem.strip_prefix(p.id.as_str())
                    .is_some_and(|rest| rest.starts_with('-'))
            })
            .map(|p| p.state)
    }

    /// Every unmerged item the scan listed — plans and quick tasks, in both
    /// states (I-7): the dashboard's `∆N`.
    pub fn pending_unmerged(&self) -> u32 {
        u32::try_from(self.unmerged.len()).unwrap_or(u32::MAX)
    }

    /// How many phases exist only in a linked worktree: the scope's own, and those of the
    /// workstreams main does not have ([`Self::worktree_workstreams`]). A phase that a
    /// workstream of main's lacks is not counted: that workstream has a dashboard line of
    /// its own.
    pub fn pending_worktree_phases(&self) -> u32 {
        let in_workstreams: usize = self
            .worktree_workstreams
            .iter()
            .filter_map(|ws| self.workstreams.get(&ws.name))
            .map(|view| view.worktree_phases.len())
            .sum();
        u32::try_from(self.worktree_phases.len() + in_workstreams).unwrap_or(u32::MAX)
    }

    /// The unmerged item for the plan `stem` names (`13-02-slug` finds
    /// `Plan(13-02)`), in either state.
    pub fn unmerged_plan(&self, stem: &str) -> Option<&UnmergedItem> {
        let names = |p: &PlanRef| {
            if self.identity.is_milestone_prefixed() {
                self.plan_ref(stem).as_ref() == Some(p)
            } else {
                plan_matches_stem(p, stem)
            }
        };
        self.unmerged
            .iter()
            .find(|i| matches!(&i.key, UnmergedKey::Plan(p) if names(p)))
    }

    /// How many unmerged plans (either state) belong to the phase `phase_key`
    /// names, pad-insensitively. A key that is not a number names a custom id or
    /// a bracket key: it counts the plans of that one phase (`AUTH` and `AUTH-2`
    /// stay apart: the ids are compared whole, never by prefix).
    pub fn unmerged_in_phase(&self, phase_key: &str) -> u32 {
        let numeric = PhaseNum::parse(phase_key);
        let wanted = phase_key.trim();
        let n = self
            .unmerged
            .iter()
            .filter(|i| match (&i.key, &numeric) {
                (UnmergedKey::Plan(p), Some(phase)) => p.phase == *phase,
                (UnmergedKey::Plan(p), None) => {
                    matches!(&p.phase, PlanPhase::Id(id) if same_id(id, wanted))
                }
                (UnmergedKey::Quick(_), _) => false,
            })
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Whether the worktree at `path` is the holder of an item that is
    /// awaiting merge (I-9).
    pub fn awaiting_merge_at(&self, path: &std::path::Path) -> bool {
        self.unmerged
            .iter()
            .any(|i| i.state == UnmergedState::AwaitingMerge && i.worktree == path)
    }

    /// Whether anything is running: a row that is `Live` or `Idle`
    /// ([`AgentLiveness::is_running`]), or any worktree-less agent (the scan
    /// keeps only live ones).
    ///
    /// `Finished` alone never switches the summary on (CR-01, amending RESEARCH
    /// Pattern 6's "live, idle or finished" per D-C14's "while agents are
    /// running"): an aborted run's leftovers must not hide the project's real
    /// status. A consequence: between a wave's last finisher and the
    /// orchestrator's merge nothing is running, so the Status cell shows the
    /// project's normal status.
    pub fn is_active(&self) -> bool {
        self.agents.iter().any(|r| r.liveness.is_running()) || !self.worktreeless.is_empty()
    }

    /// The dashboard Status-cell summary, widest form first (RESEARCH
    /// Pattern 6). The renderer takes the first form that fits its cell.
    ///
    /// Reads only this view's fields, so a UI test can build the view as a
    /// literal. `∙` is U+2219 BULLET OPERATOR, EAW Neutral and one cell wide.
    ///
    /// `P13` is the FIRST segment dropped [inferred — RESEARCH A3, deviating
    /// from D-C14's "drop from the right"]: the Phase column beside the cell
    /// already shows the phase, and at the common 13-cell width a right-drop
    /// would keep `P13 ∙ w2/11` and hide the running count, which is the point.
    ///
    /// A running view ([`Self::is_active`], CR-01) picks a ladder.
    /// Executor mode (the active phase has plans, and some Live or Idle row is
    /// attributed to one of them) yields the wave ladder, whose `done` counts
    /// plans summarized in MAIN only (quick 260929-szq, UX-SPEC (d));
    /// otherwise fixer mode (an estimate with at least one fixer,
    /// [`Self::fixer_forms`]) yields the fixer ladder; otherwise the view
    /// yields `N agents`, counting running rows and worktree-less agents only.
    /// So a leftover — `Finished`, or `Stalled` inside the age bound — beside
    /// a live worktree-less agent never picks the ladder.
    ///
    /// Unmerged worktree work (N = [`Self::pending_unmerged`], I-7) wraps any
    /// active ladder: `forms[0] ∙ ∆N unmerged`, then each form `∙ ∆N`, then
    /// the narrowest form bare. An inactive view yields `∆N unmerged`, `∆N`;
    /// with S stalled rows `∆N unmerged ∙ S stalled`, `∆N ∙ S stalled`,
    /// `S stalled`; with only stalled rows `S stalled`; with neither, no forms, and
    /// the cell is left alone. The word `stalled` is in no form of a running view:
    /// the dashboard draws every form that contains it in yellow. Phases that only a
    /// worktree has ([`Self::pending_worktree_phases`]) add a wider form in front,
    /// `forms[0] ∙ N wt phases`.
    pub fn summary_forms(&self) -> Vec<String> {
        let mut forms = self.base_summary_forms();
        let w = self.pending_worktree_phases();
        if w > 0 {
            let tag = format!("{w} wt phase{}", if w == 1 { "" } else { "s" });
            match forms.first().cloned() {
                // A wider form in front; every narrower form is untouched.
                Some(first) => forms.insert(0, format!("{first} \u{2219} {tag}")),
                None => forms.push(tag),
            }
        }
        forms
    }

    fn base_summary_forms(&self) -> Vec<String> {
        let n = self.pending_unmerged();
        if !self.is_active() {
            let stalled = self
                .agents
                .iter()
                .filter(|r| r.liveness == AgentLiveness::Stalled)
                .count();
            return match (n, stalled) {
                (0, 0) => Vec::new(),
                (0, s) => vec![format!("{s} stalled")],
                (n, 0) => vec![
                    format!("{GLYPH_UNMERGED}{n} {LABEL_UNMERGED}"),
                    format!("{GLYPH_UNMERGED}{n}"),
                ],
                (n, s) => vec![
                    format!("{GLYPH_UNMERGED}{n} {LABEL_UNMERGED} \u{2219} {s} stalled"),
                    format!("{GLYPH_UNMERGED}{n} \u{2219} {s} stalled"),
                    format!("{s} stalled"),
                ],
            };
        }
        with_unmerged(self.active_forms(), n)
    }

    /// The ladder of a running view, before the unmerged count is appended.
    fn active_forms(&self) -> Vec<String> {
        // A custom or bracket active phase has no `PhaseNum`; its id is the
        // phase the executor ladder keys on (`active_phase_id`, 40-05).
        let active = match &self.active_phase {
            Some(num) => Some(PlanPhase::Num(num.clone())),
            None => self.active_phase_id.as_deref().map(PlanPhase::from_id),
        };
        let executor_mode = match &active {
            Some(phase) => {
                self.plan_total > 0
                    && self.agents.iter().any(|r| {
                        r.liveness.is_running()
                            && r.workstream == self.workstream
                            && r.plan.as_ref().is_some_and(|p| &p.phase == phase)
                    })
            }
            None => false,
        };
        if !executor_mode {
            if let Some(forms) = self.fixer_forms() {
                return forms;
            }
            let n = self
                .agents
                .iter()
                .filter(|r| r.liveness.is_running())
                .count()
                + self.worktreeless.len();
            return vec![if n == 1 {
                "1 agent".to_string()
            } else {
                format!("{n} agents")
            }];
        }

        // `P13` for a number; a non-numeric id reads as the project writes it
        // (`AUTH`, `[GSD.02] 05`), since `P` stands for a phase number.
        let p = match &active {
            Some(PlanPhase::Num(num)) => format!("P{}", num.padded()),
            Some(PlanPhase::Id(id)) => self.active_phase_display.clone().unwrap_or(id.clone()),
            None => String::new(),
        };
        let r = self.running;
        // Main only (UX-SPEC (d)): work finished on a worktree is the separate
        // `∆N` segment, never folded into `done`.
        let d = self.done;
        let t = self.plan_total;
        match (self.current_wave, self.max_wave) {
            (Some(c), Some(m)) => vec![
                format!("{p} \u{2219} w{c}/{m} \u{2219} {r} run \u{2219} {d}/{t} done"),
                format!("w{c}/{m} \u{2219} {r} run \u{2219} {d}/{t} done"),
                format!("w{c}/{m} \u{2219} {r} run \u{2219} {d}/{t}"),
                format!("w{c}/{m} \u{2219} {r} run"),
                format!("w{c}/{m} {r}run"),
                format!("{r}run"),
            ],
            _ => vec![
                format!("{p} \u{2219} {r} run \u{2219} {d}/{t} done"),
                format!("{r} run \u{2219} {d}/{t} done"),
                format!("{r} run \u{2219} {d}/{t}"),
                format!("{r}run"),
            ],
        }
    }

    /// The fixer ladder (AGENT-07, D-C12, D-C14), widest first, or `None`
    /// when there is no estimate or it counts no fixer.
    ///
    /// With both counts: `3 fixers ∙ ~5/48 fixed`, `3 fixers ∙ ~5/48`,
    /// `3fix ~5/48`, `3fix`. Without: `3 fixers`, `3fix`. `fixer` is singular
    /// for one. The count is an estimate and every form carrying it says so
    /// with `~`; the widest keeps the word `fixed` (T-25-26).
    fn fixer_forms(&self) -> Option<Vec<String>> {
        let est = self.fixers.as_ref().filter(|e| e.fixers >= 1)?;
        let n = est.fixers;
        let noun = if n == 1 { "fixer" } else { "fixers" };
        Some(match (est.fixed, est.total) {
            (Some(f), Some(t)) => vec![
                format!("{n} {noun} \u{2219} ~{f}/{t} fixed"),
                format!("{n} {noun} \u{2219} ~{f}/{t}"),
                format!("{n}fix ~{f}/{t}"),
                format!("{n}fix"),
            ],
            _ => vec![format!("{n} {noun}"), format!("{n}fix")],
        })
    }
}

// Pure tests only: every input is built by hand — no git, no file, no process.
// This directory is not on the spawn allowlist, and that holds for test code too.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::plan_waves::PlanWave;
    use crate::text::Untrusted;
    use ratatui::text::Line;
    use std::collections::HashMap;
    use std::path::PathBuf;

    const SEP: &str = "\u{2219}";

    fn pr(id: &str) -> PlanRef {
        PlanRef::from_id(id).unwrap_or_else(|| panic!("{id} is a valid plan id"))
    }

    fn row(path: &str, liveness: AgentLiveness, plan: Option<&str>) -> AgentRow {
        AgentRow {
            path: PathBuf::from(path),
            liveness,
            plan: plan.map(pr),
            ..AgentRow::default()
        }
    }

    fn agents(rows: Vec<AgentRow>) -> ProjectAgents {
        ProjectAgents {
            rows,
            ..ProjectAgents::default()
        }
    }

    fn wave(n: Option<u32>, plans: &[String]) -> PlanWave {
        PlanWave {
            wave: n,
            plans: plans.to_vec(),
        }
    }

    /// `13-{first:02}` ..= `13-{last:02}`.
    fn ids(first: u32, last: u32) -> Vec<String> {
        (first..=last).map(|n| format!("13-{n:02}")).collect()
    }

    fn strs(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    /// A `ProjectState` whose only disk inference is `phase`'s.
    fn state(
        phase: &str,
        plan_waves: Vec<PlanWave>,
        summarized: &[String],
        plan_count: u32,
    ) -> ProjectState {
        let di = DiskInference {
            plan_waves,
            summarized_plans: summarized.to_vec(),
            plan_count,
            summary_count: summarized.len() as u32,
            ..DiskInference::default()
        };
        ProjectState {
            phase_disk_statuses: HashMap::from([(phase.to_string(), di)]),
            ..ProjectState::default()
        }
    }

    /// Phase 13 as observed: 35 plans; wave 1's 8 all done in main; wave 2's
    /// 14 plans (13-09..13-22); waves 3..11 holding the other 13 (13-23..13-27
    /// in wave 3, one plan in each of waves 4..11).
    fn phase_13_state() -> ProjectState {
        let mut waves = vec![wave(Some(1), &ids(1, 8)), wave(Some(2), &ids(9, 22))];
        waves.push(wave(Some(3), &ids(23, 27)));
        for (w, plan) in (4..=11).zip(28..=35) {
            waves.push(wave(Some(w), &ids(plan, plan)));
        }
        state("13", waves, &ids(1, 8), 35)
    }

    /// One Live executor on each of 13-09..13-21: thirteen of wave 2's fourteen.
    fn thirteen_live_executors() -> Vec<AgentRow> {
        (9..=21)
            .map(|n| {
                row(
                    &format!("/wt/agent-{n:02}"),
                    AgentLiveness::Live,
                    Some(&format!("13-{n:02}")),
                )
            })
            .collect()
    }

    fn width(form: &str) -> usize {
        Line::from(form).width()
    }

    // --- attribution ------------------------------------------------------

    #[test]
    fn attribution_tiers_in_priority_order() {
        let a = |d, b, c, l| attribute(d, b, c, l).map(|p| p.label());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            a(Some("Execute plan 13-13 of phase 13"), None, None, None),
            some("13-13")
        );
        assert_eq!(
            a(Some("Close out plan 04-03"), None, None, None),
            some("04-03")
        );
        assert_eq!(
            a(Some("Execute plans 05-02 and 05-03"), None, None, None),
            some("05-02")
        );
        assert_eq!(
            a(Some("Execute 260923-e9d: quick"), Some("13-02"), None, None),
            some("13-02"),
            "a quick-task description falls through to the branch"
        );
        assert_eq!(a(None, None, Some("13-03"), None), some("13-03"));
        assert_eq!(a(None, None, None, Some("13-04")), some("13-04"));
        assert_eq!(
            a(
                Some("Execute plan 13-03 of phase 13"),
                Some("13-02"),
                Some("13-05"),
                Some("13-06")
            ),
            some("13-03"),
            "the description outranks the branch"
        );
        assert_eq!(
            a(None, Some("13-02"), Some("13-05"), Some("13-06")),
            some("13-02"),
            "the branch outranks the commit scope"
        );
        assert_eq!(
            a(None, None, Some("13-05"), Some("13-06")),
            some("13-05"),
            "the commit scope outranks the ledger"
        );
        assert_eq!(a(None, None, None, None), None);
    }

    /// A phase inserted into an inserted phase (`15.2.1`) has two decimal parts.
    #[test]
    fn every_tier_reads_a_nested_inserted_phase() {
        let expected = Some(PlanRef {
            phase: PlanPhase::from_id("15.2.1"),
            plan: 1,
        });
        let from_description = |d| attribute(Some(d), None, None, None);
        assert_eq!(
            from_description("Execute plan 01 of phase 15.2.1"),
            expected
        );
        assert_eq!(from_description("Execute plan 15.2.1-01"), expected);
        let branch = "agent-p15.2.1-01-1760000000";
        let branch = crate::agents::worktrees::parse_agent_branch(branch).unwrap();
        assert_eq!(attribute(None, Some(&branch.plan), None, None), expected);
        let scope = commit_scope_plan(&strs(&["fix: typo", "feat(15.2.1-01): x"]));
        assert_eq!(attribute(None, None, scope.as_deref(), None), expected);
        assert_eq!(attribute(None, None, None, Some("15.2.1-01")), expected);
        let label = PlanRef::from_id("15.2.1-01").map(|plan| plan.label());
        assert_eq!(label.as_deref(), Some("15.2.1-01"));
        for bad in ["15.2.-01", "15..1-01", "15.2.1", "15.2.1-01-slug"] {
            assert_eq!(PlanRef::from_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_bare_plan_number_joins_its_phase() {
        let a = |d: &str| attribute(Some(d), None, None, None).map(|p| p.label());
        assert_eq!(a("Execute plan 22 of phase 21"), Some("21-22".to_string()));
        assert_eq!(
            a("Execute plan 7 of phase 07.1."),
            Some("07.1-07".to_string()),
            "trailing punctuation stripped, decimal phase kept"
        );
        assert_eq!(
            a("execute PLAN 3 of Phase 5, then stop"),
            Some("05-03".to_string())
        );
    }

    #[test]
    fn hostile_or_malformed_ids_never_attribute() {
        assert_eq!(
            attribute(Some("plan ../../x of phase 13"), None, None, None),
            None
        );
        assert_eq!(
            attribute(Some("plan ../../x of phase 13"), Some("13-07"), None, None)
                .map(|p| p.label()),
            Some("13-07".to_string()),
            "a hostile capture falls through to the next tier"
        );
        assert_eq!(
            attribute(Some("plan 13-02x of phase 13"), None, None, None),
            None
        );
        for bad in [
            "../13-02",
            "13-02/../../etc",
            "13-02; rm -rf /",
            "13-02-slug",
            "13",
            "7",
            "-13-02",
            "13--02",
            "13.-02",
            "99999999999-1",
            "13-99999999999",
            "",
        ] {
            assert_eq!(PlanRef::from_id(bad), None, "{bad:?} must not parse");
            assert_eq!(
                attribute(None, Some(bad), Some(bad), Some(bad)),
                None,
                "{bad:?} must not attribute"
            );
        }
    }

    #[test]
    fn commit_scopes_pick_the_first_plan_scope() {
        assert_eq!(
            commit_scope_plan(&strs(&["docs(13-17): summary", "feat(13-17): x"])),
            Some("13-17".to_string())
        );
        assert_eq!(
            commit_scope_plan(&strs(&["fix: typo", "chore(release): v1.8.0"])),
            None
        );
        assert_eq!(
            commit_scope_plan(&strs(&["fix: typo", "test(07.1-03): red"])),
            Some("07.1-03".to_string()),
            "the first subject that names a plan, not the first subject"
        );
        assert_eq!(commit_scope_plan(&[]), None);
    }

    #[test]
    fn plan_ids_join_pad_insensitively() {
        assert_eq!(PlanRef::from_id("13-1"), PlanRef::from_id("13-01"));
        assert_eq!(PlanRef::from_id("7.1-3"), PlanRef::from_id("07.1-03"));
        assert_eq!(pr("13-1").label(), "13-01");

        let st = state(
            "13",
            vec![wave(Some(1), &strs(&["13-01-slug", "13-02-slug"]))],
            &[],
            2,
        );
        let view = derive(
            &agents(vec![
                row("/wt/a", AgentLiveness::Live, Some("13-02")),
                row("/wt/b", AgentLiveness::Live, Some("13-2")),
            ]),
            &st,
        );
        assert_eq!(
            view.running, 1,
            "two agents on one plan make one running plan"
        );
        assert_eq!(view.queued, 1);
    }

    // --- the three observed run shapes -------------------------------------

    #[test]
    fn a_single_executor_in_a_single_plan_wave() {
        let st = state(
            "05",
            vec![
                wave(Some(1), &strs(&["05-01"])),
                wave(Some(2), &strs(&["05-02"])),
            ],
            &strs(&["05-01"]),
            2,
        );
        let view = derive(
            &agents(vec![row("/wt/a", AgentLiveness::Live, Some("05-02"))]),
            &st,
        );
        assert_eq!(view.active_phase, PhaseNum::parse("5"));
        assert_eq!(view.current_wave, Some(2));
        assert_eq!(view.max_wave, Some(2));
        assert_eq!(
            view.summary_forms()[0],
            format!("P05 {SEP} w2/2 {SEP} 1 run {SEP} 1/2 done")
        );
        assert_eq!(view.waves.len(), 2);
        assert!(!view.waves[0].current && view.waves[1].current);
    }

    #[test]
    fn three_code_fixers_without_plans_use_the_generic_form() {
        let fixer = |path: &str| AgentRow {
            agent_type: Some(Untrusted::from_untrusted_source("gsd-code-fixer".into())),
            ..row(path, AgentLiveness::Live, None)
        };
        let view = derive(
            &agents(vec![fixer("/wt/a"), fixer("/wt/b"), fixer("/wt/c")]),
            &ProjectState::default(),
        );
        assert_eq!(view.summary_forms(), vec!["3 agents".to_string()]);

        let one = derive(&agents(vec![fixer("/wt/a")]), &ProjectState::default());
        assert_eq!(one.summary_forms(), vec!["1 agent".to_string()]);
    }

    #[test]
    fn thirteen_executors_in_wave_two_of_eleven() {
        let view = derive(&agents(thirteen_live_executors()), &phase_13_state());
        assert_eq!(view.active_phase, PhaseNum::parse("13"));
        assert_eq!(view.current_wave, Some(2));
        assert_eq!(view.max_wave, Some(11));
        assert_eq!(view.plan_total, 35);
        assert_eq!(
            (
                view.done,
                view.finished,
                view.running,
                view.stalled,
                view.queued
            ),
            (8, 0, 13, 0, 14)
        );
        assert_eq!(view.waves.len(), 11);
        assert_eq!(
            view.waves[1],
            WaveRow {
                wave: Some(2),
                running: 13,
                queued: 1,
                current: true,
                plans: view.waves[1].plans.clone(),
                ..WaveRow::default()
            }
        );
        assert_eq!(
            view.summary_forms(),
            vec![
                format!("P13 {SEP} w2/11 {SEP} 13 run {SEP} 8/35 done"),
                format!("w2/11 {SEP} 13 run {SEP} 8/35 done"),
                format!("w2/11 {SEP} 13 run {SEP} 8/35"),
                format!("w2/11 {SEP} 13 run"),
                "w2/11 13run".to_string(),
                "13run".to_string(),
            ]
        );
    }

    #[test]
    fn finished_agents_are_counted_apart_from_done() {
        let mut rows = thirteen_live_executors();
        rows[0].liveness = AgentLiveness::Finished;
        rows[1].liveness = AgentLiveness::Finished;
        let view = derive(&agents(rows), &phase_13_state());
        assert_eq!(view.finished, 2);
        assert_eq!(view.running, 11);
        assert_eq!(view.done, 8, "finished is never folded into done");
        // Quick 260929-szq (UX-SPEC (d)): `d` counts main only; unmerged work
        // is its own `∆N` segment, driven by the scan's unmerged list.
        assert_eq!(
            view.summary_forms()[0],
            format!("P13 {SEP} w2/11 {SEP} 11 run {SEP} 8/35 done")
        );
        assert_eq!(view.waves[1].finished, 2);
        assert_eq!(view.current_wave, Some(2));

        // A SUMMARY in the worktree finishes a plan whose agent still reads Live.
        let mut rows = thirteen_live_executors();
        rows[2].summary_in_worktree = true;
        let view = derive(&agents(rows), &phase_13_state());
        assert_eq!((view.finished, view.running), (1, 12));
    }

    /// A live worktree-less agent (the scan keeps only live ones).
    fn live_child() -> ChildAgent {
        ChildAgent {
            liveness: AgentLiveness::Live,
            ..ChildAgent::default()
        }
    }

    /// CR-01: `Finished` is done work. It counts inside a ladder something
    /// running switched on, but never switches the summary on by itself, and
    /// a leftover never selects the executor ladder.
    #[test]
    fn a_finished_row_alone_never_switches_the_summary_on() {
        let finished: Vec<AgentRow> = (9..=10)
            .map(|n| {
                row(
                    &format!("/wt/agent-{n:02}"),
                    AgentLiveness::Finished,
                    Some(&format!("13-{n:02}")),
                )
            })
            .collect();
        let view = derive(&agents(finished.clone()), &phase_13_state());
        assert!(!view.is_active(), "finished rows alone are not running");
        assert_eq!(view.summary_forms(), Vec::<String>::new());
        assert_eq!(view.finished, 2, "the counts are still derived");

        let with_live_child = ProjectAgents {
            rows: finished,
            worktreeless: vec![live_child()],
            ..ProjectAgents::default()
        };
        let view = derive(&with_live_child, &phase_13_state());
        assert!(view.is_active());
        assert_eq!(
            view.summary_forms(),
            vec!["1 agent".to_string()],
            "the live agent is counted, the leftovers pick no ladder"
        );

        let stalled_plus_live_child = ProjectAgents {
            rows: vec![row("/wt/agent-09", AgentLiveness::Stalled, Some("13-09"))],
            worktreeless: vec![live_child()],
            ..ProjectAgents::default()
        };
        assert_eq!(
            derive(&stalled_plus_live_child, &phase_13_state()).summary_forms(),
            vec!["1 agent".to_string()]
        );
    }

    /// Phases 12 and 13, each with plans `-01..-03` in wave 1, none done.
    fn phases_12_and_13_state() -> ProjectState {
        let mut st = state("13", vec![wave(Some(1), &ids(1, 3))], &[], 3);
        st.phase_disk_statuses.insert(
            "12".to_string(),
            DiskInference {
                plan_waves: vec![wave(Some(1), &strs(&["12-01", "12-02", "12-03"]))],
                plan_count: 3,
                ..DiskInference::default()
            },
        );
        st
    }

    /// WR-01: running rows choose the active phase; `Finished` and `Stalled`
    /// rows vote only when nothing attributed is running.
    #[test]
    fn running_agents_outvote_orphans_for_the_active_phase() {
        let orphans = vec![
            row("/wt/o1", AgentLiveness::Stalled, Some("12-01")),
            row("/wt/o2", AgentLiveness::Stalled, Some("12-02")),
            row("/wt/o3", AgentLiveness::Finished, Some("12-03")),
        ];
        let mut rows = orphans.clone();
        rows.push(row("/wt/l1", AgentLiveness::Live, Some("13-01")));
        rows.push(row("/wt/l2", AgentLiveness::Live, Some("13-02")));
        let view = derive(&agents(rows), &phases_12_and_13_state());
        assert_eq!(view.active_phase, PhaseNum::parse("13"));
        assert_eq!(view.running, 2);
        let forms = view.summary_forms();
        assert!(forms[0].starts_with("P13"), "{forms:?}");

        let view = derive(&agents(orphans.clone()), &phases_12_and_13_state());
        assert_eq!(
            view.active_phase,
            PhaseNum::parse("12"),
            "the fallback tier: orphans vote when nothing runs"
        );
        assert_eq!(view.summary_forms(), vec!["2 stalled".to_string()]);

        // A first-tier tie goes to the higher phase, whatever the orphans say.
        let mut rows = orphans;
        rows.push(row("/wt/l0", AgentLiveness::Live, Some("12-01")));
        rows.push(row("/wt/l1", AgentLiveness::Idle, Some("13-01")));
        let view = derive(&agents(rows), &phases_12_and_13_state());
        assert_eq!(view.active_phase, PhaseNum::parse("13"));
    }

    #[test]
    fn stalled_and_unknown_only_states() {
        let st = state(
            "13",
            vec![wave(Some(1), &strs(&["13-01", "13-02", "13-03"]))],
            &[],
            3,
        );
        let view = derive(
            &agents(vec![
                row("/wt/a", AgentLiveness::Live, Some("13-01")),
                row("/wt/b", AgentLiveness::Stalled, Some("13-02")),
                row("/wt/c", AgentLiveness::Stalled, Some("13-03")),
                row("/wt/d", AgentLiveness::Unknown, Some("13-03")),
            ]),
            &st,
        );
        assert_eq!(view.running, 1);
        assert_eq!(view.stalled, 1, "13-02's only agent is stalled");
        assert_eq!(
            view.queued, 1,
            "13-03 has an Unknown agent beside the stalled one: not every agent is stalled"
        );

        let all_stalled = derive(
            &agents(vec![
                row("/wt/b", AgentLiveness::Stalled, Some("13-02")),
                row("/wt/c", AgentLiveness::Stalled, Some("13-03")),
            ]),
            &st,
        );
        assert_eq!(all_stalled.summary_forms(), vec!["2 stalled".to_string()]);

        // An Unknown row names no active phase, so STATE.md's phase is used.
        let mut st13 = st.clone();
        st13.state_md_phase_number = PhaseNum::parse("13");
        let unknown_only = derive(
            &agents(vec![row("/wt/d", AgentLiveness::Unknown, Some("13-03"))]),
            &st13,
        );
        assert_eq!(unknown_only.active_phase, PhaseNum::parse("13"));
        assert!(!unknown_only.is_active());
        assert_eq!(unknown_only.summary_forms(), Vec::<String>::new());
        assert_eq!(unknown_only.queued, 3, "an Unknown agent runs nothing");

        let nothing = derive(&agents(vec![]), &st);
        assert_eq!(nothing.summary_forms(), Vec::<String>::new());
    }

    #[test]
    fn a_phase_without_wave_metadata_has_no_wave_segment() {
        let st = state("13", vec![], &strs(&["13-01-slug"]), 3);
        let view = derive(
            &agents(vec![row("/wt/a", AgentLiveness::Live, Some("13-02"))]),
            &st,
        );
        assert!(view.waves.is_empty());
        assert_eq!((view.current_wave, view.max_wave), (None, None));
        assert_eq!((view.done, view.running), (1, 1));
        let forms = view.summary_forms();
        assert_eq!(forms[0], format!("P13 {SEP} 1 run {SEP} 1/3 done"));
        assert!(
            forms.iter().all(|f| !f.contains('w')),
            "no w segment: {forms:?}"
        );
    }

    #[test]
    fn the_unknown_wave_bucket_is_never_current_nor_the_denominator() {
        let st = state(
            "13",
            vec![
                wave(Some(1), &strs(&["13-01"])),
                wave(Some(2), &strs(&["13-02"])),
                wave(None, &strs(&["13-03", "13-04"])),
            ],
            &strs(&["13-01"]),
            4,
        );
        let view = derive(
            &agents(vec![row("/wt/a", AgentLiveness::Live, Some("13-02"))]),
            &st,
        );
        let last = view.waves.last().expect("the w? bucket is shown");
        assert_eq!(last.wave, None);
        assert_eq!(last.label(), "w?");
        assert!(!last.current);
        assert_eq!(last.queued, 2);
        assert_eq!((view.current_wave, view.max_wave), (Some(2), Some(2)));

        // Only the w? bucket holds unfinished plans: there is no current wave.
        let st = state(
            "13",
            vec![
                wave(Some(1), &strs(&["13-01"])),
                wave(None, &strs(&["13-02"])),
            ],
            &strs(&["13-01"]),
            2,
        );
        let view = derive(
            &agents(vec![row("/wt/a", AgentLiveness::Live, Some("13-02"))]),
            &st,
        );
        assert_eq!((view.current_wave, view.max_wave), (None, Some(1)));
        assert!(view.waves.iter().all(|w| !w.current));
        assert_eq!(
            view.summary_forms()[0],
            format!("P13 {SEP} 1 run {SEP} 1/2 done")
        );
    }

    #[test]
    fn every_summary_form_is_narrower_than_the_one_before() {
        let views = [
            derive(&agents(thirteen_live_executors()), &phase_13_state()),
            derive(
                &agents(vec![row("/wt/a", AgentLiveness::Live, Some("13-02"))]),
                &state("13", vec![], &strs(&["13-01"]), 3),
            ),
            AgentView {
                active_phase: PhaseNum::parse("999.12"),
                current_wave: Some(99),
                max_wave: Some(99),
                plan_total: 999,
                done: 998,
                running: 99,
                agents: vec![row("/wt/a", AgentLiveness::Live, Some("999.12-01"))],
                ..AgentView::default()
            },
        ];
        for view in &views {
            let forms = view.summary_forms();
            assert!(forms.len() >= 4, "{forms:?}");
            for pair in forms.windows(2) {
                assert!(
                    width(&pair[1]) < width(&pair[0]),
                    "{:?} is not narrower than {:?}",
                    pair[1],
                    pair[0]
                );
            }
        }

        // The common-case form fits the 13-cell Status column at its extremes.
        let widest = AgentView {
            active_phase: PhaseNum::parse("13"),
            current_wave: Some(99),
            max_wave: Some(99),
            plan_total: 99,
            running: 99,
            agents: vec![row("/wt/a", AgentLiveness::Live, Some("13-01"))],
            ..AgentView::default()
        };
        let forms = widest.summary_forms();
        assert_eq!(forms[4], "w99/99 99run");
        assert!(width(&forms[4]) <= 13);
        assert_eq!(width(SEP), 1, "U+2219 is one cell");
    }

    // --- unmerged worktree work (quick 260929-szq) -----------------------

    const DELTA: &str = "\u{2206}";

    fn unmerged_item(
        key: UnmergedKey,
        worktree: &str,
        state: super::super::unmerged::UnmergedState,
    ) -> UnmergedItem {
        UnmergedItem {
            key,
            worktree: PathBuf::from(worktree),
            branch: None,
            short_ref: Untrusted::from_untrusted_source("a012345".into()),
            commits_ahead: Some(1),
            dirty: Some(0),
            state,
        }
    }

    fn plan_item(id: &str, state: super::super::unmerged::UnmergedState) -> UnmergedItem {
        unmerged_item(UnmergedKey::Plan(pr(id)), "/wt/u", state)
    }

    #[test]
    fn the_executor_ladder_counts_main_only_and_appends_the_unmerged_count() {
        use super::super::unmerged::UnmergedState;
        let view = AgentView {
            active_phase: PhaseNum::parse("13"),
            current_wave: Some(2),
            max_wave: Some(3),
            plan_total: 9,
            done: 4,
            finished: 2,
            running: 1,
            agents: vec![row("/wt/a", AgentLiveness::Live, Some("13-05"))],
            unmerged: vec![plan_item("13-03", UnmergedState::AwaitingMerge)],
            ..AgentView::default()
        };
        let forms = view.summary_forms();
        assert!(
            forms[0].ends_with(&format!("4/9 done {SEP} {DELTA}1 unmerged")),
            "{forms:?}"
        );
        let (last, middle) = forms[1..].split_last().expect("more than one form");
        for form in middle {
            assert!(form.ends_with(&format!(" {SEP} {DELTA}1")), "{forms:?}");
        }
        assert_eq!(last, "1run", "the last form is the bare narrowest one");
        for pair in forms.windows(2) {
            assert!(width(&pair[1]) < width(&pair[0]), "{forms:?}");
        }
    }

    /// A custom or bracket active phase has no `PhaseNum`, so the ladder keys
    /// on `active_phase_id`: its executor gets the wave ladder, headed by the id.
    #[test]
    fn a_custom_or_bracket_active_phase_gets_the_executor_ladder() {
        for id in ["AUTH", "GSD.02-05"] {
            let view = AgentView {
                active_phase: None,
                active_phase_id: Some(id.to_string()),
                current_wave: Some(1),
                max_wave: Some(2),
                plan_total: 3,
                done: 1,
                running: 1,
                agents: vec![AgentRow {
                    path: PathBuf::from("/wt/a"),
                    liveness: AgentLiveness::Live,
                    plan: Some(PlanRef {
                        phase: PlanPhase::Id(id.to_string()),
                        plan: 2,
                    }),
                    ..AgentRow::default()
                }],
                ..AgentView::default()
            };
            let forms = view.summary_forms();
            assert_eq!(
                forms[0],
                format!("{id} {SEP} w1/2 {SEP} 1 run {SEP} 1/3 done"),
                "{forms:?}"
            );
            assert_eq!(forms.last().map(String::as_str), Some("1run"));
        }
        // A numeric phase keeps its `P` segment.
        let numeric = AgentView {
            active_phase: PhaseNum::parse("13"),
            active_phase_id: Some("13".to_string()),
            current_wave: Some(1),
            max_wave: Some(2),
            plan_total: 3,
            done: 1,
            running: 1,
            agents: vec![row("/wt/a", AgentLiveness::Live, Some("13-02"))],
            ..AgentView::default()
        };
        assert_eq!(
            numeric.summary_forms()[0],
            format!("P13 {SEP} w1/2 {SEP} 1 run {SEP} 1/3 done")
        );
    }

    #[test]
    fn an_idle_project_shows_its_unmerged_count_beside_stalled_rows() {
        use super::super::unmerged::UnmergedState;
        let view = AgentView {
            agents: vec![row("/wt/s", AgentLiveness::Stalled, None)],
            unmerged: vec![
                plan_item("13-01", UnmergedState::AwaitingMerge),
                plan_item("13-02", UnmergedState::InProgress),
            ],
            ..AgentView::default()
        };
        assert_eq!(
            view.summary_forms(),
            vec![
                format!("{DELTA}2 unmerged {SEP} 1 stalled"),
                format!("{DELTA}2 {SEP} 1 stalled"),
                "1 stalled".to_string(),
            ]
        );

        let idle = AgentView {
            unmerged: vec![
                plan_item("13-01", UnmergedState::InProgress),
                unmerged_item(
                    UnmergedKey::Quick("260929-abc-slug".into()),
                    "/wt/q",
                    UnmergedState::AwaitingMerge,
                ),
            ],
            ..AgentView::default()
        };
        assert_eq!(
            idle.pending_unmerged(),
            2,
            "both states and quick tasks count"
        );
        assert_eq!(
            idle.summary_forms(),
            vec![format!("{DELTA}2 unmerged"), format!("{DELTA}2")]
        );
    }

    /// Quick 261111-ixj: the Status cell is a fixed-width table cell, and a
    /// glyph the terminal font lacks falls back to a font that may draw it
    /// wider than a cell, over the character after it. Every form of every
    /// ladder branch draws only ASCII and registry glyphs, no U+00B7, and a
    /// non-ASCII char touches text only if it is `FLUSH_SAFE`.
    #[test]
    fn every_status_cell_form_is_width_safe_and_flush_safe() {
        use super::super::fixers::FixerEstimate;
        use super::super::unmerged::UnmergedState;
        use super::super::worktree_phases::{WorktreePhase, WorktreeStage};
        use crate::ui::glyphs::{ALL, FLUSH_SAFE, INCREMENT};

        let live = |plan: Option<&str>| row("/wt/a", AgentLiveness::Live, plan);
        let fixer_row = |n: u32| AgentRow {
            agent_type: Some(Untrusted::from_untrusted_source("gsd-code-fixer".into())),
            ..row(&format!("/wt/f{n}"), AgentLiveness::Live, None)
        };
        let unmerged = vec![plan_item("13-03", UnmergedState::AwaitingMerge)];
        let ghost = WorktreePhase {
            id: "14".to_string(),
            name: Untrusted::from_untrusted_source("new-work".to_string()),
            stage: WorktreeStage::Context,
            plans_done: 0,
            plans_total: 0,
            worktree: PathBuf::from("/x"),
            short_ref: Untrusted::from_untrusted_source("a8f61b1".to_string()),
            state: UnmergedState::AwaitingMerge,
        };
        let executor = AgentView {
            active_phase: PhaseNum::parse("13"),
            current_wave: Some(2),
            max_wave: Some(3),
            plan_total: 9,
            done: 4,
            running: 1,
            agents: vec![live(Some("13-05"))],
            ..AgentView::default()
        };
        let views = [
            // Active executor with waves, plus unmerged.
            AgentView {
                unmerged: unmerged.clone(),
                ..executor.clone()
            },
            // Active executor without waves.
            AgentView {
                current_wave: None,
                max_wave: None,
                ..executor.clone()
            },
            // The 999 extreme.
            AgentView {
                active_phase: PhaseNum::parse("999.12"),
                current_wave: Some(99),
                max_wave: Some(99),
                plan_total: 999,
                done: 998,
                running: 99,
                agents: vec![live(Some("999.12-01"))],
                ..AgentView::default()
            },
            // Fixers with counts, plus unmerged.
            AgentView {
                agents: (0..3).map(fixer_row).collect(),
                fixers: Some(FixerEstimate {
                    fixers: 3,
                    phase: PhaseNum::parse("12"),
                    fixed: Some(5),
                    total: Some(48),
                }),
                unmerged: unmerged.clone(),
                ..AgentView::default()
            },
            // `N agents`.
            AgentView {
                agents: vec![fixer_row(0), fixer_row(1)],
                ..AgentView::default()
            },
            // Idle: unmerged only, unmerged plus stalled, stalled only.
            AgentView {
                unmerged: unmerged.clone(),
                ..AgentView::default()
            },
            AgentView {
                agents: vec![row("/wt/s", AgentLiveness::Stalled, None)],
                unmerged: unmerged.clone(),
                ..AgentView::default()
            },
            AgentView {
                agents: vec![row("/wt/s", AgentLiveness::Stalled, None)],
                ..AgentView::default()
            },
            // The worktree-phase tag, in front of a ladder and alone.
            AgentView {
                worktree_phases: vec![ghost.clone()],
                ..executor.clone()
            },
            AgentView {
                worktree_phases: vec![ghost.clone(), ghost],
                ..AgentView::default()
            },
        ];

        let registry: Vec<char> = ALL.iter().flat_map(|(_, g)| g.chars()).collect();
        let flush_safe: Vec<char> = FLUSH_SAFE.iter().flat_map(|g| g.chars()).collect();
        let (mut increment_before_digit, mut separator_between_spaces) = (false, false);
        for (n, view) in views.iter().enumerate() {
            let forms = view.summary_forms();
            assert!(!forms.is_empty(), "view {n} yields no forms");
            for form in forms {
                assert!(!form.contains('\u{b7}'), "view {n}: U+00B7 in {form:?}");
                let chars: Vec<char> = form.chars().collect();
                for (i, &c) in chars.iter().enumerate() {
                    if c.is_ascii() {
                        continue;
                    }
                    assert!(
                        registry.contains(&c),
                        "view {n}: U+{:04X} in {form:?} is neither ASCII nor a registry glyph",
                        c as u32
                    );
                    if chars.get(i + 1).is_some_and(|&next| next != ' ') {
                        assert!(
                            flush_safe.contains(&c),
                            "view {n}: U+{:04X} touches text in {form:?} but is not FLUSH_SAFE",
                            c as u32
                        );
                    }
                }
                increment_before_digit |= form
                    .split(INCREMENT)
                    .skip(1)
                    .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
                separator_between_spaces |= form.contains(&format!(" {SEP} "));
            }
        }
        assert!(
            increment_before_digit,
            "no form draws INCREMENT then a digit"
        );
        assert!(
            separator_between_spaces,
            "no form draws the U+2219 separator"
        );
    }

    #[test]
    fn a_listed_plan_is_finished_unless_main_summarized_it() {
        use super::super::unmerged::UnmergedState;
        assert_eq!(plan_state(false, true, &[]), PlanState::Finished);
        assert_eq!(plan_state(true, true, &[]), PlanState::Done);
        let live = row("/wt/a", AgentLiveness::Live, Some("13-01"));
        assert_eq!(
            plan_state(false, true, &[&live]),
            PlanState::Finished,
            "a worktree SUMMARY outranks a running agent"
        );
        assert_eq!(plan_state(false, false, &[&live]), PlanState::Running);

        for state in [UnmergedState::InProgress, UnmergedState::AwaitingMerge] {
            let st = state_fn_13();
            let scan = ProjectAgents {
                unmerged: vec![plan_item("13-02", state)],
                ..ProjectAgents::default()
            };
            let view = derive(&scan, &st);
            assert_eq!(view.plan_state("13-02"), Some(PlanState::Finished));
            assert_eq!(view.plan_state("13-01"), Some(PlanState::Done));
            assert_eq!(
                view.unmerged_plan("13-02-slug").map(|i| i.state),
                Some(state)
            );
            assert!(view.unmerged_plan("13-01").is_none());
            assert_eq!(view.unmerged_in_phase("13"), 1);
            assert_eq!(view.unmerged_in_phase("12"), 0);
            assert_eq!(
                view.awaiting_merge_at(std::path::Path::new("/wt/u")),
                state == UnmergedState::AwaitingMerge
            );
        }
    }

    /// Phase 13 with plans 13-01..13-03 in wave 1, 13-01 done in main.
    fn state_fn_13() -> ProjectState {
        let mut st = state("13", vec![wave(Some(1), &ids(1, 3))], &ids(1, 1), 3);
        st.state_md_phase_number = PhaseNum::parse("13");
        st
    }

    #[test]
    fn display_order_is_total_and_stable() {
        let rows = vec![
            row("/wt/z", AgentLiveness::Ended, Some("13-01")),
            row("/wt/y", AgentLiveness::Unknown, None),
            row("/wt/x", AgentLiveness::Stalled, Some("13-02")),
            row("/wt/w", AgentLiveness::Finished, Some("13-03")),
            row("/wt/v", AgentLiveness::Idle, Some("13-04")),
            row("/wt/b", AgentLiveness::Live, None),
            row("/wt/c", AgentLiveness::Live, Some("13-06")),
            row("/wt/a", AgentLiveness::Live, Some("13-06")),
            row("/wt/d", AgentLiveness::Live, Some("13-05")),
        ];
        let st = state("13", vec![wave(Some(1), &ids(1, 6))], &[], 6);
        let view = derive(&agents(rows.clone()), &st);
        let order: Vec<&str> = view
            .agents
            .iter()
            .map(|r| r.path.to_str().unwrap())
            .collect();
        assert_eq!(
            order,
            vec!["/wt/d", "/wt/a", "/wt/c", "/wt/b", "/wt/v", "/wt/w", "/wt/x", "/wt/y", "/wt/z"]
        );

        let mut reversed = rows;
        reversed.reverse();
        assert_eq!(
            derive(&agents(reversed), &st),
            view,
            "input order never changes the view"
        );
        assert_eq!(derive(&agents(view.agents.clone()), &st), view);
    }

    // --- workstream scopes (quick 261023-05i) ------------------------------

    #[test]
    fn derive_gives_each_workstream_its_own_view_of_its_unmerged_work() {
        use super::super::unmerged::UnmergedState::AwaitingMerge;
        use super::super::WorkstreamAgents;
        use crate::state_reader::workstreams::WorkstreamState;

        let mut st = ProjectState::default();
        st.workstreams.push(WorkstreamState {
            name: "v0-13-beta".to_string(),
            ..WorkstreamState::default()
        });
        let scan = ProjectAgents {
            unmerged: vec![plan_item("16-01", AwaitingMerge)],
            workstreams: vec![WorkstreamAgents {
                name: "v0-13-beta".to_string(),
                unmerged: vec![plan_item("16-02", AwaitingMerge)],
                ..WorkstreamAgents::default()
            }],
            ..ProjectAgents::default()
        };
        let view = derive(&scan, &st);
        assert_eq!(view.workstream, None);
        assert_eq!(view.unmerged.len(), 1);
        assert_eq!(
            view.unmerged_plan("16-01").map(|i| i.worktree.clone()),
            Some(PathBuf::from("/wt/u"))
        );
        assert!(view.unmerged_plan("16-02").is_none());
        assert_eq!(view.unmerged_in_phase("16"), 1);

        let ws = view.workstreams.get("v0-13-beta").expect("workstream view");
        assert_eq!(ws.workstream.as_deref(), Some("v0-13-beta"));
        assert!(ws.unmerged_plan("16-01").is_none());
        assert!(ws.unmerged_plan("16-02").is_some());
        assert_eq!(ws.unmerged_in_phase("16"), 1);
        assert!(ws.workstreams.is_empty());

        // No workstream data: the view is exactly the project's, with no map.
        let flat = derive(&agents(Vec::new()), &st);
        assert!(flat.workstreams.is_empty());
    }

    fn ws_row(path: &str, plan: &str, workstream: Option<&str>) -> AgentRow {
        AgentRow {
            workstream: workstream.map(str::to_string),
            ..row(path, AgentLiveness::Live, Some(plan))
        }
    }

    #[test]
    fn the_projects_view_counts_only_its_own_rows_and_lists_all() {
        use crate::state_reader::workstreams::WorkstreamState;

        // Phase 16 in the project (3 plans) and in v0-13-beta (2 plans).
        let mut st = state(
            "16",
            vec![wave(
                Some(1),
                &[
                    "16-01".to_string(),
                    "16-02".to_string(),
                    "16-03".to_string(),
                ],
            )],
            &[],
            3,
        );
        st.workstreams.push(WorkstreamState {
            name: "v0-13-beta".to_string(),
            state: state(
                "16",
                vec![wave(Some(1), &["16-01".to_string(), "16-02".to_string()])],
                &[],
                2,
            ),
            ..WorkstreamState::default()
        });
        let scan = agents(vec![
            ws_row("/wt/a-project", "16-01", None),
            ws_row("/wt/b-ws", "16-01", Some("v0-13-beta")),
            ws_row("/wt/c-ws", "16-02", Some("v0-13-beta")),
        ]);
        let view = derive(&scan, &st);
        assert_eq!(view.agents.len(), 3, "the display list keeps every row");
        assert_eq!(view.running, 1, "only the project's own row is counted");
        assert_eq!(view.plan_state("16-01"), Some(PlanState::Running));
        assert_eq!(view.plan_state("16-02"), Some(PlanState::Queued));

        let ws = &view.workstreams["v0-13-beta"];
        assert_eq!(ws.agents.len(), 2);
        assert!(ws
            .agents
            .iter()
            .all(|r| r.workstream.as_deref() == Some("v0-13-beta")));
        assert_eq!(ws.running, 2);
        assert_eq!(ws.plan_state("16-02"), Some(PlanState::Running));
    }

    #[test]
    fn a_workstream_row_never_switches_the_projects_executor_ladder() {
        let view = AgentView {
            active_phase: PhaseNum::parse("16"),
            plan_total: 3,
            current_wave: Some(1),
            max_wave: Some(1),
            agents: vec![ws_row("/wt/ws", "16-01", Some("v0-13-beta"))],
            ..AgentView::default()
        };
        assert_eq!(view.summary_forms()[0], "1 agent");
        // The same row with no workstream is the project's own executor.
        let own = AgentView {
            agents: vec![ws_row("/wt/own", "16-01", None)],
            ..view
        };
        assert!(
            own.summary_forms()[0].starts_with("P16"),
            "{:?}",
            own.summary_forms()
        );
    }

    /// Custom and bracket attribution, the active-phase vote and the phase-dir joins
    /// (PID-04, D-15, D-16).
    mod identity_tests {
        use super::*;
        use crate::state_reader::parse_project_state;
        use std::path::PathBuf;

        const CUSTOM_CONFIG: &str = r#"{"phase_naming":"custom","project_code":"CCM"}"#;
        const CUSTOM_ROADMAP: &str = "# Roadmap\n\n### Phase AUTH: Login\n\n### Phase AUTH-2: More\n\n### Phase PRODUCT-BOUNDARY: Edges\n";
        const BRACKET_CONFIG: &str = r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#;
        const BRACKET_STATE: &str =
            "---\nstatus: executing\nmilestone: v2.0\ncurrent_phase: 05\n---\n";
        const BRACKET_ROADMAP: &str = "# Roadmap\n\n## v2.0\n\n### [GSD.02] 05: Real work\n";

        /// A parsed `.planning/` holding `files`.
        fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, ProjectState) {
            let dir = tempfile::tempdir().unwrap();
            let planning = dir.path().join(".planning");
            for (rel, body) in files {
                let path = planning.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, body).unwrap();
            }
            let state = parse_project_state(&planning);
            (dir, state)
        }

        fn custom(extra: &[(&str, &str)]) -> (tempfile::TempDir, ProjectState) {
            let mut files = vec![
                ("config.json", CUSTOM_CONFIG),
                ("ROADMAP.md", CUSTOM_ROADMAP),
            ];
            files.extend_from_slice(extra);
            project(&files)
        }

        fn bracket(extra: &[(&str, &str)]) -> (tempfile::TempDir, ProjectState) {
            let mut files = vec![
                ("config.json", BRACKET_CONFIG),
                ("STATE.md", BRACKET_STATE),
                ("ROADMAP.md", BRACKET_ROADMAP),
            ];
            files.extend_from_slice(extra);
            project(&files)
        }

        fn label(plan: Option<PlanRef>) -> Option<String> {
            plan.map(|p| p.label())
        }

        fn id_plan(id: &str, plan: u32) -> PlanRef {
            PlanRef {
                phase: PlanPhase::Id(id.to_string()),
                plan,
            }
        }

        fn running(path: &str, plan: PlanRef) -> AgentRow {
            AgentRow {
                path: PathBuf::from(path),
                liveness: AgentLiveness::Live,
                plan: Some(plan),
                ..AgentRow::default()
            }
        }

        fn agents(rows: Vec<AgentRow>) -> ProjectAgents {
            ProjectAgents {
                rows,
                ..ProjectAgents::default()
            }
        }

        #[test]
        fn a_plan_phase_equals_a_number_in_both_directions() {
            let five = PhaseNum::from(5);
            assert!(PlanPhase::Num(five.clone()) == five);
            assert!(five == PlanPhase::Num(five.clone()));
            assert!(PlanPhase::Id("AUTH".into()) != five);
            assert!(five != PlanPhase::Id("AUTH".into()));
            assert!(PlanPhase::Num(PhaseNum::from(2)) < PlanPhase::Id("A".into()));
            assert_eq!(
                PlanPhase::from_id("07.1"),
                PlanPhase::Num(PhaseNum::parse("7.1").unwrap())
            );
            assert_eq!(PlanPhase::from_id("AUTH"), PlanPhase::Id("AUTH".into()));
            assert_eq!(PlanPhase::Id("GSD.02-05".into()).padded(), "GSD.02-05");
            assert_eq!(PlanPhase::Num(PhaseNum::from(5)).padded(), "05");
        }

        #[test]
        fn a_numeric_project_attributes_exactly_as_the_numeric_form() {
            let (_td, state) = project(&[("ROADMAP.md", "# Roadmap\n")]);
            let identity = &state.identity;
            for (d, b, c, l) in [
                (Some("Execute plan 13-13 of phase 13"), None, None, None),
                (Some("Execute plans 05-02 and 05-03"), None, None, None),
                (None, Some("13-02"), Some("13-05"), None),
                (None, None, Some("13-03"), Some("13-04")),
                (Some("plan PRODUCT-BOUNDARY-01"), None, None, None),
                (Some("Execute plan 01 of phase AUTH"), None, None, None),
                (None, None, Some("feat-01"), None),
            ] {
                assert_eq!(
                    attribute_with(identity, d, b, c, l),
                    attribute(d, b, c, l),
                    "{d:?} {b:?} {c:?} {l:?}"
                );
            }
            let subjects = vec!["feat(13-17): x".to_string(), "feat(app-2): y".to_string()];
            assert_eq!(
                commit_scope_plan_with(identity, &subjects),
                commit_scope_plan(&subjects)
            );
        }

        #[test]
        fn custom_ids_attribute_from_a_description_a_plan_id_and_a_commit_scope() {
            let (_td, state) = custom(&[]);
            let identity = &state.identity;
            let a = |d: &str| label(attribute_with(identity, Some(d), None, None, None));
            let some = |s: &str| Some(s.to_string());

            assert_eq!(
                a("Execute plan 01 of phase PRODUCT-BOUNDARY"),
                some("PRODUCT-BOUNDARY-01")
            );
            assert_eq!(
                a("Execute plan PRODUCT-BOUNDARY-01 of phase PRODUCT-BOUNDARY."),
                some("PRODUCT-BOUNDARY-01")
            );
            assert_eq!(
                a("Close out plan PRODUCT-BOUNDARY-01 now"),
                some("PRODUCT-BOUNDARY-01")
            );
            // The longest declared id owns the text: AUTH-2, never AUTH.
            assert_eq!(a("Close out plan AUTH-2-02."), some("AUTH-2-02"));
            assert_eq!(a("Close out plan AUTH-01"), some("AUTH-01"));
            // A numeric plan id keeps working beside the custom ones.
            assert_eq!(a("Execute plan 13-02 of phase 13"), some("13-02"));
            // An undeclared id attributes to nothing.
            assert_eq!(a("Execute plan 01 of phase GHOST"), None);

            let subjects = vec![
                "feat(app-2): not a plan".to_string(),
                "feat(PRODUCT-BOUNDARY-01): x".to_string(),
            ];
            let scope = commit_scope_plan_with(identity, &subjects);
            assert_eq!(scope.as_deref(), Some("PRODUCT-BOUNDARY-01"));
            let found = attribute_with(identity, None, None, scope.as_deref(), None).unwrap();
            assert_eq!(found, id_plan("PRODUCT-BOUNDARY", 1));
            assert_eq!(
                attribute_with(identity, None, None, None, Some("AUTH-2-01")),
                Some(id_plan("AUTH-2", 1)),
                "the ledger names a custom plan too"
            );
            // The Codex branch component stays numeric.
            assert_eq!(
                attribute_with(identity, None, Some("PRODUCT-BOUNDARY-01"), None, None),
                None
            );
        }

        #[test]
        fn an_ambiguous_scope_attributes_to_nothing() {
            let both = "# Roadmap\n\n### Phase SETUP-2: Setup\n\n### Phase 2: Two\n";
            let only = "# Roadmap\n\n### Phase SETUP-2: Setup\n";
            let (_a, ambiguous) = project(&[("config.json", CUSTOM_CONFIG), ("ROADMAP.md", both)]);
            let subjects = vec!["feat(02-01): x".to_string()];
            assert_eq!(commit_scope_plan_with(&ambiguous.identity, &subjects), None);
            assert_eq!(
                attribute_with(&ambiguous.identity, None, None, Some("02-01"), None),
                None
            );
            assert_eq!(
                attribute_with(
                    &ambiguous.identity,
                    Some("Execute plan 01 of phase 02"),
                    None,
                    None,
                    None
                ),
                None
            );

            let (_b, unique) = project(&[("config.json", CUSTOM_CONFIG), ("ROADMAP.md", only)]);
            assert_eq!(
                commit_scope_plan_with(&unique.identity, &subjects).as_deref(),
                Some("02-01")
            );
            assert_eq!(
                attribute_with(&unique.identity, None, None, Some("02-01"), None),
                Some(id_plan("SETUP-2", 1))
            );
        }

        #[test]
        fn an_unqualified_bracket_scope_belongs_to_the_active_milestone() {
            let (_td, state) = bracket(&[]);
            let identity = &state.identity;
            let expected = id_plan("GSD.02-05", 1);
            assert_eq!(
                attribute_with(identity, None, None, Some("05-01"), None),
                Some(expected.clone())
            );
            assert_eq!(
                attribute_with(
                    identity,
                    Some("Execute plan 01 of phase 05"),
                    None,
                    None,
                    None
                ),
                Some(expected.clone())
            );
            assert_eq!(
                attribute_with(identity, None, None, Some("GSD.01-05-01"), None),
                Some(id_plan("GSD.01-05", 1))
            );
            let subjects = vec!["feat(05-01): x".to_string()];
            assert_eq!(
                commit_scope_plan_with(identity, &subjects).as_deref(),
                Some("05-01")
            );
            // Stems of the active phase join the same plan.
            assert_eq!(
                plan_ref_of_stem(identity, "05-01-setup"),
                Some(expected.clone())
            );
            assert_eq!(plan_ref_of_stem(identity, "GSD.02-05-01"), Some(expected));
            assert_eq!(
                plan_ref_of_stem(identity, "05.03-02"),
                Some(id_plan("GSD.02-05.03", 2))
            );
        }

        const PREFIXED: (&str, &str) = (
            "config.json",
            r#"{"phase_id_convention":"milestone-prefixed"}"#,
        );

        fn prefixed_plan(phase: &str, plan: u32) -> PlanRef {
            PlanRef {
                phase: PlanPhase::from_id(phase),
                plan,
            }
        }

        #[test]
        fn a_milestone_prefixed_text_names_the_plan_of_its_whole_phase() {
            let (_td, state) = project(&[PREFIXED]);
            let identity = &state.identity;
            let second = Some(prefixed_plan("3-01", 2));
            for text in ["Execute plan 02 of phase 03-01", "Execute plan 03-01-02."] {
                assert_eq!(
                    attribute_with(identity, Some(text), None, None, None),
                    second,
                    "{text}"
                );
            }
            let subjects = vec!["feat(03-01-02): x".to_string()];
            let scope = commit_scope_plan_with(identity, &subjects);
            assert_eq!(scope.as_deref(), Some("03-01-02"));
            assert_eq!(
                attribute_with(identity, None, None, scope.as_deref(), None),
                second
            );
            assert_eq!(plan_ref_of_stem(identity, "03-01-02-slug"), second);
            assert_eq!(prefixed_plan("3-01", 2).label(), "03-01-02");

            // A phase without a prefix reads as before.
            let plain = Some(prefixed_plan("5", 2));
            let subjects = vec!["feat(05-02): x".to_string()];
            let scope = commit_scope_plan_with(identity, &subjects);
            assert_eq!(
                attribute_with(identity, None, None, scope.as_deref(), None),
                plain
            );
            assert_eq!(
                attribute_with(
                    identity,
                    Some("Execute plan 02 of phase 05"),
                    None,
                    None,
                    None
                ),
                plain
            );
            assert_eq!(plan_ref_of_stem(identity, "05-02-slug"), plain);
        }

        #[test]
        fn the_plans_of_a_milestone_prefixed_phase_have_a_state_each() {
            let (_td, state) = project(&[
                PREFIXED,
                ("ROADMAP.md", "# Roadmap\n\n### Phase 3-01: Alpha\n"),
                (
                    "phases/03-01-alpha/03-01-01-one-PLAN.md",
                    "---\nwave: 1\n---\n",
                ),
                (
                    "phases/03-01-alpha/03-01-02-two-PLAN.md",
                    "---\nwave: 1\n---\n",
                ),
            ]);
            let second = prefixed_plan("3-01", 2);
            let item = UnmergedItem {
                key: UnmergedKey::Plan(second.clone()),
                worktree: PathBuf::from("/wt/b"),
                branch: None,
                short_ref: Untrusted::from_untrusted_source("b".into()),
                commits_ahead: None,
                dirty: None,
                state: UnmergedState::AwaitingMerge,
            };
            let mut scan = agents(vec![running("/wt/a", prefixed_plan("3-01", 1))]);
            scan.unmerged = vec![item];
            let view = derive(&scan, &state);
            assert_eq!(view.active_phase_id.as_deref(), Some("3-01"));
            // By another spelling than the stem on the disk, so by the plan it names.
            assert_eq!(view.plan_state("03-01-02-slug"), Some(PlanState::Finished));
            assert_eq!(view.plan_state("03-01-01-slug"), Some(PlanState::Running));
            assert_eq!(view.plan_state("03-01-03-slug"), None);
            assert!(view.unmerged_plan("03-01-02-slug").is_some());
            assert!(view.unmerged_plan("03-01-01-slug").is_none());
            assert_eq!(view.unmerged_in_phase("3-01"), 1);
            assert_eq!(view.unmerged_in_phase("3"), 0);
        }

        #[test]
        fn the_vote_names_a_custom_phase_and_a_tie_goes_to_the_later_declared_one() {
            let (_td, state) = custom(&[]);
            let view = derive(
                &agents(vec![
                    running("/wt/a", id_plan("AUTH", 1)),
                    running("/wt/b", id_plan("AUTH", 2)),
                    running("/wt/c", id_plan("PRODUCT-BOUNDARY", 1)),
                ]),
                &state,
            );
            assert_eq!(view.active_phase, None);
            assert_eq!(view.active_phase_id.as_deref(), Some("AUTH"));

            let tie = derive(
                &agents(vec![
                    running("/wt/a", id_plan("AUTH", 1)),
                    running("/wt/c", id_plan("PRODUCT-BOUNDARY", 1)),
                ]),
                &state,
            );
            assert_eq!(tie.active_phase_id.as_deref(), Some("PRODUCT-BOUNDARY"));
        }

        #[test]
        fn with_no_vote_a_custom_project_falls_back_to_its_active_phase_id() {
            let (_td, state) = custom(&[(
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: PRODUCT-BOUNDARY\n---\n",
            )]);
            let view = derive(&agents(Vec::new()), &state);
            assert_eq!(view.active_phase, None);
            assert_eq!(view.active_phase_id, Some(state.active_phase_id()));
            assert_eq!(view.active_phase_id.as_deref(), Some("PRODUCT-BOUNDARY"));

            // A numeric project keeps the number and the same spelling as its id.
            let (_n, numeric) = project(&[("ROADMAP.md", "# Roadmap\n")]);
            let view = derive(&agents(Vec::new()), &numeric);
            assert_eq!(view.active_phase, Some(numeric.active_phase_number()));
            assert_eq!(
                view.active_phase_id.as_deref(),
                Some(numeric.active_phase_number().to_string().as_str())
            );
        }

        #[test]
        fn a_custom_phase_joins_its_directory_plans_and_agent() {
            let (_td, state) = custom(&[
                (
                    "STATE.md",
                    "---\nstatus: executing\ncurrent_phase: PRODUCT-BOUNDARY\n---\n",
                ),
                (
                    "phases/CCM-PRODUCT-BOUNDARY-edges/PRODUCT-BOUNDARY-01-PLAN.md",
                    "# p\n",
                ),
                (
                    "phases/CCM-PRODUCT-BOUNDARY-edges/PRODUCT-BOUNDARY-02-PLAN.md",
                    "# p\n",
                ),
                (
                    "phases/CCM-PRODUCT-BOUNDARY-edges/PRODUCT-BOUNDARY-01-SUMMARY.md",
                    "# s\n",
                ),
            ]);
            let view = derive(
                &agents(vec![running("/wt/a", id_plan("PRODUCT-BOUNDARY", 2))]),
                &state,
            );
            assert_eq!(view.active_phase_id.as_deref(), Some("PRODUCT-BOUNDARY"));
            assert_eq!(view.plan_total, 2);
            assert_eq!(view.done, 1);
            assert_eq!(view.running, 1);
            assert_eq!(
                view.plan_state("PRODUCT-BOUNDARY-02"),
                Some(PlanState::Running)
            );
        }

        #[test]
        fn a_bracket_phase_resolves_through_the_roadmap_and_its_directory() {
            let (_td, state) = bracket(&[
                ("phases/GSD.02-05-real-work/05-01-PLAN.md", "# p\n"),
                ("phases/GSD.02-05-real-work/05-02-PLAN.md", "# p\n"),
            ]);
            let view = derive(
                &agents(vec![running("/wt/a", id_plan("GSD.02-05", 1))]),
                &state,
            );
            assert_eq!(view.active_phase_id.as_deref(), Some("GSD.02-05"));
            // The dashboard cell heads the ladder with the display form, as the
            // label beside it does (phase-40 review IN-02).
            assert_eq!(view.active_phase_display.as_deref(), Some("[GSD.02] 05"));
            assert!(
                view.summary_forms()[0].starts_with("[GSD.02] 05 \u{2219} "),
                "{:?}",
                view.summary_forms()
            );
            assert_eq!(view.plan_total, 2);
            assert_eq!(view.running, 1);
            assert_eq!(view.plan_state("05-01"), Some(PlanState::Running));
            // Without `wave:` metadata the unwaved list holds only the plans
            // something is known about (as for a numeric phase).
            assert_eq!(view.plan_state("05-02"), None);
        }

        fn unmerged_view(keys: Vec<PlanRef>) -> AgentView {
            AgentView {
                unmerged: keys
                    .into_iter()
                    .map(|plan| UnmergedItem {
                        key: UnmergedKey::Plan(plan),
                        worktree: PathBuf::from("/wt"),
                        branch: None,
                        short_ref: crate::text::Untrusted::from_untrusted_source("wt".to_string()),
                        commits_ahead: None,
                        dirty: None,
                        state: UnmergedState::AwaitingMerge,
                    })
                    .collect(),
                ..AgentView::default()
            }
        }

        #[test]
        fn unmerged_counts_keep_auth_and_auth_2_apart() {
            let view = unmerged_view(vec![
                id_plan("PRODUCT-BOUNDARY", 1),
                id_plan("AUTH", 1),
                id_plan("AUTH-2", 1),
                id_plan("AUTH-2", 2),
                PlanRef::from_id("13-01").unwrap(),
                id_plan("GSD.02-05", 1),
            ]);
            assert_eq!(view.unmerged_in_phase("PRODUCT-BOUNDARY"), 1);
            assert_eq!(view.unmerged_in_phase("AUTH"), 1);
            assert_eq!(view.unmerged_in_phase("auth-2"), 2);
            assert_eq!(view.unmerged_in_phase("13"), 1);
            assert_eq!(view.unmerged_in_phase("GSD.02-05"), 1);
            assert_eq!(view.unmerged_in_phase("GHOST"), 0);
            assert!(view.unmerged_plan("PRODUCT-BOUNDARY-01-login").is_some());
            assert!(view.unmerged_plan("PRODUCT-BOUNDARY-02").is_none());
            assert!(view.unmerged_plan("AUTH-2-02-more").is_some());
            assert!(view.unmerged_plan("13-01-slug").is_some());
            assert!(
                view.unmerged_plan("05-01-x").is_some(),
                "unqualified bracket stem"
            );
            assert!(
                view.unmerged_plan("GSD.02-05-01-x").is_some(),
                "qualified bracket stem"
            );
        }
    }
}
