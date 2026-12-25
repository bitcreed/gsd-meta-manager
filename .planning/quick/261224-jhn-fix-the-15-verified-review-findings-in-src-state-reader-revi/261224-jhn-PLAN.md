---
quick_id: 261224-jhn
mode: quick-batch
phase: quick-261224-jhn
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/fence.rs
  - src/state_reader/mod.rs
  - src/state_reader/state_md.rs
  - src/state_reader/summary.rs
  - src/state_reader/disk_status.rs
  - src/state_reader/workstreams.rs
  - src/state_reader/owner_items/frontmatter.rs
  - src/state_reader/owner_items/context.rs
  - src/state_reader/owner_items/gate.rs
  - src/state_reader/owner_items/rules.rs
  - src/state_reader/owner_items/handoff.rs
  - src/app.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/render_escape_guard.rs
  - tests/state_reader_test.rs
  - tests/owner_digest.rs
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15] # the findings of review set 21, no ROADMAP ids
must_haves:
  truths:
    - "F1: a bare `current_phase: 15.10` is phase 15.10 on the dashboard, and `milestone: 1.0` finds the `1.0` row of the Progress table."
    - "F2, F3, F4: STATE.md, a phase report, a UAT file and the inbox files open and close their frontmatter by one rule. A byte order mark or an empty last key no longer hides a status."
    - "F5: this repository's own STATE.md may name no phase without turning the suite red."
    - "F6, F7: a STATE.md that is there but cannot be read shows as unreadable with its reason; only a missing file counts as absent. An unreadable ROADMAP.md is logged."
    - "F8, F9: the phase label and the focused phase each have one rule in the code, the one the dashboard uses, and the tests check that one."
    - "F10, F11: the anchor check refuses anchors and aliases after a colon without a blank in a flow collection, and no longer refuses prose after an empty list."
    - "F12: a UAT or verification file with `updated: 2026-08-01` has that age, not the age of the checkout."
    - "F14: the milestone gate and the inbox list custom and bracket phases in roadmap order."
    - "F15: a HANDOFF.md with frontmatter shows its next action, not `---`."
  artifacts:
    - path: src/state_reader/fence.rs
      provides: "The one fence rule and the one parse step (newline, parse, one repair) for frontmatter"
      contains: "pub(super) fn locate"
    - path: src/state_reader/state_md.rs
      provides: "Numbers with their spelling, and a fault for a file that could not be read"
      contains: "FrontmatterFault"
    - path: src/state_reader/owner_items/context.rs
      provides: "One lookup of the Open Questions section"
      contains: "fn open_questions_body"
  key_links:
    - from: src/state_reader/state_md.rs
      to: src/state_reader/fence.rs
      via: "read_frontmatter and extract_frontmatter take block and value from it"
    - from: src/state_reader/disk_status.rs
      to: src/state_reader/fence.rs
      via: "verification_status_of and the line readers of the leading block"
    - from: src/state_reader/owner_items/frontmatter.rs
      to: src/state_reader/fence.rs
      via: "extract_with and fence_body; the anchor check runs between locate and parse"
    - from: src/state_reader/owner_items/rules.rs
      to: src/state_reader/phase_identity.rs
      via: "the group order compares phases with the project's IdentityContext::cmp"
---

<objective>
Fix the verified review findings on the state reader (review findings set 21): 15 findings, 12 Minor and 3 Nits. One of them is already covered.

