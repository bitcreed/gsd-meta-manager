---
phase: 40-custom-and-bracket-phase-identity
plan: 01
subsystem: state-reader
tags: [phase-identity, custom-ids, gsd-core-1.24.0, router, conformance]

requires:
  - phase: 39
    provides: "non-bracket phase-scoped report check (upstream_is_phase_artifact), unchanged here"
provides:
  - "src/state_reader/phase_identity.rs: the per-snapshot IdentityContext (D-01) and the custom-id readers"
  - "ProjectState.identity, state_md_phase_id, current_phase_id, active_phase_id(), PhaseMarker::decide_id"
  - "custom ROADMAP headings, checklist status, goals, sections, milestone scope, plan rows"
  - "custom directory ownership (.phase-id markers, longest declared prefix) and plan pairing"
  - "router command spelling through IdentityContext::command_spelling"
  - "nine custom oracle fixtures in tests/driver_router_conformance.rs"
affects: [40-02, 40-03, 40-04, 40-05, 40-06]

actuals:
  tokens: 35000
  tasks: 3
  commits: 3
plan_head_before: a88f518d002eea39c1a84c9f42b5d6a110235290
plan_head_after: d362ee44127f0f78c412c894ba01ce7ea39e103a

tech-stack:
  added: []
  patterns:
    - "add alongside: PhaseNum untouched, ids stay String, compared through IdentityContext"
    - "ScanMode { convention, custom } as impl Into<ScanMode> on the five ROADMAP parsers"
    - "readers store one spelling per phase (the declared id)"

key-files:
  created:
    - src/state_reader/phase_identity.rs
  modified:
    - src/state_reader/mod.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/disk_status.rs
    - src/driver/router.rs
    - tests/driver_router_conformance.rs

key-decisions:
  - "ScanMode is a Copy struct { convention, custom }, not a fourth enum variant"
  - "find_phase_dir loads the full identity context, so a custom project is read correctly by every existing caller"
  - "an unsafe custom id parks as StateUnverified with 'phase id X is not command-safe'"

requirements-completed: [PID-01, PID-02, PID-03, PID-04, PID-05]

duration: 28min
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 01: Custom phase identity Summary

**A project with `phase_naming: "custom"` now has its `### Phase PRODUCT-BOUNDARY:` phases read, ordered, matched to `.phase-id`-marked and prefix-owned directories, drawn as the active phase and routed to the same command gsd-core 1.24.0 recommends (nine oracle fixtures agree), while numeric, decimal and M-NN projects are byte-identical.**

## Performance

- **Duration:** about 28 min of agent time (first upstream read 15:16Z, SUMMARY 15:44Z)
- **Tasks:** 3 (one tracer, two auto/TDD)
- **Files modified:** 6 (1 created)

## Accomplishments

- `phase_identity.rs`: `PhaseNaming`, `IdentityConfig`, `ScanMode`, `IdentityContext` with `build`/`load`, `resolve`, `key`/`same`/`cmp`, `dir_owner`/`dir_owner_marked`, `command_spelling`, `phase_from_prose`, `is_sentinel`, `is_declared`; free functions `custom_fold`, `is_custom_shaped`, `is_clean_id`, `read_marker`, `read_markers`.
- Config: `phase_identity_config` reads `phase_id_convention`, `phase_naming` and `project_code` in one raw read with the workstream federation applied per key; `phase_id_convention` is now its `.convention`.
- ROADMAP: the custom heading grammar (2-4 `#`, at most 3 spaces, mandatory colon, optional `(tag)`), checklist status for declared ids only, goals, `phase_section`, milestone scope, `{id}-NN-PLAN.md` plan rows, all beside the unchanged numeric scanners. `**Depends on**` is unchanged (RESEARCH M1).
- Disk: `find_phase_dir_with` / `infer_phase_status_with` resolve custom directories through the marker/prefix ownership rules and keep marked directories out of the numeric fallback; an owner's `AUTH-01` and normalized `02-01` plan/summary stems pair.
- State: `state_md_phase_id`, `current_phase_id`, `active_phase_id()` (larger of STATE and frontier under `IdentityContext::cmp`, exactly `active_phase_number().to_string()` when neither id is carried), `PhaseMarker::decide_id`.
- Router: `decide` spells a custom target through `command_spelling` and parks an id outside `[A-Za-z0-9._-]` (or led by `-`) as `StateUnverified` with `phase id <id> is not command-safe`.
- Conformance: `custom_tree` plus nine `custom_*` fixtures, all agreeing with the installed 1.24.0 oracle ("20 command comparisons, 5 declared divergences, 3 upstream-silent states, over 28 fixtures").

## Task Commits

1. **Task 1 (tracer): read custom phase ids end to end** - `b7b86103` (feat)
2. **Task 2: complete custom phase id readers** - `f0a2d381` (feat)
3. **Task 3: route custom phase ids through the command helper** - `d362ee44` (feat)

**Plan metadata:** the commit carrying this file (docs).

