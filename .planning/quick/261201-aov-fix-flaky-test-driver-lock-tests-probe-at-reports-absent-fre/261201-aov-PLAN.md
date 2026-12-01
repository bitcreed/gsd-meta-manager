---
quick_id: 261201-aov
mode: quick
phase: quick-261201-aov
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/driver/lock.rs
  - src/ui/screens/driver_run.rs
autonomous: true
requirements: [QUICK-261201-aov]

estimate:
  tokens: 130000
  raw_tokens: 130000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - "Before any fix, on the untouched tree, the SUMMARY records: the target test run alone 200 times (the item's literal loop; expected 0 failures, because nothing else in that process spawns), the full lib suite run 20 times under `taskset -c 0-3 --test-threads=16` (best effort, count recorded even if 0), and the scratch amplifier (the real test body called N=2000 times) with a 4-thread spawn storm (at least 1 failure, every one carrying signature S1 `dropping the guard releases the lock` or S2 `uncontended acquire`, S3 = 0) and with no storm (0)."
    - "Root cause stated with that evidence: when a sibling libtest thread calls `Command::spawn`, the child gets a copy of every open descriptor, the RunLock's and a probe's included. `O_CLOEXEC` closes the copy at the child's exec, not before. `flock` state lives on the open file description, so a guard dropped (or a probe's shared hold released) inside that window stays held until the child execs. Production readers already treat a briefly held lock conservatively, so the test is the wrong side (I-aov-1)."
    - "After the fix, the same amplifier at the same N and storm width shows S1 = S2 = S3 = 0. The alone loop is 0/200. The full-lib loop shows no failure of the target test or of `ui::screens::driver_run::tests::a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed`. The target test keeps its four assertion messages, its `!path.exists()` check and its `drop(guard)` unchanged."
    - "`a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed` (same mechanism; it failed in the planner's full-lib stress run 15 of 24) waits for the release through the same helper. Its amplifier is measured before and after."
    - "src/driver/lock.rs docs no longer claim that dropping a RunLock, or the probe's File, releases the lock at that instant regardless of forks. Fact 3, the RunLock doc and the probe_at doc name the fork-to-exec window. No line of non-test code in src/ changes."
    - "Gates: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --lib` are green. No scratch stress test remains, and `git status` is clean."
  artifacts:
    - path: src/driver/lock.rs
      provides: "#[cfg(test)] FORK_WINDOW_BUDGET and probe_after_release; the fixed probe_at_reports_absent_free_and_held; fact 3 / RunLock / probe_at doc corrections"
      contains: "pub(crate) fn probe_after_release"
    - path: src/ui/screens/driver_run.rs
      provides: "the stale/crashed test waits for the dropped guard's release before the free read"
      contains: "probe_after_release(&run_lock_path(&run_dir))"
  key_links:
    - from: src/ui/screens/driver_run.rs
      to: src/driver/lock.rs
      via: "crate::driver::lock::probe_after_release (cfg(test), pub(crate)) called right after drop(lock)"
      pattern: "probe_after_release"
    - from: src/driver/lock.rs
      to: src/driver/lock.rs
      via: "probe_at_reports_absent_free_and_held calls acquire_at_with_retry with FORK_WINDOW_BUDGET and probe_after_release after drop(guard)"
      pattern: "FORK_WINDOW_BUDGET"
---

<!-- planner-discipline-allow: aov_scratch -->
<!-- The scratch stress tests are named in the actions on purpose: they are created, measured and deleted inside the task, and the negative gate proves the deletion. -->

<objective>
Fix the flaky `driver::lock::tests::probe_at_reports_absent_free_and_held` at its root cause. First reproduce it under stress, then fix the wrong side, then show the same stress passing.

