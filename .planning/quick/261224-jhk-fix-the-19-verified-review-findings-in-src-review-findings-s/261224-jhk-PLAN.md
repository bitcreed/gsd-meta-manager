---
quick_id: 261224-jhk
mode: quick-batch
phase: quick-261224-jhk
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/agents/adapters/claude.rs
  - src/agents/mod.rs
  - src/agents/unmerged.rs
  - src/agents/worktree_phases.rs
  - src/agents/worktree_plans.rs
  - src/agents/worktrees.rs
  - src/driver/direction.rs
  - src/driver/liveness.rs
  - src/driver/lock.rs
  - src/driver/mod.rs
  - src/driver/rate_limit.rs
  - src/driver/router.rs
  - src/driver/steer.rs
  - src/driver_templates/assets/LOG.md
  - src/driver_templates/lint.rs
  - src/driverctl/counters.rs
  - src/driverctl/scan.rs
  - src/driverctl/store.rs
  - src/launcher/host.rs
  - src/state_reader/driver_frontmatter.rs
  - src/state_reader/phase_identity.rs
  - src/text.rs
  - src/ui/screens/driver.rs
  - tests/agents_scan.rs
  - tests/driver_router_conformance.rs
  - tests/driverctl_store.rs
  - tests/spawn_seam_guard.rs
  - docs/ARCHITECTURE.md
  - docs/DEVELOPMENT.md
files_deleted:
  - src/driver/liveness.rs
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F15, F16, F17, F18, F19]   # item-local names, no ROADMAP linkage; F14 is fixed by 261223-oak

must_haves:
  truths:
    - "F8: a dependency that is ticked in the current milestone but not verified holds its dependents back, and a phase of a shipped milestone satisfies them, both as gsd-core's own router answers."
    - "F9, F17, F18: `driver check` reports a doubled item key, a control line it would otherwise overlook, and a file with too many items for the cycle search."
    - "F16: setting the control word on an empty control line fills that line, and the file still passes the check."
    - "F10, F11: gap rounds are counted for `CK-01-foundation`, `12A-x` and `7.1.2-x`, under a key that the dispatch gate finds in the prompt."
    - "F1, F2: a phase that exists only in worktrees never shows more finished plans than it has, and shows its most advanced copy."
    - "F3, F4, F5: agents of a session inside a linked worktree, agents of a workflow, and an agent whose stale copy sorts first are all seen."
    - "F12, F13: the plan ledger is read with a relative gitdir and for custom, bracket and M-NN plan ids."
    - "F6: a human save that could not be put back is kept under a name nothing sweeps, and LOG.md names that path and the cause."
    - "F7, F15: the unused liveness probe and the unused quota reason are gone, and no doc sends a reader to them."
  artifacts:
    - path: src/driver/router.rs
      provides: "Completion of a dependency by gsd-core's rule"
      contains: "shipped_phases"
    - path: src/driver/direction.rs
      provides: "The one list of control words, and the set-aside step for a stranded save"
      contains: "pub const CONTROL_WORDS"
    - path: src/driverctl/store.rs
      provides: "A log entry of its own for a splice that failed"
      contains: "splice-failed"
    - path: src/driver_templates/assets/LOG.md
      provides: "The legend of that entry"
      contains: "splice-failed"
    - path: tests/driver_router_conformance.rs
      provides: "Two dependency fixtures checked against the installed gsd-core"
      contains: "dep_ticked_unverified"
  key_links:
    - from: src/driverctl/counters.rs
      to: src/state_reader/phase_identity.rs
      via: "phase_key takes the whole token of legacy_dir_token"
      pattern: "legacy_dir_token"
    - from: src/driver_templates/lint.rs
      to: src/driver/direction.rs
      via: "the lint asks the store's own control matcher and section reader"
      pattern: "control_re"
    - from: src/agents/worktree_phases.rs
      to: src/agents/unmerged.rs
      via: "a summary counts only for the plan it resolves to"
      pattern: "summary_plan_with"
---

<objective>
Fix the verified review findings on the read-only agent observer (`src/agents`), the driver's pure pieces (`src/driver`), the DIRECTION lint and the gap-round counters.

