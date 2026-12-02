---
quick_id: 261201-nhe
mode: quick-batch
phase: quick-261201-nhe
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/state_reader/session_handoffs.rs
  - src/state_reader/owner_items/handoff.rs
  - src/state_reader/owner_items/rules.rs
  - src/state_reader/owner_items/mod.rs
  - src/state_reader/owner_items/labels.rs
  - src/ui/screens/owner_actions.rs
  - src/ui/screens/inbox.rs
  - src/ui/screens/detail.rs
  - src/inbox.rs
  - tests/owner_digest.rs
  - docs/GSD-CORE-SYNC.md
  - docs/OWNER-INBOX.md
  - docs/SCRIPTING.md
autonomous: true
requirements: [QUICK-261201-nhe]

estimate:
  tokens: 140000
  raw_tokens: 140000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - "A role handoff group (`.planning/HANDOFF.latest.<role_id>.json`) lists each `.continue-here.latest.<role_id>.md` file that exists where gsd-core's pause-work writes it (`.planning/`, `.planning/sketches/`, `.planning/deliberations/`, `.planning/spikes/<dir>/`, `<scope>/phases/<dir>/` for the root and each workstream) as one item before its action and blocker items: id `<handoff name>#c<k>`, name the POSIX path relative to the project root, result `continue_here`, no label. It adds no group and no decision (decide stays 4 on the `handoff-keyed` fixture)."
    - "Session and claimed handoff groups and the legacy pair list no continue-here item; a file of another role, a symlink, a directory, a file reached through a symlinked directory and a file outside the pause-work locations (for example `.planning/quick/<dir>/`) are not listed."
    - "Enter on a continue-here item, in the inbox screen and in the Phases tab's Owner block, opens that file in the read-only viewer through `read_owner_file`; Enter on any other item still opens its group's file."
    - "A session handoff row (`.planning/HANDOFF.<session_id>.json`) reads `only the pausing session resumes it` and a claimed handoff row (`.planning/HANDOFF.claimed.<role_id>.<session_id>.json`) reads `claimed by another session`, as the first clause of the row phrase in the TUI and the `inbox` text output; `v` on either reports `No command: <that reason>` and launches nothing; their `command` stays null; the role handoff keeps `/gsd-resume-work --role <role_id>` and every legacy handoff row is unchanged (owner golden fixtures byte-identical)."
    - "docs/GSD-CORE-SYNC.md Next-sync item 11 records the re-check at gsd-core v1.24.0 as done at quick task 261201-nhe with decisions I-nhe-1..8 and the one remaining re-check; docs/OWNER-INBOX.md and docs/SCRIPTING.md describe the reason and the continue-here item."
    - "Gates green: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` (the router conformance against the installed gsd-core 1.24.0 does not skip)."
  artifacts:
    - path: src/state_reader/owner_items/handoff.rs
      provides: "HandoffRecord.continue_here, filled for a latest record from the pause-work locations"
      contains: "continue_here"
    - path: src/state_reader/owner_items/rules.rs
      provides: "handoff_groups emits the `#c<k>` continue-here items first"
      contains: "CONTINUE_HERE_RESULT"
    - path: src/state_reader/owner_items/mod.rs
      provides: "CONTINUE_HERE_RESULT and handoff_no_command_reason"
      contains: "pub const CONTINUE_HERE_RESULT"
    - path: src/state_reader/session_handoffs.rs
      provides: "KeyedHandoff::no_command_reason"
      contains: "fn no_command_reason"
    - path: src/ui/screens/owner_actions.rs
      provides: "item_open_file and the run_plan reason refusal"
      contains: "fn item_open_file"
    - path: src/inbox.rs
      provides: "detail() leads a session or claimed handoff phrase with the reason"
      contains: "handoff_no_command_reason"
    - path: docs/GSD-CORE-SYNC.md
      provides: "Next-sync item 11 re-check done, I-nhe decisions"
      contains: "Done at quick task 261201-nhe"
  key_links:
    - from: src/state_reader/owner_items/handoff.rs
      to: src/state_reader/session_handoffs.rs
      via: "read_keyed_records looks up companions only for KeyedHandoff::Latest { role_id } (upstream companionOf)"
    - from: src/state_reader/owner_items/rules.rs
      to: src/state_reader/owner_items/mod.rs
      via: "handoff_groups pushes signal_item(<base>#c<k>, path, CONTINUE_HERE_RESULT) per HandoffRecord.continue_here entry"
    - from: src/ui/screens/inbox.rs
      to: src/ui/screens/owner_actions.rs
      via: "Enter on an item stop calls open_at with owner_actions::item_open_file(&group, &item)"
    - from: src/ui/screens/detail.rs
      to: src/ui/screens/owner_actions.rs
      via: "the Owner block's Enter on an item stop calls open_at with owner_actions::item_open_file(&group, &item)"
    - from: src/inbox.rs
      to: src/state_reader/owner_items/mod.rs
      via: "detail() asks handoff_no_command_reason(group), which classifies the group file's basename with session_handoffs::classify_keyed_handoff_name"
    - from: src/ui/screens/owner_actions.rs
      to: src/state_reader/owner_items/mod.rs
      via: "run_plan's missing-command refusal reads handoff_no_command_reason(group)"
