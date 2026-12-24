---
quick_id: 261223-oaf
mode: quick-batch
phase: quick-261223-oaf
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/watcher.rs
  - src/action.rs
  - src/app.rs
  - src/event.rs
  - src/main.rs
  - src/tui.rs
  - src/text.rs
  - src/registry.rs
  - src/agents/mod.rs
  - src/agents/fixers.rs
  - src/agents/unmerged.rs
  - src/agents/waves.rs
  - src/agents/workstream_scope.rs
  - src/agents/worktrees.rs
  - src/agents/worktree_phases.rs
  - src/agents/worktree_plans.rs
  - src/state_reader/phase_identity.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/normal.rs
  - tests/terminal_loss.rs
  - tests/agents_fixers.rs
  - tests/agents_unmerged.rs
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [QUICK-261223-oaf]
must_haves:
  truths:
    - "F1: a project whose folder cannot be watched is checked every 10 seconds, so its changes still show; the user is told once, and the watch is taken up again when it becomes possible"
    - "F3: SIGTERM ends the TUI as a quit does: the screen and the mouse mode are restored, pending writes finish, exit code 0"
    - "F4, F9: a nested inserted phase (23.1.2, 15.2.1) is attributed to its own phase by every tier and by the fixer estimate"
    - "F10: in a milestone-prefixed project 03-01-01 and 03-01-02 are two plans of phase 3-01 everywhere an agent, a summary or a pane row is joined to a plan"
    - "F5, F16: the fixer estimate reads the review of the scope the run works in, or shows no count when the scope is unclear; a workstream named at the end of a sentence is recognized"
    - "F6, F7: a summary of an older milestone with the same phase number does not hide unmerged work, and a quick task that main has archived is not reported as unmerged"
    - "F8: a project in a subdirectory of its repository shows its own unmerged work, worktree-only phases and worktree plans, and nothing of the project at the repository root"
    - "F15: a project whose agents are all stalled is yellow, also with a suffix behind the count"
    - "F2, F11, F12, F14: module docs name code that exists and stand on the item they describe; the census test reads the module it is about"
  artifacts:
    - path: src/watcher.rs
      provides: "The worker's list of directories it checks by hand, with their retry"
      contains: "unwatched"
    - path: src/event.rs
      provides: "The SIGTERM listener beside the SIGHUP one"
      contains: "SignalKind::terminate"
    - path: src/state_reader/phase_identity.rs
      provides: "The milestone-prefixed convention as a question the identity answers"
      contains: "fn is_milestone_prefixed"
    - path: src/agents/worktrees.rs
      provides: "CoreScan::project_rel, the project's folder inside its checkout"
      contains: "project_rel"
    - path: src/agents/unmerged.rs
      provides: "Done keys that know the milestone of a directory and the quick archive"
      contains: "-quick"
  key_links:
    - from: src/watcher.rs
      to: src/app.rs
      via: "Action::WatchFailed, sent once per directory and shown on the status line"
      pattern: "WatchFailed"
    - from: src/main.rs
      to: src/event.rs
      via: "the listener is started next to the SIGHUP one"
      pattern: "spawn_terminate_listener"
    - from: src/agents/mod.rs
      to: src/agents/fixers.rs
      via: "estimate gets the workstream names and the scopes' identities of the scan"
      pattern: "fixers::estimate"
    - from: src/ui/screens/detail.rs
      to: src/agents/waves.rs
      via: "the Phases tab joins agents and plans through the view's plan_ref"
      pattern: "plan_ref"
    - from: src/agents/unmerged.rs
      to: src/agents/worktrees.rs
      via: "every detector joins project_rel between a checkout and its planning folder"
      pattern: "project_rel"
---

<objective>
Fix the 16 verified review findings on the file watcher, the signals, the agents scan and the shared
text module, each at its root cause.

Purpose: the dashboard must keep showing what is true when the system cannot watch a folder, when a
project uses nested, milestone-prefixed or archived phases, and when it lives in a subdirectory.
Output: the fixes with their tests, and docs/ARCHITECTURE.md in line with them.

