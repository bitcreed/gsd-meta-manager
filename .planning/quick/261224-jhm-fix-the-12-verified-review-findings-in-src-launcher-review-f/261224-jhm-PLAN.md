---
quick_id: 261224-jhm
mode: quick-batch
phase: quick-261224-jhm
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/launcher/run.rs
  - src/launcher/host.rs
  - src/launcher/mod.rs
  - src/launcher/stop.rs
  - src/launcher/sandbox.rs
  - src/launcher/push/planted.rs
  - src/launcher/egress/mod.rs
  - src/launcher/egress/upstream.rs
  - src/launcher/egress/http1.rs
  - src/launcher/egress/policy.rs
  - src/driver_cli.rs
  - tests/launcher_degraded.rs
  - tests/launcher_stop.rs
  - tests/launcher_egress.rs
  - docs/DRIVER-SANDBOX.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a sandboxed launch of a project whose git directory lies outside it is refused with the reason, before anything is written, probed or spent; with `--unsandboxed` it still launches."
    - "F2: the detached launcher gets longer than its host probes and the lock retry can take together."
    - "F3: `driver stop` says that a run is not running only when systemd said so."
    - "F9: `driver stop` on an unsandboxed run without a launcher says that the agent may still work, and exits 1."
    - "F4: stopping the egress server takes at most about a second longer when a name lookup is in flight."
    - "F5: a download through a tunnel that lasts longer than the idle limit is not cut; a tunnel quiet in both directions still ends."
    - "F6, F11: one dead address or a stalled upload no longer takes the whole time of an inference request."
  artifacts:
    - path: src/launcher/stop.rs
      provides: "A report for an unsandboxed run that lost its launcher, and an error for a silent systemd"
      contains: "UnsandboxedOrphan"
    - path: src/launcher/egress/upstream.rs
      provides: "The one dialer for inference and CONNECT, with a limit per address"
      contains: "fn dial_first"
    - path: src/launcher/host.rs
      provides: "The longest time the host probes can take"
      contains: "DETECT_BUDGET"
  key_links:
    - from: src/launcher/run.rs
      to: src/launcher/push/planted.rs
      via: "launch and launch_detached read the project's gitfile through gitfile_target"
      pattern: "gitfile_target"
    - from: src/launcher/run.rs
      to: src/launcher/host.rs
      via: "a const assertion keeps DETACH_BUDGET above DETECT_BUDGET plus ACQUIRE_RETRY_BUDGET"
      pattern: "DETECT_BUDGET"
    - from: src/launcher/egress/mod.rs
      to: src/launcher/egress/upstream.rs
      via: "the CONNECT path dials its vetted addresses through dial_first"
      pattern: "dial_first"
    - from: src/driver_cli.rs
      to: src/launcher/stop.rs
      via: "stop_main exits 1 for UnsandboxedOrphan"
      pattern: "UnsandboxedOrphan"
---

<objective>
Fix the 12 verified review findings on the launcher and its egress server (review findings set 11): 6 Minor, 6 Nits.

Purpose: a launch that cannot work is refused before it costs money, `driver stop` claims nothing it did not check, and the egress server neither cuts a healthy transfer nor waits on a dead one.
Output: the fixes with their tests, and the matching lines in docs/DRIVER-SANDBOX.md.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | a submodule checkout gets a sandbox where git cannot work | 1 |
| F2 | Minor | the wait for the detached launcher is shorter than its host probes | 1 |
| F3 | Minor | `driver stop` reports "not running" when systemd gave no answer | 1 |
| F4 | Minor | stopping the egress server waits for a name lookup in flight | 2 |
| F5 | Minor | the CONNECT idle limit counts per direction | 2 |
| F6 | Minor | one unreachable address uses up the whole connect timeout | 2 |
| F7 | Nit | an unused public mode constant in run.rs | 1 |
| F8 | Nit | stale comments in sandbox.rs | 1 |
| F9 | Nit | `driver stop` reports "not running" for an unsandboxed run without a launcher | 1 |
| F10 | Nit | 504 has no reason phrase and no error type | 2 |
| F11 | Nit | writing the upstream request has no time limit | 2 |
| F12 | Nit | the address guard leaves out three reserved IPv6 ranges | 2 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/launcher/stop.rs
@src/launcher/egress/upstream.rs
@tests/launcher_stop.rs

