---
phase: 40-custom-and-bracket-phase-identity
verified: 2026-12-01T21:00:00Z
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
  - "src/state_reader/owner_items/mod.rs"
  - "src/state_reader/phase_identity.rs"
  - "src/state_reader/roadmap_md.rs"
  - "src/status_cli.rs"
  - "src/ui/roadmap_graph.rs"
  - "src/ui/roadmap_view.rs"
  - "src/ui/screens/detail.rs"
  - "src/ui/screens/owner_block.rs"
  - "tests/driver_router_conformance.rs"
  - "tests/inbox_cli.rs"
covered_digest: "v4:sha256:4ab0ab2538e4ea0f217b23acf9d0d79b3143868a8671186bb72168f1885a76f9"
behavior_unverified: 0
overrides_applied: 0
re_verification:
  previous_status: human_needed
  previous_score: 8/8
  gaps_closed:
    - "UAT test 14 (legibility of the P-prefixed custom and bracket labels): the user rejected the D-17 form; fixed by quick 261201-nhc and recorded passed in 40-UAT.md (14/14)"
  gaps_remaining: []
  regressions: []
---

# Phase 40: Custom and bracket phase identity Verification Report

**Phase Goal:** A project that names its phases with gsd-core's custom ids (`phase_naming: "custom"`, `.phase-id` markers, directories such as `CCM-PRODUCT-BOUNDARY-slug`, headings such as `### Phase PRODUCT-BOUNDARY:`) or bracket ids (`### [GSD.02] 05:` headings, `GSD.02-05-slug` directories) shows and routes its phases exactly as gsd-core v1.24.0 reads them, instead of having them skipped; numeric, decimal and milestone-prefixed phases behave exactly as before. Completes the bracket branch of the phase-scoped report check left open by quick task 261201-89i.
**Verified:** 2026-12-01
**Status:** passed
**Re-verification:** Yes. The earlier report (human_needed, 8/8) went stale because quick batch 261201-nhb (HEAD `722bf24a`) changed covered files.

ROADMAP.md lists no numbered Success Criteria for this phase. The truths are derived from the goal and PID-01..06, as in the earlier reports.

## What changed since the last verification

| Quick | Commits | Effect on the phase truths |
|-------|---------|----------------------------|
| 261201-nhc | `3772a4d1`, `cb5a1a02` | Custom and bracket labels drop the `P` prefix (`AUTH: Login`, `[GSD.02] 05: Real work`); numeric, decimal and legacy-shaped ids keep `P`. The user's UAT test 14 decision governs; it intentionally supersedes the locked D-17 `P{id}: name` form for custom and bracket ids only. Closes the one open human item. Touches truths 6 and 7. |
| 261201-nhd | `6a89d93d`, `de66985c` | `inbox` text names bracket phases by display form (`ph [GSD.02] 05`); `OwnerDigest::display_gate` is now shared by the TUI header and the CLI. Reverses the skipped IN-01 of 40-REVIEW-FIX.md at the user's request. Touches truth 6. |
| 261201-nhe | `308804b9`, `95a3bf29`, `af358ec8` | Owner-inbox handoff reasons and continue-here items (`owner_items/handoff.rs`, `labels.rs`, `owner_actions.rs`). No phase-identity code. |
| 261201-nhf | `fb65607e`, `a7cb6810`, `03940821` | Config tab global-layer leftovers (`config_json.rs`, `detail.rs` config rendering). No phase-identity code. |
| 261201-nhg | `2cea8e45`, `404bdacd`, `2fcba134`, `e95e53c6` | Test determinism (lock, ledger, envelope tests). No behavior change in phase code. |

I read the nhc diff of `phase_identity.rs`, `app.rs` and `roadmap_graph.rs` in full. `IdentityContext::is_numbered` returns true for every id in a numeric project (so numeric labels are unchanged), false only for a bracket id with a display form or a non-legacy-shaped custom id. `phase_label` is `P{id}` when numbered, else the display id bare. It is display only: keys, paths and command spellings still use the canonical id. A legacy-shaped id declared in a custom project still reads `P2`.

## Goal Achievement

### Observable Truths

