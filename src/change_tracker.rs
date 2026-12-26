use crate::state_reader::ProjectState;
use chrono::{DateTime, Utc};
use std::collections::HashMap;

/// A single change event detected for a project.
#[derive(Debug, Clone)]
pub struct ChangeEvent {
    pub description: String,
    /// When this build noticed the change. The wall clock, because the monotonic one
    /// stands still while the machine is suspended.
    pub timestamp: DateTime<Utc>,
}

/// The latest change of each project since app launch: a status transition, a phase
/// completion or completed plans. In memory only.
pub struct ChangeTracker {
    changes: HashMap<String, ChangeEvent>,
}

impl Default for ChangeTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ChangeTracker {
    pub fn new() -> Self {
        Self {
            changes: HashMap::new(),
        }
    }

    /// Compare old and new states and keep the most important change between them. When
    /// nothing changed, the change of an earlier refresh stays.
    pub fn detect_changes(&mut self, alias: &str, old: &ProjectState, new: &ProjectState) {
        // In ascending importance: each check overrides the one before it.
        let mut latest = None;

        if new.completed_plans > old.completed_plans {
            let diff = new.completed_plans - old.completed_plans;
            latest = Some(format!(
                "{} more plan{} completed",
                diff,
                if diff == 1 { "" } else { "s" }
            ));
        }

        if old.status != new.status {
            latest = Some(format!("Status: {} -> {}", old.status, new.status));
        }

        for new_phase in new.phases.iter().filter(|phase| phase.completed) {
            let was_completed = old
                .phases
                .iter()
                // Pad-insensitive: the merged row keeps the roadmap's
                // first-seen spelling, which moves (`07.1` → `7.1`) when a
                // checklist entry is added above a details heading.
                .find(|p| crate::state_reader::phase_num::same_phase(&p.number, &new_phase.number))
                .is_some_and(|p| p.completed);
            if !was_completed {
                latest = Some(format!("Phase {} completed", new_phase.name));
            }
        }

        if let Some(description) = latest {
            self.changes.insert(
                alias.to_string(),
                ChangeEvent {
                    description,
                    timestamp: Utc::now(),
                },
            );
        }
    }

    /// Drop the change of `alias`.
    pub(crate) fn forget(&mut self, alias: &str) {
        self.changes.remove(alias);
    }

    /// Keep only the changes of the aliases `keep` accepts.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.changes.retain(|alias, _| keep(alias));
    }

    /// Get the most recent change event for a project.
    pub fn latest_change(&self, alias: &str) -> Option<&ChangeEvent> {
        self.changes.get(alias)
    }

    /// The age of `event` at `now` in words. An event in the future is `just now`: the
    /// wall clock can be set back.
    pub fn format_elapsed(event: DateTime<Utc>, now: DateTime<Utc>) -> String {
        let elapsed = (now - event).num_seconds();
        if elapsed < 60 {
            "just now".to_string()
        } else if elapsed < 3600 {
            format!("{}m ago", elapsed / 60)
        } else if elapsed < 86400 {
            format!("{}h ago", elapsed / 3600)
        } else {
            format!("{}d ago", elapsed / (86400))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::roadmap_md::RoadmapPhase;

    fn make_state(
        status: &str,
        completed_plans: u32,
        phases: Vec<(&str, &str, bool)>,
    ) -> ProjectState {
        ProjectState {
            status: status.to_string(),
            completed_plans,
            phases: phases
                .into_iter()
                .map(|(num, name, completed)| RoadmapPhase {
                    number: num.to_string(),
                    name: name.to_string(),
                    description: String::new(),
                    completed,
                    total_plans: 0,
                    completed_plans: 0,
                    depends_on: Vec::new(),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn test_detect_status_transition() {
        let mut tracker = ChangeTracker::new();
        let old = make_state("Ready to plan", 0, vec![]);
        let new = make_state("Executing", 0, vec![]);
        tracker.detect_changes("proj", &old, &new);

        let latest = tracker.latest_change("proj").unwrap();
        assert!(latest
            .description
            .contains("Status: Ready to plan -> Executing"));
    }

    #[test]
    fn test_detect_phase_completion() {
        let mut tracker = ChangeTracker::new();
        let old = make_state("active", 0, vec![("1", "Core", false)]);
        let new = make_state("active", 0, vec![("1", "Core", true)]);
        tracker.detect_changes("proj", &old, &new);

        let latest = tracker.latest_change("proj").unwrap();
        assert!(latest.description.contains("Phase Core completed"));
    }

    #[test]
    fn a_respelled_completed_phase_is_not_reported_as_newly_completed() {
        let mut tracker = ChangeTracker::new();
        let old = make_state("active", 0, vec![("07.1", "Inserted", true)]);
        let new = make_state("active", 0, vec![("7.1", "Inserted", true)]);
        tracker.detect_changes("proj", &old, &new);
        assert!(
            tracker.latest_change("proj").is_none(),
            "07.1 and 7.1 are one phase that was already complete"
        );
    }

    #[test]
    fn test_detect_plan_completions() {
        let mut tracker = ChangeTracker::new();
        let old = make_state("active", 2, vec![]);
        let new = make_state("active", 5, vec![]);
        tracker.detect_changes("proj", &old, &new);

        let latest = tracker.latest_change("proj").unwrap();
        assert!(latest.description.contains("3 more plans completed"));
    }

    #[test]
    fn one_refresh_reports_its_most_important_change() {
        let mut tracker = ChangeTracker::new();
        let mut step = |old: &ProjectState, new: &ProjectState| {
            tracker.detect_changes("proj", old, new);
            let latest = tracker.latest_change("proj").unwrap();
            latest.description.clone()
        };
        let start = make_state("Executing", 1, vec![("1", "Core", false)]);
        let phase_done = make_state("Ready to plan", 2, vec![("1", "Core", true)]);
        assert_eq!(step(&start, &phase_done), "Phase Core completed");

        let status = make_state("Executing", 3, vec![("1", "Core", true)]);
        assert_eq!(
            step(&phase_done, &status),
            "Status: Ready to plan -> Executing"
        );

        let plan = make_state("Executing", 4, vec![("1", "Core", true)]);
        assert_eq!(step(&status, &plan), "1 more plan completed");
    }

    #[test]
    fn test_no_changes() {
        let mut tracker = ChangeTracker::new();
        let state = make_state("active", 2, vec![("1", "Core", true)]);
        tracker.detect_changes("proj", &state, &state.clone());

        assert!(tracker.latest_change("proj").is_none());
    }

    #[test]
    fn an_age_is_wall_clock_time() {
        let now = Utc::now();
        for (seconds, expected) in [
            (59, "just now"),
            (60, "1m ago"),
            (3600, "1h ago"),
            (86400, "1d ago"),
            (-3600, "just now"),
        ] {
            let event = now - chrono::Duration::seconds(seconds);
            assert_eq!(ChangeTracker::format_elapsed(event, now), expected);
        }
    }
}
