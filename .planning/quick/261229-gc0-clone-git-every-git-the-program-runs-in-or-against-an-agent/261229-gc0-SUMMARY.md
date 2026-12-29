---
phase: quick-261229-gc0
plan: 01
quick_id: 261229-gc0
subsystem: launcher
tags: [git, sandbox, push, one-off]
requires: []
provides:
  - "push::git_in_clone: git in an agent-written clone with the program's own settings"
  - "push::agent_clone::own_git_data"
  - "push::agent_clone::UPLOAD_PACK_WITHOUT_PROTOCOL"
affects: [261229-gc1, 261229-gc2, 261229-gc3]
key-files:
  created:
    - src/launcher/push/agent_clone.rs
  modified:
    - src/launcher/push.rs
    - src/state_reader/git_host_dir.rs
    - src/oneoff/removal.rs
    - src/oneoff/testing.rs
decisions:
  - "merge keeps one stop: changed files together with a repository at the place of a recorded submodule commit"
  - "checkout and switch always run with --quiet in a clone"
status: complete
---

# Quick 261229-gc0: git in and against agent-written repositories Summary

`git_in_clone` takes its settings from the program's own folder, enters no submodule or nested
repository and has no transport; both reads that a push makes of such a repository give the
other side no transport either. Marker tests prove it, each with a control in the same test.

## Commits

| Task | Commit | What |
|---|---|---|
| 1 | 57eb03e6 | settings from the program's folder, `own_git_data`, a call of its own for the removal proof |
| 2 | 6a687343 | no git inside submodules and nested repositories |
| 3 | 62336faa | the upload-pack option on `ls-remote` and `fetch` |

## What is proved

- In a clone: `status`, `merge` (clean, conflicting), `switch`, `checkout`, `log`, `diff`,
  `rev-list`, `rev-parse`, `for-each-ref`, `ls-files`, `update-ref`, `cat-file`, `merge-base`,
  `symbolic-ref`. Other subcommands are not proved and nothing in the program uses one there.
- Against a clone: `ls-remote` and `fetch` with the option, also with a missing object and
  `GIT_NO_LAZY_FETCH=0`.
- `core.pager` is planted without a control: git starts it only on a terminal, and the tests
  have none.

## The stops that stay

No command keeps a planted-file stop. These things about a clone still fail a call:

1. **Git data that is not the clone's own** (`own_git_data`), as the SPEC says.
2. **A list of submodules that cannot be read** (`.gitmodules` that git cannot parse, or a name
   that is not UTF-8), as the plan says.
3. **`merge` only, not in the plan:** changed tracked files (or a moved submodule commit)
   together with a repository at the place of a recorded submodule commit. `git merge` first
   runs `git stash create`, which does not know `diff.ignoreSubmodules` and starts a git in such
   a repository. No setting covers one that `.gitmodules` does not list. Both merges of the
   program run in a clone it has just made, which has neither, so this does not stop a landing
   or a resume.

A `config`, `info/*` or `shallow` file that is not a regular file or is over 1 MiB, and an
unknown repository extension, also fail a call: the folder cannot be made then. That is how
`HostGitDir` already works for projects.

## Deviations from the plan

1. **[Rule 1] The merge rule above.** The plan expected `merge` with a changed file to be safe
   with the settings alone. The marker test showed that it is not.
2. **[Rule 1] `checkout` and `switch` get `--quiet`.** Without it they list changed files after
   they have written the other commit's `.gitmodules`, whose names were not known before. All
   callers pass it already.
3. **[Rule 2] All listed submodule names get a setting**, not only those with an `ignore` key.
4. The worktree started at an older commit than the expected base; it was fast-forwarded to
   130b4bc1 before any change.

## Differences from the SPEC (planned, each to the safe side)

1. `diff.ignoreSubmodules=dirty` in place of `all`, plus one setting per submodule name.
2. The link check covers every entry directly in `.git` except `hooks`, and `reftable/**`.
3. `GIT_DIR` and `GIT_WORK_TREE` are set; automatic maintenance is off.
4. `src/oneoff/testing.rs`: its `try_git` uses `git_mirror_only`, which reads and writes a
   repository's own configuration.
5. The code is in `src/launcher/push/agent_clone.rs`.

## Red runs

- Task 1, old body of `git_in_clone`: all 6 new tests fail.
- Task 2, without the names: `no_git_starts_in_a_submodule_or_a_nested_repository` (at
  `status`), `a_list_of_submodules_counts_from_the_index_and_from_head_too` (at `status`) and
  `a_merge_does_not_look_into_a_repository_for_changed_files` (at `merge`) fail. A test stops at
  its first failure, so `diff` was not seen failing on its own; its control shows plain git
  running the filter. Without `--quiet` `a_list_of_submodules_that_arrives_with_a_commit_starts_nothing`
  fails, without the merge rule the merge test does.
- Task 3: no separate red run. The controls in the same tests show that both reads start the
  program without the option.

## Tests (raw output)

`launcher::push` 201 passed (14 of them in `agent_clone`),
`oneoff::` 450, `state_reader::git_` 49, `launcher_push` 70, `oneoff_e2e` 86,
`spawn_seam_guard` 13, `async_blocking_guard` 8, `ui_thread_blocking_guard` 3,
`oneoff_runtime_seam_guard` 2; none failed. Clippy with `-D warnings` and the format check are
clean. `oneoff::`, `launcher_push` and `oneoff_e2e` ran before the last edit, which changed only
a doc comment and how the test module is declared. No full suite in this item.

## For the later items

- **gc1:** `TipPush::may_complete_itself: false` now covers the lookup and the fetch. `push_tip`
  does not call `own_git_data`, because its source can be a linked worktree of the user's.
- **gc2:** before a `fetch` from a run clone or land clone call
  `push::agent_clone::own_git_data`, and pass `push::agent_clone::UPLOAD_PACK_WITHOUT_PROTOCOL`
  before the repository path: upload-pack follows a `.git` that points elsewhere.
- **gc2:** a fetch that runs *in* a clone (`git -C <work> fetch`, with `push::git`) uses that
  clone's configuration. It is safe only in a clone no session has written to.
- **gc2:** a run whose `.gitmodules` cannot be read stays unsettled with that reason.
- **gc3, residual:** `own_git_data` does not look at `objects/info/alternates`. A clone whose
  alternates name another repository can offer that one's objects to a fetch. No program runs;
  the planted-file check compares that file with the run's baseline.

## Self-Check: PASSED
