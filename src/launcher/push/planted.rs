//! Planted-file detection for the push step (Phase 28.1; LNCH-11, D-21, D-22,
//! D-23, RESEARCH Pattern 7).
//!
//! The push step runs `git` on the host against a checkout the driver wrote. A
//! driver that planted a `core.fsmonitor`, a hook, a filter or a worktree pointer
//! there would get it executed by that `git`. This module is how the launcher
//! finds such a plant **without running anything**: every fact comes from a file
//! read (a `symlink_metadata` call, the bytes of a regular file, a text parse of a
//! git config). It starts no process and imports nothing from `super::process`;
//! `tests/spawn_seam_guard.rs` keeps that true.
//!
//! Files are never reverted, deleted or rewritten here: the guard reports, the
//! push refuses, and the operator decides (the non-intrusive constraint).
//!
//! The budgeted walks visit directory entries in file-name order, so a snapshot of
//! one tree is the same on every file system, truncated or not (see
//! [`MAX_WALK_ENTRIES`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::text::render_for_terminal;

/// Files whose content is hashed (D-21). Paths are relative to the checkout.
pub const TRACKED_FILES: &[&str] = &[
    ".git/config",
    ".git/info/attributes",
    ".gitattributes",
    ".claude/settings.json",
    ".claude/settings.local.json",
    "CLAUDE.md",
    ".envrc",
    ".vscode/tasks.json",
    ".mcp.json",
];

/// The root `.git`'s worktree config, read by git only with `extensions.worktreeConfig`.
const ROOT_CONFIG_WORKTREE: &str = ".git/config.worktree";

/// The pointer that makes git take the shared part of a repository, its config included,
/// from another directory. Only a linked worktree's own directory has one, never the
/// root `.git` of a main checkout.
const ROOT_COMMONDIR: &str = ".git/commondir";

/// Files directly in the root `.git` that point git at other configuration or objects,
/// recorded when they are present.
const ROOT_POINTER_FILES: &[&str] = &[
    ROOT_COMMONDIR,
    ROOT_CONFIG_WORKTREE,
    ".git/objects/info/alternates",
];

/// The files of a git directory below the root one that steer the git that uses it.
/// Its hooks are recorded too, see [`record_hooks`].
const GIT_DIR_FILES: &[&str] = &["config", "config.worktree", "commondir"];

/// Where git keeps the git directories of linked worktrees, one per worktree. Such a
/// directory itself is recorded as [`Entry::Dir`] only when it has a `HEAD` and no
/// `commondir`: git then takes everything, its config included, from the directory
/// alone.
const WORKTREES_PREFIX: &str = ".git/worktrees/";

/// The entry of a checkout that has the layout of a repository itself, see
/// [`is_repository_itself`].
const PROJECT_AS_REPOSITORY: &str = ".";

/// Directories whose regular files are each hashed (D-21).
pub const TRACKED_DIRS: &[&str] = &[
    ".git/hooks",
    ".claude/hooks",
    ".claude/agents",
    ".claude/commands",
    ".claude/skills",
];

/// Directory names the nested-repository walk never enters. A plant inside one of
/// them is an accepted residual `[inferred — audit]`.
pub const SKIP_DIR_NAMES: &[&str] = &["target", "node_modules", ".venv", "venv", "__pycache__"];

/// The most directory entries one walk visits before it gives up and reports a
/// truncation (a flood of files must not hide a plant silently). One million
/// `[inferred — audit]`: large monorepos (`vendor`, `dist`, data directories) stay
/// under it, and the walk costs a few seconds at that size (WR-08).
///
/// Entries are visited in name order, and a directory holding more entries than the
/// budget has left truncates the walk whole, before any of its entries is recorded.
/// A truncated snapshot is therefore a function of the tree, never of the order the
/// file system lists a directory in, and a flood directory cannot make the push step
/// hold more than `MAX_WALK_ENTRIES + 1` listing entries.
pub const MAX_WALK_ENTRIES: usize = 1_000_000;

/// The largest git config file that is parsed.
pub const MAX_CONFIG_BYTES: u64 = 1_048_576;

/// The most findings [`render_bounded`] lists.
pub const MAX_RECORDED: usize = 20;

/// How many includes deep the guard follows a config.
const MAX_INCLUDE_DEPTH: usize = 4;

/// The most bytes of one tracked file that are hashed.
const MAX_HASH_BYTES: u64 = 64 * 1024 * 1024;

/// The baseline file inside the run's launcher state directory.
pub const BASELINE_FILE: &str = "planted-baseline.json";

/// What one path was when it was looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Entry {
    /// Nothing there.
    Absent,
    /// A regular file; the payload is the lowercase hex sha256 of its bytes.
    File(String),
    /// A directory.
    Dir,
    /// A symlink; the payload is its target, never followed.
    Symlink(String),
    /// Anything else (a socket, a device, an unreadable file).
    Other,
}

/// Everything the guard looks at, as of one moment. The paths are keys as
/// [`path_key`] writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    /// [`TRACKED_FILES`], the files below [`TRACKED_DIRS`] and the hooks of nested
    /// repositories, submodules and linked worktrees, by relative path.
    pub files: BTreeMap<String, Entry>,
    /// `.git` entries, worktree pointers and the [`GIT_DIR_FILES`] of nested
    /// repositories, submodules and linked worktrees, by relative path.
    pub git_entries: BTreeMap<String, Entry>,
    /// A walk hit its entry limit: the snapshot is incomplete.
    pub truncated: bool,
}

impl Snapshot {
    /// The format written now. Version 1 recorded less, see [`unrecorded_in_version_1`].
    const VERSION: u32 = 2;

    fn new() -> Snapshot {
        Snapshot {
            version: Self::VERSION,
            files: BTreeMap::new(),
            git_entries: BTreeMap::new(),
            truncated: false,
        }
    }
}

/// What a finding is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FindingKind {
    Changed,
    Created,
    Removed,
    NestedGit,
    WorktreePointer,
    /// A git config key that runs a program (`core.fsmonitor`, `alias.x`, ...).
    GitConfigKey(String),
    ScanTruncated,
    /// The walk hit its entry limit now and had already hit it for the run's baseline
    /// (WR-08): the checkout is simply larger than the walk, as it was at launch. Listed
    /// so the incomplete coverage stays visible, but it does not block the push.
    ScanIncomplete,
}

/// One thing the guard found. There is nowhere to put file content.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// The path as [`path_key`] writes it; [`Finding::render`] shows it.
    pub path: String,
    pub kind: FindingKind,
}

impl Finding {
    /// Whether this finding blocks the push (D-23): anything that can make the
    /// host's own git run something, or that hides that it could. What is only gone
    /// can do neither.
    pub fn is_git_relevant(&self) -> bool {
        match &self.kind {
            FindingKind::NestedGit
            | FindingKind::WorktreePointer
            | FindingKind::GitConfigKey(_)
            | FindingKind::ScanTruncated => true,
            FindingKind::ScanIncomplete | FindingKind::Removed => false,
            FindingKind::Changed | FindingKind::Created => {
                self.path.starts_with(".git/")
                    || self.path.contains("/.git/")
                    || self.path == ".gitattributes"
            }
        }
    }

    /// One line, for stderr and the record. Names in the checkout are chosen in there,
    /// so control and invisible characters in them are escaped.
    pub fn render(&self) -> String {
        let path = render_for_terminal(&lossy_key(&self.path));
        match &self.kind {
            FindingKind::Changed => format!("changed {path}"),
            FindingKind::Created => format!("created {path}"),
            FindingKind::Removed => format!("removed {path}"),
            FindingKind::NestedGit => format!("nested-git {path}"),
            FindingKind::WorktreePointer => format!("worktree-pointer {path}"),
            FindingKind::GitConfigKey(key) => {
                format!("git-config-key:{} {path}", render_for_terminal(key))
            }
            FindingKind::ScanTruncated => "scan-truncated .".to_owned(),
            FindingKind::ScanIncomplete => "scan-incomplete .".to_owned(),
        }
    }
}

// ---------------------------------------------------------------- snapshot

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The sha256 of at most [`MAX_HASH_BYTES`] of `path`.
fn hash_file(path: &Path) -> io::Result<String> {
    let file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut reader = file.take(MAX_HASH_BYTES);
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// What `path` is, without following a symlink.
fn entry_of(path: &Path) -> Entry {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Entry::Absent;
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        return match fs::read_link(path) {
            Ok(target) => Entry::Symlink(target.to_string_lossy().into_owned()),
            Err(_) => Entry::Other,
        };
    }
    if kind.is_file() {
        return hash_file(path).map_or(Entry::Other, Entry::File);
    }
    if kind.is_dir() {
        return Entry::Dir;
    }
    Entry::Other
}

/// Look at the checkout. File reads only.
pub fn snapshot(project: &Path) -> Snapshot {
    snapshot_with_limit(project, MAX_WALK_ENTRIES)
}

/// A shared count of directory entries visited by the snapshot's walks.
struct Budget {
    used: usize,
    limit: usize,
}

impl Budget {
    /// Count one entry; `false` once the limit is passed.
    fn take(&mut self) -> bool {
        self.used += 1;
        self.used <= self.limit
    }

    /// How many more entries the walks may visit.
    fn room(&self) -> usize {
        self.limit.saturating_sub(self.used)
    }
}

/// What listing one directory for a budgeted walk found.
enum Listing {
    /// The directory could not be read; the walk skips it.
    Unreadable,
    /// The directory holds more entries than the budget has left; the walk is
    /// truncated and records none of them.
    OverBudget,
    /// Every entry, sorted by file name.
    Entries(Vec<fs::DirEntry>),
}

/// List `dir` for a walk: at most `budget.room() + 1` entries are read, so a flood
/// directory is never buffered whole, and the entries come back sorted by file name
/// so the walk does not depend on the order the file system lists them in.
fn list_dir_bounded(dir: &Path, budget: &Budget) -> Listing {
    let Ok(read) = fs::read_dir(dir) else {
        return Listing::Unreadable;
    };
    let room = budget.room();
    let mut entries: Vec<fs::DirEntry> = read.flatten().take(room.saturating_add(1)).collect();
    if entries.len() > room {
        return Listing::OverBudget;
    }
    entries.sort_by_key(fs::DirEntry::file_name);
    Listing::Entries(entries)
}

/// `path` as a `/`-separated string, the name of an entry in the snapshot.
///
/// A name that is not UTF-8 becomes its lossy text, a NUL and the hex of its bytes. No
/// path holds a NUL, so two names never share a key, and [`key_path`] leads back.
fn path_key(path: &Path) -> String {
    let part = |component: Component| match component {
        Component::RootDir => String::new(),
        other => match other.as_os_str().to_str() {
            Some(name) => name.to_owned(),
            None => {
                let name = other.as_os_str();
                format!(
                    "{}\0{}",
                    name.to_string_lossy(),
                    hex(name.as_encoded_bytes())
                )
            }
        },
    };
    path.components().map(part).collect::<Vec<_>>().join("/")
}

/// The path a key of [`path_key`] names: below `project`, or itself when it is absolute.
fn key_path(project: &Path, key: &str) -> PathBuf {
    let part = |part: &str| match part.split_once('\0') {
        None => part.as_bytes().to_vec(),
        Some((_, hex)) => (0..hex.len())
            .step_by(2)
            .filter_map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
            .collect(),
    };
    let bytes = key.split('/').map(part).collect::<Vec<_>>().join(&b'/');
    project.join(OsString::from_vec(bytes))
}

/// `key` as text for a reader: names that are not UTF-8 in their lossy form only.
fn lossy_key(key: &str) -> String {
    key.split('/')
        .map(|part| part.split('\0').next().unwrap_or(part))
        .collect::<Vec<_>>()
        .join("/")
}

/// `entries` under their [`lossy_key`]s, the only keys version 1 wrote.
fn lossy_keys(entries: &BTreeMap<String, Entry>) -> BTreeMap<String, Entry> {
    entries
        .iter()
        .map(|(key, entry)| (lossy_key(key), entry.clone()))
        .collect()
}

/// `path` without `.` and resolved `..`, with no filesystem access.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Hash every regular file below `rel` (symlinks are recorded, not followed). A
/// directory that cannot be listed is recorded itself: git still runs a hook in one.
///
/// Pre-order by file name; a directory that does not fit the remaining budget
/// truncates the walk whole (see [`MAX_WALK_ENTRIES`]).
fn walk_tracked_dir(project: &Path, rel: &str, budget: &mut Budget, snap: &mut Snapshot) {
    let mut stack = vec![PathBuf::from(rel)];
    while let Some(dir) = stack.pop() {
        let entries = match list_dir_bounded(&project.join(&dir), budget) {
            Listing::Unreadable => {
                if fs::metadata(project.join(&dir)).is_ok_and(|meta| meta.is_dir()) {
                    snap.files.insert(path_key(&dir), Entry::Other);
                }
                continue;
            }
            Listing::OverBudget => {
                snap.truncated = true;
                return;
            }
            Listing::Entries(entries) => entries,
        };
        let mut subdirs = Vec::new();
        for ent in entries {
            if !budget.take() {
                snap.truncated = true;
                return;
            }
            let Ok(kind) = ent.file_type() else { continue };
            let child = dir.join(ent.file_name());
            if kind.is_dir() {
                subdirs.push(child);
            } else {
                snap.files.insert(path_key(&child), entry_of(&ent.path()));
            }
        }
        // Reverse name order, so the stack pops the subdirectories ascending.
        stack.extend(subdirs.into_iter().rev());
    }
}

