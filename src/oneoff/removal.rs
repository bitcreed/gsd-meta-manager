//! The one rule for deleting a run's work, and the only functions that delete it.
//!
//! A clone, a run folder and a run's branch in the project can each be the only place that
//! holds some work. [`judge`] decides whether one of them may go, and returns a [`Cleared`]
//! that nothing else can make; [`Cleared::remove`] is the only way to delete one. Two
//! authorities clear a deletion: proof that everything in it is in the project, and the
//! owner's own `task land discard`.
//!
//! What counts as proof for a clone is in [`prove_clone`]. Whatever cannot be answered (a
//! git that fails, a timeout, a warning in place of an answer, an unreadable file) keeps the
//! work, with a reason the user is shown.
//!
//! A deletion begins with one rename, so a name that was judged always stands for something
//! whole: `work` becomes [`REMOVING_DIR`], `<run-id>` becomes `<run-id>.removing`. Whatever
//! carries such a name was cleared already and is deleted without a second look, also by a
//! later scan after a removal that was cut short.
//!
//! [`remove_litter`] and [`remove_host_file`] are for what the host itself wrote (logs,
//! locks, an agent's config directory). They refuse a clone and a run's record.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::launcher::push::{self, planted};

use super::land::{
    branches_in_use, planted_findings, ref_commit, scan_base, tracked_ref, BranchUse, UseKind,
};
use super::merge::clean_text;
use super::store::{valid_oneoff_run_id, RunRecord};
use super::{BRANCH_PREFIX, LAND_DIR, LAND_LOCK_FILE, RUN_FILE, WORK_DIR};

/// The name a clone gets, in the directory it sits in, once it was cleared.
pub(crate) const REMOVING_DIR: &str = "work.removing";

/// What a run folder's name ends with once it was cleared.
const REMOVING_SUFFIX: &str = ".removing";

/// How long one read of a clone may take. A clone with a large build output is slow to list.
const READ_BUDGET: Duration = Duration::from_secs(120);

/// How many file names a reason for keeping a clone lists.
const NAMED: usize = 3;

/// How many commits one git call is asked about.
const COMMITS_PER_CALL: usize = 100;

/// The most tags and remote-tracking refs of a clone that are looked up one by one.
const MAX_SINGLE_LOOKUPS: usize = 200;

/// The most directories one `git check-ignore` call is asked about.
const DIRS_PER_CALL: usize = 200;

/// What stands to be deleted.
#[derive(Clone, Copy)]
pub(crate) enum Subject<'a> {
    /// The clone `<holder>/work`. Its planted-file baseline sits beside it. `base` is the
    /// commit the run's work started from: what is below it was the user's own.
    Clone {
        holder: &'a Path,
        base: Option<&'a str>,
    },
    /// The run folder `<project_dir>/<id>`, `record` when it could be read.
    RunDir {
        project_dir: &'a Path,
        id: &'a str,
        record: Option<&'a RunRecord>,
    },
    /// The run's branch in the project, at `head`. With proof, `landed_in` names the branch
    /// that must contain it.
    TrackedBranch {
        run_id: &'a str,
        head: &'a str,
        landed_in: Option<&'a str>,
    },
}

/// Why something may be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Authority {
    /// Everything in it must be proved to be in the project.
    Proof,
    /// The owner asked for exactly this deletion.
    Discard,
}

/// A deletion [`judge`] allowed.
#[must_use]
pub(crate) struct Cleared(What);

enum What {
    Clone(PathBuf),
    RunDir(PathBuf),
    Branch {
        project: PathBuf,
        reference: String,
        head: String,
    },
}

/// Whether `subject` may be deleted. `Err` is the reason to keep it.
pub(crate) fn judge(
    project: &Path,
    subject: Subject<'_>,
    authority: Authority,
) -> Result<Cleared, String> {
    match subject {
        Subject::Clone { holder, base } => {
            let clone = holder.join(WORK_DIR);
            if authority == Authority::Proof {
                prove_clone(project, holder, &clone, base)?;
            }
            Ok(Cleared(What::Clone(clone)))
        }
        Subject::RunDir {
            project_dir,
            id,
            record,
        } => {
            let dir = checked_run_dir(project_dir, id)?;
            if authority == Authority::Proof {
                if record.is_some() && ref_commit(project, &tracked_ref(id))?.is_some() {
                    return Err(format!("{BRANCH_PREFIX}{id} is still in the project"));
                }
                let base = record.and_then(scan_base);
                for holder in clone_holders(&dir)? {
                    prove_clone(project, &holder, &holder.join(WORK_DIR), base)?;
                }
            }
            Ok(Cleared(What::RunDir(dir)))
        }
        Subject::TrackedBranch {
            run_id,
            head,
            landed_in,
        } => {
            let reference = tracked_ref(run_id);
            let uses = branches_in_use(project)?;
            if let Some(used) = uses.iter().find(|u| u.reference == reference) {
                return Err(format!(
                    "{BRANCH_PREFIX}{run_id} {} {}; {}",
                    used.verb(),
                    used.path.display(),
                    used.remedy()
                ));
            }
            if authority == Authority::Proof {
                let target = landed_in.ok_or("no branch is known that has its work")?;
                let target_ref = format!("refs/heads/{target}");
                let holds =
                    |u: &&BranchUse| u.reference == target_ref && u.kind != UseKind::CheckedOut;
                if let Some(used) = uses.iter().find(holds) {
                    return Err(format!(
                        "{target} {} the worktree {}",
                        used.verb(),
                        used.path.display()
                    ));
                }
                let args = ["merge-base", "--is-ancestor", head, &target_ref];
                if !push::git_in(project, &args, push::GIT_QUICK).success {
                    return Err(format!("the run's head is not in {target}"));
                }
            }
            Ok(Cleared(What::Branch {
                project: project.to_path_buf(),
                reference,
                head: head.to_owned(),
            }))
        }
    }
}

