---
quick_id: 261201-nhf
phase: quick-261201-nhf
plan: 01
subsystem: config-tab
status: complete
requirements: [QUICK-261201-nhf]
tags: [config-tab, global-layer, gsd-core-v1.24.0]
key-files:
  modified:
    - src/state_reader/config_json.rs
    - src/ui/screens/detail.rs
    - docs/GSD-CORE-SYNC.md
commits: 3
plan_head_before: f0b4e33b7ddc3c76b08e6d9906484cf283384dfc
plan_head_after: 03940821
---

# Quick 261201-nhf: global layer leftovers (item 10) Summary

A global array beneath a project object now shows its numbered members in `(+ global: ...)`, and a project `commit_docs: null` no longer claims `(GSD default: true)`.

## Commits (worktree branch worktree-agent-adb87dfb2b15d1ae4)

- `fb65607e` fix: spread a global array beneath a project object into index members (config_json.rs, detail.rs)
- `a7cb6810` fix: a project commit_docs null shows no built-in default (detail.rs)
- `03940821` docs: close the item 10 leftovers in the sync record (docs/GSD-CORE-SYNC.md)

## Upstream re-verification (v1.24.0, tag 9302bb79b0)

Re-read at the tag: `src/config-loader.cts` `_getConfigValue` :116-127, `_deepMergeConfig` :363-380, `projectExplicit` :1229-1230; `src/commands.cts:1676-1680` (`resolveCommitDocsPolicy`, the `!config['commit_docs']` line is 1678). All match the plan.

Probe (planner's probe.sh, scratch `GSD_HOME`/`HOME`, scratch root removed by its trap; real `~/.gsd` never touched), raw output:

```
== spread
{"fast_mode":{"0":"a","1":"b","x":1}}
{"fast_mode":{"0":"z","1":"b"}}
{"fast_mode":{"x":1}}
{"fast_mode":{"0":null,"1":"b","x":1}}
{"fast_mode":{"x":1}}
{"effort":{"agent_overrides":{"0":"lo","1":"hi","gsd-planner":"max"}}}
{"models":{"0":{"a":1,"b":2},"1":"s"}}
{"agent_skills":{"0":"s1","gsd-planner":["l"]}}
{"dynamic_routing":{"tier_models":{"0":"a","1":"b","light":"x"}}}
{"model_overrides":{"gsd-planner":{"0":"g1","1":"g2","k":"v"}}}
{"fast_mode":["z"]}
== commit_docs null
null / null / null / null / true / false / <undefined> / true / null / false
== config-get
null  exit 0
```

Every row equals the plan's tables. The commit_docs rows come out in script order (the `planning: null` row, `<undefined>`, is seventh in the script, not tenth as in the plan's table); the set of results is identical. No row differed. The `config-get planning.commit_docs` call was not part of the script and was not re-run.

## Inferred decisions (applied as planned)

- [I-nhf-1, INFERRED] `global_members_beneath` reads a global array as index members keyed `"0"`, `"1"`, ...; applied at every recursion step. Null elements left out (I-aoy-2). Callers unchanged.
- [I-nhf-2, INFERRED] Prototype-key skip (`__proto__`, `constructor`, `prototype`) not ported; stays accepted in item 10.
- [I-nhf-3, INFERRED] "Resolves null" = `project.commit_docs.is_none()` and `explicit_nulls` holds `commit_docs` or `planning.commit_docs`.
- [I-nhf-4, INFERRED] Display: `apply_project_commit_docs_null` clears `builtin_default` on the unset rows only, Project view only; Global view untouched.
- [I-nhf-5, INFERRED, observed not built] A project `planning: null` keeps `(GSD default: true)`; recorded in item 10.
- [I-nhf-6, INFERRED] No count changes; only item 10 edited in the sync record. The old sentence listing other barred rows (`research`, `plan_check`, ...) matching the commit_docs behavior was dropped from the Remaining paragraph, since the commit_docs half is now done and the plan asked only to keep the `parallelization` sentence.

## Deviations from plan

None. Mechanical note: `ConfigValueKind` and `ConfigEntry` implement neither `PartialEq` nor `Debug`, so the new test uses `matches!` for the nested row's kind. The harness refused a write of this SUMMARY to the main-checkout path from the isolated worktree, so it was written to the scratchpad; the coordinator copies it.

## Tests

- config_json.rs: `global_members_beneath_spreads_a_global_array_like_deep_merge_config` (one assertion per probe row); the superseded array assertion was removed from `global_members_beneath_follows_deep_merge_config`.
- detail.rs: `a_global_array_beneath_a_project_object_shows_its_index_members` (T-nhf-01 secret masking and render), changed assertion in `a_family_both_files_carry_shows_the_global_members_merged_beneath_it`, `a_project_commit_docs_null_shows_no_builtin_default`.

## Gates

- `cargo fmt --check`: clean
- `cargo clippy --all-targets --locked -- -D warnings`: clean
- `cargo test --locked --lib`: 4162 passed, 0 failed (3 ignored)
- Full `cargo test --locked --no-fail-fast`: all test binaries green with no failure. The full run was cut off by the tool's output tail, so the earlier binaries (agents_* through launcher_live_egress, including driver_router_conformance: 8 passed against installed gsd-core 1.24.0, no skip) were re-run separately and passed; the lib (4162 passed) and the later binaries (launcher_live_isolation through status_cli, including registry_test 15 passed) passed in the full run.

## Threat flags

None.

## Known stubs

None.
