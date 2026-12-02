---
status: complete
phase: 40-custom-and-bracket-phase-identity
source: [40-01-SUMMARY.md, 40-02-SUMMARY.md, 40-03-SUMMARY.md, 40-04-SUMMARY.md, 40-05-SUMMARY.md, 40-06-SUMMARY.md, 40-07-SUMMARY.md]
started: 2026-12-01T19:02:00Z
updated: 2026-12-02T00:13:03.756Z
---

## Current Test

[testing complete]

## Method

Run unattended: no human was available, so every test below was checked by machine against
throwaway projects under the session scratchpad (`uat40/fix/`, never inside the repo), with
the debug binary built from HEAD, and compared with the installed gsd-core 1.24.0 oracle
(`gsd-tools query init.manager`, `roadmap.analyze`, `init.phase-op`, `init.verify-work`,
`init.execute-phase`, `audit-uat`, `audit-open acknowledge`). Fixtures: `cust` (custom ids,
`project_code: CCM`), `brk` (bracket ids, milestones `[GSD.01]` and `[GSD.02]`), `num` (the
numeric twin of `brk`), `brk-foreign` (a foreign `03-VERIFICATION.md` in the phase-05 dir),
`brk-arch` / `cust-arch` (an archived milestone), `cust-unsafe` (`AUTH$X`), `mnn`
(milestone-prefixed). The TUI was driven live in tmux (`capture-pane`) with an isolated
`--config` and isolated `XDG_*` dirs. A "before" binary was built from `a88f518d` (the last
commit before 40-01; every later commit is phase 40's) for the unchanged-numeric test.

## Tests

### 1. A custom project's phases are read and reported
expected: `status --json` on a `phase_naming: "custom"` project names its active phase by its id (no `phase: null`), with name, disk status, progress and milestone, and agrees with gsd-core on the phase set.
result: pass
evidence: |
  `status --json cust`: `phase {id: PRODUCT-PRICING, name: Pricing, status: planned}`,
  `progress 1/3`, `milestone v1.0 Launch`, attention `uat_outstanding PRODUCT-BOUNDARY`,
  `closes_after.not_built [BILLING]`, no `display_id` (a custom id is its own display).
  Oracle `init.manager`: PRODUCT-BOUNDARY complete, PRODUCT-PRICING planned, BILLING
  no_directory, same names. A `.phase-id` marker in a directory whose name does not carry the
  id (`billing-work`) owns nothing in either tool (oracle `init.plan-phase BILLING`
  `phase_dir: null`; gsdmm routes BILLING to `/gsd-discuss-phase BILLING`).

### 2. Custom ids route to the command gsd-core recommends
expected: `next --json` gives the same command as gsd-core for each custom phase; case and project-code aliases resolve to the canonical id; a display-shaped or unsafe target is refused.
result: pass
evidence: |
  `next --json cust`: `/gsd-execute-phase PRODUCT-PRICING` (oracle recommended action:
  `/gsd-execute-phase PRODUCT-PRICING`); `--target-phase BILLING` -> `/gsd-discuss-phase
  BILLING` (oracle: same); `PRODUCT-BOUNDARY` -> `goal_met`; `product-pricing` and
  `CCM-PRODUCT-PRICING` -> `/gsd-execute-phase PRODUCT-PRICING`; `AUTH$X` and `[X]` refused
  as not a plain path component.
note: |
  Observation, not a defect: for an UNMARKED directory gsd-core's `init.phase-op` /
  `init.execute-phase` do not resolve the code-prefixed query `CCM-PRODUCT-PRICING` (they do
  once the directory carries `.phase-id`), while gsdmm accepts it. gsdmm still spells the
  launched command with the canonical id, which gsd-core accepts, so nothing misroutes.

### 3. A bracket project's phases are read and reported
expected: `status --json` on a `phase_id_convention: "bracket"` project reports the active phase by its qualified key, adds `display_id` `[GSD.02] 05`, scopes it to the STATE milestone, and agrees with gsd-core.
result: pass
evidence: |
  `status --json brk`: `phase {id: GSD.02-05, display_id: "[GSD.02] 05", name: Real work,
  status: planned}`, `progress 1/3`, `milestone v2.0 Expansion`, `next.command
  /gsd-execute-phase 05`, attention `uat_outstanding GSD.02-01` with `display_id "[GSD.02] 01"`.
  Oracle `init.manager`: milestone v2.0, phases 01 complete, 05 planned, 07 discussed;
  actions `/gsd-execute-phase 05`, `/gsd-plan-phase 07`. The numeric twin gives the same
  decisions with ids `5`, `1`, `7` and no `display_id`.

### 4. Bracket aliases resolve and spell the command gsd-core accepts
expected: `05`, `5`, `GSD.02-05` and `gsd.02-5` resolve to the same active-milestone phase and the bare command; another milestone's phase is spelled qualified; the display form is refused.
result: pass
evidence: |
  8 queries, gsdmm `next --json --target-phase` vs oracle `init.phase-op`:
  `05`, `5`, `GSD.02-05`, `gsd.02-5` -> `/gsd-execute-phase 05` / oracle dir `GSD.02-05-real-work`;
  `GSD.01-05` -> goal_met, `display_id [GSD.01] 05` / oracle dir `GSD.01-05-old`;
  `01` -> goal_met / `GSD.02-01-setup`; `07` -> `/gsd-plan-phase 07` / `GSD.02-07-later`;
  `[GSD.02] 05` -> refused / oracle `phase_found: false`.

### 5. The phase-scoped report check ignores another phase's report in a bracket directory
expected: A `03-VERIFICATION.md` inside `GSD.02-05-real-work` does not count as phase 05's report; the bracket project behaves like its numeric twin.
result: pass
evidence: |
  `brk-foreign`: oracle `init.verify-work 05` `verification_status: missing`; gsdmm routes
  05 to `park` / `gate_verification_missing` (the declared VerifyGate divergence), not to
  verify or done. Numeric twin with the same stray file: identical park, and pre-40 and
  HEAD agree on it.

### 6. Owner inbox JSON groups custom and bracket UATs as gsd-core's audit does
expected: `inbox --json` lists the pending UAT of a custom and of a bracket phase under the right phase, with the command gsd-core accepts and `display_id` for bracket only; the same file `audit-uat` lists.
result: pass
evidence: |
  cust: group `phase PRODUCT-BOUNDARY`, `/gsd-verify-work PRODUCT-BOUNDARY`, no display_id;
  audit-uat: `CCM-PRODUCT-BOUNDARY-boundary/PRODUCT-BOUNDARY-UAT.md`, 1 item.
  brk: group `phase GSD.02-01`, `display_id [GSD.02] 01`, `/gsd-verify-work 01`; audit-uat:
  `GSD.02-01-setup/01-UAT.md`, 1 item. num: `phase 01`, `/gsd-verify-work 1`, no display_id.

### 7. Acknowledge from the TUI inbox works for custom and bracket rows
expected: `A` on a custom or bracket TEST row opens the confirmation naming the file and the phase gsd-core resolves (the directory name), and confirming hides the file from gsd-core's own `audit-uat`.
result: pass
evidence: |
  Live TUI inbox (`i`), cursor checked on the fixture row before each key press.
  brk row `ph [GSD.02] 01`, footer `[v]run /gsd-verify-work 01`; popup argv `audit-open
  acknowledge --category uat_gaps --milestone v2.0 --phase GSD.02-01-setup --file 01-UAT.md`;
  `y` -> "Acknowledged 01-UAT.md via gsd-core (uncommitted)", `audit-uat` then lists 0 files.
  cust row: `--milestone v1.0 --phase CCM-PRODUCT-BOUNDARY-boundary`; confirmed, `audit-uat`
  lists 0 files. Only the fixture repos changed.

### 8. The TUI draws custom and bracket phases as the project writes them
expected: Dashboard, project header, Phases list and Roadmap tab show `PRODUCT-PRICING` and `[GSD.02] 05` (never the canonical `GSD.02-05`); numeric rows are unchanged.
result: pass
evidence: |
  Dashboard: `P[GSD.02] 05: Real work`, `PPRODUCT-PRICING: Pricing`, `P5: Real work`.
  Header: `brk · v2.0 — Expansion · phase [GSD.02] 05 executing · 1 of 3 phases done`;
  `cust · v1.0 Launch · phase PRODUCT-PRICING executing`. Phases list
  `P[GSD.01] 05: Old work` .. `P[GSD.02] 07: Later`; Roadmap rows `[GSD.02] 01/05/07` whole,
  `Start now: ◉[GSD.02] 05 Real work (active)`, detail `Needs ◍ [GSD.02] 01 Setup 1/1`.
  Custom roadmap: `PRODUCT-BOUNDARY`, `PRODUCT-PRICING`, `BILLING`. The Checks cell
  (`✓UAT +15 not run`) and plan rows (`05-01`, `PRODUCT-BOUNDARY-01`) match the numeric twin.

### 9. The Owner block header names bracket phases by their display id
expected: The Owner block's "closes after" header names bracket phases the way the rows under it do (`[GSD.02] 05`), per D-17.
result: pass
initially: issue
reported: "Owner block header drew the canonical keys: `brk · v2.0 closes after: no owner work (ph GSD.02-05) · not built ph GSD.02-07`, while the TEST row below it drew `ph [GSD.02] 01` (found in the live TUI, Phases tab)."
severity: cosmetic
fixed_by: aaf36624
evidence: |
  Root cause: `owner_block::block_model` passed `digest.closes_after` (canonical keys) to the
  header ladder; only rows went through `display_phase`. The review's IN-01 (CLI text) and
  IN-02 (dashboard agents cell) covered neighbors, not this header. Fix: `display_gate` maps
  every phase list through `phase_identity::display_for` for the header only; the digest
  keeps its keys. Regression test `the_header_names_bracket_phases_by_their_display_id`
  (red before, green after). Re-verified live: `closes after: no owner work (ph [GSD.02] 05)
  · not built ph [GSD.02] 07`; numeric twin unchanged (`ph 5`, `not built ph 7`). Gates after
  the fix: `cargo fmt --check` clean, clippy `-D warnings` clean, 69 suites 5041 passed,
  0 failed, 19 ignored, no `SKIP:`.

### 10. Hints and the unsafe-id guard spell commands as gsd-core accepts them
expected: Detail hints carry the id gsd-core accepts (`05`, `07`, `AUTH`); an id with no safe spelling is never launched and its hint says so.
result: pass
evidence: |
  brk phase 07 Waves pane: `No plans yet — /gsd-plan-phase 07` (oracle: `/gsd-plan-phase 07`).
  `cust-unsafe` (`### Phase AUTH$X: Weird`): `next --json` -> `park`, `detail: phase id AUTH$X
  is not command-safe`; TUI hint `No plans yet — /gsd-plan-phase AUTH$X (not command-safe: run
  it by hand)`. gsd-core itself recommends `/gsd-discuss-phase AUTH$X`; gsdmm's refusal is the
  CWE-88 gate by design. Queue suggestions come from gsd-core's `smart-entry` here (same list
  for the numeric twin); the keyword fallback is covered by unit tests.

