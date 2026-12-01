# Phase 40: Custom and bracket phase identity - Pattern Map

**Mapped:** 2026-12-01
**Files analyzed:** 27 (new or modified; list taken from 40-REF-FOOTPRINT.md, CONTEXT D-01..D-18, RESEARCH)
**Analogs found:** 26 / 27 (the bracket `isPhaseArtifact` branch has no in-repo analog: port from upstream)

All analog paths below are git-tracked (`src/`, `tests/`). Line numbers are at HEAD 253f346e.

## File Classification

| New/Modified File | Role | Data Flow | Closest Analog | Match Quality |
|---|---|---|---|---|
| `src/state_reader/phase_identity.rs` (NEW) | model/utility (identity context, enum, comparator, dir owner, command spelling, display) | transform | `src/state_reader/phase_num.rs` | exact |
| `src/state_reader/phase_num.rs` | model | transform | itself (`PhaseIdConvention`, `phase_key`, `same_phase`) | exact |
| `src/state_reader/mod.rs` (config read, `ProjectState.identity`, `active_phase_number`, `handoff_phase`, two convention tests) | service/reader | file-I/O | `phase_id_convention()` mod.rs:882-912 | exact |
| `src/state_reader/roadmap_md.rs` (scan mode, bracket/custom headings, checklist, deps, milestones) | parser | transform | `per_convention` + `phase_heading_re` roadmap_md.rs:72-90, :991-999 | exact |
| `src/state_reader/disk_status.rs` (`.phase-id` reader, dir matching, `plan_index`, `select_phase_report`, bracket `upstream_is_phase_artifact`) | reader | file-I/O | `read_text_file` :440-470, `upstream_is_phase_artifact` :1783-1834 | exact (bracket branch: no analog) |
| `src/state_reader/state_md.rs` | parser | transform | `Frontmatter.current_phase` :37 | role-match |
| `src/state_reader/workstreams.rs` | service | transform | `real_unfinished_phase` :141-153, `scoped_phase_key` :220-226 | role-match |
| `src/state_reader/owner_items/scan.rs` (`dir_token`, audit membership) | parser | file-I/O | `dir_token` scan.rs:38-54 | exact |
| `src/state_reader/owner_items/rules.rs` (`is_command_token`, `run_for`) | utility | transform | `is_command_token` rules.rs:73-97 | exact |
| `src/state_reader/owner_items/{mod,gate,triage,handoff,context}.rs` | model/sort | transform | gate.rs `order_key` :17-20 | role-match |
| `src/driver/router.rs` (`command_for`, `phase_identity`, `decide`) | controller | request-response | `command_for` router.rs:413-415 | exact |
| `src/next_cli.rs` | CLI | request-response | `default_target` :105-117, `hint_json` :123-147 | exact |
| `src/status_cli.rs` (`phase_json`, `display_id`) | CLI/JSON | request-response | `phase_json` status_cli.rs:77-95 | exact |
| `src/inbox.rs` (`phase_key` sort, `group_json`) | CLI/JSON | transform | inbox.rs:316-319, :146-147 | exact |
| `src/driverctl/counters.rs` (`PHASE_KEY_RE`) + `driverctl/scan.rs` | utility | file-I/O | counters.rs:141-163 | exact |
| `src/launcher/gate.rs` (`mentions_phase`) | utility | transform | itself :47-64 | exact |
| `src/agents/{waves,fixers,worktree_phases,worktree_plans,unmerged,worktrees,workstream_scope,mod}.rs` | service | event/transform | waves.rs `PlanRef` :45-98 | role-match |
| `src/archive.rs` (`parse_phase_dir`) | parser | file-I/O | archive.rs:596-620 | exact |
| `src/state_reader/queue_md.rs` (keyword fallback) | utility | transform | queue_md.rs:372-400 | exact |
| `src/app.rs`, `src/browser.rs`, `src/change_tracker.rs` | component | transform | app.rs `phase_display_label` :350-372 | exact |
| `src/ui/screens/{detail,owner_settle,owner_actions,owner,inbox}.rs`, `src/ui/roadmap_graph.rs` | component | transform | detail.rs `verification_hint_spans` :10565-10600, owner_settle.rs :679-735 | role-match |
| `tests/driver_router_conformance.rs` | test (oracle) | batch | `milestone_prefixed_tree` :336-368, FIXTURES :397-634 | exact |
| `tests/fixtures/owner/custom-*/`, `bracket-*/` (NEW trees) | test fixture | file-I/O | `tests/fixtures/owner/verification-gaps-found/` | exact |
| `tests/status_cli.rs`, `tests/inbox_cli.rs` (schema pins) | test | request-response | `SCHEMA_V1` status_cli.rs:165-240 | exact |
| `docs/SCRIPTING.md`, `docs/GSD-CORE-SYNC.md` | docs | n/a | GSD-CORE-SYNC.md item 9 :1932-1957 | exact |

