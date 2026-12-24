---
quick_id: 261223-oaj
mode: quick-batch
phase: quick-261223-oaj
plan: 01
type: execute
wave: 3
depends_on: ["261223-oac"]
files_modified:
  - src/state_reader/config_json.rs
  - src/state_reader/config_write.rs
  - src/state_reader/config_set.rs
  - src/state_reader/mod.rs
  - src/state_reader/backlog.rs
  - src/state_reader/roadmap_md.rs
  - src/oneoff/backlog.rs
  - src/ui/screens/mod.rs
  - src/ui/screens/file_views.rs
  - src/ui/screens/detail.rs
  - tests/state_reader_gsd_home.rs
  - tests/ui_thread_blocking_guard.rs
  - docs/CONFIGURATION.md
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a Global-scope save writes the keys that are set and no others; a defaults.json that holds nulls from an earlier save loses them with the next one."
    - "F2: the Backlog tab, its edit key and a dispatched one-off use only regular .md files of the item's own directory."
    - "F3: a config file that does not parse is named in the Config tab with its line and column, in both scopes; only an absent global file is offered as an empty one to fill in."
    - "F3: no value from a config file reaches that message or the log."
    - "F4: at no moment of a save can a user read the temp file who cannot read the target."
    - "F5: a backlog item is listed and dispatched under its ROADMAP.md heading; a comment in a code block or in frontmatter is never its title."
    - "F6: a cleared model_profile is tested to go through config-set."
  artifacts:
    - path: src/state_reader/config_json.rs
      provides: "Sections that serialize only their set keys; load_config_file, which tells absent, parsed and unusable apart"
      contains: "pub fn load_config_file"
    - path: src/state_reader/config_write.rs
      provides: "A temp file that has the target's mode before the first byte is written"
      contains: "fn create_temp"
    - path: src/state_reader/roadmap_md.rs
      provides: "The title of a phase entry, from the same locator as its section"
      contains: "pub fn phase_section_title"
    - path: src/ui/screens/mod.rs
      provides: "The reason why a config file could not be used, per scope"
      contains: "defaults_user_config_error"
  key_links:
    - from: src/ui/screens/file_views.rs
      to: src/state_reader/config_json.rs
      via: "both files behind the Config tab are read with load_config_file inside the background job"
    - from: src/ui/screens/detail.rs
      to: src/ui/screens/mod.rs
      via: "set_config_scope and the empty branch of render_defaults_tab look at the reason of the scope"
    - from: src/state_reader/backlog.rs
      to: src/state_reader/driver_frontmatter.rs
      via: "item files are read with read_run_file_capped (no link, no blocking, 1 MiB)"
    - from: src/oneoff/backlog.rs
      to: src/state_reader/backlog.rs
      via: "backlog_spec takes the description of parse_backlog_items as the dispatched title"
---

<objective>
Fix the 7 verified review findings on the state reader (review findings set 16): 1 Major, 3 Minor, 3 Nits.

Purpose: changing one global setting must not switch off others in future projects, a broken config must say that it is broken, and an item's text must come from the item.
Output: clean global saves, a Config tab that names parse errors, a guarded backlog reader, each with tests.

The findings, by the names used below:

| Name | Severity | Finding |
|------|----------|---------|
| F1 | Major | a Global-scope save writes nested nulls that switch off defaults in new projects |
| F2 | Minor | backlog `.md` files are read through symlinks, without a size limit |
| F3 | Minor | an unparseable config looks like a missing one |
| F4 | Minor | `atomic_write` gives the temp file its final mode only after the content |
| F5 | Nit | a comment in a code block can become a backlog item's title |
| F6 | Nit | the `model_profile` unset test asserts nothing |
| F7 | Nit | the module docs say that the save blocks the key-handler thread |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/state_reader/config_write.rs
@src/state_reader/backlog.rs
@src/ui/screens/file_views.rs

<sibling_items>
- `261223-oac` lands first (hence `depends_on`). It adds `read_text_file_capped` and `DOCUMENT_READ_CAP` to `disk_status.rs`, replaces every plain read in `src/state_reader` with the capped readers, and adds the test `a_fifo_under_any_name_the_parse_reads_does_not_block_it` in `mod.rs`, which calls `load_user_defaults_from`. If these are missing in your worktree, stop and report it.
- `261223-oak` owns other findings in `src/state_reader`, `261223-oaf` others in `detail.rs`. Keep your edits there to the places named here.
</sibling_items>

