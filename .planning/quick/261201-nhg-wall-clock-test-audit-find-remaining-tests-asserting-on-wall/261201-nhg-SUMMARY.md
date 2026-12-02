---
quick_id: 261201-nhg
status: complete
base: f0b4e33b7ddc3c76b08e6d9906484cf283384dfc
plan_head_before: f0b4e33b7ddc3c76b08e6d9906484cf283384dfc
plan_head_after: e95e53c69b185f2bf2e0c39cf49dc6c1edcded2f
commits: 4
branch: worktree-agent-aa56d5d73275f9509
commit_hashes:
  - 2cea8e45  # Task 1, tests/inbox_cli.rs
  - 404bdacd  # Task 2, steer.rs, driverctl_lock_race.rs, input.rs, driverctl_serve.rs
  - 2fcba134  # Task 3, lock.rs, land.rs, ledger.rs
  - e95e53c6  # deviation, tests/envelope_pr_cap.rs
files_modified:
  - tests/inbox_cli.rs
  - src/driver/steer.rs
  - src/input.rs
  - tests/driverctl_lock_race.rs
  - tests/driverctl_serve.rs
  - src/driver/lock.rs
  - src/oneoff/land.rs
  - src/envelope/ledger.rs
  - tests/envelope_pr_cap.rs   # not in the plan; see Deviations
---

# Quick 261201-nhg: wall-clock test audit Summary

Eight tests that could fail on correct code on a busy machine now check a counter, a handshake or an event instead of a clock. Production behavior is unchanged.

Note: worktree isolation refused a write to the main-checkout path, so this file was written at the same relative path inside the worktree (`.claude/worktrees/agent-aa56d5d73275f9509/.planning/quick/...`), uncommitted. The coordinator should copy it to the main checkout.

## Method

Grep over `src/` and `tests/` (`elapsed()`, `Instant::now() +`, `recv_timeout`, `tokio::time::timeout`, `within_5s`, `wait_until`, fixed sleeps of 100 ms or more, `as_millis()` comparisons), each hit read in context and classified by I-nhg-1. CPU-stress runs use the bw9 profile: ten `yes` burners and the test pinned to CPU 15. Races are proven by injecting a delay at the race point on BASE (they fail) and on the fix (they pass), because burners barely touch wait-dominated tests.

## Converted