Purpose: the router decides what an unattended run starts, the lint decides whether it may start, and the counters decide when it stops. Each of them must give the answer its counterpart gives.
Output: the fixes with their tests, one dead module and one dead enum less.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | gap-closure and phase-level summaries count as finished plans | 2 |
| F2 | Minor | a worktree-only phase shows the first path, not the most advanced copy | 2 |
| F3 | Minor | sessions started inside a linked worktree are not scanned | 2 |
| F4 | Minor | agents started by a workflow are never seen | 2 |
| F5 | Minor | a stale copy of an agent id hides the live one | 2 |
| F6 | Minor, data loss | the path of a stranded human save is dropped, then the file is deleted | 3 |
| F7 | Minor | the module `src/driver/liveness.rs` has no caller | 3 |
| F8 | Minor | completion of a dependency differs from gsd-core | 1 |
| F9 | Minor | duplicate item keys are ignored silently | 1 |
| F10 | Minor | gap rounds are never counted for `CK-01-foundation` | 1 |
| F11 | Minor | `12A` and `7.1.2` are counted under a truncated key | 1 |
| F12 | Nit | the ledger is ignored with a relative gitdir | 2 |
| F13 | Nit | the ledger never matches a custom or bracket plan id | 2 |
| F14 | Nit | a second guarded reader in direction.rs | dropped, `261223-oak` F8 covers it |
| F15 | Nit | the quota reason enum is unused | 3 |
| F16 | Nit | setting an empty control line inserts a second one | 1 |
| F17 | Nit | the check passes an indented or capitalized control line | 1 |
| F18 | Nit | the cycle search recurses once per chained item | 1 |
| F19 | Nit | section detection and control words exist twice | 1 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/driver_templates/lint.rs
@src/driverctl/counters.rs
@src/agents/worktree_phases.rs

`src/driver/direction.rs`, `src/driver/router.rs`, `src/driver/steer.rs`, `src/agents/adapters/claude.rs`, `src/agents/waves.rs`, `src/driverctl/store.rs` and `src/text.rs` are long. Read them by function with grep and a line range, never whole.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261223-oak` removes the private guarded reader of direction.rs in favor of `driver_frontmatter::read_run_file_capped` (F14). If it is still there, do that fix here and say so.
- `261224-098` cleans up `phase_identity.rs` and makes `legacy_dir_token` `pub(crate)`. If it is still private, raise its visibility and nothing else there.
- `261224-09a` teaches `phase_num` about letter phases and strips the configured project code in `dir_phase_id`. F10 and F11 still apply in counters.rs.
- `261223-oac` gives `worktree_counts` and `commit_subjects` the project root as first argument. Leave that as it is.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhj` edits `tests/spawn_seam_guard.rs` and `src/agents/processes.rs`. Remove only the one entry named in Task 3.
- `261224-jhf` edits comments in `src/text.rs`, adds a test to `tests/driver_router_conformance.rs`, and edits `docs/DEVELOPMENT.md`.
- `261224-jhh` and `261224-jhi` edit `docs/ARCHITECTURE.md`.
- `261224-jhl`, `261224-jhm` and `261224-jhn` own the rest of `src`, `src/launcher` and `src/state_reader`. In host.rs, driver_frontmatter.rs and phase_identity.rs touch only what is named here.
</sibling_items>

<planner_findings>
Checked at 73942a76 by reading. All 19 findings apply there. Where the code or the facts go beyond the review's text:

