---
quick_id: 261223-oai
mode: quick-batch
phase: quick-261223-oai
plan: 01
type: execute
wave: 2
depends_on: ["261223-oab", "261223-oad"]
files_modified:
  - src/oneoff/runtime.rs
  - src/oneoff/stream.rs
  - src/oneoff/session.rs
  - src/oneoff/launch.rs
  - src/oneoff/store.rs
  - src/oneoff/resume.rs
  - src/oneoff/recycle.rs
  - src/oneoff/land.rs
  - src/oneoff/resolve.rs
  - src/oneoff/todos.rs
  - src/state_reader/owner_items/todos.rs
  - src/ui/screens/oneoff.rs
  - src/ui/screens/oneoff_viewer.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/render_escape_guard.rs
  - src/action.rs
  - src/app.rs
  - src/inbox_cli.rs
  - src/task_cli.rs
  - tests/oneoff_e2e.rs
  - docs/CONFIGURATION.md
  - docs/SCRIPTING.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a session on a current model is priced at that model's list price, and an unknown newer version takes the newest known price of its family, not an older version's"
    - "F8: once the agent reported a total, that total is the run's spend everywhere it is shown or stored, also when the live estimate was higher; the soft cap still works on the highest value seen"
    - "F2, F3, F4: the TUI and the CLI give the same answer to a second resume. A successor blocks it while it starts, runs or holds work; one that is gone, failed its merge or ended without a head does not"
    - "F7: a run whose run.json cannot be read is never deleted by the cleanup, and `task list` and `task status --run-id` say why it cannot be read"
    - "F6: a landing deletes the run's tracked branch whatever is checked out; a branch that could not be deleted is shown with the reason, and a later scan deletes it"
    - "F5: what the user typed is in injections.jsonl also when the session ended before the message was delivered"
    - "F9, F10: a utilization of 1.02 reads 102%, and the pause message is labeled as the launcher's"
    - "F11: with more than 200 pending todos the picker shows the newest 200 and says how many older ones are missing"
  artifacts:
    - path: src/oneoff/runtime.rs
      provides: "Rows for the current models and a match on the whole model id"
      contains: "claude-opus-5-6"
    - path: src/oneoff/stream.rs
      provides: "MeterFold, the one fold behind the viewer and the whole-file meter, and the split between shown spend and peak"
      contains: "struct MeterFold"
    - path: src/oneoff/store.rs
      provides: "RunPick::Unreadable, the successor verdict on OneoffView, the reason on a tracked branch that stayed"
      contains: "Unreadable"
    - path: src/oneoff/todos.rs
      provides: "PendingTodos: the listed todos and how many older ones were left out"
      contains: "struct PendingTodos"
  key_links:
    - from: src/oneoff/resume.rs
      to: src/oneoff/store.rs
      via: "resume_refusal reads view.successor_blocks, which the loader computes from the successor's record"
    - from: src/oneoff/launch.rs
      to: src/oneoff/stream.rs
      via: "the session's spend is the figure of the whole stream file; the supervisor's counts only when the file gives nothing"
    - from: src/oneoff/recycle.rs
      to: src/oneoff/land.rs
      via: "tidy_finished retries clear_tracking_after_landing for a landed run that still has a tracked branch"
    - from: src/oneoff/session.rs
      to: src/oneoff/stream.rs
      via: "the soft cap reads the peak, SessionEnd.spend_usd the shown spend"
---

<objective>
Fix the 13 verified review findings on one-off runs (review findings set 15): 1 Major, 10 Minor, 2 Nit.

Purpose: the spend, the state of a run's branch and the answer to a second resume must be true, and nothing the user typed or a run recorded may vanish without a word.
Output: the fixes with tests in small commits, and two docs in line with them. No version bump, tag, push or release.

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | Current models are priced as their predecessors | 1 |
| F8 | Minor | An estimate above the reported total stays the final spend | 1 |
| F9 | Minor | Utilization just above 100% is shown as about 1% | 1 |
| F10 | Minor | The launcher's pause message is shown as typed by the user | 1 |
| F13 | Nit | `meter_of_file` repeats the follower's fold | 1 |
| F2 | Minor | The TUI refuses to resume a run whose successor failed | 2 |
| F3 | Minor | A second resume is accepted while the first new run is starting | 2 |
| F4 | Minor | A resume that fails before its session blocks the old run | 2 |
| F7 | Minor | A run with an unreadable `run.json` disappears and is later deleted | 2 |
| F12 | Nit | `latest_run_id` is used only by its own test | 2 |
| F6 | Minor | A tracked branch whose deletion failed is reported as deleted | 3 |
| F5 | Minor | A message still queued at the end is recorded without its text | 3 |
| F11 | Minor | Above 200 pending todos the picker leaves out the newest | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/oneoff/stream.rs
@src/oneoff/resume.rs

