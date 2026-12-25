---
quick_id: 261224-jhh
mode: quick-batch
phase: quick-261224-jhh
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/action.rs
  - src/app.rs
  - src/loader.rs
  - src/main.rs
  - src/oneoff/land.rs
  - src/startup.rs
  - src/ui/screens/create_project.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/oneoff.rs
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F10, F12, F13, F14, F15, F16, F17, F18, F19]   # item-local names, no ROADMAP linkage; F9 and F11 are fixed by 261224-09c

must_haves:
  truths:
    - "F1: with two aliases for one folder both rows follow a change, and removing one keeps the live updates of the other."
    - "F2, F8, F4: a long message stays up to 12 seconds, the result of a merge, a stop or a failed diff export always does, and no `Updated:` line of another project replaces it."
    - "F3: quitting stops a running merge landing and the startup cleanup, and one line in the shell says what the app waits for."
    - "F5, F12: every canonical gsd-core status has its category, a blocked project never reads as active, and `inactive` does not either."
    - "F6: an open Driver tab refreshes also when its project has left the dashboard filter."
    - "F7: a malformed egress list is refused in one place for all four launches."
    - "F10: an exported diff opens the editor only while that diff is on screen."
    - "F14: a finished project creation moves the cursor only when the user has not moved on."
    - "F16: an edit that could not start ends the new-run flow."
  artifacts:
    - path: src/app.rs
      provides: "Lifetime by length, one egress lookup, the project on screen, one stop for all one-off work, statuses matched as words"
      contains: "fn status_lifetime"
    - path: src/ui/screens/mod.rs
      provides: "The project a screen shows, and whether it shows a merge diff"
      contains: "fn project_alias"
    - path: src/action.rs
      provides: "The row that was selected when the project was asked for"
      contains: "selected: Option<String>"
  key_links:
    - from: src/main.rs
      to: src/app.rs
      via: "stop_oneoff_work right after the main loop, on every way out"
    - from: src/app.rs
      to: src/oneoff/land.rs
      via: "LandOptions::user_stop, which stop_wanted reads"
    - from: src/app.rs
      to: src/loader.rs
      via: "the project on screen, not the selected row, is loaded first"
---

<objective>
Fix the verified review findings on `src/app.rs` (review findings set 03). Seventeen of the nineteen are fixed here: 9 Minor and 8 Nits. Two are fixed by an earlier item.

Purpose: a result can be read before it goes, the screen that is open is the one that is kept fresh, and `q` gives the shell back.
Output: changed handlers in app.rs, two small questions a screen can answer, a stop at the end of the main loop, and comments that fit the code.

The findings, by the names used below:

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | with two aliases for one path only one is updated, and removing either stops the watch for both | 2 |
| F2 | Minor | long failure messages disappear after 3 seconds | 1 |
| F3 | Minor | quitting during a one-off merge leaves the shell hanging without a word | 3 |
| F4 | Minor | `Updated: <alias>` replaces the result of the user's own action | 1 |
| F5 | Minor | `classify_status` does not know `discussing` and `paused` | 2 |
| F6 | Minor | the open Driver tab stops refreshing when its project is not the selected row | 2 |
| F7 | Minor | the egress lookup and its refusal are written out four times | 3 |
| F8 | Minor | results of long one-off and launcher work vanish after 3 seconds | 1 |
| F9 | Minor | a late git log answer undoes the planning-only toggle | none, see `sibling_items` |
| F10 | Minor | a finished diff export opens the editor over whatever the user does by then | 1 |
| F11 | Nit | overlapping git log loads: the last to finish wins | none, see `sibling_items` |
| F12 | Nit | an `active` substring outranks `blocked` | 2 |
| F13 | Nit | the comments in the tick block describe machinery that is gone | 3 |
| F14 | Nit | a finished project creation moves the selection under the user | 2 |
| F15 | Nit | comments name one platform on code that runs on two | 3 |
| F16 | Nit | a failed edit start leaves the run in the new-run flow | 2 |
| F17 | Nit | stale comments in `prune_driver_maps` | 3 |
| F18 | Nit | the test of a missing run accepts almost any message | 3 |
| F19 | Nit | a test name and comment promise cases the test does not cover | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/loader.rs
@src/background.rs

