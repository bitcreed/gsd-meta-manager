---
quick_id: 261224-jhs
mode: quick-batch
phase: quick-261224-jhs
plan: 01
type: execute
wave: 3
depends_on: ["261224-jhr"]
files_modified:
  - src/ui/screens/owner_settle.rs
  - src/ui/screens/settle_pending.rs
  - src/ui/screens/settle_popup.rs
  - src/ui/screens/preferences.rs
  - src/ui/screens/render_escape_guard.rs
  - docs/CONFIGURATION.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a settle instruction names every check it covers by number, however many there are, and never one of another lane."
    - "F4: a settled check that comes back as an issue or as blocked gets no green check mark, and its badge goes."
    - "F5: at 80 columns the end of the typed reason and the caret are on screen in every settle prompt, also at the 200-character limit."
    - "F6: after Up or Down in the Move step, Enter takes the highlighted phase."
    - "F2, F3: the Preferences screen shows the live keys with their values and says what the GSD template does to existing projects."
    - "F3: the preferences table in docs/CONFIGURATION.md has the same keys."
    - "F12: the probe renders the Move step with a typed number in it."
    - "F9 to F11, F13: the guard file describes the code as it is, and no adjudication reason is exempt from the verdict-word rule."
  artifacts:
    - path: src/ui/screens/owner_settle.rs
      provides: "The check numbers as ranges"
      contains: "tests 1-21 in 24-UAT.md"
    - path: src/ui/screens/settle_pending.rs
      provides: "The look into the other open lanes before a settle counts as done"
      contains: "Lane::Blocked"
    - path: src/ui/screens/settle_popup.rs
      provides: "One input row for the phase step and the reason field, whose key hint yields to the text"
      contains: "[Enter] [Esc]"
    - path: src/ui/screens/preferences.rs
      provides: "The live preferences and the corrected template text"
      contains: "owner_fold_days"
  key_links:
    - from: src/ui/screens/settle_pending.rs
      to: src/state_reader/owner_items/mod.rs
      via: "refresh compares the settled (id, name) pairs with the groups of the Test, Decide, Fix and Blocked lanes"
    - from: src/ui/screens/preferences.rs
      to: src/config.rs
      via: "render reads mouse, owner_stale_days, owner_fold_days and driver_open_pr of ctx.config.preferences"
    - from: src/ui/screens/render_escape_guard.rs
      to: src/ui/screens/normal.rs
      via: "the verdict-word test reads NormalScreen's adjudication reason without an exemption"
---

<objective>
Fix the verified review findings on the settle flow, the Preferences screen and the render guard (review findings set 32): 7 Minor and 6 Nits. An earlier item covers one Minor in full.

Purpose: a settle records exactly the checks the owner chose and never claims a success that did not happen; Preferences tells which settings are live.
Output: numbered ranges in the instruction, an honest check mark, readable input at 80 columns, a true Preferences screen, and a render guard whose docs match its code.

The findings, by the names used below:

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | `all N open tests in FILE` also covers open tests of the other lanes | 1 |
| F2 | Minor | Preferences says existing projects ignore the GSD template | 2 |
| F3 | Minor | Preferences says there are no manager preferences | 2 |
| F4 | Minor | a green check although the check only moved to another lane | 1 |
| F5 | Minor | the reason field shows nothing of what is typed at 80 columns | 1 |
| F6 | Minor | Up and Down move the highlight while a typed number wins | 1 |
| F7 | Minor | chords type their letter into the reason field and other prompts | none, see `<sibling_items>` |
| F8 | Nit | the `gone` closure repeats `at_yes` | 1 |
| F9 | Nit | module docs of the guard keep superseded wording and describe removed fixtures | 3 |
| F10 | Nit | a one-word fix is carried as an exemption table | 3 |
| F11 | Nit | three doc comments are attached to the wrong item | 3 |
| F12 | Nit | the "typed entry" probe state types nothing | 3 |
| F13 | Nit | a failure message points to the wrong lines of enqueue.rs | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/ui/screens/preferences.rs

Read by function name, with grep and a line range: `owner_settle.rs` (2,300 lines), `settle_pending.rs` (1,300), `settle_popup.rs` (2,900), `render_escape_guard.rs` (5,000). In the last one the module doc is worth a full read for Task 3 only.

