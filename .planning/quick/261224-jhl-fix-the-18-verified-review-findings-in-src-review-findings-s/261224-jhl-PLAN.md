---
quick_id: 261224-jhl
mode: quick-batch
phase: quick-261224-jhl
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/driverctl/log.rs
  - src/driverctl/store.rs
  - src/driverctl/serve.rs
  - src/driverctl/mod.rs
  - src/launcher/outcome.rs
  - src/launcher/auth.rs
  - src/launcher/run.rs
  - src/launcher/config_dir.rs
  - src/launcher/process.rs
  - src/launcher/push.rs
  - src/envelope/policy.rs
  - src/envelope/ledger.rs
  - src/envelope/scan.rs
  - src/config.rs
  - src/driver_cli.rs
  - src/lib.rs
  - src/executor/mod.rs
  - src/executor/stream_json.rs
  - src/driver/rate_limit.rs
  - src/journal/mod.rs
  - src/journal/reader.rs
  - src/journal/redact.rs
  - src/state_reader/disk_status.rs
  - src/ui/screens/driver_launch.rs
  - src/ui/screens/mod.rs
  - tests/driverctl_serve.rs
  - tests/driverctl_store.rs
  - tests/envelope_pr_cap.rs
  - tests/launcher_caps.rs
  - tests/launcher_config_dir.rs
  - tests/fixtures/transcripts/README.md
  - docs/ARCHITECTURE.md
  - docs/DEVELOPMENT.md
  - docs/DRIVER-SANDBOX.md
  - docs/TESTING.md
  - .planning/todos/pending/2026-10-28-retire-test-only-executor-remnants.md
files_deleted:
  - src/executor/mod.rs
  - src/executor/stream_json.rs
autonomous: true
requirements: [F1, F2, F3, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18]   # item-local names, no ROADMAP linkage; F4 is fixed by 261223-oag

must_haves:
  truths:
    - "F1: a LOG.md append that fails leaves the log as it was, and the next event stands on its own line."
    - "F2, F14: how a run ended is decided once: a cap does not relabel a run the driver ended, the driver does not relabel a run a cap stopped, and stopping `driverctl serve` keeps a pause."
    - "F9: a user's `disableAllHooks` switches off his own hooks and never the dispatch gate."
    - "F10, F11: inside the sandbox the administrator's settings are merged as Claude Code merges them, and his CLAUDE.md and his MCP restriction apply."
    - "F6: an exported PGP secret key blocks a push and is redacted from logs."
    - "F8: a token that has expired is called expired."
    - "F3, F5, F7: no field, module or function is left that describes a control or a storage that does not exist."
  artifacts:
    - path: src/driverctl/log.rs
      provides: "An append that undoes its own torn write"
      contains: "set_len"
    - path: src/launcher/config_dir.rs
      provides: "One seeding path for driver and one-off runs, one merge of the host's policy"
      contains: "fn seed_common"
    - path: src/journal/redact.rs
      provides: "A private key rule that covers PGP blocks"
      contains: "PRIVATE KEY(?: BLOCK)?-----"
  key_links:
    - from: src/launcher/config_dir.rs
      to: docs/DRIVER-SANDBOX.md
      via: "the docs name exactly the files of the host's managed folder that reach the sandbox"
    - from: src/driverctl/serve.rs
      to: src/driverctl/store.rs
      via: "the shutdown calls end_launch for a run the driver paused"
    - from: src/envelope/scan.rs
      to: src/journal/redact.rs
      via: "the scan reads the Credential rules of the one pattern table"
---

<objective>
Fix the verified review findings on the run store, the launcher's config folder, the envelope and the journal helpers (review findings set 09): 18 findings, 12 Minor and 6 Nits. One of them is already fixed.

Purpose: a run's log and status stay true, the administrator's policy holds inside the sandbox, and the code no longer describes parts that were deleted.
Output: a safe log append, one rule for who ends a run, one seeding function, a wider key rule, and about 1,500 fewer lines.

