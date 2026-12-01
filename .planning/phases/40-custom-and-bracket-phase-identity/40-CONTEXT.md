# Phase 40: Custom and bracket phase identity - Context

**Gathered:** 2026-12-01
**Status:** Ready for planning
**Mode:** `--auto`, run unattended. The orchestrator answered every gray area from the planning
artifacts, the gsd-core v1.24.0 source and a live probe of the installed 1.24.0 oracle. Every
decision below is **[inferred]** unless it quotes the user's brief.

<domain>
## Phase Boundary

gsdmm reads phase identity as the numeric `PhaseNum` (plus `phase_key` / `same_phase` text
helpers, gated by `PhaseIdConvention::{Legacy, MilestonePrefixed}`). gsd-core ≥ 1.20 has two more
forms, and gsdmm skips their phases entirely today:

- **custom ids**: `phase_naming: "custom"`, `.phase-id` marker files, directories such as
  `CCM-PRODUCT-BOUNDARY-slug`, ROADMAP headings such as `### Phase PRODUCT-BOUNDARY:`;
- **bracket ids**: `phase_id_convention: "bracket"`, headings `### [GSD.02] 05:` (and variants),
  directories `GSD.02-05-slug`, written by `roadmap upgrade --convention bracket`, which also
  relabels STATE.md and PROJECT.md.

This phase generalizes phase identity so such projects are fully recognized **across every reader,
the router/driver and the TUI**, reading them exactly as gsd-core v1.24.0 does, while numeric,
decimal and milestone-prefixed (`M-NN`) phases keep their current behavior byte for byte. It also
completes the bracket branch of the phase-scoped report check (`isPhaseArtifact` / `scopeToPhase`)
that quick task 261201-89i left open. Requirements PID-01..06 (REQUIREMENTS.md). No release, tag or
Cargo.toml bump. gsdmm stays read-only on GSD files.

Not in scope: writing or migrating identities (gsdmm never runs `roadmap upgrade`, `phase add --id`
or writes `.phase-id`); new UI surfaces; config-tab changes for `phase_naming` /
`phase_id_convention` (they stay the free-form String rows decided at 261103-f5i I-7).

</domain>

<decisions>
## Implementation Decisions

### Oracle facts measured for this discussion (installed gsd-core 1.24.0, 2026-12-01)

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

### Identity model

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

### Readers (ROADMAP, STATE, disk)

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

### Router, driver and commands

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

### Remaining consumers and output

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

</decisions>

<post_research_amendments>
## Post-research amendments **[inferred]** (plan-phase orchestrator, 2026-12-01)

40-RESEARCH.md measured four places where the decisions above diverge from what the installed
gsd-core 1.24.0 oracle reads. The phase goal ("exactly as gsd-core v1.24.0 reads them") wins, so
plans follow these readings of the cited decisions. None changes scope.

- **D-07 (RESEARCH C1):** only the *reader* intros are phase headings: `[ID] PP:`, `[ID]PP:`,
  `[ID] Phase PP:`, legacy `Phase PP:`, plus the `parsePhaseChecklistLine` bullet grammar for
  status. `Phase [ID] PP:` and the `[ID] PP - Name` dash form are declaration-only scans upstream
  (number allocation, which gsdmm never does) and are NOT recognized. Unpadded `[GSD.2] 04:` is no
  phase (D-03).
- **D-07 dependencies (RESEARCH Q1/M1, Q3/M2):** custom mode keeps the current legacy dependency
  grammar (`Depends on: Phase PRODUCT-BOUNDARY` is no dependency, as upstream); bracket mode accepts
  the measured M2 spellings, bare/legacy tokens resolved against the declaring phase's `CODE.MM`.
- **D-11 (RESEARCH C2):** the convention is threaded into the VERIFICATION/UAT pick only;
  CONTEXT/RESEARCH flags stay convention-less, as `init.manager` (the router oracle) does. A
  `bracket_foreign_context` conformance fixture pins it.
- **D-11/D-14 audit membership (RESEARCH C3):** for the Owner Inbox audit target set only, port
  upstream's convention-less membership (bracket: legacy `Phase N` heading scan, empty → all real
  dirs; custom: dir owner declared in the current milestone window). File scoping stays
  convention-less as D-11 says.
- **D-02 (RESEARCH C4/P1):** two convention tests pin `"bracket"` → Legacy and both flip
  (`state_reader/mod.rs` and `state_reader/phase_num.rs`).
- **D-17/D-18 (RESEARCH Q2):** `display_id` always renders from the canonical (upper-cased) key;
  docs/SCRIPTING.md notes it may differ in case from upstream's omitted field.

</post_research_amendments>

<canonical_refs>
## Canonical References

**Downstream agents MUST read these before planning or implementing.**

### Phase inputs (written for this phase)
- `.planning/phases/40-custom-and-bracket-phase-identity/40-REF-UPSTREAM-IDENTITY.md` — digest of
  gsd-core v1.24.0's custom and bracket grammar, ordering, markers, files, STATE/JSON shapes,
  `roadmap upgrade --convention bracket`, `isPhaseArtifact` incl. the bracket branch, milestone
  scoping and test fixtures; every claim cited at tag v1.24.0.
