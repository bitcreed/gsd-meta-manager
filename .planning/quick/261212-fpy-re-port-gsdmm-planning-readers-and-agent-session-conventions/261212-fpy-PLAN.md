---
quick_id: 261212-fpy
mode: quick-batch
phase: quick-261212-fpy
plan: 01
type: execute
wave: 2
depends_on: ["261212-fpx"]
files_modified:
  - src/state_reader/disk_status.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/help.rs
  - docs/GETTING-STARTED.md
  - src/state_reader/state_md.rs
  - src/state_reader/roadmap_md.rs
  - src/state_reader/phase_num.rs
  - src/state_reader/session_handoffs.rs
  - src/state_reader/owner_items/handoff.rs
  - src/state_reader/owner_items/rules.rs
  - src/state_reader/owner_items/mod.rs
  - docs/OWNER-INBOX.md
  - docs/SCRIPTING.md
autonomous: true
requirements: [QUICK-261212-fpy]

must_haves:
  truths:
    - "In the Phases tab Waves pane a plan whose paired SUMMARY declares `status: halted` (any case, quoted or not, with or without a trailing ` # comment`) draws the halted glyph and the word `halted`, never `done`; a plan with no completion record that sits downstream of a halted plan through `depends_on` draws the blocked glyph and the word `blocked`; the pane title counts halted plans apart from done ones (`plans 3/5 done · 1 halted`), the wave header lists `1 halted`, and a wave holding a halted plan is never folded into the merged done row (upstream #5823 / #2830)."
    - "Where a phase's Execute fraction is drawn from the disk scan (the phase-line status label `Executing 2/3`, the stage ladder `[E n/m]`, the stage block `n/m`) a phase with N halted plans carries the halted glyph followed by N; `summary_count`, `DiskStatus` and every router input still count a halted plan as summarized, as upstream's `summary_count` / `completed_plans` keep doing."
    - "A SUMMARY whose frontmatter `status` is `blocked` is no completion record: it adds nothing to `summary_count`, `summarized_plans` or the plan's `actuals` and cannot make its plan halted (upstream #3345, unported until now)."
    - "STATE.md `current_phase: \"null\"`, `'~'`, `\"NULL\"`, `Null`, `\"\"` and whitespace read as no current phase (no `Phase null` label anywhere); bare `null` / `~` / an empty value keep reading as absent; `current_phase: \" 12 \"` reads `12` (upstream #7010)."
    - "The ROADMAP `## Progress` table counts a Status cell as complete when its leading token is `Complete` or `Completed` (any case) followed by the end of the cell or a non-word character, so `Complete - shipped early`, `Completed` and `COMPLETE — kept prose` count while `Completeness review`, `Not started`, `In Progress` and `✅ Complete` do not; `Done` still counts; a `| 15.2.1. Name | 0/0 | Not started |` row adds to the totals only (upstream #6170, #6506)."
    - "Inserted phases `15.2.1` and `15.3` parse from ROADMAP headings and checklist lines, order `15 < 15.2 < 15.2.1 < 15.3 < 16`, and a `15.2.1-01-SUMMARY.md` pairs with `15.2.1-01-<slug>-PLAN.md` (upstream #5583)."
    - "In the Owner Inbox a role handoff (`HANDOFF.latest.<role_id>.json`) whose role has a fresh `.planning/autopause/pending.<pid>.json` (created at most 30 minutes ago) offers no resume command; its row phrase and `v` say `autopause resume in flight`, and its first item is that record's path; a stale, claimed (`pending.<pid>.claimed.json`), resumed, malformed, oversize, symlinked or other-role record changes nothing; no record field other than `role_id` and `created_at` is read or shown (ADR-7025)."
    - "After a completed autopause resume (slot renamed and removed by `state session-resume`, continue-here removed, `autopause/` holding only claimed and resumed records) the inbox shows no handoff group for it; after a failed resume the left-over `HANDOFF.claimed.*` shows `claimed by another session` as before."
    - "The task SUMMARY reports areas (a) to (g) each as ported or no gsdmm surface, citing the upstream issue numbers and listing every inferred decision as I-fpy-N."
    - "Targeted tests green after every task; `cargo fmt --check` clean; `cargo test --locked --test driver_router_conformance` passes against the installed gsd-core 1.25.0 with no SKIP line."
  artifacts:
    - path: src/state_reader/disk_status.rs
      provides: "DiskInference.halted_plans and DiskInference.blocked_by, the #3345 blocked-SUMMARY filter, plan_depends_on and the halt propagation port"
      contains: "pub halted_plans: Vec<String>"
    - path: src/ui/screens/detail.rs
      provides: "PaneState::Halted and PaneState::Blocked, settled-vs-done shape rules, the halted count in the Waves title and the Execute-fraction marker"
      contains: "PaneState::Halted =>"
    - path: src/ui/screens/help.rs
      provides: "Work State legend rows for halted and blocked"
      contains: "WAVES_GLYPH_HALTED"
    - path: src/state_reader/state_md.rs
      provides: "is_yaml_null_scalar and the current_phase null-spelling rule"
      contains: "fn is_yaml_null_scalar"
    - path: src/state_reader/roadmap_md.rs
      provides: "is_complete_status_cell for the Progress table"
      contains: "fn is_complete_status_cell"
    - path: src/state_reader/session_handoffs.rs
      provides: "autopause_pending_records: bounded read of .planning/autopause/pending.<pid>.json"
      contains: "pub(crate) fn autopause_pending_records"
    - path: src/state_reader/owner_items/mod.rs
      provides: "AUTOPAUSE_PENDING_RESULT and the in-flight reason in handoff_no_command_reason"
      contains: "AUTOPAUSE_PENDING_RESULT"
  key_links:
    - from: src/state_reader/disk_status.rs
      to: src/ui/screens/detail.rs
      via: "waves_model reads DiskInference.halted_plans and DiskInference.blocked_by to pick PaneState::Halted / PaneState::Blocked"
    - from: src/ui/screens/detail.rs
      to: src/ui/screens/help.rs
      via: "work_state_legend interpolates WAVES_GLYPH_HALTED and WAVES_GLYPH_BLOCKED (T-18-63)"
    - from: src/state_reader/owner_items/handoff.rs
      to: src/state_reader/session_handoffs.rs
      via: "read_keyed_records attaches autopause_pending_records matching a KeyedHandoff::Latest role to HandoffRecord.autopause_pending"
    - from: src/state_reader/owner_items/rules.rs
      to: src/state_reader/owner_items/mod.rs
      via: "handoff_groups drops the run command and pushes an AUTOPAUSE_PENDING_RESULT item; handoff_no_command_reason reads that item"
    - from: src/state_reader/state_md.rs
      to: src/state_reader/mod.rs
      via: "StateFrontmatter.current_phase feeds state_md_phase_number, state_md_current_phase_text and the Phase label"
