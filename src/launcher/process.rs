//! The one launcher spawn file (Phase 28; RESEARCH §6, LNCH-08).
//!
//! Every process the launcher starts is built here: `systemd-run` (which runs
//! `bwrap`, which runs the agent), `systemctl`, the host probes, `git` for the push
//! mirror and the landings, `gh`, and `claude setup-token`. That is why the spawn
//! allowlist (`tests/spawn_seam_guard.rs`) carries ONE entry for the launcher: a
//! spawn site nobody had to think about is how an agent comes to be launched
//! outside its sandbox. The agent is reached only through `bwrap` (or, in 28-04,
//! the explicit degraded spawn).
//!
//! Ten shapes, counting the piped sibling of the first ([`spawn_launch_child_piped`]):
//!
//! * [`spawn_launch_child`], the long-lived driver child: a process-group leader
//!   with stdin `/dev/null` (no TTY, no `tmux`), stdout and stderr into ONE pipe
//!   whose reader redacts each whole line on its way to a file (SAFE-04), and
//!   EXACTLY the environment it is given.
//! * [`run_bounded`], a short host command whose stdout is read within a budget
//!   ([`crate::bounded_output::stdout_within`]).
//! * [`respawn_detached`], this binary again as the detached launcher (D-04).
//! * [`run_interactive`], a host command that talks to the user's terminal
//!   (`claude setup-token`, 28-06).
//! * [`run_bounded_with_stderr`], [`run_bounded`] that also keeps the last line of
//!   the command's stderr (the push step's `git` and `gh`, 28-08).
//! * [`spawn_bridged_child`], the driver as the in-sandbox bridge's child
//!   (28.1-05): environment and stdio inherited, so it is bwrap's own.
//! * [`run_capped`], a host command whose stdout is read only up to a byte and a
//!   line cap, after which the child is killed and reaped (klf: the merge diff).
//! * [`run_to_file`], a host command whose stdout goes straight into a file the
//!   caller opened, never through this process's memory (klf: the full diff).
//! * [`run_undisturbed`], a host command that must not be cut off half-way: neither the
//!   terminal's signals nor a time limit end it (the fast-forward of the user's checkout).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use crate::bounded_output::{
    stdout_within, try_stdout_within_with_stderr, wait_until, BoundedFailure, BoundedOutput,
};
use crate::journal::redact::{redact, redact_value};

/// A stream-json line longer than this is skipped when looking for the result, and is
/// never copied into the capture file ([`pump_redacted`]). One constant for both
/// sides, so the pump never writes a line the reader would have to skip.
pub(crate) const MAX_STREAM_LINE: u64 = 4 * 1024 * 1024;

/// What replaces a master output line longer than [`MAX_STREAM_LINE`]: a fixed note,
/// never a fragment of the line (the 31-08 / WR-05 rule, see [`last_line_of_tail`]).
const OVERLONG_STREAM_NOTE: &str =
    "(a line of the master's output was too long to keep and is not shown)";

/// How long the launcher waits, after the scope or group is stopped, for the capture
/// pump to see EOF. `[inferred — 2026-10-29]`: a leftover process that still holds the
/// pipe must not hang the launcher; on timeout it proceeds with what is on disk.
pub(crate) const CAPTURE_FINISH_BUDGET: Duration = Duration::from_secs(5);

/// The launch child's capture pump (SAFE-04): lets the launcher wait until every byte
/// the child wrote has been redacted and written.
pub struct CaptureHandle {
    done: mpsc::Receiver<()>,
}

impl CaptureHandle {
    /// Wait up to `budget` for the pump to reach EOF and flush. `true` when it did.
    /// On `false` the pump is left to finish by itself and the caller reads what is on
    /// disk.
    pub fn finish(self, budget: Duration) -> bool {
        // A disconnect (the pump thread ended or panicked) is as final as a message.
        !matches!(
            self.done.recv_timeout(budget),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }
}

/// Start the driver command `argv` in `cwd`, headless.
///
/// * The environment is cleared and then set to `env`: the full child
///   environment is decided by the pure [`super::sandbox::child_env`], so the
///   scrub is golden-testable rather than a loop around a command builder.
///   `[inferred — audit]`: this deviates from the `env_remove` approach of
///   the retired in-process executor, which removed keys from an inherited
///   environment.
/// * `stdin` is `/dev/null` and `stdout`/`stderr` are the write end of one pipe
///   (LNCH-08). A pump thread reads it a whole line at a time, redacts each line
///   with the SAFE-04 table ([`pump_redacted`]) and appends it to `out`, so a
///   credential-shaped token the master prints never reaches the file, even when it
///   arrives split across two writes. Wait for the pump with
///   [`CaptureHandle::finish`] before reading `out`.
/// * `process_group(0)` makes the child a group leader, so the launcher can
///   signal the whole group (and `die-with-parent` is not the only defence).
///
/// With `PATH` in `env`, the program lookup uses the child's `PATH`.
///
/// `[inferred — 2026-10-29]`: if the launcher dies, the pipe's reader goes with it and
/// the (degraded) child's next write fails. That is acceptable: with no launcher no
/// one enforces the caps, and the child is stopped by its group or scope.
pub fn spawn_launch_child(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    cwd: &Path,
    out: File,
) -> std::io::Result<(Child, CaptureHandle)> {
    let (child, capture) = spawn_with(argv, env, cwd, out, Stdio::null())?;
    Ok((child, capture))
}

/// [`spawn_launch_child`] with a PIPED stdin (quick 261103-gt1): the one-off agent
/// reads its messages from it. Everything else is identical.
///
/// The pipe reaches the agent because `systemd-run --scope`, `bwrap` and the bridge's
/// [`spawn_bridged_child`] all inherit stdin, and the bridge never reads it. The write
/// end is owned by a `launch-input` thread fed through a channel ([`ChildInput`]), so a
/// full pipe (a prompt larger than the 64 KiB pipe buffer) can never block the caller's
/// wait loop or its wall clock.
pub fn spawn_launch_child_piped(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    cwd: &Path,
    out: File,
) -> std::io::Result<(Child, CaptureHandle, ChildInput)> {
    let (mut child, capture) = spawn_with(argv, env, cwd, out, Stdio::piped())?;
    let stdin = child.stdin.take().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "the child has no stdin pipe",
        )
    })?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let broken = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&broken);
    std::thread::Builder::new()
        .name("launch-input".to_owned())
        .spawn(move || {
            let mut stdin = stdin;
            for line in rx {
                if flag.load(Ordering::SeqCst) {
                    // Drain without writing after a write error.
                    continue;
                }
                if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            // The sender is gone: dropping `stdin` here is the EOF.
        })?;
    Ok((
        child,
        capture,
        ChildInput {
            tx: Some(tx),
            broken,
        },
    ))
}

