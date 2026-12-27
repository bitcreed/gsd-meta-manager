---
quick_id: 261226-rff
mode: quick-batch
phase: quick-261226-rff
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/launcher/push/planted.rs
  - src/launcher/push/planted/across_runs.rs
  - src/launcher/push.rs
  - src/launcher/run.rs
  - src/cli.rs
  - src/driver_templates/assets/LOG.md
  - src/oneoff/hooks.rs
  - src/oneoff/mod.rs
  - src/oneoff/launch.rs
  - src/oneoff/land.rs
  - src/oneoff/resolve.rs
  - src/oneoff/recycle.rs
  - src/oneoff/testing.rs
  - tests/launcher_push.rs
  - tests/oneoff_e2e.rs
  - tests/quit.rs
  - tests/spawn_seam_guard.rs
  - docs/DRIVER-SANDBOX.md
  - docs/CONFIGURATION.md
  - docs/ARCHITECTURE.md
autonomous: true
requirements: [F1, F2, F3] # item-local names, no ROADMAP linkage
must_haves:
  truths:
    - "What a run left in a git directory of the project is compared with the state before that run, also by the runs after it, until the owner accepts it or it is gone"
    - "A finding the owner accepted with --ack-planted is not asked about again: not by a second push, a relaunch or the next run"
    - "What the owner changes while no run is open is the normal state of the next run, and an ordinary project launches and pushes run after run with nothing listed"
    - "A git config that is a link is compared by the content it leads to, and so is a config behind a .git pointer"
    - "The fast-forward of a landing runs the hooks the project had when the run was started, from the same hook folder and with the same content"
    - "A hook that was not there then, that differs from then, or that the landed commits touch does not run at that landing, and the message names it"
    - "A record that is missing, cannot be read or does not parse is never taken for an unchanged project"
  artifacts:
    - path: src/launcher/push/planted/across_runs.rs
      provides: "the project's record of its normal state, of what is open and of the runs that were not compared yet"
      contains: "planted-known.json"
    - path: src/launcher/push/planted.rs
      provides: "findings that know the entry they came from, and the content behind a linked config"
      contains: "mod across_runs"
    - path: src/oneoff/hooks.rs
      provides: "the project's hooks as they were at dispatch, and which of them a landing runs"
      contains: "project-hooks.json"
    - path: docs/DRIVER-SANDBOX.md
      provides: "the corrected description of the comparison, across runs and for linked configs"
      contains: "across runs"
    - path: docs/CONFIGURATION.md
      provides: "which hooks a landing runs"
      contains: "project-hooks.json"
  key_links:
    - from: src/launcher/run.rs
      to: src/launcher/push/planted/across_runs.rs
      via: "launch() begins the run in the project's record before the driver exists, and settles it before the push at the end of the run"
      pattern: "across_runs::"
    - from: src/launcher/push.rs
      to: src/launcher/push/planted/across_runs.rs
      via: "push_run_with accepts the listed findings when the owner acknowledges them"
      pattern: "across_runs::"
    - from: src/oneoff/launch.rs
      to: src/oneoff/hooks.rs
      via: "run_session records the project's hooks before any sandbox of the run exists"
      pattern: "hooks::"
    - from: src/oneoff/land.rs
      to: src/oneoff/hooks.rs
      via: "fast_forward_checkout asks which hooks run right before it starts git merge"
      pattern: "hooks::"
    - from: src/oneoff/hooks.rs
      to: src/launcher/push/planted/across_runs.rs
      via: "a hook that is still open in the project's record is not recorded as the project's own"
      pattern: "across_runs::"
---

<objective>
Fix findings F1, F2 and F3 of review findings (round 3), set 6: the planted-file baseline holds across runs, and landing a one-off runs the hooks the project already had.

| Finding | What holds after this item | Task |
|---------|----------------------------|------|
| F1 | The project's normal state outlives a run. What a run left in a git directory stays a finding for the runs after it until the owner accepts it or it is gone; what the owner accepted or changed himself is normal | 1 |
| F2 | A git config is compared by its content, whether it is a file, a link, or lies behind a `.git` pointer | 2 |
| F3 | The fast-forward of a landing runs the hooks the project had when the run was started, and no others | 3 |

