//! What a run left changed in a checkout or clone that other tools would act on.
//!
//! A driver run writes in the user's checkout, a one-off run and a conflict resolver in a
//! clone. Each can leave a `core.fsmonitor`, a hook, a filter or a worktree pointer there,
//! which git would act on. This module finds that **without running anything**: every fact
//! comes from a file read (a `symlink_metadata` call, the bytes of a regular file, a text
//! parse of a git config). It starts no process and imports nothing from `super::process`;
//! `tests/spawn_seam_guard.rs` keeps that true.
//!
//! Every folder a walk enters is asked whether git would take it for a git directory
//! ([`plain::is_git_directory`]), whatever its name and at any depth. Each one that is, the
//! project's own and those of its linked worktrees and submodules included, is walked and
//! judged by one rule: what is new or changed in it is a finding unless it is plain data (see
//! [`plain`]). Nothing a walk meets ends it: not a link, not a file of an unexpected type,
//! not an entry that cannot be read. Links in and above a git directory are recorded by their
//! target and never walked through. A git config that is a link is also recorded by its
//! content, because git reads it.
//!
//! A repository that belongs to the project is known by its recorded entries, which are the
//! same as in the baseline. Without a baseline its age is not asked for: its config is
//! searched for keys that run a program, and its pointers have to lead where they belong.
//!
//! Files are never reverted, deleted or rewritten here. The callers list the findings and go
//! on. Those git could act on ([`Finding::is_git_relevant`]) decide three things: whether the
//! git in the checkout gets a transport during a push, which hooks of the project start at a
//! landing ([`across_runs`]), and whether a clone may be deleted without being asked for.
//! An entry that leads git out of the repository is a question of its own, which does stop a
//! push or a landing: [`super::own_git`].
//!
//! The budgeted walks visit directory entries in file-name order, so a snapshot of
//! one tree is the same on every file system, truncated or not (see
//! [`MAX_WALK_ENTRIES`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::launcher::sandbox::GUARD_RO_REL;
use crate::text::render_for_terminal;

pub(crate) mod across_runs;
pub(crate) mod plain;

use plain::{has_a_place, is_git_directory, Kind};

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

/// The key of the project's own folder when git would take it for a git directory
/// ([`is_git_directory`]).
///
/// It is walked and judged like any other one, as far as its entries have a place in a git
/// directory ([`has_a_place`]). Everything else in it is the project itself and belongs to
/// the walk of the checkout.
const PROJECT_AS_REPOSITORY: &str = ".";

/// The entry a finding about the entry limits of the walks belongs to. No path is written
/// like this (see [`path_key`]).
const SCAN: &str = "\0scan";

/// What stands in front of the name of a config that git reads although no entry of the
/// snapshot is about it, see [`standing_configs`].
const STANDING: &str = "\0config:";

/// The project's own hooks.
const HOOKS: &str = ".git/hooks";

/// Directories whose regular files are each hashed (D-21).
pub const TRACKED_DIRS: &[&str] = &[
    ".git/hooks",
    ".claude/hooks",
    ".claude/agents",
    ".claude/commands",
    ".claude/skills",
];

/// Names of folders for what a build or a package manager makes. They are walked like every
/// other folder, but last and with a budget of their own, so that a large one never keeps the
/// project's own files from being walked. The names decide nothing else.
pub const BUILD_DIR_NAMES: &[&str] = &["target", "node_modules", ".venv", "venv", "__pycache__"];

/// The most directory entries one walk visits before it gives up and reports a
/// truncation (a flood of files must not hide a plant silently). One million
/// `[inferred — audit]`: large monorepos (`vendor`, `dist`, data directories) stay
/// under it, and a walk of that size costs a few seconds.
///
/// Entries are visited in name order, and a directory holding more entries than the
/// budget has left truncates the walk whole, before any of its entries is recorded.
/// A truncated snapshot is therefore a function of the tree, never of the order the
/// file system lists a directory in, and a flood directory cannot make the push step
/// hold more than `MAX_WALK_ENTRIES + 1` listing entries.
///
/// The walk of the checkout, the walk of its git directories and the walk of the folders in
/// [`BUILD_DIR_NAMES`], with the git directories in them, have this budget each.
pub const MAX_WALK_ENTRIES: usize = 1_000_000;

/// The largest git config file that is parsed.
pub const MAX_CONFIG_BYTES: u64 = 1_048_576;

/// The most findings [`render_bounded`] lists.
pub const MAX_RECORDED: usize = 20;

/// The most links git follows to one place.
const MAX_LINKS: usize = 40;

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
    /// Anything else (a socket, a device, a file or a directory that cannot be read).
    Other,
}

/// Whose git directory it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Owner {
    /// The project's own, `.git`.
    Project,
    /// That of any other repository in the project: a folder of any name that
    /// [`is_git_directory`] takes for one, and every folder named `.git`.
    Nested,
    /// That of a submodule, in a `modules` folder of another git directory.
    Submodule,
    /// That of a linked worktree, in the `worktrees` folder of a repository.
    Worktree,
}

impl Owner {
    fn kind(self) -> Kind {
        match self {
            Owner::Worktree => Kind::Worktree,
            Owner::Project | Owner::Nested | Owner::Submodule => Kind::Repository,
        }
    }
}

/// One git directory the walk found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct GitDir {
    owner: Owner,
    /// Where the project's own one lies in the checkout when `.git` is a pointer file or a
    /// link. A key as well. The key of any other one is its place.
    at: Option<String>,
}

impl GitDir {
    fn nested() -> GitDir {
        GitDir {
            owner: Owner::Nested,
            at: None,
        }
    }
}

/// A place in a git directory: the key of the directory, the directory, and the path in it.
struct InGitDir<'a> {
    key: &'a str,
    owner: Owner,
    at: Option<&'a str>,
    inside: &'a str,
}

/// Everything the guard looks at, as of one moment. The paths are keys as
/// [`path_key`] writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    /// [`TRACKED_FILES`], the files below [`TRACKED_DIRS`] and those in a folder that
    /// `core.hooksPath` names, by relative path.
    pub files: BTreeMap<String, Entry>,
    /// `.git` entries, everything in the git directories that is not plain data, included
    /// config files and folders of the checkout that cannot be listed, by relative path.
    pub git_entries: BTreeMap<String, Entry>,
    /// Every git directory that was walked.
    #[serde(default)]
    git_dirs: BTreeMap<String, GitDir>,
    /// A walk hit its entry limit: the snapshot is incomplete.
    pub truncated: bool,
    /// The walk of the git directories did.
    #[serde(default)]
    git_truncated: bool,
    /// The walk of the checkout did.
    #[serde(default)]
    checkout_truncated: bool,
    /// The walk of the [`BUILD_DIR_NAMES`] did.
    #[serde(default)]
    build_truncated: bool,
    /// Every folder was asked whether it is a git directory, and the [`BUILD_DIR_NAMES`] were
    /// walked. What an older baseline did not look at: [`Judge::was_looked_at`].
    #[serde(default)]
    every_folder: bool,
    /// The git configs that are links, by the key of their entry, with the keys of what was
    /// recorded because of their content: the file the link leads to and what that includes.
    /// An older baseline has none.
    #[serde(default)]
    linked: BTreeMap<String, BTreeSet<String>>,
    /// The [`standing_configs`] that are no finding while they say what they said then, with
    /// the digest of that ([`config_digest`]). The baseline of a driver run has those from its
    /// launch, the project's normal state also those the owner accepted ([`across_runs`]).
    /// [`snapshot`] fills in none.
    #[serde(default)]
    accepted: BTreeMap<String, String>,
}

impl Snapshot {
    /// The format written now. Version 1 recorded less, see [`recorded_by_version_1`].
    const VERSION: u32 = 3;

    fn new() -> Snapshot {
        Snapshot {
            version: Self::VERSION,
            files: BTreeMap::new(),
            git_entries: BTreeMap::new(),
            git_dirs: BTreeMap::new(),
            truncated: false,
            git_truncated: false,
            checkout_truncated: false,
            build_truncated: false,
            every_folder: true,
            linked: BTreeMap::new(),
            accepted: BTreeMap::new(),
        }
    }

    /// Whether the walk of the git directories, that of the checkout and that of the build
    /// folders stopped early. Version 1 had one limit for the first two, and nothing is known
    /// of the third before the snapshot covered [`Self::every_folder`].
    fn cuts(&self) -> [bool; 3] {
        let [git, checkout] = match self.version {
            1 => [self.truncated; 2],
            _ => [self.git_truncated, self.checkout_truncated],
        };
        [git, checkout, self.build_truncated || !self.every_folder]
    }

    /// The keys of a snapshot that does not cover [`Self::every_folder`], as they are now: a
    /// git directory that a `.git` leads to is named by its place and not by that `.git`.
    /// `keys` are renamed as well.
    fn named_by_place(mut self, keys: &mut BTreeSet<String>) -> Snapshot {
        if self.every_folder {
            return self;
        }
        let old = self.clone();
        let renamed = |key: &str| {
            let place = old.in_git_dir(key).filter(|place| place.key != ".git")?;
            let is_the_pointer = place.inside.is_empty()
                && matches!(old.entry(key), Some(Entry::File(_) | Entry::Symlink(_)));
            let at = place.at.filter(|_| !is_the_pointer)?;
            Some(match place.inside {
                "" => at.to_owned(),
                inside => format!("{at}/{inside}"),
            })
        };
        let name = |key: String| renamed(&key).unwrap_or(key);
        *keys = std::mem::take(keys).into_iter().map(name).collect();
        self.git_entries = self
            .git_entries
            .into_iter()
            .map(|(key, entry)| (name(key), entry))
            .collect();
        self.linked = self
            .linked
            .into_iter()
            .map(|(key, led_to)| (name(key), led_to))
            .collect();
        for dir in self.git_dirs.values() {
            if let (Owner::Nested, Some(at)) = (dir.owner, &dir.at) {
                self.git_entries.insert(at.clone(), Entry::Dir);
            }
        }
        let by_place = |(key, dir): (String, GitDir)| match dir.at {
            Some(at) if key != ".git" => (at, GitDir { at: None, ..dir }),
            _ => (key, dir),
        };
        self.git_dirs = self.git_dirs.into_iter().map(by_place).collect();
        self
    }

    fn entry(&self, key: &str) -> Option<&Entry> {
        self.git_entries.get(key).or_else(|| self.files.get(key))
    }

    /// The innermost git directory `key` lies in, or is.
    fn in_git_dir<'a>(&'a self, key: &'a str) -> Option<InGitDir<'a>> {
        let mut end = key.len();
        loop {
            if let Some((dir, found)) = self.git_dirs.get_key_value(&key[..end]) {
                return Some(InGitDir {
                    key: dir,
                    owner: found.owner,
                    at: found.at.as_deref(),
                    inside: key[end..].trim_start_matches('/'),
                });
            }
            let Some(above) = key[..end].rfind('/') else {
                return self.in_the_project_s_folder(key);
            };
            end = above;
        }
    }

    /// The place of `key` in the project's folder when that is a git directory itself, see
    /// [`PROJECT_AS_REPOSITORY`].
    fn in_the_project_s_folder<'a>(&'a self, key: &'a str) -> Option<InGitDir<'a>> {
        let (dir, found) = self.git_dirs.get_key_value(PROJECT_AS_REPOSITORY)?;
        let first = key.split('/').next().unwrap_or(key);
        has_a_place(first).then_some(InGitDir {
            key: dir,
            owner: found.owner,
            at: None,
            inside: key,
        })
    }

    /// The place of the folder `key` in the git directory around it.
    fn around<'a>(&'a self, key: &'a str) -> Option<InGitDir<'a>> {
        match key.rsplit_once('/') {
            Some((above, _)) => self.in_git_dir(above).map(|place| InGitDir {
                inside: match place.key {
                    PROJECT_AS_REPOSITORY => key,
                    dir => key[dir.len()..].trim_start_matches('/'),
                },
                ..place
            }),
            None if key == PROJECT_AS_REPOSITORY => None,
            None => self.in_the_project_s_folder(key),
        }
    }

    /// The recorded entries of both maps.
    fn entries(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.git_entries.iter().chain(&self.files)
    }

    /// The path `key` names, through the pointer file a `.git` may be.
    fn path_of(&self, project: &Path, key: &str) -> PathBuf {
        match self.in_git_dir(key) {
            Some(InGitDir {
                at: Some(at),
                inside,
                ..
            }) => key_path(&key_path(project, at), inside),
            _ => key_path(project, key),
        }
    }

    /// The walk with this budget stops here.
    fn cut(&mut self, budget: &Budget) {
        self.truncated = true;
        *self.cut_of(budget.walk) = true;
    }

