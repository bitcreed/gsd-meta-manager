---
quick_id: 261226-1ht
phase: quick-261226-1ht
plan: 01
status: complete
subsystem: state-reader
tags: [state-reader, archive, config-unset, frontmatter, queue, tests]
completed: 2026-12-26
commits: 7
plan_head_before: 9ea849b277cb1db8da4bb2d6c77f90361866e6a4
requirements-completed: [F1, F2, F3, F4, F5, F6, F7]
key-files:
  modified:
    - src/state_reader/disk_status.rs
    - src/state_reader/roadmap_md.rs
    - src/state_reader/state_md.rs
    - src/state_reader/phase_identity.rs
    - src/state_reader/fence.rs
    - src/state_reader/mod.rs
    - src/state_reader/queue_md.rs
    - src/state_reader/config_set.rs
    - src/atomic_file.rs
    - src/config_apply.rs
    - src/next_cli.rs
    - docs/CONFIGURATION.md
    - tests/next_cli.rs
    - tests/state_reader_test.rs
    - tests/config_apply_cli.rs
    - tests/config_set_roundtrip.rs
---

# Quick 261226-1ht: Review findings (round 2), set 2 Summary

An open phase no longer counts as complete because an old phase has its number, `config unset`
removes explicit nulls and refuses names gsd-core does not know, a pause in STATE.md or a root
marker is no longer missed, and the queue file keeps its permission bits.

## Commits

| Commit | Finding | What |
|--------|---------|------|
| 68fa1c86 | F1 | an open phase takes an archived directory only when something says that it is its own; the phase counts and `next` see open phases that only a shipped milestone's range holds |
| aa90c0dd | F2 | `config unset` shows and removes an explicit null |
| a76aae36 | F3 | `config unset` fails for an absent key that gsd-core does not know |
| 75b4be4b | F4 | a STATE.md with blanks behind its opening `---` is read |
| 65618439 | F5 | a root `.continue-here.md` that cannot be read stops the router |
| 3e0fea97 | F6 | QUEUE.md keeps its permission bits; a new one follows the umask |
| c8997688 | F7 | a test fails when `--- text` closes a frontmatter block |

No finding was judged wrong. F8 of the set concerns a text outside this repository.
`cargo check` passed at each commit, tests included.

## Tests seen failing first

All on the old source, in one run.

- **F1**
  - `an_open_phase_does_not_take_a_shipped_phases_archive`: `both ranges: 1`, Complete instead of NoDirectory
  - `a_phase_finds_its_own_archive_behind_another_phases`: found `v1.0-phases/01-old`
  - `an_open_phase_with_a_shipped_phases_number_is_the_target_and_holds_back_the_next` (tests/next_cli.rs):
    `target_phase` null instead of 1
- **F2**
  - `an_unset_takes_a_null_out_of_the_file`: no call and `(unset)` for `{"mode":null}`
  - `a_success_that_left_the_null_is_a_failure`: `(unset)` instead of `null`
  - `unset_removes_a_null_and_shows_it` (tests/config_apply_cli.rs): `already unset`
  - `the_config_command_sets_and_unsets_through_the_installed_gsd_tools`, new part: `0 changed, 2 already unset`
- **F3**
  - `unset_fails_when_gsd_tools_does_not_know_an_absent_key`: `already unset`, exit code 0
  - `unset_of_an_absent_key_that_gsd_tools_knows_changes_nothing`: gsd-tools was never asked
- **F4**
  - `blanks_behind_the_opening_line_are_accepted`: `Absent`
  - `only_dashes_and_blanks_open_a_block_and_an_open_one_is_unreadable`: `--- ` was `Absent`
  - `a_blank_behind_the_opening_line_of_state_md_costs_neither_status_nor_pause`: status `unknown`
- **F5**
  - `a_root_marker_stops_the_router_unless_it_is_absent_or_blank`: false for 1048577 bytes
  - `a_state_md_above_one_mib_still_loads`, whose last assertion turned around
