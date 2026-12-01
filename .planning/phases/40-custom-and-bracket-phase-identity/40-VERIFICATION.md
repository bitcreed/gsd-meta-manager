---
phase: 40-custom-and-bracket-phase-identity
verified: 2026-12-01T20:05:00Z
status: human_needed
score: 8/8 must-haves verified
covered_files:
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-01-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-01-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-02-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-02-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-03-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-03-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-04-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-04-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-05-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-05-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-06-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-06-SUMMARY.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-07-PLAN.md"
  - ".planning/phases/40-custom-and-bracket-phase-identity/40-07-SUMMARY.md"
  - "docs/GSD-CORE-SYNC.md"
  - "docs/SCRIPTING.md"
  - "src/agents/waves.rs"
  - "src/app.rs"
  - "src/archive.rs"
  - "src/driver/router.rs"
  - "src/inbox.rs"
  - "src/next_cli.rs"
  - "src/state_reader/disk_status.rs"
  - "src/state_reader/phase_identity.rs"
  - "src/state_reader/roadmap_md.rs"
  - "src/status_cli.rs"
  - "src/ui/roadmap_graph.rs"
  - "src/ui/roadmap_view.rs"
  - "src/ui/screens/detail.rs"
  - "src/ui/screens/owner_block.rs"
  - "tests/driver_router_conformance.rs"
covered_digest: "v4:sha256:f5bc2073723798e427f29b2677497f22356d1e5fbc42e77fba5e5195ce4fff98"
behavior_unverified: 0
overrides_applied: 0
re_verification:
  previous_status: passed
  previous_score: 8/8
  gaps_closed: []
  gaps_remaining: []
  regressions: []
human_verification:
  - test: "Read the dashboard and the Phases list of a custom and a bracket project (UAT test 14)"
    expected: "`PPRODUCT-PRICING: Pricing`, `P[GSD.02] 05: Real work` and the owner cell `ph PRODUCT-BOUNDA…` are clear enough to tell which phase is meant"
    why_human: "Subjective legibility of the D-17 `P{id}: name` layout (the glued `P` before a bracket id reads crowded per 40-UI-REVIEW.md); no test can judge it. Already recorded as pending in 40-UAT.md"
---

# Phase 40: Custom and bracket phase identity Verification Report

**Phase Goal:** A project that names its phases with gsd-core's custom ids (`phase_naming: "custom"`, `.phase-id` markers, directories such as `CCM-PRODUCT-BOUNDARY-slug`, headings such as `### Phase PRODUCT-BOUNDARY:`) or bracket ids (`### [GSD.02] 05:` headings, `GSD.02-05-slug` directories) shows and routes its phases exactly as gsd-core v1.24.0 reads them, instead of having them skipped; numeric, decimal and milestone-prefixed phases behave exactly as before. Completes the bracket branch of the phase-scoped report check left open by quick task 261201-89i.
**Verified:** 2026-12-01
**Status:** human_needed (all 8 truths verified; one subjective legibility check, UAT test 14, is still open)
**Re-verification:** Yes. The earlier report (passed, 8/8) went stale when `docs/GSD-CORE-SYNC.md` changed, and three source commits landed during `/gsd-verify-work 40`: `aaf36624`, `52f170a1` and `626b99e8`.

ROADMAP.md lists no numbered Success Criteria for this phase, only the goal and "Verification: Automatic". The truths are derived from the goal and PID-01..06, as in the first report. This run re-checked every truth against the current tree: the changed files were read in the diffs, the tests were re-run, the oracle conformance was re-run against the installed gsd-core 1.24.0, and a throwaway bracket project was driven through the built binary.

## What changed since the first verification

| Commit | Files | Effect on the truths |
|--------|-------|----------------------|
| `aaf36624` | `src/ui/screens/owner_block.rs` | The Owner block "closes after" header now draws bracket display ids. Display only; the digest keeps canonical keys. Touches truth 6. |
| `52f170a1` | `src/ui/roadmap_graph.rs`, `src/ui/roadmap_view.rs`, `src/ui/screens/detail.rs` | `id_cap(room)` replaces the fixed 16-cell cap; custom and bracket ids that still do not fit are cut from the front (`truncate_head`). Numeric ids keep the 8-cell cap and the tail cut. Fixes the incremental review's WR-01. Touches truths 6 and 7. |
| `626b99e8` | `src/ui/screens/owner_block.rs`, `src/state_reader/phase_identity.rs` | `display_gate` destructures `ClosesAfter` whole (a new phase list is now a compile error); the `IdentityContext::cmp` rustdoc is corrected. No behavior change. |

