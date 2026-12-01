---
phase: 40-custom-and-bracket-phase-identity
plan: 07
subsystem: tui-display
tags: [phase-identity, custom-ids, bracket-ids, tui, display-id, command-spelling, waves, roadmap, gsd-core-sync]

requires:
  - phase: 40-06
    provides: "additive display_id in the scripting JSON"
  - phase: 40-05
    provides: "AgentView.active_phase_id, WorkstreamState::focus_phase_id, find_phase_dir_with consumers"
  - phase: 40-04
    provides: "owner inbox identity, OwnerDigest::display_id"
  - phase: 40-02
    provides: "IdentityContext::display_id, bracket command_spelling"
  - phase: 40-01
    provides: "IdentityContext, active_phase_id, PhaseMarker::decide_id"
provides:
  - "dashboard label, workstream line, roadmap summary header, pipeline list, stage header, Waves crumb, shipped-phase message and stale-handoff line that draw custom and bracket ids as the project writes them"
  - "Roadmap id column and phase panel draw `[GSD.02] 05` while cursor, fold and dependency keys stay canonical"
  - "detail hints and the Waves `No plans yet` line spelled through command_spelling, with a not-command-safe reason for an id that has none"
  - "queue keyword fallback spelled through command_spelling (none for an id with no spelling)"
  - "Waves activity, agents view filter, open-directory key and workstream roadmap markers resolved through the identity layer"
  - "docs/GSD-CORE-SYNC.md Next-sync item 8 closed at Phase 40"
affects: []

actuals:
  tokens: 11000
  tasks: 3
  commits: 4
plan_head_before: db6cbc05012e7683704b164d7f3cfcf94cbbe9df
plan_head_after: d4b1fc1cea358275dc03fb33be48e4429d734408

tech-stack:
  added: []
  patterns:
    - "identity-aware `_with` function plus a `#[cfg(test)]` wrapper with the old signature, so old tests run unchanged and nothing is dead in a non-test build"
    - "display strings come only from IdentityContext::display_id or the stored id, always through shown()"
    - "a hint token is command_spelling output or text-with-reason, never the display form"

key-files:
  created: []
  modified:
    - src/app.rs
    - src/state_reader/queue_md.rs
    - src/ui/screens/detail.rs
    - docs/GSD-CORE-SYNC.md
    - src/driverctl/counters.rs

key-decisions:
  - "queue keyword suggestions are launchable, so an id with no command spelling gets no phase-bearing suggestion; detail hints are text, so they keep the stored id and add a reason"
  - "the roadmap post-pass changes only PhaseFacts.id; key and dependency diagnostics stay canonical"

requirements-completed: [PID-04, PID-05, PID-06]

duration: about 45min
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 07: TUI display, hints and the sync record Summary

**The TUI now draws a custom project's active phase as `PAUTH: Login` and a bracket one as `P[GSD.02] 05: Real work` everywhere it names a phase, spells every hinted or suggested command the way gsd-core accepts it (`AUTH`, `05`, `GSD.01-05`), resolves custom and bracket ids in the Waves pane, agents filter, open-directory key and workstream roadmaps, and closes Next-sync item 8; every gate (fmt, clippy on the host and the three cross targets, the full suite with the 1.24.0 oracle) is green.**

## Accomplishments

