---
quick_id: 261201-aoy
phase: quick-261201-aoy
plan: 01
subsystem: config-tab
tags: [gsd-core-sync, global-layer, config-json]
status: complete
requirements: [QUICK-261201-aoy]
commits: 3
plan_head_before: 5e629e55125af4d2c684a0f0a3ac6cc347c09024
plan_head_after: bcf0785e
key-files:
  modified:
    - src/state_reader/config_json.rs
    - src/ui/screens/detail.rs
    - docs/GSD-CORE-SYNC.md
actuals:
  tasks: 3
  commits: 3
---

# Quick 261201-aoy: Global-layer member merge and project null barriers

The Config tab's Project view now shows the per-member merge gsd-core v1.24.0 uses when both files carry an object family, and a project `null` hides every global value gsd-core would not use. This closes Next-sync item 10's remainder (musk M-0063, M-0064).

## Commits

| Task | Commit | Message |
|---|---|---|
| 1 (A) | 34a4fbb2 | feat(quick-261201-aoy): show the global members gsd-core merges beneath a family both files carry |
| 2 (B) | 1b360220 | fix(quick-261201-aoy): a project null hides the global value gsd-core does not use |
| 3 (C) | bcf0785e | docs(quick-261201-aoy): close the Next-sync item 10 remainder in the sync record |

Worktree `/home/blk/projects/rust/gsd-meta-manager/.claude/worktrees/agent-a75c533ff8862c707`, branch `worktree-agent-a75c533ff8862c707`, base `5e629e55` (= `git merge-base HEAD master`).

## What changed

- `config_json::global_members_beneath(global, project)` ports what `_deepMergeConfig` keeps of the global value beneath the project's (recursive; project member wins incl. `null` and arrays; arrays replace; global `null` members left out).
- `InheritedFrom::GlobalMembers` renders ` (+ global: <members>)` in magenta through `shown`, with values from `display_config_value(path, part)` (secret members masked). Applied to every `gsd_core_merges_global_family` path both files carry and to the typed `agent_skills` row. No row added or reordered.
- `GsdConfig::explicit_nulls` (`#[serde(skip)]`, display only) records top-level and `<key>.<field>` nulls. `project_blocks_global` blocks on a null at the row path, its first segment, its flat spelling (any present flat key, `null` included) or either commit_docs spelling. The family loop adds no global member rows under a project `dynamic_routing: null`. The rung is suppressed under a commit_docs null. A global flat `commit_docs: null` makes both commit_docs rows inherit nothing.
- Tests: `global_members_beneath_follows_deep_merge_config`, `parse_gsd_config_records_explicit_nulls_for_the_display`, `a_family_both_files_carry_shows_the_global_members_merged_beneath_it` (masking, hostile ESC render, Global target), `a_family_gsd_core_does_not_merge_keeps_the_project_value_only`, `a_project_null_blocks_every_global_value_beneath_it`, `a_null_commit_docs_stops_the_global_value_and_the_rung`; two existing assertions changed on purpose (`effort` row, `agent_skills` both-files case).
- docs/GSD-CORE-SYNC.md: item 10 remainder closed; I-fox-4, I-fox-6, `parallelization` inheritance and the Pass-through intro corrected. No count, header or other item changed.

## Verified upstream merge rules (gsd-core v1.24.0, tag 9302bb79b0, `src/config-loader.cts`)

Re-read at the tag; every line number in the plan matched:

- `:116-127` `_getConfigValue`: `parsed[key] !== undefined` decides, so a present flat `null` is returned.
- `:363-380` `_deepMergeConfig`: overlay `null` replaces; non-object either side, overlay wins; object members recurse with `base[key] ?? {}`; scalars, arrays and `null` replace; `__proto__`/`constructor`/`prototype` skipped.
- `:583-605` `_globalDefaultsLayer`: unaliased keys deep-merged whole into the layer; aliased keys read through `_getConfigValue` (`:589-597`), a `null`/`undefined` result contributes nothing.
- `:703-710` `_underGlobalDefaults` = `_deepMergeConfig(_globalDefaultsLayer(global), projectParsed)`.
- `:1229-1230` commit_docs `projectExplicit !== undefined` wins (so a project `null` resolves `null`).
- `:1268-1290` projections (`|| null`; `agent_skills || {}`). `src/configuration.cts:210-212` `isConfigSection` confirmed.

Probe against the installed 1.24.0 (`~/.claude/gsd-core/bin/lib/config-loader.cjs`, scratch `GSD_HOME`, scratch git repos, all deleted): every row of the planner's probe 1 and probe 2 tables reproduced exactly (model_overrides/effort/agent_skills/dynamic_routing member merge, no array concat, `fast_mode` `{"0":"a","1":"b","x":1}`, `agent_tools` `null`, null barriers incl. `research` `true` under flat `research: null`, `parallelization` `true` under `parallelization: null`). Extra probe for I-aoy-6: global `{"commit_docs":null,"planning":{"commit_docs":false}}` with project `{}` resolves `commit_docs` `true` (built-in), not `false`, confirming a global flat null contributes nothing. No difference from the plan; no behavior-fix commit needed.

## Inferred decisions

I-aoy-1..9 applied as planned [INFERRED, per plan]. Additional execution-time inference:

- [INFERRED] The nested/typed `agent_skills` merge uses `project.agent_skills`/`global.agent_skills` (`Option<Value>`); a project `agent_skills: null` parses as `None`, so the nulls record (not the typed field) is what blocks it.
- [INFERRED] The family loop's "project lacks the path" test now uses `passthrough_pairs(project)` values rather than the entry key set; they are the same keys, and the raw value is needed for the merge.
- [INFERRED] The global-only skip under a nulled first segment uses the family path's first segment (`dynamic_routing`); a deeper project null (`dynamic_routing.tier_models: null`) is a project pass-through row, so it already blocks via `global_members_beneath` over `null`.

## Deviations from Plan

None. No Rule 1-4 deviations. The task text's `rtk bypass bash -c` verify lines were run as their component greps and a scratch script (T1-OK/T2-OK/DOC-OK equivalents all passed).

## Gate results

- `cargo fmt --check`: clean.
- `cargo clippy --all-targets --locked -- -D warnings`: clean.
- `cargo test --locked --no-fail-fast`: 4832 passed, 0 failed, 19 ignored (lib 3960 passed). `tests/driver_router_conformance.rs`: 8 passed, 0 ignored, against installed GSD 1.24.0. The flaky wall-clock test did not fail.
- Cargo.toml/Cargo.lock untouched; no .planning/ file edited besides this SUMMARY.

## User note

A family set in both the project and the global file now shows the inherited global members as `(+ global: ...)` beside the project's value, and a hand-edited project `null` now hides the global value in the Project view.

## Remaining (accepted)

- I-aoy-3: a global array beneath a project object is not index-spread; upstream's prototype-key skip is not ported.
- I-aoy-7: a project `commit_docs: null` row still reads the built-in default where the loader resolves `null`.
- The orchestrator still commits the planner's uncommitted musk ledger reinstatements (M-0063, M-0064) in the main checkout.

## Self-Check: PASSED

Commits 34a4fbb2, 1b360220, bcf0785e are ancestors of HEAD; the three modified files exist; `git status` clean at finish.