### 11. Milestone archives list custom and bracket phases
expected: The Docs > Milestones archive lists an archived bracket phase as `Phase [GSD.01] 05: …` and a custom one as `Phase PRODUCT-BOUNDARY: …`.
result: pass
evidence: |
  `brk-arch` (GSD.01-05-old under `milestones/v1.0-phases/`): `Archive > v1.0` lists
  `Phase [GSD.01] 05: Old`. `cust-arch` (CCM-PRODUCT-BOUNDARY-boundary under
  `milestones/v0.9-phases/`): `Archive > v0.9` lists `Phase PRODUCT-BOUNDARY: Boundary`.

### 12. Numeric and decimal projects behave exactly as before
expected: For projects that do not opt into custom or bracket ids, `status`, `next` and `inbox` output is byte-identical to the pre-phase-40 build; milestone-prefixed output changes only where phase 40 fixed a misread.
result: pass
evidence: |
  Pre-40 binary (`a88f518d`) vs HEAD, byte comparison: 114 runs over `num`, `num-foreign` and
  every non-custom, non-bracket owner fixture (`status`/`inbox`/`next`), plus `status` and
  `inbox` over all 19 registered real projects (decimal phases included, e.g. sentriq 51.1)
  and `next` for each of them: 0 differences; no `display_id` anywhere. M-NN fixture: `next`
  identical; `status`/`inbox` now attribute `03-01-alpha/03-01-UAT.md` to phase `03-01 Alpha`
  (`/gsd-verify-work 3-01`) instead of `3 Gamma`, and drop a bogus `uat_outstanding` for
  phase 3; oracle `init.verify-work 3-01` finds `03-01-alpha` while `3` (Gamma) has no
  directory, so the new output is the correct one (the M-NN fix recorded in 40-04/40-05).

