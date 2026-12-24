---
quick_id: 261223-oak
mode: quick-batch
phase: quick-261223-oak
plan: 01
type: execute
wave: 3
depends_on: ["261223-oac"]
files_modified:
  - src/state_reader/disk_status.rs
  - src/state_reader/plan_waves.rs
  - src/state_reader/driver_frontmatter.rs
  - src/driver/direction.rs
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a project with a `project_code` and default naming finds `CK-01-foundation` for phase 1, live and archived; an unprefixed directory still wins, and phase 1 is not `CK-14-x`."
    - "F2: a live phase shows the state of its own directory in `phases/`, also when an archived milestone has a phase of the same number."
    - "F2: a phase whose number was reused and that has no directory yet is not started; neither its status nor the docs browser takes the old milestone's directory."
    - "F2: a phase whose only directory is in an archive, and whose number was not reused, still reads Complete."
    - "F3: of two launcher runs of one day the one written to last is first in the list and decides the marker, whatever its slug."
    - "F4: a FIFO named like a disposition ledger does not block the project parse."
    - "F5: `status` and `wave` are read alike with a trailing comment, with quotes and without either."
    - "F6: a PLAN-REVIEW file is neither a plan nor a code review."
    - "F7: a `depends_on` list at column zero, or behind a commented key, blocks its plan as an indented list does."
  artifacts:
    - path: src/state_reader/disk_status.rs
      provides: "One lookup behind status and directory, the project-code pass, the guarded open, the one scalar rule"
      contains: "fn leading_frontmatter_scalar"
    - path: src/state_reader/driver_frontmatter.rs
      provides: "The run order within a day, and the only capped run-file read"
      contains: "file is larger than 1 MiB"
  key_links:
    - from: src/state_reader/disk_status.rs
      to: src/state_reader/roadmap_md.rs
      via: "PhaseListings reads the reused phase numbers from ROADMAP.md, only when an archive matched"
    - from: src/browser.rs
      to: src/state_reader/disk_status.rs
      via: "find_phase_dir_with uses the same lookup as the phase status"
    - from: src/state_reader/plan_waves.rs
      to: src/state_reader/disk_status.rs
      via: "plan_wave_number reads through leading_frontmatter_scalar"
    - from: src/driver/direction.rs
      to: src/state_reader/driver_frontmatter.rs
      via: "the splice loop reads DIRECTION.md with read_run_file_capped"
---

<objective>
Fix the 11 verified review findings on the state reader (review findings set 17): 3 Major, 5 Minor, 3 Nits.

Purpose: the dashboard must show the state of the right phase directory and of the latest launcher run, and must read a frontmatter value the way gsd-core does.
Output: one phase-directory lookup for status and browsing, one rule for frontmatter scalars, runs in the order of time, each with tests.

The findings, by the names used below:

| Name | Severity | Finding |
|------|----------|---------|
| F1 | Major | projects with a `project_code` never find their phase directories |
| F2 | Major | an archived phase with the same number makes a live phase read Complete |
| F3 | Major | launcher runs of one day are ordered by slug, not by time |
| F4 | Minor | the disposition ledger is opened without the FIFO guard |
| F5 | Minor | a trailing comment on `status` or `wave` hides the value |
| F6 | Minor | PLAN-REVIEW files count as a code review |
| F7 | Minor | `depends_on` lists at column zero or behind a commented key read as empty |
| F8 | Minor | the capped run-file read exists three times |
| F9 | Nit | the superseded-plan doc comment is on the wrong function |
| F10 | Nit | comment stripping and unpadding are each written twice |
| F11 | Nit | a test helper comment names a replacement it does not make |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/state_reader/disk_status.rs
@src/state_reader/driver_frontmatter.rs

<sibling_items>
- `261223-oac` lands first (hence `depends_on`). In `disk_status.rs` it splits `read_text_file` into `read_text_file_capped(path, cap)` plus a wrapper, adds `DOCUMENT_READ_CAP`, and gives `PhaseListings` a method that looks for a file in any phase directory. In `mod.rs` it makes the frontier use `phase_is_done`. If these are missing in your worktree, stop and report it. Leave its method as it is.
- `261223-oaj` runs beside this item. It adds one sentence to the doc comment of `read_run_file_capped`, so change only the words named here in that comment. It owns `mod.rs` and `roadmap_md.rs`: do not edit either; the end-to-end tests of this plan live in `disk_status.rs`.
</sibling_items>

