---
quick_id: 261201-nhd
mode: quick
phase: quick-261201-nhd
plan: 01
type: execute
wave: 2
depends_on: ["261201-nhc"]
files_modified:
  - src/inbox.rs
  - src/state_reader/owner_items/mod.rs
  - src/ui/screens/owner_block.rs
  - src/ui/screens/owner_actions.rs
  - src/ui/screens/inbox.rs
  - src/ui/screens/detail.rs
  - tests/inbox_cli.rs
  - docs/SCRIPTING.md
autonomous: true
requirements: [QUICK-261201-nhd]

must_haves:
  truths:
    - "On a fresh copy of the `bracket-ids` fixture registered as `brk`, every text view of `inbox` (the digest, `--lane test`, `brk`, `--all`) names the phases `ph [GSD.02] 05` and `ph [GSD.01] 05`, and no line holds `ph GSD.01-` or `ph GSD.02-`."
    - "The `closes after` line of the `brk` and `--all` views reads `not built ph [GSD.02] 03 [GSD.02] 05`, the form the TUI Owner header draws. The digest line, 83 cells with display forms, falls back to its counts rung (`not built 2`). `GSD.02-03` appears in no text view."
    - "The command column keeps the spelling gsd-core accepts (`/gsd-verify-work 05`, `/gsd-verify-work GSD.01-05`), and no command holds `[`. A malformed id (`GSD.2-07-bad`) is drawn as it reads."
    - "The TUI `y` copy of a bracket group (Owner block in project detail, the Inbox tab, Old debt) names `ph [GSD.02] 05` and is a contiguous run of what `inbox` prints for the same project."
    - "`inbox --json` is unchanged. The src/inbox.rs region from `pub fn closes_after_json` to the `Plain checklist` banner is byte-identical to BASE. Groups keep `phase: GSD.02-05` plus `display_id`, and `closes_after` and `next_actions` keep canonical keys."
    - "Numeric and custom text is unchanged: tests/fixtures/owner_golden is untouched, every golden test passes, and a custom id still prints as `ph AUTH`."
    - "`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` pass, and `git status` is clean."
  artifacts:
    - path: src/inbox.rs
      provides: "the text renderers take the project's PhaseIdConvention and draw a bracket phase by its display form; the closes-after line and the digest project line render digest.display_gate()"
      contains: "PhaseIdConvention"
    - path: src/state_reader/owner_items/mod.rs
      provides: "OwnerDigest::display_gate, moved out of owner_block so the CLI and the TUI share one gate mapping"
      contains: "pub fn display_gate("
    - path: tests/inbox_cli.rs
      provides: "the end-to-end bracket test over the four text views and the JSON keys"
      contains: "fn inbox_text_names_a_bracket_phase_by_its_display_form"
  key_links:
    - from: src/inbox.rs
      to: src/state_reader/phase_identity.rs
      via: "the text phase cell renders phase_identity::display_for(convention, &group.phase) and falls back to the id"
      pattern: "display_for"
    - from: src/ui/screens/owner_actions.rs
      to: src/inbox.rs
      via: "copy_text, copy_entry_text and old_debt_text pass the digest's phase_convention into group_checklist, entry_checklist and old_debt_checklist"
      pattern: "phase_convention"
    - from: src/ui/screens/owner_block.rs
      to: src/state_reader/owner_items/mod.rs
      via: "the Owner header renders digest.display_gate()"
      pattern: "display_gate()"
---

<objective>
`gsd-meta-manager inbox` text output names a bracket phase (`phase_id_convention: "bracket"`) by its display form, the way the TUI does, instead of the canonical key: `ph [GSD.02] 05`, not `ph GSD.02-05`. Every text view changes: the digest (NEXT rows and the project line), `--lane`, `inbox ALIAS` and `--all`. The change covers the group and collapsed phase cells and the `closes after` phase lists. `--json` keeps every key and value (`phase` stays the qualified key, and `display_id` already exists beside it, 40 D-18).