### 13. Conformance with the installed oracle and the sync record
expected: Router and owner conformance agree with gsd-core 1.24.0 on the custom and bracket fixtures with no skips; the sync record marks Next-sync item 8 done.
result: pass
evidence: |
  `driver_router_conformance`: "23 command comparisons, 7 declared divergences, 4
  upstream-silent states, over 34 fixtures", 8 passed. `owner_audit_conformance`: "37
  compared, 2 declared divergences, over 39 fixtures", 3 passed. `the_sync_record_names_*`:
  2 passed. Agent, wave, worktree and workstream attribution (40-05) has no live agent run
  here; it is covered by the unit tests in the green suite (VERIFICATION notes the missing
  git-backed end-to-end agents test as a test gap, not a behavior gap).

### 14. The P-prefixed custom and bracket labels read clearly
expected: A person reading the dashboard and the Phases list finds `PPRODUCT-PRICING: Pricing`, `P[GSD.02] 05: Real work` and the owner cell `ph PRODUCT-BOUNDA…` clear enough to tell which phase is meant.
result: pass
initially: issue
reported: "The user judged that custom and bracket labels read badly because of the numeric `P` prefix (`PPRODUCT-PRICING: Pricing`, `P[GSD.02] 05: Real work`). Decision: keep `P34` for numeric and decimal phases, show custom and bracket ids bare (`PRODUCT-PRICING: Pricing`, `[GSD.02] 05: Real work`); the truncated owner cell `ph PRODUCT-BOUNDA…` is fine as it is."
severity: cosmetic
fixed_by: 3772a4d1, cb5a1a02 (quick 261201-nhc, merged in 41531c96)
evidence: |
  The user's decision replaces the D-17 form `P{id}: name` for custom and bracket ids only.
  One rule, `IdentityContext::phase_label` / `is_numbered` (`phase_identity.rs`): an id with
  gsd-core's legacy numeric shape (`5`, `07.1`, `3-01`) or any id in a project that is neither
  custom nor bracket keeps `P`; custom and bracket ids are drawn bare. Applied to the
  dashboard label and workstream line (`app.rs`), the Phases list and narrow Waves breadcrumb
  (`detail.rs`), and the Roadmap Start-now entry (`PhaseFacts.numbered`). The owner cell
  `ph …` is unchanged, per the decision. Regression tests
  `a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare`,
  `a_narrow_waves_breadcrumb_draws_custom_and_bracket_ids_bare`,
  `roadmap_model_marks_custom_and_bracket_phases_unnumbered`,
  `a_workstream_start_now_entry_draws_a_custom_id_bare`; numeric pins (`P5: Narrow`,
  `‹ P5 Narrow`) unchanged. Gates on the merged master: see quick batch 261201-nhb.

## Fixed During UAT

- Test 9: Owner block header drew canonical bracket keys. Fixed in `aaf36624`
  (`fix(40): name bracket phases by display id in the Owner block header`), with a regression
  test, and re-verified live and by the full gate set.
- After UAT, the regeneration code review found that the Roadmap id column's 16-cell cap cut
  long project codes (`[WORDOCLOCK.02] 0…`) and custom ids down to a shared prefix. Fixed in
  `52f170a1`: the cap now follows the room left after a 12-cell name, and the narrow detail
  pane cuts wide ids at the head so the distinguishing tail survives. `626b99e8` made
  `display_gate` destructure the gate exhaustively and fixed the `IdentityContext::cmp` doc.
  Re-checked live in tmux at 180x40 on a `WORDOCLOCK` bracket fixture: every id shows whole.
- Test 14: the user rejected the `P`-prefixed custom and bracket labels. Fixed in quick
  261201-nhc (`3772a4d1`, `cb5a1a02`): custom and bracket ids are drawn bare, numeric and
  decimal phases keep `P`. Quick 261201-nhd brings the `inbox` text output to the same
  display form.

## Summary

total: 14
passed: 14
issues: 0
pending: 0
skipped: 0
blocked: 0

## Gaps

[none yet]
