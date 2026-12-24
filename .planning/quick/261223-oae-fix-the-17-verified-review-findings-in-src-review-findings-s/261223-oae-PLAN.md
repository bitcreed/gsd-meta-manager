---
quick_id: 261223-oae
mode: quick-batch
phase: quick-261223-oae
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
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
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17]

must_haves:
  truths:
    - "A token pasted over two lines without a final newline is refused, nothing is stored, and the rest of the paste does not reach the shell prompt"
    - "A pasted text of several lines lands in the open text field as one line and submits nothing; a paste without an open text field does nothing"
    - "The terminal's bracketed paste mode is on while the TUI owns the screen and off after every way out"
    - "An idle workstream row names the workstream and says that its milestone is done; a finished phase shows its whole finishing command in NEXT and --lane rows"
    - "The hint under a refused launch target is a command that works, or says why the folder cannot be registered"
    - "list, add and remove survive an unwritable stdout, print paths escaped, and say what to do next"
    - "At most 14 daily log files are kept"
    - "An idle dashboard is woken by its tick only, and a background message that was already received is never dropped"
  artifacts:
    - path: "src/driver_cli.rs"
      provides: "the look at a terminal's unfinished line"
      contains: "ICANON"
    - path: "src/tui.rs"
      provides: "bracketed paste on in init, off in restore"
      contains: "EnableBracketedPaste"
    - path: "src/app.rs"
      provides: "a paste typed into the open text field"
      contains: "Action::Paste"
    - path: "src/launch_target.rs"
      provides: "the hint judged by the checks of add, and shell_word"
      contains: "shell_word"
    - path: "src/cli_targets.rs"
      provides: "the only out_line and err_line"
      contains: "pub fn err_line"
  key_links:
    - from: "src/input.rs"
      to: "src/app.rs"
      via: "Event::Paste becomes Action::Paste, which App::update applies"
    - from: "src/next_cli.rs"
      to: "src/cli_targets.rs"
      via: "resolve_target, so next and status agree on what a name means"
    - from: "src/main.rs"
      to: "src/launch_target.rs"
      via: "suggestion(&config) and shell_word in every printed add command"
---

<objective>
Fix 17 verified review findings in the command line, the terminal input, the event loop and the inbox
rows, each at its root cause.

Purpose: a paste must never lose data or store half a token, and what the commands print must be true
and usable.
Output: the fixes with their tests, and the docs in line with them.

**The findings and where they are handled**

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | `driver auth setup` stores half of a line-wrapped token pasted without a final newline | 1 |
| F2 | Major | A paste of several lines submits its first line and runs the rest as hotkeys | 1 |
| F11 | Nit | Ungrammatical status line after a stall | 1 |
| F5 | Minor | Opening an unregistered folder hides the real refusal and suggests an `add` that fails | 2 |
| F6 | Minor | The duplicate-alias error names a command that does not exist | 2 |
| F7 | Minor | `list` panics when stdout cannot be written | 2 |
| F8 | Minor | Project paths reach the terminal unescaped in `list` and `add` | 2 |
| F9 | Nit | `out_line` and `err_line` are defined eight times | 2 |
| F12 | Nit | Daily log files are never deleted | 2 |
| F13 | Nit | Empty `list` and `remove` of an unknown alias do not say what to do next | 2 |
| F14 | Nit | Eight copies of the same unreachable match arm | 2 |
| F17 | Nit | `next` has its own copy of the target resolver | 2 |
| F3 | Minor | An idle workstream reads as "1 check" of a phase with no name | 3 |
| F4 | Minor | The finishing command of an all-passed phase is cut off in NEXT and `--lane` rows | 3 |
| F10 | Nit | The digest line-budget test allows three lines more than the budget | 3 |
| F15 | Nit | The idle loop wakes about 60 times a second | 3 |
| F16 | Nit | `pump` drops a background action it already holds when a key opens the editor | 3 |

All 17 were checked against f3e36f3e during planning and still apply.

**Decisions of this plan [inferred]**

