//! What the phase lists say until a project's first worktree scan has answered.
//!
//! A phase that only a linked worktree holds is listed when a scan has found it, which
//! can be seconds after the project was opened. Until the first answer, the Phases and
//! the Roadmap list draw one dim line below their entries ([`AppContext::scan_line`]).
//!
//! "No agent view" does not mean "not scanned", because a project with nothing to show
//! has none. So [`AgentsScans`] keeps the projects that had an answer in a set of its own.
//!
//! The line holds fixed words only, never a name from a project.

use super::settle_pending::spinner;
use super::AppContext;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// The running agents scan, and the projects a scan has answered for.
///
/// At most one scan runs: while [`Self::is_running`] says so none is started, so a slow
/// scan (a cold page cache, a fleet of worktrees) cannot stack up behind itself. It begins
/// on the `Action::Tick` path **with** the start of its thread and ends in the
/// `AgentsScanned` handler, whatever that holds. The thread always sends a result, an empty
/// one after a panic, so a scan cannot stay running.
#[derive(Debug, Default)]
pub struct AgentsScans {
    running: Option<RunningScan>,
    /// Aliases whose first result is in, also when it was empty.
    answered: HashSet<String>,
}

#[derive(Debug)]
struct RunningScan {
    /// The projects the scan covers, with the paths they had when it started.
    projects: Vec<(String, PathBuf)>,
}

impl AgentsScans {
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// A scan of `projects` was started.
    pub(crate) fn begin(&mut self, projects: Vec<(String, PathBuf)>) {
        self.running = Some(RunningScan { projects });
    }

    /// The running scan has ended. Returns the projects it covered.
    pub(crate) fn finish(&mut self) -> Vec<(String, PathBuf)> {
        self.running.take().map_or_else(Vec::new, |s| s.projects)
    }

    /// A scan has answered for `alias`. Returns whether it is the first one.
    pub(crate) fn mark_answered(&mut self, alias: &str) -> bool {
        self.answered.insert(alias.to_owned())
    }

    pub(crate) fn has_answered(&self, alias: &str) -> bool {
        self.answered.contains(alias)
    }

    /// `alias` left the registry or stands for another folder now.
    pub(crate) fn forget(&mut self, alias: &str) {
        self.answered.remove(alias);
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.answered.retain(|alias| keep(alias));
    }
}

/// What happens for a project whose first result is outstanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanStep {
    /// No scan of the project's folder runs. The next one covers it.
    Waiting,
    /// The scan is at this project.
    ThisProject,
}

impl ScanStep {
    fn text(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting to scan worktrees \u{2026}",
            Self::ThisProject => "Scanning worktrees \u{2026}",
        }
    }
}

/// The line for `step`, with the spinner's frame at `elapsed`.
fn step_line(step: ScanStep, elapsed: Duration) -> Line<'static> {
    let text = format!("  {} {}", spinner(elapsed), step.text());
    Line::styled(text, Style::default().fg(Color::DarkGray))
}

impl AppContext {
    /// What the line for `alias` names. `None` once a scan has answered, and where no scan
    /// can: without an event sender, and for an alias the registry does not hold.
    fn scan_step(&self, alias: &str) -> Option<ScanStep> {
        let path = &self.config.projects.get(alias)?.path;
        if self.event_tx.is_none() || self.agents_scans.has_answered(alias) {
            return None;
        }
        // A scan of a folder the alias had before is not one of this project.
        let running = self.agents_scans.running.as_ref();
        let covered = running.is_some_and(|scan| {
            let mut projects = scan.projects.iter();
            projects.any(|(other, at)| other == alias && at == path)
        });
        Some(if covered {
            ScanStep::ThisProject
        } else {
            ScanStep::Waiting
        })
    }

    /// The line below the phase entries of `alias`, while its first result is outstanding.
    pub(crate) fn scan_line(&self, alias: &str) -> Option<Line<'static>> {
        let step = self.scan_step(alias)?;
        // The time of day moves the frames, so no start time has to be kept.
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        Some(step_line(step, now.unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_line_moves_through_the_settle_frames() {
        for (ms, frame) in [(0, "|"), (250, "/"), (500, "-"), (750, "\\")] {
            let line = step_line(ScanStep::ThisProject, Duration::from_millis(ms));
            assert_eq!(
                line.to_string(),
                format!("  {frame} Scanning worktrees \u{2026}")
            );
            assert_eq!(line.style.fg, Some(Color::DarkGray));
        }
    }
}
