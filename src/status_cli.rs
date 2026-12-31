//! `status --json [project...]` (schema: docs/SCRIPTING.md). Writes nothing: no log file, and the
//! registry is read without the pruning loader, which saves.
//! Project text is escaped and capped, paths are raw, artifact prose never appears.

use std::path::{Path, PathBuf};

use gsd_meta_manager::config::{load_config, Config};
use gsd_meta_manager::driver::router;
use gsd_meta_manager::session_detector::{detect_sessions, ClaudeSession, SessionKind};
use gsd_meta_manager::state_reader::disk_status::VerificationStatus;
use gsd_meta_manager::state_reader::owner_items::{read_owner_digest, OwnerDigest};
use gsd_meta_manager::state_reader::{parse_project_state, ProjectState};
use gsd_meta_manager::text::{cap_rendered as cap, terminal_capped as text};
use serde_json::{json, Value};

use crate::cli_targets::{self, fail, map_slots, out_line, slots, Slot};
use crate::next_cli;

const SCHEMA: &str = "gsd-meta-manager/status";

/// Bumped on any rename, removal or type change; new keys need no bump.
const SCHEMA_VERSION: u64 = 1;

fn opt_text(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| text(value))
}

fn milestone_json(state: &ProjectState) -> Value {
    json!({
        "version": opt_text(&state.milestone),
        "name": state
            .milestone_name
            .as_ref()
            .filter(|name| !name.as_raw_for_logic_only().trim().is_empty())
            .map(|name| cap(name.shown())),
        "status": opt_text(&state.status),
    })
}

/// `None` unless STATE.md or the disk frontier names a phase, so the `completed_phases + 1`
/// fallback is never reported. `display_id` appears only for bracket phases, never as `null`.
fn phase_json(state: &ProjectState) -> Option<Value> {
    if state.state_md_phase_number.is_none()
        && state.current_phase_number.is_none()
        && state.state_md_phase_id.is_none()
        && state.current_phase_id.is_none()
    {
        return None;
    }
    let id = state.active_phase_id();
    let name = state
        .roadmap_phase(&id)
        .and_then(|phase| opt_text(&phase.name))
        .or_else(|| opt_text(&state.current_phase_name));
    let disk = state.disk_status_for(&id);
    let mut phase = json!({
        "id": text(&id),
        "name": name,
        "status": disk.map(|d| router::status_token(d.status)),
        "verification": disk.map(|d| text(d.verification_status.as_str())),
        "uat": disk.map(|d| text(d.uat_status.as_str())),
    });
    if let (Some(display), Some(object)) = (state.identity.display_id(&id), phase.as_object_mut()) {
        object.insert("display_id".to_string(), json!(text(&display)));
    }
    Some(phase)
}

fn progress_json(state: &ProjectState) -> Value {
    let progress = state.phase_progress();
    json!({
        "phases_done": progress.done,
        "phases_total": progress.total,
    })
}

fn warnings_json(state: &ProjectState) -> Vec<&'static str> {
    let mut warnings = Vec::new();
    if state.state_md_unreadable {
        warnings.push("state_md_unreadable");
    }
    if state.state_md_recovered {
        warnings.push("state_md_recovered");
    }
    warnings
}

/// `display_id` is added only for a bracket phase.
fn attention_item(
    kind: &str,
    phase: Option<&str>,
    workstream: Option<&str>,
    status: Option<String>,
    display_id: Option<String>,
) -> Value {
    let mut item = json!({
        "kind": kind,
        "phase": phase.map(text),
        "workstream": workstream.map(text),
        "status": status,
    });
    if let (Some(display), Some(object)) = (display_id, item.as_object_mut()) {
        object.insert("display_id".to_string(), json!(text(&display)));
    }
    item
}