/// The write end of a one-off agent's stdin, owned by a writer thread.
pub struct ChildInput {
    tx: Option<mpsc::Sender<Vec<u8>>>,
    broken: Arc<AtomicBool>,
}

/// The agent's input is closed or broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputClosed;

impl ChildInput {
    /// Queue one whole line (the caller includes the newline).
    pub fn send(&self, line: Vec<u8>) -> Result<(), InputClosed> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(InputClosed);
        }
        match &self.tx {
            Some(tx) => tx.send(line).map_err(|_| InputClosed),
            None => Err(InputClosed),
        }
    }

    /// Close the input: the writer thread drops the pipe (EOF) after the queued writes.
    pub fn close(&mut self) {
        self.tx = None;
    }

    /// Still accepting lines.
    pub fn is_open(&self) -> bool {
        self.tx.is_some() && !self.broken.load(Ordering::SeqCst)
    }
}

fn spawn_with(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    cwd: &Path,
    out: File,
    stdin: Stdio,
) -> std::io::Result<(Child, CaptureHandle)> {
    let (program, args) = argv.split_first().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "an empty command line")
    })?;
    let (reader, writer) = std::io::pipe()?;
    let err = writer.try_clone()?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(env)
        .current_dir(cwd)
        .stdin(stdin)
        .stdout(writer)
        .stderr(err)
        .process_group(0);
    let spawned = cmd.spawn();
    // The command owns the parent's copies of the write end. Drop them now, or the
    // pump never sees EOF.
    drop(cmd);
    let child = spawned?;

    let (tx, done) = mpsc::channel();
    std::thread::Builder::new()
        .name("launch-capture".to_owned())
        .spawn(move || {
            pump_redacted(BufReader::new(reader), out);
            let _ = tx.send(());
        })?;
    Ok((child, CaptureHandle { done }))
}

/// Copy `input` to `out` one whole line at a time, redacting each line (SAFE-04).
///
/// * Only COMPLETE lines (and the final unterminated one at EOF) reach the redactor,
///   which is what reassembles a token the child split across two writes (the
///   31-08 / WR-05 rule from [`last_line_of_tail`]).
/// * A line that parses as JSON is redacted by tree walk ([`redact_value`], which
///   cannot produce invalid JSON, so the outcome reader sees the same `result`,
///   `rate_limit_event` and OAuth-revoked marker). No string leaf is truncated.
/// * Any other line is redacted as text.
/// * A line over [`MAX_STREAM_LINE`] is discarded through its next `\n` and
///   [`OVERLONG_STREAM_NOTE`] is written in its place, never a fragment.
/// * After a write error the pump keeps reading and discarding until EOF, so the
///   child never blocks on a full pipe or gets `EPIPE` `[inferred — 2026-10-29]`.
fn pump_redacted<R: BufRead, W: Write>(mut input: R, mut out: W) {
    let mut line = Vec::new();
    let mut writable = true;
    loop {
        line.clear();
        let Ok(read) = input
            .by_ref()
            .take(MAX_STREAM_LINE)
            .read_until(b'\n', &mut line)
        else {
            break;
        };
        if read == 0 {
            break;
        }
        let rendered = if !line.ends_with(b"\n") && read as u64 >= MAX_STREAM_LINE {
            discard_through_newline(&mut input);
            OVERLONG_STREAM_NOTE.to_owned()
        } else {
            let body = line.strip_suffix(b"\n").unwrap_or(&line);
            redact_line(body)
        };
        if writable && write_line(&mut out, &rendered).is_err() {
            writable = false;
        }
    }
    if writable {
        let _ = out.flush();
    }
}

/// One whole line, without its terminator, redacted: as a JSON tree if it parses as
/// JSON, else as text.
fn redact_line(body: &[u8]) -> String {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(mut value) => {
            redact_value(&mut value);
            serde_json::to_string(&value).unwrap_or_else(|_| redact(&String::from_utf8_lossy(body)))
        }
        Err(_) => redact(&String::from_utf8_lossy(body)),
    }
}

fn write_line<W: Write>(out: &mut W, line: &str) -> std::io::Result<()> {
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")
}

/// Read and drop bytes up to and including the next `\n` (or EOF), in bounded steps.
fn discard_through_newline<R: BufRead>(input: &mut R) {
    let mut scratch = Vec::new();
    loop {
        scratch.clear();
        match input
            .by_ref()
            .take(MAX_STREAM_LINE)
            .read_until(b'\n', &mut scratch)
        {
            Ok(0) | Err(_) => return,
            Ok(_) if scratch.ends_with(b"\n") => return,
            Ok(_) => {}
        }
    }
}

