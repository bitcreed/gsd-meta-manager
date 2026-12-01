---
phase: quick-261201-aow
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - tests/launcher_bridge.rs
  - .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-stress.sh
  - .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt
autonomous: true

must_haves:
  truths:
    - "A BEFORE failure rate was measured on the unfixed tree, before tests/launcher_bridge.rs was edited. It has two tally lines in stress-results.txt (mode=target and mode=file, 24 workers x 100 iterations each), each with target_failures >= 1. The tree field is the clean base commit. The recorded panic signatures are port-collision signatures."
    - "The root cause is recorded in the SUMMARY with evidence. The test harness's free_port helper releases its probe port before the bridge, a separate process started later, binds it, and any bind(:0) on the host can take the port in between. The bridge then exits 70, or the test's connect-retry loop reaches a foreign listener. Production is not affected: BRIDGE_PORT is the fixed 3128 inside a private, empty network namespace (src/launcher/sandbox.rs:84-87)."
    - "No test in tests/launcher_bridge.rs talks to a bridge until /proc shows that the bridge's own pid owns the LISTEN socket on 127.0.0.1:<port>. A bridge that exits 70 with its 'cannot bind 127.0.0.1:<port>' stderr line is restarted on a fresh port, with a bounded number of attempts. Every assertion the 8 tests had is still there."
    - "src/, Cargo.toml and Cargo.lock are byte-identical to the base commit. The fix is test-side because the defect is in the harness."
    - "The fixed harness still catches a broken bridge. Mutant M1 (relay nothing) fails the_bridge_pumps_tcp_to_the_egress_socket. Mutant M2 (bind always fails) fails the suite within bounds instead of retrying forever. Both mutants are reverted."
    - "An AFTER run on the committed fix repeats both BEFORE runs with identical parameters, and both AFTER tally lines read failed_runs=0 timeouts=0."
    - "cargo fmt --check, cargo clippy --all-targets --locked -- -D warnings and cargo test --locked --test launcher_bridge all pass."
  artifacts:
    - path: "tests/launcher_bridge.rs"
      provides: "bridge harness that confirms the port is owned before any connect (Bridge::listening) and retries on a lost port (Bridge::run_to_exit)"
      contains: "/proc/net/tcp"
    - path: ".planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-stress.sh"
      provides: "reproducible parallel stress harness (label, mode, workers, iterations, binary) shared by the BEFORE and AFTER runs"
      contains: "the_bridge_pumps_tcp_to_the_egress_socket"
    - path: ".planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt"
      provides: "one tally line per stress run plus per-test and per-signature failure counts"
      contains: "after mode="
  key_links:
    - from: "tests/launcher_bridge.rs"
      to: "src/launcher/bridge.rs"
      via: "EXIT_BIND_FAILED (70) plus the one stderr line 'gsd-meta-manager bridge: cannot bind 127.0.0.1:<port>' is the only retry signal Bridge::listening and Bridge::run_to_exit accept"
    - from: ".planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-stress.sh"
      to: "tests/launcher_bridge.rs"
      via: "runs the compiled launcher_bridge test binary (target/debug/deps/launcher_bridge-*) in parallel loops"
---

<objective>
Fix the flaky integration test `the_bridge_pumps_tcp_to_the_egress_socket` in
`tests/launcher_bridge.rs`. Reproduce the flake under parallel stress first, record
the measured root cause, fix the wrong side, and show that the same stress run passes
afterwards.

