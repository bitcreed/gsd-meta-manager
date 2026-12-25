---
quick_id: 261224-jhk
phase: quick-261224-jhk
plan: 01
status: complete
subsystem: agents, driver, driverctl
tags: [agents, router, driver-check, gap-rounds, direction, cleanup]
requires: []
provides:
  - "phase_is_complete by gsd-core's rule: a tick counts only outside the current milestone"
  - "driver::direction::CONTROL_WORDS, the one list of control words"
  - "RUN | splice-failed, and DIRECTION.md.saved.<pid>.<n> for a save that cannot be put back"
  - "CoreWorktree::ledger_plans"
affects: [src/agents, src/driver, src/driverctl, src/driver_templates]
key-files:
  created: []
  modified:
    - src/driver/router.rs
    - src/driver/direction.rs
    - src/driver/steer.rs
    - src/driver/rate_limit.rs
    - src/driver/mod.rs
    - src/driver/lock.rs
    - src/driver_templates/lint.rs
    - src/driver_templates/assets/LOG.md
    - src/driverctl/counters.rs
    - src/driverctl/scan.rs
    - src/driverctl/store.rs
    - src/agents/adapters/claude.rs
    - src/agents/mod.rs
    - src/agents/unmerged.rs
    - src/agents/worktree_phases.rs
    - src/agents/worktree_plans.rs
    - src/agents/worktrees.rs
    - src/launcher/gate.rs
    - src/launcher/host.rs
    - src/state_reader/driver_frontmatter.rs
    - src/text.rs
    - src/ui/screens/driver.rs
    - tests/agents_scan.rs
    - tests/driver_router_conformance.rs
    - tests/driverctl_store.rs
    - tests/spawn_seam_guard.rs
    - docs/ARCHITECTURE.md
    - docs/DEVELOPMENT.md
  deleted:
    - src/driver/liveness.rs
actuals:
  tasks: 3
  commits: 9
plan_head_before: 09b847f5c36bb594fa7bb6b5271b27f74611f6f9
plan_head_after: da9023321ec3c55722c8744ca890dac88f1b5ed8
completed: 2026-12-24
---

# Quick 261224-jhk: Observer, router, check and gap-round review findings Summary

The router, `driver check` and the gap-round counters now answer like gsd-core, the store and the dispatch gate; the agent observer counts and finds what is there; a human save that cannot be put back is kept and named.

## Commits

| Commit | Findings | Message |
|--------|----------|---------|
| 3250eae4 | F8 | fix(router): complete a dependency by gsd-core's rule |
| 47462f0b | F9, F17, F18, F19 | fix(driver-check): report what the driver reads differently |
| 56e3d51c | F16, F19 | fix(steer): fill an empty control line instead of adding a second |
| 8ca17025 | F10, F11 | fix(driverctl): count gap rounds for coded, letter and nested phases |
| 37cc4562 | F1, F2 | fix(agents): show a worktree-only phase by its most advanced copy |
| 64f1ae01 | F12, F13 | fix(agents): read the plan ledger in every naming convention |
| d31a4b1b | F3, F4, F5 | fix(agents): find the Claude agents that a scan missed |
| 6b97c760 | F7, F15 | refactor(driver): remove the unused liveness probe and quota reason |
| da902332 | F6 | fix(driverctl): keep and name a human save that cannot be put back |

F14 (the second guarded reader) was already fixed by 261223-oak: `direction.rs` calls `read_run_file_capped`.

## Tests seen failing before the fix

- Conformance `dep_ticked_unverified`: "an upstream router that emits nothing is not an upstream router that emits a command this one may invent. Got Run { command: "/gsd-execute-phase 02" ...". `dep_shipped_in_details`, seen with only the first half of the fix: "upstream selects `/gsd-execute-phase 02` and this router produced Park { DependencyUnsatisfied, "01" }".
- Router: "ticked in the current milestone, not complete", left `Run`, right `Park { DependencyUnsatisfied, "19" }`.
- Lint: doubled key, overlooked control line and 1,001 items each gave 0 problems instead of 1.
- Steer: the empty line stayed and a second `- control: run` was added under the heading.
- Counters and scan: `Some("12")` for `12A-x`, `None` for `CK-01-foundation`, no write found by the scan.
- Worktree phases: `(Executing, 3, 2)` instead of 2 of 2, `(Executing, 1, 0)` for a lone summary, `agent-1a` shown instead of the better copy.
- Claude adapter: `[]` instead of `["Explore"]` for the linked worktree session, the workflow agent, the fresh workflow folder and the stale twin.
- Ledger: `None` instead of `13-13` (relative gitdir) and `AUTH-2-01` (custom).
- Splice: the save was left at the temp name; a file already at a temp name was deleted; LOG.md had `splice-gave-up` and no `splice-failed`; the legend test missed `splice-failed`.