impl Cleared {
    /// Delete it. A clone or run folder is renamed first; an error after that leaves the
    /// rest to [`finish_clone_removal`] and [`finish_run_removals`].
    pub(crate) fn remove(self) -> Result<(), String> {
        let said = |path: &Path, e: io::Error| format!("remove {}: {e}", path.display());
        match self.0 {
            What::Clone(clone) => {
                if fs::symlink_metadata(&clone).is_err() {
                    return Ok(());
                }
                let aside = clone.with_file_name(REMOVING_DIR);
                remove_tree(&aside).map_err(|e| said(&aside, e))?;
                step("set the clone aside");
                fs::rename(&clone, &aside).map_err(|e| said(&clone, e))?;
                remove_tree(&aside).map_err(|e| said(&aside, e))
            }
            What::RunDir(dir) => {
                let mut name = dir.file_name().unwrap_or_default().to_owned();
                name.push(REMOVING_SUFFIX);
                let aside = dir.with_file_name(name);
                remove_run_tree(&aside).map_err(|e| said(&aside, e))?;
                step("set the run folder aside");
                fs::rename(&dir, &aside).map_err(|e| said(&dir, e))?;
                remove_run_tree(&aside).map_err(|e| said(&aside, e))
            }
            What::Branch {
                project,
                reference,
                head,
            } => {
                step("delete the run's branch");
                let args = ["update-ref", "-d", &reference, &head];
                let deleted = push::git_in(&project, &args, push::GIT_QUICK);
                if deleted.success {
                    Ok(())
                } else {
                    Err(push::redact_urls(&deleted.last_error))
                }
            }
        }
    }
}

/// The canonical path of the run dir `<project_dir>/<id>`, checked for a recursive delete:
/// a real directory (never a symlink) whose canonical parent is the project's one-off
/// directory.
fn checked_run_dir(project_dir: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_oneoff_run_id(id) {
        return Err(format!("{id:?} is not a one-off run id"));
    }
    let run_dir = project_dir.join(id);
    let meta = fs::symlink_metadata(&run_dir).map_err(|e| format!("{}: {e}", run_dir.display()))?;
    if !meta.file_type().is_dir() {
        return Err(format!("{} is not a directory", run_dir.display()));
    }
    let canonical = fs::canonicalize(&run_dir).map_err(|e| e.to_string())?;
    let parent = fs::canonicalize(project_dir).map_err(|e| e.to_string())?;
    if canonical.parent() != Some(parent.as_path()) {
        return Err(format!(
            "{} does not sit directly under the project's one-off directory",
            run_dir.display()
        ));
    }
    Ok(canonical)
}

/// The directories of the run folder `dir` that hold a `work`: the folder itself and the
/// numbered attempts of its landings.
fn clone_holders(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut candidates = vec![dir.to_path_buf()];
    let land = dir.join(LAND_DIR);
    let unreadable = |e: io::Error| format!("could not read {}: {e}", land.display());
    match fs::read_dir(&land) {
        Ok(entries) => {
            let mut attempts = Vec::new();
            for entry in entries {
                attempts.push(entry.map_err(unreadable)?.path());
            }
            attempts.sort();
            candidates.extend(attempts.into_iter().filter(|path| is_real_dir(path)));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(e)),
    }
    let mut holders = Vec::new();
    for holder in candidates {
        let work = holder.join(WORK_DIR);
        match fs::symlink_metadata(&work) {
            Ok(_) => holders.push(holder),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not look at {}: {e}", work.display())),
        }
    }
    Ok(holders)
}

// ------------------------------------------------------------------ the proof for a clone

/// Prove that deleting `clone` loses nothing. In this order:
///
/// 1. It is a directory, and the planted-file check finds nothing git-relevant against the
///    baseline in `baseline_dir`. That check reads files only, and no git runs in the clone
///    before it.
/// 2. The check saw the whole tree, no other repository is inside, no merge, rebase or the
///    like is unfinished, and no linked worktree is outside.
/// 3. Every commit that a ref, a detached HEAD, a worktree's HEAD, a stash or a reflog of the
///    clone reaches, above `base`, is in a branch or tag of the project. A branch that a
///    rebase or bisect holds does not count. Tags and remote-tracking refs came with the
///    clone and are fine while the project has their object.
/// 4. The clone and its linked worktrees have no change, no untracked file and no index entry
///    that hides one. Files a committed `.gitignore` ignores may go, except those under a
///    `.planning/` folder.
fn prove_clone(
    project: &Path,
    baseline_dir: &Path,
    clone: &Path,
    base: Option<&str>,
) -> Result<(), String> {
    if !is_real_dir(clone) {
        return Err("the run's clone is not a directory".to_owned());
    }
    let snapshot = planted::snapshot(clone);
    let findings = planted_findings(baseline_dir, clone, &snapshot).len();
    if findings > 0 {
        return Err(format!(
            "{findings} git-relevant planted finding(s) in the clone; its commits cannot be \
             checked safely"
        ));
    }
    refuse_partial(&snapshot)?;
    let worktrees = linked_worktrees(clone)?;
    let git_dir = clone.join(".git");
    refuse_unfinished(&git_dir)?;
    for worktree in &worktrees {
        refuse_unfinished(&worktree.admin)?;
    }
    refuse_other_repositories(clone, &worktrees)?;
    commits_are_in_the_project(project, clone, base)?;
    let present: Vec<&Path> = worktrees.iter().filter_map(|w| w.path.as_deref()).collect();
    nothing_uncommitted(clone, "the clone", &present)?;
    for worktree in &worktrees {
        match &worktree.path {
            Some(path) => {
                let place = format!("the clone's worktree {}", worktree.name);
                nothing_uncommitted(path, &place, &present)?;
            }
            None => nothing_staged(clone, worktree)?,
        }
    }
    Ok(())
}