/// Prose is never read. `uat_outstanding` fires at most once per phase: owner-outstanding status
/// (`testing` included), or an open owner check in a non-terminal UAT.
fn attention_json(state: &ProjectState, digest: &OwnerDigest) -> Vec<Value> {
    let mut items = Vec::new();
    for (workstream, scope) in state.scopes() {
        let ws = workstream.map(|w| w.name.as_str());
        if scope.paused {
            items.push(attention_item("paused", None, ws, None, None));
        }
        if scope.external_job_waiting {
            items.push(attention_item("external_job_waiting", None, ws, None, None));
        }
        if scope.continue_here_present {
            items.push(attention_item("continue_here", None, ws, None, None));
        }
        for phase in &scope.phases {
            let Some(disk) = scope.disk_status_for(&phase.number) else {
                continue;
            };
            let id = Some(phase.number.as_str());
            let display = scope.identity.display_id(&phase.number);
            if disk.verification_status == VerificationStatus::HumanNeeded {
                items.push(attention_item(
                    "verification_human_needed",
                    id,
                    ws,
                    None,
                    display.clone(),
                ));
            }
            if disk.uat_status.is_owner_outstanding()
                || digest.has_open_uat_items(ws, &phase.number)
            {
                items.push(attention_item(
                    "uat_outstanding",
                    id,
                    ws,
                    Some(text(disk.uat_status.as_str())),
                    display.clone(),
                ));
            }
            if disk.continue_here_blocking {
                items.push(attention_item(
                    "continue_here_blocking",
                    id,
                    ws,
                    None,
                    display,
                ));
            }
        }
        for row in &scope.deferred_verification_phases {
            items.push(attention_item(
                "deferred_verification",
                Some(row),
                ws,
                None,
                scope.identity.display_id(row),
            ));
        }
    }
    items
}

fn session_json(session: &ClaudeSession) -> Value {
    let agent = match session.kind {
        SessionKind::Claude => "claude",
        SessionKind::Codex => "codex",
    };
    json!({
        "agent": agent,
        "pid": session.pid,
        "session_id": session.session_id.as_ref().map(|id| cap(id.shown())),
        "cwd": session.working_dir.display().to_string(),
        "tty": session.tty,
    })
}

/// Whole path components, so `/x/foo` never claims `/x/foobar`; the deepest root wins.
fn owning_root<'a>(cwd: &Path, roots: &'a [PathBuf]) -> Option<&'a Path> {
    roots
        .iter()
        .filter(|root| cwd.starts_with(root))
        .max_by_key(|root| root.components().count())
        .map(PathBuf::as_path)
}

/// `decide`: open decisions (so far debug sessions awaiting confirmation). `fix_debug`: open
/// investigations, root-scoped, never counted as phases.
fn owner_json(digest: &OwnerDigest) -> Value {
    json!({
        "test": digest.test,
        "decide": digest.decide,
        "fix_phases": digest.fix_phases,
        "fix_debug": digest.fix_debug,
        "blocked": digest.blocked,
        "closeable_phases": digest.closeable_phases,
        "closes_after": gsd_meta_manager::inbox::closes_after_json(&digest.closes_after),
    })
}

fn project_entry(
    target: Option<&str>,
    alias: Option<&str>,
    root: &Path,
    sessions: Vec<Value>,
    stale_days: u32,
    now: chrono::DateTime<chrono::Utc>,
) -> Value {
    let planning = root.join(".planning");
    let state = parse_project_state(&planning);
    let digest = read_owner_digest(&planning, &state, now, stale_days);
    json!({
        "target": target.map(text),
        "alias": alias.map(text),
        "path": root.display().to_string(),
        "error": Value::Null,
        "milestone": milestone_json(&state),
        "phase": phase_json(&state),
        "progress": progress_json(&state),
        "attention": attention_json(&state, &digest),
        "sessions": sessions,
        "next": next_cli::hint_for(root, &state),
        "warnings": warnings_json(&state),
        "owner": owner_json(&digest),
    })
}

/// Same keys as a readable entry, with null data and empty arrays.
fn error_entry(
    target: Option<&str>,
    alias: Option<&str>,
    path: Option<&Path>,
    kind: &str,
    message: &str,
) -> Value {
    json!({
        "target": target.map(text),
        "alias": alias.map(text),
        "path": path.map(|p| p.display().to_string()),
        "error": {"kind": kind, "message": message},
        "milestone": Value::Null,
        "phase": Value::Null,
        "progress": Value::Null,
        "attention": Vec::<Value>::new(),
        "sessions": Vec::<Value>::new(),
        "next": Value::Null,
        "warnings": Vec::<String>::new(),
        "owner": Value::Null,
    })
}

