---
phase: 40-custom-and-bracket-phase-identity
plan: 05
subsystem: consumers
tags: [phase-identity, custom-ids, bracket-ids, driverctl, archive, workstreams, agents, attribution]

requires:
  - phase: 40-03
    provides: "IdentityContext::dir_phase_id and plan_scope, the consumer helpers"
  - phase: 40-02
    provides: "bracket qualified keys, bracket_dir_token, display_for"
  - phase: 40-01
    provides: "IdentityContext, find_phase_dir_with, read_marker, dir_owner_marked"
provides:
  - "driverctl gap rounds keyed by phase identity (phase_key_with)"
  - "archive listing of M-NN, bracket and custom directories (parse_phase_dir_with)"
  - "MilestoneClaim.phase_id and WorkstreamState::focus_phase_id"
  - "browser active directory through find_phase_dir_with and active_phase_id"
  - "worktree phases and plans keyed and ordered by identity (split_dir_with)"
  - "agent and fixer attribution for custom and bracket phases (PlanPhase, attribute_with, commit_scope_plan_with, AgentView.active_phase_id)"
affects: [40-06, 40-07]

actuals:
  tokens: 33000
  tasks: 3
  commits: 3
plan_head_before: a74810018ac13dd634a3eb463ecbbc3903ca6c2b
plan_head_after: 7d8e6a3af036e182855a85781d2c3cae35d897ac

tech-stack:
  added: []
  patterns:
    - "new behavior through additive `_with` items; every old signature kept (as `#[cfg(test)]` wrappers where only tests still call it)"
    - "one IdentityContext per scan (ScopeIdentities in the agents scan), never per file"
    - "ambiguous attribution abstains (plan_scope None)"

key-files:
  created: []
  modified:
    - src/driverctl/counters.rs
    - src/driverctl/scan.rs
    - src/archive.rs
    - src/state_reader/workstreams.rs
    - src/browser.rs
    - src/agents/worktree_phases.rs
    - src/agents/worktree_plans.rs
    - src/agents/waves.rs
    - src/agents/unmerged.rs
    - src/agents/mod.rs
    - src/agents/workstream_scope.rs
    - src/agents/fixers.rs

key-decisions:
  - "PlanRef.phase is a PlanPhase { Num(PhaseNum), Id(String) }, with PartialEq in both directions against PhaseNum"
  - "gap-round keys of a bracket project are the bare de-padded token, shared across milestones (fail-closed)"
  - "custom archive phases number by their position in identity order and the archive sorts custom projects by identity.cmp"

requirements-completed: [PID-04]

duration: one session
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 05: Remaining non-UI consumers Summary

**Driver gap rounds, the archive, workstream focus, the browser's active directory, worktree progress and agent and fixer attribution now read custom and bracket phase ids through the identity layer, and the pre-existing M-NN misreads in driverctl, archive and worktrees are fixed; numeric output is byte-identical (69 suites, 0 failed, including the 1.24.0 conformance oracle).**

## Accomplishments