fn refuse_partial(snapshot: &planted::Snapshot) -> Result<(), String> {
    if snapshot.truncated {
        return Err("the clone has too many files to check it whole".to_owned());
    }
    Ok(())
}

/// Hardened git in a clone, with everything pinned that a clone's own config could use to
/// hide a change. A failure, and a warning beside an answer, are errors.
fn read_clone(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut full = vec![
        "--no-optional-locks",
        "-c",
        "core.fileMode=true",
        "-c",
        "core.checkStat=default",
        "-c",
        "core.trustctime=true",
        "-c",
        "core.ignoreStat=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.excludesFile=/dev/null",
        "-c",
        "core.quotePath=false",
    ];
    full.extend_from_slice(args);
    let run = push::git_in_clone(dir, &full, READ_BUDGET);
    if run.success && run.last_error.is_empty() {
        return Ok(run.stdout);
    }
    let command = args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"");
    Err(format!(
        "git {command} gave no clear answer in the clone: {}",
        clean_text(&push::redact_urls(&run.last_error), 200)
    ))
}

/// A linked worktree of a clone.
struct Linked {
    name: String,
    /// `<clone>/.git/worktrees/<name>`.
    admin: PathBuf,
    /// Its canonical path; `None` when it is gone from the disk.
    path: Option<PathBuf>,
}

/// The linked worktrees of `clone`. One that exists outside the clone is an error: deleting
/// the clone would break it.
fn linked_worktrees(clone: &Path) -> Result<Vec<Linked>, String> {
    let dir = clone.join(".git/worktrees");
    let unreadable = |path: &Path, e: io::Error| format!("could not read {}: {e}", path.display());
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(&dir, e)),
    };
    let root = fs::canonicalize(clone).map_err(|e| unreadable(clone, e))?;
    let mut found = Vec::new();
    for entry in entries {
        let admin = entry.map_err(|e| unreadable(&dir, e))?.path();
        let gitdir = admin.join("gitdir");
        let text = fs::read_to_string(&gitdir).map_err(|e| unreadable(&gitdir, e))?;
        let gitfile = admin.join(text.trim_end());
        let place = gitfile.parent().unwrap_or(&gitfile);
        let path = match fs::canonicalize(place) {
            // Another directory may have taken the place of one that is gone.
            Ok(path) => planted::gitfile_target(&path.join(".git"))
                .and_then(|target| fs::canonicalize(target).ok())
                .filter(|target| fs::canonicalize(&admin).is_ok_and(|a| a == *target))
                .map(|_| path),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                None
            }
            Err(e) => return Err(unreadable(place, e)),
        };
        if let Some(outside) = path.as_deref().filter(|p| !p.starts_with(&root)) {
            return Err(format!(
                "the clone has a linked worktree outside of it, {}",
                clean_text(&outside.display().to_string(), 200)
            ));
        }
        found.push(Linked {
            name: clean_text(&entry_name(&admin), 80),
            admin,
            path,
        });
    }
    Ok(found)
}

fn entry_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Files in a git directory that say an operation is half-way: it may keep changes that no
/// ref names.
const UNFINISHED: &[(&str, &str)] = &[
    ("MERGE_HEAD", "merge"),
    ("MERGE_AUTOSTASH", "merge"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("sequencer", "cherry-pick"),
];

fn refuse_unfinished(git_dir: &Path) -> Result<(), String> {
    for (name, what) in UNFINISHED {
        let path = git_dir.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(format!("the clone has an unfinished {what}")),
            Err(e) => return Err(format!("could not look at {}: {e}", path.display())),
        }
    }
    Ok(())
}

/// Refuse a clone with another repository inside: a `.git` below it that is neither its own
/// nor one of its worktrees', or the repository of a submodule.
fn refuse_other_repositories(clone: &Path, worktrees: &[Linked]) -> Result<(), String> {
    let root = fs::canonicalize(clone).map_err(|e| format!("could not read the clone: {e}"))?;
    let mut own: HashSet<PathBuf> = worktrees
        .iter()
        .filter_map(|w| Some(w.path.as_ref()?.join(".git")))
        .collect();
    own.insert(root.join(".git"));
    let mut module_dirs = vec![root.join(".git/modules")];
    module_dirs.extend(worktrees.iter().map(|w| w.admin.join("modules")));
    for dir in &module_dirs {
        match fs::read_dir(dir) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err("the clone has a submodule with a repository of its own".to_owned());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not read {}: {e}", dir.display())),
        }
    }
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let unreadable = |e: io::Error| format!("could not read {}: {e}", dir.display());
        for entry in fs::read_dir(&dir).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let path = entry.path();
            if entry.file_name() == ".git" {
                if !own.contains(&path) {
                    let inside = dir.strip_prefix(&root).unwrap_or(&dir);
                    return Err(format!(
                        "the clone has another repository inside, {}",
                        clean_text(&inside.display().to_string(), 200)
                    ));
                }
            } else if entry.file_type().map_err(unreadable)?.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Point 3 of [`prove_clone`].
