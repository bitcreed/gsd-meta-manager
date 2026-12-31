//! What the phase lists say until a project's first worktree scan has answered.
//!
//! A phase that only a linked worktree holds is listed when a scan has found it. A scan
//! answers project by project, and takes one that was opened without an answer right after
//! the project it is at ([`AppContext::scan_next`]). Until the first answer, the Phases
//! and the Roadmap list draw one dim line below their entries ([`AppContext::scan_line`]).
//!
//! "No agent view" does not mean "not scanned", because a project with nothing to show
//! has none. So [`AgentsScans`] keeps the projects that had an answer in a set of its own.
//!
//! The line holds fixed words only, never a name from a project.

use super::settle_pending::spinner;
use super::AppContext;
use crate::agents::{ProjectAgents, ScanCursor};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// The running agents scan, the projects a scan has answered for, and the answers that came
/// before their project's state.
///
/// At most one scan runs: while [`Self::is_running`] says so none is started, so a slow
/// scan (a cold page cache, a fleet of worktrees) cannot stack up behind itself. It begins
/// **with** the start of its thread (`App::start_agents_scan`) and ends with
/// `Action::AgentsScanEnded`, which the thread always sends, also after a panic, so a scan
/// cannot stay running. The end marks no project as answered: each one does that with a
/// result of its own.
#[derive(Debug, Default)]
pub struct AgentsScans {
    running: Option<RunningScan>,
    /// Aliases whose first result is in, also when it was empty.
    answered: HashSet<String>,
    /// The newest answer for each alias whose state is not loaded yet. An agent view needs
    /// the state for its waves and workstreams, so it is derived again from this answer when
    /// the state arrives, and does not wait for the next scan.
    early: HashMap<String, ProjectAgents>,
}

#[derive(Debug)]
struct RunningScan {
    /// The projects the scan covers, with the paths they had when it started. The
    /// cursor's indexes point into this list.
    projects: Vec<(String, PathBuf)>,
    /// Shared with the scan's thread.
    cursor: Arc<ScanCursor>,
}

impl AgentsScans {
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// A scan of `projects` was started, which shares `cursor`.
    pub(crate) fn begin(&mut self, projects: Vec<(String, PathBuf)>, cursor: Arc<ScanCursor>) {
        self.running = Some(RunningScan { projects, cursor });
    }

    /// The running scan has ended.
    pub(crate) fn finish(&mut self) {
        self.running = None;
    }

    /// A scan has answered for `alias`. Returns whether it is the first one.
    pub(crate) fn mark_answered(&mut self, alias: &str) -> bool {
        self.answered.insert(alias.to_owned())
    }

    pub(crate) fn has_answered(&self, alias: &str) -> bool {
        self.answered.contains(alias)
    }

    /// Keep `agents`, the newest answer for `alias`, until its state arrives.
    pub(crate) fn keep_early(&mut self, alias: &str, agents: ProjectAgents) {
        self.early.insert(alias.to_owned(), agents);
    }

    /// The answer kept for `alias`, whose state is there now.
    pub(crate) fn take_early(&mut self, alias: &str) -> Option<ProjectAgents> {
        self.early.remove(alias)
    }

    /// `alias` left the registry or stands for another folder now.
    pub(crate) fn forget(&mut self, alias: &str) {
        self.answered.remove(alias);
        self.early.remove(alias);
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.answered.retain(|alias| keep(alias));
        self.early.retain(|alias, _| keep(alias));
    }
}

/// What happens for a project whose first result is outstanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanStep {
    /// No scan of the project's folder runs. The next one covers it.
    Waiting,
    /// The scan is at this project.
    ThisProject,
    /// The scan is at another project. This one comes right after it, or its answer is on
    /// the way.
    OtherProject,
}

impl ScanStep {
    fn text(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting to scan worktrees \u{2026}",
            Self::ThisProject => "Scanning worktrees \u{2026}",
            Self::OtherProject => "Scanning another project first \u{2026}",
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
        self.config.projects.get(alias)?;
        if self.event_tx.is_none() || self.agents_scans.has_answered(alias) {
            return None;
        }
        let Some((cursor, own)) = self.place_in_scan(alias) else {
            return Some(ScanStep::Waiting);
        };
        Some(match cursor.at() {
            None => ScanStep::Waiting,
            Some(at) if at == own => ScanStep::ThisProject,
            Some(_) => ScanStep::OtherProject,
        })
    }

    /// The running scan's cursor and the index of `alias` in that scan. `None` when no scan
    /// runs or the running one does not cover the project: a scan of a folder the alias had
    /// before is not one of this project.
    fn place_in_scan(&self, alias: &str) -> Option<(&ScanCursor, usize)> {
        let path = &self.config.projects.get(alias)?.path;
        let scan = self.agents_scans.running.as_ref()?;
        let mut projects = scan.projects.iter();
        let own = projects.position(|(other, at)| other == alias && at == path)?;
        Some((&scan.cursor, own))
    }

    /// Have the running scan take `alias` next, when its first result is outstanding.
    pub(crate) fn scan_next(&self, alias: &str) {
        if self.agents_scans.has_answered(alias) {
            return;
        }
        if let Some((cursor, own)) = self.place_in_scan(alias) {
            cursor.ask_for(own);
        }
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
        let other = "Scanning another project first \u{2026}";
        for (projects, at, want) in [
            (&all[..], None, waiting),
            (&all[..], Some(0), other),
            (&all[..], Some(1), "Scanning worktrees \u{2026}"),
            (&all[..], Some(2), other),
            (&moved[..], Some(1), waiting),
            (&moved[..], Some(2), waiting),
            (&without[..], Some(1), waiting),
        ] {
            let cursor = Arc::new(ScanCursor::default());
            if let Some(index) = at {
                cursor.set_at(index);
            }
            ctx.agents_scans.begin(projects.to_vec(), cursor);
            assert_eq!(text(&ctx), want, "{projects:?} at {at:?}");
        }
    }
}