1. F8: gsd-core 1.25.0 (`init.cjs`) counts a ticked row when the phase is absent from the current phases or is itself complete. It reads the raw ROADMAP, so a row inside `<details>` counts.
2. F8: `in_current_milestone` finds the milestone by number. When a number is used in a shipped and in the current milestone it answers for the first one, so a ticked live phase would pass. The live phase must win there.
3. F11: `launcher::gate::mentions_phase` matches `0*<key>` without regard to letter case and escapes the key. So the key may keep the spelling of the directory; only the leading zeros of its first number go. Nobody parses the keys of `caps.gap_rounds.per_phase` as numbers.
4. F16: an indented or capitalized empty line is read by neither the lint nor the store, so only the exact spelling needs filling.
5. F1: `summary_plan_with` in unmerged.rs already leaves out `-FIX-` and `-GAPCLOSURE-` names. A letter phase (`12A-01`) may yield no plan reference, so an equal stem has to count too.
6. F2: `unmerged` already raises the state when any holder is in progress.
7. F13: `AgentRow::ledger_plan` is read by one test only. The attribution functions can keep their signature when the caller picks the name.
8. F6: the run folder ignores itself (`.gitignore` with `*`), and the watcher ignores unknown names in it. A set-aside file causes no dirty tree and no event.
9. F6: the put-back can fail for the same reason as the rename that would save the file, so the warning is still needed.
10. F6: `driver_templates` has a test that every event name in the sources of `driverctl` and `launcher` stands in the legend of LOG.md.
11. F7: `tests/driverctl_liveness.rs` tests something else and stays. The quoted red runs in `src/ui/screens/mod.rs`, `render_escape_guard.rs` and `src/text.rs` that name the file are records of past runs and stay.
12. F4: the folder layout of workflow agents is taken from the review, not checked on disk.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F8: a phase in no milestone counts as current, as `in_current_milestone` already says. A hand-ticked phase there needs its verification, as in gsd-core.
- F11: gap rounds already saved under a truncated key start again at zero.
- F6: the set-aside name is `DIRECTION.md.saved.<pid>.<n>` in the run folder. It is not hidden, and nothing deletes it.
- F6: the same failure is logged once, not once per event. A stranded save has its own path in the text and is therefore always logged.
- F18: the limit is 1,000 items. Such a file fails the check.
- These changes touch the public API of a published crate: `driver::liveness` is gone, `driver::rate_limit` loses its reason enum and constant, `CONTROL_WORDS` moves from `driver::steer` to `driver::direction`, `CoreWorktree::ledger_plan` becomes a list. Note them for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- `src/agents` writes nothing, starts no process and runs git only through `git_ops`. Its unit tests start no process either; a test that needs git goes into `tests/agents_scan.rs`.
- Heavy commands run as `heavy cargo ...` in the background. A timeout or an empty output is not a pass, rerun that part. Never wait with a fixed sleep. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config, registered projects or Claude folders.
- A comment says what holds now and why, without history, plan or finding numbers. Trim old comments only in code you change anyway, after checking that no test looks for the text.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`, never `git add -A`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch STATE.md, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Invoke no GSD command.
- Never use pkill or killall, never restart a live service, never print the value of a secret.
- If a call is answered with "Denied via ClaudeAR", wait two minutes and retry the same call, up to three times. Then stop and report. Never work around a refusal.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: The router, the check and the counters answer like their counterparts (F8, F9, F10, F11, F16, F17, F18, F19)</name>
  <files>src/driver/router.rs, src/driver_templates/lint.rs, src/driver/steer.rs, src/driver/direction.rs, src/driverctl/counters.rs, src/driverctl/scan.rs, src/state_reader/phase_identity.rs, tests/driver_router_conformance.rs</files>
  <behavior>
    Tracer, first and alone, in tests/driver_router_conformance.rs against the installed gsd-core:
    - `dep_ticked_unverified`, target `02`: phase 01 is ticked and has a plan, a summary and a report with `gaps_found`; phase 02 is planned and depends on Phase 01. Upstream gives no action. Fails today, the router runs phase 02.
    - `dep_shipped_in_details`, target `02`: phase 01 is ticked inside the `<details>` block of a shipped milestone, phase 02 of the active milestone is planned and depends on it. Same command as upstream. Fails today, the router parks.
    Both also get their expected state (`planned`) in `every_fixture_reaches_the_state_it_is_named_for`.
    In router.rs:
    - `a_satisfied_dependency_routes_forward_from_either_completion_source`: its ticked phase 19 is a current one and now parks with `DependencyUnsatisfied` naming 19. New cases: 19 only in `shipped_phases` and ticked runs; the same unticked parks; 19 in `phases`, ticked, in a shipped milestone runs; the number both shipped and live, live one ticked but not complete, parks.
    In lint.rs:
    - two `- hold:` lines in one item give one problem on the second line that names the item, the key and the first line; also for intent, done-when, budget, after and answer. Two `- note:` lines give none. Fails today.
    - `- control: run` with `  - control: pause` below it gives a problem on the second line; so do `- Control: pause`, and an indented line outside `## Direction`. The shipped template and the filled example stay clean. Fails today.
    - a chain of 1,000 items through `after` passes; 1,001 items give exactly one cycle problem, on the heading of item 1,001, and no other finding about cycles.
    - the existing `control_line` tests pass unchanged.
    In steer.rs, each for `run`, `pause` and `stop`:
    - an empty `- control:` under `## Direction` becomes `- control: run`, no line is added, and the lint has nothing to say about control; the same with a comment behind the colon, which stays, and with CRLF line ends, which stay. A second call changes nothing. Fails today.
    - an empty control line in another section is left alone and a new line goes under `## Direction`, as today.
    In counters.rs and scan.rs:
    - `phase_key`: `12A-x` gives `12A`, `7.1.2-x` gives `7.1.2`, `00-x` gives `0`, `010-x` gives `10`, `0.5-x` gives `0.5`, `26.1-driver` gives `26.1`, `notes` and the empty name give nothing. The first two fail today.
    - `phase_key_with` under the default convention: `CK-01-foundation` gives `1`; for a custom project `CCM-ZETA-x` still gives nothing. The bracket and M-NN tests pass unchanged.
    - a scan of a project with `CK-01-foundation/CK-01-VERIFICATION.md` finds one write with phase `1`. Fails today.
    - `mentions_phase` finds the keys `7.1.2` and `12A` in `/gsd-plan-phase 7.1.2 --gaps` and `/gsd-plan-phase 12A --gaps`, and finds neither `7.1` nor `12` there.
  </behavior>
  <action>
