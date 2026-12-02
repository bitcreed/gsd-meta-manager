---
quick_id: 261201-nhf
mode: quick-batch
phase: quick-261201-nhf
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/config_json.rs
  - src/ui/screens/detail.rs
  - docs/GSD-CORE-SYNC.md
autonomous: true
requirements: [QUICK-261201-nhf]

must_haves:
  truths:
    - "Project view of the Config tab: a global JSON array beneath a project JSON object at a path gsd-core v1.24.0 merges from the global file (`fast_mode`, `models`, a member of `effort` or `model_overrides`, a `dynamic_routing.<member>`, the typed `agent_skills` row) shows its index members in ` (+ global: …)` exactly as `_deepMergeConfig` spreads them. Example from the probe: global `fast_mode: [\"a\",\"b\"]` beneath project `{\"x\":1}` merges to `{\"0\":\"a\",\"1\":\"b\",\"x\":1}` and the row shows `(+ global: {\"0\":\"a\",\"1\":\"b\"})`. An index key the project carries wins, a `null` element is left out, a global string or number is never spread, a project array still replaces, secret-named members are masked."
    - "Project view: when the project's own `commit_docs` resolves `null` in gsd-core v1.24.0 (a flat `commit_docs: null`, or no flat key and `planning.commit_docs: null`), neither unset commit_docs row shows `(GSD default: true)`, with or without a global file and whatever the gitignore probe answers. A project whose `commit_docs` does not resolve `null` shows the built-in default as before, and the Global view is unchanged."
    - "Both behaviors were re-verified against the installed gsd-core 1.24.0 loader on scratch configs (`GSD_HOME` and `HOME` at a scratch home, never the real `~/.gsd`), and every observed loader row is a regression test in gsdmm."
    - "docs/GSD-CORE-SYNC.md, Next sync item 10: the array spread and the commit_docs null row are marked done at quick task 261201-nhf with v1.24.0 file:line refs; the prototype-key skip stays under Remaining (accepted). No other Next-sync item is edited and no count changes."
    - "Gates: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` (including tests/driver_router_conformance.rs against the installed gsd-core 1.24.0) are clean."
  artifacts:
    - path: src/state_reader/config_json.rs
      provides: "global_members_beneath reads a global array beneath a project object as index members, plus its probe-derived regression test"
      contains: "fn global_members_beneath_spreads_a_global_array_like_deep_merge_config"
    - path: src/ui/screens/detail.rs
      provides: "apply_project_commit_docs_null (Project view only) and the end-to-end tests of both behaviors"
      contains: "fn apply_project_commit_docs_null"
    - path: docs/GSD-CORE-SYNC.md
      provides: "Next-sync item 10 note updated: both leftovers done, prototype-key skip remains"
      contains: "261201-nhf"
  key_links:
    - from: src/state_reader/config_json.rs
      to: src/ui/screens/detail.rs
      via: "apply_global_layer's family loop and its typed agent_skills branch call global_members_beneath; no call-site change, the spread lives in the helper"
      pattern: "global_members_beneath"
    - from: src/ui/screens/detail.rs
      to: src/state_reader/config_json.rs
      via: "entries_for_cache (Project target) calls apply_project_commit_docs_null, which reads GsdConfig::commit_docs and GsdConfig::explicit_nulls"
      pattern: "apply_project_commit_docs_null\\("
---

<objective>
Close the two leftovers that quick task 261201-aoy recorded in docs/GSD-CORE-SYNC.md Next-sync item 10 under "Remaining (accepted)":
1. I-aoy-3, array half: spread a global array beneath a project object into index members, as gsd-core v1.24.0's loader does.
2. I-aoy-7: stop a project `commit_docs: null` row from showing the built-in default.

Verify both against the installed loader on scratch configs, turn the observed loader output into regression tests, and update the item 10 note.

Purpose: the Config tab's Project view promises to show what gsd-core resolves. Today a global `fast_mode: ["a","b"]` beneath a project `fast_mode: {"x":1}` shows no global members, although the loader merges `{"0":"a","1":"b","x":1}`. A project `commit_docs: null` reads `(unset) (GSD default: true)`, although the loader resolves `null` and `commit` then skips `.planning/`.

Output: commit A (spread), commit B (commit_docs null), commit C (sync record), then 261201-nhf-SUMMARY.md.

## Verified upstream facts (planner, 2026-12-01; read-only `git -C ~/projects/node/gsd-core show v1.24.0:<path>`, tag 9302bb79b0)

- `src/config-loader.cts:363-380` `_deepMergeConfig(base, overlay)`, with base = the global layer and overlay = the project:
  - If either side is not `typeof 'object'`, the overlay wins. A global string or number beneath a project object therefore contributes nothing.
  - Otherwise `result = { ...base }`. When `base` is an array (`typeof [] === 'object'`), the spread copies its indexes as the keys `"0"`, `"1"`, ...
  - Each overlay key that holds a non-null, non-array object recurses with `base[key] ?? {}`, so a global array one level down spreads too. Any other overlay value (scalar, array, `null`) replaces.
  - Overlay keys `__proto__`, `constructor` and `prototype` are skipped. That is the other half of I-aoy-3, outside this item (I-nhf-2).
