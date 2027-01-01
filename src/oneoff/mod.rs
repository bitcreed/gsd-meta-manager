//! One-off sandboxed task dispatch (quick task 261103-f5y).
//!
//! A one-off is ONE headless agent session that runs `/gsd-quick <task>` or
//! `/gsd-fast <task>` on a registered project, in a private clone, inside the
//! launcher's sandbox, and reports back through the strict `taskctl report` CLI.
//! The facts this module is built on:
//!
//! 1. **No driver (C-01).** One session whose prompt is the GSD command plus the
//!    reporting instruction ([`prompt`]); no DIRECTION.md, LOG.md, master prompt, gap
//!    rules or hook gate. The caps are a wall clock and the agent's own spend ceiling.
//! 2. **Launcher pieces, composed here (C-02).** The sandbox argv builders, the host
//!    probe, the token, the config seeding, egress, the process seam, stop and push
//!    are reused from `crate::launcher`; `launcher::run::launch` is never called (it is
//!    bound to the driver's run store).
//! 3. **One runtime seam (C-03, C-10).** Every agent-specific fact (argv, env, config
//!    seeding, credential, egress upstream, stream parsing, capability flags, models)
//!    lives in [`runtime`]. Every other file here is runtime-neutral, which
//!    `tests/oneoff_runtime_seam_guard.rs` enforces.
//! 4. **Synchronous std threads, every spawn through `launcher::process` (C-04).**
//!
//! # The trust split
//!
//! The agent writes exactly two things: its clone (`<run-dir>/work`) and
//! `<run-dir>/report/report.json`. The host writes `run.json`, `stream.jsonl` and
//! `launch.log`, none of which is mounted into the sandbox. The host never trusts
//! `report.json`: it reads it capped, refuses a symlink and re-validates it with the
//! CLI's own validator ([`report::read_validated`]). The commit range, the commit
//! count and the SUMMARY path are derived on the host from git, never from the report.
//!
//! The operator writes only `<run-dir>/inbox/` (0700, host-only, never mounted); the
//! host writes `injections.jsonl`, the record of every message it delivered or refused.
//! The agent reads its prompt and every injected message as stream-json lines on its
//! stdin ([`session`], [`inbox`]).

use serde::{Deserialize, Serialize};

pub mod backlog;
pub mod cancel;
pub mod inbox;
pub mod merge;
pub mod prompt;
pub mod report;
pub mod resume;
pub mod runtime;
pub mod session;
pub mod store;
pub mod stream;
pub mod todos;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod hooks;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod land;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod launch;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod lfs;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod occupants;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod recycle;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod removal;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod removal_proof;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod resolve;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) mod testing;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unshown;

