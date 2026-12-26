---
quick_id: 261226-l5p
phase: quick-261226-l5p
plan: 01
status: complete
subsystem: launcher
tags: [push, planted-files, submodules, worktrees, hooks, tests]
completed: 2026-12-26
key-files:
  created: [src/launcher/push/planted/plain.rs]
  modified: [src/launcher/push/planted.rs, tests/launcher_push.rs, docs/DRIVER-SANDBOX.md]
actuals:
  tokens: 52900
  tasks: 3
  commits: 8
commits: 8
plan_head_before: 378867ab573c65bc5cc545bf342d392a0ad552f0
plan_head_after: de85ca06f4d59e6d98779712720832d08b646bc7
---

# Quick 261226-l5p: Review findings (round 3), set 1 Summary

Everything new or changed in a git directory of the project is a finding unless it is on a list of
plain data by place, type and content. Honest projects launch and push with nothing listed.

## Commits

| Commit | Finding | What |
|--------|---------|------|
| f4c8ba6a | F9 (3), (4) | two guards got a test that fails without them |
| 2095a064 | F1, F2 | the git directories are compared in full by one walk that nothing in them ends |
| c4570169 | F3 | `core.worktree` is accepted only at the submodule's own place |
| 8d24d162 | F7 | an ordinary `submodule.<name>.update` value does not stop a push |
| f966b17f | F4 | changed files in the folder `core.hooksPath` names are listed |
| 5f44c9fb | all | honest projects launch and push, with real git and through the binary |
| 1bd63339 | all | `docs/DRIVER-SANDBOX.md` describes the rule |
| de85ca06 | - | a pattern clippy asked for, no change in behavior |

F1 and F2 share one commit: the same walk settles both. No finding was judged wrong.

## Tests seen failing first

All on the source of 378867ab, unless noted.

- **F1:** `a_link_in_place_of_a_submodule_git_directory_is_a_finding`,
  `a_link_above_a_nested_repository_is_a_finding`,
  `plain_data_is_no_finding_and_anything_else_in_its_place_is_one`,
  `what_is_not_on_the_list_is_a_finding_and_everything_below_it_too`,
  `a_file_that_cannot_be_read_is_a_finding`,
  `a_folder_of_the_checkout_that_can_no_longer_be_listed_is_a_finding`,
  `a_git_directory_behind_a_pointer_or_a_link_is_compared_in_full`,
  `a_git_directory_belongs_to_what_the_walk_found_and_not_to_its_name`,
  the test of the separate budgets (`a_flood_of_objects_stops_the_push…`),
  `a_link_beside_an_older_baseline_is_a_worktree_pointer`, `a_baseline_of_version_2_counts_as_none`,
  `the_pointer_of_a_new_worktree_names_a_git_file`,
  `alternates_are_accepted_only_inside_the_project_s_git_directory`,
  `a_worktree_config_is_accepted_when_it_is_new_and_not_when_it_changes`,
  `a_new_config_holds_only_known_keys`; through the binary
  `a_link_where_a_submodule_s_git_directory_was_parks_the_run`.
- **F2:** `a_file_named_head_does_not_end_the_walk`.
- **F3:** `a_new_submodule_at_its_own_place_is_no_finding`,
  `a_new_submodule_config_names_no_place_but_its_own`,
  `a_git_file_is_accepted_only_for_a_worktree_of_the_project_or_its_submodule`.
  `a_new_submodule_is_not_placed_in_or_above_a_git_directory_of_another_name` was seen failing on the
  new source without its check, not on the old source.
- **F7:** `a_new_submodule_config_with_an_ordinary_update_does_not_block`.
- **F4:** `changed_files_in_the_project_s_own_hooks_folder_are_listed`,
  `a_link_in_place_of_the_hooks_folder_is_listed`,
  `a_hooks_folder_elsewhere_is_not_read_and_one_in_a_git_directory_blocks`,
  `the_hooks_folder_of_an_included_config_is_compared_too`.
- **Honest projects**, also failing before:
  `a_sparse_worktree_of_a_project_with_config_per_worktree_lists_nothing`,
  `a_run_that_clones_submodules_and_adds_a_worktree_is_pushed`,
  `ordinary_git_work_behind_a_pointer_file_lists_nothing`,
  `work_that_was_not_finished_waits_for_the_user`. The other honest-project tests passed before and
  pass now; they are controls.

## Guards of F9, taken out one at a time