| # | Truth | Status | Evidence |
|---|-------|--------|----------|
| 1 | PID-01: phase identity is read as gsd-core reads it, with its ordering and equality; numeric, decimal and `M-NN` ids keep value, order and spelling | VERIFIED | `phase_identity.rs` only gained `is_numbered`/`phase_label` (display) since the last run; identity, ordering and `BracketRank` code is untouched. Lib tests (160 matching `phase_label`, `bracket`, `custom`, `narrow_waves`, `unnumbered`) pass. |
| 2 | PID-02: the ROADMAP reader recognizes custom and bracket headings and checklist rows | VERIFIED | `roadmap_md.rs` unchanged since the last run; its tests and the conformance fixtures pass (below). |
| 3 | PID-03: the disk reader recognizes custom and bracket directories and the bracket report branch | VERIFIED | `disk_status.rs` unchanged; `driver_router_conformance` 8 of 8 passes against the installed gsd-core, including `bracket_foreign_report`. |
| 4 | PID-04: STATE, frontier, workstreams, archives, owner items, inbox and agents resolve custom and bracket ids | VERIFIED | `owner_audit_conformance` 3 of 3, `owner_digest` 38 of 38. The nhe handoff change adds `#c<k>` items to role handoff groups only and leaves group, decision and phase keys unchanged (nhe summary; `owner_digest` goldens pass). |
| 5 | PID-05: the router, driver and launched commands carry the id in the spelling gsd-core accepts; conformance agrees with the oracle | VERIFIED | `driver_router_conformance` 8 passed, `owner_audit_conformance` 3 passed, no `SKIP:` lines. `src/driver/router.rs` is untouched by the batch. nhd keeps command columns, sort keys and JSON canonical: the `inbox.rs` JSON region is untouched (my diff of `f0b4e33b..HEAD` shows no JSON-producing change) and `tests/fixtures` has no diff. |
| 6 | PID-06: TUI and `--json` show ids as the project writes them; JSON changes additive, schema pins unchanged | VERIFIED | Dashboard, workstream line, Phases list, narrow Waves breadcrumb and Roadmap Start-now entry draw the project's form bare (`format_phase_display` asserts `AUTH: Login`, `[GSD.02] 05: Real work`; `roadmap_model_marks_custom_and_bracket_phases_unnumbered`, `a_narrow_waves_breadcrumb_draws_custom_and_bracket_ids_bare`, `a_workstream_start_now_entry_draws_a_custom_id_bare`). `inbox` text uses `display_gate` (`the_header_names_bracket_phases_by_their_display_id`, `inbox_cli` 8 of 8 including the end-to-end bracket text test). JSON keys unchanged. The user accepted the new form in UAT test 14. |
| 7 | Numeric, decimal and milestone-prefixed phases behave exactly as before | VERIFIED | `is_numbered` is true for all ids in a non-custom, non-bracket project; the nhc test pins `P5`, `P07.1`, `P3-01` and keeps `‹ P5 Narrow` and `P5: Narrow` unchanged. Custom test also pins `2` and `07.1` as `P2`, `P07.1`. The previous full-suite byte comparison against `a88f518d` (UAT test 12) covered numeric behavior; the batch's display-only changes do not touch numeric paths. |
| 8 | The bracket branch of the phase-scoped report check (quick 261201-89i, Next-sync item 9) is complete | VERIFIED | `bracket_foreign_report`, `bracket_foreign_context`, `bracket_subphase` fixtures agree with the oracle in the conformance run. `docs/GSD-CORE-SYNC.md` item 8 now records the label decision (nhc) and still marks the item done at Phase 40; the sync-record tests are part of the coordinator's full suite. |

**Score:** 8/8 truths verified (0 present, behavior-unverified)

### Required Artifacts