/// Start `argv` as the in-sandbox bridge's child (28.1-05, D-08).
///
/// * The environment and all three stdio streams are inherited: the bridge is
///   bwrap's command, and the driver it runs must see exactly the environment the
///   launcher built for the sandbox, with `claude`'s stream-json on the stdout
///   the launcher gave bwrap.
/// * **No `env_clear`, no `process_group`, deliberately:** the bridge holds no
///   policy and no secret, so there is nothing to scrub, and the child stays in the
///   sandbox's own group so one signal to the group reaches both.
pub fn spawn_bridged_child(argv: &[OsString]) -> std::io::Result<Child> {
    let (program, args) = argv.split_first().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "an empty command line")
    })?;
    Command::new(program).args(args).spawn()
}

/// Run a short host command and return its status and stdout, within `budget`.
///
/// The host environment is inherited, plus `extra_env`; a `git` loses the
/// repository-selecting `GIT_*` variables. `None` when the command could not be started
/// or did not finish in time (it is then killed).
pub fn run_bounded(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Option<BoundedOutput> {
    stdout_within(
        &mut host_command(program, args, cwd, &[], extra_env),
        budget,
    )
}

/// Start this binary again with `args` as the detached launcher (D-04).
///
/// * `stdin` is `/dev/null`, `stdout` and `stderr` are `log`, and the working
///   directory is `/`, so nothing of the caller's terminal or directory is kept
///   alive by the daemon.
/// * **No `process_group(0)`, deliberately:** a process-group leader cannot call
///   `setsid(2)` (`EPERM`), and the child's first act is `setsid` (the hidden
///   `--daemon-child` flag of `driver launch`). A fresh child that stays in the
///   caller's group is not a leader, so it can.
/// * The environment is inherited: the daemon is the same launcher the caller
///   would have run in the foreground.
pub fn respawn_detached(args: &[OsString], log: File) -> std::io::Result<Child> {
    let program = std::env::current_exe()?;
    let err = log.try_clone()?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err);
    cmd.spawn()
}

/// Run `program args` with the caller's own stdin, stdout and stderr, and wait
/// for it (28-06: `claude setup-token` asks the user to open a browser and
/// prints the token for them to copy).
///
/// Nothing is captured, so the launcher never holds what the program prints; the
/// user pastes the token back themselves (D-21). The environment is inherited:
/// this is the user's own login on the host, not a sandboxed run.
pub fn run_interactive(program: &str, args: &[&str]) -> std::io::Result<ExitStatus> {
    Command::new(program).args(args).status()
}

/// How much of the end of a command's stderr is read back.
const STDERR_TAIL_BYTES: u64 = 4096;

/// What [`run_bounded_with_stderr`] returns when the last stderr line is not wholly
/// inside the read-back window (WR-05): a fixed note, never a fragment of the line.
const OVERLONG_STDERR_NOTE: &str = "(the last stderr line was too long to keep and is not shown)";

/// The `GIT_*` variables that would point a host `git` at a repository other than
/// the one the argv names. Removed from every `git` this module starts: the push
/// step names its repositories explicitly (`--git-dir`, `-C`), and an inherited
/// `GIT_DIR` would silently override both.
const GIT_REPO_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// The last non-empty trimmed line of `tail`, the final bytes of a command's stderr.
///
/// `window_cut` says the read-back window began inside the stream. Its first line
/// is then a fragment, so everything up to and including the first `\n` is
/// discarded before the selection (WR-05): a token cut there has lost the prefix
/// the SAFE-04 patterns anchor on, and a fragment handed to the redactor would be
/// persisted half-redacted. If the cut window holds no complete line after that,
/// the last line was the cut one, and [`OVERLONG_STDERR_NOTE`] is returned instead
/// of any of its bytes.
fn last_line_of_tail(tail: &[u8], window_cut: bool) -> String {
    let whole = if window_cut {
        match tail.iter().position(|b| *b == b'\n') {
            Some(at) => &tail[at + 1..],
            None => return OVERLONG_STDERR_NOTE.to_owned(),
        }
    } else {
        tail
    };
    let line = String::from_utf8_lossy(whole)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned();
    if window_cut && line.is_empty() {
        return OVERLONG_STDERR_NOTE.to_owned();
    }
    line
}

