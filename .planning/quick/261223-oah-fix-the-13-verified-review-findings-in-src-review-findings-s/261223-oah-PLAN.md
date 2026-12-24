---
quick_id: 261223-oah
mode: quick-batch
phase: quick-261223-oah
plan: 01
type: execute
wave: 3
depends_on: ["261223-oab", "261223-oac"]
files_modified:
  - src/launcher/push/planted.rs
  - src/state_reader/git_ops.rs
  - src/multiplexer/tmux.rs
  - src/multiplexer/mod.rs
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
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1/F2: config, config.worktree, commondir and hooks of every git directory in the checkout (root, nested repositories, submodules, submodules of worktrees) are compared with the baseline, and a change parks `driver push`."
    - "F2: a run that was in flight during the upgrade keeps its older baseline: unchanged submodules are no finding, and content changes are still found."
    - "Related gap: a `.git` that appears during a run, or a project folder that becomes laid out as a repository itself, is a git-relevant finding, and the dashboard's git reads do not use the latter."
    - "F4/F9: a directory whose name is not UTF-8 is walked like any other, and a finding line shows no invisible or direction-changing characters."
    - "F3: focusing a session of another tmux session on the same server moves the user's terminal to it. No other terminal is ever moved."
    - "F13: a focus that did not happen is not reported as `Switched to`."
    - "F6: one refresh of the locations asks each multiplexer for its listing once, whatever the number of sessions."
    - "F7: a new tmux window opens in the project's directory for every directory name, and program arguments arrive as given."
    - "F5: a GUI terminal has no share in the TUI's terminal, survives its Ctrl-C and leaves no zombie."
    - "F8: a backlog number that two directories carry is refused with both names."
  artifacts:
    - path: src/launcher/push/planted.rs
      provides: "The walk over all git directories, the snapshot format 2 with readable format 1 baselines, collision-free keys"
      contains: "modules"
    - path: src/state_reader/git_ops.rs
      provides: "Host git reads that use a bare repository only when it is named explicitly"
      contains: "safe.bareRepository=explicit"
    - path: src/multiplexer/tmux.rs
      provides: "Focus by pane id with a client switch, one pane parser, new-window without format expansion"
      contains: "switch-client"
    - path: src/multiplexer/location.rs
      provides: "One memo per locate run"
    - path: src/multiplexer/gui.rs
      provides: "A detached and reaped GUI terminal"
      contains: "process_group"
  key_links:
    - from: src/launcher/push/planted.rs
      to: src/text.rs
      via: "Finding::render escapes the path and the config key with render_for_terminal"
    - from: src/multiplexer/mod.rs
      to: src/multiplexer/tmux.rs
      via: "FocusPlan carries the TUI's own environment to focus and focus_tty"
    - from: src/multiplexer/location.rs
      to: src/multiplexer/herdr.rs
      via: "the memo of one locate run is passed to locate_session and locate_tty"
    - from: src/multiplexer/gui.rs
      to: src/background.rs
      via: "spawn_detached waits for the terminal's exit"
---

<objective>
Fix the 13 verified review findings of review findings set 12 (3 Major, 5 Minor, 5 Nit), and one related gap in the planted-file guard.

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | the guard does not see a `commondir`; the root one is done by item 261223-oab, open are nested repositories and submodules | 1 |
| F2 | Major | submodule configs are not scanned; `Snapshot::VERSION` for the larger snapshot (the root `config.worktree` is done by 261223-oab) | 1 |
| F3 | Major | a tmux focus selects the window but never moves the user's terminal to that session | 2 |
| F4 | Minor | the walk for nested repositories skips directories whose names are not UTF-8 | 1 |
| F5 | Minor | the GUI terminal shares the TUI's stdio and process group and is never reaped | 3 |
| F6 | Minor | every location poll repeats the same listings and process scans per session | 3 |
| F7 | Minor | tmux expands formats in the project path, and an argument that ends in `;` splits the command | 3 |
| F8 | Minor | `backlog_spec` silently takes the first directory with the number | 3 |
| F9 | Nit | a finding line can print invisible and direction-changing characters | 1 |
| F10 | Nit | a comment in herdr.rs about time limits contradicts the code | 3 |
| F11 | Nit | hand-kept caller lists in mod.rs are stale | 3 |
| F12 | Nit | two copies of the pane search in tmux.rs | 2 |
| F13 | Nit | failed select calls are reported as success | 2 |