## Pattern Assignments

### `src/state_reader/phase_identity.rs` (NEW, model/utility, transform)

**Analog:** `src/state_reader/phase_num.rs`

Module shape to copy: doc comment on every pub item citing the upstream function and `file:line`
at the tag; plain `Option` returns (abstain, never guess); `#[cfg(test)] mod tests` at the bottom.

**Convention enum pattern** (phase_num.rs:39-57). Add `Bracket` with exact-case match, update the
doc that today says "`bracket` (not modelled by this reader)":
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

**Parser pattern** (phase_num.rs:71-104): byte-checked `digits()` helper, `split_once('-')`,
early `?` returns. Bracket canonical-width parse (`[1-9]\d{2,}|\d{2}`) follows the same style.

**Equality choke point** (phase_num.rs:166-179) — the new context-aware fold
(custom lower-case, bracket `bracketQualifiedKey`) wraps this, numeric path unchanged:
```rust
pub fn phase_key(id: &str) -> String {
    match PhaseNum::parse(id) {
        Some(n) => n.to_string(),
        None => id.trim().to_string(),
    }
}
pub fn same_phase(a: &str, b: &str) -> bool { phase_key(a) == phase_key(b) }
```
Keep `phase_key`/`same_phase` byte-identical for numeric input (~120 call sites); add
`IdentityContext::key(&str)` / `same(&str,&str)` / `cmp(&str,&str)` beside them.

**Display/padded** (phase_num.rs:117-164): `padded()` and `Display` are the models for the
identity enum's `command_spelling()` (D-12: custom verbatim; bracket bare `PP[.SS]` if in active
milestone else `CODE.MM-PP`) and `display()` (`[GSD.02] 05`, D-17).

**Tests to mirror:** `padding_is_not_identity` :185-193, `decimal_phases_order_between_their_neighbours`
:195-203, `non_numeric_ids_abstain` :206-233 (stays green: `PhaseNum` does not widen).

---

### `src/state_reader/mod.rs` (reader, file-I/O)

**Analog:** `phase_id_convention()` mod.rs:880-912 — extend into one read returning
convention + `phase_naming` + `project_code` (same federation, logs nothing, T-jnf-03):
```rust
pub(crate) fn phase_id_convention(planning_dir: &Path) -> phase_num::PhaseIdConvention {
    fn configured(dir: &Path) -> Option<String> {
        let raw = std::fs::read_to_string(dir.join("config.json")).ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        value.get("phase_id_convention").and_then(|v| v.as_str())
            .filter(|v| !v.is_empty()).map(str::to_string)
    }
    let own = configured(planning_dir);
    let value = match own {
        Some(v) => Some(v),
        None => {
            let in_workstreams = planning_dir.parent().and_then(|p| p.file_name())
                .is_some_and(|n| n == "workstreams");
            if in_workstreams { planning_dir.parent().and_then(|p| p.parent()).and_then(configured) }
            else { None }
        }
    };
    phase_num::PhaseIdConvention::from_config_value(value.as_deref())
}
```
Generalize `configured(dir, key)`; per-key federation (own non-empty value else root).
Store on `ProjectState` next to `phase_id_convention` (:290); resolved at :1113-1114 and threaded
into the parsers at :1117-1121, `infer_phase_status` :1143, handoff :1210/:1212.

`Option<PhaseNum>` identity sources to widen (D-01): `current_phase_number` :135 (set :1173,
:1185), `state_md_phase_number` :144 (:1028-1031), `HandoffFile.phase` :691 / `handoff_phase`
:709-719, `active_phase_number()` :382-389 (fallback `PhaseNum::from(completed_phases + 1)` stays
only for numeric projects), `PhaseMarker::decide` :572-588 (:581 compare).

Tests that flip (P1): `an_unreadable_or_other_convention_config_is_legacy` :2631-2648 and
phase_num.rs :274-293 — move `"bracket"` to its own assertion, do not delete.

---

### `src/state_reader/roadmap_md.rs` (parser, transform)

