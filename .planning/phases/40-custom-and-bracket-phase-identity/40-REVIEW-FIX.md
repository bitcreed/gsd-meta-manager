---
phase: 40-custom-and-bracket-phase-identity
fixed_at: 2026-12-01T00:00:00Z
review_path: .planning/phases/40-custom-and-bracket-phase-identity/40-REVIEW.md
iteration: 1
findings_in_scope: 4
fixed: 3
skipped: 1
status: partial
---

# Phase 40: Code Review Fix Report

**Fixed at:** 2026-12-01
**Source review:** .planning/phases/40-custom-and-bracket-phase-identity/40-REVIEW.md
**Iteration:** 1

**Summary:**
- Findings in scope: 4 (Critical + Warning + Info, `--all`, as phases 36-38)
- Fixed: 3
- Skipped: 1

Fixes were applied in place on `master` by the orchestrator (no fixer subagent was available in the
dispatching session), one atomic commit per finding. After the last fix, on master:
`cargo fmt --check` clean, `cargo clippy --all-targets --locked -- -D warnings` clean,
`cargo test --locked --no-fail-fast` 69 suites, 5040 passed, 0 failed, including
`tests/driver_router_conformance.rs` against the installed gsd-core 1.24.0.

## Fixed Issues

### WR-01: `IdentityContext::cmp` is not a total order under the bracket convention

**Files modified:** `src/state_reader/phase_identity.rs`
**Commit:** ca3ef316
**Applied fix:** Under the bracket convention every pair now ranks through `BracketRank`: numeric
ids by `PhaseNum` ahead of keys when no milestone is active; qualified keys and (with an active
milestone) every `PhaseNum` id as milestone-scoped ids, ordered by milestone (`cmp_digits`), token
(`cmp_token`: `PhaseNum` order when both parse, a parsable token ahead of an over-long one, digit
runs otherwise) and code; everything else last by text. Two numeric ids and two text ids keep
their old order, and every existing ordering assertion passes unchanged. `cmp_bracket` and
`bracket_order_text` are gone. Regression test `the_bracket_order_is_transitive_over_a_mixed_list`
checks reflexivity, antisymmetry and transitivity over 15 mixed ids with and without an active
milestone; before the fix a probe over the same shape found 18 cycles.

### WR-02: Roadmap id column truncates every bracket display id to the same prefix

**Files modified:** `src/ui/roadmap_graph.rs`, `src/ui/roadmap_view.rs`, `src/ui/screens/detail.rs`
**Commit:** 0eee2b5a
**Applied fix:** `RoadmapModel` gains `wide_ids` (false from `layout_list`), set by the
`roadmap_model_at` identity post-pass when any scope is custom or bracket; `RoadmapModel::id_cap`
returns 16 for such a model and 8 otherwise, and both id-column sites use it (the `MAX_ID_CELLS`
constant is gone). Numeric, decimal and `M-NN` layouts are byte-identical (every existing roadmap
golden and test passes). Regression test `the_roadmap_tab_draws_bracket_and_long_custom_ids_whole`
renders the Roadmap tab at 120x30 and asserts `[GSD.02] 01  Setup`, `[GSD.02] 05  Real work`,
`[GSD.01] 05 Old`, `PRODUCT-BOUNDARY` and `PRODUCT-PRICING` are drawn whole.

### IN-02: The dashboard agents cell names a bracket phase by its canonical key

**Files modified:** `src/agents/waves.rs`
**Commit:** 0327ec8f
**Applied fix:** `AgentView` carries `active_phase_display`, which `derive` renders with
`state.identity.display_id` from the active id; the executor ladder heads its forms with it when
set (`[GSD.02] 05 ∙ w1/2 ∙ …`), else with the id as before. Numeric (`P13`) and custom (`AUTH`)
forms are unchanged. Assertions added to `a_bracket_phase_resolves_through_the_roadmap_and_its_directory`.

## Skipped Issues

### IN-01: The `inbox` CLI text spells a bracket phase by its canonical key

**File:** `src/inbox.rs:497-505`, `:1323-1334`
**Reason:** Deliberate per D-17, which scopes the display form to the TUI. The CLI text is also the
text the TUI's `y` copies (`group_checklist`, 37 D-09), and the canonical key is the identity a
reader can pass back (`next --target-phase GSD.02-05`); `inbox --json` already carries `display_id`
next to `phase`. Switching the text would touch the shared copy path and the CLI goldens for a
cosmetic gain. Recorded, not changed.