Purpose: phase 40 drew bracket ids in the TUI only (D-17). Its review skipped the CLI text (40-REVIEW-FIX.md "Skipped Issues", IN-01). The user now asks for the CLI text to match, with the display form of sibling item 261201-nhc. This plan reverses that skip at the user's request. D-18's JSON contract is unchanged.

Planner groundwork (master f0b4e33b, debug binary):
- Fresh copy of `tests/fixtures/owner/bracket-ids` as `brk`. Today the `--all` view prints `brk  ph GSD.02-05  Real work  1 check  0 d  /gsd-verify-work 05` and `brk  ph GSD.01-05  Old work ... /gsd-verify-work GSD.01-05`, the `--lane test` and digest NEXT rows carry the same `ph GSD.0x-05` cells, and the `closes after` line reads `not built ph GSD.02-03 GSD.02-05`. The TUI draws `ph [GSD.02] 05` in the Owner cell (`owner_block::phase_text`) and `not built ph [GSD.02] 03 [GSD.02] 05` in the Owner header (`owner_block` `display_gate`).
- The digest project line `  brk · v2.0 closes after: not built ph [GSD.02] 03 [GSD.02] 05 · elsewhere: test 5` is 83 cells, over `DIGEST_PROJECT_MAX_CELLS` (80). The line ladder in `project_line` therefore drops to `ClauseForm::CountsOnly` (`not built 2`), which is correct existing behavior. The canonical form is 79 cells today.
- `display_for` returns `None` for a key that is not canonical (`GSD.2-07-bad`), so that row keeps its id.
- Bracket support is not released (last tag v2.6.0), so the bracket text form has no published contract yet.

Decisions (all inferred, `I-nhd-N`; record them in the SUMMARY):
- I-nhd-1: The text form is the TUI Owner cell's: the `ph ` word stays and the display id replaces the key (`ph [GSD.02] 05`, `ph market/[GSD.02] 05` with a workstream, `ph [GSD.01] 05 (v1.0)` archived). 261201-nhc drops only the glued `P` of `P{id}` labels, and its brief accepts `ph PRODUCT-BOUNDA…`. Custom and numeric ids are unchanged.
- I-nhd-2: The `closes after` phase lists are inbox text too, so they use the display form. `display_gate` moves from owner_block.rs to `OwnerDigest::display_gate` so the CLI and the TUI header share one mapping.
- I-nhd-3: Display only (T-40-06). The command column, sort keys (`phase_key(&group.phase)`), row identity and JSON stay canonical.
- I-nhd-4: The TUI `y` copy follows. By contract it is the printed text (37 D-09, 38 D-08), so it now matches the TUI rows too.
- I-nhd-5: The convention is threaded as an explicit `PhaseIdConvention` argument, not stored on `OwnerGroup`, the way phase 40 built `OwnerDigest::display_id`. The compiler then finds every caller.
- I-nhd-6: docs/SCRIPTING.md gets one sentence, because it advertises `--all` as the stable plain format scripts parse.

