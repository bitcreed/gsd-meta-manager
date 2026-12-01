# gsdmm phase-identity footprint (input for Phase 40 planning)

Repo: /home/blk/projects/rust/gsd-meta-manager @ 5ef72d9e (working tree, read-only survey 2026-12-01).
Upstream refs: installed gsd-core 1.24.0 (`~/.claude/gsd-core/VERSION`); checkout
`~/projects/node/gsd-core` is at 220006fd3 (v1.23.0-95), so upstream line numbers below are that
checkout's and must be re-measured against the v1.24.0 tag.

Legend: **ABSTAIN** = non-numeric id silently skipped/None; **MIS** = mis-parses (wrong id, not skip);
**STR** = already string-keyed, works for any id if the producer feeds it one.

---

## 0. Root cause in one paragraph

Identity is `String` everywhere it is *stored* (`RoadmapPhase.number`, map keys, owner `phase`),
but every *recognizer* only admits a token that starts with a digit (optionally behind a
`[A-Za-z]{1,4}-` code), and every *comparison/order* goes through `PhaseNum::parse` (digits, dots,
one `-NN`). So: `### Phase PRODUCT-BOUNDARY:` fails `PHASE_ID` (roadmap_md.rs:58, needs `[0-9]`
after the optional 1-4 letter code; `PRODUCT-` is 7 letters, `BOUNDARY` has no digit) and
`### [GSD.02] 05:` fails every heading regex because they require the literal `Phase ` after the
hashes (roadmap_md.rs:991-999). The phase never enters `state.phases`, so it has no disk inference,
no marker, no route, no inbox phase. Everything downstream inherits the skip.

---

## 1. Types that carry a phase identity

### 1a. Core identity
| Type / field | Where | Holds | Produced | Compared / sorted |
|---|---|---|---|---|
| `PhaseNum {major:u32, sub:Option<u32>, decimals:Vec<u32>}` | state_reader/phase_num.rs:64-69 | numeric id; derived `Ord` = field order (`3 < 3.1 < 3-01 < 3-02 < 4`) | `PhaseNum::parse` :82-101 (None for anything non-numeric), `From<u32>` :136-144 | derived `Ord/Eq/Hash`; `PartialEq<u32>` :148-152; `Display` :156-167 (unpadded, `-NN` padded); `padded()` :120-131 |
| `PhaseIdConvention {Legacy, MilestonePrefixed}` | phase_num.rs:39-56 | scanner gate only | `from_config_value` :51-56 (only exact `milestone-prefixed`; `bracket` -> Legacy, pinned by test :274-293) | n/a |
| `phase_key(&str)->String` | phase_num.rs:169-174 | canonical numeric spelling, else raw trimmed text (case-sensitive) | — | `same_phase` :177-179 = `phase_key(a)==phase_key(b)` |

### 1b. state_reader/mod.rs `ProjectState` (:50-291)
| Field | Line | Type | Notes |
|---|---|---|---|
| `current_phase` | :52 | String label (`Phase {n}` / name / `Phase {completed+1}`) | built :1045-1069 |
| `current_phase_name` | :55 | String | display |
| `phases`, `planned_phases`, `shipped_phases` | :65,:81,:91 | `Vec<RoadmapPhase>` | roadmap_md parsers :1117-1119 |
| `phase_goals` | :102 | `HashMap<String /*phase_key*/, Untrusted>` | roadmap_md :1201 |
| `phase_disk_statuses` | :113 | `HashMap<String /*roadmap first-seen spelling*/, DiskInference>` | loop :1142-1178 |
| `current_phase_status` | :121 | `Option<DiskInference>` | first `< Executed` phase :1170-1189 |
| `current_phase_number` | :135 | `Option<PhaseNum>` (disk frontier) | `PhaseNum::parse(&phase.number)` :1173, :1185 — **ABSTAIN** |
| `state_md_phase_number` | :144 | `Option<PhaseNum>` | `fm.current_phase ... PhaseNum::parse` :1028-1031 — **ABSTAIN** |
| `deferred_verification_phases` | :218 | `Vec<String>` (raw table cells) | state_md.rs:255 |
| `stale_handoff` | :175 | `Option<StaleHandoff{phase,state_phase: Option<PhaseNum>}>` :667-675 | :1246-1251 |
| `phase_id_convention` | :290 | `PhaseIdConvention` | :1113-1114 |
| `milestones` | :71 | `Vec<RoadmapMilestone>` | see below |
Methods: `roadmap_phase(id)` :303-307 (`same_phase` over `phases`); `disk_status_for` :315-320
(exact key, then via roadmap_phase); `active_phase_number()->PhaseNum` :382-389 =
`max(state_md, frontier)` else **`PhaseNum::from(completed_phases + 1)`** :387; `roadmap_entries`
:431-439 (dedupe by `phase_key`); `in_current_milestone` :445-451; `phase_progress` :461-482;
`phase_marker` :487-494. `PhaseMarker::decide` :572-588 compares
`PhaseNum::parse(phase_number) == Some(active)` :581 — a custom row is **never Current**.
`phase_is_done` :601-612 and `phase_plan_counts` :637-648 use exact `disk_statuses.get(&number)` (STR).
`HandoffFile.phase: Option<PhaseNum>` :691; `handoff_phase` :709-719 (extract_phase_id+PhaseNum) **ABSTAIN**;
`handoff_staleness` :848-865 orders `PhaseNum < PhaseNum` (R1 PhaseBehind).

### 1c. roadmap_md.rs
- `RoadmapPhase {number: String, name, description, completed, total_plans, completed_plans, depends_on: Vec<String>}` :7-26. `number` = first-seen spelling; merged by `phase_key` in `merge_duplicate_phases` :686-730 (:691).
- `RoadmapMilestone {label, first: Option<PhaseNum>, last: Option<PhaseNum>, scoped_phases: Vec<String /*phase_key*/>, in_progress}` :1702-1718. `strict_range_contains`/`range_contains` :1722-1738 (PhaseNum only; `p.major()==last.major()` decimal rule :1734); `contains` :1741-1743 falls back to `scoped_phases` (STR, works for custom if heading scope collects it); `milestone_index_of` :1752-1762.
- `declared_phase_count` :1887-1894: `last.major() - first.major() + 1`.

