---
quick_id: 261223-oaf
phase: quick-261223-oaf
plan: 01
subsystem: watcher, terminal, agents
tags: [watcher, sigterm, agents, worktrees, phase-identity, review-findings]
status: complete
completed: 2026-12-23
requirements-completed: [QUICK-261223-oaf]
key-files:
  modified:
    - src/watcher.rs
    - src/action.rs
    - src/app.rs
    - src/event.rs
    - src/main.rs
    - src/tui.rs
    - src/text.rs
    - src/registry.rs
    - src/agents/mod.rs
    - src/agents/fixers.rs
    - src/agents/unmerged.rs
    - src/agents/waves.rs
    - src/agents/workstream_scope.rs
    - src/agents/worktrees.rs
    - src/agents/worktree_phases.rs
    - src/agents/worktree_plans.rs
    - src/state_reader/phase_identity.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/normal.rs
    - tests/terminal_loss.rs
    - tests/agents_fixers.rs
    - tests/agents_unmerged.rs
    - docs/ARCHITECTURE.md
key-decisions:
  - "A directory the system refuses to watch is searched every 10 seconds and tried again, and the status line says so once"
  - "SIGTERM takes the path of Ctrl-C, so a second one ends the app at once"
  - "The fixer estimate shows no count when neither the phase nor a workstream name decides the scope"
  - "A bracket summary belongs to the milestone its phase directory names"
metrics:
  duration: "about 90 min, much of it waiting for build slots"
actuals:
  tokens: 29362
  tasks: 3
  commits: 15
plan_head_before: c5d53e6da81b4484dd97c839a8e339ec9eab2cc8
plan_head_after: 4948d0c19d5c3ff33797ef6cbcb0b2e1d891c3be
---

# Quick 261223-oaf: Review Findings in the Watcher, Terminal and Agent Scan Summary

**All 16 findings fixed: refused watch directories are polled and announced, SIGTERM quits in order, and the agent scan keeps nested, milestone-prefixed, archived and workstream phases apart, also for a project in a subdirectory of its repository.**

## Commits

| Commit | Findings | Subject |
|--------|----------|---------|
| `ca572b62` | F1 | fix(watcher): keep checking a project that cannot be watched |
| `630ca6b3` | F3 | fix(tui): quit in order on SIGTERM |
| `be9e90ae` | F9 | fix(agents): attribute plans of nested inserted phases |
| `175b4cf1` | F10 | fix(agents): tell the plans of a milestone-prefixed phase apart |
| `2587657e` | F4, F13 | fix(agents): count nested phases and BL findings in the fixer estimate |
| `c31578d1` | F16 | fix(agents): recognize a workstream named at the end of a sentence |
| `d999de6d` | F5 | fix(agents): read the review of the scope the fixers work in |
| `16b92fb2` | F6 | fix(agents): keep archived bracket phases apart from the active milestone |
| `83a0304e` | F7 | fix(agents): do not report archived quick tasks as unmerged |
| `52d1aad8` | F8 | fix(agents): scan the worktrees of a project in a subdirectory |
| `f3eb0aa5` | F15 | fix(ui): keep stalled agents yellow when a suffix follows |
| `e846492f` | F14 | docs(agents): describe the panic hook that is in use |
| `43c997e2` | F2, F11 | docs(text): name the present users of the invisible-character class |
| `63c102b5` | F12 | test(text): let the interpreter census read its own module |
| `4948d0c1` | - | docs(ui): use US spelling in the doc of the agent badge |

Skipped findings: none.

## Failures Seen Before the Fix