Output: the bracket display form in all four `inbox` text views and the matching TUI copy text, an end-to-end CLI test, unit tests for the copy and collapsed paths, and one docs/SCRIPTING.md sentence.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@.planning/STATE.md (frontmatter and Current Position only)
@./CLAUDE.md
@src/inbox.rs (line numbers at f0b4e33b. JSON builders 82-318, not touched. `group_line` 458, `group_line_ext` 464-528 with the phase cell at 498-505, `push_section` 544, `group_checklist` 558, `old_debt_checklist` 572, `closes_after_clauses` 635, `push_closes_after` 686, `render_text` 719, `render_project` 868, `render_lanes` 982 (`collapsed_of_in` call 1026), `phase_cell` 1323-1341, `collapsed_of` 1344, `collapsed_of_in` 1350, `entry_line` 1509, `entry_checklist` 1529, `project_line` 1582, `render_digest` 1635 (NEXT rows 1648-1662). Tests from 1732: `an_unlabeled_single_entry_checklist_equals_the_group_checklist` 2193, `a_merged_entry_lists_its_files_and_labels_items` 2206, `entry_checklist_equals_group_checklist_on_the_golden_fixtures` 2266.)
@src/state_reader/owner_items/mod.rs (read 595-655 only: `LanePhases`, `ClosesAfter`, `OwnerDigest` with `phase_convention`, and `OwnerDigest::display_id`)
@src/state_reader/phase_identity.rs (read 505-535 only: `split_canonical` and `display_for`)
@src/ui/screens/owner_block.rs (read 1-30 for imports, 262-336 for `header_with` and `display_gate`, 415-430 for `display_phase` and `phase_text`, 1786-1790 for the `display_gate` call, and the bracket tests 3640-3755 with their `fixture_digest` and `test_group` helpers)
@src/ui/screens/owner_actions.rs (read 726-790: `copy_text`, `copy_entry_text`, `old_debt_text`. Tests: `group` helper 1204, `copy_text_equals_the_cli_checklist` about 2238-2270, plus calls at 2279 and 2294.)
@src/ui/screens/inbox.rs (read 2113-2150: `copy_groups` and `copy_key`. Test calls at 3538, 3601 and 5463.)
@src/ui/screens/detail.rs (read 2578-2610 only: `owner_copy`, where `digest` is in scope. Test calls about 41658 and 41731. 261201-nhc edits this file first, so line numbers may have shifted; grep for `owner_actions::copy_text`.)
@tests/inbox_cli.rs (helpers `fixture` 14, `registry` 21, `inbox_with` 40, `json` 58, `fresh_copy` 601, `fresh_copy_of` 628, `text_of` 1485; the bracket JSON test `a_bracket_group_adds_display_id_and_a_numeric_group_does_not` 1605)
@docs/SCRIPTING.md (read 190-200 only: the `inbox` text-view paragraph)
@.planning/phases/40-custom-and-bracket-phase-identity/40-REVIEW-FIX.md (the "Skipped Issues" section, which this item reverses)

Constraints from the coordinator:
- Work in the isolated worktree the coordinator gives you. A cold worktree build takes minutes; that is expected.
- 261201-nhc lands first. If it added a shared phase-label helper in phase_identity.rs, reuse it where it fits, but the inbox text must keep the `ph ` word (I-nhd-1).
- Do not edit `.planning/ROADMAP.md`, `.planning/STATE.md`, any phase 39 or 40 artifact, or docs/GSD-CORE-SYNC.md (siblings own the sync record).
- Never set `UPDATE_GOLDEN`. Numeric goldens must pass unchanged.
- Run any check that reads raw cargo or grep output through `rtk bypass` (the RTK hook strips lines).
- Conventional commits with scope `quick-261201-nhd`, path-scoped `git commit -- <paths>`, never `git add -A`. US spelling.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: End to end: the `inbox --all` and `inbox ALIAS` group lines and the TUI `y` copy name a bracket phase `ph [GSD.02] 05`</name>
  <files>tests/inbox_cli.rs, src/inbox.rs, src/ui/screens/owner_actions.rs, src/ui/screens/inbox.rs, src/ui/screens/detail.rs</files>
  <precondition>261201-nhc's commits are in this worktree's history (`git log --oneline -30` shows its fix commit), since this item depends on it and edits detail.rs after it.</precondition>
  <reversibility rating="reversible">Bracket text output is unreleased (the last tag is v2.6.0). JSON is untouched.</reversibility>
  <behavior>
    - Test 1, tests/inbox_cli.rs `inbox_text_names_a_bracket_phase_by_its_display_form`: `fresh_copy("bracket-ids")` registered as `brk`. For the args `--all` and `brk`, the group lines (the lines starting with two spaces, `brk` and two spaces) include one holding `ph [GSD.02] 05  Real work` and one holding `ph [GSD.01] 05  Old work`, and none holds `ph GSD.01-` or `ph GSD.02-`. The text holds `/gsd-verify-work 05` and `/gsd-verify-work GSD.01-05`, no whitespace-separated token that starts with `/gsd-` contains `[`, and a line still holds `ph GSD.2-07-bad`. Then `--json` over the same registry: the `GSD.02-05` group carries `display_id` `[GSD.02] 05`, `milestone.closes_after.not_built` equals `["GSD.02-03", "GSD.02-05"]`, and every `summary.next_actions[]` entry has a `phase` without `[` and no `display_id` key.
    - Test 2, src/ui/screens/owner_actions.rs `a_bracket_copy_names_the_display_form_and_matches_the_printed_inbox`, beside `copy_text_equals_the_cli_checklist`: a group with phase `GSD.02-05` and a `05` verify command, copied with `PhaseIdConvention::Bracket`, gives text holding `ph [GSD.02] 05` and not `ph GSD.02-05`. Its lines are a contiguous run of `render_text` over a `ProjectEntry` whose digest has `phase_convention: Bracket` and that group. The same group copied with `PhaseIdConvention::Legacy` keeps `ph GSD.02-05`, so the convention decides, not the id's shape.
    - Test 3: `entry_checklist_equals_group_checklist_on_the_golden_fixtures` also reads `bracket-ids` and passes each digest's `phase_convention` to both sides. Its `compared >= 6` floor still holds.
  </behavior>
  <action>