### 1d. disk_status.rs
- `DiskInference` :496+ — no phase id field itself; keyed externally by `RoadmapPhase.number`.
- `PlanTokens{id}` :255-259, `label()` :269-278 uses `plan_index` -> `phase.padded()`.
- `plan_index(stem)->Option<(PhaseNum,u32)>` :716-721 (splitn(3,'-'), first segment must parse) — **ABSTAIN** for custom stems (`PRODUCT-BOUNDARY-01`); pairing falls back to exact stem (:1415-1430).
- `plan_indices: HashMap<(PhaseNum,u32),Vec<String>>` :1144; `plan_id_order` :1544-1548.
- `DirSelection {One, Ambiguous, Missing}` :1860-1867.
- `TokenSegments{prefix, segments, first_letter_prefixed}` :1686-1729 (port of upstream `derivePhaseTokenSegments`).

### 1e. workstreams.rs
- `MilestoneClaim {phase: Option<PhaseNum>, updated_at}` :48-54 (milestone.lock) **ABSTAIN**.
- `live_claim_phase` :103-115, `real_unfinished_phase` :141-153 (`Reverse(PhaseNum::parse(..)?)` — custom phases skipped), `focus_phase_number` :175-184 (falls back to `active_phase_number`), `focus_phase` :188-194, `focus_inference` :198-205.
- `scoped_phase_key(ws, number)` :220-226 = `phase_key` or `<ws>/<phase_key>` (STR).
- `ScopedPhase<'a>{workstream, owner, phase}` :238-249, `key()` :247.

### 1f. owner_items (inbox)
- `AuditFile.phase/phase_dir: String` mod.rs:172-173 — phase = `dir_token(dir)` (scan.rs:270).
- `ContextFile.phase/phase_dir` mod.rs:363-364 (context.rs:444 `dir_token`).
- `HandoffRecord.phase/phase_dir` handoff.rs:64,:80-81; `phase_token` handoff.rs:131-142 keeps only `is_command_token` values.
- `RunCommand{verb, phase: Option<String>, workstream}` mod.rs:509-513; `Display` :515-528 spells `/gsd-verify-work {phase}`, `/gsd-plan-phase {phase} --gaps`.
- `OwnerGroup.phase/phase_name: String` mod.rs:538-539; `ClosesAfter.phases_open/not_built: Vec<String>` mod.rs:600-602.
- Sort keys: gate.rs `order_key` :17-20 `(is_none, Option<PhaseNum>, text)`; rules.rs `sort_key` :273-288 same shape; triage.rs :112, :204 by `phase_key` text; rules.rs `same_phase_token` :302-304; rules.rs :1152 `fix_phases` keyed `(ws, phase_key)`.
- `dir_token(name)` scan.rs:38-54: leading digits + optional letter + `.N` tails; **returns the WHOLE name when it does not start with a digit** (custom `CCM-PRODUCT-BOUNDARY-slug`, bracket `GSD.02-05-slug`) and **MIS** for M-NN (`03-01-alpha` -> `03`).
- `current_phase_dirs` scan.rs:143-160: dir kept only if `same_phase(roadmap.number, dir_token)` && in current milestone.
- `select_phase_report` (disk_status.rs:903-933) and `upstream_is_phase_artifact` (:1783-1834) — see §2d.

### 1g. agents
- waves.rs `PlanRef{phase: PhaseNum, plan: u32}` :45-48; `label()` :78-80 (`padded()`); `from_id` :86-92 (gated by `plan_id_re` :53-56 `^[0-9]+(\.[0-9]+)?(-[0-9]+)?$`); `from_stem` :95-98. Attribution regexes :59-74 (`plan (\S+) of phase (\S+)`, `plans? (\d+(\.\d+)?-\d+)`, commit scope `[a-z]+\((\d+(\.\d+)?-\d+)\):`) — numeric-only.
- `AgentView.active_phase: Option<PhaseNum>` :169; vote over `BTreeMap<&PhaseNum,u32>` :411-427, fallback `state.active_phase_number()` :426; `disk_for` :296-308 (`phase.padded()` + `same_phase`); `worktree_plans_for` :572-578 (`phase_key`); `unmerged_in_phase` :624-634 (`PhaseNum::parse(key)` else 0); summary form uses `PhaseNum::padded` :758.
- fixers.rs `FixerEstimate.phase: Option<PhaseNum>` :66; `fix\((\d+(?:\.\d+)?)...\):` :77; `(?i)\bphase (\d+(?:\.\d+)?)\b` :103; `finding_ids` :113; `fixer_phase` :139-150; `is_code_review_name` :172-175; vote `BTreeMap<&PhaseNum,u32>` :318-319; `find_phase_dir(.., &phase.padded())` :353.
- agents/mod.rs `phase_dirs: HashMap<(Option<String>, PhaseNum), Option<PathBuf>>` :455, `find_phase_dir(&main_scope, &plan.phase.padded())` :508.
- workstream_scope.rs :103-105 `find_phase_dir(.., &plan.phase.padded())`.
- worktree_phases.rs `WorktreePhase{id: String,..}` :55; `split_dir` :70-74 (`split_once('-')` + `PhaseNum::parse(id)?`) — **ABSTAIN** custom, **MIS** M-NN (`03-01-alpha` -> id `03`, slug `01-alpha`); `main_keys` :76-92; detection `Vec<(PhaseNum, WorktreePhase)>` :161-190.
- worktree_plans.rs `WorktreePlans{key: String /*phase_key*/, phase_dir,..}` :41-66; `main_plan_keys` :73-92; `by_key: BTreeMap<PhaseNum, ..>` :153-175 (PhaseNum gate :167).
- unmerged.rs `phase_keys` :130-140 via `summary_plan` -> `UnmergedKey::Plan(PlanRef)` (numeric only).
- worktrees.rs `plan_id_re` :250 `^[0-9]+[A-Z]?(\.[0-9]+)*(-[0-9]+)?$` (branch plan grammar).

