---
phase: quick-261212-fpx
plan: 01
subsystem: config-sync
tags: [gsd-core-sync, v1.25.0, defaults-tab, autopause]
requires: []
provides:
  - typed rows for git.commit_timeout_ms, webrouter_search and the eight autopause.* keys
  - autopause scope rules (command rows global-only, inherit, derived threshold)
  - baseline trio, README note and sync-record header at gsd-core v1.25.0
affects: [src/state_reader/config_json.rs, src/ui/screens/detail.rs, docs/GSD-CORE-SYNC.md, README.md, tests/config_set_roundtrip.rs]
key-files:
  modified:
    - src/state_reader/config_json.rs
    - src/ui/screens/detail.rs
    - tests/config_set_roundtrip.rs
    - docs/GSD-CORE-SYNC.md
    - README.md
decisions: [I-fpx-1 to I-fpx-11 as planned, see below]
metrics:
  tasks: 3
  commits: 3
  files: 5
status: complete
commits: 3
plan_head_before: 3e9774101ad78d620b5224ff68b819addbce3d59
plan_head_after: e7970c2438b609e184a7433e8a643db22ba1f6d3
actuals:
  tasks: 3
  commits: 3
---

# Phase quick-261212-fpx Plan 01: Sync config surface and baseline to gsd-core v1.25.0 Summary

Ten v1.25.0 keys (`git.commit_timeout_ms`, `webrouter_search`, eight `autopause.*`) are typed, editable, config-set-saved rows with autopause scope rules ported from gsd-core's reader, and the baseline trio, README note and sync record move to 1.25.0 / v1.25.0 / 1.25.0.

## Commits

| Task | Commit | Message |
|---|---|---|
| 1 (tracer) | 142d1d78 | feat: model git.commit_timeout_ms, webrouter_search and autopause.* as typed rows |
| 2 | ed246e98 | feat: scope the autopause rows like gsd-core's autopause reader and refuse x on pass-through rows |
| 3 | e7970c24 | chore(sync): move the gsd-core baseline to v1.25.0 |

## Implemented

- `config_json.rs`: `GitConfig.commit_timeout_ms` (Number), `GsdConfig.webrouter_search` (bool), `AutopauseConfig` block (`autopause` placed before `audit`, not a null-barrier section).
- `detail.rs`: ten rows (`since` v1.25.0; Features after `serply_search`, Model & Pipeline after `git.create_tag`, new `Autopause` category after Refactor), every set/clear/toggle/cycle/string arm, `builtin_default_for_key` arms, `passthrough_pairs` take, `DEFAULTS_OPTION_COUNT` 163 -> 173, `RESYNCED_KEYS_1_25_0` (10), `NESTED_CONFIG_BLOCKS` + `autopause`.
- Task 2: `apply_autopause_layers`, `autopause_derived_threshold`, `AUTOPAUSE_COMMAND_KEYS`; x handler refuses `Not modelled` rows.
- Task 3: trio, README sentence, doc header and constants table.
- Tests added: `commit_timeout_webrouter_and_autopause_are_typed_not_extra`, `commit_timeout_webrouter_and_autopause_are_typed_rows_v1_25_0`, `project_view_autopause_command_rows_are_global_only`, `project_view_autopause_settings_inherit_the_global_file`, `autopause_threshold_default_follows_context_critical_threshold`, `x_never_clears_a_pass_through_row_even_when_its_key_is_typed`, plus 7 new cases in `config_set_saves_every_edit_kind_exactly`.

## Measured facts handed to 261212-fpz (all as in the plan objective, re-confirmed)

