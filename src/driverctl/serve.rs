//! Socket server over [`RunStore`]. Take the run lock before any socket operation and release it
//! last; only the holder unlinks a socket, and only a dead one.
//! The default path is in a private 0700 directory, never `/tmp`, where a squatter could pre-create
//! it. SIGTERM/SIGINT record `stopped` unless the driver ended or paused the run.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use regex::Regex;
use sha2::{Digest, Sha256};

use super::protocol::{Response, MAX_REQUEST_BYTES};
use super::scan::scan_verifications;
use super::store::{DriverSpec, LaunchSpec, RunStore, StoreError, TerminalStatus};
use crate::driver::direction::{direction_lock_path, sweep_stale_temps};
use crate::driver::lock::{
    acquire_at_with_retry, ensure_lock_file, run_lock_path, ACQUIRE_RETRY_BUDGET,
};
use crate::error::LockError;
use crate::state_reader::driver_frontmatter::RunStatus;

/// The per-user directory (under the socket base: `XDG_RUNTIME_DIR`, or
/// `TMPDIR` on macOS) the default sockets live in.
pub const SOCKET_DIR_NAME: &str = "gsdmm-driverctl";

/// `sun_path` is 104 bytes on macOS, NUL included.
pub const MACOS_MAX_SUN_PATH: usize = 103;

/// `sun_path` is 108 bytes off macOS, NUL included.
pub const LINUX_MAX_SUN_PATH: usize = 107;

#[cfg(target_os = "macos")]
pub const MAX_SUN_PATH: usize = MACOS_MAX_SUN_PATH;

#[cfg(not(target_os = "macos"))]
pub const MAX_SUN_PATH: usize = LINUX_MAX_SUN_PATH;

/// How many connections may be in flight; the next one is answered `busy`.
pub const MAX_CONNECTIONS: usize = 32;

pub const CONN_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the ticker scans for gap rounds and flushes a trailing heartbeat.
pub const TICK: Duration = Duration::from_secs(2);

/// A `.DIRECTION.md.fm.*` temp older than this is swept at startup.
pub const STALE_TEMP_AGE: Duration = Duration::from_secs(60);

/// One path component, no leading dash or dot, at most 80 characters.
pub const RUN_ID_RE: &str = r"^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$";

/// Relative to the project root; owned by the state reader.
pub(crate) const DRIVERS_REL: &str = crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL;

/// How long the accept loop and the ticker sleep between checks of the stop flag.
const POLL: Duration = Duration::from_millis(50);

static RUN_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(RUN_ID_RE).expect("static regex"));

pub fn valid_run_id(id: &str) -> bool {
    RUN_ID.is_match(id)
}

/// Why `driverctl serve` did not run (or could not continue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverctlError {
    /// The run directory and the project are not a valid pair.
    InvalidRunDir {
        detail: String,
    },
    SocketPath {
        detail: String,
    },
    /// Another live serve or launcher holds the run lock.
    Locked {
        detail: String,
    },
    Io {
        detail: String,
    },
    Store {
        detail: String,
    },
}

impl DriverctlError {
    /// `3` for a held lock (the spike launcher's refusal code), else `1`.
    pub fn exit_code(&self) -> i32 {
        match self {
            DriverctlError::Locked { .. } => 3,
            _ => 1,
        }
    }
}

impl std::fmt::Display for DriverctlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DriverctlError::InvalidRunDir { detail } => write!(f, "invalid run dir: {detail}"),
            DriverctlError::SocketPath { detail } => write!(f, "socket path: {detail}"),
            DriverctlError::Locked { detail } => write!(f, "run is already served: {detail}"),
            DriverctlError::Io { detail } => write!(f, "I/O failure: {detail}"),
            DriverctlError::Store { detail } => write!(f, "run store: {detail}"),
        }
    }
}

impl std::error::Error for DriverctlError {}

impl From<StoreError> for DriverctlError {
    fn from(err: StoreError) -> Self {
        DriverctlError::Store {
            detail: err.to_string(),
        }
    }
}

fn io_error(context: &str, err: impl std::fmt::Display) -> DriverctlError {
    DriverctlError::Io {
        detail: format!("{context}: {err}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// The run directory, `<project>/.planning/meta-manager/drivers/<run-id>`.
    pub run_dir: PathBuf,
    pub project: PathBuf,
    /// An explicit socket path; `None` uses [`socket_path`].
    pub sock: Option<PathBuf>,
}

/// The canonical dir must sit directly under the canonical
/// `<project>/.planning/meta-manager/drivers/`, so a symlink elsewhere is refused, and its name
/// must match [`RUN_ID_RE`].
pub fn validate_run_dir(
    project: &Path,
    run_dir: &Path,
) -> Result<(PathBuf, String), DriverctlError> {
    let bad = |detail: String| DriverctlError::InvalidRunDir { detail };

    let raw_id = run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            bad(format!(
                "{} has no usable final component",
                run_dir.display()
            ))
        })?;
    if !valid_run_id(raw_id) {
        return Err(bad(format!("run id {raw_id:?} does not match {RUN_ID_RE}")));
    }

    let canonical_run = fs::canonicalize(run_dir)
        .map_err(|e| bad(format!("run dir {}: {e}", run_dir.display())))?;
    if !canonical_run.is_dir() {
        return Err(bad(format!(
            "{} is not a directory",
            canonical_run.display()
        )));
    }
    let run_id = canonical_run
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| bad(format!("{} has no usable name", canonical_run.display())))?
        .to_owned();
    if !valid_run_id(&run_id) {
        return Err(bad(format!("run id {run_id:?} does not match {RUN_ID_RE}")));
    }

    let canonical_project = fs::canonicalize(project)
        .map_err(|e| bad(format!("project {}: {e}", project.display())))?;
    let drivers = fs::canonicalize(canonical_project.join(DRIVERS_REL)).map_err(|e| {
        bad(format!(
            "{}/{DRIVERS_REL}: {e}",
            canonical_project.display()
        ))
    })?;
    if canonical_run.parent() != Some(drivers.as_path()) {
        return Err(bad(format!(
            "{} is not directly under {}",
            canonical_run.display(),
            drivers.display()
        )));
    }
    Ok((canonical_run, run_id))
}

