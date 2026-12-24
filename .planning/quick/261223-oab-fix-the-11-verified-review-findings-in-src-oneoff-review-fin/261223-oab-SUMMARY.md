---
quick_id: 261223-oab
phase: quick-261223-oab
plan: 01
subsystem: oneoff
tags: [oneoff, launcher, git-hardening, landing, cleanup]
status: complete
completed: 2026-12-23
requirements-completed: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11]
key-files:
  modified:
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
key-decisions:
  - "Snapshot::VERSION stays 1 (inferred)"
  - "A stop that finds the work landed exits 0 (inferred)"
  - "A clone half-deleted by an older version stays kept with its warning (inferred)"
  - "Existing legacy lines on stderr in land.rs and resolve.rs stay (inferred)"
actuals:
  tokens: 29676
  tasks: 3
  commits: 12
plan_head_before: c5d53e6da81b4484dd97c839a8e339ec9eab2cc8
plan_head_after: 08a77e30f8c12ba49f0b3566521a1536abb1fd7a
---

# Quick 261223-oab: One-off Run Review Findings Summary

**All 11 review findings on one-off runs are fixed: the planted-file guard covers three more files in a clone's `.git`, a clone with a finding is not read, every host git call is hardened and held there by a guard test, and landing, stop, budget and cleanup do what they say.**

## Findings

| Finding | Commit | Tests |
|---------|--------|-------|
| F1 guard coverage | `0c27bccd` | `a_root_commondir_is_a_finding_with_and_without_a_baseline`, `a_root_worktree_config_and_alternates_are_compared_with_the_baseline` |
| F1 clone not read | `1e20fadf` | `settling_a_clone_with_a_finding_records_nothing_from_it`, `a_clone_read_never_fetches_lazily_and_a_project_read_still_may`, e2e `recycle_a_crashed_run_with_a_planted_file_keeps_its_clone` (extended) |
| F1 project reads | `29be7fa5` | `a_dirty_check_does_not_run_the_repositorys_fsmonitor`, guard `every_host_git_call_goes_through_a_hardened_builder` with the control `the_host_git_scan_sees_one_line_and_split_calls` |
| F2 small budget | `c6360fc5` | `a_small_budget_is_refused_only_after_a_resume_merge_spent_some` |
| F3 late stop | `442e6e63` | `a_stop_that_finds_the_landing_done_says_so` |
| F4 text cleaner | `77c7382a` | existing tests; one copy of the cleaner is left |
| F5 one wrapper, one report function | `1e20fadf`, `bbe149a0` | existing tests; the three old wrappers are gone |
| F6 interrupted slim | `bbe149a0` | `an_interrupted_slim_is_finished_by_a_later_scan`, `a_pruned_run_with_an_intact_clone_is_judged_again`, `an_attempts_half_deleted_clone_goes_without_a_second_look`, `a_clone_with_a_read_only_directory_is_removed`, e2e `recycle_an_interrupted_slim_is_finished_by_the_next_scan` |
| F7 resolver clone baseline | `bbe149a0` | `a_resolver_clone_is_judged_against_its_own_baseline` |
| F8 idle scan | `bbe149a0` | `only_old_or_surplus_records_are_checked_for_a_branch` |
| F9 sensitive paths | `488c2715` | `the_landed_paths_include_what_only_the_merge_commit_changed`, e2e `a_conflicting_merge_is_resolved_by_the_agent_and_lands` (extended), e2e `a_sensitive_file_only_the_resolver_changed_is_called_out` |
| F10 undecodable names | `76b1364f`, tests in `08a77e30` | `a_name_that_is_not_utf8_is_never_clean`, `an_unreadable_land_clone_is_never_clean` |
| F11 300 s budgets | `d892e207` | none, by plan: a constant at three calls |

`7bc0e633` is a lint fix in one of the new tests.

## Seen failing before the fix

- `a_root_commondir_is_a_finding_with_and_without_a_baseline`: the findings were empty.
- `a_root_worktree_config_and_alternates_are_compared_with_the_baseline`: the findings were empty instead of the three expected ones.
- `settling_a_clone_with_a_finding_records_nothing_from_it`: "the clone was read", a head was recorded instead of `None`.
- `a_dirty_check_does_not_run_the_repositorys_fsmonitor`: `Some(true)` instead of `Some(false)`.
- `every_host_git_call_goes_through_a_hardened_builder`: named `head_sha`, `is_dirty`, `load_git_log`, `load_commit_detail` and `load_diff_stat`.
- `a_clone_with_a_read_only_directory_is_removed`, `a_resolver_clone_is_judged_against_its_own_baseline`, `a_name_that_is_not_utf8_is_never_clean`, `an_unreadable_land_clone_is_never_clean`.

The other new tests were not seen failing: most of them call functions that came with the fix.

## Decisions (inferred, reversible)

- `Snapshot::VERSION` stays 1. An older baseline of a clone that already had one of the new files reports it as created, which refuses and never allows.
- A stop that finds the work landed exits 0, like a stop of a run that is not running.
- A clone half-deleted by an older version (still named `work`) stays kept with its warning; `task land discard` removes it.
- Existing legacy lines on stderr in land.rs and resolve.rs stay.

## Deviations from Plan

- **Task 2 is one commit instead of two.** F5 and F8 sit in the same functions as F6 and F7.
- **[Rule 2] `task land discard` and the removal of a run dir** go through the same read-only-safe removal; a run dir's clone is also renamed before it is deleted, so an interrupted removal can be finished (`bbe149a0`).
- **The two F10 tests are a commit of their own (`08a77e30`).** They were seen failing first, were left out of the fix's commit by mistake and were added afterwards.
- **Clippy.** The ten commits before `7bc0e633` fail `clippy -D warnings` on one style lint in a test of the first commit. That lint was the only error clippy reported in each of them.

No existing test was removed and no existing assertion changed. `leftover_slim_note` and `clone_preserved` kept their number of arguments; the last argument of the first now means "something is left over", the directory of the second is the one that holds the clone's own baseline.

## Verification

- `cargo test --lib -- launcher::push oneoff:: state_reader::git_ops task_cli`: 321 passed
- `cargo test --test async_blocking_guard --test launcher_push --test oneoff_runtime_seam_guard --test spawn_seam_guard`: 8, 15, 2 and 12 passed
- `cargo test --test oneoff_e2e -- recycle_ slimmed_ already_landed_ resume_chain_ merge resolver resolved resume landing conflict sensitive`: 34 passed
- `cargo fmt --check`: clean
- `cargo clippy --locked --all-targets -- -D warnings`: clean for Linux, and for `x86_64-pc-windows-gnu` (run before the last two commits, which touch only Unix-only test code)
- The full suite was not run; it belongs to the coordinator.

## Skipped

None.

## Self-Check: PASSED
