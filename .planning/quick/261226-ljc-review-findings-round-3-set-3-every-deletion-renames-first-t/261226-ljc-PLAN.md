---
quick_id: 261226-ljc
mode: quick-batch
phase: quick-261226-ljc
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/oneoff/removal.rs
  - src/oneoff/unshown.rs
  - src/oneoff/occupants.rs
  - src/oneoff/recycle.rs
  - src/oneoff/land.rs
  - src/oneoff/launch.rs
  - src/oneoff/store.rs
  - src/oneoff/mod.rs
  - src/oneoff/testing.rs
  - src/oneoff/removal_proof.rs
  - src/launcher/push/planted.rs
  - src/launcher/push/planted/plain.rs
  - tests/oneoff_e2e.rs
  - tests/oneoff_runtime_seam_guard.rs
  - docs/CONFIGURATION.md
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [F1, F4, F5, F6, F7, F8, F11, F12, F14] # item-local names, no ROADMAP linkage
must_haves:
  truths:
    - "A clone, a run folder and a run's branch are each renamed first, then proved, then deleted; what is written by the old path in between stays"
    - "When the proof fails, the name is given back and everything is where it was; after a kill the next holder of the land lock does that"
    - "Files in a submodule's directory, LFS objects the project's store lacks, files in .git that are not git's own plain data, tags the project lacks and a file named with a blank each keep the clone, with a reason that names them"
    - "Whether a tracked file is in the project is decided by its bytes, not by its time and size"
    - "A clone in which a process still works stays, and so does one where that cannot be known; `discard` refuses then, changes nothing and says which process is in the way"
    - "An untracked cache directory that ignores itself and has a valid CACHEDIR.TAG does not keep a clone; `.planning/` below it does"
    - "A git that fails or warns at any call of the proof keeps the clone"
    - "After any sequence without `discard`, every byte the agent or the owner wrote is in the project or in a kept and listed clone"
  artifacts:
    - path: src/oneoff/removal.rs
      provides: "the one order for every deletion, the names on the way and giving a name back"
      contains: "work.aside"
    - path: src/oneoff/unshown.rs
      provides: "the proof for what git does not show: submodule directories, files in .git, LFS objects, contents of tracked files"
    - path: src/oneoff/occupants.rs
      provides: "whether a process of the run is alive: its scopes, and the processes that work in the clone"
    - path: src/launcher/push/planted/plain.rs
      provides: "the one list of git's own plain data, shared with the planted-file check"
    - path: src/oneoff/removal_proof.rs
      provides: "kills at every step and random sequences with submodule files, LFS, files in .git, tags, a failing git and a write between the steps"
    - path: docs/CONFIGURATION.md
      provides: "the corrected description of discard, recovery and what is never deleted unasked"
      contains: "work.aside"
  key_links:
    - from: src/oneoff/recycle.rs
      to: src/oneoff/removal.rs
      via: "slim_locked reads the SUMMARY from the set-aside clone and writes run.json between judge and Cleared::remove"
      pattern: "Cleared"
    - from: src/oneoff/land.rs
      to: src/oneoff/removal.rs
      via: "whoever takes the land lock first gives a set-aside clone its name back"
      pattern: "take_lock_with"
    - from: src/oneoff/unshown.rs
      to: src/launcher/push/planted/plain.rs
      via: "one call site asks the shared judge about every entry of a git directory"
      pattern: "plain::"
    - from: src/oneoff/removal.rs
      to: src/oneoff/occupants.rs
      via: "judge asks before the rename and again after it"
      pattern: "occupants::"
---

<objective>
Fix findings F1, F4, F5, F6, F7, F8, F11 and F12 and add the tests of F14 of review findings (round 3), set 3, on the deletion of a run's work.

Purpose: nothing a run or its owner wrote is lost, whatever git shows of it and whenever it was written.
Output: one order for every deletion (rename, prove, delete), a proof that counts what git does not show, a look at the processes in a clone, and the kill and sequence proofs extended by all of it.

| Name | Severity | What has to hold | Task |
|------|----------|------------------|------|
| F14 | Nit | each of three guards of the proof has a test that fails without it | 1 |
| F7 | Minor | what is written between the proof and the deletion stays | 1 |
| F1 | Major | files in the directory of a submodule keep the clone, also when it is not initialized | 2 |
| F4 | Major | an LFS object the project's store lacks keeps the clone, whatever the file's time and size say | 2 |
| F5 | Minor | files in `.git` that are not git's own plain data keep the clone | 2 |
| F6 | Minor | a tag the project lacks keeps the clone, a lightweight one too | 2 |
| F11 | Nit | every file name counts, also a blank one | 2 |
| F8 | Minor | the clone of a crashed run stays while a process works in it | 3 |
| F12 | Nit | `discard` refuses while the run's scope is active or cannot be asked | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/oneoff/removal.rs
@src/oneoff/removal_proof.rs
@src/oneoff/testing.rs

