# Roadmap: GSD Meta Manager

## Milestones

- ✅ **v1.0 MVP** - Phases 01-04 (shipped 2026-03-26)
- ✅ **v1.1 Polish & Power Features** - Phases 05-09 (shipped 2026-03-27)
- ✅ **v1.2 Housekeeping & Archive Browser** - Phases 10-13 (shipped 2026-04-01)
- ✅ **v1.3 Configuration & Pipeline Visibility** - 10 quick tasks (shipped 2026-05-09)
- ✅ **v1.4 Live Sessions & Document Browsing** - 4 quick tasks (shipped 2026-05-12)
- ✅ **v1.5.0 Sub-phase Artifact Detection** - 2 quick tasks (shipped 2026-05-15)
- ✅ **v1.6.0 GSD 1.8.0 Catch-up** - 1 quick task + 2 fast tasks (shipped 2026-07-22)
- ✅ **v2.0 Autonomous Orchestration** - Phases 14-31 (shipped 2026-10-29 as v2.0.0; Phases 19, 21, 22, 23 closed by supersession; Phase 32 deferred to backlog 999.8)
- ✅ **v2.3.0 Multiplexer Backends** - Phase 33 (shipped 2026-11-10 as v2.3.0; number 32 skipped, it names the deferred v2.0 phase now backlog 999.8)
- 🚧 **v2.8.0 Owner Inbox** - Phases 34-39 (in progress, started 2026-11-14)

## Phases

**Phase Numbering:**

- Integer phases (1, 2, 3): Planned milestone work
- Decimal phases (2.1, 2.2): Urgent insertions (marked with INSERTED)

Decimal phases appear between their surrounding integers in numeric order.

<details>
<summary>v1.0 MVP (Phases 01-04) - SHIPPED 2026-03-26</summary>

See `.planning/milestones/v1.0-phases/` for archived phase artifacts.

Phase 01: Project Foundation (3 plans, complete)
Phase 02: Dashboard & Navigation (3 plans, complete)
Phase 03: Live State & Visualization (2 plans, complete)
Phase 04: Project Creation & Queue (2 plans, complete)

</details>

<details>
<summary>v1.1 Polish & Power Features (Phases 05-09) - SHIPPED 2026-03-27</summary>

See `.planning/milestones/v1.1-phases/` for archived phase artifacts.

Phase 05: State Reader Accuracy (5 plans, complete)
Phase 06: Read-Only Views (4 plans, complete)
Phase 07: Execution Flow & GSD Integration (3 plans, complete)
Phase 08: Queue Execution (2 plans, complete)
Phase 09: Claude Session Management (2 plans, complete)

</details>

<details>
<summary>v1.2 Housekeeping & Archive Browser (Phases 10-13) - SHIPPED 2026-04-01</summary>

See `.planning/milestones/v1.2-phases/` for archived phase artifacts.

Phase 10: Tech Debt Cleanup (1 plan, complete)
Phase 11: Paused Project Detection (1 plan, complete)
Phase 12: Milestone Archive Browser (3 plans, complete)
Phase 13: Queue Execution Research (1 plan, complete)

</details>

<details>
<summary>v1.3 Configuration & Pipeline Visibility (10 quick tasks) - SHIPPED 2026-05-09</summary>

No formal phases — the milestone shipped entirely via `/gsd-quick` tasks
listed in `STATE.md` "Quick Tasks Completed":

- 260401-t7y: tui-textarea + $EDITOR shell-out for archive/backlog markdown
- 260403-p84: PageUp/PageDown scrolling on the detail screen
- 260405-27p: fix folder appears empty after returning from markdown view
- 260405-oum: initial Defaults tab — display + edit .planning/config.json
- 260405-urb: GitHub-ready README.md
- 260509 (defaults dropdown): replace toggle-on-Enter with dropdown picker; include `adaptive` profile
- 260509-k9m: surface intel/graphify keys; text-input for String rows; `x`-to-clear shortcut
- 260509-zh2: layer ~/.gsd/defaults.json under project config; six-section layout matching `/gsd-settings`; `[d]` toggle to edit defaults; pipeline sub-stage drill-down
- 260509-t8m: Tab-to-switch into a tmux Claude session