### 1h. archive.rs
- `PhaseArchive{number: PhaseNum, name, display_name, files}` :50-55; `parse_phase_dir` :596-620: `splitn(2,'-')` + `PhaseNum::parse(parts[0])?` — **ABSTAIN** custom/bracket, **MIS** M-NN; `display_name = "Phase {padded}: {title}"` :620; sort `a.number.cmp(&b.number)` :586.

### 1i. driver / router / driverctl
- router.rs: identity is `&str target_phase` throughout. `decide(state, target_phase)` :945-1012; `roadmap_phase(target)` gate :949; `disk_status_for(target)` :960; `gate_for` :609-697; `phase_identity(text, convention)` :716-724 (extract_phase_id + phase_key, else raw text); `unsatisfied_dependency` :825-839, `reaches` :841-868, `colliding_partial_phase` :900-913 (all `same_phase`); `RouterAction::command_for(phase)` :413-415 = `format!("{verb} {phase}")`; verbs `COMMAND_*_PHASE` :316-320, `SAFE_COMMAND_ALPHABET` :354-356.
- next_cli.rs: `default_target` :105-117 returns `phase.number.clone()` (first current-milestone phase not goal-met, roadmap order); `hint_json` :123-147 (`target_phase` string); `run` :161-195 refuses non-`is_plain_path_component` target :163 (journal/mod.rs:164-204, allow-list `[A-Za-z0-9._-]` text.rs:250-252) — **a bracket id with `[`, `]` or space is refused here**.
- driverctl/counters.rs `phase_key(dir_name)->Option<String>` :161-163 via `PHASE_KEY_RE ^0*(\d+(?:\.\d+)?)` :141-142 — **ABSTAIN** custom/bracket (gap rounds never counted), **MIS** M-NN (`03-01-x` -> `3`). `GapRoundsState.per_phase: BTreeMap<String,u32>` :43. driverctl/scan.rs :143 skips dirs with no key. store.rs:91 `phase: Option<String>`, :569 `current_phase`.
- launcher/gate.rs `mentions_phase(prompt, phase)` :47-64: regex `phase[\s_-]*0*{ph}` / `0*{ph}\s+--gaps`, phase escaped — works for any key string but its `end` class `[^0-9A-Za-z_.]` assumes numeric keys.
- state_reader/queue_md.rs (smart-entry consumption): `SmartEntryOutput{actions: Vec<{command, recommended}>}` :41-52, `parse_smart_entry_json` :60, `suggest_next_commands` :357-368 uses smart-entry output verbatim (STR, custom-safe since upstream spells the command); fallback `keyword_suggestions` :372-400 formats `/gsd-*-phase {}` from `state.active_phase_number()` :378-394.

### 1j. CLIs and UI
- status_cli.rs `phase_json` :77-95: returns None unless `state_md_phase_number` or `current_phase_number` is Some (:78) — **custom => `phase: null`**; `id = active_phase_number().to_string()` :81 then `roadmap_phase(&id)`/`disk_status_for(&id)`; `attention_item(kind, phase: Option<&str>,..)` :114-127 fed `phase.number` (STR) and deferred rows.
- inbox.rs `phase_key(phase)->(u64,String)` :316-319 (leading digits else `u64::MAX`, then text) used by sorts :573, :587-589, :817, :908, :998-1003 and ui/screens/inbox.rs:316. `ProjectEntry.phases_done/total: u32` :48-49. `group_json` "phase"/"phase_name" :146-147 (strings); `closes_after_json` :89-101.
- app.rs `phase_display_label` :350-372 (`P{active}: {name}` via `PhaseNum::parse` match :362-368, else "Unknown"); workstream line :457-465 (`focus_phase_number`).
- browser.rs `resolve_active_phase_dir` :169-188 (PhaseNum match :174-182 -> `find_phase_dir`).
- change_tracker.rs :64 (`same_phase`, STR).
- ui/screens/detail.rs: phase selection by scoped key :1800-1840; Waves pane `active` :1859-1869 (`same_phase(active.to_string(), number)`); `WavesModel{phase_key, phase_number: String}` :10807-10811; `waves_model` :10921-10935; `find_phase_dir(&planning, &model.phase_number)` :2136; roadmap model `roadmap_model_for` :3740-3955 (`phase_key` dedupe/goals :3791-3949, `state.phase_marker(p)` :3879, workstream `PhaseMarker::decide(.., focus)` :3935); header `phase {active}` :4268; `No plans yet — /gsd-plan-phase {n}` :8792; `verification_hint_spans` :10565-10600 (`/gsd-execute-phase|verify-work|plan-phase {n} --gaps{ws}`).
- ui/roadmap_graph.rs `resolve_deps` :59-85 index keyed `(scope, phase_key(id))`; scoped key :1170; cursor :1244, :1414; `unfold_for` :1507.
- ui/screens/owner_settle.rs :679-735 move-target selection (`same_phase`, **`is_command_token(&phase.number)`** :684, :705 — custom/bracket/M-NN targets filtered out); owner_actions.rs `run_plan` :64-90 (`is_command_token` :75), acknowledge :591; owner.rs :63 (`phase_key`).

---

## 2. Parse / scan sites (where a non-numeric id abstains)