---

<objective>
Close the two owner-inbox gaps that quick task 261201-aox left in docs/GSD-CORE-SYNC.md Next-sync item 11 ("What remains"), against gsd-core v1.24.0 (tag `v1.24.0`, sha 9302bb79b05978f2f061cbaf0cfe4e9929dac960; installed `~/.claude/gsd-core/VERSION` 1.24.0):

(a) Session and claimed handoffs get no run command. Researched below: gsd-core v1.24.0 has no resume path that a session started by gsdmm can take for either kind, so per the item ("otherwise show the reason in the row") each row now says why, and `v` prints the same reason.
(b) The role's `.continue-here.latest.<role_id>.md` file is not shown. It now appears as an item of its role handoff's group, located where pause-work writes it, and Enter on it opens it read-only.

Purpose: the item 261201-nhe brief; every decision below is traced to an upstream fact (U-n) or a gsdmm fact (G-n).
Output: companion items (tracer), the no-command reason (expansion), the updated item 11 note and user docs.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@CLAUDE.md
@.planning/quick/261201-aox-owner-inbox-lists-only-legacy-handoffs-left-undone-in-item-1/261201-aox-SUMMARY.md
@src/state_reader/owner_items/handoff.rs
@src/state_reader/session_handoffs.rs (read 84-133 only: `KeyedHandoff`, `classify_keyed_handoff_name`)

Batch rules that bind this plan: run every command from the repository root you work in (the worktree root when isolated; never `cd` to the main checkout). Before Task 1, record the starting commit with `BASE=$(git rev-parse HEAD)`; the fixture gates below diff against it. Path-scoped conventional commits, one per task (`git commit -m ... -- <paths>`; never `git add -A` / `git add .`), US spelling. No release, tag or Cargo.toml version bump. Never touch ROADMAP.md, STATE.md, phase artifacts or `.planning/musk/ledger.jsonl`. The app never writes GSD's files. Read gsd-core only at the tag (`git -C ~/projects/node/gsd-core show v1.24.0:<path>`), never its working tree; never check out or fetch there. Use `rtk bypass <cmd>` whenever a check depends on raw output (rtk strips cargo's `test result:` lines). Large files: grep for the function, then Read with offset/limit; never read src/ui/screens/detail.rs or src/app.rs whole.

Sibling items of this batch share files; touch only the passages named here so merges stay clean: 261201-nhd edits src/inbox.rs (phase cells), src/state_reader/owner_items/mod.rs (`OwnerDigest`), src/ui/screens/owner_actions.rs (`copy_text`), src/ui/screens/inbox.rs and src/ui/screens/detail.rs (copy call sites) and docs/SCRIPTING.md (bracket text rows); 261201-nhc and 261201-nhf edit src/ui/screens/detail.rs and other items of docs/GSD-CORE-SYNC.md. Edit only Next-sync item 11 of docs/GSD-CORE-SYNC.md.

<verified_facts>
Researched at planning time; the executor need not re-derive these.

U1. `/gsd-resume-work` takes `--ws <name>` and `--role <text>` only (commands/gsd/resume-work.md:19; gsd-core/workflows/resume-project.md initialize step and :87, the role regex takes everything after `--role`). No argument names a handoff file or a session id.
U2. Session handoff. "A session without a role reads its own `.planning/HANDOFF.<session_id>.json`" (resume-project.md:79); `state sessions` ranks the caller's own files claimed 0, session 1, latest 2, legacy 3 (src/session-store.cts:403) and ownership of a keyed file is its filename (`isOwnHandoff`, :209). The how-to says "`/gsd-resume-work` in that same session reads it" (docs/how-to/run-two-sessions-with-roles.md:42). A session id changes on `/clear` and restart (docs/adr/4962-per-session-pause-and-handoff-claim.md, Context item 3), so a session gsdmm starts never owns another session's file. In such a session the claim step prints nothing and consume_handoff only records the resume (`--keep-handoff`, resume-project.md:367-369).
U3. Claimed handoff. "Another session's `HANDOFF.claimed.*` file is never read" (resume-project.md:79); adopting one held by a different session is refused with `claimed by another session` (session-store.cts:466-471); only the owning session id removes it (run-two-sessions-with-roles.md:46). A claimed file may be a resume in progress (ADR-4962 Decision 3).
U4. The one cross-session verb, `state session-resume --handoff NAME`, adopts by REMOVING the file and its companion, without reading it (session-store.cts:453-476; docs/CLI-TOOLS.md:197): cleanup, not a resume.
U5. Identity override. `GSD_SESSION_KEY` heads the session-id keys (src/active-workstream-store.cts:23-24; `SESSION_ENV_KEYS`, session-store.cts:49; docs/reference/environment-variables.md:18 "Set `GSD_SESSION_KEY` to choose the key yourself"). ADR-4962 Decision 4 exists so that no session treats another's handoff as its own ("a wrong 'this is mine' deletes another session's handoff"). A launch under another session's id would also share that session's workstream pointer and milestone locks.
U6. Companion name and owner. `continueHereName(roleId)` is `.continue-here.latest.<role_id>.md` with a role, `.continue-here.md` without (session-store.cts:158-161). `companionOf` ties the role companion to the `latest` kind only, the legacy name to the legacy kind, and nothing to session or claimed (:441-445). `state sessions` reports `continue_here_path` only for a regular file directly in `.planning/` (:398).
U7. Where pause-work writes the companion (gsd-core/workflows/pause-work.md:38-43, :64, :68, :161): phase work `{planning_root}/phases/XX-name/` (`{planning_root}` is the active scope's root, a workstream's own root for a workstream session), spike `.planning/spikes/SPIKE-NNN/`, sketch `.planning/sketches/`, deliberation `.planning/deliberations/`, research and default `.planning/`. Resume reads `.continue-here*.md` under `.planning`, `${PLANNING_ROOT}/*/`, `${PLANNING_ROOT}/*/*/` (resume-project.md:153) and, with a role, reads that role's file (:195); consume removes the role's file from the same places (:383).