/// Names the socket, scope unit and data dir, so equal run ids in two projects never collide.
/// `canonical` must already be canonical.
pub fn hash8(canonical: &Path) -> String {
    let digest = Sha256::digest(canonical.as_os_str().as_bytes());
    digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

/// macOS may fall back to `$TMPDIR`, read from the variable and never `std::env::temp_dir()`, which
/// silently uses `/tmp`. `canonical_run_dir` must be canonical.
pub fn socket_path(run_id: &str, canonical_run_dir: &Path) -> Result<PathBuf, DriverctlError> {
    let base = socket_base_dir(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("TMPDIR").as_deref(),
        cfg!(target_os = "macos"),
    )?;
    socket_path_in(Some(&base), run_id, canonical_run_dir)
}

/// A relative value is refused, never skipped; empty counts as unset. `TMPDIR` only with
/// `allow_tmpdir` and no `XDG_RUNTIME_DIR`; never `/tmp`.
fn socket_base_dir(
    xdg_runtime_dir: Option<&OsStr>,
    tmpdir: Option<&OsStr>,
    allow_tmpdir: bool,
) -> Result<PathBuf, DriverctlError> {
    let bad = |detail: String| DriverctlError::SocketPath { detail };
    let xdg = xdg_runtime_dir.filter(|v| !v.is_empty());
    let tmp = tmpdir.filter(|v| !v.is_empty());

    if let Some(xdg) = xdg {
        let path = PathBuf::from(xdg);
        if !path.is_absolute() {
            return Err(bad(format!(
                "XDG_RUNTIME_DIR {} is not an absolute path",
                path.display()
            )));
        }
        return Ok(path);
    }
    if allow_tmpdir {
        if let Some(tmp) = tmp {
            let path = PathBuf::from(tmp);
            if !path.is_absolute() {
                return Err(bad(format!(
                    "TMPDIR {} is not an absolute path",
                    path.display()
                )));
            }
            return Ok(path);
        }
        return Err(bad(
            "neither XDG_RUNTIME_DIR nor TMPDIR is set; pass --sock explicitly (/tmp is never used)"
                .to_owned(),
        ));
    }
    Err(bad(
        "XDG_RUNTIME_DIR is not set; pass --sock explicitly (/tmp is never used)".to_owned(),
    ))
}

/// [`socket_path`] with the runtime directory passed in. The directory must be real, 0700 and owned
/// by the current uid.
pub fn socket_path_in(
    runtime_dir: Option<&Path>,
    run_id: &str,
    canonical_run_dir: &Path,
) -> Result<PathBuf, DriverctlError> {
    let bad = |detail: String| DriverctlError::SocketPath { detail };

    let runtime = runtime_dir.ok_or_else(|| {
        bad("XDG_RUNTIME_DIR is not set; pass --sock explicitly (/tmp is never used)".to_owned())
    })?;
    if !runtime.is_absolute() {
        return Err(bad(format!(
            "XDG_RUNTIME_DIR {} is not an absolute path",
            runtime.display()
        )));
    }

    // Length is refused BEFORE the directory is created.
    let path = default_socket_file(runtime, run_id, canonical_run_dir, MAX_SUN_PATH)?;
    let dir = runtime.join(SOCKET_DIR_NAME);

    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(bad(format!("create {}: {e}", dir.display()))),
    }
    let meta = fs::symlink_metadata(&dir).map_err(|e| bad(format!("{}: {e}", dir.display())))?;
    if !meta.file_type().is_dir() {
        return Err(bad(format!("{} is not a real directory", dir.display())));
    }
    if meta.uid() != rustix::process::getuid().as_raw() {
        return Err(bad(format!(
            "{} is not owned by the current user",
            dir.display()
        )));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(bad(format!(
            "{} must not be accessible to group or others (mode {:o})",
            dir.display(),
            meta.mode() & 0o777
        )));
    }
    Ok(path)
}

/// SHA-256, not the standard hasher, whose output may change between Rust releases. [`hash8`] stays
/// as is: it also names scope units, config dirs and mirrors.
fn socket_name_hash(run_id: &str, canonical_run_dir: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(run_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(canonical_run_dir.as_os_str().as_bytes());
    hasher
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `<run-id>-<hash8>.sock` while it fits `max_len`, else a fixed-length hashed name in the same
/// private directory (38 bytes past `base`). The two cannot collide: only the first has a `-`.
fn default_socket_file(
    base: &Path,
    run_id: &str,
    canonical_run_dir: &Path,
    max_len: usize,
) -> Result<PathBuf, DriverctlError> {
    let dir = base.join(SOCKET_DIR_NAME);
    let d21 = dir.join(format!("{run_id}-{}.sock", hash8(canonical_run_dir)));
    if d21.as_os_str().len() <= max_len {
        return Ok(d21);
    }
    let fixed = dir.join(format!(
        "{}.sock",
        socket_name_hash(run_id, canonical_run_dir)
    ));
    check_sun_len_max(&fixed, max_len).map_err(|e| match e {
        DriverctlError::SocketPath { detail } => DriverctlError::SocketPath {
            detail: format!(
                "{detail}; the socket base directory is too long, point XDG_RUNTIME_DIR \
                 (or TMPDIR on macOS) at a shorter directory"
            ),
        },
        other => other,
    })?;
    Ok(fixed)
}

fn check_sun_len(path: &Path) -> Result<(), DriverctlError> {
    check_sun_len_max(path, MAX_SUN_PATH)
}

fn check_sun_len_max(path: &Path, max_len: usize) -> Result<(), DriverctlError> {
    let len = path.as_os_str().len();
    if len > max_len {
        return Err(DriverctlError::SocketPath {
            detail: format!(
                "{} is {len} bytes, over the {max_len}-byte unix socket limit",
                path.display()
            ),
        });
    }
    Ok(())
}

/// Refuse a path that holds something other than a socket; report whether a
/// stale socket is there to replace.
fn existing_socket(path: &Path) -> Result<bool, DriverctlError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => Ok(true),
        Ok(_) => Err(DriverctlError::SocketPath {
            detail: format!(
                "{} exists and is not a socket; refusing to replace it",
                path.display()
            ),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(&format!("stat {}", path.display()), e)),
    }
}

/// How long the stale-socket probe waits for `connect(2)` before it calls the
/// socket live (a full backlog blocks a connect; a dead socket refuses at once).
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Only `ECONNREFUSED` or `ENOENT` proves it stale; anything else counts as live. When in doubt,
/// leave it alone.
fn socket_is_live(path: &Path) -> bool {
    let (tx, rx) = mpsc::channel();
    let target = path.to_owned();
    let spawned = std::thread::Builder::new()
        .name("driverctl-probe".to_owned())
        .spawn(move || {
            let _ = tx.send(UnixStream::connect(&target).map(drop));
        });
    if spawned.is_err() {
        return true;
    }
    match rx.recv_timeout(PROBE_TIMEOUT) {
        Ok(Ok(())) | Err(_) => true,
        Ok(Err(e)) => !matches!(
            e.kind(),
            std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
        ),
    }
}

/// A socket at `path` is replaced only when nobody listens: an explicit `--sock` or a 32-bit hash
/// collision can make it another live run's.
fn replace_and_bind(sock: &Path, stale: bool) -> Result<UnixListener, DriverctlError> {
    if stale {
        if socket_is_live(sock) {
            return Err(DriverctlError::SocketPath {
                detail: format!(
                    "{} is a live socket (another server is listening); refusing to replace it",
                    sock.display()
                ),
            });
        }
        match fs::remove_file(sock) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(io_error(
                    &format!("remove stale socket {}", sock.display()),
                    e,
                ))
            }
        }
    }
    bind_private(sock)
}

