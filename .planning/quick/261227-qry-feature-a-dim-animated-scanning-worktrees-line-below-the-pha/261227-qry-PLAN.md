---
quick_id: 261227-qry
mode: quick-batch
phase: quick-261227-qry
plan: 01
type: execute
wave: 2
depends_on: ["261227-qrx"]
files_modified:
  - src/ui/screens/worktree_scan.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/settle_pending.rs
  - src/ui/screens/detail.rs
  - src/app.rs
  - src/agents/mod.rs
  - src/ui/roadmap_view.rs
  - src/ui/mod.rs
  - tests/agents_scan.rs
  - tests/agents_unmerged.rs
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [S1, S2, S3, S4, S5] # item-local names, no ROADMAP linkage
must_haves:
  truths:
    - "From the opening of a project until its first worktree scan result, the Phases list and the Roadmap list each show one dim animated line directly below their phase entries"
    - "The line names what really runs: waiting for a scan, another project's turn with its position and the total, or this project's worktrees"
    - "The first result takes the line away for good, also when it is empty or the scan panicked; later rescans never bring it back"
    - "A project that is added or gets another path shows the line again until a scan of that path has answered, and never the old path's worktree phases"
    - "Without an event sender no scan can start, so no line is drawn"
    - "The line is no row: cursor, selection index, page size and mouse rows address phases only"
    - "A tick repaints only while the last frame drew the line"
  artifacts:
    - path: src/ui/screens/worktree_scan.rs
      provides: "the running scan, the projects whose first result is in, the step to name and the line's text"
      contains: "struct AgentsScans"
    - path: src/ui/roadmap_view.rs
      provides: "a line below the last listed row, outside the recorded list body"
      contains: "scan_line_drawn"
  key_links:
    - from: src/app.rs
      to: src/ui/screens/worktree_scan.rs
      via: "the session poll begins a scan with the projects it covers, and the AgentsScanned handler ends it, whatever the payload holds"
      pattern: "agents_scans"
    - from: src/app.rs
      to: src/ui/screens/detail.rs
      via: "the tick asks the top screen whether its last frame drew something that moves on its own"
      pattern: "animates\\(\\)"
    - from: src/agents/mod.rs
      to: src/ui/screens/worktree_scan.rs
      via: "the scan writes the position of the project it is at into a shared counter, which the render reads"
      pattern: "AtomicUsize"
---

<objective>
While a project's first worktree scan result is outstanding, both phase lists say so with one dim animated line below their entries.

| Name | Requirement | Task |
|------|-------------|------|
| S1 | The line on the Phases list and on the Roadmap list, directly below the phase entries, animated with the pending settle's spinner frames | 1, 3 |
| S2 | It names the step that is really running, with a count where one is known | 2 |
| S3 | It ends with the project's first result of any kind, does not return on a rescan, returns for an added or re-pathed project, and never shows where no scan can run | 1 |
| S4 | It is not selectable: outside selection index, cursor walk and mouse rows | 1, 3 |
| S5 | It repaints on the existing tick, only while it is on screen | 1, 3 |

Purpose: a worktree-only phase can appear seconds after the project was opened; until then the user sees that entries are still being looked for.
Output: a small module for the scan's state and the line, its use on both tabs, tests, and a corrected sentence in docs/ARCHITECTURE.md.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md

Item 261227-qrx is merged before this one and changes the same functions in detail.rs and app.rs: one shared list of a scope's phases, worktree-only ones included, for both tabs, and the `AgentsScanned` gate. Read its SUMMARY.md in `.planning/quick/261227-qrx-*/` first. This plan names functions, not lines; where that item renamed or moved one, follow it. "The entries" below means its shared list.

How the scan works today, and stays:
- `Action::Tick` in src/app.rs starts it every 20 ticks (about 5 s) on a detached thread when none runs and `ctx.event_tx` is set. It covers all registered projects one after the other and sends one `Action::AgentsScanned` at the end, with an empty payload after a panic.
- The handler replaces `ctx.agent_views`, and a project with nothing to show has no entry there. So "no view" does not mean "not scanned".
- `AppContext.agents_scan_in_flight` is the only record of a running scan.

Decisions taken for this item (all inferred):
- The frames are the pending settle's (`|`, `/`, `-`, `\`), since the request says to reuse them.
- The texts, with the spinner frame and a space in front: `Waiting to scan worktrees …`, `Scanning other projects (3 of 17) …`, `Scanning worktrees …`. They are short because the Phases list has 31 cells on an 80-column terminal; a longer one is cut with `…` and keeps its meaning.
- "Scanning other projects" also covers the time after this project's turn, because the result of all projects arrives together.
- On the Phases tab the line comes before the placeholder lines of empty workstreams.
- A popup above the project view stops the animation, not the line; the first result still removes it.
- No line where no list is drawn: a project whose files are still loading, one that is new to GSD, and a focused Waves pane that takes the whole tab.