- `.planning/phases/40-custom-and-bracket-phase-identity/40-REF-FOOTPRINT.md` — gsdmm footprint:
  every identity-carrying type, parse site, ordering/arithmetic site, command formatter, the
  convention threading path, tests/fixtures, JSON fields, prior decisions and the M-NN bugs (§8).
  Its upstream line numbers come from the `~/projects/node/gsd-core` checkout (v1.23.0-95), not the
  tag — re-measure against v1.24.0.

### Upstream source (read only, tag `v1.24.0`, `git -C ~/projects/node/gsd-core show v1.24.0:<path>`)
- `src/phase-id.cts` — the grammar owner (bracket block ~137-540, `isPhaseArtifact` 1432-1487,
  `scopeToPhase` 1656-1658, `bracketQualifiedKey` 1672-1683, custom block 1736-1960,
  `matchPhaseDirs` 2038-2110, `phaseKeyFrom*` 2150-2310).
- `src/phase-locator.cts` (`phaseDirectoryOptions` 340-409, locator display split 537-555),
  `src/roadmap-parser.cts` (milestone sections, bracket fallback, membership),
  `src/verification.cts` 1693-1752, `src/core-utils.cts` 353-363, `src/roadmap.cts` 140-183,
  `src/uat.cts` 125-127, `src/init.cts` (init.manager rows/display_id ~3089-3311, recommended
  actions), `src/state.cts` 81-104, `src/roadmap-upgrade.cts`.
- `docs/reference/bracket-phase-ids.md`, `docs/reference/custom-phase-ids.md`,
  `gsd-core/references/phase-id-convention.md`.
- Tests: `tests/custom-phase-readers.test.cjs`, `tests/adr-612-bracket-*.test.cjs`,
  `tests/roadmap-upgrade-bracket.test.cjs`, fixture trees `tests/fixtures/roadmap-upgrade-bracket/`.

### Project docs
- `docs/GSD-CORE-SYNC.md` — "Next sync" item 8 (this phase; update it when done) and item 9
  (261201-89i, the non-bracket report scoping and decisions I-89i-1..6).
- `.planning/REQUIREMENTS.md` — PID-01..06.
- `.planning/quick/*261103-f5i*/` — PLAN I-7/I-8 (why this was deferred).
- `.planning/quick/*261201-89i*/` — the non-bracket `upstream_is_phase_artifact` port.
- `CLAUDE.md` — "GSD files are read-only"; release process (no release in this phase).

</canonical_refs>

<code_context>
## Existing Code Insights

### Reusable Assets
- `state_reader/phase_num.rs`: `PhaseNum`, `PhaseIdConvention`, `phase_key`, `same_phase` — the
  equality choke points (~120 call sites).
- `state_reader/mod.rs` `phase_id_convention(planning_dir)` (~:882-912): raw config read with
  workstream federation; extend it for `phase_naming` and `project_code`.
- `state_reader/disk_status.rs`: upstream ports `upstream_normalize_phase_name`,
  `strip_project_code_prefix`, `derive_phase_token_segments`, `upstream_dir_token`,
  `upstream_is_phase_artifact`, `select_phase_report`, `select_phase_dir`, `find_phase_dir(_in)`;
  bounded file-read helpers.
- `tests/driver_router_conformance.rs` `milestone_prefixed_tree` — generalize into a
  convention-aware tree builder; `tests/owner_audit_conformance.rs` auto-discovers fixture trees.

### Established Patterns
- Convention resolved once per snapshot, stored on `ProjectState`, threaded into roadmap, disk and
  handoff readers; regex caches per variant via `per_convention`.
- Upstream ports carry `file:line` citations at the tag and an inferred-decision id in docs.
- Readers abstain rather than guess; no GSD file is ever written.

### Integration Points
- `ProjectState` (identity context, active phase), router `decide`/`command_for`, `next_cli`,
  `status_cli` `phase_json`, owner items (`dir_token`, `is_command_token`, `RunCommand`),
  driverctl counters, agents (waves, fixers, worktree phases/plans), archive, browser, detail and
  roadmap-graph screens.

</code_context>

<specifics>
## Specific Ideas

- Keep numeric behavior byte-identical: every existing test stays green unchanged except the one
  convention test that expects `"bracket"` → Legacy (D-02).
- Verification is machine-checkable end to end (reader unit tests on upstream-shaped fixtures,
  router conformance and owner audit conformance against the installed 1.24.0 oracle); no human
  UAT is needed beyond optionally eyeballing a bracket project in the TUI.

</specifics>

<deferred>
## Deferred Ideas

- Config-tab validation of `phase_naming` / `phase_id_convention` values (they stay free-form
  String rows, 261103-f5i I-7).
- Offering `roadmap upgrade --convention bracket` as a TUI action (a writer; out of scope).
- Threading the convention into the Owner Inbox audit scan once upstream `uat.cts` does.

</deferred>

---

*Phase: 40-custom-and-bracket-phase-identity*
*Context gathered: 2026-12-01*