/// The environment variable that names the report directory inside the sandbox.
pub const REPORT_DIR_ENV: &str = "GSDMM_ONEOFF_REPORT_DIR";
/// The agent's report, inside [`REPORT_SUBDIR`].
pub const REPORT_FILE: &str = "report.json";
/// The host's record of the run.
pub const RUN_FILE: &str = "run.json";
/// The agent's raw stream-json output, as the redacting capture pump wrote it.
pub const STREAM_FILE: &str = "stream.jsonl";
/// The detached daemon's own stdout and stderr.
pub const LAUNCH_LOG: &str = "launch.log";
/// The private clone the agent works in.
pub const WORK_DIR: &str = "work";
/// What a name ends with while the clone, run folder or branch it stands for is set aside,
/// so that it can be proved before it is deleted.
pub(crate) const ASIDE_SUFFIX: &str = ".aside";
/// The name a clone has while it is set aside.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const ASIDE_DIR: &str = "work.aside";
/// The one directory of the run dir the sandbox may write besides the clone.
pub const REPORT_SUBDIR: &str = "report";
/// The LEGACY per-project lock of runs made before quick 261103-hx7. It is probed (for
/// a run dir without [`RUN_LOCK_FILE`]) and never taken any more.
pub const LOCK_FILE: &str = "oneoff.lock";
/// The per-run lock inside the run dir, taken by the daemon before `run.json` exists
/// and held for the run's life, released last (quick 261103-hx7, C-01). Host-only,
/// never mounted.
pub const RUN_LOCK_FILE: &str = "run.lock";
/// The per-run land lock: one landing, push, discard, slim or resume of a run at a time
/// (quick 261103-hx7, I-13).
pub const LAND_LOCK_FILE: &str = "land.lock";
/// The copy of the run's SUMMARY.md a slimmed run keeps in its run dir (quick
/// 261103-o2r, D-A).
pub const KEPT_SUMMARY_FILE: &str = "summary.md";
/// The directory of a run dir that holds the landing attempts (`land/<n>/`).
pub const LAND_DIR: &str = "land";
/// The branch prefix of the clone's work branch.
pub const BRANCH_PREFIX: &str = "gsd-oneoff/";
/// The host-only directory operator requests are put in (never mounted).
pub const INBOX_DIR: &str = "inbox";
/// What [`INBOX_DIR`] is renamed to when the session has ended, until it is emptied.
pub const INBOX_CLOSED_DIR: &str = "inbox.closed";
/// The host's record of every injection, delivered or refused.
pub const INJECTIONS_FILE: &str = "injections.jsonl";
/// The most injections the launcher accepts per run.
pub const MAX_INJECTIONS: usize = 200;
/// The longest injected message, in characters.
pub const MAX_MESSAGE_CHARS: usize = 4000;
/// The prefix of every one-off run id.
pub const RUN_ID_PREFIX: &str = "oneoff-";

/// Which GSD command the session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// `/gsd-quick`: planned, atomic commits, a SUMMARY.md
    Quick,
    /// `/gsd-fast`: inline, no SUMMARY.md
    Fast,
}

impl Mode {
    /// The slash command the prompt starts with.
    pub fn command(self) -> &'static str {
        match self {
            Mode::Quick => "/gsd-quick",
            Mode::Fast => "/gsd-fast",
        }
    }

    /// The CLI word (`--mode quick|fast`).
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Quick => "quick",
            Mode::Fast => "fast",
        }
    }
}

/// What the session works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "spec", rename_all = "snake_case")]
pub enum TaskSpec {
    /// A pending todo, by file name under `.planning/todos/pending/`.
    Todo { file_name: String, title: String },
    /// A typed task, verbatim.
    Text(String),
    /// A backlog item (quick 261103-ubn): its `999.N` number, the Backlog tab's title
    /// and the cleaned, bounded ROADMAP.md entry, recorded at dispatch so a resume
    /// rebuilds the same prompt.
    Backlog {
        number: String,
        title: String,
        entry: String,
    },
}

/// How the agent session ended, as the runtime seam reads it (C-10, C-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentOutcome {
    /// The session ended with a successful result.
    Finished,
    /// The session failed; `detail` is host-written, never stream text.
    Failed { detail: String },
    /// The agent's quota was exhausted.
    RateLimited { detail: String },
    /// The agent hit its own spend ceiling.
    OverBudget,
    /// The host's wall clock stopped the session.
    TimedOut,
    /// The user stopped the session.
    Stopped,
    /// The user paused it: the agent committed its work in progress, reported and ended
    /// within the grace (quick 261103-klf, C-05). Resumable.
    Paused,
    /// The session was killed, immediately or after a TERM or pause grace ran out
    /// (quick 261103-klf, C-05). The `stop` record says which.
    Killed,
    /// The launcher died before the run finished (a crash, a reboot, an OOM kill, a
    /// killed TUI): written by the recovery scan, never by the run itself (quick
    /// 261103-o2r, D-B). `detail` is host-written.
    Crashed { detail: String },
}

impl AgentOutcome {
    /// The one word `task status` and the TUI show.
    pub fn word(&self) -> &'static str {
        match self {
            AgentOutcome::Finished => "finished",
            AgentOutcome::Failed { .. } => "failed",
            AgentOutcome::RateLimited { .. } => "rate_limited",
            AgentOutcome::OverBudget => "over_budget",
            AgentOutcome::TimedOut => "timed_out",
            AgentOutcome::Stopped => "stopped",
            AgentOutcome::Paused => "paused",
            AgentOutcome::Killed => "killed",
            AgentOutcome::Crashed { .. } => "crashed",
        }
    }
}