| # | Test (file) | Was | Now | Evidence |
|---|---|---|---|---|
| 1 | `a_cold_inbox_over_twenty_projects_is_under_a_second` (tests/inbox_cli.rs) | cold run and lib loop each under 10 s | no default-mode clock; `strict_timing_bound()` gives 1 s only under `GSD_MM_STRICT_TIMING=1`; correctness assertions and name unchanged | stressed run FAILED on BASE (24.5 s wall; planner saw `took 12.874081813s (bound 10s)`), passes after (cold 22.2 s, lib 17.8 s, 43.1 s wall). Strict mode is live: `a cold inbox --json took 3.716807255s (bound 1s)` in debug on the loaded machine. Alone on BASE: cold 1.47 s, lib 0.97 s |
| 2 | `launcher_steer_a_held_lock_past_the_budget_still_writes_once_and_says_so` (src/driver/steer.rs) | holder released after a 3 s `recv_timeout` against steer's 2 s budget | holder keeps the lock until signaled, `HOLDER_GUARD` 30 s | 1500 ms injection after `taken_rx.recv()`: FAILED on BASE (`left: Written { lock_timed_out: false }`, `right: ... true`), passes on the fix |
| 3 | `real_holder_is_still_refused_within_budget` (tests/driverctl_lock_race.rs) | holder slept 800 ms against a 500 ms budget; upper bound budget + 10 s | holder keeps the lock until signaled, `HOLDER_GUARD` 30 s; upper bound dropped, lower bound `elapsed >= ACQUIRE_RETRY_BUDGET` kept | 400 ms injection after `rx.recv()`: FAILED on BASE (`a real exclusive holder must be refused, but the acquire succeeded`), passes on the fix |
| 4 | `the_harness_sees_tty_reads_when_a_shell_out_skips_the_reader` (src/input.rs) | a fixed 200 ms window must contain a poll | `wait_until` a poll and a violation happened | 1000 ms poll-delay injection: FAILED on BASE (assertion at input.rs:395, the reader slept through the window), passes on the fix |
| 5 | `dropping_the_reader_stops_polling` (src/input.rs) | 100 ms settle sleep | `wait_until(Arc::strong_count(&fake) == 1)`, meaning the reader thread has exited | mutation (delete the `Mode::Stop` line in `Drop`): FAILED with `timed out waiting for the reader thread to exit` |
| 6 | `gap_scan_tick_observes_verification_writes` (tests/driverctl_serve.rs) | 5 s wait on a 2 s tick | `TICK * 10` (`gsd_meta_manager::driverctl::serve::TICK`) | passes (16 tests, 2.3 s for the whole serve binary) |
| 7 | `the_land_lock_file_is_unlinked_when_released` (src/oneoff/land.rs) | `try_land_lock` under 100 ms | cfg(test) `RETRY_SLEEPS` in lock.rs: try_ adds 0, the refused take adds more than 0 | M1 (`try_land_lock` uses `acquire_at_with_retry`): FAILED on `try_land_lock refuses at once: no retry sleep` |
| 8 | `t_19_117_unbounded_work_is_bounded` (src/envelope/ledger.rs) | refusal under 1.25 s | cfg(test) `LEDGER_READS`: unchanged across the refusal, then +1 after the same file is emptied (counter is live); length assertion kept; `COUNT_BUDGET_SECS` deleted | M2 (whole-file read moved above the stat): FAILED on `refused from the stat alone: the ledger was never read`, with the length assertion still holding |

Rows 2 to 4 were also re-run with the same injections on the fixed tree: all three pass. All scratch injections and mutations were reverted before each commit. Test names and inputs are byte-identical to BASE.

Production-region diff gate (plan Task 3) is GATE-OK. Outside `mod tests`, lock.rs adds only the cfg(test) increment and thread_local block. ledger.rs adds the cfg(test) increment, the thread_local block and one doc-line correction (the `COUNT_BUDGET_SECS` mention). land.rs, input.rs and steer.rs show no production-region diff.

## Left alone, by class

Margins are the measured figures from the plan's audit (debug profile, one busy CPU, 5 runs each unless noted).

**Real-timeout upper bounds** (I-nhg-2: bound at least 3 s and at least 10x the elapsed time under stress). The bug each catches (waiting out the child instead of killing it) lies past the bound.
- `launcher::process::tests::an_endless_writer_is_cut_at_the_byte_cap_and_reaped` (process.rs:1012): under 5 s; 0.03 s.
- `ui::screens::detail::tests::config_save_reports_a_partial_save_and_a_timeout` (detail.rs:28640): under 10 s around a 1 s timer, child sleeps 30 s; 1.09 s.
- `clipboard::tests::unix::copy_with_tool_survives_a_forking_tool` (clipboard.rs:357): under 4 s, a 5 s budget overrun returns Err; 0.06 s.
- `clipboard::tests::unix::copy_with_tool_kills_a_tool_that_never_exits` (clipboard.rs:375): under 5 s, 150 ms timer; 0.18 s.
- tests/bounded_output.rs `a_command_that_outlives_its_budget_is_stopped_and_reads_as_none` (:23, under 5 s, 300 ms timer) and `a_leftover_process_holding_stdout_cannot_stall_the_caller` (:73, under 3 s, 300 ms timer, leftover sleeps 5 s); 0.30 s each.
- tests/oneoff_e2e.rs `the_wall_clock_times_a_run_out` (:752): under 20 s, 1.2 s cap, 30 s scenario; 1.47 s.
- tests/driverctl_serve.rs `second_serve_is_refused_and_does_not_steal_the_socket` (:363): under 5 s inside a 10 s `wait_exit`; 1.08 s whole test.
- tests/launcher_e2e.rs `second_launch_is_refused_with_rc_3` (:832, under 5 s; 0.94 s) and `detached_launch_returns_once_the_child_holds_the_lock` (:1046, under 10 s behind its own 10 s `wait_until`).
- tests/launcher_egress.rs `the_65th_connection_is_refused_while_64_are_open` (:924): `stop()` under 5 s.
- tests/launcher_bridge.rs `a_dead_egress_socket_drops_only_that_client` (:588): under `BOUND` 5 s, same as the client read timeout (261201-aow).
- `app::tests::owner_acknowledged_sets_the_status_and_clears_busy` (app.rs:7083): stamp set 9 s ahead must exceed now + 5 s two statements later; 4 s margin over straight-line code.

