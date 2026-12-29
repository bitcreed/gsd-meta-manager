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

/// A resolved way to invoke GSD's `gsd-tools` launcher.
///
/// Mirrors GSD's own launcher resolution: the `.cjs` shim is run through
/// `node`, while a `gsd-tools` binary found on `PATH` is invoked directly.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GsdToolsCmd {
    /// Program to spawn (`node` for `.cjs` shims, else `gsd-tools`).
    pub(crate) program: String,
    /// Leading args (the `.cjs` path when running through `node`, else empty).
    pub(crate) prefix_args: Vec<String>,
}

impl GsdToolsCmd {
    /// Build a `std::process::Command` for `<launcher> <args...>`.
    fn command(&self, extra: &[&str]) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix_args);
        cmd.args(extra);
        cmd
    }
}

/// Shape of GSD `smart-entry --json` output.
///
/// See gsd-core `tests/smart-entry.unit.test.cjs`:
/// `{ situation, actions: [ { command: "/gsd-...", recommended: bool }, ... ] }`
/// with exactly one `recommended: true`. gsd-core 1.17.0 (e288f4ab2) spells the
/// actions via `formatGsdSlash`, i.e. in the registered hyphen form.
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

/// Parse `gsd-tools smart-entry --json` output into an ordered command list.
///
/// Maps `actions[].command` to a `Vec<String>` with the `recommended: true`
/// command placed FIRST and the remaining commands following in their original
/// order. Returns `None` for malformed/empty JSON or when `actions` is
/// missing/empty. Pure — never spawns a process, never panics.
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

/// Relative path of GSD's launcher shim inside a `gsd-core` directory.
const GSD_TOOLS_SHIM: &str = "bin/gsd-tools.cjs";

/// Ordered `gsd-tools.cjs` candidates for `project_root`. Pure: the home
/// directory and the runtime-home overrides arrive in `roots`, never read from
/// the process.
///
/// **A projection of [`install_candidates`]** (quick 260926-j0a, inferred
/// I-4): each candidate `gsd-core` directory mapped onto its
/// [`GSD_TOOLS_SHIM`], so the launcher resolver and the installed-version
/// detector read ONE list and cannot drift apart. The order mirrors gsd-core
/// 1.16.0 `gsd-core/references/gsd-run-resolver.md` (as reworked by #4834 in
/// 1.15.0; 1.16.0 only extends and reorders the non-Claude home list, which
/// keeps `CLAUDE_CONFIG_DIR` first and still puts it ahead of `CODEX_HOME`):
///   1. `<root>/gsd-core/bin/gsd-tools.cjs`
///   2. `<root>/.claude/gsd-core/bin/gsd-tools.cjs`
///   3. `<root>/.codex/gsd-core/bin/gsd-tools.cjs`
///   4. `${CLAUDE_CONFIG_DIR:-~/.claude}/gsd-core/bin/gsd-tools.cjs`
///   5. `${CODEX_HOME:-~/.codex}/gsd-core/bin/gsd-tools.cjs`
///
/// An override counts only when it is non-blank (the installer's
/// `hasNonBlankOverride`) and absolute after `~` expansion, so an empty,
/// whitespace-only or relative value falls back to the home default; a leading
/// `~` is expanded against home. With neither a
/// home nor an override, only the three project-local candidates are returned.
fn gsd_tools_candidates(project_root: &Path, roots: &InstallRoots) -> Vec<PathBuf> {
    install_candidates(Some(project_root), roots)
        .into_iter()
        .map(|candidate| candidate.gsd_core_dir.join(GSD_TOOLS_SHIM))
        .collect()
}

/// Resolve a runnable `gsd-tools` launcher for `project_root`.
///
/// Thin wrapper over [`resolve_gsd_tools_from`] that supplies
/// [`InstallRoots::from_env`] (home, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`). This is
/// the ONLY place the resolver reads process state for those, so tests never
/// have to mutate the environment.
pub(crate) fn resolve_gsd_tools(project_root: &Path) -> Option<GsdToolsCmd> {
    resolve_gsd_tools_from(project_root, &InstallRoots::from_env())
}