<planner_findings>
Checked at f3e36f3e: all 13 findings still apply, none is skipped. Line numbers are from that commit. Items 261223-oab and 261223-oad change the same files first, so find the code by name.

1. The prices in F1 were checked against Anthropic's pricing page on 2026-12-23 (USD per MTok: input / output / 5-minute cache write / cache read): Opus 5.6 is 4 / 20 / 5 / 0.20, Sonnet 5.6 is 2 / 10 / 2.5 / 0.10, Fable 5.2 is 8 / 40 / 10 / 0.20, and the cache read of Sonnet 5.5 is 0.10. The other rows are right, and Haiku 5.5 is still the newest Haiku.
2. The review's fix for F8 leaves one hole. `launch.rs` takes the larger of the file's figure and the supervisor's. The supervisor's last tick can miss the final lines (the doc of `SessionRun::spend_usd` says so), so its figure can still be the high estimate from before the final result. The file has everything the supervisor saw, so it decides.
3. `read_view` turns every failure into `None`. That is the one cause of F7's silence and of F3's wrong "the successor is gone".
4. `resume_refusal` already takes the verdict as a parameter; only its two callers compute it differently. With the verdict on the view the parameter goes away, and so does the difference.
5. After 261223-oab a run whose clone has planted findings ends without a recorded head. Such a run can be neither landed nor resumed, exactly like one that failed before its session.
6. `clear_tracking_after_landing` has three callers: the fast-forward and `record_already_landed` in land.rs, and `landed` in resolve.rs. All three know the target branch.
7. `tend_run` ends in `tidy_finished` for a landed and slimmed run, and that function already holds the land lock.
8. `todo_stats` reads every path it gets, and docs/SCRIPTING.md documents its count as at most 200. When `pending_paths` loses its cap, the cap moves into `todo_stats`.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F4: a successor blocks no longer when it is finished and has no recorded head, whatever its outcome. The review named only the outcome Failed. A crash during the clone, or a planted finding (planner finding 5), strands the old run in the same way.
- F6: the released version has already left landed runs with a branch that still exists and no reason on record. The next scan retries the deletion for them; without that they would stay wrong and never be retired.
- F7: a directory with an unreadable `run.json` stays until the user deletes it. The warning names the file. It comes with every `task list`, like the one for a kept clone.
- F11: the picker keeps its order by file name. `inbox --include todos` uses the same list, so it shows the newest 200 as well.
- Not planned, because no finding asks for it: Haiku 5.5 costs five times as much for prompts above 100,000 tokens, and the table has only the lower price. List it in the SUMMARY as an open point.
</decisions>

