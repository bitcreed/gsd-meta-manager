//! The sandbox side of `driverctl log|show|hook`: one JSON request line and one reply line per unix
//! socket connection; it writes no file (the launcher-side store is the single writer).
//! Runs before tracing init, because a panic in a hook lets the dispatch through. Exit: `0` ok, `2`
//! rejected or usage, `1` transport or unset `DRIVERCTL_SOCK`; `hook` is always `0`.
//! The dispatch gate fails closed, and the launcher's `"onFailure": "block"` covers what this
//! binary cannot.

use std::io::{IsTerminal, Read, Write};
use std::time::Duration;

use crate::cli_targets::err_line;
use gsd_meta_manager::cli::{DriverctlAction, DriverctlLog};
use serde_json::{json, Map, Value};

/// A total deadline, not per `recv`: a server trickling one byte every 14 s would otherwise hold a
/// hook open indefinitely.
#[cfg_attr(not(unix), allow(dead_code))]
pub const CLIENT_TIMEOUT: Duration = Duration::from_secs(15);

/// Bounds a hostile or runaway server; a reply is a status block or one error line.
#[cfg_attr(not(unix), allow(dead_code))]
const MAX_REPLY_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// `DRIVERCTL_SOCK` is unset or empty.
    #[cfg_attr(not(unix), allow(dead_code))]
    NoSocket,
    /// Connecting, writing or reading failed (including the deadline).
    #[cfg_attr(not(unix), allow(dead_code))]
    Transport { detail: String },
    /// The server answered, but not with one JSON object.
    #[cfg_attr(not(unix), allow(dead_code))]
    BadResponse { detail: String },
    /// No unix domain sockets on this platform.
    #[cfg_attr(unix, allow(dead_code))]
    UnsupportedPlatform,
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::NoSocket => {
                f.write_str("DRIVERCTL_SOCK is not set (are you running under the launcher?)")
            }
            ClientError::Transport { detail } => f.write_str(detail),
            ClientError::BadResponse { detail } => {
                write!(f, "unreadable reply from the launcher: {detail}")
            }
            ClientError::UnsupportedPlatform => f.write_str(
                "driverctl needs unix domain sockets, which this platform does not provide",
            ),
        }
    }
}

impl std::error::Error for ClientError {}

/// Not `print!`: it panics on a closed pipe, and rc 101 from a hook lets the dispatch through.
fn out(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

pub fn run(action: DriverctlAction) -> i32 {
    match action {
        DriverctlAction::Log(log) => log_main(&log),
        DriverctlAction::Show => show_main(),
        DriverctlAction::Hook => hook_main(),
        DriverctlAction::StopGuard { run_dir } => stop_guard_main(run_dir.as_deref()),
        DriverctlAction::Serve {
            run_dir,
            project,
            sock,
        } => serve_main(run_dir, project, sock),
    }
}

/// The most of a Stop payload that is read (it carries the last assistant message).
const MAX_STOP_PAYLOAD_BYTES: u64 = 1024 * 1024;

/// The Stop hook that keeps a driver alive while a dispatched worker is unreported. Returns 0 on
/// every path: a broken guard must never wedge the driver.
fn stop_guard_main(run_dir: Option<&std::path::Path>) -> i32 {
    use gsd_meta_manager::driverctl::stop_guard::{append_log, guard};

    let mut raw = Vec::new();
    let _ = std::io::stdin()
        .lock()
        .take(MAX_STOP_PAYLOAD_BYTES)
        .read_to_end(&mut raw);
    let stdin = String::from_utf8_lossy(&raw).into_owned();
    let cfg_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from);

    let decided = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        guard(&stdin, run_dir, cfg_dir.as_deref(), chrono::Utc::now())
    }));
    if let Ok(outcome) = decided {
        if let Some(cfg_dir) = cfg_dir.as_deref() {
            let _ = append_log(cfg_dir, &outcome.lines);
        }
        if !outcome.stdout.is_empty() {
            out(&format!("{}\n", outcome.stdout));
        }
    }
    0
}

/// Runs the launcher-side server until a signal.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn serve_main(
    run_dir: std::path::PathBuf,
    project: std::path::PathBuf,
    sock: Option<std::path::PathBuf>,
) -> i32 {
    let options = gsd_meta_manager::driverctl::serve::ServeOptions {
        run_dir,
        project,
        sock,
    };
    match gsd_meta_manager::driverctl::serve::serve(options) {
        Ok(()) => 0,
        Err(error) => {
            err_line(&format!("driverctl serve: {error}"));
            error.exit_code()
        }
    }
}

