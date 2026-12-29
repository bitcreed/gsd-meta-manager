---
quick_id: 261226-rfe
phase: quick-261226-rfe
plan: 01
status: complete
subsystem: state_reader
tags: [git, settings, state-reader, launcher, agents, partial-clone]
requires: []
provides:
  - "HostGitDir: the folder a git read takes its settings from"
  - "RepositoryQuestion: the closed list of what is asked of the repository itself"
  - "unknown counts and named errors where git cannot answer"
affects: [state_reader, agents, launcher, git-tab, docs]
tech-stack:
  added: []
  patterns: ["a read that gets no folder does not run git", "a read that failed is None or an error, never zero or empty"]
key-files:
  created: [src/state_reader/git_host_dir.rs, tests/git_reads.rs]
  modified: [src/state_reader/git_ops.rs, src/state_reader/mod.rs, src/agents/fixers.rs, src/agents/mod.rs, src/agents/worktrees.rs, src/launcher/process.rs, src/launcher/push.rs, src/ui/screens/detail.rs, src/ui/screens/mod.rs, tests/agents_fixers.rs, tests/async_blocking_guard.rs, tests/common/mod.rs, tests/spawn_seam_guard.rs, docs/ARCHITECTURE.md, docs/DRIVER-SANDBOX.md, docs/TESTING.md]
decisions:
  - "A read of a project uses the user's settings, the program's, and a fixed list of plain-data keys of the project"
  - "A read that gets no folder does not run git; there is no way back to the project's own settings"
  - "Settings are asked for once per state of a project's configuration files, and every time when they include another file"
  - "An unknown repository extension, an unreadable file and any project on Windows are refused with the reason"
completed: 2026-12-27
actuals:
  tokens: 40100 # chars/4 of the diff only, so without a basis
  tasks: 3
  commits: 7
plan_head_before: 6bfb3f530563eaf75968b995a992c7bd12108bf8
plan_head_after: 3912dbfb83f899635f947e661faa7b31c6ff791f
---

# Quick 261226-rfe: Git reads of a project use gsd-meta-manager's own settings Summary

Each git read of a project or of one of its worktrees takes its settings from a folder made for that
read: the user's settings, the program's, and 18 plain-data keys copied from the project. What git
cannot answer that way is shown as unknown or as an error with the reason.

## Commits

| Finding | Commits |
|---|---|
| G1, G2 | 76f201a0, 866ac6b7, 3071230e (docs) |
| G3 | 0d8f36fb |
| G4 | 4fc0dc6f, 3071230e (docs), 3912dbfb (two comments) |
| G5 | 00826f1c |

## Tests on 6bfb3f53 and now

The new tests were added to a copy of 6bfb3f53, adapted where a signature differs.

| Tests | On 6bfb3f53 | Now |
|---|---|---|
| `tests/git_reads.rs`, with the ignored one | 3 passed, 7 failed | 10 passed |
| `tests/agents_fixers.rs` | 13 passed, 1 failed | 14 passed |
| three of the new unit tests | failed | passed |

Failed there:

- `project_reads_use_our_settings`: 9 of 12 rows
- `project_reads_use_our_settings_in_the_sandbox` (needs `bwrap`): 8 of 12 rows
- `a_filter_of_the_project_makes_the_change_count_unknown`
- `an_object_a_partial_clone_lacks_is_an_error_that_says_so`
- `a_tree_a_partial_clone_lacks_is_an_error_of_the_filtered_log`
- `the_diff_of_a_merge_a_partial_clone_lacks_is_an_error_that_names_the_object`
- `a_repository_that_is_not_read_is_an_error_with_the_reason`
- `a_fixer_whose_commits_cannot_be_read_leaves_the_fixed_count_unknown`
- `launcher_reads_of_a_project_use_the_folder`
- `a_read_of_an_object_that_is_not_there_starts_no_program`
- `an_unknown_change_count_is_drawn_and_a_known_zero_is_not`

Passed there too:

- `reads_give_gits_own_answers_in_every_layout`, `a_copied_key_gives_gits_own_answer` and
  `a_branch_without_a_commit_and_a_subfolder_are_read`: they pin git's own answers.
- `launcher_questions_to_the_real_repository_start_no_program` and
  `a_read_whose_folder_cannot_be_made_is_a_failed_run_with_the_reason`.

The other new tests call functions that 6bfb3f53 does not have and were not run there: the tests of
`git_host_dir.rs`, `copied_values_come_back_unchanged`,
`the_settings_are_asked_for_once_per_state_of_the_configuration`,
`questions_to_the_real_repository_start_no_program`, `only_reads_of_a_project_get_a_folder`, and the
guard `git_takes_a_projects_settings_only_from_the_folder_of_the_read`.

## What the user sees

- The change count is `~?` where the project's own configuration defines a filter, also after
  `git lfs install --local`. The plan hint shows `~?` too.
- In a partial clone, a commit whose objects are not there is an error in the Git tab that says so.
  Nothing is fetched.
- A repository with an extension the program does not know, or with a file in its git directory that
  cannot be read, gives an error that names it.
- On Windows a project's git data is not read, and the Git tab says so.
- The count of fixed findings is unknown when git cannot give the commits it is counted in.
- The Project view shows no ignore rung when git did not answer.

## Public API

`working_tree_stat` returns `Option<WorkingTreeStat>`.

## Performance

A throwaway project with 10 agent worktrees, 50 scans, debug build, on a loaded machine, runs
alternating: median 280 to 286 ms on 6bfb3f53 and 321 to 328 ms with this change, about 15 % more.
One scan starts git 31 times, as before, and once more when the settings are not known yet.

## Deviations from the plan

- G1 and G2 share their commits: the folder and the list of questions replace the same builder.
- The tests were committed after the code. They were seen failing on a copy of 6bfb3f53.
- `--git-path` and `--absolute-git-dir` of `rev-parse` are questions to the repository too, since
  their answer is a path in the real git directory.
- The questions to the repository no longer set `GIT_COMMON_DIR`.
- A fixer whose commits cannot be read still counts for its phase through its description. A prunable
  one has no commits, and without a base the count is unknown.
- README.md is not edited, because another branch changes it. Its line about Windows should also say
  that the Git tab and the commit and change counts of agent worktrees are not available there.

## Checks

| Check | Result |
|---|---|
| lib `state_reader::` | 1139 passed |
| `git_reads`, with the ignored `bwrap` test | 10 passed |
| `agents_fixers`, `agents_scan`, `agents_unmerged` | 14, 16, 12 passed |
| `spawn_seam_guard`, `async_blocking_guard` | 13, 8 passed |
| `cargo fmt --check` | clean |
| `cargo clippy --locked --all-targets -- -D warnings` for Linux, Windows (gnu) and macOS (aarch64) | clean |

The checks above ran on 3912dbfb. These passed on earlier commits of the branch and were not repeated:
lib `launcher::push` (135), `oneoff::` (421), `agents::` (126) and `ui::screens::detail` (621), and
`agents_claude`, `launcher_push`, `oneoff_e2e`, `ui_thread_blocking_guard`, `late_answer_guard` and
`oneoff_runtime_seam_guard`. No test was dropped, ignored or loosened.

## Limits

- Keys that are not copied, such as `diff.algorithm`, `diff.renameLimit` or
  `i18n.logOutputEncoding`, have no effect when only the project sets them.
- A quit during a read can leave its folder in the temporary directory.
- `core.worktree` of a repository behind a `.git` file is not followed.
- In a project with a sparse index git may print a hint on stderr.
- When git cannot list the worktrees of a project, the scan lists none, as before.

## Not checked

- The full test suite in one run.
- Nothing was run on macOS or Windows; both were only linted.
- `sandbox_isolates_host_credentials_and_services` was not run, and no real agent or remote was used.

## Self-Check: PASSED
