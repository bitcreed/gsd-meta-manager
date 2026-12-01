use std::path::{Path, PathBuf};

use crate::state_reader::disk_status::find_phase_dir_with;
use crate::state_reader::ProjectState;
use crate::text::Untrusted;

/// Two-level state for the docs browser: listing a directory or viewing a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum BrowserDepth {
    #[default]
    List,
    View,
}

/// A single entry shown in the docs browser listing.
///
/// **`name` is [`Untrusted`]** (D-21-19). It is a directory listing entry from
/// the project's `.planning/` — a repository the user cloned — and
/// `detail.rs`'s Browse tab draws it through a `ListItem`, the widget family
/// 21-23 measured as preserving the whole invisible class.
///
/// This site is T-21-25-06, and it is the one verification pass 9 could NOT
/// see by reading: the Browse tab's cache is empty in the probe fixture, so the
/// tab renders its `(empty directory)` branch and the raw `Span::raw(e.name)`
/// below it was exercised by no committed control. It is named here by the
/// COMPILER, which is the argument for retyping the carrier rather than
/// patching the five sites a reader found.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserEntry {
    pub name: Untrusted,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// List the contents of `dir` filtered for the docs browser: directories first
/// (alphabetical), then `.md` files (alphabetical, case-insensitive extension
/// check). Hidden entries (starting with `.`) are skipped.
///
/// Returns an empty vec on read errors — the caller renders that as an empty
/// listing, which is the right UX when the path is missing or unreadable.
pub fn list_dir(dir: &Path) -> Vec<BrowserEntry> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut dirs: Vec<BrowserEntry> = Vec::new();
    let mut files: Vec<BrowserEntry> = Vec::new();

    for entry in entries.flatten() {
        let file_name_os = entry.file_name();
        let name = match file_name_os.to_str() {
            Some(s) => s.to_string(),
            None => continue,
        };

        if name.starts_with('.') {
            continue;
        }

        let path = entry.path();
        let is_dir = entry
            .file_type()
            .map(|t| t.is_dir())
            .unwrap_or_else(|_| path.is_dir());

        let is_markdown = name.to_lowercase().ends_with(".md");
        // The ONE place a BrowserEntry is created, so the ONE place its name
        // is wrapped.
        let name = Untrusted::from_untrusted_source(name);

        if is_dir {
            dirs.push(BrowserEntry {
                name,
                path,
                is_dir: true,
            });
        } else if is_markdown {
            files.push(BrowserEntry {
                name,
                path,
                is_dir: false,
            });
        }
    }

    // Sort ORDER, not display: the raw bytes are what the ordering is over.
    dirs.sort_by_key(|e| e.name.as_raw_for_logic_only().to_lowercase());
    files.sort_by_key(|e| e.name.as_raw_for_logic_only().to_lowercase());
    dirs.extend(files);
    dirs
}

/// [`list_dir`] for the Docs › Files browser, plus one directory entry per
/// parallel workstream when `dir` IS the planning root (`planning_root ==
/// Some(dir)`).
///
/// Each group entry points at the real `<root>/workstreams/<name>/` directory,
/// so entering it, opening a doc and editing it all resolve under
/// `.planning/workstreams/<name>/` with no synthetic view. The groups sit after
/// the root's own directories and before its files, so [`list_dir`]'s
/// directories-first contract holds; they are in workstream-name order, the order
/// `load_workstreams` (and so the Roadmap and Phases tabs) uses.
///
/// The root's raw `workstreams/` row stays: the groups are additions, and a root
/// entry is never removed. Any other `dir`, a `None` root, or a root with no
/// `workstreams/` directory returns exactly [`list_dir`]`(dir)`.
///
/// Closes the Docs-tab item of the `unresolved:` list in
/// `.planning/debug/resolved/workstreams-not-surfaced.md` ("Docs tab and
/// Docs > Milestones are still project-only"). Hidden and non-UTF-8 names, and
/// anything that is not a directory, are skipped.
pub fn list_docs_dir(dir: &Path, planning_root: Option<&Path>) -> Vec<BrowserEntry> {
    let mut entries = list_dir(dir);
    if planning_root != Some(dir) {
        return entries;
    }
    let workstreams_dir = dir.join("workstreams");
    let Ok(read) = std::fs::read_dir(&workstreams_dir) else {
        return entries;
    };

    let mut groups: Vec<BrowserEntry> = Vec::new();
    for entry in read.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let is_dir = entry
            .file_type()
            .map(|t| t.is_dir())
            .unwrap_or_else(|_| path.is_dir());
        if !is_dir {
            continue;
        }
        groups.push(BrowserEntry {
            name: Untrusted::from_untrusted_source(name),
            path,
            is_dir: true,
        });
    }
    // Sort ORDER, not display: the raw name, as `load_workstreams` orders them.
    groups.sort_by(|a, b| {
        a.name
            .as_raw_for_logic_only()
            .cmp(b.name.as_raw_for_logic_only())
    });

    let first_file = entries
        .iter()
        .position(|e| !e.is_dir)
        .unwrap_or(entries.len());
    entries.splice(first_file..first_file, groups);
    entries
}