## Final `IdentityContext` API for 40-02..06

`src/state_reader/phase_identity.rs` (all `pub` unless noted):

```rust
pub enum PhaseNaming { Sequential /*default*/, Custom }      // from_config_value(Option<&str>)
pub struct IdentityConfig { pub convention: PhaseIdConvention, pub naming: PhaseNaming, pub project_code: Option<String> }
impl IdentityConfig { pub fn scan_mode(&self) -> ScanMode }
pub struct ScanMode { pub convention: PhaseIdConvention, pub custom: bool }   // Copy; From<PhaseIdConvention>
pub struct IdentityContext {
    pub config: IdentityConfig,
    pub declared: Vec<String>,                                   // ROADMAP custom-heading ids, document order, fold-deduped
    pub markers: BTreeMap<String, String>,                       // phases/<dir> -> .phase-id value
    pub archive_marker_ids: Vec<String>,                         // ordering only
    pub archive_markers: BTreeMap<String, BTreeMap<String, String>>, // milestones/<root>/<dir> -> id (read once)
    pub unmarked_dirs: Vec<String>,                              // phases/ subdirs with no marker, sorted
}
impl IdentityContext {
    pub fn build(config: IdentityConfig, roadmap: Option<&str>, planning_dir: &Path, state_milestone: &str) -> Self;
    pub fn load(planning_dir: &Path) -> Self;                    // for consumers with no ProjectState
    pub fn is_custom(&self) -> bool;
    pub fn resolve(&self, query: &str) -> Option<String>;        // declared/marker spelling, custom projects only
    pub fn key(&self, id: &str) -> String;                       // == phase_key for numeric ids and non-custom projects
    pub fn same(&self, a: &str, b: &str) -> bool;
    pub fn cmp(&self, a: &str, b: &str) -> Ordering;
    pub fn is_sentinel(&self, id: &str) -> bool;
    pub fn dir_owner(&self, dir_name: &str) -> Option<String>;
    pub fn dir_owner_marked(&self, dir_name: &str, marker: Option<&str>) -> Option<String>; // archived dirs: caller passes the marker
    pub fn command_spelling(&self, id: &str) -> Option<String>;  // None = never launch
    pub fn phase_from_prose(&self, text: &str) -> Option<String>;
    pub fn is_declared(&self, id: &str) -> bool;
}
pub fn custom_fold(id: &str) -> String;       pub fn is_custom_shaped(id: &str) -> bool;
pub fn is_clean_id(id: &str) -> bool;         pub fn read_marker(dir: &Path) -> Option<String>;
pub fn read_markers(root: &Path) -> BTreeMap<String, String>;      pub const PHASE_ID_MARKER: &str = ".phase-id";
```

Other new surface: `state_reader::phase_identity_config(planning_dir) -> IdentityConfig` (`pub(crate)`), `disk_status::{find_phase_dir_with, infer_phase_status_with, infer_disk_status_owned, plan_pair_key}`, `roadmap_md::custom_heading_ids`, `ProjectState::{identity, state_md_phase_id, current_phase_id, active_phase_id}`, `PhaseMarker::decide_id`. `roadmap_md::is_sentinel_phase` and `disk_status::upstream_normalize_phase_name` became `pub(crate)`. The five ROADMAP parsers now take `impl Into<ScanMode>` (a bare `PhaseIdConvention` still compiles).

## What 40-03 inherits (scope trimmed mid-run by the orchestrator)

The orchestrator revised 40-01 Task 3 while this plan ran (master `55bb0ea6`) and moved these to 40-03. **Not delivered here, so 40-03 must build them:**

- `IdentityContext::dir_phase_id(dir_name)` (the shared identity-aware directory-token helper).
- `IdentityContext::plan_scope(text)` (commit scope / plan id to phase and plan number).
- The router's `phase_identity(text, convention)` prose gate: it still reduces text through `extract_phase_id` + `phase_key`, so a Deferred Verification row naming a custom id gates only on an exact-spelling match.

**Delivered, so 40-03 can treat as done:** `command_spelling` and its router use with the `phase id <id> is not command-safe` park (tests: `a_custom_id_that_is_not_command_safe_is_parked_and_never_launched`, `a_custom_target_runs_with_its_declared_spelling`); `unsatisfied_dependency` (already resolves through `roadmap_phase`, hence the identity context); `reaches` and `colliding_partial_phase` now compare through `state.identity.same`.

## Inferred decisions