Before any edit, record BASE (`git rev-parse HEAD`) for the SUMMARY and the Task 2 gates.

1. RED. Write Test 1 (the `--all` and `brk` views only; Task 2 widens it), using the existing `fresh_copy`, `registry`, `inbox_with`, `text_of` and `json` helpers. Run it and see it fail on the `ph [GSD.02] 05` assertion.

2. src/inbox.rs (per I-nhd-1, I-nhd-3 and I-nhd-5). Import `PhaseIdConvention` from `crate::state_reader::phase_num` and `phase_identity` from `crate::state_reader`. Add a private helper that returns the phase as the project writes it: `phase_identity::display_for(convention, phase)`, or the phase itself when that is `None`. Give `group_line`, `group_line_ext`, `group_checklist`, `entry_line` and `entry_checklist` a `convention: PhaseIdConvention` parameter right after `alias`. In `group_line_ext` the non-label branch builds its `ph {ws}/{phase}` and `ph {phase}` cell from that helper, still wrapped in `terminal_capped`. The debug and handoff label branch is unchanged. Change `old_debt_checklist` to take `(String, PhaseIdConvention, &OwnerGroup)` triples. Its sort keeps `phase_key` on the canonical `group.phase`, and each group renders with its own triple's convention. Thread the convention at the text call sites: `push_section` (from `row.entry.digest.phase_convention`), and both the `entry_checklist` call and the `push_groups` `group_checklist` call in `render_project` (from `entry.digest.phase_convention`). Do not touch the JSON region from `pub fn closes_after_json` to the `Plain checklist` banner. Do not change any sort or `phase_key` call. Leave `phase_cell` and `collapsed_of` to Task 2.

3. TUI callers, so the copy stays the printed text (I-nhd-4). In owner_actions.rs give `copy_text` and `copy_entry_text` a `convention: PhaseIdConvention` parameter after `alias`, and have `old_debt_text` build its triples with each digest's `phase_convention`. In detail.rs `owner_copy`, pass `digest.phase_convention`. In ui/screens/inbox.rs `copy_groups` and `copy_key`, read the convention from `ctx.owner_digest(&row.alias)` (defaulting to `PhaseIdConvention::default()` when there is no digest) before any `&mut ctx` use. Update every test call. Where a test has a digest, pass its `phase_convention`; otherwise pass `PhaseIdConvention::Legacy`. The rustc errors list every site.

