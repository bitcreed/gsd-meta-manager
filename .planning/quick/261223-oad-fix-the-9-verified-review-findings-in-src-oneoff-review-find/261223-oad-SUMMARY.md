---
quick_id: 261223-oad
phase: quick-261223-oad
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, land, push, discard, inbox, tui]
key-files:
  created: []
  modified:
    - src/oneoff/land.rs
    - src/oneoff/resolve.rs
    - src/oneoff/recycle.rs
    - src/oneoff/launch.rs
    - src/oneoff/inbox.rs
    - src/oneoff/session.rs
    - src/oneoff/mod.rs
    - src/oneoff/resume.rs
    - src/oneoff/runtime.rs
    - src/launcher/push.rs
    - src/ui/screens/oneoff.rs
    - src/task_cli.rs
    - tests/oneoff_e2e.rs
    - docs/CONFIGURATION.md
decisions:
  - "The warning after a landing lists old tip to new tip, not merge base to new tip, so the user's own changes on the target are not reported"
  - "The holder record of land.lock tells a push from a landing (push:<run-id>); it only words a refusal"
actuals:
  tokens: 19600
  tasks: 3
  commits: 6
plan_head_before: e3d0f5d3
plan_head_after: 22c1ebd3
completed: 2026-12-24
---

# Quick 261223-oad: Landing, push, discard and inbox fixes Summary

Discard and push now respect the checkouts and the run's land lock, a landing recognizes the checked-out branch by its full ref and warns from git's own file list, and the inbox closes with its session.

All nine findings still applied and are fixed. None was skipped.

## Findings

| # | Severity | Fix | Commit |
|---|---|---|---|
| F1 | Major | Discard refuses while the run's branch is checked out in the project or a linked worktree, names the path and changes nothing | fb5900c3 |
| F6 | Minor | Push and discard hold the land lock and read the record again under it; a stop aimed at a push is refused and writes no request | 9862be84 |
| F9 | Nit | `recycle::checked_run_dir` is the one check in front of both recursive deletes | 9862be84 |
| F5 | Minor | `push::head_branch` reads the full ref of HEAD; `recorded_branch` maps an old `heads/<name>` record to `<name>` | 11da6f61 |
| F7 | Minor | Planted files, the credential report and unwritten records are lines of the returned message; the CLI prefixes every line | 895caea0 |
| F8 | Nit | The `LandOptions` docs name `App::oneoff_landings` | 895caea0 |
| F3 | Minor | `landed_warning` lists what the landing changed on the target; the TUI prompt covers the resume chain without file access | 87e84547 |
| F4 | Minor | `.mcp.json`, `.vscode/tasks.json`, `AGENTS.md` and the agent's instruction file are sensitive | 87e84547 |
| F2 | Minor | `inbox::close` renames, drains and removes the inbox when the session ends | 22c1ebd3 |

## Tests seen failing first

- **F1** `discard_refuses_while_the_run_branch_is_checked_out`: `left: Some(0) right: Some(1)`, stdout `task land discard: discarded oneoff-... / deleted branch gsd-oneoff/...`
- **F6** `a_second_landing_of_the_same_run_is_refused_while_one_is_in_progress` (extended with a push): `task land push: no push remote was pinned when the mirror was created`, so the push ran past the held lock
- **F5** `a_tag_named_like_the_branch_does_not_hide_that_it_is_checked_out`: `update_target` returned `Ok(())`
- **F7** `a_refused_landing_names_the_planted_files`: stderr was `task land: planted: created .gitattributes` and a refusal without the file
- **F3** `the_merge_prompt_lists_the_sensitive_paths_of_the_runs_it_continues`: the prompt did not contain `.github/workflows/ci.yml`

The other new unit tests (`stopping_a_push_...`, `head_branch_...`, `a_recorded_heads_prefix_...`, the `landed_warning` and chain tests, `a_closed_inbox_...`) were written with their fixes, since they use the new functions.

## Verification

Each stage was tested before its commit; the numbers are the last run of each.

- `cargo test --lib oneoff`: 275 passed
- `cargo test --test oneoff_e2e`, by filter per task: discard, lock and push 9; land, merge and recycle 33; planted, land, merge and slimmed 33; land, merge, resume and resolved_by 33; task_send, inbox, attach, resume and resolved_by 13. All passed.
- `cargo test --test launcher_push`: 15 passed
- `oneoff_runtime_seam_guard` 2 and `ui_thread_blocking_guard` 3: passed
- `cargo clippy --lib --bins --tests -- -D warnings` and `cargo fmt --check`: clean
- No `eprintln!` in land.rs or resolve.rs, and no `"--short"` in `src/oneoff` or launcher/push.rs, outside comments

The full suite was not run; it is the coordinator's.

## Deviations from Plan

**1. [Rule 1 - Bug] One wording change in `src/oneoff/resume.rs`, which the plan does not list**
- A push now holds the land lock, so the resume refusal "a landing of this run is in progress" would have been wrong for it. It says "a landing or push" now.
- Commit: 9862be84

**2. The red runs of all tasks were done together**, on the unchanged sources, before the first fix. The machine was loaded and each run waited in the build queue.

## Limits

- The race behind F2 is covered by the unit test, with the run lock held, not by an end-to-end run that sends during finalizing.
- The TUI shows an attempt of an earlier landing as running while a push holds the lock, because it reads the lock as "landing". This is display only.

## Self-Check: PASSED
