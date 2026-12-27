---
quick_id: 261226-ljd
mode: quick-batch
phase: quick-261226-ljd
plan: 01
type: execute
wave: 2
depends_on: ["261226-ljc"]
files_modified:
  - src/oneoff/store.rs
  - src/oneoff/launch.rs
  - src/oneoff/recycle.rs
  - src/oneoff/land.rs
  - src/oneoff/resolve.rs
  - src/oneoff/removal.rs
  - src/oneoff/removal_proof.rs
  - src/oneoff/resume.rs
  - src/oneoff/testing.rs
  - src/launcher/process.rs
  - src/task_cli.rs
  - src/ui/screens/oneoff.rs
  - tests/oneoff_e2e.rs
  - docs/CONFIGURATION.md
autonomous: true
requirements: [F2, F3, F9, F10, F13] # item-local names, no ROADMAP linkage
estimate:
  tokens: 180000
  raw_tokens: 180000
  tasks: 3
  confidence: low
must_haves:
  truths:
    - "A git that fails or runs out of time while a run is settled leaves the run unsettled, with the reason in the record; the next scan settles it, and the run then lands"
    - "`the run made no commits` and `the work branch is gone` are said only after git answered exactly that"
    - "A crashed run's kept clone is judged again at every scan and goes as soon as nothing in it would be lost"
    - "A landing refuses every gsd-oneoff branch as its target, named with --into or recorded, and a run's branch is deleted only when another branch of the project, not a run's, holds its head"
    - "A target that is a symbolic ref is checked, landed in, recorded and reported as the branch it points to; the checkout is clean afterwards"
    - "Ctrl-C and the time limit do not cut off the fast-forward of the checkout"
    - "When the fast-forward is cut short anyway, the message and run.json say what is half done, and the commands it prints give the old checkout back, after which the run lands"
    - "An orphan folder without a run lock stays while the old per-project lock is held"
  artifacts:
    - path: src/oneoff/store.rs
      provides: "why a run is not settled, in run.json, and the wording for a commit count that is not known"
      contains: "unsettled"
    - path: src/oneoff/launch.rs
      provides: "settle_work reads all facts or none, and can run again"
      contains: "unsettled"
    - path: src/oneoff/land.rs
      provides: "the readers that tell no from no answer, the real target branch, and the message after a broken fast-forward"
      contains: "fn is_ancestor"
    - path: src/launcher/process.rs
      provides: "a host command that the terminal and a time limit do not end"
      contains: "fn run_undisturbed"
    - path: src/oneoff/removal_proof.rs
      provides: "random sequences with refused targets, aliases, a git without answers while a run is settled, and a fast-forward that is cut short"
    - path: docs/CONFIGURATION.md
      provides: "the corrected description of landing, settling again and recovery"
      contains: "unsettled"
  key_links:
    - from: src/oneoff/recycle.rs
      to: src/oneoff/launch.rs
      via: "the scan calls settle_work again for a finished run that is not settled and still has its clone"
      pattern: "settle_work"
    - from: src/oneoff/removal.rs
      to: src/oneoff/land.rs
      via: "judge asks real_branch and is_ancestor before a run's branch may go"
      pattern: "is_ancestor"
    - from: src/oneoff/land.rs
      to: src/launcher/process.rs
      via: "fast_forward_checkout starts the user's git merge with run_undisturbed"
      pattern: "run_undisturbed"
---

<objective>
Fix findings F2, F3, F9, F10 and F13 of review findings (round 3), set 4: settling a run, and landing it.

Purpose: a question git did not answer is never recorded as an answer, a landing goes into the branch it names and never costs a run its only branch, and an interrupted landing is finished or explained.
Output: the fixes in src/oneoff and one function in src/launcher/process.rs, each with a test that fails on 378867ab, the extended random-sequence test, and the corrected part of docs/CONFIGURATION.md.

