---
quick_id: 261223-oag
mode: quick-batch
phase: quick-261223-oag
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/envelope/scan.rs
  - src/launcher/process.rs
  - src/launcher/push.rs
  - src/launcher/push/history.rs
  - src/launcher/config_dir.rs
  - src/launcher/home.rs
  - src/launcher/host.rs
  - src/launcher/mod.rs
  - src/launcher/run.rs
  - src/launcher/sandbox.rs
  - src/driverctl/store.rs
  - src/driver_templates/assets/LOG.md
  - src/oneoff/land.rs
  - src/oneoff/launch.rs
  - src/app.rs
  - src/ui/screens/driver_launch.rs
  - tests/launcher_push.rs
  - tests/launcher_live_isolation.rs
  - tests/oneoff_e2e.rs
  - docs/CONFIGURATION.md
  - docs/DRIVER-SANDBOX.md
autonomous: true
requirements: [QUICK-261223-oag]
must_haves:
  truths:
    - "A push is refused when any commit it would send holds a credential, also when the tip no longer does; the refusal names commit and path and says that only rewriting the branch clears it"
    - "A push that left files or objects unread says how many and why: on stderr or in the returned message, in state.json and in the push log line"
    - "A run parked by a push refusal has its earlier status and reason back once the push goes through"
    - "A run keeps its one pull request over later pushes; a pull request that could not be opened comes with the reason and a ready command, also on the next push"
    - "The mirror pins the push URL git itself would use, is never left half built, and a mirror without a URL comes with its path and the remedy"
    - "A symlinked npm or npx works inside the sandbox, and a tool found on PATH below /run, /tmp or the runtime directory is found inside or named in a notice"
    - "Every host git the launcher starts is free of inherited repository variables"
    - "A launch refused over `claude --version` says whether claude was not found, did not answer in time or printed no version"
  artifacts:
    - path: src/launcher/push/history.rs
      provides: "the credential scan of the commits and blobs a push adds"
      contains: "find-object"
    - path: src/envelope/scan.rs
      provides: "the matcher for one object, and SkipCounts with its warning and log texts"
      contains: "pub struct SkipCounts"
    - path: src/launcher/push.rs
      provides: "TipPush.scan_base, TipPushed::Pushed.not_scanned, no_push_remote_detail, the pull request command"
      contains: "fn no_push_remote_detail"
    - path: src/driverctl/store.rs
      provides: "the status kept while a push refusal parks a run, and its restore"
      contains: "fn lift_push_park"
    - path: src/launcher/home.rs
      provides: "HomeBind::Symlink and HomeSetup::child_path"
      contains: "fn child_path"
    - path: src/launcher/host.rs
      provides: "HostCaps.claude_problem and the longer claude probe"
      contains: "claude_problem"
  key_links:
    - from: src/launcher/push.rs
      to: src/launcher/push/history.rs
      via: "push_tip scans the added commits after the tip tree and before the push"
      pattern: "history::"
    - from: src/oneoff/land.rs
      to: src/launcher/push.rs
      via: "a one-off push passes the commit its clone started from as scan_base and shows not_scanned"
      pattern: "scan_base"
    - from: src/launcher/run.rs
      to: src/launcher/home.rs
      via: "the sandboxed driver's PATH comes from HomeSetup::child_path"
      pattern: "child_path"
    - from: src/oneoff/launch.rs
      to: src/launcher/home.rs
      via: "the sandboxed one-off PATH comes from the same method"
      pattern: "child_path"
---

<objective>
Fix the thirteen verified review findings on the sandboxed launcher (`src/launcher`), each at its
root cause.

Purpose: what leaves the machine is scanned in full or the gap is stated, the bookkeeping of a push
tells the truth, and tools that work on the host also work in the sandbox.
Output: the fixes with their tests, and docs/CONFIGURATION.md and docs/DRIVER-SANDBOX.md in line.

**The findings and where they are handled**

