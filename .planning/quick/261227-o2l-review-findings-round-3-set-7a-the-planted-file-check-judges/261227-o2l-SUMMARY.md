---
quick_id: 261227-o2l
phase: quick-261227-o2l
plan: 01
status: complete
completed: 2026-12-28
key-files:
  modified:
    - src/launcher/push/planted.rs
    - src/launcher/push/planted/plain.rs
    - src/launcher/push/planted/across_runs.rs
    - tests/launcher_push.rs
    - src/oneoff/land.rs
    - docs/DRIVER-SANDBOX.md
---

# Quick 261227-o2l: one rule for every repository of the project

The planted-file check asks every folder it enters whether git would take it for a repository, compares each one
by the rule of the project's own git directory, judges where the remotes of a new submodule lead, and knows what
`git subtree split` and `git worktree move` leave.

## Commits

| Finding | Commits |
|---|---|
| F1 | `d29930dc`, `e966e8ad` |
| F2 | `e1332887`, `8104e46a` (one more test) |
| F5 | `063c67b9` |

The commit `fix(oneoff): name the planted files that kept a run's clone unread` completes F1: a refused
landing names the folder also when the repository was in the clone at the end of the run.

`6cca9e35` is a merge that brings the first three commits onto the branch of the last two.

## What a user sees

**F1**

- A folder that is laid out as a repository, whatever its name and depth, is listed as `nested-git <folder>` when
  it is new, and what changes in it is listed as in the project's own git directory. A driver run then waits for
  the owner, and a one-off run is not landed. One acknowledgment settles it.
- Repositories the project had before the run, tracked fixtures among them, list nothing while they are
  unchanged. The same holds for their copies in a new linked worktree.
- Build and dependency folders are looked at as well, last and with a limit of their own. One that cannot be
  listed is a finding.
- A repository that a `.git` file or link leads to is named by its place and not by that `.git`.

**F2**

- In the config of a new submodule or worktree, a remote or a branch whose address leads into the project, or
  cannot be resolved, is listed as `git-config-key:<key> <config>`. An address on a server or outside the project
  is not, and neither is the address the project's own config has for a submodule.

**F5**

- `git subtree split` lists nothing. A worktree that was moved lists its old `.git` file as removed and does not
  stop the push.

## Tests seen failing on the starting commit

The new tests were run on the code of `9416b9a8`. Lines that use fields that code lacks were left out there.

Through the binary or with real git, `tests/launcher_push.rs` (6 of the 17 that were run):

| Finding | Test | Message |
|---|---|---|
| F1 | `a_run_that_leaves_a_repository_waits_for_the_owner` | the state of the run does not name the folder |
| F1 | `a_one_off_that_leaves_a_repository_is_not_landed` | `task land merge: landed 1 commit(s)` |
| F2 | `a_submodule_the_project_itself_keeps_lists_nothing` | its last part: `left: []`, `right: ["git-config-key:remote.origin.url …"]` |
| F5 | `ordinary_git_work_lists_nothing`, `ordinary_git_work_with_other_formats_lists_nothing` | `after: git subtree split`, `left: ["created .git/subtree-cache", …]` |
| F5 | `a_worktree_that_was_moved_does_not_stop_a_push` | `left: ["worktree-pointer .git/worktrees/side/gitdir", "removed trees/side/.git"]` |

In the library (27 of 123):

