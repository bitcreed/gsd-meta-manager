---
quick_id: 261226-1hs
phase: quick-261226-1hs
plan: 01
status: complete
subsystem: launcher
tags: [push, secret-scan, worktrees, caps, tests]
completed: 2026-12-26
commits: 6
---

# Quick 261226-1hs: Review findings (round 2), set 1 Summary

A push is scanned against what the pinned remote has, the git directories of worktrees are compared
in full, ordinary git work no longer stops a push, and a run at its dispatch cap can be closed.

## Commits

| Commit | Finding | What |
|--------|---------|------|
| 6e0c3af9 | F1 | everything a push adds to the remote is scanned, whoever committed it and in whichever run |
| 33c35e49 | F2 | the git directories of worktrees, and of submodules inside them, are recorded and compared in full |
| 2fb35ea4 | F3 | something that is only gone, or a plain new submodule config, does not stop a push |
| bf76d989 | F4 | a run that needs no further dispatch can be closed at its dispatch cap |
| 4dd9b976 | F5 | five guards got a test that fails without them |
| 8f4423c9 | F6 | the live tests remove their two socket files, also when an assertion fails |

No finding was judged wrong.

## Tests seen failing first

- **F1**, `launcher_push`, 20 passed and 10 failed on the old source:
  `a_commit_made_before_the_run_and_never_pushed_is_scanned`,
  `a_credential_of_a_paused_run_stops_the_next_run`,
  `a_credential_of_a_refused_run_also_stops_the_next_run`,
  `a_project_without_a_commit_is_scanned_from_its_first_commit_on`,
  `a_push_destination_that_is_read_from_elsewhere_gets_no_push`,
  `a_remote_that_cannot_be_asked_gets_no_push`,
  `a_run_that_leaves_its_project_without_a_commit_has_nothing_to_push`,
  `the_repository_that_is_asked_is_the_one_pushed_to`,
  `what_another_remote_had_does_not_narrow_the_scan`,
  `the_work_of_the_first_launch_is_pushed_when_the_second_adds_nothing`.
  `what_another_remote_had_does_not_narrow_the_scan` was reworked afterwards; the version in the
  commit was seen failing with its guard removed, not on the old source.
- **F2 and F3**, `launcher::push::planted`, 9 failed on the old source:
  `a_git_directory_among_the_worktrees_is_compared_in_full`,
  `a_git_file_is_accepted_only_for_a_worktree_of_the_project_or_its_submodule`,
  `a_new_submodule_config_blocks_only_with_a_key_that_runs_a_program`,
  `a_worktree_named_like_a_file_of_a_git_directory_is_judged_like_any_other`,
  `every_key_in_the_extended_list_is_returned`, `pointers_are_resolved_through_links`,
  `the_config_and_hooks_of_a_worktree_git_dir_are_compared`,
  `the_files_of_a_submodule_git_dir_are_compared_with_the_baseline`,
  `what_is_gone_is_listed_and_does_not_block`. In `launcher_push`,
  `ordinary_work_with_worktrees_and_clones_does_not_stop_a_push` failed too.
- **F4**, `launcher_caps`: `a_run_that_only_needs_closing_is_closed_at_its_dispatch_cap` failed with
  "cap exhausted: the run has used 3 of its 3 dispatches".
- **F6** has no failing test: both live tests left their sockets before the change (4 files), and the
  folder listing was the same before and after them with it.

## Mutation record

Each guard was removed, the named test failed, and the guard was put back.

F5:

| Guard removed | Test | Result without it |
|---------------|------|-------------------|
| `lift_park` | `an_acknowledged_push_of_an_already_pushed_run_lifts_the_park`, `an_acknowledged_push_with_nothing_to_push_lifts_the_park` | "parked" instead of "done" |
| cap check in `launch_detached` | `a_used_up_cap_refuses_a_detached_launch_before_it_detaches` | another message, "no launcher state directory" |
| the class of an IPv4-compatible address | `denied_addresses_name_their_class` | `None` instead of "reserved" |
| count of missing objects | `a_missing_object_is_counted_as_unreadable` | 0 instead of 1 |
| length check of an object body | `a_body_that_is_not_all_there_is_an_error` | `Ok(1)` instead of an error |

Parts of F1 to F3 that no old-source failure shows: tags in the remote's refs, the run's own work
first, the cut skip list (`a_long_skip_list_is_cut_and_says_by_how_much`), one read per object
(`an_object_in_both_lists_is_read_once`), dropping refs of another remote, both checks of the push
destination, `a_directory_of_git_directories_that_cannot_be_listed_is_a_finding`,
`a_new_submodule_config_that_is_not_understood_in_full_blocks`, `what_a_walk_did_not_reach_is_not_gone`.

## Inferred decisions

- F1: a commit the remote names when asked has already left the machine. Nothing else narrows the
  scan: no start commit, no recorded earlier push.
- F1: a remote that cannot be asked is reported through the existing `PushFailed`, so the
  `push-failed` log line stays.
- F1: `TipPush.scan_base` stays and only sets the order: the run's own work is read first.
- F1: objects over the budget stay counted and named as not scanned.
- F1: the start commit recorded by an aborted first launch is kept.
- F2: no new snapshot version, because an ordinary checkout gains no entries.
- F2: the git files of worktrees are recorded outside the walk's budget.
- F3: a removed entry is still listed but never git-relevant.
- F3: the list of config keys that run a program was completed against git's documentation, and also
  covers the git-lfs keys, `core.attributesFile` and `protocol.*.allow`.

**Reversed on purpose:** one assertion in
`the_files_of_a_submodule_git_dir_are_compared_with_the_baseline` expected a removed entry to be
git-relevant; it now expects that it is not.

## Deviations from the plan

- F1: the push destination is also checked by asking git which address it would use, and the push is
  refused when that is not the pinned one.
- F1: a run that leaves its project without any commit has nothing to push instead of being refused.
- F3: a path the walk did not reach is looked at again before it counts as removed, and a directory of
  git directories that cannot be listed is a finding.

## User-visible changes

- A push first asks the remote what it has. If the remote does not answer, the push fails with a
  message and a `push-failed` log line, and nothing is sent.
- The user's own commits that were never pushed are part of the scan and can stop a push.
- A project without a commit reports that there is nothing to push.
- The list of files that were not scanned shows 50 entries and says how many more there are.
- Removed files, removed worktrees and plain new submodule configs no longer park a run. A changed or
  added config or hook in the git directory of a worktree, or of a submodule inside it, does.
- A run at its dispatch cap can be launched again when it only needs closing.
- docs/DRIVER-SANDBOX.md and docs/CONFIGURATION.md describe this.

Public API: no public signature, field or variant changed.

## Verification

At the last commit: `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` are
clean. Passed: library tests matching `launcher` 647, `launcher_push` 33, `launcher_caps` 25,
`launcher_e2e` 41, `launcher_reconcile` 7, `spawn_seam_guard` 12, `async_blocking_guard` 8,
`ui_thread_blocking_guard` 3, `oneoff_runtime_seam_guard` 2, and the live tests
`the_final_profile_closes_every_audited_channel` and `the_network_namespace_leaves_only_the_egress_bridge`.
After F3, before F4: library tests matching `oneoff` 319 and `oneoff_e2e` 75.

## Not checked

- The full test suite was not run here.
- `sandbox_isolates_host_credentials_and_services` was changed for F6 and compiles; it was not run.
- No push to a hosted remote was made; the tests use local repositories.
- Only the git version installed on this machine was used.

## Self-Check: PASSED

All six commits are in the branch and every test named above exists.
