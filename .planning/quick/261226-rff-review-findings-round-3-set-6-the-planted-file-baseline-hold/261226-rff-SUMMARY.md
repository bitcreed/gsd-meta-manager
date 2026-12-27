---
quick_id: 261226-rff
phase: quick-261226-rff
plan: 01
status: complete
subsystem: launcher, oneoff
tags: [planted-files, push, oneoff, landing, git-hooks, git-config]
requires: []
provides:
  - "one record per project of its normal state and of what is still open, kept across runs"
  - "one acknowledgment that holds for the run, its relaunches and later runs"
  - "a git config that is a link is compared by its content and by what that includes"
  - "a record of the project's hooks for each one-off, and landings that run only those"
affects: [push, planted, run, land, resolve, removal, recycle, store, task_cli, docs]
tech-stack:
  added: []
  patterns: ["what cannot be proved does not start, is named, and never stops the landing"]
key-files:
  created: [src/launcher/push/planted/across_runs.rs, src/oneoff/hooks.rs]
  modified: [src/launcher/push.rs, src/launcher/push/planted.rs, src/launcher/run.rs, src/cli.rs, src/driver_templates/assets/LOG.md, src/oneoff/mod.rs, src/oneoff/launch.rs, src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/removal.rs, src/oneoff/recycle.rs, src/oneoff/store.rs, src/oneoff/testing.rs, src/task_cli.rs, src/app.rs, src/ui/screens/oneoff.rs, src/ui/screens/render_escape_guard.rs, tests/launcher_push.rs, tests/oneoff_e2e.rs, tests/quit.rs, tests/spawn_seam_guard.rs, docs/DRIVER-SANDBOX.md, docs/CONFIGURATION.md, docs/ARCHITECTURE.md]
decisions:
  - "The normal state belongs to the project, not to a run; what changes while no run is open is the owner's and normal"
  - "An acknowledgment is recorded before the push looks for something to push"
  - "While every hook is proved, the final fast-forward is the user's own merge without extra arguments"
  - "A hook that cannot be proved is left out and named; the landing goes on"
completed: 2026-12-27
actuals:
  tokens: 57000
  tasks: 3
  commits: 4
plan_head_before: 6bfb3f530563eaf75968b995a992c7bd12108bf8
plan_head_after: e7e4301bf8c6728d52a46a84760680ad2f376e24
---

# Quick 261226-rff: The planted-file comparison holds across runs, and a landing runs the hooks the project had Summary

Each project has one record of its normal state, so a run is compared with the state before the
last one until the owner accepts what is listed. A git config that is a link is compared by its
content. A landing of a one-off runs the hooks the project had when the run was started and names
every other one.

## Commits and tests

The new tests were run against the starting commit 6bfb3f53 first.

### F1: 4a4f730a

`tests/launcher_push.rs` on the starting commit: 59 passed, 5 failed. All pass now (64).

- `the_push_of_the_next_run_waits_for_what_the_run_before_it_left`
- `the_next_run_also_waits_when_the_launcher_before_it_ended_early`
- `one_acknowledgment_settles_a_finding_for_good`
- `an_acknowledgment_counts_without_a_push_remote`
- `a_project_record_that_cannot_be_written_ends_the_launch_before_the_driver`

An ordinary project lists nothing: `two_runs_in_a_row_push_with_nothing_listed`,
`two_runs_at_the_same_time_push_with_nothing_listed` and
`what_the_owner_changes_between_two_runs_is_normal_for_the_next_one`.

### F2: 72949fff

Library tests `launcher::push::planted` on the starting commit: 80 passed, 4 failed. All pass now.

- `a_config_that_is_a_link_is_compared_by_what_it_leads_to`
- `a_hooks_folder_that_a_linked_config_names_is_compared`
- `what_a_linked_config_includes_is_compared_from_the_folder_of_the_link`
- `what_a_linked_config_leads_to_is_recorded_as_what_it_is`

For a git directory behind a `.git` pointer nothing had to change:
`a_git_directory_behind_a_pointer_or_a_link_is_compared_in_full` proves it.

### F3: 6035873f

Library tests `oneoff::hooks` on the starting commit's landing code with git 2.56.1: 2 passed, 8
failed. The 5 others test functions that did not exist there. All 15 pass now.

- `a_hook_that_is_not_the_one_from_the_start_of_the_run_does_not_run`
- `a_hook_the_landed_commits_touch_does_not_run_at_that_landing`
- `a_hook_that_names_a_hook_that_may_not_run_does_not_run`
- `the_other_hooks_run_as_themselves`
- `without_a_usable_record_no_hook_runs`
- `too_many_files_beside_the_hooks_are_not_known`
- `a_hook_of_the_git_config_runs_when_the_project_had_it_at_the_start_of_the_run`
- `the_launchers_own_git_starts_only_the_recorded_hooks_of_the_git_config`