Read src/oneoff/recycle.rs up to `mod tests` in full, src/oneoff/land.rs by function (`take_lock_with`, `try_land_lock`, `ref_commit`, `branches_in_use`, `run_source`, `delete_tracked_branch_after_landing`, `clear_tracking_after_landing`, `discard`, `discard_branch`, `branch_left_behind`, `refuse_a_starting_run` and their tests), src/oneoff/store.rs at `verified_summary`, `clones_in`, `kept_clones`, `folder_without_a_record`, src/oneoff/launch.rs at `scope_unit` and at its call of `judge`, src/launcher/push.rs at `git_in`, `git_in_clone` and `GitRun`, src/launcher/process.rs at `run_bounded`, and src/session_detector.rs at `parse_stat_starttime`.

<rename_first_works>
Tried with git 2.53.0 in scratch repositories before this plan was written. The order works for every kind of clone; no case needs another one.
1. Linked worktrees store absolute paths. In the renamed clone `git -C <worktree>` fails, but with `--git-dir=<clone>/.git/worktrees/<n> --work-tree=<worktree>` status, `ls-files` and HEAD answer correctly, also for a worktree in a worktree: `commondir` is relative. Nothing in the clone has to be written.
2. The main tree's `ls-files --others` then lists the files inside a linked worktree one by one instead of the worktree as a folder. They are proved by the worktree's own queries, so names below the path of an own worktree are left out there, by path.
3. `for-each-ref` and `rev-list --all --reflog` in the renamed clone still find commits that only a worktree's HEAD or a reflog names.
4. Submodule files and alternates: git writes relative paths for the first, and an absolute path outside the clone does not move. A submodule with a repository of its own is refused from files alone, before git runs.
5. `rename` back onto a name that was taken again fails when that folder holds something and succeeds when it is empty.
6. `git branch -m x x.aside` and back keeps the reflog and the branch's configuration. It refuses while the branch is held by a rebase or bisect and when the other name exists. Its exit status can say failure although the ref was renamed (a locked config file), so the refs decide, not the status.
7. On Linux `/proc/<pid>/cwd` and `/proc/<pid>/fd/*` show the current path of the folder after a rename, for processes in a bwrap sandbox too.
8. `systemctl --user is-active` answers "inactive" for a unit that never existed.
9. `git checkout-index --all --prefix=<folder>/` writes what git itself writes on a checkout (line endings by attribute, links, names that are not UTF-8) and leaves the index alone. Compared byte by byte, the files `status` calls clean differ exactly where the file has bytes the project's git would not give back.
10. `ls-files -t --others -z` puts `? ` in front of every name, so a name that is only blanks survives the trimming of the output, without a change to src/launcher/push.rs.
11. A ref file with the zero id makes `for-each-ref` succeed with a warning on stderr.
</rename_first_works>

<names>
| On disk | Means |
|---------|-------|
| `work` | the clone |
| `work.aside` | set aside, not proved. It always gets its name back |
| `work.removing` | cleared, by proof or by the owner's word. Deleted without a second look, also when an older version left it |
| `<id>`, `<id>.aside`, `<id>.removing` | the same for a run folder |
| `gsd-oneoff/<id>`, `gsd-oneoff/<id>.aside` | the same for the run's branch; the deletion is `update-ref -d` with the expected head |
</names>

<the_order>
`judge` does, under the run's land lock and for both authorities:
1. Ask whether a process of the run is alive (Task 3). Alive or not known: the reason, nothing touched.
2. Rename to the aside name.
3. Ask again, now by the new path: a process that came in between shows it.
4. With `Authority::Proof`: prove the renamed folder.
5. `Cleared` holds the aside path. `Cleared::remove` renames it to the removing name and deletes it. A `Cleared` that is dropped without `remove` gives the name back, and so does every failure in 2 to 4. It does not while the thread unwinds, so a simulated kill leaves what a real one leaves.

Giving a name back never replaces anything: an empty folder in the way goes, anything else stays, and both paths are named in the reason.
After a kill: whoever takes the land lock (`take_lock_with`, `try_land_lock`) first gives `work.aside` in the run folder and in `land/<n>` its name back. `finish_run_removals` does the same for `<id>.aside` under that folder's lock, and `discard` gets there through its branch for a run that is not found. The run's branch is given back by the lookups that hold the land lock; without the lock a lookup answers for either name.
</the_order>