Purpose: the flake keeps showing up in full-suite runs whenever another lane is testing
on the same machine (261201-89m SUMMARY; 261103-hx7 called it "unreliable-by-design
(port race)"). Each time it costs a re-run and casts doubt on unrelated work.

Output: a fixed `tests/launcher_bridge.rs` harness, a stress script, and
`stress-results.txt` with the BEFORE and AFTER tallies.

Planner probe (evidence the plan is built on; the executor re-measures it in the
worktree and does not trust it). This used the prebuilt
`target/debug/deps/launcher_bridge-0b8325b0061b396a` on master 6fa5e55e, a 16-core host
with ip_local_port_range 32768-60999.
- Target test alone (`--exact`), 24 parallel loops x 40 runs: 4/960 failed. Two failed
  with `exactly one upstream request: []`: the request went to another process's
  listener. Two failed with `left: 2`: a foreign client's request was relayed through
  this test's bridge into its stub.
- Whole file, 24 x 40: 81/960 runs failed, and 23 of those were the target test. 7 of
  the 8 tests failed at least once. The only test that never failed was
  `a_busy_port_fails_before_starting_the_child`, the one test that holds its own port.
  Signatures:
  - `gsd-meta-manager bridge: cannot bind 127.0.0.1:N: Address already in use`
    (exit 70 instead of 7/143/127/126)
  - `the bridge never listened on N`
  - `exactly one upstream request: []` and `left: 2`
  - status-line failures and `Connection reset by peer`, from talking to a foreign
    bridge whose egress socket is dead

Mechanism: the `free_port` helper (tests/launcher_bridge.rs:192-199) binds
127.0.0.1:0, reads the port and drops the listener. The bridge child binds it only
after process startup. In that window, any bind(:0) on the host can take the port:
another test's stub, another `free_port` probe, or another test process. The bridge
then exits 70, or `Bridge::connect`'s 5 s retry loop (lines 236-251) connects to
whoever holds the port.

The production bridge is not involved. The launcher always passes the fixed
`BRIDGE_PORT` 3128, which is bound inside the sandbox's private, empty network
namespace (src/launcher/sandbox.rs:84-87). The race exists only because the test runs
the bridge in the shared host namespace. Rejected alternatives:
- A `--port 0` mode that reports the bound port: it would break bridge fact 5 (silent
  on stdout, one stderr line per failure) for a test-only consumer.
- A bound-but-not-listening SO_REUSEADDR placeholder socket through the rustix
  dev-dependency: it depends on subtle kernel bind-conflict rules, while the /proc
  ownership check below is a direct identity assertion.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@.planning/STATE.md
@CLAUDE.md
@tests/launcher_bridge.rs
@src/launcher/bridge.rs

Rules carried in from the orchestrator and the user's global instructions:
- Work in the isolated worktree. A parallel GSD phase 40 lane may land commits on
  master. Do not touch phase 39/40 artifacts or ROADMAP.md.
- RTK: a hook rewrites shell commands through `rtk`, which strips cargo output lines.
  Run any check that parses raw cargo output as `rtk bypass cargo ...`. The stress
  script runs the test binary directly and parses its own log files, so it is not
  affected.
- Commit path-scoped (`git commit -- <paths>`, never `git add -A`). Use conventional
  commits in this repo's flake-fix style (`docs(quick-261201-aow): ...` for harness and
  evidence, `fix(quick-261201-aow): ...` for the fix). Use US spelling. End with a
  clean `git status`.
- Read `.planning/STATE.md` only for project position. This item does not change
  STATE.md; the quick-batch coordinator records the item.
</context>

<tasks>

<task type="auto">
  <name>Task 1: Stress harness and the BEFORE baseline on the unfixed tree</name>
  <files>.planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-stress.sh, .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt</files>
  <action>
Do not edit tests/launcher_bridge.rs or anything under src/ in this task. The baseline
must measure the unfixed tree.

1. Record BASE = `git rev-parse --short HEAD` (clean tree). Build the test binary with
   `cargo test --locked --test launcher_bridge --no-run`. This also builds
   target/debug/gsd-meta-manager, which the tests run through CARGO_BIN_EXE. Resolve the
   binary as the newest `target/debug/deps/launcher_bridge-*` file that is executable
   and not a `.d` file. Use the worktree's own target directory; CARGO_TARGET_DIR is
   unset on this host.