pub fn run(targets: &[String], config: Option<PathBuf>) -> i32 {
    let config_path = config.unwrap_or_else(Config::default_path);
    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => return fail("status", &format!("{error:#}")),
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            return fail(
                "status",
                &format!("cannot read the working directory: {error}"),
            )
        }
    };

    let stale_days = config.preferences.owner_stale_days();
    // One instant for every age in the document.
    let now = chrono::Utc::now();
    let slots: Vec<Slot> = slots(&config, &cwd, targets);

    // One detection per run, and only when some project can own a session. A
    // session goes to the deepest root among every registered and listed one.
    let any_project = slots
        .iter()
        .any(|slot| matches!(slot, Slot::Project { .. }));
    let sessions = if any_project {
        detect_sessions()
    } else {
        Vec::new()
    };
    let mut roots: Vec<PathBuf> = config
        .projects
        .values()
        .map(|project| cli_targets::canon_or_raw(&project.path))
        .collect();
    roots.extend(slots.iter().filter_map(|slot| match slot {
        Slot::Project { root, .. } => Some(root.clone()),
        Slot::Failed { .. } => None,
    }));

    let projects: Vec<Value> = map_slots(slots, |slot| match slot {
        Slot::Failed {
            target,
            alias,
            path,
            kind,
            message,
        } => error_entry(
            target.as_deref(),
            alias.as_deref(),
            path.as_deref(),
            kind,
            &message,
        ),
        Slot::Project {
            target,
            alias,
            root,
        } => {
            let mut mine: Vec<&ClaudeSession> = sessions
                .iter()
                .filter(|s| owning_root(&s.working_dir, &roots) == Some(root.as_path()))
                .collect();
            mine.sort_by_key(|s| s.pid);
            let mine = mine.into_iter().map(session_json).collect();
            project_entry(
                target.as_deref(),
                alias.as_deref(),
                &root,
                mine,
                stale_days,
                now,
            )
        }
    });

    let document = json!({
        "schema": SCHEMA,
        "schema_version": SCHEMA_VERSION,
        "sessions_supported": cfg!(target_os = "linux"),
        "projects": projects,
    });
    out_line(&document.to_string());
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use gsd_meta_manager::text::Untrusted;

    fn roots(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn owning_root_matches_an_exact_root_and_a_descendant() {
        let roots = roots(&["/work/app"]);
        assert_eq!(
            owning_root(Path::new("/work/app"), &roots),
            Some(Path::new("/work/app"))
        );
        assert_eq!(
            owning_root(Path::new("/work/app/src/deep"), &roots),
            Some(Path::new("/work/app"))
        );
    }

    #[test]
    fn owning_root_prefers_the_deepest_of_nested_roots() {
        let roots = roots(&["/work", "/work/app", "/work/app/sub"]);
        assert_eq!(
            owning_root(Path::new("/work/app/sub/x"), &roots),
            Some(Path::new("/work/app/sub"))
        );
        assert_eq!(
            owning_root(Path::new("/work/app/y"), &roots),
            Some(Path::new("/work/app"))
        );
    }

    #[test]
    fn owning_root_never_claims_a_string_prefix_sibling_or_a_stranger() {
        let roots = roots(&["/x/foo"]);
        assert_eq!(owning_root(Path::new("/x/foobar"), &roots), None);
        assert_eq!(owning_root(Path::new("/elsewhere"), &roots), None);
    }

    fn session(kind: SessionKind, id: Option<&str>) -> ClaudeSession {
        ClaudeSession {
            pid: 4242,
            kind,
            session_id: id.map(|id| Untrusted::from_untrusted_source(id.to_string())),
            working_dir: PathBuf::from("/work/app"),
            start_time: Some(1),
            tty: Some("pts/3".to_string()),
        }
    }

    #[test]
    fn session_json_has_exactly_the_documented_keys() {
        let value = session_json(&session(SessionKind::Claude, Some("abc")));
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["agent", "cwd", "pid", "session_id", "tty"]);
        assert_eq!(value["agent"], "claude");
        assert_eq!(value["pid"], 4242);
        assert_eq!(value["cwd"], "/work/app");
        assert_eq!(value["tty"], "pts/3");
    }

    #[test]
    fn session_json_maps_codex_and_a_missing_id() {
        let value = session_json(&session(SessionKind::Codex, None));
        assert_eq!(value["agent"], "codex");
        assert!(value["session_id"].is_null());
    }

    #[test]
    fn session_json_escapes_a_hostile_session_id() {
        let value = session_json(&session(SessionKind::Claude, Some("a\u{202e}b\u{1b}[0m")));
        let id = value["session_id"].as_str().unwrap();
        assert!(!id.contains('\u{202e}') && !id.contains('\u{1b}'), "{id:?}");
    }
}