**The findings and where they are handled**

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | A project whose watch fails never refreshes again, and only the log says so | 1 |
| F3 | Minor | SIGTERM ends the TUI without restoring the terminal | 1 |
| F9 | Minor | Plan attribution allows only one decimal in a phase number | 2 |
| F10 | Minor | Milestone-prefixed plans of one phase collapse into one | 2 |
| F4 | Minor | The fixer estimate allows only one decimal in a phase number | 2 |
| F13 | Nit | The fixer estimate does not know the finding kind BL | 2 |
| F5 | Minor | The fixer estimate reads the project's review for a workstream's run | 2 |
| F16 | Nit | A workstream name at the end of a sentence is not recognized | 2 |
| F6 | Minor | An archived bracket phase hides unmerged work of the active milestone | 3 |
| F7 | Minor | An archived quick task is reported as unmerged | 3 |
| F8 | Minor | A project in a repository subdirectory gets the root project's worktree findings | 3 |
| F15 | Nit | The stalled color is lost when a suffix follows | 3 |
| F14 | Nit | The scan's doc describes a panic hook that is not the one in use | 3 |
| F2 | Minor | The docs of text.rs and registry.rs name code that no longer exists | 3 |
| F11 | Nit | Two doc blocks in text.rs stand on the wrong item | 3 |
| F12 | Nit | A census test in text.rs scans nothing | 3 |

All 16 were checked against f3e36f3e during planning and still apply.

**Planning results that go beyond the review**
- F1: notify walks the tree and stops at the first directory it cannot watch, so a failed watch leaves
  the directories before it watched. Dropping such a project must therefore unwatch it too.
- F10: the same collapse is in three joins of the Phases tab in detail.rs. They are part of the fix;
  without them the corrected agent rows would no longer find their plans.
- F8: a project can itself be a linked worktree inside the main checkout. Its path inside a checkout
  must be taken from the deepest listed worktree that contains it, or that case breaks.
- F5: the root and a workstream can both have the phase. Then only a name in the run's own texts
  decides. Without one the estimate shows the number of fixers and the phase, and no count.

**Neighboring items of this batch.** They touch some of the same files; keep edits there small.
- 261223-oac: changes the parameters of the scan's git readers in worktrees.rs, unmerged.rs, fixers.rs
  and mod.rs, and adds to action.rs, app.rs, phase_identity.rs and detail.rs. Keep whatever it did to
  the git calls; this plan changes which folders and phases are looked at, not how git is called.
- 261223-oae: main.rs, input.rs and main_loop.rs. This plan adds one call in main.rs and leaves the
  other two alone.
- 261223-oak: disk_status.rs, which this plan does not change.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md

Anchors at f3e36f3e. If an earlier item of the batch moved the code, find it by name.

- watcher.rs: `MISSING_CHECK` 21, `Backend` 47, `Worker` 63-172 (`run` 77, `start` 137, `report` 161),
  `just_now` 186, `changed_since` 210, `FileWatcher::new` 358, `FileWatcher::start` 390, doc of `watch`
  410. Tests: `FakeBackend` 768, `Rig` 791, `next` 846 (panics on any action but `FileChanged`).
- action.rs: the enum and `name()` (512-600). app.rs: the `Action::FileChanged` arm 3055, `handle_key`
  4122 (Ctrl+C quits in every mode). startup.rs 149 has the message for a watcher that cannot start at
  all; it stays.
- event.rs: `spawn_hang_up_listener` 45. main.rs: its call 559. tui.rs: `stop_creations_when_interrupted`
  135-175. tests/terminal_loss.rs with `common::pty::Setup`.
- waves.rs: regexes 119-160, `reads_identity` 165, `from_id` 175, `plan_ref_of_stem` 222,
  `plan_matches_stem` 240, `unqualified_plan_index` 269, `derive_scope` 662, `plan_state` 868,
  `unmerged_plan` 911, `unmerged_in_phase` 921, `summary_forms` 988, attribution tests from 1217.
