---
phase: quick-261229-gc3
plan: 01
quick_id: 261229-gc3
subsystem: docs
tags: [docs, driver, one-off, planted-files]
requires: [261229-gc0, 261229-gc1, 261229-gc2]
provides:
  - "docs that describe the planted-file check as a notice, with the stops and risks that remain"
key-files:
  created: []
  modified:
    - docs/DRIVER-SANDBOX.md
    - docs/CONFIGURATION.md
    - docs/ARCHITECTURE.md
    - README.md
    - src/launcher/push/planted.rs
    - src/launcher/push/planted/across_runs.rs
    - src/state_reader/driver_frontmatter.rs
    - src/driverctl/store.rs
decisions:
  - "The docs name one more risk than the plan: a changed hook in a folder that core.hooksPath names counts as the project's own"
plan_head_before: bcbfe378
plan_head_after: e4b9d427
commits: 2
status: complete
---

# Quick 261229-gc3: docs and comments of the planted-file check Summary

Docs, README and comments say that findings are listed, logged and recorded and stop no push,
launch or landing, what `--ack-planted` is for, what still stops a push or a landing, and which
risks remain.

## Commits

| Task | Commit | What |
|---|---|---|
| 1 | dacda617 | the four documents |
| 2 | e4b9d427 | comments, and names of tests, their helper and local variables |

## The residual risks and what shows them

| Risk in the docs | Shown by |
|---|---|
| A config or hook an agent left runs when the user runs git there | nothing reverts it: `planted.rs` only reads, `record_planted` in `run.rs` says so at the end of a launch |
| A landing uses the checkout's git configuration; only hooks are held back | `fast_forward_checkout` and `status_in` in `land.rs`, `ForMerge` in `hooks.rs` |
| A changed hook in a folder that `core.hooksPath` names counts as the project's own | `Finding::is_git_relevant`, `git_relevant` and `Open::has` in `across_runs.rs`; seen with a throwaway test (below) |
| A push sends what git finds in the checkout | `checkout_tip`, `fetch_tip` and `UPLOAD_PACK_WITHOUT_PROTOCOL`; the scan and `check_destination` still apply |
| A fetch from a clone takes objects its alternates name | `own_git_data` does not look at `objects/info/alternates` |

## The stops the docs list

- Driver push (`push_run_with`, `push_tip`, `push_finished_run`): a credential, a destination
  outside the namespace, a run that is live or not done, parked or stopped, no recorded branch, no
  pinned URL, a remote that does not answer or refuses, commits that cannot be fetched or scanned.
- One-off landing and push: as before, and a clone that cannot be read (`own_git_data`, the list
  of submodules, git settings that cannot be taken over). An unclean tree after the resolver.
- Removal of a clone: findings keep it.

## Deviations from the plan

1. `across_runs.rs` is in the commit of Task 2: the comment on `Begun::baseline` did not say that
   a push without a baseline gives the checkout's git no transport.
2. The risk about `core.hooksPath` folders is not in the plan or the other summaries.
3. The other places the summaries list (`run.rs` about 891, `across_runs.rs` about 328 and 469)
   are correct on the merged tree and were left alone.

No code had to be fixed on the merged tree.

## Checks (raw output)

- Both `<verify>` blocks of the plan pass. `launcher::push::planted`: 133 tests before and after.
- `--lib launcher::push::` 204 passed; `cargo fmt --check` and clippy (`--locked --all-targets
  -D warnings`) clean.
- On the merged tree: `launcher_push` 69 passed; `oneoff_e2e`, the tests about findings, hooks,
  missing objects and foreign git data, 11 passed.
- Throwaway test, not committed: a driver run commits a change to a hook in `.githooks`; the
  finding is listed, and the hook runs at the landing of a one-off run started afterwards.
- No full suite in this item.

The diff of the source files has comments and renamed test items only.

## Known Stubs

None.

## Self-Check: PASSED
