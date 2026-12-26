---
quick_id: 261226-l5q
phase: quick-261226-l5q
plan: 01
status: complete
subsystem: launcher
tags: [push, git, shallow-clone, credential-scan]
requires: []
provides:
  - "launcher::push::remote: what the push destination has, by commit id, and the fetches from it"
  - "scan_commits with the remote's commits given by id, and the scan of added names"
affects: [launcher, oneoff push, docs]
tech-stack:
  added: []
  patterns: ["the remote's answer in this push narrows the scan, a stored ref does not", "a download that fails means more scanning, not a refusal"]
key-files:
  created: [src/launcher/push/remote.rs]
  modified: [src/launcher/push.rs, src/launcher/push/history.rs, tests/launcher_push.rs, docs/DRIVER-SANDBOX.md]
decisions:
  - "The mirror takes the shallow roots over from the checkout; the history a shallow clone leaves out is never downloaded for it"
  - "A finding in the added commits also triggers the fetch of the remaining branches when the history before the run is known to be there"
  - "A merge counts only with the names none of its parents has"
completed: 2026-12-26
actuals:
  tasks: 3
  commits: 6
plan_head_before: 378867ab573c65bc5cc545bf342d392a0ad552f0
plan_head_after: ffc8388fc92f692785a3f6c4ad5cb0a9d23f9593
---

# Quick 261226-l5q: The push asks the remote first, takes shallow clones and scans file names Summary

The push step asks the remote for its branches and tags, fetches only what the scan needs and keeps
what arrives; a shallow clone can be pushed, `already pushed` is checked with the remote, and the
names of added files are scanned like contents.

## Commits

| Finding | Commit | What holds now |
|---------|--------|----------------|
| F5 | 7e8c1609 | a shallow clone is pushed or told why not; `already pushed` only when the run's branch on the remote has the commit |
| F6 | 68310b41, ffc8388f (clippy, tests only, with F8) | the remote is asked first, only what the scan needs is fetched, and a fetch that is cut off neither stops the push nor loses what arrived |
| F9, guard 1 | 1d8cb8d5 | a test fails when anything but the remote's present answer narrows the scan |
| F8 | 7866e3f8 | the path of every added file is matched with the rules for contents, and reports replace a credential in a path |
| F9, guard 2 | 82e7a86d | a test fails when a git that fails is read as "the branch does not exist" |

No finding was judged wrong.

## Seen failing on 378867ab

| Test | Message |
|------|---------|
| `a_shallow_clone_is_pushed_to_the_remote_it_was_cloned_from` | `push: failed: the fetched tip of work is not a commit`, remote branch `None` |
| `a_shallow_clone_is_pushed_to_an_empty_remote_that_takes_shallow_history` | the same |
| `a_shallow_clone_the_remote_does_not_take_is_named_with_the_way_out` | `"without its whole history" is missing` |
| `a_branch_deleted_on_the_remote_is_sent_again` | `already pushed: the tip is unchanged since the last push`, remote branch `None` |
| `a_tip_with_a_shallow_merge_is_sent_and_not_taken_for_the_last_one` (unit) | `not pushed: AlreadyPushed` |
| `a_branch_nobody_needs_is_not_downloaded` | `nothing of the branch was fetched`, but the object was there |
| `a_branch_that_does_not_arrive_does_not_stop_the_push` | `the remote could not be asked what it already has (nothing was pushed): fetch its branches and tags` |
| `a_credential_in_a_file_name_is_refused_and_not_repeated` | `nothing reached the remote`, but the run's branch was there |

These passed on 378867ab as intended, and still do: a run branch with commits on top is already
pushed, a tip at the start commit needs no remote, a missing branch is named, a long history to an
empty remote and to one that has it, merged history of the remote, and the emptied remote.

## Mutation record

| Guard | Mutation | Test | Message |
|-------|----------|------|---------|
| F9 (1), old code | `--prune` taken out of the remote fetch | `what_a_remote_had_before_it_was_emptied_does_not_narrow_the_scan` | `nothing reached the remote`: left `refs/heads/gsd-auto/p28/r29` |
| F9 (1), new code | the refs stored below `refs/gsdmm-remote/` narrow the scan as well | the same, and `what_another_remote_had_does_not_narrow_the_scan` | the same; `left: Some(0) right: Some(1)` |
| F9 (2) | `listed.success` taken out of `branch_is_absent` | `a_branch_is_absent_only_when_git_says_so` | `a git that fails has not said that the branch is absent` |
| F6 | a finding no longer triggers the fetch of the rest when the history before the run is known | `merged_history_of_the_remote_does_not_stop_the_push` | the run's branch is missing on the remote |
| F8 | without `--no-renames`; `-m` in place of `-c`; tip report without the replacement in paths | `a_credential_in_an_added_name_is_found_where_no_content_is_new`, `a_merge_counts_only_with_the_names_it_adds_itself`, `a_report_shows_paths_without_the_credentials_in_them` | each failed on its expected label or line |