- v1.24.0 (9302bb79) is an ancestor of v1.25.0 (5365a9354b15c454167748b730aa17e7079d4d76, tag describe `v1.25.0`, package.json 1.25.0, npm 1.25.0 same gitHead); 138 commits between.
- CONFIGURATION.md key cells 273 -> 283, +10 / -0: `git.commit_timeout_ms` (cad82f9e0, #5231 / PR #6969), `webrouter_search` (455f1a639, #7005 / PR #7054), eight `autopause.*` (57966263c, #7026 / PR #7035); `since` v1.25.0 for all.
- Manifests: schema +2 validKeys; defaults manifest + `git.commit_timeout_ms: 30000`; autopause keys capability-registered (capabilities/autopause/capability.json). claude capability: hostBehaviors `skipCompactAgents` removed, excludeSuffixes `.compact.md` added (no gsdmm surface).
- Reader `hooks/lib/autopause-shared.js` (re-read this run): non-command keys layer project then user defaults, nested member before flat `autopause.<key>`, first layer where present decides; derived threshold = 100 - first layer's `hooks.context_critical_threshold` (integer 0..99) else 75; command keys read only from env `GSD_AUTOPAUSE_<KEY>` or the user defaults file, a project value is listed in `ignored`.
- config-loader.cts: `GLOBAL_DEFAULTS_RESOLUTION_KEYS` (now :586) and `CONFIG_KEY_ALIASES` unchanged; `config-set` validates `git.commit_timeout_ms` as integer 1..3600000; secrets.cts no diff; secret re-diff: same 6 heuristic cells, none of the ten new keys secret.
- config-set probes: `git.commit_timeout_ms 60000` stored, `0` / `1.5` / `3600001` refused; `autopause.threshold_used_pct 1.5` and `500` stored (no range check); `autopause.guard_command true` refused; `autopause.clear_command echo-hi` stored; `<key> null` deletes and leaves `{}`.
- config_set.rs replica (`cli_parse`, `DECIMAL_LITERAL`, `project_code`, `ATOMIC_KEYS`) unchanged.
- `review.models.*` defaults null -> `""`: no gsdmm text, no change.

## Inferred decisions (as implemented)

I-fpx-1 Number for `commit_timeout_ms`; I-fpx-2 `webrouter_search` plain bool, not secret; I-fpx-3 `AutopauseConfig` block + `Autopause` category; I-fpx-4 command rows ReadOnly in Project view with `(ignored) <v>` and `(global: ..)`, editable String in Global; I-fpx-5 non-command rows inherit the global value via a post-pass (not `GLOBAL_LAYER_ROWS`, its pin of 26 unchanged); I-fpx-6 x on a Project command row clears the ignored value (no handler change); I-fpx-7 derived threshold default; I-fpx-8 cycles inside upstream ranges; I-fpx-9 command strings refused when blank, > 4096 chars or containing NUL; I-fpx-10 x refused on every `Not modelled` row; I-fpx-11 no surface for skipCompactAgents / `.compact.md` / review.models defaults.

## Deviations from Plan

**1. [Rule 3 - Blocking] rustfmt of Task 1 additions landed in the Task 2 commit.** `cargo fmt --check` flagged formatting in config_json.rs and config_set_roundtrip.rs (Task 1 files, already committed), so commit ed246e98 also touches those two files (formatting only) instead of exactly detail.rs and GSD-CORE-SYNC.md.

**2. Test order.** Tests were written alongside the implementation rather than observed failing first (RED); the new tests pass and the pins/tie tests were what failed before the doc edits.

Otherwise none: plan executed as written.

## Verification

- `cargo test --locked --lib`: 4175 passed, 9 failed, 3 ignored. All 9 failures are `ui::screens::help::tests::*` panicking at `driver_confirm.rs:418` ("Failed to create config directory: /tmp/x", File exists): `/tmp/x` is a stray regular file on this box, so these tests (which use `/tmp/x` as a config dir) fail independent of this change. Not touched; the coordinator should remove or move `/tmp/x` before the full suite.
- `cargo test --locked --test config_set_roundtrip`: 7 passed; `--test driver_router_conformance`: 8 passed, no SKIP, against the installed 1.25.0.
- Oracle certification: `scripts/install-conformance-oracle.sh` in a throwaway HOME installed `@opengsd/gsd-core@1.25.0` (probe PASS); both suites passed against it (7 + 8). Release-time obligation remains: `./scripts/pre-tag-check.sh --container vX.Y.Z`.
- T1 / T2 / constants-README grep gates all printed OK.

## Known Stubs

None.

## Threat Flags

None beyond the plan's register (the autopause command strings are written only through the Global view to defaults.json; the Project view rows are read-only).

## Self-Check: PASSED

Commits 142d1d78, ed246e98, e7970c24 are ancestors of HEAD; modified files exist; `git status` clean apart from untracked planning files.