The commit also has the fetch with which a one-off is pushed: the repository that serves it uses no
transfer protocol of its own (`a_push_of_a_one_off_has_its_repository_ask_no_other_for_objects`,
seen failing with git 2.39.2 without the option). A landing from the project's own branch needs
nothing for that: `a_landing_from_the_projects_own_branch_asks_no_other_repository`.

### Test only: e7e4301b

The two landing tests in `tests/quit.rs` failed now and then on a busy machine, also before this
item (6 of 30 runs, ten at a time). They now start with a settled run and answer a question only
once it is on the screen: 50 of 50 runs passed.

## User-visible changes

- `driver push --ack-planted` accepts what is listed for the run, its relaunches and later runs, and
  also counts when there is nothing to push or no remote. The help text and the driver docs say so.
- A finding of an earlier run stops the push of the next run until it is accepted or as it was.
- A launch ends before the driver starts when the project's record cannot be written.
- An existing baseline does not know what a linked config leads to, so such a config is listed once.
- A landing starts a hook only when it is the one from the start of the run. The message,
  `task status` (`hook not run: ...`) and `hooks_not_run` in `run.json` name the others.
- A run that was started by an earlier version has no record of the hooks, so its landing runs
  none and names them.
- New files: `planted-known.json` beside the push mirror, `project-hooks.json` in the run dir.

## Public API changes

- `launcher::push::planted::Snapshot` has more private fields; older baselines still load.
- `oneoff::store::Landing` has `hooks_not_run`, empty for older records.
- New module `oneoff::hooks` with `record`.

## Checks removed once

| Removed | Tests that failed |
|---|---|
| older entry kept at begin | 10 library tests and 2 of `launcher_push`, among them `what_a_run_left_is_a_finding_for_the_runs_after_it` ("r2" had no finding) |
| older entry kept at settle | 7 library tests and 1 of `launcher_push`, among them `the_push_of_the_next_run_waits_for_what_the_run_before_it_left` |
| list of runs not compared | `a_run_that_was_not_compared_is_compared_at_the_next_launch`, `the_next_run_also_waits_when_the_launcher_before_it_ended_early` |
| unusable project record | `a_record_that_cannot_be_used_opens_everything_and_one_answer_settles_it` ("cannot be read: []") |
| content behind a linked config | 5 tests, among them `a_config_that_is_a_link_is_compared_by_what_it_leads_to` |
| hooks folder, executable bit, place of a link (one each) | `a_hook_that_is_not_the_one_from_the_start_of_the_run_does_not_run` ("folder", "bit", "place") |
| content of a hook | the same ("content") and 3 more |
| names the landed commits change | `a_hook_the_landed_commits_touch_does_not_run_at_that_landing` ("adds", "new helper") |
| missing hook record | `without_a_usable_record_no_hook_runs` ("missing") |
| hook that names another | `a_hook_that_names_a_hook_that_may_not_run_does_not_run` |
| open findings at the start of a run | `a_hook_with_an_open_finding_is_not_recorded_as_the_projects` |
| hooks of the git config: switching off, settings, files (one each) | `a_hook_of_the_git_config_runs_when_the_project_had_it_at_the_start_of_the_run`; the first also fails 2 more |

## Verification

On the final code: `launcher::` 449, `oneoff::` 437, `driver_templates` 36, `render_escape_guard` 23,
`launcher_push` 64, `launcher_e2e` 19, `launcher_degraded` 41, `oneoff_e2e` 84, `quit` 8 and the five
guard files passed. `cargo fmt --check` and clippy with `-D warnings` for Linux, Windows
and macOS are clean.

The tests ran with git 2.53.0. The hook and object tests also ran with 2.39.2, 2.54.1 and 2.56.1,
before a last regrouping of arguments in `src/oneoff/resolve.rs`.

## Not checked

- With git before 2.54 the tests of hooks in the git config check the decisions and the arguments,
  not that git starts or leaves out such a hook. Only 2.54 and later prove that.
- With git 2.45 and later the two object tests pass with and without the option. Only an older
  git proves it.
- macOS was compiled and linted, not run.
- The full test suite of the project was not run, only the suites named above.

## Deviations from Plan

- [Rule 2] Hooks of the git config (git 2.54 and later) and the object fetch of a one-off's push
  are covered as well.
- [Rule 2] `removal.rs`, `store.rs`, `task_cli.rs` and the test literals of three more files changed,
  because the launcher's other writes to the project start hooks of the git config too, and
  because the hooks that did not run are recorded and shown.
- [Rule 1] The tests in `tests/quit.rs` were made independent of the speed of the machine.

## Self-Check: PASSED
