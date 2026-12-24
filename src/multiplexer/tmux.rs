//! The tmux backend (MUX-03): detection on `$TMUX`, focus by exact pane tty,
//! and a new window through `tmux new-window`. Moved from `terminal_switch`
//! with behaviour unchanged.
//!
//! Focus is modeled on `claudectl`'s tmux switcher: list every pane on the
//! running tmux server, find the one whose `#{pane_tty}`, with its leading
//! "/dev/" stripped, EQUALS the session's TTY (exact equality, never a
//! substring match), then `select-window` + `select-pane` onto that pane.
//!
//! # Which terminal shows it
//!
//! Selecting a pane changes what its tmux session shows, not which session a
//! terminal shows. So when the pane is in another session than the user's
//! terminal, `switch-client` moves that terminal there first. The user's terminal
//! is the client whose active pane is the pane the TUI itself runs in: the TUI's
//! own `$TMUX_PANE`, looked up in `list-clients` of the TUI's own server.
//! `display-message -p '#{client_tty}'` is no substitute, because it answers with
//! a client of some other session when the pane's session has none. When no client
//! can be attributed this way, none is moved, and a pane whose session is attached
//! to no terminal at all is reported as such.
//!
//! # Which tmux server (debug session `herdr-session-focus-from-tmux`)
//!
//! Focus follows the SESSION, and the TUI may run outside tmux (inside herdr) or
//! on another tmux server. The focus environment therefore carries the session's
//! own `$TMUX` (`<socket>,<server pid>,<session index>`, see
//! [`super::plan_focus`]), and every focus-side tmux command is addressed with
//! `tmux -S <socket>` taken from it, so the server is the session's, not
//! whichever one the TUI's environment happens to name. The socket is used only
//! when it is an absolute path (`socket_of`); otherwise no `-S` is given and
//! tmux resolves its server as it always did. `open` (launch) is unchanged: it
//! targets the TUI's own tmux.
//!
//! The same primitive serves the reveal step ([`MultiplexerBackend::focus_tty`]):
//! once herdr has focused a pane, the pane of this tmux that SHOWS herdr's
//! client is selected, found by the client's tty.

use super::{
    Detection, EnvSnapshot, ExecArgv, FocusOutcome, MatchedBy, MultiplexerBackend, MuxError,
    PaneLocation, ReadMemo, CLI_LIMIT,
};
use crate::bounded_output::output_within;
use crate::session_detector::ClaudeSession;
use crate::text::{render_for_terminal, Rendered, Untrusted};
use std::path::Path;
use std::process::Command;

/// The socket path inside a `$TMUX` value: everything before the first comma,
/// which is how tmux itself reads `<socket>,<server pid>,<session index>`.
/// `None` unless it is an absolute path. **Pure.**
///
/// The value comes from another process's environment, so a relative path
/// (which would resolve against THIS process's working directory) and an empty
/// one are refused rather than handed to `tmux -S`.
pub(crate) fn socket_of(value: &str) -> Option<&str> {
    let socket = value.split(',').next()?;
    Path::new(socket).is_absolute().then_some(socket)
}

/// Remove exactly one leading `/dev/` from a TTY path, if present.
fn strip_dev_prefix(tty: &str) -> &str {
    tty.strip_prefix("/dev/").unwrap_or(tty)
}

/// Does a tmux pane's `#{pane_tty}` belong to the session with `session_tty`?
///
/// tmux prints `#{pane_tty}` as "/dev/pts/N"; the session detector stores
/// "pts/N". Both sides have one leading "/dev/" stripped and then must be
/// EXACTLY equal — no prefix, suffix or substring relation counts. A substring
/// test would let a session on "pts/1" focus the pane on "/dev/pts/12" (or
/// "/dev/pts/10", "/dev/pts/100"), sending the operator's keystrokes to an
/// unrelated session. An empty session TTY matches nothing (T-LR8-01).
fn pane_tty_matches(pane_tty: &str, session_tty: &str) -> bool {
    let session = strip_dev_prefix(session_tty);
    if session.is_empty() {
        return false;
    }
    strip_dev_prefix(pane_tty) == session
}

/// What [`TmuxBackend::list_panes`] asks for, one line per pane. The readable target
/// comes last, because a session name can contain spaces.
const PANE_FORMAT: &str = "#{pane_tty} #{pane_id} #{session_id} #{session_attached} \
                           #{session_name}:#{window_index}.#{pane_index}";

