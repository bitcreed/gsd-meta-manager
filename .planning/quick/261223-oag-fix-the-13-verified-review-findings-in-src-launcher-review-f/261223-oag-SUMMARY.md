---
quick_id: 261223-oag
phase: quick-261223-oag
plan: 01
subsystem: launcher
tags: [launcher, push, sandbox, credential-scan, review-findings]
status: complete
completed: 2026-12-24
requirements-completed: [QUICK-261223-oag]
key-files:
  created:
    - src/launcher/push/history.rs
  modified:
    - src/envelope/scan.rs
    - src/launcher/push.rs
    - src/launcher/process.rs
    - src/launcher/config_dir.rs
    - src/launcher/home.rs
    - src/launcher/host.rs
    - src/launcher/mod.rs
    - src/launcher/run.rs
    - src/launcher/sandbox.rs
    - src/driverctl/store.rs
    - src/driver_templates/assets/LOG.md
    - src/oneoff/land.rs
    - src/oneoff/launch.rs
    - src/task_cli.rs
    - src/app.rs
    - src/ui/screens/driver_launch.rs
    - tests/launcher_push.rs
    - tests/launcher_live_isolation.rs
    - tests/oneoff_e2e.rs
    - docs/CONFIGURATION.md
    - docs/DRIVER-SANDBOX.md
key-decisions:
  - "What the scans leave unread is reported, not refused: there is no override, so a large repository could never push"
  - "A pushurl that is set but not usable pins nothing, instead of falling back to the fetch URL (inferred)"
  - "The claude probe gets 20 s and the detached launch waits 30 s, held together by a compile-time assertion (inferred)"
actuals:
  tokens: 36000
  tasks: 3
  commits: 6
plan_head_before: fb412c465f046c1470cf948caaf21bd0eebc2119
plan_head_after: 6a419c4a1fc874d9df385bef9dc05420f7e4d70c
---

# Quick 261223-oag: Launcher Review Findings Summary

**A push now scans every commit it sends and reports what it could not read, its bookkeeping stays true over refusals and repeated pushes, and symlinked or per-shell tools work inside the sandbox. All 13 findings are fixed, none skipped.**

## Findings

| # | Fix | Commit |
|---|-----|--------|
| F1 | The credential scan also reads each commit and blob the push adds. A finding in any of them refuses the push; the refusal names commit and path and says that only rewriting the branch clears it | `3737ecca` |
| F5, F7 | Files and objects left unread are counted by reason: on stderr or in the returned message, in `state.json` and in the push line of LOG.md | `3737ecca` |
| F6 | The refusal of a mirror without a push URL names the mirror and the remedy; an interrupted mirror setup is repeated | `32d55bd7` |
| F8 | `remote.origin.pushurl` is pinned when it is set | `32d55bd7` |
| F9 | A run parked by a push refusal gets its status and reason back once a push goes through or has nothing left to send | `32d55bd7` |
| F10 | When `gh` fails, the reason and a ready command are printed; the next push repeats the command | `32d55bd7` |
| F11 | A later push keeps the recorded pull request and does not try to open another | `32d55bd7` |
| F4 | One builder and one wait loop for all short host commands; every host `git` loses the inherited repository variables | `c9e06925` |
| F12 | The refusal says whether `claude` was not found, did not answer in time, exited with an error or printed no version | `2e7f00f4` |
| F2 | A symlinked tool stays a symlink inside when the sandbox shows its target | `34a5f3f0` |
| F3 | A tool found below `/run`, `/tmp` or the runtime directory is reached through its real directory, or named in a notice | `34a5f3f0` |
| F13 | The module headers no longer list shipped work as still to come | `c9e06925`, `6a419c4a` |

## The F1 test before its fix

`a_secret_removed_before_the_tip_is_refused` failed with:

```
assertion `left == right` failed: a push that would send the commit holding the key sends nothing
  left: "refs/heads/gsd-auto/p28/r28"
 right: ""
```

## Left to the owner (not built)

- Pinning a push URL later for a mirror that has none: the checkout may be agent-written by then. The remedy is manual: set the remote, delete the mirror, launch again.
- Refusing a push when the scan budget is used up: there is no override, so a large repository could never push. The gap is reported instead.

## Deviations from Plan

1. **[Rule 1 - Bug] `src/task_cli.rs` changed, which the plan does not list.** An error of `task land` was printed as one line, which would have run the scan report together. It is now printed line by line. Commit `3737ecca`.
2. **[Docs] One more step in the F6 remedy.** Adding a remote changes `.git/config`, so a driver run launched before the change reports it as planted and needs `driver push <alias> <run-id> --ack-planted`. docs/CONFIGURATION.md says so and the test covers it. Commit `32d55bd7`.
3. **Commits.** Tasks 1 and 2 are one commit each, not two or three, because the changes share hunks.

## Tests

All runs with `--locked`; the full suite is left to the coordinator.

| Run | Result |
|-----|--------|
| Task 1: lib tests of push, scan, store, templates, land, process | 139 passed |
| Task 2: lib tests of push, store, config_dir, land | 101 passed |
| Task 3: lib tests of home, sandbox, process, host, run, one-off launch, launch screen | 665 passed |
| `launcher_push` | 18 passed |
| `launcher_sandbox` | 18 passed, 1 ignored |
| `launcher_degraded` | 17 passed |
| `spawn_seam_guard` | 10 passed |
| `oneoff_e2e -- push` | 5 passed (after Task 2 and again on the final commit) |
| `launcher_live_isolation` | compiles; both tests are ignored by default |
| `clippy --all-targets -D warnings`, `cargo fmt --check`, the plan's grep checks | clean |

Not run: the ignored tests that need a real `bwrap` sandbox (two in `launcher_live_isolation`, one in `launcher_sandbox`). A manual `bwrap --symlink` call confirmed that a tool starts through such a link; `npm` itself was not tried inside a launched sandbox.

## Self-Check: PASSED

The created file exists, all six commits are on the branch, and the worktree is clean apart from this summary.
