---
phase: quick-261222-tud
plan: 01
subsystem: launcher tests
tags: [testing, launcher, flakiness, timing]
requires: []
provides:
  - "Fixture::wait_for_driver and DEADLINE in tests/launcher_support/mod.rs"
  - launcher_caps, launcher_reconcile and launcher_stop wait for what they observe
affects: [tests/launcher_support, tests/launcher_caps.rs, tests/launcher_reconcile.rs, tests/launcher_stop.rs]
tech-stack:
  added: []
  patterns:
    - "One deadline that only ends a hang; a check that something does not happen is anchored to an event that proves the moment has passed"
key-files:
  created: []
  modified:
    - tests/launcher_support/mod.rs
    - tests/launcher_stop.rs
    - tests/launcher_reconcile.rs
    - tests/launcher_caps.rs
decisions:
  - "[inferred] The wall-clock test compares `used` with the recorded active seconds instead of the literal 0.1"
  - "[inferred] The control was repeated at 40, 30, 20 and 10 percent because Q=30 fails only in some runs"
actuals:
  tokens: 5300
  tasks: 2
  commits: 2
plan_head_before: 1d8393dfcb27ccda424a7210df20dd73440294a9
plan_head_after: cace86fe7493d6023a159eb6310c4f75193fc867
requirements-completed: [R1, R2, R3]
status: complete
completed: 2026-12-22
---

# Quick 261222-tud: Launcher tests without fixed waits Summary

The three launcher suites wait for the driver's start, a log line or an answer under one 120 s deadline.
All 32 tests now pass with 10 to 30 % of one CPU, where the untouched tree failed.

## Commits

- `7dc34e91` test(261222-tud): wait for the driver's start, not for ten seconds
- `cace86fe` test(261222-tud): tie the caps suite to what it observes, not to the clock

## Control and runs after the change

Every run with a quota used `--test-threads=14` inside a `CPUQuota=Q%` scope. "Load" is the 1 minute
average when the run started. The machine was shared, so the load differs from run to run.

Untouched tree (`1d8393df`):

| Q | Load | Passed | Failed | caps / reconcile / stop |
|---|------|--------|--------|--------------------------|
| 100 | 164 | 32 | 0 | 26.5 / 3.2 / 0.8 s |
| 50 | 106 | 32 | 0 | 29.0 / 6.1 / 4.5 s |
| 40 | 176 | 32 | 0 | 30.6 / 7.6 / 1.8 s |
| 40 | 63 | 32 | 0 | 32.7 / 7.2 / 1.6 s |
| 30 | 71 | 28 | 4 (caps) | 29.7 / 10.7 / 2.7 s |
| 30 | 105 | 32 | 0 | 36.3 / 14.4 / 3.7 s |
| 30 | 48 | 25 | 7 (reconcile) | 34.9 / 12.8 / 2.3 s |
| 20 | 63 | 29 | 3 (caps) | 33.6 / 15.7 / 3.5 s |
| 10 | 47 | 21 | 11 (4 caps, 7 reconcile) | 142.1 / 11.3 / 11.4 s |

After the change:

| Q | Load | Passed | Failed | caps / reconcile / stop |
|---|------|--------|--------|--------------------------|
| 30 | 55 | 32 | 0 | 34.4 / 10.6 / 2.2 s |
| 30 | 39 | 32 | 0 | 36.7 / 11.9 / 2.7 s |
| 30 | 44 | 32 | 0 | 36.3 / 12.7 / 2.8 s |
| 20 | 37 | 32 | 0 | 43.4 / 16.1 / 3.3 s |
| 20 | 34 | 32 | 0 | 43.0 / 17.1 / 4.0 s |
| 20 | 27 | 32 | 0 | 49.6 / 18.5 / 3.9 s |
| 10 | 43 | 32 | 0 | 81.1 / 35.9 / 8.7 s |
| 100 | 30 | 32 | 0 | 27.0 / 3.2 / 0.8 s |
| none | 69 | 32 | 0 | 35.6 / 6.6 / 2.0 s |
| none | 31 | 32 | 0 | 27.3 / 2.5 / 1.0 s |

- Q=30 is the plan's Q: the first one that failed. It fails only in some runs (2 of 3 controls), so three
  passes there prove little by themselves. The runs at 20 and 10 are the stronger evidence.
- The stop suite never failed in a control run. Its waits changed for the same reason, but its earlier
  failure was not reproduced here.
- At Q=100, before and after take the same time.
- After Task 1 alone, the stop and reconcile suites also passed without a quota at load 311, and at Q=30.

