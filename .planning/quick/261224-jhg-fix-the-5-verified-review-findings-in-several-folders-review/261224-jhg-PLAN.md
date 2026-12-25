---
quick_id: 261224-jhg
mode: quick-batch
phase: quick-261224-jhg
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - scripts/pre-tag-check.sh
  - scripts/pre-tag-check.Dockerfile
  - tests/pre_tag_check.rs
  - docs/TESTING.md
  - src/action.rs
  - src/app.rs
autonomous: true
requirements: [F1, F2, F3, F4, F5]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "F1: a container run lints with the stable toolchain of the same UTC day, and every run prints the rustc and clippy versions it uses."
    - "F2: Ctrl-C, SIGTERM or a closed terminal during the gate run stops the container before the script ends, and a new run is refused while a container of an earlier one is still there."
    - "F3: after a container run the gate logs are on the host, at the path the summary prints."
    - "F4: a container run without the floor toolchain fails, and gate 2 fails in both modes when the msrv job of release.yml installs another toolchain than the manifest floor."
    - "F5: the action of the new-run check carries only what its handler uses."
  artifacts:
    - path: scripts/pre-tag-check.sh
      provides: "A named, stoppable container run with host logs; a gate 2 that cannot be skipped in the container"
      contains: "gsdmm-pretag-run"
    - path: scripts/pre-tag-check.Dockerfile
      provides: "A toolchain layer that is rebuilt once a day"
      contains: "ARG RUST_STABLE_STAMP"
    - path: tests/pre_tag_check.rs
      provides: "Tests of the script on a fake container runtime and fake cargo and rustup"
      contains: "stopping_a_container_run_stops_its_container"
  key_links:
    - from: scripts/pre-tag-check.sh
      to: scripts/pre-tag-check.Dockerfile
      via: "--build-arg RUST_STABLE_STAMP, the UTC date"
    - from: scripts/pre-tag-check.sh
      to: .github/workflows/release.yml
      via: "gate 2 reads the toolchain of the msrv job"
    - from: tests/pre_tag_check.rs
      to: scripts/pre-tag-check.sh
      via: "runs a copy of the script beside a copy of release.yml in a temp folder"
---

<objective>
Fix the 5 verified review findings on the release rehearsal and one action (review findings set 02): 4 Minor, 1 Nit.

Purpose: a green container run means what it says, a stopped one is really stopped, and a failed one leaves its logs.
Output: the changed script and Dockerfile, a test file that runs the script without a container, and one field less in an action.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | the container lints with a cached, outdated stable toolchain | 2 |
| F2 | Minor | Ctrl-C does not stop the container gate run | 1 |
| F3 | Minor | container mode points at gate logs that are already deleted | 1 |
| F4 | Minor | a skipped MSRV gate still yields a green container run | 2 |
| F5 | Nit | `DriverNewRunChecked` carries warnings that nobody reads | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@scripts/pre-tag-check.sh
@scripts/pre-tag-check.Dockerfile
@.github/workflows/release.yml

`src/app.rs` has 11,500 lines. Read it by function with grep and a line range, never whole.

<sibling_items>
- `261224-jhf` (review findings set 01) also edits `scripts/pre-tag-check.sh` (gate 5 and some comments), `release.yml` and `docs/TESTING.md`. It pins the actions to commit SHAs, so the msrv job then reads `dtolnay/rust-toolchain@<sha>` with a `toolchain: 1.89.0` input. Neither item needs the other: the parser of F4 reads both forms, and whoever comes second keeps the other's text. The stale line numbers in the script's comments, gate 5 and the text of AGENTS.md belong to that item.
- `261224-jhh` and others edit single functions of `src/app.rs` and `src/action.rs`. F5 is four small edits there; move and reformat nothing else.
- No earlier batch covers one of these findings.
</sibling_items>

<planner_findings>
Checked at 73942a76: all 5 findings apply. Tried with small scripts and a stock Debian image, without building anything:

1. F2: a script that starts the runtime client with `&`, waits with `wait "$!"` and kills the container by name from its trap ends at once with 130 or 143 and leaves no container, for a signal to the process group (Ctrl-C) and for one to the script alone. A background job of a non-interactive bash ignores SIGINT, so the client does not die first.
2. F2: a signal can come before the container exists; the kill then fails. Repeating it every 0.2 s while `jobs -pr` still lists the client closes that gap.
3. F3: a host folder mounted at its own path, `-v "$D:$D"`, is writable for the passed uid and leaves the container's `/tmp` at mode 1777. The inner summary then prints a path that is right on the host too.
4. F2: `container inspect` of an absent name fails with docker (1) and with podman (125).
5. F4: one awk pass finds the toolchain in both forms, with mawk and with gawk.
6. F1: `docker build --check` accepts the present Dockerfile without a warning and takes 3 seconds.
7. The script finds release.yml from its own location, and `PRE_TAG_CONTAINER_RUNTIME` takes any program. So a test can run a copy of the script in a temp folder with a fake runtime, in well under a second.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F2: SIGHUP is trapped like INT and TERM, since a closed terminal leaves the container behind for the same reason.
- F2: the container is called `gsdmm-pretag-run`, like the two volumes. An existing one ends the run, also with `--clean`, before anything is built, wiped or chowned. The script names the command that removes it and does not remove it itself, because it may be a live run.
- F2: only the gate run becomes interruptible. The size check before it and the report after it are short.
- F3: the log folder has the same path inside and outside.
- F4: the msrv check compares major and minor, as the msrv job itself does, and runs in a bare run as well, because a stale job fails the tag either way. The compile check still runs, so the operator sees both results.
- F1: the versions are printed by the gates script itself, so a bare run shows them too.
- F1: the daily toolchain layer makes the BuildKit cache grow; the script still does not prune that cache, and its storage comment says so.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, and see them fail.
- Never run the real `./scripts/pre-tag-check.sh --container` or `--clean`: a full run compiles for a long time, and it is left to the next release. The tests use the fake runtime only.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config, `~/.gsd` or registered projects. A process a test starts is ended by its recorded pid. Never pkill or killall by pattern, never touch a container that is not yours, never restart live services.
- The script stays portable to mawk and keeps its style: tabs, `set -u` only, comments that say why.
- Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), one or more per task, each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F2, F3: a container run that can be stopped and leaves its logs</name>
  <files>tests/pre_tag_check.rs, scripts/pre-tag-check.sh, docs/TESTING.md</files>
  <behavior>
    tests/pre_tag_check.rs, new, `#![cfg(target_os = "linux")]`. One helper builds a temp folder with copies of the script, the Dockerfile and release.yml at their relative paths, a folder of fake programs and a `TMPDIR` of its own, and removes every `PRE_TAG_*` variable from the environment, because this test also runs inside the real container. The fake runtime logs each call, answers `container inspect` with a failure unless told otherwise, and for a `run` with `--name` starts a `sleep` in its own session (`setsid`), as a daemon would, and records its pid; `kill` ends that pid. A guard ends the sleep when a test fails.
    - `stopping_a_container_run_stops_its_container` (the tracer): SIGINT to the process group ends the script within seconds with 130, SIGTERM to the script alone with 143, SIGHUP with 129. Each time the log has a `kill` of `gsdmm-pretag-run`, the sleep is gone, and no report run follows. Once with a client that needs a second before the container exists. bash cannot trap a signal that was ignored when it started, so leave SIGINT out, with a printed note, when `SigIgn` in `/proc/self/status` has it. Fails today.
    - `a_container_run_is_refused_while_another_one_is_there`: `container inspect` succeeds. Exit 1, the message names the container and the command that removes it, and the log has no `build`, `volume` or `run`. The same with `--clean`.
    - `the_gate_logs_of_a_container_run_are_on_the_host`: the fake container writes `gate4-test.log` into the folder that `-e PRE_TAG_LOG_DIR=` names and exits 1. The script exits 1, prints that folder, and the file is there. The folder is mounted at its own path, and no `TMPDIR` is passed. When the container writes nothing, the script says so and leaves no empty folder. Fails today.
  </behavior>
  <action>
F2. Hold the container name `gsdmm-pretag-run` in one variable beside the volume names, and add it to the ownership comments. Before the clean step, refuse with a HARD ERROR and exit 1 when `container inspect` finds that name: another run is going on, or the rest of one, and both would work on the same cache volumes. Say how to remove it.

Start the gate run with `--name`, in the background, wait for it with `wait` on its pid, and take CONTAINER_RC from that. Set the traps for INT, TERM and HUP just before the start and take them back after the wait. The handler first ignores the three signals, so a second Ctrl-C does not end the kill. It then repeats the runtime's `kill` with that name until it succeeds, the client is gone or 10 seconds are over. It says that the run was stopped and certified nothing, prints where the logs are, and exits with 128 plus the signal number. If the container could not be stopped, it does not wait for the client and prints the command to run by hand. A comment says why neither a trap around a foreground client nor `--init` is enough: bash runs a trap only after the foreground child has ended, and an init process signals only the shell below it. Extend the exit-status line of `--help`.

