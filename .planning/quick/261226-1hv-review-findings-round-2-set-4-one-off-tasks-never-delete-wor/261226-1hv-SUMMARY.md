---
quick_id: 261226-1hv
phase: quick-261226-1hv
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, git, landing, cleanup, discard, quit, tui, cli]
requires: []
provides:
  - "src/oneoff/removal.rs: the one rule that decides about every deletion of a run's work"
  - "one fast-forward for both landing paths that reads the target branch afterwards"
  - "kept clones and folders without a readable record in task list, task status and the TUI"
  - "a quit that waits for running landings and prints their answers"
affects: [task_cli, app, main_loop, "ui::screens::oneoff", docs]
tech-stack:
  added: []
  patterns: ["proof token: only judge() hands out Cleared, only Cleared can delete", "step hooks in tests to stop or kill an operation at each step"]
key-files:
  created: [src/oneoff/removal.rs, src/oneoff/removal_proof.rs, src/oneoff/testing.rs]
  modified: [src/oneoff/land.rs, src/oneoff/recycle.rs, src/oneoff/resolve.rs, src/oneoff/store.rs, src/oneoff/launch.rs, src/oneoff/cancel.rs, src/oneoff/mod.rs, src/task_cli.rs, src/cli.rs, src/main.rs, src/main_loop.rs, src/app.rs, src/action.rs, src/ui/screens/oneoff.rs, src/ui/screens/mod.rs, src/ui/screens/render_escape_guard.rs, tests/oneoff_e2e.rs, tests/quit.rs, tests/common/pty.rs, tests/spawn_seam_guard.rs, tests/oneoff_runtime_seam_guard.rs, tests/ui_thread_blocking_guard.rs, docs/CONFIGURATION.md, docs/ARCHITECTURE.md]
decisions:
  - "Ignored files under a .planning/ folder keep a clone and are named as the reason; other files ignored by a committed .gitignore do not"
  - "Commits that only a reflog names keep the clone"
  - "A second merge of a run that is being merged is refused in the TUI"
completed: 2026-12-26
actuals:
  tokens: 74846
  tasks: 4
  commits: 11
plan_head_before: 5e52360350779b0d1bf7ba9b4066af24135b6883
plan_head_after: b0f99e8ee01c5bc13d28167f39a3924cc7099c2f
---

# Quick 261226-1hv: One-off tasks never delete work that exists nowhere else Summary

A one-off clone, run folder or run branch is deleted only with a token from one function that proved
its work is in the project, or on the owner's discard. A landing is recorded only after the target
branch was read at the new commit.

## Commits

| Commit | Findings | What |
|--------|----------|------|
| e07c1ee3 | F6 | a git that fails never reads as "no such branch" |
| 2ee991b9 | F1 | a branch held by a rebase or bisect counts as in use |
| 55a4b2da | F3, F4, stop part of set 3 F2 | one fast-forward; landed only when the target is at the commit; files in the way are refused |
| f72ef3a6 | F2, F5 | one rule decides about every deletion; a deletion starts with a rename and is finished by the scan |
| 71c97d3c | F7, F3 | tests for the checks before a deletion and after a landing |
| 06d66c3c | F8 | the module text of land.rs matches the code |
| e73a1d7f | set 3 F2 | quitting during a landing waits for its answer and prints it |
| 40aea56a | set 3 F2 | guard entry with its reason for the short lock of the answer |
| 4eb2beb2 | F2, F5 | every kept clone is shown with its reason and commands |
| fc9a26cd | F2, F5, F8, set 3 F2 | docs |
| b0f99e8e | F1 to F5 | proof: kill at every step, and random sequences |

No finding was wrong.

## Tests seen failing on the unfixed code

- F1: `a_branch_that_a_rebase_of_another_branch_updates_is_in_use`, `a_landing_on_a_branch_that_a_rebase_or_bisect_holds_is_refused`, `a_rebase_state_that_cannot_be_read_refuses_a_landing`
- F2: `a_crashed_run_with_uncommitted_work_keeps_its_clone`, `a_landed_run_with_uncommitted_work_keeps_its_clone`, `the_scan_does_not_call_a_crashed_run_landed`
- F3: `the_merge_options_of_the_branch_do_not_change_what_a_landing_does`
- F4: `a_landing_leaves_an_ignored_file_of_the_owner_alone`
- F5: `discard_removes_an_orphan_and_a_run_with_an_unreadable_record`
- F6: `discard_with_a_git_that_fails_changes_nothing`, `a_git_that_fails_ages_nothing_out`
- set 3 F2: `quitting_during_a_landing_says_that_it_landed`, `quitting_before_the_merge_of_a_landing_stops_it_and_says_so`

