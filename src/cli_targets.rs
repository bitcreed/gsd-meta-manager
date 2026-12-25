//! Target resolution shared by the read-only query commands `status`, `inbox` and
//! `next` (Phase 34, D-18), and the line writers of every command.
//!
//! The commands name a project in the same way: a directory holding `.planning/`, or a
//! registered alias, or a path inside a registered root. `status` and `inbox` take any
//! number of them, list every registered project when none is named, and report a
//! project they cannot read as a per-project error entry instead of failing the run.
//! `next` takes exactly one and is refused with the same message. This module is that
//! one resolver; each command maps [`Slot::Failed`] to its own error.
//! Nothing here writes: the registry is read by plain `config::load_config`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gsd_meta_manager::config::Config;
use gsd_meta_manager::launch_target::resolve_launch_target;
use gsd_meta_manager::registry::{alias_of_root, list_projects};
use gsd_meta_manager::text::{render_for_terminal, terminal_capped};

/// What one requested project resolved to, before its state is read.
pub enum Slot {
    /// A root that exists and holds `.planning/`.
    Project {
        target: Option<String>,
        alias: Option<String>,
        root: PathBuf,
    },
    /// Resolution failed. `kind` is `unresolved`, `folder_missing` or
    /// `no_planning`; `message` is already escaped for a terminal.
    Failed {
        target: Option<String>,
        alias: Option<String>,
        path: Option<PathBuf>,
        kind: &'static str,
        message: String,
    },
}

/// Write one line to stdout, ignoring failure (a closed pipe must not panic).
pub fn out_line(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{text}");
}

/// Write one line to stderr, ignoring failure.
pub fn err_line(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{text}");
}

pub fn canon_or_raw(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// A registered (or resolved) root, checked before its state is parsed.
pub fn checked_slot(target: Option<&str>, alias: Option<&str>, root: PathBuf) -> Slot {
    let failed = |kind: &'static str, message: String, root: PathBuf| Slot::Failed {
        target: target.map(str::to_owned),
        alias: alias.map(str::to_owned),
        path: Some(root),
        kind,
        message,
    };
    if !root.is_dir() {
        let message = format!(
            "the folder {} does not exist",
            terminal_capped(&root.display().to_string())
        );
        return failed("folder_missing", message, root);
    }
    if !root.join(".planning").is_dir() {
        let message = format!(
            "{} has no .planning/ directory",
            terminal_capped(&root.display().to_string())
        );
        return failed("no_planning", message, root);
    }
    Slot::Project {
        target: target.map(str::to_owned),
        alias: alias.map(str::to_owned),
        root,
    }
}

/// Resolve one argv target (D2, D3): a directory holding `.planning/`, else a
/// registered alias or a path inside a registered root, else unresolved.
pub fn resolve_target(config: &Config, cwd: &Path, target: &str) -> Slot {
    let path = Path::new(target);
    if path.join(".planning").is_dir() {
        let root = canon_or_raw(path);
        let alias = alias_of_root(config, &root);
        return checked_slot(Some(target), alias.as_deref(), root);
    }
    if let Ok(alias) = resolve_launch_target(config, target, cwd) {
        if let Some(project) = config.projects.get(&alias) {
            return checked_slot(Some(target), Some(&alias), canon_or_raw(&project.path));
        }
    }
    let message = format!(
        "{} is neither a directory containing .planning/ nor a registered project",
        terminal_capped(target)
    );
    Slot::Failed {
        target: Some(target.to_owned()),
        alias: None,
        path: None,
        kind: "unresolved",
        message,
    }
}

/// The requested projects in output order: registry order (as `list`) when no
/// target is named, argv order otherwise. A name given twice appears twice.
pub fn slots(config: &Config, cwd: &Path, targets: &[String]) -> Vec<Slot> {
    if targets.is_empty() {
        list_projects(config)
            .into_iter()
            .map(|(alias, project)| checked_slot(None, Some(alias), canon_or_raw(&project.path)))
            .collect()
    } else {
        targets
            .iter()
            .map(|target| resolve_target(config, cwd, target))
            .collect()
    }
}

/// How many projects are read at the same time.
const READERS: usize = 4;

/// `read` each slot, up to [`READERS`] at a time. The results are in the order of `slots`.
/// A panic in `read` is passed on.
pub fn map_slots<T: Send>(slots: Vec<Slot>, read: impl Fn(Slot) -> T + Sync) -> Vec<T> {
    let readers = slots.len().min(READERS);
    let waiting = Mutex::new(slots.into_iter().enumerate());
    let work = || {
        let mut done = Vec::new();
        loop {
            // The lock is free again before the slot is read.
            let next = waiting.lock().expect("nothing panics under it").next();
            let Some((at, slot)) = next else { return done };
            done.push((at, read(slot)));
        }
    };
    let mut results: Vec<(usize, T)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..readers).map(|_| scope.spawn(work)).collect();
        let joined = threads.into_iter().map(|thread| thread.join());
        joined
            .flat_map(|done| done.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    results.sort_unstable_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Write the one `<prefix>: ...` stderr line of a failed run and return exit code 1.
pub fn fail(prefix: &str, message: &str) -> i32 {
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{prefix}: {}", render_for_terminal(message));
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn slot(number: usize) -> Slot {
        Slot::Failed {
            target: None,
            alias: None,
            path: None,
            kind: "unresolved",
            message: number.to_string(),
        }
    }

    fn number(slot: &Slot) -> usize {
        match slot {
            Slot::Failed { message, .. } => message.parse().unwrap(),
            Slot::Project { .. } => unreachable!("only failed ones here"),
        }
    }

    /// The first read ends only after the second one has begun. One after the other, it
    /// would run into the limit.
    #[test]
    fn slots_are_read_together_and_come_back_in_order() {
        let (begun, wait) = channel();
        let wait = Mutex::new(wait);
        let limit = Duration::from_secs(30);
        let read = map_slots((0..9).map(slot).collect(), |slot| {
            let number = number(&slot);
            let together = match number {
                0 => wait.lock().unwrap().recv_timeout(limit).is_ok(),
                1 => begun.send(()).is_ok(),
                _ => true,
            };
            (number, together)
        });
        let expected: Vec<_> = (0..9).map(|number| (number, true)).collect();
        assert_eq!(read, expected);
        assert!(map_slots(Vec::new(), |slot| number(&slot)).is_empty());
    }

    #[test]
    #[should_panic(expected = "no such project")]
    fn a_panic_of_a_reader_is_passed_on() {
        map_slots(vec![slot(0), slot(1)], |slot| {
            assert_ne!(number(&slot), 1, "no such project");
        });
    }
}
