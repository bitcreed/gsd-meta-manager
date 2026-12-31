//! The pure readers and classifiers of the driver, plus the Unix process-group signal and run lock.
//! Nothing here runs an agent; only `crate::launcher` starts one.

// Outside the `#[cfg(unix)]` block: the portable helpers compile everywhere, and the
// `renameat2(RENAME_EXCHANGE)` functions are gated inside.
pub mod direction;
// Pure body readers, so it compiles everywhere.
pub mod steer;
// Pure (no file, process or clock), so not gated: a non-Unix build still type-checks it.
pub mod router;
// Pure for the same reason, so not gated.
pub mod rate_limit;
// A process-group signal and a `flock` have no portable form.
#[cfg(unix)]
pub mod kill;
#[cfg(unix)]
pub mod lock;
