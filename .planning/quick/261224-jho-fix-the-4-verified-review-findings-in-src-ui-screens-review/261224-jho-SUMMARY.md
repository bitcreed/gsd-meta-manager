---
quick_id: 261224-jho
phase: quick-261224-jho
plan: 01
status: complete
subsystem: ui (Create, Add, Remove and Preferences screens)
tags: [status-messages, text-prompts, preferences]
requires: [261224-09b]
provides:
  - text_prompt::status_note (one drawing of a status message for the prompts and Preferences)
  - text_prompt::render_empty_main and text_prompt::leave
affects: [Create project, Add project, Preferences, Remove project]
tech-stack:
  added: []
  patterns: ["the answer of a background job that belongs to a screen is state shared with that screen, not a status message"]
key-files:
  created: []
  modified:
    - src/ui/screens/add_project.rs
    - src/ui/screens/create_project.rs
    - src/ui/screens/delete_confirm.rs
    - src/ui/screens/preferences.rs
    - src/ui/screens/render_escape_guard.rs
    - src/ui/screens/text_prompt.rs
decisions:
  - "The Create popup opens at once and does not wait for the disk"
  - "Preferences shows a status line below its frame, only while there is a message"
actuals:
  tokens: 5500
  tasks: 2
  commits: 4
plan_head_before: 09c86963d99fd1c66c60a7bd42aa66fd56a3a9df
plan_head_after: 989e622c6400e1348461665885cb6a513ffa900a
completed: 2026-12-25
---

# Quick 261224-jho: Create, Add, Remove and Preferences review findings Summary

The Create popup names an existing folder itself, Preferences shows its status messages, and an empty path creates nothing.

## Findings

| Name | Result | Commit | Covered before by 261224-09b |
|------|--------|--------|------------------------------|
| F1 (Minor) | fixed: the existing folder is state of the Confirm phase; Preferences draws the status message below its frame | 3bca8c01, a9b8b77c | the status message below the two prompts (`N matches`) |
| F2 (Minor) | fixed: an empty path, also one of spaces, is refused in the field; `.` still works | 3bca8c01 | the refusal on the Add screen only |
| F3 (Minor) | fixed: one empty main area, one way out of the prompts | 0270bf8e | editing keys, input row, completion, and one Esc arm per screen instead of two |
| F4 (Nit) | fixed: the two comments in `delete_confirm.rs` | 989e622c | both comments in `add_project.rs` |

## Failing assertions seen first

- `an_existing_folder_is_named_in_the_popup`: `text.contains(EXISTS)` was false for an existing folder.
- `a_late_answer_about_the_folder_reaches_the_popup`: the answer was a status message, not `ScreenAction::None`.
- `an_empty_path_is_refused`: `"" left the path field`.
- `g_without_a_selected_project_says_why_and_stays`: the last row held the frame, not `Register a project first`.

## Tests

- `cargo test --lib` with the filters of create_project, preferences, text_prompt, add_project, delete_confirm, render_escape_guard and ui::tests: 74 passed. After the comment changes delete_confirm and ui::tests again: 21 passed.
- `cargo test --test ui_thread_blocking_guard`: 3 passed, run after Task 1.
- `cargo fmt --check`: clean. Clippy and the full suite were not run here; the coordinator runs them.

## Decisions (inferred, reversible)

- The popup does not wait for the disk. An Enter typed ahead can confirm before the line about the folder appears; `git init` changes no file of the user.
- The status line of Preferences stands below the frame and takes rows only while there is a message.
- The footer row under the Create popup stays empty.
- `.` and `~` are explicit answers and stay allowed.
- Completion to the common prefix comes with 261224-jhj.

## Deviations from Plan

- One test more than planned: `a_late_answer_about_the_folder_reaches_the_popup` runs the look in the background, the way the app does.
- The one-sentence comment planned for `render` in `add_project.rs` stands at `text_prompt::render_empty_main`, where the empty frame is drawn now.
- The adjudication of Preferences changed from "no identity" to "identity", with a second fixture state in `render_escape_guard`, as planned. No expectation of another existing test changed.

## Self-Check: PASSED
