//! What a project's STATE.md and ROADMAP.md say on their own (quick 261222-ih3).
//!
//! [`read_documents`] is the first step of `parse_project_state_with`. The
//! dashboard's early row, [`ProjectSummary`], is built from the same step and
//! nothing else, so every value it shows equals the full parse's by construction.
//! It costs three small file reads: no walk of `phases/`, no git, no workstreams,
//! no backlog.

use super::phase_identity::IdentityConfig;
use super::state_md::FrontmatterFaultPosition;
use super::{phase_num, roadmap_md, state_md, ProjectPresence, ProjectState};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The result of [`read_documents`].
pub(super) struct Documents {
    /// The state as far as the documents decide it; every other field is at its
    /// default.
    pub state: ProjectState,
    /// ROADMAP.md, for the readers that need the phases or the identity.
    pub roadmap_text: Option<String>,
    pub identity_config: IdentityConfig,
    /// STATE.md's own `milestone:`, empty when absent. `state.milestone` falls back
    /// to the roadmap's; the identity and the milestone list want this one.
    pub declared_milestone: String,
    /// STATE.md's `last_updated`. It feeds the stale HANDOFF decision and is not
    /// stored on `ProjectState` (no free `String` joins the census). Unparseable
    /// values are ignored.
    pub state_last_updated: Option<chrono::DateTime<chrono::Utc>>,
    /// STATE.md's `current_phase` text, kept until the identity context exists: a
    /// custom id in it is resolved there and only the resolved, declared id is
    /// stored (`state_md_phase_id`).
    pub state_md_current_phase_text: Option<String>,
}

