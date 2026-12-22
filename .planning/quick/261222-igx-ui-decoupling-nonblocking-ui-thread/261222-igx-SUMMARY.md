---
quick_id: 261222-igx
phase: quick-261222-igx
plan: 01
subsystem: ui
status: complete
tags: [event-loop, watcher, background, input, terminal-loss, tracing]
requires: []
provides:
  - "AppContext::run_in_background: the one way to hand work off the UI thread (reads in parallel, user writes in order)"
  - "FileWatcher as a handle to its own thread; watch and unwatch never wait"
  - "input first, time-boxed background batches, one-slot tick, late keys dropped"
  - "slow update and draw warnings in the log by default"
  - "clean end (exit code 0) when the terminal goes away"
affects: [startup, registry, detail view, owner block, inbox]
actuals:
  tokens: 110288
  tasks: 3
  commits: 18
plan_head_before: 68a0485e057f836574535934a8a5860c607b0095
plan_head_after: bc621753862f71db8bdb8dc9d4a21796474005e9
commits: 18
tech-stack:
  added: []
  patterns:
    - "Job plus effect: I/O in a closure off the UI thread, its result applied by a second closure on it"
    - "What the app already knows is refused at once; what a file decides is refused by the answer"
key-files:
  created:
    - src/background.rs
    - src/ui/screens/session_open.rs
    - src/ui/screens/queue_edit.rs
    - src/ui/screens/file_views.rs
    - tests/terminal_loss.rs
    - tests/ui_thread_blocking_guard.rs
  modified:
    - src/watcher.rs
    - src/main_loop.rs
    - src/input.rs
    - src/event.rs
    - src/tui.rs
    - src/main.rs
    - src/app.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/owner_actions.rs
    - src/ui/screens/owner_settle.rs
    - src/ui/screens/settle_pending.rs
    - docs/ARCHITECTURE.md
key-decisions:
  - "Settings are shown once they are on disk, not optimistically; queue edits are shown at once"
  - "Reading the settings runs on the write lane, so no older answer replaces a saved value"
  - "Children started by a job have time limits, because the exit of the runtime waits for them"
requirements-completed: [DECOUPLE-1, DECOUPLE-2, DECOUPLE-3, DECOUPLE-4, DECOUPLE-5, DECOUPLE-6, DECOUPLE-7]
completed: 2026-12-22
---

# Quick 261222-igx: UI decoupling, non-blocking UI thread, Summary

**The UI thread no longer reads files, runs processes or waits for the watcher; an idle app re-parses nothing (47 times in 30 s before), late keys are dropped, and a lost terminal ends the app with exit code 0 instead of a core dump.**

## Items 1 and 2, for the STARTUP branch

- DECOUPLE-1: `fdb05132` fix(watcher): ignore events that change nothing (src/watcher.rs only)
- DECOUPLE-2: `a36b81cf` fix(watcher): move watching to its own thread (src/watcher.rs, src/app.rs, src/ui/screens/mod.rs)

They are the first two commits and stand on their own.

## All commits

| Commit | What | Item |
|---|---|---|
| `fdb05132` | fix(watcher): ignore events that change nothing | 1 |
| `a36b81cf` | fix(watcher): move watching to its own thread | 2 |
| `5e75eec6` | feat(input): serve input before background work | 4 |
| `1aadb2b4` | feat(input): drop keys that waited out a stall | 5 |
| `0ae71cab` | feat(log): report slow updates and draws | 6 |
| `e2af3146` | test(input): keep the text entry tests above the test module | 5 |
| `25fffbb0` | fix(tui): end cleanly when the terminal goes away | 7 |
| `278148e1` | feat(ui): one way to hand work off the UI thread | 3 |
| `a7b6fc6f` | refactor(input): keep the input message small | 4 |
| `0de69888` | refactor(registry): keep registry work off the UI thread | 3 |
| `75a13fcc` | test(driver): use one clock for all renders of a status line | - |
| `7d26fd26` | refactor(ui): focus and launch off the UI thread | 3 |
| `dab97ed5` | refactor(ui): queue and settings writes off the UI thread | 3 |
| `12683208` | test(ui): keep the clock out of a comparison of two renders | - |
| `76221eba` | refactor(ui): file views off the UI thread | 3 |
| `2b3a5058` | test: guard the UI thread against blocking calls | 3 |
| `394fad3e` | docs: describe the non-blocking UI thread | - |
| `bc621753` | style(input): build the terminal source by a named function | 7 |

## Before and after

"Before" is the release build of 68a0485e, "after" the release build of `394fad3e` (the one later commit renames a constructor). Same script, fresh fixtures for each binary.

