//! The one rule for deleting a run's work, and the only functions that delete it.
//!
//! A clone, a run folder and a run's branch in the project can each be the only place that
//! holds some work. Each goes in one order: rename it, then prove that nothing is lost with
//! it, then delete it. Whatever is written by the old path after the rename is not in what
//! was proved, and stays. [`judge`] renames and proves, and returns a [`Cleared`] that
//! nothing else can make; [`Cleared::remove`] is the only way to delete one. Two authorities
//! clear a deletion: proof that everything in it is in the project, and the owner's own
//! `task land discard`.
//!
//! For both, no scope or process of the run may still work in a clone ([`refuse_occupants`]):
//! that is asked before the rename, and after it once more. Only the owner's discard can say
//! that a process nobody can look at has nothing to do with the run.
//!
//! What counts as proof for a clone is in [`prove_clone`]. A project whose git data is not its
//! own proves nothing, so [`judge`] asks for that first. Whatever cannot be answered (a
//! git that fails, a timeout, a warning in place of an answer, an unreadable file) keeps the
//! work, with a reason the user is shown.
//!
//! | Name | Means |
//! |------|-------|
//! | `work`, `<run-id>`, `gsd-oneoff/<run-id>` | the clone, the run folder, the run's branch |
//! | the name with `.aside` behind it | set aside and not proved: it gets its name back |
//! | a folder with `.removing` behind it | cleared: it is deleted without a second look |
//!
//! All of this happens under the run's land lock. A [`Cleared`] that is dropped gives the
//! name back. After a kill the next holder of the lock does that ([`give_names_back`],
//! [`own_branch`], [`finish_run_removals`]), or finishes the deletion.
//!
//! [`remove_litter`] and [`remove_host_file`] are for what the host itself wrote (logs,
//! locks, an agent's config directory). They refuse a clone and a run's record.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::launcher::push::agent_clone::own_clone_data;
use crate::launcher::push::{self, planted};

use super::hooks::own_project;
use super::land::{
    adopt, branches_in_use, is_in, is_run_branch, planted_findings, real_branch, ref_commit,
    ref_commits, scan_base, tracked_ref, BranchUse, UseKind,
};
use super::merge::clean_text;
use super::occupants::{refuse_occupants, InUse, Run};
use super::store::valid_oneoff_run_id;
use super::unshown;
use super::{ASIDE_DIR, ASIDE_SUFFIX, BRANCH_PREFIX, LAND_DIR, LAND_LOCK_FILE, RUN_FILE, WORK_DIR};

/// What a folder's name ends with once it was cleared.
const REMOVING_SUFFIX: &str = ".removing";

/// The name a clone has once it was cleared.
pub(crate) const REMOVING_DIR: &str = "work.removing";

/// How long one read of a clone may take. A clone with a large build output is slow to list.
const READ_BUDGET: Duration = Duration::from_secs(120);

/// How many file names a reason for keeping a clone lists.
const NAMED: usize = 3;

/// How many commits one git call is asked about.
const COMMITS_PER_CALL: usize = 100;

/// The most remote-tracking refs of a clone that are looked up one by one.
const MAX_SINGLE_LOOKUPS: usize = 200;

/// How much is read of a file that marks a folder as a cache. The `.gitignore` in one has a
/// line or two.
const MAX_MARKER: u64 = 4096;

/// The most directories one `git check-ignore` call is asked about.
const DIRS_PER_CALL: usize = 200;

/// What stands to be deleted.
#[derive(Clone, Copy)]
pub(crate) enum Subject<'a> {
    /// The clone `<holder>/work` of `run`. Its planted-file baseline sits beside it. `base`
    /// is the commit the run's work started from: what is below it was the user's own.
    Clone {
        holder: &'a Path,
        run: Run<'a>,
        base: Option<&'a str>,
    },
    /// The run folder `<project_dir>/<run-id>`.
    RunDir { project_dir: &'a Path, run: Run<'a> },
    /// The run's branch in the project, at `head`. With proof, `landed_in` names the branch
    /// that must contain it, or a symbolic ref to it. That is never a run's branch.
    TrackedBranch {
        run_id: &'a str,
        head: &'a str,
        landed_in: Option<&'a str>,
    },
}

/// Why something may be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Authority<'a> {
    /// Everything in it must be proved to be in the project.
    Proof,
    /// The owner asked for exactly this deletion.
    Discard {
        /// The processes nobody can look at that have nothing to do with the run, by the
        /// owner's word: each by its name and pid, as a refusal named it.
        unrelated: &'a [String],
    },
}

/// Something that was set aside and that [`judge`] allowed to delete.
///
/// It gets its name back when this is dropped without [`Cleared::remove`]. Not while the
/// thread unwinds: a panic then leaves what a killed process leaves.
#[must_use]
pub(crate) struct Cleared {
    what: What,
    /// The name was given back, or the deletion began.
    settled: bool,
}

enum What {
    Clone(SetAside),
    RunDir(SetAside),
    Branch {
        project: PathBuf,
        run_id: String,
        head: String,
    },
}

/// A folder that has the name [`aside_of`] its own.
struct SetAside {
    /// Its own path, as it was given.
    name: PathBuf,
    /// The canonical path it had under that name.
    canonical: PathBuf,
}

impl SetAside {
    /// Rename the folder `name`, right after `step_name`.
    fn take(name: PathBuf, step_name: &str) -> Result<SetAside, String> {
        let failed = |e: io::Error| format!("could not set {} aside: {e}", name.display());
        let canonical = fs::canonicalize(&name).map_err(failed)?;
        step(step_name);
        // `rename` replaces nothing but an empty folder.
        fs::rename(&name, aside_of(&name)).map_err(failed)?;
        Ok(SetAside { name, canonical })
    }

    /// Where it is now.
    fn now(&self) -> PathBuf {
        aside_of(&self.name)
    }

    /// The folder at `inside` of this one.
    fn moved(&self, inside: &Path) -> Moved {
        Moved {
            was: [&self.name, &self.canonical]
                .map(|was| was.join(inside))
                .into(),
            now: self.now().join(inside),
        }
    }
}

/// A folder that was renamed. Paths stored in it before still begin with its old one.
struct Moved {
    /// Its old path, as it was given and canonical.
    was: Vec<PathBuf>,
    now: PathBuf,
}

impl Moved {
    /// The path that the stored `path` stands for: the same one below the new path when it
    /// lies below the old one.
    fn here(&self, path: &Path) -> PathBuf {
        let path = normalize(path);
        let inside = self.was.iter().find_map(|was| path.strip_prefix(was).ok());
        inside.map_or_else(|| path.clone(), |inside| self.now.join(inside))
    }
}

/// `path` without `.` and with every `..` resolved as text.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

fn with_suffix(name: &Path, suffix: &str) -> PathBuf {
    let mut last = name.file_name().unwrap_or_default().to_owned();
    last.push(suffix);
    name.with_file_name(last)
}

/// The path the folder `name` has while it is set aside.
fn aside_of(name: &Path) -> PathBuf {
    with_suffix(name, ASIDE_SUFFIX)
}

/// `Err` with the reason when a scope or a process of `run` may still work in one of the
/// clones of the run folder `dir`. `unrelated` is the owner's word, as in
/// [`Authority::Discard`].
pub(crate) fn nobody_works_in(
    project: &Path,
    run: Run<'_>,
    dir: &Path,
    unrelated: &[String],
) -> Result<(), InUse> {
    let clones: Vec<(PathBuf, PathBuf)> = clones_in(dir)?
        .into_iter()
        .map(|(holder, name)| {
            let clone = holder.join(name);
            (holder, clone)
        })
        .collect();
    refuse_occupants(project, run, &clones, unrelated)
}

/// Set `subject` aside and decide whether it may be deleted. `Err` is the reason to keep it;
/// it then has its name back. The caller holds the run's land lock.
pub(crate) fn judge(
    project: &Path,
    subject: Subject<'_>,
    authority: Authority<'_>,
) -> Result<Cleared, String> {
    let unrelated = match authority {
        Authority::Proof => {
            // A project that takes objects from elsewhere proves nothing.
            own_project(project)?;
            &[][..]
        }
        Authority::Discard { unrelated } => unrelated,
    };
    let cleared = |what| Cleared {
        what,
        settled: false,
    };
    match subject {
        Subject::Clone { holder, run, base } => {
            let name = holder.join(WORK_DIR);
            give_back(&name)?;
            if !is_real_dir(&name) {
                return Err("the run's clone is not a directory".to_owned());
            }
            let nobody_works_at = |clone: &Path| {
                let clones = [(holder.to_path_buf(), clone.to_path_buf())];
                refuse_occupants(project, run, &clones, unrelated).map_err(|in_use| in_use.why)
            };
            nobody_works_at(&name)?;
            let set_aside = SetAside::take(name, "set the clone aside")?;
            let clone = set_aside.moved(Path::new(""));
            cleared(What::Clone(set_aside)).when(|| {
                nobody_works_at(&clone.now)?;
                match authority {
                    Authority::Proof => prove_clone(project, holder, &clone, base),
                    Authority::Discard { .. } => Ok(()),
                }
            })
        }
        Subject::RunDir { project_dir, run } => {
            let Run { id, record } = run;
            let name = project_dir.join(id);
            if valid_oneoff_run_id(id) {
                give_back(&name)?;
            }
            check_run_dir(project_dir, id)?;
            let nobody_works_below = |dir: &Path| {
                nobody_works_in(project, run, dir, unrelated).map_err(|in_use| in_use.why)
            };
            nobody_works_below(&name)?;
            let set_aside = SetAside::take(name, "set the run folder aside")?;
            let now = set_aside.now();
            let moved = |inside: &Path| set_aside.moved(inside);
            let clones = clones_in(&now).map(|found| {
                let paths = found.into_iter().map(|(holder, name)| {
                    let inside = holder.strip_prefix(&now).unwrap_or(&holder);
                    let mut clone = moved(&inside.join(WORK_DIR));
                    clone.now = holder.join(name);
                    (holder, clone)
                });
                paths.collect::<Vec<_>>()
            });
            cleared(What::RunDir(set_aside)).when(|| {
                let clones = clones?;
                nobody_works_below(&now)?;
                match authority {
                    Authority::Discard { .. } => return Ok(()),
                    Authority::Proof => {}
                }
                if record.is_some() && run_branch(project, id)?.is_some() {
                    return Err(format!("{BRANCH_PREFIX}{id} is still in the project"));
                }
                let base = record.and_then(scan_base);
                clones
                    .iter()
                    .try_for_each(|(holder, clone)| prove_clone(project, holder, clone, base))
            })
        }
        Subject::TrackedBranch {
            run_id,
            head,
            landed_in,
        } => {
            let target = match (authority, landed_in) {
                (Authority::Discard { .. }, _) => None,
                (Authority::Proof, None) => {
                    return Err("no branch is known that has its work".to_owned())
                }
                (Authority::Proof, Some(name)) => Some(real_branch(project, name)?),
            };
            let target = target.as_deref();
            if let Some(target) = target.filter(|target| is_run_branch(target)) {
                return Err(format!(
                    "{target} is a run's branch, and those do not keep another's work"
                ));
            }
            if own_branch(project, run_id)?.is_none() {
                return Err(format!("{BRANCH_PREFIX}{run_id} is not in the project"));
            }
            refuse_a_used_branch(project, run_id, target)?;
            step("set the run's branch aside");
            rename_branch(project, run_id, Way::Aside)?;
            cleared(What::Branch {
                project: project.to_path_buf(),
                run_id: run_id.to_owned(),
                head: head.to_owned(),
            })
            .when(|| {
                if run_branch(project, run_id)?.as_deref() != Some(head) {
                    return Err(format!("{BRANCH_PREFIX}{run_id} is not at the run's head"));
                }
                if let Some(target) = target {
                    if ref_commit(project, &format!("refs/heads/{target}"))?.is_none() {
                        return Err(format!("{target} is not in the project"));
                    }
                    if !is_in(project, head, &format!("refs/heads/{target}"))? {
                        return Err(format!("the run's head is not in {target}"));
                    }
                }
                refuse_a_used_branch(project, run_id, target)
            })
        }
    }
}

