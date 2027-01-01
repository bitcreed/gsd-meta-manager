<!-- generated-by: gsd-doc-writer -->
# Architecture

## System Overview

`gsd-meta-manager` is a single-binary Rust TUI that aggregates the state of multiple GSD-run
projects into one dashboard. It reads each project's `.planning/` directory from disk (the
dashboard itself never invokes Claude or any GSD command), watches those directories for
filesystem changes via `notify`, and renders an interactive ratatui interface backed by
crossterm. The architecture is an asynchronous, message-driven event loop: terminal input,
filesystem events, periodic ticks, and background I/O completions all reach one loop that drives
state mutation and re-render decisions. That loop is the UI thread, and it never waits for a disk,
a lock or a child process (see [The UI Thread Never Blocks](#the-ui-thread-never-blocks)).

The same binary also carries a set of synchronous, non-TUI entry points that start and control
sandboxed headless agent sessions: `driver` (a long-running sandboxed driver for a project),
`task` (a one-off `/gsd-quick` or `/gsd-fast` session in a private clone, with merge / push /
discard landing, stop / kill / pause, and resume), and the in-sandbox helpers `driverctl` and
`taskctl`. The TUI reaches them through the Driver tab and its one-off popups; they are described
under [Sandboxed Agent Runs](#sandboxed-agent-runs).

## Component Diagram

```mermaid
graph TD
    main[main.rs<br/>sync dispatch, then tokio runtime + TUI loop]
    cli[cli.rs<br/>clap subcommands]
    input[input.rs<br/>terminal reader thread]
    eventbus[event.rs<br/>EventBus]
    background[background.rs<br/>jobs off the UI thread]
    mloop[main_loop.rs<br/>pump: select! biased]
    watcher[watcher.rs<br/>FileWatcher / notify]
    sessions[session_detector.rs<br/>/proc scan]
    app[app.rs<br/>App + update]
    startup[startup.rs<br/>first frame, housekeeping]
    loader[loader.rs<br/>queue + 2-4 threads]
    ctx[ui::screens::AppContext<br/>shared state]
    screens[ui/screens/*<br/>Screen trait stack]
    ui[ui::render]
    state[state_reader/<br/>.planning/ parsers]
    agents[agents/<br/>read-only worktree observer]
    registry[registry.rs<br/>add/remove projects]
    config[config.rs<br/>config.json I/O]
    launcher[launcher/<br/>sandboxed driver launcher]
    oneoff[oneoff/<br/>one-off runs + landing]
    driverctl[driverctl/<br/>run store + socket]

    main --> cli
    main --> app
    main --> eventbus
    main --> mloop
    main --> startup
    startup --> watcher
    startup -->|detached thread| sessions
    startup --> loader
    input -->|InputMsg| mloop
    eventbus -->|Action| mloop
    app -->|run_in_background| background
    background -->|BackgroundDone| eventbus
    mloop --> app
    watcher -->|FileChanged| eventbus
    sessions -->|SessionsDetected| eventbus
    app --> ctx
    app --> screens
    screens --> ui
    app -->|re-parse, promote| loader
    loader --> state
    app -->|detached thread| agents
    loader -->|summary, state, digest| eventbus
    agents -->|AgentsScanned, AgentsScanEnded| eventbus
    app --> registry
    registry --> config
    main -->|driver / task| launcher
    main -->|driver / task| oneoff
    oneoff --> launcher
    launcher --> driverctl
    app -->|spawn_blocking| oneoff
    app -->|spawn_blocking| launcher
```

## Startup

`main.rs` draws the first frame before any project file is read, so its time does not depend on
how many projects are registered (`src/startup.rs`):

1. `App::new` reads `config.json`; `App::resolve_launch` finds the command line's project.
2. `App::prepare_first_frame` marks every project as loading and opens the launch target's view.
   The terminal is entered and the first frame drawn.
3. `App::start_loader` asks the file watcher for a watch of every project and then queues them all in
   the loader (`src/loader.rs`), a queue with one entry per project, served by 2 to 4 threads. The
   watcher reports every change since it was asked, so one made while a project is read is not
   missed. The order is: the launch target in full, then the summary of every project (STATE.md and
   ROADMAP.md only), then the full parses, then the owner digests. Selecting or opening a project
   that is still queued moves it to the front.
4. `App::start_housekeeping` starts the rest on detached threads: the probe for stale git-worktree
   entries, the global gsd-core install, and running sessions. Stale entries leave the registry
   through the write lane.

A project that enters the registry later takes the same way: `AppContext::adopt_config` asks for its
watch and then has the loader read it. Nothing else in the TUI parses a project.

A project without a state is *loading*, *failed* (its parse panicked) or settled
(`AppContext::load_phase`); the screens say which, and never show an unknown, empty or missing value
for one that is only not loaded yet. Attention sorting keeps the alphabetical order until the last
project of the batch is ranked, so rows do not move under the cursor.

The loader and the detached threads only read, so quitting does not wait for them (see
[What Quitting Waits For](#what-quitting-waits-for)).

## Data Flow

A typical update cycle proceeds as follows:

1. **Source emits an event.** Each kind of source has its own channel, created in `event.rs`:
   - The terminal reader (`EventBus::spawn_input_reader`, `input.rs`) is a thread that maps key /
     mouse / paste / resize events into `Action::RawKey` / `Action::Mouse` / `Action::Paste` /
     `Action::Resize` and stamps each with the time it was read. When reading fails for good it
     sends `InputMsg::TerminalLost`. The terminal marks a paste as such (bracketed paste, on while
     the TUI owns the screen), so pasted text never acts as keys: it is typed into the open text
     field as one line, and ignored when there is none.
   - Everything else sends an `Action` into the unbounded action channel. `FileWatcher` (in
     `watcher.rs`) uses `notify_debouncer_full` with a 200ms debounce window; events that change
     nothing (opening, reading and closing a file, attribute changes) are dropped, the rest is
     reduced to unique project roots and sent as `Action::FileChanged { project_path }`.
   - `EventBus::spawn_tick` fires `Action::Tick` every 250ms (`spawn_tick(250)` in `main.rs`) into
     a channel with one slot, so a stall leaves one tick behind and not one per 250ms.
2. **Main loop receives the message.** `run_tui_loop` in `main.rs` calls `main_loop::pump`,
   whose `tokio::select!` is `biased;`: input first, then actions, then the tick, then a
   redraw timer (`REDRAW_INTERVAL`, one second), which fires only when no tick comes. One call applies what is queued, each kind within a time box,
   and the loop draws once afterwards. Waiting input ends the batch of actions, so a key never
   queues behind background traffic.
3. **State is mutated.** `App::update` matches the action variant and either mutates `AppContext`
   directly (e.g. setting `status_message`) or schedules background work. For `FileChanged`, it
   debounces per-alias (500ms minimum between refreshes) and asks the loader for a re-parse. A loader
   thread calls `state_reader::parse_project_state` and sends back an `Action::ProjectStateLoaded`.
   One project is never parsed twice at once: requests during a parse become one more parse after it.
4. **Background completion re-enters the loop.** When the parse finishes, its result is
   sent through the same channel as a new `Action`, which `App::update` then applies to
   `AppContext.project_states` and invokes `change_tracker::detect_changes` to surface
   user-facing change notifications. The running-agents observer has the same shape: a scan
   starts with the app and then every 20 ticks → `agents::scan_projects_guarded` on a detached
   thread → one `Action::AgentsScanned` per project, as soon as that project is scanned →
   `waves::derive` → the project's entry in `AppContext.agent_views`, which the dashboard
   Status cell and the detail view's Sessions › Agents sub-view read without computing anything.
   The open project comes first, then those without an answer yet, then the others; one that is
   opened without an answer is the next one of the running scan. `Action::AgentsScanEnded` ends
   the scan, also after a panic, and only then can another start. An answer that comes before the
   project's state is derived again when the state is loaded.
   The Driver tab's launcher-run refresh and the one-off popups follow the same
   request-action → background thread → result-action pairing (for example
   `OneoffRunRequested` → `OneoffRunStarted`, `OneoffDiffRequested` → `OneoffDiffLoaded`).
5. **Render decision.** When state changes flip `app.needs_redraw = true`, the loop calls
   `terminal.draw(|frame| ui::render(frame, app))`. `ui::render` delegates to the top screen on
   `app.screen_stack` (a `Vec<Box<dyn Screen>>`), which calls into ratatui widgets.
6. **Editor suspension (optional).** If a screen requested `ScreenAction::SuspendAndEdit`, the
   loop drops the terminal, spawns `$VISUAL` / `$EDITOR` / `vi` on the file via
   `std::process::Command`, then re-initializes ratatui.

## Key Abstractions

- **`Action` enum (`src/action.rs`)** — Tagged union of every event the app can react to. Groups:
  input and timing (`Tick`, `RawKey`, `Mouse`, `Paste`, `Resize`); project state (`FileChanged`,
  `ProjectSummaryLoaded`, `InitialStateLoaded`, `ProjectStateLoaded`, `ProjectLoadFailed`,
  `CreateProjectResult`, `GitLogLoaded`, `GitCommitDetailLoaded`,
  `SessionsDetected`, `ArchiveMilestonesDiscovered`, `ArchiveLoaded`, `AgentsScanned`,
  `AgentsScanEnded`);
  startup housekeeping (`WorktreesPruned`, `InstallDetected`);
  launcher and driver (`LauncherRunsRefreshed`, `LauncherRunRefreshed`, `LauncherMarker*`,
  `LauncherStopRequested` / `LauncherStopped`, `DriverSteer*`, `DriverEdit*`,
  `DriverLaunch*`, `DriverNewRun*`, `DriverLaunched`); and one-offs (`OneoffTodos*`,
  `OneoffRunRequested` / `OneoffRunStarted`, `OneoffCommandRequested`,
  `OneoffResumeRequested`, `OneoffCommandDone`, `OneoffViewerOpen`, `OneoffDiff*`,
  `OneoffDiffExport*`, `OneoffStreamBatch`, `OneoffInject*`, `OneoffStatusRefreshed`).
  All side effects flow through this enum.
- **`EventBus` (`src/event.rs`)** — Owns the channels (input, actions, tick) and spawns the
  terminal reader, the tick task and the hang-up listener.
- **`Job` and `AppContext::run_in_background` (`src/background.rs`)** — The one way to hand work
  off the UI thread.
- **`main_loop::pump` (`src/main_loop.rs`)** — The testable core of the event loop, kept in the
  library (not the binary) so its priority ordering can be unit-tested without a terminal.
- **`App` (`src/app.rs`)** — Top-level state holder: `should_quit`, `needs_redraw`, `ctx`
  (`AppContext`), `screen_stack`, `active_sessions`, `session_poll_counter`, `pending_editor`.
  Its `update(action)` method is the sole entry point for state mutation.
- **`AppContext` (`src/ui/screens/mod.rs`)** — Shared mutable state passed to every screen:
  `config`, `project_states`, table selection, filter text, `view_cache`,
  `change_tracker`, `event_tx`, `watcher`, `active_sessions`, etc. Screens read and mutate
  this struct through `&mut AppContext` parameters.
- **`Screen` trait (`src/ui/screens/mod.rs`)** — `handle_key`, `render`, `name`, and
  `handle_mouse`. Implementations live in `src/ui/screens/` (`normal`, `detail`, `help`,
  `add_project`, `create_project`, `delete_confirm`, `enqueue`, `queue_delete_confirm`,
  `config_apply_confirm`, `preferences`, `confirm_popup`, `driver*`, `oneoff`, `oneoff_viewer`). Screens return
  `ScreenAction` values (`None`, `Push`, `Replace`, `Pop`, `Quit`, `SetStatusMessage`,
  `SuspendAndEdit`, `DispatchAction`, `ToggleMouseCapture`) to signal navigation and side
  effects without owning the screen stack.
- **`ProjectState` (`src/state_reader/mod.rs`)** — Parsed snapshot of one project's
  `.planning/` directory: status, current phase, completion counts, milestone, phases,
  queued actions, per-phase disk inferences, pause state, etc. `ProjectState::phase_progress()`
  is the single phase-count definition (dashboard cell and Roadmap header), and
  `paused` / `stale_handoff` are decided once in the parser, so no consumer re-judges a HANDOFF.
- **`ProjectSummary` (`src/state_reader/summary.rs`)** — What STATE.md and ROADMAP.md decide alone:
  the first step of the full parse, shown in a dashboard row until the full state replaces it.
- **`FileWatcher` (`src/watcher.rs`)** — A handle to a thread that owns a
  `notify_debouncer_full::Debouncer` with a 200ms debounce. `watch` and `unwatch` only send that
  thread a request, because notify's own calls wait for as long as it is busy walking a tree. The
  callback extracts the project root (parent of `.planning/`) from each changed path and emits one
  `Action::FileChanged` per unique root. A directory that does not exist yet, or that was deleted,
  is looked for every 2s and watched when it appears. One that the system refuses to watch (the
  inotify limit, an unreadable directory in it) is searched for changed files every 10s and tried
  again; `Action::WatchFailed` puts that on the status line once. When the kernel reports lost
  events, every project is watched anew and those with a file changed since the last certain moment
  are reported.
- **`ChangeTracker` (`src/change_tracker.rs`)** — The latest change of each registered project
  since launch: a phase completion, else a status transition, else completed plans. Not persisted
  (per design decision D-07).
- **`ScreenAction::DispatchAction`** — Lets a screen put an `Action` onto the app's channel. Used
  by the one-off screens to open their viewer, read or export a merge diff and send a message or a
  soft cap to a run.
- **`RunStore` (`src/driverctl/store.rs`)** — The single writer of a driver run's `state.json`,
  `LOG.md` and `DIRECTION.md` frontmatter; opening it requires holding the run lock.
- **`oneoff::store::RunRecord` (`src/oneoff/store.rs`)** — The host-written `run.json` of a
  one-off run, including the git refs (`base`, head, landing `range`) and the normalized
  `branch_state()` used by every display.
- **`AgentRuntime` (`src/oneoff/runtime.rs`)** — The one seam that names the agent; all other
  one-off modules are runtime-neutral (enforced by `tests/oneoff_runtime_seam_guard.rs`).

## State Management

State is **not** wrapped in `Arc<RwLock<...>>`. The app is single-threaded at the state layer:
`App` and `AppContext` live on the main task and are mutated exclusively by `App::update`. All
concurrency happens at the I/O boundary:

- **Producers** (terminal reader, tick task, watcher thread, loader threads, detached and
  `spawn_blocking` workers) own cloned `mpsc::UnboundedSender<Action>` handles and never touch
  `AppContext`.
- **Consumer** is the single `run_tui_loop` task that owns the receiver and calls `update`.

This is the classic Elm/Redux-style funnel: the channel itself provides the synchronization,
so no locks are needed inside the state. Project parsing runs on the loader's threads, other
reads (scans, archives, diffs) on detached threads, and what acts outside the app (one-off launches
and landings, steering a run) under `tokio::task::spawn_blocking`. All send results back as `Action`
variants — never mutating shared state from worker threads. `tests/async_blocking_guard.rs` mechanically checks that the
synchronous launcher, `driverctl` and one-off code is not called from an `async fn`.

## The UI Thread Never Blocks

`App::update`, the key and mouse handlers and every render function run on one thread. If one of
them waits, nothing is drawn and no key is handled, and the app looks frozen. So none of them reads
or writes files, runs a process, waits on a channel or takes a lock that another thread may hold
across I/O.

**Handing work off.** `AppContext::run_in_background(job, work)` runs the closure `work` elsewhere.
`work` returns a second closure, the effect, which comes back as `Action::BackgroundDone` and runs
on the UI thread with `&mut AppContext`. The module documentation of `src/background.rs` has an
example. A job says what it does, and that decides where it runs:

| Job | Runs | Quitting |
|-----|------|----------|
| `Job::read`: only looks | on a thread of its own, beside others | ends it |
| `Job::act`: does something outside the app (opens a session, starts a program) | on tokio's blocking pool, beside others | waits; it needs a time limit |
| `Job::write`: changes the registry, a queue or settings | one after another on the write lane, in the order they were asked for | waits until it is written |
| `Job::read_in_order`: only looks, but must see the writes before it | on the write lane | does not wait |

A job can be marked one-at-a-time (`Job::one_at_a_time`); a second request then only says that the
first is still running.

A few places answer with an `Action` of their own instead of an effect. They follow the same rule:
`background::spawn_detached` for what only reads, `spawn_blocking` for what acts.

**Late answers.** The user goes on while the work runs. An answer opens a question or does something
only if the user is still where the request was made: the same screen, tab, project and selected row,
and no text field open. A screen says where the user is through `Screen::spot`; on a screen that says
nothing, any key or click counts as having moved on.

A job whose answer opens or does something is marked with `Job::answers_in_place`. Until the answer
comes the status line says what the app is waiting for (`Looking at the projects...`). An answer that
comes too late is dropped as a whole, and the status line says so. All other answers are applied
wherever the user is: a cache that is kept per project may always be filled, and the outcome of a
write or a launch is always said. If a part of such an answer moves or closes something, it asks
`Background::answer_is_late` first.

The driver, one-off and steering work answers with an `Action` instead, and the handlers in
`src/app.rs` check for themselves, for example with `run_is_on_screen`. A text that was being edited
is kept then, and the status line names the key that goes on.

`tests/late_answer_guard.rs` lists every request with what its answer does, and every place where the
app itself opens a screen or the editor. A new one fails the test until it is listed.

**Stale input.** If the app does stall, keys pile up that were meant for what was on the screen
before. A key that waited more than 750ms (`input::STALE_AFTER`) is dropped, and so is every stale
key after it; the status line says how many were ignored. Ctrl-C, resizes and, in a text field, plain
characters and Backspace are always kept.

**Finding a stall.** An update or a draw that takes more than 100ms (`main_loop::SLOW`) is logged as
a warning that names the action or screen. `tests/ui_thread_blocking_guard.rs` reads the source of
`src/app.rs`, `src/loader.rs`, `src/startup.rs`, `src/state_reader/summary.rs` and `src/ui/`, and
fails on a blocking call outside a hand-off. It reads the answer of a job, too, because that runs on
the UI thread again.

## What Quitting Waits For

`q` restores the terminal at once and then waits for two things: writes the user asked for
(`background::PendingWrites`), and actions outside the app that have started (tokio's blocking
pool). There is no limit on a write, because each one has its own (a settings write: 3s) or is plain
file work. A running landing of a one-off gets a stop: its conflict resolver is ended, no further
attempt starts, and it lands nothing unless its last step has begun. A line in the shell says that
the app waits, and the landing's answer follows it. The cleanup scan of the
one-off runs ends with the project it is at. Everything that only reads ends with the process, even
when a disk or a child process does not answer: the loader, the polls, open files. `tests/quit.rs`
checks this on the real binary.

## Losing the Terminal

When the terminal window or its session goes away, reads and draws fail with an I/O error or a
SIGHUP arrives. The loop then ends normally: one warning in the log, pending writes are finished,
exit code 0. Nothing more is written to the terminal that is gone. If the process is still there
10s after that, it is ended, but not before a running or queued write is done.

SIGTERM quits like Ctrl-C: the terminal is restored, pending writes are finished, exit code 0. A
second one during that wait ends the app at once.

## Sandboxed Agent Runs

Everything below is synchronous (std threads, no tokio) and is dispatched from `main` before the
async runtime exists, except where the TUI calls it through `spawn_blocking`.

**Driver launcher (`src/launcher/`, `src/driverctl/`, `src/driver/`).** `driver launch` runs
one headless `claude -p` driver inside `bwrap` under `systemd-run --user --scope`. The launcher
process holds the per-run lock (`launcher.lock`, `flock`-based, no pid file) in the run's folder and a
second one in its state folder under the driver root, which no sandbox shows, embeds the
`driverctl` `RunStore` and serves its unix socket from a thread, seeds a per-run
`CLAUDE_CONFIG_DIR`, resolves the OAuth token and builds the sandbox argv. `launcher::sandbox`
builds those command lines as pure functions; `launcher::egress` is the per-run egress server
(policy in `egress::policy`); `launcher::process` is the single spawn file; `launcher::push`
sends a finished run's branch tip to `refs/heads/gsd-auto/<alias>/<run-id>`, and lists and logs what
the planted-file check (`push/planted.rs`) finds in the checkout without stopping. Before it reads the
checkout, the scope of the run has to be gone (`launcher/scope.rs`), no other driver run may be at work
there or in a project around it, and the git data has to be the project's own (`push/own_git.rs`). Before
the branch moves, `push/lfs.rs`
sends the LFS objects that the commits name; git-lfs takes its address and programs from the repository
it runs in, so it runs in a scratch repository without anything an agent wrote but checked objects.
`launcher::stop`
implements `driver stop`. Inside the sandbox the driver reaches the store only through the
`driverctl` shim. `src/driver/` keeps the pure pieces: `direction` / `steer` (DIRECTION.md
parsing and atomic edits), `router` (picks the next GSD command with no model call; the contract
behind `next --json`), `rate_limit`, `kill` and `lock`. `src/envelope/` retains the
branch-namespace policy, the pull-request ledger and the credential-shape scan used by push.
See `docs/DRIVER-SANDBOX.md` for the sandbox's boundaries.

**One-off runs (`src/oneoff/`).** A one-off is one headless agent session running `/gsd-quick`
or `/gsd-fast` on a registered project in a private clone, with no driver. It composes the
launcher's pieces (sandbox argv, host probe, config seeding, egress, process seam) but never
calls `launcher::run::launch`.

- *Trust split.* The agent writes only its clone (`<run-dir>/work`) and
  `<run-dir>/report/report.json`. The host writes `run.json`, `stream.jsonl` and `launch.log`
  and re-validates the report with the same validator the `taskctl report` CLI uses
  (`report::read_validated`). Commit range, count and SUMMARY path are derived from git on the host.
- *Launch* (`launch.rs`): atomic run-dir claim, per-run `run.lock`, `--no-hardlinks` clone on
  branch `gsd-oneoff/<run-id>`, push mirror, sandbox, then a supervised wait loop. `clone_project`
  (`launcher/push/agent_clone.rs`) makes every clone, and records beside it what may lead out of its git
  data (`own-git.json`) and where its history is cut (`own-shallow`). After the session git reads the
  clone only once its scope is gone. Any number of runs per project may be live. `session` and `inbox`
  implement the stdin session lifecycle and the host-only operator inbox (`task send`, the viewer's
  composer); `stream` is the runtime-neutral view of `stream.jsonl`.
- *Stop, kill, pause* (`cancel.rs`): a requester (`task stop`, TUI `x` / `X` / `z`) writes
  `<run-dir>/stop.request` (or `<run-dir>/land/stop.request` for a conflict resolver); only the
  run's own daemon or the landing process acts on it (TERM then KILL after a grace, immediate KILL,
  or a pause message and a longer grace). The files sit outside every sandbox bind. `cancel.rs`
  holds the request types, the graces and a pure `Cancel` state machine driven with injected instants.
- *Resume* (`resume.rs`): never reopens a run; it starts a new run id whose clone begins at the old
  head (`--from branch`) or at a host-made merge of the checkout's tip into it (`--from master`,
  with a sandboxed resolver on conflict). The new session is fresh and primed with the old task,
  report and commit log; the records link via `resumed_by` / `resumed_from`. What the planted-file check
  compares the clone with is taken before the first session that writes there, the resolver included.
  While the launcher's git works in the new clone, without the owner's filters, LFS files that it
  would take for changed are pointers; `lfs.rs` writes the contents before the session.
- *Landing* (`land.rs`, `resolve.rs`, `merge.rs`): merge, push or discard. A merge fast-forwards
  when possible; otherwise it is made in a private clone and conflicts go to one sandboxed resolver
  session, with the checkout changing only at the final fast-forward. `merge.rs` is the pure half
  (resolver budget, conflict-marker scan, merge subject, and `diff_view`, which builds the capped,
  per-file-summarized merge diff the TUI shows; `o` in that popup exports the full diff to a file).
  Before the target branch moves, the LFS objects that the landed commits name and the project lacks
  are copied from the clones into the project's `lfs/objects` (`lfs.rs`), each checked by size and
  sha256; git-lfs is not started. A push takes the objects it sends through the same code.
  A per-run `land.lock` admits one landing at a time. `land::fast_forward_checkout` is the one
  function that moves a checked-out branch, for both kinds of merge, and a landing is recorded only
  after the target ref was read back at the commit. A commit is fetched into the project by its id or
  compared with the recorded one, and counts only with its whole history (`arrived_whole`). The parents of a
  merge are read from the commit's own text, in the clone and again in the project. `track_branch` then makes
  the run's branch with `update-ref`, only where nothing has its name. `status_in` says whether the checkout
  is changed, without going into submodules. What the planted-file check finds in a clone is a
  note in the message and the record.
- *Hooks* (`hooks.rs`): which hooks of the project git may start for a run. `record` writes
  `<run-dir>/project-hooks.json` before the first sandbox of the run. `ForMerge` compares it with
  the project right before the final fast-forward: the user's own merge takes its hooks from the usual
  place while every hook is proved to be the recorded one and the landed commits touch none, and
  otherwise from a folder of its own in the run dir. `record` leaves out a hook that a driver run changed
  and the owner has not accepted, be it a run of the project or of one around it; the projects' records of
  that are in `launcher/push/planted/across_runs.rs`. `git_for_run` is the hardened git for everything else that writes
  to the project; it runs only while the project's git data is its own, and it switches off the hooks of
  the git config that are not proved. While a driver run is or may be at work in the project, or in a project
  around it, `git_for_run` confines git to the project's git directories (`push::git_writing_only_in`, a
  `bwrap` that shows everything else read-only). `git status` and the final fast-forward are not confined: they
  start the owner's filters and hooks. What cannot be proved does not start, is named, and never stops the landing.
- *Removal* (`removal.rs`): the one rule for deleting a run's work. `judge` takes a clone, a run
  folder or a run's branch, and an authority: proof that nothing in it is lost, or the owner's
  discard. Proof needs a project and a clone whose git data is their own. It renames first (`.aside`),
  then proves, and returns a token that only it can make and that alone deletes, after a second rename
  (`.removing`). So what is written by the old path in the meantime is never part of what goes. The token gives the name back when it is dropped, and
  whoever takes the run's land lock next does so after a kill. The scan (`recycle.rs`), the
  landings and `discard` all go through it, and `run.json` keeps the reason for a clone that
  stayed (`kept`). `unshown.rs` is the part of the proof for what no listing of git's shows: files
  in `.git` that are not git's own (one list, shared with the planted-file check:
  `launcher/push/planted/plain.rs`), files in the directories of submodules, LFS objects, and
  tracked files whose bytes differ from the commit. `occupants.rs` says whether a scope of the run
  is active or a process works in a clone (`/proc` on Linux, `lsof` on macOS); an answer that is
  not whole keeps the clone. A process that cannot be looked at counts as one that may work there,
  unless the owner has named it in a discard: only that authority can carry his word.
- *TUI surfaces:* `ui/screens/oneoff.rs` (todo picker, task entry, run list with e / m / p / D /
  x / z / u / d / v / r actions) and `oneoff_viewer.rs` (live stream viewer with a composer). Both
  read only the view cache and dispatch `Action`s; all file and git reads run in `App`.

## Directory Structure Rationale

```
src/
├── main.rs                  binary entry: sync dispatch of driver/task/next/driverctl/taskctl/envelope,
│                            then tokio runtime, TUI loop
├── lib.rs                   re-exports every non-binary module for tests
├── cli.rs                   clap definitions: add / remove / list / config / driver / task / next and
│                            internal envelope / driverctl / taskctl / bridge
├── config_cli.rs, driver_cli.rs, task_cli.rs, next_cli.rs, driverctl_cli.rs, taskctl_cli.rs
│                            command bodies behind the non-TUI subcommands (binary-side)
├── event.rs                 EventBus: the channels, the tick task, the hang-up listener
├── input.rs                 terminal reader thread, and which late keys are dropped
├── main_loop.rs             pump(): the biased select! body of the TUI loop
├── startup.rs               first frame, initial load, background housekeeping
├── loader.rs                priority queue and threads that read project states
├── background.rs            run_in_background(): work off the UI thread
├── tui.rs                   terminal setup and restore, panic hook, bounded exit
├── action.rs                Action enum (all message variants)
├── app.rs                   App struct, App::update dispatcher, DetailSubView, filter logic
├── config.rs                Config / RegisteredProject / Preferences serde types + I/O
├── config_apply.rs          one GSD config value for many projects (`config` command, `a` on the Config tab)
├── registry.rs              add/remove project validation, auto-register from sessions
├── launch_target.rs         resolve the CLI's positional <alias|path> target
├── watcher.rs               FileWatcher: a thread around notify-debouncer-full
├── session_detector.rs      /proc scan for active `claude` processes
├── multiplexer/             focus and launch inside a terminal multiplexer, or a GUI terminal
│   ├── mod.rs               the MultiplexerBackend trait, detection and innermost ordering, the seam
│   ├── tmux.rs              tmux backend: focus by exact pane tty, new window
│   ├── herdr.rs             herdr backend: focus by session id / pid / cwd, new tab via the socket
│   └── gui.rs               GUI terminal fallback chain
├── project_creator.rs       Bootstrap a fresh GSD project (used by CreateProjectScreen)
├── change_tracker.rs        Latest change of each project, in memory
├── archive.rs               Milestone archive parsing for the Archive sub-view
├── browser.rs               .planning/ docs browser (directory listing + file view)
├── bounded_output.rs        run a read-only command with a wall-clock budget (background scans)
├── atomic_file.rs           replace a small file as a whole: temp file, mode, rename
├── text.rs                  terminal-safe rendering and sanitizing of untrusted text
├── experimental.rs          GSDMM_EXPERIMENTAL_FEATURES startup flag
├── error.rs                 typed error for the run-lock refusal
├── test_support.rs          shared fixture shape constants
├── agents/                  read-only agent-worktree scan, runtime adapters, wave model
├── state_reader/            All `.planning/` file parsers
│   ├── mod.rs               ProjectState struct + parse_project_state aggregator
│   ├── summary.rs           STATE.md + ROADMAP.md step: early row values, start of the full parse
│   ├── state_md.rs          Parse STATE.md YAML frontmatter
│   ├── fence.rs             Where frontmatter starts and ends, for every reader here
│   ├── roadmap_md.rs        Parse ROADMAP.md phase list
│   ├── queue_md.rs          Parse QUEUE.md queued actions
│   ├── backlog.rs           Enumerate 999*-prefixed backlog phase dirs
│   ├── disk_status.rs       Infer phase status from on-disk artifacts
│   ├── plan_waves.rs, phase_num.rs, workstreams.rs, driver_frontmatter.rs
│   ├── config_json.rs       Parse `.planning/config.json` (GSD project config)
│   ├── config_set.rs        Plan the gsd-tools calls for a Config-tab save, project and global
│   ├── config_secrets.rs, gsd_install.rs
│   ├── git_host_dir.rs      The folder a git read takes its settings from
│   └── git_ops.rs           Shell out to git for history, diffs and worktree facts
├── launcher/                sandboxed driver launcher: run, sandbox, scope, egress/, auth, push, stop, ...
├── driverctl/               run store, socket server, LOG grammar, counters, stop guard
├── driver/                  DIRECTION/steer, router, rate_limit, kill, lock
├── driver_templates/        `driver new` templates and the DIRECTION lint
├── envelope/                push branch policy, PR ledger, credential-shape scan
├── journal/                 identity-path predicate, change classifier, digests, redactor, log tail
├── oneoff/                  one-off runs: launch, hooks, session, inbox, stream, cancel, resume,
│                            land, resolve, merge, store, report, runtime, prompt, todos,
│                            lfs (the LFS objects of landed commits, the copies a push sends, the
│                            LFS files of resumed clones)
└── ui/
    ├── mod.rs               ui::render entry point — delegates to top screen
    ├── roadmap_view.rs, roadmap_graph.rs   Roadmap tab widgets
    ├── glyphs.rs, mouse.rs  shared glyph set and mouse hit-testing
    └── screens/
        ├── mod.rs           Screen trait, ScreenAction, AppContext, ProjectViewCache
        ├── normal.rs        Project list (default screen)
        ├── detail.rs        Per-project detail with sub-views (RoadmapViz,
        │                    Pipeline (Phases), Backlog, GitHistory, Queue,
        │                    Sessions + Agents (Sessions: Sessions / Agents),
        │                    Defaults, Browse + Archive (Docs: Files / Milestones),
        │                    Driver)
        ├── driver*.rs       Driver tab: run list, launch, confirm, steer
        ├── oneoff.rs, oneoff_viewer.rs   one-off popup and live viewer
        ├── add_project.rs, create_project.rs, delete_confirm.rs, enqueue.rs,
        │   queue_delete_confirm.rs, config_apply_confirm.rs, confirm_popup.rs, preferences.rs
        ├── render_escape_guard.rs   tests that untrusted text is escaped on every screen
        └── help.rs          Key-binding help overlay
tests/                       Integration tests (assert_fs against synthetic .planning/ trees,
                             launcher / driverctl / one-off end-to-end, and source-walking guards)
```

The split between `state_reader/` (read-only `.planning/` parsing), `ui/screens/` (input +
render), and the top-level orchestration modules (`app.rs`, `event.rs`, `watcher.rs`)
keeps each layer independently testable. `lib.rs` exposes every module publicly so the
integration test suite under `tests/` can drive the same code paths the binary uses. Source-walking
guard tests (`async_blocking_guard`, `ui_thread_blocking_guard`, `late_answer_guard`, `spawn_seam_guard`, `oneoff_runtime_seam_guard`,
`agents_scan`) enforce the architectural boundaries above mechanically.

**Git reads use the settings of the user and of the program.** For each read of a project or of
one of its worktrees, `git_host_dir.rs` makes a folder in the temporary directory and names it in
`GIT_COMMON_DIR`; it is deleted when git has ended. A read on a detached thread is not waited for
when the TUI ends, so every end of the TUI that returns, unwinds or exits deletes the folders still in
use and makes no more (`close_git_folders`); a git still running then fails or has nobody to answer.
A killed process leaves its folders behind. Its configuration holds only the project's keys
that are on the list `COPIED_KEYS`: plain data that an answer depends on, such as the object format,
`core.fileMode` or `core.excludesFile`. Beside it are copies of `shallow` and of `info/exclude`,
`info/attributes` and `info/grafts`. HEAD, the index, the refs and the objects are the project's own.
The launcher and the one-offs read a project the same way (`PROJECT_READS` in `launcher/push.rs`), but
without replace refs, grafts, a commit-graph or a multi-pack-index, because their answers decide
something. The dashboard only shows, and uses them.
Four commands ask the repository itself: `worktree list`, `rev-parse` for its directories, `config`
and `remote`. None of them starts a program, and `git_ops.rs` lists its questions in one closed enum.
A read that gets no folder does not run git: an unknown repository extension, an unreadable file in
the git directory and any project on Windows give an error in the Git tab and `?` as a count. The
git commands that write in the project for a one-off use the project's settings, with these exceptions: no
replace refs, grafts or commit-graph, and no maintenance. The fast-forward of the checkout stashes nothing
either, and neither it nor the `git status` before it goes into submodules.

**Git in a clone that an agent wrote goes through one function.** `git_in_clone`
(`launcher/push/agent_clone.rs`) gives git the same kind of folder for its settings, no configuration of
the host, no transport, and no way into a submodule or nested repository. It uses no commit-graph and no
multi-pack-index, starts no maintenance, and cuts the history only where `own-shallow` says. It runs git
only when the git data is the clone's own (`own_clone_data`, see below). Every `ls-remote` and `fetch` from
such a clone passes the option of `upload_pack_of_clone`, because the git that answers reads the clone's own
configuration; without a transport it starts nothing named there. A driver push passes the same option
without the cuts (`UPLOAD_PACK_WITHOUT_PROTOCOL`) for the checkout while anything is found or open, or the
project's record of that cannot be used, and otherwise `UPLOAD_PACK_OF_PROJECT`. All of them name the git
directory itself and serve no other. The proof that a clone may be deleted has a call of its own,
`git_for_the_removal_proof`: it also works in renamed clones and linked worktrees, and runs only after
the planted-file check found nothing.

**One check says whether git data is a repository's own.** `own_git_data` (`launcher/push/own_git.rs`)
lists every entry by which git goes on to a place outside, from files only, and refuses each one that
nobody accepted. For the project (`own_project_data`) the record of its driver runs says what is accepted
(`accepted_in` in `push/planted/across_runs.rs`), together with the records of the projects around it,
whose runs can write in its git data (`around` there), for a clone (`own_clone_data`) its `own-git.json`. Every
command that serves something from a project or a clone, or writes there, asks: the pushes, the clone of a
new run, resumes, landings, settling and tracking, and the removals by proof. A driver launch asks as well,
and only warns. First the scope of the run has to be gone (`scope::end` when a session ends, `scope::gone`
or `refuse_scope` later). The check runs directly before each git that writes in a project, before the first one that
reads a clone, and again before a fetched tip is used. The dashboard, the diff
views and `task status` only show, and do not ask. What a user sees of it is in
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data).

