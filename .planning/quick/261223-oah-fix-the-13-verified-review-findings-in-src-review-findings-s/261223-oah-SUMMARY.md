---
phase: quick-261223-oah
plan: 01
subsystem: launcher, multiplexer, state-reader, oneoff
tags: [planted-files, submodules, tmux, herdr, gui-terminal, backlog]
requires:
  - 261223-oab (root pointer files of the planted-file guard, GIT_HARDENING in git_ops.rs)
provides:
  - "Planted-file guard over every git directory of the checkout, snapshot format 2"
  - "Tmux focus that moves the user's own terminal and reports what fell short"
  - "One listing per multiplexer server and location run"
affects: [driver push, session focus, session open, backlog dispatch]
key-files:
  created: []
  modified:
    - src/launcher/push/planted.rs
    - src/state_reader/git_ops.rs
    - src/multiplexer/mod.rs
    - src/multiplexer/tmux.rs
    - src/multiplexer/herdr.rs
    - src/multiplexer/location.rs
    - src/multiplexer/gui.rs
    - src/multiplexer/fixtures.rs
    - src/oneoff/backlog.rs
    - src/ui/screens/detail.rs
    - tests/launcher_push.rs
    - tests/spawn_seam_guard.rs
    - docs/DRIVER-SANDBOX.md
    - docs/CONFIGURATION.md
key-decisions:
  - "Snapshot format 2; version 1 baselines stay readable"
  - "The user's tmux client is the one whose active pane is $TMUX_PANE; otherwise none is moved"
  - "A new tmux window gets its directory from the calling process, not from -c"
requirements-completed: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13]
actuals:
  tokens: 40900
  tasks: 3
  commits: 10
plan_head_before: 338c0f82
plan_head_after: 15d1f8db
completed: 2026-12-24
status: complete
---

# Quick task 261223-oah: review findings set 12

**The planted-file guard compares every git directory of a checkout, a tmux focus reaches the
user's screen or says why not, and opening, locating and the backlog lookup do what they report.**

All 13 findings and the related gap are fixed; none was skipped.

## Findings

| # | Commit | Test |
|---|---|---|
| F1 | ed343fcc | `a_commondir_in_a_nested_or_submodule_git_dir_is_a_finding_in_both_modes`, `the_nested_git_dir_files_are_compared_with_the_baseline` |
| F2 | ed343fcc | `push_refuses_a_changed_submodule_config`, `the_files_of_a_submodule_git_dir_are_compared_with_the_baseline`, `strict_mode_scans_submodule_configs`, `an_older_baseline_is_still_compared` |
| F3 | 956de6f2 | `focus_moves_the_users_client_to_the_other_session`, `the_reveal_moves_the_users_client_too`, `focus_never_moves_a_client_it_cannot_attribute` |
| F4 | 1957483e | `a_directory_name_that_is_not_utf8_is_walked` |
| F5 | deec3b69 | `a_gui_terminal_is_detached_and_reaped` |
| F6 | 91db661e | `one_locate_run_asks_each_multiplexer_once`, `a_failed_listing_is_asked_once_per_run` |
| F7 | d3e54b67 | `a_new_window_gets_its_directory_from_the_calling_process`, and the live tmux test |
| F8 | 53b614ad | `a_number_two_directories_carry_is_refused` |
| F9 | 1957483e | `a_finding_line_shows_no_invisible_characters` |
| F10, F11 | 15d1f8db | comments only |
| F12 | 3bdc815b | the existing parser tests, with the longer listing format |
| F13 | 956de6f2 | `a_failed_window_selection_is_a_failed_focus`, `a_failed_pane_selection_or_client_switch_is_noted`, `a_note_of_the_reveal_reaches_the_message` |
| Related gap | ed343fcc, 43cc6430 | `a_project_folder_that_becomes_a_repository_is_a_finding`, `a_git_entry_that_appears_during_a_run_is_a_finding`, `a_project_folder_laid_out_as_a_repository_is_not_read` |

## Seen failing first

- F1: `a_commondir_in_a_nested_or_submodule_git_dir_is_a_finding_in_both_modes`: left `[]`, right
  `["git-config-key:core.fsmonitor nested/.git/common/config", "created nested/.git/commondir"]`.
