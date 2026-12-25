---
quick_id: 261224-jhf
phase: quick-261224-jhf
plan: 01
subsystem: release, acceptance harnesses, docs
tags: [release-workflow, acceptance, oracle, docs, review-findings]
status: complete
completed: 2026-12-24
requirements-completed: [F1, F2, F3, F5, F6, F7, F8, F9, F10, F11, F12, F13]
requirements-partial: [F4]
key-files:
  created:
    - docs/RELEASE.md
    - docs/GSD-CORE-SYNC-ARCHIVE.md
  modified:
    - AGENTS.md
    - .github/workflows/release.yml
    - scripts/pre-tag-check.sh
    - scripts/launcher-acceptance.sh
    - scripts/prompt-acceptance.sh
    - scripts/install-conformance-oracle.sh
    - tests/common/mod.rs
    - tests/launcher_acceptance.rs
    - tests/prompt_acceptance.rs
    - docs/GSD-CORE-SYNC.md
actuals:
  tokens: 95541
  tasks: 3
  commits: 11
plan_head_before: 72a7cf4143c9561df155f69b5bc3bfd29f4a6afa
plan_head_after: 102599d37a0a93f2ce123e477d20f79cf91353d2
---

# Quick 261224-jhf: Review findings set 01 Summary

The acceptance proofs run again on the archived evidence, the release workflow is pinned to commits and
builds from the lockfile, and the files every agent reads hold only what is true today.

`actuals.tokens` is large because the sync record's text was moved between two files.

## Findings

| Finding | Commit | Result |
|---|---|---|
| F1 AGENTS.md | `3abb9b1c` | rewritten to about 1,000 tokens without section markers; the release steps are in docs/RELEASE.md |
| F2 debug info | `6497427e` | `[profile.dev] debug = "line-tables-only"` |
| F3 release workflow | `cf3be209` | all actions pinned to commits confirmed with `git ls-remote`; no cache in the publish job; `--locked` on build and test |
| F4 STATE.md | `3abb9b1c` | step 4 of docs/RELEASE.md prunes it at each milestone; the first pruning is a coordinator step |
| F5 log file name | `c613f249` | dated name, tail command with the UTC date |
| F6 `add` and a running TUI | `c613f249` | no restart; what to do without `.planning/` |
| F7 sync record | `102599d3` | 175 KB to 67 KB; closed history moved to docs/GSD-CORE-SYNC-ARCHIVE.md |
| F8 `next.detail` example | `3b1d0a5f` | `"4"` in SCRIPTING.md and the skill; field description corrected |
| F9 oracle version | `fbb10c8e` | reads `VERSION` first, then package.json |
| F10 acceptance evidence | `9d4c3510` | scripts and tests look in the current and the archived place; a missing folder is an error |
| F11 raw transcripts | `561f8c21` | ignored by folder name; five files untracked |
| F12 lint of tests | `c389af9c` | publish job and gates 3 to 5 run the same three locked commands |
| F13 script comments | `f7eadf3b` | no line numbers, counts or references to removed code |

## Failing assertions seen first

- F10, both files, `check_gives_the_recorded_verdict_of_every_committed_case`: `l1: EVIDENCE FAIL missing LOG.md in l1 ... left: Some(1) right: Some(0)`, and the same for h1.
- F10, both files, `the_evidence_is_found_before_and_after_a_milestone_archive`: `left: Some(1) right: Some(2)`.
- F9, `the_oracle_script_names_the_installed_version`: `want "installed version: 0.0.1" for VERSION Some("0.0.1"), package.json None`.
- F8, `the_status_examples_show_the_phase_as_the_detail_of_a_verification_gate`: `left: String("human_needed") right: String("4")`.

`the_committed_evidence_is_never_spent_over`, one per harness, was added with the fix and was not run against the old scripts.

## Tests

- `launcher_acceptance` 10 passed; `prompt_acceptance` 23 passed, 2 ignored (paid live runs); no skip line.
- `driver_router_conformance` 9 passed; `status_cli` 34 passed.
- Sync-record tests in the library: 5 passed.
- Both harness selftests pass. `cargo fmt --check` is clean. Cargo.lock is unchanged.
- `heavy cargo clippy --locked --all-targets -- -D warnings`: clean (exit 0)
- The full suite was not run; that is the coordinator's step.

## Deviations from the plan

- F13: the oracle script's comment no longer names a sibling block in pre-tag-check.sh. The plan wanted a reference without line numbers, but that block was removed.
- F13: the reason in the gate 4 comment and in the workflow's Test comment was shortened, because both described a difference that is closed.
- F10: added the two tests named above, since the check for existing evidence had looked at the missing folder too.
- F10: `prompt-acceptance.sh` needs the phase 28 folder as well, because it sources the other script, which looks up its own phase.
- F7: the check for lost lines ignores leading spaces, because the numbered items became plain paragraphs. It lists 13 item numbers, 3 changed links and 2 reworded sentences, nothing else.

## Decisions (inferred, all reversible)

- F1: all managed sections go, because one marker left is enough for the generator to add the others again.
- F1: AGENTS.md keeps a short "Release Process" section, since other instructions name it.
- F2: line tables rather than no debug info, so that backtraces keep file and line.
- F3: the msrv and cross-target jobs hold no token and keep their cache, pinned.
- F4: STATE.md has one writer, the coordinator.
- F7: open items keep their numbers, because ROADMAP.md and REQUIREMENTS.md cite them.
- F10: h2 keeps its recorded FAIL. `prereg_gate` is unchanged, so `run d33` stays refused.
- F11: the files leave the tree, not the history.

## Left for the coordinator

1. Prune STATE.md as the plan's coordinator step describes.
2. The merge deletes the five raw transcripts from the main checkout. To keep local copies, write them back from the commit before the merge with `git show <commit>:<path>`; they are ignored from then on.
3. The changed workflow is proven only by a run on GitHub: after the push, start release.yml by hand. That run publishes nothing.

## Optional, for the owner

crates.io trusted publishing (OIDC) in place of the stored token. It needs a setting at crates.io.

## Self-Check: PASSED
