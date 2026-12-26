//! Layer A for the pause files: `HANDOFF.json` / `HANDOFF.md` per scope, the root's
//! per-session handoffs and `phases/<p>/.continue-here.md` checkpoints (Phase 35,
//! D-05, D-06, D-10; quick task 261201-aox).
//!
//! gsd-core has no audit reader for these files, so there is no oracle to port: the
//! field set follows gsd-core's `pause-work` template (`status`, `next_action`,
//! `timestamp`, `phase`, `human_actions_pending`, `blockers`) and the reader is
//! fixture- and unit-tested only.
//!
//! # Numbered facts
//!
//! 1. **Native and capped.** Every file goes through the same containment check and
//!    `open_checked` (no final symlink, regular file, 1 MiB cap) as Layer A's other
//!    readers. A file that cannot be read is kept as an unreadable record, never
//!    dropped (fail-safe).
//! 2. **Handoffs.** Per scope (the project and each workstream) `HANDOFF.json` wins
//!    over `HANDOFF.md`; an empty or whitespace-only file is no handoff, as in
//!    `detect_handoff`. Staleness is not decided here: the record keeps its written
//!    time and Layer B compares it with the scope's `legacy_handoff_stale` (the legacy
//!    pair's own verdict, which a current per-session handoff does not clear) and
//!    the caller's `stale_days`. The root's per-session handoffs
//!    (`HANDOFF.<session_id>.json`, `HANDOFF.latest.<role_id>.json`,
//!    `HANDOFF.claimed.*`; gsd-core v1.24.0) are listed through `session_handoffs`,
//!    the enumeration and bounded read the dashboard and the prompt-input
//!    disclosure share (quick tasks 261201-89h, 261201-aox): one record per
//!    readable file, none for a refused one (upstream skips it). Layer B picks the
//!    command and the stale rule by the record's kind. A `latest` record also lists
//!    its role's `.continue-here.latest.<role_id>.md` files, found by existence only
//!    where `pause-work` writes them (quick task 261201-nhe).
//! 3. **Checkpoints.** Only phase directories of the current milestone are read. A
//!    checkpoint of a ROADMAP-complete phase, or whose `status` is terminal, is not a
//!    record.
//! 4. **Untrusted text.** Every string is project text; Layer B passes it on and the
//!    renderers escape it. The phase is reduced to a command-safe token or `""`.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::rules::is_command_token;
use super::scan::{
    contained, current_phase_dirs, open_checked, phase_of_dir, posix_relative, read_text,
};
use super::{frontmatter, Unreadable};
use crate::state_reader::phase_identity::IdentityContext;
use crate::state_reader::session_handoffs::{
    autopause_pending_records, classify_keyed_handoff_name, keyed_handoff_names,
    read_keyed_handoff, AutopausePending, KeyedHandoff,
};
use crate::state_reader::{first_content_line, ProjectState};

/// The most entries read from one `human_actions_pending` or `blockers` list.
const MAX_ENTRIES: usize = 200;

/// Frontmatter statuses that end a checkpoint ([INFERRED] A8).
const TERMINAL_STATUSES: [&str; 4] = ["complete", "completed", "resolved", "done"];

/// One entry of a handoff list: its name and the text that explains it.
pub(super) type Entry = (String, Option<String>);

/// One non-empty `HANDOFF.json` or `HANDOFF.md`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct HandoffRecord {
    /// POSIX path relative to the project root.
    pub rel_path: String,
    /// The workstream directory name, `None` for the project's own tree.
    pub workstream: Option<String>,
    /// Lower-cased `status`, `unknown` when absent (always for HANDOFF.md).
    pub status: String,
    /// `next_action` (JSON) or the first content line (MD).
    pub next_action: Option<String>,
    /// The `phase` when it is a command-safe token, else `""`.
    pub phase: String,
    pub actions: Vec<Entry>,
    pub blockers: Vec<Entry>,
    /// The JSON `timestamp`.
    pub written: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub unreadable: bool,
    /// The per-session kind of a root `HANDOFF.<...>.json`, `None` for the
    /// legacy `HANDOFF.json` / `HANDOFF.md` pair.
    pub keyed: Option<KeyedHandoff>,
    /// POSIX paths relative to the project root of the role's
    /// `.continue-here.latest.<role_id>.md` files, in byte order. Filled only for a
    /// `latest` record (quick task 261201-nhe, I-nhe-4, I-nhe-5).
    pub continue_here: Vec<String>,
    /// `(POSIX path relative to the project root, created_at)` of every
    /// `.planning/autopause/pending.<pid>.json` naming this record's role, in
    /// byte order (gsd-core ADR-7025, quick task 261212-fpy). Filled only for a
    /// `latest` record. Freshness is not decided here: Layer B compares
    /// `created_at` with its own clock, as it does staleness. Nothing else of the
    /// autopause record is read, and none of it reaches `ProjectState`, so the
    /// prompt-input disclosure list needs no entry.
    pub autopause_pending: Vec<(String, DateTime<Utc>)>,
}