2. Write `261201-aow-stress.sh` in the quick directory: bash, `set -u`, executable.
   - Arguments: `<label> <mode> <workers> <iterations> <test-binary>`.
   - Mode `target` runs the binary with the filter
     `the_bridge_pumps_tcp_to_the_egress_socket --exact`. Mode `file` runs it with no
     filter: all 8 tests in one process on default test threads, which is the
     cross-test interference case.
   - Start `<workers>` background loops. Each loop runs the binary `<iterations>` times
     under `timeout 60`, so a hang counts as a failure (exit 124) instead of stalling
     the run. Write each run's combined stdout and stderr to its own log file in a
     fresh `mktemp -d` directory. A non-zero exit is a failed run.
   - After `wait`, append one tally line to `stress-results.txt` next to the script:
     `<label> mode=<mode> workers=<W> iters=<N> runs=<R> failed_runs=<F> target_failures=<T> timeouts=<X> tree=<short HEAD><-dirty> nproc=<n> load=<first field of /proc/loadavg> date=<date -Is>`
     - target_failures counts logs that contain the line
       `test the_bridge_pumps_tcp_to_the_egress_socket ... FAILED`.
     - Add `-dirty` to the tree field when `git diff --quiet HEAD -- tests src` fails.
   - Under the tally line, append indented `uniq -c` counts of:
     - every `test <name> ... FAILED` line;
     - every panic signature: the `panicked at tests/launcher_bridge.rs:LINE` location
       joined with the next message line. Strip thread ids and replace port numbers
       (runs of 4-5 digits) with N, so identical causes group together.
   - Print the tally line and the log directory, and exit 0. The script measures; the
     tally is the verdict.

3. Run `before target 24 100` and `before file 24 100` against the binary from step 1.
   - If either line records target_failures=0, run that mode once more as
     `before-retry <mode> 32 200`.
   - If it still records 0, stop and report the measured numbers instead of fixing.
     The flake must be shown first.
   - Check that the recorded signatures are the port-collision classes listed in
     `<objective>`. If some other signature dominates, record it and widen the
     diagnosis before Task 2. The fix must match the measured cause.

4. Commit the script and stress-results.txt, path-scoped, as
   `docs(quick-261201-aow): add launcher_bridge stress harness and before baseline`.
  </action>
  <verify>
    <automated>Q=.planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau; bash -n "$Q/261201-aow-stress.sh" && test "$(grep -E '^before(-retry)? mode=(target|file) ' "$Q/stress-results.txt" | grep -vc 'target_failures=0 ')" -ge 2 && test "$(grep -E '^before' "$Q/stress-results.txt" | grep -c -- '-dirty')" -eq 0 && test -z "$(git log --format=%h BASE..HEAD -- tests/launcher_bridge.rs src/)" && git diff --quiet HEAD -- tests/launcher_bridge.rs src/</automated>
    Before running the command, replace BASE with the sha recorded in step 1.
    Gate baselines (stress-results.txt does not exist at HEAD, so each pipeline prints 0):
    - before-lines with target_failures >= 1 [HEAD=0 EXPECT>=2 @6fa5e55e]
    - before-lines marked -dirty [HEAD=0 EXPECT==0 @6fa5e55e GUARD MUTATION: measuring with an uncommitted edit under tests/ or src/ writes tree=<sha>-dirty and prints 1]
    - The `git log BASE..HEAD` range check proves no commit touched tests/launcher_bridge.rs or src/.
    - The closing working-tree `git diff --quiet` is intentionally about uncommitted edits and must exit 0.
  </verify>
  <done>
- The stress script exists, passes `bash -n` and is committed.
- stress-results.txt has a `before mode=target` and a `before mode=file` line (24x100)
  with target_failures >= 1, both on the clean base tree. Their signature counts show
  the port-collision classes.
- tests/launcher_bridge.rs and src/ are untouched.
  </done>
</task>

<task type="auto">
  <name>Task 2: Bridge tests talk only to a bridge that owns its port</name>
  <files>tests/launcher_bridge.rs</files>
  <action>
Fix the harness in tests/launcher_bridge.rs, not the bridge. The production port is
fixed in a private namespace, so the race exists only in the test.