fn commits_are_in_the_project(
    project: &Path,
    clone: &Path,
    base: Option<&str>,
) -> Result<(), String> {
    let refs = read_clone(
        clone,
        &[
            "for-each-ref",
            "--format=%(objectname) %(objecttype) %(refname)",
        ],
    )?;
    let project_refs = push::git_in(
        project,
        &["for-each-ref", "--format=%(objectname)"],
        push::GIT_QUICK,
    );
    if !project_refs.success {
        return Err(format!(
            "could not list the project's refs: {}",
            project_refs.last_error
        ));
    }
    let known: HashSet<&str> = project_refs.stdout.lines().collect();
    let mut lookups = 0_usize;
    for line in refs.lines() {
        let mut fields = line.splitn(3, ' ');
        let (Some(sha), Some(kind), Some(name)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("the clone's refs could not be read".to_owned());
        };
        if name.starts_with("refs/remotes/") || name.starts_with("refs/tags/") {
            if known.contains(sha) {
                continue;
            }
            lookups += 1;
            let has = lookups <= MAX_SINGLE_LOOKUPS
                && push::git_in(project, &["cat-file", "-e", sha], push::GIT_QUICK).success;
            if !has {
                return Err(format!(
                    "{} in the clone is not in the project",
                    clean_text(name.trim_start_matches("refs/"), 120)
                ));
            }
        } else if kind != "commit" {
            return Err(format!(
                "{} in the clone does not point at a commit",
                clean_text(name, 120)
            ));
        }
    }

    let tips = commit_tips(clone, base)?;
    if tips.is_empty() {
        return Ok(());
    }
    // Ending or aborting a rebase or bisect moves the branch it holds.
    let held: Vec<String> = branches_in_use(project)?
        .into_iter()
        .filter(|u| u.kind != UseKind::CheckedOut)
        .filter_map(|u| {
            Some(format!(
                "--exclude={}",
                u.reference.strip_prefix("refs/heads/")?
            ))
        })
        .collect();
    let outside = |commits: &[String]| -> Result<bool, String> {
        let mut args = vec!["rev-list", "--max-count=1"];
        args.extend(commits.iter().map(String::as_str));
        args.push("--not");
        args.extend(held.iter().map(String::as_str));
        args.extend(["--branches", "--tags"]);
        let run = push::git_in(project, &args, READ_BUDGET);
        if run.success && run.last_error.is_empty() {
            Ok(!run.stdout.is_empty())
        } else {
            Err(run.last_error)
        }
    };
    for chunk in tips.chunks(COMMITS_PER_CALL) {
        if outside(chunk) == Ok(false) {
            continue;
        }
        // One of them is missing: name it.
        for tip in chunk {
            let short = &tip[..tip.len().min(12)];
            match outside(std::slice::from_ref(tip)) {
                Ok(false) => {}
                // git calls an object the project does not have a bad one.
                Err(why) if !why.contains("bad object") => {
                    return Err(format!(
                        "could not ask the project about commit {short}: {}",
                        clean_text(&push::redact_urls(&why), 200)
                    ))
                }
                Ok(true) | Err(_) => {
                    return Err(format!(
                        "commit {short} in the clone is not in any branch of the project"
                    ))
                }
            }
        }
    }
    Ok(())
}

/// The commits of `clone` that no other commit in the listing descends from: of everything
/// its refs, HEADs, stashes and reflogs reach, without the tags and remote-tracking refs it
/// was made with, above `base`.
fn commit_tips(clone: &Path, base: Option<&str>) -> Result<Vec<String>, String> {
    const REACH: [&str; 4] = [
        "--exclude=refs/remotes/*",
        "--exclude=refs/tags/*",
        "--all",
        "--reflog",
    ];
    let base = base.filter(|b| push::is_hex_sha(b)).filter(|b| {
        let commit = format!("{b}^{{commit}}");
        read_clone(clone, &["cat-file", "-e", &commit]).is_ok()
    });
    let Some(base) = base else {
        let mut args = vec!["rev-list", "--no-walk=unsorted"];
        args.extend(REACH);
        let listed = read_clone(clone, &args)?;
        let tips: BTreeSet<String> = listed.lines().map(str::to_owned).collect();
        return Ok(tips.into_iter().collect());
    };
    let below = format!("^{base}");
    let mut args = vec!["rev-list", "--parents"];
    args.extend(REACH);
    args.push(&below);
    let listed = read_clone(clone, &args)?;
    let mut has_child: HashMap<&str, bool> = HashMap::new();
    for line in listed.lines() {
        let mut shas = line.split_whitespace();
        if let Some(commit) = shas.next() {
            has_child.entry(commit).or_insert(false);
        }
        for parent in shas {
            has_child.insert(parent, true);
        }
    }
    let mut tips: Vec<String> = has_child
        .into_iter()
        .filter(|(_, child)| !child)
        .map(|(commit, _)| commit.to_owned())
        .collect();
    tips.sort();
    Ok(tips)
}

/// Point 4 of [`prove_clone`] for one working tree. `own` are the clone's worktrees, which
/// git lists as untracked directories.
fn nothing_uncommitted(tree: &Path, place: &str, own: &[&Path]) -> Result<(), String> {
    let changed = read_clone(
        tree,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=no",
            "--ignore-submodules=none",
        ],
    )?;
    refuse_files(&status_names(&changed), "uncommitted change(s)", place)?;

    let listed = read_clone(
        tree,
        &[
            "ls-files",
            "--others",
            "--exclude-per-directory=.gitignore",
            "-z",
        ],
    )?;
    let untracked: Vec<&str> = fields(&listed)
        .filter(|name| {
            !(name.ends_with('/')
                && fs::canonicalize(tree.join(name)).is_ok_and(|p| own.contains(&p.as_path())))
        })
        .collect();
    refuse_files(&untracked, "untracked file(s)", place)?;

    // A lowercase letter is an entry assumed unchanged, `S` one kept out of the working tree.
    let flags = read_clone(tree, &["ls-files", "-v", "-z"])?;
    let hidden: Vec<&str> = fields(&flags)
        .filter(|entry| entry.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S'))
        .map(|entry| entry.get(2..).unwrap_or(entry))
        .collect();
    refuse_files(&hidden, "file(s) whose changes git was told to skip", place)?;

    let planning = read_clone(
        tree,
        &[
            "ls-files",
            "--others",
            "-z",
            "--",
            ":(glob)**/.planning",
            ":(glob)**/.planning/**",
        ],
    )?;
    let planning: Vec<&str> = fields(&planning).collect();
    refuse_files(&planning, "ignored planning file(s)", place)?;
    refuse_private_ignores(tree, place)
}

