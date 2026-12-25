---
quick_id: 261224-jhq
mode: quick-batch
phase: quick-261224-jhq
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/ui/screens/help.rs
  - src/ui/screens/inbox.rs
  - src/ui/screens/normal.rs
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F10, F11, F12, F13, F14, F15, F16, F17, F18]   # item-local names, no ROADMAP linkage; F9 belongs to 261224-09a

must_haves:
  truths:
    - "F2: at 80 and at 100 columns every help row is readable to its last word."
    - "F3, F4: paging through the help from the top shows every row whole at least once, also the row that the `more` mark used to cover."
    - "F1: every key the detail view binds in the Queue, Sessions, Git, Docs and Config tabs has a help row, and pressing the key in the overlay finds that row."
    - "F5: the badge legend lists only badges the dashboard can paint."
    - "F6: the rows of the open Stale fold and of the open Acknowledged fold each stand under a heading that names the fold."
    - "F7: the detail lines of the selected check are on screen with it, also in an expansion taller than the body."
    - "F8: an inbox with no listed work says so without claiming it for projects that are still loading or could not be read."
    - "F10: opening a fold on a full screen shows the first rows of that fold."
  artifacts:
    - path: src/ui/screens/help.rs
      provides: "Help rows wrapped to the popup's text width, the `more` mark on the border, paging by the visible height, the missing key rows"
      contains: "title_bottom"
    - path: src/ui/screens/inbox.rs
      provides: "Fold headings, scrolling over a whole check block, the partly loaded empty text, scrolling to an opened fold"
      contains: "so far"
    - path: src/ui/screens/normal.rs
      provides: "The `alias_badge` doc and the test that paused and external-job projects paint the needs-a-human badge"
      contains: "BADGE_NEEDS_HUMAN"
  key_links:
    - from: src/ui/screens/help.rs
      to: src/ui/screens/owner_file_view.rs
      via: "`wrap_line` wraps the description of each help row"
    - from: src/ui/screens/inbox.rs
      to: src/ui/screens/help.rs
      via: "`HelpScreen::at_section` gets the frame width, so the section offset counts wrapped rows"
    - from: src/ui/screens/inbox.rs
      to: src/ui/screens/owner_block.rs
      via: "the (line, stop) map of `inbox_expansion_lines_mapped` gives the end of a check's block"
---

<objective>
Fix the verified review findings on the help overlay and the Owner inbox (review findings set 28): 10 Minor and 8 Nit, of which one Minor is already covered by a sibling item.

Purpose: the help shows everything the app can do, with no row cut, skipped or covered, and the inbox shows what the user just selected or opened and never reads as empty while it does not know yet.
Output: a wrapped and pageable help body with the missing key rows, an inbox with fold headings and correct scrolling, true comments, and tests that can fail.

The findings, by the names used below:

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | the help omits keys the detail tabs bind | 2 |
| F2 | Minor | long help rows are cut at the popup border | 1 |
| F3 | Minor | PageDown jumps further than the popup shows, so rows are skipped | 1 |
| F4 | Minor | the `more` mark is painted over the last visible row | 1 |
| F5 | Minor | the legend explains a paused and an external-job badge that are never painted | 2 |
| F6 | Minor | rows of the open Stale and Acknowledged folds have no heading | 3 |
| F7 | Minor | the detail lines of the selected check stay below the window | 3 |
| F8 | Minor | a partly loaded or unreadable fleet reads "No owner work" | 3 |
| F9 | Minor | the inbox clones its triage rows several times per frame | none, see below |
| F10 | Minor | opening a fold on a full body does not scroll to it | 3 |
| F11 | Nit | stale comments, a doc on the wrong test, spelling | 2 |
| F12 | Nit | three different names for removing a project | 2 |
| F13 | Nit | the Driver rows are typed twice in tests, `line_text` is reimplemented | 1, 2 |
| F14 | Nit | comments describe an Enter behavior that is gone; a fixture sentence on the wrong function | 3 |
| F15 | Nit | the live-session test can never fail | 3 |
| F16 | Nit | dead test code, a comparison of a value with itself, two stale test comments | 3 |
| F17 | Nit | duplicated test helpers | 3 |
| F18 | Nit | two tests assert less than their names say | 3 |

