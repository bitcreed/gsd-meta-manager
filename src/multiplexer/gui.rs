//! The GUI-terminal fallback chain (D-02, D-10): which emulator to open when no
//! multiplexer applies or the innermost one failed, and the spawn itself.

use crate::background::spawn_detached;
use crate::bounded_output::stdout_within;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// How long one probe may take.
const PROBE_LIMIT: Duration = Duration::from_secs(3);

/// The four facts the GUI choice is made from, gathered at the impure edge by
/// [`probe_terminals`] so that [`rank_gui`] can be a pure function over them.
///
/// Whether the user is inside a multiplexer is NOT a field here: that is the
/// backends' answer (`MultiplexerBackend::detect`), and it outranks all of
/// these (D-10).
pub struct TerminalProbes {
    /// `$TERMINAL`, already emptiness-filtered by the collector.
    pub terminal_env: Option<String>,
    /// `xdg-terminal-exec --print-id` resolved a terminal AND exited 0.
    pub xdg_terminal_exec_ok: bool,
    /// `x-terminal-emulator` exists on `PATH`.
    pub x_terminal_emulator_present: bool,
    /// The subset of the caller's fallback candidate list that exists, in the
    /// caller's order.
    pub fallback_present: Vec<String>,
}

/// Rank the GUI terminals. **Pure**: no I/O, no environment reads, no spawning.
///
/// # D-02 — the GUI order, with the reason each rank is where it is
///
/// 1. `$TERMINAL`, when non-empty.
/// 2. `xdg-terminal-exec` — the reference implementation of the freedesktop
///    Default Terminal Specification, i.e. the thing that actually knows which
///    terminal the desktop designates as default.
/// 3. `x-terminal-emulator` (Debian alternatives). **This ordering is
///    load-bearing:** on the machine the bug was reported from,
///    `/usr/bin/x-terminal-emulator` points at `gnome-terminal.wrapper` — i.e.
///    at exactly the wrong answer. Probed first, the reported bug would
///    persist.
/// 4. The caller's hardcoded fallback list, first present entry in list order.
///    Order-dependence is precisely how the reported bug happened, so this rank
///    is last.
pub fn rank_gui(probes: &TerminalProbes) -> Option<String> {
    probes
        .terminal_env
        .as_ref()
        .filter(|term| !term.is_empty())
        .cloned()
        .or_else(|| {
            probes
                .xdg_terminal_exec_ok
                .then(|| "xdg-terminal-exec".to_string())
        })
        .or_else(|| {
            probes
                .x_terminal_emulator_present
                .then(|| "x-terminal-emulator".to_string())
        })
        .or_else(|| probes.fallback_present.first().cloned())
}

/// Gather the facts [`rank_gui`] decides from. **The thin impure edge**: it
/// holds no ordering of its own, which is why the order is testable without it.
///
/// `xdg-terminal-exec --print-id` is BOTH the existence check and the
/// capability check: a missing binary cannot be started, and a present
/// binary that cannot resolve a terminal exits non-zero. Per D-02 `--print-id`
/// resolves the desktop's default-terminal association WITHOUT spawning a
/// terminal, which is what lets the launcher fall through — a bare `spawn()`
/// fails asynchronously, after which there is nothing left to fall through to.
/// It is run with no untrusted argument (T-W0D-06). A probe that does not answer
/// within [`PROBE_LIMIT`] counts as a no.
pub fn probe_terminals(fallback_candidates: &[&str]) -> TerminalProbes {
    let succeeds = |command: &mut Command| -> bool {
        stdout_within(command, PROBE_LIMIT).is_some_and(|output| output.status.success())
    };
    let on_path = |program: &str| succeeds(Command::new("which").arg(program));

    TerminalProbes {
        terminal_env: std::env::var("TERMINAL")
            .ok()
            .filter(|term| !term.is_empty()),
        xdg_terminal_exec_ok: succeeds(Command::new("xdg-terminal-exec").arg("--print-id")),
        x_terminal_emulator_present: on_path("x-terminal-emulator"),
        fallback_present: fallback_candidates
            .iter()
            .filter(|candidate| on_path(candidate))
            .map(|candidate| (*candidate).to_string())
            .collect(),
    }
}

/// Spawn the GUI terminal `term` with `args`, working directory `cwd`.
///
/// **ARGV ELEMENTS, every one of them** — the kernel hands them to `execve`
/// unparsed; they are NOT program fragments. The earlier construction handed a
/// program string to an interpreter through `-c`, so a quote in a session id or
/// a registered project path ran arbitrary code (CR-01). The INTERPRETER is
/// gone; a parser is not: `claude`'s own option parser reads this argv, and its
/// resume option takes an OPTIONAL value, so the id travels FUSED as one
/// element which binds it as that option's value instead of letting a leading
/// `-` make it an option of its own (CWE-88). See the resume argv builder's doc
/// in `ui::screens::detail` for the measurement that chose fusion over a `--`
/// separator.
///
/// The working directory travels through [`Command::current_dir`], never as a
/// `cd` written into a program string (T-W0D-03).
///
/// The terminal outlives the TUI and shares nothing with it. Its standard streams are
/// null, so what it prints does not land on the TUI's screen (the program inside it has
/// a terminal of its own). Its process group is its own, so neither a Ctrl-C nor the end
/// of the TUI's terminal reaches it. A detached thread waits for it, so one that ends
/// while the TUI runs leaves no zombie.
pub fn spawn_terminal(term: &str, args: &[String], cwd: &Path) -> std::io::Result<()> {
    let mut command = Command::new(term);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    // Without a thread the terminal still runs; the failure is in the log.
    let _ = spawn_detached("terminal", move || match child.wait() {
        Ok(status) if status.success() => {}
        Ok(status) => tracing::warn!(%status, "the GUI terminal ended with an error"),
        Err(e) => tracing::warn!(error = %e, "could not wait for the GUI terminal"),
    });
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Wait until `answer` is `Some`, for at most 20 s.
    fn within_limit<T>(what: &str, answer: impl Fn() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(answer) = answer() {
                return answer;
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_gui_terminal_is_detached_and_reaped() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Everything is read before the shell redirects anything of its own.
        let script = "in=$(readlink /proc/$$/fd/0); out=$(readlink /proc/$$/fd/1); \
                      err=$(readlink /proc/$$/fd/2); group=$(cut -d ' ' -f 5 /proc/$$/stat); \
                      printf '%s\\n' $$ \"$in\" \"$out\" \"$err\" \"$group\" > facts.new; \
                      mv facts.new facts";
        spawn_terminal("sh", &["-c".to_string(), script.to_string()], dir.path()).expect("sh");

        let facts = within_limit("the program did not run in the directory", || {
            std::fs::read_to_string(dir.path().join("facts")).ok()
        });
        let facts: Vec<&str> = facts.lines().collect();
        let pid = facts[0];
        assert_eq!(
            facts[1..],
            ["/dev/null", "/dev/null", "/dev/null", pid],
            "stdin, stdout, stderr and the process group"
        );
        let entry = Path::new("/proc").join(pid);
        within_limit("the ended program was never reaped", || {
            (!entry.exists()).then_some(())
        });
    }

    #[test]
    fn a_terminal_that_does_not_exist_is_an_error() {
        let err = spawn_terminal("/nonexistent/terminal", &[], Path::new("/")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}