- fixers.rs: regexes 76-105, `finding_ids` 114, `fixer_phase` 140, `estimate` 268-385.
- workstream_scope.rs: `scope_planning` 42, `ScopeIdentities` 50-80, `names_token` 105, `resolve_with` 150.
- agents/mod.rs: `workstream_names` and `scopes` in `scan_project_with_probe`, worktree planning paths
  506 and 529, the `fixers::estimate` call 610, doc of `scan_projects_guarded` 629-648.
- unmerged.rs: `summary_plan_with` 106, `quick_id` 115, `phase_keys` 135, `main_done_keys_with` 154,
  `detect_in` 274, test `main_and_worktree_key_sets_read_names_only`.
- worktrees.rs: `CoreScan` 92, `scan_worktrees` 428. worktree_phases.rs: `split_dir_marked` 106,
  `detect_in` 190, test helper `core` 348. worktree_plans.rs: `detect_in` 144, test helper `core` 271.
- phase_identity.rs (in state_reader): `IdentityConfig` 81, `IdentityContext` 135, `split_canonical` 510,
  `is_bracket` 780, `plan_scope` 1371.
- detail.rs: `focus_agent_of_plan` 2028, `focus_plan_in_phases` around 2128, `agent_view_of` 10876,
  `waves_model` with the manifest match at 11041, jump tests around 42335-42388.
- normal.rs: `agent_summary_line` 538. Test `the_stalled_form_replaces_the_status_cell` 4401.
- text.rs: module docs 14-77, `continues_onto_the_next_line` 1315 with its docs from 1255,
  `bare_char_literal_atoms` 1325, `collect_rs` 1364, docs from 1579 above `ATOM_DOT` 1595,
  `the_alphabet_needle_survives_a_reorder_and_a_respacing` 1602, `interpreter_sites_in` 1860, the vacuous
  test 2234. registry.rs: docs 13 and 20.
- docs/ARCHITECTURE.md: the watcher's events 119-122, `FileWatcher` 194-201, "Losing the Terminal" 278-284.

**Names in the text.rs and registry.rs docs that do not exist** (F2): `driver::payload::NonBlank`,
`app::goal_or_none`, `ui::screens::driver::goal_lines`, and the test detector
`visibly_empty_numbered_entry`.

**Who uses the three functions today**
- `carries_visible_content`: `Alias::new` in registry.rs, `journal::is_plain_path_component`, two places
  in ui/screens/driver_run.rs.
- `carries_invisible_formatting`: `Alias::new`, journal/mod.rs, state_reader/phase_identity.rs, and
  backlog, todos, prompt, merge, report and inbox in src/oneoff.
- `is_invisible_formatting_char`: ui/screens/owner_settle.rs.

**Rules the code must keep.** Code under src/agents writes nothing, starts no process and reads no
process table, in tests too (tests/agents_scan.rs); tests that need git belong in tests/agents_*.rs. No
file access on the UI thread (tests/ui_thread_blocking_guard.rs). Text from outside is escaped before it
is shown. Tests use temp folders only.

**Working notes.** Run cargo as `heavy cargo ...` with a 10-minute limit; a timeout is not a pass. A hook
shortens command output, so use `rtk bypass <command>` where a check depends on the raw text, and see
that the number of tests run is not zero. One commit per finding, or per tightly coupled pair, path
scoped, in conventional form.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: A project that cannot be watched still refreshes, and SIGTERM quits cleanly (F1, F3)</name>
  <files>src/watcher.rs, src/action.rs, src/app.rs, src/event.rs, src/main.rs, src/tui.rs, tests/terminal_loss.rs, docs/ARCHITECTURE.md</files>
  <behavior>
    Write the F1 tests first and see them fail.
    - Worker, with a backend that refuses one directory: a file changed there after the watch request is reported as `FileChanged`, although nothing watches it. Fails today, nothing is ever sent.
    - The same directory without a change is not reported, however often it is checked.
    - When the backend accepts it later, it counts as watched, is not checked by hand any more, and a change made before that moment is reported once.
    - `unwatch` ends the checks and also reaches the backend, because a failed watch can leave parts watched.
    - A refused directory that is deleted is reported, and is watched or checked again when it is back.
    - `WatchFailed` is sent once per directory, not at each retry.
    - App: `WatchFailed` for a registered project sets a status line that names the alias and says that the project is only checked every 10 seconds; a control character in the error text is shown escaped; an unknown path changes nothing.
    - Real binary (F3): SIGTERM leaves the alternate screen, switches mouse reporting off, ends with exit code 0 and logs no lost terminal. Fails today, the signal kills the process.
  </behavior>
  <action>