Start with the tracer: the two fixtures and F8, then commit it. The rest builds on it.

F8: `phase_is_complete` asks in this order. A phase with `DiskStatus::Complete` is complete. A phase that `state.roadmap_phase` finds counts by its tick only when `state.in_current_milestone` denies its number and no row of `state.shipped_phases` has the same number under `state.identity.same`. A phase it does not find counts when `shipped_phases` holds a ticked row with the same number. Everything else is not complete. The doc comment states this rule and its reason: an archived phase has no artifacts left, a current one has, and a tick there is not a verification. It names gsd-core's `init.manager`, no line numbers.

F9: in `lint_direction`, where the field of an item is stored, a key that the item already holds and that is one of the six keys of the finding adds the problem: item id, `more than one`, the key as a control-style line, and `first on line N`. The first value stays the one that is checked. Other keys stay free.

F17: before the key-value match, a line that `direction::control_re` matches and that is not the exact `- control:` key of the lint gets the problem ``write it as `- control: <word>` at the start of the line; the driver reads it as it is``, in every section, because the driver reads it everywhere. The module doc says that the lint uses the store's own matcher for this, instead of the claim that the two cannot disagree.

F18: `cycle_problems` returns one problem `too many items to check for cycles` before the search when there are more than 1,000 items. The limit is a named constant whose comment gives the reason: the search recurses once per chained item, and it also runs on threads with a small stack.

F19: `control_line` decides through `section_heading`. The list of control words lives once, public, in direction.rs next to `control_hold`; lint.rs and steer.rs import it.

F16: in `set_control`, when no control line has a word, walk the blanked lines once and track the section. The first line under `## Direction` that is exactly `- control:` followed by blanks only gets a space and the word directly after the colon, in the original text. Without such a line insert after the heading, as today. `control_re` does not change. The two offsets come from the blanked text, which has the same byte positions.

F10 and F11: `phase_key` is the whole token that `phase_identity::legacy_dir_token` reads, with the leading zeros of its first number removed as text and at least one digit kept. The bracket branch of `phase_key_with` uses `phase_key` for its token as well, and the last line of `phase_key_with` strips the project code with `disk_status::strip_project_code_prefix` first. The regex of the module for phase keys goes. Both doc comments get the new shapes. Adjust `phase_key_with_legacy_answers_exactly_phase_key` only where the finding requires it.

