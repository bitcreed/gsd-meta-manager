# Release Process

How a milestone `vX.Y.Z` is tagged and published. Pushing the tag starts
`.github/workflows/release.yml`, which publishes to crates.io, and a published version cannot
be taken back. Do all of the following before creating the tag, in this order.

## Steps

1. **Bump `version` in `Cargo.toml`** to the milestone: `v1.5.0` is `version = "1.5.0"`.
   `gsd-meta-manager --version` reads it, and the release job refuses a tag that differs. Tags
   up to v1.4 have the older form `vX.Y`.
2. **Run `cargo update`** to refresh `Cargo.lock` within the current semver constraints. List
   the dependencies that stay behind their latest version (usually direct ones with a breaking
   release, or transitive ones pinned upstream) in the body of the release commit. A major bump
   is a change of its own.
3. **Rehearse in the container**: `./scripts/pre-tag-check.sh --container vX.Y.Z`, with the tag
   you are about to create. It must be green. See [The rehearsal](#the-rehearsal).
4. **Update `.planning/STATE.md`**: `milestone`, `milestone_name`, `status: shipped`,
   `stopped_at`, the "Current Position" block and "Session Continuity". Then prune it, since
   GSD's workflows read the whole file:
   - `gsd-tools query state.prune --keep-recent N`, first with `--dry-run`. The cutoff is the
     current phase minus N. Choose N so that only phases of the shipped milestone and later
     stay.
   - Move the rows of "Quick Tasks Completed" from before that milestone to
     `.planning/STATE-ARCHIVE.md`, by their date. The heading and the table header stay in
     STATE.md, because new rows are appended there.
   - Check that every row is in exactly one of the two files.

   `.planning/` is a repository of its own, so commit this there:
   `git -C .planning commit -m "docs: ship vX.Y.Z" -- STATE.md STATE-ARCHIVE.md`.
5. **Commit the release**: `chore(release): vX.Y.Z — <milestone name>`. The body lists every
   quick task and phase of the milestone and the deferred dependency bumps.
6. **Create an annotated tag with the full changelog in its body**, not only a title:

   ```bash
   git tag -a vX.Y.Z -F - <<'EOF'
   vX.Y.Z <milestone name>

   <one-line summary>

   Changes:
   - <quick-task id>  <short title>
   - <phase number>   <short title>

   Dependencies:
   - cargo update: <highlights>
   - deferred:     <semver-breaking deps not bumped>
   EOF
   ```

   The tag annotation is the canonical changelog: `git tag -l --format='%(contents)' vX.Y.Z`
   must show what shipped without the commit log. It agrees with the body of the release commit.

## The rehearsal

`scripts/pre-tag-check.sh` runs the gates of the release workflow and never publishes:

| Gate | What it runs |
|---|---|
| 1 | the tag matches the version in `Cargo.toml` |
| 2 | `cargo check --all-targets --locked` on the declared `rust-version`, which must also be the toolchain of the `msrv` job. When the floor moves, change that job and the pin in `scripts/pre-tag-check.Dockerfile` with it |
| 3 | `cargo build --release --locked` |
| 4 | `cargo test --locked --no-fail-fast` |
| 5 | `cargo clippy --locked --all-targets -- -D warnings` |
| 6 | `cargo package --locked`, which builds and verifies the packaged crate as `cargo publish` does before it uploads. A file missing from the package shows only here |
| 7 | the `cross-target-check` job: `cargo check` and `cargo clippy` for every target in its matrix, with the list read from release.yml. Lints of code gated to macOS or Windows show only here |

**Container mode** builds `scripts/pre-tag-check.Dockerfile`, a lookalike of the `ubuntu-24.04`
runner, provisions the GSD conformance oracle in it with the same
`scripts/install-conformance-oracle.sh` that the publish job calls, and runs the gates there. It
needs `docker` or `podman` (`PRE_TAG_CONTAINER_RUNTIME` forces one) and fails when neither is
usable; it never falls back to a local run.
The gate logs are kept in a folder on the host, whose path is printed at the end. Ctrl-C stops the
container as well. A new run is refused while the container of an earlier one still exists.

**Why a bare `./scripts/pre-tag-check.sh vX.Y.Z` cannot certify the publish job.** It runs the
same seven gates on your machine, which has GSD installed and another git than the runner. The
conformance tests that compare this crate with GSD fail by design without the oracle, so they
pass locally on the very trees that CI rejects. Use the bare mode only when no container runtime
is available, and treat its green as unproven. It also skips gate 7 for every target that is not
installed (`rustup target add T`) and never installs one for you.

**Container storage is bounded.** Before each run the cache volumes `gsdmm-pretag-target` and
`gsdmm-pretag-cargo-home` are measured, and one above `PRE_TAG_CONTAINER_CACHE_MAX_GB` (default
20 decimal GB each; `0` wipes on every run) is wiped, which makes that run cold. The inner run
sets `CARGO_INCREMENTAL=0`, as CI does. Dangling images labeled `gsdmm.pre-tag-check=1` are
pruned after each build; the BuildKit builder cache is not touched. It grows by one Rust toolchain
layer per day with a run, because the image installs the stable toolchain of the day, as CI does.
`./scripts/pre-tag-check.sh --clean` (or `PRE_TAG_CONTAINER_CLEAN=1`) removes both volumes and
the image and exits; `--clean --container vX.Y.Z` cleans and then runs cold.

## The dry run on GitHub

The release workflow can also be started by hand (`gh workflow run release.yml --ref <branch>`,
or "Run workflow" on the Actions tab). That run is a dry run: it skips the tag check, ends in
`cargo publish --locked --dry-run` without the registry token, and publishes nothing.

`scripts/pre-tag-check.sh`, the local imitation of the workflow, stays until two releases have
gone well with the dry run available; only then consider removing it.