The planner did the root-cause groundwork, measured on this machine (16 CPUs, load average 14-19 from a parallel phase, with master's lib test binary):
- The target test alone, 200 runs: 0 failures.
- The `driver::` filter (179 tests) at `--test-threads=16`, 60 runs: 0 failures.
- The full lib (3949 tests) at `--test-threads=32`, 24 runs: 1 failing run. The failure was the sibling `ui::screens::driver_run::tests::a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed` at `src/ui/screens/driver_run.rs:5396`. Its rows still read `stale` / `running` after `drop(lock)`, so the lock still probed Held.
- A standalone replica of the test's sequence (same rustix `flock` calls: write, shared probe, exclusive acquire, shared probe, drop, shared probe), run 20000 times with 4 sibling threads each looping `Command::new("true").status()`: the post-drop probe read Held 2111 times and the acquire after a Free probe was refused 240 times. Without the storm, both were 0 of 20000.
- Five earlier SUMMARYs saw the target fail once each "under load". Quick 261201-89h recorded the message: "dropping the guard releases the lock", Held, expected Free.

Mechanism (hypothesis that Task 1 must confirm in the real crate): when a sibling libtest thread spawns a process, the child gets a copy of every open descriptor. `O_CLOEXEC` closes those copies at the child's exec, not one instruction before. `flock` state belongs to the open file description, so two things can happen inside that window:
- The guard's description survives `drop(guard)`, and the final probe reads Held: signature S1.
- The preceding Free probe's shared hold survives, and the following `acquire_at` gets `EWOULDBLOCK` and becomes `HeldByUnknownRun`: signature S2.

Quicks 260917-lkg (ETXTBSY) and 260917-nhc (setpgid) closed earlier sibling-thread hazards in this repo. Quick 261103-hx7 already fixed this same lock case for one test in `src/oneoff/store.rs` (~1186) with a bounded poll.

Purpose: the release gate and every full `cargo test` must be deterministic. A gate that flakes gets rerun until green, and that habit lets a real lock regression through.

Output: a `#[cfg(test)]` release-wait helper in `src/driver/lock.rs`, the two fixed tests, the corrected lock docs, and before/after stress numbers in the SUMMARY.

Inferred decisions (unattended run, recorded here and in the SUMMARY):
- I-aov-1: the test is wrong, not the code. Every production reader treats a briefly held lock conservatively:
  - `src/launcher/stop.rs` 150/162 polls.
  - `src/launcher/run.rs` 1544 polls.
  - `src/oneoff/recycle.rs` 480/682 treat anything but Free as busy.
  - The launcher and `src/launcher/push.rs` acquire through `acquire_at_with_retry`.
  - `driver_frontmatter` maps Held to Held.

  Nothing in production needs a release to be visible the instant the guard drops. A code-side fix was considered and rejected: an explicit `LOCK_UN` in a `Drop` for RunLock, and likewise at the end of `probe_at`. It would add the second release path that the RunLock doc (lines 121-125) rules out, and no consumer needs what it would buy.
- I-aov-2: the helper is a `#[cfg(test)] pub(crate)` function plus a const at lock.rs module level, after the `fifo_test_support` precedent in `src/state_reader/driver_frontmatter.rs`. It polls for 30 s at 25 ms intervals, the `*_within` idiom of quicks 260917-k6y, -lkg and -nhc. That is a hang bound, not a timing expectation. It retries only on Held. The existing 5 s / 20 ms poll in `src/oneoff/store.rs` works and stays as it is.
- I-aov-3: the sibling `driver_run` test gets the same fix. It has the same mechanism, it failed in the planner's stress run, and the user's standing rule is "fix bugs you find along the way".
- I-aov-4: three lock.rs doc claims are wrong in a multithreaded process that spawns, which the TUI, the launcher and every test binary all are. Fact 3, the RunLock doc and the probe_at doc get corrected, because claims that are now wrong are always corrected.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@.planning/STATE.md (frontmatter and Current Position only)
@./CLAUDE.md
@src/driver/lock.rs (whole file, 855 lines. Facts 1-7: 1-56, fact 3: 22-30, fact 7: 50-56. RunLock: 112-154 (first doc line 112, no-Drop rule 121-125). acquire_at: 265-333. acquire_at_with_retry: 395-419. probe_at doc and body: 439-466 (release parenthetical 445-446). mod tests from 468. Target test: 546-573.)
@src/ui/screens/driver_run.rs (read by line range only: test `a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed` 5353-5402; its local `use crate::driver::lock::{acquire_at, run_lock_path};` is at 5355, `drop(lock);` at 5393)
@src/oneoff/store.rs (read only, 1172-1199: the existing drop-then-poll precedent and its mechanism comment)
@src/state_reader/driver_frontmatter.rs (read only: 795-806 probe-to-Seen mapping; 1030-1060 the `fifo_test_support` cfg(test) pub(crate) precedent)

Constraints from the coordinator:
- The work happens in an isolated worktree.
- Do not touch `.planning/ROADMAP.md`, `.planning/STATE.md` or any phase 39/40 artifact; the coordinator owns those.
- A parallel phase may land commits on master.
- Checks that depend on raw cargo output run through `rtk bypass` (the RTK hook strips lines).
- Conventional commits, path-scoped `git commit -- <paths>`, never `git add -A`.
- US spelling.

Sibling items in this batch own other files: 261201-aow owns `tests/launcher_bridge.rs` and `src/launcher/`; 261201-aox owns the owner inbox and handoff readers; 261201-aoy owns `src/state_reader/config_json.rs`, `src/ui/screens/detail.rs` and `docs/GSD-CORE-SYNC.md`. Do not edit their files.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Measure the flake on the untouched tree, prove the fork-window mechanism, fix probe_at_reports_absent_free_and_held</name>
  <files>src/driver/lock.rs</files>
  <behavior>
    - Before (red): the scratch amplifier calls the real `probe_at_reports_absent_free_and_held()` N=2000 times with W=4 sibling threads looping `Command::new("true").status()`. At least 1 call panics, and every panic payload carries S1 ("dropping the guard releases the lock") or S2 ("uncontended acquire"); S3 (anything else) is 0.
    - Before (control): the same amplifier with W=0 has 0 panics.
    - After (green): W=4 at the same N gives S1 = S2 = S3 = 0, and W=0 gives 0.
    - Alone loop: 200 runs of the target test alone, 0 failures both before and after.
  </behavior>
  <action>
Work in the isolated worktree. Record `git rev-parse HEAD` as BASE in the SUMMARY. Create a log directory outside the repo with `mktemp -d`; no stress log goes inside the repo.

Step 1, build. Run `rtk bypass cargo test --locked --lib --no-run`. Take the lib unit-test binary from its line "Executable unittests src/lib.rs (target/debug/deps/gsd_meta_manager-HASH)"; call it BIN. A cold worktree build takes minutes; that is expected.

Step 2, control loop (no edits yet). Run BIN 200 times with the arguments `--exact driver::lock::tests::probe_at_reports_absent_free_and_held`, count the non-zero exits, and record the count. This is the item's literal stress form. The planner measured 0/200, because a lone test has no sibling thread that spawns. Record that zero as evidence for the mechanism, not as a failed reproduction.

Step 3, real-suite loop before. Run BIN with no filter 20 times as `taskset -c 0-3 BIN --test-threads=16`, each run to its own log file. The 4-CPU set mimics the pre-tag container; if `taskset` is missing, run without it and say so. Run this to completion before Step 4 rebuilds BIN.
- Count the runs in which the target test or `ui::screens::driver_run::tests::a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed` appears in the failures list.
- List any other failing test by name and first panic line. Record these and do not fix them here.
- The count is best effort: record it even if it is 0. The amplifier in Step 4 is the required red.

Step 4, scratch amplifier before. It is never committed. Append a temporary `#[test] fn aov_scratch_storm()` at the end of lock.rs's `mod tests`:
- It reads N from env `AOV_N` (default 2000) and the storm width W from env `AOV_W` (default 4; W=0 is the quiet control).
- It starts W threads. Each loops `std::process::Command::new("true").status()` until a shared `AtomicBool` stop flag is set, and counts its spawns.
- It silences the panic hook for the duration with `std::panic::take_hook` / `set_hook`, and restores it at the end. This is safe because the run uses `--exact`, so no other test shares the hook.
- It calls `probe_at_reports_absent_free_and_held()` N times, each inside `std::panic::catch_unwind`. It downcasts each payload to String or &str and classifies it: S1 if the text contains "dropping the guard releases the lock", S2 if it contains "uncontended acquire", S3 otherwise. It keeps the first S3 text.
- It sets the stop flag, joins the storm and prints one line with eprintln: `aov N=.. W=.. spawned=.. S1=.. S2=.. S3=..` plus the first S3 text if there is one.

Run it with `rtk bypass cargo test --locked --lib -- --exact driver::lock::tests::aov_scratch_storm --nocapture`, once with AOV_W=4 and once with AOV_W=0, and record both lines. The planner's replica predicts S1 near 10% of N, S2 near 1%, and S3 = 0 with the storm; everything is 0 without it.

Decision gate:
- Go on to Step 5 only if W=4 gives S1+S2 >= 1, W=0 gives 0, and S3 = 0.
- If W=4 gives 0, rerun with AOV_N=10000. If that is still 0, give the storm's Command an empty `pre_exec` closure (unsafe, scratch only; it forces the fork path instead of posix_spawn) and rerun.
- If all of that stays at 0, stop. Return a checkpoint with the measurements and do not fix blind.
- If S3 > 0, read that payload and investigate it before any fix. It would be a second cause that this plan does not cover.

Step 5, the fix (per I-aov-1 and I-aov-2). Add two items at lock.rs module level, between the end of `probe_at` and `#[cfg(test)] mod tests`. Each carries its own `#[cfg(test)]` attribute at column 0.
- `pub(crate) const FORK_WINDOW_BUDGET: Duration = Duration::from_secs(30);`
- `pub(crate) fn probe_after_release(path: &Path) -> LockProbe`. It calls `probe_at`. On anything but `LockProbe::Held` it returns that result at once. On Held it sleeps 25 ms and probes again until FORK_WINDOW_BUDGET has elapsed since the first probe, then returns the last result, which is Held.

Write the doc comment of `probe_after_release` so it states:
- the mechanism: a sibling test thread's spawn gives the child a copy of every open descriptor, the forked child holds that copy until its exec, and `O_CLOEXEC` closes it there and not before; `flock` lives on the open file description, so a guard dropped in that window stays held until the child execs;
- that only Held is retried: Free, Absent and Unknown return on the first probe, and a lock that never releases still comes back Held after the budget;
- that it is test-only and that production readers already tolerate the window (fact 3).

The word "forked" must appear in that doc.

In `probe_at_reports_absent_free_and_held`, make exactly two code changes:
- Replace the `acquire_at(&path, "r1", 1)` call with `acquire_at_with_retry(&path, "r1", 1, FORK_WINDOW_BUDGET)`, keeping its `.expect("uncontended acquire")`. Above it, add a one-line comment: a sibling test's forked child can still hold the Free probe's shared lock, and acquirers retry through that by contract (fact 7). The acquire's own uncontended single-shot behavior stays covered by `a_holder_record_round_trips_through_the_lock_file`.
- Replace the last `probe_at(&path)` (the one after `drop(guard)`) with `probe_after_release(&path)`. Above it, add a one-line comment: a sibling test's forked child can hold the guard's descriptor until its exec.

Leave everything else byte-identical: the first three probes, all four assertion messages, the `assert!(!path.exists(), ...)` and `drop(guard)`.

Step 6, after. Rebuild and rerun the amplifier at the same N with AOV_W=4 (with the `pre_exec` variant too, if Step 4 needed it) and with AOV_W=0. Record both lines; expected S1 = S2 = S3 = 0. Rerun the Step 2 control loop against the rebuilt BIN (path from the same "Executable unittests src/lib.rs" line) and record it; expected 0/200. Then delete `aov_scratch_storm` entirely.

Commit only this file. Command: `git commit -m "fix(quick-261201-aov): wait out a sibling fork's copy of the lock in probe_at_reports_absent_free_and_held" -- src/driver/lock.rs`. In the body, give the mechanism in one paragraph and the before/after numbers from Steps 2, 3, 4 and 6.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && rtk bypass cargo test --locked --lib driver::lock::tests:: -- --test-threads=16 && test "$(grep -c 'pub(crate) fn probe_after_release' src/driver/lock.rs)" -ge 1 && test "$(grep -c 'acquire_at_with_retry(&path, "r1", 1, FORK_WINDOW_BUDGET)' src/driver/lock.rs)" -ge 1 && test "$(grep -c 'probe_after_release(&path)' src/driver/lock.rs)" -ge 1 && test "$(grep -c '"dropping the guard releases the lock"' src/driver/lock.rs)" -ge 1 && test "$(grep -c '"uncontended acquire"' src/driver/lock.rs)" -ge 1 && test "$(grep -v '^\s*//' src/driver/lock.rs | grep -c aov_scratch)" -eq 0 && echo T1-OK</automated>
    Baselines, measured on master:
    - helper definition: [HEAD=0 EXPECT>=1 @5ef72d9e]
    - retry call: [HEAD=0 EXPECT>=1 @5ef72d9e]
    - `probe_after_release(&path)` call: [HEAD=0 EXPECT>=1 @5ef72d9e]
    - S1 message, which must survive: [HEAD=1 EXPECT>=1 @5ef72d9e GUARD MUTATION: rewording or deleting the post-drop assertion message]
    - S2 message, which must survive: [HEAD=1 EXPECT>=1 @5ef72d9e GUARD MUTATION: rewording or deleting the acquire's expect message]
    - `aov_scratch` must be gone at commit: [HEAD=0 EXPECT==0 @5ef72d9e GUARD MUTATION: committing the scratch amplifier test]
  </verify>
  <done>
    The SUMMARY holds BASE, the Step 2 / Step 3 / Step 4 numbers measured on the untouched tree, the decision-gate outcome, and the Step 6 numbers at the same N and W. The storm shows at least 1 failure before, all S1/S2, and 0 after; the quiet control is 0 both times. The target test uses `acquire_at_with_retry` with FORK_WINDOW_BUDGET and `probe_after_release` after the drop, and its assertions are otherwise byte-identical. The scratch test is gone, and one `fix(quick-261201-aov)` commit touches only src/driver/lock.rs.
  </done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Same wait in the driver_run stale/crashed test, sweep for the pattern, correct the lock.rs release claims</name>
  <files>src/ui/screens/driver_run.rs, src/driver/lock.rs</files>
  <behavior>
    - Before (red): a scratch amplifier calls `a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed()` N=500 times with a W=4 spawn storm. At least 1 call panics with a rows dump that contains "stale". With W=0 there are 0 panics.
    - After (green): W=4 at the same N gives 0 panics, and W=0 gives 0.
  </behavior>
  <action>
Step 1, measure before. Append a temporary `#[test] fn aov_scratch_storm_driver_run()` to `src/ui/screens/driver_run.rs`'s `mod tests`. Give it the same shape as Task 1's amplifier (AOV_N default 500, AOV_W default 4, the silenced hook, catch_unwind, a joined storm, one eprintln line). It calls `a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed()`.

Classify the payloads: S1 if the text contains "stale" (the reader still saw the lock held after the drop), S3 otherwise.

Run it with `rtk bypass cargo test --locked --lib -- --exact ui::screens::driver_run::tests::aov_scratch_storm_driver_run --nocapture` at W=4 and W=0, and record both lines. If W=4 gives 0 at N=500, raise it to N=2000, then try the `pre_exec` storm variant. If it is still 0, record that and apply the fix anyway. The planner saw this exact test fail in a real full-lib run (rows showing `stale` after `drop(lock)`), and Task 1 proved the mechanism. If S3 > 0, investigate that payload first.

Step 2, the fix (per I-aov-3).
- In that test's local import at line 5355, extend `use crate::driver::lock::{acquire_at, run_lock_path};` to also bring in `probe_after_release` and `LockProbe`.
- Directly after `drop(lock);`, insert `assert_eq!(probe_after_release(&run_lock_path(&run_dir)), LockProbe::Free, "the dropped guard's run lock reads free before the crashed read");`. Above it, add a one-line comment: a sibling test's forked child holds the guard's descriptor until its exec, and the reader below would otherwise still see the lock held and draw `stale`.
- Everything after that line stays byte-identical. One Free probe is enough. The parent's descriptor is closed, so no later fork can copy it. Once every child that copied it has exec'd, nothing holds the description, and the read that follows cannot flip back to Held.

Step 3, after. Rerun the amplifier at the same N (and variant) with W=4 and W=0 and record both lines; expected 0 and 0. Then delete `aov_scratch_storm_driver_run` entirely.

Step 4, sweep (I-aov-3, per the user's rule to fix bugs found along the way). Grep the tests in src/ and tests/ for two shapes:
- a dropped lock guard (RunLock, a DIRECTION.lock guard or a land lock) followed by a read that needs the lock free;
- a probe followed by `acquire_at(...)` with `.expect`/`.unwrap` on the same path.

Record a disposition for each site in the SUMMARY. The planner's sweep, which you confirm:
- `src/oneoff/store.rs` ~1186 already polls (quick 261103-hx7). Leave it.
- `tests/driverctl_liveness.rs` `free_lock` (line 55): no test in that binary spawns a process, so there is no fork window. Leave it.
- `tests/launcher_bridge.rs:475`: `drop(held)` is the last statement, and the file belongs to 261201-aow. Leave it.
- `src/app.rs:9797`: nothing after the drop needs the lock free. Leave it.
- `src/oneoff/land.rs` 1646-1664: the land lock is unlinked on release and the assertions check the path, not a probe. Leave it.

A new site gets the same fix only if both hold: it has one of the two shapes in a test binary whose tests spawn processes, and its file is outside the sibling items' files named in the context. Then add that file to this PLAN.md's `files_modified` before committing. Otherwise record it in the SUMMARY as a finding.

Commit: `git commit -m "fix(quick-261201-aov): wait for the release in the driver_run stale/crashed test" -- src/ui/screens/driver_run.rs`, plus any file the sweep added. Put the before/after amplifier numbers in the body.

Step 5, doc corrections in lock.rs (I-aov-4). These are doc comments only; no line of non-test code changes.
- (a) Fact 3 (module doc lines 22-30): after the `O_CLOEXEC` sentences, add that between a fork and the child's exec (any thread's spawn) the forked child holds a copy of every descriptor, the RunLock's included. The lock therefore outlives a drop until that child execs. Readers that must see a release wait for it: `stop` polls, `recycle` treats anything but Free as busy, acquirers retry (fact 7), and tests use `probe_after_release`.
- (b) RunLock's first doc line (line 112) now promises that the lock lives precisely as long as the value. Reword it to say the lock is alive while this value is, and after a drop until any child forked in the meantime has exec'd (fact 3).
- (c) `probe_at`'s doc parenthetical on when the shared lock is released (lines 445-446): add that a child forked during the probe holds that shared lock until its exec, which is one source of the probe-induced refusals that fact 7 retries through.

The word "forked" must appear in each of (a), (b) and (c).

Commit separately: `git commit -m "docs(quick-261201-aov): name the fork-to-exec window in lock.rs's release claims" -- src/driver/lock.rs`.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && rtk bypass cargo test --locked --lib -- ui::screens::driver_run::tests::a_held_lock_with_an_old_heartbeat_reads_stale_and_a_free_lock_reads_crashed driver::lock::tests:: && test "$(grep -c 'probe_after_release(&run_lock_path(&run_dir))' src/ui/screens/driver_run.rs)" -ge 1 && test "$(grep -c 'contains("\\u{2717} crashed")' src/ui/screens/driver_run.rs)" -ge 2 && test "$(grep -c 'alive for exactly as long as this value is' src/driver/lock.rs)" -eq 0 && test "$(grep -E '^\s*(//!|///)' src/driver/lock.rs | grep -c 'forked')" -ge 4 && test "$(grep -hv '^\s*//' src/driver/lock.rs src/ui/screens/driver_run.rs | grep -c aov_scratch)" -eq 0 && echo T2-OK</automated>
    Baselines, measured on master:
    - driver_run helper call: [HEAD=0 EXPECT>=1 @5ef72d9e]
    - crashed-row assertions, which must survive: [HEAD=2 EXPECT>=2 @5ef72d9e GUARD MUTATION: deleting or rewording either crashed-row assertion]
    - RunLock exactness claim: [HEAD=1 EXPECT==0 @5ef72d9e]
    - "forked" in doc comments (fact 3, RunLock, probe_at, helper): [HEAD=0 EXPECT>=4 @5ef72d9e]
    - `aov_scratch` must be gone at commit: [HEAD=0 EXPECT==0 @5ef72d9e GUARD MUTATION: committing either scratch amplifier test]
  </verify>
  <done>
    The SUMMARY holds the driver_run amplifier numbers before and after at the same N and W, and a sweep disposition for each site. The driver_run test asserts Free through `probe_after_release` right after `drop(lock)`, and everything after it is byte-identical. Fact 3, the RunLock doc and the probe_at doc name the forked-child window. No scratch test remains. There are two commits: a `fix(quick-261201-aov)` commit on driver_run.rs (plus any swept file) and a `docs(quick-261201-aov)` commit on lock.rs.
  </done>
</task>

<task type="auto">
  <name>Task 3: Re-stress the real suite and run the final gates</name>
  <files>src/driver/lock.rs, src/ui/screens/driver_run.rs</files>
  <action>
This task verifies only. It edits a file only if a gate fails, in which case fix the cause in the declared files and amend nothing: make a new commit.

Step 1. Rebuild BIN (`rtk bypass cargo test --locked --lib --no-run`, path from the "Executable unittests src/lib.rs" line). Rerun Task 1 Step 3's loop with identical settings: 20 runs of `taskset -c 0-3 BIN --test-threads=16`, logs in the mktemp directory. Record:
- the number of runs in which the target test or the driver_run stale/crashed test failed (expected 0);
- every other failing test by name and first panic line. Report these and do not absorb them; a flake in a sibling item's file belongs to that item.

Rerun Task 1's 200-run alone loop (expected 0). State in the SUMMARY that the amplifier numbers (Task 1 Steps 4/6, Task 2 Steps 1/3) are the statistical before/after proof, and that the 20-run loops confirm no other signature in the real suite.

Step 2. Prove that no non-test code in lock.rs changed. Compare BASE and the working tree, each cut at its first column-0 `#[cfg(test)]` line and with every line starting with optional whitespace and `//` removed: `diff <(git show BASE:src/driver/lock.rs | sed '/^#\[cfg(test)\]/,$d' | grep -vE '^\s*//') <(sed '/^#\[cfg(test)\]/,$d' src/driver/lock.rs | grep -vE '^\s*//')`. It must print nothing. Do the same for driver_run.rs, but cut at its `^mod tests {` line (`sed '/^mod tests {/,$d'`) instead. That file has `#[cfg(test)]` fixture helpers at 403 and 410 with non-test code after them, so a cut at the first `#[cfg(test)]` would skip most of the file. Its test module starts at line 3199.

Step 3. Gates: `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked --lib`. All must be green.

Step 4. Run `git status --porcelain`; it must show nothing from this item. Run `git log --oneline BASE..HEAD`; it must show exactly the three commits from Tasks 1 and 2, each touching only its named files (`git show --stat`). Write the SUMMARY, including I-aov-1 to I-aov-4, every measurement with its command, N, W and BASE, the sweep dispositions, and any other flaky test seen.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked --lib && test -z "$(git status --porcelain -- src/)" && echo T3-OK</automated>
  </verify>
  <done>
    The after loop shows 0 failures of the two fixed tests in 20 real-suite runs, and the alone loop is 0/200. The non-test diff of lock.rs and driver_run.rs is empty. fmt, clippy (-D warnings) and the lib tests are green, the worktree is clean, and the SUMMARY records every number against its command.
  </done>
</task>

</tasks>

<threat_model>
ASVS level 1, block on high. This change touches tests and doc comments only; no new input crosses a trust boundary.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| test process -> sibling child processes | Tests and the scratch storm spawn local programs (`true`). The only crossing is descriptor inheritance between fork and exec, and that crossing is this item's subject. |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-aov-01 | Tampering | `probe_after_release`, and `acquire_at_with_retry` in the target test (test integrity: a wait that hides a real lock regression) | medium | mitigate | Only Held is retried. Free, Absent and Unknown return on the first probe. A lock that never releases still fails after FORK_WINDOW_BUDGET on the unchanged `assert_eq!` with its original message, and the message gates in Task 1 pin it. The fix is shown working by measurement (storm S1+S2 > 0 before, 0 after), not assumed. |
| T-aov-02 | Elevation of privilege | production locking in `src/driver/lock.rs` (a weakened lock could allow a second concurrent run) | medium | mitigate | The helper and const are `#[cfg(test)]` and absent from the release binary. Task 3 Step 2's comment-stripped diff of everything before the first `#[cfg(test)]` must be empty, so acquire, probe, open and holder code are unchanged. The `Drop`/`LOCK_UN` code change was considered and rejected (I-aov-1). |
| T-aov-03 | Denial of service | the scratch storm and the poll | low | mitigate | The storm stops on a flag and is joined, and the scratch tests are deleted before commit (the `aov_scratch` gate). The poll is bounded at 30 s, so a regression fails rather than hangs. |
| T-aov-04 | Repudiation | stress evidence | low | mitigate | Every number in the SUMMARY carries its command, N, W, the BASE revision and its log directory; before-numbers are taken on the untouched tree. |
| T-aov-SC | Tampering | cargo installs | high | mitigate | This plan adds no dependency. Cargo.toml and Cargo.lock are untouched, and every cargo call uses `--locked`. |
</threat_model>

<verification>
- Task 1, before any edit: the alone loop, the real-suite loop and the storm/quiet amplifier are recorded. The decision gate passed: storm S1+S2 >= 1, quiet 0, S3 = 0.
- After each task, its automated verify prints `T1-OK` / `T2-OK` / `T3-OK`.
- At the end: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --lib` are green; the non-test diff of both files is empty; `git status` is clean; there are three commits from this item.
</verification>

<success_criteria>
- The flake is reproduced before the fix with the real test body (amplifier storm failures > 0, all S1/S2, quiet 0). The item's literal alone loop is recorded as 0 and explained.
- The root cause is named with evidence: a sibling thread's forked child holds the lock's open file description until its exec. The test is fixed, not the code, with the reasons recorded (I-aov-1).
- After the fix: 0 amplifier failures at the same N and W, 0 failures of the target and the driver_run test in 20 real-suite runs, and 0 in 200 alone runs.
- The driver_run sibling flake is fixed the same way and measured; lock.rs's three release claims are corrected; there is no production code change and no new dependency.
</success_criteria>

<output>
Create `.planning/quick/261201-aov-fix-flaky-test-driver-lock-tests-probe-at-reports-absent-fre/261201-aov-SUMMARY.md` when done. It contains:
- BASE;
- every measurement (alone loop, real-suite loop, amplifier storm and quiet, before and after) with its command, N, W and counts;
- the decision-gate outcome;
- I-aov-1 to I-aov-4;
- the sweep dispositions;
- the three commits;
- every other flaky test observed, by name, for its owner;
- any deviation from this plan, with its reason.
</output>
