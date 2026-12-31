//! The launcher-side egress server, the sandbox's only way out: an inference reverse proxy that
//! injects the run token, and a deny-by-default `CONNECT` proxy that dials only vetted public
//! addresses.
//! Decisions are pure ([`policy`]); each request is logged header-free BEFORE the client sees the
//! answer. Runs on its own thread and runtime.

pub mod http1;
pub mod log;
pub mod policy;
pub mod upstream;

use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{oneshot, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use self::http1::{Head, ReadError};
use self::log::{EgressLog, Kind};
use self::policy::{BodyVerdict, Target};
use self::upstream::{Connector, Upstream};

/// The one host inference goes to, and the host `CONNECT` never tunnels.
pub const INFERENCE_HOST: &str = "api.anthropic.com";

/// The next connection is answered `503`.
pub const MAX_CONNECTIONS: usize = 64;

const READY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a stopping server waits for a blocking call in flight.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// A client that does not read its error does not hold a permit forever.
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// Bounds request bodies in flight (weighted by [`BODY_WEIGHT`]): the proxy is outside the scope's
/// `MemoryMax`, so the driver could otherwise exhaust host memory. 512 MiB is about 4 maximum-size
/// bodies.
pub const BODY_MEMORY_BUDGET: u32 = 512 * 1024 * 1024;

const BODY_WEIGHT: usize = 4;

/// Then the request is answered `503`.
const BODY_BUDGET_WAIT: Duration = Duration::from_secs(10);

/// The longest a `CONNECT` tunnel may carry no byte in either direction.
pub const TUNNEL_IDLE: Duration = Duration::from_secs(300);

pub const TUNNEL_LIFETIME: Duration = Duration::from_secs(3600);

/// Generous: a non-streaming completion sends nothing until done, which can take minutes.
const UPSTREAM_IDLE: Duration = Duration::from_secs(600);

/// A client that stopped reading does not pin a connection slot.
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(60);

const RELAY_LIFETIME: Duration = Duration::from_secs(7200);

/// The run token as the proxy sees it. The driver never does.
#[derive(Clone)]
pub enum TokenProvider {
    /// A token that does not change (the stored `claude setup-token` token).
    Static(String),
    /// The host's access token: `initial` until a request finds a newer one in
    /// `<claude_dir>/.credentials.json`.
    Host {
        claude_dir: PathBuf,
        initial: String,
    },
}

impl fmt::Debug for TokenProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenProvider::Static(_) => f.write_str("Static(<redacted>)"),
            TokenProvider::Host { claude_dir, .. } => write!(
                f,
                "Host {{ claude_dir: {claude_dir:?}, initial: <redacted> }}"
            ),
        }
    }
}

#[derive(Clone)]
pub struct EgressSpec {
    /// Hosts a `CONNECT` may name; empty by default.
    pub allow_hosts: Vec<String>,
    pub token: TokenProvider,
    pub upstream: Upstream,
    pub log_path: PathBuf,
}

impl fmt::Debug for EgressSpec {
    // Hand-written so the token is never printed. Not `debug_struct`: `tests/spawn_seam_guard.rs`
    // reserves its `.finish()` spelling for the journal.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "EgressSpec {{ allow_hosts: {:?}, token: {:?}, upstream: {:?}, log_path: {:?} }}",
            self.allow_hosts, self.token, self.upstream, self.log_path
        )
    }
}

/// Read when the server stops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EgressStats {
    /// `/v1/messages`-family requests whose upstream status line arrived.
    pub inference_forwarded: u64,
    pub inference_denied: u64,
    pub connect_allowed: u64,
    pub connect_denied: u64,
}

#[derive(Default)]
struct Counters {
    inference_forwarded: AtomicU64,
    inference_denied: AtomicU64,
    connect_allowed: AtomicU64,
    connect_denied: AtomicU64,
}