- F2: line breaks at the start and the end of a paste are dropped instead of becoming a space. A line
  copied with its newline is the most common paste, and a trailing space breaks an alias or a path.
- F5: the hint is judged in `suggestion(&config)`, not returned by `auto_register`. The `driver` and
  `task` commands print the same hint and never call `auto_register`, so this mends all of them. It is
  not judged in `resolve_launch_target`: `status`, `inbox` and `next` call that too and ignore the
  hint, and judging it can run git.
- F13: the hint for `remove` goes into main.rs, because the library sentence is also used elsewhere.
- F15: one second, longer than the 250 ms tick, so that the timer fires only when the ticks stop.

**Neighboring items of this batch** touch some of the same files. Keep edits there small and find the
code by name if it moved: 261223-oaf (src/tui.rs: signals, and the header of src/text.rs), 261223-oab
and 261223-oad (src/task_cli.rs), 261223-oac (src/action.rs, src/app.rs).
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<executor_constraints>
- Run unattended. Mark decisions you infer as inferred in the summary.
- Run cargo as `heavy cargo ...` with the 10-minute limit or in the background. A timeout is not a
  pass. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters command output. Use `rtk bypass` whenever a check depends on raw output.
- Majors (F1, F2): write the test first, run it, see it fail and quote the failure in the summary.
- Tests use temp folders and a scratch `--config`, never the user's registry or running processes.
- US spelling. Path-scoped conventional commits, `git add` only for new files. No push, tag or version
  bump. Leave .planning/STATE.md alone.
</executor_constraints>

<context>
@AGENTS.md

Anchors at f3e36f3e.

- src/driver_cli.rs: line writers 26-37, `shell_word` 42 with its tests 586, the prompt 129-133,
  `more_input_pending` 193, `resolve_project` 250.
- src/input.rs: `StaleGate` 46-93, `ignored_input_message` 96, `is_text` 112, `map_event_to_action` 217.
- src/tui.rs: `init` 53, `restore` 93, `Handoff` 201. src/action.rs: `Action` 17, `name` 546.
- src/app.rs: `update` 2904 (`RawKey` 3041), `captures_text` 4092, `handle_key` 4122.
- src/main_loop.rs: `REDRAW_INTERVAL` 44, `pump` 109, `leaves_the_loop` 193.
- src/main.rs: `init_tracing` 47, the `Add` arm 186, `Remove` 294, `List` 324, the unreachable arms
  401-453, the scan echo 481, the launch target 509-528, the tick comment 553.
- src/launch_target.rs: `suggestion` 35, `auto_register` 147. src/registry.rs: `linked_worktree_main` 583,
  `add_project` 614, `derive_alias` 1227, `unique_alias` 1251.
- src/cli_targets.rs: `out_line` 39, `checked_slot` 49, `resolve_target` 91, `fail` 133.
- src/next_cli.rs: line writers 52-62, `resolve_root` 70, `run` 177.
- src/inbox.rs: `detail` 368, `group_line_ext` 479, `phase_cell` 1362, `collapsed_of_in` 1390,
  `DIGEST_MAX_LINES` 1608, the budget test 2260; the test helpers `group`, `entry`, `named` 1804-2126.
- src/ui/screens/owner_block.rs: `phase_text` 382, `row_cells` 421, `sample_owner_digest` in the tests.
- tests/common/pty.rs shows how a pty is opened; `Setup` and `App` there run the real binary on one.
- tests/launcher_auth.rs: `install_setup_shim`, `auth`, `run_with_stdin`, `text`, `PASTED`.

Checked facts:

- crossterm 0.29 has bracketed paste in its default features and hands over one `Event::Paste` for the
  whole paste. On an old Windows console the enable and disable commands return an error.
- tracing-appender 0.2.6 deletes old files when the appender is built and at each rollover, and only
  files whose name starts with the prefix.
- On Linux, clearing `ICANON` makes an unfinished line readable. `tcsetattr` must use
  `OptionalActions::Now`; `Flush` would throw the paste away before it is looked at.
