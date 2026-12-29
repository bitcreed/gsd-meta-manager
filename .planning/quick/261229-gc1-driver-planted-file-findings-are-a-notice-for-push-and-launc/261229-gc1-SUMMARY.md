---
phase: quick-261229-gc1
plan: 01
quick_id: 261229-gc1
subsystem: launcher
tags: [git, driver, push, launch, hooks]
requires: [261229-gc0]
provides:
  - "a driver push and a launch that never wait for the planted-file check"
  - "the event push-planted"
  - "a run baseline that is the checkout at launch"
affects: [261229-gc2, 261229-gc3]
key-files:
  modified:
    - src/launcher/push.rs
    - src/launcher/push/planted/across_runs.rs
    - src/launcher/run.rs
    - src/oneoff/hooks.rs
    - src/cli.rs
    - src/driver_templates/assets/LOG.md
    - tests/launcher_push.rs
    - tests/launcher_e2e.rs
decisions:
  - "Without a baseline the git in the checkout gets no transport either"
  - "A launch that is missing in the record leaves an empty planted-unlisted file in its state folder"
metrics:
  duration: 87 min
  completed: 2026-12-29
  tasks: 3
  commits: 3
status: complete
---

# Quick 261229-gc1: findings are a notice for driver push and launch Summary

A driver push lists and logs what git could act on in the checkout and sends the commits; the
git in the checkout gets no transport while anything was found. A launch never waits for the
record of open entries, which now only decides which hooks start at a landing and whether that
transport is allowed.

## Commits

| Task | Commit | What |
|---|---|---|
| 1 | 41995046 | the push goes on past findings; an earlier park is lifted by a plain push |
| 2 | 52539fca | the baseline is the checkout at launch; a record problem is a warning |
| 3 | 6362d020 | the landing says how to accept a hook; help and log grammar |

## The stops that stay

No planted-file finding stops a driver push or a launch any more, and no git command of a driver
push needed to keep such a stop. After the notice only `for-each-ref` (settings from the
program's folder), `ls-remote` and `fetch` touch the checkout; `gh` runs in the driver root.

What still stops a push is not about planted files: the credential scan, the destination check,
a run that is live or not finished, no recorded branch, no pinned push URL, a remote that cannot
be asked.

One effect remains: in a partial clone that lacks an object the push needs, the push fails while
there are findings, open entries, no baseline or an unusable record, because git may not fetch
the object there. Nothing is parked, and the message names
`git fetch --refetch --no-filter <remote>`.

Hooks that cannot be proved to be the owner's do not start at a landing; the landing goes on.

## Red runs

- Against the stop: the four new tests of Task 1 in `tests/launcher_push.rs`.
- With the transport always allowed: `a_project_that_lacks_objects_starts_no_command_it_names`
  (the marker is there). With only the question to `open_in` taken out: the same test at the
  next run, and `the_checkout_side_gets_a_protocol_only_when_nothing_was_found`.
- Without the `planted-unlisted` file and without the check that the folder can be written:
  `without_a_record_that_can_be_written_nothing_is_proved`,
  `open_in_is_an_error_while_the_folder_cannot_be_written`,
  `a_run_that_is_not_in_the_record_is_not_forgotten_while_it_is_live`, and
  `a_hook_with_an_open_finding_is_not_recorded_as_the_projects` (at the case "a launch"; the
  case "the folder" comes after it and was not seen failing on its own).
- With the normal state as the baseline:
  `what_a_run_left_is_listed_by_that_run_only_and_stays_open`,
  `a_run_neither_waits_for_nor_lists_what_the_run_before_it_left`,
  `a_run_that_leaves_a_repository_is_pushed_and_names_it`.
- With open entries not left out: `a_hook_a_driver_run_left_runs_after_it_was_accepted` and
  `a_hook_a_driver_run_left_runs_at_no_landing_until_it_is_accepted`.
- No separate red run: `a_project_record_that_cannot_be_written_is_a_warning` (the test it
  replaces asserted the opposite) and the tests of the help and of the message.

## Tests (raw output)

`launcher_push` 69 passed, `launcher_e2e` 41, `spawn_seam_guard` 13, `async_blocking_guard` 8,
`oneoff_e2e` 86, and 783 unit tests (`oneoff::`, `launcher::push::`, `launcher::run`, `cli::`,
`driver_templates`); none failed. Clippy with `-D warnings` on all targets and the format check
are clean. No full suite in this item.

## Deviations from the plan

1. `src/oneoff/hooks.rs` is also in the commit of Task 2, one line in a test, because `begin`
   returns no error any more.
2. The missing-object message says "while the planted-file check has findings", because the
   transport is also withheld for open entries and an unusable record.
3. Two tests more than planned: `a_run_that_is_not_in_the_record_is_not_forgotten_while_it_is_live`
   and `a_message_says_how_to_accept_only_what_the_check_has_open`.
4. The worktree started at an older commit and was fast-forwarded to b035c2bc before any change.

## For gc3

Comments in `src/launcher/push/planted.rs` that still speak of a stop or an older baseline (the
file was not touched):

- the module head ("the push refuses, and the operator decides"),
- `Snapshot::accepted` ("the owner accepted"; a baseline now carries these digests as well),
- `FindingKind::ScanIncomplete` ("does not block the push"),
- `Finding::is_git_relevant` ("blocks the push"),
- `recorded_by_version_1` ("would be parked"),
- `standing_configs` ("listed until the owner accepts them, also when they were there at
  launch"; they are now listed only when they changed since the launch, or without a baseline),
- in `found`: the comment on `now.truncated` and "unless the owner accepted what they say".

What the documentation has to say:

- A finding is listed by the run that made it, also after `--ack-planted`; later runs do not list
  it. `PLANTED <n>` counts it as before.
- `push-planted findings=<n>` is a new event in LOG.md.
- `--ack-planted` is optional and works on the project's record only. A hook it accepts starts
  for one-off runs that are started afterwards.
- When the record could not be read, or not written at a launch, everything git could act on
  counts as open: no hook of the project starts at a landing until the owner accepts. The launch
  warns and names the command.
- If the state folder of the run cannot be written either, the missing entry can only be named in
  that warning.
- The launch still says "inspect them before running git or claude there". That stays true: git
  that the user runs in the checkout starts what a run left there.

## Self-Check: PASSED