<planner_findings>
Checked at f3e36f3e against the installed gsd-core 1.25.0: all 11 findings still apply, none is skipped. Line numbers are from that commit; find the places by name, because item 261223-oac moves them.

1. F1: gsd-core gives `CK-01-foundation` for `1` and `01`, `CK-07.1-x` for `7.1`, `CK-12A-x` for `12A`, and nothing for `CK-14-x` with `1`. The second pass gives the same answers.
2. F1: `select_phase_dir` also serves the numeric fallback of custom projects. A plain second pass would hand `AUTH-2-login`, the directory of phase `AUTH-2`, to phase `2`. gsd-core does that; today's code does not, and that must stay so.
3. F2: `find` and `infer` search in opposite order today. With one search behind both they cannot disagree again.
4. F2: most callers of `find_phase_dir_with` hold only the identity, not the parsed roadmap. So `PhaseListings` finds the reused numbers itself, from the `ROADMAP.md` of its planning directory. It does so once and only after an archive matched, which is rare. One pass over a region of the roadmap is cheap: the comparable planned-phases pass took 1-2 ms for 25 projects together.
5. F2: `infer` is only asked about phases of the live roadmap, but `find` can be asked about a shipped one. So a number counts as reused only when the roadmap lists it as shipped AND as live.
6. F5, F7: gsd-core reads `status: superseded # moved` as `superseded`, `"passed"# x` as `passed`, `"a # b"` as `a # b`, `wave: '2' # c` as `2`, and `status: # x` as no value. It also skips a comment line at column zero inside a `depends_on` list, where today's loop stops.
7. F8: the callers of `read_run_file_capped` that print its error put the path in front of it, all but `src/oneoff/inbox.rs`, and the errors of `open_run_file` carry none. The path in the size error is therefore printed twice today.
8. F3: a parked run is terminal, so `launcher_marker` counts it only as the first entry.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- An ambiguous listing ends the search for the status too, as it already does for the directory and in gsd-core. This changes one odd case: two directories in one archive claim the phase and another archive has exactly one.
- A reused number whose directory was archived but which the roadmap still lists as live falls back to the ROADMAP checkbox (`phase_is_done`).
- A roadmap that keeps no list of the shipped phases gives no sign that a number was reused; such an archive still counts, as the review asks.
- F3 compares the first eight characters of the name instead of requiring digits. Names without a date keep their place, and only runs of one day change order.
- F3: a parked run still raises no flag when another run of the same day was written to later. That is the marker's rule (it counts one finished run), not the order's.
- `from_raw` of both status types cuts the comment itself, so its callers keep passing the raw value and quotes are stripped once.
- `read_capped` in `src/driver/steer.rs` is a further copy of the size rule, on a handle that is already open. The review does not name it, and it stays.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder.
- This repository is public. In code, comments, test names, commits and the SUMMARY use no private paths or projects. Call the source "review findings". Describe F4 briefly.
- F1, F2 and F3: write the tests first, run them, see them fail, and put the failing assertions into the SUMMARY. The others: first where practical.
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
  <name>Task 1: F1, F2: from the project parse to the docs browser, a phase is its own directory</name>
  <files>src/state_reader/disk_status.rs</files>
  <precondition>`read_text_file_capped` and `DOCUMENT_READ_CAP` exist in src/state_reader/disk_status.rs (item 261223-oac is merged).</precondition>
  <behavior>
    End to end, with `parse_project_state` and `browser::resolve_active_phase_dir` on a temp project. The roadmap has a closed v1.0 collapse with ticked phases 1 and 2, and an open v2.0 with new phases 1 and 2. On disk are `milestones/v1.0-phases/01-old`, `milestones/v1.0-phases/02-old` and `phases/01-new` with one plan:
    - `a_renumbered_phase_reads_its_own_directory`: phase 1 is Planned with 1 plan, phase 2 is NoDirectory, `phase_progress()` has 0 done, and the browser opens `phases/01-new`. Today both phases are Complete.
    - `a_renumbered_phase_without_a_directory_does_not_open_the_old_one`: the same project without `phases/01-new`: `find_phase_dir` gives `None` for 1, 01 and 2, and the browser opens the planning root.
    Lookups:
    - `an_archive_counts_when_its_number_was_not_reused`: status Complete and the archive's directory, for a flat roadmap that lists the phase, for a number that only the closed collapse lists, and without a ROADMAP.md.
    - `a_project_code_prefix_is_ignored_for_a_plain_number`: under the default convention `CK-01-foundation` is found for `1` and `01`, live and archived, with its status; `CK-07.1-x` for `7.1`. `1` does not find `CK-14-x`, and `7` does not find `CK-07.1-x`. With `CK-01-a` and `01-b` in either order, `1` finds `01-b`. `AB-29` finds `AB-29-slug` and not `29-slug`.
    - `a_plain_number_does_not_take_a_custom_phases_directory`: custom naming with the headings `AUTH-2` and `2` and only `AUTH-2-login` on disk: `2` has no directory. With project code `CCM` and `CCM-02-setup`, `2` finds it.
  </behavior>
  <action>
