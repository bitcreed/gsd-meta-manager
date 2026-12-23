---
quick_id: 261222-tua
phase: quick-261222-tua
plan: 01
subsystem: project-creation
tags: [process-tree, time-limit, windows-job-object, status-line]
status: complete
completed: 2026-12-23
requires: []
provides:
  - "project_creator: limited steps, kill of the whole tree, stop_all"
  - "bounded_output::wait_until"
  - "app::lasting_status"
affects: [src/tui.rs, src/main.rs]
tech-stack:
  added: ["windows-sys 0.61 (Windows only, already in the graph)"]
  patterns: ["the thread that owns a child is the only one that kills it"]
key-files:
  modified:
    - src/project_creator.rs
    - src/bounded_output.rs
    - src/app.rs
    - src/ui/screens/create_project.rs
    - src/tui.rs
    - src/main.rs
    - tests/common/pty.rs
    - tests/quit.rs
    - tests/spawn_seam_guard.rs
    - Cargo.toml
    - Cargo.lock
    - docs/CONFIGURATION.md
    - .planning/codebase/CONCERNS.md
    - .planning/codebase/STACK.md
requirements-completed: [TUA-LIMIT, TUA-TREE, TUA-ERROR, TUA-TESTS]
plan_head_before: 1d8393dfcb27ccda424a7210df20dd73440294a9
plan_head_after: a00a6cdadba4699e78a0fd5ab61e5894cc61a8d0
actuals:
  tokens: 11960
  tasks: 4
  commits: 4
---

# Quick 261222-tua: Bounded project creation Summary

`git init` ends after at most 30 s and each creation hook after at most 120 s. At the limit
everything the step started is killed, and the dashboard says which step failed and why.

## Commits

| Commit | What |
|--------|------|
| 3e511354 | Task 1: limits, kill of the tree on Unix, shared `wait_until`, tests |
| e474fcde | Task 2: the failure on the dashboard for 12 s, docs |
| 7224b68f | Task 3: Job Object on Windows |
| a00a6cda | Extra: Ctrl-C / SIGTERM during the wait after `q` stop the running step |

## Evidence

Mutation runs (the leftover processes were killed afterwards):

| Taken out | Result |
|-----------|--------|
| the group kill, so only the child is killed | both hanging-hook tests fail: "a process of the hook is still running" |
| the `ps` part | only the own-session test fails, with the same message |
| `stop_all` in the interrupt thread | `ctrl_c_after_quitting_stops_a_hanging_hook` fails: "the hook is still running" |

Real app (debug binary, private tmux server, scratch config and directories, pre-create hook
`sleep 7321 & sleep 7321`):

| Case | Ended after | Exit code | `sleep 7321` left |
|------|-------------|-----------|-------------------|
| wait on the dashboard | message shown after 120.2 s | - | 0 |
| `q` right after creating | 120.1 s | 0 | 0 |
| `q`, then Ctrl-C a second later | 2.3 s | 130 | 0 |

The message was `Could not create "fresh": Pre-create hook failed: still running after 120 s, so it
was stopped: sleep 7321 & sleep 7321`.

Tests run: `--lib` with the filters `app:: project create_project text:: render_escape` (430 passed),
and `quit`, `terminal_loss`, `bounded_output`, `spawn_seam_guard`, `async_blocking_guard`,
`ui_thread_blocking_guard`. Clippy `-D warnings` is clean on the host and for `aarch64-apple-darwin`
(all targets), and for `x86_64-pc-windows-gnu` (lib and bins). The full suite was not run here.

**The Windows code was compiled, linted and reviewed, but never run**: there is no Windows or wine
here and the target cannot be linked. The macOS code was compiled only.

## Decisions (inferred)

From the plan:
- 30 s for `git init`, 120 s for each hook, no setting for them.
- The kill at the limit is immediate, without a grace period.
- A fully detached daemon is not found on Linux and macOS and keeps running; the docs say so.
- Hook stdin is `/dev/null`, and a hook leads its own process group.
- Windows uses a Job Object, which brings the first `unsafe` code into the crate.

Made during execution:
- The interrupt handling was small enough to do, with tokio's signal support and no new dependency.
  It runs on its own thread and runtime, because the app's runtime serves no signals while it waits.
  The exit code is 130 (SIGINT) or 143 (SIGTERM). It is active only after the main loop has ended.
- The exit 10 s after a lost terminal stops a running step too. It had the same gap.

## Deviations from Plan

1. **[Rule 2] Ctrl-C after `q`**: requested by the coordinator as optional. The plan had accepted it
   as T-tua-05; only the detached daemon is left of that entry.
2. **[Rule 1] A created project whose name is no valid alias** (for example `a/../b`) was reported in
   `ctx.error_message` too and so never shown. It uses the status line now, with a test.
3. **[Rule 1] `docs/CONFIGURATION.md` named the wrong key** for creating a project: it is `c`, not `n`.
   The plan has the same mistake in its verification steps.
4. **`ps` gets one `-o` per column** instead of `-o pid=,ppid=,pgid=`: POSIX takes everything after the
   first `=` as the column title.
5. **Four `unsafe` blocks, not three**: the three Win32 calls, and the hand-over of the new handle to
   `OwnedHandle`, which is an unsafe function as well.
6. **Order**: the code and tests of a task were written together, not test first. The mutation runs
   show that the tree and interrupt tests fail without the code they cover; there is no such run for
   the tests of Task 2.

STATE.md, ROADMAP.md, `.planning/WINDOWS.md` and the musk ledger were not touched, as the batch brief asks.

## Open Items

- Everything else that reports through `ctx.error_message` while the dashboard or the project view is
  open is still not drawn there: for example refusals of the Driver tab in `src/app.rs`, and a failed
  registry write in `AppContext::update_registry`, which includes the one after a successful creation.
- SIGTERM while the TUI is still running ends the app at once, as before, and leaves a running hook
  behind.
- Between the `ps` run and the signals, a child that moves into a new group is missed.

## Self-Check: PASSED

All four commits are in the branch, all listed files exist, and `git status` shows only this file.