/// The NUL-separated fields of a git listing.
fn fields(text: &str) -> impl Iterator<Item = &str> {
    text.split('\0').filter(|field| !field.is_empty())
}

/// The paths of `git status --porcelain=v1 -z` output whose leading blank may be gone.
fn status_names(text: &str) -> Vec<&str> {
    fields(text)
        .map(|entry| match entry.as_bytes().get(2) {
            Some(b' ') => &entry[3..],
            _ => entry.get(2..).unwrap_or(entry),
        })
        .collect()
}

/// `Err` naming how many files there are and some of them, unless there are none.
fn refuse_files(names: &[&str], what: &str, place: &str) -> Result<(), String> {
    if names.is_empty() {
        return Ok(());
    }
    let mut shown: Vec<String> = names
        .iter()
        .take(NAMED)
        .map(|name| clean_text(name, 100))
        .collect();
    if names.len() > NAMED {
        shown.push(format!("+{} more", names.len() - NAMED));
    }
    Err(format!(
        "{} {what} in {place}: {}",
        names.len(),
        shown.join(", ")
    ))
}

/// Refuse files that only an uncommitted `.gitignore` ignores (one that ignores itself is in
/// no listing). A `.gitignore` inside a directory that a committed one ignores is part of
/// that directory's content.
fn refuse_private_ignores(tree: &Path, place: &str) -> Result<(), String> {
    const IGNORES: &str = ":(glob)**/.gitignore";
    let private = read_clone(tree, &["ls-files", "--others", "-z", "--", IGNORES])?;
    let mut pending: Vec<&str> = fields(&private).collect();
    if pending.is_empty() {
        return Ok(());
    }
    let tracked = read_clone(tree, &["ls-files", "-z", "--", IGNORES])?;
    let committed: HashSet<&str> = fields(&tracked).collect();
    // From the top down, so that one answer covers everything inside a build directory.
    for depth in 1.. {
        let ancestor = |file: &str| -> Option<String> {
            let end = file.match_indices('/').nth(depth - 1)?.0;
            Some(file[..end].to_owned())
        };
        let dirs: BTreeSet<String> = pending.iter().filter_map(|file| ancestor(file)).collect();
        if dirs.is_empty() {
            break;
        }
        if dirs.len() > DIRS_PER_CALL {
            return Err(format!(
                "{} directories in {place} have a .gitignore that is not committed",
                dirs.len()
            ));
        }
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "core.excludesFile=/dev/null",
        ];
        args.extend(["check-ignore", "--verbose", "--"]);
        args.extend(dirs.iter().map(String::as_str));
        let run = push::git_in_clone(tree, &args, READ_BUDGET);
        if !run.last_error.is_empty() {
            return Err(format!(
                "git check-ignore gave no clear answer in {place}: {}",
                clean_text(&run.last_error, 200)
            ));
        }
        // `<source>:<line>:<pattern><TAB><path>`
        let covered: HashSet<&str> = run
            .stdout
            .lines()
            .filter_map(|line| {
                let (rule, path) = line.split_once('\t')?;
                let (source, rest) = rule.split_once(':')?;
                let (_, pattern) = rest.split_once(':')?;
                (committed.contains(source) && !pattern.starts_with('!')).then_some(path)
            })
            .collect();
        pending.retain(|file| ancestor(file).is_none_or(|dir| !covered.contains(dir.as_str())));
    }
    refuse_files(&pending, "uncommitted .gitignore file(s)", place)
}

/// The index of a worktree that is gone from the disk may still hold staged content.
fn nothing_staged(clone: &Path, worktree: &Linked) -> Result<(), String> {
    let git_dir = format!("--git-dir={}", worktree.admin.display());
    let args = [
        git_dir.as_str(),
        "diff-index",
        "--cached",
        "--quiet",
        "HEAD",
    ];
    let run = push::git_in_clone(clone, &args, READ_BUDGET);
    if run.success && run.last_error.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the clone's worktree {} is gone from the disk, and its index has changes or cannot be read",
        worktree.name
    ))
}

// ------------------------------------------------------------------------- the deleting

/// Finish a removal of the clone in `holder` that was cut short. Returns whether there was
/// one.
pub(crate) fn finish_clone_removal(holder: &Path) -> io::Result<bool> {
    let aside = holder.join(REMOVING_DIR);
    if fs::symlink_metadata(&aside).is_err() {
        return Ok(false);
    }
    remove_tree(&aside).map(|()| true)
}

/// Finish the removals of run folders under `project_dir` that were cut short, each under
/// its own land lock (`lock` takes it, `None` when somebody else holds it). Returns the ids that
/// are gone now, and a line for every one that could not be finished.
pub(crate) fn finish_run_removals<L>(
    project_dir: &Path,
    lock: impl Fn(&Path, &str) -> Option<L>,
) -> (Vec<String>, Vec<String>) {
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(project_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(REMOVING_SUFFIX) else {
            continue;
        };
        if !valid_oneoff_run_id(id) || !is_real_dir(&entry.path()) {
            continue;
        }
        let Some(_lock) = lock(&entry.path(), id) else {
            continue;
        };
        match remove_run_tree(&entry.path()) {
            Ok(()) => done.push(id.to_owned()),
            Err(e) => failed.push(format!(
                "{id}: could not finish its removal: {}: {e}",
                entry.path().display()
            )),
        }
    }
    (done, failed)
}

