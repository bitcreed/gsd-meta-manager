---
quick_id: 261224-jhm
phase: quick-261224-jhm
plan: 01
status: complete
subsystem: launcher
tags: [launcher, egress, driver-stop, sandbox]
requires: []
provides:
  - "StopReport::UnsandboxedOrphan and an error when systemd gives no answer"
  - "dial_first, the one dialer for inference and CONNECT"
  - "DETECT_BUDGET, the longest time the host probes can take"
affects: [src/launcher, src/driver_cli.rs, docs/DRIVER-SANDBOX.md]
key-files:
  created: []
  modified:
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
actuals:
  tasks: 2
  commits: 10
plan_head_before: 72a7cf4143c9561df155f69b5bc3bfd29f4a6afa
plan_head_after: 09a39d7448098291ec03abcdcc6a0ddfc15e0943
completed: 2026-12-24
---

# Quick 261224-jhm: Launcher and egress review findings Summary

A launch that cannot commit is refused before it costs money, `driver stop` claims only what it
knows, and the egress server neither cuts a healthy transfer nor waits on a dead one.
All 12 findings are fixed, none skipped.

## Findings

| Name | Commit | What changed |
|------|--------|--------------|
| F1 | b2e2c2e2 | `launch` and `launch_detached` refuse a sandboxed launch when the git directory is outside the project |
| F2 | 7f787b62 | `DETACH_BUDGET` is 60 s; a const assertion keeps it above the probes plus the lock retry |
| F3 | b306c66e | no answer from systemd is an error that names the scope, exit 1 |
| F9 | b306c66e | an unsandboxed run without a launcher has its own report, exit 1 |
| F7 | 40b9fe61 | `LAUNCHER_MODE` deleted |
| F8 | 1ed389e9 | the comments in sandbox.rs name the three reading functions and today's mask reason |
| F4 | f46c35f5 | the server thread ends its runtime with `shutdown_timeout` of 1 s |
| F5 | 2147cc78 | both pumps share the time of the last byte; one watch applies the idle limit |
| F6 | c804f399 | `dial_first` gives each address 5 s, for inference and CONNECT |
| F10, F11 | e29d41d5 | 504 has its phrase and type; writing the request ends after 120 s with a 504 |
| F12 | 09a39d74 | the three IPv6 ranges are `reserved` |

## Failing assertions seen first

- F1, `a_project_whose_git_directory_lies_outside_is_refused_unless_unsandboxed`: exit code `left: Some(0) right: Some(1)`, the launch ran.
- F3, `stop_reports_an_error_when_systemd_gives_no_answer`: `the run is not running`, `left: Some(0) right: Some(1)`.
- F9, `stop_of_an_unsandboxed_run_without_a_launcher_says_the_agent_may_still_work`: `the run is not running`, `left: Some(0) right: Some(1)`.
- F4, `stop_does_not_wait_for_a_blocking_call_in_flight`: `the stop waited for the read: Err(Timeout)`.
- F5, `a_one_way_transfer_outlives_the_idle_limit`: `Custom { kind: TimedOut, error: "the tunnel was idle" }`.
- F10, `a_gateway_timeout_has_its_phrase_and_error_type`: got `HTTP/1.1 504 Error` with `api_error`.
- F12, `denied_addresses_name_their_class`: `64:ff9b:1::a00:1`, `left: None right: Some("reserved")`.

F2, F6 and F11 were not seen failing: F2 is a build-time assertion, F6 and F11 test new functions.
`a_half_closed_tunnel_keeps_its_open_direction_and_its_idle_limit` passed before and after.

## Tests run

All passed: `--test launcher_degraded` 19, `launcher_stop` 6, `launcher_e2e` 41, `launcher_egress` 22
(1 live test ignored, as before), `launcher_bridge` 8, `async_blocking_guard` 8, `spawn_seam_guard`
12; `--lib` filters `launcher::run`, `stop`, `host`, `sandbox`, `push::planted`, `oneoff::launch` 125
and `launcher::egress` 60. All of them ran on the final code except the 125 unit
tests, which ran before F7 and F8 (a deleted unused constant, comments) and the egress commits.
`cargo fmt --check` is clean.

Not run here: clippy (host and Windows target) and the full suite. The coordinator runs clippy, fmt
and the suite. No expectation of an existing test changed.

## Decisions (inferred, reversible)

- F1: an `InvalidRun`, no new error variant. It suggests a normal clone and does not mention `--unsandboxed`.
- F1: a `.git` file that cannot be read, or that names something missing or not a directory, is refused too, with its own reason. A project without its own `.git` launches as before.
- F2: 60 s. The probes can take 45 s, the lock retry 0.5 s.
- F3: a state word that is not in the list counts as no answer.
- F6: 5 s per address (15 s before on the CONNECT path).
- F9: exit code 1, as for a launcher that still holds the run.
- F11: the limit is `BODY_TIMEOUT` (120 s).

## Deviations from Plan

- F9 test: the scenario also writes its pid, and the test waits for the driver to end after the release. With the release alone the fixture's folder was deleted before the driver looked at it, and one driver from the first red run stayed behind (ended by its pid).
- F5: the pump marks every partial write as movement, so a slow reader that still takes bytes is not cut.

## Left alone, for the owner

- A project in a subfolder of a repository has its git directory outside as well and still launches. Looking into the parent folders would also refuse projects without git below any repository.
- `task stop` on an orphaned one-off scope ignores the answer of `systemctl stop` and always reports the scope as stopped (`oneoff::launch::stop`).
- `198.18.0.0/15` stays allowed: proxies that answer every name from that range would lose all CONNECT egress.

## Public API changes for the next minor release

- `launcher::run::LAUNCHER_MODE` is gone.
- `launcher::stop::StopReport` has a new variant, `UnsandboxedOrphan`.

## Self-Check: PASSED
