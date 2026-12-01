---
quick_id: 261201-aox
mode: quick-batch
phase: quick-261201-aox
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/session_handoffs.rs
  - src/state_reader/owner_items/handoff.rs
  - src/state_reader/owner_items/rules.rs
  - src/state_reader/owner_items/mod.rs
  - src/state_reader/owner_items/triage.rs
  - src/ui/screens/owner_actions.rs
  - src/ui/screens/owner_block.rs
  - src/ui/screens/owner_settle.rs
  - src/ui/screens/detail.rs
  - src/ui/screens/owner_row_actions.rs
  - src/ui/screens/render_escape_guard.rs
  - src/ui/screens/inbox.rs
  - src/inbox.rs
  - tests/owner_digest.rs
  - tests/fixtures/owner/handoff-keyed/oracle.expect
  - tests/fixtures/owner/handoff-keyed/.planning/STATE.md
  - tests/fixtures/owner/handoff-keyed/.planning/ROADMAP.md
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.json
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.latest.coordinator.json
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.s1.json
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.claimed.reviewer.s2.json
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.s3.json
  - tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.latest.json
  - tests/fixtures/owner/handoff-keyed/.planning/phases/04-device-check/04-01-PLAN.md
  - tests/fixtures/owner/handoff-keyed/.planning/phases/04-device-check/.continue-here.latest.coordinator.md
  - docs/GSD-CORE-SYNC.md
  - docs/OWNER-INBOX.md
  - docs/SCRIPTING.md
autonomous: true
requirements: [QUICK-261201-aox]

must_haves:
  truths:
    - "Each per-session handoff gsd-core v1.24.0 writes in the ROOT `.planning/` (`HANDOFF.latest.<role_id>.json`, `HANDOFF.<session_id>.json`, `HANDOFF.claimed.<role_id>.<session_id>.json`; grammar-valid name, regular non-symlink file of at most 256 KiB holding a JSON object) is listed by the owner inbox as exactly one Decide group of kind `handoff` (file `.planning/<name>`, workstream null, phase_name its `next_action`, items from `human_actions_pending` / `blockers` with ids `<name>#a<k>` / `<name>#b<k>`), and each such group adds exactly 1 to `decide` whatever it lists; the legacy `HANDOFF.json` / `HANDOFF.md` groups per scope are byte-for-byte unchanged."
    - "A `HANDOFF.latest.<role_id>.json` group carries the typed command `/gsd-resume-work --role <role_id>` (role last, as upstream requires); a `HANDOFF.<session_id>.json` or `HANDOFF.claimed.*` group carries no command (`command` null, `v` reports `No command for this row`); the legacy groups keep `/gsd-resume-work [--ws <name>]`."
    - "No double counting: a refused keyed entry (non-object body, symlink, directory, FIFO, over 256 KiB), a non-grammar name, a name past the first 64 grammar-valid names in byte order, a keyed-looking file under `.planning/workstreams/<ws>/`, and the role companion `.continue-here.latest.<role_id>.md` each add no group; a claimed file and a later `latest` file of the same role are two decisions."
    - "A keyed handoff group's `stale` flag is the inbox age rule only (`age_days > stale_days`, written = JSON `timestamp`, else file mtime); the legacy group still ORs `ProjectState::legacy_handoff_stale`."
    - "`run_plan` refuses a command whose role is not a role id (`Refused: <role> is not a safe role id; nothing started`) and launches nothing."
    - "`DISCLOSED_PROMPT_INPUTS` stays at its 6 entries: the inbox reads keyed handoffs through the same `keyed_handoff_names` enumeration the `KEYED_HANDOFF_FAMILY` digest covers, and the owner digest reaches no model prompt."
    - "docs/GSD-CORE-SYNC.md Next-sync item 11 records the owner inbox as done at quick task 261201-aox with the I-aox decisions and the remaining gap, and the I-89h-7 bullet no longer says the inbox omits keyed handoffs; docs/OWNER-INBOX.md and docs/SCRIPTING.md describe the keyed groups and the `--role` command."
    - "Gates green: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` (conformance tests against the installed gsd-core 1.24.0 do not skip)."
  artifacts:
    - path: src/state_reader/session_handoffs.rs
      provides: "classify_keyed_handoff_name and the KeyedHandoff kind (Session, Latest { role_id }, Claimed); is_keyed_handoff_name delegates to it"
      contains: "pub(crate) fn classify_keyed_handoff_name"
    - path: src/state_reader/owner_items/handoff.rs
      provides: "read_handoffs lists the root's keyed handoffs after the per-scope legacy pair; HandoffRecord.keyed"
      contains: "keyed_handoff_names"
    - path: src/state_reader/owner_items/rules.rs
      provides: "handoff_groups: command and stale rule per kind"
      contains: "KeyedHandoff::Latest"
    - path: src/state_reader/owner_items/mod.rs
      provides: "RunCommand.role and its ` --role <role_id>` spelling"
      contains: "pub role: Option<String>"
    - path: src/ui/screens/owner_actions.rs
      provides: "run_plan role-id refusal"
      contains: "is not a safe role id"
    - path: tests/fixtures/owner/handoff-keyed/.planning/HANDOFF.latest.coordinator.json
      provides: "end-to-end fixture: legacy + latest + session + claimed + refused + role companion"
    - path: docs/GSD-CORE-SYNC.md
      provides: "Next-sync item 11 owner inbox done, I-aox decisions, remaining gap"
      contains: "Done at quick task 261201-aox"
  key_links:
    - from: src/state_reader/owner_items/handoff.rs
      to: src/state_reader/session_handoffs.rs
      via: "read_handoffs enumerates session_handoffs::keyed_handoff_names(planning_dir), classifies with classify_keyed_handoff_name and reads with read_keyed_handoff"
    - from: src/state_reader/owner_items/rules.rs
      to: src/state_reader/owner_items/mod.rs
      via: "handoff_groups builds RunCommand { verb: ResumeWork, role: Some(role_id) } for a latest record; Display spells ` --role <role_id>` last"
    - from: src/ui/screens/owner_actions.rs
      to: src/state_reader/session_handoffs.rs
      via: "run_plan re-checks command.role with session_handoffs::is_role_id before any launch"
    - from: src/registry.rs
      to: src/state_reader/session_handoffs.rs
      via: "unchanged: family_digest enumerates with the same keyed_handoff_names the inbox now reads through, so the disclosure is never narrower than any read"