**Analog:** regex cache per convention, roadmap_md.rs:72-90:
```rust
fn phase_id_source(convention: PhaseIdConvention) -> &'static str {
    match convention {
        PhaseIdConvention::Legacy => PHASE_ID,
        PhaseIdConvention::MilestonePrefixed => PHASE_ID_MILESTONE_PREFIXED,
    }
}
fn per_convention(
    slots: &'static [OnceLock<Regex>; 2],
    convention: PhaseIdConvention,
    build: impl FnOnce(&'static str) -> String,
) -> &'static Regex {
    let slot = match convention {
        PhaseIdConvention::Legacy => &slots[0],
        PhaseIdConvention::MilestonePrefixed => &slots[1],
    };
    slot.get_or_init(|| Regex::new(&build(phase_id_source(convention))).unwrap())
}
```
Replace with a `ScanMode` (`Legacy | MilestonePrefixed | Bracket | Custom`) and
`[OnceLock<Regex>; 4]`; the Legacy/M-NN pattern strings must stay byte-identical. Every static
to widen: :116, :387, :407, :422, :641, :878, :992 (plus the `per_convention` signature :81).

**Heading regex consumer** (roadmap_md.rs:991-999), the template for the bracket intro (RESEARCH
Pattern 3, lookahead rewritten as `\][ \t]*(?:Phase\s+)?`) and custom heading (Pattern 4, colon
required):
```rust
fn phase_heading_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 2] = [OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        format!(
            r"^ {{0,3}}#{{2,4}}[ \t]+Phase ({id})(?:\s*\([^)]*\))?(?::\s+|\s+(?:--|[-\x{{2013}}\x{{2014}}])\s+)(.+?)\s*$",
            id = id
        )
    })
}
```
**Prose id extractor** (roadmap_md.rs:115-138, `extract_phase_id`): same trim chain
(`*`, `#`, `Phase` via `get(..5)` to avoid char-boundary panics), learns `[CODE.MM] PP` (D-09).
Dependencies: `parse_depends_on` :229-268 unchanged in non-bracket modes (M1); bracket mode adds
the M2 token kinds. Milestones :1946-2100 (bracket filler already at :1990).

---

### `src/state_reader/disk_status.rs` (reader, file-I/O)

**Bounded read analog for `.phase-id`** (disk_status.rs:440-470, `read_text_file`): `O_NONBLOCK`
on unix, `cfg(not(unix))` fallback, regular-file check, size cap. It follows symlinks, so precede
with `std::fs::symlink_metadata` (lstat, `is_file()`, `len() <= 1024`) per D-10. Do NOT use
`config_write::read_bounded` (unix-only, breaks Windows cross-check).
```rust
pub(crate) fn read_text_file(path: impl AsRef<Path>) -> std::io::Result<String> {
    #[cfg(unix)]
    let file = { /* OpenOptions + custom_flags(OFlags::NONBLOCK) */ };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.file_type().is_file() { return Err(/* not a regular file */); }
    if file.metadata()?.len() > READ_TEXT_CAP { return Err(too_large()); }
    ...
}
```
**Report-scope analog** (disk_status.rs:1783-1834, `upstream_is_phase_artifact`): add a
`convention` parameter; bracket branch goes before the segment fail-safe:
```rust
pub(crate) fn upstream_is_phase_artifact(file: &str, dir: &str) -> bool {
    let dir_segments = derive_phase_token_segments(dir);
    if dir_segments.segments.is_empty() {
        return true;               // custom/bracket fail-safe today
    }
    ...
    if derive_phase_token_segments(file).segments.is_empty() { return true; }
    dir_segments.first_letter_prefixed
}
```
Thread the convention only into `select_phase_report` :903-933 (VERIFICATION/UAT, step 2 token
via bracket `extractPhaseToken`, P3). CONTEXT/RESEARCH (`is_own` :1165-1166) and the owner audit
scan call the convention-less form (C2, D-11). Other edit points: `phase_dir_matches`
:1590-1628, `strip_project_code_prefix` :1673-1679, `select_phase_dir` :1887-1929,
`find_phase_dir` :1969-1975 (must take the context, not re-resolve), `plan_index` :716-721.

---

### `src/state_reader/owner_items/scan.rs` and `rules.rs` (parser/utility)

**Analog `dir_token`** (scan.rs:36-54) — replace with the shared identity-aware dir-token helper
(fixes M-NN `03-01-alpha` -> `03`, §8):
```rust
pub(super) fn dir_token(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut end = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if end == 0 { return name.to_owned(); }
    ...
    name[..end].to_owned()
}
```
**Analog `is_command_token`** (rules.rs:73-97): byte-walk `^\d+[A-Za-z]?(\.\d+)*$`. Route through
the D-12 command-spelling helper; keep the identity-alphabet + not-flag-shaped guard at rules.rs:99
(`text::is_identity_char`, CWE-88). Audit membership rule (C3) lives beside `current_phase_dirs`
scan.rs:143-160.