<executor_constraints>
- Run unattended. Work in your own worktree with its default target folder.
- This repository is public. No private paths or projects in code, comments, tests, commits or the SUMMARY. Call the source "review findings".
- F1: write the test first, run it, see it fail, and put the failing assertion into the SUMMARY. The other tests: first where practical.
- Run cargo as `heavy ...` with the 10-minute timeout or in the background. A timeout is not a pass. Only the targeted tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects.
- `tests/oneoff_runtime_seam_guard.rs` allows only runtime.rs to name the agent or its models; stream.rs builds its test model id from two parts for that reason.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1, F8, F9, F10, F13: one true spend figure, from the price table to run.json</name>
  <files>src/oneoff/runtime.rs, src/oneoff/stream.rs, src/oneoff/session.rs, src/oneoff/launch.rs, src/ui/screens/oneoff_viewer.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    oneoff_e2e.rs, `task_status_shows_live_spend_and_the_rate_limit_of_a_running_run`, the end-to-end check:
    - The scenario's assistant line uses `claude-opus-5-6`, and its result reports 2.5 instead of 4.5. The live line still says `≥ $4.00 so far` (today $5.00). The finished run says `$2.50` (with F1 alone still $4.00).
    runtime.rs:
    - Rename `the_price_table_is_notional_and_the_longest_prefix_wins` to `the_price_table_matches_whole_model_ids` and add: the four prices of `claude-opus-5-6`, `claude-sonnet-5-6` and `claude-fable-5-2`; the cache read of `claude-sonnet-5-5` is 0.10; an id with an eight-digit date, with `[1m]` and with both costs the same as the plain id; `claude-opus-5-7`, `claude-sonnet-5-7` and `claude-fable-5-3` cost what the newest row of their family costs.
    stream.rs:
    - An estimate of $4 followed by a reported $2 gives `usd()` 2.0 and `is_exact()` true, while `peak_usd()` stays 4.0. This changes the two tests that pin the old value (`a_message_already_folded_into_a_result_is_ignored`, `the_estimate_is_exact_only_right_after_a_reported_result`). `the_estimate_never_decreases` checks `peak_usd()`.
    - `rate_text` with 1.02 contains `102%`, with 1.0 `100%`, with 0.21 `21%`.
    oneoff_viewer.rs:
    - `the_launchers_wrap_up_renders_as_launcher_not_you` also renders the pause message; its first line starts with `launcher: Pause requested`.
  </behavior>
  <action>
F1, first, as `fix(oneoff): price the current models`. In runtime.rs add the rows for `claude-opus-5-6`, `claude-sonnet-5-6` and `claude-fable-5-2` and correct the cache read of `claude-sonnet-5-5` (planner finding 1). Point `FAMILY_FALLBACK` at the newest rows. In `prices_for` a row matches only when what follows its id is empty, a dash with eight digits, `[1m]`, or the date and then `[1m]`; everything else goes to the family fallback. A match is then unique, so drop the search for the longest prefix. Correct the doc comment of `PRICES`: the source is Anthropic's pricing page as of 2026-12-23, and the matching rule is the new one. Change the date in the "Spend meter" section of docs/CONFIGURATION.md too.

F13, as `refactor(oneoff)`, before F8 so that F8 changes one place. `StreamEvent::RateLimit` carries a `RateLimitSeen`. Add a private `MeterFold` to stream.rs that holds the estimate and the latest rate limit, with `apply(&StreamEvent)` and `meter() -> Meter`. `Follower` holds one instead of its two fields, and `meter_of_file` uses one. Adapt the producer and the tests in runtime.rs.

F8, as `fix(oneoff)`. In `SpendEstimate` split the two meanings. `usd()` is the baseline plus what is pending: the reported total once there is one, plus the usage seen since. `peak_usd()` is the highest value so far and never decreases. `is_exact()` says that the latest spend-changing event was a result with a cost; the comparison with the peak goes away. In session.rs the two soft-cap calls (`set` and `tick`) take `peak_usd()`; `SessionEnd.spend_usd` takes `usd()`. In `run_sandboxed_session` use the figure of the whole stream file, and the supervisor's only when the file's is not above zero (planner finding 2). Correct the doc comments that promise a value that never decreases. In docs/CONFIGURATION.md say that a reported total replaces the estimate also when it is lower, and that the soft cap is judged against the highest estimate seen.