`mentions_phase` needed no change, its new test passed at once.

## Changed expectations of existing tests

- `a_satisfied_dependency_routes_forward_from_either_completion_source`: its ticked phase is a current one and now parks (F8).
- `a_bracket_phase_waits_for_the_qualified_phase_it_depends_on`: used a tick on a current, only planned phase as completion. It now asserts that the tick alone parks and completes the phase on disk (F8). Not named in the plan.

## Deviations from Plan

1. [Rule 1 - Bug] When writing a temp file failed because its name was already in use, the splice deleted the file at that name. After a pid is reused that can be a stranded save. It is now left alone, with a test (`a_file_already_at_the_temp_name_is_not_deleted`), in da902332.
2. The gate test for the new keys is in `src/launcher/gate.rs`, which the plan's file list did not name.
3. `summary_stem` became `pub(super)` too, for the equal-stem rule of letter phases.
4. Commit 37cc4562 needs 64f1ae01 for its unit tests to compile; the library builds at each commit.
5. Tests ran directly with three build jobs, as this run's machine rules say, not through `heavy`.

## Decisions (inferred, reversible)

- A phase in no milestone counts as current, so a hand-ticked phase there needs its verification.
- Gap rounds saved under a truncated key start again at zero.
- The set-aside name is `DIRECTION.md.saved.<pid>.<n>` in the run folder; nothing deletes it.
- The same splice error is logged once, not once per event. A stranded save has its own path in the text and is always logged.
- The cycle search takes 1,000 items; a file with more fails the check.

## Public API for the next minor release

- `driver::liveness` is gone.
- `driver::rate_limit::QuotaReason` and `REASON_QUOTA_REJECTED` are gone.
- `CONTROL_WORDS` moved from `driver::steer` to `driver::direction`; `driver::direction::SAVED_PREFIX` is new.
- `agents::worktrees::CoreWorktree::ledger_plan` became the list `ledger_plans`.

## Verification

- Conformance with the installed gsd-core 1.25.0 (oracle present, not skipped): 9 passed. `driver_router_table` 12, `next_cli` 19, `driver_new` 13 passed.
- Agent suites (`agents_scan`, `agents_claude`, `agents_waves`, `agents_unmerged`, `agents_worktree_plans`, `agents_workstreams`, `agents_fixers`): all passed.
- `driverctl_store` 62, `driverctl_race`, `driverctl_serve`, `spawn_seam_guard` 12, `async_blocking_guard`, `ui_thread_blocking_guard`: all passed.
- Library tests of `agents`, `driver`, `driver_templates`, `driverctl`, `launcher::host`, `state_reader::driver_frontmatter`, `text`, the render guard and the driver screen: 849 passed. The library tests of `launcher` and `state_reader::phase_identity` passed in the earlier runs.
- `cargo clippy --locked --all-targets -- -D warnings` on the host: clean. `cargo fmt --check`: clean.
- Windows target: `cargo clippy --locked --target x86_64-pc-windows-gnu --lib -- -D warnings` is clean; the test targets were not linted there.
- The full suite was not run; the coordinator runs it.

`src/ui/screens/mod.rs`, `render_escape_guard.rs` and three places in `src/text.rs` still name `src/driver/liveness.rs`: they are records of past red runs.

## Known Stubs

None.

## Self-Check: PASSED

All nine commits are in the branch, the deleted module is gone, and the plan's count checks hold (one `CONTROL_WORDS`, no `PHASE_KEY_RE`, `splice-failed` in the legend).
