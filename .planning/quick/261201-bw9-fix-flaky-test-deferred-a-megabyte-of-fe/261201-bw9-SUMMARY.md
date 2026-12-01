---
quick_id: 261201-bw9
status: complete
base: 28d6915ca78408623f1967d01878f37d5935db98
commits:
  - 6fe1a8f0  # test: megabyte deferred-items tests bounded by fence work (deferred.rs)
  - 48006b6b  # test: alias-bomb scan test loses its wall-clock bound (scan.rs)
files_modified:
  - src/state_reader/owner_items/deferred.rs
  - src/state_reader/owner_items/scan.rs
actuals:
  tasks: 2
  commits: 2
---

# Quick 261201-bw9: fix flaky `a_megabyte_of_fence_openers_between_list_items_terminates`

## Root cause

The parser is fine; the test was wrong. The fence scan is linear and bounded by the CR-01 `Work` budget (9 fence scans at 64 KB, 256 KB and 1 MB; 4x time per 4x input in debug, per the plan's scaling table). The test asserted a 15 s wall-clock bound on about 2.6 s of unoptimized CPU, which a saturated machine stretches past 15 s.

## Evidence (all in the debug test profile, 16 CPUs, BASE above)

Build: `rtk bypass cargo test --locked --lib --no-run`, binary `target/debug/deps/gsd_meta_manager-53a7cc92029467cd`.

| Step | Command | Result |
|---|---|---|
| Alone, before | `$BIN --exact ...::a_megabyte_of_fence_openers_between_list_items_terminates` | ok, 2.83 s |
| Alone, before | `$BIN --exact ...::a_megabyte_of_headings_does_not_rescan_the_tail_per_heading` | ok, 1.34 s |
| Stress, before | ten `timeout 180 taskset -c 15 yes >/dev/null &` burners, then `taskset -c 15 $BIN --exact ...::a_megabyte_of_fence_openers_between_list_items_terminates` | FAILED: `parsing 1048572 bytes took 24.45598511s`, 32.25 s wall (decision gate passed first try, no extra burners needed) |
| Alone, after | `$BIN a_megabyte_of_` (both tests) | 2 passed, 2.71 s |
| Stress, after | same ten burners on CPU 15, `taskset -c 15 $BIN state_reader::owner_items::deferred::tests::a_megabyte` | both pass, 42.75 s wall (well over the old 15 s bound, so no clock remains) |
| Mutation | delete `self.work.spend(tail.len())?;` in `Fences::scan_from`, `cargo test --locked --lib -- --exact ...::a_megabyte_of_fence_openers_between_list_items_terminates` | FAILED in 0.65 s with `fence work beyond the linear allowance` (deferred.rs:274); line restored, `git diff --quiet` clean |

Burners were started from the same shell and stopped with `kill $(jobs -p)`; `pgrep -x yes` shows 0 afterwards.

## What changed

Commit 6fe1a8f0 (deferred.rs only; all non-test additions are `#[cfg(test)]`):
- `FENCE_VISITS_LEFT` thread-local (unlimited by default; `CACHE_HITS` shape) and `count_fence_visits`, drawn at the two `scan_fenced_blocks` call sites (`Fences::scan_from` after the budget spend, and `fenced_line_set`).
- Helper `parse_within_linear_fence_work`: allowance `(WORK_PER_LINE + 1) * lines + WORK_PER_LINE * 1024`, tripwire panics at the first visit past it; replaces the clock helper `finishes_quickly`.
- Both megabyte tests use it; test names and the three input strings are byte-identical. The two hostile fence-opener inputs now assert `None`; the headings input asserts `Some`.

Commit 48006b6b (scan.rs only): see the finding below.

## Finding handled: `an_alias_bomb_is_refused_quickly` (I-bw9-7, upgraded from "record only")

The plan said to record it and not change it; the coordinator's rule was to fix it if cheap. It was cheap, with one wrinkle I verified rather than assumed: the clock was its **only** detector. With `refuses_anchors` forced to return false, the scan takes 6.3 s and the block still reads `unknown` (serde_yml fails on it), so the status assertions pass with no clock. The deterministic detector already exists: `frontmatter::tests::an_anchor_or_alias_refuses_the_whole_block` fails in 0.00 s with the refusal removed (checked with the mutation in the tree). So the 1 s clock was removed, the end-to-end assertions (status `unknown`, rows still read) stay, and a comment points at the deterministic test. The test name is kept because phase 34 artifacts cite it (34-06-PLAN, 34-SECURITY); "quickly" is now only a historical name. The frontmatter.rs mutation was reverted (`git restore`), nothing of it is committed.

## Inferred decisions [INFERRED]

I-bw9-1 test wrong, not code (linear scan, constant factor out of scope). I-bw9-2 tripwire panics at the first visit past the bound (a post-hoc count cannot prove termination). I-bw9-3 allowance derived from `WORK_PER_LINE` (budget formula plus one visit per line for per-entry `fenced_line_set` passes). I-bw9-4 headings sibling moves to the same helper. I-bw9-5 1 MB inputs and names stay. I-bw9-6 fence-openers asserts `None` for both inputs. I-bw9-7 as above (changed, in a separate commit, instead of recorded only). I-bw9-8 commit type `test(...)`.

## Deviations

- Rule 1 (find-along-the-way bug fix, per coordinator): commit 48006b6b, described above.
- Doc comment for `FENCE_VISITS_LEFT` sits inside the `thread_local!` block, not above it as the plan said, because rustc warns `unused_doc_comments` for a doc on the macro invocation. Same as the `CACHE_HITS` precedent.
- Alone time for the headings test was 1.34 s, not the planner's 1.27 s. Noise.

## Gates

`cargo fmt --check` ok; `rtk bypass cargo clippy --all-targets --locked -- -D warnings` clean; `rtk bypass cargo test --locked --lib`: 3960 passed, 0 failed, 3 ignored (15.5 s). Task 1 grep gates: no `Instant::now`, `from_secs` or `finishes_quickly` in non-comment lines of deferred.rs; `FENCE_VISITS_LEFT` x4, `count_fence_visits(` x3, helper x4, spend line x1, each input string x1; cfg(test) adjacency awk gate passes. `git status` clean; only the two commits above touch `src/`.

## Other flaky tests seen

None beyond the two clock-bound tests above. Other wall-clock assertions were not audited.

## Self-Check: PASSED
