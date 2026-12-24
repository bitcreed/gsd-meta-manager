---
quick_id: 261223-oad
mode: quick-batch
phase: quick-261223-oad
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/oneoff/land.rs
  - src/oneoff/resolve.rs
  - src/oneoff/recycle.rs
  - src/oneoff/launch.rs
  - src/oneoff/inbox.rs
  - src/oneoff/session.rs
  - src/oneoff/mod.rs
  - src/oneoff/runtime.rs
  - src/launcher/push.rs
  - src/ui/screens/oneoff.rs
  - src/task_cli.rs
  - tests/oneoff_e2e.rs
  - docs/CONFIGURATION.md
autonomous: true
requirements: [QUICK-261223-oad]
must_haves:
  truths:
    - "Discarding a run whose branch is checked out in the project or in any linked worktree is refused, names the path and changes nothing"
    - "While a run is pushed, a merge, discard, slim or resume of it is refused; while one of those runs, a push is refused; no landing entry in run.json is overwritten"
    - "Asking to stop a push says that a push cannot be stopped"
    - "A landing never advances the checked-out branch without its working tree, also when a tag has the branch's name; a run recorded as heads/<branch> still lands"
    - "The sensitive-path warning after a landing covers everything the landing changed on the target branch; the merge prompt covers the runs that the run continues"
    - "Agent and editor files that can start programs or steer an agent count as sensitive"
    - "A message sent after the session ended is refused at once, and one that was already queued is recorded as refused"
    - "land.rs and resolve.rs write nothing to stderr; what they printed is in the returned message"
  artifacts:
    - path: src/oneoff/land.rs
      provides: "checked_out_at, take_push_lock, push_in_progress, recorded_branch, landed_warning, chain_changed_files"
      contains: "fn landed_warning"
    - path: src/launcher/push.rs
      provides: "head_branch, the one reader of the branch HEAD points at"
      contains: "fn head_branch"
    - path: src/oneoff/recycle.rs
      provides: "checked_run_dir, shared by the cleanup and discard"
      contains: "fn checked_run_dir"
    - path: src/oneoff/inbox.rs
      provides: "close, which ends an inbox and hands back what was queued"
      contains: "pub fn close"
  key_links:
    - from: src/oneoff/session.rs
      to: src/oneoff/inbox.rs
      via: "Supervisor::finish refuses everything inbox::close returns"
      pattern: "inbox::close"
    - from: src/oneoff/resolve.rs
      to: src/oneoff/land.rs
      via: "a merge landing builds its warning with landed_warning, as a fast-forward does"
      pattern: "landed_warning"
    - from: src/oneoff/launch.rs
      to: src/oneoff/land.rs
      via: "stop_landing asks push_in_progress before it writes a stop request"
      pattern: "push_in_progress"
---

<objective>
Fix the nine verified review findings on landing, pushing and discarding a one-off run
(`src/oneoff/land.rs`) and on its inbox (`src/oneoff/inbox.rs`), each at its root cause.

Purpose: a landing, push or discard must never damage the user's checkout or lose what was recorded,
and what it reports must be complete.
Output: the fixes with their tests, and docs/CONFIGURATION.md in line with them.

**The findings and where they are handled**

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | Discard deletes the run's branch while it is checked out | 1 |
| F6 | Minor | Push and discard run without the land lock | 1 |
| F9 | Nit | Discard repeats the directory checks of the cleanup | 1 |
| F5 | Minor | A tag with the target branch's name makes a landing miss that the branch is checked out | 2 |
| F7 | Minor | Landing code prints to stderr while the TUI owns the terminal | 2 |
| F8 | Nit | The LandOptions doc says the TUI never sets the stop flag | 2 |
| F3 | Minor | The sensitive-path warning leaves out the runs that a resumed run also lands | 3 |
| F4 | Minor | The warning leaves out agent and editor files | 3 |
| F2 | Minor | A message sent while the run is finalizing is accepted and lost | 3 |