F3. Just before the gate run create a host folder with `mktemp -d` and the name pattern the bare run uses; a failure is a HARD ERROR. Mount it at the same path and pass that path as PRE_TAG_LOG_DIR. Where LOG_DIR is set, use PRE_TAG_LOG_DIR when it is given and writable. When it is given and not writable, which happens with a rootless runtime that maps the uid, say in one line that the logs stay in the container and go on with `mktemp` as today. One small helper prints the log location for the closing banner and for the signal handler: it removes the folder if it is empty and says that no logs were written, else it prints the path. Describe the variable in the header beside PRE_TAG_CHECK_IN_CONTAINER, with the reason why TMPDIR is not used: the tests would put their temp folders on that mount.

In docs/TESTING.md add a row for `pre_tag_check.rs` to the table of integration test files: the release rehearsal script on a fake container runtime and fake tools.

Commits: `fix(release)` for F2 and for F3, each with its tests.
  </action>
  <verify>
    <automated>heavy cargo test --test pre_tag_check</automated>
    <automated>bash -n scripts/pre-tag-check.sh</automated>
    <automated>grep -v '^[[:space:]]*#' scripts/pre-tag-check.sh | grep -c 'gsdmm-pretag-run' # [HEAD=0 EXPECT>=1 @73942a76]</automated>
    <automated>grep -v '^[[:space:]]*#' scripts/pre-tag-check.sh | grep -c 'PRE_TAG_LOG_DIR' # [HEAD=0 EXPECT>=2 @73942a76]</automated>
  </verify>
  <done>A stopped run leaves no container, no second run starts on the volumes of a live one, and the printed log path exists on the host. The tracer test was seen failing first.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F1, F4: the toolchains are the ones CI uses</name>
  <files>scripts/pre-tag-check.sh, scripts/pre-tag-check.Dockerfile, tests/pre_tag_check.rs</files>
  <behavior>
    The helper of Task 1 gets fake `cargo`, `rustc` and `rustup` on PATH for runs of the gates themselves. `cargo metadata` answers with a version and a rust-version, `rustup target list --installed` with the targets of release.yml, and everything else succeeds. `jq` is the real one: without it the tests print SKIP, but fail when `CI` is set, as in tests/prompt_acceptance.rs.
    - `the_stable_toolchain_of_the_image_is_at_most_a_day_old`: the logged `build` call has `RUST_STABLE_STAMP=` with a date of the form YYYY-MM-DD. In the Dockerfile the `ARG` stands directly before the RUN with `--default-toolchain stable`, and that RUN uses the value. Fails today.
    - `a_missing_floor_toolchain_fails_inside_the_container_and_is_skipped_outside`: `rustup toolchain list` without the floor. With PRE_TAG_CHECK_IN_CONTAINER=1 gate 2 is FAILED and the exit is 1; without it, SKIPPED and 0. With the floor installed gate 2 passes in both, and the output has the rustc and clippy versions. Fails today.
    - `a_msrv_job_on_another_toolchain_fails_gate_2`, a table over the copy of release.yml. As it is, and with a SHA ref and a `toolchain:` input that names the floor: PASS. An older ref, a SHA ref with an older input, a SHA ref without one, and a job without the step: FAILED with exit 1, also in a bare run, and the message names both versions or says that none was found. Fails today.
  </behavior>
  <action>
F1. In the Dockerfile declare the build arg RUST_STABLE_STAMP directly before the rustup RUN and print it as the first command of that RUN, so that a new value rebuilds the layer. The script takes the UTC date once and uses it in the printed build line and in the call. The comment at the build step says "near-instant" and the one at the image prune says "after a Dockerfile edit": both are now true only within a day, so correct them. Add the growth of the builder cache to the storage comment in the header. After the log folder is set, print `rustc --version` and `cargo clippy --version`.

