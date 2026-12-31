//! Seeds the per-run `CLAUDE_CONFIG_DIR` outside the driven repository: links to host agent and GSD
//! folders, filtered settings, the gate and `bin/` shims. The global `CLAUDE.md` is deliberately
//! not linked.
//! A bwrap run keeps the gate in the managed tier, so a nested `claude` cannot shed it. No `/tmp`
//! fallback for the data dir: a squatter could pre-create the path.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::atomic_file::write_atomic;
use crate::driverctl::serve::hash8;

use super::host_dirs::HostDirs;
use super::sandbox::is_stripped_env;

const APP_SUBDIR: &str = "gsd-meta-manager";

const DRIVER_SUBDIR: &str = "driver";

/// Host `~/.claude` entries linked read-only into the per-run config dir.
pub const LINK_FROM_HOST: &[&str] = &[
    "agents",
    "commands",
    "skills",
    "gsd-core",
    "get-shit-done",
    "hooks",
    // The host's GSD hooks call helpers under `~/.claude/scripts`; without the link they fail
    // inside the sandbox.
    "scripts",
];

/// The per-run subdirectory that is bound at `/etc/claude-code`.
pub const MANAGED_SUBDIR: &str = "managed";

pub const MANAGED_FILE: &str = "managed-settings.json";

/// The administrator's instructions and MCP servers beside [`MANAGED_FILE`]. A
/// managed-mcp.json also restricts the project's own servers.
const MANAGED_INSTRUCTIONS: &str = "CLAUDE.md";
const MANAGED_MCP_FILE: &str = "managed-mcp.json";

/// Where Claude Code reads managed settings on Linux, on the host and inside the sandbox.
pub const HOST_MANAGED_DIR: &str = "/etc/claude-code";

const MANAGED_DROPIN_DIR: &str = "managed-settings.d";

/// Agent-to-agent and cloud channels a sandboxed driver must not use. Wildcards are Claude Code's
/// own syntax.
pub const DENY_TOOLS: &[&str] = &[
    "Cron*",
    "RemoteTrigger",
    "SendMessage",
    "ListAgents",
    "ScheduleWakeup",
    "DesignSync",
    "mcp__claude_ai_*",
];

/// The `permissions` sub-keys that are lists; every other one is a string or bool setting.
const PERMISSION_LISTS: &[&str] = &["allow", "ask", "deny", "additionalDirectories"];

/// Keys the launcher pins, each already at its strictest. `disableAllHooks` is deliberately not
/// one: a host administrator's `true` stays in force, gate hooks included; the launcher's caps do
/// not depend on them.
const LOCK_KEYS: &[&str] = &[
    "skipWebFetchPreflight",
    "disableClaudeAiConnectors",
    "enableArtifact",
    "disableRemoteControl",
    "crossSessionInbound",
];

/// UI and plugin keys, and `apiKeyHelper`, which outranks `CLAUDE_CODE_OAUTH_TOKEN`.
pub const DROPPED_SETTINGS_KEYS: &[&str] = &[
    "statusLine",
    "enabledPlugins",
    "remoteControlAtStartup",
    "agentPushNotifEnabled",
    "apiKeyHelper",
];

/// In seconds.
const HOOK_TIMEOUT_S: u64 = 20;

/// `None` when the platform has no data dir; never a `/tmp` fallback.
pub fn driver_root() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(APP_SUBDIR).join(DRIVER_SUBDIR))
}

/// Existing host directories to mask because they hold secrets or this app's state outside both
/// `$HOME` and `/tmp`, relocated credential stores included.
pub fn sandbox_dir_masks(dirs: &HostDirs) -> Vec<PathBuf> {
    let app_roots: Vec<PathBuf> = [dirs::data_local_dir(), dirs::config_dir()]
        .into_iter()
        .flatten()
        .map(|d| d.join(APP_SUBDIR))
        .collect();
    sandbox_dir_masks_in(dirs, &app_roots)
}

/// [`sandbox_dir_masks`] with the app roots given. Includes `config_home/git`: the host's git
/// config must not reach the driver.
pub fn sandbox_dir_masks_in(dirs: &HostDirs, app_roots: &[PathBuf]) -> Vec<PathBuf> {
    let candidates: Vec<PathBuf> = app_roots
        .iter()
        .cloned()
        .chain(dirs.credential_dirs())
        .chain([dirs.config_home.join("git")])
        .filter(|d| fs::metadata(d).is_ok_and(|m| m.is_dir()))
        .collect();
    super::sandbox::masks_outside(&dirs.home, &candidates)
}

/// `<root>/<hash8(canonical project)>/<run-id>`. `run_id` must already be a validated run id (one
/// path component).
pub fn run_state_dir_in(root: &Path, canonical_project: &Path, run_id: &str) -> PathBuf {
    root.join(hash8(canonical_project)).join(run_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedSpec {
    pub config_dir: PathBuf,
    /// Read for the links and settings, never written.
    pub host_claude_dir: PathBuf,
    /// Used for hook `$HOME` expansion and the keep-root check. Not derived from `host_claude_dir`,
    /// which may be `$CLAUDE_CONFIG_DIR`.
    pub host_home: PathBuf,
    /// The binary the `driverctl` shim execs.
    pub binary: PathBuf,
    /// The run directory the Stop-guard entry (`driverctl stop-guard --run-dir`) names.
    pub run_dir: PathBuf,
    /// Baked into the `bin/driverctl` shim as `DRIVERCTL_SOCK`.
    pub socket: PathBuf,
    /// True for a bwrap-scope run: the gate goes to `<cfg>/managed` instead of `settings.json`.
    pub managed: bool,
    /// [`HOST_MANAGED_DIR`] in production.
    pub host_managed_dir: PathBuf,
    /// A user hook survives only when every `$HOME` path it names lies inside one of these; empty
    /// keeps none.
    pub keep_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateCommands {
    /// `'<shim>' hook`: the dispatch gate, heartbeat and post-tool entries.
    pub hook: String,
    /// `'<shim>' stop-guard --run-dir '<rd>'`: the Stop guard.
    pub stop_guard: String,
}

pub(super) fn shell_quote(text: &OsStr) -> String {
    let raw = String::from_utf8_lossy(text.as_bytes());
    format!("'{}'", raw.replace('\'', "'\\''"))
}

pub fn hook_command(shim: &Path, verb: &str) -> String {
    format!("{} {verb}", shell_quote(shim.as_os_str()))
}

fn hook_entry(matcher: Option<&str>, command: &str, on_failure_block: bool) -> Value {
    let mut hook = json!({"type": "command", "command": command, "timeout": HOOK_TIMEOUT_S});
    if on_failure_block {
        hook["onFailure"] = json!("block");
    }
    let mut entry = Map::new();
    if let Some(matcher) = matcher {
        entry.insert("matcher".to_owned(), json!(matcher));
    }
    entry.insert("hooks".to_owned(), json!([hook]));
    Value::Object(entry)
}

/// Created, or coerced from a non-array, when absent.
fn hook_list<'a>(hooks: &'a mut Map<String, Value>, event: &str) -> &'a mut Vec<Value> {
    let slot = hooks.entry(event.to_owned()).or_insert_with(|| json!([]));
    if !slot.is_array() {
        *slot = json!([]);
    }
    match slot {
        Value::Array(list) => list,
        _ => unreachable!("the slot was just made an array"),
    }
}

/// Absent, unparsable or not an object reads as empty: a corrupt host file must not block every
/// launch.
fn read_host_settings(host_claude_dir: &Path) -> Map<String, Value> {
    fs::read(host_claude_dir.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

pub const EXE_SNAPSHOT_NAME: &str = "gsd-meta-manager.exe";

/// Linux appends this to `/proc/self/exe`'s target once the file is unlinked.
const DELETED_SUFFIX: &str = " (deleted)";

/// After an in-place upgrade Linux reports ` (deleted)`: strip it if that path exists, else refuse,
/// as a shim naming a missing file fails every spawn with 127.
pub fn resolve_current_exe() -> io::Result<PathBuf> {
    resolve_exe_path(std::env::current_exe()?)
}

fn resolve_exe_path(reported: PathBuf) -> io::Result<PathBuf> {
    if reported.exists() {
        return Ok(reported);
    }
    if let Some(stripped) = reported
        .to_str()
        .and_then(|text| text.strip_suffix(DELETED_SUFFIX))
        .map(PathBuf::from)
    {
        if stripped.exists() {
            return Ok(stripped);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "this binary ({}) no longer exists on disk (replaced or removed while it was starting); start the launch again",
            reported.display()
        ),
    ))
}

/// A binary under the driven `project` is writable by the driver and later run by the host, so it
/// is copied to `<config_dir>/bin/` (temp file, rename) and that copy returned. `project` must be
/// canonical.
pub fn snapshot_exe(exe: &Path, project: &Path, config_dir: &Path) -> io::Result<PathBuf> {
    let real = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_owned());
    if !real.starts_with(project) && !exe.starts_with(project) {
        return Ok(exe.to_owned());
    }
    let bin = config_dir.join("bin");
    create_private_dir(&bin)?;
    let dest = bin.join(EXE_SNAPSHOT_NAME);
    let mut src = fs::File::open(&real)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&bin)?;
    io::copy(&mut src, &mut tmp)?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755))?;
    tmp.persist(&dest).map_err(|e| e.error)?;
    Ok(dest)
}