<sibling_items>
Merged before this plan runs. Line numbers have moved; find every place by its name.
- `261224-09b` fixes F7 in full: `edit_text` in `src/ui/screens/text_prompt.rs` is the one rule for editing keys, used by both settle fields, Add, Create, enqueue and the driver answer. A character with only Ctrl or only Alt types nothing, Ctrl+Alt (AltGr) types. Confirm that no prompt of these files still has its own arm for a typed character, name it in the SUMMARY, and build no second helper. It also adds error states to the guard's fixtures.
- `261224-09a` and `261224-09g` change the readers of entry parts and the target lookup in `owner_settle.rs`. `261224-09f` adds `PendingSettles::forget`. None of them touches the code of F1, F4 or F8.
- `261224-jho` gives Preferences a status line below its frame, changes its adjudication and its fixture, and extends the test of `g`. Keep all of that. The two sections of text and their assertions are left to this plan.
- `261224-jhi` edits other rows and paragraphs of docs/CONFIGURATION.md and removes the unused concurrency field from `Preferences`.
- `261224-jhn` removes two fields from a `ProjectState` literal in the guard.
- `261224-jhr` (dependency) rewrites the reason in `adjudicate_screen!(NormalScreen, …)` and the comment at the status branch of the dashboard footer: no producer counts, no quoted messages, no verdict word. That is the normal.rs half of F10. It leaves the exemption table to this plan. It also adds dashboard and one-off states to the fixtures.
</sibling_items>

<planner_findings>
Checked at 73942a76.

