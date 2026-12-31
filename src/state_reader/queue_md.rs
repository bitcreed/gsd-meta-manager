use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::disk_status::read_document;
use super::gsd_install::{install_candidates, InstallRoots};
use crate::atomic_file::write_atomic_keeping_mode;
use std::process::Command;

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedAction {
    pub command: String,
}

/// `.cjs` shims run through `node`, a `gsd-tools` on `PATH` directly, as GSD's launcher does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GsdToolsCmd {
    pub(crate) program: String,
    /// Leading args (the `.cjs` path when running through `node`, else empty).
    pub(crate) prefix_args: Vec<String>,
}

impl GsdToolsCmd {
    fn command(&self, extra: &[&str]) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix_args);
        cmd.args(extra);
        cmd
    }
}

/// Shape of `smart-entry --json`: exactly one action is `recommended`.
#[derive(Debug, Deserialize)]
struct SmartEntryOutput {
    #[serde(default)]
    actions: Vec<SmartEntryAction>,
}

#[derive(Debug, Deserialize)]
struct SmartEntryAction {
    command: String,
    #[serde(default)]
    recommended: bool,
}

/// The recommended command first, the rest in order; `None` for malformed or empty input.
fn parse_smart_entry_json(raw: &str) -> Option<Vec<String>> {
    let parsed: SmartEntryOutput = serde_json::from_str(raw).ok()?;
    if parsed.actions.is_empty() {
        return None;
    }
    let mut recommended: Vec<String> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for action in parsed.actions {
        if action.recommended {
            recommended.push(action.command);
        } else {
            rest.push(action.command);
        }
    }
    recommended.extend(rest);
    Some(recommended)
}

const GSD_TOOLS_SHIM: &str = "bin/gsd-tools.cjs";

/// Same list as [`install_candidates`], so launcher and version detector cannot drift. An override
/// counts only when non-blank and absolute after `~` expansion.
fn gsd_tools_candidates(project_root: &Path, roots: &InstallRoots) -> Vec<PathBuf> {
    install_candidates(Some(project_root), roots)
        .into_iter()
        .map(|candidate| candidate.gsd_core_dir.join(GSD_TOOLS_SHIM))
        .collect()
}

/// The only place the resolver reads process state, so tests never mutate the environment.
pub(crate) fn resolve_gsd_tools(project_root: &Path) -> Option<GsdToolsCmd> {
    resolve_gsd_tools_from(project_root, &InstallRoots::from_env())
}

/// First existing shim, else `gsd-tools` on `PATH`, following gsd-core's `gsd-run-resolver.md`.
/// Unlike upstream: other runtime homes are not probed, the PATH arm skips `runtime-identity`, and
/// a relative home override counts as unset.
fn resolve_gsd_tools_from(project_root: &Path, roots: &InstallRoots) -> Option<GsdToolsCmd> {
    for candidate in gsd_tools_candidates(project_root, roots) {
        if candidate.is_file() {
            return Some(GsdToolsCmd {
                program: "node".to_string(),
                prefix_args: vec![candidate.to_string_lossy().into_owned()],
            });
        }
    }
    if gsd_tools_on_path() {
        return Some(GsdToolsCmd {
            program: "gsd-tools".to_string(),
            prefix_args: Vec::new(),
        });
    }
    None
}

/// For a confirmed **write**: never looks inside a registered project, or a cloned repository
/// shipping its own `gsd-tools.cjs` would run with the TUI's environment.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn resolve_user_gsd_tools() -> Option<GsdToolsCmd> {
    resolve_user_gsd_tools_from(
        &InstallRoots::from_env(),
        std::env::var_os("PATH").as_deref(),
    )
}

/// Skips relative `PATH` entries and returns the full path: the child runs in the project, where a
/// bare `gsd-tools` would be looked up.
fn resolve_user_gsd_tools_from(
    roots: &InstallRoots,
    path: Option<&std::ffi::OsStr>,
) -> Option<GsdToolsCmd> {
    for candidate in install_candidates(None, roots) {
        let shim = candidate.gsd_core_dir.join(GSD_TOOLS_SHIM);
        if shim.is_file() {
            return Some(GsdToolsCmd {
                program: "node".to_string(),
                prefix_args: vec![shim.to_string_lossy().into_owned()],
            });
        }
    }
    let found = std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("gsd-tools"))
        .find(|candidate| candidate.is_file())?;
    Some(GsdToolsCmd {
        program: found.to_string_lossy().into_owned(),
        prefix_args: Vec::new(),
    })
}

fn gsd_tools_on_path() -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join("gsd-tools");
        candidate.is_file()
    })
}

/// Pins `GSD_RUNTIME=claude` for this child only, so actions come back as `/gsd-...`, not Codex's
/// `$gsd-...`.
fn smart_entry_command(launcher: &GsdToolsCmd, project_root: &Path) -> Command {
    let mut cmd = launcher.command(&["smart-entry", "--json"]);
    cmd.current_dir(project_root).env("GSD_RUNTIME", "claude");
    cmd
}

