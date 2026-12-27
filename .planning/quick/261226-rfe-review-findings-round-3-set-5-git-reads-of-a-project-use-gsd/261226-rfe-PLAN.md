---
quick_id: 261226-rfe
mode: quick-batch
phase: quick-261226-rfe
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/git_host_dir.rs
  - src/state_reader/git_ops.rs
  - src/state_reader/mod.rs
  - src/agents/worktrees.rs
  - src/agents/fixers.rs
  - src/agents/mod.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/mod.rs
  - src/launcher/push.rs
  - src/launcher/process.rs
  - tests/git_reads.rs
  - tests/common/mod.rs
  - tests/async_blocking_guard.rs
  - tests/spawn_seam_guard.rs
  - docs/ARCHITECTURE.md
  - docs/DRIVER-SANDBOX.md
  - docs/TESTING.md
  - README.md
autonomous: true
requirements: [G1, G2, G3, G4, G5] # item-local names, no ROADMAP linkage
must_haves:
  truths:
    - "Every read of a project's or an agent worktree's git data takes its settings from a folder gsd-meta-manager made for that read"
    - "That folder's config holds only keys from one list of plain-data keys; a key that is not on the list is left out"
    - "`worktree list`, `rev-parse` for the repository's folders, `config` and `remote` ask the real repository and start no program, whatever its config names"
    - "sha256 and reftable repositories, linked worktrees, submodules, separate git directories, alternates and shallow clones give the answers git itself gives"
    - "An object a partial clone lacks is an error that says so, and nothing is fetched"
    - "Where the project's own config defines a filter, the change count is unknown (`~?`), never a number"
    - "A repository extension the program does not know, and any project on Windows, is refused with a message that names the reason"
    - "An unchanged project config is asked for once, not at every scan"
  artifacts:
    - path: src/state_reader/git_host_dir.rs
      provides: "the folder, the list of copied keys, the settings read and its cache, what makes a count unknown"
      contains: "COPIED_KEYS"
    - path: src/state_reader/git_ops.rs
      provides: "all reads built on the folder, and the closed list of questions to the real repository"
      contains: "RepositoryQuestion"
    - path: src/launcher/push.rs
      provides: "the same folder for the reads of the project by the launcher and the one-offs, in the one builder"
    - path: tests/git_reads.rs
      provides: "the repository layouts of the test table with their controls, and the comparison with plain git per repository layout"
  key_links:
    - from: src/state_reader/git_ops.rs
      to: src/state_reader/git_host_dir.rs
      via: "both read builders set GIT_COMMON_DIR to the folder and GIT_OBJECT_DIRECTORY to the repository's objects"
      pattern: "GIT_OBJECT_DIRECTORY"
    - from: src/launcher/push.rs
      to: src/state_reader/git_host_dir.rs
      via: "git_call looks the subcommand up in the list of project reads and adds the folder to the environment"
      pattern: "PROJECT_READS"
    - from: src/agents/worktrees.rs
      to: src/ui/screens/detail.rs
      via: "dirty is None for a project with a filter of its own and is drawn as ~?"
      pattern: "agent_count"
---

<objective>
Review findings (round 3), set 5: git reads of a project use gsd-meta-manager's own settings.

Purpose: what the program shows of a project's git data depends on that data and on the settings of the user and of the program, and an answer that cannot be had is shown as unknown or as a named error.
Output: a folder the program makes for each read, all reads built on it, a proof for the few questions that go to the real repository, named refusals, and the tests.

| Name | What has to hold | Task |
|------|------------------|------|
| G1 | reads go through a host-made git directory whose config is a copy of plain-data keys | 1, 3 |
| G2 | the commands that keep the real directory start nothing, proved for each | 1, 3 |
| G3 | sha256 and reftable are read; Windows is refused with a clear message; no silent way back to the project's settings | 2 |
| G4 | partial clones and filters give unknown or a named error, never clean or zero | 2 |
| G5 | all repository layouts of the test table, seen failing before and passing after, each with its control in the same test | 1 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/state_reader/git_ops.rs

Nothing of it goes into the repository.

