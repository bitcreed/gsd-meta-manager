---
quick_id: 261224-jhi
mode: quick-batch
phase: quick-261224-jhi
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/config.rs
  - src/project_creator.rs
  - src/envelope/policy.rs
  - src/archive.rs
  - src/app.rs
  - src/change_tracker.rs
  - src/cli.rs
  - src/clipboard.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/file_views.rs
  - src/ui/screens/mod.rs
  - tests/ui_thread_blocking_guard.rs
  - docs/ARCHITECTURE.md
  - docs/CONFIGURATION.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15]   # item-local names, no ROADMAP linkage; the policy.rs part of F11 is fixed by 261224-jhl

must_haves:
  truths:
    - "F10: a key this version does not know survives every save of config.json, also at the top level and among the hooks."
    - "F13: a config.json that is a symlink stays one, and the file it points to is updated."
    - "F3, F4: the Milestones tab lists phase folders with a project code and with a letter suffix, in gsd-core's order."
    - "F5: a milestone file that cannot be read says why, like a file in the Files tab."
    - "F14: a pre-release milestone is listed before its release, and the release does not list the pre-release's files."
    - "F6, F7, F8: the change banner is about the registered project, names the most important change of a refresh, and gives an age that includes the time the machine was suspended."
    - "F9, F11, F12: help and docs say what the spend ceiling, the credential key and the concurrency key really do."
  artifacts:
    - path: src/config.rs
      provides: "Unknown keys kept on every level, and a save that follows a symlink"
      contains: "a_symlinked_config_stays_a_link_and_its_target_is_updated"
    - path: src/archive.rs
      provides: "One listing of archive files; phase folders with a project code or a letter suffix"
      contains: "fn list_archive_files"
    - path: src/change_tracker.rs
      provides: "One wall-clock event per project, dropped with its project"
      contains: "fn retain"
  key_links:
    - from: src/app.rs
      to: src/change_tracker.rs
      via: "prune_driver_maps keeps the changes of registered aliases only"
    - from: src/ui/screens/file_views.rs
      to: src/browser.rs
      via: "both file viewers read through read_md_file"
    - from: src/clipboard.rs
      to: src/bounded_output.rs
      via: "copy_with_argv waits with wait_until"
---

<objective>
Fix the 15 verified review findings on the modules directly below `src` (review findings set 04): 13 Minor, 2 Nits.

Purpose: a save never loses what the user has in his config, the Milestones tab shows every archived phase, and the change banner tells the truth.
Output: a tolerant and link-safe config, an archive reader with less code that lists more, a smaller change tracker, and correct texts.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | the list-files-and-sort block is written three times | 2 |
| F2 | Minor | archive helpers and custom-phase numbers that production never uses | 2 |
| F3 | Minor | the Milestones tab lists no phases when `project_code` is set | 2 |
| F4 | Minor | phase folders like `12A-...` are dropped silently | 2 |
| F5 | Minor | `read_archive_file` duplicates `read_md_file` and hides the error | 2 |
| F6 | Minor | changes are kept per alias after the project is gone | 3 |
| F7 | Minor | the banner hides a phase completion behind `1 more plan completed` | 3 |
| F8 | Minor | change ages ignore the time the machine was suspended | 3 |
| F9 | Minor | the help of `--max-budget-usd` reads as a ceiling for the run | 3 |
| F10 | Minor | unknown top-level and hooks keys are deleted on the next save | 1 |
| F11 | Minor | the credential key is documented as isolation, but nothing reads it | 1 |
| F12 | Minor | `driver_max_concurrent` is documented as a cap, but caps nothing | 1 |
| F13 | Minor | `save_config` replaces a symlinked config.json with a file | 1 |
| F14 | Nit | pre-release milestones sort wrongly, and their files show up in the release | 2 |
| F15 | Nit | `copy_with_argv` copies `wait_until` | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/archive.rs
@src/change_tracker.rs
@src/bounded_output.rs