<paths_after_the_rename>
A path in `.git/worktrees/<n>/gitdir` or in a worktree's `.git` file that starts with the clone's old path, as it was given or canonical, is read as the same path below the new one. A worktree counts as the clone's own only when both sides name each other and its `commondir` leads to the clone's `.git`. One outside the clone keeps it, as now; one that is gone is handled as now.
Every git call names its git directory and work tree, so git never searches for a repository above the folder, and `.git` has to be a real directory.
The planted-file check runs on the renamed folder. Of its findings only `WorktreePointer` at the `.git` file or the `gitdir` of a worktree verified like this is left out. That is done in src/oneoff; planted.rs stays as it is.
</paths_after_the_rename>

<shared_list>
There is one list of git's own plain data in the code: `src/launcher/push/planted/plain.rs`. Item 261226-l5p writes it for the planted-file check: the first table of `<plain_data_list>` in its plan, `.planning/quick/261226-l5p-*/261226-l5p-PLAN.md` (read it in the main checkout when your worktree does not have it), with one judge: git directory, its kind (repository or worktree) and the path inside it in, plain or not out, from type, place and content.
- plain.rs is already in your base: use its judge through one small function in unshown.rs and do not touch src/launcher/push.
- It is not there: create it at that place with that first table and a judge of that shape (`pub(crate) enum Kind { Repository, Worktree }`, `pub(crate) fn is_plain(git_dir: &Path, kind: Kind, inside: &Path) -> bool`), with a table test that takes every row once as it should be, once as a link and once with content that is not sound. Declare it in planted.rs as `pub(crate) mod plain;`. That line is the only change there.
- Whichever item is merged second takes over the first one's list. If both made the file, the one of 261226-l5p stays, because the planted-file check is built on it, and only the function in unshown.rs is adapted. Say in the SUMMARY which case it was and where the call site is.
</shared_list>

<what_counts_here>
The planted-file check asks whether content can steer git. A deletion asks whether content would be lost. So for the same entry the answer can differ:
- Not on the list: every file, link or other entry counts, in unknown folders too. A folder without anything in it holds nothing.
- The entries the planted-file check compares with the launch itself (`config`, `config.worktree`, `commondir`, `gitdir`, `objects/info/alternates`, `info/attributes`, hooks) are left to that check, for the places it records. Look up which those are; at any other place such a file counts.
- On the list and written by git for itself (messages, notes on its progress, caches): plain, whatever the text is. [inferred]
- On the list, but possibly the only copy of something, so it keeps the clone: a lock file (`*.lock`, `next-index-*`), which means an unfinished git; every file below `lost-found`; an `ADD_EDIT.patch` or `addp-hunk-edit.diff` that is not empty.
- `lfs/objects/**`: each file has to be in `lfs/objects` of the project's common git directory at the same place with the same bytes.
- An entry that cannot be looked at keeps the clone.
</what_counts_here>

<contents_of_tracked_files>
For the clone's tree and each linked worktree, after `status` found no change:
- `checkout-index --all` writes the committed tree into a private folder beside the clone (a `.tmp*` name, which the scan tidies), within the read budget.
- Each tracked file and link is compared with it: type, then bytes, or the target of a link. Gitlinks are the submodule check's.
- A difference passes in two cases only [inferred]: the file has exactly the bytes of the committed blob, or the blob is an LFS pointer and the project's store has the object with that id and exactly the file's bytes.
- Anything else keeps the clone: "N tracked file(s) in the clone differ from what is committed". Not loosened for LFS or line endings: a file git calls clean although its bytes are nowhere in the project counts.
</contents_of_tracked_files>

<processes>
Which processes: `occupants.rs` gets `ScopeState`, `probe_scope` and `scope_state_from` from recycle.rs, unchanged in meaning, and one new question: who works in these clones.
- Scopes: the one in the record. For a folder without a readable record the one rebuilt from the id: active keeps, no answer counts as "no scope known". For an attempt `land/<n>` whose planted-file baseline exists (a resolver session ran there) its unit `<run-id>-land<n>`. Active or no answer: keep.
- Linux: the links `cwd`, `exe` and `fd/*` of every process in `/proc`, compared by path components with the canonical path of the clone. A `/proc` that cannot be listed: not known.
- macOS: `lsof -n -P -w -F pcfn -u <uid>` through `run_bounded`, read as text. A failure, a timeout or an answer cut short: not known.
- On both, this process holds the clone's folder open during the look and has to find itself in the answer; otherwise the look proves nothing and the answer is "not known". It never counts itself as somebody in the way.
- Somebody who only reads for a moment is not in the way: a process counts when it is still there, with the same start time, after a wait of at most two seconds that ends as soon as it is gone.
- [inferred] The processes of a run are those of this user. One that cannot be read is outside a run whose scopes are gone. For a run without a scope it counts as not known when it started after the run did and the run started after the last boot (`/proc/uptime`, `parse_stat_starttime`; the run id carries the start in UTC).
- The reason names the process: `sleep (pid 4711) works in the run's clone`, or `cannot tell whether <name> (pid <n>) works in the run's clone`. Names go through `clean_text`.
- It only looks. No process is signaled, by this code or by its tests, except a child a test started itself.
Choose the platform with `cfg!(target_os = "linux")` in an ordinary `if`, so that both readers compile and are linted everywhere.
</processes>