Read by function: src/state_reader/disk_status.rs `open_regular_file`; src/bounded_output.rs in full; src/background.rs `spawn_detached`; src/agents/worktrees.rs `scan_worktrees`, `worktree_counts`, `commit_subjects`; src/agents/fixers.rs `estimate`; src/agents/mod.rs at the call of `commit_subjects`; src/ui/screens/detail.rs `UnmergedHint::from_item`, `agent_count`, `load_git_log`; src/ui/screens/mod.rs `schedule_planning_gitignore_probe`; src/launcher/push.rs from `struct GitRun` to `git_in_clone`; src/launcher/process.rs `GIT_REPO_ENV`, `host_command`; src/launcher/sandbox.rs `guard_binds_for`; tests/launcher_live_isolation.rs `bwrap_runs_here`; tests/spawn_seam_guard.rs `HOST_GIT_STARTS`.

src/oneoff/ and src/launcher/process.rs may have changed since this plan was written. Find things by name, not by line.

<design_facts>
Tried in scratch repositories before this plan was written, on git 2.53.0 and, for facts 1, 2, 4 and 5, also in offline containers with 2.39.2, 2.43.0, 2.47.3, 2.54.1 and 2.56.1 (reftable from 2.47.3 on).

1. With `GIT_COMMON_DIR` set to a folder, git takes `config`, `hooks/`, `info/exclude`, `info/attributes`, `info/grafts` and `shallow` from there and does not open the repository's own `config` or `config.worktree`. HEAD, the index, `packed-refs`, `refs/` and `reftable/` still come from the git directory it finds itself or gets in `GIT_DIR`. The folder needs `refs/` and `objects/`, both may be empty. The objects come from `GIT_OBJECT_DIRECTORY`.
2. So nothing has to be linked: two empty directories, one written config and copies of at most four small files are enough. No symlink is needed on any platform.
3. Without `GIT_DIR`, git still checks whom the repository belongs to, as today.
4. Same answers as plain git for `log`, `status`, `rev-list`, `diff --stat HEAD`, `ls-files --others`, `for-each-ref`, `symbolic-ref`, `rev-parse`, `show --stat` and `check-ignore` in: a plain repository, a linked worktree (with and without `GIT_DIR`), packed refs, a commit-graph, a split index, a separate git directory, a repository with a submodule, the submodule itself, relative alternates, a shallow clone, a worktree of a bare repository, replace refs, a sparse checkout and a sparse index (there git also prints a hint on stderr), sha256, reftable, a linked worktree of a reftable repository, reftable with sha256, an unborn branch, a project path through a symlink, a subfolder.
5. A missing object without the partial-clone settings is `fatal: unable to read <id>`, exit 128, and git asks no remote.
6. A sha256 or reftable repository read without its `extensions.*` key fails with an error; it is never read wrongly.
7. Keys that change what the reads above answer: `core.fileMode`, `core.symlinks`, `core.autocrlf`, `core.quotePath`, `core.excludesFile`, `core.attributesFile`, `core.abbrev`, `status.showUntrackedFiles`, `diff.renames`. Copied, each gives git's own answer again. `core.eol`, `core.ignoreCase`, `core.precomposeUnicode`, `core.trustctime`, `core.checkStat` and `status.renames` decide it on other file systems or contents.
8. `git config --local --includes --null --list` gives the values of included files too, `key\nvalue\0`, or `key\0` for a key without a value. It fails in a repository with an extension git does not know, one that belongs to somebody else, and one whose config is broken or missing. `git rev-parse --git-dir` then states the reason. Keys of `config.worktree` come only with `--worktree`, which fails when the file is missing.
9. A value in double quotes with backslash, quote, newline and tab escaped comes back unchanged from git's parser, for every byte tried (15 values).
10. `noop`, `noop-v1`, `preciousObjects`, `relativeWorktrees` and `submodulePathConfig` can be left out without changing an answer.
11. With each config key that `git help -c` lists (977) set to a command, in three spellings, `worktree list`, `rev-parse`, `config`, `remote`, `remote get-url` and `symbolic-ref` started no program (32,430 runs on 2.53.0). With all keys that take a command set at once, the same holds on 2.39.2, 2.43.0, 2.47.3, 2.54.1 and 2.56.1.
12. With no repository there, git's message through an empty folder of this kind is the same as without one ("not a git repository (or any ..."), and a folder laid out as a bare repository is refused as today.
13. A filter from the user's own configuration (git-lfs 3.4.1) works through the folder and gives git's own status. What such a filter writes into the common directory goes into the folder and is deleted with it.
14. Cost on a busy machine, median: the `git config` start 3.7 ms, making and deleting the folder under 1 ms, `status` in a small worktree 5.8 ms.
</design_facts>

