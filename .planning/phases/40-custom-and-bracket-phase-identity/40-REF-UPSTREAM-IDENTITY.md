# gsd-core v1.24.0: non-numeric phase identity (custom ids and bracket ids)

Source: tag `v1.24.0` (9302bb79) of `~/projects/node/gsd-core`. All `file:line` cites are at that tag
(`git show v1.24.0:<path>`). `src/phase-id.cts` is the grammar owner; everything else consumes it.
Conventions: regexes are quoted as JS source; `[CODE]` = project code, `MM` = milestone, `PP` = phase.

Two orthogonal switches (ADR-612 "Decisions to ratify" #2 calls them two axes):

| Axis | Key | Values | Effect |
|---|---|---|---|
| Directory/identity naming | `phase_naming` | `"sequential"` (default), `"custom"` | arbitrary phase ids (`PRODUCT-BOUNDARY`) |
| Phase-id convention | `phase_id_convention` | `null` (default), `"sequential"`, `"milestone-prefixed"`, `"bracket"` | bracket ids `[GSD.02] 05` |

Readers give bracket precedence: every custom path is skipped when `convention === 'bracket'`
(`phase-id.cts:2045`, `:2052`, `:2061`, `:2074`, `:2173`; `roadmap-parser.cts:3037`). Writers refuse to mix:
under bracket, `phase add`/`add-batch` refuse `--id` and `phase_naming: "custom"` (docs/reference/bracket-phase-ids.md).

---

## 1. Config

### Keys, defaults, comparison

- Defaults manifest `gsd-core/bin/shared/config-defaults.manifest.json:12-14`:
  `"phase_naming": "sequential"`, `"project_code": null`, `"phase_id_convention": null`.
  Same in `src/config.cts:414-415`.
- `phase_naming`: **case-insensitive**. `phaseDirectoryContext` lowercases a string value:
  `phaseNaming: typeof config.phase_naming === 'string' ? config.phase_naming.toLowerCase() : config.phase_naming`
  (`phase-id.cts:1773-1775`). Custom mode = `phaseNaming === 'custom'` after folding. Any other value → numeric.
  docs/CONFIGURATION.md:202 confirms `"custom"` (case-insensitive).
- `phase_id_convention`: **exact-case** string compare everywhere (`convention === 'bracket'`, e.g.
  `phase-id.cts:393`, `:425`, `:579`). `config-set` validates against
  `VALID_PHASE_ID_CONVENTIONS = ['sequential','milestone-prefixed','bracket']` (`config.cts:104-108`, enforced
  `config.cts:1185-1186`), or `null` to unset. `"sequential"` and `null` behave identically.
- `project_code`: string, stored verbatim (`config.cts:1088-1091`, never number-coerced). Grammar used by
  phase-id: `[A-Z][A-Z0-9_]*` (uppercase first letter; `phase-id.cts:42-47`, `BRACKET_PROJECT_CODE_SRC` `:246`).
  Bracket migration hard-refuses a missing or non-matching code (`roadmap-upgrade.cts:143`, `:1320-1327`).

### Where the values are read (file precedence)

- `phase_id_convention` resolver `resolvePhaseIdConvention(cwd, ws)` (`planning-workspace.cts:322-345`): reads
  `config.json` of the scoped planning dir only; workstream config falls back to root config only when a
  workstream is active; **global defaults (`~/.gsd/defaults.json`) are NOT consulted**. Non-string or `""` → null.
- `phase_naming` / `project_code` for phase lookup: `phaseDirectoryOptions` (`phase-locator.cts:340-356`) via
  `configLoaderModule.readConfigFilesQuiet` (`config-loader.cts:626-652`): workstream config deep-merged over root
  when a workstream is active, else the project `config.json` alone; missing key → `CONFIG_DEFAULTS`. Comment at
  `phase-locator.cts:341-345`: "not inherited from global defaults". (`loadConfig` itself also reads
  `phase_naming: get('phase_naming') ?? defaults.phase_naming`, `config-loader.cts:1262-1263`;
  custom docs: "a project config (even `{}`) shadows global defaults".)

### project_code role

- Numeric/custom: optional **directory prefix** `${projectCode}-` (`phaseDirectoryName`, `phase-id.cts:1741-1746`;
  legacy `getPhaseDirFromPhaseId` `:612`). Not part of a custom id; a custom id starting with `${projectCode}-`
  (case-insensitive) is refused at write (`phase-id.cts:1837-1839`); queries may carry it and it is stripped
  (`customPhaseQuery`, `:1859-1860`).
- Bracket: **mandatory** first identity field, `[CODE.MM]` / `CODE.MM-` (`phase-id.cts:247`, `:289`). Gate is the
  convention, never project_code presence (ADR-612 Decision 2).

---

## 2. Custom ids (`phase_naming: "custom"`)

### 2.1 What is a custom id

- Write grammar `validateCustomPhaseId` (`phase-id.cts:1749-1753`): non-empty, `id === id.trim()`, no `[\s:]`,
  must not start with `[`. Plus `phaseDirectoryName` safety (`:1737`, `:1742`): no `/`, `\`, NUL, `..`.
- Batch preflight `validateCustomPhaseIds` (`:1826-1852`) refuses: sentinel ids (`isSentinelPhaseId(id)` →
  leading int 0 or 999, e.g. `0`, `0.5`, `00-00`, `999`); ids starting with `${projectCode}-`; collisions under
  `recordedPhaseKey` fold (case + numeric padding) with any known/pending id; ids that would claim a markerless dir.
- "Is this string custom-shaped" `isCustomPhaseId` (`:1756-1760`):
  `LEGACY_PHASE_ID_RE = /^\d+[A-Z]?(?:\.\d+)*(?:-\d+)*$/i`; custom ⇔ `!LEGACY_PHASE_ID_RE.test(id) && !id.startsWith('[')`.
  So `PRODUCT-BOUNDARY`, `A-2`, `2FA` are custom-shaped; `7B` is legacy-shaped (`\d+[A-Z]?`) but still a valid
  id to write in custom mode (docs: "Digit-leading IDs such as `2FA` and `7B` remain valid"); it gets a marker.
- Fold key `recordedPhaseKey(id)` (`:1763-1767`): legacy-shaped → each `-` segment through `normalizePhaseName`,
  joined; then `.toLowerCase()`. Custom → just lowercase. Used for alias/collision/order.

### 2.2 The `.phase-id` marker

- Name: `CUSTOM_PHASE_ID_FILE = '.phase-id'` (`phase-id.cts:1769`), inside the phase directory itself.
- Written by `createPhaseDirectories` (`phase-locator.cts:443-478`): content is the **exact id**, no project prefix,
  no slug, no trailing newline (`platformWriteSync(path.join(dirPath, '.phase-id'), entry.id)`, `:475`). Written
  whenever `recordIdentity ?? phaseNaming === 'custom'` (`:447`, `:456`), so in custom mode every new dir gets one
  (including numeric ids via scaffold: `directoryId: … isCustomPhaseId(phase) ? phase : padded`, `commands.cts:3993`).
  Also writes `.gitkeep`.
- Read by `phaseDirectoryOptions` (`phase-locator.cts:359-400`), only when `phaseNaming === 'custom'`:
  - roots: `.planning/phases` plus every archive root from `listArchiveVersionDirs` (`milestones/vX.Y-phases/`,
    `milestones/ws-*/phases`) (`:366`, `:304-335`).
  - per subdir: `lstat` must be a regular file and `size <= 1024`; opened `O_NOFOLLOW|O_NONBLOCK`; re-`fstat`
    (file, ≤1 KiB); read UTF-8; **`.trim()`**; empty → ignored; then `phaseDirectoryName(id, '')` must not throw
    (rejects `/`, `\`, NUL, `..`); any error → dir is "unmarked" (`:372-394`). No other validation (whitespace in
    the middle, `:` etc. are accepted on read).
  - result: `directoryIdsByRoot[root][dirBasename] = id`; `directoryIds` = the active `phases/` root's map;
    `unmarkedDirectories` = all dirs without a marker (all roots); `knownIds` = union of all marker ids (`:397-400`).
  - ROADMAP.md read for heading hints (first 1 MiB) when not supplied (`:401-409`).

### 2.3 Directory name shape and id/slug boundary

- Writer: `phaseDirectoryName(id, slug, projectCode) = `${projectCode ? projectCode + '-' : ''}${id}-${slug}``
  (`phase-id.cts:1741-1746`). Example (docs/CONFIGURATION.md:217-223): config
  `{ "phase_naming": "custom", "project_code": "CCM" }`, `phase add "Product boundary" --id PRODUCT-BOUNDARY` →
  `.planning/phases/CCM-PRODUCT-BOUNDARY-product-boundary/` + `.phase-id` = `PRODUCT-BOUNDARY`.
- Reader `customDirectoryOwner(dir, query)` (`:1906-1929`):
  - **Marker present** (`directoryIds[dir]`): owner = recorded id. Candidate prefixes `"${id}-"` and, if the id is
    legacy-shaped, `"${normalizePhaseName(id)}-"`. Bodies tried: `dir` with `${projectCode}-` stripped (if it
    starts with it, case-SENSITIVE `startsWith`), then the raw `dir` (`customDirectoryBodies`, `:1896-1903`).
    First body starting with a prefix → `{ id, slug: body.slice(prefix.length) }`; none → null (dir is not that id).
  - **No marker**: `query.prefixes` = every known id (ROADMAP heading ids + marker ids + the query id when not
    listed), filtered to safe tokens, **sorted longest first**, each as prefix `"${id}-"`
    (`customIdentityIndex`, `:1816-1818`). First prefix match wins → longest declared id owns the dir
    (`SETUP-2-x` → `SETUP-2`, not `SETUP`). Docs: reference/custom-phase-ids.md ("longest declared ID…owns it").
  - Destructive ops instead use `customDirectoryCandidates` (`:1932-1951`): all matching ids; >1 → refuse.
    A single bare legacy numeric candidate not explicitly recorded → `[]` (not proof of custom identity).
- `.phase-id`-less dirs whose id is never declared anywhere are not custom-resolvable; they fall through to
  legacy numeric token reading.

### 2.4 Resolving a query to an id (`customPhaseQuery`, `phase-id.cts:1855-1893`)

Returns null (→ legacy numeric path) unless `phaseNaming === 'custom'`, the query does not start with `[`, and
is path-safe. Steps:
1. Strip a leading `${projectCode}-` (case-insensitive) → `queryBody`.
2. Recorded-id resolution: exact recorded `id` or `queryBody`, else a **unique** alias under `recordedPhaseKey`
   (case/padding); multiple aliases stay unresolved (ambiguous) (`:1864-1865`).
3. Else, if the query is a directory basename: its marker id, or for an unmarked dir its longest-prefix owner
   (`:1869-1876`).
4. Return null (legacy) when: not recorded and the body has no `-` and is legacy-shaped (`:1883`); not recorded and
   not custom-shaped and not (listed and containing a letter) (`:1884`); not listed, not a dir id, body has `-`
   and its first segment is legacy-shaped (`:1887`).
5. Result `{ id, listed: index.ids.has(id), recordedId, … }`.

`matchPhaseDirs` (`:2038-2110`), custom branch: recorded id → all dirs whose `customPhaseDirectoryParts` owner is
that id; an exact basename match wins; marked dirs are removed from legacy fallback passes; else dirs whose owner
id equals the query id (case-insensitive, `:1956`). Lookup query is passed **unnormalized** in custom mode
(`phaseLookupQuery`, `:2034-2036`).

### 2.5 ROADMAP grammar

- Heading-id index (declaration order source), `customIdentityIndex` (`:1798-1801`): fence-aware headings level
  2-4, heading **text** (after `#`s) matching
  `/^Phase[ \t]+([^ \t:\n]+)(?:[ \t]+\([^)\n]*\))?[ \t]*:/` → id = group 1. So `### Phase PRODUCT-BOUNDARY: Title`
  and `### Phase A-2 (Cluster B): Title`. No `[...]` prefix allowed here; checklist bullets do NOT declare ids.
- Phase heading scans in custom mode use token source `'[^ \t:\n]+'` instead of the numeric token
  (`phaseScanTokenSource`, `:1787-1789`), inside the usual prefix `(?:\[[^\]]{1,200}\]\s*)?Phase\s+` (any-bracket
  baseline, `:312`) or `Phase\s+` (label-only, `:313`), e.g. `buildPhaseHeadingScanRegex` (`:475-484`):
  `^ {0,3}#{2,4}\s*<prefix>(<token>)(?:\s*\([^)\n]{0,200}\))?:\s*([^\n]+)` flags `gim`.
  `roadmap-parser.cts` `scanMilestonePhaseIdSets` uses the same custom token for milestone membership (`:1262-1265`).
- Checklist bullets (`parsePhaseChecklistLine`, `phase-id.cts:420-444`, with a context → custom token):
  `^\uFEFF?[ \t]*[-*][ \t]{1,4}\[([ xX])\][ \t]*(?:(?:\*\*|__)[ \t]*)?Phase\s+(<token>)(?:\s*\([^)\n]{0,200}\))?(?=[:\s])`
  flags `im` (prefix from `phase-entry-grammar.cts:69`, `:92-101`). Writer's checklist reader
  (`roadmap.cts:1156-1168`): bold required, custom token `[A-Za-z][\w-]{0,63}(?=:)` alternated with the numeric
  one. Emitted bullet: `- [ ] **Phase ${id}: ${description}**` (`phase.cts:1606`).
- `phase add` emits heading `\n### Phase ${id}: ${description}\n\n**Goal:** [To be planned]…` with no Depends-on
  in custom mode (`phase.cts:2228-2231`).

### 2.6 Ordering

`comparePhaseNum(a, b, context)` (`phase-id.cts:1093-1115`): when `phaseNaming === 'custom'` and the index
`hasCustom` (any marker, or any declared id is custom-shaped, `:1815`), declared ids sort by **declared position**
`orderByFold` = first index of each `recordedPhaseKey` in
`[...new Set([...roadmapHeadingIds, ...knownIds(marker ids), ...recorded])]` (`:1810-1814`). So ROADMAP heading
order first, then marker ids not in the ROADMAP (readdir order). Declared before undeclared; undeclared keep the
numeric comparator. Pure-numeric custom-mode projects never enter this branch.

### 2.7 File names inside a custom phase dir

No custom-aware renaming: everything uses the phase token as given/normalized.
- Scaffold: `padded = normalizePhaseName(phase)`; `${padded}-CONTEXT.md`, `-UAT.md`, `-VERIFICATION.md`
  (`commands.cts:3951`, `:3966`, `:3971`, `:3976`). Workflows: `{padded_phase}-CONTEXT.md`,
  `{padded_phase}-{NN}-PLAN.md`, `{padded_phase}-{plan}-SUMMARY.md`, `-SPEC.md`, `-REVIEWS.md`,
  `-DISCUSSION-LOG.md`, `-UI-SPEC.md`, `-EVAL-REVIEW.md`, `-RESEARCH.md`.
- `normalizePhaseName` (`:546-569`) returns a custom id **as-is** in most cases (`PRODUCT-BOUNDARY` →
  `PRODUCT-BOUNDARY`) → `PRODUCT-BOUNDARY-01-PLAN.md`, `PRODUCT-BOUNDARY-VERIFICATION.md`. Fixture
  (`tests/custom-phase-readers.test.cjs:104-108`): dir `A-2-boundary`, files `A-2-01-PLAN.md`,
  `A-2-01-SUMMARY.md`, `A-2-VERIFICATION.md`; `ZETA-01-SUMMARY.md` (`:52-54`).
  CAVEAT: it first strips a case-sensitive `^[A-Z][A-Z0-9_]*-(?=\d)` prefix, so `AUTH-101` → `101`,
  `A-2` → `02`. `padded_phase` in init JSON is `normalizePhaseName(phase_number)` (`init.cts:1183`, `:2209`, …),
  i.e. `02` for `A-2`; the tests nonetheless write `A-2-…` files (the scan below accepts both).
- Plan/summary discovery is by suffix (`*-PLAN.md`, `*-SUMMARY.md`, `plan-scan.cjs`), not by prefix.

### 2.8 STATE.md and JSON

- STATE.md: the id verbatim. Fixture (`tests/custom-phase-readers.test.cjs:79`):
  `---\ncurrent_phase: AUTH\nstatus: executing\n---\n…## Current Position\nPhase: AUTH (Boundary)\n`.
- `parsePhaseFromProse` (`phase-id.cts:2248-2310`) in custom mode: candidate =
  `str.trim().replace(/^Phase[ \t]+/i,'').split(/[ \t:]/,1)[0].replace(/\.$/,'')` (`:2257-2259`); it is the phase
  only if `customPhaseQuery` resolves it AND it is listed (ROADMAP/marker) or recorded (`:2263`), else the numeric
  `PHASE_PROSE_RE` = `/^\s*(?:Phase\s+)?(?:[A-Z][A-Z0-9_]*-)?(\d+[A-Z]?(?:\.\d+)*)\b/i` (`:2245`).
- Locator result (`phase-locator.cts:540-555`): `phase_number = parts.id` (custom id, e.g. `PRODUCT-BOUNDARY`),
  `phase_name = parts.slug` (e.g. `product-boundary`). init phase-op family carries `phase_number`,
  `padded_phase = normalizePhaseName(phase_number)`, `phase_dir`. init.manager rows `number` = custom id
  (heading scan with custom token, `init.cts:3089-3092`). Fixture: `planning.inspect` → `phase_id: 'PRODUCT-BOUNDARY'`
  (`tests/custom-phase-readers.test.cjs:91-97`). Phase key for maps: `phaseKeyFromToken` returns
  `String(token).toUpperCase()` for a custom query (`phase-id.cts:2150-2151`).
- smart-entry `detectVerifyFailed` (`smart-entry.cts:353-...`): sorts dir entries by custom owner id via
  `customPhaseQuery`/`customDirectoryOwner`, then `comparePhaseNum(..., directoryContext)`.

### 2.9 Milestones for custom projects

Nothing custom-specific: legacy `## vX.Y …` milestone headings (`MILESTONE_LEADING_VERSION_RE`,
`roadmap-parser.cts:674-676`). Membership: `getMilestonePhaseFilter` builds `customKeys` from ids scanned in the
milestone window (`phaseKeyFromToken`) and tests each dir with `phaseKeyFromDir(dir, conv, context)`
(`roadmap-parser.cts:3037-3041`; `phase-id.cts:2172-2181` → marker/owner id, uppercased).

---

## 3. Bracket ids (`phase_id_convention: "bracket"`)

### 3.1 Canonical model

Card (`gsd-core/references/phase-id-convention.md`, generated from `src/phase-id-card.cts`):
`[GSD.02] 05.03-01` = project GSD, milestone 02, phase 05, subphase 03, plan 01. Display `[PROJECT.MM] PP[.SS][-LL]`;
directory `PROJECT.MM-PP[.SS]-slug/`; "no 'Phase' word, no vX.Y" on human surfaces.

- `PhaseId = { project, milestone, phase, subphase?, plan? }` (`phase-id.cts:642-648`); `pad2` = parseInt then
  pad to 2 (`:650`).
- Canonical numeric width `BRACKET_CANONICAL_NUMERIC_SOURCE = '(?:[1-9]\d{2,}|\d{2})'` — exactly 2 digits, or 3+
  with no leading zero (`:150`). Applies to MM (`:238`), PP, SS. **Unpadded `[GSD.2]` / `GSD.2-05` is malformed**
  ("scopes nothing, bounds nothing, sections nothing, and is not a phase id", `:234-237`); over-padded `002` too.
- `parsePhaseId` (`:652-714`, strict, case-sensitive, round-trip canonicality):
  - display: `/^\[([A-Z][A-Z0-9_]*)\.(\d+)\]\s+(\d+)(?:\.(\d+))?(?:-(\d+))?$/` then require
    `renderPhaseId(parsed) === input` (rejects `[GSD.5] 5`, `[GSD.005] 05`, double space).
  - dir/token: `/^([A-Z][A-Z0-9_]*)\.(\d+)-(\d+)(?:\.(\d+))?(?:-(.+))?$/`; tail all-digits = plan, else slug;
    rebuild `${project}.${MM}-${PP}[.SS][-tail]` must equal input.
  - bare `05`, `02-04` → throw.
- `renderPhaseId` → `[${project}.${milestone}] ${phase}${.sub}${-plan}` (`:874-882`).
- `toDir(id, slug)` → `${project}.${milestone}-${phase}${.sub}-${slug}` (`:912-962`), slug via
  `generateSlugInternal(slug, null)` (untruncated), must be non-empty and not all-digit.
- Sentinels `SENTINEL_RANGES = [0, 999]` (`:966`): `[CODE.00]` backlog, `[CODE.999]` icebox; excluded from counts.
  `isSentinelPhaseId(x,'bracket')` folds case then reads MM from `^[A-Z][A-Z0-9_]*\.(MM)(?=-|$)` (`:977-1007`);
  an untagged bare token is sentinel only if its leading int is 999 (bare `0` is a real phase under bracket).
  Convention-blind dir variant `isSentinelPhaseDir` uses `/^[A-Z][A-Z0-9_]*\.(\d+)-\d/` (`:1040-1044`).

### 3.2 Case folding

Recognition is case-insensitive (every reader compiles `/i`), identity is case-sensitive uppercase: always
`foldBracketId(x) = String(x).toUpperCase()` before identity ops (`:272-280`). E.g. `### [gsd.999] 07:` is icebox.

### 3.3 ROADMAP heading grammar

Selected only when `convention === 'bracket'`; any other value compiles the base prefix byte-identically
(`phaseHeadingPrefixSrcFor`, `:385-404`).
- Intro: `(?:\[(CODE.MM)\][ \t]*(?:Phase\s+|(?=\d))|<base>)` where CODE.MM =
  `BRACKET_ID_SRC = '[A-Z][A-Z0-9_]*\.(?:[1-9]\d{2,}|\d{2})'` (`:247`, `bracketAltIntroSrcFor` `:359-363`),
  base = `(?:\[[^\]]{1,200}\]\s*)?Phase\s+` (any-bracket) or `Phase\s+` (label-only). Compiled `/i`.
- Full heading scan `buildPhaseHeadingScanRegex` (`:475-484`), flags `gim`:
  `^ {0,3}#{2,4}\s*<intro>(\d+[A-Z]?(?:\.\d+)*)(?:\s*\([^)\n]{0,200}\))?:\s*([^\n]+)`; group1 = bracket id
  (undefined if the legacy `Phase N:` alternative matched), group2 = phase token, group3 = title.
- Accepted heading shapes (`buildPhaseDeclarationScans`, `:505-534`):
  - `### [GSD.02] 05: Name` (also `[GSD.02]05:`, `[gsd.02] 05:`, `[GSD.02] 05 (tag): Name`, `[GSD.02] 05.03: Name`)
  - `### [GSD.02] Phase 05: Name`
  - `### Phase [GSD.02] 05: Name` — `^ {0,3}#{2,4}\s*Phase[ \t]+\[(ID)\][ \t]*(\d+[A-Z]?(?:\.\d+)*)(tag)?\s*:` (`:518`)
  - `### [GSD.02] 05 - Name` (dash/en/em dash, `###`/`####` only) —
    `^ {0,3}#{3,4}\s*\[(ID)\][ \t]*(\d+)(?=[A-Za-z]?[ \t]+[-–—][ \t])` (`:532`), declaration-count only.
  - legacy `### Phase 05:` still reads (bracketId undefined) in the migration window.
- Milestone heading vs phase heading: a bracket followed by digits+colon is a phase; bracket followed by a name is a
  milestone (`## [GSD.02] Foundation`). `BRACKET_PHASE_TAIL_RE` (`roadmap-parser.cts:472-475`) = intro +
  `[\w][\w.-]*(?:\s*\([^)\n]{0,200}\))?\s*:`; `isBracketMilestoneBoundary` (`:502-514`), level ≤ 3.
- Opt-in cost: on bracket repos `### [RFC.2119] 5:`, `### [ADR.612] 3:` are phases
  (docs/reference/bracket-phase-ids.md, last paragraph).

### 3.4 Checklist bullets

- Reader shared with writers, `parsePhaseChecklistLine` (`:420-444`):
  `^\uFEFF?[ \t]*[-*][ \t]{1,4}\[([ xX])\][ \t]*(?:(?:\*\*|__)[ \t]*)?<intro>(\d+[A-Z]?(?:\.\d+)*)(?:\s*\([^)\n]{0,200}\))?(?=[:\s])`
  flags `im`; returns `{checked, bracketId, phaseToken}`.
  Matches `- [ ] **[GSD.02] 05: Real work**`, `- [x] [GSD.02] Phase 05: X`.
- Declaration scans (allocation/counting, `:509-529`), bullet = `^[ \t]*(?:-|\d+[.)])[ \t]*` (numbered lists too):
  - `- [ ] **[GSD.02] 05…` / `- [ ] Phase 05…` : checkbox `\[(?!ID\])[^\]]{0,200}\][ \t]*`, then `\*{0,2}`, label,
    tail `(\d+)(?=[A-Za-z]?(?:[:.\s*]|$))`.
  - `- [ ] Phase [GSD.02] 07:` (word-first twin).
  - checkbox-less `- [GSD.02] 05: X` / `- **[GSD.02] 05**` / `- [GSD.02] 05 - X`: needs `:`, bold close/EOL, or a
    dash separator.
- Writer (`phase.cts:1606`): `- [ ] **${label}: ${description}**` with label = `renderPhaseId(...)`,
  i.e. `- [ ] **[GSD.02] 05: Name**`.

### 3.5 Directory grammar

- `BRACKET_DIR_PREFIX_SRC = '[A-Z][A-Z0-9_]*\.(?:[1-9]\d{2,}|\d{2})-'` (`:289`).
- `BRACKET_DIR_TOKEN_RE = /^<prefix>(\d+(?:\.\d+)?)(?=-|$)/i` (`:295`) — token = `PP[.SS]`, one sub-level only, no
  letter suffix. `GSD.02-12A-hotfix`, `GSD.2-05-x`, `GSD.002-01`, `GSD.02-05.03.07-x` are not bracket dirs.
- `BRACKET_QUALIFIED_KEY_RE = /^([A-Z][A-Z0-9_]*)\.(MM)-(\d+(?:\.\d+)?)(?=-|$)/i` (`:301-303`).
- Validator `BRACKET_PHASE_DIR_RE = /^(?:<prefix>)\d+(?:\.\d+)?(?:-[\w-]+)?$/i` (`validate.cts:116-119`; W005
  reports non-matching names under bracket).
- Read-tolerant token source `BRACKET_PHASE_TOKEN_SOURCE` (`:193-198`) is wider (letter suffix, `-LL` plan) and is
  not the identity grammar; `parsePhaseId` arbitrates.
- `extractPhaseToken(dir, 'bracket')` → `BRACKET_DIR_TOKEN_RE` group 1 (`:1244-1250`); fallback to legacy
  segmentation if it does not match. Without the convention argument a bracket dir is NOT recognized
  (`P0.3-2` ambiguity, `:1231-1243`).
- Examples: `GSD.02-05-real-work` → token `05`; `GSD.02-04.01-deep-slice` → `04.01`;
  `GSD.01-14-2026-photos` → `14` (year slug word not absorbed).
- Locator display split (`phase-locator.cts:537-555`): `phase_number = extractPhaseToken(match,'bracket')`
  (`05`), `phase_name` = remainder after `${project}.${milestone}-${PP[.SS]}-` (the slug).

### 3.6 Decimal phases

Only one dotted level: `[GSD.02] 05.03` / `GSD.02-05.03-slug`; each level canonical width (`05.3` malformed).
Deeper (`02.01.01`) and letter suffixes (`02a`) are unrepresentable (bracket-phase-ids.md; migration refuses).
`isBracketPhaseTokenRepresentable` (`:885-896`).

### 3.7 Qualified key and matching

- `bracketQualifiedKey(s,'bracket')` (`:1672-1683`) → `${CODE_UPPER}.${parseInt(MM)}-${PP ints joined '.'}`,
  e.g. `GSD.02-05-x` → `GSD.2-5`; `GSD.02-05.03-x` → `GSD.2-5.3`. Unqualified input → null. Padding-insensitive.
- `phaseTokenMatches(dir, q, 'bracket')` (`:1691-1709`): qualified query → equal qualified keys, final answer;
  else bracket token equality (case-insensitive), then legacy token reads.
- `matchPhaseDirs` with an active `{project, milestone}` context (`:2085-2090`): a bare query `05` first tries
  `${project}.${milestone}-05`; if absent only non-bracket (legacy-named) dirs remain candidates — other milestones'
  `GSD.01-05-*` can never win.
- Ordering: directory lists sort with `comparePhaseNum` without bracket awareness (`phase-locator.cts:810`); for
  bracket names that falls to `String.localeCompare` (`phase-id.cts:1142`) — lexicographic `GSD.02-05` < `GSD.02-06`
  (works because of canonical padding). ROADMAP order is heading order.

### 3.8 File names inside a bracket dir

- Normal (scaffolded) layout is **unqualified**: `05-CONTEXT.md`, `05-01-PLAN.md`, `05-01-SUMMARY.md`,
  `05-VERIFICATION.md`, `05-UAT.md` (ADR-612 table: plan file `05.03-01-PLAN.md`, "milestone in dir prefix, not
  filename"; `commands.cts:3951-3976`; fixture note `tests/adr-612-bracket-phase-counting.test.cjs:76-96`).
- A qualified stem `GSD.02-05-VERIFICATION.md` is tolerated (`tests/adr-612-bracket-read-tolerance.test.cjs`) and
  compared on the qualified key (see §4). An M-NN stem (`02-01-VERIFICATION.md` in `GSD.02-01-one`) is excluded.
- Migration renames artifacts to the new unqualified token (`03-VERIFICATION.md` → `01-VERIFICATION.md`,
  `03-01-PLAN.md` → `01-01-PLAN.md`; `computeArtifactRenames`, `roadmap-upgrade.cts:767-…`, via
  `phaseArtifactTokenSpan`).

### 3.9 STATE.md and JSON

- STATE.md identity fields stay **bare**: "Identity-bearing fields such as Current Phase and the Current Position
  Phase row stay bare … only descriptive text uses this renderer" (`state.cts:81-86`). So `current_phase: 05`,
  `**Phase:** 05` (fixture `tests/adr-612-bracket-phase-counting.test.cjs:33-45`: `milestone: v2.0`, `**Phase:** 05`).
- Descriptive fields get `[GSD.02] 05` via `phaseDisplayFor` (`state.cts:87-104`) using the active milestone from
  `getMilestoneInfo` → `renderBracketPhaseDisplay(version, phase, project)`: `Last Activity Description` =
  `[GSD.02] 05 execution started`, `Current focus` = `[GSD.02] 05 — <name>` (`state.cts:6421-6437`).
- `renderBracketPhaseDisplay` (`phase-id-display.cts:48-63`): milestone token from `v2.0`/`2.1`/`2` → major only,
  padded (`milestoneToken`, `:28-34`); phase `5` → `05`.
- JSON: init.manager rows `number: "05"` plus `display_id: "[GSD.02] 05"` when the heading parses canonically
  (`init.cts:3097-3109`, `:3239-3242`); unpadded `[CK.02] 1:` gets no display_id (`:3305-3311`).
  progress/stats expose `display_id` and keep bare `number` (`roadmap.cts:140-167`). `roadmap analyze` phases use
  the bare token. init phase-op: `phase_number: "05"`, `padded_phase: "05"` (from the locator, §3.5).
  smart-entry resolves STATE's bare token against the active bracket milestone via `resolvePhaseDirectoryLookup`.

### 3.10 `roadmap upgrade --convention bracket`

Router: `roadmap-command-router.cts:299-305` (accepts `milestone-prefixed` or `bracket`). Dry-run by default,
`--apply` writes; refuses a dirty tracked tree; surgical rollback (ADR-612 Decision 7).
Preconditions: valid `project_code` (`roadmap-upgrade.cts:1320-1327`); each legacy heading's milestone from its
`## vN.M` section (`MILESTONE_HEADING_RE = /^##\s+(?:\[[^\]]{1,200}\]\s+|Roadmap\s+|[✅🚧]\s*)?v(\d+)\.(\d+)(?:\s|:)/iu`,
`:123`) or, single-section only, STATE.md `^milestone:\s*v?(\d+)` (`:1393-1420`); else refuse.
Mapping (`assignBracketTokens`, `:600-669`):
- M-NN `2-01` → `[CODE.02] 01`, `2-04-01` → `[CODE.02] 04.01` (milestone and integers preserved).
- legacy `Phase N` → **renumbered**: per-milestone counter from 01 in document order, skipping M-NN reservations
  (legacy `2.1` becomes a plain counter value, not a subphase). Sentinels 999.x/0.x go to `[CODE.999]`/`[CODE.00]`.
Writes:
- ROADMAP phase heading → `${hashes} [${code}.${MM}] ${token}${tag}:${tail}` (`:1771-1782`); the word `Phase` is
  dropped. Checklist bullet `- [ ] **Phase 1:** Alpha` → `- [ ] **[GSD.01] 01:** Alpha` (`:2003-2010`).
  Milestone headings (`## v1.0 — Foundation`) are left unchanged.
- Directories → `toDir`: `buildBracketDirName` (`:1101-1126`).
- STATE.md / PROJECT.md: only `Phase <token>:` labels (capital P, colon right after the token;
  `CROSS_REF_LABEL_RE`, `:1136-1139`) rewritten to `[CODE.MM] PP:` when exactly one mapping matches
  (`computeBracketCrossRefs`, `:1171-1226`). `Phase: 1 (Alpha)` (the Current Position row) is NOT a label and is
  not rewritten. STATE.md frontmatter resyncs from the body.
- config.json `phase_id_convention = "bracket"` (`:2622`).

Before → after (fixture `tests/fixtures/roadmap-upgrade-bracket/legacy-multi-milestone`, config
`{"project_code":"GSD","phase_id_convention":null}`; expectations `tests/roadmap-upgrade-bracket.test.cjs:235-251`,
`:4266-4294`):

```text
ROADMAP before                    ROADMAP after
## v1.0 — Foundation              ## v1.0 — Foundation
### Phase 1: Alpha                ### [GSD.01] 01: Alpha
- [ ] **Phase 1:** Alpha          - [ ] **[GSD.01] 01:** Alpha
### Phase 2.1: Beta               ### [GSD.01] 02: Beta
- [ ] **Phase 2.1:** Beta         - [ ] **[GSD.01] 02:** Beta
## v2.0 — Scale                   ## v2.0 — Scale
### Phase 3: Gamma                ### [GSD.02] 01: Gamma
- [x] Phase 3: Gamma              - [x] [GSD.02] 01: Gamma

dirs: 01-alpha → GSD.01-01-alpha; 02.1-beta → GSD.01-02-beta; 03-gamma → GSD.02-01-gamma
STATE.md body: "Stopped at: Phase 1: Alpha review, Phase 2.1: Beta." / "Next: Phase 3: Gamma"
           →   "Stopped at: [GSD.01] 01: Alpha review, [GSD.01] 02: Beta." / "Next: [GSD.02] 01: Gamma"
PROJECT.md: "Phase 3: Gamma ships last." → "[GSD.02] 01: Gamma ships last."
```
M-NN fixture: `GSD-02-01-foundation` → `GSD.02-01-foundation`, `GSD-02-04-01-deep-slice` → `GSD.02-04.01-deep-slice`,
heading → `### [GSD.02] 04.01: Deep slice` (`:253-268`). Single-milestone `HQ` fixture (STATE `milestone: v1.0`, no
`## vN.M`): dirs `HQ.01-01-intake`, `HQ.01-02-delivery`; bullets `- [ ] [HQ.01] 01: Intake` (`:270-295`).

---

## 4. Phase-scoped report check

### 4.1 `isPhaseArtifact` (`phase-id.cts:1432-1487`), verbatim logic

```ts
function isPhaseArtifact(fileName, phaseDirName, convention?) {
  if (convention === 'bracket') {
    const bracketDir = phaseDirName.match(BRACKET_DIR_TOKEN_RE);          // dir is well-formed bracket
    if (bracketDir) {
      const fileKey = bracketQualifiedKey(fileName, convention);           // file has qualified stem?
      if (fileKey !== null) {
        const dirKey = bracketQualifiedKey(phaseDirName, convention);
        if (dirKey !== null) return fileKey === dirKey || fileKey.startsWith(`${dirKey}.`);
      }
      return matchesPhaseTokenCandidates(fileName, [bracketDir[1]]);       // unqualified: compare on PP[.SS]
    }
  }
  const { tokenSegments, firstLetterPrefixed } = derivePhaseTokenSegments(phaseDirName);
  if (tokenSegments.length === 0) return true;                             // FAIL-SAFE: no dir token → include
  const literalToken = extractPhaseToken(phaseDirName);
  const strippedDir = stripProjectCodePrefix(phaseDirName);
  const strippedToken = strippedDir !== phaseDirName ? extractPhaseToken(strippedDir) : literalToken;
  const leadingRunMatch = strippedDir.match(LEADING_DIGIT_RUN_RE);         // /^(\d+)(?:-|$)/
  const rawCandidates = [literalToken, strippedToken, leadingRunMatch?.[1]].filter(Boolean);
  if (matchesPhaseTokenCandidates(fileName, rawCandidates)) return true;
  if (firstLetterPrefixed) return true;                                    // ambiguity fail-safe
  return false;
}
```
Helpers:
- `expandPhaseTokenCandidates` (`:1497-1510`): each candidate as-is, `normalizePhaseName(c)`, and de-padded
  (`String(Number(c))` if all digits); all uppercased.
- `matchesPhaseTokenCandidates` (`:1512-1520`): match if `fileName.toUpperCase()` starts with `cand + '-'`,
  `cand + '.'` or `cand + '_'` (`matchPhaseTokenCandidateSpan`, `:1522-1555`); otherwise **FIX 2**: true iff the
  filename itself derives zero token segments (bare `VERIFICATION.md`, `UAT.md`, or any name whose first
  `-`-segment is neither digit-led nor `[A-Za-z]{1,3}\d…`).
- `derivePhaseTokenSegments` (`:1177-1225`): strip `^([A-Z][A-Z0-9_]*)-(\d.*)` (case-insensitive) as code prefix;
  split rest on `-`; first segment must start with a digit, or `[A-Za-z]{1,3}\d` (sets `firstLetterPrefixed`);
  continuation segments must be `\d{2}(?!\d)` (or any digit-led when letter-prefixed).
- `scopeToPhase(files, dir, conv) = files.filter(f => isPhaseArtifact(f, dir, conv))` (`:1656-1658`); an empty result
  is a real answer (no unfiltered fallback).

Consequences:
- Bracket dir WITH convention: `GSD.02-05-x` admits `05-VERIFICATION.md`, `5-…`, `05.1-CONTEXT.md`,
  `GSD.02-05-VERIFICATION.md`, `GSD.02-05.1-…`, bare `VERIFICATION.md`; rejects `03-VERIFICATION.md`,
  `GSD.01-05-VERIFICATION.md`, `02-01-VERIFICATION.md`. Note `05-01-PLAN.md` matches (`05-` prefix).
- Bracket dir WITHOUT convention: `GSD.02-…` (code ≥3 letters) → zero segments → include everything; short code
  like `A1.02-…` → `firstLetterPrefixed` → include everything (`:1389-1395`).
- Custom dirs: no custom branch. `CCM-PRODUCT-BOUNDARY-x` / `PRODUCT-BOUNDARY-x` → first segment not digit-led
  → include everything. `A-2-boundary` → code-prefix strip `A-` → candidates `A-2`, `2`, `02` (so `A-2-…` and
  `02-…` both count). Digit-led `2FA-login` → candidate `2FA`/`02FA`.

### 4.2 Call sites (who threads the convention)

- `resolvePhaseArtifactFile(entries, bareName, options)` (`verification.cts:1693-1726`):
  candidates = `entries.filter(f => f.endsWith('-' + bareName)).sort()`; if `options.phaseToken`: return
  `${token}-${bareName}` for token in `{phaseToken, normalizePhaseName(phaseToken)}` if present; else
  `scoped = options.phaseDirName ? scopeToPhase(candidates, options.phaseDirName, options.convention) : candidates`,
  return `scoped[0]`; else if `options.allowBare` and `bareName` present → `bareName`; else null.
  `resolveVerificationFile` = `resolvePhaseArtifactFile(entries,'VERIFICATION.md',opts)` (`:1747-1752`); UAT
  sibling likewise. Convention reaches it via `deps.convention` (`verification.cts:2230`).
- `getPhaseFileStats` (`core-utils.cts:353`): `scopeToPhase(files, path.basename(phaseDir))` — **no convention**;
  `hasResearch`/`hasContext`/`hasVerification`/`hasReviews` from the scoped list (`:355-363`).
- roadmap analyze helper (`roadmap.cts:176`): `scopeToPhase(phaseFiles, path.basename(phaseDir), convention)` —
  **threads** convention; hasContext/hasResearch; plan/summary counts stay unscoped (`:170-175`).
- `selectPhaseUatFiles` (`uat.cts:125-127`): `scopeToPhase(files.filter(f => f.includes('-UAT') && f.endsWith('.md')), phaseDirName)` — no convention.
- Also threaded: `planning-snapshot.cts:965`, `state.cts:7174-7178` (validate S006/S007). Convention-less:
  `audit.cts:1047`, `:1130`, `uat-predicate.cts:592-599`, `phase.cts:6929`, `gap-checker.cts:458`,
  `init.cts:290`, `:661`, `:898`, `:1458`, `:2546`, `:3188`, `:4092`, `gate-context-drift.cts:122`, `uat.cts:294`.
  docs/reference/bracket-phase-ids.md acknowledges those keep include-everything on bracket dirs.

---

## 5. Milestone scoping

- Bracket `MM` **is the milestone's major version**: `getMilestoneFromPhaseId(id,'bracket')` reads MM from the
  folded `{CODE}.{MM}` prefix and returns `v${parseInt(MM)}.0`, null for sentinels (`phase-id.cts:579-585`; ADR
  ratified `vN.0`). `renderBracketPhaseDisplay` maps STATE `milestone: v2.1` → `02` (minor dropped).
- Finding the active milestone section (`extractCurrentMilestoneScoped`, `roadmap-parser.cts:1638`): STATE.md
  `milestone:` version → `locateMilestoneHeadings(content, version)` = level 1-3 non-`Phase` headings whose
  text LEADS with the version, allowing filler incl. a `[...]` bracket (`MILESTONE_LEADING_FILLER`,
  `:673-676`), so `## [GSD.02] v2.0 — Foundation` works. If none and convention is bracket,
  `bracketFallbackHeadingMatches` (`:1450-1477`): parse `^v(\d+)` from the version, then level ≤ 3 headings whose
  text starts with `bracketMilestoneIntroSrcFor(int)` = `\[[A-Z][A-Z0-9_]*\.${pad2(int)}\]` (`/i`;
  `phase-id.cts:266-268`) → `## [GSD.02] Foundation` is the v2.x section. Selection prefers non-closed headings
  (`selectActiveMilestoneHeading`, `:1488-1494`).
- Section end (bracket): next level-≤-own heading that is a versioned/emoji milestone heading
  (`computeMilestoneSectionEnd`, `:576-598`) or a bracket milestone boundary for a DIFFERENT id
  (`isBracketMilestoneBoundary`, `:502-514`; same-id headings like `## [GSD.02] Foundation (Phase Details)` continue).
- Membership on disk (`getMilestonePhaseFilter`, `:2874-…`): `scanMilestonePhaseIdSets` (`:1235-1293`) collects
  heading tokens plus `qualifiedIds` `${bracketId}-${token}` (non-sentinel); dirs match by
  `phaseTokenMatches(dir, qualified, 'bracket')` (`:3058-3060`), falling back to legacy checks for legacy-named
  dirs. Bracket checklist bullets are not in this scan (its bullet pattern is `Phase\s+…`, `:2359-2363`).
- Custom: legacy `## vX.Y` headings only; see §2.9.

---

## 6. Test fixtures

- Custom: `tests/custom-phase-readers.test.cjs`, `tests/custom-phase-readers.process.test.cjs`,
  `tests/custom-phase-identity-boundaries.test.cjs`, `tests/custom-phase-review-round7.test.cjs`; helpers
  `tests/helpers.cjs:1629-1659` (`createCustomPhaseProject`, `addCustomPhase`, `seedCustomPhaseDirectory`).
- Bracket: `tests/adr-612-bracket-*.test.cjs` (grammar, heading-selection, phase-counting, read-tolerance,
  write-path, write-parity, phase-remove, coherence, display/roundtrip/selection property tests),
  `tests/roadmap-upgrade-bracket.test.cjs`, fixture trees `tests/fixtures/roadmap-upgrade-bracket/{legacy-multi-milestone,mnn-multi-milestone,mnn-legacy-reservation,project-prefixed-single-milestone}/planning/`.

Custom (helpers.cjs:1629-1659 + custom-phase-readers.test.cjs:91-108), verbatim pieces:
```text
.planning/config.json   {"phase_naming":"custom","project_code":null}
.planning/ROADMAP.md    # Roadmap\n## Milestone v1.0: Test\n## Phases\n- [ ] Phase A-2: Custom\n- [ ] Phase 2: Numeric\n
                        ### Phase A-2: Custom\n**Requirements:** REQ-01\n### Phase 2: Numeric\n**Requirements:** REQ-02\n
.planning/phases/A-2-boundary/.phase-id        A-2
.planning/phases/A-2-boundary/A-2-01-PLAN.md   ---\nphase: A-2\nplan: 01\n---
.planning/phases/A-2-boundary/A-2-01-SUMMARY.md, A-2-VERIFICATION.md
.planning/phases/2-boundary/.phase-id          2
STATE.md                ---\ncurrent_phase: AUTH\nstatus: executing\n---\n# State\n\n## Current Position\nPhase: AUTH (Boundary)\n
```
(addCustomPhase dir = `${projectCode ? projectCode + '-' : ''}${id}-${slug}`; seedCustomPhaseDirectory also appends
`### Phase ${id}: ${title}` to ROADMAP and writes `.phase-id`.)

Bracket (`tests/adr-612-bracket-read-tolerance.test.cjs:57-72` and phase-counting `:33-45`, `:189-201`):
```text
config.json  {"phase_id_convention":"bracket"}          (write paths additionally need "project_code":"GSD")
ROADMAP.md
# Roadmap

## [GSD.02] v2.0 — Foundation

- [x] **[GSD.02] 01: Setup**
- [ ] **[GSD.02] 05: Real work**
- [ ] **[GSD.02] 06: Follow-up**

### [GSD.02] 01: Setup
**Goal:** Lay the groundwork

### [GSD.02] 05: Real work
**Goal:** Build the thing
...
STATE.md     ---\ngsd_state_version: 1.0\nmilestone: v2.0\nmilestone_name: Expansion\nstatus: executing\n---\n\n# Project State\n\n**Phase:** 05\n
phases/      GSD.02-01-setup/ (01-01-x-PLAN.md, 01-01-x-SUMMARY.md, 01-VERIFICATION.md), GSD.02-05-real-work/
```
Name-only milestone heading variant (`:463-484`): `## [GSD.02] Foundation` with STATE `milestone: v2.0` still scopes
(3 phases counted from the ROADMAP, not the dir count). Sentinel examples: `### [GSD.00] 02: Pre-milestone`,
`### [GSD.02] 999: Late work` (`:260-311`).

---

## 7. Implementation notes for a Rust reader (inferred, not upstream text)

- Gate bracket parsing strictly on `phase_id_convention == "bracket"` (exact case) from project/ws `config.json`
  only; gate custom on `phase_naming.to_lowercase() == "custom"`.
- Bracket: heading → (bracket_id folded upper, token); identity key `CODE.int(MM)-int(PP)[.int(SS)]`; reject
  non-canonical widths for identity; dirs via `BRACKET_DIR_TOKEN_RE`; files unqualified `PP-…` or qualified
  `CODE.MM-PP-…`; STATE current_phase is the bare token resolved against STATE `milestone:` major.
- Custom: read every `.planning/phases/*/.phase-id` (≤1 KiB, trimmed) and archive roots; ids from
  `### Phase <id>:` headings; dir owner = marker id else longest `<id>-` prefix (after optional `CODE-`);
  order = ROADMAP heading order; files prefixed by the id (or `normalizePhaseName(id)`); STATE current_phase = id.
