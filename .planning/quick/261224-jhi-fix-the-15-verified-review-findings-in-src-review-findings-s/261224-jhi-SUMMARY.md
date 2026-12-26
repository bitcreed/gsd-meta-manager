---
quick_id: 261224-jhi
phase: quick-261224-jhi
plan: 01
status: complete
subsystem: config, archive, change tracker
tags: [config, archive, detail, clipboard, docs]
key-files:
  modified:
    - src/config.rs
    - src/project_creator.rs
    - src/envelope/policy.rs
    - src/archive.rs
    - src/state_reader/gsd_install.rs
    - src/state_reader/phase_identity.rs
    - src/app.rs
    - src/change_tracker.rs
    - src/cli.rs
    - src/clipboard.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/file_views.rs
    - src/ui/screens/mod.rs
    - tests/ui_thread_blocking_guard.rs
    - docs/ARCHITECTURE.md
    - docs/CONFIGURATION.md
completed: 2026-12-25
---

# Quick 261224-jhi: Review findings in config, archive, change tracker, cli and clipboard Summary

A save keeps unknown config keys and symlinks, the Milestones tab lists letter-suffixed phases and orders pre-releases, and the change banner shows the most important change with a wall-clock age.

## Findings

| Name | Result | Commit |
|------|--------|--------|
| F1 | `list_archive_files` replaces the three listings | 47cc76cf |
| F2 | `parse_phase_dir_with` and the custom numbering removed; `has_alias` and `load_milestone_archive` are test-only | 47cc76cf |
| F3 | mostly fixed before this item (`dir_phase_id` strips the configured code); here a code in another letter case also gives its slug, and the test covers a code with a dash and a letter suffix | 47cc76cf |
| F4 | `12A-x` is listed in the order of gsd-core's `comparePhaseNum` | 47cc76cf |
| F5 | both file viewers read through `browser::read_md_file` | 6c282b61 |
| F6 | `forget` came from 261224-09f; the prune now also drops the changes | 50a4def0 |
| F7 | one event per project, the most important one of a refresh | 50a4def0 |
| F8 | the event time is wall clock | 50a4def0 |
| F9 | the help names each driver session | c168e9d3 |
| F10 | `extra` in `Config` and `HooksConfig` | 1da59a2c |
| F11 | docs call the credential key legacy; the `EnvelopePolicy` part came from 261224-jhl | 320e7b99 |
| F12 | the typed field is removed, the key round-trips | f354b6fe |
| F13 | the file behind a symlink is replaced, the link stays | 1da59a2c |
| F14 | pre-releases sort before the release, which no longer lists their files | 47cc76cf |
| F15 | `copy_with_argv` uses `wait_until` | 6184b8aa |

## Seen failing first

- `a_config_written_by_a_newer_binary_keeps_its_unknown_fields_and_its_version`: the top-level key was gone after the save.
- `a_symlinked_config_stays_a_link_and_its_target_is_updated`: the link was a regular file.
- `a_legacy_concurrency_key_is_written_back_as_it_was`: a save added the key.
- `an_archive_dir_with_a_project_code_lists_under_its_number`: only `Phase 12A: Fix` was missing.
- `a_letter_suffixed_archive_dir_is_listed_in_order`: 12A, 12A.1 and 12B were missing.
- `a_prerelease_is_listed_before_its_release_and_keeps_its_files`: order was v1.0, v1.1, v1.0-rc.2.
- `a_milestone_file_that_cannot_be_read_says_why`: the text had no reason.
- `one_refresh_reports_its_most_important_change`: `1 more plan completed` instead of the phase.
- `every_per_alias_map_is_pruned`: `change_tracker leaked`.

`an_age_is_wall_clock_time` needs the new signature, so it has no failing run.

## Tests

All ran directly and passed: 109 unit tests for the config task, 577 for archive, app, tracker, cli and clipboard, 654 for the detail view and archive, and 31 in four guard files (`ui_thread_blocking_guard`, `async_blocking_guard`, `spawn_seam_guard`, `registry_worktree_guard`). Clippy and the full suite are left to the coordinator.

## Decisions (inferred, reversible)

- F12: the typed field is removed; an old config keeps its value through `Preferences::extra`.
- F13: a link without a target is replaced by a file.
- F4: the label is the token as the folder writes it; a folder that is only a number stays skipped.
- F2: `PhaseArchive::number` stays as the sort key; for a custom phase nothing reads it.
- F7: a later refresh replaces the event, also with a less important one.

## Deviations from Plan

- F3: the plan's helper was not needed; `phase_dir_slug` uses `IdentityContext::strip_code_prefix`, now `pub(crate)`.
- F14: two pre-releases compare by semver (`rc.2` before `rc.10`) and only then by text, through `compare_prerelease`, now `pub(crate)`.
- F1 to F4 and F14 are one commit, because they change the same functions.
- `src/state_reader/gsd_install.rs` and `src/state_reader/phase_identity.rs` are outside the plan's list; only a visibility changed there.
- Changed expectations: the numbers assertion of the custom archive test and the `driver_max_concurrent` tests are gone with the code they covered. `a_coded_archive_dir_is_its_phase` became part of the wider project-code test.

## Public API changes for the next minor release

- `Config` and `HooksConfig` have a public field `extra`.
- `Preferences::driver_max_concurrent` is removed.
- `archive::{parse_phase_dir_with, load_milestone_archive, read_archive_file}` and `ArchiveCache::has_alias` are removed.
- `ProjectViewCache::replace_file_text` takes one text.
- `ChangeEvent::timestamp` is a `chrono::DateTime<Utc>`; `ChangeTracker::format_elapsed` takes the event time and now.