<where_git_is_started>
| Place | What it asks | From now on |
|-------|--------------|-------------|
| git_ops: `load_git_log`, `load_commit_detail`, `load_diff_stat` (Git tab) | the project | the folder (Task 1) |
| git_ops: `log_subjects`, `head_sha`, `current_branch`, `is_dirty`, `working_tree_stat`, `planning_dir_gitignored`, the two `for-each-ref` of `push_refspecs`; driverctl/store.rs `git_base` | the project | the folder (Task 1) |
| git_ops: `commits_ahead`, `dirty_count`, `worktree_log_subjects`, asked by agents/worktrees.rs, fixers.rs and unmerged.rs | an agent worktree | the folder (Task 1) |
| git_ops: `worktree_list_porcelain`; `git_dir_pair` (registry.rs); `config` and `remote` in `push_refspecs`; the read of the settings | the repository itself | keeps the real one, starts nothing (proof in Task 1) |
| push.rs: `head_branch`, `branch_is_absent`, `current_branch_and_sha`; one-offs: `for-each-ref`, `merge-base`, `rev-list`, `ls-files`, `cat-file`, `rev-parse` of a commit, every `diff` | the project | the folder (Task 3) |
| push.rs `checkout_push_url` and resolve.rs `merge_identity` (`config`); land.rs `branches_in_use` (`worktree list`, `rev-parse --git-common-dir`); `check-ref-format` | the repository itself | keeps the real one, starts nothing (proof in Task 3) |
| one-offs: the clone of the project | copies objects and refs; the settings are the new clone's | unchanged (proof in Task 3) |
| landing and removal of a one-off: `fetch` into the project, `update-ref`, `branch -m`, the merge and the `status` directly before it | steps of the owner's own git in his project, with his project's settings by design; not reads for display | unchanged, not in this set |
| `git_in_clone`; the mirror, its history and its remote; the fetch from the checkout into the mirror | a run's clone and the launcher's own repository | unchanged: host configuration off, behind the planted-file check |
| home.rs `git_config_value` (from `/`), project_creator.rs `git init` | no project data | unchanged |
</where_git_is_started>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Every read in git_ops goes through a folder the program made (G1, G2, G5)</name>
  <files>tests/git_reads.rs, tests/common/mod.rs, src/state_reader/git_host_dir.rs, src/state_reader/git_ops.rs, src/state_reader/mod.rs, src/launcher/process.rs, tests/async_blocking_guard.rs, tests/spawn_seam_guard.rs</files>
  <read_first>src/state_reader/git_ops.rs, src/launcher/sandbox.rs (guard_binds_for), tests/launcher_live_isolation.rs (bwrap_runs_here)</read_first>
  <behavior>
    - One table of cases, one row per repository layout, each with a neutral label. Two tests run it. `project_reads_use_our_settings_in_the_sandbox` prepares each row under real bwrap with the binds of `guard_binds_for` and is `#[ignore]`d with the reason "needs a working bwrap". `project_reads_use_our_settings` prepares the same rows directly and belongs to the default suite.
    - Each row, in the same test: the preparation reports that it ran; the control (plain git in the same repository) makes the marker where the row's layout lets it; the marker is removed; then `registry::add_project`, `agents::scan_project_with`, `load_git_log` with and without the `.planning` filter and `load_commit_detail` for every listed commit run and leave no marker, and the log still has the expected commits or a named error. A test in which no control made the marker fails, and so does a row whose preparation did not report.
    - `questions_to_the_real_repository_start_no_program` (unit test in git_ops): one repository whose config sets every config key that takes a command to the marker command. Every `RepositoryQuestion` runs without a marker. The control in the same test is a plain `git status` there, which makes it.
    - After the reads no folder of ours is left in the temporary directory.
    - The settings are asked once while the config bytes stay the same (`Arc::ptr_eq` of two lookups), again after a change, and every time when the config mentions an include.
    - The existing test `worktree_reads_are_pinned_and_project_reads_keep_gits_ownership_check` now asserts for both builders: `GIT_COMMON_DIR` is a folder outside the project whose config has only listed keys, `GIT_OBJECT_DIRECTORY` is the project's objects, `GIT_DIR` and `GIT_WORK_TREE` as before.
  </behavior>
  <action>