/// Not via `umask(2)`, which is per process and races other threads: bind in a 0700 staging
/// directory, chmod 0600, hard-link into place. The staged path must fit `sun_path` too.
fn bind_private(path: &Path) -> Result<UnixListener, DriverctlError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = tempfile::Builder::new()
        .prefix(".b")
        .tempdir_in(parent)
        .map_err(|e| io_error(&format!("stage a bind in {}", parent.display()), e))?;
    fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))
        .map_err(|e| io_error("chmod the bind staging directory", e))?;
    let staged = staging.path().join("s");
    check_sun_len(&staged)?;
    let listener = UnixListener::bind(&staged)
        .map_err(|e| io_error(&format!("bind {}", staged.display()), e))?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o600))
        .map_err(|e| io_error("chmod the staged socket", e))?;
    // A hard link, unlike `rename`, fails with EEXIST instead of replacing a file or live socket
    // that appeared at `path`.
    fs::hard_link(&staged, path)
        .map_err(|e| io_error(&format!("publish the socket at {}", path.display()), e))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| io_error("set the listener non-blocking", e))?;
    Ok(listener)
}

/// **Call only while holding the run lock**: that makes unlinking a stale socket safe. The launcher
/// binds before recording the launch, so a refusal writes nothing.
pub(crate) fn bind_run_socket(sock: &Path) -> Result<UnixListener, DriverctlError> {
    check_sun_len(sock)?;
    let stale = existing_socket(sock)?;
    replace_and_bind(sock, stale)
}

/// Set by a second SIGTERM/SIGINT: teardown must then skip its grace periods.
static STOP_ESCALATED: AtomicBool = AtomicBool::new(false);

/// True after a second stop signal: waits for a graceful stop should be cut short.
pub(crate) fn stop_escalated() -> bool {
    STOP_ESCALATED.load(Ordering::SeqCst)
}

/// Record one stop signal: the first sets `stop`, any later one sets `escalated`.
fn note_stop_signal(stop: &AtomicBool, escalated: &AtomicBool) {
    if stop.swap(true, Ordering::SeqCst) {
        escalated.store(true, Ordering::SeqCst);
    }
}

/// Waits for the life of the process: tokio never uninstalls its `sigaction`, so a one-shot wait
/// would swallow later signals. No blocking calls (`tests/async_blocking_guard.rs`).
async fn wait_for_stop_signal(stop: Arc<AtomicBool>, ready: mpsc::Sender<Result<(), String>>) {
    use tokio::signal::unix::{signal, SignalKind};

    let handlers = signal(SignalKind::terminate())
        .and_then(|term| signal(SignalKind::interrupt()).map(|int| (term, int)));
    let (mut term, mut int) = match handlers {
        Ok(pair) => pair,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    loop {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        note_stop_signal(&stop, &STOP_ESCALATED);
    }
}

/// Install the SIGTERM/SIGINT handlers and return once they are registered, so a
/// signal sent after this returns is never lost.
pub(crate) fn install_signal_handlers(stop: &Arc<AtomicBool>) -> Result<(), DriverctlError> {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::clone(stop);
    std::thread::Builder::new()
        .name("driverctl-signals".to_owned())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            match runtime {
                Ok(runtime) => runtime.block_on(wait_for_stop_signal(stop, tx)),
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                }
            }
        })
        .map_err(|e| io_error("spawn the signal thread", e))?;
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(io_error("install signal handlers", e)),
        Err(e) => Err(io_error("install signal handlers", e)),
    }
}

/// Take the store mutex, recovering a poisoned one: a panic while handling one
/// request must not end the server.
pub(crate) fn lock_store(store: &Mutex<RunStore>) -> MutexGuard<'_, RunStore> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run `f`, turning a panic into the `internal: panic` reply.
fn answer(f: impl FnOnce() -> Response) -> Response {
    std::panic::catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Response::rejected("internal: panic"))
}

enum ReadError {
    TooLarge,
    /// Closed before any byte, or the read failed.
    Closed,
    TimedOut,
}

/// Reads to `\n` or EOF, at most [`MAX_REQUEST_BYTES`]. `total` bounds the whole read, so a
/// trickling client cannot hold its handler slot.
fn read_request(stream: &mut UnixStream, total: Duration) -> Result<Vec<u8>, ReadError> {
    let deadline = Instant::now() + total;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ReadError::TimedOut);
        }
        if stream.set_read_timeout(Some(left)).is_err() {
            return Err(ReadError::Closed);
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return if buf.is_empty() {
                    Err(ReadError::Closed)
                } else {
                    Ok(buf)
                };
            }
            Ok(n) => {
                let data = &chunk[..n];
                if let Some(end) = data.iter().position(|b| *b == b'\n') {
                    buf.extend_from_slice(&data[..end]);
                    return if buf.len() > MAX_REQUEST_BYTES {
                        Err(ReadError::TooLarge)
                    } else {
                        Ok(buf)
                    };
                }
                buf.extend_from_slice(data);
                if buf.len() > MAX_REQUEST_BYTES {
                    return Err(ReadError::TooLarge);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ReadError::TimedOut);
            }
            Err(_) => return Err(ReadError::Closed),
        }
    }
}

fn write_reply(stream: &mut UnixStream, reply: &Response) {
    let mut line = serde_json::to_string(reply)
        .unwrap_or_else(|_| r#"{"ok":false,"error":"internal: serialize"}"#.to_owned());
    line.push('\n');
    let _ = stream.write_all(line.as_bytes());
}

fn handle_connection(mut stream: UnixStream, store: &Mutex<RunStore>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(CONN_TIMEOUT));
    let reply = match read_request(&mut stream, CONN_TIMEOUT) {
        Ok(bytes) => answer(|| lock_store(store).handle_json(&bytes)),
        Err(ReadError::TooLarge) => Response::rejected("request too large"),
        Err(ReadError::TimedOut) => Response::rejected("timed out reading the request"),
        Err(ReadError::Closed) => return,
    };
    write_reply(&mut stream, &reply);
}