1. Ownership probe. Add a helper that returns whether a given pid owns a LISTEN socket
   on 127.0.0.1:<port>:
   - Read /proc/net/tcp and skip the header line.
   - Match rows whose local_address column (index 1) equals the 127.0.0.1 address
     formatted as 8 uppercase hex digits of `u32::from_ne_bytes([127, 0, 0, 1])`,
     followed by a colon and the port as 4 uppercase hex digits. The row's st column
     (index 3) must be `0A`, which is LISTEN.
   - Collect each matching row's inode (column index 9).
   - Return true if any symlink under /proc/<pid>/fd reads back as `socket:[<inode>]`
     for one of those inodes.
   - Treat unreadable /proc entries as "not owned". The file is already
     `#![cfg(target_os = "linux")]`.

2. Add `Bridge::listening(sock, command) -> Bridge` for tests that send traffic. For up
   to a small constant number of attempts (for example `PORT_ATTEMPTS = 10`):
   - Take a candidate port from the existing free-port helper and start the bridge with
     the existing `Bridge::start`.
   - Poll every ~10 ms, bounded by BOUND:
     - If the child exited with code 70 and its stderr contains
       `cannot bind 127.0.0.1:<that port>`, note the port and retry on a new one.
     - On any other exit, panic with the exit status and stderr.
     - Once the ownership probe confirms the bridge's own pid
       (`self.child.id()`, the bridge leads its process group) holds the listener,
       return the bridge.
     - If BOUND runs out first, panic with the port.
   - If all attempts are used up, panic and list every port that was tried. A bridge
     that never binds must fail the test, not loop.

3. Add `Bridge::run_to_exit(sock, command) -> Finished` for the exit-code tests:
   - Start the bridge on a candidate port and call the existing `finish`.
   - If the code is Some(70) and stderr contains `cannot bind 127.0.0.1:<port>`, retry
     on a fresh port, using the same attempt cap.
   - Otherwise return the Finished. These tests expect 7, 143, 127 and 126; 70 means
     the harness lost its port.

4. Make `Bridge::connect` a single `TcpStream::connect` plus the existing read timeout,
   and remove its retry loop. It is only called after ownership is confirmed. This also
   ends the retry loop's chance of reaching a foreign listener, or a self-connect, on a
   port nobody is listening on yet.

5. Switch the tests:
   - Use `Bridge::listening` in `the_bridge_pumps_tcp_to_the_egress_socket`,
     `a_dead_egress_socket_drops_only_that_client` and
     `the_bridge_writes_nothing_to_stdout`.
   - Use `Bridge::run_to_exit` in `the_bridge_exits_with_its_childs_code`,
     `a_child_killed_by_a_signal_exits_128_plus_the_signal`,
     `a_missing_child_program_fails_without_hanging` and
     `an_unrunnable_child_program_exits_126`.
   - Leave `a_busy_port_fails_before_starting_the_child` unchanged. It holds its own
     port and expects 70, so it keeps calling `Bridge::start` directly.
   - Keep every existing assertion and every test name.
   - Keep the `// ---- tests` section marker line, because the gates below key off it.

6. Fix the now-wrong comments:
   - The free-port helper's doc comment must say the port was free a moment ago and can
     be taken before the bridge binds it.
   - Add a short paragraph to the file header: ports come from bind(:0) and are
     released before the bridge binds them; the harness retries on the bridge's exit 70
     and only talks to a bridge once /proc shows it owns the listener; production uses
     the fixed BRIDGE_PORT in a private namespace.

7. Mutant checks prove the harness still catches a broken bridge. These are temporary
   src edits, each reverted with `git checkout -- src/launcher/bridge.rs` and never
   committed.
   - M1: in `serve_connection`, return right after the unix connect succeeds, so
     nothing is relayed. `cargo test --locked --test launcher_bridge the_bridge_pumps_tcp_to_the_egress_socket -- --exact`
     must FAIL.
   - M2: in `run`, take the bind-failure branch unconditionally, so the bridge always
     exits 70. `timeout 180 cargo test --locked --test launcher_bridge` must FAIL, not
     time out, and the panics must name the exhausted ports.
   - Record both outcomes for the SUMMARY.