Read the rest by function, with grep and a line range. `src/launcher/run.rs` has 2,400 lines, `sandbox.rs` 1,500, `push/planted.rs` 1,600, `egress/policy.rs` 1,250.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261223-oag` already raised `DETACH_BUDGET` from 10 to 30 s, because `claude --version` got its own budget of 20 s. F2 covers what is left.
- `261224-09d` renames the check of the used-up wall clock in run.rs, which `launch` and `launch_detached` call, and adds a field to `LauncherError::CapExhausted`. Leave both alone.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhl` owns `outcome.rs`, `auth.rs`, `config_dir.rs`, `process.rs` and `push.rs`, changes one text in run.rs, and in docs/DRIVER-SANDBOX.md the point on the gate policy.
- `261224-jhk` changes the doc comment of `SANDBOX_SUPPORTED` in host.rs.
- `261224-jhj` and `261224-jhl` change `launch_main` and the push part of driver_cli.rs. Here only `stop_main` changes.
</sibling_items>

<planner_findings>
Checked at 73942a76 by reading. All 12 findings apply, F2 in part. Where the code adds something to the review's text:

1. F1: a `.git` file does not always point outside. A project folder with `gitdir: ./.bare` keeps its git directory inside the project bind, git works in the sandbox, and it can be registered. So the test is where the git directory lies, not that `.git` is a file. A `.git` symlink that leaves the project fails in the sandbox for the same reason.
2. F2: the probes are five times `PROBE_BUDGET` (bwrap, bwrap version, overlay, systemd-run, systemctl) and once `CLAUDE_BUDGET`: 45 s, plus 0.5 s for the lock retry. The proposed 45 s is just too short.
3. F3: a one-off has the same ladder in `oneoff::recycle::scope_state_from`, but reads `unknown` as "did not answer". The review wants `unknown` as not running here, so the function is not shared.
4. F9: an unsandboxed launch starts no `systemd-run`, so the test fixture has no pid file for its fake driver and does not end it by itself.
5. F4: `Runtime::shutdown_timeout` works for the current-thread runtime. The host token is read with `spawn_blocking` and a plain file read, so a FIFO as credentials file holds a blocking call in flight without any network.
6. F5: the handler future is spawned on a `JoinSet`, so what the two pumps share has to be `Sync`; a `Cell` does not compile.
7. F6: Linux keeps one connection for a listener with backlog 0 and drops the SYN of the next. That gives a dead address on loopback without a network.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F1: the refusal is an `InvalidRun`, not a new error variant. It suggests a normal clone and does not mention `--unsandboxed`.
- F1: a gitfile that cannot be read or names a missing directory is refused too. A project without its own `.git` launches as before, also when a parent folder is a repository; see "Left alone".
- F2: 60 s, and a const assertion that keeps it above the sum.
- F3: a state word that is not in the review's list counts as no answer.
- F6: 5 s per address, for inference and CONNECT (15 s before). That covers three SYNs, and three dead addresses still leave half of the 30 s for a fourth and TLS.
- F9: exit code 1, as for a launcher that still holds the run: a script must not read it as stopped.
- F11: the limit is `BODY_TIMEOUT` (120 s), the same as for reading the body.
- Changes to the public API of a published crate, for the next minor release: the mode constant of F7 is gone, `StopReport` gets a variant. No version bump here.