F9 and F10, as `fix(oneoff)`, one commit each. In `rate_text` the value is always a fraction, so always multiply by 100; say so in the doc comment. In `Renderer::render` a replay that equals the wrap-up message or the pause message is the launcher's.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib oneoff >"$log" 2>&1 && rtk bypass grep -c 'the_price_table_matches_whole_model_ids ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test oneoff_e2e -- live_spend soft_cap no_budget_left attach</automated>
    <automated>heavy rtk bypass cargo test --locked --test oneoff_runtime_seam_guard</automated>
    <automated>test "$(rtk bypass grep -cF 'status: status.clone()' src/oneoff/stream.rs)" = 0  # [HEAD=2 EXPECT==0 @f3e36f3e]</automated>
    <automated>rtk bypass grep -c '"claude-opus-5-6"' src/oneoff/runtime.rs  # [HEAD=0 EXPECT>=2 @f3e36f3e]</automated>
  </verify>
  <done>The changed e2e test failed on the price before F1 and on the final spend before F8, and passes now. The viewer, `task status` and `run.json` take their spend from one fold. Five commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F2, F3, F4, F7, F12: one reader of a run, one verdict on its successor</name>
  <files>src/oneoff/store.rs, src/oneoff/resume.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/ui/screens/oneoff.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    resume.rs, on records written to a temp project directory and read back with `read_view`:
    - `the_key_plan_asks_whether_the_successor_still_stands_for_the_run`: for a paused run with `resumed_by`, `key_plan` is `Resume` when the successor's directory is missing, when its `resume_merge.failure` is set, and when it is finished as failed without a head. It is `Refused` with "already resumed" when the successor's directory has no `run.json` yet, when its `run.json` is unreadable, when it is live, and when it is finished with a head.
    store.rs:
    - `an_unreadable_run_is_named_with_its_reason`: `resolve_run` with the id of a directory whose `run.json` is damaged, or has a landing kind this build does not know, returns `RunPick::Unreadable` with the id and the read error. An unknown or invalid id is still `NotFound`.
    - The collision-suffix test checks the order of `run_ids_newest_first`.
    oneoff_e2e.rs:
    - `a_resume_that_fails_before_its_session_does_not_strand_the_old_run`: a conflicting `--from master` resume with `--budget 0.6`, whose resolver resolves and reports $0.50. The new run ends `failed` with "no budget left after the resume merge", no head and no `resume_merge.failure`. A second resume of the old run then exits 0. Today it is refused.
    - Extend `recycle_an_orphan_run_dir_is_preserved_then_removed` with a third old directory whose `run.json` is damaged: `task list` keeps it and names it on stderr, and `task status --run-id <it>` exits 1 with "cannot be read".
  </behavior>
  <action>
F7, as `fix(oneoff): keep and name a run whose record cannot be read`. In store.rs add a loader that returns `Result<OneoffView, RunPick>`: `NotFound` for an invalid id or a missing directory, and the new `RunPick::Unreadable(id, why)` for an existing directory whose record cannot be read, with the text of `read_record`. `detail()` says that the record of that run cannot be read, and why. `read_view` becomes the loader's `.ok()`. `resolve_run` with an id uses the loader, and so does `view_of` in land.rs, so that `merge`, `push` and `discard` say it as well. In `tend_orphan`, check first whether `run.json` exists (`symlink_metadata`, so a link counts as existing). If it does, the directory is not an orphan: push one warning with the id and the read error and return before any lock, git or delete step. Correct the function's doc comment and the "Orphans" item in docs/CONFIGURATION.md: only a directory without a `run.json` is an orphan; one with an unreadable `run.json` is kept, with a warning that names the file.

F2, F3 and F4, as one `fix(oneoff)` commit, because they are one function. Move the verdict from resume.rs into store.rs, next to the loader, as a function of the project directory and the old record. No `resumed_by`, or an invalid id there: it does not block. Read the successor's record with `read_record`, not through the view loader, so that a chain or a cycle of resumed runs is never followed. If it can be read, it blocks unless its `resume_merge` has a failure, or it is finished and has no recorded head. If it cannot be read, it blocks as long as its directory exists: the new run may be starting. The doc comment says why that ends by itself: a failed start clears `resumed_by`, and the scan removes a directory that a killed starter left behind.
Store the verdict as `successor_blocks: bool` on `OneoffView`, filled by the loader and `false` in the test fixtures. `resume_refusal` loses its second parameter and reads the field, which makes `key_plan` and `start` agree; `start` already reads the view again under the land lock. `key_plan` runs on the UI thread and must stay free of file access. Correct the doc comments that describe the parameter. In the "Resume" section of docs/CONFIGURATION.md extend the sentence on a successor that failed its resume merge: one that ended without a recorded head, for example because the clone failed or no budget was left, does not block either, and one that is still starting does.

