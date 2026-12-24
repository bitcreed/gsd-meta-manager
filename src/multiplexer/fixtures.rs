//! Test-only fixtures for the focus path: a process table laid out in a
//! directory ([`FakeProc`]) and backends pointed at fixture scripts
//! ([`World`]). Nothing here starts a real multiplexer, and nothing reads the
//! real `/proc`, so the tests run where neither tmux nor herdr exists.
//!
//! A fake `/proc` is just the files [`super::ProcFs`] reads: `<pid>/stat`,
//! `<pid>/cmdline`, `<pid>/environ` and the `<pid>/fd/0` link. The fixture
//! scripts are `#!/bin/sh` programs that append their argv (and the herdr
//! socket they were handed) to ONE shared log, so a test can assert the exact
//! order of the herdr and tmux calls.

use super::herdr::HerdrBackend;
use super::tmux::TmuxBackend;
use super::{MultiplexerBackend, ProcFs};
use crate::session_detector::{ClaudeSession, SessionKind};
use crate::text::Untrusted;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// Serialises writing a fixture script and running it, across EVERY test that
/// does. A fork on another test thread inherits a just-written script's write
/// descriptor until it execs, which fails OUR exec with ETXTBSY ("Text file
/// busy"); the script is therefore written and every process that runs it exits
/// inside this lock, and a residual ETXTBSY is retried (the established pattern
/// in `tests/launcher_config_dir.rs`).
pub(crate) static EXEC_LOCK: Mutex<()> = Mutex::new(());

/// Take [`EXEC_LOCK`], recovering from a poisoned one (a failed test must not
/// fail the others).
pub(crate) fn exec_lock() -> MutexGuard<'static, ()> {
    EXEC_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Write an executable fixture script at `path` without this process ever