<planner_findings>
Checked at f3e36f3e: all 7 findings still apply, none is skipped. Line numbers are from that commit; find the places by name, because other items move them.

1. F1: there are 42 such fields, not 43: 41 with a bare `#[serde(default)]` and `_auto_chain_active` with `rename`. Only `serialize_gsd_config` and `plan_config_set` serialize a `GsdConfig`. The second treats null and absent alike (`present`), so project saves do not change.
2. F2: `read_run_file_capped` in `driver_frontmatter.rs` already is the guarded read the review asks for, on every platform.
3. F3: `load_user_defaults` has no caller. `load_user_defaults_from` has one in production (`open_settings`) and three in tests. `open_settings` reads the project's config with a plain read.
4. F3: `r` in the Global scope without a `defaults.json` empties the tab until the scope is switched twice, because `open_settings` replaces the empty config with `None`. The new state leads there (break the file, delete it, press `r`), so it is fixed here.
5. F5: the title in a phase heading is group 2 of `phase_heading_re`. The test `the_title_falls_back_to_the_number_when_blank` in `src/oneoff/backlog.rs` has a heading with a title, so its fixture must change.
6. The repository has no changelog file. The release note of F1 goes into the commit body and the SUMMARY, from where the tag annotation is written.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- The loader returns `Result<Option<GsdConfig>, String>` (absent is `Ok(None)`), the form `read_project_config` in `detail.rs` already has. No new type.
- `load_config_file` replaces `load_user_defaults_from` and serves both files; the unused `load_user_defaults` goes. Both are public in a published crate: noted for the next minor release, no version bump here.
- Each scope reports its own file. The Project scope does not mention a broken `defaults.json`.
- Backlog item files have a cap of 1 MiB instead of the 16 MiB item 261223-oac gives them. Only the first 48 KiB of an entry are dispatched, and nothing writes these files back. ROADMAP.md keeps its cap and may still be a link: only a section with the item's own heading is taken from it.
- A heading suffix other than `(BACKLOG)`, for example `(PROMOTED AND DELIVERED)`, stays in the title, because it says something about the item.
- A new `defaults.json` still gets the umask default, as the review asks.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder.
- This repository is public. In code, comments, test names, commits and the SUMMARY describe F2 and F4 factually and briefly: which files are read, which mode the file has. No reproduction recipe, no private paths or projects. Call the source "review findings".
- F1: write the tests first, run them, see them fail, and put the failing assertions into the SUMMARY. The others: first where practical.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config or registered projects.
- US spelling. Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1, F4, F6, F7: a global save writes what was set, under the right mode</name>
  <files>src/state_reader/config_json.rs, src/state_reader/config_write.rs, src/state_reader/config_set.rs</files>
  <behavior>
    config_write.rs, a real save into a temp folder (the tracer):
    - `a_save_writes_only_the_set_keys_of_a_section`: a file with only `mode`; the edit sets `workflow.tdd_mode`; the file on disk equals `{"mode":"yolo","workflow":{"tdd_mode":true}}`. Today `workflow` holds 21 nulls as well. Second case: a file whose `workflow` holds `"code_review":null` and `"node_repair":null` has neither after an unrelated edit.
    - `the_temp_file_has_its_final_mode_before_the_content`: for a target of 0600 and of 0640, `create_temp` returns an empty file of exactly that mode. For an absent target its mode is that of a plainly created file.
    config_json.rs:
    - `a_section_serializes_only_the_keys_that_are_set`: a table with one row per section (git, workflow, hooks, intel, graphify, claude_orchestration, statusline, dynamic_routing, review, external_job, capabilities, features, gates, planning, plan_review, planner, refactor, security, autopause, audit, parallelization as an object), each a config with that section and one key in it. What is saved equals the input. A further row for `workflow._auto_chain_active`.
    config_set.rs, in `model_profile_goes_through_its_own_command`:
    - planning from `after` to a copy with an empty `model_profile` gives `["config-set", "model_profile", "null"]`.
  </behavior>
  <action>
