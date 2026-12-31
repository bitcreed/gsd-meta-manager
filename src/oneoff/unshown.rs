//! What a run's clone holds that none of git's listings show, as the reason to keep it.
//!
//! [`super::removal`] asks these questions of a clone that it has set aside. Nothing here
//! changes the clone, and no link in it is followed.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::launcher::push;
use crate::launcher::push::planted::plain::{self, Kind};
use crate::launcher::push::planted::{Finding, FindingKind};

use super::merge::clean_text;
use super::removal::{
    ask_project, fields, is_garbled, read_tree, refuse_files, some_of, tree_of,
    with_private_folder, Tree,
};

/// Refuse files in the git directory of `clone`, and in those of its linked worktrees, that
/// are not git's own plain data ([`plain`]) or may be the only copy of something. Folders
/// that git does not know are looked into as well; an empty one holds nothing.
pub(super) fn refuse_files_in_git_dirs(clone: &Path) -> Result<(), String> {
    let root = clone.join(".git");
    let mut found = Vec::new();
    let mut git_dirs = vec![(PathBuf::new(), Kind::Repository)];
    while let Some((git_dir, kind)) = git_dirs.pop() {
        let mut folders = vec![PathBuf::new()];
        while let Some(folder) = folders.pop() {
            let at = root.join(&git_dir).join(&folder);
            let unreadable = |e: io::Error| format!("could not read {}: {e}", at.display());
            for entry in fs::read_dir(&at).map_err(unreadable)? {
                let entry = entry.map_err(unreadable)?;
                let inside = folder.join(entry.file_name());
                if !entry.file_type().map_err(unreadable)?.is_dir() {
                    if counts(&root.join(&git_dir), kind, &inside)? {
                        found.push(git_dir.join(inside).to_string_lossy().into_owned());
                    }
                } else if kind == Kind::Repository && folder == Path::new("worktrees") {
                    git_dirs.push((inside, Kind::Worktree));
                } else {
                    folders.push(inside);
                }
            }
        }
    }
    found.sort();
    let found: Vec<&str> = found.iter().map(String::as_str).collect();
    refuse_files(&found, "file(s)", ".git of the clone")
}

/// Whether the entry `inside` of the git directory `git_dir`, which is no folder, keeps the
/// clone.
fn counts(git_dir: &Path, kind: Kind, inside: &Path) -> Result<bool, String> {
    if is_compared_with_the_launch(kind, inside) {
        return Ok(false);
    }
    if !plain::is_plain(git_dir, kind, inside) {
        return Ok(true);
    }
    let name = inside.file_name().unwrap_or_default().to_string_lossy();
    let is_patch = ["ADD_EDIT.patch", "addp-hunk-edit.diff"].contains(&&*name);
    let has_text = || {
        let path = git_dir.join(inside);
        fs::symlink_metadata(&path)
            .map(|meta| meta.len() > 0)
            .map_err(|e| format!("could not look at {}: {e}", path.display()))
    };
    Ok(name.ends_with(".lock")
        || name.starts_with("next-index-")
        || inside.starts_with("lost-found")
        || (is_patch && has_text()?))
}

/// Whether the planted-file check, which follows, has the state of this place at the launch
/// of the run and compares it. What it means depends on the project, so the list of plain
/// data leaves it out.
fn is_compared_with_the_launch(kind: Kind, inside: &Path) -> bool {
    let is_hook = inside.starts_with("hooks") && inside != Path::new("hooks");
    let name = inside.to_str().unwrap_or_default();
    match kind {
        Kind::Repository => {
            is_hook
                || [
                    "config",
                    "config.worktree",
                    "commondir",
                    "info/attributes",
                    "objects/info/alternates",
                ]
                .contains(&name)
        }
        Kind::Worktree => {
            (is_hook && inside.components().count() == 2)
                || ["config", "config.worktree", "commondir", "gitdir"].contains(&name)
        }
    }
}

/// An entry of the index of a working tree.
struct Entry {
    mode: String,
    id: String,
    name: String,
}

impl Entry {
    /// The mode git gives a submodule.
    const SUBMODULE: &str = "160000";
}

