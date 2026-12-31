#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_os = "linux"))]
use std::process::Command;

use crate::text::Untrusted;

/// Codex sessions are never resumable: the only resume producer (`crate::ui::screens::detail`)
/// spells a `claude` argv, so a Codex thread id must never reach it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    Claude,
    Codex,
}

impl SessionKind {
    pub fn label(self) -> &'static str {
        match self {
            SessionKind::Claude => "Claude",
            SessionKind::Codex => "Codex",
        }
    }
}

/// One live `claude` or `codex` process seen through `/proc`. A Claude id is read from argv, a
/// Codex id from an open thread-lock file.
/// `session_id` is [`Untrusted`]: another process wrote it, possibly non-ASCII. `tty` is a kernel
/// `/dev/` path.
#[derive(Debug, Clone)]
pub struct ClaudeSession {
    pub pid: u32,
    /// Only [`SessionKind::Claude`] is resumable.
    pub kind: SessionKind,
    pub session_id: Option<Untrusted>,
    pub working_dir: PathBuf,
    pub start_time: Option<u64>,
    /// TTY without "/dev/" (e.g. "pts/3"). `crate::multiplexer::tmux` requires exact equality: a
    /// substring test would let "pts/1" select "pts/12".
    pub tty: Option<String>,
}

/// Running Claude Code and Codex CLI sessions from `/proc`, Claude first; unreadable processes are
/// skipped. Blocking.
pub fn detect_sessions() -> Vec<ClaudeSession> {
    let [claude, codex] = pids_of([CLAUDE_PROGRAM, CODEX_PROGRAM]).unwrap_or_default();
    let claude = claude.into_iter().filter_map(build_session);
    let codex = codex.into_iter().filter_map(build_codex_session);
    claude.chain(codex).collect()
}

const CLAUDE_PROGRAM: &str = "claude";

/// Also the argv[0] basename [`codex_cmdline_is_interactive`] requires.
const CODEX_PROGRAM: &str = "codex";

/// Codex subcommands without the interactive TUI, refused anywhere before `--`. `e` aliases `exec`.
const NON_INTERACTIVE_CODEX_SUBCOMMANDS: [&str; 6] = [
    "exec",
    "e",
    "app-server",
    "exec-server",
    "mcp",
    "mcp-server",
];

/// Ordinary words that can also name a profile or session (`codex -p review`), so they count only
/// directly after `codex`.
const NON_INTERACTIVE_CODEX_FIRST_ARGUMENTS: [&str; 17] = [
    "review",
    "sandbox",
    "remote-control",
    "login",
    "logout",
    "update",
    "doctor",
    "debug",
    "plugin",
    "completion",
    "features",
    "queue",
    "archive",
    "unarchive",
    "delete",
    "migrate-rollouts",
    "migrate-nfs-db",
];

/// Codex's per-thread writer locks, under `$CODEX_HOME` (default `~/.codex`); matched by name, not
/// location.
const CODEX_THREAD_LOCK_DIR: &str = "thread-writer-locks";

/// Bounds the per-poll work a process named `codex` can cause.
const CODEX_FD_SCAN_LIMIT: usize = 4096;

/// Bounds the per-poll work that many processes named `codex` can cause.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const CODEX_PROCESS_SCAN_LIMIT: usize = 1024;

/// PIDs of the processes named exactly as each of `names`, ascending; `None` when they cannot be
/// listed. `GSDMM_PROC_DIR` replaces `/proc` for the listing only, so a test does not see its
/// user's programs.
#[cfg(target_os = "linux")]
fn pids_of<const N: usize>(names: [&str; N]) -> Option<[Vec<u32>; N]> {
    let proc_dir = std::env::var_os("GSDMM_PROC_DIR").filter(|dir| !dir.is_empty());
    pids_named(
        Path::new(proc_dir.as_deref().unwrap_or("/proc".as_ref())),
        names,
    )
}

/// No PID at all is `None` too: a real listing always holds this process.
#[cfg(target_os = "linux")]
fn pids_named<const N: usize>(proc_dir: &Path, names: [&str; N]) -> Option<[Vec<u32>; N]> {
    let mut found: [Vec<u32>; N] = std::array::from_fn(|_| Vec::new());
    let mut any = false;
    for entry in std::fs::read_dir(proc_dir).ok()?.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse().ok()) else {
            continue;
        };
        any = true;
        // The process may have ended in the meantime.
        let Ok(comm) = std::fs::read(entry.path().join("comm")) else {
            continue;
        };
        let comm = comm.strip_suffix(b"\n").unwrap_or(&comm);
        if let Some(at) = names.iter().position(|name| name.as_bytes() == comm) {
            found[at].push(pid);
        }
    }
    found.iter_mut().for_each(|pids| pids.sort_unstable());
    any.then_some(found)
}

/// No `/proc` here, so `pgrep` is asked; a name it cannot answer for has no PIDs.
#[cfg(not(target_os = "linux"))]
fn pids_of<const N: usize>(names: [&str; N]) -> Option<[Vec<u32>; N]> {
    Some(names.map(|name| pgrep_exact(name).unwrap_or_default()))
}

/// A wedged process table must not hang the session poll; `pgrep` normally answers in milliseconds.
#[cfg(not(target_os = "linux"))]
const PGREP_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

/// `None` when `pgrep` could not run or exceeded [`PGREP_BUDGET`]; empty when nothing matched.
#[cfg(not(target_os = "linux"))]
fn pgrep_exact(name: &str) -> Option<Vec<u32>> {
    let output = crate::bounded_output::stdout_within(
        Command::new("pgrep").args(["-x", name]),
        PGREP_BUDGET,
    )?;

    if !output.status.success() {
        return Some(Vec::new());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let pids: Vec<u32> = stdout
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect();

    Some(pids)
}

fn build_session(pid: u32) -> Option<ClaudeSession> {
    let working_dir = read_cwd(pid)?;

    let session_id = read_session_id(pid);

    let start_time = read_start_time(pid);

    let tty = read_tty(pid);

    Some(ClaudeSession {
        pid,
        kind: SessionKind::Claude,
        session_id,
        working_dir,
        start_time,
        tty,
    })
}

/// `None` unless an interactive TUI with a readable cwd. Lock files are only readlinked from
/// `/proc/<pid>/fd`, never opened, stat'ed or locked: that could interfere with Codex's own
/// locking.
fn build_codex_session(pid: u32) -> Option<ClaudeSession> {
    let cmdline = std::fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    if !codex_cmdline_is_interactive(&cmdline) {
        return None;
    }
    let tty = read_tty(pid)?;
    let working_dir = read_cwd(pid)?;

    Some(ClaudeSession {
        pid,
        kind: SessionKind::Codex,
        session_id: codex_thread_id_from_fd_targets(&read_fd_targets(pid)),
        working_dir,
        start_time: read_start_time(pid),
        tty: Some(tty),
    })
}

fn read_fd_targets(pid: u32) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(format!("/proc/{}/fd", pid)) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    entries
        .take(CODEX_FD_SCAN_LIMIT)
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .collect()
}