F1: in the branch of `select_phase_dir` that serves every lookup except a parseable milestone-prefixed one, keep the first pass as it is. When it finds nothing and the query itself has no code prefix, take the first name whose `strip_project_code_prefix` form differs from the name and satisfies `phase_dir_matches`. Describe the second pass in the doc comments of `select_phase_dir` and `phase_dir_matches`, and why it comes second: an unprefixed directory wins, and `AB-29` stays a name. In `select_custom_dir` also leave out of the unmarked names those that have a code prefix and that `dir_owner_marked` gives to an id other than the query, compared by `custom_fold`; the comment gives planner finding 2 as the reason.

F2: give `PhaseListings` one private lookup that takes the phase number and the identity, calls `select_dir`, and returns the directory's path, its name and whether it is archived. It asks `phases/` first, then each archive. An ambiguous listing ends the search. An archive hit counts only when the number was not reused. `find` returns the path of this lookup. `infer` scans a live hit with `infer_disk_status_owned`, returns Complete without a scan for an archived one, and NoDirectory for none. The `select` closures go away. `infer_phase_status` delegates to `infer_phase_status_with` with an identity that carries only the convention, so there is one path; only tests call it, all with the default convention.

A number is reused when `parse_shipped_phases` and `parse_roadmap_phases` both list it, compared with `IdentityContext::same`. `PhaseListings` keeps the two id lists in a `OnceCell`, filled on the first archive hit from the planning directory's ROADMAP.md, read with `read_text_file_capped` and `DOCUMENT_READ_CAP` under the identity's `scan_mode()`. Without a shipped phase it does not parse the live list. A missing or unreadable roadmap means that nothing was reused.

Rewrite the doc comments that say the archive is asked first or is always Complete: `PhaseListings`, `infer`, `infer_phase_status`, and the search order at `find_phase_dir`. Keep the reason why an archived phase is Complete without a verification status. Say there that `--reset-phase-numbers` is what reuses numbers.

If the expectation of an existing test changes, check it against the scenarios of F1 and F2 and name it in the SUMMARY.