All nine were checked against f3e36f3e during planning and still apply.

**Deviation from the review, F3.** It proposed the diff from the merge base to the new tip. For a merge
commit that also lists what the target branch itself changed since the merge base, so the user's own
edits would be reported as the run's. The plan uses the diff from the target's old tip to its new tip.
For a fast-forward the two are the same. For a merge it is exactly what the landing changed, the
conflict resolver's edits included.

**Neighboring items of this batch.** They touch some of the same files; keep out of their parts and
keep edits outside land.rs and inbox.rs small.
- 261223-oab: the hardened git wrappers, the slim handling and the finished-landing wording of
  `stop_landing`. F3 here also covers the warning in resolve.rs `landed()`.
- 261223-oai: what `Supervisor::finish` records about a refused message, and how a tracked branch is
  deleted after a landing.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md

Anchors at f3e36f3e. If an earlier item of the batch moved the code, find it by name.

- land.rs: lock helpers 94-176, `sensitive_paths` / `sensitive_warning` 232-259, `planted_count` 286,
  `record_landing` 505, `parse_worktrees` 565, `checked_out_elsewhere` 585, `resolve_target` 620,
  `update_target` 667, `merge` / `merge_locked` 783-1009, `record_already_landed` 1069, `push` 1194,
  `discard` 1299. Test helpers `tgit`, `two_branch_repo`, `commit_file` 1566-1597.
- resolve.rs: `persist` 243, `land_by_merge` 309, `landed` 413, `attempt` 468 (HEAD read at 485),
  `resolve_conflicts` 882, `fast_forward` 1061 (HEAD read at 1112).
- recycle.rs: `remove_run_dir` 660, `tend_contained` 854, `tidy_finished` 936; the test helper
  `landed_view` 1447 shows how to build an `OneoffView`.
- launch.rs: `stop_landing` 1674. session.rs: `tick` takes the inbox at 559, `finish` at 621.
- launcher/push.rs: `git_capped` 372, `current_branch_and_sha` 511.
- ui/screens/oneoff.rs: `runs` 295, `run_action_key` 476, `merge_warning` 1013; test helpers `three_runs`,
  `list_over`, `render_text` 1479-1524.
- task_cli.rs: `land_main` 1085, the resume output around 768.
- tests/oneoff_e2e.rs: `quick_run` 126, `branch_head` 450, the discard test 562, the inbox test 908, the
  second-landing test 1652. It runs on a fake sandbox and a fake agent.

Two guards limit where code may go: `tests/oneoff_runtime_seam_guard.rs` (only runtime.rs may name the
agent) and `tests/ui_thread_blocking_guard.rs` (no file, process or lock access on the UI thread).
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Discard and push respect the checkout and the land lock (F1, F6, F9)</name>
  <files>src/oneoff/land.rs, src/oneoff/recycle.rs, src/oneoff/launch.rs, src/oneoff/mod.rs, src/ui/screens/oneoff.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - Discard of a run whose branch the project has checked out exits 1 and names the project path. Branch, run directory and HEAD are unchanged. The same holds for a linked worktree, which is named instead.
    - After switching back, discard works as before.
    - A push during a landing of the same run exits 1 with "already in progress".
    - A stop request aimed at a push is refused, says that a push cannot be stopped and writes no request file.
  </behavior>
  <action>
**F1, test first.** Add the e2e test `discard_refuses_while_the_run_branch_is_checked_out`: make a run with `quick_run`, switch the project to `gsd-oneoff/<id>`, discard. Expect exit 1, the canonical project path in stderr, the branch still at the recorded head, the run directory present and HEAD resolving to that head. Switch back to main, add a linked worktree on the branch, discard again and expect that worktree's path. Remove the worktree, discard, expect exit 0. Run it on the unchanged code and keep the failure message for the summary.

