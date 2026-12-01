---
phase: "40"
slug: "custom-and-bracket-phase-identity"
status: verified
# threats_open = count of OPEN threats at or above workflow.security_block_on severity (the blocking gate)
threats_open: 0
asvs_level: 1
created: "2026-12-01"
---

# Phase 40 — Security

> Per-phase security contract: threat register, accepted risks, and audit trail.

Register source: the `<threat_model>` blocks of 40-01 through 40-07 PLAN.md (authored at plan time).
SUMMARY threat flags: none beyond the plan registers (every SUMMARY reports "None" and restates its
mitigations). ASVS L1, block_on `high`; verification depth is grep-level evidence plus a run of the
named tests (all green on 2026-12-01).

---

## Trust Boundaries

| Boundary | Description | Data Crossing |
|----------|-------------|---------------|
| project `.planning/` files → gsdmm readers | ROADMAP headings, STATE `milestone:` and prose, config.json, `.phase-id` markers, directory names, HANDOFF.json, dependency lists, UAT files, `milestone.lock` | project-authored text (untrusted) |
| worktree checkouts, commit subjects, agent transcripts → attribution | commit scopes, plan ids and dispatch descriptions name phases | project-authored text (untrusted) |
| gsdmm → launched GSD command / gsd-tools acknowledge | a phase id read from a project ends up in an argv element | phase token |
| gsdmm → JSON consumers (`--json`, `next`) | phase ids, display ids and commands reach scripts and agents | phase ids, command strings |
| project text → terminal cells | phase ids, display ids and names drawn in the TUI | display strings |
| TUI hint / suggestion → a command the user may run | a phase token becomes part of a suggested command line | phase token |
| test code → gsd-core oracle | conformance tests run the installed `gsd-tools` in temp trees | temp-dir fixtures |

---

## Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation | Status |
|-----------|----------|-----------|----------|-------------|------------|--------|
| T-40-01 | Denial of service | `phase_identity::read_marker` (FIFO, symlink, huge `.phase-id`) | medium | mitigate | `src/state_reader/phase_identity.rs:256-265`: `symlink_metadata` must be a regular file ≤ `MARKER_CAP` (1024, `:50`), then `disk_status::read_text_file`; marker tests (symlink, FIFO, directory, 1024/1025 bytes) | closed |
| T-40-02 | Tampering | marker id used to address a path (`../x`, `a/b`, NUL) | medium | mitigate | `is_clean_id` (`phase_identity.rs:234-241`) refuses `..`, `/`, `\`, control chars (NUL included); markers are keyed by listed directory name, never joined into a path | closed |
| T-40-03 | Tampering | custom id with terminal control or invisible characters | medium | mitigate | `is_clean_id` refuses `is_control` and `carries_invisible_formatting`; applied in `read_marker`, the custom heading pass (`roadmap_md.rs:192`), the resolver (`phase_identity.rs:898,947`) and the archive (`archive.rs:737`) [inferred guard, D-plan] | closed |
| T-40-04 | Elevation of privilege | custom id with shell/argv metacharacters reaching a launched command | high | mitigate | `IdentityContext::command_spelling` (`phase_identity.rs:1030-1055`) returns `None` unless every char is `is_identity_char` and no leading `-`; router parks (`driver/router.rs:1045`, test `a_custom_id_that_is_not_command_safe_is_parked_and_never_launched`); test `command_spelling_is_the_declared_id_or_nothing` | closed |
| T-40-05 | Denial of service | hostile ROADMAP against the custom regexes | low | mitigate | `regex = "1"` (linear time, `Cargo.toml:51`); line-anchored heading patterns; bounded `{0,200}` tag | closed |
| T-40-06 | Elevation of privilege | display form `[GSD.02] 05` reaching a command or `next --target-phase` | high | mitigate | `display_for` / `display_id` (`phase_identity.rs:529,725`) are the only producers and are documented display-only; `command_spelling` spells bracket ids as bare token or qualified key only; `is_phase_argument` rejects `[GSD.02] 05` (`owner_items/rules.rs:2884`); test `the_bracket_display_form_is_refused_as_a_target` (`tests/next_cli.rs`) | closed |
| T-40-07 | Denial of service | de-padding of hostile digit runs | medium | mitigate | `bracket_key` (`phase_identity.rs:453-466`) de-pads as text, no integer parse; 30-digit milestone and 20-digit phase tests | closed |
| T-40-08 | Spoofing | hostile STATE `milestone:` steering bare tokens | low | accept | see AR-40-01 | closed |
| T-40-09 | Elevation of privilege | owner `RunCommand`, settle/move prompts, acknowledge `--phase` with a hostile id | high | mitigate | `is_phase_argument` (`owner_items/rules.rs:138`, identity alphabet, not flag-shaped, not only dots) re-validates every argv token; tests `run_plan_revalidates_every_phase_argument_with_is_phase_argument`, `ack_spells_the_phase_the_way_gsd_core_matches_a_directory` (`owner_actions.rs`), `custom_phases_settle_and_move_with_their_declared_ids` (`owner_settle.rs`) | closed |
| T-40-10 | Tampering | symlinked phase dirs admitted by the bracket pass-all | medium | mitigate | `subdirectories` (`owner_items/scan.rs:387-398`) keeps `DirEntry::file_type().is_dir()` (no symlink follow); `sorted_subdirs` (`phase_identity.rs:268`) likewise; symlinked-dir test | closed |
| T-40-11 | Denial of service | archive `.phase-id` reads and per-scan identity loads | medium | mitigate | archive (`archive.rs:718`) and worktree detector (`agents/worktree_phases.rs:112`) use `read_marker`; `IdentityContext::load` once per scan (40-05-SUMMARY) | closed |
| T-40-12 | Tampering | misattribution of a dispatch/commit, gap-round cap bypass by spelling | medium | mitigate | `plan_scope` (`phase_identity.rs:1270`) abstains on ambiguous owners; bracket gap-round key is the bare token and `mentions_phase` over-matches (fail-closed) | closed |
| T-40-13 | Tampering | phase ids in JSON driving a consumer's shell command | medium | mitigate | ids are reader-validated; `command` is `null` outside the command-safe alphabet (test `a_custom_id_outside_the_command_alphabet_parks_and_names_the_id`, `tests/next_cli.rs`); existing `text()` sanitizer | closed |
| T-40-14 | Repudiation | a script treating `display_id` as an identity | low | mitigate | docs mark `display_id` display-only; `next --target-phase` refuses it (test `the_bracket_display_form_is_refused_as_a_target`) | closed |
| T-40-15 | Tampering | display and custom ids drawn in labels, rows, status messages | medium | mitigate | display strings come from `IdentityContext::display_id` over canonical keys or from `is_clean_id`-filtered ids, all through `shown()`; bracket and custom row tests (40-07-SUMMARY) | closed |
| T-40-16 | Elevation of privilege | queue suggestions and detail hints carrying an unsafe id | high | mitigate | suggestions use only `command_spelling` output; `hint_token` (`ui/screens/detail.rs:105`) marks unsafe ids with `NOT_COMMAND_SAFE` (`:116`) and never launches them; rendered test with `AUTH$X` (`detail.rs:38717`) | closed |
| T-40-17 | Tampering | HANDOFF.json `phase` and STATE prose entering id fields | medium | mitigate | only `phase_from_prose` (`phase_identity.rs:1347`) / `resolve` output is stored; tests with `x;y`, `GHOST`, `$(rm -rf)` (`state_reader/mod.rs:3235-3247`, `owner_items/handoff.rs:755,771`) | closed |
| T-40-18 | Denial of service | hostile `**Depends on**` lines and bracket headings | low | mitigate | `regex` crate, line-bounded tokens, bracket segments compared as de-padded text (T-40-07) | closed |
| T-40-19 | Spoofing | a commit scope or plan id two declared phases could own | low | mitigate | `plan_scope` returns `None` on ambiguity (D-16; `SETUP-2` and `2` test); attribution is display-only | closed |
| T-40-SC | Tampering | npm/pip/cargo installs | low | accept | see AR-40-02 | closed |

*Status: open · closed · open — below high threshold (non-blocking)*
*Severity: critical > high > medium > low — only open threats at or above workflow.security_block_on count toward threats_open*
*Disposition: mitigate (implementation required) · accept (documented risk) · transfer (third-party)*

---

## Accepted Risks Log

| Risk ID | Threat Ref | Rationale | Accepted By | Date |
|---------|------------|-----------|-------------|------|
| AR-40-01 | T-40-08 | STATE is the project's own declaration of its active milestone, read as upstream reads it; an unparseable milestone leaves no active milestone and bare tokens abstain (tested) | plan 40-02 (recorded unattended) | 2026-12-01 |
| AR-40-02 | T-40-SC | no package installed or added (RESEARCH Package Legitimacy Audit: none) | plans 40-01..07 (recorded unattended) | 2026-12-01 |

*Accepted risks do not resurface in future audit runs.*

---

## Security Audit Trail

| Audit Date | Threats Total | Closed | Open | Run By |
|------------|---------------|--------|------|--------|
| 2026-12-01 | 20 | 20 | 0 | gsd-secure-phase (orchestrator, L1 short-circuit; named tests run: 86 across lib, `tests/next_cli.rs` and router filters — all pass) |

Decision (unattended): `threats_open: 0`, register authored at plan time, ASVS 1 → the workflow's
short-circuit applies, so no auditor subagent was spawned.

---

## Sign-Off

- [x] All threats have a disposition (mitigate / accept / transfer)
- [x] Accepted risks documented in Accepted Risks Log
- [x] `threats_open: 0` confirmed
- [x] `status: verified` set in frontmatter

**Approval:** verified 2026-12-01