`src/ui/screens/detail.rs` has 45,000 lines, `src/app.rs` 11,500, `src/ui/screens/mod.rs` 4,100. Read them by function with grep and a line range, never whole. `src/config.rs` has 1,600 lines, production code up to `mod tests`.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261224-09f` fixes half of F6: `ChangeTracker::forget(alias)`, called from `forget_project`. In `every_per_alias_map_is_pruned` it moves `change_tracker` to the fields that are only dropped there. It also makes the jobs in file_views.rs check the project path. If `fn forget` is missing in change_tracker.rs, stop and report it.
- `261224-09c` deletes the line number helper of archive.rs and changes the `ArchiveLoaded` handler. Nothing here depends on that.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhl` has a finding that overlaps F11: it removes `namespace` and `credential` from `EnvelopePolicy`. Those two fields, their docs and their assertions in policy.rs belong to it, the docs in config.rs belong to this item. If one side has already written them, keep what is there and correct only what is still wrong.
- `261224-jhh` shortens comments in `prune_driver_maps` and changes other parts of app.rs; `261224-jhg` changes one action there.
- `261224-jhj` works in project_creator.rs; here one struct literal of a test changes.
- `261224-jhs` adds rows to the preferences table in docs/CONFIGURATION.md.
</sibling_items>

<planner_findings>
Checked at 73942a76 by reading. All 15 findings apply there. Where the code differs from the review's text:

1. F3: the general prefix rule strips `ABC-01-setup`, but not a code with a dash of its own (`AUTH-X-01-setup`), which gsd-core allows. `phase_dir_slug` handles that one already, through `project_code` of the config.
2. F4: gsd-core's `comparePhaseNum` orders by integer, then letter (none first), then decimals: 12, 12.1, 12A, 12A.1, 12B, 13. Sorting by integer and label alone would put 12A.1 before 12A.
3. F14: the numeric prefix of each dotted segment is not enough. `v1.0-rc.2` would give 1, 0, 2 and still sort after `v1.0`. The version has to be split at its first dash before the dots are looked at.
4. F12: the review allows dropping the field. Its key then lands in `Preferences::extra` and is written back as it was. Today a save adds the key to every config that lacks it. The key is read nowhere else, and docs/CONFIGURATION.md already says it caps nothing.
5. F12: `Preferences` still must not derive `Default`, because `mouse` is on by default.
6. F13: every writer goes through `save_config`. The TUI's check for outside changes reads the metadata of the target, so it keeps working behind a link.
7. F7: with one event per alias the last write wins, so the order of the checks alone decides.
8. F2: `load_milestone_archive` is used only by the tests in archive.rs, `has_alias` also by one in app.rs.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F12: the typed field is removed, as in planner finding 4. An old config still loads and keeps its value.
- F13: a link whose target does not exist is replaced by a file, as today, because there is nothing to keep.
- F4: the label is the token as the folder writes it (`Phase 12A: Hotfix`). A folder that is only a number stays skipped: gsd-core always writes a slug or a trailing dash.
- F2: `PhaseArchive::number` stays, as the sort key of numeric projects. For a custom phase its doc says that nothing reads it.
- F7: a later refresh replaces the event, also with a less important one. The banner is about the latest refresh that changed something.
- These are changes to the public API of a published crate; note them for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects. Never start the app or the CLI without a `--config` in a temp folder.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never pkill or killall by pattern, never restart live services, never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- planner-discipline-allow: read_archive_file -->
<!-- planner-discipline-allow: parse_phase_dir_with -->
<!-- planner-discipline-allow: driver_max_concurrent -->
<!-- planner-discipline-allow: FIRST_POLL -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F10, F13, F12, F11: a save keeps the user's config as he wrote it</name>
  <files>src/config.rs, src/project_creator.rs, src/envelope/policy.rs, docs/CONFIGURATION.md</files>
  <behavior>
    config.rs, through `update_config` and `save_config` on files in a temp folder:
    - `a_config_written_by_a_newer_binary_keeps_its_unknown_fields_and_its_version` (the tracer), extended: `FUTURE_CONFIG` gets a top-level key with an object as its value and a third hook. After `update_config` has added a project, the saved JSON has both with their values, beside the two keys the test knows today, and version 99. Fails today.
    - `a_symlinked_config_stays_a_link_and_its_target_is_updated`, unix: `linked/config.json` is a relative link to `real/config.json`. After `update_config` has added a project the link is still a link, the real file has the project, and neither folder holds a temp file. The same through a link to a link. Fails today.
    - `a_legacy_concurrency_key_is_written_back_as_it_was`: `driver_max_concurrent` 3 is still 3 after a save, and a config without the key does not get one. The second half fails today.
  </behavior>
  <action>
