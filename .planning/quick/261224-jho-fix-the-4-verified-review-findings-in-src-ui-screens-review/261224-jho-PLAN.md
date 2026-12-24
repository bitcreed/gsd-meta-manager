---
quick_id: 261224-jho
mode: quick-batch
phase: quick-261224-jho
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/ui/screens/add_project.rs
  - src/ui/screens/create_project.rs
  - src/ui/screens/delete_confirm.rs
  - src/ui/screens/preferences.rs
  - src/ui/screens/render_escape_guard.rs
  - src/ui/screens/text_prompt.rs
autonomous: true
requirements: [F1, F2, F3, F4]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: when the folder of a new project exists already, the Create popup says so above its buttons, and nothing about it is left on the dashboard after Cancel."
    - "F1: `g` in Preferences without a project shows its reason on that screen."
    - "F2: Enter on an empty path in Create stays in the field and says why; `.` still means the current folder."
    - "F3: Add and Create draw their empty main area and leave their prompt through the same two functions."
    - "F4: the comments of the remove popup and of the Add screen say what the code does."
  artifacts:
    - path: src/ui/screens/create_project.rs
      provides: "The Confirm phase with the answer whether the folder exists"
      contains: "AtomicBool"
    - path: src/ui/screens/preferences.rs
      provides: "The status line below the settings"
      contains: "RENDERS_ATTACKER_INFLUENCED_IDENTITY"
    - path: src/ui/screens/text_prompt.rs
      provides: "The shared main area, the shared way out, and the drawing of a message"
      contains: "GSD Manager"
  key_links:
    - from: src/ui/screens/create_project.rs
      to: src/ui/screens/confirm_popup.rs
      via: "the second body line of render_confirm_popup, present when the folder exists"
    - from: src/ui/screens/preferences.rs
      to: src/ui/screens/text_prompt.rs
      via: "the same function draws a status message under the prompts and under Preferences"
---

<objective>
Fix the verified review findings on the Create, Add, Remove and Preferences screens (review findings set 24): 3 Minor and 1 Nit. An earlier item covers parts of three of them; this plan closes what is left.

Purpose: a screen shows its own messages while it is open, and a new project never lands in a folder the user did not name.
Output: a Create popup that knows whether its folder exists, a status line in Preferences, less duplicate code in the two prompt screens, and true comments.

The findings, by the names used below:

| Name | Severity | Finding | Left for this plan | Task |
|------|----------|---------|--------------------|------|
| F1 | Minor | messages set while Create or Preferences is open are not shown there | the existing folder, and Preferences | 1 |
| F2 | Minor | an empty path in Create means the current folder of the app | the test, and the refusal if it is missing | 1 |
| F3 | Minor | Add and Create each carry their own copy of the text field | the empty main area and the Esc arms | 2 |
| F4 | Nit | comments contradict the code around them | all | 2 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/ui/screens/create_project.rs
@src/ui/screens/add_project.rs
@src/ui/screens/text_prompt.rs
@src/ui/screens/preferences.rs
@src/ui/screens/delete_confirm.rs

`src/ui/screens/render_escape_guard.rs` has 5,000 lines. Read it by function with grep and a line range.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261224-09b` creates `src/ui/screens/text_prompt.rs`. It covers: the editing keys of both screens (`edit_text`), one drawing of the input row for both with the error or the live status message below it (so `N matches` is visible), one Tab completion, and an empty path refused with a message. Do not redo any of it. Name in the SUMMARY what it covers of F1, F2 and F3.
- `261224-09f` changes `unregistering_a_project_drops_its_owner_digest_and_block_state` in delete_confirm.rs. Leave that test alone.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhj` lets the phases of Create carry a `registry::Alias` instead of deriving it twice, and changes the completion in text_prompt.rs.
- `261224-jhh` adds the selected row to `CreateProjectResult`, filled in the Confirm arm.
- `261224-jhs` rewrites the two sections of text that Preferences draws, with their assertions. Here only the status line, the adjudication and the test of `g` change.
</sibling_items>

<planner_findings>
Checked at 73942a76, before the 261224-09* items. All four findings apply there. Where the code differs from the review's text:

