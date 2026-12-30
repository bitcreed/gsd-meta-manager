//! Whether the git data of a checkout or a clone is its own.
//!
//! git follows several entries out of a repository: a `.git` file, `commondir`, alternates,
//! links, symbolic refs, the table names of a reftable and `core.worktree`. What it then reads
//! or writes belongs to another repository. Each such entry is a [`Lead`]. [`leads_of`] lists
//! them, and [`own_git_data`] refuses every lead that nobody accepted.
//!
//! What was there before an agent worked there is accepted: for the user's checkout the
//! project's record says what that is ([`super::planted::across_runs::accepted_in`]), for an
//! agent's clone the record beside it ([`super::agent_clone::own_clone_data`]). So a linked
//! worktree or a clone made with `--reference` is served. An agent can write in a project from
//! outside too, when it works in a project around it: one whose folder has this one in it, or
//! its git directory, or a link on the way there ([`folders_leading_to`]). The record of such a
//! project is asked as well, and its whole folder counts as a place an agent writes in.
//!
//! New files, hooks, configuration and repositories are no leads, and neither is what git writes
//! for a submodule or a worktree.
//!
//! git searches when it does not take a `.git` for a git directory: in the folder itself, and
//! above it. So the check also asks that git takes this one, and it returns the git directory
//! for a read to name as its source, with an `upload-pack` that does not search
//! ([`UPLOAD_PACK_OF_PROJECT`]).
//!
//! This module reads files only and starts no process. What cannot be read is an error, never
//! an answer. It cannot see where a symbolic ref in a reftable ends; the lookup of a pushed
//! branch asks git for that.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::FileTypeExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::planted::{
    across_runs, is_absence, key_path, lossy_key, open_regular, parse_config, path_key, way_to,
    MAX_CONFIG_BYTES,
};
use crate::text::render_for_terminal;

/// The option of an `ls-remote`, `fetch` or `clone` whose source is the user's checkout.
///
/// `--strict` serves exactly the git directory that is named: git does not look for another one
/// in it or beside it. A multi-pack-index may name a pack by a path, so the git that serves
/// does not use one. It reads no grafts
/// ([`COMMITS_AS_THEY_ARE`](super::COMMITS_AS_THEY_ARE)) and no commit-graph
/// ([`NO_COMMIT_GRAPH`](super::NO_COMMIT_GRAPH)); this is in the option because git takes such
/// variables and settings out of the environment of the git it starts there.
/// Replace refs never count in `upload-pack`. git 2.45 and later fetches no object that a partial
/// clone lacks while it serves.
pub(crate) const UPLOAD_PACK_OF_PROJECT: &str =
    "--upload-pack=GIT_GRAFT_FILE= git -c core.multiPackIndex=false -c core.commitGraph=false \
     upload-pack --strict";

/// How much of a file is read to see whether it is a symbolic ref.
const REF_BYTES: u64 = 8 * 1024;

/// How an entry leads elsewhere. In the order in which a refusal names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum LeadKind {
    /// `.git` is a file that names the git directory.
    GitFile,
    /// A `commondir` file.
    CommonDir,
    /// A line of `objects/info/alternates`, or an `http-alternates` file.
    Alternate,
    /// A link in a place git resolves names or data through, or writes to.
    Link,
    /// A symbolic ref that ends outside the refs.
    SymbolicRef,
    /// A line of a `tables.list` that is a path.
    Table,
    /// `core.worktree` names another folder.
    WorkTree,
}

/// One entry by which git goes on from a repository's own git data to a place elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Lead {
    pub kind: LeadKind,
    /// The entry, as [`path_key`] writes its path from the root, or its whole path when it
    /// lies outside.
    pub entry: String,
    /// The canonical place it leads to, or what the entry says when nothing is there.
    pub to: String,
}

/// The leads of one repository.
pub(crate) type Leads = BTreeSet<Lead>;

/// What a repository may have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Accepted {
    /// No agent ever worked there.
    Everything,
    /// Only these leads.
    Only(Leads),
}

/// Whose repository it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// The user's checkout.
    Project,
    /// A clone the launcher made for an agent.
    Clone,
}

/// A repository whose git data is its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnGitData {
    /// The folder with the working tree, canonical.
    pub root: PathBuf,
    /// The git directory, canonical: what a read names as its source.
    pub git_dir: PathBuf,
    /// The directory with the refs and objects, canonical. Only a linked worktree has another
    /// one than [`git_dir`](Self::git_dir).
    pub common_dir: PathBuf,
    /// Whether git is known to write nowhere but in these two directories: every link in them
    /// was looked at, and none leads out of both. A link of the owner that does is accepted, and
    /// git has to write behind it.
    pub is_contained: bool,
}

/// Every lead in the git data of the repository at `root`. Without a `.git` there are none.
///
/// Both the git directory and the common directory are walked, wherever they are. Where a link
/// or an alternate leads into one of them or into `root`, that place is walked too, because an
/// agent can write there. Other places are not looked at: only their owner changes them, or the
/// runs of a project that is not around this one.
pub(crate) fn leads_of(root: &Path, whose: Whose) -> Result<Leads, String> {
    leads_with(root, whose, &[])
}

/// [`leads_of`] a repository with these projects `around` it, whose runs can write in their
/// folders. Such a folder counts as `root` does, and each link in it that is on the way to a
/// place a lead names is a lead too: a run can put it there without a change to the entry.
pub(crate) fn leads_with(root: &Path, whose: Whose, around: &[PathBuf]) -> Result<Leads, String> {
    let root = canonical(root, whose)?;
    let mut walk = Walk::new(&root, whose);
    let Some((git_dir, common)) = walk.git_dirs()? else {
        return Ok(walk.leads);
    };
    walk.inside.extend([git_dir.clone(), common.clone()]);
    walk.inside.extend_from_slice(around);
    let is_worktree = git_dir != common;
    walk.work_tree(&git_dir.join("config.worktree"), &git_dir)?;
    if !is_worktree {
        walk.work_tree(&git_dir.join("config"), &git_dir)?;
    }
    walk.later(&git_dir, Role::GitDir);
    walk.later(&common, Role::GitDir);
    while let Some((folder, role)) = walk.to_walk.pop() {
        walk.folder(&folder, role, &common)?;
    }
    for link in std::mem::take(&mut walk.links) {
        if around.iter().any(|folder| link.starts_with(folder)) {
            let to = fs::read_link(&link).map_err(|e| walk.unreadable(&link, &e))?;
            let folder = link.parent().unwrap_or(&link);
            walk.add_place(LeadKind::Link, &link, &folder.join(to));
        }
    }
    Ok(walk.leads)
}

/// The folders that a run could work in and change where the git data of the project at `root`,
/// a canonical path, is: all those above the project, its git directory and its common
/// directory, and above every link on the way to these. Not `root` itself.
///
/// When the git data cannot be read these are the folders found up to there.
pub(super) fn folders_leading_to(root: &Path) -> BTreeSet<PathBuf> {
    let mut folders = BTreeSet::new();
    for place in places_of(root) {
        folders.extend(place.ancestors().map(Path::to_path_buf));
    }
    folders.remove(root);
    folders
}