| Artifact | Expected | Status | Details |
|----------|----------|--------|---------|
| `src/state_reader/phase_identity.rs` | identity layer plus label rule | VERIFIED | `is_numbered`/`phase_label` used by `app.rs` (2 sites) and `detail.rs`; test present |
| `src/ui/roadmap_graph.rs`, `roadmap_view.rs`, `screens/detail.rs` | Roadmap/Phases list labels | VERIFIED | `PhaseFacts.numbered` default true, cleared by the identity post-pass; `start_now_line` honors it |
| `src/state_reader/owner_items/mod.rs`, `src/inbox.rs`, `ui/screens/owner_block.rs` | shared `OwnerDigest::display_gate` | VERIFIED | Called at `owner_block.rs:1741`, `inbox.rs:718`, `inbox.rs:1639` |
| `src/driver/router.rs`, `src/status_cli.rs`, `src/next_cli.rs`, readers | routing and JSON | VERIFIED | Not modified by the batch; conformance green |
| `tests/driver_router_conformance.rs`, `tests/inbox_cli.rs` | oracle and CLI text fixtures | VERIFIED | Run, passing |

### Key Link Verification

| From | To | Via | Status | Details |
|------|----|-----|--------|---------|
| `IdentityContext::phase_label` | dashboard label, workstream line, Phases list, Waves breadcrumb | direct calls | WIRED | `app.rs` `phase_display_label`, `format_workstream_display`; `detail.rs` `phase_list_label_with` |
| `PhaseFacts.numbered` | Roadmap Start-now line | identity post-pass in `roadmap_model_at` | WIRED | `roadmap_model_marks_custom_and_bracket_phases_unnumbered` |
| `OwnerDigest::display_gate` | TUI Owner header, CLI inbox text, TUI `y` copy | one shared mapping | WIRED | three call sites; `inbox_cli` end-to-end |
| `IdentityContext` | router and launched commands | `command_spelling` | WIRED | Unchanged; conformance green |

### Data-Flow Trace (Level 4)

| Artifact | Data Variable | Source | Produces Real Data | Status |
|----------|---------------|--------|--------------------|--------|
| Dashboard label | `state.active_phase_id()` and `roadmap_phase(..).name` | parsed STATE and ROADMAP | Yes (render tests over parsed temp projects) | FLOWING |
| `inbox` text phase column | `entry.digest` phase keys through `display_gate` | owner scan | Yes (`inbox_cli` end-to-end over the `bracket-ids` fixture) | FLOWING |

### Behavioral Spot-Checks

| Behavior | Command | Result | Status |
|----------|---------|--------|--------|
| Label and display tests | `rtk bypass cargo test --locked --lib -- phase_label bracket custom narrow_waves unnumbered` | 160 passed, 0 failed | PASS |
| Inbox text, owner digest, conformance | `rtk bypass cargo test --locked --test inbox_cli --test owner_digest --test driver_router_conformance --test owner_audit_conformance` | 8, 38, 8 and 3 passed (the 3 and 8 are the oracle runs); no `SKIP:` lines | PASS |
| Full suite, fmt, clippy | run by the coordinator in parallel | Not run by me, per instruction | Deferred to coordinator |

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
| `src/` diff `f0b4e33b..HEAD` | n/a | no added `TBD`, `FIXME`, `XXX`, `TODO` or `HACK` | none | No debt markers |

The earlier Info items are resolved: `inbox` text now draws bracket display ids (was IN-01), and the Start-now line no longer glues `P` to a bracket id (was IN-02). The agents test gap (`scan_project_with` has no git-backed custom or bracket end-to-end test) remains an Info-level test gap, not a behavior gap.

No blocker anti-patterns.

### Decision note

The locked D-17 label form `P{id}: name` for custom and bracket ids is intentionally replaced by the bare form on the user's decision (40-UAT.md test 14, 261201-nhc). The REQUIREMENTS.md wording of PID-06 ("show these ids as the project writes them") is satisfied more directly by the bare form. Phase plans and 40-UI-REVIEW.md that describe the `P`-prefixed layout are historical.

### Human Verification Required

None. The only open item of the prior report (UAT test 14) was decided by the user and 40-UAT.md is complete (14 passed, 0 issues, 0 pending).

### Gaps Summary

No gaps. Remaining step for the coordinator: the full `cargo fmt --check`, clippy and `cargo test --locked` gate on master, which I did not run.

---

_Verified: 2026-12-01_
_Verifier: Claude (gsd-verifier)_
