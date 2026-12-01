# Phase 40: Custom and bracket phase identity - Research

**Researched:** 2026-12-01
**Domain:** gsd-core v1.24.0 phase-identity grammar ported into gsdmm's Rust readers, router and consumers
**Confidence:** HIGH (every routing-relevant claim measured against the installed 1.24.0 oracle or read at tag `v1.24.0`)

This document builds on the two REF digests in this directory and does not repeat them:
`40-REF-UPSTREAM-IDENTITY.md` (the upstream grammar, cited at the tag) and `40-REF-FOOTPRINT.md`
(every gsdmm site). It adds the measurements the orchestrator asked for (dependency grammar,
commit-scope and plan-file spelling), three contradictions with CONTEXT decisions, and the
conformance fixture shapes.

<user_constraints>
## User Constraints (from CONTEXT.md)

### Locked Decisions

#### Oracle facts measured for this discussion (installed gsd-core 1.24.0, 2026-12-01)

Probe trees (bracket: `{"phase_id_convention":"bracket","project_code":"GSD"}`, two milestones
`## [GSD.01] v1.0` and `## [GSD.02] v2.0`, both with a phase `05`, dirs `GSD.01-05-old` and
`GSD.02-05-real-work`, STATE `milestone: v2.0`, `current_phase: 05`; custom:
`{"phase_naming":"custom","project_code":"CCM"}`, headings `### Phase PRODUCT-BOUNDARY:` and
`### Phase AUTH:`, dirs `CCM-PRODUCT-BOUNDARY-product-boundary` with `.phase-id` and an unmarked
`CCM-AUTH-login`):

- bracket `init.manager`: lists only the active milestone's phases; `number: "05"`,
  `display_id: "[GSD.02] 05"`; `recommended_actions[].phase: "05"`, `command:
  "/gsd-execute-phase 05"`.
- bracket `init.phase-op`: `05` → `GSD.02-05-real-work` (active milestone); `GSD.02-05` → same;
  `GSD.01-05` → `GSD.01-05-old`; the display form `[GSD.02] 05` → `phase_found: false`.
- custom `init.manager`: `number: "PRODUCT-BOUNDARY"` / `"AUTH"`, no `display_id`; commands
  `/gsd-execute-phase PRODUCT-BOUNDARY`, `/gsd-discuss-phase AUTH`; the unmarked `CCM-AUTH-login`
  is owned by `AUTH` through the heading index.
- custom `init.phase-op`: `PRODUCT-BOUNDARY`, `product-boundary` (case alias) and
  `CCM-PRODUCT-BOUNDARY` (code-prefixed) all resolve to the marked dir, `phase_number:
  "PRODUCT-BOUNDARY"`.

#### Identity model

- **D-01:** Keep `PhaseNum` as the numeric identity and its behavior unchanged; add a
  context-aware identity layer next to it instead of replacing it. A phase's stored identity stays
  a `String` (as `RoadmapPhase.number` and every `phase_key` map already are). A new per-snapshot
  identity context on `ProjectState` (mirroring upstream `PhaseDirectoryContext`) carries the
  convention, the naming mode, `project_code`, the ROADMAP's declared id order and the `.phase-id`
  marker map; equality, ordering, directory ownership and command spelling consult it. The exact
  type shape (an enum `PhaseId { Numeric, Custom, Bracket }`, a comparator over strings, or both)
  is the planner's choice, provided every `Option<PhaseNum>` identity source (STATE.md
  `current_phase`, disk frontier, handoff phase, milestone.lock claim, agent/fixer votes,
  `active_phase_number()`) can carry a custom or bracket id. — **Reversibility:** costly — touches
  ~120 `phase_key`/`same_phase` call sites across ~30 files.
- **D-02:** Two orthogonal axes, as upstream: `phase_id_convention` gains a `Bracket` variant
  (exact-case `"bracket"`, as today's `milestone-prefixed` test); `phase_naming` is a second axis,
  custom when its value lower-cases to `"custom"`. `project_code` is read alongside. All three come
  from the project (or workstream, with today's root fallback) `config.json` only, never global
  defaults — extend the existing raw read at `state_reader/mod.rs` (`phase_id_convention`) rather
  than `GsdConfig`. **Bracket wins:** under `bracket`, every custom path is skipped
  (`phase-id.cts:2045/2052/2061/2074/2173`). The test `an_unreadable_or_other_convention_config_is_legacy`
  flips for `"bracket"` and is updated, not deleted.
- **D-03:** Bracket identity string (what `RoadmapPhase.number` and the map keys hold) is the
  **canonical qualified key** `CODE.MM-PP[.SS]` (code upper-cased, canonical widths), e.g.
  `GSD.02-05`. Reason: bare `05` repeats across milestones and would be merged by
  `merge_duplicate_phases`/`phase_key`; the qualified key is unique, path-safe (`[A-Za-z0-9._-]`),
  matches the directory prefix, and the oracle accepts it as a phase-op query. Equality folds case
  and padding the way upstream `bracketQualifiedKey` does (`GSD.02-05` ≡ `gsd.2-5`). Non-canonical
  widths (`[GSD.2] 5:`, `GSD.2-05-x`) are malformed and not bracket ids (upstream
  `BRACKET_CANONICAL_NUMERIC_SOURCE`); a legacy `### Phase 05:` heading still reads under bracket
  (the migration window), as upstream.
- **D-04:** Custom identity string is the id as declared by the ROADMAP heading (or the marker
  when the ROADMAP does not declare it), verbatim. Equality = upstream `recordedPhaseKey` fold
  (legacy-shaped ids normalize per segment, then lower-case; custom-shaped ids lower-case).
  Legacy-shaped ids in a custom project (`Phase 2`) stay numeric (`isCustomPhaseId` /
  `LEGACY_PHASE_ID_RE`). A leading `${project_code}-` on a query is stripped as upstream does.
- **D-05:** Ordering follows upstream `comparePhaseNum`: numeric/decimal/M-NN unchanged; custom
  (when the project declares any custom-shaped id or has any marker) = declared position
  (ROADMAP heading order, then marker-only ids), declared before undeclared; bracket = (milestone,
  phase, subphase) numerically, sentinel milestones excluded. "Highest phase" uses
  (`active_phase_number` = max(STATE, frontier), handoff staleness `PhaseBehind`, wave/fixer vote
  tie-break, worktree ordering) use this comparator.
- **D-06:** Sentinels: bracket milestones `00` (backlog) and `999` (icebox) are excluded wherever
  `999.x` / `0` are excluded today (`isSentinelPhaseId`, folded case). Custom sentinel ids
  (leading int 0/999) follow the numeric rule they already match.

#### Readers (ROADMAP, STATE, disk)

- **D-07:** ROADMAP: port upstream's heading and checklist grammar for both forms —
  custom token `[^ \t:\n]+` after `Phase` (headings declare ids; checklist bullets only carry
  status, as upstream), and the bracket intros `[ID] PP:`, `[ID] Phase PP:`, `Phase [ID] PP:`,
  the `###`/`####` `[ID] PP - Name` dash form (declaration only), bracket checklist bullets
  (incl. numbered-list and checkbox-less forms) and the bracket milestone heading
  (`## [GSD.02] Foundation`, a bracket followed by a name) as a milestone boundary. Regex caches
  sized to the old two-variant enum (`[OnceLock<Regex>; 2]`) widen with it. Goals, sections,
  plan-row counts, `**Depends on**` and milestone scope all key by the new identity. Dependencies
  follow upstream's dependency grammar per mode (the researcher measures what upstream accepts for
  `Depends on: Phase PRODUCT-BOUNDARY` and under bracket).
- **D-08:** Milestones: bracket `MM` is the milestone major (`getMilestoneFromPhaseId` → `vN.0`);
  a section is found by its `vX.Y` heading (a leading `[CODE.MM]` is already filler) or, failing
  that, by `## [CODE.MM] Name` matching STATE's milestone major; scope ends at a different
  bracket id. Custom projects use the legacy milestone headings with the custom token in the
  heading scope.
- **D-09:** STATE.md: a custom `current_phase` is resolved as upstream `parsePhaseFromProse` does
  in custom mode (listed or recorded id, else the numeric rule); a bracket `current_phase` stays
  bare upstream (`05`) and is resolved against STATE's `milestone:` major to the qualified key
  (`GSD.02-05`). Prose labels rewritten by the bracket migration (`Stopped at: [GSD.01] 01: …`)
  are display text; any gsdmm prose parser that extracts a phase id (`extract_phase_id`, handoff,
  router `phase_identity`) learns the `[CODE.MM] PP` form.
- **D-10:** Directories: read `.phase-id` markers exactly as upstream `phaseDirectoryOptions`
  (only in custom mode; `phases/` plus archive roots; `lstat` regular file, no symlink follow,
  ≤ 1 KiB, UTF-8, trimmed, empty ignored, path-unsafe ids rejected → dir counts as unmarked), all
  through the existing bounded file-read helpers. Ownership = marker id, else the longest declared
  id that prefixes the name after an optional `CODE-` strip (`customDirectoryOwner`). Bracket dirs
  match `BRACKET_DIR_TOKEN_RE` and compare on the qualified key; a bare query never matches another
  milestone's `GSD.01-05-*`. Plan/summary pairing (`plan_index`) learns custom stems
  (`PRODUCT-BOUNDARY-01-PLAN.md`, also `normalizePhaseName(id)` stems) and the unqualified
  (`05-01-PLAN.md`) and qualified (`GSD.02-05-01-…`) bracket stems.
- **D-11:** Phase-scoped report check: port upstream's bracket branch of `isPhaseArtifact`
  verbatim (qualified file key vs dir key incl. `dirKey.` sub-phase prefix; else unqualified
  compare on `PP[.SS]`) into `upstream_is_phase_artifact`, with the convention threaded where
  upstream threads it: the VERIFICATION/UAT resolver (`resolvePhaseArtifactFile` via
  `deps.convention`, and so `has_verification`/`has_uat`) and the CONTEXT/RESEARCH flags
  (`roadmap.cts:176` threads it). The Owner Inbox audit scan stays convention-less, as upstream
  `uat.cts:125-127`, so `owner_audit_conformance` keeps agreeing with `audit-uat`. Custom dirs keep
  upstream's include-everything fail-safe (there is no custom branch upstream). Supersedes the
  bracket half of I-89i-1.

#### Router, driver and commands

- **D-12:** Command spelling is what gsd-core accepts, measured above: custom = the id verbatim;
  bracket = the bare `PP[.SS]` token for a phase in STATE's active milestone (byte-equal to
  `init.manager`'s command, which the conformance test requires) and the qualified `CODE.MM-PP`
  otherwise. The display form `[GSD.02] 05` is never put on a command line (the oracle refuses
  it). A custom id that falls outside the command-safe alphabet is not launched; the surface shows
  the command as text with the reason instead of inventing shell quoting. `next --target-phase`
  accepts the identity string (the qualified key passes `is_plain_path_component`).
- **D-13:** `is_command_token`, owner `RunCommand`, owner move targets, detail hints
  (`/gsd-plan-phase {n}`, verification hints), the queue keyword fallback and the router's
  `command_for` all take their phase spelling from one helper (D-12), so custom and bracket phases
  get run commands and are offered as move targets.
- **D-14:** Router conformance: `tests/driver_router_conformance.rs` gains custom and bracket
  fixtures (at least: custom no-directory, custom planned with marker, custom unmarked dir owned
  by the heading, bracket planned in the active milestone, bracket executed with `gaps_found`
  (VerifyGate, exercises the bracket report scope), and a bracket dir holding another phase's
  report), with `target` set to the oracle's `phase` spelling, all agreeing with the installed
  1.24.0 oracle. `owner_audit_conformance` gets a custom and a bracket tree under
  `tests/fixtures/owner/`.

#### Remaining consumers and output

- **D-15:** Every consumer outside `state_reader` that re-derives identity from a directory name or
  text (owner `dir_token`, driverctl `PHASE_KEY_RE` gap-round counters, worktree `split_dir` /
  worktree plans, archive `parse_phase_dir`, agents/waves/fixers attribution, browser active dir,
  `find_phase_dir` callers that pass `padded()`) goes through one shared identity-aware helper.
  This also fixes the pre-existing milestone-prefixed misreads found in the survey
  (`03-01-alpha` read as phase `3` in five places; `40-REF-FOOTPRINT.md` §8) — the user's standing
  rule is to fix bugs found along the way.
- **D-16:** Agent/fixer attribution (commit scopes `feat(05-01)`, "plan X of phase Y" prose) is
  best effort: a custom scope `(PRODUCT-BOUNDARY-01)` attributes to that phase; an unqualified
  bracket `05-01` resolves against the active milestone; an ambiguous attribution abstains rather
  than guessing.
- **D-17:** TUI shows ids as the project writes them: custom = the id; bracket = the upstream
  display form `[GSD.02] 05` (what `init.manager` `display_id` and STATE's descriptive fields
  show). Labels keep their current layout with the display id substituted (e.g. the header
  `phase {id}`, `P{id}: name`); existing truncation/width rules apply.
- **D-18:** JSON (`status --json`, `next --json`, `inbox --json`): phase id fields carry the
  identity string (custom id; bracket qualified key), so `next.target_phase` stays usable as
  `next --target-phase`; a bracket phase adds an additive `display_id` where a phase id is
  emitted (mirrors `init.manager`). No key is removed or renamed; existing schema pins stay
  unchanged; docs/SCRIPTING.md documents the additive field. A custom project that emitted
  `phase: null` now emits its phase. — **Reversibility:** costly — published scripting contract.

### Claude's Discretion

- The type design behind D-01 and how to stage the work into plans/waves.
- Exact helper names and module placement (a `phase_identity` module beside `phase_num.rs` is the
  natural home).
- Which upstream regexes to port verbatim vs. hand-parse, provided behavior matches the cited
  upstream source and the oracle.
- Test fixture shapes beyond the minimum in D-14.

### Folded Todos

None. `todo.match-phase 40` returned 16 matches (score 0.4-0.9), all keyword-only hits on generic
words ("phases", "quick", "check") about UI, driver hardening and redaction; none concerns phase
identity, so none was folded despite `--auto`'s fold-at-0.4 rule (folding unrelated work would be
scope creep) **[inferred]**.