/// Each created level is 0700.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// The `PreToolUse` gate (`onFailure: block`) goes first and the stop guard is the last `Stop`
/// entry. Shared by both postures so they cannot drift.
fn insert_gate_hooks(hooks: &mut Map<String, Value>, gate: &GateCommands) {
    hook_list(hooks, "PreToolUse").insert(0, hook_entry(Some("Agent|Task"), &gate.hook, true));
    for event in ["SessionStart", "SessionEnd", "Stop"] {
        hook_list(hooks, event).push(hook_entry(None, &gate.hook, false));
    }
    // The last Stop entry, and not fail-closed: a broken guard must never wedge the driver.
    hook_list(hooks, "Stop").push(hook_entry(None, &gate.stop_guard, false));
    hook_list(hooks, "PostToolUse").push(hook_entry(Some("*"), &gate.hook, false));
}

/// Skips exact duplicates; a non-array value is coerced.
fn append_unique(map: &mut Map<String, Value>, key: &str, items: &[Value]) {
    let slot = map.entry(key.to_owned()).or_insert_with(|| json!([]));
    if !slot.is_array() {
        *slot = json!([]);
    }
    if let Value::Array(list) = slot {
        for item in items {
            if !list.contains(item) {
                list.push(item.clone());
            }
        }
    }
}

/// For a run without a managed tier. A non-object `permissions` is replaced.
fn add_deny_list(settings: &mut Map<String, Value>) {
    let permissions = settings
        .entry("permissions".to_owned())
        .or_insert_with(|| json!({}));
    if !permissions.is_object() {
        *permissions = json!({});
    }
    if let Value::Object(permissions) = permissions {
        let deny: Vec<Value> = DENY_TOOLS.iter().map(|t| json!(t)).collect();
        append_unique(permissions, "deny", &deny);
    }
}

/// `matcher` absent or a string, `hooks` an array of objects with a string `type`. Per-type fields
/// and event names vary by release and are not checked.
fn is_well_formed_hook_entry(entry: &Value) -> bool {
    let Value::Object(entry) = entry else {
        return false;
    };
    if entry.get("matcher").is_some_and(|m| !m.is_string()) {
        return false;
    }
    let Some(Value::Array(hooks)) = entry.get("hooks") else {
        return false;
    };
    hooks
        .iter()
        .all(|hook| hook.get("type").is_some_and(Value::is_string) && hook.is_object())
}

/// Keeps array-valued events and their well-formed entries; an event keeping none is omitted.
fn well_formed_hooks(events: &Map<String, Value>) -> Map<String, Value> {
    let mut kept = Map::new();
    for (event, entries) in events {
        let Value::Array(entries) = entries else {
            continue;
        };
        let good: Vec<Value> = entries
            .iter()
            .filter(|entry| is_well_formed_hook_entry(entry))
            .cloned()
            .collect();
        if !good.is_empty() {
            kept.insert(event.clone(), Value::Array(good));
        }
    }
    kept
}

/// Rule lists keep their string items; any other key is kept only if a string or bool, so
/// documented settings are not hidden.
fn well_formed_permissions(permissions: &Map<String, Value>) -> Map<String, Value> {
    let mut kept = Map::new();
    for (key, value) in permissions {
        if PERMISSION_LISTS.contains(&key.as_str()) {
            let Value::Array(items) = value else {
                continue;
            };
            let good: Vec<Value> = items.iter().filter(|i| i.is_string()).cloned().collect();
            if !good.is_empty() {
                kept.insert(key.clone(), Value::Array(good));
            }
        } else if value.is_string() || value.is_boolean() {
            kept.insert(key.clone(), value.clone());
        }
    }
    kept
}

/// Directories the GSD installer puts its hook and helper scripts in.
const GSD_HOOK_MARKERS: &[&str] = &[
    ".claude/hooks/",
    ".claude/gsd-core/",
    ".claude/get-shit-done/",
    ".claude/scripts/",
];

/// `[host_claude_dir, <home>/.claude]`, deduplicated.
fn claude_roots_of(host_claude_dir: &Path, home: &Path) -> Vec<PathBuf> {
    let default = home.join(".claude");
    if host_claude_dir == default {
        vec![default]
    } else {
        vec![host_claude_dir.to_path_buf(), default]
    }
}

/// Root-relative form of [`GSD_HOOK_MARKERS`], matched against every Claude root.
const GSD_HOOK_DIRS: &[&str] = &["hooks", "gsd-core", "get-shit-done", "scripts"];

/// The operator's local agents and phone bridges listen there.
const LOCAL_HOSTS: &[&str] = &["localhost", "127.0.0.1", "[::1]"];

/// Strips `for ... in` candidate lists: GSD probes them for `node` with `-x`, so a missing or
/// disallowed candidate is not a path the hook uses.
fn without_probe_lists(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("for ") {
        let after_for = &rest[start + 4..];
        let list = after_for.find(" in ").and_then(|in_at| {
            let list_start = in_at + 4;
            let end = after_for[list_start..]
                .find("; do")
                .or_else(|| after_for[list_start..].find(";do"))?;
            Some((list_start, list_start + end))
        });
        match list {
            Some((from, to)) => {
                out.push_str(&rest[..start + 4 + from]);
                rest = &after_for[to..];
            }
            None => {
                out.push_str(&rest[..start + 4]);
                rest = after_for;
            }
        }
    }
    out.push_str(rest);
    out
}

