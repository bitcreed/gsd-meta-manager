---
quick_id: 261222-tue
mode: quick-batch
phase: quick-261222-tue
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - Cargo.toml
  - Cargo.lock
  - docs/DEVELOPMENT.md
  - docs/GETTING-STARTED.md
autonomous: true
requirements: [UPDATE, MSRV, BEHIND, UNUSED]   # item-local names, no ROADMAP linkage

must_haves:
  truths:
    - "Cargo.lock holds the newest version of every package that is semver-compatible and declares a Rust version of at most 1.89 (tokio 1.55.0 and rustix 1.1.7 or newer among them) (UPDATE)."
    - "rust-version stays 1.89, the highest declared rust-version in the graph is still 1.89.0, and every target compiles on the 1.89.0 toolchain (MSRV)."
    - "A later bare `cargo update`, such as step 2 of the release process, does not raise the floor (MSRV)."
    - "notify stays on 8.x and notify-debouncer-full on 0.7.x; the commit body lists each held package with its reason (BEHIND)."
    - "No dependency in Cargo.toml is unused on Linux, macOS or Windows, and no crate feature stays enabled that the code demonstrably does not need (UNUSED)."
    - "Comments and docs that name the crate behind the floor, or a locked version, are true for the new lock."
  artifacts:
    - path: Cargo.toml
      provides: "MSRV-aware resolution and corrected dependency comments"
      contains: 'resolver = "3"'
    - path: Cargo.lock
      provides: "The updated lock"
  key_links:
    - from: Cargo.toml
      to: Cargo.lock
      via: 'package.resolver = "3" plus rust-version = "1.89": cargo update only picks versions that fit the floor'
    - from: Cargo.toml
      to: .github/workflows/release.yml
      via: "rust-version 1.89 must match the msrv job's dtolnay/rust-toolchain@1.89.0"
---

<objective>
Take the compatible dependency updates without moving the MSRV floor, name what stays behind and why, and remove what is unused.

Purpose: this batch precedes a release. Release step 2 runs `cargo update` again and step 3 compiles on the floor, so the lock has to be right now and has to stay right after that second update.
Output: one dependency commit, a second one for the unused feature (and any unused dependency), corrected docs. No version bump, no tag, no push, no publish.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@Cargo.toml
@docs/DEVELOPMENT.md
@docs/GETTING-STARTED.md
@scripts/pre-tag-check.sh   # lines 895-950 only: gate 2, the MSRV gate

<planner_findings>
Measured on 2026-12-22 at e1145cae, in scratch copies of the manifest and lock. Re-measure what a check depends on.

1. The task says 16 compatible updates. Only 15 fit the floor. `notify-types` 2.3.0 and 2.3.1 declare Rust 1.91, and `notify` and `notify-debouncer-full` compile it. A plain `cargo update` takes it, the graph maximum goes from 1.89.0 to 1.91, and cargo 1.89 refuses to build. 2.2.0 (declares 1.88) is the newest version that fits.
2. With `resolver = "3"` in `[package]`, `cargo update` prints "Locking 15 packages to highest Rust 1.89 compatible versions", keeps notify-types at 2.2.0 by itself, and gives a lock that differs from the plain one in that package alone. Resolver 3 is resolver 2 (the edition 2021 default) plus this version choice, so feature unification does not change. It needs cargo 1.84; the floor is 1.89.
3. The 15: autocfg 1.5.2, block-buffer 0.12.3, cc 1.15.0, indoc 2.0.9, jobserver 0.1.36, libc 0.2.192, rustc-hash 2.1.5, rustix 1.1.7, smallvec 1.16.7, tokio 1.55.0, tracing 0.1.45, tracing-appender 0.2.6, tracing-subscriber 0.3.24, unicode-width 0.2.3 (from 0.2.0), uuid 1.30.0. The set of package names stays the same (348), all from crates.io.
4. What stays behind:
   - notify 8.2.2 (9.0.1 available): semver-breaking, needs Rust 1.91, and the watcher was only just rewritten. Separate change.
   - notify-debouncer-full 0.7.0 (0.8.0 available): same reasons; it requires notify 9, so the two move together.
   - notify-types 2.2.0 (2.3.1 available): semver-compatible, but needs Rust 1.91.
   - generic-array 0.14.7 (0.14.9 available): crypto-common 0.1.7 pins `=0.14.7`. Lock-only; no target compiles it.
