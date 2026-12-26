---
quick_id: 261224-jhr
phase: quick-261224-jhr
plan: 01
subsystem: ui
status: complete
completed: 2026-12-25
key-files:
  modified:
    - src/ui/screens/normal.rs
    - src/ui/screens/oneoff.rs
    - src/ui/screens/oneoff_viewer.rs
    - src/ui/screens/help.rs
    - src/ui/screens/render_escape_guard.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/delete_confirm.rs
    - src/ui/screens/driver_confirm.rs
    - src/ui/screens/detail.rs
    - src/state_reader/mod.rs
    - docs/GETTING-STARTED.md
    - docs/CONFIGURATION.md
plan_head_before: 3436b2e258cd791b785865a443ccd06b55b2a96d
plan_head_after: 993f0180
commits: 8
---

# Quick 261224-jhr: Review findings in src/ui/screens Summary

The dashboard row names and draws one phase in text that reads without color, the footer keeps the filter, the sort order and the help key at every width, and the one-off popups window, scroll and keep their keys.

## Commits

| Commit | Findings |
|---|---|
| b240eccd | F2: own text for every stage state, help section `Status Column` |
| 409d8b57 | F1: stages of the phase the row names |
| 87e95f46 | F6, F12: footer widths, colors, unknown and failed counts |
| d16fe7cf | F4, F5: kept filter named, empty result, Esc |
| f4ea3a90 | F7, F8, F9, F10: windowed lists, scrolled content, ends of inputs |
| c9c5659d | F14, F15: unreadable state, resume hint |
| 554e5143 | F11: badge and status line comments |
| 993f0180 | F13: one context fixture |

## Seen failing first

- F1: the row read `P6: Six` beside `D  R  P  E  V` of phase 4.
- F2: `NoDirectory` was drawn as `D  R  P  E  V`.
- F4: after `/` and Esc the selection was `alpha` instead of `charlie`.
- F5: no `filter:` in the footer, no `No project matches` in the table.
- F6: at 80 columns the footer read `15 projects 5 a [/]search ...`.
- F12: `idle` was dark gray instead of yellow.
- F7, F9: a todo and a run took two rows at 80 columns.
- F8: the typed end `tail5_` and the composer's ` END_` were not drawn; word 40 of a long task was never shown.
- F10: no scroll hint, and the key hint was cut off.
- F14: list and viewer said `is not running, so there is nothing to stop`.
- F15: the hint named master.

## Skipped

- F3: already fixed; `agent_summary_line` looks for the word in the whole form, and `stalled_agents_are_yellow_whatever_follows_the_count` covers it.

## Changed expectations of existing tests

- The `test_compact_pipeline_*` tests expected the same five letters for every state; they are now one table of text and color per state (F2).
- The resume hint and the `T` help row name the checkout's branch (F15).

## Deviations from Plan

- F7 was partly fixed before: the picker was windowed, but titles still wrapped and the type row could leave the screen. The rest is done here.
- F7 to F10 are one commit, because they share the new split into content and key hint.
- A loading project whose summary is known still counts in its category and as loading, which an existing test pins. The parts add up to the total for loading projects without a summary.
- Commit trailers use the session named by the run's rules, not the one in the plan.
- `docs/CONFIGURATION.md` got two sentences: scrolling, and the unreadable state.
- The status title of the detail view referred to the removed comment and got the same short one.

## Public API

- `CutKey::refusal` is gone; `CutKey::judge` returns the command with its question, or the refusal.
- `oneoff::result_lines` no longer ends with the key hint.