| # | Severity | Finding | Task |
|---|---|---|---|
| F1 | Major | The credential scan reads the tip's files, but the push sends every commit | 1 |
| F5, F7 | Minor | A push does not say which files the scan left unread | 1 |
| F6 | Minor | A project whose origin came after its first launch can never push, and nothing names the remedy | 2 |
| F8 | Minor | The pinned push URL ignores `remote.origin.pushurl` | 2 |
| F9 | Minor | A run stays parked as push-refused after its push went through | 2 |
| F10 | Minor | A failed automatic pull request is not reported and cannot be retried | 2 |
| F11 | Minor | A second push erases the run's pull request URL | 2 |
| F2 | Minor | A symlinked npm or npx outside its install root is broken in the sandbox | 3 |
| F3 | Minor | Tools found on PATH below /run or /tmp disappear in the sandbox | 3 |
| F4 | Minor | Host command setup and wait loop exist several times; one copy lacks the GIT_* scrub | 3 |
| F12 | Nit | A slow `claude --version` is reported as an unreadable version | 3 |
| F13 | Nit | Module headers list shipped work as still to come | 3 |

All thirteen were checked against f3e36f3e during planning and still apply. Check each again before
fixing it; skip one that no longer applies, with the reason in the summary.

**Left to the owner (list in the summary, do not build)**
- Pinning a push URL later for a mirror that has none: the checkout may be agent-written by then.
- Refusing a push when the scan budget is used up: there is no override, so a large repository could
  never push. The gap is reported instead.

**Rules for this plan**
- F1: the test comes first and is seen failing; quote the failure in the summary. The others are
  written test-first where the behavior lists a test.
- The repository is public. Describe the scan and git findings briefly and factually in commits,
  comments, test names and the summary, without steps to exploit them.
- Path-scoped conventional commits with the trailers the coordinator gives; `git add` only for the
  new file. No push, tag, version bump or release. `.planning/STATE.md` stays untouched.
- Cargo runs go through `heavy` with a 10-minute limit. A timeout is not a pass. Only the targeted
  tests named here run; the full suite is the coordinator's.
- Tests use temporary folders, never the real configuration.

**Neighboring items of this batch.** 261223-oab and 261223-oad also change push.rs, land.rs and
one-off launch.rs; others touch app.rs and the docs. Line numbers may have moved and functions may have
been split, so find code by name and keep the shape found there. `src/oneoff/land.rs` must not write to
stderr (261223-oad moves its output into the returned message): put every new text into the returned
message. `push/planted.rs` belongs to other items.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md

Anchors at f3e36f3e:

- push.rs: header 1-29, `git_call` 348, `git_to_file` 397, `prepare_mirror` 446, `push_run_with` 588,
  `TipPush` 780, `TipPushed` 803, `push_tip` 826, `pinned_push_url` 935, `open_pull_request` 976.
  Its test `every_launcher_git_call_is_hardened` allows one call of the hardening function, so every
  new git helper has to go through `git_call`.
- envelope/scan.rs: `ScanReport` 145, `render` 198, `ScanLimits` 277, `scan_file` 448 (the order of the
  limits: total budget, size, NUL probe), `collect_findings` 513.
- process.rs: header 1-31, `run_bounded` 331, `GIT_REPO_ENV` 394, `try_run_bounded_with_stderr_env` 480,
  `host_command` 528, `run_capped` 625, `run_to_file` 698. `bounded_output::wait_until` 141 waits
  until a deadline and does not kill.
- driverctl/store.rs: extra keys 220-267, `PushRecord` 271, `begin_launch` 917, `record_push` 1603,
  `park_after_push` 1640, `push_value` 1671.
- home.rs: `HomeBind` 139, `ToolHit` 165, `candidates` 298, `home_allowlist` 391, `dangling_within` 465,
  `HomeSetup` 525, `from_host_with` 618, `for_host_with` 686, golden test 920.
- sandbox.rs: `push_home_entries` 486, called before and after the project bind; the tmpfs over the
  runtime directory comes last.
- host.rs: `PROBE_BUDGET` 47, `HostCaps` 86, `run_probe` 157, `detect` 234, `decide` 286.
- run.rs: `DETACH_BUDGET` 131, the dangling notice 737, the driver's PATH 1612. oneoff/launch.rs: the
  one-off setup 815, its PATH 884.