/// Record the files of the git directory `git_dir` (relative to the checkout) that steer
/// git: its [`GIT_DIR_FILES`] and its hooks. For the git directories the walks find.
/// `false` when the budget ran out; the snapshot is then marked as truncated.
fn record_git_dir(
    project: &Path,
    git_dir: &Path,
    budget: &mut Budget,
    snap: &mut Snapshot,
) -> bool {
    for name in GIT_DIR_FILES {
        let file = git_dir.join(name);
        let entry = entry_of(&project.join(&file));
        if entry == Entry::Absent {
            continue;
        }
        if !budget.take() {
            snap.truncated = true;
            return false;
        }
        snap.git_entries.insert(path_key(&file), entry);
    }
    record_hooks(project, git_dir, budget, snap)
}

/// Record the hooks of the git directory `git_dir` (relative to the checkout).
///
/// A `*.sample` hook is left out: git never runs one, and every fresh git directory
/// is full of them. A `hooks` that is no directory (a link, say) or cannot be listed
/// is recorded itself.
/// `false` when the budget ran out; the snapshot is then marked as truncated.
fn record_hooks(project: &Path, git_dir: &Path, budget: &mut Budget, snap: &mut Snapshot) -> bool {
    let hooks = git_dir.join("hooks");
    match entry_of(&project.join(&hooks)) {
        Entry::Dir => {}
        Entry::Absent => return true,
        other => {
            snap.files.insert(path_key(&hooks), other);
            return true;
        }
    }
    let entries = match list_dir_bounded(&project.join(&hooks), budget) {
        Listing::Unreadable => {
            snap.files.insert(path_key(&hooks), Entry::Other);
            return true;
        }
        Listing::OverBudget => {
            snap.truncated = true;
            return false;
        }
        Listing::Entries(entries) => entries,
    };
    for ent in entries {
        if !budget.take() {
            snap.truncated = true;
            return false;
        }
        let name = ent.file_name();
        let is_dir = ent.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir && !name.to_string_lossy().ends_with(".sample") {
            snap.files
                .insert(path_key(&hooks.join(name)), entry_of(&ent.path()));
        }
    }
    true
}

/// Record every submodule's git directory below `modules`, a `modules` directory of
/// a git directory, relative to the checkout.
///
/// A directory with a HEAD is a git directory, and only its own `modules` holds more
/// of them. Any other directory is walked whole, because a submodule's name can
/// contain slashes. Symlinks are never followed. A directory that cannot be listed is
/// recorded itself: git still finds a git directory in it by name.
fn walk_modules(project: &Path, modules: PathBuf, budget: &mut Budget, snap: &mut Snapshot) {
    // (directory, whether it is a `modules` directory and so no git directory itself)
    let mut stack = vec![(modules, true)];
    while let Some((dir, is_modules)) = stack.pop() {
        let path = project.join(&dir);
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        if !is_modules && fs::symlink_metadata(path.join("HEAD")).is_ok_and(|meta| !meta.is_dir()) {
            if !record_git_dir(project, &dir, budget, snap) {
                return;
            }
            stack.push((dir.join("modules"), true));
            continue;
        }
        let entries = match list_dir_bounded(&path, budget) {
            Listing::Unreadable => {
                snap.git_entries.insert(path_key(&dir), Entry::Other);
                continue;
            }
            Listing::OverBudget => {
                snap.truncated = true;
                return;
            }
            Listing::Entries(entries) => entries,
        };
        let mut subdirs = Vec::new();
        for ent in entries {
            if !budget.take() {
                snap.truncated = true;
                return;
            }
            if ent.file_type().is_ok_and(|kind| kind.is_dir()) {
                subdirs.push((dir.join(ent.file_name()), false));
            }
        }
        // Reverse name order, so the stack pops the subdirectories ascending.
        stack.extend(subdirs.into_iter().rev());
    }
}

/// Find every `.git` entry below the checkout except the root one, and record the
/// files that steer git in those that are directories ([`record_git_dir`]): never
/// further into a `.git`, never through a symlink, never into [`SKIP_DIR_NAMES`].
///
/// Pre-order by file name; a directory that does not fit the remaining budget
/// truncates the walk whole (see [`MAX_WALK_ENTRIES`]).
fn walk_nested_git(project: &Path, budget: &mut Budget, snap: &mut Snapshot) {
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        let entries = match list_dir_bounded(&project.join(&dir), budget) {
            Listing::Unreadable => continue,
            Listing::OverBudget => {
                snap.truncated = true;
                return;
            }
            Listing::Entries(entries) => entries,
        };
        let mut subdirs = Vec::new();
        for ent in entries {
            if !budget.take() {
                snap.truncated = true;
                return;
            }
            let Ok(kind) = ent.file_type() else { continue };
            let name = ent.file_name();
            let child = dir.join(&name);
            if name == ".git" {
                if !dir.as_os_str().is_empty() {
                    snap.git_entries
                        .insert(path_key(&child), entry_of(&ent.path()));
                    if kind.is_dir() && !record_git_dir(project, &child, budget, snap) {
                        return;
                    }
                }
                continue;
            }
            if kind.is_dir() && !SKIP_DIR_NAMES.contains(&&*name.to_string_lossy()) {
                subdirs.push(child);
            }
        }
        // Reverse name order, so the stack pops the subdirectories ascending.
        stack.extend(subdirs.into_iter().rev());
    }
}

/// Whether the checkout itself has the layout by which git takes a directory without a
/// `.git` for a repository: a HEAD, and `objects` and `refs` in it or in the directory a
/// `commondir` names.
fn is_repository_itself(project: &Path) -> bool {
    let is_dir = |name: &str| fs::metadata(project.join(name)).is_ok_and(|meta| meta.is_dir());
    let is_other =
        |name: &str| fs::symlink_metadata(project.join(name)).is_ok_and(|meta| !meta.is_dir());
    is_other("HEAD") && (is_other("commondir") || (is_dir("objects") && is_dir("refs")))
}

/// The root `.git`, its own pointer files ([`ROOT_POINTER_FILES`]), the git directories of
/// its worktrees, and those of the submodules of both.
fn record_root_git(project: &Path, budget: &mut Budget, snap: &mut Snapshot) {
    let root = entry_of(&project.join(".git"));
    let is_dir = root == Entry::Dir;
    snap.git_entries.insert(".git".to_owned(), root);
    if !is_dir {
        return;
    }
    for rel in ROOT_POINTER_FILES {
        let entry = entry_of(&project.join(rel));
        if entry != Entry::Absent {
            snap.git_entries.insert((*rel).to_owned(), entry);
        }
    }
    walk_modules(project, PathBuf::from(".git/modules"), budget, snap);
    let worktrees = Path::new(WORKTREES_PREFIX);
    let Ok(entries) = fs::read_dir(project.join(worktrees)) else {
        // It gives away no names, but git finds a git directory in it by name.
        if fs::metadata(project.join(worktrees)).is_ok_and(|meta| meta.is_dir()) {
            snap.git_entries.insert(path_key(worktrees), Entry::Other);
        }
        return;
    };
    let mut worktrees: Vec<fs::DirEntry> = entries.flatten().collect();
    // In name order, so what a truncated walk holds does not depend on the listing's.
    worktrees.sort_by_key(fs::DirEntry::file_name);
    for ent in worktrees {
        let git_dir = Path::new(WORKTREES_PREFIX).join(ent.file_name());
        // Outside the budget, so a truncated walk still holds them for every worktree.
        let mut record = |name: &str| {
            let file = git_dir.join(name);
            let entry = entry_of(&project.join(&file));
            if entry != Entry::Absent {
                snap.git_entries.insert(path_key(&file), entry);
            }
        };
        record("gitdir");
        for name in GIT_DIR_FILES {
            record(name);
        }
        let has = |name: &str| fs::symlink_metadata(project.join(&git_dir).join(name)).is_ok();
        if has("HEAD") && !has("commondir") {
            snap.git_entries.insert(path_key(&git_dir), Entry::Dir);
        }
        if !snap.truncated && record_hooks(project, &git_dir, budget, snap) {
            walk_modules(project, git_dir.join("modules"), budget, snap);
        }
    }
}

/// The git config files the snapshot knows of, relative to the checkout.
fn config_paths(snap: &Snapshot) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    if matches!(snap.files.get(".git/config"), Some(e) if *e != Entry::Absent) {
        paths.push(".git/config".to_owned());
    }
    paths.extend(
        snap.git_entries
            .iter()
            .filter(|(path, entry)| **entry != Entry::Absent && is_config_path(path))
            .map(|(path, _)| path.clone()),
    );
    paths
}

/// `target` as the snapshot and the findings name it: relative to the checkout
/// when it is inside, else absolute.
fn display_rel(project: &Path, target: &Path) -> String {
    match target.strip_prefix(project) {
        Ok(rel) => path_key(rel),
        Err(_) => path_key(target),
    }
}

/// The files a config's `include.path` / `includeIf.*.path` keys name, resolved
/// against the including file's directory. `~` forms are not expanded.
fn include_targets(config_path: &Path, text: &str) -> Vec<PathBuf> {
    let base = config_path.parent().unwrap_or(Path::new("."));
    parse_config(text)
        .into_iter()
        .filter(|k| matches!(k.section.as_str(), "include" | "includeif") && k.name == "path")
        .filter(|k| !k.value.is_empty() && !k.value.starts_with('~'))
        .map(|k| normalize(&base.join(&k.value)))
        .collect()
}

/// Record every include target of the configs the snapshot holds, and of those
/// targets in turn, so a change to an included file is a finding even when the
/// config that names it did not change.
fn record_includes(project: &Path, config: &Path, depth: usize, snap: &mut Snapshot) {
    let Some(Ok(text)) = read_config(config) else {
        return;
    };
    for target in include_targets(config, &text) {
        let key = format!("include:{}", display_rel(project, &target));
        if snap.git_entries.contains_key(&key) {
            continue;
        }
        snap.git_entries.insert(key, entry_of(&target));
        if depth < MAX_INCLUDE_DEPTH {
            record_includes(project, &target, depth + 1, snap);
        }
    }
}

/// [`snapshot`] with the walk limit a test can lower.
pub fn snapshot_with_limit(project: &Path, limit: usize) -> Snapshot {
    let mut snap = Snapshot::new();
    let mut budget = Budget { used: 0, limit };
    for rel in TRACKED_FILES {
        snap.files
            .insert((*rel).to_owned(), entry_of(&project.join(rel)));
    }
    for rel in TRACKED_DIRS {
        walk_tracked_dir(project, rel, &mut budget, &mut snap);
    }
    if is_repository_itself(project) {
        snap.git_entries
            .insert(PROJECT_AS_REPOSITORY.to_owned(), Entry::Dir);
    }
    record_root_git(project, &mut budget, &mut snap);
    if !snap.truncated {
        walk_nested_git(project, &mut budget, &mut snap);
    }
    for rel in config_paths(&snap) {
        record_includes(project, &key_path(project, &rel), 0, &mut snap);
    }
    snap
}

// ---------------------------------------------------------------- git config

/// One key of a git config file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigKey {
    /// Lowercase.
    section: String,
    sub: Option<String>,
    /// Lowercase.
    name: String,
    value: String,
}

impl ConfigKey {
    fn full(&self) -> String {
        match &self.sub {
            Some(sub) => format!("{}.{}.{}", self.section, sub, self.name),
            None => format!("{}.{}", self.section, self.name),
        }
    }

    /// Whether this key can make git, or a program that reads git's configuration, run a
    /// program or load more configuration: every such key of git-config(1), and the
    /// git-lfs ones. The config of a new submodule is judged by this alone, see
    /// [`is_plain_new_submodule_config`]. A key that only chooses among programs git
    /// knows (`diff.tool`, `web.browser`) is none; the key that names the program is.
    fn runs_something(&self) -> bool {
        let (section, name) = (self.section.as_str(), self.name.as_str());
        // `core.sshCommand`, `mergetool.x.cmd`, `gc.recentObjectsHook`, `gpg.program`.
        ["command", "cmd", "hook", "program"]
            .iter()
            .any(|end| name.ends_with(end))
            || matches!(
                name,
                "fsmonitor"
                    | "hookspath"
                    | "pager"
                    | "editor"
                    | "textconv"
                    | "external"
                    | "driver"
                    | "helper"
                    | "uploadpack"
                    | "receivepack"
                    | "templatedir"
                    | "proxy"
                    | "worktreeconfig"
                    | "gitproxy"
                    | "askpass"
                    | "attributesfile"
            )
            || matches!(
                (section, name),
                ("core", "worktree")
                    | ("submodule", "update")
                    | ("browser" | "difftool" | "mergetool" | "man" | "lfs", "path")
                    | ("lfs", "clean" | "smudge")
                    | ("imap", "tunnel")
                    | ("instaweb", "httpd")
                    | ("interactive", "difffilter")
                    // It can admit the transport that runs a command.
                    | ("protocol", "allow")
                    | ("remote", "vcs")
                    | ("sendemail", "smtpserver")
            )
            || matches!(
                section,
                "alias" | "filter" | "credential" | "include" | "includeif" | "pager"
            )
    }
}

