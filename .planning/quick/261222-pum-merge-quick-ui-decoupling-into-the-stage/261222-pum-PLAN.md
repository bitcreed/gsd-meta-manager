---
quick_id: 261222-pum
mode: quick
phase: quick-261222-pum
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  # The merge brings in every file of quick/ui-decoupling; listed here is what is edited by hand.
  # The binding list of conflicts is the live merge index, not this one.
  - .planning/STATE.md                      # conflict resolution only
  - .planning/codebase/ARCHITECTURE.md
  - docs/ARCHITECTURE.md
  - docs/DEVELOPMENT.md
  - src/action.rs
  - src/app.rs
  - src/background.rs
  - src/loader.rs
  - src/main.rs
  - src/main_loop.rs
  - src/startup.rs
  - src/state_reader/summary.rs
  - src/tui.rs
  - src/watcher.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/file_views.rs
  - src/ui/screens/enqueue.rs
  - src/ui/screens/session_open.rs
  - src/ui/screens/owner_settle.rs
  - tests/common/mod.rs                     # or a sibling module: the pty harness, shared
  - tests/terminal_loss.rs
  - tests/quit.rs                           # new
  - tests/ui_thread_blocking_guard.rs
  - tests/async_blocking_guard.rs           # only if a hand-off marker is missing
autonomous: true
requirements: [R1, R2, R3, R4]

estimate:
  tokens: 180000
  raw_tokens: 180000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - "quick/startup-staged-load contains quick/ui-decoupling through a real two-parent merge commit; no commit of either branch was rewritten (R1)."
    - "A project that enters the registry while the TUI runs is watched first and then read by the loader; no other code path of the TUI parses a project (R1)."
    - "A project that is not loaded yet says so everywhere, also in the screens and key handlers that came from quick/ui-decoupling; it never reads as missing, clean or 0 (R1)."
    - "An edit made at any moment of the startup shows up without a further edit, and no `Updated:` line appears for a first load (R1, R3)."
    - "Keys are applied before queued loader results, and the UI-thread guard scans loader.rs and startup.rs and knows the blocking entry points of summary.rs (R1)."
    - "The cause of the slow quit is named with captured evidence of what the process waited on; after the fix `q` ends the process at once while reads, scans or the loader are blocked (R2)."
    - "No exit path, forced or limited, ends the process during a registry, queue or settings write; each has a test (R2)."
    - "Full suite with --no-fail-fast, clippy for the host and three cross targets, and cargo fmt pass; the launcher tests that failed under load pass in that run or are reported verbatim with a rerun (R3)."
    - "SUMMARY.md has the comparison with 2.7.0 (first frame, launch target loaded, all loaded, quit), parses in 30 s with a positive control, idle CPU and the live checks, each with the load average (R3, R4)."
  artifacts:
    - path: src/background.rs
      provides: "The one hand-off off the UI thread: reads that never hold the process, actions and writes that are waited for"
      contains: "spawn_detached"
    - path: src/startup.rs
      provides: "Startup steps that request the watches before the loader reads anything"
      contains: "start_loader"
    - path: tests/quit.rs
      provides: "The real binary on a pty: quitting while a read, the loader and a poll are blocked, and while a settings write runs"
    - path: tests/ui_thread_blocking_guard.rs
      provides: "Guard that also scans src/loader.rs and src/startup.rs"
      contains: "src/startup.rs"
  key_links:
    - from: src/ui/screens/mod.rs
      to: src/loader.rs
      via: "adopt_config -> track_project requests the watch, then request_first_load"
      pattern: "request_first_load"
    - from: src/startup.rs
      to: src/watcher.rs
      via: "one FileWatcher; watch() for every project before start_loader submits"
      pattern: "watch\\("
    - from: src/background.rs
      to: src/main.rs
      via: "after the loop ends main waits for pending writes and for nothing that only reads"
      pattern: "finish_writes"
---

<objective>
Merge `quick/ui-decoupling` into `quick/startup-staged-load`, make the two work as one design, find and
fix the cause of the slow quit, and prove the combination.

Purpose: both branches change the same places (config adoption, watcher start, background dispatch,
panic hook, exit). Git resolves only part of that; several spots merge cleanly and are still wrong
together.
Output: a merge commit plus small follow-up commits, `tests/quit.rs`, corrected docs, and a SUMMARY.md
with the evidence.

**Requirements:** R1 merge and reconcile. R2 slow quit: cause, fix, test. R3 combined checks. R4 record.

