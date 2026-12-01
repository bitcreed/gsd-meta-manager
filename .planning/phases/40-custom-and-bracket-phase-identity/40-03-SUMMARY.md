---
phase: 40-custom-and-bracket-phase-identity
plan: 03
subsystem: state-reader
tags: [phase-identity, bracket-ids, adr-612, gsd-core-1.24.0, router, conformance, dir-phase-id, plan-scope]

requires:
  - phase: 40-02
    provides: "PhaseIdConvention::Bracket, the qualified-key identity, the bracket reader intro, four bracket oracle fixtures"
  - phase: 40-01
    provides: "IdentityContext, command_spelling and its unsafe-id park, reaches / colliding_partial_phase through identity.same"
provides:
  - "bracket M2 dependency grammar: parse_depends_on emits canonical qualified keys"
  - "bracket sentinels (milestone 00/999, untagged leading 999) out of phases, progress and command spelling"
  - "[CODE.MM] PP prose, migration-window ordering, name-only bracket milestones, bare-token phase_section_in"
  - "reader-validated handoff ids: handoff_phase_id, StaleHandoff.phase_id / state_phase_id"
  - "IdentityContext::dir_phase_id and plan_scope, the consumer API for 40-04..07"
  - "router phase_identity through the identity context for custom and bracket projects"
  - "oracle fixtures bracket_qualified_dep and bracket_subphase (six bracket, nine custom, all agree)"
affects: [40-04, 40-05, 40-06, 40-07]

actuals:
  tokens: 20000
  tasks: 3
  commits: 3
plan_head_before: a1fb25be64e8a15dedab9b1032166926b08fc486
plan_head_after: 4f7befb5065fae9787a91f0c14acb2b2bea9ade0

tech-stack:
  added: []
  patterns:
    - "stored ids come only from resolve / phase_from_prose / qualified_key / dir_phase_id / plan_scope; anything else abstains"
    - "additive `_in` variants (roadmap_milestones_in, roadmap_progress_in, phase_section_in, handoff_staleness_in) keep every existing signature and test unchanged"
    - "bracket segments compared as de-padded text, never through an integer parse"

key-files:
  created: []
  modified:
    - src/state_reader/roadmap_md.rs
    - src/state_reader/phase_identity.rs
    - src/state_reader/mod.rs
    - src/state_reader/disk_status.rs
    - src/driver/router.rs
    - src/state_reader/owner_items/rules.rs
    - src/ui/screens/detail.rs
    - tests/driver_router_conformance.rs

key-decisions:
  - "name-only bracket milestones become milestone entries of their own, so in_current_milestone is false for other milestones' keys"
  - "the active name-only milestone is labelled `{STATE token} {name}` so STATE's `milestone: v2.0` finds it through active_milestone_index"
  - "additive `_in` function variants instead of signature changes"

requirements-completed: [PID-01, PID-02, PID-03, PID-04, PID-05]

duration: 45min
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 03: Bracket readers in full and free-text ids Summary

**A bracket project now reads dependencies (`[GSD.02] 05`, `GSD.02-05`, `Phase 01`), sentinels, name-only milestones, display-form prose and handoffs as gsd-core 1.24.0 does, and a custom or bracket phase id carried in a deferred-verification row, directory name or commit scope resolves through one set of identity helpers (`dir_phase_id`, `plan_scope`); all six bracket and nine custom oracle fixtures agree, and numeric, M-NN and custom output is unchanged.**

## Performance

- **Duration:** about 45 min of agent time
- **Tasks:** 3 (one tracer, two auto/TDD)
- **Files modified:** 8 (none created)

## Accomplishments