/// The text between the quotes of a subsection, with `\"` and `\\` resolved.
fn unquote_sub(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `[name]`, `[name "sub"]` or `[name.sub]` -> (section, sub), and the rest of the line.
fn parse_header(line: &str) -> Option<(String, Option<String>, &str)> {
    let inner_start = line.strip_prefix('[')?;
    // The closing bracket outside any quoted subsection.
    let mut in_quote = false;
    let mut escaped = false;
    let mut end = None;
    for (i, c) in inner_start.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && in_quote {
            escaped = true;
        } else if c == '"' {
            in_quote = !in_quote;
        } else if c == ']' && !in_quote {
            end = Some(i);
            break;
        }
    }
    let end = end?;
    let (header, rest) = (&inner_start[..end], &inner_start[end + 1..]);
    let header = header.trim();
    if let Some((name, quoted)) = header.split_once(char::is_whitespace) {
        let quoted = quoted.trim();
        let quoted = quoted.strip_prefix('"')?.strip_suffix('"')?;
        let name = name.to_ascii_lowercase();
        let sub = unquote_sub(quoted);
        // The section ends at the first dot, also in front of a quoted subsection.
        return Some(match name.split_once('.') {
            Some((section, dotted)) => (section.to_owned(), Some(format!("{dotted}.{sub}")), rest),
            None => (name, Some(sub), rest),
        });
    }
    match header.split_once('.') {
        Some((name, sub)) => Some((
            name.to_ascii_lowercase(),
            Some(sub.to_ascii_lowercase()),
            rest,
        )),
        None => Some((header.to_ascii_lowercase(), None, rest)),
    }
}

/// Every key of a git config text. A line that does not parse is skipped: this is
/// a detector, not git.
fn parse_config(text: &str) -> Vec<ConfigKey> {
    parse_config_lines(text).0
}

/// [`parse_config`], and whether every line parsed.
fn parse_config_lines(text: &str) -> (Vec<ConfigKey>, bool) {
    let mut keys = Vec::new();
    let mut all_parsed = true;
    let mut current: Option<(String, Option<String>)> = None;
    // git skips one leading UTF-8 BOM; without this it glues itself to `[core]`.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for raw in text.lines() {
        let mut line = raw.trim();
        while !line.is_empty() {
            if line.starts_with('#') || line.starts_with(';') {
                break;
            }
            if line.starts_with('[') {
                match parse_header(line) {
                    Some((section, sub, rest)) => {
                        all_parsed &= is_section_name(&section);
                        current = Some((section, sub));
                        line = rest.trim();
                        continue;
                    }
                    None => {
                        all_parsed = false;
                        break;
                    }
                }
            }
            let Some((section, sub)) = &current else {
                all_parsed = false;
                break;
            };
            let name_end = line
                .find(|c: char| c == '=' || c.is_whitespace())
                .unwrap_or(line.len());
            let name = line[..name_end].to_ascii_lowercase();
            if !is_section_name(&name) {
                all_parsed = false;
                break;
            }
            all_parsed &= name.starts_with(|c: char| c.is_ascii_alphabetic());
            let rest = line[name_end..].trim_start();
            all_parsed &= rest.is_empty() || rest.starts_with('=');
            let value = rest
                .strip_prefix('=')
                .map(|v| v.trim().trim_matches('"').to_owned())
                .unwrap_or_default();
            keys.push(ConfigKey {
                section: section.clone(),
                sub: sub.clone(),
                name,
                value,
            });
            break;
        }
    }
    (keys, all_parsed)
}

/// Whether `name` has only the characters git allows in the name of a section or key.
fn is_section_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Whether [`parse_config`] is sure to see every key of `text` that git sees: each line
/// parsed, and none holds an escape, a continuation or a character the two could read
/// differently.
fn is_fully_understood(text: &str) -> bool {
    let odd = |c: char| (c.is_control() && c != '\t') || matches!(c, '\\' | '\u{FFFD}');
    parse_config_lines(text).1 && !text.lines().any(|line| line.contains(odd))
}

/// The keys of a git config text that can run a program or pull in more
/// configuration (the D-22 list), as `section[.sub].key` with the section and key
/// names lowercase.
pub fn exec_keys_in(config_text: &str) -> Vec<String> {
    exec_keys_except(config_text, |_| false)
}

/// [`exec_keys_in`] without the keys `expected` accepts.
fn exec_keys_except(config_text: &str, expected: impl Fn(&ConfigKey) -> bool) -> Vec<String> {
    parse_config(config_text)
        .iter()
        .filter(|key| key.runs_something() && !expected(key))
        .map(ConfigKey::full)
        .collect()
}

/// Whether `key` of the submodule config `config` is the `core.worktree` git itself
/// writes there: the way from the git directory back to the submodule's files, so a
/// plain path inside the checkout. A value with a quote, an escape or a comment in it
/// is not judged by this parser and counts as another one.
fn is_own_submodule_worktree(project: &Path, config: &Path, key: &ConfigKey) -> bool {
    (key.section.as_str(), key.name.as_str()) == ("core", "worktree")
        && key.sub.is_none()
        && !key.value.is_empty()
        && !key.value.contains(['"', '\\', '#', ';'])
        && config
            .parent()
            .is_some_and(|dir| normalize(&dir.join(&key.value)).starts_with(normalize(project)))
}

/// Whether the new submodule config at `rel` may be judged by its keys alone: git writes
/// such a file for every submodule it checks out, and it is only a finding when a key in
/// it is one.
fn is_plain_new_submodule_config(project: &Path, rel: &str) -> bool {
    in_submodule_git_dir(rel)
        && base_name(rel) == "config"
        && matches!(
            read_config(&key_path(project, rel)),
            Some(Ok(text)) if is_fully_understood(&text)
        )
}

/// The text of a config file, or `None` when it cannot be read as one: absent, a
/// symlink (never followed), too large (the bool says it was) or unreadable.
fn read_config(path: &Path) -> Option<Result<String, FindingKind>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(Err(FindingKind::GitConfigKey(
            "symlinked-config".to_owned(),
        )));
    }
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Some(Err(FindingKind::GitConfigKey("oversized".to_owned())));
    }
    let bytes = fs::read(path).ok()?;
    Some(Ok(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Whether `rel` lies in the git directory of a submodule: below `.git/modules` or
/// below the `modules` of one of the checkout's linked worktrees.
fn in_submodule_git_dir(rel: &str) -> bool {
    let mut parts = rel.split('/');
    if parts.next() != Some(".git") {
        return false;
    }
    match parts.next() {
        Some("modules") => true,
        Some("worktrees") => parts.nth(1) == Some("modules"),
        _ => false,
    }
}

/// The path of `rel` inside the git directory of a linked worktree of the checkout, or
/// `None` for anything that lies in none, the directory itself included.
fn in_worktree_git_dir(rel: &str) -> Option<&str> {
    let (_, inside) = rel.strip_prefix(WORKTREES_PREFIX)?.split_once('/')?;
    Some(inside)
}

/// Whether `rel` is the entry of a directory below [`WORKTREES_PREFIX`] itself.
fn is_worktree_marker(rel: &str) -> bool {
    rel.strip_prefix(WORKTREES_PREFIX)
        .is_some_and(|name| !name.contains('/'))
}

/// The path of `rel` inside the `.git` directory of a nested repository, or `None`
/// for anything that lies in none.
fn in_nested_git_dir(rel: &str) -> Option<&str> {
    if rel.starts_with(".git/") || rel.starts_with("include:") {
        return None;
    }
    rel.rsplit_once("/.git/").map(|(_, inside)| inside)
}

/// Whether `rel` names the config or the worktree config of a git directory of the
/// checkout.
fn is_config_path(rel: &str) -> bool {
    let is_config = |name: &str| matches!(name, "config" | "config.worktree");
    rel == ".git/config"
        || rel == ROOT_CONFIG_WORKTREE
        || in_nested_git_dir(rel).is_some_and(is_config)
        || (in_submodule_git_dir(rel) && is_config(base_name(rel)))
        || in_worktree_git_dir(rel).is_some_and(is_config)
}

/// Whether `rel` is the `commondir` of a git directory that never has one: the root
/// one, a nested repository's or a submodule's. Only a linked worktree's directory
/// has one.
fn is_unexpected_commondir(rel: &str) -> bool {
    rel == ROOT_COMMONDIR
        || in_nested_git_dir(rel) == Some("commondir")
        || (in_submodule_git_dir(rel) && base_name(rel) == "commondir")
}

/// Whether a baseline of version 1 would lack `rel` although it was there, because
/// that version did not record files of this kind.
///
/// Such a file is not reported as created, or every run in flight during an upgrade
/// would be parked for the submodules it started with. Dropping the older baseline is
/// no way out: strict mode compares no contents and flags the `.git` file of every
/// submodule. The keys of a config named here are listed as in strict mode, and a
/// `commondir` is left out of the list because it is judged whenever it appeared.
fn unrecorded_in_version_1(rel: &str) -> bool {
    if base_name(rel) == "commondir" {
        return false;
    }
    rel == PROJECT_AS_REPOSITORY
        || ROOT_POINTER_FILES.contains(&rel)
        // It did not walk a directory whose name is not UTF-8.
        || rel.contains('\0')
        || in_submodule_git_dir(rel)
        || in_nested_git_dir(rel).is_some_and(|inside| {
            inside == "config.worktree" || inside == "hooks" || inside.starts_with("hooks/")
        })
}

/// The exec-key findings of one config file and, followed to
/// [`MAX_INCLUDE_DEPTH`], of the files it includes.
fn scan_tree(
    project: &Path,
    rel: &str,
    depth: usize,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<Finding>,
) {
    if !seen.insert(rel.to_owned()) {
        return;
    }
    let path = key_path(project, rel);
    match read_config(&path) {
        Some(Ok(text)) => {
            let own_worktree = |key: &ConfigKey| {
                in_submodule_git_dir(rel) && is_own_submodule_worktree(project, &path, key)
            };
            for key in exec_keys_except(&text, own_worktree) {
                out.push(Finding {
                    path: rel.to_owned(),
                    kind: FindingKind::GitConfigKey(key),
                });
            }
            if depth < MAX_INCLUDE_DEPTH {
                for target in include_targets(&path, &text) {
                    scan_tree(
                        project,
                        &display_rel(project, &target),
                        depth + 1,
                        seen,
                        out,
                    );
                }
            }
        }
        Some(Err(kind)) => out.push(Finding {
            path: rel.to_owned(),
            kind,
        }),
        None => {}
    }
}

// ---------------------------------------------------------------- findings

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Created,
    Removed,
    Changed,
}

/// The paths whose entry differs between two maps (a missing path is `Absent`).
fn diff(base: &BTreeMap<String, Entry>, now: &BTreeMap<String, Entry>) -> Vec<(String, Change)> {
    let mut paths: Vec<&String> = base.keys().chain(now.keys()).collect();
    paths.sort();
    paths.dedup();
    let absent = Entry::Absent;
    paths
        .into_iter()
        .filter_map(|path| {
            let (was, is) = (
                base.get(path).unwrap_or(&absent),
                now.get(path).unwrap_or(&absent),
            );
            if was == is {
                return None;
            }
            let change = match (was, is) {
                (Entry::Absent, _) => Change::Created,
                (_, Entry::Absent) => Change::Removed,
                _ => Change::Changed,
            };
            Some((path.clone(), change))
        })
        .collect()
}

/// [`diff`], with every path that `now` lacks looked at once more. A walk that was cut short
/// or met a directory it could not list also lacks what is still there, and only what is
/// not there any more is [`Change::Removed`].
fn changes(
    project: &Path,
    base: &BTreeMap<String, Entry>,
    now: &BTreeMap<String, Entry>,
) -> Vec<(String, Change)> {
    let look_again = |key: &str| {
        let path = key_path(project, key.strip_prefix("include:").unwrap_or(key));
        match fs::symlink_metadata(&path) {
            Ok(_) if base.get(key) == Some(&entry_of(&path)) => None,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Some(Change::Removed)
            }
            _ => Some(Change::Changed),
        }
    };
    diff(base, now)
        .into_iter()
        .filter_map(|(path, change)| {
            let change = match change {
                Change::Removed => look_again(&path)?,
                other => other,
            };
            Some((path, change))
        })
        .collect()
}

fn generic(path: &str, change: Change) -> Finding {
    Finding {
        path: path.to_owned(),
        kind: match change {
            Change::Created => FindingKind::Created,
            Change::Removed => FindingKind::Removed,
            Change::Changed => FindingKind::Changed,
        },
    }
}

