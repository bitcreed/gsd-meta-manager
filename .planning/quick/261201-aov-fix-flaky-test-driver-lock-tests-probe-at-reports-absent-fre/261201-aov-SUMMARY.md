---
quick_id: 261201-aov
phase: quick-261201-aov
plan: 01
status: complete
subsystem: driver/lock, ui/driver_run (tests and docs only)
commits: 3
plan_head_before: 4694b990816e1da4f66e56c89f06b08f0d67b336
plan_head_after: 23f99d32
key-files:
  modified:
    - src/driver/lock.rs
    - src/ui/screens/driver_run.rs
actuals:
  tasks: 3
  commits: 3
---

# Quick 261201-aov: fix flaky driver::lock probe_at_reports_absent_free_and_held

One-liner: the test now waits out the fork-to-exec window (cfg(test) `probe_after_release` + `acquire_at_with_retry`); the sibling driver_run test gets the same wait; lock.rs docs corrected; no production code changed.

BASE = `4694b990816e1da4f66e56c89f06b08f0d67b336`. Worktree branch `worktree-agent-aef19b0b396b2b44e`.

## Commits

- `cd30de08` fix(quick-261201-aov): wait out a sibling fork's copy of the lock in probe_at_reports_absent_free_and_held (src/driver/lock.rs)
- `1d10a45c` fix(quick-261201-aov): wait for the release in the driver_run stale/crashed test (src/ui/screens/driver_run.rs)
- `23f99d32` docs(quick-261201-aov): name the fork-to-exec window in lock.rs's release claims (src/driver/lock.rs)

## Root cause

When a sibling libtest thread spawns a process, the forked child holds a copy of every open descriptor, the RunLock's and a probe's included. `O_CLOEXEC` closes the copy at the child's exec, not before. `flock` state lives on the open file description, so a guard dropped (or a Free probe's shared hold released) inside that window stays held until the child execs. S1 = post-drop probe reads Held; S2 = the acquire after a Free probe is refused. Plan hypothesis confirmed by measurement; the test was the wrong side (I-aov-1). No deviation from the plan's hypothesis.

## Measurements (log dir `/tmp/claude-1000/aov/sS4l`, BIN = lib unit-test binary)

Amplifier = the real test body called N times under `catch_unwind`, with W threads looping `Command::new("true").status()`. Command: `AOV_W=<w> AOV_N=<n> BIN --exact <test> --nocapture`.

| Measurement | Before (untouched tree) | After |
|---|---|---|
| Target test alone, 200 runs | 0/200 | 0/200 (two separate 200-run loops, 0 each) |
| driver_run stale/crashed test alone, 200 runs | not measured | 0/200 |
| Target amplifier N=2000 W=4 | S1=551 S2=53 S3=0 | S1=0 S2=0 S3=0 |
| Target amplifier N=2000 W=0 | 0 | 0 |
| driver_run amplifier N=2000 W=4 | 16 stale failures, S3=0 (N=500: 1) | 0, S3=0 |
| driver_run amplifier N=2000 W=0 | 0 (N=500) | 0 |
| Full lib, 20 runs, `taskset -c 0-3 BIN --test-threads=16` | 0 runs where the target or driver_run test failed; 2 of 20 runs failed on an unrelated test (below) | 20/20 runs green (3946 passed) |

Decision gate outcome: W=4 gave S1+S2 >= 1, W=0 gave 0, S3 = 0, so the fix went ahead; the `pre_exec` storm variant and larger N were not needed (the driver_run test needed N=2000 to show a convincing count).

The alone loop being 0/200 before the fix is expected: a lone test has no sibling thread that spawns. The full-suite loop did not reproduce the target this time (best effort, as planned); the amplifier is the statistical before/after proof.

## Other flaky test observed (for its owner, not fixed here)

`state_reader::owner_items::deferred::tests::a_megabyte_of_fence_openers_between_list_items_terminates` failed in 2 of 20 "before" runs (runs 6 and 13): panic at `src/state_reader/owner_items/deferred.rs:785:9`, message "parsing 1048572 bytes took 16.9s". It is a wall-clock bound under 4-CPU, 16-thread load; it did not fail in the 20 "after" runs. Belongs to owner-inbox item 261201-aox.

## Inferred decisions

- I-aov-1: the test is wrong, not the code. Production readers already treat a briefly held lock conservatively (stop/run polls, recycle treats non-Free as busy, acquirers retry, driver_frontmatter maps Held to Held). A `Drop`/`LOCK_UN` was rejected: it adds the second release path the RunLock doc rules out.
- I-aov-2: helper is `#[cfg(test)] pub(crate)` (`probe_after_release`, `FORK_WINDOW_BUDGET`), 30 s budget at 25 ms polls, retries only on Held.
- I-aov-3: the driver_run sibling test gets the same fix (it showed the same mechanism, 16/2000).
- I-aov-4: fact 3, the RunLock doc, the RunLock field doc and the probe_at doc now name the forked-child window. The RunLock field doc ("alive for exactly as long as this file is open") was also reworded, a small addition beyond the plan's list.

## Sweep dispositions

Confirmed as the plan listed: `src/oneoff/store.rs` ~1186 already polls (left); `tests/driverctl_liveness.rs` free_lock (no process spawns in that binary; left); `tests/launcher_bridge.rs:475` (last statement, owned by 261201-aow; left); `src/app.rs:9797` (nothing after needs the lock free; left); `src/oneoff/land.rs` 1646-1664 (unlink-on-release, path assertions; left). Additional sites grepped, no change needed: `tests/driverctl_lock_race.rs` (that binary spawns threads only, no processes); `src/driver/steer.rs` 1547/1759 (holder thread; the contender waits with a timeout); `src/driver/direction.rs:677`, `src/oneoff/launch.rs:340`, `src/oneoff/recycle.rs` 342/919/1061/1710 (production code or nothing after the drop needs Free); `tests/oneoff_e2e.rs:3430` (removes the file after the drop, no probe). No new site met both conditions, so `files_modified` is unchanged.

## Gates

- `cargo fmt --check`: OK
- `cargo clippy --all-targets --locked -- -D warnings`: OK
- `cargo test --locked --lib`: 3946 passed, 0 failed, 3 ignored
- Non-test diff (comment-stripped, cut at first column-0 `#[cfg(test)]` for lock.rs and at `mod tests {` for driver_run.rs) against BASE: empty for both files.
- Scratch amplifier tests (`aov_scratch_storm`, `aov_scratch_storm_driver_run`) were deleted before each commit; `git status --porcelain` clean.

## Deviations

- The SUMMARY was written to the scratchpad path instead of the main-checkout `.planning/quick/...` path, at the coordinator's request (that path is refused under worktree isolation). The coordinator needs to move it.
- Not run: the plan's `cargo clippy` and full-lib gate were run once each rather than re-run after every task; the `pre_exec` storm variant was not needed.

## Unverified / notes

- The real-suite 20-run loop did not reproduce the target failure before the fix, so "0 failures after" in that loop is consistent with, but not independent proof of, the fix. The amplifier numbers are the proof.