Left alone, named in the SUMMARY for the owner:
- A project in a subfolder of a repository has its git directory outside as well. The review does not cover it, and looking for `.git` in the parent folders would also refuse projects without git below any repository, the live test fixtures among them.
- `task stop` on an orphaned one-off scope ignores the answer of `systemctl stop` and always reports the scope as stopped (`oneoff::launch::stop`). Same kind as F3, in a folder of another item.
- `198.18.0.0/15` stays allowed: proxies that answer every name from that range would lose all CONNECT egress.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use the fake tools and temp folders of `tests/launcher_support` only, never the user's real config, his registered projects or a real systemd scope. They need no network. A test ends every process it started, also when an assertion fails: collect the results first, end the process, then assert.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never pkill or killall by pattern, never restart live services, never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- planner-discipline-allow: LAUNCHER_MODE -->
<!-- planner-discipline-allow: TcpStream::connect -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Launch and stop say what is true (F1, F2, F3, F7, F8, F9)</name>
  <files>src/launcher/run.rs, src/launcher/host.rs, src/launcher/mod.rs, src/launcher/stop.rs, src/launcher/sandbox.rs, src/launcher/push/planted.rs, src/driver_cli.rs, tests/launcher_degraded.rs, tests/launcher_stop.rs, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    Tracer, first and alone, in tests/launcher_degraded.rs through the real binary:
    - `a_project_whose_git_directory_lies_outside_is_refused_unless_unsandboxed`: the project's `.git` is a file that names an existing folder in the scratch directory. A foreground launch and a detached one both pass `assert_refused_cleanly`, stderr contains `git directory` and `clone`, and the shim log is empty, so no probe ran either. The same project then launches with `--unsandboxed` and exits 0. Fails today: the launch runs.
    In run.rs:
    - `only_a_git_directory_inside_the_project_can_be_sandboxed`, on temp folders. Accepted: no `.git`, a `.git` directory, a `.git` file with `gitdir: ./.bare` and that folder inside the project. Refused: a `.git` file that names a sibling folder, one that names a missing folder, one with other text, a `.git` symlink to a folder outside.
    In tests/launcher_stop.rs:
    - `stop_reports_an_error_when_systemd_gives_no_answer`: start a run and SIGKILL its launcher, as `stop_after_launcher_death_stops_the_recorded_scope` does. Replace the fake `systemctl` with one that prints `Failed to connect to bus` on stderr and exits 1. Stop exits 1, stderr names the recorded unit, stdout does not say `not running`, and LOG.md and state.json are unchanged. Fails today: exit 0.
    In tests/launcher_degraded.rs:
    - `stop_of_an_unsandboxed_run_without_a_launcher_says_the_agent_may_still_work`: launch `WAITING_SCENARIO` with `--unsandboxed`, SIGKILL the launcher, run stop, then call `fx.release()` before the first assertion. Stop exits 1, stdout contains `unsandboxed` and `by hand` and not `not running`, and state.json is as before the stop. Fails today: exit 0.
    In stop.rs:
    - the state ladder as a table: `active`, `activating`, `deactivating`, `reloading` are up; `inactive`, `failed`, `unknown` are down; an empty answer, no answer and any other word give no verdict. Only the first line counts.
    - for a state.json whose last launcher connection has no scope: `starting` and `running` give `UnsandboxedOrphan`; `stopped`, `done`, `parked` and `crashed` give `NotRunning`, and so does a run without a launcher connection.
    - `every_report_arm_names_what_happened` also covers the new report.
  </behavior>
  <action>
Start with the tracer: its test and F1, then commit it. The rest builds on it.

F1, in run.rs: a private function takes the canonical project and returns an `InvalidRun` unless the project's git directory lies inside it. It looks at `<project>/.git` with `symlink_metadata`. Nothing there is fine, as today. For a regular file the git directory is what `planted::gitfile_target` names; make that function `pub(crate)`. For anything else it is the path itself. The canonical form of that directory has to start with the project; everything else is refused. The detail starts with the reason, because the TUI cuts it at 300 characters, and names no path: the git directory of this project lies outside it (as in a submodule checkout), the sandbox shows the driver only the project, so it could not commit; launch from a normal clone. Call it in `launch` and in `launch_detached` directly after the project is canonicalized, only when `unsandboxed` is off. In mod.rs the doc comment of `InvalidRun` gets this third case.

