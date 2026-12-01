# Phase 40 — UI Review

**Audited:** 2026-12-01
**Baseline:** abstract 6-pillar standards (no 40-UI-SPEC; the phase adds no UI surface). The binding
decisions are `40-CONTEXT.md` D-12, D-13, D-17 and D-18: ids drawn as the project writes them
(custom = the id, bracket = `[GSD.02] 05`), "labels keep their current layout with the display id
substituted ... existing truncation/width rules apply", commands spelled only through
`command_spelling`.
**Screenshots:** not captured. Ratatui TUI plus plain CLI text, no browser or dev server. The TUI was
audited by rendering the Roadmap tab through the test `TestBackend` (`render_detail_to_text_at`, 120x30)
over the 40-07 `bracket_identity_state` and `custom_identity_state` fixtures, plus a code read of the
phase-40 diff (`55bb0ea6..HEAD`) of `src/app.rs`, `src/ui/screens/detail.rs`, `owner_block.rs`,
`owner_actions.rs`, `owner_settle.rs`, `src/inbox.rs`, `src/status_cli.rs`, `src/agents/waves.rs`.
**Interaction captures:** off (`workflow.ui_interaction_capture` is false)
**Audit runner:** orchestrator inline (the dispatching session exposes no subagent tool, so the
gsd-ui-auditor instructions were followed in place).

---

## Pillar Scores

| Pillar | Score | Key Finding |
|--------|-------|-------------|
| 1. Copywriting | 3/4 | `(not command-safe: run it by hand)` is precise and only appears for an id with no spelling; `P[GSD.02] 05: Real work` reads crowded but is what D-17 asked for |
| 2. Visuals | 3/4 | Header, panel title, Start-now line and owner rows draw `[GSD.02] 05` and `AUTH` correctly; the agents cell names the same phase `GSD.02-05` (canonical key) |
| 3. Color | 4/4 | No new color; the not-command-safe reason reuses the hint's DarkGray/dim style, so it reads as part of the hint |
| 4. Typography | 4/4 | No new modifiers or roles; display ids go through `shown()` and the existing fit/truncate helpers |
| 5. Spacing | 2/4 | The Roadmap id column is capped at 8 cells (`MAX_ID_CELLS`), so every bracket id `[GSD.02] 05` (11 cells) is cut to `[GSD.02…`: all phases of a milestone show the same id in the list and the Parallel panel |
| 6. Experience Design | 3/4 | Unsafe ids park instead of launching, hints keep the text with a reason, suggestions drop phase-bearing entries; the `inbox` CLI text names a bracket phase `ph GSD.02-05` where the TUI says `ph [GSD.02] 05` |

**Overall: 19/24**

No pillar is a 1 and every flow completes (the Roadmap still navigates by name and the panel title
shows the full id), so there is no BLOCKER. Findings are WARNINGs unless marked minor.

---

## Top Priority Fixes

1. **WARNING (highest): Roadmap id column truncates every bracket id to the same prefix.**
   `src/ui/roadmap_view.rs:59` `MAX_ID_CELLS = 8` clamps the id column in the list pane (`:669`) and
   the panel's entry rows (`:1206`); `pad_left`/`pad_right` then cut `[GSD.02] 05` to `[GSD.02…`.
   Rendered at 120x30:
   ```
   │ ◍          [GSD.02…  Setup                                   —  W1   │
   │   ◉      ► [GSD.02…  Real work                             0/1  W1   │
   ...
   │ Parallel  ◦ [GSD.01… Old
   │           ◍ [GSD.02… Setup done
   ```
   The column that exists to tell phases apart tells none apart; a custom id over 8 cells
   (`PRODUCT-BOUNDARY` → `PRODUCT…`) collides the same way with a sibling sharing its first 7
   characters. The 40-07 test checks `PhaseFacts.id`, not the drawn row, so it did not catch this.
   Fix: let the model say when it holds identity-display ids (bracket display forms or custom ids) and
   widen the cap for that model only (about 16 cells), keeping 8 for numeric, decimal and M-NN models
   so their layout stays byte-identical; add a render test of the Roadmap tab for both fixtures.
