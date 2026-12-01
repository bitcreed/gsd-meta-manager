#![cfg(target_os = "linux")]
// ============================================================================
// The in-sandbox bridge, end to end in CI (Phase 28.1, plan 05).
//
// Every test runs the REAL `gsd-meta-manager bridge` subcommand as a child
// process, against a real in-process `EgressServer` on a real unix socket and a
// plain-TCP stub standing in for `api.anthropic.com` (`Upstream::Plain`). There
// is no bwrap and no network: the bridge is what is under test, not the sandbox.
//
// Every wait is bounded and every bridge is killed (with its whole process
// group, so a `sleep 30` child does not outlive the test) when its guard drops,
// so a regression fails a test instead of hanging the suite.
//
// Ports. The bridge takes its port as an argument, so the harness picks one with
// `bind(:0)` and releases it before the bridge binds it. Another test, another
// test process or any other program on the host can take it in between. The
// harness therefore (1) restarts the bridge on a fresh port when it exits 70
// with its "cannot bind 127.0.0.1:<port>" line, and (2) only talks to a bridge
// once /proc shows that the bridge's own pid owns the LISTEN socket, so traffic
// never reaches a foreign listener. Production is not exposed to this: the
// launcher passes the fixed BRIDGE_PORT inside a private, empty network
// namespace.
// ============================================================================

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gsd_meta_manager::launcher::egress::upstream::Upstream;
use gsd_meta_manager::launcher::egress::{EgressHandle, EgressServer, EgressSpec, TokenProvider};
use tempfile::TempDir;

const REAL_TOKEN: &str = "BRIDGE-REAL-TOKEN-SENTINEL";
const DUMMY_TOKEN: &str = "sk-ant-oat01-DUMMY-placeholder-not-a-real-token";

/// The bound on every wait in this file.
const BOUND: Duration = Duration::from_secs(5);

// ----------------------------------------------------------------- the stub

/// A stand-in for `api.anthropic.com`: records each request head, answers `{}`.
struct Stub {
    addr: SocketAddr,
    heads: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    connections: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Stub {
    fn start() -> Stub {
        let listener = bind_ephemeral("bind the stub");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("addr");
        let heads = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let (heads_t, stop_t, connections_t) = (
            Arc::clone(&heads),
            Arc::clone(&stop),
            Arc::clone(&connections),
        );
        let thread = std::thread::spawn(move || loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    connections_t.fetch_add(1, Ordering::SeqCst);
                    let heads = Arc::clone(&heads_t);
                    std::thread::spawn(move || stub_connection(stream, &heads));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop_t.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        });
        Stub {
            addr,
            heads,
            stop,
            connections,
            thread: Some(thread),
        }
    }

    /// The request heads the stub received, in order.
    fn heads(&self) -> Vec<String> {
        self.heads.lock().expect("lock").clone()
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn stub_connection(mut stream: TcpStream, heads: &Mutex<Vec<String>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(BOUND));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let length = head
        .split("\r\n")
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| n.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while buf.len() < end + length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    heads.lock().expect("lock").push(head);
    let _ =
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
}

// --------------------------------------------------------- the egress server

/// A running egress server on a short socket path in a scratch directory.
struct Egress {
    /// Keeps the scratch directory (and so the socket path) alive.
    _dir: TempDir,
    sock: PathBuf,
    handle: Option<EgressHandle>,
}

/// A fresh short scratch directory (a unix socket path is limited to ~108 bytes).
fn scratch() -> TempDir {
    tempfile::Builder::new()
        .prefix("b")
        .tempdir_in("/tmp")
        .expect("a short temp dir")
}

fn start_egress_at(sock: &Path, stub: &Stub, log: PathBuf) -> EgressHandle {
    let listener = UnixListener::bind(sock).expect("bind the egress socket");
    EgressServer::start(
        listener,
        EgressSpec {
            allow_hosts: Vec::new(),
            token: TokenProvider::Static(REAL_TOKEN.to_owned()),
            upstream: Upstream::Plain(stub.addr),
            log_path: log,
        },
    )
    .expect("start the egress server")
}

impl Egress {
    fn start(stub: &Stub) -> Egress {
        let dir = scratch();
        let sock = dir.path().join("egress.sock");
        let handle = start_egress_at(&sock, stub, dir.path().join("egress.log"));
        Egress {
            _dir: dir,
            sock,
            handle: Some(handle),
        }
    }
}

impl Drop for Egress {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.stop();
        }
    }
}

