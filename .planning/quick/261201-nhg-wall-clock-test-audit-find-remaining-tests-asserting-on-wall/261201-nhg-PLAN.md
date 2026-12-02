---
quick_id: 261201-nhg
mode: quick
phase: quick-261201-nhg
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - tests/inbox_cli.rs
  - src/driver/steer.rs
  - src/input.rs
  - tests/driverctl_lock_race.rs
  - tests/driverctl_serve.rs
  - src/driver/lock.rs
  - src/oneoff/land.rs
  - src/envelope/ledger.rs
autonomous: true
requirements: [QUICK-261201-nhg]

must_haves:
  truths:
    - "On the untouched tree, the SUMMARY records BASE and a reproduced failure of `a_cold_inbox_over_twenty_projects_is_under_a_second` under the bw9 stress profile (ten `yes` burners and the test pinned to one CPU; planner: `a cold inbox --json took 12.874081813s (bound 10s)`). After Task 1 the same command passes and the test reads no clock unless `GSD_MM_STRICT_TIMING=1` is set."
    - "Three races that need one thread to beat another by a fixed margin are gone: each holder thread keeps its lock until the main thread signals, with a 30 s guard that only a hang reaches. A delay injected at the race point fails the steer, driverctl_lock_race and input-harness tests on the untouched tree and passes after the fix (scratch edits, never committed)."
    - "`dropping_the_reader_stops_polling` waits for the reader thread to exit (the fake's Arc count drops to 1) instead of betting on a 100 ms settle, and `gap_scan_tick_observes_verification_writes` waits up to ten serve ticks instead of 5 s against a 2 s tick."
    - "The two sub-2-second property clocks are replaced by cfg(test) counters: `try_land_lock` is proven to refuse without a single retry sleep (RETRY_SLEEPS in lock.rs), and the oversized ledger is proven refused before its whole-file read (LEDGER_READS in ledger.rs). A mutation per counter makes its test fail with the clock gone."
    - "Production behaviour is unchanged: outside `mod tests`, the only added lines in lock.rs and ledger.rs are cfg(test) counter lines and one doc-line correction, and land.rs, input.rs and steer.rs change only inside `mod tests`. Every test name is byte-identical to BASE."
    - "The SUMMARY lists every converted test (was, now, evidence) and every wall-clock test left alone, by class, with the reason and the measured margin. `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, the windows-gnu and aarch64-apple-darwin `--all-targets` clippy runs, and `cargo test --locked` are green, and `git status` is clean."
  artifacts:
    - path: tests/inbox_cli.rs
      provides: "strict_timing_bound(): the 1 s wall-clock target only under GSD_MM_STRICT_TIMING=1, no default-mode clock"
      contains: "fn strict_timing_bound"
    - path: src/driver/lock.rs
      provides: "cfg(test) thread-local RETRY_SLEEPS, counted before each retry sleep in acquire_at_with_retry"
      contains: "RETRY_SLEEPS"
    - path: src/envelope/ledger.rs
      provides: "cfg(test) thread-local LEDGER_READS, counted at the whole-file ledger read in record_and_check_in"
      contains: "LEDGER_READS"
    - path: src/input.rs
      provides: "event waits replacing the 200 ms harness window and the 100 ms settle"
      contains: "strong_count"
    - path: tests/driverctl_serve.rs
      provides: "gap-scan wait bounded by serve's TICK, not a fixed 5 s"
      contains: "TICK"
  key_links:
    - from: src/oneoff/land.rs
      to: src/driver/lock.rs
      via: "the_land_lock_file_is_unlinked_when_released reads crate::driver::lock::RETRY_SLEEPS around try_land_lock and take_land_lock"
      pattern: "RETRY_SLEEPS"
    - from: tests/driverctl_serve.rs
      to: src/driverctl/serve.rs
      via: "gap_scan_tick_observes_verification_writes imports gsd_meta_manager::driverctl::serve::TICK for its guard"
      pattern: "driverctl::serve::TICK"
---

<!-- planner-discipline-allow: COUNT_BUDGET_SECS -->
<!-- The action names the test-only constant it deletes on purpose; the negative gate proves the deletion. -->
<!-- planner-discipline-allow: cold_bound -->
<!-- The action names the helper it replaces; the negative gate proves the replacement. -->

<objective>
Find every remaining test that asserts on wall-clock time, and convert each one that can fail on correct code when the machine is busy into a deterministic check (counters, handshakes, event waits), as 261201-bw9 did. Leave the robust real-timeout tests alone and list them in the SUMMARY.

Purpose: `cargo test --locked` is a release gate. A gate that flakes gets rerun until it is green, and then it proves nothing. This repo runs many agents and cargo builds in parallel on one machine (load 17 to 76 was seen in 261201-aow), so a test must not bet on the scheduler.

Output: eight tests converted across eight files (table below), before/after evidence, and the audit list in `261201-nhg-SUMMARY.md`.

## How the planner audited (master f0b4e33b, 16 CPUs, debug test profile)

Grep over `src/` and `tests/` for `elapsed()`, `Instant::now() +`, `recv_timeout`, `tokio::time::timeout`, `within_5s`, `wait_until`, fixed `sleep`s of 100 ms or more, `duration_since`, `as_millis()` comparisons and chrono windows. Each hit inside a test module was read in context. Measurements:
- inbox cold-run test alone: 2.46 s wall (`cold inbox --json: 1.273070463s; lib loop: 957.317311ms`).
- Same test, ten `yes` burners on CPU 15 and the test pinned there: FAILED `a cold inbox --json took 12.874081813s (bound 10s)`, 14.9 s wall. This reproduced on the first try.
- Lib suite (4159 tests), twice, on CPUs 12-15 with 12 burners and 16 test threads: 0 failures, about 60 s per run. All 66 integration binaries on the same profile: 0 failures. Eleven race-prone candidates, five runs each pinned to one busy CPU: 55/55 green.
- So CPU burners stretch CPU-bound work, but they barely touch wait-dominated tests. Linux wakes a sleeper ahead of a burner. The risk in those tests comes from stalls the burners do not model: I/O, page faults, preemption at the wrong instruction. That is why Task 2 proves its races by injecting a delay at the race point instead of by stress.