fn expand_home(command: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    command
        .replace("${HOME}", &home)
        .replace("$HOME", &home)
        .replace(['"', '\''], "")
}

/// A conservative scanner, not a shell parser: `~`, `$HOME` and `${HOME}` are expanded, other
/// variables are not.
fn home_paths_named(command: &str, home: &Path) -> Vec<PathBuf> {
    without_probe_lists(&expand_home(command, home))
        .split(|c: char| c.is_whitespace() || ";|&<>()`=,{}".contains(c))
        .filter_map(|word| {
            let path = if word == "~" {
                home.to_owned()
            } else if let Some(rest) = word.strip_prefix("~/") {
                home.join(rest)
            } else if word.starts_with('/') {
                PathBuf::from(word)
            } else {
                return None;
            };
            path.starts_with(home).then_some(path)
        })
        .collect()
}

/// Kept only if it is a GSD or rtk hook that reaches no local service and names only paths inside
/// `roots`. Everything else is dropped in both postures.
pub fn hook_is_kept(command: &str, home: &Path, roots: &[PathBuf]) -> bool {
    hook_is_kept_in(command, home, &[home.join(".claude")], roots)
}

/// [`hook_is_kept`] that also recognises a GSD hook under any of `claude_roots`, such as
/// `$CLAUDE_CONFIG_DIR`.
pub fn hook_is_kept_in(
    command: &str,
    home: &Path,
    claude_roots: &[PathBuf],
    roots: &[PathBuf],
) -> bool {
    if LOCAL_HOSTS.iter().any(|host| command.contains(host)) {
        return false;
    }
    let expanded = expand_home(command, home);
    let names_gsd = GSD_HOOK_MARKERS
        .iter()
        .any(|marker| expanded.contains(marker))
        || claude_roots.iter().any(|root| {
            GSD_HOOK_DIRS.iter().any(|dir| {
                let marker = format!("{}/{dir}/", root.to_string_lossy().trim_end_matches('/'));
                expanded.contains(&marker)
            })
        });
    let names_rtk = expanded.split_whitespace().any(|word| {
        Path::new(word)
            .file_name()
            .is_some_and(|name| name == "rtk")
    });
    if !(names_gsd || names_rtk) {
        return false;
    }
    home_paths_named(command, home)
        .iter()
        .all(|path| roots.iter().any(|root| path.starts_with(root)))
}

/// Non-`command` hooks are dropped. Entries and events emptied by this disappear; ones empty before
/// stay, in order.
fn filter_user_hooks(
    hooks: &mut Map<String, Value>,
    home: &Path,
    claude_roots: &[PathBuf],
    roots: &[PathBuf],
) {
    let keep = |hook: &Value| {
        hook.get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| hook_is_kept_in(command, home, claude_roots, roots))
    };
    for entries in hooks.values_mut() {
        let Value::Array(list) = entries else {
            continue;
        };
        list.retain_mut(|entry| {
            let Some(Value::Array(inner)) = entry.get_mut("hooks") else {
                return true;
            };
            let had = inner.len();
            inner.retain(&keep);
            had == 0 || !inner.is_empty()
        });
    }
    hooks.retain(|_, entries| !matches!(entries, Value::Array(list) if list.is_empty()));
}

/// Pure. Drops unwanted keys and scrubbed `env` entries (the block would re-inject them), always
/// skips the web-fetch preflight and claude.ai connectors, drops wrong-shape values and foreign
/// hooks.
/// `disableAllHooks: true` drops the user's hooks, as the key would switch off the gate too. `gate
/// = None` is the bwrap posture (gate in the managed file); `Some` adds the gate and
/// [`DENY_TOOLS`].
pub fn settings_transform(
    host: Value,
    gate: Option<&GateCommands>,
    home: &Path,
    keep_roots: &[PathBuf],
) -> Value {
    settings_transform_in(host, gate, home, &[home.join(".claude")], keep_roots)
}

