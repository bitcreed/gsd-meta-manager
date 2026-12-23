---
quick_id: 261222-tub
phase: quick-261222-tub
plan: 01
subsystem: ui
tags: [slow-tick, in-flight, driver-tab, background-threads]
status: complete
completed: 2026-12-22
requirements: [QUICK-261222-tub]
key-files:
  created: []
  modified:
    - src/app.rs
    - src/ui/screens/mod.rs
    - .planning/todos/completed/2026-10-28-launcher-marker-scan-in-flight-flag.md
decisions:
  - "The Driver tab's listing is marked by its running thread (Arc/Weak), not by a flag its answer clears"
  - "Only the slow tick skips a listing; a key, a file event and the end of an action always list"
commits: 3
plan_head_before: 1d8393df
plan_head_after: 3246ebe6a3a834185b962c4ca4969bd40a80061d
---

# Quick 261222-tub: Launcher-marker scan in-flight flag Summary

The launcher-marker scan already had its flag (2ad862d4). A test now proves the slow tick's guards, and the one
periodic scan without a guard, the Driver tab's run listing, has one.

## Commits

| Task | Commit | Subject |
|---|---|---|
| 1 | d9e824a2 | test(ui): prove that a slow tick starts no scan that still runs |
| 1 | 1fbad8b8 | docs(todos): complete the launcher-marker in-flight flag |
| 2 | 3246ebe6 | fix(ui): list the Driver tab's runs one at a time on the slow tick |

## What changed

- `the_slow_tick_starts_no_scan_while_its_last_one_runs` forces three slow ticks with the Driver tab open and
  compares the whole list of answers, so a scan added to the block without a guard fails it too.
- `ProjectViewCache::launcher_listing` is a `Weak<()>`. Every running listing of the project holds the strong
  end in its thread, so the mark ends with the thread, also after a panic or when no thread could be started.
- `rescan_driver_tab_if_open` returns while that mark is held. The other callers of
  `schedule_launcher_refresh` are unchanged.
- `a_running_listing_is_marked_until_its_thread_ends` checks that the thread really holds the mark.

## Failure messages

Task 1, all four guards removed in one temporary edit (restored; no production line was in that commit):

```
assertion `left == right` failed: three slow ticks start each scan once
  left: ["AgentsScanned", "AgentsScanned", "AgentsScanned", "LauncherMarkersRescanned", "LauncherMarkersRescanned", "LauncherMarkersRescanned", "SessionsDetected", "SessionsDetected", "SessionsDetected", "reload registry", "reload registry", "reload registry"]
 right: ["AgentsScanned", "LauncherMarkersRescanned", "SessionsDetected", "reload registry"]
```

Task 2, field and test present, mark and guard not yet written:

```
assertion `left == right` failed: three slow ticks start each scan once, and no listing beside the hung one
  left: ["AgentsScanned", "LauncherMarkersRescanned", "LauncherRunsRefreshed", "LauncherRunsRefreshed", "LauncherRunsRefreshed", "SessionsDetected", "reload registry"]
 right: ["AgentsScanned", "LauncherMarkersRescanned", "SessionsDetected", "reload registry"]
```

## Verification

- `cargo test --lib -- app:: ui::screens::driver`: 412 passed, 0 failed. After that run only the wording of
  one doc comment changed.
- Host clippy `--all-targets -- -D warnings` and `cargo fmt --check`: clean.
- Not run here: the full suite and the cross-target clippy (the coordinator's), and a real-app check on a disk
  that hangs. The hung listing is simulated by a mark the test holds.

## Deviations from Plan

- [inferred] `cargo -j 4` instead of the plan's `-j 6`, as the shared executor brief asks.
- [inferred] The doc comment of the public `schedule_launcher_refresh` names the `pub(crate)` field in plain
  backticks and not as a link, because rustdoc warns about links from public to private items.

## Open Items

- `.planning/STATE.md` still lists this todo under "Pending Todos" (line 409); the coordinator owns that file.
- No scope was cut, so nothing is missing from the musk ledger.

## Self-Check: PASSED

The three commits are on the branch, the todo is only in `completed/`, and both tests are in `src/app.rs`.