- **Task 1 (tracer).** `phase_display_label` reads `state.active_phase_id()`; a non-`PhaseNum` id is drawn through `state.roadmap_phase(..)` and `identity.display_id` (name `Unknown` with no row), the numeric path is the old code. `roadmap_summary_line` shows `phase {shown_phase(...)}`. `keyword_suggestions` spells the phase as a numeric id verbatim or through `command_spelling`, and drops the phase-bearing suggestions when there is none (a custom `AUTH$X` keeps only `/gsd-quick`).
- **Task 2.**
  - Labels: `stale_handoff_line_with` (reads `phase_id` / `state_phase_id`), `phase_list_label_with`, the Waves crumb, the stage header and the shipped-phase message use `shown_phase` / `shown_phase_with`; the two old functions are `#[cfg(test)]` wrappers over the `_with` forms.
  - Roadmap: a post-pass at the end of `roadmap_model_at` sets `PhaseFacts.id` to `display_id` (each workstream phase through its own workstream's identity); `key` is untouched. A workstream's marker comes from `focus_phase_id(now)`: `PhaseMarker::decide` when it parses as `PhaseNum`, else `decide_id`.
  - Hints: `hint_token(state, number) -> (token, launchable)`; the Verify line and the `No plans yet` line carry the token, and a not-launchable one appends ` (not command-safe: run it by hand)`. The scope state for the Waves hint comes from `owner_items::scope_state`.
  - Activity and lookup: `selected_waves` decides `active` through `same_phase` for a numeric id and `owner.identity.same` otherwise (project `active_phase_id()`, workstream `focus_phase_id`); `waves_model`'s view filter also accepts `active_phase_id == phase_number`; the open-directory key calls `find_phase_dir_with` with the scope's identity. `format_workstream_display` draws `P{display}: {name}` from `focus_phase_id`.
- **Task 3.** Next-sync item 8 marked **Done at Phase 40** with what was built, the oracle fixtures and the inferred decisions `I-40-1`..`I-40-20`; item 9's bracket branch recorded as ported; the v1.24.0 "No gsdmm surface" bullet and the v1.20.0 DEFERRED note and "Deferred." paragraph carry `Built at Phase 40`. The two `the_sync_record_names_*` tests pass.

## Task Commits

1. **Task 1 (tracer): show and suggest custom and bracket active phases** - `c26d9cbb` (feat)
2. **Task 2: custom and bracket ids across the detail screen and roadmap** - `b8ea37df` (feat)
3. **Task 3: close Next-sync item 8 at Phase 40** - `5fa5f7c8` (docs)
4. **Gate repair in 40-05's file** - `d4b1fc1c` (fix(40-05), see Deviations)

**Plan metadata:** the commit carrying this file (docs).

## Inferred decisions

- **[inferred, D-12] Queue suggestions vs hints.** Suggestions are launchable, so an id with no command spelling gets no phase-bearing suggestion (the generic `/gsd-quick` stays); detail hints are text, so they show the stored id plus a reason. A numeric id is verbatim through both.
- **[inferred, D-17] Roadmap diagnostics.** Only `PhaseFacts.id` takes the display form; `key`, the dependency notes (external, cyclic) and every match keep canonical keys. A workstream phase uses its own workstream's identity (a workstream phase is found through `facts.key`'s directory prefix).
- **[inferred, test fidelity] `#[cfg(test)]` wrapper rule.** `stale_handoff_line` and `phase_list_label` keep their two-argument test-facing signatures as wrappers passing `IdentityContext::default()`; no function is dead under any cfg, no pre-existing test changed.
- **[inferred] Verify-hint reason.** The reason span is appended only when the hint carries a `/gsd-` command (the `unparseable` remedy names none).
- **[inferred] Hint token.** A token that `is_command_token` accepts is used verbatim (numeric, byte-identical); anything else goes through `command_spelling`, which for a non-custom, non-bracket project returns the id as is, so numeric and M-NN hints are unchanged.
- **[inferred] Open-directory without a scan state.** The key needs the project's parsed state to choose the identity, as `selected_waves` already does; with no state it finds nothing (the pane has no model then either).
- **Claude's discretion, tests.** Fixtures are TempDir projects parsed with `parse_project_state` (helpers local to each test module, no new shared module); rendering tests drive the real Phases tab through `render_detail_to_text_at` with `pipeline_selected` set directly.

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 3 - Blocking] Windows cross-target clippy failed on a 40-05 test**
- **Found during:** Task 3 gates (`cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`).
- **Issue:** `driverctl::counters::tests::the_new_keys_match_the_commands_the_router_spells` imports `crate::launcher::gate`, which is compiled on Linux and macOS only, so the test target did not compile on Windows (RESEARCH P7).
- **Fix:** gated that one test with `#[cfg(any(target_os = "linux", target_os = "macos"))]`; every gate then reran from the first.
- **Files modified:** `src/driverctl/counters.rs` (a 40-05 file, repaired as `fix(40-05)`)
- **Commit:** `d4b1fc1c`