---

<objective>
Re-port gsdmm's `.planning` readers and its agent/session conventions to gsd-core v1.25.0's on-disk rules (upstream checkout `~/projects/oss/gsd-core`, tags `v1.24.0` and `v1.25.0`; installed GSD 1.25.0 at `~/.claude/gsd-core`), area by area as BATCH.json item 2 lists them, with tests, and report each area as ported or no gsdmm surface.

Purpose: halted plans (#5823 / #2830), YAML null `current_phase` (#7010), Progress-cell prose (#6170), inserted-phase shapes (#5583 / #6506) and autopause records (ADR-7025) are now written by the GSD the user runs; gsdmm must read them as gsd-core does and never present a halted plan as an ordinary finished one.

Output: reader and TUI changes in the files listed in `files_modified`, unit tests next to each change, and a SUMMARY carrying the per-area report (a) to (g) with decisions I-fpy-N. `docs/GSD-CORE-SYNC.md` is NOT edited (quick task 261212-fpz owns it and folds this SUMMARY in); `Cargo.toml` is not bumped; `.planning/STATE.md`'s position is not touched.

Upstream facts already measured for this plan (re-check, do not trust blindly):
- (a) aad930d8a (#5823, PR #6101) only adds `halted` / `blocked_by` / `halted_count` to `planning inspect`; the rules are older: `isHaltedStatus` and `computeHaltPropagation` in `src/plan-dependency-graph.cts` (#2830, ef823ca9d) and `isBlockedStatus` / `isSummaryFileBlocked` (#3345, da7d4dac5, first tag v1.11.0). A halted plan stays summarized (`summary_count`, `completed_plans` keep their meaning); a blocked SUMMARY gives no completion record. Real example: `~/projects/bitcreed/orderly-rescue/shopify-orderly-rescue/.planning/phases/16-app-store-submission/16-02-SUMMARY.md` (status at line 126 of a 127-line frontmatter) and `16-07-SUMMARY.md`; `16-08-PLAN.md` depends on 16-07 with a block-list `depends_on`. gsdmm today counts both as plain done and reads no plan `depends_on`.
- (b) 349005533 (#7010): `isYamlNullScalar` = trimmed value matches `null|Null|NULL|~`, applied in `stateFieldValue` to `current_phase` only; an empty trimmed string is absent too. gsdmm parses STATE.md with serde_yml, so bare null spellings already arrive as Null; quoted ones and `""` arrive as strings and currently become `Phase null` / an empty phase.
- (e) 83b92aad1 (#6170): `CELL_TOKEN_RE = ^(not\s+started|planned|in\s+progress|completed?|deferred)(?!\w)` (case-insensitive) and `parseRoadmapStatusCell` drive the progress counters; gsdmm's `roadmap_progress_in` counts only an exact `complete` / `done` cell. bb2a0a23a (#6506) writes `| <id>. <desc> | 0/0 | Not started |` rows and edits a `Phases execute in numeric order: …` line inside the Progress section. 06f677d16 (#5583): insert after `15.2` nests to `15.2.1`, `--sibling` gives `15.3`. 4ca72e745 (#6509) writes an `Also planned:` line in the STATE.md body and keeps the executing `current_phase`; gsdmm reads STATE.md frontmatter only. 590287abe (#6176): gsdmm already has `Awaiting next milestone` in `state_md::is_milestone_terminal` and `app.rs` `classify_status`.
- (d) `src/session-store.cts` has no v1.24.0..v1.25.0 diff; `hooks/lib/autopause-shared.js` `classifyHandoffName` matches `session_handoffs.rs`'s grammar. The resume hook renames the slot to `HANDOFF.claimed.<role>.<session>.json`, runs `state session-resume` (which removes that claimed file), removes `.continue-here.latest.<role>.md`, and on failure leaves the claimed file. Records live in `.planning/autopause/`: `pending.<pid>.json` (fields `host_pid`, `host_started_at`, `old_session_id`, `role_id`, `handoff`, `created_at` ISO string; at most 4096 bytes; stale after `autopause.pending_ttl_minutes`, default 30), `pending.<pid>.claimed.json`, `resumed.<pid>.json`, `request.<pid>.json`, `requested.<session>.json`. The claim marker is `.planning/.handoff-claim.<role>`. No record holds a command string.
- (c) gsdmm never reads `BATCH.json` (only a negative `quick-batches/` fixture in `src/agents/unmerged.rs`). (f) The launcher links the whole host `agents` dir (`LINK_FROM_HOST`, `CLAUDE_RO_REL`); `src/agents/fixers.rs` matches the agent type `gsd-code-fixer` exactly; nothing scans agent files by name. (g) `src/state_reader/gsd_install.rs` reads only `<config home>/gsd-core/VERSION`.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@/home/blk/projects/oss/gsd-meta-manager/CLAUDE.md
@/home/blk/projects/oss/gsd-meta-manager/.planning/STATE.md

Read only the ranges you need (the files are large; grep first):
- src/state_reader/disk_status.rs: `DiskInference` (struct near line 498), `PlanMeta` (near 293), `leading_frontmatter_value` (near 658), `frontmatter_token_count` / `plan_frontmatter_superseded` (near 865-887), `infer_disk_status_owned` Pass 1 (near 1391-1431), Pass 2 collection (near 1436-1442), Pass 2 pairing (near 1482-1552), the one exhaustive `DiskInference` literal (near 1611-1645), tests from `mod tests` (near 2420).
- src/ui/screens/detail.rs: `WAVES_GLYPH_*` and `PaneState` (near 10776-10856), `PanePlan`, `PaneWave::all_done` (near 10954), `waves_model` (near 11086-11266), `wave_expanded_by_default` (near 11308), `waves_rows` (near 11342), `wave_state_words` (near 11491), `waves_pane_title` (near 11683-11760), `disk_stage_label` (near 3655), `build_pipeline_line` (near 10356), `stage_block_lines` (near 10629), test `waves_pane_glyphs_are_distinct_single_cells` (near 33671); the main test module is `mod tests` at 18503.
- src/ui/screens/help.rs: `work_state_legend` (near 249) and test `the_work_state_legend_is_built_from_the_rendered_glyphs` (near 1701).
- src/state_reader/state_md.rs: `scalar_string` (164), `opt_string_field` (211), the `current_phase` mapping (692), current_phase tests (near 1036-1060). Consumers in src/state_reader/mod.rs near 1237-1279 and 1458-1473.
- src/state_reader/roadmap_md.rs: `PHASE_ID` (59), `parse_roadmap_phases` (798), `roadmap_progress_in` (2181; the Status check near 2281-2287), progress tests from `test_roadmap_progress_flat_four_column` (near 3692).
- src/state_reader/phase_num.rs: test `decimal_phases_order_between_their_neighbours` (near 204).
- src/state_reader/session_handoffs.rs (whole file, ~400 lines), src/state_reader/owner_items/handoff.rs (`HandoffRecord` 59-87, `read_keyed_records` 317-351, tests from 480), src/state_reader/owner_items/rules.rs (`handoff_groups` 999-1081), src/state_reader/owner_items/mod.rs (`CONTINUE_HERE_RESULT` 60, `handoff_no_command_reason` 65-71), src/state_reader/owner_items/labels.rs (`labels_of` 71, read only).
- docs/GETTING-STARTED.md "Reading the Waves pane" (near 179-206); docs/OWNER-INBOX.md "Actions" (near 72-81); docs/SCRIPTING.md rows near 368 and 381.
- docs/GSD-CORE-SYNC.md "The v1.24.0 delta" (lines 180-380): read for the I-<id>-N style only; do not edit the file.
</context>

<tasks>

<task type="tracer">
  <name>Task 1: Halted and blocked plans end to end, from SUMMARY frontmatter to the Waves pane (area a, #5823 / #2830 / #3345)</name>
  <files>src/state_reader/disk_status.rs, src/ui/screens/detail.rs, src/ui/screens/help.rs, docs/GETTING-STARTED.md</files>
  <read_first>src/state_reader/disk_status.rs (ranges listed in context), src/ui/screens/detail.rs (ranges listed in context), src/ui/screens/help.rs lines 240-290 and 1700-1760, `git -C ~/projects/oss/gsd-core show v1.25.0:src/plan-dependency-graph.cts` lines 40-140 and 230-345, `git -C ~/projects/oss/gsd-core show v1.25.0:src/phase.cts` lines 805-870 (resolveDependencyId, buildShortFormToId)</read_first>
  <behavior>
    - plan_depends_on reads `depends_on: []`, `depends_on: ["16-01", "16-02"]`, `depends_on: [16-01, 03]`, a block list (`depends_on:` then indented `  - 16-03` lines, stopping at the next column-zero key), a bare scalar `depends_on: 16-01`, and ignores a `depends_on` that is indented, below the closing `---`, or in a file with no leading block.
    - Summary status normalization: `halted`, `Halted`, `"halted"`, `'HALTED'`, `halted # designed stop` are halted; `halted#nospace`, `halt`, `complete` are not; the same rule with `blocked` gives blocked.
    - A blocked SUMMARY paired with a plan leaves summary_count, summarized_plans and plan_tokens actuals without that plan; an unreadable paired SUMMARY still counts (fail-open, as upstream).
    - halted_plans holds the stem of every summarized plan whose last paired non-blocked SUMMARY in byte order is halted, sorted by plan_id_order; summary_count and DiskStatus are unchanged by a halt.
    - blocked_by, ported from computeHaltPropagation: a chain 01 -> 02(halted) -> 03 -> 04 gives 03:[02] and 04:[02]; two halted ancestors are both listed; a halted plan downstream of another halted plan lists it; a two-plan depends_on cycle with no halt gives each plan its direct dependencies; a self-dependency gives [self]; an unresolvable or cross-phase token adds no edge.
    - The orderly-rescue shape (status at the end of a long frontmatter with comment lines and nested lists) reads halted.
    - End to end: a temp phase directory with 16-01 complete, 16-02 halted (depends on 16-01), 16-03 unsummarized depending on 16-02, 16-04 unsummarized depending on short form 03, 16-05 with a blocked SUMMARY -> infer_disk_status gives summary_count 2 and status Partial; waves_model shows Done, Halted, Blocked, Blocked, Queued (active phase) and a title containing `1 halted`.
    - With every plan Done except one Halted the shape is Complete, the title reads `N-1/N done · 1 halted`, and the wave holding the halted plan is not part of a merged done row.
    - A view that reports PlanState::Done for a halted plan still draws Halted; a view Queued for a blocked plan draws Blocked; Running and Stalled view states win.
    - Width: the eight pane glyphs stay distinct single cells and every word stays shorter than WAVES_WORD_CELLS; the Execute-fraction marker keeps the existing width tests green.
  </behavior>
  <action>
Reader (src/state_reader/disk_status.rs), per upstream #2830 / #3345 / #5823:
1. Add a private helper that reads a SUMMARY's frontmatter status through the existing leading_frontmatter_value (same byte-zero and column-zero anchoring), strips an unquoted trailing YAML comment (a run of whitespace, then `#` and the rest; a `#` with no preceding whitespace is kept, as upstream's isHaltedStatus keeps `halted#nospace`), trims, strips one pair of matching single or double quotes, and lowercases. Two thin predicates on it: halted (`halted`) and blocked (`blocked`).
2. Add `fn plan_depends_on(content: &str) -> Vec<String>` (a line scan in the style of leading_frontmatter_value, no YAML dependency): the column-zero `depends_on:` key inside the leading block; an inline flow list `[...]` split on commas; an empty value followed by indented `- item` lines (stop at the first column-zero line or the closing `---`); otherwise a non-empty scalar is one token. Each token is trimmed, loses a trailing ` # comment` and one pair of matching quotes, and empties are dropped. Keep at most 256 tokens per plan (T-fpy-01). Call it in Pass 1 on the plan content already in hand (no second read) and keep the tokens per surviving plan id.
3. Pass 2 pairing: sort summary_names in byte order before the loop (the current read_dir order makes "last wins" nondeterministic for plan_actuals too). For each paired summary whose content was read: when its status is blocked, skip it entirely (no matched_plans entry, no actuals: a summary that does not count toward completion contributes nothing, per the existing comment and #3345); otherwise record the plan's halted verdict, a later paired summary overriding an earlier one (upstream's "last match in listing order wins"). An unreadable summary still counts and is not halted (fail-open, as upstream's isSummaryFileBlocked / isSummaryFileHalted). The halted read uses the summary gsdmm's own pairing matched; upstream's separate plan-id-then-canonical lookup is not followed (I-fpy-1, record it).
4. New public type `PlanBlockedBy { pub id: String, pub blocked_by: Vec<String> }` (derive Debug, Clone, PartialEq, Eq, Default if handy) and two new DiskInference fields with doc comments in the style of summarized_plans: `pub halted_plans: Vec<String>` (subset of summarized_plans, sorted by plan_id_order) and `pub blocked_by: Vec<PlanBlockedBy>` (only non-empty entries, entries and each list sorted by plan_id_order, so PartialEq stays stable for the unchanged-state suppression). Fill both in the one exhaustive literal at the end of infer_disk_status_owned.
5. Dependency resolution, mirroring upstream resolveDependencyId's three tiers, over the SURVIVING plans only: (1) case-insensitive equality with a plan stem; (2) the same index the summary pairing uses (the index_of closure, then the owner key through plan_pair_key when an owner is set), unique match only, an ambiguous index abstaining as the pairing does (a numeric compare, so `16-1` also resolves where upstream's canonical string would not: a documented superset, I-fpy-3); (3) a token of ASCII digits only resolves to the first plan in plan_id_order whose stem's second dash segment equals that token as text (upstream buildShortFormToId: `03` resolves, `3` does not). Unresolved tokens (typos, other phases) add no edge. Deduplicate resolved edges.
6. Port computeHaltPropagation verbatim: nodes are the surviving plans in plan_id_order with their halted verdict; Kahn's algorithm (initial queue in node order); one forward pass in that order where each node's causes are its halted direct dependencies plus their causes; afterwards every node missing from the order (in or behind a cycle) that is not itself halted gets its sorted direct dependencies, or itself when it has none. A halted node keeps causes from a halted upstream plan, as upstream does.
7. summary_count, has_summaries and DiskStatus keep counting a halted plan as summarized (upstream #2830 back-compat), so router input changes only through the #3345 blocked filter (I-fpy-2: ported along the way because the halt read needs the same completion-record rule; upstream has had it since v1.11.0). plan_waves.rs needs no change (it groups by `wave:` only); src/agents/waves.rs keeps treating a halted plan as done for the agents model's current wave (it reads summarized_plans), matching upstream. Record both as checked.

TUI (src/ui/screens/detail.rs), per D-a of the item text ("a halted plan must not read as an ordinary finished plan"):
8. Add `pub(super) const WAVES_GLYPH_HALTED` and `WAVES_GLYPH_BLOCKED` beside WAVES_GLYPH_DONE, reusing glyphs.rs constants (suggested: `crate::ui::glyphs::DOUBLE_BAR` for halted, the designed-stop glyph the dashboard already uses for a pause; `crate::ui::glyphs::BALLOT_X` for blocked). Add `PaneState::Halted` and `PaneState::Blocked` with words `halted` / `blocked` and distinct styles (suggested Magenta and LightRed); PANE_STATES becomes eight entries in the order Done, Halted, Running, Unmerged, Stalled, Blocked, Queued, Planned. Update the PaneState doc comment (it says "the five PlanStates one-to-one, plus Planned").
9. waves_model state_of, in this order: let halted = inf.halted_plans contains id, summarized = inf.summarized_plans contains id, blocked = not summarized and inf.blocked_by has a non-empty entry for id. View state Done with halted gives Halted; view state Queued with blocked gives Blocked; any other view state maps as today; with no view state: halted gives Halted, else summarized gives Done, else an unmerged plan gives Unmerged, else blocked gives Blocked, else the existing not_done.
10. Settled versus done: introduce `PaneWave::all_settled()` (every plan Done or Halted). The shape's Complete / NotStarted decision, current_wave and no_live_agents use the settled count; fold, merge and default-expansion decisions (wave_expanded_by_default, waves_rows' merged run) keep the strict all_done(), so a wave holding a halted plan is never folded into the merged `✓ n/n done` row. The wave header shows `1 halted` through wave_state_words unchanged.
11. waves_pane_title: `done` stays the count of Done plans only; when the halted count is non-zero, the first two Executing|Complete forms and the first two NoWaveMetadata forms gain ` · {n} halted` right after `{done}/{total} done`; the narrowest forms and the worktree forms stay as they are (I-fpy-4).
12. Per-phase Execute fractions: one helper that returns an empty string or a space, WAVES_GLYPH_HALTED and the halted count; append it in disk_stage_label's Partial arm (`Executing 2/3 ǁ1`), in build_pipeline_line's Execute label (`[E 16/16 ǁ2]`) and in stage_block_lines' Execute mark. Authored glyph and integer only, nothing third-party. Run the existing width tests; if one pins an exact string, update it only where the halted case is new.
13. help.rs: import the two new constants and add two Work State legend rows built from them (`{WAVES_GLYPH_HALTED} halted`: the plan stopped at a designed halt, its SUMMARY says `status: halted`; `{WAVES_GLYPH_BLOCKED} blocked`: waits on a halted plan upstream through `depends_on`), and the same two rows in the_work_state_legend_is_built_from_the_rendered_glyphs.
14. docs/GETTING-STARTED.md "Reading the Waves pane": add the two states and the Execute-fraction marker in one or two sentences, and fix the stale `∆ leftover` to the current word (`crate::agents::unmerged::LABEL_UNMERGED` is `unmerged`). Check the other listed glyphs against the constants while there.

Tests: the behavior list above, in disk_status.rs `mod tests` (names starting `halted_` / `blocked_by_` / `plan_depends_on_`) and detail.rs `mod tests` (names starting `waves_pane_halted_` / `waves_pane_blocked_`), including the end-to-end test that builds the temp phase directory, calls `crate::state_reader::disk_status::infer_disk_status` and feeds the result to waves_model. Commit path-scoped (`git commit -- <paths>`, never `git add -A`) with a conventional message, for example `feat(waves): show halted and blocked plans (gsd-core #5823)`.
  </action>
  <verify>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && rtk bypass cargo test --locked --lib -- state_reader::disk_status:: ui::screens::detail:: ui::screens::help:: ui::screens::render_escape_guard:: agents::waves::</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && rtk bypass cargo test --locked --test driver_router_conformance</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/disk_status.rs | grep -cF 'pub halted_plans: Vec<String>'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/disk_status.rs | grep -cF 'pub blocked_by: Vec<PlanBlockedBy>'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/ui/screens/detail.rs | grep -cF 'PaneState::Halted =>'  # [HEAD=0 EXPECT>=3]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/ui/screens/help.rs | grep -cF 'WAVES_GLYPH_HALTED'  # [HEAD=0 EXPECT>=3]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && cargo fmt --check</automated>
  </verify>
  <done>A halted plan reads halted (never done) in the Waves pane rows, header and title and carries the marker on every disk-drawn Execute fraction; its unsummarized dependents read blocked; a blocked SUMMARY no longer counts; summary_count and DiskStatus are otherwise unchanged; the router conformance run is green with no SKIP; the end-to-end test passes; committed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: STATE.md null current_phase and ROADMAP Progress-cell prose and inserted phases (areas b and e, #7010 / #6170 / #6506 / #5583)</name>
  <files>src/state_reader/state_md.rs, src/state_reader/roadmap_md.rs, src/state_reader/phase_num.rs, src/state_reader/disk_status.rs</files>
  <read_first>src/state_reader/state_md.rs lines 155-215 and 680-700 and 1030-1062, src/state_reader/mod.rs lines 1230-1280 and 1450-1475, src/state_reader/roadmap_md.rs lines 55-100, 2181-2300 and 3690-3760, src/state_reader/phase_num.rs lines 195-215, `git -C ~/projects/oss/gsd-core show 349005533 -- src/frontmatter.cts src/state-document.cts`, `git -C ~/projects/oss/gsd-core show 83b92aad1 -- src/phase-status.cts`</read_first>
  <behavior>
    - parse_state_md: `current_phase: "null"`, `'~'`, `"NULL"`, `Null` (string after quoting), `""`, `"   "` give current_phase None; bare `null`, `~` and an empty value stay None; `current_phase: nullx` and `current_phase: "none"` stay Some; `current_phase: " 12 "` gives Some("12"); current_phase_name is untouched by the rule (upstream scopes it to current_phase).
    - parse_project_state over a STATE.md with `current_phase: "null"` and no current_phase_name shows no `Phase null` label and leaves state_md_phase_number None.
    - roadmap_progress counts `Complete`, `complete`, `COMPLETE`, `Completed`, `Complete - shipped early`, `Complete — kept prose`, `Completed (2026-12-01)` and `Done` as complete; `Completeness review`, `Not started`, `In Progress`, `Planned`, `Deferred`, `✅ Complete`, `Done ✅` and an empty cell are not.
    - A Progress section holding a `Phases execute in numeric order: 15 → 15.2 → 15.2.1 → 15.3 → 16` line above the table and rows `| 15.2.1. Hotfix | 0/0 | Not started |` and `| 15.3. Sibling | 0/0 | Not started |` counts both rows in total_phases, neither in completed_phases, and adds 0/0 plans.
    - parse_roadmap_phases over headings `### Phase 15:`, `### Phase 15.2:`, `### Phase 15.2.1: Hotfix (INSERTED)`, `### Phase 15.3: Sibling`, `### Phase 16:` with matching checklist lines yields the five numbers in that order.
    - PhaseNum: 15.2 < 15.2.1 < 15.3 and 15.2.1 equals 15.02.01.
    - infer_disk_status pairs `15.2.1-01-SUMMARY.md` with `15.2.1-01-hotfix-PLAN.md` in a `15.2.1-hotfix` directory (summary_count 1).
  </behavior>
  <action>
(b) #7010 in src/state_reader/state_md.rs: add `fn is_yaml_null_scalar(value: &str) -> bool` (trimmed value is exactly `null`, `Null`, `NULL` or `~`, upstream frontmatter.cts isYamlNullScalar) and read current_phase through a dedicated helper: the existing opt_string_field result, trimmed, None when empty or a YAML null spelling. Apply it to current_phase only, as upstream's stateFieldValue does (I-fpy-5). Doc comment cites #7010 and why quoted spellings reach here (serde_yml decodes bare null to Null but keeps a quoted `"null"` a string). No consumer in mod.rs needs a change; confirm by reading lines 1237-1279 and 1458-1473 (they already treat None as no phase).

(e) #6170 in src/state_reader/roadmap_md.rs: add `fn is_complete_status_cell(cell: &str) -> bool`: the trimmed cell, ASCII-case-insensitively, starts with `complete`, optionally followed by `d`, and the next character is absent or not a word character (ASCII alphanumeric or `_`), which is upstream's `completed?(?!\w)` leading-token rule (the regex crate has no lookahead, so write it as a prefix check); an exact `done` also counts (gsdmm's own long-standing extra, kept: I-fpy-6). Use it in roadmap_progress_in in place of the exact `complete` / `done` comparison. Doc comment cites #6170, #4925 (prose after the token is ignored) and that `phase complete` now writes `Complete - <prose>` and leaves `Completed` cells as they are.

(e) #6506 and #5583 are reader pins, no expected code change: add the Progress-section and heading tests from the behavior list to roadmap_md.rs, one three-segment assertion pair to phase_num.rs's decimal_phases_order_between_their_neighbours, and the 15.2.1 pairing test to disk_status.rs. If a pin fails, fix the reader (PHASE_ID, PhaseNum::parse or plan_index) rather than the test, and record what broke.

Write the tests first (RED for the null spellings and the Completed / prose cells), then the code. Commit path-scoped, for example `fix(state_reader): read YAML null current_phase and Completed progress cells (gsd-core #7010, #6170)`.
  </action>
  <verify>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && rtk bypass cargo test --locked --lib -- state_reader::</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/state_md.rs | grep -cF 'fn is_yaml_null_scalar'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/roadmap_md.rs | grep -cF 'fn is_complete_status_cell'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && cargo fmt --check</automated>
  </verify>
  <done>Quoted null and empty current_phase read as no phase; Progress counts follow upstream's leading-token rule with `Done` kept; the 15.2.1 / 15.3 shapes are pinned in roadmap, phase_num and disk tests; state_reader tests green; committed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Autopause pending record in the Owner Inbox, and the no-surface checks (areas d, c, f, g)</name>
  <files>src/state_reader/session_handoffs.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/owner_items/rules.rs, src/state_reader/owner_items/mod.rs, docs/OWNER-INBOX.md, docs/SCRIPTING.md</files>
  <read_first>src/state_reader/session_handoffs.rs (whole), src/state_reader/owner_items/handoff.rs lines 1-110 and 255-420 and 480-520, src/state_reader/owner_items/rules.rs lines 985-1085, src/state_reader/owner_items/mod.rs lines 55-75 and 760-800, src/state_reader/owner_items/labels.rs lines 65-90, src/inbox.rs lines 390-410, src/ui/screens/owner_actions.rs lines 65-85, `git -C ~/projects/oss/gsd-core show v1.25.0:docs/reference/autopause-contract.md`, `git -C ~/projects/oss/gsd-core show v1.25.0:hooks/lib/autopause-shared.js` lines 260-360, `git -C ~/projects/oss/gsd-core show v1.25.0:hooks/gsd-resume-hook.js` lines 95-300</read_first>
  <behavior>
    - autopause_pending_records lists only names matching `pending.<pid>.json` where pid is a positive decimal integer without a leading zero, in byte order, at most the first 64; each must be a regular non-symlink file of at most 4096 bytes holding a JSON object with a valid role id (`is_role_id`) in `role_id` and an RFC 3339 `created_at`; anything else is skipped as data, never an error. `pending.4242.claimed.json`, `resumed.4242.json`, `request.4242.json`, `request.4242.done.json`, `requested.s1.json`, `pending.0042.json`, `pending.x.json`, a 4097-byte file, a symlink, a JSON array, `role_id: "Bad Role"` and a missing or unparsable `created_at` give nothing. A `.planning/autopause` that is a symlink (or a `.planning` that is not a plain directory) gives nothing. A 65th valid name is never read.
    - keyed_handoff_names never lists anything under `.planning/autopause/`.
    - Owner Inbox, role `coordinator` with `HANDOFF.latest.coordinator.json` and a pending record for `coordinator` created 5 minutes before ctx.now: the handoff group has run None and command None, items[0] has result `autopause_pending`, id `<handoff name>#p1` and name `.planning/autopause/pending.4242.json`, handoff_no_command_reason gives `autopause resume in flight`, labels_of(item) is empty, and the group count and lane are unchanged.
    - The same record created 31 minutes before ctx.now, or naming another role: the group keeps `/gsd-resume-work --role coordinator` and has no pending item. A future created_at counts as fresh (upstream's `now - created > ttl` test).
    - After a completed resume (no latest slot, no claimed file, no continue-here, `autopause/` holding `pending.4242.claimed.json` and `resumed.4242.json`): no handoff group and no keyed handoff. After a failed resume (claimed file left): one claimed group reading `claimed by another session`, as today.
    - Session and claimed groups and the legacy pair are unaffected by any pending record; owner golden fixtures stay byte-identical.
  </behavior>
  <action>
(d) ADR-7025, Owner Inbox surfacing (read-only, bounded, never a command string):
1. src/state_reader/session_handoffs.rs: add constants `AUTOPAUSE_RECORD_MAX_BYTES: u64 = 4096` (the contract's record cap), `AUTOPAUSE_PENDING_ENTRY_CAP: usize = 64` (inferred, mirrors KEYED_HANDOFF_ENTRY_CAP, I-fpy-8) and `AUTOPAUSE_PENDING_TTL_MINUTES: i64 = 30` (upstream's default `autopause.pending_ttl_minutes`; the configured value is not read, I-fpy-7), a `pub(crate) struct AutopausePending { pub name: String, pub role_id: String, pub created_at: DateTime<Utc> }` and `pub(crate) fn autopause_pending_records(planning_dir: &Path) -> Vec<AutopausePending>` with the behavior above. Mirror upstream's stateDirIsPlain (lstat `.planning/` and `.planning/autopause/`; either present and not a directory gives nothing) and readSmallJson (lstat regular file, size cap, then read; the lstat-then-open race is accepted as I-89h-4's T-89h-01 was). Read only `role_id` and `created_at` out of the object; never keep or print any other field. Extend the module doc with the ADR-7025 record facts and the resume hook's consume steps.
2. src/state_reader/owner_items/handoff.rs: HandoffRecord gains `pub autopause_pending: Vec<(String, DateTime<Utc>)>` (POSIX path relative to the project root, created_at), empty in every constructor; read_keyed_records reads the pending records lazily once per parse (like the `dirs` cache) and attaches, to a `KeyedHandoff::Latest { role_id }` record only, those whose role_id equals it. Freshness is NOT decided here (Layer A keeps times; Layer B decides with ctx.now, as staleness already is). Pending records never enter ProjectState or pause_context, so `DISCLOSED_PROMPT_INPUTS` (src/registry.rs) needs no entry; record that as checked.
3. src/state_reader/owner_items/mod.rs: add `pub const AUTOPAUSE_PENDING_RESULT: &str = "autopause_pending";` beside CONTINUE_HERE_RESULT, and make handoff_no_command_reason return `Some("autopause resume in flight")` for a Handoff group whose items include an AUTOPAUSE_PENDING_RESULT item, before the file-name classification (no new OwnerGroup field, as the I-nhe-3 precedent).
4. src/state_reader/owner_items/rules.rs handoff_groups: for a Latest record with at least one pending entry no older than AUTOPAUSE_PENDING_TTL_MINUTES at ctx.now, push one signal_item per fresh entry FIRST (before the continue-here items, so MAX_ITEMS never hides it): id `{base}#p{k}`, name the record path, result AUTOPAUSE_PENDING_RESULT, reason a short sentence saying a /clear is in flight and the autopause resume hook takes this handoff (choose wording that labels_of turns into no label; the test pins it), and leave run and command None for that group. labels.rs is not changed. The inbox row phrase (src/inbox.rs) and `v` (src/ui/screens/owner_actions.rs) already read handoff_no_command_reason, so they show the reason with no edit there.
5. Docs: docs/OWNER-INBOX.md "Actions" gains one sentence (a role handoff whose role has a fresh autopause pending record has no command; its row and `v` say `autopause resume in flight`; the record path is its first item). docs/SCRIPTING.md: the `groups[].command` row adds this null case, the `items[].result` row adds `autopause_pending`. (Two short doc edits ride with the behavior they describe, which is why this task lists six files.)

(d) checks to record, no code: session-store.cts has no v1.24.0..v1.25.0 diff (`git -C ~/projects/oss/gsd-core diff --stat v1.24.0 v1.25.0 -- src/session-store.cts`); autopause-shared.js classifyHandoffName equals session_handoffs.rs's grammar; a completed resume leaves no handoff (pinned by the test above); the claim marker `.planning/.handoff-claim.<role>` is no HANDOFF name; the dashboard pause (ProjectState) is unchanged by autopause records (decision: surfaced in the Owner Inbox only, I-fpy-7).

(c), (f), (g) and the no-surface parts of (e): run and record each result for the SUMMARY.
- (c) #6531: `grep -rn 'BATCH.json' src/ tests/` and `git -C ~/projects/oss/gsd-core show 0fd8eff1d --stat`; expected: no reader, quick-batch item SUMMARYs still land in `.planning/quick/<id>-<slug>/`.
- (f) #6887 / #7008: `git -C ~/projects/oss/gsd-core diff --stat v1.24.0 v1.25.0 -- agents/ gsd-core/workflows/`, grep that diff for `worktree-agent-`, `.claude/worktrees/` and `isolation`, `ls ~/.claude/agents/ | grep -c compact`, and confirm src/launcher links the agents directory whole and src/agents/fixers.rs matches `gsd-code-fixer` exactly; expected: no surface, worktree and branch naming unchanged (src/agents/worktrees.rs reads `.claude/worktrees/agent-*` and `worktree-agent-*`).
- (g) #5991 / #5329: `git -C ~/projects/oss/gsd-core diff v1.24.0 v1.25.0 -- capabilities/codex/capability.json tests/fixtures/install-tree/codex.json src/install-engine.cts`; confirm the `<config home>/gsd-core/VERSION` path src/state_reader/gsd_install.rs reads is unchanged; expected: no surface.
- (e) #6506 order line and #6509 `Also planned:` line are STATE.md-body / ROADMAP-prose writes gsdmm does not read (it reads STATE.md frontmatter only; #6509 now keeps the executing `current_phase`, which gsdmm reads as before); #6176 is already in state_md::is_milestone_terminal and app.rs classify_status, its routing side belongs to 261212-fpz.
- Note for 261212-fpz in the SUMMARY: router::decide is unchanged for halted plans and their blocked dependents (upstream's init.manager / smart-entry also count a halted plan as summarized and route a phase with unsummarized blocked plans to execute-phase); the #3345 blocked-SUMMARY filter is the one reader change that can move a router input.

Write the tests first (session_handoffs.rs, handoff.rs and rules.rs `mod tests`; reuse the existing `project()` / `handoffs(root)` helpers and the rules.rs Context builder with a fixed now). Commit path-scoped, for example `feat(inbox): hold the resume command while an autopause resume is in flight (gsd-core ADR-7025)`.
  </action>
  <verify>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && rtk bypass cargo test --locked --lib -- state_reader:: inbox:: ui::screens::owner_actions:: ui::screens::inbox::</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && rtk bypass cargo test --locked --test owner_digest</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/session_handoffs.rs | grep -cF 'pub(crate) fn autopause_pending_records'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/owner_items/mod.rs | grep -cF 'AUTOPAUSE_PENDING_RESULT'  # [HEAD=0 EXPECT>=2]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && grep -v '^\s*//' src/state_reader/owner_items/rules.rs | grep -cF 'AUTOPAUSE_PENDING_RESULT'  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cd /home/blk/projects/oss/gsd-meta-manager && cargo fmt --check</automated>
  </verify>
  <done>A fresh pending autopause record holds the role handoff's resume command and says why; every other record shape changes nothing; a completed resume leaves no group; owner golden fixtures byte-identical; (c), (f), (g) and the remaining (d)/(e) checks have recorded results; committed.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project `.planning/` files -> gsdmm readers | PLAN/SUMMARY frontmatter, STATE.md, ROADMAP.md and `.planning/autopause/*.json` come from a repository the user may have cloned; all of it is untrusted data |
| reader output -> TUI / `inbox --json` | plan ids, paths and statuses reach the terminal and scripts |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-fpy-01 | Denial of service | disk_status.rs plan_depends_on and the halt propagation | medium | mitigate | plan files are already read through READ_TEXT_CAP; at most 256 depends_on tokens per plan; resolution only against surviving plans; Kahn's algorithm is linear in plans plus edges and a cycle fails closed instead of looping |
| T-fpy-02 | Tampering (terminal injection) | Waves pane rows, title and Execute marker | medium | mitigate | blocked_by keeps only resolved plan stems (scanned filenames), never raw depends_on text; rows keep drawing ids through the existing `shown()` escape; the title and marker hold authored glyphs and integers only |
| T-fpy-03 | Tampering | session_handoffs.rs autopause_pending_records | medium | mitigate | name grammar `pending.<positive pid>.json`, byte-order cap of 64, lstat regular non-symlink file, 4096-byte cap, plain-directory check on `.planning/` and `.planning/autopause/`, `role_id` validated by is_role_id, `created_at` parsed as RFC 3339; only those two fields are read |
| T-fpy-04 | Information disclosure | autopause records and the Owner Inbox | low | mitigate | no command string is read, kept or printed (the records hold none; the reader extracts role_id and created_at only); the item shows a path gsdmm built from a validated name |
| T-fpy-05 | Denial of service | a planted fresh pending record hides a role handoff's resume command | low | accept | display-only effect, bounded by the 30-minute TTL against the record's own created_at; the handoff file and its continue-here items stay listed and openable |
| T-fpy-06 | Information disclosure | prompt-input disclosure (DISCLOSED_PROMPT_INPUTS) | low | mitigate | autopause records stay out of ProjectState and pause_context, so no new file reaches a model seam and the disclosure list stays accurate |
| T-fpy-SC | Tampering | npm/pip/cargo installs | high | accept | no package install or dependency change in this plan (Cargo.toml and Cargo.lock untouched) |
</threat_model>

<verification>
- After each task: its targeted `rtk bypass cargo test --locked --lib -- …` run green (read the raw output; never pipe test output through grep, tail or head), `cargo fmt --check` clean, its grep gates at their EXPECT values.
- After Task 1: `rtk bypass cargo test --locked --test driver_router_conformance` green against the installed gsd-core 1.25.0 with no SKIP line in the output.
- After Task 3: `rtk bypass cargo test --locked --test owner_digest` green (golden fixtures byte-identical).
- The coordinating wrapper runs the full suite and clippy once at the end of the batch; do not run them per task.
- `git status` clean except files another batch item owns; every commit path-scoped; `.planning/STATE.md` position and `docs/GSD-CORE-SYNC.md` untouched; `Cargo.toml` not bumped.
</verification>

<success_criteria>
- Area (a) ported: halted and blocked plans visible in the Waves pane and on Execute fractions, the #3345 blocked-SUMMARY rule ported, router parity kept.
- Area (b) ported: YAML null spellings and empty `current_phase` mean no phase.
- Area (e) ported where gsdmm reads the format (Progress Status token rule; 15.2.1 / 15.3 pinned) and recorded as no surface for the order line, `Also planned:` and the already-handled `Awaiting next milestone`.
- Area (d) ported: a fresh pending autopause record holds the inbox resume command with a stated reason; consumed handoffs disappear; grammar unchanged.
- Areas (c), (f), (g) verified and recorded as no gsdmm surface with the commands and results.
- SUMMARY lists every area with its upstream issue numbers, the commit that ported it or the evidence for no surface, and the decisions I-fpy-1..N, each marked inferred.
</success_criteria>

<output>
Create `/home/blk/projects/oss/gsd-meta-manager/.planning/quick/261212-fpy-re-port-gsdmm-planning-readers-and-agent-session-conventions/261212-fpy-SUMMARY.md` when done. Besides the template sections it must carry a table with one row per area (a) to (g): area, upstream issues and commit shas, ported (gsdmm commit) or "No gsdmm surface" with the evidence (the command run and its result), and the decisions I-fpy-N (inferred, none made by a human), plus the note for 261212-fpz about router::decide. Quick task 261212-fpz reads this SUMMARY to write the v1.25.0 sync record, so state facts, not plans.
</output>
