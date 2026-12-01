---
phase: quick-261130-mh5
plan: 01
subsystem: gsd-core-sync
tags: [sync, config, readers, router, conformance]
requires: []
provides:
  - "workflow.advisor_prefilter typed editable Bool row (Execution, since v1.24.0) and serply_search typed Secret row (Features, since v1.24.0), both saved through upstream's config-set"
  - "SECRET_CONFIG_KEYS 7 -> 8 (serply_search); Modelled and DEFAULTS_OPTION_COUNT 142 -> 144"
  - "a Depends on value leading with Nothing/None declares no dependencies (gsd-core #6507)"
  - "router Gate 0 parks only on a pause the launched session would own (gsd-core #6797)"
  - "baseline trio 1.24.0 / v1.24.0 / 1.24.0, README note, sync record with the v1.24.0 delta, recipe REF=v1.25.0 / PREV=v1.24.0, Next-sync item 11"
affects: [src/state_reader/config_json.rs, src/state_reader/config_secrets.rs, src/ui/screens/detail.rs, tests/config_set_roundtrip.rs, src/state_reader/roadmap_md.rs, src/state_reader/mod.rs, src/driver/router.rs, docs/GSD-CORE-SYNC.md, README.md]
key-files:
  modified:
    - src/state_reader/config_json.rs
    - src/state_reader/config_secrets.rs
    - src/ui/screens/detail.rs
    - tests/config_set_roundtrip.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/mod.rs
    - src/driver/router.rs
    - docs/GSD-CORE-SYNC.md
    - README.md
key-decisions:
  - "I-mh5-1..12 as recorded in the plan; all applied as written (deviations below)"
status: complete
completed: 2026-11-30
plan_head_before: 6dc45829d672ca1ce5c461c175a6955bd2e21f90
plan_head_after: 8f1c7cce8871e0f05d5e7d729d6335711374c5c1
actuals:
  tokens: 11766
  tasks: 3
  commits: 4
---

# Quick 261130-mh5: Sync against gsd-core v1.24.0

`actuals.tokens` is chars/4 over the realized diff (47063 chars of added and removed lines, 9 files, +642 / -85), the scale the estimate uses.

## Commits