- F2: `push_refuses_a_changed_submodule_config`: exit code left `Some(0)`, right `Some(1)`.
  `strict_mode_scans_submodule_configs`: left `[]`, right
  `["git-config-key:core.fsmonitor .git/modules/group/lib/config"]`.
- F3: `focus_moves_the_users_client_to_the_other_session`: the calls held no `list-clients` and no
  `switch-client`. `the_reveal_moves_the_users_client_too`: left `[]`.
- F13: `a_failed_window_selection_is_a_failed_focus`: left `"Switched to alpha"`, right
  `"tmux select-window exited exit status: 1: select-window refused"`.
- Related gap: `a_project_folder_that_becomes_a_repository_is_a_finding`: left `[]`, right
  `["nested-git .", "git-config-key:core.fsmonitor config"]`.
  `a_project_folder_laid_out_as_a_repository_is_not_read`: the bare folder was read (left `true`,
  right `false`).
- The tests for F5, F6, F8 and a hooks directory that cannot be listed failed first too. Those for
  F4, F7 and F9 were written with the fix and not run without it.

## Decisions (inferred, all reversible)

- `Snapshot::VERSION` is 2 and version 1 stays readable. Files version 1 did not record are not
  reported as created; their configs are scanned for keys, and a commondir is always a finding. A
  plain bump would park the runs in flight and check them less.
- Submodules of linked worktrees are covered as well. `.sample` hooks are skipped outside the root
  `.git`, because git never runs them.
- A name that is not UTF-8 gets a key of its lossy text, a NUL and the hex of its bytes.
- A registered project whose own folder is a bare repository is no longer read by the dashboard.
  The Git tab then shows no history; `load_git_log` returns an empty list when git fails, as before.
- The user's tmux client is found by its active pane. When there is none, no client is moved, and a
  target session that is attached somewhere counts as plain success.
- A new tmux window gets its directory through the calling process instead of `-c`.
- The optional read-only bind of the newly covered files in the sandbox is not taken up.

## Not covered

- **Submodules of nested repositories are not walked.** Of a nested repository, the files directly in
  its `.git` are compared, not those of git directories below its `.git/modules`.
- A directory that cannot be listed is still skipped by the walk for nested repositories; it does not
  count as truncation. A `hooks` directory that cannot be listed is recorded.

## Public signatures changed (for the release notes)

- `FocusPlan` has a new field `viewer`, the TUI's own environment.
- `MultiplexerBackend::focus` and `focus_tty` take a `viewer: &EnvSnapshot`; `locate_session` and
  `locate_tty` take a `memo: &ReadMemo`.
- `focus_with` takes `&FocusPlan` instead of the backends and the environment.
- New public type `multiplexer::ReadMemo`. `ENV_KEYS` also holds `TMUX_PANE`.

## Deviations from the plan

- `log.showSignature=false` (item 261223-oac) is not in this worktree. The bare-repository flag does
  not depend on it, so the task went on. Both edit the argument list in `git_read_command`: keep both
  flags at the merge.
- The layout check also accepts a HEAD with a `commondir`, because git looks for `objects` and `refs`
  in the directory that file names.
- Added: a `hooks` directory that cannot be listed is recorded, for the root `.git` too, because git
  still finds a hook in it.
- Added: when tmux cannot list its clients, the focus message says that it could not check, instead
  of reporting plain success.

## Verification

At 15d1f8db; the coordinator runs the full suite.

- `cargo test --lib -- launcher::push state_reader::git_ops multiplexer:: oneoff::backlog oneoff::recycle
  ui::screens::session_open`: 275 passed, 0 failed, 3 ignored.
- `cargo test --test launcher_push --test spawn_seam_guard --test focus_entry_guard --test
  ui_thread_blocking_guard --test async_blocking_guard`: 42 passed, 0 failed.
- The ignored live tmux test, on a private tmux server: passed.
- `cargo fmt --check`, clippy with `-D warnings` for the host and for `x86_64-pc-windows-gnu`: clean.
- Every commit passes `cargo check --lib --tests` on its own.

## Self-Check: PASSED
