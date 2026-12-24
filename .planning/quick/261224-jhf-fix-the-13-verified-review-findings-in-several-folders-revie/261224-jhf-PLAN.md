---
quick_id: 261224-jhf
mode: quick-batch
phase: quick-261224-jhf
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - AGENTS.md
  - CONTRIBUTING.md
  - Cargo.toml
  - .gitignore
  - .github/workflows/release.yml
  - docs/RELEASE.md
  - docs/DEVELOPMENT.md
  - docs/TESTING.md
  - docs/GETTING-STARTED.md
  - docs/GSD-CORE-SYNC.md
  - docs/GSD-CORE-SYNC-ARCHIVE.md
  - docs/SCRIPTING.md
  - scripts/pre-tag-check.sh
  - scripts/pre-tag-check.Dockerfile
  - scripts/install-conformance-oracle.sh
  - scripts/launcher-acceptance.sh
  - scripts/prompt-acceptance.sh
  - src/agent_skill.md
  - src/text.rs
  - tests/common/mod.rs
  - tests/launcher_acceptance.rs
  - tests/prompt_acceptance.rs
  - tests/driver_router_conformance.rs
  - tests/status_cli.rs
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-a-structured-output-injection.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-b-claudemd-autoloaded.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-c-safemode-no-claudemd.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-d-toolresult-silently-dropped.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-e-disable-claude-mds-env.ndjson
files_deleted:
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-a-structured-output-injection.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-b-claudemd-autoloaded.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-c-safemode-no-claudemd.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-d-toolresult-silently-dropped.ndjson
  - .planning/milestones/v2.0-phases/21-llm-goal-layer-prompt-injection-hardening/transcripts-raw/21-e-disable-claude-mds-env.ndjson
autonomous: true
requirements: [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13]
must_haves:
  truths:
    - "F10: both acceptance harnesses and their tests work on the committed evidence, wherever a milestone archive has moved it, and fail loudly when it is missing."
    - "F9: the oracle script names the version of an installed gsd-core folder and says when it differs from the synced one."
    - "F11: raw transcripts are ignored in every phase folder, also after a milestone is archived."
    - "F3: every action of the release workflow is pinned to a commit, and the job that holds the registry token restores no cache and builds from the committed lockfile."
    - "F12: the release gate and the local rehearsal lint the tests too."
    - "F1: an agent that opens the repository reads about 1,000 tokens of rules that hold today, and finds the release procedure in one linked file."
    - "F7: a sync reads the current state and the last delta only; older deltas are in an archive file that loses nothing."
  artifacts:
    - path: docs/RELEASE.md
      provides: "The release procedure, the single source of it"
      contains: "pre-tag-check.sh --container"
    - path: docs/GSD-CORE-SYNC-ARCHIVE.md
      provides: "Closed sync deltas and finished follow-ups"
      contains: "The v1.24.0 delta"
    - path: scripts/launcher-acceptance.sh
      provides: "phase_dir, which finds the evidence of a phase before and after its archive"
      contains: "phase_dir()"
    - path: Cargo.toml
      provides: "Smaller debug info in dev and test builds"
      contains: "line-tables-only"
  key_links:
    - from: scripts/prompt-acceptance.sh
      to: scripts/launcher-acceptance.sh
      via: "sources it and takes phase_dir from it"
    - from: tests/prompt_acceptance.rs
      to: tests/common/mod.rs
      via: "one lookup of the phase folder for both test files"
    - from: AGENTS.md
      to: docs/RELEASE.md
      via: "its Release Process section links there"
    - from: scripts/pre-tag-check.sh
      to: .github/workflows/release.yml
      via: "gates 3, 4 and 5 run the same commands as the publish job"
---

<objective>
Fix the 13 verified review findings on repository files outside the product code (review findings set 01): 10 Minor, 3 Nit.