/// Decide the project's presence and read its STATE.md and ROADMAP.md.
pub(super) fn read_documents(planning_dir: &Path) -> Documents {
    let mut state = ProjectState {
        status: "unknown".to_string(),
        // The project root is the parent of `.planning/`.
        project_root: planning_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| planning_dir.to_path_buf()),
        ..Default::default()
    };

    // Presence, decided here and nowhere else. No early return: every read
    // below already fails silently on a missing path, and a single code path
    // means a field added later cannot be skipped for missing projects.
    state.presence = if !state.project_root.is_dir() {
        ProjectPresence::FolderMissing
    } else if !planning_dir.is_dir() {
        ProjectPresence::NoPlanning
    } else {
        ProjectPresence::Present
    };

    let mut state_last_updated: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut state_md_current_phase_text: Option<String> = None;

    // Parse STATE.md
    let state_md_path = planning_dir.join("STATE.md");
    let state_md_text = super::disk_status::read_document(&state_md_path);
    if let Err(error) = &state_md_text {
        // Only a missing file is an absent one; without `.planning/` nothing is there.
        if state.presence == ProjectPresence::Present && error.kind() != ErrorKind::NotFound {
            tracing::warn!("Unreadable {}: {}", state_md_path.display(), error);
            state.state_md_unreadable = true;
            state.state_md_fault = Some(state_md::FrontmatterFault::FileNotReadable);
        }
    }
    if let Ok(content) = state_md_text {
        // ONE exhaustive match with no wildcard arm, deliberately. The two
        // sequential `if let`s this replaced classified `Parsed` and
        // `Unreadable` and would have skipped a third outcome in silence —
        // which is the whole failure mode `FrontmatterOutcome` exists to
        // prevent. A fourth variant is now a compile error here.
        let frontmatter = match state_md::read_frontmatter(&content) {
            state_md::FrontmatterOutcome::Parsed(fm) => Some(*fm),
            // The values arrived, but only after an in-memory repair. Both
            // facts are recorded: the fields populate exactly as a clean read
            // populates them (one site below, so the two cannot drift), and the
            // render path says the document was repaired.
            state_md::FrontmatterOutcome::Recovered { frontmatter, .. } => {
                state.state_md_recovered = true;
                Some(*frontmatter)
            }
            state_md::FrontmatterOutcome::Absent => None,
            state_md::FrontmatterOutcome::Unreadable { fault, position } => {
                // Recorded rather than swallowed: the render path shows it.
                state.state_md_unreadable = true;
                state.state_md_fault = Some(fault);
                state.state_md_fault_position = position;
                None
            }
        };
        if let Some(fm) = frontmatter {
            state.status = if fm.status.is_empty() {
                "unknown".to_string()
            } else {
                fm.status
            };
            state.total_phases = fm.progress.total_phases;
            state.completed_phases = fm.progress.completed_phases;
            state.total_plans = fm.progress.total_plans;
            state.completed_plans = fm.progress.completed_plans;

            // ADR-2207 frontmatter keys (empty when absent).
            // The NUMBER is kept before `current_phase` is resolved to a label,
            // because that resolution discards it whenever a name is present.
            state.state_md_phase_number = fm
                .current_phase
                .as_deref()
                .and_then(phase_num::PhaseNum::parse);
            state_md_current_phase_text = fm.current_phase.clone();
            state_last_updated = chrono::DateTime::parse_from_rfc3339(fm.last_updated.trim())
                .ok()
                .map(|t| t.with_timezone(&chrono::Utc));
            state.current_phase_name = fm.current_phase_name.clone().unwrap_or_default();
            state.current_plan = fm.current_plan.clone().unwrap_or_default();

            // Derive current_phase. Preference order:
            //   1. explicit `current_phase_name` frontmatter,
            //   2. explicit `current_phase` frontmatter (as `Phase {n}`),
            //   3. ADR-2207 status: milestone-terminal renders `<milestone> Complete`,
            //      but the intermediate `All phases complete` must NOT (the milestone
            //      is not done — it awaits `/gsd:complete-milestone`),
            //   4. the legacy stopped_at / count-based completion heuristic.
            if let Some(name) = fm.current_phase_name.as_deref().filter(|s| !s.is_empty()) {
                state.current_phase = name.to_string();
            } else if let Some(ph) = fm.current_phase.as_deref().filter(|s| !s.is_empty()) {
                state.current_phase = format!("Phase {}", ph);
            } else if state_md::is_milestone_terminal(&state.status) {
                state.current_phase = if !fm.milestone.is_empty() {
                    format!("{} Complete", fm.milestone)
                } else {
                    "Complete".to_string()
                };
            } else if state_md::is_all_phases_complete(&state.status) {
                state.current_phase = "All phases complete".to_string();
            } else if !fm.stopped_at.is_empty() {
                state.current_phase = fm.stopped_at.clone();
            } else if fm.progress.completed_phases >= fm.progress.total_phases
                && fm.progress.total_phases > 0
            {
                state.current_phase = if !fm.milestone.is_empty() {
                    format!("{} Complete", fm.milestone)
                } else {
                    "Complete".to_string()
                };
            } else {
                state.current_phase = format!("Phase {}", fm.progress.completed_phases + 1);
            }

            state.pause_recorded = fm
                .paused_at
                .as_deref()
                .is_some_and(|at| !at.trim().is_empty());

            state.milestone = fm.milestone;
            let milestone_name = fm.milestone_name.trim();
            state.milestone_name = (!milestone_name.is_empty())
                .then(|| crate::text::Untrusted::from_untrusted_source(milestone_name.to_string()));
        }
        // G15 reads the document body, not the frontmatter, so it is parsed
        // from the same content regardless of whether the frontmatter parsed.
        state.deferred_verification_phases = state_md::deferred_verification_phases(&content);
    }

    let declared_milestone = state.milestone.clone();

    // ROADMAP.md. The `## Progress` table (GSD 1.8.0) is authoritative for
    // progress counts when present, read for the current milestone (#5165);
    // otherwise STATE.md frontmatter stands.
    let identity_config = super::phase_identity_config(planning_dir);
    let roadmap_path = planning_dir.join("ROADMAP.md");
    let roadmap_text = match super::disk_status::read_document(&roadmap_path) {
        Ok(text) => Some(text),
        Err(error) => {
            if state.presence == ProjectPresence::Present && error.kind() != ErrorKind::NotFound {
                tracing::warn!("Unreadable {}: {}", roadmap_path.display(), error);
            }
            None
        }
    };
    if let Some(content) = &roadmap_text {
        // STATE.md is the milestone's primary source; a project whose STATE.md
        // carries no `milestone:` key still names it in ROADMAP's
        // `## Milestones` list, and an empty `Milestone:` field is worse than
        // the roadmap's own words.
        if state.milestone.is_empty() {
            if let Some(name) = roadmap_md::active_milestone(content) {
                state.milestone = name;
            }
        }
        if let Some(prog) =
            roadmap_md::roadmap_progress_in(content, &state.milestone, identity_config.convention)
        {
            state.total_phases = prog.total_phases;
            state.completed_phases = prog.completed_phases;
            state.total_plans = prog.total_plans;
            state.completed_plans = prog.completed_plans;
        }
    }

    Documents {
        state,
        roadmap_text,
        identity_config,
        declared_milestone,
        state_last_updated,
        state_md_current_phase_text,
    }
}