| Measurement | Before | After |
|---|---|---|
| Re-parses of an untouched project, three windows of 30 s | 48, 47, 47 (load 56, 52, 52) | 0, 0, 0 (load 86, 89, 92) |
| `inotify_add_watch` calls in 30 s, idle | 1230 (load 30) | 0 (load 74) |
| Idle CPU, 1 project, app + children, % of one core | 11.0 + 2.0 (load 49) | 0.7 + 0.1 (load 79) |
| Idle CPU, 10 projects | 102.8 + 17.4 (load 41) | 0.8 + 0.2 (load 76) |
| First screen | 0.2 s | 0.2 s |
| Log while idle | empty | empty |
| Terminal gone, SIGHUP ignored | abort, exit 134 | exit 0 after 0.06 s, one warning |
| Terminal gone, SIGHUP delivered | killed, exit 129 | exit 0 after 0.05 s, one warning |
| Terminal closed over the app itself | gone after 0.06 s | gone after 0.07 s, one warning |
| Saving a setting | 2.4 s, screen frozen | 0.4 s in the background |

**Method.** Each run starts the binary in bwrap with a read-only root, scratch XDG directories, `--config` pointing at a scratch registry, and a private tmux server; the projects are private copies of a 3 MB GSD project. Re-parses are counted by a `git` wrapper on PATH that logs the one `git log -1` each parse runs. CPU is user plus system time from `/proc/<pid>/stat` over 30 s. Watch calls come from strace. The machine was loaded by other sessions throughout, hence the load averages. In one more "before" run with SIGHUP ignored the app did not abort but was still running after 60 s.

**End to end.** A second script opened every tab, opened and left files, a backlog item, the settle chooser and the acknowledge popup, added and removed a queue row, changed and reset a setting, changed STATE.md from outside (one re-parse, shown after 0.5 s), and added and removed a project. All 43 checks passed. The log of this run had no warning about a slow step. The same script on the build before commit 8 logged `RawKey` steps of up to 1619 ms, and there the delete popup once stayed for 3.1 s after `y`.

**By hand on a temporary build:** after a stall of 4 s with five `j` and Enter pressed, the status line said "Ignored 6 inputs from while the app was busy", the cursor had not moved and nothing had opened. A panic on the UI thread restored the screen, printed the report and exited with 101.

## Tests

Full suite at `bc621753` (`cargo test --locked --no-fail-fast`): 71 test runs, **5188 passed, 0 failed, 20 ignored**. The ignored ones need a live tmux or herdr server, systemd, a token or money, as before; one is the example in the documentation of background.rs.

- `cargo clippy --all-targets -- -D warnings`: clean for Linux, x86_64-pc-windows-gnu, aarch64-apple-darwin and x86_64-apple-darwin.
- `cargo fmt --check`: clean. Cargo.lock: unchanged.
- tests/terminal_loss.rs failed on the old binary in both of its tests and passes now. The guard test fails on a planted call.

## Why the app blocked

**Proven**, by the measurements above or by the code path:

- Reading a project's files made the watcher report it as changed, so each parse caused the next one. Counted: 47 parses in 30 s, 0 with the filter alone.
- Every loaded state watched the project again. notify's `watch()` waits for the thread that also walks new trees and handles all events. 1230 watch calls in 30 s, now none.
- Key handlers ran tmux and herdr commands, terminal probes, `gsd-tools smart-entry` (without any time limit), `gsd-tools config-set` (up to 3 s) and a full parse after each queue edit. The new log measured such steps at 0.1 to 1.6 s.
- Keys waited in the same queue as background messages, and nothing dropped them after a stall, so they were replayed.

**Suspected:** the re-watch that waited for notify's busy thread as the cause of the 30 s freeze the user saw. No run reproduced a freeze of that length, so this is not shown. The other candidates are the unbounded `smart-entry` and tmux children. All of them are gone.

**The abort.** Shown with strace: the terminal is gone, a draw fails with EIO, the loop returns the error, the restore step fails too and reports it with `eprintln!`, which panics because stderr is the same dead terminal. The panic hook restores and prints again, that panics inside the hook, and Rust aborts (SIGABRT, exit 134).

## Audit

Method: the new guard test over src/app.rs and src/ui, plus a scratch variant that computes which functions of the whole crate block, directly or through others, and lists each call to one of them outside a hand-off.