Purpose: a STATE.md or a report that GSD can read is read here with the same values, and one that cannot be read says so.
Output: one frontmatter fence module, an honest unreadable marker, a tighter anchor check, roadmap order in the inbox, and two dead copies of rules fewer.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | bare decimals lose their spelling, `15.10` becomes `15.1` | 1 |
| F2 | Minor | three frontmatter fence locators disagree | 1 |
| F3 | Minor | an empty last key makes the whole STATE.md read as broken | 1 |
| F4 | Minor | a STATE.md with a byte order mark reads as having no frontmatter | 1 |
| F5 | Minor | the test on this repository's own STATE.md fails between milestones | 1 |
| F6 | Minor | a STATE.md that cannot be read is shown as absent | 1 |
| F7 | Minor | STATE.md and ROADMAP.md bypass the guarded reader | covered, see `sibling_items` |
| F8 | Minor | `ProjectState.current_phase` and `.current_plan` are read only by tests | 3 |
| F9 | Minor | the numeric focus functions are dead in production | 3 |
| F10 | Minor | the anchor check misses anchors after a colon without a blank | 2 |
| F11 | Minor | an empty flow list leaks flow depth, later prose is refused | 2 |
| F12 | Minor | `updated:` with a bare date is ignored | 2 |
| F13 | Nit | the Open Questions lookup is written twice | 2 |
| F14 | Nit | the milestone gate sorts custom and bracket phases as text | 2 |
| F15 | Nit | a HANDOFF.md with frontmatter gets `---` as its next action | 2 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/state_reader/summary.rs
@src/state_reader/owner_items/frontmatter.rs
@src/state_reader/owner_items/gate.rs

Read the rest by function, with grep and a line range. `disk_status.rs` has over 5,000 lines, `mod.rs`, `state_md.rs`, `workstreams.rs` and `rules.rs` 1,300 to 3,500, `app.rs` and `detail.rs` far more.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261223-oac` covers F7: every read the finding names goes through `disk_status::read_text_file` or `read_document`. Check that no plain `read_to_string` of a project file is left in `src/state_reader` outside tests, and name F7 in the SUMMARY as covered. Its remainder, the marker and the log line for a refused file, is F6 here. If `read_document` is missing, stop and report it.
- `261223-oak` rewrites `plan_depends_on`, adds `leading_frontmatter_scalar` and changes the comment rule in disk_status.rs. Build on what is there. If it has added another reader that opens the block with the trimmed first line, F2 applies to it too.
- `261223-oaj` gives backlog.rs a frontmatter rule of its own. It stays, see `decisions`.
- `261224-09a` and `261224-09g` change rules.rs, handoff.rs and scan.rs. Take the order rule and `parse_markdown` as they stand after them.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhl` removes one sentence in the docs of disk_status.rs. `261224-jhk` changes phase_identity.rs and driver_frontmatter.rs; this item reads both and changes neither.
- `261224-jhg`, `-jhh`, `-jhi` and `-jhj` change app.rs, `-jhh` and `-jhi` detail.rs. Here only doc comments change in both, and in app.rs the module's tests if one of them sets a removed field.
- `261224-jho` adds a state for Preferences to render_escape_guard.rs; here two field lines of a `ProjectState` literal go.
- Four siblings change other lines of docs/ARCHITECTURE.md; here the file tree gets one line.
</sibling_items>

<planner_findings>
Checked at 73942a76 plus the outcome of 261223-oac, by reading. All findings but F7 apply. Where the code adds something to the review's text:

1. F2: a fourth and fifth copy exist. `leading_frontmatter_value`, `leading_frontmatter_nested_value` and `plan_depends_on` open the block with the trimmed first line, as `leading_block` does. They read an unclosed block to the end of the file; that stays.
2. F2: `yaml_fault_position` computes the block's start from the pointers, so the body must stay a slice of the content. After a byte order mark or blank lines are skipped, the slice still points into the original text.
3. F3: with the added newline, the parser reports an error at the end of the block one line further down, at column 1 of a line that is not in the block. `a_reported_line_is_translated_from_the_body_to_the_file` expects line 2 for `status: [unclosed`, and `a_position_beyond_the_blocks_own_line_count_is_dropped_not_clamped` drops what lies outside. So a position on the line right after the block has to become the end of its last line first.
4. F2: `serde_yml` accepts a duplicate key; `test_repairable_and_duplicate_key_blocks_stay_passed` pins that. The last one wins, so F1 has to take the last line too.
5. F2: `parse_driver_frontmatter` calls `extract_frontmatter`. For an empty block it now answers with a schema error instead of `NoFrontmatter`. No test pins the old answer.
6. F6: `FrontmatterFault::describe` holds the only exhaustive match on the enum, and the detail tab prints its text. `status --json` carries only `state_md_unreadable`. Neither needs another change.
7. F8: `is_milestone_terminal` and `is_all_phases_complete` have other callers and stay. `stopped_at` and `StateFrontmatter.current_plan` mirror the file and stay as fields.
8. F8: `test_all_phases_complete_is_intermediate` pins `All phases complete`, a label nobody sees; the screen shows `v1.5.0 Complete`. The status side is covered by the test of `classify_status`.
9. F14: `IdentityContext::cmp` gives the same order as today for numeric projects: number order, then non-numeric ids by text.
10. F11: the verification and debug readers treat `Err` as unreadable, so a wrong refusal there is visible, unlike the doc comment says.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F2: blank lines in front of the opening `---` stay accepted for STATE.md, and only there. GSD does not accept them, but a file that reads today would otherwise turn to `unknown` without a marker. A test pins it.
- F2: everything else follows gsd-core's `locateFrontmatterFence`. An opening `---` with trailing blanks and an indented closing `---` no longer count, `---foo` closes nothing, and a line of four or more dashes closes only a block that has no exact closer.
- F2: `extract_frontmatter` answers an empty block with an empty text instead of nothing.
- F2: the fence scans in `backlog.rs`, `oneoff/todos.rs`, `driverctl/counters.rs` and `driver/direction.rs` are outside the finding. Name them in the SUMMARY, change nothing.
- F1: only `current_phase`, `current_plan` and `milestone` take the source text, as the finding says.
- F5: the assertion on the current phase goes entirely. GSD writes more than one status without these keys, so a list of exceptions would break again.
- F6: a STATE.md refused by the guarded reader (not a regular file, over the size limit, not UTF-8, no permission) is unreadable without a position.
- F14: all groups are compared with the identity of the project itself, also those of workstreams. One comparison for all pairs keeps the order total.
- F8, F14, F2 and F6 change the public API or JSON order of a published crate; note them for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". Describe F10 as what the check covers, without a measured cost or a sample file. US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` in the background; the wait can outlast the Bash timeout. Use the notification, never a fixed sleep. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- A code comment says what holds now and why; no history, task or finding numbers. Trim an old comment only where you change the code, after checking that no test looks for its text.
- Tests use temp folders only, never the user's real config or his registered projects.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never pkill or killall by pattern, never restart live services, never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- Names the gates below count to zero; the actions have to name what goes. -->
<!-- planner-discipline-allow: locate_fence -->
<!-- planner-discipline-allow: LeadingBlock -->
<!-- planner-discipline-allow: frontmatter_block_parses -->
<!-- planner-discipline-allow: order_key -->
<!-- planner-discipline-allow: focus_phase_number -->
<!-- planner-discipline-allow: live_claim_phase -->
<!-- planner-discipline-allow: real_unfinished_phase -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: One frontmatter fence, values as written, and an honest unreadable marker (F1, F2, F3, F4, F5, F6)</name>
  <files>src/state_reader/fence.rs, src/state_reader/mod.rs, src/state_reader/state_md.rs, src/state_reader/disk_status.rs, src/state_reader/summary.rs, src/state_reader/owner_items/frontmatter.rs, tests/state_reader_test.rs, docs/ARCHITECTURE.md</files>
  <precondition>`disk_status::read_document` exists (item 261223-oac is merged).</precondition>
  <behavior>
    Tracer, first and alone, in tests/state_reader_test.rs through `parse_project_state` on a temp project: STATE.md starts with a byte order mark and ends its block in an empty `milestone:`. Status and phase arrive and nothing is marked unreadable. Fails today.
    fence.rs:
    - the fence tests of owner_items/frontmatter.rs move here unchanged. New: the offset behind the closing line, for LF, CRLF, an empty block, and a closing line that ends the file without a newline.
    state_md.rs:
    - an empty last key, at top level and as `percent:` inside `progress:`, reads as `Parsed` with the other values. Fails today.
    - a byte order mark gives the same values as without it, and a fault in such a file still names the right file line. Fails today.
    - two blank lines before the opening `---` stay accepted, also after a byte order mark; the existing line test for a position with leading blanks passes unchanged.
    - `---foo` inside the block does not close it. Fails today.
    - `extract_frontmatter("---\n---\n")` is an empty text; `an_empty_frontmatter_block_is_empty_not_broken` passes without its special case.
    - `current_phase: 15.10`, `current_plan: 05` and `milestone: 1.0` keep their spelling, also with a comment behind them and with CRLF; `"15.10"` in quotes is unchanged; of two `current_phase` lines the last counts; `milestone: 1e3` keeps the number's own text. The first group fails today.
    disk_status.rs:
    - a report with `status: passed` and an empty last `gaps:` is passed. One with a byte order mark is passed, and a UAT file with one gives its status. All fail today.
    - `UNPARSEABLE_BLOCKS`, the CRLF, the unterminated, the empty-block and the duplicate-key tests pass with their present expectations.
    - `leading_frontmatter_value` and `plan_depends_on` still read an unclosed block to the end.
    End to end in tests/state_reader_test.rs: with Phase 15.1 and Phase 15.10 in the roadmap, `current_phase: 15.10` makes 15.10 the active phase. With `milestone: 1.0` the counts of the `1.0` row of the Progress table arrive. Both fail today.
    summary.rs, for the early row and the full parse:
    - STATE.md with one invalid UTF-8 byte, and a folder of that name: `state_md_unreadable`, the new fault, no position, and `format_phase_display` gives the unreadable label. Fails today.
    - no STATE.md, a project without `.planning` and a missing folder: not unreadable, labels as today.
    - an unreadable ROADMAP.md leaves the counts of STATE.md in place.
  </behavior>
  <action>