F12, as `refactor(oneoff)`: delete the unused function and point its test at `run_ids_newest_first`.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib oneoff >"$log" 2>&1 && rtk bypass grep -cE '(the_key_plan_asks_whether_the_successor_still_stands_for_the_run|an_unreadable_run_is_named_with_its_reason) ... ok' "$log"  # [HEAD=0 EXPECT==2 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test oneoff_e2e -- resume recycle_an_orphan >"$log" 2>&1 && rtk bypass grep -c 'a_resume_that_fails_before_its_session_does_not_strand_the_old_run ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test ui_thread_blocking_guard</automated>
    <automated>test "$(rtk bypass grep -cF 'fn latest_run_id' src/oneoff/store.rs)" = 0  # [HEAD=1 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>The CLI and the TUI use one verdict on a resumed run. No code path deletes a run directory whose `run.json` exists but cannot be read, and every verb with a run id says why it refuses. Three commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F6, F5, F11: the leftover branch, the last message and the newest todos are not lost</name>
  <files>src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/recycle.rs, src/oneoff/store.rs, src/oneoff/session.rs, src/oneoff/todos.rs, src/state_reader/owner_items/todos.rs, src/task_cli.rs, src/inbox_cli.rs, src/action.rs, src/app.rs, src/ui/screens/mod.rs, src/ui/screens/oneoff.rs, src/ui/screens/render_escape_guard.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md, docs/SCRIPTING.md</files>
  <behavior>
    oneoff_e2e.rs:
    - Extend `a_run_lands_into_the_dispatch_branch_and_its_clone_is_slimmed` and `a_merge_commit_lands_into_a_dispatch_branch_that_is_not_checked_out`: after the landing `gsd-oneoff/<id>` is gone, `tracked_branch` is null and `tracking_note` is `deleted after landing`. Today the branch is still there.
    - `a_tracked_branch_that_cannot_be_deleted_is_shown_and_deleted_later`: with `gsd-oneoff/<id>` checked out in a linked worktree the landing succeeds and says that the branch was not deleted; `task status` prints the branch together with the reason. Then remove the worktree, set `tracking_note` in `run.json` back to null (the record an older version left) and run `task list`: the branch is gone and the status says `none (deleted after landing)`.
    store.rs:
    - `branch_state` of a landed record with a tracked branch and a note is `Tracked` with that note. Without a note it stays `Gone`, as the existing test on an old record says.
    session.rs:
    - `a_request_the_session_did_not_take_keeps_what_the_user_asked`: the refusal of a message carries its text, that of a soft cap its amount, both with the reason "the session ended"; a request that could not be parsed keeps the parse error as the reason.
    todos.rs:
    - `the_newest_todos_are_listed_and_the_older_ones_counted`: with `MAX_TODOS` + 5 files the list has the newest `MAX_TODOS` in name order, and `older` is 5.
    ui/screens/oneoff.rs:
    - The picker shows `5 older not listed` for such a list, and nothing of the kind when none is left out.
  </behavior>
  <action>
F6, as `fix(oneoff): delete the tracked branch whatever is checked out`. Give `delete_tracked_branch_after_landing` and `clear_tracking_after_landing` the branch the run landed in, and pass it from the three callers (planner finding 6). After the existing check that the tracked branch points at the head, check with `merge-base --is-ancestor` that `refs/heads/<target>` contains the head; if not, leave the branch and say so. Then delete with `git branch -D`: git's own check compares with the checked-out branch, which is the wrong one here, and unlike a plain ref delete the command still refuses a branch that a worktree has checked out. When the branch stays, `clear_tracking_after_landing` also stores the line in `tracking_note`.
`BranchState::Tracked` gets a `note: Option<String>`. `branch_state()` returns it for a landed record that has a tracked branch and a note; for a run that has not landed the note is `None`. `task status` appends the note in parentheses. The TUI summary shows it instead of the hint on `git branch --no-merged`, which is wrong for landed work. Both escape it, as they do the name.
In `tidy_finished`, under the lock it already holds, read the record again. If a landing put the work on a branch and `tracked_branch` is still set, call `clear_tracking_after_landing` with the branch of the latest such landing, resolved through `recorded_branch` (item 261223-oad), write the record when it changed, and report a deleted branch as one line `<id>: deleted its tracked branch`. All other runs start no git process here.
In docs/CONFIGURATION.md correct the two paragraphs on the deletion after a landing (the check, the reason in `tracking_note`, the retry by the scan) and the last sentence of "Tracked branches".

