//! The real binary on a terminal of its own, with scratch directories.
//!
//! For tests that need the whole process: how it ends, and what it leaves behind.

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
use rustix::termios::{tcsetwinsize, Winsize};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Generous, for a loaded machine. The app itself allows ten seconds.
pub const LIMIT: Duration = Duration::from_secs(60);

/// Scratch directories, a registry and the programs the app finds first.
pub struct Setup {
    pub home: assert_fs::TempDir,
    projects: Vec<String>,
    /// Shell command that runs before a project is created.
    pub pre_create: Option<String>,
    /// Start the app with its experimental features on.
    pub experimental: bool,
}

pub struct App {
    pub child: Child,
    /// Everything the app writes. A thread reads the pty, so the app never waits.
    output: Receiver<Vec<u8>>,
    seen: Vec<u8>,
    to_pty: Sender<Ask>,
    pub home: assert_fs::TempDir,
}

/// What the thread that owns the terminal is asked to do.
enum Ask {
    Type(Vec<u8>),
    HangUp,
}

/// Ends the app even when an assertion failed.
impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Setup {
    pub fn new() -> Setup {
        Setup {
            home: assert_fs::TempDir::new().unwrap(),
            projects: Vec::new(),
            pre_create: None,
            experimental: false,
        }
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.home.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// Where the app looks for the running programs. It is empty, because a real session
    /// must not show up.
    pub fn processes(&self) -> PathBuf {
        self.dir("proc")
    }

    /// A shell script that the app runs instead of the real `name`.
    pub fn program(&self, name: &str, script: &str) {
        let path = self.dir("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }

    /// Register a small project and return its `.planning/`.
    pub fn project(&mut self, alias: &str) -> PathBuf {
        let planning = self.dir(&format!("{alias}/.planning"));
        std::fs::create_dir_all(planning.join("phases/01-core")).unwrap();
        std::fs::write(
            planning.join("STATE.md"),
            "---\nstatus: executing\ncurrent_phase: 1\n---\n",
        )
        .unwrap();
        let roadmap = "# Roadmap\n\n## Phases\n\n- [ ] **Phase 1: Core** - the first phase\n";
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
        self.projects.push(alias.to_string());
        planning
    }

    /// Start the app with `arguments` on its own terminal.
    pub fn start(self, arguments: &[&str]) -> App {
        let project = |alias: &String| {
            let path = self.home.path().join(alias);
            format!(
                r#""{alias}":{{"path":"{}","added":"2026-12-22"}}"#,
                path.display()
            )
        };
        let projects: Vec<String> = self.projects.iter().map(project).collect();
        let config = self.home.path().join("config.json");
        let hooks = serde_json::json!({ "hooks": { "pre_create": self.pre_create } });
        let registry = format!(
            r#"{{"version":2,"projects":{{{}}},"preferences":{hooks}}}"#,
            projects.join(",")
        );
        std::fs::write(&config, registry).unwrap();
        let mut path = self.dir("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());

        let master =
            openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).unwrap();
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
            .args(arguments)
            .env_clear()
            .env("PATH", path)
            .env("TERM", "xterm-256color")
            .env("HOME", self.dir("home"))
            .env("XDG_DATA_HOME", self.dir("data"))
            .env("XDG_CONFIG_HOME", self.dir("xdg-config"))
            .env("XDG_STATE_HOME", self.dir("state"))
            .env("XDG_CACHE_HOME", self.dir("cache"))
            .env("TMPDIR", self.dir("tmp"))
            .env("GSDMM_PROC_DIR", self.processes())
            .env(
                "GSDMM_EXPERIMENTAL_FEATURES",
                if self.experimental { "1" } else { "0" },
            )
            .stdin(terminal())
            .stdout(terminal())
            .stderr(terminal())
            .spawn()
            .unwrap();

        let (to_pty, asked) = channel();
        let (tx, output) = channel();
        std::thread::spawn(move || {
            let mut master = std::fs::File::from(master);
            let mut buffer = [0; 4096];
            // The only handle on the master side: leaving this function hangs up.
            loop {
                match asked.try_recv() {
                    Ok(Ask::Type(keys)) => {
                        let _ = master.write_all(&keys);
                    }
                    Ok(Ask::HangUp) | Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {}
                }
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
            to_pty,
            home: self.home,
        }
    }
}

impl App {
    pub fn type_keys(&self, keys: &str) {
        let _ = self.to_pty.send(Ask::Type(keys.as_bytes().to_vec()));
    }

    /// Close the terminal.
    pub fn hang_up(&self) {
        self.to_pty.send(Ask::HangUp).unwrap();
    }

    /// Type `keys` again and again until `done`. A key that waited too long is dropped by
    /// the app, so on a busy machine typing once is not enough.
    pub fn type_until<T>(
        &mut self,
        keys: &[&str],
        what: &str,
        mut done: impl FnMut() -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + LIMIT;
        loop {
            for keys in keys {
                self.type_keys(keys);
                std::thread::sleep(Duration::from_millis(300));
                if let Some(found) = done() {
                    return found;
                }
            }
            if let Some(found) = done() {
                return found;
            }
            assert_eq!(self.child.try_wait().unwrap(), None, "ended by itself");
            assert!(Instant::now() < deadline, "{what} did not happen");
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Press `q` until the app is gone, for at most `limit`.
    pub fn quit(&mut self, limit: Duration) -> ExitStatus {
        let asked = Instant::now();
        loop {
            self.type_keys("q");
            let again = Instant::now() + Duration::from_secs(1);
            while Instant::now() < again {
                if let Some(status) = self.child.try_wait().unwrap() {
                    return status;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(asked.elapsed() < limit, "still running {limit:?} after `q`");
        }
    }

    /// Take in output until `text` was in it.
    pub fn wait_for(&mut self, text: &[u8]) {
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

    /// Type `keys` again and again until `text` was in the output.
    pub fn type_until_seen(&mut self, keys: &[&str], text: &[u8]) {
        let deadline = Instant::now() + LIMIT;
        'typing: loop {
            for keys in keys {
                self.type_keys(keys);
                let again = Instant::now() + Duration::from_millis(300);
                while let Ok(bytes) = self
                    .output
                    .recv_timeout(again.saturating_duration_since(Instant::now()))
                {
                    self.seen.extend(bytes);
                    if self.seen.windows(text.len()).any(|seen| seen == text) {
                        break 'typing;
                    }
                }
            }
            let text = String::from_utf8_lossy(text);
            assert!(Instant::now() < deadline, "no {text:?} from the app");
        }
    }

    /// The first frame is on the screen and input is being read.
    pub fn wait_until_it_runs(&mut self) {
        self.wait_for(b"GSD");
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.child.try_wait().unwrap(), None, "ended by itself");
    }

    pub fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + LIMIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "still running after {LIMIT:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn log(&self) -> String {
        let dir = self.home.path().join("data/gsd-meta-manager");
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|file| std::fs::read_to_string(file.unwrap().path()).ok())
            .collect()
    }
}

/// A named pipe: whoever opens it to read waits until somebody writes.
pub struct Fifo(PathBuf);

impl Fifo {
    pub fn new(path: &Path) -> Fifo {
        let made = Command::new("mkfifo").arg(path).status().unwrap();
        assert!(made.success());
        Fifo(path.to_path_buf())
    }

    /// The writing end once somebody is waiting for it. He goes on waiting, for data,
    /// for as long as it is kept.
    pub fn reader_is_blocked(&self) -> Option<std::fs::File> {
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(&self.0)
            .ok()
    }
}