/// argv[0] must be exactly `codex` (not the `codex-linux-sandbox` helper, which shares the comm)
/// and no non-interactive subcommand may precede `--`. Only whole arguments match.
pub(crate) fn codex_cmdline_is_interactive(cmdline: &[u8]) -> bool {
    let mut args = cmdline.split(|&b| b == 0);
    let program = match args.next() {
        Some(program) => program,
        None => return false,
    };
    let basename = program.rsplit(|&b| b == b'/').next().unwrap_or(program);
    if basename != CODEX_PROGRAM.as_bytes() {
        return false;
    }
    let one_of = |subcommands: &[&str], element: &[u8]| {
        subcommands.iter().any(|sub| element == sub.as_bytes())
    };
    let first = args.clone().next().unwrap_or_default();
    !one_of(&NON_INTERACTIVE_CODEX_FIRST_ARGUMENTS, first)
        && !args
            .take_while(|element| *element != b"--")
            .any(|element| one_of(&NON_INTERACTIVE_CODEX_SUBCOMMANDS, element))
}

/// The lowest `thread-writer-locks/<uuid>.lock` among the open fds: an idle TUI can also hold a
/// later review thread's lock, and UUIDv7 order is creation order (heuristic). Nothing is opened.
pub(crate) fn codex_thread_id_from_fd_targets(targets: &[PathBuf]) -> Option<Untrusted> {
    targets
        .iter()
        .filter_map(|target| {
            let parent = target.parent()?.file_name()?;
            if parent != CODEX_THREAD_LOCK_DIR {
                return None;
            }
            if target.extension()? != "lock" {
                return None;
            }
            let stem = target.file_stem()?.to_str()?;
            is_lowercase_canonical_uuid(stem).then_some(stem)
        })
        .min()
        .map(|stem| Untrusted::from_untrusted_source(stem.to_string()))
}

/// The version nibble is not checked.
fn is_lowercase_canonical_uuid(stem: &str) -> bool {
    stem.len() == 36
        && stem.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

/// `pid`'s stdin terminal, like `pts/3`; `None` for a pipe, `/dev/null` or any non-terminal.
fn read_tty(pid: u32) -> Option<String> {
    let link = std::fs::read_link(format!("/proc/{}/fd/0", pid)).ok()?;
    crate::multiplexer::terminal_name(&link)
}

/// Deliberately unvalidated beyond non-emptiness: `claude` also resumes by session title, so a rule
/// refusing `-h` would silently drop real sessions.
/// Safe only because `resume_terminal_argv` (`crate::ui::screens::detail`) fuses it as
/// `--resume=<id>`, so it cannot become an option (CWE-88).
fn read_session_id(pid: u32) -> Option<Untrusted> {
    let cmdline = std::fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    session_id_in_cmdline(&cmdline)
}

/// Split form, `claude --resume <id>`, as typed by hand.
const RESUME_OPTION_NAME: &[u8] = b"--resume";

/// The single-element form this build emits
/// (`crate::ui::screens::detail::RESUME_OPTION_FUSED_PREFIX`); round-trip tests there keep the two
/// spellings from drifting.
const RESUME_OPTION_FUSED_PREFIX: &[u8] = b"--resume=";

/// Short for `--resume`, read as `-r <id>` or `-r<id>`. The attached form is unambiguous only while
/// `-r` is `claude`'s sole `r` short option (measured at 2.1.250; re-check on CLI upgrades).
const RESUME_OPTION_SHORT_NAME: &[u8] = b"-r";

/// `claude` 2.1.250 documents `--session-id <uuid>`; external launchers may pass it.
const SESSION_ID_OPTION_NAME: &[u8] = b"--session-id";

/// Measured at `claude` 2.1.250; no producer in this build emits it, an external launcher may.
const SESSION_ID_OPTION_FUSED_PREFIX: &[u8] = b"--session-id=";

/// Every spelling [`session_id_in_cmdline`] reads. A space before `<id>` means two argv elements,
/// else one.
/// Tests pin this to the parser, but miss a spelling written as an inline literal instead of an
/// `*OPTION*` constant.
#[cfg(test)]
pub(crate) const RECOGNISED_SESSION_ID_SPELLINGS: [&str; 6] = [
    "--resume=<id>",
    "--resume <id>",
    "-r<id>",
    "-r <id>",
    "--session-id=<id>",
    "--session-id <id>",
];

/// The argv elements (without program name) of one template; panics if it does not end in `<id>`.
#[cfg(test)]
pub(crate) fn recognised_spelling_argv(template: &str, id: &str) -> Vec<String> {
    let remainder = template.strip_suffix("<id>").unwrap_or_else(|| {
        panic!("census template {template:?} does not end with the `<id>` placeholder")
    });
    match remainder.strip_suffix(' ') {
        Some(option) => vec![option.to_string(), id.to_string()],
        None => vec![format!("{remainder}{id}")],
    }
}

/// `Resume` outranks `Assigned` whatever the argv order: `claude` reuses the resumed id unless
/// asked to fork, which this build never does (a test enforces it). An externally forked session is
/// misreported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionIdRank {
    /// The conversation the process is actually in.
    Resume,
    /// The id assigned to a fresh run; the live one only when nothing was resumed.
    Assigned,
}

/// Session id in `/proc/<pid>/cmdline` bytes, split from the I/O so tests can round-trip the argv
/// this build emits. Scans up to `--`; [`SessionIdRank`] decides, then the leftmost.
/// An option-shaped successor is the value of `--session-id` (required) but not of `--resume`/`-r`
/// (optional). The value stays byte-identical and unvalidated (see [`read_session_id`]); only
/// invalid UTF-8 or blank values are skipped.
pub(crate) fn session_id_in_cmdline(cmdline: &[u8]) -> Option<Untrusted> {
    let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();

    // Two slots, not an early return: a later `--resume` still outranks an earlier `--session-id`.
    let mut first_resume: Option<Untrusted> = None;
    let mut first_assigned: Option<Untrusted> = None;

    let mut index = 0;
    while index < args.len() {
        let element = args[index];
        if element == b"--" {
            break;
        }
        let found: Option<(&[u8], SessionIdRank)> =
            if let Some(suffix) = element.strip_prefix(RESUME_OPTION_FUSED_PREFIX) {
                Some((suffix, SessionIdRank::Resume))
            } else if element == RESUME_OPTION_NAME || element == RESUME_OPTION_SHORT_NAME {
                // `--resume`'s value is optional: an option-shaped successor is not consumed, so an
                // id behind it (`-r -p --session-id <uuid>`) is not shadowed.
                match args.get(index + 1).copied() {
                    Some(next) if is_option_shaped(next) => None,
                    Some(next) => {
                        index += 1;
                        Some((next, SessionIdRank::Resume))
                    }
                    None => {
                        index += 1;
                        None
                    }
                }
            } else if element.starts_with(RESUME_OPTION_SHORT_NAME)
                && element.len() > RESUME_OPTION_SHORT_NAME.len()
            {
                // No leading `=` is stripped: `claude` 2.1.250 binds `-r=abc` as `=abc`.
                Some((
                    &element[RESUME_OPTION_SHORT_NAME.len()..],
                    SessionIdRank::Resume,
                ))
            } else if let Some(suffix) = element.strip_prefix(SESSION_ID_OPTION_FUSED_PREFIX) {
                Some((suffix, SessionIdRank::Assigned))
            } else if element == SESSION_ID_OPTION_NAME {
                let next = args.get(index + 1).copied();
                index += 1;
                next.map(|value| (value, SessionIdRank::Assigned))
            } else {
                None
            };

        if let Some((candidate, rank)) = found {
            // Ill-formed UTF-8 is skipped: a lossy decode would invent an id no process carries.
            if let Ok(text) = std::str::from_utf8(candidate) {
                // `trim` is only the test: returning the trimmed text would name a different
                // session.
                if !text.trim().is_empty() {
                    let slot = match rank {
                        SessionIdRank::Resume => &mut first_resume,
                        SessionIdRank::Assigned => &mut first_assigned,
                    };
                    if slot.is_none() {
                        *slot = Some(Untrusted::from_untrusted_source(text.to_string()));
                    }
                }
            }
        }

        index += 1;
    }

    first_resume.or(first_assigned)
}