### 2a. ROADMAP.md (roadmap_md.rs)
- `PHASE_ID` :58 `(?:[A-Za-z]{1,4}-)?[0-9][0-9.]*[A-Za-z]?(?:\.[0-9]+)*`; `PHASE_ID_MILESTONE_PREFIXED` :65-66. Selected by `phase_id_source` :72-77; regex cache `per_convention(slots: &[OnceLock<Regex>;2], ..)` :80-90 — **2-slot arrays sized to the enum**; every `static RE: [OnceLock<Regex>; 2]` must grow (:116, :387, :407, :422, :641, :878, :992).
- `extract_phase_id(text, convention)` :115-138 (strips `Phase`, `#`, `*`; used by handoff, router `phase_identity`, milestone endpoints).
- R1 `checklist_re` :386-396, R2 `bold_checkbox_re` :406-416, R3 `plain_checkbox_re` :877-887, R5 `bare_phase_re` :421-426 (closed region only), headings `phase_heading_re` :991-999 (`^ {0,3}#{2,4}[ \t]+Phase ({id})...`). All require literal `Phase ` + `{id}`: custom **ABSTAIN** (token), bracket **ABSTAIN** (no `Phase`, `[..]` intro).
- `is_entry_line` :429-435, `recognize_phase_line` :442-543 (sentinel filter `is_sentinel_phase` :153-168 at :455; retired `~~`), `parse_phases_in_region` :551-626, `merge_duplicate_phases` :686+.
- Plan rows `plan_checklist_re` :640-651 (`(?:\d+[A-Za-z]?(?:\.\d+)*-\d+-)?PLAN\.md`; M-NN variant) — custom plan files `PRODUCT-BOUNDARY-01-PLAN.md` would not count.
- `**Depends on**:` `parse_depends_on` :229-268 (keyword `phases?` + `PHASE_ID` list, legacy token under every convention by upstream decision, :216-222), `dep_ref_key` :279-298 (upper-cases letters, keeps non-numeric segments verbatim). Custom deps (`Phase PRODUCT-BOUNDARY`) **ABSTAIN**.
- Build phases: `build_heading_re` :958-969, `parse_build_depends_on` :1034-1086 (range expansion by PhaseNum :1066-1078), `parse_planned_build_phases` :1098+.
- Goals `parse_phase_goals` :1201-1270 (heading via `phase_heading_re`, key `phase_key`).
- `phase_section`/`phase_section_line`/`locate_phase_section` :1321-1375 (heading regex forced to `MilestonePrefixed` :1355, match by `phase_key`).
- Progress table `roadmap_progress` :1537+, `is_progress_sentinel` :1380-1387.
- Milestones `roadmap_milestones` :1946-2100: range/single regexes on legacy `PHASE_ID` :1950-1956; heading scope regex `phase_heading` :1967-1971 (`[Pp]hase ({id})`, convention source) and checklist :1975-1981; `endpoint` forced Legacy :1994-1996; scoped key :2083. Note the version `filler` already tolerates a `\[[^\]\n]{0,64}\]` bracket :1990 — a bracket milestone intro `[GSD.02]` is pre-read as filler, not as an id.
- Sentinels: `is_sentinel_phase` :153-168 (0 / 999 / 999.x; non-numeric falls to string compare :166).

### 2b. STATE.md (state_md.rs)
- `Frontmatter.current_phase: Option<String>` state_md.rs:37 (any scalar), `current_phase_name` :39 -> mod.rs:1028-1031 `PhaseNum::parse` **ABSTAIN** (label still `Phase {ph}` :1048 — STR).
- Fallback label `Phase {completed_phases + 1}` mod.rs:1068.
- `deferred_verification_phases` state_md.rs:255+ (raw cells; compared in router via `phase_identity`).
- `scalar_u32` state_md.rs:183-196 (counts only).