Tests first. Write tests/git_reads.rs with the table and both tests, run them on the code before the change and note in the SUMMARY which tests failed there. Every test runs in a process of its own environment: tests/common/mod.rs gets a helper that runs the calling test again through `current_exe` with `--exact` and with HOME, the four XDG_* folders, CLAUDE_CONFIG_DIR and TMPDIR in a temporary folder and `GIT_CONFIG_NOSYSTEM=1` (state_reader_test.rs shows the pattern). The marker command only creates a file in that temporary folder. No network, no real remote.

New module src/state_reader/git_host_dir.rs. It starts no process itself; it asks git through git_ops, so the spawn allowlist stays as it is.
- `HostGitDir` holds a `tempfile::TempDir` (prefix `gsd-meta-manager-git-`) and the path of the repository's objects. Making one: empty `refs/` and `objects/`, `info/`, the config, and copies of `shallow`, `info/exclude`, `info/attributes` and `info/grafts` where they exist. Copy bytes, through `open_regular_file` and with a cap of 1 MiB. Only "not found" counts as absent; every other error, and a file above the cap, is an error that names the file. The folder is made per read, so nothing in it can be stale or shared, and it goes when the read is done.
- `COPIED_KEYS`, compared without regard to case: `core.repositoryFormatVersion`, `extensions.objectFormat`, `extensions.refStorage`, `core.fileMode`, `core.symlinks`, `core.ignoreCase`, `core.precomposeUnicode`, `core.trustctime`, `core.checkStat`, `core.autocrlf`, `core.eol`, `core.quotePath`, `core.abbrev`, `core.excludesFile`, `core.attributesFile`, `status.showUntrackedFiles`, `status.renames`, `diff.renames`. The doc comment gives the rule: a key is on the list when it is plain data and changes an answer shown to the user; a key that can name a program, a remote or another config file is never on it. The three keys of the format take only values made of letters and digits; anything else is a named error.
- Write the values quoted as in design fact 9 and test the round trip through `git config --file`.
- `Settings` (config text as bytes, plus what Task 2 needs) comes from `git config --local --includes --null --list` in the project, and from the `--worktree` scope as well when `extensions.worktreeConfig` is on and `config.worktree` exists. When that fails, the error is git's own reason from `rev-parse --git-dir`, else the one `config` printed.
- Cache the `Settings` in the process per repository, keyed by the full bytes of `config` and `config.worktree`: read the bytes, ask git, read them again, keep the answer only when they are the same. Bytes that contain `include` in any case are never cached, because another file decides too.

git_ops.rs:
- Two kinds of commands and no third. A read is a struct with the `Command` and the `HostGitDir` that has to outlive it. A question to the real repository is a variant of the closed enum `RepositoryQuestion`: the worktree listing with and without `-z`, the git directory and common directory, one config value, all values of a key, the remotes, the URL of a remote, the settings of a scope. Nothing else can be asked there. `git_read_command` stays the one place that starts git and keeps its flags.
- `git_project_command` and `git_worktree_command` set `GIT_COMMON_DIR` to the folder and `GIT_OBJECT_DIRECTORY` to `<common>/objects`. The checks that `git_worktree_command` makes before it runs git stay, and so do their tests.
- For a `.git` that is a file, find the common directory as `project_common_dir` does, without its rule about places inside the project: that rule stays for worktree reads. A pointer that cannot be read or followed is a named error.
- Where `nearest_dot_git` finds nothing, git still runs, with an empty folder (design fact 12), so git's own messages stay and no git ever runs without a folder. In `nearest_dot_git` only "not found" and "not a directory" mean that there is no `.git`; any other error is an error.
- `git_read_command` removes the variables that select a repository from the environment before it sets its own. Move the list `GIT_REPO_ENV` from launcher/process.rs to git_ops.rs and import it there.
- The async loaders make the read on a thread of `spawn_detached` and get it through a oneshot channel, because quitting does not wait for work that only reads; git itself runs through tokio as today, and the folder is held until its output is there. A read that could not be made is the loader's error.
- Git runs with `core.hooksPath` and the other flags of `GIT_HARDENING` as before.

