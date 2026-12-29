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

/// Give the test `name` a process of its own whose home, configuration and temporary
/// folders are inside one throwaway folder, and which reads no system git configuration.
///
/// `Some(folder)` in that process: run the test there. `None` in the process that started
/// it, once the test has passed there: return.
pub fn in_an_environment_of_its_own(name: &str) -> Option<PathBuf> {
    const FOLDER: &str = "GSD_META_MANAGER_TEST_FOLDER";
    if let Some(folder) = std::env::var_os(FOLDER) {
        return Some(folder.into());
    }
    let folder = tempfile::tempdir().expect("a throwaway folder");
    let root = folder.path().canonicalize().expect("its real path");
    let mut test = Command::new(std::env::current_exe().expect("this test program"));
    test.args(["--exact", name, "--include-ignored", "--nocapture"])
        .env(FOLDER, &root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL");
    for (variable, sub) in [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "home/.config"),
        ("XDG_DATA_HOME", "home/.local/share"),
        ("XDG_STATE_HOME", "home/.local/state"),
        ("XDG_CACHE_HOME", "home/.cache"),
        ("CLAUDE_CONFIG_DIR", "home/.claude"),
        ("TMPDIR", "tmp"),
    ] {
        let path = root.join(sub);
        std::fs::create_dir_all(&path).expect("create a folder of the environment");
        test.env(variable, path);
    }
    std::fs::write(
        root.join("home/.gitconfig"),
        "[user]\n\tname = t\n\temail = t@example.invalid\n\
         [init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
    )
    .expect("write the git configuration");
    let out = test.output().expect("start this test program");
    let stdout = String::from_utf8_lossy(&out.stdout);
    print!("{stdout}");
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{name} in its own environment: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    None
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