Rules for the work:
- Test first: see each new test fail for the right reason. Name the new tests with the prefix `scan_line_`, so one filter runs them.
- `rtk` filters cargo's output; the verify commands go around it. The machine is loaded: run cargo in the background and wait for it to end.
- Leave `cargo fmt --check` clean. The full gate is the coordinator's. Commit path-scoped with the trailers from the batch spec. Do not touch src/oneoff/.
- Comments say what holds now and why, without task, phase or decision numbers. US spelling.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: The Phases list shows the line until the project's first result (S1, S3, S4, S5)</name>
  <files>src/ui/screens/worktree_scan.rs, src/ui/screens/mod.rs, src/ui/screens/settle_pending.rs, src/ui/screens/detail.rs, src/app.rs</files>
  <read_first>src/app.rs: `Action::Tick`, `Action::AgentsScanned`, `settle_pending_redraw_due`, `prune_driver_maps`, and the tests around `obs_app`, `next_agents_scan` and `every_per_alias_map_is_pruned`. src/ui/screens/detail.rs: `render_phases_body`, `reset_regions`, and the tests named `sentriq_empty_workstream_phases_*`. src/ui/screens/mod.rs: `trait Screen`, `forget_project`, `adopt_config`. src/ui/screens/settle_pending.rs: `spinner`.</read_first>
  <behavior>
    Through the real `App` (src/app.rs, with `obs_app` and a rendered `DetailScreen` on the Phases tab):
    - `scan_line_shows_below_the_phases_until_the_first_result` (write this one first): right after opening, the row below the last phase says `Waiting to scan worktrees …`; after 20 ticks, with the scan's real answer received from the channel but not applied yet, it says `Scanning worktrees …`; applying that answer, of a folder with nothing to show, requests a redraw and the line is gone while `agent_views` is still empty; 20 more ticks start a rescan and no line comes back
    - `scan_line_goes_when_the_scan_panicked`: an empty payload after a scan was started ends it
    - `scan_line_needs_an_event_sender`: with `event_tx` unset there is no line, and a tick requests no redraw
    - `scan_line_comes_back_for_an_added_or_moved_project`: through `adopt_config`, for a new alias, for an alias with another path, and for one that was removed and added again. When the path changes while a scan of the old path runs, that scan's answer neither removes the line nor gives the project a view; the next scan's answer does both. The old path's view is gone as soon as the new path is adopted
    - `scan_line_repaints_on_the_tick_only_while_it_is_drawn`: a tick redraws with the line on screen; not on the dashboard, not on another tab, not with the help screen on top, not with a focused Waves pane that fills a narrow tab, and not after the first result
    In src/ui/screens/detail.rs:
    - `scan_line_is_no_row_of_the_phases_list`: `j` past the end stops at the last phase, the recorded list has as many rows as entries, a click on the line changes nothing, the line is above the placeholder of an empty workstream, a list with no entry shows `No phases found` and the line under it, and a one-row list keeps its phase
    In src/ui/screens/worktree_scan.rs:
    - `scan_line_moves_through_the_settle_frames`: the text at 0, 250, 500 and 750 ms, and the dim style
    `every_per_alias_map_is_pruned` covers the new field
  </behavior>
  <action>
The state. Create src/ui/screens/worktree_scan.rs with a public `AgentsScans` (derives `Default`): the running scan, if any, as the list of (alias, path) it covers, and the set of aliases whose first result is in. It replaces the field `agents_scan_in_flight` of `AppContext` as `agents_scans`, so that there is one record of a running scan; move the field's comment to the type and adapt the tests that set or read the flag. Methods: `is_running`; `begin` with the covered projects; `finish`, which ends the running scan and returns what it covered; a way to mark an alias as answered that says whether it was new; `forget` for one alias; `retain` for the prune.

The step. In the same file add an enum for what is going on, with `Waiting` and `ThisProject`, and a method on `AppContext` that gives the step for an alias or nothing. Nothing when `event_tx` is unset, when the alias is not registered, or when it has had its first result. `ThisProject` when the running scan covers the alias with the path it is registered with now, otherwise `Waiting`; a scan of an old path is not one of this project.

The line. A function that turns a step and an elapsed `Duration` into the one `Line`: two spaces, the frame from `settle_pending::spinner` (make it `pub(crate)`), a space, the text. Style it with the dark gray the neighboring placeholder lines and the Roadmap use for dim. The render passes the time since the UNIX epoch, so no start instant has to be kept. The text is fixed words and numbers only, never a name from a project.

