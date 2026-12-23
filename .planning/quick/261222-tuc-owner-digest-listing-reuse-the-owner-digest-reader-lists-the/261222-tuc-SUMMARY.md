---
quick_id: 261222-tuc
phase: quick-261222-tuc
plan: 01
subsystem: state_reader/owner_items
tags: [owner-digest, performance, measurement]
status: complete
completed: 2026-12-22
key-files:
  created: []
  modified:
    - src/state_reader/owner_items/mod.rs
decisions:
  - "The owner digest keeps listing the phase directories itself: neither kind of repeat reaches the 10% / 5 ms rule"
actuals:
  tasks: 2
  commits: 1
---

# Quick 261222-tuc: Owner digest listing reuse Summary

**Left as it is, because the repeated listings are cheap: listing again what the parse listed costs
2.1% of a warm parse plus digest, and the digest listing its own directories again costs 3.6%.** Two
thirds of the repeats (540 of 803) are the digest repeating itself, not the parse.

## The rule, fixed in the plan before measuring

Share a listing only if its replay costs at least 10% of the warm parse plus digest CPU over all
projects, or at least 5 ms of CPU in any single project. A and B are judged separately.

| | A: digest repeats the parse | B: digest repeats itself |
|---|---|---|
| Repeated opens, 25 projects | 263 | 540 |
| Warm CPU, all projects (sum of medians) | 7.65 ms | 12.83 ms |
| Range per round, all projects | 6.85 to 8.62 ms | 11.91 to 14.90 ms |
| Share of warm parse plus digest (358.07 ms) | 2.14% (rounds 1.82 to 2.41) | 3.58% (rounds 3.15 to 4.17) |
| Largest single project | P15, 1.11 ms (0.84 to 1.43) | P12, 1.42 ms (1.16 to 2.17) |
| Cold CPU, all projects | 8.56 ms | 14.03 ms |
| Outcome | leave | leave |

A and B together are 5.7%, so even the sum stays under the rule. The project that pays the most for
both is P12, with 1.96 ms.

## Other measurements

| | Directory opens | Warm CPU, sum of medians | Cold CPU, median of 5 processes |
|---|---|---|---|
| Parse | 299 | 197.23 ms | 295.06 ms |
| Digest | 1158 (618 distinct directories) | 160.84 ms | 350.59 ms |

- One project, P13, spends 12.7% of its own parse plus digest on A and B. That is 0.59 ms, because
  its parse and digest are small. The rule has no share per project, so this does not trigger it.
- The open counts are identical to the planner's first measurement, and so is A's cost (7.7 ms).

## How it was measured

- Opens: `strace` on the release binary, `next <alias> --json` (parse) against
  `inbox <alias> --json` (parse plus digest), counting successful `O_DIRECTORY` opens under
  `.planning`. No trace line failed to parse, and the parse never opened a directory the `inbox` run
  did not.
- CPU: a throwaway harness reading `CLOCK_THREAD_CPUTIME_ID`, 41 warm rounds over all projects in
  one process, and five fresh processes for the cold round. The replay reads each entry's name and
  type.
- The trees were copies of the 25 registered projects' `.planning/` folders. Every run used a scratch
  config.
- Limits: the machine was very busy (1-minute load average 164 before and 109 after). CPU time is
  less sensitive to that than wall time, but not immune, so read the ranges. The filesystem cache was
  warm in every run, the cold ones included: "cold" means only the process's own parse caches.

## Why not share anyway

- A: the loader can run the digest later than the parse that made its state. A listing carried in
  the state would hide a file written in between.
- B: it could live for one digest call without going stale, but it saves too little to change three
  readers that filter differently.

## Tasks

| Task | Result | Commit |
|---|---|---|
| 1. Measure and apply the rule | leave A, leave B | none, by plan |
| 2. Record it at `read_owner_digest` | doc comment only | 33861148 |

## Checks

- The checks of Task 1 and Task 2 pass. The diff against e1145cae has only `///` lines.
- `cargo fmt --check` and `cargo clippy --locked --lib -- -D warnings` pass.
- No tests were run: no executable line changed. For the same reason there is no before/after
  comparison of the `status`, `inbox` and `next` output.

## Deviations from Plan

- `cargo -j 4` instead of 6, as the batch brief asks.
- 41 warm rounds instead of the minimum of 15, for a tighter median.
- `[inferred]` The comment rounds the numbers (7.7 and 12.8 ms, 2% and 4% of 358 ms). The exact ones
  are here.
- Not done, as the batch brief asks: STATE.md, ROADMAP.md and the musk ledger are untouched.

## Known Stubs

None.

## Self-Check: PASSED