Early exit, seen by hand with a temporary `--cap-minutes nonsense` (not committed): the test failed after
0.21 s with "the launcher never reached its driver: it ended first (exit status: 2)" and the launcher's stderr.

Also green: clippy `-D warnings` for all nine test files that include the helper, `cargo fmt --check`, both
grep gates (0 hits). No process was left behind.

## Changed assertions

Three assertions check something different now:

| Test | Old | New | Reason |
|------|-----|-----|--------|
| `gap_cap_denies_at_limit_plus_one_...` | after a 4.5 s sleep: `gap_lines(&fx.log()).len() == 3` | after two logged rounds of phase 2: phase 1 lines `== 3`, and all gap lines `== 5` | The sleep did not prove that a scan ran; each phase 2 line does |
| `wall_clock_cap_kills_the_scope` | `tripped[0].contains("cap=wall_clock_min \| used=0.1 \| limit=0.05 \| action=kill-scope")` | same text with `used` parsed: it must be in `0.1..=used_final`, and the line must end after `action=kill-scope` | The literal holds only while the run is under 9 s |
| `wall_clock_cap_kills_the_scope` | `state["caps"]["wall_clock_min"]["used"] == 0.1` | `== display_minutes(active_seconds)`, the recorded seconds in the display form | Same; it also ties the shown value to the recorded one |

For a run under 9 s the two wall-clock checks still demand exactly 0.1. For a run between 9 and 30 s they
accept a larger value that matches the measured time, where the old ones failed. That is looser on speed
and intended. `(3.0..30.0).contains(&active)` is unchanged and still limits how late the cap may act.

These `assert!`s are waits; what they wait for is unchanged:

| Where | Old | New |
|-------|-----|-----|
| stop (2), reconcile (2), caps gap and tripped tests | `wait_until(10 s, scenario started)` | `fx.wait_for_driver(&mut launcher)`: panics on the same condition, or at once when the launcher ended |
| caps `a_fresh_exit_...` | `wait_until(15 s, scenario started)`, "the second launch never started" | `fx.wait_for_driver(&mut launcher)`; the `launch_lines == 2` check after it stays |
| caps gap rounds | `wait_until(15 s, gap-observed line)` | the same in `observe_gap_round`, `DEADLINE` |
| caps tripped test | `wait_until(20 s, cap-tripped line)` | the same, `DEADLINE` |
| caps `ask_gate` | `wait_until(10 s, gate_<n>.done)` | waits up to `DEADLINE` or until the driver is gone, then asserts that `gate_<n>.done` exists |
| stop orphan, reconcile kill | `wait_until(10 s, no driver alive)` | the same, `DEADLINE` |
| reconcile `finish` | `wait_until(within, launcher ended)`, 20 or 30 s | the same, `DEADLINE` |

Longer limits mean that a launcher which is only slow (say, 40 s to finish a relaunch) no longer fails
these waits. That is what R1 asks for; how fast the wall-clock cap acts is still checked by the range above.

## Other changes

- `a_tripped_run_denies_...`: a small `systemctl` in front of the shim holds every `stop` until the gate has
  answered. It no longer matters whether the 3 s cap trips before the driver is up. The launcher's own 60 s
  for the stop is the limit that remains.
- `ask_gate` renames the request into place, because the relay could read it half written.
- 60 s sleeps in three scenarios became 600 s; the shell loop in the first-tick test runs 1200 rounds.

## Deviations from Plan

- Extra control runs at 40, 30, 20 and 10 %, and extra runs after the change at 20, 10 and 100 % (see above).
- Builds used `-j 4` instead of `-j 6`, as the batch brief asks.

## Open items

- **A limit of the product, not changed:** two control failures were refusals by the launcher itself:
  `sandbox unavailable: missing bwrap` at Q=30 (`a_dying_driver_without_run_end_is_crashed`) and
  `missing user-systemd` at Q=10 (`exhausted_wall_clock_refuses_the_launch`). The host probes in
  `src/launcher/host.rs` give up after 5 s (`PROBE_BUDGET`), and a probe that gave up counts as a missing
  tool. It did not happen in the 7 runs at 30 % or less after the change, but it still can on a starved
  machine. The message also misleads a user: a probe that timed out is not a missing tool.
- `wait_with_output` and `Fixture::launch` have no time limit, as the plan states.
- The musk ledger was not written (batch brief).

## Self-Check: PASSED

Both commits are ancestors of HEAD. Only the four test files changed.