### 2c. Phase directories (disk_status.rs)
- `phase_dir_matches(dir, phase, convention)` :1590-1628: MP+parseable -> upstream token compare :1591-1599; else candidates `[raw, pad2, stripped]` for all-digit, `[canonical, padded]` for PhaseNum :1611-1624; match `dir == c || dir.starts_with("{c}-")` :1626-1627. A custom roadmap id `PRODUCT-BOUNDARY` would match only `PRODUCT-BOUNDARY-slug`, **not** `CCM-PRODUCT-BOUNDARY-slug` (no project-code strip on the legacy path) and not via `.phase-id`.
- `upstream_normalize_phase_name` :1643-1668 (custom ids returned unchanged :1667), `strip_project_code_prefix` :1673-1679 (needs digit after `CODE-`), `derive_phase_token_segments` :1692-1729, `upstream_dir_token` :1731-1757 (non-bracket `extractPhaseToken`), `select_phase_dir` :1887-1929, `subdir_names` :1932, `archived_listings` :1945-1960, `find_phase_dir` :1969-1975 (resolves convention itself via `super::phase_id_convention`), `find_phase_dir_in` :1977-2000, `infer_phase_status` :2005-2037. **No `.phase-id` marker read anywhere** (grep of `\.phase-id` in src/*.rs = 0 hits).
- Callers that hand it a `padded()` PhaseNum (cannot express custom): agents/mod.rs:508, workstream_scope.rs:105, fixers.rs:353.

### 2d. Files inside a phase dir (disk_status.rs `infer_disk_status_with` :1111-1540)
- Artifact detection is suffix-based and prefix-agnostic (`name == "X.md" || ends_with("-X.md")`), see :1206-1371 (PLAN :1306, SUMMARY :1346, CONTEXT :1355, RESEARCH :1360, VERIFICATION :1367, UAT :1278, REVIEW-DISPOSITION :1223, ...). So a custom dir's files are already **seen**; only scoping and pairing are numeric.
- Scoping: `is_own = upstream_is_phase_artifact(name, dir)` :1165-1166 for CONTEXT/RESEARCH; `select_phase_report` :903-933 for VERIFICATION/UAT (tiers: own token `upstream_dir_token`, `upstream_normalize_phase_name`, then scoped sorted-first, then bare).
- `upstream_is_phase_artifact` :1783-1834 — non-bracket port only (I-89i-1). For `CCM-PRODUCT-BOUNDARY-slug` and `GSD.02-05-slug`: `derive_phase_token_segments` yields 0 segments (first segment not a digit and not `^[A-Za-z]{1,3}[0-9]`), so fail-safe #1 admits **every** file (:1785-1787). Upstream bracket branch is `phase-id.cts:1432-1469` (checkout numbering).
- Summary pairing: exact stem, else `plan_index` index tier (:1415-1430, M-NN narrowing :1424-1426). Custom stems never index-pair.

### 2e. Other scanners keyed on a leading digit run
- owner_items `dir_token` scan.rs:38-54 (see 1f); `is_command_token` rules.rs:74-97 `^\d+[A-Za-z]?(\.\d+)*$` (rejects custom, bracket AND M-NN); `command_phase` rules.rs:126-130; `run_for` :133-160 (no RunCommand unless `is_command_token`).
- driverctl `PHASE_KEY_RE` counters.rs:141-142.
- worktree_phases `split_dir` :70-74; worktree_plans uses it :76-89, :153-175.
- archive `parse_phase_dir` :596-602.
- backlog.rs `parse_backlog_dir_name` :40-42 (`999.` prefix), :83, :165.
- agents attribution regexes waves.rs:53-74, fixers.rs:77, :103, worktrees.rs:250.
- inbox `phase_key` sort :316-319.

### 2f. project_code / milestone-prefixed handling
- Project code: only stripped in upstream ports (disk_status.rs:1648-1652, :1673-1679, :1695-1696) and in `is_sentinel_phase` (alpha-only prefix) :154-161; PHASE_ID's `[A-Za-z]{1,4}-` prefix is kept as part of the id. No *reader* consults `project_code` or `phase_naming`: they exist only in the typed settings model `GsdConfig` (config_json.rs:179; `project_code` :202, `phase_naming` :204, `phase_id_convention` :231; `parse_gsd_config` :1050) used by the Config tab (detail.rs:13987-13988, :14424, :16240) and config_set.rs:171. The snapshot's convention comes from the separate raw read at mod.rs:882 (which has the workstream federation `GsdConfig` lacks); a new identity context should extend mod.rs:882.
- M-NN gating sites: roadmap_md (all `per_convention` regexes, plan rows :640-651, milestone heading scope :1967-1981), disk_status (`phase_dir_matches` :1591, `select_phase_dir` :1892, summary narrowing :1424-1426), mod.rs `handoff_phase` :709-719, router `phase_identity` :716-724. M-NN-unaware (pre-existing gaps, **MIS**): owner `dir_token`, driverctl `PHASE_KEY_RE`, worktree `split_dir`, archive `parse_phase_dir`, `is_command_token`.

---

## 3. Numeric-only arithmetic / ordering / command formatting

### 3a. Arithmetic and `major()`
- mod.rs:387 `PhaseNum::from(completed_phases + 1)` (active-phase fallback when both sources are None — becomes the *only* answer for a custom project); mod.rs:1068 `Phase {completed_phases + 1}` label.
- roadmap_md.rs:164 sentinel `num == 0 || major()==999 || (has_milestone_segment && major()==0)`.
- roadmap_md.rs:1734 decimal-belongs-to-integer `p.major() == last.major()`; :1887-1894 `declared_phase_count`.
- backlog.rs:40-42, :83, :165 (`999.` text).
- No `n+1` "next phase" arithmetic beyond the two `completed_phases + 1` sites (grep of `major() + 1` = 0).

### 3b. `PhaseNum` ordering / max
- `active_phase_number` max :384; `handoff_staleness` `<` :855; `real_unfinished_phase` max with `Reverse(PhaseNum)` workstreams.rs:150; waves/fixers votes (BTreeMap order breaks ties to higher phase) waves.rs:411-422, fixers.rs:318-330; worktree_plans `BTreeMap<PhaseNum,..>` :153; worktree_phases sort by PhaseNum (found Vec) :161+; archive sort :586; owner gate/rules sort keys gate.rs:17-20, rules.rs:273-288 (numeric first, unparseable last by text — already total over custom); build-dep range expansion roadmap_md.rs:1066-1078; milestone range containment :1722-1738; `plan_id_order` disk_status.rs:1544.
- Upstream custom ordering is **declared roadmap order** (`comparePhaseNum` phase-id.cts:1093-1115: once any custom id is declared, declared ids sort by position and before undeclared ones). gsdmm has no "roadmap position" comparator today; `state.phases` Vec order is the natural source.

### 3c. `padded()` users (cannot render a custom id)
phase_num.rs:120; disk_status.rs:271 (`PlanTokens::label`); waves.rs:79, :297, :758; fixers.rs:353; agents/mod.rs:508; workstream_scope.rs:103; archive.rs:620, :897.

### 3d. GSD command lines carrying a phase
| Site | Spelling source |
|---|---|
| router.rs:413-415 `command_for` (`/gsd-discuss-phase|plan-phase|execute-phase {phase}`), :1009 | argv/`default_target` = `RoadmapPhase.number` |
| next_cli.rs:156, :186 -> status `projects[].next` | same |
| queue_md.rs:383-394 keyword fallback | `active_phase_number()` Display |
| owner_items/mod.rs:519-520 `RunCommand` Display (`/gsd-verify-work`, `/gsd-plan-phase .. --gaps`, `--ws`) | `command_phase` (roadmap spelling) gated by `is_command_token` |
| ui/screens/detail.rs:8792, :10575-10598 hints | `phase_number` raw, `shown()` |
| ui/screens/owner_settle.rs:550, :1070 (move prompts), owner_actions.rs:64-90 launch | `is_command_token` gated |
| launcher/gate.rs:47-64 `mentions_phase` (matches a dispatched command) | driverctl phase key |
| test-only constructions: labels.rs:261, triage.rs:330, inbox.rs:1999, owner_block.rs:2201 | |
Open question for planning: the exact spelling gsd-core's commands accept for a bracket id
(`[GSD.02] 05`? `GSD.02-05`?) — init.manager emits `${verb} ${phase['number']}` (init.cts
~3503-3530, checkout), so measure `phase.number` from the oracle on a bracket fixture before
choosing. A spaced/bracketed spelling also fails `is_plain_path_component` (next --target-phase)
and `is_command_token`, and would need shell-safe quoting when launched.

---

## 4. `PhaseIdConvention` threading (template for a new naming/convention mode)

1. Read: `phase_id_convention(planning_dir)` mod.rs:882-912 — raw `serde_json::Value` read of
   `<planning>/config.json` key `phase_id_convention`; workstream federation (own non-empty value,
   else `../../config.json` when parent dir is `workstreams`) :893-910; logs nothing (T-jnf-03).
   `phase_naming` and `project_code` would be read the same way (same function shape; upstream
   `phaseDirectoryContext` lower-cases `phase_naming`, phase-id.cts ~1771-1773).
2. Resolved once per snapshot: mod.rs:1113-1114 -> stored on `ProjectState.phase_id_convention`.
3. Threaded as an argument to: `parse_roadmap_phases`, `parse_planned_build_phases`,
   `parse_shipped_phases`, `parse_phase_goals`, `roadmap_milestones` (:1117-1121);
   `infer_phase_status(planning, number, convention)` (:1143) -> `select_phase_dir`,
   `find_phase_dir_in`, `infer_disk_status_with`; `detect_handoff`/`keyed_handoffs` (:1210, :1212)
   -> `handoff_from_json` -> `handoff_phase`.
4. Re-resolved independently (not threaded): `disk_status::find_phase_dir` :1969-1975 (public entry
   used by agents, browser, detail.rs:2136, fixers).
5. Read back from state: router.rs:682 (`state.phase_id_convention` -> `phase_identity`).
6. NOT threaded (consumers that are convention-free by design, but that the new modes need):
   workstreams.rs, owner_items/*, agents/*, archive.rs, driverctl, inbox.rs, ui/*, status_cli,
   next_cli. Recommendation for planning: store a richer context on `ProjectState` (convention +
   phase_naming + project_code + the roadmap's declared id order / `.phase-id` map) so downstream
   comparators can consult it, mirroring upstream's `PhaseDirectoryContext`.
7. Regex caches are indexed by enum variant (`[OnceLock<Regex>; 2]`, see 2a); a third variant
   (`Bracket`) must widen every array and `per_convention`'s match. Custom naming changes the
   token to `[^ \t:\n]+` (upstream `phaseScanTokenSource`, phase-id.cts ~1789-1791), which is
   orthogonal to convention: model it as a second axis, not a third enum variant.

---

## 5. Tests and fixtures pinning identity

### 5a. Inline unit tests (byte-identity guards for the "unchanged numeric" requirement)
- phase_num.rs:180-293 (padding, decimal order, `non_numeric_ids_abstain` :206-233 lists
  `M-2`, `AB-29`, `4a` as None — will need revisiting if parse widens; `bracket` -> Legacy :274-293).
- roadmap_md.rs tests from :2150: zero-padded merge :2162, M-NN plan rows :2221, M-NN extract :2238,
  letter-suffixed :2266, project-code deps :2462, prefixed ids :2704, decimal :2820, padded sentinels
  :2864, milestones :3331-3483, ttbook :3497-3562, goals :3644-3670, section :4135, M-NN block
  :4555-4660 (incl. `milestone_prefixed_lines_are_not_phases_by_default` :4584).
- disk_status.rs: report pick :2411, decimal pairing :3530, `phase_dir_matches` :3774-3860,
  `find_phase_dir` :3865-3876, M-NN :4530-4692 (`milestone_prefixed_dir_rule_is_off_by_default` :4642).
- mod.rs: letter-suffixed e2e :2344, M-NN handoff :2569, M-NN tree :2606, default-convention :2618,
  `an_unreadable_or_other_convention_config_is_legacy` :2631-2648 (includes `"bracket"` -> Legacy;
  **will flip** when bracket is modelled), workstream inheritance :2651-2678.
- workstreams.rs :731-1030 (claim/focus with `PhaseNum::from`), scoped keys :1020.
- router.rs: pad-insensitive :1363, deferred decimal :1409, M-NN G15 :1809.
- owner_items: gate.rs:273, scan.rs:591-604 (`dir_token("notoken") == "notoken"`), triage.rs:377,
  rules.rs:1585-1588 (`is_command_token` ok/bad lists), mod.rs:658+ RunCommand spellings.
- archive.rs:829 decimal order; agents/worktrees.rs:688, :709; driverctl/counters.rs:437-444
  (`phase_key("notes") == None`); launcher/gate.rs:243-305.

### 5b. tests/driver_router_conformance.rs (oracle = installed `gsd-tools query init.manager`)
- Oracle resolution :94-150 (`${CLAUDE_CONFIG_DIR:-~/.claude}/gsd-core/bin/gsd-tools.cjs`, then
  Codex, then PATH); `query_command` pins `GSD_RUNTIME=claude` :172-178; missing oracle FAILS unless
  `GSD_META_MANAGER_ALLOW_MISSING_ORACLE` :66-90.
- `recommended_action(root, target)` :180-224: runs init.manager in the fixture root, picks the
  `recommended_actions[]` entry whose **`phase` string == `target` exactly** (:213), returns
  `(action, command)`.
- Fixtures are written as files, never structs: `skeleton` :278-292, `milestone_prefixed_skeleton`
  :297-330 (writes `config.json {"phase_id_convention":"milestone-prefixed"}`),
  `milestone_prefixed_tree(root, phases, files, state_extra)` :336-368 (generic: config + roadmap
  checklist + `### Phase {id}:` headings + files under `phases/`). `Fixture{name, target, upstream:
  SameCommand|VerifyGate|NoAction, build}` :255-261; table `FIXTURES` :397-634 (7 M-NN fixtures
  :516-610).
- Compare loop :649-805: SameCommand requires our `Decision::Run{command}` == upstream command
  byte-for-byte and inside `SAFE_COMMAND_ALPHABET`; VerifyGate requires our Park with `gate_*`;
  NoAction requires upstream silent and ours not Run; floor `compared >= 1`, every fixture lands
  in one arm.
- `every_fixture_reaches_the_state_it_is_named_for` :951-1009: `state.phase_disk_statuses
  .get(fixture.target)` — **exact-string key**, so a custom/bracket fixture's `target` must equal
  the roadmap's first-seen spelling; expected state mapped by name prefix (`milestone_prefixed_*`
  match arms :969-988) — a new `custom_*` / `bracket_*` prefix needs its own mapping arm.
- How to add custom/bracket fixtures: generalize `milestone_prefixed_tree` into
  `convention_tree(config_json, roadmap_entries, heading_fmt, files, state_extra)` (bracket
  headings are `### [GSD.02] 05: Name`, not `### Phase {id}:`; custom needs
  `{"phase_naming":"custom","project_code":"CCM"}` plus optional `phases/<dir>/.phase-id`). Set
  `target` to the oracle's `phase` spelling (measure first). Cover at least: custom no_directory,
  custom planned (dir `CCM-PRODUCT-BOUNDARY-slug`), custom with `.phase-id` marker naming a
  differently-slugged dir, bracket planned (`GSD.02-05-slug`), bracket executed+gaps_found
  (VerifyGate, exercises the report pick), and a mixed sibling where another phase's report sits in
  the dir (scoping). The pre-tag container already provisions the 1.24.0 oracle
  (`scripts/install-conformance-oracle.sh`).
- tests/driver_router_table.rs:591-603 source-scans `src/` for `init.manager` (must stay absent).

### 5c. Other oracle / fixture suites
- tests/owner_audit_conformance.rs (oracle `audit-uat`, :44): auto-discovers every
  `tests/fixtures/owner/*/.planning` (:288-301) — dropping a custom/bracket tree there gets
  oracle comparison for free (`(file, test, result, category)` multiset). Exercises
  `upstream_is_phase_artifact` via `select_phase_report`/scan.
- tests/owner_open_conformance.rs, tests/owner_settle_oracle.rs (oracle-backed, owner lanes).
- tests/fixtures/roadmap-shapes/ (v1-era) and tests/fixtures/roadmaps/ (daily-vow, sentriq
  ROADMAP/STATE) used by mod.rs, roadmap_md.rs, detail.rs tests.
- tests/state_reader_test.rs, tests/agents_*.rs (numeric `PhaseNum` expectations).

---

## 6. JSON outputs exposing phase ids

| Output | Field | Type | Producer |
|---|---|---|---|
| `status --json` | `projects[].phase.id` | string (`text()`) | status_cli.rs:86 |
| | `projects[].phase.{name,status,verification,uat}` | string/null | :87-91 |
| | `projects[].progress.{phases_done,phases_total}` | number (counts, not ids) | :96-102 |
| | `projects[].attention[].phase` | string/null | :114-127 |
| | `projects[].next.target_phase` | string/null | next_cli.rs:141 |
| | `projects[].next.command` | string/null (`/gsd-… <id>`) | next_cli.rs:142 |
| | `projects[].owner.closes_after.{phases_open,not_built}[]` | strings | inbox.rs:89-101 |
| `next --json` | `target_phase`, `command`, `detail` | string/null | next_cli.rs:137-146 |
| `inbox --json` | `projects[].groups[].phase`, `.phase_name`, `.command` | string (`terminal_capped`) | inbox.rs:146-147, :265 |
| | `projects[].{phases_done,phases_total}` | number (counts) | inbox.rs:48-49 |
Schema pins are **key-path sets**, not value types: tests/status_cli.rs:165-240 (`SCHEMA_V1`
incl. `projects[].next.target_phase` :206, `phase` :237), :822-853, :881-951 (also pins
docs/SCRIPTING.md and the skill skeleton); tests/inbox_cli.rs:205-293, :777+. Every phase id is
already a JSON string, so a non-numeric id breaks **no** schema pin. Value pins that assume
numeric strings: status_cli.rs:133 (`"2"`), :353, :496, :500, :552; inbox_cli.rs:125 (`"01"`),
:164 (`""`). docs/SCRIPTING.md:45-47 examples are numeric. Behavioural change to flag: a custom
project today emits `phase: null` (status_cli.rs:78) and `next.target_phase` from
`default_target` (which skips nothing today because custom phases are not in `phases`).
Additive-only constraint (PID-06) is satisfiable without schema bump.

---

## 7. Prior decisions

- **261103-f5i (gsd-core v1.20.0 sync)**, PLAN I-7/I-8 (`.planning/quick/261103-f5i-*/261103-f5i-PLAN.md:100-107`),
  SUMMARY:73: `phase_naming` and `phase_id_convention` stay free-form **String config rows**
  (help texts only: `sequential|custom`, and `bracket` added to the convention help). Custom and
  bracket identity **DEFERRED** as scope-changing ("generalises phase identity beyond the numeric
  PhaseNum"); readers abstain; owner = next-milestone planning, dedicated phase, "a sync task must
  not attempt it". Recorded in docs/GSD-CORE-SYNC.md:875-896 (v1.20.0 delta, `.planning formats`:
  "bracket read paths predate 1.20; write paths new in 1.20 (57942161d #5528/PR #5750; custom dirs
  3befe44bd #5186/PR #5756; #4304 smart-entry)"), :924-926, and Next-sync item 8 :1922-1931.
  Routing note :897-903: `init.manager` output shape unchanged; smart-entry only threads
  custom/bracket directory context.
- **261201-89i (phase-scoped report fallback)**, GSD-CORE-SYNC.md item 9 :1932-1957, PLAN
  :145-160: ported only the **non-bracket** body of `isPhaseArtifact`/`scopeToPhase` (I-89i-1);
  a bracket dir derives zero token segments and gets the include-everything fail-safe;
  `PhaseIdConvention` does not change membership upstream. I-89i-2 `has_verification`/`has_uat`
  = scoped pick returned a name; I-89i-3 CONTEXT/RESEARCH scoped, PLAN/SUMMARY counting unscoped
  (upstream: leading number of a plan is a plan sequence number); I-89i-4 owner audit scan shares
  the predicate; I-89i-5 non-UTF-8 dir name stays unscoped; I-89i-6 de-pad by stripping zeros.
  "The bracket branch stays with item 8" -> Phase 40 PID-03.
- **261105-fq6 / milestone-prefixed decisions** (in code docs): dependency lists keep the legacy
  token under every non-bracket convention (roadmap_md.rs:216-222, upstream 30322c042) — wording
  implies bracket *does* change dependency parsing upstream; milestone-list ranges keep legacy token
  (:1929-1945); `plan_index` has no M-NN grammar (disk_status.rs:711-715); M-NN dir lookup is the
  legacy matcher's primary pass (:1577-1587).
- **STATE.md:387**: Phase 40 added 2026-12-01 to v2.7.0 (PID-01..06), no dependency on Phase 39
  [inferred]. ROADMAP.md:137, :323-332 (goal: match gsd-core v1.24.0 reading; complete the
  bracket branch of 89i; verification = reader unit tests, router conformance on custom/bracket
  fixtures against the 1.24.0 oracle, unchanged numeric pins). REQUIREMENTS.md:147-168
  (PID-01 ordering+equality per gsd-core; PID-02 roadmap; PID-03 disk incl. `.phase-id` and
  bracket scoping; PID-04 STATE/frontier/workstreams/archives/owner/agents; PID-05 commands in the
  spelling gsd-core accepts + conformance; PID-06 TUI/JSON as written, additive JSON only).
  Note: `phases/40-*/` (only `.gitkeep`) is still untracked in the working tree.

---

## 8. Pre-existing M-NN gaps found during the survey (fix or fold into Phase 40)

These are not custom/bracket but are the same "leading digit run" assumption and already wrong
under `milestone-prefixed` (`03-01-alpha`):
1. owner_items `dir_token` scan.rs:38-54 -> `03` (inbox groups attribute M-NN files to phase 3;
   `current_phase_dirs` :154-156 then matches the bare `3` row or drops the dir).
2. driverctl `PHASE_KEY_RE` counters.rs:141-142 -> `3` (gap-round caps merge `3-01` and `3-02`).
3. worktree_phases `split_dir` :70-74 -> id `03`, slug `01-alpha`; worktree_plans keys likewise.
4. archive `parse_phase_dir` :596-602 -> number 3, title "01 Alpha".
5. `is_command_token` rules.rs:74-97 rejects `3-01` -> no `/gsd-verify-work 3-01` run command and
   owner_settle move targets exclude M-NN phases (:684, :705).
6. waves/fixers/worktrees attribution regexes (waves.rs:53-74, fixers.rs:77/:103, worktrees.rs:250)
   accept `3-01` only as "phase 3 plan 1".
A single shared "phase token of a directory name / command token" helper driven by the snapshot's
identity context would fix these together with custom/bracket.

---

## 9. Suggested seams (observations, not decisions)
- Replace `PhaseNum`-as-identity with an enum `PhaseId { Numeric(PhaseNum), Custom(String), Bracket{code, milestone, phase..} }`
  (or keep `PhaseNum` and add a context-aware comparator) — ordering for custom = roadmap position
  (upstream `comparePhaseNum` custom branch), equality = upstream `recordedPhaseKey` fold
  (case-insensitive for custom; bracket `foldBracketId` uppercases the code, phase-id.cts:274-280).
- `phase_key`/`same_phase` are the choke points for equality (~120 call sites across 30 files,
  see per-file counts: detail.rs 53, workstreams.rs 46, mod.rs 42, roadmap_md.rs 36, waves.rs 27,
  roadmap_graph.rs 22, fixers.rs 15, rules.rs 11, disk_status.rs 10, counters 9, router 9, inbox 8);
  making them context-free-but-correct for custom (they already keep non-numeric text raw) leaves
  only case-folding and bracket canonicalisation to add.
- `Option<PhaseNum>` sources (`state_md_phase_number`, `current_phase_number`, handoff, claim,
  `AgentView.active_phase`) are where custom ids currently fall to `completed_phases + 1`; these
  need the new type first, since `active_phase_number()` feeds the marker, labels, browser, waves,
  keyword suggestions and status JSON.
- Upstream anchors to port (checkout 220006fd3, re-measure at v1.24.0): `isCustomPhaseId`
  :1755-1759, `validateCustomPhaseId` :1749-1753, `CUSTOM_PHASE_ID_FILE='.phase-id'` :1767,
  `phaseDirectoryContext` :1771, `phaseScanTokenSource` :1789-1791, `customIdentityIndex` :1795+,
  `customPhaseQuery` :1855, `customDirectoryOwner` :1906, `customDirectoryCandidates` :1932,
  `comparePhaseNum` :1093, `extractPhaseToken(dir, convention)` :1230, `isPhaseArtifact(file, dir, convention)`
  :1432, `bracketQualifiedKey` :1672, `phaseTokenMatches` :1691, `matchPhaseDirs` :2038,
  `phaseKeyFromToken/FromDir/FromProse` :2150-2210, bracket grammar block :137-400; config
  plumbing init.cts:220, :1101 (`guardedFindPhase(cwd, phase, project_code, phase_naming)`);
  `recommendedActions` init.cts ~3495-3540 (`command: ${verb} ${phase.number}`).