### Deferred Ideas (OUT OF SCOPE)

- Config-tab validation of `phase_naming` / `phase_id_convention` values (they stay free-form
  String rows, 261103-f5i I-7).
- Offering `roadmap upgrade --convention bracket` as a TUI action (a writer; out of scope).
- Threading the convention into the Owner Inbox audit scan once upstream `uat.cts` does.
</user_constraints>

<phase_requirements>
## Phase Requirements

| ID | Description | Research Support |
|----|-------------|------------------|
| PID-01 | Identity read as gsd-core reads it under its config, with its ordering and equality; numeric/decimal/M-NN unchanged | §Identity layer; two convention tests flip (Contradiction C4); config federation verified (`mod.rs:882-912`) |
| PID-02 | ROADMAP recognizes custom and bracket headings and checklist rows | §ROADMAP grammar: measured accepted/rejected heading shapes (C1 drops two D-07 forms); measured dependency grammar per mode |
| PID-03 | Disk reader recognizes `.phase-id`, custom dirs, bracket dirs and their files; bracket report-scope branch | §Directories and §Report scoping (C2: CONTEXT/RESEARCH stay convention-less in the router's reading); measured marker semantics |
| PID-04 | STATE, frontier, workstreams, archives, owner/inbox, agents resolve the ids | §Consumers; measured audit-uat membership under bracket and custom (C3) |
| PID-05 | Router and every launched command carry the spelling gsd-core accepts; conformance agrees on custom and bracket fixtures | §Command spelling (measured); §Conformance fixtures (target-spelling problem, P2) |
| PID-06 | TUI and JSON show ids as written; additive JSON only | §Output; `display_id` note (Q2) |
</phase_requirements>

## Project Constraints (from CLAUDE.md)

- **GSD files are read-only.** gsdmm reads `.planning/**` and `$GSD_HOME` and never writes them; no `.phase-id` is ever written, no `roadmap upgrade` is run. [VERIFIED: CLAUDE.md "Constraints"]
- **State reading must not require running Claude/GSD.** The oracle is a test-only dependency; `tests/driver_router_table.rs` source-scans `src/` and the verb `init.manager` must stay absent from `src/` (`ORACLE_VERB` at `tests/driver_router_table.rs:591`). Do not name the oracle verbs in `src/` comments. [VERIFIED: tests/driver_router_table.rs:591]
- **Portability:** cross-target `cargo check`/`clippy -D warnings` runs for `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-gnu` (release.yml:70-103). Any `#[cfg(unix)]` helper used by new code needs a `cfg(not(unix))` path, and code reachable only on unix must not become dead on Windows. [VERIFIED: .github/workflows/release.yml:70-103]
- **Gates:** `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` (incl. `tests/driver_router_conformance.rs` against the installed 1.24.0 oracle, which fails when absent unless `GSD_META_MANAGER_ALLOW_MISSING_ORACLE`). [VERIFIED: orchestrator brief; tests/driver_router_conformance.rs:647-676]
- **No release / tag / Cargo.toml bump** in this phase. [VERIFIED: 40-CONTEXT.md domain]
- **MSRV 1.89** (`Cargo.toml:18 rust-version = "1.89"`); no newer std APIs. [VERIFIED: Cargo.toml:18]
- Upstream ports carry `file:line` cites at the tag and an inferred-decision id in docs; readers abstain rather than guess. [CITED: 40-CONTEXT.md code_context]
- Global user rules: US spelling; conventional commits, path-scoped; fix bugs found along the way.

## Summary

The two REF digests already establish the grammar; this research measured the remaining questions
against the installed gsd-core 1.24.0 oracle on throwaway trees, and found that three CONTEXT
decisions, if implemented literally, would make gsdmm disagree with the oracle the conformance
tests compare against. All three are narrow and have a clear oracle-backed fix (see
**Open Questions / Contradictions**): (C1) upstream readers do **not** treat `Phase [ID] PP:` or the
`[ID] PP - Name` dash form as phases (those live only in writer-side allocation scans), (C2)
`init.manager` scopes CONTEXT/RESEARCH **without** the convention, so a foreign `03-CONTEXT.md` in
`GSD.02-05-x` still makes the phase `discussed`, and (C3) `audit-uat`'s directory membership under
bracket is pass-all (every bracket dir, every milestone, even malformed and icebox ones), which
gsdmm's roadmap-driven `current_phase_dirs` will not reproduce without a dedicated rule.

Dependency grammar (D-07's open item) is now measured: **custom mode has no custom dependency
grammar** — `Depends on: Phase PRODUCT-BOUNDARY` yields `dep_phases: []` and `deps_satisfied: true`;
only numeric tokens after `Phase` count. Bracket mode accepts four spellings (`[GSD.02] 01`,
`GSD.02-05`, `[GSD.02] Phase 01, 05`, a value that is only a bare `05`) plus legacy `Phase 01`;
qualified ones carry milestone identity and resolve against completed active-milestone rows plus
checked bracket checklist rows anywhere in the ROADMAP; bare ones resolve against the active
milestone. Command/file spelling: bracket executors work in **unqualified** `05` (`padded_phase:
"05"`, `05-01-PLAN.md`, `feat(05-01)`, `docs(05)`); custom ones in the id (`PRODUCT-BOUNDARY-01-PLAN.md`,
`feat(PRODUCT-BOUNDARY-01)`), **except** custom ids that `normalizePhaseName` code-strips:
`SETUP-2` has `padded_phase: "02"`, so its plans are `02-01-PLAN.md` and collide in shape with
numeric phase 2.

**Primary recommendation:** Build a `state_reader::phase_identity` module (context struct + identity
enum over strings + comparator + dir-owner + command-spelling helper) first, thread it through
`ProjectState`, then port readers against the measured fixtures below; resolve C1-C3 in favor of
the oracle (it is what the conformance suites assert), and give the conformance harness a way to
look up a bracket phase by the oracle's bare spelling (P2).

## Architectural Responsibility Map

gsdmm is a single-binary Rust TUI/CLI; "tiers" here are its internal layers.

| Capability | Primary Tier | Secondary Tier | Rationale |
|------------|-------------|----------------|-----------|
| Read `phase_naming` / `phase_id_convention` / `project_code` | state_reader (`mod.rs` raw config read) | — | One per-snapshot resolution, workstream federation already there (D-02) |
| Identity context (convention, naming, code, declared order, marker map) | state_reader (`phase_identity`, stored on `ProjectState`) | all consumers read it | Mirrors upstream `PhaseDirectoryContext`; consumers must not re-resolve |
| ROADMAP headings/checklists/deps/milestones | state_reader (`roadmap_md.rs`) | — | Grammar owner for gsdmm |
| Phase dirs, `.phase-id`, file scoping, plan pairing | state_reader (`disk_status.rs`) | owner_items (audit scan) | Only place that touches phase dirs on disk |
| Routing decision + command spelling | driver (`router.rs`) | next_cli, owner_items, detail hints, queue fallback | One spelling helper (D-12/D-13) |
| Attribution from commits/prose | agents (waves, fixers, worktrees) | driverctl counters | Best effort, abstain on ambiguity (D-16) |
| Display | ui (detail, roadmap_graph, app header) | status/inbox JSON (`display_id`) | Display form never used as an identity or command |

## Standard Stack

No new crates. Everything needed is already a dependency.

| Library | Version | Purpose | Why |
|---------|---------|---------|-----|
| `regex` | existing (Cargo.lock) | heading/checklist/dep grammar, linear-time | already the grammar engine in `roadmap_md.rs` [VERIFIED: src/state_reader/roadmap_md.rs:80-90] |
| `serde_json` | existing | raw `config.json` read | `phase_id_convention()` already uses `serde_json::Value` [VERIFIED: src/state_reader/mod.rs:882-891] |
| `rustix` (unix) | existing | `O_NONBLOCK`/`O_NOFOLLOW` open for untrusted files | `read_text_file`, `read_bounded` [VERIFIED: src/state_reader/disk_status.rs:440-464; src/state_reader/config_write.rs:148-153] |
| `tempfile` (dev) | existing | fixture trees in tests | used by conformance tests [VERIFIED: tests/owner_audit_conformance.rs:39] |

**Installation:** none.

## Package Legitimacy Audit

No external packages are installed by this phase; the gate does not apply.

| Package | Registry | Age | Downloads | Source Repo | Verdict | Disposition |
|---------|----------|-----|-----------|-------------|---------|-------------|
| (none) | — | — | — | — | — | — |

**Packages removed due to [SLOP] verdict:** none
**Packages flagged as suspicious [SUS]:** none

## Measurements (oracle = installed gsd-core 1.24.0)

Oracle: `~/.claude/gsd-core/bin/gsd-tools.cjs`, `VERSION` = `1.24.0`; tag `v1.24.0` = `9302bb79`.
All runs: `cd <fixture> && GSD_RUNTIME=claude node ~/.claude/gsd-core/bin/gsd-tools.cjs query <verb> [args]`
(the same pin the conformance test uses, `tests/driver_router_conformance.rs:172-178`). Fixture
builders: `/tmp/claude-1000/-home-blk-projects-rust-gsd-meta-manager/165e5361-aa0f-482d-8f70-bf25a7609170/scratchpad/tools/mk.py`
and `.../tools/mk2.py` (scratch, may be cleared; shapes are reproduced below).

### M1. `**Depends on**` grammar — custom mode [VERIFIED: oracle init.manager, fixture `custom1`]

Config `{"phase_naming":"custom","project_code":"CCM"}`. Observed rows:

| Phase | `**Depends on**:` value | `dep_phases` | `deps_satisfied` |
|---|---|---|---|
| `AUTH` | `Phase PRODUCT-BOUNDARY` (complete) | `[]` | `true` |
| `BILLING` | `Phase AUTH, Phase 2` | `["2"]` | `false` (2 not complete) |
| `REPORTS` | `Phase 2` | `["2"]` | `false` |

Source: in non-bracket mode `init.manager` uses `legacyManagerDependencyTokens`, i.e.
`\bphases?\s+(<numeric token list>)` with token `\d+[A-Z]?(?:\.\d+)*` (case-insensitive)
[VERIFIED: v1.24.0 src/init.cts:3406-3418, src/phase-id.cts:77, :93-95]. **There is no custom
dependency grammar**: custom ids in Depends-on are inert upstream; a value with no numeric token
means "no dependencies" (`deps_satisfied: true`).

gsdmm today: `parse_depends_on` uses `PHASE_ID` = `(?:[A-Za-z]{1,4}-)?[0-9][0-9.]*[A-Za-z]?(?:\.[0-9]+)*`
[VERIFIED: src/state_reader/roadmap_md.rs:58], so it already ignores `Phase PRODUCT-BOUNDARY` and
`Phase AUTH`, but reads `Phase AUTH-2` / `Phase CCM-2` as a dependency — the documented, fail-closed
"divergence B" (`depends_on_keeps_project_code_prefixed_refs_unlike_gsd_1_15`, roadmap_md.rs:2462-2472,
asserting `vec!["8", "13", "M-2", "5", "6"]`). **Recommendation:** in custom mode keep the existing
legacy grammar unchanged (byte-identical, matches upstream for every id that is not ≤4-letter-code+digit).
Resolve a kept `AUTH-2` dep through the identity layer, so it can match a custom phase `AUTH-2`.

### M2. `**Depends on**` grammar — bracket mode [VERIFIED: oracle init.manager, fixture `bracket1`]

Config `{"phase_id_convention":"bracket","project_code":"GSD"}`, STATE `milestone: v2.0`,
`[GSD.02] 01` complete, `[GSD.01] 05` has only a plan:

| Phase | `**Depends on**:` value | `dep_phases` | `deps_satisfied` |
|---|---|---|---|
| 05 | `[GSD.02] 01` | `["[GSD.02] 01"]` | `true` |
| 06 | `GSD.02-05` | `["[GSD.02] 05"]` | `false` |
| 07 | `Phase 01` | `["01"]` | `true` |
| 08 | `05` (whole value) | `["05"]` | `false` |
| 09 | `[GSD.01] 05` | `["[GSD.01] 05"]` | `false` |
| 10 | `[GSD.02] Phase 01, 05` | `["[GSD.02] 01", "[GSD.02] 05"]` | `false` |
| 11 | `[GSD.02] 01, [GSD.02] 06` | `["[GSD.02] 01", "[GSD.02] 06"]` | `false` |

Recommended actions: `05 execute /gsd-execute-phase 05`, `07 discuss /gsd-discuss-phase 07`.

Rules [VERIFIED: v1.24.0 src/phase-id.cts:717-866 `tokenizePhaseDependencyReferences` /
`extractPhaseDependencyTokens`; src/init.cts:3300-3468]:
1. Leading `Nothing`/`None` → no deps (shared `isNegatedDependencyLead`, `:855-860`).
2. Token kinds: `legacy` (`Phase NN`, list continuation), `qualified` (`[CODE.MM] NN` /
   `[CODE.MM] Phase NN` followed by a token list; every list member is qualified with that
   bracket), `identity` (a whitespace chunk that `parsePhaseId` accepts as canonical
   `CODE.MM-PP[.SS]`, plan-less; edge punctuation `` `*_([{ `` / `` `*_])}.:,; `` stripped), `bare`
   (the whole trimmed value is one numeric token). Sorted by position, de-duplicated case-insensitively.
