---
quick_id: 261224-hx2
phase: quick-261224-hx2
plan: 01
subsystem: config-tab
tags: [tui, config, gsd-tools, config-set]
status: complete
requires: []
provides: ["Config tab x = unset, with the applying default in the status line"]
affects: [src/ui/screens/detail.rs, src/state_reader/config_set.rs]
key-files:
  created:
    - src/ui/screens/detail/config_unset.rs
  modified:
    - src/ui/screens/detail.rs
    - src/ui/screens/help.rs
    - src/state_reader/config_json.rs
    - src/state_reader/config_set.rs
    - tests/config_set_roundtrip.rs
    - docs/CONFIGURATION.md
    - docs/GSD-CORE-SYNC.md
decisions:
  - "(inferred) A save whose file cannot be read back is its own outcome (Unverified): the row on screen proves nothing then"
  - "(inferred) The x report is skipped when the tab switched scope before the save ended; the save's own status stands"
  - "(inferred) x on a Not modelled row that only the global file sets says it is unset and names the global value, not `stays set`"
plan_head_before: 39de3597e21b55996a658f67d4cf81f19b141f19
plan_head_after: d4e9cc652357302cea3e7f9c42917182c3028bfd
actuals:
  tokens: 18401
  tasks: 3
  commits: 3
completed: 2026-12-24
---

# Quick 261224-hx2: Make "unset" in the Config tab findable Summary

`x` in the Config tab is called "unset" everywhere, names the GSD default or global value that then applies, and works on 12 of the 15 rows that refused it; the other three say why they stay set.

## Commits

| Task | Commit |
|---|---|
| 1. `mode`, `granularity`, `model_profile` end to end, status names what applies | `90196174` |
| 2. The other nine rows, the refusal reasons, planner depth, oracle test | `1a72b54c` |
| 3. Help popup, secret-row wording, docs | `d4e9cc65` |

## Tests

Targeted only. The full suite and clippy were not run here; the coordinator runs them.

- Task 1: first run red as intended (7 new tests failed), then `ui::screens::detail`, `state_reader::config_*` and `render_escape_guard`: 674 passed.
- Task 2: red (8 library tests and the oracle test failed), then the same groups: 682 passed; `config_set_roundtrip` against the installed gsd-core 1.25.0: 9 passed.
- Task 3: `ui::screens::help`, `render_escape_guard`, `ui::screens::detail`: 657 passed; `ui_thread_blocking_guard`, `spawn_seam_guard`, `async_blocking_guard`: 8 + 12 + 3 passed.

## Deviations from Plan

**1. [Rule 2] Unverified save outcome.** With a stale tab (row already unset, file still set) and a file that no longer reads after gsd-tools exited 0, the status would have claimed "unset". `PersistOutcome::Unverified` reports "not confirmed" instead. Commit `90196174`, with a test.

**2. [Rule 1] The report could read the wrong scope.** The save runs in the background, so `g` pressed meanwhile would have made the report read the other scope's row. It is now skipped in that case. Commit `90196174`. No test covers this switch.

**3. [Rule 1] Global-only `Not modelled` rows.** "stays set" would have been false for a row the project does not set. Commit `1a72b54c`, with a test.

**4. [Rule 1] Existing assertions changed with the behavior.** `project_view_shows_the_global_value_gsd_core_merges_per_key` expected an empty `model_profile` value (now `(unset)`), and the help popup's key-search test counted four `x` rows (now five). Both failed once before they were adapted.

**5. Wording beyond the plan.** The help of `claude_orchestration.min_agent_sdk_version` said "press x to remove it"; it says "unset it" now.

**6. Commit trailer.** The commits carry `Co-Authored-By: Claude Opus 5.6`, the model that did the work, as the session's attribution setting requires, not the Sonnet 5.6 line the plan gives.

## Known limits

- A key that holds a hand-written JSON `null` already shows `(unset)`, so `x` on it runs nothing and the `null` stays in the file. For `model_profile` and `granularity` such a `null` keeps the global value out.

## Known Stubs

None.

## For the merge with 261224-hx1

- The help popup now has a Config tab `x` row, and `repeating_a_key_cycles_through_its_matches_and_wraps` counts the `x` rows.
- `persist_active_config`'s `report` closure takes a second argument, the project's `ProjectViewCache`, and `PersistOutcome` has the new variant `Unverified`.

## Self-Check: PASSED