impl Cleared {
    /// Itself when `proof` holds, otherwise the reason it does not.
    fn when(self, proof: impl FnOnce() -> Result<(), String>) -> Result<Cleared, String> {
        match proof() {
            Ok(()) => Ok(self),
            Err(why) => Err(self.keep(why)),
        }
    }

    /// Where the folder is now; the project for a branch.
    pub(crate) fn path(&self) -> PathBuf {
        match &self.what {
            What::Clone(dir) | What::RunDir(dir) => dir.now(),
            What::Branch { project, .. } => project.clone(),
        }
    }

    /// Give the name back because of `why`. Returns `why`, and what went wrong with that.
    pub(crate) fn keep(mut self, why: String) -> String {
        self.settled = true;
        match self.name_back() {
            Ok(()) => why,
            Err(e) => format!("{why}; {e}"),
        }
    }

    fn name_back(&self) -> Result<(), String> {
        match &self.what {
            What::Clone(dir) | What::RunDir(dir) => give_back(&dir.name).map(|_| ()),
            What::Branch {
                project, run_id, ..
            } => own_branch(project, run_id).map(|_| ()),
        }
    }

    /// Delete it. After an error the name was given back, or the folder has the name that
    /// lets [`finish_clone_removal`] and [`finish_run_removals`] do the rest.
    pub(crate) fn remove(mut self) -> Result<(), String> {
        let said = |path: &Path, e: io::Error| format!("remove {}: {e}", path.display());
        type Delete = fn(&Path) -> io::Result<()>;
        let (dir, delete, marked): (_, Delete, _) = match &self.what {
            What::Clone(dir) => (dir, remove_tree, "mark the clone as cleared"),
            What::RunDir(dir) => (dir, remove_run_tree, "mark the run folder as cleared"),
            What::Branch {
                project,
                run_id,
                head,
            } => {
                step("delete the run's branch");
                let reference = format!("{}{ASIDE_SUFFIX}", tracked_ref(run_id));
                // Without `--no-deref` the branch that a symbolic ref ends at would go.
                let args = ["update-ref", "--no-deref", "-d", &reference, head];
                let deleted = super::hooks::git_for_run(project, run_id, &args, push::GIT_QUICK);
                // git can fail after it deleted a ref: the refs say whether it is gone.
                if deleted.success || branch_names(project, run_id) == Ok([None, None]) {
                    self.settled = true;
                    return Ok(());
                }
                let why = push::redact_urls(&deleted.last_error);
                return Err(self.keep(why));
            }
        };
        let (aside, removing) = (dir.now(), with_suffix(&dir.name, REMOVING_SUFFIX));
        let renamed = delete(&removing)
            .map_err(|e| said(&removing, e))
            .and_then(|()| {
                step(marked);
                fs::rename(&aside, &removing).map_err(|e| said(&aside, e))
            });
        if let Err(why) = renamed {
            return Err(self.keep(why));
        }
        self.settled = true;
        delete(&removing).map_err(|e| said(&removing, e))
    }
}

impl Drop for Cleared {
    fn drop(&mut self) {
        if self.settled || std::thread::panicking() {
            return;
        }
        if let Err(e) = self.name_back() {
            tracing::warn!("{e}");
        }
    }
}

// ------------------------------------------------------------------- giving a name back

/// Give the folder that was set aside its own name `name` back. Returns whether there was
/// one. Nothing is replaced: folders without a file in them make way, and anything else at
/// `name` stays, as the folder that was set aside does.
fn give_back(name: &Path) -> Result<bool, String> {
    let aside = aside_of(name);
    match fs::symlink_metadata(&aside) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("could not look at {}: {e}", aside.display())),
        Ok(meta) if !meta.is_dir() => {
            return Err(format!("{} is not a directory", aside.display()));
        }
        Ok(_) => {}
    }
    step("give the name back");
    let free = remove_empty(name)
        .map_err(|e| format!("could not look at {}: {e}", name.display()))?
        .is_none();
    if !free {
        return Err(format!(
            "{} was set aside, and {} was written in its place; both are kept",
            aside.display(),
            name.display()
        ));
    }
    fs::rename(&aside, name).map(|()| true).map_err(|e| {
        format!(
            "could not rename {} back to {}: {e}",
            aside.display(),
            name.display()
        )
    })
}

/// Give the clones in the run folder `run_dir` that were set aside their name back. For
/// whoever has just taken its land lock.
pub(crate) fn give_names_back(run_dir: &Path) {
    let mut holders = vec![run_dir.to_path_buf()];
    if let Ok(attempts) = sorted_entries(&run_dir.join(LAND_DIR)) {
        holders.extend(attempts.into_iter().filter(|path| is_real_dir(path)));
    }
    for holder in holders {
        // What cannot be renamed is refused, with the reason, by whoever judges the clone.
        if let Err(e) = give_back(&holder.join(WORK_DIR)) {
            tracing::warn!("{e}");
        }
    }
}

/// Whether the run folder or attempt dir `holder` has a clone, by its own name. The answer is
/// no only when nothing is there: what cannot be looked at, or is no directory, is an error.
pub(crate) fn has_clone(holder: &Path) -> Result<bool, String> {
    has_folder(&holder.join(WORK_DIR))
}

/// [`has_clone`], where one that could not get its name back after it was set aside counts too.
pub(crate) fn has_clone_by_any_name(holder: &Path) -> Result<bool, String> {
    Ok(has_folder(&holder.join(WORK_DIR))? || has_folder(&holder.join(ASIDE_DIR))?)
}

fn has_folder(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(format!("{} is not a directory", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("could not look at {}: {e}", path.display())),
    }
}

/// Delete the folder `dir` when there is no file in it at any depth. Returns the files (or
/// links, or anything else that is no folder) in it otherwise, `None` when nothing is there
/// any more.
fn remove_empty(dir: &Path) -> io::Result<Option<Vec<String>>> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_dir() => return Ok(Some(vec![entry_name(dir)])),
        Ok(_) => {}
    }
    let (files, folders) = tree_of(dir)?;
    if !files.is_empty() {
        return Ok(Some(files));
    }
    // From the bottom up. Only an empty folder can go this way.
    for folder in folders.iter().rev() {
        if let Err(e) = gone(fs::remove_dir(folder)) {
            let (files, _) = tree_of(dir)?;
            return if files.is_empty() {
                Err(e)
            } else {
                Ok(Some(files))
            };
        }
    }
    Ok(None)
}

/// Everything below `dir` that is no folder, by its path in there, and the folders, `dir`
/// first and each before what is in it. Links are not followed.
pub(super) fn tree_of(dir: &Path) -> io::Result<(Vec<String>, Vec<PathBuf>)> {
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                stack.push(entry.path());
            } else {
                let path = entry.path();
                let inside = path.strip_prefix(dir).unwrap_or(&path);
                files.push(inside.to_string_lossy().into_owned());
            }
        }
        folders.push(folder);
    }
    files.sort();
    Ok((files, folders))
}

/// What was written by the clone's own path in `holder` while the clone was deleted: the
/// reason to keep it. A folder without a file in it goes.
pub(crate) fn written_meanwhile(holder: &Path) -> Result<(), String> {
    let name = holder.join(WORK_DIR);
    match remove_empty(&name) {
        Ok(None) => Ok(()),
        Ok(Some(files)) => {
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            refuse_files(
                &files,
                "file(s) written while the clone was deleted",
                WORK_DIR,
            )
        }
        Err(e) => Err(format!("could not look at {}: {e}", name.display())),
    }
}

/// Which way a run's branch is renamed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Aside,
    Back,
}

/// The commits the run's branch points at, under its own name and under the one it has while
/// it is set aside.
fn branch_names(project: &Path, run_id: &str) -> Result<[Option<String>; 2], String> {
    let name = tracked_ref(run_id);
    let aside = format!("{name}{ASIDE_SUFFIX}");
    let found = ref_commits(project, &[&name, &aside])?;
    if found.iter().all(Option::is_some) {
        return Err(format!(
            "{BRANCH_PREFIX}{run_id} and {BRANCH_PREFIX}{run_id}{ASIDE_SUFFIX} are both in the \
             project; delete the one that is not needed"
        ));
    }
    let mut found = found.into_iter();
    Ok([found.next().flatten(), found.next().flatten()])
}

/// The commit the run's branch points at, under whichever of its names it has. `None` when
/// there is no such branch. For a caller without the run's land lock.
pub(crate) fn run_branch(project: &Path, run_id: &str) -> Result<Option<String>, String> {
    let [own, aside] = branch_names(project, run_id)?;
    Ok(own.or(aside))
}

/// The commit the run's branch points at, `None` when there is no such branch. One that was
/// set aside gets its name back. For a caller that holds the run's land lock.
pub(crate) fn own_branch(project: &Path, run_id: &str) -> Result<Option<String>, String> {
    let [own, aside] = branch_names(project, run_id)?;
    if aside.is_none() {
        return Ok(own);
    }
    step("give the name back");
    rename_branch(project, run_id, Way::Back)?;
    Ok(aside)
}