## Mutations, each seen failing

| Check dropped | Test | Message |
|---------------|------|---------|
| F7 a, ancestry before a tracked branch goes | `a_tracked_branch_stays_while_its_target_lacks_the_head` | the only branch with the run's work went |
| F7 b, second look at the lock file | `a_lock_on_a_file_that_was_replaced_is_taken_again` | left 1, right 2 |
| F7 c, own checkout in update_target | `a_tag_named_like_the_branch_does_not_hide_that_it_is_checked_out` (existed already) | Ok(()) |
| F7 d, second look at an old record | `an_old_record_is_looked_at_again_under_its_lock` | aged_out: 1 |
| F1, held branch in the already-landed paths | `a_target_that_a_rebase_holds_is_no_proof_of_a_landing` | left 1, right 0 |
| F3, reading the target ref | `a_checkout_that_switches_branches_before_the_merge_is_no_landing` | main did not move |
| F5, rename before a delete | `a_discard_that_is_killed_at_any_step_never_comes_back` | run.json missing |
| ignored planning files | `ignored_planning_files_keep_a_clone_and_are_named` | removed the run's clone |
| stop before the merge | `a_stop_before_the_fast_forward_ends_the_landing` | landed 1 commit(s) |
| recording the reason | `the_record_says_why_each_clone_was_kept` | left 0, right 1 |

The proof `random_sequences_lose_nothing` fails for each of its four mutations: no status check
(seeds 11, 18: lost File), no stash and reflog check (seed 6: lost Commit), no branch-in-use check
(seed 12: lost Commit), no reading of the target ref (seed 13: recorded as landed in main, which
lacks the commit).

## Verification

On b0f99e8e, exit status 0 for each: `cargo fmt --check`; `cargo clippy --locked --all-targets --
-D warnings`; `--lib oneoff` 357 passed; `render_escape_guard`, `app::tests` and `main_loop` 247;
`oneoff_e2e` 80; `quit` 8; `terminal_loss` 4; guards: `async_blocking_guard` 8, `spawn_seam_guard`
12, `ui_thread_blocking_guard` 3, `oneoff_runtime_seam_guard` 2, `driverctl_stop_guard` 9,
`focus_entry_guard` 3, `owner_settle_guard` 3, `pre_tag_check` 10. The random proof also passed
once with 400 sequences instead of its default count.

Not run: the full test suite, macOS, a one-off with a real agent or a real sandbox.

## What a user sees

- `task list` and `task status` print `kept:`, `why:`, `show:` and `remove:` for every kept clone, and for run folders without a readable record. `task status` of an unreadable record still exits 1.
- `task list --json`: each run has `clones` (`path`, `reason`); a folder without a readable record is an entry with `"record": null`, `id`, `path` and `reason`.
- The TUI run list marks `[clone kept]`, shows path, reason and commands, lists such folders below the runs, and lists older runs that still have a clone.
- `task discard` also removes a run folder whose record is missing or unreadable. Its question and help say that uncommitted files go too.
- A landing refuses a target that a rebase or bisect holds, and a file git does not track that is in the way, by name.
- Quitting during a landing prints that it waits, then what became of the landing.

## Public API

- Added: `store::{KeptClone, RunFolder, discard_command, status_command, folders_without_a_record, folder_without_a_record, read_listed}`, `RunRecord.kept` (older records read without it), `OneoffView.clones` and `kept_clones()`, `RecycleReport.{slimmed_crashed, kept_folders}`, `Action::OneoffStatusRefreshed.folders`, `main_loop::answers_of_landings`.
- Removed: `recycle::clone_preserved`, `store::read_runs`.

## Deviations from Plan

1. The commits follow the findings, not the task order.
2. The proof is its own test module, `src/oneoff/removal_proof.rs`, not part of the tests in removal.rs.
3. The proof takes about 30 s on a machine with load 40, more than the 10 s the plan wanted; the time goes into starting git. Within one deleted tree only the first two file deletions get a kill.
4. [Rule 2] The TUI refuses a second merge of a run that is being merged, so that a quit has one answer per run.

## Known limits

- A tool cache that ignores itself with its own uncommitted `.gitignore` keeps a clone, unless the project ignores the folder.
- A clone is read without the host's git configuration, so a project with LFS or line-ending conversion may keep clones that hold no work.
- A crashed run's kept clone is not judged again by later scans; discard removes it.
- When a hook commits on top of the landed commit, the landing says that the target moved and asks to land again.

## Self-Check: PASSED

The three created files exist, all eleven commits are ancestors of HEAD, and the working tree holds
nothing uncommitted but this summary.
