//! What is normal for a project, kept across its runs.
//!
//! A run is compared with the state before it ([`super::findings`]). That state must not
//! hold what an earlier run left and nobody has looked at, so the project has a record of
//! its own, `<driver-root>/<hash8(project)>/planted-known.json`, beside the push mirror and
//! like it outside every sandbox. It holds
//!
//! * the normal state, which is the baseline of the next run,
//! * the entries that are **open**: a run left them changed in a way that stops a push, and
//!   the owner has not accepted them. The normal state has them as they were before, and
//! * the runs that were launched and not compared yet, for example because their launcher was
//!   killed.
//!
//! What changes while no run is on that list is the owner's doing and normal. An open entry
//! is settled when the owner accepts it ([`accept`]) or when it is as it was before.
//!
//! Every look at the checkout that ends up in the record is taken under the record's lock, so
//! an older look never replaces a newer one. A record that cannot be used counts as one that
//! knows nothing: everything that is not plain data is open then.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{
    config_digest, entry_of, folders_above, found, is_absence, key_path, load_baseline, lossy_key,
    save_baseline_if_absent, snapshot, written_in, Entry, Finding, Found, Judge, Snapshot,
    BASELINE_FILE, SCAN, STANDING,
};
use crate::driver::lock::{acquire_at_with_retry, probe_at, run_lock_path, LockProbe, RunLock};
use crate::driverctl::serve::{hash8, DRIVERS_REL};
use crate::launcher::config_dir::run_state_dir_in;

/// The record, in the project's folder of the driver root.
pub(crate) const RECORD_FILE: &str = "planted-known.json";

/// The lock that covers every read and change of the record.
const LOCK_FILE: &str = "planted-known.lock";

/// How long to wait for that lock. Its holder looks at the whole checkout, which takes
/// seconds when that is large.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// The project's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    version: u32,
    normal: Snapshot,
    /// Entries as [`Found::entry`] names them.
    open: BTreeSet<String>,
    /// The ids of the runs that were not compared yet.
    runs: BTreeSet<String>,
}

/// What reading the record came to.
enum Loaded {
    Missing,
    /// It is there and cannot be used, for this reason.
    Unusable(String),
    Usable(Known),
}

impl Known {
    const VERSION: u32 = 1;

    fn new(normal: Snapshot) -> Known {
        Known {
            version: Self::VERSION,
            normal,
            open: BTreeSet::new(),
            runs: BTreeSet::new(),
        }
    }

    /// The record of a project nothing is known about.
    fn nothing() -> Known {
        Known::new(Snapshot::new())
    }

    /// Take `look`, the checkout as it is now, for the normal state, except for what is open.
    ///
    /// With `after_a_run` everything git-relevant that changed becomes open. Otherwise only
    /// what was open stays so, with what could not be seen because of it.
    fn advance(&mut self, look: &Snapshot, project: &Path, after_a_run: bool) {
        let changed = entries(&blocking(Some(&self.normal), look, project));
        let mut open: BTreeSet<String> = changed
            .into_iter()
            .filter(|key| after_a_run || self.open.contains(key) || self.was_hidden(key))
            .collect();
        let unseen = |key: &&String| self.is_unseen(key, look, project);
        open.extend(self.open.iter().filter(unseen).cloned());

        let mut normal = look.clone();
        if look.truncated {
            keep_what_was_missed(&self.normal, &mut normal, project);
        }
        for (config, accepted) in &self.normal.accepted {
            let digest = config_digest(project, look, config);
            if digest == *accepted || !after_a_run {
                normal.accepted.insert(config.clone(), digest);
            }
        }
        for key in &open {
            copy_entry(&self.normal, &mut normal, key);
        }
        self.normal = normal;
        self.open = open;
    }

    /// Whether an open entry kept `key` from being seen at an earlier look: the limit of a
    /// walk, or a folder above it.
    fn was_hidden(&self, key: &str) -> bool {
        self.open.contains(SCAN) || folders_above(key).any(|folder| self.open.contains(folder))
    }

    /// Whether `look` says nothing about the open entry `key` although something is there: a
    /// walk was cut short, or a folder above it could not be listed.
    fn is_unseen(&self, key: &str, look: &Snapshot, project: &Path) -> bool {
        if key == SCAN || key.starts_with(STANDING) || look.entry(key).is_some() {
            return false;
        }
        let is_closed = |folder: &str| look.entry(folder) == Some(&Entry::Other);
        (look.truncated || folders_above(key).any(is_closed))
            && !fs::symlink_metadata(place_of(look, project, key)).is_err_and(|e| is_absence(&e))
    }
}