/// Rename the run's branch, its reflog and configuration with it. The refs say afterwards
/// whether that happened: git can fail after it renamed a branch.
fn rename_branch(project: &Path, run_id: &str, way: Way) -> Result<(), String> {
    let name = format!("{BRANCH_PREFIX}{run_id}");
    let aside = format!("{name}{ASIDE_SUFFIX}");
    let (from, to) = match way {
        Way::Aside => (&name, &aside),
        Way::Back => (&aside, &name),
    };
    let args = ["branch", "-m", from, to];
    let renamed = super::hooks::git_for_run(project, run_id, &args, push::GIT_QUICK);
    let [own, aside] = branch_names(project, run_id)?;
    let there = match way {
        Way::Aside => aside.is_some(),
        Way::Back => own.is_some(),
    };
    if there {
        return Ok(());
    }
    Err(format!(
        "{from} could not be renamed: {}",
        push::redact_urls(&renamed.last_error)
    ))
}

/// Give the branches of `project` that were set aside their name back, each under the land
/// lock of its run when that has a folder (`lock` takes it, `None` when somebody else holds
/// it). Returns a line for every one that could not be renamed.
pub(crate) fn give_branches_back<L>(
    project: &Path,
    project_dir: &Path,
    lock: impl Fn(&Path, &str) -> Option<L>,
) -> Vec<String> {
    let pattern = format!("refs/heads/{BRANCH_PREFIX}");
    let args = ["for-each-ref", "--format=%(refname)", &pattern];
    let listed = match ask_project(project, &args, push::GIT_QUICK) {
        Ok(listed) => listed,
        Err(why) => {
            return vec![format!(
                "could not look for branches that were set aside: {why}"
            )]
        }
    };
    let ids = listed.lines().filter_map(|name| {
        let id = name.strip_prefix(&pattern)?.strip_suffix(ASIDE_SUFFIX)?;
        valid_oneoff_run_id(id).then_some(id)
    });
    let mut failed = Vec::new();
    for id in ids {
        let dir = project_dir.join(id);
        let held = is_real_dir(&dir).then(|| lock(&dir, id));
        if matches!(held, Some(None)) {
            continue;
        }
        if let Err(why) = own_branch(project, id) {
            failed.push(format!("{id}: {why}"));
        }
    }
    failed
}

/// Refuse while a worktree uses the run's branch, or a rebase or bisect holds `target`.
pub(crate) fn refuse_a_used_branch(
    project: &Path,
    run_id: &str,
    target: Option<&str>,
) -> Result<(), String> {
    let name = tracked_ref(run_id);
    let names = [format!("{name}{ASIDE_SUFFIX}"), name];
    let uses = branches_in_use(project)?;
    if let Some(used) = uses.iter().find(|u| names.contains(&u.reference)) {
        return Err(format!(
            "{BRANCH_PREFIX}{run_id} {} {}; {}",
            used.verb(),
            used.path.display(),
            used.remedy()
        ));
    }
    let Some(target) = target else {
        return Ok(());
    };
    let target_ref = format!("refs/heads/{target}");
    let holds = |u: &&BranchUse| u.reference == target_ref && u.kind != UseKind::CheckedOut;
    match uses.iter().find(holds) {
        Some(used) => Err(format!(
            "{target} {} the worktree {}",
            used.verb(),
            used.path.display()
        )),
        None => Ok(()),
    }
}

/// Check the run dir `<project_dir>/<id>` for a recursive delete: a real directory (never a
/// symlink) whose canonical parent is the project's one-off directory.
fn check_run_dir(project_dir: &Path, id: &str) -> Result<(), String> {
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
    Ok(())
}

/// The clones in the run folder `dir`, its own and those of the numbered attempts of its
/// landings: the directory each sits in, and its name there. One that was cleared is none.
fn clones_in(dir: &Path) -> Result<Vec<(PathBuf, &'static str)>, String> {
    let mut holders = vec![dir.to_path_buf()];
    let land = dir.join(LAND_DIR);
    let unreadable = |e: io::Error| format!("could not read {}: {e}", land.display());
    match fs::read_dir(&land) {
        Ok(entries) => {
            let mut attempts = Vec::new();
            for entry in entries {
                attempts.push(entry.map_err(unreadable)?.path());
            }
            attempts.sort();
            holders.extend(attempts.into_iter().filter(|path| is_real_dir(path)));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(e)),
    }
    let mut clones = Vec::new();
    for holder in holders {
        for name in [WORK_DIR, ASIDE_DIR] {
            let clone = holder.join(name);
            match fs::symlink_metadata(&clone) {
                Ok(_) => clones.push((holder.clone(), name)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("could not look at {}: {e}", clone.display())),
            }
        }
    }
    Ok(clones)
}

// ------------------------------------------------------------------ the proof for a clone

/// Prove that deleting `clone`, which was set aside, loses nothing. In this order:
///
/// 1. It is a directory with a repository of its own. Its linked worktrees are inside of it,
///    no merge, rebase or the like is unfinished in any of them, and no other repository is
///    inside. Their git directories hold no file but git's own plain data.
/// 2. The planted-file check finds nothing git-relevant against the baseline in
///    `holder`, and saw the whole tree. Its git data is its own ([`own_clone_data`]).
///    Everything up to here reads files only: no git runs in the clone before it.
/// 3. No directory that git takes for a submodule holds a file: git lists none of them. The
///    project has every LFS object of the clone.
/// 4. Every commit that a ref, a detached HEAD, a worktree's HEAD, a stash or a reflog of the
///    clone reaches, above `base`, is in a branch or tag of the project. That includes the
///    refs that belong to one worktree alone ([`PER_WORKTREE`]), for every linked worktree,
///    also one whose folder is gone. A branch that a rebase or bisect holds does not count.
///    The project has every tag of the clone, under its name and at its object, and the
///    object of every remote-tracking ref.
/// 5. The clone and its linked worktrees have no change, no untracked file and no index entry
///    that hides one. Files a committed `.gitignore` ignores may go, and so may those in a
///    cache folder ([`Caches`]), except those under a `.planning/` folder.
/// 6. Every tracked file has the bytes that the project can give back: those git writes for
///    the commit, those of the committed blob, or those of an LFS object the project has.
fn prove_clone(
    project: &Path,
    holder: &Path,
    clone: &Moved,
    base: Option<&str>,
) -> Result<(), String> {
    if !is_real_dir(&clone.now) {
        return Err("the run's clone is not a directory".to_owned());
    }
    let git_dir = clone.now.join(".git");
    match fs::symlink_metadata(&git_dir) {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let (files, _) = tree_of(&clone.now)
                .map_err(|e| format!("could not read {}: {e}", clone.now.display()))?;
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            return refuse_files(&files, "file(s) and no repository", "the clone");
        }
        Ok(_) => return Err("the clone's .git is not a directory".to_owned()),
        Err(e) => return Err(format!("could not look at {}: {e}", git_dir.display())),
    }
    let worktrees = linked_worktrees(clone)?;
    refuse_unfinished(&git_dir)?;
    for worktree in &worktrees {
        refuse_unfinished(&worktree.admin)?;
    }
    refuse_other_repositories(&clone.now, &worktrees)?;
    unshown::refuse_files_in_git_dirs(&clone.now)?;
    let snapshot = planted::snapshot(&clone.now);
    let findings: Vec<String> = planted_findings(holder, &clone.now, &snapshot)
        .iter()
        .filter(|finding| !names_an_own_worktree(finding, &clone.now, &worktrees))
        .filter(|finding| !unshown::is_a_hook_of_the_project(project, &clone.now, finding))
        .map(planted::Finding::render)
        .collect();
    if !findings.is_empty() {
        let named: Vec<&str> = findings.iter().map(String::as_str).collect();
        return Err(format!(
            "{} git-relevant planted finding(s) in the clone ({}); it stays, because it cannot \
             be checked while they are there",
            named.len(),
            some_of(&named)
        ));
    }
    refuse_partial(&snapshot)?;
    adopt(project, &clone.now)?;
    own_clone_data(&clone.now)?;

    let (main, linked, gone) = trees_of(&clone.now, &worktrees)?;
    let trees = || std::iter::once(&main).chain(&linked);
    trees().try_for_each(unshown::refuse_files_of_submodules)?;
    unshown::refuse_lfs_objects(project, &clone.now)?;
    let others: Vec<&Tree> = linked.iter().chain(&gone).collect();
    commits_are_in_the_project(project, &main, &others, base)?;
    trees().try_for_each(nothing_uncommitted)?;
    gone.iter().try_for_each(nothing_staged)?;
    trees().try_for_each(|tree| unshown::refuse_contents(project, tree, holder))
}

fn refuse_partial(snapshot: &planted::Snapshot) -> Result<(), String> {
    if snapshot.truncated {
        return Err("the clone has too many files to check it whole".to_owned());
    }
    Ok(())
}

/// Whether `finding` is about nothing but the place of one of the clone's own worktrees: the
/// pointers between the two hold the path the clone had before it was set aside.
fn names_an_own_worktree(finding: &planted::Finding, clone: &Path, worktrees: &[Linked]) -> bool {
    let root = fs::canonicalize(clone).unwrap_or_else(|_| clone.to_path_buf());
    finding.kind == planted::FindingKind::WorktreePointer
        && worktrees.iter().any(|worktree| {
            let gitfile = worktree
                .path
                .as_ref()
                .and_then(|path| Some(path.strip_prefix(&root).ok()?.join(".git")));
            let gitdir = worktree.admin.strip_prefix(clone).ok();
            let gitdir = gitdir.map(|admin| admin.join("gitdir"));
            worktree.path.is_some()
                && [gitfile, gitdir]
                    .iter()
                    .flatten()
                    .any(|place| place.to_str() == Some(&finding.path))
        })
}

// ------------------------------------------------------------------- git in the proof

/// A working tree of the clone. git is told where its git directory is, because the
/// pointers of a renamed clone lead to its old path, and because git would otherwise look
/// for a repository above it.
pub(super) struct Tree {
    /// Canonical.
    pub path: PathBuf,
    /// Its git directory, relative to `path`.
    git_dir: String,
    /// What a reason calls it.
    pub place: String,
    /// The clone's worktrees below it. Each is a tree of its own.
    inside: Vec<PathBuf>,
}

impl Tree {
    /// Whether `path` is in one of the clone's worktrees below this tree.
    pub(super) fn has_worktree_at(&self, path: &Path) -> bool {
        self.inside.iter().any(|tree| path.starts_with(tree))
    }
}

