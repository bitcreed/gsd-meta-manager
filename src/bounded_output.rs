//! A read-only external command's stdout, within a wall-clock budget
//! (Phase 25 review WR-02).
//!
//! `std::process::Command::output` waits without a bound. On the background
//! scans that is a hang with no way out: one `git status` stuck on a dead mount
//! or a hanging `core.fsmonitor`, or one `pgrep` that never returns, keeps the
//! blocking closure from ever reporting back, and the scan's in-flight flag is
//! never cleared. [`stdout_within`] runs the command the way `output()` does,
//! but kills it at the deadline and reports `None`.
//!
//! **This module never constructs a command** — the caller builds it, from a
//! file that is on the spawn allowlist (`tests/spawn_seam_guard.rs`), and hands
//! it here to be run. The pattern is the one the Phase 19 remote-protection probe
//! established (spawn, `try_wait` polling, kill at the deadline), with one addition: **stdout is drained on a
//! reader thread while the child runs.** A pipe holds about 64 KiB; a child that
//! writes more than that into an undrained pipe blocks on the write, never
//! exits, and would be killed at the deadline for no fault of its own — a large
//! `git log` or `git status` would read as a timeout.
//!
//! Stdin is null and stderr is discarded (or, for [`stdout_within_with_stderr`],
//! sent to a file the caller owns): the callers read stdout only, and an
//! undrained stderr pipe would be the same deadlock over again.

use std::io::{Read, Seek};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The first `try_wait` poll comes this soon after the spawn; each later one
/// doubles the gap, up to [`MAX_POLL`]. Most reads finish in a few
/// milliseconds, so a fixed coarse interval would add its whole length to every
/// call of a scan that makes dozens of them.
const FIRST_POLL: Duration = Duration::from_millis(1);

/// The widest gap between two `try_wait` polls.
const MAX_POLL: Duration = Duration::from_millis(25);

/// The least time the reader is given to reach end-of-file after the child
/// exits, even when the child exited at the very edge of its budget.
const DRAIN_GRACE: Duration = Duration::from_millis(100);

/// A finished command: its exit status and everything it wrote to stdout.
#[derive(Debug)]
pub struct BoundedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

/// Run `command` to completion within `budget` and return its exit status and
/// stdout.
///
/// `None` when the command could not be spawned, could not be waited on, did
/// not exit within `budget` (it is then killed and reaped), or its stdout did
/// not reach end-of-file within the same budget. A process the command left
/// behind that still holds the stdout pipe open cannot stall the caller: the
/// reader thread is abandoned rather than joined, and ends on its own when that
/// process closes the pipe.
///
/// Blocking; call it from a blocking context (`spawn_blocking`), never from an
/// `async fn`.
pub fn stdout_within(command: &mut Command, budget: Duration) -> Option<BoundedOutput> {
    stdout_within_with_stderr(command, budget, Stdio::null())
}

/// [`stdout_within`] with the child's stderr sent to `stderr` instead of being
/// discarded (28-08: the push step keeps the last line of `git`'s stderr to say
/// WHY a push failed).
///
/// The caller hands in a file, never a pipe: an undrained stderr pipe is the same
/// deadlock this module's header describes for stdout, and a file cannot fill.
pub fn stdout_within_with_stderr(
    command: &mut Command,
    budget: Duration,
    stderr: Stdio,
) -> Option<BoundedOutput> {
    try_stdout_within_with_stderr(command, budget, stderr).ok()
}

/// Why a bounded command produced no [`BoundedOutput`]. The `Option` shapes
/// above fold all of these into `None`; a caller that has to tell the owner what
/// happened (the acknowledge child, Phase 37 WR-02) uses the `try_` shape.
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

/// `Command::output` with a time limit: exit status, stdout and stderr, or the error
/// that a caller can show. Past `budget` the command is killed and the error says so.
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

/// Wait for `child` until `deadline`. `None` when it is still running then; it is not
/// killed, that is the caller's decision.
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

// No in-source tests: a test here would have to build a command, and this file
// is not on the spawn allowlist — that holds for test code too. The behaviour
// is pinned by `tests/bounded_output.rs`, outside the audited `src/` tree.