/// Where the project at `root`, a canonical path, is: this folder, its git directory and its
/// common directory when they are elsewhere, and every link on the way to these.
///
/// When the git data cannot be read these are the places found up to there.
pub(super) fn places_of(root: &Path) -> BTreeSet<PathBuf> {
    let mut walk = Walk::new(root, Whose::Project);
    // Without a lead both directories are in `root`.
    let _ = walk.git_dirs();
    let named = walk.leads.iter().map(|lead| key_path(root, &lead.to));
    let places = named.chain(walk.links.iter().cloned());
    places.chain([root.to_path_buf()]).collect()
}

/// The repository at `root`, when every lead in it is `accepted` and git takes its `.git` for a
/// git directory. The error names the entry that is not, and the way out.
///
/// With [`Accepted::Everything`] only the git directory is looked up. `around` are the folders of
/// the projects around it, see [`leads_with`].
pub(crate) fn own_git_data(
    root: &Path,
    whose: Whose,
    accepted: &Accepted,
    around: &[PathBuf],
) -> Result<OwnGitData, String> {
    let root = canonical(root, whose)?;
    let leads = match accepted {
        Accepted::Everything => None,
        Accepted::Only(accepted) => {
            let leads = leads_with(&root, whose, around)?;
            if let Some(lead) = leads.difference(accepted).next() {
                return Err(refusal(lead, whose));
            }
            Some(leads)
        }
    };
    let mut walk = Walk::new(&root, whose);
    let Some((git_dir, common)) = walk.git_dirs()? else {
        let gone = io::Error::from(ErrorKind::NotFound);
        return Err(walk.unreadable(&root.join(".git"), &gone));
    };
    if leads.is_some() {
        walk.is_taken_by_git(&git_dir, &common)?;
    }
    let own = [path_key(&git_dir), path_key(&common)];
    let is_in_own = |place: &str| own.iter().any(|dir| is_in_folder(place, dir));
    // git writes behind a link of the project or of these directories. One elsewhere is only on
    // the way to them, and they are bound where they are.
    let is_contained = leads.is_some_and(|leads| {
        let mut links = leads.iter().filter(|lead| {
            lead.kind == LeadKind::Link
                && (Path::new(&lead.entry).is_relative() || is_in_own(&lead.entry))
        });
        links.all(|link| is_in_own(&link.to))
    });
    Ok(OwnGitData {
        root,
        git_dir,
        common_dir: common,
        is_contained,
    })
}

/// Whether the place `to` of a [`Lead`] is `folder`, a key of a canonical path, or below it. A
/// place that is not there is only what the link says, so one with a `..` is nowhere known.
fn is_in_folder(to: &str, folder: &str) -> bool {
    let below = to.strip_prefix(folder);
    below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        && to.split('/').all(|part| part != "..")
}

/// [`own_git_data`] for the user's checkout, with what its record accepts and those of the
/// projects around it.
pub(crate) fn own_project_data(driver_root: &Path, project: &Path) -> Result<OwnGitData, String> {
    let project = canonical(project, Whose::Project)?;
    let around = across_runs::around(driver_root, &project);
    let accepted = across_runs::accepted_in(driver_root, &project, &around);
    own_git_data(&project, Whose::Project, &accepted, &around)
}

/// The leads by which the `.git` file of `root` names a git directory outside it that leads back
/// to this folder: what `git worktree add` or `git submodule` wrote. Otherwise none.
///
/// That of a linked worktree lies in the `worktrees` folder of the repository to which its
/// `commondir` leads, and its `gitdir` names this `.git` file. That of a submodule has no
/// `commondir`, and the `core.worktree` in its `config` names this folder.
///
/// Only for a git directory outside `root`, where nothing that works in `root` writes.
pub(super) fn leads_that_come_back(root: &Path) -> Leads {
    let mut walk = Walk::new(root, Whose::Project);
    let Ok(Some((git_dir, common))) = walk.git_dirs() else {
        return Leads::new();
    };
    let text_of = |name: &str| walk.whole(&git_dir.join(name)).ok().flatten();
    let is_a_worktree = || {
        let around = git_dir.parent().filter(|dir| dir.ends_with("worktrees"));
        let file = text_of("gitdir").map(|text| git_dir.join(path_of(without_line_end(&text))));
        around.and_then(Path::parent) == Some(&common)
            && file.and_then(|file| fs::canonicalize(file).ok()) == Some(root.join(".git"))
    };
    let is_a_submodule = || {
        let config = parse_config(&String::from_utf8_lossy(&text_of("config")?));
        let named = config.into_iter().rfind(|key| key.is_worktree())?;
        Some(fs::canonicalize(git_dir.join(named.value)).ok()? == root)
    };
    let has_only_a_git_file = walk.leads.iter().all(|lead| lead.kind == LeadKind::GitFile);
    let comes_back = is_a_worktree() || (has_only_a_git_file && is_a_submodule() == Some(true));
    if comes_back && !git_dir.starts_with(root) {
        walk.leads
    } else {
        Leads::new()
    }
}

/// Where the project at `root` itself takes objects from, also when a link leads to its list.
pub(super) fn alternates_of(root: &Path) -> Result<BTreeSet<String>, String> {
    let root = canonical(root, Whose::Project)?;
    let mut walk = Walk::new(&root, Whose::Project);
    let Some((_, common)) = walk.git_dirs()? else {
        return Ok(BTreeSet::new());
    };
    walk.leads.clear();
    walk.inside = vec![PathBuf::from("/")];
    walk.alternates(&common.join("objects"))?;
    Ok(walk.leads.into_iter().map(|lead| lead.to).collect())
}

/// The commits at which the history of the repository at `root` is cut, as its `shallow` file
/// says.
pub(super) fn cuts_of(root: &Path, whose: Whose) -> Result<BTreeSet<String>, String> {
    let root = canonical(root, whose)?;
    let mut walk = Walk::new(&root, whose);
    let Some((_, common)) = walk.git_dirs()? else {
        return Ok(BTreeSet::new());
    };
    let text = walk.whole(&common.join("shallow"))?.unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    Ok(text.lines().map(str::to_owned).collect())
}

fn canonical(root: &Path, whose: Whose) -> Result<PathBuf, String> {
    let what = whose.name();
    fs::canonicalize(root).map_err(|e| format!("could not read the {what}: {e}"))
}

impl Whose {
    fn name(self) -> &'static str {
        match self {
            Whose::Project => "project",
            Whose::Clone => "clone",
        }
    }
}

/// `entry`, whose names an agent may have chosen, for a reader.
fn shown(entry: &str) -> String {
    render_for_terminal(&lossy_key(entry)).to_string()
}