4. GREEN. Write Tests 2 and 3 and make all three pass. Commit `fix(quick-261201-nhd): name bracket phases by their display form in inbox group lines and the y copy`, path-scoped to the five files.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --test inbox_cli inbox_text_names_a_bracket_phase_by_its_display_form && rtk bypass cargo test --locked --lib -- a_bracket_copy_names_the_display_form_and_matches_the_printed_inbox copy_text_equals_the_cli_checklist entry_checklist_equals_group_checklist_on_the_golden_fixtures && test "$(rtk bypass grep -c 'fn inbox_text_names_a_bracket_phase_by_its_display_form' tests/inbox_cli.rs)" -eq 1 && test "$(rtk bypass grep -c 'fn a_bracket_copy_names_the_display_form_and_matches_the_printed_inbox' src/ui/screens/owner_actions.rs)" -eq 1 && test "$(rtk bypass grep -c 'PhaseIdConvention' src/inbox.rs)" -ge 1 && echo T1-OK</automated>
    Gate baselines: `fn inbox_text_names_a_bracket_phase_by_its_display_form` in tests/inbox_cli.rs [HEAD=0 EXPECT==1]; `fn a_bracket_copy_names_the_display_form_and_matches_the_printed_inbox` in src/ui/screens/owner_actions.rs [HEAD=0 EXPECT==1]; `PhaseIdConvention` in src/inbox.rs [HEAD=0 EXPECT>=1].
  </verify>
  <done>`inbox --all` and `inbox brk` print `ph [GSD.02] 05` and `ph [GSD.01] 05` on the bracket fixture, and commands and JSON are unchanged. Every TUI `y` path passes the project's convention, so the copied text is still a contiguous run of the printed text. Tests 1-3 pass, and one commit touches only the five files.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Expand to the collapsed views (digest NEXT, `--lane`) and the `closes after` lists, share the display gate with the TUI header, and note the form in SCRIPTING.md</name>
  <files>src/inbox.rs, src/state_reader/owner_items/mod.rs, src/ui/screens/owner_block.rs, tests/inbox_cli.rs, docs/SCRIPTING.md</files>
  <behavior>
    - Test 1 widened: the views are now the digest (no args), `--lane test`, `brk` and `--all`. In every view the group or row lines (two spaces, `brk`, two spaces) include `ph [GSD.02] 05` and `ph [GSD.01] 05`, none holds `ph GSD.01-` or `ph GSD.02-`, and `GSD.02-03` appears nowhere in the text. `ph GSD.2-07-bad` is checked in `--lane test`, `brk` and `--all` (the digest NEXT lists only rows with a command). The `brk` and `--all` texts hold `closes after: not built ph [GSD.02] 03 [GSD.02] 05`. The digest project line holds `closes after: not built 2`: with display forms it is 83 cells, so `project_line` takes its counts rung.
    - Test 4, src/inbox.rs `collapsed_cells_name_a_bracket_phase_by_its_display_form`: a bracket entry's `collapsed_of(..., PhaseIdConvention::Bracket, ...)` phase cell is `ph [GSD.02] 05`. With a workstream `market` it is `ph market/[GSD.02] 05`. An archived scope keeps its ` (label)` suffix. The same entry under `PhaseIdConvention::Legacy` keeps `ph GSD.02-05`, and the command cell is identical under both.
    - owner_block `bracket_groups_draw_the_display_id_and_keep_the_qualified_key` also asserts, for the `GSD.02-05` and `GSD.01-05` TEST entries of `fixture_digest("bracket-ids")` (via `triage_entries(&bracket, 90)`), that the CLI collapsed cell `inbox::collapsed_of(alias, bracket.phase_convention, &entry).phase` equals `row_cells(&bracket, &entry.group, None).phase`. This proves the CLI and the TUI draw one form.
  </behavior>
  <action>
1. RED. Widen Test 1 and write Test 4. Run them and see them fail on the lane and digest rows and on the `closes after` assertions.