impl Counters {
    fn snapshot(&self) -> EgressStats {
        EgressStats {
            inference_forwarded: self.inference_forwarded.load(Ordering::SeqCst),
            inference_denied: self.inference_denied.load(Ordering::SeqCst),
            connect_allowed: self.connect_allowed.load(Ordering::SeqCst),
            connect_denied: self.connect_denied.load(Ordering::SeqCst),
        }
    }
}

pub struct EgressServer;

impl EgressServer {
    /// Returns once accepting (at most 5 s), so the socket is live before the sandbox starts.
    /// `listener` is already bound.
    pub fn start(listener: StdUnixListener, spec: EgressSpec) -> io::Result<EgressHandle> {
        listener.set_nonblocking(true)?;
        let log = EgressLog::open(&spec.log_path)?;
        let counters = Arc::new(Counters::default());
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let thread_counters = Arc::clone(&counters);
        let thread = std::thread::Builder::new()
            .name("gsdmm-egress".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        runtime.block_on(run(
                            listener,
                            spec,
                            log,
                            stop_rx,
                            thread_counters,
                            ready_tx,
                        ));
                        // Dropping the runtime instead would wait without a limit for a
                        // name lookup or file read that has already started.
                        runtime.shutdown_timeout(SHUTDOWN_TIMEOUT);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                    }
                }
            })?;
        let handle = EgressHandle {
            stop: Some(stop_tx),
            thread: Some(thread),
            counters,
        };
        match ready_rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(e)) => Err(io::Error::other(format!("start the egress server: {e}"))),
            Err(e) => Err(io::Error::other(format!("start the egress server: {e}"))),
        }
    }
}

/// A running egress server. Dropping it stops the server too.
pub struct EgressHandle {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    counters: Arc<Counters>,
}

