---
quick_id: 261222-tub
mode: quick-batch
phase: quick-261222-tub
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/app.rs
  - src/ui/screens/mod.rs
  - .planning/todos/completed/2026-10-28-launcher-marker-scan-in-flight-flag.md
files_deleted:
  - .planning/todos/pending/2026-10-28-launcher-marker-scan-in-flight-flag.md
autonomous: true
requirements: [QUICK-261222-tub]
must_haves:
  truths:
    - "While a launcher-marker scan has not answered, further slow ticks start no second one; a test fails when the guard is removed"
    - "While the Driver tab's run listing of a project is still running, further slow ticks start no second one for that project"
    - "A listing that ends in any way, also by a panic, lets the next slow tick list again"
    - "A listing the user or a file event asks for is never dropped"
    - "The todo is in completed/ and no longer in pending/"
  artifacts:
    - path: src/app.rs
      provides: "the guard in rescan_driver_tab_if_open and the slow-tick tests"
      contains: "the_slow_tick_starts_no_scan_while_its_last_one_runs"
    - path: src/ui/screens/mod.rs
      provides: "ProjectViewCache::launcher_listing, held by every running listing"
      contains: "launcher_listing"
  key_links:
    - from: src/app.rs
      to: src/ui/screens/mod.rs
      via: "rescan_driver_tab_if_open looks at the project's launcher_listing before it calls schedule_launcher_refresh"
      pattern: "launcher_listing"
---

<objective>
Prove that the launcher-marker scan cannot pile up, close its todo, and guard the one periodic scan
that still can: the Driver tab's run listing.

Purpose: a disk that does not answer must cost one waiting thread per scan, not one every five seconds.
Output: two tests, one small fix, the todo in `completed/`.

**What planning found (at e1145cae)**

`2ad862d4` (part of 261222-pum) already added `App::marker_scan_in_flight`. The flag is set together with
the thread, the thread always answers (`catch_unwind`), and the `LauncherMarkersRescanned` handler clears
it first. So the marker scan needs no code. Its test is not a proof, though:
`launcher_marker_the_slow_tick_scans_only_with_the_flag_on` stops at the first answer it sees, so
it can pass without the guard.

The "slow tick" is every 20th `Action::Tick`, about 5 s. Everything that repeats on a tick or a timer:

| Periodic work | Where | Runs on | Guard | Verdict |
|---|---|---|---|---|
| Session poll (slow tick, once at startup) | `App::poll_sessions`, app.rs:2742 | own thread | `session_poll_in_flight`, cleared by `SessionsDetected` | guarded, no test: Task 1 |
| Launcher markers (slow tick) | `App::scan_launcher_markers`, app.rs:2763 | own thread | `marker_scan_in_flight`, cleared by `LauncherMarkersRescanned` | guarded, weak test: Task 1 |
| **Driver tab run listing (slow tick, tab open)** | `App::rescan_driver_tab_if_open`, app.rs:1274, calls `schedule_launcher_refresh`, mod.rs:1806 | own thread | **none** | **fix: Task 2** |
| Agents scan (slow tick) | app.rs:2979 | own thread | `ctx.agents_scan_in_flight`, cleared by `AgentsScanned` | guarded, tested |
| Registry reload (slow tick) | `App::reload_config_if_changed`, app.rs:2791 | write lane | `background.is_running(RELOAD)` | guarded, no test: Task 1 |
| Session locations (after each poll answer) | `App::dispatch_session_locations`, app.rs:2722 | own thread | `session_locations.in_flight` | guarded, tested |
| Auto-registration (after each poll answer) | `App::auto_register_new_sessions_using`, app.rs:2836 | write lane | `background.is_running(REGISTER)` | guarded |
| Delayed re-parse (every tick), owner-age sweep (hourly) | app.rs:1181, app.rs:1215 | loader, 2 to 4 fixed threads | `loader::Queue`: one job per project, further requests become one more | guarded, tested |
| Look at settled files (after a re-parse answer) | `settle_pending::on_refresh` | own thread | at most one per answer, and a project has one parse at a time | no change |
| Prune of the maps, settle expiry, heartbeat redraw, install line, redraw timer | tick block, main_loop.rs | UI thread, memory only | starts nothing | no change |
| Tick source | event.rs:65 | one task | channel with one slot | no change |
| Look for missing directories, every 2 s | watcher.rs:76 | inside the one watcher thread | the next look starts after the last one | no change |
| One-off viewer tail, every 250 ms | `oneoff_tail_loop`, app.rs:841 | one thread per open viewer | reads and then sleeps in the same loop | no change |
| Launcher monitor and `driverctl serve` ticker | run.rs `wait_ticking`, serve.rs `ticker` | inside their own loop | the next read starts after the last one | no change |