/// Resolve a runnable `gsd-tools` launcher with injected [`InstallRoots`].
///
/// Walks [`gsd_tools_candidates`] in order and runs the first existing
/// `.cjs` shim through `node`; failing that, falls back to a `gsd-tools`
/// executable on `PATH` (invoked directly). Returns `None` when none resolve.
///
/// Follows upstream gsd-core 1.16.0 `gsd-core/references/gsd-run-resolver.md`
/// (#4834). Since #4667 a Codex install is self-contained under
/// `${CODEX_HOME:-~/.codex}/gsd-core`, so a Codex-only machine has no
/// `~/.claude/gsd-core`; the Codex candidates keep such a user on GSD's own
/// `smart-entry` rather than the keyword heuristic. On a dual install the
/// `.claude` home candidate is earlier and still wins.
///
/// `CLAUDE_CONFIG_DIR` is honoured for the Claude home candidate, as
/// upstream's `${CLAUDE_CONFIG_DIR:-$HOME/.claude}` does (quick 260926-j0a).
///
/// Known, deliberate differences from upstream:
///   - upstream's other runtime homes (Gemini, OpenCode, ...) are not probed;
///   - the PATH arm is not gated on `gsd-tools runtime-identity`;
///   - a relative `CLAUDE_CONFIG_DIR` / `CODEX_HOME` counts as unset, whereas
///     upstream's resolver uses it as-is, relative to its own cwd (see
///     [`InstallRoots`]; [inferred 261113-dcl I-1/I-2]).
///
/// The `smart-entry` call pins `GSD_RUNTIME=claude` (see [`smart_entry_command`]):
/// since 1.17.0 (e288f4ab2, #4859) smart-entry spells each action through
/// `resolveRuntime(cwd)` (`GSD_RUNTIME` > project `config.json` `runtime` >
/// install marker), so a Codex-resolved install would answer `$gsd-...`. The pin
/// makes suggestions arrive in the canonical `/gsd-...` spelling, with the same
/// reasoning as `tests/driver_router_conformance.rs` `query_command`. Pre-1.17
/// installs still answer in the colon form. (The in-process executor's
/// `claude_command` / `codex_command` used to repair that at dispatch; both went
/// with it in Phase 31.)
/// [inferred 261016-dx4 I-3]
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

/// Resolve the `gsd-tools` launcher for a **write** the owner confirmed (the
/// acknowledge child), from the user's own installs only.
///
/// Unlike [`resolve_gsd_tools`] this never looks inside a registered project: a
/// cloned repository that ships `.claude/gsd-core/bin/gsd-tools.cjs` would
/// otherwise get its code run, with the TUI's full environment, once the owner
/// presses `A` and `y` (Phase 37 review WR-05). The order is
/// `${CLAUDE_CONFIG_DIR:-~/.claude}`, then `${CODEX_HOME:-~/.codex}`, then an
/// executable `gsd-tools` found through an absolute `PATH` entry. The Config
/// tab's `config-set` saves resolve through here too (quick 261116-kft).
///
/// Unit tests never call it (they force a launcher instead, I-kft-11).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn resolve_user_gsd_tools() -> Option<GsdToolsCmd> {
    resolve_user_gsd_tools_from(
        &InstallRoots::from_env(),
        std::env::var_os("PATH").as_deref(),
    )
}

/// [`resolve_user_gsd_tools`] with the install roots and `PATH` injected.
///
/// The `PATH` arm skips relative entries (`.`, `bin`, empty) and returns the
/// full path of what it found, because the child runs with the project as its
/// working directory and a bare `gsd-tools` would be looked up there.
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

/// Return true if a `gsd-tools` executable is resolvable on `PATH`.
fn gsd_tools_on_path() -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join("gsd-tools");
        candidate.is_file()
    })
}

