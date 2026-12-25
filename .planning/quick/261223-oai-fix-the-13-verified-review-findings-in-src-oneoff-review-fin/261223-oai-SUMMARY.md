---
quick_id: 261223-oai
phase: quick-261223-oai
plan: 01
status: complete
subsystem: oneoff
tags: [oneoff, spend, resume, landing, todos]
requires: ["261223-oab", "261223-oad"]
provides:
  - "One spend figure from the stream to run.json; the soft cap uses the peak"
  - "One verdict on a resumed run's successor, shared by the TUI and the CLI"
  - "RunPick::Unreadable, PendingTodos, the reason on a tracked branch that stayed"
key-files:
  created: []
  modified:
    - src/oneoff/runtime.rs
    - src/oneoff/stream.rs
    - src/oneoff/session.rs
    - src/oneoff/launch.rs
    - src/oneoff/store.rs
    - src/oneoff/resume.rs
    - src/oneoff/recycle.rs
    - src/oneoff/land.rs
    - src/oneoff/resolve.rs
    - src/oneoff/todos.rs
    - src/state_reader/owner_items/todos.rs
    - src/ui/screens/oneoff.rs
    - src/task_cli.rs
    - tests/oneoff_e2e.rs
    - docs/CONFIGURATION.md
    - docs/SCRIPTING.md
decisions:
  - "A finished successor without a recorded head does not block a resume, whatever its outcome"
  - "The scan retries the deletion of a landed run's tracked branch, also for records without a reason"
  - "A directory with an unreadable run.json stays until the user deletes it"
  - "The picker keeps its order by file name; the inbox lists the same newest 200"
actuals:
  tokens: 27000
  tasks: 3
  commits: 12
plan_head_before: 73942a76
plan_head_after: 6d515431
completed: 2026-12-24
---

# Quick 261223-oai: Review findings set 15 Summary

All 13 findings on one-off runs are fixed at their cause; none was skipped.

## Findings

| # | Commit | Test |
|---|---|---|
| F1 | 2866ae17 | `the_price_table_matches_whole_model_ids`, `task_status_shows_live_spend_and_the_rate_limit_of_a_running_run` |
| F13 | 4b7dc98b | the existing follower and meter tests |
| F8 | f0b0ecfc | the same end-to-end test, `the_peak_never_decreases` and the two changed estimate tests |
| F9 | e69d5ed6 | `the_utilization_is_a_fraction_also_above_the_limit` |
| F10 | a3088f48 | `the_launchers_wrap_up_renders_as_launcher_not_you` |
| F7 | 78af7d5a | `an_unreadable_run_is_named_with_its_reason`, `recycle_an_orphan_run_dir_is_preserved_then_removed` |
| F2, F3, F4 | bee89300 | `the_key_plan_asks_whether_the_successor_still_stands_for_the_run`, `a_resume_that_fails_before_its_session_does_not_strand_the_old_run` |
| F12 | d3740747 | `the_newest_run_id_honors_the_collision_suffix` |
| F6 | 6cee3b43 | `a_tracked_branch_that_cannot_be_deleted_is_shown_and_deleted_later`, both landings into a branch that is not checked out, the branch-state test |
| F5 | e61614ca | `a_request_the_session_did_not_take_keeps_what_the_user_asked` |
| F11 | ead94fd0 | `the_newest_todos_are_listed_and_the_older_ones_counted`, `the_picker_says_how_many_older_todos_are_not_listed` |

## Seen failing before the fix

- F1 (Major), unit: `panicked at src/oneoff/runtime.rs:1396: claude-opus-5-6: [5.0, 25.0, 6.25, 0.5]`,
  the assertion `same(all(model), expected)` with 4 / 20 / 5 / 0.20 expected. End to end, the live
  line did not contain `≥ $4.00 so far`.
- F8, with only F1 applied: the finished run said `about $4.00 of $10.00` where `$2.50` is expected.
- F4: the second resume was refused with `the run was already resumed as oneoff-...`.
- F6: the tracked branch still existed after both landings, and the status said
  `none (deleted after landing)` while the branch was checked out in a worktree.
- F7: the scan reported `removed 2 orphan run dir(s)`, the damaged run among them.

The unit tests for F2, F3, F5, F9, F10 and F11 were not run against the old code.

## Verification

- Library tests `oneoff owner_items render_escape one_off inbox`: 752 passed.
- `oneoff_e2e` with the plan's filters: 43 passed.
- `oneoff_runtime_seam_guard`, `ui_thread_blocking_guard`, `spawn_seam_guard`, `inbox_cli`,
  `owner_digest`: 103 passed in all.
- `cargo fmt --check`, clippy with `-D warnings` for Linux and for `x86_64-pc-windows-gnu`: clean.
- Each of the 12 commits passes `cargo check --tests` on its own.
- The full suite was not run; it belongs to the coordinator.

## Existing tests whose assertions changed

- `a_message_already_folded_into_a_result_is_ignored` and
  `the_estimate_is_exact_only_right_after_a_reported_result`: a reported total below the estimate is
  now the spend, and it is exact (F8).
- `the_estimate_never_decreases` is now `the_peak_never_decreases` and checks the peak (F8).
- The live-spend end-to-end test reports $2.50 instead of $4.50 (F8).
- `the_price_table_is_notional_and_the_longest_prefix_wins` has a new name and more cases (F1).
- The collision-suffix test checks the whole order of `run_ids_newest_first` (F12).
- Tests that build a `OneoffView`, call `resume_refusal` or list todos follow the new signatures.

## Decisions (inferred, all reversible)

- F4: a successor that finished without a recorded head does not block, whatever its outcome. A
  crash during the clone or a planted finding strands the old run in the same way.
- F6: the scan also retries the deletion for landed runs of an older version, which have a branch
  and no reason on record.
- F7: a directory with an unreadable `run.json` stays until the user deletes it. The warning names
  the file and comes with every `task list`.
- F11: the picker keeps its order by file name, and `inbox --include todos` uses the same list.

## Deviations from Plan

**1. [Rule 1 - Bug] The picker did not scroll** (6d515431)
- Found during F11: the popup drew all rows from the top, so in a long list the selected row, the
  newest todos and the row to type a task were out of sight. Listing the newest todos would not
  have shown them.
- Fix: a window around the selection, as in the run list. Titles in the picker are cut at 90
  characters; the confirm popup still shows more. Test: `a_long_picker_keeps_the_selected_row_in_view`.

**2. The targeted tests ran once, on the finished code of all three tasks**, not after each task,
because every build waited about an hour in the machine's queue. The end-to-end tests ran against the
old code in the same slot.

## Open point

- Haiku 5.5 costs five times as much for prompts above 100,000 tokens. The table has only the lower
  price. No finding asked for it.

## Self-Check: PASSED

All 12 commits are on the branch, and the committed `src`, `tests` and `docs` equal the tested tree.
