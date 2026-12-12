---
phase: quick-261212-fpz
plan: 01
subsystem: router, owner settle, gsd-core sync record
tags: [gsd-core-v1.25.0, router, settle, cli-audit, sync-record]
requires: [261212-fpx, 261212-fpy]
provides:
  - milestone-terminal branch of the keyword fallback (#6176)
  - five v1_25_ router oracle fixtures
  - settle follows verify-work's first-token parse (#6684)
  - gsd-tools invocation audit against the installed 1.25.0
  - docs/GSD-CORE-SYNC.md as the v1.25.0 baseline
affects: [src/state_reader/queue_md.rs, tests/driver_router_conformance.rs, tests/owner_settle_oracle.rs, src/ui/screens/owner_settle.rs, src/ui/screens/settle_popup.rs, src/ui/screens/detail.rs, docs/OWNER-INBOX.md, docs/GSD-CORE-SYNC.md]
key-files:
  modified:
    - src/state_reader/queue_md.rs
    - tests/driver_router_conformance.rs
    - tests/owner_settle_oracle.rs
    - src/ui/screens/owner_settle.rs
    - src/ui/screens/settle_popup.rs
    - src/ui/screens/detail.rs
    - docs/OWNER-INBOX.md
    - docs/GSD-CORE-SYNC.md
decisions: [I-fpz-1 to I-fpz-6, all inferred, listed below]
status: complete
commits: 4
plan_head_before: dfe70f016841ec198195bd35d819df010e162f41
plan_head_after: ecf87e0dbda7421e449eb57ef7e30bb6db57f77b
actuals:
  tasks: 3
  commits: 4
---

# Phase quick-261212-fpz Plan 01: Audit gsdmm routing and gsd-tools usage against gsd-core v1.25.0 Summary

The keyword fallback answers milestone-terminal statuses with smart-entry's `complete` actions (#6176), five `v1_25_` oracle fixtures agree with the installed 1.25.0 `init.manager`, settle follows verify-work's first-token argument parse (#6684) with a fixed notice sentence, every gsd-tools invocation has a measured v1.25.0 row, and `docs/GSD-CORE-SYNC.md` is the v1.25.0 baseline (all 115 upstream issue numbers of the 133 non-merge commits accounted for).

## Commits

| Task | Commit | Message |
|---|---|---|
| 1 (tracer) | fdbce515 | `feat(router): follow gsd-core v1.25.0 routing (#6176) and pin it with oracle fixtures` |
| 2 | e20a2fe2 | `fix(owner): settle follows verify-work's v1.25.0 first-token argument parse (#6684)` |
| 3 (fix) | 6b228218 | `fix(quick-261212-fpz): use contains for the explicit-null lookups clippy flags` |
| 3 | ecf87e0d | `docs(sync): record the gsd-core v1.25.0 delta (quick batch 261212-fpw)` |

## Re-measured values (against the planning-time numbers)

All planning-time measurements held: v1.24.0 is an ancestor of v1.25.0 (`5365a9354b15c454167748b730aa17e7079d4d76`); 138 commits (133 non-merge, 5 merges), 914 files; npm latest 1.25.0; installed VERSION 1.25.0; the sibling checkout HEAD is `next` at `v1.24.0-112-gbc63f5476` and does not contain the tag (`merge-base --is-ancestor` exits 1). `docs/CLI-SURFACE-MANIFEST.json` and `src/cli-surface.cts` are byte-identical across the tags (98 verbs, `undeclared` 136 holding `smart-entry` and `init.manager`). `uat.record-result` is absent from the manifest. `context` is still contradictory (`CONFIGURATION.md:204` vs `src/config.cts:1197-1198`). No `defaults.json` writer besides new-project's `defaultsRewrite` (`:353`; `:347` at v1.24.0). `commands/gsd` 72 -> 73 files (8 changed).

Additions to the plan's numbers: smart-entry on a project with `Status: Awaiting next milestone` and a fully complete Progress table returns `situation` `complete`, `recommended` `new-milestone`. The 115-number issue gate prints 0 missing lines.

## Decisions (all inferred, none made by a human)

- **I-fpz-1.** Only the keyword fallback needs #6176 (queue_md consumes smart-entry verbatim). The branch is anchored on the whole status key (trimmed, lowercased, whitespace collapsed): `awaiting next milestone`, `milestone complete`, `all phases complete`, `<one token> milestone complete`. Phase-level completion and bare `done` keep `/gsd-progress`. fpy added no status-key helper, so queue_md carries a private one.
- **I-fpz-2.** `src/driver/router.rs` is unchanged: `decide` agrees with `init.manager` on all five fixtures. The halted summary reads `executed` with the `verify` action, exactly as for an ordinary SUMMARY, so it is declared `VerifyGate` (the plan's NoAction/SameCommand guess did not match the oracle).
- **I-fpz-3.** Every settle instruction ends with `PARSE_NOTICE_SENTENCE` (`The extra text notice concerns only the phase argument; this still applies.`). The first drafts (about 140-190 characters, then shorter) pushed the longest Move over the 25 body rows of the 80x30 full-argv view that `the_compact_popup_fits_80x24_for_every_outcome_and_scope` pins, so the stop clause lost `such as /gsd-secure-phase or /gsd-ui-review` and the sentence was shortened until the view fit. `docs/OWNER-INBOX.md` was updated for both. Reversible.
- **I-fpz-4.** No gsd-tools-backed test needed a fix except the #6684 pin (it was red on 1.25.0 before this task).
- **I-fpz-5.** The `No gsdmm surface` classification of every other upstream number, including #6174, #6168, #6683 and #6046 (no resolver change: a worktree whose install lives only in its main checkout falls through to the user install).
- **I-fpz-6.** Next-sync items 12 (#6390 re-check) and 13 (the notice sentence, Phase 39 UAT) were added; item 11's re-check stays open: `hooks/gsd-resume-hook.js` resumes only the role's `latest` slot for the host process with a fresh pending record, so no resume path reaches another session's session or claimed handoff from a session this app starts.

## Pinned tests whose expectation moved

- `the_installed_verify_work_still_parses_arguments_this_way` (`tests/owner_settle_oracle.rs`): the pin of the `sed | xargs` phase line becomes the four verify-work lines of 1.25.0 (`WS_PIPELINE`, `TXT_PIPELINE`, `PHASE_ARG_PIPELINE`, `NOTICE_PIPELINE`), byte for byte; `parse_like_verify_work` returns a struct (workstream, phase argument, notice, stderr); the phase-argument assertions are now `==` the command's phase token (`starts_with` before) and the notice is asserted.
- `owner_settle.rs` and `settle_popup.rs` pinned prompts (`every_settle_prompt_stops_once_the_rows_are_recorded`, the tracer, Move and stop-clause literals): they carry the new stop clause and notice sentence.
- `docs/OWNER-INBOX.md`: describes the sentence and no longer names the two example commands.
- `every_fixture_reaches_the_state_it_is_named_for` gained a `v1_25_` arm.

## Oracle runs (opt-out unset, `--nocapture`, no `SKIP` line)

- Router: `driver_router_conformance` 8 passed (26 command comparisons, 8 declared divergences, 5 silent states over 39 fixtures) and `driver_router_table` 12 passed.
- Owner oracles and config round trip: `config_set_roundtrip` 7, `owner_settle_oracle` 4, `owner_audit_conformance` 3, `owner_open_conformance` 3, `owner_acknowledge_roundtrip` 4, all passed.

## Full-suite totals

- `cargo test --locked --no-fail-fast`: 69 `test result:` lines, 5118 passed, 0 failed, 19 ignored (summed from the raw log; run before the one-line clippy fix, after which the `autopause` tests, the five doc-pinning tests and clippy were re-run green).
- `cargo clippy --all-targets --locked -- -D warnings`: exit 0 (one manifest warning, an unused `tui-textarea` dependency, not an error).
- `cargo fmt --check`: clean.

## Deviations from Plan

**1. [Rule 3 - Blocking] clippy `manual_contains` in `src/ui/screens/detail.rs`.**
- **Found during:** Task 3 final suites.
- **Issue:** fpx's `autopause_key_present` and `autopause_lookup_text` used `explicit_nulls.iter().any(|n| *n == path)`; the installed clippy rejects it under `-D warnings`, which the plan requires clean.
- **Fix:** `explicit_nulls.contains(&path)` in both places.
- **Files modified:** `src/ui/screens/detail.rs` (not in the plan's `files_modified`). **Commit:** 6b228218.

**2. [Rule 3 - Blocking] The stop clause lost its two example commands** (I-fpz-3 above) so that the full-argv view of the longest Move still fits 80x30. Added `docs/OWNER-INBOX.md` to the files touched.

**3. Halted fixture upstream value.** Declared `VerifyGate`, not the plan's value (I-fpz-2).

Otherwise none: the plan executed as written. No auth gates.

## Release-time obligation

`./scripts/pre-tag-check.sh --container vX.Y.Z` must run at release to certify the npm-pinned 1.25.0 oracle (left to the coordinator; Cargo.toml was not bumped, nothing was tagged or pushed).

## Note for the user

Phase 39's pending human UAT should exercise one settle launch under gsd-core 1.25.0: verify-work now prints `Extra text after the phase argument was ignored.` for every settle launch, and only a launched agent's behavior shows whether the notice sentence keeps it applying the instruction (Next-sync item 13).

## Known Stubs

None.

## Threat Flags

None beyond the plan's register: the new sentence is a fixed constant with no interpolation and no ASCII quote or apostrophe (T-fpz-01, tested), the keyword branch emits fixed literals only (T-fpz-02), the record holds key names, file:line references and shapes only (T-fpz-03), the sibling checkout and the installed GSD were only read (T-fpz-06).

## Self-Check: PASSED

Commits fdbce515, e20a2fe2, 6b228218 and ecf87e0d are ancestors of HEAD; `git status` shows only files owned by the batch (BATCH.json, the fpx and fpy SUMMARY files, this SUMMARY).