F1, watcher.rs. Give `Worker` a map `unwatched` from directory to the time until which its changes are reported, next to `watched`, and a poll interval with the time of the next poll. The interval is a new constant of 10 seconds beside `MISSING_CHECK` and is passed into `FileWatcher::start` as `check_every` is, so tests can shorten it. While `missing` or `unwatched` holds anything, the worker waits with a time limit, the shorter of the two that apply; requests that keep arriving must not postpone a poll that is due. With both empty it blocks as today.

Change what `start` answers: true when the directory exists, whether watched or checked by hand, false when it is missing. A refused directory that exists goes into `unwatched` with the given time and leaves `missing`. Success removes it from `unwatched`. Only when it first enters `unwatched`, log the warning and send the new action. Replace the comment that says a retry would not help.

Follow that through each request. Watch: do nothing for a directory in either map; otherwise start it and report it when it exists and changed since the request. Unwatch: remove it from all three collections and unwatch it in the backend also when it was only in `unwatched`; ignore the backend's error there. Gone, and a missing directory that appears: report when start says it exists. Rescan: as today for `watched`. Poll: for each unwatched directory take the current time first, then start it again, and report it when it is gone or changed since the old time. The new time replaces the old one, so nothing is reported twice and nothing in between is lost.

Add `Action::WatchFailed` with the project path and the error text, with its entry in `name()`. In app.rs handle it beside `FileChanged`: find the alias by path, ignore an unknown one, set the status message with alias and error passed through `render_for_terminal`, request a redraw. No file access. Let the `next` helper of the watcher tests accept the new action where a test expects it.

F3, event.rs. Add `spawn_terminate_listener` for unix beside the SIGHUP one, built the same way, and start it in main.rs right after it. On the signal it sends the Ctrl+C key through the input channel, stamped with the current time. That key quits in every mode and is never dropped as stale, so the loop ends the normal way: terminal restored, pending writes finished, exit code 0. Do not report a lost terminal and do not start the exit limit; the terminal is alive. State in the doc comment that a signal during an open editor takes effect when the editor closes, and that a second signal while the app finishes its writes ends it at once through `stop_creations_when_interrupted`. Check that this function still does that, and bring its doc and the tui.rs header in line. Do not change input.rs or main_loop.rs.