F9 is not planned here: 261224-09a computes the fold totals and the rows once per frame and clones a single group once. Say so in the SUMMARY and change nothing for it.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/ui/screens/help.rs

`src/ui/screens/inbox.rs` has 7,000 lines, `src/ui/screens/normal.rs` and `src/ui/screens/detail.rs` are large too. Read them by function with grep and a line range.

<sibling_items>
Merged before this item runs; build on what you find, and do not redo it:

- 261224-09a: inbox rendering computes fold totals and rows once per frame (covers F9). `render`, `full_plan` and their callers may look different from the description below; keep its single computation.
- 261224-09b: adds the help row `Ctrl+U / Ctrl+W` and an error line in the inbox footer.
- 261224-09d: adds a `stale` row to the run-state legend of the help.
- 261224-09g: `owner_file_view::wrap_line` is `pub(super)` and corrected; the live-session test and the archived totals are adapted.

Running or planned beside this item, with a small textual overlap in help.rs or normal.rs:

- 261224-hx1 and 261224-hx2 (a separate branch) add the Config rows `a` and `x` to the help, around the `g` row.
- 261224-jhr adds one row that explains the letters of the phase columns to a non-key section of the help, and corrects rank numbers in the `alias_badge` comment.

On a conflict keep both sides. This is why the find-count tests in Task 2 stop pinning totals.
</sibling_items>

<planner_findings>
Checked against the code at 73942a76:

- `help_lines(experimental)` builds rows with `row(key, desc)`: `"  {key:<13} {description}"`, so a description starts at character 16. `wrap_owner_sections`, `wrapped_row`, `HELP_ROW_MAX` and `HELP_DESC_MAX` wrap only the two owner sections, for 100 columns. 74 other key rows are wider than the 62 cells an 80-column frame leaves.
- Badge legend rows are `"  {glyph} {meaning}"` (text from character 4). Rows of the two Driver state legends are `"  {glyph} {word:<16} {gloss}"` (text from character 21).
- `help_entries` attaches a row whose key column is blank to the entry above it, so blank-led continuation rows are found and highlighted with their entry.
- `the_help_screen_never_says_sent_received_or_acknowledged` rejects three words anywhere in the body; new rows must avoid them.
- `detail.rs` (`agents_strip_footer_and_help_advertise_the_jumps`) and many help tests look for whole authored rows in `help_lines(..)`. They stay valid when `help_lines` returns unwrapped rows and the wrapping is a separate step.
- `state_has_attention_evidence` (screens/mod.rs) is true for every paused project and every waiting external job, root or workstream, and the needs-a-human arm of `row_badge` comes first. The later two arms cannot be reached.
- The glyph of the paused badge is also a wave glyph and a run-state glyph, so a test for its absence must look at the badge legend rows only.
- `inbox_expansion_lines_mapped` returns its lines and an ordered list of (line, stop). `expansion_for` appends the `run ...` line after them.
</planner_findings>

<decisions>
- The help wraps to the real popup width, not to a second fixed width: one place decides, and it also holds for a narrow terminal.
- The needs-a-human rule stays as it is. Its legend row names what it covers, and the two unreachable legend rows go.
- `Remove project` is the name for the dashboard's `d` key, as in the popup it opens. The footer hint `[d]el` stays: it is a key hint and has no room.
- The Stale heading does not repeat the lanes, and the empty text does not point to the Stale fold.
- US spelling is corrected in help.rs only; the same spelling elsewhere in `src/` is another sweep.
</decisions>