Commits: `fix(router)`, `fix(driver-check)` for F9, F17, F18 and F19, `fix(steer)`, `fix(driverctl)`.
  </action>
  <verify>
    <automated>heavy cargo test --test driver_router_conformance --test driver_router_table --test next_cli --test driver_new</automated>
    <automated>heavy cargo test --lib -- driver:: driver_templates:: driverctl::counters driverctl::scan launcher::gate state_reader::phase_identity</automated>
    <automated>rtk bypass awk '/const CONTROL_WORDS/{n++} END{print n+0}' src/driver/direction.rs src/driver/steer.rs src/driver_templates/lint.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
    <automated>rtk bypass awk '/PHASE_KEY_RE/{n++} END{print n+0}' src/driverctl/counters.rs # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'control_re()' src/driver_templates/lint.rs # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>Both dependency fixtures agree with the installed gsd-core, with the oracle present and not skipped. A file that passes `driver check` has no second key and no control line that the driver reads differently. Setting the control word never leaves a file that the check refuses for it. The gap cap applies to coded, letter and nested decimal phases.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The agent observer counts, ranks and finds what is there (F1, F2, F3, F4, F5, F12, F13)</name>
  <files>src/agents/worktree_phases.rs, src/agents/worktree_plans.rs, src/agents/unmerged.rs, src/agents/worktrees.rs, src/agents/mod.rs, src/agents/adapters/claude.rs, tests/agents_scan.rs</files>
  <behavior>
    In worktree_phases.rs:
    - `the_stage_ladder_reads_names`, extended: two plans, their two summaries and `30-GAPCLOSURE-SUMMARY.md` give 2 of 2; a folder with only `14-SUMMARY.md`, `14-REMEDIATION-SUMMARY.md` or a gap-closure summary is not executing; one plan with these three is planned, 0 of 1; `PLAN.md` alone is planned, 0 of 1, and with `SUMMARY.md` executing, 1 of 1; `12-01-setup-PLAN.md` with `12-01-SUMMARY.md` is 1 of 1; `12A-01-PLAN.md` with `12A-01-SUMMARY.md` is 1 of 1; a summary without its plan does not count. Most fail today.
    - one case under the custom convention: `AUTH-2-01-login-PLAN.md` with `AUTH-2-01-SUMMARY.md` is 1 of 1.
    - `the_most_advanced_copy_of_a_phase_is_shown`: `agent-1a` holds phase 15 with a context file, `lanes-15` with a plan and a summary; the phase is executing, 1 of 1, on `lanes-15`. Fails today. With equal copies the one that is no agent worktree wins, then the smaller path. When only the other copy is in progress, the state is still in progress.
    In adapters/claude.rs, with the `Env` helper and a temp folder as config root:
    - a session folder encoded from a linked worktree's path: its live agent appears. The folder of a sibling with a longer path does not count. Fails today.
    - an agent in `subagents/workflows/wf_1/`: without a worktree it appears in the worktree-less group; with a worktree that carries its id the row gets type, description and activity. Fails today.
    - `subagents/` two days old and `wf_1/` fresh: the agent of `wf_1/` appears. `wf_1/` two days old: it does not. A symlink in `workflows/` is not followed.
    - a stale transcript of an id in the session that sorts first, a live one in the next: the agent appears once. The same when the first copy is live but its meta is unreadable. Fails today.
    In tests/agents_scan.rs:
    - `a_ledger_file_confirms_the_plan` keeps its expectations. A second test rewrites the worktree's `.git` file to a relative `gitdir:` and expects the same plan. Fails today.
    - a custom project whose ledger names `AUTH-2-01`, with a junk name that sorts before it: the agent is attributed to plan 1 of `AUTH-2`. Fails today.
  </behavior>
  <action>
F1: `stage_of` takes the identity. Plan files are what `worktree_plans::is_plan_name` accepts, without the fix plans. A plan is done when a summary of the folder resolves through `unmerged::summary_plan_with` to the plan reference of the plan's own stem (`waves::plan_ref_of_stem`), or when a summary that can complete a plan has the same stem as the plan, or when both are the bare names. Count plans, not summaries, so that done never exceeds total. A phase is executing only with at least one done plan. Raise the helpers in the two sibling modules to `pub(super)` and change nothing else in them.

F2: `detect_in` collects every holder of a phase key and then keeps the one with the highest stage and number of finished plans; on a tie the worktree that does not carry the agent pattern, then the smaller path. The state is in progress when any holder is. The doc comments of the field `worktree` and of `detect` describe that rule. The order of the result stays.

F3: `project_dirs` also takes the path of every worktree of the snapshot and its canonical form as a candidate. Only an exact folder counts, as now. The doc comment lists the candidates without a number.

F4: one function lists the agent folders of the sessions once per scan: `subagents/` and every real folder in `subagents/workflows/`, sorted. Both passes work on that list, with the same id check, and still only stat a transcript before its age is known. The age limit for the last spawn applies to each folder by itself, because a nested folder does not move the time of its parent. Correct the module doc and the docs of both passes.

F5: in `place_live_subagents` an id that was already placed is skipped, and an id counts as placed only after its transcript proved live and its meta was read.

F12: `read_ledger_plan` resolves the admin folder against the worktree, which leaves an absolute path as it is, and drops the check that the path is absolute. It must still be a folder.