docs/ARCHITECTURE.md: in the `FileWatcher` paragraph say what happens to a folder that cannot be watched; beside "Losing the Terminal" say in two sentences what SIGTERM does.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- watcher:: watch_failed</automated>
    <automated>heavy cargo test --test terminal_loss --test quit --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard</automated>
    <automated>grep -c 'SignalKind::terminate' src/event.rs # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>All tests above pass and the first worker test and the SIGTERM test were seen failing. A refused folder is checked every 10 seconds, reported when it changed and watched again when possible. The app test's name contains `watch_failed`, so the first command runs it.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Agents and fixers are joined to the right phase, plan and workstream (F9, F10, F4, F13, F5, F16)</name>
  <files>src/agents/waves.rs, src/agents/fixers.rs, src/agents/workstream_scope.rs, src/agents/mod.rs, src/state_reader/phase_identity.rs, src/ui/screens/detail.rs, tests/agents_fixers.rs</files>
  <behavior>
    - F9: each attribution tier finds plan 1 of phase 15.2.1: "Execute plan 01 of phase 15.2.1", "plan 15.2.1-01", an agent branch, the ledger, and a commit `feat(15.2.1-01): ...`. A trailing dot, an empty part and a slug are still refused.
    - F10, milestone-prefixed project: with `03-01-01` done in main and `03-01-02` done in a worktree, the second is listed as unmerged, `unmerged_in_phase("3-01")` counts it, and `plan_state` and `unmerged_plan` answer for `03-01-02-slug` and not for `03-01-01-slug`.
    - F10: "Execute plan 02 of phase 03-01" and the commit scope `03-01-02` attribute to plan 2 of phase 3-01. A phase without a prefix in such a project (`05-02`) reads as before.
    - F10, Phases tab: Enter on the row of `03-01-02` selects the agent on that plan and not the one on `03-01-01`; Enter on that agent's line selects that plan's row; a waves manifest with both ids gives two different rows.
    - Numeric, custom and bracket projects: every existing test of these joins passes unchanged.
    - F4: `fix(23.1.2): CR-01 ...` counts for phase 23.1.2 and not for 23.1; "phase 23.1.2" in a description names it.
    - F13: BL-01 counts in a commit subject and in a REVIEW.md heading, with and without padding.
    - F5, real repository: a phase that only a workstream has reads that workstream's review. A phase in the root and in one workstream reads the workstream's when the fixer's description or branch names it, and otherwise gives fixers and phase without a count. A project without workstreams is unchanged.
    - F16: "in workstream v0-13-public-beta." names that workstream; a longer name that starts the same does not.
  </behavior>
  <action>
F9: in waves.rs let `plan_id_re`, `plan_dashed_re` and `commit_scope_re` accept any number of decimal parts, as `PhaseNum` and the regexes in worktrees.rs do. Correct the module header, the regex docs and the doc of `from_id`, which speak of one optional decimal.

F10: add `is_milestone_prefixed` to `IdentityContext` beside `is_bracket` and let `reads_identity` be true for it, so scopes, stems and descriptions go through `plan_scope`. Confirm with the test that `plan_scope` reads `03-01-02` as phase 3-01, plan 2, and an unprefixed `05-02` as today; if it does not, correct it there. Lookups must use the same identity: give `AgentView` an `identity` field, set in `derive_scope` from the state it is derived from (this needs `Eq` on `IdentityContext`), and a method `plan_ref` that reads a stem with it. For a milestone-prefixed view, `plan_state` and `unmerged_plan` compare these refs and do not fall back to the bare index, which is what merges the plans. For all other views the present comparisons stay as they are.

In detail.rs replace the three joins that use the bare index. `focus_agent_of_plan` reads the stem with the view of the given workstream, or the project's when there is none. `focus_plan_in_phases` reads the pane's plan ids with the identity of the state that owns the phase. The manifest match in `waves_model` compares refs read with the scope's identity. Keep the present behavior for ids that no ref can be read from. Leave `plan_index` and the summary pairing in disk_status.rs alone. Correct the doc comments that count a milestone-prefixed project among those read as numeric.

F4 and F13: in fixers.rs let `fix_subject_re` and `description_phase_re` accept any number of decimal parts, and add BL to `finding_id_re` and `finding_heading_re`. Bring the docs that list the kinds in line. The comment in `estimate` that says a milestone-prefixed project resolves there is wrong, because the fixer regexes read only the number before the dash; correct it and leave that convention out, as the review does.

F5: pass the workstream names and the `ScopeIdentities` that the scan already holds into `estimate`, and drop its own identity load. The candidates are the project and every workstream in which `find_phase_dir_with` finds a directory for the phase under that scope's identity. One candidate: read the review there. Several: read it in the one workstream whose name stands in a description or branch of this run's fixers, matched as in `resolve_with`; share a small helper in workstream_scope.rs instead of a second matcher. Otherwise return the fixers and the phase without a count. Extend the numbered rules in the doc of `estimate`. `FixerEstimate` gets no new field. Update the direct calls in tests/agents_fixers.rs.

