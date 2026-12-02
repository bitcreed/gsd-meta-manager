---
quick_id: 261201-nhc
mode: quick-batch
phase: quick-261201-nhc
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/phase_identity.rs
  - src/app.rs
  - src/ui/screens/detail.rs
  - src/ui/roadmap_graph.rs
  - src/ui/roadmap_view.rs
  - docs/GSD-CORE-SYNC.md
  - .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md
  - .planning/STATE.md
autonomous: true
requirements: [QUICK-261201-nhc]

must_haves:
  truths:
    - "A custom project draws its phase ids bare in every label that used the `P` prefix: dashboard `AUTH: Login` / `PRODUCT-PRICING: Pricing`, workstream line `... PRODUCT-BOUNDARY: Boundary`, Phases list `AUTH: Login`, narrow Waves breadcrumb `‹ AUTH Login`, Roadmap workstream Start-now entry `ws <tag> AUTH Login`."
    - "A bracket project draws the display form bare in the same labels: `[GSD.02] 05: Real work` (dashboard, Phases list), `‹ [GSD.02] 05 Real work` (breadcrumb)."
    - "Numeric, decimal and M-NN phases keep the prefix (`P5: Real work`, `P07.1`, `P3-01`); a legacy-shaped id declared in a custom project keeps it (`P2`); every project that is neither custom nor bracket draws byte-identical labels (UAT test 12 invariant)."
    - "The agents cell (`src/agents/waves.rs`, already bare for a non-numeric id) and the owner cell `ph …` are unchanged; a label never reaches a command (commands still spell through `command_spelling`)."
    - "40-UAT.md test 14 reads `result: pass` with the user decision and the two fix commits; the UAT frontmatter is `status: complete`, written by `uat.complete-session`; `phase uat-passed 40 --uat-only` returns `passed: true`."
    - "STATE.md stays at `current_phase: 39`, `status: verifying`; only its Stopped At and Last Activity text change, through `state update`."
    - "Gates green: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`."
  artifacts:
    - path: src/state_reader/phase_identity.rs
      provides: "IdentityContext::is_numbered and IdentityContext::phase_label (the one label rule)"
      contains: "pub fn phase_label("
    - path: src/ui/roadmap_graph.rs
      provides: "PhaseFacts.numbered (default true from layout_list)"
      contains: "pub numbered: bool"
    - path: .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md
      provides: "test 14 passed with the user decision and fix commits; status complete"
      contains: "quick 261201-nhc"
  key_links:
    - from: src/app.rs
      to: src/state_reader/phase_identity.rs
      via: "phase_display_label and format_workstream_display call IdentityContext::phase_label"
    - from: src/ui/screens/detail.rs
      to: src/state_reader/phase_identity.rs
      via: "phase_list_label_with and the narrow Waves breadcrumb call IdentityContext::phase_label"
    - from: src/ui/screens/detail.rs
      to: src/ui/roadmap_view.rs
      via: "roadmap_model_at's identity post-pass sets PhaseFacts.numbered via IdentityContext::is_numbered; start_now_line reads it"
    - from: .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md
      to: ~/.claude/gsd-core/bin/gsd-tools.cjs
      via: "query uat.complete-session writes status complete and commits"
---

<objective>
Drop the numeric `P` prefix from custom and bracket phase labels (user decision on phase-40 UAT test 14), keep it for numeric and decimal phases, then close UAT test 14 and phase 40's UAT through the verify workflow's own steps and gsd-tools verbs without moving STATE.md off Phase 39 `verifying`.

Purpose: phase 40's D-17 layout `P{id}: name` glued a `P` to ids that are not phase numbers (`PPRODUCT-PRICING`, a `P` before a bracket). The user decided: numeric/decimal keep `P34`; custom and bracket ids are shown bare (`PRODUCT-PRICING: Pricing`, `[GSD.02] 05: Real work`); the truncated owner cell `ph PRODUCT-BOUNDA…` is fine.
Output: one label rule in `IdentityContext` used by every site that builds the prefix, tests pinning the new and unchanged forms, the sync record corrected, UAT test 14 recorded as passed and the phase-40 UAT completed.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@/home/blk/projects/rust/gsd-meta-manager/CLAUDE.md
@/home/blk/projects/rust/gsd-meta-manager/.planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md