/// One `.continue-here.md` of an open phase.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CheckpointRecord {
    /// POSIX path relative to the project root.
    pub rel_path: String,
    pub workstream: Option<String>,
    /// The phase directory's leading token.
    pub phase: String,
    pub phase_dir: String,
    /// Lower-cased `status`, `unknown` when absent.
    pub status: String,
    /// Frontmatter `phase`, else the directory name.
    pub name: String,
    pub written: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub unreadable: bool,
}

/// A file's text and modification time.
type FileText = (String, Option<DateTime<Utc>>);

/// The text of one file under `tree`, or why it is not available. `Ok(None)` means
/// the file is absent or escapes the tree (treated as absent).
fn read_contained(root_real: &Path, tree: &Path, path: &Path) -> Result<Option<FileText>, ()> {
    let Some(real) = contained(root_real, tree, path) else {
        return Ok(None);
    };
    let opened = open_checked(&real).map_err(|_: Unreadable| ())?;
    let modified = opened.modified;
    let text = read_text(opened.file).map_err(|_: Unreadable| ())?;
    Ok(Some((text, modified)))
}

fn entries(value: Option<&Value>, name_key: &str, reason_key: &str) -> Vec<Entry> {
    let Some(Value::Array(list)) = value else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| match entry {
            Value::String(text) => {
                let text = text.trim();
                (!text.is_empty()).then(|| (text.to_owned(), None))
            }
            Value::Object(map) => {
                let field = |key: &str| {
                    map.get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                };
                field(name_key).map(|name| (name, field(reason_key)))
            }
            _ => None,
        })
        .take(MAX_ENTRIES)
        .collect()
}

/// The `phase` value as a command-safe token, or `""`: a numeric token as written
/// (byte-identical), else the id the scope's identity context resolves (a declared
/// custom id, or a canonical bracket key; 40 D-15). Anything the reader cannot
/// validate (`x;y`, the display form `[GSD.02] 05`) is `""`.
fn phase_token(value: Option<&Value>, identity: &IdentityContext) -> String {
    let text = match value {
        Some(Value::String(text)) => text.trim().to_owned(),
        Some(Value::Number(number)) => number.to_string(),
        _ => return String::new(),
    };
    if is_command_token(&text) {
        text
    } else {
        identity.resolve(&text).unwrap_or_default()
    }
}

fn unreadable_handoff(rel_path: String, workstream: Option<String>) -> HandoffRecord {
    HandoffRecord {
        rel_path,
        workstream,
        status: "unknown".to_owned(),
        next_action: None,
        phase: String::new(),
        actions: Vec::new(),
        blockers: Vec::new(),
        written: None,
        modified: None,
        unreadable: true,
        keyed: None,
        continue_here: Vec::new(),
        autopause_pending: Vec::new(),
    }
}

fn parse_json(
    text: &str,
    rel_path: String,
    workstream: Option<String>,
    modified: Option<DateTime<Utc>>,
    identity: &IdentityContext,
) -> HandoffRecord {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return unreadable_handoff(rel_path, workstream);
    };
    handoff_from_value(&value, rel_path, workstream, modified, None, identity)
}

/// The record of a parsed handoff body (a non-object value reads as no fields).
fn handoff_from_value(
    value: &Value,
    rel_path: String,
    workstream: Option<String>,
    modified: Option<DateTime<Utc>>,
    keyed: Option<KeyedHandoff>,
    identity: &IdentityContext,
) -> HandoffRecord {
    let text_of = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    HandoffRecord {
        status: text_of("status").map_or_else(|| "unknown".to_owned(), |s| s.to_lowercase()),
        next_action: text_of("next_action"),
        phase: phase_token(value.get("phase"), identity),
        actions: entries(value.get("human_actions_pending"), "action", "context"),
        blockers: entries(value.get("blockers"), "description", "workaround"),
        written: text_of("timestamp").and_then(|stamp| frontmatter::moment(&stamp)),
        rel_path,
        workstream,
        modified,
        unreadable: false,
        keyed,
        continue_here: Vec::new(),
        autopause_pending: Vec::new(),
    }
}

