---
quick_id: 261223-oac
mode: quick-batch
phase: quick-261223-oac
plan: 01
type: execute
wave: 2
depends_on: ["261223-oab"]
files_modified:
  - src/state_reader/git_ops.rs
  - src/state_reader/mod.rs
  - src/state_reader/summary.rs
  - src/state_reader/disk_status.rs
  - src/state_reader/phase_identity.rs
  - src/state_reader/backlog.rs
  - src/state_reader/queue_md.rs
  - src/state_reader/config_json.rs
  - src/state_reader/workstreams.rs
  - src/agents/mod.rs
  - src/agents/worktrees.rs
  - src/agents/unmerged.rs
  - src/agents/fixers.rs
  - src/action.rs
  - src/app.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/render_escape_guard.rs
  - tests/agents_scan.rs
  - docs/DRIVER-SANDBOX.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: the agents scan runs git in a worktree only when that worktree's `.git` file leads into the project's own git directory; any other worktree keeps its row and shows unknown counts."
    - "F1: a git read in a worktree takes its configuration from the project's own git directory, also when the worktree's files change between the check and the call."
    - "F1: git's own refusal of a repository that belongs to another user still applies to every project read."
    - "F2: the Files pane shows what a merge brought in against its first parent, and the files of the root commit."
    - "F3, F5: file names from a commit and git's error text reach the screen only through the Untrusted carrier, and the render escape guard draws both."
    - "F4: signature check output never appears as part of a commit message."
    - "F5: a failed git log shows its reason on the Git tab and in the log file; an empty or missing repository still reads as no commits."
    - "F6: a FIFO, a device or an oversized file under any name the project parse reads neither blocks nor bloats it; a STATE.md or ROADMAP.md above 1 MiB still loads."
    - "F7: a phase ticked in the ROADMAP that has no directory is not the current phase while a later phase is unfinished."
    - "F8: a job manifest whose plan has its SUMMARY no longer marks the project as waiting."
  artifacts:
    - path: src/state_reader/git_ops.rs
      provides: "The project and worktree read builders on top of git_read_command, the first-parent stat, the log error"
      contains: "GIT_WORK_TREE"
    - path: src/state_reader/disk_status.rs
      provides: "read_text_file_capped, the document cap and the lookup of a file in any phase directory"
      contains: "read_text_file_capped"
    - path: src/state_reader/mod.rs
      provides: "The frontier decided by phase_is_done, the manifest check against the plan's SUMMARY"
      contains: "phase_is_done(&phase.number"
    - path: src/ui/screens/render_escape_guard.rs
      provides: "Probe states for the open commit pane and for a failed git log"
      contains: "GitHistory tab, commit pane"
  key_links:
    - from: src/agents/worktrees.rs
      to: src/state_reader/git_ops.rs
      via: "worktree_counts and commit_subjects pass the project root, against which the worktree is checked"
    - from: src/agents/fixers.rs
      to: src/state_reader/git_ops.rs
      via: "worktree_log_subjects(project_root, row path, ...)"
    - from: src/ui/screens/detail.rs
      to: src/app.rs
      via: "Action::GitLogLoaded carries the entries or the reason of the failure into the view cache"
    - from: src/state_reader/summary.rs
      to: src/state_reader/disk_status.rs
      via: "STATE.md and ROADMAP.md go through read_text_file_capped with the document cap"
---

<objective>
Fix the 10 verified review findings on the state reader (review findings set 18): 1 Blocker, 1 Major, 6 Minor, 2 Nits.

Purpose: the dashboard reads projects and worktrees that other people and running agents write. Those reads must not trust more than the project's own git directory, must not hang, and must show what is true.
Output: checked worktree reads, a correct Git tab, capped project reads, two corrected status decisions, each with tests.

The findings, by the names used below:

| Name | Severity | Finding |
|------|----------|---------|
| F1 | Blocker | the agents scan runs git in worktrees whose metadata a sandboxed agent can write |
| F2 | Major | the Files pane says 0 files for merges and for the root commit |
| F3 | Minor | file names of a commit are plain Strings instead of `Untrusted` |
| F4 | Minor | `log.showSignature` puts check output into the message pane |
| F5 | Minor | every git log failure reads as "No commits found" |
| F6 | Minor | only HANDOFF.json is read with the non-blocking, capped reader |
| F7 | Minor | the disk frontier ignores the ROADMAP checkbox |
| F8 | Minor | a finished external job keeps the project marked as waiting |
| F9 | Nit | the `assign_lanes` comment names glyphs that are gone |
| F10 | Nit | a test comment claims a check the test does not make |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/state_reader/git_ops.rs
@src/agents/worktrees.rs
@src/state_reader/summary.rs

