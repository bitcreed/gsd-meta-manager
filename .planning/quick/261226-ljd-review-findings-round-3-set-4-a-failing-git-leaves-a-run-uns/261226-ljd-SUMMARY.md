---
quick_id: 261226-ljd
phase: quick-261226-ljd
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, git, landing, settling, symbolic-refs, locks, signals]
requires: ["261226-ljc"]
provides:
  - "a run whose git gave no answer is recorded as unsettled and asked about again by every scan"
  - "readers that tell a no from a git that did not answer"
  - "a landing target that is resolved through symbolic refs and is never a run's own branch"
  - "run_undisturbed: a host command that neither the terminal's signals nor a time limit end"
  - "the undo steps of a fast-forward that was cut short"
affects: [land, resolve, recycle, removal, launch, resume, store, process, docs]
tech-stack:
  added: []
  patterns: ["a silent no is confirmed by a second question that answers by success", "a step that must not be cut off runs in a process group of its own and is left, never killed"]
key-files:
  created: []
  modified: [src/oneoff/store.rs, src/oneoff/launch.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/removal.rs, src/oneoff/removal_proof.rs, src/oneoff/resume.rs, src/oneoff/testing.rs, src/launcher/process.rs, src/task_cli.rs, src/ui/screens/oneoff.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md]
decisions:
  - "A git that did not answer is never recorded as a fact; the run stays unsettled and the next scan asks again"
  - "Branches below gsd-oneoff/ are no landing target and no proof that another run's work is kept"
  - "A landing in a symbolic ref is checked, moved and recorded as a landing in the branch it ends at"
  - "The program undoes nothing in the owner's checkout; it prints the commands"
completed: 2026-12-26
actuals:
  tokens: 51100
  tasks: 3
  commits: 9
plan_head_before: 95482f5aa3e7edfd449e3e148fcecd553f9a69fb
plan_head_after: 2a994340107d067f9d99dde9c45c94b8a8ac3415
---

# Quick 261226-ljd: A run is settled and landed only on what git said Summary

A git that fails or is ended while a run is settled, landed or cleaned up no longer becomes a
recorded fact. A landing never uses a run's own branch as its target, follows symbolic refs to the
real branch, and its fast-forward of the checkout is not cut off by Ctrl-C or a time limit.

## Commits and tests

Each test was seen failing on 378867ab with the message given, and passes now.

### F3: 5252ad1c, b0e0da58, 5f233c1a, sequences in a82cfb80

| Test | Failure on 378867ab |
|---|---|
| `a_run_that_git_gave_no_answer_about_is_settled_by_the_next_scan_and_lands` | "the base, crashed true: the run made no commits; no branch tracked" |
| `an_older_record_without_a_head_or_a_count_is_settled_by_one_scan` | "the work branch is gone", `None` where the head was expected |
| `a_run_whose_finding_is_gone_is_settled_by_the_scan` | `None` where `Some(1)` was expected |
| `a_finished_run_whose_tracking_failed_gets_its_branch_from_the_scan` | `None` where the head was expected |
| `a_crashed_runs_kept_clone_goes_as_soon_as_nothing_in_it_would_be_lost` | the clone was still there |

The first test plays three questions that get no answer; on 378867ab it stopped at the first one.

### F9: bd2afa32

| Test | Failure on 378867ab |
|---|---|
| `a_symbolic_ref_is_landed_in_as_the_branch_it_points_to` | "master is not checked out: it was advanced by update-ref", with a dirty checkout |
| `a_landing_in_a_symbolic_ref_to_a_branch_a_rebase_holds_is_refused` | "the rebase holds main: landed 1 commit(s) ..." |
| `a_symbolic_ref_that_ends_at_no_branch_is_no_target` | "to-a-tag: landed 1 commit(s) ..." |
| `a_run_in_the_branch_behind_its_recorded_symbolic_ref_is_found` | recorded "master" where "main" was expected |

### F2: d5368158, 2a994340

| Test | Failure on 378867ab |
|---|---|
| `a_runs_branch_is_never_the_target_of_a_landing` | "own: the run's head is already in gsd-oneoff/... recorded as landed; removed the run's clone"; for another run's branch without the head "landed 1 commit(s) ... on gsd-oneoff/..." |
| `a_runs_branch_stays_when_only_another_runs_branch_has_its_head` | "Deleted" |
| `a_symbolic_ref_with_the_name_of_a_runs_branch_never_costs_the_branch_behind_it` | "Deleted" |

### F13: 92b1731f

`an_orphan_without_a_run_lock_stays_while_the_project_lock_is_held`: "it went while the lock was held".

### F10: fb151e8a

| Test | Failure on 378867ab |
|---|---|
| `a_fast_forward_that_is_cut_short_says_how_to_undo_it_and_then_lands` | "ended by TERM, diverged false: git merge --ff-only failed:" and nothing else, with a half-updated checkout |
| `an_edit_of_the_owner_during_a_broken_landing_is_in_the_stash` | "mine" where "old" was expected: no undo steps |
| `a_merge_that_changed_nothing_gives_its_reason_and_no_advice` | the reason "remove the file manually to continue." without the lock's name |
| `ctrl_c_does_not_cut_a_fast_forward_short` (e2e) | `main` was still at the old commit |
| `a_second_ctrl_c_leaves_git_to_finish_and_the_scan_records_the_landing` (e2e) | "git merge --ff-only failed: error: external filter ... failed 130" |

The first test runs exactly the printed commands in a shell and then lands. It plays git ended by
TERM and by KILL, a required filter that fails, and git ended right before the branch moves, each for
a fast-forward and for a merge commit. `a_landing_whose_hook_does_not_end_is_recorded` and the four
tests of `run_undisturbed` need code that is not in 378867ab and were not run there.

