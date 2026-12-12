---
quick_id: 261212-fpz
mode: quick-batch
phase: quick-261212-fpz
plan: 01
type: execute
wave: 3
depends_on: ["261212-fpx", "261212-fpy"]
files_modified:
  - src/state_reader/queue_md.rs
  - tests/driver_router_conformance.rs
  - src/driver/router.rs
  - tests/owner_settle_oracle.rs
  - src/ui/screens/owner_settle.rs
  - src/ui/screens/settle_popup.rs
  - docs/GSD-CORE-SYNC.md
autonomous: true

must_haves:
  truths:
    - "When smart-entry is unavailable, a project whose STATE.md status is a milestone-level terminal status (`Awaiting next milestone`, `milestone complete`, `<version> milestone complete`, `all phases complete`, matched on upstream's status key: trimmed, lowercased, whitespace collapsed) gets the suggestion list `/gsd-new-milestone`, `/gsd-extract-learnings`, `/gsd-quick`, `/gsd-progress` (upstream smart-entry v1.25.0 `complete` actions, #6176) and no phase-bearing command; every other status keeps today's keyword suggestions."
    - "tests/driver_router_conformance.rs carries five new `v1_25_` fixtures (awaiting next milestone, halted summary, legacy decimal, nested decimal, current_phase null) and passes against the installed gsd-core 1.25.0 with `--nocapture` output that holds no `SKIP` line; `router::decide` agrees with `query init.manager` on every fixture, including the halted plan."
    - "tests/owner_settle_oracle.rs pins verify-work's v1.25.0 argument parse (the three #6684 lines verbatim) and passes against the installed 1.25.0: for every settle case the parsed phase argument equals the command's own phase token, the workstream is the group's own, the parse writes nothing to stderr, and the `Extra text after the phase argument was ignored.` notice is printed; every settle instruction tells the agent that this notice concerns only the phase number and the instruction still applies."
    - "Every gsd-tools invocation this repository makes (product: `smart-entry --json`, `config-set`, `config-set-model-profile`, `audit-open acknowledge`; test oracles: `query init.manager`, `query audit-uat`, `query audit-open`, `query init.verify-work`, `review-lane plan --selected`, `runtime-identity --raw`, the `--version` PATH probe) is run against the installed 1.25.0 and its exit status and output shape are recorded in the v1.25.0 audit table; the v1.24.0..v1.25.0 diff of docs/CLI-SURFACE-MANIFEST.json is recorded."
    - "docs/GSD-CORE-SYNC.md names gsd-core `v1.25.0` (`5365a9354b15c454167748b730aa17e7079d4d76`) in its header, carries `## The v1.25.0 delta (quick task 261212-fpz)` before the v1.24.0 delta with one block per sync area 1-8 (ported, citing upstream # and gsdmm task, or `No gsdmm surface (I-<id>-N)`), names every upstream issue number from the 133 non-merge v1.24.0..v1.25.0 commit subjects inside that section, sets REF=v1.26.0 / PREV=v1.25.0, and re-checks every Next-sync item; the doc-pinning tests pass."
    - "`cargo test --locked --no-fail-fast`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo fmt --check` are clean at the end of the plan; Cargo.toml's version, STATE.md's position, the gsd-core checkout and the installed GSD are untouched; nothing is tagged or pushed."
  artifacts:
    - path: src/state_reader/queue_md.rs
      provides: "keyword_suggestions milestone-terminal branch (#6176) and its tests"
      contains: "/gsd-new-milestone"
    - path: tests/driver_router_conformance.rs
      provides: "v1_25_ fixtures and their expected-state arms"
      contains: "v1_25_halted_summary"
    - path: tests/owner_settle_oracle.rs
      provides: "verify-work v1.25.0 argument-parse pins and the notice assertion"
      contains: "_GSD_TXT="
    - path: src/ui/screens/owner_settle.rs
      provides: "settle instruction sentence about the #6684 notice"
      contains: "phase argument"
    - path: docs/GSD-CORE-SYNC.md
      provides: "v1.25.0 header, delta section, recipe REF=v1.26.0 / PREV=v1.25.0, re-checked Next sync"
      contains: "## The v1.25.0 delta (quick task 261212-fpz)"
  key_links:
    - from: tests/driver_router_conformance.rs
      to: src/driver/router.rs
      via: "decide(&parse_project_state(..), target) compared with gsd-tools query init.manager per fixture"
      pattern: "decide\\(&state, fixture.target\\)"
    - from: tests/owner_settle_oracle.rs
      to: src/ui/screens/owner_settle.rs
      via: "settle_target_for / prompt build the argv the pinned verify-work parse is run on"
      pattern: "settle_target_for"
    - from: src/state_reader/queue_md.rs
      to: src/state_reader/state_md.rs
      via: "ProjectState.status read by keyword_suggestions (reuse fpy's status-key helper if it added one)"
      pattern: "keyword_suggestions"
    - from: docs/GSD-CORE-SYNC.md
      to: src/ui/screens/detail.rs
      via: "the_sync_record_names_every_modelled_key_and_the_measured_baseline / the_sync_record_names_every_secret_key_and_exemption read the committed record"
      pattern: "GSD-CORE-SYNC.md"