/// A landing or control verb the TUI asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneoffCommand {
    Merge,
    Push,
    Discard,
    /// A hard cut of the run (TERM, then KILL after the grace).
    Stop,
    /// KILL the run's whole scope or group at once (quick 261103-klf, C-01).
    Kill,
    /// Ask the run to commit its work in progress, report and end (C-01).
    Pause,
    /// The same three, aimed at the run's conflict resolver (its landing) instead of
    /// its agent (C-13, C-14).
    StopLanding,
    KillLanding,
    PauseLanding,
}

impl OneoffCommand {
    /// The verb as the user reads it.
    pub fn verb(self) -> &'static str {
        match self {
            OneoffCommand::Merge => "merge",
            OneoffCommand::Push => "push",
            OneoffCommand::Discard => "discard",
            OneoffCommand::Stop => "stop",
            OneoffCommand::Kill => "kill",
            OneoffCommand::Pause => "pause",
            OneoffCommand::StopLanding => "stop the landing of",
            OneoffCommand::KillLanding => "kill the landing of",
            OneoffCommand::PauseLanding => "pause the landing of",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_name_their_commands() {
        assert_eq!(Mode::Quick.command(), "/gsd-quick");
        assert_eq!(Mode::Fast.command(), "/gsd-fast");
    }

    /// Records written before the Backlog variant still deserialize (261103-ubn).
    #[test]
    fn stored_task_records_from_before_the_backlog_variant_still_deserialize() {
        assert_eq!(
            serde_json::from_str::<TaskSpec>(r#"{"kind":"text","spec":"fix x"}"#).unwrap(),
            TaskSpec::Text("fix x".to_owned())
        );
        assert_eq!(
            serde_json::from_str::<TaskSpec>(
                r#"{"kind":"todo","spec":{"file_name":"a.md","title":"A"}}"#
            )
            .unwrap(),
            TaskSpec::Todo {
                file_name: "a.md".to_owned(),
                title: "A".to_owned()
            }
        );
    }

    #[test]
    fn task_specs_and_outcomes_round_trip_through_json() {
        for spec in [
            TaskSpec::Todo {
                file_name: "a.md".to_owned(),
                title: "A".to_owned(),
            },
            TaskSpec::Text("fix x".to_owned()),
            TaskSpec::Backlog {
                number: "999.3".to_owned(),
                title: "Demo".to_owned(),
                entry: "### Phase 999.3: Demo\n\nbody".to_owned(),
            },
        ] {
            let text = serde_json::to_string(&spec).unwrap();
            assert_eq!(serde_json::from_str::<TaskSpec>(&text).unwrap(), spec);
        }
        let backlog = TaskSpec::Backlog {
            number: "999.3".to_owned(),
            title: "t".to_owned(),
            entry: "e".to_owned(),
        };
        assert!(serde_json::to_string(&backlog)
            .unwrap()
            .starts_with(r#"{"kind":"backlog","spec":"#));
        for outcome in [
            AgentOutcome::Finished,
            AgentOutcome::Failed {
                detail: "x".to_owned(),
            },
            AgentOutcome::RateLimited {
                detail: "y".to_owned(),
            },
            AgentOutcome::OverBudget,
            AgentOutcome::TimedOut,
            AgentOutcome::Stopped,
            AgentOutcome::Paused,
            AgentOutcome::Killed,
            AgentOutcome::Crashed {
                detail: "the launcher died".to_owned(),
            },
        ] {
            let text = serde_json::to_string(&outcome).unwrap();
            assert!(text.contains(outcome.word()), "{text}");
            assert_eq!(
                serde_json::from_str::<AgentOutcome>(&text).unwrap(),
                outcome
            );
        }
    }
}
