---
quick_id: 261201-nhc
phase: quick-261201-nhc
plan: 01
subsystem: tui-labels
tags: [phase-identity, labels, uat-40-test-14]
status: complete
commits: 2
plan_head_before: f0b4e33b7ddc3c76b08e6d9906484cf283384dfc
plan_head_after: cb5a1a02
key-files:
  modified:
    - src/state_reader/phase_identity.rs
    - src/app.rs
    - src/ui/screens/detail.rs
    - src/ui/roadmap_graph.rs
    - src/ui/roadmap_view.rs
    - docs/GSD-CORE-SYNC.md
---

# Quick 261201-nhc: Phase label fix (phase-40 UAT test 14) Summary

Custom and bracket phase ids are drawn bare in every label that used the `P` prefix; numeric, decimal and legacy-shaped ids keep it. Tasks 1 and 2 only; Task 3 is deferred to the batch coordinator (see below).

## Fix commits

- `3772a4d1` fix(quick-261201-nhc): show custom and bracket dashboard labels without the P prefix (`IdentityContext::is_numbered` / `phase_label`, dashboard label, workstream line)
- `cb5a1a02` fix(quick-261201-nhc): draw custom and bracket ids bare in the Phases list, breadcrumb and Roadmap (Phases list, narrow Waves breadcrumb, `PhaseFacts.numbered` for the Roadmap Start-now entry, GSD-CORE-SYNC item 8)

Worktree branch `worktree-agent-a2e96280d0254f26c`, created from `f0b4e33b`.

## What changed

- `IdentityContext::is_numbered` / `phase_label` (phase_identity.rs): the one label rule. A bracket id with a display form or a custom non-legacy-shaped id is bare; everything else keeps `P`.
- Sites using it: `phase_display_label`, `format_workstream_display` (app.rs), `phase_list_label_with`, narrow Waves breadcrumb (detail.rs).
- `PhaseFacts.numbered` (default true from `layout_list`), set false by the identity post-pass in `roadmap_model_at`; `start_now_line` omits `P` for unnumbered ids in the scoped branch.
- `shown_phase_with` became dead code and was folded into `shown_phase`.
- docs/GSD-CORE-SYNC.md item 8 "Consumers" bullet now names `AUTH: Login` / `[GSD.02] 05: Real work` with the 261201-nhc note; nothing else touched.
- Tests: new `a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare`, `a_narrow_waves_breadcrumb_draws_custom_and_bracket_ids_bare`, `roadmap_model_marks_custom_and_bracket_phases_unnumbered`, `a_workstream_start_now_entry_draws_a_custom_id_bare`; six existing tests updated (bare form plus absence of the P-glued form). Numeric pins (`‹ P5 Narrow`, `P5: Narrow`) unchanged.

## Gates (in the worktree)

- `cargo fmt --check`: clean
- `cargo clippy --all-targets --locked -- -D warnings`: clean
- `cargo test --locked`: 4163 lib tests passed (3 ignored), all integration targets passed, no `SKIP:` lines (conformance oracle ran against installed gsd-core 1.24.0)

## Inferred decisions (INFERRED)

I-nhc-1 "numeric" means gsd-core's legacy shape; I-nhc-2 one rule in `IdentityContext` plus `PhaseFacts.numbered` for the Roadmap; I-nhc-3 test 14 recorded in test 9's shape; I-nhc-4 re-verification left to the coordinator after the batch merges; I-nhc-5 no transition, STATE position stays Phase 39 `verifying`; I-nhc-6 sync record item 8 corrected in place. Only I-nhc-1, 2 and 6 were exercised here.

## Deviations from Plan

- Task 3 skipped per coordinator override (executors must not write STATE.md; the UAT record must name the merged commit hashes). Not touched: `.planning/phases/40-*/`, STATE.md, ROADMAP.md.
- [Rule 1 - cleanup] `shown_phase_with` inlined into `shown_phase` after its only other caller went away (dead code under clippy).
- This SUMMARY was written at the worktree-relative path because the harness refused a write to the main-checkout path from an isolated worktree; the coordinator should copy it to the main checkout.

## Follow-up for the batch coordinator (Task 3, deferred)

1. On master after merging: record UAT test 14 as pass in 40-UAT.md (test 9's shape, `fixed_by:` naming the merged hashes of `3772a4d1` and `cb5a1a02`, `passed: 14`, `pending: 0`), then `uat.complete-session`, `phase uat-passed 40 --uat-only`, and the STATE `Stopped At` / `Last Activity` text via `state update` (position stays Phase 39 `verifying`).
2. Phase 40 verification will be `stale` (covered files changed): after every batch item merges, re-verify through `/gsd-verify-work 40`, then `phase uat-passed 40 --require-verification` must pass.

## Self-Check: PASSED

Both commits exist on the worktree branch; all gates green.