/// [`run_bounded`], plus the last non-empty line of the command's stderr.
///
/// stderr goes to a private temporary file (never a pipe, so it cannot fill and
/// block the child), and only its final [`STDERR_TAIL_BYTES`] are read back. The
/// partial first line of a cut window is never returned, because a token cut there
/// has lost the prefix the SAFE-04 patterns anchor on; a final line longer than the
/// window yields `OVERLONG_STDERR_NOTE` (see `last_line_of_tail`, WR-05). The
/// caller decides what to do with the line: it can carry a URL with credentials in
/// it, so it must be redacted before it is printed or logged. For `git`, the
/// repository-selecting `GIT_*` variables are removed from the inherited
/// environment first.
pub fn run_bounded_with_stderr(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Option<(BoundedOutput, String)> {
    run_bounded_with_stderr_env(program, args, cwd, &[], extra_env, budget)
}

/// [`run_bounded_with_stderr`] with `remove_env`: every named variable is removed
/// from the child's inherited environment **before** `extra_env` is applied, so an
/// entry of `extra_env` still wins over a removal of the same name.
///
/// The owner inbox's acknowledge child uses it (37 D-15, T-37-18): gsd-core picks
/// the workstream a write lands in from `GSD_WORKSTREAM` and from session-keyed
/// pointers, and an inherited value could send the write to a file other than the
/// one the owner confirmed.
pub fn run_bounded_with_stderr_env(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    remove_env: &[&str],
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Option<(BoundedOutput, String)> {
    try_run_bounded_with_stderr_env(program, args, cwd, remove_env, extra_env, budget).ok()
}

/// [`run_bounded_with_stderr_env`] that says why there is no result (Phase 37
/// WR-02): a spawn error, an unusable stderr sink and a budget overrun are three
/// different things to tell the owner. A stderr file that cannot be read back
/// after the child finished is **not** a failure: the output is returned with an
/// empty last line, so a finished child's exit is never reported as a timeout.
pub fn try_run_bounded_with_stderr_env(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    remove_env: &[&str],
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Result<(BoundedOutput, String), BoundedFailure> {
    let mut sink = tempfile::tempfile().map_err(|err| BoundedFailure::Sink(err.kind()))?;
    let stderr = sink
        .try_clone()
        .map_err(|err| BoundedFailure::Sink(err.kind()))?;
    let mut cmd = host_command(program, args, cwd, remove_env, extra_env);
    let output = try_stdout_within_with_stderr(&mut cmd, budget, Stdio::from(stderr))?;
    let line = stderr_line_of(&mut sink);
    Ok((output, line))
}

/// What [`run_capped`] returns: the stdout read up to the caps, and whether the
/// command had more to say.
#[derive(Debug)]
pub struct CappedOutput {
    /// `None` when the command was killed because a cap was reached.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    /// A cap was reached and the command had more output (it was killed).
    pub truncated: bool,
    /// The last non-empty stderr line (see [`run_bounded_with_stderr`]).
    pub stderr_line: String,
}

/// The one builder of the short host commands. The environment is inherited; `git` loses
/// the repository-selecting [`GIT_REPO_ENV`], then every name in `remove_env` is
/// removed, then `extra_env` is set, so an entry there wins over a removal.
fn host_command(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    remove_env: &[&str],
    extra_env: &[(&str, &str)],
) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    if program == "git" {
        for key in GIT_REPO_ENV {
            cmd.env_remove(key);
        }
    }
    for key in remove_env {
        cmd.env_remove(key);
    }
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd
}

/// The last stderr line of a temporary file the child wrote to.
fn stderr_line_of(sink: &mut File) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(len) = sink.seek(SeekFrom::End(0)) else {
        return String::new();
    };
    if sink
        .seek(SeekFrom::Start(len.saturating_sub(STDERR_TAIL_BYTES)))
        .is_err()
    {
        return String::new();
    }
    let mut tail = Vec::new();
    if sink.take(STDERR_TAIL_BYTES).read_to_end(&mut tail).is_err() {
        return String::new();
    }
    last_line_of_tail(&tail, len > STDERR_TAIL_BYTES)
}

/// Read `pipe` into memory until `max_bytes` or `max_lines` is reached or the stream
/// ends. Returns the bytes kept and whether the stream had more after the cap.
///
/// At the byte cap the excess of the chunk is dropped; at the line cap the read stops
/// right after the `max_lines`-th newline. One more `read` then says whether anything
/// was left, so an output that is exactly at the cap is not called truncated.
fn read_capped(mut pipe: impl Read, max_bytes: usize, max_lines: usize) -> (Vec<u8>, bool) {
    let mut kept: Vec<u8> = Vec::new();
    let mut lines = 0usize;
    let mut chunk = [0u8; 8192];
    loop {
        let n = match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => return (kept, false),
            Ok(n) => n,
        };
        let mut take = n.min(max_bytes - kept.len());
        let mut capped = take < n;
        for (at, byte) in chunk[..take].iter().enumerate() {
            if *byte == b'\n' {
                lines += 1;
                if lines >= max_lines {
                    capped = capped || at + 1 < n;
                    take = at + 1;
                    kept.extend_from_slice(&chunk[..take]);
                    return finish_capped(pipe, kept, capped);
                }
            }
        }
        kept.extend_from_slice(&chunk[..take]);
        if capped {
            return (kept, true);
        }
        if kept.len() >= max_bytes {
            return finish_capped(pipe, kept, false);
        }
    }
}

/// The cap was met exactly: more output means truncated.
fn finish_capped(mut pipe: impl Read, kept: Vec<u8>, already: bool) -> (Vec<u8>, bool) {
    if already {
        return (kept, true);
    }
    let mut probe = [0u8; 1];
    let more = matches!(pipe.read(&mut probe), Ok(n) if n > 0);
    (kept, more)
}

/// Run a host command and read its stdout only up to `max_bytes` / `max_lines`,
/// within `budget` (klf, L-6, T-klf-01).
///
/// A reader thread stops at either cap and drops the pipe. When the cap was hit with
/// more output pending, the child is killed and reaped here (a diff of a million
/// lines costs the host the cap, not the diff). `None` when the command could not be
/// started or did not finish in `budget` (it is killed and reaped then too).
/// stderr goes to a temporary file, like [`run_bounded_with_stderr`].
pub fn run_capped(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    extra_env: &[(&str, &str)],
    max_bytes: usize,
    max_lines: usize,
    budget: Duration,
) -> Option<CappedOutput> {
    let mut sink = tempfile::tempfile().ok()?;
    let mut cmd = host_command(program, args, cwd, &[], extra_env);
    let deadline = std::time::Instant::now() + budget;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(sink.try_clone().ok()?))
        .spawn()
        .ok()?;
    let (sender, receiver) = mpsc::channel();
    match child.stdout.take() {
        Some(pipe) => {
            std::thread::spawn(move || {
                let _ = sender.send(read_capped(pipe, max_bytes, max_lines));
            });
        }
        None => {
            let _ = sender.send((Vec::new(), false));
        }
    }
    let Ok((stdout, truncated)) = receiver.recv_timeout(budget) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    if truncated {
        let _ = child.kill();
        let _ = child.wait();
        return Some(CappedOutput {
            status: None,
            stdout,
            truncated: true,
            stderr_line: stderr_line_of(&mut sink),
        });
    }
    // The stream ended (or the caps were met exactly): the child is about to exit.
    let Ok(Some(status)) = wait_until(&mut child, deadline) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    Some(CappedOutput {
        status: Some(status),
        stdout,
        truncated: false,
        stderr_line: stderr_line_of(&mut sink),
    })
}