| Name | Severity | What has to hold | Task |
|------|----------|------------------|------|
| F3 | Major | no answer from git leaves a run unsettled and is asked again; the same rule in every read a recovery, a landing, a push and a slimming rely on | 1, 2 |
| F2 | Major | no gsd-oneoff branch is a target; a branch goes only when another branch of the project holds its head | 2 |
| F9 | Minor | a symbolic ref counts as the branch it points to, in all checks | 2 |
| F13 | Nit | the old project lock is asked for an orphan folder without a run lock | 2 |
| F10 | Minor | the fast-forward runs to its end; a broken one says what is half done and how to undo or finish it | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/oneoff/launch.rs
@src/oneoff/recycle.rs
@src/oneoff/land.rs
@src/oneoff/resolve.rs
@src/oneoff/removal.rs
@src/oneoff/removal_proof.rs
@src/oneoff/testing.rs
@src/launcher/process.rs
@tests/spawn_seam_guard.rs

Item 261226-ljc comes first and changes removal.rs and recycle.rs: a folder is renamed, then proved, then deleted, the proof
covers more, and a running process of the run keeps its clone. Read its plan and summary in `.planning/quick/` when they are
there, otherwise its commits, before the first edit. Names and line positions below are those of 378867ab; follow the
intent where that item moved something, and keep its order for every deletion you touch.

What git answers (measured with git 2.53; the tests rely on it):

| Question | Yes | No | No answer |
|----------|-----|----|-----------|
| `for-each-ref --format=... <full ref>` | line for the ref | exit 0, nothing on stdout or stderr | other exit, or exit 0 with a warning (a broken ref file) |
| `rev-parse --verify --quiet <ref>^{commit}` | the id | exit 1, silent | the same exit 1, silent: not usable to tell the two apart |
| `merge-base --is-ancestor A B` | exit 0 | exit 1, silent | exit 128 with a message, also when A or B is not in the repository |
| `cat-file -e <full id>` | exit 0 | exit 1, silent | a message |
| `symbolic-ref -q refs/heads/<name>` | exit 0, the full name of the last target of a chain | exit 1, silent: an ordinary or missing branch | exit 128 with a message (a loop, a broken ref file) |
| `symbolic-ref -q HEAD` | the real branch, also when HEAD names an alias | exit 1, silent: detached | a message |

- `GitRun` has `success` and `last_error`; a call that did not start or ran out of time has a text in `last_error`. So
  "failed and `last_error` is empty" is a no, and "failed with a text" is no answer.
- `update-ref -d <ref> <old>` follows a symbolic ref and deletes the branch it points to; with `--no-deref` it deletes the
  named ref itself and still compares the old value.
- Hiding one loose object of the clone (rename the file, rename it back) makes `rev-list` and `diff` fail with a message
  while `for-each-ref` still answers. An empty file in place of the work branch's ref makes `for-each-ref` answer with a
  warning. Both are real failures without a stand-in git, and both can be taken back, so they show the second scan.
- A `git merge --ff-only` that is ended in the middle of the checkout leaves the branch at the old commit and, in the
  checkout, added files as untracked (or invisible, when a .gitignore covers them), changed files as modified and removed
  files as deleted. Ended after the index was written, all of it is staged. INT and TERM leave no lock file; KILL leaves
  `index.lock`, or `HEAD.lock` and `refs/heads/<branch>.lock`. Reads still work beside such a lock file, writes do not.
- From each of these states `git stash push --include-untracked` gives the old checkout back exactly, once the lock files
  are gone; only added files that a .gitignore covers remain and have to be deleted by name. Landing again then works. A
  second `git merge --ff-only` fails in most of these states. A hard reset leaves the added files or drops an edit the
  owner made meanwhile, and does not help when the cause is a filter that fails. The stash loses nothing.