/// Delete a run folder that was set aside: its record last but for the lock, so that what is
/// left of it can still be told.
fn remove_run_tree(dir: &Path) -> io::Result<()> {
    if fs::symlink_metadata(dir).is_err() {
        return Ok(());
    }
    make_dirs_writable(dir)?;
    for path in sorted_entries(dir)? {
        if path
            .file_name()
            .is_some_and(|n| n != RUN_FILE && n != LAND_LOCK_FILE)
        {
            remove_tree(&path)?;
        }
    }
    for name in [RUN_FILE, LAND_LOCK_FILE] {
        step(&format!("delete {name}"));
        remove_tree(&dir.join(name))?;
    }
    step("delete the empty run folder");
    gone(fs::remove_dir(dir))
}

fn sorted_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    found.sort();
    Ok(found)
}

/// Delete `path` and everything in it, without following a symlink, one top-level entry at a
/// time. A tree with read-only directories in it (a module cache an agent's build left) is
/// made writable first.
fn remove_tree(path: &Path) -> io::Result<()> {
    if !is_real_dir(path) {
        return gone(fs::remove_file(path));
    }
    make_dirs_writable(path)?;
    for entry in sorted_entries(path)? {
        step(&format!("delete {}", entry_name(&entry)));
        if is_real_dir(&entry) {
            gone(fs::remove_dir_all(&entry))?;
        } else {
            gone(fs::remove_file(&entry))?;
        }
    }
    gone(fs::remove_dir(path))
}

/// What is gone already needs no deleting.
fn gone(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Whether `path` is a directory itself, not a link to one.
pub(crate) fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Give every real directory in the tree at `root` u+rwx. Links are not followed.
fn make_dirs_writable(root: &Path) -> io::Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let meta = fs::symlink_metadata(&dir)?;
        if !meta.file_type().is_dir() {
            continue;
        }
        let mode = meta.permissions().mode();
        if mode & 0o700 != 0o700 {
            fs::set_permissions(&dir, fs::Permissions::from_mode(mode | 0o700))?;
        }
        for entry in fs::read_dir(&dir)?.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(entry.path());
            }
        }
    }
    Ok(())
}

/// Delete something the host made in a run folder, a directory with its content. Refuses a
/// run's record, a clone, and a directory with a clone in it.
pub(crate) fn remove_litter(path: &Path) -> io::Result<()> {
    let clone_at = |dir: &Path| fs::symlink_metadata(dir.join(".git")).is_ok();
    let holds_one = |dir: &Path| {
        clone_at(dir) || clone_at(&dir.join(WORK_DIR)) || clone_at(&dir.join(REMOVING_DIR))
    };
    let refused = path.file_name().is_some_and(|n| n == RUN_FILE)
        || (is_real_dir(path)
            && (holds_one(path) || sorted_entries(path)?.iter().any(|p| holds_one(p))));
    if refused {
        return Err(io::Error::other(format!(
            "{} is not litter: it holds a run's work or record",
            path.display()
        )));
    }
    remove_tree(path)
}

/// Delete one file the host made: a lock, a request. Refuses a run's record.
pub(crate) fn remove_host_file(path: &Path) -> io::Result<()> {
    if path.file_name().is_some_and(|n| n == RUN_FILE) {
        return Err(io::Error::other("a run's record is not litter"));
    }
    fs::remove_file(path)
}

/// Marks the moment before something that cannot be undone. A test can end the operation
/// there, as a killed process would ([`stops::before`]).
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn step(_name: &str) {}

#[cfg(test)]
pub(crate) use stops::step;

#[cfg(test)]
pub(crate) mod stops {
    use std::cell::RefCell;

    type Hook = Box<dyn FnMut(&str)>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Run the hook of this thread, if one is set. A hook that panics is gone afterwards.
    pub(crate) fn step(name: &str) {
        if let Some(mut hook) = HOOK.take() {
            hook(name);
            HOOK.set(Some(hook));
        }
    }

    /// Call `hook` with the name of every step this thread reaches while `work` runs.
    pub(crate) fn during<T>(hook: impl FnMut(&str) + 'static, work: impl FnOnce() -> T) -> T {
        HOOK.set(Some(Box::new(hook)));
        let done = work();
        HOOK.set(None);
        done
    }