3. Qualified/identity tokens are rendered in display form (`[GSD.02] 05`) and resolved by
   `bracketIdentityKey` → satisfied iff in `completedBracketIdentities` = {active-milestone rows
   with `phase_complete`} ∪ {**checked** bracket checklist rows anywhere in the raw ROADMAP, except
   a checked row for an active row whose identity matches but is not complete} (`init.cts:3300-3340`).
4. Legacy/bare tokens resolve by `normalizePhaseNumber` against the **active milestone's** rows
   only; in bracket mode the greedy checked-row fallback is skipped (`init.cts:3324-3340`).
5. Self-references (own identity / own number) are dropped.

**Recommendation for gsdmm:** in bracket mode, `parse_depends_on` emits identity strings: qualified
tokens → canonical key (`GSD.02-05`); legacy and bare tokens → the declaring phase's own `CODE.MM`
plus the token (identical to upstream for every row `init.manager` emits, since those are all in
the active milestone). Non-bracket modes keep today's function unchanged.

### M3. Commit-scope and plan-file spelling [VERIFIED: oracle init.phase-op / init.execute-phase / init.plan-phase; CITED: v1.24.0 workflows]

| Fixture query | `phase_number` | `padded_phase` | `plans` / dir |
|---|---|---|---|
| custom `PRODUCT-BOUNDARY` | `PRODUCT-BOUNDARY` | `PRODUCT-BOUNDARY` | `["PRODUCT-BOUNDARY-01-PLAN.md"]`, `CCM-PRODUCT-BOUNDARY-product-boundary` |
| custom `product-boundary` / `CCM-PRODUCT-BOUNDARY` | `PRODUCT-BOUNDARY` | `PRODUCT-BOUNDARY` | same dir |
| custom `AUTH` (unmarked dir) | `AUTH` | `AUTH` | `["AUTH-01-PLAN.md"]`, `CCM-AUTH-login` |
| custom `SETUP-2` (unmarked `CCM-SETUP-2-two`) | `SETUP-2` | **`02`** | — |
| custom `2` (numeric in custom mode) | `2` | `02` | no dir |
| custom `BILLING` (no dir) | `BILLING` | `BILLING` | `phase_found: true`, `phase_dir: null` |
| bracket `05` / `5` / `GSD.02-05` / `gsd.02-05` | `05` | `05` | `["05-01-PLAN.md"]`, `GSD.02-05-real-work` |
| bracket `GSD.01-05` | `05` | `05` | `["05-01-PLAN.md"]`, `GSD.01-05-old` |
| bracket `05.03` / `GSD.02-05.03` | `05.03` | `05.03` | `["05.03-01-PLAN.md"]`, `GSD.02-05.03-sub` |
| bracket `GSD.2-5` (non-canonical) | — | — | `phase_found: false` |
| bracket `[GSD.02] 05` (display) | — | — | `phase_found: false` |
| bracket `07` / `GSD.02-07` (declared, **no dir**) | — | — | `phase_found: false` (init.phase-op and init.plan-phase) |