Purpose: the guard has to see every file that steers host git before it lets a push through, and focus, open and location have to do what they report.
Output: the fixes with tests, in small commits; two docs corrected. No version bump, tag, push or release.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/launcher/push/planted.rs
@src/multiplexer/mod.rs
@src/multiplexer/tmux.rs

<sibling_items>
- `261223-oab` lands first. In planted.rs it records the root `.git/commondir`, `.git/config.worktree` and `.git/objects/info/alternates`, gives them their own arm in `entry_change`, treats a root commondir as a finding in strict mode too, and reads the config of the directory it names. It moves `GIT_HARDENING` to git_ops.rs, adds `git_in_clone` in push.rs and the guard over host git calls in tests/spawn_seam_guard.rs. Do not repeat any of it; build on it.
- `261223-oac` lands second. It makes `git_read_command` in git_ops.rs the only place there that starts git and adds `-c log.showSignature=false` to it.
- `261223-oaj` runs in the same wave. It also edits src/oneoff/backlog.rs (the title), src/ui/screens/detail.rs and docs/CONFIGURATION.md, in other places than this plan. Keep the edits here small, so that the merge stays trivial.
- If a piece of 261223-oab or 261223-oac named here is missing in your worktree, stop and report it.
</sibling_items>

<planner_findings>
Checked at f3e36f3e: all 13 findings still apply, none is skipped. Measured with git 2.53 and tmux 3.7b in scratch folders.

Guard:
1. A submodule's git directory lies at `.git/modules/<name>/`, and `<name>` may contain slashes. Its own submodules lie at `<gitdir>/modules/`. Submodules of a linked worktree lie at `.git/worktrees/<n>/modules/<name>/`. A fresh `hooks` folder there holds only `*.sample` files.
2. git itself writes `core.worktree` with a relative path into every submodule config. `core.worktree` is on the list of keys to report, so without an exception every submodule would be a finding in strict mode.
3. A submodule's own linked worktrees have a legitimate `commondir` at `modules/<x>/worktrees/<n>/commondir`. A `commondir` directly in a submodule's git directory or in a nested `.git` is never legitimate.
4. `load_baseline` drops a baseline with another version, and the guard then works in strict mode. Strict mode compares no contents and flags every submodule's `.git` file, so a plain version bump would park runs in flight and check them less. Hence the readable older format in Task 1.
5. `rel_string` turns names into lossy text. `walk_nested_git` joins that text to the path again, which is why it skips such directories (F4). Two different names can also become the same key.
6. With a baseline, a `.git` that appears is already a finding, because `git_entries[".git"]` is recorded also when it is absent. No test pins that. A project folder that itself has the layout of a repository (HEAD, objects, refs) is not noticed. With `-c safe.bareRepository=explicit` git does not use such a folder; normal repositories, linked worktrees and an explicit `--git-dir` are not affected, and older git ignores the key.