// ------------------------------------------------------------- the bridge

/// How many times a lost port, or a refused `bind(:0)`, is retried before the
/// test fails.
const PORT_ATTEMPTS: usize = 10;

/// Bind a loopback listener on an ephemeral port. Under heavy parallel load the
/// kernel can answer `bind(:0)` with `EADDRINUSE`, so that is retried briefly.
fn bind_ephemeral(what: &str) -> TcpListener {
    let mut last = None;
    for _ in 0..PORT_ATTEMPTS {
        match TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => return listener,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("{what}: {e}"),
        }
    }
    panic!("{what}: {last:?} after {PORT_ATTEMPTS} attempts");
}

/// A loopback port that was free a moment ago: bind `:0`, read it, drop the
/// listener. It can be taken by anyone before the bridge binds it, so callers
/// use [`Bridge::listening`] or [`Bridge::run_to_exit`], which cope with that.
fn free_port() -> u16 {
    bind_ephemeral("bind :0").local_addr().expect("addr").port()
}

/// Whether process `pid` owns a LISTEN socket on `127.0.0.1:<port>`: the socket's
/// inode in `/proc/net/tcp` must be one of the process's open fds. A listener
/// held by anyone else does not count.
fn pid_listens_on(pid: u32, port: u16) -> bool {
    let local = format!("{:08X}:{:04X}", u32::from_ne_bytes([127, 0, 0, 1]), port);
    let Ok(table) = std::fs::read_to_string("/proc/net/tcp") else {
        return false;
    };
    let inodes: Vec<String> = table
        .lines()
        .skip(1)
        .filter_map(|row| {
            let cols: Vec<&str> = row.split_whitespace().collect();
            (cols.get(1) == Some(&local.as_str()) && cols.get(3) == Some(&"0A"))
                .then(|| format!("socket:[{}]", cols.get(9).copied().unwrap_or("")))
        })
        .collect();
    if inodes.is_empty() {
        return false;
    }
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    fds.flatten().any(|fd| {
        std::fs::read_link(fd.path())
            .map(|target| inodes.iter().any(|i| Path::new(i) == target))
            .unwrap_or(false)
    })
}

/// Whether a bridge that exited with `code` and `stderr` merely lost `port`
/// to someone else (its documented bind failure), as opposed to failing.
fn lost_the_port(code: Option<i32>, stderr: &str, port: u16) -> bool {
    code == Some(70) && stderr.contains(&format!("cannot bind 127.0.0.1:{port}"))
}

fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.code().or_else(|| status.signal().map(|s| 128 + s))
}

/// A running `gsd-meta-manager bridge`, killed with its process group on drop.
struct Bridge {
    child: Child,
    port: u16,
}