**Binding rules**
- Work only in this worktree, branch `quick/startup-staged-load`; `cd` to its root in every command. The main checkout and the worktree `agent-dec0e1` are read-only. No push, no merge into master, no version bump, no rebase, no squash.
- `nice`, `cargo -j 6` at most. The rtk hook strips output: use `rtk bypass <cmd>` when a check reads raw output. Targeted tests after each task, the full suite once in Task 3.
- Commits: `git commit -- <paths>`, new files with `git add <path>` first, never `git add -A`. The merge commit is the exception (git refuses a partial commit during a merge): stage the resolved files by path, then plain `git commit`. Conventional subjects. Every commit, the merge included, ends with these two lines:
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd`
- Real-app runs: release build, private tmux server (`tmux -L pum-<random>`), `--config` on a scratch copy of the registry, scratch `XDG_*` directories, `GSDMM_EXPERIMENTAL_FEATURES` unset. Never write the real config, never read `driver-oauth-token`, never signal a gsd-meta-manager process you did not start (take the pid from the pane, not from a name search), never install over `~/.cargo/bin`. Test edits go into private scratch project copies only.
- US spelling. Fix bugs found on the way. Run unattended; mark inferred decisions in SUMMARY.md.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@CLAUDE.md
@.planning/quick/261222-ih3-staged-startup-loading-first-frame-after/261222-ih3-SUMMARY.md

The other branch's summary arrives with the merge:
`.planning/quick/261222-igx-ui-decoupling-nonblocking-ui-thread/261222-igx-SUMMARY.md` (before it: `git show quick/ui-decoupling:<that path>`).

`$SCRATCH` below is the session scratchpad named in your environment. It holds `design.md`, the scratch registry `config.json` (25 projects), `gsdmm-270` (2.7.0), `gsdmm-branch` (the startup-branch build whose timing runs showed the slow quits), `walltime.py`, `walltime.txt`, `quit.sh`, and `igx/measure.py`, `igx/e2e.py` (bwrap plus private fixtures).

**Trial merge at 26760e5d** (`git merge-tree --write-tree HEAD quick/ui-decoupling`) conflicts in `.planning/STATE.md`, `docs/ARCHITECTURE.md`, `src/app.rs`, `src/main.rs`, `src/tui.rs`, `src/ui/screens/detail.rs`, `src/ui/screens/mod.rs`.

**Merges cleanly, wrong or not compiling together:**
- `App::on_worktrees_pruned` (src/startup.rs) runs `config::update_config` on the UI thread and passes a `Config` to `adopt_config`, which now wants a `FreshConfig`.
- `prepare_first_frame` opens the launch target's view before `event_tx` exists. Without a channel `run_in_background` does its work inline, so whatever that view asks for would be read on the UI thread before the first frame.
- The startup probe thread sends `SessionsDetected` without the other branch's `session_poll_in_flight`.
- `run_in_background` reads (`Lane::Read`) go to tokio's blocking pool, and the runtime waits on exit for every blocking task that has started. The startup branch moved its polls to detached threads for exactly that reason.
- `Background::finish_writes(PENDING_WRITES_LIMIT)` (5 s, src/main.rs) and `tui::limit_exit` (10 s, src/tui.rs) can both end the process in the middle of a write.
- `src/change_tracker.rs` lost `record_initial`; the guard's `STARTUP` list names functions the startup branch removed.
- `FileWatcher::new`, `watch` and `unwatch` return at once now. The worker thread looks for changes made since the request (`changed_since`), and waits for a directory that does not exist yet.
- `queue_edit::edit_queue` no longer inserts a parsed state, so the comment in `on_initial_state` about a queue edit is out of date.

**Two traps for the measurements:** the igx parse counter counted `git log -1` calls, which the startup branch removed from the parse, so it now reads 0 whatever happens. And a key that waited more than 750 ms is dropped with "Ignored N inputs", so a harness that sends one `q` can wait forever on a stalled app.
</context>

<!-- planner-discipline-allow: WatcherReady -->
<!-- planner-discipline-allow: watcher_slot -->

<tasks>

<task type="tracer">
  <name>Task 1: Merge, and make both designs one: watch, then load, with one hand-off</name>
  <files>the files of the live merge index, plus src/startup.rs, src/loader.rs, src/action.rs, src/watcher.rs, src/main_loop.rs, src/state_reader/summary.rs, src/ui/screens/file_views.rs, src/ui/screens/enqueue.rs, tests/ui_thread_blocking_guard.rs, docs/ARCHITECTURE.md, .planning/codebase/ARCHITECTURE.md</files>
  <action>
Start from a clean `git status` (this plan's own directory aside). Run `git merge --no-ff --no-commit quick/ui-decoupling` and take the list of conflicts from `git diff --name-only --diff-filter=U`. Resolve so that both intents survive, never by taking one side of a file:

1. `src/tui.rs`: the decoupling version whole (own setup and restore that return errors, one hook installed once, the UI-thread check). That check already covers the startup branch's rule that a panic on a background thread is only logged, so the thread-name test in the hook goes. The thread-name prefix stays only where threads are named.

2. `src/main.rs`: the startup order (registry, launch target, view, terminal, first draw, then background work) with the decoupling calls (`tui::init()?`, restoring on every early error, `into_sources`, the hang-up listener, the exit block). Create the event bus and set `event_tx` before `prepare_first_frame`, so a job asked for by the opened view is handed off instead of running inline. Startup tests that model main's order follow.

3. `track_project` and `adopt_config` (`src/ui/screens/mod.rs`): `adopt_config` takes the config alone and does no I/O. For each new alias: request the watch, then `request_first_load`. Remove the parsed states, their read time, the function that produced them, the list of known projects that fed it, and `watch_from` if nothing in production calls it. No parse remains in `track_project`, also not for a missing event channel: tests that need a state connect a channel or insert one. Registry jobs (`update_registry`, reload, session registration, created project) therefore only read and write the registry. Keep the property the decoupling tests check, that adopting parses nothing, now with the loader as the one that is asked. A project removed while the loader reads it must not come back.

4. `src/app.rs` session poll: one function starts it, used by the tick and by `start_housekeeping`, on a detached thread, always answering, guarded by the one existing flag. Look through the other polls for the same: one mechanism and one flag per job.

5. `src/ui/screens/detail.rs`: the Docs tab opens through `file_views::open_docs`; `open_docs_when_loaded` calls it when the first state lands on that tab; keep `missing_state_text`. The old synchronous queue save and Docs init go.

6. `docs/ARCHITECTURE.md`: both sets of facts, in one text. `.planning/STATE.md`: both quick-task rows, the newer timestamp, a last-activity line that names both tasks.

Then fix what does not compile or is wrong per the context list, build, run the tests below, and commit the merge as `chore: merge quick/ui-decoupling (non-blocking UI thread) into quick/startup-staged-load`. Keep its sha for the summary.

Follow-up commits:

7. Watch before parsing. In the startup step after the first frame, build the `FileWatcher` directly, request the watch of every project with the launch target first, and only then submit to the loader. A failure to create it stays a status message. This makes the wait for a finished watcher pointless: remove the `WatcherReady` action, the `watcher_slot`, the watch helpers around them, the directory check before a watch (a missing `.planning/` is watched when it appears), and the blanket re-parse of every project. Correct the comments and both architecture docs that describe them.

8. Pruning stale worktree entries at startup goes through the write lane like every other registry write: each entry only while it still has the probed path, the result adopted, and on a failed write the entries still leave the registry in memory, as today.

9. "Not loaded" in the code from the other branch. Go through every read of `project_states` in the files it changed (`git diff 68a0485e quick/ui-decoupling -- src/ui src/app.rs`), at least `file_views::has_planning`, `file_views::open_docs`, `enqueue.rs` `suggest`, `queue_edit::selected` and the settle popup's candidates. `has_planning` counts a project without a state as having `.planning/`: right as "nobody knows yet" as long as the job behind the key checks the directory itself; say that in its comment and test that queueing a command on a loading project without `.planning/` answers with the refusal and creates nothing. A key that needs the state of a loading project says that it is still loading rather than doing nothing or claiming an empty list; one whose load failed says that.

10. Guard (`tests/ui_thread_blocking_guard.rs`): scan `src/loader.rs` and `src/startup.rs` too, add the detached-thread function to its hand-offs, drop entries for functions that are gone. For `src/state_reader/summary.rs` name its blocking entry points in `HELPERS`; the list matches unique function names, so give the summary's reader one (it is called `read` now) and scan the file as well. Allow entries only for steps before the first frame and for the loader's short queue lock, each with its reason. Plant a call in each newly scanned file once by hand and see the guard fail.

11. Tests, deterministic where possible: with a real watcher and a loader whose first read is held back after it has read the files, an edit made meanwhile shows up after the release, and without an `Updated:` line for the first load; a project registered while running gets its watch request before its load and lands through the loader; with a backlog of loader answers and one key queued, `pump` applies the key first (this is also the check that loader results travel as background actions).

If one of these turns out to need a design change in the other branch's watcher or main loop, keep it as small as possible and record it.
  </action>
  <verify>
    <automated>git rev-list --count HEAD..quick/ui-decoupling  # [HEAD=20 EXPECT==0 @26760e5d]</automated>
    <automated>test -z "$(git diff --name-only --diff-filter=U)" && ! git grep -nE '^(<{7}|>{7}) ' -- src tests docs .planning/STATE.md .planning/codebase</automated>
    <automated>! git grep -nE "WatcherReady|watcher_slot" -- src docs .planning/codebase  # [HEAD=present EXPECT==absent @26760e5d]</automated>
    <automated>grep -cE '"src/(loader|startup)\.rs"' tests/ui_thread_blocking_guard.rs  # [HEAD=error:2 EXPECT>=2 @26760e5d]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib -- startup:: loader:: background:: watcher:: main_loop:: input:: summary:: app:: ui::</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard --test focus_entry_guard --test terminal_loss --test launch_target_cli</automated>
    <automated>nice cargo clippy -j 6 --locked --all-targets -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>The merge commit has two parents and carries the trailer; both branches' tests pass together; new projects are watched and then loaded by the loader only; the startup watcher workarounds are gone; the guard covers the new modules and fails on a planted call; follow-ups are committed path-scoped.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Slow quit: capture the cause, fix it, test it</name>
  <files>src/background.rs, src/main.rs, src/tui.rs, src/startup.rs, src/app.rs, src/loader.rs, src/ui/screens/mod.rs, src/ui/screens/detail.rs, src/ui/screens/session_open.rs, src/ui/screens/owner_settle.rs, tests/quit.rs, tests/common/mod.rs, tests/terminal_loss.rs, docs/ARCHITECTURE.md</files>
  <behavior>
    - `q` ends the process, exit code 0 and terminal restored, while: a file view's read is blocked, the loader is blocked on a project file, and a poll's child process hangs.
    - `q` right after saving a setting: the value is on disk when the process has ended, also when the write takes seconds.
    - Several queued writes are all on disk after `q`, in order.
    - A limited exit (terminal gone, limit reached) does not end the process while a write runs, and does end it when only reads are left.
  </behavior>
  <action>
**Capture first; change nothing in the exit path before the evidence is saved.**

1. Harness `$SCRATCH/quit.py`. Start the app in a private tmux server in a pane that outlives it, take the pid from the pane. Record three moments: `q` sent, alternate screen left (tmux `alternate_on`), process gone. From `q` on, sample every 20 ms for each thread of the pid: name, state and wchan from `/proc/<pid>/task/*`, and all child processes with their arguments. Resend `q` when the screen reports ignored inputs, and count such a run separately. Situations: right after the first frame, one second after everything is loaded, idle for 10 s, with a launch target, and right after opening a tab that starts a read. At least 8 runs per situation, alternating the merged release build with `$SCRATCH/gsdmm-branch`, load average per run. The old build matters because it is known to show the problem: if the merged build never does, its cause must still be named there.

2. Attribute every run over 2 s to one of these, by the samples and not by plausibility:
   - Screen left late: `q` waited for the UI thread. The main thread's wait and the slow-step warnings in the log name the step. Suspect for the old build: the watch call in its `FileChanged` handler. Fix a remaining step by handing it off.
   - Screen left at once, process stays, main thread waits, blocking-pool threads busy: the runtime waits for started blocking tasks. Name the task and its child.
   - Main thread waits for the write lane: name the job, and whether it writes at all.
   - Main thread already gone, threads in an uninterruptible kernel wait (for example inotify teardown): kernel time. Measure and report it; no trick around it.
   Take one strace of a slow run if the samples leave a doubt. Save the raw samples in `$SCRATCH` and the decisive excerpt for SUMMARY.md. State what is proven and what is not.

3. Red tests next, on the merged code. `tests/quit.rs` drives the real binary on a pty; move the pty harness out of `tests/terminal_loss.rs` into the shared test module and use it from both. A named pipe nobody writes to blocks a read forever: as a Markdown file opened in the Docs tab (a background read) and as a project's STATE.md (the loader). For the poll, a fake `git` or `pgrep` on PATH that leaves a marker and sleeps. Wait for proof that the job is really blocked before sending `q`. For the settings write, a fake gsd-tools that takes about two seconds before it writes; check how `resolve_gsd_tools` finds it. Use a limit well under the block and generous for a loaded box. Run them and keep the failing output of those that fail; one that already passes stays as a guard.

4. Fix, by what the captures and the red tests show. Expected shape; deviate only with evidence, and say so:
   - What only reads never holds the process. `Job::read` runs on a detached thread through the one `spawn_detached`, which moves to `src/background.rs`. Read-only `spawn_blocking` dispatches in `src/app.rs`, `src/ui/screens/mod.rs` and `src/ui/screens/detail.rs` (launcher rows and markers, archive, gitignore probe, diffs, todos, viewer tail) go the same way. A thread that cannot be started must not leave a job marked as running.
   - What acts outside the app stays waited for on the blocking pool: switching to or opening a session, launching a settle, starting, stopping, steering, applying or cleaning up a run, acknowledging, copying. Jobs of that kind declared as reads today get their own constructor, so the difference is visible where the job is defined. Check that each of them has a time limit; list any that has none.
   - Writes are waited for until they are done. The lane also carries jobs that only read, for their order (reload registry, read settings); the exit does not wait for those unless a write is queued behind them. Track queued and running writes so that both exits can ask. The user's `q` then has no limit that could cut a write: each write has its own, or is plain file work, and Ctrl-C works again once the terminal is restored. For a lost terminal the 10 s limit stays, but it waits for a running write before it ends the process.
   - No general forced exit after `q`. If a kernel-side or third cause makes one necessary, it obeys the same rule for writes and has its own test.

5. The rule for limited exits is tested in the library with an injected limit and exit function and a write held by a gate. The existing test of the 5 s limit changes with the rule.

6. Run the harness again, same situations and alternation, and put before and after side by side. A run over 2 s that remains is attributed as in step 2 or reported as unexplained.

7. Docs: the lanes, what the exit waits for and the lost-terminal limit in `docs/ARCHITECTURE.md`, and the module text of `src/background.rs`.

Commit the tests as `test(quit): …` and the fix as `fix(background): …` or what fits the cause.
  </action>
  <verify>
    <automated>rtk bypass nice cargo test -j 6 --locked --test quit --test terminal_loss</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib -- background:: startup:: loader:: main_loop:: app:: ui::</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard --test focus_entry_guard</automated>
    <automated>nice cargo clippy -j 6 --locked --all-targets -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>SUMMARY.md can quote what the process waited on in the slow runs; at least one test in `tests/quit.rs` failed before the fix and passes after it; quitting with blocked reads, loader and poll ends the process; writes finish before every exit path; the after-runs of the harness show no unattributed slow quit.</done>
</task>

<task type="auto">
  <name>Task 3: Combined checks, numbers against 2.7.0, and the record</name>
  <files>docs/ARCHITECTURE.md, docs/DEVELOPMENT.md, .planning/codebase/ARCHITECTURE.md</files>
  <action>
1. Full suite once: `cargo test --locked --no-fail-fast`, raw output into `$SCRATCH`. Sum all `test result:` lines and compare their number with the 69 and 71 of the two branches, so a missing test binary shows. `launcher_caps`, `launcher_reconcile` and `launcher_stop` must pass in this run. On any failure rerun just those tests and report both results verbatim with the load average; do not call one flaky without a cause, and fix it when the cause is in this code or in the test. Should the box be too loaded for one run, split by test binary, but run everything.

2. Clippy with `-D warnings` for the host and the three cross targets, and `cargo fmt --check`. Remove a dependency that became unused.

3. Release build, then timings against `$SCRATCH/gsdmm-270` (check that it equals the installed 2.7.0), alternating, at least 6 runs each, load average per run. Base the script on `$SCRATCH/walltime.py`: first frame, launch target loaded, all loaded, `q` to process end by pid. Report median and range. Fix its handling of ignored keys; the numbers of the two earlier summaries are not comparable at another load, so compare columns within this run.

4. Parses of an untouched project in 30 s: a scratch project in a scratch registry, counting with strace how often its `STATE.md` is opened in a 30 s window after loading settled, three windows, expect 0. Positive control in the same run: one real edit gives at least 1. Without that control a 0 proves nothing.

5. Idle CPU with all 25 projects: user plus system time of the app and of its children from `/proc`, 30 s windows starting 20 s after loading ended, merged build and 2.7.0 alternating, as a share of one core.

6. In the running app, scripted with pane captures:
   - keys move the selection and open a project while the footer still counts loading projects;
   - `Updated:` never shows from the start until 10 s after the last project loaded. Other agents may really change a managed project meanwhile: check the named project's file times before calling one wrong;
   - a real edit in a scratch project shows up, with the time it took;
   - an edit made during startup is not lost: at least 10 starts, the edit at different delays from 0 to about 1 s after the start, and the final screen shows the edited value every time;
   - quitting right after changing a setting in the scratch project leaves the new value on disk.
   A failure here is a bug to fix in this task, with a test where one is possible, and the affected checks are repeated.

7. Read the docs once more against the code (startup, data flow, concurrency, UI-thread and exit sections; the guard's scope in `docs/DEVELOPMENT.md`) and correct what is stale.

8. Write SUMMARY.md (path below), brief: merge commit sha and parents; one line per risky spot of R1 with how it was resolved; the cause of the slow quit, the evidence and what stays unproven; quit times before and after; the timing table with load averages; parses and CPU; live checks; test totals with every failure verbatim; deviations and inferred decisions; open items (also: which open items of the two earlier summaries are closed now). Commit everything else. SUMMARY.md and this task's row in `.planning/STATE.md` belong to the orchestrator's docs commit unless your instructions say otherwise; nothing else may be left in `git status`. End your own tmux servers and leave no process of yours running.
  </action>
  <verify>
    <automated>rtk bypass nice cargo test -j 6 --locked --no-fail-fast</automated>
    <automated>nice cargo clippy -j 6 --locked --all-targets -- -D warnings && cargo fmt --check</automated>
    <automated>for t in x86_64-pc-windows-gnu aarch64-apple-darwin x86_64-apple-darwin; do nice cargo clippy -j 6 --locked --target "$t" --all-targets -- -D warnings || exit 1; done</automated>
    <automated>nice cargo build -j 6 --locked --release && ./target/release/gsd-meta-manager --version</automated>
    <automated>test -s .planning/quick/261222-pum-merge-quick-ui-decoupling-into-the-stage/261222-pum-SUMMARY.md</automated>
  </verify>
  <done>Every check of R3 has a result in SUMMARY.md with its load average; the suite, four clippy runs and fmt pass or their failures are quoted; the live checks pass; only the orchestrator's docs files are uncommitted.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| managed project files → background reads and loader | names, contents and file types (named pipes included) come from agents and third parties |
| background threads → UI state and registry | answers arrive late and may describe a project that is gone |
| process exit → files being written | registry, queue and settings are written while the user quits |
| test harness → the user's real environment | runs start next to live instances and real projects |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-pum-01 | Tampering | exit during a write (`src/main.rs`, `src/tui.rs`) | high | mitigate | Every exit path waits for a running write; `q` waits for all queued ones; tested at process and library level |
| T-pum-02 | Denial of service | a project file that blocks a read forever | medium | mitigate | Reads and the loader run on detached threads that never hold the exit; tested with named pipes |
| T-pum-03 | Tampering | startup pruning of config.json | high | mitigate | Write lane, `update_config` on the file as it is on disk, only while the entry has the probed path; the existing re-registration test stays |
| T-pum-04 | Spoofing | late state shown under a re-registered alias | medium | mitigate | `is_registered_at` on every loader answer; removal during a read is tested |
| T-pum-05 | Tampering | change between parse and watch is lost | medium | mitigate | Watch requested before the read, worker checks for changes since the request; held-back-read test and live runs |
| T-pum-06 | Information disclosure / Tampering | measurement runs near the real config and token | high | mitigate | Scratch registry and XDG directories, private tmux server, pid from the own pane, edits only in scratch projects |
| T-pum-SC | Tampering | package installs | low | accept | No dependency is added; every build runs with `--locked` |
</threat_model>

<verification>
- `git log --graph --oneline -15` shows the merge with both parents; every commit since 26760e5d carries the two trailer lines.
- `src/main.rs` between `App::new` and the first draw reads no project file; an strace of one start confirms it.
- The guard fails on a call planted in `src/startup.rs` and in `src/loader.rs`.
- At least one test in `tests/quit.rs` was seen failing before the fix.
</verification>

<success_criteria>
- R1 to R4 hold, each backed by a test or a measurement named in SUMMARY.md.
- First frame and loading stay as fast as on the startup branch relative to 2.7.0, and an idle app re-parses nothing, as on the decoupling branch.
- `q` ends the process promptly in every tested situation, with no write lost.
</success_criteria>

<output>
Create `.planning/quick/261222-pum-merge-quick-ui-decoupling-into-the-stage/261222-pum-SUMMARY.md` when done
</output>