All mutations were taken back.

## Ordinary names that are refused (to be decided)

Names use the rules for contents without an exception. In the added names of the public
repositories at hand (49,963) none matched. These made-up but ordinary names do match, checked
against the real rules, and such a name has to leave the branch's history before it can be pushed:

- `sk-` at the start of a word and 16 or more letters, digits, `-` or `_` after it (rule `sk`):
  `sk-learn-tutorial-notebook.ipynb`, `icons/sk-toggleable-content-large.svg`,
  `locales/sk-SK-messages-application.json`
- `<word>_key`, `<word>_token`, `<word>_password` and the like followed by `=` or `:` (rule `env`):
  `data/partition_key=2024/part-0.parquet`, `data/primary_key=1/x.csv`,
  `data/access_token=expired/part-0.parquet`, `docs/reset_password=x.md`, `notes/API_KEY: how to.md`
- `bearer`, a space and 8 or more characters (rule `bearer`): `docs/Bearer authentication.md`
- `authorization`, `:` or `=` and 4 or more characters (rule `authz`): `http/Authorization: Basic.md`

Not refused: `id_rsa`, `token.rs`, `api_key.rs`, `bearer-authentication.md`, `docs/password=reset.md`,
`sk-button.svg`, `task-list-with-a-long-name.md`. A name the remote already has at that place in the
history is no finding.

## Inferred decisions (all reversible)

- F5: the shallow roots come from the checkout (`--update-shallow`). Fetching the remote's history
  first would download what the shallow clone left out.
- F5: a run branch that was deleted on the remote is sent again. With commits on top it is still
  `already pushed`.
- F5: `already pushed` needs a remote that answers. `nothing to push` does not.
- F6: a download that fails or takes too long never refuses the push. All downloads of one push
  share 300 s. A call gets half of what is left, or all of it when only one ref is missing.
- F6: the refs below `refs/gsdmm-remote/` only keep objects for the next push, so nothing is
  deleted when the URL changes.
- F8: names are matched with the rules for contents, on the whole path.

## Deviations from Plan

1. **[Rule 1] A finding in the added commits also fetches the rest when the history before the run
   is known.** By the plan nothing more would be fetched then. A run that merges an older state of a
   branch the remote has would be refused over a commit the remote has, which 378867ab did not do.
   A clean scan still fetches nothing. Test: `merged_history_of_the_remote_does_not_stop_the_push`.
2. **[Rule 1] `git log -c` in place of `-m`** for the added names. With `-m` a merge lists
   everything that came in from the other parent, also names the remote has.
3. **[Rule 2] `fetch.unpackLimit=1`** for the fetches from the remote. A small fetch would
   otherwise store single objects, and one that is cut off could make a branch look complete.
4. **One test made stronger:** `what_another_remote_had_does_not_narrow_the_scan` now makes sure
   that the first push stored a ref. Without that it could no longer fail.

## User-visible changes

- A shallow clone can be pushed when the remote has the history it leaves out, or accepts shallow
  history. Otherwise the message names the shallow clone, `git fetch --unshallow <url>` and the
  next steps.
- `already pushed: the tip is unchanged since the last push, and the remote has it` replaces the
  shorter text. It needs a remote that answers. A deleted run branch is sent again.
- A push downloads less, often nothing. Large branches nobody fetched no longer stop it.
- A refusal over findings in commits says how many branches and tags could not be fetched.
- Names of added files and folders are part of the scan, shown as `<commit>:(file name) <path>:0`.
- A branch missing in the checkout is reported as `could not fetch branch <name> from the
  checkout: it does not exist there`.

Public API: none changed. The `pub(crate)` items the one-off runs use keep their signatures, fields
and variants.

## Not checked

- The full suite; the coordinator runs it.
- A remote over a real network, and hosts such as GitHub. All remotes were local. The wording a host
  uses for a refused shallow push is assumed to be git's own.
- A single branch that needs more than its share of the 300 s starts from zero with each push. The
  push goes on without it, and the scan reads more.
- Other platforms than Linux.

## Tests run on the last commit

- `--lib launcher::push`, `--test launcher_push`, `--test oneoff_e2e push`, `--test spawn_seam_guard`,
  `--test async_blocking_guard`: all pass. `--lib envelope::scan` passed on the commit of F8.
- `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`: clean.

## Self-Check: PASSED