F13: the same function returns all names in sorted order, those of 1 to 64 characters that `text::is_identity_char` accepts, and the field of `CoreWorktree` becomes the list `ledger_plans`. In `scan_project_with_probe` the first name that `PlanRef::from_scope` resolves is the ledger plan of the row and goes into `attribute_with`, whose signature stays. The doc comment says that the names never become a path and that the attribution decides what is a plan. `valid_plan_id` stays for the branch names.

Commits: `fix(agents)`, one per file group: worktree phases, Claude adapter, ledger.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- agents::</automated>
    <automated>heavy cargo test --test agents_scan --test agents_claude --test agents_waves --test agents_unmerged --test agents_worktree_plans --test agents_workstreams --test agents_fixers --test spawn_seam_guard</automated>
    <automated>rtk bypass awk '/is_absolute\(\)/{n++} END{print n+0}' src/agents/worktrees.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c '"workflows"' src/agents/adapters/claude.rs # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>A worktree-only phase shows the stage and counts of its most advanced copy, never more than its plans. Agents in a linked worktree's own session, in a workflow, or with a stale twin are listed once. The ledger helps in every naming convention and with relative gitdirs. No agent of another project appears.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: A stranded save is kept and named; the dead code goes (F6, F7, F15)</name>
  <files>src/driver/direction.rs, src/driverctl/store.rs, src/driver_templates/assets/LOG.md, tests/driverctl_store.rs, src/driver/liveness.rs, src/driver/mod.rs, src/driver/lock.rs, src/driver/rate_limit.rs, src/agents/mod.rs, src/launcher/host.rs, src/state_reader/driver_frontmatter.rs, src/text.rs, src/ui/screens/driver.rs, tests/spawn_seam_guard.rs, docs/ARCHITECTURE.md, docs/DEVELOPMENT.md</files>
  <behavior>
    In direction.rs, with `race_hook`:
    - `a_save_that_cannot_be_put_back_is_set_aside`: save 1 before the exchange, save 2 after it, and a new save at every firing of `BeforeGiveBack`. The splice fails after its rounds; the error names a file `DIRECTION.md.saved.` in the run folder that holds the last save byte for byte; `DIRECTION.md` holds the one before; no temp is left; `sweep_stale_temps` with age zero removes nothing and the file stays. Fails today: the save is at a temp name and the sweep deletes it.
    - the set-aside step alone, with its target name already taken: that file is unchanged, the temp file stays, and the text names the temp path and warns that the next launch deletes it.
    - every existing race test passes unchanged.
    In tests/driverctl_store.rs:
    - `a_failed_splice_is_logged_with_its_reason_once`: `DIRECTION.md` larger than 1 MiB and three events. LOG.md has one `RUN | splice-failed` whose detail line contains `larger than 1 MiB`, and no `splice-gave-up`. After a good save and a new failure there is a second one. Fails today.
    - the last event of the run is still the one that was logged, not the failure.
    In driver_templates: the existing legend test fails once the store emits the new name and passes with the legend entry.
  </behavior>
  <action>
F6, in direction.rs: add one helper for a file that could not be put back. It renames the temp by a no-replace rename to `DIRECTION.md.saved.<pid>.<n>`, with the pid and counter of the temp name, and returns the sentence for the error: on success that the displaced file is kept at that path; on failure the reason, the temp path, and that the next launch of this run deletes a file there once it is a minute old, so copy it out first. Use it at every place that gives up while a displaced file is at the temp name: the three error returns of `exchange_or_restore`, the last error of `give_back_newest`, and the two reads of the temp right after an exchange back. The errno that caused it stays in the text. No plain rename and no unlink on these paths. The error for a temp file that could not be written names the run folder instead of the counted temp name, so that the same fault always gives the same text. Extend the module's facts 3 and 6 by the set-aside name.

F6, in store.rs: `last_splice` remembers the outcome or the error text. In `regen` an error is no longer a lost race. When it differs from the last result it is logged as `RUN | splice-failed` with the text as its detail line, passed through `render_for_terminal`, because it contains a path and must stay one line. `splice-gave-up` stays for the lost race. The event itself still succeeds. In the legend of LOG.md add `splice-failed` after `splice-gave-up`: status block not written because of an error, the reason and the path of a kept save are in the line below.