Purpose: proofs that ran are run again, the release job trusts only what is pinned, and the files every agent reads say what is true and nothing else.
Output: working acceptance harness tests, a pinned and stricter release workflow, a short AGENTS.md with a separate release document, a split sync record, corrected docs.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | AGENTS.md is 14.7 KB, mostly stale stack research and placeholders | 3 |
| F2 | Minor | dev and test builds carry full debug info, which makes `target/` very large | 1 |
| F3 | Minor | the release workflow uses movable action refs, a cache in the token job, and builds without `--locked` | 2 |
| F4 | Minor | STATE.md has grown to 150 KB and is never pruned | 3 and coordinator step |
| F5 | Minor | DEVELOPMENT.md names a log file that does not exist | 3 |
| F6 | Minor | GETTING-STARTED.md says a running TUI must be restarted after `add` | 3 |
| F7 | Minor | GSD-CORE-SYNC.md is 175 KB, mostly closed history | 3 |
| F8 | Minor | the `status --json` example shows a `next.detail` the program never prints | 3 |
| F9 | Minor | the oracle script cannot name the version of an installed gsd-core | 1 |
| F10 | Minor | the acceptance harnesses look for evidence at a path that was archived; their tests skip silently | 1 |
| F11 | Nit | five raw transcripts are tracked although `.gitignore` meant to keep them out | 1 |
| F12 | Nit | the release gate does not lint tests | 2 |
| F13 | Nit | script comments cite wrong gate counts and line numbers | 2 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@.github/workflows/release.yml
@scripts/install-conformance-oracle.sh
@tests/launcher_acceptance.rs
@docs/DEVELOPMENT.md

Read the rest by section when a task needs it. `docs/GSD-CORE-SYNC.md`, `scripts/pre-tag-check.sh`, `scripts/prompt-acceptance.sh`, `docs/TESTING.md` and `docs/GETTING-STARTED.md` are long: use grep and line ranges, never read them whole. Do not read the transcripts of F11.

<sibling_items>
- `261224-jhg` (review findings set 02) also edits `scripts/pre-tag-check.sh`, `scripts/pre-tag-check.Dockerfile` and `docs/TESTING.md`: container handling, gate 2 and a new `tests/pre_tag_check.rs`. Neither item needs the other. Its gate 2 reads the toolchain of the msrv job from both forms, ref and `toolchain:` input. Whoever comes second keeps the other's text. If `tests/pre_tag_check.rs` exists in your base, run it after Task 2: it works on a copy of release.yml, and a case that edits the old action ref in that copy then needs the new form.
- Earlier batches, already merged or merging: `261223-oae` corrected the `.planning/` half of F6 in GETTING-STARTED.md (covered, do not redo) and edited Cargo.toml; `261223-oaf` made `cargo clippy --all-targets` clean; `261223-oai` and `261224-09a` edit other parts of SCRIPTING.md; `261224-09b` edits section 2 of GETTING-STARTED.md; `261224-09c` renames one function in GSD-CORE-SYNC.md. Keep their text.
- AGENTS.md was called CLAUDE.md when it was reviewed. The move is done and `/AGENTS.md` is already excluded from the crate. The content is what F1 is about.
</sibling_items>

<planner_findings>
Checked at 73942a76: all 13 findings apply, F6 by half. Tried by reading, with the harness itself and with small scripts, without compiling anything:

