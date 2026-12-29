---
phase: quick-261227-qrx
quick_id: 261227-qrx
plan: 01
subsystem: ui
tags: [phases-tab, roadmap, worktrees, selection, agents-scan]
requires: []
provides:
  - "worktree_only_phases: the one derivation of worktree-only phases behind the Roadmap and the Phases tab"
  - "phase_rows / listed_phases: the rows of the Phases tab, built in the UI layer"
  - "select_phase and pipeline_key: a Phases selection that holds its phase by key"
affects: [261227-qry]
tech-stack:
  added: []
  patterns:
    - "A list whose rows come and go with a scan is selected by row key, with the index as the fallback"
key-files:
  created: []
  modified:
    - src/app.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/mod.rs
    - src/state_reader/mod.rs
    - src/state_reader/workstreams.rs
    - docs/GETTING-STARTED.md
key-decisions:
  - "Waves of a worktree-only phase are open by default, also when all are done [inferred]"
  - "`e` refuses on a worktree-only row and in its pane without plans [inferred]"
  - "The Verify line of such a phase keeps its word and drops the command [inferred]"
  - "A selected phase that leaves the list keeps its key and returns with the phase, unless the user moved on or stepped into the pane of the phase shown instead [inferred]"
  - "ProjectState::scoped_phases, scoped_phase_count and ScopedPhase are gone [inferred]"
  - "A project whose scan finds only a worktree-only phase shows `1 wt phase` in its Status cell [inferred]"
requirements-completed: []
coverage:
  - id: D1
    description: "Enter on a worktree-only phase opens it on the Phases tab with its plans, marked with the worktree's @ref"
    verification:
      - kind: unit
        ref: "src/app.rs#enter_on_a_worktree_only_phase_lists_its_plans"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#a_worktree_only_phase_browses_like_any_other"
        status: pass
    human_judgment: false
  - id: D2
    description: "Both tabs list the same worktree-only phases, for the project and for each workstream"
    verification:
      - kind: unit
        ref: "src/ui/screens/detail.rs#both_tabs_list_the_same_worktree_only_phases"
        status: pass
    human_judgment: false
  - id: D3
    description: "A scan that finds only a worktree-only phase keeps the project's view"
    verification:
      - kind: unit
        ref: "src/app.rs#a_worktree_phase_only_scan_gets_a_view"
        status: pass
    human_judgment: false
  - id: D4
    description: "The Phases selection stays on its phase while rows come and go, and inside the list"
    verification:
      - kind: unit
        ref: "src/ui/screens/detail.rs#the_phase_selection_stays_on_its_phase_when_rows_come_and_go"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#a_vanished_worktree_only_selection_stays_in_bounds_and_comes_back"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#a_merged_worktree_phase_stays_selected"
        status: pass
      - kind: unit
        ref: "src/app.rs#a_scan_that_adds_a_row_keeps_an_untouched_selection"
        status: pass
    human_judgment: false
  - id: D5
    description: "Nothing on the Phases tab offers or queues a command in main for a worktree-only phase, and hostile names are drawn escaped"
    verification:
      - kind: unit
        ref: "src/ui/screens/detail.rs#a_worktree_only_phase_without_plans_says_where_it_is"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#a_worktree_only_phase_with_gaps_names_no_command"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#enqueue_is_refused_on_a_worktree_only_phase"
        status: pass
      - kind: unit
        ref: "src/ui/screens/detail.rs#hostile_worktree_only_text_reaches_no_cell_unescaped"
        status: pass
    human_judgment: false
actuals:
  tasks: 3
  commits: 3
plan_head_before: ee45dd5c5f79c5192b1394df63cb91363c11fb58
plan_head_after: e455fa7d39577ebbd7ad790ff424b986123edf26
duration: 21min
completed: 2026-12-27
status: complete
---

# Quick 261227-qrx: Worktree-only phases open in the Phases tab Summary

**A phase that only a linked worktree holds is now a row of the Phases tab: Enter on the Roadmap opens it with its plans from the worktree, the selection stays on it by key, and nothing there offers a command for main.**

## Accomplishments

- Enter on a worktree-only phase opens it with its plans, and the Phases tab lists it by itself, marked `@ref`.
- Both tabs read one list, for the project and for each workstream.
- A scan that finds nothing but such a phase no longer loses the project's view.
- The Phases selection is held by the phase's key, so rows that come and go do not move it.
- Without plans, the phase names its worktree and stage. `e` queues nothing on it, and its `Verify:` line names no command.

## Task commits

| Task | Commit | Files |
|------|--------|-------|
| 1: Enter opens the phase with its plans | 22d7b7a0 | app.rs, detail.rs, state_reader/mod.rs, state_reader/workstreams.rs |
| 2: The selection holds its phase | 3a6e549e | app.rs, detail.rs, screens/mod.rs |
| 3: No key or hint acts on main | e455fa7d | detail.rs, GETTING-STARTED.md |

## Verification

- The last targeted run (`ui::screens`, `state_reader::workstreams`, `_scan`, `worktree_only`, `phase_selection`, `enqueue_is_refused`) passed all 1696 tests. `cargo fmt --check` is clean.
- Every new test failed for its named reason before the fix, except `phase_rows_list_the_project_then_each_workstream`. It carries over the assertions of the removed `scoped_phases` test, so it passed from the start.
- For Task 1, the row type was written first with the worktree rows switched off, so that the tests compiled and failed on behavior.
- Not run here: clippy, the full suite and the guard tests under `tests/`. They are the coordinator's.
- Keys of the Phases tab, checked in `handle_key`: only `e` queues something for the selected phase. The Owner block's keys act on its own rows, `Tab` goes to the project's session, and every other command key is bound to another tab.

## Deviations from Plan

**1. [Rule 1 - Bug] The default selection is held for every opened project, not only for those with a view cache**
- Opening the Phases tab creates no view cache, so an untouched selection would not have been held. `hold_phase_selections` goes by `detail_sub_view_per_project`, which every opened detail screen sets.
- Commit: 3a6e549e

**2. [Rule 2 - Missing] Stepping into the Waves pane selects the phase that is shown**
- While the selected phase is out of the list, its neighbor is shown. If the user enters that neighbor's pane, the returning phase would have replaced it under him. `select_shown_phase` runs on Enter, Right and a click into the pane. The test covers Enter, not the click.
- Commit: 3a6e549e

**3. A worktree-only row reads the worktree's plans directly, not through `browsed_inference`**
- `browsed_inference` falls back to main's statuses. `PhaseRow::browsed` has no such fallback for these rows.
- Commit: 22d7b7a0

**4. A long `@ref` is cut in a narrow list**
- A ref is as long as its branch name, and uncut it could push out the phase id. The text keeps 12 cells.
- Commit: 22d7b7a0

## Known limits

- When several worktrees hold the same phase, the `@ref` mark names the most advanced copy (as the Roadmap does), while the pane browses the copy with the newest PLAN. The two can differ. The pane's title names its own worktree, and `e` opens the file from there.

## For 261227-qry

- The Phases list's rows come from `phase_rows`. The dim lines of empty workstreams below the list are outside the selection and the click region, so a scan line can follow the same pattern.

## Self-Check: PASSED