Start with the tracer: fence.rs and STATE.md on it, then commit. The rest builds on it.

F2: create fence.rs as a private module of state_reader, with items visible to the state reader only. Move `Fence`, `locate_fence` and `only_blanks` from owner_items/frontmatter.rs, under the name `locate`, logic unchanged. `Fence` also gets the offset right behind the closing line, which Task 2 uses. Add `parse`: it takes a block body, appends a newline, parses to `serde_yml::Value`, and after a failure tries once more with `repair_frontmatter_block`. It returns the value with the repaired line numbers, or the first error. The module doc names gsd-core's `locateFrontmatterFence` as the rule it follows and says why the newline is added. `repair_frontmatter_block` and its helpers stay in state_md.rs. Add the file to the tree in docs/ARCHITECTURE.md.

F2, F3 and F4 in state_md.rs: one private helper skips one byte order mark and leading white space, then calls `locate`. `extract_frontmatter` and `read_frontmatter` use it, and the special case for the empty block goes. The body stays a slice of the original content. `read_frontmatter` gets its value from `parse`. Before it asks `yaml_fault_position`, an error position on the line right behind the block becomes the end of the block's last line; `file_relative_position` and its drop rule do not change. Then remove `frontmatter_block_parses`.

F2, F3 and F4 in disk_status.rs: `verification_status_of` uses `locate` and `parse`; absent and unterminated stay missing, a closed block that does not parse stays unparseable. `leading_block` and `LeadingBlock` go, and what `test_leading_block_classification` checks moves to fence.rs. The three line readers take their lines from one helper that returns the lines of the block, or of the rest of the file when it never closes. Their docs no longer describe an opening rule of their own.

F2 in owner_items/frontmatter.rs: `extract_with` calls `locate`, then the anchor check on the body, then `parse`. `fence_body` uses `locate`. The module doc drops the sentence on why the other reader is not reused.