**Lower bounds** (load only makes these pass): tests/launcher_degraded.rs `unsandboxed_stop_escalates_to_kill_for_a_driver_that_ignores_term` (>= 10 s); the kept lower half of row 3; tests/launcher_live_scope.rs `runtime_max_sec_backstop_stops_a_scope` (`#[ignore]`, >= 2 s with a 15 s guard).

**Hang guards** (expire only when the event never comes; at least 2 s in process, at least 5 s with spawned processes, at least 5x any timer waited on): `within_5s` (22 calls); `launcher_support::wait_until` (59 calls, 5 to 60 s); serve, replay and reconcile `wait_listening`/`wait_exit` (10 s, including tests/driverctl_serve.rs:126 and :200, driverctl_reconcile.rs:150, driverctl_replay.rs:160); input.rs `wait_until`/`recv_key`/`recv_timeout` (2 s); app.rs tokio timeouts (2 to 10 s), `launcher_listing_reported`, `pump_archive_until` (2 s); detail.rs:40317 (2 s); ledger `attempt_within_twelve_seconds` (12 s); driverctl/scan.rs and tests/driverctl_store.rs (30 s); the fork-window poll in oneoff/store.rs (5 s); launcher_bridge `BOUND` (5 s); driverctl_race `wait_until` (2 x DIRECTION_LOCK_BUDGET); lock.rs `probe_after_release` (30 s); driverctl_cli `send_and_read` deadlines (5 s).

**Waits that check nothing happened** (load only makes these pass): app.rs 100 to 300 ms "schedules nothing" checks and the 200/300 ms tokio timeouts that expect Err; input.rs `no_tty_read_while_a_shelled_out_child_owns_the_terminal` and `suspend_waits_for_an_in_flight_poll_to_finish`; config_write.rs `update_without_a_mutation_writes_nothing`; launcher_bridge busy-port 300 ms wait; launcher_caps 4.5 s no-new-round wait; oneoff_e2e 3 s idle-settle and pause-grace waits.

**Timeouts that must fire, no upper bound:** owner_actions `run_ack_tells_a_spawn_failure_from_a_timeout`; egress `a_silent_tunnel_ends_at_its_idle_limit` and `a_busy_tunnel_still_ends_at_its_lifetime`; serve `wr01_a_trickling_client_hits_the_total_deadline`.

**Sleeps whose awaited state is already guaranteed:** liveness.rs `the_inline_run_id_spelling_is_not_invisible_to_the_probe` (spawn returns after exec); driverctl_serve `a_flood_of_idle_connections_is_answered_busy_and_the_gate_denies` (one accept thread counts in FIFO order); driverctl_serve `stalled_connection_does_not_block_the_gate` (10 s CONN_TIMEOUT margin, WR-09); steer `launcher_edit_a_save_landing_while_the_write_waits_for_the_lock_is_kept` (documented, a delay yields the same Conflict).

**Production budgets, not test clocks:** driverctl_race `two_writers_under_direction_lock_lose_nothing` (2 s DIRECTION_LOCK_BUDGET per contended splice; green under stress, only a multi-second fsync stall reaches it).