Put the new blocking helper into `BLOCKING_HELPERS` of tests/async_blocking_guard.rs and update the reason texts of tests/spawn_seam_guard.rs where they name a function that has a new name. Correct the doc comments in git_ops.rs that describe `GIT_COMMON_DIR` as the project's own.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test git_reads -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test git_reads -- --ignored --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib git_ -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test agents_scan --test spawn_seam_guard --test async_blocking_guard -- --test-threads=4</automated>
    <!-- [HEAD=no test target named git_reads EXPECT both tests of the table pass, and the --ignored run reports 1 or more passed] -->
  </verify>
  <done>Both tests of the table failed on the code before the change and pass now, with every control seen. The questions to the real repository are a closed list, and the test over the whole list passes with its control. All existing tests of git_ops and agents_scan pass; the only changed assertion is the one about `GIT_COMMON_DIR`, and it asserts more than before.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: What cannot be answered is unknown or a named error (G3, G4)</name>
  <files>src/state_reader/git_host_dir.rs, src/state_reader/git_ops.rs, src/agents/worktrees.rs, src/agents/fixers.rs, src/agents/mod.rs, src/ui/screens/detail.rs, src/ui/screens/mod.rs, tests/git_reads.rs</files>
  <behavior>
    - `reads_give_gits_own_answers_in_every_layout`: a table over the layouts of design fact 4, each compared with plain git for the log, the change count, the commits ahead and the diff stat. sha256 and reftable are rows. A git that cannot make a layout is reported by name in the output, and the test fails when sha256 is among them.
    - A row per key of `COPIED_KEYS` that changes an answer on this platform: with the key in the project's config the answer equals git's, and it differs from the answer without the key.
    - A clone made with `--filter=blob:none` from a local bare repository: the log lists all commits; the detail of a commit whose file is missing is an error that names the partial clone and the object; no new file is in its object directory afterwards. The same for a treeless clone with the `.planning` filter.
    - A project whose own config defines a filter: `dirty_count` and `is_dirty` are `None`, the Agents tab and the plan hint show `~?`, and the commits ahead and the log are still there. With the same filter in the user's own configuration instead, the count is git's.
    - An extension that is not known, a missing config file, a config that git cannot parse, and `info/exclude` that is not a regular file: each a named error in the Git tab and `?` in the counts.
    - The refusal for Windows, called with the platform as an argument, gives its message; on the other platforms there is none.
  </behavior>
  <action>
In `Settings`, keep three facts from the same config answer: the name of a filter the project's own config defines (any `filter.<name>.*` key), whether it is a partial clone (`extensions.partialClone`, or a true `remote.<name>.promisor`), and the first extension that is neither copied nor on the list of extensions that may be left out: the five of design fact 10, `partialClone` and `worktreeConfig`. Such an extension refuses every read of that repository with a message that names it.

A partial clone: the settings that make git fetch are not on the list, so a missing object ends the command. Put "the project is a partial clone; objects it lacks are not fetched: " in front of git's reason in the errors of the Git tab.

A filter of the project's own: it is not run, so git cannot say whether such a file changed. Every answer that compares files with the index is then unknown: `dirty_count`, `is_dirty` and `working_tree_stat`. `working_tree_stat` returns `Option<WorkingTreeStat>`: `None` for a read that failed or is unknown, and the empty value only where there is no repository or no commit. That is a change of the public API; name it in the SUMMARY. Do not guess from the names of the attributes and do not run the filter.

No failed read may become zero further on:
- `log_subjects` and `worktree_log_subjects` return `Option<Vec<String>>`, `None` for a failed or refused read. In `fixers::estimate`, a missing answer of a counted fixer or of the main worktree leaves `fixed` at `None`, which the ladder already draws without a count. A fixer without an answer gives no vote for the phase. `commit_subjects` passes the `Option` on.
- `UnmergedHint::from_item` draws ` ~?` for an unknown count and keeps leaving out a known zero.
- `planning_dir_gitignored` returns `Option<bool>`: git's exit 0 is ignored, every other exit is not ignored, as upstream decides, and `None` is a git that could not be asked. The probe then sends nothing, so the cache keeps `None` and the Project view shows no rung.