- A git in its own process group does not get the terminal's Ctrl-C. A hook or filter in that group that reads the
  terminal would be stopped for good by TTIN or TTOU; with both ignored before git starts, the read fails at once and git
  goes on.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: A run that git gave no answer about stays unsettled and is settled by the next scan (F3)</name>
  <files>src/oneoff/store.rs, src/oneoff/launch.rs, src/oneoff/recycle.rs, src/oneoff/land.rs, src/oneoff/resume.rs, src/oneoff/testing.rs, src/task_cli.rs, src/ui/screens/oneoff.rs, docs/CONFIGURATION.md</files>
  <behavior>
    First the end-to-end path, seen failing on 378867ab: a run with one commit is recovered while the loose object of its base is hidden in the clone. The record does not say "no commits", merge refuses and names git's reason; the object comes back, a second scan runs, and the run has its head, a commit count of 1 and its tracked branch, and merge lands it. The same with the head's object hidden and with an empty ref file of the work branch (the record does not say "gone").
    Then:
    - the same failure at the ordinary end of a run (settle_work called directly) gives the same record
    - a work branch that really is missing is still recorded as gone, and a run without commits still as such, each after one scan
    - three scans in a row over the same unanswered question change run.json once and leave each warning in it once
    - an older record with a clone and head None, or with a head and commits None, is settled by one scan; a "gone" warning an earlier settling wrote is taken out when the branch is found
    - a run with a planted finding is looked at again by the scan, still with file reads only while the finding is there, and settled once it is not
    - a finished run with commits whose tracking failed gets its branch at the next scan; a refused tracking still does not block its landing
    - a crashed run whose clone was kept for an uncommitted file goes at a later scan once that file is gone, and stays while a successor that has not landed continues it
    - an unsettled run is not slimmed, not resumed, not pushed and not aged out, each with the reason; an unsettled successor still blocks its predecessor
    - commit counts that are not known are shown as "commits not counted", never as 0
  </behavior>
  <action>