/// `claude` parses such a successor of a bare `--resume` / `-r` as a new option (measured at
/// 2.1.312). Assumed: a lone `-` is a value, `-5` an option.
fn is_option_shaped(element: &[u8]) -> bool {
    element.len() > 1 && element[0] == b'-'
}

fn read_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    parse_stat_starttime(&stat)
}

/// Field 22 (`starttime`) of `/proc/<pid>/stat`. The comm may hold spaces and `)`, so fields are
/// counted from the last `)`.
pub(crate) fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let after_comm = stat.rfind(')')?.checked_add(1)?;
    let rest = stat.get(after_comm..)?;
    // Index 19 after the comm is field 22 (starttime).
    let field = rest.split_whitespace().nth(19)?;
    field.parse::<u64>().ok()
}

/// `None` when the process is gone or belongs to another user.
fn read_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", pid)).ok()
}

/// Read-only facts: producing one never signals a process or opens its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PidObservation {
    /// No process table, or an error other than "no such pid"; never to be read as absent.
    Unknown,
    /// The process table was readable and holds no such pid.
    Absent,
    /// Either fact is `None` when unreadable.
    Present {
        /// procfs `starttime` (clock ticks since boot), from [`parse_stat_starttime`].
        start_time: Option<u64>,
        cwd: Option<PathBuf>,
    },
}

/// Process-table facts for the running-agents view. `None` and `Unknown` mean "could not say",
/// never absent. No implementation signals, traces or opens the files of a process.
pub trait ProcessProbe {
    fn observe(&self, pid: u32) -> PidObservation;
    /// `None` when it could not be established.
    fn codex_cwds(&self) -> Option<&[PathBuf]>;
}

/// Knows and reads nothing. Compiled everywhere so Linux tests cover the non-Linux behaviour.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProcessProbe;

impl ProcessProbe for NoProcessProbe {
    fn observe(&self, _pid: u32) -> PidObservation {
        PidObservation::Unknown
    }

    fn codex_cwds(&self) -> Option<&[PathBuf]> {
        None
    }
}

/// Read-only: stat and cwd link only, no `kill(pid, 0)`, ptrace or fd opening. Memoised per pid;
/// one instance per poll.
#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub struct ProcfsProbe {
    observed: std::cell::RefCell<std::collections::HashMap<u32, PidObservation>>,
    codex: std::cell::OnceCell<Option<Vec<PathBuf>>>,
}

#[cfg(target_os = "linux")]
impl ProcfsProbe {
    pub fn new() -> Self {
        Self::default()
    }

    fn observe_uncached(pid: u32) -> PidObservation {
        // procfs not mounted (or not ours to read): never guess.
        if std::fs::read_to_string("/proc/self/stat").is_err() {
            return PidObservation::Unknown;
        }
        match std::fs::symlink_metadata(format!("/proc/{}", pid)) {
            Ok(_) => PidObservation::Present {
                start_time: read_start_time(pid),
                cwd: read_cwd(pid),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => PidObservation::Absent,
            Err(_) => PidObservation::Unknown,
        }
    }
}

#[cfg(target_os = "linux")]
impl ProcessProbe for ProcfsProbe {
    fn observe(&self, pid: u32) -> PidObservation {
        if let Some(hit) = self.observed.borrow().get(&pid) {
            return hit.clone();
        }
        let observation = Self::observe_uncached(pid);
        self.observed.borrow_mut().insert(pid, observation.clone());
        observation
    }