- **driverctl (Task 1, tracer).** `counters::phase_key_with(dir, &identity)`: Legacy answers `phase_key` exactly; M-NN `03-01-x` is `3-01` (was `3`); custom `CCM-AUTH-login` is `AUTH`, `CCM-AUTH-2-x` is `AUTH-2`, `CCM-ZETA-x` is `None`; bracket `GSD.02-05-real-work` and `GSD.01-05-old` are `5`, `GSD.02-05.03-sub` is `5.03`, `GSD.2-07-bad` is `None`. `scan_verifications` loads the identity once. `mentions_phase("/gsd-plan-phase AUTH --gaps", "AUTH")` and `("... 05 --gaps", "5")` are asserted in a test; `launcher/gate.rs` is untouched.
- **archive.** `parse_phase_dir_with` / `load_milestone_archive_with`; `03-01-alpha` of an M-NN project is `Phase 03-01: Alpha` (number `3-01`); `GSD.01-05-old` is `Phase [GSD.01] 05: Old` (number 5); a custom dir lists as `Phase AUTH: Login`, owned by a declared heading or its own `.phase-id` (`read_marker`), unowned dirs skipped as before. `load_milestone_by_key` passes the project's or workstream's own identity.
- **workstreams.** `MilestoneClaim.phase_id`; `WorkstreamState::focus_phase_id(now)` (live claim, else most advanced real unfinished phase ranked by `identity.cmp`, else `state.active_phase_id()`); `focus_phase` and `focus_inference` resolve through it. `focus_phase_id == focus_phase_number.map(to_string)` is tested for the sentriq workstreams at four instants.
- **browser.** `resolve_active_phase_dir` uses `state.active_phase_id()` and `find_phase_dir_with(.., &state.identity)`: custom `CCM-AUTH-login`, bracket `GSD.02-05-real-work`.
- **worktrees.** `split_dir_with` / `split_dir_marked`; `main_keys`, detection, `main_plan_keys` compare through `identity.key`, group by owner (`AUTH` and `AUTH-2` stay apart) and order by `identity.cmp`. `WorktreePhase.id` is the declared id / qualified key; `WorktreePlans.key` is `phase_key` for a number, else the id.
- **agents.** `PlanPhase`, `PlanRef::from_scope`, `attribute_with`, `commit_scope_plan_with`, `plan_ref_of_stem`; the vote counts custom and bracket plans with ties to the later phase under `identity.cmp`; the fallback is `state.active_phase_id()`; `disk_for` takes a `PlanPhase`; `unmerged_in_phase` and `unmerged_plan` count custom and bracket plans; `unmerged.rs`, `mod.rs`, `workstream_scope.rs` (new `ScopeIdentities`, `resolve_with`) and `fixers.rs` use `find_phase_dir_with`.

## Task Commits

1. **Task 1 (tracer): key driver gap rounds by phase identity** - `ea4299f0` (feat)
2. **Task 2: archive, workstream, browser and worktree phase identity** - `3aca38c9` (feat)
3. **Task 3: attribute agents to custom and bracket phases** - `7d8e6a3a` (feat)

**Plan metadata:** the commit carrying this file (docs).

## Final names for 40-06 / 40-07

- `workstreams::WorkstreamState::focus_phase_id(&self, now) -> Option<String>`; `MilestoneClaim { phase, phase_id: Option<String>, updated_at }`.
- `agents::waves::AgentView.active_phase_id: Option<String>` (always set by `derive`); `active_phase: Option<PhaseNum>` is `None` for a custom or bracket winner.
- `agents::waves::PlanPhase { Num(PhaseNum), Id(String) }` with `from_id`, `padded`, `as_num`, `Display` (canonical spelling) and `PartialEq` against `PhaseNum` both ways; `PlanRef { phase: PlanPhase, plan }`, `PlanRef::from_scope(&identity, text)`.
- `agents::waves::{attribute_with, commit_scope_plan_with}` (`attribute`, `commit_scope_plan`, `PlanRef::from_id` keep their numeric form); `pub(crate) plan_ref_of_stem(&identity, stem)`.
- `archive::{load_milestone_archive_with, parse_phase_dir_with}`, `pub(crate) archive::phase_dir_slug`.
- `driverctl::counters::phase_key_with`, `agents::worktree_phases::{split_dir_with, split_dir_marked}`, `worktree_plans::main_plan_keys_with`, `unmerged::{main_done_keys_with, worktree_done_keys_with}`, `workstream_scope::{ScopeIdentities, resolve_with}`.

## Inferred decisions

