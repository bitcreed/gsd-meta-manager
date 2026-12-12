---
quick_id: 261212-kny
mode: quick
phase: quick-261212-kny
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - Cargo.toml
  - Cargo.lock
  - src/launcher/egress/upstream.rs
  - tests/launcher_egress.rs
  - docs/DEVELOPMENT.md
  - docs/GETTING-STARTED.md
  - .planning/codebase/STACK.md
  - .github/workflows/release.yml        # only if Task 1's CMake probe fails
  - scripts/pre-tag-check.Dockerfile     # only if Task 1's CMake probe fails
autonomous: true
requirements: [QUICK-261212-kny]

estimate:
  tokens: 90000
  raw_tokens: 90000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - "The launcher's egress TLS client to api.anthropic.com is built on rustls' aws-lc-rs crypto provider, still passed explicitly through `ClientConfig::builder_with_provider`; `ring` is gone from Cargo.lock and from the Linux dependency graph."
    - "X25519MLKEM768 is the first key-exchange group the egress client offers, because Cargo.toml names rustls' `prefer-post-quantum` feature explicitly (with default features off, rustls would otherwise list it last). A unit test pins this."
    - "The egress client still has TLS 1.2 and TLS 1.3 cipher suites, ALPN pinned to exactly `http/1.1`, and the webpki root set; unit tests pin all three."
    - "Cargo.lock holds rustls at the newest 0.23.x, notify-types stays 2.2.0, the highest declared rust-version in the graph stays 1.89.0, and `cargo +1.89.0 check --locked --all-targets` passes."
    - "aws-lc-rs / aws-lc-sys never enter the aarch64-apple-darwin, x86_64-apple-darwin or x86_64-pc-windows-gnu graphs (the TLS crates stay in the Linux-only target table), so the release.yml cross-target matrix does not compile AWS-LC."
    - "Cargo.toml's egress rationale, docs/DEVELOPMENT.md, docs/GETTING-STARTED.md, the live-test doc comment and .planning/codebase/STACK.md name aws-lc-rs and say why: rustls deprecated its ring backend in 0.23.48 (rustls/rustls#3487) and aws-lc-rs gives post-quantum key exchange (X25519MLKEM768, preferred)."
    - "`cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings` pass."
  artifacts:
    - path: Cargo.toml
      provides: "rustls / tokio-rustls on the aws_lc_rs feature with prefer-post-quantum, Linux-only table, rewritten rationale"
      contains: "\"prefer-post-quantum\""
    - path: Cargo.lock
      provides: "aws-lc-rs + aws-lc-sys locked, ring removed, rustls at the newest 0.23.x, notify-types 2.2.0"
      contains: "name = \"aws-lc-sys\""
    - path: src/launcher/egress/upstream.rs
      provides: "Linux-only TLS client-config builder on the aws-lc-rs provider, with PQ / TLS-version / ALPN unit tests"
      contains: "crypto::aws_lc_rs::default_provider"
    - path: docs/DEVELOPMENT.md
      provides: "Linux build prerequisite names aws-lc-rs (AWS-LC C build)"
      contains: "aws-lc"
    - path: docs/GETTING-STARTED.md
      provides: "Prerequisite table row names aws-lc-rs"
      contains: "aws-lc"
  key_links:
    - from: src/launcher/egress/upstream.rs
      to: Cargo.toml
      via: "`rustls::crypto::aws_lc_rs` only exists when rustls' `aws_lc_rs` feature is on; X25519MLKEM768 leads `DEFAULT_KX_GROUPS` only when `prefer-post-quantum` is on"
      pattern: "crypto::aws_lc_rs"
    - from: Cargo.toml
      to: .github/workflows/release.yml
      via: "`[target.'cfg(target_os = \"linux\")'.dependencies]` keeps AWS-LC out of the cross-target-check matrix; the msrv job (ubuntu-24.04, rustc 1.89.0) does compile aws-lc-sys"
      pattern: "cfg\\(target_os = \"linux\"\\)"
    - from: scripts/pre-tag-check.Dockerfile
      to: .github/workflows/release.yml
      via: "C toolchain parity: whatever the Linux aws-lc-sys build needs (build-essential; cmake only if the probe says so) is provided in both"
      pattern: "build-essential"
---

<objective>
Switch the launcher egress TLS client's rustls crypto provider from ring to aws-lc-rs, then lift the
rustls hold to the newest 0.23.x.

