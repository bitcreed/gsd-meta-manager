---
phase: 40-custom-and-bracket-phase-identity
plan: 06
subsystem: scripting-json
tags: [phase-identity, custom-ids, bracket-ids, status-json, next-json, inbox-json, display-id, scripting-contract]

requires:
  - phase: 40-04
    provides: "OwnerDigest::display_id(group); owner groups keyed by identity strings"
  - phase: 40-05
    provides: "consumer-side identity helpers (no direct API used here)"
  - phase: 40-02
    provides: "ProjectState::{active_phase_id, roadmap_phase}, IdentityContext::display_id, bracket command spelling"
  - phase: 40-01
    provides: "custom identity, command_spelling and its unsafe-id park"
provides:
  - "status --json projects[].phase for custom and bracket projects (identity id, additive display_id)"
  - "attention[] items with additive display_id for bracket phases"
  - "next --json / projects[].next with additive display_id; target_phase and command per gsd-core spelling"
  - "inbox --json groups[] with additive display_id for bracket groups"
  - "docs/SCRIPTING.md Phase identity note"
affects: [40-07]

actuals:
  tokens: 5300
  tasks: 2
  commits: 2
plan_head_before: d95c9fbfe83763f20b4013a768dc610f5d91a078
plan_head_after: 6b254da5e15776fa679fd633c7210002cd5ee664

tech-stack:
  added: []
  patterns:
    - "additive JSON key inserted only when Some, through as_object_mut (never null, never on a non-bracket phase)"
    - "display form comes from the identity layer (IdentityContext::display_id, OwnerDigest::display_id); no local derivation"

key-files:
  created: []
  modified:
    - src/status_cli.rs
    - src/next_cli.rs
    - src/inbox.rs
    - tests/status_cli.rs
    - tests/next_cli.rs
    - tests/inbox_cli.rs
    - docs/SCRIPTING.md

key-decisions:
  - "display_id is inserted after the base object is built, so every existing key keeps its position and value; numeric, decimal and M-NN output is byte-identical"
  - "an argv --target-phase is echoed as given; its display_id comes from the resolved roadmap phase"

requirements-completed: [PID-05, PID-06]

duration: about 25min
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 06: Identity in the scripting JSON Summary

**`status --json`, `next --json` and `inbox --json` now name a custom project's phase (`AUTH`, no more `phase: null`), report a bracket phase by its qualified key (`GSD.02-05`) with the bare command gsd-core accepts, and add an additive `display_id` (`[GSD.02] 05`) for bracket phases only; every existing key, every numeric value and every schema pin is unchanged.**

## Performance

- **Duration:** about 25 min of agent time
- **Tasks:** 2 (one tracer, one auto)
- **Files modified:** 7 (none created)

## Accomplishments