impl EgressHandle {
    /// Open connections are cut: no request outlives the handle. A started lookup or file read may
    /// run on briefly, its result unused.
    pub fn stop(mut self) -> EgressStats {
        self.shutdown();
        self.counters.snapshot()
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for EgressHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// `<dir of the driverctl socket>/egress-<hash8(run dir)>.sock`. `canonical_run_dir` must be
/// canonical for a stable hash.
pub fn socket_path_for(driverctl_sock: &Path, canonical_run_dir: &Path) -> PathBuf {
    let dir = driverctl_sock
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    dir.join(format!(
        "egress-{}.sock",
        crate::driverctl::serve::hash8(canonical_run_dir)
    ))
}

enum TokenState {
    Static(String),
    Host {
        claude_dir: PathBuf,
        /// The newest good token seen; the one used when the file is unreadable.
        last_good: tokio::sync::Mutex<String>,
    },
}

struct Ctx {
    token: TokenState,
    allow_hosts: Vec<String>,
    connector: Connector,
    counters: Arc<Counters>,
    log: EgressLog,
    /// What is left of [`BODY_MEMORY_BUDGET`].
    body_budget: Arc<Semaphore>,
}

impl Ctx {
    /// A host token is re-read on every request so a long run outlives the first one; an unreadable
    /// or nearly expired file keeps the last good value.
    async fn current_token(&self) -> String {
        match &self.token {
            TokenState::Static(token) => token.clone(),
            TokenState::Host {
                claude_dir,
                last_good,
            } => {
                let dir = claude_dir.clone();
                let fresh = tokio::task::spawn_blocking(move || {
                    crate::launcher::auth::host_access_token(&dir, chrono::Utc::now())
                })
                .await;
                let mut last_good = last_good.lock().await;
                if let Ok(Ok(token)) = fresh {
                    *last_good = token.value;
                }
                last_good.clone()
            }
        }
    }

    /// Log first, THEN answer, so the line exists when the client sees the answer.
    async fn deny(&self, client: &mut UnixStream, req: &Req, status: u16, reason: &str) {
        self.log
            .record(
                req.kind,
                &req.subject,
                &req.path,
                status,
                &format!("denied: {reason}"),
            )
            .await;
        send(client, &http1::error_response(status, reason)).await;
    }

    /// Counts a policy refusal (400, 403, 413) in `inference_denied`; a timeout or upstream fault
    /// is not one.
    async fn deny_inference(&self, client: &mut UnixStream, req: &Req, status: u16, reason: &str) {
        if matches!(status, 400 | 403 | 413) {
            self.counters
                .inference_denied
                .fetch_add(1, Ordering::SeqCst);
        }
        self.deny(client, req, status, reason).await;
    }
}

struct Req {
    kind: Kind,
    /// The method, or `CONNECT host:port`.
    subject: String,
    /// The path without its query, or `-`.
    path: String,
}

async fn run(
    listener: StdUnixListener,
    spec: EgressSpec,
    log: EgressLog,
    mut stop: oneshot::Receiver<()>,
    counters: Arc<Counters>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let listener = match tokio::net::UnixListener::from_std(listener) {
        Ok(listener) => listener,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let connector = match Connector::new(spec.upstream) {
        Ok(connector) => connector,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let token = match spec.token {
        TokenProvider::Static(token) => TokenState::Static(token),
        TokenProvider::Host {
            claude_dir,
            initial,
        } => TokenState::Host {
            claude_dir,
            last_good: tokio::sync::Mutex::new(initial),
        },
    };
    let ctx = Arc::new(Ctx {
        token,
        allow_hosts: spec.allow_hosts,
        connector,
        counters,
        log,
        body_budget: Arc::new(Semaphore::new(BODY_MEMORY_BUDGET as usize)),
    });
    let _ = ready.send(Ok(()));

    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut tasks: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => admit(stream, &permits, &ctx, &mut tasks),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
}

/// Serve `stream` if a connection slot is free, else answer `503` and close.
fn admit(stream: UnixStream, permits: &Arc<Semaphore>, ctx: &Arc<Ctx>, tasks: &mut JoinSet<()>) {
    match Arc::clone(permits).try_acquire_owned() {
        Ok(permit) => {
            let ctx = Arc::clone(ctx);
            tasks.spawn(handle(stream, ctx, permit));
        }
        Err(_) => {
            // A fresh socket's send buffer is empty: one non-blocking write lands or is dropped, so
            // the accept loop never waits.
            let _ = stream.try_write(&http1::error_response(
                503,
                "too many concurrent connections",
            ));
        }
    }
}

/// Within [`REPLY_TIMEOUT`], then close; failures are ignored.
async fn send(client: &mut UnixStream, bytes: &[u8]) {
    let _ = tokio::time::timeout(REPLY_TIMEOUT, async {
        client.write_all(bytes).await?;
        client.shutdown().await
    })
    .await;
}

async fn handle(mut client: UnixStream, ctx: Arc<Ctx>, _permit: OwnedSemaphorePermit) {
    let (head, leftover) = match http1::read_head(&mut client).await {
        Ok(read) => read,
        Err(e) => {
            // A connection without a complete head is not a request: answered if anyone is there,
            // not logged.
            if let Some((status, reason)) = read_error_reply(&e) {
                let req = Req {
                    kind: Kind::Refused,
                    subject: "-".to_owned(),
                    path: "-".to_owned(),
                };
                ctx.deny(&mut client, &req, status, reason).await;
            }
            return;
        }
    };
    match policy::classify_target(&head.method, &head.target) {
        Target::Inference { path, query } => {
            inference(&mut client, &ctx, &head, leftover, path, query).await;
        }
        Target::Connect { host, port } => {
            connect(&mut client, &ctx, leftover, host, port).await;
        }
        Target::Refuse(reason) => {
            let req = Req {
                kind: Kind::Refused,
                subject: head.method.clone(),
                path: head.target.split('?').next().unwrap_or("").to_owned(),
            };
            ctx.deny(&mut client, &req, 403, &reason).await;
        }
    }
}

/// `None` when the connection is already gone.
fn read_error_reply(e: &ReadError) -> Option<(u16, &'static str)> {
    match e {
        ReadError::Timeout => Some((408, "the request was not completed in time")),
        ReadError::HeadTooLarge => Some((431, "request head is too large")),
        ReadError::BodyTooLarge => Some((413, "request body is too large")),
        ReadError::Malformed(_) => Some((400, "request is not valid HTTP/1")),
        ReadError::Closed | ReadError::Io(_) => None,
    }
}

async fn inference(
    client: &mut UnixStream,
    ctx: &Ctx,
    head: &Head,
    leftover: Vec<u8>,
    path: String,
    query: Option<String>,
) {
    let req = Req {
        kind: Kind::Inference,
        subject: "POST".to_owned(),
        path: path.clone(),
    };
    let target = match &query {
        Some(query) => format!("{path}?{query}"),
        None => path,
    };
    let framing = match policy::framing_verdict(&head.headers) {
        Ok(framing) => framing,
        Err(denial) => {
            return ctx
                .deny_inference(client, &req, denial.status(), denial.reason())
                .await
        }
    };
    if policy::wants_continue(&head.headers) {
        // Answered here: the interim response never comes from the upstream.
        let sent = tokio::time::timeout(
            REPLY_TIMEOUT,
            client.write_all(b"HTTP/1.1 100 Continue\r\n\r\n"),
        )
        .await;
        if !matches!(sent, Ok(Ok(()))) {
            return;
        }
    }
    // Memory is reserved before the body is read, so bodies in flight stay within budget.
    let weight = body_weight(framing);
    let reserved = tokio::time::timeout(
        BODY_BUDGET_WAIT,
        Arc::clone(&ctx.body_budget).acquire_many_owned(weight),
    )
    .await;
    let Ok(Ok(reservation)) = reserved else {
        return ctx
            .deny_inference(client, &req, 503, "too many request bodies in flight")
            .await;
    };
    let body = match http1::read_body(client, leftover, framing).await {
        Ok(body) => body,
        Err(e) => {
            return match read_error_reply(&e) {
                Some((status, reason)) => ctx.deny_inference(client, &req, status, reason).await,
                None => {
                    ctx.log
                        .record(
                            req.kind,
                            &req.subject,
                            &req.path,
                            0,
                            "aborted: the client closed before the body was complete",
                        )
                        .await;
                }
            };
        }
    };
    if let BodyVerdict::Deny(reason) = policy::judge_body(&body) {
        return ctx.deny_inference(client, &req, 403, &reason).await;
    }
    let token = ctx.current_token().await;
    let headers = policy::forwarded_headers(&head.headers);
    let Some(request) = http1::request_bytes("POST", &target, &headers, &token, &body) else {
        return ctx
            .deny_inference(client, &req, 502, "no usable credential for the upstream")
            .await;
    };
    drop(body);
    let mut up = match ctx.connector.connect().await {
        Ok(up) => up,
        Err(_) => {
            return ctx
                .deny_inference(client, &req, 502, "the upstream is unreachable")
                .await
        }
    };
    if let Err((status, reason)) = send_request(&mut up, &request, http1::BODY_TIMEOUT).await {
        return ctx.deny_inference(client, &req, status, reason).await;
    }
    // The request is on the wire: free its memory while the response, which can take minutes, is
    // relayed.
    drop(request);
    drop(reservation);
    relay_response(&mut up, client, ctx, &req).await;
}

/// Until written, the request holds a connection slot and its share of [`BODY_MEMORY_BUDGET`], so
/// `limit` bounds that.
async fn send_request<W>(
    up: &mut W,
    request: &[u8],
    limit: Duration,
) -> Result<(), (u16, &'static str)>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    let written = tokio::time::timeout(limit, async {
        up.write_all(request).await?;
        up.flush().await
    })
    .await;
    match written {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err((502, "the upstream refused the request")),
        Err(_) => Err((504, "the upstream did not take the request in time")),
    }
}

/// Announced length (the maximum if chunked) times [`BODY_WEIGHT`], at least 1, at most the whole
/// budget.
fn body_weight(framing: policy::Framing) -> u32 {
    let announced = match framing {
        policy::Framing::Length(len) => usize::try_from(len).unwrap_or(usize::MAX),
        policy::Framing::Chunked => http1::BODY_MAX_BYTES,
    };
    let weight = announced
        .min(http1::BODY_MAX_BYTES)
        .saturating_mul(BODY_WEIGHT)
        .clamp(1, BODY_MEMORY_BUDGET as usize);
    u32::try_from(weight).unwrap_or(BODY_MEMORY_BUDGET)
}

fn parse_status(first: &[u8]) -> Option<u16> {
    let code = first.get(9..12)?;
    if first.get(8) != Some(&b' ') || !code.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(code).ok()?.parse().ok()
}

/// Bytes pass unread beyond the status line: the upstream was asked for `Connection: close`, so EOF
/// ends the response. The log line is written before the client gets the first byte.
async fn relay_response(
    up: &mut upstream::UpstreamStream,
    client: &mut UnixStream,
    ctx: &Ctx,
    req: &Req,
) {
    let mut chunk = [0u8; 8192];
    let mut first: Vec<u8> = Vec::new();
    // Read to the end of the status line, so a non-HTTP answer is not passed on as one.
    while !first.contains(&b'\n') && first.len() < chunk.len() {
        match tokio::time::timeout(UPSTREAM_IDLE, up.read(&mut chunk)).await {
            Ok(Ok(0) | Err(_)) => break,
            Ok(Ok(n)) => first.extend_from_slice(&chunk[..n]),
            Err(_) => {
                return ctx
                    .deny_inference(client, req, 504, "the upstream did not answer in time")
                    .await
            }
        }
    }
    if !first.starts_with(b"HTTP/1.") {
        return ctx
            .deny_inference(client, req, 502, "the upstream gave no valid response")
            .await;
    }
    ctx.counters
        .inference_forwarded
        .fetch_add(1, Ordering::SeqCst);
    ctx.log
        .record(
            req.kind,
            &req.subject,
            &req.path,
            parse_status(&first).unwrap_or(0),
            "forwarded",
        )
        .await;
    // No read, write or whole-response wait is unbounded, so a stalled peer cannot pin a connection
    // slot.
    let relayed = tokio::time::timeout(RELAY_LIFETIME, async {
        if !write_to_client(client, &first).await {
            return;
        }
        loop {
            match tokio::time::timeout(UPSTREAM_IDLE, up.read(&mut chunk)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    if !write_to_client(client, &chunk[..n]).await {
                        return;
                    }
                }
                // A TLS peer that closes without close_notify: the end of the stream.
                Ok(Err(_)) => break,
                Err(_) => return,
            }
        }
        let _ = tokio::time::timeout(CLIENT_WRITE_TIMEOUT, client.shutdown()).await;
    })
    .await;
    drop(relayed);
}

/// False when it failed or timed out ([`CLIENT_WRITE_TIMEOUT`]).
async fn write_to_client(client: &mut UnixStream, bytes: &[u8]) -> bool {
    matches!(
        tokio::time::timeout(CLIENT_WRITE_TIMEOUT, client.write_all(bytes)).await,
        Ok(Ok(()))
    )
}

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

/// One resolution, denied addresses dropped, a dial to the first vetted one, never a second
/// resolution (no rebinding). A refusal names the address class, never the address.
async fn connect(client: &mut UnixStream, ctx: &Ctx, leftover: Vec<u8>, host: String, port: u16) {
    let req = Req {
        kind: Kind::Connect,
        subject: format!("CONNECT {host}:{port}"),
        path: "-".to_owned(),
    };
    if let Err(denial) = policy::connect_verdict(&host, port, &ctx.allow_hosts) {
        ctx.counters.connect_denied.fetch_add(1, Ordering::SeqCst);
        return ctx
            .deny(client, &req, denial.status(), denial.reason())
            .await;
    }
    let resolved = tokio::time::timeout(
        RESOLVE_TIMEOUT,
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await;
    let addrs: Vec<SocketAddr> = match resolved {
        Ok(Ok(addrs)) => addrs.collect(),
        _ => {
            return ctx
                .deny(client, &req, 502, "the host could not be resolved")
                .await
        }
    };
    let mut first_class = None;
    let mut vetted = Vec::new();
    for addr in addrs {
        match policy::ip_denied(addr.ip()) {
            Some(class) => {
                first_class.get_or_insert(class);
            }
            None => vetted.push(addr),
        }
    }
    if vetted.is_empty() {
        return match first_class {
            Some(class) => {
                ctx.counters.connect_denied.fetch_add(1, Ordering::SeqCst);
                let reason = format!("the host resolves only to a {class} address");
                ctx.deny(client, &req, 403, &reason).await;
            }
            None => {
                ctx.deny(client, &req, 502, "the host did not resolve")
                    .await
            }
        };
    }
    let Ok(mut upstream) = upstream::dial_first(vetted, upstream::DIAL_TIMEOUT).await else {
        return ctx.deny(client, &req, 502, "the host is unreachable").await;
    };
    ctx.counters.connect_allowed.fetch_add(1, Ordering::SeqCst);
    ctx.log
        .record(req.kind, &req.subject, &req.path, 200, "allowed")
        .await;
    let accepted = tokio::time::timeout(
        REPLY_TIMEOUT,
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n"),
    )
    .await;
    if matches!(accepted, Ok(Ok(()))) {
        let _ = tunnel(client, &mut upstream, &leftover).await;
    }
}

/// `leftover` goes upstream first; returns the bytes copied after it. Ends `TimedOut` after
/// [`TUNNEL_IDLE`] without a byte either way or after [`TUNNEL_LIFETIME`].
pub async fn tunnel<C, U>(
    client: &mut C,
    upstream: &mut U,
    leftover: &[u8],
) -> io::Result<(u64, u64)>
where
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    U: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tunnel_within(client, upstream, leftover, TUNNEL_IDLE, TUNNEL_LIFETIME).await
}

fn timed_out(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, what.to_owned())
}