2. **WARNING: the `inbox` CLI text and the TUI owner block spell a bracket phase differently.**
   `src/inbox.rs:502-504` and `:1331-1333` (`group_line`, `phase_cell`) print `ph GSD.02-05` from
   `group.phase`; `owner_block.rs` `display_phase` prints `ph [GSD.02] 05` for the same group, and
   `inbox --json` carries both (`phase` + `display_id`). D-17 scopes the display form to the TUI, so
   this is a consistency gap, not a contract break. Fix: draw `OwnerDigest::display_id(group)` in
   the CLI phase cell too (bracket projects only; numeric output unchanged).
3. **Minor: the dashboard agents cell names a bracket phase by its canonical key.**
   `src/agents/waves.rs` `summary_forms` (fix `d299da82`) heads the widest form with
   `GSD.02-05` while the label beside it reads `P[GSD.02] 05: …`. Fix: head it with
   `identity.display_id(..)` when one exists (the cell is width-laddered already).

---

## Detailed Findings

### Pillar 1: Copywriting (3/4)
- `NOT_COMMAND_SAFE` (`detail.rs:116`) ` (not command-safe: run it by hand)` is appended only when
  the hint carries a `/gsd-` command and the id has no spelling (`detail.rs:8841`, `:8929`); rendered
  test with `AUTH$X` (`detail.rs:38717`). Clear and actionable.
- Minor: `P[GSD.02] 05: Real work` (`app.rs:350-372`, `phase_list_label_with`) glues the `P`
  prefix to a bracket; D-17 fixed this layout ("`P{id}: name`"), so it is recorded, not scored down.
- Router park detail `phase id {id} is not command-safe` (`driver/router.rs:1045`) matches the hint
  wording.

### Pillar 2: Visuals (3/4)
- Rendered Roadmap header `proj · v2.0 · phase [GSD.02] 05 executing`, panel title
  `Phase [GSD.02] 05`, Start-now `◦[GSD.01] 05 Old ║ ◉[GSD.02] 05 Real work (active)`: the
  focal elements carry the full display id.
- Owner block rows draw `ph [GSD.02] 05` and fit 80 and 140 columns
  (`owner_block.rs` test `bracket_groups_draw_the_display_id_and_keep_the_qualified_key`).
- Agents cell spelling differs from the label (Top fix 3).

### Pillar 3: Color (4/4)
- No color constant added in the phase diff; the reason span is `Color::DarkGray`
  (`detail.rs:8844`) beside an existing dim hint, the Waves line uses the existing `dim` style.

### Pillar 4: Typography (4/4)
- No new `Modifier` use in the diff; ids are routed through `shown()` / `shown_phase_with`
  (`detail.rs:91-98`) and the existing `fit_cells` / `truncate` helpers.

### Pillar 5: Spacing (2/4)
- `MAX_ID_CELLS = 8` truncation (Top fix 1). D-17's "existing truncation/width rules apply" did not
  account for the display form being 11+ cells wide, so the rule now hides the identity.
- Custom ids in the rendered fixture (`AUTH`, `BILLING`) fit and right-align as numeric ids do.

### Pillar 6: Experience Design (3/4)
- Unsafe custom ids: router parks with a reason, owner actions re-validate with
  `is_phase_argument`, queue suggestions drop phase-bearing entries, hints stay text with a reason.
- The display form never reaches a command (`hint_token`, `command_spelling`; tests in
  `phase_identity.rs`, `next_cli.rs`).
- CLI/TUI spelling split for bracket phases in the inbox (Top fix 2).

---

## Follow-up

The code review carried these findings forward (40-REVIEW.md, 40-REVIEW-FIX.md): Top fix 1 is
WR-02, fixed in `0eee2b5a` (id column 16 cells for custom and bracket models, 8 otherwise); Top fix
3 is IN-02, fixed in `0327ec8f`; Top fix 2 is IN-01, skipped (D-17 scopes the display form to the
TUI; the CLI text is also the TUI's copy text). Scores above are as audited, before those fixes.

---

## Files Audited
- `src/app.rs` (`phase_display_label`, workstream line)
- `src/ui/screens/detail.rs` (`shown_phase`, `hint_token`, roadmap post-pass, hints, Waves crumb)
- `src/ui/roadmap_view.rs` (id column, `MAX_ID_CELLS`, `entry_rows`)
- `src/ui/screens/owner_block.rs`, `owner_actions.rs`, `owner_settle.rs`
- `src/inbox.rs`, `src/status_cli.rs`
- `src/agents/waves.rs` (`summary_forms`)
- `.planning/phases/40-custom-and-bracket-phase-identity/40-CONTEXT.md`, `40-0{1..7}-SUMMARY.md`