/// What a dashboard row can show before the full parse: the values STATE.md and
/// ROADMAP.md decide alone.
///
/// A value a later step of the parse can still change is not here. Third-party
/// text: a reader escapes it before it reaches a cell, as for [`ProjectState`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectSummary {
    pub project_root: PathBuf,
    pub presence: ProjectPresence,
    pub status: String,
    pub milestone: String,
    pub current_phase_name: String,
    pub total_phases: u32,
    pub completed_phases: u32,
    pub state_md_unreadable: bool,
    pub state_md_fault_position: Option<FrontmatterFaultPosition>,
    pub state_md_recovered: bool,
}

impl ProjectSummary {
    /// Read the summary of the project whose `.planning/` is `planning_dir`. Never
    /// panics on a missing or malformed file, like the full parse.
    pub fn read_summary(planning_dir: &Path) -> Self {
        let state = read_documents(planning_dir).state;
        Self {
            project_root: state.project_root,
            presence: state.presence,
            status: state.status,
            milestone: state.milestone,
            current_phase_name: state.current_phase_name,
            total_phases: state.total_phases,
            completed_phases: state.completed_phases,
            state_md_unreadable: state.state_md_unreadable,
            state_md_fault_position: state.state_md_fault_position,
            state_md_recovered: state.state_md_recovered,
        }
    }

    /// Whether the bookkeeping calls the milestone complete, as the dashboard's
    /// Status cell asks it of a full state.
    pub fn milestone_complete(&self) -> bool {
        self.completed_phases >= self.total_phases && self.total_phases > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{format_phase_display, summary_phase_display};
    use crate::state_reader::{parse_project_state, workstreams};

    /// Every summary field equals the full parse's, and so does the phase label
    /// when the documents decide it. Returns whether they did.
    fn assert_agrees(planning: &Path) -> bool {
        let full = parse_project_state(planning);
        let summary = ProjectSummary::read_summary(planning);
        // Exhaustive, so a new field is a compile error until it is compared.
        let ProjectSummary {
            project_root,
            presence,
            status,
            milestone,
            current_phase_name,
            total_phases,
            completed_phases,
            state_md_unreadable,
            state_md_fault_position,
            state_md_recovered,
        } = &summary;
        let at = planning.display();
        assert_eq!(*project_root, full.project_root, "{at}");
        assert_eq!(*presence, full.presence, "{at}");
        assert_eq!(*status, full.status, "{at}");
        assert_eq!(*milestone, full.milestone, "{at}");
        assert_eq!(*current_phase_name, full.current_phase_name, "{at}");
        assert_eq!(*total_phases, full.total_phases, "{at}");
        assert_eq!(*completed_phases, full.completed_phases, "{at}");
        assert_eq!(*state_md_unreadable, full.state_md_unreadable, "{at}");
        assert_eq!(
            *state_md_fault_position, full.state_md_fault_position,
            "{at}"
        );
        assert_eq!(*state_md_recovered, full.state_md_recovered, "{at}");
        let label = summary_phase_display(&summary);
        if let Some(label) = &label {
            assert_eq!(*label, format_phase_display(&full), "{at}");
        }
        label.is_some()
    }

    /// `planning` and each of its workstreams.
    fn assert_tree_agrees(planning: &Path) -> usize {
        assert_agrees(planning);
        let Ok(entries) = std::fs::read_dir(planning.join("workstreams")) else {
            return 1;
        };
        let workstreams: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).collect();
        for workstream in &workstreams {
            assert_agrees(workstream);
        }
        1 + workstreams.len()
    }

