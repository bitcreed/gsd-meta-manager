---
phase: quick-261222-pum
plan: 01
subsystem: startup, background work, file watcher, exit
tags: [merge, tui, startup, watcher, quit]
requires: [261222-ih3, 261222-igx]
provides:
  - staged startup and the non-blocking UI thread in one branch
  - every project watched before the loader reads it
  - quitting that waits for writes and actions, never for reads
affects: [src/main.rs, src/app.rs, src/background.rs, src/startup.rs, src/loader.rs, src/watcher.rs, src/tui.rs, src/ui/screens]
tech-stack:
  added: []
  patterns:
    - "Job::read / act / write / read_in_order: the kind decides where a job runs and whether the exit waits"
key-files:
  created:
    - tests/quit.rs
    - tests/common/pty.rs
  modified:
    - src/background.rs
    - src/startup.rs
    - src/loader.rs
    - src/watcher.rs
    - src/app.rs
    - src/main.rs
    - src/tui.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/detail.rs
    - tests/ui_thread_blocking_guard.rs
    - tests/terminal_loss.rs
    - docs/ARCHITECTURE.md
    - docs/DEVELOPMENT.md
    - .planning/codebase/ARCHITECTURE.md
    - .planning/codebase/STRUCTURE.md
decisions:
  - Reads end with the process; actions outside the app and writes are waited for
  - The exit waits for writes without a limit, because each write has its own or is plain file work
  - After lost file events only projects with a changed file are read again
metrics:
  duration: about 2 h 15 min
actuals:
  tokens: 41600
  tasks: 3
  commits: 28
plan_head_before: d72a3bbdaa8e6412a0c88474490fe713ae440dfd
plan_head_after: 4548811e78ab14922001ce205f9bf0bada5b945d
commits: 28
status: complete
completed: 2026-12-22
---

# Quick 261222-pum: merge of quick/ui-decoupling into the staged startup, Summary

Both designs are one: projects are watched first and then read by the loader alone, and `q` ends the
process at once while no write can be cut off. The slow quit came from a watch call on the UI thread.

`tokens` is the diff after the merge commit. `commits` counts 20 merged ones and 8 made here.

## Commits

| Commit | What |
|---|---|
| `47bbc992` | the merge, parents `d72a3bbd` and `900e78aa` |
| `ea06659c` | watch before load, prune in the write lane, "still loading" answers |
| `baf79564` | guard scans loader, startup and summary |
| `9aadd97e` | `tests/quit.rs`, shared terminal harness |
| `43f12d83` | guard sees functions whose return type has a comma |
| `2ad862d4` | the quit fix |
| `2585a3de` | re-read only changed projects after lost events |
| `4548811e` | docs |

## How the risky spots were resolved

| Spot | Resolution |
|---|---|
| tui.rs | decoupling version whole; its UI-thread check replaces the thread-name test |
| main.rs | startup order kept; the event bus is connected before the first view opens, so its jobs are handed off |
| `adopt_config`, `track_project` | takes the config alone, no I/O: request the watch, then `request_first_load`. `FreshConfig` and `watch_from` are gone. A project removed while it is read does not come back |
| Session poll | one function, one flag, used by the tick and the startup |
| Docs tab | opens through `file_views::open_docs`, also when the first state lands on it |
| Watcher at startup | asked for every project before the first load is queued; `WatcherReady`, its slot, the directory check and the second parse of every project are gone |
| Stale worktree entries | removed in the write lane, each only while it still has the probed path; in memory if the write fails |
| Project without a state | keys answer "still loading" or "could not be loaded" instead of an empty list |
| Keys before loader results | test `input_is_applied_before_the_answers_of_the_loader` |
| Guard | scans the three files; a planted call in each was reported |
| STATE.md, docs | both rows, both sets of facts |

## The slow quit

**Cause, proven.** The old `FileChanged` handler called `watcher.watch()` on the UI thread. That call
waits for notify's own thread, which was busy with the events the app's own reads make. `q` waited
in the queue behind it. Three pieces of evidence on the old build (`26760e5d`):

- In all slow runs the screen left late and the process was gone at most 0.06 s later. So nothing was
  waited for after the loop had ended.
- Samples of a 3.4 s run (44): main thread in `futex_do_wait` in 36, `notify-rs inotify` running in 39.
- `strace -k` on a build with symbols, load 47: 326 waits, 3.6 s in total, all with this stack:
  `App::update` app.rs:3099 → `FileWatcher::watch` watcher.rs:123 → `INotifyWatcher::watch` →
  `mpsc::Receiver::recv` → futex.

The merge itself removes this, because the watcher is now only a handle to a thread.

**A second cause, in the merged code.** The runtime waits on exit for every read that has started on
its blocking pool. Red test before the fix: with a file view reading a pipe that nobody writes to,
"still running 20s after `q`". It passes now. The tests with a blocked loader, a hanging `pgrep` and
a save that takes a second passed before too and stay as guards.

**Fix.** Reads run on threads that end with the process. Actions outside the app stay on the blocking
pool. Every way out, also the 10 s limit after a lost terminal and the panic hook, waits for writes.
Library tests cover queued writes in order, a write behind a read, a write that panics, and the
limited exit with a write and with a read running.

`q` to process end, 8 runs per situation, alternating:

| Situation | Old, load 58-395 | Merge, same | Old, load 39-71 | Final, same |
|---|---|---|---|---|
| first frame | 0.04 s (0.01-0.27) | 0.05 s (0.02-0.56) | 0.04 s (0.02-0.12) | 0.04 s (0.03-0.09) |
| loaded | 0.05 s (0.03-3.31) | 0.04 s (0.03-0.16) | 0.15 s (0.03-1.27) | 0.04 s (0.02-0.04) |
| idle 10 s | 0.12 s (0.03-1.37) | 0.05 s (0.02-0.12) | 0.04 s (0.03-0.09) | 0.04 s (0.01-0.10) |
| launch target | 0.06 s (0.03-3.34) | 0.05 s (0.02-0.11) | 0.04 s (0.03-0.92) | 0.04 s (0.03-0.08) |
| opening a tab | 0.09 s (0.04-0.34) | 0.04 s (0.04-0.05) | 0.04 s (0.03-0.37) | 0.03 s (0.01-0.05) |

**Not proven:** the longest quits seen earlier (13 s, and 67 s with 2.7.0) did not happen again while
sampling. The final build was not measured above load 71; the merge build was, up to 371.

## Against 2.7.0

`gsdmm-270` is byte-identical to the installed 2.7.0. 25 projects, 6 runs each, alternating, load 49-58.

| Measurement | 2.7.0 median (range) | Final median (range) |
|---|---|---|
| First frame | 6.07 s (5.34-6.84) | 0.16 s (0.07-0.24) |
| All loaded | 6.07 s (5.34-6.84) | 3.92 s (3.60-3.99) |
| First frame, launch target | 3.90 s (2.92-4.90) | 0.12 s (0.09-0.31) |
| Launch target loaded | 3.90 s (2.92-4.90) | 0.44 s (0.27-0.70) |
| `q` to end | 2.28 s (1.29-3.29) | 0.03 s (0.03-0.06) |
| `q` to end, launch target | 2.54 s (1.91-4.09) | 0.05 s (0.03-0.06) |
| Idle CPU, app itself (4 x 30 s, load 18-58) | 269.7 % of one core | 13.2 % |
| Idle CPU with its children | 322.2 % | 54.3 % |

One of the six "all loaded" values (0.76 s) is left out of the range: a status line covered the footer
that shows the loading count.

**Parses of an untouched project in 30 s:** 0, 0, 0; after one edit 1 (load 45-53, counted with
inotify). The startup branch: 45, 44, 44. With strace: 0, 0, 0 and 1 (load 45-50).

An earlier strace run at load 56-65 gave 1, 1, 2: all 26 projects were read again about every 20 s. The
only code that reports all projects at once is the one for an overflow of the kernel's event queue,
and reading them all fills that queue again. I could not repeat it, and the log of that run is gone,
so the overflow is inferred. `2585a3de` removes the feedback. A forced overflow gives one parse with the
new and the old watcher.

**Before the first draw** the app makes about 30 traced calls, none of them on a project.

## Live checks (final code, scratch copies, load 43-58)

- Keys: in 4 of 4 starts `j` moved the selection and Enter opened a project while all 26 were loading.
- `Updated:` never appeared until 10 s after loading, 4 of 4 starts.
- A real edit showed up after 0.25 to 0.32 s, 5 of 5.
- An edit 0.04 to 1.0 s after the start was shown, also 6 s later, in 16 of 16 starts.
- A setting changed right before `q`: the new value was on disk, 4 of 4, process gone after 0.22-0.36 s.

## Tests

- Full suite, `--no-fail-fast`, load 50-69: 5219 passed, 0 failed, 20 ignored, 72 result lines (the
  branches had 69 and 71). `launcher_caps` 20, `launcher_reconcile` 7 and `launcher_stop` 5 passed.
- Clippy with `-D warnings`: host, x86_64-pc-windows-gnu, aarch64-apple-darwin, x86_64-apple-darwin
  clean. `cargo fmt --check` clean. After the suite only `.planning/codebase` changed.

## Deviations from the plan

- **[Rule 1]** The guard did not see functions with a comma in the return type, such as
  `-> Result<A, B>`. Fixed in `43f12d83`; it found eight calls, none of them a freeze.
- **[Rule 1]** The overflow feedback above, `2585a3de`. File changes are now judged by change time too.
- **[Rule 2]** The launcher-marker scan had no in-flight flag; a dead disk would have got a new thread
  every five seconds.
- Four tests of the merged branches expected a state right after registering and now wait for the loader.
- Parses are counted with inotify as well as strace, because strace slows the app.

Inferred: a first load replaces a state that is there; reloading the registry and reading settings
keep their place among the writes but are not waited for.

## Open items

- `project_creator::create_project` runs `git init` and hooks without a time limit. `q` waits for it,
  as before; Ctrl-C ends the wait.
- Other actions have limits, some of them long: stopping a run 60 s, exporting a diff 120 s, landing
  300 s per merge or push. `q` waits for those too.
- The launcher tests still use fixed waits and may fail on a much busier box.
- The owner digest reads the phase directories a second time (from 261222-ih3).

Closed from the earlier summaries: the slow quit, the watch on the UI thread, the parse in the registry
jobs, and the checks listed for after the merge.

## Known Stubs

None.

## Self-Check: PASSED

The created files exist, all eight commits are ancestors of HEAD, and the merge has two parents.