Not periodic, so not part of this item: reads started by a key, by a file event or once at startup.

**Execution rules (binding)**
- Work in the worktree you were given; paths are relative to its root. Run unattended and mark inferred
  decisions in SUMMARY.md.
- The box is busy: `nice`, `cargo -j 6` at most. Targeted tests only; the coordinator runs the full suite and
  the cross-target clippy once at the end. An `rtk` hook filters output: use `rtk bypass <cmd>` when a check
  depends on raw output. Never skip or weaken a test.
- Real-app checks only in a private tmux server with a scratch `--config`. Never touch running
  gsd-meta-manager processes, the user's real config or `~/.cargo/bin`.
- Windows and macOS must stay clippy-clean: the new code and tests need no `cfg` gate; do not add one.
- US spelling. No version bump, tag, push or publish.
- Commits: conventional, `git commit -- <paths>`, never `git add -A` (`git add <path>` a new file first), each
  ending with these two lines:
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd`
- Do not edit `.planning/STATE.md`; the coordinator owns it. Say in SUMMARY.md that its "Pending Todos" list
  still has the line of this todo.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@CLAUDE.md
@.planning/todos/pending/2026-10-28-launcher-marker-scan-in-flight-flag.md

`src/app.rs` and `src/ui/screens/mod.rs` are huge: use grep and ranged reads. Anchors at e1145cae:

- app.rs: `rescan_driver_tab_if_open` 1262-1291; the slow-tick block 2923-3022; handlers `SessionsDetected` 3233,
  `LauncherMarkersRescanned` 3363, `AgentsScanned` 3379, `LauncherRunsRefreshed` 3818.
- app.rs tests: `obs_app` 5122, `app_on_the_driver_tab` 5358 (project `OBS_ALIAS`, Driver tab on top),
  `launcher_listing_reported` 5556, `launcher_project` 7003, the way to force a slow tick (set
  `session_poll_counter` to 19, then one `Action::Tick`) 8646. `App::new_for_test` has the experimental flag on
  and a config path that does not exist.
- mod.rs: `ProjectViewCache` 1015 (derives `Default` only; every literal of it ends in `..default()`),
  `launcher_listed` 1229, `schedule_launcher_refresh` 1806-1888.
- background.rs: `spawn_detached` 128. A closure whose thread cannot be started is dropped.
- `Action::name()` gives the variant's name, and for `BackgroundDone` the name of the job ("reload registry").
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Prove the guards of the slow tick and close the todo</name>
  <files>src/app.rs, .planning/todos/pending/2026-10-28-launcher-marker-scan-in-flight-flag.md, .planning/todos/completed/2026-10-28-launcher-marker-scan-in-flight-flag.md</files>
  <behavior>
    - Three slow ticks without an applied answer start each scan exactly once: session poll, launcher markers, agents scan, registry reload.
    - After the answers were applied, one more slow tick starts each of them again. An empty marker map clears the flag too.
  </behavior>
  <action>
Add one tokio test, `the_slow_tick_starts_no_scan_while_its_last_one_runs`, next to `launcher_marker_the_slow_tick_scans_only_with_the_flag_on`. It runs the real scans and presets no flag: a flag is cleared only when its answer is applied, so an answer that waits in the channel stands for a scan that has not answered.

1. Build the app with `obs_app` on a temp directory. Force three slow ticks in a row and apply nothing.
2. Collect the names of the actions that arrive (`Action::name`) until each of `SessionsDetected`, `LauncherMarkersRescanned`, `AgentsScanned` and `reload registry` was seen, at most 20 s. Go on collecting for another 500 ms, so that a second answer has time to arrive. Sort the names and compare the whole list with those four names, once each. Comparing the whole list means that a scan added to the block later without a guard fails here too.
3. Apply an empty `LauncherMarkersRescanned`, an empty `AgentsScanned`, a `SessionsDetected` with no sessions, and the collected `BackgroundDone`. Never apply the real `SessionsDetected` answer: it holds the sessions of this machine, and its handler would register their projects.
4. Force one more slow tick and wait, at most 20 s, until all four names were seen again. Skip `SessionLocationsResolved` here; the applied `SessionsDetected` causes it.

Write the collecting as a small helper inside the test, since steps 2 and 4 both need it.

The test must pass on the unchanged code. Then prove that it can fail: take the guard out of `scan_launcher_markers`, `poll_sessions`, the agents scan and `reload_config_if_changed` in one temporary edit, run the test once, and see all four names more than once in the failure message. Restore the four guards and check with `git diff` that only the test remains. Put the failure message in SUMMARY.md.

Commit the test as `test(ui): prove that a slow tick starts no scan that still runs`.

Then close the todo the way this repository does it (precedent: e54dae09): `git mv` the file from `pending/` to `completed/`, and add `completed: <today>` and `status: completed` at the end of its frontmatter. Add a `resolved_by:` line that names 2ad862d4 (quick 261222-pum) for the flag and quick 261222-tub for the test. The flag is a private field of `App`, not of `AppContext` as the todo proposed; say so in one sentence under a `## Resolution` heading. Commit both paths as `docs(todos): complete the launcher-marker in-flight flag`.
  </action>
  <verify>
    <automated>log=$(mktemp) && rtk bypass nice cargo test -j 6 --locked --lib slow_tick >"$log" 2>&1 && rtk bypass grep -c 'the_slow_tick_starts_no_scan_while_its_last_one_runs ... ok' "$log"  # [HEAD=0 EXPECT==1]</automated>
    <automated>test ! -e .planning/todos/pending/2026-10-28-launcher-marker-scan-in-flight-flag.md && rtk bypass grep -c '^status: completed' .planning/todos/completed/2026-10-28-launcher-marker-scan-in-flight-flag.md  # [HEAD=0 EXPECT==1]</automated>
  </verify>
  <done>The test passes with the four guards and failed without them, naming all four scans. No production code changed. The todo is in `completed/` only. Two commits are made.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: One run listing at a time for the open Driver tab</name>
  <files>src/app.rs, src/ui/screens/mod.rs</files>
  <behavior>
    - While a listing of the shown project runs, slow ticks start no other one for it.
    - When that listing has ended, the next slow tick lists again.
    - `schedule_launcher_refresh` marks the listing as running for as long as its thread runs, and no longer.
    - Opening the tab, a file event and the end of an action still always start a listing.
  </behavior>
  <action>