F10: add `extra: Map<String, Value>` with `#[serde(flatten)]` to `Config` and to `HooksConfig`, each with a short doc that points to `RegisteredProject::extra` for the reason. Set it in `Config::new` and in the `hooks` test helper of project_creator.rs. Update the doc comment of `FUTURE_CONFIG`, which counts its invented keys.

F13: in `save_config` create the folder of the given path as today, then resolve the path with `canonicalize` and fall back to the path as given. The temp file goes into the folder of the resolved file, and the rename targets that file, so it stays on one filesystem. The error texts name the path as given. The doc comment says that a symlinked config stays a link, and what happens to a link without a target.

F12: remove the field `driver_max_concurrent` from `Preferences` with its default function and its test. The doc of `Preferences::extra` names it beside `default_runtime`: kept and written back, caps nothing. The comment on `Default` gives the reason that is left, planner finding 5. Drop the assertion on the field in the pre-Phase-17 test; the key in the pre-Phase-19 fixture stays, because old files have it. In policy.rs the doc of `EnvelopePolicy`, the message of one assertion and the comment in the test of the PR caps point to the removed field and to line numbers. Give the reason itself there: a derived `Default` would make each cap 0, so no pull request could ever be opened.

F11: rewrite the docs of `CredentialSource` and `DriverOptIn::credential` in the way `branch_namespace` has it: legacy, kept so that an old config loads and round-trips, read by nothing. The launcher pushes from outside the sandbox with the host's own git credentials (`launcher::push`), whether the key is set or not. Keep the paragraph on why there is no variant for a literal token, and the one on the tag. The message in the pre-Phase-19 test that claims a refused push says only that reading an old config adds no key.

docs/CONFIGURATION.md:
- In the bullet that says `driver_opt_in` is not a launch gate, add beside `branch_namespace`: a `credential` key is kept but not used, a push runs with your own git credentials.
- Say once, at the paragraph on keys of older configs, that keys this version does not know are kept on every level.
- In the point on atomic writes: a symlinked `config.json` stays a link and its target is updated.
- Correct the places that give 1 as the current schema version, and the row that says `Preferences` derives `Default`.

Commits: `fix(config)` for F10 and for F13, `refactor(config)` for F12, `docs(config)` for F11.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- config:: envelope::policy project_creator:: registry::</automated>
    <automated>grep -cE '^    #\[serde\(flatten\)\]' src/config.rs # [HEAD=4 EXPECT==6 @73942a76]</automated>
    <automated>grep -c 'pub driver_max_concurrent' src/config.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'driver_max_concurrent' src/envelope/policy.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'no ambient fallback' src/config.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'Config { version: 1' docs/CONFIGURATION.md # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. A save changes what the user asked for and nothing else, the link and its target stay together, and no doc promises an isolation or a cap that does not exist.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F1 to F5, F14: the Milestones tab lists every archived phase, with less code</name>
  <files>src/archive.rs, src/app.rs, src/ui/screens/file_views.rs, src/ui/screens/mod.rs, tests/ui_thread_blocking_guard.rs</files>
  <behavior>
    archive.rs, with `archive_project`:
    - `an_archive_dir_with_a_project_code_lists_under_its_number`: with code `ABC` the folders `ABC-02-core`, `ABC-01-setup` and `ABC-12A-fix` give `Phase 01: Setup`, `Phase 02: Core`, `Phase 12A: Fix`, each with its file; `ABC-notes` is skipped. With code `AUTH-X` the folder `AUTH-X-01-setup` is phase 01. Fails today.
    - `a_letter_suffixed_archive_dir_is_listed_in_order`: `13-next`, `12B-late`, `12A.1-follow-up`, `12A-hotfix`, `12.1-inserted` and `12-base` come in the order of planner finding 2; `2fa-login` is skipped. Fails today.
    - `a_custom_archive_dir_lists_under_its_owner_id_in_identity_order`: a folder `CCM-2024-x` that no id owns is added and stays skipped. The assertion on the numbers goes.
    - `a_prerelease_is_listed_before_its_release_and_keeps_its_files`: with a ROADMAP file for each of v1.0, v1.0-rc.2, v1.1, v2.0, v2.0-alpha and v2.0-beta the order is v1.0-rc.2, v1.0, v1.1, v2.0-alpha, v2.0-beta, v2.0. The archive of v1.0 has its own files, `v1.0-MILESTONE-AUDIT.md` among them, and none of v1.0-rc.2, whose archive has its own. Fails today.
    file_views.rs:
    - `a_milestone_file_that_cannot_be_read_says_why`: a file that is not UTF-8, opened from the Milestones tab, shows the same text as in the Files tab, with the reason. Fails today.
  </behavior>
  <action>