Then the fix in land.rs. Split `checked_out_elsewhere`: a new `checked_out_at(project, branch)` returns the paths of all worktrees, the project's own included, that have the branch checked out, and keeps the rule that an unreadable listing is an error. `checked_out_elsewhere` filters its result by the own path. In `discard`, when the tracked ref exists, refuse if `checked_out_at` returns any path. The message names the branch and the path, says to check out another branch there first and that nothing was discarded. Ask only when the ref exists: a project that is gone or no longer a repository must stay discardable. Commit test and fix as `fix(oneoff): refuse to discard a run whose branch is checked out`.

**F9.** In recycle.rs split `remove_run_dir` into `checked_run_dir(project_dir, id) -> Result<PathBuf, String>` (`pub(crate)`: id, real directory, canonical parent) and the removal. `discard` calls it before it takes the lock, and later removes the path it returned. Delete the copy of the checks in `discard`.

**F6.** Order in `discard`: view, `checked_run_dir`, land lock, the view again under the lock, not-live check, worktree check, branch, directory. Hold the lock through the removal; `LandLock`'s drop already copes with a vanished file. The separate `landing_in_progress` probe goes away.

Split `push` the way `merge` is split: a `push_locked` that takes the lock, reads the view again and does everything up to and including `record_landing`, and a `push` that calls `slim_run` after the lock was released, because the slim takes it itself. Slim in the same two cases as today (pushed, already pushed), with the same output.

So that a stop can tell a push from a landing, a push takes the lock with the holder id `push:<run-id>` (`take_push_lock`, sharing the body of `take_land_lock`). Add `push_in_progress(run_dir)`: the lock is held and its holder record has that prefix. In launch.rs `stop_landing`, after the check that something is in progress and before the request is written, return an `InvalidRun` error saying that a push of this run is in progress, cannot be stopped and ends by itself.

Word the lock refusal "a landing or push of this run is already in progress"; existing tests look for "already in progress". The run summary in ui/screens/oneoff.rs says "a merge landing of this run is in progress" for a held lock; make that "a landing or push" too. Correct the docs of `LAND_LOCK_FILE`, of the module header's push and discard bullets, and in docs/CONFIGURATION.md the paragraphs on `land.lock`, on `discard` and on stopping a landing.

Tests: extend `a_second_landing_of_the_same_run_is_refused_while_one_is_in_progress` with a `land push` while the resolver waits, and see it fail first (today it gets as far as the missing remote). Add the unit test `stopping_a_push_is_refused_and_writes_no_request` in launch.rs: hold `take_push_lock` on a temp run directory and call `stop_landing`. Commit F9 and F6 together as `fix(oneoff): push and discard hold the run's land lock`.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test oneoff_e2e -- discard while_one_is_in_progress push >"$log" 2>&1 && rtk bypass grep -c 'discard_refuses_while_the_run_branch_is_checked_out ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib oneoff:: >"$log" 2>&1 && rtk bypass grep -c 'stopping_a_push_is_refused_and_writes_no_request ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>The F1 test and the extended landing test failed before their fixes and pass now. Discard has one copy of the directory checks, shared with the cleanup. A push holds the land lock until its landing is recorded. Two commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: One reader of the checked-out branch, and no output behind the TUI (F5, F7, F8)</name>
  <files>src/launcher/push.rs, src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/recycle.rs, src/task_cli.rs, tests/oneoff_e2e.rs</files>
  <behavior>
    - With a tag named like the checked-out branch, `update_target` refuses to move that branch and the ref stays where it was.
    - `head_branch` returns `main` with and without a tag `main`, and nothing on a detached HEAD.
    - `recorded_branch` turns `heads/main` into `main` when no branch `heads/main` exists, and leaves it alone when one does.
    - A merge refused for planted files names them in the refusal itself, each line prefixed `task land merge:` on the CLI.
  </behavior>
  <action>