/// [`tunnel`] with the two limits as parameters (the test seam).
pub async fn tunnel_within<C, U>(
    client: &mut C,
    upstream: &mut U,
    leftover: &[u8],
    idle: Duration,
    lifetime: Duration,
) -> io::Result<(u64, u64)>
where
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    U: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let pumped = async {
        if !leftover.is_empty() {
            tokio::time::timeout(idle, upstream.write_all(leftover))
                .await
                .map_err(|_| timed_out("the tunnel stalled"))??;
        }
        let (mut client_read, mut client_write) = tokio::io::split(client);
        let (mut up_read, mut up_write) = tokio::io::split(upstream);
        let activity = Activity::new();
        let both = async {
            tokio::try_join!(
                pump(&mut client_read, &mut up_write, &activity),
                pump(&mut up_read, &mut client_write, &activity)
            )
        };
        tokio::select! {
            biased;
            result = both => result,
            () = activity.quiet_for(idle) => Err(timed_out("the tunnel was idle")),
        }
    };
    match tokio::time::timeout(lifetime, pumped).await {
        Ok(result) => result,
        Err(_) => Err(timed_out("the tunnel reached its lifetime")),
    }
}

/// Shared by both pumps, so a quiet direction does not end a transfer in the other one.
struct Activity {
    start: tokio::time::Instant,
    /// Milliseconds from `start` to the last byte moved.
    last_ms: AtomicU64,
}