tmux:
7. After `select-window` and `select-pane` an attached client stays on its own session. `switch-client -c <tty> -t <pane id>` moves it and selects the pane.
8. `display-message -p -t <pane> '#{client_tty}'` answers with some other session's client when the pane's session has none, so it cannot tell whose terminal to move. `list-clients -F` lists each client with its tty, its session id and its active pane id. The user's client is the one whose active pane is the pane the TUI runs in (`$TMUX_PANE`).
9. Session names may contain `:` and `.`, so a target built from names is ambiguous. Pane ids (`%<n>`) are not, and `select-window -t %<n>` works.
10. `new-window -c` expands formats in the path. Without `-c`, tmux uses the working directory of the calling client: ten names with formats, quotes, `;`, `#` and non-UTF-8 bytes all opened in the right directory. With `PWD` set to the path as spelled, a symlinked path stays as spelled. Escaping by doubling `#` is not reliable, because `#[` is treated differently.
11. Every argument that ends in `;` separates commands, not only the last one. A final `;` written as `\;` arrives as `;` in every position. Formats in program arguments are not expanded.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- `Snapshot::VERSION` becomes 2 and baselines of version 1 stay readable (planner finding 4). The review suggested a plain bump. 261223-oab left this decision to this plan.
- Submodules of linked worktrees are covered as well. `.sample` hooks are skipped outside the root `.git`, because git never runs them.
- A name that is not UTF-8 gets a key of its lossy text, a NUL and the hex of its bytes. A NUL cannot occur in a path, so keys stay unique and lead back to the path.
- A registered project whose own folder is a bare repository is no longer read by the dashboard; it shows git's reason instead.
- The user's tmux client is found by its active pane (planner finding 8). When it cannot be found, no client is moved. A target session that is attached somewhere else then counts as plain success.
- The tmux window gets its directory through the calling process instead of `-c` (planner finding 10).
- `FocusPlan` and the `MultiplexerBackend` trait are public in the library and change their signatures. Name this in the SUMMARY for the next release notes.
- The review's optional hint to also bind the new files read-only in the sandbox is not taken up.
</decisions>

<executor_constraints>
- Run unattended. Work in your own worktree with its default target folder.
- This repository is public. In code, comments, test names, commits and the SUMMARY, describe the guard findings factually and briefly: which files the guard covers. No walkthrough of how one could be used, no private paths or projects. Call the source "review findings".
- F1, F2, F3 and the related gap: write each test first, run it, see it fail, and put the failing assertion into the SUMMARY. The other tests: first where practical.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass. Only the targeted tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders and private tmux sockets only, never the user's real config, registered projects or running tmux and herdr servers. Never kill processes by pattern.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1, F2, F4, F9 and the related gap: the guard sees every git directory of the checkout</name>
  <files>src/launcher/push/planted.rs, src/state_reader/git_ops.rs, tests/launcher_push.rs, docs/DRIVER-SANDBOX.md</files>
  <precondition>planted.rs already records `.git/commondir` and `.git/config.worktree` (item 261223-oab is merged), and `git_read_command` in src/state_reader/git_ops.rs already carries `log.showSignature=false` (item 261223-oac is merged).</precondition>
  <behavior>
    tests/launcher_push.rs, the end-to-end path:
    - `push_refuses_a_changed_submodule_config`: a project with a submodule git directory and a baseline; its config changes; `driver push` parks and names the file. Built with the helpers there (`init_project`, `write_baseline`, `assert_planted_refusal`). Fails today.
    planted.rs, on the existing `fixture()`:
    - `the_files_of_a_submodule_git_dir_are_compared_with_the_baseline`: for `config`, `config.worktree`, `commondir` and a hook, each created, changed and removed; for a submodule name with a slash, one named `logs`, a submodule inside a submodule, and one below `.git/worktrees/<n>/modules`. Each is git-relevant, a changed config lists its keys, and unchanged files give nothing.
    - `strict_mode_scans_submodule_configs`: keys are listed without a baseline, `core.worktree` inside the checkout is not, `core.worktree` outside it is.
    - `a_commondir_in_a_nested_or_submodule_git_dir_is_a_finding_in_both_modes`, with the keys of the config in the directory it names; the one of a submodule's linked worktree is none in strict mode.
    - `the_nested_git_dir_files_are_compared_with_the_baseline`: `config.worktree`, `commondir` and a hook of a nested `.git`.
    - `an_older_baseline_is_still_compared`: a version 1 baseline of a checkout with a submodule. Unchanged: no finding. A root config changed: found. An exec key in the submodule config: found. A `commondir` in it: found.
    - `a_directory_name_that_is_not_utf8_is_walked` (Linux only, other systems refuse such names): a nested repository below it is found with a baseline and in strict mode, and two names with the same lossy text stay two entries.
    - `a_finding_line_shows_no_invisible_characters`: a path and a config key with a direction override and a zero-width character come out spelled as code points.
    - `a_git_entry_that_appears_during_a_run_is_a_finding`: baseline of a project without `.git`, then a `.git` directory, then a `.git` file. Passes today; it pins planner finding 6.
    - `a_project_folder_that_becomes_a_repository_is_a_finding`: HEAD, objects and refs directly in the project: git-relevant with a baseline and in strict mode, with the keys of its config. An ordinary project with only one or two of these names gives nothing. Fails today.
    git_ops.rs:
    - `a_project_folder_laid_out_as_a_repository_is_not_read`: `head_sha`, `log_subjects` and the log reader give nothing for it, and still work for a normal repository and for a linked worktree of a bare one. Fails today.
  </behavior>
  <action>