/// holding a write descriptor on it.
///
/// `EXEC_LOCK` only serializes the tests that take it; any other test thread in
/// the same binary that spawns a process (git, mkfifo, ...) can fork while a
/// plain `fs::write` has the script open, and the child keeps that descriptor
/// until it execs, failing our exec with ETXTBSY. Writing the body to a sibling
/// file and letting a `cp` child create the script means the only writer of the
/// script's inode is that child, which has exited before we return.
#[cfg(unix)]
pub(crate) fn write_script(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;

    let src = path.with_extension("body");
    std::fs::write(&src, body).expect("script body");
    let status = std::process::Command::new("cp")
        .arg(&src)
        .arg(path)
        .status()
        .expect("spawn cp");
    assert!(status.success(), "cp {} failed: {status}", path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// A process table in a temporary directory.
pub(crate) struct FakeProc {
    dir: tempfile::TempDir,
}

impl FakeProc {
    pub(crate) fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// The [`ProcFs`] that reads this table.
    pub(crate) fn procfs(&self) -> ProcFs {
        ProcFs::at(self.dir.path())
    }

    /// Add one process: its comm and parent, its argv, its `environ` entries
    /// (`KEY=VALUE`) and the target of its stdin link (`None`: no `fd/0`).
    #[cfg(unix)]
    pub(crate) fn process(
        &self,
        pid: u32,
        comm: &str,
        ppid: u32,
        argv: &[&str],
        environ: &[&str],
        stdin: Option<&str>,
    ) -> &Self {
        let dir = self.dir.path().join(pid.to_string());
        std::fs::create_dir_all(dir.join("fd")).expect("proc dir");
        std::fs::write(
            dir.join("stat"),
            format!(
                "{pid} ({comm}) S {ppid} {pid} {pid} 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0"
            ),
        )
        .expect("stat");
        let nul_joined = |parts: &[&str]| -> Vec<u8> {
            parts
                .iter()
                .flat_map(|p| p.bytes().chain(std::iter::once(0)))
                .collect()
        };
        std::fs::write(dir.join("cmdline"), nul_joined(argv)).expect("cmdline");
        std::fs::write(dir.join("environ"), nul_joined(environ)).expect("environ");
        if let Some(target) = stdin {
            std::os::unix::fs::symlink(target, dir.join("fd").join("0")).expect("fd/0");
        }
        self
    }
}

/// The herdr socket the measured sessions' environ carried.
pub(crate) const HERDR_SOCKET: &str = "/home/blk/.config/herdr/herdr.sock";

/// The tmux server socket of the measured machine (`$TMUX` before the first
/// comma).
pub(crate) const TMUX_SOCKET: &str = "/tmp/tmux-1000/default";

/// A Claude session fixture. `tty` is the `pts/N` form the detector stores.
pub(crate) fn claude(pid: u32, session_id: Option<&str>, tty: Option<&str>) -> ClaudeSession {
    ClaudeSession {
        pid,
        kind: SessionKind::Claude,
        session_id: session_id.map(|s| Untrusted::from_untrusted_source(s.to_string())),
        working_dir: PathBuf::from("/work/proj"),
        start_time: None,
        tty: tty.map(str::to_string),
    }
}

/// `herdr pane list` JSON for `(pane id, tab id, session id)` rows.
pub(crate) fn pane_list_json(panes: &[(&str, &str, &str)]) -> String {
    let rows: Vec<String> = panes
        .iter()
        .map(|(id, tab, sid)| {
            format!(
                r#"{{"pane_id":"{id}","tab_id":"{tab}","cwd":"/work/proj","agent":"claude","agent_session":{{"kind":"id","value":"{sid}"}}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"id":"cli:pane:list","result":{{"panes":[{}]}}}}"#,
        rows.join(",")
    )
}

/// Fixture `herdr` and `tmux` programs, a shared call log and the directory
/// holding what they print. Holds [`EXEC_LOCK`] for its whole life.
pub(crate) struct World {
    _guard: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    pub(crate) tmux: &'static TmuxBackend,
    pub(crate) herdr: &'static HerdrBackend,
}

impl World {
    /// `pane_list`: what `herdr pane list` prints. `list_panes`: the panes
    /// `tmux list-panes` prints, as short `<tty> <session:window.pane>` lines (see
    /// [`list_panes_output`]).
    #[cfg(unix)]
    pub(crate) fn new(pane_list: &str, list_panes: &str) -> Self {
        let guard = exec_lock();
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        std::fs::write(dir.path().join("pane_list.json"), pane_list).expect("pane list");
        std::fs::write(
            dir.path().join("list_panes.txt"),
            list_panes_output(list_panes),
        )
        .expect("list-panes");
        std::fs::write(dir.path().join("list_clients.txt"), "").expect("list-clients");

        let herdr_script = format!(
            "#!/bin/sh\n\
             echo \"herdr $* sock=$HERDR_SOCKET_PATH\" >> \"{log}\"\n\
             case \"$1 $2\" in\n\
             \"pane list\") cat \"{dir}/pane_list.json\" ;;\n\
             \"agent focus\") echo '{{\"id\":\"cli:agent:focus\",\"result\":{{\"type\":\"ok\"}}}}' ;;\n\
             *) echo \"unexpected: $*\" >&2; exit 2 ;;\n\
             esac\n",
            log = log.display(),
            dir = dir.path().display(),
        );
        let tmux_script = format!(
            "#!/bin/sh\n\
             echo \"tmux $*\" >> \"{log}\"\n\
             if [ \"$1\" = \"-S\" ]; then shift 2; fi\n\
             if [ -e \"{dir}/fail-$1\" ]; then echo \"$1 refused\" >&2; exit 1; fi\n\
             case \"$1\" in\n\
             list-panes) cat \"{dir}/list_panes.txt\" ;;\n\
             list-clients) cat \"{dir}/list_clients.txt\" ;;\n\
             switch-client|select-window|select-pane) ;;\n\
             *) echo \"unexpected: $*\" >&2; exit 2 ;;\n\
             esac\n",
            log = log.display(),
            dir = dir.path().display(),
        );
        let write = |name: &str, body: &str| -> &'static str {
            let path = dir.path().join(name);
            write_script(&path, body);
            Box::leak(path.to_string_lossy().into_owned().into_boxed_str())
        };
        let herdr: &'static HerdrBackend = Box::leak(Box::new(HerdrBackend::with_program(write(
            "herdr",
            &herdr_script,
        ))));
        let tmux: &'static TmuxBackend = Box::leak(Box::new(TmuxBackend::with_program(write(
            "tmux",
            &tmux_script,
        ))));
        Self {
            _guard: guard,
            dir,
            tmux,
            herdr,
        }
    }

    /// What `tmux list-clients` prints: `<activity> <pane id> <session id> <tty>` lines.
    pub(crate) fn clients(&self, lines: &str) {
        std::fs::write(self.dir.path().join("list_clients.txt"), lines).expect("list-clients");
    }

    /// Show the tmux session `name` in no terminal.
    pub(crate) fn detach(&self, name: &str) {
        let path = self.dir.path().join("list_panes.txt");
        let listing = std::fs::read_to_string(&path).expect("list-panes");
        let attached = format!(" 1 {name}:");
        assert!(listing.contains(&attached), "no session {name}: {listing}");
        let listing = listing.replace(&attached, &format!(" 0 {name}:"));
        std::fs::write(&path, listing).expect("list-panes");
    }

    /// Make every `tmux <verb>` call fail from now on.
    pub(crate) fn fail(&self, verb: &str) {
        std::fs::write(self.dir.path().join(format!("fail-{verb}")), "").expect("fail");
    }

    /// The registry the focus path sees: tmux, then herdr, as the real one.
    pub(crate) fn registry(&self) -> [&'static dyn MultiplexerBackend; 2] {
        [self.tmux, self.herdr]
    }

    fn log_path(&self) -> PathBuf {
        self.dir.path().join("log")
    }

    /// Every call the fixture programs received, in order, one line each.
    pub(crate) fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.log_path())
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Run `f` and return its message with the call log, retrying a residual
    /// ETXTBSY. Each attempt starts from an empty log.
    pub(crate) fn run(&self, f: impl Fn() -> String) -> (String, Vec<String>) {
        let mut message = String::new();
        for _ in 0..5 {
            let _ = std::fs::remove_file(self.log_path());
            message = f();
            if !message.contains("Text file busy") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        (message, self.calls())
    }
}