- oneoff/land.rs: `push` 1194. `RunRecord` in oneoff/store.rs has `base` and `dispatch_tip`: the
  commit the first clone started from, which a resumed run inherits, while the `base` of a resumed run
  is the head of the run it continues.
- tests/launcher_push.rs helpers: `Fixture`, `Remote`, `init_project`, `COMMIT_AND_END`, `run_push`,
  `push_command`, `launch_tuned`, `push_tuned`, `lines_of`, `commit_a_secret_scenario`, `KEY_BODY`,
  `gh_fail_shim`, `enable_open_pr`, `alias_github_to`.
- tests/oneoff_e2e.rs helpers: `fixture`, `with_origin`, `quick_run`, `run`, `wait_finished`.

home.rs, sandbox.rs and host_dirs.rs are also compiled on Windows. A private helper that only the
`imp` module of home.rs uses is dead code there and fails the Windows clippy gate: make it `pub`, use
it from `pub` code, or put it inside `imp`.

`tests/spawn_seam_guard.rs` lets only process.rs start launcher processes, so history.rs uses the git
helpers of push.rs.

Facts checked with git 2.53 during planning:
- `rev-list --objects <tip> --not <base>...` lists commits, trees and blobs, each blob with a path.
  It fails when a `--not` commit is missing from the repository.
- `cat-file --batch-check='%(objecttype) %(objectname) %(objectsize) %(rest)'` takes that list on stdin
  and keeps paths with spaces. A missing object gives a line that ends in `missing`.
- `log --no-ext-diff --no-textconv -m --root --format=%H --find-object=<blob> <tip> --not <base>...`
  prints the newest commit first; the last line is the commit that added the blob.

Facts checked with bwrap 0.11.1: a file bind of a symlinked tool does not find its sibling files, and
`--symlink <target> <path>` does. bwrap aborts when `--symlink` meets a different existing link, which is
the case for a link inside the bound project.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Scan every commit a push sends, and say what was not read (F1, F5, F7)</name>
  <files>src/launcher/push/history.rs, src/launcher/push.rs, src/launcher/process.rs, src/envelope/scan.rs, src/driverctl/store.rs, src/driver_templates/assets/LOG.md, src/oneoff/land.rs, tests/launcher_push.rs, tests/oneoff_e2e.rs, docs/DRIVER-SANDBOX.md, docs/CONFIGURATION.md</files>
  <behavior>
    tests/launcher_push.rs:
    - `a_secret_removed_before_the_tip_is_refused` (first, seen failing): the driver commits a key and removes it in a later commit. Nothing reaches the remote, the run is parked with `push-refused:secret_detected`, stderr names the short sha of the adding commit, the path and the need to rewrite the branch, and `KEY_BODY` is in no output, LOG.md or state.json. After the branch is rewritten without the commit, `driver push` succeeds.
    - `a_push_says_what_the_scan_did_not_read`: a committed text file over 1 MiB is pushed; stderr has the `not scanned:` line, state.json has `push.not_scanned`, and the `push` log line has `not_scanned=`.
    - `push_sends_the_recorded_branch_tip_into_the_namespace` also asserts that none of the three appears when everything was read.
    history.rs unit tests, with small `ScanLimits` and key-shaped text assembled at runtime:
    - A multi-line key in a blob that a later commit deletes is found and labeled `<short sha>:<path>`.
    - A key in a commit message is found and labeled as the message of that commit.
    - Commits reachable from the scan base or the last pushed commit are not read; a base that the mirror does not have, or no base, reads everything reachable.
    - An object over the per-file limit, one past the total budget and one with a NUL byte are each counted under their own reason.
    - A failing object listing is an error, never a clean result.
    scan.rs: the counts give a warning only for too large, unreadable and over budget; the log value also has binary; both are empty when nothing was left out.
    land.rs: `scan_base` of a record is `dispatch_tip`, else `base`.
    tests/oneoff_e2e.rs: `a_one_off_push_scans_every_commit_it_sends`: a run that commits and then removes a key exits 1 with the rewrite text, and the remote stays empty.
  </behavior>
  <action>
Write the first test and see it fail, then wire the whole path for the driver push, then the one-off push.