<settled_questions>
"[inferred]", here and above, marks what this plan decided because the order leaves it open. Repeat these in the SUMMARY.
- Every deletion means all three subjects of `judge`, the branch too.
- `slim_locked`: checks, then `judge`, then what is read or written on the way (spend, SUMMARY from the set-aside clone, `pruned` in run.json), then `remove`. If one of these fails, the name is given back.
- A `work` that was made again by path meanwhile stays, is listed and has a reason in run.json. It goes only when there is no file in it. `slim_keeps`, `has_leftovers` and `remove_litter` know all three names of a clone, so none of them is swept as litter; `clones_in` lists `work.aside` when that is what is there.
- The proof reads files before it runs git: worktree pointers, unfinished operations, other repositories, `.git`, the planted-file check, submodule directories, then commits and tags, then changes and untracked files, then contents. Within that, the reasons of the existing `KEPT` rows decide the order: none of them changes.
- [inferred] A crashed run in whose clone somebody works is treated like one with an active scope: nothing is recovered or recorded, the scan names the process in a warning, a later scan takes it up. A landed run's clone is kept with the reason, as for any other reason.
- `discard`, under the land lock: live, starting, scopes and processes first ("nothing was discarded"), then the folder is set aside and looked at again, then the branch goes and its fate is written into the set-aside run.json, then the folder goes. So a refusal leaves both.
- Tags are compared by name and by object. The message keeps its form: `tags/NAME in the clone is not in the project`.
- [inferred] The `.gitignore` of a cache directory may have comments and empty lines beside the one pattern `*`, because common tools write a comment into it. `CACHEDIR.TAG` is a regular file that starts with `Signature: 8a477f597d28d172789f06886806bc55`. The directory itself is untracked and not a link.
- A warning beside an answer is an error for the calls in the project as well (`for-each-ref`, `cat-file`, `merge-base`, `check-ignore`, `worktree list`).
- Names from git are read lossily. A name with a replacement character in it cannot be looked up: that counts as not known, never as "not there".
- `lfs.storage` and other places of an LFS store are not searched; what is not in the default place keeps the clone.
- No dependency is added. sha2, rustix and tempfile are there.
</settled_questions>

<changed_expectations>
No test is dropped or loosened, and every existing `KEPT` row keeps its reason. These change, for these reasons; any other change needs its reason in the SUMMARY:
- `a_discard_that_is_killed_at_any_step_never_comes_back`: "not begun" now includes a folder that was only set aside. It has to be back under its name, whole, after the scan; one that got further has to be gone.
- `nothing_but_the_rule_deletes_in_the_one_off_code`: its words also cover the renaming of a branch, so the rule is stricter.
- Tests that expect the step names of a removal get the new steps added. "set the clone aside", "set the run folder aside" and "delete the run's branch" keep their names.
- `NEUTRAL_FILES` of the runtime seam guard gets the two new files.
</changed_expectations>

<sibling_items>
261226-ljd (settling and landing) runs after this item and builds on it. Do not start on its findings; it uses your hook for a failing git. 261226-l5p owns src/launcher/push/planted.rs and works at the same time: `<shared_list>` is the only exception. Do not edit src/launcher/push.rs, anything else in src/launcher/push/ or docs/DRIVER-SANDBOX.md.
</sibling_items>