<sibling_items>
- `261223-oab` lands first (hence `depends_on`). It moves `GIT_HARDENING` into `git_ops.rs`, puts it in front of every `git_read_command` call, sends `head_sha`, `is_dirty` and the three async readers through that builder, and adds the guard test over all host git calls in `tests/spawn_seam_guard.rs`. It also makes the planted-file guard record a `.git/commondir`, which is the last part of F1. Do not repeat any of it. If one of these is missing in your worktree, stop and report it.
- `261223-oaf`, `261223-oaj` and `261223-oak` own other findings in `src/agents`, `backlog.rs`, `config_json.rs` and `disk_status.rs`. Keep the edits there to the lines named here. `read_review_disposition` in `disk_status.rs` belongs to `261223-oak`.
</sibling_items>

<planner_findings>
Checked at f3e36f3e with git 2.53: all 10 findings still apply, none is skipped. Line numbers are from that commit. Where the code or a check differs from the review's proposal:

1. F2: the proposed `diff-tree -m --first-parent` prints one stat per parent for a merge, so the parser would show the numbers of the last parent only. `diff-tree --diff-merges=first-parent` is right but needs git 2.31, and this module supports older git. `git show --root -m --first-parent --stat --format= --no-color <hash>` gives the right stat for a merge, an octopus merge, a normal commit and the root commit, also with `log.showRoot=false` and `color.ui=always`.
2. F1: with GIT_DIR in the environment git skips its check that the repository belongs to the current user. GIT_COMMON_DIR alone keeps that check. So project reads get only GIT_COMMON_DIR, and worktree reads get all three variables. Worktrees are only known from a listing of the project that passed git's check.
3. F1: `std::fs::canonicalize` returns verbatim paths on Windows, which git does not open. Compare canonical paths, but build the variables from the project's path as given.
4. F1: `commits_ahead`, `dirty_count` and `log_subjects` get only the worktree's path, so they cannot check it. Their callers all know the project root. `log_subjects` is also used for the main worktree (`fixers.rs` 377).
5. F1: `push.rs` has a test that pins `GIT_HARDENING` to 6 entries, and the launcher prints no signatures. So the new flag for F4 goes into `git_read_command`, not into the constant.
6. F5: git translates its messages. Under `LC_ALL=C` an unborn branch ends in "does not have any commits yet" and a missing repository in "not a git repository (or any ...". A damaged ref says "your current branch appears to be broken". The ownership refusal spans several lines, and the last one is the command that fixes it.
7. F6: `workstreams.rs` 80 opens `milestone.lock` with a plain `File::open`, which blocks on a FIFO in the same way. The review did not list it; it is the same cause, so it is fixed here.
8. F8: gsd-core matches a manifest to a plan by the exact `plan_id`, and `plan_id` is `<phase>-<plan>`.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- A worktree with a `config.worktree` of its own is not read, as the review asks. In a repository that uses `extensions.worktreeConfig`, agent worktrees therefore show `?` for their counts.
- A project whose `.git` is a file or a link (a submodule, a separate git directory) has its worktrees read only when the git directory lies outside the project folder. Its own reads are not affected.
- The error of a failed git log carries all of git's stderr lines, not only the last, because cause and remedy stand on different lines.
- STATE.md, ROADMAP.md, QUEUE.md and backlog files get the 16 MiB cap. A queue that reads as empty would be overwritten by the next save, so its cap must be out of reach of a real file. Everything else keeps 1 MiB.
- `GitDiffStat.file_stats`, `Action::GitLogLoaded` and `ProjectViewCache` change in a published crate. This is noted for the next minor release, as for `GitLogEntry`; no version bump here.
- The separate wording for failed jobs that the review calls optional is left out.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder.
- This repository is public. In code, comments, test names, commits and the SUMMARY describe F1 factually and briefly: which worktrees are read and which are not. The tests assert that nothing is read. They plant no command, and nothing explains how the old behavior could be used. No private paths or projects. Call the source "review findings".
- F1 and F2: write the tests first, run them, see them fail, and put the failing assertions into the SUMMARY. The others: first where practical. New function signatures may be stubbed so that the tests compile.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects. Never test the old readers against an endless device: they read until memory runs out. A FIFO is enough.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1 end to end: from the agents scan to git, a worktree is read only as part of its own project</name>
  <files>src/state_reader/git_ops.rs, src/state_reader/disk_status.rs, src/agents/worktrees.rs, src/agents/mod.rs, src/agents/unmerged.rs, src/agents/fixers.rs, tests/agents_scan.rs, docs/DRIVER-SANDBOX.md</files>
  <precondition>`git_read_command` in src/state_reader/git_ops.rs already carries `GIT_HARDENING` (item 261223-oab is merged).</precondition>
  <behavior>
    tests/agents_scan.rs, a real scan of a real repository:
    - `a_worktree_that_left_the_project_keeps_its_row_with_unknown_counts`: the agent worktree's `.git` file is replaced by a repository of its own. The row stays, commits ahead and dirty count are `None`. Fails today, because both are numbers.
    git_ops.rs, real repositories with one agent worktree:
    - `a_worktree_of_the_project_is_read`: counts and subjects are right with git's own absolute pointer and with the same pointer written as a relative path.
    - `a_worktree_that_is_not_the_projects_own_is_not_read`: one fresh fixture per case; `dirty_count` and `commits_ahead` are `None` and `worktree_log_subjects` is empty. Cases: `.git` is a directory; `.git` is a symlink; `.git` names the git directory of another repository; the admin directory's `commondir` names another directory; the admin directory has a `config.worktree`; the project's `.git` holds a `commondir`.
    - `a_project_whose_git_dir_is_elsewhere_has_its_own_expected_dir`: with `git init --separate-git-dir` outside the project folder a worktree is read; with the git directory inside the project folder it is not, while `head_sha` of the project still answers.
    - `a_redirected_main_git_dir_is_not_read`: with `.git/commondir` in the main checkout, `head_sha`, `worktree_list_porcelain` and `log_subjects` give nothing.
    - `worktree_reads_are_pinned_and_project_reads_keep_gits_ownership_check`: on the built commands. The worktree command sets GIT_DIR, GIT_COMMON_DIR and GIT_WORK_TREE to paths of this project; the project command sets GIT_COMMON_DIR and neither of the other two. Both carry `GIT_HARDENING` and `log.showSignature=false`, and the status and diff reads pass `--ignore-submodules=all`.
    disk_status.rs:
    - extend the existing cap test: `read_text_file_capped` reads exactly its cap and refuses one byte more.
  </behavior>
  <action>
