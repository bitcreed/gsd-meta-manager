---
phase: 40-custom-and-bracket-phase-identity
verified: 2026-12-01T19:30:00Z
status: passed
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
  - "src/ui/screens/detail.rs"
  - "tests/driver_router_conformance.rs"
covered_digest: "v4:sha256:05b4a9a21b4bcc7ffc97d49b846bf28617d3d6d387e3588e30521d2cf0ee88c0"
behavior_unverified: 0
overrides_applied: 0
---

# Phase 40: Custom and bracket phase identity Verification Report

**Phase Goal:** A project that names its phases with gsd-core's custom ids or bracket ids shows and routes its phases exactly as gsd-core v1.24.0 reads them, instead of having them skipped; numeric, decimal and milestone-prefixed phases behave exactly as before. Completes the bracket branch of the phase-scoped report check left open by quick task 261201-89i.
**Verified:** 2026-12-01
**Status:** passed
**Re-verification:** No, initial verification

ROADMAP.md lists no numbered Success Criteria for this phase, only the goal and a "Verification: Automatic" line (reader unit tests against upstream-shaped fixtures, router conformance against the installed 1.24.0 oracle, unchanged numeric pins). The truths below are derived from the goal and PID-01..06, and each was checked against the code and by running it, not from the SUMMARY files.

## Goal Achievement

### Observable Truths