- **M2 dependencies (Task 1).** `parse_depends_on(text, own_number, convention)`; under Bracket it ports `tokenizePhaseDependencyReferences` (legacy, qualified, identity and bare kinds, position order, case-folded de-duplication, `Nothing`/`None` lead) into `parse_bracket_depends_on`. Legacy and bare tokens resolve against the declaring phase's own `CODE.MM` (Q3); non-canonical keys (`12A`, `05.03.07`) and self-references are dropped. Custom, Legacy and M-NN keep the old body byte-identical. The router's dependency checks already compared through the identity context (`roadmap_phase`, `identity.same`); a router test now pins a bracket phase waiting for `[GSD.02] 05`.
- **Sentinels (Task 2).** `is_bracket_sentinel` ports `isSentinelPhaseId(x, 'bracket')`; `IdentityContext::is_sentinel`, `recognize_phase_line` and the `## Progress` table apply it, so `GSD.00-*`, `GSD.999-*` and a leading `999` are left out while `[GSD.02] 999` and a bare `0` stay real. `command_spelling` therefore gives `None` for a sentinel key.
- **Prose and order.** `extract_phase_id` reads `[GSD.01] 01: Alpha review` as `GSD.01-01` (an uncanonical lead abstains); `phase_from_prose` qualifies a bare `Phase 05` with the active milestone; `cmp` orders a numeric id of the migration window as a phase of the active milestone.
- **Name-only milestones.** `roadmap_milestones_in(content, mode, state_milestone)` opens a milestone for a `## [CODE.MM] Name` heading (not a phase heading), continues it through a same-id heading (`(Phase Details)`), ends it at a different bracket id (`isBracketMilestoneBoundary`), never lets a bracket phase heading end it, and (`bracketFallbackHeadingMatches`) names the one whose `MM` is STATE's major when no `vX.Y` heading does. `phase_section_in` finds a bare `05` in the active milestone.
- **Handoffs.** `handoff_phase_id` stores only an id `phase_from_prose` validated; `handoff_staleness_in` judges `PhaseBehind` through `identity.cmp` when either side carries an id, for custom and bracket projects.
- **dir_phase_id / plan_scope (Task 3)** and the router's `phase_identity(text, identity, convention)`.
- **Fixtures.** `bracket_qualified_dep` (NoAction) and `bracket_subphase` (SameCommand) agree with the installed 1.24.0 oracle: "23 command comparisons, 7 declared divergences, 4 upstream-silent states, over 34 fixtures", no `SKIP:`.

## Task Commits

1. **Task 1 (tracer): resolve bracket dependencies end to end** - `c81cf708` (feat)
2. **Task 2: complete bracket phase id readers** - `42812fc9` (feat)
3. **Task 3: read phase ids from prose, directory names and commit scopes** - `4f7befb5` (feat)

**Plan metadata:** the commit carrying this file (docs).

## Final names and signatures for 40-04..07

`src/state_reader/phase_identity.rs`:

```rust
impl IdentityContext {
    /// The one directory-to-phase helper. Legacy: the leading token as written
    /// (`07.1-alpha` -> "07.1", `03-01-alpha` -> "03"), None for a name with no
    /// leading digit. MilestonePrefixed: the whole M-NN token (`03-01-alpha` -> "03-01",
    /// `14-2026-photos` -> "14"). Custom: dir_owner (marker, else longest declared prefix),
    /// else the numeric rule. Bracket: the qualified key (`GSD.02-05-real-work` ->
    /// "GSD.02-05", `GSD.02-05.03-sub` -> "GSD.02-05.03"); `GSD.2-07-bad` -> None;
    /// `12-legacy` -> "12".
    pub fn dir_phase_id(&self, dir_name: &str) -> Option<String>;
    /// (phase id, plan number) of a commit scope / plan id; None when absent or ambiguous.
    pub fn plan_scope(&self, text: &str) -> Option<(String, u32)>;
    // unchanged signatures, bracket behavior added:
    pub fn is_sentinel(&self, id: &str) -> bool;        // bracket: is_bracket_sentinel
    pub fn command_spelling(&self, id: &str) -> Option<String>; // None for a bracket sentinel
    pub fn cmp(&self, a: &str, b: &str) -> Ordering;     // migration-window numeric ids = phases of active milestone
}
pub fn is_bracket_sentinel(id: &str) -> bool;
```