/// The working tree of `clone`, those of its worktrees, and for each worktree that is gone
/// from the disk its git directory with the clone as working tree.
fn trees_of(clone: &Path, worktrees: &[Linked]) -> Result<(Tree, Vec<Tree>, Vec<Tree>), String> {
    let root = fs::canonicalize(clone).map_err(|e| format!("could not read the clone: {e}"))?;
    let own: Vec<&PathBuf> = worktrees.iter().filter_map(|w| w.path.as_ref()).collect();
    let tree = |path: &Path, git_dir: String, place: String| Tree {
        inside: own
            .iter()
            .filter(|other| *other != &path && other.starts_with(path))
            .map(|other| (*other).clone())
            .collect(),
        path: path.to_path_buf(),
        git_dir,
        place,
    };
    let (mut linked, mut gone) = (Vec::new(), Vec::new());
    for worktree in worktrees {
        let name = worktree.admin.file_name().unwrap_or_default();
        let Some(name) = name.to_str() else {
            return Err(format!(
                "the name of the clone's worktree {} cannot be read",
                worktree.name
            ));
        };
        let place = format!("the clone's worktree {}", worktree.name);
        let git_dir = format!(".git/worktrees/{name}");
        match &worktree.path {
            Some(path) => {
                let depth = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .components()
                    .count();
                linked.push(tree(path, "../".repeat(depth) + &git_dir, place));
            }
            None => gone.push(tree(&root, git_dir, place)),
        }
    }
    let main = tree(&root, ".git".to_owned(), "the clone".to_owned());
    Ok((main, linked, gone))
}

/// The word of a git command line that names the command.
fn command_of<'a>(args: &[&'a str]) -> &'a str {
    args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"")
}

/// Hardened git in a working tree of the clone, with the clone's own config and everything
/// pinned that it could use to hide a change. The only place where the proof runs git in a
/// clone, always after its planted-file check found nothing.
fn run_in_tree(tree: &Tree, args: &[&str]) -> Result<push::GitRun, String> {
    may_ask_git(command_of(args))?;
    let git_dir = format!("--git-dir={}", tree.git_dir);
    let mut full = vec![
        "--no-optional-locks",
        &git_dir,
        "--work-tree=.",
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
    Ok(push::agent_clone::git_for_the_removal_proof(
        &tree.path,
        &full,
        READ_BUDGET,
    ))
}

/// What git answers in a working tree of the clone. A failure, and a warning beside an
/// answer, are errors.
pub(super) fn read_tree(tree: &Tree, args: &[&str]) -> Result<String, String> {
    clear_answer(run_in_tree(tree, args)?, args, "the clone")
}

/// Hardened git in the project. The only place where the proof runs git there.
fn run_in_project(project: &Path, args: &[&str], budget: Duration) -> Result<push::GitRun, String> {
    may_ask_git(command_of(args))?;
    Ok(push::git_in(project, args, budget))
}

/// What git answers in the project. A failure, and a warning beside an answer, are errors.
pub(super) fn ask_project(
    project: &Path,
    args: &[&str],
    budget: Duration,
) -> Result<String, String> {
    clear_answer(run_in_project(project, args, budget)?, args, "the project")
}

/// The answer of a command that says yes with its exit status and prints nothing.
fn project_says(project: &Path, args: &[&str]) -> Result<bool, String> {
    let run = run_in_project(project, args, push::GIT_QUICK)?;
    if run.last_error.is_empty() {
        return Ok(run.success);
    }
    Err(no_clear_answer(&run, args, "the project"))
}

fn clear_answer(run: push::GitRun, args: &[&str], place: &str) -> Result<String, String> {
    if run.success && run.last_error.is_empty() {
        return Ok(run.stdout);
    }
    Err(no_clear_answer(&run, args, place))
}

fn no_clear_answer(run: &push::GitRun, args: &[&str], place: &str) -> String {
    format!(
        "git {} gave no clear answer in {place}: {}",
        command_of(args),
        clean_text(&push::redact_urls(&run.last_error), 200)
    )
}

/// A linked worktree of a clone.
struct Linked {
    name: String,
    /// `<clone>/.git/worktrees/<name>`.
    admin: PathBuf,
    /// Its canonical path; `None` when it is gone from the disk.
    path: Option<PathBuf>,
}

/// The linked worktrees of `clone`: a directory whose `.git` names the git directory that
/// names it, which in turn belongs to the clone. One that exists outside the clone is an
/// error: deleting the clone would break it.
fn linked_worktrees(clone: &Moved) -> Result<Vec<Linked>, String> {
    let dir = clone.now.join(".git/worktrees");
    let unreadable = |path: &Path, e: io::Error| format!("could not read {}: {e}", path.display());
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(&dir, e)),
    };
    let root = fs::canonicalize(&clone.now).map_err(|e| unreadable(&clone.now, e))?;
    let mut found = Vec::new();
    for entry in entries {
        let admin = entry.map_err(|e| unreadable(&dir, e))?.path();
        let read = |name: &str| {
            let file = admin.join(name);
            fs::read_to_string(&file).map_err(|e| unreadable(&file, e))
        };
        let gitfile = clone.here(&admin.join(read("gitdir")?.trim_end_matches(['\n', '\r'])));
        let place = gitfile.parent().unwrap_or(&gitfile);
        let path = match fs::canonicalize(place) {
            // Another directory may have taken the place of one that is gone.
            Ok(path) => planted::gitfile_target(&path.join(".git"))
                .and_then(|target| fs::canonicalize(clone.here(&target)).ok())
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
        let name = clean_text(&entry_name(&admin), 80);
        if let Some(outside) = path.as_deref().filter(|p| !p.starts_with(&root)) {
            return Err(format!(
                "the clone has a linked worktree outside of it, {}",
                clean_text(&outside.display().to_string(), 200)
            ));
        }
        let common = clone.here(&admin.join(read("commondir")?.trim_end_matches(['\n', '\r'])));
        if fs::canonicalize(common).ok() != Some(root.join(".git")) {
            return Err(format!("the clone's worktree {name} is not its own"));
        }
        found.push(Linked { name, admin, path });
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

/// The namespaces of refs that git keeps for each worktree apart. It lists them only when it
/// is asked with the git directory of that worktree.
const PER_WORKTREE: [&str; 3] = ["refs/worktree", "refs/bisect", "refs/rewritten"];

/// The commits that the refs of the linked worktree `tree` alone name.
fn commits_of_a_worktree(tree: &Tree) -> Result<Vec<String>, String> {
    let mut args = vec![
        "for-each-ref",
        "--format=%(objectname) %(objecttype) %(refname)",
    ];
    args.extend(PER_WORKTREE);
    let listed = read_tree(tree, &args)?;
    let mut commits = Vec::new();
    for line in listed.lines() {
        let mut fields = line.splitn(3, ' ');
        let (Some(sha), Some(kind), Some(name)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(format!("the refs of {} could not be read", tree.place));
        };
        if kind != "commit" {
            return Err(format!(
                "{} in {} does not point at a commit",
                clean_text(name, 120),
                clean_text(&tree.place, 120)
            ));
        }
        commits.push(sha.to_owned());
    }
    Ok(commits)
}

/// Point 4 of [`prove_clone`]. `others` are the linked worktrees of `clone`.
fn commits_are_in_the_project(
    project: &Path,
    clone: &Tree,
    others: &[&Tree],
    base: Option<&str>,
) -> Result<(), String> {
    let refs = read_tree(
        clone,
        &[
            "for-each-ref",
            "--format=%(objectname) %(objecttype) %(refname)",
        ],
    )?;
    let listing = ["for-each-ref", "--format=%(objectname) %(refname)"];
    let project_refs = ask_project(project, &listing, push::GIT_QUICK)?;
    // `<object> <name>`: what a tag has to share with one of the project.
    let refs_there: HashSet<&str> = project_refs.lines().collect();
    let known: HashSet<&str> = project_refs
        .lines()
        .filter_map(|line| Some(line.split_once(' ')?.0))
        .collect();
    let mut lookups = 0_usize;
    for line in refs.lines() {
        let mut fields = line.splitn(3, ' ');
        let (Some(sha), Some(kind), Some(name)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("the clone's refs could not be read".to_owned());
        };
        let is_tag = name.starts_with("refs/tags/");
        if is_tag || name.starts_with("refs/remotes/") {
            let has = if is_tag {
                !is_garbled(name) && refs_there.contains(&*format!("{sha} {name}"))
            } else if known.contains(sha) {
                true
            } else {
                lookups += 1;
                lookups <= MAX_SINGLE_LOOKUPS && project_says(project, &["cat-file", "-e", sha])?
            };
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

    let mut named = BTreeSet::new();
    for tree in others {
        named.extend(commits_of_a_worktree(tree)?);
    }
    let tips = commit_tips(clone, &named, base)?;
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
        let run = run_in_project(project, &args, READ_BUDGET)?;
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
/// was made with, and of what the commits `named` reach, above `base`. git leaves the refs
/// that belong to one linked worktree alone out of `--all`: they come in `named`.
fn commit_tips(
    clone: &Tree,
    named: &BTreeSet<String>,
    base: Option<&str>,
) -> Result<Vec<String>, String> {
    const REACH: [&str; 4] = [
        "--exclude=refs/remotes/*",
        "--exclude=refs/tags/*",
        "--all",
        "--reflog",
    ];
    let base = base.filter(|b| push::is_hex_sha(b)).filter(|b| {
        let commit = format!("{b}^{{commit}}");
        read_tree(clone, &["cat-file", "-e", &commit]).is_ok()
    });
    let Some(base) = base else {
        let mut args = vec!["rev-list", "--no-walk=unsorted"];
        args.extend(REACH);
        args.extend(named.iter().map(String::as_str));
        let listed = read_tree(clone, &args)?;
        let tips: BTreeSet<String> = listed.lines().map(str::to_owned).collect();
        return Ok(tips.into_iter().collect());
    };
    let below = format!("^{base}");
    let mut args = vec!["rev-list", "--parents"];
    args.extend(REACH);
    args.extend(named.iter().map(String::as_str));
    args.push(&below);
    let listed = read_tree(clone, &args)?;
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

/// Point 5 of [`prove_clone`] for one working tree.
fn nothing_uncommitted(tree: &Tree) -> Result<(), String> {
    let place = &tree.place;
    let changed = read_tree(
        tree,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--no-renames",
            "--untracked-files=no",
            "--ignore-submodules=none",
        ],
    )?;
    let mut uncommitted = Vec::new();
    for entry in status_names_with_entries(&changed) {
        if !unshown::is_lfs_content(tree, entry.0)? {
            uncommitted.push(entry.1);
        }
    }
    refuse_files(&uncommitted, "uncommitted change(s)", place)?;

    let listed = list_files(tree, &["--others", "--exclude-per-directory=.gitignore"])?;
    let mut caches = Caches::of(tree);
    let untracked = caches.leave_out(own_names(tree, &listed))?;
    refuse_files(&untracked, "untracked file(s)", place)?;

    // A lowercase letter is an entry assumed unchanged, `S` one kept out of the working tree.
    let flags = read_tree(tree, &["ls-files", "-v", "-z"])?;
    let hidden: Vec<&str> = fields(&flags)
        .filter(|entry| entry.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S'))
        .map(|entry| entry.get(2..).unwrap_or(entry))
        .collect();
    refuse_files(&hidden, "file(s) whose changes git was told to skip", place)?;

    let planning = list_files(
        tree,
        &[
            "--others",
            "--",
            ":(glob)**/.planning",
            ":(glob)**/.planning/**",
        ],
    )?;
    let planning = own_names(tree, &planning);
    refuse_files(&planning, "ignored planning file(s)", place)?;
    refuse_private_ignores(tree, &mut caches)
}

/// The names in a listing of `tree` that are not in one of the clone's worktrees below it:
/// git does not see that these are worktrees while the clone is set aside, and their own
/// listings have those files.
fn own_names<'a>(tree: &Tree, listing: &'a [String]) -> Vec<&'a str> {
    listing
        .iter()
        .map(String::as_str)
        .filter(|name| !tree.has_worktree_at(&tree.path.join(name)))
        .collect()
}

/// The names `git ls-files <args>` lists in `tree`. `-t` puts a letter and a blank before
/// each: the answer of a git call is trimmed, and without them a name that begins with a
/// blank would come first in it and lose that, or be gone when it is nothing but blanks.
fn list_files(tree: &Tree, args: &[&str]) -> Result<Vec<String>, String> {
    let listed = read_tree(tree, &[&["ls-files", "-t", "-z"], args].concat())?;
    let name = |field: &str| Some(field.split_once(' ')?.1.to_owned());
    let names = fields(&listed).map(name).collect::<Option<_>>();
    names.ok_or_else(|| format!("the files of {} could not be listed", tree.place))
}

/// Whether `name`, read from git, is not what the file or ref is called: git's answers are
/// read as text, and a byte that is none was replaced.
pub(super) fn is_garbled(name: &str) -> bool {
    name.contains(char::REPLACEMENT_CHARACTER)
}

/// The NUL-separated fields of a git listing.
pub(super) fn fields(text: &str) -> impl Iterator<Item = &str> {
    text.split('\0').filter(|field| !field.is_empty())
}

/// The paths of `git status --porcelain=v2 -z` output without renames and ignored files. Every entry begins
/// with its kind, so trimming the answer takes nothing from a name. One of another form is
/// named as it is.
pub(super) fn status_names(text: &str) -> Vec<&str> {
    let entries = status_names_with_entries(text);
    entries.into_iter().map(|(_, name)| name).collect()
}

/// Each entry of such output with its path.
fn status_names_with_entries(text: &str) -> Vec<(&str, &str)> {
    let name = |entry: &'_ str| -> Option<usize> {
        let fields_before = match entry.split_once(' ')?.0 {
            "?" => 1,
            "1" => 8,
            "u" => 10,
            _ => return None,
        };
        let blank = entry.match_indices(' ').nth(fields_before - 1)?.0;
        Some(blank + 1)
    };
    fields(text)
        .map(|entry| (entry, &entry[name(entry).unwrap_or(0)..]))
        .collect()
}

/// `Err` naming how many files there are and some of them, unless there are none.
pub(super) fn refuse_files(names: &[&str], what: &str, place: &str) -> Result<(), String> {
    if names.is_empty() {
        return Ok(());
    }
    let (count, shown) = (names.len(), some_of(names));
    Err(format!("{count} {what} in {place}: {shown}"))
}

/// The first of `names`, and how many more there are.
pub(super) fn some_of(names: &[&str]) -> String {
    first_of(names, NAMED)
}

/// The first `count` of `names`, and how many more there are.
pub(super) fn first_of(names: &[&str], count: usize) -> String {
    let mut shown: Vec<String> = names
        .iter()
        .take(count)
        .map(|name| match clean_text(name, 100) {
            // Without quotes a blank at either end could not be seen.
            shown if name.trim() != *name => format!("\"{shown}\""),
            shown => shown,
        })
        .collect();
    if names.len() > count {
        shown.push(format!("+{} more", names.len() - count));
    }
    shown.join(", ")
}

/// The cache folders of a tree, which a tool makes anew: untracked, with a `.gitignore` that
/// ignores everything and nothing else, and with a valid `CACHEDIR.TAG`.
struct Caches<'a> {
    tree: &'a Tree,
    /// What was found out about each folder that was asked about.
    judged: HashMap<String, bool>,
    /// The folders with a tracked file below them, once they were needed.
    tracked: Option<HashSet<String>>,
}

impl<'a> Caches<'a> {
    fn of(tree: &'a Tree) -> Caches<'a> {
        Caches {
            tree,
            judged: HashMap::new(),
            tracked: None,
        }
    }

    /// `names` without the files below a cache folder.
    fn leave_out<'n>(&mut self, names: Vec<&'n str>) -> Result<Vec<&'n str>, String> {
        let mut left = Vec::new();
        for name in names {
            let mut in_cache = false;
            for folder in folders_above(name) {
                in_cache = in_cache || self.is_cache(folder)?;
            }
            if !in_cache {
                left.push(name);
            }
        }
        Ok(left)
    }

    fn is_cache(&mut self, folder: &str) -> Result<bool, String> {
        if let Some(judged) = self.judged.get(folder) {
            return Ok(*judged);
        }
        let judged = is_marked_as_cache(&self.tree.path.join(folder)) && !self.tracks(folder)?;
        self.judged.insert(folder.to_owned(), judged);
        Ok(judged)
    }

    fn tracks(&mut self, folder: &str) -> Result<bool, String> {
        if self.tracked.is_none() {
            let files = list_files(self.tree, &[])?;
            let above = files.iter().flat_map(|file| folders_above(file));
            self.tracked = Some(above.map(str::to_owned).collect());
        }
        Ok(self.tracked.as_ref().is_some_and(|t| t.contains(folder)))
    }
}

/// The folders the file `name` is in, from the top down.
fn folders_above(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(end, _)| &name[..end])
}