F4. In gate 2 a missing floor toolchain is FAILED when PRE_TAG_CHECK_IN_CONTAINER is set, as gate 7 does it, with a message that names the pin in the Dockerfile and the msrv job as the two places to change. A bare run still skips. Then compare the floor with the toolchain that the msrv job of release.yml installs: in that job take the `uses:` line of `dtolnay/rust-toolchain`, where a `toolchain:` input wins over the ref, skip comment lines, and drop quotes and trailing comments. Compare major and minor. A difference, or no such step, makes gate 2 FAILED in both modes, whatever the compile check said, and the note keeps both reasons. A gate that cannot say what CI installs must not pass. Without a rust-version in the manifest the comparison is left out, because the gate has failed already.

Correct the texts that are wrong afterwards: the gate 2 comment, the line of gate 2 in `--help`, and in the Dockerfile the sentences about a moved floor. They should say that the pin mirrors the toolchain of the msrv job, that both move with the floor, and that gate 2 fails when one was forgotten.

Commits: `fix(release)` for F1 and for F4.
  </action>
  <verify>
    <automated>heavy cargo test --test pre_tag_check</automated>
    <automated>bash -n scripts/pre-tag-check.sh</automated>
    <automated>docker build --check -f scripts/pre-tag-check.Dockerfile scripts</automated>
    <automated>grep -v '^#' scripts/pre-tag-check.Dockerfile | grep -c 'RUST_STABLE_STAMP' # [HEAD=0 EXPECT>=2 @73942a76]</automated>
    <automated>grep -c 'mismatch as a SKIP' scripts/pre-tag-check.Dockerfile # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The image has the stable toolchain of the day, the versions are in the output, and no container run is green without the MSRV check or with a stale msrv job.</done>
</task>

<task type="auto">
  <name>Task 3: F5: no warnings in the new-run check</name>
  <files>src/action.rs, src/app.rs</files>
  <action>
Remove the warnings field from `Action::DriverNewRunChecked`, its collection in `App::request_new_run_check`, which then yields only the problems, and the pattern in `App::update` that discards it. The doc comment of the variant says what the action carries: the problems, which block the launch; the warnings are listed by the launch form from its own preflight. `finish_new_run_check` says this already and stays as it is. No new test: the compiler finds every use, and the existing flow tests cover the check.

Commit: `refactor(driver-tab)`.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- launcher_new_run</automated>
    <automated>grep -c 'warnings: _' src/app.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'the warnings do not' src/action.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The action carries alias, run id and problems, and the new-run tests pass.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| container to host | the gate run writes its logs into a host folder |
| script to container runtime | the script kills a container by name, on a machine with other containers |
| release.yml to gate 2 | a value read from the workflow decides whether the rehearsal passes |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhg-01 | D | `kill` by name | medium | mitigate | one fixed name of this script, never a pattern or a label; an existing container is reported, not removed (Task 1) |
| T-jhg-02 | T | log folder mount | low | mitigate | a new folder from `mktemp -d` with mode 700, only for logs; nothing on the host reads it back (Task 1) |
| T-jhg-03 | S | green run on a wrong toolchain | medium | mitigate | daily stamp, printed versions, gate 2 fails when it cannot say what CI installs (Task 2) |
| T-jhg-04 | T | value from release.yml | low | mitigate | only compared and printed, never run or passed to a shell (Task 2) |
| T-jhg-SC | T | crate installs | high | mitigate | no dependency is added or updated; the rustup source in the image stays the same |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`: a release has failed on a Windows-only dead-code warning before.
3. `cargo fmt --check`, and a clean `git status` apart from the SUMMARY.
4. Only a real build shows that the changed Dockerfile works; it downloads and compiles nothing. Build it once with the label and image name the script uses, today's stamp and the targets from release.yml, then run `rustc --version && cargo clippy --version` in it with `--rm`. If docker or the network does not answer, say in the SUMMARY that this is left to the next release rehearsal.
5. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed.
</verification>

<success_criteria>
- All 5 findings are fixed at their cause, or named in the SUMMARY with the reason.
- No container run is green when a gate CI relies on was skipped or ran with another toolchain than CI installs.
- After Ctrl-C nothing of the run is left but its logs.
- The tests of the script need no container runtime and leave no process or folder behind.
</success_criteria>

<output>
Create `.planning/quick/261224-jhg-fix-the-5-verified-review-findings-in-several-folders-review/261224-jhg-SUMMARY.md` in the worktree, with `status: complete` in its frontmatter, and do not commit it: one line per finding with its commit, the failing assertions seen first, the inferred decisions, the result of the image build, and the public-API change for the next minor release (`Action::DriverNewRunChecked` without its warnings). End the report with worktree path, branch, commit list and test results.
</output>
