//! Claude Code enrichment adapter. Its session format is undocumented (measured on 2.1.283), so
//! every failure is just no data for that row.
//! Reads only `*.meta.json` contents (capped) and file metadata, never a transcript's contents. The
//! lock-reason pid is not parsed: it is the session all agents share, alive whatever an agent does.
//! Only the user's own config roots are read, never a project's `.claude/`: a cloned repo can ship
//! any files.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{AdapterReport, AgentAdapter, ChildAgent, CoreSnapshot, Enrichment};
use crate::agents::worktrees::{valid_agent_id, CoreWorktree};
use crate::agents::{LIVE_SECS, MAX_AGENT_AGE_SECS};
use crate::text::Untrusted;

/// Measured metas are a few hundred bytes; a larger one is no data, not a large allocation.
pub const META_READ_CAP: u64 = 64 * 1024;

/// Claude Code's cap on an encoded directory name, in UTF-16 units; longer ones are cut and
/// suffixed with a hash.
const ENCODED_NAME_LIMIT: usize = 200;

const META_SUFFIX: &str = ".meta.json";

/// Enriches agent worktrees from Claude Code's session metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCodeAdapter {
    /// `CLAUDE_CONFIG_DIR` first, then `<home>/.claude`; empty means every scan reports nothing.
    config_roots: Vec<PathBuf>,
}

impl ClaudeCodeAdapter {
    /// Single root; tests pass a tempdir so none reads the real home.
    pub fn new(config_root: PathBuf) -> Self {
        Self {
            config_roots: vec![config_root],
        }
    }

    /// Both roots from an injected environment; reads no file.
    pub fn with_env(claude_config_dir: Option<OsString>, home: Option<PathBuf>) -> Self {
        Self {
            config_roots: resolve_config_roots(claude_config_dir, home),
        }
    }

    /// Both roots from the process environment; the module's only read of it.
    pub fn from_env() -> Self {
        Self::with_env(std::env::var_os("CLAUDE_CONFIG_DIR"), dirs::home_dir())
    }
}

/// `env_value` (`CLAUDE_CONFIG_DIR`) wins when non-empty and absolute, as Claude Code refuses a
/// relative one; else `<home>/.claude`.
pub fn resolve_config_root(env_value: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(value) = env_value {
        let path = PathBuf::from(value);
        if !path.as_os_str().is_empty() && path.is_absolute() {
            return Some(path);
        }
    }
    home.map(|home| home.join(".claude"))
}

/// Both the env root and `<home>/.claude`: a profile has its own `projects/` and a process sees
/// only one. Nothing is canonicalized here; [`project_dirs_across`] dedupes.
pub fn resolve_config_roots(env_value: Option<OsString>, home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = resolve_config_root(env_value, home.clone())
        .into_iter()
        .collect();
    if let Some(home_root) = resolve_config_root(None, home) {
        if !roots.contains(&home_root) {
            roots.push(home_root);
        }
    }
    roots
}

/// Claude Code's directory name for a project path (from the 2.1.283 binary): each UTF-16 unit that
/// is not ASCII alphanumeric becomes `-`; over 200 units it is cut, then `-` and a base-36 hash of
/// the original path. Lossy; never decoded.
pub fn encode_project_dir(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    if out.len() <= ENCODED_NAME_LIMIT {
        return out;
    }
    let mut h: i32 = 0;
    for unit in path.encode_utf16() {
        h = (h << 5).wrapping_sub(h).wrapping_add(i32::from(unit));
    }
    // `Math.abs` in i64, so `i32::MIN` maps to 2147483648 rather than overflowing.
    let hash = i64::from(h).unsigned_abs();
    format!("{}-{}", &out[..ENCODED_NAME_LIMIT], to_base36(hash))
}

/// `n` in lowercase base 36, as JavaScript's `Number.prototype.toString(36)`.
fn to_base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_string();
    }
    let mut reversed = Vec::new();
    while n > 0 {
        reversed.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    reversed.iter().rev().map(|&b| char::from(b)).collect()
}

/// Read field by field from a `Value`, so a field of unexpected type loses only itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Meta {
    agent_type: Option<String>,
    description: Option<String>,
    worktree_path: Option<PathBuf>,
    inherited_worktree_path: Option<PathBuf>,
    parent_agent_id: Option<String>,
    worktree_cleanly_removed: Option<bool>,
    stopped_by_user: Option<bool>,
}

impl Meta {
    /// `None` unless the top level is an object.
    fn from_value(value: &serde_json::Value) -> Option<Self> {
        let object = value.as_object()?;
        let text = |key: &str| object.get(key)?.as_str().map(str::to_string);
        let path = |key: &str| {
            object
                .get(key)?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        };
        let flag = |key: &str| object.get(key)?.as_bool();
        Some(Self {
            agent_type: text("agentType"),
            description: text("description"),
            worktree_path: path("worktreePath"),
            inherited_worktree_path: path("inheritedWorktreePath"),
            parent_agent_id: text("parentAgentId"),
            worktree_cleanly_removed: flag("worktreeCleanlyRemoved"),
            stopped_by_user: flag("stoppedByUser"),
        })
    }

    /// Whether Claude Code recorded the agent as over.
    fn ended(&self) -> bool {
        self.worktree_cleanly_removed == Some(true) || self.stopped_by_user == Some(true)
    }
}