## Classification rule (I-nhg-1 [INFERRED])

A test "can flake under load" when correct code can fail it on a busy machine:
- (a) CPU-bound work under a wall-clock bound.
- (b) An upper bound under 2 s on steps the scheduler drives.
- (c) A race in which one thread must beat another by a fixed margin under 2 s.
- (d) A fixed sleep window that must contain an event.
- (e) A hang guard shorter than 5x the timer that the awaited event waits on.

Everything else is robust: it stays as it is and goes into the SUMMARY list.

## Convert (this plan)

| # | Test | File | Clock today | Rule | Deterministic check |
|---|---|---|---|---|---|
| 1 | `a_cold_inbox_over_twenty_projects_is_under_a_second` | tests/inbox_cli.rs:1250 | cold run and lib loop each under 10 s (`cold_bound`) | (a), reproduced | Default mode: no clock. Correctness assertions stay. The 1 s target applies only under `GSD_MM_STRICT_TIMING=1`. Linear work is proven by the unit budgets (I-nhg-3) |
| 2 | `launcher_steer_a_held_lock_past_the_budget_still_writes_once_and_says_so` | src/driver/steer.rs:1535 | holder releases after a 3 s recv_timeout; steer's DIRECTION_LOCK_BUDGET is 2 s (1 s margin) | (c) | holder keeps the lock until the main thread signals, 30 s hang guard |
| 3 | `real_holder_is_still_refused_within_budget` | tests/driverctl_lock_race.rs:154 | holder sleeps 800 ms; ACQUIRE_RETRY_BUDGET is 500 ms (300 ms margin); plus an upper bound of budget + 10 s | (c) | holder keeps the lock until signaled, 30 s guard; upper bound dropped, lower bound kept |
| 4 | `the_harness_sees_tty_reads_when_a_shell_out_skips_the_reader` | src/input.rs:379 | a 200 ms window must contain a poll | (d) | wait until a poll and a violation happened (existing 2 s `wait_until`) |
| 5 | `dropping_the_reader_stops_polling` | src/input.rs:439 | the reader must finish its last iteration within a 100 ms settle | (b) | wait until the reader thread has exited (`Arc::strong_count(&fake) == 1`) |
| 6 | `gap_scan_tick_observes_verification_writes` | tests/driverctl_serve.rs:462 | 5 s wait for an event on a 2 s TICK (2.07 s unloaded = 41% of the bound) | (e) | wait up to `TICK * 10` |
| 7 | `the_land_lock_file_is_unlinked_when_released` | src/oneoff/land.rs:1631 | `try_land_lock` under 100 ms | (b) | `#[cfg(test)]` `RETRY_SLEEPS` counter in lock.rs: try_ adds 0, take_ adds more than 0 |
| 8 | `t_19_117_unbounded_work_is_bounded` | src/envelope/ledger.rs:1087 | refusal under 1.25 s (a quarter of the 5 s counting budget) | (b) | `#[cfg(test)]` `LEDGER_READS` counter: no whole-file read before the refusal; the existing length check proves no append |

## Leave alone (goes into the SUMMARY, with the reason)

