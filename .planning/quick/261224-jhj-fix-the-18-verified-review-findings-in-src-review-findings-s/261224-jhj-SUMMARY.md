---
quick_id: 261224-jhj
phase: quick-261224-jhj
plan: 01
status: complete
subsystem: registry, create flow, session detection, CLI verbs
tags: [registry, create-project, sessions, status, inbox, task]
key-files:
  modified:
    - src/action.rs
    - src/agents/processes.rs
    - src/app.rs
    - src/cli_targets.rs
    - src/config.rs
    - src/driver_cli.rs
    - src/inbox_cli.rs
    - src/main.rs
    - src/multiplexer/mod.rs
    - src/project_creator.rs
    - src/registry.rs
    - src/session_detector.rs
    - src/status_cli.rs
    - src/task_cli.rs
    - src/text.rs
    - src/ui/screens/create_project.rs
    - src/ui/screens/text_prompt.rs
    - tests/common/pty.rs
    - tests/launch_target_cli.rs
    - tests/quit.rs
    - tests/spawn_seam_guard.rs
    - tests/status_cli.rs
    - tests/ui_thread_blocking_guard.rs
    - docs/CONFIGURATION.md
actuals:
  tokens: 33000
  tasks: 3
  commits: 10
metrics:
  tasks: 3
  commits: 10
  completed: 2026-12-25
plan_head_before: c3b2452c76651028addf209ff0f511739398b652
plan_head_after: 6ad7d4eec48ab067542043e00837fcadb3000b05
---

# Quick 261224-jhj: registry, create flow, sessions and CLI verbs Summary

One folder has one alias, a creation that cannot be registered runs nothing, a session poll on Linux starts no
process, and `task stop` tells the truth about a landing. All 18 review findings are fixed, none skipped.

## Findings and commits

| Finding | Commit | Result |
|---------|--------|--------|
| F6 | f1d83273 | `alias_of_root` in registry.rs; both add functions and the CLI refuse a second alias and name the one there is |
| F5 | 43477a76 | a git folder with its own `objects` is a whole repository, whatever the folders above it are called |
| F12, F13 | fab2d8d4 | docs hold the current rule; the message counts four subjects |
| F1, F2 | 285712eb | typed alias through the create flow, refusal before the first hook, last line of `git init` in the error |
| F3, F4 | 3565ec92 | Tab offers folders only, fills in the common prefix, counts all matches, works without a slash |
| F7 | 3f7585da | one pass over the process list; `pgrep` only outside Linux |
| F8, F9, F14 | f6e894fb | more Codex subcommands refused, `tty` is a terminal or null, nothing is read behind `--` |
| F10 | 19254d45 | `map_slots`: up to four projects at a time, output in the same order |
| F15 | d255698e | `Config::egress_allowlist_for`, used by the four CLI verbs |
| F11, F16, F17, F18 | 6ad7d4ee | exit 1 for a landing that goes on, char-safe shas, pasteable diff command, the real state of a run |

The part of F1 that judges the name in the name field came from 261224-09b.

## Tests seen failing first

- F6: `add <folder> other` ended with exit 0 instead of 1.
- F5: `left: Some(".../super/.git/modules")`, expected `None`.
- F1: `expect_err("a second alias")` got `Ok`. F2: the message ended after `exit status: 128`.
- F3, F4 (run with the old algorithm behind the new signature): `Some(("file", 1))` for a plain file, 20 of 25
  matches, 20 matches for `~`, `None` for a name without a slash, no common prefix filled in.
- F8: `codex review` counted as interactive. F14: `Some(" is ignored by my script")`. F9: `"pipe:[...]"` instead of null.
- F11: `Ok("the landing of ... got a stop request ...")`. F16: panic while cutting the sha. F17: path without quotes.
  F18: `not live` for a preparing run.

Not seen failing: the unit tests of functions that are new (`alias_for`, `pids_named`, `map_slots`,
`egress_allowlist_for`) and the registry unit test for F6, whose behavior the CLI test showed failing.

## Decisions (inferred, all reversible)

- A config that already holds two aliases of a folder stays as it is; only a new one is refused, with the
  alphabetically first alias in the message.
- `pgrep` stays outside Linux with its time limit. `GSDMM_PROC_DIR` ("Tests only") replaces the listing, not the facts about a pid.
- The added Codex subcommands count only directly after `codex`.
- Four readers at a time for `status` and `inbox`.
- Stop and kill of a landing that goes on exit 1; a pause stays 0.
- `..` completes to `../` (not in the plan: no listing holds it, and before it listed its children).
- Public API changes for the notes of the next minor release: `Action::CreateProjectResult`, `create_project`,
  `tab_complete_path`; new are `alias_for`, `Completion`, `registry::alias_of_root` and `Config::egress_allowlist_for`.

## Deviations from the plan

- Shas and ranges in the diff command go through `shell_word` as well, since the record is not trusted. A normal sha looks as before.
- The egress error is now escaped by the CLI verbs, which printed a stored alias raw. Normal text looks as before.
- F11, F16, F17 and F18 share one commit, because their tests share one new module.
- `src/text.rs`: one test comment quoted a sentence that F12 removed. `src/multiplexer/mod.rs`: one row added to
  `terminal_names_are_terminals_only`.
- Removed tests: `a_create_project_result_that_cannot_be_registered_is_shown` (the type leaves no such case) and
  `only_terminal_devices_count_as_a_codex_stdin` (its function is gone; the cases are in `terminal_names_are_terminals_only`).
- Changed expectations: `CLAUDE_ARGV_SITES` counts 35 instead of 31 sites in session_detector.rs, from the new test
  lines for F14. `a_failing_hook_reports_its_exit_status` now also checks that the hook's output stays out, and has a longer name.
- The local commits of Task 2 and 3 were made twice: the first split held a file that did not compile. The final tree is the same.

## Verification

- Targeted tests, all green on the final code of their files: launch_target_cli 11, registry_test 15,
  registry_worktree_guard 8, status_cli 35, inbox_cli 38, next_cli 19, agents_process 7, quit 6, terminal_loss 4,
  spawn_seam_guard 12, ui_thread_blocking_guard 3, async_blocking_guard 8, oneoff_e2e (paus, stop, send, budget) 14,
  and the lib and bin filters of the plan.
- `cargo clippy --locked --all-targets -- -D warnings` and `cargo fmt --check` are clean.
- `cargo check --locked --tests` for `x86_64-pc-windows-gnu` is clean (check, not clippy). It compiles the `pgrep` code.
- The full suite was not run; that is the coordinator's.
