---
quick_id: 261201-aox
phase: quick-261201-aox
plan: 01
status: complete
subsystem: owner inbox (state_reader/owner_items)
tags: [handoff, gsd-core-1.24.0, owner-inbox, role]
commits: 3
plan_head_before: 4694b990816e1da4f66e56c89f06b08f0d67b336
plan_head_after: d4f3b96d334452d94855eeacb28003c206109904
requirements: [QUICK-261201-aox]
key-files:
  created:
    - tests/fixtures/owner/handoff-keyed/** (11 files)
  modified:
    - src/state_reader/session_handoffs.rs
    - src/state_reader/owner_items/handoff.rs
    - src/state_reader/owner_items/rules.rs
    - src/state_reader/owner_items/mod.rs
    - src/ui/screens/owner_actions.rs
    - tests/owner_digest.rs
    - docs/GSD-CORE-SYNC.md
    - docs/OWNER-INBOX.md
    - docs/SCRIPTING.md
    - RunCommand literal sites (role: None): triage.rs, owner_block.rs, owner_settle.rs, detail.rs, owner_row_actions.rs, render_escape_guard.rs, ui/screens/inbox.rs, src/inbox.rs
---

# Quick 261201-aox: Per-session handoffs in the owner inbox

The owner inbox now lists every readable per-session handoff of the root `.planning/` (`HANDOFF.latest.<role_id>.json`, `HANDOFF.<session_id>.json`, `HANDOFF.claimed.<role_id>.<session_id>.json`) as one Decide group each, counting 1 each. A role slot carries `/gsd-resume-work --role <role_id>`; session and claimed handoffs carry no command.

Worktree: `/home/blk/projects/rust/gsd-meta-manager/.claude/worktrees/agent-a49c7df4c4f418dc3`, branch `worktree-agent-a49c7df4c4f418dc3`, base `4694b990816e1da4f66e56c89f06b08f0d67b336`.

## Commits

- `488bf1d6` feat: list per-session handoffs in the owner inbox (Task 1, tracer: fixture and integration test first, seen red, then green)
- `eb9b0237` test: pin keyed handoff counting, refusals, scope and the `--role` command (Task 2)
- `d4f3b96d` docs: record per-session handoffs in the owner inbox, Next-sync item 11 (Task 3)

## What counts as an open pause (upstream gsd-core v1.24.0)

- U1: one file per pause (`pauseFileNames`, `src/session-store.cts:380-384`); a claim renames the latest file to `HANDOFF.claimed.<role_id>.<session_id>.json` (`resume-project.md:94-115`). The three kinds never describe one pause twice, so no dedupe.
- U2: the statusline counts every readable keyed entry once, first 64 only, a refused body skipped (`hooks/gsd-statusline.js:201-225`, `:90`); `listSessions` keeps a claimed file as its owner's pause (`session-store.cts:387-420`). All three kinds are open pauses; refused entries are none (`listHandoffs` `skipped`, `:269-279`).
- U3: consumption is `consume_handoff` (`resume-project.md:330-371`) through `state session-resume --handoff`; a claimed file left behind is a session that stopped between claim and consume; another session's claimed file is not adoptable (`session-store.cts:466-472`).
- U4: `/gsd-resume-work --role <text>` claims `HANDOFF.latest.<role_id>.json` (`resume-work.md:19`; `resume-project.md:79,87`, role last); a role-less session reads only its own `HANDOFF.<session_id>.json` (`resume-project.md:79`).
- U5: the role companion `.continue-here.latest.<role_id>.md` is the same pause as its handoff (`session-store.cts:441-445`).
- U6: keyed handoffs live in the root `.planning/` only (ADR-4962 Context; `smart-entry.cts:450-459`).
- U7: no staleness upstream (ADR-4962 Context item 3).

## Decisions (all [INFERRED], recorded in docs/GSD-CORE-SYNC.md Next-sync item 11)

- I-aox-1 every readable keyed handoff (latest, session, claimed) is one open pause and one decision.
- I-aox-2 no dedupe; claimed plus a newer latest of one role are two decisions; the role companion adds no group.
- I-aox-3 root only, workstream null.
- I-aox-4 latest gives `/gsd-resume-work --role <role_id>`; session and claimed give no command.
- I-aox-5 refused entries list nothing (unlike the legacy pair's unreadable record) but use a slot of the first 64.
- I-aox-6 stale by the inbox age rule only; legacy group still ORs `legacy_handoff_stale`.
- I-aox-7 no `DISCLOSED_PROMPT_INPUTS` change (still 6): the inbox reads through the same `keyed_handoff_names` enumeration.
- I-aox-8 `run_plan` re-checks `command.role` with `is_role_id` (`Refused: <role> is not a safe role id; nothing started`).

## Deviations from plan

None in behavior. Mechanics: the `role: None` insertion was scripted; it also hit two function-signature lines (`fn debug_run() -> RunCommand {`, `fn verify(..) -> RunCommand {`), which I corrected by hand before the first build. In the rules.rs tests, groups are returned sorted by file, so the planned assertions that assumed insertion order were rewritten to look groups up by file (test-only).

## Gates

- `cargo fmt --check`: clean
- `cargo clippy --all-targets --locked -- -D warnings`: clean
- `cargo test --locked --no-fail-fast`: 69 suites, 4826 passed, 0 failed, 19 ignored (raw `test result:` lines summed; includes owner_audit_conformance over the new fixture and the router conformance against installed gsd-core 1.24.0). No flaky test failed this run.

## Known stubs / threat flags

None. No new network, auth or write surface; reads only, bounded (64 names, 256 KiB), lstat-refused symlinks/FIFOs/directories, role id re-checked before launch.

## What remains

(a) A session or claimed handoff has no `v` command; re-check at a future sync whether `/gsd-resume-work` gains a way to adopt one. (b) The role companion `.continue-here.latest.<role_id>.md` is not shown (its pause is listed through its handoff).

## Self-Check: PASSED

Commits `488bf1d6`, `eb9b0237`, `d4f3b96d` exist on the branch; fixture directory and docs edits present; worktree `git status` clean.
