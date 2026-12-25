#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_os = "linux"))]
use std::process::Command;

use crate::text::Untrusted;

/// Which agent CLI a [`ClaudeSession`] is.
///
/// **A [`SessionKind::Codex`] session is never resumable from this build**: the
/// only resume producer (`crate::ui::screens::detail`) spells a `claude` argv,
/// so a Codex thread id must never reach it. The Sessions tab's resume gate
/// matches on this enum exhaustively, so a new kind is a compile error there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    Claude,
    Codex,
}

impl SessionKind {
    /// The agent's display name, as shown in the Sessions tab.
    pub fn label(self) -> &'static str {
        match self {
            SessionKind::Claude => "Claude",
            SessionKind::Codex => "Codex",
        }
    }
}

/// One live interactive agent process — `claude` or `codex` — as seen through
/// `/proc`. `kind` says which. The struct keeps its historical name.
///
/// For a Claude session the id is read out of argv ([`read_session_id`]); for
/// a Codex session it is the name of an OPEN thread-lock file
/// ([`codex_thread_id_from_fd_targets`]), never argv.
///
/// **`session_id` is [`Untrusted`]** (D-21-19). It is scraped verbatim out of
/// another process's `--resume` argument in [`read_session_id`], so nothing
/// about it was authored by this build and nothing constrains it to ASCII —
/// which is exactly why the Sessions tab's `sid[..8]` byte slice could panic
/// the whole TUI (T-21-25-05).
///
/// `tty` is deliberately NOT retyped: it is compared against tmux's
/// `#{pane_tty}` and is a `/dev/` path component the kernel produced, not
/// something read out of a repository.
#[derive(Debug, Clone)]
pub struct ClaudeSession {
    pub pid: u32,
    /// Which agent this process is. Only [`SessionKind::Claude`] is resumable.
    pub kind: SessionKind,
    pub session_id: Option<Untrusted>,
    pub working_dir: PathBuf,
    pub start_time: Option<u64>,
    /// Controlling TTY in tmux-friendly form (e.g. "pts/3"). The leading
    /// "/dev/" is stripped, and `crate::multiplexer::tmux` strips the same
    /// prefix from tmux's `#{pane_tty}` (which prints "/dev/pts/3") and
    /// requires exact equality, because a substring test would let "pts/1"
    /// select the pane on "/dev/pts/12".
    pub tty: Option<String>,
}

/// Detect active interactive agent sessions — Claude Code and OpenAI Codex CLI —
/// by inspecting the Linux /proc filesystem.
///
/// Finds the PIDs of both programs in one pass over the process list
/// ([`pids_of`]), then reads /proc entries for each. Claude sessions come first,
/// then Codex sessions. Codex processes that are not interactive TUIs (see
/// [`build_codex_session`]) are dropped. Silently skips any PID where reads fail
/// (stale/exited processes), and an unreadable process list yields no sessions.
/// Blocking — called on a background thread.
///
/// The running-agents view reads the process table through a separate,
/// narrower seam: [`process_probe`] is the ONE cfg-selected swap point for its
/// backend (quick 260926-06g). On Linux it is the procfs `ProcfsProbe`; on
/// every other target it is [`NoProcessProbe`], which answers "unknown" to
/// everything. A future cross-platform backend (e.g. the `sysinfo` crate)
/// replaces only that constructor's body.
pub fn detect_sessions() -> Vec<ClaudeSession> {
    let [claude, codex] = pids_of([CLAUDE_PROGRAM, CODEX_PROGRAM]).unwrap_or_default();
    let claude = claude.into_iter().filter_map(build_session);
    let codex = codex.into_iter().filter_map(build_codex_session);
    claude.chain(codex).collect()
}

/// The process name of a Claude Code session.
const CLAUDE_PROGRAM: &str = "claude";

/// The process name of a Codex CLI session, and the exact
/// argv[0] basename [`codex_cmdline_is_interactive`] requires.
const CODEX_PROGRAM: &str = "codex";

/// Codex subcommands that never run the interactive TUI, refused at any position
/// before `--`. `e` is `exec`'s visible alias.
const NON_INTERACTIVE_CODEX_SUBCOMMANDS: [&str; 6] = [
    "exec",
    "e",
    "app-server",
    "exec-server",
    "mcp",
    "mcp-server",
];

/// More such subcommands. They are ordinary words, which can also name a profile or a
/// session (`codex -p review`), so they count only directly after `codex`.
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

/// The directory name Codex keeps its per-thread writer locks in (under
/// `$CODEX_HOME`, `~/.codex` by default). Matched by name, not by location.
const CODEX_THREAD_LOCK_DIR: &str = "thread-writer-locks";

/// At most this many `/proc/<pid>/fd` entries are readlinked per Codex
/// process, bounding the per-poll work a process named `codex` can cause.
const CODEX_FD_SCAN_LIMIT: usize = 4096;

/// At most this many `codex` pids have their cwd read per process probe
/// (quick 260926-06g), bounding the per-poll work a fleet of processes named
/// `codex` can cause.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const CODEX_PROCESS_SCAN_LIMIT: usize = 1024;

/// The PIDs of the processes named exactly like each of `names`, ascending, or `None`
/// when the processes could not be listed.
///
/// `GSDMM_PROC_DIR` names a folder to list instead of `/proc`, so a test does not see the
/// programs of its user. What is known about a PID still comes from `/proc`.
#[cfg(target_os = "linux")]
fn pids_of<const N: usize>(names: [&str; N]) -> Option<[Vec<u32>; N]> {
    let proc_dir = std::env::var_os("GSDMM_PROC_DIR").filter(|dir| !dir.is_empty());
    pids_named(
        Path::new(proc_dir.as_deref().unwrap_or("/proc".as_ref())),
        names,
    )
}

/// [`pids_of`] in a folder laid out like `/proc`, which is read once for all names. No PID
/// at all is `None` as well: a real listing always holds this process.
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

/// The PIDs of the processes named exactly like each of `names`. There is no `/proc`
/// here, so `pgrep` is asked; a name it cannot answer for has none.
#[cfg(not(target_os = "linux"))]
fn pids_of<const N: usize>(names: [&str; N]) -> Option<[Vec<u32>; N]> {
    Some(names.map(|name| pgrep_exact(name).unwrap_or_default()))
}

/// How long one `pgrep` may take before it is killed and read as "could not be
/// run". It answers in milliseconds; two seconds only ever trips on a wedged
/// process table, and then it keeps the session poll, which waits for this answer
/// on a blocking task, from hanging with it [inferred budget].
#[cfg(not(target_os = "linux"))]
const PGREP_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

/// PIDs of processes whose name is exactly `name`. `None` when `pgrep` could
/// not be run or did not answer within [`PGREP_BUDGET`]; an empty list when it
/// ran and matched nothing.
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
    // Read working directory from /proc/PID/cwd symlink
    let working_dir = read_cwd(pid)?;

    // Read session_id from /proc/PID/cmdline (null-byte separated)
    let session_id = read_session_id(pid);

    // Read start_time from /proc/PID/stat field 22
    let start_time = read_start_time(pid);

    // Read TTY from /proc/PID/fd/0 — the controlling terminal symlinks
    // here for any interactive Claude session. In a script it is no terminal.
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

/// A Codex session for `pid`, or `None` unless it is an interactive TUI:
/// its argv passes [`codex_cmdline_is_interactive`], its stdin is a terminal
/// ([`read_tty`]) and its cwd is readable.
///
/// The id comes only from the lock files the process holds OPEN, read by
/// readlink over `/proc/<pid>/fd`. No lock file is ever opened, stat'ed or
/// locked here: that could interfere with Codex's own locking.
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

/// The readlink targets of `pid`'s open file descriptors, at most
/// [`CODEX_FD_SCAN_LIMIT`] of them. Every error is skipped silently.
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

/// Is this `/proc/<pid>/cmdline` an interactive `codex` TUI?
///
/// True only when argv[0]'s basename is exactly `codex` (so the
/// `codex-linux-sandbox` helper, which shares the comm, is refused), argv[1] is
/// none of [`NON_INTERACTIVE_CODEX_FIRST_ARGUMENTS`] and no element before the
/// first `--` is one of [`NON_INTERACTIVE_CODEX_SUBCOMMANDS`] — anywhere, not only
/// at argv[1], so `codex -m gpt-5 exec …` is refused too. After `--` everything is a prompt.
/// Only whole elements match: a prompt `execute the plan` is not `exec`.
/// Total: an empty or non-UTF-8 cmdline is simply not interactive.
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