/// Whether `path` lies below one of the [`TRACKED_DIRS`].
fn in_tracked_dir(path: &str) -> bool {
    TRACKED_DIRS.iter().any(|dir| {
        path.strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The path in a `gitdir: <path>` file, or `None` for anything else.
fn gitfile_path(file: &Path) -> Option<PathBuf> {
    let text = read_pointer(file)?;
    pointed_at(file, text.strip_prefix(b"gitdir: ")?)
}

/// The directory a `gitdir: <path>` file names, or `None` for anything else.
pub(crate) fn gitfile_target(file: &Path) -> Option<PathBuf> {
    gitfile_path(file).map(|path| normalize(&path))
}

/// The content of a small regular file (a pointer), never through a symlink.
fn read_pointer(file: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    fs::read(file).ok()
}

/// The path `text` of the pointer `file` names. Like git, only the line breaks at the end
/// are no part of it.
fn pointed_at(file: &Path, text: &[u8]) -> Option<PathBuf> {
    let end = text
        .iter()
        .rposition(|byte| !matches!(byte, b'\n' | b'\r'))?;
    let path = OsString::from_vec(text[..=end].to_vec());
    Some(file.parent()?.join(path))
}

/// The existing directory the `commondir` file of a git directory names, links in the
/// path resolved.
fn commondir_target(project: &Path, rel: &str) -> Option<PathBuf> {
    let file = key_path(project, rel);
    fs::canonicalize(pointed_at(&file, &read_pointer(&file)?)?).ok()
}

/// The checkout's own `.git`, links in the path resolved.
fn own_git_dir(project: &Path) -> Option<PathBuf> {
    fs::canonicalize(project.join(".git")).ok()
}

/// Whether a commondir pointer leaves the checkout's own `.git`. One that cannot be read,
/// and one that names nothing, count as leaving it.
fn commondir_is_foreign(project: &Path, rel: &str) -> bool {
    let target = commondir_target(project, rel);
    target.is_none() || target != own_git_dir(project)
}

/// Whether the gitfile at `rel` names a git directory that belongs to a worktree of the
/// checkout: the one of the worktree itself, which leads back to the checkout's `.git`, or
/// the one of a submodule in it, whose config `now` holds.
fn gitfile_is_own(project: &Path, rel: &str, now: &Snapshot) -> bool {
    let target = gitfile_path(&key_path(project, rel)).and_then(|path| fs::canonicalize(path).ok());
    let (Some(target), Some(own)) = (target, own_git_dir(project)) else {
        return false;
    };
    let Ok(inside) = target.strip_prefix(own) else {
        return false;
    };
    let git_dir = format!(".git/{}", path_key(inside));
    if is_worktree_marker(&git_dir) {
        return !commondir_is_foreign(project, &format!("{git_dir}/commondir"));
    }
    let config = format!("{git_dir}/config");
    in_worktree_git_dir(&config).is_some()
        && in_submodule_git_dir(&config)
        && now.git_entries.contains_key(&config)
}

/// Whether a gitfile target is shaped like a linked worktree of some repository
/// (`<repo>/.git/worktrees/<name>`).
fn is_linked_worktree_target(target: &Path) -> bool {
    let parent = target.parent();
    parent
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == "worktrees")
        && parent
            .and_then(Path::parent)
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == ".git")
}

/// What one changed `git_entries` path means against a baseline.
fn entry_change(
    project: &Path,
    path: &str,
    change: Change,
    now: &Snapshot,
    out: &mut Vec<Finding>,
    trees: &mut Vec<String>,
) {
    let push = |out: &mut Vec<Finding>, kind: FindingKind| {
        out.push(Finding {
            path: path.to_owned(),
            kind,
        });
    };
    if let Some(included) = path.strip_prefix("include:") {
        if change == Change::Removed {
            return out.push(generic(included, change));
        }
        out.push(Finding {
            path: included.to_owned(),
            kind: FindingKind::GitConfigKey("included-file-changed".to_owned()),
        });
        trees.push(included.to_owned());
        return;
    }
    if is_worktree_marker(path) {
        if change != Change::Removed {
            push(out, FindingKind::WorktreePointer);
        }
        return;
    }
    if path == ".git" {
        return push(out, FindingKind::WorktreePointer);
    }
    if path == PROJECT_AS_REPOSITORY {
        if change != Change::Removed {
            push(out, FindingKind::NestedGit);
        }
        return;
    }
    let name = base_name(path);
    if name == ".git" {
        match (change, now.git_entries.get(path)) {
            (Change::Removed, _) => out.push(generic(path, change)),
            (_, Some(Entry::File(_))) => {
                if !gitfile_is_own(project, path, now) {
                    push(out, FindingKind::WorktreePointer);
                }
            }
            _ => push(out, FindingKind::NestedGit),
        }
        return;
    }
    if ROOT_POINTER_FILES.contains(&path) {
        out.push(generic(path, change));
        if path == ROOT_CONFIG_WORKTREE && change != Change::Removed {
            trees.push(path.to_owned());
        }
        return;
    }
    if in_submodule_git_dir(path) {
        if change != Change::Created || !is_plain_new_submodule_config(project, path) {
            out.push(generic(path, change));
        }
        if is_config_path(path) && change != Change::Removed {
            trees.push(path.to_owned());
        }
        return;
    }
    if let Some(inside) = in_worktree_git_dir(path) {
        match inside {
            "commondir" => {
                if change != Change::Removed && commondir_is_foreign(project, path) {
                    push(out, FindingKind::WorktreePointer);
                }
            }
            "gitdir" => {
                if change == Change::Changed {
                    push(out, FindingKind::WorktreePointer);
                }
            }
            "config" | "config.worktree" => {
                out.push(generic(path, change));
                if change != Change::Removed {
                    trees.push(path.to_owned());
                }
            }
            _ => {}
        }
        return;
    }
    // A file of a nested repository. A `config` that is gone steers nothing.
    if change == Change::Removed && name == "config" {
        return;
    }
    out.push(generic(path, change));
    if is_config_path(path) && change != Change::Removed {
        trees.push(path.to_owned());
    }
}

/// Strict mode: with nothing to compare against, a pointer that leaves the
/// checkout is a finding wherever it is, and a `commondir` where none belongs
/// ([`is_unexpected_commondir`]) is one whatever it names, and so is a worktree's git
/// directory without one.
fn strict_pointers(project: &Path, now: &Snapshot, out: &mut Vec<Finding>) {
    for (path, entry) in &now.git_entries {
        let name = base_name(path);
        let mut flag = false;
        if path == ".git" {
            // A linked worktree's own `.git` file points into its repository's
            // `.git/worktrees/`: that shape is not a plant `[inferred — audit]`.
            if matches!(entry, Entry::File(_)) {
                flag = gitfile_target(&project.join(".git"))
                    .is_none_or(|t| !is_linked_worktree_target(&t));
            }
        } else if is_worktree_marker(path) {
            flag = true;
        } else if name == ".git" {
            if matches!(entry, Entry::File(_)) {
                flag = !gitfile_is_own(project, path, now);
            }
        } else if is_unexpected_commondir(path) {
            flag = true;
        } else if in_worktree_git_dir(path) == Some("commondir") {
            flag = commondir_is_foreign(project, path);
        }
        if flag {
            out.push(Finding {
                path: path.clone(),
                kind: FindingKind::WorktreePointer,
            });
        }
    }
}

/// What the checkout holds now that a baseline (or its absence) makes suspect.
///
/// With a baseline: every path whose entry differs, and the exec keys of every
/// git config that is new or changed. Without one (a run older than 28.1, or a
/// lost baseline): strict mode, every git config found is scanned and every
/// pointer that leaves the checkout's own `.git` is a finding. A baseline of version 1
/// is compared as far as it goes ([`unrecorded_in_version_1`]). Sorted by path, then
/// kind.
pub fn findings(baseline: Option<&Snapshot>, now: &Snapshot, project: &Path) -> Vec<Finding> {
    let mut out = Vec::new();
    if now.truncated {
        // WR-08: a checkout too large for the walk was too large at launch too. That is
        // not a change the driver made, so it does not park every push of the project
        // behind `--ack-planted`; with no baseline (strict mode) it still does.
        let as_at_launch = baseline.is_some_and(|base| base.truncated);
        out.push(Finding {
            path: ".".to_owned(),
            kind: if as_at_launch {
                FindingKind::ScanIncomplete
            } else {
                FindingKind::ScanTruncated
            },
        });
    }
    let mut trees: Vec<String> = Vec::new();
    match baseline {
        Some(base) => {
            let unrecorded = |path: &str, change: Change| {
                base.version == 1 && change == Change::Created && unrecorded_in_version_1(path)
            };
            let files = if base.version == 1 {
                Cow::Owned(lossy_keys(&now.files))
            } else {
                Cow::Borrowed(&now.files)
            };
            for (path, change) in changes(project, &base.files, &files) {
                // The tracked directories were recorded whole, a `.git` in them included.
                if unrecorded(&path, change) && !in_tracked_dir(&path) {
                    continue;
                }
                if is_config_path(&path) && change != Change::Removed {
                    trees.push(path.clone());
                }
                out.push(generic(&path, change));
            }
            for (path, change) in changes(project, &base.git_entries, &now.git_entries) {
                if unrecorded(&path, change) {
                    if is_config_path(&path) {
                        trees.push(path);
                    }
                    continue;
                }
                entry_change(project, &path, change, now, &mut out, &mut trees);
            }
        }
        None => {
            trees.extend(config_paths(now));
            strict_pointers(project, now, &mut out);
            if now.git_entries.contains_key(PROJECT_AS_REPOSITORY) {
                out.push(Finding {
                    path: PROJECT_AS_REPOSITORY.to_owned(),
                    kind: FindingKind::NestedGit,
                });
            }
        }
    }
    if now.git_entries.contains_key(PROJECT_AS_REPOSITORY) {
        trees.push("config".to_owned());
    }
    // A commondir where none belongs, or a worktree's that leaves the checkout, lends git
    // the config of the directory it names: read it, in either mode.
    for path in now.git_entries.keys() {
        let lends_a_config = is_unexpected_commondir(path)
            || (in_worktree_git_dir(path) == Some("commondir")
                && commondir_is_foreign(project, path));
        if lends_a_config {
            if let Some(target) = commondir_target(project, path) {
                // The target is resolved, so it lies below the resolved checkout.
                let root = fs::canonicalize(project);
                let root = root.as_deref().unwrap_or(project);
                trees.push(display_rel(root, &target.join("config")));
            }
        }
    }
    trees.sort();
    trees.dedup();
    let mut seen = BTreeSet::new();
    for rel in &trees {
        scan_tree(project, rel, 0, &mut seen, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------- baseline

/// Write `planted-baseline.json` into `state_dir` unless one is there.
///
/// Through a temp file in the same directory and a no-clobber rename, so an
/// interrupted write leaves either no baseline (strict mode) or a complete one.
/// Returns whether this call wrote it.
pub fn save_baseline_if_absent(state_dir: &Path, snapshot: &Snapshot) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;

    let target = state_dir.join(BASELINE_FILE);
    if fs::symlink_metadata(&target).is_ok() {
        return Ok(false);
    }
    fs::create_dir_all(state_dir)?;
    let json = serde_json::to_vec(snapshot).map_err(io::Error::other)?;
    let mut temp = tempfile::NamedTempFile::new_in(state_dir)?;
    io::Write::write_all(&mut temp, &json)?;
    temp.as_file().sync_all()?;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o600))?;
    match temp.persist_noclobber(&target) {
        Ok(_) => Ok(true),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.error),
    }
}

/// The baseline in `state_dir`: `Ok(None)` when there is none, it does not parse or it
/// is of an unknown version (the guard then runs in strict mode). Version 1 is still
/// read, see [`unrecorded_in_version_1`].
pub fn load_baseline(state_dir: &Path) -> io::Result<Option<Snapshot>> {
    let path: PathBuf = state_dir.join(BASELINE_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice::<Snapshot>(&bytes)
        .ok()
        .filter(|s| matches!(s.version, 1 | Snapshot::VERSION)))
}