Windows: one check at the head of `HostGitDir` refuses there. The message says that a project's git data is not read on Windows, because this has not been tested there. Use `cfg!(windows)` as the argument of a small function, so the code compiles and is tested on every platform and no lint for dead code fires on the Windows target. The questions to the real repository keep working there. There is no fallback to the project's own settings on any path: a read that gets no folder does not run git.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test git_reads -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib git_ -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib agents:: -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib ui::screens::detail -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test agents_scan --test agents_fixers --test agents_unmerged -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo check --locked --target x86_64-pc-windows-gnu --all-targets</automated>
    <!-- [HEAD=no test target named git_reads; EXPECT every command exits 0] -->
  </verify>
  <done>Every layout gives git's own answers. Partial clones, filters of the project, unknown extensions, unreadable files and Windows each give `?` or an error that names the cause, and a test for each failed before the change or, where the old code has no such path, asserts the message. No caller turns a failed read into zero, clean or an empty list.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: The launcher and the one-offs read the project the same way, and the docs say so (G1, G2)</name>
  <files>src/launcher/push.rs, src/state_reader/git_host_dir.rs, tests/git_reads.rs, tests/spawn_seam_guard.rs, docs/ARCHITECTURE.md, docs/DRIVER-SANDBOX.md, docs/TESTING.md, README.md</files>
  <behavior>
    - `launcher_reads_of_a_project_use_the_folder` (push.rs): in the repository of `questions_to_the_real_repository_start_no_program`, every subcommand of `PROJECT_READS` runs through `git_in` and leaves no marker, also when it needs an object the repository lacks: then it is a failed run with git's reason. The control makes the marker.
    - `launcher_questions_to_the_real_repository_start_no_program` (push.rs): the same repository, for `config --get`, `worktree list`, `rev-parse --git-common-dir`, `check-ref-format` and the clone of the project, with the control in the same test.
    - `oneoff::land::merge_diff` in a partial clone that lacks a file of the merge gives an error that names the missing object and fetches nothing (tests/git_reads.rs).
    - A read whose folder cannot be made is a failed `GitRun` with the reason in `last_error`, and git does not run.
    - A call with `git_in_clone`, `git_mirror` or `git_mirror_only` has the environment it had before.
  </behavior>
  <action>
In src/launcher/push.rs the lookup sits in `git_call`, the one builder of every launcher git, so a caller in src/oneoff/ needs no change and a new one is covered. For arguments that start with `-C <dir>`, with the host's configuration on (no `more_env`), take the first word after the global options as the subcommand. If it is in `PROJECT_READS`, make the `HostGitDir` of `<dir>` and add its two variables to the environment.
- `PROJECT_READS`: `merge-base`, `rev-list`, `diff`, `ls-files`, `cat-file`, `for-each-ref`, `symbolic-ref`, `log`, `show`, and `rev-parse` unless it asks for `--git-dir`, `--git-common-dir` or `--show-toplevel`.
- `status` is not on the list. Its only callers are the landings of a one-off, directly before the owner's own merge, which applies the settings of the project as well. The comment says that.
- The folder has to live until git has ended, so `git_call` returns it next to the arguments, and `git_with_env`, `git_capped` and `git_files` hold it. The process helpers take string values: a path that is not UTF-8 is a failed run that says so. Do not change the signatures in src/launcher/process.rs.
- A folder that cannot be made gives the failed run of the behavior list, in all three shapes.
- Correct the comment of `git_in_clone`: the user's own project does not get missing objects on demand any more either.

Guard: `every_host_git_call_goes_through_a_hardened_builder` keeps its table. Add a test there that src/state_reader and src/launcher set `GIT_COMMON_DIR` in no production function other than those that take it from `HostGitDir`, with a planted counterexample as its control, like the other scans of that file.

Performance: measure `scan_project_with` on a throwaway project with ten agent worktrees, median of 50 scans, before the first commit of this plan and after the last one, both built the same way, and put both numbers and the number of git starts per scan into the SUMMARY. The number of starts may grow by one for the first scan and by none after it. If the median grows by more than a quarter, say where the time goes and reduce it before finishing.