1. F10: the evidence is in `.planning/milestones/v2.0-phases/28-sandboxed-driver-launcher` and `.../29-master-prompt-run-templates`. With `ACCEPTANCE_DIR` pointed there, `check` gives exit 0 for l1 l2 l3 l4 l5 l7 l8 d33, exit 0 for h1 h3 h4 o1, and exit 1 with `RESULT FAIL` for h2, which is the verdict recorded for h2. Both selftests and all fake-tool rehearsals pass with the archived folder. So the revived tests need no product change.
2. F10: the "existing evidence is never spent over" check of `run CASE` looked at the missing folder as well, so it could not protect the committed evidence.
3. F10: these tests ran in the release job before the archive; release v1.15.0 had them with the evidence at its first place and got past its test step.
4. F9: an installed gsd-core folder has a `VERSION` file (`1.25.0`, no newline at the end) and no package.json. Only the npm package has a package.json, one folder up.
5. F3: `dtolnay/rust-toolchain` asks for a commit from the history of its master branch when it is pinned, because commits of its version branches are garbage-collected. `toolchain` is then a required input.
6. F3: gate 7's parser of release.yml ignores every line of the job other than the matrix and the Check, `if` and Clippy lines, so new `with:` inputs do not disturb it.
7. F1: `generate-claude-md` of gsd-core leaves a file without managed-section markers alone, but appends every missing section when one marker is left. So all of them must go, the profile block included.
8. F6: `App::reload_config_if_changed` runs in the block of the 5-second session poll. A running TUI shows a project added from another shell within about 5 seconds.
9. F5: the log appender rotates on UTC days, so the file name carries the UTC date.
10. F7: section sizes in KB: intro 7, re-measure 4, v1.25.0 24, the ten older deltas 68, the two key promotions 12, secret-bearing 5, modelled 16, pass-through 7, next sync 32.
11. F4: `state prune --keep-recent 6 --dry-run` at phase 39 gives cutoff 33 and would archive 135 entries. It does not touch the quick-task table, which is the largest part.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F1: all managed sections go, because three of them are placeholders or stale and the generator would bring them back.
- F1: the release procedure moves to docs/RELEASE.md, and AGENTS.md keeps a short "Release Process" section that links there, since other instructions name that section.
- F2: line tables instead of no debug info, so that backtraces keep file and line.
- F3: the token job runs without a cache. The other two jobs hold no token and keep it, pinned. Trusted publishing (OIDC) needs the owner's action at crates.io; the SUMMARY lists it as an optional next step.
- F4: STATE.md has one writer, the coordinator, so the pruning is a coordinator step after the merge. The rule that keeps it small goes into docs/RELEASE.md.
- F7: open items of "Next sync" keep their numbers, because ROADMAP.md and REQUIREMENTS.md cite them.
- F10: `h2` keeps its recorded FAIL; the test pins the verdict as it was measured.
- F10: `prereg_gate` stays as it is. The rubric commits name the original path, so `run d33` stays refused, which is right for a finished campaign.
- F11: the files leave the tree, not the history. A history rewrite would need a force push.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, docs, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling, no emojis.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail, and paste the failing assertion into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Never run `run CASE` of an acceptance harness outside the tests: it spends money. Never run `./scripts/pre-tag-check.sh` in any mode that starts gates. Never run `install-conformance-oracle.sh` without a temp `CLAUDE_CONFIG_DIR`.
- Tests use temp folders only, never the user's real config, `~/.gsd` or registered projects. A process a test starts is ended by its recorded pid. Never pkill or killall, never restart live services.
- A code comment says what holds now and why. Task, phase and decision numbers belong in the commit. Trim old comments only in code you change anyway, after checking that no test looks for the text. Scripts keep their style (tabs in pre-tag-check.sh and install-conformance-oracle.sh, two spaces in the harnesses).
- Conventional, path-scoped commits (`git commit -- <paths>`, `git add` only for new files), at least one per task and one per finding where files allow it, each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, STATE-ARCHIVE.md, ROADMAP.md, BATCH.json or `.planning/codebase/`. No push, tag, version bump, release or workflow run. Never stash, reset or commit what is not yours. Never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F2, F10, F9, F11: the acceptance proofs run again on the archived evidence</name>
  <files>Cargo.toml, docs/DEVELOPMENT.md, tests/common/mod.rs, tests/launcher_acceptance.rs, tests/prompt_acceptance.rs, scripts/launcher-acceptance.sh, scripts/prompt-acceptance.sh, tests/driver_router_conformance.rs, scripts/install-conformance-oracle.sh, .gitignore</files>
  <behavior>
    - `check_gives_the_recorded_verdict_of_every_committed_case` in both acceptance test files (the tracer): `check CASE` without ACCEPTANCE_DIR. l1 l2 l3 l4 l5 l7 l8 d33 and h1 h3 h4 o1 exit 0; h2 exits 1 and prints `RESULT FAIL`. Fails today, since the scripts look at the old place.
    - `the_evidence_is_found_before_and_after_a_milestone_archive`, one per script: a copy of both scripts in `<tmp>/scripts/`, since each script finds the repository from its own location. Without a phase folder: exit 2, and stderr names the folder that was looked for. With the evidence of one case under `<tmp>/.planning/milestones/vX-phases/<phase>/`: `check` of that case gives the verdict it has in the repository. A folder of the same name under `<tmp>/.planning/phases/` wins. Copy whatever else `check` reads. Fails today.
    - `the_committed_acceptance_tree_holds_no_stream_config_or_token` in both files also asserts that it walked at least one file.
    - `the_oracle_script_names_the_installed_version` in tests/driver_router_conformance.rs, a table over a temp `CLAUDE_CONFIG_DIR` with a `gsd-core/bin/gsd-tools.cjs` that prints `{}`. `VERSION` with `0.0.1`: exit 0, `installed version: 0.0.1` and the DISAGREE advisory. An empty `VERSION` beside a package.json with `0.0.2`: that version. Neither file: `unknown`, exit 0. The script installs nothing, because the folder exists. Fails today for the first row.
  </behavior>
  <action>