`src/ui/screens/detail.rs` has 45,000 lines, `src/app.rs` 11,500, `src/ui/screens/mod.rs` 4,100. Read them by function with grep and a line range, never whole.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261224-09c` fixes F9 and F11 in full: the `GitLogLoaded` handler drops an answer whose `planning_only` is not the cache's `git_planning_only`, leaves `loading_git` set and no longer writes the filter. Check it, name both in the SUMMARY as covered. If it is missing, stop and report it.
- `261224-09b` adds `Screen::shows_error`, clears an error with the next key, and lets the `done` closure of `update_registry` return a `ScreenAction`.
- `261224-09e` adds reopening the answer input to `finish_steer` and asks there whether the user is still on the project's Driver tab.
- `261224-09f` gives four actions a `root`, lets `forget_project` drop everything of an alias, and changes `every_per_alias_map_is_pruned`.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhj` holds two findings that overlap. The `FileChanged` handler and the four egress lookups in app.rs belong to this item. Refusing a second alias for a folder in the registry, and the lookups outside app.rs, belong to that one. If it has already added a lookup on `Config` that returns the `projects.<alias>.<error>` text, F7 calls it.
- `261224-jhj` and `261224-jho` edit create_project.rs. Here only the request and its action literals change.
- `261224-jhg` removes the warnings from `DriverNewRunChecked`.
- `261224-jhi` may add a prune of the change tracker to `prune_driver_maps`. Leave it and the test beside it alone.
</sibling_items>

<planner_findings>
Checked at 73942a76, before the 261224-09* items. All findings apply there. Where the code differs from the review's text:

1. F1: `adopt_config` is the only caller of `forget_project`, and `self.config` is already the new registry then. So the question is whether any entry of it still has the path. The watcher ignores a second request for a directory it watches.
2. F2 and F8: the stamp of a lasting status lies 9 s ahead. With a lifetime that grows with the text, a long one would stay up to 21 s.
3. F3: `landings.is_empty()` is a safe test for a running merge, because the landing removes its entry when it ends. `stop_creations_when_interrupted` already ends the wait at Ctrl-C, and the resolver goes with the process.
4. F5: `paused` has to be asked before the active and the complete branch, or `Paused after phase 3 complete` reads as done. `discussing` and `human_needed` come before the complete branch, as `verifying` does.
5. F6: `load_selected_first` lives on `AppContext`, which has no screen stack. Its two callers are `handle_key` and `handle_mouse` in app.rs.
6. F6: `finish_steer` asks the same question after 261224-09e.
7. F10: the one-off popup sets its `run_id` when `d` opens the diff, so it knows whose diff it shows.
8. F14: the registry write answers a moment after `CreateProjectResult`. The screen count of `Background` tells whether a screen was opened in between. With an empty registry nothing is selected at the request, and the clamp selects the first row before `done` runs.
9. F7: all four callers exist on Linux and macOS only. A private helper without the same `cfg` is a dead-code error in the Windows release check.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F2: 3 s, plus 1 s for each full 15 characters beyond 40, at most 12 s.
- F8: a lasting status stays 12 s in all, whatever its length.
- F4: the first message wins; an `Updated:` line that found the row taken is not shown later. The row itself has the new state.
- F5: `paused`, `discussing` and `human_needed` are Idle, the category for "the user's step is next".
- F6: the project on screen is that of the topmost screen that shows one, else the selected row. Only `DetailScreen` answers.
- F3: the line is printed only when a landing runs. A recycle scan ends after the project it is at, without a line.
- `Action::CreateProjectResult` gets a field in a published crate; note it for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests of Tasks 1 and 2 before the fix, see them fail, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects. A test that lets the registry be written points `config_path` into its temp folder.
- Aliases, run ids, paths and error texts in a status line go through `render_for_terminal` where they do today, and in every new line.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never pkill or killall by pattern, never restart live services, never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- planner-discipline-allow: load_selected_first -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F8, F4, F2, F10: a result stays until it can be read</name>
  <files>src/app.rs, src/ui/screens/mod.rs, src/ui/screens/oneoff.rs</files>
  <behavior>
    app.rs, through `App` and a drawn dashboard; time passes by moving the stamp back:
    - `the_result_of_a_merge_outlives_the_news_of_other_projects` (the tracer): `OneoffCommandDone` with a refusal arrives, then a changed `ProjectStateLoaded` of another project, then 5 s pass and a tick. The frame still shows the refusal; after 13 s in all it does not. The next change of a project shows `Updated:`, and a second one replaces that line. Fails today.
    - `a_status_line_stays_longer_the_longer_it_is`: a table for `status_lifetime`: 40 characters 3 s, 54 still 3 s, 55 4 s, 175 and 400 12 s. Through ticks, a line of 150 characters set by `show_status` is there after 9 s and gone after 11 s. A long lasting status is gone after 13 s.
    - `the_result_of_a_stop_and_a_failed_export_last`: `LauncherStopped`, and `OneoffDiffExported` with an error, are there after 10 s.
    - `an_exported_diff_opens_in_the_editor_and_a_failed_export_only_says_so`, extended: the diff popup of that run is on top, opened with `d` on a run that a merge landed. Without the popup, after Esc from the diff, with another screen above it, and with the diff of another run, no editor opens and the status names the file.
  </behavior>
  <action>