F16: `names_token` also accepts a token that equals the name once trailing dots are removed. Compare the unchanged token first, so a name that ends in a dot still matches.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- agents:: state_reader::phase_identity:: ui::screens::detail::</automated>
    <automated>heavy cargo test --test agents_fixers --test agents_waves --test agents_workstreams --test agents_unmerged --test agents_worktree_plans --test agents_scan</automated>
    <automated>grep -c 'CR|BL|WR|IN' src/agents/fixers.rs # [HEAD=0 EXPECT>=2 @f3e36f3e]</automated>
  </verify>
  <done>Every case above has a test, and the numeric, custom and bracket tests that existed before pass without edits to what they expect. The commands ran more than zero tests each.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Unmerged work is right for archives and subdirectories, and the docs match the code (F6, F7, F8, F15, F14, F2, F11, F12)</name>
  <files>src/agents/unmerged.rs, src/agents/worktrees.rs, src/agents/worktree_phases.rs, src/agents/worktree_plans.rs, src/agents/mod.rs, src/agents/waves.rs, src/ui/screens/normal.rs, src/text.rs, src/registry.rs, tests/agents_unmerged.rs</files>
  <behavior>
    - F6, bracket project with milestone 02 active: main's `milestones/v1.0-phases/GSD.01-05-old/05-01-SUMMARY.md` does not hide a worktree's `phases/GSD.02-05-real-work/05-01-SUMMARY.md`. A worktree that still has the old directory under `phases/` does not report it once main has archived it. A plan archived for the active milestone still counts as done.
    - F7: a quick task under main's `milestones/v1.0-quick/<id>-slug/` with a summary is not reported for a worktree that still has it under `quick/`; without a summary there it is reported.
    - F8, real repository with a project at its root and one in `app/`, and a linked worktree in which both have finished work, a phase of their own and plans of their own: a scan of `app` finds exactly the items of `app`, a scan of the root exactly those of the root. The agent row of `app` sees the summary in the worktree's `app` folder.
    - F8: a project that is itself a linked worktree below the main checkout gives the same result as before; so does a project at the root.
    - F15: two stalled agents and one worktree-only phase in a wide cell are yellow; a form with a running agent stays cyan.
    - F12: the census test fails when its file cannot be read or is empty.
  </behavior>
  <action>
F6: in `phase_keys` of unmerged.rs, for a bracket identity, read the directory's id with `split_dir_marked`. When it is a qualified key, build the ref from that key and the plan number of the file's stem, whether the stem carries the qualifier or not, provided that the stem's phase is the directory's. Otherwise, and for every other identity, keep the present way. The exclusions of FIX and GAPCLOSURE summaries stay in front of both ways.

F7: `main_done_keys_with` also reads the directories of `milestones` whose names end in `-quick`, which is where gsd-core archives quick tasks. Use one helper for these and for `quick`. Name the archive in the function's doc and in the module's list of rules.

F8: add `project_rel` to `CoreScan`: the project's path inside its checkout, empty when it is the checkout. `scan_worktrees` computes it once from the canonical registered path and the deepest listed worktree, main or linked, that contains it; empty when none does, and empty in the early return without git. Join it between the checkout and the planning folder everywhere a detector builds a path: main and worktree side of `detect_in` in unmerged.rs, worktree_phases.rs and worktree_plans.rs, and the two worktree paths in agents/mod.rs. A small method on `CoreScan` that builds the path keeps the five places alike. The project's own planning path in mod.rs is already right. Paths in the results stay the worktrees' roots, because rows are matched by them.

F15: in normal.rs `agent_summary_line` asks whether the form contains the word, not whether it ends with it. Correct the comment in waves.rs near `summary_forms` that relies on the old rule, and the doc of `agent_summary_line` where it speaks of the all-stalled form only.

F14: rewrite the paragraph about the panic hook in the doc of `scan_projects_guarded`. The TUI installs its own hook in tui.rs, which only logs a panic outside the UI thread and leaves the terminal alone. Keep the advice that adapters report failure as data.