/// The Codex thread id among a process's open-fd readlink `targets`: the
/// lexicographically lowest `<uuid>` of any `…/thread-writer-locks/<uuid>.lock`.
///
/// An idle TUI can hold two such locks (its main thread and a later review
/// thread); for lowercase canonical UUIDv7 stems lexicographic order is
/// creation order, so the lowest is the main thread (an inferred heuristic).
/// A stem that is not a lowercase canonical UUID is ignored, so an odd or
/// hostile path yields `None` rather than a fabricated id. A ` (deleted)`
/// target fails the extension test and is ignored. Paths are compared by
/// component only — nothing is opened.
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

/// 36 bytes, hyphens at byte offsets 8, 13, 18 and 23, every other byte in
/// `[0-9a-f]`. The version nibble is not checked.
fn is_lowercase_canonical_uuid(stem: &str) -> bool {
    stem.len() == 36
        && stem.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

/// The terminal that is `pid`'s stdin, like `pts/3`. `None` for a pipe, `/dev/null` and
/// everything else that is no terminal.
fn read_tty(pid: u32) -> Option<String> {
    let link = std::fs::read_link(format!("/proc/{}/fd/0", pid)).ok()?;
    crate::multiplexer::terminal_name(&link)
}

/// The ONE place a session id enters this build: the token after another
/// process's `--resume` in its `/proc/<pid>/cmdline`.
///
/// # This value is passed through UNVALIDATED, and that is a decision (D-21-48)
///
/// Said plainly, because the next reader must not mistake the absence of a
/// validator for the absence of thought: **nothing here constrains the id
/// beyond non-emptiness after `trim()`.** Not its first byte, not its
/// character set, not its length. A `-h`, a `--dangerously-skip-permissions`
/// or a `'; rm -rf / #` read out of a hostile neighbour's command line is
/// returned from this function unchanged.
///
/// **The control that makes that safe is `resume_terminal_argv` in
/// `crate::ui::screens::detail`**, which fuses the id to its option name in a
/// single argv element (`--resume=<id>`). Fusion binds the value to the option
/// regardless of its first byte, so `claude`'s own option parser reads it as
/// data rather than as an option of its own (CWE-88). If you are here because
/// you deleted or loosened that fusion, this sentence is the one that says why
/// it existed.
///
/// # A rejecting validator was CONSIDERED and DECLINED, for two reasons
///
/// **One, it costs capability in the SILENT direction.** The installed CLI's
/// own error text is `--resume requires a valid session ID or session title`
/// — `claude` resumes by session **title** as well as by UUID. A rule tight
/// enough to refuse `-h` therefore also refuses legitimate title resumes, and
/// those sessions would simply stop appearing as resumable in the Sessions tab
/// with no message to the operator. That is a feature deletion wearing a
/// security fix's clothes, and it would be invisible.
///
/// **Two, it is the structurally weaker control.** A validator can only
/// enumerate shapes to refuse, and an enumeration can always be one shape
/// short — this phase's own history is eleven verification passes of exactly
/// that. Fusion is not an enumeration: it removes the receiving parser's
/// ability to reinterpret ANY byte of the value. It is the same argument round
/// 10 made correctly about deleting the command interpreter, carried one
/// parser further than round 10 stopped.
///
/// # What this pass-through does NOT bound, and in which direction
///
/// A hostile id still reaches every OTHER consumer of
/// [`ClaudeSession::session_id`]. That is already closed at the TYPE rather
/// than here: the field is `Option<crate::text::Untrusted>`, and every
/// Sessions-tab render goes through `shown()`, so an invisible or bidi
/// character cannot reach a row unescaped.
///
/// The residual is a FUTURE consumer that takes the raw accessor and hands it
/// to a parser without an argv fusion. Its direction is **under-detection, and
/// SILENT** — nothing here would report it. It is bounded by
/// `Untrusted::as_raw_for_logic_only`'s three-question rule and by the
/// interpreter census over `src/`, and NOT by this function.
///
/// # CORRECTED 2026-08-28 (21-35): the section below is right about the SECURITY property, and being right about it is what hid the FUNCTIONAL one
///
/// **The reasoning this corrects, verbatim:** *"The property that matters is a
/// property of the SINK — that the id cannot become an option of the resumed
/// program — and it is asserted at the sink by
/// `tests::the_resume_argv_never_lets_a_session_id_become_an_option_of_the_resumed_program`.
/// A second assertion here would certify a claim this function does not make,
/// and would let the class be counted as closed twice."*
///
/// **What it got right, and what is NOT being retracted.** The security
/// property genuinely IS a property of the sink. A hostile id cannot become an
/// option of the resumed program, and that is asserted where it is true — at
/// the argv, by fusion, in [`crate::ui::screens::detail`]. Adding a second
/// *security* assertion here would still certify a claim this function does not
/// make, and would still let the class be counted as closed twice. That half of
/// the reasoning survives this round intact.
///
/// **What it missed.** The **functional** property is a property of the
/// **pair**, not of either side: *what this build emits, this build must be
/// able to read back.* Round 11 fused the id to its option name at the producer
/// (`--resume=<id>`) and thereby changed the wire format this function parses.
/// Every control lived on one side or the other — the producer's controls
/// asserted the argv's shape, and this function had **none at all** — so **no
/// control spanned both**. The result: this function returned `None` for every
/// session the TUI itself had resumed. The row went dead in the Sessions tab
/// with no error and no log, and a build that had silently lost its resume
/// detection passed the whole gate green for a full verification pass.
///
/// The mechanism is worth naming, because "no control here" is what allowed it:
/// the two modules spell the same option name **independently**, across a
/// module boundary, and nothing coupled them. What couples them now is the
/// round trip — TWO controls, because they certify different things:
/// `crate::ui::screens::detail::tests::a_session_id_survives_the_round_trip_in_both_wire_forms`
/// pins NAMED shapes over the 28-fixture corpus, and
/// `crate::ui::screens::detail::tests::the_round_trip_property_holds_for_every_generated_byte_string`
/// reaches shapes nobody named over a generated byte-string space in every
/// registered wire form. Both drive the real producer's output through the real
/// parser rather than re-spelling either. (Re-pointed 2026-08-28, 21-37: this
/// paragraph named a third control, `…::the_argv_this_build_emits_is_an_argv_…`,
/// which was entirely subsumed by the first of these and was deleted after both
/// survivors were OBSERVED red under a planted fused-branch defect.)
///
/// [`tests::every_claude_argv_option_site_under_src_is_adjudicated`] is what
/// makes the producer SET measured rather than remembered — so a producer added
/// later is a RED, not an omission. (The in-process executor, this build's other
/// producer, went in Phase 31; its round-trip control went with it.)
///
/// **The line this correction must not blur.** What has been added is
/// **wire-format parsing and its functional control**, never value validation.
/// The validator declined above stays declined, for the reasons already
/// recorded: the CLI resumes by session *title*, so a rule tight enough to
/// refuse a leading-hyphen id would silently delete legitimate sessions from
/// the Sessions tab. The new tests assert which SHAPES carry an id; they assert
/// nothing whatever about which VALUES are acceptable.
///
/// **Where the wrap now lives** (D-21-67). This function remains the one place
/// a session id **enters this build from another process**;
/// [`session_id_in_cmdline`], the pure half split out of it, is the one place
/// the id is **wrapped** — which is why that half returns `Option<Untrusted>`
/// and never `Option<String>`. That is a restatement of where the boundary
/// sits, not a loosening of it.
///
/// # No control is added in this file, deliberately
///
/// The property that matters is a property of the SINK — that the id cannot
/// become an option of the resumed program — and it is asserted at the sink by
/// `tests::the_resume_argv_never_lets_a_session_id_become_an_option_of_the_resumed_program`.
/// A second assertion here would certify a claim this function does not make,
/// and would let the class be counted as closed twice.
fn read_session_id(pid: u32) -> Option<Untrusted> {
    let cmdline = std::fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    session_id_in_cmdline(&cmdline)
}

/// The resume long option's **bare name**, as it appears on the wire when the
/// option and its value travel as two separate argv elements — the SPLIT form,
/// which is what a human typing `claude --resume <id>` by hand produces.
const RESUME_OPTION_NAME: &[u8] = b"--resume";

/// The same option name with the **fusion character appended** — the prefix of
/// the SINGLE argv element this build's own producer emits since round 11
/// (`crate::ui::screens::detail::RESUME_OPTION_FUSED_PREFIX`).
///
/// The two modules spell this option name independently, across a module
/// boundary. What couples them is a PAIR of round-trip controls —
/// `crate::ui::screens::detail::tests::a_session_id_survives_the_round_trip_in_both_wire_forms`,
/// which pins named shapes, and
/// `crate::ui::screens::detail::tests::the_round_trip_property_holds_for_every_generated_byte_string`,
/// which reaches shapes nobody named; when that coupling did not exist, they
/// drifted and the drift was silent. (Re-pointed 2026-08-28, 21-37: this doc
/// named `…::the_argv_this_build_emits_is_an_argv_…`, deleted as a duplicate
/// after both survivors above were OBSERVED red under a planted fused-branch
/// defect — see WR-05 in that round's SUMMARY.)
const RESUME_OPTION_FUSED_PREFIX: &[u8] = b"--resume=";

/// The resume option's **short name**.
///
/// # Measured at `claude` 2.1.250, and that is a DEPENDENCY BEHAVIOUR
///
/// `claude --help` documents one option under two spellings —
/// `-r, --resume [value]` — so `-r` is not a different option with similar
/// meaning, it is the SAME option and a user typing it by hand is producing a
/// legitimate wire form this build simply could not read.
///
/// Two shapes carry a value under this name, and both are read below:
///
/// - **bare short** — `-r <id>`, the value being the NEXT argv element;
///   **CORRECTED 2026-10-28 (quick 261028-n0v, R13-CR-01): unless that element
///   is option-shaped** — see [`is_option_shaped`]. `-r, --resume [value]` has
///   an OPTIONAL value, so an option-shaped successor is a new option and not
///   the id;
/// - **attached short** — `-r<id>`, the value being everything after these two
///   bytes.
///
/// **What makes the attached form unambiguous, measured rather than assumed.**
/// At 2.1.250 the CLI's COMPLETE short-option inventory is exactly eight —
/// `-c -d -h -n -p -r -v -w` — so `-r` is the only `r`-initial short option and
/// an element beginning with these two bytes and longer than them can only be
/// this option carrying an attached value. A future release adding a second
/// `r`-initial short option falsifies that, which is why the inventory is
/// written here as a measurement with a version on it rather than as a rule.
///
/// **The measurement EXPIRES.** See the standing dependency-behaviour record in
/// this phase's `deferred-items.md`: the probes are re-run on any CLI upgrade
/// rather than inferred forward from a version number.
const RESUME_OPTION_SHORT_NAME: &[u8] = b"-r";

/// The bare name of the option `claude` documents (at 2.1.250) as
/// `--session-id <uuid>`. The retired in-process executor used to emit it; it is
/// parsed because `claude` accepts it, and the spec is that CLI's own.
///
/// Reading it is the whole of G2. Before this round every driver-launched
/// session — `claude -p --session-id <uuid>` — read back as `None`, so the one
/// population DRIVE-01 is actually about was invisible to the detector that
/// finds it again.
const SESSION_ID_OPTION_NAME: &[u8] = b"--session-id";

/// The same option name with the fusion character appended, for the single
/// argv element `--session-id=<uuid>`. Measured at `claude` 2.1.250; no
/// producer in this build emits it, and a launcher that is not this build may.
const SESSION_ID_OPTION_FUSED_PREFIX: &[u8] = b"--session-id=";

/// The parser's own CENSUS of the id-bearing spellings [`session_id_in_cmdline`]
/// reads (CR-02, quick 261028-n0w), in the order and spelling the 21-37
/// correction block lists them.
///
/// **Grammar.** Each entry is a template ending in the `<id>` placeholder. A
/// template whose remainder ends with a space means the option as ONE argv
/// element followed by the value as the NEXT element; any other template means
/// ONE element with the value appended. [`recognised_spelling_argv`] is the one
/// implementation of that grammar.
///
/// **Test-only** `[inferred — cleanup 2026-10-28]`: only tests read it, and the
/// publish gate runs `cargo clippy -- -D warnings` on the non-test build, where
/// an unused const would fail.
///
/// **What checks it.** Two controls, in both directions and against the
/// register: `tests::every_recognised_spelling_is_read_by_the_parser_and_every_option_constant_is_censused`
/// (census ⊆ parser, and parser ⊆ census derived from this file's source) and
/// `crate::ui::screens::detail::tests::the_wire_form_register_covers_every_recognised_spelling_exactly_once`
/// (the round-trip register has exactly one row per entry).
///
/// **Residual, disclosed.** The parser ⊆ census direction is derived from the
/// named `*OPTION*` byte constants above. A spelling taught to the parser
/// through an inline literal rather than a named byte constant evades it.
#[cfg(test)]
pub(crate) const RECOGNISED_SESSION_ID_SPELLINGS: [&str; 6] = [
    "--resume=<id>",
    "--resume <id>",
    "-r<id>",
    "-r <id>",
    "--session-id=<id>",
    "--session-id <id>",
];

/// Instantiate one [`RECOGNISED_SESSION_ID_SPELLINGS`] template for `id`, as the
/// argv ELEMENTS (without the program name) it stands for. Panics, naming the
/// template, when it does not end in `<id>`.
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

/// Which OPTION a candidate value arrived under, and therefore how it ranks
/// when an argv carries both (21-37, G2b, D-21-75, T-21-37-02).
///
/// # The rank rule is MEASURED, not guessed
///
/// [`SessionIdRank::Resume`] outranks [`SessionIdRank::Assigned`] regardless of
/// argv index. Within a rank, the leftmost element still wins by index,
/// unchanged.
///
/// The reason is `claude` 2.1.250's own help text for its forking option
/// (spelled `--fork-` + `session`, never whole under `src/` so the guard
/// `no_source_line_under_src_requests_a_forked_session` cannot report this
/// file), quoted verbatim:
///
/// > When resuming, create a new session ID instead of reusing the original
/// > (use with --resume or --continue)
///
/// Read it for what it says: absent that flag, a resumed conversation REUSES
/// the id it resumed. So on an argv carrying both options — exactly the shape
/// an external launcher can emit (the retired in-process executor did, until
/// Phase 31), `--session-id <fresh-uuid>` followed by
/// `--resume <old>` — the LIVE conversation's identity is the
/// resumed value, and the fresh uuid is an id the run does not end up under.
/// Reporting the fresh uuid would offer the operator a resume of a conversation
/// that does not exist.
///
/// **The premise is ENFORCED rather than remembered.** The rule is only sound
/// while this build never requests a fork, so
/// `tests::no_source_line_under_src_requests_a_forked_session` asserts that no
/// non-comment line under `src/` spells that option. This build cannot start
/// forking without the rank rule being re-decided.
///
/// **The disclosed residual, with its direction.** An EXTERNALLY-launched
/// `claude --resume X` carrying the fork flag (`--fork-` + `session`, kept
/// unspelled here for the guard's sake) has a NEW id, and this parser would
/// report `X`. **Mis-detection**, bounded to externally-launched forked
/// sessions — this build launches none — and recorded in `deferred-items.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionIdRank {
    /// The value arrived under `--resume` / `-r`: the conversation the process
    /// is actually in.
    Resume,
    /// The value arrived under `--session-id`: the id ASSIGNED to a fresh run,
    /// which is the live identity only when nothing was resumed.
    Assigned,
}