/// How long `smart-entry` may take. It is a node start and a few file reads; past this
/// the keyword heuristic answers.
const SMART_ENTRY_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// `None` on any failure, including no answer within [`SMART_ENTRY_LIMIT`], so the caller falls
/// back to the heuristic.
fn smart_entry_commands(project_root: &Path) -> Option<Vec<String>> {
    let launcher = resolve_gsd_tools(project_root)?;
    let output = crate::bounded_output::stdout_within(
        &mut smart_entry_command(&launcher, project_root),
        SMART_ENTRY_LIMIT,
    )?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_smart_entry_json(&stdout)
}

/// Skips blank and `#` lines; strips a leading `- `.
pub fn parse_queue_md(content: &str) -> Vec<QueuedAction> {
    content
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let command = line.strip_prefix("- ").unwrap_or(line).to_string();
            QueuedAction { command }
        })
        .collect()
}

pub fn write_queue_md(actions: &[QueuedAction]) -> String {
    let mut output = String::from("# Queue\n\n");
    for action in actions {
        output.push_str(&format!("- {}\n", action.command));
    }
    output
}

/// `(canonical, legacy)`. The queue sits in `meta-manager/` because `/gsd-health` flags unknown
/// `*.md` files at the `.planning/` root but skips subdirectories.
fn queue_paths(planning_dir: &Path) -> (PathBuf, PathBuf) {
    let canonical = planning_dir.join("meta-manager").join("QUEUE.md");
    let legacy = planning_dir.join("QUEUE.md");
    (canonical, legacy)
}

/// Only an absent file falls back to the legacy path; any other error is returned, as the entries
/// are unknown, not gone. Writers must read through this.
pub fn try_load_queue(planning_dir: &Path) -> std::io::Result<Vec<QueuedAction>> {
    let (canonical, legacy) = queue_paths(planning_dir);
    for path in [canonical, legacy] {
        match read_document(&path) {
            Ok(content) => return Ok(parse_queue_md(&content)),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Vec::new())
}

/// [`try_load_queue`] for display: a queue that cannot be read is logged and shown empty.
/// Never write this list back.
pub fn load_queue(planning_dir: &Path) -> Vec<QueuedAction> {
    try_load_queue(planning_dir).unwrap_or_else(|error| {
        tracing::warn!(planning_dir = ?planning_dir, %error, "cannot read QUEUE.md");
        Vec::new()
    })
}

/// Replaces the file whole, keeping its permissions, and removes the legacy one; an empty queue
/// removes both. A linked `.planning` or `meta-manager` is an error: nothing outside the project
/// changes.
pub fn save_queue(planning_dir: &Path, actions: &[QueuedAction]) -> anyhow::Result<()> {
    if !planning_dir.is_dir() {
        anyhow::bail!("Run GSD in this project first to enable queue");
    }
    let (canonical, legacy) = queue_paths(planning_dir);
    let meta_dir = canonical
        .parent()
        .expect("canonical queue path always has a parent");
    refuse_link(planning_dir, ".planning")?;
    refuse_link(meta_dir, ".planning/meta-manager")?;
    if actions.is_empty() {
        // The legacy file first: were it the one that stays, its old entries would come
        // back once the canonical file is gone.
        remove_if_present(&legacy, ".planning/QUEUE.md")?;
        remove_if_present(&canonical, ".planning/meta-manager/QUEUE.md")?;
        return Ok(());
    }
    std::fs::create_dir_all(meta_dir)?;
    write_atomic_keeping_mode(&canonical, write_queue_md(actions).as_bytes())?;
    let _ = std::fs::remove_file(&legacy);
    Ok(())
}

/// An error when `dir`, called `name` in the project, is a link. An absent one is fine.
fn refuse_link(dir: &Path, name: &str) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            anyhow::bail!("{name} is a link, the queue was not changed")
        }
        Err(e) if e.kind() != ErrorKind::NotFound => {
            anyhow::bail!("cannot check {name}, the queue was not changed: {e}")
        }
        _ => Ok(()),
    }
}

/// Remove the queue file at `path`, called `name` in the project, unless it is absent.
fn remove_if_present(path: &Path, name: &str) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            anyhow::bail!("cannot remove {name}: {e}")
        }
        _ => Ok(()),
    }
}

/// Prefers `gsd-tools smart-entry`, falls back to the keyword heuristic on any failure. `state` is
/// read here; the returned closure runs in the background.
pub fn suggest_next_commands(
    state: &super::ProjectState,
) -> impl FnOnce() -> Vec<String> + Send + 'static {
    let root = state.project_root.clone();
    let fallback = keyword_suggestions(state);
    move || {
        Some(root)
            .filter(|root| !root.as_os_str().is_empty())
            .and_then(|root| smart_entry_commands(&root))
            .filter(|commands| !commands.is_empty())
            .unwrap_or(fallback)
    }
}

