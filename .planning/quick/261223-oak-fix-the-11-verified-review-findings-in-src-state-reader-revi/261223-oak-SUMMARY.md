---
quick_id: 261223-oak
phase: quick-261223-oak
plan: 01
subsystem: state-reader
tags: [phase-directories, frontmatter, launcher-runs]
status: complete
key-files:
  modified:
    - src/state_reader/disk_status.rs
    - src/state_reader/plan_waves.rs
    - src/state_reader/driver_frontmatter.rs
    - src/driver/direction.rs
commits: 8
plan_head_before: d1e4c1d8
plan_head_after: 7a60d0cc
completed: 2026-12-24
---

# Quick 261223-oak: State reader review findings Summary

A phase's status and directory now come from one lookup, frontmatter scalars are read by one rule, and launcher runs of one day are listed by their last write. All 11 review findings are fixed; none was skipped.

## Findings

| Finding | Commit | Result |
|---------|--------|--------|
| F1 | e06bb41d | `CK-01-foundation` is found for phase 1, live and archived; an unprefixed directory wins |
| F2 | 53f89e3d | `phases/` is asked first; an archive counts only when its number was not reused |
| F3 | 1fea8d59 | runs sort by day, then last write of `DIRECTION.md`, then name |
| F4 | 17309926 | the disposition ledger is opened with the regular-file guard of the other reads |
| F5 | 29c0816c | `status` and `wave` lose a trailing comment and one quote pair |
| F6 | 492342e2 | a PLAN-REVIEW file no longer sets `has_review` |
| F7 | 78912340 | `depends_on` lists at column zero, or after a commented key, are read |
| F8 | 7a60d0cc | one capped run-file reader; its size error names no path |
| F9 | 29c0816c | the superseded-plan doc comment is on its function |
| F10 | 29c0816c | comment cutting and unpadding exist once each |
| F11 | 1fea8d59 | the test helper comment names only the replacement it makes |

## Failing assertions seen first

The new and extended tests ran against the old code before the fixes: 13 failed, 206 passed.

- F1 `a_project_code_prefix_is_ignored_for_a_plain_number`: left `None`, right `Some("CK-01-foundation")`.
- F1 `a_plain_number_does_not_take_a_custom_phases_directory`: left `None`, right `Some("CCM-02-setup")`.
- F2 `a_renumbered_phase_reads_its_own_directory`: left `(Complete, 0)`, right `(Planned, 1)`.
- F2 `a_renumbered_phase_without_a_directory_does_not_open_the_old_one`: left `Some(".../milestones/v1.0-phases/01-old")`, right `None`.
- F3 `runs_of_one_day_are_ordered_by_their_last_write`: left `["20261223-zeta", "20261223-auth"]`, right `["20261223-auth", "20261223-zeta"]`.

F4 to F8 had failing tests as well. `an_archive_counts_when_its_number_was_not_reused` and `a_direction_that_is_not_utf8_is_an_unreadable_row` passed before and after: they pin behavior that must stay.

## Verification

Run on the final tree:

- Library tests of the modules named in the plan, plus `ui::screens::driver_run`: 2176 passed.
- The nine integration test files named in the plan: 227 passed, 1 ignored.
- Clippy with `-D warnings` for the host and for `x86_64-pc-windows-gnu`: clean. `cargo fmt --check`: clean.

The full suite was not run (the coordinator does). The intermediate commits were not built one by one.

## Decisions (inferred, reversible)

- An ambiguous listing ends the search for the status too, as for the directory and in gsd-core.
- A reused number whose directory was archived but which the roadmap still lists as live falls back to the ROADMAP checkbox.
- A roadmap without a list of the shipped phases gives no sign of reuse; such an archive still counts.
- F3 compares the first eight characters of the name without requiring digits. Names without a date that share those characters are ordered by last write too.
- A parked run raises no flag when another run of the same day was written to later; that is the marker's rule.
- `from_raw` of both status types cuts the comment itself, so its callers pass the raw value.
- F1, custom naming: a plain number does not take a prefixed directory that belongs to another declared phase (`AUTH-2-login` stays with `AUTH-2`). gsd-core would hand it over; this reader did not before and still does not.
- `read_capped` in `src/driver/steer.rs` is a further copy of the size rule, on an open handle. The review does not name it and it stays.

## Deviations from Plan

- The loop variable in `strip_trailing_yaml_comment` is now `at_comment_start`, because a comment may also begin at index 0. The plan's check `grep -c 'let mut prev_was_space'` therefore prints 0, not 1; the loop exists once.
- ROADMAP.md is read through `read_document`, which is `read_text_file_capped` with `DOCUMENT_READ_CAP`.

No existing test changed its expectation; `read_driver_run_refuses_an_oversized_direction` became stricter, and four others were extended.

## Self-Check: PASSED