/// Whether `dir` is a directory with the two files that mark a cache. A link never counts,
/// and neither does a file that cannot be read.
fn is_marked_as_cache(dir: &Path) -> bool {
    const TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
    let start_of = |name: &str| -> Option<Vec<u8>> {
        let path = dir.join(name);
        let meta = fs::symlink_metadata(&path).ok()?;
        let mut text = Vec::new();
        let file = meta.is_file().then(|| fs::File::open(&path))?.ok()?;
        file.take(MAX_MARKER).read_to_end(&mut text).ok()?;
        Some(text)
    };
    let ignores_all = |text: Vec<u8>| {
        let is_whole = (text.len() as u64) < MAX_MARKER;
        let text = String::from_utf8_lossy(&text);
        let mut patterns = text
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        is_whole && patterns.next() == Some("*") && patterns.next().is_none()
    };
    is_real_dir(dir)
        && start_of("CACHEDIR.TAG").is_some_and(|text| text.starts_with(TAG))
        && start_of(".gitignore").is_some_and(ignores_all)
}

/// Refuse files that only an uncommitted `.gitignore` ignores (one that ignores itself is in
/// no listing). A `.gitignore` inside a directory that a committed one ignores is part of
/// that directory's content.
fn refuse_private_ignores(tree: &Tree, caches: &mut Caches<'_>) -> Result<(), String> {
    let place = &tree.place;
    const IGNORES: &str = ":(glob)**/.gitignore";
    let private = list_files(tree, &["--others", "--", IGNORES])?;
    let mut pending = caches.leave_out(own_names(tree, &private))?;
    if pending.is_empty() {
        return Ok(());
    }
    let tracked = list_files(tree, &["--", IGNORES])?;
    let committed: HashSet<&str> = tracked.iter().map(String::as_str).collect();
    // From the top down, so that one answer covers everything inside a build directory.
    for depth in 1.. {
        let ancestor = |file: &str| -> Option<String> {
            let end = file.match_indices('/').nth(depth - 1)?.0;
            let dir = &file[..end];
            // A name that the answer would not give back as it is cannot be asked about.
            let is_whole = !is_garbled(dir) && dir.split('/').all(|part| part.trim() == part);
            is_whole.then(|| dir.to_owned())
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
        let mut args = vec!["check-ignore", "--verbose", "--"];
        args.extend(dirs.iter().map(String::as_str));
        // It fails without a word when it ignores none of them.
        let run = run_in_tree(tree, &args)?;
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
fn nothing_staged(worktree: &Tree) -> Result<(), String> {
    let run = run_in_tree(worktree, &["diff-index", "--cached", "--quiet", "HEAD"])?;
    if run.success && run.last_error.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} is gone from the disk, and its index has changes or cannot be read",
        worktree.place
    ))
}

// ------------------------------------------------------------------------- the deleting

/// How the name of a folder of [`with_private_folder`] begins. A scan tidies `.tmp*`.
const PRIVATE_PREFIX: &str = ".tmp-proof-";

/// Let `work` write into a new folder beside the clone in `holder`, which is gone
/// afterwards. The caller holds the land lock, so one that is there already is a leftover.
pub(super) fn with_private_folder<T>(
    holder: &Path,
    work: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let failed = |e: io::Error| format!("could not make a folder in {}: {e}", holder.display());
    for entry in fs::read_dir(holder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(PRIVATE_PREFIX) && is_real_dir(&entry.path()) {
            gone(fs::remove_dir_all(entry.path())).map_err(failed)?;
        }
    }
    let folder = tempfile::Builder::new()
        .prefix(PRIVATE_PREFIX)
        .tempdir_in(holder)
        .map_err(failed)?;
    work(folder.path())
}

/// Finish a removal of the clone in `holder` that was cut short. Returns whether there was
/// one.
pub(crate) fn finish_clone_removal(holder: &Path) -> io::Result<bool> {
    let aside = holder.join(REMOVING_DIR);
    if !is_there(&aside)? {
        return Ok(false);
    }
    remove_tree(&aside).map(|()| true)
}