- **F6**
  - `a_save_keeps_the_mode_of_the_queue_file`: 0644 instead of 0600
  - `a_new_queue_file_gets_the_mode_the_umask_leaves` (tests/state_reader_test.rs): 0644 under umask 077
  - `a_save_leaves_only_the_queue_file`, with its new expectation

These tests cover rules that were right before or code that is new, so only the mutations below show that they
can fail: `an_archive_stays_the_phases_own_on_the_roadmaps_or_the_archives_word`,
`an_archive_belongs_to_an_open_phase_whose_id_never_restarts`,
`open_phases_in_a_shipped_range_count_while_the_current_milestone_names_none`,
`a_name_no_section_has_is_left_to_gsd_tools`, `a_gsd_tools_that_cannot_be_asked_leaves_the_key_unknown`,
`a_link_is_replaced_by_a_file_of_its_own_mode`, `a_project_without_a_planning_folder_has_no_root_marker`.
`the_question_about_an_unset_key_is_answered_and_changes_nothing` checks the installed gsd-core and was not seen
failing.

## Mutations

Each was made alone, seen failing in the named test, and taken back.

| Finding | Mutation | Failing test and message |
|---------|----------|--------------------------|
| F1 | the tick never says "reused" | `an_open_phase_does_not_take_...`: `the shipped bullet alone: 1`, Complete |
| F1 | the tick always says "reused" | `an_archive_stays_the_phases_own_...`: `a ticked phase of a flat list`, NoDirectory |
| F1 | no comparison with the current milestone's archive | `an_archive_stays_the_phases_own_...`: `the archive of the milestone STATE.md names`; `a_phase_finds_its_own_archive_...`: None |
| F1 | the declared-milestone rule removed | `an_archive_stays_the_phases_own_...`: `a phase under the heading of v1.0`; `an_open_phase_does_not_take_...`: `both ranges, phase 1 ticked` |
| F1 | the early return ignores the convention | `an_archive_belongs_to_an_open_phase_...`: `1-05`, NoDirectory |
| F1 | the early return ignores custom-shaped ids | the same test: `AUTH`, NoDirectory |
| F1 | the rule for a number listed as shipped and as live removed | `an_open_phase_does_not_take_...`: `a collapsed list of v1.0, phase 1 ticked`, Complete |
| F1 | the search ends at the first archive with a match | `a_phase_finds_its_own_archive_...`: None |
| F1 | no stand-in phases for the counts and `next` | `an_open_phase_does_not_take_...`: (0, 0) instead of (0, 2); the `next` test: `target_phase` null |
| F1 | the stand-in keeps archived phases | `open_phases_in_a_shipped_range_...`: `phase 1 shipped` |
| F2 | the null paths are always empty | `an_unset_takes_a_null_...`, `a_success_that_left_the_null_...`, `unset_removes_a_null_and_shows_it` |
| F2 | the paths not handed over for `parallelization` | `an_unset_takes_a_null_...`: no call for `{"parallelization":null}` |
| F2 | the paths not handed over for `agent_skills` | the same test: no call for `{"agent_skills":null}` |
| F2 | nulls deeper than two levels not looked up | the same test: `brand_new.section.name` |
| F3 | "has a field" always true | `unset_fails_when_gsd_tools_does_not_know_...`: `already unset`; `a_name_no_section_has_...`; `a_gsd_tools_that_cannot_be_asked_...` |
| F3 | "has a field" always false | `unset_of_an_absent_key_this_build_has_a_field_for_asks_nobody`: `failed: Error: Unknown config key` |
| F3 | a dry run asks too | `neither_a_dry_run_nor_a_set_asks_whether_a_key_is_known` |
| F4 | any text after the opening dashes accepted | `only_dashes_and_blanks_open_a_block_...`: `--- text` |
| F5 | every read error means "no marker" | `a_root_marker_stops_the_router_...`: 1048577 bytes |
| F5 | the presence condition removed | `a_project_without_a_planning_folder_has_no_root_marker` |
| F6 | the bits of the existing file ignored | `a_save_keeps_the_mode_of_the_queue_file`: 0664 instead of 0600 |
| F6 | the link at the path followed | `a_link_is_replaced_by_a_file_of_its_own_mode`: 0400 |
| F7 | a line that goes on after a blank closes | `only_a_line_of_its_own_closes_a_block`: the block ended at `--- foo` |