/// `entry in the clone`, or the whole path of an entry elsewhere.
fn placed(entry: &str, whose: Whose) -> String {
    if entry.starts_with('/') {
        return shown(entry);
    }
    format!("{} in the {}", shown(entry), whose.name())
}

/// What `lead` is and how to get past it.
pub(super) fn refusal(lead: &Lead, whose: Whose) -> String {
    let to = shown(&lead.to);
    let is_head = lead.entry.ends_with("/HEAD");
    let (is, way_out) = match lead.kind {
        LeadKind::GitFile if whose == Whose::Clone => (
            "not a directory".to_owned(),
            "put the clone's own git directory back",
        ),
        LeadKind::GitFile => (
            format!("the name of another git directory ({to})"),
            "put the project's own .git back",
        ),
        LeadKind::CommonDir if lead.entry.contains("/worktrees/") => (
            format!("the name of another git directory ({to})"),
            "delete the folder it is in",
        ),
        LeadKind::CommonDir => (
            format!("the name of another git directory ({to})"),
            "delete it",
        ),
        LeadKind::Alternate if whose == Whose::Clone => (
            format!("a list of objects elsewhere ({to})"),
            "delete it; if it is a list your project used, run `git repack -a -d` in the clone \
             first",
        ),
        LeadKind::Alternate => (
            format!("a list of objects elsewhere ({to})"),
            "delete it; if it is your own, run `git repack -a -d` first",
        ),
        LeadKind::Link => (
            format!("a link to {to}"),
            "replace it with what belongs there, or delete it",
        ),
        LeadKind::SymbolicRef if is_head && lead.to.starts_with("refs/") => (
            format!("a symbolic ref to {to}, which is no branch"),
            "switch to a branch there",
        ),
        LeadKind::SymbolicRef if is_head => (
            format!("a symbolic ref to {to}, which is no branch"),
            "write `ref: refs/heads/<branch>` into it",
        ),
        LeadKind::SymbolicRef => (
            format!("a symbolic ref to {to}"),
            "delete it, or set it to the commit it should have",
        ),
        LeadKind::Table => (
            format!("a list with a table of refs elsewhere ({to})"),
            "delete that line",
        ),
        LeadKind::WorkTree => (
            format!("a configuration with the working tree {to}"),
            "delete core.worktree there",
        ),
    };
    not_own(&lead.entry, &is, way_out, whose)
}

fn not_own(entry: &str, is: &str, way_out: &str, whose: Whose) -> String {
    format!(
        "{} is {is}, so its git data is not its own and git is not run there; {way_out}",
        placed(entry, whose)
    )
}

/// What a folder is for git.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    /// A repository's git directory, or its common directory.
    GitDir,
    /// The git directory of a linked worktree.
    WorktreeDir,
    Refs,
    Objects,
    Reftable,
    /// The folder of the linked worktrees.
    Worktrees,
    /// Below `modules`. git serves nothing from a submodule, so only a link counts there.
    Modules,
    /// Any other folder in which a link counts.
    Links,
}

impl Role {
    fn is_git_dir(self) -> bool {
        matches!(self, Role::GitDir | Role::WorktreeDir)
    }

    /// What the folder `name` in one with this role is, or `None` when git resolves no name and
    /// writes no file through it.
    fn of_folder(self, name: &OsStr) -> Option<Role> {
        let is = |known: &str| name.eq_ignore_ascii_case(known);
        match self {
            Role::GitDir | Role::WorktreeDir => match self {
                _ if is("refs") => Some(Role::Refs),
                _ if is("objects") => Some(Role::Objects),
                _ if is("reftable") => Some(Role::Reftable),
                _ if is("modules") => Some(Role::Modules),
                _ if is("logs") || is("info") || is("rr-cache") => Some(Role::Links),
                Role::GitDir if is("worktrees") => Some(Role::Worktrees),
                _ => None,
            },
            Role::Worktrees => Some(Role::WorktreeDir),
            Role::Refs => Some(Role::Refs),
            Role::Modules => Some(Role::Modules),
            Role::Objects | Role::Reftable | Role::Links => Some(Role::Links),
        }
    }
}

/// The files directly in a git directory whose type is checked: git reads them, and one that is
/// a pipe would keep it waiting.
const READ_BY_GIT: &[&str] = &[
    "config",
    "config.worktree",
    "index",
    "packed-refs",
    "shallow",
];

/// The names, apart from those that end in `_HEAD`, that are a ref for git directly in a git
/// directory. Other files there are text, which may start like a symbolic ref.
const OTHER_ROOT_REFS: &[&str] = &[
    "AUTO_MERGE",
    "BISECT_EXPECTED_REV",
    "MERGE_AUTOSTASH",
    "NOTES_MERGE_PARTIAL",
    NOTES_MERGE_REF,
];

/// The one of them that git itself makes a symbolic ref.
const NOTES_MERGE_REF: &str = "NOTES_MERGE_REF";

struct Walk<'a> {
    root: &'a Path,
    whose: Whose,
    /// The places an agent may write to.
    inside: Vec<PathBuf>,
    leads: Leads,
    /// Every link on the way to a place that a lead names.
    links: BTreeSet<PathBuf>,
    seen: BTreeSet<(PathBuf, Role)>,
    to_walk: Vec<(PathBuf, Role)>,
}