fn index_of(tree: &Tree) -> Result<Vec<Entry>, String> {
    // `<mode> <id> <stage><TAB><name>`
    let entry = |line: &str| {
        let (facts, name) = line.split_once('\t')?;
        let (mode, facts) = facts.split_once(' ')?;
        let (id, _) = facts.split_once(' ')?;
        Some(Entry {
            mode: mode.to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
        })
    };
    let listed = read_tree(tree, &["ls-files", "--stage", "-z"])?;
    let entries = fields(&listed).map(entry).collect::<Option<_>>();
    entries.ok_or_else(|| format!("the index of {} could not be read", tree.place))
}

/// Refuse files in a directory of `tree` that git takes for a submodule: it never looks into
/// one without a repository, and one with a repository keeps the clone before this. The
/// files of the clone's own worktrees are looked at with those.
pub(super) fn refuse_files_of_submodules(tree: &Tree) -> Result<(), String> {
    for entry in index_of(tree)? {
        if entry.mode != Entry::SUBMODULE {
            continue;
        }
        let shown = clean_text(&entry.name, 100);
        if is_garbled(&entry.name) {
            let place = &tree.place;
            return Err(format!(
                "the name of the submodule {shown} of {place} cannot be read"
            ));
        }
        let dir = tree.path.join(&entry.name);
        let unreadable = |e: io::Error| format!("could not read {}: {e}", dir.display());
        let files = match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => tree_of(&dir).map_err(unreadable)?.0,
            Ok(_) => vec![entry.name.clone()],
            Err(e) if is_absent(&e) => continue,
            Err(e) => return Err(unreadable(e)),
        };
        let files: Vec<&str> = files
            .iter()
            .map(String::as_str)
            .filter(|file| !tree.has_worktree_at(&dir.join(file)))
            .collect();
        let place = format!("the submodule {shown} of {}", tree.place);
        refuse_files(&files, "file(s)", &place)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------ LFS objects

/// Whether `finding` is about a hook of the clone that the project has under the same name with
/// the same bytes, as git-lfs writes its own into every repository it works in. Nothing is lost
/// with such a file, and no git of the proof starts a hook.
pub(super) fn is_a_hook_of_the_project(project: &Path, clone: &Path, finding: &Finding) -> bool {
    let inside = finding.path.strip_prefix(".git/hooks/");
    let Some(name) = inside.filter(|name| !name.contains('/')) else {
        return false;
    };
    if !matches!(finding.kind, FindingKind::Created | FindingKind::Changed) {
        return false;
    }
    let Ok(project) = common_dir(project) else {
        return false;
    };
    let is_file = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file());
    let (ours, theirs) = (clone.join(&finding.path), project.join("hooks").join(name));
    is_file(&ours) && is_file(&theirs) && same_bytes(&ours, &theirs) == Ok(true)
}

/// Where the project keeps its LFS objects.
fn lfs_store(project: &Path) -> Result<PathBuf, String> {
    Ok(common_dir(project)?.join("lfs/objects"))
}

/// The git directory that the worktrees of the project share.
fn common_dir(project: &Path) -> Result<PathBuf, String> {
    let args = ["rev-parse", "--git-common-dir"];
    let common = ask_project(project, &args, push::GIT_QUICK)?;
    Ok(project.join(common))
}

/// Whether `file` is in `store` at the place `inside`, with the same bytes.
fn store_has(store: &Path, inside: &str, file: &Path) -> Result<bool, String> {
    let stored = store.join(inside);
    match fs::metadata(&stored) {
        Ok(meta) if meta.is_file() => same_bytes(&stored, file),
        Ok(_) => Ok(false),
        Err(e) if is_absent(&e) => Ok(false),
        Err(e) => Err(format!("could not look at {}: {e}", stored.display())),
    }
}

/// Refuse LFS objects of `clone` that the project does not have. [`refuse_files_in_git_dirs`]
/// has seen that nothing else is in their folder.
pub(super) fn refuse_lfs_objects(project: &Path, clone: &Path) -> Result<(), String> {
    let dir = clone.join(".git/lfs/objects");
    let objects = match tree_of(&dir) {
        Ok((objects, _)) => objects,
        Err(e) if is_absent(&e) => return Ok(()),
        Err(e) => return Err(format!("could not read {}: {e}", dir.display())),
    };
    if objects.is_empty() {
        return Ok(());
    }
    let store = lfs_store(project)?;
    let mut missing = Vec::new();
    for object in &objects {
        if !store_has(&store, object, &dir.join(object))? {
            missing.push(object.rsplit('/').next().unwrap_or(object));
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} LFS object(s) are not in the project: {}",
        missing.len(),
        some_of(&missing)
    ))
}

