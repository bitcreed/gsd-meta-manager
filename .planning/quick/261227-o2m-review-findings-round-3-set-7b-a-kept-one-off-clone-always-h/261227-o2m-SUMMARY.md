---
quick_id: 261227-o2m
phase: quick-261227-o2m
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, discard, landing, removal-proof, tui]
requires: []
provides:
  - "a discard that only processes nobody can look at stand in the way of can go on, by the owner's word about each of them"
  - "the removal proof counts the refs of every worktree of a clone"
  - "a landing that moved the branch and was not recorded says so"
  - "the one-off list is read again when the startup scan is done with a project"
affects: [oneoff, occupants, removal, land, resolve, store, cli, task_cli, app, docs]
tech-stack:
  added: []
  patterns: ["the owner's word covers exactly the processes it names, and is checked before and after the folder is set aside"]
key-files:
  created: []
  modified: [docs/ARCHITECTURE.md, docs/CONFIGURATION.md, src/action.rs, src/app.rs, src/cli.rs, src/oneoff/land.rs, src/oneoff/occupants.rs, src/oneoff/recycle.rs, src/oneoff/removal.rs, src/oneoff/removal_proof.rs, src/oneoff/resolve.rs, src/oneoff/store.rs, src/task_cli.rs, src/ui/screens/mod.rs, src/ui/screens/oneoff.rs, src/ui/screens/render_escape_guard.rs, tests/oneoff_e2e.rs]
decisions:
  - "The owner names each process by its name and pid, as the refusal printed it; there is no flag that covers whatever is there"
  - "Only a discard takes the owner's word; a landing and a scan never do"
  - "A landing is called refused only when the target branch is known not to have moved"
completed: 2026-12-27
actuals:
  tokens: 31000    # chars/4 over the diff alone
  tasks: 3
  commits: 5
plan_head_before: 9416b9a85a7d38babd5ded6f31d94c19771b566a
plan_head_after: 7f617925e61203035c0bbbb22ff8ca8b52a80ddd
---

# Quick 261227-o2m: A kept one-off clone can always be discarded, and the proof counts the refs of every worktree Summary

A discard that is refused because of processes that cannot be looked at names them, and goes on
when the owner declares that none of them has anything to do with the run, on the command line and
in the TUI. The removal proof counts the refs that belong to one worktree alone. A landing whose
branch was updated but could not be read back says that, and is not called refused.

Source: review findings (round 3), set 7b.

## Commits

| Finding | Commit | Subject |
| --- | --- | --- |
| F3 | `d303cb90` | fix(oneoff): let the owner name processes that have nothing to do with a run |
| F3 | `65cf9d57` | feat(oneoff): ask in the TUI about the processes a discard was refused for |
| F3, the list | `8d9e2c1d` | fix(oneoff): read the list of runs again once the scan is done with a project |
| F4 | `0cc02d76` | fix(oneoff): count the refs of every worktree before a clone goes |
| F6 | `7f617925` | fix(oneoff): say when a landing moved the branch but could not be recorded |

## What a user sees

- `task land discard <project> <run-id> --unrelated-process <process>` (repeatable) is new. A
  refusal names up to three processes, says how many more there are, and prints the command that
  names all of them.
- A scope that is or may be active, a process that works in the clone and a look that is not whole
  refuse whatever is named.
- In the TUI, a second `D` on a run whose discard was refused for this reason lists each process;
  `y` declares that none of them has anything to do with the run.
- After the scan at the start of the TUI, the one-off list is read again for each project that has
  runs.
- A clone with a commit that only `refs/worktree`, `refs/bisect` or `refs/rewritten` of one of its
  worktrees names is kept until the project has that commit.
- A landing that moved the branch and could not read it back says so, and that landing the run
  again records it. The TUI puts "merge not recorded:" in front instead of "merge refused:".

## Public API

- `oneoff::land::discard` takes the processes as a third argument, `unrelated: &[String]`, and
  returns `Result<String, NotDiscarded>`.