| Name | Severity | Finding | Task |
|------|----------|---------|------|
| F1 | Minor | a failed LOG.md append can leave a partial line | 1 |
| F2 | Minor | a cap trip and the driver's own `end` overwrite each other's status | 1 |
| F3 | Minor | `EnvelopePolicy` has a namespace and a credential that nothing reads | 3 |
| F4 | Minor | the scan report prints file names raw | none, see `sibling_items` |
| F5 | Minor | the stream-json model has no production user | 3 |
| F6 | Minor | PGP private key blocks pass the redactor and the scan | 3 |
| F7 | Minor | code of the deleted run journal is still kept | 3 |
| F8 | Minor | an expired host token `expires in -437 min` | 1 |
| F9 | Minor | the user's `disableAllHooks` switches off the dispatch gate | 2 |
| F10 | Minor | host managed drop-ins replace each other instead of merging | 2 |
| F11 | Minor | the host's managed-mcp.json and CLAUDE.md are missing in the sandbox | 2 |
| F12 | Minor | `seed_oneoff` repeats most of `seed` | 2 |
| F13 | Nit | docs say Linux-only, and call the store future work | 1 |
| F14 | Nit | stopping `driverctl serve` overwrites a `paused` end | 1 |
| F15 | Nit | small helpers are written out twice in the store | 1 |
| F16 | Nit | the doc of `set_launcher_key` is wrong about the frontmatter | 1 |
| F17 | Nit | forty lines of comment history in front of a stat call | 3 |
| F18 | Nit | the tail's docs describe the deleted journal | 3 |
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@AGENTS.md
@src/driverctl/log.rs
@src/envelope/policy.rs
@src/journal/reader.rs

Read the rest by function, with grep and a line range. `src/driverctl/store.rs` has 2,300 lines, `src/launcher/config_dir.rs` 1,700 and its test file 1,200, `src/launcher/run.rs` 2,300, `src/ui/screens/mod.rs` 4,100. Do not read `src/executor/stream_json.rs`; it is deleted.

<sibling_items>
Two earlier batches (261223-oa* and 261224-09*) are merged before this plan runs. Line numbers have moved; find every place by its name.
- `261223-oag` fixes F4 in full: `ScanReport::render_as` passes every path through `printable`, tested by `a_rendered_path_carries_no_control_character`, and `envelope scan` in main.rs shows its root through `render_for_terminal`. Check both, change nothing, name F4 in the SUMMARY as covered. If one is missing, stop and report it.
- `261224-098` moves `write_atomic` out of config_dir.rs to `crate::atomic_file`. Use it from there.

This batch, partly at the same time. Keep every edit to the places named here, and do not reformat:
- `261224-jhi` rewrites the docs of `CredentialSource` and `DriverOptIn::credential` in config.rs, and in policy.rs the text about the removed concurrency field. The fields `namespace` and `credential` of `EnvelopePolicy`, their docs and assertions belong to this item. If one side has already written them, keep what is there and correct only what is still wrong.
- `261224-jhk` removes `QuotaReason` with its constant, its test and its paragraph in the header of rate_limit.rs. Here only the sentence that names stream_json.rs and the tests that use the parser change there. In store.rs it changes `regen` and `last_splice` for a failed splice, and it adds a test to tests/driverctl_store.rs; leave both functions alone, apart from what F1 changes in `append`. In the docs it changes the driver lines, here only the executor lines change.
- `261224-jhm` works in run.rs, sandbox.rs and egress/. Here one text and one test literal of run.rs change.
- `261224-jhj` changes other parts of driver_cli.rs and config.rs. `261224-jhf` and `261224-jhg` change other lines of docs/DEVELOPMENT.md and docs/TESTING.md, `261224-jhh` and `261224-jhi` other lines of docs/ARCHITECTURE.md.
</sibling_items>

<planner_findings>
Checked at 73942a76 by reading. All findings but F4 apply. Where the code adds something to the review's text:

1. F2: `fresh-exit` leaves the status at `running` with `ended_by_driver` set. A cap that trips then must still stop the run, so the test is "terminal or Paused", not the flag alone.
2. F2: the driver cannot fake the `launcher-cap:` prefix, because its own reasons are stored as `driver:<reason>`. `begin_launch` clears the reason, so a trip binds only the launch it stopped.
3. F1: a full-disk device gives a failure without a partial line, so the torn write needs a seam: the write itself is a parameter of a private function.
4. F9: both postures start the agent with `--setting-sources user`, so the project's own settings cannot bring the key back.
5. F10: the shape filters have to run on each host document before the merge. Otherwise a drop-in with a malformed `hooks` or `permissions` value would replace the good one of an earlier file, and the filter would then drop both. The existing wrong-shape tests stay as they are.
6. F10: the launcher's own `permissions` block holds only `deny`, a list. So a host scalar can simply be set; it displaces nothing.
7. F3: without the two fields `EnvelopePolicy::resolve` and `launcher::push::policy_for` no longer use the alias, so the parameter goes. `validate_namespace` stays: `check_destination` calls it. The docs of `DriverOptIn::branch_namespace` say that `resolve` validates the value, which is then false.
8. F5: transcripts 02 to 07 are read only by the tests of the deleted parser. They are redacted captures of the real wire, and a test keeps the README's list equal to the folder. They stay.
9. F8: the park reason in run.rs, `auth: host token expires within 5 minutes`, says the same wrong thing about an expired token. One test pins it.
10. F11: `/etc/claude-code` is replaced only in a sandboxed run. A degraded run reads the host's own folder, so nothing is copied there.
</planner_findings>

<decisions>
Inferred, all reversible. Repeat them in the SUMMARY.
- F11: from the copied managed-mcp.json the `env` and `headers` of every server are left out, because they can hold credentials and the driver could read them. The restriction on servers stays; a server that needs those values does not work inside. All other fields are copied as written. The docs say so.
- F11: a managed-mcp.json that is not a JSON object, or that cannot be read, refuses the launch before anything is written, as a managed settings file does.
- F10: an empty file, or one with only white space, counts as `{}`.
- F8: below 120 minutes the age is given in minutes, below 48 hours in hours, else in days. With 0 minutes the text is `has less than a minute left`, which is true on both sides of the expiry.
- F5: the module goes with its tests; the launcher reads the stream in outcome.rs and tests that itself.
- F7: the redaction tests of the deleted type move to `redact_value`, the tail tests to `tail_file`. The tests of the size cap, of the argv digest and of a missing file by path go with their functions.
- These are changes to the public API of a published crate; note them for the next minor release, no version bump here.
</decisions>