G1. gsdmm at f0b4e33b. src/state_reader/session_handoffs.rs: `KeyedHandoff` :84-94 (Session, Latest { role_id }, Claimed), `classify_keyed_handoff_name` :96-128, tests from :184. src/state_reader/owner_items/handoff.rs: `HandoffRecord` :59-81, `unreadable_handoff` :159-173, `handoff_from_value` :188-218, `parse_markdown` :220-243, `trees` :245-257 (root `.planning` and each workstream tree from `state.scopes()`), `read_handoffs` :259-300, `read_keyed_records` :302-331, tests :395-804 (helpers `write` :401, `project` :406, `handoffs` :420, `keyed_records` :547; workstream setup as in `keyed_handoffs_are_read_in_the_root_only` :626). src/state_reader/owner_items/rules.rs: `signal_item` :680-693 (category Unknown), `handoff_groups` :987-1078 (items :1005-1021, command by kind :1036-1051), test helper `handoff()` :2468-2483 (a `HandoffRecord` literal). src/state_reader/owner_items/mod.rs: `pub use labels::...` :58, `OwnerItem` :474-487, `RunCommand` :515-542, `OwnerGroup` :546-567. src/state_reader/owner_items/labels.rs: `labels_of` :71-86 (`resolved_words` :54-62 matches `\bresolved\b`, so a path segment `07-resolved-x` would label an item "looks resolved"). src/inbox.rs: `detail` :365, Handoff branch :391-410 (parts joined with ` · `), `group_line_ext` and `collapsed_of_in` use `detail`, `COLLAPSED_MAX_CELLS` 100 (the phrase is cut from its end). src/ui/screens/owner_block.rs:497 draws `inbox::detail(group)` for the TUI row. src/ui/screens/owner_actions.rs: `run_plan` :61-112 (`no_command` :72-73), `read_owner_file` :212 (canonical containment in `.planning/`, regular file, 1 MiB), `open_at` :307-319, test helper `group` :1204 (kind Uat), `run_plan_refusals` :1246. Enter on an item stop: src/ui/screens/inbox.rs:1926-1929 and src/ui/screens/detail.rs:2733-2742, both pass `&group.file`. src/ui/screens/owner_row_actions.rs:207 offers `v` only when `group.run.is_some()` (unchanged here).
G2. Fixture `tests/fixtures/owner/handoff-keyed` already holds `.planning/phases/04-device-check/.continue-here.latest.coordinator.md` beside `HANDOFF.latest.coordinator.json` (role `coordinator`, next_action `Coordinate the release`), `HANDOFF.s1.json` (`Finish the import`), `HANDOFF.claimed.reviewer.s2.json` (`Review the diff`, one blocker), the legacy `HANDOFF.json` and two refused entries. tests/owner_digest.rs `keyed_handoffs_are_one_decision_each_with_upstreams_commands` :764-823 pins `item_ids(latest) == ["HANDOFF.latest.coordinator.json#a1"]` and uses `entry_of`, `build_document`, `include_all`, `handoff_groups_of`, `render_text`, `Filters`, `FOLD_DAYS`, `groups`. The owner golden fixtures (`tests/fixtures/owner_golden/*`) contain only a legacy workstream handoff row (`ws v14 handoff  voice-pass  paused  /gsd-resume-work --ws v14`), so they must not change.
</verified_facts>

<inferred_decisions>
Decided without a human from the facts above; record each as INFERRED in the SUMMARY and in docs/GSD-CORE-SYNC.md item 11 (Task 3).