F2 first, before the first cargo command, so that the worktree is compiled once. Add a `[profile.dev]` table with debug set to line tables only, above the `profile.dev.package` tables. Its comment says why: full debug info makes the many test binaries very large, and line tables are enough for backtraces. The test profile inherits it. In the debugging part of docs/DEVELOPMENT.md say that a debugger needs `CARGO_PROFILE_DEV_DEBUG=full` to show variables.

F10, scripts. In scripts/launcher-acceptance.sh define `phase_dir NAME` above the assignment of PH. It prints the folder relative to the repository: `.planning/phases/NAME` if that is a directory, else the match of `.planning/milestones/*-phases/NAME`, else it writes a message with the name and both places to stderr and returns 2. Both scripts set PH with it, as a plain assignment, so that `set -e` ends the script with that status. RUBRIC_REL, ACC and COMMITTED_ACC follow from PH and stay. scripts/prompt-acceptance.sh gets the function by sourcing the first script. Exit code 2 in both header comments also covers a phase folder that was not found. Leave `prereg_gate` alone.

F10, tests. In tests/common/mod.rs add one lookup by the same rule, which takes the repository root and the phase name. It returns nothing only when `.planning/` itself is absent, and panics with both places in the message when `.planning/` is there but the folder is not, because that is how these tests turned into silent skips. Update the module comment. Both acceptance test files use it in place of their path constants, in `planning_skip_reason`, the tree and ledger tests, the rehearsals and wherever else the constant stands. The spike folders are checked the same way: absent `.planning/` is a skip, a missing folder inside it is a failure. Correct the doc comments of `planning_skip_reason`.

F9. In `version_advisory` read `VERSION` in the resolved oracle folder first, with surrounding whitespace removed, and go on to the package.json candidates when it is missing, unreadable or empty. A failed read must not end the script, which runs with `set -e`. Correct the function's comment and the message for an unknown version: neither a VERSION file nor a package.json gave one.

F11. Replace the phase-specific pattern in .gitignore by the folder name `transcripts-raw/`, so that it holds wherever a phase folder is moved, and keep the reason in its comment without the phase number. Remove the five files from the index and the tree with `git rm`. Nothing in the code reads them. The commit says that the files were meant to stay untracked until redacted.

Commits: `build` for F2, `fix(acceptance)` for F10 with its tests, `fix(oracle)` for F9 with its test, `chore(planning)` for F11.
  </action>
  <verify>
    <automated>heavy cargo test --test launcher_acceptance --test prompt_acceptance -- --nocapture # no line says that a test was skipped because the planning tree is missing</automated>
    <automated>heavy cargo test --test driver_router_conformance the_oracle_script_names_the_installed_version</automated>
    <automated>bash -n scripts/launcher-acceptance.sh && bash -n scripts/prompt-acceptance.sh && bash -n scripts/install-conformance-oracle.sh</automated>
    <automated>./scripts/launcher-acceptance.sh selftest && ./scripts/prompt-acceptance.sh selftest</automated>
    <automated>rtk bypass grep -c 'const PHASE_DIR' tests/launcher_acceptance.rs tests/prompt_acceptance.rs # each [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>out=$(git ls-files '*transcripts-raw/*') && [ -z "$out" ] # tracked files [HEAD=5 EXPECT==0 @73942a76]</automated>
    <automated>git check-ignore -q --no-index .planning/milestones/vX-phases/9-x/transcripts-raw/a.ndjson # exit [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'line-tables-only' Cargo.toml # [HEAD=0 EXPECT==1 @73942a76]</automated>
  </verify>
  <done>Every committed case is checked against its recorded verdict on each test run, a moved or missing evidence folder is found or fails, the oracle script names the installed version, and no raw transcript is tracked. The tracer test was seen failing first.</done>
</task>

<task type="auto">
  <name>Task 2: F3, F12, F13: a pinned release workflow and a rehearsal that matches it</name>
  <files>.github/workflows/release.yml, scripts/pre-tag-check.sh, scripts/pre-tag-check.Dockerfile, scripts/install-conformance-oracle.sh, CONTRIBUTING.md, docs/DEVELOPMENT.md, docs/TESTING.md</files>
  <action>