| ID | Site | Result | How or why |
|---|---|---|---|
| A1 | directory check and watch after each re-parse | gone | no re-watch any more |
| A2 | `evict_project` in FileChanged | moved | runs on the watcher thread before the message is sent |
| A3 | `reload_config_if_changed` | moved | job, on the write lane, one in flight |
| A4 | `auto_register_new_sessions` | moved | write lane; the name and call stay, it returns at once |
| A5 | CreateProjectResult | moved | write lane; the poll loop is gone, the watcher waits for the directory |
| A6 | `track_project`, `adopt_config` | moved | states are parsed in the job, `adopt_config` reads nothing |
| A7 | `refresh_after_editor` | moved | read lane |
| A8 | session poll | changed | was in the background already; now one in flight |
| K1 | focus a session | moved | one at a time, each child limited to 5 s |
| K2 | launch a session | moved | one at a time, probes limited to 3 s |
| K3 | loading of Backlog, Config and Docs | moved | "Loading..." until the answer |
| K4 | queue edits | moved | write lane, shown at once, no full parse |
| K5 | opening docs, backlog items, archive files | moved | late answers for another file are dropped |
| K6 | saving a setting | moved | write lane, "Saving" |
| K7 | config reload, `.planning` checks, editor targets | moved | the check uses the parsed state; the answer opens the editor |
| K8 | suggested next commands | moved | the popup opens at once; `smart-entry` limited to 10 s |
| K9 | add, remove, opt-in | moved | write lane |
| K10 | create project: Tab and Enter on the path | moved | read lane |
| K11 | owner actions: run, open, acknowledge, copy | moved | contained read and size limit stay in the job; the recheck runs in the job of the command |
| K12 | settle: open, move, launch, pending | moved | the recheck, the fingerprints and the launch are one job |
| new | clipboard tool lookup, node and gsd-tools lookup | moved | with K11 |
| H1 | driver, launcher, one-off, git log, archive, session, marker and agents scans | harmless | only start work with `spawn_blocking` or `tokio::spawn` |
| H2 | draw, mouse capture, OSC 52, editor wait, reader suspend | inherent | terminal I/O belongs to this thread; suspending is limited to 2 s |
| H2 | NO_COLOR, PATH, HOME, `experimental` | harmless | environment, no I/O |
| H3 | driver_run.rs `read_log_delta`, driver_launch.rs `launch_preflight` | harmless | called only inside `spawn_blocking` |
| H3 | preferences.rs and all render functions | harmless | memory only, the guard finds nothing |
| stays | app.rs `editor_command` | harmless | one stat right before the editor takes the terminal |
| stays | app.rs `request_oneoff_command` | harmless | lock of a small map, never held across I/O |
| STARTUP | `App::new`, `from_config`, `load_project_states`, `init_change_tracker`, `announce_gsd_install_with` | listed only | run before the first frame |

The guard is a lint. It sees the blocking calls and helpers named in it and nothing behind a new helper; the warnings about slow steps catch the rest at run time.

## For the merge with STARTUP

STARTUP-owned lines touched:

- src/main.rs: `tui::init()` is now `tui::init()?`, and `init_tracing` has another default filter (planned).
- src/app.rs `App::from_config`: the initializers `background`, `config_stamp` (now shared with a job) and `session_poll_in_flight`.

Notes:

- The `is_dir` check in the watch loop of src/main.rs is no longer needed: a missing directory is watched when it appears. If parsing moves to the background, ask for the watch before parsing, or use `FileWatcher::watch_from` with the time of the read, so that a change in between is not missed.
- `adopt_config` takes a `FreshConfig` (the config and the states of its new projects), made by `FreshConfig::read_with_states` off the UI thread.
- `auto_register_new_sessions` returns at once. The launch target comes from the config read earlier and does not depend on it.
- `EventBus.tx`, `FileWatcher::new`, `watch` and `unwatch` keep name and signature.
- tests/ui_thread_blocking_guard.rs has a `STARTUP` list for the functions above. Entries in it may go stale without failing the test. New loader code belongs in a hand-off, or its functions in `HELPERS`.

## Decisions

I-1 to I-10 as in the plan. Further ones, all inferred:

- The registry reload runs on the write lane, so that it cannot bring back what a later edit has changed.
- Settings are shown after the save, queue edits at once. Reading the settings is on the write lane too.
- `.planning` presence comes from the last parse, not from a stat on the key press. A project without a parsed state counts as present.
- If two directories are asked for from the same place in Docs, the first answer wins.
- A file view, the settle chooser and the acknowledge popup open one at a time; a second key says that the first is still opening.
- "Already acknowledging" is now said by the answer, not on the key press.
- When a settle finishes, its row can be missing for one frame before the "done" line replaces it, because its files are looked at in the background.
- A panic on a background thread is only logged and the app goes on. An error during startup restores the terminal.
- After a SIGHUP on a terminal that is alive, the terminal is restored quietly.
- Both ways to focus a session go through session_open.rs; the list in tests/focus_entry_guard.rs was changed for it.

## Deviations from the plan

- **[Rule 1] Two tests that failed only under load**, both older than this work: a status line and the one-off viewer were rendered twice against the running clock. Fixed in `75a13fcc` and `12683208`.
- **[Rule 1]** `e2af3146`, `a7b6fc6f` and `bc621753` repair lints and a guard failure of earlier commits here. 18 commits instead of 13.
- `dab97ed5` was amended once before anything was built on it, to move file access of a new test out of an `async fn`.
- No gate of the plan was skipped and no package was added; Cargo.toml only enables features of the locked rustix.

## Known Stubs

None.

## Self-Check: PASSED

All created files exist and all 18 commits are ancestors of HEAD.
