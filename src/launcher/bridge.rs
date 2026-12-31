//! The sandbox's one way out: bwrap's command, it relays `127.0.0.1:<port>` to the egress socket
//! and runs the driver as its child. It decides nothing (policy and token stay launcher-side).
//! Binds before starting the child, is silent on stdout (shared with stream-json), writes no file,
//! std threads only. Exit: the driver's, `128 + signal`, 127 not found, 126 not runnable, 70 bind
//! failed.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

use super::process::spawn_bridged_child;

/// `EX_SOFTWARE`.
const EXIT_BIND_FAILED: i32 = 70;

/// The shell's 127.
const EXIT_NOT_FOUND: i32 = 127;

/// The shell's 126.
const EXIT_NOT_RUNNABLE: i32 = 126;

/// The exit code when the bridge itself fails after the port is bound.
const EXIT_FAILED: i32 = 1;

/// So a persistent `accept` fault (out of file descriptors) does not spin a core.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// Returns the command's exit code; see the module docs.
pub fn run(port: u16, sock: &Path, command: &[OsString]) -> i32 {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("gsd-meta-manager bridge: cannot bind 127.0.0.1:{port}: {e}");
            return EXIT_BIND_FAILED;
        }
    };
    let sock = sock.to_path_buf();
    let accept = thread::Builder::new()
        .name("gsdmm-bridge-accept".to_owned())
        .spawn(move || accept_loop(&listener, &sock));
    if let Err(e) = accept {
        eprintln!("gsd-meta-manager bridge: cannot start the accept thread: {e}");
        return EXIT_FAILED;
    }

    let mut child = match spawn_bridged_child(command) {
        Ok(child) => child,
        Err(e) => {
            eprintln!("gsd-meta-manager bridge: cannot start the driver: {e}");
            return if e.kind() == ErrorKind::NotFound {
                EXIT_NOT_FOUND
            } else {
                EXIT_NOT_RUNNABLE
            };
        }
    };
    match child.wait() {
        Ok(status) => status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .unwrap_or(EXIT_FAILED),
        Err(e) => {
            eprintln!("gsd-meta-manager bridge: cannot wait for the driver: {e}");
            EXIT_FAILED
        }
    }
}

/// Accept connections for ever; the process ending ends this thread.
fn accept_loop(listener: &TcpListener, sock: &Path) {
    loop {
        match listener.accept() {
            Ok((tcp, _)) => {
                let sock = sock.to_path_buf();
                // A thread that cannot start costs only this connection.
                let _ = thread::Builder::new()
                    .name("gsdmm-bridge-conn".to_owned())
                    .spawn(move || serve_connection(tcp, &sock));
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => thread::sleep(ACCEPT_RETRY),
        }
    }
}

/// Relay one connection both ways. A failed connect to the egress socket drops
/// `tcp` and nothing else.
fn serve_connection(tcp: TcpStream, sock: &Path) {
    let Ok(unix) = UnixStream::connect(sock) else {
        return;
    };
    let (Ok(tcp_read), Ok(unix_write)) = (tcp.try_clone(), unix.try_clone()) else {
        return;
    };
    let upstream = thread::Builder::new()
        .name("gsdmm-bridge-up".to_owned())
        .spawn(move || {
            let mut from = tcp_read;
            let mut to = unix_write;
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(Shutdown::Write);
        });
    if upstream.is_err() {
        return;
    }
    let mut from = unix;
    let mut to = tcp;
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}
