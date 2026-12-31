//! Runs a read-only command within a wall-clock budget, so a hung `git` or `pgrep` cannot stall a
//! scan. Stdout is drained while the child runs: a full pipe (about 64 KiB) would block it.
//! Never constructs a command: the caller does, in a file on the spawn allowlist
//! (`tests/spawn_seam_guard.rs`).

use std::io::{Read, Seek};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The gap doubles up to [`MAX_POLL`]: most reads finish in milliseconds, so a fixed coarse
/// interval would slow every call of a scan.
const FIRST_POLL: Duration = Duration::from_millis(1);

const MAX_POLL: Duration = Duration::from_millis(25);

/// Least time for the reader to reach end-of-file, even when the child exited at the edge of its
/// budget.
const DRAIN_GRACE: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub struct BoundedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

/// `None` on a spawn or wait failure, or when exit or stdout's end does not come within `budget`
/// (the child is killed). A leftover process holding the pipe cannot stall the caller. Blocking.
pub fn stdout_within(command: &mut Command, budget: Duration) -> Option<BoundedOutput> {
    stdout_within_with_stderr(command, budget, Stdio::null())
}

/// `stderr` is a file, never a pipe: an undrained pipe would deadlock, and a file cannot fill.
pub fn stdout_within_with_stderr(
    command: &mut Command,
    budget: Duration,
    stderr: Stdio,
) -> Option<BoundedOutput> {
    try_stdout_within_with_stderr(command, budget, stderr).ok()
}

/// For callers that must say why; the `Option` shapes fold all of these into `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundedFailure {
    /// The command could not be started (a missing program, a bad working
    /// directory, no permission, no process slots).
    Spawn(std::io::ErrorKind),
    /// The command, or the end of its stdout, did not arrive within the budget.
    TimedOut,
    /// Waiting for the command, or reading its stdout, failed.
    Io(std::io::ErrorKind),
    /// The caller's stderr sink (a temporary file) could not be created.
    Sink(std::io::ErrorKind),
}

pub fn try_stdout_within_with_stderr(
    command: &mut Command,
    budget: Duration,
    stderr: Stdio,
) -> Result<BoundedOutput, BoundedFailure> {
    let deadline = Instant::now() + budget;
    let child = spawn(command, stderr).map_err(|err| BoundedFailure::Spawn(err.kind()))?;
    finish(child, deadline, budget)
}

/// `Command::output` with a time limit: past `budget` the command is killed and the error says so.
pub fn output_within(command: &mut Command, budget: Duration) -> std::io::Result<Output> {
    let deadline = Instant::now() + budget;
    let mut log = tempfile::tempfile()?;
    let child = spawn(command, Stdio::from(log.try_clone()?))?;
    let BoundedOutput { status, stdout } =
        finish(child, deadline, budget).map_err(|failure| match failure {
            BoundedFailure::TimedOut => std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("no answer within {} s", budget.as_secs_f32()),
            ),
            BoundedFailure::Spawn(kind) | BoundedFailure::Io(kind) | BoundedFailure::Sink(kind) => {
                kind.into()
            }
        })?;
    let mut stderr = Vec::new();
    log.rewind()?;
    log.read_to_end(&mut stderr)?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn spawn(command: &mut Command, stderr: Stdio) -> std::io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
}

/// `None` when still running at `deadline`; killing it is the caller's decision.
pub(crate) fn wait_until(
    child: &mut Child,
    deadline: Instant,
) -> std::io::Result<Option<ExitStatus>> {
    let mut gap = FIRST_POLL;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        std::thread::sleep(gap.min(deadline - now));
        gap = (gap * 2).min(MAX_POLL);
    }
}

fn finish(
    mut child: Child,
    deadline: Instant,
    budget: Duration,
) -> Result<BoundedOutput, BoundedFailure> {
    let (sender, receiver) = mpsc::channel();
    if let Some(mut pipe) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = pipe.read_to_end(&mut bytes).map(|_| bytes);
            // The receiver is gone when the caller already gave up; nothing to do.
            let _ = sender.send(read);
        });
    } else {
        let _ = sender.send(Ok(Vec::new()));
    }

    let status = match wait_until(&mut child, deadline) {
        Ok(Some(status)) => status,
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            tracing::warn!(
                budget_ms = u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
                "an external read exceeded its budget and was stopped"
            );
            return Err(BoundedFailure::TimedOut);
        }
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BoundedFailure::Io(err.kind()));
        }
    };

    // A child that exited just inside the deadline still gets a moment for its
    // last bytes to reach the reader.
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .max(DRAIN_GRACE);
    let stdout = receiver
        .recv_timeout(remaining)
        .map_err(|_| BoundedFailure::TimedOut)?
        .map_err(|err| BoundedFailure::Io(err.kind()))?;
    Ok(BoundedOutput { status, stdout })
}

// No in-source tests: they would build a command, and this file is not on the spawn allowlist. See
// `tests/bounded_output.rs`.
