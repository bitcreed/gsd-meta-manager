---
quick_id: 261224-jhg
phase: quick-261224-jhg
plan: 01
status: complete
completed: 2026-12-24
tags: [release, rehearsal, msrv, driver-tab]
key-files:
  created: [tests/pre_tag_check.rs]
  modified:
    - scripts/pre-tag-check.sh
    - scripts/pre-tag-check.Dockerfile
    - src/action.rs
    - src/app.rs
    - docs/RELEASE.md
    - docs/TESTING.md
plan_head_before: 2c5994a4
plan_head_after: 922a3884
commits: 6
---

# Quick 261224-jhg: release rehearsal and one action (review findings set 02) Summary

A container rehearsal can be stopped, keeps its logs, lints with the stable toolchain of the
day and fails on stale MSRV pins. All 5 findings are fixed, none skipped.

| Name | Fix | Commits |
|------|-----|---------|
| F2 | The gate run is a named container behind a background client. SIGINT, SIGTERM and SIGHUP kill it by name; a run or `--clean` is refused while one of that name exists | 0b71c216, eb5473ba |
| F3 | The gate logs go into a host folder mounted at its own path, printed at the end and after a stop | 5b1a9873 |
| F1 | The UTC date is a build argument of the toolchain layer; the rustc and clippy versions are printed | e2975d05 |
| F4 | A missing floor toolchain fails gate 2 in the container; in both modes gate 2 compares the floor with the toolchain of the msrv job | ea50a220 |
| F5 | `Action::DriverNewRunChecked` without `warnings` | 922a3884 |

## Failures seen first

- F2: `the script did not end` after a signal; `--container` and `--clean` exited 0 beside an existing container.
- F3: no log folder on the host (`left: 0, right: 1`).
- F1: `no stamp in: build --label ...`.
- F4: gate 2 `SKIPPED` in the container, and `PASS` with the msrv job on 1.88.0.
- F5 has no test of its own: the compiler finds every use, the existing flow tests cover the check.

## Deviations from the plan

Trying the stop against a real container runtime, with a small stock image in place of the gates,
showed three gaps that the first version had. They are fixed in eb5473ba, each with a test or a
repeated run of one:

1. [Rule 1] A SIGINT just before the container started was lost. The traps are now set before the log folder is made.
2. [Rule 1] A signal between creating and starting the container left one that `kill` refuses. The handler now removes it with `rm -f`; the name was free when the run began, so it is this run's own.
3. [Rule 1] After an interrupted `wait`, `jobs` could list the ended client as running, which cost 10 seconds and a wrong message. The client is checked by its pid instead.

Afterwards 30 of 30 runs, interrupted at random moments of the container start, ended with 130 and left no container.

Also: SIGPIPE is ignored during the stop, because `| tee` ends on the same Ctrl-C. A container
without `rustup` fails gate 2 as well. `docs/RELEASE.md` is changed beyond the plan's file list,
since it describes gate 2, the storage and the container mode.

## Inferred decisions

- SIGHUP is handled like SIGINT and SIGTERM.
- The container is called `gsdmm-pretag-run`. One found at the start is reported with the command that removes it, never removed, because it may be a live run.
- Only the gate run is interruptible, not the size check before it or the report after it.
- The log folder has the same path inside and outside.
- The msrv comparison uses major and minor, as the msrv job does, and also runs in a bare run. When no toolchain can be read from the job, gate 2 fails.
- The gates script prints the versions, so a bare run shows them too.
- The builder cache grows by one toolchain layer per day with a run; the script still does not prune it.

## Verification

- `cargo test --test pre_tag_check`: 10 passed. `cargo test --lib -- launcher_new_run`: 21 passed. `cargo test --test spawn_seam_guard`: 12 passed.
- `cargo fmt --check` and `bash -n` are clean, `docker build --check` has no warnings, and the msrv parser gives 1.89.0 with mawk and with gawk.
- The image was built once with the new Dockerfile: rustc 1.101.0, clippy 0.1.101, the 1.89.0 toolchain and all three targets are in it. It was removed afterwards.
- Not run: clippy and the full suite (left to the coordinator), and a full `--container` run (left to the next release).

## For the next minor release

Public API: `Action::DriverNewRunChecked` no longer has the field `warnings`.

release.yml is unchanged, its manual dry run included.

## Self-Check: PASSED