**F5.** Add `head_branch(dir) -> Option<String>` to launcher/push.rs beside `current_branch_and_sha`. It reads the full symbolic ref of HEAD, without git's short form, and strips `refs/heads/`; a detached HEAD or a ref outside `refs/heads/` gives `None`. The doc comment says why: git lengthens the short form when a tag has the same name. Use it in `current_branch_and_sha` and `merge_locked` (both keep their `plausible_branch` filter), in `update_target`, and in resolve.rs `attempt` and `fast_forward`. No other read of the branch remains in `src/oneoff` or in this file.

Runs dispatched before the fix may have `heads/<name>` recorded. Add `recorded_branch(project, name)` to land.rs: strip a leading `heads/` only when `refs/heads/<name>` as recorded does not exist. Apply it in `merge_locked` to a target that came from the record, never to an explicit `--into`, and in recycle.rs `tend_contained` for the ref lookups, the recorded landing and the messages. There, keep comparing `contained_candidate` with the raw recorded name.

Unit tests in land.rs on `two_branch_repo` with a tag `main`: `a_tag_named_like_the_branch_does_not_hide_that_it_is_checked_out` (see it fail first: today `update_target` moves the ref) and one for `recorded_branch`. The `head_branch` cases can share a test there. Commit as `fix(oneoff): recognize the checked-out branch when a tag has its name`.

**F7.** Nothing in land.rs or resolve.rs may write to stderr: the TUI calls both in its own process, where stderr is the screen. The TUI already joins a returned message's lines with "; " and escapes it.
- `planted_count` returns the findings. In the merge and push refusals, append `planted::render_bounded` as lines `planted: <line>` after the existing reason. `merge_decision` stays pure and keeps its count.
- The credential-scan refusal of a push gets the rendered report after its first line. The report holds file, line and rule, never the secret.
- A record that could not be written (`record_landing`, the fast-forward landing, `record_already_landed`, `discard`, and `persist` in resolve.rs) becomes a `tracing::warn!` plus a line of the returned message. Let `record_landing` and `persist` return that line as an `Option<String>`. A failed landing carries it in its error text. Only the spend write in the middle of `resolve_conflicts` has no message to join; there the warning in the log is enough, because the attempt's end writes the record again.
- In task_cli.rs print an `Err` of `task land` and of `task resume` line by line, each with the verb's prefix, as `Ok` is printed today.

Add the e2e test `a_refused_landing_names_the_planted_files`: after `quick_run`, write a `.gitattributes` with a filter line into the run's `work` directory (as the existing recycle test does), merge, and expect exit 1 and a stderr line that starts with `task land merge:` and contains `.gitattributes`. See it fail first. Commit as `fix(oneoff): return landing details instead of printing them over the TUI`.

**F8.** Correct the doc of `LandOptions::user_stop`: the CLI's signal handlers set it, and so does the TUI, through the flag it keeps per landing in `App::oneoff_landings`, for a hard stop or a kill. The doc of `LandOptions::new` says that its flag is one nothing sets until the caller replaces it. This goes into the F7 commit.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib oneoff:: >"$log" 2>&1 && rtk bypass grep -c 'a_tag_named_like_the_branch_does_not_hide_that_it_is_checked_out ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test oneoff_e2e -- planted land merge slimmed >"$log" 2>&1 && rtk bypass grep -c 'a_refused_landing_names_the_planted_files ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>test "$(cat src/oneoff/land.rs src/oneoff/resolve.rs | rtk bypass grep -v '^ *//' | rtk bypass grep -cF 'eprintln!')" = 0  # [HEAD=7 EXPECT==0 @f3e36f3e]</automated>
    <automated>test "$(cat src/oneoff/*.rs src/launcher/push.rs | rtk bypass grep -v '^ *//' | rtk bypass grep -cF '"--short"')" = 0  # [HEAD=5 EXPECT==0 @f3e36f3e]</automated>
    <automated>rtk bypass grep -c 'App::oneoff_landings' src/oneoff/land.rs  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test launcher_push</automated>
  </verify>
  <done>The tag test and the planted-files test failed before their fixes and pass now. Every read of the checked-out branch goes through `head_branch`. Two commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Complete sensitive-path warnings, and an inbox that closes with the session (F3, F4, F2)</name>
  <files>src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/runtime.rs, src/ui/screens/oneoff.rs, src/oneoff/inbox.rs, src/oneoff/session.rs, src/oneoff/mod.rs, src/oneoff/recycle.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - A landing whose range holds a workflow change of an earlier run warns about it, although the landed run's own file list does not have it.
    - A merge landing does not warn about sensitive files that only the target branch changed.
    - The TUI merge prompt of a resumed run lists the sensitive paths of the runs it continues.
    - `.mcp.json`, `.vscode/tasks.json`, `AGENTS.md` and the agent's instruction file are sensitive, at the root and in subdirectories.
    - Closing an inbox hands back what was queued. The next request fails with "the run's inbox is not ready", although the run still holds its lock. Closing a missing inbox returns nothing.
  </behavior>
  <action>