I read all three diffs. `display_gate` maps every phase-bearing field (`phases_open`, `not_built`, the four lane lists) through `phase_identity::display_for(digest.phase_convention, ..)` and copies the four counts. The numeric and custom branch falls back to the id unchanged. `fit_id` cuts from the front only when `model.wide_ids` (custom or bracket scope) is set, so numeric rendering is untouched.

## Goal Achievement

### Observable Truths

| # | Truth | Status | Evidence |
|---|-------|--------|----------|
| 1 | PID-01: phase identity is read as gsd-core reads it under the project's config, with gsd-core's ordering and equality; numeric, decimal and `M-NN` ids keep value, order and spelling | VERIFIED | `src/state_reader/phase_identity.rs` (`IdentityContext`, `BracketRank` total order). `the_bracket_order_is_transitive_over_a_mixed_list` passes in my run. The `626b99e8` change to this file is rustdoc only. |
| 2 | PID-02: the ROADMAP reader recognizes custom and bracket headings and checklist rows, so those phases get name, goal, status and milestone scope instead of being skipped | VERIFIED | Re-run live on a fresh bracket tree (`[GSD.02] 01` and `05` headings, bracket config): `status --json` gave `progress 1/2`, phase name `Real work`; gsd-core `roadmap.analyze` on the same tree gave the same two phases, names, goals, `depends_on "[GSD.02] 01"` and `disk_status` executed. Custom coverage is by the 15 router fixtures and the readers' tests, all green. |
| 3 | PID-03: the disk reader recognizes custom and bracket directories and their plan, summary and report files; the phase-scoped report check gains upstream's bracket branch | VERIFIED | Same live tree: `GSD.02-01-setup` (1 plan, 1 summary) read as done, `GSD.02-05-real-work` as planned, matching the oracle's `plan_count`/`summary_count`. Conformance fixtures `bracket_foreign_report`, `bracket_foreign_context`, `custom_marker_disambiguates`, `custom_longest_prefix` pass (8 of 8). |
| 4 | PID-04: STATE `current_phase`, frontier, workstreams, archives, owner items and inbox, and the agent and wave views resolve custom and bracket ids | VERIFIED | Live: STATE `current_phase: 05` under milestone `v2.0` resolved to `GSD.02-05` with `display_id "[GSD.02] 05"`; the owner block listed `phases_open: ["GSD.02-05"]`. `owner_audit_conformance` 3 of 3: "37 compared, 2 declared divergences, over 39 fixtures". Agents, archives and workstreams were read in the first verification and their files are unchanged apart from the earlier `waves.rs` fix; tests are green. |
| 5 | PID-05: the router, driver and every launched command carry the id in the spelling gsd-core accepts, and conformance agrees with the installed oracle on custom and bracket fixtures | VERIFIED | `cargo test --test driver_router_conformance --test owner_audit_conformance` against the installed 1.24.0: "23 command comparisons, 7 declared divergences, 4 upstream-silent states, over 34 fixtures", 8 passed, no `SKIP:`. The 7 declared divergences are the pre-existing `VerifyGate` declaration. Live `next --json` on the bracket tree: park on dependency `GSD.02-01` with `display_id "[GSD.02] 01"`. |
| 6 | PID-06: TUI and `--json` show ids as the project writes them; JSON changes are additive only and schema pins are unchanged | VERIFIED | Live `status --json`: `schema_version` 1, `display_id` present only on the bracket phase and on the park detail. TUI: `the_header_names_bracket_phases_by_their_display_id` (new, asserts `not built ph [GSD.02] 03 [GSD.02] 05`, no `GSD.02-0` anywhere, canonical keys kept in the digest, numeric and custom headers unchanged), `the_roadmap_tab_draws_long_project_codes_and_custom_ids_whole` (new, a 10-letter code with a sub-phase, and `PRODUCT-PRICING-TIERS` against `-TRIALS`, each drawn whole, and front-cut so no two rows share a prefix in the narrow pane) and `the_roadmap_tab_draws_bracket_and_long_custom_ids_whole` all pass. No assertion was removed anywhere in `src` or `tests` since `a88f518d`. |
| 7 | Numeric, decimal and milestone-prefixed phases behave exactly as before | VERIFIED | `id_cap` returns 8 and `fit_id` uses the old tail cut when `wide_ids` is false, so the numeric Roadmap path is unchanged by `52f170a1`. The `display_gate` numeric branch is asserted equal to the old header (`header_line` on the raw gate) in the new test. UAT test 12 byte-compared the pre-phase-40 build (`a88f518d`) with HEAD over 114 runs and the 19 registered projects, 0 differences (the commits since only touch TUI drawing, covered by the tests above). Full suite, run by me: 5042 passed, 0 failed, 19 ignored, no `SKIP:` lines (`rtk bypass cargo test --locked --no-fail-fast`). |
| 8 | The bracket branch of the phase-scoped report check (quick 261201-89i, Next-sync item 9) is complete | VERIFIED | Fixtures `bracket_foreign_report`, `bracket_foreign_context` and `bracket_subphase` agree with the oracle in the conformance run above. `docs/GSD-CORE-SYNC.md` marks item 8 done at Phase 40; the commit that last changed it (`f3d4bca0`) only recorded the agents-cell fix, and the two `the_sync_record_names_*` tests pass in the full suite. |

