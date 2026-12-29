---
phase: quick-261229-gc2
plan: 01
quick_id: 261229-gc2
subsystem: oneoff
tags: [git, sandbox, one-off, landing, planted-files]
requires: [261229-gc0]
provides:
  - "land::from_agent_clone: how every fetch names a run clone or land clone"
  - "land::note_findings, land::findings_lines: findings as a note in the record and in messages"
  - "resolve::Merged.findings: what was found in the land clone, or in a resumed run's clone"
affects: [261229-gc1, 261229-gc3]
key-files:
  created: []
  modified:
    - src/oneoff/land.rs
    - src/oneoff/launch.rs
    - src/oneoff/resolve.rs
    - src/oneoff/recycle.rs
    - src/oneoff/removal.rs
    - src/oneoff/removal_proof.rs
    - tests/oneoff_e2e.rs
decisions:
  - "one stop stays: a clone whose git data is not its own is not read"
  - "the baseline of a resume with a resolver is taken after the host's merge stopped, right before the resolver"
  - "the record names up to 10 findings per place"
plan_head_before: b035c2bc54bb4dd19f20760886440780c42c1c5e
commits: 4
status: complete
---

# Quick 261229-gc2: planted-file findings in one-off runs are a note Summary

A one-off run with planted-file findings is settled, tracked, pushed and merged, with and
without the resolver, and an orphan's commits are kept. The findings become a note in the record
and in the output. Fetches from a run clone or land clone start nothing that the clone names;
marker tests prove it, each with a control.

## Commits

| Task | Commit | What |
|---|---|---|
| 1 | 8a39bc6a | settling, tracking, merge and push of a run: note instead of stop; safe fetches |
| 2 | beb1cccc | land clone and resolver: note instead of stop; baseline of a resume |
| 3 | 4b6c508a | orphans: commits are kept despite findings; removal messages name the findings |
| 3 | e07f129d | extra test: a clone whose git data is in another place is not read |

## The stops that stay

1. **Git data that is not the clone's own** (`own_git_data`). The run stays unsettled, the reason
   is recorded, and the next scan asks again. Merge and push refuse it with the reason.
2. **Deleting a clone with findings.** This is not a stop of the landing: the clone is kept,
   because it cannot be checked for work that is nowhere else.
3. **The resolver's clean-tree check** (point 5 below). It is about unfinished work.
4. What `git_in_clone` itself refuses (from gc0): a `.gitmodules` git cannot read, a `config`,
   `info/*` or `shallow` file that is not a regular file or is over 1 MiB, an unknown repository
   extension. A run with one of these stays unsettled with that reason. gc0's rule for `merge`
   does not stop a landing or resume, because both merges run in a clone just made.

## For gc3 (docs)

1. `push_tip` does not call `own_git_data`, because its source may be the project; `push_locked`
   calls it for a run clone.
2. The upload-pack option and the check in a fetch are for clones only. When the run's clone is
   gone, the source is the project itself, which may be a partial clone that completes itself.
3. The baseline of a resume with a resolver session is taken after the host's merge has stopped
   at the conflict, directly before that session. What the checkout brought in is no finding;
   what the resolver wrote is one. Without a resolver session it is taken before the run's
   session, as before.
4. The stop for foreign git data, as above.
5. Uncommitted or untracked files, a nested repository among them, still fail a resolution. In a
   folder the project ignores, a nested repository is only a finding.
6. A landed run with findings keeps its clone until the owner discards the run. A fetch also
   takes objects through `objects/info/alternates`: content, which the review of the landed range
   covers; it starts nothing.

Texts that changed: "entries that git could act on in <place>: N new or changed (…); nothing here
starts them" (record; the output has the same as `note:`, then `planted:` lines), "kept N
clone(s) that could not be checked or hold something that is nowhere else" (recycle), and "N
git-relevant planted finding(s) in the clone (<names>); it stays, because it cannot be checked
while they are there" (removal).

Places outside this item that still describe a gate:

(found by searching for "planted", not by reading the files through)

- `docs/CONFIGURATION.md`, about lines 489, 538, 616, 640, 716-724 and 753-755. Line 820 is about
  removal and still holds: findings keep the clone. Lines 570 and 632 are about driver runs (gc1).
