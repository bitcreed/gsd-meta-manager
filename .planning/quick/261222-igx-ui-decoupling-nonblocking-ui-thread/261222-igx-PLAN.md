---
quick_id: 261222-igx
mode: quick
phase: quick-261222-igx
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/watcher.rs
  - src/main_loop.rs
  - src/event.rs
  - src/input.rs
  - src/tui.rs
  - src/main.rs                          # run_tui_loop, input/tick/signal wiring in the TUI arm, init_tracing's default filter
  - src/action.rs
  - src/app.rs                           # update handlers only
  - src/lib.rs
  - src/background.rs                    # new
  - src/multiplexer/tmux.rs
  - src/multiplexer/herdr.rs
  - src/multiplexer/gui.rs
  - src/state_reader/queue_md.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/normal.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/enqueue.rs
  - src/ui/screens/queue_delete_confirm.rs
  - src/ui/screens/add_project.rs
  - src/ui/screens/create_project.rs
  - src/ui/screens/delete_confirm.rs
  - src/ui/screens/driver_confirm.rs
  - src/ui/screens/driver_steer.rs
  - src/ui/screens/driver_launch.rs
  - src/ui/screens/settle_popup.rs
  - src/ui/screens/settle_pending.rs
  - src/ui/screens/oneoff.rs
  - src/ui/screens/oneoff_viewer.rs
  - src/ui/screens/owner_actions.rs
  - src/ui/screens/owner_settle.rs
  - src/ui/screens/ack_confirm.rs
  - src/ui/screens/inbox.rs
  - tests/terminal_loss.rs               # new
  - tests/ui_thread_blocking_guard.rs    # new
  - tests/async_blocking_guard.rs        # only if a required file or the allowlist changes
  - tests/spawn_seam_guard.rs            # only if a spawn site moves file
  - Cargo.toml                           # rustix feature flags only
  - docs/ARCHITECTURE.md
  - docs/CONFIGURATION.md
  - docs/DEVELOPMENT.md
autonomous: true
requirements: [DECOUPLE-1, DECOUPLE-2, DECOUPLE-3, DECOUPLE-4, DECOUPLE-5, DECOUPLE-6, DECOUPLE-7]

estimate:
  tokens: 300000
  raw_tokens: 300000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - "Reading every file of a watched project makes no action; writing, creating, renaming or removing one does. An idle app re-parses an untouched project 0 times in 30 s (47 in the design's baseline), measured with one method before and after."
    - "`FileWatcher::watch` and `unwatch` return at once while the watch backend is blocked; watching a watched directory again never reaches the backend; no re-watch follows a re-parse."
    - "A key press is applied before any queued background action, and a backlog of background actions is drained in time-boxed batches with one redraw after each batch."
    - "A key or mouse event read from the terminal more than 750 ms before it reaches the app is dropped and one status line says how many were ignored. Ctrl-C always works. Text typed into a text field is kept, a stale Enter in it is not acted on."
    - "No code on the UI thread (update, key and mouse handlers, render) reads or writes files, runs a process, takes a lock another thread may hold across I/O, or waits on a channel, except the reasoned sites listed in SUMMARY.md and in the allowlist of tests/ui_thread_blocking_guard.rs."
    - "An update or draw that takes over 100 ms writes one warning with the action's or screen's name, and that warning is in the log file without setting RUST_LOG. It never contains what was typed."
    - "Closing the terminal ends the app with exit code 0 and no core dump, both when it gets SIGHUP and when it only sees I/O errors on the terminal."
    - "User-initiated writes (queue, registry, settings, opt-in) keep the order in which the user made them and are finished before the app exits."
  artifacts:
    - path: src/watcher.rs
      provides: "event-kind filter, watcher worker thread behind the unchanged new/watch/unwatch API"
      contains: "AccessMode::Write"
    - path: src/main_loop.rs
      provides: "pump with input first, time-boxed background batch, stall log"
      contains: "Instant"
    - path: src/input.rs
      provides: "timestamped input channel, staleness gate, terminal-loss detection"
      contains: "TerminalLost"
    - path: src/background.rs
      provides: "the one hand-off from the UI thread: read lane, ordered write lane, effect applied on the UI thread"
      contains: "spawn_blocking"
    - path: tests/ui_thread_blocking_guard.rs
      provides: "lexical guard that keeps blocking calls out of UI-thread code"
      contains: "ALLOWLIST"
    - path: tests/terminal_loss.rs
      provides: "the app on a pty whose other end goes away exits with 0"
      contains: "CARGO_BIN_EXE_gsd-meta-manager"
  key_links:
    - from: src/watcher.rs
      to: src/app.rs
      via: "`Action::FileChanged` only for real changes; the Planning arm no longer calls the watcher"
      pattern: "FileChanged"
    - from: src/input.rs
      to: src/main_loop.rs
      via: "own input channel, each event with the `Instant` taken right after the terminal read; `pump` applies the staleness gate before `App::update`"
      pattern: "InputMsg"
    - from: src/background.rs
      to: src/app.rs
      via: "`Action::BackgroundDone` carries the effect; `App::update` applies it and routes the returned `ScreenAction`"
      pattern: "BackgroundDone"
    - from: src/main.rs
      to: src/tui.rs
      via: "terminal loss leaves `run_tui_loop` as a normal end and skips every write to the dead terminal"
      pattern: "TerminalLost"
---

<objective>
Make the UI thread of gsd-meta-manager free of I/O. Implements the seven items of the design file's "Worker DECOUPLE" section: only real changes count, a watcher that never blocks its caller, an audited UI thread, input served first, no replay of keys after a stall, a stall log, and a clean end when the terminal goes away.

Purpose: v2.7.0 re-parsed one untouched project 47 times in 30 s, used 1.5 to 2 cores when idle, froze for up to half a minute, replayed the keys pressed meanwhile into other tabs, and aborted with a core dump when its terminal closed.