F2: in host.rs a `pub(crate)` constant `DETECT_BUDGET` next to the two budgets: the longest `detect` can take, five times `PROBE_BUDGET` plus `CLAUDE_BUDGET`. Its doc comment names the five probes. In run.rs `DETACH_BUDGET` becomes 60 s, and the const assertion compares it with `DETECT_BUDGET` plus `ACQUIRE_RETRY_BUDGET`, in milliseconds. Its doc comment says that a daemon that exits is reported at once, so only one that hangs waits this long. `oneoff/launch.rs` uses the same constant and needs no edit.

F3, in stop.rs: a pure function turns the printed text, if there is any, into up, down or no verdict, as in the table. `stop_orphaned_scope` goes on to the stop, returns `NotRunning`, or returns `LauncherError::Spawn` with the detail that systemd could not be asked about the unit, so the run may still be working.

F9, in stop.rs: when the last launcher connection exists but has no `scope_unit`, and the status is `Starting` or `Running`, return the new `StopReport::UnsandboxedOrphan`. Its text: no launcher holds the run; it ran unsandboxed, so its `claude` process may still be working in the project; check for it by hand (nothing was stopped). No pid is recorded or signaled, as the module header rules. The second point of the header, on the free lock, gets this case and the one of F3. In driver_cli.rs `stop_main` returns 1 for it as for `StillRunning`, and its doc comment says so.

F7: delete `LAUNCHER_MODE` and its doc comment from run.rs.

F8, in sandbox.rs: the module header says that the argv builders are pure, and that three functions read the file system for them: `SandboxSpec::from_host_with` (with `from_host`), `guard_binds_for` and `etc_entries_in`. The doc comment of `NULL_MASK_FILES` gives today's reason: the only way out is the allowlisted egress, but an allowed host could still receive whatever the driver can read.

docs/DRIVER-SANDBOX.md: after the sentence on a host that cannot sandbox, one on F1: a project whose git directory lies outside its folder, such as a submodule checkout, is refused as well, and why. At the end, where the degraded run is named, one on F9: when its launcher dies, nothing can stop the agent for you; `driver stop` says so and exits 1.

