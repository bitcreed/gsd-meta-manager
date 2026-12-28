---
quick_id: 261227-qrx
mode: quick-batch
phase: quick-261227-qrx
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/app.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/mod.rs
  - src/state_reader/mod.rs
  - src/state_reader/workstreams.rs
  - docs/GETTING-STARTED.md
autonomous: true
must_haves:
  truths:
    - "Enter on a Roadmap phase that only a linked worktree holds opens the Phases tab on that phase, with its plans listed from the worktree"
    - "The Phases tab lists the worktree-only phases of the project and of each workstream, the same ones the Roadmap draws, each marked with the worktree's `@ref` in its row and in its header"
    - "Such a phase without plans opens too, says that it is only on that worktree and has no plans yet, and names no `/gsd-` command"
    - "The Phases selection stays on its phase while worktree-only rows arrive and leave, and is always inside the list"
    - "`e` on the Phases tab refuses for a worktree-only phase and says why; on a plan of one it opens the worktree's PLAN.md"
    - "A project whose scan finds nothing but a worktree-only phase keeps its agent view, so the phase shows"
    - "`ProjectState` is the same before and after a scan that finds a worktree-only phase"
  artifacts:
    - path: src/ui/screens/detail.rs
      provides: "the one list of worktree-only phases for both tabs, the Phases rows built on it, and the one place that sets the Phases selection"
      contains: "fn phase_rows"
    - path: src/ui/screens/mod.rs
      provides: "the key of the selected phase beside its row"
      contains: "pipeline_key"
    - path: src/app.rs
      provides: "the scan gate that keeps a view holding only worktree phases, and the end-to-end test of the report"
      contains: "agents.worktree_phases.is_empty()"
    - path: docs/GETTING-STARTED.md
      provides: "what a worktree-only phase looks like and what works on it"
      contains: "Worktree-only phases"
  key_links:
    - from: src/app.rs
      to: src/ui/screens/detail.rs
      via: "AgentsScanned holds each project's Phases selection by key, then replaces the views the rows are built from"
      pattern: "hold_phase_selections"
    - from: src/ui/screens/detail.rs
      to: src/agents/worktree_phases.rs
      via: "worktree_only_phases filters AgentView.worktree_phases; the Roadmap model and phase_rows both call it"
      pattern: "worktree_only_phases"
    - from: src/ui/screens/detail.rs
      to: src/agents/worktree_plans.rs
      via: "browsed_inference supplies the plans of a worktree-only row to the header, the list marker and the Waves pane"
      pattern: "browsed_inference"
---

<objective>
A phase that exists only on a linked worktree opens in the Phases tab with its waves and plans.

Purpose: in player-health, Phase 42 shows on the Roadmap, but Enter does nothing useful and the Phases tab does not list it, so its four plans cannot be reached. The scan already has the data; the Phases tab only lists what main's ROADMAP lists.

Output: one list of worktree-only phases behind both tabs, Phases rows for them, a selection that holds its phase by key, refusals where a key would act on main, and the corrected scan gate.

Decisions taken here (all [inferred], the run is unattended):

| # | Decision | Reason |
|---|----------|--------|
| 1 | The waves of a worktree-only phase are open by default, also when all are done | The spec wants the four plans listed on landing; done but unmerged work is not history. `Enter` still folds them |
| 2 | `e` refuses on a worktree-only row in the list and in a pane without plans | It queues a command that runs in main, where the phase does not exist. The Queue tab still takes any command |
| 3 | The `Verify:` line of such a phase keeps its word and drops the command | Same reason |
| 4 | When the selected phase leaves the list, the selection shows the nearest row but keeps the key, so it returns with the phase | A scan that panicked answers empty, and the next one brings the rows back |
| 5 | `ProjectState::scoped_phases`, `scoped_phase_count` and `ScopedPhase` go away | Nothing in production would call them, and their index would no longer be the Phases selection |
| 6 | Such a project now also shows `1 wt phase` in its dashboard Status cell | `summary_forms` was written to say so; only the gate kept it from getting there |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md

