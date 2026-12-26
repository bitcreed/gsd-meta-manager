//! What a run's clone holds that none of git's listings show, as the reason to keep it.
//!
//! [`super::removal`] asks these questions of a clone that it has set aside. Nothing here
//! changes the clone, and no link in it is followed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::launcher::push::planted::plain::{self, Kind};

use super::merge::clean_text;
use super::removal::{fields, read_tree, refuse_files, tree_of, Tree};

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
        let (mode, _) = facts.split_once(' ')?;
        Some(Entry {
            mode: mode.to_owned(),
            name: name.to_owned(),
        })
    };
    let listed = read_tree(tree, &["ls-files", "--stage", "-z"])?;
    let entries = fields(&listed).map(entry).collect::<Option<_>>();
    entries.ok_or_else(|| format!("the index of {} could not be read", tree.place))
}

/// Whether `name`, read from git, is not what the file is called: git's answers are read as
/// text, and a byte that is none was replaced.
fn is_garbled(name: &str) -> bool {
    name.contains(char::REPLACEMENT_CHARACTER)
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
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                continue
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oneoff::land::{merge, LandOptions};
    use crate::oneoff::testing::{commit, commit_gitlink, git, put, World, RUN};
    use crate::oneoff::BRANCH_PREFIX;

    fn land(world: &World) -> String {
        merge(&world.project, RUN, &LandOptions::new(Vec::new())).unwrap()
    }

    /// `leave` puts something into the clone of a finished run, and the landing keeps the
    /// clone and gives `reason`.
    fn stays(leave: impl FnOnce(&Path), reason: &str) {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        leave(&work);
        let said = land(&world);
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
}