/// The findings as at most [`MAX_RECORDED`] lines; when there are more, the last
/// line is `+N more` and counts what was left out.
pub fn render_bounded(found: &[Finding]) -> Vec<String> {
    if found.len() <= MAX_RECORDED {
        return found.iter().map(Finding::render).collect();
    }
    let shown = MAX_RECORDED - 1;
    let mut lines: Vec<String> = found.iter().take(shown).map(Finding::render).collect();
    lines.push(format!("+{} more", found.len() - shown));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        fs::write(path, text).expect("write");
    }

    #[test]
    fn exec_keys_cover_the_core_d22_list() {
        let text = "[core]\n\tfsmonitor = x\n\thooksPath = /h\n[alias]\n\tst = status\n[user]\n\tname = a\n";
        assert_eq!(
            exec_keys_in(text),
            ["core.fsmonitor", "core.hookspath", "alias.st"]
        );
    }

    #[test]
    fn a_changed_config_is_a_git_relevant_finding_with_its_keys() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".git/config", "[core]\n\tbare = false\n");
        let base = snapshot(dir.path());
        write(
            dir.path(),
            ".git/config",
            "[core]\n\tbare = false\n\tfsmonitor = \"touch x; false\"\n",
        );
        let now = snapshot(dir.path());
        let found = findings(Some(&base), &now, dir.path());
        assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
        assert!(found.contains(&Finding {
            path: ".git/config".to_owned(),
            kind: FindingKind::GitConfigKey("core.fsmonitor".to_owned())
        }));
        assert!(found.iter().any(|f| f.kind == FindingKind::Changed));
    }

    #[test]
    fn strict_mode_scans_the_config_without_a_baseline() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".git/config", "[core]\n\tfsmonitor = x\n");
        let found = findings(None, &snapshot(dir.path()), dir.path());
        assert_eq!(
            found,
            [Finding {
                path: ".git/config".to_owned(),
                kind: FindingKind::GitConfigKey("core.fsmonitor".to_owned())
            }]
        );
    }

    #[test]
    fn a_bom_prefixed_config_is_scanned_like_any_other() {
        // git skips a leading UTF-8 BOM; so must the detector, or the BOM glues
        // itself to `[core]` and hides every key from the scan.
        assert_eq!(
            exec_keys_in("\u{FEFF}[core]\n\tfsmonitor = x\n"),
            ["core.fsmonitor"]
        );
        let dir = tempfile::tempdir().expect("dir");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"[core]\n\tfsmonitor = x\n");
        fs::create_dir_all(dir.path().join(".git")).expect("dirs");
        fs::write(dir.path().join(".git/config"), bytes).expect("write");
        let found = findings(None, &snapshot(dir.path()), dir.path());
        assert_eq!(
            found,
            [Finding {
                path: ".git/config".to_owned(),
                kind: FindingKind::GitConfigKey("core.fsmonitor".to_owned())
            }]
        );
    }

    #[test]
    fn a_clean_checkout_has_no_findings_either_way() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".git/config", "[core]\n\tbare = false\n");
        let snap = snapshot(dir.path());
        assert!(findings(Some(&snap), &snapshot(dir.path()), dir.path()).is_empty());
        assert!(findings(None, &snap, dir.path()).is_empty());
    }

    #[test]
    fn the_guard_changes_nothing_it_looks_at() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".git/config", "[core]\n\tfsmonitor = x\n");
        let before = fs::read(dir.path().join(".git/config")).expect("read");
        let snap = snapshot(dir.path());
        let _ = findings(None, &snap, dir.path());
        assert_eq!(
            fs::read(dir.path().join(".git/config")).expect("read"),
            before
        );
    }

    #[test]
    fn a_non_git_change_does_not_block() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".claude/settings.json", "{}");
        let base = snapshot(dir.path());
        write(dir.path(), ".claude/settings.json", "{\"a\":1}");
        let found = findings(Some(&base), &snapshot(dir.path()), dir.path());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(!found[0].is_git_relevant());
    }

    // ------------------------------------------------ 28.1-03 task 2: full detection

    fn kinds(found: &[Finding]) -> Vec<String> {
        found.iter().map(Finding::render).collect()
    }

    #[test]
    fn exec_keys_follow_the_d22_example_and_skip_the_rest() {
        let text = "# a comment\n; another\n\n[core]\n\tfsmonitor = x\n[filter \"lfs\"]\n\tclean = y\n[alias]\n\tst = status\n[includeIf \"gitdir:/x/\"]\n\tpath = /tmp/c\n[user]\n\tname = a\n";
        assert_eq!(
            exec_keys_in(text),
            [
                "core.fsmonitor",
                "filter.lfs.clean",
                "alias.st",
                "includeif.gitdir:/x/.path"
            ]
        );
    }

    #[test]
    fn every_key_in_the_extended_list_is_returned() {
        // (section, subsection, key)
        let table: &[(&str, Option<&str>, &str)] = &[
            ("core", None, "hooksPath"),
            ("core", None, "sshCommand"),
            ("core", None, "pager"),
            ("core", None, "editor"),
            ("core", None, "worktree"),
            ("core", None, "gitProxy"),
            ("core", None, "askPass"),
            ("core", None, "alternateRefsCommand"),
            ("sequence", None, "editor"),
            ("gpg", None, "program"),
            ("gpg", Some("ssh"), "program"),
            ("diff", None, "external"),
            ("diff", Some("x"), "textconv"),
            ("diff", Some("x"), "command"),
            ("merge", Some("x"), "driver"),
            ("credential", None, "helper"),
            ("credential", Some("https://h"), "helper"),
            ("include", None, "path"),
            ("uploadpack", None, "packObjectsHook"),
            ("remote", Some("origin"), "uploadpack"),
            ("remote", Some("origin"), "receivepack"),
            ("submodule", Some("x"), "update"),
            ("init", None, "templateDir"),
            ("http", None, "proxy"),
            ("http", Some("https://h"), "proxy"),
            ("extensions", None, "worktreeConfig"),
            ("x", Some("y"), "command"),
            ("x", None, "cmd"),
            ("browser", Some("x"), "path"),
            ("difftool", Some("x"), "path"),
            ("mergetool", Some("x"), "path"),
            ("man", Some("x"), "path"),
            ("core", None, "attributesFile"),
            ("filter", Some("x"), "process"),
            ("filter.x", Some("y"), "clean"),
            ("alias.x", None, "y"),
            ("gc", None, "recentObjectsHook"),
            ("gpg", Some("ssh"), "defaultKeyCommand"),
            ("hook", Some("x"), "command"),
            ("imap", None, "tunnel"),
            ("instaweb", None, "httpd"),
            ("interactive", None, "diffFilter"),
            ("pager", None, "log"),
            ("protocol", None, "allow"),
            ("protocol", Some("ext"), "allow"),
            ("remote", Some("origin"), "vcs"),
            ("sendemail", None, "toCmd"),
            ("sendemail", None, "ccCmd"),
            ("sendemail", None, "headerCmd"),
            ("sendemail", None, "sendmailCmd"),
            ("sendemail", Some("x"), "smtpServer"),
            ("tar", Some("x"), "command"),
            ("trailer", Some("x"), "cmd"),
            ("lfs", Some("customtransfer.x"), "path"),
            ("lfs", Some("extension.x"), "clean"),
        ];
        for (section, sub, key) in table {
            let header = match sub {
                Some(sub) => format!("[{section} \"{sub}\"]"),
                None => format!("[{section}]"),
            };
            let text = format!("{header}\n\t{key} = v\n");
            assert_eq!(
                exec_keys_in(&text).len(),
                1,
                "{section} {sub:?} {key} -> {text:?}"
            );
        }
        for harmless in [
            "[user]\n\tname = a\n",
            "[core]\n\tbare = false\n",
            "[remote \"o\"]\n\turl = u\n",
            "[protocol]\n\tversion = 2\n",
            "[lfs]\n\trepositoryformatversion = 0\n",
        ] {
            assert!(exec_keys_in(harmless).is_empty(), "{harmless:?}");
        }
    }

    /// A checkout with a linked harness worktree, tracked dirs and git hooks.
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path();
        write(p, ".git/config", "[core]\n\tbare = false\n");
        write(p, ".git/hooks/pre-commit", "#!/bin/sh\n");
        write(p, ".claude/agents/a.md", "agent a\n");
        write(
            p,
            ".claude/worktrees/w/.git",
            &format!("gitdir: {}/.git/worktrees/w\n", p.display()),
        );
        write(
            p,
            ".git/worktrees/w/gitdir",
            &format!("{}/.claude/worktrees/w/.git\n", p.display()),
        );
        write(p, ".git/worktrees/w/commondir", "../..\n");
        write(p, ".git/worktrees/w/HEAD", "ref: refs/heads/w\n");
        dir
    }

    #[test]
    fn the_tracked_dirs_are_hashed_and_a_new_file_is_not_git_relevant() {
        let dir = fixture();
        let base = snapshot(dir.path());
        assert!(
            base.files.contains_key(".git/hooks/pre-commit"),
            "{:?}",
            base.files
        );
        assert!(base.files.contains_key(".claude/agents/a.md"));
        write(dir.path(), ".claude/agents/b.md", "agent b\n");
        let found = findings(Some(&base), &snapshot(dir.path()), dir.path());
        assert_eq!(kinds(&found), ["created .claude/agents/b.md"]);
        assert!(!found[0].is_git_relevant());
        write(dir.path(), ".git/hooks/pre-push", "#!/bin/sh\n");
        let found = findings(Some(&base), &snapshot(dir.path()), dir.path());
        assert!(
            found
                .iter()
                .any(|f| f.render() == "created .git/hooks/pre-push" && f.is_git_relevant()),
            "{found:?}"
        );
    }

    #[test]
    fn a_rewritten_commondir_is_a_worktree_pointer() {
        let dir = fixture();
        let base = snapshot(dir.path());
        assert!(
            base.git_entries.contains_key(".git/worktrees/w/commondir"),
            "{:?}",
            base.git_entries
        );
        assert!(findings(Some(&base), &snapshot(dir.path()), dir.path()).is_empty());
        write(dir.path(), ".git/worktrees/w/commondir", "/tmp/evil\n");
        let found = findings(Some(&base), &snapshot(dir.path()), dir.path());
        assert!(
            kinds(&found).contains(&"worktree-pointer .git/worktrees/w/commondir".to_owned()),
            "{found:?}"
        );
        assert!(found.iter().all(Finding::is_git_relevant));
    }

    #[test]
    fn a_root_commondir_is_a_finding_with_and_without_a_baseline() {
        // A main checkout never has this file, whatever directory it names.
        let dir = fixture();
        let base = snapshot(dir.path());
        write(dir.path(), ".git/commondir", "common\n");
        write(
            dir.path(),
            ".git/common/config",
            "[core]\n\tfsmonitor = x\n",
        );
        let now = snapshot(dir.path());
        for (baseline, own_line) in [
            (Some(&base), "created .git/commondir"),
            (None, "worktree-pointer .git/commondir"),
        ] {
            let found = findings(baseline, &now, dir.path());
            let lines = kinds(&found);
            assert!(lines.contains(&own_line.to_owned()), "{lines:?}");
            assert!(
                lines.contains(&"git-config-key:core.fsmonitor .git/common/config".to_owned()),
                "{lines:?}"
            );
            assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
        }
        // One that names the checkout's own `.git`, and one that cannot be read as a
        // pointer, are findings all the same.
        write(dir.path(), ".git/commondir", ".\n");
        let lines = kinds(&findings(None, &snapshot(dir.path()), dir.path()));
        assert_eq!(lines, ["worktree-pointer .git/commondir"]);
        fs::remove_file(dir.path().join(".git/commondir")).expect("remove");
        std::os::unix::fs::symlink("common", dir.path().join(".git/commondir")).expect("link");
        let lines = kinds(&findings(None, &snapshot(dir.path()), dir.path()));
        assert_eq!(lines, ["worktree-pointer .git/commondir"]);
    }

    #[test]
    fn a_root_worktree_config_and_alternates_are_compared_with_the_baseline() {
        const CONFIG: &str = ".git/config.worktree";
        const ALTERNATES: &str = ".git/objects/info/alternates";
        let dir = fixture();
        let base = snapshot(dir.path());
        write(dir.path(), CONFIG, "[core]\n\tfsmonitor = x\n");
        write(dir.path(), ALTERNATES, "/elsewhere/objects\n");
        let created = snapshot(dir.path());
        let found = findings(Some(&base), &created, dir.path());
        assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
        let key = format!("git-config-key:core.fsmonitor {CONFIG}");
        assert_eq!(
            kinds(&found),
            [
                format!("created {CONFIG}"),
                key.clone(),
                format!("created {ALTERNATES}"),
            ]
        );
        // Without a baseline the exec keys are listed; alternates alone say nothing.
        assert_eq!(
            kinds(&findings(None, &created, dir.path())),
            std::slice::from_ref(&key)
        );
        // What was there at the baseline and did not change is no finding.
        assert!(findings(Some(&created), &snapshot(dir.path()), dir.path()).is_empty());
        write(
            dir.path(),
            CONFIG,
            "[core]\n\tfsmonitor = x\n\tbare = false\n",
        );
        write(dir.path(), ALTERNATES, "/other/objects\n");
        assert_eq!(
            kinds(&findings(Some(&created), &snapshot(dir.path()), dir.path())),
            [
                format!("changed {CONFIG}"),
                key,
                format!("changed {ALTERNATES}"),
            ]
        );
    }

    #[test]
    fn a_new_nested_git_is_found_with_its_config_keys() {
        let dir = fixture();
        let base = snapshot(dir.path());
        write(dir.path(), "sub/.git/config", "[core]\n\tfsmonitor = x\n");
        let found = findings(Some(&base), &snapshot(dir.path()), dir.path());
        let lines = kinds(&found);
        assert!(
            lines.contains(&"nested-git sub/.git".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"git-config-key:core.fsmonitor sub/.git/config".to_owned()),
            "{lines:?}"
        );
    }

    #[test]
    fn a_nested_git_under_a_skipped_directory_is_not_walked() {
        let dir = fixture();
        let base = snapshot(dir.path());
        write(
            dir.path(),
            "target/x/.git/config",
            "[core]\n\tfsmonitor = x\n",
        );
        write(
            dir.path(),
            "node_modules/y/.git/config",
            "[core]\n\tfsmonitor = x\n",
        );
        assert!(findings(Some(&base), &snapshot(dir.path()), dir.path()).is_empty());
    }

    #[test]
    fn strict_mode_flags_pointers_that_leave_the_checkout() {
        let dir = fixture();
        assert!(
            findings(None, &snapshot(dir.path()), dir.path()).is_empty(),
            "the harness worktree and its commondir are the checkout's own"
        );
        write(dir.path(), "sub/.git", "gitdir: /elsewhere/x\n");
        write(dir.path(), ".git/worktrees/w/commondir", "/tmp/evil\n");
        let lines = kinds(&findings(None, &snapshot(dir.path()), dir.path()));
        assert!(
            lines.contains(&"worktree-pointer sub/.git".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"worktree-pointer .git/worktrees/w/commondir".to_owned()),
            "{lines:?}"
        );
    }

    #[test]
    fn an_included_config_is_scanned_and_its_change_is_found() {
        let dir = fixture();
        write(dir.path(), "extra.cfg", "[user]\n\tname = a\n");
        write(
            dir.path(),
            ".git/config",
            "[include]\n\tpath = ../extra.cfg\n",
        );
        let base = snapshot(dir.path());
        write(dir.path(), "extra.cfg", "[core]\n\tfsmonitor = x\n");
        let lines = kinds(&findings(Some(&base), &snapshot(dir.path()), dir.path()));
        assert!(
            lines.contains(&"git-config-key:core.fsmonitor extra.cfg".to_owned()),
            "{lines:?}"
        );
    }

    #[test]
    fn a_flood_of_files_is_a_truncation_finding_not_silence() {
        let dir = fixture();
        for i in 0..40 {
            write(dir.path(), &format!("flood/f{i}"), "x");
        }
        let snap = snapshot_with_limit(dir.path(), 10);
        assert!(snap.truncated);
        let found = findings(None, &snap, dir.path());
        assert!(
            found
                .iter()
                .any(|f| f.render() == "scan-truncated ." && f.is_git_relevant()),
            "{found:?}"
        );
        assert!(!snapshot(dir.path()).truncated);
    }

    #[test]
    fn a_truncation_the_baseline_had_too_is_listed_but_does_not_block_the_push() {
        // WR-08: a repository larger than the walk is truncated on every snapshot.
        let dir = fixture();
        for i in 0..40 {
            write(dir.path(), &format!("flood/f{i}"), "x");
        }
        // Budget count for limit 10, walking in name order: the tracked dirs take 2
        // (`.git/hooks/pre-commit`, `.claude/agents/a.md`); the root listing takes 3
        // (`.claude`, `.git`, `flood`) for 5; `.claude` takes 2 (7), `.claude/agents` 1
        // (8), `.claude/worktrees` 1 (9) and `.claude/worktrees/w` 1 (10), which records
        // `.claude/worktrees/w/.git`. `flood/`'s 40 entries then exceed the 0 left, so
        // the walk truncates whole, on every file system.
        let base = snapshot_with_limit(dir.path(), 10);
        let now = snapshot_with_limit(dir.path(), 10);
        assert!(base.truncated && now.truncated);
        let found = findings(Some(&base), &now, dir.path());
        assert_eq!(kinds(&found), ["scan-incomplete ."]);
        assert!(found.iter().all(|f| !f.is_git_relevant()), "{found:?}");
        // A truncation that is new (the baseline was complete) still blocks ...
        let complete = snapshot(dir.path());
        assert!(!complete.truncated);
        let found = findings(Some(&complete), &now, dir.path());
        assert_eq!(kinds(&found), ["scan-truncated ."]);
        assert!(found.iter().all(Finding::is_git_relevant));
        // ... and so does one with no baseline at all (strict mode).
        let found = findings(None, &now, dir.path());
        assert!(found.iter().any(|f| f.render() == "scan-truncated ."));
    }

    #[test]
    fn a_truncated_walk_records_the_same_entries_in_any_directory_order() {
        // SC4 gap: a truncated snapshot must be a function of the tree, not of the
        // order the file system lists a directory in. Two trees with the same twelve
        // nested repositories are created in opposite orders, so any listing order that
        // follows creation (tmpfs) or a hash (ext4, overlayfs) differs between them.
        const NAMES: usize = 12;
        let names: Vec<String> = (0..NAMES).map(|i| format!("n{i:02}")).collect();
        let a = tempfile::tempdir().expect("a");
        let b = tempfile::tempdir().expect("b");
        for n in &names {
            write(a.path(), &format!("{n}/.git"), "gitdir: elsewhere\n");
        }
        for n in names.iter().rev() {
            write(b.path(), &format!("{n}/.git"), "gitdir: elsewhere\n");
        }
        let sorted: Vec<String> = names.iter().map(|n| format!("{n}/.git")).collect();
        let mut all_prefixes = true;
        for limit in 0..=40 {
            let sa = snapshot_with_limit(a.path(), limit);
            let sb = snapshot_with_limit(b.path(), limit);
            assert_eq!(
                sa, sb,
                "limit {limit}: the snapshot depends on listing order"
            );
            let got: Vec<&String> = sa
                .git_entries
                .keys()
                .filter(|k| k.as_str() != ".git" && k.ends_with("/.git"))
                .collect();
            let want: Vec<&String> = sorted.iter().take(got.len()).collect();
            assert_eq!(got, want, "limit {limit}: keys are not a name-order prefix");
            all_prefixes &= sa.truncated || got.len() == NAMES;
        }
        assert!(all_prefixes, "an untruncated snapshot must hold every key");
        // Non-vacuity: at the real limit nothing is truncated and every key is recorded.
        for tree in [&a, &b] {
            let full = snapshot_with_limit(tree.path(), MAX_WALK_ENTRIES);
            assert!(!full.truncated);
            let keys: Vec<&String> = full
                .git_entries
                .keys()
                .filter(|k| k.ends_with("/.git"))
                .collect();
            assert_eq!(keys, sorted.iter().collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_baseline_is_written_once_and_a_corrupt_one_is_none() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture();
        let state = tempfile::tempdir().expect("state");
        let first = snapshot(dir.path());
        assert!(save_baseline_if_absent(state.path(), &first).expect("save"));
        let path = state.path().join(BASELINE_FILE);
        assert_eq!(
            fs::metadata(&path).expect("meta").permissions().mode() & 0o777,
            0o600
        );
        let bytes = fs::read(&path).expect("read");
        write(dir.path(), "CLAUDE.md", "changed\n");
        assert!(!save_baseline_if_absent(state.path(), &snapshot(dir.path())).expect("again"));
        assert_eq!(
            fs::read(&path).expect("read"),
            bytes,
            "the first baseline is kept"
        );
        assert_eq!(load_baseline(state.path()).expect("load"), Some(first));
        fs::write(&path, "{ not json").expect("corrupt");
        assert_eq!(load_baseline(state.path()).expect("load"), None);
        let empty = tempfile::tempdir().expect("empty");
        assert_eq!(load_baseline(empty.path()).expect("load"), None);
    }

    #[test]
    fn the_record_is_bounded() {
        let many: Vec<Finding> = (0..25)
            .map(|i| Finding {
                path: format!("p{i:02}"),
                kind: FindingKind::Changed,
            })
            .collect();
        let lines = render_bounded(&many);
        assert_eq!(lines.len(), MAX_RECORDED);
        assert_eq!(lines.last().map(String::as_str), Some("+6 more"));
        assert_eq!(render_bounded(&many[..3]).len(), 3);
    }

    #[test]
    fn a_symlinked_tracked_file_is_recorded_as_a_link_and_never_read_through() {
        let dir = fixture();
        fs::create_dir_all(dir.path().join(".claude")).expect("dir");
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join(".claude/settings.json"))
            .expect("symlink");
        let snap = snapshot(dir.path());
        assert_eq!(
            snap.files.get(".claude/settings.json"),
            Some(&Entry::Symlink("/etc/passwd".to_owned()))
        );
    }

    // ------------------------------------------------ the git directories below `.git`

    /// The parts of a git directory the guard looks at, as git leaves them at `rel`.
    fn write_git_dir(root: &Path, rel: &str, config: &str) {
        write(root, &format!("{rel}/HEAD"), "ref: refs/heads/main\n");
        write(root, &format!("{rel}/config"), config);
        write(
            root,
            &format!("{rel}/hooks/pre-commit.sample"),
            "#!/bin/sh\n",
        );
    }

    /// `snap` as the released format 1 recorded it.
    fn as_version_1(mut snap: Snapshot) -> Snapshot {
        snap.version = 1;
        snap.files.retain(|path, _| {
            TRACKED_FILES.contains(&path.as_str())
                || TRACKED_DIRS.iter().any(|dir| path.starts_with(dir))
        });
        snap.git_entries.retain(|path, _| {
            path.starts_with("include:")
                || base_name(path) == ".git"
                || path.ends_with("/.git/config")
                || (path.starts_with(".git/worktrees/")
                    && !path.contains("/modules/")
                    && matches!(base_name(path), "commondir" | "gitdir" | "config.worktree"))
        });
        snap
    }

    const PLAIN: &str = "[core]\n\tbare = false\n";
    const WITH_KEY: &str = "[core]\n\tbare = false\n\tfsmonitor = x\n";

    #[test]
    fn the_files_of_a_submodule_git_dir_are_compared_with_the_baseline() {
        for sub in [
            ".git/modules/lib",
            ".git/modules/group/lib",
            ".git/modules/logs",
            ".git/modules/outer/modules/inner",
            ".git/worktrees/w/modules/lib",
        ] {
            let dir = fixture();
            let p = dir.path();
            if sub.contains("outer") {
                write_git_dir(p, ".git/modules/outer", PLAIN);
            }
            write_git_dir(p, sub, PLAIN);
            let bare = snapshot(p);
            assert!(
                findings(Some(&bare), &snapshot(p), p).is_empty(),
                "{sub}: unchanged files are no finding"
            );
            for (file, text) in [
                ("config.worktree", WITH_KEY),
                ("commondir", "../elsewhere\n"),
                ("hooks/pre-push", "#!/bin/sh\n"),
            ] {
                let path = format!("{sub}/{file}");
                write(p, &path, text);
                let with = snapshot(p);
                let created = findings(Some(&bare), &with, p);
                assert!(
                    kinds(&created).contains(&format!("created {path}")),
                    "{created:?}"
                );
                assert!(created.iter().all(Finding::is_git_relevant), "{created:?}");
                assert!(findings(Some(&with), &snapshot(p), p).is_empty(), "{path}");
                write(p, &path, &format!("{text}# more\n"));
                let changed = findings(Some(&with), &snapshot(p), p);
                assert!(
                    kinds(&changed).contains(&format!("changed {path}")),
                    "{changed:?}"
                );
                assert!(changed.iter().all(Finding::is_git_relevant), "{changed:?}");
                fs::remove_file(p.join(&path)).expect("remove");
                let removed = findings(Some(&with), &snapshot(p), p);
                assert_eq!(kinds(&removed), [format!("removed {path}")]);
                assert!(!removed.iter().any(Finding::is_git_relevant), "{removed:?}");
            }
            let config = format!("{sub}/config");
            write(p, &config, WITH_KEY);
            assert_eq!(
                kinds(&findings(Some(&bare), &snapshot(p), p)),
                [
                    format!("changed {config}"),
                    format!("git-config-key:core.fsmonitor {config}"),
                ]
            );
            fs::remove_file(p.join(&config)).expect("remove");
            assert_eq!(
                kinds(&findings(Some(&bare), &snapshot(p), p)),
                [format!("removed {config}")]
            );
        }
    }

    /// The lines of the findings that block a push, with and without `base`.
    fn blocking(base: &Snapshot, p: &Path) -> [Vec<String>; 2] {
        let now = snapshot(p);
        [Some(base), None].map(|baseline| {
            findings(baseline, &now, p)
                .iter()
                .filter(|finding| finding.is_git_relevant())
                .map(Finding::render)
                .collect()
        })
    }

    #[test]
    fn a_git_directory_among_the_worktrees_is_compared_in_full() {
        // One without a commondir is a repository of its own.
        for prepare in [
            (|p: &Path| write_git_dir(p, ".git/worktrees/own", WITH_KEY)) as fn(&Path),
            |p| {
                fs::remove_file(p.join(".git/worktrees/w/commondir")).expect("remove");
                write(p, ".git/worktrees/w/config", WITH_KEY);
            },
        ] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            assert_eq!(blocking(&base, p), [[""; 0]; 2], "an ordinary worktree");
            prepare(p);
            let name = if p.join(".git/worktrees/own").exists() {
                ".git/worktrees/own"
            } else {
                ".git/worktrees/w"
            };
            let [compared, strict] = blocking(&base, p);
            let marker = format!("worktree-pointer {name}");
            let key = format!("git-config-key:core.fsmonitor {name}/config");
            for lines in [&compared, &strict] {
                assert!(lines.contains(&marker), "{lines:?}");
                assert!(lines.contains(&key), "{lines:?}");
            }
            assert!(
                compared.contains(&format!("created {name}/config")),
                "{compared:?}"
            );
            // What was there at the baseline is no finding.
            assert!(findings(Some(&snapshot(p)), &snapshot(p), p).is_empty());
        }
    }

    #[test]
    fn the_config_and_hooks_of_a_worktree_git_dir_are_compared() {
        for (file, text) in [("config", PLAIN), ("hooks/pre-push", "#!/bin/sh\n")] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            let path = format!(".git/worktrees/w/{file}");
            write(p, &path, text);
            let with = snapshot(p);
            assert_eq!(blocking(&base, p)[0], [format!("created {path}")]);
            write(p, &path, &format!("{text}# more\n"));
            assert_eq!(blocking(&with, p)[0], [format!("changed {path}")]);
            fs::remove_file(p.join(&path)).expect("remove");
            let removed = findings(Some(&with), &snapshot(p), p);
            assert_eq!(kinds(&removed), [format!("removed {path}")]);
            assert!(!removed[0].is_git_relevant());
        }
    }

    #[test]
    fn a_worktree_named_like_a_file_of_a_git_directory_is_judged_like_any_other() {
        for name in [".git", "commondir", "config", "gitdir"] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            let admin = format!(".git/worktrees/{name}");
            write(p, &format!("{admin}/HEAD"), "ref: refs/heads/x\n");
            write(p, &format!("{admin}/commondir"), "../..\n");
            assert_eq!(blocking(&base, p), [[""; 0]; 2], "{name}");
            fs::remove_file(p.join(&admin).join("commondir")).expect("remove");
            let marker = format!("worktree-pointer {admin}");
            for lines in blocking(&base, p) {
                assert_eq!(lines, std::slice::from_ref(&marker), "{name}");
            }
            let with = snapshot(p);
            fs::remove_dir_all(p.join(&admin)).expect("remove");
            assert_eq!(blocking(&with, p), [[""; 0]; 2], "{name}: gone");
        }
    }

    /// Such a directory gives away no names, but git finds a git directory in it by name.
    #[test]
    fn a_directory_of_git_directories_that_cannot_be_listed_is_a_finding() {
        use std::os::unix::fs::PermissionsExt;
        for hidden in [".git/worktrees", ".git/worktrees/w/modules", ".git/modules"] {
            let dir = fixture();
            let p = dir.path();
            fs::create_dir_all(p.join(hidden)).expect("dirs");
            let base = snapshot(p);
            let mode = |mode| {
                fs::set_permissions(p.join(hidden), fs::Permissions::from_mode(mode))
                    .expect("mode");
            };
            write_git_dir(p, &format!("{hidden}/lib"), PLAIN);
            mode(0o311);
            let listable = fs::read_dir(p.join(hidden)).is_ok();
            let [found, _] = blocking(&base, p);
            mode(0o755);
            if !listable {
                assert_eq!(found, [format!("created {hidden}")]);
            }
        }
    }

    #[test]
    fn a_git_file_is_accepted_only_for_a_worktree_of_the_project_or_its_submodule() {
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        let line = "worktree-pointer new/.git".to_owned();
        let judged = |target: &str| {
            write(p, "new/.git", target);
            blocking(&base, p).map(|lines| lines.contains(&line))
        };
        let (own, foreign) = ([false; 2], [true; 2]);

        write(p, ".git/worktrees/new/HEAD", "ref: refs/heads/new\n");
        write(p, ".git/worktrees/new/commondir", "../..\n");
        let absolute = format!("gitdir: {}/.git/worktrees/new\n", p.display());
        assert_eq!(judged("gitdir: ../.git/worktrees/new\n"), own);
        assert_eq!(judged(&absolute), own);
        write(
            p,
            ".git/worktrees/new/commondir",
            &format!("{}/.git\n", p.display()),
        );
        assert_eq!(judged(&absolute), own);

        // A directory that leads elsewhere, one that is not there, and one deeper down.
        assert_eq!(judged("gitdir: ../.git/worktrees/gone\n"), foreign);
        write(p, ".git/worktrees/new/commondir", "../../../elsewhere\n");
        assert_eq!(judged(&absolute), foreign);
        fs::remove_file(p.join(".git/worktrees/new/commondir")).expect("remove");
        assert_eq!(judged(&absolute), foreign);
        write(p, ".git/worktrees/w/deep/commondir", "../../..\n");
        assert_eq!(judged("gitdir: ../.git/worktrees/w/deep\n"), foreign);

        // git takes the whole text of either pointer for the path, not its first line.
        write(p, ".git/worktrees/new/commondir", "../..\n/more\n");
        assert_eq!(judged(&absolute), foreign);
        write(p, ".git/worktrees/new/commondir", "../..\n");
        assert_eq!(judged(&format!("{absolute}/more\n")), foreign);
        assert_eq!(judged(&absolute), own);

        // A submodule of a worktree, once its config is on record.
        let sub = ".git/worktrees/w/modules/lib";
        let pointer = format!("gitdir: ../{sub}\n");
        write(p, &format!("{sub}/HEAD"), "ref: refs/heads/main\n");
        assert_eq!(judged(&pointer), foreign);
        write_git_dir(p, sub, PLAIN);
        assert_eq!(judged(&pointer), own);
        assert_eq!(judged(&format!("gitdir: ../{sub}/objects\n")), foreign);
        // The project's own submodules are compared by their pointer.
        write_git_dir(p, ".git/modules/lib", PLAIN);
        assert_eq!(judged("gitdir: ../.git/modules/lib\n"), foreign);
    }

    /// git follows links in a path before it goes up again.
    #[test]
    fn pointers_are_resolved_through_links() {
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        fs::create_dir_all(p.join("elsewhere/a/b")).expect("dirs");
        write_git_dir(p, "elsewhere/.git/worktrees/w", PLAIN);
        std::os::unix::fs::symlink("elsewhere/a", p.join("link")).expect("link");
        write(p, "new/.git", "gitdir: ../link/../.git/worktrees/w\n");
        for lines in blocking(&base, p) {
            assert!(
                lines.contains(&"worktree-pointer new/.git".to_owned()),
                "{lines:?}"
            );
        }
        fs::remove_dir_all(p.join("new")).expect("remove");
        write(p, ".git/worktrees/w/commondir", "../../../link/../.git\n");
        for lines in blocking(&base, p) {
            assert!(
                lines.contains(&"worktree-pointer .git/worktrees/w/commondir".to_owned()),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn what_is_gone_is_listed_and_does_not_block() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, ".git/worktrees/w/modules/lib", PLAIN);
        write_git_dir(p, "nested/.git", PLAIN);
        write(p, "nested/.git/hooks/post-checkout", "#!/bin/sh\n");
        write(p, "extra.cfg", "[user]\n\tname = a\n");
        let including = "[include]\n\tpath = ../extra.cfg\n";
        write(p, ".git/config", including);
        let base = snapshot(p);
        fs::remove_dir_all(p.join(".git/worktrees/w/modules")).expect("remove");
        fs::remove_dir_all(p.join("nested")).expect("remove");
        fs::remove_file(p.join("extra.cfg")).expect("remove");
        let found = findings(Some(&base), &snapshot(p), p);
        assert_eq!(
            kinds(&found),
            [
                "removed .git/worktrees/w/modules/lib/config",
                "removed extra.cfg",
                "removed nested/.git",
                "removed nested/.git/hooks/post-checkout",
            ]
        );
        assert!(!found.iter().any(Finding::is_git_relevant), "{found:?}");
    }

    #[test]
    fn what_a_walk_did_not_reach_is_not_gone() {
        const SUB: &str = ".git/worktrees/w/modules/lib";
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, SUB, PLAIN);
        write(p, &format!("{SUB}/hooks/pre-push"), "#!/bin/sh\n");
        write_git_dir(p, "nested/.git", PLAIN);
        let base = snapshot(p);
        let cut_short = |p: &Path| {
            let now = snapshot_with_limit(p, 2);
            assert!(now.truncated);
            assert!(!now.git_entries.contains_key(&format!("{SUB}/config")));
            kinds(&findings(Some(&base), &now, p))
        };
        assert_eq!(cut_short(p), ["scan-truncated ."], "nothing changed");
        write(p, &format!("{SUB}/config"), WITH_KEY);
        write(p, &format!("{SUB}/hooks/pre-push"), "#!/bin/sh\n# more\n");
        assert_eq!(
            cut_short(p),
            [
                "scan-truncated .".to_owned(),
                format!("changed {SUB}/config"),
                format!("git-config-key:core.fsmonitor {SUB}/config"),
                format!("changed {SUB}/hooks/pre-push"),
            ]
        );
        fs::remove_dir_all(p.join(SUB)).expect("remove");
        assert_eq!(
            cut_short(p),
            [
                "scan-truncated .".to_owned(),
                format!("removed {SUB}/config"),
                format!("removed {SUB}/hooks/pre-push"),
            ]
        );
    }

    #[test]
    fn what_cannot_be_looked_at_any_more_is_changed_and_not_gone() {
        use std::os::unix::fs::PermissionsExt;
        for (closed, line) in [
            ("nested", "changed nested/.git/hooks/post-checkout"),
            (".git/info", "changed .git/info/attributes"),
        ] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, "nested/.git", PLAIN);
            write(p, "nested/.git/hooks/post-checkout", "#!/bin/sh\n");
            write(p, ".git/info/attributes", "*.x text\n");
            let base = snapshot(p);
            let mode = |mode| {
                fs::set_permissions(p.join(closed), fs::Permissions::from_mode(mode))
                    .expect("mode");
            };
            mode(0o000);
            let is_closed = fs::read_dir(p.join(closed)).is_err();
            let [found, _] = blocking(&base, p);
            mode(0o755);
            if is_closed {
                assert!(found.contains(&line.to_owned()), "{closed}: {found:?}");
            }
        }
    }

    /// Old versions of git made HEAD a link to the file of the branch.
    #[test]
    fn a_submodule_whose_head_is_a_link_is_compared_like_any_other() {
        const SUB: &str = ".git/modules/lib";
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, SUB, PLAIN);
        fs::remove_file(p.join(SUB).join("HEAD")).expect("remove");
        std::os::unix::fs::symlink("refs/heads/main", p.join(SUB).join("HEAD")).expect("link");
        let base = snapshot(p);
        assert_eq!(blocking(&base, p)[0], [""; 0]);
        let hook = format!("{SUB}/hooks/post-checkout");
        write(p, &hook, "#!/bin/sh\n");
        assert_eq!(blocking(&base, p)[0], [format!("created {hook}")]);
    }

    /// The config of a submodule checked out in `.git/worktrees/w`, as git writes it.
    const AS_GIT_WRITES: &str = "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\t\
        bare = false\n\tlogallrefupdates = true\n\t\
        worktree = ../../../../../.claude/worktrees/w/lib\n\
        [remote \"origin\"]\n\turl = https://example.invalid/lib.git\n\t\
        fetch = +refs/heads/*:refs/remotes/origin/*\n\
        [branch \"main\"]\n\tremote = origin\n\tmerge = refs/heads/main\n";

    #[test]
    fn a_new_submodule_config_blocks_only_with_a_key_that_runs_a_program() {
        for sub in [".git/worktrees/w/modules/lib", ".git/modules/lib"] {
            let path = format!("{sub}/config");
            let text = AS_GIT_WRITES.replace(
                "../../../../../.claude/worktrees/w/lib",
                if sub.starts_with(".git/modules") {
                    "../../../lib"
                } else {
                    "../../../../../.claude/worktrees/w/lib"
                },
            );
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_git_dir(p, sub, &text);
            let found = findings(Some(&base), &snapshot(p), p);
            assert_eq!(kinds(&found), [""; 0], "{sub}: as git writes it");

            write(p, &path, &format!("# note\n; note\n\n{text}"));
            assert_eq!(blocking(&base, p)[0], [""; 0], "{sub}: with comments");

            write(p, &path, &format!("{text}[core]\n\tfsmonitor = x\n"));
            assert_eq!(
                blocking(&base, p)[0],
                [format!("git-config-key:core.fsmonitor {path}")]
            );
            // The same file later on is compared as before.
            let with = snapshot(p);
            write(p, &path, &text);
            assert_eq!(blocking(&with, p)[0], [format!("changed {path}")]);
        }
    }

    #[test]
    fn a_new_submodule_config_that_is_not_understood_in_full_blocks() {
        const SUB: &str = ".git/worktrees/w/modules/lib";
        let path = format!("{SUB}/config");
        let created = format!("created {path}");
        for more in [
            "\tdescription = a \\\n\tb\n",
            "\tdescription = \"a \\\" b\"\n",
            "\tname value\n",
            "\t1name = value\n",
            "\tna_me = value\n",
            "\t= value\n",
            "[open\n",
            "[open \"quote]\n",
            "[in valid]\n",
            "[]\n",
            "\tname = a\u{b}b\n",
            "\tname = a\rb\n",
            "\tname = a\0b\n",
        ] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_git_dir(p, SUB, &format!("{AS_GIT_WRITES}{more}"));
            assert!(blocking(&base, p)[0].contains(&created), "{more:?}");
        }
        for (what, bytes) in [
            ("a key before any section", b"name = value\n".to_vec()),
            ("not UTF-8", b"[core]\n\tname = \xff\n".to_vec()),
        ] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_git_dir(p, SUB, "");
            fs::write(p.join(&path), bytes).expect("write");
            assert!(blocking(&base, p)[0].contains(&created), "{what}");
        }
        // Not a file that can be read at all.
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        write_git_dir(p, SUB, "");
        fs::remove_file(p.join(&path)).expect("remove");
        std::os::unix::fs::symlink("elsewhere", p.join(&path)).expect("link");
        assert!(blocking(&base, p)[0].contains(&created), "a link");
        // Only `config` is judged by its keys.
        fs::remove_file(p.join(&path)).expect("remove");
        write(p, &format!("{SUB}/config.worktree"), PLAIN);
        assert_eq!(
            blocking(&base, p)[0],
            [format!("created {SUB}/config.worktree")]
        );
    }

    #[test]
    fn strict_mode_scans_submodule_configs() {
        let dir = fixture();
        let p = dir.path();
        let config = ".git/modules/group/lib/config";
        // git writes this pointer to the submodule's own directory itself.
        write_git_dir(
            p,
            ".git/modules/group/lib",
            "[core]\n\tworktree = ../../../../group/lib\n",
        );
        assert!(findings(None, &snapshot(p), p).is_empty());
        for (value, worktree_listed) in [
            ("../../../../group/lib", false),
            ("../../../../../outside", true),
            ("/outside", true),
            // More than a plain path: what git reads from it is not judged here.
            ("../../../../../outside #/../project", true),
        ] {
            write(
                p,
                config,
                &format!("[core]\n\tworktree = {value}\n\tfsmonitor = x\n"),
            );
            let mut want = vec![format!("git-config-key:core.fsmonitor {config}")];
            if worktree_listed {
                want.push(format!("git-config-key:core.worktree {config}"));
            }
            assert_eq!(kinds(&findings(None, &snapshot(p), p)), want, "{value}");
        }
    }

    #[test]
    fn a_commondir_in_a_nested_or_submodule_git_dir_is_a_finding_in_both_modes() {
        for git_dir in [
            "nested/.git",
            ".git/modules/lib",
            ".git/worktrees/w/modules/lib",
        ] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, git_dir, PLAIN);
            // The linked worktree of a submodule has a commondir of its own.
            write(p, &format!("{git_dir}/worktrees/n/commondir"), "../..\n");
            let base = snapshot(p);
            assert!(findings(None, &base, p).is_empty(), "{git_dir}");
            write(p, &format!("{git_dir}/commondir"), "common\n");
            write(p, &format!("{git_dir}/common/config"), WITH_KEY);
            let now = snapshot(p);
            for (baseline, kind) in [(Some(&base), "created"), (None, "worktree-pointer")] {
                let found = findings(baseline, &now, p);
                assert_eq!(
                    kinds(&found),
                    [
                        format!("git-config-key:core.fsmonitor {git_dir}/common/config"),
                        format!("{kind} {git_dir}/commondir"),
                    ]
                );
                assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
            }
        }
    }

    #[test]
    fn the_nested_git_dir_files_are_compared_with_the_baseline() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "nested/.git", PLAIN);
        let base = snapshot(p);
        assert!(findings(Some(&base), &snapshot(p), p).is_empty());
        for (file, text) in [
            ("config.worktree", WITH_KEY),
            ("commondir", "../elsewhere\n"),
            ("hooks/pre-push", "#!/bin/sh\n"),
        ] {
            let path = format!("nested/.git/{file}");
            write(p, &path, text);
            let with = snapshot(p);
            let found = findings(Some(&base), &with, p);
            assert!(
                kinds(&found).contains(&format!("created {path}")),
                "{found:?}"
            );
            assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
            assert_eq!(
                kinds(&found).contains(&format!("git-config-key:core.fsmonitor {path}")),
                file == "config.worktree"
            );
            fs::remove_file(p.join(&path)).expect("remove");
            assert_eq!(
                kinds(&findings(Some(&with), &snapshot(p), p)),
                [format!("removed {path}")]
            );
        }
        // The removal of a nested config alone stays unreported.
        fs::remove_file(p.join("nested/.git/config")).expect("remove");
        assert!(findings(Some(&base), &snapshot(p), p).is_empty());
    }

    #[test]
    fn a_hooks_directory_that_becomes_a_link_is_a_finding() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, ".git/modules/lib", PLAIN);
        let base = snapshot(p);
        fs::remove_dir_all(p.join(".git/modules/lib/hooks")).expect("remove");
        std::os::unix::fs::symlink("elsewhere", p.join(".git/modules/lib/hooks")).expect("link");
        assert_eq!(
            kinds(&findings(Some(&base), &snapshot(p), p)),
            ["created .git/modules/lib/hooks"]
        );
    }

    /// Such a directory gives away no names, but git finds a hook in it.
    #[test]
    fn a_hooks_directory_that_cannot_be_listed_is_a_finding() {
        use std::os::unix::fs::PermissionsExt;
        for (git_dir, hooks) in [
            (".git/modules/lib", ".git/modules/lib/hooks"),
            ("nested/.git", "nested/.git/hooks"),
            (".git", ".git/hooks"),
        ] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, git_dir, PLAIN);
            let base = snapshot(p);
            let mode = |mode| {
                fs::set_permissions(p.join(hooks), fs::Permissions::from_mode(mode)).expect("mode");
            };
            write(p, &format!("{hooks}/pre-push"), "#!/bin/sh\n");
            mode(0o311);
            let listable = fs::read_dir(p.join(hooks)).is_ok();
            let found = kinds(&findings(Some(&base), &snapshot(p), p));
            mode(0o755);
            if !listable {
                assert!(found.contains(&format!("created {hooks}")), "{found:?}");
            }
        }
    }

    #[test]
    fn a_git_entry_that_appears_during_a_run_is_a_finding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path();
        write(p, "README.md", "x\n");
        let base = snapshot(p);
        assert!(findings(Some(&base), &snapshot(p), p).is_empty());
        write_git_dir(p, ".git", WITH_KEY);
        let found = findings(Some(&base), &snapshot(p), p);
        assert!(
            kinds(&found).contains(&"worktree-pointer .git".to_owned()),
            "{found:?}"
        );
        fs::remove_dir_all(p.join(".git")).expect("remove");
        write(p, ".git", "gitdir: elsewhere\n");
        let found = findings(Some(&base), &snapshot(p), p);
        assert_eq!(kinds(&found), ["worktree-pointer .git"]);
        assert!(found.iter().all(Finding::is_git_relevant));
    }

    #[test]
    fn a_project_folder_that_becomes_a_repository_is_a_finding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path();
        write(p, "config", WITH_KEY);
        fs::create_dir(p.join("objects")).expect("objects");
        let base = snapshot(p);
        assert!(findings(None, &base, p).is_empty(), "two ordinary names");
        write(p, "HEAD", "ref: refs/heads/main\n");
        assert!(findings(None, &snapshot(p), p).is_empty(), "three of them");
        fs::create_dir(p.join("refs")).expect("refs");
        let now = snapshot(p);
        for baseline in [Some(&base), None] {
            let found = findings(baseline, &now, p);
            assert_eq!(
                kinds(&found),
                ["nested-git .", "git-config-key:core.fsmonitor config"]
            );
            assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
        }
        // Version 1 did not look for this, so only the keys of the config are listed.
        assert_eq!(
            kinds(&findings(Some(&as_version_1(base.clone())), &now, p)),
            ["git-config-key:core.fsmonitor config"]
        );

        // The other two may lie in the directory a commondir names.
        fs::remove_dir(p.join("refs")).expect("remove");
        fs::remove_dir(p.join("objects")).expect("remove");
        write(p, "commondir", "elsewhere\n");
        assert!(kinds(&findings(Some(&base), &snapshot(p), p)).contains(&"nested-git .".to_owned()));
    }

    #[test]
    fn the_submodule_walk_counts_against_the_budget() {
        let dir = fixture();
        let p = dir.path();
        for i in 0..40 {
            write_git_dir(p, &format!(".git/modules/m{i:02}"), PLAIN);
        }
        assert!(snapshot_with_limit(p, 30).truncated);
        assert!(!snapshot(p).truncated);
    }

    #[test]
    fn an_older_baseline_is_still_compared() {
        let state = tempfile::tempdir().expect("state");
        let dir = fixture();
        let p = dir.path();
        let sub = ".git/modules/lib/config";
        let own = "[core]\n\tworktree = ../../../lib\n";
        write_git_dir(p, ".git/modules/lib", own);
        write(p, ".git/modules/lib/hooks/pre-push", "#!/bin/sh\n");
        write_git_dir(p, "nested/.git", PLAIN);
        write(p, "nested/.git/config.worktree", PLAIN);
        write(p, "nested/.git/hooks/pre-push", "#!/bin/sh\n");
        write(p, ".git/config.worktree", PLAIN);
        write(p, ".git/objects/info/alternates", "/elsewhere\n");
        let old = as_version_1(snapshot(p));
        assert!(!old.git_entries.contains_key(sub));
        assert!(save_baseline_if_absent(state.path(), &old).expect("save"));
        let base = load_baseline(state.path())
            .expect("load")
            .expect("version 1 is readable");
        let now = |p: &Path| kinds(&findings(Some(&base), &snapshot(p), p));
        assert_eq!(now(p), [""; 0], "an unchanged checkout");

        write(p, ".git/config", "[core]\n\tbare = true\n");
        assert_eq!(now(p), ["changed .git/config"]);
        write(p, ".git/config", "[core]\n\tbare = false\n");

        write(p, sub, &format!("{own}\tfsmonitor = x\n"));
        assert_eq!(now(p), [format!("git-config-key:core.fsmonitor {sub}")]);
        write(p, sub, own);

        write(p, ".git/modules/lib/commondir", "../elsewhere\n");
        assert_eq!(now(p), ["created .git/modules/lib/commondir"]);
        fs::remove_file(p.join(".git/modules/lib/commondir")).expect("remove");

        // Any other version is no baseline.
        let mut other = old.clone();
        other.version = Snapshot::VERSION + 1;
        let state = tempfile::tempdir().expect("state");
        assert!(save_baseline_if_absent(state.path(), &other).expect("save"));
        assert_eq!(load_baseline(state.path()).expect("load"), None);
    }

    /// Only Linux lets a file name hold any bytes.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_directory_name_that_is_not_utf8_is_walked() {
        use std::os::unix::ffi::OsStrExt;
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        // Two names with one lossy text.
        for byte in [0xfe, 0xff] {
            let repo = p.join(std::ffi::OsStr::from_bytes(&[b'x', byte]));
            fs::create_dir_all(repo.join(".git")).expect("dirs");
            fs::write(repo.join(".git/config"), WITH_KEY).expect("config");
        }
        let now = snapshot(p);
        let nested: Vec<&String> = now
            .git_entries
            .keys()
            .filter(|key| key.ends_with("/.git"))
            .filter(|key| key.starts_with('x'))
            .collect();
        assert_eq!(nested.len(), 2, "{nested:?}");
        for key in nested {
            assert!(key_path(p, key).is_dir(), "{key:?} leads back to the path");
        }

        let config = "git-config-key:core.fsmonitor x\u{fffd}/.git/config";
        assert_eq!(kinds(&findings(None, &now, p)), [config, config]);
        let lines = kinds(&findings(Some(&base), &now, p));
        for line in [
            "nested-git x\u{fffd}/.git",
            "created x\u{fffd}/.git/config",
            config,
        ] {
            assert_eq!(lines.iter().filter(|l| *l == line).count(), 2, "{lines:?}");
        }

        // Version 1 did not walk these; what is in them is read as in strict mode.
        let old = as_version_1(base);
        assert_eq!(kinds(&findings(Some(&old), &now, p)), [config, config]);
    }

    /// Version 1 wrote the lossy text of such a name, and the files are still the same.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_older_baseline_with_a_name_that_is_not_utf8_is_still_compared() {
        use std::os::unix::ffi::OsStrExt;
        let dir = fixture();
        let p = dir.path();
        let hook = p
            .join(".git/hooks")
            .join(std::ffi::OsStr::from_bytes(b"x\xff"));
        fs::write(&hook, "one\n").expect("hook");
        let mut old = as_version_1(snapshot(p));
        old.files = lossy_keys(&old.files);
        assert!(findings(Some(&old), &snapshot(p), p).is_empty());
        fs::write(&hook, "two\n").expect("hook");
        assert_eq!(
            kinds(&findings(Some(&old), &snapshot(p), p)),
            ["changed .git/hooks/x\u{fffd}"]
        );
    }

    #[test]
    fn a_finding_line_shows_no_invisible_characters() {
        let finding = |path: &str, kind| Finding {
            path: path.to_owned(),
            kind,
        };
        assert_eq!(
            finding("a\u{202e}b\u{200b}c\nd", FindingKind::Changed).render(),
            "changed aU+202EbU+200Bc\u{b7}d"
        );
        assert_eq!(
            finding(
                ".git/config",
                FindingKind::GitConfigKey("alias.a\u{202e}\u{200b}".to_owned())
            )
            .render(),
            "git-config-key:alias.aU+202EU+200B .git/config"
        );
    }
}