/// gsd-core's status vocabulary key (`statusKey` in `state-document.cts`):
/// trimmed, lowercased, whitespace runs collapsed to one space.
fn status_key(status: &str) -> String {
    status
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// gsd-core v1.26.0's milestone-terminal statuses, matched on the whole key; phase-level completion
/// and bare `done` are not among them.
fn is_milestone_terminal_key(key: &str) -> bool {
    if matches!(
        key,
        "awaiting next milestone" | "milestone complete" | "all phases complete"
    ) {
        return true;
    }
    key.strip_suffix(" milestone complete")
        .is_some_and(|version| !version.is_empty() && !version.contains(' '))
}

/// gsd-core's `planned` token (#7130), matched on the whole key, so `Phase planned` is not one.
fn is_planned_key(key: &str) -> bool {
    matches!(key, "planned" | "ready to execute")
}

/// smart-entry's `complete` situation actions (`actionsFor`, v1.26.0), in its
/// order. Fixed literals: the status text only selects this branch.
const MILESTONE_TERMINAL_SUGGESTIONS: [&str; 4] = [
    "/gsd-new-milestone",
    "/gsd-extract-learnings",
    "/gsd-quick",
    "/gsd-progress",
];

/// The fallback without smart-entry. A finished milestone gets `/gsd-new-milestone` first; a
/// planned phase gets execute and no verify.
fn keyword_suggestions(state: &super::ProjectState) -> Vec<String> {
    let key = status_key(&state.status);
    if is_milestone_terminal_key(&key) {
        return MILESTONE_TERMINAL_SUGGESTIONS
            .iter()
            .map(|c| (*c).to_string())
            .collect();
    }
    let status_lower = state.status.to_lowercase();
    // Targets the phase active on disk, not the roadmap count's next. These are launchable, so an
    // id with no safe command spelling names no phase.
    let active_id = state.active_phase_id();
    let next_phase = if super::phase_num::PhaseNum::parse(&active_id).is_some() {
        Some(active_id)
    } else {
        state.identity.command_spelling(&active_id)
    };

    let mut suggestions = Vec::new();

    if is_planned_key(&key) {
        if let Some(next_phase) = &next_phase {
            suggestions.push(format!("/gsd-execute-phase {}", next_phase));
        }
    } else if status_lower.contains("ready to plan") || status_lower.contains("idle") {
        if let Some(next_phase) = &next_phase {
            suggestions.push(format!("/gsd-discuss-phase {}", next_phase));
            suggestions.push(format!("/gsd-plan-phase {}", next_phase));
        }
    } else if status_lower.contains("executing") || status_lower.contains("active") {
        if let Some(next_phase) = &next_phase {
            suggestions.push(format!("/gsd-execute-phase {}", next_phase));
            suggestions.push(format!("/gsd-verify-work {}", next_phase));
        }
    } else if status_lower.contains("complete") || status_lower.contains("done") {
        suggestions.push("/gsd-progress".to_string());
    } else if let Some(next_phase) = &next_phase {
        suggestions.push(format!("/gsd-discuss-phase {}", next_phase));
        suggestions.push(format!("/gsd-plan-phase {}", next_phase));
        suggestions.push(format!("/gsd-execute-phase {}", next_phase));
    }

    suggestions.push("/gsd-quick".to_string());

    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_queue_md_basic() {
        let content = "# Queue\n\n- /gsd:plan-phase 4\n- /gsd:execute-phase 4\n";
        let actions = parse_queue_md(content);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].command, "/gsd:plan-phase 4");
        assert_eq!(actions[1].command, "/gsd:execute-phase 4");
    }

    #[test]
    fn test_parse_queue_md_empty() {
        let actions = parse_queue_md("");
        assert!(actions.is_empty());
    }

    #[test]
    fn test_parse_queue_md_comments_only() {
        let content = "# Queue\n# Some comment\n";
        let actions = parse_queue_md(content);
        assert!(actions.is_empty());
    }

    #[test]
    fn test_parse_queue_md_no_prefix() {
        let content = "/gsd:quick\n";
        let actions = parse_queue_md(content);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command, "/gsd:quick");
    }

    #[test]
    fn test_write_queue_md_roundtrip() {
        let actions = vec![
            QueuedAction {
                command: "/gsd:plan-phase 4".to_string(),
            },
            QueuedAction {
                command: "/gsd:execute-phase 4".to_string(),
            },
        ];
        let content = write_queue_md(&actions);
        let parsed = parse_queue_md(&content);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].command, actions[0].command);
        assert_eq!(parsed[1].command, actions[1].command);
    }

    #[test]
    fn test_suggest_idle_project() {
        let state = super::super::ProjectState {
            status: "idle".to_string(),
            completed_phases: 2,
            ..Default::default()
        };
        let suggestions = suggest_next_commands(&state)();
        assert!(suggestions[0].contains("discuss-phase 3"));
        assert!(suggestions.last().unwrap() == "/gsd-quick");
    }

    #[test]
    fn test_suggest_executing_project() {
        let state = super::super::ProjectState {
            status: "executing phase 4".to_string(),
            completed_phases: 3,
            ..Default::default()
        };
        let suggestions = suggest_next_commands(&state)();
        assert!(suggestions[0].contains("execute-phase 4"));
    }

    #[test]
    fn test_parse_smart_entry_recommended_first() {
        let json = r#"{
            "situation": "idle",
            "actions": [
                { "command": "/gsd-progress", "recommended": false },
                { "command": "/gsd-discuss-phase 3", "recommended": true },
                { "command": "/gsd-quick", "recommended": false }
            ]
        }"#;
        let commands = parse_smart_entry_json(json).expect("valid JSON should parse");
        assert_eq!(commands[0], "/gsd-discuss-phase 3");
        // The two non-recommended commands follow in their original order.
        assert_eq!(commands[1], "/gsd-progress");
        assert_eq!(commands[2], "/gsd-quick");
    }

    #[test]
    fn test_parse_smart_entry_preserves_non_recommended_order() {
        let json = r#"{
            "actions": [
                { "command": "/gsd-execute-phase 4", "recommended": true },
                { "command": "/gsd-verify-work 4", "recommended": false }
            ]
        }"#;
        let commands = parse_smart_entry_json(json).expect("valid JSON should parse");
        assert_eq!(
            commands,
            vec![
                "/gsd-execute-phase 4".to_string(),
                "/gsd-verify-work 4".to_string()
            ]
        );
    }

    #[test]
    fn keyword_suggestions_emit_only_the_registered_hyphen_form() {
        for status in [
            "idle",
            "ready to plan",
            "executing phase 4",
            "active",
            "complete",
            "done",
            "something else entirely",
        ] {
            let state = super::super::ProjectState {
                status: status.to_string(),
                completed_phases: 2,
                ..Default::default()
            };
            let suggestions = keyword_suggestions(&state);
            assert!(!suggestions.is_empty(), "{status:?}");
            for s in &suggestions {
                assert!(s.starts_with("/gsd-"), "{status:?}: {s:?}");
            }
            assert_eq!(suggestions.last().unwrap(), "/gsd-quick", "{status:?}");
        }
    }

    /// A temp project with `.planning/` files written from `(relative path, body)`.
    fn identity_project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let td = tempfile::tempdir().unwrap();
        for (rel, body) in files {
            let path = td.path().join(".planning").join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        td
    }

    fn custom_suggestions(roadmap_id: &str, state_id: &str) -> Vec<String> {
        custom_suggestions_at(roadmap_id, state_id, "Ready to plan")
    }

    fn custom_suggestions_at(roadmap_id: &str, state_id: &str, status: &str) -> Vec<String> {
        let roadmap = format!(
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase {roadmap_id}: Login** - a\n\n\
             ### Phase {roadmap_id}: Login\n\n**Goal**: g\n"
        );
        let state =
            format!("---\nstatus: {status}\ncurrent_phase: \"{state_id}\"\n---\n\n# State\n");
        let td = identity_project(&[
            (
                "config.json",
                r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            ),
            ("ROADMAP.md", roadmap.as_str()),
            ("STATE.md", state.as_str()),
        ]);
        let state = super::super::parse_project_state(&td.path().join(".planning"));
        keyword_suggestions(&state)
    }

    #[test]
    fn a_custom_active_phase_is_suggested_by_its_declared_id() {
        let suggestions = custom_suggestions("AUTH", "AUTH");
        assert!(
            suggestions.contains(&"/gsd-discuss-phase AUTH".to_string()),
            "{suggestions:?}"
        );
        assert!(
            suggestions.contains(&"/gsd-plan-phase AUTH".to_string()),
            "{suggestions:?}"
        );
    }

    #[test]
    fn a_custom_id_outside_the_command_alphabet_gets_no_suggestion() {
        let suggestions = custom_suggestions("AUTH$X", "AUTH$X");
        assert_eq!(suggestions, ["/gsd-quick"], "only the generic one remains");
    }

    #[test]
    fn a_bracket_active_phase_is_suggested_by_its_bare_token_never_the_display_form() {
        let td = identity_project(&[
            (
                "config.json",
                r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            ),
            (
                "ROADMAP.md",
                "# Roadmap\n\n## [GSD.02] v2.0\n\n- [ ] **[GSD.02] 05: Real work** - c\n\n\
                 ### [GSD.02] 05: Real work\n\n**Goal**: real\n",
            ),
            (
                "STATE.md",
                "---\nmilestone: v2.0\nstatus: Ready to plan\ncurrent_phase: 05\n---\n\n# State\n",
            ),
            (
                "phases/GSD.02-05-real-work/05-01-PLAN.md",
                "---\nphase: x\n---\n",
            ),
        ]);
        let state = super::super::parse_project_state(&td.path().join(".planning"));
        let suggestions = keyword_suggestions(&state);
        assert!(
            suggestions.contains(&"/gsd-plan-phase 05".to_string()),
            "{suggestions:?}"
        );
        assert!(
            suggestions
                .iter()
                .all(|s| !s.contains('[') && !s.contains("GSD.02")),
            "{suggestions:?}"
        );
    }

    #[test]
    fn smart_entry_is_pinned_to_the_canonical_spelling() {
        let td = tempfile::tempdir().unwrap();
        let launcher = node_cmd(Path::new("/x/gsd-tools.cjs"));
        let cmd = smart_entry_command(&launcher, td.path());
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["/x/gsd-tools.cjs", "smart-entry", "--json"]);
        assert_eq!(cmd.get_current_dir(), Some(td.path()));
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "GSD_RUNTIME" && v.is_some_and(|v| v == "claude")),
            "GSD_RUNTIME=claude must be pinned on the child"
        );
    }

    #[test]
    fn test_parse_smart_entry_empty_actions_is_none() {
        assert!(parse_smart_entry_json(r#"{ "actions": [] }"#).is_none());
        assert!(parse_smart_entry_json(r#"{ "situation": "idle" }"#).is_none());
    }

    #[test]
    fn test_parse_smart_entry_garbage_is_none() {
        assert!(parse_smart_entry_json("").is_none());
        assert!(parse_smart_entry_json("not json at all").is_none());
        assert!(parse_smart_entry_json("{ broken").is_none());
    }

    #[test]
    fn test_suggest_complete_project() {
        let state = super::super::ProjectState {
            status: "complete".to_string(),
            completed_phases: 5,
            ..Default::default()
        };
        let suggestions = suggest_next_commands(&state)();
        assert_eq!(suggestions[0], "/gsd-progress");
    }

    /// A terminal status gets smart-entry's `complete` actions and names no phase.
    #[test]
    fn keyword_milestone_terminal_status_gets_the_complete_actions() {
        let want = [
            "/gsd-new-milestone",
            "/gsd-extract-learnings",
            "/gsd-quick",
            "/gsd-progress",
        ];
        for status in [
            "Awaiting next milestone",
            "Awaiting  Next Milestone",
            "  awaiting next milestone  ",
            "milestone complete",
            "All phases complete",
            "v1.0 milestone complete",
            "v2.7.0 milestone complete",
            "V2.7.0  MILESTONE   COMPLETE",
        ] {
            let state = super::super::ProjectState {
                status: status.to_string(),
                completed_phases: 3,
                total_phases: 3,
                ..Default::default()
            };
            assert_eq!(keyword_suggestions(&state), want, "status {status:?}");
            // No resolvable launcher (empty project_root) falls through to it.
            assert_eq!(suggest_next_commands(&state)(), want, "status {status:?}");
        }
    }

    /// Prose around the key, phase completion and bare `done` stay on the `/gsd-progress` branch.
    #[test]
    fn keyword_milestone_terminal_branch_does_not_widen() {
        for status in [
            "Phase complete — ready for verification",
            "done",
            "complete",
            "Phase 3 complete",
            "Awaiting next milestone approval",
            "v1.0 beta milestone complete",
        ] {
            let state = super::super::ProjectState {
                status: status.to_string(),
                ..Default::default()
            };
            let suggestions = keyword_suggestions(&state);
            assert!(
                !suggestions.contains(&"/gsd-new-milestone".to_string()),
                "status {status:?} -> {suggestions:?}"
            );
        }
        let state = super::super::ProjectState {
            status: "done".to_string(),
            ..Default::default()
        };
        assert_eq!(keyword_suggestions(&state), ["/gsd-progress", "/gsd-quick"]);
    }

    fn suggestions_for(status: &str) -> Vec<String> {
        keyword_suggestions(&super::super::ProjectState {
            status: status.to_string(),
            completed_phases: 2,
            total_phases: 5,
            ..Default::default()
        })
    }

    /// A planned phase is executed next, not discussed or planned again.
    #[test]
    fn keyword_planned_status_gets_the_execute_command() {
        for status in [
            "planned",
            "Planned",
            "Ready to execute",
            "ready  to   execute",
        ] {
            assert_eq!(
                suggestions_for(status),
                ["/gsd-execute-phase 3", "/gsd-quick"],
                "status {status:?}"
            );
        }
    }

    /// The match is on the whole status, so prose around it keeps its suggestions.
    #[test]
    fn keyword_planned_branch_does_not_widen() {
        let fallback = [
            "/gsd-discuss-phase 3",
            "/gsd-plan-phase 3",
            "/gsd-execute-phase 3",
            "/gsd-quick",
        ];
        for status in ["Phase planned", "Ready to execute phase 3", "whatever"] {
            assert_eq!(suggestions_for(status), fallback, "status {status:?}");
        }
        assert_eq!(
            suggestions_for("Ready to plan"),
            ["/gsd-discuss-phase 3", "/gsd-plan-phase 3", "/gsd-quick"]
        );
        assert_eq!(
            suggestions_for("executing"),
            ["/gsd-execute-phase 3", "/gsd-verify-work 3", "/gsd-quick"]
        );
        assert_eq!(suggestions_for("complete"), ["/gsd-progress", "/gsd-quick"]);
        assert_eq!(
            suggestions_for("Awaiting next milestone"),
            MILESTONE_TERMINAL_SUGGESTIONS
        );
    }

    /// An id with no command spelling names no phase.
    #[test]
    fn keyword_planned_without_a_command_spelling_names_no_phase() {
        assert_eq!(
            custom_suggestions_at("AUTH$X", "AUTH$X", "planned"),
            ["/gsd-quick"]
        );
        assert_eq!(
            custom_suggestions_at("AUTH", "AUTH", "planned"),
            ["/gsd-execute-phase AUTH", "/gsd-quick"]
        );
    }

    #[test]
    fn test_load_queue_reads_legacy_only() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path();
        std::fs::write(planning.join("QUEUE.md"), "# Queue\n\n- /gsd:quick\n").unwrap();
        let actions = load_queue(planning);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command, "/gsd:quick");
    }

    #[test]
    fn test_load_queue_new_path_wins_over_legacy() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path();
        std::fs::write(planning.join("QUEUE.md"), "# Queue\n\n- /gsd:legacy\n").unwrap();
        std::fs::create_dir_all(planning.join("meta-manager")).unwrap();
        std::fs::write(
            planning.join("meta-manager").join("QUEUE.md"),
            "# Queue\n\n- /gsd:canonical\n",
        )
        .unwrap();
        let actions = load_queue(planning);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command, "/gsd:canonical");
    }

    #[test]
    fn test_save_queue_writes_new_path_and_removes_legacy() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path();
        std::fs::write(planning.join("QUEUE.md"), "# Queue\n\n- /gsd:old\n").unwrap();
        let actions = vec![QueuedAction {
            command: "/gsd:plan-phase 4".to_string(),
        }];
        save_queue(planning, &actions).unwrap();
        let canonical = planning.join("meta-manager").join("QUEUE.md");
        assert!(canonical.is_file(), "canonical queue file should exist");
        assert!(
            !planning.join("QUEUE.md").exists(),
            "legacy root queue should be migrated away"
        );
        let reloaded = load_queue(planning);
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].command, "/gsd:plan-phase 4");
    }

    #[test]
    fn test_save_queue_empty_removes_both_files() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path();
        std::fs::write(planning.join("QUEUE.md"), "# Queue\n\n- /gsd:old\n").unwrap();
        std::fs::create_dir_all(planning.join("meta-manager")).unwrap();
        std::fs::write(
            planning.join("meta-manager").join("QUEUE.md"),
            "# Queue\n\n- /gsd:current\n",
        )
        .unwrap();
        save_queue(planning, &[]).unwrap();
        assert!(
            !planning.join("QUEUE.md").exists(),
            "legacy root queue should be removed on empty save"
        );
        assert!(
            !planning.join("meta-manager").join("QUEUE.md").exists(),
            "canonical queue should be removed on empty save"
        );
        assert!(load_queue(planning).is_empty());
    }

    fn queued(command: &str) -> Vec<QueuedAction> {
        vec![QueuedAction {
            command: command.to_string(),
        }]
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[test]
    fn the_queue_is_saved_only_in_the_projects_own_folder() {
        use std::os::unix::fs::symlink;

        let td = tempfile::tempdir().unwrap();
        let outside = td.path().join("outside.txt");
        std::fs::write(&outside, "kept").unwrap();
        let planning = td.path().join(".planning");
        let meta = planning.join("meta-manager");
        std::fs::create_dir_all(&meta).unwrap();
        symlink(&outside, meta.join("QUEUE.md.tmp")).unwrap();
        save_queue(&planning, &queued("/gsd-quick")).unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "kept");
        assert_eq!(load_queue(&planning), queued("/gsd-quick"));

        for linked in [".planning", ".planning/meta-manager"] {
            for actions in [queued("/gsd-quick"), Vec::new()] {
                let td = tempfile::tempdir().unwrap();
                let behind = td.path().join("behind");
                // Where the queue would be behind either of the two links.
                let files = [
                    behind.join("QUEUE.md"),
                    behind.join("meta-manager").join("QUEUE.md"),
                ];
                std::fs::create_dir_all(behind.join("meta-manager")).unwrap();
                for file in &files {
                    std::fs::write(file, "- other\n").unwrap();
                }
                let link = td.path().join(linked);
                std::fs::create_dir_all(link.parent().unwrap()).unwrap();
                symlink(&behind, &link).unwrap();

                let saved = save_queue(&td.path().join(".planning"), &actions);

                let case = format!("{linked} is a link, {} entries", actions.len());
                for file in &files {
                    let text = std::fs::read_to_string(file).unwrap_or_default();
                    assert_eq!(text, "- other\n", "{case}: {}", file.display());
                }
                assert_eq!(names_in(&behind), ["QUEUE.md", "meta-manager"], "{case}");
                assert_eq!(
                    names_in(&behind.join("meta-manager")),
                    ["QUEUE.md"],
                    "{case}"
                );
                let error = saved.expect_err(&case).to_string();
                assert!(error.contains(&format!("{linked} is a link")), "{error}");
            }
        }
    }

    #[cfg(unix)]
    fn mode_of(file: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::symlink_metadata(file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn a_save_keeps_the_mode_of_the_queue_file() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o600, 0o640, 0o664] {
            let td = tempfile::tempdir().unwrap();
            let file = td.path().join("meta-manager/QUEUE.md");
            save_queue(td.path(), &queued("/gsd-quick")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            save_queue(td.path(), &queued("/gsd-debug")).unwrap();
            assert_eq!(mode_of(&file), mode, "{mode:o}");
            assert_eq!(try_load_queue(td.path()).unwrap(), queued("/gsd-debug"));
        }
    }

    #[test]
    fn a_save_leaves_only_the_queue_file() {
        let td = tempfile::tempdir().unwrap();
        let meta = td.path().join("meta-manager");
        save_queue(td.path(), &queued("/gsd-quick")).unwrap();
        assert_eq!(names_in(&meta), ["QUEUE.md"]);
        #[cfg(unix)]
        {
            let beside = td.path().join("beside");
            std::fs::write(&beside, "").unwrap();
            assert_eq!(mode_of(&meta.join("QUEUE.md")), mode_of(&beside));
        }

        let td = tempfile::tempdir().unwrap();
        let meta = td.path().join("meta-manager");
        std::fs::create_dir_all(meta.join("QUEUE.md")).unwrap();
        assert!(save_queue(td.path(), &queued("/gsd-quick")).is_err());
        assert_eq!(
            names_in(&meta),
            ["QUEUE.md"],
            "a failed save leaves no file"
        );
    }

    #[test]
    fn only_an_absent_queue_falls_back() {
        let td = tempfile::tempdir().unwrap();
        let canonical = td.path().join("meta-manager").join("QUEUE.md");
        assert_eq!(try_load_queue(td.path()).unwrap(), []);
        std::fs::write(td.path().join("QUEUE.md"), "- /gsd-legacy\n").unwrap();
        assert_eq!(try_load_queue(td.path()).unwrap(), queued("/gsd-legacy"));

        std::fs::create_dir_all(canonical.parent().unwrap()).unwrap();
        std::fs::write(&canonical, b"- /gsd-quick \xff\n").unwrap();
        assert!(try_load_queue(td.path()).is_err(), "not UTF-8");
        assert_eq!(load_queue(td.path()), []);

        std::fs::remove_file(&canonical).unwrap();
        std::fs::create_dir(&canonical).unwrap();
        assert!(try_load_queue(td.path()).is_err(), "a directory");
        assert_eq!(load_queue(td.path()), []);
    }

    #[test]
    fn a_queue_that_cannot_be_removed_is_an_error() {
        let td = tempfile::tempdir().unwrap();
        save_queue(td.path(), &[]).expect("there is nothing to remove");
        let canonical = td.path().join("meta-manager").join("QUEUE.md");
        std::fs::create_dir_all(&canonical).unwrap();
        assert!(save_queue(td.path(), &[]).is_err(), "the canonical file");

        let td = tempfile::tempdir().unwrap();
        save_queue(td.path(), &queued("/gsd-quick")).unwrap();
        std::fs::create_dir(td.path().join("QUEUE.md")).unwrap();
        assert!(save_queue(td.path(), &[]).is_err(), "the legacy file");
        assert_eq!(load_queue(td.path()), queued("/gsd-quick"));
    }

    #[test]
    fn test_suggest_empty_project_root_uses_keyword_path() {
        // With an empty project_root (default/test states), smart-entry is
        // never attempted and the keyword heuristic is used directly.
        let state = super::super::ProjectState {
            status: "idle".to_string(),
            completed_phases: 1,
            ..Default::default()
        };
        assert!(state.project_root.as_os_str().is_empty());
        let suggestions = suggest_next_commands(&state)();
        assert_eq!(suggestions, keyword_suggestions(&state));
        assert!(suggestions[0].contains("discuss-phase 2"));
    }

    const SHIM: &str = "gsd-core/bin/gsd-tools.cjs";

    /// Plant a stub `gsd-tools.cjs` under `base/<rel>/gsd-core/bin/`.
    fn plant(base: &Path, rel: &str) -> PathBuf {
        let path = base.join(rel).join(SHIM);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "// stub\n").unwrap();
        path
    }

    fn node_cmd(path: &Path) -> GsdToolsCmd {
        GsdToolsCmd {
            program: "node".to_string(),
            prefix_args: vec![path.to_string_lossy().into_owned()],
        }
    }

    fn home_roots(home: &Path) -> InstallRoots {
        InstallRoots {
            home: Some(home.to_path_buf()),
            ..Default::default()
        }
    }

    fn with_codex(home: Option<&Path>, codex_home: &str) -> InstallRoots {
        InstallRoots {
            home: home.map(Path::to_path_buf),
            claude_config_dir: None,
            codex_home: Some(codex_home.into()),
        }
    }

    /// `CLAUDE_CONFIG_DIR` replaces `~/.claude`; a blank one falls back.
    #[test]
    fn gsd_tools_candidates_honour_claude_config_dir() {
        let root = Path::new("/p");
        let home = Path::new("/h");
        let roots = InstallRoots {
            home: Some(home.to_path_buf()),
            claude_config_dir: Some("/cc".into()),
            codex_home: None,
        };
        let got = gsd_tools_candidates(root, &roots);
        assert_eq!(
            got.len(),
            5,
            "CLAUDE_CONFIG_DIR replaces ~/.claude, it does not add"
        );
        assert_eq!(got[3], PathBuf::from("/cc/gsd-core/bin/gsd-tools.cjs"));
        assert!(!got.contains(&home.join(".claude/gsd-core/bin/gsd-tools.cjs")));

        let blank = InstallRoots {
            claude_config_dir: Some("  ".into()),
            ..roots
        };
        assert_eq!(
            gsd_tools_candidates(root, &blank)[3],
            home.join(".claude/gsd-core/bin/gsd-tools.cjs")
        );
    }

    /// The resolver and the version detector read ONE candidate list.
    #[test]
    fn gsd_tools_candidates_are_the_install_candidates_projected_onto_the_shim() {
        let root = Path::new("/p");
        let roots = InstallRoots {
            home: Some(PathBuf::from("/h")),
            claude_config_dir: Some("~/cc".into()),
            codex_home: Some("/cx".into()),
        };
        let projected: Vec<PathBuf> =
            super::super::gsd_install::install_candidates(Some(root), &roots)
                .into_iter()
                .map(|c| c.gsd_core_dir.join("bin/gsd-tools.cjs"))
                .collect();
        assert_eq!(gsd_tools_candidates(root, &roots), projected);
    }

    #[test]
    fn gsd_tools_candidates_follow_the_upstream_1_15_0_order() {
        let root = Path::new("/p");
        let home = Path::new("/h");
        assert_eq!(
            gsd_tools_candidates(root, &home_roots(home)),
            vec![
                root.join("gsd-core/bin/gsd-tools.cjs"),
                root.join(".claude/gsd-core/bin/gsd-tools.cjs"),
                root.join(".codex/gsd-core/bin/gsd-tools.cjs"),
                home.join(".claude/gsd-core/bin/gsd-tools.cjs"),
                home.join(".codex/gsd-core/bin/gsd-tools.cjs"),
            ]
        );
    }

    #[test]
    fn gsd_tools_candidates_honour_a_non_empty_codex_home() {
        let root = Path::new("/p");
        let home = Path::new("/h");
        let got = gsd_tools_candidates(root, &with_codex(Some(home), "/x/codex"));
        assert_eq!(
            got.len(),
            5,
            "CODEX_HOME replaces ~/.codex, it does not add"
        );
        assert_eq!(
            got.last().unwrap(),
            &PathBuf::from("/x/codex/gsd-core/bin/gsd-tools.cjs")
        );
        assert!(!got.contains(&home.join(".codex/gsd-core/bin/gsd-tools.cjs")));
    }

    #[test]
    fn gsd_tools_candidates_treat_an_empty_codex_home_as_unset() {
        // Mirrors the shell `${CODEX_HOME:-$HOME/.codex}` expansion.
        let root = Path::new("/p");
        let home = Path::new("/h");
        let got = gsd_tools_candidates(root, &with_codex(Some(home), ""));
        assert_eq!(
            got.last().unwrap(),
            &home.join(".codex/gsd-core/bin/gsd-tools.cjs")
        );
    }

    #[test]
    fn gsd_tools_candidates_without_a_home() {
        let root = Path::new("/p");
        assert_eq!(
            gsd_tools_candidates(root, &InstallRoots::default()),
            vec![
                root.join("gsd-core/bin/gsd-tools.cjs"),
                root.join(".claude/gsd-core/bin/gsd-tools.cjs"),
                root.join(".codex/gsd-core/bin/gsd-tools.cjs"),
            ]
        );
        let got = gsd_tools_candidates(root, &with_codex(None, "/x/codex"));
        assert_eq!(got.len(), 4);
        assert_eq!(
            got.last().unwrap(),
            &PathBuf::from("/x/codex/gsd-core/bin/gsd-tools.cjs")
        );
    }

    #[test]
    fn a_codex_only_home_install_resolves_through_node() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let codex = plant(home.path(), ".codex");
        assert_eq!(
            resolve_gsd_tools_from(root.path(), &home_roots(home.path())),
            Some(node_cmd(&codex))
        );
    }

    #[test]
    fn a_claude_home_install_beats_a_codex_home_install() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        plant(home.path(), ".codex");
        let claude = plant(home.path(), ".claude");
        assert_eq!(
            resolve_gsd_tools_from(root.path(), &home_roots(home.path())),
            Some(node_cmd(&claude))
        );
    }

    #[test]
    fn a_project_local_codex_install_beats_a_home_install() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        plant(home.path(), ".claude");
        plant(home.path(), ".codex");
        let local = plant(root.path(), ".codex");
        assert_eq!(
            resolve_gsd_tools_from(root.path(), &home_roots(home.path())),
            Some(node_cmd(&local))
        );
    }

    /// The write resolver takes no project, so a project-shipped launcher cannot win.
    #[test]
    fn the_user_resolver_picks_the_user_install() {
        let home = tempfile::tempdir().unwrap();
        let user = plant(home.path(), ".claude");
        assert_eq!(
            resolve_user_gsd_tools_from(&home_roots(home.path()), None),
            Some(node_cmd(&user))
        );
    }

    #[test]
    fn the_user_resolver_finds_nothing_when_only_the_project_has_an_install() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        plant(project.path(), ".claude");
        plant(project.path(), "");
        // The project-aware resolver still prefers the project's shim ...
        assert!(resolve_gsd_tools_from(project.path(), &home_roots(home.path())).is_some());
        // ... the writer's resolver has no project argument at all.
        assert_eq!(
            resolve_user_gsd_tools_from(&home_roots(home.path()), None),
            None
        );
    }

    #[test]
    fn the_user_resolver_honours_claude_config_dir_before_codex_home() {
        let home = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        plant(home.path(), ".claude");
        plant(home.path(), ".codex");
        let chosen = plant(cfg.path(), "");
        let roots = InstallRoots {
            home: Some(home.path().to_path_buf()),
            claude_config_dir: Some(cfg.path().as_os_str().to_owned()),
            codex_home: None,
        };
        assert_eq!(
            resolve_user_gsd_tools_from(&roots, None),
            Some(node_cmd(&chosen))
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_user_resolver_path_arm_skips_relative_entries_and_returns_the_full_path() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let exe = bin.path().join("gsd-tools");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([Path::new("."), Path::new("bin"), bin.path()]).unwrap();
        assert_eq!(
            resolve_user_gsd_tools_from(&InstallRoots::default(), Some(&path)),
            Some(GsdToolsCmd {
                program: exe.to_string_lossy().into_owned(),
                prefix_args: Vec::new(),
            })
        );
        let relative_only = std::env::join_paths([Path::new("."), Path::new("bin")]).unwrap();
        assert_eq!(
            resolve_user_gsd_tools_from(&InstallRoots::default(), Some(&relative_only)),
            None
        );
    }
}