1. F1: the effect of a background job gets the `AppContext` only, not the screen. So the Confirm phase and the `LOOK` job have to share a value. The job then needs no check for a changed screen: after Cancel nobody reads the value. `App` redraws after every background answer.
2. F1: a status message can hold an alias or a run id. `PreferencesScreen` is adjudicated as drawing no identity, and `render_escape_guard` checks that claim. With a status line it needs the other disposition and a state that carries a hostile message; the guard only asks that one state of a screen draws the identity.
3. F2: `resolve_path` trims, so a path of spaces is an empty one.
4. F3: the review expects expected values of the `src/ui` census to change. They do not: the census counts calls of one escape function that neither screen uses, and no file is added.
5. F4: the head comment of the tests in add_project.rs says that no rendering function is called, and gives the census as the reason. The second half was never true, and `261224-09b` adds tests there that draw.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F1: the popup opens at once and does not wait for the disk. An Enter typed ahead can confirm before the line about the folder appears. Nothing is lost by that: `git init` changes no file of the user.
- F1: Preferences shows the status line below its frame, and only while there is a message.
- F1: the footer row under the Create popup stays empty, as `261224-09b` left it.
- F2: `.` and `~` are explicit answers and stay allowed.
- F3: completion to the common prefix, which the review calls optional, comes with `261224-jhj`.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests of Task 1 before the fix, see them fail, and put the failing assertions into the SUMMARY. If the empty path is already refused, its test passes at once; say so.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects. No test confirms a creation with an event channel and an existing folder outside its temp folder.
- What is drawn from input, paths or messages goes through `crate::text::render_for_terminal`. What is stored or opened stays raw.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch STATE.md, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never use pkill or killall, never restart a live service, never print the value of a secret. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- planner-discipline-allow: crate::text::display_identity -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1, F2: Create and Preferences say it where the user is</name>
  <files>src/ui/screens/create_project.rs, src/ui/screens/preferences.rs, src/ui/screens/text_prompt.rs, src/ui/screens/render_escape_guard.rs</files>
  <precondition>`fn edit_text` exists in src/ui/screens/text_prompt.rs (item 261224-09b is merged). If not, stop and report it.</precondition>
  <behavior>
    create_project.rs, with keys and a drawn frame at 80x24:
    - `an_existing_folder_is_named_in_the_popup` (the tracer): name, then the path of a temp folder. The popup holds the question, `The folder already exists; git init will run in it.` and both buttons; the focus is on Yes and the popup is not clipped. `ctx.status_message` is empty, and still empty after `n` closed the screen. For a path in the temp folder that does not exist the sentence is missing. Fails today.
    - `an_empty_path_is_refused`: Enter on an empty field, and on one with three spaces, stays in the path phase, and the frame shows the reason. `.` goes on to the popup.
    preferences.rs, at 80x24:
    - `g_without_a_selected_project_says_why_and_stays`, extended: the frame after the key holds `Register a project first`, and the key hint of the screen is still there. A message of 150 characters is readable to its end. Without a message the frame is the same as before. Fails today.
  </behavior>
  <action>
F1, Create: the Confirm phase gets a field that says whether the folder exists already, an `Arc<AtomicBool>` that starts false. The `LOOK` job keeps a clone and stores its answer there; its effect does nothing and returns `None`, so the comparison of screen changes goes. `render` adds the sentence as a second body line in the color of the question when the value is true. A short comment at the field gives planner finding 1 as the reason for the shared value. Where tests build the Confirm phase directly, they get the new field.

F1, Preferences: draw `ctx.status_message` below the frame, escaped and wrapped, in as many rows as it needs and at most half of the area. The frame gives up these rows; without a message the layout is as before. Use the function with which text_prompt.rs draws a message below the input. If it is not a function of its own there, make it one that returns the paragraph and its height, visible in the crate, and let the prompt use it too. Do not touch the section texts of Preferences.

In `adjudicate_screen!` for `PreferencesScreen` change the disposition to the one for screens that draw identity, and name the status message in the text. In `render_escape_guard.rs` add a state with a status message to the fixture, built with `status_message_like_app_builds_it`, and keep the present one.

F2: the path phase refuses a path that is empty after trimming, with the text that the Add screen uses, and keeps the phase. If `261224-09b` did this for Create as well, only the test is added.

