---
phase: 40-custom-and-bracket-phase-identity
plan: 02
subsystem: state-reader
tags: [phase-identity, bracket-ids, adr-612, gsd-core-1.24.0, router, conformance]

requires:
  - phase: 40-01
    provides: "IdentityContext, ScanMode, find_phase_dir_with / infer_phase_status_with, command_spelling and its router park"
provides:
  - "PhaseIdConvention::Bracket (exact `bracket`); bracket wins over custom naming"
  - "phase_identity: bracket_key, bracket_dir_token, qualified_key, display_for, IdentityContext.active_milestone / display_id / is_bracket / bracket_query_key / bracket_bare_token, bracket branches of resolve / key / same / cmp / command_spelling / phase_from_prose"
  - "ROADMAP bracket reader intro (headings, checklist rows, goals, sections, `vX.Y` milestone scope) over three-slot regex caches"
  - "bracket STATE current_phase, frontier, directories, report scope (VERIFICATION/UAT only) and plan stems"
  - "router command spelling from the resolved bracket phase"
  - "four bracket oracle fixtures in tests/driver_router_conformance.rs"
affects: [40-03, 40-04, 40-05, 40-06, 40-07]

actuals:
  tokens: 31700
  tasks: 2
  commits: 2
plan_head_before: 05fab12fea63c42f94da97ba1e65abb32a10164d
plan_head_after: d52303972110e718c6b1501487f7771afbf56f3b

tech-stack:
  added: []
  patterns:
    - "stored bracket identity is the canonical qualified key `CODE.MM-PP[.SS]`, compared through a folded key"
    - "regex caches keyed by convention widen to three slots; Legacy and M-NN compile their original pattern strings"
    - "the bracket id is read back from the text before the id token, so capture-group numbering of the old patterns never moves"
    - "bare tokens resolve against the active milestone at query time (roadmap_phase, directory selection), never at store time"

key-files:
  created: []
  modified:
    - src/state_reader/phase_num.rs
    - src/state_reader/phase_identity.rs
    - src/state_reader/mod.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/disk_status.rs
    - src/driver/router.rs
    - tests/driver_router_conformance.rs

key-decisions:
  - "bracket phases are stored by the qualified key; the display form `[GSD.02] 05` is produced only by display_for / display_id"
  - "IdentityContext::key folds a bracket id behind a NUL prefix so a malformed id such as `GSD.2-5` can never equal a real key"
  - "the disk frontier of a bracket project is the first unfinished phase of the active milestone; with no active milestone no bracket phase is a frontier"

requirements-completed: [PID-01, PID-02, PID-03, PID-04, PID-05]

duration: 36min
completed: 2026-12-01
status: complete
---

# Phase 40 Plan 02: Bracket phase identity Summary

**A project with `phase_id_convention: "bracket"` now has its `### [GSD.02] 05: Real work` phases read as qualified keys per `vX.Y` milestone, matched to `GSD.02-05-real-work` directories, scoped to their own VERIFICATION/UAT reports, resolved from STATE's bare `current_phase: 05`, and routed to the bare command gsd-core 1.24.0 prints (four oracle fixtures agree), while numeric, decimal, `M-NN` and custom projects are byte-identical.**

## Performance

- **Duration:** about 36 min of agent time (first upstream read 15:54Z, last verification 16:24Z)
- **Tasks:** 2 (one tracer, one auto/TDD)
- **Files modified:** 7 (none created)

## Accomplishments