- **ScanMode shape** (plan's discretion): `Copy` struct `{ convention, custom }`, so regex caches stay keyed by convention and Legacy/M-NN pattern strings are byte-identical.
- **Identity storage** (plan's discretion): ids stay `String`, compared through `IdentityContext`; `PhaseNum` untouched.
- **Marker-only ids order by sorted directory name** [inferred, D-05]: upstream's readdir order is unspecified.
- **Order list** is declared ids, then archive-marker ids, then `phases/` marker ids; declared order applies when some declared id is custom-shaped or any marker exists.
- **Control/invisible-character guard** [inferred, T-40-03]: a heading token or marker id with a control or invisible-formatting character is no phase.
- **Path-unsafe heading tokens** [inferred, beyond the plan]: a heading token containing `/`, `\`, NUL or `..` is also no custom phase, as upstream's `customPhaseQuery` returns null for it; the numeric scanners are unchanged.
- **Custom pass adds only custom-shaped ids**: a legacy-shaped heading id the numeric recognizers miss (`### Phase 3:Glued`) stays unread, so a numeric-only custom project equals a sequential one (a test asserts `==` over phases, goals and milestones). Such ids are still in `declared`, for ordering.
- **`LEGACY_PHASE_ID_RE` ported literally**: its decimal tail precedes the dash segments, so `03-01.1` is custom-shaped upstream and here; `3-01` and `2A-2` are legacy-shaped. `IdentityContext::key` still uses the `PhaseNum` key for any id `PhaseNum` parses.
- **`find_phase_dir(planning, number)`** (plan: convention-only wrapper) loads the full context (`IdentityContext::load`), so a custom project is read correctly by every existing caller (browser, detail, agents) until 40-04 passes the snapshot's context. The cost for a non-custom project is the config read it already did.
- **Archive markers are read once per snapshot** into the context (`archive_markers`), not per lookup, because `infer_phase_status` scans the archive roots for every phase.
- **Custom ownership entry rule**: only a custom-shaped id, or a legacy-shaped id some marker records, uses the ownership search; any other (numeric) id uses the legacy matcher over unmarked directories (upstream `customPhaseQuery` returns null for those).
- **STATE id is declared-only**: `state_md_phase_id` is set only when the resolved id is a declared or marker id and does not parse as `PhaseNum`; `current_phase_id` is set only for custom projects. Non-custom projects never carry either.
- **Unsafe id parks late**: `decide` parks an unsafe custom id only when it would otherwise run a command, so gates and `GoalMet` still answer first.
- **Custom plan rows** (`- [x] AUTH-01-PLAN.md`) count only when the stem folds equal to the phase's own id, so a numeric phase counts no custom-stem row.
- **Checklist bullets carry status only** (no name or description), as upstream; the heading's name fills the merged phase.

## Oracle measurements

No measured value differed from 40-RESEARCH.md. All nine custom fixtures agreed with the installed 1.24.0 oracle on first run, with the declared arms: eight `SameCommand` and `custom_executed_gaps` `VerifyGate` (upstream `verify`, this router parks at the gate).

## Deviations from Plan

### Plan-criterion defect (no code change)

**1. [Plan defect] Task 2 criterion `grep -c "fn read_marker"` cannot print 1**
- **Found during:** Task 2 acceptance run.
- **Issue:** the plan also requires `read_markers` (artifact list), and `fn read_marker` is a prefix of `fn read_markers`, so the count is 2.
- **Fix:** none needed; `pub fn read_marker` and `pub fn read_markers` both exist, each once.

### Scope change from the orchestrator

**2. [Scope] Task 3 trimmed during execution** - `dir_phase_id`, `plan_scope` and the router prose/dependency gates were moved to 40-03 by the orchestrator (see "What 40-03 inherits"). Task 3's remaining work (seven fixtures, router tests, command spelling) is complete.

**Total deviations:** 1 plan-criterion defect, 1 orchestrator scope change. **Impact:** none on correctness; every must-have of the trimmed plan is met.

## Issues Encountered

None blocking. The existing `tests/spawn_seam_guard.rs` census is untouched; the two id fields on `ProjectState` hold reader-validated declared ids only.

## Known Stubs

None.

## Threat Flags

None. The marker reader follows the register: T-40-01 (lstat regular file, 1024-byte cap, `read_text_file`; symlink, FIFO and directory tests), T-40-02 (`/`, `\`, NUL, `..` rejected), T-40-03 (control and invisible characters), T-40-04 (`command_spelling` alphabet and the park), T-40-05 (`regex` crate).

## Next Phase Readiness

40-02 (bracket) can extend `PhaseIdConvention`, `IdentityConfig::scan_mode` (bracket clears `custom`) and `IdentityContext::build` (which already receives `state_milestone`). 40-03 must add `dir_phase_id`, `plan_scope` and the router prose gate.

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test --locked --no-fail-fast` passes in full (every suite 0 failed, no SKIP), including `driver_router_conformance` against the installed gsd-core 1.24.0 oracle, `driver_router_table`, `state_reader_test` and `owner_audit_conformance`.
- `tests/state_reader_test.rs` is untouched by any (40-01) commit; the only test file touched is `tests/driver_router_conformance.rs`.
- Every pre-existing test passes unedited except `every_fixture_reaches_the_state_it_is_named_for`'s lookup (`phase_disk_statuses.get` to `disk_status_for`).

## Self-Check: PASSED

Found: `src/state_reader/phase_identity.rs`, `tests/driver_router_conformance.rs`, this file; commits `b7b86103`, `f0a2d381`, `d362ee44` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
