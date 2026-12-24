---
quick_id: 261223-oab
mode: quick-batch
phase: quick-261223-oab
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/launcher/push/planted.rs
  - src/launcher/push.rs
  - src/state_reader/git_ops.rs
  - src/oneoff/launch.rs
  - src/oneoff/land.rs
  - src/oneoff/recycle.rs
  - src/oneoff/resolve.rs
  - src/oneoff/prompt.rs
  - src/oneoff/runtime.rs
  - src/oneoff/store.rs
  - src/task_cli.rs
  - tests/spawn_seam_guard.rs
  - tests/oneoff_e2e.rs
  - docs/CONFIGURATION.md
  - docs/DRIVER-SANDBOX.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a pointer or config file added at the root of a clone's .git is a git-relevant finding, and a run whose clone has such a finding is settled without a single git call in that clone. The same guard protects `driver push`."
    - "F1: every production git call in src/ goes through a hardened builder or is a named exception, and a test fails when one does not."
    - "F2: a fresh run with a budget below $0.25 starts its session; only a remainder left by a resume merge that spent money is refused."
    - "F3: a stop that arrives after the landing succeeded says that the work landed and where."
    - "F4, F5: one text cleaner, one git wrapper for agent-written clones and one place that turns a slim outcome into report lines."
    - "F6: an interrupted slim is finished by a later scan, also for a crash-recovered run without a landing and for a clone with read-only directories."
    - "F7: a resolver clone is judged against its own attempt's baseline."
    - "F8: a scan that ages nothing out starts no git process for retention."
    - "F9: the sensitive-path warning of a merge landing covers what the resolver changed, and a resolved landing prints the command to review it."
    - "F10: a conflicted file whose name is not UTF-8 ends the landing before a resolver session spends money."
    - "F11: the checkout and the merge of a landing, and the merge of a resume, get 300 s."
  artifacts:
    - path: src/launcher/push/planted.rs
      provides: "Root commondir, config.worktree and alternates in the snapshot and the findings"
      contains: ".git/commondir"
    - path: src/launcher/push.rs
      provides: "git_in_clone, the one wrapper for agent-written clones"
      contains: "GIT_NO_LAZY_FETCH"
    - path: src/state_reader/git_ops.rs
      provides: "GIT_HARDENING and one builder for all project reads"
      contains: "GIT_HARDENING"
    - path: src/oneoff/recycle.rs
      provides: "Slim that can be interrupted at any point"
      contains: "work.removing"
    - path: tests/spawn_seam_guard.rs
      provides: "Guard over every host-side git call"
      contains: "every_host_git_call_goes_through_a_hardened_builder"
  key_links:
    - from: src/oneoff/launch.rs
      to: src/oneoff/land.rs
      via: "settle_work returns on git_relevant_planted findings before the first push::git_in_clone"
    - from: src/launcher/push.rs
      to: src/state_reader/git_ops.rs
      via: "both builders use the one GIT_HARDENING constant"
    - from: src/oneoff/recycle.rs
      to: src/oneoff/land.rs
      via: "clone_preserved judges a resolver clone with git_relevant_planted(attempt dir, clone)"
    - from: src/oneoff/resolve.rs
      to: src/oneoff/land.rs
      via: "landed() feeds sensitive_warning from landed_paths(project, tip, merge)"
---

<objective>
Fix the 11 verified review findings on one-off runs (review findings set 14): 1 Blocker, 10 Minor.

Purpose: host git must not trust a clone that a sandboxed agent wrote, and the landing, stop and cleanup paths must say and do what they promise.
Output: the fixes with tests, in small commits; two docs corrected. No version bump, tag, push or release.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/launcher/push/planted.rs
@src/oneoff/recycle.rs
@src/oneoff/resolve.rs

<planner_findings>
Checked at f3e36f3e: all 11 findings still apply, none is skipped. Line numbers are from that commit. What the code adds to the findings:

1. `settle_work` (launch.rs 1152) counts the findings first but only uses the count after its git reads. With the early return, `head`, `commits` and `changed_files` stay unset for such a run. `merge`, `push` and `resume` then refuse with "the run has no recorded head", which no longer names the reason, so merge and push must add the tracking note.
2. The five direct git calls in `git_ops.rs` are `head_sha`, `is_dirty`, `load_git_log`, `load_commit_detail` and `load_diff_stat`. `git_ops.rs` also builds on Windows; `src/launcher` and `src/oneoff` build on Linux and macOS only. A constant that both sides share therefore lives in `git_ops.rs`.
3. Deliberate exceptions for the guard: the user's own `git merge --ff-only` in the user's own project (`merge_locked` in land.rs, `fast_forward` in resolve.rs; hooks are wanted there), `git init` (`create_project_within`), and the read of the user's own git configuration from `/` (`git_config_value` in home.rs).
4. `slim_locked` refuses a run without a landing when `require_landing` is true, and the scan always passes true. A crash-recovered run has no landing, so returning the pruned note from `leftover_slim_note` alone would not finish its slim.
5. The attempt dirs under `land/` have the same interruption problem as the run's clone: a half-deleted `land/<n>/work` is judged again and kept.
6. `resume_merge` is also set by a clean merge that cost nothing, so "a resume merge exists" is not the right test for F2. "The record already has spend" is.
7. There is a sixth copy of the text cleaner in `fit` (store.rs 520).
8. `resolve_conflicts` is the shared entry of both merge directions, so the F10 check at its top covers both before any budget is spent.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- `Snapshot::VERSION` stays 1. A baseline from before this change that already had one of the new files reports it as created: that refuses, it never allows. Raising the version would drop old baselines to strict mode, which compares no file contents. Sibling item 261223-oah extends the snapshot further and decides about the version there.
- A stop that finds the work landed exits 0, like a stop of a run that is not running.
- A clone half-deleted by an older version (still named `work`) stays kept with its warning. Deleting a clone nobody can judge is the worse mistake, and `task land discard` removes it.
- Existing legacy lines on stderr in land.rs and resolve.rs stay; sibling item 261223-oad owns them.
</decisions>

<executor_constraints>
- Run unattended. Work in your own worktree with its default target folder.
- This repository is public. In code, comments, test names, commits and the SUMMARY, describe F1 factually and briefly: which files the guard covers and that a clone with findings is not read. No walkthrough of how it could be used, no private paths or projects. Call the source "review findings".
- F1: write each test first, run it, see it fail, and put the failing assertion into the SUMMARY. The other tests: first where practical.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass. Only the targeted tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1 end to end: the guard sees the files, settling stops on a finding, every host git call is hardened</name>
  <files>src/launcher/push/planted.rs, src/launcher/push.rs, src/state_reader/git_ops.rs, src/oneoff/launch.rs, src/oneoff/land.rs, src/oneoff/recycle.rs, src/oneoff/resolve.rs, tests/spawn_seam_guard.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    planted.rs, on the existing `fixture()`:
    - `a_root_commondir_is_a_finding_with_and_without_a_baseline`: with a baseline a git-relevant `Created` for `.git/commondir`; in strict mode a `WorktreePointer` for it; in both modes the exec keys of the config in the directory it names are findings too.
    - `a_root_worktree_config_and_alternates_are_compared_with_the_baseline`: both files created or changed after the baseline are git-relevant, exec keys in `.git/config.worktree` are listed in both modes, and a file that was there at the baseline and did not change is no finding. Alternates alone are no finding in strict mode.
    recycle.rs tests (its `fixture()` has a project, a clone and a baseline):
    - `settling_a_clone_with_a_finding_records_nothing_from_it`: a commit on the run's branch plus a changed `.gitattributes`; after `settle_work` head and commits are `None`, `changed_files` is empty, no branch is tracked and `tracking_note` contains "planted". Fails today because the head is recorded.
    push.rs:
    - `a_clone_read_never_fetches_lazily_and_a_project_read_still_may`: through a `-c alias.` command that prints the variable, `git_in_clone` has GIT_NO_LAZY_FETCH=1 and `git_in` does not have it.
    git_ops.rs:
    - `a_dirty_check_does_not_run_the_repositorys_fsmonitor`: same shape as the existing push.rs test `the_hardened_prefix_reaches_the_process_a_launcher_git_starts`, through `is_dirty`. Fails today.
    spawn_seam_guard.rs:
    - `every_host_git_call_goes_through_a_hardened_builder`: fails today and names the five functions of planner finding 2.
    oneoff_e2e.rs:
    - extend `recycle_a_crashed_run_with_a_planted_file_keeps_its_clone`: `head` is null, and `task land merge` of that run exits 1 with "planted" in its message.
  </behavior>
  <action>