---

<objective>
Audit gsdmm's routing and gsd-tools usage against gsd-core v1.25.0, port what changed, and write the v1.25.0 sync record. This is item 3 of quick batch 261212-fpw. It runs after 261212-fpx (config surface and baseline) and 261212-fpy (.planning readers, agent and session conventions) and folds their results into the record.

Purpose: the router and the settle flow transcribe upstream behavior that the app neither owns nor versions. v1.25.0 changed two of the contracts they depend on. #6176 makes `Awaiting next milestone` a completed status, so smart-entry now recommends `/gsd-new-milestone`. #6684 makes verify-work take only the first token as the phase argument and print a notice about the rest. Measured at planning time: the installed 1.25.0 `workflows/verify-work.md` no longer contains the parse that `tests/owner_settle_oracle.rs` pins, so `the_installed_verify_work_still_parses_arguments_this_way` is red today. The record is the baseline the next sync diffs from, so it has to name what v1.25.0 changed and how each change was handled.

Output: the keyword-fallback port, new router oracle fixtures, the settle parse pins and an instruction sentence, a complete gsd-tools invocation audit, and the rewritten docs/GSD-CORE-SYNC.md.

Planning-time measurements, all of which the executor re-measures and does not take on trust:
- v1.24.0 is an ancestor of v1.25.0 (`5365a9354b15c454167748b730aa17e7079d4d76`, tagged 2026-12-12).
- The delta is 138 commits (133 non-merge, 5 merges) over 914 files. npm `@opengsd/gsd-core` latest is 1.25.0 and its gitHead equals the tag sha.
- The installed `~/.claude/gsd-core/VERSION` is 1.25.0. The sibling checkout's HEAD is `next` at `v1.24.0-112-gbc63f5476` and does NOT contain v1.25.0.
- `docs/CLI-SURFACE-MANIFEST.json` and `src/cli-surface.cts` have no diff: 98 verbs, identical `global`, `undeclared` 136 still holding `smart-entry` and `init.manager`.
- `src/init.cts` changed only through the ADR-4908 ProjectContext refactors (#6931, #6932, #6934, #6935, #6937) plus #6898 and #6046 elsewhere, so `init.manager` routing is expected to be unchanged.
- `commands/gsd` went from 72 to 73 files (+`autopause.md`). `pause-work` gained `[--request-now | --keep-session]`, and `phase` gained `--insert [--sibling]`. This app emits neither command.
- `uat.record-result` (#6390) is not in the v1.25.0 manifest.
- `context` is still contradictory: CONFIGURATION.md:204 documents a free string, while `src/config.cts:1197-1198` enforces the enum `dev`/`research`/`review`.
- No `defaults.json` writer exists at v1.25.0. `/gsd-autopause` only arms, reports and lists.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@./CLAUDE.md
@.planning/STATE.md (frontmatter and Current Position only; never edit the position)
@.planning/quick-batches/261212-fpw/BATCH.json (items[2].description is this item's spec)
@.planning/quick/261212-fpx-*/261212-fpx-SUMMARY.md (config keys, baseline, secret re-diff, config_set_roundtrip result)
@.planning/quick/261212-fpy-*/261212-fpy-SUMMARY.md (per-area reader results a-g with upstream # and inferred decisions)
@docs/GSD-CORE-SYNC.md (2249 lines at planning, before fpx/fpy; grep the headings rather than trusting line numbers. Header and history paragraph 1-72, keep-in-step note 74-78, "How to re-measure" 97-176 (REF/PREV 112-113, the "at the time of writing" HEAD parenthetical 103-106, the clone sentence 154-156), `## The v1.24.0 delta (quick task 261130-mh5)` 180-378 is the shape analog (its "The gsd-tools invocation audit" table 327-351 and "Other areas" 353-378), `## Secret-bearing keys` 1357, `## Modelled` 1435, `## Pass-through` 1786, `## Next sync` 1844-2249 (item 1 1857-1877, items 5-6 1910-1913, item 11's "What remains" 2247-2249))
@src/state_reader/queue_md.rs (smart_entry_command 230-237, suggest_next_commands 357-366, keyword_suggestions 368-417, keyword tests ~540-625)
@src/driver/router.rs (gate_for ~600-680, phase_is_complete 817, decide 963)
@tests/driver_router_conformance.rs (Oracle 101-224, Upstream 232-252, skeleton 278-292, helpers phase_dir/plan/summary/verification 471-494, FIXTURES 498-1037, main test 1046-1204, every_fixture_reaches_the_state_it_is_named_for 1349-1452)
@tests/owner_settle_oracle.rs (WS_PIPELINE / PHASE_ARG_PIPELINE 50-56, parse_like_verify_work 255-275, the three parse tests 277-400)
@src/ui/screens/owner_settle.rs (module doc 1-21, stop_clause 55-66, instruction 507-530, prompt 563-566)
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Router port for v1.25.0, with oracle fixtures, against the installed 1.25.0</name>
  <files>src/state_reader/queue_md.rs, tests/driver_router_conformance.rs, src/driver/router.rs</files>
  <precondition>The fpx and fpy SUMMARY files exist under .planning/quick/261212-fpx-*/ and .planning/quick/261212-fpy-*/, `cat ~/.claude/gsd-core/VERSION` prints 1.25.0, and src/state_reader/config_json.rs declares GSD_CORE_SYNCED_VERSION "1.25.0". If any of these is not true, stop and report; do not plan around a missing sibling item.</precondition>
  <read_first>
    - .planning/quick/261212-fpx-*/261212-fpx-SUMMARY.md and .planning/quick/261212-fpy-*/261212-fpy-SUMMARY.md, all of each: what fpy changed in disk_status.rs / plan_waves.rs for halted plans (#5823), in state_md.rs for current_phase null spellings (#7010) and for the #6176 status vocabulary, and in roadmap_md.rs / phase_identity.rs for 15.2.1 and 15.3 (#5583)
    - src/state_reader/queue_md.rs keyword_suggestions (368-417) and its tests
    - tests/driver_router_conformance.rs: skeleton, the plan/summary/verification helpers, the `complete` and `uat_testing_does_not_gate` fixtures (704-733), the main test, every_fixture_reaches_the_state_it_is_named_for
    - Upstream, read-only: `git -C ~/projects/oss/gsd-core diff v1.24.0 v1.25.0 -- src/smart-entry.cts src/state-document.cts src/phase-id.cts gsd-core/workflows/next.md gsd-core/workflows/progress.md gsd-core/workflows/manager.md`, `git -C ~/projects/oss/gsd-core log --oneline v1.24.0..v1.25.0 -- src/init.cts src/roadmap-parser.cts`, `git -C ~/projects/oss/gsd-core show v1.25.0:src/smart-entry.cts` lines 615-700 (isComplete) and 795-800 (`complete` actions), and the halted-summary predicate (`isSummaryFileHalted`) wherever `git -C ~/projects/oss/gsd-core grep -n isSummaryFileHalted v1.25.0 -- src` finds it
  </read_first>
  <behavior>
    - keyword_suggestions for a status whose key (trimmed, lowercased, whitespace runs collapsed: upstream `statusKey`) is `awaiting next milestone`, `milestone complete`, `all phases complete`, or `<one word> milestone complete` (`v1.0 milestone complete`) returns exactly `/gsd-new-milestone`, `/gsd-extract-learnings`, `/gsd-quick`, `/gsd-progress`, in that order. Each test case includes `Awaiting  Next Milestone` (case and spacing) and `v2.7.0 milestone complete`.
    - keyword_suggestions for `Phase complete — ready for verification`, bare `done`, `executing`, `ready to plan` and an unknown status returns what it returns today (the existing tests stay unchanged and green).
    - suggest_next_commands with no resolvable launcher (empty project_root) falls through to the new branch for `Awaiting next milestone`.
    - Conformance: every new `v1_25_` fixture reaches its mapped state, and decide agrees with init.manager on all of them.
  </behavior>
  <action>
1. Measure before changing anything. Record each result in a scratch notes file outside the repository, which Task 3 consumes.
   - Re-run the upstream diffs in read_first and confirm that src/init.cts changed only through the ProjectContext refactors. If any commit changes the manager's recommended-action logic, transcribe it into decide and add a fixture for it.
   - Confirm that the three workflow diffs (next, progress, manager) are only the `_gsd_main` launcher line from #6046, and that `/gsd-next` Gate 0 and smart-entry gained no autopause read. A pending autopause record must not park the router, because neither upstream router reads one.
   - Probe smart-entry on the installed 1.25.0 by running `node ~/.claude/gsd-core/bin/gsd-tools.cjs smart-entry --json` with GSD_RUNTIME=claude in a temp project whose STATE.md body has `Status: Awaiting next milestone` and whose ROADMAP Progress table is fully complete. Record `situation` and `recommended`.

2. Port #6176 into keyword_suggestions (decision I-fpz-1, inferred). queue_md consumes smart-entry verbatim, so the smart-entry path inherits the change with no code. Only the keyword fallback needs it.
   - Add a milestone-terminal branch ahead of the existing status branches. Match on the status key exactly as the behavior block lists the keys (they mirror the milestone-level `completed` entries of upstream's `STATUS_EXACT_TOKENS` / `STATUS_ANCHORED_PATTERNS` in src/state-document.cts:1106-1154). Return upstream's four `complete` actions in upstream's order (smart-entry.cts:795-800) directly, without the generic trailing `/gsd-quick` push.
   - Reuse fpy's status-key helper from src/state_reader/state_md.rs if fpy added one (its SUMMARY says). Otherwise write a private `status_key` in queue_md.rs that trims, lowercases and collapses whitespace runs to one space.
   - Bare `done` and phase-level `complete` stay on the existing `/gsd-progress` branch, as upstream excludes bare `done` (BARE_DONE_KEY).
   - Update the keyword_suggestions doc comment, which says the body was "preserved verbatim", to name the #6176 branch.
   - Write the behavior tests first (RED), then the branch (GREEN).

3. Add the oracle fixtures to tests/driver_router_conformance.rs. Name them with a `v1_25_` prefix and give each a doc comment citing its upstream issue:
   - `v1_25_awaiting_next_milestone` (#6176): skeleton, plus a plan, a summary and a `passed` verification. STATE.md frontmatter `status: completed`, body `Status: Awaiting next milestone`. Expected state `complete`, Upstream::NoAction. This pins that init.manager offers no milestone-level action that the router would have to invent.
   - `v1_25_halted_summary` (#5823 / #2830): skeleton and plan 01-01, with a SUMMARY written exactly as upstream's halted predicate recognizes a halt (`status: halted` in its frontmatter; add `blocked_by` only if the predicate or fpy's reader reads it).
   - `v1_25_decimal` and `v1_25_nested_decimal` (#5583) share one builder. Its ROADMAP declares Phase 01, 01.1 and 01.1.1, each with a heading and `**Depends on**: Nothing`. Directories `01.1-beta` and `01.1.1-gamma` each hold one plan named the way upstream pairs plans for a decimal phase (`01.1-01-PLAN.md`, `01.1.1-01-PLAN.md`). Targets are `01.1` and `01.1.1`, expected state `planned`, Upstream::SameCommand.
   - `v1_25_current_phase_null` (#7010): skeleton and a plan, with STATE.md frontmatter `current_phase: ~`. Expected `planned`, Upstream::SameCommand.

   Rules for the expectations:
   - Measure each Upstream value against the installed oracle before declaring it. If the oracle emits something other than the value given above, declare the measured one and record why.
   - If decide disagrees with init.manager on any fixture, the router follows init.manager, because the rule table is a transcription (D-11).
   - Fix that in src/driver/router.rs, never by changing fpy's dashboard reader. Example: if fpy made a halted plan read as unfinished on the dashboard while init.manager still counts its SUMMARY, decide must route the way init.manager does. Record the fix as I-fpz-2. If no fix is needed, src/driver/router.rs stays unchanged and I-fpz-2 records that.

4. Add the five names to every_fixture_reaches_the_state_it_is_named_for. Add a `v1_25_` strip_prefix arm, in the style of the custom_ and bracket_ arms, that maps each shape to the state the repository's reader must see. The halted shape maps to whatever fpy's reader yields, with a comment naming fpy's decision.

5. Run the conformance test with the oracle opt-out unset and `--nocapture`. Redirect the output to a log file, then inspect the file: no `SKIP` line, one `test result: ok`. Never pipe test output through grep or tail, and always use rtk bypass.

6. Commit path-scoped: `git commit -- src/state_reader/queue_md.rs tests/driver_router_conformance.rs`, plus src/driver/router.rs only if it changed. Message: `feat(router): follow gsd-core v1.25.0 routing (#6176) and pin it with oracle fixtures`. If a further file had to change, add it to this plan's files_modified first.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib queue_md (all pass, including the new milestone-terminal tests)</automated>
    <automated>env -u GSD_META_MANAGER_ALLOW_MISSING_ORACLE rtk bypass cargo test --locked --no-fail-fast --test driver_router_conformance --test driver_router_table -- --nocapture > "${TMPDIR:-/tmp}/fpz-conformance.log" 2>&1; echo "exit=$?"   (exit=0; then `grep -c SKIP "${TMPDIR:-/tmp}/fpz-conformance.log"` [EXPECT==0] and `grep -c '^test result: ok' "${TMPDIR:-/tmp}/fpz-conformance.log"` [EXPECT==2])</automated>
    <automated>grep -c 'v1_25_' tests/driver_router_conformance.rs [HEAD=0 EXPECT>=10]; grep -c '/gsd-new-milestone' src/state_reader/queue_md.rs [HEAD=0 EXPECT>=2]</automated>
  </verify>
  <done>The keyword fallback answers a milestone-terminal status with upstream's complete actions. Five v1_25_ fixtures agree with the installed 1.25.0 init.manager and print no SKIP line. Measurements and I-fpz-1/I-fpz-2 are in the scratch notes. The commit has landed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Settle follows verify-work's v1.25.0 argument parse (#6684), and the gsd-tools invocation audit</name>
  <files>tests/owner_settle_oracle.rs, src/ui/screens/owner_settle.rs, src/ui/screens/settle_popup.rs</files>
  <read_first>
    - tests/owner_settle_oracle.rs 1-120 and 224-400 (pins, Oracle, cases, parse_like_verify_work, the three parse tests)
    - src/ui/screens/owner_settle.rs 1-70 (module doc, constants, stop_clause) and 500-570 (instruction, prompt), plus every test that asserts the stop clause text (`grep -n 'Stop after uat.complete-session' src/ui/screens/owner_settle.rs src/ui/screens/settle_popup.rs`)
    - ~/.claude/gsd-core/workflows/verify-work.md lines 40-55 (the installed parse) and `git -C ~/projects/oss/gsd-core show cbe780613 --stat` (the eight workflows #6684 changed)
    - docs/GSD-CORE-SYNC.md "The gsd-tools invocation audit" in the v1.24.0 delta (327-351), the row shape to reproduce
  </read_first>
  <behavior>
    - The pins equal the installed v1.25.0 lines byte for byte. WS_PIPELINE is unchanged. The phase parse is three pinned lines: the `_GSD_TXT=` assignment, the `PHASE_ARG=` assignment through `awk 'NF{print $1; exit}'`, and the `wc -w` notice line. `the_installed_verify_work_still_parses_arguments_this_way` passes against the installed 1.25.0.
    - parse_like_verify_work runs the pinned lines verbatim. It returns the workstream word, the phase argument, whether the notice line was printed, and stderr, keeping the notice apart from the two values.
    - For every settle case (all outcomes, root and workstream fixtures): the phase argument equals the command's phase token, the workstream is the group's own, stderr is empty, and the notice is printed.
    - init_verify_work_finds_the_phase_for_every_outcome still finds the phase with `phase_found: true` and the same phase number.
    - Every settle prompt ends with the stop clause followed by one new sentence. The sentence contains no ASCII quote or apostrophe, and the existing caps and escape tests stay green.
  </behavior>
  <action>
1. #6684 settle port (decision I-fpz-3, inferred, reversible).
   - Replace PHASE_ARG_PIPELINE in tests/owner_settle_oracle.rs with the three v1.25.0 lines, copied byte for byte from ~/.claude/gsd-core/workflows/verify-work.md:48-50. Update the doc comments that name gsd-core 1.23.0 to name 1.25.0 and #6684.
   - Rework parse_like_verify_work and the three tests as the behavior block says. Assert the notice for every settle case: each one carries an instruction, so the notice is always printed.
   - In src/ui/screens/owner_settle.rs, append one sentence to every instruction after the stop clause, via stop_clause or a sibling constant beside it. The sentence states that if verify-work prints that extra text after the phase argument was ignored, the notice concerns only how the phase number was read and this instruction still applies.
   - Rationale: v1.25.0 prints that notice for every settle launch, and the launched agent might otherwise read it as cancelling the instruction. Phase 39's pending human UAT exercises the model's behavior.
   - Keep the typographic-quote convention and the module doc's account of the parse. The parse is now first-token, and the module doc should say so, but keep the quote rule for installs that still run the older xargs parse.
   - Update the pinned expectations in owner_settle.rs and settle_popup.rs tests that assert the stop clause or the full prompt. Write the new and updated tests first (RED), then the sentence (GREEN).

2. #6684 audit of the other emitters. #6684 changed eval-review, extract-learnings, new-milestone, secure-phase, ship, ui-review, validate-phase and verify-work. List every place src/ spells one of those commands with arguments. Confirm the phase or milestone argument is the first token, and that `/gsd-new-milestone --ws <name>` (owner rules) leaves MILESTONE_ARG empty under the new `awk` parse. Record the result, either "no other emitter carries extra text" or the list.

3. gsd-tools CLI audit, against the installed 1.25.0. Record exit status and output shape for each item in the scratch notes, as rows in the shape of the v1.24.0 audit table, with current file:line references.
   - Re-measure the manifest: diff `git -C ~/projects/oss/gsd-core show v1.24.0:docs/CLI-SURFACE-MANIFEST.json` against v1.25.0. Count verbs, `global.flags`, `global.rejected`, `undeclared`, and check whether `smart-entry` and `init.manager` are still undeclared.
   - Check that the five CLI commits named in the spec touch nothing this repository sends: #6712 `--pick` compact JSON (rg shows no `--pick` use under src/, tests/ or scripts/), #6713 review-lane plan without `--json` (tests/config_set_roundtrip.rs sends none), #6542 `state prune --keep-recent`, #6278/#6289 dotted `frontmatter set` refusal, `commit --files-removed`.
   - Run `rg -n 'gsd-tools|"query"|ORACLE_VERB|ACK_VERB|run_gsd_tools|smart-entry|config-set|runtime-identity|review-lane' src tests scripts` and make sure every invocation it finds has a row. The v1.24.0 table missed `audit-open acknowledge` (src/ui/screens/owner_actions.rs ACK_VERB) and the oracle verbs `audit-uat`, `audit-open` and `init.verify-work` in tests/owner_*.rs, so add them.
   - Run each product invocation by hand in a temp project: `smart-entry --json`, `config-set <key> <value>` and `config-set <key> null`, `config-set-model-profile <profile>`, `audit-open acknowledge` with the argv shape owner_actions.rs builds, and `runtime-identity --raw`. Also run the `--version` PATH probe (expected: rejected verb).
   - Run every gsd-tools-backed test with the opt-out unset, `--nocapture`, output redirected to a log file: config_set_roundtrip (including review_prompt_cap_replica_agrees_with_review_lane_plan), owner_settle_oracle, owner_audit_conformance, owner_open_conformance and owner_acknowledge_roundtrip. A test that fails on an upstream change is fixed here, in that test or in the product code it pins. Add any newly touched file to files_modified and record the fix as I-fpz-4. If nothing needed fixing, record that.
   - Check the CLI command surface: `git -C ~/projects/oss/gsd-core diff --stat v1.24.0 v1.25.0 -- commands/gsd` gives the file count and the changed argument-hint lines. Confirm that every slash flag this app emits (`--gaps`, `--gaps-only`, `--next`, `--advanced`, `--backlog`, `--ws`, `--role`) is still present at v1.25.0.
   - Check the memory-tracked verb `uat.record-result` (#6390): grep the v1.25.0 manifest. If absent, settle keeps the LLM route.

4. Commit path-scoped: `git commit -- tests/owner_settle_oracle.rs src/ui/screens/owner_settle.rs src/ui/screens/settle_popup.rs`, plus any file a step-3 fix touched. Message: `fix(owner): settle follows verify-work's v1.25.0 first-token argument parse (#6684)`.
  </action>
  <verify>
    <automated>env -u GSD_META_MANAGER_ALLOW_MISSING_ORACLE rtk bypass cargo test --locked --no-fail-fast --test owner_settle_oracle --test owner_audit_conformance --test owner_open_conformance --test owner_acknowledge_roundtrip --test config_set_roundtrip -- --nocapture > "${TMPDIR:-/tmp}/fpz-oracles.log" 2>&1; echo "exit=$?"   (exit=0; then `grep -c SKIP "${TMPDIR:-/tmp}/fpz-oracles.log"` [EXPECT==0] and `grep -c '^test result: ok' "${TMPDIR:-/tmp}/fpz-oracles.log"` [EXPECT==5])</automated>
    <automated>rtk bypass cargo test --locked --lib owner_settle settle_popup (all pass)</automated>
    <automated>grep -c '_GSD_TXT=' tests/owner_settle_oracle.rs [HEAD=0 EXPECT>=1]; grep -c 'phase argument' src/ui/screens/owner_settle.rs [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>The settle oracle pins and passes against the installed 1.25.0. Every settle instruction carries the notice sentence. Every gsd-tools invocation and test oracle has a measured row in the scratch notes. The manifest diff, the #6684 emitter audit and the #6390 check are recorded, and the commit has landed.</done>
</task>

<task type="auto">
  <name>Task 3: Rewrite docs/GSD-CORE-SYNC.md for v1.25.0 and run the full suites</name>
  <files>docs/GSD-CORE-SYNC.md</files>
  <read_first>
    - docs/GSD-CORE-SYNC.md as it stands after fpx and fpy: header and history paragraph, "How to re-measure", the whole v1.24.0 delta (the shape to follow), `## Secret-bearing keys`, `## Modelled` opening, `## Next sync` in full (every item, including the "What remains" and "Remaining (accepted)" paragraphs of items 10 and 11)
    - Both sibling SUMMARYs and Task 1-2 scratch notes
    - src/ui/screens/detail.rs the_sync_record_names_every_modelled_key_and_the_measured_baseline (20278), the_readme_compatibility_note_names_the_synced_baseline (20351), the_resync_covers_every_key_the_drift_measurement_found (20388), the_sync_record_names_every_secret_key_and_exemption (20921); src/state_reader/config_json.rs the_gsd_core_sync_baseline_is_recorded (2642)
  </read_first>
  <action>
1. Header and history.
   - Lines 3-6 name gsd-core `v1.25.0`: the sha from `git -C ~/projects/oss/gsd-core rev-parse v1.25.0^{commit}` (planning measured `5365a9354b15c454167748b730aa17e7079d4d76`), `package.json` 1.25.0, tagged 2026-12-12, synced on the execution date, oracle pin `1.25.0` the latest on npm.
   - The constants table reads 1.25.0 / v1.25.0 / 1.25.0. If fpx already moved it, keep fpx's text.
   - Append one sentence group to the history paragraph. The v1.25.0 sync was three quick tasks:
     - 261212-fpx: the config keys and baseline, from fpx's SUMMARY.
     - 261212-fpy: the .planning readers and session conventions, from fpy's SUMMARY.
     - 261212-fpz: the routing and gsd-tools audit, the settle parse and this record.
     It links to the new section anchor `#the-v1250-delta-quick-task-261212-fpz`.

2. "How to re-measure".
   - Set REF=v1.26.0 and PREV=v1.25.0.
   - Re-measure the "at the time of writing" parenthetical with `git -C ~/projects/oss/gsd-core describe --tags --always HEAD`, `branch --show-current` and `merge-base --is-ancestor v1.25.0 HEAD`. At planning it was `next` at `v1.24.0-112-gbc63f5476`, which does NOT contain the v1.25.0 tag. Say so plainly.
   - Extend the clone sentence: the v1.22.0 through v1.25.0 syncs needed no clone.

3. Write `## The v1.25.0 delta (quick task 261212-fpz)` directly before `## The v1.24.0 delta (quick task 261130-mh5)`, in that section's style.
   - Open with: measured on the execution date between `v1.24.0` and `v1.25.0` (sha), N commits (M merges), F files, v1.24.0 an ancestor, npm 1.25.0 latest with gitHead equal to the tag sha.
   - Then write eight numbered sub-blocks, one per sync area:
     1. Baseline: from fpx.
     2. Config keys: fpx's measurement table and its "how this build models the change", including the eight `autopause.*` keys with the four Global-only `*_command` keys, `git.commit_timeout_ms`, `webrouter_search` (not secret), the `skipCompactAgents` deprecation, the `review.models.*` default text, and the secret re-diff result.
     3. .planning formats: fpy areas a-e.
     4. Workflow and routing: Task 1, with I-fpz-1/2, and Task 2's #6684 settle port, with I-fpz-3.
     5. CLI verbs: the manifest diff and the full gsd-tools invocation audit table from Task 2, every row with current file:line and measured result, plus I-fpz-4.
     6. Agents, worktrees and sessions: fpy area f and the autopause records from fpy area d.
     7. Codex: fpy area g.
     8. TUI and docs: what fpx/fpy changed on screen and in README.
   - Each block is either "Ported" (upstream #, PR where known, the gsdmm quick task id and fix commit sha, decision ids) or a `**No gsdmm surface (I-fpz-N).**` block listing the upstream numbers with a reason per group. Groups to cover:
     - ADR-4908 / #6898 ProjectContext refactors and ratchets (#6930-#6937, #6897, #6045, #6046, #6047)
     - the secret-read guard and shell-reading fixes
     - Windows, WSL, Kimi and Windsurf installer fixes
     - CI-timeout budget updates (#4036) and test-seam / timer-free test changes (ADR-7174, #7148, #7155, #7158, #7167, #7170, #7179, #7184)
     - WebRouter MCP wiring (#7005), beyond the config key fpx modelled
     - review-lane and antigravity (#5491, #6482, #6488, #6474, #6235, #6237, #6713)
     - TDD gate fixes (#5181, #6641, #6700)
     - planner, verify and summary tooling
     - `/gsd-autopause` and `pause-work --request-now/--keep-session` (no emitter here; fpy's pending-record decision)
     - `/gsd-phase --insert --sibling` (no emitter; readers per fpy)
     - #6390 not shipped: settle keeps the LLM route
   - Record every inferred decision as `I-fpz-N` (and keep fpx/fpy's own `I-fpx-N` / `I-fpy-N` ids when quoting theirs). Each decision is marked INFERRED, with no human decision claimed.

4. Next sync: re-check every item and write the result into it.
   - Item 1 stays the recurring item. Retarget it to `REF=v1.26.0`, `PREV=v1.25.0` and add a "Done for v1.25.0" note:
     - the baseline (261212-fpx)
     - the secret re-diff result
     - `config_set_roundtrip` against 1.25.0 (result, and whether `parseConfigArgValue` / `DECIMAL_LITERAL` / the `project_code` exception / `GLOBAL_FLAGS` changed)
     - the `defaults.json` writer check: none at v1.25.0. `src/config.cts` writes it only in new-project's `defaultsRewrite`, present at v1.24.0 too, and `/gsd-autopause` writes nothing. `config_write.rs` stays.
     - the `context` decision: still contradictory, CONFIGURATION.md:204 versus `src/config.cts:1197-1198`. It stays pass-through, with the re-measured line numbers.
     - the `pre-tag-check --container` obligation, left to release.
   - Items 2, 3, 4, 7, 8, 9 and 10 stay Done. Re-check item 10's "Remaining (accepted)" list against the v1.25.0 config-loader diff and note any change.
   - Items 5 and 6 stay open; say v1.25.0 does not resolve them.
   - Item 11's "What remains": re-check whether v1.25.0's `/gsd-resume-work` or the autopause SessionStart(clear) resume hook (hooks/gsd-resume-hook.js, ADR-7025) resumes another session's session or claimed handoff from a session this app starts. Write the measured answer and keep or close the re-check accordingly.
   - Add item 12, a re-check only, owned by the next sync: whether gsd-core ships `uat.record-result` (#6390). If it does, settle moves to it.
   - Add item 13, a re-check only, owned by Phase 39 UAT: whether the #6684 notice sentence (I-fpz-3) keeps launched agents applying the settle instruction.

5. Run the issue-coverage gate in verify. Every upstream issue number of the non-merge commit subjects must appear in the new section. Then run the doc-pinning tests, then the full suites once (output to log files, rtk bypass, never piped through grep or tail): `cargo test --locked --no-fail-fast`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo fmt --check`. Sum the raw `test result:` lines from the log and report the totals in the SUMMARY.

6. Commit path-scoped: `git commit -- docs/GSD-CORE-SYNC.md`. Message: `docs(sync): record the gsd-core v1.25.0 delta (quick batch 261212-fpw)`. The body names fpx, fpy and fpz. Finish with a clean `git status` for the files this plan owns. Do not bump Cargo.toml, do not touch STATE.md's position, and do not tag, release or push.
  </action>
  <verify>
    <automated>set -o pipefail; sec=$(awk '/^## The v1\.25\.0 delta/{f=1;next} /^## The v1\.24\.0 delta/{f=0} f' docs/GSD-CORE-SYNC.md); ids=$(git -C ~/projects/oss/gsd-core log --no-merges --format=%s v1.24.0..v1.25.0 | sed -nE 's/^[^#]*(#[0-9]+).*/\1/p' | sort -u) && for n in $ids; do grep -qE "${n}([^0-9]|$)" <<<"$sec" || echo "MISSING $n"; done   (prints one MISSING line per uncovered issue number [HEAD=115 lines EXPECT==0 lines])</automated>
    <automated>grep -c '^## The v1.25.0 delta (quick task 261212-fpz)' docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT==1]; grep -c '^REF=v1.26.0 ' docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT==1]; grep -c '^PREV=v1.25.0 ' docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT==1]; grep -c '5365a9354b15c454167748b730aa17e7079d4d76' docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT>=1]; grep -c 'I-fpz-' docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT>=4]</automated>
    <automated>rtk bypass cargo test --locked --lib -- the_sync_record_names_every_modelled_key_and_the_measured_baseline the_readme_compatibility_note_names_the_synced_baseline the_resync_covers_every_key_the_drift_measurement_found the_sync_record_names_every_secret_key_and_exemption the_gsd_core_sync_baseline_is_recorded   (5 passed)</automated>
    <automated>rtk bypass cargo test --locked --no-fail-fast > "${TMPDIR:-/tmp}/fpz-full.log" 2>&1; echo "exit=$?"   (exit=0); rtk bypass cargo clippy --all-targets --locked -- -D warnings (exit 0); rtk bypass cargo fmt --check (exit 0)</automated>
  </verify>
  <done>The record names v1.25.0, covers areas 1-8 with every upstream issue number accounted for, and carries REF=v1.26.0 / PREV=v1.25.0 and a re-checked Next sync. The doc-pinning tests and the full suites, clippy and fmt are green. The commit has landed and git status is clean for this plan's files.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| upstream checkout and installed GSD -> this repo | git diffs, the installed workflows and gsd-tools output are read and transcribed into tests and docs |
| app -> launched agent session | the settle instruction is model input that steers what verify-work records |
| project .planning text -> TUI suggestions | STATUS text chooses which keyword suggestions are offered for tab-completion |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-fpz-01 | Tampering | owner_settle.rs instruction sentence | medium | mitigate | The new sentence is a fixed authored constant with no interpolated project or user text and no ASCII quote, so it cannot break either verify-work parse or smuggle a `--ws`. The existing `clean` path and caps tests stay green. |
| T-fpz-02 | Spoofing | keyword_suggestions milestone-terminal branch | low | mitigate | The branch emits only fixed literals (`/gsd-new-milestone`, `/gsd-extract-learnings`, `/gsd-quick`, `/gsd-progress`). STATUS text selects a branch but never reaches the suggestion string. |
| T-fpz-03 | Information disclosure | docs/GSD-CORE-SYNC.md | medium | mitigate | The record names key names, file:line references and measured shapes only. It never copies values from the user's `~/.gsd/defaults.json` or `.planning/config.json`, never an API key, and never an `autopause.*_command` string. The probe temp projects hold only fixture text. |
| T-fpz-04 | Repudiation | sync record accuracy | medium | mitigate | Every claim is re-measured at the tag. The issue-coverage gate proves each upstream number is accounted for, and the doc-pinning tests tie the record to the constants and rows. |
| T-fpz-05 | Denial of service | oracle test runs | low | accept | Node children run under the tests' existing budgets in temp trees. A hang fails the run rather than touching a real project. |
| T-fpz-06 | Tampering | ~/projects/oss/gsd-core and ~/.claude/gsd-core | high | mitigate | Both are read-only here: only `git show`, `diff`, `log`, `grep`, `rev-parse`, `describe` and `merge-base`, with no checkout or fetch. The installed GSD is executed, never edited. |
| T-fpz-SC | Tampering | npm/pip/cargo installs | high | accept | The plan installs no package. The npm-pinned oracle provisioning (`scripts/install-conformance-oracle.sh`) and `pre-tag-check.sh --container` are left to release, recorded in Next-sync item 1. |
</threat_model>

<verification>
- The settle and router oracle suites pass against the installed gsd-core 1.25.0, with no SKIP lines in `--nocapture` output.
- The issue-coverage gate prints 0.
- The five doc-pinning tests pass.
- `cargo test --locked --no-fail-fast`, clippy `-D warnings` and `fmt --check` are clean.
- `git status` is clean for this plan's files. Cargo.toml's version, STATE.md's position, the gsd-core checkout and the installed GSD are unchanged.
</verification>

<success_criteria>
- The router and keyword fallback follow v1.25.0 routing (#6176).
- Settle follows v1.25.0's first-token parse (#6684), and its instruction anticipates the notice.
- Every gsd-tools invocation has a measured v1.25.0 row.
- docs/GSD-CORE-SYNC.md is the v1.25.0 baseline: header, an eight-area delta naming all upstream issue numbers, REF=v1.26.0 / PREV=v1.25.0, and a re-checked Next sync with items 12 and 13 added.
- All decisions are recorded as I-fpz-N, INFERRED.
</success_criteria>

<output>
Create `.planning/quick/261212-fpz-audit-gsdmm-routing-and-gsd-tools-usage-against-gsd-core-v1/261212-fpz-SUMMARY.md` when done. It records:
- the re-measured values and any deviation from this plan's planning-time numbers
- I-fpz-1..N
- every pinned test whose expectation moved and why
- the oracle runs (conformance and owner oracles, no SKIP)
- the full-suite totals summed from raw `test result:` lines
- the release-time obligation to run `./scripts/pre-tag-check.sh --container vX.Y.Z` to certify the 1.25.0 oracle pin
- a note for the user that Phase 39's pending UAT should exercise one settle launch under gsd-core 1.25.0 (item 13)
</output>
