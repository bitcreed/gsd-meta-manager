---
quick_id: 261222-tue
phase: quick-261222-tue
plan: 01
subsystem: dependencies
tags: [cargo, msrv, dependencies]
status: complete
completed: 2026-12-22
requirements-completed: [UPDATE, MSRV, BEHIND, UNUSED]
key-files:
  modified:
    - Cargo.toml
    - Cargo.lock
    - docs/DEVELOPMENT.md
    - docs/GETTING-STARTED.md
key-decisions:
  - 'resolver = "3" holds notify-types at the floor, instead of a hand-made --precise pin (inferred)'
  - "chrono's serde feature removed; no unused crate found"
actuals:
  tasks: 2
  commits: 2
plan_head_before: 1d8393dfcb27ccda424a7210df20dd73440294a9
plan_head_after: 07e2353c7fe47da1108fbb3ea0911d0275840768
---

# Quick 261222-tue: Dependency Update Summary

**15 compatible updates (tokio 1.55.0, rustix 1.1.7 among them) locked within the Rust 1.89 floor, `resolver = "3"` to keep later `cargo update` runs there, and chrono's unused `serde` feature removed.**

## Commits

- `8a23aa55` chore(deps): cargo update within the 1.89 floor (the body lists all updates and held packages)
- `07e2353c` chore(deps): drop the unused serde feature of chrono

## What stays behind

| Package | Locked | Available | Why |
|---------|--------|-----------|-----|
| notify | 8.2.2 | 9.0.1 | semver-breaking, needs Rust 1.91, watcher only just rewritten |
| notify-debouncer-full | 0.7.0 | 0.8.0 | same reasons; requires notify 9, so the two move together |
| notify-types | 2.2.0 | 2.3.1 | semver-compatible, but needs Rust 1.91 (the 16th update of the task title) |
| generic-array | 0.14.7 | 0.14.9 | pinned `=0.14.7` by crypto-common 0.1.7; lock-only, no target compiles it |

The release can move to notify 9 only together with a floor of Rust 1.91: `rust-version` in Cargo.toml, the `msrv` job in release.yml and scripts/pre-tag-check.Dockerfile move together.

## Verification

- Highest declared rust-version in the lock: 1.89.0, declared by `uuid` alone. A second `cargo update --dry-run` locks 0 packages.
- `cargo +1.89.0 check --all-targets --locked` and host clippy `-D warnings` pass after each commit's change; `cargo fmt --check` is clean.
- Package names are the same as at e1145cae; every source is crates.io.
- Tests, run on the Task 1 tree: lib subset 2096 passed; driverctl_serve 16; launcher_egress 21 (1 ignored: the live test that dials api.anthropic.com); quit 4; registry_test 15; terminal_loss 2. No failures.
- Unused-dependency lint: a control crate triggers it; this crate does not on Linux, both macOS targets or windows-gnu. All four dev-dependencies have call sites.
- Tests were not re-run after Task 2, which was checked by compiling only. The coordinator's full suite covers it.

## Decisions (inferred)

- `resolver = "3"` instead of `--precise`: the release process runs `cargo update` again, which would undo a manual hold.
- The comment on the rustix dev-dependency said "resolver 2 does not unify"; it now says resolver 3. The plan did not list this line.

## Deviations from Plan

None in scope. Builds used `-j 4` (executor brief) instead of the plan's `-j 6`.

## Notes

- On the 1.89.0 toolchain only, `unused_must_use` warns twice in test code (src/config.rs lines 1584 and 1587: `Result<_, Infallible>` in a tuple). Current stable does not warn, and no gate denies warnings on the floor. Left alone.
- No entry was written to the musk ledger, STATE.md or ROADMAP.md, as the executor brief requires.

## Self-Check: PASSED