- `:583-605` `_globalDefaultsLayer` copies an unaliased family whole: `_deepMergeConfig({}, {[key]: array})` keeps the array as is, and `:703-710` `_underGlobalDefaults` then spreads it beneath a project object.
- `:116-127` `_getConfigValue(parsed, key, nested)`: `parsed[key] !== undefined` decides (a present flat `null` is returned); otherwise, if `parsed[section]` is a truthy object, it returns `parsed[section][field]`.
- `:1226-1233` commit_docs: `projectExplicit = _getConfigValue(projectParsed, 'commit_docs', {section: 'planning', field: 'commit_docs'})`, and `if (projectExplicit !== undefined) return projectExplicit;`. So a project `null` is returned as `null`, before the gitignore rung and before `getAliased('commit_docs') ?? defaults.commit_docs`.
- `src/commands.cts:1678` `resolveCommitDocsPolicy`: `if (!config['commit_docs']) return { resolved: false, source: 'config' };`. A `null` therefore skips `.planning/` commits.
- `src/config.cts:1475-1490`: `config-get commit_docs` prints the loader's value, `null` included.
- `src/runtime-homes.cts:573-575` `resolveGsdHome` = `process.env['GSD_HOME'] || os.homedir()`, and `globalDefaultsPath` = `<home>/.gsd/defaults.json`. Point both `GSD_HOME` and `HOME` at a scratch home, and the real `~/.gsd` is never read.

## Probe against the installed gsd-core 1.24.0 (planner ran it; Task 1 step 0 re-runs it)

Script: /tmp/claude-1000/-home-blk-projects-rust-gsd-meta-manager/165e5361-aa0f-482d-8f70-bf25a7609170/scratchpad/nhf-probe/probe.sh. If the scratchpad was cleared, re-create it from this description.
- It makes a `mktemp -d` root with `home/.gsd/defaults.json` and `proj/.planning/config.json`, and runs `git init` in `proj`.
- For each row it runs `GSD_HOME=<root>/home HOME=<root>/home node -e "require('$HOME/.claude/gsd-core/bin/lib/config-loader.cjs').loadConfig('<root>/proj')"` and prints the named keys.
- It deletes the root on exit. The loader rewrote neither file.

Probe 1, the spread (global defaults.json / project config.json / loadConfig key):

| global | project | loadConfig |
|---|---|---|
| `{"fast_mode":["a","b"]}` | `{"fast_mode":{"x":1}}` | `{"0":"a","1":"b","x":1}` |
| `{"fast_mode":["a","b"]}` | `{"fast_mode":{"0":"z"}}` | `{"0":"z","1":"b"}` |
| `{"fast_mode":[]}` | `{"fast_mode":{"x":1}}` | `{"x":1}` |
| `{"fast_mode":[null,"b"]}` | `{"fast_mode":{"x":1}}` | `{"0":null,"1":"b","x":1}` |
| `{"fast_mode":"ab"}` | `{"fast_mode":{"x":1}}` | `{"x":1}` |
| `{"effort":{"agent_overrides":["lo","hi"]}}` | `{"effort":{"agent_overrides":{"gsd-planner":"max"}}}` | `{"agent_overrides":{"0":"lo","1":"hi","gsd-planner":"max"}}` |
| `{"models":[{"a":1},"s"]}` | `{"models":{"0":{"b":2}}}` | `{"0":{"a":1,"b":2},"1":"s"}` |
| `{"agent_skills":["s1"]}` | `{"agent_skills":{"gsd-planner":["l"]}}` | `{"0":"s1","gsd-planner":["l"]}` |
| `{"dynamic_routing":{"tier_models":["a","b"]}}` | `{"dynamic_routing":{"tier_models":{"light":"x"}}}` | `{"tier_models":{"0":"a","1":"b","light":"x"}}` |
| `{"model_overrides":{"gsd-planner":["g1","g2"]}}` | `{"model_overrides":{"gsd-planner":{"k":"v"}}}` | `{"gsd-planner":{"0":"g1","1":"g2","k":"v"}}` |
| `{"fast_mode":["a"]}` | `{"fast_mode":["z"]}` | `["z"]` |

Probe 2, commit_docs (`.planning/` not gitignored unless noted):

| global | project | loadConfig `commit_docs` |
|---|---|---|
| `{}` | `{"commit_docs":null}` | `null` |
| `{}` | `{"planning":{"commit_docs":null}}` | `null` |
| `{"commit_docs":false}` | `{"commit_docs":null}` | `null` |
| `{}` | `{"commit_docs":null,"planning":{"commit_docs":false}}` | `null` |
| `{}` | `{"commit_docs":true,"planning":{"commit_docs":null}}` | `true` |
| `{}` | `{"commit_docs":false,"planning":{"commit_docs":null}}` | `false` |
| `{"commit_docs":null}` | `{}` | `true` |
| `{}` | `{"commit_docs":null}`, `.planning/` gitignored | `null` |
| `{}` | `{}`, `.planning/` gitignored | `false` |
| `{}` | `{"planning":null}` | absent (`undefined`) |

`gsd-tools.cjs config-get commit_docs` and `config-get planning.commit_docs` under project `{"commit_docs":null}` print `null` (exit 0). Under project `{"planning":null}` both exit 1 with `Key not found` (I-nhf-5).

## This build at HEAD f0b4e33b

- `config_json::global_members_beneath` (config_json.rs:1264-1303) returns `None` unless both values are JSON objects, so a global array beneath a project object shows nothing. Its doc comment (1274-1277) records this as I-aoy-3.
- `apply_global_layer` (detail.rs:14953-15116) already calls it for every family both files carry (the family loop, 15049-15102) and for the typed `agent_skills` row (15030-15047). The spread therefore needs no call-site change.
- The commit_docs rows (detail.rs:13757-13768) are `opt_bool` rows. A project `null` parses as `None`, so the row is `(unset)` (`Unset(Bool)`), and the defaults loop (14444-14455) sets `builtin_default = Some("true")` from `builtin_default_for_key` (14516-14550).
- `project_blocks_global` and `apply_planning_gitignore_rung` already keep the global value and the rung off under a project commit_docs null (I-aoy-4, I-aoy-5). The render (9947-9981) then falls through to ` (GSD default: true)`.
- `builtin_default` is read only by the render and the `/` filter (`config_value_matches`, 15220-15229), never by a save.
- `GsdConfig::explicit_nulls` (config_json.rs:~326, filled in `parse_gsd_config` 1060-1095) holds every top-level null and every `<key>.<field>` null inside a top-level object. `GsdConfig::commit_docs` is `Option<bool>` (187), so a non-bool flat value fails the typed parse.
- serde_json has no `preserve_order` feature (Cargo.toml), so object keys display sorted as strings (`"10"` before `"2"`).