---

### `src/driver/router.rs` (controller, request-response)

**Analog** router.rs:408-415:
```rust
pub(crate) fn command_for(self, phase: &str) -> String {
    format!("{} {phase}", self.verb())
}
```
Callers pass the D-12 spelling (bare `05` for active-milestone bracket, P4 incl. `--gaps`), not the
identity key. `decide` :945-1012 must accept the bare bracket token via `roadmap_phase` /
`disk_status_for` resolving against the active milestone (P2 option a). `tests/driver_router_table.rs`
still enforces `SAFE_COMMAND_ALPHABET`; never name the oracle verb in `src/`.

---

### `src/status_cli.rs` / `src/next_cli.rs` / `src/inbox.rs` (CLI JSON)

**Analog** status_cli.rs:75-95:
```rust
fn phase_json(state: &ProjectState) -> Option<Value> {
    if state.state_md_phase_number.is_none() && state.current_phase_number.is_none() {
        return None;
    }
    let id = state.active_phase_number().to_string();
    ...
    Some(json!({
        "id": text(&id),
        "name": name,
        "status": disk.map(|d| router::status_token(d.status)),
        "verification": ..., "uat": ...,
    }))
}
```
Gate on the widened identity; id = identity string; add `"display_id"` only for bracket (D-18,
additive). `next_cli::run` :161-195 keeps `is_plain_path_component` (qualified key passes).
inbox.rs `phase_key` :316-319 sort -> identity comparator; `group_json` :146-147 adds `display_id`.

---

### `src/driverctl/counters.rs` (utility)

**Analog** counters.rs:141-163:
```rust
static PHASE_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^0*(\d+(?:\.\d+)?)").expect("static regex"));
pub fn phase_key(dir_name: &str) -> Option<String> {
    PHASE_KEY_RE.captures(dir_name).map(|c| c[1].to_owned())
}
```
Replace body with the shared dir-token helper (context passed by caller in `driverctl/scan.rs:143`);
existing unit test `phase_key("notes") == None` (:437-444) must stay.

---

### Agents, archive, worktrees (`src/agents/*`, `src/archive.rs`)

All re-derive identity via `PhaseNum::parse` on `split_once('-')`/`splitn` of a dir name
(archive.rs:596-602, worktree_phases.rs:70-74, waves.rs `PlanRef::from_id` :86-92 gated by
`plan_id_re` :53-56). Pattern: swap the parse for the shared dir-token helper and keep the
`Option` abstain; `padded()` callers (agents/mod.rs:508, workstream_scope.rs:105, fixers.rs:353)
pass the identity's dir-prefix spelling instead. Attribution abstains on ambiguity (D-16).

---

### `tests/driver_router_conformance.rs` (test, oracle batch)

**Analog** `milestone_prefixed_tree` :332-368 — generalize to a convention tree builder taking the
config JSON and a heading format (bracket `### [GSD.02] 05: Name` under `## [GSD.02] v2.0`; custom
`### Phase PRODUCT-BOUNDARY:` with `{"phase_naming":"custom","project_code":"CCM"}` and optional
`phases/<dir>/.phase-id`):
```rust
fn milestone_prefixed_tree(root: &Path, phases: &[(&str, &str)], files: &[&str], state_extra: &str) {
    write(&root.join(".planning/config.json"), "{\n  \"phase_id_convention\": \"milestone-prefixed\"\n}\n");
    let mut roadmap = String::from("# Roadmap\n\n## Phases\n\n");
    for (id, name) in phases { roadmap.push_str(&format!("- [ ] **Phase {id}: {name}** - d\n")); }
    for (id, name) in phases {
        roadmap.push_str(&format!("\n### Phase {id}: {name}\n\n**Goal**: g\n**Depends on**: Nothing\n"));
    }
    ...
    for file in files {
        let body = if file.ends_with("-SUMMARY.md") { /* complete summary */ } else { /* plan */ };
        write(&root.join(".planning/phases").join(file), body);
    }
}
```
**FIXTURES entry shape** (:516-540):
```rust
Fixture {
    name: "milestone_prefixed_bare_phase_lone_sibling",
    target: "3",
    upstream: Upstream::SameCommand,
    build: |root| { milestone_prefixed_tree(root, &[("3", "Gamma"), ("3-02", "Beta")],
                     &["03-02-beta/03-02-01-PLAN.md"], "") },
},
```
`target` = oracle's `recommended_actions[].phase` (exact match at :208): bracket `"05"`, custom
`"PRODUCT-BOUNDARY"`. Fixtures (D-14 + C2): `custom_no_directory`, `custom_planned_marker`,
`custom_unmarked_heading_owner`, `bracket_planned`, `bracket_gaps` (VerifyGate),
`bracket_foreign_report`, `bracket_foreign_context`.