    /// Run `work` and end it right before step number `n` (from 0) with a panic, which is
    /// caught here. Returns the name of that step, `None` when `work` has fewer steps.
    pub(crate) fn before(n: usize, work: impl FnOnce()) -> Option<String> {
        struct Killed(String);
        let mut left = n;
        let hook = move |name: &str| {
            if left == 0 {
                std::panic::resume_unwind(Box::new(Killed(name.to_owned())));
            }
            left -= 1;
        };
        let run = std::panic::AssertUnwindSafe(|| during(hook, work));
        match std::panic::catch_unwind(run) {
            Ok(()) => None,
            Err(cause) => match cause.downcast::<Killed>() {
                Ok(killed) => Some(killed.0),
                Err(cause) => std::panic::resume_unwind(cause),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oneoff::testing::{commit, git, put, try_git, World, RUN};

    /// What the rule says about the clone of the finished run of `world`.
    fn verdict(world: &World) -> Result<(), String> {
        let record = world.record(RUN);
        let holder = world.dir(RUN);
        let base = scan_base(&record);
        let subject = Subject::Clone {
            holder: &holder,
            base,
        };
        judge(&world.project, subject, Authority::Proof).map(|_| ())
    }

    type Leave = fn(&World, &Path);

    fn ignored_build(work: &Path, name: &str) {
        put(work, &format!("build/{name}"), "x\n");
    }

    fn add_worktree(work: &Path, at: &Path) {
        git(
            work,
            &["worktree", "add", "-q", "--detach", at.to_str().unwrap()],
        );
    }

    /// What a clone can hold that the project does not have, and the words that say so.
    const KEPT: &[(&str, &str, Leave)] = &[
        (
            "an edit",
            "1 uncommitted change(s) in the clone: a.txt",
            |_, w| {
                put(w, "a.txt", "edited\n");
            },
        ),
        (
            "a staged file",
            "1 uncommitted change(s) in the clone: s.txt",
            |_, w| {
                put(w, "s.txt", "staged\n");
                git(w, &["add", "s.txt"]);
            },
        ),
        (
            "untracked files",
            "4 untracked file(s) in the clone: 1, 2, 3, +1 more",
            |_, w| {
                for name in ["1", "2", "3", "4"] {
                    put(w, name, "x\n");
                }
            },
        ),
        ("a stash", "not in any branch of the project", |_, w| {
            put(w, "a.txt", "stashed\n");
            git(w, &["stash", "push", "-q"]);
        }),
        (
            "a detached commit",
            "not in any branch of the project",
            |_, w| {
                git(w, &["checkout", "-q", "--detach"]);
                commit(w, "d.txt", "d\n");
            },
        ),
        (
            "another branch",
            "not in any branch of the project",
            |_, w| {
                git(w, &["switch", "-q", "-c", "other"]);
                commit(w, "o.txt", "o\n");
                git(w, &["switch", "-q", "main"]);
            },
        ),
        (
            "a commit that was reset away",
            "not in any branch of the project",
            |_, w| {
                commit(w, "r.txt", "r\n");
                git(w, &["reset", "-q", "--hard", "HEAD~1"]);
            },
        ),
        (
            "a tag made in the clone",
            "tags/v1 in the clone is not in the project",
            |_, w| {
                git(w, &["tag", "-a", "-m", "v1", "v1"]);
            },
        ),
        (
            "a commit in a worktree",
            "not in any branch of the project",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                commit(&w.join("build/wt"), "w.txt", "w\n");
            },
        ),
        (
            "a file in a worktree",
            "1 untracked file(s) in the clone's worktree wt: n.txt",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                put(w, "build/wt/n.txt", "n\n");
            },
        ),
        (
            "a worktree outside",
            "a linked worktree outside",
            |world, w| {
                add_worktree(w, &world.root.path().join("outside"));
            },
        ),
        (
            "staged work of a worktree that is gone",
            "gone from the disk",
            |world, w| {
                let at = world.root.path().join("gone");
                add_worktree(w, &at);
                put(&at, "g.txt", "g\n");
                git(&at, &["add", "g.txt"]);
                fs::remove_dir_all(&at).unwrap();
            },
        ),
        (
            "another repository",
            "another repository inside, target/dep",
            |_, w| {
                put(w, "target/dep/x", "x\n");
                git(&w.join("target/dep"), &["init", "-q"]);
            },
        ),
        (
            "an edit git was told to assume away",
            "told to skip",
            |_, w| {
                git(w, &["update-index", "--assume-unchanged", "a.txt"]);
                put(w, "a.txt", "edited\n");
            },
        ),
        ("an edit outside the sparse set", "told to skip", |_, w| {
            git(w, &["update-index", "--skip-worktree", "a.txt"]);
            put(w, "a.txt", "edited\n");
        }),
        (
            "a file only the clone ignores",
            "1 untracked file(s)",
            |_, w| {
                fs::create_dir_all(w.join(".git/info")).unwrap();
                fs::write(w.join(".git/info/exclude"), "hidden.txt\n").unwrap();
                put(w, "hidden.txt", "x\n");
            },
        ),
        (
            "a directory that ignores itself",
            "uncommitted .gitignore file(s)",
            |_, w| {
                put(w, "scratch/.gitignore", "*\n");
                put(w, "scratch/x", "x\n");
            },
        ),
        ("an unfinished merge", "an unfinished merge", |_, w| {
            git(w, &["switch", "-q", "-c", "side", "HEAD~1"]);
            commit(w, "m.txt", "m\n");
            git(w, &["merge", "-q", "--no-ff", "--no-commit", "@{-1}"]);
        }),
        (
            "an index git cannot read",
            "gave no clear answer",
            |_, w| {
                fs::write(w.join(".git/index"), "garbage").unwrap();
            },
        ),
        ("a directory nobody can read", "could not read", |_, w| {
            ignored_build(w, "locked/x");
            let none = fs::Permissions::from_mode(0o000);
            fs::set_permissions(w.join("build/locked"), none).unwrap();
        }),
    ];

    #[test]
    fn a_clone_with_anything_the_project_lacks_is_kept_and_says_what() {
        for (what, reason, leave) in KEPT {
            let world = World::new();
            let (work, _) = world.finished_run(RUN);
            assert_eq!(verdict(&world), Ok(()), "{what}: clean before");
            leave(&world, &work);
            let said = verdict(&world);
            let _ = make_dirs_writable(&work);
            let why = said.expect_err(what);
            assert!(why.contains(reason), "{what}: {why}");
        }
    }

    #[test]
    fn what_the_project_has_or_calls_reproducible_does_not_keep_a_clone() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        ignored_build(&work, "out/a.o");
        // A tool's cache that ignores itself, inside a directory the project ignores.
        put(&work, "build/cache/.gitignore", "*\n");
        put(&work, "app.local", "x\n");
        add_worktree(&work, &work.join("build/wt"));
        let gone = world.root.path().join("gone");
        add_worktree(&work, &gone);
        fs::remove_dir_all(&gone).unwrap();
        assert_eq!(verdict(&world), Ok(()));
        let said = super::super::recycle::slim_run(&world.project, RUN, "removed");
        assert!(work.exists(), "not landed: {said:?}");
        let opts = super::super::land::LandOptions::new(Vec::new());
        super::super::land::merge(&world.project, RUN, &opts).unwrap();
        assert!(!work.exists(), "build output kept the clone");
    }

