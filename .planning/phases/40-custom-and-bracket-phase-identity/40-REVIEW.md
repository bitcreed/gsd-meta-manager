---
phase: 40-custom-and-bracket-phase-identity
reviewed: 2026-12-01T00:00:00Z
depth: standard
files_reviewed: 34
files_reviewed_list:
  - docs/GSD-CORE-SYNC.md
  - docs/SCRIPTING.md
  - src/agents/fixers.rs
  - src/agents/mod.rs
  - src/agents/unmerged.rs
  - src/agents/waves.rs
  - src/agents/workstream_scope.rs
  - src/agents/worktree_phases.rs
  - src/agents/worktree_plans.rs
  - src/app.rs
  - src/archive.rs
  - src/browser.rs
  - src/driver/router.rs
  - src/driverctl/counters.rs
  - src/driverctl/scan.rs
  - src/inbox.rs
  - src/next_cli.rs
  - src/state_reader/disk_status.rs
  - src/state_reader/mod.rs
  - src/state_reader/owner_items/context.rs
  - src/state_reader/owner_items/handoff.rs
  - src/state_reader/owner_items/mod.rs
  - src/state_reader/owner_items/rules.rs
  - src/state_reader/owner_items/scan.rs
  - src/state_reader/phase_identity.rs
  - src/state_reader/phase_num.rs
  - src/state_reader/queue_md.rs
  - src/state_reader/roadmap_md.rs
  - src/state_reader/workstreams.rs
  - src/status_cli.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/owner_actions.rs
  - src/ui/screens/owner_block.rs
  - src/ui/screens/owner_settle.rs
findings:
  critical: 0
  warning: 2
  info: 2
  total: 4
status: issues_found
---

# Phase 40: Code Review Report

**Reviewed:** 2026-12-01
**Depth:** standard
**Files Reviewed:** 34 (scope: `check evaluation-scope --phase 40`, task-commit union, plus the
`tests/` and fixture files it lists, read as evidence; `d299da82` included through `src/agents/waves.rs`)
**Status:** issues_found
**Reviewer:** orchestrator inline (the dispatching session exposes no subagent tool, so the
gsd-code-reviewer instructions were followed in place). Necessity was not assessed separately;
no finding below is a necessity finding, so `necessity:` is omitted.

## Summary

Reviewed the phase-40 diff (`6fa5e55e..HEAD`). The security-relevant core holds: custom ids are
filtered at the reader (`is_clean_id`), markers are read through `symlink_metadata` plus the bounded
`read_text_file`, the display form `[GSD.02] 05` is produced only by `display_for` and never reaches
argv (`command_spelling`, `hint_token`, `is_phase_argument`), bracket segments are compared as text
(no integer parse), ambiguous attribution abstains (`plan_scope`), and numeric, decimal and `M-NN`
paths return early into the old code in every helper checked (`key`, `same`, `resolve`,
`command_spelling`, `dir_phase_id`, `phase_key_with`, `active_phase_id`).

Two defects: the bracket comparator is not a total order once an active milestone exists and a
mixed list holds a qualified key of another milestone plus a numeric id it cannot qualify (letter
suffix, two-level decimal) or plain text; and the Roadmap id column truncates every bracket display
id to the same 8-cell prefix. Two smaller spelling inconsistencies between surfaces.

## Warnings

### WR-01: `IdentityContext::cmp` is not a total order under the bracket convention