/// Is `id` a tmux pane id: `%` and digits? Only such a value is used as a target.
fn is_pane_id(id: &str) -> bool {
    id.strip_prefix('%')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// One pane of a [`PANE_FORMAT`] listing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pane {
    /// `%<n>`. Every tmux command is addressed with it: a target built from names is
    /// ambiguous, because a session name can contain `:` and `.`.
    id: String,
    /// The id of its session, `$<n>`.
    session: String,
    /// Whether some terminal shows its session.
    attached: bool,
    /// `session:window.pane`, for the reader only.
    target: String,
}

impl Pane {
    /// The name of its session as shown to the user.
    fn session_name(&self) -> Rendered {
        let name = self.target.rsplit_once(':');
        render_for_terminal(name.map_or(self.target.as_str(), |(name, _)| name))
    }
}

/// The first pane of the listing, in tmux's own order, whose tty matches ANY of
/// `ttys` ([`pane_tty_matches`]). The order is the listing's, never the order of
/// `ttys`, so the pick is deterministic for a given tmux state. Lines without all
/// the fields are skipped.
fn find_pane_target(listing: &str, ttys: &[String]) -> Option<Pane> {
    listing.lines().find_map(|line| {
        let mut fields = line.splitn(5, ' ');
        let (tty, id) = (fields.next()?, fields.next()?);
        let (session, attached) = (fields.next()?, fields.next()?);
        let target = fields.next()?;
        let found = is_pane_id(id) && ttys.iter().any(|wanted| pane_tty_matches(tty, wanted));
        found.then(|| Pane {
            id: id.to_string(),
            session: session.to_string(),
            attached: attached != "0",
            target: target.to_string(),
        })
    })
}

/// What `list-clients` is asked for: when the client was last used, the active pane
/// and the id of the session it shows, and its terminal.
const CLIENT_FORMAT: &str = "#{client_activity} #{pane_id} #{session_id} #{client_tty}";

/// One client of a [`CLIENT_FORMAT`] listing: a terminal that shows a tmux session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Client {
    tty: String,
    /// The id of the session it shows, `$<n>`.
    session: String,
}

/// The client whose active pane is `pane`, the most recently used one of several.
/// Lines without all the fields or without a terminal are skipped.
fn find_client(listing: &str, pane: &str) -> Option<Client> {
    let client = |line: &str| {
        let mut fields = line.splitn(4, ' ');
        let activity: u64 = fields.next()?.parse().ok()?;
        let (shown, session, tty) = (fields.next()?, fields.next()?, fields.next()?);
        (shown == pane && !tty.is_empty()).then(|| {
            let (tty, session) = (tty.to_string(), session.to_string());
            (activity, Client { tty, session })
        })
    };
    let clients = listing.lines().filter_map(client);
    clients.max_by_key(|(at, _)| *at).map(|(_, client)| client)
}

/// The tmux backend.
pub struct TmuxBackend {
    /// The CLI program focus runs. The registry entry uses `"tmux"`; a test
    /// points it at a fixture script. Fixed per instance, never read from the
    /// environment.
    program: &'static str,
}

/// The registry entry for tmux.
pub static TMUX: TmuxBackend = TmuxBackend { program: "tmux" };

impl TmuxBackend {
    /// A backend that runs `program` instead of `tmux`: a fixture script
    /// (unix-only, like every fixture-script test).
    #[cfg(all(test, unix))]
    pub(crate) fn with_program(program: &'static str) -> Self {
        Self { program }
    }

    /// The command that opens `argv` as a new window in `cwd` on the TUI's own server.
    ///
    /// tmux reads two things in its arguments itself, so neither may reach it as given:
    ///
    /// * The value of `-c` is a format: `#{...}`, `#S` or `#(...)` in the name of a
    ///   directory would be expanded, and doubling the `#` does not protect every one of
    ///   them. Without `-c`, the window starts in the working directory of the calling
    ///   process, so the tmux process itself starts in `cwd`, with `PWD` set to the path
    ///   as spelled, which keeps a path through a symlink as it is.
    /// * An argument that ends in `;` ends a tmux command, in every position. tmux takes
    ///   a final `\;` for a plain `;`.
    ///
    /// No `--` before the program vector: the first element is a non-option word, which is
    /// where tmux's parser already stops. No `-d` either: the user is inside tmux and wants
    /// to land in the new window.
    fn new_window_command(&self, cwd: &Path, argv: &ExecArgv) -> Command {
        let mut command = Command::new(self.program);
        command.arg("new-window");
        command.args(
            argv.as_slice()
                .iter()
                .map(|arg| match arg.strip_suffix(';') {
                    Some(rest) => format!("{rest}\\;"),
                    None => arg.clone(),
                }),
        );
        command.current_dir(cwd).env("PWD", cwd);
        command
    }

