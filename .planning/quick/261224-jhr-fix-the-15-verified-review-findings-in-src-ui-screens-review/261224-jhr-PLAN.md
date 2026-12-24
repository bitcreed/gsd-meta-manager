---
quick_id: 261224-jhr
mode: quick-batch
phase: quick-261224-jhr
plan: 01
type: execute
wave: 2
depends_on: ["261224-jhq"]
files_modified:
  - src/ui/screens/normal.rs
  - src/ui/screens/oneoff.rs
  - src/ui/screens/oneoff_viewer.rs
  - src/ui/screens/help.rs
  - src/ui/screens/render_escape_guard.rs
  - src/ui/screens/delete_confirm.rs
  - src/ui/screens/driver_confirm.rs
  - src/ui/screens/detail.rs
  - src/state_reader/mod.rs
  - docs/GETTING-STARTED.md
autonomous: true
requirements: [F1, F2, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: the phase label and the stage letters of a dashboard row are about the same phase, also when STATE.md is ahead of the disk."
    - "F2: every stage state has its own text in the Status column, readable without color, and the help names the letters."
    - "F4, F5: Esc in the search and on the dashboard clears the filter and leaves the cursor on the selected project."
    - "F5: a kept filter is named in the footer, and an empty result says so."
    - "F6: at 80 and at 100 columns the drawn footer shows the sort indicator, `[?]help` and `[q]uit`."
    - "F12: the footer counts have the colors of the rows they count, and add up to the total."
    - "F7, F9: the selected todo or run is on screen at any list length, together with the key hint."
    - "F8: the end of what is being typed is always on screen, and the confirm popup can show the whole task."
    - "F10: every line of a run's summary and of the merge question can be reached, and the keys stay visible."
    - "F14: a run whose state could not be read is never called not running."
  artifacts:
    - path: src/ui/screens/normal.rs
      provides: "Stage letters with their own text, the filter indicator, the empty result, and a footer that gives its left side the width first"
      contains: "No project matches"
    - path: src/ui/screens/oneoff.rs
      provides: "The windowed picker and run list, the scrolled body above fixed key hints, and the one judgment for x, X and z"
      contains: "tail_cells"
    - path: src/ui/screens/oneoff_viewer.rs
      provides: "The composer that shows the end of the message"
      contains: "tail_cells"
    - path: src/ui/screens/help.rs
      provides: "The row for the stage letters, and the Esc and merge wording"
      contains: "D R P E V"
  key_links:
    - from: src/ui/screens/normal.rs
      to: src/state_reader/mod.rs
      via: "the status cell reads disk_status_for of active_phase_id, with current_phase_status as the fallback"
    - from: src/ui/screens/oneoff_viewer.rs
      to: src/ui/screens/oneoff.rs
      via: "x, X and z take their question or refusal from the same CutKey method"
    - from: src/ui/screens/oneoff.rs
      to: src/ui/screens/confirm_popup.rs
      via: "wrapped_rows sizes the head and hint rows and clamps the scroll offset"
    - from: src/ui/screens/normal.rs
      to: src/ui/screens/mod.rs
      via: "the tests build their context with screens::tests::ctx_with_aliases"
---

<objective>
Fix the verified review findings in src/ui/screens (review findings set 30): 9 Minor and 5 Nits here; one more Minor is already fixed.

Purpose: a dashboard row must be about one phase and readable without color, a kept filter and sort order must be visible, and the one-off popups must show what is selected, typed or asked.
Output: a corrected Status cell and footer on the dashboard, and one-off popups that window, scroll and keep their key hints.

The findings, by the names used below:

| Name | Severity | Finding | Task |
|---|---|---|---|
| F1 | Minor | one phase's label beside another phase's stage letters when STATE.md leads the disk | 1 |
| F2 | Minor | the stage letters carry their state by color alone and are explained nowhere | 1 |
| F3 | Minor | all-stalled agents drawn cyan behind a worktree-phase tag | none, see `<sibling_items>` |
| F4 | Minor | Esc from the search throws away the selected project | 1 |
| F5 | Minor | a kept filter has no indicator and no empty state, and Esc does not clear it | 1 |
| F6 | Minor | below about 115 columns the footer clips the sort indicator, at 80 also the counts | 1 |
| F7 | Minor | the todo picker is not windowed | 2 |
| F8 | Minor | a typed task over 200 characters is edited blind; the viewer's composer runs off the line | 2 |
| F9 | Minor | the run list counts one row per run, but rows wrap | 2 |
| F10 | Minor | a run's summary and the merge question are clipped, with no way to scroll | 2 |
| F11 | Nit | the badge and status-message comments describe code that is gone | 3 |
| F12 | Nit | the footer counts use other colors than the rows, and unknown projects are dropped | 1 |
| F13 | Nit | the full `AppContext` fixture is written out again per module | 3 |
| F14 | Nit | x, X and z say `is not running` when the state could not be determined | 2 |
| F15 | Nit | the resume hint names `master` although the checkout's branch is merged | 2 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/ui/screens/normal.rs
@src/ui/screens/oneoff.rs
@src/ui/screens/oneoff_viewer.rs

Read by function name, not whole: src/ui/screens/help.rs, src/ui/screens/render_escape_guard.rs (the fixtures of `NormalScreen` and `OneoffScreen`), src/ui/screens/detail.rs (`fit_cells`, `test_ctx`), src/state_reader/mod.rs.

<sibling_items>
Merged before this plan runs; build on their outcome and do not redo it:
- 261223-oaf fixed F3: `agent_summary_line` looks for the word in the whole form, with the test `stalled_agents_are_yellow_whatever_follows_the_count`. Confirm both exist; if so, F3 is done.
- 261223-oai: the picker says how many older todos are not listed, and the run summary has a branch note.
- 261224-09b: an error replaces the dashboard footer first; the search and the task input go through the shared text editing (Ctrl+U, Ctrl+W), with a help row.
- 261224-09f: removes `AppContext::detail_scroll_offset` and touches the test fixtures.
- 261224-09g: the viewer's live view and footer wrap (inputs stay one row there; F8 is about that row), and `merge_prompt` builds the merge question for the list and the viewer.
- 261224-jhh: line lifetimes of status messages, and some one-off test fixtures become crate-visible.
- 261224-jhn: edits src/state_reader/mod.rs elsewhere. 261224-jhf: edits docs/GETTING-STARTED.md elsewhere. 261224-jho: two comments in delete_confirm.rs.

In this batch:
- 261224-jhq is merged first. In help.rs, `help_lines` then returns the authored rows unwrapped and one separate step wraps them to the popup, so write each row as one line. It also adds rows for the detail tabs, takes two badges out of the legend, and extends the last paragraph of `alias_badge`'s doc to the external-job arm.
- 261224-jhs owns the docs of render_escape_guard.rs and the list of exempted words there, and may also rewrite the adjudication text of `NormalScreen` and the status-footer comment. It shares files with this plan, so the two never run at the same time. If its text is already there, check it against F11 and change only what is wrong. Leave the exemption list alone.
</sibling_items>

<planner_findings>
- `ProjectState::current_phase_status` is always the first unfinished phase on disk. The label uses STATE.md's name or `active_phase_id()`, the larger of the two. `tests/state_reader_test.rs` pins the field, so it stays.
- `workstream_lines` draws the same letters and already uses the phase it names.
- `compact_pipeline` must keep exactly `STATUS_COLUMN_MIN_CELLS` (13) cells: `D  R  P  E  V`. The middle dot U+00B7 has an ambiguous width in some terminals; the registry's `glyphs::BULLET_OPERATOR` is the width-safe one.
- `recompute_filtered_aliases` keeps the selected alias selected if it is still listed. The Esc arm of `handle_search_key` overrides that afterwards; Char and Backspace select the first match on purpose.
- `render_normal_footer` gives its key hints a fixed 65 cells and the summary the rest.
- Projects whose load failed are counted nowhere in `summary_spans`, and `StatusCategory::Unknown` is skipped.
- One-off popup: inner width is 74 at 80 columns and at most 98. A run row is 67 cells plus the headline, the header row is 75, so both wrap at 80 columns. `result_lines` can hold 15 items of 200 characters; the merge question one line per changed path, up to 200.
- `list_lines` is the only windowed body. Its key hint and head rows are assumed to be 5 rows.
- j, k, PageUp and PageDown are free in the summary, the questions and the task confirmation.
</planner_findings>

<decisions>
Inferred by the planner; each can be undone in one commit.
- F1: phases that `disk_status_for` does not know (not on the roadmap, no number) fall back to `current_phase_status`, as today.
- F2: a stage that is reached is a capital, the next one is lower case, later ones are the bullet operator. The review proposed the middle dot; the bullet operator replaces it because the cell has a fixed width. Help says `reached`, not `done`, because a partly executed phase has reached Execute without finishing it.
- F5: `n` in `(k of n)` is the number of registered projects.
- F6: the order of the left side is filter, sort indicator, total, active, blocked, idle, done, unknown, failed, loading. Hints go in this order: `[d]el`, `[c]reate`, `[a]dd`, `[Tab]session`, `[/]search`.
- F10: `y` and Enter work at every scroll position; the hint says when there is more to read.
- F14: a paused or running landing is known, so the unknown state gives way to it.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree under `.claude/worktrees/`. First confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; stop if you are in the main checkout or on master.
- This repository is public. In code, comments, test names, commits and the SUMMARY use no private paths or projects. Call the source "review findings".
- Check each finding against the current code first. If it is gone, skip it and say why in the SUMMARY.
- Tests first where practical: run them, see them fail, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` in the background. A timeout is not a pass. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects.
- What is drawn from project files, messages or input goes through `crate::text::render_for_terminal` before it is measured or cut.
- A comment says what holds now and why; no task, phase or finding numbers.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, `ROADMAP.md` or `BATCH.json`. No push, tag, version change or release. Never stash, reset or commit what is not yours. Never use pkill or killall. Invoke no GSD command.
- If a permission is refused, do not look for a way around it; stop and report.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: The dashboard row, filter and footer tell the truth (F1, F2, F4, F5, F6, F12)</name>
  <files>src/ui/screens/normal.rs, src/state_reader/mod.rs, src/ui/screens/help.rs, src/ui/screens/render_escape_guard.rs, docs/GETTING-STARTED.md</files>
  <precondition>261224-jhq is merged into the base of this worktree: `rtk bypass grep -c title_bottom src/ui/screens/help.rs` prints at least 1. If not, stop and report.</precondition>
  <behavior>
    - F1, end to end through `make_planning` and the real parser: a roadmap with phases 4 to 6, phase 4 only planned, phase 6 discussed, STATE.md `current_phase: 6`. The drawn row reads `P6:` and its Status cell shows the letters of phase 6. A phase that is not on the roadmap still shows the letters of `current_phase_status`.
    - F2: over `ALL_DISK_STATUSES`, all texts differ, each is exactly 13 cells, and the colors are the same as before. NoDirectory has five bullets; Planned is `D  R  P  e` and a bullet; Executed is `D  R  P  E  v`; Complete is `D  R  P  E  V`.
    - F4: select row 2, `/`, Esc: the same alias is selected. Type a character that moves the selection, then Esc: the alias selected at that time stays selected.
    - F5: `/`, text, Enter: the drawn footer starts with `filter: <text> (k of n)`. With no match the table body reads `No project matches <text>` and names Esc. Esc then lists all projects, and the selected alias is unchanged. A filter text with control or invisible characters is drawn escaped, and a long one is cut to 20 cells.
    - F6, on the drawn last row at 80 and at 100 columns, 15 projects, sort by attention, with and without a kept filter: `sort: attention`, `[?]help` and `[q]uit` are there in full. At 100 columns without a filter the four counts are there too. At 160 columns all key hints are there in today's order.
    - F12: each count's span has the color that `category_color` gives its rows. With unknown, failed and loading projects in the fleet, the parts add up to the total.
  </behavior>
  <action>
Start with F1 and F2 as one slice, from the project files to the drawn cell, then the footer.

F1: in `render_main`, take the status for the cell from `disk_status_for` with `active_phase_id()`, then `current_phase_status` as the fallback. In src/state_reader/mod.rs, correct the comment in the loop that finds the frontier: the value now is the fallback for the dashboard cell, and the dashboard asks for the phase it names. Keep the field and its behavior.

F2: `compact_pipeline` picks the text of each stage by the rule in `<decisions>`, from the thresholds and `prev_status` it already uses, so text and color cannot disagree. Use the glyph constant, not a literal. Update its doc comment: meaning is in the text, color repeats it. Adapt the existing `test_compact_pipeline_*` tests and the helper that finds stages by capital letters. In help.rs add a row `D R P E V`: Discuss, Research, Plan, Execute, Verify; capital = reached, small = next, bullet = later, with the bullet from the constant. Put it under its own heading `Status Column`, listed in `NON_KEY_SECTIONS`, right before the badge legend: rows under the legend's heading wrap at the column of a glyph row, and the letters are no keys. Check the drawn row at 80 columns.

F4: in `handle_search_key`, remove the selection block from the Esc arm only.

F5: add an Esc arm to the normal-mode keys that clears a kept filter and calls `recompute_filtered_aliases`; without a filter Esc does nothing, as today. While `filter_text` is not empty and the search is closed, the summary starts with the filter span: escaped, then cut with `fit_cells`. When there are registered projects but no filtered ones, draw the message in the table body, during the search too. Update the dashboard's `/` row in help.rs and the `/` line in docs/GETTING-STARTED.md: Enter keeps the filter, Esc clears it. In render_escape_guard.rs, add two states to the `NormalScreen` fixture, a kept filter and a filter that matches nothing, both with the hostile text and with the search closed, and correct the comment that says the normal footer never looks at the filter.

F6 and F12: reorder `summary_spans` as in `<decisions>`. Keep the text of the sort indicator alone in its span, with the gap in another one. Color the four counts through `category_color`, and add the unknown count in its color and the failed count in red. `render_normal_footer` measures the left side in cells and gives it that width, then drops key hints in the order given until both fit, never `[?]help` or `[q]uit`. If the left side alone is still too wide, leave out whole spans from its end and draw `…` in their place. Correct the comment at the `s` arm: the indicator is in the footer.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::normal ui::screens::help ui::screens::render_escape_guard ui::glyphs state_reader::</automated>
    <automated>heavy cargo test --test state_reader_test</automated>
    <automated>test "$(rtk bypass grep -c 'disk_status_for' src/ui/screens/normal.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'StatusCategory::Unknown => {}' src/ui/screens/normal.rs)" -eq 0   # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'D R P E V' src/ui/screens/help.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <human-check>In a normal terminal of about 100 columns, the Status column with small letters and bullets is easy to read and still lines up.</human-check>
  </verify>
  <done>The behaviors above pass on the drawn rows. Commits: `fix(dashboard): …` for F1, for F2, for F4 with F5, and for F6 with F12.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: One-off popups show what is selected, typed and asked (F7, F8, F9, F10, F14, F15)</name>
  <files>src/ui/screens/oneoff.rs, src/ui/screens/oneoff_viewer.rs, src/ui/screens/help.rs, src/ui/screens/render_escape_guard.rs</files>
  <behavior>
    Drawn at 80x24 and at 100x30, with a test helper that takes the size (the current one is fixed at 120x40):
    - F7: 30 todos with 200-character titles. For every selection the marked row is on screen, each todo takes one row, and the type row and the key hint are visible.
    - F9: 12 and 20 finished runs with long headlines, some with wide characters. For every selection the marked run, the header row and the whole key hint are on screen, one row per run.
    - F10: a report with 5 changed, 5 verified and 5 follow-up items of 80 characters and a failed landing. The key hint is visible at once and names the scroll keys; PageDown reaches the `land failed` line; more PageDown changes nothing, and one `k` then moves up at once. A summary that fits looks as before and has no scroll hint.
    - F10: a merge question with 30 sensitive paths. `y yes` is visible from the start, the last path can be reached, and `y` and `n` do the same as before at any position. A newly opened question or summary starts at the top.
    - F8: with 250 typed characters the input shows the last ones and the cursor, and Backspace changes what is drawn. The confirmation of a 1000-character task can be read to its end by scrolling, with its keys visible. The viewer's composer with 300 characters at 100 columns shows the end of the text and the cursor on one row, also with wide characters and with control characters in the text.
    - F14, in the list and in the viewer: with state Unknown, x, X and z send no command, and the message says the state could not be read. With Unknown and a landing that runs, they ask about the landing. Running, Preparing and finished runs answer as before.
  </behavior>
  <action>
F7 and F9: pass the inner width of the popup to `body` and on to `list_lines`. Give the row helper the width and let it cut the escaped text with `fit_cells`, for todos, runs, the type row and the list's header row. Take the windowing out of `list_lines` into one function that returns the rows around the selection, and use it for both. The rows left for it are the available ones minus the head, error, count and hint rows, each measured with `wrapped_rows`; the fixed number of 5 and the separate cap on the headline's characters go away. The type row counts as the last entry for the selection but is always drawn.

F10: let `body` return the title, the content and the key hint separately. `render` reserves the hint's rows first (`wrapped_rows`), and draws the content above it. Keep one scroll offset on the screen for the summary, the questions and the task confirmation: j, k, Up, Down move by a row, PageUp and PageDown by the visible rows. Clamp it to `wrapped_rows` of the content minus the visible rows, with the sizes of the last render, as the diff popup does with `diff_height`, and store the clamped value so that no key press is lost past the end. Set it to 0 whenever the screen changes to another mode, but not when a mode only updates its fields. If the content is taller than its area, the hint also names `j/k PgUp/PgDn scroll`. The scroll keys must not reach the arms that start, cancel or answer. The diff popup stays as it is.

F8: the task input draws its prompt, `tail_cells` of the escaped buffer for the width that is left, and the cursor. The confirmation draws the escaped task without the 200-character cap; the scroll offset makes it readable. The viewer's composer does the same as the input, and draws its key hint behind the cursor only while both fit. Error lines and the length limits stay.

F14: put the decision for x, X and z into one method of `CutKey` that takes the run id, the `LiveState` and whether a landing runs, and returns either the command with its question or the refusal. Running and Preparing ask about the agent, else a running landing is asked about, else Unknown answers `The state of {id} could not be read; try again or use task stop`, else the refusal of today. Use it in `run_action_key` and in the viewer. The viewer's rule that an open landing stream aims at the landing stays in front of it.

F15: the hint says `M merge checkout's branch first`, in the resume question and in the `T` row of help.rs, with the test copies.

Keep the `OneoffScreen` states in render_escape_guard.rs in step with the new signatures; the input, the confirmation and the question must stay probed with hostile text.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::oneoff ui::screens::help ui::screens::render_escape_guard ui::glyphs</automated>
    <automated>test "$(rtk bypass cat src/ui/screens/oneoff.rs src/ui/screens/help.rs | rtk bypass grep -c 'merge master first')" -eq 0   # [HEAD=5 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'ROW_HEADLINE_CHARS|let fixed =' src/ui/screens/oneoff.rs)" -eq 0   # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'tail_cells' src/ui/screens/oneoff.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'tail_cells' src/ui/screens/oneoff_viewer.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>The behaviors above pass at both sizes. Commits: `fix(oneoff): …` for F7 with F9, for F10, for F8, and for F14 with F15.</done>
</task>

<task type="auto">
  <name>Task 3: Comments that match the code, and one AppContext fixture (F11, F13)</name>
  <files>src/ui/screens/normal.rs, src/ui/screens/delete_confirm.rs, src/ui/screens/driver_confirm.rs, src/ui/screens/detail.rs</files>
  <action>
F11, comments and the adjudication text only, no behavior. First check what 261224-jhs left to do.
- The comment at the status branch of `render_footer` becomes a few lines: the text goes through `render_for_terminal` here because it mixes our own words with values from projects, and any screen can set it. No counts of producers, no line numbers, no quoted messages, no round numbers.
- The reason in `adjudicate_screen!(NormalScreen, …)` says the same in short, and lists the fixture states that exist after Task 1. Its guard test refuses some verdict words as whole words, among them `escaped` and `safe`; describe what the code does instead.
- Badge docs: number the ranks as the list in `alias_badge`'s doc does (driven 3, needs-human 4, paused 7, external job 8, session 9), in the badge constants, the rest of that doc, `row_badge` and the badge tests. Say that every badge has its own shape, without a count, and name the badges that are bold as the code has them. Keep what 261224-jhq wrote about the external-job arm.
- The key check in the comment of the `b` arm lists only keys that the dashboard has now. Read them from `handle_key`.
- Before removing a text, search the tests for it: some guards read source files.

F13: in normal.rs, remove the local copy of `ctx_with_aliases` and use the one in `screens::tests`; compare the two first and set what the tests here need differently at their call sites. In the fixtures of delete_confirm.rs, driver_confirm.rs and detail.rs, write only the fields that matter there and take the rest with struct update syntax from `ctx_with_aliases(&[])`. Keep each fixture's config, config path and event sender. Remove the comments that say the full literal is the convention or that the shared fixture cannot be reached. Add no new constructor.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::normal ui::screens::delete_confirm ui::screens::driver ui::screens::detail ui::screens::render_escape_guard</automated>
    <automated>test "$(cd src/ui/screens && rtk bypass cat normal.rs delete_confirm.rs driver_confirm.rs detail.rs | rtk bypass grep -c 'agents_scan_in_flight: false')" -eq 0   # [HEAD=4 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'five ranks|Driving \{alias\}|Stopping \{alias\}|round 9' src/ui/screens/normal.rs)" -eq 0   # [HEAD=7 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>No comment in normal.rs names a producer count, a line number or a rank that the code does not have, and one full test literal of `AppContext` is left under src/ui/screens. Commits: `docs(ui): …` for F11, `test(ui): …` for F13.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| input and project files to screen | filter text, todo titles, task text, run reports and changed paths may hold control, invisible or wide characters |
| popup to command | y, Enter, x, X and z start, stop or land a run |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhr-01 | T | filter text in the footer and the empty result | medium | mitigate | `render_for_terminal` before `fit_cells`; two hostile states in `render_escape_guard` (Task 1) |
| T-jhr-02 | T | uncapped task text and the tail of the inputs | medium | mitigate | escaped before cutting or wrapping; the input, confirmation and question stay probed (Task 2) |
| T-jhr-03 | R | a merge is confirmed without seeing all sensitive paths | medium | mitigate | every path can be reached, and the hint says when there is more (Task 2) |
| T-jhr-04 | E | a scroll key starts, stops or answers something | medium | mitigate | scroll keys are handled before the action arms, with tests that they send no command (Task 2) |
| T-jhr-05 | R | a run with an unreadable state is reported as not running | medium | mitigate | one judgment for the list and the viewer, with Unknown as its own answer (Task 2) |
| T-jhr-06 | D | wrapping long content on every frame | low | accept | the content is bounded by the existing limits on task text, report items and listed paths |
| T-jhr-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
</verification>

<success_criteria>
- F1, F2 and F4 to F15 are fixed at their cause, or named in the SUMMARY with the reason for a deviation; F3 is confirmed as already fixed.
- At 80x24 no selection, cursor, question or key hint of the one-off popups is off screen without a key that reaches it.
- Wide terminals, short lists and short summaries look as before, except for the stage letters, the order and colors of the footer counts, and the corrected texts.
</success_criteria>

<output>
Create `261224-jhr-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it.
</output>