Three commits, in this order.

Commit 1, `fix(launcher)`: the guard records the root pointer files. In `record_root_git`, when the root `.git` is a directory, record `.git/commondir`, `.git/config.worktree` and `.git/objects/info/alternates` in `git_entries` if they are present, before the worktrees listing (which returns early when there are none). Give them their own arm in `entry_change`: commondir and alternates give the generic finding for every change, removal included, and are not parsed as configs; config.worktree gives the generic finding and, unless removed, goes to `trees`. Add `.git/config.worktree` to `config_paths` and `is_config_path`, so strict mode scans it and its includes are recorded. In `strict_pointers` a root commondir is always a finding, whatever it names, because a main checkout never has one. Extend the block at the end of `findings` that reads the config of a foreign worktree commondir to the root commondir, in either mode. Leave `Snapshot::VERSION` alone. In docs/DRIVER-SANDBOX.md add the three files to the "After every launch" paragraph.

Commit 2, `fix(oneoff)`: a clone with findings is not read. In `settle_work`, when `git_relevant_planted` returns anything, set `tracking_note` to say how many git-relevant planted findings there are and that the clone was not read or tracked, and return before the first git call. Remove the later branch that became unreachable and correct the doc comment and the inline comment, which promise a gate. In land.rs, the refusals of `merge_locked` and `push` for a finished run without a head append the record's `tracking_note` when there is one; `merge_decision` itself stays pure. In push.rs add `pub(crate) fn git_in_clone(dir: &Path, args: &[&str], budget: Duration) -> GitRun`: `-C <dir>`, the mirror-only environment plus GIT_NO_LAZY_FETCH=1. Do not put that variable into `git_call` or `MIRROR_ONLY_ENV`: `git_call` also serves the user's project, which may be a partial clone and needs lazy fetch. Say in its doc comment that older git ignores the variable, so the planted-file gate stays the real protection. Delete `git_read` (launch.rs), `clone_git` (recycle.rs) and `wgit` (resolve.rs) and call `git_in_clone` with the budget each used until now, 30 s everywhere (this is half of F5; Task 3 raises three of the budgets). Drop budget constants that become unused. In docs/CONFIGURATION.md, "Tracked branches" and "Dead runs", state that nothing is read from a clone with a planted finding, so the run has no recorded head or commit count and only `discard` is left.

Commit 3, `fix(state-reader)`: one hardened builder. Move the `GIT_HARDENING` constant with its doc comment from push.rs to git_ops.rs as `pub(crate)` and import it in push.rs; its test there stays. `git_read_command` puts the constant in front of its other arguments. `head_sha` and `is_dirty` use `git_read_raw`. The three async readers build their command with `git_read_command` and wrap it with tokio's `Command::from`, keep awaiting `output()`, and keep their arguments. Keep the edit this small: sibling item 261223-oac builds the worktree checks and further flags on this same builder. Correct doc comments that say `-C` or the flags are used only in part of the module.
Then the guard in tests/spawn_seam_guard.rs, in that file's style. Over the production region of every source file (before `test_region_start`, comments dropped, lines joined so that a call split over lines is found), find each process start whose program is the literal git: the standard and tokio command constructors, `host_command` and the `run_...` helpers of process.rs. Name the enclosing function and compare with a declared table of (file, function, reason): the three functions in push.rs that go through `git_call`, `git_read_command`, and the exceptions of planner finding 3. Fail in both directions, as the spawn allowlist does. For the hardened entries also assert that the function body names `git_call(` or `GIT_HARDENING`. Add a control arm that feeds the scan a synthetic file with a one-line and a split call and expects both to be reported.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- launcher::push oneoff::recycle state_reader::git_ops</automated>
    <automated>heavy cargo test --test spawn_seam_guard --test async_blocking_guard --test launcher_push</automated>
    <automated>heavy cargo test --test oneoff_e2e -- recycle_</automated>
    <automated>test "$(rtk bypass grep -rhoE 'fn (wgit|clone_git|git_read)\(' src/oneoff | wc -l)" -eq 0 # [HEAD=3 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>The tests above pass and the F1 ones were seen failing first. The guard lists exactly the declared functions. No host git call runs in a clone with git-relevant findings. Three commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F5 to F8: the cleanup scan finishes what it started, judges fairly and stays cheap</name>
  <files>src/oneoff/recycle.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - `an_interrupted_slim_is_finished_by_a_later_scan`: a record with `pruned` set and no landing, whose dir holds a partly deleted `work.removing` and one more entry that is not kept: `leftover_slim_note` returns the pruned note, `slim_locked` with `require_landing` true returns `Slimmed`, and only kept entries remain. With nothing left over the note is `None`.
    - `a_pruned_run_with_an_intact_clone_is_judged_again`: `pruned` set, `work` present with a commit that is in no project branch: `Kept`, nothing deleted.
    - `a_clone_with_a_read_only_directory_is_removed`: a 0555 directory with a file in it goes, and the target of a symlink inside the clone keeps its mode.
    - `a_resolver_clone_is_judged_against_its_own_baseline`: the project switches to another branch between the run's clone and the land clone, so their configs differ. The land clone goes, once without and once with a baseline in its attempt dir. Fails today.
    - `only_old_or_surplus_records_are_checked_for_a_branch`: the predicate is false at rank 0 with age 1 and at the exact limit of 30 days, true at 31 days and at rank 50.
    - the existing `leftover_slim_note`, `retention_picks` and resolver-clone tests stay green.
    - e2e `recycle_an_interrupted_slim_is_finished_by_the_next_scan`: after a crashed run was recovered and slimmed, put a `work.removing` directory back into its dir; the next `task list` removes it.
  </behavior>
  <action>