<executor_constraints>
- Run unattended, only in your own worktree. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`. Never commit in the main checkout or on master.
- This repository is public and its history is proofread. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings (round 3), set 3". On security say what is fixed and what holds, never how something could be used, and name nothing that is still open. US spelling. A comment says what holds now and why, without history, task or finding numbers.
- The order is fixed. If renaming first turns out not to work somewhere, stop there, write no other order, and report the exact case.
- A failed, empty, truncated or timed-out read is an error or unknown, never none, zero or clean.
- Every test for F1, F4, F5, F6, F7, F8, F11 and F12 is seen failing on 378867ab before its fix. Write them against what exists there (`verdict`, `merge`, `slim_run`, `recycle_project`, `discard`, the binary), so that they compile on the unchanged code. For F14 record the mutation, the test and its message. If a finding turns out wrong, say so with evidence instead of changing code.
- Targeted cargo runs use CARGO_BUILD_JOBS=3 and `-- --test-threads=4`, one at a time, after a look at `free -g` and `uptime`; under 10 GB free or with a load above 45 use `heavy`. Clippy always runs through `heavy`. Use `rtk bypass <cmd>` where a check depends on output, and check that a filter ran more than 0 tests. Use the CARGO_TARGET_DIR of the task prompt and your own `mktemp -d`. The coordinator runs the full suite.
- Tests use a temporary HOME, XDG folders and CLAUDE_CONFIG_DIR, throwaway repositories and local bare remotes. Never run ignored tests, start paid runs or a real agent, open .env, token or credential files, touch running herdr or tmux servers, or use pkill or killall by pattern. Wait for a condition with a deadline, never for a fixed time.
- `tests/spawn_seam_guard.rs`: no new file in src starts a process itself. Library tests that need a child in a clone use `run_bounded`, others go into tests/oneoff_e2e.rs.
- Never push, tag, release, bump a version, or open an issue or PR. Never stash, reset, overwrite or commit what is not yours. Do not edit STATE.md, ROADMAP.md or BATCH.json. Invoke no GSD command.
- Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), one per finding where separable, with "set 3 F<n>" in the body, each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_017Bewm6FeSkiFV14jQGJXXb
- If you run short of context, commit what compiles and passes, write the state into the SUMMARY with `status: partial`, and say so.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Rename, then prove, then delete, for a clone, a run folder and a branch (F14, F7)</name>
  <files>src/oneoff/removal.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/oneoff/store.rs, src/oneoff/launch.rs, src/oneoff/testing.rs, src/oneoff/removal_proof.rs</files>
  <behavior>
    First, on the unchanged code and in a commit of their own, the three tests of F14. Each passes, and fails with its guard switched off:
    - the run's branch is gone and its commit is only in a `main` that a rebase holds: the clone stays.
    - a ref file in the project makes `for-each-ref` succeed with a warning: the clone stays, "gave no clear answer". The same for one in the clone.
    - a linked worktree in the clone stands in an unfinished `rebase --autostash`: the clone stays, with the words for an unfinished rebase.
    Tracer, on `World` through `merge` and `recycle_project`:
    - a file written into the clone at the step "set the clone aside" keeps it, and the output names the file.
    - a file written by the old path at every later step, folders made anew where needed: it is there afterwards, in `work`, which is listed with a reason. The clone that was proved is gone or, where the proof failed, still there beside it, listed too.
    - a file handle opened before the operation and written to after the rename: the bytes keep the clone.
    Then:
    - a clone with linked worktrees (in an ignored folder, at a visible place, one in another) goes when all is in the project; with a commit, an edit, a staged or an untracked file in one of them it stays with the reasons of today.
    - when the proof fails, `work` is back, its inode is the same, git works in it and in its worktrees, and no other name is left.
    - when run.json cannot be written between the proof and the deletion, the clone is back.
    - `work.aside` after a kill: the next landing, scan and discard give it its name back first. With an empty `work` in the way too; with a `work` that holds something both stay, both are listed, and the reason names both paths.
    - `<id>.aside` after a kill gets its name back in the next scan and is a listed run again; a discard of that id works.
    - a branch: a failing proof gives it its name back with its reflog; a commit made on it meanwhile keeps it; a kill between the steps is put right by the next scan, and a landing, a discard and the retention find the branch under either name.
    - `work.removing` and `<id>.removing` left by a removal that was cut short are deleted without a second look, as now.
  </behavior>
  <action>
Write the F14 tests first and commit them, with the three mutations tried and noted.

Then put `<the_order>` into removal.rs. `judge` renames and returns a `Cleared` that holds the aside path; give it a way to read that path and a `Drop` that gives the name back. `prove_clone` and what it calls take the old path (as given and canonical) and the new one, and read worktree pointers as `<paths_after_the_rename>` says. Replace every `git -C <tree>` of the proof by calls that name git directory and work tree, through one function for the clone and one for the project; both count a line on stderr as an error. These two are the only places where the proof runs git. Beside `stops`, add a hook for tests that is asked before each of these calls and before `ref_commit` and `branches_in_use`, and can make the call fail; it is not a step, so the numbers of the steps stay comparable.

Write the function that gives a name back once, for a clone holder and for a run folder, and call it from `take_lock_with`, `try_land_lock` and `finish_run_removals`. Bring `slim_locked`, `remove_clone_in`, `keep_summary`, `slim_keeps`, `has_leftovers`, `remove_orphan`, `recover_dead`, `age_out`, `discard` and the cleanup after a failed launch in line with it. `keep_summary` and `verified_summary` take the path of the clone. In `discard` the lock comes before `judge`, and the guard is declared so that the name is given back before the lock is released.

For the branch: `judge` checks that nobody uses it, renames it with `git branch -m`, reads both refs to learn what happened, and then proves on the renamed ref that it is at the expected head, that the target holds the head, and that nobody uses it under either name. Replace the lookups of the run's branch by one function that knows both names and gives the first one back when the caller holds the land lock. Both names at once is an error that names both.

Steps: keep the names listed in `<changed_expectations>`, add one before the rename to the removing name, one before a name is given back, and "set the run's branch aside". Extend `KEPT`-style tests by the new cases, and let `wrong()` in removal_proof.rs look in the folders under each of their names. Rewrite the module comment and the comment of `prove_clone` for the order that holds now.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --lib oneoff -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --test oneoff_e2e -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --test spawn_seam_guard --test oneoff_runtime_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard -- --test-threads=4</automated>
    <automated>rtk bypass grep -c 'work\.aside' src/oneoff/removal.rs  # [HEAD=0 EXPECT>=1]</automated>
  </verify>
  <done>All three subjects are renamed before they are proved and get their name back when they stay, a write at any step survives, a kill at any step loses nothing, and the three guards of F14 each have a test that was seen failing without them.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The proof counts what git does not show (F5, F1, F4, F6, F11, and the limit for caches)</name>
  <files>src/oneoff/unshown.rs, src/oneoff/removal.rs, src/oneoff/mod.rs, src/launcher/push/planted.rs, src/launcher/push/planted/plain.rs, tests/oneoff_runtime_seam_guard.rs</files>
  <behavior>
    Each case is a row of `KEPT` with its reason, and each finding also has one test through `merge`, which keeps the clone and says why:
    - F5: `.git/sdd/progress.md` and a file in a linked worktree's git directory: "file(s) in .git" with the names. A link, a file under a name git uses for a folder, an unreadable folder, a file in `lost-found`, a leftover `index.lock` and a patch in `ADD_EDIT.patch` too. An unknown folder with nothing in it does not keep the clone.
    - F5, the other way: after commit, amend, merge, rebase, cherry-pick, stash, notes, gc, repack, a finished bisect and worktree add and remove, all in the project, the clone goes.
    - F1: a file in the directory of a submodule that was never initialized, one below `.planning/` there, and files where a nested repository was committed as a gitlink and its `.git` removed: "file(s) in the submodule" with its path. The same in a linked worktree. An empty directory does not keep the clone.
    - F4, with a stand-in filter that does what LFS's does and file times that let `status` say clean: an object the project's store lacks keeps the clone, "LFS object(s) are not in the project"; with the object in the store at its place and the same bytes it goes; with other bytes there it stays. Landings into a branch that is checked out and into one that is not.
    - contents: a tracked file whose bytes git calls clean but would not write itself keeps the clone; files with the bytes git writes by attribute, files equal to their blob, links, and names that are not UTF-8 do not. An export that fails or runs out of time keeps it.
    - F6: a lightweight and an annotated tag on a landed commit, a tag of the same name at another object: "tags/NAME in the clone is not in the project". A tag the project has does not.
    - F11: untracked files named " ", " x" and "x ", one with a line break, in the clone and in a worktree, count and are named.
    - caches: an untracked folder with `.gitignore` of `*` and a valid `CACHEDIR.TAG` does not keep the clone, also with a comment in the first and at any depth. It does with another pattern in it, without the tag file, with a wrong signature, when either is a link, and with a file under `.planning/` in it.
  </behavior>
  <action>
Create unshown.rs for the three proofs that git's listings do not give: `.git` and LFS objects, submodule directories, contents of tracked files. It takes the clone, its verified worktrees and the project, and returns the reason or nothing, in the form of `refuse_files`. It deletes nothing but its own private export folder, through a function of removal.rs. Register the module in mod.rs and in `NEUTRAL_FILES`.

Settle the shared list as `<shared_list>` says, in a commit of its own. Then F5 with `<what_counts_here>`: an iterative walk of `.git` that follows no link, asks the list about each entry with the right kind of git directory, and collects what counts. Folders of worktrees that are gone from disk are walked as well. A walk of a large object store reads no contents, only names and types.

F1: list the gitlinks of each tree with `ls-files -s -z`, mode 160000, and refuse when the folder holds anything that is not a folder. This comes after the refusal of other repositories, which stays as it is.

F4: compare `lfs/objects` with the store in the project's common git directory (`rev-parse --git-common-dir`), and add the comparison of `<contents_of_tracked_files>` as the last step for each tree. Read files in blocks, not whole.

F6: for refs/tags ask the project for the ref by its full name and compare the object ids, in bounded calls. Remote-tracking refs stay as they are.

F11: ask for untracked files with `-t` and take off the two characters of the prefix, and read `status` in a format whose lines never begin or end with a name that trimming can shorten. Go through every other listing the proof reads and make sure that a blank first or last name survives; say in a comment why the prefix is there.

The limit for caches goes into `nothing_uncommitted` and `refuse_private_ignores` through one function that judges a folder once. Files below such a folder are taken off both lists; the query for `.planning` is asked before and stays whole.

One commit per finding, one for the caches.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --lib oneoff -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --lib launcher::push::planted -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --test oneoff_e2e --test oneoff_runtime_seam_guard --test spawn_seam_guard -- --test-threads=4</automated>
    <automated>rtk bypass grep -cE '^(pub\(crate\) )?mod plain;' src/launcher/push/planted.rs  # [HEAD=0 EXPECT==1]</automated>
  </verify>
  <done>Every new row keeps the clone and names what it found, ordinary git work and caches do not, and there is one list of git's plain data in the code with one call site in src/oneoff.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: No deletion under a process, and the proofs by kill and by chance (F8, F12)</name>
  <files>src/oneoff/occupants.rs, src/oneoff/removal.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/oneoff/launch.rs, src/oneoff/mod.rs, src/oneoff/testing.rs, src/oneoff/removal_proof.rs, tests/oneoff_e2e.rs, tests/oneoff_runtime_seam_guard.rs, docs/CONFIGURATION.md, docs/ARCHITECTURE.md</files>
  <behavior>
    F8:
    - a child of the test works in the clone of a dead run without a scope: the scan leaves record, branch and clone as they are and names the child. After it ended, the next scan recovers the run. The same with only a file of the clone open.
    - the same child in the clone of a landed run and in the clone of an attempt: the clone stays with the reason in run.json, and goes with the scan after the child ended.
    - a process that comes in between the first look and the rename is seen by the second, and the name is given back.
    F12, through the binary with the systemctl stand-in:
    - `discard` of a crashed run whose scope is active, and of one whose scope cannot be asked: it fails, says why, and folder, branch and record are unchanged. When the scope is inactive it works.
    - `discard` with a child of the test in the clone names it, changes nothing, and works after the child ended.
    `occupants.rs`:
    - the reader of `/proc` on a folder of the test's making: a process in the clone, one in a folder whose name only begins like the clone's, one that cannot be read, started before and after the run and before the last boot, one that is gone in the middle of the look, no `/proc` at all.
    - the reader of `lsof` output on recorded text: a process with its folder in the clone, one with an open file, names with blanks, text that ends in the middle, an answer without this process.
    - the real look on this machine finds a child of the test and not the test itself.
    Proofs:
    - every row of `ROWS` and every random step also with a child-like answer "somebody works there": nothing is deleted.
    - random sequences also have: files in a submodule's directory, LFS objects through the stand-in filter with old file times, files in `.git`, tags, a git that fails at a random call, and a write by path between two random steps. After each step the property holds, and a clone that stays is listed.
  </behavior>
  <action>
Create occupants.rs as `<processes>` says, move the scope questions there and register it in mod.rs and `NEUTRAL_FILES`. `is_dead` and the meaning of `ScopeState` stay. Give the subjects of `judge` what the question needs: the project, the run id and the record, when there is one. Put the two looks into `judge` at their places in `<the_order>`.

In `World` the answer to "who works in the clone" is set per thread and is "nobody" by default, so that the many short tests neither read all processes of the machine nor depend on them. The tests named above take the real look.

F8: `tend_run` and `recover_dead` ask before they touch anything, and the scan reports what it left alone. F12: `discard` as in `<settled_questions>`, with a message that says "nothing was discarded" and which scope or process is in the way, and what to do.

Extend removal_proof.rs. The model project gets a gitlink without a repository and an LFS stand-in: a filter set only for the test's own git calls, never in the clone's configuration. Name each new kind of work so that a failure says what was lost. The writer writes to the clone's path from the step hook, making folders as needed, and what it wrote counts as work. The failing git uses the hook of Task 1. `wrong()` also demands that a clone with work in it is among the listed ones. Run it once with `GSDMM_PROOF_RUNS=400` and note seeds and result; keep the default number of runs unless the time of the whole test grows by more than half, then say what you chose and why.

Check that the proofs can fail: switch off, one at a time, the submodule check, the LFS check, the walk of `.git`, the comparison of tags, the second look, giving the name back, and the refusal on a warning. Record for each which test noticed it, with its message.

Docs, in docs/CONFIGURATION.md: in "Dead runs" that somebody working in the clone leaves the run untouched; in "Landed runs from before" the names `work.aside` and `work.removing` and the order; in the text on `discard` what it asks first and that it names the process; in "What is never deleted unasked" the new conditions (files git does not show, tags, LFS objects, contents, processes) and the limit for caches. In docs/ARCHITECTURE.md the paragraph "Removal" and the two new files. Say what holds; add nothing about cases that are not covered.

Finish with the checks below. In the SUMMARY repeat the decisions of `<settled_questions>`, list per finding the commits and the tests seen failing with their messages, the mutations, every changed expectation with its reason, the user-visible changes, which case of `<shared_list>` it was, and what was not checked, among it a run on macOS. Name for 261226-ljd the hook for a failing git, the function that looks up the run's branch, and the order in `slim_locked` and `discard`.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --lib oneoff -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 GSDMM_PROOF_RUNS=400 cargo test --locked --lib oneoff::removal_proof -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --test oneoff_e2e -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 cargo test --locked --test spawn_seam_guard --test oneoff_runtime_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard -- --test-threads=4</automated>
    <automated>rtk bypass grep -c 'work\.aside' docs/CONFIGURATION.md  # [HEAD=0 EXPECT>=1]</automated>
    <automated>cargo fmt --check</automated>
    <automated>heavy cargo clippy --locked --all-targets -- -D warnings</automated>
    <automated>heavy cargo clippy --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings</automated>
    <automated>heavy cargo clippy --locked --all-targets --target aarch64-apple-darwin -- -D warnings</automated>
  </verify>
  <done>Nothing is deleted while a scope or process of the run is alive or cannot be asked about, `discard` says who is in the way, the kill and sequence proofs cover every kind of work of this item and were seen failing for each switched-off guard, and the docs describe what holds.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| clone to host git | git on the host reads a clone a run could write to |
| clone to the proof | the proof reads names, links and contents chosen in the clone |
| processes to the deletion | processes of the run or the owner can write while a deletion is under way |
| removal to the project | a removal renames and deletes a branch in the owner's repository |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261226-ljc-01 | T | `judge`, `Cleared::remove` | high | mitigate | renamed before it is proved, looked at again after the rename, deleted only under the removing name; tested with a write at every step (Tasks 1, 3) |
| T-261226-ljc-02 | R | work git does not show | high | mitigate | `.git`, submodule directories, LFS objects, tags and contents are compared, and the reason names what was found (Task 2) |
| T-261226-ljc-03 | E | git calls in the renamed clone | high | mitigate | pointers, unfinished operations, other repositories, `.git` and planted files are checked from files first; git runs through the hardened helper with a named git directory and work tree (Tasks 1, 2) |
| T-261226-ljc-04 | T | worktree pointers | high | mitigate | an old path is read as the new one only below the clone and only when both sides name each other; one outside keeps the clone (Task 1) |
| T-261226-ljc-05 | T | links in the clone | high | mitigate | never followed when walking, comparing or deleting; a link where a file or folder is expected counts (Tasks 1, 2) |
| T-261226-ljc-06 | T | giving a name back | high | mitigate | never replaces a folder that holds something; both stay and both are named (Task 1) |
| T-261226-ljc-07 | T | the run's branch in the project | high | mitigate | deleted only at the expected head, unused under either name, with its landing proved; its state is read from the refs (Task 1) |
| T-261226-ljc-08 | T | processes in a clone | high | mitigate | scopes and processes are asked twice, no answer keeps the clone, `discard` asks as well (Task 3) |
| T-261226-ljc-09 | D | other processes of the user | medium | mitigate | the look only reads; nothing is signaled (Task 3) |
| T-261226-ljc-10 | D | large or odd clones | medium | mitigate | budgets for every git call, bounded calls and an iterative walk; a look cut short keeps the clone (Tasks 1, 2) |
| T-261226-ljc-11 | S | names of files and processes in messages | low | mitigate | shown through `clean_text`, cut and counted (Tasks 2, 3) |
| T-261226-ljc-12 | D | clones kept by ordinary work | medium | mitigate | the shared list, the limit for caches, and tests with real git that such a clone goes (Task 2) |
| T-261226-ljc-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
- Every test of F1, F4, F5, F6, F7, F8, F11 and F12 was seen failing on 378867ab; the mutations of F14 and of Task 3 were each noticed by a named test.
- Every existing `KEPT` row has its reason unchanged, and the diff of the existing tests contains nothing beyond `<changed_expectations>`.
- `git diff 378867ab --stat` names only files of `files_modified`.
- There is one plain.rs in the code, and src/launcher/push.rs is untouched.
- fmt is clean, clippy is clean for Linux, Windows and macOS, and each named test file ran more than 0 tests.
</verification>

<success_criteria>
- Every deletion of a clone, a run folder or a run's branch renames first, then proves, then deletes, and gives the name back when it does not delete.
- After any sequence without `discard`, killed at any step, with git failing at any call and with writes in between, every byte the agent or the owner wrote is in the project or in a kept and listed clone.
- Nothing is deleted while a process of the run is alive or that cannot be known, and `discard` says which process is in the way.
- Clones that hold only what the project has, git's own data, build output and caches still go.
</success_criteria>

<output>
Create `.planning/quick/261226-ljc-review-findings-round-3-set-3-every-deletion-renames-first-t/261226-ljc-SUMMARY.md` in your worktree when done, with `status: complete` in its frontmatter. Do not commit it.
</output>
