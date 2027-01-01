//! The launcher's one spawn file: `tests/spawn_seam_guard.rs` allows a single launcher entry,
//! because an unconsidered spawn site is how an agent ends up outside its sandbox. The agent is
//! reached only through `bwrap` or the explicit degraded spawn.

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
use crate::state_reader::git_ops::GIT_REPO_ENV;

/// A longer line is never copied into the capture file; one constant, so the pump never writes a
/// line the reader skips.
pub(crate) const MAX_STREAM_LINE: u64 = 4 * 1024 * 1024;

/// A fixed note, never a fragment of the line, which could be a half token.
const OVERLONG_STREAM_NOTE: &str =
    "(a line of the master's output was too long to keep and is not shown)";

/// A leftover process holding the pipe must not hang the launcher; on timeout it proceeds with what
/// is on disk.
pub(crate) const CAPTURE_FINISH_BUDGET: Duration = Duration::from_secs(5);

/// Lets the launcher wait until every byte the child wrote is redacted and written.
pub struct CaptureHandle {
    done: mpsc::Receiver<()>,
}

impl CaptureHandle {
    /// `true` if the pump reached EOF and flushed within `budget`; else it is left to finish.
    pub fn finish(self, budget: Duration) -> bool {
        // A disconnect (the pump thread ended or panicked) is as final as a message.
        !matches!(
            self.done.recv_timeout(budget),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }
}

/// Headless: the environment is exactly `env`, stdin is `/dev/null`, stdout and stderr go through
/// one redacting pipe into `out` (wait with [`CaptureHandle::finish`]), and the child leads its own
/// process group.
/// If the launcher dies, the child's next write fails.
pub fn spawn_launch_child(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    cwd: &Path,
    out: File,
) -> std::io::Result<(Child, CaptureHandle)> {
    let (child, capture) = spawn_with(argv, env, cwd, out, Stdio::null())?;
    Ok((child, capture))
}

/// [`spawn_launch_child`] with a piped stdin, written by its own thread, so a prompt over the 64
/// KiB pipe buffer cannot block the caller's wait loop or wall clock.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputClosed;

impl ChildInput {
    /// The caller includes the newline.
    pub fn send(&self, line: Vec<u8>) -> Result<(), InputClosed> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(InputClosed);
        }
        match &self.tx {
            Some(tx) => tx.send(line).map_err(|_| InputClosed),
            None => Err(InputClosed),
        }
    }

    /// The writer drops the pipe (EOF) after the queued writes.
    pub fn close(&mut self) {
        self.tx = None;
    }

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
    // The command holds the parent's copies of the write end: drop it, or the pump never sees EOF.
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

/// Only whole lines reach the redactor, so a token split across writes is caught. JSON is redacted
/// by tree walk, an overlong line becomes a note, and after a write error it keeps draining so the
/// child never blocks.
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

/// Environment and stdio are inherited, deliberately with no `env_clear` or `process_group`: the
/// bridge holds no secret, and one group signal reaches both.
pub fn spawn_bridged_child(argv: &[OsString]) -> std::io::Result<Child> {
    let (program, args) = argv.split_first().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "an empty command line")
    })?;
    Command::new(program).args(args).spawn()
}

/// Inherits the host environment plus `extra_env`; `git` loses the repository-selecting `GIT_*`.
/// `None` when not started or over `budget` (then killed).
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

/// The detached launcher: stdin `/dev/null`, output to `log`, cwd `/`. No `process_group(0)`: a
/// group leader cannot call `setsid(2)`, the child's first act.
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

/// Nothing is captured, so the launcher never holds what `claude setup-token` prints; the user
/// pastes the token back.
pub fn run_interactive(program: &str, args: &[&str]) -> std::io::Result<ExitStatus> {
    Command::new(program).args(args).status()
}

const STDERR_TAIL_BYTES: u64 = 4096;

/// A fixed note, never a fragment of the line, which could be a half token.
const OVERLONG_STDERR_NOTE: &str = "(the last stderr line was too long to keep and is not shown)";

/// The whole lines in order, without empty ones. With `window_cut` the first line is a fragment and
/// is discarded: a token cut there lost the prefix redaction anchors on. No whole line then gives
/// [`OVERLONG_STDERR_NOTE`].
fn lines_of_tail(tail: &[u8], window_cut: bool) -> Vec<String> {
    let whole = match tail.iter().position(|b| *b == b'\n') {
        Some(at) if window_cut => &tail[at + 1..],
        None if window_cut => &[],
        _ => tail,
    };
    let text = String::from_utf8_lossy(whole);
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut lines: Vec<String> = lines.map(str::to_owned).collect();
    if window_cut && lines.is_empty() {
        lines.push(OVERLONG_STDERR_NOTE.to_owned());
    }
    lines
}