Commits: `fix(create)` for F1 in Create and F2, `fix(preferences)` for the status line.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::create_project ui::screens::preferences ui::screens::text_prompt ui::screens::add_project ui::screens::render_escape_guard ui::tests</automated>
    <automated>heavy cargo test --test ui_thread_blocking_guard</automated>
    <automated>grep -c 'Directory exists' src/ui/screens/create_project.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'AtomicBool' src/ui/screens/create_project.rs # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>grep -c 'RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY' src/ui/screens/preferences.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first, except a refusal that an earlier item brought. The popup names an existing folder, Cancel leaves no word about it, Preferences answers `g`, and an empty path creates nothing.</done>
</task>

<task type="auto">
  <name>Task 2: F3, F4: one copy of what is left, and comments that are true</name>
  <files>src/ui/screens/text_prompt.rs, src/ui/screens/add_project.rs, src/ui/screens/create_project.rs, src/ui/screens/delete_confirm.rs</files>
  <action>
F3: compare both screens with text_prompt.rs first and move only what is still there twice. Two functions in text_prompt.rs:
- one that draws the empty frame with the app's title in the main area. Both screens use it, Create in its Confirm phase too. `render_project_list_background` goes.
- one that leaves the prompt: it clears the input and the error, asks for a redraw and returns `Pop`. The Esc arms of the four phases use it, and so does the Cancel outcome of the Create popup.
The dashboard's own title code in normal.rs stays. The behavior does not change, so the existing tests of the two screens are the check. If `261224-09b` already did one of these, say so.

F4, comments only:
- delete_confirm.rs, in `unregistering_a_project_removes_it_with_no_refusal`: the refusal for a run of the retired `drive` subcommand is gone, the one for a live launcher run stays in `do_remove_project`, and `unregistering_a_project_with_a_live_launcher_run_is_refused` covers it. This test pins a project without such a run.
- delete_confirm.rs, in `render`: the value a person reads goes through `crate::text::render_for_terminal`, as the call below does. The rest of that comment stays.
- add_project.rs, in `render`: replace the lines about the normal screen behind this one, and the history of the deleted project list file, by one sentence: only the top screen is drawn, so this draws an empty frame and the prompt.
- add_project.rs, head comment of the tests: planner finding 5. Keep that no process is spawned and why; drop the rest if a test there draws.

Commits: `refactor(ui)` for F3, `docs(ui)` for F4.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- ui::screens::add_project ui::screens::create_project ui::screens::text_prompt ui::screens::delete_confirm ui::screens::render_escape_guard ui::tests</automated>
    <automated>cat src/ui/screens/add_project.rs src/ui/screens/create_project.rs | grep -c '" GSD Manager "' # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>cat src/ui/screens/add_project.rs src/ui/screens/create_project.rs | grep -A1 'KeyCode::Esc =>' | grep -c 'input_buffer.clear' # [HEAD=4 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'has no input and is gone' src/ui/screens/delete_confirm.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'crate::text::display_identity' src/ui/screens/delete_confirm.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'old code' src/ui/screens/add_project.rs # [HEAD=3 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>Neither screen holds a second copy of the frame or of the way out, all tests of both screens pass with unchanged expectations, and each comment named in F4 matches the code beside it.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| typed text to file system | the path of a new project comes from the prompt |
| project files and registry to screen | a status message can hold names this build did not write |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jho-01 | T | hooks and `git init` in a folder the user did not name | medium | mitigate | an empty path is refused in the field, before the popup (Task 1) |
| T-jho-02 | S | terminal controls or invisible characters in the new status line of Preferences | medium | mitigate | `render_for_terminal`, the changed adjudication, and a hostile state in `render_escape_guard` (Task 1) |
| T-jho-03 | R | a creation in an existing folder that the user did not notice | low | mitigate | the popup names it above the buttons; only an Enter typed ahead can pass it (Task 1) |
| T-jho-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after both tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
3. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed.
</verification>

<success_criteria>
- F1 to F4 are fixed at their cause, or named in the SUMMARY as covered by `261224-09b` or with the reason for a deviation.
- Creating a project in a new folder looks and works as before, and so does Preferences without a message.
</success_criteria>

<output>
Create `261224-jho-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it. One line per finding with its commit and what an earlier item covered, the failing assertions seen first, and the inferred decisions.
</output>
