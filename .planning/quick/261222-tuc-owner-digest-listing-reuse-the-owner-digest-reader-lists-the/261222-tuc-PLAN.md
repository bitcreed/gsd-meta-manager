---
quick_id: 261222-tuc
mode: quick-batch
phase: quick-261222-tuc
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/owner_items/mod.rs
autonomous: true
must_haves:
  truths:
    - "The cost of the repeated directory listings is measured in opens and in CPU time, over the registered projects, against the parse and digest they belong to."
    - "The decision follows from a rule fixed before the measurement, and the SUMMARY states it with the numbers."
    - "`status`, `inbox` and `next --json` print what they printed before: no executable line changes."
    - "A file written between the parse and the digest is still seen by the digest: no listing is kept between the two reads."
  artifacts:
    - path: src/state_reader/owner_items/mod.rs
      provides: "doc comment on read_owner_digest: why it lists the directories itself, and the measured cost"
  key_links:
    - from: src/loader.rs
      to: src/state_reader/owner_items/mod.rs
      via: "JobKind::Digest calls read_owner_digest with the state of an earlier parse"
---

<objective>
Decide with numbers whether the owner digest should reuse the directory listings of the project
parse, and record the decision where the next reader looks for it.

Planner's judgment from the code and a first measurement: leave it. This plan confirms that with a
proper measurement and writes it down. It changes no executable code.

Purpose: 261222-ih3 left "the owner digest reader lists the same phase directories again" open. It
needs an answer, not a cache that can go stale.
Output: measured numbers and the decision in the SUMMARY; one doc comment.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@CLAUDE.md
@src/state_reader/owner_items/mod.rs
@src/loader.rs

## Why "leave it" is the expected answer

What lists what (line numbers at e1145cae):

- The parse lists `phases/` and each `milestones/*/` once per parse through
  `disk_status::PhaseListings` (`disk_status.rs:2422`), and each live phase directory once in
  `infer_disk_status_owned` (`:1425`). That last listing is consumed in the loop and never kept.
- The digest lists on its own: `scan::scan_planning` (`scan.rs:529`) and `context::scan_with`
  (`context.rs:410`) each walk every phase directory, the archived ones included;
  `handoff::read_checkpoints` lists `phases/` a third time.

First measurement by the planner (25 registered projects, warm, `strace` for the opens, CPU time of
replaying the repeated listings in C; load about 45, so treat it as rough):

| | Opens | CPU ms, all projects |
|---|---|---|
| Parse | 299 | |
| Digest | 1158 (618 distinct directories) | |
| A: digest lists a directory the parse listed | 263 | 7.7 |
| B: digest lists a directory it listed itself | 540 | 14.0 |
| Whole `inbox --json` | 1457 | 615 |

So the overlap with the parse, which is this item, is about 1% of the command. Two thirds of the
repeats are the digest repeating itself. The project with the most repeats pays 1.2 ms for A and B
together.

What sharing would take:

- **A.** The parse would have to keep every directory's entries with their file types in
  `ProjectState`. At startup the full parse and the digest are separate jobs: `JobKind::Digest(state)`
  has lower priority than every project's first parse, so its state can be seconds old. A listing
  carried in it would hide a file written in between, which the item forbids. The state is also
  compared (`PartialEq`) to decide on redraws.
- **B.** No staleness risk if it lives for one `read_owner_digest` call, but the readers filter
  differently (real directories only, regular files only for the plan flag, no type filter for audit
  names), and `scan` and `scan_open` are public entry points the conformance tests call.

## Constraints for the executor

- Run unattended. Mark decisions you infer with `[inferred]`.
- The machine is busy: `nice`, and `cargo -j 6` at most. The coordinator runs the full suite and the
  cross-target clippy once at the end; do not run them here.
- An `rtk` hook filters command output. Use `rtk bypass <cmd>` when a check depends on raw output.
- Never touch running gsd-meta-manager processes, the real config or `~/.cargo/bin`. Every run of the
  binary gets a scratch `--config`. Project trees are only read, to copy them.
- This repository is public. No project name or path of the user in any committed file: write P01,
  P02, … or totals.
- US spelling. Path-scoped conventional commits (`git commit -- <paths>`, never `git add -A`), each
  ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd
</context>

<tasks>

<task type="auto">
  <name>Task 1: Measure the repeated listings and apply the decision rule</name>
  <files>none committed; scratch files under the worktree's ignored target/tuc/ and examples/tuc_cost.rs (deleted in this task)</files>
  <read_first>
    - src/state_reader/owner_items/mod.rs, `read_owner_digest` (:757)
    - src/loader.rs, `read_job` (:366)
    - For reuse, if they still exist: the planner's `split.py` (which opens are repeats) and `ls.c` (replay) in
      /tmp/claude-1000/-home-blk-projects-oss-gsd-meta-manager/223f71ee-c7d9-488d-ad8f-3742af8e7c69/scratchpad/tuc/
  </read_first>
  <action>
**The rule, fixed before measuring.** Judge A (digest repeats a listing of the parse) and B (digest
repeats its own) separately, since they are separate designs. Sharing one of them is worth it only
if its replay costs at least 10% of the warm parse plus digest CPU summed over all projects, or at
least 5 ms of CPU in any single project. 10% is the precedent: `PhaseListings` was added because the
repeats it removed were a tenth of the whole parse. Warm parse plus digest is what every watcher
re-parse pays, and it is the smallest denominator, so the rule favors sharing. If neither is
reached: leave it. Do not adjust the rule after seeing numbers.