    /// Whether this walk stopped early.
    fn cut_of(&mut self, walk: Walk) -> &mut bool {
        match walk {
            Walk::GitDirs => &mut self.git_truncated,
            Walk::Checkout => &mut self.checkout_truncated,
            Walk::BuildFolders => &mut self.build_truncated,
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
    /// A folder of the checkout that can no longer be listed: a git directory in it would
    /// not be seen.
    Unreadable,
    /// A git config key that runs a program (`core.fsmonitor`, `alias.x`, ...), or one that
    /// is not known to be harmless in the config of a new submodule or worktree.
    GitConfigKey(String),
    ScanTruncated,
    /// The same walk hit its entry limit now and for the run's baseline: the checkout is
    /// simply larger than the walk, as it was at launch. Listed so the incomplete coverage
    /// stays visible, but it is no change of the run's and not git-relevant.
    ScanIncomplete,
}

/// One thing the guard found. There is nowhere to put file content.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// The path as [`path_key`] writes it; [`Finding::render`] shows it.
    pub path: String,
    pub kind: FindingKind,
    /// Whether the path lies in a git directory, by the snapshot it came from.
    in_git_dir: bool,
}

impl Finding {
    /// Whether git could act on this finding: anything that can make a git in the checkout run
    /// something, or that hides that it could. What is only gone can do neither. The module's
    /// doc says what depends on it.
    pub fn is_git_relevant(&self) -> bool {
        match &self.kind {
            FindingKind::NestedGit
            | FindingKind::WorktreePointer
            | FindingKind::Unreadable
            | FindingKind::GitConfigKey(_)
            | FindingKind::ScanTruncated => true,
            FindingKind::ScanIncomplete | FindingKind::Removed => false,
            FindingKind::Changed | FindingKind::Created => {
                self.in_git_dir || self.path == ".gitattributes"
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
            FindingKind::Unreadable => format!("unreadable {path}"),
            FindingKind::GitConfigKey(key) => {
                format!("git-config-key:{} {path}", render_for_terminal(key))
            }
            FindingKind::ScanTruncated => "scan-truncated .".to_owned(),
            FindingKind::ScanIncomplete => "scan-incomplete .".to_owned(),
        }
    }
}

/// A finding and the entry it came from: the key of the entry that changed, also when the
/// finding is about a key in that config or in a file it includes, [`SCAN`], or a config
/// after [`STANDING`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    finding: Finding,
    entry: String,
}

// ---------------------------------------------------------------- snapshot

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Open the regular file `path`. When it has become something else, a pipe for example, the
/// open does not wait and the answer is an error.
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let flags = rustix::fs::OFlags::NONBLOCK.bits();
    let flags = i32::try_from(flags).map_err(io::Error::other)?;
    let file = File::options().read(true).custom_flags(flags).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// The sha256 of at most [`MAX_HASH_BYTES`] of `path`.
fn hash_file(path: &Path) -> io::Result<String> {
    let file = open_regular(path)?;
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

/// Whether an error says that there is nothing at a path.
pub(super) fn is_absence(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// What `path` is, without following a symlink. Only what is not there is
/// [`Entry::Absent`]; what cannot be looked at is [`Entry::Other`].
fn entry_of(path: &Path) -> Entry {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if is_absence(&e) => return Entry::Absent,
        Err(_) => return Entry::Other,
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

/// The walks, each with a limit of its own.
#[derive(Clone, Copy)]
enum Walk {
    GitDirs,
    Checkout,
    BuildFolders,
}

/// A count of the directory entries visited by one walk.
struct Budget {
    walk: Walk,
    used: usize,
    limit: usize,
}

impl Budget {
    fn new(walk: Walk, limit: usize) -> Budget {
        Budget {
            walk,
            used: 0,
            limit,
        }
    }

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
    /// The directory could not be read, or not in full.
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
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => return Listing::Entries(Vec::new()),
        Err(_) => return Listing::Unreadable,
    };
    let room = budget.room();
    let Ok(mut entries) = read
        .take(room.saturating_add(1))
        .collect::<io::Result<Vec<fs::DirEntry>>>()
    else {
        return Listing::Unreadable;
    };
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
pub(crate) fn path_key(path: &Path) -> String {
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
pub(super) fn key_path(project: &Path, key: &str) -> PathBuf {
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
pub(super) fn lossy_key(key: &str) -> String {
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

/// Every link on the way to what `path`, which is absolute, leads to, and at last that place
/// itself. No link is in the folders above any of them.
pub(crate) fn way_to(path: &Path) -> Vec<PathBuf> {
    let mut way = Vec::new();
    let mut at = PathBuf::from("/");
    let mut rest: VecDeque<OsString> = parts(path);
    while let Some(part) = rest.pop_front() {
        match part.as_bytes() {
            b"/" => at = PathBuf::from("/"),
            b"." => {}
            b".." => {
                at.pop();
            }
            _ => {
                at.push(&part);
                let Ok(target) = fs::read_link(&at) else {
                    continue;
                };
                way.push(at.clone());
                if way.len() > MAX_LINKS {
                    return way;
                }
                at.pop();
                let mut target = parts(&target);
                target.append(&mut rest);
                rest = target;
            }
        }
    }
    way.push(at);
    way
}

fn parts(path: &Path) -> VecDeque<OsString> {
    path.components()
        .map(Component::as_os_str)
        .map(OsStr::to_owned)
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
/// Of the project's own hooks, samples are left out and folders are recorded too, also as
/// git directories when they are. Below the other `rel`s a git directory is left to the
/// walk of the checkout.
///
/// Pre-order by file name; a directory that does not fit the remaining budget
/// truncates the walk whole (see [`MAX_WALK_ENTRIES`]).
fn walk_tracked_dir(project: &Path, rel: &str, budget: &mut Budget, snap: &mut Snapshot) {
    let top = snap.path_of(project, rel);
    let is_hooks = rel == HOOKS;
    // Relative to `rel`.
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        let key = |dir: &Path| path_key(&Path::new(rel).join(dir));
        let path = top.join(&dir);
        match is_git_directory(&path) {
            Ok(false) => {}
            Ok(true) if is_hooks => {
                snap.git_dirs.insert(key(&dir), GitDir::nested());
            }
            Ok(true) => continue,
            Err(_) => {
                snap.files.insert(key(&dir), Entry::Other);
            }
        }
        let entries = match list_dir_bounded(&path, budget) {
            Listing::Unreadable => {
                if fs::metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                    snap.files.insert(key(&dir), Entry::Other);
                }
                continue;
            }
            Listing::OverBudget => return snap.cut(budget),
            Listing::Entries(entries) => entries,
        };
        let mut subdirs = Vec::new();
        for ent in entries {
            if !budget.take() {
                return snap.cut(budget);
            }
            let child = dir.join(ent.file_name());
            let Ok(kind) = ent.file_type() else {
                snap.files.insert(key(&child), Entry::Other);
                continue;
            };
            if is_hooks {
                let inside = Path::new("hooks").join(&child);
                if plain::is_plain_entry(Kind::Repository, &inside, kind, &ent.path()) {
                    continue;
                }
            }
            if !kind.is_dir() || is_hooks {
                snap.files.insert(key(&child), entry_of(&ent.path()));
            }
            if kind.is_dir() && (is_hooks || ent.file_name() != ".git") {
                subdirs.push(child);
            }
        }
        // Reverse name order, so the stack pops the subdirectories ascending.
        stack.extend(subdirs.into_iter().rev());
    }
}

/// What a folder below a git directory is a part of.
enum Within {
    /// The git directory, at this path in it.
    GitDir(Owner, PathBuf),
    /// A `modules` folder (`true`), or a folder in one that is not known to be a git
    /// directory (`false`): the name of a submodule can contain slashes.
    Modules(bool),
    /// The `worktrees` folder.
    Worktrees,
    /// Something that is not on the list of plain data.
    Unknown,
}

/// A folder the walk of the git directories has yet to list.
struct Folder {
    key: PathBuf,
    /// Its place in the checkout, another one than `key` when the project's own `.git` is a
    /// pointer file or a link.
    at: PathBuf,
    within: Within,
}

impl Folder {
    fn git_dir(key: PathBuf, at: PathBuf, owner: Owner) -> Folder {
        Folder {
            key,
            at,
            within: Within::GitDir(owner, PathBuf::new()),
        }
    }
}

/// Enter the git directory `key`, which lies at `at`, in the list.
fn register_git_dir(project: &Path, key: &Path, at: &Path, owner: Owner, snap: &mut Snapshot) {
    let name = git_dir_key(key);
    let has = |name: &str| fs::symlink_metadata(project.join(at).join(name)).is_ok();
    if owner == Owner::Worktree && has("HEAD") && !has("commondir") {
        // git takes everything, its config included, from this directory alone.
        snap.git_entries.insert(name.clone(), Entry::Dir);
    }
    let at = (key != at).then(|| path_key(at));
    snap.git_dirs.insert(name, GitDir { owner, at });
}

/// The key of the git directory at `path`, which is empty for the project's own folder.
fn git_dir_key(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        PROJECT_AS_REPOSITORY.to_owned()
    } else {
        path_key(path)
    }
}

/// Record everything in the git directory `top` that is not plain data, and in the git
/// directories below it, except in `own`, the project's.
///
/// Plain data is passed over, and entered when it is a folder. Everything else is recorded:
/// a folder is entered all the same and everything in it recorded, a link is never
/// followed, and a folder that cannot be listed is recorded itself.
///
/// Every folder is asked whether it is a git directory ([`is_git_directory`]). In a `modules`
/// folder it is a submodule's then, and any other folder there is a part of a name. One in
/// another place for plain data is recorded and walked as a git directory. One in a folder
/// that is recorded with everything in it anyway is entered in the list of git directories,
/// so that its config is read as one.
///
/// Of the project's own folder only the entries that have a place in a git directory are
/// looked at, see [`PROJECT_AS_REPOSITORY`].
///
/// Pre-order by file name; a directory that does not fit the remaining budget
/// truncates the walk whole (see [`MAX_WALK_ENTRIES`]).
fn walk_git_dir(
    project: &Path,
    own: Option<&Path>,
    top: Folder,
    budget: &mut Budget,
    snap: &mut Snapshot,
) {
    if let Within::GitDir(owner, _) = top.within {
        register_git_dir(project, &top.key, &top.at, owner, snap);
    }
    if *snap.cut_of(budget.walk) {
        return;
    }
    let mut stack = vec![top];
    while let Some(Folder { key, at, within }) = stack.pop() {
        let path = project.join(&at);
        let is_top = matches!(&within, Within::GitDir(_, inside) if inside.as_os_str().is_empty());
        let mut within = within;
        if !is_top {
            match is_git_directory(&path) {
                Ok(false) => {}
                Ok(true) => {
                    let owner = match within {
                        Within::Modules(false) => Owner::Submodule,
                        _ => Owner::Nested,
                    };
                    register_git_dir(project, &key, &at, owner, snap);
                    if owner == Owner::Nested {
                        snap.git_entries.insert(path_key(&key), Entry::Dir);
                    }
                    if matches!(within, Within::Modules(false) | Within::GitDir(..)) {
                        within = Within::GitDir(owner, PathBuf::new());
                    }
                }
                Err(_) => {
                    snap.git_entries.insert(path_key(&key), Entry::Other);
                }
            }
        }
        let is_project = key.as_os_str().is_empty();
        let entries = match list_dir_bounded(&path, budget) {
            Listing::Unreadable => {
                snap.git_entries.insert(git_dir_key(&key), Entry::Other);
                continue;
            }
            Listing::OverBudget => return snap.cut(budget),
            Listing::Entries(entries) => entries,
        };
        let mut folders = Vec::new();
        for ent in entries {
            if !budget.take() {
                return snap.cut(budget);
            }
            let name = ent.file_name();
            if is_project && !name.to_str().is_some_and(has_a_place) {
                continue;
            }
            let child = key.join(&name);
            let Ok(is) = ent.file_type() else {
                snap.git_entries.insert(path_key(&child), Entry::Other);
                continue;
            };
            if is.is_dir() && own == Some(&*at.join(&name)) {
                continue;
            }
            let next = match &within {
                Within::Modules(_) if is.is_dir() => Some(Within::Modules(false)),
                Within::Worktrees if is.is_dir() => {
                    let git_dir = Folder::git_dir(child, at.join(&name), Owner::Worktree);
                    register_git_dir(project, &git_dir.key, &git_dir.at, Owner::Worktree, snap);
                    folders.push(git_dir);
                    continue;
                }
                Within::Modules(_) | Within::Worktrees | Within::Unknown => None,
                Within::GitDir(owner, inside) => {
                    let inside = inside.join(&name);
                    let is_plain = plain::is_plain_entry(owner.kind(), &inside, is, &ent.path());
                    match inside.to_str() {
                        // Recorded with the tracked files and folders.
                        Some("hooks") if *owner == Owner::Project && is.is_dir() => continue,
                        Some("config" | "info/attributes")
                            if *owner == Owner::Project && !is.is_dir() =>
                        {
                            continue
                        }
                        _ if is_plain && !is.is_dir() => continue,
                        Some("modules") if is_plain => Some(Within::Modules(true)),
                        Some("worktrees") if is_plain => Some(Within::Worktrees),
                        _ if is_plain => Some(Within::GitDir(*owner, inside)),
                        _ => None,
                    }
                }
            };
            if next.is_none() {
                snap.git_entries
                    .insert(path_key(&child), entry_of(&ent.path()));
            }
            if is.is_dir() {
                folders.push(Folder {
                    at: at.join(&name),
                    key: child,
                    within: next.unwrap_or(Within::Unknown),
                });
            }
        }
        // Reverse name order, so the stack pops the folders ascending.
        stack.extend(folders.into_iter().rev());
    }
}

/// Walk the checkout: record every `.git` entry below its top, and hand every folder that is
/// a git directory ([`is_git_directory`], and every folder named `.git`) to [`walk_git_dir`],
/// where its key is its place. What lies in it is not walked as a part of the checkout as
/// well. Never through a symlink, and never into `own`, the project's git directory. A folder
/// that cannot be listed, or not be asked, is recorded itself.
///
/// A `.git` that is a link or a pointer file is only recorded: the git directory it leads to
/// is met at its place when it lies in the checkout.
///
/// The [`BUILD_DIR_NAMES`] come last, in a walk of their own that also counts what is in the
/// git directories it meets.
fn walk_checkout(
    project: &Path,
    own: Option<&Path>,
    budget: &mut Budget,
    git_budget: &mut Budget,
    build_budget: &mut Budget,
    snap: &mut Snapshot,
) {
    let mut last = Vec::new();
    let top = vec![PathBuf::new()];
    walk_folders(
        project,
        own,
        top,
        budget,
        Some((git_budget, &mut last)),
        snap,
    );
    walk_folders(project, own, last, build_budget, None, snap);
}

/// One walk of [`walk_checkout`], from the folders `stack`, the last one first. `apart` are the
/// budget for the git directories it meets and the list for the build folders it leaves out;
/// without it they are part of this walk.
///
/// Pre-order by file name; a directory that does not fit the remaining budget
/// truncates the walk whole (see [`MAX_WALK_ENTRIES`]).
fn walk_folders(
    project: &Path,
    own: Option<&Path>,
    mut stack: Vec<PathBuf>,
    budget: &mut Budget,
    mut apart: Option<(&mut Budget, &mut Vec<PathBuf>)>,
    snap: &mut Snapshot,
) {
    let is_repository = snap.git_dirs.contains_key(PROJECT_AS_REPOSITORY);
    while let Some(dir) = stack.pop() {
        let is_top = dir.as_os_str().is_empty();
        let path = project.join(&dir);
        let is_git_dir = !is_top
            && is_git_directory(&path).unwrap_or_else(|_| {
                snap.git_entries.insert(path_key(&dir), Entry::Other);
                false
            });
        if is_git_dir || dir.file_name().is_some_and(|name| name == ".git") {
            snap.git_entries.insert(path_key(&dir), Entry::Dir);
            let top = Folder::git_dir(dir.clone(), dir, Owner::Nested);
            let budget = match &mut apart {
                Some((git_budget, _)) => git_budget,
                None => &mut *budget,
            };
            walk_git_dir(project, own, top, budget, snap);
            continue;
        }
        let entries = match list_dir_bounded(&path, budget) {
            Listing::Unreadable if is_top => return snap.cut(budget),
            Listing::Unreadable => {
                snap.git_entries.insert(path_key(&dir), Entry::Other);
                continue;
            }
            Listing::OverBudget => return snap.cut(budget),
            Listing::Entries(entries) => entries,
        };
        let mut subdirs = Vec::new();
        for ent in entries {
            if !budget.take() {
                return snap.cut(budget);
            }
            let name = ent.file_name();
            let child = dir.join(&name);
            // Walked before, as the project's own or with its folder.
            if is_top && (name == ".git" || (is_repository && has_a_place(&path_key(&child)))) {
                continue;
            }
            let Ok(kind) = ent.file_type() else {
                snap.git_entries.insert(path_key(&child), Entry::Other);
                continue;
            };
            let is_own = kind.is_dir() && own == Some(&*child);
            if name == ".git" && (!kind.is_dir() || is_own) {
                snap.git_entries
                    .insert(path_key(&child), entry_of(&ent.path()));
            }
            if !kind.is_dir() || is_own {
                continue;
            }
            match &mut apart {
                Some((_, last)) if is_build_folder(&name.to_string_lossy()) => last.push(child),
                _ => subdirs.push(child),
            }
        }
        // Reverse name order, so the stack pops the subdirectories ascending.
        stack.extend(subdirs.into_iter().rev());
    }
}

fn is_build_folder(name: &str) -> bool {
    BUILD_DIR_NAMES.contains(&name)
}

/// The git directories of `snap` by their path with every link resolved.
fn real_git_dirs<'a>(project: &Path, snap: &'a Snapshot) -> BTreeMap<PathBuf, &'a str> {
    snap.git_dirs
        .keys()
        .filter_map(|key| {
            let path = fs::canonicalize(snap.path_of(project, key)).ok()?;
            Some((path, key.as_str()))
        })
        .collect()
}

/// The folders with a `.git` that is a pointer file or a link into the checkout, by the path
/// of what it leads to. The project's own folder is not among them.
fn pointers(checkout: &Checkout, snap: &Snapshot) -> BTreeMap<PathBuf, Vec<PathBuf>> {
    let mut all: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for (key, entry) in &snap.git_entries {
        if !is_gitfile_place(key) || !matches!(entry, Entry::File(_) | Entry::Symlink(_)) {
            continue;
        }
        let pointer = key_path(Path::new(""), key);
        if let Some(at) = checkout.git_dir_behind(&pointer) {
            let folder = checkout.root.join(pointer.parent().unwrap_or(&pointer));
            all.entry(checkout.root.join(at)).or_default().push(folder);
        }
    }
    all
}

/// The checkout and its path with every link resolved.
struct Checkout<'a> {
    project: &'a Path,
    root: PathBuf,
}

impl<'a> Checkout<'a> {
    fn new(project: &'a Path) -> Checkout<'a> {
        Checkout {
            project,
            root: fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf()),
        }
    }

    /// Where the project's own git directory lies in the checkout, or `None` when it lies
    /// outside.
    fn own_git_dir(&self) -> Option<PathBuf> {
        let git = Path::new(".git");
        match entry_of(&self.project.join(git)) {
            Entry::Dir => Some(git.to_path_buf()),
            Entry::File(_) | Entry::Symlink(_) => self.git_dir_behind(git),
            Entry::Absent | Entry::Other => None,
        }
    }

    /// The directory below the checkout that the link or pointer file `pointer` leads to,
    /// relative to the checkout.
    fn git_dir_behind(&self, pointer: &Path) -> Option<PathBuf> {
        let path = self.project.join(pointer);
        let target = match entry_of(&path) {
            Entry::File(_) => gitfile_path(&path)?,
            Entry::Symlink(_) => path,
            Entry::Absent | Entry::Dir | Entry::Other => return None,
        };
        let target = fs::canonicalize(target).ok()?;
        let at = target.strip_prefix(&self.root).ok()?;
        (target.is_dir() && !at.as_os_str().is_empty()).then(|| at.to_path_buf())
    }

    /// The path `text` leads to from the folder `from`, when no part of it below the
    /// project is a link and it stays in the project. What it names need not exist.
    fn without_links(&self, from: &Path, text: &Path) -> Option<PathBuf> {
        let (mut path, rest) = if text.is_absolute() {
            let above: Vec<&Path> = text.ancestors().collect();
            let is_root = |path: &&&Path| fs::canonicalize(path).is_ok_and(|p| p == self.root);
            let top = above.iter().rev().find(is_root)?;
            (self.root.clone(), text.strip_prefix(top).ok()?)
        } else {
            (fs::canonicalize(from).ok()?, text)
        };
        let mut is_gone = false;
        for part in rest.components() {
            match part {
                Component::CurDir => {}
                // Nobody can say where a folder that is not there leads back to.
                Component::ParentDir if is_gone || !path.pop() => return None,
                Component::ParentDir => {}
                Component::Normal(name) => {
                    path.push(name);
                    match fs::symlink_metadata(&path) {
                        Ok(meta) if meta.file_type().is_symlink() => return None,
                        Ok(_) => {}
                        Err(e) if e.kind() == ErrorKind::NotFound => is_gone = true,
                        Err(_) => return None,
                    }
                }
                Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        path.starts_with(&self.root).then_some(path)
    }

    /// The path the pointer file `file` names after `before`, see [`Self::without_links`].
    fn pointer_target(&self, file: &Path, before: &[u8]) -> Option<PathBuf> {
        let (from, text) = pointer(file, before)?;
        self.without_links(&from, &text)
    }

    /// Whether the `commondir` of the worktree directory `git_dir` leads, without links, to
    /// the repository the worktree belongs to. One that cannot be read does not.
    fn is_own_commondir(&self, git_dir: &Path) -> bool {
        let target = self.pointer_target(&git_dir.join("commondir"), b"");
        let repository = fs::canonicalize(git_dir)
            .ok()
            .and_then(|path| Some(path.parent()?.parent()?.to_path_buf()));
        target.is_some() && target == repository
    }

    /// Whether the `gitdir` of the worktree directory `git_dir` leads to a file in the project
    /// that leads back to `git_dir`, both without links: the `.git` of its checkout.
    fn is_own_gitdir(&self, git_dir: &Path) -> bool {
        let file = self.pointer_target(&git_dir.join("gitdir"), b"");
        let back = file.and_then(|file| self.pointer_target(&file, b"gitdir: "));
        back.is_some() && back == fs::canonicalize(git_dir).ok()
    }

    /// The config of the directory the `commondir` of `git_dir` names, links in the path
    /// resolved, as the findings name it.
    fn lent_config(&self, git_dir: &Path) -> Option<String> {
        let (from, text) = pointer(&git_dir.join("commondir"), b"")?;
        let target = fs::canonicalize(from.join(text)).ok()?;
        Some(display_rel(&self.root, &target.join("config")))
    }

    /// The folder in which the submodule with the git directory `git_dir` is checked out,
    /// when `value` of its `core.worktree` names the submodule's own place: a plain path to
    /// a folder below the project that is reached without links, in no git directory, and
    /// that neither holds nor lies in a path the sandbox protects. Its `.git` file names
    /// `git_dir`, or nothing is checked out there.
    ///
    /// A value with a quote, an escape or a comment in it is not judged by this parser and
    /// counts as another one.
    fn submodule_place(&self, git_dir: &Path, value: &str) -> Option<PathBuf> {
        if value.is_empty() || value.contains(['"', '\\', '#', ';']) {
            return None;
        }
        let place = self.without_links(git_dir, Path::new(value))?;
        // Some file systems take both cases for one name.
        let at = path_key(place.strip_prefix(&self.root).ok()?).to_ascii_lowercase();
        let is_in = |path: &str, folder: &str| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        if at.is_empty()
            || at.split('/').any(|name| name == ".git")
            || GUARD_RO_REL
                .iter()
                .any(|(guarded, _)| is_in(guarded, &at) || is_in(&at, guarded))
        {
            return None;
        }
        let names_it = || {
            let target = self.pointer_target(&place.join(".git"), b"gitdir: ");
            target.is_some() && target == fs::canonicalize(git_dir).ok()
        };
        let is_free = match fs::read_dir(&place) {
            Ok(mut entries) => entries.next().is_none(),
            Err(e) => e.kind() == ErrorKind::NotFound,
        };
        (is_free || names_it()).then_some(place)
    }

    /// Whether the absolute `path` leads to a place that is neither the project's folder nor in
    /// it. The folders above that place are also compared as folders, so another spelling of
    /// the project's path counts as the same.
    fn is_outside(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;

        let id = |path: &Path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
        let (Some(place), Ok(project)) = (resolved(path), id(&self.root)) else {
            return false;
        };
        !place.starts_with(&self.root)
            && place.ancestors().all(|folder| match id(folder) {
                Ok(id) => id != project,
                Err(e) => is_absence(&e),
            })
    }

    /// [`Self::submodule_place`] for the value git reads from the config of `git_dir`.
    fn submodule_place_in(&self, git_dir: &Path) -> Option<PathBuf> {
        let Some(Ok(text)) = read_config_through_links(&git_dir.join("config")) else {
            return None;
        };
        let keys = parse_config(&text);
        let key = keys.iter().rev().find(|key| key.is_worktree())?;
        self.submodule_place(git_dir, &key.value)
    }
}

/// The absolute `path` with every link resolved, as far as it exists. `None` when nobody can say
/// where it leads: a link leads to nothing or in a circle, a folder that is not there is left
/// again, or the answer depends on the process that asks, as below `/proc`.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut place = PathBuf::from("/");
    let mut is_gone = false;
    for part in path.components() {
        match part {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir if is_gone => return None,
            Component::ParentDir => {
                place.pop();
            }
            Component::Normal(name) => {
                place.push(name);
                match fs::symlink_metadata(&place) {
                    Ok(_) => place = fs::canonicalize(&place).ok()?,
                    Err(e) if is_absence(&e) => is_gone = true,
                    Err(_) => return None,
                }
                if ["/proc", "/dev"].iter().any(|top| place.starts_with(top)) {
                    return None;
                }
            }
            Component::Prefix(_) => return None,
        }
    }
    Some(place)
}

/// Record the files directly in the folders that the `core.hooksPath` of a repository's
/// config, or of a file it includes, names: for the repositories whose key `wanted` picks.
///
/// Like git, a relative path starts at the checkout of the repository: at the folder of every
/// `.git` that leads to it, and at the repository itself when it has another name. A folder
/// outside the project and a `~` path are not read, and one in a git directory is walked with
/// that. A link on the way is recorded, and so is a folder that cannot be listed.
fn record_hook_folders(
    checkout: &Checkout,
    wanted: impl Fn(&str) -> bool,
    budget: &mut Budget,
    snap: &mut Snapshot,
) {
    let mut folders = BTreeSet::new();
    let mut known = None;
    for (key, dir) in snap.git_dirs.iter().filter(|(key, _)| wanted(key)) {
        let git_dir = snap.path_of(checkout.project, key);
        let mut values = Vec::new();
        hooks_paths(&git_dir.join("config"), 0, &mut values);
        if values.is_empty() {
            continue;
        }
        let places: Vec<PathBuf> = match dir.owner {
            Owner::Project => vec![checkout.root.clone()],
            Owner::Nested => {
                let at = checkout.root.join(key_path(Path::new(""), key));
                let mut places = known
                    .get_or_insert_with(|| pointers(checkout, snap))
                    .get(&normalize(&at))
                    .cloned()
                    .unwrap_or_default();
                places.push(match at.parent() {
                    Some(above) if base_name(key) == ".git" => above.to_path_buf(),
                    _ => at,
                });
                places
            }
            Owner::Submodule => checkout.submodule_place_in(&git_dir).into_iter().collect(),
            Owner::Worktree => Vec::new(),
        };
        let named = values
            .iter()
            .flat_map(|value| places.iter().map(move |place| place.join(value)));
        folders.extend(named.filter_map(|path| {
            let path = normalize(&path);
            [checkout.root.as_path(), checkout.project]
                .iter()
                .find_map(|root| path.strip_prefix(root).ok().map(Path::to_path_buf))
        }));
    }
    if folders.is_empty() {
        return;
    }
    let mut git_dirs: BTreeSet<PathBuf> =
        real_git_dirs(checkout.project, snap).into_keys().collect();
    git_dirs.remove(&checkout.root);
    for folder in folders {
        record_hook_folder(checkout, &git_dirs, &folder, budget, snap);
    }
}

/// [`record_hook_folders`] for one folder, relative to the checkout. What lies in one of
/// `git_dirs`, or has a place in the project's folder as one, was walked with that.
fn record_hook_folder(
    checkout: &Checkout,
    git_dirs: &BTreeSet<PathBuf>,
    folder: &Path,
    budget: &mut Budget,
    snap: &mut Snapshot,
) {
    let mut on_the_way = PathBuf::new();
    for part in folder.components() {
        on_the_way.push(part);
        let entry = entry_of(&checkout.root.join(&on_the_way));
        if matches!(entry, Entry::Symlink(_)) {
            snap.files.insert(path_key(&on_the_way), entry);
        }
    }
    let Ok(path) = fs::canonicalize(checkout.root.join(folder)) else {
        return;
    };
    let is_walked = path.ancestors().any(|dir| git_dirs.contains(dir))
        || snap.in_git_dir(&path_key(folder)).is_some();
    if is_walked || !path.starts_with(&checkout.root) || !path.is_dir() {
        return;
    }
    let entries = match list_dir_bounded(&path, budget) {
        Listing::Unreadable => {
            snap.files.insert(path_key(folder), Entry::Other);
            return;
        }
        Listing::OverBudget => return snap.cut(budget),
        Listing::Entries(entries) => entries,
    };
    for ent in entries {
        if !budget.take() {
            return snap.cut(budget);
        }
        let name = ent.file_name();
        let is_dir = ent.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir && !plain::is_sample(&name) {
            snap.files
                .insert(path_key(&folder.join(name)), entry_of(&ent.path()));
        }
    }
}

/// The values of `core.hooksPath` in `config` and, followed to [`MAX_INCLUDE_DEPTH`], in
/// the files it includes.
fn hooks_paths(config: &Path, depth: usize, out: &mut Vec<String>) {
    let Some(Ok(text)) = read_config_through_links(config) else {
        return;
    };
    out.extend(
        parse_config(&text)
            .into_iter()
            .filter(|key| key.sub.is_none() && key.section == "core" && key.name == "hookspath")
            .flat_map(|key| [without_comment(&key.value).to_owned(), key.value])
            .filter(|value| !value.is_empty() && !value.starts_with('~')),
    );
    if depth < MAX_INCLUDE_DEPTH {
        for target in include_targets(config, &text) {
            hooks_paths(&target, depth + 1, out);
        }
    }
}

/// `value` up to a comment behind it. Only the reader of the whole line could tell a
/// comment from a quoted `#` or `;`, so a caller looks at the whole value as well.
fn without_comment(value: &str) -> &str {
    let end = value.find(['#', ';']).unwrap_or(value.len());
    value[..end].trim_end().trim_end_matches('"')
}

/// Whether `key` is the project's own git directory or lies in it.
fn is_below_own_git_dir(key: &str) -> bool {
    key.strip_prefix(".git")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The names a look at a project gives to entries in its own git directory. Behind a `.git` that
/// is a pointer file or a link they are recorded as if they were in `.git`.
struct RecordedNames {
    /// The key of that git directory with a slash at the end, when it lies in the project.
    own_git_dir: Option<String>,
}

impl RecordedNames {
    fn new(project: &Path) -> RecordedNames {
        let own_git_dir = Checkout::new(project).own_git_dir();
        RecordedNames {
            own_git_dir: own_git_dir.map(|dir| path_key(&dir) + "/"),
        }
    }

    /// The key of the entry at `place`, itself a key.
    fn key_of(&self, place: &str) -> String {
        let own = self.own_git_dir.as_deref();
        match own.and_then(|dir| place.strip_prefix(dir)) {
            Some(inside) => format!(".git/{inside}"),
            None => place.to_owned(),
        }
    }
}

/// Whether a look at `project` records the file or link `key`, unless that is plain data: it is
/// a `.git`, or it lies in a git directory. What cannot be asked is none.
fn is_recorded(project: &Path, key: &str) -> bool {
    let is_repository = |folder: &Path| is_git_directory(folder).unwrap_or(false);
    let is_git_dir =
        |folder: &str| base_name(folder) == ".git" || is_repository(&key_path(project, folder));
    let first = key.split('/').next().unwrap_or(key);
    is_below_own_git_dir(key)
        || base_name(key) == ".git"
        || folders_above(key).any(is_git_dir)
        || (has_a_place(first) && is_repository(project))
}

/// Whether `inside` is a config file of a git directory.
fn is_config(inside: &str) -> bool {
    matches!(inside, "config" | "config.worktree")
}

/// The git config files the snapshot knows of, relative to the checkout.
fn config_paths(snap: &Snapshot) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    if matches!(snap.files.get(".git/config"), Some(e) if *e != Entry::Absent) {
        paths.push(".git/config".to_owned());
    }
    paths.extend(
        snap.entries()
            .filter(|(path, entry)| **entry != Entry::Absent && *path != ".git/config")
            .filter(|(path, _)| snap.in_git_dir(path).is_some_and(|at| is_config(at.inside)))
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

/// Records what the content of the configs leads to: every file they include, and the content
/// of those that are links. So a change to such a file is a finding even when the config that
/// names it did not change.
struct ConfigReader<'a> {
    checkout: &'a Checkout<'a>,
    /// The configs that were read.
    seen: BTreeSet<PathBuf>,
    /// The keys of the links that led to the config that is read.
    links: Vec<String>,
}

impl ConfigReader<'_> {
    /// Read the config `path`, whose entry has the key `key`.
    fn read(&mut self, path: &Path, key: &str, depth: usize, snap: &mut Snapshot) {
        if !self.seen.insert(path.to_path_buf()) {
            return;
        }
        let is_link = is_link(path);
        if is_link {
            self.links.push(key.to_owned());
            snap.linked.entry(key.to_owned()).or_default();
            let (target, entry) = behind_link(path);
            self.record(display_rel(&self.checkout.root, &target), entry, snap);
        }
        if let Some(Ok(text)) = read_config_through_links(path) {
            // Like git, from the folder of the link, not of the file it leads to.
            for target in include_targets(path, &text) {
                let included = display_rel(self.checkout.project, &target);
                let key = self.record(included, entry_of(&target), snap);
                if depth < MAX_INCLUDE_DEPTH {
                    self.read(&target, &key, depth + 1, snap);
                }
            }
        }
        if is_link {
            self.links.pop();
        }
    }

    /// Record the file `included`. Returns its key.
    fn record(&self, included: String, entry: Entry, snap: &mut Snapshot) -> String {
        let key = format!("include:{included}");
        for link in &self.links {
            snap.linked
                .entry(link.clone())
                .or_default()
                .insert(key.clone());
        }
        snap.git_entries.entry(key.clone()).or_insert(entry);
        key
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Where the link `link` leads in the end, and what is there: [`Entry::Absent`] when it leads
/// to nothing, [`Entry::Other`] when it leads nowhere, for example to itself.
fn behind_link(link: &Path) -> (PathBuf, Entry) {
    let named = || {
        let target = fs::read_link(link).unwrap_or_default();
        normalize(&link.parent().unwrap_or(Path::new(".")).join(target))
    };
    match fs::canonicalize(link) {
        Ok(target) => {
            let entry = entry_of(&target);
            (target, entry)
        }
        Err(e) if is_absence(&e) => (named(), Entry::Absent),
        Err(_) => (named(), Entry::Other),
    }
}

/// [`snapshot`] with the walk limit a test can lower.
pub fn snapshot_with_limit(project: &Path, limit: usize) -> Snapshot {
    let mut snap = Snapshot::new();
    let checkout = Checkout::new(project);
    let mut git_budget = Budget::new(Walk::GitDirs, limit);
    let mut budget = Budget::new(Walk::Checkout, limit);
    let mut build_budget = Budget::new(Walk::BuildFolders, limit);
    snap.git_entries
        .insert(".git".to_owned(), entry_of(&project.join(".git")));
    let own = checkout.own_git_dir();
    if let Some(at) = &own {
        let top = Folder::git_dir(PathBuf::from(".git"), at.clone(), Owner::Project);
        walk_git_dir(project, Some(at), top, &mut git_budget, &mut snap);
    }
    for rel in TRACKED_FILES {
        let entry = entry_of(&snap.path_of(project, rel));
        snap.files.insert((*rel).to_owned(), entry);
    }
    for rel in TRACKED_DIRS {
        walk_tracked_dir(project, rel, &mut budget, &mut snap);
    }
    match is_git_directory(project) {
        Ok(false) => {}
        Ok(true) => {
            snap.git_entries
                .insert(PROJECT_AS_REPOSITORY.to_owned(), Entry::Dir);
            let top = Folder::git_dir(PathBuf::new(), PathBuf::new(), Owner::Nested);
            walk_git_dir(project, own.as_deref(), top, &mut git_budget, &mut snap);
        }
        Err(_) => {
            snap.git_entries
                .insert(PROJECT_AS_REPOSITORY.to_owned(), Entry::Other);
        }
    }
    // Before the walk of the checkout, which may use up the budget.
    record_hook_folders(&checkout, is_below_own_git_dir, &mut budget, &mut snap);
    if !snap.checkout_truncated {
        walk_checkout(
            project,
            own.as_deref(),
            &mut budget,
            &mut git_budget,
            &mut build_budget,
            &mut snap,
        );
        record_hook_folders(
            &checkout,
            |key| !is_below_own_git_dir(key),
            &mut budget,
            &mut snap,
        );
    }
    let mut reader = ConfigReader {
        checkout: &checkout,
        seen: BTreeSet::new(),
        links: Vec::new(),
    };
    for key in config_paths(&snap) {
        let config = snap.path_of(project, &key);
        reader.read(&config, &key, 0, &mut snap);
    }
    snap
}

// ---------------------------------------------------------------- git config

/// One key of a git config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfigKey {
    /// Lowercase.
    section: String,
    sub: Option<String>,
    /// Lowercase.
    name: String,
    pub(super) value: String,
}

impl ConfigKey {
    fn full(&self) -> String {
        match &self.sub {
            Some(sub) => format!("{}.{}.{}", self.section, sub, self.name),
            None => format!("{}.{}", self.section, self.name),
        }
    }

    /// Whether it is `core.worktree`.
    pub(super) fn is_worktree(&self) -> bool {
        self.sub.is_none() && self.section == "core" && self.name == "worktree"
    }

    /// Whether this key can make git, or a program that reads git's configuration, run a
    /// program or load more configuration: every such key of git-config(1), and the
    /// git-lfs ones. A key that only chooses among programs git knows (`diff.tool`,
    /// `web.browser`) is none; the key that names the program is. The config of a new
    /// submodule or worktree is judged by the keys it may have, see
    /// [`plain::is_plain_key`].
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
            || ((section, name) == ("submodule", "update")
                && !(self.sub.is_some() && plain::is_plain_update(&self.value)))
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
pub(super) fn parse_config(text: &str) -> Vec<ConfigKey> {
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

/// A config that is a link.
fn symlinked_config() -> FindingKind {
    FindingKind::GitConfigKey("symlinked-config".to_owned())
}

/// The text of a config file, or `None` when it cannot be read as one: absent, a
/// symlink (never followed), too large (the bool says it was) or unreadable.
fn read_config(path: &Path) -> Option<Result<String, FindingKind>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(Err(symlinked_config()));
    }
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Some(Err(FindingKind::GitConfigKey("oversized".to_owned())));
    }
    let mut bytes = Vec::new();
    let file = open_regular(path).ok()?.take(MAX_CONFIG_BYTES + 1);
    { file }.read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Some(Err(FindingKind::GitConfigKey("oversized".to_owned())));
    }
    Some(Ok(String::from_utf8_lossy(&bytes).into_owned()))
}

/// [`read_config`] for the file git reads: what `path` leads to when it is a link.
fn read_config_through_links(path: &Path) -> Option<Result<String, FindingKind>> {
    if is_link(path) {
        return read_config(&fs::canonicalize(path).ok()?);
    }
    read_config(path)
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

impl From<Change> for FindingKind {
    fn from(change: Change) -> FindingKind {
        match change {
            Change::Created => FindingKind::Created,
            Change::Removed => FindingKind::Removed,
            Change::Changed => FindingKind::Changed,
        }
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
    pointer(file, b"gitdir: ").map(|(from, path)| from.join(path))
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

/// The path the pointer file `file` names after the text `before`, and the folder a
/// relative one starts at. Like git, only the line breaks at the end are no part of it.
fn pointer(file: &Path, before: &[u8]) -> Option<(PathBuf, PathBuf)> {
    let text = read_pointer(file)?;
    let text = text.strip_prefix(before)?;
    let end = text
        .iter()
        .rposition(|byte| !matches!(byte, b'\n' | b'\r'))?;
    let path = OsString::from_vec(text[..=end].to_vec());
    Some((file.parent()?.to_path_buf(), PathBuf::from(path)))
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

/// The place of `key` in a baseline of version 1, which did not say what git directories it
/// saw: only the project's own, its linked worktrees' and those of nested repositories.
fn place_in_version_1(key: &str) -> Option<InGitDir<'_>> {
    let place = |key, owner, inside| InGitDir {
        key,
        owner,
        at: None,
        inside,
    };
    if let Some(rest) = key.strip_prefix(".git/worktrees/") {
        let (name, inside) = rest.split_once('/')?;
        let end = ".git/worktrees/".len() + name.len();
        return Some(place(&key[..end], Owner::Worktree, inside));
    }
    if let Some(inside) = key.strip_prefix(".git/") {
        return Some(place(".git", Owner::Project, inside));
    }
    let at = key.rfind("/.git/")?;
    let end = at + "/.git".len();
    Some(place(&key[..end], Owner::Nested, &key[end + 1..]))
}

/// The findings of one comparison, as they are collected.
struct Judge<'a> {
    checkout: Checkout<'a>,
    base: Option<&'a Snapshot>,
    now: &'a Snapshot,
    /// The git directories there are now.
    git_dirs: BTreeMap<PathBuf, &'a str>,
    /// Those of them that a `.git` leads to from elsewhere. Their path may have no `.git` in
    /// it, and then git would write files of a commit into them.
    stores: BTreeSet<PathBuf>,
    /// The entry that is looked at.
    at: String,
    out: Vec<Found>,
    /// The configs whose keys are still to be read, each with the entry that is the reason.
    trees: Vec<(String, String)>,
    /// The repositories in linked worktrees that are copies, see [`Self::is_a_copy`].
    copies: BTreeSet<&'a str>,
}

impl<'a> Judge<'a> {
    fn new(base: Option<&'a Snapshot>, now: &'a Snapshot, project: &'a Path) -> Judge<'a> {
        let git_dirs = real_git_dirs(project, now);
        let checkout = Checkout::new(project);
        let pointers = pointers(&checkout, now);
        let mut judge = Judge {
            checkout,
            base,
            now,
            stores: git_dirs
                .iter()
                .filter(|(path, key)| {
                    now.git_dirs[**key].at.is_some() || pointers.contains_key(*path)
                })
                .map(|(path, _)| path.clone())
                .collect(),
            git_dirs,
            at: String::new(),
            out: Vec::new(),
            trees: Vec::new(),
            copies: BTreeSet::new(),
        };
        if let Some(base) = base {
            judge.copies = now
                .git_dirs
                .iter()
                .filter(|(key, dir)| {
                    dir.owner == Owner::Nested
                        && base.entry(key).is_none()
                        && judge.is_a_copy(base, key)
                })
                .map(|(key, _)| key.as_str())
                .collect();
        }
        judge
    }

    fn push(&mut self, path: &str, kind: FindingKind) {
        let finding = Finding {
            path: path.to_owned(),
            kind,
            // What is below `.git` is read by its path also when that leads out of the checkout.
            in_git_dir: self.place(path).is_some() || is_below_own_git_dir(path),
        };
        let entry = self.at.clone();
        self.out.push(Found { finding, entry });
    }

    fn push_change(&mut self, path: &str, change: Change) {
        self.push(path, change.into());
    }

    /// Read the keys of the config `rel` later.
    fn read_later(&mut self, rel: &str) {
        self.trees.push((rel.to_owned(), self.at.clone()));
    }

    fn path_of(&self, key: &str) -> PathBuf {
        self.now.path_of(self.checkout.project, key)
    }

    /// The place of `key` in a git directory, by the snapshot that holds it.
    fn place<'k>(&'k self, key: &'k str) -> Option<InGitDir<'k>> {
        let in_base = || match self.base {
            Some(base) if base.version == 1 => place_in_version_1(key),
            Some(base) => base.in_git_dir(key),
            None => None,
        };
        if self.now.entry(key).is_some() {
            self.now.in_git_dir(key)
        } else {
            in_base().or_else(|| self.now.in_git_dir(key))
        }
    }

    // ------------------------------------------------ what the baseline had

    /// [`diff`] of one map of the two snapshots, with every path that `now` lacks looked at
    /// once more, see [`Self::look_again`]. `others` are the other map of each: what is in the
    /// tracked files of one and in a git directory of the other is compared all the same.
    fn changes(
        &self,
        base: &BTreeMap<String, Entry>,
        now: &BTreeMap<String, Entry>,
        others: [&BTreeMap<String, Entry>; 2],
    ) -> Vec<(String, Change)> {
        let [was, is] = others
            .map(|map| move |path: &str| map.get(path).filter(|entry| **entry != Entry::Absent));
        let mut all = Vec::new();
        for (path, change) in diff(base, now) {
            let change = match change {
                // Compared with that map.
                Change::Removed if is(&path).is_some() => None,
                Change::Removed => self.look_again(&path, &base[&path]),
                Change::Created => match was(&path) {
                    Some(entry) if *entry == now[&path] => None,
                    Some(_) => Some(Change::Changed),
                    None => Some(change),
                },
                Change::Changed => Some(change),
            };
            all.extend(change.map(|change| (path, change)));
        }
        all
    }

    /// What became of an entry that the baseline had and no walk met now, or `None` when
    /// that is no change.
    ///
    /// Only what is not there any more is [`Change::Removed`], and what lay in a repository
    /// that is none any more. What is still there and the same counts only where a walk had a
    /// reason to miss it, and what is plain data now is not recorded. Anything else is out of
    /// a walk's reach, and so [`Change::Changed`].
    fn look_again(&self, key: &str, was: &Entry) -> Option<Change> {
        let path = match key.strip_prefix("include:") {
            Some(included) => key_path(self.checkout.project, included),
            None => self.path_of(key),
        };
        match fs::symlink_metadata(&path) {
            Ok(_) if self.may_be_missed(key) && *was == entry_of(&path) => None,
            Ok(meta) if self.is_plain_now(key, was, &meta) => None,
            Err(e) if is_absence(&e) => Some(Change::Removed),
            _ if self.was_in_a_repository(key) => Some(Change::Removed),
            _ => Some(Change::Changed),
        }
    }

    /// Whether `key` lay in a repository of the checkout that is an ordinary folder now, so
    /// that nothing in it means anything to git.
    fn was_in_a_repository(&self, key: &str) -> bool {
        self.now.in_git_dir(key).is_none()
            && self.place(key).is_some_and(|place| {
                base_name(place.key) != ".git"
                    && is_git_directory(&self.path_of(place.key)).is_ok_and(|is| !is)
            })
    }

    /// Whether the walks can miss `key` although it is there: it is not found by a walk, the
    /// walk was cut short, or a folder above it could not be listed.
    fn may_be_missed(&self, key: &str) -> bool {
        // The project's own hooks are read by their path, like the other tracked folders.
        let is_hook = key.strip_prefix(HOOKS).is_some_and(|r| r.starts_with('/'));
        if key.starts_with("include:") || (self.place(key).is_none() && !is_gitfile_place(key)) {
            return true;
        }
        let was_cut = if is_below_own_git_dir(key) && !is_hook {
            self.now.git_truncated
        } else {
            self.now.truncated
        };
        let is_closed = |folder: &str| self.now.entry(folder) == Some(&Entry::Other);
        (was_cut || folders_above(key).any(is_closed)) && (is_hook || !self.is_behind_a_link(key))
    }

    /// Whether a folder above `key` is a link. A `.git` that is one is on record itself.
    fn is_behind_a_link(&self, key: &str) -> bool {
        folders_above(key).any(|folder| {
            base_name(folder) != ".git"
                && fs::symlink_metadata(self.path_of(folder))
                    .is_ok_and(|meta| meta.file_type().is_symlink())
        })
    }

    /// Whether what is at `key` now is nothing that is recorded: plain data in a git
    /// directory, or a folder that could not be listed before.
    fn is_plain_now(&self, key: &str, was: &Entry, meta: &fs::Metadata) -> bool {
        let project = self.checkout.project;
        let place = |snap: &Snapshot| {
            snap.in_git_dir(key).map(|place| {
                let git_dir = snap.path_of(project, place.key);
                let inside = key_path(Path::new(""), place.inside);
                plain::is_plain(&git_dir, place.owner.kind(), &inside)
            })
        };
        match place(self.now).or_else(|| self.base.and_then(place)) {
            Some(is_plain) => is_plain && !self.is_behind_a_link(key),
            None => *was == Entry::Other && meta.is_dir(),
        }
    }

    /// Whether a baseline that does not cover [`Snapshot::every_folder`] would hold `path`,
    /// which is there now as `entry`.
    ///
    /// It looked at the project's own git directory, at the repositories in a folder named
    /// `.git`, at what such a one leads to, and at the files below the [`TRACKED_DIRS`], but
    /// at nothing in the [`BUILD_DIR_NAMES`]. It did not know a folder it could list but not
    /// ask from any other one.
    fn was_looked_at(&self, base: &Snapshot, path: &str, entry: &Entry) -> bool {
        if path.starts_with("include:") || is_below_own_git_dir(path) {
            return true;
        }
        if path == PROJECT_AS_REPOSITORY || (in_tracked_dir(path) && *entry != Entry::Dir) {
            return true;
        }
        let folders = path.match_indices('/').map(|(end, _)| &path[..end]);
        let mut is_in_a_build_folder = false;
        for folder in folders.chain([path]) {
            if self.now.git_dirs.contains_key(folder) {
                return base.git_dirs.contains_key(folder)
                    || (base_name(folder) == ".git" && !is_in_a_build_folder);
            }
            is_in_a_build_folder |= is_build_folder(base_name(folder));
        }
        let is_in_the_project_s_folder = self.now.in_git_dir(path).is_some();
        let is_listed = || *entry == Entry::Other && fs::read_dir(self.path_of(path)).is_ok();
        !is_in_a_build_folder && !is_in_the_project_s_folder && !is_listed()
    }

    // ------------------------------------------------ copies in a linked worktree

    /// Whether the repository `key` is one that git checked out in a linked worktree of the
    /// project because the project tracks its files: the baseline has a repository at the same
    /// place of the project's folder, every recorded entry of this one is there the same, and
    /// no config in it has a key that runs a program.
    ///
    /// git tracks nothing below a `.git`, so one with that name in its path is no copy.
    fn is_a_copy(&self, base: &Snapshot, key: &str) -> bool {
        let Some(folder) = folders_above(key).find(|folder| self.is_a_worktree(folder)) else {
            return false;
        };
        let place = &key[folder.len() + 1..];
        let is_git = |name: &str| name.eq_ignore_ascii_case(".git");
        if place.split('/').any(is_git) || !base.git_dirs.contains_key(place) {
            return false;
        }
        let below = format!("{key}/");
        let is_in = |path: &str| path == key || path.starts_with(&below);
        let is_the_same = |path: &str, entry: &Entry| {
            base.entry(&format!("{place}{}", &path[key.len()..])) == Some(entry)
        };
        let runs_nothing = |config: &String| {
            let text = read_config(&self.path_of(config));
            text.is_some_and(|text| text.is_ok_and(|text| exec_keys_in(&text).is_empty()))
        };
        self.now
            .entries()
            .filter(|(path, _)| is_in(path))
            .all(|(path, entry)| is_the_same(path, entry))
            && config_paths(self.now)
                .iter()
                .filter(|path| is_in(path))
                .all(runs_nothing)
    }

    /// Whether `folder` is the checkout of a linked worktree of the project.
    fn is_a_worktree(&self, folder: &str) -> bool {
        let file = format!("{folder}/.git");
        if !matches!(self.now.git_entries.get(&file), Some(Entry::File(_))) {
            return false;
        }
        let target = self
            .checkout
            .pointer_target(&self.path_of(&file), b"gitdir: ");
        let repository = target.as_deref().and_then(Path::parent);
        let repository = repository.and_then(Path::parent);
        repository.is_some_and(|dir| self.git_dirs.get(dir) == Some(&".git"))
            && self.is_own_gitfile(&file)
    }

    /// Whether `path` is one of the [`Self::copies`] or lies in one.
    fn is_in_a_copy(&self, path: &str) -> bool {
        !self.copies.is_empty()
            && (self.copies.contains(path)
                || folders_above(path).any(|folder| self.copies.contains(folder)))
    }

    // ------------------------------------------------ pointers

    /// [`Checkout::is_own_commondir`] for the git directory with this key.
    fn is_own_commondir(&self, git_dir: &str) -> bool {
        self.checkout.is_own_commondir(&self.path_of(git_dir))
    }

    /// Whether the `.git` file at `key` names a git directory of this checkout that is its
    /// own: the one of a worktree, which leads to its repository and that was walked too, or
    /// the one of a submodule, whose `core.worktree` leads back to the folder of this file.
    fn is_own_gitfile(&self, key: &str) -> bool {
        let file = self.path_of(key);
        let Some(target) = self.checkout.pointer_target(&file, b"gitdir: ") else {
            return false;
        };
        let Some(git_dir) = self.git_dirs.get(&target) else {
            return false;
        };
        match self.now.git_dirs[*git_dir].owner {
            Owner::Worktree => {
                let repository = target.parent().and_then(Path::parent);
                self.is_own_commondir(git_dir)
                    && repository.is_some_and(|dir| self.git_dirs.contains_key(dir))
            }
            Owner::Submodule => {
                let folder = file.parent().and_then(|dir| fs::canonicalize(dir).ok());
                folder.is_some() && folder == self.checkout.submodule_place_in(&target)
            }
            Owner::Project | Owner::Nested => false,
        }
    }

    /// Whether every line of the alternates of `git_dir` leads, without links, to the
    /// `objects` folder of a repository inside the project's own git directory.
    fn are_own_alternates(&self, git_dir: &str) -> bool {
        let objects = self.path_of(git_dir).join("objects");
        let Some(text) = plain::read_whole(&objects.join("info/alternates")) else {
            return false;
        };
        plain::lines(&text).iter().all(|line| {
            let line = PathBuf::from(OsString::from_vec(line.to_vec()));
            let Some(target) = self.checkout.without_links(&objects, &line) else {
                return false;
            };
            let owner = target.parent().and_then(|dir| self.git_dirs.get(dir));
            target.ends_with("objects")
                && target.is_dir()
                && owner.is_some_and(|key| {
                    is_below_own_git_dir(key)
                        && self.now.git_dirs[*key].owner.kind() == Kind::Repository
                })
        })
    }

    /// Whether `place` lies in one of the [`Self::stores`] or holds one.
    fn overlaps_a_store(&self, place: &Path) -> bool {
        let below = self.stores.range(place.to_path_buf()..).next();
        below.is_some_and(|store| store.starts_with(place))
            || place.ancestors().any(|dir| self.stores.contains(dir))
    }

    /// Whether `key` of the config at `place` is the `core.worktree` git itself writes for a
    /// submodule.
    fn is_own_worktree_key(&self, place: Option<&InGitDir>, key: &ConfigKey) -> bool {
        key.is_worktree()
            && place.is_some_and(|place| {
                place.owner == Owner::Submodule
                    && is_config(place.inside)
                    && self
                        .checkout
                        .submodule_place(&self.path_of(place.key), &key.value)
                        .is_some_and(|folder| !self.overlaps_a_store(&folder))
            })
    }

    // ------------------------------------------------ one change

    /// What one changed `git_entries` path means against a baseline.
    fn entry_change(&mut self, path: &str, change: Change) {
        let is_there = change != Change::Removed;
        if let Some(included) = path.strip_prefix("include:") {
            if !is_there {
                return self.push_change(included, change);
            }
            let kind = FindingKind::GitConfigKey("included-file-changed".to_owned());
            self.push(included, kind);
            self.read_later(included);
            return;
        }
        if path == ".git" {
            return self.push(path, FindingKind::WorktreePointer);
        }
        let place = self
            .place(path)
            .map(|place| (place.owner, place.key.to_owned(), place.inside.to_owned()));
        match place {
            Some((Owner::Nested, _, inside)) if inside.is_empty() && !is_gitfile_place(path) => {
                self.change_of_a_repository(path, change);
            }
            Some((Owner::Worktree, _, inside)) if inside.is_empty() && !is_gitfile_place(path) => {
                if is_there {
                    self.push(path, FindingKind::WorktreePointer);
                }
            }
            Some((owner, git_dir, inside)) if !inside.is_empty() => {
                self.change_in_git_dir(path, change, owner, &git_dir, &inside);
            }
            _ if is_gitfile_place(path) => match (change, self.now.git_entries.get(path)) {
                (Change::Removed, _) => self.push_change(path, change),
                (_, Some(Entry::File(_))) => {
                    if !self.is_own_gitfile(path) {
                        self.push(path, FindingKind::WorktreePointer);
                    }
                }
                _ => self.push(path, FindingKind::NestedGit),
            },
            None if is_there => self.push(path, FindingKind::Unreadable),
            _ => self.push_change(path, change),
        }
    }

    /// [`Self::entry_change`] for the folder `path`, which is a repository of any name, or was
    /// one. In another git directory it is also an entry of that one.
    fn change_of_a_repository(&mut self, path: &str, change: Change) {
        let is_there = change != Change::Removed;
        let is_plain = self.now.around(path).map(|place| {
            let inside = key_path(Path::new(""), place.inside);
            plain::is_plain(&self.path_of(place.key), place.owner.kind(), &inside)
        });
        if !is_there && path != PROJECT_AS_REPOSITORY || is_plain == Some(false) {
            self.push_change(path, change);
        }
        let had = |base: &Snapshot| {
            let known = base.git_dirs.get(path).map(|dir| dir.owner);
            matches!(known, Some(Owner::Submodule | Owner::Worktree))
        };
        if is_there && !self.base.is_some_and(had) {
            self.push(path, FindingKind::NestedGit);
        }
    }

    /// [`Self::entry_change`] for the entry at `inside` of the git directory `git_dir`.
    fn change_in_git_dir(
        &mut self,
        path: &str,
        change: Change,
        owner: Owner,
        git_dir: &str,
        inside: &str,
    ) {
        let is_there = change != Change::Removed;
        let is_new = change == Change::Created;
        match (owner, inside) {
            (Owner::Worktree, "commondir") => {
                if is_there && !self.is_own_commondir(git_dir) {
                    self.push(path, FindingKind::WorktreePointer);
                }
            }
            (Owner::Worktree, "gitdir") => {
                // git writes the new place of a worktree that was moved.
                let is_own = || is_new || self.checkout.is_own_gitdir(&self.path_of(git_dir));
                if is_there && !(names_a_gitfile(&self.path_of(path)) && is_own()) {
                    self.push(path, FindingKind::WorktreePointer);
                }
            }
            (Owner::Submodule, "config") | (Owner::Worktree, "config.worktree") if is_new => {
                self.new_config(path);
            }
            // One that is gone steers nothing.
            (Owner::Nested, "config") if !is_there => {}
            (_, "objects/info/alternates")
                if is_there
                    && owner.kind() == Kind::Repository
                    && self.are_own_alternates(git_dir) => {}
            _ => {
                self.push_change(path, change);
                if is_there && is_config(inside) {
                    self.read_later(path);
                }
            }
        }
    }

    /// The config git wrote for a new submodule, or for a worktree with settings of its own:
    /// no finding when it is understood in full and holds nothing but plain keys.
    fn new_config(&mut self, path: &str) {
        self.read_later(path);
        let text = match read_config(&self.path_of(path)) {
            Some(Ok(text)) if is_fully_understood(&text) => text,
            _ => return self.push_change(path, Change::Created),
        };
        let place = self.place(path);
        let git_dir = place.as_ref().map(|place| self.path_of(place.key));
        let keys = parse_config(&text);
        let others: Vec<String> = keys
            .iter()
            .filter(|key| {
                if self.is_own_worktree_key(place.as_ref(), key) {
                    return false;
                }
                !plain::is_plain_key(key)
                    || self.leads_into_the_project(git_dir.as_deref(), &keys, key)
            })
            .map(ConfigKey::full)
            .collect();
        for key in others {
            self.push(path, FindingKind::GitConfigKey(key));
        }
    }

    /// Whether `key` of `keys`, the config of a new submodule or worktree at `git_dir`, makes
    /// git send to or fetch from a place in the project.
    ///
    /// Such a place is plain in one case: when it is the address of a submodule in the
    /// project's own config, from where git copies it. That config is compared itself, and
    /// `.gitmodules` is a tracked file and not asked.
    fn leads_into_the_project(
        &self,
        git_dir: Option<&Path>,
        keys: &[ConfigKey],
        key: &ConfigKey,
    ) -> bool {
        let is_remote = |name: &str| {
            keys.iter().any(|key| {
                (key.section.as_str(), key.name.as_str()) == ("remote", "url")
                    && key.sub.as_deref() == Some(name)
                    && !key.value.is_empty()
            })
        };
        let mut addresses = Vec::new();
        match (key.section.as_str(), key.name.as_str()) {
            ("remote", "url") if self.is_address_of_a_submodule(&key.value) => {}
            ("remote", "url" | "pushurl") | ("branch", "remote" | "pushremote") => {
                let is_judged_there =
                    key.section == "branch" && (key.value == "." || is_remote(&key.value));
                if !is_judged_there {
                    addresses.extend([without_comment(&key.value), &key.value]);
                }
            }
            _ => {}
        }
        // git takes the name of a remote without an address for one.
        let name = key.sub.as_deref().unwrap_or_default();
        if key.section == "remote" && key.name != "url" && !is_remote(name) {
            addresses.push(name);
        }
        addresses
            .into_iter()
            .any(|text| !text.is_empty() && !self.is_elsewhere(git_dir, text))
    }

    /// Whether `text` is, to the letter, the address of a submodule in the project's own config.
    fn is_address_of_a_submodule(&self, text: &str) -> bool {
        let Some(Ok(config)) = read_config(&self.path_of(".git/config")) else {
            return false;
        };
        parse_config(&config).iter().any(|key| {
            (key.section.as_str(), key.name.as_str()) == ("submodule", "url")
                && key.sub.is_some()
                && key.value == text
        })
    }

    /// Whether the address `text` leads to a server or to a path outside the project, however
    /// git opens it: from the folder of the submodule or from its git directory, and also with
    /// the ending `.git`. What cannot be resolved is not known to.
    fn is_elsewhere(&self, git_dir: Option<&Path>, text: &str) -> bool {
        let path = match plain::address(text) {
            plain::Address::Server => return true,
            plain::Address::Unclear => return false,
            plain::Address::Path(path) => path,
        };
        let starts = if path.is_absolute() {
            vec![PathBuf::new()]
        } else {
            let folder = git_dir.and_then(|dir| self.checkout.submodule_place_in(dir));
            let (Some(git_dir), Some(folder)) = (git_dir, folder) else {
                return false;
            };
            vec![folder, git_dir.to_path_buf()]
        };
        // Without a slash at the end.
        let path: PathBuf = path.components().collect();
        let mut with_ending = path.clone().into_os_string();
        with_ending.push(".git");
        let both = [path, PathBuf::from(with_ending)];
        starts
            .iter()
            .flat_map(|start| both.iter().map(move |path| start.join(path)))
            .all(|path| self.checkout.is_outside(&path))
    }

    // ------------------------------------------------ without a baseline

    /// Whether `path` is a pointer that is a finding with nothing to compare it with: one
    /// that leaves the checkout or is not its folder's own, a `commondir` in a repository, a
    /// worktree's git directory without one, and a link or a folder that cannot be listed
    /// where a git directory or a folder of them belongs, because nothing behind it was
    /// read.
    fn is_strict_pointer(&self, path: &str, entry: &Entry) -> bool {
        let is_unread = || match entry {
            Entry::Symlink(_) => true,
            Entry::Other => {
                fs::symlink_metadata(self.path_of(path)).is_ok_and(|meta| meta.is_dir())
            }
            Entry::Absent | Entry::File(_) | Entry::Dir => false,
        };
        // Behind a `.git` that is a link the walk may have been all the same.
        let is_unread_git = || {
            let target =
                || fs::canonicalize(self.checkout.project.join(key_path(Path::new(""), path)));
            is_unread() && !target().is_ok_and(|dir| self.git_dirs.contains_key(&dir))
        };
        if path == ".git" {
            // A linked worktree's own `.git` file points into its repository's
            // `.git/worktrees/`: that shape is not a plant `[inferred — audit]`.
            return is_unread_git()
                || (matches!(entry, Entry::File(_))
                    && gitfile_target(&self.checkout.project.join(".git"))
                        .is_none_or(|t| !is_linked_worktree_target(&t)));
        }
        if is_gitfile_place(path) {
            return is_unread_git()
                || (matches!(entry, Entry::File(_)) && !self.is_own_gitfile(path));
        }
        match self.now.in_git_dir(path) {
            Some(InGitDir {
                inside: "",
                owner: Owner::Worktree,
                ..
            }) => matches!(entry, Entry::Dir) || is_unread(),
            Some(InGitDir { inside: "", .. }) => is_unread(),
            Some(InGitDir {
                inside: "commondir",
                owner,
                key,
                ..
            }) => owner != Owner::Worktree || !self.is_own_commondir(key),
            Some(InGitDir { inside, owner, .. }) => {
                let top = inside.split('/').next();
                (top == Some("modules")
                    || (top == Some("worktrees") && owner.kind() == Kind::Repository))
                    && is_unread()
            }
            None => false,
        }
    }

    // ------------------------------------------------ config keys

    /// The exec-key findings of the config file `rel` and, followed to
    /// [`MAX_INCLUDE_DEPTH`], of the files it includes.
    fn scan_tree(&mut self, rel: &str, depth: usize, seen: &mut BTreeSet<String>) {
        if !seen.insert(rel.to_owned()) {
            return;
        }
        let path = self.path_of(rel);
        if is_link(&path) {
            self.push(rel, symlinked_config());
            if self.base.is_none() {
                return;
            }
        }
        let text = match read_config_through_links(&path) {
            Some(Ok(text)) => text,
            Some(Err(kind)) => return self.push(rel, kind),
            None => return,
        };
        let place = self.now.in_git_dir(rel);
        let keys = exec_keys_except(&text, |key| self.is_own_worktree_key(place.as_ref(), key));
        for key in keys {
            self.push(rel, FindingKind::GitConfigKey(key));
        }
        if depth < MAX_INCLUDE_DEPTH {
            for target in include_targets(&path, &text) {
                let target = display_rel(self.checkout.project, &target);
                self.scan_tree(&target, depth + 1, seen);
            }
        }
    }

    /// Report every config that is the same link as in the baseline when the baseline does not
    /// say what it led to, as without a baseline. Returns the keys that the baseline lacks for
    /// that reason.
    fn unread_links(&mut self, base: &Snapshot) -> BTreeSet<&'a str> {
        let mut unread = BTreeSet::new();
        for (key, led_to) in &self.now.linked {
            let is_same = base.entry(key).is_some() && base.entry(key) == self.now.entry(key);
            if !is_same || base.linked.contains_key(key) {
                continue;
            }
            let new = led_to.iter().filter(|key| base.entry(key).is_none());
            unread.extend(new.map(String::as_str));
            self.at.clone_from(key);
            let path = key.strip_prefix("include:").unwrap_or(key);
            self.push(path, symlinked_config());
        }
        unread
    }
}

/// Whether `key` is that of a `.git` in the checkout, below its top.
fn is_gitfile_place(key: &str) -> bool {
    base_name(key) == ".git" && !is_below_own_git_dir(key)
}

/// The keys of the folders above `key`, the innermost first.
fn folders_above(key: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(key.rsplit_once('/'), |(above, _)| above.rsplit_once('/'))
        .map(|(above, _)| above)
}

/// Whether the `gitdir` file of a worktree's git directory is one line with a path to a
/// `.git` file, as git writes it.
fn names_a_gitfile(file: &Path) -> bool {
    plain::read_whole(file)
        .is_some_and(|text| plain::one_line(&text).is_some_and(|line| line.ends_with(b"/.git")))
}

/// Whether a baseline of version 1 would hold `path`, which `now` has as `entry`.
///
/// What it would lack is not reported as created, or a run with such a baseline would list the
/// submodules it started with. Dropping the older baseline is no way out: strict mode compares
/// no contents. Such a file is judged as in strict mode
/// instead, and a `commondir` whenever it appeared.
fn recorded_by_version_1(base: &Snapshot, now: &Snapshot, path: &str, entry: &Entry) -> bool {
    let is_pointer = |dir: &str| matches!(now.git_entries.get(dir), Some(Entry::File(_)));
    if is_below_own_git_dir(path) && path != ".git" && is_pointer(".git") {
        return !matches!(base.git_entries.get(".git"), Some(Entry::File(_)));
    }
    if path.starts_with("include:") || path == ".git" || TRACKED_FILES.contains(&path) {
        return true;
    }
    if in_tracked_dir(path) {
        return *entry != Entry::Dir;
    }
    // It did not walk a directory whose name is not UTF-8.
    if path.contains('\0') {
        return false;
    }
    if is_below_own_git_dir(path) {
        return path
            .strip_prefix(".git/worktrees/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(_, inside)| {
                matches!(inside, "commondir" | "gitdir" | "config.worktree")
            });
    }
    match path.strip_suffix("/config") {
        Some(dir) => dir.ends_with("/.git") && now.git_entries.get(dir) == Some(&Entry::Dir),
        None => path.ends_with("/.git"),
    }
}

/// The configs whose keys are listed unless the baseline has the digest of what they say
/// ([`Snapshot::accepted`]), so always without a baseline: that of the project's folder when it
/// is a git directory itself, and that of every directory which a `commondir` names that belongs
/// nowhere or leaves the checkout, about which no entry of `now` may be.
fn standing_configs(checkout: &Checkout, now: &Snapshot) -> BTreeSet<String> {
    let mut configs = BTreeSet::new();
    if now.git_entries.contains_key(PROJECT_AS_REPOSITORY) {
        configs.insert("config".to_owned());
    }
    for (path, _) in now.entries() {
        let Some(place) = now.in_git_dir(path) else {
            continue;
        };
        if place.inside != "commondir" {
            continue;
        }
        let git_dir = now.path_of(checkout.project, place.key);
        if place.owner != Owner::Worktree || !checkout.is_own_commondir(&git_dir) {
            configs.extend(checkout.lent_config(&git_dir));
        }
    }
    configs
}

/// A digest of the config `rel` and, followed to [`MAX_INCLUDE_DEPTH`], of the files it
/// includes.
fn config_digest(project: &Path, now: &Snapshot, rel: &str) -> String {
    let mut hasher = Sha256::new();
    let mut seen = BTreeSet::new();
    let mut rest = vec![(now.path_of(project, rel), 0)];
    while let Some((path, depth)) = rest.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let entry = entry_of(&path);
        let content = is_link(&path).then(|| behind_link(&path).1);
        hasher.update(format!("{}\n{entry:?}\n{content:?}\n", path_key(&path)));
        if let Some(Ok(text)) = read_config_through_links(&path) {
            if depth < MAX_INCLUDE_DEPTH {
                let targets = include_targets(&path, &text);
                rest.extend(targets.into_iter().map(|target| (target, depth + 1)));
            }
        }
    }
    hex(&hasher.finalize())
}

/// What the checkout holds now that a baseline (or its absence) makes suspect.
///
/// With a baseline: every path whose entry differs, and the exec keys of every
/// git config that is new or changed. In a git directory only what is not plain data has an
/// entry. Without a baseline: strict mode, every git config found is scanned and every
/// pointer that leaves the checkout's own `.git` is a finding. An older baseline is compared as
/// far as it looked ([`Judge::was_looked_at`], [`recorded_by_version_1`]), and the rest is
/// judged as without one. Sorted by path, then kind.
pub fn findings(baseline: Option<&Snapshot>, now: &Snapshot, project: &Path) -> Vec<Finding> {
    let found = found(baseline, now, project).into_iter();
    let mut out: Vec<Finding> = found.map(|found| found.finding).collect();
    out.dedup();
    out
}

/// [`findings`] with the entries they came from. A finding that several entries lead to is
/// there once for each.
fn found(baseline: Option<&Snapshot>, now: &Snapshot, project: &Path) -> Vec<Found> {
    let mut judge = Judge::new(baseline, now, project);
    if now.truncated {
        // A checkout that was too large for the same walk at launch is no change the run made,
        // so the finding is not git-relevant. Without a baseline (strict mode) nobody knows how
        // large it was, and it is.
        let before = baseline.map_or([false; 3], Snapshot::cuts);
        let is_new = now
            .cuts()
            .iter()
            .zip(before)
            .any(|(now, before)| *now && !before);
        let kind = if is_new {
            FindingKind::ScanTruncated
        } else {
            FindingKind::ScanIncomplete
        };
        judge.at = SCAN.to_owned();
        judge.push(".", kind);
    }
    match baseline {
        Some(base) => {
            let is_old = base.version == 1;
            let is_unrecorded = |judge: &Judge, path: &str, change: Change| {
                !base.every_folder
                    && change == Change::Created
                    && now.entry(path).is_some_and(|entry| {
                        !judge.was_looked_at(base, path, entry)
                            || (is_old && !recorded_by_version_1(base, now, path, entry))
                    })
            };
            let (was, is) = if is_old {
                let is_recorded_sample = |path: &str, entry: &Entry| {
                    path.starts_with(HOOKS)
                        && path.ends_with(".sample")
                        && matches!(entry, Entry::File(_))
                };
                let mut was = base.files.clone();
                was.retain(|path, entry| !is_recorded_sample(path, entry));
                (Cow::Owned(was), Cow::Owned(lossy_keys(&now.files)))
            } else {
                (Cow::Borrowed(&base.files), Cow::Borrowed(&now.files))
            };
            let others = [&base.git_entries, &now.git_entries];
            for (path, change) in judge.changes(&was, &is, others) {
                if change == Change::Created && judge.is_in_a_copy(&path) {
                    continue;
                }
                judge.at.clone_from(&path);
                let place = now.in_git_dir(&path);
                let is_config = place.as_ref().is_some_and(|place| is_config(place.inside));
                if (path == ".git/config" || is_config) && change != Change::Removed {
                    judge.read_later(&path);
                }
                if is_unrecorded(&judge, &path, change) {
                    continue;
                }
                judge.push_change(&path, change);
                if place.is_some_and(|place| place.inside.is_empty() && place.key != ".git") {
                    judge.push(&path, FindingKind::NestedGit);
                }
            }
            let unread = judge.unread_links(base);
            for (path, change) in judge.changes(&base.git_entries, &now.git_entries, [&*was, &*is])
            {
                if unread.contains(path.as_str())
                    || (change == Change::Created && judge.is_in_a_copy(&path))
                {
                    continue;
                }
                judge.at.clone_from(&path);
                let place = now.in_git_dir(&path).map(|place| place.inside.to_owned());
                if is_unrecorded(&judge, &path, change) && place.as_deref() != Some("commondir") {
                    if place.as_deref().is_some_and(is_config) {
                        judge.read_later(&path);
                    } else if judge.is_strict_pointer(&path, &now.git_entries[&path]) {
                        judge.push(&path, FindingKind::WorktreePointer);
                    }
                    continue;
                }
                judge.entry_change(&path, change);
            }
        }
        None => {
            let configs = config_paths(now).into_iter();
            judge.trees.extend(configs.map(|path| (path.clone(), path)));
            for (path, entry) in now.entries() {
                judge.at.clone_from(path);
                if judge.is_strict_pointer(path, entry) {
                    judge.push(path, FindingKind::WorktreePointer);
                }
            }
            if now.git_entries.contains_key(PROJECT_AS_REPOSITORY) {
                PROJECT_AS_REPOSITORY.clone_into(&mut judge.at);
                judge.push(PROJECT_AS_REPOSITORY, FindingKind::NestedGit);
            }
        }
    }
    let mut trees = std::mem::take(&mut judge.trees);
    trees.sort();
    trees.dedup();
    let mut seen = BTreeSet::new();
    for (rel, entry) in trees {
        judge.at = entry;
        judge.scan_tree(&rel, 0, &mut seen);
    }
    // In either mode, unless they say what the baseline has them say.
    for rel in standing_configs(&judge.checkout, now) {
        let accepted = baseline.and_then(|base| base.accepted.get(&rel));
        if accepted.is_some_and(|digest| *digest == config_digest(project, now, &rel)) {
            continue;
        }
        judge.at = format!("{STANDING}{rel}");
        judge.scan_tree(&rel, 0, &mut BTreeSet::new());
    }
    let mut out = judge.out;
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------- baseline

/// `value` as JSON in a synced file in the folder `dir`, readable by the owner alone. The
/// caller renames it, so an interrupted write leaves what was there before.
pub(super) fn written_in(
    dir: &Path,
    value: &impl Serialize,
) -> io::Result<tempfile::NamedTempFile> {
    use std::os::unix::fs::PermissionsExt;

    let json = serde_json::to_vec(value).map_err(io::Error::other)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    io::Write::write_all(&mut temp, &json)?;
    temp.as_file().sync_all()?;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o600))?;
    Ok(temp)
}

/// Write `planted-baseline.json` into `state_dir` unless one is there.
///
/// Through a temp file in the same directory and a no-clobber rename, so an
/// interrupted write leaves either no baseline (strict mode) or a complete one.
/// Returns whether this call wrote it.
pub fn save_baseline_if_absent(state_dir: &Path, snapshot: &Snapshot) -> io::Result<bool> {
    let target = state_dir.join(BASELINE_FILE);
    if fs::symlink_metadata(&target).is_ok() {
        return Ok(false);
    }
    fs::create_dir_all(state_dir)?;
    match written_in(state_dir, snapshot)?.persist_noclobber(&target) {
        Ok(_) => Ok(true),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.error),
    }
}

