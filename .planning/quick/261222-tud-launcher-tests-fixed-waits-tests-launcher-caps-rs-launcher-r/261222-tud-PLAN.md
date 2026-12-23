---
phase: quick-261222-tud
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - tests/launcher_support/mod.rs
  - tests/launcher_stop.rs
  - tests/launcher_reconcile.rs
  - tests/launcher_caps.rs
autonomous: true
requirements: [R1, R2, R3]

must_haves:
  truths:
    - "With one CPU or less for all of them, where the three suites fail today with `the launcher never reached its driver`, all 32 tests pass three times in a row (R1, R3)."
    - "A test waits for what it needs to see: the driver's start, a log line, an answer, a process that is gone. The deadline only ends a hang (R1)."
    - "When the launcher ends before its driver started, the test fails at once and shows what the launcher printed (R1)."
    - "`a_tripped_run_denies_every_later_dispatch_before_the_scope_has_exited` no longer needs the driver to start within the 3 s cap (R1)."
    - "The check that an unchanged file adds no gap round proves that two later scans read that file, instead of sleeping 4.5 s and hoping they ran (R2)."
    - "No assertion was removed; the changed ones are the three named in Task 2, each at least as strict about what the launcher did (R2)."
  artifacts:
    - path: tests/launcher_support/mod.rs
      provides: "The one deadline for these tests and the wait for the driver's start that also notices a launcher that has ended"
      contains: "fn wait_for_driver"
    - path: tests/launcher_caps.rs
      provides: "Scope stop held back until the gate has answered; gap rescans proven by a second phase's rounds"
  key_links:
    - from: tests/launcher_caps.rs
      to: tests/launcher_support/mod.rs
      via: "wait_for_driver(&mut launcher) and DEADLINE"
      pattern: "wait_for_driver"
    - from: tests/launcher_reconcile.rs
      to: tests/launcher_support/mod.rs
      via: "wait_for_driver(&mut launcher) and DEADLINE"
      pattern: "wait_for_driver"
    - from: tests/launcher_stop.rs
      to: tests/launcher_support/mod.rs
      via: "wait_for_driver(&mut launcher) and DEADLINE"
      pattern: "wait_for_driver"
---

<objective>
Make `tests/launcher_caps.rs`, `tests/launcher_reconcile.rs` and `tests/launcher_stop.rs` independent of
how busy the machine is, without asserting less.

Purpose: 11 of these tests failed at load about 190 on 14 cores although the launcher did nothing wrong.
Output: a shared start wait in `tests/launcher_support/mod.rs`, the three suites on it, and a before/after
run with little CPU as evidence.

**Requirements:** R1 wait for the observed condition under a generous deadline. R2 weaken no assertion;
anchor the checks that something does not happen. R3 prove it with little CPU, bounded to what the shared
machine tolerates.