/// The path the entry `key` is about.
fn place_of(snap: &Snapshot, project: &Path, key: &str) -> PathBuf {
    match key.strip_prefix("include:") {
        Some(included) => key_path(project, included),
        None => snap.path_of(project, key),
    }
}

/// The findings that stop a push, with their entries.
fn blocking(base: Option<&Snapshot>, look: &Snapshot, project: &Path) -> Vec<Found> {
    let mut all = found(base, look, project);
    all.retain(|found| found.finding.is_git_relevant());
    all
}

fn entries(found: &[Found]) -> BTreeSet<String> {
    found.iter().map(|found| found.entry.clone()).collect()
}

/// Make the entry `key` of `to` what it is in `from`, also when it is not there.
fn copy_entry(from: &Snapshot, to: &mut Snapshot, key: &str) {
    if key == SCAN {
        [to.git_truncated, to.checkout_truncated, to.build_truncated] = from.cuts();
        to.truncated = from.truncated;
        return;
    }
    if let Some(config) = key.strip_prefix(STANDING) {
        to.accepted.remove(config);
        if let Some(digest) = from.accepted.get(config) {
            to.accepted.insert(config.to_owned(), digest.clone());
        }
        return;
    }
    if from.version == 1 {
        // The name version 1 had for it.
        to.files
            .retain(|name, _| name == key || lossy_key(name) != key);
    }
    let copy = |from: &BTreeMap<String, Entry>, to: &mut BTreeMap<String, Entry>| {
        match from.get(key) {
            Some(entry) => to.insert(key.to_owned(), entry.clone()),
            None => to.remove(key),
        };
    };
    copy(&from.files, &mut to.files);
    copy(&from.git_entries, &mut to.git_entries);
    copy_git_dir(from, to, key);
    match from.linked.get(key) {
        None => {
            to.linked.remove(key);
        }
        Some(led_to) => {
            // What a config that is a link leads to has no change of its own when `to` never
            // said what that was.
            if to.linked.insert(key.to_owned(), led_to.clone()).is_none() {
                for key in led_to {
                    if let Some(entry) = from.git_entries.get(key) {
                        to.git_entries
                            .entry(key.clone())
                            .or_insert_with(|| entry.clone());
                    }
                }
            }
        }
    }
}

