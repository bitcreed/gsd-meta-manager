// `anyhow` everywhere; typed only for the run lock's refusal, which a launcher matches on.

use std::fmt;

/// Why the run lock could not be taken. The kernel's `flock` enforces it; these only describe the
/// refusal, naming the holding run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// Read from the lock file, advisory only: editing it changes the message, never grants a
    /// second lock.
    HeldBy {
        run_id: String,
        /// The holding driver's process group id — the teardown handle.
        pgid: u32,
        /// When the holder acquired the lock, RFC3339.
        started_at: String,
    },
    /// Held, but the record is absent or unparsable. Never read as not held: the holder writes it
    /// after winning the lock, so that would start a second run.
    HeldByUnknownRun,
    /// A real I/O fault, distinct from contention because the two call for opposite responses.
    Unavailable { detail: String },
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HeldBy {
                run_id,
                pgid,
                started_at,
            } => write!(
                f,
                "another run is already driving this project: run `{run_id}` \
                 (process group {pgid}, started {started_at}). \
                 Only one driver may run against a project at a time (CTRL-05)"
            ),
            Self::HeldByUnknownRun => write!(
                f,
                "another run is already driving this project, but its lock record \
                 could not be read, so the holding run id is unknown. \
                 The lock is held; this is not a reason to start a second run (CTRL-05)"
            ),
            Self::Unavailable { detail } => {
                write!(f, "the run lock could not be taken: {detail}")
            }
        }
    }
}

impl std::error::Error for LockError {}