/// Decrements the in-flight count when a handler thread ends, however it ends.
struct InFlight(Arc<AtomicUsize>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Answer `busy` without reading the request and close.
fn refuse_busy(mut stream: UnixStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    write_reply(&mut stream, &Response::rejected("busy"));
}

fn accept_loop(
    listener: &UnixListener,
    store: &Arc<Mutex<RunStore>>,
    stop: &AtomicBool,
    in_flight: &Arc<AtomicUsize>,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    refuse_busy(stream);
                    continue;
                }
                let guard = InFlight(Arc::clone(in_flight));
                let store = Arc::clone(store);
                let spawned = std::thread::Builder::new()
                    .name("driverctl-conn".to_owned())
                    .spawn(move || {
                        let _guard = guard;
                        handle_connection(stream, &store);
                        drop(store);
                    });
                if let Err(e) = spawned {
                    eprintln!("driverctl serve: could not spawn a handler thread: {e}");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(e) => {
                eprintln!("driverctl serve: accept failed: {e}");
                std::thread::sleep(POLL);
            }
        }
    }
}

/// Shared by [`serve`]'s ticker and the launcher's monitor loop, about every [`TICK`].
pub(crate) fn tick_once(store: &Mutex<RunStore>, project: &Path) {
    // Scanned BEFORE taking the mutex, so a slow read of a driver-plantable file cannot stall
    // `handle_json`.
    let writes = scan_verifications(project);
    let mut guard = lock_store(store);
    if let Err(e) = guard.observe_verifications(&writes) {
        eprintln!("driverctl serve: gap scan failed: {e}");
    }
    guard.flush_heartbeat();
}

fn ticker(store: Arc<Mutex<RunStore>>, stop: Arc<AtomicBool>, project: PathBuf) {
    'outer: loop {
        let started = Instant::now();
        while started.elapsed() < TICK {
            if stop.load(Ordering::SeqCst) {
                break 'outer;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        tick_once(&store, &project);
    }
}

/// Wait up to [`CONN_TIMEOUT`] + 1 s for the in-flight handlers to finish.
fn drain_in_flight(in_flight: &AtomicUsize) {
    let deadline = Instant::now() + CONN_TIMEOUT + Duration::from_secs(1);
    while in_flight.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        std::thread::sleep(POLL);
    }
}

/// An accept loop on its own thread, for a process that embeds the store. Built by
/// [`spawn_accept_loop`].
pub(crate) struct EmbeddedServer {
    accept: JoinHandle<()>,
    in_flight: Arc<AtomicUsize>,
}

impl EmbeddedServer {
    /// Wait for the accept thread (the caller has set the stop flag), then let the
    /// handlers in flight finish, as [`serve`] does at shutdown.
    pub(crate) fn shutdown(self) {
        let _ = self.accept.join();
        drain_in_flight(&self.in_flight);
    }
}

