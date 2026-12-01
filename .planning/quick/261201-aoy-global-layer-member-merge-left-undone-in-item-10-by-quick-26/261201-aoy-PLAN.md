---
quick_id: 261201-aoy
mode: quick-batch
phase: quick-261201-aoy
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/config_json.rs
  - src/ui/screens/detail.rs
  - docs/GSD-CORE-SYNC.md
autonomous: true
requirements: [QUICK-261201-aoy]

must_haves:
  truths:
    - "Project view of the Config tab: when the project's config.json and `$GSD_HOME/.gsd/defaults.json` both carry an object at a path gsd-core v1.24.0 merges from the global file (`model_overrides`, `effort`, `models`, `model_profile_overrides`, `model_policy`, `granularities`, `fast_mode`, a `dynamic_routing.<member>`, and the typed `agent_skills` row), the project's row keeps its own value and shows ` (+ global: <members>)` beside it in magenta: exactly the global members `_deepMergeConfig` keeps beneath the project, recursively. A project member wins, including a project `null` member or a project array; arrays replace and never concatenate; secret-named members are masked. No annotation when no member survives. The Global view, every mutation arm and the saved file are unchanged."
    - "A family gsd-core never takes from the global file (`agent_tools`, `execute`, `review.models`, `mempalace`) shows the project's value only, with no annotation and no second row."
    - "A project `null` hides every global value gsd-core would not use: a `null` at the row's own path (`dynamic_routing.enabled`, `workflow.research`, `parallelization.plan_level`, `context_window`, `response_language`), at its first segment (`dynamic_routing`, `agent_skills`, `parallelization`), at its flat spelling (`research`, `plan_checker`, ...) or at either `commit_docs` spelling. No global-only `dynamic_routing.<member>` row appears under a project `dynamic_routing: null`. A project `commit_docs` null at either spelling also stops the gitignored-`.planning/` rung. A global flat `commit_docs: null` leaves both commit_docs rows with no global value."
    - "docs/GSD-CORE-SYNC.md: Next-sync item 10's remainder is marked done at quick task 261201-aoy, with v1.24.0 file:line refs and the remaining accepted divergences. The I-fox-4/I-fox-6 bullets, the Pass-through intro and the `parallelization` inheritance bullet no longer contradict the code. No other Next-sync item is edited and no count changes."
    - "Gates: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` (including tests/driver_router_conformance.rs against the installed gsd-core 1.24.0) are clean."
  artifacts:
    - path: src/state_reader/config_json.rs
      provides: "global_members_beneath (port of what _deepMergeConfig keeps of the global value beneath the project's) and GsdConfig::explicit_nulls (display-only record of the project's explicit nulls)"
      contains: "pub fn global_members_beneath"
    - path: src/ui/screens/detail.rs
      provides: "InheritedFrom::GlobalMembers and its ` (+ global: …)` render, the member merge in apply_global_layer, null-barrier blocking in project_blocks_global, the family loop and the rung"
      contains: "GlobalMembers"
    - path: docs/GSD-CORE-SYNC.md
      provides: "Next-sync item 10 remainder closed; corrected fox, Pass-through and parallelization prose"
      contains: "261201-aoy"
  key_links:
    - from: src/state_reader/config_json.rs
      to: src/ui/screens/detail.rs
      via: "apply_global_layer calls global_members_beneath for a pass-through family both files carry and for the typed agent_skills row, then sets inherited_from = InheritedFrom::GlobalMembers"
      pattern: "global_members_beneath"
    - from: src/state_reader/config_json.rs
      to: src/ui/screens/detail.rs
      via: "parse_gsd_config fills GsdConfig::explicit_nulls; project_blocks_global, apply_global_layer's family loop and commit_docs resolution, and apply_planning_gitignore_rung read it"
      pattern: "explicit_nulls"
---

<objective>
Close the remainder of docs/GSD-CORE-SYNC.md Next-sync item 10, which quick task 261201-89j left open (I-89j-2 / musk M-0063, I-89j-7 / musk M-0064). Make the Config tab's Project view show the per-member merge gsd-core v1.24.0 actually uses when the project and the global file both carry the same object family. Make it respect every project `null` barrier, so the view never shows a global value gsd-core would not use.

Purpose: today a project with `model_overrides: {"gsd-planner": "opus"}` hides the global `gsd-executor: "haiku"` that gsd-core still applies. A project `dynamic_routing: null` or `agent_skills: null` (or `workflow.research: null`, flat `research: null`, `commit_docs: null`, ...) still shows the global value, although gsd-core ignores it.

Output: two code commits (A: member merge; B: null barriers) and one docs commit (C), then 261201-aoy-SUMMARY.md.

## Verified upstream facts (planner, 2026-12-01; read-only `git -C ~/projects/node/gsd-core show v1.24.0:src/config-loader.cts`, tag 9302bb79b0)

- `:363-380` `_deepMergeConfig(base, overlay)`, overlay = project:
  - A `null`/`undefined` overlay returns itself, so a project `null` replaces the global value.
  - If either side is not `typeof 'object'`, the overlay wins.
  - Otherwise `{...base}`, then for each overlay key: a non-null, non-array object recurses with `base[key] ?? {}`, and anything else (scalar, array, `null`) replaces.
  - Arrays replace; they never concatenate.
  - Overlay keys `__proto__`, `constructor` and `prototype` are skipped.
- `:583-605` `_globalDefaultsLayer`:
  - An unaliased key of `GLOBAL_DEFAULTS_RESOLUTION_KEYS` (`model_overrides`, `models`, `granularities`, `dynamic_routing`, `effort`, `fast_mode`, `agent_skills`, `model_profile_overrides`, `model_policy`, `context_window`, `response_language`, ...) is copied whole.
  - An aliased key is read through `_getConfigValue(global, key, {section, field})` (`:589-597`). A `null` result contributes nothing, so a global flat `commit_docs: null` decides and `planning.commit_docs` is never consulted.
- `:703-710` `_underGlobalDefaults` = `_deepMergeConfig(_globalDefaultsLayer(global), projectParsed)` (called at `:1150`), so the merge recurses to any depth.
- `:116-127` `_getConfigValue`: `parsed[key] !== undefined` decides, so a flat project `null` is returned. The `?? defaults.x` that follows then yields the built-in default, never the global value. Example: project flat `research: null` gives `true` under a global `workflow.research: false`.
- `:1229-1230` the commit_docs rung: `projectExplicit = _getConfigValue(projectParsed, 'commit_docs', planning.commit_docs)`; `!== undefined` wins, so a project `null` at either spelling resolves `null`. That means neither the global value nor the rung applies.
- `:1268-1290` projections: `model_overrides`, `models`, `granularities`, `dynamic_routing`, `model_profile_overrides`, `model_policy`, `effort` and `fast_mode` are `parsed[k] || null`; `agent_skills` is `|| {}`; `response_language` is `get(..) || null`.
- `src/configuration.cts:210-212` `isConfigSection` = non-null, non-array object.