F2: `status_lifetime(text: &str) -> Duration` by the rule in the decisions, counted in characters. The tick compares the elapsed time with it. `lasting_status` sets its stamp so far ahead that the message stays the longest lifetime in all; this replaces the constant for the extra seconds. Adapt its doc comment and the comment in the tick.

F8: `finish_oneoff`, the `LauncherStopped` arm and the failed `OneoffDiffExported` use `lasting_status`. Its doc names what it is for: the outcome of work that ran on for a while.

F4: the text `Updated: ` becomes a constant. `ProjectStateLoaded` sets the line only when the row is free or holds such a line.

F10: add `shows_merge_diff(&self, alias: &str, run_id: &str) -> bool` to the `Screen` trait, false by default. `OneoffScreen` answers yes in its diff mode for its own alias and `run_id`. The `OneoffDiffExported` arm asks the top screen: yes opens the editor as today, no puts a lasting status with the run and the path of the file. Make the fixtures of the tests in oneoff.rs that the new test needs visible in the crate, instead of copying them.

Commits: `fix(status)` for F2, F4 and F8, `fix(oneoff)` for F10.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- app:: startup:: main_loop:: ui::screens::oneoff ui::screens::render_escape_guard</automated>
    <automated>grep -c 'fn status_lifetime' src/app.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'instant.elapsed() > std::time::Duration::from_secs(3)' src/app.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'fn shows_merge_diff' src/ui/screens/oneoff.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. A refusal is readable on the dashboard while other projects work, short lines go after 3 s as before, and no late export takes the keyboard.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F1, F6, F14, F16, F5, F12: the right project is refreshed, selected and colored</name>
  <files>src/app.rs, src/loader.rs, src/startup.rs, src/action.rs, src/ui/screens/mod.rs, src/ui/screens/detail.rs, src/ui/screens/create_project.rs</files>
  <behavior>
    F1, with two aliases inserted into the registry for one temp folder:
    - `a_change_reaches_every_alias_of_a_folder`: a change of STATE.md asks for a parse of both; a second one inside the 500 ms window leaves both in `reparse_pending`. Fails today.
    - `removing_one_alias_keeps_the_watch_of_the_other`: a real `FileWatcher`; a registry without the second alias is adopted; a write below `.planning/` still arrives as `FileChanged`. Fails today.
    F6:
    - `the_open_driver_tab_stays_live_when_its_project_leaves_the_filter`: the Driver tab of one project is open and a filter keeps only another. A run file event re-reads the run and not only the marker, the twentieth tick lists the runs, and with a live run the heartbeat asks for a redraw. Fails today.
    - startup.rs, with the stepped reader of `summaries_come_first_and_the_selected_project_jumps_the_queue`: the open project that is no longer the selected row is parsed next after a key.
    F14, F16:
    - `a_created_project_is_selected_only_where_it_was_asked_for`: with the registry in a temp folder; the untouched dashboard selects the new row, also from an empty registry; after a move to another row, with a project view on top, and with a screen opened before the registry write answered, the selection stays.
    - `a_failed_edit_start_ends_the_new_run_flow`: after `DriverEditFailed` an ordinary edit of that run is not `then_launch`; another run in the flow stays in it.
    F5, F12:
    - `classify_status_knows_every_canonical_status`: `unknown` is Unknown, `paused`, `planning`, `discussing`, `verifying` and `human_needed` are Idle, `executing` is Active, `completed` is Complete, and `Paused after phase 3 complete` is Idle.
    - `blocked_and_active_are_matched_as_words`: `Blocked: active phase needs a decision` and `Executing phase 4 (blocked on API key)` are Blocked; `Executing phase 5, phase 4 unblocked` is Active; `inactive` is Unknown.
  </behavior>
  <action>