/// Run a host command with its stdout going straight into `out` (klf, C-21): the
/// bytes never pass through this process. `input` is the command's stdin; without it
/// that is `/dev/null`. Returns the status and the last stderr line, or `None` when the command could not be started or did not finish in
/// `budget` (it is killed and reaped).
pub fn run_to_file(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    extra_env: &[(&str, &str)],
    input: Option<File>,
    out: File,
    budget: Duration,
) -> Option<(ExitStatus, String)> {
    let mut sink = tempfile::tempfile().ok()?;
    let mut cmd = host_command(program, args, cwd, &[], extra_env);
    let deadline = std::time::Instant::now() + budget;
    let mut child = cmd
        .stdin(input.map_or_else(Stdio::null, Stdio::from))
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(sink.try_clone().ok()?))
        .spawn()
        .ok()?;
    let Ok(Some(status)) = wait_until(&mut child, deadline) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    Some((status, stderr_line_of(&mut sink)))
}

/// How [`run_undisturbed`] ended.
#[derive(Debug)]
pub enum Undisturbed {
    /// The program ended. The line is the last one of its stderr
    /// (see [`run_bounded_with_stderr`]).
    Ended {
        status: ExitStatus,
        stderr_line: String,
    },
    /// It is still running, and this process waits for it no more.
    Left,
    /// It was not started, with the reason.
    NotStarted(String),
}

/// What `sh` does for [`run_undisturbed`]: with TTIN and TTOU ignored, a program in a
/// background process group that reads the terminal gets an error instead of being stopped
/// for good. The program inherits that.
const UNDISTURBED: &str = "trap '' TTIN TTOU; exec \"$@\"";

/// The name `sh` has in its own messages, which tells them from the program's.
const UNDISTURBED_NAME: &str = "gsd-meta-manager-start";

/// The command [`run_undisturbed`] starts.
fn undisturbed_command(program: &str, args: &[OsString], extra_env: &[(&str, &str)]) -> Command {
    let mut full: Vec<OsString> = ["-c", UNDISTURBED, UNDISTURBED_NAME, program]
        .iter()
        .map(OsString::from)
        .collect();
    full.extend_from_slice(args);
    let mut cmd = host_command("sh", &full, None, GIT_REPO_ENV, extra_env);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0);
    cmd
}