5. tokio 1.55: the `full` feature no longer turns on `parking_lot`. Do not add that feature back: with it tokio needs parking_lot 0.13 and Rust 1.95. The release also changes process reaping, timers, stdout shutdown and `current_thread` wakeups, which is why the pty and socket tests below are in the test list.
6. unicode-width 0.2.0 to 0.2.3 changes widths of some characters (curly quotes with variation selectors, Kirat Rai, halfwidth voiced marks, ambiguous characters under `width_cjk`). ratatui measures with it, and `src/ui/glyphs.rs` uses it as an oracle.
7. Unused dependencies: cargo-machete and cargo-udeps are not installed and are not needed. The installed stable cargo (1.100.1) has the lint `unused_dependencies`, on by default. It covers `[dependencies]` and the target tables for the target being built, but never `[dev-dependencies]`. Commits a51d98b9 and 45de6447 used it. By grep, all 25 normal dependencies and all 4 dev-dependencies have real call sites, so expect no unused crate.
8. One feature looks unused: `serde` on `chrono`. No type that derives Serialize or Deserialize has a chrono field, there is no `chrono::serde` use, and the `resets_at` in the JSON of `src/task_cli.rs` looks like an integer (`src/oneoff/runtime.rs`). The compiler decides, not this grep. The rustix features process, fs, system, event, net, pty and termios are all used.
9. Stale text: `Cargo.toml` says uuid 1.28 sets the floor, that rustix resolves to 1.1.4 and that 1.1.5 is locked, and that unicode-width is ratatui's `=`-pinned 0.2.0 (ratatui-core 0.1.2 asks for `>=0.2.0`). `docs/DEVELOPMENT.md` lines 10-17 and `docs/GETTING-STARTED.md` lines 13 and 271-277 repeat the uuid 1.28 claim and say `cargo update` can raise the floor.
</planner_findings>

<executor_constraints>
- Run unattended. Mark decisions you infer in the SUMMARY as inferred.
- The machine is heavily loaded: prefix cargo with `nice`, use `-j 6` at most, and run long builds in the background with their output in a log file under the scratchpad.
- Targeted tests only. The coordinator runs the full suite and the cross-target clippy once at the end. Never skip or weaken a test.
- An `rtk` hook filters output and drops cargo's `warning:` and `test result:` lines. Use `rtk bypass <cmd>` wherever a check reads output.
- Never touch running gsd-meta-manager processes, the user's real config, or `~/.cargo/bin`. Install no tools and no toolchains.
- US spelling. Path-scoped conventional commits (`git commit -- <paths>`, never `git add -A`), each ending with these two lines:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd
</executor_constraints>
</context>

<tasks>

<task type="tracer">
  <name>Task 1: Update the lock within the 1.89 floor, prove it on the floor toolchain, commit with the held list</name>
  <files>Cargo.toml, Cargo.lock, docs/DEVELOPMENT.md, docs/GETTING-STARTED.md</files>
  <precondition>`rustup toolchain list` contains `1.89.0-x86_64-unknown-linux-gnu`. Check with the list only; `cargo +X --version` would install a missing toolchain.</precondition>
  <action>
Add `resolver = "3"` to `[package]` in Cargo.toml, directly under `edition`. Inferred decision, record it as such: holding notify-types by hand with `--precise` would be undone by the next `cargo update`, which the release process runs before the tag. Leave `rust-version` at 1.89 and change no version requirement.

Run `rtk bypass cargo update --verbose` and keep the output for the commit body. Expect the 15 updates and 4 held packages from the findings. If crates published since then add compatible updates, take them too and list them. Compare the package names with e1145cae; a new name must be explained by a dependency of an updated crate, and you say so in the commit body.

Correct the text from finding 9:
- Floor comment in Cargo.toml: `uuid` sets the floor (no uuid version number, so the next update does not make it wrong); keep the explanation of how uuid gets into the lock. State that the floor is still the highest declared rust-version in the lock, that `resolver = "3"` now keeps `cargo update` at versions that fit it, and that the msrv job stays necessary because a crate can declare no rust-version or one that is too low. Keep the re-measure command.
- rustix comment: it is already in Cargo.lock through ratatui/crossterm; drop both patch versions.
- unicode-width comment: an ordinary transitive dependency of ratatui, not `=`-pinned; drop the version.
- The passages in docs/DEVELOPMENT.md and docs/GETTING-STARTED.md: the same facts, briefly.
Leave dated measurements alone, such as the sha2 and TLS graph costs. Do not edit CLAUDE.md.