/// The PURE half of the pair: the `/proc/<pid>/cmdline` bytes → session id
/// parse, with no I/O in it (D-21-67).
///
/// It is split out of [`read_session_id`] because a round trip cannot be
/// asserted against a function that reads `/proc`: a test can hand this one the
/// exact bytes the kernel would present, which is what lets the argv this build
/// EMITS be driven back through the parser this build READS with.
///
/// # BOTH wire forms are read, because both are legitimate on the wire
///
/// - **Fused** — one element beginning with [`RESUME_OPTION_FUSED_PREFIX`], the
///   value being everything after that prefix. This is what this TUI emits.
/// - **Split** — an element equal to [`RESUME_OPTION_NAME`], the value being
///   the element after it. This is what a human typing the command by hand, or
///   any launcher that is not this TUI, still produces. Dropping it would
///   re-break detection for every session not started here. **CORRECTED
///   2026-10-28 (quick 261028-n0v, R13-CR-01): unless that element is
///   option-shaped** — see [`is_option_shaped`]; the block on the IN-07
///   paragraph below carries the detail.
///
/// The leftmost id-bearing element wins, deterministically, by argv index.
///
/// # CORRECTED 2026-08-28 (21-37): "both wire forms" was TWO of SIX, and "leftmost" is now leftmost WITHIN A RANK
///
/// **The two sentences this corrects, verbatim:** *"**BOTH wire forms are
/// read, because both are legitimate on the wire.**"* and *"The leftmost
/// id-bearing element wins, deterministically, by argv index."* Both stand
/// unreworded above; this block is beside them, not instead of them.
///
/// **What they got right, and what is NOT retracted.** Both listed forms are
/// legitimate and both are still read exactly as described, and within one
/// option the leftmost element still wins by argv index — that rule is
/// preserved element-for-element, not approximated.
///
/// **What they missed.** *"Both"* was a closed claim over an OPEN set. The set
/// was never censused, and it was two short in one direction and four short in
/// another. At `claude` 2.1.250 the same option is also spelled `-r` (bare and
/// attached), and a SECOND option carries an id at all — `--session-id <uuid>`,
/// which `claude` documents (`--session-id <uuid>`) and which the retired
/// in-process executor used to emit on every driver-launched run (retired in
/// Phase 31; externally launched sessions still carry it). Measured before this round, `claude -p --session-id <uuid>` read back
/// as `None`: the population DRIVE-01 is about was the population this parser
/// could not see. Six spellings are now read — `--resume=<id>`, `--resume <id>`,
/// `-r<id>`, `-r <id>`, `--session-id=<id>`, `--session-id <id>` — and the set
/// is no longer a remembered one: `tests::every_claude_argv_option_site_under_src_is_adjudicated`
/// derives every `claude`-argv site under `src/` from the tree and requires each
/// PRODUCER to be driven back through this parser.
///
/// With two OPTIONS on the wire, argv index alone stopped being enough to
/// decide. The rule is now: **`--resume` outranks `--session-id`, and within a
/// rank the leftmost element wins by index.** The rank is MEASURED, its premise
/// is ENFORCED, and its residual is disclosed — see [`SessionIdRank`].
///
/// # CORRECTED 2026-08-28 (21-36): the byte-identity claim, and the two boundaries that make it total
///
/// **The sentence this corrects, verbatim:** *"The only condition on the VALUE
/// remains non-emptiness after `trim()`, unchanged from before this function
/// existed."* It stands unreworded in its own paragraph below; this block is
/// beside it, not instead of it.
///
/// **What it got right, and what is NOT retracted.** The emptiness condition is
/// real, it is load-bearing, and it is preserved exactly: a value that is empty
/// after `trim` carries no id, and it does not stop the scan. Nothing about
/// that changed.
///
/// **What it missed.** It described `trim()` as if the condition were also the
/// RETURN — and the return WAS the trimmed value. So the sentence was true of
/// the test and false of the result, and the gap between them was a rewrite of
/// the operator's data. `--resume=" abc "` read back as `"abc"`: a DIFFERENT
/// id, which resumes a different conversation or none at all. A whitespace-only
/// id read back as nothing whatever. That is verbatim the silent row-death that
/// round 12 existed to close, one shape over — and round 12's own 28-fixture
/// corpus could not see it, because not one of those fixtures carried leading
/// or trailing whitespace.
///
/// The condition now lives on a trimmed COPY. `text.trim()` is the TEST; `text`
/// is what is wrapped. The bytes handed to `Untrusted::from_untrusted_source`
/// are the candidate's own wire bytes, so what the type wraps is what the wire
/// carried: no value is rewritten upstream of the boundary that is supposed to
/// be the first thing to touch it.
///
/// ## The post-change contract: two named refusal classes, and no third outcome
///
/// For every byte string `s` on the wire, in either form above, this function
/// either returns `Some(t)` whose bytes are **byte-identical** to `s` — no
/// normalisation, no case folding, no trimming, no truncation, no length cap —
/// **or** returns `None` and `s` falls in exactly one of:
///
/// - **R1 — `s` is not valid UTF-8.** Refused, with the scan CONTINUING. This
///   replaces a `String::from_utf8_lossy` decode that substituted U+FFFD and
///   returned the result as an id — a FABRICATION, a non-empty id for a value
///   no process carries, which put a row in the Sessions tab offering to resume
///   a conversation that does not exist. **The residual, stated with its
///   direction:** an EXTERNALLY-launched `claude` whose argv genuinely carries
///   non-UTF-8 bytes now reads back `None` instead of a corrupted id —
///   **under-detection, and SILENT.** It is accepted because it replaces
///   MIS-detection, which is under-detection wearing a detection's clothes, and
///   because it costs no capability here: both of this build's producers take
///   `String` and can never emit a non-UTF-8 id, and a lossily-substituted id
///   could never have resumed the session it named.
/// - **R2 — `s` is valid UTF-8 and empty after `trim`.** Refused, with the scan
///   continuing. Unchanged from before.
///
/// This is still an ENCODING boundary and still not value validation. Nothing
/// added here inspects the id's first byte, its character class, its length or
/// its resemblance to a UUID. The validator declined in [`read_session_id`]'s
/// doc stays declined, for the reason recorded there: `claude` resumes by
/// session TITLE as well as by id, so a value rule silently deletes legitimate
/// sessions from the Sessions tab. UTF-8 well-formedness narrows nothing that
/// ever worked, because the pre-change code already imposed it — lossily.
///
/// ## Why the certificate is GENERATED rather than enumerated
///
/// The claim above is certified by
/// `crate::ui::screens::detail::tests::the_round_trip_property_holds_for_every_generated_byte_string`
/// over 4096 deterministically generated byte strings in every registered wire
/// form, with its reach committed as a floor by
/// `…::the_generator_reaches_every_named_class_and_both_branches_of_the_property`.
/// An ENUMERATION can only ever fail on a class somebody thought to enumerate,
/// and this phase watched that mechanism run three times: no leading-hyphen
/// fixture in round 10, no whitespace fixture in round 12, and an encoding class
/// that was not merely unenumerated but UNREPRESENTABLE while the test harness
/// was `&str`-typed.
///
/// **`proptest` was weighed and DECLINED, with the cost measured rather than
/// asserted.** In a scratch copy of this project's own manifest,
/// `cargo add --dev proptest` locks fourteen new packages and takes `Cargo.lock`
/// from 354 to 368 entries, none previously present. The `icu_properties`
/// precedent in `Cargo.toml` — where a dependency correctly replaced six rounds
/// of hand enumeration — does NOT extend: that crate supplies Unicode's own
/// REFERENCE DATA, an external ground truth this project cannot derive, whereas
/// a property engine supplies a SEARCH STRATEGY and no external source defines
/// the set of session-id classes, because that set does not exist anywhere to be
/// queried. Its default strategies would not have reached the whitespace-padded
/// class either, so the mixture grammar has to be hand-written in both worlds.
/// What is given up is shrinking, mitigated by a 12-byte length bound and a
/// failure message that prints the counterexample as an explicit byte vector.
///
/// ## CORRECTED 2026-10-28 (261028-n0w, CR-02): the register held four of the six spellings
///
/// **The sentence this corrects, verbatim:** *"…over 4096 deterministically
/// generated byte strings in every registered wire form…"*. It stands unreworded
/// above; this block is beside it, not instead of it.
///
/// **What it missed.** Until this change the register held four of the six
/// spellings, with no row for either `--session-id` spelling, so the contract's
/// stated scope was wider than its certificate: no whitespace-padded, ill-formed,
/// option-shaped or empty value was ever driven through `--session-id=<id>` or
/// `--session-id <id>`.
///
/// **What is now true.** The register carries all six, and it is pinned to
/// `RECOGNISED_SESSION_ID_SPELLINGS` by two controls:
/// `tests::every_recognised_spelling_is_read_by_the_parser_and_every_option_constant_is_censused`
/// (the census is read by the parser, and every `*OPTION*` byte constant is a
/// census name part) and
/// `crate::ui::screens::detail::tests::the_wire_form_register_covers_every_recognised_spelling_exactly_once`
/// (count equality, plus exactly one row per spelling). The `--session-id` rows
/// use the REQUIRED-value oracle (an option-shaped value must round-trip
/// byte-identically), while the `--resume`/`-r` split rows use the OPTIONAL-value
/// one (see the 261028-n0v block below).
///
/// **A producer correction.** The 21-37 block above says `--session-id` is what
/// this build's own in-process executor emitted on every driver-launched run.
/// That is stale: Phase 31 (31-07) retired the in-process executor, and no line under
/// `src/` produces either `--session-id` spelling now. The parser still reads
/// them because `claude` accepts them and an external launcher may emit them
/// `[inferred — cleanup 2026-10-28]`.
///
/// ## The precedence rule, stated precisely (IN-07)
///
/// The leftmost-wins sentence above is TRUE and stays. It was read as implying
/// that a fused element would outrank a split form's successor, and that reading
/// is wrong. Precisely: the scan runs left to right by argv index, and the FIRST
/// element carrying a value under EITHER wire form wins. The split form's
/// successor is a **value by position** — taken literally even when it is itself
/// option-shaped, and never re-examined as an option in its own right. Measured
/// against this parser, `["claude", "--resume", "--resume=abc"]` returns
/// `Some("--resume=abc")`, not `Some("abc")`. The code was right; the doc is what
/// changed.
///
/// This is the same fact fusion establishes one parser later at the producer: a
/// value that LOOKS like an option is still that option's value. Asserted by
/// `tests::an_option_shaped_successor_is_bound_by_session_id_and_refused_by_resume`
/// (which also records what has since changed for `--resume`: see the
/// CORRECTED block below).
/// The option spellings were re-measured at `claude` **2.1.250** — `--help`
/// still documents `-r, --resume [value]`, an optional-value option — and that
/// is a DEPENDENCY BEHAVIOUR, not a property of this code. **The measurement
/// expires**: see the standing record in this phase's `deferred-items.md`, which
/// requires the probes to be re-run on any CLI upgrade rather than inferred from
/// a version number.
///
/// ## CORRECTED 2026-10-28 (quick 261028-n0v, R13-CR-01): the split form's successor is a value by position — for `--session-id` only
///
/// **The sentences this corrects, verbatim:** *"The split form's successor is a
/// **value by position** — taken literally even when it is itself option-shaped,
/// and never re-examined as an option in its own right."* and *"Measured against
/// this parser, `["claude", "--resume", "--resume=abc"]` returns
/// `Some("--resume=abc")`, not `Some("abc")`."* Both stand unreworded above;
/// this block is beside them, not instead of them.
///
/// **What stands.** Leftmost-wins within a rank. The `--session-id` split
/// successor is still a value by position, because that option's value is
/// REQUIRED (`--session-id <uuid>`) and `claude` binds whatever follows.
///
/// **What is retracted.** For `--resume` and `-r` the value is OPTIONAL
/// (`-r, --resume [value]`), so an option-shaped successor is NOT the value: it
/// is a new option to `claude` and IS re-examined here. That same argv now
/// reads back `Some("abc")`, and `["claude", "--resume", "-h"]` reads back
/// `None`. Binding it was MIS-detection (a row offering to resume a conversation
/// that does not exist); stepping over it would be the shadowing case
/// (`-r -p --session-id <uuid>` hiding the real id). The single byte `-` stays a
/// value. The probe transcripts are in
/// `tests::an_option_shaped_successor_is_bound_by_session_id_and_refused_by_resume`,
/// and the residual (a negative-number-shaped successor, **under-detection,
/// silent**, if `claude` binds it) is disclosed there.
///
/// # What is added here is WIRE-FORMAT PARSING, never value validation
///
/// The only condition on the VALUE remains non-emptiness after `trim()`,
/// unchanged from before this function existed; an empty value does not stop
/// the scan, so a later well-formed element is still found. Only an element `--`
/// ends it, because everything behind that is a prompt. Nothing constrains
/// the id's first byte, character set or length — see [`read_session_id`]'s doc
/// for why a validator was considered and declined.
///
/// # Where the boundary sits, restated rather than loosened
///
/// [`read_session_id`] remains the one place a session id **enters this build
/// from another process**; this function is the one place it is **wrapped**.
/// That is why it returns `Option<Untrusted>` and never `Option<String>` — the
/// wrap sits at the innermost point of the pair, so there is no arrangement of
/// callers in which an unwrapped id escapes this module.
pub(crate) fn session_id_in_cmdline(cmdline: &[u8]) -> Option<Untrusted> {
    let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();

    // Two slots rather than an early return, because RANK cannot be resolved
    // without seeing the whole argv: a `--resume` may appear AFTER a
    // `--session-id` and still outrank it (see [`SessionIdRank`]). The scan is
    // therefore exhaustive, up to `--`. Each slot is filled only if still empty, which is
    // exactly the old leftmost-wins rule preserved WITHIN a rank.
    //
    // The keep-scanning-past-an-unusable-value behaviour is unchanged: an
    // ill-formed (R1) or empty-after-trim (R2) candidate simply fills no slot
    // and the scan continues, so a later well-formed element is still found.
    let mut first_resume: Option<Untrusted> = None;
    let mut first_assigned: Option<Untrusted> = None;

    let mut index = 0;
    while index < args.len() {
        let element = args[index];
        if element == b"--" {
            break;
        }
        // The ONLY new condition is on the ARGUMENT'S SHAPE — which wire form
        // this element is, if any — plus which OPTION it arrived under, which
        // is a fact about the argv and not about the value. Nothing here
        // inspects what the value IS.
        let found: Option<(&[u8], SessionIdRank)> =
            if let Some(suffix) = element.strip_prefix(RESUME_OPTION_FUSED_PREFIX) {
                Some((suffix, SessionIdRank::Resume))
            } else if element == RESUME_OPTION_NAME || element == RESUME_OPTION_SHORT_NAME {
                // The split form's value is the NEXT element, but this option's
                // value is OPTIONAL (`-r, --resume [value]`), so an
                // option-shaped successor is a new option to `claude` and not
                // the value. It yields nothing and `index` is left alone: the
                // loop's own increment makes the successor the next element
                // examined, so an id behind it (`-r -p --session-id <uuid>`)
                // is not shadowed. Otherwise the successor is the value and is
                // stepped over. A trailing option name with nothing after it
                // yields nothing and does not panic.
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
                // ATTACHED short form. The value is everything after the two
                // bytes of the name, and NO leading `=` is stripped: measured
                // at `claude` 2.1.250, `-r=abc` binds `=abc`, and the id this
                // build reports must be the id `claude` received rather than a
                // prettier one. Unambiguous because `-r` is the only
                // `r`-initial short option in the CLI's complete eight-option
                // inventory — see [`RESUME_OPTION_SHORT_NAME`].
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
            // R1 — the ENCODING boundary. Ill-formed UTF-8 is REFUSED and the
            // scan CONTINUES; it is never substituted through. The decode here
            // used to be `String::from_utf8_lossy`, which replaced each
            // ill-formed sequence with U+FFFD and then returned the result as
            // an id: a FABRICATION, a non-empty id for a value no process
            // carries, which put a Sessions-tab row on screen offering to
            // resume a conversation that does not exist. Refusing costs no
            // capability — both of this build's producers take `String` and can
            // never emit a non-UTF-8 id, and a lossily-substituted id could
            // never have resumed the session it named.
            if let Ok(text) = std::str::from_utf8(candidate) {
                // R2 — the emptiness condition, unchanged in effect and moved
                // onto a TRIMMED COPY. `text.trim()` is the TEST; `text` is
                // what is returned. That distinction is the whole of the value
                // fix: the return used to be the trimmed value, so
                // `--resume=" abc "` read back as `"abc"` — a different id,
                // which resumes a different conversation or none.
                if !text.trim().is_empty() {
                    let slot = match rank {
                        SessionIdRank::Resume => &mut first_resume,
                        SessionIdRank::Assigned => &mut first_assigned,
                    };
                    if slot.is_none() {
                        // The ONE place a session id is WRAPPED, which is the
                        // innermost point of the pair rather than the
                        // outermost. What is wrapped is the candidate's own
                        // wire bytes: no value is rewritten upstream of the
                        // boundary that is supposed to be the first thing to
                        // touch it.
                        *slot = Some(Untrusted::from_untrusted_source(text.to_string()));
                    }
                }
            }
        }

        index += 1;
    }

    // The RANK resolution. `--resume` outranks `--session-id` because
    // `claude` 2.1.250's forking option documents that a resume REUSES the
    // original id unless forking is asked for — so on an argv carrying both,
    // the resumed value is the live conversation's identity and the fresh
    // uuid is not. See [`SessionIdRank`] for the quoted help text, the
    // enforced premise and the disclosed residual.
    first_resume.or(first_assigned)
}