fn parse_markdown(
    text: &str,
    rel_path: String,
    workstream: Option<String>,
    modified: Option<DateTime<Utc>>,
) -> HandoffRecord {
    HandoffRecord {
        rel_path,
        workstream,
        status: "unknown".to_owned(),
        next_action: first_content_line(text).map(str::to_owned),
        phase: String::new(),
        actions: Vec::new(),
        blockers: Vec::new(),
        written: None,
        modified,
        unreadable: false,
        keyed: None,
        continue_here: Vec::new(),
        autopause_pending: Vec::new(),
    }
}

/// The scope trees of the project: the planning directory and each workstream's.
fn trees<'a>(
    planning_dir: &'a Path,
    state: &'a ProjectState,
) -> impl Iterator<Item = (Option<&'a str>, std::path::PathBuf, &'a ProjectState)> {
    state.scopes().map(move |(workstream, scope)| {
        let tree = match workstream {
            None => planning_dir.to_path_buf(),
            Some(stream) => planning_dir.join("workstreams").join(&stream.name),
        };
        (workstream.map(|stream| stream.name.as_str()), tree, scope)
    })
}

/// D-05, D-10: the handoff of the project's own tree and of each workstream.
pub(super) fn read_handoffs(planning_dir: &Path, state: &ProjectState) -> Vec<HandoffRecord> {
    let root = planning_dir.parent().unwrap_or(planning_dir);
    let Ok(root_real) = planning_dir.canonicalize() else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for (workstream, tree, scope) in trees(planning_dir, state) {
        let workstream = workstream.map(str::to_owned);
        for (name, json) in [("HANDOFF.json", true), ("HANDOFF.md", false)] {
            let path = tree.join(name);
            let rel_path = posix_relative(root, &path);
            match read_contained(&root_real, &tree, &path) {
                Ok(None) => {}
                Ok(Some((text, modified))) => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    records.push(if json {
                        parse_json(
                            &text,
                            rel_path,
                            workstream.clone(),
                            modified,
                            &scope.identity,
                        )
                    } else {
                        parse_markdown(&text, rel_path, workstream.clone(), modified)
                    });
                    break;
                }
                Err(()) => {
                    // The file exists but cannot be read: it is still a pause.
                    records.push(unreadable_handoff(rel_path, workstream.clone()));
                    break;
                }
            }
        }
    }
    records.extend(read_keyed_records(planning_dir, root, state));
    records
}

/// The root's per-session handoffs (quick task 261201-aox, I-aox-1, I-aox-3,
/// I-aox-5): the first 64 grammar-valid names in byte order, one record per
/// readable JSON object, none for a refused one. Root only: upstream writes them
/// to the project-root `.planning/` and never to a workstream. A `latest` record
/// also lists its role's continue-here files (quick task 261201-nhe, I-nhe-5:
/// upstream's `companionOf` ties that companion to the `latest` kind only).
fn read_keyed_records(
    planning_dir: &Path,
    root: &Path,
    state: &ProjectState,
) -> Vec<HandoffRecord> {
    let mut dirs: Option<Vec<PathBuf>> = None;
    // Read once per parse, and only when a `latest` record asks.
    let mut pending: Option<Vec<AutopausePending>> = None;
    keyed_handoff_names(planning_dir)
        .into_iter()
        .filter_map(|name| {
            let kind = classify_keyed_handoff_name(&name)?;
            let path = planning_dir.join(&name);
            let map = read_keyed_handoff(&path)?;
            let modified = std::fs::symlink_metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .map(DateTime::<Utc>::from);
            let (continue_here, autopause_pending) = match &kind {
                KeyedHandoff::Latest { role_id } => {
                    let dirs = dirs.get_or_insert_with(|| continue_here_dirs(planning_dir, state));
                    let pending =
                        pending.get_or_insert_with(|| autopause_pending_records(planning_dir));
                    (
                        role_continue_here_files(dirs, root, role_id),
                        pending
                            .iter()
                            .filter(|record| &record.role_id == role_id)
                            .map(|record| {
                                (
                                    posix_relative(
                                        root,
                                        &planning_dir.join("autopause").join(&record.name),
                                    ),
                                    record.created_at,
                                )
                            })
                            .collect(),
                    )
                }
                _ => (Vec::new(), Vec::new()),
            };
            let mut record = handoff_from_value(
                &Value::Object(map),
                posix_relative(root, &path),
                None,
                modified,
                Some(kind),
                &state.identity,
            );
            record.continue_here = continue_here;
            record.autopause_pending = autopause_pending;
            Some(record)
        })
        .collect()
}