**Trees.** Copy each registered project's `.planning/` (only that directory, `cp -a`, no
dereferencing) to `target/tuc/trees/<alias>/.planning`, and write `target/tuc/config.json` in the
real config's format with the paths pointing at the copies. Copies because agents write to the
originals during a run. Under `target/` because it is ignored by git and on the same filesystem as
the projects. Leave out projects without `.planning/`.

**Build.** `nice cargo build --release -j 6 --bin gsd-meta-manager --example tuc_cost`, in the
background, with a throwaway harness `examples/tuc_cost.rs` that is never committed.

**Opens.** For each project trace `openat` with `strace -f` for `next <alias> --json` (parse only)
and `inbox <alias> --json` (parse plus digest) on the release binary with the scratch config, and
count the opens with `O_DIRECTORY` under `.planning`. The difference is the digest's share. From it
derive the two replay lists per project: A holds each directory of the digest's share that the parse
also opened, once; B holds each further open of a directory inside the digest's share.

**CPU.** The harness loads the scratch config. Per project it measures the thread's CPU time of
`parse_project_state`, of `read_owner_digest` in the first round (cold parse caches, what the CLI
pays) and in later rounds (warm, what the TUI pays), and of replaying lists A and B with
`std::fs::read_dir`, reading each entry's name and file type. Use CPU time, not wall time: the
machine is loaded. `/proc/thread-self/schedstat` is only as fine as a scheduler tick, so read
`CLOCK_THREAD_CPUTIME_ID`, or repeat each step until it adds up to at least 50 ms. Take the median of
at least 15 warm rounds. Record the load average.

**Result.** Write `target/tuc/result.txt`: the counts, the medians with ranges, the shares of A and
B, the largest single project (as P-number), and one last line starting with `DECISION: ` that names
the rule's outcome for A and for B.

**If the rule says share A or B**, make no code change here: put it at the top of the SUMMARY with
the numbers and the two limits a design has to keep (alive for one job only, never stored in
`ProjectState`; `status`, `inbox` and `next --json` byte-identical before and after), and let the
coordinator plan it. Task 2 then records the numbers only for the part that stays.

**Clean up.** Delete `target/tuc/trees`, `target/tuc/config.json`, the traces and
`examples/tuc_cost.rs` (and `examples/` if empty). Keep `result.txt` until the SUMMARY is written.
  </action>
  <verify>
    <automated>grep -c '^DECISION: ' target/tuc/result.txt && test ! -e target/tuc/trees && test ! -e examples/tuc_cost.rs && test -z "$(rtk bypass git status --porcelain -- examples src Cargo.toml Cargo.lock)"</automated>
  </verify>
  <done>result.txt holds opens, CPU medians and shares for A and B and the decision by the rule; the copied trees and the harness are gone; the worktree has no source change.</done>
</task>

<task type="auto">
  <name>Task 2: Record the decision at read_owner_digest</name>
  <files>src/state_reader/owner_items/mod.rs</files>
  <action>
Extend the doc comment of `read_owner_digest` (the one with "Never called from
`parse_project_state` (D-15)") by one short paragraph in plain English that says:
- it lists the phase directories itself although the parse just listed them, and that is on purpose;
- the loader can run it later than the parse that made `state`, so a listing carried over could miss
  a file written in between;
- what the repeats cost, with Task 1's numbers (CPU ms for how many projects, and the share), and
  `quick 261222-tuc`.

Plain backticks for the names, no intra-doc links to private items. Change no other line of the
file. Because no executable line changes, there is no before/after comparison of the JSON output to
make; say that in the SUMMARY.

Commit: `docs(owner-items): say why the digest lists the phase directories itself`, path-scoped,
with the two trailer lines.
  </action>
  <verify>
    <automated>cargo fmt --check && rtk bypass git diff -U0 e1145cae -- src/state_reader/owner_items/mod.rs > target/tuc/diff.txt && grep -q '^+///.*261222-tuc' target/tuc/diff.txt && ! grep -E '^[+-]' target/tuc/diff.txt | grep -Evq '^(\+\+\+ |--- |[+-]///)'</automated>
    e1145cae is the batch base; no other item of the batch touches this file. The second check fails
    when any changed line is not a `///` line.
  </verify>
  <done>The doc comment names the reason and the measured cost; the commit changes only `///` lines; `git status` is clean.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| private project trees → public repository | the measurement reads trees of private projects; this repository is public |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-tuc-01 | I | measurement copies and results | medium | mitigate | copies stay under the ignored `target/tuc/` and are deleted in Task 1; the SUMMARY and the comment use P-numbers and totals only |
| T-tuc-02 | T | the user's project trees and real config | low | mitigate | trees are copied, never written; every run uses the scratch `--config` |

No package is installed.
</threat_model>

<verification>
- Task 1 and Task 2 checks pass.
- `git status` is clean, and no project name or path of the user is in the SUMMARY or the commit.
</verification>

<success_criteria>
- Opens and CPU time of the repeated listings are known, split into A and B, with their share of the
  warm parse plus digest.
- The rule's outcome is stated in the SUMMARY's first lines ("left as it is, because …"), including
  that most repeats are the digest repeating itself, not the parse.
- No behavior changes, and no listing outlives one read.
</success_criteria>

<output>
Create `.planning/quick/261222-tuc-owner-digest-listing-reuse-the-owner-digest-reader-lists-the/261222-tuc-SUMMARY.md` when done
</output>