    #[test]
    fn a_summary_agrees_with_the_full_parse_on_every_owner_fixture() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/owner");
        let mut trees = 0;
        for project in std::fs::read_dir(fixtures).unwrap() {
            let planning = project.unwrap().path().join(".planning");
            if planning.is_dir() {
                trees += assert_tree_agrees(&planning);
            }
        }
        assert!(trees > 40, "only {trees} trees were compared");
    }

    #[test]
    fn a_state_md_that_cannot_be_read_is_unreadable_and_a_missing_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let project = |name: &str| {
            let planning = dir.path().join(name).join(".planning");
            std::fs::create_dir_all(&planning).unwrap();
            planning
        };
        let bytes = project("bytes");
        std::fs::write(bytes.join("STATE.md"), b"---\nstatus: \xff\n---\n").unwrap();
        let folder = project("folder");
        std::fs::create_dir(folder.join("STATE.md")).unwrap();
        for planning in [bytes, folder] {
            let full = parse_project_state(&planning);
            assert!(full.state_md_unreadable, "{}", planning.display());
            assert_eq!(
                full.state_md_fault,
                Some(state_md::FrontmatterFault::FileNotReadable)
            );
            assert_eq!(full.state_md_fault_position, None);
            assert_eq!(
                format_phase_display(&full),
                crate::app::UNREADABLE_STATE_LABEL
            );
            assert!(assert_agrees(&planning));
        }

        let absent = project("absent");
        std::fs::create_dir(dir.path().join("bare")).unwrap();
        for planning in [
            absent,
            dir.path().join("bare/.planning"),
            dir.path().join("gone/.planning"),
        ] {
            assert!(!parse_project_state(&planning).state_md_unreadable);
            assert_agrees(&planning);
        }
    }

    #[test]
    fn an_unreadable_roadmap_leaves_the_counts_of_state_md() {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        std::fs::create_dir_all(planning.join("ROADMAP.md")).unwrap();
        std::fs::write(
            planning.join("STATE.md"),
            "---\nstatus: executing\nprogress:\n  total_phases: 4\n  completed_phases: 1\n---\n",
        )
        .unwrap();
        let summary = ProjectSummary::read_summary(&planning);
        assert_eq!((summary.completed_phases, summary.total_phases), (1, 4));
        assert!(!summary.state_md_unreadable);
    }

    #[test]
    fn a_summary_agrees_on_the_ttbook_and_sentriq_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let ttbook = dir.path().join("ttbook/.planning");
        super::super::write_ttbook_phase13_fixture(&ttbook);
        assert_tree_agrees(&ttbook);
        let sentriq = dir.path().join("sentriq/.planning");
        workstreams::write_sentriq_workstreams_fixture(&sentriq, chrono::Utc::now());
        assert_eq!(assert_tree_agrees(&sentriq), 3);
    }

    #[test]
    fn a_summary_agrees_on_missing_and_broken_projects() {
        let dir = tempfile::tempdir().unwrap();
        assert!(assert_agrees(&dir.path().join("gone/.planning")));
        assert!(assert_agrees(&dir.path().join(".planning")));

        let write = |name: &str, state: &str, roadmap: &str| {
            let planning = dir.path().join(name).join(".planning");
            std::fs::create_dir_all(&planning).unwrap();
            std::fs::write(planning.join("STATE.md"), state).unwrap();
            std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
            planning
        };
        let broken = write("broken", "---\nstatus: [unclosed\n---\n", "# Roadmap\n");
        assert!(ProjectSummary::read_summary(&broken).state_md_unreadable);
        assert!(assert_agrees(&broken));

        // STATE.md names no milestone: the roadmap's own is shown by both.
        let unnamed = write(
            "unnamed",
            "---\nstatus: planning\nprogress:\n  total_phases: 2\n  completed_phases: 2\n---\n",
            "## Milestones\n\n- \u{1F6A7} **v2.0 Next** - Phases 1-2 (in progress)\n",
        );
        assert_eq!(
            ProjectSummary::read_summary(&unnamed).milestone,
            "v2.0 Next"
        );
        assert!(assert_agrees(&unnamed), "a finished milestone has a label");

        // The active phase comes from the phases on disk: no label yet.
        let numbered = write(
            "numbered",
            "---\nstatus: planning\nprogress:\n  total_phases: 2\n  completed_phases: 0\n---\n",
            "## Phases\n\n- [ ] **Phase 1: A** - a\n- [ ] **Phase 2: B** - b\n",
        );
        assert!(!assert_agrees(&numbered));
    }
}
