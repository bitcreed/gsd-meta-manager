---
gsd_state_version: "1.0"
milestone: v2.8.0
milestone_name: Owner Inbox
current_phase: 39
current_phase_name: Check actions through GSD
status: verifying
stopped_at: v2.7.1 released (release commit + annotated tag v2.7.1, pushed; tag push publishes to crates.io) — Fast startup and responsive UI, interim release inside the Owner Inbox milestone (v2.8.0); Phase 39 ready to verify
last_updated: "2026-12-29T22:01:37.148Z"
last_activity: 2026-12-22
last_activity_desc: v2.7.1 released — Fast startup and responsive UI (staged loading, non-blocking UI thread, no self-triggered reloads); interim release inside the Owner Inbox milestone (v2.8.0); position stays Phase 39 (verifying)
state_head: 31ba071cae97003177c376660d259faecd3a61a1
progress:
  total_phases: 7
  completed_phases: 1
  total_plans: 35
  completed_plans: 35
  percent: 14
---

# Project State

## Project Reference

See: .planning/PROJECT.md (updated 2026-11-14)

**Core value:** See the state of every GSD project at a glance and act on any of them without leaving the TUI.
**Current focus:** Phase 39 — Check actions through GSD

## Current Position

Phase: 39 (Check actions through GSD) — EXECUTING
Plan: 3 of 3
Status: Phase complete — ready for verification
Last activity: 2026-12-22 — v2.7.1 released — Fast startup and responsive UI (staged loading, non-blocking UI thread, no self-triggered reloads); interim release inside the Owner Inbox milestone (v2.8.0).


## Deferred Verification

None. Phase 19's deferred human verification was closed by supersession on 2026-10-28 (history in STATE-ARCHIVE.md).

## Performance Metrics

**Velocity:**

- Total plans completed: 82
- Average duration: --
- Total execution time: 0 hours

**By Phase:**

| Phase | Plans | Total | Avg/Plan |
|-------|-------|-------|----------|
| 26.1 | 11 | - | - |
| 28.1 | 14 | - | - |
| 35 | 4 | - | - |
| 40 | 7 | - | - |

**Recent Trend (from v1.1):**

- Last 5 plans: 4min, 3min, 3min, 4min, 3min
- Trend: Stable (~3-4 min/plan)

*Updated after each plan completion*
**Per-Plan Metrics:**

| Plan | Duration | Tasks | Files |
|------|----------|-------|-------|
| Phase 34 P01 | 1 session | 2 tasks | 22 files |
| Phase 34 P06 | single session | 2 tasks | 14 files |
| Phase 34 P02 | 40min | 2 tasks | 6 files |
| Phase 34 P03 | 45min | 3 tasks | 30 files |
| Phase 34 P04 | 1 session | 3 tasks | 10 files |
| Phase 34 P05 | ~2h | 3 tasks | 9 files |
| Phase 35 P01 | 1 session | 2 tasks | 43 files |
| Phase 35 P02 | 1 session | 2 tasks | 12 files |
| Phase 35 P03 | one session | 2 tasks | 24 files |
| Phase 35 P04 | one session | 3 tasks | 22 files |
| Phase 37 P01 | 18 min | 2 tasks | 19 files |
| Phase 37 P02 | 25 min | 2 tasks | 11 files |
| Phase 37 P03 | 75 min | 2 tasks | 17 files |
| Phase 37 P04 | 95min | 2 tasks | 9 files |
| Phase 37 P05 | 120 min | 3 tasks | 7 files |
| Phase 37 P06 | 150min | 2 tasks | 16 files |
| Phase 37 P07 | 110 min | 2 tasks | 14 files |
| Phase 38 P01 | n/a | 3 tasks | 10 files |
| Phase 38 P02 | 35min | 2 tasks | 30 files |
| Phase 38 P04 | n/a | 2 tasks | 10 files |
| Phase 38 P03 | 60min | 2 tasks | 14 files |
| Phase 39 P01 | 19min | 2 tasks | 11 files |
| Phase 39 P02 | 1h | 3 tasks | 8 files |
| Phase 39 P03 | 35m | 3 tasks | 10 files |

## Accumulated Context

### Decisions

Decisions are logged in PROJECT.md Key Decisions table.
Recent decisions affecting current work:

- [2026-12-01] Phase 40: phase identity goes through one `IdentityContext` (`src/state_reader/phase_identity.rs`) beside `PhaseNum`; readers store one spelling per phase (custom: declared id; bracket: canonical qualified key), so existing comparison sites stay; bracket display `[GSD.02] 05` is TUI-only and JSON gains `display_id` for bracket phases only. Known test gap: no git-backed end-to-end `scan_project_with` test for a custom or bracket project.



- [Phase 34]: 34-01: owner scan filters phase dirs by state.in_current_milestone as well as state.phases [inferred]
- [Phase 34]: 34-01: a Fix group with unreadable checks carries command null [inferred, schema decision 4]
- [Phase 34]: 34-06: acknowledged groups are built flagged and skipped by counts and default listing; disk_status artifact reads open non-blocking
- [Phase 34]: 34-02: Gaps tables skip only resolved (oracle), not done/pass [inferred]
- [Phase 34]: 34-03: out-of-set VERIFICATION status degrades one file to Unreadable::OutOfSetStatus; parse cache keyed (canonical path, kind) -> (mtime,len), bounded 8192, after containment/regular/size checks
- [Phase 34]: 34-05: Filters::lists_group is the single listing predicate for JSON and text; dev profile optimizes the regex stack so the debug cold run meets the 1 s budget
- [Phase 35]: 35-01: debug groups are root-scoped (phase empty, command /gsd-debug) and never count as fix_phases; Layer B recovers status from a YAML-rejected fence (F2)
- [Phase 35]: 35-02: separate CONTEXT_CACHE; ws oracle run sees only its own archive; archived question groups use dir slug
- [Phase 35]: 35-03: stale handoffs are listed with stale true, never filtered; a checkpoint always counts 1 in decide; hidden.todos_unreadable closes IN-05 without a type change
- [Phase 35]: 35-04: closes_after counts a checkpoint as 1 decision, matching summary.decide
- [Phase 35]: 35-04: VERIFICATION entries are named by test text in Layer B only; Layer A names stay the oracle's
- [Phase 37]: D-17 gate reads the CONTEXT scan directory listing (regular PLAN/SUMMARY files), not DiskStatus; acknowledged wins over planned, unreadable stays listed
- [Phase 37]: D-11: OwnerGroup.run (RunCommand) is the source; command is its Display; Owner block pinned by three goldens
- [Phase 37]: 37-03 D-11/D-12/D-13: v builds the command only from the typed RunCommand, re-validates tokens at launch, focuses (never injects into) a live session at the exact project path; argv is [env, claude, command-as-one-element]
- [Phase 37]: 37-04: absent owner data is loading or unreadable (OwnerDigestFailed, no timer); the cursor re-anchors after every digest update; the dashboard still counts a failed project as loading (follow-up)
- [Phase 37]: 37-05 D-08: o pushes an in-app read-only viewer; file read on the key press only when inside the canonical project .planning/, regular, at most 1 MiB (inferred)
- [Phase 37]: 37-05 D-07: g re-selects the dashboard row when listed and pushes DetailScreen::opened_on_owner itself; Owner focus only when the identity is a block stop (inferred)
- [Phase 37]: 37-06: failure copy uses the last non-empty stderr line; root groups are refused while .planning/active-workstream is non-empty; Yes re-derives the acknowledge target before running
- [Phase 37]: 37-07 D-09: y copies the CLI's checklist lines (shared group_checklist) via a bounded native clipboard child, else OSC 52 written by the main loop after the frame; target OS is data, not cfg
- [Phase 38]: Plain inbox prints the digest; --all keeps the full checklist (D-01, D-02)
- [Phase 38]: 38-02: inbox ALIAS prints no Stale: fold line; its STALE section lists the folded entries
- [Phase 39]: Settle uses gsd-core's deferral encoding (result: skipped, Deferred follow-up: reason) for every outcome
- [Phase 39]: Settle popup draws the whole argv once with the instruction inside the quoted prompt element
- [Phase 39]: Typographic quotes added to the glyph scan TYPOGRAPHY set; owner_settle.rs added to FOCUS_CALLERS
- [Phase 39]: 39-02: item sub-cursor is a beside-fold_cursor sub-cursor keyed by OwnerItem::id; Move phase step is its own screen
- [Phase 39]: 39-03: live-session settle = focus + clipboard via one PopWriteOsc52 ScreenAction; [x]settle on the widest footer rung only (100/80-col rungs unchanged)