Commits: `fix(state-reader)` for F1, `fix(state-reader)` for F2.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: browser:: agents:: archive:: ui::screens::detail ui::screens::normal ui::screens::file_views</automated>
    <automated>heavy cargo test --test agents_waves --test agents_scan --test state_reader_test --test status_cli --test next_cli --test ui_thread_blocking_guard --test async_blocking_guard</automated>
  </verify>
  <done>The two end-to-end tests and the project-code test were seen failing first and pass. Status and directory come from one lookup. A project without a reused number and without a project code reads as before.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F4, F5, F6, F7, F9, F10: the phase scan reads what the files say</name>
  <files>src/state_reader/disk_status.rs, src/state_reader/plan_waves.rs</files>
  <behavior>
    disk_status.rs:
    - `a_fifo_named_like_a_ledger_does_not_block_the_scan` (Linux, with `mkfifo` and `within_5s` from `driver_frontmatter::fifo_test_support`): `review_disposition` is `None`. The existing cap and dangling-link tests pass unchanged.
    - `a_commented_or_quoted_status_reads_like_a_bare_one`: `passed # ok`, `"passed" # ok` and `'passed'` are Passed; `pending # x` is a pending UAT. `passed#ok` and `"a # b"` stay unknown and carry `passed#ok` and `a # b`. A phase with every plan summarized and `status: passed # ok` is Complete.
    - extend `test_superseded_plan_excluded_from_counts`: `superseded # moved to 05` and `"superseded"` are left out as well.
    - extend `test_plan_review_not_counted_as_plan`: `has_review` is false with `05-01-PLAN-REVIEW.md` and with `PLAN-REVIEW.md`, and true once `05-REVIEW.md` is there.
    - extend `plan_depends_on_reads_every_frontmatter_spelling`: items at column zero, also with a blank line and a comment line at column zero between them; `depends_on: # x` followed by indented and by unindented items; the list ends at the next key and at the closing `---`.
    - `a_halted_dependency_in_an_unindented_list_blocks_its_plan`: plan 02 with `depends_on:` and `- 01-01` at column zero, whose summary 01-01 is halted, is in `blocked_by`.
    plan_waves.rs:
    - `2 # c`, `"2"` and `'2' # c` are wave 2; `# c` alone is none.
  </behavior>
  <action>
F4: move the open of `read_text_file_capped` (non-blocking on Unix, refusing anything but a regular file) into a function of its own and use it in `read_review_disposition`. The 256 KiB prefix and the lossy decoding stay.

F5 and F10: make `strip_trailing_yaml_comment` the one comment rule. A `#` starts a comment at the beginning of the value or after whitespace. When the value begins with a quote, look for the next quote of the same kind; if only blanks or a comment follow it, cut there, so a `#` inside the quotes stays. Otherwise the plain rule applies. Add `leading_frontmatter_scalar(content, key)`, visible in the crate: the value of `leading_frontmatter_value` without its comment and without one quote pair. Use it in `summary_status`, `plan_frontmatter_superseded` and `plan_waves::plan_wave_number`. The two `from_raw` functions cut the comment before they strip the quote pair, so the VERIFICATION and UAT readers need no change. `leading_frontmatter_value` stays raw, because `plan_title` reads through it; say so in its doc comment. `frontmatter_token_count` calls `strip_trailing_yaml_comment` in place of its own loop, and `matches_phase_token_candidates` calls `unpad`. Update the doc comments that name the old reader, including the one of `plan_wave_number`.

F6: move the PLAN-REVIEW skip with its comment above the arm that sets `has_review`.

F7: in `plan_depends_on` skip blank lines and lines whose first character after the indent is `#`. End the list at `---` and at an unindented line that is neither `-` nor starts with `- `. The commented key needs nothing more, because the comment rule now gives an empty value. Update the doc comment, which speaks of indented items only.

F9: move the paragraph about `status: superseded` from above `leading_frontmatter_nested_value` to `plan_frontmatter_superseded`.

Commits, all `fix(state-reader)`: F4; F5 with F9 and F10; F6; F7.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader:: agents::waves ui::screens::detail</automated>
    <automated>heavy cargo test --test agents_waves --test state_reader_test --test driver_router_table</automated>
    <automated>grep -c 'let mut prev_was_space' src/state_reader/disk_status.rs # [HEAD=2 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>One function cuts comments and one reads a scalar, and every status and the wave go through them. The ledger is opened like every other file of the scan. The new list forms block their plan. No existing expectation changed except by addition.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F3, F8, F11: the latest launcher run comes first, and run files have one reader</name>
  <files>src/state_reader/driver_frontmatter.rs, src/driver/direction.rs</files>
  <behavior>
    driver_frontmatter.rs, with explicit times through `File::set_modified`:
    - `runs_of_one_day_are_ordered_by_their_last_write`: `20261223-zeta` is `done`, `20261223-auth` is `parked` and one hour younger. The list is auth, zeta; a limit of 1 gives auth; `launcher_marker` gives Parked and needs attention. Today zeta is first and there is no class.
    - The reverse: zeta is `crashed`, auth is `done` and younger: no class.
    - A run of a later day comes first even when its file is older. A directory of the same day without DIRECTION.md comes last. Equal times fall back to the name, descending.
    - Extend `read_driver_run_refuses_an_oversized_direction`: the detail contains "larger than 1 MiB" and the path exactly once.
    - `a_direction_that_is_not_utf8_is_an_unreadable_row`: an `Io` error, as today.
    direction.rs: the three assertions on "larger than 1 MiB" pass unchanged.
  </behavior>
  <action>