    /// A focus-side tmux command, addressed to the server named by `env`'s
    /// `$TMUX` when that carries an absolute socket path (`socket_of`).
    fn focus_command(&self, env: &EnvSnapshot) -> Command {
        let mut command = Command::new(self.program);
        if let Some(socket) = env.get("TMUX").and_then(socket_of) {
            command.arg("-S").arg(socket);
        }
        command
    }

    /// Run one focus-side tmux command within [`CLI_LIMIT`] and return its stdout. An
    /// error, a time-out included, is a [`MuxError::Failed`] that names the verb.
    fn run(&self, env: &EnvSnapshot, args: &[&str]) -> Result<String, MuxError> {
        let verb = args.first().copied().unwrap_or_default();
        let mut command = self.focus_command(env);
        command.args(args);
        let output = output_within(&mut command, CLI_LIMIT)
            .map_err(|e| MuxError::Failed(format!("tmux {verb} failed: {e}")))?;

        if !output.status.success() {
            return Err(MuxError::Failed(format!(
                "tmux {verb} exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// `tmux list-panes -a` as [`PANE_FORMAT`] lines, asked once per `memo`.
    fn list_panes(&self, env: &EnvSnapshot, memo: &ReadMemo) -> Result<String, MuxError> {
        let args = ["list-panes", "-a", "-F", PANE_FORMAT];
        let socket = env.get("TMUX").and_then(socket_of);
        memo.read(self.name(), socket, &args, || self.run(env, &args))
    }

    /// Find the pane whose tty is the session's. Every reason string is byte-identical
    /// to the one `switch_to_session` produced.
    fn session_pane(
        &self,
        env: &EnvSnapshot,
        session: &ClaudeSession,
        memo: &ReadMemo,
    ) -> Result<Pane, MuxError> {
        let tty = session
            .tty
            .as_ref()
            .ok_or_else(|| MuxError::NotFound("Session has no TTY recorded".to_string()))?;
        let listing = self.list_panes(env, memo)?;
        find_pane_target(&listing, std::slice::from_ref(tty)).ok_or_else(|| {
            MuxError::NotFound(format!(
                "TTY {tty} not found in any tmux pane (session may have exited)"
            ))
        })
    }

    /// Find the pane that shows one of `ttys`.
    fn tty_pane(
        &self,
        env: &EnvSnapshot,
        ttys: &[String],
        memo: &ReadMemo,
    ) -> Result<Pane, MuxError> {
        let listing = self.list_panes(env, memo)?;
        find_pane_target(&listing, ttys)
            .ok_or_else(|| MuxError::NotFound("no tmux pane shows that terminal".to_string()))
    }

    /// The client that is the user's own terminal: the one that shows the pane the TUI
    /// runs in, if that is a pane of the server `env` names. `viewer` is the TUI's own
    /// environment. Its `$TMUX_PANE` is only compared, never passed to tmux. An error
    /// means that tmux could not be asked.
    fn viewers_client(
        &self,
        env: &EnvSnapshot,
        viewer: &EnvSnapshot,
    ) -> Result<Option<Client>, MuxError> {
        let pane = viewer.get("TMUX_PANE").filter(|id| is_pane_id(id));
        let server = viewer.get("TMUX").and_then(socket_of);
        let (Some(pane), Some(server)) = (pane, server) else {
            return Ok(None);
        };
        if env.get("TMUX").and_then(socket_of) != Some(server) {
            return Ok(None);
        }
        let listing = self.run(env, &["list-clients", "-F", CLIENT_FORMAT])?;
        Ok(find_client(&listing, pane))
    }

    /// Show `pane` to the user: move the user's terminal to its session when it shows
    /// another one, then select the window and the pane (see the module docs).
    ///
    /// A window that cannot be selected is an error, because nothing was focused then.
    /// Everything else that falls short is the note of a success.
    fn show(
        &self,
        env: &EnvSnapshot,
        viewer: &EnvSnapshot,
        pane: &Pane,
    ) -> Result<FocusOutcome, MuxError> {
        let mut notes: Vec<String> = Vec::new();
        match self.viewers_client(env, viewer) {
            Ok(Some(client)) if client.session != pane.session => {
                let switch = ["switch-client", "-c", &client.tty, "-t", &pane.id];
                if let Err(e) = self.run(env, &switch) {
                    tracing::warn!(reason = %e, "could not move the user's tmux client");
                    notes.push(format!(
                        "could not move this terminal to the tmux session {}",
                        pane.session_name()
                    ));
                }
            }
            Ok(None) if !pane.attached => notes.push(format!(
                "the tmux session {} is shown in no terminal",
                pane.session_name()
            )),
            Err(e) => {
                tracing::warn!(reason = %e, "could not list the tmux clients");
                notes.push(format!(
                    "could not check whether this terminal shows the tmux session {}",
                    pane.session_name()
                ));
            }
            _ => {}
        }
        self.run(env, &["select-window", "-t", &pane.id])?;
        if let Err(e) = self.run(env, &["select-pane", "-t", &pane.id]) {
            tracing::warn!(reason = %e, "could not select the tmux pane");
            notes.push("window selected, not the pane".to_string());
        }
        Ok(FocusOutcome {
            by: MatchedBy::Tty,
            partial: (!notes.is_empty()).then(|| notes.join("; ")),
        })
    }
}

impl MultiplexerBackend for TmuxBackend {
    fn name(&self) -> &'static str {
        "tmux"
    }

    /// Inside when `$TMUX` is present with ANY value, exactly the old
    /// `in_tmux()`: a set-but-empty value counts, so behaviour is unchanged
    /// (SC2) [inferred]. tmux is reachable whenever it is inside.
    fn detect(&self, env: &EnvSnapshot) -> Option<Detection> {
        env.get("TMUX").map(|_| Detection {
            inside: true,
            reachable: Ok(()),
        })
    }

    /// The tmux server's comm: `tmux: server` on Linux, plain `tmux` where the
    /// process title is not rewritten. Exact equality. A `tmux: client` is never
    /// a pane's ancestor, so it must not count (research P8).
    fn is_server_comm(&self, comm: &str) -> bool {
        comm == "tmux: server" || comm == "tmux"
    }

    /// Find the tmux pane whose tty is the session's, and select nothing: the
    /// join [`TmuxBackend::focus`] runs. The server is the one `env`'s `$TMUX`
    /// names (see the module docs).
    fn locate_session(
        &self,
        env: &EnvSnapshot,
        session: &ClaudeSession,
        memo: &ReadMemo,
    ) -> Result<PaneLocation, MuxError> {
        let pane = self.session_pane(env, session, memo)?;
        Ok(PaneLocation {
            backend: self.name(),
            target: Untrusted::from_untrusted_source(pane.target),
            by: MatchedBy::Tty,
        })
    }

    /// Show the pane of the given Claude session to the user: locate it, then
    /// [`TmuxBackend::show`] it. Detection already gated on `$TMUX`, so there is no
    /// `in_tmux` check here.
    fn focus(
        &self,
        env: &EnvSnapshot,
        viewer: &EnvSnapshot,
        session: &ClaudeSession,
    ) -> Result<FocusOutcome, MuxError> {
        let pane = self.session_pane(env, session, &ReadMemo::default())?;
        self.show(env, viewer, &pane)
    }

    /// Find the pane that shows one of `ttys` and select nothing: the lookup
    /// [`TmuxBackend::focus_tty`] runs. Same exact-tty rule as
    /// [`TmuxBackend::locate_session`].
    fn locate_tty(
        &self,
        env: &EnvSnapshot,
        ttys: &[String],
        memo: &ReadMemo,
    ) -> Result<Untrusted, MuxError> {
        let pane = self.tty_pane(env, ttys, memo)?;
        Ok(Untrusted::from_untrusted_source(pane.target))
    }

    /// Show the pane that shows one of `ttys`: the reveal of a client that
    /// another multiplexer's server is displayed through.
    fn focus_tty(
        &self,
        env: &EnvSnapshot,
        viewer: &EnvSnapshot,
        ttys: &[String],
    ) -> Result<FocusOutcome, MuxError> {
        let pane = self.tty_pane(env, ttys, &ReadMemo::default())?;
        self.show(env, viewer, &pane)
    }

    /// Open `argv` as a new window on the running tmux server, in `cwd`.
    ///
    /// The fail-closed direct-exec refusals are on [`ExecArgv`], so by the time
    /// this runs the vector is already known to be exec-direct. The working
    /// directory is the one of the tmux process itself, never a `cd` written into a
    /// program string (T-W0D-03) and never a tmux argument
    /// ([`TmuxBackend::new_window_command`]), the same as the GUI path's `current_dir`.
    fn open(&self, _env: &EnvSnapshot, cwd: &Path, argv: &ExecArgv) -> Result<(), MuxError> {
        let mut command = self.new_window_command(cwd, argv);
        let output = output_within(&mut command, CLI_LIMIT)
            .map_err(|e| MuxError::Failed(format!("tmux new-window failed: {e}")))?;

        if !output.status.success() {
            return Err(MuxError::Failed(format!(
                "tmux new-window exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The reported pane-misfocus bug, pinned** (T-LR8-01). tmux prints
    /// `#{pane_tty}` as "/dev/pts/N"; the detector stores "pts/N". A substring
    /// test lets a session on pts/1 match the pane on /dev/pts/12.
    #[test]
    fn pane_tty_match_is_exact_not_substring() {
        assert!(
            !pane_tty_matches("/dev/pts/12", "pts/1"),
            "session TTY pts/1 matched the pane on /dev/pts/12: Tab-switch would \
             focus an unrelated pane and send the operator's keystrokes there"
        );
        assert!(
            pane_tty_matches("/dev/pts/1", "pts/1"),
            "session TTY pts/1 did not match its own pane /dev/pts/1: Tab-switch \
             would report the session as gone instead of focusing it"
        );
    }

    /// The readable target of the pane the parser picks.
    fn target_of(listing: &str, ttys: &[&str]) -> Option<String> {
        let ttys: Vec<String> = ttys.iter().map(|tty| (*tty).to_string()).collect();
        find_pane_target(listing, &ttys).map(|pane| pane.target)
    }

    /// **The end-to-end shape of the bug**: the longer TTY is listed FIRST, so
    /// the old first-substring-hit rule returned the wrong target.
    #[test]
    fn pane_tty_find_target_skips_a_longer_tty_listed_first() {
        let listing = "/dev/pts/12 %3 $1 1 work:1.0\n/dev/pts/1 %7 $0 1 main:0.0\n";
        assert_eq!(
            find_pane_target(listing, &["pts/1".to_string()]),
            Some(Pane {
                id: "%7".to_string(),
                session: "$0".to_string(),
                attached: true,
                target: "main:0.0".to_string(),
            }),
            "with /dev/pts/12 listed before /dev/pts/1, the session on pts/1 must \
             focus main:0.0; any other target misfocuses the operator's input"
        );
        assert_eq!(
            target_of("/dev/pts/12 %3 $1 1 work:1.0\n", &["pts/1"]),
            None,
            "only /dev/pts/12 is listed, so pts/1 must find no pane (and reach the \
             not-found error) instead of focusing the unrelated work:1.0 pane"
        );
    }

    /// **The exact-match contract, row by row** (T-LR8-01, T-LR8-02). Only
    /// equality after one "/dev/" strip on each side counts.
    #[test]
    fn pane_tty_match_edge_cases() {
        let rows: Vec<(&str, &str, &str, bool)> = vec![
            ("tmux form vs detector form", "/dev/pts/1", "pts/1", true),
            ("a pane printed without /dev/", "pts/1", "pts/1", true),
            (
                "a session side carrying /dev/ is normalized",
                "/dev/pts/1",
                "/dev/pts/1",
                true,
            ),
            ("a non-pts console TTY", "/dev/tty1", "tty1", true),
            ("pts/10 is not pts/1", "/dev/pts/10", "pts/1", false),
            ("pts/100 is not pts/1", "/dev/pts/100", "pts/1", false),
            ("tty10 is not tty1", "/dev/tty10", "tty1", false),
            ("a suffix only is not a match", "/dev/pts/1", "ts/1", false),
            (
                "a longer session TTY is not a match",
                "/dev/pts/1",
                "pts/12",
                false,
            ),
            (
                "an empty session TTY matches nothing",
                "/dev/pts/1",
                "",
                false,
            ),
            ("empty against empty is not a match", "", "", false),
            (
                "a bare /dev/ on both sides is empty",
                "/dev/",
                "/dev/",
                false,
            ),
        ];

        for (label, pane_tty, session_tty, expected) in rows {
            assert_eq!(
                pane_tty_matches(pane_tty, session_tty),
                expected,
                "pane_tty_matches({pane_tty:?}, {session_tty:?}) wrong for the case: \
                 {label}. A false match focuses an unrelated pane"
            );
        }
    }

    /// **`list-panes` line parsing** around the exact-match predicate.
    #[test]
    fn pane_tty_find_target_parsing_edge_cases() {
        let rows: Vec<(&str, &str, &str, Option<&str>)> = vec![
            (
                "a target containing spaces, a colon and a dot is kept whole",
                "/dev/pts/1 %1 $0 1 my v1.2: session:0.1\n",
                "pts/1",
                Some("my v1.2: session:0.1"),
            ),
            (
                "a line without a target is skipped",
                "/dev/pts/1\n/dev/pts/1 %1 $0 1\n/dev/pts/1 %1 $0 1 main:0.0\n",
                "pts/1",
                Some("main:0.0"),
            ),
            (
                "a line whose pane id is none is skipped",
                "/dev/pts/1 -x $0 1 a:0.0\n/dev/pts/1 % $0 1 b:0.0\n/dev/pts/1 %2 $0 1 c:0.0\n",
                "pts/1",
                Some("c:0.0"),
            ),
            ("empty list-panes output finds nothing", "", "pts/1", None),
            (
                "an empty session TTY focuses no pane",
                "/dev/pts/3 %1 $0 1 a:0.0\n/dev/pts/4 %2 $1 1 b:0.0\n",
                "",
                None,
            ),
        ];

        for (label, stdout, session_tty, expected) in rows {
            assert_eq!(
                target_of(stdout, &[session_tty]).as_deref(),
                expected,
                "find_pane_target wrong for the case: {label}"
            );
        }
    }

    // ---- which server, and revealing a client's terminal ------------------

    /// `$TMUX` is `<socket>,<server pid>,<session index>`; only an absolute
    /// socket is believed (it comes from another process's environment).
    #[test]
    fn the_tmux_socket_is_the_absolute_path_before_the_first_comma() {
        let rows: Vec<(&str, &str, Option<&str>)> = vec![
            (
                "the measured value",
                "/tmp/tmux-1000/default,3628116,0",
                Some("/tmp/tmux-1000/default"),
            ),
            (
                "no suffix",
                "/tmp/tmux-1000/default",
                Some("/tmp/tmux-1000/default"),
            ),
            (
                "a path with spaces",
                "/tmp/a b/sock,1,0",
                Some("/tmp/a b/sock"),
            ),
            ("relative", "tmp/tmux-1000/default,1,0", None),
            ("dot-relative", "./sock,1,0", None),
            ("empty", "", None),
            ("only the suffix", ",1,0", None),
        ];
        for (label, value, expected) in rows {
            assert_eq!(socket_of(value), expected, "{label}: {value:?}");
        }
    }

    #[test]
    fn the_first_pane_in_listing_order_wins_across_several_ttys() {
        let listing =
            "/dev/pts/8 %1 $0 1 0:0.1\n/dev/pts/9 %2 $0 1 0:1.0\n/dev/pts/13 %3 $0 1 0:0.0\n";
        assert_eq!(
            target_of(listing, &["pts/13", "pts/9"]).as_deref(),
            Some("0:1.0"),
            "the listing's order decides, not the order of the candidates"
        );
        assert_eq!(
            target_of(listing, &["pts/1"]),
            None,
            "pts/1 is not pts/13 (exact match, never a prefix)"
        );
        assert_eq!(target_of(listing, &[]), None);
        assert_eq!(
            target_of(listing, &[""]),
            None,
            "an empty tty matches nothing"
        );
        assert_eq!(target_of("", &["pts/13"]), None);
    }

    #[test]
    fn one_client_listing_line_is_parsed_or_skipped() {
        let rows = [
            (
                "the one",
                "7 %1 $0 /dev/pts/2\n",
                Some(("/dev/pts/2", "$0")),
            ),
            ("another pane", "7 %11 $0 /dev/pts/2\n", None),
            (
                "two on one pane, the most recently used wins",
                "7 %1 $0 /dev/pts/2\n9 %1 $1 /dev/pts/3\n8 %1 $0 /dev/pts/4\n",
                Some(("/dev/pts/3", "$1")),
            ),
            (
                "short lines and an unreadable time are skipped",
                "7\n7 %1\n7 %1 $0\nx %1 $0 /dev/pts/5\n7 %1 $0 /dev/pts/2\n",
                Some(("/dev/pts/2", "$0")),
            ),
            (
                "an empty terminal is skipped, however recent",
                "9 %1 $0 \n7 %1 $0 /dev/pts/2\n",
                Some(("/dev/pts/2", "$0")),
            ),
            ("nothing", "", None),
        ];
        for (label, listing, expected) in rows {
            let found = find_client(listing, "%1");
            let found = found.as_ref().map(|c| (c.tty.as_str(), c.session.as_str()));
            assert_eq!(found, expected, "{label}");
        }
    }

    #[test]
    fn the_session_of_a_pane_is_read_with_any_name() {
        for (line, session, attached, name) in [
            ("pts/1 %1 $4 0 a: b.c:0.1", "$4", false, "a: b.c"),
            ("pts/1 %1 $5 2 main:10.0", "$5", true, "main"),
        ] {
            let pane = find_pane_target(line, &["pts/1".to_string()]).expect(line);
            assert_eq!(pane.session, session);
            assert_eq!(pane.attached, attached);
            assert_eq!(pane.session_name().to_string(), name);
        }
    }

    #[cfg(unix)]
    mod cli {
        use super::*;
        use crate::multiplexer::fixtures::{
            claude, tmux_call, World, LIST_PANES_ARGS, TMUX_SOCKET,
        };

        const LISTING: &str = "/dev/pts/8 0:0.1\n/dev/pts/13 0:0.0\n";

        fn tmux_env(value: &str) -> EnvSnapshot {
            EnvSnapshot::from_pairs(&[("TMUX", value)])
        }

        #[test]
        fn focus_addresses_the_server_the_environment_names() {
            let world = World::new("", LISTING);
            let outcome = world
                .tmux
                .focus(
                    &tmux_env("/tmp/tmux-1000/work,4000001,0"),
                    &EnvSnapshot::default(),
                    &claude(1, None, Some("pts/13")),
                )
                .unwrap();
            assert_eq!(outcome.by, MatchedBy::Tty);
            assert_eq!(
                world.calls(),
                vec![
                    tmux_call(Some("/tmp/tmux-1000/work"), LIST_PANES_ARGS),
                    tmux_call(Some("/tmp/tmux-1000/work"), "select-window -t %2"),
                    tmux_call(Some("/tmp/tmux-1000/work"), "select-pane -t %2"),
                ],
                "-S comes from the environment's $TMUX, so the session's server is the one asked"
            );
        }

        #[test]
        fn focus_without_an_absolute_socket_addresses_no_server_at_all() {
            for value in ["relative/sock,1,0", ""] {
                let world = World::new("", LISTING);
                world
                    .tmux
                    .focus(
                        &tmux_env(value),
                        &EnvSnapshot::default(),
                        &claude(1, None, Some("pts/13")),
                    )
                    .unwrap();
                assert_eq!(
                    world.calls()[0],
                    tmux_call(None, LIST_PANES_ARGS),
                    "TMUX={value:?} names no absolute socket: no -S, tmux resolves its server as ever"
                );
            }
            let world = World::new("", LISTING);
            world
                .tmux
                .focus(
                    &EnvSnapshot::default(),
                    &EnvSnapshot::default(),
                    &claude(1, None, Some("pts/13")),
                )
                .unwrap();
            assert_eq!(world.calls()[0], tmux_call(None, LIST_PANES_ARGS));
        }

        /// The wording the tmux-only days had, byte for byte, and no select step.
        #[test]
        fn focus_keeps_its_failure_texts_and_selects_nothing_when_nothing_matched() {
            let world = World::new("", LISTING);
            let err = world
                .tmux
                .focus(
                    &tmux_env(&format!("{TMUX_SOCKET},1,0")),
                    &EnvSnapshot::default(),
                    &claude(1, None, Some("pts/3")),
                )
                .unwrap_err();
            assert_eq!(
                err,
                MuxError::NotFound(
                    "TTY pts/3 not found in any tmux pane (session may have exited)".to_string()
                )
            );
            assert_eq!(
                world.calls().len(),
                1,
                "list-panes only: {:?}",
                world.calls()
            );

            let no_tty = world
                .tmux
                .focus(
                    &EnvSnapshot::default(),
                    &EnvSnapshot::default(),
                    &claude(1, None, None),
                )
                .unwrap_err();
            assert_eq!(
                no_tty,
                MuxError::NotFound("Session has no TTY recorded".to_string())
            );
            assert_eq!(world.calls().len(), 1, "no tty: tmux is not even asked");
        }

        #[test]
        fn a_missing_tmux_program_is_a_failed_not_a_panic() {
            let backend = TmuxBackend::with_program("/nonexistent/tmux");
            let err = backend
                .focus(
                    &EnvSnapshot::default(),
                    &EnvSnapshot::default(),
                    &claude(1, None, Some("pts/3")),
                )
                .unwrap_err();
            assert!(
                matches!(&err, MuxError::Failed(m) if m.starts_with("tmux list-panes failed: ")),
                "{err:?}"
            );
        }

        #[test]
        fn the_reveal_selects_the_first_pane_showing_one_of_the_ttys() {
            let world = World::new("", LISTING);
            let env = tmux_env(&format!("{TMUX_SOCKET},3628116,0"));
            let ttys = vec!["pts/20".to_string(), "pts/13".to_string()];
            let outcome = world
                .tmux
                .focus_tty(&env, &EnvSnapshot::default(), &ttys)
                .unwrap();
            assert_eq!(outcome.by, MatchedBy::Tty);
            assert_eq!(
                world.calls(),
                vec![
                    tmux_call(Some(TMUX_SOCKET), LIST_PANES_ARGS),
                    tmux_call(Some(TMUX_SOCKET), "select-window -t %2"),
                    tmux_call(Some(TMUX_SOCKET), "select-pane -t %2"),
                ]
            );
        }

        #[test]
        fn the_reveal_of_a_terminal_in_no_pane_is_not_found_and_selects_nothing() {
            let world = World::new("", LISTING);
            let err = world
                .tmux
                .focus_tty(
                    &EnvSnapshot::default(),
                    &EnvSnapshot::default(),
                    &["pts/99".to_string()],
                )
                .unwrap_err();
            assert!(matches!(err, MuxError::NotFound(_)), "{err:?}");
            assert_eq!(world.calls().len(), 1, "{:?}", world.calls());
        }
    }

    #[test]
    fn a_new_window_gets_its_directory_from_the_calling_process() {
        use std::ffi::OsStr;
        let argv = ["env", "claude", "a;", "b\\;", ";", "a;b", "#{x} %H", ""];
        let argv = ExecArgv::new(argv.map(str::to_string).to_vec()).unwrap();
        for dir in [
            "/work/a#{session_name}b",
            "/work/#(id)",
            "/work/%H;",
            "/work/#[x]",
        ] {
            let command = TMUX.new_window_command(Path::new(dir), &argv);
            assert_eq!(command.get_program(), "tmux");
            assert_eq!(command.get_current_dir(), Some(Path::new(dir)));
            assert_eq!(
                command.get_envs().collect::<Vec<_>>(),
                [(OsStr::new("PWD"), Some(OsStr::new(dir)))]
            );
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                [
                    "new-window",
                    "env",
                    "claude",
                    "a\\;",
                    "b\\\\;",
                    "\\;",
                    "a;b",
                    "#{x} %H",
                    ""
                ],
                "the directory is no argument, and only a final `;` is escaped"
            );
        }
    }

    /// **The direct-exec boundary against a LIVE tmux**, on a private socket.
    ///
    /// `#[ignore]`d because CI has no tmux. It exists so the measurement that
    /// D-03 rests on is RE-RUNNABLE rather than a fact recorded once in a plan:
    /// elements that carry a `;` (a final one too), a format and a `$HOME` must
    /// arrive literally, with no word splitting, no expansion and no execution, and
    /// the window must open in the directory whatever its name holds.
    ///
    /// Run with: `cargo test --lib multiplexer::tmux -- --ignored --nocapture`
    #[test]
    #[ignore = "requires a live tmux server; CI has none"]
    fn the_tmux_direct_exec_boundary_holds_against_a_live_server() {
        let socket = format!("gsd-mm-probe-{}", std::process::id());
        let payload = "--resume=--version;whoami $HOME #{session_name};";

        // Kill the server on EVERY exit path, including a panicking assert.
        struct Server(String);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = Command::new("tmux")
                    .args(["-L", &self.0, "kill-server"])
                    .output();
            }
        }

        let started = Command::new("tmux")
            .args([
                "-L",
                &socket,
                "new-session",
                "-d",
                "-s",
                "probe",
                "-x",
                "200",
                "-y",
                "50",
            ])
            .output();
        let Ok(started) = started else {
            eprintln!("tmux not runnable; skipping");
            return;
        };
        assert!(started.status.success(), "could not start the probe server");
        let _guard = Server(socket.clone());

        let asked = Command::new("tmux")
            .args(["-L", &socket, "display-message", "-p", "#{socket_path}"])
            .output()
            .expect("display-message runs");
        let server = String::from_utf8_lossy(&asked.stdout).trim().to_string();
        assert!(socket_of(&server).is_some(), "no socket path: {server:?}");

        // The verdict is read off the FILESYSTEM rather than off the pane: a
        // pane whose program has exited is reaped, and capture-pane's timing is
        // not a property this test is trying to measure. `touch` creating a
        // file whose name IS the payload, in the directory the window opened in, is
        // a deterministic, race-free witness for both.
        let scratch = tempfile::tempdir().expect("scratch");
        let probe_dir = scratch.path().join("a#{session_name}b #S #(id) %H;");
        std::fs::create_dir_all(&probe_dir).expect("probe dir");
        let expected = probe_dir.join(payload);

        // The vector under test: >= 2 elements, head is a literal that does not
        // begin with `-`.
        let program = ["env", "touch", "--", payload].map(str::to_string);
        let program = ExecArgv::new(program.to_vec()).expect("a valid vector");
        let run = TMUX
            .new_window_command(&probe_dir, &program)
            .env("TMUX", format!("{server},0,0"))
            .env_remove("TMUX_PANE")
            .output()
            .expect("new-window runs");
        assert!(
            run.status.success(),
            "new-window failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );

        let mut arrived = false;
        for _ in 0..50 {
            if expected.exists() {
                arrived = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let siblings: Vec<String> = std::fs::read_dir(&probe_dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();

        assert!(
            arrived,
            "the payload did not arrive LITERALLY: no file named {payload:?} \
             was created. tmux either split it on the space, expanded $HOME, or \
             ran the `;`, or opened the window elsewhere. \
             What the directory does contain: {siblings:?}"
        );
    }
}