F1: `frontmatter_from_mapping` also gets the block text that was parsed, the repaired one after a repair. For the three keys, when the parsed value is a number, take the text from the last line that starts with the key and a colon at column zero: the first token behind the colon, with nothing or a comment after it. Use it only when it consists of digits and dots and parses to the same number. Otherwise the number's own text stands.

F5: drop the assertion on the current phase from `the_real_planning_state_md_of_this_repository_parses`. That the block parses and has a status stays.

F6: `FrontmatterFault` gets a variant for a file that could not be read, with the text `the file could not be read`. In `read_documents` match on the result of `read_document`. `ErrorKind::NotFound` is absent. Any other error on a project whose presence is `Present` is logged with `tracing::warn!`, path and error, and sets `state_md_unreadable` and the fault. For ROADMAP.md every error but `NotFound` is logged in the same way. The docs of the enum, `state_md_unreadable` and `state_md_fault` say that they cover both cases.

Commits: `fix(state-reader)` for the tracer, then one for F1, one for the rest of F2 to F4 with F5, one for F6.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: app:: driver::router ui::screens::detail</automated>
    <automated>heavy cargo test --test state_reader_test --test status_cli --test next_cli --test driver_router_table --test driver_router_conformance --test driverctl_frontmatter --test owner_audit_conformance</automated>
    <automated>rtk bypass awk '/fn locate_fence|enum LeadingBlock|fn frontmatter_block_parses/{n++} END{print n+0}' src/state_reader/state_md.rs src/state_reader/disk_status.rs src/state_reader/owner_items/frontmatter.rs # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass awk '/map\(str::trim\) != Some\("---"\)/{n++} END{print n+0}' src/state_reader/disk_status.rs # [HEAD=4 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>One function decides where frontmatter starts and ends for STATE.md, phase reports, UAT files, plans and inbox files. The empty last key, the byte order mark and the bare decimal read as gsd-core reads them. An unreadable STATE.md is marked in the list and names its reason in the detail tab, and a missing one is not marked.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The inbox readers refuse, date, order and label correctly (F10, F11, F12, F13, F14, F15)</name>
  <files>src/state_reader/owner_items/frontmatter.rs, src/state_reader/owner_items/context.rs, src/state_reader/owner_items/gate.rs, src/state_reader/owner_items/rules.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/mod.rs, tests/owner_digest.rs</files>
  <behavior>
    owner_items/frontmatter.rs:
    - `an_anchor_or_alias_refuses_the_whole_block` also holds `{"k":*a}`, `{"k":&a 1}` and a flow list as key with the alias directly behind the colon. Fails today. `[http://x, y]` is not refused.
    - `prose_with_indicator_characters_is_not_an_anchor` also holds `gaps: []`, `gaps: {}` and a list whose `]` stands on its own line, each followed by `note: see foo, *bar* now`. Fails today. An alias inside a list after such an empty list is still refused.
    - `updated` reads an RFC 3339 time and a bare date, the latter as midnight UTC, and gives nothing for other text. The bare date fails today. The test `updated_parses_rfc_3339_only` gets a name that fits.
    context.rs: the present tests of both callers pass unchanged. `open_questions_body` gives nothing for a missing section, an empty one and one that says `none`.
    gate.rs and rules.rs:
    - a custom project that declares SETUP before AUTH lists them in that order, in the gate line and as inbox groups. A bracket project lists `GSD.02-99` before `GSD.02-100`. Both fail today.
    - `phases_come_out_in_numeric_order_once_each` and `groups_sort_by_scope_lane_phase_then_file_and_items_by_test` pass unchanged. Groups without a phase keep their place.
    handoff.rs and mod.rs:
    - HANDOFF.md with a closed block, a heading and `Resume at step 3` gives that line, as next action in the inbox and as pause context of the project. Fails today.
    - a file with only a frontmatter block still pauses the project, without a context. A file with an unclosed block, and one without a block, read as today.
  </behavior>
  <action>
