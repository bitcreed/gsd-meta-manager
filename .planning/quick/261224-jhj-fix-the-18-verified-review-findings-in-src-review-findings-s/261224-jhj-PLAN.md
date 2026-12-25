---
quick_id: 261224-jhj
mode: quick-batch
phase: quick-261224-jhj
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/action.rs
  - src/agents/processes.rs
  - src/app.rs
  - src/cli_targets.rs
  - src/config.rs
  - src/driver_cli.rs
  - src/inbox_cli.rs
  - src/main.rs
  - src/project_creator.rs
  - src/registry.rs
  - src/session_detector.rs
  - src/status_cli.rs
  - src/task_cli.rs
  - src/ui/screens/create_project.rs
  - src/ui/screens/text_prompt.rs
  - tests/common/pty.rs
  - tests/launch_target_cli.rs
  - tests/quit.rs
  - tests/spawn_seam_guard.rs
  - tests/status_cli.rs
  - tests/ui_thread_blocking_guard.rs
  - docs/CONFIGURATION.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F6: a folder that is registered cannot be registered again under another alias, by the CLI or by the TUI, and the refusal names the alias it has."
    - "F1, F2: a project that cannot be registered is refused before a hook or git runs, and a failed `git init` says what git said."
    - "F3, F4: Tab completes folders only, says how many match, and works for a relative name without a slash."
    - "F5: a repository whose git folder happens to lie below a folder called `worktrees` can be added and is never pruned."
    - "F7: on Linux a session poll starts no process; it reads the process list once."
    - "F8, F9: `status --json` lists no Codex helper commands as sessions, and `tty` is a terminal name or null."
    - "F10: `status` and `inbox` read several projects at a time and print them in the same order as before."
    - "F11, F18: `task stop` exits 1 while a landing still runs, and `task send` and `task budget` say what state the run is in."
    - "F16, F17: a task summary never panics on an odd sha, and its diff command can be pasted when the path has a space."
  artifacts:
    - path: src/registry.rs
      provides: "One lookup of the alias of a folder, and the refusal of a second alias"
      contains: "pub fn alias_of_root"
    - path: src/project_creator.rs
      provides: "One rule from a project name to its alias, and the path completion"
      contains: "fn alias_for"
    - path: src/session_detector.rs
      provides: "One pass over the process list for all program names"
      contains: "fn pids_named"
    - path: src/cli_targets.rs
      provides: "Parallel reading of the requested projects in output order"
      contains: "fn map_slots"
    - path: src/config.rs
      provides: "The egress list of an alias, with the config path in its error"
      contains: "fn egress_allowlist_for"
  key_links:
    - from: src/main.rs
      to: src/registry.rs
      via: "the add arm asks alias_of_root before it judges the alias as taken"
    - from: src/project_creator.rs
      to: src/registry.rs
      via: "create_project refuses a registered folder through alias_of_root before the first hook"
    - from: src/status_cli.rs
      to: src/cli_targets.rs
      via: "run reads its projects through map_slots, as inbox_cli does"
    - from: tests/common/pty.rs
      to: src/session_detector.rs
      via: "GSDMM_PROC_DIR points the pid listing at an empty folder"
---

<objective>
Fix the 18 verified review findings on the registry, the create flow, session detection and the CLI verbs (review findings set 06): 11 Minor, 7 Nits.

