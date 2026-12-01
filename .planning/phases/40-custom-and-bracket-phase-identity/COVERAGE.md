# Phase 40 — API Coverage Declaration

No external API integration: phase 40 changes in-crate phase-identity parsing; "consume the API" in its plans names the internal IdentityContext Rust API.

## Why the detector fired

The `api-coverage.verify-pre` gate reported one signal, `consumes` + `api`. It comes from plan
prose such as 40-01's "the final `IdentityContext` API (names and signatures) that 40-02..07
consume" and 40-04's "it consumes the API 40-01..40-03 built". Both name the crate-private
`src/state_reader/phase_identity.rs` interface one plan builds and later plans call. Phase 40
reads gsd-core's on-disk planning files and compares against the locally installed
`gsd-tools.cjs` oracle; it calls no network service, SDK or third-party API.

Inferred decision (unattended `/gsd-verify-work 40`, 2026-12-01): recorded as a declaration
rather than a matrix, per `gsd-core/references/api-coverage.md` § "Declaring no external API
integration".