8. Run `cargo fmt` and commit tests/launcher_bridge.rs path-scoped as
   `fix(quick-261201-aow): run bridge tests only against a bridge that owns its port`.
   The commit body must state the root cause from Task 1's evidence.
  </action>
  <verify>
    <automated>F=tests/launcher_bridge.rs; T() { sed -n '/^\/\/ -* tests$/,$p' "$F" | grep -v '^\s*//'; }; rtk bypass cargo test --locked --test launcher_bridge && test "$(grep -v '^\s*//' "$F" | grep -c '/proc/net/tcp')" -ge 1 && test "$(T | grep -c 'free_port()')" -eq 0 && test "$(T | grep -c 'Bridge::start(')" -eq 1 && test "$(T | grep -c 'assert')" -ge 27 && git diff --quiet HEAD -- src/</automated>
    Gate baselines (T = the `// ---- tests` region, comment lines dropped):
    - '/proc/net/tcp' file-wide [HEAD=0 EXPECT>=1 @6fa5e55e]
    - 'free_port()' in T [HEAD=7 EXPECT==0 @6fa5e55e]
    - 'Bridge::start(' in T [HEAD=8 EXPECT==1 @6fa5e55e]
    - 'assert' in T, a guard that no assertion was dropped [HEAD=27 EXPECT>=27 @6fa5e55e GUARD MUTATION: deleting any one assertion line from the tests region prints 26]
    - The closing `git diff --quiet HEAD -- src/` must exit 0 once M1 and M2 are reverted. It deliberately checks the uncommitted tree, because the mutants are never committed; Task 3 pins the committed range `<BASE> HEAD`.
  </verify>
  <done>
- All 8 launcher_bridge tests pass.
- No test body calls the free-port helper directly. Only
  `a_busy_port_fails_before_starting_the_child` calls `Bridge::start` with a port of
  its own.
- The /proc ownership probe exists, and the tests region still has at least 27
  assertion lines.
- M1 failed the target test and M2 failed the suite within bounds; both are reverted
  and src/ is clean.
- The fix is committed with the root cause in its body.
  </done>
</task>

<task type="auto">
  <name>Task 3: AFTER stress on the committed fix and the final gates</name>
  <files>.planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt</files>
  <action>
1. Rebuild with `cargo test --locked --test launcher_bridge --no-run` and resolve the
   test binary the same way as in Task 1.

2. Check for interference. Run `pgrep -fa 'deps/launcher_bridge-'` and confirm that no
   launcher_bridge binary from another tree is running. An old-harness process in
   another lane can still connect to this run's bridges. If one is running, wait for it
   to end and note the check in the SUMMARY.

3. Run `after target 24 100` and `after file 24 100`, the same parameters as the
   BEFORE lines (plus `after-retry`-style repeats only to mirror any `before-retry`
   that was run). The tree field must be the Task 2 fix commit, with no `-dirty`.

4. Acceptance: every AFTER line reads failed_runs=0 and timeouts=0.

5. If any AFTER run fails:
   - Do not add sleeps or retries to hide it. Read its signature and log, then
     diagnose.
   - If it traces to the bridge itself, for example a lost half-close or a short relay
     in `serve_connection`, fix src/launcher/bridge.rs with a regression test that
     fails on the old code, and record this in the SUMMARY as a deviation.
   - If it traces to the harness, fix the harness.
   - Then repeat the AFTER pair.

6. Final gates:
   - `cargo fmt --check`
   - `rtk bypass cargo clippy --all-targets --locked -- -D warnings`
   - `rtk bypass cargo test --locked --test launcher_bridge`
   - `git diff --quiet <BASE> HEAD -- src/ Cargo.toml Cargo.lock`, unless step 5 made
     a documented bridge fix, in which case only src/launcher/bridge.rs and its test
     may differ.

7. Commit stress-results.txt path-scoped as
   `docs(quick-261201-aow): record after-fix stress results`.