Two commits: `fix(oneoff)` for F6 and F7, `refactor(oneoff)` for F5 and F8 (or `perf` for F8 if you split it).

F6. Add a private constant for the name `work.removing` in recycle.rs and a helper that sets a clone aside: remove an older leftover of that name, then rename the clone to it in the same directory. In `slim_locked` call it directly after `write_record` succeeded, before the tail cuts, so that from then on `work` is either whole and still to be judged, or gone. Delete the renamed directory where the clone is deleted today. If the process dies in between, the retry finds no `work`, judges nothing, and the top-level allowlist sweep removes the rest. Adjust the comment there about the baseline. Use the same set-aside in `slim_attempt` and in `tidy_finished` for `land/<n>/work`, and let `tidy_finished` remove a leftover `work.removing` of an attempt without judging it.
Pull the allowlist of the sweep into one predicate and use it both in the sweep and in a check whether the run dir holds anything else. `leftover_slim_note` takes that answer instead of "clone present": with `pruned` set it returns the pruned note when something is left over and `None` otherwise, before it looks at landings; without `pruned` it behaves as today. `tend_run` reads the directory for it only when `pruned` is set. In `slim_locked` a record that is already pruned satisfies `require_landing`. A clone still named `work` goes through `clone_preserved` in every case.
In `remove_entry`, when removing a directory tree fails with permission denied, give every real directory in it u+rwx (decide with `symlink_metadata`, never go through a link) and retry once. Let `remove_run_dir` delete through `remove_entry` as well, so orphans and aged-out records get the same treatment.

F7. Pass the attempt dir, not the run dir, as the baseline directory to `clone_preserved` in `slim_locked` and in `tidy_finished`. Say in the doc comment of `clone_preserved` that the directory is the one that holds the clone's own baseline, and rename the parameter accordingly. An attempt without a baseline is judged in strict mode, which passes for a plain clone.

F5. Add `RecycleReport::note_slim(&mut self, id: &str, outcome: SlimOutcome)` with the three arms and use it in `tend_run`, `tend_contained` and `recover_dead`. The git wrapper half is done in Task 1. Leave the merge steps as they are.

F8. In `age_out` compute the age and the rank (the position in the newest-first list of finished runs) first and call `ref_commit` only when the record is old enough or beyond the count, through a small pure predicate; every other record gets `clean: false`. `retention_picks` and its tests stay unchanged, and the check under the lock stays.

