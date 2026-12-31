//! Which GUI terminal to open when no multiplexer applies or the innermost one failed, and the
//! spawn.

use crate::background::spawn_detached;
use crate::bounded_output::stdout_within;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const PROBE_LIMIT: Duration = Duration::from_secs(3);

/// Gathered by [`probe_terminals`] so [`rank_gui`] is pure. Multiplexer detection is not here: it
/// outranks all of these.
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

/// Pure. Order: `$TERMINAL`, `xdg-terminal-exec`, `x-terminal-emulator`, the fallback list.
/// `x-terminal-emulator` must not come earlier: it can point at the wrong one
/// (`gnome-terminal.wrapper`).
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

/// `xdg-terminal-exec --print-id` checks existence and capability without spawning, so the launch
/// can still fall through (a bare `spawn()` fails asynchronously). No untrusted argument; a probe
/// over [`PROBE_LIMIT`] is a no.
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

/// Every argument is a literal argv element, never program text (code injection); the resume id is
/// fused to its option so a leading `-` stays a value. Null stdio and an own process group let the
/// terminal outlive the TUI.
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