---

<objective>
Make the owner inbox (Layer A `owner_items/handoff.rs` + Layer B `owner_items/rules.rs`) list the per-session handoff family gsd-core v1.24.0 writes, which quick task 261201-89h left undone (docs/GSD-CORE-SYNC.md Next-sync item 11, "Remains"). Today a project paused by any session with a runtime id shows a dashboard pause (89h) but nothing in the inbox, because `read_handoffs` reads only `HANDOFF.json` / `HANDOFF.md` per scope.

This plan reads the root `.planning/` keyed handoffs through 89h's reader (`session_handoffs::keyed_handoff_names` + `read_keyed_handoff`, the same bounded enumeration the `KEYED_HANDOFF_FAMILY` entry of `DISCLOSED_PROMPT_INPUTS` digests), lists each readable one as one Decide group that counts 1, gives a role slot the command that reaches it (`/gsd-resume-work --role <role_id>`), gives session and claimed handoffs none (no slash command started from another session reaches them), and records which files upstream counts as open pauses (verified below).

Purpose: Next-sync item 11 remainder (owner inbox), per the item description and upstream v1.24.0 semantics.
Output: keyed handoff groups in the inbox, `RunCommand.role`, a `handoff-keyed` fixture with an end-to-end test, unit guards for counting/refusal/scope/command, and the updated Next-sync note plus user docs.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@/home/blk/projects/rust/gsd-meta-manager/CLAUDE.md
@/home/blk/projects/rust/gsd-meta-manager/.planning/quick/261201-89h-per-session-handoffs-on-the-dashboard-docs-gsd-core-sync-md/261201-89h-SUMMARY.md
@/home/blk/projects/rust/gsd-meta-manager/src/state_reader/session_handoffs.rs
@/home/blk/projects/rust/gsd-meta-manager/src/state_reader/owner_items/handoff.rs

Batch rules that bind this plan: path-scoped conventional commits (`git add -- <new paths>` for new files, then `git commit -m ... -- <paths>`; never `git add -A` / `git add .`), one commit per task, US spelling; no release, tag or Cargo.toml version bump; never touch ROADMAP.md, STATE.md, phase 39/40 artifacts or `.planning/musk/ledger.jsonl`; the app never writes GSD's files; read gsd-core only at the tag (`git -C ~/projects/node/gsd-core show v1.24.0:<path>`), never its working tree, never check out or fetch there; use `rtk bypass <cmd>` whenever a check depends on raw output (rtk strips cargo's `test result:` lines). Sibling 261201-aoy edits Next-sync item 10 of docs/GSD-CORE-SYNC.md: touch only the passages named in Task 3. A parallel phase 40 may land on master; the `role: None` literal additions are mechanical if they conflict.

<verified_facts>
Researched at planning time against `~/projects/node/gsd-core` tag v1.24.0 (sha 9302bb79b05978f2f061cbaf0cfe4e9929dac960); installed gsd-core is 1.24.0 (`~/.claude/gsd-core/VERSION`). The executor need not re-derive these.