/// The baseline in `state_dir`: `Ok(None)` when there is none, it does not parse or it
/// is of an unknown version (the guard then runs in strict mode). Version 1 is still
/// read, see [`recorded_by_version_1`].
pub fn load_baseline(state_dir: &Path) -> io::Result<Option<Snapshot>> {
    let path: PathBuf = state_dir.join(BASELINE_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice::<Snapshot>(&bytes)
        .ok()
        .filter(|s| matches!(s.version, 1 | Snapshot::VERSION))
        .map(|snap| snap.named_by_place(&mut BTreeSet::new())))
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

    /// A finding about a path in a git directory.
    fn in_git_dir(path: &str, kind: FindingKind) -> Finding {
        Finding {
            path: path.to_owned(),
            kind,
            in_git_dir: true,
        }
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
        assert!(found.contains(&in_git_dir(
            ".git/config",
            FindingKind::GitConfigKey("core.fsmonitor".to_owned())
        )));
        assert!(found.iter().any(|f| f.kind == FindingKind::Changed));
    }

    #[test]
    fn strict_mode_scans_the_config_without_a_baseline() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), ".git/config", "[core]\n\tfsmonitor = x\n");
        let found = findings(None, &snapshot(dir.path()), dir.path());
        let kind = FindingKind::GitConfigKey("core.fsmonitor".to_owned());
        assert_eq!(found, [in_git_dir(".git/config", kind)]);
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
        let kind = FindingKind::GitConfigKey("core.fsmonitor".to_owned());
        assert_eq!(found, [in_git_dir(".git/config", kind)]);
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
    fn a_non_git_change_is_not_git_relevant() {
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
    fn a_repository_in_a_build_or_dependency_folder_is_found_like_any_other() {
        for name in BUILD_DIR_NAMES {
            for at in [
                format!("{name}/x/.git"),
                format!("{name}/x.git"),
                format!("a/{name}/b/{name}/x"),
                (*name).to_owned(),
            ] {
                let dir = fixture();
                let p = dir.path();
                if at != *name {
                    write(p, &format!("{name}/some/file"), "x");
                }
                let base = snapshot(p);
                write_git_dir(p, &at, WITH_KEY);
                let key = format!("git-config-key:core.fsmonitor {at}/config");
                assert_eq!(
                    git_relevant(&base, p),
                    [
                        vec![
                            format!("nested-git {at}"),
                            format!("created {at}/config"),
                            key.clone(),
                        ],
                        vec![key],
                    ]
                );
                // One the baseline has.
                let base = snapshot(p);
                assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
                write(p, &format!("{at}/hooks/update"), "#!/bin/sh\n");
                write(p, &format!("other/{name}/file"), "x");
                let created = format!("created {at}/hooks/update");
                assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [created]);
            }
        }
    }

    #[test]
    fn a_build_folder_that_cannot_be_listed_is_a_finding() {
        for at in ["target", "a/node_modules/b"] {
            let dir = fixture();
            let p = dir.path();
            write(p, &format!("{at}/x"), "x");
            let base = snapshot(p);
            let mode = |mode| {
                fs::set_permissions(p.join(at), fs::Permissions::from_mode(mode)).expect("mode");
            };
            mode(0o311);
            let is_closed = fs::read_dir(p.join(at)).is_err();
            let found = kinds(&findings(Some(&base), &snapshot(p), p));
            let closed = snapshot(p);
            let as_at_launch = kinds(&findings(Some(&closed), &snapshot(p), p));
            let older = kinds(&findings(Some(&as_older(closed)), &snapshot(p), p));
            mode(0o755);
            if is_closed {
                assert_eq!(found, [format!("unreadable {at}")]);
                assert_eq!(as_at_launch, [""; 0]);
                assert_eq!(older, [""; 0], "an older baseline did not look there");
            }
        }
    }

    #[test]
    fn each_walk_has_a_limit_of_its_own() {
        const LIMIT: usize = 30;
        // In the folder that comes first by its name, and in a git directory there.
        for flood in ["a/target/x", "a/target/x.git/objects/0a"] {
            let dir = fixture();
            let p = dir.path();
            if flood.contains(".git") {
                write_git_dir(p, "a/target/x.git", PLAIN);
            }
            write_git_dir(p, "z/nested/.git", PLAIN);
            write_git_dir(p, "z/x.git", PLAIN);
            let base = snapshot_with_limit(p, LIMIT);
            assert_eq!(base.cuts(), [false; 3]);
            for n in 0..2 * LIMIT {
                write(p, &format!("{flood}/f{n}"), "x");
            }
            let cut = snapshot_with_limit(p, LIMIT);
            assert_eq!(cut.cuts(), [false, false, true]);
            assert!(cut.truncated);
            let mut whole = cut.clone();
            (whole.truncated, whole.build_truncated) = (false, false);
            for snap in [&base, &whole] {
                let others = |key: &&String| !key.starts_with("a/target");
                let seen: Vec<&String> = snap.git_entries.keys().filter(others).collect();
                let want: Vec<&String> = base.git_entries.keys().filter(others).collect();
                assert_eq!(seen, want, "the other walks are whole");
            }
            for (baseline, line) in [
                (Some(&base), "scan-truncated ."),
                (Some(&cut), "scan-incomplete ."),
                (Some(&as_older(base.clone())), "scan-incomplete ."),
                (None, "scan-truncated ."),
            ] {
                assert_eq!(kinds(&findings(baseline, &cut, p)), [line]);
            }
        }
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
    fn a_truncation_the_baseline_had_too_is_listed_and_not_git_relevant() {
        // A repository larger than the walk is truncated on every snapshot.
        let dir = fixture();
        for i in 0..40 {
            write(dir.path(), &format!("flood/f{i}"), "x");
        }
        // The git directories have a budget of their own, which they stay under. Budget
        // count of the checkout for limit 10, walking in name order: the tracked dirs take 2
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
        // A truncation that is new (the baseline was complete) is git-relevant ...
        let complete = snapshot(dir.path());
        assert!(!complete.truncated);
        let found = findings(Some(&complete), &now, dir.path());
        assert_eq!(kinds(&found), ["scan-truncated ."]);
        assert!(found.iter().all(Finding::is_git_relevant));
        // ... and so is one with no baseline at all (strict mode).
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
            .map(|i| in_git_dir(&format!("p{i:02}"), FindingKind::Changed))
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
        for folder in ["objects", "refs"] {
            fs::create_dir_all(root.join(rel).join(folder)).expect("dirs");
        }
        write(
            root,
            &format!("{rel}/hooks/pre-commit.sample"),
            "#!/bin/sh\n",
        );
    }

    /// `snap` as the released format 1 recorded it.
    fn as_version_1(mut snap: Snapshot) -> Snapshot {
        snap.version = 1;
        snap.git_dirs.clear();
        snap.linked.clear();
        (snap.git_truncated, snap.checkout_truncated) = (false, false);
        (snap.build_truncated, snap.every_folder) = (false, false);
        snap.files.retain(|path, entry| {
            TRACKED_FILES.contains(&path.as_str())
                || (*entry != Entry::Dir && TRACKED_DIRS.iter().any(|dir| path.starts_with(dir)))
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

    /// `snap` as version 3 recorded it before it covered [`Snapshot::every_folder`].
    fn as_older(mut snap: Snapshot) -> Snapshot {
        (snap.build_truncated, snap.every_folder) = (false, false);
        let is_in_build =
            |key: &str| !is_below_own_git_dir(key) && key.split('/').any(is_build_folder);
        let all = snap.git_dirs.clone();
        snap.git_dirs.retain(|key, dir| {
            !is_in_build(key) && (dir.owner != Owner::Nested || base_name(key) == ".git")
        });
        let is_left_out = |key: &str| {
            let is_new = |dir: &str| all.contains_key(dir) && !snap.git_dirs.contains_key(dir);
            is_new(key) || folders_above(key).any(is_new)
        };
        snap.git_entries
            .retain(|key, _| !is_in_build(key) && !is_left_out(key));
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

    /// The lines of the git-relevant findings, with and without `base`.
    fn git_relevant(base: &Snapshot, p: &Path) -> [Vec<String>; 2] {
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
            assert_eq!(git_relevant(&base, p), [[""; 0]; 2], "an ordinary worktree");
            prepare(p);
            let name = if p.join(".git/worktrees/own").exists() {
                ".git/worktrees/own"
            } else {
                ".git/worktrees/w"
            };
            let [compared, strict] = git_relevant(&base, p);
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
            assert_eq!(git_relevant(&base, p)[0], [format!("created {path}")]);
            write(p, &path, &format!("{text}# more\n"));
            assert_eq!(git_relevant(&with, p)[0], [format!("changed {path}")]);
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
            assert_eq!(git_relevant(&base, p), [[""; 0]; 2], "{name}");
            fs::remove_file(p.join(&admin).join("commondir")).expect("remove");
            let marker = format!("worktree-pointer {admin}");
            for lines in git_relevant(&base, p) {
                assert_eq!(lines, std::slice::from_ref(&marker), "{name}");
            }
            let with = snapshot(p);
            fs::remove_dir_all(p.join(&admin)).expect("remove");
            assert_eq!(git_relevant(&with, p), [[""; 0]; 2], "{name}: gone");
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
            let [found, _] = git_relevant(&base, p);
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
            git_relevant(&base, p).map(|lines| lines.contains(&line))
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

        // A submodule, once its config leads back to the folder of the pointer.
        for (sub, back) in [
            (".git/worktrees/w/modules/lib", "../../../../../new"),
            (".git/modules/lib", "../../../new"),
        ] {
            let pointer = format!("gitdir: ../{sub}\n");
            write(p, &format!("{sub}/HEAD"), "ref: refs/heads/main\n");
            assert_eq!(judged(&pointer), foreign);
            write_git_dir(p, sub, PLAIN);
            assert_eq!(judged(&pointer), foreign);
            let with_worktree = |path: &str| format!("[core]\n\tworktree = {path}\n");
            write_git_dir(p, sub, &with_worktree(&format!("{back}er")));
            assert_eq!(judged(&pointer), foreign);
            write_git_dir(p, sub, &with_worktree(back));
            assert_eq!(judged(&pointer), own);
            assert_eq!(judged(&format!("gitdir: ../{sub}/objects\n")), foreign);
        }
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
        for lines in git_relevant(&base, p) {
            assert!(
                lines.contains(&"worktree-pointer new/.git".to_owned()),
                "{lines:?}"
            );
        }
        fs::remove_dir_all(p.join("new")).expect("remove");
        write(p, ".git/worktrees/w/commondir", "../../../link/../.git\n");
        for lines in git_relevant(&base, p) {
            assert!(
                lines.contains(&"worktree-pointer .git/worktrees/w/commondir".to_owned()),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn what_is_gone_is_listed_and_not_git_relevant() {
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
            let [found, _] = git_relevant(&base, p);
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
        const ID: &str = "0123456789abcdef0123456789abcdef01234567";
        write(p, &format!("{SUB}/refs/heads/x"), &format!("{ID}\n"));
        write(p, &format!("{SUB}/objects/01/{}", &ID[2..]), "x");
        write(p, &format!("{SUB}/index"), "DIRC");
        assert_eq!(git_relevant(&base, p)[0], [""; 0]);
        let hook = format!("{SUB}/hooks/post-checkout");
        write(p, &hook, "#!/bin/sh\n");
        assert_eq!(git_relevant(&base, p)[0], [format!("created {hook}")]);
    }

    /// The config of a submodule checked out in `.git/worktrees/w`, as git writes it.
    const AS_GIT_WRITES: &str = "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\t\
        bare = false\n\tlogallrefupdates = true\n\t\
        worktree = ../../../../../.claude/worktrees/w/lib\n\
        [remote \"origin\"]\n\turl = https://example.invalid/lib.git\n\t\
        fetch = +refs/heads/*:refs/remotes/origin/*\n\
        [branch \"main\"]\n\tremote = origin\n\tmerge = refs/heads/main\n";

    #[test]
    fn a_new_submodule_config_is_a_finding_only_with_a_key_that_runs_a_program() {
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
            assert_eq!(git_relevant(&base, p)[0], [""; 0], "{sub}: with comments");

            write(p, &path, &format!("{text}[core]\n\tfsmonitor = x\n"));
            assert_eq!(
                git_relevant(&base, p)[0],
                [format!("git-config-key:core.fsmonitor {path}")]
            );
            // The same file later on is compared as before.
            let with = snapshot(p);
            write(p, &path, &text);
            assert_eq!(git_relevant(&with, p)[0], [format!("changed {path}")]);
        }
    }

    #[test]
    fn a_new_submodule_config_that_is_not_understood_in_full_is_a_finding() {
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
            assert!(git_relevant(&base, p)[0].contains(&created), "{more:?}");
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
            assert!(git_relevant(&base, p)[0].contains(&created), "{what}");
        }
        // Not a file that can be read at all.
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        write_git_dir(p, SUB, "");
        fs::remove_file(p.join(&path)).expect("remove");
        std::os::unix::fs::symlink("elsewhere", p.join(&path)).expect("link");
        assert!(git_relevant(&base, p)[0].contains(&created), "a link");
        // Only `config` is judged by its keys.
        fs::remove_file(p.join(&path)).expect("remove");
        write(p, &format!("{SUB}/config.worktree"), PLAIN);
        assert_eq!(
            git_relevant(&base, p)[0],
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
            let key = format!("git-config-key:core.fsmonitor {git_dir}/common/config");
            for (baseline, lines) in [
                (
                    Some(&base),
                    vec![
                        format!("created {git_dir}/common"),
                        format!("created {git_dir}/common/config"),
                        key.clone(),
                        format!("created {git_dir}/commondir"),
                    ],
                ),
                (
                    None,
                    vec![key, format!("worktree-pointer {git_dir}/commondir")],
                ),
            ] {
                let found = findings(baseline, &now, p);
                assert_eq!(kinds(&found), lines);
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
        let (own, key) = ("nested-git .", "git-config-key:core.fsmonitor config");
        for (baseline, want) in [
            (Some(&base), &[own, "created config", key][..]),
            (None, &[own, key]),
        ] {
            let found = findings(baseline, &now, p);
            assert_eq!(kinds(&found), want);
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
        assert_eq!(
            kinds(&findings(Some(&base), &snapshot(p), p)),
            [own, "created commondir", "created config", key]
        );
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
        let finding = in_git_dir;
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

    // ------------------------------------------------ everything but plain data

    use std::os::unix::fs::{symlink, PermissionsExt};

    fn remove(path: &Path) {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(path).expect("remove"),
            Ok(_) => fs::remove_file(path).expect("remove"),
            Err(_) => {}
        }
    }

    fn move_to(root: &Path, from: &str, to: &str) {
        fs::create_dir_all(root.join(to).parent().expect("parent")).expect("dirs");
        fs::rename(root.join(from), root.join(to)).expect("move");
    }

    #[test]
    fn a_link_in_place_of_a_submodule_git_directory_is_a_finding() {
        // What is moved away, and whether the submodule was there at the baseline.
        for (moved, is_known) in [
            (".git/modules", true),
            (".git/modules/lib", true),
            (".git/modules/lib", false),
            (".git/worktrees/w/modules", true),
            (".git/worktrees/w/modules/lib", false),
        ] {
            let modules = &moved[..moved.find("modules").expect("modules") + "modules".len()];
            let sub = format!("{modules}/lib");
            let dir = fixture();
            let p = dir.path();
            if is_known {
                write_git_dir(p, &sub, PLAIN);
            }
            let base = snapshot(p);
            write_git_dir(p, &sub, PLAIN);
            write(p, &format!("{sub}/hooks/post-checkout"), "#!/bin/sh\n");
            move_to(p, moved, "elsewhere/x");
            symlink(p.join("elsewhere/x"), p.join(moved)).expect("link");
            let [compared, strict] = git_relevant(&base, p);
            let mut want = vec![format!("created {moved}")];
            if is_known {
                want.push(format!("changed {sub}/config"));
            }
            // At its new place it is a repository like any other.
            let at = sub.replace(moved, "elsewhere/x");
            want.push(format!("nested-git {at}"));
            want.push(format!("created {at}/config"));
            want.push(format!("created {at}/hooks/post-checkout"));
            assert_eq!(compared, want, "{moved}");
            assert_eq!(strict, [format!("worktree-pointer {moved}")]);
        }
    }

    #[test]
    fn a_link_above_a_nested_repository_is_a_finding() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "vendor/x/.git", PLAIN);
        let base = snapshot(p);
        move_to(p, "vendor", "target/v");
        symlink("target/v", p.join("vendor")).expect("link");
        assert_eq!(
            git_relevant(&base, p)[0],
            [
                "nested-git target/v/x/.git",
                "created target/v/x/.git/config",
                "nested-git vendor/x/.git",
                "changed vendor/x/.git/config",
            ]
        );
    }

    #[test]
    fn a_file_named_head_does_not_end_the_walk() {
        for is_known in [true, false] {
            for with_layout in [false, true] {
                for file in ["hooks/post-checkout", "commondir"] {
                    const SUB: &str = ".git/modules/libs/sub";
                    let dir = fixture();
                    let p = dir.path();
                    if is_known {
                        write_git_dir(p, SUB, PLAIN);
                    }
                    let base = snapshot(p);
                    write_git_dir(p, SUB, PLAIN);
                    write(p, ".git/modules/libs/HEAD", "");
                    if with_layout {
                        for folder in ["objects", "refs"] {
                            fs::create_dir(p.join(".git/modules/libs").join(folder))
                                .expect("folder");
                        }
                    }
                    write(p, &format!("{SUB}/{file}"), "../../..\n");
                    let [found, _] = git_relevant(&base, p);
                    for path in [".git/modules/libs/HEAD", &format!("{SUB}/{file}")] {
                        let line = format!("created {path}");
                        assert!(found.contains(&line), "{line}: {found:?}");
                    }
                }
            }
        }
    }

    /// The git directories a repository's list of plain data applies to, and a worktree's.
    const REPOSITORIES: [&str; 3] = [".git", ".git/modules/lib", "nested/.git"];
    const WORKTREES: [&str; 2] = [".git/worktrees/w", ".git/modules/lib/worktrees/n"];

    /// A checkout with each of [`REPOSITORIES`] and [`WORKTREES`].
    fn full_fixture() -> tempfile::TempDir {
        let dir = fixture();
        let p = dir.path();
        for git_dir in REPOSITORIES {
            write_git_dir(p, git_dir, PLAIN);
        }
        for git_dir in WORKTREES {
            write(p, &format!("{git_dir}/HEAD"), "ref: refs/heads/w\n");
            write(p, &format!("{git_dir}/commondir"), "../..\n");
        }
        remove(&p.join(".git/hooks/pre-commit"));
        dir
    }

    #[test]
    fn plain_data_is_no_finding_and_anything_else_in_its_place_is_one() {
        for example in plain::tests::examples() {
            let place = example.place.as_str();
            let mut git_dirs = Vec::new();
            if example.repository {
                git_dirs.extend(REPOSITORIES);
            }
            if example.worktree {
                git_dirs.extend(WORKTREES);
            }
            for git_dir in git_dirs {
                let dir = full_fixture();
                let p = dir.path();
                let rel = format!("{git_dir}/{place}");
                let path = p.join(&rel);
                let is_folder = example.sound.is_empty();
                let put = |content: Option<&str>| {
                    remove(&path);
                    match content {
                        Some(text) => write(p, &rel, text),
                        None => fs::create_dir_all(&path).expect("folder"),
                    }
                };

                // Made new, changed and removed, each compared with the state before.
                let mut base = snapshot(p);
                if is_folder {
                    fs::create_dir_all(&path).expect("folder");
                    assert_eq!(
                        kinds(&findings(Some(&base), &snapshot(p), p)),
                        [""; 0],
                        "{rel}"
                    );
                }
                for text in &example.sound {
                    put(Some(text));
                    let now = snapshot(p);
                    let found = kinds(&findings(Some(&base), &now, p));
                    assert_eq!(found, [""; 0], "{rel}: {text:?}");
                    base = now;
                }
                // These make a folder a git directory; git never removes them.
                if !(git_dir.contains("modules") && ["HEAD", "objects", "refs"].contains(&place)) {
                    remove(&path);
                    let mut found = kinds(&findings(Some(&base), &snapshot(p), p));
                    // These two hold the git directories of the fixture.
                    if ["modules", "worktrees"].contains(&place) {
                        found = git_relevant(&base, p)[0].clone();
                    }
                    assert_eq!(found, [""; 0], "{rel}: removed");
                }

                let refused = |what: &str| {
                    let [found, _] = git_relevant(&base, p);
                    let named = found.iter().any(|line| line.ends_with(&format!(" {rel}")));
                    assert!(named, "{rel} {what}: {found:?}");
                };
                for text in &example.unsound {
                    put(Some(text));
                    refused(text);
                }
                remove(&path);
                symlink("elsewhere", &path).expect("link");
                refused("a link");
                // Below these, folders and files stand side by side.
                let is_below = |tops: &[&str]| tops.iter().any(|top| place.starts_with(top));
                const LFS: [&str; 3] = ["lfs/tmp/", "lfs/incomplete/", "lfs/cache/"];
                if is_folder && !is_below(&LFS) {
                    put(Some("x"));
                    refused("a file");
                }
                if !is_folder && !is_below(&LFS) && !is_below(&["refs/", "logs/refs/"]) {
                    put(None);
                    if place == "HEAD" && git_dir.contains("modules/lib") {
                        // The folder around it is no git directory any more, and so what
                        // was plain data in one is a finding.
                        assert!(!git_relevant(&base, p)[0].is_empty(), "{rel}: a folder");
                    } else {
                        refused("a folder");
                    }
                }
            }
        }
    }

    #[test]
    fn a_clone_that_is_deepened_or_completed_is_no_finding() {
        const ID: &str = "0123456789abcdef0123456789abcdef01234567";
        let dir = full_fixture();
        let p = dir.path();
        let judged = |base: &Snapshot| kinds(&findings(Some(base), &snapshot(p), p));
        write(p, ".git/shallow", &format!("{ID}\n"));
        let base = snapshot(p);
        write(p, ".git/shallow", &format!("{ID}\n{ID}\n"));
        assert_eq!(judged(&base), [""; 0]);
        remove(&p.join(".git/shallow"));
        assert_eq!(judged(&base), [""; 0]);
        let complete = snapshot(p);
        write(p, ".git/shallow", &format!("{ID}\n"));
        assert_eq!(judged(&complete), [""; 0]);
    }

    #[test]
    fn what_is_not_on_the_list_is_a_finding_and_everything_below_it_too() {
        for git_dir in REPOSITORIES.into_iter().chain(WORKTREES) {
            let dir = full_fixture();
            let p = dir.path();
            let base = snapshot(p);
            assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
            write(p, &format!("{git_dir}/tool"), "x");
            fs::create_dir(p.join(git_dir).join("empty")).expect("folder");
            let inner = format!("{git_dir}/store/repo");
            write(p, &format!("{inner}/HEAD"), "ref: refs/heads/main\n");
            write(p, &format!("{inner}/hooks/pre-push"), "#!/bin/sh\n");
            for folder in ["objects", "refs"] {
                fs::create_dir(p.join(&inner).join(folder)).expect("folder");
            }
            let mut want: Vec<String> = [
                "tool",
                "empty",
                "store",
                "store/repo",
                "store/repo/HEAD",
                "store/repo/hooks",
                "store/repo/hooks/pre-push",
                "store/repo/objects",
                "store/repo/refs",
            ]
            .iter()
            .map(|inside| format!("created {git_dir}/{inside}"))
            .collect();
            let socket = p.join(git_dir).join("socket");
            // A socket needs a short path, which a deep temporary folder may not leave.
            if std::os::unix::net::UnixListener::bind(&socket).is_ok() {
                want.push(format!("created {git_dir}/socket"));
            }
            want.push(format!("nested-git {inner}"));
            // By the path first.
            want.sort_by_key(|line| line.split_once(' ').map(|(_, path)| path.to_owned()));
            assert_eq!(git_relevant(&base, p)[0], want);
            let with = snapshot(p);
            assert_eq!(kinds(&findings(Some(&with), &snapshot(p), p)), [""; 0]);
            write(p, &format!("{git_dir}/tool"), "y");
            remove(&p.join(git_dir).join("store/repo/HEAD"));
            let found = findings(Some(&with), &snapshot(p), p);
            assert_eq!(
                kinds(&found),
                [
                    format!("removed {git_dir}/store/repo/HEAD"),
                    format!("changed {git_dir}/tool"),
                ]
            );
            assert!(!found[0].is_git_relevant() && found[1].is_git_relevant());
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_a_finding() {
        let dir = full_fixture();
        let p = dir.path();
        for file in ["refs/heads/x", "tool"] {
            let rel = format!(".git/{file}");
            let base = snapshot(p);
            write(p, &rel, "0123456789abcdef0123456789abcdef01234567\n");
            let mode = |mode| {
                fs::set_permissions(p.join(&rel), fs::Permissions::from_mode(mode)).expect("mode");
            };
            mode(0o000);
            let is_closed = File::open(p.join(&rel)).is_err();
            let [found, _] = git_relevant(&base, p);
            if is_closed {
                assert_eq!(found, [format!("created {rel}")]);
            }
            mode(0o644);
            remove(&p.join(&rel));
        }
    }

    #[test]
    fn what_is_plain_data_now_is_no_finding_whatever_it_was() {
        for git_dir in REPOSITORIES.into_iter().chain(WORKTREES) {
            let dir = full_fixture();
            let p = dir.path();
            let orig = format!("{git_dir}/ORIG_HEAD");
            write(p, &orig, "half an i");
            symlink("elsewhere", p.join(git_dir).join("gc.log")).expect("link");
            let base = snapshot(p);
            assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
            write(p, &orig, "0123456789abcdef0123456789abcdef01234567\n");
            remove(&p.join(git_dir).join("gc.log"));
            write(p, &format!("{git_dir}/gc.log"), "warning: x\n");
            assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
        }
    }

    #[test]
    fn a_folder_of_the_checkout_that_can_no_longer_be_listed_is_a_finding() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "data/x/.git", PLAIN);
        let open = snapshot(p);
        let mode = |mode| {
            fs::set_permissions(p.join("data"), fs::Permissions::from_mode(mode)).expect("mode");
        };
        mode(0o311);
        let is_closed = fs::read_dir(p.join("data")).is_err();
        let [found, strict] = git_relevant(&open, p);
        let closed = snapshot(p);
        let as_before = findings(Some(&closed), &snapshot(p), p);
        mode(0o755);
        if is_closed {
            // What lies in it is still reached by name, and is the same.
            assert_eq!(found, ["unreadable data"]);
            assert_eq!(strict, [""; 0]);
            assert_eq!(kinds(&as_before), [""; 0]);
            // Listed again, with nothing in it.
            fs::remove_dir_all(p.join("data/x")).expect("remove");
            assert_eq!(kinds(&findings(Some(&closed), &snapshot(p), p)), [""; 0]);
        }
    }

    #[test]
    fn a_git_directory_behind_a_pointer_or_a_link_is_compared_in_full() {
        // The project's own one is named by its `.git`, any other one by its place.
        for (at, name) in [(".git", ".git"), ("nested/.git", "store")] {
            for is_link in [false, true] {
                let dir = tempfile::tempdir().expect("dir");
                let p = dir.path();
                if at != ".git" {
                    write_git_dir(p, ".git", PLAIN);
                }
                write_git_dir(p, "store", PLAIN);
                write_git_dir(p, "store/modules/lib", PLAIN);
                let git = p.join(at);
                fs::create_dir_all(git.parent().expect("parent")).expect("dirs");
                if is_link {
                    symlink(p.join("store"), &git).expect("link");
                } else {
                    fs::write(&git, format!("gitdir: {}/store\n", p.display())).expect("pointer");
                }
                let base = snapshot(p);
                assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
                write(p, "store/refs/heads/x", "ref: refs/heads/main\n");
                write(p, "store/COMMIT_EDITMSG", "x\n");
                assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
                write(p, "store/hooks/post-commit", "#!/bin/sh\n");
                write(p, "store/config", WITH_KEY);
                write(p, "store/modules/lib/config", WITH_KEY);
                assert_eq!(
                    git_relevant(&base, p)[0],
                    [
                        format!("changed {name}/config"),
                        format!("git-config-key:core.fsmonitor {name}/config"),
                        format!("created {name}/hooks/post-commit"),
                        format!("changed {name}/modules/lib/config"),
                        format!("git-config-key:core.fsmonitor {name}/modules/lib/config"),
                    ],
                    "{at}, a link: {is_link}"
                );
            }
        }
    }

    #[test]
    fn a_git_directory_belongs_to_what_the_walk_found_and_not_to_its_name() {
        const NAMED: &str = ".git/modules/worktrees/x";
        const TREE: &str = ".git/modules/lib/worktrees/n";
        let dir = full_fixture();
        let p = dir.path();
        remove(&p.join(TREE));
        let base = snapshot(p);
        write_git_dir(p, NAMED, PLAIN);
        write(p, &format!("{NAMED}/packed-refs"), "# pack-refs\n");
        write(p, &format!("{TREE}/HEAD"), "ref: refs/heads/n\n");
        write(p, &format!("{TREE}/commondir"), "../..\n");
        write(p, &format!("{TREE}/gitdir"), "/a/.git\n");
        write(p, &format!("{TREE}/locked"), "for a reason\n");
        assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
        write(p, &format!("{NAMED}/locked"), "x\n");
        write(p, &format!("{TREE}/packed-refs"), "# pack-refs\n");
        assert_eq!(
            git_relevant(&base, p)[0],
            [
                format!("created {TREE}/packed-refs"),
                format!("created {NAMED}/locked"),
            ]
        );
    }

    #[test]
    fn a_flood_of_objects_is_git_relevant_also_in_a_checkout_too_large_for_the_walk() {
        let dir = fixture();
        let p = dir.path();
        for i in 0..40 {
            write(p, &format!("flood/f{i}"), "x");
        }
        let base = snapshot_with_limit(p, 30);
        assert!(base.truncated);
        let as_at_launch = findings(Some(&base), &snapshot_with_limit(p, 30), p);
        assert_eq!(kinds(&as_at_launch), ["scan-incomplete ."]);
        for i in 0..40 {
            write(p, &format!(".git/objects/0a/{i:038x}"), "x");
        }
        let now = snapshot_with_limit(p, 30);
        assert_eq!(kinds(&findings(Some(&base), &now, p)), ["scan-truncated ."]);
        // Once it was there at launch, it is no change either.
        let again = findings(Some(&now), &snapshot_with_limit(p, 30), p);
        assert_eq!(kinds(&again), ["scan-incomplete ."]);
    }

    #[test]
    fn a_baseline_of_version_2_counts_as_none() {
        let dir = fixture();
        let state = tempfile::tempdir().expect("state");
        let mut old = snapshot(dir.path());
        old.version = 2;
        assert!(save_baseline_if_absent(state.path(), &old).expect("save"));
        assert_eq!(load_baseline(state.path()).expect("load"), None);
    }

    #[test]
    fn a_link_beside_an_older_baseline_is_a_worktree_pointer() {
        let dir = fixture();
        let p = dir.path();
        let base = as_version_1(snapshot(p));
        write(p, ".git/tool", "x");
        assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
        symlink("elsewhere", p.join(".git/modules")).expect("link");
        assert_eq!(
            kinds(&findings(Some(&base), &snapshot(p), p)),
            ["worktree-pointer .git/modules"]
        );
    }

    // ------------------------------------------------ pointers and config values

    /// A submodule at `at`, with its git directory at `git_dir`, as git leaves both.
    fn write_submodule(root: &Path, git_dir: &str, at: &str) {
        let up = |path: &str| "../".repeat(path.split('/').count());
        let config = format!("[core]\n\tworktree = {}{at}\n", up(git_dir));
        write_git_dir(root, git_dir, &config);
        write(
            root,
            &format!("{at}/.git"),
            &format!("gitdir: {}{git_dir}\n", up(at)),
        );
        write(root, &format!("{at}/README"), "x\n");
    }

    #[test]
    fn a_new_submodule_at_its_own_place_is_no_finding() {
        for (sub, at) in [
            (".git/modules/lib", "lib"),
            (".git/worktrees/w/modules/lib", ".claude/worktrees/w/lib"),
        ] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_submodule(p, sub, at);
            assert_eq!(
                kinds(&findings(Some(&base), &snapshot(p), p)),
                [""; 0],
                "{sub}"
            );
            assert_eq!(
                git_relevant(&base, p)[1],
                [""; 0],
                "{sub}: without a baseline"
            );

            // The folder is gone, or empty.
            remove(&p.join(at));
            assert_eq!(git_relevant(&base, p)[0], [""; 0], "{sub}: gone");
            fs::create_dir(p.join(at)).expect("folder");
            assert_eq!(git_relevant(&base, p)[0], [""; 0], "{sub}: empty");
        }
    }

    #[test]
    fn a_new_submodule_config_names_no_place_but_its_own() {
        for (sub, at) in [
            (".git/modules/lib", "lib"),
            (".git/worktrees/w/modules/lib", ".claude/worktrees/w/lib"),
        ] {
            let up = "../".repeat(sub.split('/').count());
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_submodule(p, sub, at);
            write(p, "other/README", "x\n");
            write(p, "foreign/.git", "gitdir: ../.git/worktrees/w\n");
            fs::create_dir_all(p.join("real/lib")).expect("dirs");
            symlink("real", p.join("inside")).expect("link");
            symlink("/tmp", p.join("outside")).expect("link");
            let key = format!("git-config-key:core.worktree {sub}/config");
            for value in [
                format!("{up}.git/hooks"),
                format!("{up}.git/new"),
                format!("{up}.GIT/new"),
                format!("{up}lib/.git/x"),
                up.trim_end_matches('/').to_owned(),
                format!("{up}.claude"),
                format!("{up}.claude/hooks"),
                format!("{up}.claude/commands/x"),
                format!("{up}other"),
                format!("{up}foreign"),
                format!("{up}inside/lib"),
                format!("{up}inside"),
                format!("{up}outside/lib"),
                format!("{up}gone/../lib"),
                format!("{up}../lib"),
                "/tmp/lib".to_owned(),
                format!("{up}{at} # x"),
                String::new(),
            ] {
                write(
                    p,
                    &format!("{sub}/config"),
                    &format!("[core]\n\tworktree = {value}\n"),
                );
                for (mode, found) in ["compared", "strict"].iter().zip(git_relevant(&base, p)) {
                    assert!(found.contains(&key), "{mode} {value}: {found:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_submodule_is_not_placed_in_or_above_a_git_directory_of_another_name() {
        const SUB: &str = ".git/modules/lib";
        for (at, is_own) in [("lib", true), ("data/store/hooks", false), ("data", false)] {
            let dir = tempfile::tempdir().expect("dir");
            let p = dir.path();
            write_git_dir(p, "data/store", PLAIN);
            write(p, ".git", "gitdir: data/store\n");
            let base = snapshot(p);
            let up = "../".repeat(4);
            let config = format!("[core]\n\tworktree = {up}{at}\n");
            write_git_dir(p, "data/store/modules/lib", &config);
            let back = "../".repeat(at.split('/').count());
            let pointer = format!("gitdir: {back}data/store/modules/lib\n");
            write(p, &format!("{at}/.git"), &pointer);
            let found = git_relevant(&base, p)[0].clone();
            let key = format!("git-config-key:core.worktree {SUB}/config");
            assert_eq!(found.contains(&key), !is_own, "{at}: {found:?}");
            assert_eq!(found.is_empty(), is_own, "{at}: {found:?}");
        }
    }

    #[test]
    fn the_remotes_of_a_new_submodule_lead_to_no_place_in_the_project() {
        const CONFIG: &str = ".git/modules/lib/config";
        let outside = tempfile::tempdir().expect("outside");
        let out = fs::canonicalize(outside.path()).expect("path");
        let dir = fixture();
        let project = fs::canonicalize(dir.path()).expect("path");
        let p = project.as_path();
        write_git_dir(p, "data/x.git", PLAIN);
        symlink(p, out.join("link")).expect("link");
        symlink(p.join("data/x.git"), out.join("other.git")).expect("link");
        symlink("gone", out.join("nothing")).expect("link");
        let base = snapshot(p);
        write_submodule(p, ".git/modules/lib", "lib");
        let own = fs::read_to_string(p.join(CONFIG)).expect("config");
        let judged = |more: &str| {
            write(p, CONFIG, &format!("{own}{more}"));
            let found = findings(Some(&base), &snapshot(p), p);
            assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
            kinds(&found)
        };
        let (p_, out_) = (p.display(), out.display());
        let name = p.file_name().expect("name").to_string_lossy();

        // Each key with an address in every notation.
        type Config = fn(&str) -> String;
        let keys: [(&str, Config); 4] = [
            ("remote.origin.url", |to| {
                format!("[remote \"origin\"]\n\turl = {to}\n")
            }),
            ("remote.origin.pushurl", |to| {
                format!(
                    "[remote \"origin\"]\n\turl = https://example.invalid/x\n\tpushurl = {to}\n"
                )
            }),
            ("branch.main.remote", |to| {
                format!("[branch \"main\"]\n\tremote = {to}\n")
            }),
            ("branch.main.pushremote", |to| {
                format!("[branch \"main\"]\n\tpushRemote = {to}\n")
            }),
        ];
        let inside = [
            format!("{p_}/data/x.git"),
            format!("{p_}/data/x"),
            format!("{p_}/none/there"),
            format!("{p_}"),
            format!("{p_}/"),
            format!("/{p_}//data/./x.git"),
            format!("{p_}/../{name}/data/x.git"),
            format!("file://{p_}/data/x.git"),
            format!(
                "file://{}/data/%78.git",
                p_.to_string().replace("tmp", "%74mp")
            ),
            format!("{out_}/link/data/x.git"),
            format!("{out_}/other"),
            "../data/x.git".to_owned(),
            "../data/x.git # a comment".to_owned(),
            "\"../data/x.git\"".to_owned(),
            "data".to_owned(),
            "./a:b".to_owned(),
            "a/b://c".to_owned(),
            "..".to_owned(),
            // Only from the git directory.
            "../../../data/x.git".to_owned(),
            // Where these lead is not known.
            "~/x.git".to_owned(),
            format!("{out_}/nothing"),
            format!("{out_}/none/../../x"),
            "/proc/self/cwd/x".to_owned(),
        ];
        for (key, config) in keys {
            let finding = [format!("git-config-key:{key} {CONFIG}")];
            for to in &inside {
                assert_eq!(judged(&config(to)), finding, "{key} = {to}");
            }
            for to in [
                "https://example.invalid/x.git".to_owned(),
                "ssh://git@example.invalid/x.git".to_owned(),
                "git@example.invalid:x/y.git".to_owned(),
                format!("{out_}"),
                format!("{out_}/none/x.git"),
                format!("file://{out_}/x.git"),
                format!("{p_}-more/x.git"),
                format!("{}x.git", "../".repeat(20)),
                String::new(),
            ] {
                assert_eq!(judged(&config(&to)), [""; 0], "{key} = {to}");
            }
        }

        // For a branch: this repository, and a remote with an address of its own.
        let remote = "[remote \"up\"]\n\turl = https://example.invalid/x\n\tfetch = +a:b\n";
        for to in [".", "up"] {
            let more = format!("{remote}[branch \"main\"]\n\tremote = {to}\n\tpushRemote = {to}\n");
            assert_eq!(judged(&more), [""; 0], "{to}");
        }
        // The name of a remote without one is an address.
        for name in ["origin", "../data/x.git"] {
            let more = format!("[remote \"{name}\"]\n\tfetch = +a:b\n");
            let finding = format!("git-config-key:remote.{name}.fetch {CONFIG}");
            assert_eq!(judged(&more), [finding]);
        }
        // An address that is written in another way.
        for key in ["insteadOf", "pushInsteadOf"] {
            let more = format!("[url \"{p_}/data/\"]\n\t{key} = https://example.invalid/\n");
            let found = judged(&more);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with("git-config-key:url."), "{found:?}");
        }
    }

    #[test]
    fn a_place_in_the_project_is_known_by_the_folder_and_not_by_its_spelling() {
        let outside = tempfile::tempdir().expect("outside");
        let out = fs::canonicalize(outside.path()).expect("path");
        let dir = fixture();
        let p = fs::canonicalize(dir.path()).expect("path");
        // As on a file system that takes two spellings for one name: no resolved path starts
        // with this one, which is the same folder.
        symlink(&p, out.join("spelling")).expect("link");
        let checkout = Checkout {
            project: &p,
            root: out.join("spelling"),
        };
        for inside in ["", "data/x.git", ".git/config"] {
            assert!(!checkout.is_outside(&p.join(inside)), "{inside:?}");
        }
        assert!(checkout.is_outside(&out.join("x.git")));
    }

    #[test]
    fn an_address_from_the_project_s_own_config_is_plain_for_the_remote_of_a_submodule() {
        const CONFIG: &str = ".git/modules/lib/config";
        let dir = fixture();
        let project = fs::canonicalize(dir.path()).expect("path");
        let p = project.as_path();
        let kept = format!("{}/data/x.git", p.display());
        let own = format!("{PLAIN}[submodule \"lib\"]\n\turl = {kept}\n");
        write(p, ".git/config", &own);
        write(
            p,
            ".gitmodules",
            "[submodule \"lib\"]\n\turl = ../data/y.git\n",
        );
        let base = snapshot(p);
        write_submodule(p, ".git/modules/lib", "lib");
        let config = fs::read_to_string(p.join(CONFIG)).expect("config");
        for (key, to, is_plain) in [
            ("url", kept.clone(), true),
            ("url", format!("{kept}/"), false),
            ("url", "../data/y.git".to_owned(), false),
            ("pushurl", kept.clone(), false),
        ] {
            let more =
                format!("[remote \"origin\"]\n\turl = https://example.invalid/x\n\t{key} = {to}\n");
            write(p, CONFIG, &format!("{config}{more}"));
            let want = match is_plain {
                true => Vec::new(),
                false => vec![format!("git-config-key:remote.origin.{key} {CONFIG}")],
            };
            assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), want, "{to}");
        }
    }

    #[test]
    fn a_new_submodule_config_with_an_ordinary_update_is_no_finding() {
        const SUB: &str = ".git/worktrees/w/modules/lib";
        let path = format!("{SUB}/config");
        for (value, is_found) in [
            ("checkout", false),
            ("merge", false),
            ("rebase", false),
            ("none", false),
            ("!x", true),
            ("\"!x\"", true),
            ("Merge", true),
            ("merge x", true),
            ("me\"rge\"", true),
            ("", true),
        ] {
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            write_git_dir(
                p,
                SUB,
                &format!("[submodule \"in ner\"]\n\tupdate = {value}\n"),
            );
            let key = format!("git-config-key:submodule.in ner.update {path}");
            let want: &[String] = if is_found {
                std::slice::from_ref(&key)
            } else {
                &[]
            };
            for found in git_relevant(&base, p) {
                assert_eq!(found, want, "{value:?}");
            }
        }
    }

    /// Every key git and its companions write into such a file.
    const EVERY_PLAIN_KEY: &str = "[core]\n\trepositoryFormatVersion = 1\n\tfileMode = true\n\
        \tbare = false\n\tlogAllRefUpdates = true\n\tignoreCase = true\n\
        \tprecomposeUnicode = true\n\tsymlinks = false\n\tsparseCheckout = true\n\
        \tsparseCheckoutCone = true\n\
        [extensions]\n\tobjectFormat = sha1\n\tcompatObjectFormat = sha256\n\
        \trefStorage = files\n\tpartialClone = origin\n\trelativeWorktrees = true\n\
        [remote \"origin\"]\n\turl = https://example.invalid/lib.git\n\
        \tpushUrl = git@example.invalid:lib.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\
        \tpush = refs/heads/main\n\ttagOpt = --no-tags\n\tprune = true\n\tpromisor = true\n\
        \tpartialCloneFilter = blob:none\n\
        [branch \"a/b.c\"]\n\tremote = origin\n\tpushRemote = origin\n\tmerge = refs/heads/main\n\
        \trebase = true\n\tdescription = what it is for\n\
        [submodule]\n\tactive = .\n\trecurse = true\n\talternateLocation = superproject\n\
        \talternateErrorStrategy = info\n\tfetchJobs = 4\n\
        [submodule \"inner\"]\n\tactive = true\n\turl = ../inner.git\n\tbranch = main\n\
        \tignore = dirty\n\tfetchRecurseSubmodules = true\n\tshallow = true\n\tupdate = merge\n\
        [index]\n\tsparse = false\n[user]\n\tname = A\n\temail = a@example.invalid\n\
        [commit]\n\tgpgSign = false\n[lfs]\n\trepositoryFormatVersion = 0\n\
        [lfs \"https://example.invalid/lib.git/info/lfs\"]\n\taccess = basic\n\tlocksVerify = false\n";

    #[test]
    fn a_new_config_holds_only_known_keys() {
        for (git_dir, name) in [
            (".git/modules/lib", "config"),
            (".git/worktrees/w/modules/lib", "config"),
            (".git/worktrees/w", "config.worktree"),
        ] {
            let path = format!("{git_dir}/{name}");
            let dir = fixture();
            let p = dir.path();
            let base = snapshot(p);
            if name == "config" {
                write_git_dir(p, git_dir, PLAIN);
            }
            write(p, &path, EVERY_PLAIN_KEY);
            assert_eq!(
                kinds(&findings(Some(&base), &snapshot(p), p)),
                [""; 0],
                "{path}"
            );
            for (section, line, key) in [
                ("core", "abbrev = 4", "core.abbrev"),
                ("diff", "tool = x", "diff.tool"),
                ("core \"x\"", "bare = true", "core.x.bare"),
                ("remote \"o\"", "url = ext::x", "remote.o.url"),
                ("remote \"o\"", "pushurl = fd::3", "remote.o.pushurl"),
                ("branch \"b\"", "remote = ext::x", "branch.b.remote"),
                ("branch \"b\"", "pushremote = --x", "branch.b.pushremote"),
                ("submodule \"s\"", "url = -x", "submodule.s.url"),
                ("submodule", "update = merge", "submodule.update"),
            ] {
                write(
                    p,
                    &path,
                    &format!("{EVERY_PLAIN_KEY}[{section}]\n\t{line}\n"),
                );
                assert_eq!(
                    git_relevant(&base, p)[0],
                    [format!("git-config-key:{key} {path}")]
                );
            }
        }
    }

    #[test]
    fn a_worktree_config_is_accepted_when_it_is_new_and_not_when_it_changes() {
        const PATH: &str = ".git/worktrees/w/config.worktree";
        let sparse = "[core]\n\tsparseCheckout = true\n\tsparseCheckoutCone = true\n";
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        write(p, PATH, sparse);
        assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
        let with = snapshot(p);
        write(p, PATH, &format!("{sparse}[index]\n\tsparse = true\n"));
        assert_eq!(git_relevant(&with, p)[0], [format!("changed {PATH}")]);
        // It is no submodule's, so it names no folder.
        write(p, PATH, "[core]\n\tworktree = ../../../lib\n");
        assert_eq!(
            git_relevant(&base, p)[0],
            [format!("git-config-key:core.worktree {PATH}")]
        );
    }

    #[test]
    fn the_pointer_of_a_new_worktree_names_a_git_file() {
        const PATH: &str = ".git/worktrees/new/gitdir";
        let dir = fixture();
        let p = dir.path();
        let base = snapshot(p);
        write(p, ".git/worktrees/new/commondir", "../..\n");
        for (text, is_found) in [
            ("/a b/.git\n", false),
            ("../../../new/.git\n", false),
            ("/a\n", true),
            ("/a/.git\n/b/.git\n", true),
            ("", true),
        ] {
            write(p, PATH, text);
            let want: &[&str] = if is_found {
                &["worktree-pointer .git/worktrees/new/gitdir"]
            } else {
                &[]
            };
            assert_eq!(git_relevant(&base, p)[0], want, "{text:?}");
        }
    }

    #[test]
    fn a_changed_pointer_of_a_worktree_leads_to_a_git_file_that_leads_back() {
        const PATH: &str = ".git/worktrees/w/gitdir";
        let outside = tempfile::tempdir().expect("outside");
        let out = fs::canonicalize(outside.path()).expect("path");
        let dir = fixture();
        let p = &fs::canonicalize(dir.path()).expect("path");
        let own = format!("gitdir: {}/.git/worktrees/w\n", p.display());
        write(p, PATH, &format!("{}/before/.git\n", p.display()));
        write(p, "moved/.git", &own);
        write(p, "relative/.git", "gitdir: ../.git/worktrees/w\n");
        write(p, "moved/git", &own);
        write(p, "elsewhere/.git", "gitdir: ../.git/worktrees/x\n");
        write(p, "no-pointer/.git", "x\n");
        fs::create_dir_all(p.join("folder/.git")).expect("folder");
        write(&out, ".git", &own);
        symlink("moved", p.join("link")).expect("link");
        fs::create_dir(p.join("linked")).expect("folder");
        symlink("../moved/.git", p.join("linked/.git")).expect("link");
        let base = snapshot(p);
        for (text, is_found) in [
            (format!("{}/moved/.git\n", p.display()), false),
            ("../../../moved/.git\n".to_owned(), false),
            ("../../../relative/.git\n".to_owned(), false),
            ("../../../moved/git\n".to_owned(), true),
            ("../../../elsewhere/.git\n".to_owned(), true),
            ("../../../no-pointer/.git\n".to_owned(), true),
            ("../../../folder/.git\n".to_owned(), true),
            ("../../../gone/.git\n".to_owned(), true),
            ("../../../link/.git\n".to_owned(), true),
            ("../../../linked/.git\n".to_owned(), true),
            (format!("{}/.git\n", out.display()), true),
            (
                "../../../moved/.git\n../../../moved/.git\n".to_owned(),
                true,
            ),
            (String::new(), true),
        ] {
            write(p, PATH, &text);
            let want: &[&str] = if is_found {
                &["worktree-pointer .git/worktrees/w/gitdir"]
            } else {
                &[]
            };
            let found = kinds(&findings(Some(&base), &snapshot(p), p));
            assert_eq!(found, want, "{text:?}");
        }
        remove(&p.join(PATH));
        symlink("../../../moved/.git", p.join(PATH)).expect("link");
        assert_eq!(
            git_relevant(&base, p)[0],
            ["worktree-pointer .git/worktrees/w/gitdir"]
        );
    }

    #[test]
    fn alternates_are_accepted_only_inside_the_project_s_git_directory() {
        const SUB: &str = ".git/worktrees/w/modules/lib";
        let line = format!("created {SUB}/objects/info/alternates");
        let dir = full_fixture();
        let p = dir.path();
        symlink("lib", p.join(".git/modules/link")).expect("link");
        write_git_dir(p, "target/.git", PLAIN);
        let base = snapshot(p);
        write_git_dir(p, SUB, PLAIN);
        let root = p.display();
        let own = format!("{root}/.git/modules/lib/objects\n");
        let up = "../".repeat(5);
        for (text, is_found) in [
            (own.clone(), false),
            (format!("{up}modules/lib/objects\n"), false),
            (format!("{up}objects\n{own}"), false),
            (format!("{root}/nested/.git/objects\n"), true),
            (format!("{root}/target/.git/objects\n"), true),
            ("/elsewhere/objects\n".to_owned(), true),
            (format!("{root}/.git/modules/link/objects\n"), true),
            (format!("{root}/.git/modules/lib/refs\n"), true),
            (format!("{root}/.git/modules/lib\n"), true),
            (format!("{root}/.git/modules/objects\n"), true),
            (format!("{own}/elsewhere/objects\n"), true),
            (format!("\"{root}/.git/modules/lib/objects\"\n"), true),
            (format!("# note\n{own}"), true),
        ] {
            write(p, &format!("{SUB}/objects/info/alternates"), &text);
            let want: &[String] = if is_found {
                std::slice::from_ref(&line)
            } else {
                &[]
            };
            assert_eq!(git_relevant(&base, p)[0], want, "{text:?}");
        }
    }

    // ------------------------------------------------ the folder core.hooksPath names

    #[test]
    fn changed_files_in_the_project_s_own_hooks_folder_are_listed() {
        for (config, value, folder) in [
            (".git/config", ".githooks", ".githooks"),
            (".git/config", "./.husky/_/", ".husky/_"),
            (".git/config", ".githooks # ours", ".githooks"),
            (".git/config", "\"my # hooks\"", "my # hooks"),
            (".git/config", "{root}/tools/hooks", "tools/hooks"),
            ("nested/.git/config", ".githooks", "nested/.githooks"),
        ] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, "nested/.git", PLAIN);
            let value = value.replace("{root}", &p.display().to_string());
            write(p, config, &format!("[core]\n\thooksPath = {value}\n"));
            for name in ["changed", "removed", "same", "x.sample"] {
                write(p, &format!("{folder}/{name}"), "#!/bin/sh\n");
            }
            let base = snapshot(p);
            assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
            write(p, &format!("{folder}/changed"), "#!/bin/sh\n# more\n");
            write(p, &format!("{folder}/new"), "#!/bin/sh\n");
            write(p, &format!("{folder}/x.sample"), "#!/bin/sh\n# more\n");
            remove(&p.join(folder).join("removed"));
            let found = findings(Some(&base), &snapshot(p), p);
            assert_eq!(
                kinds(&found),
                [
                    format!("changed {folder}/changed"),
                    format!("created {folder}/new"),
                    format!("removed {folder}/removed"),
                ],
                "{value}"
            );
            assert!(!found.iter().any(Finding::is_git_relevant), "{found:?}");
        }
    }

    #[test]
    fn a_link_in_place_of_the_hooks_folder_is_listed() {
        for folder in [".githooks", "tools/hooks"] {
            let dir = fixture();
            let p = dir.path();
            write(
                p,
                ".git/config",
                &format!("[core]\n\thooksPath = {folder}\n"),
            );
            write(p, &format!("{folder}/pre-commit"), "#!/bin/sh\n");
            let base = snapshot(p);
            let top = folder.split('/').next().expect("a name");
            move_to(p, top, "elsewhere");
            symlink("elsewhere", p.join(top)).expect("link");
            let found = findings(Some(&base), &snapshot(p), p);
            assert_eq!(kinds(&found), [format!("created {top}")]);
            assert!(!found[0].is_git_relevant());
        }
    }

    #[test]
    fn a_hooks_folder_elsewhere_is_not_read_and_one_in_a_git_directory_is_git_relevant() {
        let outside = tempfile::tempdir().expect("outside");
        write(outside.path(), "pre-commit", "#!/bin/sh\n");
        for value in [outside.path().display().to_string(), "~/hooks".to_owned()] {
            let dir = fixture();
            let p = dir.path();
            write(
                p,
                ".git/config",
                &format!("[core]\n\thooksPath = {value}\n"),
            );
            write(p, "~/hooks/pre-commit", "#!/bin/sh\n");
            let snap = snapshot(p);
            assert!(
                !snap
                    .files
                    .keys()
                    .any(|key| { key.ends_with("pre-commit") && key != ".git/hooks/pre-commit" }),
                "{:?}",
                snap.files
            );
        }
        let dir = fixture();
        let p = dir.path();
        write(p, ".git/config", "[core]\n\thooksPath = .git/own\n");
        write(p, ".git/own/pre-commit", "#!/bin/sh\n");
        let base = snapshot(p);
        write(p, ".git/own/pre-commit", "#!/bin/sh\n# more\n");
        assert_eq!(git_relevant(&base, p)[0], ["changed .git/own/pre-commit"]);
    }

    #[test]
    fn the_hooks_folder_of_an_included_config_is_compared_too() {
        let dir = fixture();
        let p = dir.path();
        write(p, ".git/config", "[include]\n\tpath = ../team.cfg\n");
        write(p, "team.cfg", "[core]\n\thooksPath = .githooks\n");
        write(p, ".githooks/pre-commit", "#!/bin/sh\n");
        let base = snapshot(p);
        write(p, ".githooks/pre-commit", "#!/bin/sh\n# more\n");
        let found = kinds(&findings(Some(&base), &snapshot(p), p));
        assert_eq!(found, ["changed .githooks/pre-commit"]);
        // Version 1 did not look there.
        let old = as_version_1(base);
        assert_eq!(kinds(&findings(Some(&old), &snapshot(p), p)), [""; 0]);
    }

    // ------------------------------------------------ configs that are links

    /// The places a git config can have in a project, each with the folder it is in.
    const CONFIG_PLACES: [&str; 6] = [
        ".git/config",
        ".git/config.worktree",
        ".git/worktrees/w/config.worktree",
        ".git/modules/lib/config",
        "nested/.git/config",
        "team.cfg",
    ];

    /// A project with a git directory at each of [`CONFIG_PLACES`]. Its config includes
    /// `team.cfg`, unless `at` is that config itself. The config `at` is a link to
    /// `store/shared.cfg` when `is_link`, a regular file otherwise, and says `text`.
    fn project_with_config(at: &str, is_link: bool, text: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path();
        write_git_dir(
            p,
            ".git",
            &format!("{PLAIN}[include]\n\tpath = ../team.cfg\n"),
        );
        write_git_dir(p, ".git/modules/lib", PLAIN);
        write_git_dir(p, "nested/.git", PLAIN);
        write(p, ".git/worktrees/w/HEAD", "ref: refs/heads/w\n");
        write(p, ".git/worktrees/w/commondir", "../..\n");
        write(p, ".git/worktrees/w/gitdir", "/elsewhere/.git\n");
        write(p, "team.cfg", PLAIN);
        if is_link {
            write(p, "store/shared.cfg", text);
            let at = p.join(at);
            let _ = fs::remove_file(&at);
            symlink(p.join("store/shared.cfg"), at).expect("link");
        } else {
            write(p, at, text);
        }
        dir
    }

    #[test]
    fn a_config_that_is_a_link_is_compared_by_what_it_leads_to() {
        for at in CONFIG_PLACES {
            for text in [PLAIN, WITH_KEY] {
                let dir = project_with_config(at, true, text);
                let p = dir.path();
                let base = snapshot(p);
                assert_eq!(
                    kinds(&findings(Some(&base), &snapshot(p), p)),
                    [""; 0],
                    "{at}"
                );
            }
            for more in ["\tfsmonitor = x\n", "\tignoreCase = true\n"] {
                let text = format!("{PLAIN}{more}");
                // The same change in a regular file at that place.
                let dir = project_with_config(at, false, PLAIN);
                let base = snapshot(dir.path());
                write(dir.path(), at, &text);
                let regular = &git_relevant(&base, dir.path())[0];
                assert!(!regular.is_empty(), "{at}: {more}");
                let has_key = |lines: &[String], file: &str| {
                    lines.contains(&format!("git-config-key:core.fsmonitor {file}"))
                };

                let dir = project_with_config(at, true, PLAIN);
                let base = snapshot(dir.path());
                write(dir.path(), "store/shared.cfg", &text);
                let linked = &git_relevant(&base, dir.path())[0];
                assert!(
                    linked
                        .iter()
                        .any(|line| line.ends_with(" store/shared.cfg")),
                    "{at}: {more}: {linked:?}"
                );
                assert_eq!(
                    has_key(linked, "store/shared.cfg"),
                    has_key(regular, at),
                    "{at}: {more}: {linked:?}"
                );
            }
        }
    }

    #[test]
    fn what_a_linked_config_includes_is_compared_from_the_folder_of_the_link() {
        let dir = project_with_config(
            ".git/modules/lib/config",
            true,
            "[include]\n\tpath = more.cfg\n",
        );
        let p = dir.path();
        write(p, ".git/modules/lib/more.cfg", PLAIN);
        let base = snapshot(p);
        write(p, ".git/modules/lib/more.cfg", WITH_KEY);
        let found = &git_relevant(&base, p)[0];
        let line = "git-config-key:core.fsmonitor .git/modules/lib/more.cfg".to_owned();
        assert!(found.contains(&line), "{found:?}");
        assert!(
            base.git_entries
                .contains_key("include:.git/modules/lib/more.cfg"),
            "recorded as included"
        );
    }

    #[test]
    fn a_hooks_folder_that_a_linked_config_names_is_compared() {
        for is_link in [false, true] {
            for at in [".git/config", "team.cfg"] {
                let text = "[core]\n\thooksPath = .githooks\n";
                let dir = project_with_config(at, is_link, text);
                let p = dir.path();
                write(p, ".githooks/pre-commit", "#!/bin/sh\n");
                let base = snapshot(p);
                write(p, ".githooks/pre-commit", "#!/bin/sh\n# more\n");
                let found = kinds(&findings(Some(&base), &snapshot(p), p));
                assert_eq!(found, ["changed .githooks/pre-commit"], "{at}, {is_link}");
            }
        }
    }

    #[test]
    fn what_a_linked_config_leads_to_is_recorded_as_what_it_is() {
        type Make = fn(&Path);
        let states: [(&str, Make); 5] = [
            ("nothing", |_| {}),
            ("a file", |path| fs::write(path, PLAIN).expect("write")),
            ("a folder", |path| fs::create_dir(path).expect("folder")),
            ("itself", |path| symlink("shared.cfg", path).expect("link")),
            ("a file above the limit", |path| {
                let file = File::create(path).expect("file");
                file.set_len(MAX_CONFIG_BYTES + 1).expect("size");
            }),
        ];
        let is_right = |what: &str, entry: &Entry| match what {
            "nothing" => *entry == Entry::Absent,
            "a folder" => *entry == Entry::Dir,
            "itself" => *entry == Entry::Other,
            _ => matches!(entry, Entry::File(_)),
        };
        for (before, make) in &states {
            for (after, remake) in &states {
                let dir = project_with_config(".git/config", true, PLAIN);
                let p = dir.path();
                let path = p.join("store/shared.cfg");
                fs::remove_file(&path).expect("remove");
                make(&path);
                let base = snapshot(p);
                let entry = &base.git_entries["include:store/shared.cfg"];
                assert!(is_right(before, entry), "{before}: {entry:?}");
                if path.is_dir() {
                    fs::remove_dir(&path).expect("remove");
                } else if *before != "nothing" {
                    fs::remove_file(&path).expect("remove");
                }
                remake(&path);
                let found = kinds(&findings(Some(&base), &snapshot(p), p));
                assert_eq!(
                    found.is_empty(),
                    before == after,
                    "{before}, {after}: {found:?}"
                );
            }
        }
    }

    #[test]
    fn a_linked_config_an_older_baseline_did_not_read_is_reported_as_a_link() {
        for at in CONFIG_PLACES {
            let dir = project_with_config(at, true, "[include]\n\tpath = more.cfg\n");
            let p = dir.path();
            write(p, &at.replace(base_name(at), "more.cfg"), PLAIN);
            let mut base = snapshot(p);
            assert!(!base.linked.is_empty(), "{at}");
            for led_to in std::mem::take(&mut base.linked).into_values().flatten() {
                base.git_entries.remove(&led_to);
            }
            let now = snapshot(p);
            let found = kinds(&findings(Some(&base), &now, p));
            assert_eq!(found, [format!("git-config-key:symlinked-config {at}")]);
            let strict = kinds(&findings(None, &now, p));
            assert!(strict.contains(&found[0]), "{at}: {strict:?}");
        }
    }

    // ------------------------------------------------ repositories of any name

    const ID: &str = "0123456789abcdef0123456789abcdef01234567";

    /// `lines` about the project's own git directory, as they read for the one at `at`.
    fn moved_to(at: &str, lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.replace(".git/", &format!("{at}/")))
            .collect()
    }

    #[test]
    fn a_folder_laid_out_as_a_repository_is_compared_like_the_project_s_own() {
        type Change = fn(&Path, &str);
        // With the folder for the attributes, so that only the change is new in each case.
        let lay_out = |p: &Path, at: &str| {
            write_git_dir(p, at, PLAIN);
            fs::create_dir_all(p.join(at).join("info")).expect("info");
        };
        let changes: [(&str, Change); 7] = [
            ("a key in the config", |p, at| {
                write(p, &format!("{at}/config"), WITH_KEY);
            }),
            ("a hook", |p, at| {
                write(p, &format!("{at}/hooks/post-checkout"), "#!/bin/sh\n");
            }),
            ("a name git does not know", |p, at| {
                write(p, &format!("{at}/tool"), "x");
            }),
            ("a folder git does not know", |p, at| {
                write(p, &format!("{at}/tools/a"), "x");
            }),
            ("a link", |p, at| {
                symlink("elsewhere", p.join(at).join("gc.log")).expect("link");
            }),
            ("attributes", |p, at| {
                write(p, &format!("{at}/info/attributes"), "*.x filter=x\n");
            }),
            ("a commit", |p, at| {
                write(p, &format!("{at}/refs/heads/x"), &format!("{ID}\n"));
                write(p, &format!("{at}/objects/01/{}", &ID[2..]), "x");
                write(p, &format!("{at}/COMMIT_EDITMSG"), "x\n");
            }),
        ];
        for (at, is_recorded_whole) in [
            ("docs", false),
            ("new", false),
            ("x.git", false),
            ("a/b/c/deep", false),
            (".git/lfs/tmp/x", false),
            ("nested/.git/lfs/cache/x", false),
            (".git/store/x", true),
            (".git/hooks/x", true),
        ] {
            let dir = full_fixture();
            let p = dir.path();
            write(p, "docs/a.md", "a\n");
            let without = snapshot(p);
            lay_out(p, at);
            let found = findings(Some(&without), &snapshot(p), p);
            let lines = kinds(&found);
            for line in [format!("nested-git {at}"), format!("created {at}/config")] {
                assert!(lines.contains(&line), "{line}: {lines:?}");
            }
            assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
            write(p, &format!("{at}/config"), WITH_KEY);
            let key = format!("git-config-key:core.fsmonitor {at}/config");
            for lines in git_relevant(&without, p) {
                assert!(lines.contains(&key), "{key}: {lines:?}");
            }

            for (what, change) in changes {
                let dir = full_fixture();
                let p = dir.path();
                write(p, "docs/a.md", "a\n");
                lay_out(p, at);
                let base = snapshot(p);
                assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), [""; 0]);
                change(p, ".git");
                let own = findings(Some(&base), &snapshot(p), p);
                assert!(own.iter().all(Finding::is_git_relevant), "{own:?}");
                assert_eq!(own.is_empty(), what == "a commit", "{what}: {own:?}");

                let dir = full_fixture();
                let p = dir.path();
                write(p, "docs/a.md", "a\n");
                lay_out(p, at);
                let base = snapshot(p);
                change(p, at);
                let found = findings(Some(&base), &snapshot(p), p);
                assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
                if is_recorded_whole && what == "a commit" {
                    assert!(!found.is_empty(), "{at}: everything in it is recorded");
                } else {
                    assert_eq!(kinds(&found), moved_to(at, &kinds(&own)), "{at}: {what}");
                }
            }
        }
    }

    #[test]
    fn a_repository_the_baseline_has_lists_nothing_while_it_is_unchanged() {
        for at in [
            "tests/x.git",
            "docs",
            ".claude/skills/x.git",
            ".git/lfs/tmp/x",
        ] {
            let dir = full_fixture();
            let p = dir.path();
            write_git_dir(p, at, WITH_KEY);
            write(p, &format!("{at}/hooks/post-receive"), "#!/bin/sh\n");
            write(p, &format!("{at}/refs/.gitkeep"), "");
            let base = snapshot(p);
            let judged = || kinds(&findings(Some(&base), &snapshot(p), p));
            assert_eq!(judged(), [""; 0], "{at}");
            write(p, &format!("{at}/refs/heads/main"), &format!("{ID}\n"));
            write(p, &format!("{at}/objects/01/{}", &ID[2..]), "x");
            write(p, &format!("{at}/logs/HEAD"), "");
            assert_eq!(judged(), [""; 0], "{at}: a commit in it");
        }
    }

    #[test]
    fn without_a_baseline_a_repository_is_judged_by_its_config_and_pointers() {
        for at in [
            "docs",
            "a/x.git",
            ".git/lfs/tmp/x",
            ".git/store/x",
            ".git/hooks/x",
        ] {
            let dir = full_fixture();
            let p = dir.path();
            write_git_dir(p, at, PLAIN);
            write(p, &format!("{at}/hooks/post-receive"), "#!/bin/sh\n");
            let strict = || kinds(&findings(None, &snapshot(p), p));
            assert_eq!(strict(), [""; 0], "{at}");
            write(p, &format!("{at}/config"), WITH_KEY);
            let key = format!("git-config-key:core.fsmonitor {at}/config");
            assert_eq!(strict(), std::slice::from_ref(&key), "{at}");
            write(p, &format!("{at}/commondir"), "../elsewhere\n");
            let pointer = format!("worktree-pointer {at}/commondir");
            assert!(strict().contains(&pointer), "{at}: {:?}", strict());
        }
    }

    #[test]
    fn a_repository_has_one_name() {
        for is_link in [false, true] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, "data/store", PLAIN);
            write(p, "data/store/hooks/post-commit", "#!/bin/sh\n");
            let bare = snapshot(p);
            for at in ["one", "two"] {
                fs::create_dir(p.join(at)).expect("folder");
                if is_link {
                    symlink("../data/store", p.join(at).join(".git")).expect("link");
                } else {
                    write(p, &format!("{at}/.git"), "gitdir: ../data/store\n");
                }
            }
            let base = snapshot(p);
            let names: Vec<&String> = base.git_dirs.keys().collect();
            assert_eq!(names, [".git", ".git/worktrees/w", "data/store"]);
            // The pointers alone are new.
            let kind = if is_link {
                "nested-git"
            } else {
                "worktree-pointer"
            };
            assert_eq!(
                kinds(&findings(Some(&bare), &base, p)),
                [format!("{kind} one/.git"), format!("{kind} two/.git")]
            );
            write(p, "data/store/hooks/post-commit", "#!/bin/sh\n# more\n");
            let changed = "changed data/store/hooks/post-commit";
            assert_eq!(git_relevant(&base, p)[0], [changed]);
            // Without the pointers it is still the same one.
            for at in ["one", "two"] {
                fs::remove_dir_all(p.join(at)).expect("remove");
            }
            assert_eq!(git_relevant(&base, p)[0], [changed]);
        }
    }

    #[test]
    fn the_project_s_git_directory_is_met_once_wherever_it_lies() {
        for at in [
            "store",
            "nested/.git",
            "nested/.git/modules/x",
            "x.git/store/own",
        ] {
            let dir = tempfile::tempdir().expect("dir");
            let p = dir.path();
            write_git_dir(p, "nested/.git", PLAIN);
            write_git_dir(p, "x.git", PLAIN);
            write_git_dir(p, at, PLAIN);
            write(p, ".git", &format!("gitdir: {at}\n"));
            let base = snapshot(p);
            assert_eq!(base.git_dirs[".git"].at.as_deref(), Some(at));
            assert!(!base.git_dirs.contains_key(at), "{at}");
            write(p, &format!("{at}/config"), WITH_KEY);
            assert_eq!(
                git_relevant(&base, p)[0],
                [
                    "changed .git/config",
                    "git-config-key:core.fsmonitor .git/config"
                ],
                "{at}"
            );
        }
    }

    #[test]
    fn a_folder_that_is_no_repository_any_more_is_gone_as_one() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "docs", PLAIN);
        write(p, "docs/hooks/post-commit", "#!/bin/sh\n");
        write_git_dir(p, "docs/modules/lib", PLAIN);
        let base = snapshot(p);
        fs::remove_file(p.join("docs/HEAD")).expect("remove");
        let found = findings(Some(&base), &snapshot(p), p);
        assert_eq!(kinds(&found), ["removed docs/hooks/post-commit"]);
        assert!(!found.iter().any(Finding::is_git_relevant), "{found:?}");
        fs::remove_dir_all(p.join("docs")).expect("remove");
        let found = findings(Some(&base), &snapshot(p), p);
        assert!(
            kinds(&found).contains(&"removed docs".to_owned()),
            "{found:?}"
        );
        assert!(!found.iter().any(Finding::is_git_relevant), "{found:?}");
    }

    #[test]
    fn what_git_lfs_keeps_for_a_while_is_no_program_and_no_repository() {
        for folder in ["tmp", "incomplete", "cache"] {
            for git_dir in REPOSITORIES {
                let dir = full_fixture();
                let p = dir.path();
                let base = snapshot(p);
                let judged = || kinds(&findings(Some(&base), &snapshot(p), p));
                let at = format!("{git_dir}/lfs/{folder}");
                for name in ["a", "deep/b", "c.lock"] {
                    let file = format!("{at}/{name}");
                    write(p, &file, "x");
                    assert_eq!(judged(), [""; 0], "{file}");
                    let mode = |mode| {
                        fs::set_permissions(p.join(&file), fs::Permissions::from_mode(mode))
                            .expect("mode");
                    };
                    mode(0o755);
                    assert_eq!(judged(), [format!("created {file}")]);
                    mode(0o644);
                }
                write_git_dir(p, &format!("{at}/r"), PLAIN);
                let found = findings(Some(&base), &snapshot(p), p);
                assert_eq!(
                    kinds(&found),
                    [
                        format!("nested-git {at}/r"),
                        format!("created {at}/r/config")
                    ]
                );
                assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
            }
        }
    }

    #[test]
    fn the_project_s_folder_as_a_repository_is_compared_like_any_other() {
        for with_git in [false, true] {
            let dir = tempfile::tempdir().expect("dir");
            let p = dir.path();
            write_git_dir(p, ".", PLAIN);
            if with_git {
                write_git_dir(p, ".git", PLAIN);
            }
            write(p, "src/a.rs", "a\n");
            write_git_dir(p, "tests/x.git", PLAIN);
            let base = snapshot(p);
            let judged = || {
                let found = findings(Some(&base), &snapshot(p), p);
                assert!(found.iter().all(Finding::is_git_relevant), "{found:?}");
                kinds(&found)
            };
            assert_eq!(judged(), [""; 0]);
            // The project's own files, and a commit.
            write(p, "src/b.rs", "b\n");
            write(p, "Makefile", "all:\n");
            write(p, "refs/heads/x", &format!("{ID}\n"));
            write(p, &format!("objects/01/{}", &ID[2..]), "x");
            assert_eq!(judged(), [""; 0]);

            write(p, "hooks/post-commit", "#!/bin/sh\n");
            assert_eq!(judged(), ["created hooks/post-commit"]);
            remove(&p.join("hooks/post-commit"));
            write(p, "objects/info/alternates", "/elsewhere\n");
            assert_eq!(judged(), ["created objects/info/alternates"]);
            remove(&p.join("objects/info/alternates"));
            symlink("elsewhere", p.join("modules")).expect("link");
            assert_eq!(judged(), ["created modules"]);
            remove(&p.join("modules"));
            write(p, "config", WITH_KEY);
            assert_eq!(
                judged(),
                ["changed config", "git-config-key:core.fsmonitor config"]
            );
        }
    }

    #[test]
    fn a_folder_nobody_can_say_it_of_is_a_finding() {
        let dir = fixture();
        let p = dir.path();
        write(p, "docs/a.md", "a\n");
        fs::create_dir_all(p.join(".git/objects/0a")).expect("folder");
        let base = snapshot(p);
        for at in ["docs", ".git/objects/0a"] {
            let mode = |mode| {
                fs::set_permissions(p.join(at), fs::Permissions::from_mode(mode)).expect("mode");
            };
            mode(0o600);
            let is_closed = is_git_directory(&p.join(at)).is_err();
            let [found, _] = git_relevant(&base, p);
            mode(0o755);
            if is_closed {
                let kind = if at == "docs" {
                    "unreadable"
                } else {
                    "created"
                };
                assert_eq!(found, [format!("{kind} {at}")]);
            }
        }
    }

    #[test]
    fn a_relative_hooks_folder_starts_at_every_checkout_of_a_repository() {
        for (at, pointer, folder) in [
            ("store", Some("nested/.git"), "nested/own"),
            ("store", None, "store/own"),
            ("nested/.git", None, "nested/own"),
        ] {
            let dir = fixture();
            let p = dir.path();
            write_git_dir(p, at, "[core]\n\thooksPath = own\n");
            if let Some(pointer) = pointer {
                write(p, pointer, &format!("gitdir: ../{at}\n"));
            }
            write(p, &format!("{folder}/pre-commit"), "#!/bin/sh\n");
            let base = snapshot(p);
            write(p, &format!("{folder}/pre-commit"), "#!/bin/sh\n# more\n");
            let found = kinds(&findings(Some(&base), &snapshot(p), p));
            assert_eq!(found, [format!("changed {folder}/pre-commit")]);
        }
    }

    #[test]
    fn a_new_submodule_is_not_placed_over_a_repository_a_pointer_leads_to() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "data/store", PLAIN);
        write(p, "nested/.git", "gitdir: ../data/store\n");
        let base = snapshot(p);
        write_submodule(p, ".git/modules/lib", "data/store/info/x");
        let found = git_relevant(&base, p)[0].clone();
        let key = "git-config-key:core.worktree .git/modules/lib/config";
        assert!(found.contains(&key.to_owned()), "{found:?}");
    }

    #[test]
    fn a_repository_among_the_tracked_files_is_compared_as_one() {
        let dir = fixture();
        let p = dir.path();
        write(p, ".claude/skills/x/SKILL.md", "x\n");
        write_git_dir(p, ".claude/skills/x/.git", PLAIN);
        write_git_dir(p, ".claude/skills/y.git", PLAIN);
        let base = snapshot(p);
        let judged = || kinds(&findings(Some(&base), &snapshot(p), p));
        for at in [".claude/skills/x/.git", ".claude/skills/y.git"] {
            write(p, &format!("{at}/COMMIT_EDITMSG"), "x\n");
            write(p, &format!("{at}/refs/heads/x"), &format!("{ID}\n"));
        }
        assert_eq!(judged(), [""; 0], "a commit in each");
        write(p, ".claude/skills/y.git/hooks/update", "#!/bin/sh\n");
        write(p, ".claude/skills/x/SKILL.md", "y\n");
        assert_eq!(
            judged(),
            [
                "changed .claude/skills/x/SKILL.md",
                "created .claude/skills/y.git/hooks/update",
            ]
        );
        assert_eq!(
            git_relevant(&base, p)[0].len(),
            1,
            "a skill is not git-relevant"
        );
    }

    // ------------------------------------------------ older baselines

    /// A project with bare repositories as fixtures, one of them below the skills, and with
    /// repositories in a build folder.
    fn project_with_repositories() -> tempfile::TempDir {
        let dir = fixture();
        let p = dir.path();
        write(p, "docs/a.md", "a\n");
        write_git_dir(p, "nested/.git", PLAIN);
        for at in [
            "tests/one.git",
            "tests/deep/two",
            ".claude/skills/s/three.git",
            "target/x/.git",
            "target/four.git",
        ] {
            write_git_dir(p, at, PLAIN);
            write(p, &format!("{at}/hooks/post-receive"), "#!/bin/sh\n");
            write(p, &format!("{at}/refs/.gitkeep"), "");
        }
        write(p, "target/y/.git", "gitdir: ../four.git\n");
        dir
    }

    #[test]
    fn an_older_baseline_is_judged_as_far_as_it_looked() {
        let as_first: fn(Snapshot) -> Snapshot = |snap| as_version_1(as_older(snap));
        for as_it_was in [as_first, as_older] {
            let dir = project_with_repositories();
            let p = dir.path();
            // In strict mode a pointer to a repository that is not its own is a finding.
            fs::remove_file(p.join("target/y/.git")).expect("remove");
            let state = tempfile::tempdir().expect("state");
            let mut old = as_it_was(snapshot(p));
            // Below the skills it recorded every file as one of the project's.
            for inside in ["HEAD", "config", "hooks/post-receive", "refs/.gitkeep"] {
                let file = format!(".claude/skills/s/three.git/{inside}");
                let entry = entry_of(&p.join(&file));
                old.files.insert(file, entry);
            }
            let version = old.version;
            assert!(save_baseline_if_absent(state.path(), &old).expect("save"));
            let base = load_baseline(state.path()).expect("load").expect("one");
            assert!(!base.every_folder);
            let judged = || kinds(&findings(Some(&base), &snapshot(p), p));
            assert_eq!(judged(), [""; 0], "version {version}: unchanged");

            for at in [
                "tests/one.git",
                "tests/deep/two",
                "target/x/.git",
                "target/four.git",
            ] {
                write(p, &format!("{at}/config"), WITH_KEY);
                let key = format!("git-config-key:core.fsmonitor {at}/config");
                assert_eq!(judged(), [key], "version {version}");
                write(p, &format!("{at}/config"), PLAIN);
                write(p, &format!("{at}/commondir"), "../nested/.git\n");
                let line = format!("{at}/commondir");
                assert!(
                    judged().iter().any(|found| found.ends_with(&line)),
                    "version {version}: {:?}",
                    judged()
                );
                remove(&p.join(at).join("commondir"));
            }

            // What it did look at.
            for (file, text, want) in [
                (
                    ".git/hooks/pre-push",
                    "#!/bin/sh\n",
                    &["created .git/hooks/pre-push"][..],
                ),
                (
                    "nested/.git/config",
                    WITH_KEY,
                    &[
                        "changed nested/.git/config",
                        "git-config-key:core.fsmonitor nested/.git/config",
                    ],
                ),
                (
                    "docs/.git",
                    "gitdir: /elsewhere\n",
                    &["worktree-pointer docs/.git"],
                ),
                (
                    ".claude/skills/s/three.git/hooks/update",
                    "x\n",
                    &["created .claude/skills/s/three.git/hooks/update"],
                ),
            ] {
                let before = fs::read(p.join(file)).ok();
                write(p, file, text);
                assert_eq!(judged(), want, "version {version}");
                match before {
                    Some(before) => fs::write(p.join(file), before).expect("write"),
                    None => fs::remove_file(p.join(file)).expect("remove"),
                }
            }
            assert_eq!(judged(), [""; 0], "version {version}: as it was");
        }
    }

    #[test]
    fn an_older_baseline_names_a_git_directory_by_the_pointer_that_led_to_it() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "data/store", PLAIN);
        write_git_dir(p, "data/store/modules/lib", PLAIN);
        write(p, "data/store/hooks/post-commit", "#!/bin/sh\n");
        write(p, "nested/.git", "gitdir: ../data/store\n");
        let now = snapshot(p);
        assert!(now.git_dirs.contains_key("data/store/modules/lib"));

        let to_old = |key: &str| key.replacen("data/store", "nested/.git", 1);
        let mut old = now.clone();
        old.every_folder = false;
        old.git_entries.remove("data/store");
        let entries = std::mem::take(&mut old.git_entries).into_iter();
        old.git_entries = entries.map(|(key, entry)| (to_old(&key), entry)).collect();
        let dirs = std::mem::take(&mut old.git_dirs).into_iter();
        old.git_dirs = dirs
            .map(|(key, mut dir)| {
                if key.starts_with("data/") {
                    dir.at = Some(key.clone());
                }
                (to_old(&key), dir)
            })
            .collect();
        assert!(old
            .git_entries
            .contains_key("nested/.git/hooks/post-commit"));

        let mut open = BTreeSet::from(["nested/.git/config", "nested/.git"].map(str::to_owned));
        let mut base = old.named_by_place(&mut open);
        let names = open.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(names, ["data/store/config", "nested/.git"]);
        assert_eq!(kinds(&findings(Some(&base), &now, p)), [""; 0]);
        write(p, "data/store/hooks/update", "#!/bin/sh\n");
        let created = ["created data/store/hooks/update"];
        assert_eq!(kinds(&findings(Some(&base), &snapshot(p), p)), created);
        base.every_folder = true;
        assert_eq!(base, now, "the same as one that is written now");
    }

    // ------------------------------------------------ copies in a linked worktree

    #[test]
    fn a_repository_in_a_new_worktree_is_a_copy_only_when_it_is_the_same() {
        type Change = fn(&Path);
        const TREE: &str = "trees/n";
        // `TREE` with the fixtures of the project, `change` applied.
        let judged = |fixture_config: &str, change: Change| {
            let dir = fixture();
            let p = dir.path();
            for top in [".", TREE] {
                if top == TREE {
                    let base = snapshot(p);
                    write(p, ".git/worktrees/n/HEAD", "ref: refs/heads/n\n");
                    write(p, ".git/worktrees/n/commondir", "../..\n");
                    let gitdir = format!("{}/{TREE}/.git\n", p.display());
                    write(p, ".git/worktrees/n/gitdir", &gitdir);
                    write(p, "trees/n/.git", "gitdir: ../../.git/worktrees/n\n");
                    lay_out_fixtures(p, top, fixture_config);
                    change(p);
                    return kinds(&findings(Some(&base), &snapshot(p), p));
                }
                lay_out_fixtures(p, top, fixture_config);
            }
            unreachable!("the worktree is the last")
        };
        fn lay_out_fixtures(p: &Path, top: &str, config: &str) {
            for at in ["tests/one.git", "lib/two"] {
                write_git_dir(p, &format!("{top}/{at}"), config);
                write(p, &format!("{top}/{at}/hooks/update"), "#!/bin/sh\n");
            }
        }

        assert_eq!(judged(PLAIN, |_| {}), [""; 0]);
        // Less than the project has, and plain data.
        let less: Change = |p| {
            remove(&p.join("trees/n/tests/one.git/hooks/update"));
            write(p, "trees/n/lib/two/refs/heads/x", &format!("{ID}\n"));
        };
        assert_eq!(judged(PLAIN, less), [""; 0]);

        let new = |at: &str, more: &[&str]| {
            let mut want = vec![format!("nested-git {at}"), format!("created {at}/config")];
            want.extend(more.iter().map(|line| line.replace("AT", at)));
            want.push(format!("created {at}/hooks/update"));
            want.sort_by_key(|line| line.split_once(' ').map(|(_, path)| path.to_owned()));
            want
        };
        let one = "trees/n/tests/one.git";
        let cases: [(&str, Change, &[&str]); 5] = [
            (
                "another config",
                |p| write(p, "trees/n/tests/one.git/config", "[core]\n\tbare = true\n"),
                &[],
            ),
            (
                "another hook",
                |p| write(p, "trees/n/tests/one.git/hooks/update", "x\n"),
                &[],
            ),
            (
                "one more entry",
                |p| write(p, "trees/n/tests/one.git/hooks/post-receive", "x\n"),
                &["created AT/hooks/post-receive"],
            ),
            (
                "one more repository in it",
                |p| write_git_dir(p, "trees/n/tests/one.git/lfs/tmp/x", PLAIN),
                &["nested-git AT/lfs/tmp/x", "created AT/lfs/tmp/x/config"],
            ),
            (
                "a link in place of a file",
                |p| {
                    remove(&p.join("trees/n/tests/one.git/hooks/update"));
                    symlink("../config", p.join("trees/n/tests/one.git/hooks/update"))
                        .expect("link");
                },
                &[],
            ),
        ];
        for (what, change, more) in cases {
            assert_eq!(judged(PLAIN, change), new(one, more), "{what}");
        }

        // A key that runs a program makes every one of them new.
        let with_key = judged(WITH_KEY, |_| {});
        for at in [one, "trees/n/lib/two"] {
            for line in new(at, &["git-config-key:core.fsmonitor AT/config"]) {
                assert!(with_key.contains(&line), "{line}: {with_key:?}");
            }
        }

        // At another place, below a `.git`, and in a folder that is no worktree.
        let elsewhere = judged(PLAIN, |p| {
            move_to(p, "trees/n/tests/one.git", "trees/n/other/one.git");
        });
        assert_eq!(elsewhere, new("trees/n/other/one.git", &[]));
        let no_worktree = judged(PLAIN, |p| {
            move_to(p, "trees/n/tests/one.git", "trees/m/tests/one.git");
            write(p, "trees/m/.git", "gitdir: ../../.git/worktrees/n\n");
            remove(&p.join(".git/worktrees/n/commondir"));
        });
        for at in ["trees/m/tests/one.git", "trees/n/lib/two"] {
            for line in new(at, &[]) {
                assert!(no_worktree.contains(&line), "{line}: {no_worktree:?}");
            }
        }
    }

    #[test]
    fn a_nested_checkout_in_a_new_worktree_is_no_copy() {
        let dir = fixture();
        let p = dir.path();
        write_git_dir(p, "nested/.git", PLAIN);
        let base = snapshot(p);
        write(p, ".git/worktrees/n/HEAD", "ref: refs/heads/n\n");
        write(p, ".git/worktrees/n/commondir", "../..\n");
        write(p, "trees/n/.git", "gitdir: ../../.git/worktrees/n\n");
        write_git_dir(p, "trees/n/nested/.git", PLAIN);
        assert_eq!(
            kinds(&findings(Some(&base), &snapshot(p), p)),
            [
                "nested-git trees/n/nested/.git",
                "created trees/n/nested/.git/config",
            ]
        );
    }
}