F3. Pin every action in all three jobs to a commit, with the version as a trailing comment on the same line:
- `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`
- `actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce # v7.2.0`
- `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3`
- `dtolnay/rust-toolchain@d915a31d3cb64096b97269d1c7dd6373c82e7d31 # master`, with the input `toolchain: 1.89.0` in the msrv job and `toolchain: stable` in the other two, beside the inputs that are there.
Confirm each commit once with `git ls-remote` on the action's repository: the first three against their version tags, the last one against the master branch, or, if master has moved on, as an ancestor of it. If one does not match, take the commit the tag names now and say so in the SUMMARY.

One comment at the first pin says why: a tag or branch can be moved, and the publish job holds the registry token. It also says that the rust-toolchain commit must come from that action's master branch, and that the version is then an input.

In the publish job remove the rust-cache step, with a short comment that a cache written by another run must not reach the job that holds the token, and remove the step that drops `target/package`, which was there only for the cache's cleanup. Add `--locked` to its build and test steps. The error message of the msrv check now tells the reader to update the `toolchain` input of the msrv job.

F12. The Clippy step of the publish job runs `cargo clippy --locked --all-targets -- -D warnings`. Fix what that reports at its cause; the last batch left it clean on Linux.

Gates 3, 4 and 5 of scripts/pre-tag-check.sh run the same three commands as the publish job, `--locked` included. Update everything in that file that spells them: the list in `--help`, the section titles, the summary lines, the gate comments, and the comment at the container's bind mount that says these gates can change a stale Cargo.lock: they now fail on one instead. Put the same commands into CONTRIBUTING.md (the command block and step 3 of the pull request list), docs/DEVELOPMENT.md (command table and pull request checklist; merge two table rows that become the same) and docs/TESTING.md (quality gates and the job descriptions).

F13. Comments that hold without counts and line numbers:
- scripts/install-conformance-oracle.sh: the sibling script owes the operator the result of every gate, no count; the constant extraction mirrors the block in scripts/pre-tag-check.sh that reads the same constant, no line numbers.
- scripts/pre-tag-check.sh: the reason for the missing `pipefail` is the lookup of the MSRV toolchain, whose pipeline ends in `head -1`; check that this is still so. The comment on the toolchain that CI exports names the rust-toolchain step of each job. The gate 6 comment no longer refers to the cache cleaner, and it cites docs/RELEASE.md, which Task 3 creates, instead of AGENTS.md.
- scripts/pre-tag-check.Dockerfile: the two comments that cite the action by its old refs name the `toolchain` input of the msrv job and of the cross-target job.

Commits: `ci(release)` for F3, `ci(release)` for F12 with its docs, `docs(scripts)` for F13.
  </action>
  <verify>
    <automated>python3 -c 'import yaml; d = yaml.safe_load(open(".github/workflows/release.yml")); s = d["jobs"]["publish"]["steps"]; assert not [x for x in s if "rust-cache" in x.get("uses", "")]; print(len(s), "steps")'</automated>
    <automated>rtk bypass grep -cP '^\s*-?\s*uses: (?!\S+@[0-9a-f]{40} # )' .github/workflows/release.yml # [HEAD=10 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -cE 'run: cargo (build --release --locked|test --locked --no-fail-fast|clippy --locked --all-targets -- -D warnings)$' .github/workflows/release.yml # [HEAD=0 EXPECT==3 @73942a76]; adapt the flag order here if you choose another one, and use the same order in the gates</automated>
    <automated>bash -n scripts/pre-tag-check.sh && ./scripts/pre-tag-check.sh --help</automated>
    <automated>bash -c 'XT_SCRIPT_DIR=$PWD/scripts; eval "$(sed -n "/^XT_WORKFLOW=/,/^# --container DISPATCH/p" scripts/pre-tag-check.sh)"; xt_load && printf "%s\n" "${XT_TARGETS[@]}"' # prints the same three targets as before the change</automated>
    <automated>rtk bypass grep -cE 'all five gate|lines [0-9]+' scripts/install-conformance-oracle.sh # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c '(lines ' scripts/pre-tag-check.sh # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>heavy cargo clippy --locked --all-targets -- -D warnings</automated>
    <automated>if [ -f tests/pre_tag_check.rs ]; then heavy cargo test --test pre_tag_check; fi</automated>
  </verify>
  <done>No action of the workflow can change without a commit here, the token job starts without a cache and fails on a stale lockfile, and the rehearsal runs the publish job's commands word for word.</done>
</task>