/// `known` with what `look` has where `known` did not look, when it does not cover
/// [`Snapshot::every_folder`].
fn completed(mut known: Snapshot, look: &Snapshot, project: &Path) -> Snapshot {
    if known.every_folder {
        return known;
    }
    let judge = Judge::new(Some(&known), look, project);
    let new: Vec<String> = look
        .entries()
        .filter(|(key, entry)| {
            known.entry(key).is_none() && !judge.was_looked_at(&known, key, entry)
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in &new {
        copy_entry(look, &mut known, key);
    }
    known.build_truncated = look.build_truncated;
    known.truncated |= look.build_truncated;
    known.every_folder = true;
    known
}

/// Add the git directory `key` lies in to those of `to`.
fn copy_git_dir(from: &Snapshot, to: &mut Snapshot, key: &str) {
    if let Some(place) = from.in_git_dir(key) {
        let dir = from.git_dirs[place.key].clone();
        to.git_dirs.entry(place.key.to_owned()).or_insert(dir);
    }
}

/// Add to `normal`, a look that was cut short, the entries of `before` that it does not have
/// and that are as they were.
fn keep_what_was_missed(before: &Snapshot, normal: &mut Snapshot, project: &Path) {
    let missed = |was: &BTreeMap<String, Entry>, is: &BTreeMap<String, Entry>| {
        was.iter()
            .filter(|(key, _)| !is.contains_key(*key))
            .filter(|(key, entry)| entry_of(&place_of(before, project, key)) == **entry)
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect::<Vec<_>>()
    };
    let files = missed(&before.files, &normal.files);
    let git_entries = missed(&before.git_entries, &normal.git_entries);
    for (key, _) in files.iter().chain(&git_entries) {
        copy_git_dir(before, normal, key);
    }
    normal.files.extend(files);
    normal.git_entries.extend(git_entries);
}

/// Where the project's record lies, and its lock while this value is alive.
struct Record {
    path: PathBuf,
    _lock: RunLock,
}

impl Record {
    fn folder(driver_root: &Path, project: &Path) -> PathBuf {
        driver_root.join(hash8(project))
    }

    /// Wait for the lock, for the run `run_id`.
    fn lock(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Record> {
        let folder = Self::folder(driver_root, project);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        let lock = folder.join(LOCK_FILE);
        let held = acquire_at_with_retry(&lock, run_id, std::process::id(), LOCK_WAIT)
            .map_err(|e| io::Error::other(format!("{}: {e}", lock.display())))?;
        Ok(Record {
            path: folder.join(RECORD_FILE),
            _lock: held,
        })
    }

    fn load(&self) -> Loaded {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Loaded::Missing,
            Err(e) => return Loaded::Unusable(format!("{}: {e}", self.path.display())),
        };
        match serde_json::from_slice::<Known>(&bytes) {
            Ok(mut known)
                if known.version == Known::VERSION && known.normal.version == Snapshot::VERSION =>
            {
                known.normal = known.normal.named_by_place(&mut known.open);
                Loaded::Usable(known)
            }
            Ok(_) => Loaded::Unusable(format!("{}: unknown version", self.path.display())),
            Err(e) => Loaded::Unusable(format!("{}: {e}", self.path.display())),
        }
    }

    fn save(&self, known: &Known) -> io::Result<()> {
        replace(&self.path, known)
    }
}

/// Replace `path` as a whole with `value`.
fn replace(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let named = |e: io::Error| io::Error::other(format!("{}: {e}", path.display()));
    let folder = path.parent().unwrap_or(Path::new("."));
    let written = written_in(folder, value).map_err(named)?;
    written.persist(path).map_err(|e| named(e.error))?;
    Ok(())
}

/// The state a run starts from when the project has no record: the baseline it has from an
/// earlier launch. `None` when it has none, and nothing known when that cannot be used.
fn known_to(state_dir: &Path) -> Option<Known> {
    match load_baseline(state_dir) {
        Ok(Some(baseline)) => Some(Known::new(baseline)),
        Ok(None) | Err(_) => {
            let is_there = fs::symlink_metadata(state_dir.join(BASELINE_FILE)).is_ok();
            is_there.then(Known::nothing)
        }
    }
}

/// What [`begin`] found.
#[derive(Debug)]
pub(crate) struct Begun {
    /// How many entries that earlier runs left are still open.
    pub open: usize,
    /// Why the record that was there could not be used.
    pub unusable: Option<String>,
    /// Whether the run has a baseline. Without one its push runs in strict mode.
    pub baseline: io::Result<()>,
}

/// Compare the project with its normal state, give the run `run_id` that state as its
/// baseline unless it has one, and put it on the list of runs that are not compared yet.
///
/// The caller holds the run's lock, and no driver of the run exists. After an error the next
/// run could not be compared with the state before this one, so this one must not start.
pub(crate) fn begin(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Begun> {
    let state_dir = run_state_dir_in(driver_root, project, run_id);
    let record = Record::lock(driver_root, project, run_id)?;
    let (known, after_a_run, unusable) = match record.load() {
        Loaded::Usable(known) => {
            let after_a_run = !known.runs.is_empty();
            (Some(known), after_a_run, None)
        }
        Loaded::Unusable(why) => (Some(Known::nothing()), true, Some(why)),
        Loaded::Missing => (known_to(&state_dir), true, None),
    };
    // Before the look: what a run does until its lock is free is seen by it then.
    let over: Vec<String> = known
        .iter()
        .flat_map(|known| &known.runs)
        .filter(|id| {
            let lock = run_lock_path(&project.join(DRIVERS_REL).join(id));
            matches!(probe_at(&lock), LockProbe::Free | LockProbe::Absent)
        })
        .cloned()
        .collect();
    let look = snapshot(project);
    let mut known = match known {
        Some(mut known) => {
            known.advance(&look, project, after_a_run);
            known
        }
        None => Known::new(look),
    };
    for id in &over {
        known.runs.remove(id);
    }
    known.runs.insert(run_id.to_owned());
    record.save(&known)?;
    Ok(Begun {
        open: known.open.len(),
        unusable,
        baseline: save_baseline_if_absent(&state_dir, &known.normal).map(|_| ()),
    })
}

/// Compare the project with its normal state after the run `run_id` is over, and take the run
/// off the list. After an error it stays there, and the next launch compares it.
pub(crate) fn settle(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<()> {
    let record = Record::lock(driver_root, project, run_id)?;
    let mut known = match record.load() {
        Loaded::Usable(known) => known,
        Loaded::Unusable(_) => Known::nothing(),
        Loaded::Missing => {
            known_to(&run_state_dir_in(driver_root, project, run_id)).unwrap_or_else(Known::nothing)
        }
    };
    known.advance(&snapshot(project), project, true);
    known.runs.remove(run_id);
    record.save(&known)
}

/// What is open in a project now ([`open_in`]).
pub(crate) struct Open {
    look: Snapshot,
    project: PathBuf,
    entries: BTreeSet<String>,
}

impl Open {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether `path` or a folder above it is an open entry.
    pub(crate) fn has(&self, path: &Path) -> bool {
        self.places().any(|place| {
            path.starts_with(&place)
                || fs::canonicalize(&place).is_ok_and(|place| path.starts_with(place))
        })
    }

    /// Whether an open entry may decide what the git config of the project says.
    pub(crate) fn has_a_config(&self) -> bool {
        let is_config =
            |key: &String| key == SCAN || key.starts_with(STANDING) || key.starts_with("include:");
        let names = [".git", "config", "config.worktree", "commondir", "gitdir"];
        self.entries.iter().any(is_config)
            || self.places().any(|place| {
                self.project.starts_with(&place)
                    || place
                        .file_name()
                        .is_some_and(|name| names.iter().any(|known| name == *known))
            })
    }

    fn places(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let place = |key: &String| place_of(&self.look, &self.project, key);
        self.entries.iter().map(place)
    }
}

/// What the runs of the project left changed and the owner has not accepted, those that are
/// not compared yet included. Changes nothing. An error when the record cannot be used.
pub(crate) fn open_in(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Open> {
    let nothing = Open {
        look: Snapshot::new(),
        project: project.to_path_buf(),
        entries: BTreeSet::new(),
    };
    let path = Record::folder(driver_root, project).join(RECORD_FILE);
    match fs::symlink_metadata(path) {
        // No run of the project has a record.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(nothing),
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let record = Record::lock(driver_root, project, run_id)?;
    let mut known = match record.load() {
        Loaded::Usable(known) => known,
        Loaded::Unusable(why) => return Err(io::Error::other(why)),
        Loaded::Missing => return Ok(nothing),
    };
    let look = snapshot(project);
    let after_a_run = !known.runs.is_empty();
    known.advance(&look, project, after_a_run);
    Ok(Open {
        look,
        entries: known.open,
        ..nothing
    })
}

/// Accept, for the owner, everything that stops the push of the run `run_id` now, and what
/// is open in the project. Returns what that is.
///
/// These entries, as they are now, go into the run's baseline and into the project's normal
/// state. One that changes once more is a finding again.
pub(crate) fn accept(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Vec<Finding>> {
    let state_dir = run_state_dir_in(driver_root, project, run_id);
    let record = Record::lock(driver_root, project, run_id)?;
    // As the push compares: without a baseline in strict mode.
    let baseline = load_baseline(&state_dir).ok().flatten();
    let (known, is_usable) = match record.load() {
        Loaded::Usable(known) => (Some(known), true),
        Loaded::Unusable(_) => (Some(Known::nothing()), false),
        // The next launch starts from what is there then.
        Loaded::Missing => (None, false),
    };
    let look = snapshot(project);
    let mut found = blocking(baseline.as_ref(), &look, project);
    if let Some(known) = &known {
        let open = blocking(Some(&known.normal), &look, project).into_iter();
        found.extend(open.filter(|found| !is_usable || known.open.contains(&found.entry)));
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let accepted = entries(&found);

    // `look` with what the accepted configs without an entry say.
    let mut look = look;
    for config in accepted.iter().filter_map(|key| key.strip_prefix(STANDING)) {
        let digest = config_digest(project, &look, config);
        look.accepted.insert(config.to_owned(), digest);
    }
    // An older record says nothing about a part of the project. What the comparison above did
    // not list there is as good as known.
    if let Some(mut known) = known {
        if is_usable {
            known.normal = completed(known.normal, &look, project);
            for key in &accepted {
                copy_entry(&look, &mut known.normal, key);
                known.open.remove(key);
            }
        } else {
            known.normal = look.clone();
        }
        record.save(&known)?;
    }
    let baseline = match baseline {
        Some(baseline) if baseline.version == Snapshot::VERSION => {
            let mut baseline = completed(baseline, &look, project);
            for key in &accepted {
                copy_entry(&look, &mut baseline, key);
            }
            baseline
        }
        _ => look,
    };
    fs::create_dir_all(&state_dir)?;
    replace(&state_dir.join(BASELINE_FILE), &baseline)?;

    let mut findings: Vec<Finding> = found.into_iter().map(|found| found.finding).collect();
    findings.sort();
    findings.dedup();
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::lock::acquire_at;
    use crate::launcher::push::planted::{findings, snapshot_with_limit};

    const CONFIG: &str = "[core]\n\tbare = false\n";
    const OTHER_CONFIG: &str = "[core]\n\tbare = false\n[alias]\n\tst = status\n";
    const HOOK: &str = ".git/hooks/post-checkout";

    /// A project with a git config, and a driver root.
    struct World {
        dir: tempfile::TempDir,
        project: PathBuf,
    }

    impl World {
        fn new() -> World {
            let dir = tempfile::tempdir().expect("dir");
            let project = fs::canonicalize(dir.path()).expect("path").join("p");
            let world = World { dir, project };
            world.write(".git/config", CONFIG);
            world
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("root")
        }

        fn record(&self) -> PathBuf {
            Record::folder(&self.root(), &self.project).join(RECORD_FILE)
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.project.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            fs::write(path, text).expect("write");
        }

        fn remove(&self, rel: &str) {
            fs::remove_file(self.project.join(rel)).expect("remove");
        }

        fn begin(&self, run: &str) -> Begun {
            begin(&self.root(), &self.project, run).expect("begin")
        }

        fn settle(&self, run: &str) {
            settle(&self.root(), &self.project, run).expect("settle");
        }

        /// What `--ack-planted` accepts.
        fn accept(&self, run: &str) -> Vec<String> {
            let found = accept(&self.root(), &self.project, run).expect("accept");
            found.iter().map(Finding::render).collect()
        }

        fn known(&self) -> Known {
            serde_json::from_slice(&fs::read(self.record()).expect("record")).expect("known")
        }

        fn open(&self) -> Vec<String> {
            self.known().open.into_iter().collect()
        }

        /// What stops the push of `run` now.
        fn stops(&self, run: &str) -> Vec<String> {
            let state_dir = run_state_dir_in(&self.root(), &self.project, run);
            let baseline = load_baseline(&state_dir).expect("read").expect("baseline");
            blocking(Some(&baseline), &snapshot(&self.project), &self.project)
                .iter()
                .map(|found| found.finding.render())
                .collect()
        }

        /// A run that does `work` and ends.
        fn run(&self, id: &str, work: impl FnOnce(&World)) {
            self.begin(id);
            work(self);
            self.settle(id);
        }

        /// The lock of a run, as its launcher holds it.
        fn hold(&self, run: &str) -> RunLock {
            let folder = self.project.join(DRIVERS_REL).join(run);
            fs::create_dir_all(&folder).expect("run dir");
            acquire_at(&run_lock_path(&folder), run, 1).expect("lock")
        }
    }

    #[test]
    fn what_a_run_left_is_a_finding_for_the_runs_after_it() {
        let w = World::new();
        w.run("r1", |w| w.write(HOOK, "x"));
        assert_eq!(w.open(), [HOOK]);
        for run in ["r2", "r3"] {
            assert_eq!(w.begin(run).open, 1, "{run}");
            assert_eq!(w.stops(run), [format!("created {HOOK}")], "{run}");
            w.settle(run);
        }
    }

    #[test]
    fn an_accepted_entry_is_a_finding_again_when_it_changes_once_more() {
        let w = World::new();
        w.run("r1", |w| w.write(HOOK, "x"));
        w.begin("r2");
        assert_eq!(w.accept("r2"), [format!("created {HOOK}")]);
        assert_eq!(w.stops("r2"), [""; 0]);
        assert_eq!(w.accept("r2"), [""; 0]);
        w.write(HOOK, "y");
        assert_eq!(w.stops("r2"), [format!("changed {HOOK}")]);
        w.settle("r2");
        w.begin("r3");
        assert_eq!(w.stops("r3"), [format!("changed {HOOK}")]);
        // As it was accepted.
        w.write(HOOK, "x");
        assert_eq!(w.stops("r3"), [""; 0]);
        assert_eq!(w.begin("r4").open, 0);
    }

    #[test]
    fn what_changes_while_no_run_is_open_is_normal() {
        let w = World::new();
        w.run("r1", |_| {});
        w.write(HOOK, "x");
        w.write(".git/config", OTHER_CONFIG);
        assert_eq!(w.begin("r2").open, 0);
        assert_eq!(w.stops("r2"), [""; 0]);
    }

    #[test]
    fn an_open_entry_that_is_as_it_was_is_settled() {
        let w = World::new();
        w.run("r1", |w| {
            w.write(HOOK, "x");
            w.write(".git/config", OTHER_CONFIG);
        });
        assert_eq!(w.open(), [".git/config", HOOK]);
        w.remove(HOOK);
        assert_eq!(w.begin("r2").open, 1);
        w.write(".git/config", CONFIG);
        assert_eq!(w.stops("r2"), [""; 0]);
        w.settle("r2");
        assert_eq!(w.open(), [""; 0]);
    }

    #[test]
    fn a_relaunch_keeps_the_baseline_the_run_has() {
        let w = World::new();
        w.run("r1", |w| w.write(HOOK, "x"));
        // The owner's own change, which this run was not launched with either.
        w.write(".git/config", OTHER_CONFIG);
        w.begin("r1");
        let stops = w.stops("r1");
        assert!(stops.contains(&format!("created {HOOK}")), "{stops:?}");
        assert!(
            stops.contains(&"changed .git/config".to_owned()),
            "{stops:?}"
        );
        assert_eq!(w.open(), [HOOK]);
    }

    #[test]
    fn a_run_that_was_not_compared_is_compared_at_the_next_launch() {
        let w = World::new();
        w.begin("r1");
        w.write(HOOK, "x");
        assert_eq!(w.begin("r2").open, 1);
        assert_eq!(w.stops("r2"), [format!("created {HOOK}")]);
        assert_eq!(w.known().runs, ["r2".to_owned()].into());
    }

    #[test]
    fn a_run_whose_lock_is_held_or_unknown_stays_listed() {
        let w = World::new();
        let live = w.hold("r1");
        w.begin("r1");
        w.begin("r2");
        assert_eq!(w.known().runs, ["r1".to_owned(), "r2".to_owned()].into());
        // What the live run does after that look is compared as well.
        w.write(HOOK, "x");
        w.settle("r2");
        assert_eq!(w.open(), [HOOK]);
        drop(live);

        let w = World::new();
        w.begin("r1");
        // No lock file: nobody can say whether it is held.
        fs::create_dir_all(run_lock_path(&w.project.join(DRIVERS_REL).join("r1"))).expect("dir");
        w.begin("r2");
        assert_eq!(w.known().runs, ["r1".to_owned(), "r2".to_owned()].into());
    }

    #[test]
    fn a_walk_first_cut_short_during_a_run_is_cut_short_for_the_next_one_too() {
        let w = World::new();
        w.write("dir/a", "");
        let whole = snapshot(&w.project);
        for n in 0..50 {
            w.write(&format!("dir/f{n}"), "");
        }
        let cut = snapshot_with_limit(&w.project, 20);
        assert!(cut.truncated && !whole.truncated);

        let mut known = Known::new(whole);
        known.advance(&cut, &w.project, true);
        assert_eq!(known.open, [SCAN.to_owned()].into());
        let next = findings(Some(&known.normal), &cut, &w.project);
        assert_eq!(next[0].render(), "scan-truncated .");

        // What a complete walk then sees for the first time is no owner's change.
        w.write(HOOK, "x");
        known.advance(&snapshot(&w.project), &w.project, false);
        assert_eq!(known.open, [HOOK.to_owned()].into());
    }

    #[test]
    fn a_walk_of_the_build_folders_cut_short_is_settled_like_the_others() {
        for is_older in [false, true] {
            let w = World::new();
            w.write("target/a", "");
            let mut before = snapshot(&w.project);
            before.every_folder = !is_older;
            for n in 0..50 {
                w.write(&format!("target/f{n}"), "");
            }
            let cut = snapshot_with_limit(&w.project, 20);
            assert_eq!(cut.cuts(), [false, false, true]);
            let mut known = Known::new(before);
            known.advance(&cut, &w.project, true);
            let lines = |known: &Known| -> Vec<String> {
                let found = findings(Some(&known.normal), &cut, &w.project);
                found.iter().map(Finding::render).collect()
            };
            if is_older {
                assert_eq!(known.open, [].into(), "as at launch, for all it says");
            } else {
                assert_eq!(known.open, [SCAN.to_owned()].into());
                assert_eq!(lines(&known), ["scan-truncated ."]);
                copy_entry(&cut, &mut known.normal, SCAN);
            }
            assert_eq!(lines(&known), ["scan-incomplete ."]);
        }
    }

    #[test]
    fn an_older_record_covers_the_whole_project_once_something_is_accepted() {
        let w = World::new();
        for at in ["tests/x.git", "target/y"] {
            w.write(&format!("{at}/HEAD"), "ref: refs/heads/main\n");
            w.write(&format!("{at}/config"), OTHER_CONFIG);
            w.write(&format!("{at}/hooks/update"), "x");
            for folder in ["objects", "refs"] {
                fs::create_dir_all(w.project.join(at).join(folder)).expect("folder");
            }
        }
        w.begin("r1");
        // The record and the baseline as they were written before every folder was looked at.
        let older = |snap: &mut Snapshot| {
            snap.every_folder = false;
            let is_new = |key: &str| key.starts_with("tests/") || key.starts_with("target/");
            snap.git_entries.retain(|key, _| !is_new(key));
            snap.git_dirs.retain(|key, _| !is_new(key));
        };
        let mut known = w.known();
        older(&mut known.normal);
        replace(&w.record(), &known).expect("record");
        let baseline = run_state_dir_in(&w.root(), &w.project, "r1").join(BASELINE_FILE);
        replace(&baseline, &known.normal).expect("baseline");

        let keys = ["target/y/config", "tests/x.git/config"]
            .map(|config| format!("git-config-key:alias.st {config}"));
        assert_eq!(w.stops("r1"), keys);
        w.settle("r1");
        w.begin("r1");
        // The project's record holds neither config, because each is open.
        let [first, second] = &keys;
        assert_eq!(
            w.accept("r1"),
            [
                "created target/y/config",
                first,
                "created tests/x.git/config",
                second,
            ]
        );
        assert_eq!(w.stops("r1"), [""; 0]);
        w.settle("r1");
        assert_eq!(w.open(), [""; 0]);
        w.write("tests/x.git/hooks/post-receive", "x");
        assert_eq!(w.stops("r1"), ["created tests/x.git/hooks/post-receive"]);
    }

    #[test]
    fn an_open_entry_a_walk_does_not_reach_stays_open() {
        let w = World::new();
        let mut known = Known::new(snapshot(&w.project));
        w.write("nested/.git/config", CONFIG);
        known.advance(&snapshot(&w.project), &w.project, true);
        assert!(
            known.open.contains("nested/.git/config"),
            "{:?}",
            known.open
        );
        for n in 0..50 {
            w.write(&format!("a/f{n}"), "");
        }
        let cut = snapshot_with_limit(&w.project, 20);
        assert!(cut.entry("nested/.git/config").is_none(), "not reached");
        known.advance(&cut, &w.project, true);
        assert!(
            known.open.contains("nested/.git/config"),
            "{:?}",
            known.open
        );
        fs::remove_dir_all(w.project.join("nested")).expect("remove");
        known.advance(&cut, &w.project, true);
        assert!(!known.open.contains("nested/.git/config"), "it is gone");
    }

    #[test]
    fn a_record_that_cannot_be_used_opens_everything_and_one_answer_settles_it() {
        use std::os::unix::fs::PermissionsExt;
        type Spoil = fn(&Path);
        let cases: [(&str, Spoil); 3] = [
            ("cannot be read", |path| {
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).expect("chmod");
            }),
            ("does not parse", |path| {
                fs::write(path, "{\"version\":").expect("write")
            }),
            ("is of an unknown version", |path| {
                let text = fs::read_to_string(path).expect("read");
                let text = text.replacen("\"version\":1", "\"version\":99", 1);
                fs::write(path, text).expect("write");
            }),
        ];
        for (what, spoil) in cases {
            let w = World::new();
            w.write(HOOK, "x");
            w.run("r1", |_| {});
            assert_eq!(w.open(), [""; 0], "{what}");
            spoil(&w.record());
            if fs::read(w.record()).is_ok() && what == "cannot be read" {
                continue; // The superuser reads it all the same.
            }
            let begun = w.begin("r2");
            assert!(begun.unusable.is_some(), "{what}");
            let stops = w.stops("r2");
            for line in ["created .git/config".to_owned(), format!("created {HOOK}")] {
                assert!(stops.contains(&line), "{what}: {stops:?}");
            }
            assert_eq!(w.accept("r2"), stops, "{what}");
            w.settle("r2");
            assert_eq!(w.begin("r3").open, 0, "{what}");
            assert_eq!(w.stops("r3"), [""; 0], "{what}");
        }
    }

    #[test]
    fn a_record_that_is_gone_after_a_run_is_no_unchanged_project() {
        let w = World::new();
        w.begin("r1");
        w.write(HOOK, "x");
        fs::remove_file(w.record()).expect("remove");
        w.settle("r1");
        assert_eq!(w.open(), [HOOK], "compared with the run's baseline");

        fs::remove_file(w.record()).expect("remove");
        assert_eq!(w.begin("r1").open, 1, "at a relaunch too");
    }

    #[test]
    fn a_record_that_cannot_be_written_is_an_error() {
        let w = World::new();
        fs::create_dir_all(w.record().join("x")).expect("a folder in its place");
        let why = begin(&w.root(), &w.project, "r1").expect_err("no launch");
        assert!(why.to_string().contains(RECORD_FILE), "{why}");
    }

    #[test]
    fn the_record_is_the_owner_s_alone() {
        use std::os::unix::fs::PermissionsExt;
        let w = World::new();
        w.begin("r1");
        let mode = fs::metadata(w.record()).expect("record").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    #[test]
    fn a_config_git_reads_without_an_entry_is_accepted_by_what_it_says() {
        let w = World::new();
        // The folder of the project has the layout of a repository itself.
        fs::create_dir_all(w.project.join("objects")).expect("objects");
        fs::create_dir_all(w.project.join("refs")).expect("refs");
        w.write("HEAD", "ref: refs/heads/main\n");
        w.write("config", OTHER_CONFIG);
        w.run("r1", |_| {});
        assert_eq!(w.accept("r1"), ["git-config-key:alias.st config"]);
        assert_eq!(w.stops("r1"), [""; 0]);
        assert_eq!(w.begin("r2").open, 0);
        assert_eq!(w.stops("r2"), [""; 0]);
        w.write("config", &OTHER_CONFIG.replace("status", "log"));
        // The keys once for the entry and once for what git reads whatever has changed.
        let key = "git-config-key:alias.st config";
        assert_eq!(w.stops("r2"), ["changed config", key, key]);
        w.settle("r2");
        w.begin("r3");
        assert_eq!(w.stops("r3"), ["changed config", key, key]);
    }

    #[test]
    fn a_finding_knows_the_entry_it_came_from() {
        let w = World::new();
        let base = snapshot(&w.project);
        w.write(".git/config", "[include]\n\tpath = ../shared\n");
        w.write("shared", OTHER_CONFIG);
        let look = snapshot(&w.project);
        let found = found(Some(&base), &look, &w.project);
        let of = |line: &str| {
            let with = found.iter().find(|found| found.finding.render() == line);
            with.map(|found| found.entry.as_str())
        };
        assert_eq!(of("changed .git/config"), Some(".git/config"));
        assert_eq!(
            of("git-config-key:include.path .git/config"),
            Some(".git/config")
        );
        assert_eq!(
            of("git-config-key:included-file-changed shared"),
            Some("include:shared")
        );
        assert_eq!(of("git-config-key:alias.st shared"), Some(".git/config"));
        let lines: Vec<Finding> = found.iter().map(|found| found.finding.clone()).collect();
        assert_eq!(findings(Some(&base), &look, &w.project), lines);
    }

    #[test]
    fn the_content_of_a_linked_config_stays_open_until_it_is_accepted() {
        let w = World::new();
        w.write("shared.cfg", CONFIG);
        w.remove(".git/config");
        let config = w.project.join(".git/config");
        std::os::unix::fs::symlink("../shared.cfg", config).expect("link");
        w.run("r1", |w| w.write("shared.cfg", OTHER_CONFIG));
        assert_eq!(w.open(), ["include:shared.cfg"]);
        w.begin("r2");
        assert!(!w.stops("r2").is_empty());
        w.accept("r2");
        assert_eq!(w.stops("r2"), [""; 0]);
        w.settle("r2");
        assert_eq!(w.begin("r3").open, 0);
        assert_eq!(w.stops("r3"), [""; 0]);
    }

    #[test]
    fn a_linked_config_the_baseline_did_not_read_is_accepted_once() {
        let w = World::new();
        w.write("shared.cfg", CONFIG);
        w.remove(".git/config");
        let config = w.project.join(".git/config");
        std::os::unix::fs::symlink("../shared.cfg", config).expect("link");
        let mut older = snapshot(&w.project);
        older.linked.clear();
        older.git_entries.remove("include:shared.cfg");
        let state_dir = run_state_dir_in(&w.root(), &w.project, "r1");
        save_baseline_if_absent(&state_dir, &older).expect("baseline");
        w.begin("r1");
        assert_eq!(w.open(), [".git/config"]);
        w.settle("r1");
        let said = ["git-config-key:symlinked-config .git/config"];
        assert_eq!(w.stops("r1"), said);
        assert_eq!(w.accept("r1"), said);
        assert_eq!(w.stops("r1"), [""; 0]);
        assert_eq!(w.begin("r2").open, 0);
        w.write("shared.cfg", OTHER_CONFIG);
        assert!(!w.stops("r2").is_empty(), "compared by its content now");
    }
}