F1: the `FileChanged` arm collects every alias whose path is the changed one and calls a new method for each that holds the present body, so its early return in the 500 ms window ends one alias only. In `forget_project` unwatch only when no entry of the registry has the path any more; the doc comment says so and why (planner finding 1).

F6: add `project_alias(&self) -> Option<&str>` to the `Screen` trait, `None` by default, answered by `DetailScreen`. Add one method on `App` for the project on screen, as in the decisions. Use it in `launcher_heartbeat_redraw_due`, `rescan_driver_tab_if_open`, the `DriverRun` branch and the check in `finish_steer`. In loader.rs replace `load_selected_first` by `load_first(&mut self, alias: &str)`; `handle_key` and `handle_mouse` give it the project on screen.

F14: `CreateProjectResult` carries `selected: Option<String>`, the row selected when the user confirmed; create_project.rs fills it before the screen closes. At the answer the handler notes whether the dashboard is on top with that row still selected, and the screen count. The `done` closure selects the new row only then, if the count is the same and the selection is still that row or there was none (planner finding 8). A sentence at the condition says why the cursor must not move, with a pointer to `pin_selection_to_alias`.

F16: the `DriverEditFailed` arm removes the run from `new_run_flow`.

F5, F12: in `classify_status` a small helper splits the status at everything that is not a letter or a digit and looks for a whole word. The order becomes: the two ADR-2207 checks, `blocked`, `paused`, then `executing`, `active` and `in progress`, then verification with `discussing` and `human_needed` or `human needed`, and the rest as it is. Only `blocked`, `paused`, `active` and `discussing` are asked as words. Name gsd-core's `STATUS_LIFECYCLE_ENUM` in the comment. If a drawn count of a test fixture changes because a `human_needed` scope is no longer unknown, that is the finding.

Commits: `fix(watch)` for F1, `fix(driver-tab)` for F6 and F16, `fix(dashboard)` for F14, F5 and F12.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- app:: startup:: loader:: watcher:: ui::screens::tests ui::screens::create_project ui::screens::normal ui::screens::render_escape_guard</automated>
    <automated>heavy cargo test --lib -- ui::screens::detail</automated>
    <automated>grep -c 'fn load_selected_first' src/loader.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'selected: Option<String>' src/action.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'fn project_alias' src/ui/screens/detail.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. Every alias of a folder is live until it is removed itself, the open project view is refreshed and loaded whatever the dashboard shows, the cursor stays with the user, and the summary counts every canonical status.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F3, F7, F13, F15, F17, F18, F19: a clean end, one refusal, and comments that are true</name>
  <files>src/app.rs, src/main.rs, src/oneoff/land.rs, docs/ARCHITECTURE.md</files>
  <behavior>
    app.rs, on Linux and macOS:
    - `quitting_stops_every_landing_and_the_cleanup_scan`: two entries in `oneoff_landings`; `stop_oneoff_work` sets both flags and answers true, with an empty map false. After it, a scan over two folders visits none; when the stop comes during the first, the second is not visited.
    - `a_malformed_egress_list_refuses_every_launch`: `driver` of the project is a string. A driver launch, a one-off run, a resume and a merge each show their own first words followed by `: projects.<alias>.` and the reason, start nothing through the seams, and leave no entry in `oneoff_landings`. It passes before the change too and pins the four texts.
    - F18: `launcher_stop_of_a_run_that_is_not_there_reports_the_error` asserts only that the report starts with `invalid run: `.
  </behavior>
  <action>
F3: `App::stop_oneoff_work(&self) -> bool` sets the flag of every running landing and a new stop flag of the cleanup scan, and says whether a landing runs. The scan's loop over the projects moves into a small function that takes the flag and the per-project call, and asks the flag before each project; the call stays inside `spawn_blocking`. In main.rs call `stop_oneoff_work` right after `run_tui_loop` returned, whatever the result. When a landing runs and the terminal is not lost, write `Stopping the running merge... (Ctrl-C to leave now)` to stderr after the restore, with `writeln!` and the error ignored, because `eprintln!` panics on a dead terminal.
Correct what the comments say about the end of the app: in `request_oneoff_command`, at `LandOptions::user_stop` and at the field `oneoff_landings`. Quitting sets the flag and waits for the landing to stop; when the process is ended during that wait, the resolver ends with it. The doc of `start_oneoff_recycle` says that quitting stops it between two projects. In docs/ARCHITECTURE.md, section "What Quitting Waits For", add both.