<task type="auto">
  <name>Task 3: F1, F4 to F8: docs that say what is true now</name>
  <files>AGENTS.md, docs/RELEASE.md, docs/DEVELOPMENT.md, docs/TESTING.md, docs/GETTING-STARTED.md, docs/GSD-CORE-SYNC.md, docs/GSD-CORE-SYNC-ARCHIVE.md, docs/SCRIPTING.md, src/agent_skill.md, src/text.rs, Cargo.toml, tests/status_cli.rs</files>
  <behavior>
    - `the_status_examples_show_the_phase_as_the_detail_of_a_verification_gate` in tests/status_cli.rs, beside the skill skeleton test and with its `json_fence` helper: in the example of the skill and in the one of SCRIPTING.md, a `next` with the reason `gate_verification_human_needed` has `detail` equal to `target_phase`. Fails today.
  </behavior>
  <action>
F1, release document. Create docs/RELEASE.md with the release steps from AGENTS.md, which are correct in substance; shorten where a sentence only retells history. Keep the reason why a bare run cannot certify the publish job, the storage bounds, the commit and tag formats and the rule that the tag annotation is the changelog. Bring the gate commands in line with Task 2. Take over two paragraphs from docs/DEVELOPMENT.md: the workflow started by hand is a dry run, and the rehearsal script stays until two releases have gone well with it.

F4, the lasting part. Step 4 of docs/RELEASE.md also says to prune STATE.md at each milestone: `state.prune --keep-recent N` of gsd-tools with N chosen so that only phases of the shipped milestone and later stay, then move the quick-task rows from before that milestone to STATE-ARCHIVE.md, and check that every row is in exactly one of the two files. Do not edit STATE.md itself.

F1, AGENTS.md. Rewrite it to about 1,000 tokens, without any managed-section marker, so that the generator leaves the file alone. It holds:
- What the project is, in two sentences, and its core value, from `.planning/PROJECT.md`.
- Constraints. State is read from files. Driving is opt-in, as PROJECT.md has it: a run starts only through an explicit `driver launch`, a run from the Driver tab or a task run, everything else observes, and any run can be stopped. GSD files are read-only: keep this sentence, `config_write.rs` and `config_set.rs` cite it. Never block the render loop: keep this one too, `detail.rs` cites it. The app runs on Linux and macOS, platform code sits behind `cfg`, and release checks lint the macOS and Windows targets.
- Commands: one unit test filter, one integration test file, the full suite with `--no-fail-fast`, clippy as in the release job, `cargo fmt --check`, and the oracle script for a machine without GSD.
- What the guard tests want, one line each: `ui_thread_blocking_guard` (blocking work goes through `AppContext::run_in_background`, a new blocking helper into its `HELPERS`), `async_blocking_guard`, `spawn_seam_guard` (allowlist of process starts, hardened git), `oneoff_runtime_seam_guard` (only `src/oneoff/runtime.rs` names the agent), `owner_settle_guard` (the settle modules neither write nor start anything), `focus_entry_guard` (one routing function for focus), `render_escape_guard` (untrusted text through `render_for_terminal` or `display_identity`), the sync-record tests in `detail.rs`, and the two conformance tests that fail by design without the oracle. Check each against the test before you write it.
- The workflow rule as it is today, with the current spelling of the three commands, which has a hyphen after `gsd`.
- Links to ARCHITECTURE, TESTING, DEVELOPMENT, GSD-CORE-SYNC and RELEASE in docs/ and to PROJECT.md.
- A "Release Process" section of two or three lines that sends the reader to docs/RELEASE.md before any version bump or tag.

Then the references. docs/DEVELOPMENT.md: the optional tools no longer cite a stack list, the source tree names no number of test files, the workflow section uses the current command spelling and the right section name, the Release Process section becomes a short link, and the list of documents names RELEASE.md, the archive of F7 and what AGENTS.md now holds. docs/TESTING.md: the nextest sentence and the quality gates no longer point to AGENTS.md. The comments in Cargo.toml and src/text.rs that cite the release step for `cargo update` name docs/RELEASE.md; change nothing else in src/text.rs.

F5. In docs/DEVELOPMENT.md give the log file its real name with the date suffix, in the prose and in the example, and let the tail command compute today's name with `date -u +%F`, because the appender rotates on UTC days. docs/GETTING-STARTED.md has the same command without `-u`: correct it too. The grep command over all log files is right.