/// Does `element` look like an option rather than a value: first byte `-` and
/// longer than that one byte?
///
/// Used for the successor of a bare `--resume` / `-r`. `claude --help` documents
/// `-r, --resume [value]`, so the value is OPTIONAL and an option-shaped
/// successor is parsed as a new option (measured at 2.1.312: `claude --resume
/// -h` prints usage). See `tests::an_option_shaped_successor_is_bound_by_session_id_and_refused_by_resume`
/// for the transcripts. It is NOT used for `--session-id <uuid>`, whose value is
/// required and binds whatever follows.
///
/// `[inferred — cleanup 2026-10-28]` The single byte `-` is a value, as
/// commander-style parsers treat it; at 2.1.312 this cannot be probed either
/// way. `[inferred — cleanup 2026-10-28]` A negative-number-shaped element
/// (`-5`) counts as option-shaped; if `claude` binds it, the direction is
/// under-detection, and silent.
fn is_option_shaped(element: &[u8]) -> bool {
    element.len() > 1 && element[0] == b'-'
}

fn read_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    parse_stat_starttime(&stat)
}

/// Field 22 (`starttime`, clock ticks since boot) of a `/proc/<pid>/stat` line.
///
/// The fields are space-separated, but field 2 (comm) is enclosed in
/// parentheses and may itself contain spaces AND `)`, so the comm is closed by
/// the LAST `)` in the line — the kernel's own rule, and the one Claude Code
/// uses for its pid-reuse check. Counting from there, `starttime` is the 20th
/// whitespace-separated field. Truncated or non-numeric input is `None`.
pub(crate) fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let after_comm = stat.rfind(')')?.checked_add(1)?;
    let rest = stat.get(after_comm..)?;
    // Field 22 (starttime) is at index 19 after the comm field (0-indexed from field 3)
    let field = rest.split_whitespace().nth(19)?;
    field.parse::<u64>().ok()
}