/// The only content read here. Refuses any name but `*.meta.json` (so no transcript), symlinks and
/// non-regular files (a FIFO would block) and more than [`META_READ_CAP`] bytes.
fn read_meta_capped(path: &Path) -> Option<Meta> {
    let name = path.file_name()?.to_str()?;
    if !name.ends_with(META_SUFFIX) {
        return None;
    }
    if !std::fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(META_READ_CAP + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > META_READ_CAP {
        return None;
    }
    let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    Meta::from_value(&value)
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Equal as given or once canonicalized (`/home` vs `/var/home`).
fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn entry_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// This project's directories under `<root>/projects/`, by exact encoded name only: a 200-unit
/// prefix fallback would adopt a sibling project's agents.
fn project_dirs(root: &Path, snap: &CoreSnapshot<'_>) -> Vec<PathBuf> {
    let projects = root.join("projects");
    let mut encodings: Vec<String> = Vec::new();
    let mut push = |path: &Path| {
        let encoded = encode_project_dir(&path.to_string_lossy());
        if !encodings.contains(&encoded) {
            encodings.push(encoded);
        }
    };
    push(snap.project_root);
    if let Ok(canonical) = std::fs::canonicalize(snap.project_root) {
        push(&canonical);
    }
    if let Some(main) = snap.main_worktree {
        push(main);
    }
    for worktree in snap.worktrees {
        push(&worktree.path);
        if let Ok(canonical) = std::fs::canonicalize(&worktree.path) {
            push(&canonical);
        }
    }

    let mut dirs: Vec<PathBuf> = Vec::new();
    for encoded in encodings {
        let exact = projects.join(&encoded);
        if exact.is_dir() && !dirs.contains(&exact) {
            dirs.push(exact);
        }
    }
    dirs
}

/// The one dedupe point across roots. A symlinked config root or `projects/` is followed, as it is
/// the user's own configuration.
fn project_dirs_across(roots: &[PathBuf], snap: &CoreSnapshot<'_>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for root in roots {
        for dir in project_dirs(root, snap) {
            if !dirs.iter().any(|kept| same_path(kept, &dir)) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// Sorted; symlinked entries are skipped.
fn real_subdirs(parents: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = parents
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

/// Per session `subagents/`, then each `subagents/workflows/<run>/`; symlinks are skipped.
fn agent_dirs(sessions: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for session in sessions {
        let subagents = session.join("subagents");
        let workflows = subagents.join("workflows");
        dirs.push(subagents);
        if std::fs::symlink_metadata(&workflows).is_ok_and(|m| m.is_dir()) {
            dirs.extend(real_subdirs(&[workflows]));
        }
    }
    dirs
}

fn worktree_enrichment(
    meta: &Meta,
    last_activity: Option<SystemTime>,
    worktree: &CoreWorktree,
) -> Enrichment {
    Enrichment {
        agent_type: meta
            .agent_type
            .clone()
            .map(Untrusted::from_untrusted_source),
        description: meta
            .description
            .clone()
            .map(Untrusted::from_untrusted_source),
        last_activity,
        ended: meta.ended(),
        // Claude Code releases the lock when the agent finishes; the reason text is never read.
        lock_released: Some(worktree.locked.is_none()),
        children: Vec::new(),
    }
}

/// `worktreePath` names this worktree, or is absent (a meta rewritten after
/// `worktreeCleanlyRemoved` drops it).
fn meta_joins(meta: &Meta, worktree: &CoreWorktree) -> bool {
    meta.worktree_path
        .as_deref()
        .is_none_or(|path| same_path(path, &worktree.path))
}

/// Each worktree's own agent by id, however old its session; the id is re-validated as it becomes a
/// file name. The newest transcript wins. Returns the accepted ids.
fn enrich_by_id(
    snap: &CoreSnapshot<'_>,
    agent_dirs: &[PathBuf],
    per_worktree: &mut [Option<Enrichment>],
) -> HashSet<String> {
    let mut matched = HashSet::new();
    for (index, worktree) in snap.worktrees.iter().enumerate() {
        let Some(id) = worktree.agent_id.as_deref().filter(|id| valid_agent_id(id)) else {
            continue;
        };
        let mut best: Option<(Option<SystemTime>, PathBuf)> = None;
        for dir in agent_dirs {
            let meta_path = dir.join(format!("agent-{id}{META_SUFFIX}"));
            if !meta_path.is_file() {
                continue;
            }
            let transcript = mtime(&dir.join(format!("agent-{id}.jsonl")));
            if best.as_ref().is_none_or(|(newest, _)| transcript > *newest) {
                best = Some((transcript, meta_path));
            }
        }
        let Some((last_activity, meta_path)) = best else {
            continue;
        };
        let Some(meta) = read_meta_capped(&meta_path) else {
            continue;
        };
        if !meta_joins(&meta, worktree) {
            continue;
        }
        per_worktree[index] = Some(worktree_enrichment(&meta, last_activity, worktree));
        matched.insert(id.to_string());
    }
    matched
}

/// Seconds from `then` to `now`; a `then` in the future is age 0.
fn age_secs(then: SystemTime, now: SystemTime) -> u64 {
    now.duration_since(then).map(|d| d.as_secs()).unwrap_or(0)
}

/// Raw match across every worktree first, then canonical.
fn worktree_at(snap: &CoreSnapshot<'_>, path: &Path) -> Option<usize> {
    snap.worktrees
        .iter()
        .position(|wt| wt.path == path)
        .or_else(|| {
            snap.worktrees
                .iter()
                .position(|wt| same_path(path, &wt.path))
        })
}

fn child_agent(meta: &Meta, last_activity: SystemTime) -> ChildAgent {
    ChildAgent {
        agent_type: meta
            .agent_type
            .clone()
            .map(Untrusted::from_untrusted_source),
        description: meta
            .description
            .clone()
            .map(Untrusted::from_untrusted_source),
        last_activity: Some(last_activity),
        ended: meta.ended(),
        ..ChildAgent::default()
    }
}

/// `primary[i]`: worktree `i` carries its own agent's facts, not only children.
struct Placement<'s, 'a> {
    snap: &'s CoreSnapshot<'a>,
    per_worktree: Vec<Option<Enrichment>>,
    primary: Vec<bool>,
}

impl Placement<'_, '_> {
    fn attach_child(&mut self, index: usize, child: ChildAgent) {
        self.per_worktree[index]
            .get_or_insert_with(Enrichment::default)
            .children
            .push(child);
    }

    /// Keeps the children already attached.
    fn set_primary(&mut self, index: usize, meta: &Meta, last_activity: SystemTime) {
        let children = self.per_worktree[index]
            .take()
            .map(|facts| facts.children)
            .unwrap_or_default();
        let mut facts = worktree_enrichment(meta, Some(last_activity), &self.snap.worktrees[index]);
        facts.children = children;
        self.per_worktree[index] = Some(facts);
        self.primary[index] = true;
    }

    /// A `worktreePath` naming a free worktree makes it that worktree's agent, a taken one a child;
    /// else `inheritedWorktreePath` or `parentAgentId` make it a child. `Some` when it joins none.
    fn place(&mut self, meta: &Meta, last_activity: SystemTime) -> Option<ChildAgent> {
        if let Some(index) = meta
            .worktree_path
            .as_deref()
            .and_then(|path| worktree_at(self.snap, path))
        {
            if self.primary[index] {
                self.attach_child(index, child_agent(meta, last_activity));
            } else {
                self.set_primary(index, meta, last_activity);
            }
            return None;
        }
        let parent = meta
            .inherited_worktree_path
            .as_deref()
            .and_then(|path| worktree_at(self.snap, path))
            .or_else(|| {
                let parent_id = meta.parent_agent_id.as_deref()?;
                self.snap
                    .worktrees
                    .iter()
                    .position(|wt| wt.agent_id.as_deref() == Some(parent_id))
            });
        let child = child_agent(meta, last_activity);
        match parent {
            Some(index) => {
                self.attach_child(index, child);
                None
            }
            None => Some(child),
        }
    }
}

/// Live subagents the id pass missed; only a transcript at most [`LIVE_SECS`] old gets its meta
/// read. No `subagents/` mtime prefilter: it moves on spawn, not activity. Directories with no
/// spawn for [`MAX_AGENT_AGE_SECS`] are skipped, hiding an agent that runs longer.
fn place_live_subagents(
    placement: &mut Placement<'_, '_>,
    agent_dirs: &[PathBuf],
    matched: &HashSet<String>,
) -> Vec<ChildAgent> {
    let mut placed: HashSet<String> = HashSet::new();
    let mut unjoined = Vec::new();
    for dir in agent_dirs {
        let spawned = mtime(dir);
        if spawned.is_none_or(|at| age_secs(at, placement.snap.now) > MAX_AGENT_AGE_SECS) {
            continue;
        }
        let mut ids: Vec<String> = entry_names(dir)
            .into_iter()
            .filter_map(|name| {
                let id = name.strip_prefix("agent-")?.strip_suffix(".jsonl")?;
                (valid_agent_id(id) && !matched.contains(id)).then(|| id.to_string())
            })
            .collect();
        ids.sort();
        for id in ids {
            if placed.contains(&id) {
                continue;
            }
            let Some(last_activity) = mtime(&dir.join(format!("agent-{id}.jsonl"))) else {
                continue;
            };
            if age_secs(last_activity, placement.snap.now) > LIVE_SECS {
                continue;
            }
            let Some(meta) = read_meta_capped(&dir.join(format!("agent-{id}{META_SUFFIX}"))) else {
                continue;
            };
            placed.insert(id);
            if let Some(child) = placement.place(&meta, last_activity) {
                unjoined.push(child);
            }
        }
    }
    unjoined
}

impl AgentAdapter for ClaudeCodeAdapter {
    fn name(&self) -> &'static str {
        "claude-code"
    }

    fn enrich(&self, snap: &CoreSnapshot<'_>) -> AdapterReport {
        let dirs = project_dirs_across(&self.config_roots, snap);
        if dirs.is_empty() {
            return AdapterReport::default();
        }
        let agent_dirs = agent_dirs(&real_subdirs(&dirs));
        let mut per_worktree: Vec<Option<Enrichment>> = vec![None; snap.worktrees.len()];
        let matched = enrich_by_id(snap, &agent_dirs, &mut per_worktree);
        let mut placement = Placement {
            snap,
            primary: per_worktree.iter().map(Option::is_some).collect(),
            per_worktree,
        };
        let worktreeless = place_live_subagents(&mut placement, &agent_dirs, &matched);
        AdapterReport {
            per_worktree: placement
                .per_worktree
                .into_iter()
                .enumerate()
                .filter_map(|(index, facts)| facts.map(|facts| (index, facts)))
                .collect(),
            worktreeless,
        }
    }
}

// Tempdir fixtures only: no git or process (this directory is not on the spawn allowlist), never
// the real environment.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::adapters::ChildAgent;
    use serde_json::json;
    use std::time::Duration;
    use tempfile::TempDir;

    const SESSION: &str = "0b6f7a3e-1111-4222-8333-944455556666";

    /// A project dir, a fake config root and one empty session under it.
    struct Env {
        _tmp: TempDir,
        base: PathBuf,
        project: PathBuf,
        root: PathBuf,
        subagents: PathBuf,
    }

    fn env() -> Env {
        let tmp = TempDir::new().expect("tempdir");
        let base = std::fs::canonicalize(tmp.path()).expect("canonical tempdir");
        let project = base.join("work");
        std::fs::create_dir_all(&project).expect("project dir");
        let root = base.join("claude");
        let subagents = root
            .join("projects")
            .join(encode_project_dir(project.to_str().expect("utf-8")))
            .join(SESSION)
            .join("subagents");
        std::fs::create_dir_all(&subagents).expect("subagents dir");
        Env {
            _tmp: tmp,
            base,
            project,
            root,
            subagents,
        }
    }

    impl Env {
        /// A worktree directory `<base>/wts/<name>` with the given agent id.
        fn worktree(&self, name: &str, agent_id: Option<&str>) -> CoreWorktree {
            let path = self.base.join("wts").join(name);
            std::fs::create_dir_all(&path).expect("worktree dir");
            CoreWorktree {
                path,
                agent_id: agent_id.map(str::to_string),
                ..Default::default()
            }
        }

        fn write_meta_bytes(&self, id: &str, bytes: &[u8]) {
            write_meta_bytes_in(&self.subagents, id, bytes);
        }

        fn write_meta(&self, id: &str, meta: serde_json::Value) {
            self.write_meta_bytes(id, &serde_json::to_vec(&meta).expect("json"));
        }

        /// `agent-<id>.jsonl`, modified `age_secs` before `now`.
        fn transcript(&self, id: &str, now: SystemTime, age_secs: u64) {
            transcript_in(&self.subagents, id, now, age_secs);
        }

        fn enrich(&self, worktrees: &[CoreWorktree], now: SystemTime) -> AdapterReport {
            self.enrich_with(&ClaudeCodeAdapter::new(self.root.clone()), worktrees, now)
        }

        /// The snapshot of this project, as `adapter` sees it.
        fn snapshot<'a>(
            &'a self,
            worktrees: &'a [CoreWorktree],
            now: SystemTime,
        ) -> CoreSnapshot<'a> {
            CoreSnapshot {
                project_root: &self.project,
                main_worktree: None,
                worktrees,
                now,
            }
        }

        fn enrich_with(
            &self,
            adapter: &ClaudeCodeAdapter,
            worktrees: &[CoreWorktree],
            now: SystemTime,
        ) -> AdapterReport {
            adapter.enrich(&self.snapshot(worktrees, now))
        }

        /// This project's session directory under any config `root`:
        /// `<root>/projects/<encoded project>/<SESSION>`, created.
        fn session_in(&self, root: &Path) -> PathBuf {
            let session = root
                .join("projects")
                .join(encode_project_dir(self.project.to_str().expect("utf-8")))
                .join(SESSION);
            std::fs::create_dir_all(session.join("subagents")).expect("session dir");
            session
        }
    }

    fn write_meta_bytes_in(subagents: &Path, id: &str, bytes: &[u8]) {
        std::fs::write(subagents.join(format!("agent-{id}.meta.json")), bytes).expect("meta write");
    }

    fn write_meta_in(subagents: &Path, id: &str, meta: serde_json::Value) {
        write_meta_bytes_in(subagents, id, &serde_json::to_vec(&meta).expect("json"));
    }

    /// `agent-<id>.jsonl` in `subagents`, modified `age_secs` before `now`.
    fn transcript_in(subagents: &Path, id: &str, now: SystemTime, age_secs: u64) {
        let path = subagents.join(format!("agent-{id}.jsonl"));
        std::fs::write(&path, "{}\n").expect("transcript write");
        set_modified(&path, now - Duration::from_secs(age_secs));
    }

    fn set_modified(path: &Path, at: SystemTime) {
        std::fs::File::open(path)
            .and_then(|f| f.set_modified(at))
            .expect("mtime");
    }

    /// A live worktree-less agent of `agent_type` under `subagents`.
    fn live_loose_agent(subagents: &Path, id: &str, agent_type: &str, now: SystemTime) {
        write_meta_in(
            subagents,
            id,
            json!({"agentType": agent_type, "description": "d"}),
        );
        transcript_in(subagents, id, now, 5);
    }

    fn facts(report: &AdapterReport, index: usize) -> Option<&Enrichment> {
        report
            .per_worktree
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, facts)| facts)
    }

    /// The types of the agents that joined no worktree.
    fn loose_types(report: &AdapterReport) -> Vec<&str> {
        report
            .worktreeless
            .iter()
            .filter_map(|child| raw(&child.agent_type))
            .collect()
    }

    fn raw(value: &Option<Untrusted>) -> Option<&str> {
        value.as_ref().map(Untrusted::as_raw_for_logic_only)
    }

    // Expected strings were printed by Claude Code 2.1.283's own encoder under node, not by this
    // implementation.

    #[test]
    fn encoding_matches_claude_code_for_ascii_dots_and_spaces() {
        assert_eq!(
            encode_project_dir("/home/blk/.local/state"),
            "-home-blk--local-state"
        );
        assert_eq!(
            encode_project_dir("/srv/media/My.Show - S01E02 [1080p]"),
            "-srv-media-My-Show---S01E02--1080p-"
        );
    }

    #[test]
    fn encoding_emits_two_dashes_for_a_non_bmp_char() {
        assert_eq!(encode_project_dir("/tmp/a\u{1F600}b"), "-tmp-a--b");
        assert_eq!(
            encode_project_dir("/tmp/café"),
            "-tmp-caf-",
            "a BMP char is one UTF-16 unit, so one dash"
        );
    }

    #[test]
    fn encoding_over_200_units_appends_the_base36_hash() {
        let a = format!("/{}", "a".repeat(249));
        assert_eq!(
            encode_project_dir(&a),
            format!("-{}-wkpu26", "a".repeat(199)),
            "negative accumulator"
        );
        let b = format!("/{}", "b".repeat(249));
        assert_eq!(
            encode_project_dir(&b),
            format!("-{}-3d6hoz", "b".repeat(199)),
            "positive accumulator"
        );
        let exactly_200 = format!("/{}", "c".repeat(199));
        assert_eq!(
            encode_project_dir(&exactly_200),
            format!("-{}", "c".repeat(199)),
            "200 units is not over the limit"
        );
        assert_eq!(to_base36(i64::from(i32::MIN).unsigned_abs()), "zik0zk");
        assert_eq!(to_base36(0), "0");
        assert_eq!(to_base36(35), "z");
        assert_eq!(to_base36(36), "10");
    }

    #[test]
    fn a_relative_or_empty_config_dir_falls_back_to_home() {
        let home = PathBuf::from("/home/someone");
        let fallback = Some(home.join(".claude"));
        assert_eq!(
            resolve_config_root(Some("relative/dir".into()), Some(home.clone())),
            fallback
        );
        assert_eq!(
            resolve_config_root(Some("".into()), Some(home.clone())),
            fallback
        );
        assert_eq!(resolve_config_root(None, Some(home.clone())), fallback);
        assert_eq!(
            resolve_config_root(Some("/abs".into()), Some(home)),
            Some(PathBuf::from("/abs"))
        );
        assert_eq!(
            resolve_config_root(Some("/abs".into()), None),
            Some(PathBuf::from("/abs"))
        );
        assert_eq!(resolve_config_root(Some("relative".into()), None), None);
        assert_eq!(resolve_config_root(None, None), None);
    }

    #[test]
    fn resolve_config_roots_lists_the_env_root_then_the_home_root() {
        let home = || Some(PathBuf::from("/home/someone"));
        let both = vec![
            PathBuf::from("/profiles/a"),
            PathBuf::from("/home/someone/.claude"),
        ];
        assert_eq!(
            resolve_config_roots(Some("/profiles/a".into()), home()),
            both,
            "the CLAUDE_CONFIG_DIR root first, then the home root"
        );
        let home_only = vec![PathBuf::from("/home/someone/.claude")];
        assert_eq!(
            resolve_config_roots(Some("/home/someone/.claude".into()), home()),
            home_only,
            "raw-equal roots are one root"
        );
        assert_eq!(
            resolve_config_roots(Some("/home/someone/.claude/".into()), home()),
            home_only,
            "a trailing separator is the same root"
        );
        assert_eq!(resolve_config_roots(None, home()), home_only);
        assert_eq!(
            resolve_config_roots(Some("/abs".into()), None),
            vec![PathBuf::from("/abs")]
        );
        assert!(resolve_config_roots(Some("relative".into()), None).is_empty());
        assert!(resolve_config_roots(None, None).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_config_dir_aliasing_the_home_root_scans_once() {
        let env = env();
        let now = SystemTime::now();
        let home = env.base.join("home");
        let home_root = home.join(".claude");
        let session = env.session_in(&home_root);
        live_loose_agent(
            &session.join("subagents"),
            "acontrol0000000",
            "control",
            now,
        );

        // Case A: CLAUDE_CONFIG_DIR is a symlink to the home root.
        let alias = env.base.join("alias");
        std::os::unix::fs::symlink(&home_root, &alias).expect("symlink");
        let adapter =
            ClaudeCodeAdapter::with_env(Some(alias.clone().into_os_string()), Some(home.clone()));
        assert_eq!(adapter.config_roots.len(), 2, "the raw spellings differ");
        let worktrees: [CoreWorktree; 0] = [];
        let dirs = project_dirs_across(&adapter.config_roots, &env.snapshot(&worktrees, now));
        assert_eq!(dirs.len(), 1, "one directory, scanned once: {dirs:?}");
        assert!(
            dirs[0].starts_with(&alias),
            "the first spelling, CLAUDE_CONFIG_DIR's, is kept: {dirs:?}"
        );
        let report = env.enrich_with(&adapter, &worktrees, now);
        assert_eq!(report.worktreeless.len(), 1, "{:?}", report.worktreeless);

        // Case B: a real profile directory whose `projects` is a symlink to the
        // home root's `projects`.
        let profile = env.base.join("profile");
        std::fs::create_dir_all(&profile).expect("profile dir");
        std::os::unix::fs::symlink(home_root.join("projects"), profile.join("projects"))
            .expect("symlink");
        let adapter = ClaudeCodeAdapter::with_env(Some(profile.into_os_string()), Some(home));
        assert_eq!(adapter.config_roots.len(), 2);
        let dirs = project_dirs_across(&adapter.config_roots, &env.snapshot(&worktrees, now));
        assert_eq!(dirs.len(), 1, "an aliased `projects/` is one: {dirs:?}");
        let report = env.enrich_with(&adapter, &worktrees, now);
        assert_eq!(report.worktreeless.len(), 1, "{:?}", report.worktreeless);
    }

    #[test]
    fn a_blank_or_relative_config_dir_scans_only_the_home_root() {
        let env = env();
        let now = SystemTime::now();
        let home = env.base.join("home");
        let home_root = home.join(".claude");
        let session = env.session_in(&home_root);
        live_loose_agent(
            &session.join("subagents"),
            "acontrol0000000",
            "control",
            now,
        );
        let worktrees: [CoreWorktree; 0] = [];

        for value in ["", "   ", "rel/dir"] {
            let adapter = ClaudeCodeAdapter::with_env(Some(value.into()), Some(home.clone()));
            assert_eq!(adapter.config_roots, vec![home_root.clone()], "{value:?}");
            let report = env.enrich_with(&adapter, &worktrees, now);
            assert_eq!(report.worktreeless.len(), 1, "{value:?}");
        }

        let adapter =
            ClaudeCodeAdapter::with_env(Some(env.root.clone().into_os_string()), Some(home));
        assert_eq!(
            adapter.config_roots,
            vec![env.root.clone(), home_root],
            "control: an absolute profile value adds a second root"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_home_root_keeps_every_safety_property() {
        let env = env();
        let now = SystemTime::now();
        let home = env.base.join("home");
        let home_root = home.join(".claude");
        let session = env.session_in(&home_root);
        let sub = session.join("subagents");

        // Control: a plain live agent in the home root IS reported.
        live_loose_agent(&sub, "acontrol0000000", "control", now);

        // A symlinked meta pointing at a valid meta outside every root.
        let outside = env.base.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        let valid = json!({"agentType": "leak", "description": "d"});
        write_meta_in(&outside, "target", valid.clone());
        std::os::unix::fs::symlink(
            outside.join("agent-target.meta.json"),
            sub.join("agent-alinkedmeta000.meta.json"),
        )
        .expect("symlink");
        transcript_in(&sub, "alinkedmeta000", now, 5);

        // A symlinked session entry pointing at an outside directory that
        // holds a valid meta and a fresh transcript.
        let outside_sub = outside.join("session").join("subagents");
        std::fs::create_dir_all(&outside_sub).expect("outside session");
        live_loose_agent(&outside_sub, "alinkedsession0", "leak", now);
        std::os::unix::fs::symlink(
            outside.join("session"),
            session
                .parent()
                .expect("project dir")
                .join("9a9a9a9a-2222-4333-8444-955566667777"),
        )
        .expect("symlink");

        // An oversize meta with a fresh transcript.
        let mut padded = serde_json::to_vec(&valid).expect("json");
        padded.resize(usize::try_from(META_READ_CAP).expect("fits") + 1, b' ');
        write_meta_bytes_in(&sub, "aoversize00000", &padded);
        transcript_in(&sub, "aoversize00000", now, 5);

        // A transcript that looks like a valid meta: transcripts are statted, never opened.
        let worktrees = [env.worktree("onlytranscript", Some("atranscript0000"))];
        let transcript = sub.join("agent-atranscript0000.jsonl");
        std::fs::write(&transcript, serde_json::to_vec(&valid).expect("json")).expect("write");
        set_modified(&transcript, now - Duration::from_secs(5));

        let adapter =
            ClaudeCodeAdapter::with_env(Some(env.root.clone().into_os_string()), Some(home));
        assert_eq!(adapter.config_roots.len(), 2, "the home root is the second");
        let report = env.enrich_with(&adapter, &worktrees, now);
        let types: Vec<Option<&str>> = report
            .worktreeless
            .iter()
            .map(|child| raw(&child.agent_type))
            .collect();
        assert_eq!(types, vec![Some("control")], "{:?}", report.worktreeless);
        assert!(report.per_worktree.is_empty(), "{:?}", report.per_worktree);
    }

    #[test]
    fn garbage_truncated_and_mistyped_metas_degrade_field_by_field() {
        let env = env();
        let now = SystemTime::now();
        let ids = [
            "garbage",
            "truncated",
            "mistyped",
            "nodescription",
            "unknownkeys",
        ];
        let worktrees: Vec<CoreWorktree> =
            ids.iter().map(|id| env.worktree(id, Some(id))).collect();
        env.write_meta_bytes("garbage", b"\x00\xffnot json at all");
        env.write_meta_bytes("truncated", br#"{"agentType":"gsd-executor","descr"#);
        env.write_meta("mistyped", json!({"agentType": 42, "description": "d"}));
        env.write_meta("nodescription", json!({"agentType": "gsd-executor"}));
        env.write_meta(
            "unknownkeys",
            json!({"agentType": "t", "description": "d", "brandNew": {"x": [1, 2]}, "spawnDepth": "two"}),
        );
        for id in ids {
            env.transcript(id, now, 5);
        }

        let report = env.enrich(&worktrees, now);
        assert!(facts(&report, 0).is_none(), "garbage is no data");
        assert!(facts(&report, 1).is_none(), "a torn rewrite is no data");

        let mistyped = facts(&report, 2).expect("a mistyped field costs only itself");
        assert_eq!(raw(&mistyped.agent_type), None);
        assert_eq!(raw(&mistyped.description), Some("d"));
        assert!(mistyped.last_activity.is_some());

        let no_description = facts(&report, 3).expect("description is optional");
        assert_eq!(raw(&no_description.agent_type), Some("gsd-executor"));
        assert_eq!(raw(&no_description.description), None);

        let unknown = facts(&report, 4).expect("unknown keys are ignored");
        assert_eq!(raw(&unknown.agent_type), Some("t"));
        assert_eq!(raw(&unknown.description), Some("d"));
        assert_eq!(report.per_worktree.len(), 3, "{:?}", report.per_worktree);
    }

    #[test]
    fn a_meta_larger_than_the_cap_is_no_data() {
        let env = env();
        let now = SystemTime::now();
        let body = br#"{"agentType":"gsd-executor"}"#;
        let padded = |len: u64| {
            let mut bytes = body.to_vec();
            bytes.resize(usize::try_from(len).expect("fits"), b' ');
            bytes
        };

        env.write_meta_bytes("fits", &padded(META_READ_CAP));
        let at_cap = env.subagents.join("agent-fits.meta.json");
        assert!(
            read_meta_capped(&at_cap).is_some(),
            "exactly the cap is read"
        );

        env.write_meta_bytes("toolarge", &padded(META_READ_CAP + 1));
        let over = env.subagents.join("agent-toolarge.meta.json");
        assert_eq!(read_meta_capped(&over), None, "one byte over is no data");

        env.transcript("toolarge", now, 5);
        let worktrees = [env.worktree("toolarge", Some("toolarge"))];
        assert!(env.enrich(&worktrees, now).per_worktree.is_empty());
    }

    #[test]
    fn the_meta_reader_refuses_a_transcript_path() {
        let env = env();
        let valid = br#"{"agentType":"gsd-executor","description":"secret conversation"}"#;
        let transcript = env.subagents.join("agent-x.jsonl");
        std::fs::write(&transcript, valid).expect("write");
        assert_eq!(
            read_meta_capped(&transcript),
            None,
            "a .jsonl is never opened, whatever it holds"
        );

        env.write_meta_bytes("x", valid);
        assert!(
            read_meta_capped(&env.subagents.join("agent-x.meta.json")).is_some(),
            "control: the same bytes under the meta name are read"
        );

        #[cfg(unix)]
        {
            let link = env.subagents.join("agent-y.meta.json");
            std::os::unix::fs::symlink(&transcript, &link).expect("symlink");
            assert_eq!(
                read_meta_capped(&link),
                None,
                "a .meta.json symlink to a transcript is refused"
            );
        }
    }

    #[test]
    fn an_unsafe_agent_id_never_reaches_the_filesystem() {
        let env = env();
        let now = SystemTime::now();
        // Files exist exactly where an unchecked id would lead, so any lookup
        // through them would find an acceptable meta (no `worktreePath`).
        let meta = br#"{"agentType":"gsd-executor"}"#;
        let nested = env.subagents.join("agent-a");
        std::fs::create_dir_all(&nested).expect("dir");
        std::fs::write(nested.join("b.meta.json"), meta).expect("write");
        std::fs::write(nested.join("b.jsonl"), "{}\n").expect("write");
        std::fs::write(env.subagents.join("agent-...meta.json"), meta).expect("write");
        std::fs::write(env.subagents.join("agent-...jsonl"), "{}\n").expect("write");

        let worktrees = [
            env.worktree("one", Some("a/b")),
            env.worktree("two", Some("..")),
        ];
        let report = env.enrich(&worktrees, now);
        assert!(report.per_worktree.is_empty(), "{:?}", report.per_worktree);
        assert!(report.worktreeless.is_empty(), "{:?}", report.worktreeless);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_worktree_path_still_joins() {
        let env = env();
        let now = SystemTime::now();
        let worktree = env.worktree("real", Some("abc"));
        let alias = env.base.join("alias");
        std::os::unix::fs::symlink(env.base.join("wts"), &alias).expect("symlink");
        env.write_meta(
            "abc",
            json!({"agentType": "gsd-executor", "worktreePath": alias.join("real")}),
        );
        env.transcript("abc", now, 5);

        let report = env.enrich(&[worktree], now);
        let joined = facts(&report, 0).expect("the canonical compare joins");
        assert_eq!(raw(&joined.agent_type), Some("gsd-executor"));
    }

    #[test]
    fn a_meta_naming_another_worktree_is_rejected() {
        let env = env();
        let now = SystemTime::now();
        let worktree = env.worktree("mine", Some("abc"));
        let other = env.worktree("other", None);
        env.write_meta(
            "abc",
            json!({"agentType": "gsd-executor", "worktreePath": other.path}),
        );
        env.transcript("abc", now, 5);

        let report = env.enrich(std::slice::from_ref(&worktree), now);
        assert!(facts(&report, 0).is_none(), "{:?}", report.per_worktree);
    }

    #[test]
    fn a_session_started_in_a_linked_worktree_is_scanned() {
        let env = env();
        let now = SystemTime::now();
        let worktree = env.worktree("feature", None);
        let session_of = |path: &Path| {
            let subagents = env
                .root
                .join("projects")
                .join(encode_project_dir(path.to_str().expect("utf-8")))
                .join(SESSION)
                .join("subagents");
            std::fs::create_dir_all(&subagents).expect("subagents dir");
            subagents
        };
        live_loose_agent(&session_of(&worktree.path), "aaa1", "Explore", now);
        live_loose_agent(
            &session_of(&env.base.join("wts").join("feature-two")),
            "bbb1",
            "general-purpose",
            now,
        );

        let report = env.enrich(&[worktree], now);
        assert_eq!(loose_types(&report), ["Explore"]);
    }

    #[test]
    fn an_agent_of_a_workflow_is_found() {
        let env = env();
        let now = SystemTime::now();
        let worktree = env.worktree("exec", Some("abc"));
        let run = env.subagents.join("workflows").join("wf_1");
        std::fs::create_dir_all(&run).expect("workflow dir");
        live_loose_agent(&run, "aaa1", "Explore", now);
        write_meta_in(
            &run,
            "abc",
            json!({
                "agentType": "gsd-executor",
                "description": "plan 01",
                "worktreePath": worktree.path,
            }),
        );
        transcript_in(&run, "abc", now, 7);

        let report = env.enrich(&[worktree], now);
        assert_eq!(loose_types(&report), ["Explore"]);
        let row = facts(&report, 0).expect("the worktree is enriched");
        assert_eq!(raw(&row.agent_type), Some("gsd-executor"));
        assert_eq!(raw(&row.description), Some("plan 01"));
        assert_eq!(row.last_activity, Some(now - Duration::from_secs(7)));
    }

    #[test]
    fn the_spawn_age_limit_applies_to_each_agent_directory_by_itself() {
        let now = SystemTime::now();
        let two_days = now - Duration::from_secs(2 * MAX_AGENT_AGE_SECS);
        for (nested_is_old, want) in [(false, &["Explore"][..]), (true, &[][..])] {
            let env = env();
            let run = env.subagents.join("workflows").join("wf_1");
            std::fs::create_dir_all(&run).expect("workflow dir");
            live_loose_agent(&run, "aaa1", "Explore", now);
            set_modified(&env.subagents, two_days);
            if nested_is_old {
                set_modified(&run, two_days);
            }
            assert_eq!(loose_types(&env.enrich(&[], now)), want);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_workflow_directory_is_not_followed() {
        let env = env();
        let now = SystemTime::now();
        let outside = env.base.join("outside");
        std::fs::create_dir_all(outside.join("wf_1")).expect("outside dir");
        live_loose_agent(&outside.join("wf_1"), "aaa1", "Explore", now);
        let workflows = env.subagents.join("workflows");
        std::fs::create_dir_all(&workflows).expect("workflows dir");
        std::os::unix::fs::symlink(outside.join("wf_1"), workflows.join("wf_1")).expect("symlink");
        assert!(loose_types(&env.enrich(&[], now)).is_empty());

        std::fs::remove_dir_all(&workflows).expect("remove workflows");
        std::os::unix::fs::symlink(&outside, &workflows).expect("symlink");
        assert!(loose_types(&env.enrich(&[], now)).is_empty());
    }

    #[test]
    fn a_stale_or_unreadable_copy_of_an_id_does_not_hide_the_live_one() {
        let now = SystemTime::now();
        for stale in [true, false] {
            let env = env();
            // `SESSION` starts with `0`, so this one sorts after it.
            let next = env
                .subagents
                .parent()
                .and_then(Path::parent)
                .expect("project directory")
                .join("1b6f7a3e-1111-4222-8333-944455556666")
                .join("subagents");
            std::fs::create_dir_all(&next).expect("second session");
            if stale {
                env.write_meta("aaa1", json!({"agentType": "old"}));
                env.transcript("aaa1", now, LIVE_SECS + 60);
            } else {
                env.write_meta_bytes("aaa1", b"{");
                env.transcript("aaa1", now, 5);
            }
            live_loose_agent(&next, "aaa1", "Explore", now);
            assert_eq!(
                loose_types(&env.enrich(&[], now)),
                ["Explore"],
                "stale: {stale}"
            );
        }
    }

    #[test]
    fn a_nested_agent_attaches_to_its_worktree_as_a_child() {
        let env = env();
        let now = SystemTime::now();
        let worktree = env.worktree("exec", Some("parent1"));
        env.write_meta(
            "parent1",
            json!({"agentType": "gsd-executor", "worktreePath": worktree.path}),
        );
        env.transcript("parent1", now, 5);
        env.write_meta(
            "child1",
            json!({
                "agentType": "gsd-code-fixer",
                "description": "fix finding 3",
                "inheritedWorktreePath": worktree.path,
                "spawnDepth": 3,
            }),
        );
        env.transcript("child1", now, 3);

        let report = env.enrich(&[worktree], now);
        let row = facts(&report, 0).expect("the worktree is enriched");
        assert_eq!(raw(&row.agent_type), Some("gsd-executor"));
        assert_eq!(row.children.len(), 1, "{:?}", row.children);
        let child: &ChildAgent = &row.children[0];
        assert_eq!(raw(&child.agent_type), Some("gsd-code-fixer"));
        assert_eq!(raw(&child.description), Some("fix finding 3"));
        assert_eq!(child.last_activity, Some(now - Duration::from_secs(3)));
        assert!(
            report.worktreeless.is_empty(),
            "a child is not worktree-less"
        );
    }

    #[test]
    fn a_parent_agent_id_attaches_a_child_without_an_inherited_path() {
        let env = env();
        let now = SystemTime::now();
        let with_meta = env.worktree("exec", Some("parent1"));
        let without_meta = env.worktree("bare", Some("parent2"));
        env.write_meta("parent1", json!({"agentType": "gsd-executor"}));
        env.transcript("parent1", now, 5);
        env.write_meta(
            "child1",
            json!({"agentType": "Explore", "parentAgentId": "parent1"}),
        );
        env.transcript("child1", now, 3);
        env.write_meta(
            "child2",
            json!({"agentType": "general-purpose", "parentAgentId": "parent2"}),
        );
        env.transcript("child2", now, 3);

        let report = env.enrich(&[with_meta, without_meta], now);
        let first = facts(&report, 0).expect("first worktree enriched");
        assert_eq!(first.children.len(), 1);
        assert_eq!(raw(&first.children[0].agent_type), Some("Explore"));

        let second = facts(&report, 1).expect("an enrichment carrying only the child");
        assert_eq!(raw(&second.agent_type), None);
        assert_eq!(second.last_activity, None);
        assert_eq!(second.children.len(), 1);
        assert_eq!(raw(&second.children[0].agent_type), Some("general-purpose"));
        assert!(report.worktreeless.is_empty());
    }
}