F6. In docs/GETTING-STARTED.md the troubleshooting entry for an empty dashboard says that a running TUI picks up a project added from another shell within about 5 seconds, so no restart is needed, and what to do when nothing appears: check `gsd-meta-manager list` and that both use the same config file. Keep the paragraph about a missing `.planning/` and add what helps: create it with `/gsd-new-project`, or from the TUI with the key that its help shows for a new project; look that up. Sections 2 and 4 no longer speak of starting the TUI again.

F8. In docs/SCRIPTING.md and src/agent_skill.md the example's `next.detail` becomes the phase id, `"4"`, which is what `gate_for` in src/driver/router.rs returns for the verification gates. If the field table describes `detail`, check it as well.

F7. Create docs/GSD-CORE-SYNC-ARCHIVE.md and move by heading, with a throwaway script outside the repository, so that nothing is retyped:
- to the archive: the deltas from v1.24.0 down to release-1.15.0, the two key promotion sections, the retold history of the introduction with its links, the note that the release-1.15.0 tree is not an ancestor of the tags, and the finished items of "Next sync": 2, 3, 4, 7, 8, 9, 10 and the finished part of 11, under their numbers.
- stay: baseline and constants, the note about keeping the three places in step, "When the three disagree", "How to re-measure", the v1.25.0 delta, "Secret-bearing keys", "Modelled", "Pass-through", the introduction of "Next sync" and its open items 1, 5, 6, 12, 13 and the open re-check of item 11. Write the numbers of the open items as text, since a list would renumber them.
- two parts of the release-1.15.0 delta are standing guidance and stay in the main file: "Step 3's output is not a gap list" under "How to re-measure", and "Still pass-through at the top level" under "Pass-through".
Read items 7 to 13 before moving them; an item with an open remainder keeps that remainder in the main file. The archive starts with two lines on what it is, and the main file links to it. Repair links between moved and kept sections in both directions. At the top of "Next sync" add the rule that keeps the file small: each sync moves the previous delta and the finished items to the archive in the same commit.

Commits: `docs` for F1 with F4, `docs` for F5 and F6, `fix(docs)` for F8 with its test, `docs(sync)` for F7.
  </action>
  <verify>
    <automated>heavy cargo test --test status_cli -- the_status_examples the_skill_skeleton</automated>
    <automated>heavy cargo test --lib -- the_sync_record the_readme_compatibility_note the_gsd_core_sync_baseline # 4 tests</automated>
    <automated>wc -c < AGENTS.md # [HEAD=14666 EXPECT<=5000 @73942a76]</automated>
    <automated>rtk bypass grep -c 'GSD:' AGENTS.md # [HEAD=12 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c '/gsd:' docs/DEVELOPMENT.md # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c 'gsd-meta-manager\.log$' docs/DEVELOPMENT.md # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -ci 'relaunch' docs/GETTING-STARTED.md # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -c '"detail": "human_needed"' docs/SCRIPTING.md src/agent_skill.md # each [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>wc -c < docs/GSD-CORE-SYNC.md # [HEAD=174979 EXPECT<=90000 @73942a76]</automated>
    <automated>LC_ALL=C bash -c 'B=$(git merge-base HEAD master) && old=$(git show "$B:docs/GSD-CORE-SYNC.md") && comm -23 <(sort -u <<<"$old") <(sort -u docs/GSD-CORE-SYNC.md docs/GSD-CORE-SYNC-ARCHIVE.md)' # prints only lines whose link or list number you changed; explain any other</automated>
    <automated>python3 -c '
import re, pathlib
d = pathlib.Path("docs"); names = ["GSD-CORE-SYNC.md", "GSD-CORE-SYNC-ARCHIVE.md"]
text = {n: (d / n).read_text() for n in names}
slug = lambda h: re.sub(r"[^\w\- ]", "", h.lower()).replace(" ", "-")
heads = {n: {slug(h) for h in re.findall(r"(?m)^#+ (.+?)\s*$", t)} for n, t in text.items()}
bad = [(n, f, a) for n, t in text.items() for f, a in re.findall(r"\]\((GSD-CORE-SYNC[\w-]*\.md)?#([^)]+)\)", t) if a not in heads.get(f or n, ())]
print(bad); raise SystemExit(bool(bad))' # every link to a section resolves in both files; prints [] and exits 0</automated>
  </verify>
  <done>AGENTS.md holds only rules that apply today and links to the rest, the release procedure has one home, a sync reads less than half of what it read before and nothing is lost, and the corrected commands and examples match the program.</done>