/// `serve` needs an atomic directory-entry exchange and `flock`: Linux and macOS only.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn serve_main(
    _run_dir: std::path::PathBuf,
    _project: std::path::PathBuf,
    _sock: Option<std::path::PathBuf>,
) -> i32 {
    err_line("driverctl serve: unsupported platform (the run store needs Linux or macOS)");
    1
}

/// `UnixStream::connect` has no timeout and blocks for good on a full backlog, so it runs on a
/// helper thread that is abandoned after `limit`.
#[cfg(unix)]
fn connect_within(
    path: &std::ffi::OsStr,
    limit: Duration,
) -> Result<std::os::unix::net::UnixStream, ClientError> {
    use std::os::unix::net::UnixStream;

    let transport = |err: std::io::Error| ClientError::Transport {
        detail: format!("connect: {err}"),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let target = std::path::PathBuf::from(path);
    std::thread::Builder::new()
        .name("driverctl-connect".to_owned())
        .spawn(move || {
            let _ = tx.send(UnixStream::connect(target));
        })
        .map_err(transport)?;
    match rx.recv_timeout(limit) {
        Ok(result) => result.map_err(transport),
        Err(_) => Err(ClientError::Transport {
            detail: format!("connect: no connection within {} s", limit.as_secs().max(1)),
        }),
    }
}

#[cfg(unix)]
fn request(req: &Value) -> Result<Value, ClientError> {
    use std::time::Instant;

    let path = match std::env::var_os("DRIVERCTL_SOCK") {
        Some(path) if !path.is_empty() => path,
        _ => return Err(ClientError::NoSocket),
    };
    let deadline = Instant::now() + CLIENT_TIMEOUT;

    let mut stream = connect_within(&path, CLIENT_TIMEOUT)?;
    let mut line = serde_json::to_vec(req).map_err(|e| ClientError::BadResponse {
        detail: format!("could not encode the request: {e}"),
    })?;
    line.push(b'\n');
    send_and_read(&mut stream, &line, deadline)
}

#[cfg(unix)]
fn send_and_read(
    stream: &mut std::os::unix::net::UnixStream,
    line: &[u8],
    deadline: std::time::Instant,
) -> Result<Value, ClientError> {
    use std::time::Instant;

    let transport = |what: &str, err: std::io::Error| ClientError::Transport {
        detail: format!("{what}: {err}"),
    };
    stream
        .set_write_timeout(Some(
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1)),
        ))
        .map_err(|e| transport("set write timeout", e))?;
    if let Err(sent) = stream.write_all(line) {
        // A server may reply without reading the request (`refuse_busy`) and close; a failed send
        // can still have that reply queued, so relay it.
        if matches!(
            sent.kind(),
            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
        ) {
            if let Ok(reply) = read_reply(stream, deadline) {
                return Ok(reply);
            }
        }
        return Err(transport("send request", sent));
    }
    read_reply(stream, deadline)
}

/// Until a newline or EOF, under `deadline` and a size cap.
#[cfg(unix)]
fn read_reply(
    stream: &mut std::os::unix::net::UnixStream,
    deadline: std::time::Instant,
) -> Result<Value, ClientError> {
    use std::time::Instant;

    let transport = |what: &str, err: std::io::Error| ClientError::Transport {
        detail: format!("{what}: {err}"),
    };
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    while !buf.ends_with(b"\n") && (buf.len() as u64) < MAX_REPLY_BYTES {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ClientError::Transport {
                detail: format!("no reply within {} s", CLIENT_TIMEOUT.as_secs()),
            });
        }
        stream
            .set_read_timeout(Some(remaining))
            .map_err(|e| transport("set read timeout", e))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ClientError::Transport {
                    detail: format!("no reply within {} s", CLIENT_TIMEOUT.as_secs()),
                });
            }
            Err(e) => return Err(transport("read reply", e)),
        }
    }

    if buf.is_empty() {
        return Err(ClientError::BadResponse {
            detail: "the launcher closed the connection without a reply".to_string(),
        });
    }
    match serde_json::from_slice::<Value>(&buf) {
        Ok(reply @ Value::Object(_)) => Ok(reply),
        Ok(_) => Err(ClientError::BadResponse {
            detail: "the reply is not a JSON object".to_string(),
        }),
        Err(e) => Err(ClientError::BadResponse {
            detail: e.to_string(),
        }),
    }
}

/// No unix domain sockets: every request is a typed refusal.
#[cfg(not(unix))]
fn request(_req: &Value) -> Result<Value, ClientError> {
    Err(ClientError::UnsupportedPlatform)
}