/// Whether something is at `path`. Only a clear "not there" is a no.
pub(super) fn is_there(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Finish what was cut short with the run folders under `project_dir`: one that was set
/// aside gets its name back, one that was cleared is deleted, each under its own land lock
/// (`lock` takes it, `None` when somebody else holds it). Returns the ids that are gone now,
/// and a line for every one that could not be finished.
pub(crate) fn finish_run_removals<L>(
    project_dir: &Path,
    lock: impl Fn(&Path, &str) -> Option<L>,
) -> (Vec<String>, Vec<String>) {
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    let entries = match fs::read_dir(project_dir) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            failed.push(format!("could not read {}: {e}", project_dir.display()));
            None
        }
    };
    for entry in entries.into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let aside = name.strip_suffix(ASIDE_SUFFIX);
        let Some(id) = aside.or_else(|| name.strip_suffix(REMOVING_SUFFIX)) else {
            continue;
        };
        if !valid_oneoff_run_id(id) || !is_real_dir(&entry.path()) {
            continue;
        }
        let Some(held) = lock(&entry.path(), id) else {
            continue;
        };
        if aside.is_some() {
            let dir = project_dir.join(id);
            let back = give_back(&dir);
            drop(held);
            match back {
                // The lock file moved with the folder: taking and releasing the lock at its
                // new place removes it.
                Ok(_) => drop(lock(&dir, id)),
                Err(why) => failed.push(format!("{id}: {why}")),
            }
            continue;
        }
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
    if !is_there(dir)? {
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
    let names = [WORK_DIR, ASIDE_DIR, REMOVING_DIR];
    let holds_one =
        |dir: &Path| clone_at(dir) || names.iter().any(|name| clone_at(&dir.join(name)));
    let refused = path
        .file_name()
        .is_some_and(|n| n == RUN_FILE || n == WORK_DIR || n == ASIDE_DIR)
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

/// Asked before the proof starts git for `command`, and before the project's refs and
/// worktrees are read. A test can make git fail there ([`stops::failing`]).
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn may_ask_git(_command: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
pub(crate) use stops::may_ask_git;

#[cfg(test)]
pub(crate) mod stops {
    use std::cell::RefCell;

    type Hook = Box<dyn FnMut(&str)>;
    type Fails = Box<dyn FnMut(&str) -> bool>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static FAILS: RefCell<Option<Fails>> = const { RefCell::new(None) };
    }

    /// `Err` when the test wants this git to fail.
    pub(crate) fn may_ask_git(command: &str) -> Result<(), String> {
        let fails = FAILS.with_borrow_mut(|fails| fails.as_mut().is_some_and(|f| f(command)));
        if fails {
            return Err(format!("git {command} failed because a test wants it to"));
        }
        Ok(())
    }

    /// Run `work` with a git that fails wherever `fails` says so of its command. These calls
    /// are no steps: the steps have the same numbers with and without this.
    pub(crate) fn failing<T>(
        fails: impl FnMut(&str) -> bool + 'static,
        work: impl FnOnce() -> T,
    ) -> T {
        /// Takes the hook away, also when `work` panics.
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                FAILS.set(None);
            }
        }
        FAILS.set(Some(Box::new(fails)));
        let _over = Over;
        work()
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
    use crate::oneoff::testing::{commit, commit_gitlink, git, put, try_git, World, RUN};

    /// What the rule says about the clone of the finished run of `world`.
    fn verdict(world: &World) -> Result<(), String> {
        let record = world.record(RUN);
        let holder = world.dir(RUN);
        let base = scan_base(&record);
        let run = Run {
            id: RUN,
            record: Some(&record),
        };
        let subject = Subject::Clone {
            holder: &holder,
            run,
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

    /// A commit on top of HEAD that nothing but `reference` of the worktree `at` names.
    fn commit_in_ref(at: &Path, reference: &str) {
        let tree = git(at, &["rev-parse", "HEAD^{tree}"]);
        let made = git(at, &["commit-tree", "-p", "HEAD", "-m", reference, &tree]);
        git(at, &["update-ref", reference, &made]);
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
        (
            "a file with a blank name",
            "1 untracked file(s) in the clone: \" \"",
            |_, w| {
                put(w, " ", "x\n");
            },
        ),
        (
            "files with blanks at the ends of their names",
            "3 untracked file(s) in the clone: \" x\", \"x \", y z",
            |_, w| {
                for name in ["x ", " x", "y\nz"] {
                    put(w, name, "x\n");
                }
            },
        ),
        (
            "a file with a blank name in a worktree",
            "1 untracked file(s) in the clone's worktree wt: \" \"",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                put(w, "build/wt/ ", "x\n");
            },
        ),
        (
            "an edit of a file whose name ends with a blank",
            "2 uncommitted change(s) in the clone: \" a\", \"b \"",
            |_, w| {
                for name in [" a", "b "] {
                    put(w, name, "x\n");
                    git(w, &["add", "--", name]);
                }
            },
        ),
        (
            "a private .gitignore in a folder with a blank name",
            "1 uncommitted .gitignore file(s) in the clone: \" /.gitignore\"",
            |_, w| {
                put(w, " /.gitignore", "*\n");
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
            "a lightweight tag on a landed commit",
            "tags/v9 in the clone is not in the project",
            |_, w| {
                git(w, &["tag", "v9"]);
            },
        ),
        (
            "a tag the project has at another object",
            "tags/there in the clone is not in the project",
            |_, w| {
                git(w, &["tag", "-f", "there"]);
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
            "a commit in refs/worktree of a worktree",
            "not in any branch of the project",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                commit_in_ref(&w.join("build/wt"), "refs/worktree/keep");
            },
        ),
        (
            "a commit in refs/bisect of a worktree",
            "not in any branch of the project",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                commit_in_ref(&w.join("build/wt"), "refs/bisect/bad");
            },
        ),
        (
            "a commit in refs/rewritten of a worktree",
            "not in any branch of the project",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                commit_in_ref(&w.join("build/wt"), "refs/rewritten/onto");
            },
        ),
        (
            "a commit in a ref of a worktree that is gone",
            "not in any branch of the project",
            |world, w| {
                let at = world.root.path().join("gone");
                add_worktree(w, &at);
                commit_in_ref(&at, "refs/worktree/keep");
                fs::remove_dir_all(&at).unwrap();
            },
        ),
        (
            "a ref of a worktree at a file's content",
            "refs/worktree/blob in the clone's worktree wt does not point at a commit",
            |_, w| {
                let at = w.join("build/wt");
                add_worktree(w, &at);
                let blob = git(&at, &["rev-parse", "HEAD:a.txt"]);
                git(&at, &["update-ref", "refs/worktree/blob", &blob]);
            },
        ),
        (
            "a ref of a worktree that git leaves out of its answer",
            "gave no clear answer",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                let zero = format!("{}\n", "0".repeat(40));
                put(w, ".git/worktrees/wt/refs/worktree/zero", &zero);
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
                fs::write(w.join(".git/index"), "DIRC garbage").unwrap();
            },
        ),
        (
            "a file in .git",
            "1 file(s) in .git of the clone: sdd/progress.md",
            |_, w| {
                put(w, ".git/sdd/progress.md", "x\n");
            },
        ),
        (
            "a file in the git directory of a worktree",
            "1 file(s) in .git of the clone: worktrees/wt/notes.md",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                put(w, ".git/worktrees/wt/notes.md", "x\n");
            },
        ),
        (
            "a link in .git",
            "1 file(s) in .git of the clone: MERGE_MSG",
            |_, w| {
                std::os::unix::fs::symlink("../a.txt", w.join(".git/MERGE_MSG")).unwrap();
            },
        ),
        (
            "a file where git has a folder",
            "1 file(s) in .git of the clone: lost-found",
            |_, w| {
                put(w, ".git/lost-found", "x\n");
            },
        ),
        (
            "a folder in .git nobody can read",
            "could not read",
            |_, w| {
                put(w, ".git/sdd/progress.md", "x\n");
                let none = fs::Permissions::from_mode(0o000);
                fs::set_permissions(w.join(".git/sdd"), none).unwrap();
            },
        ),
        (
            "an object git found lost",
            "1 file(s) in .git of the clone: lost-found/other/",
            |_, w| {
                let id = "1".repeat(40);
                put(w, &format!(".git/lost-found/other/{id}"), "x\n");
            },
        ),
        (
            "the lock of an unfinished git",
            "1 file(s) in .git of the clone: index.lock",
            |_, w| {
                put(w, ".git/index.lock", "");
            },
        ),
        (
            "a patch that was being edited",
            "1 file(s) in .git of the clone: ADD_EDIT.patch",
            |_, w| {
                put(w, ".git/ADD_EDIT.patch", "+x\n");
            },
        ),
        (
            "a file in a submodule",
            "1 file(s) in the submodule vendor/lib of the clone: fix.c",
            |_, w| {
                put(w, "vendor/lib/fix.c", "x\n");
            },
        ),
        (
            "a planning file in a submodule",
            "1 file(s) in the submodule vendor/lib of the clone: .planning/STATE.md",
            |_, w| {
                put(w, "vendor/lib/.planning/STATE.md", "x\n");
            },
        ),
        (
            "a link in a submodule",
            "1 file(s) in the submodule vendor/lib of the clone: deep/link",
            |_, w| {
                fs::create_dir(w.join("vendor/lib/deep")).unwrap();
                std::os::unix::fs::symlink("x", w.join("vendor/lib/deep/link")).unwrap();
            },
        ),
        (
            "a file in a submodule of a worktree",
            "1 file(s) in the submodule vendor/lib of the clone's worktree wt: fix.c",
            |_, w| {
                add_worktree(w, &w.join("build/wt"));
                put(w, "build/wt/vendor/lib/fix.c", "x\n");
            },
        ),
        ("a directory nobody can read", "could not read", |_, w| {
            ignored_build(w, "node_modules/x");
            let none = fs::Permissions::from_mode(0o000);
            fs::set_permissions(w.join("build/node_modules"), none).unwrap();
        }),
    ];

    #[test]
    fn a_clone_with_anything_the_project_lacks_is_kept_and_says_what() {
        for (what, reason, leave) in KEPT {
            let world = World::new();
            commit_gitlink(&world.project, "vendor/lib");
            git(&world.project, &["tag", "there"]);
            git(&world.project, &["tag", "-a", "-m", "x", "annotated"]);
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
        let gone = world.root.path().join("gone");
        let base = world.record(RUN).base.unwrap();
        for at in [&work.join("build/wt"), &gone] {
            add_worktree(&work, at);
            // At the head of the run, and at the commit the clone was made from.
            for (reference, commit) in [
                ("refs/worktree/head", "HEAD"),
                ("refs/worktree/base", &base),
                ("refs/bisect/good", &base),
                ("refs/rewritten/onto", "HEAD"),
            ] {
                git(at, &["update-ref", reference, commit]);
            }
        }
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
    fn a_tag_the_project_lacks_keeps_the_clone_after_the_landing() {
        let there = ["v1", "-a", "-m", "v1"];
        for (args, name) in [
            (&["tag", "v9"][..], "v9"),
            (&["tag", "-a", "-m", "v9", "v9"], "v9"),
            (&["tag", "-f", "v1"], "v1"),
        ] {
            let world = World::new();
            git(&world.project, &[&["tag"], &there[..]].concat());
            let (work, _) = world.finished_run(RUN);
            assert_eq!(
                git(&work, &["tag"]),
                "v1",
                "the clone has the project's tag"
            );
            git(&work, args);
            let said = land(&world);
            assert!(work.is_dir(), "gone: {said}");
            let reason = format!("tags/{name} in the clone is not in the project");
            assert!(said.contains(&reason), "{said}");
            // The owner takes the tag over.
            let tag = format!("+refs/tags/{name}:refs/tags/{name}");
            git(
                &world.project,
                &["fetch", "-q", work.to_str().unwrap(), &tag],
            );
            scan(&world);
            assert!(!work.exists(), "{name}");
        }
    }

    #[test]
    fn a_warning_beside_an_answer_from_the_clone_keeps_it() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        // git leaves such a ref out of its answer, says so and succeeds.
        put(
            &work,
            ".git/refs/tags/zero",
            &format!("{}\n", "0".repeat(40)),
        );
        let listed = try_git(&work, &["for-each-ref"]);
        assert!(listed.success && !listed.last_error.is_empty());
        let why = verdict(&world).expect_err("a ref was left out");
        assert!(why.contains("gave no clear answer"), "{why}");
    }

    #[test]
    fn a_failing_listing_of_the_refs_of_any_worktree_keeps_the_clone() {
        let listings = |world: &World, failing: usize| {
            let asked = std::rc::Rc::new(std::cell::Cell::new(0));
            let count = asked.clone();
            let fails = move |command: &str| {
                let is_listing = command == "for-each-ref";
                count.set(count.get() + usize::from(is_listing));
                is_listing && count.get() == failing
            };
            let said = stops::failing(fails, || verdict(world));
            (said, asked.get())
        };
        let world = World::new();
        world.finished_run(RUN);
        let (said, without) = listings(&world, 0);
        assert_eq!(said, Ok(()));
        let world = World::new();
        with_worktrees(&world);
        let (said, with) = listings(&world, 0);
        assert_eq!(said, Ok(()));
        assert_eq!(with, without + 3, "one for each worktree");
        for failing in 1..=with {
            let (said, _) = listings(&world, failing);
            assert!(said.is_err(), "listing {failing} of {with}");
        }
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
    fn a_warning_beside_an_answer_from_the_project_keeps_the_clone() {
        let world = World::new();
        world.finished_run(RUN);
        let zero = format!("{}\n", "0".repeat(40));
        put(&world.project, ".git/refs/tags/zero", &zero);
        let why = verdict(&world).expect_err("a ref was left out");
        assert!(why.contains("gave no clear answer in the project"), "{why}");
    }

    #[test]
    fn a_file_with_a_blank_name_keeps_the_clone_after_the_landing() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        put(&work, " ", "x\n");
        let said = land(&world);
        assert!(work.join(" ").is_file(), "gone: {said}");
        let reason = "1 untracked file(s) in the clone: \" \"";
        assert!(said.contains(reason), "{said}");
    }

    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# A cache.\n";

    /// Make `dir` in the clone `work` a cache with one file in it.
    fn put_cache(work: &Path, dir: &str) {
        put(work, &format!("{dir}/.gitignore"), "*\n");
        put(work, &format!("{dir}/CACHEDIR.TAG"), TAG);
        put(work, &format!("{dir}/v/data.json"), "{}\n");
    }

    #[test]
    fn cache_folders_do_not_keep_a_clone() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        put_cache(&work, ".tool_cache");
        put_cache(&work, "sub/deeper/.tool_cache");
        put(
            &work,
            "sub/deeper/.tool_cache/.gitignore",
            "# Made by a tool.\n\n*\n",
        );
        put(&work, ".tool_cache/v/.gitignore", "!data.json\n");
        add_worktree(&work, &work.join("build/wt"));
        put_cache(&work.join("build/wt"), "sub/.tool_cache");
        assert_eq!(verdict(&world), Ok(()));
        let said = land(&world);
        assert!(!work.exists(), "{said}");
    }

    #[test]
    fn a_folder_that_only_looks_like_a_cache_keeps_the_clone() {
        type Change = fn(&Path);
        let rows: [(&str, &str, Change); 8] = [
            ("another pattern", ".gitignore file(s)", |w| {
                put(w, "c/.gitignore", "*\n!notes.md\n");
            }),
            ("a pattern for some files", "untracked file(s)", |w| {
                put(w, "c/.gitignore", "*.json\n");
            }),
            ("no tag file", ".gitignore file(s)", |w| {
                fs::remove_file(w.join("c/CACHEDIR.TAG")).unwrap();
            }),
            ("a wrong signature", ".gitignore file(s)", |w| {
                put(w, "c/CACHEDIR.TAG", "Signature: 0\n");
            }),
            ("the tag is a link", ".gitignore file(s)", |w| {
                fs::rename(w.join("c/CACHEDIR.TAG"), w.join("c/tag")).unwrap();
                std::os::unix::fs::symlink("tag", w.join("c/CACHEDIR.TAG")).unwrap();
            }),
            ("the .gitignore is a link", "gave no clear answer", |w| {
                fs::rename(w.join("c/.gitignore"), w.join("c/ignore")).unwrap();
                std::os::unix::fs::symlink("ignore", w.join("c/.gitignore")).unwrap();
            }),
            (
                "a planning file",
                "1 ignored planning file(s) in the clone: c/.planning/PLAN.md",
                |w| put(w, "c/.planning/PLAN.md", "the plan\n"),
            ),
            ("a tracked file", "uncommitted change(s)", |w| {
                git(w, &["add", "-f", "c/v/data.json"]);
            }),
        ];
        for (what, reason, change) in rows {
            let world = World::new();
            let (work, _) = world.finished_run(RUN);
            put_cache(&work, "c");
            assert_eq!(verdict(&world), Ok(()), "{what}: a cache before");
            change(&work);
            let why = verdict(&world).expect_err(what);
            assert!(why.contains(reason), "{what}: {why}");
        }
    }

    #[test]
    fn a_marked_folder_with_a_tracked_file_is_no_cache() {
        let world = World::new();
        let work = world.dead_run(RUN);
        put_cache(&work, "c");
        git(&work, &["add", "-f", "c/v/data.json"]);
        git(&work, &["commit", "-qm", "data"]);
        world.finish(RUN);
        let why = verdict(&world).expect_err("the folder is tracked");
        assert!(why.contains("uncommitted .gitignore file(s)"), "{why}");
    }

    // ------------------------------------------------------- rename, then prove, then delete

    fn land(world: &World) -> String {
        let opts = super::super::land::LandOptions::new(Vec::new());
        super::super::land::merge(&world.project, RUN, &opts).unwrap()
    }

    fn scan(world: &World) -> super::super::recycle::RecycleReport {
        super::super::recycle::recycle_project(&world.project)
    }

    /// The clones the run is listed with, each with its reason.
    fn listed(world: &World) -> Vec<(String, String)> {
        let view = super::super::store::load_view(&world.runs, RUN).unwrap();
        let kept = view.kept_clones().into_iter();
        kept.map(|kept| (kept.clone, kept.reason)).collect()
    }

    /// The names in the run folder that a clone can have.
    fn names(world: &World) -> Vec<&'static str> {
        let there = |name: &&str| world.dir(RUN).join(name).exists();
        let names = [WORK_DIR, ASIDE_DIR, REMOVING_DIR].into_iter();
        names.filter(there).collect()
    }

    #[test]
    fn a_file_written_right_before_the_clone_is_set_aside_keeps_it() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let late = work.join("late.txt");
        let hook = move |step: &str| {
            if step == "set the clone aside" {
                fs::write(&late, "late\n").unwrap();
            }
        };
        let said = stops::during(hook, || land(&world));
        assert!(work.join("late.txt").is_file(), "gone: {said}");
        let reason = "1 untracked file(s) in the clone: late.txt";
        assert!(said.contains(reason), "{said}");
        assert_eq!(names(&world), [WORK_DIR]);
        assert_eq!(listed(&world), [("work".to_owned(), reason.to_owned())]);
    }

    /// Do `operation` and write a file by the clone's path right before its step `n`.
    /// Returns the name of that step.
    fn write_before(n: usize, work: &Path, operation: impl FnOnce()) -> Option<String> {
        let at = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (mut left, late, note) = (n, work.join("late/late.txt"), at.clone());
        let hook = move |step: &str| {
            if left == 0 {
                fs::create_dir_all(late.parent().unwrap()).unwrap();
                fs::write(&late, "late\n").unwrap();
                note.replace(Some(step.to_owned()));
            }
            left = left.wrapping_sub(1);
        };
        stops::during(hook, operation);
        at.take()
    }

    #[test]
    fn a_file_written_by_the_old_path_at_any_step_stays_and_is_listed() {
        type Prepare = fn(&World) -> PathBuf;
        type Operation = fn(&World);
        let crashed: Prepare = |world| {
            let work = world.dead_run(RUN);
            commit(&work, "agent.txt", "agent\n");
            work
        };
        let dirty: Prepare = |world| {
            let (work, _) = world.finished_run(RUN);
            put(&work, "early.txt", "early\n");
            work
        };
        let rows: [(&str, Prepare, Operation); 3] = [
            ("a landing", |w| w.finished_run(RUN).0, |w| drop(land(w))),
            ("a landing that keeps the clone", dirty, |w| drop(land(w))),
            ("a recovery", crashed, |w| drop(scan(w))),
        ];
        for (what, prepare, operation) in rows {
            let mut seen = Vec::new();
            for n in 0.. {
                let world = World::new();
                let work = prepare(&world);
                let Some(step) = write_before(n, &work, || operation(&world)) else {
                    break;
                };
                let at = format!("{what}, before {step:?}");
                let late = fs::read_to_string(work.join("late/late.txt"));
                assert_eq!(late.unwrap(), "late\n", "{at}");
                let early = |name| world.dir(RUN).join(name).join("early.txt").is_file();
                assert!(
                    what != "a landing that keeps the clone" || early(WORK_DIR) || early(ASIDE_DIR),
                    "{at}"
                );
                scan(&world);
                assert!(work.join("late/late.txt").is_file(), "{at}, and a scan");
                let listed = listed(&world);
                let of_work = listed.iter().find(|(name, _)| name == WORK_DIR);
                let (_, reason) = of_work.unwrap_or_else(|| panic!("{at}: {listed:?}"));
                let both = names(&world) == [WORK_DIR, ASIDE_DIR];
                assert!(both || reason.contains("late/late.txt"), "{at}: {reason}");
                assert_eq!(listed.len(), names(&world).len(), "{at}: {listed:?}");
                if both {
                    let of_both = reason.contains(ASIDE_DIR) && listed[1].1 == *reason;
                    assert!(of_both, "{at}: {listed:?}");
                }
                seen.push(step);
            }
            let wanted = match what {
                "a landing that keeps the clone" => "give the name back",
                _ => "mark the clone as cleared",
            };
            assert!(seen.iter().any(|s| s == wanted), "{what}: {seen:?}");
        }
    }

    #[test]
    fn what_an_open_file_gets_after_the_rename_keeps_the_clone() {
        use std::io::Write;
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        put(&work, "build/log", "");
        let mut log = fs::File::options()
            .append(true)
            .open(work.join("agent.txt"))
            .unwrap();
        let aside = world.dir(RUN).join(ASIDE_DIR);
        let mut written = false;
        let hook = move |command: &str| {
            assert!(aside.is_dir(), "{command}: git runs in the renamed clone");
            if !written {
                log.write_all(b"more\n").unwrap();
                written = true;
            }
            false
        };
        let why = stops::failing(hook, || verdict(&world)).expect_err("an edit");
        assert!(
            why.contains("uncommitted change(s) in the clone: agent.txt"),
            "{why}"
        );
        let text = fs::read_to_string(work.join("agent.txt")).unwrap();
        assert_eq!(text, "agent\nmore\n");
    }

    /// A finished run with three worktrees in its clone: in an ignored folder, at a visible
    /// place, and one in that one.
    fn with_worktrees(world: &World) -> [PathBuf; 4] {
        let (work, _) = world.finished_run(RUN);
        let places = ["build/wt", "visible", "visible/deeper/inner"].map(|at| work.join(at));
        for place in &places {
            add_worktree(&work, place);
        }
        let [ignored, visible, inner] = places;
        [work, ignored, visible, inner]
    }

    #[test]
    fn a_clone_with_worktrees_goes_when_everything_in_them_is_in_the_project() {
        let world = World::new();
        let [work, ..] = with_worktrees(&world);
        let said = land(&world);
        assert!(!work.exists(), "{said}");
        assert_eq!(names(&world), [""; 0]);
    }

    #[test]
    fn work_in_any_worktree_keeps_the_clone_and_everything_is_where_it_was() {
        use std::os::unix::fs::MetadataExt;
        type Leave = fn(&Path);
        let leave: [(&str, Leave); 4] = [
            ("not in any branch of the project", |at| {
                commit(at, "w.txt", "w\n");
            }),
            ("1 uncommitted change(s) in the clone's worktree", |at| {
                put(at, "a.txt", "edited\n");
            }),
            ("1 uncommitted change(s) in the clone's worktree", |at| {
                put(at, "s.txt", "staged\n");
                git(at, &["add", "s.txt"]);
            }),
            ("1 untracked file(s) in the clone's worktree", |at| {
                put(at, "n.txt", "new\n");
            }),
        ];
        for (reason, leave) in leave {
            for which in 1..4 {
                let world = World::new();
                let trees = with_worktrees(&world);
                let at = &trees[which];
                leave(at);
                let status = git(at, &["status", "--porcelain"]);
                let inode = fs::metadata(&trees[0]).unwrap().ino();
                let why = verdict(&world).expect_err(reason);
                assert!(why.contains(reason), "{}: {why}", at.display());
                assert_eq!(names(&world), [WORK_DIR]);
                assert_eq!(fs::metadata(&trees[0]).unwrap().ino(), inode);
                assert_eq!(git(at, &["status", "--porcelain"]), status);
                assert_eq!(git(&trees[0], &["worktree", "list"]).lines().count(), 4);
            }
        }
    }

    #[test]
    fn a_record_that_cannot_be_written_leaves_the_clone_where_it_was() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let landing = super::super::store::Landing::plain(
            super::super::store::LandingKind::Merged,
            "t".to_owned(),
            "main".to_owned(),
        );
        world.edit(RUN, |r| r.landed.push(landing));
        let file = world.dir(RUN).join(RUN_FILE);
        let record = fs::read(&file).unwrap();
        let hook = {
            let (file, aside) = (file.clone(), world.dir(RUN).join(ASIDE_DIR));
            move |step: &str| {
                if step == "write run.json" {
                    assert!(aside.is_dir(), "the record is written after the proof");
                    // Nothing can be renamed over a directory with a file in it.
                    fs::remove_file(&file).unwrap();
                    put(&file, "x", "x\n");
                }
            }
        };
        let slim = || super::super::recycle::slim_run(&world.project, RUN, "removed");
        let said = stops::during(hook, slim).line();
        assert!(said.contains("could not write run.json"), "{said}");
        assert_eq!(names(&world), [WORK_DIR]);
        assert_eq!(git(&work, &["rev-parse", "HEAD"]), head);
        fs::remove_dir_all(&file).unwrap();
        fs::write(&file, record).unwrap();
        assert!(slim().line().contains("removed the run's clone"));
        assert_eq!(names(&world), [""; 0]);
    }

    #[test]
    fn a_clone_a_kill_left_aside_gets_its_name_back_first() {
        type Next = fn(&World) -> String;
        let next: [(&str, Next); 3] = [
            ("a landing", land),
            ("a scan", |world| format!("{:?}", scan(world))),
            ("a discard", |world| {
                super::super::land::discard(&world.project, RUN, &[]).unwrap()
            }),
        ];
        for (what, next) in next {
            for in_the_way in [false, true] {
                let world = World::new();
                let (work, _) = world.finished_run(RUN);
                put(&work, "untracked.txt", "x\n");
                fs::rename(&work, world.dir(RUN).join(ASIDE_DIR)).unwrap();
                if in_the_way {
                    fs::create_dir_all(work.join("empty/folders")).unwrap();
                }
                let said = next(&world);
                if what == "a discard" {
                    assert!(!world.dir(RUN).exists(), "{said}");
                    continue;
                }
                assert_eq!(names(&world), [WORK_DIR], "{what}: {said}");
                assert!(work.join("untracked.txt").is_file(), "{what}: {said}");
                assert!(!work.join("empty").exists(), "{what}: {said}");
            }
        }
    }

    #[test]
    fn a_clone_whose_name_was_taken_stays_aside_and_both_are_listed() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let aside = world.dir(RUN).join(ASIDE_DIR);
        fs::rename(&work, &aside).unwrap();
        put(&work, "new.txt", "new\n");
        for _ in 0..2 {
            let said = scan(&world);
            assert!(aside.join("agent.txt").is_file(), "{said:?}");
            assert!(work.join("new.txt").is_file(), "{said:?}");
            let listed = listed(&world);
            let clones: Vec<&str> = listed.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(clones, [WORK_DIR, ASIDE_DIR]);
            for (_, reason) in &listed {
                let named = [&work, &aside].map(|dir| dir.display().to_string());
                assert!(named.iter().all(|dir| reason.contains(dir)), "{reason}");
            }
        }
    }

    #[test]
    fn a_run_folder_a_kill_left_aside_is_a_listed_run_again() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        let aside = world.runs.join(format!("{RUN}{ASIDE_SUFFIX}"));
        fs::rename(world.dir(RUN), &aside).unwrap();
        let report = scan(&world);
        assert_eq!(report.warnings, [""; 0], "{report:?}");
        assert!(!aside.exists());
        assert_eq!(world.record(RUN).head, Some(head));
        assert!(work.is_dir());
        let locks = fs::read_dir(world.dir(RUN)).unwrap();
        let names: Vec<_> = locks.map(|e| entry_name(&e.unwrap().path())).collect();
        assert!(!names.contains(&LAND_LOCK_FILE.to_owned()), "{names:?}");

        fs::rename(world.dir(RUN), &aside).unwrap();
        let said = super::super::land::discard(&world.project, RUN, &[]).unwrap();
        assert!(said.contains("discarded"), "{said}");
        assert_eq!(fs::read_dir(&world.runs).unwrap().count(), 0);
        assert_eq!(world.tracked(RUN), None);
    }

    // ------------------------------------------------------------------------ the branch

    fn branch() -> String {
        format!("{BRANCH_PREFIX}{RUN}")
    }

    /// Judge the run's branch as after a landing in `main`.
    fn judge_branch(world: &World, head: &str) -> Result<Cleared, String> {
        let subject = Subject::TrackedBranch {
            run_id: RUN,
            head,
            landed_in: Some("main"),
        };
        judge(&world.project, subject, Authority::Proof)
    }

    #[test]
    fn a_branch_that_stays_has_its_name_reflog_and_configuration() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let key = format!("branch.{}.description", branch());
        git(&world.project, &["config", &key, "the owner's words"]);
        let log = || {
            git(
                &world.project,
                &["reflog", "show", "--format=%H", &branch()],
            )
        };
        let before = log();
        let why = judge_branch(&world, &head).err().expect("not landed");
        assert!(why.contains("not in main"), "{why}");
        assert_eq!(world.tracked(RUN), Some(head));
        assert!(log().ends_with(&before) && !before.is_empty(), "{}", log());
        assert_eq!(git(&world.project, &["config", &key]), "the owner's words");
    }

    #[test]
    fn a_commit_made_on_the_branch_meanwhile_keeps_it() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let cleared = judge_branch(&world, &head).unwrap();
        let aside = format!("refs/heads/{}{ASIDE_SUFFIX}", branch());
        let tree = format!("{head}^{{tree}}");
        let new = git(
            &world.project,
            &["commit-tree", "-m", "new", "-p", &head, &tree],
        );
        git(&world.project, &["update-ref", &aside, &new]);
        assert!(cleared.remove().is_err(), "it is not at the run's head");
        assert_eq!(world.tracked(RUN), Some(new));
    }

    #[test]
    fn a_branch_a_kill_left_aside_is_found_under_either_name() {
        type Next = fn(&World);
        let next: [(&str, Next, bool); 3] = [
            ("a scan", |world| drop(scan(world)), true),
            ("a landing", |world| drop(land(world)), false),
            (
                "a discard",
                |world| drop(super::super::land::discard(&world.project, RUN, &[]).unwrap()),
                false,
            ),
        ];
        for (what, next, stays) in next {
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            let aside = format!("{}{ASIDE_SUFFIX}", branch());
            git(&world.project, &["branch", "-m", &branch(), &aside]);
            assert_eq!(run_branch(&world.project, RUN), Ok(Some(head.clone())));
            next(&world);
            assert_eq!(world.tracked(RUN), stays.then_some(head), "{what}");
            let left = git(&world.project, &["branch", "--list", &aside]);
            assert_eq!(left, "", "{what}");
        }
    }

    #[test]
    fn a_record_whose_branch_is_aside_does_not_age_out() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        fs::remove_dir_all(&work).unwrap();
        world.edit(RUN, |r| {
            r.ended_at = Some("2020-01-01T00:00:00Z".to_owned());
        });
        let aside = format!("{}{ASIDE_SUFFIX}", branch());
        git(&world.project, &["branch", "-m", &branch(), &aside]);
        // Its name cannot be given back: both are there.
        git(&world.project, &["branch", &branch(), "main"]);
        let report = scan(&world);
        assert!(world.dir(RUN).is_dir(), "{report:?}");
        assert!(
            report.warnings.iter().any(|w| w.contains(&aside)),
            "{report:?}"
        );
        assert_eq!(git(&world.project, &["rev-parse", &aside]), head);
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
        const WORDS: [&str; 7] = [
            "fs::remove_",
            "fs::rename(",
            "\"branch\", \"-D\"",
            "\"branch\", \"-d\"",
            "\"branch\", \"-m\"",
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