**F4.** Add `.mcp.json`, `.vscode/tasks.json` and `AGENTS.md` to `SENSITIVE_FILES`. The agent's instruction file comes from a new method `project_instruction_file()` on `AgentRuntime`, beside `project_config_dir()`; `sensitive_paths` matches it like the other files. Extend `sensitive_paths_are_called_out`, with the instruction file taken from the method.

**F3.** In land.rs:
- `chain_changed_files(record, runs: &[OneoffView]) -> Vec<String>`, pure: the union, without duplicates, of the run's `changed_files` and those of the runs it continues, found in `runs` by following `resumed_from`. Accept a link only when the predecessor's `resumed_by` names the run it was reached from, and stop at an id seen before and after `MAX_RESUME_CHAIN` links, as `store::resume_predecessors` does.
- `landed_warning(project, record, old_tip, new_tip) -> Vec<String>`: list the changed paths with `git diff --name-only -z` from the old to the new tip, with rename detection, external diff drivers and textconv off as in `merge_diff_args`, through `push::git_capped` with `NUMSTAT_MAX_BYTES` and `DIFF_BUDGET`, and feed them to `sensitive_warning`. When git fails or the list was cut, add the paths of `chain_changed_files` over `store::resume_predecessors`, and one line that says the list is incomplete and names the `git diff --name-only <old> <new>` to run.
- `sensitive_warning` says "this landing changes" instead of "the run changed", since the resolver's edits and earlier runs count too. It prints at most `MAX_CHANGED_FILES` paths and then `+N more`; the record's cap no longer bounds the list.

Use `landed_warning` at the end of `merge_locked` (the tip and the head) and in resolve.rs `landed` (the tip and the merge commit). In ui/screens/oneoff.rs, `merge_warning` also takes the popup's loaded runs and uses `chain_changed_files`. It must not read files or run git: it is on the UI thread.

Unit tests in land.rs on real repositories: a fast-forward over two commits, the first of which adds a workflow file, with a record that lists only the second's file; and a `--no-ff` merge after the target branch added an `.envrc` of its own, which must not be listed while the run's file is. In oneoff.rs, a test that links two of `three_runs` as a resume chain, puts a workflow path in the predecessor's list, presses `m` and finds it in the prompt; see it fail first. Update the list in docs/CONFIGURATION.md and say what the warning covers. Commit F3 and F4 as `fix(oneoff): warn about every sensitive path a landing brings in`.

**F2.** Give `inbox::take` the directory to read instead of the run directory, and adapt `tick` and the tests. Add the constant `INBOX_CLOSED_DIR` (`inbox.closed`) to mod.rs and `inbox::close(run_dir) -> Vec<Taken>`:
1. Rename `inbox` to `inbox.closed`. A missing inbox returns nothing: resolver sessions have none. If the rename fails for another reason, go on with `inbox` itself.
2. Take from that directory until nothing comes back. `take` reads at most 64 files a call, so loop, but at most 64 times: a file that cannot be deleted would come back forever.
3. Remove the directory; ignore a failure.

