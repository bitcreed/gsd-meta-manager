---
quick_id: 261223-oac
phase: quick-261223-oac
plan: 01
subsystem: state-reader, agents, git-tab
tags: [state-reader, agents, git-tab, worktrees, review-findings]
status: complete
completed: 2026-12-24
requirements-completed: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10]
key-files:
  modified:
    - src/state_reader/git_ops.rs
    - src/state_reader/mod.rs
    - src/state_reader/disk_status.rs
    - src/state_reader/summary.rs
    - src/state_reader/phase_identity.rs
    - src/state_reader/backlog.rs
    - src/state_reader/queue_md.rs
    - src/state_reader/config_json.rs
    - src/state_reader/workstreams.rs
    - src/agents/mod.rs
    - src/agents/worktrees.rs
    - src/agents/unmerged.rs
    - src/agents/fixers.rs
    - src/action.rs
    - src/app.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/render_escape_guard.rs
    - tests/agents_scan.rs
    - docs/DRIVER-SANDBOX.md
key-decisions:
  - "Git runs in an agent worktree only when its .git file leads into the project's own git directory and the repository allows no per-worktree configuration"
  - "Project reads set GIT_COMMON_DIR but not GIT_DIR, which keeps git's ownership check"
  - "STATE.md, ROADMAP.md, queue and backlog files are read up to 16 MiB, every other project file up to 1 MiB"
  - "The current phase is the first one phase_is_done calls unfinished"
---

# Quick Task 261223-oac: review findings on the state reader Summary

**Agent worktrees are read only as part of their own project, the Git tab is right for merges, root commits and failures, and no file name in a project can hang the parse.**

All 10 findings are fixed. None is skipped.

| Finding | Severity | Commit | Fix |
|---------|----------|--------|-----|
| F1 worktree reads | Blocker | 05904990 | Git runs in a worktree only when it is the project's own; its configuration comes from the project's git directory |
| F2 empty Files pane | Major | c37c0f62 | `git show --first-parent` for merges and the root commit |
| F3 raw file names | Minor | c37c0f62 | `file_stats` is `Vec<Untrusted>`; the render escape guard draws the Files pane |
| F4 signature output | Minor | 05904990 | `log.showSignature=false` on every read |
| F5 silent log failure | Minor | 9abc2b30 | The tab and the log file carry git's reason |
| F6 unbounded reads | Minor | aded4f7d | Every plain read in `src/state_reader` goes through the capped, non-blocking reader |
| F7 frontier and checkbox | Minor | 8c79c09e | The frontier uses `phase_is_done` |
| F8 finished job | Minor | 9228d6a8 | A manifest whose plan has its SUMMARY is ignored |
| F9 glyph comment | Nit | c37c0f62 | Names the `GRAPH_*` constants |
| F10 unchecked comment | Nit | 8c79c09e | The two assertions are there |

## Seen failing first

- F1: the scan test and the worktree and project tests failed against the old behavior in the first session (recorded in its work-in-progress commit; the messages were not kept).
- F2: `the_diff_stat_of_a_merge_is_against_its_first_parent` and `the_diff_stat_of_the_root_commit_lists_its_files` both failed with `left: (0, 0, 0)`, `right: (1, 1, 0)`.
- F5: `a_log_failure_carries_gits_reason` failed with `called Result::unwrap_err() on an Ok value: []`.
- F3, F6, F7, F8, F10: the tests were written with the fix and not run against the old code.

## Decisions (inferred, reversible)

- A worktree with a `config.worktree` of its own is not read. **Worktrees are also not read when the project's git config mentions `extensions.worktreeConfig`**, because such a file could then appear between the check and the call. In such a repository (`git sparse-checkout` sets it, for example) agent worktrees show `?` for their counts.
- A project whose `.git` is a file or a link has its worktrees read only when the git directory lies outside the project folder. Its own reads are not affected.
- The error of a failed log carries all of git's stderr lines, up to 500 characters, because cause and remedy stand on different lines.
- 16 MiB for STATE.md, ROADMAP.md, queue and backlog files; 1 MiB for the rest. `milestone.lock` keeps its 64 KiB.
- No separate wording for failed jobs, which the review calls optional.

## Deviations

- F2 uses `git show --root -m --first-parent --stat`, not the proposed `diff-tree`: with the proposed flags it prints one stat per parent of a merge.
- `workstreams.rs` opened `milestone.lock` in the same blocking way. The review did not list it; it is fixed with F6.
- `parse_project_state_keeps_shipped_phases_out_of_the_gsd_facing_state` now expects phase 13 instead of 12, as the finding says. No other expectation changed.

## Public API, for the next minor release

`GitDiffStat.file_stats`, `Action::GitLogLoaded` (`log` in place of `entries`) and `ProjectViewCache` (new field `git_error`). No version bump here.

## Tests

- Library, filters `state_reader:: agents:: registry:: archive:: ui::screens:: app:: action::`: 2825 of 2826 passed. The one failure was a fixture of the new render guard state; after its fix `render_escape_guard` and `state_reader::` pass (1064).
- Integration: agents_scan 14, agents_fixers 13, agents_unmerged 12, registry_worktree_guard 8, driverctl_store 61, spawn_seam_guard 12, async_blocking_guard 8, ui_thread_blocking_guard 3, status_cli 33, next_cli 19, driver_router_table 12. All passed.
- `cargo clippy --all-targets -- -D warnings` passes for Linux and for x86_64-pc-windows-gnu; `cargo fmt --check` is clean. The Windows run first found a test field that only Unix tests used.
- Of the commits after the first only the final state was compiled; the commits in between were split from it afterwards. The code of 05904990 was compiled and tested on its own, with one test assertion added later.

## Left open

When `git show` itself fails for a commit, the commit pane still opens with an empty message and "0 files changed". That is not one of the findings and needs a failure state in the pane.

## Self-Check: PASSED
