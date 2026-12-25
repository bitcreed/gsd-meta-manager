---
quick_id: 261224-jhl
phase: quick-261224-jhl
plan: 01
status: complete
subsystem: driverctl, launcher, envelope, journal
tags: [run-store, managed-settings, mcp, redaction, cleanup]
requires: []
provides:
  - "log::append undoes a torn write"
  - "the first recorded end of a run stands (cap trip, driver end, serve shutdown)"
  - "seed_common: one seeding path for driver and one-off runs"
  - "merge_host_policy: host managed settings merged as Claude Code merges them"
  - "the host's managed CLAUDE.md and managed-mcp.json inside the sandbox"
  - "the pem rule covers armored PGP private key blocks"
affects: [src/driverctl, src/launcher, src/envelope, src/journal, src/driver/rate_limit.rs]
key-files:
  created: []
  deleted:
    - src/executor/mod.rs
    - src/executor/stream_json.rs
  modified:
    - src/driverctl/log.rs
    - src/driverctl/store.rs
    - src/driverctl/serve.rs
    - src/launcher/auth.rs
    - src/launcher/config_dir.rs
    - src/envelope/policy.rs
    - src/journal/mod.rs
    - src/journal/reader.rs
    - src/journal/redact.rs
    - docs/DRIVER-SANDBOX.md
actuals:
  tokens: 47000
  tasks: 3
  commits: 13
plan_head_before: 2c5994a4b029ae787a5239d42cc00b078093ba3f
plan_head_after: 0610f52f89d549a56576a2b11dd369ce347d1223
completed: 2026-12-24
---

# Quick 261224-jhl: Review findings set 09 Summary

**A run's log and end stay true, the administrator's policy holds inside the sandbox, a PGP secret key stops a push, and about 1,300 lines for deleted parts are gone.**

## Findings

| Name | Result | Commit |
|------|--------|--------|
| F1 | fixed: `append` cuts the file back to its earlier length when the write fails | e936a386 |
| F2 | fixed: the first recorded end stands; `fresh-exit` still lets a cap stop the run | e5f0c274 |
| F3 | fixed: `namespace` and `credential` are gone from `EnvelopePolicy`; the config keys stay | 8378b09d |
| F4 | already fixed by 261223-oag; checked `printable` in scan.rs with its test and the root in main.rs, nothing changed | none |
| F5 | fixed: `src/executor` is removed | 45454b17 |
| F6 | fixed: the `pem` rule accepts `PRIVATE KEY BLOCK` | 42bc166e |
| F7 | fixed: five helpers and their tests are removed | a0874072 |
| F8 | fixed: an expired token is called expired, in the refusal and in the park reason | c1c00f92 |
| F9 | fixed: the user's `disableAllHooks` takes his own hooks along and never reaches a run | cb0892e0 |
| F10 | fixed: the host documents are merged into one first | 22a4967d |
| F11 | fixed: `CLAUDE.md` and `managed-mcp.json` are copied on every launch | fd5101df |
| F12 | fixed: `seed_common`, `add_deny_list`, `expand_home` | 2ec9e9d5 |
| F13, F15, F16 | fixed | c6d6b77f |
| F14 | fixed in the shutdown of `serve`; `set_terminal` is unchanged | e5f0c274 |
| F17 | fixed | 0610f52f |
| F18 | fixed together with F7 | a0874072 |

The docs of the `credential` key and of `CredentialSource` in config.rs still say that a push fails closed. They belong to 261224-jhi and were left alone.

## Failing assertions seen first

- `a_paused_run_stays_paused_when_the_server_is_stopped`: `AsWritten(Stopped)` instead of `AsWritten(Paused)`.
- `a_cap_trip_keeps_an_end_the_driver_recorded`: `stopped`, `launcher-cap:wall_clock_min` instead of `done`, `driver:all-done`.
- `an_end_after_a_cap_trip_is_logged_and_changes_nothing`: `running`, `driver:fresh-exit` instead of `stopped`, `launcher-cap:gap_rounds`.
- `a_failed_append_leaves_the_log_as_it_was`: the log ended in `- 2026-10-18T02:07:07Z | I`.
- `an_expired_host_token_is_called_expired`: `expires in 0 min` instead of `has less than a minute left`.
- `disabled_user_hooks_stay_off_and_the_gate_stays_on`: the result still had `"disableAllHooks":true`.
- `host_drop_ins_merge_as_claude_code_merges_them`: `env` was `{"B"}` instead of `{"A", "B"}`.
- `read_host_managed_reads_the_file_then_the_dropins_in_name_order`: refused because of the hidden file.
- `the_hosts_managed_instructions_and_mcp_file_reach_the_sandbox`: no `CLAUDE.md` in the managed folder.
- `an_unparseable_host_managed_file_refuses`: a broken managed-mcp.json was accepted.
- `an_exported_pgp_secret_key_blocks`: no finding. The corpus row `pgp private key block` came back unredacted.

## Decisions (inferred, all reversible)

- F11: the copy of managed-mcp.json leaves out the `env` and `headers` of every server. A server that needs them does not work inside. Other fields are copied as written, also a credential in `args` or a URL; the docs say so.
- F11: an `mcpServers` that is no object is emptied, so it cannot carry such a value in.
- F11: a managed-mcp.json that is no JSON object, or cannot be read, refuses the launch before anything is written.
- F10: an empty file, or one with only white space, counts as `{}`.
- F8: minutes below 120, hours below 48, else days; `has less than a minute left` at 0.
- F5: the transcripts stay as a record of the wire; 01, 08 and 09 are still read by tests.
- F7: the redaction tests drive `redact_value`, the tail tests `tail_file`. The tests of the size cap, of the argv digest and of a missing file by path went with their functions.

## Deviations from the plan

1. **[Rule 2] A drop-in folder that cannot be listed refuses the launch.** `read_host_managed` took such a folder for an absent policy. Tested with a link that points to itself. Commit 22a4967d.
2. **Files outside `files_modified`:** `src/ui/screens/driver_confirm.rs` and `docs/CONFIGURATION.md` said that a configured `branch_namespace` is validated, which F3 made false.
3. **tests/envelope_pr_cap.rs** no longer prints two paragraphs about the comment F17 removed. Its assertions are unchanged.

One existing expectation changed: the park reason in `a_host_token_about_to_expire_is_not_relaunched_with` (F8).

## Tests

Green on the final state of the files they cover:

- Integration: driverctl_serve 17, driverctl_store 64, launcher_config_dir 33, launcher_push 19, envelope_pr_cap 7, spawn_seam_guard 12, async_blocking_guard 8, launcher_caps 20, launcher_auth 16. Unit tests of the binary: 16.
- The whole library suite ran once after F11: 4,615 passed, 3 ignored. After that only the filters for the changed modules ran.
- `cargo fmt --check` is clean.
- Not run here: clippy (host and Windows target) and the full suite. The coordinator runs them.

## Public API changes for the next minor release

- The `executor` module is gone.
- `EnvelopePolicy` has no `namespace` and no `credential`.
- `EnvelopePolicy::resolve` and `launcher::push::policy_for` no longer take the alias.
- `journal::argv_digest`, `journal::MAX_EVENT_PAYLOAD_BYTES`, `journal::reader::tail_lines` and `journal::redact::RedactedLine` are gone.

## Self-Check: PASSED