Purpose: one folder is one project, a refusal comes before anything has run, a session list shows sessions only, and an exit code tells the truth.
Output: a registry that knows a folder's alias, a create flow with typed input, a session poll without processes, and corrected task verbs.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | the create flow runs for names that cannot be registered | 1 |
| F2 | Minor | a failed `git init` gives no reason | 1 |
| F3 | Minor | path completion offers files, hides how many match and lists children too early | 1 |
| F4 | Minor | completion of a relative name without a slash finds nothing | 1 |
| F5 | Minor | a repository is taken for a linked worktree because of a folder name | 1 |
| F6 | Minor | one folder can be registered under two aliases | 1 |
| F7 | Minor | each poll walks the process table twice through `pgrep` | 2 |
| F8 | Minor | Codex subcommands without a TUI are listed as sessions | 2 |
| F9 | Minor | `tty` of a Claude session can be a pipe or `null` device | 2 |
| F10 | Minor | `status` and `inbox` read the projects one after the other | 2 |
| F11 | Minor | `task stop` exits 0 for a landing that is still running | 3 |
| F12 | Nit | registry docs tell their own history | 1 |
| F13 | Nit | a test message counts five subjects where there are four | 1 |
| F14 | Nit | the session id is also looked for behind `--` | 2 |
| F15 | Nit | the egress lookup is written out in every verb | 3 |
| F16 | Nit | a sha is cut by bytes | 3 |
| F17 | Nit | the diff command does not quote the path | 3 |
| F18 | Nit | `not live` is said of runs that are preparing or unreadable | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/project_creator.rs
@src/cli_targets.rs
@src/status_cli.rs
@src/inbox_cli.rs

`src/app.rs` has 11,500 lines, `src/registry.rs` 3,400, `src/session_detector.rs` 2,400, `src/task_cli.rs` 1,100. Read them by function with grep and a line range, never whole.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261224-09b` covers a part of F1: the name field of Create already judges the alias that follows from the name. It also moves the Tab key of Add and Create into `src/ui/screens/text_prompt.rs`, together with `edit_text`, and lets the `done` closure of `update_registry` return a `ScreenAction`. If text_prompt.rs does not exist, do the Tab part of F3 in create_project.rs and say so.
- `261223-oai` changes `list_pending` to a `PendingTodos` value and touches task_cli.rs, inbox_cli.rs and docs. `261223-oah` changes `multiplexer/mod.rs`; `terminal_name` stays.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhh` owns the `FileChanged` handler, also for two aliases of one folder in an old config, and the four egress lookups in app.rs. Do not touch either. It also adds `selected: Option<String>` to `Action::CreateProjectResult` and changes the `done` closure of its handler. In that arm change only what the alias type needs.
- `261224-jhi` adds a field for unknown keys to `Config` and `HooksConfig`, and changes one struct literal in the tests of project_creator.rs.
- `261224-jho` works on the popup of create_project.rs: status line, existing folder, empty path.
- `261224-jhk` owns `src/agents/worktrees.rs`. Here only a comment in `src/agents/processes.rs` changes.
- `261224-jhg` changes `DriverNewRunChecked` in action.rs and app.rs. `261224-jhf` adds a test to tests/status_cli.rs.
</sibling_items>

<planner_findings>
Checked at 73942a76 by reading. All 18 findings apply there, F1 and F11 only in part. Where the code differs from the review's text:

1. F1: after `261224-09b` three things are left. The rule from name to alias is written three times (once in `create_project_within`, twice in create_project.rs), the result travels as a plain string that app.rs has to judge again, and a folder that is already registered is refused only after the hooks and git have run.
2. F2: hooks get no such reason on purpose. Their output can hold a secret, and docs/CONFIGURATION.md says so.
3. F2: `git init` in a folder that holds a regular file named `.git` ends with 128 and `fatal: invalid gitfile format: <absolute path>/.git` on stderr, the path unescaped. That gives a test without a fake git.
4. F5: a linked worktree's admin folder has a `commondir` file and no `objects` folder. A whole repository has `objects`. An admin folder that is gone has neither, and the layout rule must keep working for it (`an_admin_dir_without_commondir_or_already_pruned_still_names_the_main`).
5. F6: `add_project_with_duplicate_alias_returns_error` in tests/registry_test.rs adds the same folder under the same alias and expects `Alias already exists`. That check stays the first one.
6. F6: main.rs loads the config again and prunes it before the check, so the lookup has to run on that config.
7. F7: the order of the pids changes from that of `pgrep` to ascending. Nothing depends on it; the lists are matched by pid and folder.
8. F7: the terminal tests hide the user's real sessions with a fake `pgrep` on PATH, and one test of tests/quit.rs hangs in it. Without `pgrep` they need another seam, see the decisions.
9. F9: `multiplexer::terminal_name` already answers this question, and more strictly (`pts/` needs a number).
10. F10: `detect_sessions` runs once per call, not per project. It stays where it is.
11. F11: an earlier batch already split `LandingFinished` off (exit 0). A pause of a landing must stay exit 0: `pausing_a_resolver_lands_nothing_even_when_it_resolves` in tests/oneoff_e2e.rs pauses with `--wait-secs 0` and expects it.
12. F12: docs of `src/text.rs` refer to the rule that `Alias` has no `Display`. That sentence stays in registry.rs.
13. F17: `launch_target::shell_word` escapes and quotes already, and main.rs uses it for the same purpose.
14. F18: tests/oneoff_e2e.rs expects `not live` for a finished run.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F6: a config that already holds two aliases for one folder is left as it is and keeps working. Only a new second alias is refused; the refusal names the alphabetically first one.
- F7: outside Linux `pgrep` stays, with its time limit. On Linux the listing has no limit of its own, like every other read of `/proc` in the same poll.
- F7: `GSDMM_PROC_DIR` names a folder that is listed instead of `/proc`. It applies to the pid listing only, all facts about a pid still come from `/proc`. It is documented as "Tests only", like the `GSDMM_ONEOFF_*` limits.
- F8: `exec`, `e`, `app-server`, `exec-server`, `mcp` and `mcp-server` are refused at any position, as today. The added names are common words, so they count only directly after `codex`.
- F10: four readers at a time, fewer when there are fewer projects.
- F11: stop and kill of a landing that has not ended within the wait exit 1, as they do for a run. Pause does not wait for the end and stays 0.
- These changes touch the public API of a published crate (`Action::CreateProjectResult`, `create_project`, `tab_complete_path`); note them for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects. Never start the app or the CLI without a `--config` in a temp folder.
- Text from outside this build (names, paths, git's stderr, shas) reaches the terminal only through `render_for_terminal`, `terminal_capped` or `shell_word`.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch STATE.md, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Invoke no GSD command.
- Never use pkill or killall, never restart a live service, never print the value of a secret.
- If a call is answered with "Denied via ClaudeAR", wait two minutes and retry the same call, up to three times. Then stop and report. Never work around a refusal.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: One folder is one project, from the CLI to the registry; the create flow refuses early (F6, F5, F1, F2, F3, F4, F12, F13)</name>
  <files>src/registry.rs, src/cli_targets.rs, src/main.rs, src/project_creator.rs, src/action.rs, src/app.rs, src/ui/screens/create_project.rs, src/ui/screens/text_prompt.rs, tests/launch_target_cli.rs, tests/ui_thread_blocking_guard.rs, docs/CONFIGURATION.md</files>
  <behavior>
    Tracer, first and alone, in tests/launch_target_cli.rs with the real binary:
    - `a_registered_folder_is_refused_under_another_alias`: `add <folder>`, then `add <folder> other` exits 1 with `Error: this project is already registered as 'demo'`; the same through a symlink to the folder; config.json still holds one entry. A folder registered as `demo-2` while another one is `demo` is refused with `demo-2`. A config written with two aliases for one folder names the alphabetically first. Fails today with exit 0.
    In registry.rs:
    - both `add_project` and `add_project_unchecked` refuse a second alias, also through a symlink, and the config is unchanged. A control character in the stored alias arrives escaped. Fails today.
    - `a_repository_below_a_folder_called_worktrees_is_not_linked`: a gitfile to `.git/modules/worktrees/foo` that holds `HEAD` and `objects/`, and one to a separate git folder `store/worktrees/foo` with the same content. Both register and survive the prune. Fails today. The two existing tests with a pruned and a `commondir`-less admin folder stay green.
    In project_creator.rs and create_project.rs:
    - `alias_for`: `My App` gives `my-app`; a name that cannot be an alias gives the refusal of `Alias::new`.
    - `a_registered_folder_is_refused_before_the_first_hook`: with a `pre_create` hook that writes a file, the creation fails with the alias in its text and the file does not exist. Fails today.
    - `a_failed_git_init_says_why`: planner finding 3, in a folder whose name holds U+202E. The error chain starts with `git init failed: exit status: 128: fatal: ` and holds no raw U+202E. Fails today.
    - a failing hook that writes to stderr still shows none of it.
    - completion: a file is never offered; one match ends with a slash; several matches give the common prefix and their true number, also above twenty and with a multi-byte character at the point where they differ; a folder without its slash completes to itself with a slash, and its children come only after that; a symlink to a folder counts as a folder. Most of these fail today.
    - the pure split of F4: `foo` searches `.` and yields `foobar/`, not `./foobar/`; `a/b` searches `a/`; `/x` searches `/`; an ending slash gives an empty prefix. Fails today.
    - Tab in Add and Create: a completion replaces the field, and `3 matches` shows only when there is more than one.
  </behavior>
  <action>
Start with the tracer: test, then registry and main.rs, then commit it. The rest builds on it.

F6: move `alias_of_root` from cli_targets.rs to registry.rs as a public function, unchanged in what it answers (canonical comparison, smallest alias), and use it in cli_targets.rs from there (cli_targets.rs belongs to the binary, registry.rs to the library). `add_project` checks in this order: alias taken, path exists, linked worktree, folder already registered, `.planning/`. `add_project_unchecked` gets the same check after the linked worktree one. Both compare the canonical form of the given path and refuse with a text that names the alias, escaped. In the add arm of main.rs ask it right after the config was loaded, before the alias is looked up, and print the sentence that tests/launch_target_cli.rs already pins. The path comparison inside the branch for a taken alias then has no case left and goes, with its import if nothing else uses it. Add `alias_of_root(` to `HELPERS` in tests/ui_thread_blocking_guard.rs, because it resolves paths. In docs/CONFIGURATION.md the `add` row says that it also fails when the folder is already registered.

F5: in `classify_worktree`, after the `commondir` check and before the layout rule, a git folder that holds a directory `objects` is a whole repository and `NotLinked`. The doc comment gets one sentence for it. Everything else in the function stays.

F1: `alias_for(name) -> Result<Alias, AliasRefusal>` in project_creator.rs holds the one derivation rule (lower case, spaces to dashes) and the judgment. The name step of create_project.rs calls it, and the later phases carry the `Alias`. `create_project` takes name, alias, path and the `Config`, takes the hooks from that, and before the first hook refuses a folder that `alias_of_root` knows. The hook variable for the alias keeps its value. `Action::CreateProjectResult` carries the `Alias`, so the handler in app.rs loses its own judgment and the message for it. The test `a_create_project_result_that_cannot_be_registered_is_shown` goes, since the type leaves it no case; name it in the SUMMARY. `a_failed_create_project_result_stays_readable_on_the_dashboard` only changes its literal. A failed registration after the creation keeps its message. `create_project_within` stays the function that starts git, because tests/spawn_seam_guard.rs names it.

F2: `run_within` takes an optional file for stderr. Only `git init` passes one, an unnamed `tempfile::tempfile()`; if that cannot be created the reason is left out. On a failure of any kind the last line with text is read back with a small byte limit, cut and escaped by `text::terminal_capped`, and put behind the status. Hooks pass none, and a comment says why.

F3 and F4: `tab_complete_path` returns `Option` of a small struct with the new text and the number of matches. A pure helper splits the expanded text at its last separator into folder text and name prefix; an empty folder text means the current folder for the listing and stays empty in the result. Filter by name before asking whether an entry is a folder, follow symlinks, and skip names that are not UTF-8, since the field could not hold them. One match gives its path and a slash, several give their longest common prefix by characters. There is no upper limit on the count. `~` alone completes to the home folder with its slash. The Tab arm in text_prompt.rs replaces the field when the text differs and shows the count when it is above one.

F12: reduce the docs of `LegacyRegistryKey` and its accessors, of the display impl of `AliasRefusal` and of `remove_project` to the rule that holds today and its one reason, a few lines each. The dated corrections, the quoted compiler output and the plan numbers in these docs go. Keep that `Alias` has no `Display` (planner finding 12). In the remove arm of main.rs delete the sentence that points to the quoted compiler output.

F13: in `a_refusal_never_carries_a_raw_control_or_invisible_character` the message counts four subjects and no longer names `UnrecognizedRuntime`.

Commits: `fix(registry): refuse a second alias for a registered folder`, `fix(registry): …` for F5, `fix(create): …` for F1 and F2, `fix(create): …` for F3 and F4, `docs(registry): …` for F12 and F13.
  </action>
  <verify>
    <automated>heavy cargo test --test launch_target_cli --test registry_test --test registry_worktree_guard</automated>
    <automated>heavy cargo test --lib -- registry:: project_creator:: launch_target:: create_project add_project text_prompt render_escape_guard</automated>
    <automated>heavy cargo test --test ui_thread_blocking_guard --test async_blocking_guard --test spawn_seam_guard</automated>
    <automated>grep -c 'pub fn alias_of_root' src/registry.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'fn alias_of_root' src/cli_targets.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'fn alias_for' src/project_creator.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -cF "replace(' ', \"-\")" src/ui/screens/create_project.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -cF 'truncate(20)' src/project_creator.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'CORRECTION, 2026' src/registry.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'all FIVE subjects' src/registry.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'verbatim compile error' src/main.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>A registered folder is refused under a second alias by the CLI, the Add screen and Create, with the alias it has. A creation that cannot be registered runs no hook. A failed `git init` shows git's own last line, escaped. Tab offers folders only and works without a slash. A repository below a folder called `worktrees` registers and stays.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Sessions from one pass over the process list, real sessions only, and projects read in parallel (F7, F8, F9, F14, F10)</name>
  <files>src/session_detector.rs, src/agents/processes.rs, src/cli_targets.rs, src/status_cli.rs, src/inbox_cli.rs, tests/common/pty.rs, tests/quit.rs, tests/status_cli.rs, tests/spawn_seam_guard.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - `pids_named` on a temp folder laid out like a process list: `claude` for 30 and 12, `codex` for 7 gives `[12, 30]` and `[7]`. A comm of `claude-helper`, a folder with a name that is no number and a pid without a comm are ignored. An empty or missing folder gives `None`; pids without a match give empty lists.
    - `non_interactive_codex_processes_are_refused` grows: `codex review`, `codex login` and the other added names are refused; `codex -p review`, `codex resume review` and `codex -- review` stay interactive. The first group fails today.
    - `session_id_in_cmdline_reads_both_wire_forms_and_no_other_shape` grows: an id behind `--` is not one, before it still is. Fails today.
    - tests/status_cli.rs, Linux only: `a_session_without_a_terminal_has_no_tty`. A program named `claude` with a pipe as stdin and the scratch project as its folder, the listing pointed at a folder that holds this one pid. `status --json` lists exactly this session, with `tty` null. Fails today, because the pipe is reported.
    - `map_slots`, in a new test module of cli_targets.rs (binary crate): the results come in the order of the slots although the first one is the slowest, and two reads are under way at the same time. The second part waits for a message with a time limit, so a serial version fails instead of hanging.
    - tests/quit.rs `a_session_poll_that_hangs_does_not_hold_the_app` keeps its meaning with a pipe in the listing instead of a fake program.
  </behavior>
  <action>
F7: on Linux `pids_named(proc_dir: &Path, names: [&str; N]) -> Option<[Vec<u32>; N]>`, generic over the count, reads the folder once and the `comm` of each numeric entry, compares without the final newline, and returns ascending pids. `None` when the folder cannot be read or holds no pid at all, because a real one always lists this process. `detect_sessions` asks for both programs in one call and builds Claude sessions first, as today. `ProcfsProbe::codex_cwds` asks for Codex only and keeps its limit and the difference between `None` and an empty list. The folder is `/proc`, or the value of `GSDMM_PROC_DIR` when it is set and not empty. The function that runs `pgrep`, its time limit and the `Command` import get `cfg(not(target_os = "linux"))`. Correct the docs that describe the old way: `detect_sessions`, the two program names, `codex_cwds`, the cost bound of `worktree_evidence` in src/agents/processes.rs, and the comment beside session_detector.rs in tests/spawn_seam_guard.rs, whose entry stays because of the other platforms. In tests/common/pty.rs the setup points the app at an empty folder of its scratch home and no longer writes the fake program. The hanging test puts its pipe at `1/comm` below that folder. Add the variable to the table in docs/CONFIGURATION.md as "Tests only".

F8: keep the present list for any position. A second list is compared with the first argument only: `review`, `sandbox`, `remote-control`, `login`, `logout`, `update`, `doctor`, `debug`, `plugin`, `completion`, `features`, `queue`, `archive`, `unarchive`, `delete`, `migrate-rollouts`, `migrate-nfs-db`. The doc comment says why there are two.

F9: `read_tty` returns what `crate::multiplexer::terminal_name` says about the link, so it is a terminal name or `None`. `is_terminal_device` and the filter in `build_codex_session` then have no use and go; carry cases of its test that `terminal_names_are_terminals_only` lacks over to that test. docs/SCRIPTING.md already says string or null.

F14: `session_id_in_cmdline` stops when the element it looks at is `--`. An element that follows an option as its value is still read as that value. One doc sentence.

F10: `map_slots(slots, read) -> Vec<T>` in cli_targets.rs runs the reader for each slot on scoped threads, four at most, which take the next slot from a shared counter. The results come back in slot order, and a panic in a reader reaches the caller. Use it for the reading loops of `status_cli::run` and `inbox_cli::run`. Printing stays after it, in order, and so do the exit codes. `detect_sessions` is called once, where it is now.

Commits: `perf(sessions): …` for F7, `fix(sessions): …` for F8, F9 and F14, `perf(cli): …` for F10.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- session_detector:: agents::processes multiplexer::tests::terminal_names</automated>
    <automated>heavy cargo test --bins -- cli_targets:: status_cli:: inbox_cli::</automated>
    <automated>heavy cargo test --test status_cli --test inbox_cli --test next_cli --test agents_process</automated>
    <automated>heavy cargo test --test quit --test terminal_loss --test spawn_seam_guard --test ui_thread_blocking_guard --test async_blocking_guard</automated>
    <automated>grep -c 'fn pids_named' src/session_detector.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'fn is_terminal_device' src/session_detector.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'pgrep' tests/common/pty.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'GSDMM_PROC_DIR' docs/CONFIGURATION.md # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'map_slots(' src/status_cli.rs src/inbox_cli.rs # each [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>On Linux no poll starts `pgrep`. A Codex helper command and a program without a terminal are no longer shown as a terminal session. `status` and `inbox` give the same output as before for the same projects, read up to four at a time.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Task verbs that say what is true (F11, F15, F16, F17, F18)</name>
  <files>src/task_cli.rs, src/driver_cli.rs, src/config.rs, docs/CONFIGURATION.md</files>
  <behavior>
    task_cli.rs has no test module yet. These tests go into one inside its `mod unix`, in the binary crate. A `RunRecord` can be read from JSON.
    - `stop_answer`: a landing asked to stop or to be killed that has not ended is an error with `(after 10s)` in it; the same landing asked to pause is no error. A stopped run, a run that still runs, a finished landing and a pause that was delivered, refused or not confirmed keep their text and their exit code. The first case fails with today's behavior.
    - the refusal of `send` and `budget`: preparing says that the run is still being prepared and to try again when it runs; unknown says that its state could not be read; every other state that is not running says `not live`. Fails today for the first two.
    - `summary_lines`: a sha of thirteen or more bytes with a multi-byte character across byte 12 gives a line instead of a panic, for the merge sha of a resume, the tracked branch and the landing. Fails today.
    - `summary_lines`: a project at `/srv/My App` gives a diff line with the path in quotes, for a merge and for a fast-forward. A path without special characters looks as before. The first part fails today.
    - config.rs: `egress_allowlist_for` gives the hosts of a project, an empty list for an unknown alias, and `projects.<alias>.` plus the reason for a malformed one.
  </behavior>
  <action>
F11: take the match over the outcome in `stop_main` out into a pure function `stop_answer(&StopOutcome, word, wait_secs) -> Result<String, String>`, where `Ok` is printed to stdout with exit 0 and `Err` to stderr with exit 1. All texts stay, except that `LandingRequested` for stop and kill becomes an error that ends in the same `(after {wait_secs}s)` as an unconfirmed pause. For pause it stays as it is (planner finding 11). An error of the stop call itself is handled as before. In docs/CONFIGURATION.md the paragraph on landings says that stop and kill exit 1 when the landing has not ended within `--wait-secs`.

F15: `Config::egress_allowlist_for(&self, alias: &str) -> Result<Vec<String>, String>` holds the lookup and the text with the config path of the error. Use it in `run_main`, `resume_main` and `land_main` of task_cli.rs and in `launch_main` of driver_cli.rs. The callers keep their own first words and escape the message as they do today, so the output does not change. The lookups in app.rs are not part of this item.

F16: `summary_lines` shortens its three shas with the existing `sha12`.

F17: both diff lines quote the project path with `gsd_meta_manager::launch_target::shell_word` instead of only escaping it.

F18: one function gives the refusal text for a `LiveState` that is not running, and `send_main` and `budget_main` use it with their own first words. The exit code stays 1.

Commits: `fix(task): …` for F11 and F18, `fix(task): …` for F16 and F17, `refactor(cli): …` for F15.
  </action>
  <verify>
    <automated>heavy cargo test --bins -- task_cli driver_cli</automated>
    <automated>heavy cargo test --lib -- config::</automated>
    <automated>heavy cargo test --test oneoff_e2e -- paus stop send budget</automated>
    <automated>grep -c 'driver_egress_allowlist' src/task_cli.rs src/driver_cli.rs # [HEAD=3 and 1 EXPECT==0 each @73942a76]</automated>
    <automated>grep -c 'fn egress_allowlist_for' src/config.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -cF 'len().min(12)' src/task_cli.rs # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'shell_word' src/task_cli.rs # [HEAD=0 EXPECT>=2 @73942a76]</automated>
  </verify>
  <done>A script can trust the exit code of `task stop` for a landing. The verbs name the real state of a run. A malformed egress list is refused with the same text by one lookup for all CLI verbs. A summary survives any sha, and its diff command works for a path with a space.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| file system to registry | folder names, gitfiles and symlinks were not written by this build |
| project name to hooks and registry | the user's text becomes an alias and an environment variable |
| git's stderr to status line | git repeats paths as they are |
| process list to session list | names, arguments and descriptors of foreign processes |
| run record to terminal | shas and paths are printed, and one line is meant to be pasted into a shell |
| registry to sandbox egress | the allowlist decides which hosts an agent run may reach |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhj-01 | E | egress list of the CLI verbs | high | mitigate | one lookup that returns an error on a malformed list; every caller refuses before it starts anything, and an unknown alias gets an empty list (Task 3) |
| T-jhj-02 | T | diff command of a task summary | medium | mitigate | the path goes through `shell_word`, which escapes and quotes (Task 3) |
| T-jhj-03 | T | git's stderr and stored aliases in messages | medium | mitigate | `terminal_capped` and `render_for_terminal`; a test with U+202E, and `render_escape_guard` (Task 1) |
| T-jhj-04 | I | output of a hook | medium | mitigate | only `git init` gets a stderr file; a test shows that a hook's stderr stays out of the message (Task 1) |
| T-jhj-05 | T | a worktree registered as a project of its own | medium | mitigate | only a git folder with its own `objects` is exempt; the tests for admin folders with and without `commondir` stay (Task 1) |
| T-jhj-06 | S | a process that calls itself `claude` or `codex` | low | accept | the name decides today as well, and a session entry gives no rights |
| T-jhj-07 | T | `GSDMM_PROC_DIR` set by accident | low | accept | it changes only which pids are looked at; facts about a pid still come from `/proc` |
| T-jhj-08 | D | many projects read at once | low | mitigate | four readers at most (Task 2) |
| T-jhj-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`. It is the check for the `pgrep` code that Linux no longer compiles. Otherwise read that code for its `cfg` and say so in the SUMMARY.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
</verification>

<success_criteria>
- F1 to F18 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. The part of F1 that `261224-09b` covers is credited to it.
- A config with two aliases for one folder still loads and works.
- Output and exit codes of `status`, `inbox`, `add` and the task verbs are the same as before, except where a finding is about them.
- The `FileChanged` handler and the egress lookups in app.rs are untouched.
</success_criteria>

<output>
Create `261224-jhj-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it.
</output>