F7: delete `src/driver/liveness.rs`, its `pub mod` line with the part of the comment about it, and its bullet in the header of `src/driver/mod.rs`; what the comment says about `kill` and `lock` stays. Remove its entry with its comment from `SPAWN_ALLOWLIST` in tests/spawn_seam_guard.rs. Correct what still refers to it: the doc of `LockProbe` in lock.rs, of `AgentLiveness` and the module doc in agents/mod.rs, of `SANDBOX_SUPPORTED` in host.rs, of `LivenessUnknown` in driver_frontmatter.rs, line 5 of ui/screens/driver.rs, the three places in text.rs that use its test fixture as an example (`has_an_unclosed_delimiter`, the method-chain residual, the test for a fixed command), the `src/driver/` paragraph and the tree in docs/ARCHITECTURE.md, and the `driver/` line in docs/DEVELOPMENT.md. Each sentence keeps its own statement and states the posture itself instead of pointing to the file. In text.rs describe the example as a chained call and claim no file for it. The quoted red runs stay.

F15: in rate_limit.rs remove the reason enum with its method, the constant it returns, its test with the section heading above it if nothing else is under it, and the paragraph about the reason vocabulary in the header.

Search `src`, `tests` and `docs` afterwards for every name you removed. Commits: `fix(driverctl)`, `refactor(driver)`.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- driver:: driver_templates:: driverctl::store launcher::host state_reader::driver_frontmatter text:: ui::screens::render_escape_guard</automated>
    <automated>heavy cargo test --test driverctl_store --test driverctl_race --test driverctl_serve --test spawn_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard</automated>
    <automated>test ! -e src/driver/liveness.rs</automated>
    <automated>rtk bypass grep -rn 'driver::liveness' src tests docs | wc -l # [HEAD=6 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass awk '/quota_rejected/{n++} END{print n+0}' src/driver/rate_limit.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'splice-failed' src/driver_templates/assets/LOG.md # [HEAD=0 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>A human save that cannot be put back survives the next launch, and LOG.md says where it is and what failed. LOG.md calls only a lost race a lost race. Nothing in the code or the docs refers to the removed module or enum, except the quoted past runs.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| ROADMAP and phase folders to router | text of the project decides which command an unattended run starts next |
| DIRECTION.md to lint, store and gate | written by a human, but may also come with a cloned repository |
| phase folder names to gap cap | names decide which counter goes up and which dispatch is denied |
| Claude's session folders to agent list | transcripts and metas are data of other processes |
| git admin folder to attribution | file names in it are read as plan ids |
| run folder to splice and sweep | editors and a sandboxed agent write to it at the same time |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhk-01 | E | `phase_is_complete` in the router | high | mitigate | a tick in the current milestone no longer stands for a verification; two fixtures compare with the installed gsd-core (Task 1) |
| T-jhk-02 | E | gap cap for coded, letter and nested phases | high | mitigate | the key is the whole token and is tested against `mentions_phase`, so deny and kill apply again (Task 1) |
| T-jhk-03 | T | a human save at a temp name | high | mitigate | no-replace rename to a name outside the sweep, else a warning with the path; tests for both (Task 3) |
| T-jhk-04 | T | control line that the check overlooks | medium | mitigate | the lint asks the store's own matcher (Task 1) |
| T-jhk-05 | D | recursion in the cycle search | medium | mitigate | a limit of 1,000 items before the search, tested at the limit and one above (Task 1) |
| T-jhk-06 | R | cause of a failed splice | medium | mitigate | an event of its own with the reason, one line, control characters escaped (Task 3) |
| T-jhk-07 | I | sessions of other projects | medium | mitigate | exact folder match only, no symlinked session or workflow folder, a test with a sibling (Task 2) |
| T-jhk-08 | T | ledger names as plan ids | low | mitigate | 1 to 64 identity characters, never used as a path, resolved by `PlanRef::from_scope` (Task 2) |
| T-jhk-09 | D | more folders to list per scan | low | mitigate | listed once per scan, transcripts are only statted, one day limit per folder in the live pass (Task 2) |
| T-jhk-10 | D | set-aside files add up in a run folder | low | accept | one per failed put-back, which is rare, and they hold a human's text |
| T-jhk-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`. direction.rs has parts that exist only on Linux and macOS, and a helper used only there is dead code on Windows. Otherwise read the `cfg` of the new code and say so in the SUMMARY.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
</verification>

<success_criteria>
- F1 to F19 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. F14 is credited to `261223-oak`.
- The conformance test ran with the oracle, not with its opt-out.
- `parse_direction`, `control_re` and the attribution functions answer as before.
- The SUMMARY lists the changed public API for the next minor release.
</success_criteria>

<output>
Create `261224-jhk-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it.
</output>