<executor_constraints>
- You run unattended in your own worktree under `.claude/worktrees/`. Before the first edit run `git rev-parse --show-toplevel` and `git branch --show-current` and confirm both. Never commit on master.
- This repository is public: no private project names, home paths or paths of the review files in code, comments, commits or the SUMMARY. The source is "review findings".
- Check each finding against the current code first. If one no longer holds, leave the code and say so in the SUMMARY.
- Tests first where practical: write the test, see it fail, note the failing assertion in the SUMMARY, then fix.
- Run cargo as `heavy cargo ...` in the background and use its notification. No fixed sleeps; a timeout is not a pass. Run only the tests named here; the coordinator runs the full suite.
- A hook filters cargo output. Where a check reads output, use `rtk bypass`, and see that more than 0 tests ran.
- Tests use temp folders only. Never touch the user's real gsdmm config or registered projects. Never use pkill or killall. Never print a secret.
- Every project text that is drawn goes through `render_for_terminal` (in the inbox: `shown`).
- Comments you write or change say what holds now and why; no history and no task, phase or decision numbers. Before removing old comment text, check that no test looks for it.
- US spelling, no emojis.
- Name every changed expectation of an existing test in the SUMMARY, with the reason.
- Conventional commits, path-scoped (`git commit -- <paths>`, never `git add -A`), each ending with the two lines
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc`.
- Do not touch STATE.md, ROADMAP.md or BATCH.json. No push, tag or release. Never stash, reset or commit what is not yours. Invoke no GSD command.
- If a command is refused with "Denied via ClaudeAR", wait two minutes and retry, up to three times, then stop and report. Never look for a way around it.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Every help row can be read whole, page by page (F2, F3, F4)</name>
  <files>src/ui/screens/help.rs, src/ui/screens/inbox.rs</files>
  <precondition>`src/ui/screens/owner_file_view.rs` has `pub(super) fn wrap_line` (from 261224-09g). If it is missing, stop and report.</precondition>
  <read_first>
    help.rs: `row`, `help_lines`, `wrapped_row` and `wrap_owner_sections`, `HelpScreen` with `at_section` / `find` / `current_line`, `handle_key`, `render`, `more_below`, `help_entries`, `reveal_offset`, and the tests named below.
    owner_file_view.rs: `wrap_line`. inbox.rs: the `?` arm and the `width` and `viewport` cells. detail.rs: `clamp_scroll`, `ViewportMetrics`, `PAGE_SCROLL_LINES`.
  </read_first>
  <behavior>
    - End to end, drawn on a test terminal at 80x24, 100x30 and 50x10, experimental on and off: starting at the top and pressing PageDown until the offset stops changing, every row of the wrapped body appears whole, in at least one frame, inside the popup border.
    - At each of these sizes no wrapped row is wider than the popup's inner width, and the words of the wrapped body, in order, equal the words of the authored body.
    - While content extends below, the bottom border carries `more`; at the end it does not. No body row is ever covered.
    - PageDown followed by PageUp returns to the start; with 20 visible rows a page is 19 rows; with a visible height of 0 or 1 a page is 1 row; a page never exceeds `PAGE_SCROLL_LINES`.
    - `?` from the inbox at 80x24 and 100x30 opens with the `Owner Inbox` heading as the first visible row.
    - Finding a key whose row wraps marks the row and its continuation rows, and the match is in view.
  </behavior>
  <action>
    Write the end-to-end test first and see it fail on cut rows, on the covered row and on the skipped rows.

    F2: let `help_lines(experimental)` return the authored rows, one `Line` each, unwrapped. Add one function that takes this body and a text width and returns the drawn body. It walks the lines and remembers the current heading. The text column is 16 for key rows, 4 under the badge legend heading, 21 under the two Driver state legends, and the line's own leading blanks for everything else that is too wide (such as the closing hint). For a line wider than the text width, keep its first (text column) characters as the head, wrap the rest with `owner_file_view::wrap_line` to the width minus the text column, put the head before the first piece and blanks of the same length before each further piece. Cut by characters, never by bytes. A key label longer than its column needs no special case, because its tail is simply the start of the wrapped rest. Keep the styles.

    Add one function that gives the text width for a frame width, computed through `centered_rect` and the border, so it cannot differ from what `render` draws; bound it below at 30. Give `HelpScreen` a width cell beside `viewport`, written by `render`. `render`, `find`, `current_line` and the test helper that reads the current line all use the wrapped body at that width. `at_section` takes the frame width as a further argument, and the inbox passes the frame width it recorded at its last draw; check that its `width` cell holds the full frame width, and if it does not, record that too.

    Remove the wrapper that served only the owner sections, its two width constants and its row helper (named in the planner findings). Tests that used the row helper compare with `line_text` of `row(..)`. Turn `owner_sections_are_hand_wrapped_and_nothing_is_cut_at_100_columns` into the general width check, or drop it if the new test covers it fully.

    F3: page in both directions by the visible height minus one row, at least 1 and at most `PAGE_SCROLL_LINES`. The one shared row lets the reader keep his place. Update `page_down_then_page_up_returns_to_the_top` and `scrolling_past_the_end_clamps_and_the_first_page_up_still_moves` to the new step.

    F4: draw the mark as a bottom title of the popup block, in the dim color it has today, while `more_below` is true, and drop the paragraph drawn over the last row. `reveal_offset` then treats the last visible row like any other; remove its special case, adapt `reveal_offset_keeps_a_visible_line_and_moves_the_view_otherwise`, and correct the comments that speak of a covered row.

    Use `line_text` where tests you touch here join spans by hand.
  </action>
  <verify>
    <automated>set -o pipefail; rtk bypass heavy cargo test --lib -- ui::screens::help ui::screens::inbox ui::screens::detail ui::screens::render_escape_guard 2>&1 | grep -E '^test result: ok\. [1-9]'</automated>
    <automated>test "$(rtk bypass grep -c 'title_bottom' src/ui/screens/help.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'fn wrap_owner_sections|HELP_ROW_MAX: ' src/ui/screens/help.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'saturating_(add|sub)\(PAGE_SCROLL_LINES\)' src/ui/screens/help.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The end-to-end test passes at all three sizes with the flag on and off; the help opened from the inbox starts at its section at 80 and 100 columns; one wrapping step serves the whole body. Committed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The help lists the keys and badges that exist (F1, F5, F11, F12, F13)</name>
  <files>src/ui/screens/help.rs, src/ui/screens/normal.rs</files>
  <read_first>
    detail.rs: the key arms of the Queue, Sessions, Git, Docs (with its Files sub-tab) and Config tabs, to confirm each row below. normal.rs: `row_badge`, `alias_badge` and its doc, the Tab arm. mod.rs: `state_has_attention_evidence`.
    help.rs: the first section of `help_lines`, `BADGE_LEGEND`, `DRIVER_ONLY_BADGES`, `matching_entries`, and the tests from `the_badge_legend_names_all_five_dashboard_glyphs_by_their_constants` to the end.
  </read_first>
  <behavior>
    - A table of (key, tab name) for every row added below: pressing the key in the overlay finds an entry whose description names that tab.
    - A key no row lists still gives the no-entry notice and marks nothing.
    - A project that is paused, and one that waits on an external job, each at the root and in a workstream, gets `BADGE_NEEDS_HUMAN` from `row_badge`.
    - The rows of the badge legend carry neither the paused nor the external-job glyph, with the flag on and off, and the needs-a-human row names both causes.
    - Every Driver row is in the body with the flag on and missing with it off, from one list.
  </behavior>
  <action>
    F1: first write the table test and see it fail. Then add these rows as one group in the first key section, directly before the `m` row, each description unique and ending in `(detail view)`:
    Queue tab: `a` add a command; `e` edit the selected command; `d / x` delete the selected command, after a confirmation; `J / K` move the selected command down or up; `Enter / Space` mark the selected command done, which removes it.
    Sessions tab: `n` start a new Claude session.
    Git tab: `p` show only commits that touch `.planning/`, or all.
    Docs tab: `e` edit the selected Markdown file in `$EDITOR` (archived files are read-only). Docs tab, Files: `g` go to the `.planning/` root; `p` go back to the phase folder it opened with.
    Config tab: `/` filter the settings; `Enter / Space` edit the selected setting; `r` reload.
    Confirm each against its key arm and correct the wording where the code differs. Config `a` and `x` come from 261224-hx1 and 261224-hx2: add `x` only if its arm exists and no row is there yet, with the wording of that arm. The `Tab` row names both of its meanings, focus the session on the dashboard and next tab in the detail view; adapt `the_detail_navigation_block_is_documented_as_whole_rows`. Do not use the three words that `the_help_screen_never_says_sent_received_or_acknowledged` rejects.

    `n` now has a row, so give `keys_no_row_lists_give_the_no_entry_notice_and_mark_nothing` a key that nothing binds. In the find tests (`j_and_k_highlight_rows_instead_of_scrolling`, `repeating_a_key_cycles_through_its_matches_and_wraps`, `case_matters_and_ranges_expand`, `named_keys_find_their_rows`, `a_fresh_key_starts_at_the_first_match_at_or_below_the_top_row`) take the total from `matching_entries` instead of a typed number; where the test needs several matches, assert that the total is at least 2.

    F5: remove the paused and the external-job row from `BADGE_LEGEND` with the imports that become unused, and give the needs-a-human row the text `waiting on a human: paused, an external job, or a parked driver run`. Do not change `state_has_attention_evidence` or `row_badge`. In normal.rs extend the last paragraph of the `alias_badge` doc: the external-job arm is superseded for the same reason as the paused arm. Put the badge test in normal.rs and the legend test in help.rs. Rename the test that speaks of five glyphs, and update the list of surviving badges in `the_help_screen_has_no_driver_heading_and_no_injection_legend_when_off`.

    F11: rewrite the comments in help.rs that explain a popup size or a legend by a feature that is gone: say what the size and the glyph-plus-text rule do now. Move the paragraph about `m` from the doc of `the_g_config_scope_switch_is_documented` to `the_m_sub_view_switch_is_documented`. Use US spelling throughout the file.

    F12: the dashboard's `d` row reads `Remove project from the list (its files stay)`; update the test that pins the old wording.

    F13: both tests about the Driver rows and the flag use `driver_rows()`, and the one for the flag off also asserts that each row is present with the flag on, so a renamed row cannot pass by being absent from both. Replace the test alias of `line_text` and the remaining joins of spans by hand with `line_text`.
  </action>
  <verify>
    <automated>set -o pipefail; rtk bypass heavy cargo test --lib -- ui::screens::help ui::screens::normal ui::screens::detail ui::glyphs ui::tests 2>&1 | grep -E '^test result: ok\. [1-9]'</automated>
    <automated>test "$(rtk bypass grep -cE '^    \(BADGE_(PAUSED|EXTERNAL_JOB),' src/ui/screens/help.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'colour|Delete project|injection gloss' src/ui/screens/help.rs)" -eq 0   # [HEAD=5 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'fn text_of' src/ui/screens/help.rs)" -eq 0   # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>Each listed key is found in the overlay under its tab; the legend shows only badges `row_badge` can return; the Driver rows are typed once; the end-to-end test of Task 1 still passes with the new rows. Committed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: The inbox shows what was selected or opened, and says what it does not know (F6, F7, F8, F10, F14 to F18)</name>
  <files>src/ui/screens/inbox.rs</files>
  <read_first>
    inbox.rs: `build_plan`, `full_plan`, `expansion_for`, `selected_sub_line`, `scroll_to_item`, `scroll_for`, both `empty_copy` functions, `state_counts`, `stale_fold_text`, `follow`, `toggle_key`, `fold_step`, `render`, `at_section` call; the fixtures `market_group`, `inbox_triage_ctx`, `fleet_with_folds`, `parked_24`, `inbox_fleet_ctx`, `wayland_probes`, `render_with`, `draw_screen`; the tests named below.
    owner_block.rs: `inbox_expansion_lines_mapped`, `item_lines`.
  </read_first>
  <behavior>
    - F6: with Old debt, Stale and Acknowledged open, the plan has one heading line before the first Stale row (`Stale (older than N d)` with the configured days) and one before the first Acknowledged row (`Acknowledged`); the labels inside Old debt are as before; a closed or empty fold has no heading.
    - F7, at 80x24 with a merged row of two files of five checks each with expected and why texts: stepping down through every check, the check's line and all its detail lines are on screen; at the last check the `run ...` line is on screen too. With a block taller than the body, the check's own line stays on screen.
    - F8, at 80 columns with one readable project without work and one still loading, one unreadable, or both: for each lane filter the text contains `so far` and the counts of loading and unreadable projects, none of it cut. With every project read, the text is as before.
    - F10, at 100x14 with more rows than fit and the cursor on the fold line: opening a fold puts its heading or first row on screen; the cursor stays on the fold line; closing it keeps a valid offset.
    - F15: on a row with a live session, `v` starts nothing new and the recorded launch carries that session.
  </behavior>
  <action>
    Write the tests for F6, F7, F8 and F10 first and see each fail.

    F6: in `build_plan` push a `BodyItem::Sub` whenever the fold of the row changes to Stale or Acknowledged, with the texts above, and reset the remembered Old debt label at each change of fold. Pass the configured number of days in. Take the Stale wording from the text the fold line uses, so the two cannot differ. `the_fold_line_walks_and_opens_old_debt_and_acknowledged` finds a line by the word Acknowledged and now meets the heading first; make it look for the fold line or the row it means.

    F7: in `scroll_to_item` treat the stop as a block. It starts at the stop's line and ends at the line before the next stop of the map, or, for the last stop, at the last expansion line of the row in the plan, so the `run ...` line belongs to it. Move the offset the least amount that shows the end of the block, then cap it at the stop's own line, then clamp to the plan as today.

    F8: when at least one project is loaded and others are loading or unreadable, build the text in this order: the lane's sentence, ` so far`, then ` · N loading` and ` · N unreadable` for each count above zero, and the hint about the key last, so that a narrow screen can only cut the hint. Split the lane sentence from its key hint in `LaneFilter::empty_copy` for this. Leave the texts for no projects, nothing loaded yet and nothing readable as they are. Update the lane case in `empty_and_loading_states`, which removes one digest.

    F10: in `toggle_key`, after a fold was opened, take the rows and the plan anew, find the first row of that fold and the heading directly above it, and set the view offset to that line, clamped so the body stays filled. Leave the cursor on the fold line and the closing path unchanged. Check that `render` keeps this offset while the cursor is on the fold line.

    F14: the doc of `toggle_key` says that Space toggles a row or a fold and Enter reaches it only on the fold line. Correct the other comments that let Enter list a row's items. Move the sentence that counts the synthetic projects to `inbox_fleet_ctx`, the function it describes, and check the number.

    F15: rename `a_live_session_is_focused_not_launched` after what it proves, that the plan carries the live session. Drop the recorder that is never read and its assertion; press `v` through the key handler and check the `live_session` of the first entry of `owner_actions::take_run_launches()`. Keep what 261224-09g adapted there.

    F16: delete the two discarded bindings in `the_inbox_item_highlight_changes_no_text` and `the_selected_item_stays_in_view` with the code that only feeds them, and the comparison of a character with itself in `sc2_legible_at_100x30`; where a test loses its point by this, assert what its name says. The comment in `a_same_phase_pair_is_one_row` names Space, the one in `a_frame_clears_a_menu_whose_row_vanished_for_good` names the key the test presses.

    F17: one helper that takes the key code and an optional sub-stop and returns the outcome serves both `row_keys_on_an_item_act_on_the_parent` and `row_keys_on_a_file_line_act_on_the_parent`; both use `wayland_probes()` and run the same list of keys, including `x`. Build `render_with` on `draw_screen`. Replace test terminals built inline only in tests you change anyway.

    F18: `right_and_left_expand_and_collapse_rows_and_step_folds` asserts the fold under the sub-cursor after each step, the second fold after Right and the first after Left, on a fixture with at least two folds. `the_scroll_keeps_the_cursor_and_its_section_title_in_view` also asserts that the section title is visible when the height is at least 2, and runs from a non-zero starting offset too.
  </action>
  <verify>
    <automated>set -o pipefail; rtk bypass heavy cargo test --lib -- ui::screens::inbox ui::screens::owner ui::screens::help ui::screens::render_escape_guard 2>&1 | grep -E '^test result: ok\. [1-9]'</automated>
    <automated>test "$(rtk bypass grep -cE 'let _ = (item_y|first);' src/ui/screens/inbox.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c '_plan) = recorder' src/ui/screens/inbox.rs)" -eq 0   # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'on_path: vec' src/ui/screens/inbox.rs)" -eq 1   # [HEAD=3 EXPECT==1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cF 'and `Enter` off a check line' src/ui/screens/inbox.rs)" -eq 0   # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>All behaviors above are covered by tests that failed before the fix (for F6, F7, F8, F10) or can fail now (F15, F16, F18); the inbox still computes its rows once per frame. Committed.</done>
</task>

</tasks>

<threat_model>
ASVS level 1, block on high. The change draws text and handles keys; it adds no input, no process, no file access and no network access.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files to terminal | check names, file paths and scope labels from registered projects are drawn in the inbox |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhq-01 | Tampering | control characters from project text in `build_plan` headings and expansion lines | medium | mitigate | the new headings are authored text plus a number; existing project text keeps going through `shown`; `render_escape_guard` tests run in Tasks 1 and 3 |
| T-jhq-02 | Spoofing | a partly read fleet that reads as "no work" | medium | mitigate | F8: loading and unreadable counts stand before anything that can be cut, tested for every lane filter |
| T-jhq-03 | Denial of service | arithmetic on a tiny or zero-sized terminal in the wrapping, paging and scrolling code | low | mitigate | saturating arithmetic, a lower bound for the text width, a page of at least one row; tests at 50x10 and with a visible height of 0 |
| T-jhq-04 | Repudiation | the help promises a key or badge the app does not have | low | mitigate | each row is confirmed against its key arm; the legend test goes through `row_badge` |
| T-jhq-SC | Tampering | crate installs | high | accept | no dependency is added; `--locked` fails on any change of the lock file |
</threat_model>

<verification>
1. `rtk bypass heavy cargo clippy --locked --all-targets -- -D warnings` exits 0.
2. `cargo fmt --check` exits 0.
3. The test commands of the three tasks pass, each with more than 0 tests.
4. `git diff --name-only` against the branch base lists only the three files of `files_modified`.
5. `git status --short` shows nothing but the SUMMARY.
</verification>

<success_criteria>
- F1 to F8 and F10 to F18 are fixed, or reported in the SUMMARY as no longer present; F9 is named there as covered by 261224-09a.
- Every help row can be read whole at 80x24 by paging, and every key the detail tabs bind is found in the overlay.
- The inbox scrolls to an opened fold, keeps a selected check's details on screen, titles the Stale and Acknowledged rows, and never claims an empty fleet it has not read.
- The needs-a-human rule and all key bindings are unchanged.
</success_criteria>

<output>
Create `261224-jhq-SUMMARY.md` beside this plan, with `status: complete` in its frontmatter. List per finding what changed, the failing assertion seen before the fix, and every changed expectation of an existing test. Do not commit the SUMMARY; the coordinator does.
</output>