In disk_status.rs split `read_text_file` into `pub(crate) fn read_text_file_capped(path, cap: u64)`, which holds today's body with the cap as a parameter, and `read_text_file(path)`, which calls it with `READ_TEXT_CAP`. No caller changes.

In git_ops.rs keep `git_read_command(dir, args)` as the only place that starts a git command, and add `-c log.showSignature=false` to it behind `GIT_HARDENING` (this is F4 for all reads; say in the comment that it also keeps git from starting a signature program for each commit). Build two functions on it:

`git_project_command(project_root, args) -> anyhow::Result<Command>`: find the nearest `.git` at or above the absolute project root, skipping a directory without a `HEAD`, as git does. If it is a directory that holds an entry named `commondir`, return an error that names this file and says that a main checkout has none, so git is not run. If it is a directory without one, set GIT_COMMON_DIR to it. If it is a file, or there is none, leave the decision to git. Do not set GIT_DIR here, and say why in the comment (planner finding 2). `git_read_raw` and `git_read_raw_within` use it, so all project reads are covered; `git_dir_pair` must keep its answers for a linked worktree.

`git_worktree_command(project_root, worktree, args) -> Option<Command>`: resolve the project's common git directory first. For a `.git` directory that is the directory itself, under the same `commondir` rule. For a `.git` file follow its `gitdir:` line, and then that directory's `commondir` when there is one. When the project's `.git` is not a real directory, require that the resolved directory lies outside the project folder. Then require all of this for the worktree, with file reads only: its `.git` is a regular file and not a link; its `gitdir:` target, resolved against the worktree when relative, is `<common>/worktrees/<name>`; the `commondir` there is a regular file that resolves to the common directory; there is no `config.worktree` there. Compare canonical paths, and read the pointer files with `read_text_file_capped` and a 4096-byte cap after a `symlink_metadata` check. On success set GIT_DIR to `<common>/worktrees/<name>`, GIT_COMMON_DIR to the common directory and GIT_WORK_TREE to the worktree, spelled as in planner finding 3. Describe the rule once, in this function's doc comment.