**Score:** 8/8 truths verified (0 present, behavior-unverified)

### Required Artifacts

| Artifact | Expected | Status | Details |
|----------|----------|--------|---------|
| `src/state_reader/phase_identity.rs` | identity layer | VERIFIED | Wired into `ProjectState.identity`; `display_for` is now also used by `owner_block.rs` |
| `src/state_reader/roadmap_md.rs`, `disk_status.rs`, `state_md.rs`, `workstreams.rs` | readers | VERIFIED | Compared live with the oracle |
| `src/driver/router.rs` | identity-aware routing | VERIFIED | Conformance 8 of 8 |
| `src/inbox.rs`, `src/state_reader/owner_items/*` | owner membership and spelled commands | VERIFIED | Owner conformance 3 of 3 |
| `src/agents/*`, `src/archive.rs` | attribution and archives | VERIFIED | Unit tests green; see Anti-Patterns for the one test gap |
| `src/status_cli.rs`, `src/next_cli.rs`, `docs/SCRIPTING.md` | additive `display_id` | VERIFIED | Live JSON |
| `src/ui/screens/owner_block.rs` | Owner header display ids | VERIFIED | `display_gate`, called from `block_model_with` for both `header` and `header_hinted` (read in the diff) |
| `src/ui/roadmap_graph.rs`, `roadmap_view.rs`, `screens/detail.rs` | Roadmap id column | VERIFIED | `id_cap(room)` called at both id-width sites (`:682` area and `entry_rows`); `fit_id` used at both draw sites |
| `tests/driver_router_conformance.rs` | oracle fixtures | VERIFIED | 34 fixtures, 8 passed |

### Key Link Verification

| From | To | Via | Status | Details |
|------|----|-----|--------|---------|
| `parse_project_state` | `ProjectState.identity` | `IdentityContext::load` | WIRED | Live status run |
| `ProjectState.identity` | router and launched commands | `command_spelling` | WIRED | Live `next --json`; conformance |
| `OwnerDigest.phase_convention` | Owner header | `display_gate` -> `phase_identity::display_for` | WIRED | `block_model_with` builds `gate` once and passes it to both header forms |
| `RoadmapModel.wide_ids` | id column width and draw cut | `id_cap(room)`, `fit_id` | WIRED | Both width computations and both draw sites changed together |
| `scan_project_with_probe` | agent attribution | `ScopeIdentities::load`, `attribute_with` | WIRED | Unchanged since the first verification |

### Data-Flow Trace (Level 4)

| Artifact | Data Variable | Source | Produces Real Data | Status |
|----------|---------------|--------|--------------------|--------|
| Owner header phase lists | `digest.closes_after.*` | owner scan of the UAT, verification and plan files | Yes: the fixture digest `bracket-ids` carries `GSD.02-03`, `GSD.02-05` and the header draws them as `[GSD.02] 03 [GSD.02] 05` | FLOWING |
| Roadmap id column | `PhaseFacts.id` (display post-pass) | parsed ROADMAP and disk | Yes (render tests over parsed temp projects) | FLOWING |
| `status --json` `phase`, `display_id` | STATE, ROADMAP, disk | live throwaway tree | Yes | FLOWING |

### Behavioral Spot-Checks

| Behavior | Command | Result | Status |
|----------|---------|--------|--------|
| Bracket project status | `gsd-meta-manager status --json <bracket tree>` | `phase.id GSD.02-05`, `display_id [GSD.02] 05`, `progress 1/2`, `schema_version 1` | PASS |
| Bracket routing | `gsd-meta-manager next --json <bracket tree>` | park on `GSD.02-01`, `display_id [GSD.02] 01`, `gate_verification_missing` | PASS |
| Oracle agreement | `gsd-tools query roadmap.analyze --cwd <bracket tree>` | same 2 phases, names, goals, `depends_on`, `executed` for 01 | PASS |
| Router and owner conformance | `cargo test --test driver_router_conformance --test owner_audit_conformance` | 8 and 3 passed (23 + 37 comparisons) | PASS |
| New and changed tests | `cargo test --lib <name>` for the four tests | 4 of 4 ok | PASS |
| Full suite | `rtk bypass cargo test --locked --no-fail-fast` | 5042 passed, 0 failed, 19 ignored | PASS |
| Lint and format | `cargo clippy --all-targets --locked -- -D warnings`; `cargo fmt --check` | clean | PASS |