The scan's start and end in src/app.rs. On the poll, call `begin` with a copy of the project list only when `spawn_detached` says the thread started. The `AgentsScanned` handler calls `finish` first and whatever the payload holds, and marks every covered project whose registered path is still the covered one (`is_registered_at`). Skip a payload entry whose alias was covered with another path than it has now. When at least one mark is new, request a redraw, so the line also leaves a frame that has a popup on top; correct the comment that says this arm never redraws for a fleet without agents. `forget_project` forgets the alias and drops its `agent_views` entry, which belongs to the old path; `prune_driver_maps` retains registered aliases.

The Phases tab. In `render_phases_body`, put the line in front of the empty workstreams' placeholder lines and draw them all as those are drawn today: below the list's own rect, outside the recorded region, at most all but one row. With no entries, it follows `No phases found`. Record in a `Cell<bool>` of `DetailScreen` whether the frame drew the line; `reset_regions`, the first write of every frame, clears it.

The tick. Give `Screen` a method `animates`, false by default, documented as: the last frame drew something that moves on its own, so each tick has to draw again. `DetailScreen` answers with the cell. In `Action::Tick`, next to the settle check, request a redraw when the top screen animates. Add no timer and no other redraw.
  </action>
  <verify>
    <automated>rtk bypass heavy cargo test --lib -- scan_line agents_scan every_per_alias_map sentriq_empty_workstream settle_pending</automated>
    <automated>grep -c "fn scan_line_shows_below_the_phases_until_the_first_result" src/app.rs # [HEAD=0 EXPECT>=1]</automated>
    <automated>grep -c "fn scan_line_comes_back_for_an_added_or_moved_project" src/app.rs # [HEAD=0 EXPECT>=1]</automated>
    <automated>grep -c "fn scan_line_is_no_row_of_the_phases_list" src/ui/screens/detail.rs # [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>With a real `App`, ticks and a real scan, the line appears below the last phase, moves only while it is on screen, leaves with the first result of any kind and stays away; selection and clicks are as before.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The line names the step that is running (S2)</name>
  <files>src/agents/mod.rs, src/app.rs, src/ui/screens/worktree_scan.rs, tests/agents_scan.rs, tests/agents_unmerged.rs</files>
  <read_first>src/agents/mod.rs: `scan_projects_guarded`. src/session_detector.rs: `ProcessProbe`. tests/agents_scan.rs: `agents_fixture`, `plain_repo`, `a_projects_scan_is_sorted_by_alias_and_isolates_failures`. src/ui/screens/worktree_scan.rs from Task 1.</read_first>
  <behavior>
    - `scan_line_position_is_the_project_being_scanned` (tests/agents_scan.rs): a probe that reads the counter whenever it is asked sees 2 for the agent rows of the second of two projects, and never another value
    - `scan_line_names_the_step_that_runs` (src/ui/screens/worktree_scan.rs), a table for one project of three: no scan runs, or one runs that has not reached a project or does not cover this one: `Waiting to scan worktrees …`; the scan is at another project, before or after this one's turn: `Scanning other projects (1 of 3) …` and `(3 of 3)`; it is at this project: `Scanning worktrees …`
  </behavior>
  <action>
`scan_projects_guarded` gets a fourth parameter, a shared `&AtomicUsize`. Before it scans a project it stores that project's position in `projects`, counted from 1; 0 means that no project was reached yet. Say so in its comment. Update its callers: the thread in src/app.rs and the two integration tests.