**Real-timeout upper bounds (I-nhg-2 [INFERRED]).** In each, a child is killed or abandoned at a budget. The bound is 3 s or more and at least 10x the elapsed time under the one-CPU stress. The bug the bound catches (waiting for the child's natural exit, or the budget path) lies past the bound.
- `launcher::process::tests::an_endless_writer_is_cut_at_the_byte_cap_and_reaped`, process.rs:1012: < 5 s; 0.03 s under stress. A budget kill returns None, which its `expect` already fails on.
- `ui::screens::detail::tests::config_save_reports_a_partial_save_and_a_timeout`, detail.rs:28640: < 10 s around a 1 s timer; the child sleeps 30 s; 1.09 s under stress.
- `clipboard::tests::unix::copy_with_tool_survives_a_forking_tool`, clipboard.rs:357: < 4 s; a 5 s budget overrun would return Err; 0.06 s under stress.
- `clipboard::tests::unix::copy_with_tool_kills_a_tool_that_never_exits`, clipboard.rs:375: < 5 s, 150 ms timer; 0.18 s under stress.
- tests/bounded_output.rs: `a_command_that_outlives_its_budget_is_stopped_and_reads_as_none` (:23, < 5 s, 300 ms timer) and `a_leftover_process_holding_stdout_cannot_stall_the_caller` (:73, < 3 s, 300 ms timer, the leftover sleeps 5 s). 0.30 s each; 5/5 under stress.
- tests/oneoff_e2e.rs `the_wall_clock_times_a_run_out` (:752): < 20 s with a 1.2 s cap and a 30 s scenario; 1.47 s; 5/5 under stress.
- tests/driverctl_serve.rs `second_serve_is_refused_and_does_not_steal_the_socket` (:362): < 5 s, inside a 10 s `wait_exit` guard; 1.08 s for the whole test; 5/5 under stress.
- tests/launcher_e2e.rs: `second_launch_is_refused_with_rc_3` (:832, < 5 s; 0.94 s for the whole test; 5/5 under stress) and `detached_launch_returns_once_the_child_holds_the_lock` (:1046, < 10 s, behind its own 10 s `wait_until`).
- tests/launcher_egress.rs `the_65th_connection_is_refused_while_64_are_open` (:924): `stop()` returns in < 5 s.
- tests/launcher_bridge.rs `a_dead_egress_socket_drops_only_that_client` (:588): < BOUND 5 s; the client's read timeout is the same BOUND (261201-aow).
- `app::tests::owner_acknowledged_sets_the_status_and_clears_busy`, app.rs:7083: the stamp is set 9 s ahead and must still exceed now + 5 s two statements later, a 4 s margin over straight-line code.

**Lower bounds.** Load only makes these pass.
- tests/launcher_degraded.rs `unsandboxed_stop_escalates_to_kill_for_a_driver_that_ignores_term` (:399, >= 10 s).
- The lower half of row 3 above (kept).
- tests/launcher_live_scope.rs `runtime_max_sec_backstop_stops_a_scope` (`#[ignore]`, >= 2 s with a 15 s guard).

**Hang guards.** A guard expires only when the event never comes. Each is at least 2 s in process, at least 5 s when processes are spawned, and at least 5x any timer the event waits on.
- `within_5s` (FIFO guard, 22 calls)
- `launcher_support::wait_until` (59 calls, 5 to 60 s)
- serve, replay and reconcile `wait_listening` / `wait_exit` (10 s)
- input.rs `wait_until`, `recv_key` and `recv_timeout` (2 s)
- app.rs: tokio timeouts (2 to 10 s), `launcher_listing_reported` and `pump_archive_until` (2 s)
- detail.rs:40317 (2 s)
- ledger `attempt_within_twelve_seconds` (12 s)
- driverctl/scan.rs and tests/driverctl_store.rs (30 s)
- the fork-window poll in oneoff/store.rs (5 s)
- launcher_bridge `BOUND` (5 s)
- driverctl_race `wait_until` (2 x DIRECTION_LOCK_BUDGET)
- lock.rs `probe_after_release` (30 s)
- driverctl_cli `send_and_read` deadlines (5 s)

**Waits that check nothing happened.** Load can only make these pass.
- app.rs: the 100 to 300 ms "schedules nothing" checks, and the 200/300 ms tokio timeouts that expect Err.
- input.rs: `no_tty_read_while_a_shelled_out_child_owns_the_terminal` and `suspend_waits_for_an_in_flight_poll_to_finish`.
- config_write.rs `update_without_a_mutation_writes_nothing`.
- launcher_bridge: the busy-port 300 ms wait.
- launcher_caps: the 4.5 s no-new-round wait.
- oneoff_e2e: the 3 s idle-settle and pause-grace waits.

**Timeouts that must fire, with no upper bound.**
- owner_actions `run_ack_tells_a_spawn_failure_from_a_timeout`
- egress `a_silent_tunnel_ends_at_its_idle_limit` and `a_busy_tunnel_still_ends_at_its_lifetime`
- serve `wr01_a_trickling_client_hits_the_total_deadline`

**Sleeps whose awaited state is already guaranteed.**
- liveness.rs `the_inline_run_id_spelling_is_not_invisible_to_the_probe`: `Command::spawn` returns after exec, so the 200 ms only adds margin.
- driverctl_serve `a_flood_of_idle_connections_is_answered_busy_and_the_gate_denies`: one accept thread counts `in_flight` at accept, in FIFO order, so the 32 idle connections are counted before the hook's.
- driverctl_serve `stalled_connection_does_not_block_the_gate`: 10 s CONN_TIMEOUT margin, WR-09.
- steer `launcher_edit_a_save_landing_while_the_write_waits_for_the_lock_is_kept`: documented, a delay yields the same Conflict.

**Production budgets, not test clocks.** driverctl_race `two_writers_under_direction_lock_lose_nothing` runs on the 2 s DIRECTION_LOCK_BUDGET per contended splice. It was green under stress, and only a multi-second fsync stall reaches it.

**Opt-in or ignored.**
- inbox strict mode
- the herdr live test
- `launcher_live_*`
- `editor_race_full`

## Inferred decisions (unattended run; repeat them in the SUMMARY)

- **I-nhg-1** [INFERRED]: the classification rule above.
- **I-nhg-2** [INFERRED]: real-timeout upper bounds with wide margins stay, as the item says ("leave robust real-timeout tests alone").
  - The coordinator's note read "no upper bound on elapsed" literally. That reading would rewrite about 15 more tests across about 10 more files, several of them shared with sibling items, for no measured risk.
  - It would also drop the only signal that a timed-out child is killed rather than waited out.
  - Flag this in the SUMMARY so the coordinator can overrule it.
- **I-nhg-3** [INFERRED]: the inbox cold-run test follows the bw9 alias-bomb precedent.
  - Its default-mode clock ran after the call, so it could never catch a hang: the call blocks before the assertion. Its own doc already called the bound "a generous hang detector".
  - The deterministic proofs of bounded work are the unit tests:
    - the fence-work allowance (`parse_within_linear_fence_work` in owner_items/deferred.rs)
    - the 1 MiB `READ_CAP` in owner_items/scan.rs
    - the parse-cache hit tests `a_second_scan_reads_nothing_from_disk` (context.rs) and `a_second_scan_reads_from_the_cache_and_evict_project_drops_it` (debug.rs)
  - The OWN-12 one-second target stays as the opt-in strict mode, unchanged.
  - The test name stays: 34-SECURITY T-34-20, 34-05 and 38-PATTERNS cite it.
- **I-nhg-4** [INFERRED]: a hang guard that is tight against a timer is widened to a multiple of that timer, imported by name. It is not removed, because a removed guard turns a regression into a hung suite.
- **I-nhg-5** [INFERRED]: the counters are `#[cfg(test)]` thread-locals in the CACHE_HITS shape (owner_items/mod.rs:224-227), with the doc comment inside the `thread_local!` block as in bw9. libtest runs each test on its own thread, and both counted calls run on the test thread.
- **I-nhg-6** [INFERRED]: the race fixes use a handshake with a 30 s guard, the scale of lock.rs's FORK_WINDOW_BUDGET.
  - A regression that ignores its budget then fails deterministically once the guard releases the lock (the acquire succeeds, or `lock_timed_out` reads false). The suite does not hang.
  - The guard is a named local const `HOLDER_GUARD` in each test.
- **I-nhg-7** [INFERRED]: test names and test inputs stay byte-identical. Commit type is `test(quick-261201-nhg): ...`, one commit per task, path-scoped (`git commit -- <paths>`).
- **I-nhg-8** [INFERRED]: tests/inbox_cli.rs is also likely touched by siblings 261201-nhd/261201-nhe (inbox). This item does not depend on them (`depends_on: []`); the coordinator serializes the merge on the file overlap. This item's edit there is limited to `cold_bound` and the one test.

Scope guard: change only the files in `files_modified`. If the Task 3 sweep finds a new site in another file, classify it and report it in the SUMMARY; do not edit it.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@.planning/STATE.md
@CLAUDE.md
@.planning/quick/261201-bw9-fix-flaky-test-deferred-a-megabyte-of-fe/261201-bw9-SUMMARY.md
@.planning/quick/261201-aov-fix-flaky-test-driver-lock-tests-probe-at-reports-absent-fre/261201-aov-SUMMARY.md
@tests/inbox_cli.rs
@src/driver/steer.rs
@src/input.rs
@tests/driverctl_lock_race.rs
@tests/driverctl_serve.rs
@src/driver/lock.rs
@src/oneoff/land.rs
@src/envelope/ledger.rs
</context>

<tasks>

<task type="tracer">
  <name>Task 1: Reproduce the inbox cold-run failure under CPU stress, then take the clock out of its default mode</name>
  <files>tests/inbox_cli.rs</files>
  <read_first>
    - tests/inbox_cli.rs lines 1234-1300: `cold_bound` and `a_cold_inbox_over_twenty_projects_is_under_a_second`
    - .planning/quick/261201-bw9-fix-flaky-test-deferred-a-megabyte-of-fe/261201-bw9-SUMMARY.md: the stress method and the alias-bomb precedent (I-bw9-7)
    - .planning/REQUIREMENTS.md OWN-12 (lines 70-72)
  </read_first>
  <action>
Step 0: record `BASE=$(git rev-parse HEAD)` before any edit. Write it into the SUMMARY frontmatter; Task 3's gates use it.

Step 1, the untouched tree:
- Build with `rtk bypass cargo test --locked --test inbox_cli --no-run` and take the binary path from its `Executable tests/inbox_cli.rs (...)` line.
- Run `$BIN --exact a_cold_inbox_over_twenty_projects_is_under_a_second --test-threads=1 --nocapture` alone. Record the `cold inbox --json` and `lib loop` lines (planner: 1.27 s and 0.96 s).
- Start ten burners with `timeout 300 taskset -c 15 yes >/dev/null &`, and run the same command under `taskset -c 15`.
- Expect FAILED with `a cold inbox --json took ... (bound 10s)` (planner: 12.87 s). If it passes, rerun once with 15 burners and record both outcomes. The fix goes ahead either way: the static case holds (about 2.2 s of debug CPU work under a 10 s wall clock).
- Stop the burners with `kill $(jobs -p)` from the same shell, never with pkill or killall. Confirm with `pgrep -cx yes` that none are left.

Step 2, the edit, per I-nhg-3:
- Replace the helper `cold_bound` with `strict_timing_bound() -> Option<std::time::Duration>`. It returns `Some(1 s)` only when `GSD_MM_STRICT_TIMING` is exactly `1`, and `None` otherwise.
- In the test, run both timing assertions only inside `if let Some(bound) = strict_timing_bound()`. Keep their messages.
- Keep `started`/`cold`/`lib` and the `eprintln!` of both times, so `--nocapture` still shows them.
- Keep every correctness assertion (`summary.projects == 20`, `summary.test > 0`, `seen > 0`), the 20-project generator, and the test name, all unchanged.
- Rewrite the helper's doc comment. It must say:
  - The default run has no wall-clock pass/fail line. A clock read after the call cannot catch a hang, and the old 10 s bound failed under CPU contention (cite the reproduced number).
  - The deterministic work bounds are the unit tests named in I-nhg-3.
  - `GSD_MM_STRICT_TIMING=1` enforces the one-second OWN-12 target on a quiet machine in a release profile.

Step 3, after the edit:
- Rebuild, then rerun the same stress command. It must pass; record its wall time.
- Run once with `GSD_MM_STRICT_TIMING=1` in the debug profile, unstressed, to show the opt-in path is live. Expect it to fail on the 1 s bound in debug, and record the result whichever way it goes. This is not a gate.

Commit tests/inbox_cli.rs alone, path-scoped.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --test inbox_cli -- --exact a_cold_inbox_over_twenty_projects_is_under_a_second && [ "$(grep -v '^\s*//' tests/inbox_cli.rs | grep -c 'fn strict_timing_bound')" = 1 ] && [ "$(grep -v '^\s*//' tests/inbox_cli.rs | grep -c 'fn cold_bound')" = 0 ] && [ "$(grep -c 'fn a_cold_inbox_over_twenty_projects_is_under_a_second' tests/inbox_cli.rs)" = 1 ] && [ "$(grep -v '^\s*//' tests/inbox_cli.rs | grep -c 'GSD_MM_STRICT_TIMING')" -ge 1 ]</automated>
    <!-- fn strict_timing_bound [HEAD=0 EXPECT==1 @f0b4e33b] -->
    <!-- fn cold_bound, non-comment [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- test name [HEAD=1 EXPECT==1 @f0b4e33b GUARD MUTATION: rename the test fn] -->
    <!-- GSD_MM_STRICT_TIMING, non-comment [HEAD=1 EXPECT>=1 @f0b4e33b GUARD MUTATION: delete the strict-mode env check] -->
  </verify>
  <done>The SUMMARY has BASE, the alone timings, the stressed failure on the untouched tree (or both stressed passes, with the burner counts), the stressed pass after the edit with its wall time, and the strict-mode result. In default mode the test reads no wall-clock bound, and its correctness assertions and name are unchanged. One commit touches only tests/inbox_cli.rs.</done>
</task>

<task type="auto">
  <name>Task 2: Replace the races and fixed windows with handshakes and event waits (steer, driverctl_lock_race, input x2, gap scan)</name>
  <files>src/driver/steer.rs, tests/driverctl_lock_race.rs, src/input.rs, tests/driverctl_serve.rs</files>
  <read_first>
    - src/driver/steer.rs lines 1533-1590: `launcher_steer_a_held_lock_past_the_budget_still_writes_once_and_says_so`
    - tests/driverctl_lock_race.rs lines 152-191: `real_holder_is_still_refused_within_budget`, including the WR-09 comment
    - src/input.rs lines 100-200: `InputReader::spawn`, which moves the source into the thread, and `Drop`, which sets `Mode::Stop` without a join
    - src/input.rs lines 228-460: the `Fake` harness (`calls`, `in_poll`, `poll_delay_ms`, `violations`), `wait_until` (2 s guard), and both target tests
    - tests/driverctl_serve.rs lines 460-487: `gap_scan_tick_observes_verification_writes`
    - src/driverctl/serve.rs line 116: `pub const TICK`
  </read_first>
  <action>
**Before evidence, on the BASE tree (scratch edits, never committed).** Rebuild after each injection. Record FAILED and the panic line, then remove the injection with `git checkout -- <file>`.
- **Steer:** insert a 1500 ms `std::thread::sleep` right after the main thread's `taken_rx.recv()` in the steer test.
  - Run `rtk bypass cargo test --locked --lib -- --exact driver::steer::tests::launcher_steer_a_held_lock_past_the_budget_still_writes_once_and_says_so`.
  - Expect the `lock_timed_out: true` assertion to fail: the holder lets go at 3 s, before steer's 2 s budget ends at 3.5 s.
- **driverctl_lock_race:** insert a 400 ms `thread::sleep` right after `rx.recv()` in `real_holder_is_still_refused_within_budget`.
  - Run `rtk bypass cargo test --locked --test driverctl_lock_race -- --exact real_holder_is_still_refused_within_budget`.
  - Expect "the acquire succeeded": the holder lets go at 800 ms, inside the retry budget that now ends at 900 ms.
- **Input harness:** in `the_harness_sees_tty_reads_when_a_shell_out_skips_the_reader`, right after `wait_until("first poll", ...)`:
  - Store 1000 into `fake.poll_delay_ms`.
  - Take `c = fake.calls()`.
  - Call `wait_until("a slow poll in flight", || fake.calls() > c && fake.in_poll.load(Ordering::SeqCst))`.
  - Expect the "the harness must see tty reads" assertion to fail: the reader sleeps through the whole 200 ms window.

**The fixes (commit these):**

1. **Steer test (I-nhg-6).**
   - Add a local const `HOLDER_GUARD` of 30 s and use it for the holder's `release_rx.recv_timeout(...)` instead of the three-second literal.
   - The main thread already sends on `release_tx` and joins after `steer_run` returns; keep that order.
   - Add a comment: the holder keeps the lock until signaled, so `lock_timed_out` depends only on steer's own budget, and the guard is reached only if `steer_run` never returns.
2. **driverctl_lock_race `real_holder_is_still_refused_within_budget` (I-nhg-6).**
   - Add a second channel, `release_tx`/`release_rx`. The holder, after signaling that it is in, waits with `release_rx.recv_timeout(HOLDER_GUARD)` (a local 30 s const) instead of its 800 ms sleep, then drops the lock.
   - The main thread order becomes: measure `elapsed`, send on `release_tx` (ignore the error), join the holder, then run the existing match and assertions.
   - Delete the loose upper-bound assertion (budget plus ten seconds) and keep the `elapsed >= ACQUIRE_RETRY_BUDGET` assertion.
   - Rewrite the WR-09 comment to say that the holder now holds until the acquire has returned:
     - so a refusal can come only from the budget;
     - a budget-ignoring acquire fails once the guard releases (the acquire succeeds);
     - and the lower bound is the timing half of the property.
3. **input.rs `the_harness_sees_tty_reads_when_a_shell_out_skips_the_reader`.**
   - Keep `handoff.release_terminal()` and `at_start`.
   - Replace the fixed `std::thread::sleep(CHILD)` window with `wait_until("a tty read while the terminal is released", || fake.calls() > at_start && fake.violations() > 0)`.
   - Then take `at_end`, reclaim, and keep both assertions.
   - CHILD stays: `no_tty_read_while_a_shelled_out_child_owns_the_terminal` still uses it.
4. **input.rs `dropping_the_reader_stops_polling`.**
   - Replace the 100 ms settle sleep with `wait_until("the reader thread to exit", || Arc::strong_count(&fake) == 1)`.
   - Add a comment: the reader thread owns the only other clone, inside its `FakeSource`, and drops it when the thread returns. A count of 1 therefore means the thread has exited, which is the property, because `Drop` does not join.
   - Keep the `settled` sample, the 150 ms negative check and its assertion.
5. **tests/driverctl_serve.rs `gap_scan_tick_observes_verification_writes` (I-nhg-4).**
   - Import `gsd_meta_manager::driverctl::serve::TICK`.
   - Bound the poll loop by `TICK * 10` instead of the five-second deadline. Use the message "no gap-observed line within ten ticks", followed by the LOG.md dump as now.

**After evidence (scratch, never committed).**
- Re-apply each of the three injections on the fixed tree. Expect each test to pass; record it, then remove the injection.
- Mutation for test 4: in `impl Drop for InputReader`, delete the line that sets `Mode::Stop`. `rtk bypass cargo test --locked --lib -- --exact input::tests::dropping_the_reader_stops_polling` must fail with "timed out waiting for the reader thread to exit". Restore it with `git checkout -- src/input.rs` and re-apply the committed edits if needed. `git diff` must show only fixes 3 and 4.

Commit the four files, path-scoped.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib -- input::tests driver::steer::tests::launcher_steer_a_held_lock_past_the_budget_still_writes_once_and_says_so && rtk bypass cargo test --locked --test driverctl_lock_race --test driverctl_serve && [ "$(grep -v '^\s*//' src/driver/steer.rs | grep -c 'recv_timeout(std::time::Duration::from_secs(3))')" = 0 ] && [ "$(grep -v '^\s*//' tests/driverctl_lock_race.rs | grep -c 'from_millis(800)')" = 0 ] && [ "$(grep -v '^\s*//' tests/driverctl_lock_race.rs | grep -c 'ACQUIRE_RETRY_BUDGET + Duration::from_secs(10)')" = 0 ] && [ "$(grep -v '^\s*//' tests/driverctl_lock_race.rs | grep -c 'elapsed >= ACQUIRE_RETRY_BUDGET')" = 1 ] && [ "$(grep -v '^\s*//' tests/driverctl_serve.rs | grep -c 'no gap-observed line within 5 s')" = 0 ] && [ "$(grep -v '^\s*//' tests/driverctl_serve.rs | grep -c 'TICK')" -ge 2 ] && [ "$(grep -v '^\s*//' src/input.rs | grep -c 'strong_count')" = 1 ] && [ "$(grep -v '^\s*//' src/input.rs | grep -c 'std::thread::sleep(CHILD);')" = 1 ] && [ "$(grep -v '^\s*//' src/driver/steer.rs | grep -c 'HOLDER_GUARD')" -ge 2 ] && [ "$(grep -v '^\s*//' tests/driverctl_lock_race.rs | grep -c 'HOLDER_GUARD')" -ge 2 ]</automated>
    <!-- steer 3 s recv_timeout [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- lock_race 800 ms sleep [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- lock_race upper bound [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- lock_race lower bound [HEAD=1 EXPECT==1 @f0b4e33b GUARD MUTATION: delete the elapsed >= ACQUIRE_RETRY_BUDGET assertion] -->
    <!-- serve 5 s message [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- serve TICK [HEAD=0 EXPECT>=2 @f0b4e33b] -->
    <!-- input strong_count [HEAD=0 EXPECT==1 @f0b4e33b] -->
    <!-- input sleep(CHILD) [HEAD=2 EXPECT==1 @f0b4e33b] -->
    <!-- HOLDER_GUARD in steer.rs [HEAD=0 EXPECT>=2 @f0b4e33b] -->
    <!-- HOLDER_GUARD in driverctl_lock_race.rs [HEAD=0 EXPECT>=2 @f0b4e33b] -->
  </verify>
  <done>The SUMMARY records, for each of the three injections, FAILED on BASE (with the panic line) and passed after the fix, plus the Drop mutation failing the converted drop test. None of the five tests waits on a fixed window or races a fixed margin anymore. Test names are unchanged. One commit touches exactly the four files, and no injection or mutation is committed.</done>
</task>

<task type="auto">
  <name>Task 3: Replace the two sub-2-second property clocks with cfg(test) counters, prove each with a mutation, sweep, run the final gates, write the SUMMARY</name>
  <files>src/driver/lock.rs, src/oneoff/land.rs, src/envelope/ledger.rs</files>
  <read_first>
    - src/driver/lock.rs lines 395-425 (`acquire_at_with_retry`, its sleep at line 419) and lines 476-507 (the existing cfg(test) items before `mod tests`)
    - src/oneoff/land.rs lines 136-170 (`take_land_lock`, `try_land_lock`) and lines 1630-1660 (the target test)
    - src/envelope/ledger.rs:
      - lines 50-60 (the MAX_LEDGER_BYTES doc that names the test-only budget const)
      - lines 400-452 (the stat check at 406-436, append, the whole-file read at 449)
      - lines 985-992 (the test-only const)
      - lines 1085-1125 (the target test)
    - src/state_reader/owner_items/mod.rs lines 223-228 and 252-258 (the CACHE_HITS shape to copy)
  </read_first>
  <action>
**1. lock.rs and land.rs (I-nhg-5).**
- Add a `#[cfg(test)] thread_local!` block holding `pub(crate) static RETRY_SLEEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };`. Put its doc comment inside the block ("retry sleeps taken by this thread, so a test can tell a refusal at once from a waited refusal"). Place it with the other cfg(test) items before `mod tests`.
- In `acquire_at_with_retry`, directly before the `std::thread::sleep` of the retry, add a `#[cfg(test)]` statement that increments it, as CACHE_HITS does.
- In land.rs `the_land_lock_file_is_unlinked_when_released`, remove the `started` instant and the 100 ms elapsed assertion. Instead:
  - read `crate::driver::lock::RETRY_SLEEPS` before `try_land_lock`;
  - assert it is unchanged after the refusal ("try_land_lock refuses at once: no retry sleep");
  - then, after the existing `take_land_lock(...).is_err()` assertion, assert it grew ("the take waited its bounded time"). This proves the counter sees the retry path.
- All other assertions stay.

**2. ledger.rs (I-nhg-5).**
- Add a private `#[cfg(test)] thread_local!` block with `static LEDGER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };` and its doc comment inside.
- Increment it with a `#[cfg(test)]` statement directly before the whole-file `std::fs::read(&path)` in `record_and_check_in`.
- In `t_19_117_unbounded_work_is_bounded`:
  - Remove `started`, `millis` and the speed assertion.
  - Take `reads_before` before `attempt`, and assert the counter is unchanged after the refusal: "refused from the stat alone: the ledger was never read". The existing length assertion already shows nothing was appended.
  - Then prove the counter is live: `set_len(0)` the same file, call `attempt` again, expect Ok, and assert the counter rose by exactly 1.
  - Keep the refusal-text and no-time-limit assertions, and the 202,000,000-byte sparse input.
- Delete the now-unused test-only const `COUNT_BUDGET_SECS` (line 991, with its doc).
- Correct the MAX_LEDGER_BYTES doc (lines 56-58) so it states the five-second counting budget the bound was sized against without naming that constant.

**3. Mutations (scratch, never committed).** For each, run the single test, record FAILED and the panic line, then `git checkout -- <file>` and re-apply the committed edits if needed.
- **M1:** in `try_land_lock`, call `acquire_at_with_retry(&path, run_id, std::process::id(), LAND_LOCK_WAIT)` instead of `acquire_at`. `rtk bypass cargo test --locked --lib -- --exact oneoff::land::tests::the_land_lock_file_is_unlinked_when_released` must fail on the no-retry-sleep assertion.
- **M2:** move the whole-file read statement in `record_and_check_in`, together with its counter statement, to just above the `if let Ok(metadata) = std::fs::metadata(&path)` block. `rtk bypass cargo test --locked --lib -- --exact envelope::ledger::tests::t_19_117_unbounded_work_is_bounded` must fail on the never-read assertion while the length assertion holds. This shows the counter, not the clock, now catches a read before the refusal.

**4. Sweep.**
- Re-run `rtk bypass grep -rnE --include=*.rs 'started\.elapsed\(\) *[<>]|^\s*elapsed *[<>]|millis \* 4 <|stamp > std::time::Instant::now|cold < bound|lib < bound' src tests`. The planner counted 30 hits at f0b4e33b. Expect the count at BASE minus 3 (land, ledger and the lock_race upper bound are gone).
- Map every remaining hit to a row of the objective's tables. Classify any unmapped hit by I-nhg-1 and report it under "New sites" in the SUMMARY without editing it.

**5. Commit and write the SUMMARY.**
- Commit the three files, path-scoped.
- Write `.planning/quick/261201-nhg-wall-clock-test-audit-find-remaining-tests-asserting-on-wall/261201-nhg-SUMMARY.md` in the 261201-bw9 shape:
  - frontmatter with quick_id, status, base, commits and files_modified;
  - the audit method;
  - a Converted table (test, file, was, now, evidence);
  - the Left-alone list from the objective, grouped by class with the reason and the margin, plus any New sites;
  - the evidence table (stress, injections, mutations);
  - the inferred decisions I-nhg-1..8, with the I-nhg-2 flag for the coordinator;
  - deviations, gates, and "Other flaky tests seen".
  </action>
  <verify>
    <automated>: "${BASE:?export BASE, the commit recorded in Task 1 step 0}" && rtk bypass cargo test --locked --lib -- oneoff::land::tests::the_land_lock_file_is_unlinked_when_released envelope::ledger::tests && [ "$(grep -v '^\s*//' src/oneoff/land.rs | grep -c 'from_millis(100)')" = 0 ] && [ "$(grep -c 'COUNT_BUDGET_SECS' src/envelope/ledger.rs)" = 0 ] && [ "$(grep -v '^\s*//' src/driver/lock.rs | grep -c 'RETRY_SLEEPS')" -ge 2 ] && [ "$(grep -v '^\s*//' src/oneoff/land.rs | grep -c 'RETRY_SLEEPS')" -ge 2 ] && [ "$(grep -v '^\s*//' src/envelope/ledger.rs | grep -c 'LEDGER_READS')" -ge 3 ] && pd(){ t=$(grep -nE '^(pub\(crate\) )?mod tests \{' "$1" | head -1 | cut -d: -f1); d=$(git diff -U0 "$BASE" -- "$1") || return 1; printf '%s\n' "$d" | awk -v T="$t" '/^@@/{split($3,h,/[+,]/); n=h[2]; next} /^(\+\+\+|---)/{next} /^\+/{ if (n < T) print; n++; next} /^-/{ if (n < T) print }'; } && L=$(pd src/driver/lock.rs) && E=$(pd src/envelope/ledger.rs) && O1=$(pd src/oneoff/land.rs) && O2=$(pd src/input.rs) && O3=$(pd src/driver/steer.rs) && [ -z "$(printf '%s\n' "$L" | grep -vE '^\+[[:space:]]*(#\[cfg\(test\)\]|thread_local! \{|\}|//.*|pub\(crate\) static RETRY_SLEEPS: .*|RETRY_SLEEPS\.with\(.*)?$')" ] && [ -z "$(printf '%s\n' "$E" | grep -vE '^\+[[:space:]]*(#\[cfg\(test\)\]|thread_local! \{|\}|//.*|static LEDGER_READS: .*|LEDGER_READS\.with\(.*)?$|^-[[:space:]]*//')" ] && [ -z "$O1$O2$O3" ] && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings && rtk bypass cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings && rtk bypass cargo test --locked && [ -z "$(git status --porcelain -- src tests)" ]</automated>
    <!-- land 100 ms literal, non-comment [HEAD=1 EXPECT==0 @f0b4e33b] -->
    <!-- ledger budget const, all lines [HEAD=4 EXPECT==0 @f0b4e33b] -->
    <!-- RETRY_SLEEPS in lock.rs [HEAD=0 EXPECT>=2 @f0b4e33b] -->
    <!-- RETRY_SLEEPS in land.rs [HEAD=0 EXPECT>=2 @f0b4e33b] -->
    <!-- LEDGER_READS [HEAD=0 EXPECT>=3 @f0b4e33b] -->
    <!-- elapsed-assertion sweep from action step 4 [HEAD=30 EXPECT==27 @f0b4e33b]; if sibling merges moved BASE, expect the count at BASE minus 3 -->
    <!-- production-region diff gate: dry-run at BASE=HEAD prints GATE-OK; a bad BASE makes it fail (planner checked both) -->
  </verify>
  <done>Both property clocks are gone, and each counter is proven by its mutation (M1 and M2 FAILED, then reverted). Outside `mod tests`, lock.rs and ledger.rs add only cfg(test) counter lines and the one doc correction, and land.rs, input.rs and steer.rs show no change. The sweep is reconciled. fmt, host clippy, both cross-target clippy runs and the full `cargo test --locked` are green. The SUMMARY has the converted table, the left-alone list with reasons and margins, all evidence, and the inferred decisions. `git status` is clean apart from the untracked SUMMARY if worktree isolation refuses the main-checkout path, which the SUMMARY then says.</done>
</task>

</tasks>

<threat_model>
ASVS level 1, block on high. This plan changes tests and adds `#[cfg(test)]` instrumentation. Release behaviour must not change, and the tests must keep proving what they proved, without a clock.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| test suite -> release gate | `cargo test --locked` gates releases. A converted test that became vacuous would let a regression ship. |
| test -> dev machine | Stress runs start CPU burners, and injections and mutations edit the tree temporarily. |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-nhg-01 | Tampering | test integrity of the eight converted tests | high | mitigate | Each conversion is proven to still fail on its bug: three delay injections (FAIL at BASE, pass after), the Drop mutation, M1 and M2. The counters assert non-vacuity in the same test (take_ grows RETRY_SLEEPS; a small ledger read grows LEDGER_READS by exactly 1). Test names and inputs stay byte-identical. |
| T-nhg-02 | Elevation of privilege | non-test code of lock.rs and ledger.rs | medium | mitigate | Only `#[cfg(test)]` items and statements are added outside `mod tests`, plus one doc-line correction. Task 3's production-region diff gate enforces this mechanically, and land.rs, input.rs and steer.rs must show no production-region diff at all. |
| T-nhg-03 | Denial of service | race fixes and widened guards | medium | mitigate | No guard is removed. Handshakes carry a 30 s guard, and the gap wait is bounded by TICK x 10, so a regression fails within a bound instead of hanging the suite. |
| T-nhg-04 | Repudiation | audit completeness | low | mitigate | The Task 3 sweep re-counts the elapsed-assertion sites against BASE and maps each one to a listed row. Unmapped sites are reported, not silently edited. |
| T-nhg-05 | Denial of service | stress burners on the shared dev machine | low | mitigate | Burners run under `timeout 300` on one CPU and are stopped with `kill $(jobs -p)` from the starting shell only, never pkill or killall. `pgrep -cx yes` must read 0 afterwards. |
| T-nhg-06 | Tampering | scratch injections and mutations | medium | mitigate | Every injection and mutation is reverted with `git checkout -- <file>` before its task's commit. The final `git status --porcelain -- src tests` must be empty, and the SUMMARY names each scratch edit. |
| T-nhg-SC | Tampering | cargo installs | high | mitigate | No dependency or feature is added. Cargo.toml and Cargo.lock are untouched, and every cargo call uses `--locked`. |
</threat_model>

<verification>
- Task 1: the inbox cold-run test fails under the stress profile at BASE and passes after. Default mode has no clock, and strict mode still enforces 1 s.
- Task 2: three injections FAIL at BASE and pass after; the Drop mutation fails the converted drop test; the gap wait is bounded by TICK.
- Task 3: M1 and M2 fail the counter tests; the production-region gate is clean; the sweep is reconciled.
- Final gates: `cargo fmt --check`; `rtk bypass cargo clippy --all-targets --locked -- -D warnings`; `rtk bypass cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`; `rtk bypass cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings`; `rtk bypass cargo test --locked`; `git status` clean.
</verification>

<success_criteria>
- None of the eight listed tests passes or fails on how fast the machine is. The deterministic replacement in each has been shown to catch the bug that the clock or race guarded.
- Every wall-clock test left alone appears in the SUMMARY with its class, reason and margin, and the I-nhg-2 deviation is flagged for the coordinator.
- No production behaviour change, no new dependency, test names unchanged, all gates green, three path-scoped commits.
</success_criteria>

<output>
Create `.planning/quick/261201-nhg-wall-clock-test-audit-find-remaining-tests-asserting-on-wall/261201-nhg-SUMMARY.md` when done.
</output>