## Concurrency Model

- **One thread or task per producer.** The terminal reader, the file watcher and the write lane
  are threads of their own, the 250ms tick is a task. The session poll, the session locations, the
  agents scan and every read that fills a view run on detached threads. `spawn_blocking` workers
  start, stop, steer and land runs.
- **Loader threads for projects.** 2 to 4 std threads take jobs from one priority queue behind a
  `Mutex` and `Condvar`, at most one job per project at a time. A panicking parse marks its project
  as failed and the thread goes on.
- **One async task for the loop.** `run_tui_loop` runs to completion on the main `#[tokio::main]`
  task. Each iteration calls `pump`, which handles what is queued for a bounded time (or a redraw
  tick), then performs at most one render.
- **No held locks across `.await`.** Because all shared state lives in `App` on the loop task
  and is never accessed off-task, the entire `tokio::sync::Mutex` vs `std::sync::Mutex`
  question is sidestepped.
- **The launcher side is synchronous.** `driver` and `task` subcommands, the launcher daemon, the
  one-off supervisor and `driverctl` use std threads and `flock`; they coordinate through lock
  files, the run store and host-only request files rather than shared memory.
- **Debouncing happens at two layers.** `notify_debouncer_full` collapses raw filesystem
  events within 200ms; `App::update` adds a second 500ms per-project guard via
  `AppContext.last_refresh` to prevent re-parse storms when multiple `.planning/` files
  change in rapid succession.

## Render Strategy

Rendering is **opt-in** rather than every-frame:

- `App.needs_redraw` and `AppContext.needs_redraw` default to `true` on startup.
- Screens set `ctx.needs_redraw = true` when their internal state changes; `App::update` sets
  `app.needs_redraw = true` after any state mutation that affects display.
- The loop reconciles `ctx.needs_redraw` into `app.needs_redraw` before each `pump`, draws
  if set, then clears the flag.
- The 250ms tick expires status messages and drives periodic polling (new Claude sessions,
  launcher markers and the agents scan, every 20 ticks ≈ 5s; the first session poll and the first
  agents scan start with the app). It repaints only while something on
  screen moves on its own: the heartbeat age of a live launcher run, the badge of a pending settle
  or the worktree scan line.

This avoids burning CPU on a 60fps render loop when nothing has changed, which matters for
a long-running dashboard that may sit idle for hours between events.