/// The candidate directories of a role's `.continue-here.latest.<role_id>.md`: where
/// gsd-core's `pause-work` writes it (workflows/pause-work.md:38-43 and :161):
/// `.planning/`, `.planning/sketches/`, `.planning/deliberations/`, each directory
/// under `.planning/spikes/` and each directory under `<tree>/phases/` for the
/// project's tree and every workstream's. The resume glob's wider reach and
/// `state sessions`' root-only check are not followed: the first lists places the
/// pause never writes, the second misses the phase directory where the pause
/// usually writes it (quick task 261201-nhe, I-nhe-4). Only real directories are
/// entered, never a symlink (I-nhe-8).
fn continue_here_dirs(planning_dir: &Path, state: &ProjectState) -> Vec<PathBuf> {
    let mut dirs = vec![planning_dir.to_path_buf()];
    for name in ["sketches", "deliberations"] {
        let dir = planning_dir.join(name);
        if is_real_dir(&dir) {
            dirs.push(dir);
        }
    }
    dirs.extend(child_dirs(&planning_dir.join("spikes")));
    for (_, tree, _) in trees(planning_dir, state) {
        if is_real_dir(&tree) {
            dirs.extend(child_dirs(&tree.join("phases")));
        }
    }
    dirs
}

/// Whether `path` is a directory itself (not a symlink to one).
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The real (non-symlink) directories directly under `dir`; empty when `dir` is not
/// a real directory or cannot be read.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    if !is_real_dir(dir) {
        return Vec::new();
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// The role's continue-here files among `dirs`: regular files only (a symlink or a
/// directory is not listed), POSIX paths relative to `root`, sorted. Nothing is
/// opened or read. `role_id` already passed the role-id grammar, so the name is one
/// plain path component.
fn role_continue_here_files(dirs: &[PathBuf], root: &Path, role_id: &str) -> Vec<String> {
    let name = format!(".continue-here.latest.{role_id}.md");
    let mut found: Vec<String> = dirs
        .iter()
        .map(|dir| dir.join(&name))
        .filter(|path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file()))
        .map(|path| posix_relative(root, &path))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// D-06: the open `.continue-here.md` checkpoints of the current milestone's phases.