F1: `list_archive_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<ArchiveFile>` holds the listing: regular files whose name `keep` accepts, the name wrapped in `Untrusted`, the path canonicalized, sorted by raw name. The three blocks call it, and the two notes on the wrapped name and on the sort move there without a count of places.

F2: remove `parse_phase_dir_with` and give its doc comment, corrected, to `parse_phase_entry`. Remove the loop in `collect_phases` that numbers custom phases, and correct the doc comments of `collect_phases` and of `PhaseArchive::number`. Move `load_milestone_archive` into the test module; `load_milestone_archive_with` gets the part of its doc that says what is scanned. `ArchiveCache::has_alias` becomes `pub(crate)` for tests only.

F3: take the lookup of the configured code out of `phase_dir_slug` into a small helper that returns the name behind `<project_code>-`. In `parse_phase_entry`, for a project that is neither custom nor bracket, `dir_phase_id` gets that name, else the one from `strip_project_code_prefix`. Custom and bracket projects pass the name as it is. Do not change `dir_phase_id`: its tests pin the raw rule, and other callers use it.

F4: a helper reads an id of digits, one ASCII letter and an optional decimal tail, and gives the number without the letter and the letter in upper case. `parse_phase_entry` accepts such an id as its last case, with the raw token as label and the slug from `phase_dir_slug`. The sort for non-custom projects compares the integer, the letter (none first), the number and the label. A comment names gsd-core's `comparePhaseNum`.

F5: remove `read_archive_file`. `load_archive_file` and `App::refresh_after_editor` use `browser::read_md_file`, the latter reads the file once. `ProjectViewCache::replace_file_text` takes one text and its doc says so. Remove the name from `HELPERS` in the guard test.

F14: one sort key for a version: the text after `v` is split at its first dash; the numbers of the dotted part before it, then whether nothing follows the dash, then the whole text. Each dotted part counts with its leading digits. `load_milestone_archive_with` leaves out the files of every other discovered version whose name starts with this version and a dash.

Commits: `fix(archive)` for F3 with F4, for F5 and for F14, `refactor(archive)` for F1 with F2.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- archive:: browser:: app:: ui::screens::file_views ui::screens::tests agents::worktree_phases state_reader::phase_identity</automated>
    <automated>heavy cargo test --lib -- ui::screens::detail ui::screens::render_escape_guard</automated>
    <automated>heavy cargo test --test ui_thread_blocking_guard --test async_blocking_guard</automated>
    <automated>grep -c 'fn list_archive_files' src/archive.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'canonicalize()' src/archive.rs # [HEAD=3 EXPECT==1 @73942a76]</automated>
    <automated>cat src/archive.rs src/app.rs src/ui/screens/file_views.rs tests/ui_thread_blocking_guard.rs | grep -c 'read_archive_file' # [HEAD=4 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'parse_phase_dir_with' src/archive.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. Every phase folder that gsd-core writes is in the list, in its order, and its files open. Plain numeric, bracket and custom archives look as before.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F6, F7, F8, F9, F15: a banner that is true, an honest help text, one wait loop</name>
  <files>src/change_tracker.rs, src/app.rs, src/ui/screens/detail.rs, docs/ARCHITECTURE.md, src/cli.rs, src/clipboard.rs</files>
  <behavior>
    change_tracker.rs:
    - `one_refresh_reports_its_most_important_change`: plans, status and a phase change in one refresh: the phase completion is reported. Plans and status: the status. A later refresh with only a plan reports the plan. Fails today.
    - `an_age_is_wall_clock_time`, a table over `format_elapsed`: 59 s is `just now`, 60 s `1m ago`, one hour `1h ago`, one day `1d ago`, and a time in the future `just now`.
    app.rs:
    - `every_per_alias_map_is_pruned`: a change is recorded for both aliases. After the prune it is gone for the unregistered one and kept for the other. Fails today.
  </behavior>
  <action>