F1: in config_json.rs add `skip_serializing_if = "Option::is_none"` to each of the 42 fields that lack it, in ClaudeOrchestrationConfig, StatuslineConfig, DynamicRoutingConfig, ExternalJobConfig, CapabilitiesConfig (`auto_update`), GitConfig, WorkflowConfig, IntelConfig and GraphifyConfig. `_auto_chain_active` keeps its rename. Extend the doc comments of `ExtraKeys` and `serialize_gsd_config`, which promise this for top-level keys only: a save adds no key in a section either, because gsd-core lets a null replace its default when it creates a project; a new section needs a row in the table test.

F4: move the creation of the temp file out of `atomic_write` into `fn create_temp(path) -> io::Result<(PathBuf, File)>`, with the loop over the names as it is. It looks at the target first. If the target is absent (`NotFound`), it creates with 0o666, so the umask decides as now. Otherwise it creates with 0o600 and, when the target is a regular file, sets the target's permission bits on the open handle. If that fails, it removes the temp file and returns the error. `atomic_write` then only writes, syncs and renames. Update its doc comment and the paragraph in the module docs.

F7: in the module docs of config_write.rs replace the two places that name the key-handler thread: the save runs in a background job, the wait is bounded so that the job ends and the status line gives an answer, and the module is synchronous because that job is. Correct the doc comment of `LockPolicy::tui` if it still speaks of the UI thread. The 2 s stay.

F6: replace the block that ends in `let _ = unset;` by the assertion above, and adapt its comment.

Commits: `fix(config)` for F1, with this in the body: "Release note: a global save no longer writes unset keys as null into defaults.json, and the next global save removes the nulls that are there. Projects created from such a file keep theirs; remove them from the project's config.json." Then `fix(config)` for F4 and F7, and `test(config)` for F6.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader::config</automated>
    <automated>heavy cargo test --test config_set_roundtrip --test state_reader_test</automated>
    <automated>awk '$0 !~ /^ *\/\// && /serde\(default\)\]/{n++} END{print n+0; exit n>0}' src/state_reader/config_json.rs # [HEAD=41 EXPECT==0 @f3e36f3e]</automated>
  </verify>
  <done>The two tests of F1 were seen failing first and pass. Every section saves exactly its set keys. The temp file is never more readable than the target. The existing mode test passes unchanged.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F3: the Config tab says that a file does not parse, and where</name>
  <files>src/state_reader/config_json.rs, src/state_reader/mod.rs, src/ui/screens/mod.rs, src/ui/screens/file_views.rs, src/ui/screens/detail.rs, tests/state_reader_gsd_home.rs, tests/ui_thread_blocking_guard.rs, docs/CONFIGURATION.md</files>
  <precondition>`read_text_file` in src/state_reader/disk_status.rs is the reader of the defaults file (item 261223-oac is merged).</precondition>
  <behavior>
    config_json.rs, in place of `load_user_defaults_from_reads_a_given_path`:
    - `load_config_file_tells_absent_parsed_and_unusable_apart`: a missing file is `Ok(None)`; a good one `Ok(Some(..))`; one with a trailing comma on line 2 an error that contains "does not parse: syntax error at line 3"; a directory at the path an error that starts with "cannot be read".
    - `the_reason_for_an_unusable_config_carries_no_value`: a search-provider slot and a typed field with values of the wrong type; the error contains neither value.
    file_views.rs, with both files in temp folders:
    - `a_config_that_does_not_parse_gives_its_reason_in_both_scopes`: both files have a trailing comma. After the load both configs are `None` and both reasons are set. After the files are repaired and loaded again, both configs are there and both reasons are gone.
    - `a_broken_global_file_replaces_the_empty_config_made_while_it_was_read`: the scope is switched to Global before the answer arrives; afterwards the config is `None` and the reason is set.
    - `an_absent_global_file_stays_editable_after_a_reload`: Global scope, no file, load twice: an empty config is there each time. Fails today.
    detail.rs, next to `config_empty_branch_keeps_the_scope_strip`:
    - `a_config_that_does_not_parse_is_named_with_its_position`: in the Project scope the tab draws `.planning/config.json does not parse: ` with line and column, and not "No config loaded". After `g` it draws `$GSD_HOME/.gsd/defaults.json does not parse: ` with its own position, `defaults_user_config` is still `None`, and there are no rows. At 60 columns the position is still on screen.
  </behavior>
  <action>
