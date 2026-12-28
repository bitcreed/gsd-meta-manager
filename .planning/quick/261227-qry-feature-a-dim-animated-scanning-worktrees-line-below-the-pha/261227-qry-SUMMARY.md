---
phase: quick-261227-qry
quick_id: 261227-qry
plan: 01
subsystem: ui
tags: [phases-tab, roadmap, worktrees, agents-scan, render-loop]
requires: [261227-qrx]
provides:
  - "AgentsScans: the running scan with the projects it covers, and the projects that had a first result"
  - "AppContext::scan_line: the one line both phase lists draw"
  - "Screen::animates: the last frame drew something that moves on its own"
  - "scan_projects_guarded reports the position of the project it is at"
affects: []
tech-stack:
  added: []
  patterns:
    - "A tick repaint is decided by what the last frame drew, recorded in a Cell of the screen"
key-files:
  created:
    - src/ui/screens/worktree_scan.rs
  modified:
    - src/app.rs
    - src/agents/mod.rs
    - src/ui/mod.rs
    - src/ui/roadmap_view.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/settle_pending.rs
    - tests/agents_scan.rs
    - tests/agents_unmerged.rs
    - docs/ARCHITECTURE.md
key-decisions:
  - "The frames are the pending settle's: | / - \\ [inferred]"
  - "Texts: `Waiting to scan worktrees …`, `Scanning other projects (3 of 17) …`, `Scanning worktrees …` [inferred]"
  - "`Scanning other projects` also covers the time after this project's turn, because all results arrive together [inferred]"
  - "On the Phases tab the line comes before the placeholder lines of empty workstreams [inferred]"
  - "A popup above the project view stops the animation, not the line [inferred]"
  - "No line where no list is drawn: a project still loading, one new to GSD, a Waves pane that takes the whole tab [inferred]"
  - "A list with room for one row only keeps its phase and draws no line [inferred]"
requirements-completed: []
coverage:
  - id: D1
    description: "The Phases list shows the line from opening until the project's first result, also an empty one or a panicked scan, and never on a rescan"
    verification:
      - kind: unit
        ref: "src/app.rs#scan_line_shows_below_the_phases_until_the_first_result"
        status: pass
      - kind: unit
        ref: "src/app.rs#scan_line_goes_when_the_scan_panicked"
        status: pass
      - kind: unit
        ref: "src/app.rs#scan_line_needs_an_event_sender"
        status: pass
    human_judgment: false
  - id: D2
    description: "An added or re-pathed project shows the line again, and an answer about the old path is dropped"
    verification:
      - kind: unit
        ref: "src/app.rs#scan_line_comes_back_for_an_added_or_moved_project"
        status: pass
    human_judgment: false
  - id: D3
    description: "The line names the step that runs, with position and total for another project's turn"
    verification:
      - kind: unit
        ref: "src/ui/screens/worktree_scan.rs#scan_line_names_the_step_that_runs"
        status: pass
      - kind: integration
        ref: "tests/agents_scan.rs#scan_line_position_is_the_project_being_scanned"
        status: pass
    human_judgment: false
  - id: D4
    description: "The Roadmap list shows the same line below its last listed row"
    verification:
      - kind: unit
        ref: "src/ui/roadmap_view.rs#scan_line_sits_below_the_last_listed_row"
        status: pass
      - kind: unit
        ref: "src/app.rs#scan_line_shows_on_the_roadmap_until_the_first_result"
        status: pass
    human_judgment: false
  - id: D5
    description: "The line is no row for the cursor, the page size or the mouse on either tab"
    verification:
      - kind: unit
        ref: "src/ui/screens/detail.rs#scan_line_is_no_row_of_the_phases_list"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#scan_line_is_no_target_of_the_roadmap_cursor"
        status: pass
      - kind: unit
        ref: "src/ui/roadmap_view.rs#scan_line_is_outside_the_roadmap_list_body"
        status: pass
    human_judgment: false
  - id: D6
    description: "The tick repaints only while the last frame drew the line"
    verification:
      - kind: unit
        ref: "src/app.rs#scan_line_repaints_on_the_tick_only_while_it_is_drawn"
        status: pass
    human_judgment: false
actuals:
  tasks: 3
  commits: 3
plan_head_before: d7667281fc2a29cd42797be1830c2e660a8ff7ba
plan_head_after: 1bc636ac63999867bfb46abeeb47e3f241d6f891
completed: 2026-12-27
status: complete
---

# Quick 261227-qry: Worktree scan line Summary

**Until a project's first worktree scan has answered, the Phases and the Roadmap list show one dim line with a spinner below their entries. It says whether the scan waits, is at another project (with a count) or is at this one.**

## Accomplishments

- The line is there from the opening of the project and goes with the first result, also when that is empty or the scan panicked. Rescans do not bring it back.
- An added project, or one with a new path, shows it again. An answer about the old path neither ends the line nor gives the project a view.
- The count is the position the scan thread itself writes.
- The cursor, the page size and the mouse rows of both lists do not include the line.
- The tick repaints only while the last frame drew the line. There is no new timer.

## Task commits

| Task | Commit | Files |
|------|--------|-------|
| 1: The Phases list shows the line | 86758872 | worktree_scan.rs, app.rs, detail.rs, screens/mod.rs, settle_pending.rs |
| 2: The line names the step | 05743223 | agents/mod.rs, app.rs, worktree_scan.rs, agents_scan.rs, agents_unmerged.rs |
| 3: The Roadmap shows the same line | 1bc636ac | roadmap_view.rs, detail.rs, ui/mod.rs, app.rs, worktree_scan.rs, ARCHITECTURE.md |

## Verification

- Last run, on the code of the last commit: 531 unit tests of the plan's filters and their neighbors, `agents_scan` (17), `agents_unmerged` (12), `late_answer_guard` (4), `owner_settle_guard` (3) and `ui_thread_blocking_guard` (3) passed. `cargo fmt --check` is clean, and the build has no warnings.
- The new tests of the drawn line, the step and the position failed first because the line, the step or the position was missing. Two did not fail first: `scan_line_moves_through_the_settle_frames` was written together with the text function it tests, and the new check in `every_per_alias_map_is_pruned` together with the prune.
- Not run here: clippy and the full suite. They are the coordinator's. The line was not looked at in a real terminal, only in rendered test frames.

## Deviations from Plan

**1. [Rule 1 - Bug] The line was not dim after Task 1**
- Task 1 put the gray on the `Line`, but cutting a line to the list's width keeps only the styles of its spans. The first tests read the text and the unit's style, not the drawn cell. The style is on the span now, and both tabs have a test that reads the cell's color.
- So commits 86758872 and 05743223 draw the line in the default color; 1bc636ac corrects it.

**2. The Roadmap field is called `line_below`**
- The widget only draws a line it is given. The output is `scan_line_drawn`, as planned.

## Differences caused by 261227-qrx

- None in behavior. The entries are `phase_rows`, and the empty workstream lines are drawn as the plan describes.
- The `AgentsScanned` handler now also calls `hold_phase_selections` before it replaces the views. That stays as it was.

## Known limits

- With nothing listed (`No phases found`, `No roadmap data available`) the line uses the whole pane.
- While the line is on the Roadmap, the recorded list body ends at the last listed row, so the blank rows under a short list are not part of it.

## Self-Check: PASSED