- **detail.rs compatibility (orchestrator note).** Added `impl PartialEq<PlanPhase> for PhaseNum` in `waves.rs` (preferred option); `detail.rs` is untouched, and no `AgentView` literal anywhere needed a fix.
- **Bracket gap-round key** is the bare de-padded token, shared across milestones; the cap can only trip early. A legacy-named directory in a bracket project keys as its number.
- **Custom numeric owner** (a declared `3`) keys as the `PhaseNum` display; any custom id verbatim.
- **Archive:** `load_milestone_archive(dir, v)` keeps its signature and reads the identity from the parent only when `dir` is named `milestones` (otherwise a plain numeric archive). A custom id's `number` is its 1-based position in `identity.cmp` order among the archive's custom ids, and a custom project's archive sorts by `identity.cmp`; ties (the same bare number of two bracket milestones) sort by label. A marker that does not own its directory falls back to the declared-prefix rule.
- **Workstream focus:** in a custom or bracket workstream sentinels are skipped in the middle step; a numeric workstream skips an unparseable number exactly as `real_unfinished_phase` does.
- **Worktrees:** the main project's identity reads both main and worktree directories; a worktree directory's own `.phase-id` is read for a custom project.
- **Attribution:** the ledger (tier 5) also resolves through `from_scope`; tier 2 of a custom or bracket project reads `plan <token>` and resolves it; an M-NN project keeps the numeric grammar (plan_index reads `03-01-02` as phase 3, as it does today); `commit_scope_plan_with` skips a scope no declared id resolves (`feat(app-2)`) and continues to older subjects, and an ambiguous `02-01` yields no plan at all.
- **Stems:** `plan_ref_of_stem` reads the longest prefix of a stem that is a scope (`AUTH-2-01-login` is `AUTH-2`, never `AUTH`). `AgentView::plan_state` also matches a stem that follows a plan label, and a qualified bracket label by its unqualified index.
- **Fixers:** `find_phase_dir_with` (project identity, loaded once in `estimate`); a custom fixer reports `phase: None`, `FixerEstimate` gains no field.
- **Wrappers kept for existing tests:** `read_milestone_claim`, `workstream_scope::resolve`, `worktree_phases::{split_dir, main_keys}`, `worktree_plans::main_plan_keys`, `unmerged::summary_plan` remain with their old signatures as `#[cfg(test)]` items (their production callers moved to the `_with` forms), so no existing test changed.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] `tests/spawn_seam_guard.rs` rejected a second test module after `mod tests`**
- **Found during:** final full test run.
- **Issue:** my `#[cfg(test)] mod identity_tests` at column zero in `waves.rs` followed `mod tests`; guard `no_production_item_follows_a_test_module_marker` fails on that.
- **Fix:** nested the module inside `mod tests`.
- **Files modified:** `src/agents/waves.rs`
- **Commit:** `7d8e6a3a`

**2. [Plan criterion] `grep -c "fn split_dir_with"` would print 2** because a test name began with that text; the test was renamed (`splitting_a_dir_reads_the_identity_layer_spelling`).

**Total deviations:** 1 bug, 1 criterion note. **Impact:** none on the plan's goal. No file outside the plan's list was edited, no existing test changed, `tests/` and `src/launcher/gate.rs` carry no `(40-05)` commit, and `phase_identity.rs` and `state_reader/mod.rs` were not edited.

## Oracle measurements

None needed: this plan changes consumers only, and the 1.24.0 conformance suite (`driver_router_conformance`) passes unchanged.

## Known Stubs

None.

## Threat Flags

None. T-40-11: archive markers go through `phase_identity::read_marker` (lstat, size cap); `IdentityContext::load` runs once per scan (`scan_verifications`, the archive load, each worktree detector, `ScopeIdentities` in the agents scan, the fixer estimate). T-40-12: attribution abstains on ambiguity (`plan_scope` None, tested with `SETUP-2` and `2`), `AUTH` and `AUTH-2` are owner-compared everywhere (counts, worktree keys, stems), and the bracket gap-round key can only make the cap trip earlier.

## Known limits (for 40-07)

- `AgentView.active_phase` is `None` for a custom or bracket active phase, so every `summary_forms` / `waves_model` reader that keys on it must switch to `active_phase_id` (40-07).
- `worktree_plans_for(number)` still compares `phase_key(number)` to `WorktreePlans.key`; a bracket key is found by its qualified spelling only.
- No test drives the git-backed `scan_project_with` end to end for a custom or bracket project (the agents tests under `src/agents` avoid git, and `tests/` was out of bounds); the attribution, vote, derive, unmerged and scope joins are each covered by unit tests with TempDir projects.

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test --locked --no-fail-fast` passes in full (69 suites, 0 failed, no `SKIP:`), including `driver_router_conformance` against the installed gsd-core 1.24.0 oracle and `spawn_seam_guard`.
- Acceptance greps: `pub fn phase_key_with` 1, `phase_key_with` in scan.rs 2, `dir_phase_id` in archive.rs 1, `pub fn focus_phase_id` 1, `find_phase_dir_with` in browser.rs 3, `fn split_dir_with` in worktree_phases.rs 1 (after the rename), `pub enum PlanPhase` 1, `pub fn attribute_with` 1, `disk_status::find_phase_dir(` 0 in mod.rs, workstream_scope.rs and fixers.rs.
- No `(40-05)` commit touches `tests/` or `src/launcher/gate.rs`.

## Self-Check: PASSED

Found: all twelve modified files; commits `ea4299f0`, `3aca38c9` and `7d8e6a3a` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
