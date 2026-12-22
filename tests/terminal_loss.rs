//! The real binary on a terminal that goes away (quick 261222-igx, DECOUPLE-7).
//!
//! The app used to abort: a failed draw printed its error to the dead terminal, the
//! print panicked, and the panic hook printed again.
#![cfg(target_os = "linux")]

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::process::{kill_process, Pid, Signal};
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
use rustix::termios::{tcsetwinsize, Winsize};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Generous, for a loaded machine. The app itself allows ten seconds.
const LIMIT: Duration = Duration::from_secs(60);

struct App {
    child: Child,
    /// Everything the app writes. A thread reads the pty, so the app never waits.
    output: Receiver<Vec<u8>>,
    seen: Vec<u8>,
    /// A message closes the pty.
    hang_up: Sender<()>,
    home: assert_fs::TempDir,
}

/// Ends the app even when an assertion failed.
impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start the app on its own terminal, with scratch directories and an empty config.
fn start() -> App {
    let home = assert_fs::TempDir::new().unwrap();
    let dir = |name: &str| {
        let path = home.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let config = home.path().join("config.json");
    std::fs::write(&config, r#"{"version":2,"projects":{}}"#).unwrap();
    // The app looks for running sessions with `pgrep`; a real one must not show up.
    let bin = dir("bin");
    std::fs::write(bin.join("pgrep"), "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(bin.join("pgrep"), PermissionsExt::from_mode(0o755)).unwrap();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());

    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let size = Winsize {
        ws_row: 40,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    tcsetwinsize(&master, size).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let terminal = || {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(OsStr::from_bytes(name.as_bytes()))
            .unwrap()
    };

    // It is not the app's controlling terminal, so no SIGHUP comes when it closes and
    // the app has to see the hang-up itself.
    let child = Command::new(env!("CARGO_BIN_EXE_gsd-meta-manager"))
        .arg("--config")
        .arg(&config)
        .env_clear()
        .env("PATH", path)
        .env("TERM", "xterm-256color")
        .env("HOME", dir("home"))
        .env("XDG_DATA_HOME", dir("data"))
        .env("XDG_CONFIG_HOME", dir("xdg-config"))
        .env("XDG_STATE_HOME", dir("state"))
        .env("XDG_CACHE_HOME", dir("cache"))
        .stdin(terminal())
        .stdout(terminal())
        .stderr(terminal())
        .spawn()
        .unwrap();

    let (hang_up, asked) = channel::<()>();
    let (tx, output) = channel();
    std::thread::spawn(move || {
        let mut master = std::fs::File::from(master);
        let mut buffer = [0; 4096];
        // The only handle on the master side: leaving this function hangs up.
        while asked.try_recv() == Err(TryRecvError::Empty) {
            let mut fds = [PollFd::new(&master, PollFlags::IN)];
            let wait = Timespec::try_from(Duration::from_millis(20)).unwrap();
            if poll(&mut fds, Some(&wait)).unwrap_or(0) == 0 {
                continue;
            }
            match master.read(&mut buffer) {
                Ok(n) => {
                    let _ = tx.send(buffer[..n].to_vec());
                }
                // The app has closed its side.
                Err(_) => return,
            }
        }
    });
    App {
        child,
        output,
        seen: Vec::new(),
        hang_up,
        home,
    }
}

impl App {
    /// Take in output until `text` was in it.
    fn wait_for(&mut self, text: &[u8]) {
        let deadline = Instant::now() + LIMIT;
        while !self.seen.windows(text.len()).any(|seen| seen == text) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.output.recv_timeout(left) {
                Ok(bytes) => self.seen.extend(bytes),
                Err(e) => panic!(
                    "no {:?} from the app ({e}): {}",
                    String::from_utf8_lossy(text),
                    String::from_utf8_lossy(&self.seen).escape_debug()
                ),
            }
        }
        self.seen.clear();
    }

    /// The first frame is on the screen and input is being read.
    fn wait_until_it_runs(&mut self) {
        self.wait_for(b"GSD");
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.child.try_wait().unwrap(), None, "ended by itself");
    }

    fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + LIMIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "still running after {LIMIT:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn log(&self) -> String {
        let dir = self.home.path().join("data/gsd-meta-manager");
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok())
            .collect()
    }
}

#[test]
fn closing_the_terminal_ends_the_app_cleanly() {
    let mut app = start();
    app.wait_until_it_runs();
    app.hang_up.send(()).unwrap();
    let status = app.exit();
    let log = app.log();
    assert_eq!(status.signal(), None, "killed by a signal: {status}\n{log}");
    assert_eq!(status.code(), Some(0), "{log}");
    assert_eq!(log.matches("the terminal went away").count(), 1, "{log}");
    assert_eq!(log.lines().count(), 1, "only that line: {log}");
}

/// A SIGHUP with a living terminal: the app ends the same way and leaves the
/// alternate screen.
#[test]
fn a_hang_up_signal_ends_the_app_and_restores_the_screen() {
    let mut app = start();
    app.wait_until_it_runs();
    let pid = Pid::from_raw(app.child.id() as i32).unwrap();
    kill_process(pid, Signal::HUP).unwrap();
    app.wait_for(b"\x1b[?1049l");
    assert_eq!(app.exit().code(), Some(0), "{}", app.log());
}