`begin` takes the counter as an `Arc<AtomicUsize>` next to the covered projects; src/app.rs creates one per scan and gives a clone to the thread. The step gets a third variant for another project, with position and total. It is `Waiting` while the counter is 0, because the thread then still prepares its look at the processes and scans nothing; `ThisProject` only while the counter stands at this alias; and the new variant otherwise. The render reads the counter, and the tick that already repaints the line brings the next step on screen, so no message is sent for it.
  </action>
  <verify>
    <automated>rtk bypass heavy cargo test --lib -- scan_line agents_scan</automated>
    <automated>rtk bypass heavy cargo test --test agents_scan --test agents_unmerged</automated>
    <automated>grep -c "fn scan_line_position_is_the_project_being_scanned" tests/agents_scan.rs # [HEAD=0 EXPECT>=1]</automated>
    <automated>grep -c "fn scan_line_names_the_step_that_runs" src/ui/screens/worktree_scan.rs # [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>At every moment the text says what the scan thread is doing for this project, and the number shown is the position the thread wrote.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: The Roadmap list shows the same line (S1, S4, S5)</name>
  <files>src/ui/roadmap_view.rs, src/ui/screens/detail.rs, src/ui/mod.rs, src/app.rs, docs/ARCHITECTURE.md</files>
  <read_first>src/ui/roadmap_view.rs: `RoadmapView`, `RoadmapViewState`, `render_list`, the `StatefulWidget` impl, and the test `mouse_roadmap_view_records_the_list_body_and_fold_glyph_cells`. src/ui/screens/detail.rs: `render_roadmap`. docs/ARCHITECTURE.md, section "Render Strategy".</read_first>
  <behavior>
    In src/ui/roadmap_view.rs, side by side and stacked:
    - `scan_line_sits_below_the_last_listed_row`: directly under it when the list is short; on the last body row, above a Notes line, when the list is longer than the pane, and then also with the cursor on the last phase, which stays visible; under `No roadmap data available` when the model is empty
    - `scan_line_is_outside_the_roadmap_list_body`: the recorded body ends above it, the page size leaves its row out, and a body of one row keeps its phase and draws no line
    In src/ui/screens/detail.rs:
    - `scan_line_is_no_target_of_the_roadmap_cursor`: `G` lands on the last phase and a click on the line moves nothing
    In src/app.rs:
    - `scan_line_shows_on_the_roadmap_until_the_first_result`: drawn, repainted by a tick, gone after the first result, and then no tick repaints
  </behavior>
  <action>
`RoadmapView` gets a field for an optional `Line<'static>` to draw below the rows, and `RoadmapViewState` an output `scan_line_drawn`. In `render_list` the line takes one row from the body when that leaves at least one; draw it right after the last visible row, cut to the pane with `fit`. While it is drawn, `list_body` ends with the last listed row and `list_rows` is the smaller page. Count its row in the height the stacked form asks for. In the empty form it goes on the row after the message, if there is one. Without the line every frame stays as it is: the existing tests of this file must pass with only the new field added to their constructors, here and in src/ui/mod.rs.

`render_roadmap` passes the line that Task 1 builds and stores `scan_line_drawn` in the cell of `DetailScreen`; the tick needs nothing new.

In docs/ARCHITECTURE.md, "Render Strategy", correct the bullet on the 250ms tick: it says the tick never drives rendering. It expires status messages, drives the periodic polling, and repaints only while something on screen moves on its own: a live launcher run's heartbeat age, a pending settle's badge, or the worktree scan line.
  </action>
  <verify>
    <automated>rtk bypass heavy cargo test --lib -- scan_line roadmap mouse_ render_escape_guard glyphs</automated>
    <automated>rtk bypass heavy cargo test --test ui_thread_blocking_guard --test owner_settle_guard --test late_answer_guard</automated>
    <automated>cargo fmt --check</automated>
    <automated>grep -c "fn scan_line_sits_below_the_last_listed_row" src/ui/roadmap_view.rs # [HEAD=0 EXPECT>=1]</automated>
    <automated>grep -c "worktree scan line" docs/ARCHITECTURE.md # [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>Both tabs show the same line under their entries for the same time, the Roadmap's cursor, page size and mouse rows address listed rows only, and the docs describe the tick as it is.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project folders and worktrees → screen | Names of directories, branches and phases are third-party text |
| scan thread → UI state | An answer can arrive for a path that is no longer registered |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-qry-01 | Tampering | text of the scan line | low | mitigate | The line holds fixed words and two numbers, never an alias, path or branch, so nothing untrusted reaches the terminal through it |
| T-qry-02 | Spoofing | `AgentsScanned` for a re-pathed alias | medium | mitigate | The handler compares the covered path with the registered one and skips the entry; `forget_project` drops the old view (Task 1) |
| T-qry-03 | Denial of service | tick redraw | low | mitigate | Repaint only when the last frame drew the line; no line without an event sender; a panicked scan counts as an answer (Task 1) |
| T-qry-SC | Tampering | cargo installs | low | accept | No dependency is added |
</threat_model>

<verification>
- `rtk bypass heavy cargo test --lib -- scan_line agents_scan roadmap` passes, and its output names all new tests.
- `cargo fmt --check` is clean.
- No file under src/oneoff/ and no batch file of another run is changed.
</verification>

<success_criteria>
- Opening a project shows the line at once on Phases and on Roadmap; it is gone after the project's first scan answer and does not come back while the program runs, unless the project is added again or gets another path.
- The text never names a step that is not running.
- An idle dashboard and every tab without the line are not repainted by the tick.
</success_criteria>

<output>
Create `261227-qry-SUMMARY.md` in this plan's directory when done. Name the inferred decisions in it, and any place where item 261227-qrx made this plan's description differ from the code.
</output>