F10 and F11 in `refuses_anchors`: inside a flow collection a colon always starts a node, with or without a blank behind it. The closing brackets lower the depth also where a node could start, and after them no node starts. The doc comment states the colon rule, and that a refusal makes `extract_checked` and `extract_strict` report an unreadable block, so refusing too much is visible.

F12: `updated` returns the text of the key through `moment`, and its doc names both forms.

F13: add `open_questions_body` to context.rs. It finds the section, returns its untrimmed body, and nothing when the section is absent, empty or says `none`. `derive_open_questions` and `top_level_entries` both use it. Leave the three cached reads as they are.

F14: `closes_after` sorts with `state.identity.cmp`; `sorted` takes the comparison or the identity as an argument, and `order_key` goes. In rules.rs `sort_key` becomes a comparison of two groups with the present order of criteria: scope, rank, lane, then the phase by the identity of the project, then the phase text, then the file. Its caller in `build_digest_with` passes the project's own identity for all groups. Check the expected orders in tests/owner_digest.rs; one may change only for a custom or bracket project, and only as the finding says.

F15: next to `detect_handoff` in mod.rs add one helper, visible to the state reader's child modules, that skips a closed leading block by the offset of `Fence` and returns the first line that is neither empty nor a heading. `detect_handoff` and `parse_markdown` both use it, each with its own trimming and limits as before.

Commits: `fix(inbox)` for F10 and F11, one for F12 and F14, one for F15, and `refactor(inbox)` for F13.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: inbox</automated>
    <automated>heavy cargo test --test owner_digest --test owner_open_conformance --test owner_audit_conformance --test inbox_cli --test state_reader_test</automated>
    <automated>rtk bypass awk '/order_key/{n++} END{print n+0}' src/state_reader/owner_items/gate.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass awk '/collect_section\(/{n++} END{print n+0}' src/state_reader/owner_items/context.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>The anchor check refuses the new shapes before any parse and lets prose after an empty list through. Bare dates count, phases come in roadmap order, and a hand-over with frontmatter shows its first real line in both places. The two conformance suites still agree with the installed gsd-core, with the oracle present and not skipped.</done>
</task>

<task type="auto">
  <name>Task 3: Remove the second label rule and the second focus rule (F8, F9)</name>
  <files>src/state_reader/mod.rs, src/state_reader/summary.rs, src/state_reader/workstreams.rs, src/app.rs, src/ui/screens/detail.rs, src/ui/screens/render_escape_guard.rs, tests/state_reader_test.rs</files>
  <action>
F8: first grep `src` and `tests` for reads of `ProjectState.current_phase` and `.current_plan` outside tests. If there is one, stop at this finding and report it. Otherwise remove both fields, the derivation in `read_documents` with its comment, and the two lines in the struct literal of render_escape_guard.rs. Doc links to the removed field, for example at `state_md_phase_number`, name what the reader needs instead.

Point the tests in mod.rs and tests/state_reader_test.rs that assert the two fields at `format_phase_display`, with the literal label the dashboard shows. Expected from reading: the phase name where the file has one, a numbered label such as `P14: ...` where it has only a number, `v1.5.0 Complete` for a finished milestone, and a leading `~ ` for a file repaired in memory. Where the shown label differs from the old expectation, compare it with the rules in `document_phase_display`. If they produce it, take it over and name it in the SUMMARY; if not, it is a bug to report. For `a_quoted_null_current_phase_draws_no_phase_null_label` the point stays that no label contains `null`. `test_all_phases_complete_is_intermediate` goes if the test of `classify_status` covers the status, as read; otherwise it asserts the category. An assertion on `current_plan` moves to `StateFrontmatter.current_plan` where the test is about reading the key, else it goes.