</details>

<details>
<summary>v1.4 / v1.5.0 / v1.6.0 (quick tasks only) - SHIPPED 2026-05-12 → 2026-07-22</summary>

No formal phases — see `.planning/MILESTONES.md` and `STATE.md`
"Quick Tasks Completed" for the full task list.

</details>

<details>
<summary>✅ v2.0 Autonomous Orchestration (Phases 14-31) - SHIPPED 2026-10-29 (v2.0.0)</summary>

Full phase details: `.planning/milestones/v2.0-ROADMAP.md`. Phase artifacts: `.planning/milestones/v2.0-phases/`.
Requirements: `.planning/milestones/v2.0-REQUIREMENTS.md`. Audit: `.planning/milestones/v2.0-MILESTONE-AUDIT.md`.

- [x] **Phase 14: UI Fixes** - Four display defects that misreport project state (completed 2026-07-29)
- [x] **Phase 15: Transport Foundation** - Duplex `stream-json` executor with envelope-derived outcomes (completed 2026-07-29; retired in part by Phase 31)
- [x] **Phase 16: Run Journal & State Substrate** - Durable, redacted, cheap-to-read run record (completed 2026-07-29)
- [x] **Phase 17: Supervisor** - Detach, kill switch, dry-run, single-run lock, opt-in gate (completed 2026-07-29; retired in part by Phase 31)
- [x] **Phase 18: Driver Tab, Live Watch & Durable Injection** - Manual ship point: run and steer from the TUI (completed 2026-07-29; retired in part by Phase 31)
- [x] ~~**Phase 19: GITSAFE — Git & Blast-Radius Envelope**~~ - SUPERSEDED 2026-10-14 by spikes 001/002 (sandbox without push credentials, plus a gsd-mm push step outside it). Gap loop closed by supersession, not resumed; Phase 31 deleted the code (closed 2026-10-28)
- [x] **Phase 20: Deterministic Decision Router & Run Bounds** - Rules pick the next command; runs stop themselves (verified 5/5 on 2026-08-19; kept as the advisory `next --json` hint) [inferred: completion marked at re-plan]
- [x] ~~**Phase 21: LLM Goal Layer & Prompt-Injection Hardening**~~ - SUPERSEDED 2026-10-14. The master driver is the goal layer, DIRECTION.md is the approved plan, and injection is contained by the sandbox. Paused at 4/5 (hard ceiling); gap loop closed by supersession, not resumed; Phase 31 deleted the code (closed 2026-10-28)
- [x] ~~**Phase 22: Container Execution Target**~~ - SUPERSEDED 2026-10-14 by bwrap + `systemd-run --user --scope` (Phase 28). 0/4 plans executed, no code landed (closed 2026-10-28)
- [x] ~~**Phase 23: Gate Policy & Auto-Validation**~~ - SUPERSEDED 2026-10-14 by per-item done-when plus standing rules in DIRECTION.md (Phase 29). Never planned (closed 2026-10-28)
- [x] **Phase 24: Roadmap Tab Redesign & Detail-Tab Consolidation** - Master/detail roadmap with a selection cursor; eight detail tabs instead of ten (completed 2026-09-23)
- [x] **Phase 25: Running Agents & Live Wave View** - Per-project view of running GSD agents and executor wave progress, read from worktrees and Claude subagent metadata (completed 2026-09-25)
- [x] **Phase 26: Driver Validation Spike 003** - Prove gap rounds 1-2, divergence parking and no-respawn on a real GSD phase before any Rust (completed 2026-10-16; superseded by 26.1, closed 2026-10-28 without re-verification)
- [x] **Phase 26.1: Driver Validation Spike 003 Re-run** (INSERTED) - Fix gap-round counting, headless-driver liveness and T-26-11, then re-run Opus to prove VALID-01/02 (completed 2026-10-18)
- [x] **Phase 27: driverctl & Driver Frontmatter** - Rust single writer of run state; exchange-splice frontmatter on DIRECTION.md (completed 2026-10-19)
- [x] **Phase 28: Sandboxed Driver Launcher** - bwrap + cgroup scope, outside lock and hard caps, per-run config and auth, push outside the sandbox, macOS degraded mode (completed 2026-10-24)
- [x] **Phase 28.1: Sandbox Egress & Agent-Channel Isolation** (INSERTED) - `--unshare-net` + allowlisting egress proxy, `$HOME` allowlist, planted-file guard, agent-tool denies, nested-agent cap check, degraded-mode gap reporting (completed 2026-10-28)
- [x] **Phase 29: Master Prompt & Run Templates** - Shipped, versioned master prompt; DIRECTION/LOG templates; explicit stop-rule precedence; reconciliation (completed 2026-10-20)
- [x] **Phase 30: Driver Tab on DIRECTION.md** - TUI reads the frontmatter (status, caps, heartbeat, crash) and steers by editing `control` (completed 2026-10-24)
- [x] **Phase 31: Retire Superseded Envelope & Goal-Layer Code** - Remove or rewire the Phase 19/21/22 code; close their threat ids as superseded (completed 2026-10-28)