/// [`settings_transform`] recognising GSD hooks under every one of `claude_roots`.
pub fn settings_transform_in(
    host: Value,
    gate: Option<&GateCommands>,
    home: &Path,
    claude_roots: &[PathBuf],
    keep_roots: &[PathBuf],
) -> Value {
    let mut settings = match host {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    for key in DROPPED_SETTINGS_KEYS {
        settings.remove(*key);
    }
    // Not in `DROPPED_SETTINGS_KEYS`: dropping the key alone would switch the hooks the
    // user turned off back on.
    if settings.remove("disableAllHooks") == Some(json!(true)) {
        settings.remove("hooks");
    }
    if let Some(Value::Object(env)) = settings.get_mut("env") {
        env.retain(|name, _| !is_stripped_env(std::ffi::OsStr::new(name)));
    }
    settings.insert("skipWebFetchPreflight".to_owned(), json!(true));
    settings.insert("disableClaudeAiConnectors".to_owned(), json!(true));
    if settings
        .get("hooks")
        .is_some_and(|hooks| !hooks.is_object())
    {
        settings.insert("hooks".to_owned(), json!({}));
    }
    // Wrong-shape values are dropped first, so a malformed entry never sits beside the gate's own.
    // A non-object `permissions` stays.
    if let Some(Value::Object(hooks)) = settings.get_mut("hooks") {
        *hooks = well_formed_hooks(hooks);
    }
    if let Some(Value::Object(permissions)) = settings.get_mut("permissions") {
        *permissions = well_formed_permissions(permissions);
    }
    // Only GSD and rtk hooks reach the driver, whatever the posture.
    if let Some(Value::Object(hooks)) = settings.get_mut("hooks") {
        filter_user_hooks(hooks, home, claude_roots, keep_roots);
    }
    if let Some(gate) = gate {
        let hooks = settings
            .entry("hooks".to_owned())
            .or_insert_with(|| json!({}));
        if let Value::Object(hooks) = hooks {
            insert_gate_hooks(hooks, gate);
        }
        add_deny_list(&mut settings);
    }
    Value::Object(settings)
}

/// The gate, deny list and locks, then the host policy (well-formed parts only): its arrays are
/// appended after the launcher's, lock keys keep the launcher's value, other values are the host's.
/// `allowManagedHooksOnly` is never set: it would unload the GSD/rtk user hooks.
pub fn managed_settings(gate: &GateCommands, host: &[Value]) -> Value {
    let mut hooks = Map::new();
    insert_gate_hooks(&mut hooks, gate);
    managed_settings_with(hooks, host)
}

/// [`managed_settings`] for one-off runs: no launcher hook at all.
pub fn managed_settings_without_gate(host: &[Value]) -> Value {
    managed_settings_with(Map::new(), host)
}

fn managed_settings_with(hooks: Map<String, Value>, host: &[Value]) -> Value {
    let mut settings = Map::new();
    settings.insert("hooks".to_owned(), Value::Object(hooks));
    settings.insert("permissions".to_owned(), json!({"deny": DENY_TOOLS}));
    settings.insert("skipWebFetchPreflight".to_owned(), json!(true));
    settings.insert("disableClaudeAiConnectors".to_owned(), json!(true));
    settings.insert("enableArtifact".to_owned(), json!(false));
    settings.insert("disableRemoteControl".to_owned(), json!(true));
    settings.insert("crossSessionInbound".to_owned(), json!("refuse"));

    let mut policy = Map::new();
    for doc in host {
        if let Value::Object(doc) = doc {
            merge_host_policy(&mut policy, well_formed_policy(doc));
        }
    }
    for (key, value) in policy {
        if LOCK_KEYS.contains(&key.as_str()) {
            continue;
        }
        match (key.as_str(), value) {
            ("hooks" | "permissions", Value::Object(theirs)) => {
                let Some(Value::Object(ours)) = settings.get_mut(&key) else {
                    continue;
                };
                for (name, value) in theirs {
                    match value {
                        Value::Array(items) => append_unique(ours, &name, &items),
                        // A permission setting: the launcher sets only `deny`, a list, so this
                        // displaces nothing.
                        setting => {
                            ours.insert(name, setting);
                        }
                    }
                }
            }
            (_, value) => {
                settings.insert(key, value);
            }
        }
    }
    Value::Object(settings)
}

/// Malformed `hooks` or `permissions` take no part: the safety tier must not depend on Claude Code
/// refusing such a file.
fn well_formed_policy(doc: &Map<String, Value>) -> Map<String, Value> {
    let mut kept = doc.clone();
    for (key, reduce) in [
        (
            "hooks",
            well_formed_hooks as fn(&Map<String, Value>) -> Map<String, Value>,
        ),
        ("permissions", well_formed_permissions),
    ] {
        match doc.get(key) {
            Some(Value::Object(value)) => {
                kept.insert(key.to_owned(), Value::Object(reduce(value)));
            }
            Some(_) => {
                kept.remove(key);
            }
            None => {}
        }
    }
    kept
}

/// Merges as Claude Code merges `managed-settings.d` (objects by key, lists joined, else replaced),
/// including the values it replaces whole: `fallbackModel`, `modelPicker`, and each entry of
/// `extraKnownMarketplaces` and `managedMcpServers`.
fn merge_host_policy(into: &mut Map<String, Value>, from: Map<String, Value>) {
    for (key, value) in from {
        match (key.as_str(), into.get_mut(&key), value) {
            (
                "extraKnownMarketplaces" | "managedMcpServers",
                Some(Value::Object(ours)),
                Value::Object(theirs),
            ) => ours.extend(theirs),
            ("fallbackModel" | "modelPicker", _, value) => {
                into.insert(key, value);
            }
            (_, _, value) => merge_value(into, key, value),
        }
    }
}

fn merge_value(into: &mut Map<String, Value>, key: String, value: Value) {
    match (into.get_mut(&key), value) {
        (Some(Value::Object(ours)), Value::Object(theirs)) => {
            for (key, value) in theirs {
                merge_value(ours, key, value);
            }
        }
        (Some(Value::Array(_)), Value::Array(items)) => append_unique(into, &key, &items),
        (_, value) => {
            into.insert(key, value);
        }
    }
}

/// `managed-settings.json`, then `managed-settings.d/*.json` by name. Absent is no policy; an
/// unlistable folder or a non-object file is an error, so a run never silently lacks the
/// administrator's policy.
pub fn read_host_managed(dir: &Path) -> io::Result<Vec<Value>> {
    let mut files: Vec<PathBuf> = Vec::new();
    let main = dir.join(MANAGED_FILE);
    if main.is_file() {
        files.push(main);
    }
    let dropin_dir = dir.join(MANAGED_DROPIN_DIR);
    match fs::read_dir(&dropin_dir) {
        Ok(entries) => {
            let mut dropins: Vec<PathBuf> = entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<io::Result<_>>()?;
            dropins.retain(|path| {
                let hidden = path
                    .file_name()
                    .is_some_and(|name| name.as_bytes().starts_with(b"."));
                !hidden && path.extension() == Some(OsStr::new("json")) && path.is_file()
            });
            dropins.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            files.extend(dropins);
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) => {}
        Err(e) => {
            return Err(io::Error::new(
                e.kind(),
                format!("host managed settings {}: {e}", dropin_dir.display()),
            ))
        }
    }
    let mut docs = Vec::new();
    for path in files {
        let bytes = fs::read(&path)?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            docs.push(json!({}));
            continue;
        }
        let invalid = |why: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "host managed settings {} is not a JSON object ({why}); Claude Code refuses to start on such a file, so the launch is refused",
                    path.display()
                ),
            )
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(doc @ Value::Object(_)) => docs.push(doc),
            Ok(_) => return Err(invalid("another JSON value")),
            Err(e) => return Err(invalid(&e.to_string())),
        }
    }
    Ok(docs)
}

/// Name and content, `None` when the host has none.
type ManagedCopy = (&'static str, Option<Vec<u8>>);

/// Read by name: other files are unchecked and stay outside. Only a missing file counts as none;
/// any other fault is an error, or the run would lack the policy.
fn read_host_managed_files(dir: &Path) -> io::Result<[ManagedCopy; 2]> {
    let read = |name: &str| match fs::read(dir.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("host managed file {}: {e}", dir.join(name).display()),
        )),
    };
    let mcp = read(MANAGED_MCP_FILE)?
        .map(|bytes| {
            mcp_file_for_sandbox(&bytes).map_err(|why| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "host managed MCP file {} is not a JSON object ({why}); a run would \
                         miss its restrictions, so the launch is refused",
                        dir.join(MANAGED_MCP_FILE).display()
                    ),
                )
            })
        })
        .transpose()?;
    Ok([
        (MANAGED_INSTRUCTIONS, read(MANAGED_INSTRUCTIONS)?),
        (MANAGED_MCP_FILE, mcp),
    ])
}

/// Without the servers' `env` and `headers`, which can hold credentials the driver could read. A
/// non-object `mcpServers` is emptied.
fn mcp_file_for_sandbox(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut doc = match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err("another JSON value".to_owned()),
        Err(e) => return Err(e.to_string()),
    };
    match doc.get_mut("mcpServers") {
        Some(Value::Object(servers)) => {
            for server in servers.values_mut() {
                if let Value::Object(server) = server {
                    server.remove("env");
                    server.remove("headers");
                }
            }
        }
        Some(other) => *other = json!({}),
        None => {}
    }
    serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())
}

struct ManagedTier {
    settings: Value,
    copies: [ManagedCopy; 2],
}

impl ManagedTier {
    /// Writes nothing, so an unusable host file refuses the launch before anything is created.
    fn read(dir: &Path, settings: impl FnOnce(&[Value]) -> Value) -> io::Result<Self> {
        Ok(ManagedTier {
            settings: settings(&read_host_managed(dir)?),
            copies: read_host_managed_files(dir)?,
        })
    }

    /// Also removes a copy whose original is gone.
    fn write(&self, dir: &Path) -> io::Result<()> {
        create_private_dir(dir)?;
        write_json(&dir.join(MANAGED_FILE), &self.settings)?;
        for (name, content) in &self.copies {
            let path = dir.join(name);
            match content {
                Some(content) => write_atomic(&path, content, 0o600)?,
                None => match fs::remove_file(&path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                },
            }
        }
        Ok(())
    }
}

/// `home` is separate because `host_claude_dir` may be `$CLAUDE_CONFIG_DIR`.
fn run_settings(
    host_claude_dir: &Path,
    home: &Path,
    gate: Option<&GateCommands>,
    keep_roots: &[PathBuf],
) -> Value {
    settings_transform_in(
        Value::Object(read_host_settings(host_claude_dir)),
        gate,
        home,
        &claude_roots_of(host_claude_dir, home),
        keep_roots,
    )
}

/// Indented, mode 0600.
fn write_json(path: &Path, value: &Value) -> io::Result<()> {
    let rendered = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(path, &rendered, 0o600)
}

