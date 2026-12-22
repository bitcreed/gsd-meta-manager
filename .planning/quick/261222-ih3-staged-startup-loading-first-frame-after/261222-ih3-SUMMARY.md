---
phase: quick-261222-ih3
plan: 01
subsystem: startup, project loading, state reader
tags: [startup, loader, performance, tui, state-reader]
requires: []
provides:
  - first frame drawn from the registry alone
  - prioritized background loader (summary, full parse, digest) with one job per project
  - "loading" and "load failed" as states of their own on every screen
  - parse_project_state at a sixth of its CPU time
affects: [src/main.rs, src/app.rs, src/ui/screens, src/state_reader]
key-files:
  created:
    - src/loader.rs
    - src/startup.rs
    - src/state_reader/summary.rs
  modified:
    - src/main.rs
    - src/app.rs
    - src/action.rs
    - src/registry.rs
    - src/change_tracker.rs
    - src/tui.rs
    - src/state_reader/mod.rs
    - src/state_reader/disk_status.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/git_ops.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/normal.rs
    - src/ui/screens/detail.rs
    - docs/ARCHITECTURE.md
    - .planning/codebase/ARCHITECTURE.md
    - .planning/codebase/STRUCTURE.md
decisions:
  - Detached std threads, not tokio blocking tasks, for all read-only background work
  - The summary is the first step of the full parse, so the two cannot disagree
  - Attention order is applied once, when the startup batch is ranked
status: complete
completed: 2026-12-22
duration: 214 min
commits: 5
plan_head_before: 68a0485e057f836574535934a8a5860c607b0095
plan_head_after: 8502392a28273160fa73f3de416f7505671690b9
actuals:
  tokens: 59262
  tasks: 3
  commits: 5
---

# Quick 261222-ih3: Staged Startup Loading Summary

The TUI draws its first frame before it reads any project (median 0.63 s instead of 16.9 s with 25
projects at load 140-220), then loads the projects in the background, the opened one first.

## How loading is staged and prioritized

1. **First frame.** `App::new` reads `config.json`, `resolve_launch` finds the command line's
   project, `prepare_first_frame` opens its view, the frame is drawn. No project file is read.
2. **Loader** (`src/loader.rs`): one queue with one entry per project, 2 to 4 threads (a quarter of
   the cores). Order: launch target in full, then the summary of every project (STATE.md and
   ROADMAP.md only), then first full parses, then owner digests, then re-parses. Selecting or opening
   a project that is still queued moves it to the front. One job per project at a time; requests
   during a parse become one more parse after it.
3. **Housekeeping** (`src/startup.rs`) on detached threads: stale worktree probe, global gsd-core
   install, sessions, file watcher. When the watcher is ready every watched project is re-parsed once.

"Not loaded" is its own state: rows say `loading` or `load failed`, the footer counts `N loading`,
the Roadmap, Phases, Queue and Docs tabs say `Loading...`. A summary never replaces a full state,
first states are silent (no `Updated:`), rows stay alphabetical until the last project of the batch
is ranked, and the selection follows its project.

## Commits

| Commit | What |
|--------|------|
| `a8274944` | feat(startup): draw the first frame before any project is read |
| `7ffd1771` | feat(startup): show early row values and load the selected project next |
| `6c07dd4e` | perf(state-reader): parse a project in a sixth of the CPU time |
| `e0c1ce02` | docs(architecture): describe the staged startup and the project loader |
| `8502392a` | fix(app): let q end the process while a background poll is running |

## Wall times

25 projects, 14 cores, private tmux server, pane polled every 50 ms, both release builds alternating,
6 runs each, load average 141 to 221. The box was that busy throughout, so compare the columns, not
the absolute values.

| Measurement | 2.7.0 median (range) | Branch median (range) |
|---|---|---|
| First frame, no target | 16.92 s (7.51-48.64) | 0.63 s (0.42-2.86) |
| All projects loaded | 16.92 s (7.51-48.64) | 5.11 s (1.92-12.48) |
| First frame, target `mailbot` | 9.21 s (6.82-28.73) | 0.43 s (0.25-2.56) |
| Launch target loaded | 9.21 s (6.82-28.73) | 1.68 s (0.84-3.21) |
| `q` to process end, no target | 13.91 s (3.68-67.11) | 1.02 s (0.23-13.23) |
| `q` to process end, target | 7.64 s (4.64-29.49) | 1.15 s (0.17-9.30) |

- 2.7.0 loads everything before its first frame, so its frame and loaded times are one number, and
  each contains the watch registration. On the branch the registration runs beside the loading and
  only competes for CPU and disk.
- "All loaded" means no row or footer says loading. The owner digests (You column) arrive after that,
  in both versions.
- `status --json`, back to back at load about 120: 5.80-10.77 s before, 1.64-2.71 s after; user CPU
  1.37-1.58 s before, 0.35-0.39 s after.

## parse_project_state hotspots

Throwaway harness over the 25 projects, median of 5 passes, CPU ms (wall is too noisy at this load).
Ranges are over repeated runs of the harness.

| Step | Before | After | Change |
|---|---|---|---|
| Whole parse, all projects | 1258-1358 | 211-223 | |
| ROADMAP milestones | 825-915 | 6-7 | patterns compiled once, not per call |
| Disk status of phases | 209-225 | 118-120 | shared listings (183-198 after that alone), then read buffer sized from the file length |
| Workstreams | 126-142 | 11-13 | they are full parses, so they gain the same |
| `last_activity` | 14-17 (298-420 wall) | gone | git process per project, never read |
| ROADMAP planned phases | 7-8 | 1-2 | same pattern fix |
| Everything else together | about 30 | about 25 | left alone |