### Probe Execution

Step 7c: no probe declared by any plan (no `scripts/*/tests/probe-*.sh`). SKIPPED.

### Requirements Coverage

| Requirement | Source Plans | Description | Status | Evidence |
|-------------|--------------|-------------|--------|----------|
| PID-01 | 40-01, 40-02, 40-03 | identity read as gsd-core reads it | SATISFIED | Truths 1, 7 |
| PID-02 | 40-01, 40-02, 40-03 | ROADMAP custom and bracket headings | SATISFIED | Truth 2 |
| PID-03 | 40-01, 40-02, 40-03 | disk reader and bracket report branch | SATISFIED | Truths 3, 8 |
| PID-04 | 40-01 to 40-05, 40-07 | STATE, frontier, workstreams, archives, owner, agents | SATISFIED | Truth 4 |
| PID-05 | 40-01 to 40-03, 40-05 to 40-07 | router and launched commands, conformance | SATISFIED | Truth 5 |
| PID-06 | 40-04, 40-06, 40-07 | TUI and JSON display, additive | SATISFIED | Truth 6 |

All six IDs appear in at least one PLAN's `requirements:`; REQUIREMENTS.md maps only PID-01..06 to Phase 40 and marks them Complete. No orphaned requirement.

### Anti-Patterns Found

| File | Line | Pattern | Severity | Impact |
|------|------|---------|----------|--------|
| (phase diff since `a88f518d`) | n/a | no added `TBD`, `FIXME`, `XXX`, `TODO` or `HACK`; hits in the changed files are the literal string `TBD` used as test input or a ROADMAP value, and a `.tmpXXXX` name in a comment | Info | Not debt markers |
| `src/inbox.rs` | 497-505, 1323-1334 | `inbox` CLI text spells a bracket phase by its canonical key (`ph GSD.02-05`) | Info | Review IN-01, skipped per D-17; `--json` carries `display_id` and the TUI draws the display form |
| `src/agents/mod.rs` | 403 | no git-backed end-to-end test drives `scan_project_with` for a custom or bracket project | Info | A test gap, not a behavior gap; the layers below are unit-tested with custom and bracket fixtures |
| `src/ui/roadmap_view.rs` | 785 | Start-now line formats `P{id}`, so a workstream bracket phase draws `P[GSD.02] 05` | Info | Review IN-02, skipped: D-17 locks the `P{id}` layout; legibility is the open human item below |

No blocker anti-patterns.

### Review Dispositions

`40-REVIEW-DISPOSITION.md`: 5 findings, 0 open. WR-01 (id cap) and IN-01 (cmp doc) and IN-03 (`display_gate` clone) are fixed by `52f170a1` and `626b99e8`; WR-02 is fixed; IN-02 is skipped with a reason. The fixes are present in the tree and their tests pass in my run. `40-SECURITY.md`: `threats_open: 0`.

### Human Verification Required

#### 1. Legibility of the `P`-prefixed custom and bracket labels (UAT test 14)

**Test:** Open the dashboard and the Phases list of a bracket project and a custom project in the TUI.
**Expected:** `PPRODUCT-PRICING: Pricing`, `P[GSD.02] 05: Real work` and the owner cell `ph PRODUCT-BOUNDA…` are clear enough to tell which phase is meant.
**Why human:** Subjective legibility of the locked D-17 `P{id}: name` layout; `40-UI-REVIEW.md` calls `P[GSD.02] 05: Real work` crowded and the `P` glued to a bracket minor. No test can judge it. The item is already recorded as pending in `40-UAT.md` (status partial, 13 passed, 1 pending), so it needs no new sink.

None of the eight goal truths depends on the answer: the ids are shown as the project writes them in every surface. A "crowded" verdict would be a layout follow-up, not a gap against the goal.

### Gaps Summary

No gaps. Custom and bracket projects are read, ordered, routed and displayed as gsd-core 1.24.0 reads them, re-checked against the current tree: the installed oracle agrees on 34 router fixtures and 39 owner fixtures, a fresh bracket project reads the same through gsdmm and gsd-core, the three post-verification commits only change TUI drawing (verified by diff and by tests that fail on the old behavior), and numeric output keeps its old path. The status is `human_needed` solely because the decision tree routes any open human item there; the one item is the cosmetic legibility check that UAT already tracks.

---

_Verified: 2026-12-01_
_Verifier: Claude (gsd-verifier)_