F2: rewrite the module docs of text.rs so that they name the present users listed in the context above, drop the history of the names that are gone and the section about the test-side detector, and keep one sentence: the tests compare against `unicode-properties`, which is independent of the `icu_properties` tables the code uses. In registry.rs remove the two references to the type that no longer exists (docs at 13 and 20). No code change in registry.rs.

F11: move the doc block about bare single-character atoms onto `bare_char_literal_atoms`, and the block about the normal form of the census onto the reorder and respacing test. The block about unfinished lines stays where it is.

F12: let the census test read src/text.rs itself, assert that it has lines, and pass them to `interpreter_sites_in`. Keep the half of the test that checks the names. See it fail once with a wrong path.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- agents:: ui::screens::normal:: text:: registry::</automated>
    <automated>heavy cargo test --test agents_unmerged --test agents_worktree_plans --test agents_workstreams --test agents_scan --test agents_waves --test agents_fixers</automated>
    <automated>grep -c 'project_rel' src/agents/worktrees.rs # [HEAD=0 EXPECT>=2 @f3e36f3e]</automated>
    <automated>test "$(cat src/text.rs src/registry.rs | grep -c 'driver::payload\|goal_or_none\|visibly_empty_numbered_entry\|screens::driver::goal_lines')" = 0 # comments count here, the docs are the target [HEAD=9 EXPECT==0 @f3e36f3e]</automated>
    <automated>cargo fmt --check && heavy cargo clippy --all-targets -- -D warnings</automated>
  </verify>
  <done>Every case above has a test. The docs name only code that exists. Formatting and clippy are clean over all three tasks.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files → scan | Directory and file names under a planning folder come from agents and other people |
| agent text → attribution | Descriptions, branches and commit subjects are chosen by agents |
| system errors → terminal | The text of a failed watch contains a path and is shown on the status line |
| other processes → app | Any process of the same user can send the app a signal |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261223-oaf-01 | Denial of service | `Worker` poll in watcher.rs | medium | mitigate | Task 1: a poll at most every 10 seconds, on the watcher's own thread, only for folders the system refused |
| T-261223-oaf-02 | Spoofing | `Action::WatchFailed` on the status line | low | mitigate | Task 1: alias and error go through `render_for_terminal`, with a test |
| T-261223-oaf-03 | Spoofing | workstream named in agent text | low | mitigate | Task 2: a name only chooses among workstreams that have the phase; it never builds a path |
| T-261223-oaf-04 | Tampering | widened phase regexes | low | mitigate | Task 2: anchored, digits and dots only, and the result still passes `PhaseNum` before it is a key |
| T-261223-oaf-05 | Information disclosure | `CoreScan::project_rel` | medium | mitigate | Task 3: relative by construction (prefix removed from canonical paths), empty when no listed worktree contains the project |
| T-261223-oaf-06 | Repudiation | unmerged work hidden by another milestone | medium | mitigate | Task 3: the key carries the directory's milestone |
| T-261223-oaf-07 | Denial of service | SIGTERM from the same user | low | accept | The signal ended the app before too; now it ends in order |

No package is installed.
</threat_model>

<verification>
- The verify commands of the three tasks. One that timed out is not a pass; run it again.
- `git status` is clean, and only the files in the frontmatter changed.
- The full suite is the coordinator's.
</verification>

<success_criteria>
- Each finding is fixed, or skipped in the summary with the reason why it no longer applies.
- The summary quotes the failure of each test that was seen failing first, at least F1, F3, F5, F6, F8 and F10.
- The summary lists the changes to the public library interface for the next release: the parameters of `fixers::estimate`, the new fields of `CoreScan` and `AgentView`, the new `Action` variant.
- docs/ARCHITECTURE.md describes the check of unwatched folders and the clean end on SIGTERM.
</success_criteria>

<output>
Create `.planning/quick/261223-oaf-fix-the-16-verified-review-findings-in-src-review-findings-s/261223-oaf-SUMMARY.md` when done
</output>