2. Shared gate (per I-nhd-2). Move the free function `display_gate` out of src/ui/screens/owner_block.rs into a public `OwnerDigest` method of the same name in src/state_reader/owner_items/mod.rs, next to `display_id`. It takes `&self` and returns `ClosesAfter`. Keep its whole-struct destructure, so a new phase list on `ClosesAfter` remains a compile error there, and keep its doc (display only; every list maps through `phase_identity::display_for(self.phase_convention, ..)`, falling back to the id). In owner_block.rs, `block_model` calls `digest.display_gate()`. Drop the imports this leaves unused (likely `phase_identity`); clippy `-D warnings` catches any left over.

3. src/inbox.rs collapsed views. Give `phase_cell`, `collapsed_of` and `collapsed_of_in` the `convention` parameter after `alias`. `phase_cell` builds its `ph` cells from the Task 1 helper, and its debug, handoff and archived-label logic is unchanged. `render_lanes` passes `row.project.digest.phase_convention`. In `render_digest`, carry each project's `phase_convention` alongside its alias and triage list. Render each NEXT row with its own project's convention. Match the action back to its project in a way two projects with the same alias text cannot confuse: `std::ptr::eq` on the alias `&str` that `next_actions` hands back unchanged, or on the entry inside that project's triage list. `next_actions` itself is unchanged.

4. src/inbox.rs `closes after` lists. `push_closes_after` and `project_line` build their clauses from `entry.digest.display_gate()` instead of `entry.digest.closes_after`. The emptiness test and the width ladder stay as they are. `closes_after_clauses` is unchanged; it already takes a gate.

5. docs/SCRIPTING.md (per I-nhd-6). In the paragraph that starts "Plain `inbox` prints the digest", add one sentence after the `--all` stable-format sentence. It says that every text view names a bracket phase by its display form (`ph [GSD.02] 05`, `not built ph [GSD.02] 03`) as the TUI does, that its command keeps the spelling gsd-core accepts (`/gsd-verify-work 05`), and that scripts needing the qualified key read `--json` `groups[].phase`.