Change `commits_ahead(project_root, worktree, base_sha)` and `dirty_count(project_root, worktree)` to it. Keep `log_subjects(project_root, range, max)` for project roots and add `worktree_log_subjects(project_root, worktree, range, max)`; both share one range check and one line filter. Pass `--ignore-submodules=all` in `dirty_count`, `is_dirty` and the `diff --stat` of `working_tree_stat`, and say in their doc comments that submodule changes are not counted.

Thread the project root through the callers: `worktree_counts` and `commit_subjects` in worktrees.rs take it as first parameter; mod.rs, unmerged.rs and fixers.rs pass the `project_root` they already have. In fixers.rs the rows use `worktree_log_subjects`, the main worktree keeps `log_subjects`. Move the existing git_ops tests of these functions to a fixture with a real worktree. Correct the module comments that name `git_read_raw` as the way of every agent read (git_ops.rs section header, worktrees.rs, mod.rs) and the comment of `AGENT_GIT_BUDGET`, which gives `core.fsmonitor` as a cause of a hang.

In docs/DRIVER-SANDBOX.md, after the paragraph on push's own git commands, add one or two sentences: the dashboard reads an agent worktree only when its `.git` file leads into the project's own git directory and the worktree has no git configuration of its own; otherwise its commit and change counts show `?`.

Commit as `fix(agents)`.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader::git_ops state_reader::disk_status agents:: registry::</automated>
    <automated>heavy cargo test --test agents_scan --test agents_fixers --test agents_unmerged --test registry_worktree_guard --test driverctl_store --test spawn_seam_guard --test async_blocking_guard</automated>
    <automated>grep -c 'dirty_count(project_root' src/agents/worktrees.rs # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>The scan test and every case of the table pass, and were seen failing first except where git itself already refused (name those in the SUMMARY). The guard of item 261223-oab still lists `git_read_command` as the only builder in git_ops.rs. An untouched agent worktree shows the same counts as before.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F2, F3, F4, F5, F9: the Git tab shows what git says</name>
  <files>src/state_reader/git_ops.rs, src/action.rs, src/app.rs, src/ui/screens/mod.rs, src/ui/screens/detail.rs, src/ui/screens/render_escape_guard.rs</files>
  <behavior>
    git_ops.rs, real repositories:
    - `the_diff_stat_of_a_merge_is_against_its_first_parent`: a merge that brings in one file while its first parent also changed one: exactly the file that came in, 1 file, 1 insertion. `the_diff_stat_of_the_root_commit_lists_its_files`. Both give 0 files today.
    - `a_log_failure_carries_gits_reason`: a branch ref with unusable content gives an error whose text contains "broken"; a `.git/commondir` in the main checkout gives an error that names the file. An unborn branch and a folder without a repository still give an empty list.
    detail.rs:
    - `a_failed_git_log_shows_its_reason`: the tab draws the reason and not "No commits found"; an empty log without an error keeps today's text.
    app.rs, next to the existing action tests:
    - a failed `GitLogLoaded` stores the reason and ends the loading state; a following successful one clears it.
    render_escape_guard.rs:
    - the states "GitHistory tab, commit pane" and "GitHistory tab, log failure" are probed, and the clean identity arrives in both.
  </behavior>
  <action>
In git_ops.rs the three async readers build their command with `git_project_command` and pass its error on; they keep awaiting tokio's `output()`.

F2: `load_diff_stat` runs the `git show` form of planner finding 1. Say in the comment why it is not `diff-tree` with the same flags. The parser stays.

F3: `GitDiffStat.file_stats` becomes `Vec<Untrusted>`, wrapped in `load_diff_stat`. The Files pane in detail.rs draws each line through `.shown()`. Give the struct the public-API note that `GitLogEntry` has, and update the fixtures.

F4 is done by the builder of Task 1. Nothing else is needed in `load_commit_detail`.

F5: `load_git_log` sets `LC_ALL=C` on its command. On a non-zero exit it returns the empty list for the two messages of planner finding 6 and an error for everything else. The error text is all non-empty stderr lines, trimmed, joined with spaces and cut at 500 characters. The reader itself logs nothing. `Action::GitLogLoaded` carries `log: Result<Vec<GitLogEntry>, Untrusted>` in place of `entries`. The handler in app.rs writes the entries or the reason into the cache; `ProjectViewCache` gets `git_error: Option<Untrusted>`, documented as the reason the last load failed. In detail.rs the two call sites (the arrival on the tab and the `p` key) hold the same spawn; put it into one function that sets `loading_git`, clears `git_error`, loads, and on an error calls `tracing::warn!` with the alias and the text in its escaped form before it sends the action. The tab draws `git log failed: ` plus the reason through `.shown()`, wrapped to the pane, where it draws "No commits found" today.

