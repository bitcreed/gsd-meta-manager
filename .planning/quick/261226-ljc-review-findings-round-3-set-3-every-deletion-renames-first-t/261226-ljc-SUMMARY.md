---
quick_id: 261226-ljc
phase: quick-261226-ljc
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, git, cleanup, discard, landing, lfs, submodules, processes]
requires: []
provides:
  - "one order for every deletion of a clone, a run folder and a run's branch: rename, prove, delete"
  - "src/oneoff/unshown.rs: the proof for what no listing of git's shows"
  - "src/oneoff/occupants.rs: whether a scope or a process of the run is alive"
  - "src/launcher/push/planted/plain.rs as the one list of git's own plain data"
affects: [land, recycle, store, launch, docs]
tech-stack:
  added: []
  patterns: ["a token that gives the name back when it is dropped", "a test hook that makes one git call of the proof fail", "a per-thread stand-in for the look at processes"]
key-files:
  created: [src/oneoff/unshown.rs, src/oneoff/occupants.rs, src/launcher/push/planted/plain.rs]
  modified: [src/oneoff/removal.rs, src/oneoff/removal_proof.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/oneoff/launch.rs, src/oneoff/store.rs, src/oneoff/mod.rs, src/oneoff/testing.rs, src/launcher/push/planted.rs, tests/oneoff_e2e.rs, tests/oneoff_runtime_seam_guard.rs, docs/CONFIGURATION.md, docs/ARCHITECTURE.md]
decisions:
  - "Every deletion renames first, then proves, then deletes; without a deletion the name is given back"
  - "A crashed run in whose clone somebody works is left untouched, like one with an active scope"
  - "An untracked directory that a tool marked as its cache does not keep a clone"
completed: 2026-12-26
actuals:
  tokens: 76400
  tasks: 3
  commits: 17
plan_head_before: 378867ab573c65bc5cc545bf342d392a0ad552f0
plan_head_after: ccaad962de78af9aa348f5ff48bbbc07534b1d5d
---

# Quick 261226-ljc: Every deletion renames first, then proves, then deletes Summary

A clone, a run folder and a run's branch are set aside under another name, proved there, and only
then deleted. The proof covers submodule directories, files in `.git`, LFS objects, tags and the
bytes of tracked files, and nothing goes while a scope or process of the run is alive.

## Commits and tests

Each test below for F1, F4 to F8, F11 and F12 was seen failing on 378867ab. Unless another message is
given, it failed because the clone was gone: `removed the run's clone; kept its record (2 KiB)`.

| Finding | Commits | Tests seen failing |
|---|---|---|
| F14 | 96a742b4 | Three tests for guards that were there; seen failing with the guard switched off, see Mutations |
| F7 | 6a24ace8 | `a_file_written_right_before_the_clone_is_set_aside_keeps_it` |
| F5 | 6185f8cb, b3bd26fe, ccaad962 | `a_file_in_the_git_directory_keeps_the_clone`, `a_file_in_the_git_directory_of_a_worktree_keeps_the_clone` |
| F1 | 6047fb0a | `files_in_the_directory_of_a_submodule_keep_the_clone` (file and planning file), `files_of_a_nested_repository_whose_git_directory_is_gone_keep_the_clone` |
| F4 | 0b38f948, 8c1f6389 | `an_lfs_object_the_project_lacks_keeps_the_clone`, `a_tracked_file_whose_bytes_the_project_cannot_give_back_keeps_the_clone`, `a_file_in_a_worktree_with_other_bytes_than_git_writes_keeps_the_clone` |
| F6 | 36bd0de2 | `a_tag_the_project_lacks_keeps_the_clone_after_the_landing` and the tag row of the `KEPT` table |
| F11 | 94d4e009 | `a_file_with_a_blank_name_keeps_the_clone_after_the_landing` |
| F8 | ee930777, 8c1f6389 | `a_landed_clone_goes_only_when_nobody_works_in_it`; `a_dead_run_is_left_as_it_is_while_somebody_works_in_its_clone` (the scan recovered 1 run, with no warning) |
| F12 | 393815a7 | `discard_changes_nothing_while_the_run_may_still_be_at_work`: exit 0 where 1 was expected, `task land discard: discarded oneoff-...` with the scope active |
| Cache limit | 89a071a0 | `cache_folders_do_not_keep_a_clone` and its two counterparts, new with the feature |
| Proof, docs | 10d3324d, e436751f | see Mutations |
| Clippy, test cleanup | 47815fd1, 6b5ad3f0 | none |