- `docs/DRIVER-SANDBOX.md`, about 185-263 and 322: driver runs, `--ack-planted` (gc1).
- README has no match; `docs/ARCHITECTURE.md` 381 only names the check.
- `src/launcher/push/planted.rs`, about 421 ("blocks the push") and 2775 (`--ack-planted`);
  `src/launcher/run.rs`, about 891 ("in strict mode"); `planted/across_runs.rs`, about 328 and 469.

## Red runs, per test

Every test below failed once and passes on the committed code.

| Test (`tests/oneoff_e2e.rs` unless noted) | How it was seen red |
|---|---|
| `findings_in_the_clone_are_a_note_for_settling_push_and_merge` | source before this item (the stop) |
| `a_landing_goes_on_past_findings_and_names_them` | same |
| `a_run_that_was_left_unread_is_read_by_the_next_scan_and_lands` | same |
| `recycle_a_crashed_run_with_a_planted_file_keeps_its_clone` | same |
| `a_run_that_leaves_a_repository_is_landed` | same |
| `a_one_off_push_scans_every_commit_it_sends` | same |
| `findings_in_the_land_clone_are_a_note_and_start_nothing` | same |
| `recycle_an_orphan_with_findings_is_preserved_and_its_folder_kept` | the orphan stop |
| `a_clone_that_lacks_objects_starts_no_command_it_names` | the stop; and with the upload-pack option taken out, where the marker `ssh` ran |
| `a_land_clone_that_lacks_objects_starts_no_command_it_names` | the same two ways |
| `what_a_resolver_wrote_in_a_resume_is_a_finding` | the stop; and with the baseline taken after the resolver |
| `what_the_checkout_brought_into_a_resume_is_no_finding` | baseline taken before the host's merge (the old source passes it) |
| `a_clone_whose_git_data_is_in_another_place_is_not_read` | `own_git_data` taken out of merge and push: the merge landed |
| `land.rs`: `findings_are_a_bounded_note_for_each_place` | no limit on the names |
| `recycle.rs`: `a_planted_file_keeps_the_clone` | names taken out of the message |
| `recycle.rs`: `settling_a_clone_with_a_finding_reads_it_and_notes_the_finding` | the stop put back into `settle_work` |
| `recycle.rs`: `a_run_with_a_finding_is_settled_once_and_its_clone_goes_after_the_finding` | same |
| `recycle.rs`: `a_run_that_git_gave_no_answer_about_is_settled_by_the_next_scan_and_lands` | same |

A test stops at its first failure, so later assertions in the same test were not each seen
failing on their own.

## Deviations from the plan

1. `push_locked` keeps `may_complete_itself: false` for the project as source too, as before.
   The plan's point 2 says the project gets neither option nor check. This is the safer side; a
   partial-clone project that lacks an object of the run fails that push instead of fetching it.
2. The record names up to 10 findings (`first_of`), not the 3 of `some_of`, so that a hook,
   config keys and a nested repository can all be named.
3. For an orphan with a nested repository the reason given first is "the clone has another
   repository inside", not the finding. The test covers both reasons.
4. A merge of a clone that lacks an object fails at the fetch into the project. The later fetch
   into the land clone uses the same arguments, but no test reaches it with a missing object.
5. A resume that ends before a baseline exists is compared without one: more findings are listed
   and the clone is kept, as before.
6. One converted unit test and one end-to-end test beyond the plan (the last commit).

Replaced because they asserted the stop: `a_refused_landing_names_the_planted_files`,
`a_landing_after_the_planted_files_went_names_the_command_that_looks_again`,
`recycle_an_orphan_with_a_planted_file_is_kept`.

## Tests (raw output, on the last commit)

`--lib oneoff::` 451 passed, `oneoff_e2e` 94, `oneoff_taskctl` 5, `oneoff_runtime_seam_guard` 2,
`spawn_seam_guard` 13; none failed, none ignored. Clippy (`--locked --all-targets -D warnings`)
and `cargo fmt --check` are clean. No full suite in this item, and no unexplained failure.

`tests/launcher_push.rs::a_one_off_that_leaves_a_repository_is_not_landed` asserts the old stop.
It was not run here; it is expected to fail on this branch until gc1, which removes it, is merged.

## Known Stubs

None.

## Self-Check: PASSED