- Every screen with a typed field answers `captures_text`. The one that picks a phase by number does so
  only once a digit was typed, so a paste into its empty field is ignored.

Guards that limit where code may go: `tests/async_blocking_guard.rs` (no file or process calls inside
an `async fn`, `async_main` included) and `tests/ui_thread_blocking_guard.rs`.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: A paste is text, in the TUI and in `driver auth setup` (F1, F2, F11)</name>
  <files>Cargo.toml, src/driver_cli.rs, src/tui.rs, src/input.rs, src/action.rs, src/app.rs, src/main_loop.rs, tests/launcher_auth.rs, tests/quit.rs, docs/ARCHITECTURE.md</files>
  <behavior>
    - On a terminal, a token split over two lines without a final newline makes `driver auth setup` exit 1. No token file exists, no part of the token is printed, nothing of the paste is left in the terminal, and the terminal's modes are as before.
    - On a terminal, a token on one line with its newline is stored.
    - `one\r\n\ntwo` pasted into the open enqueue field gives `one two`. The field stays open and nothing is queued.
    - `\nabc\n` gives `abc`. An ESC or tab inside a paste is dropped.
    - A `q` pasted on the dashboard does not quit.
    - A paste that waited out a stall is kept in a text field, and dropped and counted elsewhere.
    - The app writes `ESC [ ? 2004 h` at the start and `ESC [ ? 2004 l` when it ends.
  </behavior>
  <action>
**F1, test first.** In tests/launcher_auth.rs add a helper that runs a command with its stdin on a pty of its own and stdout and stderr piped (`openpt`, `grantpt`, `unlockpt`, `ptsname` as in tests/common/pty.rs), writes the given text to the master and returns the output and the still open terminal side. Add `a_wrapped_token_pasted_on_a_terminal_is_refused`: split `PASTED` at 24 characters, send the two pieces with one newline between them and none at the end. Expect exit 1, "more than one line" in the output, no token file, and neither piece in the output. Then check the terminal: `ICANON` is set, `NONBLOCK` is not, and with `ICANON` cleared a non-blocking read gives `WouldBlock`. Run it on the unchanged code; today it exits 0 and stores the first piece. Add `a_token_pasted_on_a_terminal_is_stored` for the normal case.

The fix, in `more_input_pending`: keep today's body as the look itself, in a function of its own. When stdin is not a terminal, that look is all, as before. When it is one: sleep 100 ms so the rest of the paste can arrive, read the termios, clear `LocalModes::ICANON` with `tcsetattr` and `OptionalActions::Now`, look, then `tcflush` with `QueueSelector::IFlush` and put the saved termios back. Restore and flush whatever the look says. If the termios cannot be read or set, only look. Say in the doc comment why: in canonical mode an unfinished line is not readable. Let the refusal say to paste the token as one line. In Cargo.toml add `termios` to the features of the normal Unix rustix entry and a sentence to its comment; it adds no package, so Cargo.lock does not change.

Commit as `fix(driver): refuse a token pasted over two lines without a final newline`.

**F2, test first.** In the tests of src/input.rs add `a_pasted_line_break_does_not_submit_the_field`: `App::new_for_test()`, push `EnqueueScreen` with `process_screen_action`, map `Event::Paste` with two lines through `map_event_to_action`, apply the result to the app, and expect the joined text in `ctx.input_buffer` and `enqueue` still on top. Written with `expect` on the mapped action it compiles on the unchanged code and fails there, because the event is dropped.