## Probe against the installed gsd-core 1.24.0 (planner ran it; Task 3 re-runs it)

Setup: a scratch dir with `GSD_HOME=<scratch>/home` (never the real `~/.gsd`) and `<scratch>/proj` as a `git init` repo with `.planning/config.json`. Each run calls `node -e "require('$HOME/.claude/gsd-core/bin/lib/config-loader.cjs').loadConfig('<scratch>/proj')"` and prints the named keys. The loader rewrote none of the project files.

Probe 1, global: `{"model_overrides":{"gsd-planner":"sonnet","gsd-executor":"haiku"},"effort":{"agent_overrides":{"gsd-planner":"high","gsd-executor":"low"},"routing_tier_defaults":{"light":"low"}},"agent_skills":{"gsd-planner":["skills/global"],"gsd-executor":["skills/exec"]},"dynamic_routing":{"enabled":true,"max_escalations":3,"tier_models":{"light":"haiku","heavy":"opus"}},"models":{"research":"opus","plan":"sonnet"},"context_window":500000,"response_language":"de","workflow":{"research":false},"agent_tools":{"x":["Read"]},"fast_mode":["a","b"]}`

| project config.json | loadConfig result |
|---|---|
| `{"model_overrides":{"gsd-planner":"opus"},"effort":{"agent_overrides":{"gsd-planner":"max"}},"agent_skills":{"gsd-planner":["skills/local"]},"dynamic_routing":{"tier_models":{"light":"sonnet"}},"models":{"plan":null},"fast_mode":{"x":1}}` | model_overrides `{"gsd-planner":"opus","gsd-executor":"haiku"}`; effort `{"agent_overrides":{"gsd-planner":"max","gsd-executor":"low"},"routing_tier_defaults":{"light":"low"}}`; agent_skills `{"gsd-planner":["skills/local"],"gsd-executor":["skills/exec"]}` (no concat); dynamic_routing `{"enabled":true,"max_escalations":3,"tier_models":{"light":"sonnet","heavy":"opus"}}`; models `{"research":"opus","plan":null}`; fast_mode `{"0":"a","1":"b","x":1}` (array spread, I-aoy-3); agent_tools `null` (never global) |
| `{"dynamic_routing":null,"agent_skills":null,"model_overrides":null,"context_window":null,"response_language":null,"workflow":{"research":null}}` | dynamic_routing `null`; agent_skills `{}`; model_overrides `null`; context_window `200000` (built-in); response_language `null`; research `true` (built-in) |
| `{"dynamic_routing":{"enabled":null,"tier_models":null},"agent_skills":{"gsd-planner":null},"effort":{"agent_overrides":null}}` | dynamic_routing `{"enabled":null,"max_escalations":3,"tier_models":null}`; agent_skills `{"gsd-planner":null,"gsd-executor":["skills/exec"]}`; effort `{"agent_overrides":null,"routing_tier_defaults":{"light":"low"}}` |
| `{"research":null}` | research `true` (global `false` not used) |

Probe 2, global: `{"commit_docs":false,"parallelization":{"enabled":false,"plan_level":false},"workflow":{"research":false,"plan_check":false},"context_window":500000,"dynamic_routing":{"enabled":true}}`

| project config.json | loadConfig result |
|---|---|
| `{}` | commit_docs false, parallelization false, research false, plan_checker false, dynamic_routing `{"enabled":true}` |
| `{"commit_docs":null}` / `{"planning":{"commit_docs":null}}` | commit_docs `null` |
| `{"parallelization":null}` | parallelization `true` (built-in) |
| `{"research":null,"plan_checker":null}` | research `true`, plan_checker `true` (built-in) |
| `{"dynamic_routing":{}}` | dynamic_routing `{"enabled":true}` |
| `{"dynamic_routing":{"enabled":null}}` | dynamic_routing `{"enabled":null}` |

## This build at HEAD 6fa5e55e

- `apply_global_layer` (detail.rs:14754-14873):
  - Its typed-row loop fills `inherited` on unset `GLOBAL_LAYER_ROWS` rows (26 rows).
  - Its family loop (14830-14859) adds a global-only row only when the project lacks the path. A family both files carry keeps the project's value with no annotation (I-89j-2).
