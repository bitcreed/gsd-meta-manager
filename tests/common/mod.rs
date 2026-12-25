// ============================================================================
// The shared `git` helper for the integration tests that build throwaway
// repositories (`agents_*`, `registry_worktree_guard`), the real binary on a pty
// (`terminal_loss`, `quit`), and the lookup of a phase folder for the tests that
// read committed evidence (`launcher_acceptance`, `prompt_acceptance`).
//
// `#![allow(dead_code)]` because cargo compiles this module into every
// integration target that declares it, and a helper one target does not happen
// to call is not dead code, it is a helper the other target uses.
// ============================================================================
#![allow(dead_code)]

#[cfg(target_os = "linux")]
pub mod pty;

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// The folder of phase `name` in the repository at `repo`: `.planning/phases/<name>`,
/// or `.planning/milestones/*-phases/<name>` once its milestone is archived. The same
/// rule as `phase_dir` in `scripts/launcher-acceptance.sh`.
///
/// `None` only when `.planning/` itself is absent, as in the published crate, so the
/// caller may skip. With `.planning/` there, a missing phase folder is a failure: a
/// skip would leave every proof on that evidence green without running it.
pub fn phase_dir(repo: &Path, name: &str) -> Option<PathBuf> {
    let planning = repo.join(".planning");
    if !planning.is_dir() {
        return None;
    }
    let current = planning.join("phases").join(name);
    if current.is_dir() {
        return Some(current);
    }
    let mut archived: Vec<PathBuf> = std::fs::read_dir(planning.join("milestones"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with("-phases"))
        .map(|e| e.path().join(name))
        .filter(|p| p.is_dir())
        .collect();
    archived.sort();
    match archived.into_iter().next() {
        Some(dir) => Some(dir),
        None => panic!(
            "phase folder {name} is neither in .planning/phases/ nor in \
             .planning/milestones/*-phases/ of {}",
            repo.display()
        ),
    }
}

/// Why the proofs on committed evidence cannot run here, if they cannot: `.planning/`
/// is not in this checkout. A phase or spike folder missing inside it is a failure.
pub fn planning_skip_reason(repo: &Path, phases: &[&str], spikes: &[&str]) -> Option<String> {
    if !repo.join(".planning").is_dir() {
        return Some(".planning/ is not in this checkout".to_string());
    }
    for name in phases {
        phase_dir(repo, name);
    }
    for name in spikes {
        let dir = repo.join(".planning/spikes").join(name);
        assert!(dir.is_dir(), "spike folder {} is missing", dir.display());
    }
    None
}

/// Copy the tree at `from` to `to`, creating `to` and its parents.
pub fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create the copy's folder");
    for entry in std::fs::read_dir(from).expect("read the folder to copy") {
        let entry = entry.expect("read a folder entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy a file");
        }
    }
}