/// The `smart-entry --json` child for `project_root`, pinned to
/// `GSD_RUNTIME=claude` with `Command::env` (that child only; the process
/// environment is never mutated). [inferred 261016-dx4 I-3]
fn smart_entry_command(launcher: &GsdToolsCmd, project_root: &Path) -> Command {
    let mut cmd = launcher.command(&["smart-entry", "--json"]);
    cmd.current_dir(project_root).env("GSD_RUNTIME", "claude");
    cmd
}

/// How long `smart-entry` may take. It is a node start and a few file reads; past this
/// the keyword heuristic answers.
const SMART_ENTRY_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Run `gsd-tools smart-entry --json` in `project_root` and parse its output.
///
/// Returns `None` on launcher-resolution failure, spawn failure, non-zero
/// exit, no answer within [`SMART_ENTRY_LIMIT`], or parse failure. Never panics — every failure degrades to `None`
/// so the caller can fall back to the keyword heuristic.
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

/// Parse QUEUE.md content into a list of queued actions.
/// Skips empty lines and comment/header lines starting with `#`.
/// Strips leading `- ` prefix from list items.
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

/// Serialize queued actions into QUEUE.md format.
pub fn write_queue_md(actions: &[QueuedAction]) -> String {
    let mut output = String::from("# Queue\n\n");
    for action in actions {
        output.push_str(&format!("- {}\n", action.command));
    }
    output
}

/// Return the canonical and legacy queue file paths for a `.planning/` dir.
///
/// Returns `(canonical, legacy)` where:
///   - canonical = `.planning/meta-manager/QUEUE.md`
///   - legacy    = `.planning/QUEUE.md`
///
/// The queue lives in an app-namespaced subdirectory (`meta-manager/`) rather
/// than at the `.planning/` root to satisfy GSD 1.8.0's `/gsd-health` W019
/// check. That check flags any non-canonical `*.md` FILE at the `.planning/`
/// root (hardcoded allowlist in gsd-core `src/artifacts.cts`, with no user
/// allowlist) but skips subdirectories entirely (`if (!entry.isFile())
/// continue` in gsd-core `src/verify.cts`). Placing the queue under a subdir
/// therefore produces zero health findings.
fn queue_paths(planning_dir: &Path) -> (PathBuf, PathBuf) {
    let canonical = planning_dir.join("meta-manager").join("QUEUE.md");
    let legacy = planning_dir.join("QUEUE.md");
    (canonical, legacy)
}

/// Read queued actions from a project's queue file.
///
/// Reads the canonical `.planning/meta-manager/QUEUE.md` first; if it is absent, the
/// legacy `.planning/QUEUE.md`, so existing installs keep working with no user action.
/// Neither gives an empty vec. Only an absent file falls back: any other error is
/// returned, because the entries of that file are unknown and not gone. Whoever writes
/// the list back must read it with this function.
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

/// Save queued actions to `.planning/meta-manager/QUEUE.md`.
///
/// The file is replaced as a whole and keeps its permission bits; a new one has those of
/// any new file. The `meta-manager/` subdir is created if needed.
/// After a successful write a lingering legacy root `.planning/QUEUE.md` is removed
/// (one-shot migration on first write). An empty queue has no file: both are removed,
/// and one that cannot be is an error.
///
/// Nothing outside the project's own folder is changed: a `.planning` or `meta-manager`
/// that is a link is an error, for a save as for a removal.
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
    // One-shot migration: remove the legacy root queue now that the canonical
    // location holds the current queue.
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

/// Suggest GSD commands based on current project state.
///
/// Prefers GSD 1.8.0's `gsd-tools smart-entry`, which understands situations
/// the keyword heuristic cannot (idle-stranded, external-job-waiting, milestone
/// boundaries) and always returns exactly one recommended `/gsd-*` action. When
/// the project has a resolvable launcher and smart-entry yields a non-empty
/// list, that list is used; otherwise it falls back to the keyword heuristic.
///
/// Any failure falls back to the keyword heuristic.
///
/// The answer is a closure, because `smart-entry` is a child process: `state` is read
/// here, the closure runs in the background.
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