- **status (`phase_json`).** Returns `None` only when none of `state_md_phase_number`, `current_phase_number`, `state_md_phase_id`, `current_phase_id` is set. `id = state.active_phase_id()` (equal to today's `active_phase_number().to_string()` for numeric projects); name and disk status resolve through `roadmap_phase` / `disk_status_for` on that id. `display_id` is inserted only when `state.identity.display_id(&id)` is `Some`.
- **attention items.** `attention_item` takes an `Option<String>` display id; per-phase kinds and `deferred_verification` rows pass `scope.identity.display_id(..)` (the scope's own identity, so a workstream is judged by its own config). The four base keys stay always present.
- **next (`hint_json`).** Takes `display_id: Option<String>`; `hint_for` passes `state.identity.display_id(target)` for the default target, `run` passes the display id of `state.roadmap_phase(target)` for an argv target. The plain-path-component refusal is untouched, so `--target-phase "[GSD.02] 05"` is refused (test).
- **inbox (`group_json`).** Third argument `Option<String>` from `entry.digest.display_id(group)`; inserted through `terminal_capped` only when `Some`.
- **Tests (new only, no existing line removed).** status: custom (`AUTH`, `Login`, `discussed`, `/gsd-plan-phase AUTH`, no `display_id`), bracket (`GSD.02-05`, `[GSD.02] 05`, `planned`, `/gsd-execute-phase 05`), bracket attention item, numeric project emits no `display_id` anywhere. next: custom default target, `AUTH$X` parks with `command: null` and a detail naming the id, bracket default target, `05` and `GSD.02-05` print the same command, `GSD.01-05` prints `/gsd-discuss-phase GSD.01-05` with `display_id` `[GSD.01] 05`, display form refused. inbox: the `bracket-ids` fixture's `GSD.02-05` group has `display_id`, no group's `phase` contains `[`, the `uat-pending` groups carry no `display_id`.
- **Docs.** A `**Phase identity.**` paragraph in the status section and one paragraph in the inbox section, both outside every table and fence (no row or fence change, no line removed).

## Task Commits

1. **Task 1 (tracer): report custom and bracket phases in status, next and inbox JSON** - `cb75df2f` (feat)
2. **Task 2: document phase identity and display_id** - `6b254da5` (docs)

**Plan metadata:** the commit carrying this file (docs).

## Inferred decisions

- **[inferred, D-18] Argv target echo.** As the plan assumed: an argv `--target-phase` stays echoed exactly as given (`05` stays `05`), the default target is the identity string; `display_id` comes from the resolved roadmap phase in both cases. A target that resolves to no roadmap phase carries no `display_id`.
- **[inferred, D-18] Workstream attention items** use the workstream scope's own `identity` for `display_id` (the loop already iterates `state.scopes()`), so each scope judges its own convention.
- **[inferred, D-18] `deferred_verification` rows** also pass through `display_id`: it returns `Some` only for a canonical bracket key, so a numeric or free-form row (the only kind produced today) is unchanged, and a qualified bracket row would gain the key like every other phase field.
- **[inferred, D-18] `closes_after.{phases_open,not_built}`** stay string arrays of identity strings; a bracket entry there is the qualified key only (documented in SCRIPTING.md).
- **[inferred] `display_id` sanitizing.** The value goes through the same escaper as its neighbors (`text`, `render_for_terminal`, `terminal_capped`) although it is rendered from a reader-validated key, so no new unescaped string reaches the output.
- **Claude's discretion, tests.** The inbox test points the registry at the committed `bracket-ids` and `uat-pending` fixtures in place (the suite reads fixtures in place elsewhere and the new test only reads), instead of copying them. The `GSD.01-05` `next` command was pinned to the measured `/gsd-discuss-phase GSD.01-05` after the first run printed it (the router found no artifacts for that phase).
- **Claude's discretion, docs.** The "can differ in case from gsd-core" sentence appears in both prose paragraphs (status and inbox) so a reader of either section sees it.

## Deviations from Plan

None - plan executed as written. A first draft of the `GSD.01-05` test accepted any command ending in `GSD.01-05`; it was tightened to the exact string before the commit (not a plan deviation).

## Issues Encountered

The tool sandbox refuses compound shell lines that mix `git` with other commands, and heredocs; edits were applied with the Edit tool or a scratchpad script, and each command kept plain. `cargo fmt` reformatted two of my new test lines (the `custom_project` path format call and a `.all(..)` chain) before the commit; no pre-existing line changed.

## Known Stubs

None.

## Threat Flags

None. T-40-13: ids reach the JSON only from reader-validated sources (`active_phase_id`, `phase.number`, `OwnerGroup.phase`); `command` is `null` for an id outside the command-safe alphabet (test `a_custom_id_outside_the_command_alphabet_parks_and_names_the_id`); every string value still passes the existing sanitizers. T-40-14: docs state `display_id` is display-only and `next --target-phase` refuses it, and `the_bracket_display_form_is_refused_as_a_target` asserts the refusal.

## Verification

- `cargo fmt --check` and `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test --locked --no-fail-fast` passes in full (no suite with a failure), including `driver_router_conformance` ("23 command comparisons, 7 declared divergences, 4 upstream-silent states, over 34 fixtures") and `owner_audit_conformance` ("37 compared, 2 declared divergences, over 39 fixtures") against the installed gsd-core 1.24.0, no `SKIP:` line.
- `status_cli` 33, `next_cli` 18, `inbox_cli` 37 tests pass; the schema pins (`SCHEMA_PATHS`, README/SCRIPTING table and skeleton checks, inbox key-set and table checks) pass unchanged.
- Acceptance greps: `display_id` in status_cli.rs 9, next_cli.rs 5, inbox.rs 4, SCRIPTING.md 2 (lines); `active_phase_id` in status_cli.rs 1; `Phase identity` in SCRIPTING.md 1.
- The `(40-06)` commits remove no test line and no SCRIPTING.md line (numstat: tests 0 deletions, docs 0 deletions); no table row (`^+|`) was added.

## Self-Check: PASSED

Found: the seven modified files; commits `cb75df2f` and `6b254da5` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