process.rs: give `run_to_file` an `input: Option<File>` used as stdin (none means /dev/null). `git_to_file` in push.rs keeps its signature. Add beside it a helper that runs a git command against the mirror with an input file and an output file, host-wide git configuration off (`MIRROR_ONLY_ENV`), through `git_call`.

scan.rs: add a `pub(crate)` function that takes an object's bytes, a label, the limits and a `ScanReport` and applies the matcher exactly as `scan_file` does (the NUL probe and the count of read bytes included), and let `scan_file` use it so there is one copy. Make `skip` reachable within the crate. Let `render` share its body with a variant that takes the headline, so the commit report reads "commit credential scan". Add `SkipCounts` (too_large, binary, unreadable, over_budget; symlinks are not counted) built from a report, with a warning text such as `2 too large, 14 over the budget` that leaves binary out, and a log text that includes it.

history.rs (new, `mod history` in push.rs): one entry that takes the mirror, the tip, the commits to exclude, the limits and a private directory for temporary files, and returns a `ScanReport` or an error text.
- Exclude a commit only when the mirror has it as a commit; leaving one out can only scan more.
- List the objects into an unnamed temporary file in the mirror's parent directory, get type and size with a batch check, and pick commits and blobs in listing order under the same limits and the same order of checks as `scan_file`. Trees are skipped without counting. A missing object counts as unreadable.
- Read the picked objects with `cat-file --batch` into a second unnamed temporary file and run the matcher on each whole object. Never match diff text: the prefix of each line would break the multi-line key rule. For a commit object match everything, the message included.
- Label a blob hit with the commit that added it, found with `log --find-object` for the first 20 hits; past that, or when the lookup fails, use the blob id. Replace control characters in paths.
- Any git call that fails or runs out of its budget (GIT_FETCH each) is an error. Reuse `GIT_QUICK` for the existence checks.

push.rs: `TipPush` gets `scan_base: Option<&str>`; `start_sha` keeps its meaning for "nothing to push". In `push_tip`, after the tip tree scan, run the commit scan with `scan_base` and `prior_pushed_sha` excluded, also when the tip has findings, so the report is complete. An error becomes `ScanFailed` and nothing is pushed. `SecretFound` carries the findings of the tip and of the commits separately, plus both reports. `Pushed` gets the skip counts of tip and commits. One helper builds the refusal text for both callers: with findings in the commits it says that a later commit removing them does not clear it and that the run's branch has to be rewritten. The driver passes the start commit as `scan_base`; its `push-refused` line keeps `findings` for the tip and gains `commit_findings` when there are any.

Disclosure: one line `not scanned: in the tip 2 too large, 14 over the budget; in the commits 3 too large`, naming only the parts with something to say. The driver push prints it to stderr, which is also the launcher log; the one-off push appends it to its returned message. Add `not_scanned: Option<String>` to `PushRecord`, written as `push.not_scanned` and as `not_scanned=` on the `push` line, with binary counted there, and absent when nothing was left out. The value holds no `|` and no line break. Do not refuse on an exhausted budget and do not print the list of files.

land.rs: `scan_base` is `record.dispatch_tip`, else `record.base`, through a small function with a unit test, so a resumed run also scans the commits of the runs it continues. Put the reports, the refusal text and the disclosure line into the returned message, following whatever shape `push` has by then.

LOG.md asset: add the new fields to the `push` and `push-refused` lines. Header point 3 in push.rs: describe both scans.