Workflow spellings at the tag:
- Planner writes `{phase_dir}/{padded_phase}-{NN}-PLAN.md` [CITED: v1.24.0 agents/gsd-planner.md:812, :828-845].
- Executor commits `{type}({phase}-{plan}): …` and `docs({phase}-{plan}): complete … plan`, SUMMARY `{phase}-{plan}-SUMMARY.md` [CITED: v1.24.0 agents/gsd-executor.md:547, :565, :646, :832]; `{phase}` is filled by the model from the plan/padded phase, so in practice `feat(05-01)` (bracket) and `feat(PRODUCT-BOUNDARY-01)` (custom) [ASSUMED: model-filled placeholder].
- plan-phase commits `docs(${PADDED_PHASE}): create phase plan` [CITED: v1.24.0 gsd-core/workflows/plan-phase.md:1455]; execute-phase commits `docs(phase-${PHASE_NUMBER}): …` [CITED: v1.24.0 gsd-core/workflows/execute-phase.md:969, :1336, :1393].

Consequences for gsdmm attribution (D-16) and plan pairing (D-10):
- Bracket scopes and plan stems are **always unqualified**, even for a phase outside the active
  milestone (`init.execute-phase GSD.01-05` → `padded_phase: "05"`). An unqualified `05-01` can only
  be attributed through the active milestone; for a non-active milestone it is ambiguous → abstain.
- Custom ids that `normalizePhaseName` code-strips (`^[A-Z][A-Z0-9_]*-(?=\d)`, e.g. `SETUP-2`,
  `AUTH-101`, `A-2`) get a **numeric** `padded_phase`; their plans are `02-01-PLAN.md` and their
  commit scopes `feat(02-01)`, indistinguishable from numeric phase 2. `plan_index` inside such a dir
  must accept both `SETUP-2-01` and `02-01` stems; attribution of `feat(02-01)` in a project that has
  both `SETUP-2` and `2` is ambiguous → abstain.

### M4. Heading grammar the readers actually accept [VERIFIED: oracle init.manager, roadmap.analyze, roadmap.get-phase, fixture `bracket_variants`]

Bracket project, `## v2.0 Foundation`:

| Heading | init.manager row | `display_id` |
|---|---|---|
| `### [GSD.02] Phase 01: Word form` | `01` | `[GSD.02] 01` |
| `### Phase [GSD.02] 02: Word first` | **absent** (also absent from `roadmap.analyze`, `roadmap.get-phase 02` → `found: false`) | — |
| `### [gsd.02] 03: Lower` | `03` | **none** (strict `parsePhaseId` is case-sensitive) |
| `### [GSD.2] 04: Unpadded` | **absent** | — |
| `### Phase 09: Legacy in window` | `09` | none |
| `### [GSD.02] 06 - Dash form` | **absent** | — |

From `bracket1`/`bracket_nameonly`: `### [GSD.02] 05: Real work` → `05`, `[GSD.02] 05`;
`### [GSD.02] 05.03: Sub` → `05.03`, `[GSD.02] 05.03`; `## [GSD.02] Foundation` with STATE
`milestone: v2.0` scopes correctly. The word-first and dash forms come only from
`buildPhaseDeclarationScans`, whose sole consumers are the writer's number allocation
(`roadmapDeclaredPhaseNums`, `addBracketRoadmapPhaseNumbers`) [VERIFIED: v1.24.0 src/phase.cts:1491-1505, :1820-1840].
See Contradiction C1.

Custom project (`custom1`, `custom_*`): `### Phase <token>:` with `phase_naming` folded
(`"Custom"` works); without custom mode the same ROADMAP yields `phases: []`
(fixture `sequential_custom_heading`), i.e. gsdmm's current skip is the correct non-custom behavior.

### M5. Directory ownership and markers [VERIFIED: oracle init.manager, fixtures `custom_marker`, `custom_marked_disambig`, `custom_unmarked_longest`, `custom_nocode_dir`, `custom_numeric_only`]

- `weird-dir-name/.phase-id` = `AUTH\n` → phase `AUTH` is `no_directory`. **A marker never claims a
  directory whose name does not start with `[CODE-]AUTH-`** (`customDirectoryOwner` returns null
  when no body starts with the id prefix, v1.24.0 src/phase-id.cts:1906-1929).
- Declared `AUTH` and `AUTH-2`; dir `CCM-AUTH-2-login` **with** marker `AUTH` → owned by `AUTH`
  (planned), `AUTH-2` is `no_directory`. **Without** a marker → owned by `AUTH-2` (longest declared
  prefix), `AUTH` is `no_directory`. This disambiguation is the marker's actual job.
- Dir without code prefix (`AUTH-login`, config without `project_code`) → owned by `AUTH`.
- Custom mode with only numeric ids → identical to sequential (`number: "1"`, `/gsd-execute-phase 1`).
- Bracket: a bare query never reaches another milestone's dir (`05` → `GSD.02-05-real-work` while
  `GSD.01-05-old` exists); qualified queries reach any milestone.

### M6. Report scoping in the router's reading [VERIFIED: oracle init.manager, fixtures `bracket_gaps`, `bracket_foreign`, `bracket_foreign_ctx`]

| Fixture (dir `GSD.02-05-real-work`) | Files | Oracle |
|---|---|---|
| `bracket_gaps` | `05-01-PLAN`, `05-01-SUMMARY`, `05-VERIFICATION` (gaps_found), `03-VERIFICATION` (passed) | `executed`, `gaps_found`, action `verify`, command `/gsd-plan-phase 05 --gaps` |
| `bracket_foreign` | `05-01-PLAN`, `05-01-SUMMARY`, `03-VERIFICATION` (passed) | `executed`, `verification_status: missing`, command `/gsd-execute-phase 05` |
| `bracket_foreign_ctx` | `03-CONTEXT.md` only | **`discussed`, `has_context: true`**, action `plan`, `/gsd-plan-phase 05` |

So VERIFICATION is scoped **with** the bracket branch (the foreign passed report is excluded;
`locatePhaseReport` threads the convention, v1.24.0 src/verification.cts:1399-1418; `isPhaseComplete`
gets `convention`, src/init.cts:394), while CONTEXT/RESEARCH are scoped **without** it
(`scopeToPhase(phaseFiles, dirMatch)`, src/init.cts:3188), and a convention-less scope of a bracket
dir includes every file. See Contradiction C2.

Custom `custom_gaps` (`CCM-AUTH-login`, `AUTH-VERIFICATION.md` gaps_found) → `/gsd-plan-phase AUTH --gaps`.

### M7. `audit-uat` membership (owner audit conformance) [VERIFIED: oracle audit-uat, fixtures `bracket_uat`, `bracket_uat2`, `bracket_uat3`, `custom_uat`, `custom_uat2`]

- Bracket `GSD.02-05-real-work` with `05-UAT.md` and `03-UAT.md` → **both** reported
  (convention-less scoping, as D-11 says), `phase: "GSD.02-05-real-work"` (whole dir name).