impl<'a> Walk<'a> {
    fn new(root: &'a Path, whose: Whose) -> Walk<'a> {
        Walk {
            root,
            whose,
            inside: vec![root.to_path_buf()],
            leads: Leads::new(),
            links: BTreeSet::new(),
            seen: BTreeSet::new(),
            to_walk: Vec::new(),
        }
    }

    fn key(&self, path: &Path) -> String {
        path_key(path.strip_prefix(self.root).unwrap_or(path))
    }

    fn unreadable(&self, path: &Path, error: &io::Error) -> String {
        format!(
            "could not look at {}: {error}",
            placed(&self.key(path), self.whose)
        )
    }

    fn add(&mut self, kind: LeadKind, entry: &Path, to: String) {
        let entry = self.key(entry);
        self.leads.insert(Lead { kind, entry, to });
    }

    /// Add a lead to the absolute path `to`, and return its canonical place when something is
    /// there.
    fn add_place(&mut self, kind: LeadKind, entry: &Path, to: &Path) -> Option<PathBuf> {
        let mut way = way_to(to);
        way.pop();
        self.links.extend(way);
        let place = fs::canonicalize(to).ok();
        let named = place.as_deref().unwrap_or(to);
        self.add(kind, entry, path_key(named));
        place
    }

    fn is_inside(&self, place: &Path) -> bool {
        self.inside.iter().any(|folder| place.starts_with(folder))
    }

    /// Walk `folder`, a canonical path, unless it was walked in this role.
    fn later(&mut self, folder: &Path, role: Role) {
        if self.seen.insert((folder.to_path_buf(), role)) {
            self.to_walk.push((folder.to_path_buf(), role));
        }
    }

    /// At most `limit` bytes of the regular file `path`, `None` when nothing is there.
    fn start(&self, path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
        let read = || {
            let mut bytes = Vec::new();
            open_regular(path)?.take(limit).read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        match read() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if is_absence(&e) => Ok(None),
            Err(e) => Err(self.unreadable(path, &e)),
        }
    }

    /// The whole of the regular file `path`, `None` when nothing is there.
    fn whole(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        let bytes = self.start(path, MAX_CONFIG_BYTES + 1)?;
        if bytes
            .as_ref()
            .is_some_and(|b| b.len() as u64 > MAX_CONFIG_BYTES)
        {
            return Err(self.unreadable(path, &io::Error::other("it is too large")));
        }
        Ok(bytes)
    }

    /// The git directory and the common directory, canonical, with the leads on the way there.
    /// `None` when there is no `.git`.
    fn git_dirs(&mut self) -> Result<Option<(PathBuf, PathBuf)>, String> {
        let dot_git = self.root.join(".git");
        let is_link = match fs::symlink_metadata(&dot_git) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(self.unreadable(&dot_git, &e)),
        };
        if is_link {
            let to = fs::read_link(&dot_git).map_err(|e| self.unreadable(&dot_git, &e))?;
            self.add_place(LeadKind::Link, &dot_git, &self.root.join(to));
        }
        let meta = fs::metadata(&dot_git).map_err(|e| self.unreadable(&dot_git, &e))?;
        let git_dir = if meta.is_dir() {
            dot_git.clone()
        } else {
            let text = self.whole(&dot_git)?.unwrap_or_default();
            let Some(named) = text.strip_prefix(b"gitdir: ") else {
                let error = io::Error::other("it names no git directory");
                return Err(self.unreadable(&dot_git, &error));
            };
            let to = self.root.join(path_of(without_line_end(named)));
            self.add_place(LeadKind::GitFile, &dot_git, &to);
            to
        };
        let git_dir = fs::canonicalize(&git_dir).map_err(|e| self.unreadable(&dot_git, &e))?;
        let common = match self.common_dir_of(&git_dir)? {
            None => git_dir.clone(),
            Some(named) => {
                let entry = git_dir.join("commondir");
                self.add_place(LeadKind::CommonDir, &entry, &named);
                fs::canonicalize(&named).map_err(|e| self.unreadable(&entry, &e))?
            }
        };
        Ok(Some((git_dir, common)))
    }

    /// Where the `commondir` of `git_dir` leads, when there is one.
    fn common_dir_of(&self, git_dir: &Path) -> Result<Option<PathBuf>, String> {
        let text = self.whole(&git_dir.join("commondir"))?;
        Ok(text.map(|text| git_dir.join(path_of(without_line_end(&text)))))
    }

    /// Of a project: whether the `core.worktree` in `config` names another folder than the
    /// root. git in a clone is told its working tree and does not read this.
    fn work_tree(&mut self, config: &Path, git_dir: &Path) -> Result<(), String> {
        let Some(text) = self.whole(config)? else {
            return Ok(());
        };
        if self.whose == Whose::Clone {
            return Ok(());
        }
        for key in parse_config(&String::from_utf8_lossy(&text)) {
            let to = git_dir.join(&key.value);
            if key.is_worktree() && fs::canonicalize(&to).ok().as_deref() != Some(self.root) {
                self.add_place(LeadKind::WorkTree, config, &to);
            }
        }
        Ok(())
    }

    /// Look at everything in `folder`. `common` is the common directory of the repository.
    fn folder(&mut self, folder: &Path, role: Role, common: &Path) -> Result<(), String> {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(self.unreadable(folder, &e)),
        };
        // Hooks are the owner's or an agent's, and no git command of the program uses them.
        let has_hooks = role.is_git_dir()
            || (role == Role::Modules && fs::symlink_metadata(folder.join("HEAD")).is_ok());
        for entry in entries {
            let entry = entry.map_err(|e| self.unreadable(folder, &e))?;
            let (name, path) = (entry.file_name(), entry.path());
            if has_hooks && name == "hooks" {
                continue;
            }
            let kind = entry.file_type();
            let mut kind = kind.map_err(|e| self.unreadable(&path, &e))?;
            let mut place = path.clone();
            if kind.is_symlink() {
                let to = fs::read_link(&path).map_err(|e| self.unreadable(&path, &e))?;
                let led_to = self.add_place(LeadKind::Link, &path, &folder.join(to));
                match led_to.filter(|place| self.is_inside(place)) {
                    None => continue,
                    Some(inside) => {
                        let meta = fs::metadata(&inside);
                        kind = meta.map_err(|e| self.unreadable(&path, &e))?.file_type();
                        place = inside;
                    }
                }
            }
            if kind.is_dir() {
                if let Some(role) = role.of_folder(&name) {
                    self.later(&place, role);
                }
                continue;
            }
            match role {
                Role::GitDir | Role::WorktreeDir => {
                    self.file_in_a_git_dir(&path, &name, role, common)?;
                }
                Role::Refs => self.symbolic_ref(&path, |to| is_below(to, "refs"))?,
                Role::Modules => {}
                Role::Objects | Role::Reftable | Role::Worktrees | Role::Links => {
                    if kind.is_fifo() || kind.is_char_device() || kind.is_block_device() {
                        let error = io::Error::other("not a regular file");
                        return Err(self.unreadable(&path, &error));
                    }
                }
            }
        }
        match role {
            Role::Objects => self.alternates(folder),
            Role::Reftable => self.tables(folder),
            _ => Ok(()),
        }
    }

    fn file_in_a_git_dir(
        &mut self,
        path: &Path,
        name: &OsStr,
        role: Role,
        common: &Path,
    ) -> Result<(), String> {
        let name = name.to_string_lossy().to_ascii_uppercase();
        if name == "HEAD" {
            return self.symbolic_ref(path, |to| is_below(to, "refs/heads"));
        }
        if name == NOTES_MERGE_REF {
            return self.symbolic_ref(path, |to| is_below(to, "refs"));
        }
        if name.ends_with("_HEAD") || OTHER_ROOT_REFS.contains(&&*name) {
            return self.symbolic_ref(path, |_| false);
        }
        if name == "COMMONDIR" && role == Role::WorktreeDir {
            let git_dir = path.parent().unwrap_or(path);
            if let Some(named) = self.common_dir_of(git_dir)? {
                if fs::canonicalize(&named).ok().as_deref() != Some(common) {
                    self.add_place(LeadKind::CommonDir, path, &named);
                }
            }
            return Ok(());
        }
        if READ_BY_GIT
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
        {
            self.start(path, 0)?;
        }
        Ok(())
    }

    /// Add the file `path` when it is a symbolic ref whose target is not `ordinary`.
    fn symbolic_ref(
        &mut self,
        path: &Path,
        ordinary: impl Fn(&[u8]) -> bool,
    ) -> Result<(), String> {
        let text = self.start(path, REF_BYTES)?.unwrap_or_default();
        if let Some(to) = target_of(&text) {
            if !ordinary(to) || text.len() as u64 == REF_BYTES {
                self.add(LeadKind::SymbolicRef, path, text_of(to));
            }
        }
        Ok(())
    }

    /// The place `name` below `folder` for a look into it, when no link leads it out of what an
    /// agent may write. The link itself is a lead.
    fn is_reached_inside(&self, folder: &Path, name: &str) -> bool {
        fs::canonicalize(folder.join(name)).map_or(true, |place| self.is_inside(&place))
    }

    fn alternates(&mut self, objects: &Path) -> Result<(), String> {
        for name in ["info/alternates", "info/http-alternates"] {
            if !self.is_reached_inside(objects, name) {
                continue;
            }
            let file = objects.join(name);
            let text = self.whole(&file)?.unwrap_or_default();
            for line in text.split(|byte| *byte == b'\n') {
                if line.is_empty() || line.starts_with(b"#") {
                    continue;
                }
                if name != "info/alternates" {
                    self.add(LeadKind::Alternate, &file, text_of(line));
                    continue;
                }
                let to = objects.join(path_of(&unquoted(line)));
                let place = self.add_place(LeadKind::Alternate, &file, &to);
                if let Some(place) = place.filter(|place| self.is_inside(place)) {
                    self.later(&place, Role::Objects);
                }
            }
        }
        Ok(())
    }

    fn tables(&mut self, folder: &Path) -> Result<(), String> {
        if !self.is_reached_inside(folder, "tables.list") {
            return Ok(());
        }
        let list = folder.join("tables.list");
        let text = self.whole(&list)?.unwrap_or_default();
        for line in text.split(|byte| *byte == b'\n') {
            if line.contains(&b'/') {
                self.add_place(LeadKind::Table, &list, &folder.join(path_of(line)));
            }
        }
        Ok(())
    }

    /// An error unless git takes `git_dir` for a git directory: otherwise it would look for
    /// another one.
    fn is_taken_by_git(&self, git_dir: &Path, common: &Path) -> Result<(), String> {
        let head = git_dir.join("HEAD");
        let is_a_link_to_a_ref =
            fs::read_link(&head).is_ok_and(|to| is_below(to.as_os_str().as_bytes(), "refs"));
        if !is_a_link_to_a_ref {
            let text = self.start(&head, REF_BYTES)?;
            let names_one = text.as_deref().is_some_and(|text| match target_of(text) {
                Some(to) => is_below(to, "refs"),
                None => starts_with_an_id(text),
            });
            if !names_one {
                let is = match text {
                    Some(_) => "neither the name of a branch nor a commit",
                    None => "not there",
                };
                let way_out = "write `ref: refs/heads/<branch>` into it";
                return Err(not_own(&self.key(&head), is, way_out, self.whose));
            }
        }
        for name in ["objects", "refs"] {
            let folder = common.join(name);
            match fs::metadata(&folder) {
                Ok(meta) if meta.is_dir() => {}
                Err(e) if !is_absence(&e) => return Err(self.unreadable(&folder, &e)),
                _ => {
                    let entry = self.key(&folder);
                    return Err(not_own(&entry, "no folder", "put it back", self.whose));
                }
            }
        }
        Ok(())
    }
}