Why not another flag that a handler clears: `LauncherRunsRefreshed` replaces the shown runs, so an empty answer after a panic would claim that there are none, and without an answer the flag would stick. So the running thread itself is the mark.

1. Field. Add `launcher_listing: std::sync::Weak<()>`, `pub(crate)`, to `ProjectViewCache` beside `launcher_listed`. Its doc comment: every running listing of this project holds the other end, which goes away with the thread however that ends, so the mark cannot stick. It is per project, so a project on a dead disk does not stop the listing of another one.

2. Red. Extend the Task 1 test: build the app with `launcher_project` and `app_on_the_driver_tab` instead of `obs_app`, and before the first slow tick store the weak end of an `Arc` that the test holds in the project's `launcher_listing`. That stands for a listing that hangs. Step 2 still expects exactly the four names. Drop the `Arc` before step 4, and expect `LauncherRunsRefreshed` there as a fifth name. Run it: it must fail in step 2 because `LauncherRunsRefreshed` arrived three times. Keep that message for SUMMARY.md.

3. Mark. In `schedule_launcher_refresh`, after the check for the event channel, take the project's cache entry (create it when it is missing; the answer's handler does the same). Take the strong end of `launcher_listing`, or a new `Arc` when no listing runs, store its weak end in the field and move the strong one into the thread's closure. All listings that run at once share it. Hold it until the closure's end with a named binding such as `let _running = listing;`. A plain `let _ = listing;` does not capture the value, and the mark would be gone before the thread starts.