F9: delete `focus_phase_number`, `live_claim_phase` and `real_unfinished_phase` in workstreams.rs. What their docs say about the reasons for the ranking and the lifetime of a claim moves to the id versions. Their tests call `focus_phase_id` with literal ids as expectation. `focus_phase_id_equals_the_number_focus_for_numeric_workstreams` becomes a table of literal ids for both workstreams at each of its instants, with a name that fits. No test case is dropped. Remove imports that fall unused. The docs of `format_workstream_display` in app.rs and `roadmap_model_for` in detail.rs link to `focus_phase_id`.

Commits: `refactor(state-reader)`, one per finding.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: app:: ui::screens::detail ui::screens::normal ui::screens::render_escape_guard</automated>
    <automated>heavy cargo test --test state_reader_test --test status_cli --test next_cli --test ui_thread_blocking_guard --test async_blocking_guard</automated>
    <automated>rtk bypass awk '/focus_phase_number/{n++} END{print n+0}' src/state_reader/workstreams.rs src/app.rs src/ui/screens/detail.rs # [HEAD=21 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass awk '/^    pub current_(phase|plan): String/{n++} END{print n+0}' src/state_reader/mod.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass awk '/fn (focus_phase_number|live_claim_phase|real_unfinished_phase)\(/{n++} END{print n+0}' src/state_reader/workstreams.rs # [HEAD=3 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The label rule lives only in app.rs and the focus rule only in the id functions. Every former test of the removed copies now checks what the dashboard shows or uses, or is named in the SUMMARY with the reason it went.</done>
</task>

</tasks>

<threat_model>
ASVS level 1, block on high. The files read here belong to registered projects, whose content may come from other people.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files to parser | STATE.md, ROADMAP.md, reports, UAT and hand-over files are untrusted text |
| parsed values to terminal | names, labels and next actions are drawn on the dashboard |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhn-01 | D | anchor expansion while parsing an inbox file | medium | mitigate | `refuses_anchors` covers the colon without a blank and still runs before `parse`, also before the repair attempt (Task 2) |
| T-jhn-02 | T | a report header that is damaged reads as passed after the move to one fence | high | mitigate | absent, unterminated and unparseable keep their results in `verification_status_of` and `extract_strict`; the existing tests and the conformance suites hold them (Task 1) |
| T-jhn-03 | S | a refused STATE.md looks like a project without one | low | mitigate | every error but `NotFound` sets the marker and is logged (Task 1) |
| T-jhn-04 | D | special or oversized files at STATE.md or ROADMAP.md | medium | mitigate | the reads stay on `read_document`; no plain read is added (Task 1, with 261223-oac) |
| T-jhn-05 | T | the next action behind a frontmatter block carries terminal controls | low | mitigate | the shared helper only picks the line; both callers keep their present sanitizing and length limits (Task 2) |
| T-jhn-06 | I | the log line for an unreadable file | low | accept | it holds the path and the system's error text, no file content |
| T-jhn-SC | T | cargo installs | low | accept | no dependency is added or updated |
</threat_model>

<verification>
Once, after the last task:

- `heavy cargo clippy --locked --all-targets -- -D warnings`
- `cargo fmt --check`
- `git status --short` is empty, and `git diff --stat` against the base lists only files of `files_modified`.
</verification>

<success_criteria>
- F1 to F6 and F8 to F15 are fixed or skipped with a reason; F7 is confirmed as covered by 261223-oac.
- Every test marked "fails today" was seen failing, and its assertion stands in the SUMMARY.
- The conformance tests against the installed gsd-core pass and were not skipped.
- No expectation of an existing test changed without its name and reason in the SUMMARY.
</success_criteria>

<output>
Create `.planning/quick/261224-jhn-fix-the-15-verified-review-findings-in-src-state-reader-revi/261224-jhn-SUMMARY.md` with `status: complete` in its frontmatter, one row per finding, the decisions, the changed expectations and the public API changes. Leave it uncommitted for the coordinator.
</output>