| Finding | Test | Message |
|---|---|---|
| F1 | `a_folder_laid_out_as_a_repository_is_compared_like_the_project_s_own` | `nested-git docs: []` |
| F1 | `a_repository_the_baseline_has_lists_nothing_while_it_is_unchanged` | `.claude/skills/x.git: a commit in it`, three lines too many |
| F1 | `without_a_baseline_a_repository_is_judged_by_its_config_and_pointers` | `docs`: `left: []` |
| F1 | `the_layout_is_the_one_git_goes_by` | `an executable as objects`: `left: false` |
| F1 | `a_repository_has_one_name` | `one/.git` in place of `data/store` |
| F1 | `a_folder_that_is_no_repository_any_more_is_gone_as_one` | `left: []`, `right: ["removed docs/hooks/post-commit"]` |
| F1 | `what_git_lfs_keeps_for_a_while_is_no_program_and_no_repository` | `left: []`, `right: ["created .git/lfs/tmp/a"]` |
| F1 | `an_entry_of_a_repository_further_down_is_not_judged_by_the_folders_above_it` | `lfs/tmp/x` |
| F1 | `a_folder_nobody_can_say_it_of_is_a_finding` | `left: []`, `right: ["unreadable docs"]` |
| F1 | `a_relative_hooks_folder_starts_at_every_checkout_of_a_repository` | `left: []`, `right: ["changed store/own/pre-commit"]` |
| F1 | `a_repository_among_the_tracked_files_is_compared_as_one` | `a commit in each`, four lines too many |
| F1 | `the_project_s_folder_as_a_repository_is_compared_like_any_other` | `left: []`, `right: ["created hooks/post-commit"]` |
| F1 | `the_project_s_git_directory_is_met_once_wherever_it_lies` | `nested/.git` |
| F1 | `a_repository_in_a_build_or_dependency_folder_is_found_like_any_other` | `left: [[], []]` |
| F1 | `a_build_folder_that_cannot_be_listed_is_a_finding` | `left: []`, `right: ["unreadable target"]` |
| F1 | `each_walk_has_a_limit_of_its_own` | `assertion failed: cut.truncated` |
| F1 | `a_repository_in_a_new_worktree_is_a_copy_only_when_it_is_the_same` | `another config`: `left: []` |
| F2 | `the_remotes_of_a_new_submodule_lead_to_no_place_in_the_project` | `remote.origin.url = <project>/data/x.git`: `left: []` |
| F2 | `an_address_from_the_project_s_own_config_is_plain_for_the_remote_of_a_submodule` | `<project>/data/x.git/`: `left: []` |
| F5 | `a_changed_pointer_of_a_worktree_leads_to_a_git_file_that_leads_back` | `<project>/moved/.git`: `left: ["worktree-pointer .git/worktrees/w/gitdir"]` |
| F5 | `the_judge_takes_exactly_what_the_table_lists`, `plain_data_is_no_finding_and_anything_else_in_its_place_is_one` | the example `subtree-cache/12/<id>` |

The other five are existing tests from the next section, whose lists have more or other lines.

Not seen failing there:

- Controls that pass on both: `a_project_with_repositories_as_test_fixtures_is_pushed_and_landed`,
  `a_new_worktree_of_a_project_with_fixtures_lists_nothing`,
  `a_new_submodule_is_not_placed_over_a_repository_a_pointer_leads_to`,
  `a_nested_checkout_in_a_new_worktree_is_no_copy`.
- Tests of fields and functions that code lacks: `an_older_baseline_is_judged_as_far_as_it_looked`,
  `an_older_baseline_names_a_git_directory_by_the_pointer_that_led_to_it`,
  `an_older_record_covers_the_whole_project_once_something_is_accepted`,
  `a_walk_of_the_build_folders_cut_short_is_settled_like_the_others`,
  `an_address_leads_where_git_takes_it`, `a_folder_that_cannot_be_asked_is_an_error`,
  `a_name_has_a_place_in_a_git_directory_whatever_its_case`,
  `a_place_in_the_project_is_known_by_the_folder_and_not_by_its_spelling`.

Every test the plan names exists. Two entries of its list have no name there: the changed copies in a new worktree
are in `a_repository_in_a_new_worktree_is_a_copy_only_when_it_is_the_same`, and the pointers that stay a finding
are in `a_changed_pointer_of_a_worktree_leads_to_a_git_file_that_leads_back`.

## Changed expectations of existing tests

- `a_project_folder_that_becomes_a_repository_is_a_finding`,
  `a_config_git_reads_without_an_entry_is_accepted_by_what_it_says`: the project's folder is compared as a
  repository, so its new or changed `config` and `commondir` are listed as well.