F6: `ChangeTracker` keeps one `ChangeEvent` per alias, the only one ever read. Add `retain(&mut self, keep: impl FnMut(&str) -> bool)` beside `forget`, and call it in `App::prune_driver_maps` next to the archive cache. In the exhaustive field list of the test `change_tracker` moves to the maps that are pruned.

F7: `detect_changes` checks plans first, then the status, then the phases, and each overwrites the one before. A comment says that the order is the importance.

F8: `ChangeEvent::timestamp` becomes a `chrono::DateTime<Utc>`, and `format_elapsed` takes the event time and `now`. A negative difference reads `just now`, because the wall clock can be set back. The doc says why not the monotonic clock: it stands still while the machine is suspended. The banner in detail.rs passes the present time. In docs/ARCHITECTURE.md the entry on `ChangeTracker` says that it holds the latest change of each registered project.

F9: the help of `LaunchArgs::max_budget_usd`: "Spend ceiling of each driver session in US dollars (claude --max-budget-usd); a fresh-per-item run or a relaunch starts a new session with the full amount".

F15: `copy_with_argv` waits with `bounded_output::wait_until`. When the time is over, and also when waiting fails, it kills and reaps the child. The three error texts stay. Remove `FIRST_POLL` and the second constant. The five tests with a fake tool cover it.

Commits: `fix(detail)` for F6, F7 and F8, `docs(cli)` for F9, `refactor(clipboard)` for F15.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- change_tracker clipboard bounded_output cli:: app:: ui::screens::driver_launch</automated>
    <automated>heavy cargo test --lib -- ui::screens::detail</automated>
    <automated>grep -c 'Vec<ChangeEvent>' src/change_tracker.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'Instant' src/change_tracker.rs # [HEAD=6 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'change_tracker: _' src/app.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -cE 'FIRST_POLL|MAX_POLL' src/clipboard.rs # [HEAD=4 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'full amount' src/cli.rs # [HEAD=0 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. A new project under an old alias starts without a banner, a phase completion is shown when it happens, and its age is right in the morning. The help says what may be spent, and the clipboard has no wait loop of its own.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| config.json to app | the user, another version or a sync tool may have written it |
| `.planning/` folder and file names to screen | names were not written by this build |
| docs to user | he decides by them which credentials and how much money a run may use |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhi-01 | T | `save_config` on a file of another version | medium | mitigate | unknown keys are kept on every level, tested through `update_config` (Task 1) |
| T-jhi-02 | T | `save_config` through a symlink | low | mitigate | only the user's own config path is resolved; the temp file has a random name beside the target and is renamed over it (Task 1) |
| T-jhi-03 | S | docs that promise a credential isolation | medium | mitigate | code docs and CONFIGURATION.md say that a push uses the host's git credentials (Task 1) |
| T-jhi-04 | T | names of the newly listed folders | low | mitigate | name and label stay `Untrusted`; `render_escape_guard` runs with Task 2 |
| T-jhi-05 | I | the full path in the text of an unreadable file | low | accept | it is a file the user just opened, and the Files tab shows the same |
| T-jhi-06 | S | the old project's change under a reused alias | low | mitigate | dropped with the project and again by the prune (Task 3) |
| T-jhi-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`. A release has failed on a Windows-only dead-code warning before.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
4. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed.
</verification>

<success_criteria>
- F1 to F15 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. The first half of F6 is credited to item 261224-09f and the `EnvelopePolicy` part of F11 to item 261224-jhl.
- A config.json without unknown keys and without a link is saved as before, except that no concurrency key is added.
- No test of an archive without a project code, a letter suffix or a pre-release changes its expectation.
</success_criteria>

<output>
Create `261224-jhi-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it. One line per finding with its commit, the failing assertions seen first, the inferred decisions, and the public API changes for the next minor release: `extra` in `Config` and `HooksConfig`, `Preferences` without the concurrency field, the removed archive helpers, `replace_file_text`, and `ChangeEvent` with `format_elapsed`.
</output>