</details>

<details>
<summary>✅ v2.3.0 Multiplexer Backends (Phase 33) - SHIPPED 2026-11-10 (v2.3.0)</summary>

Full phase details: `.planning/milestones/v2.3.0-ROADMAP.md`. Phase artifacts: `.planning/milestones/v2.3.0-phases/`.
Requirements: `.planning/milestones/v2.3.0-REQUIREMENTS.md` (MUX-01..07, all Complete). Also shipped: quick 261110-qap (`status --json` + `--skill`).

- [x] **Phase 33: Terminal multiplexer backend seam + herdr support** - `MultiplexerBackend` seam replacing `terminal_switch.rs`, tmux migrated, herdr launch and focus, innermost-wins nesting (2/2 plans; completed 2026-11-10, re-verified after review fixes)

</details>

### 🚧 v2.8.0 Owner Inbox (In Progress)

Requirements: `.planning/REQUIREMENTS.md` (OWN-01..OWN-31). Source of truth: `.planning/research/OWNER-INBOX-UX.md` (section 6 phase split, section 7 decision defaults D1-D12).

- [ ] **Phase 34: Owner items reader + inbox CLI** - Native per-item UAT/VERIFICATION reader matching `audit-uat` (conformance oracle), owner lanes and rules, `inbox [--json]`, `owner` counts in `status --json`
- [x] **Phase 35: Decisions, code-needed and gates** - Debug, handoff, context-question, gaps_found and todo signals plus the milestone gate (`closes_after`), surfaced in `inbox` and `status` (completed 2026-11-14)
- [ ] **Phase 36: Dashboard and detail** - `You` column, summary line, `has owner work` sort rank, `/y` filter and the Owner block on the detail Phases tab (UI, human UAT)
- [ ] **Phase 37: Inbox screen and actions** - Cross-project inbox screen (`i`) with run command (`v`), acknowledge via gsd-core (`A`) and copy checklist (`y`) (UI, human UAT)
- [ ] **Phase 38: Inbox digest and triage hygiene** - Short `inbox` digest with ranked next actions, `inbox <alias>`/`--lane`/`--all`, phases collapsed in multi-project views, stale fold, duplicate-UAT merge, `decision?`/`looks resolved` labels
- [ ] **Phase 39: Check actions through GSD** - Won't-do and defer/move actions on a check or phase that launch a GSD command with a plain-language instruction and file a todo for the target phase (UI, human UAT)
- [x] **Phase 40: Custom and bracket phase identity** - Recognize gsd-core custom (`phase_naming: "custom"`, `.phase-id`) and bracket (`[GSD.02] 05`) phase ids in every reader, the router/driver and the TUI; numeric, decimal and `M-NN` phases unchanged (GSD-CORE-SYNC Next sync item 8) (completed 2026-12-01)