6. GREEN. Make Tests 1 and 4 and the owner_block test pass. Then run the full gates: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`. Run the JSON-region and golden gates in verify against BASE from Task 1. Commit `fix(quick-261201-nhd): name bracket phases by their display form in the inbox lane, digest and closes-after text`, path-scoped to the five files.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --test inbox_cli bracket && rtk bypass cargo test --locked --lib -- collapsed_cells_name_a_bracket_phase_by_its_display_form bracket_groups_draw_the_display_id_and_keep_the_qualified_key the_header_names_bracket_phases_by_their_display_id && test "$(rtk bypass grep -c 'fn display_gate(' src/ui/screens/owner_block.rs)" -eq 0 && test "$(rtk bypass grep -c 'pub fn display_gate(' src/state_reader/owner_items/mod.rs)" -eq 1 && test "$(rtk bypass grep -c 'fn collapsed_cells_name_a_bracket_phase_by_its_display_form' src/inbox.rs)" -eq 1 && test "$(rtk bypass grep -c 'ph \[GSD.02\] 05' docs/SCRIPTING.md)" -ge 1 && B=$(mktemp) && git show "$BASE":src/inbox.rs > "$B" && diff <(rtk bypass sed -n '/^pub fn closes_after_json/,/^\/\/ Plain checklist/p' "$B") <(rtk bypass sed -n '/^pub fn closes_after_json/,/^\/\/ Plain checklist/p' src/inbox.rs) && git diff --exit-code "$BASE" -- tests/fixtures/owner_golden Cargo.toml Cargo.lock && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked && test -z "$(git status --porcelain -- src tests docs)" && echo T2-OK</automated>
    Substitute BASE from Task 1. Gate baselines: `fn display_gate(` in src/ui/screens/owner_block.rs [HEAD=1 EXPECT==0]; `pub fn display_gate(` in src/state_reader/owner_items/mod.rs [HEAD=0 EXPECT==1]; `fn collapsed_cells_name_a_bracket_phase_by_its_display_form` in src/inbox.rs [HEAD=0 EXPECT==1]; `ph \[GSD.02\] 05` in docs/SCRIPTING.md [HEAD=0 EXPECT>=1]; differing lines in the 234-line JSON region versus BASE [HEAD=0 EXPECT==0 GUARD MUTATION: adding a `display_id` insert to `build_document`'s `next_actions` entries or mapping `closes_after_json` through `display_gate` turns the diff red].
  </verify>
  <done>All four `inbox` text views and both `closes after` forms name bracket phases as the TUI does, and commands, sort order and JSON are unchanged. `OwnerDigest::display_gate` is the one gate mapping that the CLI and the Owner header share. The full gate set is green, goldens and Cargo files are untouched, and one commit touches only the five files.</done>
</task>

</tasks>

<threat_model>
ASVS level 1, block on high. Phase ids come from project-authored `.planning/` files (ROADMAP headings, directory names) and are printed to a terminal, copied to the clipboard, and offered as runnable commands.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files -> inbox text | Phase ids and names from any registered project reach stdout and the clipboard. |
| inbox text -> shell | A reader copies a row's command and runs it. |
| inbox --json -> scripts | The published scripting contract (docs/SCRIPTING.md). |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-nhd-01 | Tampering | text phase cells, `closes after` lists and the `y` copy (src/inbox.rs) | medium | mitigate | The display form comes only from `phase_identity::display_for`, which renders a reader-validated canonical key and otherwise returns `None` (the raw id is kept). Every shown phase still goes through `terminal_capped`. The existing hostile-tree tests in tests/inbox_cli.rs stay green in the full run. |
| T-nhd-02 | Tampering | command column and copied commands | medium | mitigate | `group.command` is never rebuilt from the display form (T-40-06). Test 1 asserts `/gsd-verify-work 05` and `/gsd-verify-work GSD.01-05` and that no `/gsd-` token holds `[`. |
| T-nhd-03 | Tampering | `inbox --json` scripting contract | medium | mitigate | The JSON builders are outside the edit. The Task 2 region diff against BASE proves it byte for byte. Test 1 pins `phase`, `display_id`, `closes_after.not_built` and `next_actions` keys. |
| T-nhd-04 | Repudiation | wrong project convention on a digest NEXT row | low | mitigate | Each NEXT row resolves its project by pointer identity, not by alias text, so two projects whose alias text matches cannot swap conventions. |
| T-nhd-SC | Tampering | cargo installs | high | mitigate | No dependency is added. Cargo.toml and Cargo.lock are diffed against BASE in the Task 2 verify, and every cargo call uses `--locked`. |
</threat_model>

<verification>
- Task 1 prints `T1-OK`. Its RED run fails on `ph [GSD.02] 05` before src/inbox.rs changes.
- Task 2 prints `T2-OK`, which includes the JSON-region diff, the golden and Cargo diffs against BASE, `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and the full `cargo test --locked`.
- Manual spot check, recorded in the SUMMARY: the debug binary over a fresh copy of `bracket-ids` prints, for the four views (no args, `--lane test`, `brk`, `--all`), the lines quoted in the SUMMARY.
</verification>

<success_criteria>
- `inbox` text output names a bracket phase `ph [GSD.02] 05` in every view, and its `closes after` lists match the TUI Owner header.
- The TUI `y` copy is still the printed text, now in the display form.
- `--json` keys and values, commands, sort order, and numeric and custom text are unchanged.
- The gates are green and `git status` is clean.
</success_criteria>

<output>
Create `.planning/quick/261201-nhd-inbox-text-output-for-bracket-phases-inbox-text-output-still/261201-nhd-SUMMARY.md` when done. It contains:
- BASE and whether 261201-nhc's commit was in history;
- I-nhd-1 to I-nhd-6, plus any further inferred decision;
- the four-view spot check before and after (a quoted line each);
- that this item reverses 40-REVIEW-FIX.md's skipped IN-01 at the user's request, with D-18 unchanged;
- both commits;
- any deviation from this plan, with its reason.
</output>