Three commits, in this order.

Commit 1, `fix(launcher)`: all git directories of the checkout. Add one helper that records the files of a git directory other than the root one: `config`, `config.worktree` and `commondir` into `git_entries` when present, and the direct, non-`.sample` files of `hooks` into `files`. Use it for each nested `.git` directory in `walk_nested_git`, and for submodules: walk from `.git/modules` and from each `.git/worktrees/<n>/modules`. A directory that holds a non-directory HEAD is a git directory: record it and go on only in its own `modules`. Any other directory: go on in all its real subdirectories, because a name can contain slashes. Never follow symlinks. Every entry counts against the existing budget, and running out sets `truncated` as elsewhere.
Let `config_paths` and `is_config_path` share one predicate: a `config` or `config.worktree` in any git directory of the checkout, `include:` keys excluded as today. In `entry_change` decide "file of a submodule's git directory" before the `.git/worktrees/` arm. There, every change, removal included, gives the generic finding, and a config that was not removed also goes to `trees`. The removal of a nested `.git` config stays unreported. In `strict_pointers` a `commondir` directly in a nested or submodule git directory is always a finding, and the block 261223-oab added for the config of the directory it names covers these too, in both modes. In the key scan, leave out `core.worktree` of a submodule config when it resolves inside the checkout; say in the comment that git writes it.
Raise `Snapshot::VERSION` to 2 and let `load_baseline` accept 1 and 2, nothing else. Against a version 1 baseline, a created path of a kind that version did not record (the submodule files, the additional files of a nested `.git`, the root config.worktree and alternates, the project folder's own layout) is not reported as created; its config is scanned for keys as in strict mode instead, and a commondir stays a finding. Put that list of kinds into one function with the reason from planner finding 4.
The project folder itself: when its root holds a non-directory HEAD and the directories objects and refs, record that under the key `.`. Created or present in strict mode gives a `NestedGit` finding for `.`, and its root config is scanned.

Commit 2, `fix(launcher)`: names and rendering. Encode keys in `rel_string` only, component by component, as the decisions say, and add the one function that turns a key back into a path below the project. Use it wherever a key is joined to the project today: the include and tree scans, the gitfile and commondir targets, the display. The walk works with the raw file name and uses the lossy text only to compare with the skip list. Rendering shows the lossy text without the hex part. An unreadable directory is still no truncation. `Finding::render` escapes the path and the config key with `crate::text::render_for_terminal`; delete the file's own text cleaner and move its test expectations over.

Commit 3, `fix(state-reader)`: add `-c safe.bareRepository=explicit` in `git_read_command` next to the signature flag, with a comment that says a project's git data is read only from its `.git`. Do not put it into `GIT_HARDENING`, whose length a push.rs test pins.

docs/DRIVER-SANDBOX.md goes with commit 1: in the "After every launch" paragraph name what is compared now: the config, config.worktree, commondir and hooks of the root, of nested repositories and of submodules, and a project folder that turns into a repository itself. The text on what remains uncovered for nested repositories stays as it is.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- launcher::push::planted state_reader::git_ops oneoff::recycle</automated>
    <automated>heavy cargo test --test launcher_push -- planted submodule strict</automated>
    <automated>heavy cargo test --test spawn_seam_guard</automated>
    <automated>test "$(rtk bypass grep -c 'sanitize(' src/launcher/push/planted.rs)" -eq 0 # [HEAD=3 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>The new tests pass; those for F1, F2 and the project folder were seen failing first. All existing guard tests are green with unchanged meaning. An untouched checkout with submodules, nested repositories and worktrees has no finding against its own baseline, of either version. Three commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F3, F12, F13: a tmux focus reaches the user's screen and reports what happened</name>
  <files>src/multiplexer/tmux.rs, src/multiplexer/mod.rs, src/multiplexer/herdr.rs, src/multiplexer/location.rs, src/multiplexer/fixtures.rs, tests/spawn_seam_guard.rs, docs/CONFIGURATION.md</files>
  <behavior>
    On the fixture `World`, in mod.rs or tmux.rs next to the existing focus tests:
    - `focus_moves_the_users_client_to_the_other_session`: same server, the TUI's pane is the active pane of a client on session A, the target is in session B: the calls contain `switch-client -c <tty> -t %<n>` for that client only. Fails today.
    - `the_reveal_moves_the_users_client_too`: the same through `focus_tty`.
    - `focus_never_moves_a_client_it_cannot_attribute`: another server, no `$TMUX_PANE`, a pane id no client shows, an empty client tty: no `switch-client`.
    - `focus_within_the_same_session_switches_no_client`.
    - `focus_of_a_session_no_terminal_shows_says_so`: target session unattached and no client to move: the outcome has a partial note, and the message shows it.
    - `a_failed_window_selection_is_a_failed_focus`: `select-window` exits non-zero: the message is the failure text and does not start with `FOCUS_OK_PREFIX`. Fails today.
    - `a_failed_pane_selection_or_client_switch_is_noted`: success with a partial note.
    - `a_note_of_the_reveal_reaches_the_message`: a partial note of `focus_tty` appears in the text of `reveal_client`. Fails today.
    - `one_client_listing_line_is_parsed_or_skipped`: a table for the listing parsers with session names that contain spaces, `:` and `.`, two clients on the same pane (the most recently active wins), and short lines.
    - the existing focus, reveal and location tests keep their meaning, with pane ids in the expected select calls.
  </behavior>
  <action>
Two commits: F12 with the new listing format as `refactor(multiplexer)`, then F3 and F13 as `fix(multiplexer)`.

Listing (F12): `list_panes` asks for pane tty, pane id, session id, whether the session is attached, and last the readable `session:window.pane`, which may contain spaces. One parser over a slice of ttys returns all of it for the first matching pane in listing order; the single-tty callers pass a slice of one. The location label keeps the readable target, every tmux command uses the pane id.

Viewer: add `TMUX_PANE` to `ENV_KEYS`. It is never taken over from a session's environment block, and a value that is not `%` with digits is ignored. `FocusPlan` gains `viewer`, the TUI's own environment without the overlay. `focus_with` and its variant with a process view take the plan, and the trait methods `focus` and `focus_tty` get the viewer as a parameter; adapt herdr, the fakes in mod.rs and location.rs, and the callers.

Focus (F3), shared by `focus` and `focus_tty`: find the pane; when the viewer has a pane and its socket equals the target's socket, run `list-clients` with activity, active pane id, session id and tty, and take the client whose active pane is the viewer's pane, the most recently active one on a tie, skipping an empty tty. `TMUX_PANE` is only compared and never becomes an argument. If that client is on another session, run `switch-client -c <tty> -t <pane id>`; then `select-window` and `select-pane` by pane id. If there is no such client and the target's session is attached nowhere, add the partial note that its tmux session is shown in no terminal, with the session name escaped as elsewhere. Correct the doc comments that promise less or more than this, among them the reason why no server-wide lookup through `display-message` is used (planner finding 8).

Reporting (F13): run select calls through the same helper as the listing, with the same limit. A `select-window` that fails or times out is a `MuxError::Failed` in the wording the listing uses. A failed `select-pane` or client switch is a partial note, with the reason in the log. `reveal_client` appends the partial note of the inner focus to its message instead of dropping it.

Fixtures: `World` builds the longer lines from the short `tty target` form the tests write today, with made-up pane ids and one session id per session name, and learns `list-clients`, `switch-client` and verbs that fail. Keep `LIST_PANES_ARGS` as the pin of the format.

In tests/spawn_seam_guard.rs the allowlist comment for tmux.rs names the tmux verbs: add the two new ones. In docs/CONFIGURATION.md extend the two places that describe `$TMUX`: `$TMUX_PANE` tells which terminal is the user's, and focus moves only that one. Update the tmux row of the table in mod.rs.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- multiplexer::</automated>
    <automated>heavy cargo test --test focus_entry_guard --test spawn_seam_guard</automated>
    <automated>test "$(rtk bypass grep -c 'fn find_pane_target' src/multiplexer/tmux.rs)" -eq 1 # [HEAD=2 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>With the TUI in one tmux session and a Claude session in another on the same server, focus issues the client switch for the user's terminal and for no other. A focus that failed says so. One pane parser is left. The F3 and F13 tests were seen failing first. Two commits.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F5 to F8, F10, F11: opening, locating and the backlog lookup</name>
  <files>src/multiplexer/location.rs, src/multiplexer/tmux.rs, src/multiplexer/herdr.rs, src/multiplexer/mod.rs, src/multiplexer/gui.rs, src/multiplexer/fixtures.rs, src/oneoff/backlog.rs, src/ui/screens/detail.rs</files>
  <behavior>
    - `one_locate_run_asks_each_multiplexer_once` (location.rs, on `World`): two sessions in herdr and one in tmux: exactly one `pane list` and one `list-panes` call, and the same locations as before. A second run asks again. Fails today.
    - `a_failed_listing_is_asked_once_per_run`: every session of that server gets the same reason.
    - `the_process_scan_runs_once_per_name_and_run`: on the memo itself, with a counter.
    - `a_new_window_gets_its_directory_from_the_calling_process` (tmux.rs, on the built command): the working directory and `PWD` are the path as given for names with `#`, `%` and a final `;`; no `-c` in the arguments; an element ending in `;` ends in `\;`, others are unchanged. Fails today.
    - `a_gui_terminal_is_detached_and_reaped` (gui.rs, Linux only): `sh -c` writes its three standard descriptors and its process group to a file in a temp folder: all three are the null device and the group is its own; after it exits, its `/proc` entry disappears within a bounded wait. Fails today.
    - `a_number_two_directories_carry_is_refused` (backlog.rs): `999.13-foo` and `999.13-bar`: the error names both. One directory still works, and an unknown number keeps its text. Fails today.
  </behavior>
  <action>
Five commits: F6, F7, F5 and F8 as `fix`, F10 with F11 as `docs`.

F6: add one memo type for a single `locate_sessions` run, with interior mutability, public because the trait names it. It keeps the output or the error of each read command by backend, socket and arguments (herdr's `pane process-info` included), and the process scan by process name. `locate_sessions_in` creates it and passes it through `locate_session`, `locate_tty` and the reveal targets to the listing helpers and the scan. `focus` and `focus_tty` create a fresh one per call, so a user action never acts on an old listing. Only reads go through it, never select, switch or open calls.

F7: a builder in tmux.rs makes the `new-window` command from the backend's program, without `-c`: the tmux process itself starts in the directory, with `PWD` set to the path as spelled. Every element of the program's arguments that ends in `;` gets that character written as `\;`, because tmux splits its command there. State the reason in the doc comment (planner findings 10 and 11). Change the ignored live test to use this builder against its private server, addressed through a `TMUX` value on the command, and run it once if tmux is installed. Correct what becomes wrong: the doc comments of `open` in tmux.rs, the table and the `ExecArgv` doc in mod.rs, and the comment in detail.rs that quotes the old command.

F5: `spawn_terminal` sets stdin, stdout and stderr to null and, on Unix, its own process group. The child goes to `crate::background::spawn_detached`, which waits for it and logs a non-zero exit. The returned error for a program that does not start stays as it is.

F8: `backlog_spec` collects all items with the number. More than one is an error that names the directories through `Untrusted::shown` and asks to rename one of them. Leave the title handling to item 261223-oaj.

F10: rewrite the comment above `CONNECT_TIMEOUT` in herdr.rs to what the code does: CLI calls are limited by `CLI_LIMIT`, and opens run off the UI thread. F11: in mod.rs delete the hand-kept lists and counts of callers in the module doc and on `launch` and `focus_message`, and point to tests/focus_entry_guard.rs, which enforces them.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- multiplexer:: oneoff::backlog</automated>
    <automated>heavy cargo test --test focus_entry_guard --test spawn_seam_guard --test ui_thread_blocking_guard --test async_blocking_guard</automated>
    <automated>test "$(rtk bypass grep -c 'five call sites' src/multiplexer/mod.rs)" -eq 0 # [HEAD=1 EXPECT==0 @f3e36f3e]</automated>
    <automated>test "$(rtk bypass grep -c 'no deadline at all' src/multiplexer/herdr.rs)" -eq 0 # [HEAD=1 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>The new tests pass; the live tmux test ran by hand or its reason for not running is in the SUMMARY. The guards accept the new spawn setup. No comment in src describes the old window command. Five commits.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| sandboxed agent → host git | the agent can write in the project folder; git on the host reads that folder after the run |
| file and directory names → terminal | names chosen in the project are shown in findings, notes and refusals |
| project path and arguments → tmux | tmux parses its command line itself |
| session environment → focus | another process's environment names the server that is asked |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oah-01 | E | `planted.rs`, submodule and nested git directories | high | mitigate | config, config.worktree, commondir and hooks of all of them are recorded and compared; a change parks the push (Task 1) |
| T-oah-02 | E | project folder laid out as a repository | high | mitigate | finding in both guard modes; host reads use `safe.bareRepository=explicit` (Task 1) |
| T-oah-03 | T | older baselines after an upgrade | medium | mitigate | version 1 stays readable, newly covered configs are scanned for keys, a commondir is always a finding (Task 1) |
| T-oah-04 | T | names that are not UTF-8 | medium | mitigate | walked with raw names, unique keys that lead back to the path (Task 1) |
| T-oah-05 | D | very many entries below `.git/modules` | low | mitigate | counted against the walk budget; running out is a truncation finding (Task 1) |
| T-oah-06 | S | finding lines and refusals | low | mitigate | `render_for_terminal` and `Untrusted::shown` for every name (Tasks 1 and 3) |
| T-oah-07 | T | tmux command line | medium | mitigate | the path is no tmux argument, a final `;` is escaped in every element (Task 3) |
| T-oah-08 | T | another user's or window's tmux client | low | mitigate | only the client that shows the TUI's own pane is moved; `$TMUX_PANE` is compared, never passed on, never taken from a session (Task 2) |
| T-oah-09 | D | GUI terminal and TUI share a terminal | low | mitigate | null stdio, own process group, reaped (Task 3) |
| T-oah-SC | T | package installs | high | accept | this plan installs no package and adds no dependency |
</threat_model>

<verification>
After the last task:
- `cargo fmt --check`
- `heavy cargo clippy --locked --all-targets -- -D warnings`
- `heavy cargo clippy --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings` (planted.rs does not build there; the multiplexer and git_ops.rs do)
- `git status --short` shows nothing of yours.
The coordinator runs the full suite.
</verification>

<success_criteria>
- Every row of the findings table is fixed with the test named for it, or has its reason in the SUMMARY.
- A change to any config, config.worktree, commondir or hook in a git directory of the checkout parks `driver push`; an untouched checkout never does.
- Focus moves the user's terminal to the session, or says why it did not.
- One location refresh makes one listing call per multiplexer server.
- The docs and doc comments touched by these changes describe the code as it is.
</success_criteria>

<output>
Create `.planning/quick/261223-oah-fix-the-13-verified-review-findings-in-src-review-findings-s/261223-oah-SUMMARY.md` when done: per finding the commit and test, the failing assertions of F1, F2, F3 and the related gap, the decisions above, and the changed public signatures.
</output>