**Total deviations:** 1 auto-fixed (blocking). **Impact:** none on behavior; two lines in a test file.

## Gate results

| Gate | Result |
|------|--------|
| `cargo fmt --check` | clean |
| `cargo clippy --all-targets --locked -- -D warnings` | clean |
| `cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings` | clean after the 40-05 repair |
| `cargo clippy --locked --target x86_64-apple-darwin --all-targets -- -D warnings` | clean |
| `cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings` | clean |
| `cargo test --locked --no-fail-fast` | 69 suites, 0 failed, no `SKIP:`; `driver_router_conformance`: 23 command comparisons, 7 declared divergences, 4 upstream-silent states, over 34 fixtures; `owner_audit_conformance`: 37 compared, 2 declared divergences, over 39 fixtures (installed gsd-core 1.24.0) |
| `the_sync_record_names_*` | 2 passed |

Acceptance greps: `active_phase_id` in app.rs 1, `command_spelling` in queue_md.rs 2, `fn shown_phase` 1, `disk_status::find_phase_dir(` in detail.rs 0, `find_phase_dir_with` 1, `identity.display_id` 3, `decide_id` 1, `fn stale_handoff_line_with` 1, `focus_phase_id` in app.rs 1, `Done at Phase 40` 1, `Built at Phase 40` 2, `bracket identity is deferred` 0, `The bracket branch stays` 0. The `(40-0N)` commits stage no `.planning/quick*` path; `(40-07)` commits touch only `src/app.rs`, `src/state_reader/queue_md.rs`, `src/ui/screens/detail.rs`, `docs/GSD-CORE-SYNC.md` (plus the `fix(40-05)` repair in `src/driverctl/counters.rs`). No oracle verb is named under `src/`.

## Multi-source coverage audit

Every row of the plan's table names plans whose SUMMARYs report the work done (40-01 custom readers, router and fixtures; 40-02 bracket readers, `display_for`, report branch; 40-03 grammar, sentinels, `dir_phase_id`, `plan_scope`, prose gate; 40-04 owner inbox and audit membership; 40-05 consumers and attribution; 40-06 JSON; 40-07 TUI and sync record). The kept pinned test `a_bracket_checklist_row_is_its_phase_s_status` is treated as intended (40-03 inferred decision). No row is a gap.

## Known limits

- **`AgentView::summary_forms` (src/agents/waves.rs).** Its executor-mode ladder keys on `active_phase` (a `PhaseNum`), which is `None` for a custom or bracket active phase, so the dashboard agents cell shows the generic `N agents` form instead of `P05 w1/2 ...` for those projects. Not wrong, only less detailed. It was left alone: the file is outside this plan's list, and the form would carry an id into a cell guarded by `render_escape_guard`; it needs its own change (id label via `display_for`, executor-mode match on `PlanPhase::Id`).
- **No git-backed end-to-end test of `scan_project_with` for a custom or bracket project** (40-05's gap). `tests/` is outside this plan's file list; the attribution, vote, derive, unmerged and scope joins are each covered by unit tests with TempDir projects, and this plan adds rendering tests through the Phases tab for the same ids.
- A bracket phase's ghost (worktree-only) row keeps its stored spelling in the roadmap unless that spelling is a canonical key.

## Known Stubs

None.

## Threat Flags

None. T-40-15: display strings come only from `IdentityContext::display_id` over reader-validated keys or from stored ids, all through `shown()`; tests cover a bracket and a custom row. T-40-16: suggestions use only `command_spelling` output (none for an id outside the alphabet, tested with `AUTH$X`); a hint for such an id is text followed by the not-command-safe reason (rendered test); the display form never reaches a command (`hint_token` marks it not launchable).

## Self-Check: PASSED

Found: `src/app.rs`, `src/state_reader/queue_md.rs`, `src/ui/screens/detail.rs`, `docs/GSD-CORE-SYNC.md`, `src/driverctl/counters.rs`; commits `c26d9cbb`, `b8ea37df`, `5fa5f7c8` and `d4b1fc1c` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
