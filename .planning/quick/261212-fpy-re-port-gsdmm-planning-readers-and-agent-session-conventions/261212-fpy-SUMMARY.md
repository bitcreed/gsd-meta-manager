---
phase: quick-261212-fpy
plan: 01
subsystem: state_reader, ui, owner inbox
tags: [gsd-core-v1.25.0, halted-plans, autopause, yaml-null, progress-table]
requires: [261212-fpx]
provides:
  - halted and blocked plan states (disk scan and Waves pane)
  - YAML-null current_phase reading
  - Progress Status leading-token rule
  - autopause pending record in the Owner Inbox
affects: [src/state_reader/disk_status.rs, src/ui/screens/detail.rs, src/ui/screens/help.rs, src/state_reader/state_md.rs, src/state_reader/roadmap_md.rs, src/state_reader/session_handoffs.rs, src/state_reader/owner_items]
key-files:
  modified:
    - src/state_reader/disk_status.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/help.rs
    - src/state_reader/state_md.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/phase_num.rs
    - src/state_reader/mod.rs
    - src/state_reader/session_handoffs.rs
    - src/state_reader/owner_items/handoff.rs
    - src/state_reader/owner_items/rules.rs
    - src/state_reader/owner_items/mod.rs
    - docs/GETTING-STARTED.md
    - docs/OWNER-INBOX.md
    - docs/SCRIPTING.md
decisions:
  - "I-fpy-1..8 (all inferred, none made by a human), listed below"
commits: 3
plan_head_before: e7970c2438b609e184a7433e8a643db22ba1f6d3
plan_head_after: dfe70f016841ec198195bd35d819df010e162f41
actuals:
  tasks: 3
  commits: 3
status: complete
---

# Phase quick-261212-fpy Plan 01: Re-port planning readers and agent/session conventions to gsd-core v1.25.0 Summary