/// The place below `lfs/objects` of the object that the LFS pointer `text` names.
pub(super) fn object_of(text: &str) -> Option<String> {
    const VERSIONS: [&str; 2] = [
        "version https://git-lfs.github.com/spec/v1",
        "version https://hawser.github.com/spec/v1",
    ];
    let mut lines = text.lines();
    lines.next().filter(|line| VERSIONS.contains(line))?;
    let id = lines.find_map(|line| line.strip_prefix("oid sha256:"))?;
    let is_hex = id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    is_hex.then(|| format!("{}/{}/{id}", &id[..2], &id[2..4]))
}

// ---------------------------------------------------------- contents of tracked files

/// The largest file that is read as an LFS pointer.
pub(super) const MAX_POINTER: u64 = 1024;

/// How many files one git call is asked about.
const FILES_PER_CALL: usize = 200;

/// Refuse tracked files of `tree` whose bytes the project cannot give back. git calls a file
/// clean while its time and size are those in the index, or while it stores the same blob
/// for it; neither says that the committed blob has the file's bytes. So the commit is
/// written out once more, into a folder in `holder`, and compared. A file that differs
/// passes when it is the blob itself, or the content of an LFS object the project has.
///
/// This comes last, when git has said that no tracked file was changed, or only that one holds
/// the content of its LFS pointer ([`is_lfs_content`]).
pub(super) fn refuse_contents(project: &Path, tree: &Tree, holder: &Path) -> Result<(), String> {
    let place = &tree.place;
    let mut tracked = index_of(tree)?;
    tracked.retain(|entry| entry.mode != Entry::SUBMODULE);
    let (written, differ) = with_private_folder(holder, |export| {
        let Some(prefix) = export.to_str().map(|path| format!("--prefix={path}/")) else {
            return Err(format!("the path of {place} is not text"));
        };
        read_tree(tree, &["checkout-index", "--all", &prefix])?;
        let mut written = 0_usize;
        let mut differ = Vec::new();
        let mut folders = vec![PathBuf::new()];
        while let Some(folder) = folders.pop() {
            let at = export.join(&folder);
            let unreadable = |e: io::Error| format!("could not read {}: {e}", at.display());
            for entry in fs::read_dir(&at).map_err(unreadable)? {
                let entry = entry.map_err(unreadable)?;
                let inside = folder.join(entry.file_name());
                if entry.file_type().map_err(unreadable)?.is_dir() {
                    folders.push(inside);
                    continue;
                }
                written += 1;
                let (git_writes, file) = (entry.path(), tree.path.join(&inside));
                if !same_entry(&git_writes, &file)? {
                    let object = lfs_object_at(&git_writes)?;
                    differ.push((inside, object));
                }
            }
        }
        Ok((written, differ))
    })?;
    if written != tracked.len() {
        return Err(format!(
            "git wrote {written} of the {} tracked files of {place}",
            tracked.len()
        ));
    }
    if differ.is_empty() {
        return Ok(());
    }

    let index: HashMap<&str, &str> = tracked
        .iter()
        .map(|entry| (entry.name.as_str(), entry.id.as_str()))
        .collect();
    let mut store: Option<PathBuf> = None;
    let mut lost = Vec::new();
    // A name that is no text is in the index under another one, so it is not looked up.
    let mut asked: Vec<(&str, &str, Option<String>)> = Vec::new();
    for (inside, object) in &differ {
        let is_file = fs::symlink_metadata(tree.path.join(inside)).is_ok_and(|m| m.is_file());
        let name = inside.to_str().filter(|name| is_file && !is_garbled(name));
        match name.and_then(|name| Some((name, index.get(name)?))) {
            Some((name, id)) => asked.push((name, id, object.clone())),
            None => lost.push(inside.to_string_lossy()),
        }
    }
    for chunk in asked.chunks(FILES_PER_CALL) {
        let mut args = vec!["hash-object", "--no-filters", "--"];
        args.extend(chunk.iter().map(|(name, ..)| *name));
        let answer = read_tree(tree, &args)?;
        let ids: Vec<&str> = answer.lines().collect();
        if ids.len() != chunk.len() {
            return Err(format!("git hash-object gave no clear answer in {place}"));
        }
        for ((name, id, object), found) in chunk.iter().zip(ids) {
            if *id == found {
                continue;
            }
            if let Some(object) = object {
                let at = match store.take() {
                    Some(at) => at,
                    None => lfs_store(project)?,
                };
                let is_there = store_has(&at, object, &tree.path.join(name))?;
                store = Some(at);
                if is_there {
                    continue;
                }
            }
            lost.push((*name).into());
        }
    }
    if lost.is_empty() {
        return Ok(());
    }
    lost.sort();
    let names: Vec<&str> = lost.iter().map(|name| &**name).collect();
    Err(format!(
        "{} tracked file(s) in {place} differ from what is committed: {}",
        names.len(),
        some_of(&names)
    ))
}