Commits: `fix(launcher)` for F1, for F2 and for F3 with F9, `refactor(launcher)` for F7, `docs(launcher)` for F8.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launcher_degraded --test launcher_stop --test launcher_e2e >"$log" 2>&1 && for t in a_project_whose_git_directory_lies_outside_is_refused_unless_unsandboxed stop_reports_an_error_when_systemd_gives_no_answer stop_of_an_unsandboxed_run_without_a_launcher_says_the_agent_may_still_work; do rtk bypass grep -c "$t ... ok" "$log" || exit 1; done  # [HEAD=0 EXPECT>=1 @73942a76] each</automated>
    <automated>heavy cargo test --locked --lib -- launcher::run launcher::stop launcher::host launcher::sandbox launcher::push::planted oneoff::launch</automated>
    <automated>rtk bypass grep -rn 'LAUNCHER_MODE' src tests docs | wc -l # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -cE 'network is open|the one exception' src/launcher/sandbox.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'submodule' docs/DRIVER-SANDBOX.md # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>The three integration tests were seen failing first. A submodule project is refused in the caller's terminal in both launch modes, with nothing written and no probe started. `driver stop` returns 0 only for a run that it stopped or that systemd or the record calls ended. The build itself fails if the wait for the daemon falls below the time of its probes.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The egress server cuts nothing healthy and waits for nothing dead (F4, F5, F6, F10, F11, F12)</name>
  <files>src/launcher/egress/mod.rs, src/launcher/egress/upstream.rs, src/launcher/egress/http1.rs, src/launcher/egress/policy.rs, tests/launcher_egress.rs, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    In tests/launcher_egress.rs:
    - `stop_does_not_wait_for_a_blocking_call_in_flight`: a server with `TokenProvider::Host` whose `.credentials.json` is a FIFO, made as in tests/driverctl_serve.rs. Send an inference request. Open the FIFO for writing with `O_NONBLOCK` and repeat until that succeeds: from then on the read is in flight, and it stays so while the write end is open. Call stop on a second thread and wait for its result for at most 10 s. Close the write end, then assert that the result came. Fails today: it never comes while the write end is open.
    In egress/mod.rs:
    - `a_one_way_transfer_outlives_the_idle_limit`: idle 500 ms, the upstream sends a byte every 50 ms for 1.5 s, the client sends nothing. All bytes arrive, and closing both ends gives a clean end. Fails today with `TimedOut`.
    - `a_half_closed_tunnel_keeps_its_open_direction_and_its_idle_limit`: the client shuts its write side at once. Bytes keep arriving for longer than the idle limit; when the upstream goes quiet, the tunnel ends with `TimedOut`.
    - the four existing tunnel tests pass unchanged.
    - a request written into a small `duplex` that nobody reads, with a limit of 50 ms, gives 504; one whose far end is dropped gives 502; one that is read arrives whole.
    In upstream.rs:
    - `a_dead_address_leaves_time_for_the_next_one` (Linux): a tokio `TcpSocket` listens on loopback with backlog 0 and is filled with connections until one times out. `dial_first` with this address, a live listener and 200 ms per address connects to the live one. With the dead address alone it gives an error; with no address too.
    In http1.rs: a 504 starts with `HTTP/1.1 504 Gateway Timeout` and its body has the type `timeout_error`. Fails today.
    In policy.rs: `denied_addresses_name_their_class` gets `64:ff9b:1::a00:1`, `64:ff9b:1::101:101`, `2001::1`, `2001:0:101:101::`, `fec0::1` and `feff::1`, all `reserved`. Fails today. `public_addresses_are_not_denied` also gets `2001:1::1` and `198.18.0.1`.
  </behavior>
  <action>
F4: in `EgressServer::start` the thread ends its runtime with `shutdown_timeout` and a named constant of 1 s instead of letting it drop. The comment gives the reason: dropping it waits without a limit for a name lookup or file read that has started. The doc comment of `EgressHandle::stop` says that such a call may still run on for a moment, but no connection does.

F5: in `tunnel_within` both pumps share the time of the last byte moved, as an atomic number of milliseconds since the start of the tunnel, measured with `tokio::time::Instant`. Every completed read and every completed write updates it. The pumps lose their own limits. Beside them runs a watch that sleeps until the last movement plus `idle`, looks again, and ends the tunnel with the existing `the tunnel was idle` error when nothing has moved since. Race it against the `try_join!` of the pumps with `select!`. It keeps running after a half-close. The write of the leftover before the pumps keeps its own limit. Correct the doc comments of `tunnel` and `pump`; the one of `TUNNEL_IDLE` is right as it is.

F6: in upstream.rs `pub(crate) async fn dial_first` takes the addresses and a limit per address, tries them in order and returns the first connection or the last error; with no address the error is `NotFound`. A constant `DIAL_TIMEOUT` of 5 s stands next to `CONNECT_TIMEOUT` with the reason for its size. For TLS, `dial` resolves once with `lookup_host` and hands the result to `dial_first`; `CONNECT_TIMEOUT` still covers all of it. In mod.rs `connect` keeps the resolution, `RESOLVE_TIMEOUT` and the vetting, passes only the vetted addresses to `dial_first`, and loses its own loop and constant.

F10: in `error_response` add 504 with `Gateway Timeout` and `timeout_error`.

F11: in mod.rs a small function writes and flushes the request within a limit and returns the status and reason of the refusal: 502 with today's text for an error, 504 with `the upstream did not take the request in time` for the limit. `inference` calls it with `http1::BODY_TIMEOUT`.