fn reply_ok(reply: &Value) -> bool {
    reply.get("ok") == Some(&Value::Bool(true))
}

/// A string as itself, anything else as JSON.
fn reply_error(reply: &Value) -> String {
    match reply.get("error") {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "null".to_string(),
    }
}

/// Every `Some` flag, keyed by its underscored field name.
fn log_args(log: &DriverctlLog) -> Map<String, Value> {
    let fields: [(&str, &Option<String>); 17] = [
        ("item", &log.item),
        ("step", &log.step),
        ("round", &log.round),
        ("phase", &log.phase),
        ("status", &log.status),
        ("done_when", &log.done_when),
        ("evidence", &log.evidence),
        ("state", &log.state),
        ("rule", &log.rule),
        ("outcome", &log.outcome),
        ("question", &log.question),
        ("action", &log.action),
        ("reason", &log.reason),
        ("found", &log.found),
        ("mode", &log.mode),
        ("loop_mode", &log.loop_mode),
        ("session", &log.session),
    ];
    fields
        .into_iter()
        .filter_map(|(key, value)| {
            value
                .as_ref()
                .map(|text| (key.to_string(), Value::String(text.clone())))
        })
        .collect()
}

fn log_main(log: &DriverctlLog) -> i32 {
    let mut args = log_args(log);

    if log.event == "report" {
        // A terminal stdin means nobody piped the report, and waiting on a keyboard in a headless
        // run is a hang.
        if std::io::stdin().is_terminal() {
            err_line("driverctl: pipe the worker report on stdin");
            return 2;
        }
        let mut raw = Vec::new();
        if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
            err_line(&format!(
                "driverctl: could not read the report on stdin: {e}"
            ));
            return 1;
        }
        args.insert(
            "body".to_string(),
            Value::String(String::from_utf8_lossy(&raw).into_owned()),
        );
    }

    if log.event == "start" && !args.contains_key("session") {
        // The key is present either way, null when the variable is absent.
        let session = std::env::var("CLAUDE_CODE_SESSION_ID")
            .map(Value::String)
            .unwrap_or(Value::Null);
        args.insert("session".to_string(), session);
    }

    let req = json!({"op": "log", "event": log.event, "args": Value::Object(args)});
    match request(&req) {
        Ok(reply) if reply_ok(&reply) => {
            out("ok\n");
            0
        }
        Ok(reply) => {
            err_line(&format!("driverctl: REJECTED: {}", reply_error(&reply)));
            2
        }
        Err(e) => {
            err_line(&format!("driverctl: {e}"));
            1
        }
    }
}

/// Printed exactly as the server rendered it: the block ends with its own newline.
fn show_main() -> i32 {
    match request(&json!({"op": "show"})) {
        Ok(reply) if reply_ok(&reply) => match reply.get("frontmatter").and_then(Value::as_str) {
            Some(block) => {
                out(block);
                0
            }
            None => {
                err_line("driverctl: unreadable reply from the launcher: no frontmatter");
                1
            }
        },
        Ok(reply) => {
            err_line(&format!("driverctl: REJECTED: {}", reply_error(&reply)));
            2
        }
        Err(e) => {
            err_line(&format!("driverctl: {e}"));
            1
        }
    }
}

/// Copied as-is (null when absent); everything else in a hook payload stays in the sandbox.
pub const HOOK_FIELDS: [&str; 7] = [
    "hook_event_name",
    "session_id",
    "agent_id",
    "agent_type",
    "tool_name",
    "source",
    "reason",
];

/// Characters, not bytes, so a multi-byte prompt is never split mid-codepoint.
pub const HOOK_PROMPT_CHARS: usize = 4000;

/// The deny decision Claude Code reads from a PreToolUse hook's stdout: one line.
fn deny_json(reason: &str) -> String {
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": format!("LAUNCHER CAP: {reason}"),
    }})
    .to_string()
}