`src/state_reader/mod.rs`: `StaleHandoff { phase, state_phase, written, reason, pub phase_id: Option<String>, pub state_phase_id: Option<String> }`; `fn handoff_phase_id(value: &serde_json::Value, identity: &IdentityContext) -> Option<String>` (private); `handoff_staleness_in(...)` (private). `HandoffFile.phase_id` is private.

`src/state_reader/roadmap_md.rs` (all additive, the old names unchanged): `roadmap_milestones_in(content, mode, state_milestone)`, `roadmap_progress_in(content, state_milestone, convention)`, `phase_section_in(content, phase_id, active_milestone: Option<&str>)`; `extract_phase_id(text, Bracket)` reads `[CODE.MM] PP`. `disk_status::{upstream_dir_token, strip_project_code_prefix}` and `phase_identity::{canonical_pad, split_canonical}` became `pub(crate)`.

`src/driver/router.rs`: `fn phase_identity(text, identity: &IdentityContext, convention) -> String` (private).

`tests/driver_router_conformance.rs`: six `bracket_` and nine `custom_` fixtures.

## Inferred decisions

- **Checklist rows keep declaring bracket phases** [conflict with the plan's behavior line, resolved for the pinned test]. The plan says "a checklist row for an undeclared bracket id adds no phase". The 40-02 test `a_bracket_checklist_row_is_its_phase_s_status` pins the opposite (rows `GSD.02-01`, `GSD.02-02` with no heading are listed), and the plan forbids editing existing tests, so a bracket checklist row declares its phase as a numeric one does. Completion and the `- [ ] [GSD.02] Phase 05: X` form are tested.
- **Parenthetical groups are stripped from a bracket `**Depends on**` value** as the non-bracket grammar does (the one documented divergence from gsd-core), so a qualifier is prose in every convention.
- **A legacy dependency under a numeric declaring id** (migration window) keeps its token as written: there is no milestone to qualify it with.
- **Active name-only milestone label** `{STATE's first token} {name}` (`v2.0 Foundation`): the one handle `active_milestone_index` matches on; STATE `2.0` without `v` is accepted too (a superset of upstream's `^v(\d+)`, consistent with `IdentityContext::active_milestone`). Other name-only milestones keep their bare name as label.
- **Fallback candidate excludes phase headings**: upstream's `bracketFallbackHeadingMatches` would also match a level-3 `### [GSD.02] 05:` heading by its intro; this build skips phase headings (a phase is not a milestone).
- **Section end** of a name-only milestone: a heading of the same id continues it, a bracket phase heading never ends it, and otherwise the existing level rule applies.
- **Progress rows** with a `[CODE.MM]` display tag use the tag's milestone for the sentinel decision; an unreadable tagged phase falls back to the tag alone.
- **`dir_phase_id` pads a bracket directory's phase segments canonically** (`GSD.02-5-x` is `GSD.02-05`), matching how directory ownership folds a bracket directory; a malformed milestone is `None`.
- **`plan_scope` under MilestonePrefixed**: `03-01-02` is plan 2 of phase `3-01`, the two-part `05-01` stays phase `5` plan 1 (as `PlanRef::from_id` reads it today). Under custom naming a legacy-shaped or code-stripped id also owns its `normalizePhaseName` spelling; a text no declared id owns falls to the numeric rule.
- **Router cell cleanup**: for a custom or bracket project the deferred-verification cell has `*`, backtick, `~` and a leading `#` removed before `phase_from_prose`, so `**AUTH**` gates as `19`-style cells do. A qualified-key cell (`GSD.02-05`) is not read as prose (upstream does not read it either).
- **Claude's-discretion placement** (per the plan): `dir_phase_id`, `plan_scope` and the free-text router gate live in this plan beside the bracket prose forms.
- **StaleHandoff test literals**: the three literals (detail.rs x2, rules.rs x1) gained `phase_id: None, state_phase_id: None`, a compile fix with no assertion changed.

## Oracle measurements

No measured value differed from 40-RESEARCH.md. `bracket_qualified_dep` (`NoAction`) and `bracket_subphase` (`SameCommand`) agreed with the installed gsd-core 1.24.0 on the first run.

## Deviations from Plan

### Plan-conflict note (no code change)

**1. [Plan conflict] "checklist row for an undeclared bracket id adds no phase"** contradicts the pinned 40-02 test; see Inferred decisions. The unit test here pins the rows that are declared by a heading.

### Auto-fixed Issues

**2. [Rule 1 - Bug] A custom deferred-verification cell with emphasis (`**AUTH**`) never gated its phase**
- **Found during:** Task 3 router test.
- **Issue:** `phase_from_prose` does not strip markdown emphasis, so the cell fell back to its raw text and compared unequal to the target.
- **Fix:** the router strips `*`, backtick, `~` and a leading `#` before reducing a custom or bracket cell.
- **Files modified:** `src/driver/router.rs`
- **Commit:** `4f7befb5`

**Total deviations:** 1 plan conflict, 1 auto-fixed bug. **Impact:** none on the plan's goal.

## Issues Encountered

None blocking. The tool sandbox refused a few long `python3` heredocs and `git -C ~/...`; they were split or replaced by the Edit tool.

## Known Stubs

None.

## Threat Flags

None. T-40-17: only ids `phase_from_prose` produced are stored on `HandoffFile` and `StaleHandoff` (test with `x;y`, `GHOST`, `$(rm -rf)`). T-40-18: `regex` crate throughout, line-bounded tokens, bracket segments compared as text (30-digit and 20-digit tests). T-40-19: `plan_scope` returns `None` when two declared ids own a scope (`02-01` with `SETUP-2` and `2`).

## Next Phase Readiness

40-04..07 can call `IdentityContext::{dir_phase_id, plan_scope, command_spelling, display_id, is_sentinel}`, `ProjectState::{active_phase_id, roadmap_phase, disk_status_for}`, `disk_status::find_phase_dir_with` and `phase_identity::display_for` without editing `phase_identity.rs` or `mod.rs`. Not yet routed through the new helpers (their plans): owner `dir_token`, driverctl `PHASE_KEY_RE`, worktree `split_dir`, archive `parse_phase_dir`, agents/waves attribution (`PlanRef::from_id` stays numeric until 40-05), and `backlog.rs`'s `phase_section` calls (a bracket backlog item needs `phase_section_in`).

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test --locked --no-fail-fast` passes in full (69 suites, 0 failed), including `driver_router_conformance` against the installed gsd-core 1.24.0 oracle (no `SKIP:` line), `driver_router_table`, `state_reader_test` and `owner_audit_conformance`.
- Acceptance greps: `tokenizePhaseDependencyReferences` in roadmap_md.rs 2, `identity.same` in router.rs 3, `name: "bracket_qualified_dep"` 1, `name: "bracket_` 6, `fn handoff_phase_id` 1, `pub state_phase_id: Option<String>` 1, `isBracketMilestoneBoundary` 2, `bracketFallbackHeadingMatches` 2, `pub fn dir_phase_id` 1, `pub fn plan_scope` 1, `phase_from_prose` in router.rs 2.
- `git log -F --grep='(40-03)' --name-only --format= -- tests/ | sort -u` prints only `tests/driver_router_conformance.rs`; the only pre-existing test bodies edited are the three `StaleHandoff` literals.
- No oracle verb is named in code under `src/` by this plan.

## Self-Check: PASSED

Found: all eight modified files; commits `c81cf708`, `42812fc9` and `4f7befb5` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