Docs, saying only what holds now:
- docs/ARCHITECTURE.md: `git_host_dir.rs` in the directory listing, and a short paragraph beside the description of state reading: which reads use the folder, which four commands ask the real repository, what is copied, and that the folder is in the temporary directory for the length of one read.
- docs/DRIVER-SANDBOX.md: extend the paragraph on the counts of agent worktrees. The dashboard's git reads use the user's and the program's settings and a fixed list of plain-data keys of the project. A filter that only the project's config defines is not run, so the change count is `~?`; defining it in the user's own git configuration instead gives the count back. A partial clone gets an error for a commit whose objects are not there; `git show <commit>` in a shell fetches them.
- docs/TESTING.md: `git_reads.rs` in the table of integration tests, and its ignored test in the list of tests that need bwrap.
- README.md, platform support: on Windows the Git tab and the commit and change counts of agent worktrees are unavailable.

Remove nothing from the docs that still holds.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib launcher::push -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --lib oneoff:: -- --test-threads=4 && CARGO_BUILD_JOBS=3 rtk bypass cargo test --locked --test git_reads --test launcher_push --test oneoff_e2e --test spawn_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard --test oneoff_runtime_seam_guard -- --test-threads=4 && cargo fmt --check && heavy cargo clippy --locked --all-targets -- -D warnings</automated>
    <!-- [HEAD=no test target named git_reads; EXPECT every command exits 0] -->
  </verify>
  <done>Every row of the table "where git is started" holds as written: a read of the project uses the folder, a question to the real repository is covered by a proof with a control, and the rest is unchanged. The scan's numbers before and after are in the SUMMARY. The docs describe the present state.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | What holds |
|----------|------------|
| a project's git configuration -> git started by the program for a read | only listed plain-data keys are copied, with checked or quoted values |
| a project's git configuration -> the four commands that ask the real repository | they start no program, proved for each |
| files in a project's git directory -> the folder of a read | regular files below a size cap are copied; anything else is an error |
| the folder of a read -> other users and sandboxed runs | made with mode 0700 in the user's temporary directory, used once, then deleted |
| a partial clone -> its remote | reads make no connection |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-rfe-01 | E | project and worktree reads in git_ops | high | mitigate | settings come from `HostGitDir`; table test over the repository layouts of the test table with controls (Task 1) |
| T-rfe-02 | E | questions to the real repository | high | mitigate | closed enum `RepositoryQuestion`; one test over all of it with a control (Task 1) |
| T-rfe-03 | E | launcher and one-off reads of the project | high | mitigate | lookup in the one builder `git_call`; tests with controls (Task 3) |
| T-rfe-04 | T | values copied into the config of the folder | medium | mitigate | fixed key list, format values of letters and digits only, git's own quoting, round-trip test (Task 1) |
| T-rfe-05 | I | reads of a partial clone | medium | mitigate | the keys that name a remote are not copied; a missing object is an error (Task 2) |
| T-rfe-06 | R | counts and logs that could not be read | medium | mitigate | `Option` and named errors up to the screen (Task 2) |
| T-rfe-07 | D | large or special files among the copied ones | low | mitigate | non-blocking open, regular files only, 1 MiB cap, time limit on the settings read (Task 1) |
| T-rfe-08 | T | a platform on which this was not tested | medium | mitigate | refused with a message, no other way to read (Task 2) |

No package is added.
</threat_model>

<verification>
- The tests of the table are seen failing on the commit the task prompt names and passing afterwards, also with `--ignored` under bwrap. The SUMMARY lists them by name.
- All tests that existed before pass. None is dropped, ignored or loosened.
- Guard tests: spawn_seam_guard, async_blocking_guard, ui_thread_blocking_guard, late_answer_guard, oneoff_runtime_seam_guard.
- `cargo fmt --check`, one `heavy cargo clippy --locked --all-targets -- -D warnings`, and `cargo check` for x86_64-pc-windows-gnu and aarch64-apple-darwin where the target builds on this machine; where it does not, the SUMMARY says so.
- Nothing written into the repository describes more than what holds now: read the whole diff, the commit messages and the SUMMARY once for that before finishing.
</verification>

<success_criteria>
- Each row of "where git is started" holds and has a test or a named reason why nothing changed.
- No git that reads a project runs without a folder of ours, except for the closed list of questions.
- sha256 and reftable are read and tested. Windows, unknown extensions and unreadable files are refused with a message.
- Partial clones and filters of the project give a named error or `~?`.
- One commit or more per name (G1 to G5), with "set 5 G<n>" in the body.
</success_criteria>

<output>
Create `261226-rfe-SUMMARY.md` in this item's folder when done. Do not commit it.
</output>