Render guard: add the two states to `DETAIL_SUB_STATES` and `DETAIL_TAB_ARRIVAL` in the style of "Backlog tab, expanded". The commit pane state opens a `GitCommitDetail` whose hash, body and one `file_stats` line carry the identity; the failure state has no entries and a `git_error` that carries it. A state that only the message pane or the log rows could satisfy proves nothing about the Files pane, so also assert there that the identity is drawn below the ` Files ` title.

F9: in the doc comment of `assign_lanes` name `GRAPH_JOIN` for a closing lane and `GRAPH_OPEN_RIGHT` / `GRAPH_OPEN_LEFT` for a new one instead of the slash and backslash.

Commits: `fix(git-tab)` for F2, F3 and F9, `fix(git-tab)` for F5.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader::git_ops ui::screens::render_escape_guard ui::screens::detail ui::screens::tests app::</automated>
    <automated>heavy cargo test --test spawn_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard</automated>
    <automated>grep -c 'git_ops::load_git_log(' src/ui/screens/detail.rs # [HEAD=2 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>Merge and root commits list their files. A failed log shows and logs its reason, and both ways to load the log go through one function. The guard draws the Files pane and the failure text with a hostile identity. The F2 tests were seen failing first.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F6, F7, F8, F10: the project parse never hangs, and it names the right phase and the right wait</name>
  <files>src/state_reader/mod.rs, src/state_reader/summary.rs, src/state_reader/disk_status.rs, src/state_reader/phase_identity.rs, src/state_reader/backlog.rs, src/state_reader/queue_md.rs, src/state_reader/config_json.rs, src/state_reader/workstreams.rs</files>
  <behavior>
    F6, Linux only like the existing HANDOFF.json test and with its helpers `mkfifo` and `within_5s`:
    - `a_fifo_under_any_name_the_parse_reads_does_not_block_it`: one fresh project per name, the name printed before each case: STATE.md, ROADMAP.md, HANDOFF.md, .continue-here.md, config.json, QUEUE.md, meta-manager/QUEUE.md, active-workstream, a workstream's milestone.lock, and a backlog item's `.md`. The last one also goes through `load_backlog_content` and `backlog_dispatch_entry`; a custom-naming project also goes through `IdentityContext::load`; a defaults file goes through `load_user_defaults_from`.
    - `a_state_md_above_one_mib_still_loads`: valid frontmatter plus a body of a little over 1 MiB gives the status of the frontmatter. `.continue-here.md` above 1 MiB (a sparse file) counts as absent.
    F7:
    - `a_ticked_phase_without_a_directory_is_not_the_frontier`: `- [x]` phase 1 without a directory, phase 2 open with a plan on disk, no `current_phase` in STATE.md: the current phase number and the active phase are 2.
    - the shipped-phases test at line 2418 expects 13 instead of 12.
    F8, next to the two existing async-jobs tests:
    - `a_job_whose_plan_has_its_summary_is_not_waited_for`: with `02-01-SUMMARY.md` in the active phase directory, and in a second fixture in an archived one, `external_job_waiting` is false. It is true for a manifest whose plan has no SUMMARY, for one that is not JSON, for one without `plan_id`, for a `plan_id` with a path separator, and when a finished and an open manifest lie side by side.
  </behavior>
  <action>
F6: in disk_status.rs add `pub(crate) const DOCUMENT_READ_CAP: u64`, 16 MiB, with a comment that says which files it is for and why (real STATE.md files come close to 1 MiB; a queue that reads as empty would be overwritten). Replace every plain std read in the production code of `src/state_reader` by the capped reader. With `DOCUMENT_READ_CAP`: STATE.md and ROADMAP.md in summary.rs (63, 167) and phase_identity.rs (755, 756), ROADMAP.md and the item files in backlog.rs (263, 285, 308, 341, 353), both queue files in queue_md.rs (312, 315). With the 1 MiB of `read_text_file`: HANDOFF.md, config.json and .continue-here.md in mod.rs (959, 1083, 1173), the defaults file in config_json.rs (1457), `active-workstream` in workstreams.rs (368). `read_milestone_claim_with` (workstreams.rs 80) uses `read_text_file_capped` with its own cap; a longer lock did not parse before either, so the result is the same. Update the doc comment of `read_text_file`, and in mod.rs the comment that explains the hardened read at HANDOFF.json only.