F7: `egress_allow_for(&mut self, alias: &str, refusal: &str) -> Option<Vec<String>>` holds the lookup, the escaping and the refusal, gated like its callers (planner finding 9). The four callers pass their first words: the driver launch with its run id, the one-off run, the resume, the merge. The texts on screen stay as they are. Then use `show_status` in app.rs wherever a status line is set together with a redraw. The closures that only have `ctx` keep the assignment.

F13: the comment in the tick block at `rescan_driver_tab_if_open` says: one listing of the open project's launcher runs, off the UI thread, on this counter and no timer of its own, because a lock released by a kill makes no file event. The comments at the agents scan and at the prune no longer refer to a probe that does not exist; the first keeps its reasons against a watcher and a timer.

F15: every comment in app.rs that names one platform for code gated for both says Linux and macOS: at `refuse_unsupported_launch`, `steering_target`, `request_steer`, the arms `LauncherStopRequested` and `DriverLaunchPreflightRequested`, and the test helper `next_matching`.

F17: in `prune_driver_maps` one line replaces the comment block above `last_refresh`: the caches of unregistered aliases are dropped here as the backstop for `forget_project`. The history at `archive_cache` shrinks to the rule that it is keyed by alias first.

F19: rename the test to `launcher_launch_r_refuses_a_running_run` and cut its comment to that case. The other refusals are covered in driver_launch.rs, the new run by the next test.

Commits: `fix(oneoff)` for F3, `refactor(app)` for F7, `docs(app)` for F13, F15 and F17, `test(app)` for F18 and F19.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- app:: startup:: oneoff::land oneoff::resolve</automated>
    <automated>heavy cargo test --test quit --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard</automated>
    <automated>grep -c 'stop_oneoff_work' src/main.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'the resolver dies with it' src/oneoff/land.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>sed '/^mod tests {/,$d' src/app.rs | grep -c 'driver_egress_allowlist' # [HEAD=4 EXPECT<=1 @73942a76]</automated>
    <automated>sed '/^mod tests {/,$d' src/app.rs | grep -c 'status_message = Some' # [HEAD=30 EXPECT<=5 @73942a76]</automated>
    <automated>grep -cE 'Linux-only|not Linux|\(Linux\)' src/app.rs # [HEAD=6 EXPECT==0 @73942a76]</automated>
    <automated>sed '/^mod tests {/,$d' src/app.rs | grep -c 'reconciliation' # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'opens_the_defaults_for_a_new_one' src/app.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>After `q` a running merge gets its stop at once, the shell says why it waits, and the cleanup ends with the project it is at. A malformed egress list is refused by one function with the same four texts. Each comment named here matches the code beside it.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| background answer to screen | an answer may arrive when the user is elsewhere |
| project files and registry to status line | statuses, aliases, run ids and error texts were not written by this build |
| registry to sandbox egress | the allowlist decides which hosts an agent run may reach |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhh-01 | E | egress list of four kinds of launch | high | mitigate | one lookup that refuses and starts nothing on a malformed list, with one test over all four callers (Task 3) |
| T-jhh-02 | T | keys typed for one screen reach an editor | medium | mitigate | the editor opens only while the exported diff is on top (Task 1) |
| T-jhh-03 | T | a key acts on a project the user did not choose | medium | mitigate | the cursor moves after a creation only when nothing has changed since the request (Task 2) |
| T-jhh-04 | R | a refusal the user never saw | low | mitigate | lifetime by length, lasting results, and no replacement by background news (Task 1) |
| T-jhh-05 | T | terminal controls in the new status lines | low | mitigate | run id and path go through `render_for_terminal`; `render_escape_guard` runs with Tasks 1 and 2 |
| T-jhh-06 | D | a landing cut off by quitting | low | accept | it uses the stop that the user's own stop key uses; nothing lands after it and the attempt folder is kept |
| T-jhh-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo check --locked --target x86_64-pc-windows-gnu --all-targets`. Otherwise read the new private helpers for the `cfg` of planner finding 9 and say so in the SUMMARY.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
</verification>

<success_criteria>
- F1 to F8, F10 and F12 to F19 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. F9 and F11 are credited to item 261224-09c.
- Short status lines, the texts of the refusals and the way a landing is stopped by key are the same as before.
- With one alias per folder, no filter and no running landing, nothing changes on screen or at the end of the app.
</success_criteria>

<output>
Create `261224-jhh-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it.
</output>