config_json.rs: give the parse one function that returns `Result<GsdConfig, String>` with `parse_error_summary` as the error and logs the warning as today. `parse_gsd_config` keeps its signature and calls it. Add `pub fn load_config_file(path) -> Result<Option<GsdConfig>, String>`: it reads with `read_text_file`. `NotFound` is `Ok(None)`, another read error is `cannot be read: <error>` (these errors carry neither path nor content), a parse error is `does not parse: <summary>`. Remove `load_user_defaults` and `load_user_defaults_from`. Move their callers over: `tests/state_reader_gsd_home.rs` including its header, the FIFO test of item 261223-oac in `mod.rs` (a FIFO is an error, not absent), and the entry in `HELPERS` of `tests/ui_thread_blocking_guard.rs`.

mod.rs in ui/screens: `ProjectViewCache` gets `defaults_config_error` and `defaults_user_config_error`, both `Option<String>`: why the file of that scope could not be used at the last load. Say in the comment that they hold only our own words, positions and the operating system's error text, never file content.

file_views.rs: split `open_settings` so that the path of the global file is a parameter of the inner function; the outer one resolves it as now. That lets tests use a temp path without the environment. The job reads both files with `load_config_file`. The answer sets config and reason of each file together. The global config keeps today's rule for an absent file (an empty one that `g` made up meanwhile stays), and an error always clears it. At the end, in the same `adopt_config` closure, call the helper below.

detail.rs: move the bootstrap out of `set_config_scope` into a helper that puts an empty config into the Global scope only when that scope is active, no config is there and no reason is set. `set_config_scope` and the load both call it. In `persist_active_config` clear the reason of the scope when a fresh config is adopted. In the empty branch of `render_defaults_tab`, after the "Loading..." case, draw for a scope with a reason the file name and the reason in red through `shown()`, and below it in the dim style `Fix the file, then press r to reload`. Wrap the paragraph so that a narrow terminal shows the position too. The two existing texts stay for absent files, and the gsd-core install line still follows.

docs/CONFIGURATION.md, paragraph "Logs.": the Config tab now names the category, line and column too, for both files, and never the value.

Commit as `fix(config-tab)`.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: ui::screens::file_views ui::screens::detail ui::screens::render_escape_guard</automated>
    <automated>heavy cargo test --test state_reader_gsd_home --test ui_thread_blocking_guard --test async_blocking_guard</automated>
    <automated>grep -c '"load_config_file("' tests/ui_thread_blocking_guard.rs # [HEAD=0 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>A broken file is named with its position in its scope, and `r` after the repair shows the rows. No empty config stands in for a broken file. An absent global file is editable, also after a reload.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F2, F5: a backlog item's text and title come from the item</name>
  <files>src/state_reader/backlog.rs, src/state_reader/roadmap_md.rs, src/oneoff/backlog.rs, docs/CONFIGURATION.md</files>
  <behavior>
    backlog.rs:
    - `only_regular_md_files_of_an_item_are_read` (unix): the directory holds a link to a file outside the project, which sorts first, and a regular `.md`. Title, `path`, `load_backlog_content` and `backlog_dispatch_entry` come from the regular file, and nothing of the other file is in them. With the link alone, `path` and both texts are `None` and the title is the slug.
    - `an_oversized_md_file_is_left_out`: a sparse file above 1 MiB beside a small one; only the small one is in the content.
    - `the_title_is_the_roadmap_heading_without_id_and_backlog_marker`: it wins over a `.md` heading and over a slug that differs. The forms `### Phase 999.1: Title (BACKLOG)`, `### Phase 999.1 (BACKLOG): Title` and `### Phase 999.1 - Title` all give `Title`. `(PROMOTED AND DELIVERED)` stays. `999.10` does not get the title of `999.1`.
    - `a_comment_in_frontmatter_or_a_code_block_is_not_a_title`: without a ROADMAP.md, a `999.1-01-PLAN.md` with `# note` in its frontmatter and `# install deps` in a shell block gives the slug; with an H1 after the block it gives the H1. An unclosed frontmatter counts as text.
    src/oneoff/backlog.rs:
    - `backlog_spec` gives the ROADMAP.md heading as title when the slug differs. The fixture of `the_title_falls_back_to_the_number_when_blank` gets the heading `### Phase 999.5: (BACKLOG)`.
  </behavior>
  <action>