- `PhaseIdConvention::Bracket`, selected only by the exact string `bracket` (`Bracket`, `BRACKET` stay Legacy). Both convention tests flipped (only their `bracket` row changed). Under Bracket custom naming is ignored: `IdentityConfig::scan_mode` clears `custom`, `IdentityContext::is_custom` is false, no `.phase-id` is read.
- Identity model (D-03): a bracket phase is stored as `GSD.02-05` (code upper-cased, canonical widths) in `RoadmapPhase.number` and every map key; `GSD.01-05` and `GSD.02-05` never merge. Equality folds case and padding like upstream `bracketQualifiedKey` (`GSD.02-05` = `gsd.02-5`); digit runs are de-padded as text and ordered by length then text, so a 30-digit milestone neither wraps nor panics (T-40-07).
- ROADMAP (D-07/D-08): the bracket reader intro `[CODE.MM] PP:`, `[CODE.MM]PP:`, `[CODE.MM] Phase PP:` and the migration-window `Phase PP:` in the heading and the three checklist scanners; the word-first and dash forms, an unpadded milestone or phase and a letter suffix are no phase (research C1, D-03). The milestone section is found by its `vX.Y` heading (the `[CODE.MM]` is stripped from the label, so STATE's `milestone: v2.0` finds it); goals, sections and plan rows follow.
- STATE and frontier (D-09): `current_phase: 05` gives `state_md_phase_id == Some("GSD.02-05")` and keeps `state_md_phase_number == Some(5)`; the frontier is the first unfinished phase of the active milestone (`current_phase_id` its key, `current_phase_number` its bare number).
- Directories (D-10): bracket directories match on the qualified key (a bare query never reaches another milestone's `GSD.01-05-*`, two directories of one phase refuse); a phase of the active milestone with no bracket directory still finds a legacy `05-real-work` (migration window). Plan and summary stems pair unqualified (`05-01`) and qualified (`GSD.02-05-01`, key checked against the directory's).
- Report scope (D-11, amendment C2): `upstream_is_phase_artifact_with(file, dir, convention)` is `isPhaseArtifact`'s bracket branch verbatim; the convention is threaded into the VERIFICATION/UAT pick only (step 2 uses the bracket dir token, step 3 the bracket branch). CONTEXT/RESEARCH and the owner audit scan stay convention-less, so a foreign `03-CONTEXT.md` still makes `GSD.02-05-real-work` discussed.
- Commands (D-12): `decide` spells a bracket command from the resolved phase (`5`, `05`, `GSD.02-05` all run `/gsd-execute-phase 05`; `GSD.01-05` runs `/gsd-execute-phase GSD.01-05`); the display form never reaches a command (T-40-06).
- Conformance (D-14): `bracket_tree` and `bracket_planned`, `bracket_executed_gaps`, `bracket_foreign_report`, `bracket_foreign_context` all agree with the installed gsd-core 1.24.0 oracle ("22 command comparisons, 7 declared divergences, 3 upstream-silent states, over 32 fixtures").

## Task Commits

1. **Task 1 (tracer): read bracket phase ids end to end** - `7c70a78e` (feat)
2. **Task 2: scope bracket reports and route bracket fixtures** - `d5230397` (feat)

**Plan metadata:** the commit carrying this file (docs).

## Final names and signatures for 40-03..07

`src/state_reader/phase_identity.rs`:

```rust
pub fn bracket_key(s: &str) -> Option<String>;          // "GSD.02-05-real-work" -> Some("GSD.2-5"); comparison key only, never stored
pub fn bracket_dir_token(dir: &str) -> Option<String>;  // "GSD.02-05.03-sub" -> Some("05.03"); BRACKET_DIR_TOKEN_RE group 1
pub fn qualified_key(code: &str, milestone: &str, token: &str) -> Option<String>; // ("gsd","02","05.03") -> Some("GSD.02-05.03"); None unless every segment is canonical
pub fn display_for(convention: PhaseIdConvention, id: &str) -> Option<String>;     // Bracket + canonical key -> "[GSD.02] 05"
impl IdentityContext {
    pub active_milestone: Option<String>,               // field: "GSD.02"
    pub fn is_bracket(&self) -> bool;
    pub fn display_id(&self, id: &str) -> Option<String>;            // display_for(self.config.convention, id)
    pub fn bracket_query_key(&self, query: &str) -> Option<String>;  // folded key of a qualified or active-milestone-qualified query
    pub fn bracket_bare_token(&self, query: &str) -> Option<String>; // bare PP[.SS]: a bare query as written, a qualified one only in the active milestone
    pub fn resolve(&self, query: &str) -> Option<String>;            // bracket: canonical qualified spelling ("5" -> "GSD.02-05")
    pub fn command_spelling(&self, id: &str) -> Option<String>;      // bracket: "05" / "05.03" in the active milestone, "GSD.01-05" elsewhere, None for sentinel / display form / malformed
}
```

Other new surface: `disk_status::upstream_is_phase_artifact_with(file, dir, convention)` (the two-argument form stays convention-less), `ProjectState::roadmap_phase` resolves a bare bracket token against the active milestone as a second pass, `roadmap_md::{BRACKET_INTRO, phase_intro, bracket_lead, bracket_number}` (private).

What 40-03 inherits and must know:

- `IdentityContext::key` returns a NUL-prefixed folded key for a bracket id (see Inferred decisions), so never compare `bracket_key` output against `key` output or a written id.
- `IdentityContext::is_sentinel` has no bracket rule yet; `command_spelling` already consults it, so adding the milestone `00` / `999` rule there makes sentinel keys spell `None` at once.
- `IdentityContext::cmp` orders two bracket keys by (milestone, phase, sub-phase); a bracket key against a numeric id falls to the numeric rule (numeric first). The full ordering table and the migration-window rule are 40-03's.
- `phase_from_prose` under bracket reads only the bare numeric token (`05`, `Phase 05`) and qualifies it; `[CODE.MM] PP` prose, handoffs and `extract_phase_id`'s bracket slot (the Legacy token) are 40-03's.
- Not built here, as planned: the full M4 heading table beyond the reader intro, checklist completion rules, M2 bracket dependencies (`parse_depends_on` is unchanged), sentinels, the name-only `## [CODE.MM] Name` milestone fallback.

## Inferred decisions

- **Folded key namespace** [found by a test, Rule 1]: `IdentityContext::key` prefixes the folded bracket key with U+0000. Without it `phase_key("GSD.2-5")` (the malformed id, which names nothing upstream) equalled the folded key `GSD.2-5` of `GSD.02-05`, so `decide(&state, "GSD.2-5")` ran a command. `bracket_key` itself keeps the plan's `GSD.2-5` output.
- **Bracket id token** (plan's discretion): the Bracket slot reads the Legacy id token (`PHASE_ID`) so a legacy `### Phase 09:` still reads; a letter-led token after a `[CODE.MM]` lead is dropped by `qualified_key`, not by the regex, because the `regex` crate has no `(?=\d)`. The upstream intro is `\[ID\][ \t]*(?:Phase\s+|(?=\d))`; this build's is `\[ID\][ \t]*(?:Phase\s+)?`.
- **ASCII-only case folding**: the intro uses `(?i-u:phase)` and `[A-Za-z]`, as upstream's `/i` without `/u`, so a Kelvin sign or long s never matches.
- **Heading separator**: the bracket slot's separator is the colon only (`:\s*`); the spaced-dash form (`### [GSD.02] 06 - Name`) is no phase (a declaration-only scan upstream, C1). Legacy and M-NN keep their separator.
- **Id read back from the text**: the bracket interior is not a capture group; `bracket_lead` reads it from the text before the id token, so the capture numbering of the Legacy and M-NN patterns is untouched.
- **Phase token width**: `bracket_dir_token` and `bracket_key` take the phase digits of any width (upstream's `BRACKET_DIR_TOKEN_RE` `\d+`), not "canonical widths" as the plan's wording has it; `GSD.02-5-x` is a bracket directory of phase 5. Only a stored qualified key (`qualified_key`) enforces canonical segments, so `[GSD.02] 5:` is no phase (D-03).
- **Unsafe integers**: upstream's `bracketQualifiedKey` returns null for a segment past `Number.MAX_SAFE_INTEGER`; this build keys it as text (the plan's T-40-07 mitigation), so such ids neither collide nor panic.
- **Active milestone**: STATE's `milestone:` is read whole as upstream's `milestoneToken` does (`v2.0`, `2.0`, `V10.1`; `v2.0 Foundation` and `next` are no milestone), `project_code` upper-cased; a project code that is not `[A-Za-z][A-Za-z0-9_]*` gives none.
- **Frontier scope** [inferred]: the frontier skips bracket phases outside the active milestone (and every bracket phase when there is no active milestone); the "all implemented" fallback is the last in-scope phase.
- **Milestone label**: under Bracket the leading `[CODE.MM]` is removed from a milestone heading's label (`## [GSD.02] v2.0` is `v2.0`), so `active_milestone_index` matches STATE's `milestone: v2.0`. A legacy numeric heading inside a section scopes by `phase_key` (`9` for `Phase 09`).
- **Lookup order**: `roadmap_phase` tries the written id first, then the active-milestone qualification of a bare token, so a legacy numeric phase `09` in the migration window is found as itself.
- **Migration-window directories**: a phase of the active milestone with no bracket directory falls back to the legacy matcher over the directories that are not bracket-qualified (`matchPhaseDirs`'s `candidates` filter); another milestone's key never does.
- **Plan rows**: the Bracket slot of `plan_checklist_re` also counts milestone-qualified rows (`- [x] GSD.02-05-01-PLAN.md`).
- **Section lookup** (beyond the plan): `locate_phase_section` also finds a bracket heading by a qualified id, so the Backlog/section readers do not miss a bracket phase.
- **Commit split**: `disk_status.rs` carries Task 1's directory matching and Task 2's report scope and stem pairing interleaved in one file with shared tests, so both landed in `7c70a78e`; `d5230397` carries the three Task 2 oracle fixtures.

## Oracle measurements

No measured value differed from 40-RESEARCH.md. All four bracket fixtures agreed with the installed 1.24.0 oracle on first run: `bracket_planned` and `bracket_foreign_context` `SameCommand`, `bracket_executed_gaps` and `bracket_foreign_report` `VerifyGate` (upstream `verify`, this router parks at the gate).

## Deviations from Plan

### Auto-fixed Issues

**1. [Rule 1 - Bug] A malformed bracket id equalled a real phase's folded key**
- **Found during:** Task 1 (router test `a_bracket_display_form_or_unqualifiable_target_is_unverified_and_never_launched`)
- **Issue:** `phase_key("GSD.2-5")` is `GSD.2-5`, the same text `bracket_key("GSD.02-05")` returns, so `same("GSD.02-05", "GSD.2-5")` held and the router ran `/gsd-execute-phase 05` for a target upstream refuses.
- **Fix:** `IdentityContext::key` namespaces the folded key (NUL prefix); a unit test asserts `key("GSD.02-05") != key("GSD.2-5")` and `!same(..)`.
- **Files modified:** `src/state_reader/phase_identity.rs`
- **Commit:** `7c70a78e`

**2. [Rule 3 - Blocking] clippy `if_same_then_else` in `decide`**
- **Found during:** Task 1 gate
- **Issue:** the bracket and custom branches of the spelling `if` had identical bodies.
- **Fix:** one branch with `is_bracket() || (is_custom() && non-numeric)`.
- **Files modified:** `src/driver/router.rs`
- **Commit:** `7c70a78e`

### Plan-criterion notes (no code change)

- The plan's "canonical widths" for `bracket_dir_token` contradicts upstream's `BRACKET_DIR_TOKEN_RE`; the upstream regex was followed (Inferred decisions).
- Task 2's commit holds the three fixtures only (see the commit split above).

**Total deviations:** 2 auto-fixed (1 bug, 1 lint), 0 scope changes. **Impact:** none on the plan's goal.

## Issues Encountered

None blocking. The tool sandbox refuses compound shell lines that mix `git` with other commands and `git -C` through `~`; each was split or spelled with a literal path.

## Known Stubs

None.

## Threat Flags

None. T-40-06: only `command_spelling` spells commands (alphabet `[A-Za-z0-9._-]`), `display_id` / `display_for` are the only producers of the display form, and tests assert `roadmap_phase("[GSD.02] 05")` is `None`, `decide` parks the display form and no Run command contains `[`. T-40-07: `bracket_key` / `cmp` never parse a segment into an integer (30-digit milestone and 20-digit phase tests). T-40-08 accepted as planned (an unparseable STATE milestone leaves no active milestone and bare tokens abstain, tested).

## Next Phase Readiness

40-03 can build the rest of the bracket grammar on `bracket_number` / `bracket_lead` (ROADMAP), `IdentityContext::{key, cmp, is_sentinel, phase_from_prose}` and the bracket `command_spelling`; the four fixtures already prove the planned / executed / foreign-report / foreign-context routes, and 40-03 adds `bracket_qualified_dep` and `bracket_subphase` (the state guard panics on an unmapped `bracket_*` shape, by design).

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test --locked --no-fail-fast` passes in full (69 suites, 0 failed), including `driver_router_conformance` and `owner_audit_conformance` against the installed gsd-core 1.24.0 oracle (no `SKIP:` line).
- Task 1 acceptance: `Bracket` in phase_num.rs 5 (>=2), `OnceLock<Regex>; 2]` 0, `OnceLock<Regex>; 3]` 8 (>=8), `pub fn bracket_key` 1, `name: "bracket_planned"` 1. Task 2 acceptance: `name: "bracket_` 4, `bracket_dir_token` in disk_status.rs 5 (>=2), `PhaseIdConvention::Bracket` in disk_status.rs 7 (>=1).
- `git log -F --grep='(40-02)' --name-only --format= -- tests/ | sort -u` prints only `tests/driver_router_conformance.rs`; the only pre-existing test bodies edited are the two convention tests (their `bracket` row), plus the new `bracket_` arm in `every_fixture_reaches_the_state_it_is_named_for`.
- No oracle verb is named in code under `src/` by this plan.

## Self-Check: PASSED

Found: all seven modified files; commits `7c70a78e` and `d5230397` are ancestors of HEAD.

---
*Phase: 40-custom-and-bracket-phase-identity*
*Completed: 2026-12-01*