The rename comes first so that no request can slip in between the last take and the removal: `put` works with paths below `inbox`, so a request that is half-way through fails in the sender's hands. `Supervisor::finish` iterates over `inbox::close(&self.run_dir)`; leave the loop's body as it is. In `tidy_finished` remove `inbox.closed` next to `inbox`, for a launcher that died in between.

Unit test `a_closed_inbox_hands_back_what_was_queued_and_refuses_the_next_request` in inbox.rs: a run directory whose `run.lock` the test holds under the run's id, one `send_message`, `close`, then a second `send_message`. In the e2e test `task_send_is_delivered_recorded_replayed_and_refused_once_the_run_is_over`, move the check of the inbox's mode before the `send`: the directory now goes away with the session. Add one sentence on the closed inbox to the message paragraph of docs/CONFIGURATION.md. Commit as `fix(oneoff): refuse messages once the session has ended`.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib oneoff >"$log" 2>&1 && rtk bypass grep -c 'a_closed_inbox_hands_back_what_was_queued_and_refuses_the_next_request ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test oneoff_e2e -- task_send inbox attach resume resolved_by</automated>
    <automated>heavy rtk bypass cargo test --locked --test oneoff_runtime_seam_guard --test ui_thread_blocking_guard</automated>
    <automated>rtk bypass grep -c 'landed_warning' src/oneoff/resolve.rs  # [HEAD=0 EXPECT>=2 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo clippy --locked --lib --bins --tests -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>Both landing kinds take their warning from git, and the prompt covers the resume chain without file access. A request after the session's end is refused. The two guards, clippy and fmt are clean. Two commits.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| run's clone → project | Work a sandboxed agent wrote enters the user's repository at a landing |
| clone's file names → terminal | Names chosen by the agent are shown in messages |
| operator → run | Requests reach a live run through its host-only inbox |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261223-oad-01 | Tampering | `sensitive_paths`, `landed_warning` | medium | mitigate | Task 3: the list comes from git over the landed range and includes agent and editor files |
| T-261223-oad-02 | Tampering | `update_target` | medium | mitigate | Task 2: the full ref of HEAD decides whether the target is checked out |
| T-261223-oad-03 | Tampering | `push`, `discard` against a landing | medium | mitigate | Task 1: all hold the land lock and read the record again under it |
| T-261223-oad-04 | Denial of service | `discard` on a checked-out branch | medium | mitigate | Task 1: refused when any worktree has the branch checked out |
| T-261223-oad-05 | Tampering | recursive delete of a run directory | low | mitigate | Task 1: one `checked_run_dir` in front of both deletes |
| T-261223-oad-06 | Spoofing | file names in returned messages | low | mitigate | Task 2: the CLI escapes each line and the TUI the whole message, as today |
| T-261223-oad-07 | Repudiation | requests sent while a run is finalizing | low | mitigate | Task 3: the inbox closes first; what it held is recorded as refused |

No package is installed.
</threat_model>

<verification>
- The verify commands of the three tasks. Give cargo commands a 10-minute limit; one that timed out is not a pass.
- `git status` is clean, and only the files in the frontmatter changed.
- The full suite is the coordinator's.
</verification>

<success_criteria>
- Each finding is fixed, or skipped in the summary with the reason why it no longer applies.
- The summary quotes the failure of each test that was seen failing first: F1, F5, F6, F7 and the F3 prompt.
- docs/CONFIGURATION.md describes the new behavior of discard, push, the land lock, the warning and the inbox.
</success_criteria>

<output>
Create `.planning/quick/261223-oad-fix-the-9-verified-review-findings-in-src-oneoff-review-find/261223-oad-SUMMARY.md` when done
</output>
