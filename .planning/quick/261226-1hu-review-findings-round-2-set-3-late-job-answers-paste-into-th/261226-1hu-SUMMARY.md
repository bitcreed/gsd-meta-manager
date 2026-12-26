---
quick_id: 261226-1hu
phase: quick-261226-1hu
plan: 01
status: complete
subsystem: tui
tags: [tui, background, driver, paste, guard-tests]
requires: []
provides:
  - "Job::answers_in_place and Background: the one place where a late answer of a job is stopped"
  - "Screen::spot, Screen::paste, Screen::waits_for_new_run"
  - "tests/late_answer_guard.rs: the list of all background answers"
  - "tests/common/source.rs: the source scanner of both guards"
affects: [app, background, "ui::screens", docs]
tech-stack:
  added: []
  patterns: ["an answer counts only at the place it was asked for", "a guard test lists every request with what its answer does"]
key-files:
  created: [tests/late_answer_guard.rs, tests/common/source.rs]
  modified: [src/background.rs, src/app.rs, src/ui/screens/mod.rs, src/ui/screens/config_apply_confirm.rs, src/ui/screens/detail.rs, src/ui/screens/inbox.rs, src/ui/screens/normal.rs, src/ui/screens/settle_popup.rs, src/ui/screens/owner_actions.rs, src/ui/screens/owner_settle.rs, src/ui/screens/add_project.rs, src/ui/screens/driver_launch.rs, src/ui/screens/driver_steer.rs, src/ui/screens/render_escape_guard.rs, tests/ui_thread_blocking_guard.rs, AGENTS.md, docs/ARCHITECTURE.md, docs/CONFIGURATION.md, docs/DEVELOPMENT.md, docs/TESTING.md]
decisions:
  - "The place is what the screen says about itself, not a count of keys; a screen that says nothing counts as left at the next key or click"
  - "A late edit stays as a prepared session and opens with the next e"
  - "The waiting lines of the driver flow stay up to 12 s, so that an answer that never comes cannot leave one forever"
completed: 2026-12-26
actuals:
  tokens: 42741
  tasks: 3
  commits: 5
plan_head_before: eb33b3f0340489f6d09172ee6c0e749e618c5b24
plan_head_after: 3d6d731ae1a44ebd231f315fb5c444581522c505
---

# Quick 261226-1hu: Late job answers, paste into the move prompt, UI-thread guard Summary

A background answer opens a screen or does something only while the user is still at the screen, tab,
project and row where he asked, with no text field open; one check in `Done::apply` holds this for
all jobs, and a guard test lists every answer.

## Commits

| Commit | Finding | What |
|--------|---------|------|
| f13fbef5 | F1 | the rule for the answers of jobs, the waiting line, the spots of the screens |
| e8905817 | F1 | the answers of the driver flow, which come as actions |
| 2669060d | F3 | a paste reaches the empty move-phase prompt |
| 0593b7f2 | F4 | the UI-thread guard looks into every boxed answer; the scanner is a shared file |
| 3d6d731a | F1 | `late_answer_guard` and the docs |

F2 is not part of this item; 261226-1hv has fixed it. No finding was wrong.

## Tests seen failing on the unfixed code

Production code of eb33b3f0 with the new tests:

| Test | Message |
|------|---------|
| `apply_to_all_asks_only_while_the_user_is_where_he_pressed_a` | a filter: left "config_apply_confirm", right "detail" |
| `the_screen_says_it_is_looking_at_the_projects_until_the_answer` | left "", right "Looking at the projects..." |
| `an_add_that_answers_late_leaves_the_cursor_where_it_is` | left Some("zero"), right Some("two") |
| `a_late_answer_of_a_row_key_opens_nothing_and_says_so` | inbox o [Char('j')]: left Some("owner_file_view"), right None |
| `the_chooser_says_that_it_lists_the_phases_and_a_closed_one_is_not_replaced` | the frame lacks "Listing phases..." |
| `launcher_edit_a_late_answer_opens_nothing_and_says_so` | ready, another tab: the editor was requested, right None |
| `launcher_edit_an_editor_that_did_not_open_opens_with_the_next_e` | another tab: the editor was requested, right None |
| `launcher_edit_the_status_line_says_what_is_awaited` | left None, right Some("Creating the run...") |
| `launcher_new_run_a_late_answer_leaves_the_input_and_the_selection_alone` | closed: the selection moved from "before" to the new run |
| `a_paste_fills_the_empty_phase_field` | "3": the prompt stays empty |
| `a_digit_typed_during_a_stall_stays_in_the_empty_phase_field` | Char('3'): left false, right true |
| `every_text_entry_screen_says_so` (list changed) | text entry not declared: SettlePhaseScreen, "candidates over the inbox" |
| `the_scanner_reports_a_planted_call_and_spares_a_handed_off_one` | the three planted answers are missing from the report |

