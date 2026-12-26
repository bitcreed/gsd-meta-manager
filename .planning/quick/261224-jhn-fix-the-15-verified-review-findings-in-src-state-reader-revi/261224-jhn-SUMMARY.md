---
quick_id: 261224-jhn
phase: quick-261224-jhn
plan: 01
status: complete
subsystem: state reader, owner inbox
tags: [state-reader, frontmatter, inbox, workstreams]
key-files:
  created:
    - src/state_reader/fence.rs
  modified:
    - src/state_reader/mod.rs
    - src/state_reader/state_md.rs
    - src/state_reader/disk_status.rs
    - src/state_reader/summary.rs
    - src/state_reader/workstreams.rs
    - src/state_reader/owner_items/frontmatter.rs
    - src/state_reader/owner_items/context.rs
    - src/state_reader/owner_items/gate.rs
    - src/state_reader/owner_items/rules.rs
    - src/state_reader/owner_items/handoff.rs
    - src/app.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/render_escape_guard.rs
    - tests/state_reader_test.rs
    - docs/ARCHITECTURE.md
actuals:
  tokens: 26000
  tasks: 3
  commits: 8
plan_head_before: c1e0a02cab2a7fa3b4415ac4c0ac4aee78075510
plan_head_after: 122ffee225aad852eae3df38478acc10457793cb
completed: 2026-12-25
---

# Quick 261224-jhn: Review findings in the state reader Summary

One fence rule reads every frontmatter block, a STATE.md that cannot be read says so, bare decimals keep their spelling, and the inbox orders phases as the roadmap does.

## Findings

| Name | Result | Commit |
|------|--------|--------|
| F1 | `current_phase`, `current_plan` and `milestone` take a number as the block writes it | 1c5b6988 |
| F2 | `fence.rs` holds the one fence rule and the one parse step | 1c5b6988 |
| F3 | every block is parsed with a final newline | 1c5b6988 |
| F4 | one byte order mark is skipped everywhere | 1c5b6988 |
| F5 | the assertion on the current phase is gone | 1c5b6988 |
| F6 | every error but a missing file sets the marker and `FrontmatterFault::FileNotReadable`; an unreadable ROADMAP.md is logged | 2b141998 |
| F7 | skipped, covered before this item: STATE.md, ROADMAP.md and every other read the finding names use `read_document` or `read_text_file`; no plain read of a project file is left in `src/state_reader` outside tests | - |
| F8 | both fields and the derivation removed, the tests check the shown label | e5f9fbc2 |
| F9 | the three numeric functions removed, the tests use literal ids | 122ffee2 |
| F10, F11 | the anchor check follows flow collections | d5e521c3 |
| F12 | `updated` accepts a bare date | 21805999 |
| F13 | `open_questions_body` is the one lookup | 65561845 |
| F14 | the gate and the groups compare phases with the project's identity | 21805999 |
| F15 | `first_content_line` skips a closed frontmatter block, for the inbox and the pause context | b2dc8d87 |

## Seen failing first

- `a_byte_order_mark_and_an_empty_last_key_do_not_hide_the_state`: status `unknown` instead of `executing`.
- `a_bare_decimal_phase_is_the_phase_as_it_is_written`: `15.1` instead of `15.10`.
- `a_bare_decimal_milestone_finds_its_rows_in_the_progress_table`: `1` instead of `1.0`.
- `a_report_with_an_empty_last_key_or_a_byte_order_mark_keeps_its_status`: `Unparseable` instead of `Passed`.
- `a_state_md_that_cannot_be_read_is_unreadable_and_a_missing_one_is_not`: not marked.
- `an_anchor_or_alias_refuses_the_whole_block` and `prose_with_indicator_characters_is_not_an_anchor`: the new shapes.
- `updated_is_an_instant_or_a_bare_date`: nothing for the bare date.
- `custom_and_bracket_phases_come_out_in_roadmap_order` and `custom_groups_sort_in_the_order_the_roadmap_declares`: `AUTH, SETUP`.
- `the_next_action_of_a_markdown_handoff_is_behind_its_frontmatter` and `a_handoff_md_with_frontmatter_pauses_with_its_first_line`: `---`.

A test with several cases stops at its first failure, so the later cases (byte order mark in a report, the bracket order) had no failing run of their own. The new unit tests in `state_md.rs` were first run after the fix; the three end-to-end tests above cover the byte order mark, the empty last key and the bare decimals before it.

## Tests

All ran directly and passed: 2260 unit tests (state reader, app, detail, normal, escape guard, inbox, router). Integration tests: `state_reader_test` 71, `status_cli` 35, `next_cli` 19, `driver_router_table` 12, `driver_router_conformance` 9, `driverctl_frontmatter` 12, `owner_audit_conformance` 3, `owner_open_conformance` 4, `owner_digest` 48, `inbox_cli` 38, `agents_workstreams`, `ui_thread_blocking_guard`, `async_blocking_guard` and `spawn_seam_guard` 27 together. Clippy and the full suite are left to the coordinator.

## Decisions (inferred, reversible)

- F2: blank lines in front of the opening `---` stay accepted for STATE.md only; a test pins it.
- F2: everything else follows gsd-core's fence. An opening `---` with trailing blanks and an indented closing `---` no longer count, and a line of four or more dashes closes only a block without an exact closer.
- F2: the fence scans in `backlog.rs`, `oneoff/todos.rs`, `driverctl/counters.rs` and `driver/direction.rs` are outside the finding and unchanged.
- F2: `parse_driver_frontmatter` answers an empty block with `NotDriverctl` instead of `NoFrontmatter`.
- F14: groups of a workstream are compared with the identity of the project itself. A group without a phase follows the numbered and declared phases; in a custom or bracket project it came before them.

## Deviations from Plan

- F1 to F5 are one commit, because they change the same functions.
- `test_leading_block_classification` became `a_block_is_absent_open_or_closed` in `fence.rs`.
- Changed expectations through F8, each as the label rules in `document_phase_display` give it: the `stopped_at` text became `P1: Core Infrastructure` and `P1: Unknown`, `Phase 3` became `P3: Unknown`, `Phase 12` and `Phase 14` became `P12: Unknown` and `P14: Unknown`, and the repaired file shows `~ Routine Event Logging`.
- `test_all_phases_complete_is_intermediate` is gone: it pinned a label nobody saw, and `test_classify_status_all_phases_complete_is_idle` covers the status.
- `focus_phase_id_equals_the_number_focus_for_numeric_workstreams` became a table of literal ids, `the_focus_of_numeric_workstreams_at_each_instant`.

## Public API changes for the next minor release

- `ProjectState::current_phase` and `ProjectState::current_plan` are removed.
- `WorkstreamState::focus_phase_number` and `WorkstreamState::live_claim_phase` are removed.
- `FrontmatterFault` has the new variant `FileNotReadable`.
- `extract_frontmatter` answers an empty block with an empty text instead of `None`.
- The order of phases and groups in the inbox JSON changes for custom and bracket projects.