Write the tests first and see them fail on the base commit: export 378867ab with git archive into a temporary folder of your own, put the new tests there, run them, and note test name and message for the summary. Tests that name something this task adds cannot compile there; the ones for the reported case use only what exists there (World, settle_work, recycle_project, merge, and the record's fields).

Record. Give RunRecord an optional text field `unsettled`: why git gave no answer when the run was settled, with a serde default and the same skip rule as its neighbors, so that older files read as None and older builds ignore it. Add one method that answers why a run's work is not known yet (the text of `unsettled`, or, for a record with a head and no commit count, that its commits were not counted), and one that gives the wording of the commit count for people. Both are used by the places below, so that no place outside store.rs decides it again.

Settling. In settle_work the planted-file gate stays first. After it, read all facts before the record is touched: the head, the count from the base, the changed files, and whether the clone's HEAD is the branch's tip. Read the head with the reader that ref_commit uses, given the function that runs git, so that the project and the clone (through push::git_in_clone, READ_BUDGET) share it. Only an empty and silent answer means the branch is gone. A count or a list of changed files that fails, does not parse or was cut off is no answer. For HEAD, a silent failure means another or no commit and gives the existing warning; a failure with a text is no answer. If one fact has no answer, set `unsettled` to the cleaned reason, leave head, commits, changed files and summary path as they were, and set the tracking note to "git gave no answer: <why>; the next `task list` asks again". If all are there, clear `unsettled` and write the facts. A record without a base (the launcher ended before the work began) keeps its present handling, with a note that says that no base is recorded instead of claiming that there were no commits; the judge alone decides about its clone. Before settle_work adds its own warnings it removes the ones it wrote earlier, so that a second settling leaves no stale and no doubled line. A failed tracking keeps its note and does not make the run unsettled.

Scan. In tend_run, after the stale run lock and before the landed checks: a finished, not pruned run without a landing whose clone is on disk is settled again when `unsettled` is set, when head or commits is None, or when it has commits and no tracked branch. Do it under the land lock taken without waiting (a held lock leaves the run to the next scan), read the record again under it, write it only when it changed, add one warning line when it is settled now or when the reason changed, then go on with the freshly read view. An unsettled run whose clone is not there any more loses the mark and gets a note that says so. A crashed run that still has its clone, is not pruned and has no successor goes on to the slim that recover_dead uses, with the same note and without asking for a landing; recover_dead and this step share that call. Extend leftover_slim_note or its caller for it, and correct the comments that say who is slimmed.

No clone. Give one helper for "is there a clone": absent only for NotFound, present for a directory, an error for everything else. Use it in recover_dead (an error settles nothing and leaves the run for the next scan, without recording a crash with "no clone"), in run_source and in age_out and slim_locked, where an error keeps.

Consumers. merge_locked and push_locked refuse a run whose work is not known yet, before their decision, with the reason and the command that asks again (`task list` with the project). slim_locked keeps its clone with the reason. resume_refusal says the reason instead of "no head" or "no commits". successor_blocks counts a finished run without a head as ended empty only when it is settled. already_landed_candidate, the to-land count and merge_decision must not read a missing count as 0; the public type MergeFacts stays as it is. Use the wording method at the two places in src/task_cli.rs and the one in src/ui/screens/oneoff.rs that print a count, and show the reason where they show the tracking note.

Docs. In docs/CONFIGURATION.md correct the paragraphs on tracked branches, dead runs and landed runs from before: what `unsettled` in run.json means, that a scan asks again, that a crashed run's kept clone is judged at every scan, and that a planted finding is looked at again by each scan while nothing is read from the clone. Correct "what is never deleted unasked" only where a sentence is no longer true.

Commit as `fix(oneoff): ...`, body "review findings (round 3), set 4 F3".
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e recycle_ -- --test-threads=4</automated>
    <automated>grep -c "unsettled" src/oneoff/store.rs # [HEAD=0 EXPECT>=1 @378867ab]</automated>
  </verify>
  <done>With a git that fails once at any of the reads, at the end of a run or during recovery, no record says "no commits" or "gone"; the next scan settles the run and it lands. Each named test passes, and the summary lists the ones seen failing on 378867ab with their messages.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: A landing knows its real target, keeps the run's only branch and does not guess (F2, F9, F13, F3)</name>
  <files>src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/removal.rs, src/oneoff/recycle.rs, src/oneoff/launch.rs, src/oneoff/removal_proof.rs, src/oneoff/testing.rs, docs/CONFIGURATION.md</files>
  <behavior>
    Seen failing on 378867ab:
    - F2: a crashed run that was slimmed, so that its work is only in its branch, is landed with --into its own branch, with --into another run's branch that contains the head, with --into an alias of its own branch, and with a recorded target that is a run's branch. Each is refused, nothing is recorded, the branch is still at the head, and a landing in main afterwards works
    - F2: delete_tracked_branch_after_landing with the run's own branch, or another run's, as the place it landed in leaves the branch and says why
    - F9: main is checked out and master is a symbolic ref to it; a landing with --into master is a fast-forward of the checkout, `git status --porcelain` is empty afterwards, and the record names main
    - F13: an old orphan folder without a run lock stays while the old project lock is held by the test, and goes at the next scan after it is free
    Also:
    - an alias of a branch that a rebase holds is refused like that branch; an alias of a tag or of a remote branch, and a loop, are refused with the reason
    - a recorded target that is an alias behaves like one given with --into; the scan finds a run already in the branch behind the alias
    - an alias with the name of a run's branch never leads to the deletion of the branch it points to
    - is_ancestor: yes, no, no for a commit the project does not have, and an error for an object that cannot be read; a landing with such an error refuses and does not make a merge commit
    - an orphan folder whose work branch cannot be read is kept with the reason
  </behavior>
  <action>
Work finding by finding, tests first, one commit each (F2, F9, F13, and a second one for F3 with the readers).

Readers (F3). Add to land.rs, next to ref_commit: `is_ancestor(old, new)`, which takes the function that runs git and returns a Result with yes or no. Success is yes. A silent failure is no. After a failure with a text, `old` that is proved missing by a silent `cat-file -e` of its full id is a no (a head that was never fetched is in no branch), and everything else is an error with git's text. And `checked_out_branch(project)`: the branch, None for a detached HEAD, or an error. Use them for every such question in the one-off code: in merge_locked the already-landed check, the choice between fast-forward and merge commit and the check before land_by_merge; record_already_landed; in resolve.rs attempt and merge_master_into_run; tend_contained; judge; fast_forward_checkout. An error refuses or keeps, says "git gave no answer" with the reason, and never picks the other path. At launch, a target that came back without a branch is confirmed with checked_out_branch; no answer ends the launch with that error instead of recording a detached HEAD.

The other reads that turn a failure into a fact: chain_agent_commits returns an Option, and landed_message makes no claim about the agent's commits when it is None; without an answer from containing_commit the record has no merge_sha and the message names the target's tip; after a failed deletion of a branch the ref is read, and only a clean "not there" counts as deleted; remove_orphan reads the work branch with the shared reader and keeps the folder when there is no answer. Then go through each `.success`, `is_ok`, `is_err`, `ok()` and `unwrap_or` on a git or disk read in launch.rs from settle_work on, land.rs, resolve.rs, recycle.rs and removal.rs, and correct each one that ends in "none", "0", "gone", "no commits" or a final state after a failure. List in the summary what you changed and, in one line each, the ones that already keep or refuse.

Real target (F9). Add `real_branch(project, name)`: the branch a symbolic ref below refs/heads ends at, or the name itself. A target outside refs/heads or an unanswered question is an error. Put it into resolve_target and recorded_branch, so that the worktree and rebase checks, the comparison with the checked-out branch, the landing, the record's detail, the already-landed check of the scan and the later deletion all see the same branch. When the names differ, the landing's message has a line that says which branch the given name stands for.

Run branches (F2). One function says whether a name lies below BRANCH_PREFIX. After the name is resolved, resolve_target refuses such a target, whether it came from --into, from the record or from the checkout: its message says that a run's branch is never a target and how to name another one with --into. record_already_landed asks the same before it writes anything. already_landed_candidate and successor_landing_branch pass such names over. In judge, a run's branch may go with proof only when landed_in, resolved, is another branch than its own, is not a run's branch, exists and contains the head; each other answer keeps it with a reason. Delete the ref with --no-deref and the expected old value. Discard keeps its authority and its other checks. Keep what item 261226-ljc made of the deletion itself.

Orphans (F13). Without a run lock of its own a folder asks the land lock and the old project lock.

Random sequences. Add to removal_proof.rs: landings into the run's own branch, into another run's branch and into an alias; an owner step that makes or removes an alias; and a git without an answer during settling, with the means item 261226-ljc added for a failing git, otherwise by hiding an object as above. New properties: after git answers again and two scans ran, every finished run that still has a clone and has commits on its branch has head and count recorded; no recorded landing names a run's branch; each recorded landing's branch contains the head. Keep every existing step and property. Print the seed on failure as the test does now.

Docs. Correct the landing section: a gsd-oneoff branch is refused, a symbolic ref counts as its branch, the tracked branch goes only when another branch that is not a run's holds the head; and the orphan paragraph, which names the locks.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e land -- --test-threads=4</automated>
    <automated>grep -c "fn is_ancestor\|fn real_branch" src/oneoff/land.rs # [HEAD=0 EXPECT>=2 @378867ab]</automated>
  </verify>
  <done>No landing can name a run's branch, no run loses its only branch, an alias lands as its branch with a clean checkout, and an unanswered question refuses or keeps. The random-sequence test runs with the new steps and properties. The summary has the list of reads that was gone through.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: The fast-forward of the checkout runs to its end, and a broken one says how to undo it (F10)</name>
  <files>src/launcher/process.rs, src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/removal_proof.rs, tests/oneoff_e2e.rs, docs/CONFIGURATION.md</files>
  <behavior>
    Seen failing on 378867ab:
    - end to end: `task land merge` runs as the leader of its own process group, a smudge filter in the throwaway project says that it started and waits for a file; INT goes to that group, then the file is made. The landing succeeds, the branch is at the head, the checkout is clean and the record has the landing
    - a fast-forward that is cut short: the filter ends its parent git with TERM, with KILL, or fails as a required filter, in a landing that adds, changes and removes files and adds one that a .gitignore covers. The message names the branch and where it still is, the number and names of the files, and any lock file. The test runs exactly the commands the message prints, after which `git status --porcelain` and the file contents are those from before; with the filter in order again, the same run lands
    Also:
    - the same through the merge-commit path, with the whole text in the answer and in run.json
    - an edit the owner made while the merge ran is in the stash and not lost
    - a git that only refused and changed nothing gives its own reason and no undo advice
    - run_undisturbed: a child that sends itself TTIN and TTOU ends by itself with its exit code; a child that outlives the wait is waited for while the caller says so, and left running once the caller allows it; the last stderr line comes back; a program that cannot be started is told apart from one that failed
    - a post-merge hook that does not end leaves a landing that is recorded, with a warning line
  </behavior>
  <action>
Process. Add `run_undisturbed` to src/launcher/process.rs, compiled where its caller is: a host command that neither the terminal's signals nor a time limit end. It starts the program through `sh`, which ignores TTIN and TTOU and then replaces itself with the program, built with host_command, with the repository variables of GIT_REPO_ENV removed, in a process group of its own, stdin and stdout on the null device and stderr in a temporary file as run_bounded_with_stderr does. Arguments are passed as arguments, never inside the script text. It waits with wait_until. Each time the given span passes it asks the caller whether the child may be left; if so it hands the child to a thread that collects its exit and says that it was left, otherwise it waits on. It never kills. The result tells apart: ended with a status and the last stderr line, left, and not started with the reason. Add the shape to the list in the module header and correct its number. No unsafe code and no new dependency. Its name begins with `run_`, so that tests/spawn_seam_guard.rs keeps seeing the git start in fast_forward_checkout; the row there stays as it is.

Fast-forward. fast_forward_checkout uses it in place of the bounded call, with MERGE_BUDGET as the span, and allows leaving only when a clean read says that the branch is at the new commit. That is a landing with the existing warning form, saying that git is still at work, for example in a hook. The branch is still what decides, read as before.

When git ended or did not start and the branch is still at the old commit, look at what it left: the changed and untracked files from a status with every untracked file listed and names separated by NUL, the files the landing adds that are there now (files_in_the_way, which was empty right before the merge, so it also finds those a .gitignore covers), and the lock files at the paths `rev-parse --git-path` gives for index.lock, HEAD.lock and the branch's lock. Nothing found: git's reason, as now, with a lock file named if there is one. Otherwise a new variant of Forwarded carries a text of a few lines, made of these parts:
1. git's reason, that the fast-forward was cut short, that the branch is still at the short id of the old commit, and that the checkout, clean before, is half updated: how many files, and up to NAMED_OBSTACLES names;
2. to undo it: first delete the lock files, named by path, if no other git is at work in the project; then `git -C <project> stash push --include-untracked`; then delete the added files a .gitignore covers, by name;
3. to finish it: undo it, then land the run again; `git stash drop` removes the half-done state afterwards, once a look at the stash showed nothing of the owner's.
Paths go through shell_word and a name that cannot be shown as it is appears in the list only, not in a command. If status or a path question has no answer, the text says that the checkout may be half updated and could not be read, with the reason, and gives the same steps. The program itself changes nothing in the checkout: the stash and the deletions are the owner's.

Both callers record this text as the run's land failure, with "; " between the lines, and return it whole with its lines; the cut to 400 characters in land_by_merge stays for other reasons only. The ways a landing is stopped before the fast-forward stay as they are.

Correct what is no longer exact: the sentence in the module header of land.rs on refusals and the checkout, the doc of LandOptions, the comment of fast_forward_checkout, and in docs/CONFIGURATION.md the landing section: the fast-forward runs to its end after Ctrl-C and has no time limit; a second Ctrl-C leaves the program while git finishes, and the next scan or landing records the run as already landed; what a broken fast-forward leaves, and the undo and finish steps as the message gives them.

Random sequences. Add a fast-forward that is cut short to removal_proof.rs, followed by the printed steps in some sequences and by none in others. The existing property (all work is in the project or in a kept clone) covers it, and a cut-short landing is never recorded as landed.

Tests signal only processes they started, wait on files or process ends with a deadline and never with a fixed sleep, and set HOME, XDG_* and CLAUDE_CONFIG_DIR to temporary folders as the fixtures do.

Commit as `fix(oneoff): ...`, body "review findings (round 3), set 4 F10". Then run the closing checks under verification.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib launcher::process -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e land -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test spawn_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard --test oneoff_runtime_seam_guard</automated>
    <automated>heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings</automated>
    <automated>heavy cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings</automated>
    <automated>grep -c "fn run_undisturbed" src/launcher/process.rs # [HEAD=0 EXPECT>=1 @378867ab]</automated>
  </verify>
  <done>An INT during the fast-forward does not stop it. After a cut-short one the printed commands, run by the tests, give the old checkout back in each tested state, and the run lands. The code passes clippy for Linux, macOS and Windows (gnu).</done>
</task>

</tasks>

<threat_model>
ASVS level 1; a threat rated high has to be mitigated before the item is done.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| run's clone → host | the clone was written by the agent; the host reads its refs and commits after the planted-file check |
| project's refs → landing | names and targets of refs in the project decide where a landing goes and what is deleted |
| git process → run.json | an exit status and its output become recorded facts |
| file and branch names → terminal, record, shell | names from a repository are shown and put into commands the owner may paste |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-ljd-01 | Tampering | judge, deletion of a run's branch | high | mitigate | proof needs another branch of the project, not a run's, that contains the head; the named ref alone is deleted, with its expected old value |
| T-ljd-02 | Repudiation | settle_work, scan, run.json | high | mitigate | facts are written all or none after clean answers; `unsettled` keeps the reason and the scan asks again |
| T-ljd-03 | Tampering | resolve_target, update_target | medium | mitigate | the target is resolved once and every check, the landing and the record use the same branch |
| T-ljd-04 | Denial of service | fast_forward_checkout | medium | mitigate | the fast-forward has its own process group and no kill; a hook that does not end is left once the branch is read back at the new commit; a second Ctrl-C leaves the program |
| T-ljd-05 | Tampering | commands in the message after a broken fast-forward | medium | mitigate | every path goes through shell_word, names that cannot be shown as they are stay out of the commands, and all output goes through the existing escaping |
| T-ljd-06 | Elevation of privilege | settling again by the scan | high | mitigate | the planted-file check runs before every settling, and no git runs in the clone while it has a finding; git in the clone is always the hardened call |
| T-ljd-07 | Tampering | run_undisturbed | medium | mitigate | the script text is a constant, the program and its arguments are passed as arguments, and the repository variables are removed from its environment |
| T-ljd-08 | Information disclosure | git's reason in run.json and messages | low | mitigate | the text is cleaned and passes redact_urls, like the existing landing errors |
| T-ljd-SC | Tampering | cargo dependencies | high | mitigate | no package is added or updated: Cargo.toml and Cargo.lock stay as they are, and the closing clippy runs use --locked |
</threat_model>

<verification>
Before the first edit: confirm each finding against the code as item 261226-ljc left it, and see each finding's test fail on 378867ab; say in the summary how, with test name and message.

At the end, one cargo command at a time, each checked by its exit status:

- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib launcher::process -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e -- --test-threads=4`
- the guards spawn_seam_guard, async_blocking_guard, ui_thread_blocking_guard, oneoff_runtime_seam_guard and late_answer_guard, and the lib test render_escape_guard, because a new text is shown
- `cargo fmt --check` and `heavy cargo clippy --locked --all-targets -- -D warnings`
- clippy for x86_64-pc-windows-gnu and aarch64-apple-darwin as in task 3
- `git diff --stat` against the item's starting commit: no file under src/launcher/push, not src/launcher/push.rs, not docs/DRIVER-SANDBOX.md

For each new check (the refusal of run branches in resolve_target and in judge, the resolution of an alias, the no-answer branch of is_ancestor, the ignored TTIN and TTOU, the own process group, the third lock), remove it once and note which test fails with which message.
</verification>

<success_criteria>
- Each of F2, F3, F9, F10 and F13 has a test that was seen failing on 378867ab and passes now; no existing test was dropped or loosened
- A failed or timed-out git call at the end of a run, in recovery, in a landing, a push or a slimming never becomes a recorded fact
- The random-sequence test has the new steps and properties and passes
- The undo and finish commands in the message are the ones the tests ran
- docs/CONFIGURATION.md says what the program does now
- One commit per finding (F3 in two), path-scoped, conventional, with both trailers; `git status` is clean except for the summary
</success_criteria>

<output>
Create `.planning/quick/261226-ljd-review-findings-round-3-set-4-a-failing-git-leaves-a-run-uns/261226-ljd-SUMMARY.md` with `status: complete` in its frontmatter and do not commit it. Per finding: the commits, the tests seen failing with their messages, and the user-visible changes. Also: the public API changes (the new field and methods of RunRecord), the list of reads gone through in task 2, the checks that were removed once to see a test fail, and what was not checked. It is published: no private paths or names, US spelling.
</output>
