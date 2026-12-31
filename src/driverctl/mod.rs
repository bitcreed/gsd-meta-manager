//! The single writer of a run's `state.json`, `LOG.md` and `DIRECTION.md` frontmatter. Synchronous:
//! never call it from an `async fn`.
//! Gap rounds come only from `gaps_found` writes on disk, never the driver's own account.
//! `fm_status` is deliberately not `VerificationStatus::from_raw`. Every request is validated
//! before anything is written.
//! An embedding launcher must seed the `Agent|Task` hook with `"onFailure": "block"`, bind
//! `/dev/null` over both lock files in bwrap, and hold the run lock across `fresh-exit` relaunches.
//! Read live `control` from the DIRECTION body and status from `read_driver_run`, not the
//! frontmatter.

pub mod counters;
pub mod log;
pub mod protocol;
pub mod scan;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod serve;
pub mod stop_guard;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod store;