About 70 ms of the remaining 215 is reading the plan, summary and verification files themselves.
For one `status --json`: `.planning` directory opens 2139 to 1585 for 704 directories, process starts
31 to 3. The remaining repeats come from the owner digest reader, which has its own walk.

`status --json`, `inbox --json` and `next --json` for all 25 projects are byte-identical to 2.7.0.

## Tests

- Full suite, `--no-fail-fast`: 69 result lines, 5130 passed, 11 failed, 19 ignored (all ignored
  ones were ignored before).
- The 11 failures are in `launcher_caps` (3), `launcher_reconcile` (7) and `launcher_stop` (1), which
  this task does not touch. They give the launcher a fixed wait (10 s in `launcher_reconcile`) and
  failed at load about 180-200 with "the launcher never reached its driver" (one: "the second
  launch never started"). Run again on their own at load about 112-135: 20, 7 and 5 passed, 0 failed.
- Clippy `-D warnings`: host, `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-gnu`
  pass. `cargo fmt --check` passes. The release build reports 2.7.0.
- The blocked-loader test fails when the launch target is not promoted (tried by hand).

| Requirement | Evidence |
|---|---|
| D-01 | `first_frame_renders_and_keys_work_while_nothing_has_loaded`, wall times |
| D-02 | `summaries_come_first_and_the_selected_project_jumps_the_queue`, loader queue tests |
| D-03 | `one_project_never_has_two_jobs_running`, `requests_during_a_parse_are_one_more_parse_after_it` |
| D-04 | `attention_order_is_applied_once_when_the_batch_is_ranked`, `late_and_misplaced_results_are_dropped`, `a_docs_tab_opened_early_fills_in_when_the_state_lands`, `summary::tests` |
| D-05 | `worktree_entries_are_pruned_after_startup_and_only_where_probed`, `a_finished_watcher_is_taken_over_and_a_failed_one_is_reported` |
| D-06 | hotspot table |
| D-07 | the blocked-loader test, wall-time table |

## Deviations from Plan

**1. [Rule 1 - Bug] `q` left the process running for seconds to a minute.**
- Found during: Task 3, timing runs. Present in 2.7.0 too.
- Cause: tokio waits on exit for blocking tasks that have started, and the agents scan runs git over
  every worktree of every project.
- Fix: session poll, session location and agents scan run on detached threads. They only read.
- Files: `src/app.rs`, `src/startup.rs`. Commit `8502392a`. No automated test; measured above.

**2. [Rule 1 - Bug] Read buffer growth.** `read_text_file` grew its buffer from empty, which cost more
than reading. Found by the second profile, commit `6c07dd4e`.

**3. The separate `infer_phase_status` search paths** for the three phase-id conventions became one
search, because all of them had to take the shared listing.

### Edits outside ownership

- `App::update`: new arms; the root check and silent first state in `ProjectStateLoaded`; one line in
  `Tick`; the two polls in `Tick` on detached threads; the ranking mark in the two digest arms.
- `handle_key` and `handle_mouse`: one line each (promotion). `dispatch_session_locations`: its spawn.
- `track_project`, `forget_project`, `prune_driver_maps`: loader calls and marks.
- `src/tui.rs`: the panic hook goes on top at every init and only logs background-thread panics.
- `src/registry.rs`: helpers split so the probe and the write can happen on different threads.
- `src/watcher.rs`, `src/main_loop.rs`, `src/event.rs`, `src/input.rs`: unchanged. `run_tui_loop`:
  unchanged.

### Inferred decisions

- The worktree probe runs in the background; the registry is written on the UI thread only. Pruning
  happens before opening only when it could change which project the launch target is.
- A watcher that cannot start is a status message, not a failed start.
- One re-parse of every watched project when the watcher is ready.
- The gsd-core install line waits for the batch and for a visible message to expire.
- Projects registered later do not hold back the attention order.
- A promotion lasts until the project's digest was handed out.
- Removing `last_activity` also ends `Updated:` messages caused by unrelated commits.

## Open items

- Ending with `q` still took 5 to 13 s in 4 of 12 timing runs. In three traced runs the process
  ended within 0.6 s of the key. Not explained; the `FileChanged` handler registering the watch on
  the UI thread is a suspect, not a finding.
- The owner digest reader lists the same phase directories again. It was not part of D-06.
- The launcher tests' fixed waits make them fail on a very busy box.

## Verify after merging quick/ui-decoupling

- The `FileChanged` handler no longer registers a watch on the UI thread, and `watch` in
  `on_watcher_ready` (for projects registered meanwhile) is cheap there.
- `App::update`: the `Tick` arm keeps `announce_install_when_due` and the detached polls; config
  adoption still goes through `track_project` and `forget_project`, which load and clear marks.
- `src/tui.rs`: one panic hook, background threads still only logged.
- The watcher's reload loop is gone, and no `Updated:` appears while the projects load.
- Time first frame, loaded and `q` again on the merged build, and run the full suite and the four
  clippy targets once more.

## Self-Check: PASSED

All five commits are ancestors of HEAD, the three new files exist, and the nine tests named above
passed in the full run.