/// What a finished bridge left behind.
struct Finished {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Bridge {
    /// Start the real subcommand with `command` after `--`. The bridge leads its
    /// own process group so [`Drop`] can take its child down with it.
    fn start(port: u16, sock: &Path, command: &[&str]) -> Bridge {
        let child = Command::new(env!("CARGO_BIN_EXE_gsd-meta-manager"))
            .arg("bridge")
            .arg("--port")
            .arg(port.to_string())
            .arg("--sock")
            .arg(sock)
            .arg("--")
            .args(command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("start the bridge");
        Bridge { child, port }
    }

    /// Start a bridge that is confirmed to own its listening port. A port lost
    /// to someone else (exit 70 with the bind-failure line) is retried on a fresh
    /// one, up to [`PORT_ATTEMPTS`] times; any other early exit fails the test.
    fn listening(sock: &Path, command: &[&str]) -> Bridge {
        let mut lost = Vec::new();
        for _ in 0..PORT_ATTEMPTS {
            let port = free_port();
            let mut bridge = Bridge::start(port, sock, command);
            let deadline = Instant::now() + BOUND;
            loop {
                if let Some(status) = bridge.child.try_wait().expect("try_wait") {
                    let code = exit_code(status);
                    let stderr = read_all(bridge.child.stderr.take());
                    if lost_the_port(code, &stderr, port) {
                        lost.push(port);
                        break;
                    }
                    panic!("the bridge exited with {status} before listening: {stderr}");
                }
                if pid_listens_on(bridge.child.id(), port) {
                    return bridge;
                }
                assert!(
                    Instant::now() < deadline,
                    "the bridge never owned port {port} within {BOUND:?}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        panic!("the bridge lost every port it was given: {lost:?}");
    }

    /// Run a bridge that is expected to exit on its own and collect the result,
    /// restarting it on a fresh port when it lost its port to someone else.
    fn run_to_exit(sock: &Path, command: &[&str]) -> Finished {
        let mut lost = Vec::new();
        for _ in 0..PORT_ATTEMPTS {
            let port = free_port();
            let finished = Bridge::start(port, sock, command).finish();
            if lost_the_port(finished.code, &finished.stderr, port) {
                lost.push(port);
                continue;
            }
            return finished;
        }
        panic!("the bridge lost every port it was given: {lost:?}");
    }

    /// Connect to the bridge's port. Only call this once the bridge is known to
    /// own the listener ([`Bridge::listening`]).
    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect to the bridge");
        stream.set_read_timeout(Some(BOUND)).expect("timeout");
        stream
    }

    /// Wait up to [`BOUND`] for the bridge to exit; `None` if it is still running.
    fn wait_bounded(&mut self) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + BOUND;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait for the bridge to exit on its own and collect its output. A bridge
    /// still running after [`BOUND`] fails the test (and is killed on drop).
    fn finish(mut self) -> Finished {
        let status = self
            .wait_bounded()
            .unwrap_or_else(|| panic!("the bridge was still running after {BOUND:?}"));
        Finished {
            code: exit_code(status),
            stdout: read_all(self.child.stdout.take()),
            stderr: read_all(self.child.stderr.take()),
        }
    }

    /// Kill the bridge and its child, then collect what was written to stdout.
    fn kill_and_stdout(mut self) -> String {
        self.kill_group();
        let _ = self.child.wait();
        read_all(self.child.stdout.take())
    }

    fn kill_group(&mut self) {
        let pgid = self.child.id();
        let _ = Command::new("kill")
            .args(["-KILL", "--"])
            .arg(format!("-{pgid}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = self.child.kill();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.kill_group();
            let _ = self.child.wait();
        }
    }
}

fn read_all<R: Read>(pipe: Option<R>) -> String {
    let mut out = String::new();
    if let Some(mut pipe) = pipe {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        out = String::from_utf8_lossy(&bytes).into_owned();
    }
    out
}

/// `POST /v1/messages` the way Claude Code sends it: the dummy credential the
/// egress server replaces.
fn inference_request() -> Vec<u8> {
    let body = r#"{"model":"m","messages":[]}"#;
    format!(
        "POST /v1/messages HTTP/1.1\r\n\
         host: localhost:3128\r\n\
         authorization: Bearer {DUMMY_TOKEN}\r\n\
         anthropic-version: 2023-06-01\r\n\
         content-type: application/json\r\n\
         content-length: {}\r\n\
         connection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Send `request` on `client` and read until the far side closes.
fn exchange(mut client: TcpStream, request: &[u8]) -> String {
    client.write_all(request).expect("write the request");
    let mut out = Vec::new();
    let _ = client.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn status_line(response: &str) -> &str {
    response.split("\r\n").next().unwrap_or("")
}

// ------------------------------------------------------------------- tests

#[test]
fn the_bridge_pumps_tcp_to_the_egress_socket() {
    let stub = Stub::start();
    let egress = Egress::start(&stub);
    let bridge = Bridge::listening(&egress.sock, &["sh", "-c", "sleep 30"]);

    let response = exchange(bridge.connect(), &inference_request());

    assert!(
        status_line(&response).starts_with("HTTP/1.1 200"),
        "{response}"
    );
    assert!(response.ends_with("{}"), "{response}");
    let heads = stub.heads();
    assert_eq!(heads.len(), 1, "exactly one upstream request: {heads:?}");
    assert!(
        heads[0].contains(&format!("Bearer {REAL_TOKEN}")),
        "the stub did not see the injected token: {}",
        heads[0]
    );
    assert!(
        !heads[0].contains(DUMMY_TOKEN),
        "the client's credential reached the upstream: {}",
        heads[0]
    );
    drop(bridge);
}

#[test]
fn the_bridge_exits_with_its_childs_code() {
    let dir = scratch();
    let finished = Bridge::run_to_exit(&dir.path().join("no-socket"), &["sh", "-c", "exit 7"]);

    assert_eq!(finished.code, Some(7), "stderr: {}", finished.stderr);
}

/// The one-line stderr contract: exactly one `gsd-meta-manager bridge: ...` line.
fn assert_one_bridge_line(stderr: &str) {
    assert_eq!(stderr.lines().count(), 1, "stderr: {stderr:?}");
    assert!(
        stderr.starts_with("gsd-meta-manager bridge:"),
        "stderr: {stderr:?}"
    );
}

#[test]
fn a_child_killed_by_a_signal_exits_128_plus_the_signal() {
    let dir = scratch();
    let finished = Bridge::run_to_exit(
        &dir.path().join("no-socket"),
        &["sh", "-c", "kill -TERM $$"],
    );

    assert_eq!(finished.code, Some(143), "stderr: {}", finished.stderr);
    assert_eq!(finished.stdout, "");
}

#[test]
fn a_missing_child_program_fails_without_hanging() {
    let dir = scratch();
    let finished = Bridge::run_to_exit(
        &dir.path().join("no-socket"),
        &["/nonexistent/gsdmm-driver"],
    );

    assert_eq!(finished.code, Some(127), "stderr: {}", finished.stderr);
    assert_one_bridge_line(&finished.stderr);
    assert_eq!(finished.stdout, "");
}

#[test]
fn an_unrunnable_child_program_exits_126() {
    let dir = scratch();
    let not_executable = dir.path().join("driver");
    std::fs::write(&not_executable, "#!/bin/sh\nexit 0\n").expect("write the file");
    std::fs::set_permissions(&not_executable, std::fs::Permissions::from_mode(0o644))
        .expect("chmod 0644");
    let finished = Bridge::run_to_exit(
        &dir.path().join("no-socket"),
        &[not_executable.to_str().expect("utf-8 path")],
    );

    assert_eq!(finished.code, Some(126), "stderr: {}", finished.stderr);
    assert_one_bridge_line(&finished.stderr);
    assert_eq!(finished.stdout, "");
}

#[test]
fn a_busy_port_fails_before_starting_the_child() {
    let dir = scratch();
    let held = bind_ephemeral("hold a port");
    let port = held.local_addr().expect("addr").port();
    let marker = dir.path().join("child-ran");
    let bridge = Bridge::start(
        port,
        &dir.path().join("no-socket"),
        &["touch", marker.to_str().expect("utf-8 path")],
    );

    let finished = bridge.finish();

    assert_eq!(finished.code, Some(70), "stderr: {}", finished.stderr);
    assert_one_bridge_line(&finished.stderr);
    assert_eq!(finished.stdout, "");
    // Give a wrongly started child time to show itself before judging.
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "the child ran although the port was busy");
    drop(held);
}

#[test]
fn a_dead_egress_socket_drops_only_that_client() {
    let stub = Stub::start();
    let dir = scratch();
    let sock = dir.path().join("egress.sock");
    let bridge = Bridge::listening(&sock, &["sh", "-c", "sleep 30"]);

    // No server at the socket: the client is closed, not left hanging.
    let mut client = bridge.connect();
    let started = Instant::now();
    let _ = client.write_all(&inference_request());
    let mut buf = [0u8; 64];
    match client.read(&mut buf) {
        Ok(0) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
            ) => {}
        other => panic!("expected EOF or a reset for a dead egress socket, got {other:?}"),
    }
    assert!(started.elapsed() < BOUND, "the dead client was held open");
    assert_eq!(stub.connections(), 0, "nothing can have reached upstream");

    // The bridge survived: once the server answers, the next client is served.
    let handle = start_egress_at(&sock, &stub, dir.path().join("egress.log"));
    let response = exchange(bridge.connect(), &inference_request());
    assert!(
        status_line(&response).starts_with("HTTP/1.1 200"),
        "{response}"
    );
    assert_eq!(stub.heads().len(), 1);
    let _ = handle.stop();
    drop(bridge);
}

#[test]
fn the_bridge_writes_nothing_to_stdout() {
    let stub = Stub::start();
    let egress = Egress::start(&stub);
    let bridge = Bridge::listening(&egress.sock, &["sh", "-c", "sleep 30"]);

    let response = exchange(bridge.connect(), &inference_request());
    assert!(
        status_line(&response).starts_with("HTTP/1.1 200"),
        "{response}"
    );

    // Traffic has flowed; whatever the bridge printed would be on stdout by now.
    let stdout = bridge.kill_and_stdout();
    assert_eq!(stdout, "", "the bridge wrote to claude's stdout");
}