`src/ui/screens/detail.rs` has 45,000 lines: read ranges, never the whole file. Line numbers are from master 24fc37b7.

| Where | What |
|-------|------|
| detail.rs 1467-1535 | `row_spot` (identity of the selected row) |
| detail.rs 1877-1989 | `roadmap_activate` |
| detail.rs 1996-2110 | `selected_waves`, `focus_waves_pane`, pane keys |
| detail.rs 2185-2322 | `focus_plan_in_phases`, `waves_edit` |
| detail.rs 2900-2925 | `phase_list_empty`, `take_owner_landing` |
| detail.rs 3090-3112 | `move_row` |
| detail.rs 4026-4068, 4174-4192, 4242-4263, 4347-4367 | the Roadmap's worktree-only nodes and `ghosts_of` |
| detail.rs 4651-4747 | `share_pipeline_selection`, `list_len`, `selected_row`, `stored_row` |
| detail.rs 4945-5007 | the `adjudicate_screen!` text of this screen |
| detail.rs 6419-6528 | the `e` key |
| detail.rs 6935-7010 | `select_list_row` (mouse) |
| detail.rs 7835-8252 | the Phases tab render and the top of `render_waves_pane` |
| detail.rs 9698-9835 | `workstream_prefix`, the line of an empty workstream, `phase_list_label_with` |
| detail.rs 10044-10095 | `verification_hint_spans` |
| detail.rs 10313-10402, 10627, 10690 | `WavesModel`, `agent_view_of`, `browsed_inference`, `wave_expanded_by_default` |
| detail.rs 31055-31135, 36570-36790, 39495-39690 | tests to change or to copy from |
| app.rs 3457-3515 | `Action::AgentsScanned` |
| app.rs 5546, 8355, 8409, 9150-9310 | test helpers `obs_app`, `press`, `render_top_screen`; neighboring scan tests |
| agents/worktree_phases.rs 198, 419 | `detect`, and the test helper `core` that builds a `CoreScan` by hand |