/// The listener drops when the loop sees `stop`. The launcher embeds the store because its own run
/// lock would refuse a spawned `serve`.
pub(crate) fn spawn_accept_loop(
    listener: UnixListener,
    store: Arc<Mutex<RunStore>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<EmbeddedServer> {
    let in_flight = Arc::new(AtomicUsize::new(0));
    let accept = {
        let in_flight = Arc::clone(&in_flight);
        std::thread::Builder::new()
            .name("driverctl-accept".to_owned())
            .spawn(move || accept_loop(&listener, &store, &stop, &in_flight))?
    };
    Ok(EmbeddedServer { accept, in_flight })
}

/// Records the stop with `reason` and unlinks the socket this process bound, while the run lock is
/// still held.
fn abort_startup(store: &Mutex<RunStore>, sock: &Path, reason: &str) {
    if let Err(e) = lock_store(store).set_terminal(TerminalStatus::Stopped, reason) {
        eprintln!("driverctl serve: could not record the failed start: {e}");
    }
    let _ = fs::remove_file(sock);
}

/// A run the driver paused stays paused. Not in `set_terminal`: the launcher's `stop:user` must
/// override a pause.
fn record_stop(store: &mut RunStore) -> Result<(), StoreError> {
    let state = store.state();
    if state.ended_by_driver && state.status == RunStatus::Paused {
        return store.end_launch(None);
    }
    store
        .set_terminal(TerminalStatus::Stopped, "serve:signal")
        .map(|_| ())
}

/// Serve one run until SIGTERM or SIGINT. See the module header for the order.
pub fn serve(opts: ServeOptions) -> Result<(), DriverctlError> {
    let (run_dir, run_id) = validate_run_dir(&opts.project, &opts.run_dir)?;
    let project = fs::canonicalize(&opts.project)
        .map_err(|e| io_error(&format!("project {}", opts.project.display()), e))?;

    // The run lock first: nothing below touches a socket path before this.
    let lock = acquire_at_with_retry(
        &run_lock_path(&run_dir),
        &run_id,
        std::process::id(),
        ACQUIRE_RETRY_BUDGET,
    )
    .map_err(|e| match e {
        LockError::Unavailable { detail } => DriverctlError::Io {
            detail: format!("run lock: {detail}"),
        },
        held => DriverctlError::Locked {
            detail: held.to_string(),
        },
    })?;

    // Guarded open: a FIFO or symlink planted at the name refuses the start instead of hanging or
    // writing through it.
    ensure_lock_file(&direction_lock_path(&run_dir))
        .map_err(|e| io_error("create DIRECTION.lock", e))?;
    if let Err(e) = sweep_stale_temps(&run_dir, STALE_TEMP_AGE) {
        eprintln!("driverctl serve: could not sweep stale temps: {e}");
    }

    let stop = Arc::new(AtomicBool::new(false));
    install_signal_handlers(&stop)?;

    // Resolve and vet the socket path before `running` is written, so a refusal
    // leaves no half-registered launch behind.
    let sock = match &opts.sock {
        Some(path) => {
            check_sun_len(path)?;
            path.clone()
        }
        None => socket_path(&run_id, &run_dir)?,
    };
    let stale = existing_socket(&sock)?;

    let mut store = RunStore::open(&run_dir, &project, lock)?;
    store.begin_launch(LaunchSpec {
        launcher_mode: "standalone".to_owned(),
        driver: Some(DriverSpec {
            model: None,
            mode: "headless".to_owned(),
        }),
        ..LaunchSpec::default()
    })?;

    // We hold the lock: only now may a stale socket be replaced.
    let listener = replace_and_bind(&sock, stale);
    let listener = match listener {
        Ok(listener) => listener,
        Err(e) => {
            let _ = store.set_terminal(TerminalStatus::Stopped, "serve:bind-failed");
            return Err(e);
        }
    };

    let scan_root = store.project().to_owned();
    let store = Arc::new(Mutex::new(store));
    let spawned = {
        let store = Arc::clone(&store);
        let stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("driverctl-ticker".to_owned())
            .spawn(move || ticker(store, stop, scan_root))
    };
    let ticker_handle: JoinHandle<()> = match spawned {
        Ok(handle) => handle,
        Err(e) => {
            // `running` is written and the socket bound: undo both, so a run that never served is
            // not left `running` with a stale socket.
            drop(listener);
            abort_startup(&store, &sock, "serve:startup-failed");
            return Err(io_error("spawn the ticker", e));
        }
    };

    eprintln!("driverctl serve: listening on {}", sock.display());
    let in_flight = Arc::new(AtomicUsize::new(0));
    accept_loop(&listener, &store, &stop, &in_flight);

    // Stop accepting, let handlers finish, write the terminal status, unlink the socket, release
    // the lock LAST.
    drop(listener);
    let _ = ticker_handle.join();
    drain_in_flight(&in_flight);
    if let Err(e) = record_stop(&mut lock_store(&store)) {
        eprintln!("driverctl serve: could not record the stop: {e}");
    }
    let _ = fs::remove_file(&sock);
    match Arc::try_unwrap(store) {
        Ok(mutex) => drop(mutex.into_inner().unwrap_or_else(PoisonError::into_inner)),
        // A handler is still running past its timeouts: the process exits right
        // after this returns, and the kernel releases the lock then.
        Err(_still_shared) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A project with `drivers/<id>` for each id, returned with the project root.
    fn project_with_runs(ids: &[&str]) -> (TempDir, PathBuf) {
        let td = TempDir::new().unwrap();
        let drivers = td.path().join(DRIVERS_REL);
        fs::create_dir_all(&drivers).unwrap();
        for id in ids {
            fs::create_dir_all(drivers.join(id)).unwrap();
        }
        let project = td.path().to_path_buf();
        (td, project)
    }

    fn runtime_dir() -> TempDir {
        TempDir::new().unwrap()
    }

    #[test]
    fn run_id_pattern_accepts_ordinary_ids() {
        for id in ["r27", "s003-r261a", "a", "run_1.b", &"a".repeat(80)] {
            assert!(valid_run_id(id), "{id:?} should be valid");
        }
    }

    #[test]
    fn run_id_pattern_refuses_path_shaped_and_oversized_ids() {
        for id in [
            "..",
            ".",
            "a b",
            "-x",
            ".hidden",
            "a/b",
            "",
            "a\nb",
            &"a".repeat(81),
        ] {
            assert!(!valid_run_id(id), "{id:?} should be refused");
        }
    }

    #[test]
    fn validate_run_dir_accepts_a_run_directly_under_drivers() {
        let (_td, project) = project_with_runs(&["r27"]);
        let run_dir = project.join(DRIVERS_REL).join("r27");
        let (canonical, id) = validate_run_dir(&project, &run_dir).unwrap();
        assert_eq!(id, "r27");
        assert_eq!(canonical, fs::canonicalize(&run_dir).unwrap());
    }

    #[test]
    fn validate_run_dir_refuses_bad_ids_before_looking_at_the_filesystem() {
        let (_td, project) = project_with_runs(&["a b", "-x"]);
        let drivers = project.join(DRIVERS_REL);
        let long = "a".repeat(81);
        fs::create_dir_all(drivers.join(&long)).unwrap();
        for id in ["..", "a b", "-x", long.as_str()] {
            let err = validate_run_dir(&project, &drivers.join(id)).unwrap_err();
            assert!(
                matches!(err, DriverctlError::InvalidRunDir { .. }),
                "{id:?}: {err:?}"
            );
            assert_eq!(err.exit_code(), 1);
        }
    }

    #[test]
    fn validate_run_dir_refuses_a_directory_outside_drivers() {
        let (td, project) = project_with_runs(&["r27"]);
        let outside = td.path().join("elsewhere/r27");
        fs::create_dir_all(&outside).unwrap();
        let err = validate_run_dir(&project, &outside).unwrap_err();
        assert!(err.to_string().contains("not directly under"), "{err}");

        // Two levels down is not "directly under" either.
        let nested = project.join(DRIVERS_REL).join("r27").join("inner");
        fs::create_dir_all(&nested).unwrap();
        assert!(validate_run_dir(&project, &nested).is_err());
    }

    #[test]
    fn validate_run_dir_refuses_a_symlink_that_leaves_drivers() {
        let (td, project) = project_with_runs(&[]);
        let outside = td.path().join("elsewhere/r99");
        fs::create_dir_all(&outside).unwrap();
        let link = project.join(DRIVERS_REL).join("linked");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(validate_run_dir(&project, &link).is_err());
    }

    #[test]
    fn validate_run_dir_refuses_a_missing_run_dir_and_a_missing_project() {
        let (_td, project) = project_with_runs(&[]);
        let missing = project.join(DRIVERS_REL).join("nope");
        assert!(validate_run_dir(&project, &missing).is_err());
        let (_td2, project2) = project_with_runs(&["r27"]);
        let run_dir = project2.join(DRIVERS_REL).join("r27");
        assert!(validate_run_dir(&project2.join("absent"), &run_dir).is_err());
    }

    #[test]
    fn socket_path_names_the_run_and_a_stable_hash_of_the_run_dir() {
        let rt = runtime_dir();
        let run_dir = Path::new("/projects/a/.planning/meta-manager/drivers/r27");
        let first = socket_path_in(Some(rt.path()), "r27", run_dir).unwrap();
        let again = socket_path_in(Some(rt.path()), "r27", run_dir).unwrap();
        assert_eq!(first, again, "the hash is stable");

        let name = first.file_name().unwrap().to_str().unwrap();
        let (id, rest) = name.split_once('-').unwrap();
        assert_eq!(id, "r27");
        let hash = rest.strip_suffix(".sock").expect("a .sock suffix");
        assert_eq!(hash.len(), 8);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()), "{hash}");
        assert_eq!(first.parent().unwrap(), rt.path().join(SOCKET_DIR_NAME));

        // The same run id in another project gets another socket.
        let other = socket_path_in(
            Some(rt.path()),
            "r27",
            Path::new("/projects/b/.planning/meta-manager/drivers/r27"),
        )
        .unwrap();
        assert_ne!(first, other);
    }

    #[test]
    fn socket_path_creates_the_directory_0700() {
        let rt = runtime_dir();
        socket_path_in(Some(rt.path()), "r27", Path::new("/p/r27")).unwrap();
        let meta = fs::metadata(rt.path().join(SOCKET_DIR_NAME)).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o700);
    }

    #[test]
    fn socket_path_without_a_runtime_dir_is_a_typed_refusal_naming_the_variable() {
        let err = socket_path_in(None, "r27", Path::new("/p/r27")).unwrap_err();
        assert!(matches!(err, DriverctlError::SocketPath { .. }));
        let text = err.to_string();
        assert!(text.contains("XDG_RUNTIME_DIR"), "{text}");
        assert!(text.contains("/tmp"), "{text}");
    }

    #[test]
    fn socket_path_refuses_a_relative_runtime_dir() {
        let err =
            socket_path_in(Some(Path::new("run/user")), "r27", Path::new("/p/r27")).unwrap_err();
        assert!(err.to_string().contains("absolute"), "{err}");
    }

    #[test]
    fn socket_path_refuses_a_group_or_other_accessible_directory() {
        for mode in [0o770, 0o750, 0o705, 0o707] {
            let rt = runtime_dir();
            let dir = rt.path().join(SOCKET_DIR_NAME);
            fs::create_dir(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
            let err = socket_path_in(Some(rt.path()), "r27", Path::new("/p/r27")).unwrap_err();
            assert!(
                err.to_string().contains("group or others"),
                "mode {mode:o}: {err}"
            );
        }
    }

    #[test]
    fn socket_path_accepts_a_pre_existing_private_directory() {
        let rt = runtime_dir();
        let dir = rt.path().join(SOCKET_DIR_NAME);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(socket_path_in(Some(rt.path()), "r27", Path::new("/p/r27")).is_ok());
    }

    #[test]
    fn socket_path_refuses_a_symlink_in_place_of_the_directory() {
        let rt = runtime_dir();
        let real = rt.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&real, rt.path().join(SOCKET_DIR_NAME)).unwrap();
        let err = socket_path_in(Some(rt.path()), "r27", Path::new("/p/r27")).unwrap_err();
        assert!(err.to_string().contains("not a real directory"), "{err}");
    }

    #[test]
    fn socket_path_refuses_a_path_over_the_unix_limit() {
        let rt = runtime_dir();
        let long_id = "r".repeat(80);
        // Long enough that even the fixed-length name overflows, whatever the
        // host TMPDIR length.
        let nested = rt.path().join("x".repeat(MAX_SUN_PATH));
        fs::create_dir(&nested).unwrap();
        let err = socket_path_in(Some(&nested), &long_id, Path::new("/p/r")).unwrap_err();
        assert!(err.to_string().contains(&MAX_SUN_PATH.to_string()), "{err}");
        // Refused before the directory was created.
        assert!(!nested.join(SOCKET_DIR_NAME).exists());
    }

    #[test]
    fn a_path_of_exactly_107_bytes_passes_the_length_check() {
        let exact = PathBuf::from(format!("/{}", "a".repeat(MAX_SUN_PATH - 1)));
        assert_eq!(exact.as_os_str().len(), MAX_SUN_PATH);
        assert!(check_sun_len(&exact).is_ok());
        let over = PathBuf::from(format!("/{}", "a".repeat(MAX_SUN_PATH)));
        assert!(check_sun_len(&over).is_err());
    }

    fn base(
        xdg: Option<&str>,
        tmp: Option<&str>,
        allow_tmpdir: bool,
    ) -> Result<PathBuf, DriverctlError> {
        socket_base_dir(
            xdg.map(std::ffi::OsStr::new),
            tmp.map(std::ffi::OsStr::new),
            allow_tmpdir,
        )
    }

    #[test]
    fn socket_base_prefers_xdg_runtime_dir_on_every_platform() {
        for allow in [false, true] {
            let got = base(Some("/run/user/1000"), Some("/var/folders/ab/cd/T/"), allow).unwrap();
            assert_eq!(got, PathBuf::from("/run/user/1000"));
        }
    }

    #[test]
    fn socket_base_ignores_tmpdir_off_macos() {
        for xdg in [None, Some("")] {
            let err = base(xdg, Some("/var/folders/ab/cd/T/"), false).unwrap_err();
            assert!(matches!(err, DriverctlError::SocketPath { .. }));
            let text = err.to_string();
            assert!(text.contains("XDG_RUNTIME_DIR"), "{text}");
            assert!(text.contains("/tmp"), "{text}");
            assert!(!text.contains("TMPDIR"), "{text}");
        }
    }

    #[test]
    fn socket_base_falls_back_to_an_absolute_tmpdir_when_allowed() {
        for xdg in [None, Some("")] {
            let got = base(xdg, Some("/var/folders/ab/cd/T/"), true).unwrap();
            assert_eq!(got, PathBuf::from("/var/folders/ab/cd/T/"));
        }
    }

    #[test]
    fn socket_base_refuses_a_relative_tmpdir() {
        let err = base(None, Some("tmp/x"), true).unwrap_err();
        assert!(matches!(err, DriverctlError::SocketPath { .. }));
        let text = err.to_string();
        assert!(text.contains("TMPDIR"), "{text}");
        assert!(text.contains("absolute"), "{text}");
    }

    #[test]
    fn socket_base_with_neither_variable_names_both_and_never_tmp() {
        for xdg in [None, Some("")] {
            for tmp in [None, Some("")] {
                let err = base(xdg, tmp, true).unwrap_err();
                assert!(matches!(err, DriverctlError::SocketPath { .. }));
                let text = err.to_string();
                assert!(text.contains("XDG_RUNTIME_DIR"), "{text}");
                assert!(text.contains("TMPDIR"), "{text}");
                assert!(text.contains("/tmp"), "{text}");
            }
        }
    }

    #[test]
    fn socket_base_refuses_a_relative_xdg_runtime_dir_without_falling_back() {
        let err = base(Some("run/user"), Some("/var/folders/ab/cd/T/"), true).unwrap_err();
        assert!(matches!(err, DriverctlError::SocketPath { .. }));
        let text = err.to_string();
        assert!(text.contains("XDG_RUNTIME_DIR"), "{text}");
        assert!(text.contains("absolute"), "{text}");
    }

    #[test]
    fn a_tmpdir_base_gets_the_same_private_directory_checks() {
        let rt = runtime_dir();
        let tmp = rt.path().to_str().unwrap();
        let resolved = base(None, Some(tmp), true).unwrap();
        let sock = socket_path_in(Some(&resolved), "r27", Path::new("/p/r27")).unwrap();
        assert_eq!(sock.parent().unwrap(), rt.path().join(SOCKET_DIR_NAME));
        let meta = fs::metadata(rt.path().join(SOCKET_DIR_NAME)).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o700);

        // A pre-created group-accessible subdir under a TMPDIR base is refused.
        let rt2 = runtime_dir();
        let dir = rt2.path().join(SOCKET_DIR_NAME);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o770)).unwrap();
        let resolved2 = base(None, Some(rt2.path().to_str().unwrap()), true).unwrap();
        let err = socket_path_in(Some(&resolved2), "r27", Path::new("/p/r27")).unwrap_err();
        assert!(err.to_string().contains("group or others"), "{err}");
    }

    /// A stock-shaped macOS `$TMPDIR` (49 bytes, with the trailing slash).
    const STOCK_MACOS_TMPDIR: &str = "/var/folders/zz/zyxvpxvq6csfxvn_n0000000000000/T/";

    fn is_lower_hex16(stem: &str) -> bool {
        stem.len() == 16
            && stem
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    #[test]
    fn the_d21_name_is_kept_when_it_fits_exactly() {
        let run_dir = Path::new("/projects/a/.planning/meta-manager/drivers/x");

        let id62 = "a".repeat(62);
        let linux = default_socket_file(
            Path::new("/run/user/1000"),
            &id62,
            run_dir,
            LINUX_MAX_SUN_PATH,
        )
        .unwrap();
        assert_eq!(
            linux,
            PathBuf::from(format!(
                "/run/user/1000/gsdmm-driverctl/{id62}-{}.sock",
                hash8(run_dir)
            ))
        );
        assert_eq!(linux.as_os_str().len(), LINUX_MAX_SUN_PATH);

        let id24 = "a".repeat(24);
        let mac = default_socket_file(
            Path::new(STOCK_MACOS_TMPDIR),
            &id24,
            run_dir,
            MACOS_MAX_SUN_PATH,
        )
        .unwrap();
        assert_eq!(
            mac,
            PathBuf::from(format!(
                "{STOCK_MACOS_TMPDIR}gsdmm-driverctl/{id24}-{}.sock",
                hash8(run_dir)
            ))
        );
        assert_eq!(mac.as_os_str().len(), MACOS_MAX_SUN_PATH);
    }

    #[test]
    fn one_byte_over_the_limit_gives_the_fixed_length_name() {
        let run_dir = Path::new("/projects/a/.planning/meta-manager/drivers/x");
        for (base, id_len, max) in [
            ("/run/user/1000", 63, LINUX_MAX_SUN_PATH),
            (STOCK_MACOS_TMPDIR, 25, MACOS_MAX_SUN_PATH),
        ] {
            let id = "a".repeat(id_len);
            let got = default_socket_file(Path::new(base), &id, run_dir, max).unwrap();
            assert_eq!(
                got.parent().unwrap(),
                Path::new(base).join(SOCKET_DIR_NAME),
                "same private directory"
            );
            let stem = got.file_stem().unwrap().to_str().unwrap();
            assert!(is_lower_hex16(stem), "{stem}");
            assert_eq!(got.extension().unwrap(), "sock");
            assert!(got.as_os_str().len() <= max);
        }
    }

    #[test]
    fn a_long_run_id_under_a_stock_macos_tmpdir_fits() {
        let tmp = base(None, Some(STOCK_MACOS_TMPDIR), true).unwrap();
        let id = "a".repeat(80);
        let got = default_socket_file(
            &tmp,
            &id,
            Path::new("/projects/a/.planning/meta-manager/drivers/x"),
            MACOS_MAX_SUN_PATH,
        )
        .unwrap();
        assert_eq!(got.as_os_str().len(), 86);
        assert_eq!(got.parent().unwrap(), tmp.join(SOCKET_DIR_NAME));
        let stem = got.file_stem().unwrap().to_str().unwrap();
        assert!(is_lower_hex16(stem), "{stem}");
        assert!(!stem.contains('-'), "{stem}");
    }

    #[test]
    fn the_fixed_length_name_is_deterministic_and_input_sensitive() {
        let id = "a".repeat(80);
        let dir_a = Path::new("/projects/a/.planning/meta-manager/drivers/x");
        let dir_b = Path::new("/projects/b/.planning/meta-manager/drivers/x");
        let pick = |id: &str, dir: &Path| {
            default_socket_file(Path::new(STOCK_MACOS_TMPDIR), id, dir, MACOS_MAX_SUN_PATH).unwrap()
        };
        assert_eq!(pick(&id, dir_a), pick(&id, dir_a));
        assert_ne!(pick(&id, dir_a), pick(&id, dir_b), "another run dir");
        assert_ne!(
            pick(&id, dir_a),
            pick(&"b".repeat(80), dir_a),
            "another run id"
        );
    }

    #[test]
    fn socket_name_hash_is_pinned_by_a_golden_value() {
        // printf 'r27\000/p/r27' | sha256sum | cut -c1-16
        assert_eq!(
            socket_name_hash("r27", Path::new("/p/r27")),
            "b3a230fed1e52760"
        );
    }

    #[test]
    fn a_base_of_65_bytes_fits_the_fixed_length_name_and_66_is_refused() {
        let id = "a".repeat(80);
        let run_dir = Path::new("/p/r");
        let fits = PathBuf::from(format!("/{}", "b".repeat(64)));
        assert_eq!(fits.as_os_str().len(), 65);
        let got = default_socket_file(&fits, &id, run_dir, MACOS_MAX_SUN_PATH).unwrap();
        assert_eq!(got.as_os_str().len(), MACOS_MAX_SUN_PATH);

        let over = PathBuf::from(format!("/{}", "b".repeat(65)));
        assert_eq!(over.as_os_str().len(), 66);
        let err = default_socket_file(&over, &id, run_dir, MACOS_MAX_SUN_PATH).unwrap_err();
        assert!(matches!(err, DriverctlError::SocketPath { .. }));
        assert!(err.to_string().contains("103"), "{err}");
    }

    #[test]
    fn socket_path_in_gives_a_long_run_id_the_fixed_length_name() {
        let rt = runtime_dir();
        let id = "a".repeat(80);
        let run_dir = Path::new("/projects/a/.planning/meta-manager/drivers/x");
        let got = socket_path_in(Some(rt.path()), &id, run_dir).unwrap();
        assert_eq!(
            got,
            default_socket_file(rt.path(), &id, run_dir, MAX_SUN_PATH).unwrap()
        );
        assert!(got.as_os_str().len() <= MAX_SUN_PATH);
        let meta = fs::metadata(rt.path().join(SOCKET_DIR_NAME)).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o700);
    }

    #[test]
    fn only_a_held_lock_exits_3() {
        let locked = DriverctlError::Locked {
            detail: String::new(),
        };
        assert_eq!(locked.exit_code(), 3);
        for other in [
            DriverctlError::InvalidRunDir {
                detail: String::new(),
            },
            DriverctlError::SocketPath {
                detail: String::new(),
            },
            DriverctlError::Io {
                detail: String::new(),
            },
            DriverctlError::Store {
                detail: String::new(),
            },
        ] {
            assert_eq!(other.exit_code(), 1, "{other:?}");
        }
    }

    #[test]
    fn a_panic_while_handling_a_request_is_answered_internal() {
        let reply = answer(|| panic!("boom"));
        assert_eq!(reply, Response::rejected("internal: panic"));
        assert_eq!(answer(Response::ok), Response::ok());
    }

    #[test]
    fn wr01_a_trickling_client_hits_the_total_deadline() {
        let (mut server, mut client) = UnixStream::pair().unwrap();
        // One byte every 20 ms, never a newline: a 200 ms per-read timeout would never fire, only a
        // total deadline does.
        let writer = std::thread::spawn(move || {
            for _ in 0..150 {
                if client.write_all(b"x").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let out = read_request(&mut server, Duration::from_millis(200));
        drop(server);
        let _ = writer.join();
        assert!(matches!(out, Err(ReadError::TimedOut)));
    }

    #[test]
    fn wr01_a_prompt_request_is_still_read() {
        let (mut server, mut client) = UnixStream::pair().unwrap();
        client.write_all(b"{\"op\":\"x\"}\nrest").unwrap();
        let got = read_request(&mut server, Duration::from_secs(30));
        assert!(matches!(got, Ok(ref b) if b == br#"{"op":"x"}"#));
    }

    #[test]
    fn wr04_an_aborted_start_records_the_stop_and_unlinks_the_socket() {
        use crate::state_reader::driver_frontmatter::RunStatus;

        let (_td, project) = project_with_runs(&["r27"]);
        let run_dir = project.join(DRIVERS_REL).join("r27");
        let lock = acquire_at_with_retry(
            &run_lock_path(&run_dir),
            "r27",
            std::process::id(),
            ACQUIRE_RETRY_BUDGET,
        )
        .unwrap();
        let mut store = RunStore::open(&run_dir, &project, lock).unwrap();
        store.begin_launch(LaunchSpec::default()).unwrap();
        assert_eq!(store.state().status, RunStatus::Running);
        let sock = project.join("w.sock");
        drop(bind_private(&sock).unwrap());
        assert!(sock.exists());

        let store = Mutex::new(store);
        abort_startup(&store, &sock, "serve:startup-failed");

        assert!(!sock.exists(), "the bound socket is unlinked");
        let guard = lock_store(&store);
        assert_eq!(guard.state().status, RunStatus::Stopped);
        assert_eq!(
            guard.state().status_reason.as_deref(),
            Some("serve:startup-failed")
        );
    }

    #[test]
    fn wr05_a_live_socket_is_never_replaced() {
        let td = TempDir::new().unwrap();
        let sock = td.path().join("live.sock");
        let live = UnixListener::bind(&sock).unwrap();
        let stale = existing_socket(&sock).unwrap();
        assert!(stale, "the path holds a socket file");
        let err = replace_and_bind(&sock, stale).unwrap_err();
        assert!(matches!(err, DriverctlError::SocketPath { .. }), "{err:?}");
        assert!(err.to_string().contains("live"), "{err}");
        // The original server still owns the path: a client can still connect.
        assert!(UnixStream::connect(&sock).is_ok());
        drop(live);
    }

    fn staging_dirs_in(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".b"))
            .collect()
    }

    #[test]
    fn wr01_bind_private_never_replaces_a_file_that_appeared_after_vetting() {
        let td = TempDir::new().unwrap();
        let target = td.path().join("run.sock");
        fs::write(&target, b"precious").unwrap();
        let err = bind_private(&target).unwrap_err();
        assert!(err.to_string().contains("publish"), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"precious");
        assert!(
            staging_dirs_in(td.path()).is_empty(),
            "the staging directory must be gone: {:?}",
            staging_dirs_in(td.path())
        );
    }

    #[test]
    fn wr01_bind_private_never_replaces_a_live_socket_that_won_the_race() {
        let td = TempDir::new().unwrap();
        let target = td.path().join("run.sock");
        let first = UnixListener::bind(&target).unwrap();
        assert!(bind_private(&target).is_err());
        // The first listener still owns the name: a client reaches it.
        let client = UnixStream::connect(&target).unwrap();
        let (_accepted, _) = first.accept().unwrap();
        drop(client);
        assert!(staging_dirs_in(td.path()).is_empty());
    }

    #[test]
    fn wr01_the_published_socket_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let td = TempDir::new().unwrap();
        let target = td.path().join("run.sock");
        let listener = bind_private(&target).unwrap();
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(UnixStream::connect(&target).is_ok());
        assert!(staging_dirs_in(td.path()).is_empty());
        drop(listener);
    }

    #[test]
    fn wr05_a_dead_socket_file_is_replaced() {
        let td = TempDir::new().unwrap();
        let sock = td.path().join("dead.sock");
        drop(UnixListener::bind(&sock).unwrap());
        assert!(!socket_is_live(&sock));
        let listener = replace_and_bind(&sock, true).unwrap();
        assert!(UnixStream::connect(&sock).is_ok());
        drop(listener);
    }

    // Linux-only: it reads the umask from `/proc/self/status`, which macOS lacks.
    #[cfg(target_os = "linux")]
    #[test]
    fn cr01_bind_private_never_touches_the_process_umask_and_binds_concurrently() {
        use std::os::unix::fs::PermissionsExt;

        // Read from /proc, not `umask(2)`: swapping it here would race every other test thread.
        fn read_umask() -> String {
            fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find_map(|l| l.strip_prefix("Umask:").map(|v| v.trim().to_owned()))
                .expect("Umask: line in /proc/self/status")
        }
        let td = TempDir::new().unwrap();
        let before = read_umask();
        let dir = td.path().to_owned();
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    for j in 0..10 {
                        let sock = dir.join(format!("c{i}-{j}.sock"));
                        let listener = bind_private(&sock).unwrap();
                        let mode = fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
                        assert_eq!(mode, 0o600, "the socket is owner-only");
                        assert!(UnixStream::connect(&sock).is_ok());
                        drop(listener);
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().unwrap();
        }
        assert_eq!(read_umask(), before, "bind_private left the umask alone");
        let leftovers: Vec<_> = fs::read_dir(td.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".b"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "staging dirs are removed: {leftovers:?}"
        );
    }

    #[test]
    fn wr07_a_second_stop_signal_escalates() {
        let stop = AtomicBool::new(false);
        let escalated = AtomicBool::new(false);
        note_stop_signal(&stop, &escalated);
        assert!(
            stop.load(Ordering::SeqCst),
            "the first signal requests the stop"
        );
        assert!(!escalated.load(Ordering::SeqCst), "but does not escalate");
        note_stop_signal(&stop, &escalated);
        assert!(escalated.load(Ordering::SeqCst), "the second one escalates");
    }

    #[test]
    fn existing_socket_only_replaces_a_real_socket() {
        let td = TempDir::new().unwrap();
        let missing = td.path().join("none");
        assert!(!existing_socket(&missing).unwrap());

        let file = td.path().join("file");
        fs::write(&file, "x").unwrap();
        assert!(existing_socket(&file).is_err());
        assert!(file.exists(), "a refused path is left alone");

        let sock = td.path().join("s.sock");
        drop(UnixListener::bind(&sock).unwrap());
        assert!(existing_socket(&sock).unwrap());

        let link = td.path().join("link");
        std::os::unix::fs::symlink(&sock, &link).unwrap();
        assert!(existing_socket(&link).is_err(), "a symlink is not a socket");
    }
}