gsdmm now reads halted and blocked plans (gsd-core #5823 / #2830 / #3345), quoted YAML-null `current_phase` (#7010), `Complete - prose` / `Completed` Progress cells (#6170) and the autopause pending record (ADR-7025) the way gsd-core v1.25.0 writes and reads them; the other areas were checked and have no gsdmm surface.

## Commits

| Task | Commit | What |
|------|--------|------|
| 1 (tracer) | e674c9a4 | `feat(quick-261212-fpy): show halted and blocked plans (gsd-core #5823, #2830, #3345)` |
| 2 | 1203a0ef | `fix(quick-261212-fpy): read YAML null current_phase and Completed progress cells (gsd-core #7010, #6170)` |
| 3 | dfe70f01 | `feat(quick-261212-fpy): hold the role resume command while an autopause resume is in flight (gsd-core ADR-7025)` |

## Per-area report for the sync record (261212-fpz)

| Area | Upstream issues / commits | Result | Evidence |
|------|---------------------------|--------|----------|
| (a) halted / blocked plans | #5823 (aad930d8a, PR #6101), #2830 (ef823ca9d), #3345 (da7d4dac5, first in v1.11.0) | **Ported**, commit e674c9a4 | `DiskInference.halted_plans` and `.blocked_by` (new `PlanBlockedBy`), `plan_depends_on`, `halt_propagation` (port of `computeHaltPropagation`), `summary_status` / `summary_is_halted` / `summary_is_blocked`. A `status: blocked` SUMMARY is no completion record (pairs with nothing, no actuals). A halted plan stays summarized: `summary_count`, `summarized_plans`, `DiskStatus` keep counting it, as upstream's `summary_count` / `completed_plans` do. Waves pane: `PaneState::Halted` (`ǁ halted`) and `PaneState::Blocked` (`◌ blocked`), `N halted` in the wave header and title (`plans 3/5 done · 1 halted`), settled-vs-done shape rules, a wave holding a halted plan never folds into the merged done row, ` ǁN` on `Executing 2/3`, `[E 2/3 ǁ1]` and the stage block fraction, two Work State legend rows, GETTING-STARTED updated (and the stale `∆ leftover` fixed to `∆ unmerged`). Tests: `halted_*`, `blocked_by_*`, `plan_depends_on_*` in disk_status.rs; `waves_pane_halted_*` in detail.rs (including the end-to-end test from SUMMARY files to `waves_model`). `driver_router_conformance` green against installed 1.25.0, 8 passed, no SKIP line. `src/agents/waves.rs` and `plan_waves.rs` unchanged: the agents model keeps treating a halted plan as done for its current wave (reads `summarized_plans`), as upstream does. |
| (b) YAML-null `current_phase` | #7010 (349005533) | **Ported**, commit 1203a0ef | `state_md::is_yaml_null_scalar` and `current_phase_field`: trimmed, `null`/`Null`/`NULL`/`~` or empty means no phase; `current_phase_name` untouched. `parse_project_state` shows no `Phase null` label and no `state_md_phase_number` for the quoted spellings; `" 12 "` reads `12`. Tests: `test_frontmatter_current_phase_yaml_null_spellings_are_no_phase` and siblings (state_md.rs), `a_quoted_null_current_phase_draws_no_phase_null_label` (mod.rs). |
| (c) BATCH.json schema 2 | #6531 (0fd8eff1d) | **No gsdmm surface** | `grep -rn 'BATCH.json' src tests` gives 0 matches; the only `quick-batches` mention is a negative fixture path at `src/agents/unmerged.rs:539`. `git show 0fd8eff1d --stat` touches the quick-batch loader and writers only; item SUMMARYs still land in `.planning/quick/<id>-<slug>/`. |
| (d) agent/session conventions, autopause | ADR-7025 (new `hooks/lib/autopause-shared.js`, hook files), #6796 / #6797 / #6798 grammar | **Ported (Owner Inbox surfacing)**, commit dfe70f01 | `git diff --stat v1.24.0 v1.25.0 -- src/session-store.cts` is empty; `autopause-shared.js` `classifyHandoffName` / `sanitizeSessionId` agree with `session_handoffs.rs`'s grammar (reserved first segments `latest` / `claimed` / `json`, 160 cap, role slug). New: `session_handoffs::autopause_pending_records` (bounded, read-only: `pending.<pid>.json` grammar, positive pid without leading zero, 64 names in byte order, lstat regular non-symlink file, 4096-byte cap, plain-directory check on `.planning/` and `.planning/autopause/`, only `role_id` and `created_at` read), `HandoffRecord.autopause_pending`, `AUTOPAUSE_PENDING_RESULT`, `handoff_no_command_reason` -> `autopause resume in flight`. A fresh (at most 30 minutes, future counts fresh) record for the role drops the `/gsd-resume-work --role` command and is the group's first item (`#p1`). Stale, claimed (`pending.<pid>.claimed.json`), resumed, malformed, oversize, symlinked, other-role records change nothing. A completed resume (slot renamed and removed, continue-here removed, only `.claimed` / `resumed` records) leaves no handoff group; a failed one keeps `claimed by another session`. Owner golden fixtures byte-identical (`owner_digest` 48 passed). The claim marker `.planning/.handoff-claim.<role>` is no HANDOFF name. The dashboard pause (ProjectState) is unchanged by autopause records. `DISCLOSED_PROMPT_INPUTS` needs no entry: records never enter `ProjectState` or `pause_context` (checked). |
| (e) ROADMAP / STATE prose | #6170 (83b92aad1), #6506 (bb2a0a23a), #5583 (06f677d16), #6509 (4ca72e745), #6176 (590287abe) | **Ported #6170; #6506 / #5583 pinned (no code change needed); #6509 and the order line no surface; #6176 already handled** | #6170: `roadmap_md::is_complete_status_cell` (leading `Complete`/`Completed`, then end or non-word char; `Done` kept), commit 1203a0ef. #6506: a `\| 15.2.1. Name \| 0/0 \| Not started \|` row adds to the totals only; the `Phases execute in numeric order:` line inside Progress is skipped (test `test_roadmap_progress_inserted_phase_rows_and_the_order_line`). #5583: `15 < 15.2 < 15.2.1 < 15.3 < 16` (phase_num.rs), headings and checklist lines parse (roadmap_md.rs), `15.2.1-01-SUMMARY.md` pairs with `15.2.1-01-hotfix-PLAN.md` (disk_status.rs); all pins passed on first run, so no reader needed fixing. #6509 `Also planned:` is a STATE.md body line gsdmm never reads (frontmatter only; the kept executing `current_phase` reads as before). #6176 `Awaiting next milestone` is in `state_md::is_milestone_terminal` (state_md.rs:240) and `app.rs` `classify_status` (via `is_milestone_terminal`); its routing side belongs to 261212-fpz. |
| (f) worktree / agent naming | #6887, #7008 | **No gsdmm surface** | `git diff --stat v1.24.0 v1.25.0 -- agents/ gsd-core/workflows/` is 157 files, mostly one-line workstream-tag edits; the diff lines matching `worktree-agent-`, `.claude/worktrees/` or `isolation` are confined to `executor-isolation-dispatch.md` Pattern A (a `<workstream>` tag added to the executor prompt, one sentence trimmed); naming unchanged. `ls ~/.claude/agents/ \| grep -c compact` = 0 (the installer no longer stages compact agents for Claude). `src/launcher/home.rs` links the host agents dir whole (`CLAUDE_RO_REL`); `src/agents/fixers.rs:42` `FIXER_AGENT_TYPE = "gsd-code-fixer"` exact match; `src/agents/worktrees.rs` still reads `.claude/worktrees/agent-*` and `worktree-agent-*`. |
| (g) codex install | #5991, #5329 | **No gsdmm surface** | `git diff v1.24.0 v1.25.0 -- capabilities/codex/capability.json tests/fixtures/install-tree/codex.json src/install-engine.cts`: a codex capability version bump, a codex fixture addition and the Claude compact-agent staging removal in the install engine. `src/state_reader/gsd_install.rs` reads only `<config home>/gsd-core/VERSION`, unchanged upstream. |

## Decisions (all inferred, none made by a human)

- **I-fpy-1.** The halted read uses the SUMMARY gsdmm's own pairing matched (last paired non-blocked SUMMARY in byte order wins); upstream's separate plan-id-then-canonical lookup is not followed.
- **I-fpy-2.** The #3345 blocked-SUMMARY filter was ported along the way (upstream has had it since v1.11.0) because the halt read needs the same completion-record rule. It is the one change that can move a router input: a plan whose only paired SUMMARY says `status: blocked` no longer counts toward `summary_count`.
- **I-fpy-3.** `depends_on` resolution follows upstream's three tiers over surviving plans only; tier 2 uses gsdmm's numeric index (so `16-1` also resolves where upstream's canonical string would not, a documented superset); tier 3 takes a digits-only token as the plan stem's second dash segment as text (`03` resolves, `3` does not). An ambiguous index abstains, as the pairing does. A multi-line YAML flow list for `depends_on` reads only its first line (plan files use inline or block lists).
- **I-fpy-4.** The halted count shows in the first two Executing/Complete title forms and the first two NoWaveMetadata forms; the narrowest forms and the worktree forms omit it. Glyphs reuse registry glyphs: halted `ǁ` (`DOUBLE_BAR`, the paused glyph) and blocked `◌` (`CIRCLE_DOTTED`, the roadmap graph's blocked glyph). The plan suggested `✗` (`BALLOT_X`) for blocked; the flag-gated help test pins `✗` as the crashed badge that must be absent with the launcher flag off, so `◌` was chosen.
- **I-fpy-5.** The YAML-null rule applies to `current_phase` only, as upstream's `stateFieldValue` scopes it.
- **I-fpy-6.** An exact `Done` Status cell keeps counting as complete (gsdmm's own long-standing extra); `Done - prose` and `Done ✅` do not.
- **I-fpy-7.** The autopause surface is the Owner Inbox only (the dashboard pause is unchanged), and the TTL is upstream's default of 30 minutes; `autopause.pending_ttl_minutes` from config is not read.
- **I-fpy-8.** The 64-name cap on `pending.<pid>.json` mirrors `KEYED_HANDOFF_ENTRY_CAP`. A `.planning` that is itself a symlink gives no autopause records (upstream `stateDirIsPlain`).

Additional behavior the tasks left open: a wave holding a halted plan is collapsed by default once it is settled (it shows its `1 done · 1 halted` header, never the merged done row), and the Waves cursor skips Done and Halted plans when it picks the first plan to rest on.

## Note for 261212-fpz: router::decide

`router::decide` is unchanged for halted plans and their blocked dependents: upstream's `init.manager` / smart-entry also count a halted plan as summarized and route a phase with unsummarized blocked plans to execute-phase. The #3345 blocked-SUMMARY filter (I-fpy-2) is the one reader change that can move a router input. `driver_router_conformance` passes against installed gsd-core 1.25.0 (8 tests, no SKIP line).

## Deviations from Plan

**1. [Rule 1 - Bug] Blocked glyph changed from `BALLOT_X` to `CIRCLE_DOTTED`.**
- **Found during:** Task 1 full help test run.
- **Issue:** `launcher_marker_the_badge_legend_gains_three_rows_gated_on_the_flag` pins `✗` as the crashed badge that must not appear in the help body with the launcher flag off; the new `blocked` legend row (with `✗`) tripped it.
- **Fix:** `WAVES_GLYPH_BLOCKED = crate::ui::glyphs::CIRCLE_DOTTED` (also the roadmap graph's blocked glyph); GETTING-STARTED updated to match.
- **Files modified:** src/ui/screens/detail.rs, docs/GETTING-STARTED.md
- **Commit:** e674c9a4

Otherwise the plan executed as written. No auth gates.

## Verification

- Targeted runs green after every task: `state_reader::disk_status:: ui::screens::detail:: ui::screens::help:: ui::screens::render_escape_guard:: agents::waves::` (838), `state_reader::` (1012), `state_reader:: inbox:: ui::screens::owner_actions:: ui::screens::inbox::` (1180), plus `--test driver_router_conformance` (8), `--test owner_digest` (48), `--test inbox_cli` (38), `--test status_cli` (33).
- `cargo fmt --check` clean; grep gates from the plan at their EXPECT values. The full suite and clippy are left to the coordinator.
- `Cargo.toml` not bumped; `docs/GSD-CORE-SYNC.md`, STATE.md, ROADMAP.md and BATCH.json untouched.

## Known Stubs

None.

## Threat Flags

None beyond the plan's threat model: T-fpy-01 (256-token `depends_on` cap, surviving plans only, Kahn with fail-closed cycles), T-fpy-02 (blocked_by holds scanned plan stems, never raw `depends_on` text), T-fpy-03 / T-fpy-04 / T-fpy-06 (bounded autopause read, only `role_id` and `created_at`, no command string, nothing enters `ProjectState`) are implemented and tested.

## Self-Check: PASSED

- Commits e674c9a4, 1203a0ef, dfe70f01 are ancestors of HEAD (`git rev-list --count e7970c24..HEAD` = 3).
- Files named above exist; `git status` shows only files owned by other batch items (BATCH.json, 261212-fpx SUMMARY) plus this SUMMARY.