/// The target of a symbolic ref, as git takes it from the text of a ref file.
fn target_of(text: &[u8]) -> Option<&[u8]> {
    text.strip_prefix(b"ref:").map(<[u8]>::trim_ascii)
}

/// Whether `to` names something below the folder `above`, with no part that leads out of it.
fn is_below(to: &[u8], above: &str) -> bool {
    let to = Path::new(OsStr::from_bytes(to));
    let is_name = |part: Component| matches!(part, Component::Normal(_));
    to.components().all(is_name) && to.starts_with(above) && to != Path::new(above)
}

fn starts_with_an_id(text: &[u8]) -> bool {
    text.len() >= 40 && text[..40].iter().all(u8::is_ascii_hexdigit)
}

fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

/// Text that is no path of this machine, as it stands. Text that is not UTF-8 stays distinct
/// from every other, as [`path_key`] writes it.
fn text_of(bytes: &[u8]) -> String {
    let text = std::str::from_utf8(bytes).map(str::to_owned);
    text.unwrap_or_else(|_| path_key(&path_of(bytes)))
}

/// Like git, without only the line breaks at the end.
fn without_line_end(text: &[u8]) -> &[u8] {
    let is_break = |byte: &u8| matches!(byte, b'\n' | b'\r');
    let end = text.iter().rposition(|byte| !is_break(byte));
    &text[..end.map_or(0, |at| at + 1)]
}