Purpose: the comparison and the landing keep their meaning over the life of a project, and honest work is not held up more than once for the same thing.
Output: one record per project beside the push mirror, one hook record per one-off run, their tests, and corrected docs.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@docs/DRIVER-SANDBOX.md
@docs/CONFIGURATION.md
@src/launcher/push/planted.rs
@src/launcher/push.rs
@src/launcher/run.rs
@src/oneoff/land.rs
@src/oneoff/launch.rs

Order: item 261226-ljd (review findings, round 3, set 4) has to be merged first. It changes `fast_forward_checkout` in src/oneoff/land.rs so that it starts git with `run_undisturbed` (src/launcher/process.rs) and adds an outcome for a fast-forward that was cut short. Task 3 builds on that code; follow its functions, not line numbers. Its plan is `.planning/quick/261226-ljd-review-findings-round-3-set-4-a-failing-git-leaves-a-run-uns/261226-ljd-PLAN.md`.

Rules for everything written into the repository, commit messages, comments, test names and the summary included: say what holds now and why. No history, task or finding numbers in comments; "set 6 F1" and the like belong in commit bodies only. No private paths or names. US spelling.

Rules for the tests: throwaway repositories and local bare remotes, with HOME, XDG_* and CLAUDE_CONFIG_DIR in a temporary folder. A test's hook or configured command only creates a file in that folder. No real remote, agent or configuration. Signal only processes the test itself started.

Terms used below:

- normal state: the snapshot a run is compared with.
- entry: one path of a snapshot with what is recorded for it (`Entry`), or `Absent`.
- open: an entry with a git-relevant change (`Finding::is_git_relevant`) that a run left and the owner has not accepted.
- compared: a run is compared once the project was looked at after the run was over.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: The project's normal state holds across runs (F1)</name>
  <files>src/launcher/push/planted/across_runs.rs, src/launcher/push/planted.rs, src/launcher/run.rs, src/launcher/push.rs, src/cli.rs, src/driver_templates/assets/LOG.md, tests/launcher_push.rs, docs/DRIVER-SANDBOX.md, docs/CONFIGURATION.md</files>
  <behavior>
    Through the binary, in tests/launcher_push.rs with the existing fixtures (`launch_next_run`, `marker`, `assert_planted_refusal`, `assert_pushed_with_nothing_listed`):
    - the push of the next run waits for the same finding the run before it was parked for (write this one first and see it fail on the item's starting commit)
    - it also waits when the launcher of the run before ended without comparing
    - after one acknowledged push, a second push of that run, a relaunch and the next run ask nothing more
    - an acknowledged push counts for a project without a push remote as well
    - after the owner put the entry back as it was, the next run pushes with nothing listed
    - what the owner changed between two runs is normal for the next run
    - two honest runs in a row push with nothing listed, and so do two that are live at the same time
    In the library, on snapshots and temporary folders:
    - an accepted entry that changes once more is a finding again, against the accepted entry
    - a relaunch of a run keeps the baseline that run has
    - a run whose lock is held, or cannot be probed, stays listed until it can be compared
    - a walk that was first cut short during a run is still `scan-truncated` for the next one
    - a record that cannot be read, does not parse or has an unknown version opens every entry that is not plain data, and one acknowledgment settles that
    - a record that cannot be written ends the launch before a driver exists
    - `findings()` gives the same lines in the same order as before, with the entry each one came from
  </behavior>
  <action>
Keep one record per project in `<driver-root>/<hash8(project)>/planted-known.json`, beside the mirror and like it outside every sandbox bind. It holds a version, the normal state (a `Snapshot`), the open entries, and the ids of the runs that were launched and not compared yet. Write it with mode 0600 through a synced temporary file and a rename, as `save_baseline_if_absent` does. A lock file of its own, taken with the helpers of src/driver/lock.rs, covers every read-change-write; wait for it up to 60 seconds, because a look at a large checkout takes seconds. Every look that ends up in the record is taken while the lock is held, so that an older look never replaces a newer one. Put this in the new submodule `across_runs` of `planted`.

First let every finding know the entry it came from: extend `Judge` so that a git-relevant finding carries its entry's key, and a finding of the walk belongs to the config or folder that was looked at. Keep the cost linear in the number of entries and the output of `findings()` as it is.

The submodule has three operations.

Begin, called in `launch()` in src/launcher/run.rs in place of the plain `save_baseline_if_absent`, before `record_push_basis` and before the driver exists. Look at the project once. If a listed run was not compared yet, every git-relevant change between the normal state and this look becomes open; if none is listed, only the entries that are open already stay open, and everything else in the look is normal. An open entry that equals its normal one again is dropped. The new normal state is the look, with the older entry kept for everything open (`Absent` where there was none) and the older truncation flags kept while the truncation is open. If this run has no baseline yet, that normal state becomes its baseline; a baseline it has stays. Then drop the listed runs whose run lock is free or absent, keep those whose lock is held or cannot be probed, and add this run. Without a record file nothing earlier is known: start from the baseline this run has, else from the look. A record that is there and cannot be used is compared as an empty snapshot. When the record cannot be written, close the session and return the error, because the next run could not be compared. When open entries are carried over, print one line on stderr with their number and the acknowledging command.

Settle, called when the run is over (`AfterLaunch::Finished`), before `push_at_run_end`. Look again under the lock, make every git-relevant change open with its older entry and every other change normal, and take the run off the list. A failure is reported on stderr and leaves the run listed, so the next launch compares it. The path that ends with an error does not settle and leaves the run listed for the same reason.

Accept, called by `push_run_with` in src/launcher/push.rs when `ack_planted` is set, before the refusals that depend on the remote or the branch, so that the answer counts even when nothing can be pushed. Look under the lock, take the git-relevant findings of this run against its own baseline and the project's open entries, write these entries as they are now into the run's baseline and into the normal state, and remove them from the open ones. Keep the `push-ack-planted` log line with its count. The planted-file gate after it stays and compares again. If the acknowledgment cannot be saved, the push fails with that reason.

`planted_findings` in push.rs keeps comparing with the run's baseline. The baselines of one-off runs are taken of a fresh clone per run and stay as they are. Offer one read-only question for task 3: which entries are open in this project at this moment, runs not compared yet included, with an error when the record cannot be used.

Correct the texts. docs/DRIVER-SANDBOX.md, section "Planted-file guard": a paragraph on the comparison across runs, what stays open, what an acknowledgment does and for how long, and that putting the entry back also settles it. docs/CONFIGURATION.md, the paragraph on a changed remote: one acknowledgment is enough. The help text of `--ack-planted` in src/cli.rs and the legend of `push-ack-planted` in the LOG.md template: the owner accepts the findings, whether or not something is pushed.

Existing tests keep their meaning, above all `a_missing_push_remote_names_the_mirror_and_the_remedy`, `strict_mode_without_a_baseline_still_refuses` and `an_acknowledged_push_with_nothing_to_push_lifts_the_park`.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib launcher:: -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test launcher_push -- --test-threads=4</automated>
    <automated>grep -c "mod across_runs" src/launcher/push/planted.rs # [HEAD=0 EXPECT>=1 @95482f5a]</automated>
    <automated>grep -c "across runs" docs/DRIVER-SANDBOX.md # [HEAD=0 EXPECT>=1 @95482f5a]</automated>
  </verify>
  <done>Two runs of one project through the binary show each behavior above; the first test was seen failing on the item's starting commit; the honest cases push with nothing listed; the docs say what an acknowledgment does.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: A git config is compared by its content, also when it is a link (F2)</name>
  <files>src/launcher/push/planted.rs, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    In a table over the places a git config can have (the project's own, `config.worktree`, that of a nested repository, of a submodule, and an included file):
    - `a_config_that_is_a_link_is_compared_by_what_it_leads_to`: the content behind the link changed, the link did not; the finding names the file and its keys and is git-relevant
    - an unchanged linked config lists nothing, and a changed one is judged like the same change in a regular file at that place
    - a hook folder that a linked config names is compared like one a regular config names
    - a link to nothing, to a folder, to itself, or to a file above the size limit is recorded as what it is, and a change between these is a finding
    - a baseline without the content of a linked config is judged for that file as if there were no earlier record
  </behavior>
  <action>
Check both parts of the finding against the code as task 1 left it. For a config behind a `.git` pointer, run `a_git_directory_behind_a_pointer_or_a_link_is_compared_in_full` and confirm that it covers a pointer file and a link, at the top and nested, with a changed config and a new hook; if so, no code changes for that part and the summary names the test as the proof. If a combination is missing, add it to that test.

For a config that is a link, record next to the `Symlink` entry the content the link leads to, under the key that included files already have, together with everything that content includes, to the same depth. Read it with the limits that hold for included files: a regular file, at most `MAX_CONFIG_BYTES`, opened without waiting on it. Use the content wherever a regular config is used: for the folders in `core.hooksPath`, for the search for keys that run programs, and for the entry a finding belongs to, so that task 1 keeps it open or accepts it like any other. The link itself stays recorded by its target, and strict mode lists what it lists today.

Raise the snapshot version only if an older baseline would otherwise be misread; the versions read today stay readable.

Correct the module comment of planted.rs, which says that links are never followed, and the bullet on git directories in docs/DRIVER-SANDBOX.md: links are recorded by their target, and a git config that is a link by its content as well.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib launcher::push::planted -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test launcher_push -- --test-threads=4</automated>
    <automated>grep -c "fn a_config_that_is_a_link_is_compared_by_what_it_leads_to" src/launcher/push/planted.rs # [HEAD=0 EXPECT>=1 @95482f5a]</automated>
  </verify>
  <done>The new table test was seen failing on the item's starting commit and passes; the pointer part is proved by a named test; the module comment and the docs match the code.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: A landing runs the hooks the project had when the run was started (F3)</name>
  <precondition>Item 261226-ljd is merged: `grep -c "fn run_undisturbed" src/launcher/process.rs` answers at least 1. If not, stop and report.</precondition>
  <files>src/oneoff/hooks.rs, src/oneoff/mod.rs, src/oneoff/launch.rs, src/oneoff/land.rs, src/oneoff/resolve.rs, src/oneoff/recycle.rs, src/oneoff/testing.rs, tests/oneoff_e2e.rs, tests/quit.rs, tests/spawn_seam_guard.rs, docs/CONFIGURATION.md, docs/ARCHITECTURE.md</files>
  <behavior>
    With hooks that only create a file in the test's temporary folder, for a landing that fast-forwards and for one that merges first:
    - a hook the project had at dispatch runs, from `.git/hooks`, from a relative and from an absolute `core.hooksPath`, with its own path as its name, so that it finds a helper file beside it
    - a hook that was not there at dispatch, one with other content, and one with another executable bit does not run; the checkout is landed all the same, and the message and the record name the hook and the reason
    - with another hook folder than at dispatch no project hook runs, and the message says so
    - a hook that the landed commits add, change or remove does not run at that landing, also when it is reached through a link or its name differs in case only
    - the other hooks of the same project still run when one of them does not
    - an entry that is open in the project's planted-file record is not recorded as a hook of the project
    - without a hook record, or with one that cannot be read, the landing succeeds, runs no project hook and says why
    - a slimmed run keeps the hook record and lands by the same rules
    - a landing that only moves a ref, and every push, runs no hook, as today
  </behavior>
  <action>
Rule: a hook runs at a landing only when it is proved to be the one the project had when the run was started. Everything unclear means that it does not run and that the message says so; the landing itself goes on.

Record. In a new module src/oneoff/hooks.rs, write `<run-dir>/project-hooks.json` once, in `run_session` in src/oneoff/launch.rs, before the first sandbox of the run (that is, before `resume_master` as well). It holds the hook folder as git names it for the project, and per hook in it the hash of the content behind links, the resolved path and the executable bit; the same for the other files of that folder, and for hooks of the same name one folder up when the folder is named `_`, the layout in which husky keeps the project's own hooks. Ask git with `rev-parse --git-path hooks` in the project, with the user's own configuration and the environment the fast-forward uses, because the hardened call answers with the setting it replaces; join a relative answer to the project. Limit the number of files; above the limit the hooks count as not known. Ask task 1's read-only question first: an open hook is left out, and when the `.git` entry, a git config or an included config is open, or the question ends in an error, no hook is recorded. Failing to write the file does not stop the run; it is logged, and the landing treats it as a missing record.

Compare. In `fast_forward_checkout`, right before the merge starts, ask git for the folder again and compare folder, hooks, neighboring files and modes with the record. Read the names the landing changes with a hardened `diff --name-only -z --no-renames` from the branch's tip to the new commit; a failure or a name that cannot be decoded means not known. A hook is touched when a changed name is the hook, a folder or link on the way to it, its resolved path, a neighboring file, or its counterpart one folder up; compare without regard to ASCII case. A changed name that the project's git config includes counts as a changed folder.

Run. When everything is the same and untouched, start the user's own git merge exactly as before. Otherwise add `-c core.hooksPath=` with a folder in the run dir that holds one small `sh` script per hook that may run, which replaces itself with the original hook and passes its arguments on; with none, the folder is empty. The original keeps its own path as its name, and git started by a hook gets the same setting. Quote the path for the shell byte by byte. Remove the folder after the merge, and keep it while git was left running. Return the names of the hooks a fast-forward starts (`post-merge`, `post-index-change`, `reference-transaction`, `pre-auto-gc`) that were present and did not run, with the reason; both callers, in land.rs and resolve.rs, put them into the message and the landing's record, escaped like other names, with the note that the owner can look at the hook and run it himself.

Add `project-hooks.json` to the files `slim_keeps` in src/oneoff/recycle.rs keeps. Let `World` in src/oneoff/testing.rs write the record for the runs it builds. In tests/quit.rs, `quitting_during_a_landing_says_that_it_landed` makes its hook before the run is recorded, with the same purpose and assertions. In tests/spawn_seam_guard.rs, add a row with a reason for the new unhardened question, and correct the reason of `fast_forward_checkout`.

Correct the docs. docs/CONFIGURATION.md: the `ff` bullet, the final step of the other two ways, and the list of files in a run dir. docs/ARCHITECTURE.md: the landing paragraph and the list of parts.
  </action>
  <verify>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e land -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test quit -- --test-threads=4</automated>
    <automated>CARGO_BUILD_JOBS=3 rtk bypass cargo test --test spawn_seam_guard --test async_blocking_guard --test ui_thread_blocking_guard --test oneoff_runtime_seam_guard</automated>
    <automated>grep -c "project-hooks.json" docs/CONFIGURATION.md # [HEAD=0 EXPECT>=1 @95482f5a]</automated>
  </verify>
  <done>A project's own hooks run at a landing as before; every other case lands without them and says which and why; the tests for hooks that do not run were seen failing on the item's starting commit; no existing test was dropped or loosened.</done>
</task>

</tasks>

<threat_model>
ASVS level 1; a threat rated high has to be mitigated before the item is done.

## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project checkout → host git | files of the checkout decide which programs git starts on the host |
| one run → the next | the state a run leaves is the state the next one starts from |
| landed commits → checkout | commits of a one-off run change files that git or a hook reads |
| record files → launch, push, landing | what is read back from disk decides whether something runs or is pushed |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-rff-01 | Tampering | normal state in `planted-known.json` | high | mitigate | a run's git-relevant changes keep their older entry until accepted or gone; a run that was not compared stays listed and is compared at the next launch |
| T-rff-02 | Tampering | the record files themselves | high | mitigate | they lie outside every sandbox bind, have mode 0600 and are replaced whole; one that cannot be used never counts as unchanged |
| T-rff-03 | Repudiation | accepting findings | medium | mitigate | only the owner's flag accepts, exactly the entries listed under the lock at that moment, with a log line; a later change is a finding again |
| T-rff-04 | Tampering | git config that is a link | high | mitigate | the content behind the link is recorded and judged like that of a regular config |
| T-rff-05 | Elevation of privilege | hooks at the fast-forward | high | mitigate | a hook runs only when folder, content and mode equal the record from dispatch and the landed commits do not touch it; otherwise git gets a folder of the launcher's own |
| T-rff-06 | Tampering | scripts that start the original hook | medium | mitigate | they are made by the host in the run dir, hold one quoted path, and are removed after the merge |
| T-rff-07 | Denial of service | large checkouts, large hook folders, two launches at once | medium | mitigate | one look per operation within the existing walk limits, a limit on recorded hook files, and a lock with a bounded wait and a clear error |
| T-rff-08 | Denial of service | honest projects | medium | mitigate | one acknowledgment or putting the entry back settles a finding for good; changes between runs, plain data and unchanged hooks need no answer |
| T-rff-09 | Spoofing | hook names in messages | low | mitigate | names go through the existing escaping before they are shown or recorded |
| T-rff-SC | Tampering | cargo dependencies | high | mitigate | no package is added or updated: Cargo.toml and Cargo.lock stay as they are, and the closing clippy runs use --locked |
</threat_model>

<verification>
Before the first edit: confirm each finding against the code of the item's starting commit, and see each finding's test fail there; say in the summary how, with test name and message. Where nothing has to change, name the test that proves it.

At the end, one cargo command at a time, each checked by its exit status:

- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib launcher:: -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib oneoff:: -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --lib driver_templates -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --test launcher_push --test launcher_e2e --test launcher_degraded -- --test-threads=4`
- `CARGO_BUILD_JOBS=3 rtk bypass cargo test --test oneoff_e2e --test quit -- --test-threads=4`
- the guards spawn_seam_guard, async_blocking_guard, ui_thread_blocking_guard, oneoff_runtime_seam_guard and late_answer_guard, and the lib test render_escape_guard, because new texts are shown
- `cargo fmt --check` and `heavy cargo clippy --locked --all-targets -- -D warnings`
- `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings` and the same for `aarch64-apple-darwin`

For each new check (the older entry kept at begin and at settle, the list of runs not compared, the unusable project record, the content behind a linked config, the comparison of folder, content and mode of a hook, the names the landed commits change, the missing hook record), remove it once and note which test fails with which message.

Read all new comments, test names, docs and commit messages once more against the rules in the context section.
</verification>

<success_criteria>
- Each of F1, F2 and F3 has a test that was seen failing on the item's starting commit and passes now, or a named test that proves that nothing had to change; no existing test was dropped or loosened
- The next run of a project is compared with the state before the last one, for everything the owner has not accepted; an ordinary project launches and pushes with nothing listed
- One `--ack-planted` settles a finding for the run, its relaunches and the runs after it
- A git config is compared by its content in every place and form the check knows
- A landing runs the hooks the project had when the run was started, and names every hook of a fast-forward that it did not run
- docs/DRIVER-SANDBOX.md, docs/CONFIGURATION.md and docs/ARCHITECTURE.md say what the program does now
- One commit per finding, path-scoped, conventional, with both trailers; `git status` is clean except for the summary
</success_criteria>

<output>
Create `.planning/quick/261226-rff-review-findings-round-3-set-6-the-planted-file-baseline-hold/261226-rff-SUMMARY.md` with `status: complete` in its frontmatter and do not commit it. Per finding: the commits, the tests seen failing with their messages, and the user-visible changes. Also: the public API changes, the checks that were removed once to see a test fail, and what was not checked. It is published: no private paths or names, US spelling, and only what holds now.
</output>