/// The readlink of `pid`'s cwd entry, or `None` when it cannot be read (the
/// process is gone, or belongs to another user).
fn read_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", pid)).ok()
}

/// What a [`ProcessProbe`] could establish about one pid.
///
/// Facts only, taken read-only: nothing that produces one signals a process or
/// opens another process's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PidObservation {
    /// The probe could not say — no process table, or an error other than
    /// "no such pid". Never to be read as absent.
    Unknown,
    /// The process table was readable and holds no such pid.
    Absent,
    /// The pid exists. Either fact may be `None` when it was unreadable.
    Present {
        /// procfs `starttime` (clock ticks since boot), from [`parse_stat_starttime`].
        start_time: Option<u64>,
        /// The process's current working directory.
        cwd: Option<PathBuf>,
    },
}

/// A read-only snapshot of the facts the running-agents view may take from the
/// process table (quick 260926-06g). `crate::agents` receives one of these as
/// data and never reads the process table itself.
///
/// Facts only: `None` and [`PidObservation::Unknown`] mean "could not say", and
/// must never be read as "absent". No implementation signals a process, traces
/// it, or opens its files. No `Send`/`Sync` bound: a probe is built and used
/// inside one blocking task.
pub trait ProcessProbe {
    /// What is known about `pid`.
    fn observe(&self, pid: u32) -> PidObservation;
    /// The cwd of every process named exactly `codex`, or `None` when that
    /// could not be established.
    fn codex_cwds(&self) -> Option<&[PathBuf]>;
}