- `oneoff::land::NotDiscarded { why, unreadable }` is new.
- `oneoff::land::merge` returns `Result<String, NotLanded>`.
- `oneoff::land::NotLanded { why, is_unrecorded }` is new, with `From<String>` and into `String`.
- `oneoff::store::discard_despite_command` is new.
- `cli::LandAction::Discard` has the field `unrelated_process`.
- `Action::OneoffCommandRequested` has the field `unrelated`.
- `Action::OneoffDiscardRefused` and `Action::OneoffScanned` are new.
- `ProjectViewCache::oneoff_unreadable` is new.

## Tests seen failing before the change

Each run had the new types and parameters in place, without their effect.

| Commit | Run | Failed |
| --- | --- | --- |
| `d303cb90` | end-to-end, on the code before | 2 of 7: `discard_changes_nothing_while_the_run_may_still_be_at_work`, `discard_goes_on_with_the_owners_word_about_a_process_nobody_can_look_at` |
| `d303cb90` | unit | 5 of 542: `a_process_that_comes_during_a_discard_is_in_the_way_unless_it_is_named`, `discard_goes_on_when_every_process_nobody_can_look_at_is_named`, `a_process_nobody_can_look_at_is_left_out_by_its_name_and_pid`, `a_refusal_names_three_processes_and_lists_them_all`, `a_process_nobody_can_look_at_keeps_what_goes_without_a_question` |
| `65cf9d57` | unit | 3 of 4: `a_discard_answers_twice_and_the_message_comes_last`, `a_refused_discard_is_remembered_for_its_run_until_the_next_one`, `a_discard_asks_about_the_processes_it_was_refused_for` |
| `8d9e2c1d` | unit | 2 of 2: `the_scan_answers_for_each_project_that_has_runs`, `the_list_is_read_again_when_the_scan_is_done_with_a_project` |
| `0cc02d76` | unit | 3 of 36: `a_clone_with_anything_the_project_lacks_is_kept_and_says_what`, `a_failing_listing_of_the_refs_of_any_worktree_keeps_the_clone`, `work_that_git_does_not_show_is_not_lost_by_any_operation` |
| `7f617925` | unit | 2 of 3: `a_landing_that_is_not_read_back_says_what_the_branch_has`, `a_landing_is_called_refused_only_when_the_branch_did_not_move` |

Six tests guard what must not change, so they pass without the change. Each was seen failing with
the check it guards taken out: `only_a_discard_of_the_refused_run_names_processes`,
`nothing_but_a_process_nobody_can_look_at_is_left_out`,
`a_scope_refuses_whatever_the_owner_says_of_processes`,
`the_real_look_finds_a_child_and_not_this_program`,
`discard_takes_any_number_of_unrelated_processes`,
`a_landing_that_moved_nothing_is_not_called_unrecorded`.

`a_clone_with_anything_the_project_lacks_is_kept_and_says_what` stops at its first failing row, so
of its six new rows only the first was seen failing by itself.

## Tests on the finished code

- All unit tests: 5081 passed, 0 failed, 3 ignored.
- `oneoff_e2e`: 85 passed.
- Guards: `async_blocking_guard` 8, `late_answer_guard` 4, `oneoff_runtime_seam_guard` 2,
  `spawn_seam_guard` 13, `ui_thread_blocking_guard` 3, all passed.
- `oneoff::removal_proof` with 400 random sequences: 6 passed, run on `0cc02d76`.
- `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`: clean.

No existing test was dropped, skipped or loosened. Existing tests changed only in the calls of
changed functions and in added cases.

## Deviations from Plan

- [Rule 3 - Blocking] `src/oneoff/resolve.rs` was changed and is not in the plan's list of files:
  a landing with a merge commit moves the branch through the same function and has to pass the
  new answer on.
- [Rule 2 - Missing] A landing on a checked-out branch that cannot be read back, and one whose
  `git merge` is still at work, are "not recorded" in the TUI too. Their messages are as before.
- `src/oneoff/launch.rs` and `src/ui/screens/oneoff_viewer.rs` are in the plan's list and needed no
  change.

## Not checked

- macOS: the code for it was not built or run.
- The TUI was tested through its screens and actions, not by hand in a terminal.
- The other integration tests of the repository were compiled by clippy and not run.

## Self-Check: PASSED

The five commits are in the branch, the changed files exist, and the tree the tests ran on is the
tree of `7f617925`.