Batch rules that bind this plan: run every command from your own worktree root (`cd "$(git rev-parse --show-toplevel)"`), never from the main checkout; path-scoped conventional commits (`git commit -m ... -- <paths>`; never `git add -A` / `git add .`), one commit per task for Tasks 1-2 with the session's Co-Authored-By / Claude-Session trailers; US spelling; no release, tag or Cargo.toml version bump; never touch ROADMAP.md, phase 39 artifacts, `.planning/musk/ledger.jsonl`, or any phase-40 file other than 40-UAT.md; STATE.md changes only through `gsd-tools state` verbs; the app never writes GSD's files; use `rtk bypass <cmd>` whenever a check depends on raw output (rtk strips cargo's `test result:` lines). Siblings 261201-nhe and 261201-nhf edit Next-sync items 11 and 10 of docs/GSD-CORE-SYNC.md: touch only the item-8 passage named in Task 2. `G` below means `~/.claude/gsd-core/bin/gsd-tools.cjs` run with `node` (installed gsd-core 1.24.0; `gsd_run` on PATH is the same launcher).

<verified_facts>
Checked at planning time against HEAD f0b4e33b; the executor need not re-derive these.

F1. Every site that builds the `P` prefix (`rtk bypass grep -rnE '[^A-Za-z_]P\{[a-z_.0-9]*\}' src`):
  - `src/app.rs:350-385` `phase_display_label`: numeric branch `format!("P{}: {}", phase_num, phase_name)` (:384, keep byte-identical); custom/bracket branch `format!("P{shown}: {phase_name}")` (:373) where `shown = state.identity.display_id(&active_id).unwrap_or(active_id)`; comment :362-365.
  - `src/app.rs:470-480` `format_workstream_display`: `format!("{marker} {recovered}{label} P{number}: {name}")` (:479), `number = ws.state.identity.display_id(&id).unwrap_or(id)`; comment :470-471.
  - `src/ui/screens/detail.rs:8681-8686` narrow Waves breadcrumb: `"\u{2039} {}P{} {}"` with `workstream_prefix(entry)`, `shown_phase(entry.owner, &phase.number)`, `shown(&phase.name)`.
  - `src/ui/screens/detail.rs:10476-10498` `phase_list_label_with`: `"P{}: {}"` with `shown_phase_with(identity, &phase.number)`; rustdoc :10476-10478 names the old forms. Workstream rows of the Phases list reuse it behind `workstream_prefix` (:8716-8733).
  - `src/ui/roadmap_view.rs:804-809` `start_now_line`: scoped branch `format!(" {} P{} {}", scope.tag, p.id, p.name)`; unscoped branch is already bare. `p.id` is the display id (set by detail.rs's post-pass) and the view holds no IdentityContext.
  - `src/agents/waves.rs:1063-1068` agents cell: `PlanPhase::Num` -> `P{padded}`, `PlanPhase::Id` -> display or id bare. Already the requested form: no change.
  - Owner cell `ph {}` (`src/inbox.rs:500-504`, TUI inbox): user said fine; no change.
F2. `PhaseFacts` (`src/ui/roadmap_graph.rs:484-...`) is built in exactly one literal, `layout_list` (:1058). The identity post-pass is in `roadmap_model_at` (`src/ui/screens/detail.rs:4130-4150`): per facts it picks the scope's identity and replaces `facts.id` with `identity.display_id(&facts.id)`; at that point `facts.id` is the raw canonical key for bracket and `esc(raw)` for custom.
F3. `src/state_reader/phase_identity.rs`: private `is_legacy_shaped` (:162-193, upstream `LEGACY_PHASE_ID_RE`: `7`, `07.1`, `3-01`, `4a` are; `AUTH`, `AB-29`, `GSD.02-05` are not); `IdentityContext::is_custom` (:775), `is_bracket` (:780), `display_id` (:787, Some only for a bracket project's canonical key). Test helpers: `custom_config(code)` (:1457), `bracket_ctx(milestone)` (:1944, code `GSD`).
F4. Tests that pin the old forms: `src/app.rs` `a_custom_project_s_dashboard_label_names_its_active_phase_by_its_id` (:4779-4794), `a_custom_workstream_line_names_its_focus_phase_by_its_id` (:4796-4823), `a_bracket_project_s_dashboard_label_draws_the_display_form` (:4825-4844); `src/ui/screens/detail.rs` `the_pipeline_list_label_draws_custom_and_bracket_ids` (:38706-38720), `the_phases_tab_names_a_custom_phase_by_its_id_and_spells_the_plan_hint` (:38789, `text.contains` of the P form), `the_verify_hint_spells_bracket_phases_by_milestone` (:38844, same). The detail pane also draws `Phase AUTH: Login` / `Phase [GSD.02] 05: Real work`, so a bare-form `contains` check alone passes vacuously: those tests must also assert the P-glued form is absent. Numeric breadcrumb pin: `waves_pane_at_80_cols_focus_goes_full_width` (:33540-33600, `‹ P5 Narrow`). Fixtures: `custom_identity_state` (:38491), `bracket_identity_state` (:38520), `fixture_state("daily-vow")` with `roadmap_model_for` (:30865). Roadmap view model builder example: `empty_workstream_model` (`src/ui/roadmap_view.rs:3133-3170`, `layout_list` with scoped `ListNode`s).
F5. `docs/GSD-CORE-SYNC.md:1957-1958` (Next-sync item 8, "Done at Phase 40 ... What landed") names the two P-glued TUI display forms. No test pins that text.
F6. gsd-tools 1.24.0: `uat` subcommands are only `render-checkpoint, classify-coverage, complete-session`; there is no verb that records one UAT row. verify-work.md `process_response` (:399-506) has the workflow itself edit the row and the Summary counts; `complete_session` (:525-542) then runs `query uat.complete-session "<uat>" --message "test({phase}): complete UAT - {passed} passed, {issues} issues"`, which computes `status`, writes `updated`, clears Current Test and commits (dry-run on a scratch copy: `changed: true, status: complete, committed: true`; STATE untouched). `phase uat-passed` is a predicate (verify-work :662, :716): `--uat-only` checks rows only; `--require-verification` also needs a fresh passing 40-VERIFICATION.md.
F7. 40-VERIFICATION.md is `human_needed` with `covered_digest` over 17 covered files, including `src/app.rs`, `src/state_reader/phase_identity.rs`, `src/ui/roadmap_graph.rs`, `src/ui/roadmap_view.rs`, `src/ui/screens/detail.rs`, `docs/GSD-CORE-SYNC.md`, `src/inbox.rs`. Any change to them makes `query verification.status` report `stale` (route `execute-phase`); verify-work says a stale report is refreshed only by execute-phase's verify step (`execute-phase/steps/verify-phase-goal.md`, which spawns a `gsd-verifier` agent), and it never rewrites VERIFICATION.md itself except the `human_needed` -> `passed` canonicalization (:647-672). A `gsd-executor` has no Agent tool. Precedent: commit ff7fb674 re-verified phase 40 after the earlier UAT fixes.
F8. ROADMAP.md already marks Phase 40 `[x]` (completed 2026-12-01); STATE.md is `current_phase: 39`, `status: verifying`, Stopped At "Phase 40 complete (executed, verified passed)" in the body and "Phase 40 complete (UAT test 14 awaits a human); Phase 39 ready to verify" in frontmatter, Last activity names "UAT 13/14 with test 14 ... awaiting a human". Dry-run on a scratch copy: `G state update "Stopped At" "<text>"` and `G state update "Last Activity" "<text>"` rewrite those (frontmatter mirrors follow) and leave `current_phase` and `status` unchanged; `G state get current_phase --pick current_phase` prints `39`, `G state get status --pick status` prints `verifying`.
F9. Quick-batch merges each item with `git merge --no-ff` (gsd-core `worktree-safety.cjs` :1275), so commit SHAs named in the UAT record survive the merge.
</verified_facts>

<inferred_decisions>
Decided without a human from the facts above; record each in the SUMMARY as INFERRED.

- I-nhc-1 "Numeric" is gsd-core's legacy shape (`is_legacy_shaped`): `5`, `07.1`, `3-01`, `4a` keep `P`. The prefix is dropped only in a custom project for an id that is not legacy-shaped and in a bracket project for an id that has a display form; every other project keeps `P` for every id, so numeric projects stay byte-identical (UAT test 12) and a legacy id declared in a custom project reads `P2`.
- I-nhc-2 One rule, two methods on `IdentityContext` (`is_numbered`, `phase_label`) beside `display_id`, used by all five prefix sites in F1. The Roadmap view gets the decision as a `PhaseFacts.numbered` flag from the existing identity post-pass, because the view holds no IdentityContext and `p.id` is already the display id (a custom id may itself start with `P`, so the label text cannot be sniffed).
- I-nhc-3 Test 14 is recorded in test 9's shape (pass after a fixed issue: `initially: issue`, `reported:`, `severity: cosmetic`, `fixed_by:`, `evidence:`), with a `## Fixed During UAT` bullet. No per-row verb exists (F6), so the row edit is the verify workflow's own `process_response` step; completion goes through `uat.complete-session`.
- I-nhc-4 Re-verification is not done here. Tasks 1-2 change covered files (F7), and siblings 261201-nhd/nhe/nhf touch covered files too (`src/inbox.rs`, `docs/GSD-CORE-SYNC.md`), so one re-verify after the whole batch merges covers all of them; an executor cannot spawn the `gsd-verifier` the stale route needs. VERIFICATION.md is not hand-edited. The SUMMARY hands the re-verify to the batch coordinator.
- I-nhc-5 No transition: Phase 40 is already complete in ROADMAP.md (F8) and the transition would move STATE. Only STATE's Stopped At and Last Activity text, which would be wrong after this item, are corrected, through `state update`.
- I-nhc-6 The sync record's item-8 "What landed" list is corrected in place with a pointer to this quick task (a now-wrong claim about current behavior).
</inferred_decisions>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: One label rule in IdentityContext, wired end-to-end into the dashboard label and the workstream line</name>
  <files>src/state_reader/phase_identity.rs, src/app.rs</files>
  <behavior>
    - `a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare` (new, phase_identity.rs tests): default context: `5` -> `P5`, `07.1` -> `P07.1`, `3-01` -> `P3-01`, `AUTH` -> `PAUTH` (a non-custom project keeps today's rule); custom context (`IdentityContext { config: custom_config(Some("CCM")), ..Default::default() }`): `AUTH` -> `AUTH`, `PRODUCT-PRICING` -> `PRODUCT-PRICING`, `2` -> `P2`, `07.1` -> `P07.1`; bracket context (`bracket_ctx("v2.0")`): `GSD.02-05` -> `[GSD.02] 05`, `GSD.01-05` -> `[GSD.01] 05`; `is_numbered` is false exactly where `phase_label` is bare.
    - `a_custom_project_s_dashboard_label_names_its_active_phase_by_its_id`: `format_phase_display` == `"AUTH: Login"`.
    - `a_bracket_project_s_dashboard_label_draws_the_display_form`: `format_phase_display` == `"[GSD.02] 05: Real work"`.
    - `a_custom_workstream_line_names_its_focus_phase_by_its_id`: the line ends with `" PRODUCT-BOUNDARY: Boundary"` (leading space, so the P-glued form fails it).
    - Every existing numeric `format_phase_display` / `format_workstream_display` test in `app::` passes unchanged.
  </behavior>
  <action>
Write the tests first (red), then implement (green), per F1, F3, F4 and I-nhc-1/2.

1. In `src/state_reader/phase_identity.rs`, next to `IdentityContext::display_id` (:787), add two public methods with rustdoc that cites quick 261201-nhc (phase-40 UAT test 14) and says the result is display only, never an identity, key, path or command argument (as `display_for` says for T-40-06):
   - `is_numbered(&self, id: &str) -> bool`: whether a label draws `id` as a phase number behind `P`. False when the project is bracket (`is_bracket()`) and `display_id(id)` is Some; false when the project is custom (`is_custom()`) and `id` is not legacy-shaped (`is_legacy_shaped`); true otherwise (every project that is neither custom nor bracket, and every legacy-shaped id).
   - `phase_label(&self, id: &str) -> String`: `P` followed by `id` when `is_numbered(id)`, else `display_id(id)` falling back to `id`, bare. Unescaped, like `display_id`; callers keep escaping.
   Add the test `a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare` from the behavior block in the module's tests, using `custom_config` (:1457) and `bracket_ctx` (:1944).
2. In `src/app.rs` `phase_display_label`: leave the numeric branch (`PhaseNum` parses; :375-384) byte-identical. In the custom/bracket branch replace the `shown`/`P{shown}` construction with `state.identity.phase_label(&active_id)` followed by `: ` and the phase name. Rewrite the comment at :362-365 to the new forms (`AUTH: Login`, `[GSD.02] 05: Real work`; numeric ids keep `P`).
3. In `src/app.rs` `format_workstream_display`: build the phase part with `ws.state.identity.phase_label(&id)` (so a numeric focus still reads `P5`) and drop the literal `P` from the format string; update the comment at :470-471.
4. Update the three app.rs tests per the behavior block (F4).
5. Run `cargo fmt`, the verify command, then commit path-scoped: `fix(quick-261201-nhc): show custom and bracket dashboard labels without the P prefix` with the session trailers, `-- src/state_reader/phase_identity.rs src/app.rs`. Note the short SHA for Task 3.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && test "$(rtk bypass grep -c 'pub fn phase_label(' src/state_reader/phase_identity.rs)" -ge 1 && test "$(rtk bypass grep -c 'pub fn is_numbered(' src/state_reader/phase_identity.rs)" -ge 1 && test "$(rtk bypass grep -c 'fn a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare' src/state_reader/phase_identity.rs)" -ge 1 && test "$(rtk bypass grep -c '"AUTH: Login"' src/app.rs)" -ge 1 && test "$(rtk bypass grep -c '"\[GSD.02\] 05: Real work"' src/app.rs)" -ge 1 && test "$(rtk bypass grep -c '" PRODUCT-BOUNDARY: Boundary"' src/app.rs)" -ge 1 && rtk bypass cargo test --locked --lib -- app:: phase_identity:: && cargo fmt --check</automated>
  </verify>
  <acceptance_criteria>
    - `pub fn phase_label(` in phase_identity.rs [HEAD=0 EXPECT>=1]
    - `pub fn is_numbered(` in phase_identity.rs [HEAD=0 EXPECT>=1]
    - the new test fn in phase_identity.rs [HEAD=0 EXPECT>=1]
    - `"AUTH: Login"` in app.rs [HEAD=0 EXPECT>=1]
    - `"[GSD.02] 05: Real work"` in app.rs [HEAD=0 EXPECT>=1]
    - `" PRODUCT-BOUNDARY: Boundary"` in app.rs [HEAD=0 EXPECT>=1]
  </acceptance_criteria>
  <done>Every `app::` and `phase_identity::` lib test passes, numeric pins unchanged; custom and bracket dashboard labels and the workstream line read bare. One path-scoped commit.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Phases list, narrow Waves breadcrumb and the Roadmap's workstream Start-now entry follow the rule; sync record corrected; full gates</name>
  <files>src/ui/screens/detail.rs, src/ui/roadmap_graph.rs, src/ui/roadmap_view.rs, docs/GSD-CORE-SYNC.md</files>
  <behavior>
    - `the_pipeline_list_label_draws_custom_and_bracket_ids`: `phase_list_label_with` gives `"AUTH: Login"` for the custom AUTH phase and `"[GSD.02] 05: Real work"` for the bracket GSD.02-05 phase; the numeric two-argument equality stays.
    - `the_phases_tab_names_a_custom_phase_by_its_id_and_spells_the_plan_hint`: the rendered text contains `AUTH: Login` and contains no `PAUTH`.
    - `the_verify_hint_spells_bracket_phases_by_milestone`: the rendered text contains `[GSD.02] 05: Real work` and contains no `P[GSD`.
    - `a_narrow_waves_breadcrumb_draws_custom_and_bracket_ids_bare` (new, detail.rs): a focused Waves pane at 80x24 (the mechanics of `waves_pane_at_80_cols_focus_goes_full_width`) for the custom AUTH phase draws `‹ AUTH Login` and for the bracket 05 phase `‹ [GSD.02] 05 Real work`; give each fixture a plan file for the selected phase so the pane has a waves model.
    - `roadmap_model_marks_custom_and_bracket_phases_unnumbered` (new, detail.rs): `roadmap_model_for(&state, None, false, None)` has `numbered == false` for every phase of `custom_identity_state` and `bracket_identity_state`, and `numbered == true` for every phase of `fixture_state("daily-vow")`.
    - `a_workstream_start_now_entry_draws_a_custom_id_bare` (new, roadmap_view.rs): a model built with `layout_list` from scoped nodes (as `empty_workstream_model` does) where one Start-now phase has id `AUTH` and `numbered` set false and another has id `26` and `numbered` true: the rendered Start-now line contains `<tag> AUTH Login` and `<tag> P26 <name>` and no `PAUTH`.
    - `waves_pane_at_80_cols_focus_goes_full_width` (`‹ P5 Narrow`) and every other existing numeric test pass unchanged.
  </behavior>
  <action>
Tests first (red), then implement (green), per F1, F2, F4, F5 and I-nhc-2/6. Reuse `IdentityContext::phase_label` / `is_numbered` from Task 1; add no other helper.

1. `src/ui/screens/detail.rs` `phase_list_label_with` (:10476-10498): build the head as `shown(&identity.phase_label(&phase.number))`, then `: ` and `shown(&phase.name)`; the `Nw` marker logic stays. Rewrite the rustdoc at :10476-10478 to the new forms (`AUTH: Login`, `[GSD.02] 05: Real work`; numeric `P19: gitsafe` byte for byte). `shown` escapes per character, so the numeric label is unchanged.
2. `src/ui/screens/detail.rs` narrow breadcrumb (:8681-8686): format `‹ `, `workstream_prefix(entry)`, `shown(&entry.owner.identity.phase_label(&phase.number))`, a space, `shown(&phase.name)`; the numeric output stays `‹ P5 Narrow`.
3. `src/ui/roadmap_graph.rs`: add `pub numbered: bool` to `PhaseFacts` with a doc line (the id is a phase number and prose draws it behind `P`; false for a custom or bracket id, set by the Roadmap's identity post-pass; quick 261201-nhc); `layout_list`'s literal (:1058) sets `numbered: true`.
4. `src/ui/screens/detail.rs` identity post-pass in `roadmap_model_at` (:4130-4150): before `facts.id` is replaced by the display id, set `facts.numbered` from the chosen identity's `is_numbered(&facts.id)`, defaulting to true when no identity is found. Extend the comment above the loop by one sentence.
5. `src/ui/roadmap_view.rs` `start_now_line` (:804-809): in the scoped branch draw `P` before `p.id` only when `p.numbered`; the unscoped branch is unchanged. Update the comment (`ws v0.14 P26 …`, a custom workstream phase `ws v1.0 AUTH …`).
6. Tests per the behavior block: update the three existing detail.rs tests (each bare-form check paired with an absence check of the P-glued form, since `Phase AUTH: Login` already contains the bare text), add the three new tests in the files named there.
7. `docs/GSD-CORE-SYNC.md` lines 1957-1958 (item 8, "What landed", the Consumers bullet): replace the two P-glued TUI display examples with `AUTH: Login` and `[GSD.02] 05: Real work`, followed by a parenthetical that numeric phases keep `P5` and that the `P` before custom and bracket ids was dropped at quick task 261201-nhc after phase-40 UAT test 14. Change nothing else in the file.
8. Run `cargo fmt`, the verify command (full gates), then commit path-scoped: `fix(quick-261201-nhc): draw custom and bracket ids bare in the Phases list, breadcrumb and Roadmap` with the session trailers, `-- src/ui/screens/detail.rs src/ui/roadmap_graph.rs src/ui/roadmap_view.rs docs/GSD-CORE-SYNC.md`. Note the short SHA for Task 3.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && test "$(rtk bypass grep -c 'pub numbered: bool' src/ui/roadmap_graph.rs)" -ge 1 && test "$(rtk bypass grep -c 'fn a_narrow_waves_breadcrumb_draws_custom_and_bracket_ids_bare' src/ui/screens/detail.rs)" -ge 1 && test "$(rtk bypass grep -c 'fn roadmap_model_marks_custom_and_bracket_phases_unnumbered' src/ui/screens/detail.rs)" -ge 1 && test "$(rtk bypass grep -c 'fn a_workstream_start_now_entry_draws_a_custom_id_bare' src/ui/roadmap_view.rs)" -ge 1 && test "$(rtk bypass grep -c '"AUTH: Login"' src/ui/screens/detail.rs)" -ge 1 && test "$(rtk bypass grep -c '"\[GSD.02\] 05: Real work"' src/ui/screens/detail.rs)" -ge 1 && test "$(rtk bypass grep -c '261201-nhc' docs/GSD-CORE-SYNC.md)" -ge 1 && test "$(rtk bypass grep -c 'P\[GSD.02\] 05: Real work' docs/GSD-CORE-SYNC.md)" -eq 0 && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked</automated>
  </verify>
  <acceptance_criteria>
    - `pub numbered: bool` in roadmap_graph.rs [HEAD=0 EXPECT>=1]
    - each of the three new test fns in its file [HEAD=0 EXPECT>=1]
    - `"AUTH: Login"` in detail.rs [HEAD=0 EXPECT>=1]
    - `"[GSD.02] 05: Real work"` in detail.rs [HEAD=0 EXPECT>=1]
    - `261201-nhc` in docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT>=1]
    - the P-glued bracket example (`grep -c 'P\[GSD.02\] 05: Real work'`) in docs/GSD-CORE-SYNC.md [HEAD=1 EXPECT==0]
  </acceptance_criteria>
  <done>fmt, clippy `-D warnings` and the full `cargo test --locked` (oracle conformance against installed gsd-core 1.24.0, no `SKIP:`) are green; every prefix site from F1 follows the rule. One path-scoped commit.</done>
</task>

<task type="auto">
  <name>Task 3: Record UAT test 14 as passed and complete phase 40's UAT through the verify workflow's steps and verbs; STATE stays at 39 verifying</name>
  <files>.planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md, .planning/STATE.md</files>
  <precondition>Tasks 1 and 2 are committed in this worktree (`git log --oneline -2` shows both `fix(quick-261201-nhc)` commits) and `G state get current_phase --pick current_phase` prints `39`.</precondition>
  <action>
Follow verify-work.md's `process_response` and `complete_session` steps for phase 40 (F6), per I-nhc-3/4/5. Use the verbs named here; do not hand-edit anything a verb writes.

1. Confirm the verb set: `node G uat` must list only `render-checkpoint, classify-coverage, complete-session`. If 1.24.0 unexpectedly offers a verb that records one row, use it for step 2 instead of the edit and say so in the SUMMARY.
2. Row record (the workflow's own edit; F6). In 40-UAT.md test 14 keep the heading and `expected:` line; replace `result: [pending]` and the whole `reason:` block with, in test 9's field order: `result: pass`; `initially: issue`; `reported:` a quoted line giving the user decision (quick 261201-nhc): custom and bracket labels drop the numeric `P`, numeric and decimal phases keep `P34`, the truncated owner cell `ph PRODUCT-BOUNDA…` is fine; `severity: cosmetic`; `fixed_by:` the Task 1 and Task 2 short SHAs, comma-separated; `evidence: |` with 3-6 indented lines: the new forms (`PRODUCT-PRICING: Pricing`, `AUTH: Login`, `[GSD.02] 05: Real work`, breadcrumb `‹ AUTH Login`) and the unchanged numeric `P5: Real work`; the sites changed (dashboard label, workstream line, Phases list, narrow Waves breadcrumb, Roadmap workstream Start-now entry; agents cell already bare, owner cell unchanged); the tests that pin them; the gate results from Task 2. Under `## Fixed During UAT` append one bullet for test 14 naming both commits. In `## Summary` set `passed: 14` and `pending: 0`. Leave the frontmatter, `## Current Test` and `## Gaps` alone (the verb owns them).
3. Completion verb: `node G query uat.complete-session .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md --message "test(40): complete UAT - 14 passed, 0 issues"`. Expect `changed: true`, `status: complete`, `committed: true`; it commits the UAT file. If it reports `committed: false`, commit with `node G query commit` and the same message, `--files` the UAT path.
4. UAT predicate: `node G phase uat-passed 40 --uat-only` must print `passed: true` (exit 0).
5. Verification state, recorded not forced (F7, I-nhc-4): run `node G query verification.status .planning/phases/40-custom-and-bracket-phase-identity` and `node G phase uat-passed 40 --require-verification`; copy `status`, `route`, `passed` and `blockers` verbatim into the SUMMARY. The expected status is `stale` (Tasks 1-2 changed covered files): do not edit 40-VERIFICATION.md and do not run `frontmatter.set` on it. Only if the status is `human_needed` instead, apply verify-work's canonicalization (:659-672: after the `--uat-only` pass, `node G query frontmatter.set <the file verification.resolve-file returns> --field status --value passed`, committed with `node G query commit "docs(40): canonicalize verification after UAT 14/14" --files <that file>`) and re-run `--require-verification`. Write a "Follow-up for the batch coordinator" section in the SUMMARY: after every batch item has merged (261201-nhd/nhe/nhf also touch covered files), re-verify phase 40 through `/gsd-verify-work 40` (its stale route runs execute-phase's verify step), then `phase uat-passed 40 --require-verification` must pass.
6. No transition (I-nhc-5): do not run transition.md, `phase complete`, `state complete-phase`, `state begin-phase` or anything else that moves the position.
7. STATE text (F8): `node G state update "Stopped At" "Phase 40 UAT complete 14/14 (re-verify after quick 261201-nhc pending); Phase 39 ready to verify"` and `node G state update "Last Activity" "$(date +%F) — Phase 40 UAT test 14 passed after the label fix (quick 261201-nhc); position stays Phase 39 (verifying) [inferred]"`. Then `node G state get current_phase --pick current_phase` must print `39` and `node G state get status --pick status` must print `verifying`; if either moved, restore it with `state update` and say so in the SUMMARY. Commit: `node G query commit "docs(state): phase 40 UAT complete, position stays at phase 39 verifying" --files .planning/STATE.md`.
8. Finish with `git status --porcelain` clean for `.planning/phases/40-custom-and-bracket-phase-identity` and `.planning/STATE.md`.
  </action>
  <verify>
    <automated>cd "$(git rev-parse --show-toplevel)" && G=~/.claude/gsd-core/bin/gsd-tools.cjs && test "$(rtk bypass grep -c '^status: complete' .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md)" -ge 1 && test "$(node $G phase uat-passed 40 --uat-only | rtk bypass grep -c '"passed": true')" -ge 1 && test "$(node $G state get current_phase | rtk bypass grep -c '"current_phase": "39"')" -eq 1 && test "$(node $G state get status | rtk bypass grep -c '"status": "verifying"')" -eq 1 && test "$(rtk bypass grep -c '^fixed_by: ' .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md)" -ge 2 && test "$(rtk bypass grep -c 'quick 261201-nhc' .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md)" -ge 1 && test -z "$(git status --porcelain -- .planning/phases/40-custom-and-bracket-phase-identity .planning/STATE.md)"</automated>
  </verify>
  <acceptance_criteria>
    - `grep -c '^status: complete' 40-UAT.md` -ge 1 [HEAD=0 EXPECT>=1 @f0b4e33b]
    - `node G phase uat-passed 40 --uat-only | grep -c '"passed": true'` -ge 1 [HEAD=0 EXPECT>=1 @f0b4e33b]
    - `node G state get current_phase | grep -c '"current_phase": "39"'` -eq 1 [HEAD=1 EXPECT==1 @f0b4e33b GUARD MUTATION: running `phase complete 40` or the transition workflow moves current_phase off 39, as phase.complete did before f0b4e33b]
    - `node G state get status | grep -c '"status": "verifying"'` -eq 1 [HEAD=1 EXPECT==1 @f0b4e33b GUARD MUTATION: the same transition rewrites status]
    - `grep -c '^fixed_by: ' 40-UAT.md` -ge 2 [HEAD=1 EXPECT>=2 @f0b4e33b]
    - `grep -c 'quick 261201-nhc' 40-UAT.md` -ge 1 [HEAD=0 EXPECT>=1 @f0b4e33b]
  </acceptance_criteria>
  <done>Test 14 is passed with the user decision and both fix commits, the UAT is complete through the verb, STATE still points at Phase 39 `verifying`, the phase-40 dir and STATE.md are committed, and the SUMMARY carries the verification status, the `--require-verification` result and the coordinator follow-up.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project `.planning/` -> gsdmm labels | phase ids and names of a registered project are untrusted text drawn in the TUI |
| gsdmm label -> launched GSD command | a label must never be used as a command argument |
| executor -> GSD planning files | the UAT record and STATE text are written through the verify workflow and gsd-tools verbs |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-nhc-01 | Tampering / Spoofing | label escaping in `phase_list_label_with`, the breadcrumb, `format_phase_display` callers, roadmap `p.id` | medium | mitigate | `phase_label` returns unescaped text like `display_id`; every TUI site keeps wrapping the whole label in `shown` / `render_for_terminal`, and the Roadmap still draws the layout-escaped `p.id`; no new raw sink (Task 1 step 1, Task 2 steps 1-2, 5) |
| T-nhc-02 | Elevation | a label reaching a command | medium | mitigate | `phase_label` is documented display only; hints and launches keep spelling through `command_spelling` / `hint_token`, untouched by this plan; existing hint tests (`/gsd-plan-phase AUTH`, `/gsd-plan-phase 05 --gaps`) stay green in Task 2 |
| T-nhc-03 | Spoofing | a custom id shaped like `P5` drawn bare next to numeric `P5` in one custom project | low | accept | Both are the project's own ids; the detail pane heading (`Phase P5` vs `Phase 5`) and commands keep them apart; same exposure the custom id already had in the Roadmap id column |
| T-nhc-04 | Repudiation / Tampering | UAT and STATE records | low | mitigate | Row edit only where no verb exists (F6), completion through `uat.complete-session`, STATE through `state update`; the record names the fix commits, which survive the `--no-ff` merge (F9); VERIFICATION.md is not touched |
| T-nhc-SC | Tampering | npm/pip/cargo installs | high | accept | No dependency is added; `Cargo.lock` is untouched (`--locked` gates) |
</threat_model>

<verification>
- Task 1 end-to-end: fixture projects on disk through `parse_project_state` -> `IdentityContext::phase_label` -> `format_phase_display` / `format_workstream_display` give `AUTH: Login`, `[GSD.02] 05: Real work`, `... PRODUCT-BOUNDARY: Boundary`; numeric pins unchanged.
- Task 2: the Phases list, the narrow breadcrumb and the Roadmap Start-now entry follow the same rule (unit and render tests), the sync record is corrected, and the full gates pass: `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked`.
- Task 3: 40-UAT.md `status: complete` with test 14 passed and naming both fix commits; `phase uat-passed 40 --uat-only` passes; STATE at 39 `verifying`; verification status and the coordinator follow-up in the SUMMARY.
</verification>

<success_criteria>
- Custom and bracket phases read bare (`PRODUCT-PRICING: Pricing`, `[GSD.02] 05: Real work`) everywhere the `P` prefix was built; numeric and decimal phases keep `P34`; numeric projects are byte-identical.
- Phase-40 UAT is complete (14/14) through the verify workflow's verb, and STATE.md still points at Phase 39 `verifying`.
- Gates green; two path-scoped fix commits plus the verb-made UAT and STATE commits.
</success_criteria>

<output>
Create `.planning/quick/261201-nhc-phase-label-fix-from-uat-phase-40-uat-test-14-custom-and-bra/261201-nhc-SUMMARY.md` when done: record I-nhc-1..6 as INFERRED, the fix SHAs, gate results, the `verification.status` and `--require-verification` output, and the follow-up for the batch coordinator (re-verify phase 40 after the batch merges).
</output>