**Binding rules**
- Run unattended; mark inferred decisions in SUMMARY.md. Work in your worktree. Tests only: nothing under `src/` changes, no launcher budget is touched, no test is skipped or ignored.
- The machine is busy: `nice`, `cargo -j 6` at most. Only the three suites here; the coordinator runs the full suite and the cross targets. An `rtk` hook strips output, so use `rtk bypass <cmd>` whenever a check reads raw output.
- Commits: `git commit -- <paths>`, conventional (`test(261222-tud): ...`), never `git add -A`, no push. Each ends with these two lines:
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd`
- Never touch running gsd-meta-manager processes, the real config or `~/.cargo/bin`. US spelling.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@CLAUDE.md
@tests/launcher_support/mod.rs
@tests/launcher_stop.rs
@tests/launcher_reconcile.rs
@tests/launcher_caps.rs

These suites do not use `tests/common`; their shared helper is `tests/launcher_support/mod.rs`, which seven
other test files include too. Add to it, change nothing that is there.

**What failed.** Ten tests stopped at the 10 s wait and one at the 15 s wait for the scenario's `started`
file. LOG.md already had `RUN | launch | n=1`, so the launcher was fine and only its driver was not up yet.

**A longer wait alone does not fix `a_tripped_run_denies_...`.** It gives the launcher `--cap-minutes 0.05`,
3 s counted from the spawn of the driver (`CapMonitor::new` in `src/launcher/run.rs`). When the chain of
shims needs longer than the first tick after 3 s, the cap trips first, the fake `systemctl stop` sends
SIGTERM to shims that do not ignore it yet, and the driver never starts.

**Launcher facts the tasks rely on**
- `wait_ticking` scans about every 2 s (`TICK`). One tick reads all `*-VERIFICATION.md` files, sorted by path, and judges them in one call (`scan_verifications`, `observe_verifications`). A file with a known digest leaves no trace, so a scan that changed nothing cannot be seen directly.
- On a tripped cap the order is: gate denies, `cap-tripped` is logged, then `systemctl --user stop <scope>` with 60 s, then 5 s for the child, then SIGKILL (`Containment::stop`).
- A driver start after the trip only adds a `RUN | start` line; status and reason stay as the trip recorded them.
- `record_active_seconds` shows minutes as `(secs / 60 * 10).round() / 10`. The last write comes after the scope stop, so it is never below the value at the trip.

**Which waits stay.** The 0.1 s polls in scenarios and shims, and the fake `systemctl stop`'s 15 s (it stands
for `TimeoutStopSec=15`). `wait_with_output` and `Fixture::launch` have no time limit.
</context>

<tasks>

<task type="tracer">
  <name>Task 1: Show the failure with little CPU, then wait for the driver's start in the stop and reconcile suites</name>
  <files>tests/launcher_support/mod.rs, tests/launcher_stop.rs, tests/launcher_reconcile.rs</files>
  <action>
**First the control, before any edit.** Build the three suites with `nice cargo test --locked -j 6 --no-run --test launcher_caps --test launcher_reconcile --test launcher_stop`. Then run them in a scope of their own that gets little CPU. This starves only the tests and puts no extra load on the machine:

`systemd-run --user --scope --quiet -p CPUQuota=<Q>% -- cargo test --locked --no-fail-fast --test launcher_caps --test launcher_reconcile --test launcher_stop -- --test-threads=14`

`--test-threads=14` is needed: Rust's test runner reads the quota and would otherwise run one test at a time. Start with Q=100 (14 tests on one CPU is about what load 190 on 14 cores was) and go on with 50, 30, 20 until at least one test fails with "never reached its driver" or "the second launch never started". Keep that Q for every later run. Save the raw output of each run, with `uptime` before it, in your scratchpad under `tud/`. Run them in the background when they may take longer than the tool's limit. A failing run is the expected result here; if no Q fails, go down to 10 and record what you saw.

**`tests/launcher_support/mod.rs`, two additions (R1).**
- `pub const DEADLINE: Duration`, 120 s, next to `wait_until`. Its comment says that it is how long a test waits for something that must happen, that it only ends a hang, and that a check that something does not happen must not use it.
- `Fixture::wait_for_driver(&self, launcher: &mut Child)`: polls until `scenario_started()` holds or the launcher has exited, for at most `DEADLINE`. After an exit it looks for the start once more, because a short scenario can start and end between two polls. Without a start it panics with "the launcher never reached its driver", whether and how the launcher ended, its stderr, and LOG.md. Before it reads stderr it ends the launcher and calls `kill_fixture_processes()`, so that no leftover holding the pipe can block the read.

**`tests/launcher_stop.rs`.** Both start waits become `wait_for_driver`; the wait for the orphaned driver to be gone gets `DEADLINE`. In `stop_signals_the_launcher_which_records_stop_user` the scenario must not end by itself, so its 60 s sleep becomes 600 s, as `tests/launcher_degraded.rs` already does. That is longer than every deadline and still ends if the test process is killed.

**`tests/launcher_reconcile.rs`.** Both start waits become `wait_for_driver` (the launcher in `pause_mid_dispatch` becomes `mut`). `finish` loses its `within` parameter and uses `DEADLINE`; the wait after the kill in `crash_first_launch` gets `DEADLINE` too. Drop the `Duration` imports that are no longer used.

Every assertion after a wait stays as it is. Commit the three files.
  </action>
  <verify>
    <automated>nice cargo test --locked -j 6 --no-fail-fast --test launcher_stop --test launcher_reconcile</automated>
    <automated>systemd-run --user --scope --quiet -p CPUQuota=${Q}% -- cargo test --locked --no-fail-fast --test launcher_stop --test launcher_reconcile -- --test-threads=14</automated>
    <automated>test "$(cat tests/launcher_stop.rs tests/launcher_reconcile.rs | grep -cE 'Duration::from_secs\((10|15|20|30)\)|thread::sleep|sleep 60([^0]|$)')" -eq 0 # [HEAD=10 EXPECT==0 @e1145cae]</automated>
  </verify>
  <done>The control at Q shows the recorded failure on the untouched tree and its output is saved. The 12 tests of the stop and reconcile suites pass at the same Q and without a quota. A launcher that ends early fails the test at once with its own stderr: seen by hand once, with a temporary bad launch argument that is not committed.</done>
</task>

<task type="auto">
  <name>Task 2: The caps suite: hold the stop back, prove the rescans, and run all three with little CPU</name>
  <files>tests/launcher_caps.rs</files>
  <action>
**Plain waits (R1).** The start waits in the gap test, the tripped test and the fresh-exit test become `wait_for_driver` (each `launcher` becomes `mut`). The waits for `gap-observed` and `cap-tripped` get `DEADLINE`. The 60 s sleeps in the wall-clock and the fresh-exit scenario become 600 s. The shell loop in `a_gaps_found_file_present_at_launch_is_counted_on_the_first_tick` goes from 150 to 1200 rounds of 0.1 s, the same length as `DEADLINE`; say so next to it.

**`ask_gate`.** Two changes. It writes the request under another name and renames it to `gate_<n>.json`, because the relay takes the file as soon as it exists and could read it half written. It waits up to `DEADLINE` for `gate_<n>.done`, but stops waiting when `any_driver_alive()` is false, and then asserts that the answer exists.

**`a_tripped_run_denies_every_later_dispatch_before_the_scope_has_exited`.** Tie the scope stop to what the test has seen. A helper in this file renames the fixture's `systemctl` shim to `systemctl-real` in the same directory and puts a small `systemctl` in its place: for the verb `stop` it waits while a marker file exists in that directory, then it execs the real shim with the same arguments (the real one finds its pid files through the directory of `$0`, so that keeps working). The test creates the marker before the launch, waits for the driver, waits for `cap-tripped`, asks the gate, checks the denial, and only then removes the marker. So it does not matter any more whether the cap trips before or after the driver is up. The limit that remains is the launcher's own 60 s for the stop. Keep the `trap '' TERM` and all assertions: after the release the stop still meets a driver that ignores SIGTERM. Correct the comment that describes the old mechanism.

**The rescan check in the gap test (R2).** This is a check that something does not happen, so a longer wait would prove nothing and the 4.5 s sleep proves nothing on a busy machine, where no scan may have run. Replace the sleep with two scans that can be seen: give `write_gaps` a phase number, write round 1 for phase 2, wait for `RUN | gap-observed | phase=2 | count=1 |`, write round 2 for phase 2, wait for its `count=2`. The scan that logs either line has judged the unchanged phase 1 file in the same call, before it. Two scans are what 4.5 s covered on an idle machine. Then assert that phase 1 still has exactly 3 `gap-observed` lines and that there are 5 in all. Phase 2 stays below every limit (cap 2 denies at 3 and kills at 4), and the dispatch that names phase 2 is asked before these rounds, so the rest of the test is unaffected. Explain the anchor in the comment.

**`wall_clock_cap_kills_the_scope` (R2, inferred decision, record it).** The two literals `used=0.1` are a hidden limit: they hold only while the run, with the scope stop, stays under 9 s, although the test itself allows up to 30 s. Compare with the measured time instead. `state["caps"]["wall_clock_min"]["used"]` must equal the recorded `active_seconds` in the display form given above. The `used` in the `cap-tripped` line, parsed as a number, must be at least 0.1 and at most that value; the rest of the line is checked literally as now. For a run under 9 s both are exactly 0.1, as today. The range `3.0..30.0` stays as it is: it says how fast the cap must act.

**Then all three suites at the Q of Task 1**, three times in a row, and once without a quota, each saved with `uptime`. All 32 tests must pass every time. If one fails, find out why before changing anything. If the launcher itself gave up (its 5 s limit per host probe, for example), that is a limit of the product and not of the test: repeat at the next higher Q at which the control also failed, and report both. Do not relax an assertion or a launcher budget to get a pass.

Commit `tests/launcher_caps.rs`. In SUMMARY.md give the control and the runs after the change as a table (Q, load average, passed, failed, seconds per suite), and list every `assert` line that changed with the reason.
  </action>
  <verify>
    <automated>for i in 1 2 3; do systemd-run --user --scope --quiet -p CPUQuota=${Q}% -- cargo test --locked --no-fail-fast --test launcher_caps --test launcher_reconcile --test launcher_stop -- --test-threads=14 || exit 1; done</automated>
    <automated>nice cargo test --locked -j 6 --no-fail-fast --test launcher_caps --test launcher_reconcile --test launcher_stop</automated>
    <automated>nice cargo clippy --locked -j 6 --test launcher_caps --test launcher_reconcile --test launcher_stop -- -D warnings</automated>
    <automated>cargo fmt --check</automated>
    <automated>test "$(grep -cE 'Duration::from_secs\((10|15|20|30)\)|thread::sleep|sleep 60([^0]|$)' tests/launcher_caps.rs)" -eq 0 # [HEAD=9 EXPECT==0 @e1145cae]</automated>
  </verify>
  <done>At the Q where the untouched tree failed, 20 + 7 + 5 tests pass in three runs in a row, and once without a quota. The gap test contains no sleep and names two later scans. `git diff <base of your branch> -- tests/` shows no removed assertion except the ones named above, each with its replacement.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| tests → other processes of the user | the fixture sends signals by recorded pid on a machine with live sessions |
| tests → shared machine | the runs use CPU next to other work |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-tud-01 | Tampering | `wait_for_driver` on its failure path | medium | mitigate | It ends only its own `Child` and calls `kill_fixture_processes()`, which checks each pid's environment for this fixture before it signals |
| T-tud-02 | Denial of service | processes left behind by an aborted test | low | mitigate | Scenarios sleep 600 s instead of forever; the held stop ends when its marker goes, and the marker goes with the fixture's temporary directory |
| T-tud-03 | Denial of service | the runs with little CPU | low | mitigate | A CPU quota of at most one core in a transient scope, no load generator |
| T-tud-04 | Repudiation | a timing fix that hides a launcher fault | high | mitigate | Control run before the change, the list of changed assertions in SUMMARY.md, launcher budgets untouched |
| T-tud-SC | Tampering | package installs | low | accept | No dependency is added; every build runs with `--locked` |
</threat_model>

<verification>
- The saved control shows the recorded failure at Q on the untouched tree; the same command passes three times after the change.
- `git diff --stat <base of your branch>` lists only the four files above and this quick directory.
</verification>

<success_criteria>
- R1 to R3 hold, with the control and the runs after it named in SUMMARY.md.
- On an idle machine the three suites take no longer than before, apart from noise.
</success_criteria>

<output>
Create `.planning/quick/261222-tud-launcher-tests-fixed-waits-tests-launcher-caps-rs-launcher-r/261222-tud-SUMMARY.md` when done
</output>