/// Compute the entry directory for the docs browser given the current project
/// state.
///
/// - If the milestone is complete (`completed_phases >= total_phases > 0`),
///   return the `.planning/` root — there is no active phase to open into.
/// - Otherwise, find the active phase (`ProjectState::active_phase_id` — the
///   disk-inferred frontier, falling back to `completed_phases + 1` for a
///   numeric project; a custom or bracket id as the project declares it) and
///   resolve its directory via `find_phase_dir_with` under the snapshot's
///   identity (custom `CCM-AUTH-login`, bracket `GSD.02-05-real-work`). If
///   lookup fails, fall back to the planning root.
pub fn resolve_active_phase_dir(planning_dir: &Path, state: &ProjectState) -> PathBuf {
    if state.total_phases > 0 && state.completed_phases >= state.total_phases {
        return planning_dir.to_path_buf();
    }

    let active_id = state.active_phase_id();
    let phase_number = state.roadmap_phase(&active_id).map(|p| p.number.clone());

    match phase_number {
        Some(num) => find_phase_dir_with(planning_dir, &num, &state.identity)
            .unwrap_or_else(|| planning_dir.to_path_buf()),
        None => planning_dir.to_path_buf(),
    }
}

/// Read a markdown file as a string. On any I/O error, return a human-readable
/// fallback so the viewer renders the error instead of leaving an empty pane.
pub fn read_md_file(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| format!("Could not read file: {}\n\nError: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::roadmap_md::RoadmapPhase;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn list_dir_sorts_dirs_first_then_md_files() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("zeta-dir")).unwrap();
        fs::create_dir(dir.path().join("alpha-dir")).unwrap();
        fs::write(dir.path().join("beta.md"), "x").unwrap();
        fs::write(dir.path().join("apple.md"), "x").unwrap();

        let entries = list_dir(dir.path());
        let names: Vec<&str> = entries
            .iter()
            // A test ORACLE comparing names, not a render: the raw bytes are
            // what the ordering and filtering are over.
            .map(|e| e.name.as_raw_for_logic_only())
            .collect();
        assert_eq!(names, vec!["alpha-dir", "zeta-dir", "apple.md", "beta.md"]);
        assert!(entries[0].is_dir);
        assert!(entries[1].is_dir);
        assert!(!entries[2].is_dir);
    }

    #[test]
    fn list_dir_hides_non_md_files() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("config.json"), "{}").unwrap();
        fs::write(dir.path().join("notes.md"), "x").unwrap();
        fs::write(dir.path().join("script.sh"), "#!/bin/sh").unwrap();

        let entries = list_dir(dir.path());
        let names: Vec<&str> = entries
            .iter()
            // A test ORACLE comparing names, not a render: the raw bytes are
            // what the ordering and filtering are over.
            .map(|e| e.name.as_raw_for_logic_only())
            .collect();
        assert_eq!(names, vec!["notes.md"]);
    }

    #[test]
    fn list_dir_hides_dotfiles() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join(".hidden-dir")).unwrap();
        fs::write(dir.path().join(".env"), "x").unwrap();
        fs::write(dir.path().join("visible.md"), "x").unwrap();

        let entries = list_dir(dir.path());
        let names: Vec<&str> = entries
            .iter()
            // A test ORACLE comparing names, not a render: the raw bytes are
            // what the ordering and filtering are over.
            .map(|e| e.name.as_raw_for_logic_only())
            .collect();
        assert_eq!(names, vec!["visible.md"]);
    }

    #[test]
    fn list_dir_empty_on_missing_path() {
        let entries = list_dir(Path::new("/nonexistent/xyz123/path"));
        assert!(entries.is_empty());
    }

    #[test]
    fn resolve_active_phase_dir_returns_root_when_milestone_complete() {
        let dir = tempdir().unwrap();
        let planning = dir.path();
        let state = ProjectState {
            total_phases: 3,
            completed_phases: 3,
            ..Default::default()
        };

        assert_eq!(resolve_active_phase_dir(planning, &state), planning);
    }

    #[test]
    fn resolve_active_phase_dir_finds_active_phase() {
        let dir = tempdir().unwrap();
        let planning = dir.path();
        let phase_dir = planning.join("phases").join("02-dashboard");
        fs::create_dir_all(&phase_dir).unwrap();

        let state = ProjectState {
            total_phases: 4,
            completed_phases: 1,
            phases: vec![
                RoadmapPhase {
                    number: "01".to_string(),
                    name: "Foundation".to_string(),
                    description: String::new(),
                    completed: true,
                    total_plans: 0,
                    completed_plans: 0,
                    depends_on: Vec::new(),
                },
                RoadmapPhase {
                    number: "02".to_string(),
                    name: "Dashboard".to_string(),
                    description: String::new(),
                    completed: false,
                    total_plans: 0,
                    completed_plans: 0,
                    depends_on: Vec::new(),
                },
            ],
            ..Default::default()
        };

        assert_eq!(resolve_active_phase_dir(planning, &state), phase_dir);
    }

    #[test]
    fn resolve_active_phase_dir_falls_back_when_phase_dir_missing() {
        let dir = tempdir().unwrap();
        let planning = dir.path();
        let state = ProjectState {
            total_phases: 4,
            completed_phases: 1,
            phases: vec![RoadmapPhase {
                number: "02".to_string(),
                name: "Dashboard".to_string(),
                description: String::new(),
                completed: false,
                total_plans: 0,
                completed_plans: 0,
                depends_on: Vec::new(),
            }],
            ..Default::default()
        };
        assert_eq!(resolve_active_phase_dir(planning, &state), planning);
    }

    /// A parsed `.planning/` with `files` (relative path, body) written first.
    fn parsed_planning(files: &[(&str, &str)]) -> (tempfile::TempDir, ProjectState) {
        let dir = tempdir().unwrap();
        let planning = dir.path().join(".planning");
        for (rel, body) in files {
            let path = planning.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let state = crate::state_reader::parse_project_state(&planning);
        (dir, state)
    }

    #[test]
    fn resolve_active_phase_dir_finds_a_custom_phase_directory() {
        let (dir, state) = parsed_planning(&[
            (
                "config.json",
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            ),
            (
                "STATE.md",
                "---\nstatus: executing\ncurrent_phase: AUTH\n---\n",
            ),
            (
                "ROADMAP.md",
                "# Roadmap\n\n### Phase AUTH: Login\n\n### Phase PRODUCT-BOUNDARY: Edges\n",
            ),
            ("phases/CCM-AUTH-login/AUTH-CONTEXT.md", "# c\n"),
        ]);
        let planning = dir.path().join(".planning");
        assert_eq!(state.active_phase_id(), "AUTH");
        assert_eq!(
            resolve_active_phase_dir(&planning, &state),
            planning.join("phases/CCM-AUTH-login")
        );
    }

    #[test]
    fn resolve_active_phase_dir_finds_a_bracket_phase_directory() {
        let (dir, state) = parsed_planning(&[
            (
                "config.json",
                r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            ),
            (
                "STATE.md",
                "---\nstatus: executing\nmilestone: v2.0\ncurrent_phase: 05\n---\n",
            ),
            (
                "ROADMAP.md",
                "# Roadmap\n\n## v2.0\n\n### [GSD.02] 05: Real work\n",
            ),
            ("phases/GSD.02-05-real-work/05-CONTEXT.md", "# c\n"),
            ("phases/GSD.01-05-old/05-CONTEXT.md", "# c\n"),
        ]);
        let planning = dir.path().join(".planning");
        assert_eq!(
            resolve_active_phase_dir(&planning, &state),
            planning.join("phases/GSD.02-05-real-work")
        );
    }

    #[test]
    fn resolve_active_phase_dir_is_the_root_for_a_custom_project_with_no_directory() {
        let (dir, state) = parsed_planning(&[
            (
                "config.json",
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            ),
            ("ROADMAP.md", "# Roadmap\n\n### Phase AUTH: Login\n"),
        ]);
        let planning = dir.path().join(".planning");
        assert_eq!(resolve_active_phase_dir(&planning, &state), planning);
    }

    fn raw_names(entries: &[BrowserEntry]) -> Vec<String> {
        entries
            .iter()
            // A test ORACLE comparing names, not a render.
            .map(|e| e.name.as_raw_for_logic_only().to_string())
            .collect()
    }

    #[test]
    fn list_docs_dir_equals_list_dir_for_a_flat_planning_root() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("phases")).unwrap();
        fs::write(dir.path().join("ROADMAP.md"), "x").unwrap();
        fs::write(dir.path().join("STATE.md"), "x").unwrap();
        assert_eq!(
            list_docs_dir(dir.path(), Some(dir.path())),
            list_dir(dir.path())
        );
        assert_eq!(list_docs_dir(dir.path(), None), list_dir(dir.path()));
    }

    #[test]
    fn list_docs_dir_leaves_a_non_root_dir_untouched() {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let ws_dir = planning.join("workstreams");
        assert_eq!(list_docs_dir(&ws_dir, Some(&planning)), list_dir(&ws_dir));
        let phases = planning.join("phases");
        assert_eq!(list_docs_dir(&phases, Some(&planning)), list_dir(&phases));
        // A workstream-less root with a `workstreams/` that is a plain file.
        let flat = td.path().join("flat");
        fs::create_dir_all(&flat).unwrap();
        fs::write(flat.join("workstreams"), "not a dir").unwrap();
        assert_eq!(list_docs_dir(&flat, Some(&flat)), list_dir(&flat));
    }

    #[test]
    fn list_docs_dir_adds_one_group_per_workstream_between_dirs_and_files() {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let entries = list_docs_dir(&planning, Some(&planning));
        assert_eq!(
            raw_names(&entries),
            [
                "phases",
                "workstreams",
                "v0-13-public-beta",
                "v0-14-voice-assistant",
                "ROADMAP.md",
                "STATE.md"
            ]
        );
        for (idx, name) in [(2usize, "v0-13-public-beta"), (3, "v0-14-voice-assistant")] {
            assert!(entries[idx].is_dir);
            assert_eq!(entries[idx].path, planning.join("workstreams").join(name));
        }
        // Every root entry from before is still listed.
        for before in list_dir(&planning) {
            assert!(entries.contains(&before), "lost {:?}", before.name);
        }
    }

    #[test]
    fn list_docs_dir_skips_hidden_and_non_directory_workstream_entries() {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("workstreams/alpha")).unwrap();
        fs::create_dir_all(planning.join("workstreams/.hidden")).unwrap();
        fs::write(planning.join("workstreams/notes.md"), "x").unwrap();
        let entries = list_docs_dir(&planning, Some(&planning));
        assert_eq!(raw_names(&entries), ["workstreams", "alpha"]);
    }
}