/// The fixture programs' tmux call, exactly as the log shows it, for `rest`
/// addressed to `socket`.
pub(crate) fn tmux_call(socket: Option<&str>, rest: &str) -> String {
    match socket {
        Some(socket) => format!("tmux -S {socket} {rest}"),
        None => format!("tmux {rest}"),
    }
}

/// The `list-panes` call the tmux backend makes (the format string is the
/// backend's, pinned here so a drift shows up).
pub(crate) const LIST_PANES_ARGS: &str =
    "list-panes -a -F #{pane_tty} #{pane_id} #{session_id} #{session_attached} \
     #{session_name}:#{window_index}.#{pane_index}";

/// The `list-clients` call the tmux backend makes, pinned like [`LIST_PANES_ARGS`].
pub(crate) const LIST_CLIENTS_ARGS: &str =
    "list-clients -F #{client_activity} #{pane_id} #{session_id} #{client_tty}";

/// The `list-panes` output for short `<tty> <session:window.pane>` lines. The pane
/// ids are made up: `%1` for the first line, `%2` for the second and so on. So are
/// the session ids: `$0` for the first name, `$1` for the next new one. Every
/// session is attached to one terminal.
pub(crate) fn list_panes_output(short: &str) -> String {
    let mut sessions: Vec<&str> = Vec::new();
    let mut out = String::new();
    for (index, line) in short.lines().enumerate() {
        let (tty, target) = line.split_once(' ').expect("<tty> <target>");
        let name = target.rsplit_once(':').expect("session:window.pane").0;
        let session = sessions.iter().position(|known| *known == name);
        let session = session.unwrap_or_else(|| {
            sessions.push(name);
            sessions.len() - 1
        });
        out.push_str(&format!("{tty} %{} ${session} 1 {target}\n", index + 1));
    }
    out
}