/// Whether the entry `line` of `git status --porcelain=v2` is a file of `tree` that holds the
/// content of the LFS object its pointer in the index names, with nothing else changed. A clone
/// made where git-lfs is set up has such files, and no filter runs for the git that looks at
/// them here: it reads one again when its time or size is not what the index has, and calls it
/// changed. Whether the project has the object is asked by [`refuse_contents`].
pub(super) fn is_lfs_content(tree: &Tree, line: &str) -> Result<bool, String> {
    let fields: Vec<&str> = line.splitn(9, ' ').collect();
    let ["1", ".M", "N...", _, mode, found, _, id, name] = fields[..] else {
        return Ok(false);
    };
    let path = tree.path.join(name);
    let is_file = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    if mode != found || !mode.starts_with("100") || is_garbled(name) || !is_file {
        return Ok(false);
    }
    let size = read_tree(tree, &["cat-file", "-s", id])?;
    if !size
        .trim()
        .parse()
        .is_ok_and(|size: u64| size <= MAX_POINTER)
    {
        return Ok(false);
    }
    let Some(object) = object_of(&read_tree(tree, &["cat-file", "blob", id])?) else {
        return Ok(false);
    };
    let unreadable = |e: io::Error| format!("could not read {}: {e}", path.display());
    Ok(object.ends_with(&sha256_of(&path).map_err(unreadable)?))
}

