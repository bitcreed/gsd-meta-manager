---
phase: quick-261212-kny
plan: 01
subsystem: launcher-egress
tags: [rustls, aws-lc-rs, post-quantum, tls, dependencies]
status: complete
requires: []
provides:
  - "egress TLS client on rustls' aws-lc-rs provider, X25519MLKEM768 first"
affects: [Cargo.toml, Cargo.lock, src/launcher/egress/upstream.rs, docs]
key-files:
  modified:
    - Cargo.toml
    - Cargo.lock
    - src/launcher/egress/upstream.rs
    - tests/launcher_egress.rs
    - docs/DEVELOPMENT.md
    - docs/GETTING-STARTED.md
    - .planning/codebase/STACK.md
decisions:
  - "Keep default-features = false and name prefer-post-quantum explicitly so the PQ-first order is pinned by this manifest"
  - "Extract tls_client_config() so unit tests assert the exact production config"
metrics:
  tasks: 3
actuals:
  tasks: 3
  commits: 3
plan_head_before: 4ba162f0245e9119c2faf6788074432d1073647e
plan_head_after: 41fca1fd
---

# Quick 261212-kny: rustls crypto provider ring -> aws-lc-rs Summary

The launcher egress TLS client now runs on rustls' aws-lc-rs provider (still passed explicitly via `builder_with_provider`, no global default installed), with X25519MLKEM768 as the first key-exchange group, and rustls is lifted from the 0.23.47 hold to 0.23.49.

## Final versions (Cargo.lock)

- rustls 0.23.49 (was 0.23.47)
- aws-lc-rs 1.20.0
- aws-lc-sys 0.48.0
- tokio-rustls 0.26.6, notify-types 2.2.0 (held)

## Commits

- e16f8f40 build(deps): switch the rustls crypto provider from ring to aws-lc-rs
- 4235d7d3 build(deps): lift rustls to 0.23.49
- 41fca1fd docs: name aws-lc-rs as the Linux TLS provider

## Measurements

- Lock package count: 342 -> 348 (aws-lc-rs, aws-lc-sys, cmake, dunce, jobserver, pkg-config). Highest rust-version among them 1.85 (jobserver). Every new entry is crates.io-sourced with a checksum.
- CMake probe: `CMAKE=/bin/false cargo build --locked` after `cargo clean -p aws-lc-sys` succeeded; build log says "Building with: CC". No CMake needed, only a C compiler.
- MSRV: floor re-measured 1.89.0 before and after the lift; `cargo +1.89.0 check --locked --all-targets` passes on the final lock (the only output is two pre-existing unused-Result warnings in lib test).
- Cross-target `cargo tree --locked --target T -e normal,build`: aarch64-apple-darwin, x86_64-apple-darwin, x86_64-pc-windows-gnu all show 0 `aws-lc*` and 0 `ring`; x86_64-unknown-linux-gnu shows aws-lc-rs, aws-lc-sys, 0 ring. `cargo check --locked --target T --all-targets` passes for all three cross targets.
- CI / Dockerfile: no change (probe passed, so no cmake; `build-essential` and ubuntu-24.04 gcc cover the cc build). `.github/workflows/release.yml` and `scripts/pre-tag-check.Dockerfile` are byte-identical to the base.
- Live TLS test (`the_tls_upstream_reaches_the_real_inference_host --ignored`): passed against api.anthropic.com (aws-lc-rs handshake, webpki roots, 401 from the API).
- Unit tests: `launcher::egress::upstream` 5 passed (was 2): PQ-first, TLS 1.2 + 1.3 suites, ALPN http/1.1, connector builds, production upstream. RED observed first: the PQ test failed on the ring backend (first group X25519).
- Full suite `cargo test --locked --no-fail-fast`: 5121 passed, 0 failed, 19 ignored across 69 result lines (exit 0). `cargo clippy --locked --all-targets -- -D warnings`: exit 0.

## Deviations from Plan

**1. [Rule 1 - plan assumption false] ring cannot be removed from Cargo.lock**
- Found during: Task 1, lock inspection.
- Issue: the plan's gate `grep -c 'name = "ring"' Cargo.lock == 0` is unachievable. Cargo keeps an inert `ring` entry (listed under rustls-webpki's dependencies). A scratch crate depending only on rustls with `aws_lc_rs` locks it too, and it survives the rustls 0.23.49 lift. `cargo tree --target all -i ring` prints nothing and the build never compiles ring, so the substantive goal (no ring in any dependency graph) holds.
- Fix: Cargo.toml's rationale states this measured fact instead of claiming ring is gone from the lock. Gate count is 1, not 0.
- Not a STOP condition: none of (i)-(iii) tripped.

**2. Lock package count is 348, not a pure delta**
- ring's entry stays, so the count is 342 + 6 new = 348.

No threat flags: no new endpoints or trust boundaries beyond the planned crate additions.

## Orchestrator follow-up

`./scripts/pre-tag-check.sh --container v2.7.0` is still owed (not run here). Gate 1 may legitimately fail (tag/version state); gates 2 (MSRV) and 7 (cross-target) matter most, and the container's `build-essential` must build aws-lc-sys with gcc (verified locally with CMake disabled).

## Self-Check: PASSED

Commits e16f8f40, 4235d7d3, 41fca1fd exist on the branch; all modified files present; `git status` clean apart from this SUMMARY.