</task>

</tasks>

<coordinator_step>
Not for the executor. Both steps run in the main checkout after this item is merged.

**1. Prune STATE.md (F4)**, in a commit of its own or with the closing STATE.md commit of the run, while no other completion is pending:
1. `gsd-tools.cjs query state.prune --keep-recent 6`, first with `--dry-run`. The cutoff must be phase 33, the last one before v2.8.0; if the current phase is no longer 39, choose the number that gives 33.
2. Move the quick-task rows whose Date cell is before 2026-11-14 to a new section "Quick Tasks Completed" of STATE-ARCHIVE.md, with the same table header. Go by the date cell, not by position: one row is out of order. At 73942a76 that is 154 of 206 rows. The heading, header and separator of the table in STATE.md stay, new rows are appended there. The relative links work from the archive as well.
3. Move the remaining entries of "Decisions" that belong to shipped work and that the tool does not match, because they do not start with a phase. Entries of phases 34 and later and undated current ones stay.
4. Move the per-plan metric rows of phases up to 33, and shorten "Last activity" in "Current Position" to its newest entry.
5. Check: rows kept plus rows archived equal the rows before, each quick id is in exactly one file, and STATE.md has about 35 KB.

**2. Raw transcripts (F11).** The merge removes the five files from the main checkout's disk. To keep local copies, write them back from the commit before the merge with `git show <commit>:<path>`. They are ignored from then on.
</coordinator_step>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| action repositories to the release workflow | code of others runs in the job that holds the registry token |
| cache of another run to the publish job | files written by an earlier run could end up in the published build |
| harness to paid runs | the evidence folder decides whether money is spent again |
| repository to the public | everything tracked is published |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhf-01 | T | action refs in release.yml | high | mitigate | every action pinned to a full commit that was confirmed against its repository; a gate counts unpinned lines (Task 2) |
| T-jhf-02 | T | cache in the publish job | medium | mitigate | no cache step in the job with the token (Task 2) |
| T-jhf-03 | T | dependency versions in the publish job | medium | mitigate | `--locked` on build, test, clippy and publish; a stale lockfile fails (Task 2) |
| T-jhf-04 | R | acceptance proofs | medium | mitigate | a missing evidence folder is a failure, not a skip; recorded verdicts are pinned by a test (Task 1) |
| T-jhf-05 | D | paid harness runs | medium | mitigate | the check for existing evidence looks at the folder where the evidence is; no test starts a paid run (Task 1) |
| T-jhf-06 | I | raw transcripts | medium | mitigate | ignored by folder name at any depth and removed from the tree (Task 1); the history stays as it is |
| T-jhf-07 | T | install-conformance-oracle.sh | low | accept | it reads one more file of an installation it already runs, and only prints the value |
| T-jhf-SC | T | crate and action installs | high | mitigate | no crate is added or updated; the four actions are the ones in use, at a fixed commit |
</threat_model>

<verification>
Once, after the three tasks:

1. `cargo fmt --check`, and `heavy cargo clippy --locked --all-targets -- -D warnings` if Task 3 changed Rust code after the run in Task 2.
2. `git status` is clean apart from the SUMMARY, and Cargo.lock is unchanged.
3. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed. The five deleted files are exactly those in `files_deleted`.
4. `git diff` of the docs has no home path, no private project and no findings file.
5. The changed workflow can only be proven by a run on GitHub. The SUMMARY says that a run started by hand, which publishes nothing, is left to the coordinator after the push.
</verification>

<success_criteria>
- All 13 findings are fixed at their cause, handed to the coordinator (the pruning of F4), or named in the SUMMARY with the reason.
- No test of the acceptance harnesses skips in a checkout that has `.planning/`.
- Nothing that runs beside the registry token can change without a commit in this repository.
- AGENTS.md and GSD-CORE-SYNC.md are within their size limits, and no text that still applies was lost.
</success_criteria>

<output>
Create `.planning/quick/261224-jhf-fix-the-13-verified-review-findings-in-several-folders-revie/261224-jhf-SUMMARY.md` in the worktree, with `status: complete` in its frontmatter, and do not commit it: one line per finding with its commit, the failing assertions seen first, the inferred decisions, the two coordinator steps, the open workflow dry run, and trusted publishing as an optional step for the owner. End the report with worktree path, branch, commit list and test results.
</output>