- `project_blocks_global` (14717-14747) sees only `null_barrier_sections` (the five #5096 sections), the other commit_docs spelling, parallelization flag/malformed, and a NON-null flat alias (`!v.is_null()`, line 14745). Typed `Option` fields parse a project `null` as absent, so `dynamic_routing: null`, `agent_skills: null`, `dynamic_routing.enabled: null`, `workflow.research: null`, `context_window: null`, `response_language: null`, `parallelization: null`, `commit_docs: null` and flat `research: null` all still show the global value.
- The global-only family loop adds `dynamic_routing.<member>` rows under a project `dynamic_routing: null`.
- `apply_planning_gitignore_rung` (14919-14948) shows the rung under a project `commit_docs: null`.
- The commit_docs resolution (14808-14814) falls to the global `planning.commit_docs` under a global flat `commit_docs: null` (the second half of I-89j-7).
- The render (9811-9826) draws `inherited` whenever it is `Some`, through `shown`, labelled by `InheritedFrom` (12989-12998: `GlobalFile`, `GitignoredPlanning`). The `/` filter already searches `inherited` (`config_value_matches` 14968-14977).
- serde_json has no `preserve_order` feature here (Cargo.toml), so a displayed object's keys are sorted.

Coverage audit (item brief, batch rules -> plan):

| Source item | Where |
|---|---|
| Per-member merge of a family both files carry, as gsd-core does (not only the project value) | Task 1 (I-aoy-1, I-aoy-2) |
| Respect project `null` barriers (e.g. `dynamic_routing`, `agent_skills`): never show a global value gsd-core would not use | Task 2 (I-aoy-4, I-aoy-5, I-aoy-6) |
| Verify the merge rules against gsd-core v1.24.0's config loader (read only) | planner facts and probe above; Task 3 step 0 re-verifies |
| Tests: member merge (project member wins, global-only member with global provenance) | Task 1 `a_family_both_files_carry_shows_the_global_members_merged_beneath_it`, `global_members_beneath_follows_deep_merge_config` |
| Tests: project null barrier (no global value under it) | Task 2 `a_project_null_blocks_every_global_value_beneath_it`, `a_null_commit_docs_stops_the_global_value_and_the_rung`, `parse_gsd_config_records_explicit_nulls_for_the_display` |
| Tests: a family upstream does NOT member-merge stays project-only | Task 1 `a_family_gsd_core_does_not_merge_keeps_the_project_value_only` |
| Update the `## Next sync` note in docs/GSD-CORE-SYNC.md | Task 3 |
| Mark inferred decisions [INFERRED]; cite upstream file:line | I-aoy-1..9 below; Task 3 writes them into item 10 |
| Gates fmt / clippy / test incl. conformance; RTK `rtk bypass`; path-scoped conventional commits; US spelling | every task; verification block |

Inferred decisions, recorded for audit (the human is unavailable):
- [I-aoy-1, INFERRED] Display:
  - The project's row keeps its own value. The global members gsd-core merges beneath it are drawn beside it as ` (+ global: <members>)` in magenta, through `shown`, with secret-named members masked by `display_config_value(path, members)`.
  - This uses a new `InheritedFrom::GlobalMembers`. The `+` tells it apart from the ` (global: …)` of an unset row, where the global value is the whole value.
  - No per-member rows: each pass-through family stays one row, so the row census, sorting, mutation arms and save path are untouched. The help stays `PASSTHROUGH_HELP` (still true: the row is present in the project's file).
  - It applies to every path `gsd_core_merges_global_family` accepts and to the typed `agent_skills` row, the only object-valued `GLOBAL_LAYER_ROWS` row.
  - The six `parallelization.*` member rows are already merged per member.
- [I-aoy-2, INFERRED] `global_members_beneath(global, project)` is the part of `global` that `_deepMergeConfig(global, project)` keeps:
  - It returns `Some` only when both are JSON objects and at least one member survives.
  - A global member absent from the project is kept whole.
  - Where both members are objects, it recurses and keeps the result if non-empty.
  - Any other project member (scalar, array, `null`) wins and drops the global one.
  - A `null` global member is left out: no consumer reads it differently from an absent one, as 89j already skips a top-level global `null`.
- [I-aoy-3, INFERRED, accepted divergence] A global non-object family value (an array) beneath a project object: upstream spreads the array's indexes into the merged object (probe: `fast_mode` `{"0":"a","1":"b","x":1}`); the view shows the project's value only. A project member named `__proto__`, `constructor` or `prototype` hides the global member of that name, while upstream skips the project's. Both are hand-edit-only shapes.
- [I-aoy-4, INFERRED] Project null barriers:
  - `GsdConfig` gains `#[serde(skip)] explicit_nulls: Vec<String>`. It is display only and never serialized. The save path keeps using `null_barrier_sections`.
  - `parse_gsd_config` fills it with every top-level key whose value is JSON `null` and every `<key>.<field>` whose value is `null` inside a top-level object. That is the depth of every typed global-layer row. Deeper family members keep their `null` inside the raw `extra` value, which `global_members_beneath` already honors.
  - A typed global-layer row inherits nothing when the project nulls any of: its path, its path's first segment, its flat alias spelling (any present flat key, `null` included, `:116-127`), or, for the commit_docs pair, either spelling (`:1229`).
  - The family loop adds no global-only row under a project `null` first segment (`dynamic_routing: null`, `:1274`).
  - This replaces fox's rule that a flat project `null` does not block. The probe shows it does.
- [I-aoy-5, INFERRED] A project `null` at either commit_docs spelling stops the gitignored-`.planning/` rung (`projectExplicit` is `null`, not `undefined`, `:1229-1230`).
- [I-aoy-6, INFERRED; bug found while planning] A global flat `commit_docs: null` decides (`:589-597`), so both commit_docs rows inherit nothing even when the global `planning.commit_docs` is set. This reads `global.explicit_nulls` and closes the second half of I-89j-7.
- [I-aoy-7, INFERRED, accepted divergence] An unset row under a project barrier keeps today's built-in-default display. That matches the loader for `research`, `plan_check`, `context_window`, `parallelization` and `agent_skills` (`{}`). For a project `commit_docs: null`, the loader resolves `null` while the row reads `(GSD default: true)`. This is recorded in item 10, not built.
- [I-aoy-8, INFERRED] Counts and the sync record:
  - No count changes: `DEFAULTS_OPTION_COUNT`, the Modelled count, `GLOBAL_LAYER_ROWS` (26), `SECRET_CONFIG_KEYS` and `NON_SECRET_CONFIG_KEYS` stay as they are.
  - In Next sync, only item 10's text changes. Item 11 belongs to batch sibling 261201-aox, which edits the same section; the coordinator serializes the two by `files_modified`.
- [I-aoy-9, INFERRED] musk:
  - The planner ran `musk reinstate` for M-0063 and M-0064 in the main checkout's `.planning/musk/ledger.jsonl`. It is uncommitted; the file also carries phase 40's uncommitted `pass` line, so the orchestrator commits it.
  - The executor does not edit `.planning/` (except writing the SUMMARY), `~/.gsd/defaults.json`, `~/.claude/gsd-core` or `~/projects/node/gsd-core`.
  - It does not touch `.planning/ROADMAP.md`, `.planning/STATE.md` or `.planning/phases/39-*` / `40-*`.
  - No release, tag or `Cargo.toml` version bump.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@./CLAUDE.md
@.planning/quick/261201-89j-global-layer-for-pass-through-families-docs-gsd-core-sync-md/261201-89j-SUMMARY.md (the analog: how the global layer for pass-through families landed and why this remainder was left)

Line numbers are at HEAD 6fa5e55e. Phase 40 runs in parallel and may move them, so locate by symbol name.

- @src/state_reader/config_json.rs (read only these parts):
  - `GsdConfig` 178-320, including `agent_skills` 293 and `null_barrier_sections` 309-316
  - `NULL_BARRIER_SECTIONS` 382, `DynamicRoutingConfig` 587-601
  - `parse_gsd_config` 1050-1074, `serialize_gsd_config` 1101-1112
  - `GLOBAL_DEFAULTS_RESOLUTION_KEYS` 1117-1144, `CONFIG_KEY_ALIASES` 1148-1174
  - `gsd_core_honors_global_default` 1193-1211, `gsd_core_merges_global_family` 1229-1238
  - tests: the null-barrier save tests near 1740, `gsd_core_merges_global_family_matches_the_v1_24_0_loader` 1813
- @src/state_reader/config_secrets.rs (`UNSET_LABEL`, `MASKED_SECRET`, `display_config_value` 166)
- src/ui/screens/detail.rs (42k lines; read ONLY these ranges):
  - production code:
    - row render 9806-9840 (`inherited` arm 9811-9826)
    - `InheritedFrom` 12989-12998; `ConfigEntry` 13000-13043 (`inherited` doc 13024-13031)
    - `opt_json_readonly` 13136-13143; `agent_skills` row 13748-13751
    - `PASSTHROUGH_CATEGORY` / `PASSTHROUGH_HELP` 14440-14450; `passthrough_pairs` 14460-14567; `append_passthrough_entries` 14593-14624
    - `GLOBAL_LAYER_ROWS` 14633-14683; `flat_alias_of` 14687-14698; `global_flat_spelling_of` 14705-14710
    - `project_blocks_global` 14712-14747; `apply_global_layer` 14749-14873; `entries_for_cache` 14875-14909; `apply_planning_gitignore_rung` 14911-14948
    - `config_value_matches` and its doc 14950-14977
  - tests:
    - `render_defaults_cache_to_text` 29402
    - fox tests 36690-36823
    - `GLOBAL_FAMILY_PROJECT` / `GLOBAL_FAMILY_GLOBAL` 36825-36837; `project_view_shows_a_global_only_pass_through_family` 36839-36935 (the `effort` assertion 36891-36894)
    - `a_hostile_global_family_member_cannot_reach_a_cell_unescaped` (ends 37063); `project_entries_of` 37066; `inherited_of` 37075
    - `a_flat_global_spelling_feeds_its_typed_row` 37084-37159; `an_unset_agent_skills_row_inherits_the_global_map` 37161-37177
    - `rung_entries` 37179; `the_gitignored_planning_rung_outranks_the_global_commit_docs` 37195 onward
- @docs/GSD-CORE-SYNC.md (2017 lines; read only these parts):
  - v1.23.0 delta I-fox-4 bullet 428-439, I-fox-6 bullet 440-446
  - Model & Pipeline `parallelization` inheritance bullet 1637-1645
  - Pass-through intro 1779-1799
  - Next sync 1834-2017 (item 10 at 1957-2004, its "What remains" 1996-2004)

Upstream sources (read-only, against the tag; never check out, fetch or write there):
- `git -C ~/projects/node/gsd-core show v1.24.0:src/config-loader.cts | sed -n '116,127p;363,380p;583,605p;703,710p;1145,1152p;1226,1233p;1266,1292p'`
- `git -C ~/projects/node/gsd-core show v1.24.0:src/configuration.cts | sed -n '208,213p'`
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: A family both files carry shows the global members gsd-core merges beneath it, end to end (merge port, row, render), commit A</name>
  <files>src/state_reader/config_json.rs, src/ui/screens/detail.rs</files>
  <behavior>
    - config_json.rs `global_members_beneath_follows_deep_merge_config`. Compare results with `serde_json::json!` values; `None` cases are `None`.
      - (g `{"a":1,"b":2}`, p `{"a":9}`) gives `{"b":2}`.
      - Deep: (g `{"agent_overrides":{"x":"high","y":"low"},"routing_tier_defaults":{"light":"low"}}`, p `{"agent_overrides":{"x":"max"}}`) gives `{"agent_overrides":{"y":"low"},"routing_tier_defaults":{"light":"low"}}`.
      - A project null member wins: (g `{"a":1,"b":2}`, p `{"a":null}`) gives `{"b":2}`.
      - Arrays replace, no concat: (g `{"gsd-planner":["g"],"gsd-executor":["e"]}`, p `{"gsd-planner":["l"]}`) gives `{"gsd-executor":["e"]}`.
      - A project scalar replaces a global object member: (g `{"a":{"x":1}}`, p `{"a":"s"}`) gives `None`.
      - A global null member is left out: (g `{"a":null,"b":1}`, p `{}`) gives `{"b":1}`; (g `{"a":null}`, p `{}`) gives `None`.
      - Non-object on either side gives `None`: (g `["a","b"]`, p `{"x":1}`), (g `{"a":1}`, p `null`), (g `{"a":1}`, p `"opus"`).
      - Nothing survives: (g `{"a":1}`, p `{"a":2}`) gives `None`.
    - detail.rs `a_family_both_files_carry_shows_the_global_members_merged_beneath_it`.
      - Setup:
        - project `{"model_overrides":{"gsd-planner":"opus","gsd-verifier":null},"effort":{"agent_overrides":{"gsd-planner":"max"}},"dynamic_routing":{"tier_models":{"light":"sonnet"}},"fast_mode":{"x":1},"model_policy":{"tier":"a"},"agent_skills":{"gsd-planner":["skills/local"]}}`
        - global `{"model_overrides":{"gsd-planner":"sonnet","gsd-executor":"haiku","gsd-verifier":"opus","gsd-x":null},"effort":{"agent_overrides":{"gsd-planner":"high","gsd-executor":"low"},"routing_tier_defaults":{"light":"low"}},"dynamic_routing":{"tier_models":{"light":"haiku","heavy":"opus"}},"fast_mode":["a","b"],"model_policy":{"provider":{"api_key":"GLB-SECRET-M7K4"}},"agent_skills":{"gsd-planner":["skills/global"],"gsd-executor":["skills/exec"]}}`
      - Assertions through `entries_for_cache` (Project target):
        - `model_overrides`, `effort`, `dynamic_routing.tier_models`, `fast_mode` and `model_policy` each appear exactly once, with category `PASSTHROUGH_CATEGORY`, help `PASSTHROUGH_HELP` and the project's own value as `value` (e.g. `model_overrides`' value contains `"gsd-planner":"opus"`).
        - Parsed as JSON, `inherited` is `{"gsd-executor":"haiku"}` on `model_overrides` (gsd-planner: the project wins; gsd-verifier: the project null wins; gsd-x: global null left out), `{"agent_overrides":{"gsd-executor":"low"},"routing_tier_defaults":{"light":"low"}}` on `effort`, and `{"heavy":"opus"}` on `dynamic_routing.tier_models`. All three have `inherited_from == InheritedFrom::GlobalMembers`.
        - `fast_mode` has `inherited == None` (I-aoy-3).
        - `model_policy`'s `inherited` contains `MASKED_SECRET` and not `M7K4`.
        - The typed `agent_skills` row (category not `PASSTHROUGH_CATEGORY`) has `inherited == Some(display_config_value("agent_skills", &json!({"gsd-executor":["skills/exec"]})))` and `GlobalMembers`.
      - Render via `render_defaults_cache_to_text` with `defaults_selected` set to the `model_overrides` row's index from `entries_for_cache`: that line contains `(+ global: {"gsd-executor":"haiku"})`, and the whole text never contains `M7K4`.
      - Hostile sub-case: project `{"model_overrides":{"a":"b"}}`, global `{"model_overrides":{"gsd-\u001b[31mx":"haiku"}}`, the row selected. The rendered text contains no raw `\u{1b}` character.
      - Global target (`DefaultsEditTarget::Global`): every `inherited` is `None`.
    - detail.rs `a_family_gsd_core_does_not_merge_keeps_the_project_value_only`.
      - Setup: project `{"agent_tools":{"gsd-x":["Read"]},"execute":{"models":{"codex":"a"}},"review":{"models":{"codex":"m"}},"mempalace":{"a":1}}`, global `{"agent_tools":{"gsd-y":["Write"]},"execute":{"models":{"claude":"b"}},"review":{"models":{"claude":"n"}},"mempalace":{"b":2}}`.
      - The rows `agent_tools`, `execute`, `review.models` and `mempalace` each appear exactly once with the project's value and `inherited == None`.
      - No `PASSTHROUGH_CATEGORY` row has `inherited` set.
    - Existing assertions that change on purpose (they pinned I-89j-2, which this item supersedes):
      - In `project_view_shows_a_global_only_pass_through_family`, the `effort` row (still exactly one, still the project's value) now has `inherited` parsing to `{"agent_overrides":{"gsd-planner":"high"}}` with `GlobalMembers`. The `granularities` project `null` still inherits nothing.
      - In `an_unset_agent_skills_row_inherits_the_global_map`, the project `{"agent_skills":{"gsd-executor":[]}}` case now inherits `display_config_value("agent_skills", &json!({"gsd-planner":["skills/x"]}))` with `GlobalMembers`. The unset case keeps `GlobalFile`.
    - All other existing tests stay green unchanged:
      - the fox tests, `a_flat_global_spelling_feeds_its_typed_row`, `the_gitignored_planning_rung_outranks_the_global_commit_docs`, `a_global_only_family_row_is_read_only_and_never_saved`, `a_hostile_global_family_member_cannot_reach_a_cell_unescaped`
      - `every_global_layer_row_is_a_path_gsd_core_reads_from_the_global_file` (26 rows), `an_unmodelled_key_in_every_nested_block_becomes_a_visible_pass_through_row`, `the_secret_heuristic_masks_unknown_pass_through_keys`
      - `every_config_entry_carries_a_non_empty_summary`, `gsd_core_merges_global_family_matches_the_v1_24_0_loader`
  </behavior>
  <action>
RED first: write the new tests and the two changed assertions, run them and see them fail (or not compile), then implement. Make one path-scoped commit at the end; its message ends with the session's attribution trailer lines. Never `git add -A` / `git add .`.

1. src/state_reader/config_json.rs, per I-aoy-2 and I-aoy-3:
   - After `gsd_core_merges_global_family`, add `pub fn global_members_beneath(global: &serde_json::Value, project: &serde_json::Value) -> Option<serde_json::Value>` with the rules of the behavior block.
   - Doc comment:
     - It returns what gsd-core v1.24.0's `_deepMergeConfig` (`src/config-loader.cts:363-380`, applied as `_underGlobalDefaults` `:703-710`) keeps of the global value beneath the project's.
     - The project's object wins member by member, recursively; a project scalar, array or `null` replaces; arrays never concatenate.
     - `Some` only when both are objects and a member survives; global `null` members are left out (I-aoy-2).
     - The accepted divergences of I-aoy-3: a global array is not spread into index keys, and upstream's prototype-key skip is not ported.
     - Recursion depth is bounded by serde_json's parse recursion limit.
     - Quick task 261201-aoy.
   - Add the unit test.
2. src/ui/screens/detail.rs, per I-aoy-1:
   - `InheritedFrom` gets a third variant, `GlobalMembers`, documented as: members of the global file's object that gsd-core merges beneath the project's own object at the same path, shown beside the project's value.
   - In the render's `inherited` match (9811-9826), add the arm for `GlobalMembers`: ` (+ global: {})` with `shown(g)`, `Color::Magenta`.
   - In `apply_global_layer`'s family loop (14824-14859), build a `HashMap<String, serde_json::Value>` from `passthrough_pairs(project)` in place of the `project_paths` set. For each global pair (non-null, accepted by `gsd_core_merges_global_family`):
     - If the project lacks the path, push the existing global-only row, unchanged.
     - Otherwise, if `global_members_beneath(&value, project_value)` is `Some(part)`, find the `PASSTHROUGH_CATEGORY` entry keyed by that path and set `inherited = Some(display_config_value(&path, &part))` and `inherited_from = InheritedFrom::GlobalMembers`. This is the T-aoy-01 masking route.
     - No row is added or reordered in that branch.
   - After the typed-row loop, handle the `agent_skills` row (category not `PASSTHROUGH_CATEGORY`, the one object-valued `GLOBAL_LAYER_ROWS` row): when `project.agent_skills` and `global.agent_skills` are both `Some` and `global_members_beneath` returns `Some(part)`, set `inherited = Some(display_config_value("agent_skills", &part))` and `GlobalMembers`. The unset path keeps its whole-map `GlobalFile` inheritance.
   - Correct the comments that now state the opposite, citing I-aoy-1:
     - `ConfigEntry::inherited` (13024-13031): "A family both files carry shows the project's value only (I-89j-2)".
     - The comment block before the family loop (14824-14829).
     - `apply_global_layer`'s and `entries_for_cache`'s doc comments.
     - `config_value_matches`' doc (14953-14954): the filter also matches the global members shown beside a set family.
   - The `/` filter code itself needs no change.
   - Update the two existing assertions listed in the behavior block, and their comments.
3. Gate (`rtk bypass cargo test --locked --lib`), then commit: `git commit -m "feat(quick-261201-aoy): show the global members gsd-core merges beneath a family both files carry" -- src/state_reader/config_json.rs src/ui/screens/detail.rs`.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib</automated>
    <automated>rtk bypass bash -c 'set -e; C=src/state_reader/config_json.rs; T=src/ui/screens/detail.rs; test "$(grep -c "pub fn global_members_beneath" $C)" -ge 1; grep -q "fn global_members_beneath_follows_deep_merge_config" $C; test "$(grep -c GlobalMembers $T)" -ge 3; test "$(grep -cF "(+ global:" $T)" -ge 2; test "$(grep -c "global_members_beneath" $T)" -ge 2; for f in a_family_both_files_carry_shows_the_global_members_merged_beneath_it a_family_gsd_core_does_not_merge_keeps_the_project_value_only; do grep -q "fn $f" $T || { echo "MISSING $f"; exit 1; }; done; echo T1-OK'</automated>
  </verify>
  <done>
- `cargo test --locked --lib` exits 0 with the three new tests, the two changed assertions and the listed existing tests passing.
- Gate baselines at HEAD 6fa5e55e:
  - `pub fn global_members_beneath` in config_json.rs [HEAD=0 EXPECT>=1]
  - `fn global_members_beneath_follows_deep_merge_config` in config_json.rs [HEAD=0 EXPECT>=1]
  - `GlobalMembers` in detail.rs [HEAD=0 EXPECT>=3]
  - `(+ global:` in detail.rs [HEAD=0 EXPECT>=2]
  - `global_members_beneath` in detail.rs [HEAD=0 EXPECT>=2]
  - `fn a_family_both_files_carry_shows_the_global_members_merged_beneath_it` [HEAD=0 EXPECT>=1]
  - `fn a_family_gsd_core_does_not_merge_keeps_the_project_value_only` [HEAD=0 EXPECT>=1]

  T1-OK printed.
- One commit (A) touching exactly config_json.rs and detail.rs (`git show --stat HEAD`).
  </done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: A project null hides every global value beneath it, and a global flat commit_docs null contributes nothing (commit B)</name>
  <files>src/state_reader/config_json.rs, src/ui/screens/detail.rs</files>
  <behavior>
    - config_json.rs `parse_gsd_config_records_explicit_nulls_for_the_display`.
      - Parse `{"agent_skills":null,"commit_docs":null,"research":null,"planning":null,"dynamic_routing":{"enabled":null,"max_escalations":3},"workflow":{"research":null},"model_overrides":{"a":{"b":null}}}`.
      - `explicit_nulls`, sorted, equals `["agent_skills","commit_docs","dynamic_routing.enabled","planning","research","workflow.research"]`. There is no `model_overrides.a.b` entry (depth 3 stays inside the raw `extra` value).
      - `null_barrier_sections == ["planning"]`, as before.
      - `serialize_gsd_config` of that config is byte-identical to `serialize_gsd_config` of a clone with `explicit_nulls` cleared (the field never reaches a save, T-aoy-03).
      - `parse_gsd_config("{}")` gives an empty `explicit_nulls`.
    - detail.rs `a_project_null_blocks_every_global_value_beneath_it` (use `project_entries_of` / `inherited_of`).
      - Global G: `{"dynamic_routing":{"enabled":true,"max_escalations":3,"tier_models":{"light":"haiku"}},"agent_skills":{"gsd-planner":["skills/x"]},"context_window":500000,"response_language":"de","workflow":{"research":false,"plan_check":false},"parallelization":{"enabled":false,"plan_level":false}}`.
      - Control, project `{}`: `dynamic_routing.enabled` inherits `true`, `dynamic_routing.max_escalations` `3`, `context_window` `500000`, `response_language` `de`, `research` `false`, `plan_check` `false`, `parallelization` `false`, `parallelization.plan_level` `false`. `agent_skills` inherits the map. A `dynamic_routing.tier_models` row exists, inheriting `{"light":"haiku"}`.
      - Project `{"dynamic_routing":null,"agent_skills":null}`: no `dynamic_routing.*` typed row inherits anything, no row keyed `dynamic_routing.tier_models` exists, and `agent_skills` inherits nothing.
      - Project `{"dynamic_routing":{"enabled":null,"tier_models":null}}`: `dynamic_routing.enabled` inherits nothing; `dynamic_routing.max_escalations` still inherits `3`; the one `dynamic_routing.tier_models` row is the project's own (`null`) with `inherited == None`.
      - Project `{"agent_skills":{"gsd-planner":null}}`: `agent_skills` inherits nothing.
      - Project `{"context_window":null,"response_language":null,"parallelization":null}`: `context_window`, `response_language`, `parallelization` and `parallelization.plan_level` inherit nothing.
      - Project `{"workflow":{"research":null},"plan_checker":null}`: `research` and `plan_check` inherit nothing. A flat project null now blocks (`_getConfigValue` `:116-127`, I-aoy-4).
      - Render with project `{"agent_skills":null}` and the `agent_skills` row selected: its line contains no `(global:`.
    - detail.rs `a_null_commit_docs_stops_the_global_value_and_the_rung` (use `rung_entries`, Project target).
      - Global `{"commit_docs":true}`, with project `{"commit_docs":null}` and with project `{"planning":{"commit_docs":null}}`, each under probe `Some(true)` and under `None`: neither the `commit_docs` nor the `planning.commit_docs` row has `inherited` set (I-aoy-5).
      - Project `{}` with global `{"commit_docs":null,"planning":{"commit_docs":false}}`, probe `None`: both rows inherit nothing (I-aoy-6).
      - Project `{}` with global `{"planning":{"commit_docs":false}}`: both rows still inherit `false`.
    - Existing tests stay green unchanged: `a_project_spelling_or_null_section_blocks_the_global_value`, `the_gitignored_planning_rung_outranks_the_global_commit_docs`, `a_flat_global_spelling_feeds_its_typed_row`, the Task 1 tests, the config_json null-barrier save tests (~1740), and `tests/config_set_roundtrip.rs`.
  </behavior>
  <action>
RED first, then implement. Make one path-scoped commit; its message ends with the session's attribution trailer lines.

1. src/state_reader/config_json.rs, per I-aoy-4:
   - Add `#[serde(skip)] pub explicit_nulls: Vec<String>` to `GsdConfig`, directly after `null_barrier_sections`.
   - Doc comment:
     - It holds the dotted paths the parsed text carried as an explicit JSON `null`: every top-level key, and `<key>.<field>` inside a top-level object.
     - gsd-core v1.24.0's `_deepMergeConfig` (`src/config-loader.cts:363-380`) lets a project `null` replace the global value at that path and below, and `_getConfigValue` (`:116-127`) returns a present `null`. So the Project view shows no global value there.
     - Display only: `serialize_gsd_config` never reads it; the save keeps `null_barrier_sections`.
     - Quick task 261201-aoy.
   - Fill it in `parse_gsd_config` inside the existing `if let Ok(serde_json::Value::Object(map))` block, in map order (sorted).
   - Fix any `GsdConfig { .. }` literal that does not already end in `..Default::default()` / `..GsdConfig::default()`.
   - Add the parse test.
2. src/ui/screens/detail.rs `project_blocks_global` (14712-14747), per I-aoy-4. Add a `nulled` closure over `project.explicit_nulls` and return true when any of these hold:
   - `nulled(path)`, or `nulled` of the path's first segment;
   - for the `commit_docs` and `planning.commit_docs` rows, `nulled("commit_docs")` or `nulled("planning.commit_docs")` (`projectExplicit`, `:1229`);
   - in the flat-alias arm, `project.extra.contains_key(flat)`, replacing the `!v.is_null()` test (a present flat `null` is returned by `_getConfigValue` `:116-127` and the `?? default` that follows skips the global).

   Rewrite its doc comment to state the null rule and cite the probe (`{"research": null}` resolves `true` under a global `false`).
3. `apply_global_layer`'s family loop: skip a global pair whose path's first segment the project nulls. This is `dynamic_routing: null`; the loader projects `parsed.dynamic_routing || null`, `:1274`.
4. `apply_global_layer`'s commit_docs resolution (the `"commit_docs" | "planning.commit_docs"` arm), per I-aoy-6: when `global.explicit_nulls` holds `commit_docs`, resolve `None`, because the flat global `null` decides (`_globalDefaultsLayer` reads the alias through `_getConfigValue`, `:589-597`). Otherwise keep today's `global.commit_docs` then `planning.commit_docs` order.
5. `apply_planning_gitignore_rung` (14919-14948), per I-aoy-5: `sets_either` is also true when the project nulls `commit_docs` or `planning.commit_docs`. `projectExplicit` is then `null`, not `undefined` (`:1229-1230`). Extend its doc comment.
6. Gate (`rtk bypass cargo test --locked --lib`), then commit: `git commit -m "fix(quick-261201-aoy): a project null hides the global value gsd-core does not use" -- src/state_reader/config_json.rs src/ui/screens/detail.rs`.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib</automated>
    <automated>rtk bypass bash -c 'set -e; C=src/state_reader/config_json.rs; T=src/ui/screens/detail.rs; test "$(grep -c explicit_nulls $C)" -ge 3; test "$(grep -c explicit_nulls $T)" -ge 3; grep -q "fn parse_gsd_config_records_explicit_nulls_for_the_display" $C; for f in a_project_null_blocks_every_global_value_beneath_it a_null_commit_docs_stops_the_global_value_and_the_rung; do grep -q "fn $f" $T || { echo "MISSING $f"; exit 1; }; done; echo T2-OK'</automated>
  </verify>
  <done>
- `cargo test --locked --lib` exits 0 with the three new tests and the listed existing tests passing.
- Gate baselines at HEAD 6fa5e55e:
  - `explicit_nulls` in config_json.rs [HEAD=0 EXPECT>=3]
  - `explicit_nulls` in detail.rs [HEAD=0 EXPECT>=3]
  - `fn parse_gsd_config_records_explicit_nulls_for_the_display` [HEAD=0 EXPECT>=1]
  - `fn a_project_null_blocks_every_global_value_beneath_it` [HEAD=0 EXPECT>=1]
  - `fn a_null_commit_docs_stops_the_global_value_and_the_rung` [HEAD=0 EXPECT>=1]

  T2-OK printed.
- One commit (B) touching exactly config_json.rs and detail.rs.
  </done>
</task>

<task type="auto">
  <name>Task 3: Re-verify against v1.24.0, close the item-10 remainder in the sync record (commit C), run every gate</name>
  <files>docs/GSD-CORE-SYNC.md</files>
  <precondition>`~/.claude/gsd-core/VERSION` reads `1.24.0` and `git -C ~/projects/node/gsd-core rev-parse v1.24.0` starts with `9302bb79b0`.</precondition>
  <action>
**Step 0: re-verify.** Do not copy the planner's facts blind.
- Using only `git -C ~/projects/node/gsd-core show|grep` against the `v1.24.0` tag (never check out, fetch or write there), confirm the objective's line numbers: `_getConfigValue` :116-127, `_deepMergeConfig` :363-380, `_globalDefaultsLayer` :583-605 (alias read :589-597), `_underGlobalDefaults` :703-710, `projectExplicit` :1229, the projections :1268-1290.
- Re-run the objective's probe tables against the installed 1.24.0 in a scratch directory, with `GSD_HOME` pointed at a scratch home (never the real `~/.gsd`). Then delete the scratch directory.
- Where a number or result differs, use yours, adjust the code only if a behavior differs (new path-scoped fix commit), and say so in the SUMMARY.

**docs/GSD-CORE-SYNC.md, one commit (C):**
1. Next sync, item 10: keep its number, bold title and "What landed" bullets. Rewrite the **What remains.** paragraph (1996-2004) as follows:
   - Open with: (a) and (b) are **done at quick task 261201-aoy**.
   - Then what landed, each with its I-aoy id:
     - (I-aoy-1, I-aoy-2) A family both files carry shows, beside the project's value, ` (+ global: <members>)`. These are exactly the global members `_deepMergeConfig` keeps beneath it (`src/config-loader.cts:363-380`, via `_underGlobalDefaults` `:703-710`): recursive, project member wins, arrays replace, global `null` members left out, secret-named members masked. This covers the merged families and the typed `agent_skills` row.
     - (I-aoy-4) A project `null` at a row's path, its section, its flat spelling (`_getConfigValue` `:116-127`) or either commit_docs spelling (`:1229`) hides the global value. A project `dynamic_routing: null` adds no global member rows.
     - (I-aoy-5) A commit_docs null also stops the rung.
     - (I-aoy-6) A global flat `commit_docs: null` contributes nothing (`:589-597`).
     - Name `GsdConfig::explicit_nulls` (display only) and M-0063 / M-0064 as reinstated.
   - Then one **Remaining (accepted)** sentence: I-aoy-3 (a global array beneath a project object is not index-spread; the prototype-key skip is not ported) and I-aoy-7 (a project `commit_docs: null` row still reads the built-in default where the loader resolves `null`).
   - Keep the sentence that the `parallelization` object form joined item 2 (261201-89l).
   - Edit no other Next-sync item: item 11 belongs to batch sibling 261201-aox.
2. The v1.23.0 delta (append, do not rewrite history):
   - I-fox-4 bullet (428-439): add one sentence. Since 261201-aoy, an explicit project `null` at the row's path, its section or its flat spelling also blocks the global value; the fox port read a flat `null` as unset, while gsd-core's `_getConfigValue` returns it.
   - I-fox-6 bullet (445-446): after "Ported at quick task 261201-89j except the member-level merge; see Next sync item 10." add "The member-level merge followed at quick task 261201-aoy."
3. Model & Pipeline, the `parallelization` inheritance bullet (1637-1645): where it says the five members never inherit "under a project boolean or malformed value, which replaces the global object whole", add that a project `null` does the same since 261201-aoy (the loader then uses the built-in `true`).
4. Pass-through intro paragraph (1792-1799): add one sentence. When both files carry an object family, the project's row shows the global members gsd-core merges beneath it as ` (+ global: …)`, and a project `null` at the family shows none (quick task 261201-aoy).
5. Touch nothing else:
   - no count change (Modelled, `DEFAULTS_OPTION_COUNT`, `GLOBAL_LAYER_ROWS` 26, the secret lists)
   - no header or baseline change
   - no edit to the v1.24.0 delta, Next-sync item 11 or item 8
6. Commit: `git commit -m "docs(quick-261201-aoy): close the Next-sync item 10 remainder in the sync record" -- docs/GSD-CORE-SYNC.md`. The message ends with the session's attribution trailer lines.

**Final gates.** Run every gate on the final tree, raw (`rtk bypass`):
- `cargo fmt --check`
- `cargo clippy --all-targets --locked -- -D warnings`
- `cargo test --locked --no-fail-fast`: sum the raw `test result:` lines. tests/driver_router_conformance.rs runs against the installed gsd-core 1.24.0 and must report all passed with no skip.

Fix anything red inside this item's scope as a new path-scoped commit, never an amend.

**SUMMARY.** Write `.planning/quick/261201-aoy-global-layer-member-merge-left-undone-in-item-10-by-quick-26/261201-aoy-SUMMARY.md` with:
- the commits
- the re-measured facts and probe results
- I-aoy-1..9 as applied, plus any deviation
- the gate results
- a user note: a family set in both files now shows the inherited global members as `(+ global: …)`, and a hand-edited project `null` now hides the global value

If the harness refuses that write from an isolated worktree, write it to the scratchpad and say so (the coordinator copies it, as at 261201-89j). End with a clean `git status` for the paths in `files_modified`.
  </action>
  <verify>
    <automated>rtk bypass bash -c 'set -e; D=docs/GSD-CORE-SYNC.md; R="$(awk "/^## Next sync/{f=1;next} f" $D)"; I10="$(printf "%s\n" "$R" | awk "/^10\. /{f=1} /^11\. /{f=0} f")"; for t in 261201-aoy _deepMergeConfig "(+ global:" explicit_nulls; do printf "%s\n" "$I10" | grep -qF -- "$t" || { echo "item 10 lacks $t"; exit 1; }; done; for n in 1 2 3 4 5 6 7 8 9 10 11; do printf "%s\n" "$R" | grep -qE "^$n\. \*\*" || { echo "MISSING item $n"; exit 1; }; done; test "$(awk "/^## Pass-through/{f=1;next} /^## /{f=0} f" $D | grep -c 261201-aoy)" -ge 1; test "$(awk "/^## The v1\.23\.0 delta/{f=1;next} /^## /{f=0} f" $D | grep -c 261201-aoy)" -ge 1; test "$(awk "/^### Model & Pipeline/{f=1;next} /^##/{f=0} f" $D | grep -c 261201-aoy)" -ge 1; echo DOC-OK'</automated>
    <automated>rtk bypass cargo fmt --check</automated>
    <automated>rtk bypass cargo clippy --all-targets --locked -- -D warnings</automated>
    <automated>rtk bypass cargo test --locked --no-fail-fast</automated>
  </verify>
  <done>
- Gate baselines at HEAD 6fa5e55e:
  - item 10 region contains `261201-aoy` [HEAD=0 EXPECT>=1]
  - item 10 region contains `_deepMergeConfig` [HEAD=0 EXPECT>=1]
  - item 10 region contains `(+ global:` [HEAD=0 EXPECT>=1]
  - item 10 region contains `explicit_nulls` [HEAD=0 EXPECT>=1]
  - `261201-aoy` in the Pass-through region [HEAD=0 EXPECT>=1]
  - `261201-aoy` in the v1.23.0 delta region [HEAD=0 EXPECT>=1]
  - `261201-aoy` in the Model & Pipeline region [HEAD=0 EXPECT>=1]

  Next-sync items 1-11 present is an invariant, not a deliverable gate: it passes at HEAD and must still pass. DOC-OK printed.
- `cargo fmt --check`, clippy with `-D warnings` and `cargo test --locked --no-fail-fast` are clean. The conformance test reports all passed against the installed 1.24.0. `the_sync_record_names_every_modelled_key_and_the_measured_baseline` and the other record tie tests pass.
- Commit C touches only docs/GSD-CORE-SYNC.md. 261201-aoy-SUMMARY.md exists. `git status` shows no stray change to the paths in `files_modified`.
  </done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| `$GSD_HOME/.gsd/defaults.json` -> Config-tab Project view | Hand-edited, untrusted JSON. Its family members (names and values) are now drawn beside a project's own row and may hold API keys in secret-named members. |
| project `.planning/config.json` -> Project view | Untrusted JSON. Its explicit nulls now steer what the view hides; recorded for display only. |
| Project view -> config.json / defaults.json save | A displayed merged member or a recorded null must never reach a saved file. |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-aoy-01 | Information disclosure | ` (+ global: …)` on a family both files carry | high | mitigate | The annotation is built only by `display_config_value(path, part)`, the masking route of every pass-through value (T-jnf-01). Task 1 puts `GLB-SECRET-M7K4` under a global `model_policy.provider.api_key` beneath a project `model_policy`, and asserts that neither the entry nor the rendered text contains it. |
| T-aoy-02 | Spoofing (terminal escape) | global member names and values in the annotation | medium | mitigate | The new `GlobalMembers` render arm draws through `shown`, like the other two arms. Task 1's hostile sub-case asserts that no raw ESC reaches the rendered text. |
| T-aoy-03 | Tampering | `explicit_nulls`, `inherited` vs saves | medium | mitigate | `explicit_nulls` is `#[serde(skip)]`, and `serialize_gsd_config` never reads it: Task 2 asserts byte-identical output with the field cleared. `inherited` is display-only (the save diffs `GsdConfig`); the existing `a_global_only_family_row_is_read_only_and_never_saved` and `a_pass_through_key_is_refused_by_every_mutation_arm` stay green. |
| T-aoy-04 | Repudiation | displayed merge vs what gsd-core resolves | low | mitigate | Each rule is a cited port of v1.24.0 (`config-loader.cts` :116-127, :363-380, :589-597, :703-710, :1229, :1268-1290), probed against the installed loader by the planner and again in Task 3. The two remaining divergences are named in item 10 (I-aoy-3, I-aoy-7). |
| T-aoy-05 | Denial of service | recursive `global_members_beneath` on hostile nesting | low | accept | Depth is bounded by serde_json's parse recursion limit (128) before the value exists. `explicit_nulls` scans two levels only. Both work per redraw on one config already in memory. |
| T-aoy-SC | Tampering | npm/pip/cargo installs | high | accept | This plan installs no package and adds no dependency (`Cargo.toml` / `Cargo.lock` untouched); nothing to gate. |
</threat_model>

<verification>
- `rtk bypass cargo fmt --check` clean.
- `rtk bypass cargo clippy --all-targets --locked -- -D warnings` clean.
- `rtk bypass cargo test --locked --no-fail-fast` green, including tests/driver_router_conformance.rs (all passed against the installed gsd-core 1.24.0).
- T1-OK, T2-OK and DOC-OK printed.
- `git log --oneline 6fa5e55e..HEAD -- src/state_reader/config_json.rs src/ui/screens/detail.rs docs/GSD-CORE-SYNC.md` shows commits A, B and C (plus any path-scoped fix commits). Nothing under `.planning/ROADMAP.md`, `.planning/STATE.md`, `.planning/phases/39-*`, `.planning/phases/40-*`, `Cargo.toml` or `Cargo.lock` changed.
</verification>

<success_criteria>
- A project with `model_overrides: {"gsd-planner": "opus"}` under a global `{"gsd-planner": "sonnet", "gsd-executor": "haiku"}` shows `{"gsd-planner":"opus"} (+ global: {"gsd-executor":"haiku"})`. The same holds deep (`effort.agent_overrides`), for `dynamic_routing.tier_models` and for `agent_skills` (arrays never concatenated). `agent_tools`, `execute`, `review.models` and `mempalace` stay project-only.
- A project `dynamic_routing: null`, `agent_skills: null`, `workflow.research: null`, flat `research: null`, `context_window: null`, `parallelization: null` or `commit_docs: null` shows no global value beneath it, and no rung for the commit_docs case.
- docs/GSD-CORE-SYNC.md Next-sync item 10's remainder is closed with v1.24.0 refs and its accepted divergences. Every count and tie test in the record still agrees with the code.
</success_criteria>

<output>
Create `.planning/quick/261201-aoy-global-layer-member-merge-left-undone-in-item-10-by-quick-26/261201-aoy-SUMMARY.md` when done.
</output>