pub(super) fn read_checkpoints(planning_dir: &Path, state: &ProjectState) -> Vec<CheckpointRecord> {
    let root = planning_dir.parent().unwrap_or(planning_dir);
    let Ok(root_real) = planning_dir.canonicalize() else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for (workstream, tree, scope) in trees(planning_dir, state) {
        let phases_dir = tree.join("phases");
        for dir in current_phase_dirs(&phases_dir, scope) {
            let phase = phase_of_dir(scope, &dir);
            if scope
                .roadmap_phase(&phase)
                .is_some_and(|roadmap| roadmap.completed)
            {
                continue;
            }
            let phase_path = phases_dir.join(&dir);
            let path = phase_path.join(".continue-here.md");
            let rel_path = posix_relative(root, &path);
            let mut record = CheckpointRecord {
                rel_path,
                workstream: workstream.map(str::to_owned),
                phase,
                phase_dir: dir.clone(),
                status: "unknown".to_owned(),
                name: dir,
                written: None,
                modified: None,
                unreadable: false,
            };
            match read_contained(&root_real, &phase_path, &path) {
                Ok(None) => continue,
                Err(()) => record.unreadable = true,
                Ok(Some((text, modified))) => {
                    record.modified = modified;
                    let map = frontmatter::extract(&text);
                    if let Some(status) = frontmatter::fm_str(&map, "status")
                        .map(|s| s.trim().to_lowercase())
                        .filter(|s| !s.is_empty())
                    {
                        record.status = status;
                    }
                    if TERMINAL_STATUSES.contains(&record.status.as_str()) {
                        continue;
                    }
                    if let Some(name) = frontmatter::fm_str(&map, "phase")
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                    {
                        record.name = name;
                    }
                    record.written = frontmatter::fm_str(&map, "last_updated")
                        .and_then(|stamp| frontmatter::moment(&stamp));
                }
            }
            records.push(record);
        }
    }
    records
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::parse_project_state;
    use std::fs;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        write(
            &planning.join("ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [x] **Phase 01: Done** - x\n- [ ] **Phase 02: Open** - y\n\n### Phase 01: Done\n\n**Goal**: g\n\n### Phase 02: Open\n\n**Goal**: g\n",
        );
        write(
            &planning.join("STATE.md"),
            "---\nstatus: in_progress\n---\n",
        );
        dir
    }

    fn handoffs(root: &Path) -> Vec<HandoffRecord> {
        let planning = root.join(".planning");
        let state = parse_project_state(&planning);
        read_handoffs(&planning, &state)
    }

    fn checkpoints(root: &Path) -> Vec<CheckpointRecord> {
        let planning = root.join(".planning");
        let state = parse_project_state(&planning);
        read_checkpoints(&planning, &state)
    }

    #[test]
    fn the_next_action_of_a_markdown_handoff_is_behind_its_frontmatter() {
        let next = |text: &str| parse_markdown(text, String::new(), None, None).next_action;
        for (text, expected) in [
            (
                "---\nstatus: paused\n---\n\n# Handoff\n\n  Resume at step 3\n",
                Some("Resume at step 3"),
            ),
            ("---\nstatus: paused\n---\n", None),
            ("---\nstatus: paused\n", Some("---")),
            ("Do it\n---\n", Some("Do it")),
        ] {
            assert_eq!(next(text).as_deref(), expected, "{text:?}");
        }
    }

    #[test]
    fn json_wins_over_markdown_and_an_empty_file_is_nothing() {
        let dir = project();
        let planning = dir.path().join(".planning");
        write(&planning.join("HANDOFF.json"), "  \n");
        write(&planning.join("HANDOFF.md"), "# Handoff\n\nResume here\n");
        let found = handoffs(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rel_path, ".planning/HANDOFF.md");
        assert_eq!(found[0].next_action.as_deref(), Some("Resume here"));
        assert_eq!(found[0].status, "unknown");
        write(&planning.join("HANDOFF.json"), "{\"status\": \"Paused\"}");
        let found = handoffs(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rel_path, ".planning/HANDOFF.json");
        assert_eq!(found[0].status, "paused");
    }

    #[test]
    fn invalid_json_is_an_unreadable_record() {
        let dir = project();
        write(&dir.path().join(".planning/HANDOFF.json"), "{not json");
        let found = handoffs(dir.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].unreadable);
        assert!(found[0].actions.is_empty());
    }

    #[test]
    fn the_size_cap_is_one_mebibyte_inclusive() {
        let dir = project();
        let path = dir.path().join(".planning/HANDOFF.json");
        let mut text = String::from("{\"status\":\"paused\"}");
        text.push_str(&" ".repeat((1 << 20) - text.len()));
        assert_eq!(text.len(), 1 << 20);
        write(&path, &text);
        let found = handoffs(dir.path());
        assert!(!found[0].unreadable);
        assert_eq!(found[0].status, "paused");
        text.push(' ');
        write(&path, &text);
        let found = handoffs(dir.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].unreadable);
        assert_eq!(found[0].status, "unknown");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_handoff_is_never_followed_out_of_the_tree() {
        let dir = project();
        let outside = tempfile::tempdir().unwrap();
        write(
            &outside.path().join("secret.json"),
            "{\"status\":\"paused\"}",
        );
        std::os::unix::fs::symlink(
            outside.path().join("secret.json"),
            dir.path().join(".planning/HANDOFF.json"),
        )
        .unwrap();
        assert!(handoffs(dir.path()).is_empty());
    }

    #[test]
    fn the_phase_is_a_token_or_empty() {
        for (raw, expect) in [
            ("4", "4"),
            ("\"04\"", "04"),
            ("\"../x\"", ""),
            ("\"Phase 12\"", ""),
            ("null", ""),
        ] {
            let dir = project();
            write(
                &dir.path().join(".planning/HANDOFF.json"),
                &format!("{{\"phase\": {raw}}}"),
            );
            assert_eq!(handoffs(dir.path())[0].phase, expect, "{raw}");
        }
    }

    #[test]
    fn actions_and_blockers_read_objects_and_strings() {
        let dir = project();
        write(
            &dir.path().join(".planning/HANDOFF.json"),
            r#"{"human_actions_pending":[{"action":"Pair it","context":"bench"},"Call the vendor",7],
                "blockers":[], "timestamp":"2026-05-14T09:04:46.076Z"}"#,
        );
        let found = &handoffs(dir.path())[0];
        assert_eq!(
            found.actions,
            vec![
                ("Pair it".to_owned(), Some("bench".to_owned())),
                ("Call the vendor".to_owned(), None)
            ]
        );
        assert!(found.blockers.is_empty());
        assert!(found.written.is_some());
        write(
            &dir.path().join(".planning/HANDOFF.json"),
            r#"{"blockers":[{"description":"No key","workaround":"sandbox"}],"timestamp":"2026-05-14"}"#,
        );
        let found = &handoffs(dir.path())[0];
        assert_eq!(
            found.blockers,
            vec![("No key".to_owned(), Some("sandbox".to_owned()))]
        );
        assert_eq!(
            found.written.unwrap().to_rfc3339(),
            "2026-05-14T00:00:00+00:00"
        );
    }

    fn keyed_records(root: &Path) -> Vec<HandoffRecord> {
        handoffs(root)
            .into_iter()
            .filter(|record| record.keyed.is_some())
            .collect()
    }

    #[test]
    fn a_keyed_record_carries_its_kind_and_fields() {
        let dir = project();
        let planning = dir.path().join(".planning");
        write(
            &planning.join("HANDOFF.latest.coordinator.json"),
            r#"{"status":"Paused","phase":"02","next_action":"Ship it",
                "human_actions_pending":[{"action":"Approve","context":"owner"}],
                "blockers":[{"description":"CI red","workaround":"rerun"}],
                "timestamp":"2026-11-10T00:00:00.000Z"}"#,
        );
        write(&planning.join("HANDOFF.s1.json"), "{}");
        let found = keyed_records(dir.path());
        assert_eq!(found.len(), 2);
        let latest = &found[0];
        assert_eq!(latest.rel_path, ".planning/HANDOFF.latest.coordinator.json");
        assert_eq!(latest.workstream, None);
        assert_eq!(latest.status, "paused");
        assert_eq!(latest.phase, "02");
        assert_eq!(latest.next_action.as_deref(), Some("Ship it"));
        assert_eq!(
            latest.actions,
            vec![("Approve".to_owned(), Some("owner".to_owned()))]
        );
        assert_eq!(
            latest.blockers,
            vec![("CI red".to_owned(), Some("rerun".to_owned()))]
        );
        assert!(latest.written.is_some() && latest.modified.is_some());
        assert!(!latest.unreadable);
        assert_eq!(
            latest.keyed,
            Some(KeyedHandoff::Latest {
                role_id: "coordinator".to_owned()
            })
        );
        let session = &found[1];
        assert_eq!(session.rel_path, ".planning/HANDOFF.s1.json");
        assert_eq!(session.status, "unknown");
        assert!(session.actions.is_empty() && session.blockers.is_empty());
        assert_eq!(session.keyed, Some(KeyedHandoff::Session));
    }

    #[test]
    fn refused_keyed_handoffs_list_nothing() {
        let dir = project();
        let planning = dir.path().join(".planning");
        write(&planning.join("HANDOFF.s1.json"), "[1]");
        write(&planning.join("HANDOFF.s2.json"), "not json");
        write(&planning.join("HANDOFF.s3.json"), "");
        fs::create_dir_all(planning.join("HANDOFF.s4.json")).unwrap();
        let mut big = String::from(r#"{"pad":""#);
        big.push_str(&"x".repeat(256 * 1024));
        big.push_str(r#""}"#);
        write(&planning.join("HANDOFF.s5.json"), &big);
        write(&planning.join("HANDOFF.latest.json"), "{}");
        write(&planning.join("HANDOFF.s6.json.bak"), "{}");
        #[cfg(unix)]
        {
            write(&planning.join("target.json"), r#"{"next_action":"x"}"#);
            std::os::unix::fs::symlink(
                planning.join("target.json"),
                planning.join("HANDOFF.s7.json"),
            )
            .unwrap();
        }
        assert!(keyed_records(dir.path()).is_empty());
        // The legacy pair is unaffected: none of these is `HANDOFF.json`.
        assert!(handoffs(dir.path()).is_empty());
    }

    #[test]
    fn keyed_handoffs_are_read_in_the_root_only() {
        let dir = project();
        let planning = dir.path().join(".planning");
        write(
            &planning.join("workstreams/a/STATE.md"),
            "---\nstatus: in_progress\n---\n",
        );
        write(
            &planning.join("workstreams/a/ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase 01: Open** - y\n\n### Phase 01: Open\n\n**Goal**: g\n",
        );
        write(&planning.join("HANDOFF.s1.json"), "{}");
        write(&planning.join("workstreams/a/HANDOFF.s9.json"), "{}");
        let found = keyed_records(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rel_path, ".planning/HANDOFF.s1.json");
        assert_eq!(found[0].workstream, None);
    }

    #[test]
    fn a_role_slot_lists_only_its_own_roles_pending_autopause_records() {
        let body = |role: &str, created: &str| {
            format!(r#"{{"role_id":"{role}","created_at":"{created}","handoff":"x"}}"#)
        };
        let dir = project();
        let planning = dir.path().join(".planning");
        write(&planning.join("HANDOFF.latest.coordinator.json"), "{}");
        write(&planning.join("HANDOFF.latest.reviewer.json"), "{}");
        write(&planning.join("HANDOFF.s1.json"), "{}");
        write(
            &planning.join("autopause/pending.4242.json"),
            &body("coordinator", "2026-12-12T10:00:00.000Z"),
        );
        write(
            &planning.join("autopause/pending.7.json"),
            &body("reviewer", "2026-12-12T10:01:00Z"),
        );
        write(
            &planning.join("autopause/pending.4242.claimed.json"),
            &body("coordinator", "2026-12-12T10:00:00Z"),
        );
        write(&planning.join("autopause/resumed.4242.json"), "{}");
        let found = keyed_records(dir.path());
        let of = |file: &str| {
            found
                .iter()
                .find(|record| record.rel_path == file)
                .unwrap()
                .autopause_pending
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of(".planning/HANDOFF.latest.coordinator.json"),
            [".planning/autopause/pending.4242.json"]
        );
        assert_eq!(
            of(".planning/HANDOFF.latest.reviewer.json"),
            [".planning/autopause/pending.7.json"]
        );
        assert!(of(".planning/HANDOFF.s1.json").is_empty());
        let created = found
            .iter()
            .find(|r| r.rel_path == ".planning/HANDOFF.latest.coordinator.json")
            .unwrap()
            .autopause_pending[0]
            .1;
        assert_eq!(
            created,
            DateTime::parse_from_rfc3339("2026-12-12T10:00:00Z")
                .unwrap()
                .with_timezone(&Utc)
        );
    }

    #[test]
    fn a_role_slot_lists_its_continue_here_files_where_pause_work_writes_them() {
        const NAME: &str = ".continue-here.latest.coordinator.md";
        let dir = project();
        let planning = dir.path().join(".planning");
        write(
            &planning.join("workstreams/a/STATE.md"),
            "---\nstatus: in_progress\n---\n",
        );
        write(
            &planning.join("workstreams/a/ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase 01: Open** - y\n\n### Phase 01: Open\n\n**Goal**: g\n",
        );
        write(&planning.join("HANDOFF.latest.coordinator.json"), "{}");
        write(&planning.join("HANDOFF.s1.json"), "{}");
        write(&planning.join("HANDOFF.claimed.coordinator.s2.json"), "{}");
        for place in [
            "",
            "sketches/",
            "deliberations/",
            "spikes/SPIKE-001/",
            "phases/02-open/",
            "workstreams/a/phases/01-open/",
        ] {
            write(&planning.join(format!("{place}{NAME}")), "x");
        }
        // Not pause-work locations, other roles, the legacy name, a directory.
        write(&planning.join(format!("quick/x/{NAME}")), "x");
        write(
            &planning.join("phases/02-open/.continue-here.latest.other.md"),
            "x",
        );
        write(&planning.join("phases/02-open/.continue-here.md"), "x");
        fs::create_dir_all(planning.join(format!("phases/03-x/{NAME}"))).unwrap();
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            write(&outside.path().join("real.md"), "x");
            write(&outside.path().join(NAME), "x");
            fs::create_dir_all(planning.join("phases/04-y")).unwrap();
            std::os::unix::fs::symlink(
                outside.path().join("real.md"),
                planning.join(format!("phases/04-y/{NAME}")),
            )
            .unwrap();
            std::os::unix::fs::symlink(outside.path(), planning.join("phases/05-link")).unwrap();
        }
        let found = keyed_records(dir.path());
        let latest = found
            .iter()
            .find(|record| matches!(record.keyed, Some(KeyedHandoff::Latest { .. })))
            .unwrap();
        let want: Vec<String> = [
            ".planning/",
            ".planning/deliberations/",
            ".planning/phases/02-open/",
            ".planning/sketches/",
            ".planning/spikes/SPIKE-001/",
            ".planning/workstreams/a/phases/01-open/",
        ]
        .iter()
        .map(|place| format!("{place}{NAME}"))
        .collect();
        assert_eq!(latest.continue_here, want);
        assert_eq!(found.len(), 3);
        for record in found.iter().filter(|r| r.keyed != latest.keyed) {
            assert!(record.continue_here.is_empty(), "{}", record.rel_path);
        }
    }

    #[test]
    fn the_first_64_keyed_names_are_read_and_a_refused_one_uses_its_slot() {
        let dir = project();
        let planning = dir.path().join(".planning");
        for i in 0..=64 {
            let path = planning.join(format!("HANDOFF.k{i:02}.json"));
            if i == 0 {
                fs::create_dir_all(&path).unwrap();
            } else {
                write(&path, "{}");
            }
        }
        let found = keyed_records(dir.path());
        assert_eq!(found.len(), 63);
        assert_eq!(found[0].rel_path, ".planning/HANDOFF.k01.json");
        assert_eq!(found[62].rel_path, ".planning/HANDOFF.k63.json");
    }

    #[test]
    fn checkpoint_statuses_and_milestone_filter() {
        let dir = project();
        let phases = dir.path().join(".planning/phases");
        write(
            &phases.join("01-done/.continue-here.md"),
            "---\nstatus: x\n---\n",
        );
        write(
            &phases.join("02-open/.continue-here.md"),
            "---\nphase: 02-open\nstatus: planning_incomplete\nlast_updated: 2026-11-01T00:00:00Z\n---\n",
        );
        write(
            &phases.join("07-outside/.continue-here.md"),
            "---\nstatus: x\n---\n",
        );
        let found = checkpoints(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].phase, "02");
        assert_eq!(found[0].status, "planning_incomplete");
        assert!(found[0].written.is_some());
        for status in ["complete", "Completed", "resolved", "done"] {
            write(
                &phases.join("02-open/.continue-here.md"),
                &format!("---\nstatus: {status}\n---\n"),
            );
            assert!(checkpoints(dir.path()).is_empty(), "{status}");
        }
        write(
            &phases.join("02-open/.continue-here.md"),
            "no frontmatter\n",
        );
        let found = checkpoints(dir.path());
        assert_eq!(found[0].status, "unknown");
        assert_eq!(found[0].name, "02-open");
    }

    #[test]
    fn an_unreadable_checkpoint_is_kept() {
        let dir = project();
        let path = dir
            .path()
            .join(".planning/phases/02-open/.continue-here.md");
        write(&path, &"x".repeat((1 << 20) + 1));
        let found = checkpoints(dir.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].unreadable);
    }

    /// A custom project declaring `AUTH`, and a bracket project (`GSD`, v2.0)
    /// declaring `[GSD.02] 05`.
    fn identity_project(bracket: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        if bracket {
            write(
                &planning.join("config.json"),
                r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            );
            write(
                &planning.join("ROADMAP.md"),
                "# Roadmap\n\n## [GSD.02] v2.0 — X\n\n- [ ] **[GSD.02] 05: Real** - r\n\n### [GSD.02] 05: Real\n\n**Goal**: r\n",
            );
            write(
                &planning.join("STATE.md"),
                "---\nmilestone: v2.0\nstatus: in_progress\n---\n",
            );
        } else {
            write(
                &planning.join("config.json"),
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            );
            write(
                &planning.join("ROADMAP.md"),
                "# Roadmap\n\n## Phases\n\n- [ ] **Phase AUTH: Login** - a\n\n### Phase AUTH: Login\n\n**Goal**: a\n",
            );
            write(
                &planning.join("STATE.md"),
                "---\nstatus: in_progress\n---\n",
            );
        }
        dir
    }

    #[test]
    fn a_handoff_phase_is_a_numeric_token_a_declared_id_or_nothing() {
        let custom = identity_project(false);
        let planning = custom.path().join(".planning");
        for (phase, want) in [
            ("AUTH", "AUTH"),
            ("auth", "AUTH"),
            ("12", "12"),
            ("x;y", ""),
            ("-rf", ""),
            ("NOPE", ""),
        ] {
            write(
                &planning.join("HANDOFF.json"),
                &format!(r#"{{"status":"paused","phase":"{phase}"}}"#),
            );
            assert_eq!(handoffs(custom.path())[0].phase, want, "{phase}");
        }
        let bracket = identity_project(true);
        let planning = bracket.path().join(".planning");
        for (phase, want) in [
            ("GSD.02-05", "GSD.02-05"),
            ("05", "05"),
            ("[GSD.02] 05", ""),
            ("x;y", ""),
        ] {
            write(
                &planning.join("HANDOFF.json"),
                &format!(r#"{{"status":"paused","phase":"{phase}"}}"#),
            );
            assert_eq!(handoffs(bracket.path())[0].phase, want, "{phase}");
        }
    }

    #[test]
    fn a_checkpoint_attributes_to_the_directory_s_declared_phase() {
        let custom = identity_project(false);
        write(
            &custom
                .path()
                .join(".planning/phases/CCM-AUTH-login/.continue-here.md"),
            "---\nstatus: paused\n---\n",
        );
        let found = checkpoints(custom.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].phase, "AUTH");
        let bracket = identity_project(true);
        write(
            &bracket
                .path()
                .join(".planning/phases/GSD.02-05-real/.continue-here.md"),
            "---\nstatus: paused\n---\n",
        );
        let found = checkpoints(bracket.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].phase, "GSD.02-05");
    }
}
