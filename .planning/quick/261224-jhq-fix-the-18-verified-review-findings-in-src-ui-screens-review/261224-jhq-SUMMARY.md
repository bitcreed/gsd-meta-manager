---
quick_id: 261224-jhq
phase: quick-261224-jhq
plan: 01
status: complete
subsystem: ui
tags: [tui, help, owner-inbox]
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F10, F11, F12, F13, F14, F15, F16, F17, F18]
key-files:
  created: []
  modified:
    - src/ui/screens/help.rs
    - src/ui/screens/inbox.rs
    - src/ui/screens/normal.rs
completed: 2026-12-25
plan_head_before: 09c86963d99fd1c66c60a7bd42aa66fd56a3a9df
plan_head_after: 664dd9d78766ec73edf3cbc499812c7a87d05f2c
commits: 4
---

# Quick 261224-jhq: Review findings on the help and the Owner inbox Summary

Every help row can be read whole by paging, every key of the detail tabs is found in the
overlay, and the inbox shows what was selected or opened and says what it has not read yet.
17 of the 18 findings are fixed here. F9 is left to 261224-09a.

## Commits

| Commit | Findings | What |
|--------|----------|------|
| 96654a57 | F2, F3, F4 | the help body wraps to the popup; pages follow the visible height; `more` sits on the border |
| f11257af | F1, F5, F11, F12, F13 | rows for the tab keys; the legend without two unreachable badges; names, comments, test tables |
| af737b06 | F6, F7, F8, F10, F14 to F18 | fold headings, scrolling, the partly read empty text, inbox tests |
| 664dd9d7 | none | moves one section of the help's module doc |

## Findings

| Finding | Change | Failure seen before the fix |
|---------|--------|-----------------------------|
| F1 | 15 rows for the Queue, Sessions, Git, Docs and Config tabs; the Tab row names the dashboard too | `every_key_of_the_detail_tabs_is_found_under_its_tab`: "keys without a row", 19 keys with the flag on and 19 with it off |
| F2 | `help_lines` returns authored rows, `wrap_body` fits them to the popup; draw, find and `at_section` use the same body | `paging_through_the_help_shows_every_row_whole_at_every_size`: "a row is cut" at all six size and flag combinations |
| F3 | a page is the visible rows minus one, 1 to `PAGE_SCROLL_LINES` | the same test: "lines never shown" at 80x24 and 50x10 |
| F4 | the mark is a bottom title of the popup | the same test: "covered" and "wrong mark on the border" |
| F5 | the paused and external-job rows are gone; the needs-a-human row names both causes; `alias_badge` doc | `the_badge_legend_lists_only_badges_the_dashboard_can_paint`: the paused row is listed |
| F6 | a heading for Stale (with the configured days) and for Acknowledged | `the_rows_of_an_open_fold_stand_under_a_heading_that_names_it`: only `v1.0` and `v0.9` head rows |
| F7 | `scroll_to_item` treats a check and its detail lines as one block | `a_selected_check_is_on_screen_with_its_detail_lines`: the `expected:` line of stop 10 is not on screen at 80x24 |
| F8 | `so far` and the counts, before the key hint | `a_partly_read_fleet_never_reads_as_no_work`: the body says only "No owner work" |
| F9 | nothing here | 261224-09a plans it. It was not merged when this item ran, so the code still computes the rows several times per frame |
| F10 | an opened fold is scrolled to | `opening_a_fold_on_a_full_screen_shows_its_first_rows`: `v1.0` is not on screen |
| F11 | comments about removed features, a test doc on the wrong test, spelling | none, comments |
| F12 | `Remove project from the list (its files stay)` | `the_dashboards_d_key_removes_a_project_from_the_list_only` |
| F13 | the Driver rows are listed once; the flag-off test also asserts each row with the flag on | none, tests |
| F14 | the docs of `toggle_key` and `phrase_and_extras`; the fixture sentence | none, comments |
| F15 | `v` goes through the key arm and the recorded plan must carry the session | none, the old assertion could not fail |
| F16 | the dead bindings and the self-comparison are gone; the alias column is asserted instead | none, tests |
| F17 | one `row_key_outcome` helper for both tests, `render_with` on `draw_screen` | none, tests |
| F18 | the fold under the sub-cursor after each step; the section title, also from other start offsets | none, both held |

The badge test in `normal.rs` (`a_paused_or_externally_waiting_project_shows_the_needs_human_badge`)
passed at once: it pins the existing rule that makes the two legend rows wrong.

## Changed expectations of existing tests

- `page_down_then_page_up_returns_to_the_top` and `scrolling_past_the_end_clamps_and_the_first_page_up_still_moves`: a page is 19 rows with 20 visible, not 20.
- `reveal_offset_keeps_a_visible_line_and_moves_the_view_otherwise`: the last visible row counts as visible, because nothing covers it.
- `finding_a_key_scrolls_the_current_match_into_view`: runs on drawn frames at three sizes and checks the marked continuation rows.
- The tests that compared hand-wrapped rows compare the authored row.
- `owner_sections_are_hand_wrapped_and_nothing_is_cut_at_100_columns` and `help_opened_from_the_inbox_shows_the_inbox_section_at_100x30` are replaced by `no_wrapped_row_is_wider_than_the_popup_and_continuations_hang_under_the_text` and `help_opened_on_a_section_starts_at_its_heading`, which cover more widths and go through the inbox's own `?`.
- The find tests take their totals from the body, so a new row does not break them. The no-entry test uses `w` instead of `n`, which has a row now.
- `the_detail_navigation_block_is_documented_as_whole_rows`: the new wording of the Tab row.
- The five-glyph legend test and `the_help_screen_has_no_driver_heading_and_no_injection_legend_when_off` no longer list the two removed badges.
- `empty_and_loading_states`: the lane case removes one digest, so it now reads "so far" and "1 loading".
- `the_fold_line_walks_and_opens_old_debt_and_acknowledged`: looks for the fold line by its open marker, since the heading says Acknowledged too.
- `row_keys_on_an_item_act_on_the_parent` also presses `x`.

## Deviations from the plan

- The plan's wording for Tab ("next tab in the detail view") does not match the code. Tab switches to the project's session on both screens, and the row says so.
- Two rows the plan did not list: Enter on the Git tab and on the Docs tab.
- The text column under the badge legend is 5, not 4, because each badge constant ends in a blank.
- At 50 columns some words are longer than the text column and are split, so the end-to-end test compares whole words at 80 and 100 columns and characters at 50.
- The Config rows `a` and `x` already existed and are unchanged.

## Tests

- `ui::screens::inbox ui::screens::owner ui::screens::help ui::screens::render_escape_guard`: 324 passed.
- `ui::screens::detail ui::screens::normal ui::glyphs ui::tests ui::screens::driver_run`: 831 passed.
- `cargo fmt --check` passes. Clippy and the full suite are left to the coordinator.

No new input, process, file access or network access. No stubs.
