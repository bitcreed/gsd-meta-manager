# GSD Meta Manager

A Rust TUI (ratatui, crossterm, tokio) that shows the state of all registered GSD projects in one dashboard and can drive one in a sandbox.
**Core value:** see the state of every GSD project at a glance and act on any of them without leaving the TUI.

## Constraints

- **State reading**: Read status from files or cached state. Never require running Claude or GSD to check it.
- **Driving is opt-in**: A run starts only through an explicit `driver launch`, a new run from the Driver tab or a task run. Everything else only observes. The user can stop any run at any time.
- **GSD files are read-only**: Read GSD's files (`.planning/**`, `$GSD_HOME`) but never write them directly. Change them only through `gsd-tools` or a launched GSD command that states the user's intent in plain language. Own state lives in `.planning/meta-manager/` or XDG dirs.
- **Never block the render loop**: One thread handles keys and draws. Files, processes and locks go through a background task.
- **Portability**: Works for any GSD user, with nothing hardcoded to one setup. The app runs on Linux and macOS; platform code sits behind `cfg`, and the release checks lint the macOS and Windows targets.

## Commands

```bash
cargo test --lib <filter>                               # unit tests by name
cargo test --test <file>                                # one integration test file
cargo test --locked --no-fail-fast                      # full suite, as in the release job
cargo clippy --locked --all-targets -- -D warnings      # as in the release job
cargo fmt --check
./scripts/install-conformance-oracle.sh                 # once, on a machine without GSD
```

## Guard tests

These read the source and fail when a rule is broken. Fix the code; extend a guard's list only on purpose, in the same commit.

- `ui_thread_blocking_guard`: blocking work goes through `AppContext::run_in_background`; a new helper that blocks goes into its `HELPERS`.
- `late_answer_guard`: a background answer that opens a screen or does something counts only where the user asked for it (`Job::answers_in_place`); list every new request.
- `async_blocking_guard`: no blocking call inside an `async fn` without a hand-off such as `spawn_blocking`.
- `spawn_seam_guard`: a file that starts processes is on its allowlist; a function that starts git is hardened or lists its reason.
- `oneoff_runtime_seam_guard`: in `src/oneoff/` and its screens, only `src/oneoff/runtime.rs` names the agent.
- `owner_settle_guard`: the settle modules write nothing and start nothing.
- `focus_entry_guard`: focusing a session goes through the one routing function, `multiplexer::focus_message`.
- `render_escape_guard` (`cargo test --lib`): untrusted text reaches the screen through `render_for_terminal` or `display_identity`.
- Sync-record tests in `src/ui/screens/detail.rs`: a config key or synced version changes together with `docs/GSD-CORE-SYNC.md` and README.md.
- The tests that compare this crate with GSD itself (`driver_router_conformance`, `owner_audit_conformance` and others) fail by design when GSD is not installed. Run the oracle script; do not switch them off.

## GSD Workflow Enforcement

Start file changes through a GSD command, so that planning artifacts and commits stay in step, unless the user asks to bypass it:

- `/gsd-quick` for small fixes, doc updates and ad-hoc tasks
- `/gsd-debug` for investigation and bug fixing
- `/gsd-execute-phase` for planned phase work

## Planning files

`.planning/` is a git repository of its own inside this one, and this repository ignores it: it is public, the planning is not. GSD therefore skips its own planning commits (`commit_docs: false`).

- After a GSD command, commit what it changed there: `git -C .planning add -A -- <paths>`, then `git -C .planning commit -m "docs(...): ..." -- <paths>`.
- A new worktree does not contain `.planning/`. GSD passes plans by absolute path and copies a worktree's summary back when it merges, so parallel execution needs no change. Read any other planning file from the main checkout.
- Never add planning files here, not even with `git add -f`. What a test needs goes to `tests/fixtures/`, without names from private projects.
- A commit from before the split still holds the folder. Check one out in a worktree, never in the main checkout: switching back would delete the live files.

## Where to read more

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): components and data flow. Read it before adding a module.
- [docs/TESTING.md](docs/TESTING.md): test layout, live tests, the oracle.
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md): setup, logs, commit conventions.
- [docs/GSD-CORE-SYNC.md](docs/GSD-CORE-SYNC.md): how to sync against a new gsd-core.
- `.planning/PROJECT.md` (main checkout only): requirements and decisions.

## Release Process

Follow [docs/RELEASE.md](docs/RELEASE.md) before any version bump or tag. It has the order of the steps, the container rehearsal and the tag format.
