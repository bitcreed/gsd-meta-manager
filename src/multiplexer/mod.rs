//! The terminal-multiplexer seam: [`launch`] opens a session where the user is (innermost detected
//! backend, then the [`gui`] chain); [`focus_message`] goes where the SESSION lives, from its own
//! environ and ancestry.
//! Every `open` takes an [`ExecArgv`], which refuses a vector a multiplexer would hand to a shell.
//! UI code reaches backends only through these two (`tests/focus_entry_guard.rs`).

// Its users run `#!/bin/sh` scripts, so it is unix-only.
#[cfg(all(test, unix))]
pub(crate) mod fixtures;
pub mod gui;
pub mod herdr;
pub mod location;
pub mod tmux;

pub use location::{
    locate_sessions, LocatedEntry, LocationLookup, PaneLocation, ReadMemo, ResolvedLocations,
    SessionLocation, SessionLocationCache,
};

use crate::session_detector::ClaudeSession;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

/// The class says why a backend did not act; both seam functions treat all errors alike (report,
/// try the next). A step that reused a refused argv would have to stop instead. `Display` prints
/// only the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxError {
    /// The thing to act on does not exist here (no pane, no tty recorded).
    NotFound(String),
    Unsupported(String),
    /// Refused before any process or socket was touched.
    RefusedForSafety(String),
    Failed(String),
}

impl MuxError {
    fn reason(&self) -> &str {
        match self {
            Self::NotFound(r)
            | Self::Unsupported(r)
            | Self::RefusedForSafety(r)
            | Self::Failed(r) => r,
        }
    }

    /// By class only: the full text can carry socket paths and herdr's error JSON, and goes to the
    /// log.
    pub fn launch_phrase(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "no target found",
            Self::Unsupported(_) => "cannot open sessions",
            Self::RefusedForSafety(_) => "refused for safety",
            Self::Failed(_) => "could not open a session",
        }
    }
}

impl fmt::Display for MuxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for MuxError {}

/// The only thing a backend runs. tmux runs a single-argument command through `sh -c`, so at least
/// two are required (builders start with `env`); a head starting with `-` is refused, as tmux would
/// read an option. The cwd is never a `cd` in a program string.
#[derive(Debug, Clone)]
pub struct ExecArgv(Vec<String>);

impl ExecArgv {
    pub fn new(argv: Vec<String>) -> Result<ExecArgv, MuxError> {
        if argv.len() < 2 {
            return Err(MuxError::RefusedForSafety(format!(
                "refusing to open a new window from a {}-element program vector: \
                 a multiplexer execs a shell-command given as MULTIPLE arguments directly, \
                 but may hand a SINGLE argument to a command interpreter — which would \
                 put a parser back in a path that deliberately has none",
                argv.len()
            )));
        }
        if argv[0].starts_with('-') {
            return Err(MuxError::RefusedForSafety(format!(
                "refusing to open a new window whose program vector begins with \
                 {:?}: the multiplexer's own option parser would consume it as one of its \
                 options instead of treating it as the program",
                argv[0]
            )));
        }
        Ok(ExecArgv(argv))
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

/// A fixed list, so the snapshot records all that the decisions depend on.
pub const ENV_KEYS: &[&str] = &[
    "TMUX",
    "TMUX_PANE",
    "HERDR_ENV",
    "HERDR_SOCKET_PATH",
    "HERDR_WORKSPACE_ID",
];

/// Set-but-empty stays distinct from unset. Only [`EnvSnapshot::from_process`] reads `std::env`;
/// markers compare as exact strings.
#[derive(Debug, Clone, Default)]
pub struct EnvSnapshot {
    values: BTreeMap<String, String>,
}

impl EnvSnapshot {
    pub fn from_process() -> Self {
        let mut values = BTreeMap::new();
        for key in ENV_KEYS {
            if let Some(value) = std::env::var_os(key) {
                values.insert((*key).to_string(), value.to_string_lossy().into_owned());
            }
        }
        Self { values }
    }

    /// Only [`ENV_KEYS`], first entry wins as in `getenv`. Untrusted input: a control socket path
    /// must be absolute (`accept_session_value`), else it is dropped.
    pub fn from_environ_block(block: &[u8]) -> Self {
        let mut first: BTreeMap<&'static str, &[u8]> = BTreeMap::new();
        for entry in block.split(|byte| *byte == 0) {
            let Some(eq) = entry.iter().position(|byte| *byte == b'=') else {
                continue;
            };
            let Ok(key) = std::str::from_utf8(&entry[..eq]) else {
                continue;
            };
            if let Some(known) = ENV_KEYS.iter().find(|k| **k == key) {
                first.entry(known).or_insert(&entry[eq + 1..]);
            }
        }
        let values = first
            .into_iter()
            .map(|(key, value)| (key, String::from_utf8_lossy(value).into_owned()))
            .filter(|(key, value)| accept_session_value(key, value))
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        Self { values }
    }

    /// `over`'s keys win.
    pub fn overlaid_with(&self, over: &EnvSnapshot) -> Self {
        let mut values = self.values.clone();
        values.extend(over.values.iter().map(|(k, v)| (k.clone(), v.clone())));
        Self { values }
    }

    pub fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        Self {
            values: pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }

    /// The value of `key`: `None` when unset, `Some("")` when set but empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
}

/// A socket path from another process must be absolute (a relative one resolves against our cwd);
/// `TMUX_PANE` names the user's own pane and comes from the TUI only. Other keys are markers.
fn accept_session_value(key: &str, value: &str) -> bool {
    match key {
        "HERDR_SOCKET_PATH" => Path::new(value).is_absolute(),
        "TMUX" => tmux::socket_of(value).is_some(),
        "TMUX_PANE" => false,
        _ => true,
    }
}

/// The marker can be set while the control socket is unreachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub inside: bool,
    pub reachable: Result<(), String>,
}

#[derive(Clone)]
pub struct Detected {
    pub backend: &'static dyn MultiplexerBackend,
    pub detection: Detection,
}

impl fmt::Debug for Detected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detected")
            .field("backend", &self.backend.name())
            .field("detection", &self.detection)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedBy {
    SessionId,
    Tty,
    Pid,
    Cwd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusOutcome {
    pub by: MatchedBy,
    /// Set when focus landed short of the exact pane.
    pub partial: Option<String>,
}

/// What tells a multiplexer's CLIENT from its server and CLI calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcEntry {
    pub pid: u32,
    /// From `/proc/<pid>/stat`.
    pub comm: String,
    /// `/proc/<pid>/cmdline` split on NUL; empty when unreadable.
    pub argv: Vec<String>,
    /// `pts/N` or `ttyN`; `None` when stdin is not a terminal or unreadable.
    pub tty: Option<String>,
}

/// A closure, so a backend with no client concept never causes a `/proc` walk.
pub type ProcScan<'a> = dyn Fn(&str) -> Vec<ProcEntry> + 'a;

/// The snapshot is passed back into `focus` and `open`, so a stateless entry acts on what it
/// detected.
pub trait MultiplexerBackend: Sync {
    /// The name shown in status lines (`"tmux: <reason>"`).
    fn name(&self) -> &'static str;

    /// `Some` when this backend has anything to say about `env`.
    fn detect(&self, env: &EnvSnapshot) -> Option<Detection>;

    /// `viewer` is the TUI's own environment: which terminal the user looks at.
    fn focus(
        &self,
        _env: &EnvSnapshot,
        _viewer: &EnvSnapshot,
        _session: &ClaudeSession,
    ) -> Result<FocusOutcome, MuxError> {
        Err(MuxError::Unsupported(format!(
            "{} cannot focus a session",
            self.name()
        )))
    }

    /// `focus`'s join without the act, so the two cannot disagree. Reads go through `memo`, so many
    /// sessions on one server cost one listing.
    fn locate_session(
        &self,
        _env: &EnvSnapshot,
        _session: &ClaudeSession,
        _memo: &ReadMemo,
    ) -> Result<PaneLocation, MuxError> {
        Err(MuxError::Unsupported(format!(
            "{} cannot locate a session",
            self.name()
        )))
    }

    fn open(&self, _env: &EnvSnapshot, _cwd: &Path, _argv: &ExecArgv) -> Result<(), MuxError> {
        Err(MuxError::Unsupported(format!(
            "{} cannot open a session",
            self.name()
        )))
    }

    /// Reveal step, part 1: terminals of this backend's CLIENT processes. `None`: no such notion
    /// (no `/proc` walk); `Some(vec![])`: none attached. Sorted, unique.
    fn client_ttys(&self, _scan: &ProcScan<'_>) -> Option<Vec<String>> {
        None
    }

    /// [`MultiplexerBackend::focus_tty`] without the select, for the Sessions tab's `via`; reads go
    /// through `memo`.
    fn locate_tty(
        &self,
        _env: &EnvSnapshot,
        _ttys: &[String],
        _memo: &ReadMemo,
    ) -> Result<crate::text::Untrusted, MuxError> {
        Err(MuxError::Unsupported(format!(
            "{} cannot locate a client terminal",
            self.name()
        )))
    }

    /// Reveal step, part 2, run on a backend OTHER than the one that focused; `viewer` is the TUI's
    /// environment.
    fn focus_tty(
        &self,
        _env: &EnvSnapshot,
        _viewer: &EnvSnapshot,
        _ttys: &[String],
    ) -> Result<FocusOutcome, MuxError> {
        Err(MuxError::Unsupported(format!(
            "{} cannot reveal a client terminal",
            self.name()
        )))
    }

    /// Only orders nested multiplexers. Exact equality; `false` keeps the static rank.
    fn is_server_comm(&self, _comm: &str) -> bool {
        false
    }
}

/// Tie-break order: tmux first.
pub static REGISTRY: &[&dyn MultiplexerBackend] = &[&tmux::TMUX, &herdr::HERDR];

/// Env markers decide candidacy (tmux-in-herdr carries both sets); the nearest server ancestor in
/// `ancestry` only moves its candidate to the front. Without one (always off Linux) registry order
/// holds. `TERM_PROGRAM` is deliberately unused.
pub fn order_innermost(
    registry: &[&'static dyn MultiplexerBackend],
    env: &EnvSnapshot,
    ancestry: &[(u32, String)],
) -> Vec<Detected> {
    let mut found: Vec<Detected> = Vec::new();
    for backend in registry {
        if found.iter().any(|d| d.backend.name() == backend.name()) {
            continue;
        }
        if let Some(detection) = backend.detect(env) {
            if detection.inside {
                found.push(Detected {
                    backend: *backend,
                    detection,
                });
            }
        }
    }

    let innermost = ancestry
        .iter()
        .find_map(|(_, comm)| found.iter().position(|d| d.backend.is_server_comm(comm)));
    if let Some(index) = innermost {
        let winner = found.remove(index);
        found.insert(0, winner);
    }
    found
}

/// From the first `(` to the LAST `)`: a comm may contain spaces and `)`.
pub(crate) fn parse_stat_comm(stat: &str) -> Option<&str> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    stat.get(open + 1..close)
}

/// The second field after the comm.
pub(crate) fn parse_stat_ppid(stat: &str) -> Option<u32> {
    let after_comm = stat.rfind(')')?.checked_add(1)?;
    let rest = stat.get(after_comm..)?;
    rest.split_whitespace().nth(1)?.parse::<u32>().ok()
}

/// A wedged server must not keep a background job, and so the app's end, waiting.
const CLI_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Bounds a cyclic or absurd chain.
const PROC_CHAIN_MAX: usize = 64;

/// Another process's data is bounded before it is parsed.
const PROC_READ_MAX: u64 = 1 << 20;

const PROC_SCAN_MAX: usize = 262_144;

/// `/dev/null`, pipes and sockets give `None`, so a headless server never looks like a client.
pub(crate) fn terminal_name(link: &Path) -> Option<String> {
    let link = link.to_str()?;
    let rest = link.strip_prefix("/dev/")?;
    let is_pts = rest
        .strip_prefix("pts/")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let is_console =
        rest.len() > 3 && rest.starts_with("tty") && !rest.contains('/') && !rest.contains(' ');
    (is_pts || is_console).then(|| rest.to_string())
}

/// A value, so tests can lay out a directory. Facts only, no spawning; off Linux there is no root
/// and no `ps`.
#[derive(Debug, Clone)]
pub(crate) struct ProcFs {
    root: Option<std::path::PathBuf>,
}

impl ProcFs {
    /// The real `/proc` (Linux), or nothing.
    pub(crate) fn system() -> Self {
        Self {
            root: cfg!(target_os = "linux").then(|| std::path::PathBuf::from("/proc")),
        }
    }

    /// A procfs laid out under `root` (only the unix-only fixtures use it).
    #[cfg(all(test, unix))]
    pub(crate) fn at(root: &Path) -> Self {
        Self {
            root: Some(root.to_path_buf()),
        }
    }

    #[cfg(test)]
    pub(crate) fn none() -> Self {
        Self { root: None }
    }

    fn path(&self, pid: u32, file: &str) -> Option<std::path::PathBuf> {
        self.root
            .as_ref()
            .map(|root| root.join(pid.to_string()).join(file))
    }

    fn read_bounded(&self, pid: u32, file: &str) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(self.path(pid, file)?)
            .ok()?
            .take(PROC_READ_MAX)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    /// Nearest first; an empty or short chain means "could not say". Stops at ppid 0, an unreadable
    /// entry, a repeated pid or 64 entries.
    pub(crate) fn chain(&self, start: u32) -> Vec<(u32, String)> {
        let mut chain: Vec<(u32, String)> = Vec::new();
        let mut pid = start;
        while chain.len() < PROC_CHAIN_MAX {
            let Some(path) = self.path(pid, "stat") else {
                break;
            };
            let Ok(stat) = std::fs::read_to_string(path) else {
                break;
            };
            let (Some(comm), Some(ppid)) = (parse_stat_comm(&stat), parse_stat_ppid(&stat)) else {
                break;
            };
            chain.push((pid, comm.to_string()));
            if ppid == 0 || chain.iter().any(|(seen, _)| *seen == ppid) {
                break;
            }
            pid = ppid;
        }
        chain
    }