/// stderr goes to a temporary file (a pipe could fill and block). The returned line can carry a URL
/// with credentials: redact it before printing or logging.
pub fn run_bounded_with_stderr(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Option<(BoundedOutput, String)> {
    run_bounded_with_stderr_env(program, args, cwd, &[], extra_env, budget)
}

/// `remove_env` is applied before `extra_env`, which wins. The owner inbox's acknowledge child
/// needs it: an inherited `GSD_WORKSTREAM` could send the write to another file.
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

/// Says why there is no result. An unreadable stderr file after the child finished is not a
/// failure, so its exit is never reported as a timeout.
pub fn try_run_bounded_with_stderr_env(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    remove_env: &[&str],
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Result<(BoundedOutput, String), BoundedFailure> {
    let (output, mut lines) =
        try_run_bounded_with_stderr_tail(program, args, cwd, remove_env, extra_env, budget)?;
    Ok((output, lines.pop().unwrap_or_default()))
}

/// The same with the last lines of stderr instead of one, for a program that does not end with its
/// reason.
pub fn try_run_bounded_with_stderr_tail(
    program: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    remove_env: &[&str],
    extra_env: &[(&str, &str)],
    budget: Duration,
) -> Result<(BoundedOutput, Vec<String>), BoundedFailure> {
    let mut sink = tempfile::tempfile().map_err(|err| BoundedFailure::Sink(err.kind()))?;
    let stderr = sink
        .try_clone()
        .map_err(|err| BoundedFailure::Sink(err.kind()))?;
    let mut cmd = host_command(program, args, cwd, remove_env, extra_env);
    let output = try_stdout_within_with_stderr(&mut cmd, budget, Stdio::from(stderr))?;
    let lines = stderr_lines_of(&mut sink);
    Ok((output, lines))
}

#[derive(Debug)]
pub struct CappedOutput {
    /// `None` when the command was killed because a cap was reached.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    /// A cap was reached and the command had more output (it was killed).
    pub truncated: bool,
    pub stderr_line: String,
}

/// `git` loses [`GIT_REPO_ENV`] (repositories are named with `--git-dir` or `-C`); `remove_env`
/// applies before `extra_env`.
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

fn stderr_line_of(sink: &mut File) -> String {
    stderr_lines_of(sink).pop().unwrap_or_default()
}

fn stderr_lines_of(sink: &mut File) -> Vec<String> {
    use std::io::{Seek, SeekFrom};
    let mut tail = Vec::new();
    let mut read = || -> std::io::Result<bool> {
        let len = sink.seek(SeekFrom::End(0))?;
        sink.seek(SeekFrom::Start(len.saturating_sub(STDERR_TAIL_BYTES)))?;
        sink.take(STDERR_TAIL_BYTES).read_to_end(&mut tail)?;
        Ok(len > STDERR_TAIL_BYTES)
    };
    match read() {
        Ok(window_cut) => lines_of_tail(&tail, window_cut),
        Err(_) => Vec::new(),
    }
}

/// Returns the bytes kept and whether more followed; output exactly at the cap is not truncated.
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

/// A reader thread stops at either cap and drops the pipe; with more pending the child is killed
/// and reaped. `None` when not started or over `budget`.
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

/// The bytes never pass through this process. Without `input` stdin is `/dev/null`. `None` when not
/// started or over `budget`.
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

#[derive(Debug)]
pub enum Undisturbed {
    /// With the last line of its stderr.
    Ended {
        status: ExitStatus,
        stderr_line: String,
    },
    /// It is still running, and this process waits for it no more.
    Left,
    /// It was not started, with the reason.
    NotStarted(String),
}

/// With TTIN and TTOU ignored, a background-group program that reads the terminal gets an error
/// instead of being stopped for good.
const UNDISTURBED: &str = "trap '' TTIN TTOU; exec \"$@\"";

/// `sh`'s own messages carry this name, which tells them from the program's.
const UNDISTURBED_NAME: &str = "gsd-meta-manager-start";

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

/// Never killed and in its own process group, so it is not cut off half-way (the fast-forward of
/// the user's checkout). `may_leave`, asked after each `span`, may leave it running.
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

    fn last_line_of_tail(tail: &[u8], window_cut: bool) -> String {
        lines_of_tail(tail, window_cut).pop().unwrap_or_default()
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
    fn the_tail_of_stderr_has_its_last_whole_lines_in_order() {
        let tail_of = |script: &str| {
            let args = ["-c".into(), script.into()];
            let budget = Duration::from_secs(30);
            let ended = try_run_bounded_with_stderr_tail("sh", &args, None, &[], &[], budget);
            ended.expect("it ends").1
        };
        assert_eq!(tail_of("printf 'one\\n\\n two\\n' >&2"), ["one", "two"]);
        assert!(tail_of(":").is_empty());
        let long = "i=0; while [ $i -lt 2000 ]; do echo \"line $i\"; i=$((i + 1)); done >&2";
        let lines = tail_of(long);
        let first = 2000 - lines.len();
        let wanted: Vec<String> = (first..2000).map(|n| format!("line {n}")).collect();
        assert!(lines.len() > 100 && lines == wanted, "{lines:?}");
    }

    #[test]
    fn run_bounded_with_stderr_never_returns_a_token_cut_by_the_window() {
        // The 4096-byte window starts 10 bytes into the token, so its `ghp_` prefix is gone and
        // redaction could not anchor on it.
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

    /// A name in `remove_env` is gone from the child; the same name in `extra_env` wins.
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
