---
phase: 40-custom-and-bracket-phase-identity
reviewed: 2026-12-01T00:00:00Z
depth: standard
files_reviewed: 7
files_reviewed_list:
  - docs/GSD-CORE-SYNC.md
  - src/agents/waves.rs
  - src/state_reader/phase_identity.rs
  - src/ui/roadmap_graph.rs
  - src/ui/roadmap_view.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/owner_block.rs
findings:
  critical: 0
  warning: 1
  info: 3
  total: 4
  necessity: 0
status: issues_found
---

# Phase 40: Code Review Report (incremental re-review since e98ff24f)

**Reviewed:** 2026-12-01
**Depth:** standard
**Files Reviewed:** 7
**Status:** issues_found

## Summary

Scope: the diff `e98ff24f..HEAD` for the fixes to WR-01 (`IdentityContext::cmp` total order), WR-02 (roadmap id column width), IN-02 (agents cell display id) and commit aaf36624 (Owner header display ids). The `inbox` CLI text keeping canonical keys is by design (D-17) and is not re-raised.

- WR-01 (total order): fixed. `BracketRank` gives every pair one rank (numeric, then milestone-scoped, then text), and `cmp_token` is a consistent preorder (parsable tokens by `PhaseNum`, parsable before unparsable, unparsable by digit runs). Bracket projects never have `has_custom_order()` (`is_custom()` is false under bracket), so returning before the custom-order branch drops no behavior. `the_bracket_order_is_transitive_over_a_mixed_list` runs the symmetry and transitivity checks over 15 ids and 2 milestone states and passes.
- IN-02 (agents cell) and the Owner header (`display_gate`): correct. Every phase-bearing field of `ClosesAfter` is mapped, and the counts and keys stay canonical. Their tests pass.
- WR-02 (id column width): only partly fixed. See WR-01 below.

I ran the four new or changed tests (`the_bracket_order_is_transitive_over_a_mixed_list`, `the_roadmap_tab_draws_bracket_and_long_custom_ids_whole`, `the_header_names_bracket_phases_by_their_display_id`, `roadmap_summary_names_a_bracket_active_phase_by_its_display_form`). All pass. The WR-01 case below is not covered by them, because every fixture uses the 3-letter code `GSD`.

## Warnings

### WR-01: the 16-cell id cap re-creates the shared-prefix truncation for longer project codes and custom ids

**File:** `src/ui/roadmap_graph.rs:1271` (consumed at `src/ui/roadmap_view.rs:667` and `:1204`)
**Issue:** `id_cap()` returns a fixed 16 for custom and bracket scopes. `truncate()` (`roadmap_view.rs:213`) keeps the head of the text and puts `…` last, so an id wider than the cap loses the part that tells phases apart. A bracket display id is `[CODE.MM] PP[.SS]`, which is `len(CODE) + 8` cells for a plain phase and `len(CODE) + 11` with a sub-phase. The project code is `[A-Z][A-Z0-9_]*` and has no length limit, so:
- `[WORDOCLOCK.02] 05`, `[WORDOCLOCK.02] 06` and so on (18 cells) all draw as `[WORDOCLOCK.02]…`. This is the defect WR-02 set out to fix: every phase of a milestone gets the same label.
- `[PLURION.02] 05.03` and `[PLURION.02] 05.04` (18 cells) draw the same way.
- Custom ids over 16 cells (`PRODUCT-PRICING-TIERS` and `PRODUCT-PRICING-FLOORS`) collapse to `PRODUCT-PRICING…`.

The new test only uses the 3-letter code `GSD` and `PRODUCT-BOUNDARY`/`PRODUCT-PRICING` (exactly 16 and 15 cells), so it cannot catch this. The project code lengths seen in this workspace (Sentriq, Plurion, Wordoclock) are the realistic case. The 8-cell numeric column stays correct, since numeric ids never exceed it.
**Fix:** Do not fix the cap at a magic 16. Either let the wide column grow to the widest id and bound it by a share of the pane, so the name column keeps its minimum, or truncate from the left (keep the distinguishing tail) when an id must be cut. For example:
```rust
pub fn id_cap(&self, pane_w: usize) -> usize {
    if self.wide_ids { (pane_w / 3).max(8) } else { 8 }
}
```
Add a test with a project code of 8 or more characters, with and without a sub-phase, asserting that two phases of one milestone render distinct id cells.

## Info

### IN-01: stale and unresolvable rustdoc on `IdentityContext::cmp` after the WR-01 rewrite

**File:** `src/state_reader/phase_identity.rs:1164-1171`
**Issue:** The doc still links `[`Self::bracket_order_text`]`, which this diff removed (the link no longer resolves). It also says that "with no active milestone" a bracket key against a numeric id "keeps the numeric rule". After the rewrite there is no numeric-rule fallback: the numeric id ranks as `BracketRank::Numeric` and sorts ahead of every key. The result is the same, but the doc names a mechanism that no longer exists. `bracket_rank`'s own doc has the correct description.
**Fix:** Replace the `bracket_order_text` link with `[`Self::bracket_rank`]` and reword the last sentence: "Two numeric ids order by `PhaseNum`; with no active milestone a numeric id sorts before every bracket key; any other text sorts last."

### IN-02: the Start-now line prefixes a display id with `P`, giving `P[GSD.02] 05`

**File:** `src/ui/roadmap_view.rs:785`
**Issue:** For a workstream phase, the Start-now line formats `" {tag} P{id} {name}"`. The `P` abbreviates "phase number" (the same reasoning `summary_forms` applies in `waves.rs:1063`). Now that the id post-pass in `roadmap_model_at` replaces `p.id` with `[GSD.02] 05`, or with a custom id such as `AUTH`, this draws `ws P[GSD.02] 05` and `ws PAUTH`. The agents cell was fixed for this in IN-02, but this line was not.
**Fix:** Add `P` only when the id is numeric (`PhaseNum::parse(&p.id).is_some()`); otherwise draw the id as written.

### IN-03: `display_gate` clones the gate it then overwrites, and a new phase-list field would silently stay canonical

**File:** `src/ui/screens/owner_block.rs:308-321`
**Issue:** `..gate.clone()` clones all four lane vectors, `phases_open` and `not_built` only to discard them. The struct update also means a phase-list field added to `ClosesAfter` later would pass through undisplayed, and no test would flag it. This is minor, and nothing is wrong today.
**Fix:** Build the struct with `test`, `decide`, `fix` and `blocked` copied explicitly (they are `usize`) and no `..gate.clone()`. The compiler then flags a new field.

---

_Reviewed: 2026-12-01_
_Reviewer: Claude (gsd-code-reviewer)_
_Depth: standard_
