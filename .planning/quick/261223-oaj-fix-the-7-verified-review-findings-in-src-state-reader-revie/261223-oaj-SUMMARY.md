---
quick_id: 261223-oaj
phase: quick-261223-oaj
plan: 01
status: complete
subsystem: state-reader
tags: [config, backlog, defaults-json, config-tab]
requires: [261223-oac]
provides:
  - "load_config_file: absent, parsed and unusable config files told apart"
  - "phase_section_title: the title of a ROADMAP.md phase entry"
key-files:
  created: []
  modified:
    - src/state_reader/config_json.rs
    - src/state_reader/config_write.rs
    - src/state_reader/config_set.rs
    - src/state_reader/backlog.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/disk_status.rs
    - src/state_reader/driver_frontmatter.rs
    - src/state_reader/mod.rs
    - src/oneoff/backlog.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/file_views.rs
    - src/ui/screens/detail.rs
    - tests/state_reader_gsd_home.rs
    - tests/ui_thread_blocking_guard.rs
    - docs/CONFIGURATION.md
commits: 6
completed: 2026-12-24
---

# Quick 261223-oaj: State reader review findings Summary

A global save writes only the keys that are set, the Config tab names a config file that does not
parse with its position, and a backlog item's text and title come from the item itself.

## Findings

| Finding | Result | Commit |
|---------|--------|--------|
| F1 nested nulls in `defaults.json` | fixed: all 42 fields skip an unset value | 0bd337c6 |
| F2 which backlog `.md` files are read | fixed: regular files up to 1 MiB, opened without following a link | ab8104cf |
| F3 unparseable config looks missing | fixed in both scopes | 3efdb39e |
| F4 mode of the temp file | fixed: it has the target's mode before the first byte | dca759a3 |
| F5 a comment as backlog title | fixed: ROADMAP.md heading, then first H1 outside frontmatter and code, then slug | 10440837 |
| F6 `model_profile` test asserts nothing | fixed: the cleared profile is asserted to go through `config-set` | d1ca428f |
| F7 module docs name the key-handler thread | fixed | dca759a3 |

None was skipped. Planner finding 4 is fixed with F3 (3efdb39e): `r` in the Global scope without a
`defaults.json` no longer empties the tab.

## Failing tests seen first

Run against the unchanged code: 103 passed, 7 failed.

F1:

- `a_save_writes_only_the_set_keys_of_a_section`: `workflow` held `"tdd_mode": true` and 21 nulls
  (`code_review`, `node_repair`, `research`, ...), expected `{"tdd_mode": true}`.
- `a_section_serializes_only_the_keys_that_are_set`: failed at its first row, `git.create_tag`, with 5
  nulls beside the key.

F2 and F5: `only_regular_md_files_of_an_item_are_read`, `an_oversized_md_file_is_left_out`,
`the_title_is_the_roadmap_heading_without_id_and_backlog_marker`,
`a_comment_in_frontmatter_or_a_code_block_is_not_a_title`,
`the_title_is_the_roadmap_heading_when_the_slug_differs`.

The tests of F3 and F4 call functions that are new here, so they were not run against the old code. F6 is
a test gap: its assertion passes on the old code too.

## Verification

- `cargo test --lib` over `state_reader::`, `oneoff::`, `file_views`, `detail`, `render_escape_guard`:
  1945 passed, 1 failed. The failure was a misplaced assertion in a test of this item. After the
  correction `state_reader::` and `oneoff::backlog` ran again: 1077 passed, 0 failed.
- `config_set_roundtrip`, `state_reader_test`, `state_reader_gsd_home`, `ui_thread_blocking_guard`,
  `async_blocking_guard`: 87 passed, 1 ignored (it was before). `oneoff_e2e -- backlog`: 2 passed.
- clippy with `-D warnings`, all targets: clean for the host and for `x86_64-pc-windows-gnu`.
- `cargo fmt --check`: clean.
- The tests ran on the final tree. The commits in between were not built one by one.

## Decisions (inferred, reversible)

- The loader returns `Result<Option<GsdConfig>, String>`; absent is `Ok(None)`. No new type.
- `load_config_file` serves both files behind the Config tab and replaces the two old loaders.
- Each scope reports its own file. The Project scope does not mention a broken `defaults.json`.
- Backlog item files have a cap of 1 MiB. ROADMAP.md keeps its 16 MiB cap and may still be a link.
- A heading suffix other than `(BACKLOG)`, such as `(PROMOTED AND DELIVERED)`, stays in the title.
- A new `defaults.json` still gets the umask default.
- A project `config.json` above 1 MiB is now reported as unreadable in the Config tab, because both files
  use the capped reader the rest of the state reader uses.

## Release note

A global save no longer writes unset keys as null into `defaults.json`, and the next global save removes
the nulls that are there. Projects created from such a file keep theirs; remove them from the project's
`config.json`.

## Public API changes for the next minor release

- `state_reader::config_json`: `load_config_file` replaces `load_user_defaults` and
  `load_user_defaults_from`.
- `state_reader::roadmap_md`: new `phase_section_title`.
- `ProjectViewCache`: new fields `defaults_config_error` and `defaults_user_config_error`.

## Deviations from Plan

- `src/state_reader/disk_status.rs` and `src/state_reader/driver_frontmatter.rs` also changed, comments
  only: who uses which capped reader.
- `phase_section_title` also reads the bracket and custom heading grammars, because the locator it shares
  finds those sections too. It has its own test.

## Self-Check: PASSED