Output: small self-contained commits, one per design item (items 1 and 2 first, because the STARTUP branch may cherry-pick them), a guard test that keeps the result, updated docs, and a SUMMARY.md with the audit table and the before/after numbers.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
Required reading (absolute, read-only):
- /tmp/claude-1000/-home-blk-projects-oss-gsd-meta-manager/223f71ee-c7d9-488d-ad8f-3742af8e7c69/scratchpad/design.md (the "Worker DECOUPLE" section and the shared contract)

@.planning/STATE.md
@CLAUDE.md
@src/watcher.rs
@src/main_loop.rs
@src/event.rs
@src/input.rs
@src/tui.rs

## Ground rules for the whole plan

- Work only in this checkout (branch `quick/ui-decoupling`). Every path below is relative to its root and every command runs from its root. Never touch the main checkout or another worktree.
- **Ownership.** STARTUP (a parallel branch) owns the startup sequence in src/main.rs, `App::new`, `load_project_states`, `init_change_tracker`, `announce_gsd_install`, `schedule_reparse`, `schedule_owner_digest`, `parse_project_state`, a new loader module, and the rendering of rows that are not loaded. Do not edit them. If one line there is unavoidable, keep it to that line and list it in SUMMARY.md under "STARTUP-owned lines touched". Already known to be needed in the TUI arm of src/main.rs: the input reader, tick and signal wiring just before `run_tui_loop` and the code after it. Everything between `App::new` and the input reader stays as it is, including the blocking `detect_sessions()` call and the watch loop.
- `EventBus.tx` keeps its name and type (`UnboundedSender<Action>`), and `FileWatcher::new(tx)`, `watch(&mut self, &Path)` and `unwatch(&mut self, &Path)` keep their signatures: STARTUP builds on them.
- No user is available. Decide from the design and the code. The `[inferred]` decisions below are settled; mark any further one the same way in SUMMARY.md.
- Verify a cause in the code before relying on it. Line numbers below are those of commit 68a0485e.
- Machine load is high: prefix builds and tests with `nice`, use at most `-j 6`, and run anything that may exceed ten minutes in the background.
- An `rtk` hook filters command output, also behind a pipe. A check that depends on output writes it to a file first with `rtk bypass <cmd> > target/igx/<name>.txt 2>&1`, then greps the file with `rtk bypass grep`. Create `target/igx` first.
- Commits are path-scoped (`git commit -- <paths>`; `git add -- <path>` first for a new file), conventional, one per item as named in each task, and each ends with these two lines:
  - `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  - `Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd`
- No push, no merge, no version bump, no `cargo install`. No new crates (feature flags of crates already in the lock file are fine); remove a dependency that becomes unused. US spelling. Windows and macOS keep building: put platform code behind `cfg`, with no dead code left on the other platforms.
- Every commit builds without warnings and passes its targeted tests.

## Facts established during planning (read in the library sources)

- notify 8.2.2 sets its inotify mask itself, OPEN included, and `notify::Config` cannot change it. So the filter must be ours, before the fold. An open arrives as `EventKind::Access(AccessKind::Open(_))`, a close after writing as `Access(AccessKind::Close(AccessMode::Write))`, a permission or time change as `Modify(Metadata)`. A queue overflow arrives as an event without paths for which `need_rescan()` is true.
- notify's `watch()` sends a request to its single inotify thread and waits for the answer. That thread walks the tree and adds a watch per directory, and also handles all events. `App::update` calls it after every re-parse (src/app.rs 3077-3079), so every re-parse makes the UI thread wait for that thread. This is the proven mechanism behind the stalls. When the root itself is deleted notify drops the watch; when it is renamed a stale one stays.
- The debouncer callback runs on the debouncer's thread and ignores the event kind today, so the app's own reads count as changes, and each re-parse triggers the next.
- On a hung-up terminal crossterm 0.29's reader loops inside `poll`/`read` and never returns, so the input reader neither reports the loss nor can be suspended.
- Abort on terminal loss (to be reproduced): `ratatui::restore()` and `Drop for Terminal` report a failure with a print to stderr, ratatui's panic hook calls `restore()` too, and color_eyre's hook prints as well. With the terminal gone such a print panics, and a panic inside the panic hook aborts the process. `ratatui::init()` also adds one more hook per call.
- With RUST_LOG unset the log filter lets only errors through (`init_tracing`, src/main.rs 35-53), so a warning is invisible by default.
- tmux calls in src/multiplexer/tmux.rs (139, 158, 162, 270), the herdr CLI call (herdr.rs 524), the probes in gui.rs (74, 85) and `gsd-tools smart-entry` (src/state_reader/queue_md.rs 246) have no time limit. `src/bounded_output.rs` already has `stdout_within(command, budget)`.
- In the test tree `event_tx` is `None` for most `AppContext` fixtures. Literal constructions: normal.rs 1763, mod.rs 2920, driver_confirm.rs 403, delete_confirm.rs 251, detail.rs 24047, `from_config` in app.rs 1000; app.rs 7314 destructures every field.

## Decisions taken from the design and the code `[inferred]`

- **I-1 Rescan.** On an overflow every watched root is watched anew and reported as changed, because without the constant re-parsing a missed event would never be repaired.
- **I-2 Missing directories.** `watch` on a directory that does not exist is remembered; the worker checks for it about every 2 s, only while something is missing, watches it when it appears and reports it as changed. The same applies to a watched root that is deleted or renamed away. This replaces what the dropped re-watch did.
- **I-3 Staleness.** A key is stale when more than 750 ms pass between the terminal read and its turn in the app. Ctrl-C and resize are never dropped. In a text field plain characters (no Ctrl or Alt) and Backspace are kept; Enter, Esc, Tab, arrows and everything else are dropped. After a dropped key all further stale keys are dropped too, until a fresh one arrives, because they were meant for what the dropped key would have led to. A stale mouse event is always dropped.
- **I-4 Ticks.** Ticks go through their own channel with one slot, so a stall or an open editor leaves at most one tick, not hundreds of queued session polls.
- **I-5 Log default.** With RUST_LOG unset or empty the filter becomes `error,gsd_meta_manager=warn`; a set RUST_LOG behaves as before.
- **I-6 Exit code.** Losing the terminal is a normal end: exit code 0, one warning in the log.
- **I-7 Bounded exit.** After SIGHUP the process ends within 10 s even if the loop does not come back, because the app now replaces the signal's default action.
- **I-8 Two lanes.** Reads run in parallel on the blocking pool. User-initiated writes go through one FIFO thread, which is drained for at most 5 s when the app quits (a config save takes up to 3 s).
- **I-9 Late results.** An answer that would change the screen stack or open the editor is ignored when the stack changed since the request; its status message is still shown.
- **I-10 No handler or runtime.** Without `event_tx`, or outside a tokio runtime, a hand-off runs inline and returns its result directly. That is the unit-test path and keeps the existing tests valid.

## Audit inventory for DECOUPLE-3 (a start, not a ceiling)

Evidence: P = proven blocking by reading the code (no bound, or a bound of seconds), S = file I/O that is short on an idle disk and only suspected.

| ID | Site at 68a0485e | What the UI thread does there | Ev. | Target |
|----|------------------|-------------------------------|-----|--------|
| A1 | app.rs 3077-3079 | `is_dir` and watch after each re-parse | P | gone (DECOUPLE-2) |
| A2 | app.rs 2990 `evict_project` in FileChanged | canonicalize, 3 short mutexes | S | debouncer callback, before the send |
| A3 | app.rs 2713 `reload_config_if_changed` | stat every 5 s; read, parse, adopt on change | P | read lane, one in flight |
| A4 | app.rs 2768, 3184 `auto_register_new_sessions` | canonicalize every project and session, maybe git, registry lock and write | P | write lane; stays callable from src/main.rs |
| A5 | app.rs 3199-3290 CreateProjectResult | registry write, adopt, `is_dir`, a poll loop | P | write lane; the poll goes away with I-2 |
| A6 | mod.rs 2280 `track_project`, 2336 `adopt_config` | `is_dir`, watch, one full `parse_project_state` (0.1-0.9 s) per new project | P | states are parsed in the job and handed to `adopt_config`, which does no I/O |
| A7 | app.rs 881, 898 `refresh_after_editor`; mod.rs 1279, 1292 | reads the edited file | S | read lane |
| A8 | app.rs 3181 session poll | already in the background, but a second poll can start before the first ends | S | one in flight |
| K1 | normal.rs 889, detail.rs 6441 `focus_message` | tmux without a time limit, herdr 2 s + 5 s, /proc walks | P | read lane, one in flight, each child bounded |
| K2 | detail.rs 5993-5999, 6473-6478 | launch plan probes (`which`, `xdg-terminal-exec`) and the launch | P | read lane, one in flight, children bounded |
| K3 | detail.rs 4596, 4639-4653, 4679-4681 in `switch_to_sub_view` | backlog scan, config.json and defaults, docs listing | S | read lane, "Loading" in the tab |
| K4 | detail.rs 4739 `queue_mutate_and_save` (5840, 6577, 6599, 7157), enqueue.rs 42-55, queue_delete_confirm.rs 48-60 | QUEUE.md read and write, then a full `parse_project_state` | P | write lane |
| K5 | detail.rs 5088, 6207, 6216, 6234, 6250, 5893, 6077, 6108 | docs, backlog and archive listing and reading | S | read lane |
| K6 | detail.rs 15942 `persist_active_config` (6134, 6183, 6355, 7932, 7940) | `gsd-tools config-set` children for up to 3 s; global scope waits for the installer's lock | P | write lane, "Saving" |
| K7 | detail.rs 6389-6403, 6533, 7137, 7020, 7207, 2150-2215 | config reload, `.planning` check, targets for the editor | S | read lane, the answer opens the editor |
| K8 | enqueue.rs 69, detail.rs 7242 `suggest_next_commands` | `gsd-tools smart-entry` without a time limit | P | read lane, child bounded |
| K9 | add_project.rs 181-215, delete_confirm.rs 159, driver_confirm.rs 306 | canonicalize, registry lock, write, adopt | P | write lane |
| K10 | create_project.rs 186, 201 | directory listing for Tab, path checks on Enter | S | read lane |
| K11 | owner_actions.rs (`launch_run_real`, `read_for_view`, `open_target`, `open_at`, `clipboard_probes`, `ack_request`, `ack_recheck`), ack_confirm.rs 83, inbox.rs 1929-2224, detail.rs 2407, 2617-2698 | focus or launch, file read up to 1 MiB, PATH lookups, pointer file | P for focus and launch, else S | read lane |
| K12 | owner_settle.rs 807-949 (`resolve_draft`, `backlog_for`, `launch_settle_real`), settle_popup.rs 168, 566, settle_pending.rs 223, 336 | pointer file, directory listing, launch, canonicalize and stat, also from `on_refresh` | P for the launch, else S | read lane |
| H1 | driver, launcher, one-off, clipboard tool, acknowledge, git log, archive, session, marker and agents scans | only start background work | - | harmless, state why |
| H2 | terminal writes (draw, mouse capture, OSC 52), the editor's wait, reader suspend, NO_COLOR and `experimental` env reads | - | - | inherent or harmless, state why |
| H3 | driver_run.rs 1883 `metadata`, preferences.rs, everything in src/ui render paths | believed background, test-only, or in memory | - | confirm each |

## Measurement method (identical for "before" and "after")

- Scratch root `S=/tmp/claude-1000/-home-blk-projects-oss-gsd-meta-manager/223f71ee-c7d9-488d-ad8f-3742af8e7c69/scratchpad`; everything this run writes goes under `$S/igx`. `$S/loop/proj` is an existing private project copy (3 MB, with .git and .planning).
- Fixtures: `$S/igx/one` with one private copy (alias `loopy`) and `$S/igx/ten` with ten private copies, each with its own config.json in the format of `$S/loop/config.json`. Use fresh fixture and data directories for each binary.
- Isolation: run the binary inside `bwrap --ro-bind / / --dev-bind /dev /dev --bind $S $S --unshare-pid --proc /proc` (tested here, strace works inside). The user's files are then read-only and his real Claude sessions are invisible, so they cannot register themselves. Set XDG_DATA_HOME, XDG_CONFIG_HOME, XDG_STATE_HOME and XDG_CACHE_HOME to directories below `$S/igx`, unset every `HERDR_*` variable and RUST_LOG, and pass `--config`.
- Terminal: a private server, `tmux -L igx-<name>`, fixed size 200x50. End it with `tmux -L igx-<name> kill-server`. Address processes only as descendants of that pane's pid; never select by program name.
- Re-parses: put a `git` wrapper script first in PATH that appends a timestamp and its arguments to a log and then runs /usr/bin/git. One parse runs exactly one `git -C <project> log -1 --format=%cI`. Wait until the first screen is complete plus 20 s, then count such lines for `loopy` over 30 s without touching anything. Do it three times, report all three.
- Idle CPU: utime + stime from `/proc/<pid>/stat` of the app process at the start and end of a quiet 30 s, for both fixtures, without strace, and the children's time (cutime + cstime) next to it. Report percent of one core and the load average.
- Watch calls: one separate run per binary under `strace -f -e trace=inotify_add_watch`, count over 30 s.
- Terminal loss, core dumps off with `ulimit -c 0`, the pane running `sh -c 'trap "" HUP; <bwrap and app>; echo $? > <file>'` so that the exit status survives (bwrap passes it on): (a) I/O error path: kill the pane; (b) signal path: send SIGHUP to this run's own app process; (c) without the shell around it: kill the pane and check that no process survives. Record exit status and stderr. Case (a) is the one expected to abort (134) today; case (b) ends with 129 today, by the signal's default action.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Baseline, then only real changes reach the UI and the watcher never blocks it (DECOUPLE-1, DECOUPLE-2)</name>
  <precondition>`git diff --quiet 68a0485e -- src tests Cargo.toml Cargo.lock` succeeds: the tree is still the unchanged v2.7.0 code, so the "before" binary is honest.</precondition>
  <files>src/watcher.rs, src/app.rs, src/ui/screens/mod.rs</files>
  <read_first>
    - src/watcher.rs (all; the existing fold tests stay as they are)
    - src/app.rs 2975-3090 (FileChanged) and src/ui/screens/mod.rs 2276-2320 (`track_project`, `forget_project`)
    - src/main.rs 565-582 (how startup uses the watcher; do not edit)
  </read_first>
  <behavior>
    - `reading_a_watched_tree_sends_nothing` (Linux, real watcher): list every directory and read every file of a nested `.planning` tree, no action within 1 s; then write one file in the same test and get `FileChanged`, which proves that the watcher was alive.
    - `creating_renaming_and_removing_a_file_each_send_a_change` (Linux, real watcher).
    - `only_open_read_and_close_without_write_are_ignored`: table test over event kinds.
    - `an_overflow_reports_every_watched_root`.
    - `watch_returns_while_the_backend_is_blocked`: a fake backend held at a gate; both calls return, the work arrives after the gate opens.
    - `watching_a_watched_directory_again_reaches_the_backend_once`.
    - `a_directory_that_appears_later_is_watched_and_reported` and `a_recreated_directory_is_watched_again`.
    - `dropping_the_handle_ends_the_worker`.
  </behavior>
  <action>
    First, before any code change: build the release binary of the unchanged tree with `nice cargo build --release --locked -j 6`, copy it to `$S/igx/before/`, and take all "before" numbers of the measurement method, all terminal-loss cases included. Write them with the exact commands to `$S/igx/notes.md` for the SUMMARY; put the measuring steps in a script there so that "after" runs the same thing. If the re-parse count is not far above zero, find out why before going on: the cause must be reproduced, not assumed. If re-parses remain after commit 2, something writes into the project: find the writer.

    Commit 1, DECOUPLE-1, `fix(watcher): ignore events that change nothing`. Add a pure function in src/watcher.rs that decides by event kind: every access event is ignored except a close after writing; create, modify (metadata included), rename, remove, any and other count. Apply it in the debouncer callback before the paths are folded, leaving the fold itself unchanged. When an event asks for a rescan, send one `FileChanged` per watched root, as in I-1 (the callback needs a shared list of roots). Write the tests first and see the reading test fail on the old code.

    Commit 2, DECOUPLE-2, `fix(watcher): move watching to its own thread`. `FileWatcher` becomes a handle with a std mpsc sender; a named std thread owns the debouncer and does every watch and unwatch. Create the debouncer in `new` so that a failure still surfaces there. Put a small private trait between the worker and the debouncer so that tests can use a fake backend. `watch` and `unwatch` only send a request and return `Ok`; a failing watch is logged by the worker with its path. The worker keeps the set of watched directories (a second watch is a no-op) and the set of wanted but missing ones as in I-2. An event on a root itself that removes or renames it goes from the callback to the worker, which unwatches the stale root and treats it as missing. On a rescan the worker watches every root anew. The callback holds a sender too, so the channel never closes by itself: dropping the handle must send an explicit stop, and `Drop` must not wait for the thread. A directory found later is reported as a `FileChanged` whose `changed_path` is the planning directory; check that `classify_change` puts it in the Planning class.

    In the same commit remove the block in the Planning arm of `FileChanged` that watches the project again after scheduling its re-parse, and in `track_project` drop the directory check around the watch call, since the worker handles a missing directory. Do not touch the watch loop in src/main.rs; note in SUMMARY.md for STARTUP that its directory check is no longer needed and that dropping it would let a `.planning` created later be picked up.

    Both commits must build and pass without anything else from this plan. Record their hashes in SUMMARY.md as the two that STARTUP may cherry-pick.
  </action>
  <verify>
    <automated>mkdir -p target/igx && rtk bypass nice cargo test -j 6 --locked --lib watcher:: > target/igx/t1.txt 2>&1 && rtk bypass grep -cE '^test watcher::.*(reading_a_watched_tree_sends_nothing|watch_returns_while_the_backend_is_blocked|watching_a_watched_directory_again_reaches_the_backend_once|a_recreated_directory_is_watched_again) \.\.\. ok' target/igx/t1.txt  # [HEAD=0 EXPECT==4]</automated>
    <automated>test "$(rtk bypass grep -cF 'planning_dir_check' src/app.rs)" = 0  # [HEAD=3 EXPECT==0]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib app:: > target/igx/t1-app.txt 2>&1 && rtk bypass nice cargo clippy -j 6 --locked --all-targets -- -D warnings > target/igx/t1-clippy.txt 2>&1</automated>
    End to end, run by the executor: the measuring script with a release build of this state counts 0 re-parses of the untouched project in 30 s, and a line appended to its STATE.md gives a re-parse and an updated screen.
  </verify>
  <done>"Before" numbers are recorded from the unchanged tree. Two commits, each self-contained. An untouched project is no longer re-parsed, a changed one still is, and the UI thread no longer waits for the watch thread.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Main loop: input first, no replay, stall log, clean end (DECOUPLE-4, -5, -6, -7)</name>
  <files>src/input.rs, src/event.rs, src/main_loop.rs, src/action.rs, src/tui.rs, src/main.rs, src/app.rs, src/ui/screens/mod.rs, src/ui/screens/normal.rs, src/ui/screens/detail.rs, src/ui/screens/enqueue.rs, src/ui/screens/add_project.rs, src/ui/screens/create_project.rs, src/ui/screens/driver_steer.rs, src/ui/screens/driver_launch.rs, src/ui/screens/settle_popup.rs, src/ui/screens/oneoff.rs, src/ui/screens/oneoff_viewer.rs, tests/terminal_loss.rs, Cargo.toml</files>
  <read_first>
    - src/main_loop.rs, src/input.rs, src/event.rs, src/tui.rs (all)
    - src/main.rs 35-53 and 605-770
    - src/ui/screens/mod.rs 300-360 (`Screen`, `ScreenAction`)
    - tests/async_blocking_guard.rs 60-240 (src/main.rs and src/main_loop.rs are required files there)
  </read_first>
  <behavior>
    - main_loop: `input_is_applied_before_a_background_backlog`; `a_background_backlog_is_drained_in_time_boxed_batches` (many actions, injected clock, one redraw per batch, a key that arrives in between goes first); `a_background_action_is_applied_even_under_constant_input`; `ticks_do_not_pile_up`; `a_slow_update_is_reported_with_its_action_name`; the three existing tests keep their meaning.
    - input: `a_stale_command_key_is_dropped_and_counted`; `a_fresh_key_is_applied`; `ctrl_c_is_applied_at_any_age`; `stale_text_is_kept_in_a_text_field`; `a_stale_enter_in_a_text_field_is_dropped_and_ends_the_burst`; `a_stale_mouse_event_is_dropped`; `a_resize_is_never_dropped`; `the_count_is_shown_once_per_burst`; `a_read_error_reports_the_lost_terminal`; `a_hang_up_is_seen_as_a_lost_terminal` (unix, a socket pair or pipe whose other end is closed).
    - screens: `every_text_entry_screen_says_so` and `screens_without_a_text_field_do_not`, covering each site named in the action.
    - action: `the_name_of_a_key_action_does_not_contain_the_key`.
    - tests/terminal_loss.rs (Linux): the real binary on a pty with scratch XDG directories and config; wait for the first frame while draining the master, close the master, exit code 0 within 60 s. It fails on the old code.
  </behavior>
  <action>
    Commit 3, DECOUPLE-4, `feat(input): serve input before background work`. Give input its own unbounded channel in `EventBus` with a message type `InputMsg`: an event holding the `Instant` taken right after the read and the mapped action, or a lost terminal with its reason. `InputReader` sends only there. Ticks move to a channel with one slot and `try_send`, with the interval's missed ticks skipped (I-4). `pump` waits biased on input, background, tick and the redraw timer. When it wakes it applies queued input inside a time box, stopping early when the app wants to quit or open the editor, then background actions inside a time box of about 8 ms, leaving as soon as input is waiting, but always at least one background action per turn so that neither side starves. The caller draws once afterwards. Pass the clock as a parameter so tests control it. `run_tui_loop` and the TUI arm of src/main.rs change only where the channels are handed over.

    Commit 4, DECOUPLE-5, `feat(input): drop keys that waited out a stall`. Put the rules of I-3 in a small gate type in src/input.rs that gets age, action and whether the top screen captures text, and answers keep or drop; its state (dropping a burst, count) survives between `pump` calls. The limit is one named constant. When a burst ends (a fresh event arrives, or the queue is empty) set one status line such as "Ignored 4 inputs from while the app was busy", with a correct singular. Add `captures_text(&self, &AppContext) -> bool` to the `Screen` trait, false by default, and implement it for: AddProjectScreen in both phases; CreateProjectScreen in the name and path phases but not in the confirmation; EnqueueScreen; NormalScreen while searching; AnswerScreen; LaunchFormScreen while its inline buffer is open; SlugInputScreen; SettleReasonScreen; the one-off viewer's composer; OneoffScreen; DetailScreen while the defaults filter is typed or a text value is edited, not for a dropdown. Search for further text fields yourself. `App` offers one accessor for the top screen's answer. A confirmation dialog never captures text, so a stale `y` is dropped.

    Commit 5, DECOUPLE-6, `feat(log): report slow updates and draws`. `Action::name` returns a static name through an exhaustive match, no wildcard, so that a new variant must get one. Measure each `App::update` in `pump` and each draw in `run_tui_loop`; above 100 ms (a named constant) write one warning with the name (a draw names the top screen) and the milliseconds. Never log a key, text, path or alias. Set the default filter as in I-5 in `init_tracing`. Then run the app and look at the log: a warning that now repeats in normal use, formerly hidden, is to be fixed or lowered to debug.

    Commit 6, DECOUPLE-7, `fix(tui): end cleanly when the terminal goes away`. Detect the loss in three ways. (1) A tokio SIGHUP listener (unix) sends the lost-terminal message and starts the 10 s limit of I-7. (2) The reader, on unix when stdin is a terminal, checks stdin with rustix's poll before every call into crossterm: first without waiting, where a hang-up or error is a loss; then crossterm's own poll without waiting for already buffered events; then rustix's poll with the current 50 ms timeout, again checking for a loss; then crossterm's poll without waiting again. An interrupted poll is not a loss, and resize events must keep arriving promptly. With stdin not a terminal, and on Windows, keep the present path. A read error or a panic in the reader sends the message too. Give `suspend` an upper bound so that a stuck reader cannot block the loop. This needs rustix's `event` feature, and `pty` for the test (dev-dependency), but no new crate; check that Cargo.lock gains no package. (3) A draw or terminal write error followed by a failing restore counts as a loss.

    In src/tui.rs replace the two ratatui convenience calls that print or panic on failure with our own setup (raw mode, alternate screen, `Terminal::new`), which returns an `io::Result`, and the fallible restore, whose error is logged. Install exactly one panic hook, once: it restores the terminal fallibly and calls the previous hook only if a one-byte fallible write to stderr works, so it can never panic itself. When the terminal is lost `run_tui_loop` ends normally, nothing more is written to the terminal, the `Terminal` value is forgotten so that its `Drop` prints nothing, one warning goes to the log, and `main` returns success. A `Handoff::reclaim_terminal` that fails after the editor is a loss as well. An ordinary panic with a live terminal must still restore the screen and show the report: check this by hand once with a temporary panic that is not committed.
  </action>
  <verify>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib -- main_loop:: input:: > target/igx/t2-loop.txt 2>&1 && rtk bypass grep -cE '^test .*(input_is_applied_before_a_background_backlog|ticks_do_not_pile_up|ctrl_c_is_applied_at_any_age|a_stale_enter_in_a_text_field_is_dropped_and_ends_the_burst|a_read_error_reports_the_lost_terminal) \.\.\. ok' target/igx/t2-loop.txt  # [HEAD=0 EXPECT==5]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib text_entry > target/igx/t2-text.txt 2>&1 && rtk bypass grep -cE 'every_text_entry_screen_says_so \.\.\. ok' target/igx/t2-text.txt  # [HEAD=0 EXPECT==1]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --test terminal_loss --test async_blocking_guard --test spawn_seam_guard > target/igx/t2-int.txt 2>&1</automated>
    <automated>for t in x86_64-pc-windows-gnu aarch64-apple-darwin; do rtk bypass nice cargo clippy -j 6 --locked --target $t --all-targets -- -D warnings > target/igx/t2-$t.txt 2>&1 || exit 1; done; rtk bypass nice cargo clippy -j 6 --locked --all-targets -- -D warnings > target/igx/t2-clippy.txt 2>&1</automated>
    End to end, run by the executor in the isolated private tmux: every terminal-loss case ends with exit code 0, no core dump and no surviving process. For the replay, stall the app with a temporary, uncommitted sleep of a few seconds in one update (stopping the whole process would stop the reader too, and the keys would then count as fresh), send `j` five times and Enter during it, and see one status line and no movement.
  </verify>
  <done>Four commits. Keys are served first, stale ones are dropped by the rules of I-3 and reported once, a slow update or draw is named in the log by default, and closing the terminal ends the app with 0.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Audit everything the UI thread runs, move the I/O off it, prove it (DECOUPLE-3)</name>
  <files>src/background.rs, src/lib.rs, src/action.rs, src/app.rs, src/main.rs, src/watcher.rs, src/multiplexer/tmux.rs, src/multiplexer/herdr.rs, src/multiplexer/gui.rs, src/state_reader/queue_md.rs, src/ui/screens/mod.rs, src/ui/screens/normal.rs, src/ui/screens/detail.rs, src/ui/screens/enqueue.rs, src/ui/screens/queue_delete_confirm.rs, src/ui/screens/add_project.rs, src/ui/screens/create_project.rs, src/ui/screens/delete_confirm.rs, src/ui/screens/driver_confirm.rs, src/ui/screens/owner_actions.rs, src/ui/screens/owner_settle.rs, src/ui/screens/ack_confirm.rs, src/ui/screens/settle_popup.rs, src/ui/screens/settle_pending.rs, src/ui/screens/inbox.rs, tests/ui_thread_blocking_guard.rs, docs/ARCHITECTURE.md, docs/CONFIGURATION.md, docs/DEVELOPMENT.md</files>
  <read_first>
    - the audit inventory above; for each row the named lines and their tests, right before changing them (the large files only by line range)
    - tests/async_blocking_guard.rs (the scanner to reuse as a model)
    - src/bounded_output.rs
  </read_first>
  <behavior>
    - background: `without_an_event_channel_the_work_runs_inline`; `with_a_channel_the_caller_returns_before_the_work_runs` (gated job, real runtime); `writes_run_in_the_order_they_were_made`; `a_second_job_of_a_kind_that_is_in_flight_is_refused`; `a_panicking_job_still_answers_and_clears_its_flag`; `a_late_answer_does_not_open_a_screen_over_another_one`; `quitting_waits_for_pending_writes_up_to_the_limit`.
    - registry: adopting a config with states does no parse on the caller; an alias removed while its state was being parsed is not brought back; the present auto-registration and reload tests still hold.
    - queue: two quick removals remove the two rows the user saw; a file that changed on disk in between is not edited blindly.
    - settings: "Saving" is shown at once, the outcome text stays what it is today, and an answer for another project or tab does not change the visible one.
    - tabs: switching away before the answer arrives leaves the new tab alone, and the answer still fills its own cache.
    - guard: `no_blocking_call_runs_on_the_ui_thread`, `no_allowlist_entry_is_stale`, `the_scanner_reports_a_planted_call_and_spares_a_handed_off_one`.
  </behavior>
  <action>
    Work row by row and commit after each group, so that the branch is always in a finished state. Keep the running audit list in `$S/igx/notes.md`.

    Commit 7, `feat(ui): one way to hand work off the UI thread`. New module src/background.rs with a `Background` value held as one new field of `AppContext` (update the literal constructions and the destructuring listed in the context). Two methods on `AppContext` take a static job name and a closure that does the I/O and returns an effect, a boxed `FnOnce(&mut AppContext) -> ScreenAction + Send`: one for reads on `spawn_blocking`, one for writes on a single named FIFO thread (I-8). The effect travels in a new variant `Action::BackgroundDone` inside a shared take-once cell, so `Action` stays `Clone` and `Debug` (its Debug shows only the job name). `App::update` applies the effect and passes the returned `ScreenAction` on, subject to I-9: `App` counts every change of the screen stack and the request remembers the count. Without an event channel or runtime it runs inline and returns the result (I-10). Move row A7 in the same commit, so that the module has its first user. A name can be marked as one-at-a-time; a further request then answers with a status such as "Still opening". A panic in a job gives an effect with an error status. At quit src/main.rs drains the write lane after the terminal is restored, at most 5 s, also after a terminal loss.

    Commit 8, `refactor(registry): keep registry work off the UI thread`: rows A2 to A6, A8 and K9. Read, lock, write, canonicalize and parse in the job; the job returns the config plus the parsed states of the projects new to the caller, and `adopt_config` takes both and does no I/O. If an added alias has no state, because the registry changed meanwhile, send a `FileChanged` for it so the normal path parses it. `auto_register_new_sessions` keeps its name and signature and now returns at once; confirm that the launch target opened later in the TUI arm does not depend on it. AddProject and the dialogs show what they wait for, ignore a second Enter meanwhile, and keep today's messages. Drop the poll loop in the CreateProjectResult handler, since I-2 covers it.

    Commit 9, `refactor(ui): focus and launch off the UI thread`: rows K1, K2, K8, and the focus and launch parts of K11 and K12, all one-at-a-time. Give every tmux, herdr CLI, terminal probe and `smart-entry` child a time limit through `bounded_output::stdout_within` or its variants (named constants, a few seconds), because a hung child would now hold up the exit of the runtime instead of the screen. A child that opens the terminal window itself must not be killed by the limit. The enqueue screen opens at once with an empty field, and a suggestion that arrives is filled in only while that screen is still on top and its field is still empty.

    Commit 10, `refactor(ui): queue and settings writes off the UI thread`: rows K4 and K6. A queue edit changes the list on screen at once and names its row by index and command text; the job edits the file only if that command is still there, otherwise it says that the queue changed on disk and shows the file's content. No full parse follows; the watcher brings the re-parse. Settings show "Saving" and take over the reloaded config from the answer. Project settings still change only through gsd-tools, and only `.planning/meta-manager/` is written directly.

    Commit 11, `refactor(ui): file views off the UI thread`: rows K3, K5, K7, K10 and what is left of K11 and K12. Each answer carries what it belongs to (alias, tab, directory, file, selected item) and is dropped if that is no longer shown; a cache keyed by project may still be filled. Show "Loading" where a pane would otherwise be empty or show the previous file. Path containment checks and size limits stay in the same job as the read. The recheck before an acknowledge or settle stays a condition for the action: the job does recheck and action in one go.

    Audit the rest: everything reachable from `App::update`, `handle_key`, `handle_mouse`, `on_refresh` and every render function, not only the rows above. Look for `std::fs`, path probes (`exists`, `is_file`, `is_dir`, `metadata`, `canonicalize`, `read_dir`), process calls, `lock()`, blocking receives, sleeps, sockets, and helpers that contain them. Each site is moved or gets a reason why it is harmless. STARTUP-owned functions are only listed.

    Commit 12, `test: guard the UI thread against blocking calls`: tests/ui_thread_blocking_guard.rs, modeled on tests/async_blocking_guard.rs. It scans the production code of src/ui and src/app.rs for those calls and for the known blocking helpers, spares code inside a hand-off, and has an allowlist with one reason per entry. Entries for STARTUP-owned functions are exempt from the staleness check, so that STARTUP's merge does not break it. A floor on the number of scanned lines keeps it from passing on nothing.

    Commit 13, `docs: describe the non-blocking UI thread`: docs/ARCHITECTURE.md (event loop, input channel, staleness, watcher thread, background lanes, terminal loss), docs/CONFIGURATION.md and docs/DEVELOPMENT.md (default log filter, stall warnings, the guard test).

    Then measure "after" with the same script and fixtures, run the full suite once, and write SUMMARY.md. If a test fails, check it against 68a0485e before calling it old, and fix what this plan broke.
  </action>
  <verify>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib background:: > target/igx/t3-bg.txt 2>&1 && rtk bypass grep -cE '^test background::.*(writes_run_in_the_order_they_were_made|a_panicking_job_still_answers_and_clears_its_flag|quitting_waits_for_pending_writes_up_to_the_limit) \.\.\. ok' target/igx/t3-bg.txt  # [HEAD=0 EXPECT==3]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib -- app:: ui:: > target/igx/t3-ui.txt 2>&1  # after each of commits 7 to 11</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard --test focus_entry_guard > target/igx/t3-guards.txt 2>&1</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --no-fail-fast > target/igx/full.txt 2>&1 && test "$(rtk bypass grep -cE '^test result: FAILED|^error' target/igx/full.txt)" = 0</automated>
    <automated>rtk bypass nice cargo clippy -j 6 --locked --all-targets -- -D warnings > target/igx/t3-clippy.txt 2>&1 && for t in x86_64-pc-windows-gnu aarch64-apple-darwin x86_64-apple-darwin; do rtk bypass nice cargo clippy -j 6 --locked --target $t --all-targets -- -D warnings > target/igx/t3-$t.txt 2>&1 || exit 1; done</automated>
    End to end, run by the executor: the measuring script with the final release build shows 0 re-parses of the untouched project in each of three 30 s windows, 0 inotify_add_watch calls in 30 s, idle CPU for both fixtures below the "before" value, and no stall warning while idle. Then open every tab once, edit and undo a queue row, change and reset a setting, and add and remove a project, all in the fixture, and check the screen each time.
  </verify>
  <done>Every row of the inventory and every further site found is moved or justified; the guard test holds the result; full suite, clippy and the cross-target checks pass; before and after are measured with one method.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| terminal to app | keys and mouse events, possibly minutes old, can confirm destructive actions |
| managed projects' files to app | names and contents written by others; read-only for the app |
| background job to UI state | answers arrive late and in any order |
| app to log file | the log outlives the session |
| test and measurement runs to the user's machine | real config, sessions and running instances are nearby |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-igx-01 | Tampering | src/input.rs staleness gate | high | mitigate | A stale confirm key is dropped, and all stale keys after it until a fresh one; dialogs never count as text fields; tests for each rule |
| T-igx-02 | Tampering | src/background.rs write lane | high | mitigate | One FIFO thread for queue, registry, settings and opt-in writes; drained at quit; order and drain tests; a queue edit checks the command text before changing the file |
| T-igx-03 | Tampering | writes into managed projects | high | mitigate | No new write path: project settings only through gsd-tools, direct writes only below `.planning/meta-manager/` |
| T-igx-04 | Information Disclosure | stall log, `Action::name`, Debug of the effect cell | high | mitigate | Static names only; no key, text, path or alias; a test pins it |
| T-igx-05 | Spoofing | late answers | medium | mitigate | Answers carry their target; changes of the screen stack and the editor need an unchanged stack (I-9) |
| T-igx-06 | Tampering | acknowledge and settle rechecks, contained reads | medium | mitigate | Check and use stay in the same job; containment and size limits move together with the read |
| T-igx-07 | Denial of Service | watcher filter | medium | mitigate | Overflow, recreated and late directories are watched anew and reported; real-watcher tests with a positive control |
| T-igx-08 | Denial of Service | lost terminal, hung children | medium | mitigate | Three ways to detect the loss, 10 s limit after SIGHUP, time limits on tmux, herdr, probe and smart-entry children |
| T-igx-09 | Tampering | measurement and pty test | high | mitigate | bwrap with a read-only root, scratch XDG directories and `--config`, private tmux server, processes addressed only below the run's own pane |
| T-igx-SC | Tampering | cargo installs | low | accept | No new crate; only features of rustix, which is already locked. Cargo.lock must gain no package |
</threat_model>

<verification>
- `git log --oneline 68a0485e..HEAD` shows the commits in the order above, items 1 and 2 first and alone; `git status --short` is clean apart from the planning files the orchestrator commits.
- Commits 1 and 2 build and pass their tests on their own (checked when each was made).
- `git diff 68a0485e -- Cargo.lock` adds no package.
- `git diff 68a0485e -- src/main.rs src/app.rs` changes no STARTUP-owned function, or SUMMARY.md lists the line.
- Full suite, clippy on all targets and the cross-target clippy runs pass; the full run contains the guard suites and tests/terminal_loss.rs.
- No tmux server and no process of the measurement runs is left; nothing outside the checkout and `$S/igx` was written.
</verification>

<success_criteria>
- Re-parses of an untouched project in 30 s: "before" reproduced well above zero, "after" 0. Idle CPU before and after, for one and ten projects, with the load average next to it.
- All seven design items are done, each with tests that fail without it.
- SUMMARY.md contains:
  - the before/after table with the exact method;
  - the audit table: site, moved or harmless, why;
  - causes of blocking in two lists. Proven: with the code path or measurement that proves it. Suspected: everything else, including which of them caused the 30 s freeze the user saw, unless a run shows it;
  - the exact cause of the abort, as reproduced or corrected;
  - the hashes of the commits for items 1 and 2;
  - STARTUP-owned lines touched and notes for its merge (the directory check in the watch loop, the changed `adopt_config` signature, the guard's allowlist);
  - decisions I-1 to I-10 and any further inferred one.
</success_criteria>

<output>
Create `.planning/quick/261222-igx-ui-decoupling-nonblocking-ui-thread/261222-igx-SUMMARY.md` when done
</output>