F7: in the frontier loop of `parse_project_state_with` insert the inference into `state.phase_disk_statuses` first. Then take the first phase in scope for which `phase_is_done(&phase.number, phase.completed, &state.phase_disk_statuses)` is false. Shorten the long comment to what still holds: the threshold and the checkbox fallback live in `phase_is_done`, and the frontier follows the implementation, not the verification, because the dashboard cell stands beside STATE.md's `current_phase`. The fallback to the last phase stays. If the expectation of any other existing test changes, check it against the scenario of the finding and name it in the SUMMARY.

F8: give `PhaseListings` a method that says whether any phase directory, active or archived, holds a regular file of a given name, using the listings it already has. `detect_async_jobs` takes these listings, reads each manifest with `read_text_file`, and ignores it when its `plan_id` is a non-empty string without a path separator and `<plan_id>-SUMMARY.md` exists in a phase directory. The id is compared exactly, as gsd-core does. Every other manifest counts, unreadable ones included. Update the doc comments of `detect_async_jobs` and of `ProjectState::external_job_waiting`.

F10: in `milestone_prefixed_handoff_phase_reads_the_whole_m_nn_id` add after the last convention assertion that `state.stale_handoff` is some and `state.paused` is false.

Commits, all `fix(state-reader)`: F6; F7; F8. F10 goes into the F7 commit.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: agents:: archive:: ui::screens::normal</automated>
    <automated>heavy cargo test --test status_cli --test next_cli --test driver_router_table --test async_blocking_guard --test ui_thread_blocking_guard</automated>
    <automated>awk 'FNR==1{t=0} /^mod tests \{/{t=1} !t && $0 !~ /^[ \t]*\/\// && index($0,"fs::read_to_string("){n++} END{print n+0}' src/state_reader/*.rs # [HEAD=16 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>No production read in `src/state_reader` that a project file can block or bloat is left, except the ledger of item 261223-oak. The frontier and the done markers use one rule. A closed plan's manifest is ignored, and every doubtful one still counts.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| agent worktree to host git | a running agent writes the worktree and its git metadata; the dashboard reads both on the host |
| project files to parser | a registered project may belong to somebody else; every file name under `.planning` is under its control |
| git output to terminal | file names, commit text and error text are third-party text |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oac-01 | E | `dirty_count`, `commits_ahead`, `worktree_log_subjects` | critical | mitigate | the worktree must lead into the project's own git directory, otherwise git is not run (Task 1) |
| T-oac-02 | T | change between check and call | high | mitigate | GIT_DIR, GIT_COMMON_DIR and GIT_WORK_TREE are set from the project's path (Task 1) |
| T-oac-03 | E | project reads | high | mitigate | a main checkout with a `commondir` is refused, GIT_COMMON_DIR is set, GIT_DIR is not, so git's ownership check stays (Task 1) |
| T-oac-04 | E | submodules during `status` and `diff` | high | mitigate | `--ignore-submodules=all` on each of these reads (Task 1) |
| T-oac-05 | S | Files pane, git error text | medium | mitigate | `Untrusted` from the producer on, both states in the render escape guard (Task 2) |
| T-oac-06 | D | FIFO, device or huge file in the parse | medium | mitigate | non-blocking open, regular files only, a cap at every read (Task 3) |
| T-oac-07 | T | `plan_id` used in a file name | low | mitigate | an id with a path separator is never looked up and counts as waiting (Task 3) |
| T-oac-08 | I | log file | low | mitigate | the warning carries git's error text, cut and escaped, and no file content (Task 2) |
| T-oac-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: the state reader builds on Windows, and a release has failed on a Windows-only dead-code warning before.
3. `cargo fmt --check`, and a clean `git status`.
</verification>

<success_criteria>
- All 10 findings are fixed at their cause, or named in the SUMMARY with the reason for a deviation.
- Git runs in a worktree only when it is the project's own, and in no other way than through `git_read_command`.
- The Git tab is right for merges, root commits, signed commits and failures.
- No file name in a registered project can hang the dashboard, `status`, `next` or `inbox`.
</success_criteria>

<output>
Create `.planning/quick/261223-oac-fix-the-10-verified-review-findings-in-src-state-reader-revi/261223-oac-SUMMARY.md`: one line per finding with its commit, the failing assertions seen first for F1 and F2, the inferred decisions, the deviation from the review's F2 command, and the public-API changes for the next minor release.
</output>