- `a_git_directory_behind_a_pointer_or_a_link_is_compared_in_full`: a nested one is named by its place.
- `a_link_in_place_of_a_submodule_git_directory_is_a_finding`, `a_link_above_a_nested_repository_is_a_finding`:
  the repository is also found at its new place.
- `what_is_not_on_the_list_is_a_finding_and_everything_below_it_too`: the repository in it is named.
- `a_nested_git_under_a_skipped_directory_is_not_walked` is replaced by
  `a_repository_in_a_build_or_dependency_folder_is_found_like_any_other`.

## Cost of one look

Release build, warm cache, on a machine with other work. Each round is the median of five looks; before and after
took turns. The table has the median of the rounds: 10 for the first tree, 6 for the second.

| Tree | Entries | Before | After |
|---|---|---|---|
| 25,000 folders with 20 files each | 525,278 | 1533 ms | 1397 ms |
| the same with as much again in two build folders | 1,050,530 | 1410 ms | 3145 ms |

Single rounds of the first tree took 1165 to 1817 ms before and 1136 to 2273 ms after, so the difference between
its two numbers is noise. A measurement of the code without F5 gave 1261 and 1305 ms for the first tree, and 1251
and 2857 ms for the second. Both are within the bound of a quarter for the first tree.

## Public API

- `planted::SKIP_DIR_NAMES` is `planted::BUILD_DIR_NAMES`.
- `planted::Finding` has a private field, so it cannot be built outside its module.
- `planted::Snapshot` has two more private fields with a serde default. Its version stays 3.

## Checks taken out once

Each was taken out alone. The library tests of the check ran each time, and `launcher_push` where it is named.

| Check | Failing tests (message) |
|---|---|
| the question asked of a folder of the checkout | 15 library tests, among them `a_folder_laid_out_as_a_repository_is_compared_like_the_project_s_own` (`nested-git docs: []`); in `launcher_push` `a_run_that_leaves_a_repository_waits_for_the_owner` and `a_one_off_that_leaves_a_repository_is_not_landed` (`landed 1 commit(s)`) |
| the same in a git directory | `what_git_lfs_keeps_for_a_while_is_no_program_and_no_repository` (`left: []`) and 5 more |
| `objects` with an execute bit | `the_layout_is_the_one_git_goes_by` (`an executable as objects`) |
| the layout with a `commondir` | `the_layout_is_the_one_git_goes_by` (`a commondir`), `a_project_folder_that_becomes_a_repository_is_a_finding` |
| the execute bit of a git-lfs file, and of one that ends in `.lock` | `what_git_lfs_keeps_for_a_while_is_no_program_and_no_repository` (`right: ["created .git/lfs/tmp/a"]`, `right: ["created .git/lfs/tmp/c.lock"]`) |
| the finding's own knowledge of its git directory | `a_folder_laid_out_as_a_repository_is_compared_like_the_project_s_own` (`in_git_dir: false`) and 9 more; `launcher_push` passes, because `nested-git` stops a push by itself |
| the walk of the build folders | `a_repository_in_a_build_or_dependency_folder_is_found_like_any_other` (`left: [[], []]`) and 6 more |
| its own budget | `each_walk_has_a_limit_of_its_own` (`left: [false, true, false]`), `a_walk_of_the_build_folders_cut_short_is_settled_like_the_others` |
| its own answer in `cuts` | the same two |
| a folder that cannot be listed | `a_build_folder_that_cannot_be_listed_is_a_finding` (`left: []`), `a_folder_of_the_checkout_that_can_no_longer_be_listed_is_a_finding` |
| copies in a new worktree at all | `a_repository_in_a_new_worktree_is_a_copy_only_when_it_is_the_same`; in `launcher_push` `a_new_worktree_of_a_project_with_fixtures_lists_nothing` |
| a copy has the same entries | `a_repository_in_a_new_worktree_is_a_copy_only_when_it_is_the_same` (`another config`) |
| a copy has no key that runs a program | the same (`nested-git trees/n/tests/one.git: []`) |
| the folder is a worktree of the project | the same (`nested-git trees/m/tests/one.git`) |
| a copy has no `.git` in its path | `a_nested_checkout_in_a_new_worktree_is_no_copy` (`left: []`) |
| how far an older baseline looked | `an_older_baseline_is_judged_as_far_as_it_looked` (`version 1: unchanged`) and 3 more |
| the names of an older baseline | `an_older_baseline_names_a_git_directory_by_the_pointer_that_led_to_it` |
| the address of a remote | `the_remotes_of_a_new_submodule_lead_to_no_place_in_the_project` (`left: []`), `an_address_from_the_project_s_own_config_is_plain_for_the_remote_of_a_submodule` |
| the ending `.git` | `the_remotes_of_a_new_submodule_lead_to_no_place_in_the_project` (`<outside>/other`) |
| the git directory as a second start | the same (`../../../data/x.git`) |
| the project's folder under another spelling | `a_place_in_the_project_is_known_by_the_folder_and_not_by_its_spelling` (`""`) |
| the exception from the project's own config | `an_address_from_the_project_s_own_config_is_plain_for_the_remote_of_a_submodule`; in `launcher_push` `a_submodule_the_project_itself_keeps_lists_nothing` |
| a repository that is none any more counts as removed | `a_folder_that_is_no_repository_any_more_is_gone_as_one` (`changed docs/config`) |
| no submodule over a repository a pointer leads to | `a_new_submodule_is_not_placed_over_a_repository_a_pointer_leads_to` |
| each of the 7 rows for `git subtree split` | `the_judge_takes_exactly_what_the_table_lists`, `plain_data_is_no_finding_and_anything_else_in_its_place_is_one`; in `launcher_push` both tests of ordinary work (`after: git subtree split`) |
| their content, an id and the line `1` | the same two library tests |
| a pointer that leads to the new place is accepted | `a_changed_pointer_of_a_worktree_leads_to_a_git_file_that_leads_back` (`moved/.git`), `a_worktree_that_was_moved_does_not_stop_a_push` |
| the pointer that leads back | the same two (`elsewhere/.git`: `left: []`) |

