//! What the phase lists say until a project's first worktree scan has answered.
//!
//! A phase that only a linked worktree holds is listed when a scan has found it, which
//! can be seconds after the project was opened. Until the first answer, the Phases and
//! the Roadmap list draw one dim line below their entries ([`AppContext::scan_line`]).
//!
//! "No agent view" does not mean "not scanned", because a project with nothing to show
//! has none. So [`AgentsScans`] keeps the projects that had an answer in a set of its own.
//!
//! The line holds fixed words and numbers only, never a name from a project.

use super::settle_pending::spinner;
use super::AppContext;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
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
    /// The position in `projects` the scan is at, counted from 1. The scan's thread
    /// writes it; 0 until it reaches the first project.
    position: Arc<AtomicUsize>,
}

impl AgentsScans {
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// A scan of `projects` was started, which writes to `position` where it is.
    pub(crate) fn begin(&mut self, projects: Vec<(String, PathBuf)>, position: Arc<AtomicUsize>) {
        self.running = Some(RunningScan { projects, position });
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
    /// The scan is at another project, before this one's turn or after it: the results of
    /// all projects arrive together.
    OtherProject { position: usize, total: usize },
}

impl ScanStep {
    fn text(self) -> String {
        match self {
            Self::Waiting => "Waiting to scan worktrees \u{2026}".to_owned(),
            Self::ThisProject => "Scanning worktrees \u{2026}".to_owned(),
            Self::OtherProject { position, total } => {
                format!("Scanning other projects ({position} of {total}) \u{2026}")
            }
        }
    }
}

/// The line for `step`, with the spinner's frame at `elapsed`.
fn step_line(step: ScanStep, elapsed: Duration) -> Line<'static> {
    let text = format!("  {} {}", spinner(elapsed), step.text());
    // On the span: both lists cut the line to their width, which keeps only span styles.
    Line::from(Span::styled(text, Style::default().fg(Color::DarkGray)))
}

impl AppContext {
    /// What the line for `alias` names. `None` once a scan has answered, and where no scan
    /// can: without an event sender, and for an alias the registry does not hold.
    fn scan_step(&self, alias: &str) -> Option<ScanStep> {
        let path = &self.config.projects.get(alias)?.path;
        if self.event_tx.is_none() || self.agents_scans.has_answered(alias) {
            return None;
        }
        let Some(scan) = &self.agents_scans.running else {
            return Some(ScanStep::Waiting);
        };
        // A scan of a folder the alias had before is not one of this project.
        let mut projects = scan.projects.iter();
        let own = projects.position(|(other, at)| other == alias && at == path);
        let position = scan.position.load(Ordering::Relaxed);
        Some(match own {
            None => ScanStep::Waiting,
            Some(_) if position == 0 => ScanStep::Waiting,
            Some(index) if position == index + 1 => ScanStep::ThisProject,
            Some(_) => ScanStep::OtherProject {
                position,
                total: scan.projects.len(),
            },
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
            assert_eq!(line.spans[0].style.fg, Some(Color::DarkGray));
        }
    }

    #[test]
    fn scan_line_names_the_step_that_runs() {
        let aliases = ["first", "mine", "last"];
        let mut ctx = crate::ui::screens::tests::ctx_with_aliases(&aliases);
        ctx.event_tx = Some(tokio::sync::mpsc::unbounded_channel().0);
        let text = |ctx: &AppContext| {
            let line = ctx.scan_line("mine").expect("no result yet").to_string();
            // Without the spaces and the frame.
            line.chars().skip(4).collect::<String>()
        };
        let waiting = "Waiting to scan worktrees \u{2026}";
        assert_eq!(text(&ctx), waiting, "no scan runs");

        let path = |alias: &str| ctx.config.projects[alias].path.clone();
        let all = aliases.map(|alias| (alias.to_owned(), path(alias)));
        let mut moved = all.clone();
        moved[1].1 = PathBuf::from("/nonexistent/before");
        let without = [all[0].clone(), all[2].clone()];
        for (projects, position, want) in [
            (&all[..], 0, waiting),
            (&all[..], 1, "Scanning other projects (1 of 3) \u{2026}"),
            (&all[..], 2, "Scanning worktrees \u{2026}"),
            (&all[..], 3, "Scanning other projects (3 of 3) \u{2026}"),
            (&moved[..], 2, waiting),
            (&moved[..], 3, waiting),
            (&without[..], 2, waiting),
        ] {
            let at = Arc::new(AtomicUsize::new(position));
            ctx.agents_scans.begin(projects.to_vec(), at);
            assert_eq!(text(&ctx), want, "{projects:?} at {position}");
        }
    }
}