F5, as `fix(oneoff)`. Put the mapping from a request that was not taken to its refusal (kind, text, amount, reason) into one small function in session.rs. `Supervisor::finish` uses it for everything that is still in the inbox; keep the loop over the closed inbox that item 261223-oad put there. Let `refused` also take an amount, and pass it where `handle` refuses a soft cap: that refusal loses the amount in the same way.

F11, as `fix(oneoff)`. `list_pending` returns `PendingTodos { todos: Vec<PendingTodo>, older: usize }`: the newest `MAX_TODOS` by file name, still in ascending order, and how many older ones were left out. Only the listed files are opened. `pending_paths` returns all paths. `todo_stats` counts at most `MAX_TODOS` and reads the ages of the first `MAX_TODOS`, which are the oldest, so the inbox shows what it shows today. Carry the new type through `Action::OneoffTodosListed` and the view cache. The picker draws `N older not listed` in its hint style above the rows. `inbox_cli` takes the `todos` field. Correct the module docs of both todos.rs files, and say in docs/SCRIPTING.md that `projects[].todos` holds the newest 200.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- oneoff owner_items render_escape one_off >"$log" 2>&1 && rtk bypass grep -cE '(a_request_the_session_did_not_take_keeps_what_the_user_asked|the_newest_todos_are_listed_and_the_older_ones_counted) ... ok' "$log"  # [HEAD=0 EXPECT==2 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test oneoff_e2e -- lands tracked already_landed slimmed_ recycle_ resume_chain task_send discard >"$log" 2>&1 && rtk bypass grep -c 'a_tracked_branch_that_cannot_be_deleted_is_shown_and_deleted_later ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test spawn_seam_guard --test ui_thread_blocking_guard</automated>
    <automated>rtk bypass grep -cF 'older not listed' src/ui/screens/oneoff.rs  # [HEAD=0 EXPECT>=2 @f3e36f3e]</automated>
  </verify>
  <done>Each behavior above holds. A landed run ends without its tracked branch or says why it is still there, also for records an older version wrote. Three commits.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| agent's stream → host | usage, model ids and rate limits decide the spend that is shown, stored and used for later budgets |
| run directory → cleanup | a record that cannot be read must not lead to a delete |
| landing → user's repository | a branch is deleted without git's own merged check |
| git's error text and typed messages → terminal | they are stored and shown later |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oai-01 | T | `delete_tracked_branch_after_landing` | medium | mitigate | delete only a branch that points at the recorded head and whose head is in the landed branch; a branch checked out in a worktree is refused by git (Task 3) |
| T-oai-02 | T | `tend_orphan` | medium | mitigate | a directory with a `run.json` is never treated as an orphan (Task 2) |
| T-oai-03 | D | second resume | medium | mitigate | a successor that is still starting blocks, so two paid sessions never continue the same work; judged again under the land lock (Task 2) |
| T-oai-04 | D | spend estimate | low | mitigate | whole-id match in the price table; the reported total replaces the estimate; the agent's own hard ceiling is unchanged (Task 1) |
| T-oai-05 | R | queued requests at the end of a session | low | mitigate | text and amount are kept in `injections.jsonl` (0600, host-only) (Task 3) |
| T-oai-06 | S | stored reasons on the terminal | low | mitigate | the note and the read error pass the same escaping as the other record fields (Tasks 2 and 3) |
| T-oai-SC | T | cargo installs | low | accept | no dependency is added |
</threat_model>

<verification>
Once, after the three tasks:

1. `cargo fmt --check`
2. `heavy cargo clippy --locked --all-targets -- -D warnings`
3. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: stream.rs, resume.rs, the records in store.rs and todos.rs build on Windows, and a release has failed on a Windows-only dead-code warning before.
4. `git status --short` shows nothing of yours.

The full test suite belongs to the coordinator.
</verification>

<success_criteria>
- All 13 findings are fixed at their cause, or skipped in the SUMMARY with the reason why they no longer apply. The SUMMARY lists each with its commit and test.
- The F1 test was seen failing before the fix; the SUMMARY quotes the assertion.
- Existing tests keep their assertions, except where a finding changes the asserted value or the signature; name those in the SUMMARY.
- The docs match the behavior.
</success_criteria>

<output>
Create `.planning/quick/261223-oai-fix-the-13-verified-review-findings-in-src-oneoff-review-fin/261223-oai-SUMMARY.md` when done
</output>