Docs: in DRIVER-SANDBOX.md add to the push section what is scanned (the tip's files and every commit and blob the push adds), the limits (1 MiB per object, 64 MiB per scan) and that gaps are reported and do not block. Add a residual-risk entry: commits that were on the branch before the run started are the user's own and are not scanned as history, and the tip's files still are. In CONFIGURATION.md extend the sentence on the one-off `push` the same way.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launcher_push >"$log" 2>&1 && rtk bypass grep -c 'a_secret_removed_before_the_tip_is_refused ... ok' "$log" && rtk bypass grep -c 'a_push_says_what_the_scan_did_not_read ... ok' "$log"  # [HEAD=0 EXPECT>=1 @f3e36f3e] each</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- launcher::push envelope::scan driverctl::store driver_templates oneoff::land launcher::process >"$log" 2>&1 && test "$(rtk bypass grep -c 'launcher::push::history::.* ... ok' "$log")" -ge 5  # [HEAD=0 EXPECT>=5 @f3e36f3e]</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test oneoff_e2e -- push >"$log" 2>&1 && rtk bypass grep -c 'a_one_off_push_scans_every_commit_it_sends ... ok' "$log"  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo test --locked --test spawn_seam_guard</automated>
    <automated>rtk bypass grep -c 'not_scanned' src/driver_templates/assets/LOG.md  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
  </verify>
  <done>The F1 test failed before the fix and passes now. Driver and one-off pushes scan the tip's files and every commit they add through one function, and both report what was left unread. Two commits: the commit scan, and the disclosure.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Push bookkeeping: mirror, park, pull request (F6, F8, F9, F10, F11)</name>
  <files>src/launcher/push.rs, src/driverctl/store.rs, src/launcher/config_dir.rs, src/oneoff/land.rs, tests/launcher_push.rs, docs/CONFIGURATION.md, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    push.rs unit tests on `prepare_mirror`, with a temporary driver root and project:
    - With `remote.origin.pushurl` set, that URL is pinned; without it, `remote.origin.url`. A pushurl that is not usable pins nothing.
    - After a call no staging directory is left; a leftover one from an interrupted setup does not disturb the next call; a mirror directory without `HEAD` is replaced.
    - An existing mirror keeps its pin when the checkout's URL changes (as today).
    tests/launcher_push.rs:
    - `a_missing_push_remote_names_the_mirror_and_the_remedy`: the refusal has the mirror's path and says to set origin, delete that directory and launch again. After doing so, a push succeeds.
    - `ack_planted_pushes_and_logs_the_ack` also asserts that the run is `done` again, with the reason it had before the refusal, and that the stored key is gone.
    - `open_pr_opens_one_pr_then_the_cap_refuses` becomes `a_second_push_keeps_the_pull_request`: after the second push state.json still has the URL, gh was called once, and there is no `pr-refused` or `pr-failed` line.
    - `a_failed_pr_create_logs_its_stderr_redacted` also asserts that stderr has the redacted reason and the full `gh pr create --repo o/r --head gsd-auto/p28/r28 --base work` command, that a repeated `driver push` answers "already pushed" with the same command, and that a further pushed tip is refused by the cap (`pr_cap_exceeded`), which keeps the cap covered.
    store.rs unit tests: two refusals in a row keep the status from before the first; a push restores it; a park from an older version without the key stays as it is; `begin_launch` drops the key.
  </behavior>
  <action>
Mirror (F6, F8), in `prepare_mirror`: when the mirror has no `HEAD`, build it in a temporary directory beside it (the `tempfile` crate, as elsewhere in the module), pin the URL there, and rename it to its final name as the last step. When the rename fails and the final directory has a `HEAD`, another launch won: use that one. When it has none, it is a leftover of an interrupted setup: move it into the temporary directory and rename once more. Asserting `core.hooksPath` afterwards stays as it is. For the URL read `remote.origin.pushurl` first and `remote.origin.url` when it is unset. A pushurl that is set but fails `plausible_url` pins nothing, because falling back would push to a repository the user did not choose. Do not ask git for the resolved push URL: it would write a rewritten address, possibly with a credential, into the mirror. Update the doc comment.

One function `no_push_remote_detail(mirror)` gives the text for push.rs and land.rs: no push URL was pinned when the mirror was made at the project's first launch; set `remote.origin.url`, delete the directory (its path is named), launch again. Use `pinned_push_url` in `push_run_with` too instead of its own copy of the check. In CONFIGURATION.md describe the pin, the order pushurl then url, that a change of remote needs the directory deleted, and the generic location `<data dir>/gsd-meta-manager/driver/<hash>/mirror.git`; take the real base from `driver_root()`. Say that the next launch reads the URL from the checkout again, so the user should check it first.

Park (F9), in store.rs: a constant for the `push-refused:` prefix, shared with push.rs, and an extra key holding the status and reason from before a push refusal. `park_after_push` stores them unless the run is already parked by a push refusal. A method `lift_push_park` puts them back and removes the key when the run is parked with that prefix and has the key; otherwise it changes nothing and writes nothing. `record_push` does the same within its own commit, and `push_run_with` calls the method on "already pushed" and "nothing to push", since the gate was passed there too. `begin_launch` drops the key. This covers planted files and credential findings alike. An unknown status word in the key leaves the run as it is.

Pull request (F10, F11), in push.rs: read `pr` with the prior push. When it is set, copy it into the new `PushRecord` and skip `open_pull_request`. When gh fails, print the redacted reason and the ready command to stderr beside the `pr-failed` line. On "already pushed" print the command when `open_pr` is on, the URL is a GitHub one and no pull request is recorded. One function builds the command from repository, head and base; quote every value with `shell_quote` of config_dir.rs, made visible to the launcher module, except values made only of letters, digits and `._/-`. The ledger and its counting stay as they are.

DRIVER-SANDBOX.md: the sentence on `--ack-planted` says that a successful push gives the run its earlier status back.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --test launcher_push >"$log" 2>&1 && rtk bypass grep -c 'a_missing_push_remote_names_the_mirror_and_the_remedy ... ok' "$log" && rtk bypass grep -c 'a_second_push_keeps_the_pull_request ... ok' "$log"  # [HEAD=0 EXPECT>=1 @f3e36f3e] each</automated>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- launcher::push driverctl::store launcher::config_dir oneoff::land >"$log" 2>&1 && rtk bypass grep -c 'pushurl.* ... ok' "$log" && rtk bypass grep -c 'push_park.* ... ok' "$log"  # [HEAD=0 EXPECT>=1 @f3e36f3e] each</automated>
    <automated>heavy rtk bypass cargo test --locked --test oneoff_e2e -- push</automated>
    <automated>rtk bypass grep -c 'no_push_remote_detail' src/oneoff/land.rs  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
    <automated>rtk bypass grep -c 'pushurl' docs/CONFIGURATION.md  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
  </verify>
  <done>Each new or extended test failed before its fix and passes now. Test names contain `pushurl` for the pin and `push_park` for the store tests, so the gate counts them. Two or three commits: mirror, park, pull request.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: Tools in the sandbox, one host command builder, the claude probe, headers (F2, F3, F4, F12, F13)</name>
  <files>src/launcher/home.rs, src/launcher/sandbox.rs, src/launcher/process.rs, src/launcher/host.rs, src/launcher/run.rs, src/launcher/mod.rs, src/oneoff/launch.rs, src/app.rs, src/ui/screens/driver_launch.rs, tests/launcher_live_isolation.rs, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    The gate looks for these name prefixes: `a_symlinked_tool_stays_a_symlink`, `child_path_adds_the_real_directory` (home.rs), `a_symlink_entry_inside_the_project` (sandbox.rs), `host_command_scrubs_git` (process.rs), `the_refusal_names_why_claude` (host.rs).
    home.rs (pure, from `HostFacts`):
    - `~/.npm-global/bin/npm` that resolves into a bound npm package becomes `Symlink { target: <resolved>, path: <hit> }`; so does a hit whose target lies outside `$HOME` in a visible place. A hit that is no link, and one whose target nothing shows, keep their file bind. The golden list changes for `~/.local/bin/claude`, which is a link into a bound directory.
    - A symlink entry is among the `keep_roots`, does not hide other entries, and is no root for the dangling-link check.
    - A tool found below the runtime directory, /run or /tmp whose own directory is bound gives a PATH with that directory right after the hidden entry. One whose directory is not visible is listed as hidden. Without such tools `child_path` returns exactly `<config>/bin:<host PATH>`.
    sandbox.rs: a symlink entry becomes `--symlink <target> <path>` before the project bind; one inside the project gives no argument.
    process.rs: a `git` command built by `host_command` removes every name in `GIT_REPO_ENV`, `extra_env` wins over `remove_env`, and `run_bounded` runs `git` without an inherited `GIT_DIR`, seen through the same builder.
    host.rs: `decide` names each reason: not found, not answered within 20 s, no readable version. The refusal still contains the minimum version in both modes.
  </behavior>
  <action>
Host commands (F4), process.rs: `host_command` gets `remove_env`, applied after the git scrub and before `extra_env`. `run_bounded` and `try_run_bounded_with_stderr_env` build their command with it. `run_capped` and `run_to_file` wait with `bounded_output::wait_until` in place of their own polling loops; the kill and the reap stay in these two callers for the timeout and the error case. Test the builder through `Command::get_envs`, without changing the test process's environment. Reword the header so that git, `claude setup-token` and gh are described as started here today.

Symlinks (F2), home.rs: add `HomeBind::Symlink { target, path }`. After the pruning in `home_allowlist`, turn a kept read-only entry that is a tool's hit into a symlink when hit and resolved path differ and the resolved path is visible in the sandbox: below another kept entry that shows host content, or outside `$HOME` and not hidden by a tmpfs. `shows_host` is false for it. Fill in every match on `HomeBind`. In `push_home_entries` emit it only for paths outside the project: the project bind already shows the link, its target has its own entry, and bwrap would abort on the existing link. Give the function what it needs to tell the two passes apart.

Hidden tools (F3), home.rs: a path is hidden when it lies below the runtime directory, or outside `$HOME` below /run or /tmp; use one predicate here and for F2. `ToolHit` gets the canonical directory of the hit (the parent of the hit resolved, not the parent of the resolved file, since npm resolves to a script elsewhere), rebased like the other paths. `HomeSetup` gets the pairs of hidden PATH entry and visible directory, and the names of tools that stay hidden. A directory counts as visible only when a kept entry covers it or it lies outside `$HOME`, is not hidden and touches no credential directory. `child_path(bin, host_path)` inserts each directory once, right after its hidden entry, so the order of precedence on the host is kept. Both launch paths use it when the run is sandboxed; a degraded run keeps the plain host PATH. A notice names the hidden tools: the driver launch prints it beside the dangling notice, and the one-off launch prints it with its own prefix, both only when sandboxed.

Claude probe (F12), host.rs: run `claude --version` through `try_run_bounded_with_stderr_env` with its own 20 s budget and keep the reason in a new `HostCaps.claude_problem: Option<String>`: not found on PATH, could not be started, no answer within 20 s, exit with an error, or no readable version. `decide` puts it into the refusal; with none recorded, today's text stays. The other probes keep 5 s. The detached launcher repeats the probes before it takes the run lock while its parent waits for `DETACH_BUDGET`, so raise that to 30 s and add a compile-time assertion that it is longer than the claude budget. Add the field to the `HostCaps` literals in the tests of app.rs and driver_launch.rs; change nothing else in those two files.

Headers (F13), mod.rs: delete the section between facts 10 and 11 that names the run selection and the acceptance harness as open work, with its heading. Fact 12 names both credential scans.

DRIVER-SANDBOX.md, the bullet on the replaced directories: a tool that is a symlink stays one inside, a tool found below /run or /tmp is reached through its real directory when that is allowlisted, and otherwise the launch names it.
  </action>
  <verify>
    <automated>log=$(mktemp) && heavy rtk bypass cargo test --locked --lib -- launcher::home launcher::sandbox launcher::process launcher::host launcher::run oneoff::launch >"$log" 2>&1 && for t in a_symlinked_tool_stays_a_symlink child_path_adds_the_real_directory a_symlink_entry_inside_the_project host_command_scrubs_git the_refusal_names_why_claude; do rtk bypass grep -c "$t.* ... ok" "$log" || exit 1; done  # [HEAD=0 EXPECT>=1 @f3e36f3e] each</automated>
    <automated>heavy rtk bypass cargo test --locked --test launcher_sandbox --test launcher_live_isolation --test spawn_seam_guard</automated>
    <automated>heavy rtk bypass cargo test --locked --lib -- ui::screens::driver_launch launch</automated>
    <automated>test "$(rtk bypass grep -v '^ *//' src/launcher/process.rs | rtk bypass grep -cF 'host_command(')" -ge 5  # [HEAD=3 EXPECT>=5 @f3e36f3e]</automated>
    <automated>test "$(rtk bypass grep -v '^ *//' src/launcher/process.rs | rtk bypass grep -c 'try_wait')" = 0  # [HEAD=2 EXPECT==0 @f3e36f3e]</automated>
    <automated>test "$(cat src/launcher/mod.rs src/launcher/process.rs | rtk bypass grep -cE 'leaves to later plans|in later plans')" = 0  # [HEAD=2 EXPECT==0 @f3e36f3e]</automated>
    <automated>rtk bypass grep -c 'child_path' src/oneoff/launch.rs  # [HEAD=0 EXPECT>=1 @f3e36f3e]</automated>
    <automated>heavy rtk bypass cargo clippy --locked --all-targets -- -D warnings && cargo fmt --check</automated>
  </verify>
  <done>Each listed behavior has a test that passes. Every host command of the launcher is built in one place. Clippy and fmt are clean for the whole plan. Three or four commits: host commands, sandbox tools, claude probe, headers.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| agent's commits → remote | Objects a sandboxed agent wrote leave the machine through the push |
| agent's objects → host git | The host reads those objects in the launcher-owned mirror |
| agent's names → terminal and log | Paths and messages from the commits appear in reports |
| host PATH and home → sandbox | The launcher decides which host files the agent sees |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-261223-oag-01 | Information disclosure | `push_tip` | high | mitigate | Task 1: every commit and blob the push adds passes the credential scan before the push; a failed scan pushes nothing |
| T-261223-oag-02 | Repudiation | scan limits | medium | mitigate | Task 1: counts per reason on stderr or in the message, in state.json and in the log |
| T-261223-oag-03 | Tampering | git reads in history.rs | high | mitigate | Task 1: only in the mirror, through `git_call` with host-wide configuration off, no external diff and no text conversion |
| T-261223-oag-04 | Denial of service | commit scan | medium | mitigate | Task 1: per-object and total limits, a time budget per git call, at most 20 lookups |
| T-261223-oag-05 | Spoofing | labels in reports and log | low | mitigate | Task 1: control characters replaced; the log value has no separator; a finding never holds the matched text |
| T-261223-oag-06 | Information disclosure | exhausted scan budget | medium | accept | The push goes on and the gap is reported; refusing is the owner's decision |
| T-261223-oag-07 | Tampering | pinned push URL | medium | mitigate | Task 2: read once, before any sandbox of that launch, checked with `plausible_url`; the mirror appears only when complete |
| T-261223-oag-08 | Tampering | printed gh command | medium | mitigate | Task 2: every value that is not plain is shell-quoted; the reason is redacted |
| T-261223-oag-09 | Repudiation | restored run status | low | mitigate | Task 2: only the launcher's store writes the key; the refusal and the acknowledgment stay in the log |
| T-261223-oag-10 | Information disclosure | PATH directories and symlinks | medium | mitigate | Task 3: nothing new is bound; a directory is added to PATH only when it is already visible and touches no credential directory |
| T-261223-oag-11 | Tampering | inherited GIT_* variables | medium | mitigate | Task 3: one builder removes them from every host git |
| T-261223-oag-SC | Tampering | cargo dependencies | low | accept | No dependency is added or updated; every cargo command runs with `--locked` |
</threat_model>

<verification>
- The verify commands of the three tasks. Give cargo commands a 10-minute limit; one that timed out is not a pass.
- `git status` is clean, and only the files in the frontmatter changed.
- The full suite is the coordinator's.
</verification>

<success_criteria>
- Each of the thirteen findings is fixed, or skipped in the summary with the reason why it no longer applies.
- The summary quotes the failure of the F1 test before its fix.
- The two owner decisions are listed in the summary and not built.
- docs/DRIVER-SANDBOX.md and docs/CONFIGURATION.md describe the new behavior of the scan, the mirror, the park and the sandboxed tools.
</success_criteria>

<output>
Create `.planning/quick/261223-oag-fix-the-13-verified-review-findings-in-src-launcher-review-f/261223-oag-SUMMARY.md` when done
</output>