    /// Read once, on first use. Counts every `codex`, not only TUIs: the GSD Codex executor runs
    /// `codex exec`, and the sandbox helper only runs under a live codex. An unreadable process
    /// list is `None`, never empty.
    fn codex_cwds(&self) -> Option<&[PathBuf]> {
        self.codex
            .get_or_init(|| {
                pids_of([CODEX_PROGRAM]).map(|[pids]| {
                    pids.into_iter()
                        .take(CODEX_PROCESS_SCAN_LIMIT)
                        .filter_map(read_cwd)
                        .filter(|cwd| cwd.is_absolute())
                        .collect()
                })
            })
            .as_deref()
    }
}

/// The one cfg-selected swap point for the process backend.
#[cfg(target_os = "linux")]
pub fn process_probe() -> Box<dyn ProcessProbe> {
    Box::new(ProcfsProbe::new())
}

/// Off Linux every answer is "unknown", so the running-agents view goes by mtime only.
#[cfg(not(target_os = "linux"))]
pub fn process_probe() -> Box<dyn ProcessProbe> {
    Box::new(NoProcessProbe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_sessions_returns_vec() {
        let sessions = detect_sessions();
        // We can't assert specific content in CI, but it should not panic
        let _ = sessions;
    }

    #[test]
    fn test_read_session_id_nonexistent_pid() {
        assert!(read_session_id(999_999_999).is_none());
    }

    #[test]
    fn test_read_start_time_nonexistent_pid() {
        assert!(read_start_time(999_999_999).is_none());
    }

    /// A stat line whose fields 3..=52 are their own field numbers, except
    /// field 22 (`starttime`), which is `start`.
    fn stat_line(comm: &str, start: u64) -> String {
        let rest: Vec<String> = (3..=52)
            .map(|field| {
                if field == 22 {
                    start.to_string()
                } else {
                    field.to_string()
                }
            })
            .collect();
        format!("1234 ({comm}) {}\n", rest.join(" "))
    }

    #[test]
    fn stat_starttime_is_field_22() {
        assert_eq!(
            parse_stat_starttime(&stat_line("claude", 32844)),
            Some(32844)
        );
        assert_eq!(
            parse_stat_starttime(&stat_line("a b c", 77)),
            Some(77),
            "spaces in comm"
        );
    }

    #[test]
    fn stat_starttime_uses_the_last_close_paren() {
        assert_eq!(
            parse_stat_starttime(&stat_line("x) S 9 9 9", 32844)),
            Some(32844),
            "a comm containing `) S 9 9 9` still yields the true field 22"
        );
    }

    #[test]
    fn malformed_stat_lines_have_no_starttime() {
        assert_eq!(parse_stat_starttime(""), None);
        assert_eq!(
            parse_stat_starttime("1234 (claude) S 1 2 3"),
            None,
            "truncated"
        );
        assert_eq!(parse_stat_starttime("1234 claude S 1 2 3"), None, "no comm");
        let bad = stat_line("claude", 999_999).replacen(" 999999 ", " x999999 ", 1);
        assert_eq!(parse_stat_starttime(&bad), None, "non-numeric field 22");
    }

    #[cfg(target_os = "linux")]
    mod procfs_probe {
        use super::*;
        use crate::agents::processes::{owner_verdict, ProcessEvidence};

        fn own_start() -> u64 {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", std::process::id()))
                .expect("this process's stat is readable");
            parse_stat_starttime(&stat).expect("this process has a starttime")
        }

        #[test]
        fn this_process_is_present_with_its_start_and_cwd() {
            let probe = process_probe();
            let expected = PidObservation::Present {
                start_time: Some(own_start()),
                cwd: Some(std::env::current_dir().expect("a cwd")),
            };
            assert_eq!(probe.observe(std::process::id()), expected);
            assert_eq!(
                probe.observe(std::process::id()),
                expected,
                "a second observe of the same pid is the memoised value"
            );
        }

        #[test]
        fn a_pid_that_cannot_exist_is_absent() {
            let probe = process_probe();
            assert_eq!(probe.observe(u32::MAX), PidObservation::Absent);
            assert_eq!(probe.observe(u32::MAX), PidObservation::Absent);
        }

        #[test]
        fn codex_cwds_is_none_or_absolute_paths() {
            let probe = process_probe();
            if let Some(cwds) = probe.codex_cwds() {
                assert!(cwds.iter().all(|cwd| cwd.is_absolute()), "{cwds:?}");
            }
            assert_eq!(
                probe.codex_cwds(),
                probe.codex_cwds(),
                "one listing per probe instance"
            );
        }

        #[test]
        fn one_pass_finds_the_pids_of_all_names() {
            let dir = tempfile::tempdir().unwrap();
            let names = ["claude", "codex"];
            assert_eq!(pids_named(&dir.path().join("missing"), names), None);
            assert_eq!(pids_named(dir.path(), names), None, "no pid at all");

            std::fs::create_dir(dir.path().join("5")).unwrap();
            assert_eq!(pids_named(dir.path(), names), Some([vec![], vec![]]));

            for (entry, comm) in [
                ("30", "claude\n"),
                ("12", "claude\n"),
                ("7", "codex\n"),
                ("8", "claude-helper\n"),
                ("9", "xclaude\n"),
                ("self", "claude\n"),
            ] {
                std::fs::create_dir(dir.path().join(entry)).unwrap();
                std::fs::write(dir.path().join(entry).join("comm"), comm).unwrap();
            }
            assert_eq!(pids_named(dir.path(), names), Some([vec![12, 30], vec![7]]));
        }

        #[test]
        fn the_real_listing_holds_this_process() {
            let comm = std::fs::read_to_string("/proc/self/comm").unwrap();
            let [pids] = pids_named(Path::new("/proc"), [comm.trim_end()]).expect("a listing");
            assert!(pids.contains(&std::process::id()), "{pids:?}");
        }

        #[test]
        fn the_owner_verdict_on_this_process_is_start_exact() {
            let probe = process_probe();
            let own = probe.observe(std::process::id());
            let start = own_start();
            assert_eq!(
                owner_verdict(&own, Some(start), &[]),
                ProcessEvidence::OwnerAlive
            );
            assert_eq!(
                owner_verdict(&own, Some(start + 1), &[]),
                ProcessEvidence::OwnerGone
            );
        }
    }

    #[test]
    fn the_no_process_probe_knows_nothing() {
        let probe = NoProcessProbe;
        assert_eq!(probe.observe(std::process::id()), PidObservation::Unknown);
        assert_eq!(probe.observe(u32::MAX), PidObservation::Unknown);
        assert_eq!(probe.codex_cwds(), None);
    }

    /// UUIDv7 thread ids; `CODEX_THREAD_LOW` sorts before `_HIGH`.
    const CODEX_THREAD_LOW: &str = "0199a3f2-7c4e-7a10-8b2c-1d2e3f405162";
    const CODEX_THREAD_HIGH: &str = "0199a3f2-9d00-7b11-9c3d-2e3f40516273";

    fn codex_interactive(elements: &[&str]) -> bool {
        codex_cmdline_is_interactive(&cmdline(elements))
    }

    fn lock(dir: &str, stem: &str) -> PathBuf {
        PathBuf::from(format!("{dir}/{stem}.lock"))
    }

    fn thread_id(targets: &[PathBuf]) -> Option<String> {
        codex_thread_id_from_fd_targets(targets).map(|id| id.as_raw_for_logic_only().to_string())
    }

    #[test]
    fn session_kind_labels_name_the_agent() {
        assert_eq!(SessionKind::Claude.label(), "Claude");
        assert_eq!(SessionKind::Codex.label(), "Codex");
    }

    #[test]
    fn an_interactive_codex_tui_is_recognised() {
        assert!(codex_interactive(&["codex"]));
        assert!(codex_interactive(&[
            "/usr/local/bin/codex",
            "fix the tests"
        ]));
        assert!(codex_interactive(&["codex", "resume", CODEX_THREAD_LOW]));
        assert!(
            codex_interactive(&["codex", "execute the plan"]),
            "only WHOLE elements match a subcommand; a prompt starting with `exec` is a prompt"
        );
        assert!(
            codex_interactive(&["codex", "--", "exec"]),
            "after `--` every element is a prompt"
        );
    }

    #[test]
    fn non_interactive_codex_processes_are_refused() {
        for argv in [
            &["codex", "exec", "--json", "hi"][..],
            &["codex", "e", "hi"],
            &["codex", "app-server"],
            &["codex", "exec-server"],
            &["codex", "mcp"],
            &["codex", "mcp-server"],
            &["codex", "-m", "gpt-5", "exec", "x"],
            &["codex", "review"],
            &["codex", "review", "--", "all of it"],
            &["codex", "sandbox", "linux", "ls"],
            &["codex", "remote-control"],
            &["codex", "login"],
            &["codex", "logout"],
            &["codex", "update"],
            &["codex", "doctor"],
            &["codex", "debug"],
            &["codex", "plugin"],
            &["codex", "completion", "bash"],
            &["codex", "features"],
            &["codex", "queue"],
            &["codex", "archive"],
            &["codex", "unarchive"],
            &["codex", "delete"],
            &["codex", "migrate-rollouts"],
            &["codex", "migrate-nfs-db"],
            &["codex-linux-sandbox", "--", "sh"],
            &["/opt/x/codex-linux-sandbox"],
            &["claude"],
        ] {
            assert!(!codex_interactive(argv), "{argv:?} must not be a session");
        }
        // The value of an option, the name of a session, a prompt.
        for argv in [
            &["codex", "-p", "review"][..],
            &["codex", "resume", "review"],
            &["codex", "--", "review"],
        ] {
            assert!(codex_interactive(argv), "{argv:?} is a session");
        }
        assert!(
            !codex_cmdline_is_interactive(b""),
            "an empty cmdline is not a session"
        );
        assert!(
            !codex_cmdline_is_interactive(b"\xff\xfe\0hi\0"),
            "a non-UTF-8 argv[0] is not `codex`"
        );
        assert!(
            !codex_cmdline_is_interactive(b"/\0"),
            "a bare `/` argv[0] is not `codex`"
        );
    }

    #[test]
    fn the_codex_thread_id_is_the_lowest_open_thread_lock() {
        let dir = "/home/u/.codex/thread-writer-locks";
        let low = lock(dir, CODEX_THREAD_LOW);
        let high = lock(dir, CODEX_THREAD_HIGH);
        assert_eq!(
            thread_id(&[high.clone(), low.clone()]).as_deref(),
            Some(CODEX_THREAD_LOW)
        );
        assert_eq!(thread_id(&[low, high]).as_deref(), Some(CODEX_THREAD_LOW));
        assert_eq!(thread_id(&[]), None);
        assert_eq!(
            thread_id(&[lock(
                "/custom/codex-home/thread-writer-locks",
                CODEX_THREAD_HIGH
            )])
            .as_deref(),
            Some(CODEX_THREAD_HIGH),
            "a $CODEX_HOME outside ~/.codex is matched by directory name"
        );
    }

    #[test]
    fn nothing_but_an_open_canonical_thread_lock_yields_a_codex_id() {
        let dir = "/home/u/.codex/thread-writer-locks";
        let ignored = [
            PathBuf::from(format!(
                "/home/u/.codex/sessions/rollout-{CODEX_THREAD_LOW}.jsonl"
            )),
            PathBuf::from("/dev/pts/3"),
            PathBuf::from("/home/u/.codex/state_5.sqlite"),
            PathBuf::from("socket:[1]"),
            lock("/home/u/.codex/other-locks", CODEX_THREAD_LOW),
            lock(dir, "notauuid"),
            lock(dir, &CODEX_THREAD_LOW[..35]),
            lock(dir, &CODEX_THREAD_LOW.to_uppercase()),
            lock(dir, ".."),
            PathBuf::from(format!("{dir}/{CODEX_THREAD_LOW}.lock (deleted)")),
        ];
        for target in &ignored {
            assert_eq!(thread_id(std::slice::from_ref(target)), None, "{target:?}");
        }
        assert_eq!(
            thread_id(&[&ignored[..], &[lock(dir, CODEX_THREAD_HIGH)]].concat()).as_deref(),
            Some(CODEX_THREAD_HIGH),
            "ignored targets do not hide a real lock"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_lock_name_is_ignored_without_panic() {
        use std::os::unix::ffi::OsStrExt;
        let mut bytes = b"/home/u/.codex/thread-writer-locks/".to_vec();
        bytes.extend_from_slice(b"\xff\xfe.lock");
        let target = PathBuf::from(std::ffi::OsStr::from_bytes(&bytes));
        assert_eq!(thread_id(&[target]), None);
    }

    #[test]
    fn codex_io_glue_is_silent_for_a_missing_process() {
        assert!(build_codex_session(999_999_999).is_none());
        assert!(read_fd_targets(999_999_999).is_empty());
    }

    /// NUL-join argv elements into the `/proc/<pid>/cmdline` encoding, with the
    /// trailing NUL the kernel emits.
    fn cmdline(elements: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for element in elements {
            bytes.extend_from_slice(element.as_bytes());
            bytes.push(0);
        }
        bytes
    }

    fn parsed(elements: &[&str]) -> Option<String> {
        session_id_in_cmdline(&cmdline(elements)).map(|id| id.as_raw_for_logic_only().to_string())
    }

    /// The census matches the parser both ways: every template parses, and every `*OPTION*` byte
    /// constant in this file's source is listed.
    #[test]
    fn every_recognised_spelling_is_read_by_the_parser_and_every_option_constant_is_censused() {
        let mut seen = std::collections::BTreeSet::new();
        for template in RECOGNISED_SESSION_ID_SPELLINGS {
            assert!(
                template.ends_with("<id>"),
                "census template {template:?} does not end with `<id>`"
            );
            assert!(
                seen.insert(template),
                "census template {template:?} is listed twice: a duplicate entry \
                 inflates the count the register is pinned to"
            );
        }

        for template in RECOGNISED_SESSION_ID_SPELLINGS {
            let mut elements = vec!["claude".to_string()];
            elements.extend(recognised_spelling_argv(template, "abc"));
            let refs: Vec<&str> = elements.iter().map(String::as_str).collect();
            assert_eq!(
                parsed(&refs),
                Some("abc".to_string()),
                "census template {template:?} (argv {elements:?}) is not read \
                 back by session_id_in_cmdline: a stale census entry, or a \
                 spelling the parser stopped reading"
            );
        }

        let source = include_str!("session_detector.rs");
        let production = source
            .split_once("\nmod tests {\n")
            .map(|(head, _)| head)
            .expect("the source has a test module to cut at");
        let mut constants: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        for line in production.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let Some(rest) = line.strip_prefix("const ") else {
                continue;
            };
            let Some((ident, tail)) = rest.split_once(": &[u8] = b\"") else {
                continue;
            };
            let Some(value) = tail.strip_suffix("\";") else {
                continue;
            };
            if ident.contains("OPTION") && value.starts_with('-') {
                constants.insert(ident.to_string(), value.to_string());
            }
        }
        assert!(
            constants.len() >= 5,
            "the source scan found only {constants:?}; the scan is looking at \
             the wrong shape and would certify an empty set"
        );
        let census_names: std::collections::BTreeSet<String> = RECOGNISED_SESSION_ID_SPELLINGS
            .iter()
            .map(|template| {
                template
                    .strip_suffix("<id>")
                    .expect("checked in (a)")
                    .trim_end()
                    .to_string()
            })
            .collect();
        let constant_values: std::collections::BTreeSet<String> =
            constants.values().cloned().collect();
        assert_eq!(
            constant_values, census_names,
            "the `*OPTION*` byte constants of the production region ({constants:?}) \
             and the census name parts disagree. A constant missing from the \
             census is a spelling taught to the parser that no wire-form row is \
             required to cover (CR-02); a census name with no constant is stale"
        );
    }

    /// Wire shapes only, not values; the security property is asserted at the sink, in `detail.rs`.
    #[test]
    fn session_id_in_cmdline_reads_both_wire_forms_and_no_other_shape() {
        assert_eq!(
            parsed(&["claude", "--resume=abc"]).as_deref(),
            Some("abc"),
            "the FUSED form is one argv element whose value is everything after \
             the fusion character. This is the shape this build's own producer \
             emits, so failing here means the TUI cannot read its own sessions."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "abc"]).as_deref(),
            Some("abc"),
            "the SPLIT form is the two-element window a hand-typed \
             `claude --resume <id>` puts on the wire. This build no longer \
             emits it, but every session not started by this TUI arrives in it."
        );
        assert_eq!(
            parsed(&["claude", "--resume=a=b"]).as_deref(),
            Some("a=b"),
            "a fused value containing the fusion character must arrive WHOLE: \
             the prefix is stripped once, not split on the LAST `=`, which \
             would truncate the id `a=b` to `b` and resume nothing."
        );

        assert_eq!(
            parsed(&["claude", "--resume="]).as_deref(),
            None,
            "a fused element with an EMPTY suffix carries no id. This is the \
             pre-existing non-empty-after-trim() condition, unchanged."
        );
        assert_eq!(
            parsed(&["claude", "--resume=", "--resume=later"]).as_deref(),
            Some("later"),
            "an empty value must not STOP the scan — a later well-formed \
             element is still found. Returning None here would be a new \
             behaviour the pre-fix parser did not have."
        );
        assert_eq!(
            parsed(&["claude", "--resume=   "]).as_deref(),
            None,
            "a whitespace-only fused suffix carries no id, by the same trim() \
             as the empty one"
        );
        assert_eq!(
            parsed(&["claude", "--resume=  ", "--resume=later"]).as_deref(),
            Some("later"),
            "a whitespace-only value must not stop the scan either"
        );

        assert_eq!(
            parsed(&["claude", "--resume"]).as_deref(),
            None,
            "a trailing bare option name has no value element after it, so it \
             carries no id"
        );
        // No trailing NUL, so the last element has no successor at all.
        assert_eq!(
            session_id_in_cmdline(b"claude\0--resume")
                .map(|id| id.as_raw_for_logic_only().to_string()),
            None,
            "a bare option name as the FINAL element, with nothing after it at \
             all, must yield no id and must NOT panic: an index that walks off \
             the end of the argument list would take the whole TUI down on a \
             cmdline any local process can plant."
        );

        // Everything behind `--` is a prompt.
        for argv in [
            &["claude", "--", "-r is ignored by my script"][..],
            &["claude", "--", "--resume", "abc"],
            &["claude", "--", "--resume=abc"],
            &["claude", "--", "--session-id", "abc"],
            &["claude", "--resume", "--", "abc"],
        ] {
            assert_eq!(parsed(argv), None, "{argv:?}");
        }
        assert_eq!(
            parsed(&["claude", "--resume=abc", "--", "-r def"]).as_deref(),
            Some("abc"),
            "an id before `--` is one"
        );
        assert_eq!(
            parsed(&["claude", "--session-id", "--", "--resume=abc"]).as_deref(),
            Some("abc"),
            "a `--` that is the value of an option ends nothing"
        );

        assert_eq!(
            parsed(&["claude", "--print", "hello"]).as_deref(),
            None,
            "a cmdline with no resume option at all carries no id"
        );
        assert_eq!(
            parsed(&["claude", "--resumes", "abc"]).as_deref(),
            None,
            "`--resumes` merely BEGINS with the resume spelling; it is neither \
             the bare option name nor the fused prefix, so it carries no id. A \
             starts_with() on the bare name would wrongly claim `abc` here."
        );
        assert_eq!(
            parsed(&["claude", "--resume-session", "abc"]).as_deref(),
            None,
            "`--resume-session` is a different option that shares a prefix; its \
             value is not this option's value"
        );

        assert_eq!(
            parsed(&["claude", "--resume", "first", "--resume=second"]).as_deref(),
            Some("first"),
            "split-then-fused: the leftmost id-bearing element wins, by argv \
             index. Which form it is must not affect precedence."
        );
        assert_eq!(
            parsed(&["claude", "--resume=first", "--resume", "second"]).as_deref(),
            Some("first"),
            "fused-then-split: same rule, opposite order. Precedence is \
             deterministic by position, not by wire form."
        );

        // The value is returned untrimmed.
        assert_eq!(
            parsed(&["claude", "--resume= abc "]).as_deref(),
            Some(" abc "),
            "a fused value with leading and trailing whitespace must arrive \
             BYTE-IDENTICALLY. Returning `\"abc\"` here is not a cosmetic \
             difference: it is a different id, and it resumes a different \
             conversation or none at all. The trim is the emptiness TEST, never \
             the returned value."
        );
        assert_eq!(
            parsed(&["claude", "--resume", " abc "]).as_deref(),
            Some(" abc "),
            "the SPLIT form carries the value untrimmed for the same reason. \
             Both wire forms must agree: which form an id arrived in must not \
             change what the id IS."
        );

        assert_eq!(
            parsed(&["claude", "--resume=\t"]).as_deref(),
            None,
            "ONE whitespace byte is still empty after trim, so it carries no \
             id — refusal class R2, unchanged from before this round."
        );
        assert_eq!(
            parsed(&["claude", "--resume=x"]).as_deref(),
            Some("x"),
            "ONE non-whitespace byte is the smallest value that is NOT empty \
             after trim, and it must arrive whole. This is the far side of the \
             same threshold the arm above tests the near side of."
        );

        assert_eq!(
            parsed(&["--resume=abc"]).as_deref(),
            Some("abc"),
            "the scan starts at index 0, not at index 1: nothing about the \
             parse depends on a program name preceding the option. A loop that \
             began at 1 would miss a cmdline whose very first element carries \
             the id."
        );

        // A direct `&[u8]` call: the `&str` helpers cannot build ill-formed UTF-8.
        assert_eq!(
            session_id_in_cmdline(b"claude\0--resume=\xff\xfe\0")
                .map(|id| id.as_raw_for_logic_only().to_string()),
            None,
            "a fused suffix of the two bytes 0xFF 0xFE is not valid UTF-8 and \
             must carry NO id — refusal class R1, with the scan continuing. \
             Before this round the decode was lossy and this returned \
             `Some(\"\\u{{fffd}}\\u{{fffd}}\")`: a FABRICATION, a non-empty id \
             for \
             a value no process carries, which puts a row in the Sessions tab \
             offering to resume a conversation that does not exist. Refusal \
             costs no capability here — both of this build's producers take \
             `String` and can never emit a non-UTF-8 id."
        );
        assert_eq!(
            session_id_in_cmdline(b"claude\0--resume=\xff\xfe\0--resume=later\0")
                .map(|id| id.as_raw_for_logic_only().to_string())
                .as_deref(),
            Some("later"),
            "an ill-formed candidate must not STOP the scan either — refusing \
             it and returning early would delete every later well-formed \
             element, which is a second under-detection bought with the fix \
             for the first."
        );

        assert_eq!(
            parsed(&["claude", "-r", "abc"]).as_deref(),
            Some("abc"),
            "the BARE SHORT form `-r <id>` is the same option as `--resume \
             <id>`, documented as one option at `claude` 2.1.250. A user who \
             types the short spelling gets a session this build cannot see, \
             and the Sessions-tab row for it answers `No session ID to resume` \
             with nothing anywhere reporting why."
        );
        assert_eq!(
            parsed(&["claude", "-rabc"]).as_deref(),
            Some("abc"),
            "the ATTACHED SHORT form `-r<id>` binds the value inside the same \
             argv element. Unambiguous at 2.1.250 because the CLI's complete \
             short-option inventory is eight options and `-r` is the only \
             `r`-initial one, so an element beginning `-r` and longer than two \
             bytes can be nothing else."
        );
        assert_eq!(
            parsed(&["claude", "-r=abc"]).as_deref(),
            Some("=abc"),
            "the attached form must NOT strip a leading `=`. Measured at 2.1.250 \
             the receiving parser binds `=abc` here, so reporting `abc` would be \
             this build inventing a prettier id than the one `claude` actually \
             received — and offering the operator a resume of a conversation \
             under an id no process is running."
        );
        assert_eq!(
            parsed(&["claude", "-r"]).as_deref(),
            None,
            "a bare short name whose only successor is the encoding's trailing \
             empty element carries no id, by the same non-empty-after-trim \
             condition as the long form"
        );
        assert_eq!(
            session_id_in_cmdline(b"claude\0-r").map(|id| id.as_raw_for_logic_only().to_string()),
            None,
            "the short name as the FINAL element with nothing after it at all \
             must yield no id and must NOT panic — the same out-of-bounds arm \
             the long form is pinned on, on a cmdline any local process can \
             plant."
        );
        assert_eq!(
            parsed(&["claude", "--resumes", "abc"]).as_deref(),
            None,
            "`--resumes` is STILL not this option after the short spelling was \
             added: it begins with `--`, never with the two bytes of the short \
             name, so the attached-short branch cannot claim it. This arm is \
             here because a `starts_with` on a two-byte name is exactly the \
             shape that over-matches."
        );

        assert_eq!(
            parsed(&["claude", "--session-id", "u"]).as_deref(),
            Some("u"),
            "`--session-id <uuid>` is a documented `claude` option; an externally \
             launched session carrying it must still read back its id."
        );
        assert_eq!(
            parsed(&["claude", "--session-id=u"]).as_deref(),
            Some("u"),
            "the fused spelling of the same option. No producer in this build \
             emits it; a launcher that is not this build may, and dropping it \
             would delete those sessions from the Sessions tab silently."
        );

        assert_eq!(
            parsed(&["claude", "--session-id", "u", "--resume", "old"]).as_deref(),
            Some("old"),
            "RANK, not index: `--resume` wins even though `--session-id` is \
             further LEFT. Measured basis — `claude` 2.1.250 documents its \
             forking option as creating a new session id INSTEAD OF reusing the \
             original, so absent that flag a resume reuses the resumed id and \
             the live conversation's identity is `old`. Reporting `u` would \
             offer a resume of a conversation that does not exist. This is the \
             resume argv shape an external launcher emits."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "old", "--session-id", "u"]).as_deref(),
            Some("old"),
            "the same rank rule with the two options in the opposite order, \
             where rank and index happen to agree. Both arms are asserted \
             because an implementation that simply returned the first match \
             would pass this one and fail the one above."
        );
        assert_eq!(
            parsed(&["claude", "-r", "a", "--resume", "b"]).as_deref(),
            Some("a"),
            "WITHIN the resume rank the leftmost element still wins by index, \
             across spellings: which spelling an id arrived in must not change \
             precedence, exactly as the fused/split pair above already requires."
        );
        assert_eq!(
            parsed(&["claude", "--session-id", "u", "--session-id", "v"]).as_deref(),
            Some("u"),
            "and within the assigned rank too. The rank rule adds a tie-break \
             BETWEEN options; it must not disturb the leftmost-wins rule inside \
             one."
        );
    }

    /// [`SessionIdRank`] holds only while this build never requests a fork.
    #[test]
    fn no_source_line_under_src_requests_a_forked_session() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(&base.join("src"), &base, &mut files);
        assert!(
            !files.is_empty(),
            "the walk found no Rust source under src/ at all, so a clean report \
             here would be a walk that never looked"
        );
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let needle = format!("{FORK_OPTION_HEAD}{FORK_OPTION_TAIL}");
        assert_eq!(
            needle.len(),
            12,
            "the assembled fork-option needle is {needle:?}; the two halves have \
             drifted and this guard is looking for the wrong thing"
        );

        let mut sites = Vec::new();
        for (path, lines) in &files {
            for (number, line) in lines {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                if line.contains(&needle) {
                    sites.push(format!("{path}:{number}"));
                }
            }
        }

        assert!(
            sites.is_empty(),
            "these lines request a FORKED session: {sites:?}. The rank rule in \
             `session_id_in_cmdline` — `--resume` outranks `--session-id` — is \
             derived from the measured fact that a resume REUSES the resumed id \
             unless a fork is asked for. Asking for one makes the fresh \
             `--session-id` the live identity, so this parser would then report \
             the resumed id for a conversation running under a different one: \
             MIS-detection, and silent. Re-decide the rank rule in the same \
             change that adds the flag; do not delete this guard."
        );
    }

    /// One letter short, so no line of this module spells the option whole.
    const FORK_OPTION_HEAD: &str = "fork-sessio";
    const FORK_OPTION_TAIL: &str = "n";

    /// `--session-id` requires a value, so it binds even an option-shaped one; `--resume`/`-r`'s is
    /// optional, so there such an element is an option of its own.
    /// Measured at `claude` 2.1.312, re-probe on upgrade. Unprobed: whether `-r` binds `-` (taken
    /// as a value) or `-5` (taken as an option).
    #[test]
    fn an_option_shaped_successor_is_bound_by_session_id_and_refused_by_resume() {
        assert_eq!(
            parsed(&["claude", "--resume", "-h"]),
            None,
            "`-h` after a bare `--resume` is an OPTION to `claude` (measured: \
             `claude --resume -h` prints usage). Binding it as the resume value \
             is MIS-detection: a row offering to resume a conversation that does \
             not exist."
        );
        assert_eq!(
            parsed(&["claude", "-r", "--version"]),
            None,
            "`--version` after a bare `-r` is an option (measured), not the value."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "--version"]),
            None,
            "`--version` after a bare `--resume` is an option (measured), not the value."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "--resume"]),
            None,
            "the successor is the option's OWN name, so it is an option and is \
             then re-examined; ITS successor is the trailing empty element, which \
             R2 refuses. Reading `--resume` back as an id is MIS-detection."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "--dangerously-skip-permissions"]),
            None,
            "a bare `--resume` followed by an unrelated flag resumes nothing. \
             Reporting the flag as an id is MIS-detection."
        );

        assert_eq!(
            parsed(&["claude", "--resume", "--resume=abc"]).as_deref(),
            Some("abc"),
            "the refused successor is re-examined as an element in its own \
             right, and as the fused form it carries `abc`. Stepping over it \
             would be the SHADOWING case: under-detection, and silent."
        );
        assert_eq!(
            parsed(&["claude", "-r", "-p", "--session-id", "u"]).as_deref(),
            Some("u"),
            "`-p` is refused as the value of `-r` and is NOT stepped over, so \
             the assigned id behind it is still found. Binding `-p` would hide \
             it."
        );

        assert_eq!(
            parsed(&["claude", "--resume", "-"]).as_deref(),
            Some("-"),
            "the single byte `-` is a VALUE, not an option (disclosed residual)."
        );
        assert_eq!(
            parsed(&["claude", "--resume", "abc"]).as_deref(),
            Some("abc")
        );
        assert_eq!(parsed(&["claude", "-r", "abc"]).as_deref(), Some("abc"));
        assert_eq!(
            parsed(&["claude", "--session-id", "--version"]).as_deref(),
            Some("--version"),
            "`--session-id <uuid>` has a REQUIRED value, so it binds whatever \
             follows (measured: `claude --session-id --version` fails the UUID \
             check). The reported id is the id `claude` received."
        );
        assert_eq!(
            parsed(&["claude", "--session-id", "-h"]).as_deref(),
            Some("-h"),
            "the required-value successor binds an option-shaped element too."
        );
    }

    // `claude` argv census: producer files are derived from `src/`, not remembered. It sees only
    // quoted option literals, so a name assembled or read from config goes silently undetected.

    /// Unreadable entries are skipped; paths are relative to `CARGO_MANIFEST_DIR`.
    fn collect_rs(
        dir: &std::path::Path,
        base: &std::path::Path,
        out: &mut Vec<(String, Vec<(usize, String)>)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                collect_rs(&path, base, out);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let relative = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let lines = text
                .lines()
                .enumerate()
                .map(|(index, line)| (index + 1, line.to_string()))
                .collect();
            out.push((relative, lines));
        }
    }

    /// Each token lacks its last character so this census does not match itself (other splits leave
    /// whole tokens in the array).
    const OPTION_NEEDLE_HEADS: [&str; 3] = ["--resum", "-", "--session-i"];

    const OPTION_NEEDLE_TAILS: [&str; 3] = ["e", "r", "d"];

    /// The short option has no fused token: its attached form is matched by prefix.
    const OPTION_NEEDLE_FUSION: &str = "=";

    /// Needles carry both quotes, so a fixture value like `"--resume=abc"` does not count.
    fn assembled_option_needles() -> Vec<String> {
        let mut needles = Vec::new();
        for (head, tail) in OPTION_NEEDLE_HEADS.iter().zip(OPTION_NEEDLE_TAILS.iter()) {
            let bare = format!("{head}{tail}");
            let mut tokens = vec![bare.clone()];
            if bare.starts_with("--") {
                tokens.push(format!("{bare}{OPTION_NEEDLE_FUSION}"));
            }
            for token in tokens {
                needles.push(format!("\"{token}\""));
                needles.push(format!("b\"{token}\""));
            }
        }
        needles
    }

    /// Comment lines are ignored, so editing prose does not move the per-file counts.
    fn is_option_literal_site(line: &str, needles: &[String]) -> bool {
        if line.trim_start().starts_with("//") {
            return false;
        }
        needles.iter().any(|needle| line.contains(needle.as_str()))
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum SiteDisposition {
        /// Builds a `claude` argv; must be named in [`CLAUDE_ARGV_ROUND_TRIPS`].
        Producer,
        Consumer,
        /// Same spelling but not a `claude` option, such as `git diff-tree -r`.
        #[allow(dead_code)]
        NotClaude,
        /// Out of scope for the invariant; the reason must name a direction. Kept unused so a real
        /// exclusion is not misfiled.
        #[allow(dead_code)]
        Excluded,
    }

    /// Files with option literals: measured non-comment count, disposition, reason.
    const CLAUDE_ARGV_SITES: [(&str, usize, SiteDisposition, &str); 2] = [
        (
            "src/session_detector.rs",
            35,
            SiteDisposition::Consumer,
            "this file is the CONSUMER: the option constants themselves plus \
             the parser arms that pin which shapes carry an id. It builds no \
             argv for anything to execute.",
        ),
        (
            "src/ui/screens/detail.rs",
            7,
            SiteDisposition::Producer,
            "resume_terminal_argv fuses the id to its option name and emits \
             `--resume=<id>` into a terminal emulator's argv. Also carries the \
             round-trip harness, including its `--session-id` wire-form rows \
             (one test-local option-name constant, 261028-n0w), and the \
             generator's option-shaped prefixes.",
        ),
    ];

    /// The test that drives each `Producer`'s argv through the parser.
    const CLAUDE_ARGV_ROUND_TRIPS: [(&str, &str); 1] = [(
        "src/ui/screens/detail.rs",
        "a_session_id_survives_the_round_trip_in_both_wire_forms",
    )];

    /// Each file under `src/` with an option literal must be in [`CLAUDE_ARGV_SITES`] with its
    /// count, and each `Producer` needs a round-trip test. The table itself is checked against
    /// becoming a rubber stamp.
    #[test]
    fn every_claude_argv_option_site_under_src_is_adjudicated() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(&base.join("src"), &base, &mut files);
        assert!(
            !files.is_empty(),
            "the census walked src/ and found no Rust source at all, so a clean \
             report here would be a walk that never looked"
        );
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let needles = assembled_option_needles();
        assert_eq!(
            needles.len(),
            10,
            "the needle assembly produced {needles:?}. Five tokens in two quoted \
             forms is ten; a different number means the heads and tails have \
             drifted apart and this census is looking for the wrong thing."
        );

        let mut measured: Vec<(String, Vec<usize>)> = Vec::new();
        for (path, lines) in &files {
            let hits: Vec<usize> = lines
                .iter()
                .filter(|(_, line)| is_option_literal_site(line, &needles))
                .map(|(number, _)| *number)
                .collect();
            if !hits.is_empty() {
                measured.push((path.clone(), hits));
            }
        }

        let unadjudicated: Vec<&str> = measured
            .iter()
            .map(|(path, _)| path.as_str())
            .filter(|path| !CLAUDE_ARGV_SITES.iter().any(|(known, ..)| known == path))
            .collect();
        assert!(
            unadjudicated.is_empty(),
            "these files spell a `claude` argv option token and appear in no row \
             of CLAUDE_ARGV_SITES: {unadjudicated:?}. A new file here is a new \
             `claude` argv site nobody has decided about — adjudicate it as \
             Producer, Consumer, NotClaude or Excluded WITH a reason, and if it \
             is a Producer, give it a round trip. Do not delete this assertion."
        );

        for (path, expected, _, _) in CLAUDE_ARGV_SITES {
            let hits = measured
                .iter()
                .find(|(measured_path, _)| measured_path == path)
                .map(|(_, hits)| hits.clone())
                .unwrap_or_default();
            assert_eq!(
                hits.len(),
                expected,
                "{path} carries {} non-comment option-literal site(s), and \
                 CLAUDE_ARGV_SITES says {expected}: a delta of {}. Sites found \
                 at lines {hits:?}. Re-MEASURE the count and update the row in \
                 the same commit that moved it — a count that is quietly \
                 widened to whatever the tree says is a tripwire, not a census.",
                hits.len(),
                hits.len() as i64 - expected as i64
            );
        }

        assert!(
            CLAUDE_ARGV_SITES
                .iter()
                .any(|(.., disposition, _)| *disposition == SiteDisposition::Producer),
            "no row of CLAUDE_ARGV_SITES is a Producer. A census whose every row \
             is an exclusion reports nothing while looking like a control."
        );
        let known_producer = "src/ui/screens/detail.rs";
        let row = CLAUDE_ARGV_SITES
            .iter()
            .find(|(path, ..)| *path == known_producer);
        assert_eq!(
            row.map(|(.., disposition, _)| *disposition),
            Some(SiteDisposition::Producer),
            "{known_producer} builds a `claude` argv and its row says \
             {:?}. Every producer of this build must be adjudicated \
             Producer: excluding one is exactly how the invariant came to \
             be wider than its evidence.",
            row.map(|(.., disposition, _)| *disposition)
        );
        for (path, _, disposition, reason) in CLAUDE_ARGV_SITES {
            if disposition != SiteDisposition::Producer {
                assert!(
                    !reason.trim().is_empty(),
                    "{path} is adjudicated {disposition:?} with an EMPTY reason. \
                     An unreasoned exclusion is an omission wearing a decision's \
                     clothes."
                );
            }
            if disposition == SiteDisposition::Excluded {
                assert!(
                    reason.contains("detection"),
                    "{path} is Excluded and its reason names no DIRECTION. An \
                     exclusion is a decision to not see something, and the only \
                     honest form of it says which way the blindness runs — \
                     under-detection (silent) or mis-detection. This phase's \
                     whole record is written in those two words; a reason \
                     carrying neither is a reason that has not been thought \
                     through."
                );
            }
        }

        for (path, _, disposition, _) in CLAUDE_ARGV_SITES {
            if disposition != SiteDisposition::Producer {
                continue;
            }
            assert!(
                CLAUDE_ARGV_ROUND_TRIPS
                    .iter()
                    .any(|(producer, _)| *producer == path),
                "{path} is adjudicated a `claude` argv Producer and NO round-trip \
                 test names it in CLAUDE_ARGV_ROUND_TRIPS. The invariant `what \
                 this build emits, this build can read back` is stated over THIS \
                 BUILD's producers, so a producer with no round trip makes the \
                 claim wider than its evidence — which is the defect this census \
                 exists to report. Measured: `claude -p --session-id <uuid>` \
                 reads back None, so every driver-launched session is invisible \
                 to the detector that finds it again."
            );
        }

        for (producer, test_name) in CLAUDE_ARGV_ROUND_TRIPS {
            let definition = format!("fn {test_name}(");
            assert!(
                files
                    .iter()
                    .any(|(_, lines)| lines.iter().any(|(_, line)| line.contains(&definition))),
                "CLAUDE_ARGV_ROUND_TRIPS names `{test_name}` as {producer}'s \
                 round trip and no file under src/ defines it. A table naming a \
                 test that does not exist certifies nothing at all."
            );
        }
    }
}