The fix:
- src/action.rs: `Action::Paste(String)`, one pasted text, with its arm in `name`.
- src/input.rs: `map_event_to_action` forwards `Event::Paste`. `is_text` says yes to a paste; update the rules in the doc of `StaleGate`. Add the pure `pasted_line(text) -> String`: drop the line breaks at both ends, turn each inner run of CR and LF into one space, drop every other control character.
- src/app.rs: `Action::Paste` goes to a method that does nothing unless `captures_text()` is true, and otherwise feeds the characters of `pasted_line` to `handle_key` as `KeyCode::Char` without modifiers. It asks `captures_text()` again before each character, so the rest can never reach another screen as commands.
- src/tui.rs: `init` turns bracketed paste on after the alternate screen is entered, `restore` turns it off before leaving it. Ignore an error of either command, with a log line in `init`: an old Windows console has no such mode, and on a dead terminal the other steps already report the loss. The editor handoff, the panic hook and every exit go through these two functions. Mention the mode in the module header next to mouse capture.

More tests: `pasted_line` for the cases above and the stale paste in src/input.rs, the pasted `q` on the dashboard, and in tests/quit.rs `bracketed_paste_is_on_while_the_app_runs`, which waits for the enable sequence after the start, quits, and waits for the disable sequence.

In docs/ARCHITECTURE.md add the paste to the events the terminal reader maps, and that a paste is typed into the open text field as one line and ignored without one.

**F11.** `ignored_input_message` reads `Ignored {count} {what} made while the app was busy`. Update its two tests in src/input.rs and the two in src/main_loop.rs.

Commit as `fix(tui): treat a paste as text, never as keys` and `fix(tui): correct the status line after a stall`.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launcher_auth >"$log" 2>&1 && rtk bypass grep -c 'a_wrapped_token_pasted_on_a_terminal_is_refused ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- input:: action:: main_loop:: >"$log" 2>&1 && rtk bypass grep -c 'a_pasted_line_break_does_not_submit_the_field ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test quit --test terminal_loss >"$log" 2>&1 && rtk bypass grep -c 'bracketed_paste_is_on_while_the_app_runs ... ok' "$log"  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>Both Major tests were seen failing and pass now. Pipes behave in `driver auth setup` as before. Three commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The commands tell the truth and survive a closed pipe (F5 to F9, F12 to F14, F17)</name>
  <files>src/main.rs, src/cli_targets.rs, src/launch_target.rs, src/registry.rs, src/driver_cli.rs, src/driverctl_cli.rs, src/next_cli.rs, src/task_cli.rs, tests/launch_target_cli.rs, tests/next_cli.rs, docs/CONFIGURATION.md, docs/GETTING-STARTED.md</files>
  <behavior>
    - Opening an unregistered folder: without `.planning/` the hint says it is not a GSD project and names no `add`. With a taken or inadmissible folder name it gives `add` with the quoted path and a free alias, and that command works when run. For a linked worktree it names the main worktree, or the alias of that when it is registered. Otherwise it gives `add` with the path.
    - `add` with a taken alias names the right binary and the quoted path. When the entry has the same path it says that the project is already registered, and asks for nothing.
    - `list` with stdout on `/dev/full` exits 0 without a panic.
    - A path with an ESC prints none in `add` and `list`.
    - `list` on an empty registry and `remove nope` say how to go on.
    - With 20 old log files a run leaves 14 and does not touch other files in that folder.
    - `next` and `status` refuse the same targets with the same text; `next` with a folder still reads no registry.
  </behavior>
  <action>
Work from the bottom up. Each step is a commit.

**F9.** Add `pub fn err_line` next to `out_line` in src/cli_targets.rs. Delete the copies in driver_cli.rs, driverctl_cli.rs, next_cli.rs and task_cli.rs (both levels) and import the shared ones. In driver_cli.rs `out_line` is used on Linux and macOS only, so gate its import, and move `use std::io::Write` into `auth_setup`, its last user there. `out` in driverctl_cli.rs prints without a newline and stays. Commit as `refactor(cli): keep one out_line and one err_line`.

**F17.** `resolve_root` in next_cli.rs calls `cli_targets::resolve_target`: with `Config::default()` when the target itself holds `.planning/`, so the registry is not read (the sandbox has none), else with the loaded registry and the working directory. `Slot::Failed` becomes its message. Print refusals with `cli_targets::fail("next", ...)`. Update the module header of cli_targets.rs, which names only `status` and `inbox`, and the doc of `resolve_root`. In tests/next_cli.rs add a test that a registered project whose folder is gone gets the same message from `next` as from `status --json`. Commit as `refactor(cli): resolve the target of next like status and inbox`.