- Bracket tree with `GSD.01-05-old/05-UAT.md`, `GSD.02-05-real-work/05-UAT.md`,
  `GSD.2-07-bad/07-UAT.md` (malformed), `GSD.999-01-ice/01-UAT.md` (icebox) → **all four** reported
  as `current_milestone`. Cause: `cmdAuditUat` calls `listMilestonePhaseDirs(phasesDir, { cwd })`,
  whose default `phaseIdConvention = null` makes `getMilestonePhaseFilter` scan headings
  convention-less; bracket headings are invisible, the id set is empty → **pass-all**
  [VERIFIED: v1.24.0 src/phase-locator.cts:757-795; src/roadmap-parser.cts:2874-2960].
- Same tree plus a legacy `### Phase 12: Legacy` heading and dir `12-legacy` → **only**
  `12-legacy/12-UAT.md` is reported; every bracket dir drops out.
- Custom: `CCM-AUTH-login/{AUTH,BILLING}-UAT.md` both reported (`phase: "CCM-AUTH-login"`), an
  undeclared `CCM-ZETA-x/ZETA-UAT.md` is **not** (custom membership via `customKeys`, roadmap-parser.cts:3034-3041).
- `owner_audit_conformance` compares only `(file_path, test, result, category)` tuples
  [VERIFIED: tests/owner_audit_conformance.rs:185-228], so `AuditFile.phase` may change freely; the
  **set of scanned dirs** may not. See Contradiction C3.

## Architecture Patterns

### System Architecture Diagram

```
config.json (project, else root for a workstream)
  phase_id_convention ─┐  phase_naming ─┐  project_code ─┐
                       v                 v                 v
              [identity context: convention, naming(custom?), code]
                       │
ROADMAP.md ──> [heading/checklist scan per mode] ──> declared ids (order) ──┐
                       │                                                    │
phases/*/ (+ archive roots) ──> [.phase-id markers, custom mode only] ──────┤
                                                                            v
                                     ProjectState.identity  (context + declared order + marker map)
                                                                            │
   ┌───────────────────────┬──────────────────────┬────────────────────────┼─────────────────────┐
   v                       v                      v                        v                     v
RoadmapPhase.number   dir owner per phase   STATE current_phase      comparator / equality   command spelling
(custom id | GSD.02-05) (marker > longest     (custom: listed id;     (declared order /       (custom id; bracket
                        prefix; bracket key)   bracket: bare→MM key)  (MM,PP,SS) / PhaseNum)  bare if active MM)
   │                       │                      │                        │                     │
   v                       v                      v                        v                     v
disk inference (scoped reports: VERIF/UAT with convention, CONTEXT/RESEARCH without) ──> router.decide ──> Run{command}
                                                                                     ──> TUI / status/next/inbox JSON (+display_id)
                                                                                     ──> owner scan, agents, archive, driverctl
```

### Recommended module layout

```
src/state_reader/
├── phase_num.rs         # unchanged PhaseNum; PhaseIdConvention gains Bracket
├── phase_identity.rs    # NEW: IdentityContext, PhaseId enum/comparator, bracket key, custom fold,
│                        #      dir owner, marker reader, command spelling, display form
├── mod.rs               # config read extended; ProjectState.identity; active phase as identity
├── roadmap_md.rs        # per-mode token/regex selection; bracket intro; deps per mode
├── disk_status.rs       # dir matching via identity; bracket isPhaseArtifact branch; plan_index stems
└── owner_items/scan.rs  # dir_token via identity helper; audit membership rule (C3)
```

### Pattern 1: Identity context resolved once, carried on the snapshot
**What:** Extend `phase_id_convention(planning_dir)` (`mod.rs:882-912`, own value else
`../../config.json` when the parent is `workstreams`) into one read returning convention, naming
and project code. Store on `ProjectState` next to `phase_id_convention` (`mod.rs:290`).
**Verified shape today:**
```rust
// src/state_reader/phase_num.rs:38-56 (read this session)
pub enum PhaseIdConvention {
    #[default]
    Legacy,
    MilestonePrefixed,
}
impl PhaseIdConvention {
    pub fn from_config_value(value: Option<&str>) -> Self {
        match value {
            Some("milestone-prefixed") => Self::MilestonePrefixed,
            _ => Self::Legacy,
        }
    }
}
```
Add `Some("bracket") => Self::Bracket` (exact case). `phase_naming`: string value,
`to_ascii_lowercase() == "custom"` (upstream folds with `toLowerCase`, v1.24.0 src/phase-id.cts:1773-1775);
under `Bracket` the naming axis is ignored. `project_code`: string, kept verbatim, `None` when not a
string.

### Pattern 2: Regex caches keyed by scan mode, not by enum arity
`per_convention(slots: &'static [OnceLock<Regex>; 2], …)` matches two variants
[VERIFIED: src/state_reader/roadmap_md.rs:80-90]; eight `[OnceLock<Regex>; 2]` statics exist
(roadmap_md.rs:81, 116, 387, 407, 422, 641, 878, 992). Introduce a `ScanMode` with
`Legacy | MilestonePrefixed | Bracket | Custom` (custom + M-NN is not a real combination upstream:
the custom token `[^ \t:\n]+` replaces the numeric token regardless; bracket wins over custom) and
size the arrays to it, so legacy/M-NN compile byte-identical pattern strings.

### Pattern 3: Bracket heading = intro + numeric token, colon required
```
// Port of v1.24.0 buildPhaseHeadingScanRegex with the bracket intro (phase-id.cts:359-363, :475-484)
^ {0,3}#{2,4}\s*(?:\[([A-Z][A-Z0-9_]*\.(?:[1-9]\d{2,}|\d{2}))\][ \t]*(?:Phase\s+|(?=\d))|Phase\s+)(\d+[A-Z]?(?:\.\d+)*)(?:\s*\([^)\n]{0,200}\))?:\s*([^\n]+)
flags: case-insensitive, multi-line
```
Group 1 = bracket id (fold to upper), absent for a legacy `Phase NN:` heading in the migration window.
Identity = `CODE.MM-PP[.SS]` only when the phase token is canonical width
(`(?:[1-9]\d{2,}|\d{2})`, one optional `.SS`); a legacy-matched heading keeps a numeric id. The
regex crate supports everything here except lookahead `(?=\d)`: express it as
`\][ \t]*(?:Phase\s+)?` followed by the digit-led token (equivalent, since the token must start with
a digit). [ASSUMED: equivalence of the rewrite; verify with the M4 table as a unit test]

### Pattern 4: Custom heading = `Phase` + `[^ \t:\n]+`, colon required
`^ {0,3}#{2,4}[ \t]+Phase[ \t]+([^ \t:\n]+)(?:[ \t]+\([^)\n]*\))?[ \t]*:` (from
`customIdentityIndex`, v1.24.0 src/phase-id.cts:1798-1801). Keep gsdmm's dash-form acceptance for
legacy/M-NN only; upstream custom headings require the colon.

### Anti-Patterns to Avoid
- **Putting the display form `[GSD.02] 05` into a map key, command or `next --target-phase`:** the oracle refuses it (`phase_found: false`) and it fails `is_plain_path_component`.
- **Keying bracket phases by bare `05`:** `merge_duplicate_phases`/`phase_key` would merge `GSD.01-05` and `GSD.02-05` (D-03).
- **Reading markers outside custom mode or under bracket:** upstream reads them only when `phaseNaming === 'custom'` and bracket skips every custom path.
- **Treating a marker as a rename:** a marker only selects among ids that already prefix the dir name (M5).
- **Re-resolving config in consumers:** `disk_status::find_phase_dir` re-resolves the convention today (footprint §4.4); the new context must be passed, not re-read, or custom/bracket lookups from agents/browser/detail will disagree with the snapshot.

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| Reading untrusted `.phase-id` | a fresh `File::open` + `read_to_string` | `std::fs::symlink_metadata` (lstat: regular file, `len() <= 1024`) then `disk_status::read_text_file` (`O_NONBLOCK`, regular-file check, size cap; has a `cfg(not(unix))` path) [VERIFIED: src/state_reader/disk_status.rs:440-464] | FIFO hang, symlink follow, unbounded allocation; `config_write::read_bounded` is `#[cfg(unix)]` only [VERIFIED: src/state_reader/config_write.rs:148-153] and would break the Windows cross-check |
| Command-token safety for custom ids | new shell-quoting | the identity alphabet `[A-Za-z0-9._-]` (`text::is_identity_char`, src/text.rs:201-250) plus "not flag-shaped" as owner `rules.rs:99` already does | CWE-88 argv injection; D-12 forbids inventing quoting |
| `next --target-phase` validation | a new check | `journal::is_plain_path_component` (src/journal/mod.rs:164) — qualified keys pass, display form fails | one existing gate |
| Report pick | a second resolver | extend `select_phase_report` (disk_status.rs:903-932) with the convention-aware token (`extractPhaseToken(baseName,'bracket')` → `05`) and the bracket `upstream_is_phase_artifact` branch | conformance with `locatePhaseReport` |
| Oracle trees in tests | Rust-struct fixtures | files on disk, as `milestone_prefixed_tree` does (tests/driver_router_conformance.rs:336-368) | the conformance claim is "two independent readers agree about one tree" |

## Common Pitfalls

### P1: Two tests pin `"bracket"` → Legacy, not one
`phase_num.rs` `milestone_prefixed_convention_is_read_from_the_exact_config_value` lists
`Some("bracket")` among the Legacy values (phase_num.rs:274-293), and `mod.rs`
`an_unreadable_or_other_convention_config_is_legacy` lists `"{\"phase_id_convention\": \"bracket\"}"`
(mod.rs:2631-2648) [VERIFIED: both read this session]. Both flip; update both (D-02 names only the second).

