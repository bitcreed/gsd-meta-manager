---
quick_id: 261223-oae
phase: quick-261223-oae
plan: 01
status: complete
completed: 2026-12-23
subsystem: cli, tui
tags: [paste, launch-target, registry-cli, inbox, event-loop, logging]
requires: []
provides:
  - "Action::Paste: a paste is typed into the open text field as one line, never run as keys"
  - "cli_targets: the only out_line and err_line, and the one target resolver of status, inbox and next"
  - "launch_target::suggestion(&Config): a hint that add will not refuse"
  - "launch_target::shell_word"
affects: [src/main.rs, src/inbox.rs, src/main_loop.rs]
tech-stack:
  added: ["rustix feature termios (no new package, Cargo.lock unchanged)"]
  patterns: ["one pty per command test for what only a terminal does"]
key-files:
  created: []
  modified:
    - Cargo.toml
    - src/action.rs
    - src/app.rs
    - src/cli_targets.rs
    - src/driver_cli.rs
    - src/driverctl_cli.rs
    - src/inbox.rs
    - src/input.rs
    - src/launch_target.rs
    - src/main.rs
    - src/main_loop.rs
    - src/next_cli.rs
    - src/registry.rs
    - src/task_cli.rs
    - src/tui.rs
    - src/ui/screens/owner_block.rs
    - tests/launch_target_cli.rs
    - tests/launcher_auth.rs
    - tests/next_cli.rs
    - tests/quit.rs
    - docs/ARCHITECTURE.md
    - docs/CONFIGURATION.md
    - docs/GETTING-STARTED.md
decisions:
  - "[inferred] The log folder is created before the log appender, which otherwise complains on stderr on a first run"
  - "[inferred] add prints all its refusals escaped, also the ones that used to leave main as an error"
  - "[inferred] The hint for a linked worktree also says when its main worktree is no GSD project"
metrics:
  tasks: 3
  commits: 14
  plan_head_before: c5d53e6da81b4484dd97c839a8e339ec9eab2cc8
  plan_head_after: a8d66fb3c7884b074a160120ffea5f7627d03c99
---

# Quick 261223-oae: 17 Review Findings in the Command Line, Terminal Input, Event Loop and Inbox Rows

A paste is now text everywhere, the commands print hints that work, inbox rows say what to do, and an
idle dashboard is woken by its tick alone. All 17 findings are fixed, none skipped.

## Findings and commits

| # | Severity | Fix | Commit |
|---|---|---|---|
| F1 | Major | `driver auth setup` looks at the terminal's unfinished line, refuses it and clears the rest | 51d88f20 |
| F2 | Major | Bracketed paste; a paste is typed into the open field as one line, ignored without one | 98fa73d4 |
| F11 | Nit | "made while the app was busy" | 8e2c2d5f |
| F9 | Nit | One `out_line`, one `err_line` | f85b2fd8 |
| F17 | Nit | `next` uses the resolver of `status` and `inbox` | 2f7e1a0b |
| F5 | Minor | The hint under a refused folder asks what `add` asks | 7db95ef3 |
| F6, F7, F8, F13 | Minor, Nit | `add`, `remove`, `list`: right program name, escaped paths, no panic, next step | 75b7f2b8 |
| F12 | Nit | At most 14 log files | 2efde824 |
| F14 | Nit | One arm for the commands `main` runs early | 5615f3d4 |
| F3 | Minor | `workstream <name>`, "milestone done: start the next or close it" | 06bcf5df |
| F4 | Minor | The finishing command has its own cell in collapsed rows | d2639d45 |
| F10 | Nit | The test compares with `DIGEST_MAX_LINES` | 2f7981a3 |
| F16 | Nit | A held background action is applied before the editor opens | 0aebbcab |
| F15 | Nit | The redraw timer is one second | a8d66fb3 |

## The Major findings, seen failing first

F1, `a_wrapped_token_pasted_on_a_terminal_is_refused` on the unchanged code:

```
Paste the token printed above, then press Enter: stored at <scratch>/config/gsd-meta-manager/driver-oauth-token (0600)
  left: Some(0)
 right: Some(1)
```

F2, `a_pasted_line_break_does_not_submit_the_field` on the unchanged code:

```
panicked at src/input.rs:726:49:
a paste reaches the app
```

## Tests

- Library and binary unit tests of the touched modules: 306 and 16 passed.
- 17 integration test files, all passed: launcher_auth, quit, terminal_loss, launch_target_cli, next_cli,
  status_cli, inbox_cli, owner_digest, driver_new, driverctl_client, registry_test and the source guards
  async_blocking, ui_thread_blocking, spawn_seam, focus_entry, registry_worktree, oneoff_runtime_seam.
- Clippy with `-D warnings`, native (lib, bins, tests) and for `x86_64-pc-windows-gnu` (bins): clean.
  `cargo fmt --check`: clean.
- The golden files did not change. The full suite is the coordinator's.

## Deviations from Plan

**1. [Rule 1 - Bug] The log limit printed an error on a first run**
- **Found during:** Task 2, by `tests/driver_new.rs`
- **Issue:** With a file limit the appender looks for old files before it creates its folder, and prints
  "Error reading the log directory/files" to stderr when there is none.
- **Fix:** `init_tracing` creates the folder first. A test expects an empty stderr on a first run.
- **Commit:** 2efde824

**2. [Rule 2 - Security] The other refusals of `add` are escaped too**
- **Issue:** "No .planning/ directory found at ..." left `main` as an error and printed the path raw.
- **Fix:** It is printed escaped, with the same exit code.
- **Commit:** 75b7f2b8

**3. Verified together, then committed one by one.** The machine was so busy that every build waited up to
half an hour. The final state was tested as a whole, and the commits were made from it step by step. Only
the F1 commit was tested by itself before it was made.

## Limits that remain

- A paste into the still empty phase-number field is ignored, because there letters are commands until a
  digit is typed.
- In the TUI's Owner block the phrase column holds 30 cells, as before, so an idle workstream reads
  "milestone done: start the nex…" there, with the command beside it. The printed inbox shows all of it.
- An old Windows console has no bracketed paste. There a paste still arrives as keys; the log says so.
- A folder whose name holds control characters is shown escaped in the suggested command, so that command
  cannot be copied as it is.