**F5.** Move `shell_word` with its tests from driver_cli.rs to src/launch_target.rs as `pub fn`, for all platforms, and use it from there. `LaunchTargetError::suggestion` takes the `&Config`. For `Unregistered` it asks what `add` would ask, in the order of `registry::add_project`, and answers with the first that applies:
1. `registry::linked_worktree_main(path)` names a main worktree: say that the folder is a git linked worktree. If the main worktree resolves to a registered alias, say that it belongs to that project and to use its alias (the hint also ends `driver` and `task` refusals, so no command here), else give `gsd-meta-manager add <main worktree>`.
2. No `.planning/` directory: say so, and that it is not a GSD project.
3. The folder name is not UTF-8, not an admissible `Alias` or already a key of the registry: say that the folder name cannot be the alias, and give `gsd-meta-manager add <path> <alias>` with `unique_alias(config, &derive_alias(path))`. Make these two functions `pub(crate)`.
4. Otherwise `Register it first: gsd-meta-manager add <path>` as today.

Every path and alias in a command goes through `shell_word`, every path in a sentence through `render_for_terminal`. `auto_register` stays as it is; let its doc say that the hint names the reason. Pass the config at the two callers: `app.ctx.config` in main.rs, which holds the registry as it was judged last, and `config` in `resolve_project`.

Unit tests in launch_target.rs for the four cases; build the linked worktree by hand as the registry tests do. Existing tests: `ancestry_is_component_wise_so_foo_does_not_claim_foobar` checks the `add` hint on a folder without `.planning/`, so give that folder one. In tests/launch_target_cli.rs the helper `assert_refused_before_the_tui` expects an `add` hint everywhere: pass it the expected hint, and expect the no-project text for the bare folder. Add a binary test that opens a second project whose folder name is taken, runs the suggested `add` and sees it succeed. Commit as `fix(cli): suggest an add command that works for an unregistered folder`.

**F6, F7, F8, F13** in the `Add`, `Remove` and `List` arms of main.rs:
- Print to stdout with `out_line` and to stderr with `err_line` in the three arms.
- Show paths through `render_for_terminal`, and through `shell_word` inside a printed command. This covers both explicit-alias hints, the confirmation of `add`, the table of `list`, and the main worktree in the linked-worktree hint. Do the same for the root that `envelope scan` echoes: it is the same mistake.
- A taken alias: compare `canon_or_raw` of the entry's path with the canonical path. The same path: say it is already registered under that alias. Another path: the present message, with the binary's real name. Exit 1 in both cases.
- An empty list: `No projects registered. Add one: gsd-meta-manager add <path>`.
- An unknown alias in `remove`: append ` (registered aliases: gsd-meta-manager list)` to the error, whose name is already escaped.

Binary tests in tests/launch_target_cli.rs, whose header should then say that it also covers `add`, `remove` and `list`: `list_survives_a_stdout_that_cannot_be_written` (Linux only), one for the control character in a path (Unix only), and one each for the two duplicate cases, the empty list and the unknown alias. Commit as `fix(cli): escape paths, survive a closed stdout and name the next step`.

**F12.** Add `.max_log_files(14)` to the builder in `init_tracing`. In docs/CONFIGURATION.md say in the two log rows that the newest 14 files are kept, and correct the pattern row, which names a function the code no longer calls. Binary test `old_log_files_are_deleted` (Linux only): 20 dated files and one other file in the scratch data folder, then `list`. Commit as `fix(log): keep the newest 14 daily log files`.

**F14.** Replace the eight arms that can never be reached with one or-pattern arm and one error text, `this command is dispatched in main before the async runtime exists`, with `main` in backticks. Keep the match exhaustive without a wildcard. The comment block above the first of them is mostly about the envelope arms: move that part to the `Envelope` arm. Commit as `refactor(cli): fold the unreachable command arms into one`.