Compile every target on the floor with the command that gate 2 of scripts/pre-tag-check.sh and the release workflow's msrv job run (in the verify block). The script itself has no way to run one gate and needs a tag, so do not run it.

Then run host clippy and the tests that exercise the updated crates: the unit tests of the UI, the event loop, input, watcher, driver, egress server and driverctl server, and the integration tests that drive the real binary in a pty or over sockets. Confirm in the raw output that each test binary reports more than 0 passed.

If a test fails: run it alone first, since load alone can break timing. If it still fails, find the crate by setting single packages back with `cargo update -p NAME --precise OLD`. When our code relied on something the crate never promised, fix our code. When the crate is at fault, hold that one crate at its old version and add it to the held list with the reason. If a glyph fails the width check, never loosen the check. The three launcher tests of sibling item 261222-tud (caps, reconcile, stop) are not part of this task.

Commit the four files as `chore(deps): cargo update within the 1.89 floor`. Body: each update as old -> new; the held packages with version, available version and reason (finding 4); that notify-types is the 16th update of the plain dry run and why it is not taken; what `resolver = "3"` does; how the floor was verified.
  </action>
  <verify>
    <automated>test "$(rtk bypass cargo metadata --format-version 1 --locked | jq -r '.packages[].rust_version | select(. != null)' | sort -V | tail -1)" = "1.89.0"   # invariant, already true at HEAD: a plain cargo update gives 1.91</automated>
    <automated>out=$(rtk bypass cargo update --dry-run 2>&1) && grep -c 'Locking 0 packages' <<<"$out"   # [HEAD=0 EXPECT==1]</automated>
    <automated>grep -A1 -E '^name = "(tokio|rustix|notify|notify-debouncer-full|notify-types)"' Cargo.lock   # [HEAD: tokio 1.54.2, rustix 1.1.6] EXPECT tokio >= 1.55.0, rustix >= 1.1.7, notify 8.2.x, notify-debouncer-full 0.7.x, notify-types 2.2.0</automated>
    <automated>git show e1145cae:Cargo.lock > "$SCRATCH/base.lock" && diff <(grep '^name = ' "$SCRATCH/base.lock" | sort) <(grep '^name = ' Cargo.lock | sort)   # SCRATCH = the scratchpad; EXPECT empty, or each new name explained</automated>
    <automated>nice rtk bypass cargo +1.89.0-x86_64-unknown-linux-gnu check --all-targets --locked -j 6</automated>
    <automated>nice rtk bypass cargo clippy --locked --all-targets -j 6 -- -D warnings</automated>
    <automated>nice rtk bypass cargo test --locked -j 6 --lib -- ui:: app:: main_loop:: event:: background:: startup:: input:: watcher:: text:: driver:: driverctl::serve:: launcher::egress::</automated>
    <automated>nice rtk bypass cargo test --locked -j 6 --no-fail-fast --test quit --test terminal_loss --test driverctl_serve --test launcher_egress --test registry_test</automated>
  </verify>
  <done>The lock has every compatible update that fits Rust 1.89, all targets compile on 1.89.0, host clippy is clean, the listed tests pass, and the commit body names every held package with its reason.</done>
</task>

<task type="auto">
  <name>Task 2: Remove what is unused, proven by the compiler on all four targets</name>
  <files>Cargo.toml, Cargo.lock</files>
  <action>
Show first that the detector works. In a new directory under the scratchpad, outside the repo, create an empty binary crate that depends on `autocfg = "1"` and never uses it, and run `rtk bypass cargo check` there. The output must contain `unused dependency`. If it does not, the lint is not active: use `cargo rustc --profile check` with `-- -W unused_crate_dependencies` once for the lib and once for the bin, per target, and count a crate as unused only if both report it.

Remove the `serde` feature from `chrono`, which leaves `chrono = "0.4"`. Refresh the lock with `cargo metadata --offline` and no `--locked`; the lock diff must be limited to chrono's own dependency list. Compile all host targets, tests included. An error about a missing Serialize or Deserialize on a chrono type means the feature is used: restore it, and say so in the SUMMARY.