/// Run a host command to its end. It has a process group of its own, so Ctrl-C in the
/// terminal does not reach it, and it is never killed.
///
/// Whenever it ran for another `span`, `may_leave` says whether to go on without it. It then
/// runs on, and a thread collects its exit. Its stdin and stdout are the null device, its
/// environment is the host's without the variables that select a repository.
pub fn run_undisturbed(
    program: &str,
    args: &[OsString],
    extra_env: &[(&str, &str)],
    span: Duration,
    may_leave: &mut dyn FnMut() -> bool,
) -> Undisturbed {
    let mut cmd = undisturbed_command(program, args, extra_env);
    let started = tempfile::tempfile().and_then(|sink| {
        let child = cmd.stderr(sink.try_clone()?).spawn()?;
        Ok((child, sink))
    });
    let (mut child, mut sink) = match started {
        Ok(started) => started,
        Err(e) => return Undisturbed::NotStarted(e.to_string()),
    };
    let status = loop {
        match wait_until(&mut child, std::time::Instant::now() + span) {
            Ok(Some(status)) => break status,
            Ok(None) if !may_leave() => {}
            // An error leaves nobody to wait for; the program may still run.
            Ok(None) | Err(_) => {
                std::thread::spawn(move || child.wait());
                return Undisturbed::Left;
            }
        }
    };
    let stderr_line = stderr_line_of(&mut sink);
    // `sh` ends with one of these when it could not replace itself with the program.
    if matches!(status.code(), Some(126 | 127)) {
        let own_name = stderr_line.strip_prefix(UNDISTURBED_NAME);
        if let Some(why) = own_name.and_then(|rest| rest.strip_prefix(": ")) {
            return Undisturbed::NotStarted(why.to_owned());
        }
    }
    Undisturbed::Ended {
        status,
        stderr_line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the shell `script`, whose `$1` is `dir`, undisturbed. It is asked every 20 ms
    /// whether `script` may be left.
    fn undisturbed(script: &str, dir: &Path, may_leave: &mut dyn FnMut() -> bool) -> Undisturbed {
        let mut args = sh(script);
        args.extend([OsString::from("sh"), dir.into()]);
        run_undisturbed("sh", &args, &[], Duration::from_millis(20), may_leave)
    }

    #[test]
    fn an_undisturbed_child_is_not_stopped_by_the_terminal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = "echo $$ >\"$1/pid\"; kill -TTIN $$; kill -TTOU $$; echo last >&2; exit 7";
        let end = std::time::Instant::now() + Duration::from_secs(20);
        let mut is_late = || std::time::Instant::now() > end;
        match undisturbed(script, dir.path(), &mut is_late) {
            Undisturbed::Ended {
                status,
                stderr_line,
            } => assert_eq!((status.code(), &*stderr_line), (Some(7), "last")),
            other => {
                let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap_or_default();
                let kill = ["-KILL".into(), pid.trim().into()];
                run_bounded("kill", &kill, None, &[], Duration::from_secs(20));
                panic!("stopped by a signal of the terminal: {other:?}");
            }
        }
    }

    #[test]
    fn an_undisturbed_child_leads_a_process_group_of_its_own() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = "[ \"$(ps -o pgid= -p $$ | tr -d ' ')\" = $$ ]";
        let done = undisturbed(script, dir.path(), &mut || false);
        assert!(
            matches!(done, Undisturbed::Ended { status, .. } if status.success()),
            "{done:?}"
        );
    }

    #[test]
    fn an_undisturbed_child_is_waited_for_until_it_may_be_left() {
        let script =
            "echo $$ >\"$1/pid\"; while [ -d \"$1\" ] && [ ! -e \"$1/go\" ]; do sleep 0.02; done; \
                      echo done >\"$1/done\"";
        let dir = tempfile::tempdir().expect("tempdir");
        let go = dir.path().join("go");
        let mut asked = 0;
        let waited = undisturbed(script, dir.path(), &mut || {
            asked += 1;
            if asked == 5 {
                std::fs::write(&go, "").expect("write");
            }
            false
        });
        assert!(matches!(waited, Undisturbed::Ended { .. }), "{waited:?}");
        assert!(asked >= 5, "asked {asked} times");
        assert!(dir.path().join("done").exists());

        let dir = tempfile::tempdir().expect("tempdir");
        let is_up = dir.path().join("pid");
        let left = undisturbed(script, dir.path(), &mut || is_up.exists());
        assert!(matches!(left, Undisturbed::Left), "{left:?}");
        assert!(!dir.path().join("done").exists());
        std::fs::write(dir.path().join("go"), "").expect("write");
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while !dir.path().join("done").exists() {
            assert!(std::time::Instant::now() < end, "it was not left running");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_program_that_cannot_be_started_is_told_from_one_that_fails() {
        let span = Duration::from_secs(20);
        let none = run_undisturbed("no-such-program", &[], &[], span, &mut || false);
        assert!(
            matches!(&none, Undisturbed::NotStarted(why) if why.contains("no-such-program")),
            "{none:?}"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let failed = undisturbed("echo not found >&2; exit 127", dir.path(), &mut || false);
        assert!(matches!(failed, Undisturbed::Ended { .. }), "{failed:?}");
    }

    #[test]
    fn an_undisturbed_program_and_its_arguments_are_no_script() {
        let args = [OsString::from("merge"), OsString::from("$(x) \"; y")];
        let cmd = undisturbed_command("git", &args, &[("GIT_TERMINAL_PROMPT", "0")]);
        let given: Vec<_> = cmd.get_args().collect();
        let script = ["-c", UNDISTURBED, UNDISTURBED_NAME, "git"];
        assert_eq!(given[..4], script);
        assert_eq!(given[4..], args);
        for name in GIT_REPO_ENV {
            assert_eq!(set_by(&cmd, name), Some(None), "{name}");
        }
        assert_eq!(
            set_by(&cmd, "GIT_TERMINAL_PROMPT"),
            Some(Some("0".as_ref()))
        );
    }

    /// A token-shaped secret, assembled at runtime so this file holds no literal.
    const SECRET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";

    #[test]
    fn a_cut_window_with_no_line_break_yields_the_note_and_no_fragment() {
        let tail = format!("{SECRET}{SECRET}");
        let line = last_line_of_tail(tail.as_bytes(), true);
        assert_eq!(line, OVERLONG_STDERR_NOTE);
        assert!(!line.contains(&SECRET[..8]), "{line}");
        // A cut window whose only line break ends the fragment has no whole line either.
        assert_eq!(
            last_line_of_tail(format!("{SECRET}\n").as_bytes(), true),
            OVERLONG_STDERR_NOTE
        );
    }

    #[test]
    fn the_partial_first_line_of_a_cut_window_is_dropped() {
        let tail = format!("{SECRET} fragment\nfatal: the real error\n\n");
        assert_eq!(
            last_line_of_tail(tail.as_bytes(), true),
            "fatal: the real error"
        );
    }

    #[test]
    fn an_uncut_tail_keeps_its_last_line() {
        assert_eq!(last_line_of_tail(b"one\n  two  \n\n", false), "two");
        // No line break at all is a whole line when the window was not cut.
        assert_eq!(last_line_of_tail(b"only", false), "only");
        assert_eq!(last_line_of_tail(b"", false), "");
    }

    #[test]
    fn run_bounded_with_stderr_never_returns_a_token_cut_by_the_window() {
        // WR-05: 100 'x', a space, a 36-byte token, then 4070 'y', no newline. The sink
        // is 4207 bytes, so the 4096-byte window starts 10 bytes into the token: its
        // `ghp_` prefix is gone and the SAFE-04 patterns could no longer anchor on it.
        let payload = format!("{} ghp_{SECRET}{}", "x".repeat(100), "y".repeat(4070));
        assert_eq!(payload.len(), 100 + 1 + 36 + 4070);
        let args = [
            OsString::from("-c"),
            OsString::from("printf '%s' \"$1\" >&2"),
            OsString::from("sh"),
            OsString::from(payload),
        ];
        let (_, line) = run_bounded_with_stderr("sh", &args, None, &[], Duration::from_secs(20))
            .expect("sh runs");
        for run in SECRET.as_bytes().windows(8) {
            let run = std::str::from_utf8(run).expect("ascii");
            assert!(
                !line.contains(run),
                "a token fragment {run:?} leaked: {line}"
            );
        }
    }

    /// What a builder does to one variable: `None` inherits it, `Some(None)` removes it.
    fn set_by<'a>(cmd: &'a Command, name: &str) -> Option<Option<&'a std::ffi::OsStr>> {
        cmd.get_envs()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }

    #[test]
    fn host_command_scrubs_git_and_applies_extra_env_last() {
        let git = host_command("git", &[], None, &["HOME", "LANG"], &[("LANG", "C")]);
        for name in GIT_REPO_ENV {
            assert_eq!(set_by(&git, name), Some(None), "{name}");
        }
        assert_eq!(set_by(&git, "HOME"), Some(None));
        assert_eq!(set_by(&git, "LANG"), Some(Some("C".as_ref())));
        assert_eq!(set_by(&git, "PATH"), None, "the rest is inherited");
        let other = host_command("sh", &[], None, &[], &[]);
        assert_eq!(other.get_envs().count(), 0);
    }

    /// 37 D-15: a name in `remove_env` is gone from the child, and an `extra_env`
    /// entry of the same name is applied after the removal and wins.
    #[test]
    fn run_bounded_with_stderr_env_removes_names_before_extra_env() {
        let args = [
            OsString::from("-c"),
            OsString::from("printf '%s' \"${HOME-absent}\""),
        ];
        let run = |remove: &[&str], extra: &[(&str, &str)]| {
            let (output, _) = run_bounded_with_stderr_env(
                "sh",
                &args,
                None,
                remove,
                extra,
                Duration::from_secs(20),
            )
            .expect("sh runs");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert_eq!(run(&["HOME"], &[]), "absent");
        assert_eq!(run(&["HOME"], &[("HOME", "kept")]), "kept");
        // The plain wrapper removes nothing.
        let (output, _) = run_bounded_with_stderr("sh", &args, None, &[], Duration::from_secs(20))
            .expect("sh runs");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            std::env::var("HOME").unwrap_or_else(|_| "absent".to_owned())
        );
    }

    // ---- SAFE-04: the capture pump between the master's stdio and launch-N.jsonl ----

    /// A reader that returns its chunks one `read` at a time, as a pipe does when the
    /// child splits a line across two writes.
    struct Chunks {
        chunks: std::collections::VecDeque<Vec<u8>>,
        at: usize,
    }

    impl Read for Chunks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let Some(chunk) = self.chunks.front() else {
                return Ok(0);
            };
            let n = (chunk.len() - self.at).min(buf.len());
            buf[..n].copy_from_slice(&chunk[self.at..self.at + n]);
            self.at += n;
            if self.at == chunk.len() {
                self.chunks.pop_front();
                self.at = 0;
            }
            Ok(n)
        }
    }

    fn pump_chunks(chunks: &[&[u8]]) -> String {
        let reader = BufReader::with_capacity(
            8,
            Chunks {
                chunks: chunks.iter().map(|c| c.to_vec()).collect(),
                at: 0,
            },
        );
        let mut out = Vec::new();
        pump_redacted(reader, &mut out);
        String::from_utf8(out).expect("the pump writes UTF-8")
    }

    /// No 8-byte window of `SECRET` appears in `text`.
    fn assert_no_token_window(text: &str) {
        for run in SECRET.as_bytes().windows(8) {
            let run = std::str::from_utf8(run).expect("ascii");
            assert!(
                !text.contains(run),
                "a token fragment {run:?} leaked: {text}"
            );
        }
    }

    #[test]
    fn a_json_line_split_inside_a_token_is_redacted_whole_and_stays_json() {
        let line = format!(r#"{{"type":"assistant","text":"key sk-ant-{SECRET} end"}}"#);
        let cut = line.find(SECRET).expect("token present") + 10;
        let out = pump_chunks(&[
            &line.as_bytes()[..cut],
            format!("{}\n", &line[cut..]).as_bytes(),
        ]);
        assert_no_token_window(&out);
        let value: serde_json::Value =
            serde_json::from_str(out.trim_end()).expect("still one JSON line");
        assert_eq!(value["type"], "assistant");
        assert!(out.contains("[REDACTED:anthropic-key]"), "{out}");
    }

    #[test]
    fn a_text_line_with_a_token_is_text_redacted() {
        let out = pump_chunks(&[
            format!("plain line\ntoken ghp_{}", &SECRET[..9]).as_bytes(),
            format!("{} end\nafter\n", &SECRET[9..]).as_bytes(),
        ]);
        assert_no_token_window(&out);
        assert!(out.contains("plain line\n"), "{out}");
        assert!(out.contains("[REDACTED:github-token]"), "{out}");
        assert!(out.ends_with("after\n"), "{out}");
    }

    #[test]
    fn the_oauth_revoked_marker_and_type_survive_redaction_so_the_outcome_is_unchanged() {
        let line = serde_json::json!({
            "type": "result",
            "is_error": true,
            "result": format!("Failed to authenticate: OAuth token revoked ghp_{SECRET}"),
        })
        .to_string();
        let out = pump_chunks(&[line.as_bytes(), b"\n"]);
        assert_no_token_window(&out);
        let mut acc = super::super::outcome::StreamAccumulator::default();
        acc.push(&out);
        let summary = acc.into_summary(chrono::Utc::now());
        assert!(!summary.result_ok(), "an error result stays an error");
        assert!(out.contains("OAuth token revoked"), "{out}");
    }

    #[test]
    fn a_line_over_the_cap_becomes_the_note_and_none_of_its_bytes_are_kept() {
        let mut over = format!("ghp_{SECRET}").into_bytes();
        over.resize(MAX_STREAM_LINE as usize + 100, b'x');
        over.extend_from_slice(b"\nnext\n");
        let out = pump_chunks(&[&over]);
        assert_eq!(out, format!("{OVERLONG_STREAM_NOTE}\nnext\n"));
    }

    #[test]
    fn a_final_line_with_no_newline_is_redacted_whole_at_eof() {
        let out = pump_chunks(&[b"first\n", format!("last ghp_{SECRET}").as_bytes()]);
        assert_no_token_window(&out);
        assert_eq!(out, "first\nlast [REDACTED:github-token]\n");
    }

    #[test]
    fn a_write_error_does_not_stop_the_pump_from_draining_its_input() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut reader = BufReader::with_capacity(8, &b"one\ntwo\nthree\n"[..]);
        pump_redacted(&mut reader, Broken);
        assert!(
            reader.fill_buf().expect("readable").is_empty(),
            "input drained"
        );
    }

    #[test]
    fn the_child_stdout_and_stderr_reach_the_file_redacted_even_when_a_token_is_split() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("launch-1.jsonl");
        let file = std::fs::File::create(&path).expect("create");
        // Each token is printed in two writes with a pause between, once per stream.
        let script = "printf 'plain out\\n'; printf 'tok sk-ant-%s' \"$1\"; sleep 0.2; \
                      printf '%s end\\n' \"$2\"; \
                      printf 'tok ghp_%s' \"$1\" >&2; sleep 0.2; printf '%s end\\n' \"$2\" >&2; \
                      printf 'plain err\\n' >&2";
        let argv = [
            OsString::from("sh"),
            OsString::from("-c"),
            OsString::from(script),
            OsString::from("sh"),
            OsString::from(&SECRET[..9]),
            OsString::from(&SECRET[9..]),
        ];
        let env = BTreeMap::from([(
            OsString::from("PATH"),
            std::env::var_os("PATH").unwrap_or_default(),
        )]);
        let (mut child, capture) =
            spawn_launch_child(&argv, &env, dir.path(), file).expect("spawn");
        child.wait().expect("wait");
        assert!(
            capture.finish(Duration::from_secs(10)),
            "the pump reached EOF"
        );
        let text = std::fs::read_to_string(&path).expect("read");
        assert_no_token_window(&text);
        assert!(text.contains("plain out\n"), "{text}");
        assert!(text.contains("plain err\n"), "{text}");
        assert!(text.contains("[REDACTED:anthropic-key]"), "{text}");
        assert!(text.contains("[REDACTED:github-token]"), "{text}");
    }

    // ---- klf: the capped and file-bound reads ----

    fn sh(script: &str) -> Vec<OsString> {
        vec![OsString::from("-c"), OsString::from(script)]
    }

    #[test]
    fn an_endless_writer_is_cut_at_the_byte_cap_and_reaped() {
        let started = std::time::Instant::now();
        let out = run_capped(
            "sh",
            &sh("while :; do echo xxxxxxxx; done"),
            None,
            &[],
            4096,
            usize::MAX,
            Duration::from_secs(20),
        )
        .expect("sh runs");
        assert!(out.truncated);
        assert!(out.stdout.len() <= 4096, "{}", out.stdout.len());
        assert!(out.status.is_none(), "it was killed by the cap");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_line_cap_stops_at_that_many_lines() {
        let out = run_capped(
            "sh",
            &sh("while :; do echo line; done"),
            None,
            &[],
            usize::MAX,
            10,
            Duration::from_secs(20),
        )
        .expect("sh runs");
        assert!(out.truncated);
        assert_eq!(out.stdout.iter().filter(|b| **b == b'\n').count(), 10);
    }

    #[test]
    fn a_short_command_returns_everything_and_is_not_truncated() {
        let out = run_capped(
            "sh",
            &sh("printf 'a\\nb\\n'; echo oops >&2"),
            None,
            &[],
            4096,
            10,
            Duration::from_secs(20),
        )
        .expect("sh runs");
        assert!(!out.truncated);
        assert_eq!(out.stdout, b"a\nb\n");
        assert!(out.status.expect("exited").success());
        assert_eq!(out.stderr_line, "oops");
    }

    #[test]
    fn an_output_exactly_at_the_cap_is_not_truncated() {
        let out = run_capped(
            "sh",
            &sh("printf 'a\\nb\\n'"),
            None,
            &[],
            4096,
            2,
            Duration::from_secs(20),
        )
        .expect("sh runs");
        assert!(!out.truncated, "{:?}", out);
        assert_eq!(out.stdout, b"a\nb\n");
    }

    #[test]
    fn a_capped_command_that_outlives_its_budget_is_none() {
        assert!(run_capped(
            "sh",
            &sh("sleep 30"),
            None,
            &[],
            4096,
            10,
            Duration::from_millis(200),
        )
        .is_none());
    }

    #[test]
    fn run_to_file_writes_megabytes_byte_exactly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("out.bin");
        let file = File::create(&path).expect("create");
        let (status, _) = run_to_file(
            "sh",
            &sh("i=0; while [ $i -lt 40000 ]; do echo 0123456789012345678901234567890123456789012345; i=$((i+1)); done"),
            None,
            &[],
            None,
            file,
            Duration::from_secs(60),
        )
        .expect("sh runs");
        assert!(status.success());
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!(bytes.len(), 40000 * 47);
        assert!(bytes.chunks(47).all(|l| l.ends_with(b"\n")));
    }
}