## Closing runs

One after the other on the final code, each with exit status 0:

| Run | Result |
|---|---|
| lib `launcher::` | 482 passed |
| lib `oneoff::` | 449 passed |
| `launcher_push`, `launcher_e2e`, `launcher_degraded` | 130 passed |
| `oneoff_e2e` | 85 passed |
| `spawn_seam_guard`, `async_blocking_guard`, `ui_thread_blocking_guard` | 24 passed |
| lib `render_escape_guard` | 23 passed |
| `cargo fmt --check` | clean |
| clippy, host and `aarch64-apple-darwin`, `--locked --all-targets -- -D warnings` | clean |

`Cargo.toml` and `Cargo.lock` are unchanged.

## What stays a finding by design

- The socket and the folder of git's file monitor. Place and type can be seen, but no read of a socket shows whose
  it is. One acknowledgment settles them.
- A changed `gitdir` that names no `.git` file of the project, one that is reached through a link, or one that does
  not lead back. A worktree that was moved out of the project is among these.
- An address that begins with `~`, a relative one without a known start, and one that cannot be resolved.
- A repository in a new worktree that differs in a recorded entry from the project's, or has a key that runs a
  program.
- A new repository whose `HEAD` or `commondir` says something git does not accept: the layout alone counts.

## Limits

- Of a project folder that is a repository itself, only names that have a place in a git directory are compared.

After the landing message was changed, lib `oneoff::` (449 passed), `launcher_push` (70), `oneoff_e2e` (85),
`cargo fmt --check` and the host clippy ran again, all clean. `a_one_off_that_leaves_a_repository_is_not_landed`
failed before the change with `the run has no recorded head to merge (3 git-relevant planted finding(s) …)`.

On the merge commit `885b7ec2`, `cargo fmt --check`, the host clippy and `cargo test --locked --no-fail-fast`
(6277 passed, 0 failed, 21 ignored) ran clean.

## Not checked

- The program on macOS. The code was linted for it, and not run.
- A file system that ignores case. The comparison of folders is tested with a link in place of the other spelling.
- A git without `git subtree`. The step is then left out and says so.