Run the lint with a plain `cargo check` for each of the four targets, because the dependency tables differ by target: x86_64-unknown-linux-gnu, aarch64-apple-darwin, x86_64-apple-darwin, x86_64-pc-windows-gnu. All four are installed. Do not use `--all-targets` here: a normal dependency that only tests use would then count as used. Touch src/lib.rs and src/main.rs before the first run so cargo builds the crate again.

The lint skips dev-dependencies, so check these by call site: `assert_fs`, `unicode_properties`, `unicode_width`, and `rustix::net`, `rustix::pty`, `rustix::termios` under src and tests, ignoring comment lines.

Remove anything unused right away, together with its comment and any line in docs/TESTING.md or docs/DEVELOPMENT.md that lists it (add such a file to files_modified). A normal dependency that only tests use moves to the dev-dependencies. A dependency one target does not use moves to a target table, as in 45de6447. Do not narrow tokio's `full` feature or the rustls feature lists: they are explicit choices, not unused dependencies.

Repeat the floor check and the graph maximum, since the lock changed. Commit as `chore(deps): drop the unused serde feature of chrono`, adapted to what was removed; the body says how it was detected, on which targets, and that no unused crate was found (or which one was). If nothing turned out to be unused, make no commit and report the evidence in the SUMMARY.
  </action>
  <verify>
    <automated>for t in x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-gnu; do nice rtk bypass cargo check --locked -j 6 --target $t > "$SCRATCH/unused-$t.log" 2>&1 || { echo "FAILED $t"; break; }; grep -H 'unused dependency' "$SCRATCH/unused-$t.log"; done   # set SCRATCH to the scratchpad; EXPECT no FAILED and no match, while the control crate does match</automated>
    <automated>nice rtk bypass cargo check --locked --all-targets -j 6</automated>
    <automated>grep -n '^chrono' Cargo.toml   # [HEAD: features = ["serde"]] EXPECT chrono = "0.4", unless the compiler proved the feature is used</automated>
    <automated>nice rtk bypass cargo +1.89.0-x86_64-unknown-linux-gnu check --all-targets --locked -j 6</automated>
    <automated>test "$(rtk bypass cargo metadata --format-version 1 --locked | jq -r '.packages[].rust_version | select(. != null)' | sort -V | tail -1)" = "1.89.0"   # invariant, already true at HEAD</automated>
  </verify>
  <done>The control crate triggers the lint, the real crate triggers it on none of the four targets, every dev-dependency has a call site, unused parts are gone, and the floor still compiles.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| crates.io -> build | Third-party code, build scripts and proc macros run at build time and ship in the binary |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-tue-01 | Denial of service | Rust floor for `cargo install` users and the publish job | medium | mitigate | `resolver = "3"`, graph maximum check, compile on 1.89.0 |
| T-tue-02 | Tampering | TLS features of the egress client (post-quantum preference, provider) | high | mitigate | rustls feature lists stay untouched; the `launcher::egress` unit tests pin the key-exchange order |
| T-tue-03 | Denial of service | Runtime behavior of tokio 1.55, published two days before this plan | medium | mitigate | pty, socket and event-loop tests in Task 1; the full suite at the end of the batch |
| T-tue-SC | Tampering | Cargo.lock | high | mitigate | No new package: name set compared with e1145cae, every source is crates.io, checksums stay in the lock, all later builds use `--locked`. No `[ASSUMED]` or `[SUS]` package is installed, so no checkpoint |
</threat_model>

<verification>
- Both tasks' verify blocks pass, read from raw output.
- `git diff e1145cae -- Cargo.toml` shows the resolver line, comment corrections and the unused parts removed, and nothing else: no version bump of the crate, no changed version requirement.
- `git status --short` shows nothing left by this item.
</verification>

<success_criteria>
- UPDATE: 15 updates (or more, if newer compatible ones exist) are locked, tokio 1.55 and rustix 1.1.7 among them.
- MSRV: all targets compile on 1.89.0, and another `cargo update` keeps it that way.
- BEHIND: the commit body lists notify, notify-debouncer-full, notify-types and generic-array with reasons.
- UNUSED: checked on four targets with a working control; whatever is unused is removed.
</success_criteria>

<output>
Create `.planning/quick/261222-tue-dependencies-run-cargo-update-16-compatible-updates-incl-tok/261222-tue-SUMMARY.md` when done. Say that the release can move to notify 9 only together with a floor of Rust 1.91 (Cargo.toml, the msrv job in release.yml and scripts/pre-tag-check.Dockerfile move together).
</output>