| Finding | Test | Failure |
|---------|------|---------|
| F1 | six new `watcher::` tests, `watch_failed_says_which_project_is_only_checked_now_and_then` | 21 passed, 7 failed: no `WatchFailed`, no further look at the directory |
| F3 | two new `terminal_loss` tests | 0 passed, 2 failed: `no "\x1b[?1049l" from the app`, the process was ended by the signal |
| F4 | `a_nested_inserted_phase_is_its_own_phase` | left `{}`, right `{"CR-01", "WR-02"}` |
| F13 | `blocker_findings_count...` | left `{"WR-02"}`, right `{"BL-1", "WR-02"}` |
| F5 | `a_phase_only_a_workstream_has_reads_that_workstreams_review` | left `(1, None, None)`, right `(1, Some(1), Some(7))` |
| F5 | `a_phase_in_two_scopes_needs_the_workstreams_name` | left `(1, Some(1), Some(48))`, right `(1, None, None)` |
| F5 | `a_fixer_branch_can_name_the_workstream` | left total 48, right 7 |
| F6 | `a_summary_of_an_older_milestone_does_not_hide_the_active_ones_work` | left `[]`, right plan 1 of `GSD.02-05` |
| F7 | `main_and_worktree_key_sets_read_names_only` | left has the extra `Quick("260901-aaa")` |
| F8 | `a_project_in_a_subdirectory_sees_its_own_worktree_work_only` | left phases 13 and 14 of the root project, right 21 and 22 |
| F9 | `every_tier_reads_a_nested_inserted_phase` | left `None`, right plan 1 of 15.2.1 |
| F10 | `a_milestone_prefixed_summary_does_not_stand_for_its_neighbor` | left `[]`, right plan 2 of 3-01 |
| F10 | `the_plans_of_a_milestone_prefixed_phase_have_a_state_each` | left `Queued`, right `Finished` |
| F10 | `a_milestone_prefixed_text_names_the_plan_of_its_whole_phase` and two tests in `detail.rs` | left `None`; first plan listed twice; no entry for the key |
| F16 | `a_workstream_named_at_the_end_of_a_sentence...` | assertion failed |
| F15 | `stalled_agents_are_yellow...` | left `Cyan`, right `Yellow` |
| F12 | the census test, given a wrong path on purpose | `this module's own source: NotFound` |

F2, F11 and F14 change docs only.

## Public Interface Changes (next release)

- `agents::fixers::estimate` takes two more parameters: the workstream names and the scopes' identities.
- `agents::worktrees::CoreScan` has the new field `project_rel` and the method `in_checkout`.
- `agents::waves::AgentView` has the new field `identity` and the method `plan_ref`.
- `Action` has the new variant `WatchFailed { project_path, error }`.

## Verification

Run on `63c102b5`. The one commit after it changes a word in a doc comment; only `cargo fmt --check` was repeated.

- Library tests, filtered to `watcher::`, `watch_failed`, `agents::`, `state_reader::phase_identity::`, `ui::screens::detail::`, `ui::screens::normal::`, `text::`, `registry::`: 956 passed, 0 failed.
- `terminal_loss`, `quit`, `ui_thread_blocking_guard`, `async_blocking_guard`, `spawn_seam_guard`, `agents_fixers`, `agents_waves`, `agents_workstreams`, `agents_unmerged`, `agents_worktree_plans`, `agents_scan`: all pass. One test that was already marked to run on demand only stays ignored.
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`: clean.
- Every commit from `be9e90ae` to `63c102b5` was compiled with `cargo check --all-targets` before it was made. `ca572b62` and `630ca6b3` were tested together, not one by one.
- The full suite was not run; it is the coordinator's.

## Deviations from Plan

- **Tests and fix share a commit.** The tests were run against the old behavior first (table above), then committed with their fix, so every commit is green.
- **[Rule 3] `waves_model_with` in `detail.rs`.** The manifest of the Phases tab needs the identity to join plans, so the model function takes it; the old signature stays for tests.
- **One extra commit**, `4948d0c1`: US spelling in a doc line this item had changed.

## Known Limits

- A changed file in a directory that cannot be watched shows up to 10 seconds late.
- A plan of a phase that exists in two scopes gets no fixer count unless the run names the workstream. The plan asked for this.

## Self-Check: PASSED

All 23 files of the plan's list are changed and no others; all 15 commits are on the branch; `git status` shows only this summary.