Coverage audit (item brief and coordinator notes -> plan):

| Source item | Where |
|---|---|
| Spread a global array under a project object the way gsd-core's loader does | Task 1 (I-nhf-1) |
| Stop a project `commit_docs: null` row from showing the built-in default | Task 2 (I-nhf-3, I-nhf-4) |
| Verify both against the installed loader on scratch configs (scratch `GSD_HOME`/`HOME`, never the real `~/.gsd`) | planner probe above; Task 1 step 0 re-runs both probes |
| Turn the observed loader output into regression tests | Task 1 (`global_members_beneath_spreads_a_global_array_like_deep_merge_config`, `a_global_array_beneath_a_project_object_shows_its_index_members`), Task 2 (`a_project_commit_docs_null_shows_no_builtin_default`) |
| Update the item 10 note in docs/GSD-CORE-SYNC.md `## Next sync` | Task 3 |
| Upstream read-only (tag v1.24.0 via `git show`, never checkout) | every task |
| Gates fmt / clippy / test; `rtk bypass`; path-scoped conventional commits; US spelling | every task; verification block |

Inferred decisions, recorded for audit (the run is unattended):
- [I-nhf-1, INFERRED] The spread port:
  - `global_members_beneath(global, project)` reads a global JSON array as an object whose keys are the decimal index strings (`"0"`, `"1"`, ...), whenever the project value at that level is a JSON object. This holds at the top call and at every recursion step, because `_deepMergeConfig` recurses with `base[key] ?? {}`.
  - The existing member rules apply to the index members unchanged:
    - An index key the project carries wins (or recurses when both sides are objects, or a global array beneath a project object).
    - A `null` element is left out, as I-aoy-2 leaves out a `null` member.
    - An empty array keeps nothing.
  - These still contribute nothing: a global string, number or boolean beneath a project object (`typeof base !== 'object'`), and any global value beneath a project array or scalar (the overlay replaces).
  - The callers do not change. The family loop (`fast_mode`, `models`, `model_overrides`, `effort`, `dynamic_routing.<member>`, ...) and the typed `agent_skills` row both get it through the helper, and the masking route stays `display_config_value(path, part)`.
- [I-nhf-2, INFERRED] Scope: the brief names two leftovers, so the other half of I-aoy-3 (upstream skips the project keys `__proto__`, `constructor`, `prototype`) is not ported. It stays recorded as accepted in item 10.
- [I-nhf-3, INFERRED] When the project's `commit_docs` resolves `null` (`_getConfigValue` `:116-127` through `projectExplicit` `:1229-1230`): either the flat key is present as `null`, or the flat key is absent and `planning` is an object whose `commit_docs` is `null`. In `GsdConfig` terms: `project.commit_docs.is_none()` and `project.explicit_nulls` holds `commit_docs` or `planning.commit_docs`. A nested null is recorded only when `planning` is an object, and a flat bool makes `commit_docs` `Some`. Probe 2 rows 5-6 (`{"commit_docs":true|false,"planning":{"commit_docs":null}}`) resolve the flat bool, so they do not fire.
- [I-nhf-4, INFERRED] Display:
  - In the Project view, each UNSET row of the pair (`commit_docs`, `planning.commit_docs`, not `PASSTHROUGH_CATEGORY`) gets `builtin_default = None` when I-nhf-3 holds, and nothing replaces it. `(unset)` alone is the Config tab's existing form for a row gsd-core resolves to no value (`builtin_default_for_key`'s doc comment). The loader resolves `null`, `config-get` prints `null`, and `commit` skips `.planning/` (`src/commands.cts:1678`).
  - A set row (`planning.commit_docs: false` beside a flat `null`) keeps its own value only, as today.
  - The Global view is unchanged: a global `commit_docs: null` contributes nothing (I-aoy-6), so the built-in default still applies beneath a silent project.
  - It applies with or without a global file and whatever `defaults_planning_gitignored` holds. The rung and the global value are already off under I-aoy-4/5.
  - Display only: the saved file never sees `builtin_default`.
- [I-nhf-5, INFERRED, observed, not built] A project `planning: null` keeps `(GSD default: true)` on both rows. In upstream:
  - The loader drops `commit_docs` (`_removeBlockedSectionDefaults`, `:1320`).
  - `config-get commit_docs` exits 1 with `Key not found`.
  - `commit` skips `.planning/` (`!config.commit_docs`).

  Upstream gives no single value here, so nothing is ported. This is the #5096 barrier class, and every barred row keeps its built-in default display. Task 3 records it in item 10's remaining sentence.
- [I-nhf-6, INFERRED] Counts and scope:
  - No count changes: `DEFAULTS_OPTION_COUNT`, the Modelled count, `GLOBAL_LAYER_ROWS`, `SECRET_CONFIG_KEYS` and `NON_SECRET_CONFIG_KEYS` stay as they are.
  - In Next sync only item 10 changes. Item 11 belongs to batch sibling 261201-nhe, which also edits docs/GSD-CORE-SYNC.md; the coordinator serializes the two by `files_modified`.
  - The executor edits nothing under `.planning/` except its SUMMARY. It does not touch `~/.gsd`, `~/.claude/gsd-core` or `~/projects/node/gsd-core`.
  - No release, tag or `Cargo.toml` change.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@./CLAUDE.md