**Opt-in or ignored:** inbox strict mode, the herdr live test, `launcher_live_*`, `editor_race_full`.

**Sweep.** The elapsed-assertion sweep from Task 3 step 4 gives 27 hits against 30 at BASE (land, ledger and the lock_race upper bound are gone), matching the plan. Every remaining hit maps to a row above, except three that are production code, not tests (before their `mod tests`): `src/driverctl/serve.rs:847` (the ticker loop), `src/oneoff/launch.rs:988` (the cap check) and `src/launcher/run.rs:1807` (the slice loop). The two inbox hits (`cold < bound`, `lib < bound`) are the strict-mode-only assertions. No new test sites found.

## Inferred decisions

I-nhg-1 classification rule; I-nhg-2 real-timeout upper bounds with wide margins stay; I-nhg-3 the inbox test follows the bw9 alias-bomb precedent (no default clock; unit tests carry the work bounds; test name kept); I-nhg-4 a tight hang guard is widened to a multiple of its timer rather than removed; I-nhg-5 cfg(test) thread-local counters in the CACHE_HITS shape; I-nhg-6 handshakes with a 30 s `HOLDER_GUARD`; I-nhg-7 names and inputs byte-identical, one commit per task; I-nhg-8 tests/inbox_cli.rs edit is limited to the helper and the one test, merge serialization is the coordinator's.

**Flag for the coordinator (I-nhg-2):** the "no upper bound on elapsed" note was read as "robust real-timeout bounds with at least 10x headroom stay", as the item text says ("leave robust real-timeout tests alone"). Overruling means rewriting about 15 more tests across about 10 more files, with no measured risk.

## Deviations from Plan

**1. [Rule 3 - Blocking] tests/envelope_pr_cap.rs, outside `files_modified`** (commit e95e53c6).
- **Found during:** the first full `cargo test --locked`.
- **Issue:** `the_link_non_following_stat_variant_is_absent_from_ledger_rs_production_half` slices ledger.rs at the first `#[cfg(test)]` and requires exactly one in the file. The planned cfg(test) read counter in `record_and_check_in` adds two more, so the slice would stop at the counter and silently drop the rest of the production half (the plan's production-region gate allows these lines and did not know about the pin).
- **Fix:** the sentinel is now the test module's own opening (`#[cfg(test)]\nmod tests {`), with the same exactly-one assertion on that string. Positive controls and the forbidden-API assertion are unchanged; the slice is the same region the pin always meant.
- **Files:** tests/envelope_pr_cap.rs (one test, 12 insertions and 6 deletions).

**2. Task 1 panic line not captured.** The stressed failure on BASE was recorded as FAILED at 24.5 s wall (the machine was shared with other agents); the exact `took ...` line was cut by a `tail`. The planner's reproduction (`took 12.874081813s (bound 10s)`) stands for the number.

**3. SUMMARY location.** See the note at the top: written inside the worktree because the main-checkout path was refused.

## Gates

On HEAD e95e53c6, clean `git status` (apart from this untracked SUMMARY):
- `cargo fmt --check`: pass
- `cargo clippy --all-targets --locked -- -D warnings`: pass
- `cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: pass
- `cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings`: pass
- `cargo test --locked --no-fail-fast`: 69 test binaries ok, 5042 tests passed, 0 failed (conformance tests against installed GSD 1.24.0)

All CPU burners I started were killed with `kill $(jobs -p)`; `pgrep -cx yes` read 0 after each stress run.

## Other flaky tests seen

None. The only failure in the run was envelope_pr_cap (deviation 1), which was deterministic and caused by this change.

## Self-Check: PASSED

Commits 2cea8e45, 404bdacd, 2fcba134 and e95e53c6 exist on branch worktree-agent-aa56d5d73275f9509, and `git rev-list --count BASE..HEAD` is 4.