| # | Truth | Status | Evidence |
|---|-------|--------|----------|
| 1 | PID-01: phase identity is read as gsd-core reads it under the project's config, with gsd-core's ordering and equality; numeric, decimal and `M-NN` ids keep value, order and spelling | VERIFIED | `src/state_reader/phase_identity.rs` (`IdentityContext`, `PhaseNaming`, `ScanMode`, `BracketRank`, `custom_fold`, `qualified_key`). Test `the_bracket_order_is_transitive_over_a_mixed_list` passes (the review's WR-01 cycle fix). Live: `next --json --target-phase` resolved `PRODUCT-PRICING`, `CCM-PRODUCT-PRICING` and `product-pricing` to one custom phase, and `05` and `GSD.02-05` to one bracket phase. |
| 2 | PID-02: the ROADMAP reader recognizes custom and bracket headings and checklist rows, so those phases get name, goal, status and milestone scope instead of being skipped | VERIFIED | Throwaway projects: custom (`### Phase PRODUCT-BOUNDARY:`) and bracket (`### [GSD.02] 05:` with two milestones) both gave `phases_total: 2` through `status --json`, with names `Pricing` and `Real work`. gsd-core's `roadmap.analyze` on the same trees gave `phase_count: 2` with the same names and `disk_status` (executed / planned). |
| 3 | PID-03: the disk reader recognizes custom (`.phase-id`, `CCM-<id>-slug`) and bracket (`GSD.02-05-slug`) directories and their plan, summary and report files; the phase-scoped report check gains upstream's bracket branch | VERIFIED | Both throwaway trees: the executed phase and the planned phase were read from `CCM-PRODUCT-*` and `GSD.02-*` directories and matched the oracle's plan and summary counts. `disk_status.rs` carries `bracket_plan_index`, `bracket_dir_token` and the `isPhaseArtifact` bracket branch (lines about 726 to 1908). Conformance fixtures `bracket_foreign_report`, `bracket_foreign_context`, `custom_marker_disambiguates`, `custom_longest_prefix` pass. |
| 4 | PID-04: STATE `current_phase`, the frontier, workstreams, archives, owner items and inbox, and the agent and wave views resolve custom and bracket ids | VERIFIED | `status --json` took the active phase from STATE `**Phase:** PRODUCT-PRICING` (custom) and `**Phase:** 05` under milestone `v2.0` (resolved to `GSD.02-05`, bracket). `inbox --json` on a custom UAT and a bracket UAT grouped each under the right phase (`PRODUCT-BOUNDARY`, `GSD.02-01`) with a name and `milestone.closes_after.phases_open`, and the oracle's `audit-uat` found the same file and item. Agents: `scan_project_with_probe` loads `ScopeIdentities` and calls `attribute_with` and `commit_scope_plan_with` with the identity (`src/agents/mod.rs` about 442 to 520); test `a_bracket_phase_resolves_through_the_roadmap_and_its_directory` passes. Archives, workstreams, worktrees and the browser call the `_with` forms (SUMMARY 40-05, tests green). |
| 5 | PID-05: the router, driver and every launched command carry the id in the spelling gsd-core accepts, and conformance agrees with the installed oracle on custom and bracket fixtures | VERIFIED | `tests/driver_router_conformance.rs` run by me against the installed gsd-core 1.24.0: 8 passed, "23 command comparisons, 7 declared divergences, 4 upstream-silent states, over 34 fixtures"; 15 of the fixtures are `custom_*` and `bracket_*`. The 7 divergences are the pre-existing `VerifyGate` declaration (the router refuses to auto-select `/gsd-verify-work`), not new ones. Live: `next --json` gave `/gsd-execute-phase PRODUCT-PRICING` for the custom phase and a dependency park (`GSD.02-01`) for bracket `05`, the same as the numeric twin. gsd-core's `init.plan-phase` found the same directories for `05` and `GSD.02-05`. `owner_audit_conformance` passed 3/3. The inbox spelled `/gsd-verify-work 01` for the active-milestone bracket phase and `/gsd-verify-work PRODUCT-BOUNDARY` for the custom one. |
| 6 | PID-06: TUI and `--json` show ids as the project writes them; JSON changes are additive only and schema pins are unchanged | VERIFIED | Live `status --json` adds `display_id: "[GSD.02] 05"` only for bracket phases (the custom id is its own display); `schema_version` stays 1. `inbox --json` groups and `next --json` add `display_id` and nothing else. Test diff: no assertion was removed anywhere in `src` or `tests`, and `tests/status_cli.rs`, `tests/next_cli.rs`, `tests/inbox_cli.rs` have additions only. TUI: tests `a_custom_project_s_dashboard_label_names_its_active_phase_by_its_id`, `a_bracket_project_s_dashboard_label_draws_the_display_form` and `the_roadmap_tab_draws_bracket_and_long_custom_ids_whole` render through `TestBackend` and pass. |
| 7 | Numeric, decimal and milestone-prefixed phases behave exactly as before | VERIFIED | The identity layer is applied in `ProjectState.identity` with `IdentityContext::key/same/cmp` asserted equal to `phase_key`/`same_phase`/`PhaseNum` over a table of numeric, decimal and `M-NN` ids (40-01). A numeric twin project through `status --json` and `next --json` gave the same park/dependency decisions as the bracket twin and no new keys. Full suite: 69 suites, 5040 passed, 0 failed, 19 ignored, no `SKIP:` (run by me with `rtk bypass cargo test --locked --no-fail-fast`). No pre-existing test assertion was removed or changed. |
| 8 | The bracket branch of the phase-scoped report check (quick 261201-89i, Next-sync item 9) is complete | VERIFIED | `disk_status.rs` `locate_phase_report`-equivalent uses `bracket_dir_token`, with the upstream bracket candidate matcher (`:1432-1469` of `phase-id.cts`); conformance fixtures `bracket_foreign_report`, `bracket_foreign_context` and `bracket_subphase` agree with the oracle. `docs/GSD-CORE-SYNC.md` marks item 8 "Done at Phase 40" and records item 9's bracket branch as ported. |

**Score:** 8/8 truths verified (0 present, behavior-unverified)

### Required Artifacts

| Artifact | Expected | Status | Details |
|----------|----------|--------|---------|
| `src/state_reader/phase_identity.rs` | identity layer (config, markers, bracket keys, ordering, display) | VERIFIED | 2569 lines, wired into `ProjectState.identity`, used by readers, router, inbox, agents, UI |
| `src/state_reader/roadmap_md.rs`, `disk_status.rs`, `state_md.rs`, `workstreams.rs` | readers | VERIFIED | Custom and bracket headings, directories, STATE and workstreams read; compared with the oracle live |
| `src/driver/router.rs` | identity-aware routing and command spelling | VERIFIED | Conformance 8/8 against 1.24.0 |
| `src/inbox.rs`, `src/state_reader/owner_items/*` | owner membership, spelled commands, display ids | VERIFIED | Live `inbox --json` on custom and bracket trees |
| `src/agents/*`, `src/archive.rs`, `src/browser.rs`, `src/driverctl/counters.rs` | attribution, archives, gap rounds | VERIFIED (wiring read, unit tests) | See Anti-Patterns for the one test gap |
| `src/status_cli.rs`, `src/next_cli.rs`, `docs/SCRIPTING.md` | additive `display_id` | VERIFIED | Live JSON and docs checked |
| `src/app.rs`, `src/ui/screens/detail.rs`, `src/ui/roadmap_*.rs` | TUI display | VERIFIED | Render-to-text tests pass |
| `tests/driver_router_conformance.rs`, `tests/fixtures/owner/{custom-ids,bracket-ids,bracket-legacy-window}` | oracle fixtures | VERIFIED | 15 custom and bracket router fixtures, 3 owner fixtures, all green |

### Key Link Verification

| From | To | Via | Status | Details |
|------|----|-----|--------|---------|
| `parse_project_state` | `ProjectState.identity` | `IdentityContext::load` once per snapshot | WIRED | Used by `status_cli`, `inbox_cli`, TUI scan (live run) |
| `ProjectState.identity` | router and launched commands | `command_spelling` | WIRED | Live `next --json` commands; conformance |
| `scan_project_with_probe` | attribution | `ScopeIdentities::load`, `attribute_with(identity, ..)` | WIRED | `src/agents/mod.rs` read |
| `roadmap_model_at` | Roadmap display | `display_id` post-pass over `PhaseFacts.id`, keys canonical | WIRED | Render test |
| owner scan | inbox JSON | `display_id` | WIRED | Live `inbox --json` |

### Data-Flow Trace (Level 4)

| Artifact | Data Variable | Source | Produces Real Data | Status |
|----------|---------------|--------|--------------------|--------|
| `status --json` `phase.id`, `display_id` | active phase | STATE.md, ROADMAP.md, disk, read live | Yes (throwaway trees) | FLOWING |
| `inbox --json` `phase`, `command`, `display_id` | UAT files on disk | `.planning/phases/*/…-UAT.md` | Yes | FLOWING |
| TUI dashboard / roadmap labels | `active_phase_id()`, `display_id` | the same parsed state | Yes (render tests over parsed fixtures) | FLOWING |

### Behavioral Spot-Checks

| Behavior | Command | Result | Status |
|----------|---------|--------|--------|
| Custom project status | `gsd-meta-manager status --json <custom tree>` | `phase.id PRODUCT-PRICING`, 1/2 done, next target `PRODUCT-BOUNDARY` | PASS |
| Bracket project status | `status --json <bracket tree>` | `phase.id GSD.02-05`, `display_id [GSD.02] 05`, 1/2 done, version `v2.0` | PASS |
| Oracle agreement on phase set | `gsd-tools query roadmap.analyze` on both trees | 2 phases each, same names, same executed/planned | PASS |
| Id aliases route | `next --json --target-phase PRODUCT-PRICING / CCM-PRODUCT-PRICING / product-pricing` | all `/gsd-execute-phase PRODUCT-PRICING` | PASS |
| Bracket aliases | `--target-phase 05` and `GSD.02-05` | both the same dependency park on `GSD.02-01`; numeric twin parks the same way | PASS |
| Inbox on custom and bracket UAT | `inbox --json` vs `gsd-tools audit-uat` | same file and item, phase and spelled command | PASS |
| Router conformance | `cargo test --test driver_router_conformance --test owner_audit_conformance` | 8 and 3 passed | PASS |
| Full suite | `cargo test --locked --no-fail-fast` | 69 suites, 5040 passed, 0 failed, 19 ignored | PASS |

### Probe Execution

Step 7c: no probe declared by any plan (no `scripts/*/tests/probe-*.sh`). SKIPPED.

### Requirements Coverage

| Requirement | Source Plans | Description | Status | Evidence |
|-------------|--------------|-------------|--------|----------|
| PID-01 | 40-01, 40-02, 40-03 | identity read as gsd-core reads it | SATISFIED | Truth 1, 7 |
| PID-02 | 40-01, 40-02, 40-03 | ROADMAP custom and bracket headings | SATISFIED | Truth 2 |
| PID-03 | 40-01, 40-02, 40-03 | disk reader and bracket report branch | SATISFIED | Truth 3, 8 |
| PID-04 | 40-01 to 40-05, 40-07 | STATE, frontier, workstreams, archives, owner, agents | SATISFIED | Truth 4 |
| PID-05 | 40-01 to 40-03, 40-05 to 40-07 | router and launched commands, conformance | SATISFIED | Truth 5 |
| PID-06 | 40-04 (inbox display), 40-06, 40-07 | TUI and JSON display, additive | SATISFIED | Truth 6 |

All six IDs appear in at least one PLAN's `requirements:` and are marked Complete in REQUIREMENTS.md (lines 260 to 265). No orphaned requirement: REQUIREMENTS.md maps only PID-01..06 to Phase 40, and every one is claimed.

### Anti-Patterns Found

| File | Line | Pattern | Severity | Impact |
|------|------|---------|----------|--------|
| `src/state_reader/phase_identity.rs` | test | the string `"TBD"` as a sentinel test input | Info | Not a debt marker; no `TBD`, `FIXME`, `XXX`, `TODO` or `HACK` was added anywhere in the phase diff |
| `src/inbox.rs` | 497-505, 1323-1334 | `inbox` CLI text spells a bracket phase by its canonical key (`ph GSD.02-05`) | Info | Review IN-01, skipped per D-17. The text is what `y` copies and the key is what `next --target-phase` accepts; `--json` carries `display_id`. Not a gap against the goal ("shows ... as the project writes them" is met in the TUI and `--json`) |
| `src/agents/mod.rs` | 403 | no git-backed end-to-end test drives `scan_project_with` for a custom or bracket project | Info | Wiring read directly (identity loaded and passed to `attribute_with`, `commit_scope_plan_with`, `find_phase_dir_with`), and the lower layers are unit-tested with custom and bracket fixtures. A test gap, not a behavior gap |

No blocker anti-patterns.

### Review Dispositions

`40-REVIEW-DISPOSITION.md`: WR-01 fixed (total order), WR-02 fixed (roadmap id width), IN-02 fixed (agents cell), IN-01 skipped with reason; 0 open. The three fixes are present in the tree (commits `ca3ef316`, `0eee2b5a`, `0327ec8f`) and their regression tests pass in my run. `40-SECURITY.md`: `threats_open: 0`.

### Human Verification Required

None. TUI layout was verified through the `TestBackend` render-to-text tests rather than a live terminal; nothing in the goal depends on a subjective visual judgment.

### Gaps Summary

No gaps. Custom and bracket projects are read, ordered, routed and displayed as gsd-core 1.24.0 reads them, checked live against the installed oracle (`roadmap.analyze`, `audit-uat`, `init.plan-phase`) and by the 34-fixture router conformance test. Numeric projects keep their old output and every pre-existing assertion. The two recorded limits (the inbox CLI text keeping the canonical key; no git-backed end-to-end agents-scan test) do not change the goal.

---

_Verified: 2026-12-01_
_Verifier: Claude (gsd-verifier)_