**File:** `src/state_reader/phase_identity.rs:1110-1169`
**Issue:** With an active milestone, `cmp` orders a qualified key against a plain numeric id by
reading the numeric id as a phase of the active milestone (`bracket_order_text`), but only when the
numeric id is `PP` or `PP.SS`. Any other id (`12A`, `9.1.2`, plain text) falls through to the
`PhaseNum` rule, where it sorts before every bracket key (`Some` vs `None`) and against other numeric
ids by number. That breaks transitivity. Probed with `bracket_ctx("v2.0")`:
`GSD.01-05 < 09` (09 reads as `GSD.02-09`), `09 < 12A` (numeric), but `GSD.01-05 > 12A`; the same
for `9.1.2` and for text such as `AAA`. 18 cycles over eight ids. `cmp` feeds `sort_by` in
`src/archive.rs:621`, `src/agents/worktree_phases.rs:242` and `src/agents/worktree_plans.rs:194`;
since Rust 1.81 the standard sort may panic when it detects a non-total order (the MSRV is 1.89), and
otherwise returns an order that depends on the input order. `active_phase_id` (`mod.rs:458`) and the
stale-handoff `PhaseBehind` check (`mod.rs:1040`) can flip with the argument order.
**Fix:** Under the bracket convention rank every id into one class sequence and compare classes
first: (a) a bracket key, or (with an active milestone) any `PhaseNum` id read as a phase of the
active milestone, by (milestone, then `PhaseNum` order of the token when both tokens parse, else the
digit-run rule); (b) without an active milestone, `PhaseNum` ids by `PhaseNum` before bracket keys,
as today; (c) everything else last, by text. Pairs of two numeric ids and pairs of two text ids
keep their current order, so numeric projects and bracket projects without keys are unchanged. Add
a test that asserts transitivity over a mixed list (keys of two milestones, `09`, `12A`, `9.1.2`,
text), with and without an active milestone.

### WR-02: Roadmap id column truncates every bracket display id to the same prefix

**File:** `src/ui/roadmap_view.rs:59`, `:669`, `:1206`
**Issue:** `MAX_ID_CELLS = 8` clamps the id column of the list pane and of the panel's entry rows.
The 40-07 post-pass (`detail.rs:4131-4149`) puts the display form into `PhaseFacts.id`, which is 11
cells for `[GSD.02] 05`, so `pad_left`/`pad_right` cut every bracket id to `[GSD.02…`. Rendered at
120x30 (see 40-UI-REVIEW.md): the list rows read `[GSD.02…  Setup` and `[GSD.02…  Real work`, the
Parallel panel `[GSD.01… Old` and `[GSD.02… Setup`. A custom id longer than 8 cells collides the
same way with a sibling sharing its first 7 characters (`PRODUCT-BOUNDARY`, `PRODUCT-PRICING`).
`a_bracket_roadmap_model_draws_the_display_id_and_keeps_the_canonical_key` checks `PhaseFacts.id`
only, so the drawn row was never tested.
**Fix:** Let the model record that it holds identity ids (set in the `roadmap_model_at` post-pass
for a bracket or custom scope) and widen the cap for that model only (16 cells), keeping 8 for
every other model so numeric, decimal and `M-NN` layouts stay byte-identical. Add a render test of
the Roadmap tab for the bracket and custom fixtures.

## Info

### IN-01: The `inbox` CLI text spells a bracket phase by its canonical key

**File:** `src/inbox.rs:497-505`, `:1323-1334`
**Issue:** `group_line` and `phase_cell` print `ph GSD.02-05` from `group.phase`; the TUI owner
block prints `ph [GSD.02] 05` for the same group (`owner_block.rs` `display_phase`), and
`inbox --json` carries both. D-17 scopes the display form to the TUI, so this is a consistency gap
between two views of one inbox, not a contract break.
**Fix:** Draw `OwnerDigest::display_id(group)` in the CLI phase cell (bracket groups only; numeric
and custom output unchanged), or record that the CLI deliberately prints the identity string.

### IN-02: The dashboard agents cell names a bracket phase by its canonical key

**File:** `src/agents/waves.rs` `summary_forms` (commit `d299da82`)
**Issue:** The widest executor form is headed by `GSD.02-05` while the dashboard label beside it
reads `P[GSD.02] 05: …` (D-17). `AgentView` carries no identity, so the display form is not
available there today. The id itself is reader-validated, so drawing it raw is safe.
**Fix:** Carry the display id on `AgentView` (filled where `active_phase_id` is) and head the form
with it, or accept the canonical key in the narrow cell.

---

_Reviewed: 2026-12-01_
_Depth: standard_