fn hook_payload(p: &Map<String, Value>) -> Value {
    let mut payload = Map::new();
    for key in HOOK_FIELDS {
        payload.insert(key.to_string(), p.get(key).cloned().unwrap_or(Value::Null));
    }
    let prompt: String = p
        .get("tool_input")
        .and_then(|input| input.get("prompt"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(HOOK_PROMPT_CHARS)
        .collect();
    payload.insert("prompt".to_string(), Value::String(prompt));
    Value::Object(payload)
}

/// The dispatch gate (PreToolUse `Agent`/`Task`, no `agent_id`) is denied on every failure to get
/// an affirmative answer, unreadable or non-object stdin included. Other hooks stay silent, so a
/// transport blip does not brick the driver.
/// Exit is always `0`: Claude Code reads the decision from stdout.
fn hook_main() -> i32 {
    let mut raw = Vec::new();
    if std::io::stdin().read_to_end(&mut raw).is_err() {
        out(&format!(
            "{}\n",
            deny_json("hook payload unreadable on stdin; launcher-side caps cannot be checked")
        ));
        return 0;
    }
    let Ok(Value::Object(p)) = serde_json::from_slice::<Value>(&raw) else {
        out(&format!(
            "{}\n",
            deny_json("hook payload is not a JSON object; launcher-side caps cannot be checked")
        ));
        return 0;
    };

    let is_gate = p.get("hook_event_name").and_then(Value::as_str) == Some("PreToolUse")
        && matches!(
            p.get("tool_name").and_then(Value::as_str),
            Some("Agent" | "Task")
        )
        && p.get("agent_id").is_none_or(Value::is_null);

    let reply = match request(&json!({"op": "hook", "payload": hook_payload(&p)})) {
        Ok(reply) => reply,
        Err(e) => {
            if is_gate {
                out(&format!(
                    "{}\n",
                    deny_json(&format!(
                        "driverctl unreachable ({e}); launcher-side caps cannot be checked"
                    ))
                ));
            }
            return 0;
        }
    };

    match reply.get("deny").and_then(Value::as_str) {
        Some(reason) if !reason.is_empty() => {
            out(&format!("{}\n", deny_json(reason)));
        }
        _ if is_gate && !reply_ok(&reply) => {
            out(&format!(
                "{}\n",
                deny_json(&format!(
                    "driverctl refused the gate request ({}); launcher-side caps cannot be checked",
                    reply_error(&reply)
                ))
            ));
        }
        _ => {}
    }
    0
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn wr08_connect_to_a_full_backlog_times_out_instead_of_blocking() {
        let td = tempfile::TempDir::new().unwrap();
        let sock = td.path().join("full.sock");
        // Listening, never accepting: once the backlog fills, a blocking connect(2) waits forever.
        let listener = UnixListener::bind(&sock).unwrap();
        // Shrinks the backlog to two (Linux admits backlog + 1): filling the default `somaxconn`
        // would depend on the host's `RLIMIT_NOFILE`.
        rustix::net::listen(&listener, 1).unwrap();
        let mut held = Vec::new();
        let mut timed_out = false;
        for _ in 0..16 {
            match connect_within(sock.as_os_str(), Duration::from_millis(300)) {
                Ok(stream) => held.push(stream),
                Err(ClientError::Transport { detail }) => {
                    assert!(detail.contains("no connection within"), "{detail}");
                    timed_out = true;
                    break;
                }
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        assert!(
            timed_out,
            "the backlog never filled after {} connects",
            held.len()
        );
    }

    /// The `busy` refusal answers without reading, so the send can fail with EPIPE although the
    /// reply is queued; it must be relayed.
    #[test]
    fn a_reply_queued_before_the_peer_closed_is_read_even_though_the_send_fails() {
        use std::io::Write as _;
        use std::os::unix::net::UnixStream;

        let (mut client, mut server) = UnixStream::pair().unwrap();
        server
            .write_all(b"{\"ok\":false,\"error\":\"busy\"}\n")
            .unwrap();
        drop(server);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);

        let reply = send_and_read(&mut client, b"{\"cmd\":\"show\"}\n", deadline)
            .expect("the busy reply queued before the close must be relayed");

        assert!(!reply_ok(&reply), "{reply}");
        assert_eq!(reply_error(&reply), "busy", "{reply}");
    }

    /// The control: a peer that closed WITHOUT replying is still a send failure.
    #[test]
    fn a_send_to_a_peer_that_closed_without_a_reply_is_still_a_send_failure() {
        use std::os::unix::net::UnixStream;

        let (mut client, server) = UnixStream::pair().unwrap();
        drop(server);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);

        let err = send_and_read(&mut client, b"{}\n", deadline).unwrap_err();

        assert!(err.to_string().starts_with("send request: "), "{err}");
    }

    #[test]
    fn wr08_connect_to_a_live_listener_still_succeeds_and_a_dead_path_errors() {
        let td = tempfile::TempDir::new().unwrap();
        let sock = td.path().join("ok.sock");
        let _listener = UnixListener::bind(&sock).unwrap();
        assert!(connect_within(sock.as_os_str(), Duration::from_secs(30)).is_ok());
        let missing = td.path().join("none.sock");
        let err = connect_within(missing.as_os_str(), Duration::from_secs(30)).unwrap_err();
        assert!(err.to_string().starts_with("connect: "), "{err}");
    }
}