F12: in `ip_denied` the prefixes `64:ff9b:1::/48` (local-use NAT64, RFC 8215), `2001::/32` (Teredo) and `fec0::/10` (the deprecated site-local range) are `reserved`, whatever address they carry. Correct the doc comment: the four forms it lists are judged as their IPv4 address, these three ranges are refused whole. A comment says why `198.18.0.0/15` is not on the list.

docs/DRIVER-SANDBOX.md: in the limits of the proxy, a tunnel ends after 5 minutes without a byte in either direction, and sending a request to the API may take 2 minutes. In "How the CONNECT proxy decides" the refused addresses are loopback, link-local, private or reserved.

Commits: `fix(egress)` for F4, for F5, for F6, for F10 with F11, and for F12.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- launcher::egress >"$log" 2>&1 && for t in a_one_way_transfer_outlives_the_idle_limit a_half_closed_tunnel_keeps_its_open_direction_and_its_idle_limit a_dead_address_leaves_time_for_the_next_one; do rtk bypass grep -c "$t ... ok" "$log" || exit 1; done  # [HEAD=0 EXPECT>=1 @73942a76] each</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launcher_egress --test launcher_bridge --test async_blocking_guard >"$log" 2>&1 && rtk bypass grep -c 'stop_does_not_wait_for_a_blocking_call_in_flight ... ok' "$log"  # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>rtk bypass grep -c 'shutdown_timeout' src/launcher/egress/mod.rs # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>rtk bypass grep -cE 'timeout\(idle, from' src/launcher/egress/mod.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -cE 'TcpStream::connect\(\(' src/launcher/egress/upstream.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'either direction' docs/DRIVER-SANDBOX.md # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>The tests for F4, F5, F10 and F12 were seen failing first. A one-way transfer runs past the idle limit, and a quiet tunnel still ends. Stopping the server returns while a blocking call hangs. Inference and CONNECT use one dialer, and every step of an inference request has a limit with a proper answer.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| sandboxed driver to egress server | the driver chooses the CONNECT names and how long it holds a connection |
| DNS to egress server | an answer decides which address the host dials |
| run directory to `driver stop` | the scope name comes from a file in the run directory |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhm-01 | E | `ip_denied` counts reserved IPv6 ranges as public | low | mitigate | the three ranges are refused whole and stand in the table test (Task 2) |
| T-jhm-02 | E | the shared dialer reaches an address nobody vetted | high | mitigate | `connect` hands over only vetted socket addresses and `dial_first` never resolves a name (Task 2) |
| T-jhm-03 | D | a tunnel kept open by one busy direction | low | accept | `TUNNEL_LIFETIME` and `MAX_CONNECTIONS` still bound it, for this run only |
| T-jhm-04 | D | a stalled upload that holds a slot and the body memory | medium | mitigate | the write ends after `BODY_TIMEOUT` with a 504 (Task 2) |
| T-jhm-05 | R | `driver stop` calls a run ended that still works | medium | mitigate | no answer from systemd is an error; an unsandboxed orphan has its own report and exits 1 (Task 1) |
| T-jhm-06 | T | an option-shaped or foreign scope name reaches `systemctl` | medium | mitigate | `plausible_scope` still runs before the first call, unchanged (Task 1) |
| T-jhm-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after both tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`. A release has failed on a Windows-only dead-code warning before; sandbox.rs and mod.rs are built there.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
4. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed.
</verification>

<success_criteria>
- F1 to F12 are fixed at their cause, or named in the SUMMARY with the reason for a deviation.
- A project with an ordinary `.git` directory launches as before, and so does one without git.
- `driver stop` keeps its texts and exit codes for a live launcher, a live scope and a finished run.
- The existing tests of the tunnel, the address guard and the egress server pass unchanged.
</success_criteria>

<output>
Create `261224-jhm-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it. One line per finding with its commit, the failing assertions seen first, the inferred decisions, the three points left alone, and the two public API changes for the next minor release.
</output>
