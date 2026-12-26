---
quick_id: 261224-jhh
mode: quick-batch
plan: 01
status: complete
completed: 2026-12-25
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F10, F12, F13, F14, F15, F16, F17, F18, F19]
key-files:
  modified:
    - src/action.rs
    - src/app.rs
    - src/loader.rs
    - src/main.rs
    - src/oneoff/land.rs
    - src/startup.rs
    - src/ui/screens/create_project.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/oneoff.rs
    - tests/ui_thread_blocking_guard.rs
    - docs/ARCHITECTURE.md
---

# Quick 261224-jhh: Review findings on src/app.rs Summary

A result stays on the status line until it can be read, the open project is the one kept fresh, and quitting stops a running merge and says so.

Seventeen of the nineteen review findings are fixed here. F9 and F11 (a late git log answer) are covered by item 261224-09c: checked, the `GitLogLoaded` handler drops an answer for a filter that is no longer shown.

## Commits

| Commit | Findings |
|--------|----------|
| b87df1a4 fix(status) | F2, F4, F8 |
| 23486de9 fix(oneoff) | F10 |
| bc2fec83 fix(watch) | F1 |
| 8bda2874 fix(driver-tab) | F6, F16 |
| 6eba271a fix(dashboard) | F5, F12, F14 |
| 74d6cd7c fix(oneoff) | F3 |
| afb6f633 refactor(app) | F7 |
| a57e42ea docs(app) | F13, F15, F17 |
| f670295e test(app) | F18, F19 |

## Tests seen failing first

- `the_result_of_a_merge_outlives_the_news_of_other_projects`: the refusal was not in the frame after 5 s.
- `a_status_line_stays_longer_the_longer_it_is`: run against a stub that returned the old fixed 3 s.
- `the_result_of_a_stop_and_a_failed_export_last`: `left: "", right: "proj: stopped"`.
- `an_exported_diff_opens_in_the_editor_and_a_failed_export_only_says_so`: the editor opened for another run's diff.
- `a_change_reaches_every_alias_of_a_folder`: 1 re-parse instead of 2.
- `removing_one_alias_keeps_the_watch_of_the_other`: "the watch is gone".
- `the_open_driver_tab_stays_live_when_its_project_leaves_the_filter`: "only the marker was read".
- `the_open_project_is_loaded_first_also_when_another_row_is_selected`: `F proj-a` instead of `F proj-c`.
- `a_created_project_is_selected_only_where_it_was_asked_for`: case "another row", `new` instead of `b`.
- `a_failed_edit_start_ends_the_new_run_flow`: `then_launch` was true.
- `classify_status_knows_every_canonical_status`: `paused` was Unknown.
- `blocked_and_active_are_matched_as_words`: "Blocked: active phase needs a decision" was Active.

`a_malformed_egress_list_refuses_every_launch` passed before and after the refactor and pins the four texts. `quitting_stops_every_landing_and_the_cleanup_scan` calls functions that did not exist before, so it was not seen failing. The line printed in the shell has no test on the real binary.

## Decisions (inferred, reversible)

- F2: 3 s plus 1 s for each full 15 characters beyond 40, at most 12 s. F8: a lasting status stays 12 s in all.
- F4: the first message wins; an `Updated:` line that found the row taken is not shown later.
- F5: `paused`, `discussing` and `human_needed` are Idle.
- F6: the project on screen is that of the topmost screen that shows one, else the selected row. Only `DetailScreen` answers.
- F3: the line is printed only when a landing runs; the cleanup scan ends after the project it is at, without a line.

## Public API

- `Action::CreateProjectResult` has a new field `selected: Option<String>` (breaking for a match or a literal outside the crate).
- `Screen::project_alias` and `Screen::shows_merge_diff` are new, both with a default.
- `App::stop_oneoff_work` is new. Note them for the next minor release.

## Deviations from Plan

- F7 calls `Config::egress_allowlist_for`, which another item had added, instead of holding the lookup itself.
- `tests/ui_thread_blocking_guard.rs` has a new entry for `stop_oneoff_work`: the lock of the small landings map, taken after the main loop has ended.
- The comments of the `FileChanged` body were shortened when it moved into a method of its own.
- The fixtures in oneoff.rs did not have to become visible: app.rs already had a run landed by a merge.
- Clippy and the full suite are left to the coordinator, as the rules of the run say.

## Checks

Targeted tests on the final code, all passed: 514 of the affected `--lib` modules, 619 of `ui::screens::detail`, 6 of `tests/quit.rs`, 25 in the four guard files. `cargo check --locked --target x86_64-pc-windows-gnu --all-targets` is free of warnings, `cargo fmt --check` is clean.