impl Activity {
    fn new() -> Self {
        Activity {
            start: tokio::time::Instant::now(),
            last_ms: AtomicU64::new(0),
        }
    }

    fn mark(&self) {
        let ms = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last_ms.store(ms, Ordering::Relaxed);
    }

    async fn quiet_for(&self, idle: Duration) {
        loop {
            let last = self.start + Duration::from_millis(self.last_ms.load(Ordering::Relaxed));
            let limit = last + idle;
            if tokio::time::Instant::now() >= limit {
                return;
            }
            tokio::time::sleep_until(limit).await;
        }
    }
}

/// Shuts `to` down at EOF (a half-close, like `copy_bidirectional`). Marks `activity`; no limit of
/// its own.
async fn pump<R, W>(from: &mut R, to: &mut W, activity: &Activity) -> io::Result<u64>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = [0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            let _ = to.shutdown().await;
            return Ok(total);
        }
        activity.mark();
        // Not `write_all`: a slow reader that takes a part of the buffer is not idle.
        let mut rest = &buf[..n];
        while !rest.is_empty() {
            let written = to.write(rest).await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            activity.mark();
            rest = &rest[written..];
        }
        to.flush().await?;
        total += n as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn the_tunnel_sends_the_leftover_first_then_pumps_both_directions() {
        let (mut client_end, mut client_far) = duplex(1024);
        let (mut up_end, mut up_far) = duplex(1024);
        let pump =
            tokio::spawn(async move { tunnel(&mut client_end, &mut up_end, b"HELLO").await });

        let mut seen = [0u8; 5];
        up_far
            .read_exact(&mut seen)
            .await
            .expect("leftover reaches the upstream");
        assert_eq!(&seen, b"HELLO");

        client_far.write_all(b"ping").await.expect("client write");
        let mut seen = [0u8; 4];
        up_far
            .read_exact(&mut seen)
            .await
            .expect("client bytes reach the upstream");
        assert_eq!(&seen, b"ping");

        up_far.write_all(b"pong").await.expect("upstream write");
        client_far
            .read_exact(&mut seen)
            .await
            .expect("upstream bytes reach the client");
        assert_eq!(&seen, b"pong");

        drop(client_far);
        drop(up_far);
        let (to_upstream, to_client) = pump.await.expect("join").expect("a clean tunnel");
        assert_eq!((to_upstream, to_client), (4, 4));
    }

    #[tokio::test]
    async fn the_tunnel_ends_when_either_side_closes() {
        let (mut client_end, client_far) = duplex(64);
        let (mut up_end, mut up_far) = duplex(64);
        let pump = tokio::spawn(async move { tunnel(&mut client_end, &mut up_end, b"").await });
        drop(client_far);
        let mut rest = Vec::new();
        up_far
            .read_to_end(&mut rest)
            .await
            .expect("the upstream sees EOF");
        assert!(rest.is_empty());
        drop(up_far);
        pump.await.expect("join").expect("a clean close");
    }

    #[tokio::test]
    async fn a_request_the_upstream_does_not_take_is_refused_in_time() {
        let request = [b'x'; 256];
        let limit = Duration::from_millis(50);

        let (mut up, _unread) = duplex(64);
        let refused = send_request(&mut up, &request, limit).await;
        assert_eq!(refused.map_err(|(status, _)| status), Err(504));

        let (mut up, far) = duplex(64);
        drop(far);
        let refused = send_request(&mut up, &request, limit).await;
        assert_eq!(refused.map_err(|(status, _)| status), Err(502));

        let (mut up, mut far) = duplex(64);
        let reader = tokio::spawn(async move {
            let mut got = Vec::new();
            far.read_to_end(&mut got).await.map(|_| got)
        });
        let sent = send_request(&mut up, &request, Duration::from_secs(60)).await;
        drop(up);
        assert_eq!(sent, Ok(()));
        assert_eq!(reader.await.expect("join").expect("read"), request);
    }

    #[test]
    fn a_body_reserves_a_weighted_share_of_the_budget() {
        use policy::Framing;
        assert_eq!(body_weight(Framing::Length(1000)), 4000);
        assert_eq!(body_weight(Framing::Length(0)), 1);
        let max = http1::BODY_MAX_BYTES as u32 * 4;
        assert_eq!(body_weight(Framing::Chunked), max);
        // A lying Content-Length reserves at most the cap's worth.
        assert_eq!(body_weight(Framing::Length(u64::MAX)), max);
        // Four maximum-size bodies fit the budget; a fifth waits.
        assert_eq!(BODY_MEMORY_BUDGET / max, 4);
    }

    #[tokio::test]
    async fn a_silent_tunnel_ends_at_its_idle_limit() {
        let (mut client_end, _client_far) = duplex(64);
        let (mut up_end, _up_far) = duplex(64);
        let err = tunnel_within(
            &mut client_end,
            &mut up_end,
            b"",
            Duration::from_millis(60),
            Duration::from_secs(30),
        )
        .await
        .expect_err("idle");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    /// A download: the client is silent after its request, for longer than the idle limit.
    #[tokio::test]
    async fn a_one_way_transfer_outlives_the_idle_limit() {
        let (mut client_end, mut client_far) = duplex(64);
        let (mut up_end, mut up_far) = duplex(64);
        let pump = tokio::spawn(async move {
            tunnel_within(
                &mut client_end,
                &mut up_end,
                b"",
                Duration::from_millis(500),
                Duration::from_secs(60),
            )
            .await
        });
        let feeder = tokio::spawn(async move {
            for _ in 0..30 {
                if up_far.write_all(b"x").await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            up_far
        });
        let mut got = [0u8; 30];
        let read = client_far.read_exact(&mut got).await;
        drop(client_far);
        drop(feeder.await.expect("join"));
        let ended = pump.await.expect("join");
        assert_eq!(ended.expect("a clean end"), (0, 30));
        read.expect("every byte arrives");
    }

    #[tokio::test]
    async fn a_half_closed_tunnel_keeps_its_open_direction_and_its_idle_limit() {
        let (mut client_end, mut client_far) = duplex(64);
        let (mut up_end, mut up_far) = duplex(64);
        let pump = tokio::spawn(async move {
            tunnel_within(
                &mut client_end,
                &mut up_end,
                b"",
                Duration::from_millis(500),
                Duration::from_secs(60),
            )
            .await
        });
        client_far.shutdown().await.expect("half-close");
        let feeder = tokio::spawn(async move {
            for _ in 0..20 {
                if up_far.write_all(b"x").await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            up_far
        });
        let mut got = [0u8; 20];
        client_far
            .read_exact(&mut got)
            .await
            .expect("the open direction goes on");
        // Held open and quiet: only the idle limit can end the tunnel now.
        let _up_far = feeder.await.expect("join");
        let err = pump.await.expect("join").expect_err("idle");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(err.to_string().contains("idle"), "{err}");
    }

    #[tokio::test]
    async fn a_busy_tunnel_still_ends_at_its_lifetime() {
        let (mut client_end, mut client_far) = duplex(64);
        let (mut up_end, _up_far) = duplex(64);
        let pump = tokio::spawn(async move {
            tunnel_within(
                &mut client_end,
                &mut up_end,
                b"",
                Duration::from_secs(5),
                Duration::from_millis(150),
            )
            .await
        });
        // A byte every 20 ms never lets the idle limit fire.
        let feeder = tokio::spawn(async move {
            for _ in 0..40 {
                if client_far.write_all(b"x").await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        let err = pump.await.expect("join").expect_err("lifetime");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        feeder.abort();
    }
}