/// A line of an alternates file without its quotes and escapes. One that is not understood
/// counts as it stands.
fn unquoted(line: &[u8]) -> Vec<u8> {
    let decode = || {
        let mut rest = line.strip_prefix(b"\"")?.iter().copied();
        let mut out = Vec::new();
        loop {
            match rest.next()? {
                b'"' => return Some(out),
                b'\\' => out.push(match rest.next()? {
                    b'a' => 7,
                    b'b' => 8,
                    b'f' => 12,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'v' => 11,
                    byte @ (b'\\' | b'"') => byte,
                    first @ b'0'..=b'3' => {
                        let mut value = first - b'0';
                        for _ in 0..2 {
                            let digit = rest.next().filter(|d| matches!(d, b'0'..=b'7'))?;
                            value = value * 8 + (digit - b'0');
                        }
                        value
                    }
                    _ => return None,
                }),
                byte => out.push(byte),
            }
        }
    };
    decode().unwrap_or_else(|| line.to_vec())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};

    use super::*;

    const ID: &str = "0123456789012345678901234567890123456789\n";

    /// A repository with a linked worktree and a submodule, and a second repository. Files
    /// only, no git.
    struct World {
        dir: tempfile::TempDir,
    }

    impl World {
        fn new() -> World {
            let world = World {
                dir: tempfile::tempdir().expect("dir"),
            };
            for repository in ["p", "other"] {
                world.lay_out(&format!("{repository}/.git"));
            }
            for (file, text) in [
                ("HEAD", "ref: refs/heads/side\n"),
                ("commondir", "../..\n"),
                ("gitdir", "/nowhere/.git\n"),
            ] {
                world.write(&format!("p/.git/worktrees/side/{file}"), text);
            }
            world.lay_out("p/.git/modules/lib");
            world
        }

        fn top(&self) -> PathBuf {
            fs::canonicalize(self.dir.path()).expect("path")
        }

        fn project(&self) -> PathBuf {
            self.top().join("p")
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.top().join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            fs::write(path, text).expect("write");
        }

        fn lay_out(&self, at: &str) {
            for (file, text) in [
                ("HEAD", "ref: refs/heads/work\n"),
                ("config", "[core]\n\tbare = false\n"),
                ("description", "ref: this is text\n"),
                ("COMMIT_EDITMSG", "ref: this is text\n"),
                ("packed-refs", "# pack-refs with: peeled\n"),
                ("refs/heads/work", ID),
                (
                    "refs/remotes/origin/HEAD",
                    "ref: refs/remotes/origin/work\n",
                ),
                ("objects/info/packs", "\n"),
                ("objects/ab/cd", "x"),
                ("objects/pack/pack-1.pack", "x"),
                ("logs/refs/heads/work", "x"),
                ("info/exclude", "x"),
                ("rr-cache/ab/preimage", "x"),
                ("reftable/tables.list", "0x1-0x1-aa.ref\n"),
                ("hooks/pre-commit", "x"),
            ] {
                self.write(&format!("{at}/{file}"), text);
            }
        }

        /// Put a link to a place in the other repository, or in `kept`, where `rel` is.
        fn link(&self, rel: &str, to: &Path) {
            let place = self.project().join(rel);
            fs::create_dir_all(to.parent().expect("parent")).expect("folder");
            if fs::symlink_metadata(&place).is_ok() {
                fs::rename(&place, to).expect("move");
            } else {
                fs::write(to, ID).expect("write");
            }
            symlink(to, &place).expect("link");
        }

        fn leads(&self) -> Leads {
            leads_of(&self.project(), Whose::Project).expect("readable")
        }

        fn check(&self, accepted: Leads) -> Result<OwnGitData, String> {
            own_git_data(
                &self.project(),
                Whose::Project,
                &Accepted::Only(accepted),
                &[],
            )
        }

        /// The only lead of the project. It is refused, and served when it is accepted.
        fn only_lead(&self, what: &str) -> Lead {
            let leads = self.leads();
            assert_eq!(leads.len(), 1, "{what}: {leads:?}");
            let lead = leads.first().expect("one").clone();
            let refused = self.check(Leads::new()).expect_err(what);
            assert!(refused.contains(&lead.entry), "{what}: {refused}");
            assert!(refused.contains("its git data is not its own"), "{refused}");
            assert!(!refused.contains("--ack-planted"), "{refused}");
            assert!(self.check(leads).is_ok(), "{what}: accepted");
            lead
        }
    }

    #[test]
    fn ordinary_git_data_has_no_leads() {
        let w = World::new();
        w.write("p/.git/HEAD", ID);
        w.write("p/.git/refs/stash", ID);
        w.write("p/.git/refs/heads/alias", "ref: refs/heads/work\n");
        w.write("p/.git/NOTES_MERGE_REF", "ref: refs/notes/commits\n");
        w.write("p/.git/objects/info/alternates", "\n# a comment\n");
        // git serves nothing from a submodule, and hooks are not looked at.
        w.write("p/.git/modules/lib/objects/info/alternates", "/other\n");
        w.write("p/.git/modules/lib/refs/heads/x", "ref: worktrees/x\n");
        w.write("p/.git/config", "[core]\n\tworktree = ..\n");
        for hooks in ["p/.git/hooks/post-merge", "p/.git/modules/lib/hooks/x"] {
            symlink("/usr/bin/true", w.top().join(hooks)).expect("link");
        }
        assert_eq!(w.leads(), Leads::new());
        let own = w.check(Leads::new()).expect("its own");
        assert_eq!(own.root, w.project());
        assert_eq!(own.git_dir, w.project().join(".git"));
    }

    #[test]
    fn a_link_is_a_lead_wherever_git_resolves_names_or_writes() {
        for entry in [
            ".git/HEAD",
            ".git/config",
            ".git/index",
            ".git/packed-refs",
            ".git/FETCH_HEAD",
            ".git/MERGE_MSG",
            ".git/refs",
            ".git/refs/heads",
            ".git/refs/heads/work",
            ".git/logs",
            ".git/logs/refs/heads/work",
            ".git/reftable",
            ".git/reftable/tables.list",
            ".git/objects",
            ".git/objects/ab",
            ".git/objects/info",
            ".git/objects/info/alternates",
            ".git/objects/pack",
            ".git/objects/pack/pack-1.pack",
            ".git/info",
            ".git/info/exclude",
            ".git/rr-cache",
            ".git/worktrees",
            ".git/worktrees/x",
            ".git/worktrees/side/refs",
            ".git/worktrees/side/index",
            ".git/modules",
            ".git/modules/lib",
            ".git/modules/lib/objects",
            ".git/modules/lib/refs/heads/work",
        ] {
            let w = World::new();
            let to = w.top().join("elsewhere/target");
            w.link(entry, &to);
            let lead = w.only_lead(entry);
            assert_eq!(lead.kind, LeadKind::Link, "{entry}");
            assert_eq!(lead.entry, entry);
            assert_eq!(lead.to, path_key(&to), "{entry}");
        }
    }

    #[test]
    fn every_other_kind_of_lead_is_found() {
        let other = "../../other/.git";
        for (kind, entry, text, to) in [
            (LeadKind::CommonDir, "commondir", other, "/other/.git"),
            (
                LeadKind::CommonDir,
                "worktrees/side/commondir",
                "../../../../other/.git\n",
                "/other/.git",
            ),
            (
                LeadKind::Alternate,
                "objects/info/alternates",
                "../../../other/.git/objects\n",
                "/other/.git/objects",
            ),
            (
                LeadKind::Alternate,
                "objects/info/alternates",
                "\"../../../oth\\145r/.git/objects\"\n",
                "/other/.git/objects",
            ),
            (
                LeadKind::Alternate,
                "objects/info/http-alternates",
                "http://localhost/x\n",
                "http://localhost/x",
            ),
            (
                LeadKind::SymbolicRef,
                "refs/heads/work",
                "ref: worktrees/x/refs/heads/work\n",
                "worktrees/x/refs/heads/work",
            ),
            (
                LeadKind::SymbolicRef,
                "refs/heads/work",
                "ref: refs/../x\n",
                "refs/../x",
            ),
            (LeadKind::SymbolicRef, "HEAD", "ref: refs/foo\n", "refs/foo"),
            (
                LeadKind::SymbolicRef,
                "worktrees/side/HEAD",
                "ref: refs/foo\n",
                "refs/foo",
            ),
            (
                LeadKind::SymbolicRef,
                "ORIG_HEAD",
                "ref: refs/heads/x\n",
                "refs/heads/x",
            ),
            (
                LeadKind::SymbolicRef,
                "AUTO_MERGE",
                "ref: refs/heads/x\n",
                "refs/heads/x",
            ),
            (LeadKind::SymbolicRef, "NOTES_MERGE_REF", "ref: x\n", "x"),
            (
                LeadKind::Table,
                "reftable/tables.list",
                "0x1.ref\n../../../other/.git/packed-refs\n",
                "/other/.git/packed-refs",
            ),
            (
                LeadKind::WorkTree,
                "config",
                "[core]\n\tworktree = ../../other\n",
                "/other",
            ),
            (
                LeadKind::WorkTree,
                "config.worktree",
                "[core]\n\tworktree = ../../other\n",
                "/other",
            ),
        ] {
            let w = World::new();
            if entry == "commondir" {
                // Its worktree would belong to another repository then, a lead of its own.
                fs::remove_dir_all(w.project().join(".git/worktrees")).expect("remove");
            }
            w.write(&format!("p/.git/{entry}"), text);
            let what = format!("{entry}: {text}");
            let lead = w.only_lead(&what);
            assert_eq!(lead.kind, kind, "{what}");
            assert_eq!(lead.entry, format!(".git/{entry}"));
            let is_place = to.starts_with('/');
            let to = if is_place {
                path_key(&w.top()) + to
            } else {
                to.to_owned()
            };
            assert_eq!(lead.to, to, "{what}");
        }
    }

    #[test]
    fn a_pointer_in_place_of_the_git_directory_is_a_lead() {
        for is_link in [false, true] {
            let w = World::new();
            let dot_git = w.project().join(".git");
            fs::remove_dir_all(&dot_git).expect("remove");
            let to = w.top().join("other/.git");
            if is_link {
                symlink("../other/.git", &dot_git).expect("link");
            } else {
                fs::write(&dot_git, "gitdir: ../other/.git\n").expect("write");
            }
            let lead = w.only_lead("a pointer");
            assert_eq!(lead.entry, ".git");
            assert_eq!(lead.to, path_key(&to));
            let own = w.check(w.leads()).expect("accepted");
            assert_eq!(own.git_dir, to);
        }
    }

    #[test]
    fn git_data_is_contained_unless_an_accepted_link_leads_out_of_it() {
        let is_contained = |w: &World| {
            let own = w.check(w.leads()).expect("accepted");
            assert_eq!(own.common_dir, own.git_dir);
            own.is_contained
        };
        let w = World::new();
        assert!(is_contained(&w), "no leads");
        let everything = own_git_data(&w.project(), Whose::Project, &Accepted::Everything, &[]);
        assert!(!everything.expect("its own").is_contained, "nobody looked");

        w.write(
            "p/.git/objects/info/alternates",
            "../../../other/.git/objects\n",
        );
        assert!(is_contained(&w), "git does not write in an alternate");
        w.link(".git/rr-cache", &w.project().join(".git/info/cache"));
        assert_eq!(w.leads().len(), 2);
        assert!(is_contained(&w), "a link to a place inside");
        symlink("../info/../../x", w.project().join(".git/logs/x")).expect("link");
        assert!(!is_contained(&w), "a link to nothing");

        for is_link in [false, true] {
            let w = World::new();
            let dot_git = w.project().join(".git");
            fs::rename(&dot_git, w.top().join("data")).expect("move");
            if is_link {
                symlink("../data", &dot_git).expect("link");
            } else {
                fs::write(&dot_git, "gitdir: ../data\n").expect("write");
            }
            assert_eq!(w.leads().len(), 1);
            assert!(is_contained(&w), "a pointer, a link: {is_link}");
        }

        for to in ["elsewhere/objects", "p/objects", "p/.git-objects"] {
            let w = World::new();
            w.link(".git/objects", &w.top().join(to));
            assert!(!is_contained(&w), "{to}");
        }
    }

    #[test]
    fn a_link_on_the_way_in_a_folder_around_leaves_git_data_contained() {
        let w = World::new();
        let project = w.project();
        let store = w.top().join("real/store.git");
        fs::create_dir(w.top().join("real")).expect("folder");
        fs::rename(project.join(".git"), &store).expect("move");
        symlink("real", w.top().join("lnk")).expect("link");
        fs::write(project.join(".git"), "gitdir: ../lnk/store.git\n").expect("write");
        let around = [w.top()];
        let is_contained = || {
            let leads = leads_with(&project, Whose::Project, &around).expect("readable");
            let on_the_way = |lead: &Lead| lead.entry.ends_with("/lnk");
            assert!(leads.iter().any(on_the_way), "{leads:?}");
            let own = own_git_data(&project, Whose::Project, &Accepted::Only(leads), &around);
            own.expect("accepted").is_contained
        };
        assert!(is_contained(), "the link is only on the way");
        symlink(w.top().join("other/.git/logs"), store.join("logs/x")).expect("link");
        assert!(
            !is_contained(),
            "git writes behind a link of its git directory"
        );
    }

    #[test]
    fn a_working_tree_elsewhere_is_no_lead_of_a_clone() {
        let w = World::new();
        w.write("p/.git/config", "[core]\n\tworktree = /\n");
        assert_eq!(leads_of(&w.project(), Whose::Clone), Ok(Leads::new()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pipe_where_git_reads_is_an_error() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};

        for entry in [
            ".git/HEAD",
            ".git/config",
            ".git/index",
            ".git/packed-refs",
            ".git/commondir",
            ".git/refs/heads/work",
            ".git/ORIG_HEAD",
            ".git/objects/info/alternates",
            ".git/objects/pack/pack-1.pack",
            ".git/reftable/tables.list",
            ".git/worktrees/side/HEAD",
        ] {
            let w = World::new();
            let place = w.project().join(entry);
            let _ = fs::remove_file(&place);
            mkfifo(&place);
            let project = w.project();
            let refused = within_5s(move || {
                own_git_data(&project, Whose::Project, &Accepted::Only(Leads::new()), &[])
            });
            let refused = refused.expect_err(entry);
            let named = format!("could not look at {entry} in the project: ");
            assert!(refused.starts_with(&named), "{refused}");
        }
    }

    #[test]
    fn what_cannot_be_read_is_an_error() {
        let w = World::new();
        w.write(
            "p/.git/objects/info/alternates",
            &"#\n".repeat(MAX_CONFIG_BYTES as usize / 2 + 1),
        );
        let refused = w.check(Leads::new()).expect_err("too large");
        assert!(
            refused.contains(".git/objects/info/alternates"),
            "{refused}"
        );

        let w = World::new();
        let folder = w.project().join(".git/refs/heads");
        let mode = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode));
        mode(0o000).expect("mode");
        let is_listed = fs::read_dir(&folder).is_ok();
        let refused = w.check(Leads::new());
        mode(0o700).expect("mode");
        // The administrator reads every folder.
        if !is_listed {
            let refused = refused.expect_err("a folder without the right to read");
            assert!(refused.contains(".git/refs/heads"), "{refused}");
        }
    }

    #[test]
    fn a_place_in_the_project_behind_an_accepted_lead_is_looked_at_too() {
        for by_link in [true, false] {
            let w = World::new();
            let store = w.project().join("store");
            fs::create_dir_all(store.join("info")).expect("folder");
            if by_link {
                fs::remove_dir_all(w.project().join(".git/objects")).expect("remove");
                symlink(&store, w.project().join(".git/objects")).expect("link");
            } else {
                w.write("p/.git/objects/info/alternates", "../../store\n");
            }
            let accepted = w.leads();
            assert_eq!(accepted.len(), 1);
            assert!(w.check(accepted.clone()).is_ok());
            w.write("p/store/info/alternates", "../../other/.git/objects\n");
            let refused = w.check(accepted).expect_err("a new lead");
            assert!(
                refused.starts_with("store/info/alternates in the project"),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_folder_that_git_does_not_take_is_refused() {
        type Break = fn(&Path);
        let break_it: [(&str, Break); 4] = [
            (".git/HEAD", |at| fs::write(at, "nothing\n").expect("write")),
            (".git/HEAD", |at| fs::remove_file(at).expect("remove")),
            (".git/refs", |at| fs::remove_dir_all(at).expect("remove")),
            (".git/objects", |at| {
                fs::remove_dir_all(at).expect("remove");
                fs::write(at, "").expect("write");
            }),
        ];
        for (entry, break_it) in break_it {
            let w = World::new();
            break_it(&w.project().join(entry));
            let refused = w.check(Leads::new()).expect_err(entry);
            assert!(
                refused.starts_with(&format!("{entry} in the project is ")),
                "{refused}"
            );
        }
        let w = World::new();
        fs::remove_dir_all(w.project().join(".git")).expect("remove");
        let refused = w.check(Leads::new()).expect_err("no git data");
        assert!(refused.contains(".git"), "{refused}");
    }

    #[test]
    fn a_refusal_says_what_the_entry_is_and_the_way_out() {
        for (whose, kind, entry, to, said) in [
            (
                Whose::Project,
                LeadKind::GitFile,
                ".git",
                "/x",
                ".git in the project is the name of another git directory (/x), so its git data \
                 is not its own and git is not run there; put the project's own .git back",
            ),
            (
                Whose::Clone,
                LeadKind::GitFile,
                ".git",
                "/x",
                ".git in the clone is not a directory, so its git data is not its own and git \
                 is not run there; put the clone's own git directory back",
            ),
            (
                Whose::Project,
                LeadKind::CommonDir,
                ".git/commondir",
                "/x",
                ".git/commondir in the project is the name of another git directory (/x), so \
                 its git data is not its own and git is not run there; delete it",
            ),
            (
                Whose::Project,
                LeadKind::Alternate,
                ".git/objects/info/alternates",
                "/x",
                ".git/objects/info/alternates in the project is a list of objects elsewhere \
                 (/x), so its git data is not its own and git is not run there; delete it; if \
                 it is your own, run `git repack -a -d` first",
            ),
            (
                Whose::Clone,
                LeadKind::Alternate,
                ".git/objects/info/alternates",
                "/x",
                ".git/objects/info/alternates in the clone is a list of objects elsewhere \
                 (/x), so its git data is not its own and git is not run there; delete it; if \
                 it is a list your project used, run `git repack -a -d` in the clone first",
            ),
            (
                Whose::Project,
                LeadKind::Link,
                "/y/refs",
                "/x",
                "/y/refs is a link to /x, so its git data is not its own and git is not run \
                 there; replace it with what belongs there, or delete it",
            ),
            (
                Whose::Project,
                LeadKind::SymbolicRef,
                ".git/refs/heads/a",
                "x/y",
                ".git/refs/heads/a in the project is a symbolic ref to x/y, so its git data is \
                 not its own and git is not run there; delete it, or set it to the commit it \
                 should have",
            ),
            (
                Whose::Clone,
                LeadKind::SymbolicRef,
                ".git/HEAD",
                "refs/foo",
                ".git/HEAD in the clone is a symbolic ref to refs/foo, which is no branch, so \
                 its git data is not its own and git is not run there; switch to a branch there",
            ),
            (
                Whose::Project,
                LeadKind::Table,
                ".git/reftable/tables.list",
                "/x",
                ".git/reftable/tables.list in the project is a list with a table of refs \
                 elsewhere (/x), so its git data is not its own and git is not run there; \
                 delete that line",
            ),
            (
                Whose::Project,
                LeadKind::WorkTree,
                ".git/config",
                "/x",
                ".git/config in the project is a configuration with the working tree /x, so \
                 its git data is not its own and git is not run there; delete core.worktree \
                 there",
            ),
        ] {
            let (entry, to) = (entry.to_owned(), to.to_owned());
            assert_eq!(refusal(&Lead { kind, entry, to }, whose), said);
        }
    }

    #[test]
    fn only_a_worktree_that_names_this_checkout_is_a_linked_one() {
        let w = World::new();
        let (dot_git, side) = (w.project().join(".git"), "other/.git/worktrees/side");
        fs::remove_dir_all(&dot_git).expect("remove");
        w.write("p/.git", "gitdir: ../other/.git/worktrees/side\n");
        w.write(&format!("{side}/HEAD"), "ref: refs/heads/side\n");
        w.write(&format!("{side}/commondir"), "../..\n");
        w.write(
            &format!("{side}/gitdir"),
            &format!("{}\n", dot_git.display()),
        );
        let leads = leads_that_come_back(&w.project());
        assert_eq!(leads.len(), 2, "{leads:?}");
        assert_eq!(w.leads(), leads);
        assert!(w.check(leads).is_ok());

        w.write(&format!("{side}/gitdir"), "/elsewhere/.git\n");
        assert_eq!(leads_that_come_back(&w.project()), Leads::new());
        w.write(
            &format!("{side}/gitdir"),
            &format!("{}\n", dot_git.display()),
        );
        w.lay_out("third/.git");
        w.write(&format!("{side}/commondir"), "../../../../third/.git\n");
        assert_eq!(leads_that_come_back(&w.project()), Leads::new());
    }

    #[test]
    fn only_a_submodule_s_git_directory_that_names_this_folder_comes_back() {
        let w = World::new();
        fs::remove_dir_all(w.project().join(".git")).expect("remove");
        let of = |to: &str| format!("[core]\n\tbare = false\n\tworktree = {to}\n");
        let (here, lib) = (of("../../../../p"), "other/.git/modules/lib");
        let (config, commondir) = (format!("{lib}/config"), format!("{lib}/commondir"));
        w.lay_out(lib);
        w.write("p/.git", "gitdir: ../other/.git/modules/lib\n");
        w.write(&config, &here);
        let leads = leads_that_come_back(&w.project());
        assert_eq!(leads.len(), 1, "{leads:?}");
        assert_eq!(w.leads(), leads);
        assert!(w.check(leads).is_ok());

        let none = |what: &str| {
            let leads = leads_that_come_back(&w.project());
            assert_eq!(leads, Leads::new(), "{what}");
        };
        w.write(&config, &of("../../../../other"));
        none("another folder");
        w.write(&config, &format!("{here}\tworktree = ../../..\n"));
        none("another folder last");
        w.write(&config, "[core]\n\tbare = false\n");
        none("no folder");
        w.write(&config, &here);
        w.write(&commondir, ".\n");
        none("a common directory");
        fs::remove_file(w.top().join(&commondir)).expect("remove");
        assert_eq!(leads_that_come_back(&w.project()).len(), 1);

        w.lay_out("p/store");
        w.write("p/store/config", &of(".."));
        w.write("p/.git", "gitdir: store\n");
        none("a git directory in the project");
    }
}