8. Write 261201-aow-SUMMARY.md with:
   - before and after numbers per mode;
   - the signature classes;
   - the root cause;
   - why production is unaffected;
   - the M1/M2 outcomes;
   - the rejected alternatives.
   It must not repeat the old "unreliable-by-design" framing; the flake is now closed.
   Finish with a clean `git status`.
  </action>
  <verify>
    <automated>R=.planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/stress-results.txt; A() { grep -E '^after(-retry)? mode=(target|file) ' "$R"; }; test "$(A | grep -c 'failed_runs=0 .*timeouts=0 ')" -ge 2 && test "$(A | grep -c 'failed_runs=0 .*timeouts=0 ')" -eq "$(A | wc -l)" && test "$(A | grep -c -- '-dirty')" -eq 0 && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked --test launcher_bridge</automated>
    Gate baselines (stress-results.txt does not exist at HEAD, so each pipeline prints 0):
    - after-lines reading failed_runs=0 and timeouts=0 [HEAD=0 EXPECT>=2 @6fa5e55e]; the second test also requires that count to equal the number of after-lines.
    - after-lines marked -dirty [HEAD=0 EXPECT==0 @6fa5e55e GUARD MUTATION: running the after pair with an uncommitted change under tests/ or src/ writes tree=<sha>-dirty and prints 1]
  </verify>
  <done>
- Both AFTER lines (24x100, target and file mode) read failed_runs=0 and timeouts=0 on
  the clean fix commit.
- fmt, clippy and the launcher_bridge tests pass.
- src/, Cargo.toml and Cargo.lock match BASE, or differ only by a documented bridge
  fix.
- stress-results.txt and the SUMMARY are committed, and `git status` is clean.
  </done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| test process -> host loopback | The test connects to a 127.0.0.1 port it does not hold. Before the fix, any local process that grabbed the port received the test's traffic. |
| test process -> /proc | The harness reads /proc/net/tcp and /proc/<child pid>/fd. These are kernel-provided, same-uid, read-only. |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-aow-01 | Spoofing | tests/launcher_bridge.rs `Bridge::connect` | low | mitigate | Connect only after the /proc probe shows the bridge child's own pid owns the LISTEN inode on 127.0.0.1:<port>. A foreign listener (another test's stub or bridge) never receives the request or its dummy credential. |
| T-aow-02 | Tampering | retry on exit 70 (`Bridge::listening`, `Bridge::run_to_exit`) | low | mitigate | Retry only on code 70 plus the exact `cannot bind 127.0.0.1:<port>` stderr line, with a fixed attempt cap. Mutant M2 (bind always fails) must fail the suite, so the retry cannot hide a real bind regression. |
| T-aow-03 | Denial of service | harness waits | low | mitigate | Every poll is bounded by BOUND, the attempt count is capped, and stress runs are wrapped in `timeout 60` per run. A regression fails instead of hanging the suite. |
| T-aow-04 | Repudiation | stress evidence | low | mitigate | Every tally line records the tree commit, a `-dirty` flag, nproc, load and the date. AFTER lines must be on the clean fix commit. |
| T-aow-SC | Tampering | npm/pip/cargo installs | high | mitigate | No package is installed and no dependency is added. The final gate `git diff --quiet <BASE> HEAD -- Cargo.toml Cargo.lock` proves it. |
</threat_model>

<verification>
- BEFORE: stress-results.txt has `before mode=target` and `before mode=file` (24x100)
  with target_failures >= 1 on the clean base tree. This was recorded before
  tests/launcher_bridge.rs changed.
- AFTER: `after mode=target` and `after mode=file` with the same parameters read
  failed_runs=0 timeouts=0 on the clean fix commit.
- Mutants M1 and M2 fail as specified and are reverted.
- `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`
  and `rtk bypass cargo test --locked --test launcher_bridge` pass.
- src/, Cargo.toml and Cargo.lock are unchanged against BASE, unless a documented
  bridge fix was needed.
</verification>

<success_criteria>
- `the_bridge_pumps_tcp_to_the_egress_socket` goes from a measured non-zero failure
  count under 24-way parallel stress to 0 over 2400 runs in each mode. Its six sibling
  tests that shared the port race go to 0 in the whole-file mode as well.
- The root cause (the free-port probe released before the bridge binds, then a connect
  to a foreign listener or exit 70) is recorded with evidence. The fix is in the harness
  that holds the defect.
- All gates are green, the commits are path-scoped and conventional, and `git status`
  is clean.
</success_criteria>

<output>
Create `.planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau/261201-aow-SUMMARY.md` when done
</output>