| Guard | Old source | New source |
|-------|------------|------------|
| (3) what cannot be looked at counts as changed | `what_cannot_be_looked_at_any_more_is_changed_and_not_gone` failed, `nested: []` | the same test failed, `nested: ["unreadable nested"]`, and three others with it |
| (4) a linked `HEAD` counts as a `HEAD` | `a_submodule_whose_head_is_a_link_is_compared_like_any_other` failed, `left: []`, `right: ["created .git/modules/lib/hooks/post-checkout"]` | the same test failed: the new index, object and ref in it were listed, `right: []` |

For (4) the test also asserts that new refs, objects and the index of such a submodule are no
finding. Without that part the new source did not notice the missing guard.

## Decisions

All marked inferred, from the plan:

- No shape of project is excepted; each entry of the list has a fixed place, type and content.
- The list is in `src/launcher/push/planted/plain.rs`. `is_plain(git_dir, kind, inside)` and
  `is_git_directory` are `pub(crate)` and need no snapshot, baseline or project.
- `shallow` is judged like any other entry.
- With a pointer file or a link for `.git`, entries keep the name `.git/<inside>`. A `.git` that leads
  outside the project is not followed.
- The walk decides which git directory and kind an entry belongs to; the snapshot keeps it.
- The baseline has format version 3. Version 2 was in no release and counts as no baseline. Version 1
  is still compared.
- The walk of the git directories has its own budget of 1,000,000 entries. `truncated` is set when
  either walk was cut short. `scan-incomplete` applies only to the walk that was cut short at launch.
- Without a baseline, a link or an unreadable folder where a git directory belongs is a worktree
  pointer. The project's own submodules are not listed.
- A run that ends in the middle of a rebase, a bisect or a series of picks waits for the user.
- A hook is never plain data, also not those git-lfs installs.
- `submodule.<name>.update` is harmless only as `checkout`, `merge`, `rebase` or `none`.

## Changed expectations in existing tests

| Test or helper | Change | Reason |
|----------------|--------|--------|
| `write_git_dir` | also makes `objects` and `refs` | git takes only such a folder for a repository |
| `a_git_file_is_accepted_only_for_a_worktree_of_the_project_or_its_submodule` | the submodule's config has to lead back; pointers into `.git/modules` are accepted | both sides have to name each other |
| `a_commondir_in_a_nested_or_submodule_git_dir…` | also lists the unknown folder and its file | against a baseline an unknown name is a finding |
| `as_version_1` | drops what version 3 added | it builds what version 1 recorded |
| `a_truncation_the_baseline_had_too…` | its comment names two budgets | there are two |

## What users see

- More findings stop a push: any unknown name, link, unreadable entry or unsound content in a git
  directory.
- A new kind of finding, `unreadable <path>`, stops the push.
- Changed files in a `core.hooksPath` folder inside the project are listed and do not stop the push.
- Ordinary `update` values, new submodules at their own place and the project's own submodules without
  a baseline are not listed.
- A run launched by a build that wrote format version 2 is checked without a baseline.

Public API: `FindingKind` has the new variant `Unreadable`. `Snapshot` has private fields now, so code
outside the module cannot build it as a literal. No signature changed. No dependency was added.

## Deviations from the plan

- **[Rule 2]** The place of a new submodule may also not overlap a git directory with another name.
- **[Rule 1]** One commit after the tests for a clippy lint.

## Checks

| Check | Result |
|-------|--------|
| `--test launcher_push` | 44 passed |
| `--lib launcher` | 685 passed |
| `--test launcher_e2e` | 41 passed |
| `--test launcher_degraded` | 19 passed |
| `--test spawn_seam_guard` | 12 passed |
| `--test async_blocking_guard` | 8 passed |
| `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | clean |
| `--lib oneoff` | 356 passed, 1 failed, see below |

Not run: the full suite and macOS. The git-lfs test uses a stand-in filter, not git-lfs itself. The
binary tests use the stand-in tools of the test suite, not the real sandbox.

## Open: one test outside this item

`oneoff::removal::tests::a_clone_with_anything_the_project_lacks_is_kept_and_says_what` fails. The clone
is still kept; the reason it gives is a different one, because this check refuses first. The file
belongs to another item and was not edited. Its fixtures need three changed lines:

- "an index git cannot read": write `DIRC garbage` instead of `garbage` to `.git/index`.
- "a directory nobody can read": use `ignored_build(w, "node_modules/x")` and set the permissions on
  `build/node_modules` instead of `build/locked`.

With these lines `--lib oneoff::removal` passes, 10 tests.

## Self-Check: PASSED