    /// Only matches have cmdline and `fd/0` read; bounded by [`PROC_SCAN_MAX`].
    pub(crate) fn scan(&self, comm: &str) -> Vec<ProcEntry> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut found: Vec<ProcEntry> = entries
            .filter_map(Result::ok)
            .take(PROC_SCAN_MAX)
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                let stat = std::fs::read_to_string(self.path(pid, "stat")?).ok()?;
                (parse_stat_comm(&stat)? == comm).then(|| ProcEntry {
                    pid,
                    comm: comm.to_string(),
                    argv: self
                        .read_bounded(pid, "cmdline")
                        .map(|raw| {
                            raw.split(|b| *b == 0)
                                .filter(|part| !part.is_empty())
                                .map(|part| String::from_utf8_lossy(part).into_owned())
                                .collect()
                        })
                        .unwrap_or_default(),
                    tty: self
                        .path(pid, "fd/0")
                        .and_then(|link| std::fs::read_link(link).ok())
                        .and_then(|target| terminal_name(&target)),
                })
            })
            .collect();
        found.sort_by_key(|entry| entry.pid);
        found
    }

    /// Each half degrades to "unknown" on its own.
    pub(crate) fn session_context(&self, pid: u32) -> SessionContext {
        SessionContext {
            env: self
                .read_bounded(pid, "environ")
                .map(|block| EnvSnapshot::from_environ_block(&block))
                .unwrap_or_default(),
            ancestry: self.chain(pid),
        }
    }
}

pub(crate) fn proc_chain(start: u32) -> Vec<(u32, String)> {
    ProcFs::system().chain(start)
}

/// The impure edge; only the production seam functions call it.
pub fn detect_current() -> (EnvSnapshot, Vec<Detected>) {
    let env = EnvSnapshot::from_process();
    let ancestry = proc_chain(std::process::id());
    let backends = order_innermost(REGISTRY, &env, &ancestry);
    (env, backends)
}

/// The session's own markers and ancestry: it may run under a herdr server that is no ancestor of
/// the TUI. `Default` is unknown: the TUI-derived list applies.
#[derive(Debug, Clone, Default)]
pub struct SessionContext {
    pub env: EnvSnapshot,
    /// Nearest first.
    pub ancestry: Vec<(u32, String)>,
}

pub struct FocusPlan {
    /// The environment the backends act on: the TUI's, overlaid with the
    /// session's own markers (the session wins).
    pub env: EnvSnapshot,
    /// The TUI's own environment, without the overlay: where the user is looking.
    pub viewer: EnvSnapshot,
    pub backends: Vec<Detected>,
}

