//! Whether the systemd scope of a run is gone.
//!
//! A scope holds every process an agent started, also one that left its process group. As long
//! as it is up, or nobody can say that it is not, those processes may still write in the
//! checkout or clone the run worked in. So the program reads git data there only after
//! [`end`] or [`gone`] said that it is over. A run without a sandbox has no scope: nothing can
//! be asked about it, and it passes.
//!
//! `driver stop` reads the same words for another question, whether there is something to end
//! ([`super::stop`]).

use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

use super::process::run_bounded;
use crate::driverctl::store::{RunState, STATE_FILE};
use crate::oneoff::cancel::grace_with_default;
use crate::state_reader::driver_frontmatter::read_run_file_capped;
use crate::text::render_for_terminal;

/// How long `systemctl --user is-active` may take.
const PROBE_BUDGET: Duration = Duration::from_secs(10);

/// How long the scope of a run that ended may take to go.
const SCOPE_STOP_BUDGET: Duration = Duration::from_secs(30);

/// Seconds a scope may take to go: the environment variable that shortens it (tests only;
/// 1..=600). A shorter one only refuses earlier.
pub const SCOPE_STOP_ENV: &str = "GSDMM_SCOPE_STOP_SECS";

/// The pause between two questions.
const POLL: Duration = Duration::from_millis(100);

/// What systemd says about a scope unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeState {
    /// There is no unit to ask about (an unsandboxed run, or one that died before it).
    NoScope,
    Inactive,
    Active,
    /// The probe did not answer, or the recorded unit is not one the run could have: never
    /// read as inactive.
    Unprobeable,
}

/// The scope state `systemctl --user is-active` printed (`None`: it did not answer).
pub(crate) fn scope_state_from(printed: Option<&str>) -> ScopeState {
    match printed.map(str::trim) {
        Some("active" | "activating" | "deactivating" | "reloading") => ScopeState::Active,
        Some("inactive" | "failed") => ScopeState::Inactive,
        _ => ScopeState::Unprobeable,
    }
}

/// Ask systemd about `unit`, a name this program made.
pub(crate) fn ask(unit: &str) -> ScopeState {
    let args = ["--user".into(), "is-active".into(), unit.into()];
    let printed = run_bounded("systemctl", &args, None, &[], PROBE_BUDGET)
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    scope_state_from(printed.as_deref())
}

/// `Err` with the reason and the way out unless every one of `units` is gone. Asks once.
pub(crate) fn gone(units: &[String]) -> Result<(), String> {
    units.iter().try_for_each(|unit| refuse(unit, ask(unit)))
}

/// Like [`gone`], for a run whose agent has ended: a scope that is still up is stopped, and
/// asked about until it is gone or the budget for all of them is over.
pub(crate) fn end(units: &[String]) -> Result<(), String> {
    let budget = std::env::var(SCOPE_STOP_ENV).ok();
    let deadline = Instant::now() + grace_with_default(budget.as_deref(), SCOPE_STOP_BUDGET);
    for unit in units {
        let mut is_stopped = false;
        loop {
            let state = ask(unit);
            let refused = refuse(unit, state);
            let left = deadline.saturating_duration_since(Instant::now());
            if refused.is_ok() {
                break;
            }
            if left.is_zero() {
                return refused;
            }
            if state == ScopeState::Active && !is_stopped {
                let args = ["--user".into(), "stop".into(), unit.into()];
                let _ = run_bounded("systemctl", &args, None, &[], left);
                is_stopped = true;
                continue;
            }
            std::thread::sleep(POLL.min(left));
        }
    }
    Ok(())
}

fn refuse(unit: &str, state: ScopeState) -> Result<(), String> {
    let unit = render_for_terminal(unit);
    let is = match state {
        ScopeState::NoScope | ScopeState::Inactive => return Ok(()),
        ScopeState::Active => format!("the scope {unit} is still up"),
        ScopeState::Unprobeable => {
            format!("systemd could not say whether the scope {unit} is still up")
        }
    };
    Err(format!(
        "{is}, so a process of the run may still be at work and nothing is read there; end it \
         with `systemctl --user stop {unit}`"
    ))
}