/// What driver and one-off runs share; callers add only their shims.
fn seed_common(
    config_dir: &Path,
    host_claude_dir: &Path,
    managed: Option<&ManagedTier>,
    settings: &Value,
) -> io::Result<()> {
    create_private_dir(&config_dir.join("bin"))?;

    for name in LINK_FROM_HOST {
        let src = host_claude_dir.join(name);
        let dst = config_dir.join(name);
        if src.exists() && fs::symlink_metadata(&dst).is_err() {
            std::os::unix::fs::symlink(&src, &dst)?;
        }
    }

    if let Some(managed) = managed {
        managed.write(&config_dir.join(MANAGED_SUBDIR))?;
    }
    write_json(&config_dir.join("settings.json"), settings)?;

    let onboarding = config_dir.join(".claude.json");
    if fs::symlink_metadata(&onboarding).is_err() {
        write_atomic(&onboarding, br#"{"hasCompletedOnboarding": true}"#, 0o600)?;
    }
    Ok(())
}

/// Idempotent: `settings.json` and the shim are rewritten every launch, links and `.claude.json`
/// only when absent.
pub fn seed(spec: &SeedSpec) -> io::Result<()> {
    let bin = spec.config_dir.join("bin");
    let shim = bin.join("driverctl");
    let gate = GateCommands {
        hook: hook_command(&shim, "hook"),
        stop_guard: hook_command(
            &shim,
            &format!(
                "stop-guard --run-dir {}",
                shell_quote(spec.run_dir.as_os_str())
            ),
        ),
    };
    let managed = if spec.managed {
        Some(ManagedTier::read(&spec.host_managed_dir, |host| {
            managed_settings(&gate, host)
        })?)
    } else {
        None
    };
    let settings = run_settings(
        &spec.host_claude_dir,
        &spec.host_home,
        (!spec.managed).then_some(&gate),
        &spec.keep_roots,
    );
    seed_common(
        &spec.config_dir,
        &spec.host_claude_dir,
        managed.as_ref(),
        &settings,
    )?;

    // The socket is pinned in the read-only shim: a driver that unsets `DRIVERCTL_SOCK` cannot
    // detach a hook or call from the gate.
    let script = format!(
        "#!/bin/sh\nDRIVERCTL_SOCK={}; export DRIVERCTL_SOCK\nexec {} driverctl \"$@\"\n",
        shell_quote(spec.socket.as_os_str()),
        shell_quote(spec.binary.as_os_str())
    );
    write_atomic(&shim, script.as_bytes(), 0o755)?;

    // Puts only `next` on `PATH`, so a typo cannot run `driver launch`. A convenience, not a
    // security boundary: the sandbox is that.
    let next_shim = bin.join("gsd-meta-manager");
    let next_script = format!(
        "#!/bin/sh\ncase \"$1\" in\n  next) shift; exec {} next \"$@\" ;;\n  *) echo \"gsd-meta-manager: only 'next' is available inside the driver sandbox\" >&2; exit 2 ;;\nesac\n",
        shell_quote(spec.binary.as_os_str())
    );
    write_atomic(&next_shim, next_script.as_bytes(), 0o755)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneoffSeedSpec {
    pub config_dir: PathBuf,
    /// Read for the links and settings, never written.
    pub host_claude_dir: PathBuf,
    /// The host `$HOME` the hook filter uses; see [`SeedSpec::host_home`].
    pub host_home: PathBuf,
    /// The binary the `bin/gsd-meta-manager` shim execs.
    pub binary: PathBuf,
    /// The run's report directory, pinned in the shim as `GSDMM_ONEOFF_REPORT_DIR`.
    pub report_dir: PathBuf,
    /// True for a bwrap-scope run: the deny list goes to `<cfg>/managed`.
    pub managed: bool,
    /// The host's managed-settings directory; see [`SeedSpec::host_managed_dir`].
    pub host_managed_dir: PathBuf,
    /// The `$HOME` entries the sandbox re-binds; empty keeps no user hook.
    pub keep_roots: Vec<PathBuf>,
}

/// Same as `crate::oneoff::REPORT_DIR_ENV`.
const ONEOFF_REPORT_DIR_ENV: &str = "GSDMM_ONEOFF_REPORT_DIR";

/// Like [`seed`] but with **no gate hook, no Stop-guard, no `bin/driverctl`**, and a shim that runs
/// only `taskctl` with the report directory pinned.
pub fn seed_oneoff(spec: &OneoffSeedSpec) -> io::Result<()> {
    let mut settings = run_settings(
        &spec.host_claude_dir,
        &spec.host_home,
        None,
        &spec.keep_roots,
    );
    let managed = if spec.managed {
        Some(ManagedTier::read(
            &spec.host_managed_dir,
            managed_settings_without_gate,
        )?)
    } else {
        if let Value::Object(settings) = &mut settings {
            add_deny_list(settings);
        }
        None
    };
    seed_common(
        &spec.config_dir,
        &spec.host_claude_dir,
        managed.as_ref(),
        &settings,
    )?;

    // The pinned report dir is a convenience, not a boundary (the sandbox's writable binds are).
    let shim = spec.config_dir.join("bin/gsd-meta-manager");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\n  taskctl) {ONEOFF_REPORT_DIR_ENV}={}; export {ONEOFF_REPORT_DIR_ENV}; exec {} \"$@\" ;;\n  *) echo \"gsd-meta-manager: only 'taskctl' is available inside the one-off sandbox\" >&2; exit 2 ;;\nesac\n",
        shell_quote(spec.report_dir.as_os_str()),
        shell_quote(spec.binary.as_os_str())
    );
    write_atomic(&shim, script.as_bytes(), 0o755)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn oneoff_spec(root: &TempDir, managed: bool) -> OneoffSeedSpec {
        OneoffSeedSpec {
            config_dir: root.path().join("cfg"),
            host_claude_dir: root.path().join("host"),
            host_home: root.path().to_path_buf(),
            binary: PathBuf::from("/opt/gsd mm/gsd-meta-manager"),
            report_dir: root.path().join("run/report"),
            managed,
            host_managed_dir: root.path().join("no-host-managed"),
            keep_roots: Vec::new(),
        }
    }

    #[test]
    fn seed_oneoff_managed_writes_the_links_a_gate_free_managed_file_and_a_taskctl_shim() {
        let root = TempDir::new().unwrap();
        let host = root.path().join("host");
        fs::create_dir_all(host.join("skills")).unwrap();
        fs::create_dir_all(host.join("gsd-core")).unwrap();
        let spec = oneoff_spec(&root, true);
        seed_oneoff(&spec).unwrap();
        let cfg = &spec.config_dir;
        assert!(fs::symlink_metadata(cfg.join("skills"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::symlink_metadata(cfg.join("gsd-core"))
            .unwrap()
            .file_type()
            .is_symlink());
        let settings = fs::read_to_string(cfg.join("settings.json")).unwrap();
        assert!(!settings.contains("driverctl"), "{settings}");
        let managed: Value =
            serde_json::from_slice(&fs::read(cfg.join(MANAGED_SUBDIR).join(MANAGED_FILE)).unwrap())
                .unwrap();
        assert_eq!(managed["hooks"], json!({}));
        assert_eq!(managed["permissions"]["deny"], json!(DENY_TOOLS));
        for key in LOCK_KEYS {
            assert!(managed.get(*key).is_some(), "lock {key}");
        }
        assert!(!managed.to_string().contains("driverctl"));
        assert!(fs::symlink_metadata(cfg.join("bin/driverctl")).is_err());
        let shim = fs::read_to_string(cfg.join("bin/gsd-meta-manager")).unwrap();
        assert!(shim.contains("taskctl)"), "{shim}");
        assert!(shim.contains(&format!(
            "GSDMM_ONEOFF_REPORT_DIR='{}'",
            spec.report_dir.display()
        )));
        assert!(
            shim.contains("exec '/opt/gsd mm/gsd-meta-manager' \"$@\""),
            "{shim}"
        );
        assert!(shim.contains("exit 2"));
        assert!(!shim.contains("next"));
    }

    #[test]
    fn seed_oneoff_shim_runs_taskctl_only() {
        let root = TempDir::new().unwrap();
        let spec = oneoff_spec(&root, false);
        seed_oneoff(&spec).unwrap();
        let shim = spec.config_dir.join("bin/gsd-meta-manager");
        let script = fs::read_to_string(&shim).unwrap();
        // Parsed rather than executed: spawning is reserved to the launcher's process seam.
        let arms: Vec<&str> = script
            .lines()
            .map(str::trim_start)
            .filter(|l| l.contains(") "))
            .map(|l| l.split(')').next().unwrap())
            .collect();
        assert_eq!(arms, ["taskctl", "*"]);
    }

    #[test]
    fn seed_oneoff_degraded_puts_the_deny_list_in_settings_and_writes_no_managed_dir() {
        let root = TempDir::new().unwrap();
        let spec = oneoff_spec(&root, false);
        seed_oneoff(&spec).unwrap();
        let settings: Value =
            serde_json::from_slice(&fs::read(spec.config_dir.join("settings.json")).unwrap())
                .unwrap();
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for tool in DENY_TOOLS {
            assert!(deny.contains(&json!(tool)), "{tool}");
        }
        assert!(settings.get("hooks").is_none_or(|h| h == &json!({})));
        assert!(!settings.to_string().contains("driverctl"));
        assert!(fs::symlink_metadata(spec.config_dir.join(MANAGED_SUBDIR)).is_err());
        assert!(fs::symlink_metadata(spec.config_dir.join("bin/driverctl")).is_err());
    }

    #[test]
    fn sandbox_dir_masks_in_masks_relocated_credential_dirs_outside_home() {
        let home = TempDir::new().unwrap();
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&base).unwrap();
        let outside = tempfile::Builder::new()
            .prefix("dck-xdg-")
            .tempdir_in(base)
            .unwrap();
        if outside.path().starts_with("/tmp") {
            eprintln!("skipped: the build tree is under /tmp");
            return;
        }
        let cfg = outside.path().join("cfg");
        let data = outside.path().join("data");
        for dir in ["gh", "gcloud", "glab-cli", "git", "other"] {
            fs::create_dir_all(cfg.join(dir)).unwrap();
        }
        fs::create_dir_all(data.join("keyrings")).unwrap();
        // `glab-cli` exists, `aws` is not a relocated store, and an app root exists.
        let app = outside.path().join("app/gsd-meta-manager");
        fs::create_dir_all(&app).unwrap();
        let env = |name: &str| match name {
            "XDG_CONFIG_HOME" => Some(cfg.clone().into_os_string()),
            "XDG_DATA_HOME" => Some(data.clone().into_os_string()),
            _ => None,
        };
        let dirs = HostDirs::resolve(home.path(), env);
        let got = sandbox_dir_masks_in(&dirs, &[app.clone(), outside.path().join("missing")]);
        assert_eq!(
            got,
            [
                app,
                cfg.join("gh"),
                cfg.join("gcloud"),
                cfg.join("glab-cli"),
                data.join("keyrings"),
                cfg.join("git"),
            ]
        );

        // Under `$HOME` the tmpfs `$HOME` hides them; nothing is named. Nothing that
        // does not exist is named either.
        let under = home.path().join("cfg");
        fs::create_dir_all(under.join("gh")).unwrap();
        let env = |name: &str| (name == "XDG_CONFIG_HOME").then(|| under.clone().into_os_string());
        let dirs = HostDirs::resolve(home.path(), env);
        assert!(sandbox_dir_masks_in(&dirs, &[]).is_empty());
        let empty = HostDirs::resolve(Path::new("/nonexistent/home"), |_| None);
        assert!(sandbox_dir_masks_in(&empty, &[]).is_empty());
    }

    #[test]
    fn hook_is_kept_in_recognises_every_claude_root() {
        let home = Path::new("/home/u");
        let profile = PathBuf::from("/srv/profiles/work");
        let roots = vec![PathBuf::from("/home/u/.claude"), profile.clone()];
        let keep_roots = vec![home.join(".claude/hooks")];
        let under_profile = "node /srv/profiles/work/hooks/gsd-y.js";
        let other_profile = "node /srv/profiles/work/bin/other.sh";
        let default_root = "node /home/u/.claude/hooks/gsd-x.js";
        // Only the root-aware entry knows the profile.
        assert!(hook_is_kept_in(under_profile, home, &roots, &keep_roots));
        assert!(!hook_is_kept(under_profile, home, &keep_roots));
        assert!(!hook_is_kept_in(other_profile, home, &roots, &keep_roots));
        // The plain wrapper keeps a default-root hook.
        assert!(hook_is_kept(default_root, home, &keep_roots));
        assert!(hook_is_kept_in(default_root, home, &roots, &keep_roots));
        assert!(!hook_is_kept(default_root, home, &[]));
    }

    fn spec(root: &TempDir) -> SeedSpec {
        SeedSpec {
            config_dir: root.path().join("cfg"),
            host_claude_dir: root.path().join("host"),
            host_home: root.path().to_path_buf(),
            binary: PathBuf::from("/opt/gsd mm/gsd-meta-manager"),
            run_dir: root.path().join("run"),
            socket: PathBuf::from("/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock"),
            managed: false,
            host_managed_dir: root.path().join("no-host-managed"),
            keep_roots: Vec::new(),
        }
    }

    fn settings_of(spec: &SeedSpec) -> Value {
        serde_json::from_slice(&fs::read(spec.config_dir.join("settings.json")).unwrap()).unwrap()
    }

    #[test]
    fn hook_command_single_quotes_the_shim_path() {
        assert_eq!(
            hook_command(Path::new("/a b/it's/driverctl"), "hook"),
            r"'/a b/it'\''s/driverctl' hook"
        );
    }

    #[test]
    fn run_state_dir_is_root_hash_and_run_id() {
        let dir = run_state_dir_in(Path::new("/r"), Path::new("/proj"), "r1");
        assert_eq!(
            dir,
            Path::new("/r").join(hash8(Path::new("/proj"))).join("r1")
        );
    }

    #[test]
    fn a_binary_under_the_project_is_copied_out_and_any_other_is_left_alone() {
        let root = TempDir::new().unwrap();
        let base = fs::canonicalize(root.path()).unwrap();
        let project = base.join("proj");
        let target = project.join("target/debug");
        fs::create_dir_all(&target).unwrap();
        let exe = target.join("gsd-meta-manager");
        fs::write(&exe, b"#!/bin/sh\necho built\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let cfg = base.join("state/claude-config");
        let snap = snapshot_exe(&exe, &project, &cfg).unwrap();
        assert_eq!(snap, cfg.join("bin").join(EXE_SNAPSHOT_NAME));
        assert!(!snap.starts_with(&project));
        assert_eq!(fs::read(&snap).unwrap(), fs::read(&exe).unwrap());
        assert_eq!(
            fs::metadata(&snap).unwrap().permissions().mode() & 0o777,
            0o755
        );
        // The project's own copy is writable and replaceable (cargo build), the
        // snapshot does not follow it, and a second snapshot replaces the first.
        fs::write(&exe, b"rebuilt").unwrap();
        assert_ne!(fs::read(&snap).unwrap(), b"rebuilt");
        assert_eq!(snapshot_exe(&exe, &project, &cfg).unwrap(), snap);
        assert_eq!(fs::read(&snap).unwrap(), b"rebuilt");
        // A symlink outside the project that points into it is also copied.
        let link = base.join("link");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        assert_eq!(snapshot_exe(&link, &project, &cfg).unwrap(), snap);
        // A binary outside the project is returned unchanged and nothing is copied.
        let outside = base.join("installed/gsd-meta-manager");
        fs::create_dir_all(outside.parent().unwrap()).unwrap();
        fs::write(&outside, b"x").unwrap();
        let cfg2 = base.join("state2/claude-config");
        assert_eq!(snapshot_exe(&outside, &project, &cfg2).unwrap(), outside);
        assert!(!cfg2.exists());
    }

    #[test]
    fn a_deleted_suffix_is_stripped_when_the_file_exists_and_refused_otherwise() {
        let root = TempDir::new().unwrap();
        let exe = root.path().join("gsd-meta-manager");
        fs::write(&exe, b"x").unwrap();
        let reported = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(resolve_exe_path(reported).unwrap(), exe);
        assert_eq!(resolve_exe_path(exe.clone()).unwrap(), exe);
        fs::remove_file(&exe).unwrap();
        let gone = PathBuf::from(format!("{} (deleted)", exe.display()));
        let err = resolve_exe_path(gone).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains("no longer exists"), "{err}");
    }

    #[test]
    fn a_non_array_host_deny_list_does_not_replace_the_launchers() {
        let gate = GateCommands {
            hook: "h".to_owned(),
            stop_guard: "s".to_owned(),
        };
        let host = vec![json!({"permissions": {"deny": "x", "ask": "y"}})];
        let managed = managed_settings(&gate, &host);
        let deny = managed["permissions"]["deny"].as_array().expect("array");
        assert_eq!(deny.len(), DENY_TOOLS.len());
        assert!(deny.iter().any(|v| v == "RemoteTrigger"));
        // A non-array host list is dropped even when the launcher does not hold it.
        assert!(managed["permissions"].get("ask").is_none());
    }

    /// Every non-object JSON shape.
    fn non_object_shapes() -> Vec<Value> {
        vec![
            json!("x"),
            json!([]),
            json!([{"matcher": "Bash", "hooks": [{"type": "command", "command": "admin-audit"}]}]),
            json!(null),
            json!(7),
            json!(true),
        ]
    }

    #[test]
    fn a_non_object_host_hooks_or_permissions_never_replaces_the_managed_gate() {
        let gate = GateCommands {
            hook: "h".to_owned(),
            stop_guard: "s".to_owned(),
        };
        let baseline = managed_settings(&gate, &[]);
        for key in ["hooks", "permissions"] {
            for shape in non_object_shapes() {
                let mut doc = Map::new();
                doc.insert(key.to_owned(), shape.clone());
                assert_eq!(
                    managed_settings(&gate, &[Value::Object(doc)]),
                    baseline,
                    "host {key} = {shape} changed the managed settings"
                );
            }
        }

        // A malformed value does not stop the rest of the merge, nor a later doc.
        let admin_hook =
            json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "admin-audit"}]});
        let host = vec![
            json!({"hooks": "x", "permissions": null, "model": "admin"}),
            json!({"permissions": {"deny": ["Edit"]}, "hooks": {"PreToolUse": [admin_hook]}}),
        ];
        let managed = managed_settings(&gate, &host);
        assert_eq!(managed["model"], "admin");
        let mut want_deny: Vec<Value> = DENY_TOOLS.iter().map(|t| json!(t)).collect();
        want_deny.push(json!("Edit"));
        assert_eq!(managed["permissions"]["deny"], Value::Array(want_deny));
        let gate_entry = baseline["hooks"]["PreToolUse"][0].clone();
        assert_eq!(
            managed["hooks"]["PreToolUse"],
            json!([gate_entry, admin_hook])
        );
    }

    #[test]
    fn a_non_object_host_hooks_or_permissions_never_replaces_the_degraded_gate() {
        let gate = GateCommands {
            hook: "h".to_owned(),
            stop_guard: "s".to_owned(),
        };
        let home = Path::new("/home/u");
        let baseline = settings_transform(json!({}), Some(&gate), home, &[]);
        for key in ["hooks", "permissions"] {
            for shape in non_object_shapes() {
                let mut doc = Map::new();
                doc.insert(key.to_owned(), shape.clone());
                assert_eq!(
                    settings_transform(Value::Object(doc), Some(&gate), home, &[]),
                    baseline,
                    "host {key} = {shape} changed the degraded settings"
                );
            }
        }
    }

    /// Both posture tests loop over this one list, so the postures cannot drift.
    fn wrong_shape_nested_host_docs() -> Vec<Value> {
        let mut docs = Vec::new();
        for event in ["PreToolUse", "Stop", "Notification"] {
            for wrong in [
                json!("x"),
                json!({"matcher": "Bash", "hooks": []}),
                json!(null),
                json!(7),
                json!(true),
            ] {
                docs.push(json!({"hooks": {event: wrong}}));
            }
        }
        for event in ["PreToolUse", "Notification"] {
            for entry in [
                json!("x"),
                json!(7),
                json!(null),
                json!([]),
                json!({"matcher": "Bash"}),
                json!({"hooks": "x"}),
                json!({"hooks": {}}),
                json!({"hooks": [7]}),
                json!({"hooks": [{"command": "x"}]}),
                json!({"hooks": [{"type": 7, "command": "x"}]}),
                json!({"matcher": 7, "hooks": []}),
            ] {
                docs.push(json!({"hooks": {event: [entry]}}));
            }
        }
        for list in PERMISSION_LISTS {
            for wrong in [
                json!("x"),
                json!({"x": 1}),
                json!(null),
                json!(7),
                json!(true),
            ] {
                docs.push(json!({"permissions": {*list: wrong}}));
            }
            docs.push(json!({"permissions": {*list: [7, null, true, {}, ["Edit"]]}}));
        }
        for key in ["defaultMode", "disableBypassPermissionsMode", "x"] {
            for wrong in [json!([]), json!({}), json!(null), json!(7)] {
                docs.push(json!({"permissions": {key: wrong}}));
            }
        }
        docs
    }

    fn test_gate() -> GateCommands {
        GateCommands {
            hook: "h".to_owned(),
            stop_guard: "s".to_owned(),
        }
    }

    #[test]
    fn a_wrong_shape_nested_host_value_never_reaches_the_managed_file() {
        let gate = test_gate();
        let baseline = managed_settings(&gate, &[]);
        for doc in wrong_shape_nested_host_docs() {
            assert_eq!(
                managed_settings(&gate, std::slice::from_ref(&doc)),
                baseline,
                "host doc {doc} changed the managed settings"
            );
        }
    }

    #[test]
    fn a_wrong_shape_nested_host_value_never_reaches_the_degraded_settings() {
        let gate = test_gate();
        let home = Path::new("/home/u");
        let baseline = settings_transform(json!({}), Some(&gate), home, &[]);
        for doc in wrong_shape_nested_host_docs() {
            assert_eq!(
                settings_transform(doc.clone(), Some(&gate), home, &[]),
                baseline,
                "host doc {doc} changed the degraded settings"
            );
        }
    }

    #[test]
    fn well_formed_host_values_still_merge_beside_wrong_shape_ones() {
        let gate = test_gate();
        let home = Path::new("/home/u");
        let h = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"}]});
        let host = json!({
            "hooks": {"PreToolUse": ["x", h, {"hooks": "x"}]},
            "permissions": {
                "deny": [7, "Edit"],
                "allow": "x",
                "defaultMode": "default",
                "disableBypassPermissionsMode": "disable",
                "blockReadsOutsideWorkingDirectories": true,
                "x": 7
            }
        });

        let managed = managed_settings(&gate, std::slice::from_ref(&host));
        let base_managed = managed_settings(&gate, &[]);
        assert_eq!(
            managed["hooks"]["PreToolUse"],
            json!([base_managed["hooks"]["PreToolUse"][0].clone(), h])
        );
        let mut want_deny: Vec<Value> = DENY_TOOLS.iter().map(|t| json!(t)).collect();
        want_deny.push(json!("Edit"));
        assert_eq!(managed["permissions"]["deny"], Value::Array(want_deny));

        let degraded = settings_transform(host, Some(&gate), home, &[]);
        let base_degraded = settings_transform(json!({}), Some(&gate), home, &[]);
        assert_eq!(
            degraded["hooks"]["PreToolUse"],
            json!([base_degraded["hooks"]["PreToolUse"][0].clone(), h])
        );
        let mut want_deny = vec![json!("Edit")];
        want_deny.extend(DENY_TOOLS.iter().map(|t| json!(t)));
        assert_eq!(degraded["permissions"]["deny"], Value::Array(want_deny));

        for out in [&managed, &degraded] {
            assert!(out["permissions"].get("allow").is_none());
            assert!(out["permissions"].get("x").is_none());
            assert_eq!(out["permissions"]["defaultMode"], "default");
            assert_eq!(
                out["permissions"]["disableBypassPermissionsMode"],
                "disable"
            );
            assert_eq!(
                out["permissions"]["blockReadsOutsideWorkingDirectories"],
                true
            );
            let hooks = out["hooks"].as_object().unwrap();
            assert_eq!(&well_formed_hooks(hooks), hooks);
            let permissions = out["permissions"].as_object().unwrap();
            assert_eq!(&well_formed_permissions(permissions), permissions);
        }
    }

    #[test]
    fn seed_without_a_host_dir_still_seeds_the_gate() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        seed(&spec).unwrap();
        let settings = settings_of(&spec);
        let pre = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(pre["matcher"], "Agent|Task");
        assert_eq!(pre["hooks"][0]["onFailure"], "block");
        assert_eq!(pre["hooks"][0]["timeout"], 20);
        let shim = spec.config_dir.join("bin/driverctl");
        assert_eq!(
            pre["hooks"][0]["command"],
            format!("'{}' hook", shim.display())
        );
        for event in ["SessionStart", "SessionEnd", "Stop"] {
            let entry = &settings["hooks"][event][0];
            assert!(entry.get("matcher").is_none(), "{event}");
            assert!(entry["hooks"][0].get("onFailure").is_none(), "{event}");
        }
        assert_eq!(settings["hooks"]["PostToolUse"][0]["matcher"], "*");
        let onboarding = fs::read_to_string(spec.config_dir.join(".claude.json")).unwrap();
        assert!(onboarding.contains("hasCompletedOnboarding"));
    }

    #[test]
    fn seed_keeps_host_hooks_after_the_gate_and_drops_the_dropped_keys() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        fs::create_dir_all(spec.host_claude_dir.join("agents")).unwrap();
        fs::write(
            spec.host_claude_dir.join("settings.json"),
            json!({
                "statusLine": {"type": "command"},
                "enabledPlugins": {"x": true},
                "remoteControlAtStartup": true,
                "agentPushNotifEnabled": true,
                "model": "opus",
                "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": []}]}
            })
            .to_string(),
        )
        .unwrap();
        seed(&spec).unwrap();
        let settings = settings_of(&spec);
        for key in DROPPED_SETTINGS_KEYS {
            assert!(settings.get(*key).is_none(), "{key}");
        }
        assert_eq!(settings["model"], "opus");
        assert_eq!(settings["hooks"]["PreToolUse"][0]["matcher"], "Agent|Task");
        assert_eq!(settings["hooks"]["PreToolUse"][1]["matcher"], "Bash");
        assert!(fs::symlink_metadata(spec.config_dir.join("agents"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::symlink_metadata(spec.config_dir.join("skills")).is_err());
    }

    #[test]
    fn seed_is_idempotent_and_does_not_stack_hooks() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        seed(&spec).unwrap();
        fs::write(spec.config_dir.join(".claude.json"), "{\"mine\": 1}").unwrap();
        seed(&spec).unwrap();
        let settings = settings_of(&spec);
        assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
        // The heartbeat and the Stop guard: two entries, however many seeds.
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert!(stop[1]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("stop-guard --run-dir"));
        let onboarding = fs::read_to_string(spec.config_dir.join(".claude.json")).unwrap();
        assert!(
            onboarding.contains("mine"),
            "an existing .claude.json is kept"
        );
    }

    #[test]
    fn the_shim_execs_the_binary_with_driverctl() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        seed(&spec).unwrap();
        let shim = spec.config_dir.join("bin/driverctl");
        assert_eq!(
            fs::read_to_string(&shim).unwrap(),
            "#!/bin/sh\nDRIVERCTL_SOCK='/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock'; export DRIVERCTL_SOCK\nexec '/opt/gsd mm/gsd-meta-manager' driverctl \"$@\"\n"
        );
        let mode = fs::metadata(&shim).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        let dir_mode = fs::metadata(&spec.config_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
    }

    const NEXT_SHIM: &str = "#!/bin/sh\ncase \"$1\" in\n  next) shift; exec '/opt/gsd mm/gsd-meta-manager' next \"$@\" ;;\n  *) echo \"gsd-meta-manager: only 'next' is available inside the driver sandbox\" >&2; exit 2 ;;\nesac\n";

    #[test]
    fn the_gsd_meta_manager_shim_execs_next_and_refuses_everything_else() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        seed(&spec).unwrap();
        let shim = spec.config_dir.join("bin/gsd-meta-manager");
        let text = fs::read_to_string(&shim).unwrap();
        assert_eq!(text, NEXT_SHIM);
        assert!(text.contains("case \"$1\" in"), "{text}");
        assert!(
            text.contains("only 'next' is available inside the driver sandbox"),
            "{text}"
        );
        let mode = fs::metadata(&shim).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn both_shims_are_byte_identical_after_a_second_seed() {
        let root = TempDir::new().unwrap();
        let spec = spec(&root);
        seed(&spec).unwrap();
        let read = |name: &str| fs::read(spec.config_dir.join("bin").join(name)).unwrap();
        let (first_driverctl, first_next) = (read("driverctl"), read("gsd-meta-manager"));
        seed(&spec).unwrap();
        assert_eq!(first_driverctl, read("driverctl"));
        assert_eq!(first_next, read("gsd-meta-manager"));
    }
}