@.planning/quick/261201-aoy-global-layer-member-merge-left-undone-in-item-10-by-quick-26/261201-aoy-SUMMARY.md (the analog: how the member merge and the null barriers landed, and why these two were left)

Line numbers are at HEAD f0b4e33b. Batch siblings may move them, so locate code by symbol name.

- src/state_reader/config_json.rs (read only these parts):
  - `GsdConfig` 178-330: `commit_docs` 187, `agent_skills` 293, `explicit_nulls` ~326
  - `parse_gsd_config` 1060-1095
  - `gsd_core_merges_global_family` 1253-1262
  - `global_members_beneath` and its doc 1264-1303
  - tests: `global_members_beneath_follows_deep_merge_config` 1876-1919 (the non-object assertions 1913-1916), `parse_gsd_config_records_explicit_nulls_for_the_display` 1921-1953
- @src/state_reader/config_secrets.rs `display_config_value` 166-174
- src/ui/screens/detail.rs (43k lines; read ONLY these ranges):
  - production code:
    - row render 9947-9981
    - `InheritedFrom` 13155-13171
    - `ConfigEntry` 13173-13220 (`builtin_default` doc 13190-13195)
    - commit_docs rows 13757-13768
    - defaults loop 14444-14455; `builtin_default_for_key` doc 14516-14521
    - `project_blocks_global` 14887-14942
    - `apply_global_layer` 14944-15116
    - `entries_for_cache` 15118-15153
    - `apply_planning_gitignore_rung` 15155-15199
  - tests:
    - `render_defaults_cache_to_text` 29658
    - `project_entries_of` 37335, `inherited_of` 37344
    - `a_family_both_files_carry_shows_the_global_members_merged_beneath_it` 37464-37600 (the I-aoy-3 assertion 37527-37528)
    - `a_null_commit_docs_stops_the_global_value_and_the_rung` 37753-37791, `rung_entries` 37793-37807, `the_gitignored_planning_rung_outranks_the_global_commit_docs` 37809
- docs/GSD-CORE-SYNC.md: `## Next sync` 1844; item 10 2035-2119 (its "Remaining (accepted)" paragraph 2111-2119); item 11 starts 2120.

Upstream sources (read-only, against the tag; never check out, fetch or write there):
- `git -C ~/projects/node/gsd-core show v1.24.0:src/config-loader.cts | sed -n '116,127p;363,380p;583,605p;703,710p;1226,1233p;1318,1322p'`
- `git -C ~/projects/node/gsd-core show v1.24.0:src/commands.cts | sed -n '1670,1681p'`
- `git -C ~/projects/node/gsd-core show v1.24.0:src/runtime-homes.cts | sed -n '573,575p'`
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Re-run both probes, then spread a global array beneath a project object into index members end to end (helper, row, render), commit A</name>
  <files>src/state_reader/config_json.rs, src/ui/screens/detail.rs</files>
  <precondition>`~/.claude/gsd-core/VERSION` reads `1.24.0` and `git -C ~/projects/node/gsd-core rev-parse --short=10 'v1.24.0^{commit}'` prints `9302bb79b0`.</precondition>
  <behavior>
    - config_json.rs, new test `global_members_beneath_spreads_a_global_array_like_deep_merge_config`. One assertion per Probe 1 row, comparing `global_members_beneath(&g, &p)` with `serde_json::json!` values. Each assertion's comment quotes the loadConfig result it was derived from.
      - (g `["a","b"]`, p `{"x":1}`) gives `Some({"0":"a","1":"b"})`.
      - (g `["a","b"]`, p `{"0":"z"}`) gives `Some({"1":"b"})`.
      - (g `[]`, p `{"x":1}`) gives `None`.
      - (g `[null,"b"]`, p `{"x":1}`) gives `Some({"1":"b"})`: the null element is left out (I-aoy-2).
      - (g `"ab"`, p `{"x":1}`) gives `None`; so does (g `5`, p `{"x":1}`).
      - (g `{"agent_overrides":["lo","hi"]}`, p `{"agent_overrides":{"gsd-planner":"max"}}`) gives `Some({"agent_overrides":{"0":"lo","1":"hi"}})`.
      - (g `[{"a":1},"s"]`, p `{"0":{"b":2}}`) gives `Some({"0":{"a":1},"1":"s"})`.
      - (g `{"gsd-planner":["g1","g2"]}`, p `{"gsd-planner":{"k":"v"}}`) gives `Some({"gsd-planner":{"0":"g1","1":"g2"}})`.
      - (g `["a"]`, p `["z"]`) gives `None`; so does (g `["a"]`, p `{"0":["z"]}`), where the project array member replaces.
    - In the existing `global_members_beneath_follows_deep_merge_config`, the (g `["a","b"]`, p `{"x":1}`) gives-`None` assertion is removed (the new test owns that case with the opposite answer). Its other non-object assertions (project `null`, project `"opus"`) stay.
    - detail.rs, new test `a_global_array_beneath_a_project_object_shows_its_index_members` (use `project_entries_of`, Project target):
      - Setup: project `{"fast_mode":{"x":1},"dynamic_routing":{"tier_models":{"light":"x"}},"agent_skills":{"gsd-planner":["l"]},"model_policy":{"tier":"a"}}`, global `{"fast_mode":["a","b"],"dynamic_routing":{"tier_models":["a","b"]},"agent_skills":["s1"],"model_policy":[{"api_key":"GLB-SECRET-N4Q8"}]}`.
      - The `fast_mode` and `dynamic_routing.tier_models` `PASSTHROUGH_CATEGORY` rows each appear exactly once, keep the project's own value, and have `inherited` parsing to `{"0":"a","1":"b"}` with `InheritedFrom::GlobalMembers`.
      - The typed `agent_skills` row (category not `PASSTHROUGH_CATEGORY`) has `inherited == Some(display_config_value("agent_skills", &json!({"0":"s1"})))` and `GlobalMembers`.
      - `model_policy`'s `inherited` contains `MASKED_SECRET` and not `N4Q8`.
      - Render via `render_defaults_cache_to_text` with `defaults_selected` set to the `fast_mode` row's index from `entries_for_cache`: the `fast_mode` line contains `(+ global: {"0":"a","1":"b"})`, and the whole text never contains `N4Q8`.
      - Project `{"fast_mode":["z"]}` under global `{"fast_mode":["a"]}`: the `fast_mode` row has `inherited == None`.
    - Existing assertion that changes on purpose: in `a_family_both_files_carry_shows_the_global_members_merged_beneath_it` (global `fast_mode: ["a","b"]` beneath project `{"x":1}`), the I-aoy-3 assertion becomes `members(one("fast_mode")) == json!({"0":"a","1":"b"})`, and `fast_mode` joins the `GlobalMembers` loop. Rewrite its comment to cite I-nhf-1.
    - All other existing tests stay green unchanged, notably: `global_members_beneath_follows_deep_merge_config` (minus the removed line), `a_family_gsd_core_does_not_merge_keeps_the_project_value_only`, `a_project_null_blocks_every_global_value_beneath_it`, `a_hostile_global_family_member_cannot_reach_a_cell_unescaped`, `project_view_shows_a_global_only_pass_through_family`.
  </behavior>
  <action>