    #[test]
    fn ignored_planning_files_keep_a_clone_and_are_named() {
        let world = World::with_ignore(".planning/\nbuild/\n");
        let (work, _) = world.finished_run(RUN);
        put(&work, ".planning/quick/x/PLAN.md", "the plan\n");
        put(&work, "sub/.planning/STATE.md", "state\n");
        let opts = super::super::land::LandOptions::new(Vec::new());
        let said = super::super::land::merge(&world.project, RUN, &opts).unwrap();
        assert!(work.is_dir(), "{said}");
        let reason = "2 ignored planning file(s) in the clone: \
                      .planning/quick/x/PLAN.md, sub/.planning/STATE.md";
        assert!(said.contains(reason), "{said}");
    }

    #[test]
    fn a_look_that_did_not_see_the_whole_clone_keeps_it() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let whole = planted::snapshot_with_limit(&work, 100_000);
        assert_eq!(refuse_partial(&whole), Ok(()));
        let partial = planted::snapshot_with_limit(&work, 1);
        assert!(refuse_partial(&partial).is_err());
    }

    #[test]
    fn a_project_git_cannot_read_keeps_the_clone() {
        let world = World::new();
        world.finished_run(RUN);
        fs::write(world.project.join(".git/config"), "[broken").unwrap();
        assert!(verdict(&world).is_err());
    }

    #[test]
    fn a_commit_only_in_a_branch_that_a_rebase_holds_keeps_the_clone() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        git(&world.project, &["branch", "-q", "-D", &branch]);
        assert_eq!(verdict(&world), Ok(()), "main has the commit");
        let stopped = try_git(
            &world.project,
            &["rebase", "-q", "--exec", "false", "HEAD~1"],
        );
        assert!(!stopped.success, "the rebase stops at the failing command");
        assert_eq!(world.main(), head, "main still has the commit");
        let why = verdict(&world).expect_err("the end of the rebase moves main");
        assert!(why.contains("not in any branch of the project"), "{why}");
    }

    #[test]
    fn a_warning_beside_an_answer_from_the_clone_keeps_it() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        // git leaves such a ref out of its answer, says so and succeeds.
        put(&work, ".git/refs/tags/zero", &format!("{}\n", "0".repeat(40)));
        let listed = try_git(&work, &["for-each-ref"]);
        assert!(listed.success && !listed.last_error.is_empty());
        let why = verdict(&world).expect_err("a ref was left out");
        assert!(why.contains("gave no clear answer"), "{why}");
    }

    #[test]
    fn an_unfinished_rebase_in_a_worktree_keeps_the_clone() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let linked = work.join("build/wt");
        add_worktree(&work, &linked);
        put(&linked, "a.txt", "put away by the rebase\n");
        let stopped = try_git(
            &linked,
            &["rebase", "-q", "--autostash", "--exec", "false", "HEAD~1"],
        );
        assert!(!stopped.success, "the rebase stops at the failing command");
        assert_eq!(git(&linked, &["status", "--porcelain"]), "");
        let why = verdict(&world).expect_err("only the rebase knows the edit");
        assert!(why.contains("an unfinished rebase"), "{why}");
    }

    #[test]
    fn litter_never_includes_a_clone_or_a_record() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let dir = world.dir(RUN);
        for path in [&work, &dir, &dir.join(RUN_FILE)] {
            assert!(remove_litter(path).is_err(), "{}", path.display());
            assert!(path.exists());
        }
        assert!(remove_host_file(&dir.join(RUN_FILE)).is_err());
        put(&dir, "config/x", "x\n");
        remove_litter(&dir.join("config")).unwrap();
        assert!(!dir.join("config").exists());
    }

    /// The lines of the production code of `file` that delete or rename something.
    fn deleting_lines(text: &str) -> Vec<&str> {
        const WORDS: [&str; 6] = [
            "fs::remove_",
            "fs::rename(",
            "\"branch\", \"-D\"",
            "\"branch\", \"-d\"",
            "\"update-ref\", \"-d\"",
            "\"worktree\", \"remove\"",
        ];
        let production = text.split("mod tests {").next().unwrap();
        production
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//"))
            .filter(|line| WORDS.iter().any(|word| line.contains(word)))
            .collect()
    }

    #[test]
    fn nothing_but_the_rule_deletes_in_the_one_off_code() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/oneoff");
        let mut seen = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = entry_name(&path);
            let text = fs::read_to_string(&path).unwrap();
            let found = deleting_lines(&text);
            seen += 1;
            match name.as_str() {
                "removal.rs" => assert!(found.len() > 3, "the scan sees no delete: {found:?}"),
                // Test support.
                "testing.rs" | "removal_proof.rs" => {}
                // The queue of messages to a running agent; it holds no work.
                "inbox.rs" => {}
                // The atomic write of a stop request.
                "cancel.rs" => assert!(
                    found.iter().all(|l| l.starts_with("fs::rename(&temp")),
                    "{found:?}"
                ),
                _ => assert!(found.is_empty(), "{name}: {found:?}"),
            }
        }
        assert!(seen > 15, "{seen} files");
    }
}