## What the user sees

- `task list` and `task status` say `commits not counted` when the count is not known, and give the
  reason and that the next `task list` asks again. Such a run counts as to land. Landing, push and
  resume refuse with that reason; the next scan settles the run.
- A crashed run's kept clone is judged again at every scan.
- `--into gsd-oneoff/...` is refused, and so is such a branch when it is recorded or checked out. The
  message says to pass `--into <branch>`.
- A landing in a symbolic ref prints which branch it stands for, and that branch is recorded.
- Ctrl-C during the update of the checkout no longer stops it half-way. A second one ends
  `task land merge`; git finishes alone, and the next scan or landing records it. The update has no
  time limit any more. When the branch has the work and a hook still runs after five minutes, the
  landing is recorded with a warning.
- When git ends before the branch moved, the message and `land_failure` say which files are half
  updated and print the commands to undo it and to finish. The program changes nothing itself.
- An orphan folder without a run lock stays while the old per-project lock is held.

## Public API

- `RunRecord.unsettled: Option<String>` (absent in older records, read as `None`),
  `RunRecord::unknown_work`, `RunRecord::commits_text`, `store::list_command`
- `launcher::process::run_undisturbed` and its result `Undisturbed` (Linux and macOS)

## Reads gone through

Changed, so that no answer is no fact: head, base, count and changed files when a run is settled;
ancestry (`is_ancestor`, `is_in`); the checked-out branch; the recorded and the given target; whether
a head is already in its target, in the scan and in a landing; the commit that brought it in; the
counts in the landing's message; the project's identity for a merge commit; the resolver's report;
the clone and the tip of an orphan; run streams and `land/` in recovery and slimming; branch, target
and deletion of a tracked branch; leftovers of a removal; branch and tip at launch and for
`--from master`.

Looked at and left, because they refuse, keep or list more without an answer: the fetch and its tip
check, `git status` failures, `landed_paths` (an incomplete list is a warning), the planted-file
baseline, the base lookup of `commit_tips`, `in_a_branch`, `track_branch`, the resolver's checks of
the merge, `current_branch_and_sha`, `age_out`, `give_branches_back` and `keep_summary`.

Limits that stay: a warning of `git status` about a folder it cannot read, next to an empty answer, is
no refusal. The resolver's budget of a record without a spend is computed from the stream file.

## Mutations

Each check was switched off once; every row names the test that noticed and its message.

| Switched off | Noticed by |
|---|---|
| run branches in `resolve_target` | `a_runs_branch_is_never_the_target_of_a_landing`: "another run's without the head: landed 1 commit(s)". The case was added for this (2a994340), because the other cases also meet the refusal in `record_already_landed` |
| run branches in `judge` | `a_runs_branch_stays_when_only_another_runs_branch_has_its_head`: a different reason than "a run's branch" |
| resolution of symbolic refs | six tests, among them `a_symbolic_ref_is_landed_in_as_the_branch_it_points_to`: "master is not checked out: it was advanced by update-ref" |
| no answer in `is_ancestor`, with and without text | `an_ancestor_that_git_cannot_tell_is_no_no`: `Ok(false)` where an error was expected |
| the project lock for orphans | `an_orphan_without_a_run_lock_stays_while_the_project_lock_is_held`: "it went while the lock was held" |
| ignored TTIN and TTOU | `an_undisturbed_child_is_not_stopped_by_the_terminal`: "stopped by a signal of the terminal: Left" |
| own process group | `an_undisturbed_child_leads_a_process_group_of_its_own`; both Ctrl-C e2e tests ("signal: 2 (SIGINT). It was cut short") |
| look at what is half done | three tests of `land.rs`, among them the one that runs the printed commands |
| lock files in the undo steps | "git stash push --include-untracked: error: could not write index" |
| ignored files in the undo steps | the checkout was not as before |
| settling again, in the random sequences | "N commit(s) are not in RunRecord..." |
| run branches as target, in the random sequences | "landed in the run's branch gsd-oneoff/..." |
| symbolic refs, in the random sequences | "the checkout did not follow a landing in Some("alias")" |

The random sequences also play a fast-forward that is cut short, with and without the undo steps:
such a landing is never recorded, and nothing of the run is lost. 300 seeds passed.

## Changed fixtures

`landed_view` in the tests of `recycle.rs` records a count, the tests of `landed_message` pass counts
as `Some`, and `Hidden::back` leaves a folder alone that is gone. No test was dropped or loosened.

## Deviations from the plan

- F3 has three commits instead of two: files that cannot be read are separate from git's answers. The
  random sequences of task 2 are a commit of their own, and F2 has a second one for a missing case.
- [Rule 2] Reading leftovers, streams and `land/` got the same rule as git's answers: only "not found"
  means that something is not there.
- Nothing in a landing looked at a second Ctrl-C before; it does now while git updates the checkout.

## Checks

Run on the branch as committed (2a994340):

| Check | Result |
|---|---|
| `cargo test --lib` | 5008 passed, 0 failed, 3 ignored |
| `--test oneoff_e2e` | 83 passed |
| `spawn_seam_guard`, `oneoff_runtime_seam_guard`, `async_blocking_guard`, `ui_thread_blocking_guard`, `late_answer_guard` | 12, 2, 8, 3, 4 passed |
| `cargo fmt --check` | clean |
| `cargo clippy --locked --all-targets -- -D warnings` | Linux, Windows (gnu) and macOS: see the checks of the batch on its final head |

## Not checked

- No run on macOS or Windows; both were only linted.
- A filter or hook that opens the terminal itself was not played, only the signals such a read causes.
- A checkout with submodules or git-lfs content in a fast-forward that is cut short was not played.
- `sandbox_isolates_host_credentials_and_services` was not run, and no real agent or remote was used.