/// Whether `unit` is a scope the driver launcher could have created: the name goes to
/// `systemctl` as an argument, so nothing option-shaped may reach it.
pub(crate) fn plausible_scope(unit: &str) -> bool {
    // A string rather than char arms: `crate::text` owns the one executable
    // spelling of the identity alphabet's punctuation clause, and this is a
    // different (systemd unit name) alphabet.
    const UNIT_PUNCTUATION: &str = "-_.";
    unit.starts_with("gsdmm-driver-")
        && unit.ends_with(".scope")
        && unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || UNIT_PUNCTUATION.contains(c))
}

/// The scopes the launches of the driver run in `run_dir` had. None when no driver was ever
/// launched for it. A state that cannot be read is an error, and so is a unit that no launcher
/// made.
///
/// A connection of either side names the scope of its launch. The list keeps only the last few
/// of them; a launch ends the scope of the one before it.
pub(crate) fn units_of_driver_run(run_dir: &Path) -> Result<Vec<String>, String> {
    let path = run_dir.join(STATE_FILE);
    let unreadable = |why: String| {
        format!(
            "could not read {}, so nobody can say whether a process of the run is still at work: \
             {why}",
            path.display()
        )
    };
    let bytes = match read_run_file_capped(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e.to_string())),
    };
    let state: RunState = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
    let mut units: Vec<String> = Vec::new();
    for unit in state.connections.into_iter().filter_map(|c| c.scope_unit) {
        if !plausible_scope(&unit) {
            let unit = render_for_terminal(&unit);
            return Err(unreadable(format!("{unit} is not a scope of a launcher")));
        }
        if !units.contains(&unit) {
            units.push(unit);
        }
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_says_that_a_scope_is_gone() {
        for (printed, is_gone, named) in [
            (Some("inactive\n"), true, ""),
            (Some("failed"), true, ""),
            (Some("active\n"), false, "is still up"),
            (Some("activating"), false, "is still up"),
            (Some("deactivating"), false, "is still up"),
            (Some("reloading"), false, "is still up"),
            (Some("unknown"), false, "could not say"),
            (Some("maintenance"), false, "could not say"),
            (Some("what"), false, "could not say"),
            (Some(""), false, "could not say"),
            (None, false, "could not say"),
        ] {
            let said = refuse("gsdmm-driver-r-1.scope", scope_state_from(printed));
            assert_eq!(said.is_ok(), is_gone, "{printed:?}");
            if let Err(why) = said {
                assert!(why.contains(named), "{why}");
                let way_out = "`systemctl --user stop gsdmm-driver-r-1.scope`";
                assert!(why.contains(way_out), "{why}");
            }
        }
        assert_eq!(refuse("", ScopeState::NoScope), Ok(()));
        assert_eq!(gone(&[]), Ok(()), "a run without a scope");
        assert_eq!(end(&[]), Ok(()), "a run without a scope");
    }

    #[test]
    fn the_scopes_of_a_run_are_those_its_state_names() {
        let dir = tempfile::tempdir().expect("dir");
        let units = || units_of_driver_run(dir.path());
        assert_eq!(units(), Ok(Vec::new()), "never launched");

        let state = dir.path().join(STATE_FILE);
        let write = |connections: serde_json::Value| {
            let text = serde_json::json!({"run_id": "r", "connections": connections});
            std::fs::write(&state, text.to_string()).expect("write");
        };
        let (one, two) = ("gsdmm-driver-r-1.scope", "gsdmm-driver-r-2.scope");
        write(serde_json::json!([
            {"role": "driver", "scope_unit": one},
            {"role": "launcher", "scope_unit": two},
            {"role": "driver", "scope_unit": two},
        ]));
        assert_eq!(units(), Ok(vec![one.to_owned(), two.to_owned()]));
        write(serde_json::json!([{"role": "launcher", "scope_unit": null}]));
        assert_eq!(units(), Ok(Vec::new()), "without a sandbox");

        write(serde_json::json!([{"role": "launcher", "scope_unit": "--user"}]));
        assert!(units().is_err(), "not a scope of a launcher");
        std::fs::write(&state, "{").expect("write");
        assert!(units().is_err(), "half a file");
        std::fs::remove_file(&state).expect("remove");
        std::fs::create_dir(&state).expect("folder");
        assert!(units().is_err(), "not a file");
    }
}