Working rules:
- Test first: write the tests of a task, see them fail for the reason the task names, then fix.
- Run tests as `heavy cargo test --lib -- <filters>`, in the background when it compiles. The `rtk` hook filters cargo output: judge by the exit status, or use `rtk bypass <cmd>`. A filter that matches nothing also passes, so check that the new tests ran.
- Leave `cargo fmt --check` clean. The full suite and clippy are the coordinator's.
- Comments say what holds now and why, without task, phase or decision numbers. US spelling.
- Commit after each task, path-scoped (`git commit -- <paths>`, never `git add -A`), conventional message, ending with:
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_017Bewm9gggHgtwYNj4Vh96n`
- Read nothing in the player-health project; do not touch `src/oneoff/`, its worktree or batch 261227-o2k. No release, version bump, tag or push.
- The animated "Scanning worktrees" line is the sibling item 261227-qry. Do not start it here.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Enter on a worktree-only phase opens it in Phases with its plans, from the scan result to the screen</name>
  <files>src/app.rs, src/ui/screens/detail.rs, src/state_reader/mod.rs, src/state_reader/workstreams.rs</files>
  <behavior>
    In src/app.rs:
    - `enter_on_a_worktree_only_phase_lists_its_plans` is the report, end to end. A temporary main project whose ROADMAP.md lists phases 40 and 41 only. A second temporary directory holds `.planning/phases/42-the-sample-record/` with `42-01` to `42-04` PLAN.md files (frontmatter `wave: 1` to `4`, an `<objective>`) and their four SUMMARY.md files. Build a `CoreScan` by hand with that directory as a worktree on branch `sample-tracker`, run the real `worktree_phases::detect` and `worktree_plans::detect`, and send the result as `Action::AgentsScanned`. Open the detail screen on the Roadmap, go to the last phase, press Enter. The rendered Phases tab shows `Phase 42: the-sample-record`, `@sample-tracker` in the row and in the header, and all of `42-01`, `42-02`, `42-03`, `42-04`. The project's `ProjectState` equals the one from before the scan.
    - `a_worktree_phase_only_scan_gets_a_view`: a scan whose only content is one `worktree_phases` entry without plans gives the alias a view. This fails today at the gate.
    In src/ui/screens/detail.rs:
    - `enter_on_a_worktree_only_phase_opens_it` replaces `enter_on_a_worktree_only_phase_says_where_it_is`, with both its ids (the hostile one too): Enter switches to the Phases tab and the selected row's key is that phase's.
    - `both_tabs_list_the_same_worktree_only_phases`, on the sentriq workstreams fixture: a phase only a worktree has in the project and one in `v0-14-voice-assistant`, plus entries whose keys that scope's roadmap, planned or shipped phases hold. The worktree-only keys of `phase_rows` equal those of the Roadmap model, the held keys appear once, the project's row sits after the project's phases and before the first workstream, the workstream's after that workstream's phases.
    - `phase_rows_list_the_project_then_each_workstream` takes over what `scoped_phases_list_the_project_then_each_workstream` asserts.
    - `a_worktree_only_phase_browses_like_any_other`: Right focuses the pane, `j` moves, Enter on a wave header folds and unfolds it, a click on a plan row puts the cursor there, `e` on a plan gives `SuspendAndEdit` with the path inside the holder worktree.
    - `a_worktree_only_phase_is_listed_where_main_lists_none`: a project with no phases of its own shows the row instead of "No phases found", and the phase list, not the Owner block, has the cursor.
    - `an_agents_plan_on_a_worktree_only_phase_opens_it`: Enter on an Agents row attributed to plan 42-01 opens Phases on phase 42 with that plan under the cursor.
  </behavior>
  <action>
    Gate (src/app.rs): in the "nothing to show" test of `Action::AgentsScanned`, also require that the project's `worktree_phases` list is empty before the view is skipped. Extend the comment above it: a worktree-only phase is something to show on the Roadmap, the Phases tab and in the dashboard's Status cell.

    One derivation (src/ui/screens/detail.rs): replace `ghosts_of` with `worktree_only_phases(owner, view)`, which returns the `WorktreePhase` entries of one scope's `AgentView` whose `phase_key` that scope holds neither in `roadmap_entries()` nor in `shipped_phases`. Return early when the view has none, because this runs on every frame. `roadmap_model_at` calls it for the project and for each workstream and maps the entries to its `GhostNode` tuples as today (same badge, same counts); its two hand-built sets of held keys for that purpose go away. The set the shipped nodes are filtered with stays.

    Phases rows (same file): add `PhaseRow`, which carries the workstream (or none), the owning `ProjectState`, the `AgentView` of its own scope, and its source: a roadmap phase or a `WorktreePhase`. Give it `number()`, `name()` (escaped), `key()` through `scoped_phase_key`, `workstream_name()` and `worktree_only()`. Add `phase_rows(state, view)`: for each of `state.scopes()`, the scope's phases, then its `worktree_only_phases`. Add `listed_phases(ctx, alias)` for the callers that start from the context; it is empty without a project state. The rows live in the UI layer only: nothing from a worktree goes into `ProjectState` or `phase_disk_statuses`, so the driver's router and gates cannot see it. Say so in the doc comment.

    Move every reader of the old list to these rows: `row_spot`, `roadmap_activate`, `selected_waves`, `focus_plan_in_phases`, `phase_list_empty`, `share_pipeline_selection`, `list_len`, the Owner block's landing test in `render_pipeline_tab`, and `render_phases_body` with its breadcrumb and the length it records for the mouse. `agent_view_of` is replaced by the view in the row; `workstream_prefix` takes a row; `phase_list_label_with` takes the number and the name. Then remove `scoped_phases`, `scoped_phase_count` and `ScopedPhase` from the state reader together with their test, whose assertions move as listed above, and correct the doc comments that name them. `scopes()` and `scoped_phase_key` stay.

    `roadmap_activate`: a key found among the rows selects that row and opens the Phases tab, for both sources. The answer that sent the user off to merge first is now unreachable: drop it and its sentence in the doc comment, and keep the general "has no Phases entry" answer, the build-phase answer and the shipped answer.

    Drawing a worktree-only row: the label as for any phase (`P42: the-sample-record  4w`, the wave count from `browsed_inference`), then ` @ref` from `short_ref.shown()` in the cyan the Roadmap uses for unmerged phases. The mark must survive a narrow list: cut the label with `fit_cells` to the row's width minus the two marker cells and the mark. The breadcrumb of the full-width pane gets the mark too. In the right pane, read the inference of such a row through `browsed_inference`, never from main's statuses, and add one header line under the phase line: `  only on worktree @ref`. The dim line that names a workstream without phases is left out when that workstream has a worktree-only row.

    Waves pane: give `WavesModel` a field `worktree_only` with the escaped ref, set by `selected_waves` for such a row. With it set, `wave_expanded_by_default` answers true for every wave (decision 1); the fold keys flip that as usual.

    Leave the selection an index in this task; Task 2 makes it hold.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- worktree_only worktree_phase phase_rows ui::screens::detail state_reader::workstreams _scan && for t in enter_on_a_worktree_only_phase_lists_its_plans a_worktree_phase_only_scan_gets_a_view; do grep -q "fn $t(" src/app.rs || exit 1; done && for t in enter_on_a_worktree_only_phase_opens_it both_tabs_list_the_same_worktree_only_phases phase_rows_list_the_project_then_each_workstream a_worktree_only_phase_browses_like_any_other a_worktree_only_phase_is_listed_where_main_lists_none an_agents_plan_on_a_worktree_only_phase_opens_it; do grep -q "fn $t(" src/ui/screens/detail.rs || exit 1; done && ! grep -qE '^    pub fn scoped_phase' src/state_reader/mod.rs && cargo fmt --check # each new test [HEAD=0 EXPECT>=1], old list [HEAD=2 EXPECT==0]</automated>
  </verify>
  <done>With main lacking phase 42 and a worktree holding it with 4 plans and 4 summaries, Enter on the Roadmap shows Phase 42 in the Phases tab with all four plans and the `@ref` mark. Both tabs read one derivation, no caller of the old list is left, and a scan with nothing but a worktree phase keeps its view. Committed as `fix(phases): …`.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The Phases selection holds its phase while rows come and go</name>
  <files>src/ui/screens/mod.rs, src/ui/screens/detail.rs, src/app.rs</files>
  <behavior>
    In src/ui/screens/detail.rs, on the sentriq workstreams fixture:
    - `the_phase_selection_stays_on_its_phase_when_rows_come_and_go`: with `v0-13-public-beta/16` selected and a plan under the pane's cursor, a worktree-only phase of the project appears above it, then leaves. Both times the selected row's key, `Screen::spot`, the drawn highlight and the pane's cursor are the same. After the row appeared, `j` moves to the phase right below the selected one, and a click selects the row that is drawn there.
    - `a_vanished_worktree_only_selection_stays_in_bounds_and_comes_back`: the selected worktree-only phase leaves. Render, `j`, `k`, Enter and `e` work on a row that exists, also when the list became empty. If no key moved the selection meanwhile, the phase is selected again once it is back.
    - `a_merged_worktree_phase_stays_selected`: main's roadmap now lists the selected phase while the view still holds it. It is listed once and is still selected.
    In src/app.rs:
    - `a_scan_that_adds_a_row_keeps_an_untouched_selection`: a project with no phases of its own and one workstream, Phases tab open, no key pressed yet. A scan adds a worktree-only phase of the project as the first row. The selected phase is still the workstream's first one.
  </behavior>
  <action>
    Selection by identity, as `waves_cursor` and `roadmap_cursor` already do it: add `pipeline_key: Option<String>` to `ProjectViewCache` (src/ui/screens/mod.rs), the scoped key of the selected phase. Rewrite the doc of `pipeline_selected`: the row the phase was on when it was selected, used while no key is stored or its phase is not in the list.

    In src/ui/screens/detail.rs, one reader and one writer:
    - `selected_row` for the Phases tab finds the row whose key is `pipeline_key`; without a match it takes `pipeline_selected`, clamped to the last row. Everything that asks for the selected phase goes through it: the render, `row_spot`, `selected_waves` and the keys.
    - `select_phase(ctx, alias, row)` stores the row and its key, clears `waves_cursor` and points the Roadmap cursor at the same key. It takes over `share_pipeline_selection`. Use it in `move_row`, in the mouse's `select_list_row`, in `focus_plan_in_phases` and in `roadmap_activate`. `stored_row` no longer hands out the Phases row, so nothing can set the index alone.

    Add `pub(crate) hold_phase_selections(ctx)`: for every project with a view cache and no stored key, store the key of the row that is selected now. Call it in `Action::AgentsScanned` right before the views are replaced, so that a default selection is held too.

    Tests that write `pipeline_selected` after a key was pressed (the Phases rows of `the_four_navigation_keys_on_every_tab` and of `after_a_list_shrank_every_key_acts_on_the_highlighted_row`) must clear `pipeline_key` in the same place; change nothing they assert. Check with grep that no other test or production code assigns the index alone after a key press.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- phase_selection worktree_only a_merged_worktree_phase ui::screens::detail _scan && for t in the_phase_selection_stays_on_its_phase_when_rows_come_and_go a_vanished_worktree_only_selection_stays_in_bounds_and_comes_back a_merged_worktree_phase_stays_selected; do grep -q "fn $t(" src/ui/screens/detail.rs || exit 1; done && grep -q 'fn a_scan_that_adds_a_row_keeps_an_untouched_selection(' src/app.rs && grep -q 'hold_phase_selections(' src/app.rs && cargo fmt --check # each new test [HEAD=0 EXPECT>=1], the call [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>A scan that adds, removes or replaces worktree-only rows never moves the selection to another phase, never leaves it outside the list, and never moves the pane's cursor. One function writes the selection. Committed as `fix(phases): …`.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Without plans it says where it is, and no key or hint acts on main</name>
  <files>src/ui/screens/detail.rs, docs/GETTING-STARTED.md</files>
  <behavior>
    - `a_worktree_only_phase_without_plans_says_where_it_is`: for a phase with only a CONTEXT.md on its worktree, the Phases tab at 140 columns shows `only on worktree @ref`, the stage word `context` and `No plans yet`, and no `/gsd-` text and no "No disk data". At 80 columns the `@ref` is still in the list row. Enter focuses the pane, the cursor keys do nothing there, Esc goes back.
    - `a_worktree_only_phase_with_gaps_names_no_command`: its verification report says gaps_found. The `Verify:` line shows `gaps_found`, and no `/gsd-` text is on the screen. The same report on a phase main lists still names the command.
    - `enqueue_is_refused_on_a_worktree_only_phase`: `e` on the list row, with and without plans, and `e` in the pane of the phase without plans give `SetStatusMessage` naming the phase and its `@ref`; nothing is pushed and the input buffer is untouched. On a phase main lists, `e` still opens the enqueue screen.
    - `hostile_worktree_only_text_reaches_no_cell_unescaped`: a phase id, slug and ref with ESC and U+202E in them, with and without plans, on the Roadmap and the Phases tab at 60, 100 and 160 columns, and the refusal text: neither character comes through.
  </behavior>
  <action>
    `selected_waves`: for a worktree-only row without an inference, build the model from an empty `DiskInference`, so the pane exists, has no rows, and carries `worktree_only`. A phase main lists without an inference still gives none.

    `render_phases_body`: a worktree-only row without an inference draws the phase line, the workstream line if any, and `  only on worktree @ref · <stage>` with `WorktreeStage::label()`, then the Waves pane. It has no ladder and no stage block, since nothing was read that they could show. The "No disk data" answer stays for phases main lists.

    `render_waves_pane`, no plans: with `worktree_only` set, say `No plans yet: this phase is only on worktree @ref`, wrapped so that a narrow pane does not cut it, and name no command. Without it, the hint with the plan command stays as it is.

    `Verify:` line: for a worktree-only row keep the label and the status word and leave out the remedy, because each remedy runs in main.

    The `e` key: after the Archive and Docs arms and before everything that queues, on the Phases tab with a worktree-only row selected, answer `Phase 42 is only on worktree @ref: merge it before you queue a command for it` and open nothing. The id and the ref go through `shown()`. This also catches the pane without rows, whose `e` falls through to this arm. `e` on a plan row keeps opening the holder's file, and `e` on a wave header keeps its own answer. No other key of the Phases tab queues or starts a command for the selected phase: the Owner block's keys act on its own rows, and `Tab` goes to the project's session. Confirm that with a look through the arms of `handle_key` and state the result in the summary.

    Texts that describe this: in the `adjudicate_screen!` text of this file, add to the Phases part that it draws the slug and the branch or folder name of a phase that only a worktree holds. In docs/GETTING-STARTED.md, add a bullet `**Worktree-only phases.**` before "Worktree-only plans": a phase that main's roadmap does not list but a linked worktree holds is on the Roadmap and the Phases tab with an `@<ref>` mark, opens like any other phase with its plans from the worktree, and `e` on it does not queue a command until it is merged. In the paragraph on the four phase shapes, say that a worktree-only phase without plans names its worktree instead of a command. The help screen's rows stay true; change them only if you find one that does not.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- worktree_only enqueue_is_refused ui::screens::detail render_escape_guard screens::help && for t in a_worktree_only_phase_without_plans_says_where_it_is a_worktree_only_phase_with_gaps_names_no_command enqueue_is_refused_on_a_worktree_only_phase hostile_worktree_only_text_reaches_no_cell_unescaped; do grep -q "fn $t(" src/ui/screens/detail.rs || exit 1; done && grep -q 'Worktree-only phases' docs/GETTING-STARTED.md && cargo fmt --check # each new test [HEAD=0 EXPECT>=1], docs bullet [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>A worktree-only phase without plans opens and says plainly where it is. Nothing on the Phases tab offers or queues a command that would run against main for such a phase. Hostile names reach the screen only escaped. The guide describes it. Committed as `fix(phases): …`.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| linked worktree → terminal | Directory names, slugs and branch names of a cloned repository are drawn on the screen |
| linked worktree → commands on main | Unmerged content must not decide what the driver, the queue or a hint does in main |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-qrx-01 | Tampering | Phases rows, header, pane text, refusal text | medium | mitigate | Id, slug and ref go through `shown()` / `Untrusted::shown()`; `hostile_worktree_only_text_reaches_no_cell_unescaped` (Task 3) |
| T-qrx-02 | Elevation of Privilege | `phase_rows` | medium | mitigate | The rows are built in the UI layer from `AgentView`; nothing enters `ProjectState` or `phase_disk_statuses`. The end-to-end test compares the state before and after (Task 1) |
| T-qrx-03 | Tampering | `e` on the Phases tab, command hints | medium | mitigate | `e` refuses, and the hints leave out the command for a worktree-only phase (Task 3) |
| T-qrx-04 | Tampering | `e` on a plan row | low | accept | Unchanged path: `waves_edit` opens an existing file only when its parent is the scanned phase directory of the holder |
| T-qrx-05 | Denial of Service | selection index after rows leave | low | mitigate | `selected_row` resolves by key and clamps; tests with a vanished selection and an empty list (Task 2) |
| T-qrx-SC | Tampering | cargo installs | low | accept | No dependency is added |
</threat_model>

<verification>
- The three tasks' commands pass, and each new test was seen failing before its fix.
- `enter_on_a_worktree_only_phase_lists_its_plans` covers the user's report from the scan result to the drawn screen.
- `git status` shows only the files of `files_modified` plus this item's planning files.
- The coordinator runs fmt, clippy and the full suite at the end of the batch.
</verification>

<success_criteria>
- Enter on Phase 42 in the Roadmap opens it in Phases with its four plans, and the Phases tab lists it on its own.
- Selection, folds, clicks and `e` behave there as they do for worktree plans of a phase main lists.
- No part of the Phases tab offers to run or queue a command in main for a phase main does not have.
</success_criteria>

<output>
Create `.planning/quick/261227-qrx-bug-a-phase-that-exists-only-on-a-linked-worktree-not-in-mai/261227-qrx-SUMMARY.md` when done. List the inferred decisions and any deviation from them.
</output>