F2: `md_files` keeps only entries whose `DirEntry::file_type()` is a regular file; it does not follow links. This covers the title, both texts and the edit fallback. `dir_md_parts` and the title read the files with `driver_frontmatter::read_run_file_capped` and `String::from_utf8`; a file that fails either is left out, as an unreadable one is today. Say in the doc comment of `md_files` which files count and why: the text goes to the content pane and into a dispatched prompt. Add to the doc comment of `read_run_file_capped` that backlog item files are read with it too.

F5: in roadmap_md.rs add `pub fn phase_section_title(content, phase_id) -> Option<String>` beside `phase_section_line`. It takes the heading line that `locate_phase_section` finds and returns the title group of `phase_heading_re`, so line, section and title cannot disagree. Make `fenced_line_mask` and `atx_heading` `pub(super)`. In backlog.rs `parse_backlog_items` reads ROADMAP.md once, the way the other functions there do, and takes the first of these that is not empty: the entry's title without a trailing `(BACKLOG)`; the first level-1 heading of the first `.md` file outside frontmatter and fenced code; the humanized slug. Frontmatter is a first line `---` up to the next line `---`. `find_first_heading` becomes the second step. `backlog_dirs` and `count_backlog_dirs` still read no file. Update the comments that name the first heading as the source of the description (the struct, `parse_backlog_items`).

docs/CONFIGURATION.md, "Key (Backlog tab).": say after the `<title>` line where the title comes from, and that of the item directory only regular `.md` files of at most 1 MiB are read.

Commits: `fix(backlog)` for F2, `fix(backlog)` for F5. The docs go with the commit they describe.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader::backlog state_reader::roadmap_md state_reader::tests oneoff:: ui::screens::detail ui::screens::file_views</automated>
    <automated>heavy cargo test --test state_reader_test --test ui_thread_blocking_guard</automated>
    <automated>heavy cargo test --test oneoff_e2e -- backlog</automated>
  </verify>
  <done>Text from outside the item's directory reaches neither the pane nor a prompt. The tab, the dispatched title and ROADMAP.md name an item alike. The overview count still equals the number of rows.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files to pane and prompt | a registered project may belong to somebody else; its backlog files are shown and dispatched to an agent |
| config files to screen and log | `config.json` and `defaults.json` can hold API keys |
| local users to `defaults.json` | other users of the machine may reach the directory during a save |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oaj-01 | I | `md_files`, `dir_md_parts` | medium | mitigate | regular files only, opened without following a link (Task 3) |
| T-oaj-02 | D | backlog item files | medium | mitigate | non-blocking open, 1 MiB cap (Task 3) |
| T-oaj-03 | I | temp file of `atomic_write` | medium | mitigate | the target's mode is set before the first byte (Task 1) |
| T-oaj-04 | I | reason of an unusable config | medium | mitigate | built from category, line, column and the system's error text only, with a test (Task 2) |
| T-oaj-05 | T | `defaults.json` that does not parse | low | mitigate | no empty config stands in for it, and `update_global_defaults` refuses to write over it as before (Task 2) |
| T-oaj-06 | I | new `defaults.json` | low | accept | it gets the umask default, like the one gsd-core's installer writes; its permissions are the user's, as the docs say |
| T-oaj-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: `create_temp` exists on Unix only, and a release has failed on a Windows-only dead-code warning before.
3. `cargo fmt --check`, and a clean `git status`.
</verification>

<success_criteria>
- All 7 findings are fixed at their cause, or named in the SUMMARY with the reason for a deviation.
- A global save changes the edited key and removes stale nulls, nothing else.
- The Config tab tells a missing file from a broken one in both scopes.
- Backlog text and titles come from ROADMAP.md or from regular files of the item's directory.
</success_criteria>

<output>
Create `.planning/quick/261223-oaj-fix-the-7-verified-review-findings-in-src-state-reader-revie/261223-oaj-SUMMARY.md`: one line per finding with its commit, the failing assertions seen first for F1, the inferred decisions, the release note of F1, the reload fix of planner finding 4, and the public-API changes for the next minor release (`load_config_file` in place of the two old loaders, `phase_section_title`, two fields in `ProjectViewCache`).
</output>