**Step 0: verify against the installed loader first.** Do not copy the planner's tables blind.
- Confirm the objective's upstream line numbers with `git -C ~/projects/node/gsd-core show v1.24.0:<path>` only (never check out, fetch or write there).
- Run the planner's probe script (path in the objective; re-create it from the description if it is gone). It covers BOTH probe tables and the two `config-get` calls. `GSD_HOME` and `HOME` must point at the script's `mktemp -d` home for every node call: the loader resolves the global file as `$GSD_HOME/.gsd/defaults.json`, falling back to `os.homedir()`, so the real `~/.gsd` is never read. Run it raw (`rtk bypass bash <script>`), check that the scratch root is gone afterwards, and keep the output for the SUMMARY.
- Where a row differs from the plan's tables, the observed row wins. Encode it in the tests below and say so in the SUMMARY.

**Then RED first:** write the behavior block's new tests and the changed assertion, run them and see them fail. Implement, run green, and make one path-scoped commit. Its message ends with the session's attribution trailer lines. Never `git add -A` / `git add .`.

1. src/state_reader/config_json.rs `global_members_beneath`, per I-nhf-1:
   - The project side must still be a JSON object, else `None`.
   - The global side may be a JSON object (its members, as today) or a JSON array: its elements become members keyed by their decimal index as a `String` (`0.to_string()`, ...). Any other global value gives `None`.
   - Collect the members as `(String, &serde_json::Value)` pairs, so the loop body is shared and the global map is not cloned.
   - In the loop, the recursive arm fires when the project member is an object and the global member is an object OR an array. Every other present project member still wins. A `null` global member or element is skipped as before.
   - Doc comment:
     - Add that a global array beneath a project object is read as its index members (`"0"`, `"1"`, ...), which is what `_deepMergeConfig`'s `{ ...base }` yields for an array base (`src/config-loader.cts:363-380`). Also add that a global string or number is never spread (`typeof base !== 'object'`).
     - Cite quick task 261201-nhf, I-nhf-1.
     - In the accepted-divergence sentence, delete the I-aoy-3 array clause and keep only the prototype-key skip (I-aoy-3, I-nhf-2).
   - Add the new unit test and remove the one superseded assertion, as the behavior block says.
2. src/ui/screens/detail.rs: no production change is needed for the spread. `apply_global_layer` already routes both the family loop and the typed `agent_skills` row through the helper. If a doc comment there or on `ConfigEntry::inherited` / `InheritedFrom::GlobalMembers` says a global array beneath a project object shows nothing, correct it to cite I-nhf-1. Add the new test and change the one existing assertion with its comment, per the behavior block.
3. Gate (`rtk bypass cargo test --locked --lib`), then commit: `git commit -m "fix(quick-261201-nhf): spread a global array beneath a project object into index members, as gsd-core does" -- src/state_reader/config_json.rs src/ui/screens/detail.rs`.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib</automated>
    <automated>rtk bypass bash -c 'set -e; C=src/state_reader/config_json.rs; T=src/ui/screens/detail.rs; grep -q "fn global_members_beneath_spreads_a_global_array_like_deep_merge_config" $C; grep -q "fn a_global_array_beneath_a_project_object_shows_its_index_members" $T; test "$(sed -n "/^pub fn gsd_core_merges_global_family/,/^pub fn global_members_beneath/p" $C | grep -cF "not spread into index keys")" -eq 0; test "$(sed -n "/fn a_family_both_files_carry_shows_the_global_members_merged_beneath_it/,/^    }$/p" $T | grep -cF "is not index-spread")" -eq 0; echo T1-OK'</automated>
  </verify>
  <done>