Purpose: rustls deprecated its ring backend in 0.23.48 (PR rustls/rustls#3487), which is why
Cargo.lock holds rustls at 0.23.47 (deprecation warnings would fail clippy `-D warnings`).
aws-lc-rs is rustls' own default provider and adds post-quantum key exchange, X25519MLKEM768,
offered first. Owner decisions (from the task spec, not re-litigated): use aws-lc-rs; rewrite the
Cargo.toml rationale; keep the explicit-provider call style; lift rustls with
`cargo update -p rustls`; keep notify-types at 2.2.0 (2.3.x needs rustc 1.91, above MSRV 1.89);
keep MSRV 1.89 and the release.yml cross-target matrix green; STOP rather than switch if a release
target cannot take aws-lc-rs without a disproportionate change.

Output: Cargo.toml, Cargo.lock, src/launcher/egress/upstream.rs (+ tests), docs, and a SUMMARY.
The orchestrator runs `./scripts/pre-tag-check.sh --container v2.7.0` AFTER this plan; it is not
part of this plan and the executor must not run it.

Execution rules for this plan:
- RTK rewrites shell output. Run every count gate with `rtk bypass` on EACH command of the
  pipeline (as written below) and every cargo test / clippy run through `rtk proxy`. Never pipe the
  test suite through grep/tail; read the raw `test result:` lines.
- Commits: conventional (`build(deps): …`, `ci: …`, `docs: …`), path-scoped
  `git commit -- <paths>`, never `git add -A`, never rebase, never push. Every commit message ends
  with these two trailer lines:
  `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_016vUsZop7AGZfKmbZiq7yFY`
- Never run a bare `cargo update` (it would move notify-types past 2.2.0).
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<context>
@.planning/STATE.md
@CLAUDE.md

Facts established at planning time (2026-12-12), measured, not assumed:
- Cargo.toml:151-157: rustls, tokio-rustls and webpki-roots live ONLY in
  `[target.'cfg(target_os = "linux")'.dependencies]`. The comment block at Cargo.toml:118-148
  plus the table comment at :152-154 carry the old ring-over-aws-lc-rs rationale.
- At HEAD, `cargo tree --target <T> -e normal,build` shows NO ring for any of the three
  cross-target-check targets; ring appears only for x86_64-unknown-linux-gnu. The cross-target
  matrix therefore never compiled ring, and will never compile AWS-LC either, as long as the
  TLS crates stay in the Linux-only table. release.yml `cross-target-check` runs only
  `cargo check --locked --target T --all-targets` and `cargo clippy … -D warnings` (no link).
- release.yml `msrv` job: ubuntu-24.04, dtolnay/rust-toolchain@1.89.0,
  `cargo check --all-targets --locked`. This job DOES run aws-lc-sys's build script (C build).
  `publish` job: ubuntu-24.04, stable. GitHub's ubuntu-24.04 image ships gcc and cmake.
- scripts/pre-tag-check.Dockerfile: ubuntu:24.04 with `build-essential` (gcc, g++, make),
  NO cmake, NO clang. This is the environment that matters for parity.
- Only call site: src/launcher/egress/upstream.rs:75 (the ring-backed `default_provider()` passed
  to `ClientConfig::builder_with_provider`). Unit tests at :142-162; the Linux-only test at
  :157-161 is named after the old backend. Integration tests: tests/launcher_egress.rs (the
  live, `#[ignore]`d `the_tls_upstream_reaches_the_real_inference_host` at :960-980 dials
  api.anthropic.com with a bogus token and expects the API's 401).
- crates.io (`cargo info`): rustls 0.23.49 (rust-version 1.71), tokio-rustls 0.26.6 (1.71, already
  locked), aws-lc-rs 1.20.0 (1.71), aws-lc-sys 0.48.0 (1.71). All fit MSRV 1.89.
- rustls 0.23 features: `aws_lc_rs` (canonical; `aws-lc-rs` is an alias),
  `prefer-post-quantum = [aws_lc_rs]`, default = [aws_lc_rs, logging, prefer-post-quantum, std, tls12].
  rustls src/crypto/aws_lc_rs/mod.rs `DEFAULT_KX_GROUPS`: X25519MLKEM768 is FIRST only under
  `prefer-post-quantum`, otherwise LAST. tokio-rustls 0.26 features: `aws_lc_rs`, `tls12`, `logging`.
- rustls 0.23 `ClientConfig::crypto_provider()` is public; `ClientConfig::supports_version` is
  `pub(crate)` (not usable from tests). `CryptoProvider.kx_groups` and `.cipher_suites` are pub.
- Cargo.lock at HEAD: 342 `[[package]]` entries; rustls 0.23.47; ring 0.17.14; notify-types 2.2.0.
  Highest declared rust-version in the graph: 1.89.0. Toolchain 1.89.0 is installed locally, and so
  are the three cross targets.
- Edition 2021, so the resolver is NOT MSRV-aware: newly resolved packages take their newest
  version regardless of rust-version. Re-measure the floor after every lock change.

Package Legitimacy Audit (no RESEARCH.md in quick mode; done here):

| Package | Status | Evidence |
|---------|--------|----------|
| aws-lc-rs | [VERIFIED] | Not named in our manifest: resolved by rustls' and tokio-rustls' own `aws_lc_rs` feature (`dep:aws-lc-rs`); crates.io repository github.com/aws/aws-lc-rs; rustls' default provider |
| aws-lc-sys | [VERIFIED] | Resolved by aws-lc-rs (`aws-lc-rs/aws-lc-sys`); same repository |
| its build deps (cc, cmake, jobserver, dunce, fs_extra, …) | [VERIFIED-transitive] | Resolved by aws-lc-sys's manifest; executor confirms every new Cargo.lock entry has `source = "registry+https://github.com/rust-lang/crates.io-index"` and a checksum |

No [ASSUMED] or [SUS] package, so no legitimacy checkpoint.

Claude's discretion choices (recorded):
- Keep `default-features = false` and spell the full feature list (including `prefer-post-quantum`)
  so the PQ preference is pinned in our manifest, not inherited from a default that could change.
- Extract the client-config construction into one Linux-only helper so unit tests assert the exact
  config production uses (PQ order, TLS versions, ALPN), instead of testing the library.
</context>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1 (tracer): aws-lc-rs provider end-to-end, manifest to call site to tests, with the STOP gates</name>
  <files>Cargo.toml, Cargo.lock, src/launcher/egress/upstream.rs</files>
  <precondition>Cargo.toml declares rustls, tokio-rustls and webpki-roots only under `[target.'cfg(target_os = "linux")'.dependencies]`, and Cargo.lock locks rustls 0.23.47; if either is false, stop and report (the target-exclusion argument below depends on it).</precondition>
  <behavior>
    - `tls_client_config()` (new, Linux-only, private) returns a ClientConfig whose `crypto_provider().kx_groups[0].name()` is `rustls::NamedGroup::X25519MLKEM768`.
    - Its `crypto_provider().cipher_suites` contain at least one suite whose `version().version` is `rustls::ProtocolVersion::TLSv1_2` and at least one whose is `TLSv1_3`.
    - Its `alpn_protocols` equals exactly one entry, the bytes of `http/1.1`.
    - `Connector::new(Upstream::anthropic())` still returns Ok (existing test, renamed after aws-lc-rs).
    - RED check: with the old backend still in place, the X25519MLKEM768 test fails (the old backend's first group is X25519). Observe that failure before switching; do not commit the red state.
  </behavior>
  <action>
1. Tests first (src/launcher/egress/upstream.rs). Extract the body of the Linux `Connector::new` TLS arm into a private `#[cfg(target_os = "linux")] fn tls_client_config() -> io::Result<rustls::ClientConfig>` that does exactly what lines 73-81 do today (empty RootCertStore extended with `webpki_roots::TLS_SERVER_ROOTS`, provider in an `Arc` passed to `ClientConfig::builder_with_provider`, `with_safe_default_protocol_versions()` mapped through `io::Error::other`, `with_root_certificates`, `with_no_client_auth`, then `alpn_protocols = vec![b"http/1.1".to_vec()]`). `Connector::new` wraps its result in `TlsConnector::from(Arc::new(...))`. In the `tests` module, rename the existing Linux connector-builds test to `a_tls_connector_builds_with_the_aws_lc_rs_provider` and add three `#[cfg(target_os = "linux")]` tests for the behavior bullets above (names such as `the_tls_client_prefers_post_quantum_key_exchange`, `the_tls_client_keeps_tls12_and_tls13_suites`, `the_tls_client_pins_alpn_to_http_1_1`). Use `SupportedCipherSuite::version()`; if that accessor's shape differs in the locked rustls, read it from the registry source (`~/.cargo/registry/src/*/rustls-0.23.*/src/suites.rs`) rather than guessing. Run `cargo test --lib launcher::egress::upstream` and record that the post-quantum test fails while the old backend is still configured.

2. Switch the provider, per owner decision. In upstream.rs the provider becomes `rustls::crypto::aws_lc_rs::default_provider()`, still passed explicitly through `builder_with_provider` (keep the explicit-provider style; do NOT install or rely on a process-global default provider). Rewrite the `Connector::new` doc comment (lines 64-67) so it names the aws-lc-rs provider with X25519MLKEM768 offered first, the webpki roots and the `http/1.1` ALPN pin (keep the RESEARCH Pitfall 5 reason). In Cargo.toml:155-156 set rustls features to `aws_lc_rs`, `prefer-post-quantum`, `std`, `tls12`, `logging` and tokio-rustls features to `aws_lc_rs`, `tls12`, `logging`, keeping `default-features = false` on both (discretion choice above). Use the underscore spelling `aws_lc_rs`. Leave webpki-roots untouched and keep all three TLS crates in the Linux-only table.

3. Resolve the lock once without `--locked` (`cargo build`), which adds aws-lc-rs, aws-lc-sys and their build deps and drops ring. Inspect `git diff Cargo.lock`: only additions, the ring removal and (if aws-lc-sys requires it) a bump of a shared build dep such as `cc` are acceptable; rustls must still be 0.23.47 in this task and notify-types 2.2.0. Every added entry must come from the crates.io registry source with a checksum. Record the `[[package]]` count after resolution (HEAD: 342) and the highest declared rust-version among the newly added packages (`cargo metadata --format-version 1 --locked` with jq over `.packages[] | {name, version, rust_version}`).

4. Rewrite the Cargo.toml rationale (lines 118-148 and the table comment 152-154), per owner decision. The rustls bullet: TLS to api.anthropic.com through the aws-lc-rs provider, named explicitly together with `prefer-post-quantum` so X25519MLKEM768 stays the first key-exchange group with default features off. In the "Declined" sentence, replace the aws-lc-rs entry with the ring backend: rustls deprecated it in 0.23.48 (PR rustls/rustls#3487), and rustls offers X25519MLKEM768 only through aws-lc-rs (confirm in the registry source that rustls' `src/crypto/ring/mod.rs` has no MLKEM group before writing that clause). Remove both sentences that say the ring backend is chosen in place of the default provider and the declined-alternatives remark that calls aws-lc-rs the heavier build. Keep the historical 28.1 graph-cost sentence and add the switch's own measured delta from step 3 (package count before/after, highest rust-version among the added packages). Rewrite the C-build paragraph: aws-lc-sys builds AWS-LC's C/asm sources (state whether CMake is needed per step 5b), so a C compiler is a build requirement on Linux only; the Linux-only table keeps AWS-LC out of the macOS/Windows cross-target-check graphs (proved by step 5a), and the ubuntu runner's missing macOS SDK and mingw (measured for the earlier C-building backend) are why it must stay that way. `cargo install` users on macOS and Windows still need no C compiler. Write only measured claims, in the file's existing comment style.

5. Feasibility gates, BEFORE committing:
   a. Target exclusion: run the `cargo tree` gates in acceptance_criteria for the three cross targets and for x86_64-unknown-linux-gnu.
   b. CMake probe (the pre-tag container has no cmake): `cargo clean -p aws-lc-sys`, then `CMAKE=/bin/false cargo build --locked`. The `cmake` crate honors `CMAKE`, so success means the default aws-lc-sys build on Linux x86_64 uses its cc builder and needs no CMake. Failure means CMake is required, and Task 2 adds it to both the Dockerfile and release.yml. Record which one happened, with the relevant build-log lines.
   c. MSRV: `cargo +1.89.0 check --locked --all-targets` (what the release.yml msrv job runs). If an aws-lc package fails on 1.89, pin the newest aws-lc-rs / aws-lc-sys whose rust-version is at most 1.89 with `cargo update -p <pkg> --precise <ver>` and re-run.

   STOP CONDITION (owner-mandated). If any of these holds, run `git restore Cargo.toml Cargo.lock src/launcher/egress/upstream.rs`, make NO commit, write the SUMMARY with status STOPPED and the evidence, and return without doing Tasks 2-3:
   (i) an aws-lc package appears in any of the three cross-target graphs and the existing Linux-only table cannot keep it out;
   (ii) the Linux aws-lc-sys build needs more than a stock ubuntu-24.04 apt package (cmake is fine): for example a source-built toolchain, Go, NASM on Linux, libclang/bindgen, or restructuring the egress module's cfg gating or features;
   (iii) no aws-lc-rs / aws-lc-sys version both fits MSRV 1.89 and works with the newest rustls 0.23.x.

6. Targeted tests (the automated verify below). Then commit Cargo.toml, Cargo.lock and src/launcher/egress/upstream.rs as `build(deps): switch the rustls crypto provider from ring to aws-lc-rs`, with a body stating the X25519MLKEM768 preference, the CMake probe result and the measured lock delta, plus the trailers.
  </action>
  <verify>
    <automated>rtk proxy cargo test --locked --lib launcher::egress::upstream && rtk proxy cargo test --locked --test launcher_egress && rtk proxy cargo +1.89.0 check --locked --all-targets</automated>
  </verify>
  <acceptance_criteria>
    - `rtk bypass grep -c 'crypto::ring' src/launcher/egress/upstream.rs` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'crypto::aws_lc_rs::default_provider' src/launcher/egress/upstream.rs` [HEAD=0 EXPECT==1]
    - `rtk bypass grep -c 'X25519MLKEM768' src/launcher/egress/upstream.rs` [HEAD=0 EXPECT>=1]
    - `rtk bypass grep -c 'ring provider' src/launcher/egress/upstream.rs` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'ring_provider' src/launcher/egress/upstream.rs` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'install_default' src/launcher/egress/upstream.rs` [HEAD=0 EXPECT==0 @a4b5c108 GUARD MUTATION: a process-global CryptoProvider install added to upstream.rs] (invariant: explicit provider only)
    - `rtk bypass grep -v '^#' Cargo.toml | rtk bypass grep -c '"ring"'` [HEAD=2 EXPECT==0]
    - `rtk bypass grep -v '^#' Cargo.toml | rtk bypass grep -c '"aws_lc_rs"'` [HEAD=0 EXPECT==2]
    - `rtk bypass grep -v '^#' Cargo.toml | rtk bypass grep -c '"prefer-post-quantum"'` [HEAD=0 EXPECT==1]
    - `rtk bypass grep -c 'rustls/rustls#3487' Cargo.toml` [HEAD=0 EXPECT>=1]
    - `rtk bypass grep -c 'X25519MLKEM768' Cargo.toml` [HEAD=0 EXPECT>=1]
    - `rtk bypass grep -c 'a heavier C build' Cargo.toml` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c '`ring` is named instead' Cargo.toml` [HEAD=2 EXPECT==0]
    - `rtk bypass grep -c 'name = "ring"' Cargo.lock` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'name = "aws-lc-sys"' Cargo.lock` [HEAD=0 EXPECT==1]
    - `rtk bypass grep -c 'name = "aws-lc-rs"' Cargo.lock` [HEAD=0 EXPECT==1]
    - `rtk bypass grep -A1 '^name = "notify-types"$' Cargo.lock | rtk bypass grep -c 'version = "2.2.0"'` [HEAD=1 EXPECT==1 @a4b5c108 GUARD MUTATION: a bare cargo update moving notify-types to 2.3.x] (preservation)
    - Linux graph has AWS-LC and no ring: `rtk bypass cargo tree --locked --target x86_64-unknown-linux-gnu -e normal,build --prefix none | rtk bypass grep -c '^aws-lc-sys '` [HEAD=0 EXPECT>=1] and `… | rtk bypass grep -c '^ring '` [HEAD=2 EXPECT==0]
    - Each of aarch64-apple-darwin, x86_64-apple-darwin, x86_64-pc-windows-gnu: `rtk bypass cargo tree --locked --target <T> -e normal,build --prefix none | rtk bypass grep -c '^aws-lc'` [HEAD=0 EXPECT==0 @a4b5c108 GUARD MUTATION: rustls moved from the Linux-only target table into the plain dependencies table] (invariant, made non-vacuous by the Linux EXPECT>=1 gate above)
    - `cargo test --locked --lib launcher::egress::upstream` reports 5 passed (HEAD: 2), including the PQ, TLS-version and ALPN tests
    - CMake probe result and MSRV check result recorded for the SUMMARY
  </acceptance_criteria>
  <done>The egress client builds on the aws-lc-rs provider with X25519MLKEM768 first, TLS 1.2+1.3 suites and ALPN http/1.1, pinned by unit tests; ring is out of Cargo.lock; AWS-LC is absent from all three cross-target graphs; the MSRV 1.89 check passes; the Cargo.toml rationale is rewritten; one `build(deps)` commit exists (or the STOP path was taken with nothing committed and a STOPPED SUMMARY).</done>
</task>

<task type="auto">
  <name>Task 2: Lift rustls to the newest 0.23.x, re-prove the MSRV floor, and add toolchain parity only if the probe demands it</name>
  <files>Cargo.lock, Cargo.toml, .github/workflows/release.yml, scripts/pre-tag-check.Dockerfile</files>
  <action>
1. Per owner decision, run `cargo update -p rustls`. It must land on the newest 0.23.x (0.23.49 at planning time; take whatever is newest at execution). If cargo cannot select it because a rustls dependency (rustls-webpki, rustls-pki-types) must move too, rerun naming those packages with additional `-p` flags. Never run a bare `cargo update`, and confirm notify-types is still 2.2.0 afterwards (owner hold: 2.3.x needs rustc 1.91).

2. Re-measure the MSRV floor with the command recorded in Cargo.toml:16-17 (`cargo metadata --format-version 1 --locked` piped through jq and `sort -V`). It must still be 1.89.0. If any package now declares more than 1.89, pin the newest version that fits with `cargo update -p <pkg> --precise <ver>` and re-measure. Then run `cargo +1.89.0 check --locked --all-targets` again on the final lock.

3. Look for leftovers: run `cargo build --locked` and read its raw output for unused manifest key or feature warnings. Grep Cargo.toml for any remaining feature that references the ring backend and remove any leftover cargo flags (none is expected). If the step-1 lock change altered a fact the Task 1 Cargo.toml comment states (the package-count delta), update that comment.

4. Toolchain parity, driven by the Task 1 CMake probe:
   - Probe passed (no CMake needed): change neither release.yml nor the Dockerfile. Record "no CI/Dockerfile change needed" in the SUMMARY with the probe evidence: `build-essential` in the Dockerfile and gcc on ubuntu-24.04 runners cover the cc build.
   - Probe failed (CMake needed): add `cmake` to the second `apt-get install` list in scripts/pre-tag-check.Dockerfile, next to `build-essential`, with a one-line comment that aws-lc-sys needs it on Linux. In release.yml add an explicit `sudo apt-get install -y cmake` step to BOTH the `msrv` and `publish` jobs, each with a comment naming the Dockerfile as its pair. This makes the dependency explicit rather than relying on the runner image happening to ship cmake. Do NOT touch the `cross-target-check` job: scripts/pre-tag-check.sh gate 7 refuses to run if that job's Check step, its clippy condition or its Clippy step change, and AWS-LC is not in those graphs anyway. Commit these two files separately as `ci: provide cmake for the aws-lc-sys build in CI and the pre-tag container`.

5. Live TLS proof against the real host, best-effort: `rtk proxy cargo test --locked --test launcher_egress -- --ignored the_tls_upstream_reaches_the_real_inference_host --nocapture`. It sends one request to api.anthropic.com with a bogus token and no user credential, and expects the API's 401. A pass proves the aws-lc-rs handshake, which negotiates X25519MLKEM768 when the server supports it, works with webpki roots against the production host. If the network is unavailable, record "not run: <reason>" without blocking. A TLS, handshake or certificate error is a real failure: fix it, or take the STOP path described in Task 1 (restore and report).

6. Run the targeted tests again, then commit Cargo.lock (plus Cargo.toml only if step 3 changed it) as `build(deps): lift rustls to 0.23.<N>`. The body lists the final versions of rustls, aws-lc-rs and aws-lc-sys, notes that notify-types stays held at 2.2.0, and ends with the trailers.
  </action>
  <verify>
    <automated>rtk proxy cargo +1.89.0 check --locked --all-targets && rtk proxy cargo test --locked --lib launcher::egress::upstream && rtk proxy cargo test --locked --test launcher_egress</automated>
  </verify>
<!-- planner-discipline-allow: cmake -->
  <acceptance_criteria>
    - rustls is at the newest compatible version: `rtk bypass cargo update -p rustls --dry-run 2>&1 | rtk bypass grep -c 'Updating rustls v'` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -A1 '^name = "notify-types"$' Cargo.lock | rtk bypass grep -c 'version = "2.2.0"'` [HEAD=1 EXPECT==1 @a4b5c108 GUARD MUTATION: a bare cargo update moving notify-types to 2.3.x] (preservation)
    - No package declares a rust-version above the 1.89 floor: `rtk bypass cargo metadata --format-version 1 --locked | jq -r '.packages[].rust_version | select(. != null)' | sort -uV | rtk bypass grep -cvE '^1\.([0-9]|[1-7][0-9]|8[0-9])(\.|$)'` [HEAD=0 EXPECT==0 @a4b5c108 GUARD MUTATION: a newly resolved package declaring rust-version 1.90 or later] (the Cargo.toml:16-17 measurement still prints 1.89.0)
    - `rtk bypass grep -c 'name = "ring"' Cargo.lock` [HEAD=1 EXPECT==0] (still)
    - The cross-target graph gates from Task 1 still show 0 for `^aws-lc` on all three targets after the lift
    - CI / container parity, printing 0 when both files name cmake or neither does: `rtk bypass sh -c 'a=$(grep -c cmake scripts/pre-tag-check.Dockerfile); b=$(grep -c cmake .github/workflows/release.yml); [ $((a>0)) -eq $((b>0)) ] && echo 0 || echo 1'` [HEAD=0 EXPECT==0 @a4b5c108 GUARD MUTATION: cmake added to only one of the two files]
    - Only when the Task 1 CMake probe failed: `rtk bypass grep -c cmake scripts/pre-tag-check.Dockerfile` [HEAD=0 EXPECT>=1 @a4b5c108] (when the probe passed, both files stay byte-identical to a4b5c108)
    - `d=$(rtk bypass git diff a4b5c108 -- .github/workflows/release.yml) && printf '%s\n' "$d" | rtk bypass grep -c '^[-+].*--target'` [HEAD=0 EXPECT==0 @a4b5c108 GUARD MUTATION: editing a cross-target-check Check or Clippy line] (a4b5c108 is the planning-time HEAD)
    - Live TLS test result recorded (pass / not run with reason)
  </acceptance_criteria>
  <done>Cargo.lock has rustls at the newest 0.23.x with aws-lc-rs/aws-lc-sys, notify-types 2.2.0, floor 1.89.0, MSRV check green; CI and the pre-tag Dockerfile stay in step (unchanged, or both providing cmake); the live TLS result is recorded; `build(deps)` (and, only if needed, `ci`) commits exist.</done>
</task>

<task type="auto">
  <name>Task 3: Docs name aws-lc-rs, then the full suite and clippy once for the plan</name>
  <files>docs/DEVELOPMENT.md, docs/GETTING-STARTED.md, tests/launcher_egress.rs, .planning/codebase/STACK.md</files>
  <action>
1. docs/DEVELOPMENT.md:18-19: the Linux C-compiler prerequisite now says the Linux-only TLS egress dependencies pull in aws-lc-rs, whose aws-lc-sys builds AWS-LC's C/asm sources. Mention CMake only if Task 1's probe showed it is needed. Keep "macOS and Windows builds need no C compiler." Line 55's dependency list needs no change unless it names the old backend.

2. docs/GETTING-STARTED.md:14 (prerequisite table row): name rustls with the aws-lc-rs provider (AWS-LC C/asm build); add CMake only if the probe required it. Keep the macOS/Windows clause.

3. tests/launcher_egress.rs:964: the live test's doc comment lists the provider. Name aws-lc-rs with post-quantum key exchange, then the webpki roots and ALPN `http/1.1`. Change only the comment, no test logic.

4. .planning/codebase/STACK.md: line 61 (the rustls/tokio-rustls feature lists) gets the new lists (`aws_lc_rs`, `prefer-post-quantum`, `std`, `tls12`, `logging`; tokio-rustls `aws_lc_rs`, `tls12`, `logging`). Line 69 (the C-build note) names aws-lc-sys, which builds AWS-LC with `cc` (plus CMake only if required), still Linux-only. Line 107 (the Rust prerequisite line) names aws-lc-rs as the reason a C compiler is needed on Linux.

5. Search once more for stale mentions: `rtk bypass grep -rn -i 'ring' --include=*.md --include=*.rs --include=*.toml --include=*.yml README.md AGENTS.md docs src tests scripts .github .planning/codebase Cargo.toml`. Filter out words that merely contain the substring (string, during, bring, ring buffer); the driver output ring in src/ui is unrelated. Any remaining reference to the TLS backend outside the intentional historical clause in Cargo.toml gets fixed here.

6. Full gates, once for the plan: `rtk proxy cargo test --locked --no-fail-fast` (no pipes; read every raw `test result:` line and total passed/failed/ignored) and `rtk proxy cargo clippy --locked --all-targets -- -D warnings`. Fix anything this change caused. If a failure predates the change, prove it (for example, the same test failing in a scratch worktree of a4b5c108 at `.claude/worktrees/agent-<hex>`, removed afterwards) and report it.

7. Commit the four files as `docs: name aws-lc-rs as the Linux TLS provider`, path-scoped, with the trailers.

8. SUMMARY (`.planning/quick/261212-kny-switch-rustls-crypto-provider-from-ring-/261212-kny-SUMMARY.md`) must report: the final versions of rustls, aws-lc-rs and aws-lc-sys (from Cargo.lock); the Cargo.lock package count before and after; the CMake probe result; the MSRV floor and the `cargo +1.89.0 check` result; the cross-target `cargo tree` results; CI/Dockerfile changes (or "none" plus the evidence); the live TLS test result; the full-suite counts (passed/failed/ignored) and the clippy result; every commit sha. It must also say that the orchestrator still owes `./scripts/pre-tag-check.sh --container v2.7.0`, where gate 1 may legitimately fail and gates 2 (MSRV) and 7 (cross-target) matter.
  </action>
  <verify>
    <automated>rtk proxy cargo test --locked --no-fail-fast && rtk proxy cargo clippy --locked --all-targets -- -D warnings</automated>
  </verify>
  <acceptance_criteria>
    - `rtk bypass grep -c 'pull in `ring`' docs/DEVELOPMENT.md` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'aws-lc' docs/DEVELOPMENT.md` [HEAD=0 EXPECT>=1]
    - `rtk bypass grep -c 'with the `ring` provider' docs/GETTING-STARTED.md` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'aws-lc' docs/GETTING-STARTED.md` [HEAD=0 EXPECT>=1]
    - `rtk bypass grep -c 'ring provider' tests/launcher_egress.rs` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'features `ring`' .planning/codebase/STACK.md` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'for `ring` on Linux' .planning/codebase/STACK.md` [HEAD=1 EXPECT==0]
    - `rtk bypass grep -c 'aws_lc_rs' .planning/codebase/STACK.md` [HEAD=0 EXPECT>=1]
    - Full suite: 0 failed across every `test result:` line; clippy exits 0
    - `git status --porcelain` empty at the end (apart from the SUMMARY the workflow commits)
  </acceptance_criteria>
  <done>Docs, the live-test comment and STACK.md name aws-lc-rs; the full test suite and clippy `-D warnings` pass; a `docs` commit exists; the SUMMARY carries versions, probe/MSRV/target results, CI changes, test/clippy counts and commit shas.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| launcher egress → api.anthropic.com | The re-originated inference request carries the real run token over the public internet; TLS is the only protection |
| crates.io → build | New crates (aws-lc-rs, aws-lc-sys and build deps) enter the graph; aws-lc-sys's build script runs a C compiler on the build host |
| repo → CI / pre-tag container | Toolchain assumptions must hold identically in release.yml and scripts/pre-tag-check.Dockerfile or a publish breaks |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-kny-01 | Spoofing | src/launcher/egress/upstream.rs `tls_client_config` | high | mitigate | The provider swap keeps webpki roots, `with_root_certificates`, `with_safe_default_protocol_versions` and no custom verifier; the explicit `builder_with_provider` replaces any process-global default. Unit tests pin ALPN, TLS 1.2+1.3 suites and PQ order; the live test proves certificate validation against the real host |
| T-kny-02 | Information Disclosure | egress TLS key exchange (harvest-now, decrypt-later of the run token and prompts) | medium | mitigate | `prefer-post-quantum` named explicitly in Cargo.toml; the unit test asserts X25519MLKEM768 is `kx_groups[0]`, so dropping the feature (which would demote it to last) goes red |
| T-kny-03 | Denial of Service | release pipeline (msrv / publish jobs, pre-tag container, cross-target-check) | medium | mitigate | CMake probe with `CMAKE=/bin/false`, local `cargo +1.89.0 check --locked --all-targets`, per-target `cargo tree` exclusion gates, Dockerfile/release.yml parity rule, the owner STOP condition, and the orchestrator's container run afterwards |
| T-kny-04 | Tampering | Cargo.lock resolution (non-MSRV-aware resolver, notify-types hold) | low | mitigate | No bare `cargo update`; only `-p rustls` (plus named deps if forced); floor re-measured with cargo metadata; notify-types 2.2.0 preservation gate |
| T-kny-SC | Tampering | cargo installs (aws-lc-rs, aws-lc-sys, build deps) | high | mitigate | No crate is typed into our manifest: the names are fixed by rustls'/tokio-rustls' own `aws_lc_rs` feature (no slopsquatting vector); repository github.com/aws/aws-lc-rs verified via `cargo info` at planning time; every new Cargo.lock entry must be crates.io-sourced with a checksum; `--locked` on every run after the single resolution. No [ASSUMED]/[SUS] package, so no blocking checkpoint |
</threat_model>

<verification>
- `rtk proxy cargo test --locked --lib launcher::egress::upstream`: 5 tests pass (PQ first, TLS 1.2+1.3 suites, ALPN, connector builds, production upstream).
- `rtk proxy cargo test --locked --test launcher_egress` passes; the live ignored test passes or is recorded as not run.
- `rtk proxy cargo +1.89.0 check --locked --all-targets` passes; floor measurement prints 1.89.0.
- AWS-LC is absent from the three cross-target graphs and present in the Linux graph; ring is absent everywhere.
- `rtk proxy cargo test --locked --no-fail-fast`: 0 failed. `rtk proxy cargo clippy --locked --all-targets -- -D warnings` exits 0.
- Not in this plan: `./scripts/pre-tag-check.sh --container v2.7.0` (run by the orchestrator afterwards).
</verification>

<success_criteria>
- rustls on aws-lc-rs with X25519MLKEM768 preferred, explicit provider at the single call site, ring gone.
- rustls at the newest 0.23.x; notify-types 2.2.0; MSRV floor 1.89.0 intact.
- Cross-target matrix unaffected; CI and the pre-tag Dockerfile in step.
- Rationale and docs rewritten; full suite and clippy green; path-scoped conventional commits with the required trailers; clean `git status`.
- Or: the owner STOP path taken with nothing committed and a STOPPED SUMMARY explaining which release target blocked and why.
</success_criteria>

<output>
Create `.planning/quick/261212-kny-switch-rustls-crypto-provider-from-ring-/261212-kny-SUMMARY.md` when done
</output>
