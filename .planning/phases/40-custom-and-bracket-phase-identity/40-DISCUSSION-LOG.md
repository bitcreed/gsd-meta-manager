# Phase 40: Custom and bracket phase identity - Discussion Log

> **Audit trail only.** Do not use as input to planning, research, or execution agents.
> Decisions are captured in CONTEXT.md — this log preserves the alternatives considered.

**Date:** 2026-12-01
**Phase:** 40-custom-and-bracket-phase-identity
**Areas discussed:** Identity model, Bracket identity string, Command spelling, Report scoping, JSON output, Pre-existing M-NN misreads, Todo folding

Run with `--auto`, unattended: every choice below was made by the orchestrator from the planning
artifacts, the gsd-core v1.24.0 source and a live oracle probe, and is **[inferred]**.

---

## Identity model

| Option | Description | Selected |
|--------|-------------|----------|
| Replace `PhaseNum` everywhere with a `PhaseId` enum | Cleanest type, rewrites ~120 call sites at once | |
| Keep `PhaseNum` for numeric, add a context-aware identity layer (strings + per-snapshot context) | Numeric paths stay byte-identical; type shape left to the planner | ✓ |
| Treat custom/bracket as opaque strings only | No ordering, no dir ownership; fails "fully recognized" | |

**Choice:** context layer (D-01, D-02). **Notes:** stored identity is already `String`; the gaps are recognizers, ordering and `Option<PhaseNum>` sources.

## Bracket identity string

| Option | Description | Selected |
|--------|-------------|----------|
| Bare `05` like `init.manager` | Collides across milestones (`GSD.01-05` vs `GSD.02-05`) in `phase_key` maps | |
| Display `[GSD.02] 05` | Not path-safe, refused by the oracle as a query | |
| Qualified `GSD.02-05` | Unique, path-safe, accepted by `init.phase-op` | ✓ |

**Choice:** qualified key internally, display form in the TUI, bare token on active-milestone commands (D-03, D-12, D-17).

## Command spelling

| Option | Description | Selected |
|--------|-------------|----------|
| Always the identity string | Bracket commands would differ from `init.manager` (`05`) and fail conformance | |
| What the oracle emits / accepts | Bare for the active milestone, qualified otherwise; custom verbatim | ✓ |

## Report scoping

| Option | Description | Selected |
|--------|-------------|----------|
| Thread the convention into every scoping site | Owner audit scan would diverge from `audit-uat` | |
| Thread it where upstream does | Report resolver and CONTEXT/RESEARCH flags; audit scan stays convention-less | ✓ |

## JSON output

| Option | Description | Selected |
|--------|-------------|----------|
| Emit the display form as `id` | Not usable as `next --target-phase` | |
| Identity string in existing fields, additive `display_id` for bracket | No schema pin changes | ✓ |

## Pre-existing M-NN misreads

| Option | Description | Selected |
|--------|-------------|----------|
| Flag only | | |
| Fix through the shared identity helper | Standing rule: fix bugs found along the way | ✓ |

## Todo folding

| Option | Description | Selected |
|--------|-------------|----------|
| Fold all ≥ 0.4 (auto rule) | 16 keyword-only matches unrelated to identity | |
| Fold none | Scope guardrail | ✓ |

---

## Claude's Discretion

Type design, staging into plans/waves, helper names and placement, port-vs-hand-parse per regex, extra fixtures.

## Deferred Ideas

Config-tab validation of the two keys; a `roadmap upgrade` TUI action; convention-aware audit scan once upstream threads it.