U1. One file per pause. `pauseFileNames` (src/session-store.cts:380-384) writes exactly one handoff per pause: `HANDOFF.latest.<role_id>.json` with a role, `HANDOFF.<session_id>.json` for a role-less session with an id, legacy `HANDOFF.json` with no id (also gsd-core/workflows/pause-work.md:4, :68). A claim RENAMES the latest file to `HANDOFF.claimed.<role_id>.<session_id>.json` (resume-project.md:94-115), so the latest is gone once claimed. The three kinds therefore never describe one pause twice: no dedupe is needed. A claimed file and a newer `latest` of the same role are two different pauses.
U2. What counts as an open pause. The statusline (hooks/gsd-statusline.js:201-225) reads `<root>/.planning` (:204), classifies every name, keeps the first 64 (`HANDOFF_ENTRY_CAP`, :90), and counts EVERY readable entry once: own, else `others += 1` (:218-223); a refused body is skipped (:219-220). `listSessions` (session-store.cts:387-420) sets `paused` when any entry is the caller's (:409) and ranks own entries claimed 0, session 1, latest 2, legacy 3 (:401-404): a claimed file is still its owner's pause until consumed. So, from an observer with no identity, all three keyed kinds are open pauses, each counted once; refused entries are none (`listHandoffs` puts them in `skipped`, :269-279).
U3. Consumption. resume-project.md `consume_handoff` (:330-371) removes the claimed or own handoff through `state session-resume --handoff` once the user chooses; a claimed file left behind is a session that stopped between claim and consume (docs/how-to/run-two-sessions-with-roles.md:44-46: "the owning session id removes it with `state session-resume --handoff <file name>`"). `consumeHandoffs` refuses to adopt a claimed file held by a different session (session-store.cts:466-472).
U4. Which command reaches which kind. `/gsd-resume-work --role <text>` (commands/gsd/resume-work.md:19; resume-project.md:79, regex at :87 takes everything after `--role` to the end, so `--role` must be the LAST argument) claims `HANDOFF.latest.<role_id>.json`. A role-less session reads only its OWN `HANDOFF.<session_id>.json`, and another session's `HANDOFF.claimed.*` file is never read (resume-project.md:79). The role text becomes `role_id` via `sanitizeRoleId` (session-store.cts:122-126) = `generateSlugInternal(text, 80)` (src/core-utils.cts:197-207: lowercase via `transliterateForSlug` :247-256, runs of `[^a-z0-9]` to `-`, truncate, strip edge hyphens); a valid role id (`^[a-z0-9]+(?:-[a-z0-9]+)*$`, at most 80) is a fixed point, so `--role <role_id>` claims exactly that slot.
U5. Companions. `companionOf` (session-store.cts:441-445) ties `.continue-here.latest.<role_id>.md` to its latest handoff (and `.continue-here.md` to the legacy one); they are consumed together (:474-475, :481-482). pause-work writes the companion beside the phase (pause-work.md:161, `{planning_root}/phases/XX-name/${CONTINUE_NAME}`). The role companion is the same pause as its handoff.
U6. Scope. Keyed handoffs live only in the root `.planning/` (ADR-4962 Context: "handoffs are written to the project-root `.planning/`"; smart-entry.cts:450-459; statusline :204).
U7. No staleness upstream: a keyed handoff is claimable until consumed; ADR-4962 Context item 3 notes stale `HANDOFF*.json` files accumulate.