### P2: The conformance harness uses one `target` for both routers and an exact-key map lookup
`the_rust_rule_table_agrees_…` passes the same `fixture.target` to `oracle.recommended_action` (matched
against `recommended_actions[].phase` **exactly**) and to `decide(&state, fixture.target)`, and
`every_fixture_reaches_the_state_it_is_named_for` does `state.phase_disk_statuses.get(fixture.target)`
[VERIFIED: tests/driver_router_conformance.rs:180-224, :683-690, :951-963]. For bracket the oracle's
`phase` is bare `05` while D-03 keys gsdmm's maps by `GSD.02-05`.
**How to avoid:** either (a) make `ProjectState::roadmap_phase` / `disk_status_for` resolve a bare
bracket token against the active milestone (the same rule upstream applies to a bare query, and what
`next --target-phase 05` needs anyway), and switch the state test to `state.disk_status_for(target)`;
or (b) add an `identity: Option<&str>` field to `Fixture`. (a) is preferred: it also makes the
driver accept the spelling gsd-core itself prints. Either way the expected-state mapping needs
`custom_*` / `bracket_*` arms (today only `milestone_prefixed_*` and suffix splitting exist,
:964-1000).

### P3: `select_phase_report` uses the convention-less token in step 2
`upstream_dir_token(dir_name)` (disk_status.rs:914) is the non-bracket `extractPhaseToken`. Upstream
`locatePhaseReport` uses `extractPhaseToken(baseName, 'bracket')` under bracket (`05` for
`GSD.02-05-real-work`). Without it `05-VERIFICATION.md` is not pinned in step 2 and, after C2 is
applied correctly, the fallback must still find it via the bracket branch. Port both.