/// Pure. The session's backends first, then the TUI's (deduplicated). They act on the TUI's
/// environment overlaid with the session's markers, so herdr reaches the session's socket and tmux
/// its server.
pub fn plan_focus(
    registry: &[&'static dyn MultiplexerBackend],
    tui_env: &EnvSnapshot,
    tui_ancestry: &[(u32, String)],
    session: &SessionContext,
) -> FocusPlan {
    let mut backends = order_innermost(registry, &session.env, &session.ancestry);
    for tui in order_innermost(registry, tui_env, tui_ancestry) {
        if !backends
            .iter()
            .any(|known| known.backend.name() == tui.backend.name())
        {
            backends.push(tui);
        }
    }
    FocusPlan {
        env: tui_env.overlaid_with(&session.env),
        viewer: tui_env.clone(),
        backends,
    }
}

/// Carries both answers, so a failed backend falls through to the GUI without deriving the order a
/// second time.
pub struct LaunchPlan {
    pub env: EnvSnapshot,
    /// Innermost first; launch tries only the first.
    pub backends: Vec<Detected>,
    /// Used when no backend was detected or the innermost one failed.
    pub gui: Option<String>,
}

/// Pure. A multiplexer outranks `$TERMINAL`, which is often exported globally and names a GUI
/// emulator, not a place; so inside tmux it cannot force a GUI window. GUI order:
/// [`gui::rank_gui`].
pub fn plan_launch(
    env: EnvSnapshot,
    backends: Vec<Detected>,
    probes: &gui::TerminalProbes,
) -> LaunchPlan {
    LaunchPlan {
        env,
        backends,
        gui: gui::rank_gui(probes),
    }
}

/// The GUI spawner [`launch_with`] calls: `(terminal, argv, cwd)`.
pub type GuiSpawner<'a> = dyn FnMut(&str, &[String], &Path) -> std::io::Result<()> + 'a;

/// Tries only the innermost backend, never an outer one the user is not looking at, then the GUI. A
/// fall-through is reported with a short phrase; the raw reason is logged.
pub fn launch_with(
    plan: &LaunchPlan,
    cwd: &Path,
    argv: Result<ExecArgv, MuxError>,
    gui_argv: &dyn Fn(&str) -> Vec<String>,
    spawn_gui: &mut GuiSpawner<'_>,
    success: &str,
) -> String {
    // The full reason goes to the log.
    let mut fallthrough: Option<(&'static str, &'static str)> = None;
    if let Some(innermost) = plan.backends.first() {
        let (phrase, reason) = match &innermost.detection.reachable {
            Err(why) => ("not reachable", why.clone()),
            Ok(()) => match &argv {
                Err(refused) => (refused.launch_phrase(), refused.to_string()),
                Ok(argv) => match innermost.backend.open(&plan.env, cwd, argv) {
                    Ok(()) => return success.to_string(),
                    Err(e) => (e.launch_phrase(), e.to_string()),
                },
            },
        };
        tracing::warn!(
            backend = innermost.backend.name(),
            reason = %reason,
            "the multiplexer did not open the session; falling back to a GUI terminal"
        );
        fallthrough = Some((innermost.backend.name(), phrase));
    }

    match &plan.gui {
        Some(term) => match spawn_gui(term, &gui_argv(term), cwd) {
            Ok(()) => match fallthrough {
                Some((name, phrase)) => format!("{name}: {phrase} — opened in {term}"),
                None => success.to_string(),
            },
            Err(e) => format!("Failed to launch: {e}"),
        },
        None => match fallthrough {
            Some((name, phrase)) => {
                format!("{name}: {phrase}; no terminal emulator found (set $TERMINAL)")
            }
            None => "No terminal emulator found (set $TERMINAL)".to_string(),
        },
    }
}

/// A test calling it inside herdr would open a real tab; tests use [`launch_with`].
pub fn launch(
    plan: &LaunchPlan,
    cwd: &Path,
    argv: Result<ExecArgv, MuxError>,
    gui_argv: &dyn Fn(&str) -> Vec<String>,
    success: &str,
) -> String {
    launch_with(
        plan,
        cwd,
        argv,
        gui_argv,
        &mut |term, args, dir| gui::spawn_terminal(term, args, dir),
        success,
    )
}

/// Callers test for it (the inbox's `v`), so a rewording cannot silently drop the hint.
pub const FOCUS_OK_PREFIX: &str = "Switched to";

/// Tries each backend in order; the first success wins, not found is not final, and an unreachable
/// one counts as failed. The reveal is best effort and only adds a note. A single failure is
/// reported verbatim.
pub fn focus_with(plan: &FocusPlan, session: &ClaudeSession, label: &str) -> String {
    focus_with_procs(plan, session, label, &ProcFs::system())
}

/// [`focus_with`] over an explicit `/proc`.
pub(crate) fn focus_with_procs(
    plan: &FocusPlan,
    session: &ClaudeSession,
    label: &str,
    procfs: &ProcFs,
) -> String {
    if plan.backends.is_empty() {
        let names: Vec<&str> = REGISTRY.iter().map(|b| b.name()).collect();
        return format!(
            "Tab-switching requires running inside {} (none detected)",
            names.join(" or ")
        );
    }

    let mut failures: Vec<(&'static str, String)> = Vec::new();
    for detected in &plan.backends {
        let name = detected.backend.name();
        if let Err(why) = &detected.detection.reachable {
            failures.push((name, why.clone()));
            continue;
        }
        match detected.backend.focus(&plan.env, &plan.viewer, session) {
            Ok(outcome) => {
                tracing::debug!(backend = name, matched_by = ?outcome.by, "focused session");
                let outcome = reveal_client(detected, plan, procfs, outcome);
                return match outcome.partial {
                    Some(note) => format!("{FOCUS_OK_PREFIX} {label} ({note})"),
                    None => format!("{FOCUS_OK_PREFIX} {label}"),
                };
            }
            Err(e) => failures.push((name, e.to_string())),
        }
    }

    match failures.as_slice() {
        [(_, reason)] => reason.clone(),
        _ => failures
            .iter()
            .map(|(name, reason)| format!("{name}: {reason}"))
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// `None` without another reachable backend (decided BEFORE any `/proc` walk) or a client concept;
/// the ttys may be empty.
fn reveal_targets<'a>(
    winner: &Detected,
    backends: &'a [Detected],
    procfs: &ProcFs,
    memo: &ReadMemo,
) -> Option<(Vec<&'a Detected>, Vec<String>)> {
    let winner_name = winner.backend.name();
    let others: Vec<&Detected> = backends
        .iter()
        .filter(|d| d.backend.name() != winner_name && d.detection.reachable.is_ok())
        .collect();
    if others.is_empty() {
        return None;
    }
    let ttys = winner
        .backend
        .client_ttys(&|comm| memo.scan(comm, |comm| procfs.scan(comm)))?;
    Some((others, ttys))
}

/// Best effort: adds a note, never an error. A headless server's pane is seen only through its
/// client, usually in another multiplexer's pane, which is selected. With several clients that only
/// chooses the view, never where input goes.
fn reveal_client(
    winner: &Detected,
    plan: &FocusPlan,
    procfs: &ProcFs,
    mut outcome: FocusOutcome,
) -> FocusOutcome {
    let winner_name = winner.backend.name();
    let fresh = ReadMemo::default();
    let Some((others, ttys)) = reveal_targets(winner, &plan.backends, procfs, &fresh) else {
        return outcome;
    };

    let names = others
        .iter()
        .map(|d| d.backend.name())
        .collect::<Vec<_>>()
        .join(" or ");
    let note = if ttys.is_empty() {
        Some(format!(
            "focused in {winner_name}; no {winner_name} client is attached"
        ))
    } else {
        let mut failed = false;
        let mut revealed = None;
        for other in &others {
            match other.backend.focus_tty(&plan.env, &plan.viewer, &ttys) {
                Ok(outcome) => {
                    revealed = Some(outcome);
                    break;
                }
                Err(MuxError::Unsupported(_) | MuxError::NotFound(_)) => {}
                Err(e) => {
                    tracing::warn!(
                        backend = other.backend.name(),
                        reason = %e,
                        "could not reveal the terminal of the focused session's client"
                    );
                    failed = true;
                }
            }
        }
        match (revealed, failed) {
            (Some(outcome), _) => outcome
                .partial
                .map(|note| format!("focused in {winner_name}; {note}")),
            (None, true) => Some(format!(
                "focused in {winner_name}; could not reveal its {winner_name} client in {names}"
            )),
            (None, false) => Some(format!(
                "focused in {winner_name}; its {winner_name} client is not in a {names} pane"
            )),
        }
    };
    if let Some(note) = note {
        outcome.partial = Some(match outcome.partial.take() {
            Some(earlier) => format!("{earlier}; {note}"),
            None => note,
        });
    }
    outcome
}

/// The ONE entry for every focus path, so they cannot route differently
/// (`tests/focus_entry_guard.rs`).
pub fn focus_message(session: &ClaudeSession, label: &str) -> String {
    focus_message_in(
        &ProcFs::system(),
        REGISTRY,
        &EnvSnapshot::from_process(),
        std::process::id(),
        session,
        label,
    )
}

/// [`focus_message`] with its inputs explicit, for tests.
pub(crate) fn focus_message_in(
    procfs: &ProcFs,
    registry: &[&'static dyn MultiplexerBackend],
    tui_env: &EnvSnapshot,
    tui_pid: u32,
    session: &ClaudeSession,
    label: &str,
) -> String {
    let tui_ancestry = procfs.chain(tui_pid);
    let context = procfs.session_context(session.pid);
    let plan = plan_focus(registry, tui_env, &tui_ancestry, &context);
    focus_with_procs(&plan, session, label, procfs)
}

/// A blocking `accept` would hang the suite when the client fails before connecting.
#[cfg(all(test, unix))]
pub(crate) fn accept_within(
    listener: &std::os::unix::net::UnixListener,
    limit: std::time::Duration,
) -> std::io::Result<std::os::unix::net::UnixStream> {
    let deadline = std::time::Instant::now() + limit;
    listener.set_nonblocking(true)?;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(limit))?;
                return Ok(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if std::time::Instant::now() >= deadline {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "no client connected to the test listener",
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// Leaked so it can be `&'static`.
    struct FakeBackend {
        name: &'static str,
        open_result: Result<(), MuxError>,
        opened: Mutex<Vec<(PathBuf, Vec<String>)>>,
        focus_result: Result<FocusOutcome, MuxError>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl FakeBackend {
        fn leak_focus(
            name: &'static str,
            focus_result: Result<FocusOutcome, MuxError>,
            log: &Arc<Mutex<Vec<String>>>,
        ) -> &'static FakeBackend {
            Box::leak(Box::new(FakeBackend {
                name,
                open_result: Ok(()),
                opened: Mutex::new(Vec::new()),
                focus_result,
                log: Arc::clone(log),
            }))
        }

        fn leak(
            name: &'static str,
            open_result: Result<(), MuxError>,
            log: &Arc<Mutex<Vec<String>>>,
        ) -> &'static FakeBackend {
            Box::leak(Box::new(FakeBackend {
                name,
                open_result,
                opened: Mutex::new(Vec::new()),
                focus_result: Err(MuxError::Unsupported("fake cannot focus".to_string())),
                log: Arc::clone(log),
            }))
        }

        fn open_calls(&self) -> usize {
            self.opened.lock().unwrap().len()
        }
    }

    impl MultiplexerBackend for FakeBackend {
        fn name(&self) -> &'static str {
            self.name
        }
        fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
            Some(Detection {
                inside: true,
                reachable: Ok(()),
            })
        }
        fn focus(
            &self,
            _env: &EnvSnapshot,
            _viewer: &EnvSnapshot,
            _session: &ClaudeSession,
        ) -> Result<FocusOutcome, MuxError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("focus:{}", self.name));
            self.focus_result.clone()
        }
        fn open(&self, _env: &EnvSnapshot, cwd: &Path, argv: &ExecArgv) -> Result<(), MuxError> {
            self.log.lock().unwrap().push(format!("open:{}", self.name));
            self.opened
                .lock()
                .unwrap()
                .push((cwd.to_path_buf(), argv.as_slice().to_vec()));
            self.open_result.clone()
        }
    }

    fn new_log() -> Arc<Mutex<Vec<String>>> {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn detected(backend: &'static dyn MultiplexerBackend) -> Detected {
        Detected {
            backend,
            detection: Detection {
                inside: true,
                reachable: Ok(()),
            },
        }
    }

    fn plan_with(backends: Vec<Detected>, gui: Option<&str>) -> LaunchPlan {
        LaunchPlan {
            env: EnvSnapshot::default(),
            backends,
            gui: gui.map(str::to_string),
        }
    }

    fn argv_ok() -> Result<ExecArgv, MuxError> {
        ExecArgv::new(vec!["env".to_string(), "claude".to_string()])
    }

    fn gui_argv_for(term: &str) -> Vec<String> {
        vec![format!("--sep-for-{term}"), "claude".to_string()]
    }

    /// The refusals happen before any process or socket, so no multiplexer is needed.
    #[test]
    fn exec_argv_refuses_a_vector_tmux_would_hand_to_an_interpreter() {
        let one = vec!["claude".to_string()];
        let err = ExecArgv::new(one)
            .expect_err("a ONE-element program vector must be refused: tmux runs it under `sh -c`");
        assert!(
            err.to_string().contains("directly"),
            "the refusal must name the direct-exec boundary it is protecting; got {err:?}"
        );
        assert!(matches!(err, MuxError::RefusedForSafety(_)));

        assert!(
            ExecArgv::new(Vec::new()).is_err(),
            "an EMPTY program vector must be refused"
        );

        let dashed = vec!["-d".to_string(), "claude".to_string()];
        let err = ExecArgv::new(dashed)
            .expect_err("a program vector whose head starts with `-` must be refused");
        assert!(
            err.to_string().contains("option"),
            "the refusal must name the multiplexer's own option parser as the reason; got {err:?}"
        );

        let ok = vec!["env".to_string(), "claude".to_string()];
        let built = ExecArgv::new(ok.clone()).expect("env + program is accepted");
        assert_eq!(built.as_slice(), ok.as_slice());
    }

    /// An argv element with spaces, `;`, `$HOME` and `*` is still ONE element.
    #[test]
    fn exec_argv_preserves_elements_and_order_byte_for_byte() {
        let hostile = "lit a b;touch X $HOME *".to_string();
        let v = vec!["env".to_string(), hostile.clone(), "z".to_string()];
        let built = ExecArgv::new(v.clone()).unwrap();
        assert_eq!(built.as_slice(), v.as_slice());
        assert_eq!(built.as_slice()[1], hostile);
    }

    /// One row of the launch-order table: label, inside tmux, probes, expected
    /// backend names, expected GUI.
    type LaunchRow<'a> = (
        &'a str,
        bool,
        gui::TerminalProbes,
        Vec<&'a str>,
        Option<&'a str>,
    );

    fn probes(
        terminal_env: Option<&str>,
        xdg_ok: bool,
        x_term: bool,
        fallback: &[&str],
    ) -> gui::TerminalProbes {
        gui::TerminalProbes {
            terminal_env: terminal_env.map(str::to_string),
            xdg_terminal_exec_ok: xdg_ok,
            x_terminal_emulator_present: x_term,
            fallback_present: fallback.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn plan_for(tmux_inside: bool, p: &gui::TerminalProbes) -> LaunchPlan {
        let env = if tmux_inside {
            EnvSnapshot::from_pairs(&[("TMUX", "/tmp/tmux-1000/default,1,0")])
        } else {
            EnvSnapshot::default()
        };
        let backends = order_innermost(REGISTRY, &env, &[]);
        plan_launch(env, backends, p)
    }

    fn backend_names(plan: &LaunchPlan) -> Vec<&'static str> {
        plan.backends.iter().map(|d| d.backend.name()).collect()
    }

    /// Spawns nothing and reads no environment.
    #[test]
    fn plan_launch_ranks_tmux_first_and_then_the_discovered_default() {
        let rows: Vec<LaunchRow> = vec![
            (
                "inside tmux, tmux WINS over $TERMINAL — and the GUI answer is \
                 still computed so the caller can fall through without \
                 re-deriving the decision (D-01)",
                true,
                probes(Some("kitty"), true, true, &["gnome-terminal"]),
                vec!["tmux"],
                Some("kitty"),
            ),
            (
                "outside tmux, $TERMINAL is the top GUI rank",
                false,
                probes(Some("kitty"), true, false, &[]),
                vec![],
                Some("kitty"),
            ),
            (
                "an EMPTY $TERMINAL is ignored, as it always was",
                false,
                probes(Some(""), true, false, &["gnome-terminal"]),
                vec![],
                Some("xdg-terminal-exec"),
            ),
            (
                "with no $TERMINAL, xdg-terminal-exec beats BOTH lower ranks \
                 (D-02)",
                false,
                probes(None, true, true, &["gnome-terminal"]),
                vec![],
                Some("xdg-terminal-exec"),
            ),
            (
                "x-terminal-emulator is the next rank once xdg cannot resolve",
                false,
                probes(None, false, true, &["gnome-terminal"]),
                vec![],
                Some("x-terminal-emulator"),
            ),
            (
                "the fallback list is last resort, first PRESENT entry in the \
                 caller's order",
                false,
                probes(None, false, false, &["gnome-terminal", "xterm"]),
                vec![],
                Some("gnome-terminal"),
            ),
            (
                "nothing present at all is None, not a guess",
                false,
                probes(None, false, false, &[]),
                vec![],
                None,
            ),
        ];

        for (label, in_tmux, probe, expected_backends, expected_gui) in rows {
            let plan = plan_for(in_tmux, &probe);
            assert_eq!(
                backend_names(&plan),
                expected_backends,
                "backends wrong for the case: {label}"
            );
            assert_eq!(
                plan.gui.as_deref(),
                expected_gui,
                "gui wrong for the case: {label}"
            );
        }
    }

    /// With `$TMUX` set, `xdg-terminal-exec` and GUI terminals present, no plan may skip tmux.
    #[test]
    fn a_gui_terminal_must_not_be_chosen_while_the_user_is_sitting_in_tmux() {
        let plan = plan_for(
            true,
            &probes(None, true, true, &["ptyxis", "gnome-terminal", "xterm"]),
        );
        assert_eq!(
            backend_names(&plan),
            vec!["tmux"],
            "the plan declined to try tmux in the exact environment the bug was \
             reported from, so a GUI terminal ({:?}) would be spawned while the \
             user is sitting inside a tmux session. That is the reported defect \
             (D-01).",
            plan.gui
        );
    }

    #[test]
    fn order_innermost_over_env_fixtures() {
        let names = |pairs: &[(&str, &str)]| -> Vec<&'static str> {
            order_innermost(REGISTRY, &EnvSnapshot::from_pairs(pairs), &[])
                .iter()
                .map(|d| d.backend.name())
                .collect()
        };
        assert_eq!(names(&[("TMUX", "/tmp/t,1,0")]), vec!["tmux"]);
        assert_eq!(
            names(&[("HERDR_ENV", "1"), ("HERDR_SOCKET_PATH", "/tmp/h.sock")]),
            vec!["herdr"]
        );
        assert_eq!(
            names(&[
                ("TMUX", "/tmp/t,1,0"),
                ("HERDR_ENV", "1"),
                ("HERDR_SOCKET_PATH", "/tmp/h.sock")
            ]),
            vec!["tmux", "herdr"],
            "with no ordering signal the order is the static REGISTRY order"
        );
        assert!(names(&[("HERDR_ENV", "0")]).is_empty());
        assert!(names(&[("HERDR_ENV", "true")]).is_empty());
        assert_eq!(
            names(&[("TMUX", "")]),
            vec!["tmux"],
            "a set-but-empty $TMUX still counts, as in_tmux() did"
        );
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn order_innermost_returns_each_backend_at_most_once() {
        let env = EnvSnapshot::from_pairs(&[("TMUX", "x")]);
        let doubled: [&'static dyn MultiplexerBackend; 3] =
            [&tmux::TMUX, &tmux::TMUX, &herdr::HERDR];
        let found = order_innermost(&doubled, &env, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].backend.name(), "tmux");
    }

    /// No in-tree backend returns `inside: false`; this fixture exercises the branch.
    #[test]
    fn order_innermost_skips_a_backend_that_is_not_inside() {
        struct Elsewhere;
        impl MultiplexerBackend for Elsewhere {
            fn name(&self) -> &'static str {
                "elsewhere"
            }
            fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
                Some(Detection {
                    inside: false,
                    reachable: Ok(()),
                })
            }
        }
        static ELSEWHERE: Elsewhere = Elsewhere;

        let env = EnvSnapshot::from_pairs(&[("TMUX", "x")]);
        let registry: [&'static dyn MultiplexerBackend; 2] = [&ELSEWHERE, &tmux::TMUX];
        let found = order_innermost(&registry, &env, &[]);
        let names: Vec<&str> = found.iter().map(|d| d.backend.name()).collect();
        assert_eq!(names, vec!["tmux"]);
    }

    const TMUX_ENV: (&str, &str) = ("TMUX", "/tmp/tmux-1000/default,1,0");
    const HERDR_ENV_ON: (&str, &str) = ("HERDR_ENV", "1");
    const HERDR_SOCK: (&str, &str) = ("HERDR_SOCKET_PATH", "/tmp/h.sock");

    /// A nearest-first chain with synthetic pids.
    fn chain(comms: &[&str]) -> Vec<(u32, String)> {
        comms
            .iter()
            .enumerate()
            .map(|(i, c)| (100 + i as u32, (*c).to_string()))
            .collect()
    }

    fn ordered(pairs: &[(&str, &str)], comms: &[&str]) -> Vec<&'static str> {
        order_innermost(REGISTRY, &EnvSnapshot::from_pairs(pairs), &chain(comms))
            .iter()
            .map(|d| d.backend.name())
            .collect()
    }

    #[test]
    fn parse_stat_ppid_reads_the_field_after_the_state() {
        assert_eq!(parse_stat_ppid("123 (bash) S 77 77 77 0"), Some(77));
        assert_eq!(parse_stat_ppid("5 (tmux: server) S 1 5 5 0"), Some(1));
    }

    #[test]
    fn parse_stat_ppid_closes_the_comm_at_the_last_paren() {
        assert_eq!(parse_stat_ppid("9 (a) b) S 4 9 9 0"), Some(4));
    }

    #[test]
    fn parse_stat_ppid_rejects_truncated_and_non_numeric_input() {
        assert_eq!(parse_stat_ppid(""), None);
        assert_eq!(parse_stat_ppid("9 (a) S"), None);
        assert_eq!(parse_stat_ppid("9 (a"), None);
        assert_eq!(parse_stat_ppid("9 (a) S x 1"), None);
        assert_eq!(parse_stat_ppid("9 (a) S -3 1"), None);
        assert_eq!(parse_stat_ppid("9 (a) S 99999999999 1"), None);
    }

    #[test]
    fn parse_stat_comm_keeps_spaces_and_colons() {
        assert_eq!(
            parse_stat_comm("5 (tmux: server) S 1 5 5 0"),
            Some("tmux: server")
        );
        assert_eq!(parse_stat_comm("9 (a) b) S 4"), Some("a) b"));
        assert_eq!(parse_stat_comm("no parens"), None);
    }

    #[test]
    fn order_innermost_herdr_alone() {
        assert_eq!(
            ordered(&[HERDR_ENV_ON, HERDR_SOCK], &["fish", "herdr", "systemd"]),
            vec!["herdr"]
        );
    }

    #[test]
    fn order_innermost_tmux_in_herdr_picks_tmux() {
        assert_eq!(
            ordered(
                &[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK],
                &["sleep", "tmux: server", "systemd"]
            ),
            vec!["tmux", "herdr"]
        );
    }

    #[test]
    fn order_innermost_herdr_in_tmux_picks_herdr() {
        assert_eq!(
            ordered(
                &[HERDR_ENV_ON, HERDR_SOCK],
                &["bash", "herdr", "herdr", "tmux: server"]
            ),
            vec!["herdr"],
            "herdr strips $TMUX from its panes, so only herdr is a candidate"
        );
    }

    #[test]
    fn order_innermost_nearer_herdr_wins_over_tmux() {
        assert_eq!(
            ordered(
                &[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK],
                &["bash", "herdr", "tmux: server"]
            ),
            vec!["herdr", "tmux"]
        );
    }

    #[test]
    fn order_innermost_empty_chain_keeps_the_static_order() {
        assert_eq!(
            ordered(&[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK], &[]),
            vec!["tmux", "herdr"]
        );
    }

    #[test]
    fn order_innermost_ignores_an_ancestor_whose_env_gate_fails() {
        assert_eq!(
            ordered(&[TMUX_ENV], &["bash", "herdr"]),
            vec!["tmux"],
            "the env gate wins over the ancestor"
        );
        assert!(
            ordered(&[], &["bash", "herdr", "tmux: server"]).is_empty(),
            "ancestry alone never makes a backend a candidate"
        );
    }

    #[test]
    fn order_innermost_never_takes_a_tmux_client_for_a_server() {
        assert_eq!(
            ordered(
                &[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK],
                &["bash", "tmux: client"]
            ),
            vec!["tmux", "herdr"]
        );
        assert_eq!(
            ordered(
                &[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK],
                &["bash", "tmux: client", "herdr"]
            ),
            vec!["herdr", "tmux"],
            "the client is skipped, the next real server decides"
        );
    }

    #[test]
    fn order_innermost_a_chain_naming_herdr_twice_yields_herdr_once() {
        assert_eq!(
            ordered(&[HERDR_ENV_ON, HERDR_SOCK], &["herdr", "herdr"]),
            vec!["herdr"]
        );
        assert_eq!(
            ordered(
                &[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK],
                &["herdr", "herdr", "tmux: server"]
            ),
            vec!["herdr", "tmux"]
        );
    }

    /// A backend added to [`REGISTRY`] without a row here fails the test below.
    type BackendFixture = (
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static str,
    );
    const BACKEND_FIXTURES: &[BackendFixture] = &[
        ("tmux", &[TMUX_ENV], "tmux: server"),
        ("herdr", &[HERDR_ENV_ON, HERDR_SOCK], "herdr"),
    ];

    #[test]
    fn every_registered_backend_is_selected_by_its_own_fixtures() {
        let registry_names: Vec<&str> = REGISTRY.iter().map(|b| b.name()).collect();
        let fixture_names: Vec<&str> = BACKEND_FIXTURES.iter().map(|f| f.0).collect();
        for name in &registry_names {
            assert!(
                fixture_names.contains(name),
                "backend {name:?} is registered but has no fixture row"
            );
        }
        for name in &fixture_names {
            assert!(
                registry_names.contains(name),
                "fixture row {name:?} names no registered backend"
            );
        }

        let every_marker: Vec<(&str, &str)> = BACKEND_FIXTURES
            .iter()
            .flat_map(|f| f.1.iter().copied())
            .collect();
        for (name, env, comm) in BACKEND_FIXTURES {
            let alone = order_innermost(REGISTRY, &EnvSnapshot::from_pairs(env), &[]);
            assert_eq!(
                alone.iter().map(|d| d.backend.name()).collect::<Vec<_>>(),
                vec![*name],
                "{name}: its own env markers alone must select it"
            );

            let nested = order_innermost(
                REGISTRY,
                &EnvSnapshot::from_pairs(&every_marker),
                &[(2, (*comm).to_string())],
            );
            assert_eq!(
                nested.first().map(|d| d.backend.name()),
                Some(*name),
                "{name}: with every marker set, its server comm must put it first"
            );
        }
    }

    #[test]
    fn herdr_without_a_socket_is_inside_but_not_reachable() {
        let env = EnvSnapshot::from_pairs(&[("HERDR_ENV", "1")]);
        let detection = herdr::HERDR.detect(&env).expect("HERDR_ENV=1 is a marker");
        assert!(detection.inside);
        let why = detection
            .reachable
            .expect_err("no socket path, not reachable");
        assert!(why.contains("HERDR_SOCKET_PATH"), "{why}");
    }

    fn run_launch(
        plan: &LaunchPlan,
        argv: Result<ExecArgv, MuxError>,
        spawn: &mut Vec<(String, Vec<String>, PathBuf)>,
        spawn_result: Result<(), String>,
    ) -> String {
        launch_with(
            plan,
            Path::new("/work/proj"),
            argv,
            &gui_argv_for,
            &mut |term, args, cwd| {
                spawn.push((term.to_string(), args.to_vec(), cwd.to_path_buf()));
                spawn_result
                    .clone()
                    .map_err(|m| std::io::Error::new(std::io::ErrorKind::NotFound, m))
            },
            "Launched new Claude session",
        )
    }

    #[test]
    fn launch_with_reports_success_when_the_backend_opens() {
        let log = new_log();
        let fake = FakeBackend::leak("tmux", Ok(()), &log);
        let plan = plan_with(vec![detected(fake)], Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(msg, "Launched new Claude session");
        assert!(spawned.is_empty(), "the GUI is not touched on success");
        assert_eq!(fake.open_calls(), 1);
    }

    #[test]
    fn launch_with_falls_through_to_the_gui_and_names_the_backend() {
        let log = new_log();
        let fake = FakeBackend::leak("tmux", Err(MuxError::Failed("boom".into())), &log);
        let plan = plan_with(vec![detected(fake)], Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(msg, "tmux: could not open a session — opened in kitty");
        assert_eq!(
            spawned,
            vec![(
                "kitty".to_string(),
                gui_argv_for("kitty"),
                PathBuf::from("/work/proj")
            )]
        );
    }

    #[test]
    fn launch_with_without_a_gui_reports_the_reason_and_the_hint() {
        let log = new_log();
        let fake = FakeBackend::leak("tmux", Err(MuxError::Failed("boom".into())), &log);
        let plan = plan_with(vec![detected(fake)], None);
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(
            msg,
            "tmux: could not open a session; no terminal emulator found (set $TERMINAL)"
        );
    }

    #[test]
    fn launch_with_a_failing_spawner_reports_failed_to_launch() {
        let log = new_log();
        let fake = FakeBackend::leak("tmux", Err(MuxError::Failed("boom".into())), &log);
        let plan = plan_with(vec![detected(fake)], Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Err("no such file".into()));
        assert!(msg.starts_with("Failed to launch: "), "{msg}");
    }

    #[test]
    fn launch_with_no_backend_goes_straight_to_the_gui() {
        let plan = plan_with(Vec::new(), Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(msg, "Launched new Claude session");
        assert_eq!(spawned.len(), 1);

        let plan = plan_with(Vec::new(), None);
        let msg = run_launch(&plan, argv_ok(), &mut Vec::new(), Ok(()));
        assert_eq!(msg, "No terminal emulator found (set $TERMINAL)");
    }

    #[test]
    fn launch_with_a_refused_argv_never_calls_open() {
        let log = new_log();
        let fake = FakeBackend::leak("tmux", Ok(()), &log);
        let plan = plan_with(vec![detected(fake)], Some("kitty"));
        let refused = ExecArgv::new(vec!["claude".to_string()]);
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, refused, &mut spawned, Ok(()));
        assert_eq!(msg, "tmux: refused for safety — opened in kitty");
        assert_eq!(fake.open_calls(), 0);
    }

    #[test]
    fn launch_with_two_detected_backends_only_tries_the_first() {
        let log = new_log();
        let first = FakeBackend::leak("herdr", Err(MuxError::Failed("nope".into())), &log);
        let second = FakeBackend::leak("tmux", Ok(()), &log);
        let plan = plan_with(vec![detected(first), detected(second)], None);
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(
            msg,
            "herdr: could not open a session; no terminal emulator found (set $TERMINAL)"
        );
        assert_eq!(first.open_calls(), 1);
        assert_eq!(
            second.open_calls(),
            0,
            "an outer multiplexer the user is not looking at is never tried (D-10)"
        );
    }

    #[test]
    fn launch_with_an_unreachable_detection_never_calls_open() {
        let log = new_log();
        let fake = FakeBackend::leak("herdr", Ok(()), &log);
        let plan = plan_with(
            vec![Detected {
                backend: fake,
                detection: Detection {
                    inside: true,
                    reachable: Err("HERDR_SOCKET_PATH is unset".into()),
                },
            }],
            Some("kitty"),
        );
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        assert_eq!(msg, "herdr: not reachable — opened in kitty");
        assert_eq!(fake.open_calls(), 0);
    }

    #[test]
    fn every_error_class_has_a_short_launch_phrase_free_of_the_raw_reason() {
        let raw =
            "herdr socket connect: /run/user/1000/herdr.sock: Permission denied (os error 13)";
        for error in [
            MuxError::NotFound(raw.into()),
            MuxError::Unsupported(raw.into()),
            MuxError::RefusedForSafety(raw.into()),
            MuxError::Failed(raw.into()),
        ] {
            let phrase = error.launch_phrase();
            assert!(!phrase.is_empty() && phrase.len() <= 32, "{phrase}");
            assert!(
                !phrase.contains("socket") && !phrase.contains('/'),
                "{phrase}"
            );
        }
    }

    #[test]
    fn a_backend_that_overrides_nothing_cannot_open() {
        struct Bare;
        impl MultiplexerBackend for Bare {
            fn name(&self) -> &'static str {
                "bare"
            }
            fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
                None
            }
        }
        let err = Bare
            .open(&EnvSnapshot::default(), Path::new("/"), &argv_ok().unwrap())
            .unwrap_err();
        assert_eq!(
            err,
            MuxError::Unsupported("bare cannot open a session".into())
        );
    }

    fn session() -> ClaudeSession {
        ClaudeSession {
            pid: 4242,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir: PathBuf::from("/work/proj"),
            start_time: None,
            tty: Some("pts/3".to_string()),
        }
    }

    /// A plan over `backends` with nothing in either environment.
    fn focus_plan(backends: &[Detected]) -> FocusPlan {
        FocusPlan {
            env: EnvSnapshot::default(),
            viewer: EnvSnapshot::default(),
            backends: backends.to_vec(),
        }
    }

    fn run_focus(backends: &[Detected]) -> String {
        focus_with(&focus_plan(backends), &session(), "alpha")
    }

    #[test]
    fn focus_with_reports_the_none_detected_text() {
        assert_eq!(
            run_focus(&[]),
            "Tab-switching requires running inside tmux or herdr (none detected)"
        );
    }

    #[test]
    fn a_single_backend_failure_is_reported_verbatim() {
        let log = new_log();
        let tmux = FakeBackend::leak_focus(
            "tmux",
            Err(MuxError::NotFound(
                "TTY pts/3 not found in any tmux pane (session may have exited)".to_string(),
            )),
            &log,
        );
        assert_eq!(
            run_focus(&[detected(tmux)]),
            "TTY pts/3 not found in any tmux pane (session may have exited)"
        );
    }

    #[test]
    fn focus_tries_the_next_backend_when_the_first_does_not_find_it() {
        let log = new_log();
        let herdr = FakeBackend::leak_focus("herdr", Err(MuxError::NotFound("a".into())), &log);
        let tmux = FakeBackend::leak_focus(
            "tmux",
            Ok(FocusOutcome {
                by: MatchedBy::Tty,
                partial: None,
            }),
            &log,
        );
        assert_eq!(
            run_focus(&[detected(herdr), detected(tmux)]),
            "Switched to alpha"
        );
        assert_eq!(
            *log.lock().unwrap(),
            vec!["focus:herdr".to_string(), "focus:tmux".to_string()],
            "innermost first, and both were called (not found is not final)"
        );
    }

    #[test]
    fn focus_failures_of_several_backends_are_prefixed_with_their_names() {
        let log = new_log();
        let herdr = FakeBackend::leak_focus("herdr", Err(MuxError::NotFound("a".into())), &log);
        let tmux = FakeBackend::leak_focus("tmux", Err(MuxError::NotFound("b".into())), &log);
        assert_eq!(
            run_focus(&[detected(herdr), detected(tmux)]),
            "herdr: a; tmux: b"
        );
    }

    #[test]
    fn a_partial_focus_appends_its_note() {
        let log = new_log();
        let herdr = FakeBackend::leak_focus(
            "herdr",
            Ok(FocusOutcome {
                by: MatchedBy::Cwd,
                partial: Some("tab only".to_string()),
            }),
            &log,
        );
        assert_eq!(
            run_focus(&[detected(herdr)]),
            "Switched to alpha (tab only)"
        );
    }

    #[test]
    fn an_unreachable_detection_reports_its_reason_and_skips_focus() {
        let log = new_log();
        let herdr = FakeBackend::leak_focus(
            "herdr",
            Ok(FocusOutcome {
                by: MatchedBy::Pid,
                partial: None,
            }),
            &log,
        );
        let msg = run_focus(&[Detected {
            backend: herdr,
            detection: Detection {
                inside: true,
                reachable: Err("HERDR_SOCKET_PATH is unset".to_string()),
            },
        }]);
        assert_eq!(msg, "HERDR_SOCKET_PATH is unset");
        assert!(log.lock().unwrap().is_empty(), "focus was not called");
    }

    #[test]
    fn a_backend_that_does_not_override_focus_is_unsupported() {
        struct Bare;
        impl MultiplexerBackend for Bare {
            fn name(&self) -> &'static str {
                "bare"
            }
            fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
                None
            }
        }
        static BARE: Bare = Bare;
        assert_eq!(run_focus(&[detected(&BARE)]), "bare cannot focus a session");
    }

    // A session under a sibling herdr server has a tty tmux does not own, so routing by the TUI
    // finds nothing.

    const SESSION_HERDR_SOCKET: &str = "/home/blk/.config/herdr/herdr.sock";

    /// tmux's "not found" text, verbatim.
    const TMUX_NOT_FOUND: &str = "TTY pts/3 not found in any tmux pane (session may have exited)";

    /// The TUI in a plain tmux pane: `$TMUX` set, no `HERDR_*`, and a chain that
    /// ends in the tmux server. herdr is nowhere in it.
    fn tui_in_tmux() -> (EnvSnapshot, Vec<(u32, String)>) {
        (
            EnvSnapshot::from_pairs(&[TMUX_ENV]),
            chain(&["gsd-meta-manager", "fish", "tmux: server", "systemd"]),
        )
    }

    /// The TUI inside a herdr pane: `HERDR_*` set, no `$TMUX`, a chain through the herdr server.
    fn tui_in_herdr() -> (EnvSnapshot, Vec<(u32, String)>) {
        (
            EnvSnapshot::from_pairs(&[HERDR_ENV_ON, HERDR_SOCK]),
            chain(&["gsd-meta-manager", "fish", "herdr", "systemd"]),
        )
    }

    /// A session hosted by a herdr server, with no tmux anywhere.
    fn session_in_herdr() -> SessionContext {
        SessionContext {
            env: EnvSnapshot::from_pairs(&[
                HERDR_ENV_ON,
                ("HERDR_SOCKET_PATH", SESSION_HERDR_SOCKET),
                ("HERDR_WORKSPACE_ID", "w2"),
            ]),
            ancestry: chain(&["claude", "fish", "herdr", "systemd", "systemd"]),
        }
    }

    /// A session in a tmux pane: `$TMUX` set and the tmux server in its chain.
    fn session_in_tmux() -> SessionContext {
        SessionContext {
            env: EnvSnapshot::from_pairs(&[TMUX_ENV]),
            ancestry: chain(&["claude", "fish", "tmux: server", "systemd"]),
        }
    }

    fn plan_names(plan: &FocusPlan) -> Vec<&'static str> {
        plan.backends.iter().map(|d| d.backend.name()).collect()
    }

    /// A candidate only when its own marker is in the snapshot; records each `focus` call with the
    /// herdr socket. Spawns nothing.
    struct Gated {
        name: &'static str,
        marker: fn(&EnvSnapshot) -> bool,
        server_comm: &'static str,
        focus_result: Result<FocusOutcome, MuxError>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Gated {
        fn leak(
            name: &'static str,
            marker: fn(&EnvSnapshot) -> bool,
            server_comm: &'static str,
            focus_result: Result<FocusOutcome, MuxError>,
            log: &Arc<Mutex<Vec<String>>>,
        ) -> &'static Gated {
            Box::leak(Box::new(Gated {
                name,
                marker,
                server_comm,
                focus_result,
                log: Arc::clone(log),
            }))
        }
    }

    impl MultiplexerBackend for Gated {
        fn name(&self) -> &'static str {
            self.name
        }
        fn detect(&self, env: &EnvSnapshot) -> Option<Detection> {
            (self.marker)(env).then_some(Detection {
                inside: true,
                reachable: Ok(()),
            })
        }
        fn focus(
            &self,
            env: &EnvSnapshot,
            _viewer: &EnvSnapshot,
            _session: &ClaudeSession,
        ) -> Result<FocusOutcome, MuxError> {
            self.log.lock().unwrap().push(format!(
                "focus:{} sock={}",
                self.name,
                env.get("HERDR_SOCKET_PATH").unwrap_or("-")
            ));
            self.focus_result.clone()
        }
        fn is_server_comm(&self, comm: &str) -> bool {
            comm == self.server_comm
        }
    }

    /// A TUI in tmux, a session under a herdr server: herdr is offered first, with the SESSION's
    /// socket.
    #[test]
    fn plan_focus_routes_a_herdr_session_to_herdr_when_the_tui_runs_in_tmux() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &session_in_herdr());

        assert_eq!(
            plan_names(&plan).first().copied(),
            Some("herdr"),
            "the session lives under herdr (HERDR_ENV=1, a `herdr` server in its own chain), \
             so herdr must be tried FIRST even though the TUI itself runs in tmux; got {:?}, \
             the TUI-derived list, which can only ever end in the tmux tty error",
            plan_names(&plan)
        );
        assert_eq!(
            plan.env.get("HERDR_SOCKET_PATH"),
            Some(SESSION_HERDR_SOCKET),
            "herdr must act on the SESSION's own server socket: the TUI's snapshot has none, \
             and the herdr CLI edge refuses to spawn without one"
        );
    }

    /// The mirror case: TUI in herdr, session in a tmux pane, so tmux must be asked.
    #[test]
    fn plan_focus_routes_a_tmux_session_to_tmux_when_the_tui_runs_in_herdr() {
        let (tui_env, tui_ancestry) = tui_in_herdr();
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &session_in_tmux());

        assert_eq!(
            plan_names(&plan).first().copied(),
            Some("tmux"),
            "the session lives in tmux ($TMUX set, `tmux: server` in its own chain), so tmux \
             must be tried first even though the TUI runs in herdr; got {:?}",
            plan_names(&plan)
        );
    }

    /// End to end: the user gets the herdr focus on the session's socket, not tmux's "not found".
    #[test]
    fn a_herdr_session_is_focused_in_herdr_instead_of_failing_in_tmux() {
        let log = new_log();
        let tmux = Gated::leak(
            "tmux",
            |env| env.get("TMUX").is_some(),
            "tmux: server",
            Err(MuxError::NotFound(TMUX_NOT_FOUND.to_string())),
            &log,
        );
        let herdr = Gated::leak(
            "herdr",
            |env| env.get("HERDR_ENV") == Some("1"),
            "herdr",
            Ok(FocusOutcome {
                by: MatchedBy::SessionId,
                partial: None,
            }),
            &log,
        );
        let registry: [&'static dyn MultiplexerBackend; 2] = [tmux, herdr];

        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(&registry, &tui_env, &tui_ancestry, &session_in_herdr());
        let message = focus_with(&plan, &session(), "sentriq");

        assert!(
            !message.contains("not found in any tmux pane"),
            "a session that runs under herdr was reported missing from tmux: {message:?}"
        );
        assert!(
            message.starts_with(&format!("{FOCUS_OK_PREFIX} sentriq")),
            "focusing a herdr-hosted session must succeed through herdr; got {message:?}"
        );
        assert_eq!(
            log.lock().unwrap().first().map(String::as_str),
            Some(format!("focus:herdr sock={SESSION_HERDR_SOCKET}").as_str()),
            "herdr must be the first backend asked, acting on the session's socket; calls: {:?}",
            log.lock().unwrap()
        );
    }

    /// A tmux-only user gets tmux alone.
    #[test]
    fn plan_focus_keeps_tmux_only_routing_for_a_tmux_session_in_a_tmux_tui() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &session_in_tmux());
        assert_eq!(plan_names(&plan), vec!["tmux"]);
    }

    /// When nothing can be read about the session, the plan is the TUI-derived one.
    #[test]
    fn plan_focus_without_session_facts_falls_back_to_the_tuis_own_backends() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(
            REGISTRY,
            &tui_env,
            &tui_ancestry,
            &SessionContext::default(),
        );
        assert_eq!(plan_names(&plan), vec!["tmux"]);
        assert_eq!(plan.env.get("TMUX"), tui_env.get("TMUX"));
        assert_eq!(plan.env.get("HERDR_SOCKET_PATH"), None);
    }

    /// Serve ONE request on a Unix socket in a tempdir: read a line, hand it to
    /// the test, then write `reply` (when `Some`) and close.
    #[cfg(unix)]
    fn serve_once(
        reply: Option<&'static str>,
    ) -> (
        tempfile::TempDir,
        PathBuf,
        std::sync::mpsc::Receiver<String>,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("h.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let stream = accept_within(&listener, std::time::Duration::from_secs(10))
                .expect("a client connects within 10 s");
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).expect("read");
            tx.send(line).ok();
            if let Some(reply) = reply {
                let mut stream = &stream;
                stream.write_all(reply.as_bytes()).ok();
                stream.write_all(b"\n").ok();
            }
        });
        (dir, path, rx, handle)
    }

    #[cfg(unix)]
    fn herdr_plan(socket: &Path, gui: Option<&str>) -> LaunchPlan {
        let env = EnvSnapshot::from_pairs(&[
            ("HERDR_ENV", "1"),
            ("HERDR_SOCKET_PATH", socket.to_str().unwrap()),
            ("HERDR_WORKSPACE_ID", "wT"),
        ]);
        let backends = order_innermost(REGISTRY, &env, &[]);
        assert_eq!(backends.len(), 1, "only herdr is detected");
        LaunchPlan {
            env,
            backends,
            gui: gui.map(str::to_string),
        }
    }

    /// The real herdr backend against a fake socket: one `layout.apply` whose pane command equals
    /// the `ExecArgv` elements; no shell, no GUI spawn.
    #[cfg(unix)]
    #[test]
    fn launch_inside_herdr_opens_a_tab_through_layout_apply() {
        let (_dir, socket, rx, handle) = serve_once(Some(
            r#"{"id":"gsdmm-open","result":{"type":"layout_apply"}}"#,
        ));
        let plan = herdr_plan(&socket, Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        handle.join().unwrap();

        assert_eq!(msg, "Launched new Claude session");
        assert!(
            spawned.is_empty(),
            "the GUI spawner is never called: {spawned:?}"
        );

        let line = rx.recv().expect("the listener saw a request");
        let req: serde_json::Value = serde_json::from_str(line.trim()).expect("one JSON line");
        assert_eq!(req["method"], "layout.apply");
        assert_eq!(req["params"]["workspace_id"], "wT");
        assert_eq!(req["params"]["focus"], true);
        assert_eq!(req["params"]["root"]["type"], "pane");
        assert_eq!(req["params"]["root"]["cwd"], "/work/proj");
        assert_eq!(
            req["params"]["root"]["command"],
            serde_json::json!(["env", "claude"])
        );
    }

    #[cfg(unix)]
    #[test]
    fn launch_falls_back_to_the_gui_when_herdr_refuses_the_request() {
        let (_dir, socket, _rx, handle) = serve_once(Some(
            r#"{"id":"gsdmm-open","error":{"code":"layout_apply_failed","message":"Unable to spawn env"}}"#,
        ));
        let plan = herdr_plan(&socket, Some("kitty"));
        let mut spawned = Vec::new();
        let msg = run_launch(&plan, argv_ok(), &mut spawned, Ok(()));
        handle.join().unwrap();
        assert_eq!(
            msg, "herdr: could not open a session — opened in kitty",
            "the raw herdr error stays out of the status line"
        );
        assert_eq!(spawned.len(), 1);
    }

    fn environ_block(entries: &[&str]) -> Vec<u8> {
        entries
            .iter()
            .flat_map(|e| e.bytes().chain(std::iter::once(0)))
            .collect()
    }

    #[test]
    fn an_environ_block_keeps_only_the_detection_keys_and_the_first_entry_of_each() {
        let block = environ_block(&[
            "PATH=/usr/bin",
            "HERDR_ENV=1",
            "HERDR_PANE_ID=w2:p1",
            "HERDR_SOCKET_PATH=/home/blk/.config/herdr/herdr.sock",
            "HERDR_WORKSPACE_ID=w2",
            "HERDR_ENV=0",
            "SECRET_TOKEN=hunter2",
        ]);
        let env = EnvSnapshot::from_environ_block(&block);
        assert_eq!(
            env.get("HERDR_ENV"),
            Some("1"),
            "getenv: the first entry wins"
        );
        assert_eq!(env.get("HERDR_WORKSPACE_ID"), Some("w2"));
        assert_eq!(env.get("HERDR_SOCKET_PATH"), Some(SESSION_HERDR_SOCKET));
        assert_eq!(env.get("TMUX"), None);
        assert_eq!(
            env.get("HERDR_PANE_ID"),
            None,
            "a pane id is not a detection key: it can be stale after `pane move`"
        );
        assert_eq!(env.get("SECRET_TOKEN"), None, "other keys are never copied");
    }

    #[test]
    fn an_environ_block_tolerates_malformed_entries() {
        assert!(EnvSnapshot::from_environ_block(&[]).get("TMUX").is_none());
        let mut block = environ_block(&["no-equals-sign", "=novalue-key"]);
        block.extend_from_slice(b"\xff\xfe=bad-utf8-key\0");
        block.extend(environ_block(&["HERDR_ENV=1", "HERDR_WORKSPACE_ID=a=b"]));
        let env = EnvSnapshot::from_environ_block(&block);
        assert_eq!(env.get("HERDR_ENV"), Some("1"));
        assert_eq!(
            env.get("HERDR_WORKSPACE_ID"),
            Some("a=b"),
            "only the first `=` splits"
        );
    }

    /// The control-socket values come from ANOTHER process's environment.
    #[test]
    fn an_environ_block_drops_a_relative_control_socket() {
        let env = EnvSnapshot::from_environ_block(&environ_block(&[
            "HERDR_ENV=1",
            "HERDR_SOCKET_PATH=relative/herdr.sock",
            "TMUX=relative/tmux,1,0",
        ]));
        assert_eq!(
            env.get("HERDR_SOCKET_PATH"),
            None,
            "a relative path would resolve against THIS process's working directory"
        );
        assert_eq!(
            env.get("TMUX"),
            None,
            "a tmux with no absolute socket is no tmux"
        );
        assert_eq!(env.get("HERDR_ENV"), Some("1"), "the marker itself stays");
        for tmux in ["", ",1,0", "tmux,1,0"] {
            let block = environ_block(&[&format!("TMUX={tmux}")]);
            assert_eq!(
                EnvSnapshot::from_environ_block(&block).get("TMUX"),
                None,
                "TMUX={tmux:?} names no absolute socket"
            );
        }
        let ok = EnvSnapshot::from_environ_block(&environ_block(&[
            "TMUX=/tmp/tmux-1000/default,3628116,0",
        ]));
        assert_eq!(ok.get("TMUX"), Some("/tmp/tmux-1000/default,3628116,0"));
    }

    #[test]
    fn an_overlay_prefers_the_over_snapshot_and_keeps_the_rest() {
        let tui = EnvSnapshot::from_pairs(&[TMUX_ENV, ("HERDR_WORKSPACE_ID", "w2")]);
        let session = EnvSnapshot::from_pairs(&[HERDR_ENV_ON, ("HERDR_WORKSPACE_ID", "w6")]);
        let merged = tui.overlaid_with(&session);
        assert_eq!(
            merged.get("TMUX"),
            Some(TMUX_ENV.1),
            "the TUI's key survives"
        );
        assert_eq!(merged.get("HERDR_ENV"), Some("1"));
        assert_eq!(
            merged.get("HERDR_WORKSPACE_ID"),
            Some("w6"),
            "the session wins"
        );
        assert_eq!(tui.get("HERDR_ENV"), None, "the base is not modified");
    }

    #[test]
    fn terminal_names_are_terminals_only() {
        let rows: [(&str, Option<&str>); 10] = [
            ("/dev/pts/13", Some("pts/13")),
            ("/dev/pts/0", Some("pts/0")),
            ("/dev/tty1", Some("tty1")),
            ("/dev/ttyS0", Some("ttyS0")),
            ("/dev/null", None),
            ("/dev/pts/", None),
            ("/dev/pts/x", None),
            ("pipe:[1234]", None),
            ("socket:[99]", None),
            ("", None),
        ];
        for (link, expected) in rows {
            assert_eq!(
                terminal_name(Path::new(link)).as_deref(),
                expected,
                "{link}: a headless server's stdin (/dev/null) must not look like a client's"
            );
        }
    }

    /// A session nested in BOTH multiplexers is ordered by its own chain.
    #[test]
    fn plan_focus_orders_a_nested_session_by_its_own_ancestry() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let nested = SessionContext {
            env: EnvSnapshot::from_pairs(&[TMUX_ENV, HERDR_ENV_ON, HERDR_SOCK]),
            ancestry: chain(&["claude", "fish", "herdr", "tmux: server", "systemd"]),
        };
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &nested);
        assert_eq!(
            plan_names(&plan),
            vec!["herdr", "tmux"],
            "the nearer server (herdr) is tried first and tmux is not listed twice"
        );
    }

    #[test]
    fn plan_focus_appends_the_tuis_backends_after_the_sessions() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &session_in_herdr());
        assert_eq!(
            plan_names(&plan),
            vec!["herdr", "tmux"],
            "the session's herdr first, the TUI's tmux as the fallback (not found is not final)"
        );
    }

    #[test]
    fn plan_focus_acts_on_the_session_markers_over_the_tuis() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &session_in_herdr());
        assert_eq!(
            plan.env.get("HERDR_SOCKET_PATH"),
            Some(SESSION_HERDR_SOCKET)
        );
        assert_eq!(
            plan.env.get("TMUX"),
            tui_env.get("TMUX"),
            "the TUI's tmux stays for the reveal step"
        );

        let (herdr_tui_env, herdr_tui_ancestry) = tui_in_herdr();
        let session = SessionContext {
            env: EnvSnapshot::from_pairs(&[("TMUX", "/tmp/tmux-1000/work,2,0")]),
            ancestry: chain(&["claude", "fish", "tmux: server", "systemd"]),
        };
        let plan = plan_focus(REGISTRY, &herdr_tui_env, &herdr_tui_ancestry, &session);
        assert_eq!(plan_names(&plan), vec!["tmux", "herdr"]);
        assert_eq!(plan.env.get("TMUX"), Some("/tmp/tmux-1000/work,2,0"));
    }

    #[test]
    fn plan_focus_judges_reachability_by_the_environment_each_backend_was_detected_in() {
        let (tui_env, tui_ancestry) = tui_in_tmux();
        let no_socket = SessionContext {
            env: EnvSnapshot::from_pairs(&[HERDR_ENV_ON]),
            ancestry: chain(&["claude", "fish", "herdr", "systemd"]),
        };
        let plan = plan_focus(REGISTRY, &tui_env, &tui_ancestry, &no_socket);
        assert_eq!(plan_names(&plan), vec!["herdr", "tmux"]);
        assert_eq!(
            plan.backends[0].detection.reachable,
            Err("HERDR_SOCKET_PATH is unset".to_string()),
            "the session's herdr names no socket: reported, not guessed"
        );
        assert_eq!(plan.backends[1].detection.reachable, Ok(()));
    }

    #[cfg(unix)]
    mod procfs {
        use super::*;
        use crate::multiplexer::fixtures::FakeProc;

        #[test]
        fn a_chain_is_read_nearest_first_and_stops_at_a_gap() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(10, "fish", 1, &[], &[], None)
                .process(20, "claude", 10, &[], &[], None)
                .process(30, "orphan", 99, &[], &[], None);
            let fs = proc.procfs();
            assert_eq!(
                fs.chain(20),
                vec![
                    (20, "claude".to_string()),
                    (10, "fish".to_string()),
                    (1, "systemd".to_string())
                ]
            );
            assert_eq!(
                fs.chain(30),
                vec![(30, "orphan".to_string())],
                "pid 99 does not exist: the chain stops, it does not guess past the gap"
            );
            assert!(fs.chain(555).is_empty());
            assert!(ProcFs::none().chain(20).is_empty());
        }

        #[test]
        fn a_session_context_reads_the_markers_and_the_chain_of_the_session() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(
                    671927,
                    "herdr",
                    1,
                    &["herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(671995, "fish", 671927, &["fish"], &[], Some("/dev/pts/3"))
                .process(
                    672012,
                    "claude",
                    671995,
                    &["claude"],
                    &[
                        "HERDR_ENV=1",
                        "HERDR_SOCKET_PATH=/home/blk/.config/herdr/herdr.sock",
                        "HERDR_PANE_ID=w2:p1",
                    ],
                    Some("/dev/pts/3"),
                );
            let context = proc.procfs().session_context(672012);
            assert_eq!(context.env.get("HERDR_ENV"), Some("1"));
            assert_eq!(
                context.env.get("HERDR_SOCKET_PATH"),
                Some(SESSION_HERDR_SOCKET)
            );
            let comms: Vec<&str> = context.ancestry.iter().map(|(_, c)| c.as_str()).collect();
            assert_eq!(comms, vec!["claude", "fish", "herdr", "systemd"]);
        }

        /// Nothing readable means "unknown", which plan_focus turns into the TUI-derived plan.
        #[test]
        fn an_unreadable_session_is_unknown_not_an_error() {
            let proc = FakeProc::new();
            let context = proc.procfs().session_context(424242);
            assert!(context.env.get("HERDR_ENV").is_none());
            assert!(context.ancestry.is_empty());
            let none = ProcFs::none().session_context(1);
            assert!(none.ancestry.is_empty());
        }

        #[test]
        fn a_scan_returns_only_the_matching_comm_with_argv_and_terminal() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(5, "herdr", 1, &["herdr", "server"], &[], Some("/dev/null"))
                .process(
                    9,
                    "herdr",
                    1,
                    &["herdr", "session", "attach", "default"],
                    &[],
                    Some("/dev/pts/13"),
                )
                .process(11, "fish", 1, &["fish"], &[], Some("/dev/pts/13"))
                .process(12, "herdr", 1, &["herdr"], &[], None);
            let found = proc.procfs().scan("herdr");
            let shape: Vec<(u32, Vec<&str>, Option<&str>)> = found
                .iter()
                .map(|e| {
                    (
                        e.pid,
                        e.argv.iter().map(String::as_str).collect(),
                        e.tty.as_deref(),
                    )
                })
                .collect();
            assert_eq!(
                shape,
                vec![
                    (5, vec!["herdr", "server"], None),
                    (
                        9,
                        vec!["herdr", "session", "attach", "default"],
                        Some("pts/13")
                    ),
                    (12, vec!["herdr"], None),
                ]
            );
            assert!(ProcFs::none().scan("herdr").is_empty());
        }
    }

    /// A backend that can focus, report its clients and reveal a client's
    /// terminal, recording each call. No process, no socket.
    struct Revealing {
        name: &'static str,
        focus_result: Result<FocusOutcome, MuxError>,
        clients: Option<Vec<String>>,
        reveal: Result<FocusOutcome, MuxError>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Revealing {
        fn leak(
            name: &'static str,
            clients: Option<&[&str]>,
            reveal: Result<FocusOutcome, MuxError>,
            log: &Arc<Mutex<Vec<String>>>,
        ) -> &'static Revealing {
            Box::leak(Box::new(Revealing {
                name,
                focus_result: Ok(FocusOutcome {
                    by: MatchedBy::SessionId,
                    partial: None,
                }),
                clients: clients.map(|c| c.iter().map(|s| (*s).to_string()).collect()),
                reveal,
                log: Arc::clone(log),
            }))
        }
    }

    impl MultiplexerBackend for Revealing {
        fn name(&self) -> &'static str {
            self.name
        }
        fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
            Some(Detection {
                inside: true,
                reachable: Ok(()),
            })
        }
        fn focus(
            &self,
            _: &EnvSnapshot,
            _: &EnvSnapshot,
            _: &ClaudeSession,
        ) -> Result<FocusOutcome, MuxError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("focus:{}", self.name));
            self.focus_result.clone()
        }
        fn client_ttys(&self, _scan: &ProcScan<'_>) -> Option<Vec<String>> {
            self.log
                .lock()
                .unwrap()
                .push(format!("client_ttys:{}", self.name));
            self.clients.clone()
        }
        fn focus_tty(
            &self,
            _: &EnvSnapshot,
            _: &EnvSnapshot,
            ttys: &[String],
        ) -> Result<FocusOutcome, MuxError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("focus_tty:{}:{}", self.name, ttys.join(",")));
            self.reveal.clone()
        }
    }

    fn revealed() -> Result<FocusOutcome, MuxError> {
        Ok(FocusOutcome {
            by: MatchedBy::Tty,
            partial: None,
        })
    }

    fn run_reveal(backends: &[Detected]) -> String {
        focus_with_procs(&focus_plan(backends), &session(), "alpha", &ProcFs::none())
    }

    /// The reveal tests must never read the real `/proc`: the fakes ignore the
    /// scan, and `ProcFs::none()` has no root.
    #[test]
    fn a_revealed_client_adds_no_note() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/13"]), revealed(), &log);
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        assert_eq!(
            run_reveal(&[detected(herdr), detected(tmux)]),
            "Switched to alpha"
        );
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "focus:herdr".to_string(),
                "client_ttys:herdr".to_string(),
                "focus_tty:tmux:pts/13".to_string()
            ],
            "focus first, then the winner's clients, then the other backend reveals them"
        );
    }

    #[test]
    fn several_clients_are_all_offered_to_the_revealing_backend() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/13", "pts/20"]), revealed(), &log);
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        run_reveal(&[detected(herdr), detected(tmux)]);
        assert!(
            log.lock()
                .unwrap()
                .contains(&"focus_tty:tmux:pts/13,pts/20".to_string()),
            "{:?}",
            log.lock().unwrap()
        );
    }

    #[test]
    fn a_client_in_a_terminal_no_other_backend_manages_is_a_note_not_an_error() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/20"]), revealed(), &log);
        let tmux = Revealing::leak(
            "tmux",
            None,
            Err(MuxError::NotFound(
                "no tmux pane shows that terminal".into(),
            )),
            &log,
        );
        let message = run_reveal(&[detected(herdr), detected(tmux)]);
        assert_eq!(
            message,
            "Switched to alpha (focused in herdr; its herdr client is not in a tmux pane)"
        );
        assert!(
            !message.contains("not found"),
            "the session WAS focused: no backend's not-found text may reach the user: {message}"
        );
    }

    #[test]
    fn no_attached_client_is_a_note_and_nothing_is_revealed() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&[]), revealed(), &log);
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        assert_eq!(
            run_reveal(&[detected(herdr), detected(tmux)]),
            "Switched to alpha (focused in herdr; no herdr client is attached)"
        );
        assert!(
            !log.lock()
                .unwrap()
                .iter()
                .any(|c| c.starts_with("focus_tty")),
            "with no client there is no terminal to reveal: {:?}",
            log.lock().unwrap()
        );
    }

    #[test]
    fn a_failing_reveal_is_a_note_that_keeps_the_reason_out_of_the_status_line() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/13"]), revealed(), &log);
        let tmux = Revealing::leak(
            "tmux",
            None,
            Err(MuxError::Failed(
                "tmux list-panes exited exit status: 1: no server running on /tmp/x".into(),
            )),
            &log,
        );
        assert_eq!(
            run_reveal(&[detected(herdr), detected(tmux)]),
            "Switched to alpha (focused in herdr; could not reveal its herdr client in tmux)"
        );
    }

    #[test]
    fn a_winner_without_a_client_concept_reveals_nothing() {
        let log = new_log();
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        let herdr = Revealing::leak("herdr", Some(&["pts/13"]), revealed(), &log);
        assert_eq!(
            run_reveal(&[detected(tmux), detected(herdr)]),
            "Switched to alpha"
        );
        assert!(
            !log.lock()
                .unwrap()
                .iter()
                .any(|c| c.starts_with("focus_tty")),
            "the winner (tmux) has no client terminal to reveal: {:?}",
            log.lock().unwrap()
        );
    }

    /// A TUI inside herdr and a session in herdr: there is no other multiplexer
    /// to reveal into, so no `/proc` walk and no note.
    #[test]
    fn a_lone_winner_has_nothing_to_reveal_into() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/13"]), revealed(), &log);
        assert_eq!(run_reveal(&[detected(herdr)]), "Switched to alpha");
        assert_eq!(*log.lock().unwrap(), vec!["focus:herdr".to_string()]);
    }

    #[test]
    fn the_reveal_note_follows_the_winners_own_note() {
        let log = new_log();
        let herdr: &'static Revealing = Box::leak(Box::new(Revealing {
            name: "herdr",
            focus_result: Ok(FocusOutcome {
                by: MatchedBy::Cwd,
                partial: Some("matched by working directory only".to_string()),
            }),
            clients: Some(vec![]),
            reveal: revealed(),
            log: Arc::clone(&log),
        }));
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        assert_eq!(
            run_reveal(&[detected(herdr), detected(tmux)]),
            "Switched to alpha (matched by working directory only; \
             focused in herdr; no herdr client is attached)"
        );
    }

    #[test]
    fn an_unreachable_backend_is_not_asked_to_reveal() {
        let log = new_log();
        let herdr = Revealing::leak("herdr", Some(&["pts/13"]), revealed(), &log);
        let tmux = Revealing::leak("tmux", None, revealed(), &log);
        let unreachable_tmux = Detected {
            backend: tmux,
            detection: Detection {
                inside: true,
                reachable: Err("no server".to_string()),
            },
        };
        assert_eq!(
            run_reveal(&[detected(herdr), unreachable_tmux]),
            "Switched to alpha"
        );
        assert!(
            !log.lock()
                .unwrap()
                .iter()
                .any(|c| c.starts_with("focus_tty")),
            "{:?}",
            log.lock().unwrap()
        );
    }

    #[test]
    fn a_backend_that_does_not_override_the_reveal_is_unsupported_and_never_scans() {
        struct Bare;
        impl MultiplexerBackend for Bare {
            fn name(&self) -> &'static str {
                "bare"
            }
            fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
                None
            }
        }
        assert_eq!(
            Bare.focus_tty(
                &EnvSnapshot::default(),
                &EnvSnapshot::default(),
                &["pts/1".to_string()]
            )
            .unwrap_err(),
            MuxError::Unsupported("bare cannot reveal a client terminal".into())
        );
        assert_eq!(
            Bare.client_ttys(&|_| panic!("a backend with no client concept must not scan")),
            None
        );
        assert_eq!(
            tmux::TMUX.client_ttys(&|_| panic!("tmux has no client concept: no /proc walk")),
            None
        );
    }

    // Both UI paths call `focus_message`, so driving `focus_message_in` with a laid-out `/proc` and
    // fixture scripts covers both.

    #[cfg(unix)]
    mod entry {
        use super::*;
        use crate::multiplexer::fixtures::{
            claude, pane_list_json, tmux_call, FakeProc, World, HERDR_SOCKET, LIST_CLIENTS_ARGS,
            LIST_PANES_ARGS, TMUX_SOCKET,
        };

        // No `--resume <id>` in the fake cmdline: it would make this file a `claude` argv site for
        // the census in `session_detector`.
        const SID_P1: &str = "6e02a046-aa43-4f2c-9b1e-0123456789ab";
        const SID_P2: &str = "f1644e8e-63f3-4d51-8a7c-0123456789ab";
        const SID_KNIT: &str = "c0ffee00-1111-4222-8333-444455556666";
        const TMUX_VALUE: &str = "/tmp/tmux-1000/default,3628116,0";

        const HERDR_SESSION_P1: [&str; 6] = [
            "HERDR_ENV=1",
            "HERDR_SOCKET_PATH=/home/blk/.config/herdr/herdr.sock",
            "HERDR_WORKSPACE_ID=w2",
            "HERDR_TAB_ID=w2:t1",
            "HERDR_PANE_ID=w2:p1",
            "TERM_PROGRAM=herdr",
        ];
        const HERDR_SESSION_P2: [&str; 6] = [
            "HERDR_ENV=1",
            "HERDR_SOCKET_PATH=/home/blk/.config/herdr/herdr.sock",
            "HERDR_WORKSPACE_ID=w2",
            "HERDR_TAB_ID=w2:t2",
            "HERDR_PANE_ID=w2:p2",
            "TERM_PROGRAM=herdr",
        ];

        /// A headless herdr server (671927) with two sessions, its client (pts/13) in tmux pane
        /// 0:0.0, the TUI in pane 0:0.1 (pts/8).
        fn measured_topology() -> FakeProc {
            let p = FakeProc::new();
            p.process(1, "systemd", 0, &["/sbin/init"], &[], None)
                .process(2384, "systemd", 1, &["systemd", "--user"], &[], None)
                .process(
                    671927,
                    "herdr",
                    2384,
                    &["/home/blk/.local/bin/herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(671995, "fish", 671927, &["fish"], &[], Some("/dev/pts/3"))
                .process(
                    672012,
                    "claude",
                    671995,
                    &["claude"],
                    &HERDR_SESSION_P1,
                    Some("/dev/pts/3"),
                )
                .process(672020, "fish", 671927, &["fish"], &[], Some("/dev/pts/4"))
                .process(
                    672048,
                    "claude",
                    672020,
                    &["claude"],
                    &HERDR_SESSION_P2,
                    Some("/dev/pts/4"),
                )
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(
                    3628117,
                    "fish",
                    3628116,
                    &["fish"],
                    &[],
                    Some("/dev/pts/13"),
                )
                .process(
                    3630647,
                    "herdr",
                    3628117,
                    &["herdr", "session", "attach", "default"],
                    &[],
                    Some("/dev/pts/13"),
                )
                .process(3629000, "fish", 3628116, &["fish"], &[], Some("/dev/pts/8"))
                .process(
                    3631000,
                    "gsd-meta-manager",
                    3629000,
                    &["gsd-meta-manager"],
                    &[],
                    Some("/dev/pts/8"),
                );
            p
        }

        const TUI_PID_IN_TMUX: u32 = 3631000;

        fn tmux_tui_env() -> EnvSnapshot {
            EnvSnapshot::from_pairs(&[("TMUX", TMUX_VALUE)])
        }

        fn herdr_panes() -> String {
            pane_list_json(&[("w2:p1", "w2:t1", SID_P1), ("w2:p2", "w2:t2", SID_P2)])
        }

        fn herdr_call(rest: &str) -> String {
            format!("herdr {rest} sock={HERDR_SOCKET}")
        }

        /// herdr focuses w2:p1, THEN tmux selects 0:0.0, for the Sessions panel and the tab-switch
        /// alike.
        #[test]
        fn a_herdr_session_is_focused_in_herdr_then_its_client_pane_is_selected_in_tmux() {
            let proc = measured_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/13 0:0.0\n/dev/pts/8 0:0.1\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    TUI_PID_IN_TMUX,
                    &claude(672012, Some(SID_P1), Some("pts/3")),
                    "sentriq",
                )
            });
            assert_eq!(message, "Switched to sentriq");
            assert!(!message.contains("not found in any tmux pane"), "{message}");
            assert_eq!(
                calls,
                vec![
                    herdr_call("pane list"),
                    herdr_call("agent focus w2:p1"),
                    tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS),
                    tmux_call(Some(TMUX_SOCKET), "select-window -t %1"),
                    tmux_call(Some(TMUX_SOCKET), "select-pane -t %1"),
                ],
                "the session id joins the pane (no process-info, no cwd guess); herdr acts on \
                 the SESSION's socket; tmux then selects the pane showing the herdr client"
            );
        }

        #[test]
        fn the_second_session_is_focused_in_its_own_pane() {
            let proc = measured_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/13 0:0.0\n/dev/pts/8 0:0.1\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    TUI_PID_IN_TMUX,
                    &claude(672048, Some(SID_P2), Some("pts/4")),
                    "sentriq",
                )
            });
            assert_eq!(message, "Switched to sentriq");
            assert!(
                calls.contains(&herdr_call("agent focus w2:p2")),
                "{calls:?}"
            );
            assert!(
                !calls.iter().any(|c| c.contains("process-info")),
                "the session-id tier is enough: {calls:?}"
            );
        }

        /// With several clients the first match in tmux's listing order wins, every time.
        #[test]
        fn several_clients_give_a_deterministic_tmux_pick() {
            let proc = measured_topology();
            proc.process(
                3640001,
                "herdr",
                3628117,
                &["herdr", "--session", "work"],
                &[],
                Some("/dev/pts/9"),
            )
            .process(
                3640002,
                "herdr",
                1,
                &["herdr", "session", "attach", "other"],
                &[],
                Some("/dev/pts/20"),
            );
            // pts/9 is listed before pts/13; pts/20 is in no tmux pane.
            let listing = "/dev/pts/8 0:0.1\n/dev/pts/9 0:1.0\n/dev/pts/13 0:0.0\n";
            let world = World::new(&herdr_panes(), listing);
            let run = || {
                world.run(|| {
                    focus_message_in(
                        &proc.procfs(),
                        &world.registry(),
                        &tmux_tui_env(),
                        TUI_PID_IN_TMUX,
                        &claude(672012, Some(SID_P1), Some("pts/3")),
                        "sentriq",
                    )
                })
            };
            let (first, calls) = run();
            let (second, _) = run();
            assert_eq!(first, "Switched to sentriq");
            assert_eq!(first, second);
            assert!(
                calls.contains(&tmux_call(Some(TMUX_SOCKET), "select-pane -t %2")),
                "the first matching pane in tmux's listing order: {calls:?}"
            );
        }

        // The location column: same process table, fixtures and routing as focus; the call log may
        // hold only read verbs.

        /// The label of `session`'s location (`-` when none), through the real
        /// `locate_sessions_in`, with the fixture programs' call log.
        fn located(
            proc: &FakeProc,
            world: &World,
            tui_env: &EnvSnapshot,
            tui_pid: u32,
            session: &ClaudeSession,
        ) -> (String, Vec<String>) {
            world.run(|| {
                let found = location::locate_sessions_in(
                    &proc.procfs(),
                    &world.registry(),
                    tui_env,
                    tui_pid,
                    std::slice::from_ref(session),
                );
                found
                    .get(&session.pid)
                    .and_then(|entry| entry.location.as_ref())
                    .map_or_else(|| "-".to_string(), |location| location.label())
            })
        }

        fn assert_reads_only(calls: &[String]) {
            for call in calls {
                assert!(
                    !call.contains("agent focus")
                        && !call.contains("tab focus")
                        && !call.contains("select-"),
                    "locating must not act: {calls:?}"
                );
            }
        }

        /// A tmux session: claude under a fish under the tmux server, on its
        /// own pts, with `$TMUX` in its environment.
        fn tmux_session_topology() -> FakeProc {
            let p = measured_topology();
            let tmux_env = format!("TMUX={TMUX_VALUE}");
            p.process(
                3700000,
                "fish",
                3628116,
                &["fish"],
                &[],
                Some("/dev/pts/21"),
            )
            .process(
                3700001,
                "claude",
                3700000,
                &["claude"],
                &[tmux_env.as_str()],
                Some("/dev/pts/21"),
            );
            p
        }

        #[test]
        fn locate_a_tmux_session_reads_list_panes_and_selects_nothing() {
            let proc = tmux_session_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/8 0:0.1\n/dev/pts/21 0:1.2\n");
            let (label, calls) = located(
                &proc,
                &world,
                &tmux_tui_env(),
                TUI_PID_IN_TMUX,
                &claude(3700001, None, Some("pts/21")),
            );
            assert_eq!(label, "tmux 0:1.2");
            assert_eq!(
                calls,
                vec![tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS)],
                "one read-only list-panes on the session's own server"
            );
            assert_reads_only(&calls);
        }

        #[test]
        fn locate_a_session_outside_any_multiplexer_is_absent_and_spawns_nothing() {
            let plain = FakeProc::new();
            plain
                .process(1, "systemd", 0, &["/sbin/init"], &[], None)
                .process(5000, "fish", 1, &["fish"], &[], Some("/dev/pts/30"))
                .process(5001, "claude", 5000, &["claude"], &[], Some("/dev/pts/30"))
                .process(5100, "gsd-meta-manager", 1, &[], &[], Some("/dev/pts/31"));
            let world = World::new(&herdr_panes(), "/dev/pts/30 0:0.0\n");
            let (label, calls) = located(
                &plain,
                &world,
                &EnvSnapshot::default(),
                5100,
                &claude(5001, None, Some("pts/30")),
            );
            assert_eq!(label, "-", "no multiplexer finds it");
            assert!(calls.is_empty(), "nothing was spawned: {calls:?}");
        }

        /// Found with one `pane list` and one `list-panes`; nothing is focused.
        #[test]
        fn locate_a_herdr_session_names_its_pane_and_the_tmux_pane_showing_its_client() {
            let proc = measured_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/13 0:0.0\n/dev/pts/8 0:0.1\n");
            let (label, calls) = located(
                &proc,
                &world,
                &tmux_tui_env(),
                TUI_PID_IN_TMUX,
                &claude(672012, Some(SID_P1), Some("pts/3")),
            );
            assert_eq!(label, "herdr w2:p1 (via tmux 0:0.0)");
            assert_eq!(
                calls,
                vec![
                    herdr_call("pane list"),
                    tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS),
                ]
            );
            assert_reads_only(&calls);
        }

        /// A herdr client in a terminal no tmux pane shows: the pane is still
        /// known, there is just no outer pane to name.
        #[test]
        fn locate_a_herdr_client_outside_tmux_has_no_via() {
            let proc = measured_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/8 0:0.1\n");
            let (label, calls) = located(
                &proc,
                &world,
                &tmux_tui_env(),
                TUI_PID_IN_TMUX,
                &claude(672012, Some(SID_P1), Some("pts/3")),
            );
            assert_eq!(label, "herdr w2:p1");
            assert_reads_only(&calls);
        }

        /// A herdr client in a plain terminal: the focus succeeded, so only a note, and tmux
        /// selects nothing.
        #[test]
        fn a_client_in_a_non_tmux_terminal_is_a_note_with_no_tmux_step() {
            let proc = measured_topology();
            let world = World::new(&herdr_panes(), "/dev/pts/8 0:0.1\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    TUI_PID_IN_TMUX,
                    &claude(672012, Some(SID_P1), Some("pts/3")),
                    "sentriq",
                )
            });
            assert_eq!(
                message,
                "Switched to sentriq (focused in herdr; its herdr client is not in a tmux pane)"
            );
            assert!(
                !calls.iter().any(|c| c.contains("select-")),
                "no tmux pane shows the client, so no tmux pane is selected: {calls:?}"
            );
        }

        #[test]
        fn no_attached_client_is_a_clear_partial_outcome_and_tmux_is_never_asked() {
            // The topology without the client.
            let gone = FakeProc::new();
            gone.process(1, "systemd", 0, &[], &[], None)
                .process(2384, "systemd", 1, &[], &[], None)
                .process(
                    671927,
                    "herdr",
                    2384,
                    &["herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(671995, "fish", 671927, &["fish"], &[], Some("/dev/pts/3"))
                .process(
                    672012,
                    "claude",
                    671995,
                    &["claude"],
                    &HERDR_SESSION_P1,
                    Some("/dev/pts/3"),
                )
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(3629000, "fish", 3628116, &["fish"], &[], Some("/dev/pts/8"))
                .process(
                    3631000,
                    "gsd-meta-manager",
                    3629000,
                    &[],
                    &[],
                    Some("/dev/pts/8"),
                );
            let world = World::new(&herdr_panes(), "/dev/pts/8 0:0.1\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &gone.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    TUI_PID_IN_TMUX,
                    &claude(672012, Some(SID_P1), Some("pts/3")),
                    "sentriq",
                )
            });
            assert_eq!(
                message,
                "Switched to sentriq (focused in herdr; no herdr client is attached)"
            );
            assert!(
                !calls.iter().any(|c| c.starts_with("tmux")),
                "nothing to reveal, so tmux is not asked: {calls:?}"
            );
        }

        /// TUI and session in different herdr workspaces: one `agent focus`, and no "requires
        /// running inside tmux" answer.
        #[test]
        fn a_herdr_tui_focuses_a_herdr_session_in_another_workspace() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(2384, "systemd", 1, &[], &[], None)
                .process(
                    671927,
                    "herdr",
                    2384,
                    &["herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(700000, "fish", 671927, &["fish"], &[], Some("/dev/pts/20"))
                .process(
                    700100,
                    "gsd-meta-manager",
                    700000,
                    &["gsd-meta-manager"],
                    &[],
                    Some("/dev/pts/20"),
                )
                .process(700400, "fish", 671927, &["fish"], &[], Some("/dev/pts/21"))
                .process(
                    700500,
                    "claude",
                    700400,
                    &["claude"],
                    &[
                        "HERDR_ENV=1",
                        "HERDR_SOCKET_PATH=/home/blk/.config/herdr/herdr.sock",
                        "HERDR_WORKSPACE_ID=w6",
                        "HERDR_PANE_ID=w6:p1",
                    ],
                    Some("/dev/pts/21"),
                );
            let panes = pane_list_json(&[
                ("w2:p5", "w2:t5", "00000000-0000-4000-8000-000000000000"),
                ("w6:p1", "w6:t1", SID_KNIT),
            ]);
            let world = World::new(&panes, "");
            let tui_env = EnvSnapshot::from_pairs(&[
                ("HERDR_ENV", "1"),
                ("HERDR_SOCKET_PATH", HERDR_SOCKET),
                ("HERDR_WORKSPACE_ID", "w2"),
            ]);
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tui_env,
                    700100,
                    &claude(700500, Some(SID_KNIT), Some("pts/21")),
                    "knit",
                )
            });
            assert_eq!(message, "Switched to knit");
            assert!(!message.contains("Tab-switching requires"), "{message}");
            assert!(!message.contains("no $TMUX set"), "{message}");
            assert_eq!(
                calls,
                vec![herdr_call("pane list"), herdr_call("agent focus w6:p1")],
                "the session's own pane in the other workspace, and no tmux step: the TUI \
                 and the session are both in herdr"
            );
        }

        /// TUI in herdr, session in tmux: tmux is addressed with `-S` from the session's `$TMUX`;
        /// herdr is not asked.
        #[test]
        fn a_herdr_tui_focuses_a_tmux_session_through_the_sessions_own_tmux_socket() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(2384, "systemd", 1, &[], &[], None)
                .process(
                    671927,
                    "herdr",
                    2384,
                    &["herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(700000, "fish", 671927, &["fish"], &[], Some("/dev/pts/20"))
                .process(
                    700100,
                    "gsd-meta-manager",
                    700000,
                    &[],
                    &[],
                    Some("/dev/pts/20"),
                )
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(800400, "fish", 3628116, &["fish"], &[], Some("/dev/pts/5"))
                .process(
                    800500,
                    "claude",
                    800400,
                    &["claude"],
                    &["TMUX=/tmp/tmux-1000/default,3628116,0", "TMUX_PANE=%4"],
                    Some("/dev/pts/5"),
                );
            let world = World::new(&herdr_panes(), "/dev/pts/5 0:1.2\n/dev/pts/6 0:2.0\n");
            let tui_env = EnvSnapshot::from_pairs(&[
                ("HERDR_ENV", "1"),
                ("HERDR_SOCKET_PATH", HERDR_SOCKET),
                ("HERDR_WORKSPACE_ID", "w2"),
            ]);
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tui_env,
                    700100,
                    &claude(800500, None, Some("pts/5")),
                    "alpha",
                )
            });
            assert_eq!(message, "Switched to alpha");
            assert_eq!(
                calls,
                vec![
                    tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS),
                    tmux_call(Some(TMUX_SOCKET), "select-window -t %1"),
                    tmux_call(Some(TMUX_SOCKET), "select-pane -t %1"),
                ],
                "tmux first, on the session's socket; herdr (the TUI's) is never needed"
            );
        }

        /// The TUI and the session are on DIFFERENT tmux servers: the session's
        /// socket wins, not the TUI's.
        #[test]
        fn a_session_on_another_tmux_server_is_addressed_by_its_own_socket() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(
                    3631000,
                    "gsd-meta-manager",
                    3628116,
                    &[],
                    &[],
                    Some("/dev/pts/8"),
                )
                .process(
                    4000001,
                    "tmux: server",
                    1,
                    &["tmux", "-L", "work"],
                    &[],
                    None,
                )
                .process(
                    4000100,
                    "claude",
                    4000001,
                    &["claude"],
                    &["TMUX=/tmp/tmux-1000/work,4000001,0"],
                    Some("/dev/pts/5"),
                );
            let world = World::new("", "/dev/pts/5 work:0.0\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    3631000,
                    &claude(4000100, None, Some("pts/5")),
                    "alpha",
                )
            });
            assert_eq!(message, "Switched to alpha");
            assert_eq!(
                calls,
                vec![
                    tmux_call(Some("/tmp/tmux-1000/work"), LIST_PANES_ARGS),
                    tmux_call(Some("/tmp/tmux-1000/work"), "select-window -t %1"),
                    tmux_call(Some("/tmp/tmux-1000/work"), "select-pane -t %1"),
                ]
            );
        }

        /// A `$TMUX` that names no absolute socket is dropped, so it never reaches `tmux -S`.
        #[test]
        fn a_relative_tmux_socket_in_a_sessions_environment_is_never_used() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(
                    671927,
                    "herdr",
                    1,
                    &["herdr", "server"],
                    &[],
                    Some("/dev/null"),
                )
                .process(
                    700100,
                    "gsd-meta-manager",
                    671927,
                    &[],
                    &[],
                    Some("/dev/pts/20"),
                )
                .process(
                    800500,
                    "claude",
                    1,
                    &["claude"],
                    &["TMUX=relative/sock,1,0"],
                    Some("/dev/pts/5"),
                );
            let world = World::new(&herdr_panes(), "/dev/pts/5 0:1.2\n");
            let tui_env =
                EnvSnapshot::from_pairs(&[("HERDR_ENV", "1"), ("HERDR_SOCKET_PATH", HERDR_SOCKET)]);
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tui_env,
                    700100,
                    &claude(800500, None, Some("pts/5")),
                    "alpha",
                )
            });
            assert!(
                !calls.is_empty() && calls.iter().all(|c| c.starts_with("herdr")),
                "the garbage value must not reach tmux; only the TUI's own herdr was asked: \
                 {calls:?} / {message}"
            );
            assert!(!message.starts_with("Switched"), "{message}");
        }

        /// A tmux-only user gets the tmux-only behavior.
        #[test]
        fn a_tmux_session_in_a_tmux_tui_is_focused_by_tmux_alone() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(
                    3631000,
                    "gsd-meta-manager",
                    3628116,
                    &[],
                    &[],
                    Some("/dev/pts/8"),
                )
                .process(
                    3632000,
                    "claude",
                    3628116,
                    &["claude"],
                    &[&format!("TMUX={TMUX_VALUE}")],
                    Some("/dev/pts/5"),
                );
            let world = World::new("", "/dev/pts/5 0:3.0\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    3631000,
                    &claude(3632000, None, Some("pts/5")),
                    "alpha",
                )
            });
            assert_eq!(message, "Switched to alpha");
            assert_eq!(calls.len(), 3, "{calls:?}");
            assert!(calls.iter().all(|c| c.starts_with("tmux")), "{calls:?}");
        }

        /// When the session's process cannot be read, the TUI-derived plan and tmux's own wording
        /// apply.
        #[test]
        fn an_unreadable_session_falls_back_to_the_tuis_own_backends_verbatim() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(3628116, "tmux: server", 1, &["tmux"], &[], None)
                .process(
                    3631000,
                    "gsd-meta-manager",
                    3628116,
                    &[],
                    &[],
                    Some("/dev/pts/8"),
                );
            let world = World::new("", "/dev/pts/8 0:0.1\n");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &tmux_tui_env(),
                    3631000,
                    &claude(999_999, None, Some("pts/3")),
                    "alpha",
                )
            });
            assert_eq!(
                message,
                "TTY pts/3 not found in any tmux pane (session may have exited)"
            );
            assert_eq!(
                calls,
                vec![tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS)],
                "no select step when nothing matched"
            );
        }

        /// With no multiplexer anywhere, the "none detected" text.
        #[test]
        fn no_multiplexer_anywhere_is_the_none_detected_text() {
            let proc = FakeProc::new();
            proc.process(1, "systemd", 0, &[], &[], None)
                .process(500, "gsd-meta-manager", 1, &[], &[], Some("/dev/pts/1"))
                .process(
                    600,
                    "claude",
                    1,
                    &["claude"],
                    &["PATH=/usr/bin"],
                    Some("/dev/pts/2"),
                );
            let world = World::new("", "");
            let (message, calls) = world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    &EnvSnapshot::default(),
                    500,
                    &claude(600, None, Some("pts/2")),
                    "alpha",
                )
            });
            assert_eq!(
                message,
                "Tab-switching requires running inside tmux or herdr (none detected)"
            );
            assert!(calls.is_empty());
        }

        /// The TUI in pane `%1` of session `main`, the target in pane `%2` of `my proj`.
        const TWO_SESSIONS: &str = "/dev/pts/8 main:0.1\n/dev/pts/21 my proj:1.2\n";
        /// Somebody else's terminal, and the user's on the TUI's pane.
        const TWO_CLIENTS: &str = "100 %5 $3 /dev/pts/40\n90 %1 $0 /dev/pts/2\n";

        /// The TUI's environment on the measured tmux server, in `pane`.
        fn tmux_tui_env_in(pane: &str) -> EnvSnapshot {
            EnvSnapshot::from_pairs(&[("TMUX", TMUX_VALUE), ("TMUX_PANE", pane)])
        }

        /// Focus the Claude session on pts/21 of [`tmux_session_topology`].
        fn focus_the_tmux_session(world: &World, tui_env: &EnvSnapshot) -> (String, Vec<String>) {
            let proc = tmux_session_topology();
            world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    tui_env,
                    TUI_PID_IN_TMUX,
                    &claude(3700001, None, Some("pts/21")),
                    "alpha",
                )
            })
        }

        /// Focus the herdr session of [`measured_topology`].
        fn focus_the_herdr_session(world: &World, tui_env: &EnvSnapshot) -> (String, Vec<String>) {
            let proc = measured_topology();
            world.run(|| {
                focus_message_in(
                    &proc.procfs(),
                    &world.registry(),
                    tui_env,
                    TUI_PID_IN_TMUX,
                    &claude(672012, Some(SID_P1), Some("pts/3")),
                    "sentriq",
                )
            })
        }

        fn switches(calls: &[String]) -> Vec<&String> {
            calls
                .iter()
                .filter(|call| call.contains("switch-client"))
                .collect()
        }

        #[test]
        fn focus_moves_the_users_client_to_the_other_session() {
            let world = World::new("", TWO_SESSIONS);
            world.clients(TWO_CLIENTS);
            let (message, calls) = focus_the_tmux_session(&world, &tmux_tui_env_in("%1"));
            assert_eq!(message, "Switched to alpha");
            assert_eq!(
                calls,
                [
                    LIST_PANES_ARGS,
                    LIST_CLIENTS_ARGS,
                    "switch-client -c /dev/pts/2 -t %2",
                    "select-window -t %2",
                    "select-pane -t %2",
                ]
                .map(|rest| tmux_call(Some(TMUX_SOCKET), rest)),
                "the terminal that shows the TUI moves, and no other"
            );
        }

        #[test]
        fn the_reveal_moves_the_users_client_too() {
            let world = World::new(
                &herdr_panes(),
                "/dev/pts/13 other:0.0\n/dev/pts/8 main:0.1\n",
            );
            world.clients("100 %1 $0 /dev/pts/40\n90 %2 $1 /dev/pts/2\n");
            let (message, calls) = focus_the_herdr_session(&world, &tmux_tui_env_in("%2"));
            assert_eq!(message, "Switched to sentriq");
            assert_eq!(
                switches(&calls),
                [&tmux_call(
                    Some(TMUX_SOCKET),
                    "switch-client -c /dev/pts/2 -t %1"
                )]
            );
        }

        #[test]
        fn focus_never_moves_a_client_it_cannot_attribute() {
            let elsewhere = EnvSnapshot::from_pairs(&[
                ("TMUX", "/tmp/tmux-1000/work,4000001,0"),
                ("TMUX_PANE", "%1"),
            ]);
            let rows = [
                ("another server", elsewhere, TWO_CLIENTS),
                ("no $TMUX_PANE", tmux_tui_env(), TWO_CLIENTS),
                ("an empty one", tmux_tui_env_in(""), "90  $0 /dev/pts/2\n"),
                (
                    "one that is no id",
                    tmux_tui_env_in("1"),
                    "90 1 $0 /dev/pts/2\n",
                ),
                ("a pane no client shows", tmux_tui_env_in("%4"), TWO_CLIENTS),
                (
                    "a client without a tty",
                    tmux_tui_env_in("%1"),
                    "90 %1 $0 \n",
                ),
            ];
            for (label, tui_env, clients) in rows {
                let world = World::new("", TWO_SESSIONS);
                world.clients(clients);
                let (message, calls) = focus_the_tmux_session(&world, &tui_env);
                assert_eq!(message, "Switched to alpha", "{label}");
                assert!(switches(&calls).is_empty(), "{label}: {calls:?}");
            }
        }

        /// The session's own `$TMUX_PANE` says nothing about the user's terminal.
        #[test]
        fn a_sessions_tmux_pane_is_never_taken_over() {
            let block = b"TMUX=/tmp/tmux-1000/default,1,0\0TMUX_PANE=%1\0";
            let env = EnvSnapshot::from_environ_block(block);
            assert!(env.get("TMUX").is_some());
            assert_eq!(env.get("TMUX_PANE"), None);
        }

        #[test]
        fn focus_within_the_same_session_switches_no_client() {
            let world = World::new("", "/dev/pts/8 main:0.1\n/dev/pts/21 main:1.2\n");
            world.clients(TWO_CLIENTS);
            let (message, calls) = focus_the_tmux_session(&world, &tmux_tui_env_in("%1"));
            assert_eq!(message, "Switched to alpha");
            assert!(switches(&calls).is_empty(), "{calls:?}");
            assert!(calls.contains(&tmux_call(Some(TMUX_SOCKET), "select-window -t %2")));
        }

        #[test]
        fn focus_of_a_session_no_terminal_shows_says_so() {
            for (name, shown) in [("my proj", "my proj"), ("a\u{202e}b", "aU+202Eb")] {
                let listing = format!("/dev/pts/8 main:0.1\n/dev/pts/21 {name}:1.2\n");
                let world = World::new("", &listing);
                world.detach(name);
                let (message, _) = focus_the_tmux_session(&world, &tmux_tui_env());
                assert_eq!(
                    message,
                    format!("Switched to alpha (the tmux session {shown} is shown in no terminal)")
                );
            }
        }

        #[test]
        fn a_failed_window_selection_is_a_failed_focus() {
            let world = World::new("", TWO_SESSIONS);
            world.fail("select-window");
            let (message, calls) = focus_the_tmux_session(&world, &tmux_tui_env());
            assert_eq!(
                message,
                "tmux select-window exited exit status: 1: select-window refused"
            );
            assert!(!message.starts_with(FOCUS_OK_PREFIX));
            assert!(
                !calls.iter().any(|call| call.contains("select-pane")),
                "{calls:?}"
            );
        }

        #[test]
        fn a_failed_pane_selection_or_client_switch_is_noted() {
            for (verb, note) in [
                ("select-pane", "window selected, not the pane"),
                (
                    "switch-client",
                    "could not move this terminal to the tmux session my proj",
                ),
                (
                    "list-clients",
                    "could not check whether this terminal shows the tmux session my proj",
                ),
            ] {
                let world = World::new("", TWO_SESSIONS);
                world.clients(TWO_CLIENTS);
                world.fail(verb);
                let (message, _) = focus_the_tmux_session(&world, &tmux_tui_env_in("%1"));
                assert_eq!(message, format!("Switched to alpha ({note})"));
            }
        }

        #[test]
        fn a_note_of_the_reveal_reaches_the_message() {
            let world = World::new(
                &herdr_panes(),
                "/dev/pts/13 other:0.0\n/dev/pts/8 main:0.1\n",
            );
            world.detach("other");
            let (message, _) = focus_the_herdr_session(&world, &tmux_tui_env());
            assert_eq!(
                message,
                "Switched to sentriq \
                 (focused in herdr; the tmux session other is shown in no terminal)"
            );
        }
    }
}