F3: in `list_driver_runs` pair every listed name with the modification time of its `DIRECTION.md`, taken with `symlink_metadata` before the truncation, `None` when there is none. Sort descending by the first eight characters of the name, then by that time, then by the name. Correct the doc comment: a minted id carries the date and no time of day, so within a day the time of the last write decides.

F8: the size error of `read_run_file_capped` becomes "file is larger than 1 MiB" without the path, like the errors of `open_run_file`; its callers name the file. Check each caller in `src`: `src/oneoff/inbox.rs` prints only the error, which is fine there. In the doc comment change only the quoted wording. `read_driver_run_text` reads through it and `String::from_utf8`, with invalid UTF-8 mapped to `InvalidData`, and its own size check goes. In direction.rs replace the module's private reader by `read_run_file_capped` at both call sites, move what its comment says about planted entries under the lock to the call in the splice loop if it is not said there already, and remove imports that are no longer used.

F11: in the comment of the test helper `write_run` drop the words about `launches`.

Commits: `fix(driver)` for F3 and F11, `refactor(driver)` for F8.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- state_reader::driver_frontmatter driver::direction driver::steer driverctl::store launcher::stop oneoff::report oneoff::store oneoff::inbox ui::screens::driver_run</automated>
    <automated>heavy cargo test --test driverctl_store</automated>
    <automated>grep -c 'Read::take(file, DIRECTION_READ_MAX_BYTES + 1)' src/state_reader/driver_frontmatter.rs # [HEAD=2 EXPECT==1 @f3e36f3e]</automated>
  </verify>
  <done>The same-day test was seen failing first and passes. The run list, the marker and the attention flag agree on the latest run. One function reads run files under the cap, and its error names no path.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project files to parser | a registered project may belong to somebody else; file names and content under `.planning` are under its control |
| run directory to host | a run directory can be written from inside a run; the dashboard and the CLI read it on the host |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-oak-01 | D | `read_review_disposition` | medium | mitigate | the non-blocking, regular-file open of the other readers, with a FIFO test (Task 2) |
| T-oak-02 | D | ROADMAP.md read for reused numbers | low | mitigate | `read_text_file_capped` with the document cap, at most once per listing (Task 1) |
| T-oak-03 | D | run files that grow during the read | medium | mitigate | the one reader checks the size before and after the read (Task 3) |
| T-oak-04 | S | modification times in a run directory | low | accept | they decide only the display order within a day; lock probes still decide what is live |
| T-oak-05 | T | phase directory names | low | accept | names come from the directory listing and are single path components, as before |
| T-oak-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: `direction.rs` has Unix-only parts, and a release has failed on a Windows-only dead-code warning before.
3. `cargo fmt --check`, and a clean `git status`.
</verification>

<success_criteria>
- All 11 findings are fixed at their cause, or named in the SUMMARY with the reason for a deviation.
- Status, docs browser and agents scan resolve a phase number to the same directory.
- A frontmatter value means the same with and without a comment or quotes.
- The first run in the Driver tab is the latest one.
</success_criteria>

<output>
Create `.planning/quick/261223-oak-fix-the-11-verified-review-findings-in-src-state-reader-revi/261223-oak-SUMMARY.md`: one line per finding with its commit, the failing assertions seen first for F1, F2 and F3, the inferred decisions, the custom-naming exception of F1, any existing test whose expectation changed, and the further copy of the size rule in `src/driver/steer.rs`.
</output>