- I-nhe-1 Session handoff: no command. gsd-core v1.24.0 resumes `HANDOFF.<session_id>.json` only in the session that wrote it (U1, U2); its one cross-session verb removes the file without reading it (U4). Rejected: launching `/gsd-resume-work` under `GSD_SESSION_KEY=<session_id>` impersonates the paused session, which ADR-4962 Decision 4 exists to prevent, and drags in its workstream pointer and locks (U5); instructing `/gsd-resume-work` in plain language to read the file would override the workflow's own ownership rule (U2), not supply a semantic gsd-core lacks.
- I-nhe-2 Claimed handoff: no command. Never read by another session, adoption refused, only its owning session clears it, and it may be a live resume (U3). Taking it over could race that resume.
- I-nhe-3 The reason: `only the pausing session resumes it` (session) and `claimed by another session` (claimed; upstream's own refusal wording, U3), shown as the FIRST clause of the handoff row phrase so the end-cut of a long row never drops it, and as `No command: <reason>` from `v`. `command` stays null and the JSON gains no key (logged to musk as M-0073); the row-action menu still omits `v` for these rows, as for every row without a command (logged as M-0074).
- I-nhe-4 Where the companion is looked up: exactly where pause-work writes it (U7): `.planning/`, `.planning/sketches/`, `.planning/deliberations/`, each directory under `.planning/spikes/`, and each directory under `<tree>/phases/` for the root and every workstream tree. Not the resume glob's wider reach (U7) and not `state sessions`' root-only check (U6), which misses the phase directory where pause-work usually writes it. No milestone filter: the pause is the open handoff, wherever its companion sits.
- I-nhe-5 Only a `latest` record gets companions (U6 `companionOf`). A claimed file's role can still have a `.continue-here.latest.<role_id>.md` on disk, but the role's next pause overwrites it, so it is not attributed to the claim. The legacy `.continue-here.md` keeps its own checkpoint group (unchanged, I-aox-2).
- I-nhe-6 Shown as items of the role handoff group, before its action and blocker items so `MAX_ITEMS` never hides them: id `<handoff name>#c<k>` (k from 1, paths in byte order), name the POSIX path relative to the project root, result `continue_here`, category unknown, no reason. No group and no decision is added (I-aox-2 stands); `counts.checks` counts them as listed items; `labels_of` gives them no label.
- I-nhe-7 Enter on a continue-here item opens that file in the read-only viewer through `read_owner_file`; Enter on any other item keeps opening its group's file.
- I-nhe-8 Existence only: a companion is listed when `symlink_metadata` says regular file; directories are entered only when they are real directories (`DirEntry::file_type` / `symlink_metadata`, never through a symlink). Nothing is read at scan time, so `DISCLOSED_PROMPT_INPUTS` is unchanged (the owner digest reaches no prompt, I-aox-7).
</inferred_decisions>
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: Show the role's continue-here file under its role handoff, end to end (Layer A lookup, Layer B item, JSON and TUI, Enter opens it)</name>
  <files>tests/owner_digest.rs, src/state_reader/owner_items/handoff.rs, src/state_reader/owner_items/rules.rs, src/state_reader/owner_items/mod.rs, src/state_reader/owner_items/labels.rs, src/ui/screens/owner_actions.rs, src/ui/screens/inbox.rs, src/ui/screens/detail.rs</files>
  <behavior>
    - tests/owner_digest.rs new `a_role_handoff_lists_its_continue_here_file` over the `handoff-keyed` fixture (G2): the latest group's item ids are `HANDOFF.latest.coordinator.json#c1` then `HANDOFF.latest.coordinator.json#a1`; item `#c1` has name `.planning/phases/04-device-check/.continue-here.latest.coordinator.md`, result `continue_here`, labels `[]`; the `.planning/HANDOFF.s1.json`, `.planning/HANDOFF.claimed.reviewer.s2.json` and `.planning/HANDOFF.json` groups have no item whose result is `continue_here`; `summary.decide` stays 4 and no group has kind `checkpoint`.
    - handoff.rs unit `a_role_slot_lists_its_continue_here_files_where_pause_work_writes_them`: with `HANDOFF.latest.coordinator.json`, `HANDOFF.s1.json` and `HANDOFF.claimed.coordinator.s2.json` (each `{}`) and a workstream `a` set up as in `keyed_handoffs_are_read_in_the_root_only`, the latest record's `continue_here` is exactly, in byte order: `.planning/.continue-here.latest.coordinator.md`, `.planning/deliberations/...`, `.planning/phases/02-open/...`, `.planning/sketches/...`, `.planning/spikes/SPIKE-001/...`, `.planning/workstreams/a/phases/01-open/...` (each ending `.continue-here.latest.coordinator.md`). Not listed: `.planning/quick/x/.continue-here.latest.coordinator.md`, `.planning/phases/02-open/.continue-here.latest.other.md`, `.planning/phases/02-open/.continue-here.md`, a DIRECTORY named `.planning/phases/03-x/.continue-here.latest.coordinator.md`, and on unix a symlinked file `.planning/phases/04-y/.continue-here.latest.coordinator.md` and a file inside a symlinked directory `.planning/phases/05-link` (pointing at a tempdir outside the project). The session and claimed records' `continue_here` are empty.
    - labels.rs unit `a_continue_here_item_carries_no_label`: an item with result `continue_here` and name `.planning/phases/07-resolved-x/.continue-here.latest.ok.md` gets no label in Lane::Decide and Lane::Test, while the same name with result `human_action` in Lane::Decide gets `LooksResolved` (the guard, not the name, removes it).
    - owner_actions.rs unit `enter_on_a_continue_here_item_opens_that_file`: for a Handoff group with file `.planning/HANDOFF.latest.coordinator.json`, `item_open_file` returns the item's name for a `continue_here` item and the group file for a `human_action` item; for a Uat group whose item has result `continue_here`, it returns the group file.
    - The existing `keyed_handoffs_are_one_decision_each_with_upstreams_commands` assertion on the latest item ids becomes `[#c1, #a1]`; everything else in it stays.
  </behavior>
  <action>
RED first: add `a_role_handoff_lists_its_continue_here_file` to tests/owner_digest.rs (beside the keyed test at :764, reusing its helpers) and see it fail, then implement.

1. src/state_reader/owner_items/mod.rs: add `pub const CONTINUE_HERE_RESULT: &str = "continue_here";` with a doc comment (the item result of a role handoff's continue-here file, I-nhe-6). No other edit in this file in Task 1.

2. src/state_reader/owner_items/handoff.rs (I-nhe-4, I-nhe-5, I-nhe-8):
   - Add `pub continue_here: Vec<String>` to `HandoffRecord` (doc: POSIX paths relative to the project root of the role's `.continue-here.latest.<role_id>.md` files, filled only for a `latest` record). Set it to `Vec::new()` in `unreadable_handoff`, `handoff_from_value`, `parse_markdown` and in the rules.rs test helper `handoff()` (:2468).
   - Add `fn continue_here_dirs(planning_dir: &Path, state: &ProjectState) -> Vec<PathBuf>`: the candidate directories of U7, each a real directory: `planning_dir` itself; `planning_dir/sketches` and `planning_dir/deliberations` when `symlink_metadata` says directory; every entry of `planning_dir/spikes` whose `DirEntry::file_type()` is a directory; for every tree from the existing `trees(planning_dir, state)` helper (root and each workstream), every entry of `<tree>/phases` whose `DirEntry::file_type()` is a directory, after checking `<tree>` and `<tree>/phases` with `symlink_metadata` as real directories. A missing or unreadable directory contributes nothing. Doc comment cites pause-work.md:38-43 and :161 and says why the resume glob and `state sessions` are not followed (I-nhe-4).
   - Add `fn role_continue_here_files(dirs: &[PathBuf], root: &Path, role_id: &str) -> Vec<String>`: the name is `.continue-here.latest.<role_id>.md` (`role_id` already passed `is_role_id`, so it is one plain path component); a path is listed when `symlink_metadata` reports a regular file (`file_type().is_file()`, which is false for a symlink); results are `posix_relative(root, &path)`, sorted and deduplicated. No file is opened or read.
   - Change `read_keyed_records` to take `state: &ProjectState` instead of `identity` (it reads `&state.identity` itself) and update the call in `read_handoffs`. Compute `continue_here_dirs` once, lazily, only when a record is `KeyedHandoff::Latest`; for such a record set `record.continue_here = role_continue_here_files(&dirs, root, role_id)`. Session and claimed records keep an empty list.
   - Update module doc fact 2 with one sentence on the companion lookup (quick task 261201-nhe).
   - Add the unit test from the behavior list, using the module's `write`, `project`, `handoffs` helpers; create the symlinks under `#[cfg(unix)]` as `a_symlinked_handoff_is_never_followed_out_of_the_tree` does.

3. src/state_reader/owner_items/rules.rs `handoff_groups` (I-nhe-6): before the actions loop, push one `signal_item(format!("{base}#c{}", at + 1), path.clone(), CONTINUE_HERE_RESULT.to_owned(), None)` per `handoff.continue_here` entry, so continue-here items come first. Extend the function doc with one sentence (quick task 261201-nhe). Nothing else in the group changes: same lane, kind, command, stale rule and decide count.

4. src/state_reader/owner_items/labels.rs `labels_of`: return no labels for an item whose `result` equals `CONTINUE_HERE_RESULT` (a path is not a check whose words can say "resolved"); add the unit test from the behavior list.

5. src/ui/screens/owner_actions.rs (I-nhe-7): add `pub(crate) fn item_open_file<'a>(group: &'a OwnerGroup, item: &'a OwnerItem) -> &'a str` next to `open_at`: `&item.name` when `group.kind == Kind::Handoff` and `item.result == CONTINUE_HERE_RESULT`, else `&group.file`; doc says the read still goes through `read_owner_file` (containment, regular file, 1 MiB). Add the unit test from the behavior list.

6. Call sites: in src/ui/screens/inbox.rs (:1928, the `SubStop::Item` arm) and src/ui/screens/detail.rs (:2736-2742, the `owner_block::SubStop::Item` arm) replace the `&group.file` argument of `open_at` with `owner_actions::item_open_file(&group, &item)`. Change nothing else in those files.

7. Update the existing keyed test's latest item-id assertion (G2) to `["HANDOFF.latest.coordinator.json#c1", "HANDOFF.latest.coordinator.json#a1"]`.

Commit (path-scoped): `feat(owner): show a role handoff's continue-here file in the inbox` with the eight files of this task.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --test owner_digest -- a_role_handoff_lists_its_continue_here_file keyed_handoffs_are_one_decision_each_with_upstreams_commands && rtk bypass cargo test --locked --lib -- a_role_slot_lists_its_continue_here_files_where_pause_work_writes_them a_continue_here_item_carries_no_label enter_on_a_continue_here_item_opens_that_file refused_keyed_handoffs_list_nothing keyed_handoffs_are_read_in_the_root_only && test "$(rtk bypass grep -c 'pub const CONTINUE_HERE_RESULT' src/state_reader/owner_items/mod.rs)" -eq 1 && test "$(rtk bypass grep -c 'item_open_file' src/ui/screens/inbox.rs)" -ge 1 && test "$(rtk bypass grep -c 'item_open_file' src/ui/screens/detail.rs)" -ge 1 && git diff --exit-code "$BASE" -- tests/fixtures/owner_golden tests/fixtures/owner/handoff-keyed && rtk bypass cargo clippy --all-targets --locked -- -D warnings</automated>
    Gate baselines: `pub const CONTINUE_HERE_RESULT` in src/state_reader/owner_items/mod.rs [HEAD=0 EXPECT==1]; `item_open_file` in src/ui/screens/inbox.rs [HEAD=0 EXPECT>=1]; `item_open_file` in src/ui/screens/detail.rs [HEAD=0 EXPECT>=1]; the golden and keyed fixtures are unchanged [HEAD diff empty EXPECT empty].
  </verify>
  <done>The `handoff-keyed` fixture's coordinator handoff lists its phase-04 continue-here file as item `#c1` (JSON and expanded TUI row), Enter on it opens that file, other kinds and locations list none, decide stays 4, goldens unchanged, clippy clean; one commit.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: Say in the row and on `v` why a session or claimed handoff has no command</name>
  <files>src/state_reader/session_handoffs.rs, src/state_reader/owner_items/mod.rs, src/inbox.rs, src/ui/screens/owner_actions.rs, tests/owner_digest.rs</files>
  <behavior>
    - session_handoffs.rs unit `no_command_reason_follows_the_kind`: `Latest { role_id }` gives None, `Session` gives `only the pausing session resumes it`, `Claimed` gives `claimed by another session`.
    - mod.rs unit `handoff_no_command_reason_reads_the_file_name`: a Handoff group with file `.planning/HANDOFF.s1.json` gives the session reason; `.planning/HANDOFF.claimed.reviewer.s2.json` the claimed reason; `.planning/HANDOFF.latest.coordinator.json`, `.planning/HANDOFF.json` and `.planning/workstreams/a/HANDOFF.json` give None; a Checkpoint group whose file is `.planning/HANDOFF.s1.json` gives None.
    - src/inbox.rs unit `a_session_or_claimed_handoff_row_says_why_it_has_no_command`: `detail` of a Handoff group (file_status `paused`) is `only the pausing session resumes it · paused` for `.planning/HANDOFF.s1.json` with no items; `claimed by another session · paused · 1 blocker` for `.planning/HANDOFF.claimed.reviewer.s2.json` with one `blocker` item; `paused · 1 human action pending` for `.planning/HANDOFF.latest.coordinator.json` with one `human_action` item and one `continue_here` item (unchanged wording, the continue-here item is not counted).
    - owner_actions.rs `run_plan_refusals` gains three cases on the test `group` helper with `kind = Kind::Handoff`, lane Decide and run None: file `.planning/HANDOFF.s1.json` gives `No command: only the pausing session resumes it`; `.planning/HANDOFF.claimed.reviewer.s2.json` gives `No command: claimed by another session`; `.planning/HANDOFF.json` still gives `No command for this row`.
    - tests/owner_digest.rs new `session_and_claimed_handoff_rows_say_why_they_have_no_command`: in `render_text` of the `handoff-keyed` entry, the line holding `Finish the import` contains `only the pausing session resumes it`, the line holding `Review the diff` contains `claimed by another session`, and the line holding `Coordinate the release` contains neither and still contains `/gsd-resume-work --role coordinator`; the JSON `command` of the session and claimed groups stays null.
  </behavior>
  <action>
1. src/state_reader/session_handoffs.rs (I-nhe-1..3): add `impl KeyedHandoff { pub(crate) fn no_command_reason(&self) -> Option<&'static str> }`: Latest gives None; Session gives `only the pausing session resumes it`; Claimed gives `claimed by another session`. Doc comment: gsd-core v1.24.0 resumes a session file only in the session that wrote it and never reads another session's claim (resume-project.md:79; session-store.cts:466-471), so no command started by this app reaches either (quick task 261201-nhe). Add the unit test.

2. src/state_reader/owner_items/mod.rs: add `pub(crate) fn handoff_no_command_reason(group: &OwnerGroup) -> Option<&'static str>`: None unless `group.kind == Kind::Handoff`; otherwise classify the basename of `group.file` (the text after the last `/`) with `session_handoffs::classify_keyed_handoff_name` and return its `no_command_reason()`. A legacy `HANDOFF.json` / `HANDOFF.md` classifies to None. Add the unit test.

3. src/inbox.rs `detail` Handoff branch (:391-410, I-nhe-3): after the unreadable early return, start `parts` with the reason when `handoff_no_command_reason(group)` gives one, then the existing status, human-action and blocker clauses in their current order and wording. Import the function with the existing `crate::state_reader::owner_items` use. Add the unit test in the file's test module. Change nothing else in src/inbox.rs.

4. src/ui/screens/owner_actions.rs `run_plan` (:72-73): when `group.run` is None and `handoff_no_command_reason(group)` gives a reason, return `No command: <reason>`; otherwise keep `No command for this row`. The Blocked and unreadable refusals still come first. Add the three `run_plan_refusals` cases.

5. tests/owner_digest.rs: add the integration test from the behavior list beside the keyed tests.

Commit (path-scoped): `feat(owner): say why a session or claimed handoff has no command` with the five files.
  </action>
  <verify>
    <automated>rtk bypass cargo test --locked --lib -- no_command_reason_follows_the_kind handoff_no_command_reason_reads_the_file_name a_session_or_claimed_handoff_row_says_why_it_has_no_command run_plan_refusals && rtk bypass cargo test --locked --test owner_digest -- session_and_claimed_handoff_rows_say_why_they_have_no_command keyed_handoffs_are_one_decision_each_with_upstreams_commands a_role_handoff_lists_its_continue_here_file && test "$(rtk bypass grep -c 'fn no_command_reason' src/state_reader/session_handoffs.rs)" -eq 1 && test "$(rtk bypass grep -c 'fn handoff_no_command_reason' src/state_reader/owner_items/mod.rs)" -eq 1 && test "$(rtk bypass grep -v '^ *//' src/inbox.rs | rtk bypass grep -c 'handoff_no_command_reason')" -ge 1 && git diff --exit-code "$BASE" -- tests/fixtures/owner_golden && rtk bypass cargo clippy --all-targets --locked -- -D warnings</automated>
    Gate baselines: `fn no_command_reason` in src/state_reader/session_handoffs.rs [HEAD=0 EXPECT==1]; `fn handoff_no_command_reason` in src/state_reader/owner_items/mod.rs [HEAD=0 EXPECT==1]; non-comment `handoff_no_command_reason` in src/inbox.rs [HEAD=0 EXPECT>=1]; owner goldens unchanged [HEAD diff empty EXPECT empty].
  </verify>
  <done>Session and claimed handoff rows lead with their reason in the TUI and the `inbox` text output, `v` prints `No command: <reason>`, role and legacy rows are unchanged, goldens unchanged, clippy clean; one commit.</done>
</task>

<task type="auto">
  <name>Task 3: Record the re-check in Next-sync item 11 and the user docs, then run the full gates</name>
  <files>docs/GSD-CORE-SYNC.md, docs/OWNER-INBOX.md, docs/SCRIPTING.md</files>
  <precondition>`~/.claude/gsd-core/VERSION` reads 1.24.0 (the full `cargo test --locked` runs the router conformance against the installed gsd-core).</precondition>
  <action>
1. docs/GSD-CORE-SYNC.md, Next-sync item 11 only: replace its closing paragraph, the one that begins `**What remains.** (a) A session or claimed handoff has no` and ends `**Owner:** the next sync, as a re-check only.` (around :2171-2175), with a paragraph that opens `**Done at quick task 261201-nhe**, against gsd-core v1.24.0` and states: (a) re-checked, no resume path reaches a session or claimed handoff from a session this app starts (cite U1-U4 by file and line as in the verified facts), so each row and `v` now give the reason (`only the pausing session resumes it`, `claimed by another session`); (b) done, the role's `.continue-here.latest.<role_id>.md` is listed first under its role handoff as item `#c<k>`, looked up where pause-work writes it, and Enter opens it. Then list I-nhe-1..8 in the same compact bullet style as the I-aox bullets above it (one or two lines each, INFERRED), and end with `**What remains.** A future sync re-checks whether `/gsd-resume-work` gains an argument that resumes another session's session or claimed handoff; until then the rows keep the reason. **Owner:** the next sync, as a re-check only.` Leave the I-aox bullets and every other item untouched.

2. docs/OWNER-INBOX.md `**v run.**` paragraph (:72-78): replace the sentence about session and claimed handoffs having no command with one that says such a row has no command and its row and `v` say why (`only the pausing session resumes it`: gsd-core 1.24.0 reads `HANDOFF.<session_id>.json` only in the session that wrote it; `claimed by another session`: it never reads another session's claim). Add one sentence that a role handoff (`HANDOFF.latest.<role_id>.json`) lists the role's `.continue-here.latest.<role_id>.md` file(s) first when expanded and Enter opens it.

3. docs/SCRIPTING.md `projects[].groups[].items[]` rows (:372-378): in the `id` row add `#c<k>` for the k-th continue-here file of a role handoff; in the `name` row add that a continue-here item's name is the file's path relative to the project root; in the `result` row add `continue_here` for that item. In the `command` row (:364) append that session and claimed handoff rows say why in the text output. Touch no other row (sibling 261201-nhd edits the bracket text rows).

4. Full gates from the repository root: `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked` (sum the raw `test result:` lines for the SUMMARY; note any flaky test by name and rerun it once).

Commit (path-scoped): `docs: record the owner-inbox handoff re-check, Next-sync item 11` with the three doc files.
  </action>
  <verify>
    <automated>test "$(rtk bypass grep -c 'Done at quick task 261201-nhe' docs/GSD-CORE-SYNC.md)" -ge 1 && test "$(rtk bypass grep -c 'I-nhe-' docs/GSD-CORE-SYNC.md)" -ge 8 && test "$(rtk bypass grep -c 'only the pausing session resumes it' docs/OWNER-INBOX.md)" -ge 1 && test "$(rtk bypass grep -c 'continue-here.latest' docs/OWNER-INBOX.md)" -ge 1 && test "$(rtk bypass grep -c '#c<k>' docs/SCRIPTING.md)" -ge 1 && test "$(rtk bypass grep -c 'continue_here' docs/SCRIPTING.md)" -ge 2 && cargo fmt --check && rtk bypass cargo clippy --all-targets --locked -- -D warnings && rtk bypass cargo test --locked && test -z "$(git status --porcelain -- src tests docs)"</automated>
    Gate baselines: `Done at quick task 261201-nhe` in docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT>=1]; `I-nhe-` in docs/GSD-CORE-SYNC.md [HEAD=0 EXPECT>=8]; `only the pausing session resumes it` in docs/OWNER-INBOX.md [HEAD=0 EXPECT>=1]; `continue-here.latest` in docs/OWNER-INBOX.md [HEAD=0 EXPECT>=1]; `#c<k>` in docs/SCRIPTING.md [HEAD=0 EXPECT>=1]; `continue_here` in docs/SCRIPTING.md [HEAD=1 EXPECT>=2].
  </verify>
  <done>Item 11's note says what was re-checked, what landed and the I-nhe decisions, with one re-check left for the next sync; OWNER-INBOX.md and SCRIPTING.md match the behavior; fmt, clippy and the full test suite are green; the tree is clean; one commit.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| project `.planning/` → gsdmm reader | directory and file names of a registered project are untrusted (a clone can plant them, including symlinks) |
| gsdmm item path → read-only viewer | the continue-here path from the scan is opened on Enter |
| gsdmm → terminal / JSON output | paths and handoff text are rendered in the TUI and the CLI |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-nhe-01 | Information disclosure / Tampering | continue-here lookup and Enter-open | high | mitigate | Scan: directories entered only when `DirEntry::file_type` / `symlink_metadata` says real directory, a companion listed only when `symlink_metadata` says regular file, nothing opened (Task 1 unit test with a symlinked file and a symlinked directory). Enter: the path goes through `read_owner_file` (canonical containment in `.planning/`, regular file, 1 MiB cap) as every other viewer read |
| T-nhe-02 | Denial of service | many phase or spike directories | medium | mitigate | Stat only, one `symlink_metadata` per candidate directory per role slot; role slots bounded by `KEYED_HANDOFF_ENTRY_CAP` (64); the directory list is built only when a `latest` record exists; no body reads |
| T-nhe-03 | Spoofing | path text with control or escape characters | medium | mitigate | Item names pass the existing escaping (`terminal_capped` in JSON, `shown` in the TUI, render_escape_guard); no new render path |
| T-nhe-04 | Elevation of privilege | launched commands | low | mitigate | No new launch path: session and claimed rows still carry no command; the reasons are authored constants, never file text; no run under another session's identity (I-nhe-1) |
| T-nhe-05 | Tampering | gsdmm writing GSD files | low | mitigate | Reads and stats only; no `.planning/` write path |
| T-nhe-SC | Tampering | npm/pip/cargo installs | high | accept | No package is added or installed; Cargo.toml and Cargo.lock are not touched |
</threat_model>

<verification>
- Task 1 (tracer): the `handoff-keyed` fixture through `read_owner_digest` → `build_document` shows the role handoff's continue-here item `#c1` first, decide 4; unit tests pin the pause-work locations, the refusals, the label guard and Enter's file choice; goldens and the keyed fixture unchanged.
- Task 2: the reason per kind, the file-name classification, the row phrase (unit and `render_text`), and the `v` refusal.
- Task 3: doc gates, then `cargo fmt --check`, `rtk bypass cargo clippy --all-targets --locked -- -D warnings`, `rtk bypass cargo test --locked` (includes owner_audit_conformance and the router conformance against the installed gsd-core 1.24.0), and a clean `git status` for src, tests and docs.
</verification>

<success_criteria>
- A session or claimed handoff row says why it has no command, in the row and on `v`, grounded in gsd-core v1.24.0's resume rules; no launch under another session's identity.
- A role handoff shows its `.continue-here.latest.<role_id>.md` file(s), found where pause-work writes them, and Enter opens it read-only.
- Nothing else in the inbox changes: counts, commands of role and legacy handoffs, goldens.
- docs/GSD-CORE-SYNC.md item 11, docs/OWNER-INBOX.md and docs/SCRIPTING.md match; all three gates green; three path-scoped commits.
</success_criteria>

<output>
Create `.planning/quick/261201-nhe-owner-inbox-gaps-docs-gsd-core-sync-md-next-sync-item-11-not/261201-nhe-SUMMARY.md` when done (record I-nhe-1..8 as INFERRED, the upstream facts relied on, deviations, flakes and gate results).
</output>