For that run two lines of the row-key test were changed, because they use the new waiting line. A
blocking call planted in the answer of `open` in config_apply_confirm.rs passed the old guard; the
new one reports `src/ui/screens/config_apply_confirm.rs:50 in open: .exists()`.

## Mutations, each seen failing

| Mutation | Tests |
|----------|-------|
| the late check out of `Done::apply` | `an_answer_in_place_is_not_applied_anywhere_else` (another row), `a_question_never_opens_over_a_text_field`, `a_late_answer_does_not_open_a_screen_over_another_one`, the Config, row-key, add and chooser tests |
| the row out of the spots of detail.rs and inbox.rs | both `the_spot_changes_with_what_the_keys_act_on`, the Config and row-key tests |
| `answers_in_place` off LOOK | `an_answer_that_opens_or_acts_is_bound_to_its_place`: open, job "LOOK" acts, and its job has no `answers_in_place` |
| a job with a `Push` in preferences.rs | `every_request_for_background_work_says_what_its_answer_does`: job "PLANTED" is listed 0 times |
| the check out of `finish_new_run_check` | `every_screen_the_app_opens_by_itself_checks_the_place`: open_screen( without `run_is_on_screen(` in front of it, twice |
| a `Pop` from the answer of `edit_queue` | `an_answer_that_opens_or_acts_is_bound_to_its_place`: job "EDIT" is listed as reporting only: ScreenAction::Pop |

All are taken out again; the committed files equal the saved ones byte for byte.

`the_status_line_says_that_the_diff_is_written_until_the_answer` and
`the_waiting_line_belongs_to_the_job_that_runs` were written after the code and not seen failing.

## Existing tests that changed

- `launcher_new_run_another_failure_closes_the_input_and_says_why` types its slug and presses Enter first. Its assertions are the same.
- `launcher_steer_a_failed_answer_waits_while_the_user_is_elsewhere` takes its places from the shared helper `elsewhere()`.
- `the_answer_shows_only_its_name` follows the new field of `Done`.
- render_escape_guard.rs: `SettlePhaseScreen` is in the list of screens that always take text, which is the stricter one.

## Verification

Exit status 0 for each:

- each of the first two commits by itself: its new and nearest tests, 66 and 70 passed
- the final code: `--lib` for app, main_loop, background, input, ui, startup and loader, 2004 passed
- `ui_thread_blocking_guard` 3, `late_answer_guard` 4, `async_blocking_guard` 8, `spawn_seam_guard` 12, `owner_settle_guard` 3, `oneoff_runtime_seam_guard` 2, `focus_entry_guard` 3
- `cargo fmt --check`
- `cargo clippy --locked --all-targets -- -D warnings`

Not run: the full suite, the app by hand in a terminal, macOS.

## What a user sees

- `a` on the Config tab, `o`, `A`, `x`, `y`, `m`, `e` and `t` do nothing when he has moved on before the answer; the status line says `...: you moved on, nothing was done`. Going away and back keeps the answer.
- The status line says what the app waits for: `Looking at the projects...`, `Opening the file...`, `Creating the run...` and others.
- The editor of a run, its questions and the launch form open only while that run is on screen. The status line names the run and `[e]` or `[R]`; the text stays on disk.
- A project that was added or created late does not move the cursor of the dashboard.
- A phase number can be pasted into the empty move prompt. A paste without one is refused in words.

## Public API

- Added: `Job::answers_in_place`; `background::{Place, Spot}`; `Background::{is_awaiting, user_is_at, waiting, answer_is_late}`; `Screen::{spot, paste, waits_for_new_run}`, each with a default; `driver_launch::{late_created_copy, late_exists_copy, late_check_copy}`; `driver_steer::{editor_not_opened_copy, edit_kept_copy}`.
- Removed: nothing.

## Deviations from Plan [inferred]

1. A late `DriverEditStale` drops no session. Nothing needs it, and it could drop the one of an editor that is about to open.
2. A late "already exists" has a shorter line of its own, because `exists_copy` does not fit 62 cells.
3. The waiting lines of the driver flow are held up to 12 s and not renewed until the answer. An answer that is lost would leave them forever.
4. The App tells the place with `user_is_at(spot, text_field)`; there is no `place()`.
5. `late_answer_guard` also lists the pushes and pops of the screen stack itself.

## Known limits

- The guard reads the text of a request and its answer, not the functions they call. The one answer that acts through a function, `t` on the Backlog tab, is listed as in place.
- A key `j` or `k` typed into the empty move prompt during a stall is kept as text would be, so it moves the list. Enter is still dropped.
- When a list of runs that was started before a creation answers after it, the selection can leave the new run. The editor is then reported as not opened, and `e` opens it.

## Self-Check: PASSED

Both created files exist, all five commits are ancestors of HEAD, Cargo.lock is unchanged, and the
working tree holds nothing uncommitted but this summary.