/// True for the milestone-level terminal statuses gsd-core v1.26.0 reads as
/// `completed` (#6176): `awaiting next milestone`, `milestone complete`,
/// `all phases complete` and `<one token> milestone complete`. Anchored on the
/// whole key, as upstream's `STATUS_EXACT_TOKENS` / `STATUS_ANCHORED_PATTERNS`
/// are; phase-level completion and bare `done` are not milestone-terminal
/// (upstream excludes bare `done` as `BARE_DONE_KEY`).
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

/// True for a phase that has its plans and has not started: gsd-core v1.26.0's
/// `planned` token (#7130), which is `planned` itself and `ready to execute`.
/// Matched on the whole key, as upstream's `STATUS_EXACT_TOKENS` is, so prose such
/// as `Phase planned` is not one.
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

/// Keyword-heuristic suggestions derived from the project's status string.
///
/// The original `suggest_next_commands` body, kept as the fallback path when
/// smart-entry is unavailable, plus two statuses that gsd-core v1.26.0 matches as a
/// whole: a finished milestone (#6176, `Awaiting next milestone`) gets
/// `/gsd-new-milestone` first, and a planned phase (#7130) gets the execute command.
/// A planned phase has nothing to verify yet, so no verify command is offered.
fn keyword_suggestions(state: &super::ProjectState) -> Vec<String> {
    let key = status_key(&state.status);
    if is_milestone_terminal_key(&key) {
        return MILESTONE_TERMINAL_SUGGESTIONS
            .iter()
            .map(|c| (*c).to_string())
            .collect();
    }
    let status_lower = state.status.to_lowercase();
    // The phase these commands should target is the one that is actually next
    // on disk, not the one the roadmap's completion count implies — see
    // `ProjectState::active_phase_number`. Suggesting `/gsd-plan-phase 3` for a
    // project already executing phase 4 is worse than suggesting nothing.
    //
    // The phase token is spelled the way gsd-core accepts it (D-12, D-13): a
    // numeric id verbatim (byte-identical to the old `active_phase_number()`
    // text), a custom or bracket id through `command_spelling`. An id with no
    // spelling (an unsafe custom id, a sentinel) gets no phase-bearing
    // suggestion: these are launchable, so the generic ones stay and nothing
    // names a phase the command line cannot carry [inferred, D-12].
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
        // Default fallback
        suggestions.push(format!("/gsd-discuss-phase {}", next_phase));
        suggestions.push(format!("/gsd-plan-phase {}", next_phase));
        suggestions.push(format!("/gsd-execute-phase {}", next_phase));
    }

    // Always include /gsd-quick as a generic suggestion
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

    /// #6176 (gsd-core v1.25.0): the keyword fallback answers a milestone-level
    /// terminal status with smart-entry's `complete` actions, in its order, and
    /// names no phase.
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

    /// The milestone-terminal branch is anchored like upstream's vocabulary:
    /// prose around the key, phase-level completion and bare `done` stay on
    /// the existing `/gsd-progress` branch.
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

    /// #7130 (gsd-core v1.26.0): a planned phase is executed next, not discussed or
    /// planned again.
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

    /// The names in `dir`, sorted.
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

    // --- gsd-tools resolver order (gsd-core 1.16.0 gsd-run-resolver.md) ---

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

    /// quick 260926-j0a (inferred I-4): the resolver honours
    /// `${CLAUDE_CONFIG_DIR:-$HOME/.claude}` as `gsd-run-resolver.md` does —
    /// the override REPLACES `~/.claude`, and a blank one falls back.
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

    /// WR-05: the acknowledge writer resolves the user's install, and the
    /// signature takes no project, so a project-shipped launcher cannot win.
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