G1. gsdmm (HEAD 6fa5e55e). `session_handoffs.rs`: `is_role_id` :55-63, `is_session_id` :67-81, `is_keyed_handoff_name` :85-111, `keyed_handoff_names` :119-131 (bounded 64, byte order), `read_keyed_handoff_text` :140-148, `read_keyed_handoff` :152-160, grammar table test :170-217. `owner_items/handoff.rs`: module doc fact 2 :15-24, `HandoffRecord` :52-71, `unreadable_handoff` :146-159, `parse_json` :161-190, `parse_markdown` :192-214, `trees` :217-228, `read_handoffs` :231-264, tests :328-528 (helpers `write`, `project`, `handoffs`). `owner_items/rules.rs`: `PauseScan` :904-909, `resume_run` :911-923, `handoff_groups` :925-994 (stale :980-981 reads `scope.legacy_handoff_stale`), decide count :1139-1149 (Handoff counts 1), test helpers `handoff()` :2379-2393, `digest_of_pause` :2408, handoff tests :2414-2510. `owner_items/mod.rs`: `RunVerb` :496-502, `RunCommand` :504-529, `read_owner_digest` :626-650, `run_command_display_spells_every_shape` :659-690. `ui/screens/owner_actions.rs`: `run_plan` :60-102 (phase/workstream refusals :73-86), `run_plan_refusals` :1201. Every `RunCommand {` literal (23 sites): rules.rs :155, :637, :917, :1514; triage.rs :325; owner_items/mod.rs :661; owner_actions.rs :1193, :1212, :1271; owner_block.rs :2196; owner_settle.rs :370; detail.rs :26707, :26712, :26717, :26783; owner_row_actions.rs :858; render_escape_guard.rs :1150; ui/screens/inbox.rs :2539, :2544, :2549, :2554, :5276; src/inbox.rs :1743. JSON output serializes `command` (the Display string), never the struct.
G2. Disclosure: `KEYED_HANDOFF_FAMILY` (src/registry.rs:779), `DISCLOSED_PROMPT_INPUTS` (:811-818, 6 entries, pinned at :3308), `family_digest` (:845-866) enumerates with `keyed_handoff_names` + `read_keyed_handoff_text`. The owner digest is consumed only by the TUI, `inbox` and `status` CLIs (src/inbox_cli.rs, src/status_cli.rs, src/ui/screens/*); no driver or model-seam path reads it.
G3. Tests: tests/owner_digest.rs `entry_of(name, alias)` :49 (copies `tests/fixtures/owner/<name>/.planning`, `now()` = 2026-11-14T00:00:00Z, stale_days 30), `handoff_groups_of`, `build_document`, `include_all`, `render_text`, `FOLD_DAYS`; handoff tests :676-760; `run_command_matches_the_command_string_in_every_fixture` :851-889 iterates every fixture. tests/owner_audit_conformance.rs iterates every fixture dir and REQUIRES an `oracle.expect` (`same` for a fixture with no audit files; upstream `audit-open` reads no handoffs).
</verified_facts>

<inferred_decisions>
Decided without a human from the facts above; record each in the SUMMARY and in docs/GSD-CORE-SYNC.md (Task 3) as INFERRED.

- I-aox-1 Open pauses: every readable keyed handoff (latest, session, claimed) is one open pause and one Decide group counting 1, as the statusline counts each readable entry once (U2). A claimed file counts: it is a pause its owner has claimed but not consumed (U2, U3).
- I-aox-2 No dedupe: one file per pause (U1); a claimed and a newer latest of one role are two decisions. The role companion `.continue-here.latest.<role_id>.md` is the same pause as its handoff (U5) and adds no group; D-06's `.continue-here.md` checkpoint group is unchanged.
- I-aox-3 Scope: keyed handoffs are read in the root `.planning/` only, once per project, workstream null (U6); a keyed-looking file under `.planning/workstreams/<ws>/` is not listed.
- I-aox-4 Commands: latest gives `/gsd-resume-work --role <role_id>` (U4); session and claimed give none, because no slash command started from another session reaches them and upstream's cleanup is the `state session-resume --handoff` CLI verb for the owning session id (U3, U4).
- I-aox-5 Refused entries list nothing (U2), unlike the legacy pair's unreadable record; the first-64 bound applies and a refused name uses its slot (I-89h-2).
- I-aox-6 Stale: a keyed group is flagged by the inbox age rule only. The dashboard's per-candidate PhaseBehind / StateNewer verdict (I-89h-3) is not applied: upstream has no staleness for a keyed handoff (U7), and another session's STATE.md writes would flag a live role pause stale.
- I-aox-7 Disclosure: no `DISCLOSED_PROMPT_INPUTS` change. The inbox reads through `keyed_handoff_names` / `read_keyed_handoff`, the enumeration `KEYED_HANDOFF_FAMILY`'s digest already covers, and the owner digest reaches no prompt (G2).
- I-aox-8 Run-time check: `run_plan` re-checks the role with `is_role_id` before any launch, as it re-checks phase tokens and workstream names.
</inferred_decisions>
</context>

<tasks>

<task type="tracer">
  <name>Task 1: A per-session handoff is one Decide group in the inbox, a role slot with its --role command (end to end)</name>
  <files>src/state_reader/session_handoffs.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/owner_items/rules.rs, src/state_reader/owner_items/mod.rs, src/ui/screens/owner_actions.rs, src/state_reader/owner_items/triage.rs, src/ui/screens/owner_block.rs, src/ui/screens/owner_settle.rs, src/ui/screens/detail.rs, src/ui/screens/owner_row_actions.rs, src/ui/screens/render_escape_guard.rs, src/ui/screens/inbox.rs, src/inbox.rs, tests/owner_digest.rs, tests/fixtures/owner/handoff-keyed/** (the eleven fixture files in files_modified)</files>
  <read_first>src/state_reader/session_handoffs.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/owner_items/rules.rs (lines 904-1000, 1139-1149), src/state_reader/owner_items/mod.rs (lines 490-530, 620-690), src/ui/screens/owner_actions.rs (lines 55-102), tests/owner_digest.rs (lines 20-60, 660-760, 851-889), tests/fixtures/owner/handoff-paused/ (ROADMAP.md, STATE.md, phases/04-device-check/04-01-PLAN.md, oracle.expect)</read_first>
  <action>
Start red: write the fixture and the integration test first, run it, see it fail, then implement.

Fixture `tests/fixtures/owner/handoff-keyed/` (per I-aox-1..6): `oracle.expect` = `same`. `.planning/ROADMAP.md` and `.planning/phases/04-device-check/04-01-PLAN.md` copied from `tests/fixtures/owner/handoff-paused/`. `.planning/STATE.md` frontmatter `status: in_progress`, `last_updated: "2026-11-13T12:00:00.000Z"`, body `# State`. `.planning/HANDOFF.json` (legacy): status paused, phase "04", next_action "Legacy next step", timestamp 2026-11-12T00:00:00.000Z. `.planning/HANDOFF.latest.coordinator.json`: status paused, phase "04", next_action "Coordinate the release", timestamp 2026-11-10T00:00:00.000Z, role "Coordinator", role_id "coordinator", one human_actions_pending object (action "Approve the plan", context "owner only"), empty blockers. `.planning/HANDOFF.s1.json`: status paused, phase "04", next_action "Finish the import", timestamp 2026-11-01T00:00:00.000Z, session_id "s1". `.planning/HANDOFF.claimed.reviewer.s2.json`: status paused, phase "04", next_action "Review the diff", timestamp 2026-09-01T00:00:00.000Z, role_id "reviewer", one blockers object (description "CI is red", workaround "rerun"). `.planning/HANDOFF.s3.json` body `[1]` (refused: not an object). `.planning/HANDOFF.latest.json` body `{}` (not the grammar). `.planning/phases/04-device-check/.continue-here.latest.coordinator.md` with frontmatter `phase: 04-device-check`, `status: in_progress` (the role companion; must add no group).

Integration test in tests/owner_digest.rs named `keyed_handoffs_are_one_decision_each_with_upstreams_commands`: `entry_of("handoff-keyed", "keyed")`; `entry.digest.decide == 4` and the document's `summary.decide == 4`; exactly four `handoff` groups, found by `file`: `.planning/HANDOFF.json` command `/gsd-resume-work` and `stale` true (legacy verdict, unchanged); `.planning/HANDOFF.latest.coordinator.json` command `/gsd-resume-work --role coordinator`, phase_name "Coordinate the release", file_status "paused", workstream null, `stale` false (4 days old, I-aox-6, although the dashboard's StateNewer verdict would call it stale), item ids `["HANDOFF.latest.coordinator.json#a1"]`; `.planning/HANDOFF.s1.json` command null, stale false; `.planning/HANDOFF.claimed.reviewer.s2.json` command null, stale true (74 days, over 30), item ids `["HANDOFF.claimed.reviewer.s2.json#b1"]`. No group names `HANDOFF.s3.json` or `HANDOFF.latest.json`, and there is no `checkpoint` group (the companion is not listed, I-aox-2). The `render_text` output contains `/gsd-resume-work --role coordinator`.

Implementation:
1. session_handoffs.rs: add `pub(crate) enum KeyedHandoff` (derive Debug, Clone, PartialEq, Eq) with `Session`, `Latest { role_id: String }`, `Claimed` (no field nothing reads: clippy dead_code). Move the body of `is_keyed_handoff_name` into `pub(crate) fn classify_keyed_handoff_name(name: &str) -> Option<KeyedHandoff>` returning the kind (upstream `classifyHandoffName`, session-store.cts:167-190); `is_keyed_handoff_name` becomes `classify_keyed_handoff_name(name).is_some()`, so the grammar stays in one place (I-89h-8). Mention the owner inbox in the module doc's reader sentence.
2. owner_items/handoff.rs: add `pub keyed: Option<KeyedHandoff>` to `HandoffRecord` (None for the legacy pair; set None in `unreadable_handoff` and `parse_markdown`). Split `parse_json` into the text parse (invalid JSON still gives `unreadable_handoff`, unchanged) and a value-based builder used by both paths, so a legacy non-object JSON body keeps today's record exactly. In `read_handoffs`, after the per-scope legacy loop and inside the same `canonicalize` guard, per I-aox-3/I-aox-5: for each name of `session_handoffs::keyed_handoff_names(planning_dir)` (root only, never per workstream), classify it, read it with `read_keyed_handoff`; a `None` read is skipped (no record); otherwise build the record from the JSON object with `rel_path` = `posix_relative(root, &path)`, `workstream` None, `modified` from the file's `symlink_metadata` mtime, `keyed` Some(kind). Rewrite module doc fact 2 (lines 15-24) to say the root's per-session handoffs are listed through `session_handoffs`, a refused one is no record (upstream skips it), and Layer B picks the command and stale rule by kind (quick task 261201-aox); update the header line to name them.
3. owner_items/mod.rs: add `pub role: Option<String>` to `RunCommand` (doc: the role slot `/gsd-resume-work` claims, already checked by `is_role_id`); in `Display`, after the ` --ws <name>` suffix, append ` --role <role>` so the role is always the last argument (U4). Add `role: None` to every other `RunCommand {` literal listed in G1 (23 sites across rules.rs, triage.rs, owner_items/mod.rs, owner_actions.rs, owner_block.rs, owner_settle.rs, detail.rs, owner_row_actions.rs, render_escape_guard.rs, ui/screens/inbox.rs, src/inbox.rs); let the compiler find any missed.
4. owner_items/rules.rs `handoff_groups` (per I-aox-4, I-aox-6): pick run and stale source by `handoff.keyed`. None: `resume_run(workstream)` and `scope.legacy_handoff_stale || age rule`, unchanged. `Some(KeyedHandoff::Latest { role_id })`: run = ResumeWork with phase None, workstream None, role Some(role_id); stale = age rule only. `Some(Session)` / `Some(Claimed)`: run None, command None, stale = age rule only. `command` stays `run.as_ref().map(ToString::to_string)`. Update the function's doc comment to name the three kinds and cite I-aox-1/4/6. The decide count needs no change (Handoff counts 1).
5. ui/screens/owner_actions.rs `run_plan` (per I-aox-8): after the workstream check, refuse a `command.role` that fails `crate::state_reader::session_handoffs::is_role_id` with `Refused: {role} is not a safe role id; nothing started`.

Commit: `feat(quick-261201-aox): list per-session handoffs in the owner inbox (gsd-core v1.24.0 ADR-4962)` (git add the new fixture files first, then path-scoped commit).
  </action>
  <verify>
    <automated>cd /home/blk/projects/rust/gsd-meta-manager && rtk bypass cargo test --locked --test owner_digest -- keyed_handoffs_are_one_decision_each_with_upstreams_commands run_command_matches_the_command_string_in_every_fixture handoff_ checkpoint_phase && rtk bypass cargo clippy --all-targets --locked -- -D warnings && test "$(rtk bypass grep -c 'pub role: Option<String>' src/state_reader/owner_items/mod.rs)" -eq 1 && test "$(rtk bypass grep -c 'Next-sync item 11 records what listing' src/state_reader/owner_items/handoff.rs)" -eq 0 && test "$(rtk bypass grep -v '^ *//' src/state_reader/owner_items/handoff.rs | rtk bypass grep -c 'keyed_handoff_names')" -ge 1</automated>
    Gate baselines: `pub role: Option<String>` in owner_items/mod.rs [HEAD=0 EXPECT==1]; the old fact-2 pointer sentence in handoff.rs [HEAD=1 EXPECT==0]; non-comment `keyed_handoff_names` in handoff.rs [HEAD=0 EXPECT>=1].
  </verify>
  <done>The new fixture's inbox shows four handoff groups (legacy, latest with `/gsd-resume-work --role coordinator`, session and claimed with no command), decide 4, no group for the refused names or the role companion; every fixture's `command` equals its typed `run`; clippy clean; committed.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Guard the counting, refusal, scope and command rules at unit level</name>
  <files>src/state_reader/session_handoffs.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/owner_items/rules.rs, src/state_reader/owner_items/mod.rs, src/ui/screens/owner_actions.rs</files>
  <read_first>src/state_reader/session_handoffs.rs (tests :162-338), src/state_reader/owner_items/handoff.rs (tests :328-528), src/state_reader/owner_items/rules.rs (tests :2375-2510), src/state_reader/owner_items/mod.rs (:655-690), src/ui/screens/owner_actions.rs (:1164-1290), tests/fixtures/owner/handoff-workstreams/.planning/workstreams/a/ (STATE.md, ROADMAP.md layout)</read_first>
  <behavior>
    - session_handoffs `keyed_names_classify_as_upstreams_kinds`: `HANDOFF.latest.coordinator.json`, `HANDOFF.latest.json.json` (role `json`), `HANDOFF.latest.a-b.json` give Latest with that role id; `HANDOFF.s1.json`, `HANDOFF.a.b.c.json`, `HANDOFF.Latest.json` give Session; `HANDOFF.claimed.coordinator.s1.json`, `HANDOFF.claimed.coordinator.a.b.json` give Claimed; `HANDOFF.json` and `HANDOFF.latest.json` give None (rows from upstream's tests/fixtures/session-handoff-cases.json and the 89h probe rows).
    - handoff.rs `a_keyed_record_carries_its_kind_and_fields`: a latest file with status "Paused", phase "02", next_action, actions, blockers and timestamp gives one record: rel_path `.planning/HANDOFF.latest.coordinator.json`, workstream None, status "paused", phase "02", actions/blockers parsed, written and modified Some, unreadable false, keyed Latest { coordinator }; a `{}` session file gives a record with status "unknown" and no items.
    - handoff.rs `refused_keyed_handoffs_list_nothing`: bodies `[1]`, `not json`, empty, a directory, an object over 256 KiB, a non-grammar `HANDOFF.latest.json` with `{}`, `HANDOFF.s6.json.bak`, and (unix) a symlink to a valid object inside the tree give no keyed record.
    - handoff.rs `keyed_handoffs_are_read_in_the_root_only`: with a workstream `a` (its STATE.md and ROADMAP.md as in the handoff-workstreams fixture), root `HANDOFF.s1.json` and `workstreams/a/HANDOFF.s9.json` give exactly one keyed record, `.planning/HANDOFF.s1.json`, workstream None.
    - handoff.rs `the_first_64_keyed_names_are_read_and_a_refused_one_uses_its_slot`: names `HANDOFF.k00.json`..`HANDOFF.k64.json` with `{}`, `HANDOFF.k00.json` a directory: 63 keyed records (k01..k63), none for k64.
    - rules.rs `each_keyed_handoff_is_one_decision_whatever_it_lists`: legacy (2 actions), latest coordinator (3 actions, 2 blockers), session, claimed reviewer (1 blocker) and latest reviewer give five Handoff groups and decide 5 (a claimed and a newer latest of one role are two decisions), each group's items matching its record.
    - rules.rs `a_keyed_handoff_command_follows_its_kind`: legacy root `/gsd-resume-work`, latest `/gsd-resume-work --role coordinator`, session None, claimed None; `command` equals the typed `run` spelled out.
    - rules.rs `a_keyed_handoff_is_stale_by_age_only`: with `legacy_handoff_stale` true and `stale_handoff` Some, a 2-day-old keyed group is not stale while the legacy group is; a keyed record 31 days old is stale.
    - mod.rs `run_command_display_spells_every_shape` gains `/gsd-resume-work --role coordinator`.
    - owner_actions.rs `run_plan_refusals` gains a role `Bad Role` refused with `Refused: Bad Role is not a safe role id; nothing started` and nothing launched, and a happy path whose closure sees `/gsd-resume-work --role coordinator`.
  </behavior>
  <action>
Add the tests in the behavior block next to each module's existing tests, reusing their helpers (handoff.rs `write` / `project` / `handoffs`; rules.rs `handoff()` gains `keyed: None` and a sibling helper that builds a keyed record with a given file name and kind; `digest_of_pause`; owner_actions.rs `group` and the existing refusal loop). Use tempdirs only; the symlink case is `#[cfg(unix)]`. These pin I-aox-1, -2, -3, -5, -6 and -8. If a test exposes a Task 1 defect, fix the production code in the same commit and note it as a deviation in the SUMMARY.

Commit: `test(quick-261201-aox): pin keyed handoff counting, refusals, scope and the --role command`.
  </action>
  <verify>
    <automated>cd /home/blk/projects/rust/gsd-meta-manager && rtk bypass cargo test --locked --lib -- keyed_names_classify_as_upstreams_kinds a_keyed_record_carries_its_kind_and_fields refused_keyed_handoffs_list_nothing keyed_handoffs_are_read_in_the_root_only the_first_64_keyed_names_are_read_and_a_refused_one_uses_its_slot each_keyed_handoff_is_one_decision_whatever_it_lists a_keyed_handoff_command_follows_its_kind a_keyed_handoff_is_stale_by_age_only run_command_display_spells_every_shape run_plan_refusals</automated>
  </verify>
  <done>All ten named tests exist and pass, and the output's `running N tests` shows at least 10 run (none filtered away by a misspelled name); committed.</done>
</task>

<task type="auto">
  <name>Task 3: Record the owner inbox as done in GSD-CORE-SYNC.md Next sync, correct the user docs, run the gates</name>
  <files>docs/GSD-CORE-SYNC.md, docs/OWNER-INBOX.md, docs/SCRIPTING.md</files>
  <read_first>docs/GSD-CORE-SYNC.md (lines 250-300, 2005-2017), docs/OWNER-INBOX.md (lines 20-35, 66-75), docs/SCRIPTING.md (lines 320-350)</read_first>
  <precondition>The installed gsd-core is 1.24.0 (`~/.claude/gsd-core/VERSION`), so the conformance tests in `cargo test --locked` run against it and do not skip.</precondition>
  <action>
docs/GSD-CORE-SYNC.md, only these passages (sibling 261201-aoy owns item 10):
- I-89h-7 bullet (around line 295-298): replace its final sentence, the one that says the owner inbox does not yet show the keyed family and points at item 11, with a sentence saying the inbox lists them since quick task 261201-aox (Next-sync item 11).
- Next-sync item 11 (around lines 2005-2017): keep the opening sentences about the dashboard (done at 89h). Replace everything from "Remains:" to the end of the item with: a bold `**Done at quick task 261201-aox**` lead for the owner inbox; one or two sentences on what landed (Layer A lists each readable per-session handoff of the root `.planning/` through `session_handoffs::keyed_handoff_names` / `read_keyed_handoff`, the enumeration the `KEYED_HANDOFF_FAMILY` digest covers, one Decide group counting 1 each; `HANDOFF.latest.<role_id>.json` runs `/gsd-resume-work --role <role_id>`; session and claimed handoffs carry no command); the decisions I-aox-1..8 from this plan, one line each, marked inferred and citing the upstream lines in verified facts U1-U7; then a short **What remains.**: (a) a session or claimed handoff has no `v` command, because no slash command started from another session reaches it and upstream's cleanup is `state session-resume --handoff <file>` from the owning session id, so a future sync re-checks whether `/gsd-resume-work` gains a way to adopt one; (b) the role companion `.continue-here.latest.<role_id>.md` is not shown (its pause is listed once, through its handoff). **Owner:** the next sync, as a re-check only.
docs/OWNER-INBOX.md: the decide bullet names the handoffs it lists (the legacy `HANDOFF.json` / `HANDOFF.md` per scope and each per-session handoff gsd-core 1.24.0 writes in the root `.planning/`, one ruling per file); the `v` run paragraph adds `--role ROLE` for a per-session role handoff, says a session or claimed handoff has no command, and that a role that is not plain is refused like a phase token or workstream name.
docs/SCRIPTING.md: the `projects[].groups[].command` row lists `/gsd-resume-work --role <role_id>` and adds per-session session and claimed handoff groups to the null cases; check the other handoff rows (`phase_name`, `items[].id`) still read true and correct any that do not.
US spelling throughout.

Then run the final gates and fix anything they surface: `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked --no-fail-fast` (sum the raw `test result:` lines in the SUMMARY; the known flaky `driver::lock::tests::probe_at_reports_absent_free_and_held` and `the_bridge_pumps_tcp_to_the_egress_socket` are being fixed by siblings 261201-aov / -aow: if one fails, rerun it alone and record the flake, do not touch those files).

Commit: `docs(quick-261201-aox): record per-session handoffs in the owner inbox (Next-sync item 11)`.
  </action>
  <verify>
    <automated>cd /home/blk/projects/rust/gsd-meta-manager && test "$(rtk bypass grep -c 'The inbox does not list keyed handoffs yet' docs/GSD-CORE-SYNC.md)" -eq 0 && test "$(rtk bypass grep -c 'still lists only' docs/GSD-CORE-SYNC.md)" -eq 0 && test "$(rtk bypass grep -c 'Done at quick task 261201-aox' docs/GSD-CORE-SYNC.md)" -ge 1 && test "$(rtk bypass grep -c -- '--role' docs/SCRIPTING.md)" -ge 1 && test "$(rtk bypass grep -c -- '--role' docs/OWNER-INBOX.md)" -ge 1 && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked</automated>
    Gate baselines: old I-89h-7 sentence [HEAD=1 EXPECT==0]; old item-11 "Remains" wording [HEAD=1 EXPECT==0]; `Done at quick task 261201-aox` [HEAD=0 EXPECT>=1]; `--role` in docs/SCRIPTING.md [HEAD=0 EXPECT>=1]; `--role` in docs/OWNER-INBOX.md [HEAD=0 EXPECT>=1].
  </verify>
  <done>Next-sync item 11 records the owner inbox as done at 261201-aox with I-aox-1..8 and the remaining gap; no doc still claims the inbox omits keyed handoffs; OWNER-INBOX.md and SCRIPTING.md describe the keyed groups and `--role`; fmt, clippy and the full test suite are green (conformance against installed 1.24.0 not skipped); committed; `git status` clean apart from files owned by others.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project `.planning/` → gsdmm reader | file names and bodies of a registered project are untrusted (a clone can plant them) |
| gsdmm inbox → launched GSD command | a role id taken from a file name becomes part of the argv of `/gsd-resume-work` on the owner's `v` |
| gsdmm → terminal / JSON output | handoff strings (`next_action`, actions, blockers) are rendered in the TUI and CLI |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-aox-01 | Elevation / Tampering | role id from `HANDOFF.latest.<role_id>.json` into the launched command | high | mitigate | Only grammar-valid names are listed (`is_role_id`: `[a-z0-9]` segments joined by single `-`, at most 80); `run_plan` re-checks `command.role` with `is_role_id` and refuses otherwise, launching nothing; `--role` is spelled last, as upstream parses it (Task 1 step 5, Task 2 `run_plan_refusals`) |
| T-aox-02 | Tampering | path handling of session/role ids in file names | medium | mitigate | Names come from `read_dir` of the root `.planning/` and pass the ASCII grammar (no `/`); each is joined as one component, so reads stay directly under `.planning/`; workstream dirs are not read for keyed names (Task 2 `keyed_handoffs_are_read_in_the_root_only`) |
| T-aox-03 | Information disclosure / Tampering | symlinked or special keyed file | high | mitigate | `read_keyed_handoff` lstat-refuses symlinks, directories and FIFOs (non-blocking) before reading; the lstat/open race stays accepted as T-89h-01 (Task 2 `refused_keyed_handoffs_list_nothing`) |
| T-aox-04 | Denial of service | many or huge keyed files | medium | mitigate | 64-name bound (`KEYED_HANDOFF_ENTRY_CAP`), 256 KiB body cap, 200 entries per list (`MAX_ENTRIES`) (Task 2 bound and cap tests) |
| T-aox-05 | Tampering | malformed JSON body | low | mitigate | A body that is not a JSON object yields no record; parsing never panics (Task 2 refusal test) |
| T-aox-06 | Spoofing | untrusted handoff text in TUI / CLI | medium | mitigate | Unchanged render path: strings pass through the existing escaping (`terminal_capped`, render_escape_guard) exactly as legacy handoff text does; no new render code |
| T-aox-07 | Information disclosure | prompt-input disclosure under-broad | low | accept | The owner digest reaches no model prompt (G2) and reads only the enumeration `KEYED_HANDOFF_FAMILY` already digests; `DISCLOSED_PROMPT_INPUTS` stays at 6 (registry pin test unchanged) |
| T-aox-08 | Tampering | gsdmm writing GSD files | low | mitigate | Read-only: the change adds reads only; no `.planning/` write path |
| T-aox-SC | Tampering | npm/pip/cargo installs | high | accept | No dependency is added; `Cargo.lock` is untouched (`--locked` gates) |
</threat_model>

<verification>
- Task 1 end-to-end: the `handoff-keyed` fixture through `parse_project_state` → `read_owner_digest` → `build_document` / `render_text` shows the four handoff groups with upstream's commands and decide 4.
- Task 2: the unit guards for counting (one per file, claimed plus newer latest is two), refusals, root-only scope, the 64 bound, the age-only stale rule, Display and `run_plan`.
- Task 3: docs gates, then `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked` (includes tests/owner_audit_conformance.rs over the new fixture and the router conformance against installed gsd-core 1.24.0).
</verification>

<success_criteria>
- The owner inbox lists every readable per-session handoff of the root `.planning/` as one decision with upstream's reachable command, and nothing else new.
- Counts follow upstream's open-pause rule (U2) with no double counting (U1, U5).
- docs/GSD-CORE-SYNC.md Next-sync item 11 is done for the owner inbox with the remaining gap stated; user docs match the behavior.
- All three gates green; three path-scoped commits.
</success_criteria>

<output>
Create `/home/blk/projects/rust/gsd-meta-manager/.planning/quick/261201-aox-owner-inbox-lists-only-legacy-handoffs-left-undone-in-item-1/261201-aox-SUMMARY.md` when done (record I-aox-1..8 as INFERRED, deviations, flakes, gate results).
</output>