1. F1: `target_text` is used by the instruction and by the Target row of the popup, which `one_row` cuts to its width. So a long list costs rows only in the full view.
2. F1: several tests pin `tests 2, 3 in 01-UAT.md`. Longer runs are pinned in `phase_targets_list_files_in_part_order` (`1, 2, 3, 4, 5, 6`), in one prompt test of owner_settle.rs and in `MOVE_PROMPT` of settle_popup.rs (`1, 2, 3, 4, 5, 6, 7`).
3. F1: `the_compact_popup_fits_80x24_for_every_outcome_and_scope` also asserts that the full view does NOT fit at 80x24. The shorter list may save one row there; the views have 21 to 25 rows against 19.
4. F4: item ids hold the file and the test number, so a check keeps its id and name when its result changes. `place` in rules.rs puts `issue` into the Fix lane and `blocked` into the Blocked lane.
5. F5: the hint of the phase step is 41 cells. Reserving 20 cells at all times would remove `[j/k] pick` there at 80 columns, although a phase number has 16 characters at most.
6. F5: at the limit the hint is 10 cells longer, so at 80 columns the notice about the limit cannot stay in that row beside a readable text.
7. F3: `App` rereads a changed config file while it runs, so the other three keys need no restart. `mouse` is read once at the start.
8. F9: other files refer to `LIMIT 4` and to the per-family table in the doc of `the_screen_renders_identity_escaped`. The census in `src/ui/mod.rs` pins 3 executable calls of the escape function in the guard file; comments do not count.
9. F10: with a clean reason the test only prints that the exemption is stale, so nothing is red before Task 3.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F1: a range starts at three numbers in a row; `2, 3` stays as it is. Only a number that is written the way it counts (`7`, not `07` or `7a`) can be part of a range. The order of the row is kept.
- F5: the hint yields to the text instead of to a fixed reserve: it stays as long as the text, up to 20 cells of it, fits beside it (planner finding 5).
- F5: the notice about the 200 characters gets a row of its own below the input, where the error stands (planner finding 6).
- F6: without candidates Up and Down keep the typed number, since there is no list to take over.
- F3: the screen names the four keys of the review with their values. Hooks and `gsd_integration` are named without a value, because a hook command can hold a secret.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree under `.claude/worktrees/`. First confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; stop if you are in the main checkout or on master.
- This repository is public. In code, comments, test names, commits and the SUMMARY use no private paths or projects. Call the source "review findings". US spelling.
- Check each finding against the current code first. If it is gone, skip it and say why in the SUMMARY.
- Tasks 1 and 2: write the tests first, run them, see them fail, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` in the background. A timeout is not a pass. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects.
- What is drawn from project files or input goes through `shown` or `crate::text::render_for_terminal` before it is measured or cut.
- A comment says what holds now and why; no task, phase or finding numbers in new or rewritten ones. Before you remove a text, search `src` and `tests` for it: some guards read source files.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, `ROADMAP.md` or `BATCH.json`. No push, tag, version change or release. Never stash, reset or commit what is not yours. Never use pkill or killall. Invoke no GSD command.
- If a permission is refused, do not look for a way around it; stop and report.
</executor_constraints>
</context>

<!-- planner-discipline-allow: LIST_MAX_NUMBERS -->
<!-- planner-discipline-allow: REASON_VERDICT_EXEMPTIONS -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: The settle flow names, shows and reports the right thing (F1, F4, F5, F6, F8)</name>
  <files>src/ui/screens/owner_settle.rs, src/ui/screens/settle_pending.rs, src/ui/screens/settle_popup.rs</files>
  <precondition>`rtk bypass grep -c 'fn edit_text' src/ui/screens/text_prompt.rs` prints 1 (item 261224-09b is merged). If not, stop and report it.</precondition>
  <behavior>
    owner_settle.rs:
    - F1 (the tracer, from the digest to the instruction): the test for 20 and 21 numbers expects `tests 1-20 in 24-UAT.md` and `tests 1-21 in 24-UAT.md`. A new test has a file with 22 checks, number 13 in the Blocked lane: the test row gives `tests 1-12, 14-22 in 24-UAT.md`, and the prompt holds the same words.
    - F1: `2, 3` stays `tests 2, 3`; `1, 2, 3, 5, 7a, 8, 9, 10` gives `tests 1-3, 5, 7a, 8-10`; `07, 08, 09` stays a list; one check stays `test 4`.
    settle_pending.rs, on a copy of `uat-pending` with both checks settled:
    - F4 `a_check_that_moved_to_another_lane_claims_nothing`: one check is recorded as skipped and the other as `result: issue`; after the refresh no entry is left and the frame has no check mark. The same with `result: blocked`. Fails today.
    - F4: with both checks recorded as skipped the done line still comes, as the existing tests say.
    settle_popup.rs, through the keys, drawn at 80x24:
    - F5: `x`, `p`, then a reason of 60 characters, and `x`, `m`, Enter, then the same: the input row ends its text with the last 15 typed characters and the caret. With 200 characters too, and then a row below says that 200 characters are the limit. Fails today.
    - F5: with nothing typed the phase step shows `[j/k] pick  [Enter] next  [Esc] cancel` at 80 columns. At 100 columns `w` with a short reason looks as before.
    - F6, on `heuristic-labels`: `x`, `m`, `7`, Down: the `7` is gone, and Enter, Enter, `y` launch a Move to the phase that was highlighted. Up does the same after a refused entry, whose error row goes too. With an empty list Down keeps the typed number. Fails today.
  </behavior>
  <action>
F1: a private function in owner_settle.rs turns the numbers of one file into the list, by the rule in `<decisions>`, with an ASCII hyphen in a range. `target_text` always uses it. Remove `LIST_MAX_NUMBERS` with its doc. Update the pinned lists of planner finding 2 and the doc of `target_text`, which says that every number is named and why: the file can hold open checks of other lanes.

F4: let the lookup behind `still_listed` take the lanes to look in, so that alias facts, scope, workstream, phase and the `(id, name)` pairs are compared in one place. In `refresh`, when a `Recorded` entry is not listed in its own lane but one of its checks is in the Test, Decide, Fix or Blocked lane, drop the entry without the done line and report a change. The Deferred lane is not asked, since a recorded follow-up can be there. Say this in the docs of `refresh` and of the module's stage list.

F5: one function in settle_popup.rs builds the input row of `SettlePhaseScreen` and `SettleReasonScreen` from the prompt, the typed text, the hint and the width. It tries the full hint, then `   [Enter] [Esc]`, then none, and takes the first that leaves room for the caret and for the escaped text or 20 cells of it, whichever is less. The text gets all cells that are left, through `tail_cells`. The hint of the reason field no longer changes at the limit. At the limit a muted note row names `REASON_MAX_CHARS`; it uses the rows that the error uses now.

F6: in the Down and Up arms, when there are candidates, clear the typed text and the error before the step. Adapt the doc of `SettlePhaseScreen`: a typed number overrides the pick until Up or Down is pressed.

F8: delete `gone` in `settle_recheck` and use `at_yes` in its place.

Commits: `fix(settle)` for F1, for F4, and for F5 with F6; `refactor(settle)` for F8.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::owner_settle ui::screens::settle ui::screens::inbox ui::screens::owner_block ui::screens::render_escape_guard ui::glyphs</automated>
    <automated>heavy cargo test --test owner_settle_guard --test owner_settle_oracle</automated>
    <automated>test "$(rtk bypass grep -c 'LIST_MAX_NUMBERS' src/ui/screens/owner_settle.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'map_err(gone)' src/ui/screens/owner_settle.rs)" -eq 0   # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'Lane::Blocked' src/ui/screens/settle_pending.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'saturating_sub(Span::raw(hint' src/ui/screens/settle_popup.rs)" -le 1   # [HEAD=2 EXPECT<=1 @73942a76]</automated>
  </verify>
  <done>The tests marked as failing were seen failing first. The instruction names every chosen check, a moved check draws no check mark, and both settle prompts are readable at 80 columns.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Preferences says what is in effect (F2, F3)</name>
  <files>src/ui/screens/preferences.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - `the_live_preferences_are_shown_with_their_values`, at 80x24: with the default config the frame has `mouse` with `true`, `owner.stale_days` with `30`, `owner.fold_days` with `90` and `driver.open_pr` with `false`. With `false`, 45, 200 and `true` in the config it has these. Every line fits the frame, and the key hint of the screen is visible. Fails today.
    - `render_labels_both_scopes_and_offers_no_dead_rows`: the assertions on `NEW projects only` and `(none:` give way to `Seeds new projects` and `leave unset`. The retired names and `j/k select` still do not occur.
    - `no_key_edits_or_writes_a_preference` and `old_preference_keys_still_load_from_a_config_file` pass unchanged.
  </behavior>
  <action>
F3: under `File:` draw one row per key, name and value in two columns, from `ctx.config.preferences`: the `mouse` field and the three methods for the others. The values read like the JSON the user writes: `true`, `false`, a number. The `mouse` row adds `applies at the next start`. One row below says: `Edit them in the file above; hooks and gsd_integration are set there too.` No key of the screen changes. Enlarge the buffer of the test helper `rendered` if the rows need it.

F2: the text of the template section becomes `Seeds new projects; existing ones inherit the model and gate keys they leave unset.  g = open editor`, on two rows that fit 80 columns.

Module doc: rewrite the point on the manager preferences. It says that the live keys are shown and edited in the file only, and that the keys of older configs that select nothing still load and are left out here. Drop the history of the removed steppers. The point on the template is right; keep it.

docs/CONFIGURATION.md, table under `preferences`: add rows for `owner.stale_days` (integer, 30: days after which the inbox marks an owner item as stale), `owner.fold_days` (integer, 90: days after which an entry is folded into the `Stale` line, and still counted) and `driver.open_pr` (boolean, false: whether the push at the end of a driver run may open a pull request). Take the limits from the doc comments in config.rs and from the pull request step in `src/launcher/push.rs`: both numbers are clamped to 1 to 3650, and only a JSON `true` turns the last one on. Leave the other rows alone.

Commit: `fix(preferences)` for both, with the docs.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::preferences ui::screens::render_escape_guard ui::glyphs config::</automated>
    <automated>test "$(rtk bypass grep -cE 'NEW projects only|\(none:' src/ui/screens/preferences.rs)" -eq 0   # [HEAD=4 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'owner_fold_days' src/ui/screens/preferences.rs)" -ge 1   # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE '^\| `(owner\.stale_days|owner\.fold_days|driver\.open_pr)` \|' docs/CONFIGURATION.md)" -ge 3   # [HEAD=0 EXPECT>=3 @73942a76]</automated>
  </verify>
  <done>A user who opens `G` sees which keys count and their values, and is warned that a change of the template reaches existing projects. The docs list the same keys.</done>
</task>

<task type="auto">
  <name>Task 3: The render guard describes the code as it is (F9, F10, F11, F12, F13)</name>
  <files>src/ui/screens/render_escape_guard.rs, src/ui/screens/settle_popup.rs</files>
  <precondition>`rtk bypass grep -c 'No project matches' src/ui/screens/normal.rs` prints at least 1 (item 261224-jhr is merged). If not, stop and report it.</precondition>
  <action>
F12: the state `typed entry over the detail view` of `SettlePhaseScreen` types the fixed number `12a`, and `TEXT_ENTRY_STATES` gets this state. See `every_text_entry_screen_says_so` fail first by adding the row before the fixture is changed. The comment says that the field takes digits, letters and dots only, so nothing hostile can be typed, and that the state is there for the drawn entry. In settle_popup.rs correct the end of the adjudication reason of that screen: the identity is in the candidate names and in the target, one state has a typed number, one a refused entry. The verdict-word test applies to it.

F10: remove `REASON_VERDICT_EXEMPTIONS` with its doc, and in `every_adjudication_reason_is_non_empty_and_names_values_not_verdicts` the match over it. What stays is the assertion that no reason holds a verdict word. If it fails for `NormalScreen`, replace the clause in normal.rs that holds the word: the cell beside the lookup of `row_badge` goes through `render_for_terminal`. That is the only edit allowed there, and the SUMMARY names it.

F9, comments only:
- Module doc: what the module checks, the three mechanisms with their jobs, why the probe looks at cells and not at source text, and limits 1 to 6 with the same numbers, each as it holds today with its direction. Out go the quoted earlier wordings, the dates and task numbers, the paragraph on the injection and dry-run fixtures, the paragraph on what would force a type, and the story of the planted screen with its quoted panic. For limit 1 check which overlays no state builds now; at 73942a76 that is the dropdown of the Defaults tab.
- The same for the docs of `FixtureRow` and `screen_implementors_from_source`, for the section of `the_screen_renders_identity_escaped` that corrects an earlier claim (keep its table and what follows from it), and for the comments that report what limit 1 used to say.
- `status_message_like_app_builds_it`: the untrusted value stands inside a sentence, any screen can set the message, so there is no field to give a type. No count of sites, and no claim that a message of this wording is built. The fixture text stays.

F11: move the doc of `screen_implementors_from_source` above that function, the doc of `hostile_project_state` above that function, and the comment on the slug input above the `SlugInputScreen` arm.

F13: in `an_input_echo_screen_escapes_a_hostile_value_and_leaves_a_clean_one_alone` the message and the doc say `the footer of EnqueueScreen::render` where they name a line range or a line of enqueue.rs. The quoted panic text in the doc stays as recorded.

No assertion becomes weaker, and no fixture state goes. Afterwards look through the file for references to text that is gone, and check that `LIMIT 4` in `src/ui/screens/mod.rs` still finds its content.

Commits: `test(ui)` for F12 with F10, `docs(ui)` for F9, F11 and F13.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::render_escape_guard ui::screens::settle_popup ui::tests ui::glyphs</automated>
    <automated>test "$(rtk bypass grep -c 'REASON_VERDICT_EXEMPTIONS' src/ui/screens/render_escape_guard.rs)" -eq 0   # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -cE 'REWRITTEN|CORRECTED|NARROWED|used to (say|read|carry)' src/ui/screens/render_escape_guard.rs)" -eq 0   # [HEAD=14 EXPECT==0 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c '^//!' src/ui/screens/render_escape_guard.rs)" -le 170   # [HEAD=316 EXPECT<=170 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c '"typed entry over the detail view"' src/ui/screens/render_escape_guard.rs)" -ge 2   # [HEAD=1 EXPECT>=2 @73942a76]</automated>
    <automated>test "$(rtk bypass grep -c 'enqueue\.rs:126-133' src/ui/screens/render_escape_guard.rs)" -le 1   # only the recorded panic [HEAD=3 EXPECT<=1 @73942a76]</automated>
  </verify>
  <done>Every doc in the guard stands above its item and is true today, the verdict-word rule has no exemption, and the Move step is probed with a typed number.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files to instruction | check numbers and file names from `.planning/` go into the prompt of a launched session |
| project files to screen | the digest decides whether a settle is shown as done |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhs-01 | T | `target_text`: an instruction that covers checks the owner did not choose | medium | mitigate | every number is named, with a test where a blocked check sits in the gap (Task 1) |
| T-jhs-02 | T | check numbers in the instruction | medium | mitigate | they still come through `clean`; only a canonical whole number can become a range (Task 1) |
| T-jhs-03 | R | a green check for a check that is still open | medium | mitigate | the other open lanes are asked before an entry becomes done (Task 1) |
| T-jhs-04 | S | typed text and target in the shared input row | medium | mitigate | `shown` before measuring and cutting; the guard probes both screens (Tasks 1 and 3) |
| T-jhs-05 | I | a hook command on the Preferences screen | low | mitigate | hooks are named without their value (Task 2) |
| T-jhs-06 | T | a guard that gets weaker while its docs are cut | medium | mitigate | Task 3 removes no assertion and no state; the census and the non-vacuity controls run |
| T-jhs-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
3. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed.
</verification>

<success_criteria>
- F1 to F6 and F8 to F13 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. F7 is confirmed as fixed by `261224-09b`.
- A settle of up to two checks, and every settle prompt at 100 columns or more with a short text, look as before.
- The render guard checks at least what it checked before.
</success_criteria>

<output>
Create `261224-jhs-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it.
</output>
