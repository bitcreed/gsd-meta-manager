---
quick_id: 261224-jhs
phase: quick-261224-jhs
plan: 01
status: complete
subsystem: ui
tags: [tui, settle, preferences]
completed: 2026-12-25
commits: 7
---

# Quick 261224-jhs: Review findings on the settle popup and Preferences Summary

The settle popup names every check by its number, keeps typed text visible and claims no success
for a check that moved; Preferences and the configuration doc show what is live.

## Commits

| Commit | Findings | What |
|--------|----------|------|
| da856523 | F1 | settled checks are named as number ranges |
| ba732e94 | F4 | no check mark for a check that moved to another lane |
| 9d2a402c | F5, F6 | the input row stays visible; Up and Down take over from typed text |
| 03a16466 | F8 | the `gone` path is removed, `at_yes` words every refusal |
| e95d6b6f | F2, F3 | Preferences and docs/CONFIGURATION.md show the live preferences and what the template reaches |
| 3b4600d6 | F10, F12 | the reason exemption table is gone; the typed-entry state is probed with a typed number |
| c13e75cd | F9, F11, F13 | the render guard's comments and messages describe it as it is |

F7 was already fixed: the settle fields, Add, Create, enqueue and the driver answer use
`text_prompt::edit_text`. oneoff_viewer.rs keeps two own input arms; it is not part of this finding.

## Verification

Targeted: `ui::screens::render_escape_guard`, `ui::screens::settle_popup`, `ui::tests`, `ui::glyphs`,
`ui::screens::normal` (183 passed); `owner_settle_guard` (3) and `owner_settle_oracle` (4) passed.

## Changed expectations in existing tests

Number lists in the settle tests and the Move prompt, the 20/21 check test, and two Preferences strings.

## Known limit

A very long custom phase id can leave the reason field fewer than 20 cells at 80 columns.