docs/CONFIGURATION.md, "Cleanup and recovery": a slim that was cut short is finished by the next scan wherever it stopped, also for a recovered crashed run; the clone is renamed to `work.removing` before it is deleted. Correct the module header of recycle.rs only where it is no longer true.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- oneoff::recycle</automated>
    <automated>heavy cargo test --test oneoff_e2e -- recycle_ slimmed_ already_landed_ resume_chain_</automated>
    <automated>test "$(rtk bypass grep -hoE 'SlimOutcome::Slimmed \{ notes' src/oneoff/recycle.rs | wc -l)" -eq 1 # [HEAD=3 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>An interrupted slim ends on the next scan at every stopping point, no unpreserved commit is ever deleted, an unrelated config difference no longer keeps a resolver clone, and an idle scan starts no git process for retention.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F2, F3, F4, F9, F10, F11: landing, stop and budget say and do the right thing</name>
  <files>src/oneoff/launch.rs, src/oneoff/resolve.rs, src/oneoff/land.rs, src/oneoff/prompt.rs, src/oneoff/runtime.rs, src/oneoff/store.rs, src/task_cli.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    launch.rs:
    - `a_small_budget_is_refused_only_after_a_resume_merge_spent_some`: (0.2, nothing spent) gives 0.2; (10, 1.5) gives 8.5; (10, 9.9) is refused with the resume-merge message.
    - `a_stop_that_finds_the_landing_done_says_so`: hold the land lock on a temp run dir whose `run.json` gained a Merged entry that the passed view does not have yet; `stop_landing` with a zero wait returns the landed outcome with the branch. The same for AlreadyLanded. With no new entry it returns `LandingRequested`, whose message says that the landing ends at its next check and makes no promise. A new Pushed entry does not count.
    resolve.rs:
    - `a_name_that_is_not_utf8_is_never_clean`: `first_unresolved` with a name that contains U+FFFD returns the hand-resolve message although no such file exists.
    - `an_unreadable_land_clone_is_never_clean`: `first_unresolved` on a missing directory returns an error.
    land.rs:
    - `the_landed_paths_include_what_only_the_merge_commit_changed`: a real repository with a merge commit that also edits a file under `.github/`; the helper lists it, and `sensitive_warning` names it.
    oneoff_e2e.rs:
    - extend `a_conflicting_merge_is_resolved_by_the_agent_and_lands`, or add a variant with a resolver that also writes `.github/workflows/x.yml`: stdout has the `review it: git diff` line with the merge commit, and the variant has the sensitive-path warning.
  </behavior>
  <action>
One commit per finding or closely related pair, `fix(oneoff)`; F4 is `refactor(oneoff)`.

F2. Move the budget step of `run_session` into a pure function of the run's budget and what the record already spent. Nothing spent: the full budget, whatever its size (`validate` guarantees it is above 0). Something spent: the remainder, refused below `MIN_RESOLVER_BUDGET_USD` with today's message. See planner finding 6 for why spend, not `resume_merge`, decides. Adjust the sentence about $0.25 in the resume section of docs/CONFIGURATION.md to that.

F3. In `stop_landing` remember how many `landed` entries the view has before the request. When the lock is free, and at the deadline, read the record again (`read_record`) and look for an entry after that count whose kind `puts_work_on_target`. If there is one, return a new `StopOutcome` variant with the run id, the kind and the branch; its message says the landing finished before the request took effect and names the branch. An unreadable record counts as no new entry. `LandingStopped` says "nothing new landed", which also holds when the lock was only held by the cleanup of an earlier landing. `LandingRequested` says the landing was asked to stop, kill or pause and ends at its next check. In task_cli.rs only `LandingStopped` keeps the "stopped the landing" prefix; the other two print their message after `task stop:`. All three exit 0. The TUI shows `message()` already. Add one sentence to the landing part of the stop section in docs/CONFIGURATION.md.

F4. Replace the closures in `build_resume` and `resolver` (prompt.rs), `clean` (launch.rs) and `one_line` (runtime.rs) with `merge::clean_text`, and let `fit` in store.rs clean through it before it shortens. Results stay the same.

F9. Add `pub(crate) fn landed_paths(project, from, to) -> Option<Vec<String>>` to land.rs: hardened git in the project, `diff --name-only -z` with the no-ext-diff, no-textconv, no-color and no-renames flags that `merge_diff_args` uses, within `DIFF_BUDGET`, each path through `clean_text`; `None` when git fails. In `landed()` in resolve.rs feed `sensitive_warning` with the paths from the target tip to the merge commit, which is the merge against its first parent, and fall back to the run's recorded list on `None`. For a resolved landing add the line `review it: git diff <merge>^1 <merge>` with the short commit id after the landed line. Correct the comment above the parent check in `attempt`: the check proves the parents, not that somebody reviewed the content. Do not change the fast-forward landing: sibling item 261223-oad reuses this helper there. In docs/CONFIGURATION.md say that for a merge landing the warning covers everything the merge brings in, the resolver's edits included, and mention the review line.