**State guard** `every_fixture_reaches_the_state_it_is_named_for` :951-1000: switch
`state.phase_disk_statuses.get(fixture.target)` to `state.disk_status_for(fixture.target)` and add
`strip_prefix("custom_")` / `strip_prefix("bracket_")` match arms in the style of the
`milestone_prefixed_` arm (each shape -> expected status token, unknown shape panics).

---

### `tests/fixtures/owner/custom-*/` and `bracket-*/` (NEW fixture trees)

**Analog:** any existing tree, e.g. `tests/fixtures/owner/verification-gaps-found/` (a
`.planning/` tree plus `oracle.expect`). `tests/owner_audit_conformance.rs:288-301` `discover()`
picks up every `tests/fixtures/owner/*/.planning` automatically; comparison is the
`(file, test, result, category)` multiset (:185-228). Shapes from RESEARCH M7: bracket pass-all
tree (incl. malformed `GSD.2-07-bad` and icebox `GSD.999-01-ice`), bracket + legacy `12-legacy`,
custom with declared `AUTH` and undeclared `CCM-ZETA-x`. Generate `oracle.expect` the same way the
existing trees were.

---

### `tests/status_cli.rs`, `tests/inbox_cli.rs` (schema pins)

**Analog** `SCHEMA_V1` key-path list (status_cli.rs:165-240, e.g. `"projects[].next.target_phase"`),
`ENTRY_KEYS`. Pins are key-path sets: an additive `projects[].phase.display_id` /
`groups[].display_id` must be added to the pin list and to docs/SCRIPTING.md (the test also pins
the doc, :881-951). No existing key removed.

## Shared Patterns

### Identity context threading
**Source:** `src/state_reader/mod.rs:882-912` (read) -> `ProjectState.phase_id_convention` (:290)
-> argument to every reader (:1117-1121, :1143, :1210). **Apply to:** all readers; consumers read
it from `ProjectState`, never re-resolve (anti-pattern: `disk_status::find_phase_dir` :1969-1975).

### Abstain, never guess
**Source:** `extract_phase_id` roadmap_md.rs:115-138 (`.filter(|id| !id.is_empty())`, `None`
when nothing id-shaped). **Apply to:** dir-token helper, attribution, marker reader, bracket parse.

### Untrusted file reads
**Source:** `disk_status::read_text_file` :440-470. **Apply to:** `.phase-id`, any new file read.
Cross-target: every `#[cfg(unix)]` path needs a `cfg(not(unix))` twin.

### Command-safe spelling
**Source:** `RouterAction::command_for` router.rs:413-415 + `is_command_token`/identity alphabet
rules.rs:73-100. **Apply to:** router, next_cli, owner `RunCommand` (owner_items/mod.rs:515-528),
owner_settle :684/:705, owner_actions :75, detail hints :8792/:10575-10598, queue_md fallback
:378-394. One helper, never the display form.

### Upstream-port documentation
**Source:** doc comments in roadmap_md.rs:60-66, :110-114 (upstream fn name, `file:line`, issue/PR).
**Apply to:** every ported regex/function; cite tag `v1.24.0`; record inferred decisions in
docs/GSD-CORE-SYNC.md item 8 (format of item 9 :1932-1957).

## No Analog Found

| File | Role | Data Flow | Reason |
|---|---|---|---|
| bracket branch of `upstream_is_phase_artifact` (disk_status.rs) | utility | transform | Only the non-bracket body was ported (261201-89i I-89i-1); port verbatim from upstream `phase-id.cts` `isPhaseArtifact` at v1.24.0 (see 40-REF-UPSTREAM-IDENTITY.md) |

## Metadata

**Analog search scope:** src/state_reader/, src/owner_items (state_reader/owner_items), src/driver/,
src/driverctl/, src/*.rs CLIs, tests/driver_router_conformance.rs, tests/owner_audit_conformance.rs,
tests/status_cli.rs, tests/fixtures/owner/
**Files scanned:** 12 read directly; remaining sites taken from 40-REF-FOOTPRINT.md line references
**Pattern extraction date:** 2026-12-01