**Docs.** docs/GETTING-STARTED.md says under "Empty dashboard after `add`" that `add` does not enforce the presence of `.planning/`. It does; correct the paragraph, in the F5 commit.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launch_target_cli --test next_cli >"$log" 2>&1 && rtk bypass grep -cE '(list_survives_a_stdout_that_cannot_be_written|old_log_files_are_deleted) ... ok' "$log"  # [HEAD=0 EXPECT==2 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --lib --bins -- launch_target:: startup:: driver_cli driverctl_cli next_cli task_cli cli_targets</automated>
    <automated>heavy rtk bypass cargo test --locked --test status_cli --test inbox_cli --test driver_new --test driverctl_client --test registry_test --test async_blocking_guard --test ui_thread_blocking_guard</automated>
    <automated>test "$(rtk bypass grep -rhE 'fn (out_line|err_line)\(' src | wc -l)" -eq 2  # [HEAD=8 EXPECT==2 @f3e36f3e]</automated>
    <automated>test "$(rtk bypass grep -c 'is dispatched in' src/main.rs)" -eq 1  # [HEAD=8 EXPECT==1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo clippy --locked --target x86_64-pc-windows-gnu --bins -- -D warnings</automated>
  </verify>
  <done>Every hint printed by these commands can be copied and works. The Windows build has no unused import. Six commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Inbox rows that say what to do, and an event loop that rests (F3, F4, F10, F15, F16)</name>
  <files>src/inbox.rs, src/ui/screens/owner_block.rs, src/main_loop.rs, src/main.rs, docs/ARCHITECTURE.md</files>
  <behavior>
    - The idle workstream `img` prints as `workstream img`, `milestone done: start the next or close it` and its command, in the checklist line, the collapsed line and the TUI row. No row says `ph img/` or `1 check`, and the TUI row names the workstream once outside the command.
    - The collapsed row of an all-passed phase under a 25-cell alias holds the whole `/gsd-verify-work 24` and the phrase `all checks passed`. The uncollapsed line is unchanged.
    - A background action that `pump` holds when a key asks for the editor is applied before it returns. It is not applied when the key quits.
  </behavior>
  <action>
**F3.** In src/inbox.rs add the `Kind::WorkstreamIdle` arm to `detail` (`milestone done: start the next or close it`), and label the kind `workstream <name>` in `group_line_ext`, beside the handoff labels, and in `phase_cell`. In owner_block.rs `phase_text` gives the same label. `row_cells` puts `ws <name> ` in front of the phase text of every workstream group; leave that prefix empty for this kind, or the name shows twice. Escape the name as the neighboring arms do. Unit tests `an_idle_workstream_line_names_the_workstream` in src/inbox.rs and `an_idle_workstream_row_names_the_workstream_once` in owner_block.rs, on a group built like `workstream_idle_groups` in src/state_reader/owner_items/rules.rs builds it. Commit as `fix(inbox): name an idle workstream and say what it waits for`.

**F4.** In `collapsed_of_in` a `bookkeeping_only` group gets the phrase `all checks passed` instead of `detail(group)`, and its command goes into the command cell like that of any other group, so `fit_phrase` can no longer cut it. `detail` stays for the uncollapsed line and the TUI. The golden files hold only uncollapsed rows of this kind and must not change. Test `a_collapsed_all_passed_row_keeps_its_command` with the long alias from the behavior. Commit as `fix(inbox): show the whole finishing command of an all-passed phase`.

**F10.** In `the_worst_case_digest_stays_within_the_line_budget` compare with `DIGEST_MAX_LINES` and drop the `eprintln!`. If the digest turns out longer, fix `render_digest`, not the test. Commit as `test(inbox): hold the digest to its line budget`.