F10. One helper returns `file name is not UTF-8; resolve this merge by hand` when a name contains U+FFFD. Call it at the very top of `resolve_conflicts`, before the budget, and in `first_unresolved` for each name before the file lookup. In `first_unresolved` a failing `canonicalize` of the clone returns an error text instead of `None`, which means clean.

F11. Pass `MERGE_BUDGET` for the checkout of the target branch and the merge in `attempt`, and for the merge in `merge_master_into_run`. All other calls keep 30 s. No test: the constant and the three calls are the change.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- oneoff:: task_cli</automated>
    <automated>heavy cargo test --test oneoff_runtime_seam_guard --test spawn_seam_guard --test async_blocking_guard</automated>
    <automated>heavy cargo test --test oneoff_e2e -- merge resolver resolved resume landing conflict</automated>
    <automated>test "$(rtk bypass grep -rhoF "is_control() { ' ' }" src/oneoff | wc -l)" -eq 1 # [HEAD=6 EXPECT==1 @f3e36f3e]</automated>
    <automated>test "$(rtk bypass grep -hoE 'MERGE_BUDGET' src/oneoff/resolve.rs | wc -l)" -eq 5 # [HEAD=2 EXPECT==5 @f3e36f3e]</automated>
  </verify>
  <done>Each behavior above holds, the messages are true in both outcomes, and one text cleaner is left in src/oneoff.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| sandboxed agent → host git | the agent writes the clone, including its `.git`; the host reads it after the run |
| project folder → TUI reads | the TUI runs read-only git in project folders a driver may write to |
| conflict resolver → user's branch | a merge commit made by an agent is fast-forwarded into the user's branch |
| file names from git → host checks | a lossy decoded name can miss the real file |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oab-01 | E | `planted.rs` | critical | mitigate | record root commondir, config.worktree and alternates; a root commondir is a finding in strict mode too (Task 1) |
| T-oab-02 | E | `settle_work` | critical | mitigate | return before the first git call when the gate has findings (Task 1) |
| T-oab-03 | E | git wrappers for clones | high | mitigate | `git_in_clone` with the host configuration off and lazy fetch off (Task 1) |
| T-oab-04 | E | `git_ops.rs` | high | mitigate | all project reads through one hardened builder, held by a guard test (Task 1); worktree checks follow in sibling item 261223-oac |
| T-oab-05 | T | cleanup scan | high | mitigate | only a clone that was judged and renamed is deleted without a second look; a clone still named `work` is always judged; chmod never follows a link (Task 2) |
| T-oab-06 | R | resolved landing | medium | mitigate | the warning is computed from the landed diff, and the output names the command to review it (Task 3) |
| T-oab-07 | T | conflict-marker check | medium | mitigate | unreadable names and an unreadable clone fail closed (Task 3) |
| T-oab-08 | E | planted files the guard does not record | low | accept | hooks, fsmonitor and the pager are off on every call, and the exec-key scan stays; documented residual risks are unchanged |
| T-oab-SC | T | cargo installs | low | accept | no dependency is added |
</threat_model>

<verification>
Once, after the three tasks:

1. `cargo fmt --check`
2. `heavy cargo clippy --locked --all-targets -- -D warnings`
3. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: `git_ops.rs` builds on Windows, and a release has failed on a Windows-only dead-code warning before.
4. `git status --short` shows nothing of yours.

The full test suite belongs to the coordinator.
</verification>

<success_criteria>
- All 11 findings are fixed at their cause; the SUMMARY lists each with its commit and test, or the reason why it has none (F11).
- The F1 tests were seen failing before the fix.
- Existing tests keep their assertions, except where a finding changes the asserted text or signature; name those in the SUMMARY.
- The docs match the behavior.
</success_criteria>

<output>
Create `.planning/quick/261223-oab-fix-the-11-verified-review-findings-in-src-oneoff-review-fin/261223-oab-SUMMARY.md` when done
</output>
