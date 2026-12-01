---
phase: quick-261201-aow
plan: 01
subsystem: launcher-tests
tags: [flaky-test, port-race, launcher_bridge]
status: complete
key-files:
  modified:
    - tests/launcher_bridge.rs
  created:
    - .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-stress.sh
    - .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt
actuals:
  tasks: 3
  commits: 3
plan_head_before: 4694b990816e1da4f66e56c89f06b08f0d67b336
plan_head_after: 14395494
---

# Quick 261201-aow: Fix flaky `the_bridge_pumps_tcp_to_the_egress_socket`

The launcher_bridge harness now talks only to a bridge that provably owns its listening port. Under the same 24x100 parallel stress, failures went from 15/2400 (target test) and 706/2400 (whole file) to 0 and 0.

Worktree: `/home/blk/projects/rust/gsd-meta-manager/.claude/worktrees/agent-ab312a623c5a598b6`, branch `worktree-agent-ab312a623c5a598b6`, forked from master at `4694b990`.

## Commits

| Hash | Message |
| ---- | ------- |
| `5350f37a` | docs(quick-261201-aow): add launcher_bridge stress harness and before baseline |
| `f3413d42` | fix(quick-261201-aow): run bridge tests only against a bridge that owns its port |
| `14395494` | docs(quick-261201-aow): record after-fix stress results |

## Before / after

Script: `261201-aow-stress.sh <label> <mode> 24 100 target/debug/deps/launcher_bridge-0b8325b0061b396a` (each run under `timeout 60`; `target` mode = `the_bridge_pumps_tcp_to_the_egress_socket --exact`, `file` mode = all 8 tests in one process). Host: 16 cores, load 17 to 76 from other lanes.

| Run | Tree | runs | failed_runs | target_failures | timeouts |
| --- | ---- | ---- | ----------- | --------------- | -------- |
| before target | `4694b990` (clean base) | 2400 | 15 | 15 | 0 |
| before file | `4694b990` | 2400 | 706 | 294 | 0 |
| after target | `f3413d42` (clean fix) | 2400 | 0 | 0 | 0 |
| after file | `f3413d42` | 2400 | 0 | 0 | 0 |

Full tally lines and signature counts are in `stress-results.txt`.

## Root cause

The `free_port` helper binds `127.0.0.1:0`, reads the port and drops the listener. The bridge, a separate process, binds that port only after it starts. In between, any `bind(:0)` on the host (another test's stub, another probe, another test process) can take it. Signatures measured in the before runs:

- `gsd-meta-manager bridge: cannot bind 127.0.0.1:N: Address already in use`, so exit 70 instead of 7, 143, 127 or 126 (about 140 each for the four exit-code tests in file mode).
- `Bridge::connect`'s 5 s retry loop reached a foreign listener: `exactly one upstream request: []`, two or more requests in the stub (a foreign client's request relayed through this bridge, or this one's through another stub), `the bridge never listened on N`, and a dead-egress test reading a response from someone else's bridge (`got Ok(59)`).
- `bind(:0)` itself failing with EADDRINUSE in `Stub::start`, `free_port` and the busy-port test (about 34 times in file mode). This was not in the plan's hypothesis; the stress run showed it, so `bind_ephemeral` retries it.

Production is not affected. The launcher passes the fixed `BRIDGE_PORT` 3128, bound inside the sandbox's private, empty network namespace (`src/launcher/sandbox.rs`); the race exists only because the test runs the bridge in the shared host namespace.

## Fix (test-side only; `src/`, `Cargo.toml`, `Cargo.lock` identical to `4694b990`)

- `pid_listens_on`: reads `/proc/net/tcp` for a LISTEN row on `127.0.0.1:<port>` and checks that one of its inodes is among the bridge pid's `/proc/<pid>/fd` links.
- `Bridge::listening`: for the traffic tests; retries on exit 70 plus the exact `cannot bind 127.0.0.1:<port>` line, up to `PORT_ATTEMPTS` (10), and returns only after the ownership probe passes. Any other early exit, or no ownership within `BOUND`, panics.
- `Bridge::run_to_exit`: same retry for the four exit-code tests.
- `Bridge::connect` is one connect; the retry loop is gone.
- `bind_ephemeral`: bounded retry of `bind(:0)` EADDRINUSE, used by `Stub::start`, `free_port` and the busy-port test's own port hold.
- All 8 tests and every assertion kept (27 assertion lines in the tests region, as before); `a_busy_port_fails_before_starting_the_child` still calls `Bridge::start` directly.

## Mutants (temporary `src/launcher/bridge.rs` edits, reverted, never committed)

- M1 (`serve_connection` returns after the unix connect, relaying nothing): `the_bridge_pumps_tcp_to_the_egress_socket` FAILED at its status-line assertion.
- M2 (bind always fails): `timeout 180 cargo test --locked --test launcher_bridge` FAILED in 18 s (7 of 8 tests; the busy-port test still passes) with `the bridge lost every port it was given: [ten ports]`. It did not hang.

## Gates

`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --test launcher_bridge` (8 passed) all pass. `git diff --quiet 4694b990 HEAD -- src/ Cargo.toml Cargo.lock` is clean.

## Deviations from plan

- [Rule 1 - Bug] Added `bind_ephemeral` (retry on EADDRINUSE from `bind(:0)`) in `Stub::start`, `free_port` and the busy-port test's port hold. The before-run evidence showed this failure in the harness; the plan's hypothesis did not list it. The busy-port test's assertions are unchanged.
- The pre-AFTER interference check (`pgrep -fa 'deps/launcher_bridge-'`) found no other launcher_bridge test binary running (the only match was pgrep's own shell).
- The SUMMARY could not be written to the main-checkout path from this worktree-isolated agent (the Write tool refused it), so it sits untracked in the worktree copy of the same quick directory for the orchestrator to move and commit.

## Inferred decisions

- `PORT_ATTEMPTS = 10` doubles as the cap for `bind(:0)` retries (5 ms between tries); chosen by judgment, since the stress showed collisions are rare per attempt.
- The ownership probe treats unreadable `/proc` entries as "not owned", so a failure to read fails the test within `BOUND` rather than connecting blind.
- Rejected alternatives (from the plan): a `--port 0` report mode (would break bridge fact 5, silent stdout and one stderr line), and a bound-but-not-listening SO_REUSEADDR placeholder (depends on subtle kernel bind-conflict rules).

## Self-Check: PASSED

Files exist, the three commits are on the worktree branch, and `git status` was clean after the last commit (apart from this untracked SUMMARY).