`a_discard_that_cannot_begin_changes_nothing` failed on 378867ab too ("Permission denied", with the
branch already gone).

## Decisions

- Every deletion means all three subjects of `judge`, the branch too.
- `slim_locked`: checks, `judge`, then what is read or written on the way (spend, SUMMARY from the
  set-aside clone, `pruned` in run.json), then `remove`. If one of these fails, the name is given back.
- A `work` that was made again by path meanwhile stays, is listed and has a reason in run.json. It
  goes only when there is no file in it. `slim_keeps`, `has_leftovers` and `remove_litter` know all
  three names of a clone; `clones_in` lists `work.aside` when that is what is there.
- The proof reads files before it runs git: worktree pointers, unfinished operations, other
  repositories, `.git`, the planted-file check, submodule directories, LFS objects, then commits and
  tags, then changes and untracked files, then contents. No reason of an existing `KEPT` row changed.
- [inferred] A crashed run in whose clone somebody works is treated like one with an active scope:
  nothing is recovered or recorded, the scan names the process in a warning, a later scan takes it
  up. A landed run's clone is kept with the reason, as for any other reason.
- `discard`, under the land lock: live, starting, scopes and processes first ("nothing was
  discarded"), then the folder is set aside and looked at again, then the branch goes and its fate is
  written into the set-aside run.json, then the folder goes. So a refusal leaves both.
- Tags are compared by name and by object. The message keeps its form.
- [inferred] The `.gitignore` of a cache directory may have comments and empty lines beside the one
  pattern `*`. `CACHEDIR.TAG` is a regular file with the standard signature. The directory itself is
  untracked and not a link.
- A warning beside an answer is an error for the calls in the project as well.
- A name from git with a replacement character in it counts as not known, never as "not there".
- An LFS object is looked for in the default place of the project's store; without it there, the
  clone stays.
- No dependency was added.
- `random_sequences_lose_nothing` keeps its default of 24 runs: the time of the proofs did not grow
  by more than half (45.7 s before, 31 to 44 s after, on a machine with other load).

## Mutations

Each guard was switched off alone, and `--lib oneoff::` was run.

| Switched off | Noticed by, with message |
|---|---|
| a warning beside an answer refuses (F14) | `a_warning_beside_an_answer_from_the_clone_keeps_it`: "a ref was left out: ()"; `a_warning_beside_an_answer_from_the_project_keeps_the_clone`; `a_folder_that_only_looks_like_a_cache_keeps_the_clone` |
| unfinished operations of worktrees (F14) | `an_unfinished_rebase_in_a_worktree_keeps_the_clone`: "only the rebase knows the edit: ()" |
| branches a rebase holds (F14) | `a_commit_only_in_a_branch_that_a_rebase_holds_keeps_the_clone`: "the end of the rebase moves main: ()" |
| submodule directories | the `KEPT` table: "a file in a submodule: ()"; `work_that_git_does_not_show_is_not_lost_by_any_operation`: "lost File { name: "vendor/lib/fix.c""; `random_sequences_lose_nothing` (seed 8); two tests in unshown.rs |
| LFS objects | three tests in unshown.rs; the kill proof and the write proof: "lost LfsObject" |
| the walk of `.git` | the `KEPT` table: "a file in .git: ()"; the proof: "lost File { name: ".git/sdd/progress.md""; two tests in unshown.rs, again after ccaad962 |
| contents of tracked files | four tests in unshown.rs: "gone: landed ..." |
| the name of a tag | `a_tag_the_project_lacks_keeps_the_clone_after_the_landing`; the `KEPT` table; the proof: "lost Tag" |
| the look before the rename | `a_clone_somebody_works_in_is_not_even_renamed` |
| the look after the rename | `a_process_that_comes_right_before_the_rename_gives_the_name_back` |
| giving the name back | 35 tests |

## Changed expectations

- `a_discard_that_is_killed_at_any_step_never_comes_back`: a run that was set aside and not begun is a listed
  run with everything in it after the next holder of the land lock, so the check asks for that.
- tests/oneoff_e2e.rs, `a_failed_discard_leaves_no_stale_branch_ref` is replaced by
  `a_discard_that_cannot_begin_changes_nothing`: the folder is set aside before the branch goes, so a
  discard that cannot rename leaves branch and folder. The old property, no stale ref when the
  removal fails after the branch went, is in the lib test
  `a_discard_that_fails_after_the_branch_went_leaves_no_stale_ref`.
- `nothing_but_the_rule_deletes_in_the_one_off_code` looks for more words that delete than before.
- `NEUTRAL_FILES` in tests/oneoff_runtime_seam_guard.rs has the two new files.
- Two rows of the `KEPT` table have other fixtures and the same reasons, equal to those of ba965f2a:
  an index that starts with `DIRC`, and an unreadable directory below `node_modules`.
- Two resume tests in tests/oneoff_e2e.rs wait for the run they start last, so its daemon ends before
  the fixture removes the folder it works in.

## User-visible changes

- More reasons keep a clone, each naming what was found: files in `.git` that are not git's own, files
  in a submodule's directory, LFS objects or tags the project lacks, tracked files with other bytes
  than the commit gives, files with a blank name, and a scope or process that is alive or gives no
  answer. Blank names are shown in quotes.
- `work.aside`, `<run-id>.aside` and `gsd-oneoff/<run-id>.aside` are names on the way.
- `task land discard` refuses while the run may be at work, names the scope or the process and says
  that nothing was discarded. A discard that cannot begin changes nothing.
- The scan warns "left alone: ..." about a crashed run whose scope or processes are alive.
- An untracked directory that a tool marked as its cache no longer keeps a clone.

No command, option or record field changed. One library function has another signature:
`verified_summary` in store.rs takes the clone's folder as a second argument.

## Shared list

The other item was merged into master while this one was under way, so plain.rs is master's file, byte
for byte. It has one call site in the removal: `counts()` in src/oneoff/unshown.rs. planted.rs got only
the `mod` line, with `allow(dead_code)`, because this branch has the list without the check that uses
the rest of it.

A merge with master beb5814a has two conflicts:

- src/launcher/push/planted.rs: `pub(crate) mod plain;` (no `allow`) and master's `use plain::...`.
- src/oneoff/removal.rs: this branch's side; it contains master's two fixture changes.

That combination was built in a throwaway worktree: fmt and clippy (Linux) clean; `--lib oneoff::` 380,
`--lib launcher::push` 131, `oneoff_e2e` 81, `launcher_push` 55 and two guards passed. It showed three
tests that depended on what a landing compares before the proof; ccaad962 makes them independent of it.

## Deviations from Plan

**1. [Rule 1 - Bug] What shows that a resolver session was started.** The plan names the attempt's
baseline. The attempt's `report/` folder is used: it is made right before the session starts, so an
attempt without a session needs no answer about a scope.

**2. [Rule 1 - Bug] A test left a daemon behind.** Two resume tests ended while their last run was
starting. See Changed expectations.

## Checks

- `--lib oneoff::` 380 passed; `--lib launcher::push::planted` 52; `oneoff_e2e` 81; `spawn_seam_guard` 12,
  `oneoff_runtime_seam_guard` 2, `async_blocking_guard` 8, `ui_thread_blocking_guard` 3; after ccaad962 the 17 tests of unshown.rs again.
- `GSDMM_PROOF_RUNS=400`: 6 passed, seeds 0 to 399, 98.8 s.
- `cargo fmt --check` clean. Clippy clean for Linux, `x86_64-pc-windows-gnu`, `aarch64-apple-darwin`.
- After the e2e tests no process of the test binaries was left.

Not checked: nothing was run on macOS. The reader for `lsof` was tested on recorded text only. The full
suite is left to the coordinator.

## For 261226-ljd

- A failing git: `stops::failing(|command| ..., || work)` in removal.rs; the calls ask
  `may_ask_git(command)`.
- The run's branch: `own_branch` under the land lock (gives a set-aside branch its name back first),
  `run_branch` without it.
- `slim_locked`: finish an old removal, `judge`, then spend, SUMMARY and `pruned`, `remove`, then what
  was written meanwhile.
- `discard`: lock, live or starting, scopes and processes, set the folder aside, look again, the branch
  and its fate in the set-aside run.json, `remove`.

## Known Stubs

None.

## Self-Check: PASSED