4. Guard. In `rescan_driver_tab_if_open`, return before `schedule_launcher_refresh` when the strong count of the project's `launcher_listing` is above zero. The guard stands only there. The other callers list because something has just changed, and a listing that is already running may have read the old state.

5. A test that the thread really holds the mark, `a_running_listing_is_marked_until_its_thread_ends`: call `schedule_launcher_refresh` until the strong count was seen above zero right after a call, at most 20 s; then wait, at most 20 s, until it is zero. A repeated try and not a single one, because a listing of one small run can end before the test looks.

6. Correct the doc comments of `rescan_driver_tab_if_open` and `schedule_launcher_refresh`: the first gets one sentence on skipping the tick while a listing runs, the second one on the mark.

Commit test and fix together as `fix(ui): list the Driver tab's runs one at a time on the slow tick`. The body says what happened before: with the tab open on a disk that does not answer, a new waiting thread every five seconds.
  </action>
  <verify>
    <automated>log=$(mktemp) && rtk bypass nice cargo test -j 6 --locked --lib app:: >"$log" 2>&1 && rtk bypass grep -cE '(the_slow_tick_starts_no_scan_while_its_last_one_runs|a_running_listing_is_marked_until_its_thread_ends) ... ok' "$log"  # [HEAD=0 EXPECT==2]</automated>
    <automated>rtk bypass nice cargo test -j 6 --locked --lib ui::screens::driver</automated>
    <automated>rtk bypass nice cargo clippy -j 6 --locked --lib --tests -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>The extended test failed before the guard and passes with it. The second test passes. All `app::` and Driver tab tests pass unchanged. Clippy and fmt are clean on the host. One commit is made and `git status` is clean.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| registered project's disk → TUI | A project directory can be on a slow, hung or hostile mount (NFS, FUSE) |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261222-tub-01 | Denial of service | `rescan_driver_tab_if_open` | medium | mitigate | Task 2: no new listing on the tick while one of the project runs |
| T-261222-tub-02 | Denial of service | `scan_launcher_markers` | medium | mitigate | Guard present since 2ad862d4; Task 1 pins it with a test that fails without it |
| T-261222-tub-03 | Denial of service | a listing mark that never clears, so the tab freezes | low | mitigate | Task 2: the thread owns the mark, so a panic or a failed thread start clears it |

No package is installed.
</threat_model>

<verification>
- The verify commands of both tasks.
- `git diff e1145cae -- src` shows production changes only in `rescan_driver_tab_if_open`, `schedule_launcher_refresh` and the new field.
- The full suite and the cross-target clippy are the coordinator's.
</verification>

<success_criteria>
- Every periodic scan in the table has a guard or cannot overlap by construction.
- The two failure messages (guards removed; listing without a guard) are in SUMMARY.md.
- The todo is closed.
</success_criteria>

<output>
Create `.planning/quick/261222-tub-launcher-marker-scan-in-flight-flag-todo-planning-todos-pend/261222-tub-SUMMARY.md` when done
</output>