/// The sha256 of the bytes of `path`, in hex.
fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let (mut hash, mut block) = (Sha256::new(), vec![0; 64 * 1024]);
    loop {
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(read) => hash.update(&block[..read]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The LFS object that the file `path`, as git writes it, is a pointer to.
fn lfs_object_at(path: &Path) -> Result<Option<String>, String> {
    let unreadable = |e: io::Error| format!("could not read {}: {e}", path.display());
    let meta = fs::symlink_metadata(path).map_err(unreadable)?;
    if !meta.is_file() || meta.len() > MAX_POINTER {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(unreadable)?;
    Ok(std::str::from_utf8(&bytes).ok().and_then(object_of))
}

/// Whether `file` is what git wrote at `written`: a file with the same bytes, or a link with
/// the same target.
fn same_entry(written: &Path, file: &Path) -> Result<bool, String> {
    let look = |path: &Path| match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(e) if is_absent(&e) => Ok(None),
        Err(e) => Err(format!("could not look at {}: {e}", path.display())),
    };
    let (Some(one), Some(other)) = (look(written)?, look(file)?) else {
        return Ok(false);
    };
    if one.is_symlink() && other.is_symlink() {
        let target = |path: &Path| {
            fs::read_link(path).map_err(|e| format!("could not read {}: {e}", path.display()))
        };
        return Ok(target(written)? == target(file)?);
    }
    Ok(one.is_file() && other.is_file() && same_bytes(written, file)?)
}

/// Whether two regular files have the same bytes.
fn same_bytes(one: &Path, other: &Path) -> Result<bool, String> {
    const BLOCK: usize = 64 * 1024;
    let compare = || -> io::Result<bool> {
        let (mut one, mut other) = (File::open(one)?, File::open(other)?);
        if one.metadata()?.len() != other.metadata()?.len() {
            return Ok(false);
        }
        let (mut block, mut second) = (Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK));
        loop {
            block.clear();
            second.clear();
            (&mut one).take(BLOCK as u64).read_to_end(&mut block)?;
            (&mut other).take(BLOCK as u64).read_to_end(&mut second)?;
            if block != second {
                return Ok(false);
            }
            if block.is_empty() {
                return Ok(true);
            }
        }
    };
    compare().map_err(|e| {
        format!(
            "could not compare {} with {}: {e}",
            one.display(),
            other.display()
        )
    })
}

/// Whether the error says that nothing is there.
pub(super) fn is_absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oneoff::land::{merge, LandOptions};
    use crate::oneoff::removal::stops;
    use crate::oneoff::testing::{commit, commit_gitlink, git, put, World, RUN};
    use crate::oneoff::BRANCH_PREFIX;

    fn land(world: &World) -> String {
        merge(&world.project, RUN, &LandOptions::new(Vec::new())).unwrap()
    }

    /// `leave` puts something into the clone of a finished run once the landing has read the
    /// clone and is about to set it aside. The landing keeps the clone and gives `reason`.
    fn stays(leave: fn(&Path), reason: &str) {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let at = work.clone();
        let hook = move |step: &str| {
            if step == "set the clone aside" {
                leave(&at);
            }
        };
        let said = stops::during(hook, || land(&world));
        assert!(work.is_dir(), "gone: {said}");
        assert!(said.contains(reason), "{said}");
    }

    #[test]
    fn a_file_in_the_git_directory_keeps_the_clone() {
        stays(
            |w| put(w, ".git/sdd/progress.md", "x\n"),
            "1 file(s) in .git of the clone: sdd/progress.md",
        );
    }

    #[test]
    fn a_file_in_the_git_directory_of_a_worktree_keeps_the_clone() {
        stays(
            |w| {
                git(w, &["worktree", "add", "-q", "--detach", "build/wt"]);
                put(w, ".git/worktrees/wt/notes.md", "x\n");
            },
            "1 file(s) in .git of the clone: worktrees/wt/notes.md",
        );
        stays(
            |w| {
                git(w, &["worktree", "add", "-q", "--detach", "build/wt"]);
                put(w, ".git/worktrees/wt/notes.md", "x\n");
                fs::remove_dir_all(w.join("build/wt")).unwrap();
            },
            "1 file(s) in .git of the clone: worktrees/wt/notes.md",
        );
    }

    #[test]
    fn what_ordinary_git_work_leaves_does_not_keep_the_clone() {
        let world = World::new();
        let w = world.dead_run(RUN);
        let own = &format!("{BRANCH_PREFIX}{RUN}");
        let run = |args: &[&str]| git(&w, args);
        commit(&w, "agent.txt", "agent\n");
        put(&w, "agent.txt", "amended\n");
        run(&["commit", "-q", "-a", "--amend", "-m", "amended"]);
        run(&["switch", "-q", "-c", "side"]);
        commit(&w, "side.txt", "side\n");
        run(&["switch", "-q", own]);
        commit(&w, "own.txt", "own\n");
        run(&["merge", "-q", "--no-ff", "-m", "merged", "side"]);
        run(&["switch", "-q", "-c", "topic", "side"]);
        commit(&w, "topic.txt", "topic\n");
        run(&["rebase", "-q", own]);
        commit(&w, "pick.txt", "pick\n");
        run(&["switch", "-q", own]);
        run(&["cherry-pick", "topic"]);
        run(&["merge", "-q", "--no-ff", "-m", "topic", "topic"]);
        run(&["bisect", "start", "-q", "HEAD", "HEAD~2"]);
        run(&["bisect", "reset"]);
        run(&["worktree", "add", "-q", "--detach", "build/wt"]);
        run(&["worktree", "add", "-q", "--detach", "build/other"]);
        run(&["worktree", "remove", "build/other"]);
        put(&w, "agent.txt", "stashed\n");
        run(&["stash", "push", "-q"]);
        run(&["stash", "pop", "-q"]);
        run(&["commit", "-q", "-a", "-m", "after the stash"]);
        run(&["notes", "add", "-m", "a note"]);
        run(&["pack-refs", "--all"]);
        run(&["repack", "-q", "-a", "-d"]);
        run(&["commit-graph", "write", "--reachable"]);
        run(&["update-server-info"]);
        fs::create_dir_all(w.join(".git/unknown/empty")).unwrap();
        assert_eq!(refuse_files_in_git_dirs(&w), Ok(()));
        fs::remove_dir_all(w.join(".git/unknown")).unwrap();
        // What was amended, stashed and noted is in no branch until git forgets it.
        run(&["update-ref", "-d", "refs/notes/commits"]);
        run(&["reflog", "expire", "--expire=now", "--all"]);
        run(&["gc", "-q", "--prune=now"]);
        world.finish(RUN);
        let said = land(&world);
        assert!(!w.exists(), "{said}");
    }
    #[test]
    fn files_in_the_directory_of_a_submodule_keep_the_clone() {
        for name in ["fix.c", ".planning/PLAN.md"] {
            let world = World::new();
            commit_gitlink(&world.project, "vendor/lib");
            let (work, _) = world.finished_run(RUN);
            put(&work, &format!("vendor/lib/{name}"), "x\n");
            assert_eq!(git(&work, &["status", "--porcelain"]), "");
            let said = land(&world);
            assert!(work.is_dir(), "gone: {said}");
            let reason = format!("1 file(s) in the submodule vendor/lib of the clone: {name}");
            assert!(said.contains(&reason), "{said}");
        }
    }

    #[test]
    fn files_of_a_nested_repository_whose_git_directory_is_gone_keep_the_clone() {
        let world = World::new();
        let work = world.dead_run(RUN);
        git(&work, &["init", "-q", "nested"]);
        commit(&work.join("nested"), "n.txt", "n\n");
        git(&work, &["add", "nested"]);
        git(&work, &["commit", "-qm", "nested"]);
        fs::remove_dir_all(work.join("nested/.git")).unwrap();
        world.finish(RUN);
        let said = land(&world);
        assert!(work.is_dir(), "gone: {said}");
        let reason = "1 file(s) in the submodule nested of the clone: n.txt";
        assert!(said.contains(reason), "{said}");
    }

    #[test]
    fn the_empty_directory_of_a_submodule_does_not_keep_the_clone() {
        let world = World::new();
        commit_gitlink(&world.project, "vendor/lib");
        let (work, _) = world.finished_run(RUN);
        fs::create_dir_all(work.join("vendor/lib/empty")).unwrap();
        let said = land(&world);
        assert!(!work.exists(), "{said}");
    }
    // -------------------------------------------------------------------- LFS objects

    #[test]
    fn an_lfs_object_the_landing_brought_lets_the_clone_go() {
        for elsewhere in [false, true] {
            let world = World::with_lfs();
            let (work, _) = world.run_with_an_image();
            if elsewhere {
                git(&world.project, &["switch", "-q", "elsewhere"]);
            }
            let said = land(&world);
            assert!(!work.exists(), "{said}");
        }
    }

    #[test]
    fn an_lfs_object_the_project_has_lets_the_clone_go_unless_its_bytes_differ() {
        let world = World::with_lfs();
        let (work, object) = world.run_with_an_image();
        let stored = format!(".git/lfs/objects/{object}");
        put(&world.project, &stored, "an imagE\n");
        let said = land(&world);
        assert!(work.is_dir(), "gone: {said}");
        assert!(said.contains("1 LFS object(s) are not"), "{said}");
        put(&world.project, &stored, "an image\n");
        crate::oneoff::recycle::recycle_project(&world.project);
        assert!(!work.exists());
    }

    #[test]
    fn an_lfs_object_whose_file_was_removed_again_lets_the_clone_go() {
        let world = World::with_lfs();
        let (work, _) = world.run_with_an_image();
        git(&work, &["rm", "-q", "img.bin"]);
        git(&work, &["commit", "-qm", "without it"]);
        world.finish(RUN);
        let said = land(&world);
        assert!(!work.exists(), "{said}");
    }

    #[test]
    fn a_file_of_an_lfs_object_that_neither_has_keeps_the_clone() {
        let world = World::with_lfs();
        let (work, _) = world.run_with_an_image();
        fs::remove_dir_all(work.join(".git/lfs")).unwrap();
        let said = land(&world);
        assert!(work.is_dir(), "gone: {said}");
        let reason = "1 tracked file(s) in the clone differ from what is committed: img.bin";
        assert!(said.contains(reason), "{said}");
    }

    /// A clone made where git-lfs is set up has the contents of its LFS files, and the git
    /// that looks at it runs without the filter. It reads such a file again when its time or
    /// size is not what the index has.
    #[test]
    fn an_lfs_file_with_the_content_of_its_pointer_is_not_an_uncommitted_change() {
        let cases = [
            ("old\n", 0o644, false),
            ("olD\n", 0o644, true),
            // A mode that changed is a change, whatever the content is.
            ("old\n", 0o755, true),
        ];
        for (content, mode, kept) in cases {
            let world = World::with_lfs();
            // No filter runs in this project: what is committed is the pointer itself.
            let id = Sha256::digest(b"old\n")
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let object = format!(".git/lfs/objects/{}/{}/{id}", &id[..2], &id[2..4]);
            put(&world.project, &object, "old\n");
            let version = "version https://git-lfs.github.com/spec/v1";
            let pointer = format!("{version}\noid sha256:{id}\nsize 4\n");
            commit(&world.project, "old.bin", &pointer);
            let (work, _) = world.finished_run(RUN);
            git(&work, &["worktree", "add", "-q", "--detach", "build/wt"]);
            put(&work, "old.bin", content);
            put(&work, "build/wt/old.bin", content);
            let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
            fs::set_permissions(work.join("old.bin"), mode).unwrap();
            for tree in [work.clone(), work.join("build/wt")] {
                let status = git(&tree, &["status", "--porcelain", "--untracked-files=no"]);
                assert_eq!(status, "M old.bin", "git sees a change");
            }
            let said = land(&world);
            assert_eq!(work.is_dir(), kept, "{said}");
            let reason = "1 uncommitted change(s) in the clone: old.bin";
            assert_eq!(said.contains(reason), kept, "{said}");
        }
    }

    /// git-lfs writes its hooks into each repository it works in, the project and the clone
    /// of a run that commits one of its files alike.
    #[test]
    fn a_hook_of_the_clone_that_the_project_has_does_not_keep_the_clone() {
        const HOOK: &str = ".git/hooks/post-commit";
        type Leave = fn(&World, &Path);
        let same: Leave = |_, work| put(work, HOOK, "#!/bin/sh\nexit 0\n");
        let other_bytes: Leave = |_, work| put(work, HOOK, "#!/bin/sh\nexit 1\n");
        let other_name: Leave = |_, work| put(work, ".git/hooks/post-merge", "#!/bin/sh\nexit 0\n");
        let link: Leave = |world, work| {
            fs::create_dir_all(work.join(".git/hooks")).unwrap();
            std::os::unix::fs::symlink(world.project.join(HOOK), work.join(HOOK)).unwrap();
        };
        for (leave, kept) in [
            (same, false),
            (other_bytes, true),
            (other_name, true),
            (link, true),
        ] {
            let world = World::new();
            put(&world.project, HOOK, "#!/bin/sh\nexit 0\n");
            let (work, _) = world.finished_run(RUN);
            leave(&world, &work);
            let said = land(&world);
            assert_eq!(work.is_dir(), kept, "{said}");
            let reason = "git-relevant planted finding(s) in the clone";
            assert_eq!(said.contains(reason), kept, "{said}");
        }
    }

    // -------------------------------------------------------- contents of tracked files

    #[test]
    fn a_tracked_file_whose_bytes_the_project_cannot_give_back_keeps_the_clone() {
        let world = World::new();
        commit(&world.project, ".gitattributes", "*.txt text\n");
        let work = world.dead_run(RUN);
        commit(&work, "crlf.txt", "x\r\n");
        git(&work, &["worktree", "add", "-q", "--detach", "build/wt"]);
        world.finish(RUN);
        assert_eq!(git(&work, &["status", "--porcelain"]), "");
        let said = land(&world);
        assert!(work.is_dir(), "gone: {said}");
        let reason = "1 tracked file(s) in the clone differ from what is committed: crlf.txt";
        assert!(said.contains(reason), "{said}");
        let left = fs::read_dir(world.dir(RUN)).unwrap().flatten();
        let left = left.filter(|e| e.file_name().to_string_lossy().starts_with(".tmp"));
        assert_eq!(left.count(), 0, "the comparison leaves nothing");
    }

    #[test]
    fn a_file_in_a_worktree_with_other_bytes_than_git_writes_keeps_the_clone() {
        let world = World::new();
        commit(&world.project, ".gitattributes", "*.txt text\n");
        let (work, _) = world.finished_run(RUN);
        git(&work, &["worktree", "add", "-q", "--detach", "build/wt"]);
        let text = fs::read_to_string(work.join("a.txt")).unwrap();
        put(&work, "build/wt/a.txt", &text.replace('\n', "\r\n"));
        git(&work.join("build/wt"), &["add", "a.txt"]);
        let said = land(&world);
        assert!(work.is_dir(), "gone: {said}");
        let reason = "1 tracked file(s) in the clone's worktree wt differ from what is";
        assert!(said.contains(reason), "{said}");
    }

    #[test]
    fn files_the_project_can_give_back_do_not_keep_the_clone() {
        use std::os::unix::ffi::OsStrExt;
        let world = World::new();
        let rules = "*.dos text eol=crlf\n*.id ident\n";
        commit(&world.project, ".gitattributes", rules);
        let work = world.dead_run(RUN);
        // As git writes it, and as the blob is.
        commit(&work, "written.dos", "x\r\n");
        commit(&work, "blob.dos", "x\n");
        commit(&work, "blob.id", "$Id$\n");
        put(&work, " blank ", "x\n");
        put(&work, "empty", "");
        std::os::unix::fs::symlink("no/such/place", work.join("link")).unwrap();
        // Not every file system takes such a name.
        let odd = work.join(std::ffi::OsStr::from_bytes(b"\xff\xfe.txt"));
        let _ = fs::write(odd, "x\n");
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-qm", "names"]);
        world.finish(RUN);
        let said = land(&world);
        assert!(!work.exists(), "{said}");
    }

    #[test]
    fn a_comparison_that_fails_keeps_the_clone() {
        for failing in ["checkout-index", "ls-files"] {
            let world = World::new();
            let (work, _) = world.finished_run(RUN);
            let fails = move |command: &str| command == failing;
            let said = stops::failing(fails, || land(&world));
            assert!(work.is_dir(), "gone: {said}");
            assert!(said.contains(&format!("git {failing} failed")), "{said}");
        }
        let world = World::new();
        commit(&world.project, ".gitattributes", "*.txt text\n");
        let work = world.dead_run(RUN);
        commit(&work, "crlf.txt", "x\r\n");
        world.finish(RUN);
        let said = stops::failing(|c| c == "hash-object", || land(&world));
        assert!(work.is_dir(), "gone: {said}");
        assert!(said.contains("git hash-object failed"), "{said}");
    }

    #[test]
    fn a_folder_left_by_a_comparison_that_was_killed_goes_with_the_next() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        put(&work, "keeps.txt", "x\n");
        let left = world.dir(RUN).join(".tmp-proof-abc");
        put(&left, "deep/a.txt", "a\n");
        let used = with_private_folder(&world.dir(RUN), |folder| {
            assert!(!left.exists() && folder.is_dir());
            Ok(folder.to_path_buf())
        });
        assert!(!used.unwrap().exists());
        assert!(work.join("keeps.txt").is_file());
    }

    #[test]
    fn files_are_compared_whole() {
        let dir = tempfile::TempDir::new().unwrap();
        let (one, other) = (dir.path().join("one"), dir.path().join("other"));
        let mut bytes = vec![7_u8; 200_000];
        fs::write(&one, &bytes).unwrap();
        fs::write(&other, &bytes).unwrap();
        assert_eq!(same_bytes(&one, &other), Ok(true));
        bytes[199_999] = 8;
        fs::write(&other, &bytes).unwrap();
        assert_eq!(same_bytes(&one, &other), Ok(false));
        fs::write(&other, &bytes[..65_536]).unwrap();
        assert_eq!(same_bytes(&one, &other), Ok(false));
        assert!(same_bytes(&one, &dir.path().join("none")).is_err());
    }

    #[test]
    fn an_lfs_pointer_is_read_strictly() {
        let id = "ab".repeat(32);
        let head = "version https://git-lfs.github.com/spec/v1";
        let place = Some(format!("ab/ab/{id}"));
        assert_eq!(
            object_of(&format!("{head}\noid sha256:{id}\nsize 3\n")),
            place
        );
        assert_eq!(object_of(&format!("{head}\r\noid sha256:{id}\r\n")), place);
        for text in [
            format!("oid sha256:{id}\n"),
            format!("{head}\noid sha256:{}\n", &id[1..]),
            format!("{head}\noid sha256:../../{}\n", &id[6..]),
            format!("version x\noid sha256:{id}\n"),
            String::new(),
        ] {
            assert_eq!(object_of(&text), None, "{text}");
        }
    }
}