The first version of the bracket test did not fail when only the convention check was removed, because the check for
custom-shaped ids covers `GSD.01-05` too. The test now also has a milestone-prefixed and a custom phase, and each of
the two checks is needed by one of them.

## Decisions

All inferred and reversible.

- F1: an archived directory belongs to a live phase only on evidence, in this order: the number is listed as
  shipped and as live (reused); the archive is the current milestone's (its own); the current milestone declares
  phases (reused when the phase is one of them, its own when another milestone holds it); otherwise the tick.
- F1: this applies to ids that can restart. Bracket, milestone-prefixed and custom ids are left out.
- F1: a phase that the live list does not name keeps its archive, so shipped phases still open.
- F2: `parallelization` and `parallelization.enabled` are one setting for a null, as on the Config tab.
- F3: gsd-core judges the name, no key list was added. It is asked only when the key is absent and this build has
  no field for it, once per project. When it cannot be asked, the project counts as failed.
- F3: a dry run starts no process, so it does not notice an unknown name. The docs row says so.
- F4: the opening line is accepted rather than reported as unreadable, because the values are there.
- F6: a QUEUE.md that is a link is replaced as before and counts as a new file.

## Deviations from the plan

1. **[Rule 1] `next` and the phase counts needed a change of their own (F1).** With only the shipped bullet, the
   range of v1.0 also holds the new phases 1 and 2. They were in no current milestone, so `next` had no target and
   the count was 0 of 0, whatever the archive rule says. `ProjectState::current_milestone_phases` lets the live
   phases of shipped milestones stand in while the current milestone names no phase and one of them is open.
   `phase_progress` and `next` use it. This touches `src/next_cli.rs`, which the plan did not list.
   `in_current_milestone` is unchanged, so the owner inbox reads the same files as before.
2. In the case with a ticked phase 1, the count is 1 of 2 and not 0: a tick counts for a phase without a directory,
   as an existing test pins.
3. DIRECTION.md, a file this app writes, is read by the function that reads STATE.md. It accepts blanks behind the
   opening line as well.

## User-visible changes

- `status`, `next` and the phase counts no longer show an open phase as complete because an archive holds an old
  phase with the same number. The other side of this: a finished phase that has no tick, and that nothing else ties
  to its archive, now shows as open.
- `config unset` shows `null` for an explicit null and removes it. For a null that gsd-core refuses to remove, such
  as the bare `agent_skills`, it reports the refusal instead of `already unset`.
- `config unset` with an unknown key fails with gsd-core's reason and exit code 1. For an absent key this build has
  no field for, it runs gsd-tools once per project. `a` on the Config tab uses the same code.
- A STATE.md with blanks behind its opening `---` gives its status, and a recorded pause parks.
- A root `.continue-here.md` that is too large or not text stops the router.
- QUEUE.md is no longer set to 0644 by every save.

## Public API changes

- New variant `ConfigSetCall::CheckUnset { key }`. An exhaustive `match` on the enum outside this crate needs an arm.
- New method `ProjectState::current_milestone_phases`.

## Checks

On the committed tree:

- all unit tests: 4797 passed, 0 failed, 3 ignored
- `config_apply_cli` 17, `config_set_roundtrip` 11, `next_cli` 20, `status_cli` 35, `state_reader_test` 72 (1 ignored),
  `driver_router_conformance` 9, `driver_router_table` 12, `spawn_seam_guard` 12, `ui_thread_blocking_guard` 3,
  `async_blocking_guard` 8: all passed
- no test against the installed gsd-core reported that it was skipped
- `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`: clean

## Not checked

- The other integration tests.
- macOS and Windows builds. Without unix permissions `write_atomic_keeping_mode` only replaces the file.
- A gsd-core before v1.14.0, which ignores `--dry-run` for the question of F3.
- The Roadmap tab: it draws the stand-in phases of deviation 1 under the band of the shipped milestone.
- The owner and group of QUEUE.md: only the permission bits are kept.