/// The probe that knows nothing: every pid is [`PidObservation::Unknown`] and
/// there is no codex list. Compiled on EVERY platform — it is the non-Linux
/// backend of [`process_probe`], and Linux tests exercise it directly, so the
/// exact non-Linux behaviour is tested everywhere. Read-only by construction:
/// it reads nothing at all.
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

/// The Linux procfs backend of [`ProcessProbe`].
///
/// Read-only: it reads a pid's stat file and readlinks its cwd, nothing else —
/// no `kill(pid, 0)`, no ptrace, no fd of another process opened. Memoised per
/// pid, so every agent of one session costs one read per probe instance, and
/// one instance lives for one agents scan (one poll).
#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub struct ProcfsProbe {
    observed: std::cell::RefCell<std::collections::HashMap<u32, PidObservation>>,
    codex: std::cell::OnceCell<Option<Vec<PathBuf>>>,
}

#[cfg(target_os = "linux")]
impl ProcfsProbe {
    /// A probe with an empty memo.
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

    /// The cwd of every process named exactly `codex`, taken at most once
    /// per probe instance (one poll) and only when first asked — which the
    /// agents core does only for an agent row, so a fleet with no agent
    /// worktree never reads the process list for it.
    ///
    /// Every match counts, not only interactive TUIs: the GSD Codex executor
    /// runs `codex exec`, which [`detect_sessions`] deliberately drops. The
    /// sandbox helper that shares the comm only ever runs as a child of a live
    /// codex, so counting it is harmless. At most
    /// [`CODEX_PROCESS_SCAN_LIMIT`] pids are read; only absolute cwds are kept.
    /// An unreadable process list is `None`, never an empty list.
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

/// The process probe for this platform — the ONE cfg-selected swap point.
///
/// On Linux, a fresh [`ProcfsProbe`]. A later cross-platform backend (e.g. the
/// `sysinfo` crate) replaces only this function's body; nothing downstream
/// changes.
#[cfg(target_os = "linux")]
pub fn process_probe() -> Box<dyn ProcessProbe> {
    Box::new(ProcfsProbe::new())
}

/// The process probe for this platform — the ONE cfg-selected swap point.
///
/// Off Linux, [`NoProcessProbe`]: every answer is "unknown", so the
/// running-agents view is mtime-only exactly as before. A later cross-platform
/// backend (e.g. the `sysinfo` crate) replaces only this function's body.
#[cfg(not(target_os = "linux"))]
pub fn process_probe() -> Box<dyn ProcessProbe> {
    Box::new(NoProcessProbe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_sessions_returns_vec() {
        // Should not panic, returns empty vec if no claude processes
        let sessions = detect_sessions();
        // We can't assert specific content in CI, but it should not panic
        let _ = sessions;
    }

    #[test]
    fn test_read_session_id_nonexistent_pid() {
        // Should return None for non-existent PID
        assert!(read_session_id(999_999_999).is_none());
    }

    #[test]
    fn test_read_start_time_nonexistent_pid() {
        assert!(read_start_time(999_999_999).is_none());
    }

    // --- Process probe (quick 260926-06g) -----------------------------------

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

    /// The real procfs probe, against this test process and a pid that
    /// cannot exist.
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

    // --- Codex detection (260923-lr9) ---------------------------------------

    /// Realistic UUIDv7 thread ids; `CODEX_THREAD_LOW` sorts before `_HIGH`.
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

    /// What [`session_id_in_cmdline`] recovers from a cmdline built out of
    /// `elements`, as a plain `String` for comparison.
    fn parsed(elements: &[&str]) -> Option<String> {
        session_id_in_cmdline(&cmdline(elements)).map(|id| id.as_raw_for_logic_only().to_string())
    }

    /// **The parser's recognised-spelling census is true in both directions**
    /// (CR-02, quick 261028-n0w).
    ///
    /// - (a) the census entries are pairwise distinct and each ends with `<id>`;
    /// - (b) census ⊆ parser: every template, filled with a benign id, is read
    ///   back by [`session_id_in_cmdline`]. A miss is a stale census entry;
    /// - (c) parser ⊆ census, DERIVED FROM SOURCE: every non-comment
    ///   `const <IDENT>: &[u8] = b"<value>";` in this file's production region
    ///   whose identifier contains `OPTION` and whose value starts with `-` must
    ///   be a census name part (a template minus `<id>`, trailing space trimmed).
    ///   An option byte constant the census does not name is a spelling taught
    ///   to the parser that the register may not cover.
    ///
    /// Follows the two-way `include_str!` precedent of
    /// `crate::ui::screens::detail::tests::the_separator_table_covers_every_launcher_the_discovery_consts_name`.
    /// The partner control in `detail.rs` couples the round-trip register to the
    /// census. Residual: see [`RECOGNISED_SESSION_ID_SPELLINGS`].
    #[test]
    fn every_recognised_spelling_is_read_by_the_parser_and_every_option_constant_is_censused() {
        // --- (a) the census is well-formed --------------------------------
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

        // --- (b) census subset of parser ----------------------------------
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

        // --- (c) parser subset of census, derived from source -------------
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

    /// **Which SHAPES on the wire carry a session id — and which do not.**
    ///
    /// These arms exercise the parser ALONE and need no producer, which is why
    /// they live beside the function they test rather than in `detail.rs`: the
    /// next reader of `session_id_in_cmdline` looks here.
    ///
    /// This is a **functional** control over wire-format parsing. It is NOT a
    /// second assertion of the security property — that one is a property of
    /// the SINK, it is asserted at the sink in `detail.rs`, and asserting it
    /// again here would let the class be counted as closed twice. See the
    /// correction block above [`read_session_id`], which draws that line
    /// explicitly.
    ///
    /// Every arm below is about the argument's SHAPE. None is about its VALUE:
    /// the only condition on the value is non-emptiness after `trim()`.
    #[test]
    fn session_id_in_cmdline_reads_both_wire_forms_and_no_other_shape() {
        // --- The two forms that DO carry an id -----------------------------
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

        // --- An empty value yields nothing, and the scan CONTINUES ----------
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

        // --- The option name with nothing after it -------------------------
        assert_eq!(
            parsed(&["claude", "--resume"]).as_deref(),
            None,
            "a trailing bare option name has no value element after it, so it \
             carries no id"
        );
        // The same shape WITHOUT the kernel's trailing NUL, so the final
        // element genuinely has no successor at all. This is the arm that
        // reaches the `args.get(index + 1) == None` branch; it must yield None
        // rather than panicking on an out-of-bounds index.
        assert_eq!(
            session_id_in_cmdline(b"claude\0--resume")
                .map(|id| id.as_raw_for_logic_only().to_string()),
            None,
            "a bare option name as the FINAL element, with nothing after it at \
             all, must yield no id and must NOT panic: an index that walks off \
             the end of the argument list would take the whole TUI down on a \
             cmdline any local process can plant."
        );

        // --- Everything behind `--` is a prompt -----------------------------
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

        // --- Shapes that carry no id at all --------------------------------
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

        // --- Precedence: the LEFTMOST id-bearing element wins ---------------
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

        // --- The VALUE arrives UNTRIMMED (21-36, G1) ------------------------
        // The emptiness condition is a test on a trimmed COPY. The returned
        // value is the wire bytes. Until round 13 the trimmed value was what
        // was returned, so the two arms below read back a DIFFERENT id than
        // the one on the wire.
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

        // --- Both sides of the emptiness threshold, one step either side ----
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

        // --- A candidate at the FIRST argv index ---------------------------
        assert_eq!(
            parsed(&["--resume=abc"]).as_deref(),
            Some("abc"),
            "the scan starts at index 0, not at index 1: nothing about the \
             parse depends on a program name preceding the option. A loop that \
             began at 1 would miss a cmdline whose very first element carries \
             the id."
        );

        // --- Ill-formed UTF-8 is REFUSED, not fabricated (21-36, G3) -------
        // This arm needs a direct `&[u8]` call: the `&str` helpers above
        // CANNOT construct it, which is the whole of why the encoding class
        // went three rounds unnoticed. It was never a missing fixture; it was
        // unrepresentable in the harness's type.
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

        // --- The SHORT spelling of the same option (21-37, G2a) -------------
        // `claude --help` at 2.1.250 documents ONE option under two spellings,
        // `-r, --resume [value]`. Every arm below is asserted, none inferred
        // from another.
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

        // --- The SECOND option that carries an id (21-37, G2b) --------------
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

        // --- RANK: `--resume` outranks `--session-id`, regardless of index --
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

    /// **The rank rule's PREMISE, enforced instead of remembered** (21-37,
    /// D-21-75, T-21-37-02).
    ///
    /// [`SessionIdRank`] ranks `--resume` above `--session-id` because `claude`
    /// 2.1.250 documents its forking option as creating a NEW session id
    /// *instead of reusing the original* — so absent that flag a resume reuses
    /// the id it resumed, and the resumed value is the live conversation's
    /// identity even when a fresh `--session-id` also rides on the argv.
    ///
    /// That reasoning is sound only while this build never asks for a fork. So
    /// the premise is a test rather than a sentence: this build cannot start
    /// requesting one without the rank rule being re-decided at the same time.
    ///
    /// The needle is assembled from two halves that are meaningless apart, the
    /// same anti-self-match idiom as [`OPTION_NEEDLE_HEADS`], and for the same
    /// reason — this walk covers `src/`, and this file is under `src/`.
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

    /// The fork option's name, missing its last letter, so no line of this
    /// module spells it whole. See [`OPTION_NEEDLE_HEADS`] for the idiom and
    /// the reason a middle split would be wrong.
    const FORK_OPTION_HEAD: &str = "fork-sessio";
    /// The letter [`FORK_OPTION_HEAD`] is missing. Meaningless alone.
    const FORK_OPTION_TAIL: &str = "n";

    /// **R13-CR-01: an option-shaped successor is BOUND by `--session-id` and
    /// REFUSED by `--resume` / `-r`** (quick 261028-n0v; IN-07 of 21-36 was the
    /// rule this replaces).
    ///
    /// The rule follows each option's MEASURED arity. `claude --help` documents
    /// `-r, --resume [value]` — the value is OPTIONAL — and
    /// `--session-id <uuid>` — the value is REQUIRED. An element after a bare
    /// optional-value option that looks like an option is parsed by `claude` as
    /// a new option, so binding it is MIS-detection: a Sessions-tab row offering
    /// to resume a conversation that does not exist. Stepping over it is the
    /// shadowing case: `-r -p --session-id <uuid>` would hide the real id. The
    /// refused successor is therefore left to be examined as an element in its
    /// own right. A required-value option binds whatever follows, so
    /// `--session-id` is unchanged.
    ///
    /// **Probe transcripts, measured at `claude` 2.1.312 on 2026-10-28 with
    /// stdin from `/dev/null`, verbatim:**
    ///
    /// ```text
    /// $ claude --version                 -> 2.1.312 (Claude Code)                            exit 0
    /// $ claude --resume --version        -> 2.1.312 (Claude Code)                            exit 0
    /// $ claude -r --version              -> 2.1.312 (Claude Code)                            exit 0
    /// $ claude --resume -h               -> Usage: claude [options] [command] [prompt]       exit 0
    /// $ claude --session-id --version    -> Error: Invalid session ID. Must be a valid UUID. exit 1
    /// $ claude -r -5 --version           -> 2.1.312 (Claude Code)                            exit 0
    /// $ claude --bogus-opt --version     -> 2.1.312 (Claude Code)                            exit 0
    /// $ claude --help | grep -E -- '-r, --resume|--session-id'
    ///   -r, --resume [value]                  Resume a conversation by session ID or
    ///   --session-id <uuid>                   Use a specific session ID for the
    /// ```
    ///
    /// `--resume --version` printing the version means `--version` was parsed as
    /// an option, not bound as the resume value; `--session-id --version`
    /// failing on the UUID check means `--version` WAS bound as the id.
    ///
    /// **Residuals, disclosed with direction** `[inferred — cleanup 2026-10-28]`:
    ///
    /// - The single byte `-` stays a VALUE under `--resume` (commander-style
    ///   parsers treat it as a positional). At 2.1.312 this cannot be probed
    ///   either way, because `--version` fires whether or not `-` was bound.
    /// - A negative-number-shaped successor (`-r -5`) counts as option-shaped.
    ///   `claude -r -5 --version` does not show whether `-5` was bound, because
    ///   an unknown option does not stop `--version` either (see the last two
    ///   transcripts). If `claude` binds it, this is **under-detection, and
    ///   SILENT**, bounded to ids or titles shaped like negative numbers.
    ///
    /// **The measurement EXPIRES.** This is a DEPENDENCY BEHAVIOUR: re-run the
    /// probes above on any `claude` upgrade rather than inferring forward from a
    /// version number.
    #[test]
    fn an_option_shaped_successor_is_bound_by_session_id_and_refused_by_resume() {
        // --- `--resume` / `-r`: optional arity, option-shaped successor refused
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

        // --- the refused successor is still SCANNED, not stepped over --------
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

        // --- what does not change ---------------------------------------------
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

    // ======================================================================
    // THE `claude` ARGV CENSUS — the PRODUCER SET, measured instead of
    // remembered (21-37, G2, D-21-74, T-21-37-01)
    //
    // G1 was the VALUE axis and G3 the ENCODING axis. This is the PRODUCER
    // axis, and it is the same failure on a third one. Round 12 wrote the
    // round-trip claim as a property of THIS BUILD — *what this build emits,
    // this build can read back* — and asserted it over ONE of this build's
    // TWO `claude` argv producers, with nothing anywhere saying which. The
    // second producer was the in-process executor (retired in Phase 31), which
    // emitted `--session-id <uuid>`; measured before this round, `claude -p
    // --session-id <uuid>` read back as `None`, so EVERY driver-launched
    // session was invisible to the detector that finds it again.
    //
    // A prose sentence naming the two producers would be the same artefact
    // that failed: a set somebody remembers. So the set is DERIVED FROM THE
    // TREE and adjudicated against a table, and a producer added by a later
    // phase becomes an unadjudicated site and a RED rather than a producer
    // somebody forgot to remember.
    //
    // # What this census does NOT see, with its direction
    //
    // The needle is a QUOTED OPTION LITERAL, not "an argv destined for
    // `claude`". A producer that assembled its option name from fragments,
    // read it out of a config value, or spelled it inside a macro is
    // INVISIBLE here and always will be. **Under-detection, and SILENT.**
    //
    // The residual is accepted rather than closed, for the reason
    // `crate::text`'s interpreter census gives for its own five interpolation
    // markers: every widening of the needle adds false positives to a control
    // whose entire value is that its zero — and here, its per-file counts —
    // can be trusted, and a census that reports correct code is a census the
    // next author disables. What bounds the residual is not this walk but the
    // round-trip requirement below: a `Producer` row that no test drives is a
    // RED, so a producer that IS adjudicated cannot stay uncoupled.
    // ======================================================================

    /// Every `.rs` file under `dir`, recursively, as `(relative path, lines)`.
    ///
    /// The recursive `read_dir` shape follows `crate::text`'s `collect_rs` and
    /// `ui::screens::render_escape_guard`'s `collect`: an unreadable entry is
    /// SKIPPED rather than panicked on, and paths are relative to
    /// `CARGO_MANIFEST_DIR` so the reported sites are the paths a reader can
    /// open.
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

    /// The option tokens' HEADS, each **missing its last character** so that no
    /// line of this module spells a token whole.
    ///
    /// The same anti-self-match idiom as `crate::text`'s `INTERPRETER_STEMS`
    /// and `ui::screens::render_escape_guard`'s `IMPL_HEAD`/`IMPL_TAIL`, and
    /// for the same reason: this census walks `src/`, and `src/session_detector.rs`
    /// is under `src/`. Spelled whole, these lines would be hits and the census
    /// would be reporting itself.
    ///
    /// **Split on the LAST character, deliberately.** A middle split would
    /// leave a fragment sitting in the array that is itself one of the tokens
    /// being looked for. So would the obvious-looking five-entry spelling
    /// `["--resum", "--resume", "-", "--session-i", "--session-id"]`, which
    /// pairs each token with a tail: two of those heads (`--resume` and
    /// `--session-id`) ARE tokens, so the array would match itself. The two
    /// fused spellings are therefore derived by appending
    /// [`OPTION_NEEDLE_FUSION`] to the assembled bare token instead of being
    /// stored.
    const OPTION_NEEDLE_HEADS: [&str; 3] = ["--resum", "-", "--session-i"];

    /// The last character each entry of [`OPTION_NEEDLE_HEADS`] is missing,
    /// paired with it positionally. Meaningless apart, which is the point.
    const OPTION_NEEDLE_TAILS: [&str; 3] = ["e", "r", "d"];

    /// The fusion character, appended to each assembled LONG token to give its
    /// fused spelling. The short option has no fused spelling of its own: its
    /// attached form is matched by PREFIX rather than by name, so `-r=abc` is
    /// the attached form and not a sixth token.
    const OPTION_NEEDLE_FUSION: &str = "=";

    /// The five tokens this parser recognises, each in both quoted forms:
    /// `"tok"` and `b"tok"`.
    ///
    /// The byte-string form is listed even though it is strictly subsumed —
    /// `b"--resume"` CONTAINS `"--resume"`, so the `str` needle already
    /// matches it. It is here so that a reader asking "does this census see a
    /// byte-string literal?" gets the answer from the list rather than from an
    /// argument about substrings.
    ///
    /// The needle carries BOTH quotes, so it matches a literal that IS the
    /// token and not one that merely begins with it: `"--resume=abc"` is a
    /// fixture VALUE, not an option spelling, and counting it would make the
    /// per-file numbers move every time somebody added a test arm.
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

    /// Is `line` a SITE — a NON-COMMENT line spelling one of the assembled
    /// tokens as a quoted literal?
    ///
    /// Comments are filtered because that is what makes a per-file COUNT stable
    /// enough to be an assertion rather than a tripwire: this phase's files
    /// carry more prose about these option names than code, and a census whose
    /// number moved every time a paragraph was edited would be disabled within
    /// one round.
    fn is_option_literal_site(line: &str, needles: &[String]) -> bool {
        if line.trim_start().starts_with("//") {
            return false;
        }
        needles.iter().any(|needle| line.contains(needle.as_str()))
    }

    /// What a site's file IS, with respect to the round-trip invariant.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum SiteDisposition {
        /// It BUILDS a `claude` argv. The invariant is about this file, so it
        /// must be named by a round-trip test in [`CLAUDE_ARGV_ROUND_TRIPS`].
        Producer,
        /// It READS a `claude` argv — this parser and its own arms.
        Consumer,
        /// A same-spelled token that is not a `claude` option at all, such as the
        /// `-r` of `git diff-tree`. No site needs it today; it stays for the reason
        /// given at [`Self::Excluded`].
        #[allow(dead_code)]
        NotClaude,
        /// In scope for the needle, out of scope for the invariant, with a
        /// reason and a DIRECTION.
        ///
        /// **Deliberately unconstructed today, and kept anyway.** No site in
        /// this tree needs it: the two measured files are one producer and one
        /// consumer. It stays because
        /// the vocabulary is the census's contract — the next adjudicator who
        /// meets a genuine exclusion must be able to say so, and a vocabulary
        /// missing the honest answer is a vocabulary that gets a site filed
        /// under a wrong one. Its reason is additionally required to name a
        /// direction, below.
        #[allow(dead_code)]
        Excluded,
    }

    /// Every file under `src/` carrying an option-literal site, its MEASURED
    /// non-comment count, its disposition, and the reason.
    ///
    /// The counts are measured on the tree, never inherited from a plan. The
    /// pre-wave-1 baseline was **18 sites across four files** —
    /// `src/executor/claude.rs` 5, `src/session_detector.rs` 8,
    /// `src/ui/screens/detail.rs` 4, `src/state_reader/git_ops.rs` 1 — and
    /// 21-36 added parser arms to two of them. `src/executor/claude.rs` went
    /// with the in-process executor in Phase 31 (31-07), taking its 5 with it.
    /// Quick 261028-n0v re-measured `src/session_detector.rs` from 23 to 31: the
    /// rewritten option-shaped-successor test spells more option literals.
    /// Quick 261028-n0w re-measured `src/ui/screens/detail.rs` from 6 to 7: the
    /// `--session-id` wire-form rows' test-local option-name constant.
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

    /// The round-trip test that drives each `Producer` file's real argv through
    /// the real parser.
    ///
    /// A `Producer` row with no entry here is a file whose argv the invariant
    /// CLAIMS to cover and no test actually drives — which is precisely the
    /// state round 12 shipped in, and precisely what this census exists to make
    /// impossible to ship again.
    const CLAUDE_ARGV_ROUND_TRIPS: [(&str, &str); 1] = [(
        "src/ui/screens/detail.rs",
        "a_session_id_survives_the_round_trip_in_both_wire_forms",
    )];

    /// **Every `claude` argv option site under `src/` is adjudicated** (21-37,
    /// D-21-74, T-21-37-01, T-21-37-04).
    ///
    /// Walks `src/`, reports every non-comment line spelling one of this
    /// parser's option tokens as a quoted literal, and requires each such file
    /// to appear in [`CLAUDE_ARGV_SITES`] with a matching count and a
    /// disposition — and each `Producer` to be driven through the parser by a
    /// named test.
    ///
    /// # Why the rubber-stamp guards are here
    ///
    /// A disposition table in which every row is an exclusion reports nothing
    /// while LOOKING like a control, and a reason field left empty converts a
    /// decision into an omission. So three properties of the TABLE itself are
    /// asserted, not reviewed: at least one row is a `Producer`; the known
    /// producer is `Producer` rather than `Excluded`; and every non-`Producer`
    /// row carries a non-empty reason (T-21-37-04).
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

        // --- The measured set ------------------------------------------------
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

        // --- Every measured file must be adjudicated -------------------------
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

        // --- Every adjudicated file must still exist and still match ---------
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

        // --- The table is not a rubber stamp (T-21-37-04) --------------------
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

        // --- Every Producer is driven through this parser by a named test ----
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

        // --- A named round trip must actually exist --------------------------
        // Named last, deliberately: a doc or a table pointing at a test that
        // does not exist is the WR-05 hazard, and it must be caught by a walk
        // rather than by a reader.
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
