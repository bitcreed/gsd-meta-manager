---
quick_id: 261201-nhe
phase: quick-261201-nhe
plan: 01
subsystem: owner-inbox
tags: [owner-inbox, handoff, gsd-core-1.24.0, continue-here]
status: complete
requires: [261201-aox]
provides:
  - role handoff lists its `.continue-here.latest.<role_id>.md` files as `#c<k>` items
  - session and claimed handoff rows and `v` say why they have no command
key-files:
  modified:
    - src/state_reader/owner_items/handoff.rs
    - src/state_reader/owner_items/rules.rs
    - src/state_reader/owner_items/mod.rs
    - src/state_reader/owner_items/labels.rs
    - src/state_reader/session_handoffs.rs
    - src/ui/screens/owner_actions.rs
    - src/ui/screens/inbox.rs
    - src/ui/screens/detail.rs
    - src/inbox.rs
    - tests/owner_digest.rs
    - docs/GSD-CORE-SYNC.md
    - docs/OWNER-INBOX.md
    - docs/SCRIPTING.md
decisions:
  - "I-nhe-1..8 (INFERRED, recorded in docs/GSD-CORE-SYNC.md Next-sync item 11)"
actuals:
  tokens: 60000
  tasks: 3
  commits: 3
plan_head_before: f0b4e33b7ddc3c76b08e6d9906484cf283384dfc
plan_head_after: af358ec8
completed: 2026-12-01
---

# Quick 261201-nhe: Owner-inbox handoff gaps (Next-sync item 11) Summary

A role handoff now lists its continue-here file first (item `#c<k>`, Enter opens it read-only), and session and claimed handoff rows say why they have no command, in the row, the `inbox` text output and on `v`.

## Commits

| Task | Commit | Message |
| ---- | ------ | ------- |
| 1 (tracer) | 308804b9 | feat(owner): show a role handoff's continue-here file in the inbox |
| 2 | 95a3bf29 | feat(owner): say why a session or claimed handoff has no command |
| 3 | af358ec8 | docs: record the owner-inbox handoff re-check, Next-sync item 11 |

## What changed

- `HandoffRecord.continue_here` (handoff.rs): existence-only lookup in the pause-work locations (`.planning/`, `sketches/`, `deliberations/`, each `spikes/<dir>/`, each `<tree>/phases/<dir>/` for the root and every workstream), computed lazily and only for a `latest` record. Symlinked files and symlinked directories are never followed.
- `handoff_groups` pushes `<handoff name>#c<k>` items first (result `continue_here`, no label; `labels_of` returns none for that result). No group and no decision is added, decide stays 4 on `handoff-keyed`.
- `owner_actions::item_open_file` picks the continue-here path for Enter in the inbox screen and the Phases tab Owner block; the read still goes through `read_owner_file`.
- `KeyedHandoff::no_command_reason` and `handoff_no_command_reason(group)` (classifies the group file basename); `inbox::detail` leads the phrase with the reason, `run_plan` returns `No command: <reason>`. `command` stays null, no JSON key added; role and legacy rows and owner goldens unchanged.
- Docs: Next-sync item 11 (re-check done, I-nhe-1..8, one re-check remaining), OWNER-INBOX.md `v run` paragraph, SCRIPTING.md `id`, `name`, `result`, `command` rows.

## Upstream facts relied on (gsd-core v1.24.0)

`/gsd-resume-work` takes `--ws` and `--role` only; a session handoff is read only by its own session; another session's claim is never read and adoption is refused (`claimed by another session`); `state session-resume --handoff` removes without reading; pause-work writes the companion in the phase, spike, sketch, deliberation and `.planning/` locations. Cited by file and line in docs/GSD-CORE-SYNC.md item 11.

## Inferred decisions (all INFERRED, no human input)

I-nhe-1 session handoff: no command (no launch under another session's id). I-nhe-2 claimed handoff: no command. I-nhe-3 reason as the first clause of the row phrase and on `v`; `command` null, no JSON key. I-nhe-4 lookup exactly where pause-work writes the companion, no milestone filter. I-nhe-5 companions only for `latest` records. I-nhe-6 `#c<k>` items first, no group or decision. I-nhe-7 Enter opens the continue-here file. I-nhe-8 existence only, nothing read at scan time, `DISCLOSED_PROMPT_INPUTS` unchanged.

## Deviations from Plan

None in behavior. Process notes:
- Task 1 was written implementation-first rather than RED-first; the tests were added in the same commit and pass.
- `read_keyed_records` takes `&ProjectState` (as planned) and reads `state.identity` itself.
- The `<tree>` real-directory check is applied per tree before reading its `phases/`.
- This SUMMARY could not be written to the main-checkout path (the harness refused writes outside the worktree), so it sits at the same relative path inside the worktree, uncommitted.

## Gate results

- `cargo fmt --check`: clean.
- `cargo clippy --all-targets --locked -- -D warnings`: clean.
- `cargo test --locked`: 69 test binaries, 5050 passed, 0 failed, 19 ignored (router conformance against installed gsd-core 1.24.0 ran and passed). One lib-test compile was killed by SIGTERM under machine load from sibling worktrees; the rerun passed. No flaky test.
- Goldens (`tests/fixtures/owner_golden`) and `tests/fixtures/owner/handoff-keyed` unchanged against the base commit.

## Known Stubs

None.

## Threat Flags

None. No new launch path, no write path; the continue-here lookup uses `symlink_metadata` and `DirEntry::file_type` only (T-nhe-01, T-nhe-02, T-nhe-04, T-nhe-05 mitigated).

## Self-Check: PASSED

Commits 308804b9, 95a3bf29, af358ec8 are on branch `worktree-agent-af349ab35a1d134b0`; the source and docs tree is clean.