**F16.** In src/main_loop.rs move everything after the `select!` of `pump` into a function that takes the app, the sources, the message, action and tick that woke the loop, and the clock. Before its early return in the input loop, when the app is not quitting, apply the held action if there is one. Test it directly, without a race, as `a_held_action_is_applied_before_the_editor_opens`: `app.pending_editor` already set, one key in the input queue and a `note` as the held action; the note must be the status afterward. A second case with a key that quits must leave the note unapplied. Commit as `fix(tui): keep a background message that arrives with the editor key`.

**F15.** Set `REDRAW_INTERVAL` to one second. Its doc says that the 250 ms tick normally wakes the loop first and that the timer is the backstop for when no tick comes. Keep the arm. Correct the comment above `spawn_tick(250)` in main.rs and the sentence on the redraw timer in docs/ARCHITECTURE.md, which both say 16 ms. Commit as `perf(tui): stop waking an idle dashboard 60 times a second`.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- inbox:: owner_block:: main_loop:: >"$log" 2>&1 && rtk bypass grep -cE '(an_idle_workstream_line_names_the_workstream|an_idle_workstream_row_names_the_workstream_once|a_collapsed_all_passed_row_keeps_its_command|a_held_action_is_applied_before_the_editor_opens) ... ok' "$log"  # [HEAD=0 EXPECT==4 @f3e36f3e]</automated>
    <automated>test "$(rtk bypass grep -c 'count <= DIGEST_MAX_LINES' src/inbox.rs)" -eq 1  # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
    <automated>test "$(cat src/inbox.rs src/ui/screens/owner_block.rs | rtk bypass grep -c 'Kind::WorkstreamIdle')" -ge 4  # [HEAD=0 EXPECT>=4 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test inbox_cli --test owner_digest --test async_blocking_guard</automated>
    <automated>heavy rtk bypass cargo clippy --locked --lib --bins --tests -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>The new row tests and the held-action test pass, the golden files are unchanged, clippy and fmt are clean. Five commits.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| clipboard → TUI | Pasted text of unknown origin arrives where keys are commands |
| clipboard → token file | A pasted secret is stored and later used by every driver run |
| file system names → terminal | Folder names chosen by others are printed, some inside commands to copy |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261223-oae-01 | Tampering | paste into the TUI | high | mitigate | Task 1: bracketed paste; a paste is only ever text of the open field, and ignored without one |
| T-261223-oae-02 | Information disclosure | rest of a pasted token | medium | mitigate | Task 1: the input queue is flushed, so the rest cannot reach the shell prompt; no part is printed |
| T-261223-oae-03 | Denial of service | truncated token | medium | mitigate | Task 1: the unfinished line is read and the paste refused before anything is stored |
| T-261223-oae-04 | Spoofing | paths in `add`, `list`, `envelope scan` and the hints | medium | mitigate | Task 2: `render_for_terminal` for every path, `shell_word` inside commands |
| T-261223-oae-05 | Denial of service | log folder | low | mitigate | Task 2: at most 14 files; only names with the log's prefix are deleted |
| T-261223-oae-06 | Tampering | control characters inside a paste | low | mitigate | Task 1: dropped before the text reaches a field |
| T-261223-oae-SC | Tampering | cargo installs | low | accept | No package is added: one more feature of the locked rustix, Cargo.lock unchanged |
</threat_model>

<verification>
- The verify commands of the three tasks. A cargo command that timed out is not a pass.
- `git status` is clean, only files from the frontmatter changed, and Cargo.lock is unchanged.
- The full suite is the coordinator's.
</verification>

<success_criteria>
- Each finding is fixed, or skipped in the summary with the reason why it no longer applies.
- The summary quotes the failure of the F1 and F2 tests on the unchanged code.
- The summary names the limit that remains: a paste into the still empty phase-number field is ignored.
- docs/ARCHITECTURE.md, docs/CONFIGURATION.md and docs/GETTING-STARTED.md describe the new behavior.
</success_criteria>

<output>
Create `.planning/quick/261223-oae-fix-the-17-verified-review-findings-in-src-review-findings-s/261223-oae-SUMMARY.md` when done
</output>