- Step 0 ran against the installed 1.24.0 with a scratch `GSD_HOME`/`HOME`, its scratch root is deleted, and its output is kept for the SUMMARY.
- `cargo test --locked --lib` exits 0 with the two new tests, the changed assertion and the listed existing tests passing.
- Gate baselines at HEAD f0b4e33b:
  - `fn global_members_beneath_spreads_a_global_array_like_deep_merge_config` in config_json.rs [HEAD=0 EXPECT>=1]
  - `fn a_global_array_beneath_a_project_object_shows_its_index_members` in detail.rs [HEAD=0 EXPECT>=1]
  - the stale I-aoy-3 array clause in the region from `pub fn gsd_core_merges_global_family` to `pub fn global_members_beneath` (the helper's doc comment) [HEAD=1 EXPECT=0]
  - the stale I-aoy-3 comment in the `a_family_both_files_carry_shows_the_global_members_merged_beneath_it` region [HEAD=1 EXPECT=0]

  T1-OK printed.
- One commit (A) touching exactly config_json.rs and detail.rs (`git show --stat HEAD`).
  </done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: A project commit_docs that resolves null shows no built-in default in the Project view (commit B)</name>
  <files>src/ui/screens/detail.rs</files>
  <behavior>
    - detail.rs, new test `a_project_commit_docs_null_shows_no_builtin_default`. It uses `rung_entries` and finds each row as the entry with that key whose category is not `PASSTHROUGH_CATEGORY`.
      - For each project in `{"commit_docs":null}` and `{"planning":{"commit_docs":null}}`, each global in `None` and `Some({"commit_docs":false})`, and each probe in `Some(true)` and `None`, with the Project target: both the `commit_docs` and the `planning.commit_docs` rows have `builtin_default == None`, `inherited == None` and `derived_default == None` (Probe 2 rows 1-3 and 8: the loader resolves `null`).
      - Project `{"commit_docs":null,"planning":{"commit_docs":false}}`, no global, probe `None` (Probe 2 row 4, resolves `null`):
        - the `commit_docs` row has `builtin_default == None`;
        - the `planning.commit_docs` row keeps value `false` and kind `Bool`.
      - Controls where the predicate must not fire (no global, probe `None`):
        - Project `{}`: both rows keep `builtin_default == Some("true")`.
        - Project `{"commit_docs":true,"planning":{"commit_docs":null}}` (Probe 2 row 5, resolves `true`): the unset `planning.commit_docs` row keeps `builtin_default == Some("true")`.
      - Global target, project `{"commit_docs":null}`, global `{"commit_docs":null}`: both Global-view rows keep `builtin_default == Some("true")`. A global null contributes nothing (I-aoy-6), so the Global view is unchanged.
      - Render via `render_defaults_cache_to_text` (project `{"commit_docs":null}`, no global, probe unset, `defaults_selected` = the `commit_docs` row's index from `entries_for_cache`):
        - every line containing `commit_docs` contains `(unset)` and no `(GSD default:`;
        - with project `{}` the `commit_docs` line contains `(GSD default: true)`.
    - Existing tests stay green unchanged: `a_null_commit_docs_stops_the_global_value_and_the_rung`, `the_gitignored_planning_rung_outranks_the_global_commit_docs`, `a_flat_global_spelling_feeds_its_typed_row`, the `parallelization` row tests that call `build_defaults_entries` directly, and the Task 1 tests.
  </behavior>
  <action>
RED first, then implement. Make one path-scoped commit; its message ends with the session's attribution trailer lines.

1. src/ui/screens/detail.rs: add `fn apply_project_commit_docs_null(entries: &mut [ConfigEntry], project: &crate::state_reader::config_json::GsdConfig)` next to `apply_planning_gitignore_rung`, per I-nhf-3 and I-nhf-4.
   - When `project.commit_docs.is_none()` and `project.explicit_nulls` holds `commit_docs` or `planning.commit_docs`, set `builtin_default = None` on every row keyed `commit_docs` or `planning.commit_docs` whose category is not `PASSTHROUGH_CATEGORY` and that is unset (`ConfigValueKind::Unset(_)` or `Null`, or an empty value: the same unset test `apply_planning_gitignore_rung` uses).
   - Leave `inherited`, `inherited_from`, `value` and `kind` untouched.
   - Doc comment:
     - gsd-core v1.24.0 returns the project's own `commit_docs` before the gitignore rung, the global file and the built-in default (`projectExplicit`, `src/config-loader.cts:1229-1230`, via `_getConfigValue` `:116-127`). A present `null` therefore resolves `null`: `config-get commit_docs` prints `null`, and `commit` skips `.planning/` (`src/commands.cts:1678`).
     - So neither row may claim `(GSD default: true)`, and `(unset)` alone is the tab's form for a row gsd-core resolves to no value.
     - It covers the Project view only, display only.
     - Cite quick task 261201-nhf, I-nhf-3, I-nhf-4 (closing I-aoy-7).
2. `entries_for_cache`: in the `DefaultsEditTarget::Project` branch, after the rung, call it whenever `cache.defaults_config` is `Some`, independent of the global file and the probe. Extend `entries_for_cache`'s doc comment by one sentence on this step.
3. Correct the claims this makes stale:
   - `ConfigEntry::builtin_default`'s doc: it is also cleared on the Project view's unset commit_docs rows when the project's own `commit_docs` resolves `null`.
   - `apply_planning_gitignore_rung`'s doc: where it describes the project-null case, point to the new function for the default.
4. Add the test from the behavior block.
5. Gate (`rtk bypass cargo test --locked --lib`), then commit: `git commit -m "fix(quick-261201-nhf): a project commit_docs null shows no built-in default, as gsd-core resolves null" -- src/ui/screens/detail.rs`.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib</automated>
    <automated>rtk bypass bash -c 'set -e; T=src/ui/screens/detail.rs; grep -q "fn apply_project_commit_docs_null" $T; grep -q "fn a_project_commit_docs_null_shows_no_builtin_default" $T; test "$(sed -n "/^fn entries_for_cache/,/^}$/p" $T | grep -c "apply_project_commit_docs_null(")" -ge 1; echo T2-OK'</automated>
  </verify>
  <done>
- `cargo test --locked --lib` exits 0 with the new test and the listed existing tests passing.
- Gate baselines at HEAD f0b4e33b:
  - `fn apply_project_commit_docs_null` in detail.rs [HEAD=0 EXPECT>=1]
  - `fn a_project_commit_docs_null_shows_no_builtin_default` in detail.rs [HEAD=0 EXPECT>=1]
  - `apply_project_commit_docs_null(` inside `fn entries_for_cache` [HEAD=0 EXPECT>=1]

  T2-OK printed.
- One commit (B) touching exactly detail.rs.
  </done>
</task>

<task type="auto">
  <name>Task 3: Update the item 10 note in the sync record (commit C), run every gate, write the SUMMARY</name>
  <files>docs/GSD-CORE-SYNC.md</files>
  <action>
**docs/GSD-CORE-SYNC.md, one commit (C).** In `## Next sync`, item 10 (`10. **Global layer for pass-through families (deferred at 261124-fox).**`), replace only the **Remaining (accepted).** paragraph (2111-2119 at HEAD). Keep every other line of item 10, including the 89j and aoy "What landed" bullets.

1. Open with: the array half of I-aoy-3 and I-aoy-7 are **done at quick task 261201-nhf**, against gsd-core v1.24.0, re-read at the tag and probed against the installed 1.24.0 loader with `GSD_HOME` at a scratch home. The refs are `src/config-loader.cts:363-380` `_deepMergeConfig`, `:1229-1230` `projectExplicit` and `src/commands.cts:1678` `resolveCommitDocsPolicy`. Use the line numbers Task 1 step 0 confirmed. Then two bullets in the file's style:
   - (I-nhf-1) A global array beneath a project object shows its index members in ` (+ global: …)`, as `_deepMergeConfig`'s `{ ...base }` spreads an array base. The probe: `fast_mode` `["a","b"]` beneath `{"x":1}` merges to `{"0":"a","1":"b","x":1}` and shows `(+ global: {"0":"a","1":"b"})`.
     - This holds at any depth and for the typed `agent_skills` row.
     - An index key the project carries wins, and `null` elements are left out.
     - A global string or number is never spread, and a project array still replaces.
   - (I-nhf-3, I-nhf-4) When the project's own `commit_docs` resolves `null`, both unset rows show `(unset)` with no `(GSD default: true)`. That is a flat `null`, or no flat key and `planning.commit_docs: null`. The loader resolves `null`, `config-get commit_docs` prints `null`, and `commit` skips `.planning/`.
     - The Global view is unchanged.
     - The helper is `apply_project_commit_docs_null`.
2. Then a new **Remaining (accepted).** paragraph:
   - (I-aoy-3, I-nhf-2) Upstream's skip of the project keys `__proto__`, `constructor` and `prototype` is not ported. It is a hand-edit-only shape.
   - (I-nhf-5) A project `planning: null` keeps `(GSD default: true)` on both rows, and nothing is ported, because upstream gives no single value:
     - the loader drops `commit_docs` (`_removeBlockedSectionDefaults`, `:1320`);
     - `config-get commit_docs` exits 1 with `Key not found`;
     - `commit` skips `.planning/`.
   - Keep the existing sentence that the `parallelization` object form joined item 2 and is done there (261201-89l).
3. Touch nothing else:
   - no other Next-sync item (item 11 belongs to batch sibling 261201-nhe);
   - no count, header, baseline or delta section.

   US spelling throughout.
4. Commit: `git commit -m "docs(quick-261201-nhf): close the item 10 leftovers in the sync record" -- docs/GSD-CORE-SYNC.md`. The message ends with the session's attribution trailer lines.

**Final gates.** Run every gate on the final tree, raw (`rtk bypass`):
- `cargo fmt --check`
- `cargo clippy --all-targets --locked -- -D warnings`
- `cargo test --locked --no-fail-fast`: sum the raw `test result:` lines. tests/driver_router_conformance.rs runs against the installed gsd-core 1.24.0 and must report all passed with no skip.

Fix anything red inside this item's scope as a new path-scoped commit, never an amend. A wall-clock flake outside this item's files belongs to batch sibling 261201-nhg: re-run once and report it.

**SUMMARY.** Write `.planning/quick/261201-nhf-global-layer-leftovers-item-10-note-from-261201-aoy-spread-a/261201-nhf-SUMMARY.md` with:
- the commits;
- the re-verified upstream line numbers and the Task 1 step 0 probe output (both tables and the `config-get` calls), noting any row that differed from the plan;
- I-nhf-1..6 as applied, plus any deviation;
- the gate results;
- a user note: a global list under a project's own object now shows its numbered members as `(+ global: …)`, and a project `commit_docs: null` no longer claims `(GSD default: true)`.

If the harness refuses that write from an isolated worktree, write it to the scratchpad and say so; the coordinator copies it. End with a clean `git status` for the paths in `files_modified`.
  </action>
  <verify>
    <automated>rtk bypass bash -c 'set -e; D=docs/GSD-CORE-SYNC.md; R="$(awk "/^## Next sync/{f=1;next} f" $D)"; I10="$(printf "%s\n" "$R" | awk "/^10\. /{f=1} /^11\. /{f=0} f")"; for t in 261201-nhf "commands.cts:1678" apply_project_commit_docs_null __proto__ "Remaining (accepted)"; do printf "%s\n" "$I10" | grep -qF -- "$t" || { echo "item 10 lacks $t"; exit 1; }; done; for n in 1 2 3 4 5 6 7 8 9 10 11; do printf "%s\n" "$R" | grep -qE "^$n\. \*\*" || { echo "MISSING item $n"; exit 1; }; done; echo DOC-OK'</automated>
    <automated>rtk bypass cargo fmt --check</automated>
    <automated>rtk bypass cargo clippy --all-targets --locked -- -D warnings</automated>
    <automated>rtk bypass cargo test --locked --no-fail-fast</automated>
  </verify>
  <done>
- Gate baselines at HEAD f0b4e33b:
  - item 10 region contains `261201-nhf` [HEAD=0 EXPECT>=1]
  - item 10 region contains `commands.cts:1678` [HEAD=0 EXPECT>=1]
  - item 10 region contains `apply_project_commit_docs_null` [HEAD=0 EXPECT>=1]

  Two invariants, not deliverable gates: they pass at HEAD and must still pass.
  - item 10 region contains `__proto__` and `Remaining (accepted)` [HEAD=1 EXPECT>=1]
  - Next-sync items 1-11 present

  DOC-OK printed.
- `cargo fmt --check`, clippy with `-D warnings` and `cargo test --locked --no-fail-fast` are clean. The conformance test reports all passed against the installed 1.24.0, and the sync-record tie tests pass.
- Commit C touches only docs/GSD-CORE-SYNC.md.
- 261201-nhf-SUMMARY.md exists.
- `git status` shows no stray change to the paths in `files_modified`.
  </done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| `$GSD_HOME/.gsd/defaults.json` -> Config-tab Project view | Hand-edited, untrusted JSON. A global array's elements (values and nested member names) are now drawn as index members beside a project's own row, and may hold API keys under secret-named nested members. |
| project `.planning/config.json` -> Project view | Untrusted JSON. Its commit_docs nulls now steer whether the built-in default is drawn; display only. |
| Project view -> config.json / defaults.json save | Neither the spread members nor a cleared `builtin_default` may reach a saved file. |
| Task 1 step 0 probe -> the user's GSD state | The probe runs the real installed loader; it must read and write scratch files only. |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-nhf-01 | Information disclosure | ` (+ global: …)` built from a spread global array | high | mitigate | The annotation is still built only by `display_config_value(path, part)` (T-aoy-01's route), which masks secret-named members at any depth. Task 1's test puts `GLB-SECRET-N4Q8` under a global `model_policy: [{"api_key": …}]` beneath a project `model_policy` object, and asserts that neither the entry nor the rendered text contains it. |
| T-nhf-02 | Spoofing (terminal escape) | array element values drawn in the annotation | medium | mitigate | No render change: the `GlobalMembers` arm draws through `shown`, and index keys are digits. The existing `a_hostile_global_family_member_cannot_reach_a_cell_unescaped` stays green. |
| T-nhf-03 | Tampering | cleared `builtin_default`, spread members vs saves | low | mitigate | Both live only in `ConfigEntry` display fields. Project saves go through gsd-tools `config-set`, and the Global save serializes `GsdConfig`, never `ConfigEntry`. The existing save and round-trip tests (config_json null-barrier save tests, `tests/config_set_roundtrip.rs`) stay green in Task 3's full run. |
| T-nhf-04 | Repudiation | displayed value vs what gsd-core resolves | low | mitigate | Both rules are cited ports of v1.24.0 (`config-loader.cts` :116-127, :363-380, :1229-1230; `commands.cts:1678`). The planner probed the installed loader and Task 1 step 0 re-probes it, every observed row is a test, and the one remaining divergence plus the `planning: null` observation are named in item 10. |
| T-nhf-05 | Tampering | step 0 probe touching real GSD state | medium | mitigate | `GSD_HOME` and `HOME` point at a `mktemp -d` home for every node call (upstream `resolveGsdHome` = `GSD_HOME \|\| os.homedir()`). Files are written only under the scratch root, which is deleted on exit. The done criteria check that it is gone. |
| T-nhf-06 | Denial of service | index map built from a large global array per redraw | low | accept | The input is a config already parsed in memory (read cap 4 MiB, serde_json recursion limit 128). The work is linear in the array, the same order as drawing the global-only row, which already renders it whole. |
| T-nhf-SC | Tampering | npm/pip/cargo installs | high | accept | This plan installs no package and adds no dependency (`Cargo.toml` / `Cargo.lock` untouched), so there is nothing to gate. |
</threat_model>

<verification>
- `rtk bypass cargo fmt --check` clean.
- `rtk bypass cargo clippy --all-targets --locked -- -D warnings` clean.
- `rtk bypass cargo test --locked --no-fail-fast` green, including tests/driver_router_conformance.rs (all passed against the installed gsd-core 1.24.0).
- T1-OK, T2-OK and DOC-OK printed.
- `git log --oneline f0b4e33b..HEAD -- src/state_reader/config_json.rs src/ui/screens/detail.rs docs/GSD-CORE-SYNC.md` shows commits A, B and C, plus any path-scoped fix commits.
- Nothing under `.planning/ROADMAP.md`, `.planning/STATE.md`, `.planning/phases/`, `Cargo.toml` or `Cargo.lock` changed.
- No probe scratch root is left behind, and the real `~/.gsd/defaults.json` is untouched.
</verification>

<success_criteria>
- Project `fast_mode: {"x":1}` under a global `fast_mode: ["a","b"]` shows `{"x":1} (+ global: {"0":"a","1":"b"})`, matching the loader's `{"0":"a","1":"b","x":1}`. The same holds one level down (`effort.agent_overrides`), for `dynamic_routing.tier_models` and for the typed `agent_skills` row. A project array or a global string still shows no global members.
- A project `commit_docs: null` (or `planning.commit_docs: null` with no flat key) shows `commit_docs (unset)` and `planning.commit_docs (unset)` with no `(GSD default: true)`, matching the loader's `null`. `{}` still shows `(GSD default: true)`, and the Global view is unchanged.
- docs/GSD-CORE-SYNC.md Next-sync item 10 records both as done at 261201-nhf, with v1.24.0 refs and the remaining accepted divergence. Every count and tie test in the record still agrees with the code.
</success_criteria>

<output>
Create `.planning/quick/261201-nhf-global-layer-leftovers-item-10-note-from-261201-aoy-spread-a/261201-nhf-SUMMARY.md` when done.
</output>
