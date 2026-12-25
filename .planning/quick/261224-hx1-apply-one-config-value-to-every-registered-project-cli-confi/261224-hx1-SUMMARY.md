---
quick_id: 261224-hx1
phase: quick-261224-hx1
plan: 01
status: complete
one_liner: "One config value set or unset in every registered project: `config set|unset <key> ... --all [--dry-run]` and the key `a` on the Config tab, both through gsd-tools and checked by a re-read"
subsystem: config
tags: [cli, tui, config, gsd-tools]
dependency_graph:
  requires: []
  provides: [config-apply, config-cli, config-apply-popup]
  affects: [config-tab, config-set-planner]
tech_stack:
  added: []
  patterns: [dry-run look before a confirm popup, one write job for all projects]
key_files:
  created:
    - src/config_apply.rs
    - src/config_cli.rs
    - src/ui/screens/config_apply_confirm.rs
    - tests/config_apply_cli.rs
  modified:
    - src/cli.rs
    - src/lib.rs
    - src/main.rs
    - src/state_reader/config_set.rs
    - src/ui/screens/detail.rs
    - src/ui/screens/help.rs
    - src/ui/screens/mod.rs
    - src/ui/screens/render_escape_guard.rs
    - tests/config_set_roundtrip.rs
    - tests/ui_thread_blocking_guard.rs
    - README.md
    - docs/ARCHITECTURE.md
    - docs/CONFIGURATION.md
    - docs/DEVELOPMENT.md
decisions:
  - "15 s per project (inferred)"
  - "Secrets are neither set nor unset with --all or in more than one project (inferred)"
  - "Sections such as workflow are never taken apart into member calls (inferred)"
metrics:
  tasks: 3
  files: 18
  completed: 2026-12-24
actuals:
  tokens: 28504
  tasks: 3
  commits: 3
plan_head_before: 39de3597e21b55996a658f67d4cf81f19b141f19
plan_head_after: 8164982f53cca32105e7190b7224a293efc7bd88
---

# Quick Task 261224-hx1: Apply one config value to every registered project Summary

`gsd-meta-manager config set <key> <value>` and `config unset <key>` change one key in the named
projects or, with `--all`, in every registered one; `a` on the Config tab does the same with the
selected row after a popup. Both use `apply_to_project` in `src/config_apply.rs`, which sends
`gsd-tools config-set` calls through the function the tab's own save uses, and reports `changed`
only after a re-read of the file shows the value.

## Commits

| Task | Commit | What |
|------|--------|------|
| 1 | d8819a91 | `config set` in named projects; `plan_value` and `run_config_calls` split out for reuse |
| 2 | 53c3537a | `config unset`, `--all`, `--dry-run`, counts, secrets, `parallelization`, `agent_skills` |
| 3 | 8164982f | the key `a`, its popup, footer, help and docs |

## Checks

All on the content of these commits, in a scratch copy with the same blobs.

- `cargo clippy --locked --all-targets -- -D warnings` on Tasks 2 and 3: clean. Not run on Task 1 alone.
- Windows clippy (`x86_64-pc-windows-gnu --lib --bins`) on Task 3: clean.
- Task 1: `config_apply_cli` 5 passed; library tests of the modules concerned 20 passed.
- Final: `config_apply_cli` 12, `config_set_roundtrip` 8 (against the installed gsd-core 1.25.0),
  `ui_thread_blocking_guard` 12, `spawn_seam_guard` 8, `async_blocking_guard` 3,
  `owner_settle_guard` 3, library tests of `config_apply`, `render_escape_guard` and `text` 94: all passed.
- Library tests of the detail view, help, `ui::tests` and the above: 727 passed. That run came
  before the last edit, which only moved a `cfg` attribute on the two new test modules.
- `cargo fmt --check` and the plan's four greps: as expected.
- The full suite was not run; the coordinator does that.

Seen failing first: only the five command tests of Task 1 (`unrecognized subcommand`). The unit
tests and the tests of Tasks 2 and 3 were written with their code and not seen failing on their own.

## Deviations from Plan

1. **[Rule 1 - Bug] A test fixture built a shell program by interpolation.** The census in
   `src/text.rs` rejected it. Both fake gsd-tools now pass the script as an argument to a fixed program.
2. **[Rule 1 - Bug] An assertion of the 80x24 popup test ignored line wrapping.** The popup itself
   was right; the test now looks for text that does not wrap.
3. **[Rule 1 - Bug] Clippy rejected an inner `cfg` in the two new test modules.** It is an outer
   attribute now. For this, commits 2 and 3 were rebuilt locally with a soft reset before anyone used them.
4. **Commit trailer.** The commits name Claude Opus 5.6, the model that wrote them, not Sonnet 5.6
   as the launching message said.

## Inferred decisions

- Each project gets 15 s.
- `--all` with an empty registry is an error, exit 1.
- Setting and unsetting an API key are both refused with `--all` and for more than one project. A
  value that has a member with a secret name is always refused.
- A whole section (`workflow`, `effort`) is sent as it is, and gsd-tools' refusal is shown;
  `config unset workflow --all` therefore deletes nothing.
- An unknown `parallelization.<member>` is refused when setting.
- `a` does not unset `capabilities.strict_known_registries`, because that allows capabilities from
  any source in every project; it names the command that does.
- On the Global scope `a` applies the global value to the projects.
- `model_profile` is trimmed and lowercased, as gsd-tools does.
- A project is labeled with its alias, else with what was typed.
- A dry run cannot foresee a refusal by gsd-tools and says `would change` for it.

## Self-Check: PASSED