### Roadmap Evolution

- Phase 40 added (2026-12-01) to the Owner Inbox milestone: Custom and bracket phase identity (PID-01..06), the deferred GSD-CORE-SYNC "Next sync" item 8 (deferred at 261103-f5i as scope-changing). Placed in the open milestone rather than a new one, with no dependency on Phase 39, whose verifying state is left as is [inferred].
- Phases 38-39 added (2026-11-16) to the Owner Inbox milestone after Phase 37: 38 Inbox digest and triage hygiene (OWN-24..28: digest default, `inbox <alias>`/`--lane`/`--all`, collapsed phases, stale fold, duplicate-UAT merge, `decision?`/`looks resolved` labels); 39 Check actions through GSD (OWN-29..31: won't-do and defer/move launching GSD commands plus a todo, app writes no GSD file). OWN-F02 promoted as label-only [inferred].
- Phase 33 added (2026-11-10): Terminal multiplexer backend seam + herdr support — sole phase of new milestone v2.3.0 Multiplexer Backends (MUX-01..07; zellij/WezTerm/kitty/screen/Rex/herdr-core deferred as MUX-F01..F07). Milestone started via a condensed `/gsd-new-milestone` because no milestone was open after v2.2.0 (4-researcher fan-out and roadmapper skipped; quick ecosystem scan recorded in REQUIREMENTS.md) [inferred]. Numbered 33, not 32, because "Phase 32" already names the deferred capabilities phase (backlog 999.8) [inferred].
- Capabilities phase (then numbered 32; now backlog 999.8 since 2026-10-28) added (2026-10-19): GSD Capabilities: Visibility & Per-Project Control — Tier 1 see (per-project list + capabilities × projects matrix), Tier 2 toggle `activationKey` and edit manifest-declared config keys generically; read/write path (direct files vs `gsd-tools capability … --json`) left as an explicit discuss/research decision; gated by the atomic/lock-aware config.json quick fix; placed in v2.0 as the current milestone and marked parallel-safe with no phase dependency [inferred]. Deferred to backlog: 999.5 capability lifecycle, 999.6 registry browsing
- Phase 25 added (2026-09-25): Running Agents & Live Wave View — TUI-only, read-only view of running GSD agents and executor wave progress (worktrees + `~/.claude/projects/.../subagents/*.meta.json` + transcript mtime + PLAN `wave:`); seed evidence from ttbook in ROADMAP Phase 25 details; landed in v2.0 after the v1.8.0 interim release [inferred — no new milestone, same pattern as Phase 24]; Phase 19/21 left untouched (halted by user decision; since closed by supersession 2026-10-28)
- Phase 24 added (2026-09-23): Roadmap tab redesign and detail-tab consolidation — TUI-only, no dependency on Phases 15-23; Phase 21 left untouched (stopped by user decision)
- Phase 19 changed: 2026-10-14 re-plan: Phases 19, 21, 22, 23 SUPERSEDED by spikes 001/002 (capability removal + launcher hard caps instead of bash parsing / open-ended audit); code kept in place until Phase 31 [inferred]. Phase 20 marked complete (20-VERIFICATION passed 5/5) [inferred]. Phases 26-31 added: 26 Driver Validation Spike 003, 27 driverctl & Driver Frontmatter, 28 Sandboxed Driver Launcher, 29 Master Prompt & Run Templates, 30 Driver Tab on DIRECTION.md, 31 Retire Superseded Envelope & Goal-Layer Code. v2.0 restructured in place, not closed (no tag, no Cargo bump) [inferred].
- Phase 26.1 inserted after Phase 26: Driver Validation Spike 003 Re-run: fix gap-round counting, headless-driver liveness, T-26-11; re-run Opus to prove VALID-01/02; gates 27-31 (URGENT)
- Phase 28.1 inserted after Phase 28: Sandbox Egress & Agent-Channel Isolation (2026-10-24 sandbox-reach audit; see 28.1-AUDIT-FINDINGS.md). Plan after /gsd-verify-work 28 and 30; current-phase pointer left on 30 [inferred — audit] (URGENT)
- 2026-10-28 cleanup: Phases 19, 21, 22, 23 closed by supersession (closure records with `closure: superseded`); Phase 26 closed as superseded by 26.1; the capabilities phase (formerly numbered 32) deferred to backlog 999.8 (musk M-0028); Phases 15, 17, 18 annotated "retired in part by Phase 31".

### Pending Todos

- [2026-09-15] [ui] Make queue input truly multi-line — [todo file](.planning/todos/pending/2026-09-15-make-queue-input-truly-multi-line.md)
- [2026-10-18] [state_reader] Dashboard renders quoted VERIFICATION status as Unknown while driverctl counts it as a gap round — [todo file](.planning/todos/pending/2026-10-18-dashboard-verification-status-quote-divergence.md)
- [2026-10-21] [ui] Borders and typography still draw 2 cells under ambiguous-wide settings; DarkGray remains outside the Driver tab — [todo file](.planning/todos/pending/2026-10-21-ambiguous-wide-typography-borders-and-darkgray.md)
- [2026-10-27] [ui] Add TUI badge for per-repo release maps — [todo file](.planning/todos/pending/2026-10-27-tui-badge-for-per-repo-release-maps.md)
- [2026-10-28] [driver] D-17 recovery block is unsatisfiable when DIRECTION.md parses no items (28-REVIEW WR-04) — [todo file](.planning/todos/pending/2026-10-28-d17-recovery-block-with-no-direction-items.md)
- [2026-10-28] [driver] The driverctl fm_status port still has the IN-06 shapes (no value boundary, line-crossing whitespace, BOM -> None) — [todo file](.planning/todos/pending/2026-10-28-driverctl-fm-status-port-value-boundary-and-bom.md)
- [2026-10-28] [ui] "Human check: does the help popup read as a scannable page at 80x24? (18-11 D6)" — [todo file](.planning/todos/pending/2026-10-28-help-popup-scannable-at-80x24.md)
- [2026-10-28] [driver] Retire or cfg(test) the production-dead executor remnants (31-REVIEW IN-04) — [todo file](.planning/todos/pending/2026-10-28-retire-test-only-executor-remnants.md)
- [2026-10-28] [driver] Sibling-run tmpfs is skipped when .planning or the drivers dir is reached through a symlink (28-REVIEW WR-02) — [todo file](.planning/todos/pending/2026-10-28-sandbox-drivers-tmpfs-skipped-for-symlinked-planning.md)
- [2026-10-28] [ui] Unregister guard: read run locks at confirm time and share one live predicate (31-REVIEW IN-08, IN-10) — [todo file](.planning/todos/pending/2026-10-28-unregister-guard-cached-live-check.md)
- [2026-10-29] [driver] driverctl LOG.md writes driver-supplied values without redaction — [todo file](.planning/todos/pending/2026-10-29-driverctl-log-values-unredacted.md)
- [2026-10-29] [launcher] Capture-pump redaction edge cases (SAFE-04 follow-ups) — [todo file](.planning/todos/pending/2026-10-29-v2-carry-capture-pump-redaction-edge-cases.md)
- [2026-10-29] [driver] A hard link to the run lock makes driver stop fail — [todo file](.planning/todos/pending/2026-10-29-v2-carry-lock-hard-link-blocks-driver-stop.md)
- [2026-10-29] [launcher] Managed-policy values of the wrong shape are dropped silently or merged loosely — [todo file](.planning/todos/pending/2026-10-29-v2-carry-managed-policy-shape-validation.md)
- [2026-10-29] [driverctl] Run-file open and size hardening in driverctl (LOG.md, log fallback, state.json) — [todo file](.planning/todos/pending/2026-10-29-v2-carry-run-file-open-and-size-hardening.md)
- [2026-10-29] [launcher] Child left unsupervised when capture spawn fails or (degraded) the launcher dies — [todo file](.planning/todos/pending/2026-10-29-v2-carry-unsupervised-child-on-capture-or-parent-failure.md)

### Blockers/Concerns

Older entries (Phase 19 T-19-* rows, Phase 21 round-13 gaps, Phase 26 risks, 31-05 SC4) are in
`.planning/STATE-ARCHIVE.md` (2026-10-28 section). Still live:

- [Phases 19/21/22/23] Closed by supersession 2026-10-28, not resumed. Live residue is in todos:
  session-detector CR-01 resume arity, CR-02 wire_forms session-id, Phase 19 surviving pin gaps T-19-72/73.
- [Review advisories, not blocking] 123 open/deferred review entries (0 critical, 41 warning, 82 info)
  across Phases 24-31, per phase in `.planning/milestones/v2.0-phases/*/*-REVIEW-DISPOSITION.md`.
  The security-adjacent ones are carried forward as five clustered todos `2026-10-29-v2-carry-*`
  [inferred — release 2026-10-29].
- `--bare` is slated to become the `-p` default and is incompatible with subscription auth.
- [Phase 33 review advisories] 8 open (0 critical, 3 warning, 5 info) in 33-REVIEW-DISPOSITION.md: WR-01 herdr cwd-only focus tier can pick a plain shell pane; WR-02 pid tier gated on exact cwd (symlinked paths → NotFound); WR-03 `MuxError::is_try_next` unused. UI-REVIEW: raw backend error text in status line.
- Known flake: `editor_race_smoke` (tests/driverctl_race.rs:348), 11/200 in container.

### Quick Tasks Completed

| # | Description | Date | Commit | Directory |
|---|-------------|------|--------|-----------|
| 18 | Bump direct deps: notify-debouncer-full 0.7, serde_yml 0.0.13 | 2026-07-22 | 60f028d | — |
| 19 | Add GitHub Actions release workflow: crates.io publish on version tags | 2026-07-22 | b174ecb | — |

| 52 | Auto-register unregistered GSD project on 'gsd-meta-manager .' | 2026-10-11 | 0c525f6 | — |
| 261116-kft | Route Config-tab config.json saves through gsd-tools config-set; drop the .planning/.lock replica (defaults.json still direct: no gsd-core writer) | 2026-11-16 | c924939 | [261116-kft-route-config-json-writes-through-gsd-too](./quick/261116-kft-route-config-json-writes-through-gsd-too/) |
| 261118-tki | Help overlay: pressing a key highlights the rows that list it, cycles matches | 2026-11-18 | c102198c | [261118-tki-help-overlay-key-highlight](./quick/261118-tki-help-overlay-key-highlight/) |
| 261118-tm6 | Owner block focus on the Phases tab: reachable by Down, visible when phases are empty | 2026-11-18 | c86bcc02 | [261118-tm6-owner-block-focus-on-the-phases-tab-reac](./quick/261118-tm6-owner-block-focus-on-the-phases-tab-reac/) |
| 261118-tro | Compact the settle confirm popup: bold Runs summary, capped instruction text, d toggles verbatim full command | 2026-11-18 | 376614f9 | [261118-tro-compact-the-settle-confirm-popup-bold-ru](./quick/261118-tro-compact-the-settle-confirm-popup-bold-ru/) |
| 261118-u4e | Enter opens the Owner source file at the right place (inbox + Owner block) | 2026-11-18 | be39d868 | [261118-u4e-enter-opens-the-owner-source-file-at-the](./quick/261118-u4e-enter-opens-the-owner-source-file-at-the/) |
| 261118-u5i | debug-sessions owner fixture: workstream `a` gets the phases/ dir gsd-core always scaffolds (audit-uat oracle no longer errors) | 2026-11-18 | 59930419 | [261118-u5i-debug-sessions-fixture-workstream-phases](./quick/261118-u5i-debug-sessions-fixture-workstream-phases/) |
| 261118-v6l | Pending row state after settle: settling badge, recorded step, ✓ linger (inbox + Owner block) | 2026-11-18 | dd086ffb | [261118-v6l-pending-row-state-after-settle-settling-](./quick/261118-v6l-pending-row-state-after-settle-settling-/) |
| 261119-f5b | Owner-row action menu and context-aware footer (Owner block + inbox, shared) | 2026-11-19 | dd15c1a2 | [261119-f5b-owner-row-action-menu-and-context-aware-](./quick/261119-f5b-owner-row-action-menu-and-context-aware-/) |
| 261119-ikn | Sync against gsd-core v1.22.0 | 2026-11-19 | 157d6b5f | [261119-ikn-sync-against-gsd-core-v1-22-0](./quick/261119-ikn-sync-against-gsd-core-v1-22-0/) |
| 261124-fox | Sync against gsd-core v1.23.0 | 2026-11-24 | bfcd3fc7 | [261124-fox-sync-against-gsd-core-v1-23-0](./quick/261124-fox-sync-against-gsd-core-v1-23-0/) |
| 261124-k1s | Clarify in-app meaning of Owner-row actions A (acknowledge = hide) and x (settle = record as skipped) | 2026-11-24 | c473a9cd | [261124-k1s-clarify-in-app-meaning-of-owner-row-acti](./quick/261124-k1s-clarify-in-app-meaning-of-owner-row-acti/) |
| 261125-jx7 | Don't auto-register non-GSD or temp-dir roots from detected sessions | 2026-11-25 | a363aeab | [261125-jx7-don-t-auto-register-non-gsd-or-temp-dir-](./quick/261125-jx7-don-t-auto-register-non-gsd-or-temp-dir-/) |
| 261125-kfc | TUI registry writes keep external config.json edits; never auto-register gsdmm's own oneoff/driver/envelope dirs | 2026-11-25 | 4881f331 | [261125-kfc-fix-tui-registry-lost-update-on-config-j](./quick/261125-kfc-fix-tui-registry-lost-update-on-config-j/) |
| 261125-khh | Settle: always launch a new session, let a pending settle be dropped, quote the owner's reason | 2026-11-25 | 81d1d11c | [261125-khh-settle-always-launch-a-new-session-let-a](./quick/261125-khh-settle-always-launch-a-new-session-let-a/) |
| 261127-0ko | Settle prompt stops once UAT rows are recorded; settle confirm button reads Launch prompt session | 2026-11-27 | d803a714 | [261127-0ko-settle-prompt-stops-once-uat-rows-are-re](./quick/261127-0ko-settle-prompt-stops-once-uat-rows-are-re/) |
| 261130-mh5 | Sync against gsd-core v1.24.0 | 2026-12-01 | 03ca0c07 | [261130-mh5-sync-against-gsd-core-v1-24-0](./quick/261130-mh5-sync-against-gsd-core-v1-24-0/) |
| 261201-89h | Per-session handoffs on the dashboard (GSD-CORE-SYNC Next-sync item 11) | 2026-12-01 | 6cf4a0b0 | [261201-89h-per-session-handoffs-on-the-dashboard-docs-gsd-core-sync-md](./quick/261201-89h-per-session-handoffs-on-the-dashboard-docs-gsd-core-sync-md/) |
| 261201-89j | Global layer for pass-through families in the Project view, commit_docs gitignored rung (GSD-CORE-SYNC Next-sync item 10) | 2026-12-01 | 01f829ac | [261201-89j-global-layer-for-pass-through-families-docs-gsd-core-sync-md](./quick/261201-89j-global-layer-for-pass-through-families-docs-gsd-core-sync-md/) |
| 261201-89i | Phase-scoped report fallback: another phase's stray report no longer counts (GSD-CORE-SYNC Next-sync item 9) | 2026-12-01 | da96f65a | [261201-89i-phase-scoped-report-fallback-docs-gsd-core-sync-md-next-sync](./quick/261201-89i-phase-scoped-report-fallback-docs-gsd-core-sync-md-next-sync/) |
| 261201-89l | Promote parallelization.* to typed rows; read its object form (GSD-CORE-SYNC Next-sync item 2) | 2026-12-01 | ca85f30a | [261201-89l-promote-parallelization-to-typed-rows-docs-gsd-core-sync-md](./quick/261201-89l-promote-parallelization-to-typed-rows-docs-gsd-core-sync-md/) |
| 261201-89k | Release-map badge on archived milestones (GSD-CORE-SYNC Next-sync item 7) | 2026-12-01 | b9659e7e | [261201-89k-release-map-milestone-badge-docs-gsd-core-sync-md-next-sync](./quick/261201-89k-release-map-milestone-badge-docs-gsd-core-sync-md-next-sync/) |
| 261201-89m | Promote flat review.*, refactor.*, security.injection_blocking and hooks.community to typed rows (GSD-CORE-SYNC Next-sync items 3, 4) | 2026-12-01 | 905f0170 | [261201-89m-promote-the-flat-review-keys-then-refactor-and-safety-docs-g](./quick/261201-89m-promote-the-flat-review-keys-then-refactor-and-safety-docs-g/) |
| 261201-aov | Fix flaky test driver::lock::tests::probe_at_reports_absent_free_and_held (forked child holds the lock until exec; tests wait for release) | 2026-12-01 | c95247cb | .planning/quick/261201-aov-fix-flaky-test-driver-lock-tests-probe-at-reports-absent-fre |
| 261201-aow | Fix flaky test the_bridge_pumps_tcp_to_the_egress_socket (free_port race; bridge tests bind-verify and retry) | 2026-12-01 | 2a207703 | .planning/quick/261201-aow-fix-flaky-test-the-bridge-pumps-tcp-to-the-egress-socket-lau |
| 261201-aox | Owner inbox lists per-session handoffs (HANDOFF.<session>/latest.<role>/claimed) per gsd-core v1.24.0 | 2026-12-01 | 5e629e55 | .planning/quick/261201-aox-owner-inbox-lists-only-legacy-handoffs-left-undone-in-item-1 |
| 261201-aoy | Global-layer member merge: show the per-member project+global merge gsd-core uses, honoring project null barriers | 2026-12-01 | 4b352af0 | .planning/quick/261201-aoy-global-layer-member-merge-left-undone-in-item-10-by-quick-26 |
| 261201-bw9 | Fix flaky wall-clock test a_megabyte_of_fence_openers_between_list_items_terminates (deferred.rs; bound by fence work, not time) and the alias-bomb scan test | 2026-12-01 | 77add6f7 | [261201-bw9-fix-flaky-test-deferred-a-megabyte-of-fe](./quick/261201-bw9-fix-flaky-test-deferred-a-megabyte-of-fe/) |
| 261201-nhc | Phase-label fix from UAT (phase 40, UAT test 14): custom and bracket phase labels drop the numeric `P` prefix. Keep `P34` for numeric/decimal phases; show custom and bracket ids bare (`PRODUCT-PRICING: Pricing`, `[GSD.02] 05: Real work`). `ph PRODUCT-BOUNDA…` truncated is fine. Apply everywhere the prefix is built (see phase 40 summaries and src/state_reader/phase_identity.rs). Afterwards record UAT test 14 in .planning/phases/40-custom-and-bracket-phase-identity/40-UAT.md as passed (user decision + fix commit) via the gsd-tools verb the verify workflow uses, then run the gsd-tools verb that completes phase 40 UAT (`phase uat-passed 40` or equivalent). Do not move STATE.md's current phase away from 39 `verifying`. | 2026-12-01 | cb5a1a02 | .planning/quick/261201-nhc-phase-label-fix-from-uat-phase-40-uat-test-14-custom-and-bra |
| 261201-nhg | Wall-clock test audit: find remaining tests asserting on wall-clock time (elapsed < N, timeouts as pass conditions) and convert each one that can flake under load to a deterministic check (work budgets, counters, channels), as 261201-bw9 did. Leave robust real-timeout tests alone and list them in the summary. | 2026-12-01 | e95e53c6 | .planning/quick/261201-nhg-wall-clock-test-audit-find-remaining-tests-asserting-on-wall |
| 261201-nhe | Owner inbox gaps (docs/GSD-CORE-SYNC.md `## Next sync` item 11 note, from 261201-aox): session and claimed handoffs get no run command, and the role's `.continue-here` file isn't shown. Do what gsd-core v1.24.0 supports (~/projects/node/gsd-core tag v1.24.0, read only): offer an upstream resume path if one exists, otherwise show the reason in the row. Update the item 11 note in docs/GSD-CORE-SYNC.md `## Next sync`. | 2026-12-01 | af358ec8 | .planning/quick/261201-nhe-owner-inbox-gaps-docs-gsd-core-sync-md-next-sync-item-11-not |
| 261201-nhf | Global-layer leftovers (item 10 note, from 261201-aoy): spread a global array under a project object the way gsd-core's loader does, and stop a project `commit_docs: null` row from showing the built-in default. Verify both against the installed loader on scratch configs. Update the item 10 note in docs/GSD-CORE-SYNC.md `## Next sync`. | 2026-12-01 | 03940821 | .planning/quick/261201-nhf-global-layer-leftovers-item-10-note-from-261201-aoy-spread-a |
| 261201-nhd | Inbox text output for bracket phases: `inbox` text output still shows bracket phases as `GSD.02-05`; use the display form consistent with task 1. `--json` keeps existing keys (`display_id` already exists). | 2026-12-01 | de66985c | .planning/quick/261201-nhd-inbox-text-output-for-bracket-phases-inbox-text-output-still |
| 261212-fpx | Sync gsdmm config surface and baseline to gsd-core v1.25.0 | 2026-12-12 | e7970c24 | .planning/quick/261212-fpx-sync-gsdmm-config-surface-and-baseline-to-gsd-core-v1-25-0-u |
| 261212-fpy | Re-port .planning readers and session conventions to gsd-core v1.25.0 | 2026-12-12 | dfe70f01 | .planning/quick/261212-fpy-re-port-gsdmm-planning-readers-and-agent-session-conventions |
| 261212-fpz | Audit routing and gsd-tools usage against gsd-core v1.25.0, write sync record | 2026-12-12 | ecf87e0d | .planning/quick/261212-fpz-audit-gsdmm-routing-and-gsd-tools-usage-against-gsd-core-v1 |
| 53 | Make the help screen tests write config into a temp dir instead of /tmp/x | 2026-12-12 | cbedf3df | — |
| 53 | Remove the unused tui-textarea dependency | 2026-12-12 | a51d98b9 | — |
| 261212-kny | Switch rustls crypto provider from ring to aws-lc-rs and lift rustls to 0.23.49 | 2026-12-12 | 425e629d | [261212-kny-switch-rustls-crypto-provider-from-ring-](./quick/261212-kny-switch-rustls-crypto-provider-from-ring-/) |
| 53 | Scope httparse and rustix to the targets that use them (no unused deps on Windows) | 2026-12-13 | 45de6447 | — |
| 261222-ih3 | Staged startup: first frame before any project is read, prioritized background loader, faster state parse | 2026-12-22 | 53890be2 | [261222-ih3-staged-startup-loading-first-frame-after](./quick/261222-ih3-staged-startup-loading-first-frame-after/) |
| 261222-igx | UI decoupling: non-blocking UI thread, no reload loop, no replayed keys, clean end on terminal loss | 2026-12-22 | bc621753 | [261222-igx-ui-decoupling-nonblocking-ui-thread](./quick/261222-igx-ui-decoupling-nonblocking-ui-thread/) |
| 261222-pum | Merge quick/ui-decoupling into the staged startup, fix the slow quit, verify the combination | 2026-12-22 | 416699d1 | [261222-pum-merge-quick-ui-decoupling-into-the-stage](./quick/261222-pum-merge-quick-ui-decoupling-into-the-stage/) |
| 261222-tua | Project creation: time limits for git init and hooks, whole process tree killed, error shown | 2026-12-22 | a00a6cda | .planning/quick/261222-tua-bound-project-creation-project-creator-create-project-runs-g |
| 261222-tub | Scan guards: marker scan proven, Driver tab run listing guarded, todo closed | 2026-12-22 | 3246ebe6 | .planning/quick/261222-tub-launcher-marker-scan-in-flight-flag-todo-planning-todos-pend |
| 261222-tuc | Owner digest directory listing measured (2.1% of parse plus digest CPU) and left as is | 2026-12-22 | 33861148 | .planning/quick/261222-tuc-owner-digest-listing-reuse-the-owner-digest-reader-lists-the |
| 261222-tud | Launcher tests wait for observed conditions instead of fixed times | 2026-12-22 | cace86fe | .planning/quick/261222-tud-launcher-tests-fixed-waits-tests-launcher-caps-rs-launcher-r |
| 261222-tue | cargo update within Rust 1.89, resolver 3, unused chrono serde feature dropped | 2026-12-22 | 07e2353c | .planning/quick/261222-tue-dependencies-run-cargo-update-16-compatible-updates-incl-tok |
| 261223-oaf | Fix the 16 verified review findings in src (review findings set 07) | 2026-12-23 | fb412c46 | .planning/quick/261223-oaf-fix-the-16-verified-review-findings-in-src-review-findings-s |
| 261223-oae | Fix the 17 verified review findings in src (review findings set 05) | 2026-12-23 | e3d0f5d3 | .planning/quick/261223-oae-fix-the-17-verified-review-findings-in-src-review-findings-s |
| 261223-oab | Fix the 11 verified review findings in src/oneoff (review findings set 14) | 2026-12-24 | 338c0f82 | .planning/quick/261223-oab-fix-the-11-verified-review-findings-in-src-oneoff-review-fin |
| 261223-oad | Fix the 9 verified review findings in src/oneoff (review findings set 13) | 2026-12-24 | 681b187d | .planning/quick/261223-oad-fix-the-9-verified-review-findings-in-src-oneoff-review-find |
| 261223-oag | Fix the 13 verified review findings in src/launcher (review findings set 10) | 2026-12-24 | 86478c9c | .planning/quick/261223-oag-fix-the-13-verified-review-findings-in-src-launcher-review-f |
| 261223-oah | Fix the 13 verified review findings in src (review findings set 12) | 2026-12-24 | 5b402f49 | .planning/quick/261223-oah-fix-the-13-verified-review-findings-in-src-review-findings-s |
| 261224-099 | Fix the 11 verified review findings in src/state_reader/roadmap_md.rs (review findings set 20) | 2026-12-24 | 282a4cf5 | .planning/quick/261224-099-fix-the-11-verified-review-findings-in-src-state-reader-road |
| 261223-oac | Fix the 10 verified review findings in src/state_reader (review findings set 18) | 2026-12-24 | f915e96e | .planning/quick/261223-oac-fix-the-10-verified-review-findings-in-src-state-reader-revi |
| 261223-oai | Fix the 13 verified review findings in src/oneoff (review findings set 15) | 2026-12-24 | d45a059c | .planning/quick/261223-oai-fix-the-13-verified-review-findings-in-src-oneoff-review-fin |
| 261223-oaj | Fix the 7 verified review findings in src/state_reader (review findings set 16) | 2026-12-24 | 2f14cf26 | .planning/quick/261223-oaj-fix-the-7-verified-review-findings-in-src-state-reader-revie |
| 261223-oak | Fix the 11 verified review findings in src/state_reader (review findings set 17) | 2026-12-24 | b44b1ae8 | .planning/quick/261223-oak-fix-the-11-verified-review-findings-in-src-state-reader-revi |
| 261224-098 | Fix the 9 verified review findings in src/state_reader (review findings set 19) | 2026-12-24 | 17894022 | .planning/quick/261224-098-fix-the-9-verified-review-findings-in-src-state-reader-revie |
| 261224-jhf | Fix the 13 verified review findings in several folders (review findings set 01) | 2026-12-24 | 48f0cdfd | .planning/quick/261224-jhf-fix-the-13-verified-review-findings-in-several-folders-revie |
| 261224-jhm | Fix the 12 verified review findings in src/launcher (review findings set 11) | 2026-12-24 | 558d0e3b | .planning/quick/261224-jhm-fix-the-12-verified-review-findings-in-src-launcher-review-f |
| 261224-hx1 | Apply one config value to every registered project: CLI config set/unset with --all or named projects and --dry-run, plus a Config tab key with confirmation popup | 2026-12-24 | 8164982f | .planning/quick/261224-hx1-apply-one-config-value-to-every-registered-project-cli-confi |
| 261224-hx2 | Make unset in the Config tab findable, name the GSD default, and allow unset on rows gsd-core works without | 2026-12-24 | 12d47f51 | .planning/quick/261224-hx2-make-unset-in-the-config-tab-findable-name-the-gsd-default-a |
| 261224-09b | Fix the 12 verified review findings in src/ui (review findings set 23) | 2026-12-24 | 163528a8 | .planning/quick/261224-09b-fix-the-12-verified-review-findings-in-src-ui-review-finding |
| 261224-jhk | Fix the 19 verified review findings in src (review findings set 08) | 2026-12-24 | b9eec7d9 | .planning/quick/261224-jhk-fix-the-19-verified-review-findings-in-src-review-findings-s |
| 261224-jhg | Fix the 5 verified review findings in several folders (review findings set 02) | 2026-12-24 | 1d012b58 | .planning/quick/261224-jhg-fix-the-5-verified-review-findings-in-several-folders-review |
| 261224-jhl | Fix the 18 verified review findings in src (review findings set 09) | 2026-12-24 | 0b417f66 | .planning/quick/261224-jhl-fix-the-18-verified-review-findings-in-src-review-findings-s |
| 261224-09g | Fix the 17 verified review findings in src/ui/screens (review findings set 31) | 2026-12-24 | 213e13b2 | .planning/quick/261224-09g-fix-the-17-verified-review-findings-in-src-ui-screens-review |
| 261224-jho | Fix the 4 verified review findings in src/ui/screens (review findings set 24) | 2026-12-25 | 65e40d9e | .planning/quick/261224-jho-fix-the-4-verified-review-findings-in-src-ui-screens-review |
| 261224-jhq | Fix the 18 verified review findings in src/ui/screens (review findings set 28) | 2026-12-25 | a1698eab | .planning/quick/261224-jhq-fix-the-18-verified-review-findings-in-src-ui-screens-review |
| 261224-09e | Fix the 9 verified review findings in src/ui/screens (review findings set 27) | 2026-12-25 | 3e75af36 | .planning/quick/261224-09e-fix-the-9-verified-review-findings-in-src-ui-screens-review |
| 261224-jhs | Fix the 13 verified review findings in src/ui/screens (review findings set 32) | 2026-12-25 | 95202f26 | .planning/quick/261224-jhs-fix-the-13-verified-review-findings-in-src-ui-screens-review |
| 261224-jhj | Fix the 18 verified review findings in src (review findings set 06) | 2026-12-25 | 2d71427e | .planning/quick/261224-jhj-fix-the-18-verified-review-findings-in-src-review-findings-s |
| 261224-09c | Fix the 48 verified review findings in src/ui/screens/detail.rs (review findings set 25) | 2026-12-25 | 0fb0ea4c | .planning/quick/261224-09c-fix-the-48-verified-review-findings-in-src-ui-screens-detail |
| 261224-09d | Fix the 16 verified review findings in src/ui/screens (review findings set 26) | 2026-12-25 | abcfd20f | .planning/quick/261224-09d-fix-the-16-verified-review-findings-in-src-ui-screens-review |
| 261224-jhr | Fix the 15 verified review findings in src/ui/screens (review findings set 30) | 2026-12-25 | 6dd91e12 | .planning/quick/261224-jhr-fix-the-15-verified-review-findings-in-src-ui-screens-review |
| 261224-09a | Fix the 12 verified review findings in src (review findings set 22) | 2026-12-25 | cafda03f | .planning/quick/261224-09a-fix-the-12-verified-review-findings-in-src-review-findings-s |
| 261224-09f | Fix the 9 verified review findings in src/ui/screens/mod.rs (review findings set 29) | 2026-12-25 | 048704d2 | .planning/quick/261224-09f-fix-the-9-verified-review-findings-in-src-ui-screens-mod-rs |
| 261224-jhh | Fix the 19 verified review findings in src/app.rs (review findings set 03) | 2026-12-25 | 874126c7 | .planning/quick/261224-jhh-fix-the-19-verified-review-findings-in-src-app-rs-review-fin |
| 261224-jhi | Fix the 15 verified review findings in src (review findings set 04) | 2026-12-25 | 57e43083 | .planning/quick/261224-jhi-fix-the-15-verified-review-findings-in-src-review-findings-s |
| 261224-jhn | Fix the 15 verified review findings in src/state_reader (review findings set 21) | 2026-12-25 | 383198d8 | .planning/quick/261224-jhn-fix-the-15-verified-review-findings-in-src-state-reader-revi |
| 261226-1hs | Review findings round 2, set 1: push scan against the pinned remote, planted git files below worktrees, run caps, missing tests | 2026-12-26 | 8f4423c9 | .planning/quick/261226-1hs-review-findings-round-2-set-1-push-scan-against-the-pinned-r |
| 261226-1hv | Review findings round 2, set 4: one-off tasks never delete work that exists nowhere else | 2026-12-26 | b0f99e8e | .planning/quick/261226-1hv-review-findings-round-2-set-4-one-off-tasks-never-delete-wor |
| 261226-1ht | Review findings round 2, set 2: project state readers, config unset, frontmatter fences and queue file mode | 2026-12-26 | a76aae36 | .planning/quick/261226-1ht-review-findings-round-2-set-2-project-state-readers-config-u |
| 261226-1hu | Review findings round 2, set 3: late job answers, paste into the move-phase prompt, UI-thread guard | 2026-12-26 | 3d6d731a | .planning/quick/261226-1hu-review-findings-round-2-set-3-late-job-answers-paste-into-th |
| 261226-l5p | Review findings round 3, set 1: planted-file check compares the whole writable git directory against the baseline and reports everything but plain data | 2026-12-26 | de85ca06 | .planning/quick/261226-l5p-review-findings-round-3-set-1-planted-file-check-compares-th |
| 261226-l5q | Review findings round 3, set 2: push asks the remote first, handles shallow clones, keeps a cut-off fetch, checks file names for credentials | 2026-12-26 | ffc8388f | .planning/quick/261226-l5q-review-findings-round-3-set-2-push-asks-the-remote-first-han |
| 261226-ljc | Review findings round 3, set 3: every deletion renames first, then proves, then deletes, and the proof counts what git does not show | 2026-12-26 | ccaad962 | .planning/quick/261226-ljc-review-findings-round-3-set-3-every-deletion-renames-first-t |
| 261226-ljd | Review findings round 3, set 4: a failing git leaves a run unsettled, and landing checks its target and survives an interrupt | 2026-12-27 | 2a994340 | .planning/quick/261226-ljd-review-findings-round-3-set-4-a-failing-git-leaves-a-run-uns |
| 261226-rfe | review findings round 3, set 5: git reads of a project use gsdmm's own settings | 2026-12-27 | ef12bddd | .planning/quick/261226-rfe-review-findings-round-3-set-5-git-reads-of-a-project-use-gsd |
| 261226-rff | review findings round 3, set 6: the planted-file comparison holds across runs, and a landing runs the hooks the project had | 2026-12-27 | bec303c7 | .planning/quick/261226-rff-review-findings-round-3-set-6-the-planted-file-baseline-hold |
| 261227-o2m | review findings round 3, set 7b: a kept one-off clone always has a way to be discarded, and the proof counts the refs of every worktree | 2026-12-28 | e1dcf48b | .planning/quick/261227-o2m-review-findings-round-3-set-7b-a-kept-one-off-clone-always-h |
| 261227-qrx | Bug: a phase that exists only on a linked worktree (not in main's ROADMAP) must open in the Phases tab with its waves and plans, with selection staying stable when ghost rows come and go, and the AgentsScanned gate keeping a view that has only worktree phases | 2026-12-27 | e455fa7d | .planning/quick/261227-qrx-bug-a-phase-that-exists-only-on-a-linked-worktree-not-in-mai |
| 261227-qry | Feature: a dim animated 'Scanning worktrees' line below the phase entries on the Roadmap and Phases lists while the project's first worktree scan result is outstanding | 2026-12-27 | 1bc636ac | .planning/quick/261227-qry-feature-a-dim-animated-scanning-worktrees-line-below-the-pha |
| 3 | Worktree-only phase shows the @ref, stage and counts of the worktree its plans come from | 2026-12-27 | 72968369 | — |
| 261226-t20 | Sync gsdmm config surface and baseline to gsd-core v1.26.0: new and changed config keys, defaults, secret masking, loader and config-set semantics, the three constants, README compatibility note, sync record header, oracle pin certification | 2026-12-28 | 348000f0 | .planning/quick/261226-t20-sync-gsdmm-config-surface-and-baseline-to-gsd-core-v1-26-0-n |
| 261226-t21 | Re-port gsdmm .planning readers and agent and session conventions against gsd-core v1.26.0: milestone percent, total_phases, planned status, blocked and halted plans, verification status, phase resolver, finished-milestone state, quick ids | 2026-12-28 | 4fd8e813 | .planning/quick/261226-t21-re-port-gsdmm-planning-readers-and-agent-and-session-convent |
| 261226-t22 | Audit gsdmm routing, settle and gsd-tools usage against gsd-core v1.26.0 (strict argument checking, find-phase, init.quick, capability list), write the v1.26.0 sync record delta and archive the v1.25.0 delta | 2026-12-28 | 54df29b1 | .planning/quick/261226-t22-audit-gsdmm-routing-settle-and-gsd-tools-usage-against-gsd-c |
| 261227-o2l | Review findings round 3, set 7a: the planted-file check judges every repository of the project by one rule | 2026-12-28 | 885b7ec2 | .planning/quick/261227-o2l-review-findings-round-3-set-7a-the-planted-file-check-judges |
| 3 | Refused one-off landing says how to keep the work; discard copes with processes that end meanwhile | 2026-12-29 | 2e96b0b5 | — |
| 261229-gc0 | Clone git: every git the program runs in or against an agent-written clone or checkout starts nothing named there, proved by marker-file tests | 2026-12-29 | 62336faa | .planning/quick/261229-gc0-clone-git-every-git-the-program-runs-in-or-against-an-agent |
| 261229-gc1 | Driver: planted-file findings are a notice for push and launch, not a stop; open entries only decide which hooks may run at a landing | 2026-12-29 | 6362d020 | .planning/quick/261229-gc1-driver-planted-file-findings-are-a-notice-for-push-and-launc |
| 261229-gc2 | One-off runs: planted-file findings are a note and no longer stop settling, tracking, merge, push, orphan preserving or the resolver | 2026-12-29 | e07f129d | .planning/quick/261229-gc2-one-off-runs-planted-file-findings-are-a-note-and-no-longer |
| 261229-gc3 | Docs, README and module comments say what the planted-file check does now, including the residual risks | 2026-12-29 | e4b9d427 | .planning/quick/261229-gc3-docs-readme-and-module-comments-say-what-the-planted-file-ch |

## Deferred Items

Items acknowledged and deferred at milestone close, most recent first:

| Category | Item | Status | Deferred At | Milestone |
|----------|------|--------|-------------|-----------|
| quick_tasks | 261103-gt1-live-viewer-with-message-injection-and-s | complete | 2026-11-10 | v2.3.0 |
| seeds | SEED-261101-u2f | dormant | 2026-11-10 | v2.3.0 |
| todos | 2026-10-29-v2-carry-capture-pump-redaction-edge-cases.md | (presence-only) | 2026-11-10 | v2.3.0 |
| todos | 2026-10-29-v2-carry-lock-hard-link-blocks-driver-stop.md | (presence-only) | 2026-11-10 | v2.3.0 |
| todos | 2026-10-29-v2-carry-managed-policy-shape-validation.md | (presence-only) | 2026-11-10 | v2.3.0 |
| todos | 2026-10-29-v2-carry-run-file-open-and-size-hardening.md | (presence-only) | 2026-11-10 | v2.3.0 |
| todos | 2026-10-29-v2-carry-unsupervised-child-on-capture-or-parent-failure.md | (presence-only) | 2026-11-10 | v2.3.0 |
| quick_tasks | 260325-reh-fix-6-tech-debt-items-from-v1-0-audit-in | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260327-rhx-rename-the-project-to-gsd-meta-manager | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260401-t7y-add-tui-textarea-for-markdown-viewing-an | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260403-p84-add-pageup-pagedown-scrolling-to-markdow | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260405-27p-fix-folder-appears-empty-after-returning | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260405-oum-add-defaults-tab-to-display-and-edit-pla | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260405-urb-write-a-readme-md-for-github | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260512-ecm-add-support-for-gsd-s-optional-secure-su | unknown | 2026-10-29 | v2.0 |
| quick_tasks | 260908-uqq-fix-driver-startup-deadlock-on-cli-2-1-2 | unknown | 2026-10-29 | v2.0 |
| uat_gaps | 21/21-UAT.md | testing | 2026-10-29 | v2.0 |
| uat_gaps | 05/05-HUMAN-UAT.md (archived v1.1) | diagnosed | 2026-10-29 | v2.0 |
| verification_gaps | 12/12-VERIFICATION.md (archived v1.2) | human_needed | 2026-10-29 | v2.0 |
| verification_gaps | 05/05-VERIFICATION.md (archived v1.1) | human_needed | 2026-10-29 | v2.0 |
| verification_gaps | 02/02-VERIFICATION.md (archived v1.0) | human_needed | 2026-10-29 | v2.0 |
| verification_gaps | 04/04-VERIFICATION.md (archived v1.0) | gaps_found | 2026-10-29 | v2.0 |
| context_questions | 22/22-CONTEXT.md | 5 questions | 2026-10-29 | v2.0 |
| todos | 2026-09-15-make-queue-input-truly-multi-line.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-18-dashboard-verification-status-quote-divergence.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-21-ambiguous-wide-typography-borders-and-darkgray.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-27-tui-badge-for-per-repo-release-maps.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-d17-recovery-block-with-no-direction-items.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-driverctl-fm-status-port-value-boundary-and-bom.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-help-popup-scannable-at-80x24.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-launcher-marker-scan-in-flight-flag.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-retire-test-only-executor-remnants.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-sandbox-drivers-tmpfs-skipped-for-symlinked-planning.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-28-unregister-guard-cached-live-check.md | (presence-only) | 2026-10-29 | v2.0 |
| todos | 2026-10-29-driverctl-log-values-unredacted.md | (presence-only) | 2026-10-29 | v2.0 |
| deferred_items | 19, 21, 25 deferred-items.md (64 anchorable bullets) | acknowledged | 2026-10-29 | v2.0 |

Not acknowledgeable by the CLI writer (241 `deferred_items` hits; the writer refuses GFM table rows and
non-unique bullets in these narrative logs). Disclosed per file instead [inferred — release 2026-10-29]:

| Category | Item | Status | Deferred At | Milestone |
|----------|------|--------|-------------|-----------|
| deferred_items | 19/deferred-items.md (45 hits) | closed by supersession (Phase 31); unanchorable | 2026-10-29 | v2.0 |
| deferred_items | 21/deferred-items.md (193 hits) | closed by supersession (Phase 31); unanchorable | 2026-10-29 | v2.0 |
| deferred_items | 25/deferred-items.md (3 hits) | resolved in its own Resolution section; duplicate bullets | 2026-10-29 | v2.0 |

## Session Continuity

Last session: 2026-12-01T13:52:47.635Z
Stopped at: v2.7.1 released (Fast startup and responsive UI); Phase 39 ready to verify
Resume file: None

Next: verify Phase 39 (`/gsd-verify-work 39`). The Owner Inbox milestone was renumbered v2.5.0 → v2.7.0 on 2026-11-26 and v2.7.0 → v2.8.0 on 2026-12-12 (v2.5.0, v2.6.0 and v2.7.0 shipped as gsd-core syncs meanwhile).
Earlier (2026-12-22): v2.7.1 released and published to crates.io — Fast startup and responsive UI (interim, inside the Owner Inbox milestone).
Earlier (2026-12-12): v2.7.0 released and published to crates.io — gsd-core 1.25.0 Sync (interim, inside the Owner Inbox milestone; it ships the Owner Inbox work merged so far).
Earlier (2026-11-24): v2.6.0 released and published to crates.io — gsd-core 1.23.0 Sync.
Earlier (2026-11-19): v2.5.0 released and published to crates.io — gsd-core 1.22.0 Sync.
Earlier (2026-11-11): v2.4.0 released and published to crates.io — Session Locations.
Earlier (2026-11-11): v2.3.1 released and published to crates.io — Multiplexer Backends (publish fix).
Earlier (2026-11-10): v2.3.0 released — Multiplexer Backends (Release workflow failed: Windows clippy dead-code; never published).
Earlier (2026-11-05): v2.2.0 released — interim gsd-core 1.20.1 Sync & One-off Tasks (never published, same Windows clippy failure).
Earlier (2026-11-03): v2.1.0 released — release commit and annotated tag v2.1.0 created.
Earlier (2026-10-29): v2.0.0 released locally — milestone v2.0 archived, release commit and annotated tag v2.0.0 created.
Earlier session history: `.planning/STATE-ARCHIVE.md`.

## Operator Next Steps


- Start the next milestone with /gsd-new-milestone