- cdcb26dd feat(quick-261130-mh5): model workflow.advisor_prefilter and serply_search as typed rows (gsd-core v1.24.0) (A, tracer)
- 1fc9236b fix(quick-261130-mh5): a Depends on value that leads with Nothing or None declares no dependencies (gsd-core #6507) (B)
- 41f2e9d0 fix(quick-261130-mh5): park the driver only on a pause the launched session would own (gsd-core #6797) (C)
- 8f1c7cce chore(sync): move the gsd-core baseline to v1.24.0 (quick-261130-mh5)

## Re-measured values (all matched the plan)

v1.24.0 = 9302bb79b05978f2f061cbaf0cfe4e9929dac960, package.json 1.24.0, tagged 2026-11-29T19:27:56Z; npm `latest` 1.24.0, gitHead equal. v1.23.0 is an ancestor: 118 commits (4 merges), 1055 files (+61529 / -31728). Key cells 268 -> 273, +9 / -4: new `workflow.advisor_prefilter` (1940a37eb, #4795, `v1.24.0`, describe `v1.23.0-65-g1940a37eb`) and `serply_search` (39976d60b, #4942, `v1.24.0`, describe `v1.23.0-42-g39976d60b`); first cells for `hooks.community`, `hooks.commit_types`, `ship.pr_body_sections`, `agent_tools`, `resolve_model_ids`, `commit_docs`, `workflow.specless_probe_fallback`; removed `augment`, `kg_backend`, `replace`, `review.effort.opencode` (the last in 6a18636a6, #6774 / #6882). Schema manifest +1 `validKeys` (`serply_search`); defaults manifest, config template, `src/secrets.cts`, `gsd-run-resolver.md`: no diff. Capabilities 46 -> 47. Secret heuristic 6 -> 6, 6 "Masked in display" cells at both tags. CLI manifest 94 -> 98 verbs, `global` unchanged, `undeclared` 138 -> 136 (still holding `smart-entry`, `init.manager`), one changed verb `migrate-config`. `commands/gsd` 72 files, 4 modified; agents 65, 40 modified. Step 3 `comm -23`: 173 against v1.23.0 and 174 against v1.24.0 (134 unique pushed keys). All gsd-tools invocations re-run against installed 1.24.0 (`smart-entry --json`, `query init.manager`, `runtime-identity --raw`, `config-set` for both new keys and `null`, `config-set-model-profile`: exit 0; `--version` rejected, exit 1). init.manager probes reproduced the plan's table: `Nothing in this milestone ... Phases 9-11` and `None, but after Phase 9` -> `[]`, `Phase 9 (Nothing else)` -> `["9"]`, `Phase 3, and blocks on nothing in Phases 9-11` -> `["3","9","11"]`.

## Deviations

- **`resume-work` argument hint.** The plan said four `argument-hint` lines changed, including `resume-work`. Measured: three did (`capture`, `execute-phase`, `pause-work`); `resume-work` documents `--role <text>` in its body only. The sync record says so.
- **`src/init.cts` description.** The record names #6507, the #6032 project-context / config-path owner and #6719 skill discovery as the changes (read from the diff), a little wider than the plan's "#6507 and the #6032 path owner".
- **RED-first was not shown commit by commit.** Tests were written together with each implementation and run green; I did not capture a red run first (the same limit as 261124-fox).
- **Moved pin outside the planned files.** The sentriq phase-12 pin lives in `src/ui/screens/detail.rs`, so commit B touches `roadmap_md.rs` and `detail.rs` (the plan allowed "any other file whose pinned value moved").
- **Test totals are not comparable to 261124-fox.** I summed raw `test result:` lines under `rtk bypass`: 4751 passed over 69 suites. The earlier summary's 3897 over 61 suites sits next to a lib count of about 3884, so it likely summed a subset; the lib suite alone is 3884 here.

## Pinned tests whose expectation moved

- `depends_on_reads_negation_prose_like_gsd_1_15` (roadmap_md.rs) replaced by `depends_on_still_reads_negation_prose_after_a_dependency` (`Phase 3, and blocks on nothing in Phases 9-11` -> `["3","9","11"]`) plus the new `a_leading_nothing_or_none_declares_no_dependencies`: a Nothing/None lead now declares nothing (#6507).
- `sentriq_phase_12_needs_what_gsd_1_15_reads_from_its_prose` (detail.rs) renamed `sentriq_phase_12_declares_no_dependencies_since_gsd_1_24`: sentriq's phase-12 line `Nothing in this milestone ... Phases 9-11` no longer yields 9 and 11, so the Needs row reads `nothing declared`. No other pin moved.
- `a_handoff_json_or_paused_at_records_a_pause_even_when_stale` stays green unchanged (its docs updated); `pause_recorded_follows_session_ownership_of_gsd_core_v1_24_0` is new.
- `DEFAULTS_OPTION_COUNT` 142 -> 144 with `RESYNCED_KEYS_1_24_0` (2) chained into both loops; `the_secret_key_lists_are_pinned` 7 -> 8; `populated_gsd_config` and the workflow parse fixtures carry the two keys; `a_secret_search_key_never_reaches_a_rendered_cell` covers `serply_search` (the `SECRET_PROBE_HEIGHT` assert did not trip, so it stays 240).

## Inferred decisions

All of I-mh5-1..12 from the plan were applied as written: [I-mh5-1] `workflow.advisor_prefilter` typed editable Bool between `code_review_depth` and `ui_review`, default `false`; [I-mh5-2] `serply_search` typed Secret row after `jina` and in `SECRET_CONFIG_KEYS` (8) because its name trips no marker; [I-mh5-3] `hooks.community`, `hooks.commit_types`, `ship.pr_body_sections`, `agent_tools`, `resolve_model_ids` stay pass-through (Pass-through rows added); [I-mh5-4] #6507 ported to `parse_depends_on` only (leading `*` stripped, word boundary, case-insensitive); [I-mh5-5] G0 follows v1.24.0 ownership from the launched session's view (`paused_at` or a legacy `HANDOFF.json` object naming no valid role slug; a hand-written slug check, no new regex); [I-mh5-6] the dashboard's read of per-session handoffs NOT ported (Next-sync item 11); [I-mh5-7] no gsd-tools invocation change and `NON_SECRET_CONFIG_KEYS` untouched; [I-mh5-8] no-surface items recorded in the sync record; [I-mh5-9] oracle certified here, `pre-tag-check --container` left to release; [I-mh5-10] recipe at `REF=v1.25.0` / `PREV=v1.24.0`; [I-mh5-11] `~/.gsd/defaults.json`, `~/.claude/gsd-core`, the sibling checkout, `.planning/phases/`, ROADMAP.md and STATE.md untouched; [I-mh5-12] musk omissions M-0058 and M-0059 were logged by the planner, not edited here.

## Gates

- `cargo test --locked --no-fail-fast`: 4751 passed, 0 failed, 19 ignored over 69 suites (summed raw `test result:` lines; lib 3884). `tests/driver_router_conformance.rs` ran against installed 1.24.0: 8 passed, no skip; `tests/config_set_roundtrip.rs`: 3 passed against installed 1.24.0, with the two new cases.
- `cargo clippy --all-targets --locked -- -D warnings`: clean (rc 0).
- `cargo fmt --check`: clean.
- Oracle: `scripts/install-conformance-oracle.sh` in a throwaway HOME printed `ORACLE READY`, `action : installed @opengsd/gsd-core@1.24.0`, probe PASS; `tests/driver_router_conformance.rs` against it (CLAUDE_CONFIG_DIR at that HOME): 8 passed. The throwaway HOME was removed.
- The plan's verify blocks printed T1-OK, T2-OK, CONSTANTS-README-OK and RECORD-OK.

## Notice for the user (I-mh5-6)

A project paused by a gsd-core v1.24.0 session that has a session id (any Claude Code >= 2.1.132 session) writes `.planning/HANDOFF.<session_id>.json` (or `HANDOFF.latest.<role_id>.json` with `--role`), and the dashboard reads only `HANDOFF.json` / `HANDOFF.md`. Such a project shows no `paused` badge, no needs-human count and no Roadmap banner until Next-sync item 11 is built. The driver is not affected the same way: it parks on `paused_at` or a legacy role-less `HANDOFF.json` only, as the launched session would. Item 11 needs a decision on how `DISCLOSED_PROMPT_INPUTS` (fixed paths, per-file digests) covers a templated file family.

## Release-time obligation

Run `./scripts/pre-tag-check.sh --container vX.Y.Z` to certify the 1.24.0 oracle pin in the publish job's own environment; not run here (it needs a release tag). Nothing pushed, no tag, `Cargo.toml` version unchanged.