<executor_constraints>
- Run unattended, in your own worktree with its default target folder. First command: confirm it with `git rev-parse --show-toplevel` and `git branch --show-current`; the path must lie under `.claude/worktrees/`. Otherwise stop. Never commit in the main checkout or on master.
- This repository is public. Commits, code, comments, test names and the SUMMARY name no private projects, no home paths and no findings file. Call the source "review findings". US spelling.
- Check each finding against the code first and skip it with a reason if it no longer applies. Write the tests named here before the fix, see them fail where the plan says so, and put the failing assertions into the SUMMARY.
- Heavy commands run as `heavy cargo ...` with the 10-minute timeout or in the background. A timeout is not a pass, rerun that part. Run only the tests named here; the coordinator runs the full suite.
- An `rtk` hook filters cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` where you read output, and check that a filter ran more than 0 tests.
- Tests use temp folders only, never the user's real config, his registered projects or the real `/etc/claude-code`. Test keys and tokens are invented, in the way the neighboring tests write them.
- If the expectation of an existing test changes, check it against the finding and name it in the SUMMARY.
- Conventional, path-scoped commits (`git commit -- <paths>`), each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZnKwxwFfeEP6YygJNc
- Do not touch `.planning/STATE.md`, ROADMAP.md or BATCH.json. No push, tag, version bump or release. Never stash, reset or commit what is not yours. Never pkill or killall by pattern, never restart live services, never print a secret's value. Invoke no GSD command.
- A tool call refused with "Denied via ClaudeAR" is usually a prompt that timed out: wait two minutes and retry the same call, up to three times, then stop and report. Never look for a way around a refusal.
</executor_constraints>
</context>

<!-- planner-discipline-allow: RedactedLine -->
<!-- planner-discipline-allow: cap_payload -->
<!-- planner-discipline-allow: MAX_EVENT_PAYLOAD_BYTES -->
<!-- planner-discipline-allow: argv_digest -->
<!-- planner-discipline-allow: tail_lines -->
<!-- planner-discipline-allow: EnvelopePolicy::resolve -->
<!-- planner-discipline-allow: pub mod executor -->
<!-- planner-discipline-allow: stream_json -->

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: F1, F2, F14, F8, F13, F15, F16: a run's log and its end stay true</name>
  <files>src/driverctl/log.rs, src/driverctl/store.rs, src/driverctl/serve.rs, src/driverctl/mod.rs, src/launcher/outcome.rs, src/launcher/auth.rs, src/launcher/run.rs, tests/driverctl_store.rs, tests/driverctl_serve.rs, tests/launcher_caps.rs</files>
  <behavior>
    tests/driverctl_serve.rs, the tracer, through the real binary:
    - `a_paused_run_stays_paused_when_the_server_is_stopped`: a client logs `end --reason pause`, then the server gets SIGTERM. It exits 0, the reader derives `Paused` with the reason `driver:pause`, and LOG.md has a `launch-end` line with `status=paused`. Fails today with `stopped` and `serve:signal`.
    tests/driverctl_store.rs:
    - `a_cap_trip_keeps_an_end_the_driver_recorded`: after `end` with `all-done`, and in a second run with `pause`, `trip_cap` logs its line and leaves status, reason and `ended_by_driver` as they were. After `fresh-exit` it still sets `stopped` and the cap as reason. The first part fails today.
    - `an_end_after_a_cap_trip_is_logged_and_changes_nothing`: after `trip_cap` an `end` with `fresh-exit` and one with `all-done` are accepted and in the log, while status, reason and `ended_by_driver` stay. After the next `begin_launch` an `end` counts again. Fails today.
    log.rs, unix:
    - `a_failed_append_leaves_the_log_as_it_was`: the log has one event. The write given to the seam puts half a header into the file and fails. The error comes back, the file has its old bytes, and after a normal append `parse_log` finds exactly two events. Fails with the seam alone.
    auth.rs:
    - `an_expired_host_token_is_called_expired`, a table over `AuthError::Expiring`: 4 gives `expires in 4 min`, 0 `has less than a minute left`, -1 `expired 1 min ago`, -437 `expired 7 h ago`, -4320 `expired 3 d ago`. Every text keeps the advice after it. Fails today.
  </behavior>
  <action>
F14: in the shutdown of `serve`, when the state is `ended_by_driver` and `Paused`, call `end_launch(None)`, else `set_terminal` as today. `set_terminal` does not change, because the launcher's user stop must still override a pause; a comment says so. Fact 8 of the module header names the paused case.

F2, in store.rs: a constant for the `launcher-cap:` prefix, used by `trip_cap` and by a small predicate on the state. `trip_cap` always logs its line; it leaves status, reason and flag alone when `ended_by_driver` is set and the status is terminal or `Paused`. In `handle_log`, when the state before the event carries the prefix, an `end` event is logged and committed, but status, reason and `ended_by_driver` keep their values. Both doc comments say who wins and why. Correct point 2 of the list in outcome.rs: the trip recorded `stopped`, unless the driver had ended the run before.

F1, in log.rs: `append` opens the file as today and calls a private function that takes the open file, the bytes and the write itself. It reads the length from the handle first. When the write fails it cuts the file back to that length with `set_len` and returns the write's error; if the cut fails too, the error text names both. The doc comment gives the reason: a torn header can still parse as an event, so it must not stay, and `RunStore` is the only writer. The claim that a reader never sees a torn event holds only once the call has returned; say it that way.

F8: `Display` of `AuthError::Expiring` as in the decisions, with `unsigned_abs` for the age. In run.rs the park reason becomes `auth: host token has expired or expires within 5 minutes; refresh the host login`, and the test in tests/launcher_caps.rs follows.

F15: `frontmatter_for` reads `sandbox_missing` through `extra_string_list`. One private function `clean_reason(&str) -> String` serves `set_terminal` and `park_after_push`. The rounding of the minutes stays where it is.

F16: the last sentence in the doc of `set_launcher_key`: a key the frontmatter shows, such as `planted` or `inference_requests`, appears there at the next regeneration, because this write follows the heartbeat schedule.

F13: the header of serve.rs names Linux and macOS. In point 1 of the header of driverctl/mod.rs the store is named as what it is, `RunStore` in [`store`], instead of as future work.

Commits: `fix(driverctl)` for F14 with F2, `fix(driverctl)` for F1, `fix(launcher)` for F8, `refactor(driverctl)` for F15 with F13 and F16.
  </action>
  <verify>
    <automated>heavy cargo test --test driverctl_serve --test driverctl_store</automated>
    <automated>heavy cargo test --lib -- driverctl:: launcher::outcome launcher::auth</automated>
    <automated>heavy cargo test --test launcher_caps --test launcher_auth</automated>
    <automated>grep -c 'does not depend on' src/driverctl/store.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c '"unspecified"' src/driverctl/store.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'extra_string_list(state' src/driverctl/store.rs # [HEAD=4 EXPECT==5 @73942a76]</automated>
    <automated>grep -c 'Linux-only' src/driverctl/serve.rs # [HEAD=2 EXPECT==1 @73942a76], the one left is about a test</automated>
    <automated>grep -c 'arrives in a later plan' src/driverctl/mod.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first. The first recorded end of a run stands, whoever recorded it, and a failed append leaves no trace in the log.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: F12, F9, F10, F11: one way to seed a run, with the whole policy of the host</name>
  <files>src/launcher/config_dir.rs, tests/launcher_config_dir.rs, docs/DRIVER-SANDBOX.md</files>
  <behavior>
    tests/launcher_config_dir.rs:
    - `disabled_user_hooks_stay_off_and_the_gate_stays_on`: host settings with `disableAllHooks` true and a GSD hook that would be kept. With the gate the result has no such key and exactly the hooks of an empty host file; without the gate no key and no hook. With `false` the key is gone too and the user's hook stays, in both postures. Fails today.
    - `host_drop_ins_merge_as_claude_code_merges_them`, over `managed_settings` with a main document and a drop-in. `env` {A} and {B} give both; `deniedMcpServers` [x] and [x, y] give [x, y]; a nested object keeps the keys of both; `permissions.defaultMode` and `model` take the later value; a list in `fallbackModel` and an object in `modelPicker` are replaced whole; so is a same-named entry of `extraKnownMarketplaces` and of `managedMcpServers`, while entries with other names stay. A drop-in whose `hooks` is a string and whose `permissions` is a number removes nothing. Fails today.
    - `read_host_managed_reads_the_file_then_the_dropins_in_name_order`, extended: a hidden `.90-x.json` that is no JSON is skipped, and an empty file gives `{}`. Fails today.
    - `the_hosts_managed_instructions_and_mcp_file_reach_the_sandbox`, for `seed` and for `seed_oneoff`: with `managed` set the per-run managed folder has the host's CLAUDE.md byte for byte and managed-mcp.json with its servers, but without their `env` and `headers`, both 0600. The value of a test token given there is in no file of the config folder. Another file of the host folder is not copied. After the host has removed both and a second seed, both are gone. Without `managed` there is no managed folder. Fails today.
    - `an_unparseable_host_managed_file_refuses`, extended: a managed-mcp.json that is an array, broken or empty refuses with its path in the message, and nothing is written. Fails today.
  </behavior>
  <action>
F12 first, as a refactoring under the existing tests:
- `seed_common` creates the private config and `bin` folders, links the host entries, writes the managed files if there are any, then settings.json and the onboarding file if it is absent. It takes the config folder, the host's Claude folder, the managed part as an option, and the finished settings. `seed` and `seed_oneoff` read the host policy, build gate, managed document and settings, call it, and write their own shims.
- `add_deny_list(&mut Map<String, Value>)` holds the block for `permissions.deny` of a run without a managed tier. `settings_transform_in` and `seed_oneoff` call it.
- `expand_home(command, home) -> String` replaces the two copies of the `$HOME` expansion in `home_paths_named` and `hook_is_kept_in`.

F9, in `settings_transform_in`: remove `disableAllHooks` from the user's settings. When it was `true`, drop his `hooks` as well, before the gate's entries are inserted. Do not add the key to `DROPPED_SETTINGS_KEYS`: that would switch on again what the user turned off. A comment says so. The doc of `settings_transform` gets a point, and the comment at `LOCK_KEYS` says that it speaks of the administrator's value only.

F10, in `managed_settings_with`: reduce `hooks` and `permissions` of each host document to their well-formed part, or leave the key out when it is no object. Then merge the documents into one with a function `merge_host_policy(into: &mut Map, from: Map)`: objects key by key, lists joined without exact duplicates, anything else replaced by the later value. `fallbackModel` and `modelPicker`, and each named entry of `extraKnownMarketplaces` and `managedMcpServers`, are replaced whole. Apply the merged document over the launcher's block: locks skipped, hook events and permission lists appended after the launcher's entries, every other value set. Rewrite the merge rule in the doc comment. In `read_host_managed` skip names that start with a dot, and read an empty file as `{}`.

F11: beside `read_host_managed`, one function reads `CLAUDE.md` and `managed-mcp.json` of the host's managed folder by name. An absent file is none; another read error, or an MCP file that is no JSON object, is an error that names the path, in the words of the existing refusal. An empty MCP file is an error too. Both entry points call it for a managed run before anything is created. `seed_common` writes each file into the managed folder with mode 0600 through `write_atomic` on every launch, and removes an older copy when the host has none. The `env` and `headers` of every entry in `mcpServers` are left out.

Correct the module header where it says the host's policy is merged in and never hidden. In docs/DRIVER-SANDBOX.md, in the point on the gate policy: the managed settings are merged as Claude Code merges them, CLAUDE.md and managed-mcp.json are copied, the latter without `env` and `headers`, so a server that needs them does not work inside, and any other file in the host's folder does not reach the sandbox. One more sentence: when your own settings set `disableAllHooks`, your hooks stay off in a run and the gate stays on.

Commits: `refactor(launcher)` for F12, then `fix(launcher)` for F9, for F10 and for F11.
  </action>
  <verify>
    <automated>heavy cargo test --test launcher_config_dir</automated>
    <automated>heavy cargo test --lib -- launcher::config_dir launcher::sandbox oneoff::runtime</automated>
    <automated>grep -c 'for name in LINK_FROM_HOST' src/launcher/config_dir.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'append_unique(permissions, "deny"' src/launcher/config_dir.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'replace("${HOME}"' src/launcher/config_dir.rs # [HEAD=2 EXPECT==1 @73942a76]</automated>
    <automated>grep -c 'or_insert(other)' src/launcher/config_dir.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'managed-mcp.json' docs/DRIVER-SANDBOX.md # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>The tests were seen failing first, except for the refactoring. Driver and one-off runs are seeded by the same code, the gate cannot be switched off from the user's settings, and what the administrator forbids stays forbidden inside.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 3: F6, F3, F5, F7, F17, F18: a wider key rule, and no code for parts that are gone</name>
  <files>src/journal/redact.rs, src/envelope/scan.rs, src/envelope/policy.rs, src/envelope/ledger.rs, tests/envelope_pr_cap.rs, src/launcher/push.rs, src/launcher/run.rs, src/driver_cli.rs, src/ui/screens/driver_launch.rs, src/config.rs, src/lib.rs, src/executor/mod.rs, src/executor/stream_json.rs, src/driver/rate_limit.rs, src/state_reader/disk_status.rs, src/journal/mod.rs, src/journal/reader.rs, src/launcher/process.rs, src/ui/screens/mod.rs, docs/ARCHITECTURE.md, docs/DEVELOPMENT.md, docs/TESTING.md, tests/fixtures/transcripts/README.md, .planning/todos/pending/2026-10-28-retire-test-only-executor-remnants.md</files>
  <behavior>
    redact.rs and scan.rs, on invented key text:
    - a row `pgp private key block` in `CORPUS`: the whole armored block becomes `[REDACTED:private-key]`. Fails today.
    - scan.rs `an_exported_pgp_secret_key_blocks`: a file with a note and such a block is a finding of the rule `pem` at the line of its BEGIN. A file that only quotes the BEGIN line stays clean. The first half fails today.
    Moved tests, same assertions on `redact_value` and `serde_json::to_string`:
    - a payload with newlines still serializes to one line, and a key in a payload is gone before it is serialized.
  </behavior>
  <action>
F6: in the `pem` row of `PARTS` the BEGIN and the END part accept `PRIVATE KEY(?: BLOCK)?-----`. The body still has to end in an END line, so that a file which only quotes a BEGIN line is not blocked.

F3: remove `namespace` and `credential` from `EnvelopePolicy`, with their docs, the import and the assertions. `resolve` takes only the opt-in and sets the two caps; its doc keeps the rule that defaults are decided in this one place. `policy_for` takes only the optional opt-in; adapt its three callers and the literal in the tests of run.rs. The two tests of a configured namespace go, because nothing resolves one any more; the tests of `validate_namespace` and `classify_push_ref` stay. The docs of `default_namespace` and `validate_namespace` speak of the namespace every push uses, not of a configured one. In config.rs the doc of `DriverOptIn::branch_namespace` says: legacy, kept so that an old config loads and round-trips, read by nothing. Leave the docs of `credential` to the sibling item.

F5: delete `src/executor` and its line in lib.rs. In rate_limit.rs the helper `events` parses each line of a transcript as a `serde_json::Value` and keeps those whose `type` is `rate_limit_event`. The test over every line of transcript 09 asks for a JSON object with a string `type`, and its name says that. The header sentence that cites the module keeps its reason, the three new window values, without the citation; so does the one in disk_status.rs. Correct docs/ARCHITECTURE.md and docs/DEVELOPMENT.md (no executor folder; the journal line stays), the `transcripts/` row in docs/TESTING.md and the opening paragraph of the transcripts README: 01, 08 and 09 drive the tests of rate_limit.rs, the others are kept as a record of the wire. In the todo mark the stream_json part as done, in the way its first done item is marked; its other two parts stay open.

F7: delete `RedactedLine`, `cap_payload`, `MAX_EVENT_PAYLOAD_BYTES`, `argv_digest` and `tail_lines`, with the tests named in the decisions. The tail tests open the file and call `tail_file` through one small test helper. Correct what still speaks of them:
- the headers of journal/mod.rs and redact.rs. The live output of a run goes through `redact` and `redact_value` in `launcher::process`; no type holds that seam.
- the doc of `MAX_TAIL_BYTES`, and the doc of `sha256_digest`, which keeps the reason why an old `fnv1a64:` value can never compare equal.
- the comments in process.rs, in `sanitize_render_line` of ui/screens/mod.rs, and at the pre-Phase-21 fixture in config.rs, which names an older version instead of the function.

F18, in reader.rs together with F7: the header section on rotation says that `tail_file` detects truncation only, and that the caller owns the detection of a replaced file, as `read_log_delta` does with `(dev, ino)`. `restarted` means: start the ring over. The text about journal invariants and diagnostics goes, and `tail_file` gets the description of the edge cases that `tail_lines` had. The torn-line example names `tail_file`.

F17, in `record_and_check_in` of ledger.rs: shorten the comment before the stat to its reasons. The size check comes before the read, because a partial read would count too few. The kind check is in the same stat, because a FIFO has length 0 and would block the read. The stat follows links on purpose, so that a ledger that links to a regular file stays countable; the two tests that pin this are `a_symlinked_to_regular_ledger_is_permitted_and_counted` here and `the_link_non_following_stat_variant_is_absent_from_ledger_rs_production_half` in tests/envelope_pr_cap.rs. The checks sit inside the `Ok` arm, because a fresh folder has no ledger yet. Write neither the name of the stat call that does not follow links nor the opening of the test module into the comment: the second test fails on both.

Commits: `fix(redact)` for F6, `refactor(envelope)` for F3, `refactor` for F5, `refactor(journal)` for F7 with F18, `docs(envelope)` for F17.
  </action>
  <verify>
    <automated>heavy cargo test --lib -- journal:: envelope:: driver::rate_limit launcher::push launcher::process launcher::run config:: ui::screens::driver_launch ui::screens::driver_run state_reader::disk_status</automated>
    <automated>heavy cargo test --test envelope_pr_cap --test spawn_seam_guard --test async_blocking_guard</automated>
    <automated>git ls-files src/executor | wc -l # [HEAD=2 EXPECT==0 @73942a76], after the commit</automated>
    <automated>grep -c 'pub mod executor' src/lib.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -rlwE 'RedactedLine|argv_digest|cap_payload|MAX_EVENT_PAYLOAD_BYTES|tail_lines' src | wc -l # [HEAD=6 EXPECT==0 @73942a76]</automated>
    <automated>rtk bypass grep -rlE 'executor::stream_json|executor/stream_json' src docs | wc -l # [HEAD=3 EXPECT==0 @73942a76]</automated>
    <automated>grep -cE 'pub (namespace|credential)' src/envelope/policy.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'EnvelopePolicy::resolve' src/config.rs # [HEAD=2 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'CORRECTED REASON' src/envelope/ledger.rs # [HEAD=1 EXPECT==0 @73942a76]</automated>
    <automated>grep -c 'PRIVATE KEY(?: BLOCK)?' src/journal/redact.rs # [HEAD=0 EXPECT>=1 @73942a76]</automated>
  </verify>
  <done>The PGP tests were seen failing first. An exported secret key stops a push. The deleted code is gone with its tests, no comment or doc points to it, and no config type promises a namespace or a credential the push does not use.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| driver to run store | the driver's `end` and the launcher's cap both write the run's status |
| user and administrator settings to sandbox | they decide which hooks, tools and MCP servers a run has |
| host's managed folder to sandbox | its files may hold credentials |
| project files to remote | a push must not send a key |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-jhl-01 | T | an `end` after a cap trip | medium | mitigate | a launch stopped by a cap keeps that status; only the launcher writes the prefix (Task 1) |
| T-jhl-02 | T | a torn header in LOG.md | medium | mitigate | the file is cut back to its length before the write (Task 1) |
| T-jhl-03 | E | user settings that switch off the gate | high | mitigate | the key is removed and the user's hooks with it, tested in both postures (Task 2) |
| T-jhl-04 | E | an administrator's MCP restriction missing inside | high | mitigate | managed-mcp.json is copied on every launch; an unusable one refuses the launch (Task 2) |
| T-jhl-05 | I | credentials in the copied managed-mcp.json | high | mitigate | `env` and `headers` are left out, and a test looks for the value in the config folder (Task 2) |
| T-jhl-06 | I | a credential in another field of managed-mcp.json, such as an argument | medium | accept | the fields are copied as written, and the docs say which are left out |
| T-jhl-07 | T | a malformed drop-in that hides an earlier policy | medium | mitigate | each document is reduced to its well-formed part before the merge (Task 2) |
| T-jhl-08 | I | a PGP secret key in a push or a log | high | mitigate | the one rule table covers both, with a scan test and a corpus row (Task 3) |
| T-jhl-09 | S | docs of a credential that isolates nothing | medium | mitigate | the fields are removed; the docs of the config key belong to 261224-jhi (Task 3) |
| T-jhl-SC | T | crate installs | high | mitigate | no dependency is added or updated |
</threat_model>

<verification>
Once, after the three tasks:

1. `heavy cargo clippy --locked --all-targets -- -D warnings`
2. If the target is installed: `heavy cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`. A release has failed on a Windows-only dead-code warning before, and Task 3 removes code that is built there.
3. `cargo fmt --check`, and a `git status` with nothing but the SUMMARY.
4. `git diff --stat` against the base names only files of `files_modified`, or the SUMMARY says why another one was needed. The only deleted files are the two of `src/executor`.
</verification>

<success_criteria>
- F1 to F3 and F5 to F18 are fixed at their cause, or named in the SUMMARY with the reason for a deviation. F4 is credited to item 261223-oag, the docs of the `credential` key in config.rs to item 261224-jhi.
- A run without a cap trip, without a pause and without a host policy ends, logs and is seeded as before.
- The existing tests on wrong-shape host values pass unchanged.
</success_criteria>

<output>
Create `261224-jhl-SUMMARY.md`, with `status: complete` in its frontmatter, in this item's folder inside your worktree. Do not commit it. One line per finding with its commit, the failing assertions seen first, the inferred decisions, and the public API changes for the next minor release: the `executor` module, `EnvelopePolicy` without two fields, `EnvelopePolicy::resolve` and `launcher::push::policy_for` without the alias, and the removed journal helpers.
</output>