### P4: Bracket commands are bare even for gaps
Upstream builds the gaps command convention-less on purpose ("a bare bracket phase number is
milestone-ambiguous … keeps its pre-#612 shape", v1.24.0 src/verification.cts:1979-1994), and
`init.manager` passes `phase['number']` (bare). Measured: `/gsd-plan-phase 05 --gaps`. The router's
VerifyGate text and owner `RunCommand` must use the D-12 helper, not the identity key.

### P5: Upstream cannot look up a declared bracket phase that has no directory
`init.phase-op 07`, `GSD.02-07`, `init.plan-phase 07` all return `phase_found: false` in a
multi-milestone bracket roadmap even though `init.manager` recommends `/gsd-discuss-phase 07` and
`roadmap.get-phase 07` finds it. gsdmm should still emit the oracle's command (conformance), and must
not use `phase_found` from any upstream call as a liveness test. In `bracket_variants`
(single `## v2.0`), `init.phase-op 01` returned `expected_phase_dir: …/GSD-01-word-form` (legacy
naming) — an upstream inconsistency; gsdmm never predicts expected directory names.

### P6: Custom ids that look like code+number lose their id in file names
`SETUP-2` → `padded_phase: "02"` (M3). Plans/summaries/VERIFICATION inside `CCM-SETUP-2-two` may be
`02-…` or `SETUP-2-…`. `plan_index`, report pinning (`normalizePhaseName(token)` spelling, already
ported) and attribution must accept both; attribution must abstain when numeric `2` also exists.

### P7: Windows cross-target
Any new helper built on `rustix`/`OpenOptionsExt` must be `cfg(unix)` with a `cfg(not(unix))`
twin, and no function may become dead under one cfg (Gate 7 killed v2.2.0/v2.3.0 on a Windows-only
dead-code lint, CLAUDE.md release process).

### P8: Ticked-checklist completion is wider in gsdmm than upstream (pre-existing)
`phase_is_complete` = roadmap ticked **or** disk complete (router.rs:799-807). Upstream counts a
checked row only for phases not in the active milestone (or already complete). Do not "fix" this in
this phase (numeric behavior must stay byte-identical); just make sure the bracket dependency
resolution does not introduce a second divergence: a qualified dep on another milestone is satisfied
by a checked bracket row for that identity, which `RoadmapPhase.completed` of the qualified phase
already expresses when gsdmm parses all milestones.

### P9: Do not name oracle verbs in `src/`
`tests/driver_router_table.rs` source-scans `src/` for `init.manager` (ORACLE_VERB, :591). Cite
upstream functions by file:line, not by verb.

## Code Examples

### Bracket qualified key (port of `bracketQualifiedKey`, v1.24.0 src/phase-id.cts:1672-1683, :301-303)
```rust
// Key form used for EQUALITY only: CODE upper, milestone and phase segments de-padded.
// "GSD.02-05-real-work" -> Some("GSD.2-5"); "GSD.02-05.03-x" -> Some("GSD.2-5.3"); "05" -> None.
// Regex (case-insensitive): ^([A-Z][A-Z0-9_]*)\.((?:[1-9]\d{2,}|\d{2}))-(\d+(?:\.\d+)?)(?:-|$)
// The upstream (?=-|$) lookahead becomes a consumed (?:-|$); only the groups are used.
fn bracket_key(s: &str) -> Option<String> { /* parse, fold, strip zeros (no u32 parse overflow: strip, as dep_ref_key does) */ }
```
Stored identity (D-03) is the canonical spelling `GSD.02-05`; compare via `bracket_key`.

### Bracket `isPhaseArtifact` branch (verbatim logic, v1.24.0 src/phase-id.cts:1432-1487)
```rust
// in upstream_is_phase_artifact(file, dir, convention)
if convention == Bracket {
    if let Some(token) = bracket_dir_token(dir) {           // BRACKET_DIR_TOKEN_RE group 1: "05" / "05.03"
        if let (Some(fk), Some(dk)) = (bracket_key(file), bracket_key(dir)) {
            return fk == dk || fk.starts_with(&format!("{dk}."));
        }
        return matches_phase_token_candidates(file, &[token]); // existing helper incl. FIX 2
    }
}
// …unchanged non-bracket body…
```

### Custom directory owner (port of `customDirectoryOwner`, v1.24.0 src/phase-id.cts:1896-1929)
```rust
// marker present: id = marker; prefixes = ["{id}-", and "{normalize(id)}-" if legacy-shaped];
//   bodies = [dir with "{code}-" stripped (case-SENSITIVE starts_with), dir]; first body with a prefix -> owner
//   none -> not this id (M5: a marker is not a rename)
// no marker: declared ids (ROADMAP headings + marker ids), sorted longest first; first "{id}-" prefix of a body wins
```

## State of the Art

| Old Approach (gsdmm today) | Current Approach (gsd-core 1.24.0) | Impact |
|---|---|---|
| Identity = `PhaseNum` or raw text; custom/bracket phases never enter `state.phases` | Two axes, context-aware identity (`PhaseDirectoryContext`) | Projects using either form show nothing today |
| `upstream_is_phase_artifact` non-bracket only (I-89i-1) | bracket branch on qualified keys | bracket dirs currently include every report |
| `dir_token` leading-digit run | `extractPhaseToken(dir, convention)` + custom owner | M-NN misread in five places (footprint §8) |

## Open Questions / Contradictions

**C1. D-07 lists `Phase [ID] PP:` and the `[ID] PP - Name` dash form as recognized headings; upstream readers do not.**
Evidence (M4): in a bracket project `### Phase [GSD.02] 02: Word first` and
`### [GSD.02] 06 - Dash form` are absent from `init.manager` rows, `roadmap.analyze` phases and
`roadmap.get-phase` (`found: false`). Both shapes come only from `buildPhaseDeclarationScans`, used by
the writer's phase-number allocation (src/phase.cts:1499, :1830). If gsdmm routes them, a conformance
fixture would show gsdmm `Run` where upstream emits nothing.
**Recommendation:** recognize as phases only the reader intro (`[ID] PP:`, `[ID]PP:`, `[ID] Phase PP:`,
legacy `Phase PP:`), plus the checklist bullet grammar of `parsePhaseChecklistLine` for status.
Do not port the declaration-only scans (gsdmm never allocates numbers). Also: the unpadded milestone
`[GSD.2] 04:` is no phase at all (consistent with D-03).

**C2. D-11 threads the convention into the CONTEXT/RESEARCH flags; the oracle the router conforms to does not.**
Evidence (M6, `bracket_foreign_ctx`): `GSD.02-05-real-work/03-CONTEXT.md` only → oracle
`disk_status: discussed`, `has_context: true`, action `plan /gsd-plan-phase 05`. Source:
`init.manager` uses `scopeToPhase(phaseFiles, dirMatch)` with no convention (src/init.cts:3188), as
does `getPhaseFileStats` (src/core-utils.cts:353); only `roadmap analyze`'s helper threads it
(src/roadmap.cts:176). Threading it in gsdmm would read `empty` → `discuss`, diverging from the router oracle.
**Recommendation:** thread the convention into the VERIFICATION/UAT pick only (matches
`locatePhaseReport`, and `bracket_foreign` proves the branch is live there); keep CONTEXT/RESEARCH
scoping convention-less, and add `bracket_foreign_context` as a conformance fixture
(SameCommand, `/gsd-plan-phase 05`) to pin it. This is an amendment to D-11, not a scope change.

**C3. D-11 keeps the audit scan convention-less for file scoping, but gsdmm's dir membership will not match `audit-uat` under bracket.**
Evidence (M7): upstream reports every dir in `phases/` for a bracket repo (other milestones,
`GSD.2-07-bad`, `GSD.999-01-ice`), unless the current milestone also has a legacy `Phase N:` heading,
in which case it reports only legacy-matching dirs. gsdmm's `current_phase_dirs` keeps a dir only when
its token names a current-milestone roadmap phase (owner_items/scan.rs:145-161), so a bracket fixture
under `tests/fixtures/owner/` with a second-milestone or icebox UAT would fail `owner_audit_conformance`.
**Recommendation:** for the audit target set only, port upstream's convention-less membership: under
bracket, the window's ids come from a convention-less heading scan (legacy `Phase N` only); empty →
all real (non-symlink) dirs; else the existing legacy match. Under custom, membership = dir owner id
declared in the current milestone window (matches `custom_uat2`). Keep D-11's convention-less file
scoping. Mark it as an inferred decision citing src/phase-locator.cts:766 and
src/roadmap-parser.cts:2944-2952. Keep the owner bracket fixture minimal if the planner prefers
not to mirror the quirk (a single active-milestone dir agrees under both rules).

**C4. D-02 says one convention test flips; two do (P1).** Low impact; update both.

**Q1. Custom dependencies are inert upstream (M1).** D-07 says "follow upstream's grammar per mode";
that means `Depends on: Phase PRODUCT-BOUNDARY` is no dependency. The fail-closed alternative
(treat it as a dependency, like divergence B) would make gsdmm wait where upstream runs.
Recommendation: follow upstream (keep the current legacy grammar in custom mode); record it as an
inferred decision with the M1 table. Escalate only if the user wants fail-closed.

**Q2. `display_id` for non-canonical bracket headings.** Upstream omits `display_id` for
`### [gsd.02] 03:` (lower-case code); gsdmm renders from its canonical (upper-cased) key and would
emit `[GSD.02] 03`. Additive and harmless; recommend always rendering from the canonical key and
documenting the difference in docs/SCRIPTING.md.

**Q3. Bracket dependency resolution milestone.** Recommendation (M2): resolve bare/legacy dep tokens
against the declaring phase's own `CODE.MM` at parse time; identical to upstream for every routable row.

## Assumptions Log

| # | Claim | Section | Risk if Wrong |
|---|-------|---------|---------------|
| A1 | Executors fill `{phase}` in `{type}({phase}-{plan})` with the padded phase (`05`, `PRODUCT-BOUNDARY`, `02` for `SETUP-2`) | M3 | Attribution misses some commits; D-16 is best effort, abstains anyway |
| A2 | Replacing upstream's `(?=\d)` lookahead with `(?:Phase\s+)?` before a digit-led token is equivalent | Pattern 3 | A heading shape reads differently; caught by an M4-table unit test |
| A3 | Resolving bare bracket deps against the declaring phase's milestone equals upstream for all routable rows | M2/Q3 | Only differs for phases outside the active milestone, which upstream never routes |

## Environment Availability

| Dependency | Required By | Available | Version | Fallback |
|------------|------------|-----------|---------|----------|
| gsd-core oracle (`gsd-tools.cjs`) | router + owner conformance | ✓ | 1.24.0 | `GSD_META_MANAGER_ALLOW_MISSING_ORACLE=1` (accepts a run that checked nothing) |
| node | oracle | ✓ | v26.13.1 | — |
| cargo / rustc | build, tests | ✓ | 1.99.1 (MSRV 1.89) | — |
| docker | pre-tag container (not needed: no release) | ✓ | 29.1.3 | — |
| gsd-core source at tag | citations | ✓ | `v1.24.0` = 9302bb79 (read via `git show`) | — |

**Missing dependencies:** none.

## Validation Architecture

`workflow.nyquist_validation` is `false` in `.planning/config.json`; this section is included because
the orchestrator requires it.

### Test Framework
| Property | Value |
|----------|-------|
| Framework | `cargo test` (libtest), inline `#[cfg(test)]` modules + `tests/*.rs` |
| Config file | none |
| Quick run command | `cargo test --locked --lib state_reader::` |
| Full suite command | `cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked` |
| Oracle suites | `cargo test --locked --test driver_router_conformance --test owner_audit_conformance` |

### Phase Requirements → Test Map
| Req ID | Behavior | Test Type | Automated Command | File Exists? |
|--------|----------|-----------|-------------------|-------------|
| PID-01 | config read: `bracket` exact-case; `phase_naming` folded (`"Custom"`); workstream inherits root; bracket wins over custom | unit | `cargo test --locked --lib state_reader::tests` | ✅ mod.rs (flip `an_unreadable_or_other_convention_config_is_legacy`) + ✅ phase_num.rs (flip :274-293) |
| PID-01 | equality: `GSD.02-05` ≡ `gsd.02-05` ≡ `GSD.2-5` (key); custom fold `product-boundary` ≡ `PRODUCT-BOUNDARY`; `CCM-` stripped; `2` stays numeric in custom mode | unit | `cargo test --locked --lib phase_identity` | ❌ Wave 0 (new module) |
| PID-01 | ordering: custom declared order (headings then markers, declared before undeclared); bracket (MM,PP,SS); numeric unchanged | unit | same | ❌ Wave 0 |
| PID-01 | numeric/decimal/M-NN byte-identical | regression | `cargo test --locked` (all existing pins unchanged) | ✅ |
| PID-02 | M4 table: accepted vs rejected bracket headings; `[gsd.02] 03` folds; legacy `Phase 09` in window; custom heading needs colon; non-custom project ignores `### Phase AUTH:` | unit | `cargo test --locked --lib roadmap_md` | ❌ Wave 0 |
| PID-02 | deps: M1 and M2 tables verbatim | unit | same | ❌ Wave 0 |
| PID-02 | bracket milestone sections: `## [GSD.02] v2.0 — X`, `## [GSD.02] Foundation` + STATE `milestone: v2.0`; ends at a different bracket id | unit | same | ❌ Wave 0 |
| PID-03 | markers: trimmed, ≤1 KiB, symlink refused, empty ignored, `../x` rejected; custom-mode only; M5 ownership cases | unit | `cargo test --locked --lib disk_status` | ❌ Wave 0 |
| PID-03 | bracket `upstream_is_phase_artifact` consequences list (REF §4.1) | unit | same | ❌ Wave 0 |
| PID-03 | plan pairing stems: `PRODUCT-BOUNDARY-01`, `02-01` in `CCM-SETUP-2-two`, `05-01`, `GSD.02-05-01` | unit | same | ❌ Wave 0 |
| PID-04 | STATE `current_phase: AUTH` → `AUTH`; bracket `05` + `milestone: v2.0` → `GSD.02-05`; status JSON no longer `phase: null` for custom | unit/integration | `cargo test --locked --lib state_reader::tests` / `--test status_cli` | partial |
| PID-04 | M-NN misreads fixed: `dir_token`, driverctl `PHASE_KEY_RE`, worktree `split_dir`, archive `parse_phase_dir`, `is_command_token` on `03-01-alpha` | unit | per module | ❌ Wave 0 |
| PID-04 | owner audit custom + bracket trees agree with `audit-uat` | oracle | `cargo test --locked --test owner_audit_conformance` | ❌ new fixtures |
| PID-05 | router conformance on the fixtures below | oracle | `cargo test --locked --test driver_router_conformance` | ❌ new fixtures + P2 harness change |
| PID-05 | command helper: custom verbatim; bracket bare in active MM, `GSD.01-05` otherwise; unsafe custom id → no launch | unit | `cargo test --locked --lib driver::router` | ❌ Wave 0 |
| PID-06 | JSON schema pins unchanged; additive `display_id` | integration | `cargo test --locked --test status_cli --test inbox_cli` | ✅ (pins) + ❌ new value tests |

### Router conformance fixtures (lift into `FIXTURES`)

Shared builders (files on disk):
- `custom_tree(root, config, headings: &[(&str id, &str name, &str depends)], files: &[(&str rel, &str body)], state_extra)` — ROADMAP `## Phases` + `- [ ] **Phase {id}: {name}** - d` bullets + `### Phase {id}: {name}\n\n**Goal**: g\n**Depends on**: {depends}\n` sections.
- `bracket_tree(root, milestone_heading, headings: &[(&str pp, &str name)], files, state_extra)` — config `{"phase_id_convention":"bracket","project_code":"GSD"}`, STATE `---\nmilestone: v2.0\nstatus: executing\n---\n\n# Project State\n\n**Phase:** 05\n`, bullets `- [ ] **[GSD.02] {pp}: {name}**`, headings `### [GSD.02] {pp}: {name}`.

| Fixture | Tree | Oracle target / expected (measured) | Arm |
|---|---|---|---|
| `custom_no_directory` | `{"phase_naming":"custom","project_code":"CCM"}`, `### Phase AUTH: Login`, no dir | `AUTH`, `discuss`, `/gsd-discuss-phase AUTH` | SameCommand |
| `custom_planned_marker` | dir `CCM-PRODUCT-BOUNDARY-product-boundary/` with `.phase-id`=`PRODUCT-BOUNDARY`, `PRODUCT-BOUNDARY-01-PLAN.md` | `PRODUCT-BOUNDARY`, `execute`, `/gsd-execute-phase PRODUCT-BOUNDARY` | SameCommand |
| `custom_planned_unmarked` | dir `CCM-AUTH-login/AUTH-01-PLAN.md` | `AUTH`, `execute`, `/gsd-execute-phase AUTH` | SameCommand |
| `custom_marker_disambiguates` | headings `AUTH`, `AUTH-2`; dir `CCM-AUTH-2-login/` `.phase-id`=`AUTH\n`, `AUTH-01-PLAN.md` | `AUTH` → `execute /gsd-execute-phase AUTH`; `AUTH-2` → `discuss` | SameCommand |
| `custom_longest_prefix` | same, no marker, `AUTH-2-01-PLAN.md` | `AUTH-2` → `execute /gsd-execute-phase AUTH-2` | SameCommand |
| `custom_discussed_code_stripped` | heading `SETUP-2`, dir `CCM-SETUP-2-two/SETUP-2-CONTEXT.md` | `SETUP-2`, `plan`, `/gsd-plan-phase SETUP-2` | SameCommand |
| `custom_executed_gaps` | `CCM-AUTH-login/` `AUTH-01-PLAN`, `AUTH-01-SUMMARY`, `AUTH-VERIFICATION` gaps_found | `AUTH`, `verify`, `/gsd-plan-phase AUTH --gaps` | VerifyGate |
| `custom_dep_inert` | `AUTH` depends `Phase PRODUCT-BOUNDARY` (PRODUCT-BOUNDARY not complete), `AUTH` planned | `AUTH`, `execute` (dep inert, M1) | SameCommand |
| `bracket_planned` | `GSD.02-05-real-work/05-01-PLAN.md` (+ `GSD.01-05-old/05-01-PLAN.md`, `## [GSD.01] v1.0` section) | `05`, `execute`, `/gsd-execute-phase 05` | SameCommand |
| `bracket_executed_gaps` | `05-01-PLAN`, `05-01-SUMMARY`, `05-VERIFICATION` gaps_found, `03-VERIFICATION` passed | `05`, `verify`, `/gsd-plan-phase 05 --gaps` | VerifyGate |
| `bracket_foreign_report` | `05-01-PLAN`, `05-01-SUMMARY`, `03-VERIFICATION` passed | `05`, `verify`, `/gsd-execute-phase 05` (status missing) | VerifyGate (status `missing`, the same arm the existing `executed_unterminated` fixture uses, tests/driver_router_conformance.rs:497-515) |
| `bracket_foreign_context` | `03-CONTEXT.md` only | `05`, `plan`, `/gsd-plan-phase 05` | SameCommand (pins C2) |
| `bracket_subphase` | `## [GSD.02] Foundation`, `05` + `05.03`; `GSD.02-05.03-sub/05.03-01-PLAN.md` | `05.03`, `execute`, `/gsd-execute-phase 05.03` | SameCommand |
| `bracket_qualified_dep` | `07` depends `[GSD.02] 05` (05 planned, not complete), `07` no dir | `07` emits nothing | NoAction |

Expected states for `every_fixture_reaches_the_state_it_is_named_for`: no_directory, planned,
planned, planned, planned, discussed, executed, planned, planned, executed, executed, discussed,
planned, no_directory — via new `custom_*` / `bracket_*` arms (P2).

### Owner audit fixtures (`tests/fixtures/owner/<name>/{.planning/…, oracle.expect = same}`)
- `custom-ids`: config custom/CCM; headings `AUTH`, `BILLING`; `CCM-AUTH-login/{AUTH,BILLING}-UAT.md` (both reported) and undeclared `CCM-ZETA-x/ZETA-UAT.md` (not reported).
- `bracket-ids`: bracket/GSD; `GSD.02-05-real-work/{05,03}-UAT.md` (both reported). Add `GSD.01-05-old/05-UAT.md` and `GSD.999-01-ice/01-UAT.md` only if C3 is implemented as recommended.
UAT body used in the probes: `---\nstatus: testing\nupdated: 2026-01-10T12:00:00Z\n---\n\n# UAT\n\n## Tests\n\n### 1. Opening screen\nexpected: x\nresult: pending\n`.

### Sampling Rate
- **Per task commit:** `cargo test --locked --lib <touched module>`
- **Per wave merge:** full suite command above
- **Phase gate:** full suite green (oracle present) before `/gsd-verify-work`

### Wave 0 Gaps
- [ ] `src/state_reader/phase_identity.rs` tests (equality, fold, order, key, owner, command spelling)
- [ ] roadmap_md tests for M1, M2, M4
- [ ] disk_status tests for markers, bracket artifact branch, plan stems
- [ ] conformance harness: bare-token lookup (P2) + new expected-state arms
- [ ] owner fixtures `custom-ids`, `bracket-ids`

## Suggested staging (Claude's discretion)

1. **Identity core:** config read (3 keys) + `PhaseIdConvention::Bracket` + `phase_identity` module +
   `ProjectState.identity`; flip the two tests. No reader behavior change yet.
2. **Readers:** ROADMAP (headings, checklists, deps per mode, milestones), STATE, disk (markers,
   dir matching, bracket report branch, plan stems); unit tests from M1/M2/M4/M5/M6.
3. **Router + commands + CLIs:** spelling helper, `decide`/`command_for`, `next --target-phase`,
   status/next/inbox JSON (+`display_id`, docs/SCRIPTING.md), owner `RunCommand`/move targets,
   conformance fixtures (P2), owner audit membership (C3) + fixtures.
4. **Remaining consumers + TUI:** shared dir-token helper for owner/driverctl/worktree/archive/agents/
   browser (fixes the five M-NN misreads), attribution (D-16), detail/roadmap graph/header display,
   docs/GSD-CORE-SYNC.md item 8 closed.

## Security Domain

`security_enforcement` is absent from config (treated as enabled).

### Applicable ASVS Categories
| ASVS Category | Applies | Standard Control |
|---------------|---------|-----------------|
| V2 Authentication | no | — |
| V3 Session Management | no | — |
| V4 Access Control | no | — |
| V5 Input Validation | yes | ROADMAP/STATE/dir names/`.phase-id` are untrusted project content; identity alphabet gate before any command/argv/path use; markers rejected if path-unsafe |
| V6 Cryptography | no | — |
| V12 Files and Resources | yes | lstat + size cap + `O_NONBLOCK` regular-file read (`read_text_file`); never join an untrusted token into a path (compare against listed names, as `select_phase_report` does) |

### Known Threat Patterns
| Pattern | STRIDE | Standard Mitigation |
|---------|--------|---------------------|
| Custom id with shell/argv metacharacters reaching a launched command (`/gsd-plan-phase $(…)`, leading `-`) | Tampering / Elevation | D-12: launch only ids in `[A-Za-z0-9._-]`, not flag-shaped; else show text with reason |
| `.phase-id` as symlink/FIFO/huge file | DoS / Info disclosure | lstat regular file ≤1 KiB, non-blocking open, cap |
| Marker id with `/`, `\`, NUL, `..` used to address a path | Tampering | reject → dir is unmarked (upstream `phaseDirectoryName` check) |
| Regex DoS on hostile ROADMAP | DoS | `regex` crate (linear time); bounded tag `{0,200}` as upstream |
| Terminal escape sequences in ids rendered in the TUI | Tampering | existing display sanitizing (`terminal_capped`, `Untrusted`) applies to the new display strings |

## Sources

### Primary (HIGH confidence)
- Installed oracle gsd-core 1.24.0 (`~/.claude/gsd-core/bin/gsd-tools.cjs`): `init.manager`, `init.phase-op`, `init.execute-phase`, `init.plan-phase`, `roadmap.get-phase`, `roadmap.analyze`, `find-phase`, `audit-uat` on 20 scratch fixtures (M1-M7).
- gsd-core tag `v1.24.0` (9302bb79) via `git show`: `src/phase-id.cts` (77-95, 286-304, 717-866, 1432-1450, 1665-1690), `src/init.cts` (366-428, 3044-3560), `src/verification.cts` (1399-1418, 1693-1726, 1960-2010), `src/roadmap-parser.cts` (2874-3080), `src/phase-locator.cts` (757-795), `src/phase.cts` (1491-1505, 1820-1840), `src/roadmap.cts` (168-180), `src/core-utils.cts` (350-356), `agents/gsd-planner.md`, `agents/gsd-executor.md`, `gsd-core/workflows/{plan-phase,execute-phase,execute-plan}.md`.
- gsdmm source read this session: `src/state_reader/phase_num.rs`, `mod.rs` (882-912, 2631-2648), `roadmap_md.rs` (58-90, 205-300, 985-1002, 2440-2472), `disk_status.rs` (425-464, 880-932, 1150-1189), `config_write.rs` (138-167), `owner_items/scan.rs` (30-60, 130-170, 430-470), `owner_items/rules.rs` (70-100), `driver/router.rs` (340-356, 713-724, 799-870), `journal/mod.rs` (160-175), `tests/driver_router_conformance.rs`, `tests/owner_audit_conformance.rs`.
- `40-REF-UPSTREAM-IDENTITY.md`, `40-REF-FOOTPRINT.md` (built on, not re-derived).

### Secondary / Tertiary
- None (no web sources needed).

## Metadata

**Confidence breakdown:**
- Standard stack: HIGH — no new dependencies.
- Grammar and routing: HIGH — measured against the oracle the conformance tests use.
- Commit-scope spelling: MEDIUM — workflow templates cited; the `{phase}` fill is model-dependent (A1).
- Pitfalls: HIGH — each tied to a read source line or an oracle observation.

**Research date:** 2026-12-01
**Valid until:** next gsd-core release (re-measure M1-M7 on any oracle bump; the conformance suites will flag drift).
