//! The project's record (`planted-known.json`, outside every sandbox): its normal state, what runs
//! left open until the owner accepts it, and runs not compared yet. Changes while no run is listed
//! are the owner's.
//! An unusable or unwritable record knows nothing, so all but plain data is open. A lead a run left
//! stays refused, also in projects inside this one, and no flag accepts it.
//! Looks that end up in the record are taken under its lock.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::super::own_git::{
    folders_leading_to, leads_of, leads_that_come_back, leads_with, places_of, Accepted, Lead,
    Leads, Whose,
};
use super::{
    config_digest, entry_of, folders_above, found, is_absence, is_recorded, key_path,
    load_baseline, lossy_key, path_key, save_baseline_if_absent, snapshot, standing_configs,
    way_to, written_in, Checkout, Entry, Finding, Found, RecordedNames, Snapshot, BASELINE_FILE,
    SCAN, STANDING,
};
use crate::driver::lock::{
    acquire_at_with_retry, probe_at, run_lock_path, LockProbe, RunLock, ACQUIRE_RETRY_BUDGET,
};
use crate::driverctl::serve::{hash8, DRIVERS_REL};
use crate::driverctl::store::{RunState, STATE_FILE};
use crate::error::LockError;
use crate::launcher::config_dir::run_state_dir_in;
use crate::launcher::scope;
use crate::state_reader::driver_frontmatter::read_run_file_capped;

pub(crate) const RECORD_FILE: &str = "planted-known.json";

/// The lock that covers every read and change of the record.
const LOCK_FILE: &str = "planted-known.lock";

/// In the state folder of a run whose launch could not put it into the record.
const UNLISTED_FILE: &str = "planted-unlisted";

/// The holder looks at the whole checkout, which takes seconds when large.
const LOCK_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    version: u32,
    normal: Snapshot,
    /// Entries as [`Found::entry`] names them.
    open: BTreeSet<String>,
    /// The ids of the runs that were not compared yet.
    runs: BTreeSet<String>,
    /// What leads out of the git data; older records have none.
    #[serde(default)]
    own: Option<OwnRecord>,
    /// Files and links a run left git-relevant, kept after acceptance: what leads out of an inner
    /// project's git data through them is refused. Older records have none.
    #[serde(default)]
    left: BTreeMap<String, Entry>,
}

/// The entries that lead out of the project's git data and were there at the last look.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct OwnRecord {
    /// The owner's.
    accepted: Leads,
    /// They appeared while a run was on the list, or nobody can say when.
    left_by_runs: Leads,
    /// While an entry is unchanged it stays a run's, even if a folder on the way makes it lead
    /// elsewhere.
    #[serde(default)]
    left_as: BTreeMap<String, Entry>,
}

impl OwnRecord {
    /// The record of a project for which only `accepted` is known to be the owner's.
    fn of(project: &Path, leads: &Leads, accepted: Leads) -> OwnRecord {
        let mut own = OwnRecord {
            accepted,
            ..OwnRecord::default()
        };
        own.advance(project, leads, true);
        own
    }

    fn is_left(&self, project: &Path, lead: &Lead) -> bool {
        let is_the_same = |left: &Entry| *left == entry_of(&key_path(project, &lead.entry));
        !self.accepted.contains(lead)
            && (self.left_by_runs.contains(lead)
                || self.left_as.get(&lead.entry).is_some_and(is_the_same))
    }

    /// The `leads` that are the owner's while no run is on the list.
    fn of_the_owner(&self, project: &Path, leads: &Leads) -> Leads {
        let is_his = |lead: &&Lead| !self.is_left(project, lead);
        leads.iter().filter(is_his).cloned().collect()
    }

    /// New leads are a run's if `after_a_run`, else the owner's; a vanished one counts as new when
    /// it comes back.
    fn advance(&mut self, project: &Path, leads: &Leads, after_a_run: bool) {
        self.accepted = if after_a_run {
            leads.intersection(&self.accepted).cloned().collect()
        } else {
            self.of_the_owner(project, leads)
        };
        self.left_by_runs = leads.difference(&self.accepted).cloned().collect();
        let as_it_is = |lead: &Lead| {
            let entry = entry_of(&key_path(project, &lead.entry));
            (lead.entry.clone(), entry)
        };
        self.left_as = self.left_by_runs.iter().map(as_it_is).collect();
    }
}

enum Loaded {
    Missing,
    Unusable(String),
    Usable(Box<Known>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WasRead {
    Missing,
    Unusable,
    Usable,
}

impl Known {
    const VERSION: u32 = 1;

    fn new(normal: Snapshot) -> Known {
        Known {
            version: Self::VERSION,
            normal,
            open: BTreeSet::new(),
            runs: BTreeSet::new(),
            own: None,
            left: BTreeMap::new(),
        }
    }

    fn nothing() -> Known {
        Known::new(Snapshot::new())
    }

    /// Takes `look` as the normal state except what is open. With `after_a_run` every git-relevant
    /// change opens; otherwise only what was open stays, with what it hid.
    fn advance(&mut self, look: &Snapshot, project: &Path, after_a_run: bool) {
        let changed = entries(&git_relevant(Some(&self.normal), look, project));
        self.left
            .retain(|key, entry| entry_of(&place_of(look, project, key)) == *entry);
        if after_a_run {
            let entry = |key: &String| Some((key.clone(), look.entry(key)?.clone()));
            let is_file = |entry: &Entry| matches!(entry, Entry::File(_) | Entry::Symlink(_));
            let new = changed.iter().filter_map(entry);
            self.left.extend(new.filter(|(_, entry)| is_file(entry)));
        }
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
        // A walk that was cut short does not show what leads to such a config.
        for (config, digest) in &self.normal.accepted {
            if !look.accepted.contains_key(config)
                && config_digest(project, look, config) == *digest
            {
                normal.accepted.insert(config.clone(), digest.clone());
            }
        }
        for key in &open {
            copy_entry(&self.normal, &mut normal, key);
        }
        self.normal = normal;
        self.open = open;
    }

    /// `was_read`: the record was there and usable. On unreadable git data it errs and changes
    /// nothing, so no run may leave the list.
    fn advance_own(
        &mut self,
        driver_root: &Path,
        project: &Path,
        after_a_run: bool,
        was_read: WasRead,
    ) -> io::Result<()> {
        let leads = leads_of(project, Whose::Project).map_err(io::Error::other)?;
        let own = self.own.take();
        let mut own = own.unwrap_or_else(|| self.first_own(driver_root, project, &leads, was_read));
        own.advance(project, &leads, after_a_run);
        self.own = Some(own);
        Ok(())
    }

    fn first_own(
        &self,
        driver_root: &Path,
        project: &Path,
        leads: &Leads,
        was_read: WasRead,
    ) -> OwnRecord {
        let accepted = match was_read {
            WasRead::Missing if !had_runs(driver_root, project) => leads.clone(),
            WasRead::Missing | WasRead::Unusable => {
                proved_by_baselines(driver_root, project, leads)
            }
            WasRead::Usable => {
                let snapshots = std::slice::from_ref(&self.normal);
                proved(project, leads, snapshots, &self.open)
            }
        };
        OwnRecord::of(project, leads, accepted)
    }

    /// Whether an open entry kept `key` from being seen at an earlier look: the limit of a
    /// walk, or a folder above it.
    fn was_hidden(&self, key: &str) -> bool {
        self.open.contains(SCAN) || folders_above(key).any(|folder| self.open.contains(folder))
    }

    /// Whether nobody can say what `key` is to `look`, because a run made the project too large
    /// for a walk.
    fn cannot_see(&self, key: &str, look: &Snapshot) -> bool {
        self.open.contains(SCAN) && look.truncated && look.entry(key).is_none()
    }

    /// A walk was cut short or a folder above could not be listed, though something is there.
    fn is_unseen(&self, key: &str, look: &Snapshot, project: &Path) -> bool {
        if key == SCAN || key.starts_with(STANDING) || look.entry(key).is_some() {
            return false;
        }
        let is_closed = |folder: &str| look.entry(folder) == Some(&Entry::Other);
        (look.truncated || folders_above(key).any(is_closed))
            && !fs::symlink_metadata(place_of(look, project, key)).is_err_and(|e| is_absence(&e))
    }
}

/// With [`standing_configs`] digests: no entry shows their changes, so they are listed until a
/// baseline or the normal state records them.
fn look_at(project: &Path) -> Snapshot {
    let mut look = snapshot(project);
    for config in standing_configs(&Checkout::new(project), &look) {
        let digest = config_digest(project, &look, &config);
        look.accepted.insert(config, digest);
    }
    look
}

fn place_of(snap: &Snapshot, project: &Path, key: &str) -> PathBuf {
    match key.strip_prefix("include:") {
        Some(included) => key_path(project, included),
        None => snap.path_of(project, key),
    }
}

fn git_relevant(base: Option<&Snapshot>, look: &Snapshot, project: &Path) -> Vec<Found> {
    let mut all = found(base, look, project);
    all.retain(|found| found.finding.is_git_relevant());
    all
}

fn entries(found: &[Found]) -> BTreeSet<String> {
    found.iter().map(|found| found.entry.clone()).collect()
}

/// Also removes it when `from` lacks it.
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
            // A linked config's target has no change of its own when `to` never recorded it.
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

struct Record {
    path: PathBuf,
    /// The runs with an [`UNLISTED_FILE`], by id.
    unlisted: BTreeSet<String>,
    _lock: RunLock,
}

impl Record {
    fn folder(driver_root: &Path, project: &Path) -> PathBuf {
        driver_root.join(hash8(project))
    }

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
            unlisted: unlisted_in(&folder)?,
            path: folder.join(RECORD_FILE),
            _lock: held,
        })
    }

    /// What replaces a record that cannot be used: nothing is known, and the unlisted runs
    /// were not compared.
    fn known_anew(&self) -> Known {
        Known {
            runs: self.unlisted.clone(),
            ..Known::nothing()
        }
    }

    /// Errors when no file can be made beside the record: a launch could not have written it
    /// either.
    fn can_be_written(&self) -> io::Result<()> {
        let folder = self.path.parent().unwrap_or(Path::new("."));
        tempfile::NamedTempFile::new_in(folder)
            .map(drop)
            .map_err(|e| io::Error::other(format!("{}: {e}", folder.display())))
    }

    fn load(&self) -> Loaded {
        load_from(&self.path, &self.unlisted)
    }

    /// Replaces the whole record; no run is unlisted after that ([`Record::known_anew`]).
    fn save(&self, known: &Known) -> io::Result<()> {
        let named =
            |path: &Path, e: io::Error| io::Error::other(format!("{}: {e}", path.display()));
        let folder = self.path.parent().unwrap_or(Path::new("."));
        let written = written_in(folder, known).map_err(|e| named(&self.path, e))?;
        written
            .persist(&self.path)
            .map_err(|e| named(&self.path, e.error))?;
        for run in &self.unlisted {
            let note = folder.join(run).join(UNLISTED_FILE);
            fs::remove_file(&note).map_err(|e| named(&note, e))?;
        }
        Ok(())
    }
}

/// The record at `path`, which the runs in `unlisted` are not in.
fn load_from(path: &Path, unlisted: &BTreeSet<String>) -> Loaded {
    if !unlisted.is_empty() {
        let runs: Vec<&str> = unlisted.iter().map(String::as_str).collect();
        return Loaded::Unusable(format!(
            "{}: it could not be written when these runs were launched: {}",
            path.display(),
            runs.join(", ")
        ));
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Loaded::Missing,
        Err(e) => return Loaded::Unusable(format!("{}: {e}", path.display())),
    };
    match serde_json::from_slice::<Known>(&bytes) {
        Ok(mut known)
            if known.version == Known::VERSION && known.normal.version == Snapshot::VERSION =>
        {
            known.normal = known.normal.named_by_place(&mut known.open);
            Loaded::Usable(Box::new(known))
        }
        Ok(_) => Loaded::Unusable(format!("{}: unknown version", path.display())),
        Err(e) => Loaded::Unusable(format!("{}: {e}", path.display())),
    }
}

/// Lock-free: the record is replaced as a whole.
fn load_unlocked(driver_root: &Path, project: &Path) -> Loaded {
    let folder = Record::folder(driver_root, project);
    match unlisted_in(&folder) {
        Ok(unlisted) => load_from(&folder.join(RECORD_FILE), &unlisted),
        Err(e) if e.kind() == ErrorKind::NotFound => Loaded::Missing,
        Err(e) => Loaded::Unusable(format!("{}: {e}", folder.display())),
    }
}

/// None when it is not there.
fn folders_in(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            folders.push(entry.path());
        }
    }
    Ok(folders)
}

/// Errors when its state cannot be read.
fn was_launched(run_dir: &Path) -> io::Result<bool> {
    let bytes = match read_run_file_capped(&run_dir.join(STATE_FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let state: RunState = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    Ok(state.connections.iter().any(|c| c.role == "launcher"))
}

/// What cannot be read counts as one.
fn had_runs(driver_root: &Path, project: &Path) -> bool {
    let has_none = |folder: &Path, is_one: fn(&Path) -> io::Result<bool>| {
        folders_in(folder).is_ok_and(|runs| runs.iter().all(|run| matches!(is_one(run), Ok(false))))
    };
    let has_a_baseline =
        |state_dir: &Path| match fs::symlink_metadata(state_dir.join(BASELINE_FILE)) {
            Ok(_) => Ok(true),
            Err(e) if is_absence(&e) => Ok(false),
            Err(e) => Err(e),
        };
    !(has_none(&project.join(DRIVERS_REL), was_launched)
        && has_none(&Record::folder(driver_root, project), has_a_baseline))
}

/// The `leads` that were there before every run of the project: each run that was launched has a
/// baseline, and each baseline shows them ([`proved`]).
fn proved_by_baselines(driver_root: &Path, project: &Path, leads: &Leads) -> Leads {
    let baselines = || {
        let mut snapshots = Vec::new();
        for state_dir in folders_in(&Record::folder(driver_root, project))? {
            if fs::symlink_metadata(state_dir.join(BASELINE_FILE)).is_ok() {
                let unusable = || io::Error::other("a baseline cannot be used");
                snapshots.push(load_baseline(&state_dir)?.ok_or_else(unusable)?);
            }
        }
        for run_dir in folders_in(&project.join(DRIVERS_REL))? {
            let id = run_dir.file_name().unwrap_or_default().to_string_lossy();
            let baseline = run_state_dir_in(driver_root, project, &id).join(BASELINE_FILE);
            if was_launched(&run_dir)? && fs::symlink_metadata(baseline).is_err() {
                return Err(io::Error::other("a run has no baseline"));
            }
        }
        Ok(snapshots)
    };
    let snapshots = baselines().unwrap_or_default();
    proved(project, leads, &snapshots, &BTreeSet::new())
}

/// Owner's without a record: unchanged in all `snapshots` (at least one) and not `open`, or naming
/// an outside git directory that leads back.
fn proved(project: &Path, leads: &Leads, snapshots: &[Snapshot], open: &BTreeSet<String>) -> Leads {
    let that_come_back = leads_that_come_back(project);
    let names = RecordedNames::new(project);
    let was_there = |lead: &Lead| {
        let key = names.key_of(&lead.entry);
        let now = entry_of(&key_path(project, &lead.entry));
        matches!(now, Entry::File(_) | Entry::Symlink(_))
            && !open.contains(&key)
            && !snapshots.is_empty()
            && snapshots.iter().all(|snap| snap.entry(&key) == Some(&now))
    };
    let is_proved = |lead: &&Lead| that_come_back.contains(lead) || was_there(lead);
    leads.iter().filter(is_proved).cloned().collect()
}

/// Projects with a record whose runs could write in `project`'s git data ([`folders_leading_to`]).
/// A folder without a record counts as the owner's. Reads only.
pub(crate) fn around(driver_root: &Path, project: &Path) -> Vec<PathBuf> {
    let has_a_record = |folder: &PathBuf| {
        let of_folder = Record::folder(driver_root, folder);
        match fs::symlink_metadata(of_folder.join(RECORD_FILE)) {
            Err(e) if is_absence(&e) => match unlisted_in(&of_folder) {
                Ok(unlisted) => !unlisted.is_empty(),
                Err(e) => !is_absence(&e),
            },
            // One that cannot be looked at is there.
            Ok(_) | Err(_) => true,
        }
    };
    let folders = folders_leading_to(project).into_iter();
    folders.filter(has_a_record).collect()
}

/// [`accepted_beside_own_runs`] minus what surrounding projects' records refuse ([`refused_by`]);
/// with any `around`, each lead is named. Reads only.
pub(crate) fn accepted_in(driver_root: &Path, project: &Path, around: &[PathBuf]) -> Accepted {
    let of_own_runs = accepted_beside_own_runs(driver_root, project);
    if around.is_empty() {
        return of_own_runs;
    }
    let leads = || {
        let mut leads = leads_with(project, Whose::Project, around)?;
        if let Accepted::Only(accepted) = &of_own_runs {
            let own = leads_of(project, Whose::Project)?;
            leads.retain(|lead| accepted.contains(lead) || !own.contains(lead));
        }
        Ok::<Leads, String>(leads)
    };
    // The check meets the same error and says it.
    let mut accepted = leads().unwrap_or_default();
    for folder in around {
        for refused in refused_by(driver_root, folder, project, &accepted) {
            accepted.remove(&refused);
        }
    }
    Accepted::Only(accepted)
}

/// The `leads` a run of the surrounding project in `folder` may have left: remembered
/// ([`Known::left`]), or not in its normal state and not provably the owner's. git's worktree and
/// submodule pointers pass; what no look records is refused.
fn refused_by(driver_root: &Path, folder: &Path, project: &Path, leads: &Leads) -> Leads {
    let in_folder = |lead: &Lead| {
        let entry = key_path(project, &lead.entry);
        let entry = path_key(entry.strip_prefix(folder).ok()?);
        let there = Lead {
            entry,
            ..lead.clone()
        };
        Some((there, lead.clone()))
    };
    let mut asked: BTreeMap<Lead, Lead> = leads.iter().filter_map(in_folder).collect();
    if asked.is_empty() {
        return Leads::new();
    }
    let (known, was_read) = match load_unlocked(driver_root, folder) {
        Loaded::Missing => (Known::nothing(), WasRead::Missing),
        Loaded::Unusable(_) => (Known::nothing(), WasRead::Unusable),
        Loaded::Usable(known) => (*known, WasRead::Usable),
    };
    let own = known.own.clone().unwrap_or_else(|| {
        let leads = leads_of(folder, Whose::Project).unwrap_or_default();
        known.first_own(driver_root, folder, &leads, was_read)
    });
    let names = RecordedNames::new(folder);
    let look = OnceCell::new();
    let is_a_finding = |key: &str| {
        let (look, findings) = look.get_or_init(|| {
            let look = look_at(folder);
            let findings = entries(&git_relevant(Some(&known.normal), &look, folder));
            (look, findings)
        });
        findings.contains(key) || known.cannot_see(key, look)
    };
    let is_known_to_be_whole = known.runs.is_empty() && was_read == WasRead::Usable;
    let is_suspect = |lead: &Lead| {
        let key = names.key_of(&lead.entry);
        let now = entry_of(&key_path(folder, &lead.entry));
        known.left.get(&key) == Some(&now)
            || (known.normal.entry(&key) != Some(&now)
                && (known.open.contains(&key)
                    || ((!is_known_to_be_whole || known.was_hidden(&key)) && is_a_finding(&key))))
    };
    let mut refused = Leads::new();
    let mut suspects = Leads::new();
    asked.retain(|there, lead| {
        if own.accepted.contains(there) {
            return false;
        }
        if own.is_left(folder, there) || !is_recorded(folder, &names.key_of(&there.entry)) {
            refused.insert(lead.clone());
        } else if is_suspect(there) {
            suspects.insert(there.clone());
            return true;
        }
        false
    });
    if !suspects.is_empty() {
        let of_the_owner = proved_by_baselines(driver_root, folder, &suspects);
        asked.retain(|there, _| !of_the_owner.contains(there));
        refused.extend(asked.into_values());
    }
    refused
}

/// While a run is listed, only what was accepted before it; otherwise all but what runs left.
/// Unproved means less accepted.
fn accepted_beside_own_runs(driver_root: &Path, project: &Path) -> Accepted {
    let (known, was_read) = match load_unlocked(driver_root, project) {
        Loaded::Missing if !had_runs(driver_root, project) => return Accepted::Everything,
        Loaded::Missing => (Known::nothing(), WasRead::Missing),
        Loaded::Unusable(_) => (Known::nothing(), WasRead::Unusable),
        Loaded::Usable(known) => (*known, WasRead::Usable),
    };
    let accepted = match (&known.own, known.runs.is_empty()) {
        (Some(own), false) => own.accepted.clone(),
        (own, _) => match leads_of(project, Whose::Project) {
            Ok(leads) => match own {
                Some(own) => own.of_the_owner(project, &leads),
                None => {
                    known
                        .first_own(driver_root, project, &leads, was_read)
                        .accepted
                }
            },
            // The check meets the same error and says it.
            Err(_) => Leads::new(),
        },
    };
    Accepted::Only(accepted)
}

/// Lock in the run's state folder, which no sandboxed driver sees (the one in the project can be
/// moved away); the kernel frees it when the launcher ends.
pub(crate) fn hold_at_work(
    driver_root: &Path,
    project: &Path,
    run_id: &str,
) -> Result<RunLock, LockError> {
    let state_dir = run_state_dir_in(driver_root, project, run_id);
    fs::create_dir_all(&state_dir).map_err(|e| LockError::Unavailable {
        detail: format!("could not create {}: {e}", state_dir.display()),
    })?;
    acquire_at_with_retry(
        &run_lock_path(&state_dir),
        run_id,
        std::process::id(),
        ACQUIRE_RETRY_BUDGET,
    )
}

/// True also when one of its two locks cannot be probed.
fn has_a_launcher(driver_root: &Path, project: &Path, id: &str) -> bool {
    let run_dir = project.join(DRIVERS_REL).join(id);
    let state_dir = run_state_dir_in(driver_root, project, id);
    [run_dir, state_dir].iter().any(|folder| {
        let lock = probe_at(&run_lock_path(folder));
        matches!(lock, LockProbe::Held | LockProbe::Unknown(_))
    })
}

/// Its launcher ended and its drivers' scopes are gone.
fn is_over(driver_root: &Path, project: &Path, id: &str) -> bool {
    let run_dir = project.join(DRIVERS_REL).join(id);
    !has_a_launcher(driver_root, project, id)
        && scope::units_of_driver_run(&run_dir).is_ok_and(|units| scope::gone(&units).is_ok())
}

/// The other driver run that is or may be working in `project` (canonical) or one around it. Reads
/// only.
pub(crate) fn live_beside(
    driver_root: &Path,
    project: &Path,
    except: Option<&str>,
) -> Option<String> {
    let around = || {
        let folders = around(driver_root, project).into_iter();
        folders.filter_map(|folder| {
            let id = live_in(driver_root, &folder, None)?;
            Some(format!("{id} of {}", folder.display()))
        })
    };
    live_in(driver_root, project, except).or_else(|| around().next())
}

/// At work: its launcher is, or it is not compared and not proved over; without a usable record
/// every run folder is asked about.
fn live_in(driver_root: &Path, project: &Path, except: Option<&str>) -> Option<String> {
    let mut ids = BTreeSet::new();
    for folder in [
        project.join(DRIVERS_REL),
        Record::folder(driver_root, project),
    ] {
        let Ok(runs) = folders_in(&folder) else {
            return Some(format!("in {}, which cannot be read", folder.display()));
        };
        let names = runs.iter().filter_map(|run| run.file_name());
        ids.extend(names.map(|name| name.to_string_lossy().into_owned()));
    }
    let is_other = |id: &&String| except != Some(id.as_str());
    let has_a_launcher = |id: &&String| has_a_launcher(driver_root, project, id);
    if let Some(id) = ids.iter().filter(is_other).find(has_a_launcher) {
        return Some(id.clone());
    }
    let to_ask = match load_unlocked(driver_root, project) {
        Loaded::Usable(known) => known.runs,
        Loaded::Missing | Loaded::Unusable(_) => ids,
    };
    let mut others = to_ask.iter().filter(is_other);
    others
        .find(|id| !is_over(driver_root, project, id))
        .cloned()
}

fn unlisted_in(folder: &Path) -> io::Result<BTreeSet<String>> {
    let mut runs = BTreeSet::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let note = entry.path().join(UNLISTED_FILE);
        match fs::symlink_metadata(&note) {
            Ok(_) => {
                runs.insert(entry.file_name().to_string_lossy().into_owned());
            }
            Err(e) if is_absence(&e) => {}
            Err(e) => return Err(io::Error::other(format!("{}: {e}", note.display()))),
        }
    }
    Ok(runs)
}

/// Without a record: the baseline of a run launched before; `None` without one, nothing known when
/// unusable.
fn known_to(state_dir: &Path) -> Option<Known> {
    match load_baseline(state_dir) {
        Ok(Some(baseline)) => Some(Known::new(baseline)),
        Ok(None) | Err(_) => {
            let is_there = fs::symlink_metadata(state_dir.join(BASELINE_FILE)).is_ok();
            is_there.then(Known::nothing)
        }
    }
}

#[derive(Debug)]
pub(crate) struct Begun {
    /// Why the record could not be used or written; no hook of the project is proved then.
    pub unusable: Option<String>,
    /// Without a baseline findings are those of strict mode and the push gives the git in the
    /// checkout no transport.
    pub baseline: io::Result<()>,
}

/// Gives the run a baseline (if none) and lists it as not compared. The caller holds the run's lock
/// and no driver exists; record problems never end a launch ([`UNLISTED_FILE`]).
pub(crate) fn begin(driver_root: &Path, project: &Path, run_id: &str) -> Begun {
    let state_dir = run_state_dir_in(driver_root, project, run_id);
    let (look, listed) = list_run(driver_root, project, run_id, &state_dir);
    let unusable = match listed {
        Ok(unusable) => unusable,
        Err(e) => {
            let noted = fs::create_dir_all(&state_dir)
                .and_then(|()| fs::write(state_dir.join(UNLISTED_FILE), ""));
            Some(match noted {
                Ok(()) => e.to_string(),
                Err(not_noted) => format!("{e}; {UNLISTED_FILE}: {not_noted}"),
            })
        }
    };
    Begun {
        unusable,
        baseline: save_baseline_if_absent(&state_dir, &look).map(|_| ()),
    }
}

/// Returns the look at the checkout even after an error, plus why an existing record was unusable.
fn list_run(
    driver_root: &Path,
    project: &Path,
    run_id: &str,
    state_dir: &Path,
) -> (Snapshot, io::Result<Option<String>>) {
    let record = match Record::lock(driver_root, project, run_id) {
        Ok(record) => record,
        Err(e) => return (look_at(project), Err(e)),
    };
    let (known, after_a_run, unusable, was_read) = match record.load() {
        Loaded::Usable(known) => {
            let after_a_run = !known.runs.is_empty();
            (Some(*known), after_a_run, None, WasRead::Usable)
        }
        Loaded::Unusable(why) => {
            let anew = record.known_anew();
            (Some(anew), true, Some(why), WasRead::Unusable)
        }
        Loaded::Missing => (known_to(state_dir), true, None, WasRead::Missing),
    };
    // Before the look: what a run does until its lock is free is seen by it then.
    let over: Vec<String> = known
        .iter()
        .flat_map(|known| &known.runs)
        .filter(|id| is_over(driver_root, project, id))
        .cloned()
        .collect();
    let look = look_at(project);
    let mut known = match known {
        Some(mut known) => {
            known.advance(&look, project, after_a_run);
            known
        }
        None => Known::new(look.clone()),
    };
    // The launch asks for the git data right after this and says what cannot be read.
    let compared = known.advance_own(driver_root, project, after_a_run, was_read);
    if compared.is_ok() {
        for id in &over {
            known.runs.remove(id);
        }
    }
    known.runs.insert(run_id.to_owned());
    let saved = record.save(&known);
    (look, saved.map(|()| unusable))
}

/// After an error the run stays listed and the next launch compares it.
pub(crate) fn settle(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<()> {
    let record = Record::lock(driver_root, project, run_id)?;
    let (mut known, was_read) = match record.load() {
        Loaded::Usable(known) => (*known, WasRead::Usable),
        Loaded::Unusable(_) => (record.known_anew(), WasRead::Unusable),
        Loaded::Missing => {
            let state_dir = run_state_dir_in(driver_root, project, run_id);
            let known = known_to(&state_dir).unwrap_or_else(Known::nothing);
            (known, WasRead::Missing)
        }
    };
    known.advance(&look_at(project), project, true);
    let compared = known.advance_own(driver_root, project, true, was_read);
    match &compared {
        Ok(()) => known.runs.remove(run_id),
        Err(_) => known.runs.insert(run_id.to_owned()),
    };
    record.save(&known)?;
    compared
}

pub(crate) struct Open {
    look: Snapshot,
    project: PathBuf,
    /// Those of a project around it are whole paths.
    entries: BTreeSet<String>,
    /// The open configs of the projects around it that lie elsewhere there. Only the configs of
    /// the project say whether it reads one.
    configs_around: BTreeSet<PathBuf>,
}

impl Open {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.configs_around.is_empty()
    }

    pub(crate) fn has(&self, path: &Path) -> bool {
        self.places().any(|place| {
            path.starts_with(&place)
                || fs::canonicalize(&place).is_ok_and(|place| path.starts_with(place))
        })
    }

    /// Whether an open entry may decide what the git config of the project says, which git reads
    /// from the files `configs`.
    pub(crate) fn has_a_config(&self, configs: &[PathBuf]) -> bool {
        let is_open = |config: &PathBuf| {
            let mut way = way_to(config).into_iter();
            way.any(|step| self.configs_around.contains(&step))
        };
        let is_config =
            |key: &String| key == SCAN || key.starts_with(STANDING) || key.starts_with("include:");
        let names = [".git", "config", "config.worktree", "commondir", "gitdir"];
        configs.iter().any(is_open)
            || self.entries.iter().any(is_config)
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

/// What runs left unaccepted or uncompared, including surrounding projects' runs in its folders;
/// errors when that is not known. Changes nothing.
pub(crate) fn open_in(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Open> {
    let mut open = open_of_own_runs(driver_root, project, run_id)?;
    let places = places_of(project);
    for folder in around(driver_root, project) {
        let there = open_of_own_runs(driver_root, &folder, run_id)?;
        for entry in &there.entries {
            if entry == SCAN {
                open.entries.insert(entry.clone());
                continue;
            }
            let of_a_config = [STANDING, "include:"]
                .into_iter()
                .find(|prefix| entry.starts_with(prefix));
            let place = match entry.strip_prefix(STANDING) {
                Some(config) => there.look.path_of(&folder, config),
                None => place_of(&there.look, &folder, entry),
            };
            if places.iter().any(|own| place.starts_with(own)) {
                let entry = of_a_config.unwrap_or_default().to_owned() + &path_key(&place);
                open.entries.insert(entry);
            } else if of_a_config.is_some() {
                open.configs_around.insert(place);
            }
        }
    }
    Ok(open)
}

/// Without a record nothing is open.
fn open_of_own_runs(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Open> {
    let nothing = Open {
        look: Snapshot::new(),
        project: project.to_path_buf(),
        entries: BTreeSet::new(),
        configs_around: BTreeSet::new(),
    };
    match fs::symlink_metadata(Record::folder(driver_root, project)) {
        // No driver run of the project was ever launched.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(nothing),
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let record = Record::lock(driver_root, project, run_id)?;
    record.can_be_written()?;
    let mut known = match record.load() {
        Loaded::Usable(known) => *known,
        Loaded::Unusable(why) => return Err(io::Error::other(why)),
        Loaded::Missing => return Ok(nothing),
    };
    let look = look_at(project);
    let after_a_run = !known.runs.is_empty();
    known.advance(&look, project, after_a_run);
    Ok(Open {
        look,
        entries: known.open,
        ..nothing
    })
}

/// The owner accepts what is open and takes the finished run `run_id` off the list. A later change
/// reopens it; the run's baseline stays; leads out of the git data are never accepted. Returns what
/// was accepted.
pub(crate) fn accept(driver_root: &Path, project: &Path, run_id: &str) -> io::Result<Vec<Finding>> {
    let record = Record::lock(driver_root, project, run_id)?;
    let (mut known, after_a_run, was_read) = match record.load() {
        Loaded::Usable(known) => {
            let after_a_run = !known.runs.is_empty();
            (*known, after_a_run, WasRead::Usable)
        }
        Loaded::Unusable(_) => (record.known_anew(), true, WasRead::Unusable),
        // Nothing is open without a record, and the next launch starts from what is there then.
        Loaded::Missing => return Ok(Vec::new()),
    };
    let look = look_at(project);
    known.advance(&look, project, after_a_run);
    // Without the open entries that this look does not reach.
    let mut found = git_relevant(Some(&known.normal), &look, project);
    found.retain(|found| known.open.contains(&found.entry));
    for key in entries(&found) {
        copy_entry(&look, &mut known.normal, &key);
        known.open.remove(&key);
    }
    let compared = known.advance_own(driver_root, project, after_a_run, was_read);
    if compared.is_ok() {
        known.runs.remove(run_id);
    }
    record.save(&known)?;

    let mut findings: Vec<Finding> = found.into_iter().map(|found| found.finding).collect();
    findings.sort();
    findings.dedup();
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::lock::{acquire_at, probe_after_release};
    use crate::launcher::push::planted::{findings, snapshot_with_limit};

    const CONFIG: &str = "[core]\n\tbare = false\n";
    const OTHER_CONFIG: &str = "[core]\n\tbare = false\n[alias]\n\tst = status\n";
    const HOOK: &str = ".git/hooks/post-checkout";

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

        fn state_dir(&self, run: &str) -> PathBuf {
            run_state_dir_in(&self.root(), &self.project, run)
        }

        fn begin(&self, run: &str) -> Begun {
            begin(&self.root(), &self.project, run)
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

        /// The findings of `run` that git could act on now.
        fn listed(&self, run: &str) -> Vec<String> {
            let baseline = load_baseline(&self.state_dir(run)).expect("read");
            let baseline = baseline.expect("baseline");
            git_relevant(Some(&baseline), &snapshot(&self.project), &self.project)
                .iter()
                .map(|found| found.finding.render())
                .collect()
        }

        fn open_now(&self) -> io::Result<Vec<String>> {
            let open = open_in(&self.root(), &self.project, "x")?;
            Ok(open.entries.into_iter().collect())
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

    const ALTERNATES: &str = ".git/objects/info/alternates";

    /// The entries that lead out of the project's git data and are not the owner's.
    fn refused(w: &World) -> Vec<String> {
        let leads = leads_of(&w.project, Whose::Project).expect("readable");
        match accepted_in(&w.root(), &w.project, &[]) {
            Accepted::Everything => Vec::new(),
            Accepted::Only(accepted) => {
                let left = leads.difference(&accepted);
                left.map(|lead| lead.entry.clone()).collect()
            }
        }
    }

    /// Say in the run's state that a driver was launched for it.
    fn was_launched_once(w: &World, run: &str) {
        let connection = serde_json::json!({"conn_id": "c", "role": "launcher"});
        let state = serde_json::json!({"run_id": run, "connections": [connection]});
        w.write(
            &format!("{DRIVERS_REL}/{run}/{STATE_FILE}"),
            &state.to_string(),
        );
    }

    /// What leads out of the git data of the project in the folder `inner`, a path from the
    /// folder of `w`'s project, and is refused.
    fn refused_in(w: &World, inner: &str) -> Vec<String> {
        let inner = fs::canonicalize(w.project.join(inner)).expect("the inner project");
        let around = around(&w.root(), &inner);
        assert_eq!(around, [w.project.as_path()], "the project of `w`");
        let leads = leads_with(&inner, Whose::Project, &around).expect("readable");
        let Accepted::Only(accepted) = accepted_in(&w.root(), &inner, &around) else {
            panic!("everything is accepted");
        };
        let left = leads.difference(&accepted);
        left.map(|lead| lead.entry.clone()).collect()
    }

    /// Lay the folder `at` out as a git directory.
    fn lay_out(w: &World, at: &str) {
        w.write(&format!("{at}/HEAD"), "ref: refs/heads/main\n");
        w.write(&format!("{at}/config"), CONFIG);
        for folder in ["objects/info", "refs/heads"] {
            fs::create_dir_all(w.project.join(at).join(folder)).expect("folder");
        }
    }

    /// What `git worktree add` writes for a worktree of the repository `git_dir` in `folder`,
    /// both paths from the folder of `w`'s project.
    fn add_worktree(w: &World, git_dir: &str, name: &str, folder: &str) {
        let checkout = w.project.join(folder);
        let of_worktree = format!("{git_dir}/worktrees/{name}");
        fs::create_dir_all(&checkout).expect("folder");
        let checkout = fs::canonicalize(checkout).expect("folder").join(".git");
        w.write(&format!("{of_worktree}/HEAD"), "ref: refs/heads/x\n");
        w.write(&format!("{of_worktree}/commondir"), "../..\n");
        let names = format!("{}\n", checkout.display());
        w.write(&format!("{of_worktree}/gitdir"), &names);
        let git_dir = w.project.join(of_worktree);
        fs::write(checkout, format!("gitdir: {}\n", git_dir.display())).expect("write");
    }

    fn link(w: &World, to: &str, at: &str) {
        std::os::unix::fs::symlink(to, w.project.join(at)).expect("link");
    }

    /// What is open in the project in the folder `inner` of `w`'s project.
    fn open_inside(w: &World, inner: &str) -> io::Result<Open> {
        let inner = fs::canonicalize(w.project.join(inner)).expect("the inner project");
        open_in(&w.root(), &inner, "x")
    }

    #[test]
    fn what_a_run_left_open_in_a_project_inside_is_open_there() {
        let w = with_an_inner_one();
        add_worktree(&w, ".git", "x", "trees/x");
        let hook = "nested/.git/hooks/post-merge";
        w.run("r1", |w| {
            w.write(hook, "x");
            w.write(HOOK, "x");
            w.write("elsewhere/.git/config", CONFIG);
        });
        let place = |rel: &str| w.project.join(rel);
        let nested = open_inside(&w, "nested").expect("open");
        assert_eq!(nested.entries, [path_key(&place(hook))].into());
        assert!(nested.has(&place(hook)) && !nested.has(&place(HOOK)));
        assert!(!nested.has_a_config(&[place("nested/.git/config")]));
        let worktree = open_inside(&w, "trees/x").expect("open");
        assert_eq!(worktree.entries, [path_key(&place(HOOK))].into());
        assert!(worktree.has(&place(HOOK)));
        let of_nested = Record::folder(&w.root(), &place("nested"));
        assert!(!of_nested.exists(), "it changes nothing");

        w.run("r2", |w| w.write("nested/.git/config", OTHER_CONFIG));
        assert!(open_inside(&w, "nested").expect("open").has_a_config(&[]));
        assert!(!open_inside(&w, "trees/x").expect("open").has_a_config(&[]));
        w.accept("r2");
        assert!(open_inside(&w, "nested").expect("open").is_empty());
    }

    #[test]
    fn a_config_a_run_left_open_counts_inside_only_where_it_is_read() {
        let w = with_an_inner_one();
        w.write("shared.cfg", CONFIG);
        w.write(
            ".git/config",
            &format!("{CONFIG}[include]\n\tpath = ../shared.cfg\n"),
        );
        w.run("r1", |w| w.write("shared.cfg", OTHER_CONFIG));
        assert_eq!(w.open(), ["include:shared.cfg"]);
        let open = open_inside(&w, "nested").expect("open");
        assert!(!open.is_empty());
        let own = w.project.join("nested/.git/config");
        assert!(!open.has_a_config(std::slice::from_ref(&own)));
        let read = w.project.join("nested/../shared.cfg");
        assert!(open.has_a_config(&[own, read]));
    }

    #[test]
    fn what_is_open_inside_is_not_known_without_the_record_around() {
        let w = with_an_inner_one();
        w.run("r1", |_| {});
        assert!(open_inside(&w, "nested").expect("open").is_empty());
        fs::write(w.record(), "{").expect("a record that cannot be used");
        assert!(open_inside(&w, "nested").is_err());
    }

    const INNER_ALTERNATES: &str = "nested/.git/objects/info/alternates";

    /// [`World`] with a repository in `nested`.
    fn with_an_inner_one() -> World {
        let w = World::new();
        lay_out(&w, "nested/.git");
        w
    }

    #[test]
    fn a_lead_a_run_leaves_in_a_repository_inside_stays_refused_until_it_is_gone() {
        let w = with_an_inner_one();
        w.begin("r1");
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
        w.write(INNER_ALTERNATES, "/x\n");
        assert_eq!(refused_in(&w, "nested"), [ALTERNATES], "while it is open");
        w.settle("r1");
        assert_eq!(refused_in(&w, "nested"), [ALTERNATES]);
        assert!(!w.accept("r1").is_empty());
        assert_eq!(w.open(), [""; 0]);
        assert_eq!(refused_in(&w, "nested"), [ALTERNATES], "after the flag");
        w.run("r2", |_| {});
        w.accept("r2");
        assert_eq!(refused_in(&w, "nested"), [ALTERNATES], "after another run");
        w.remove(INNER_ALTERNATES);
        w.run("r3", |_| {});
        // Then it is the owner's.
        w.write(INNER_ALTERNATES, "/x\n");
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
        w.run("r4", |_| {});
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
    }

    #[test]
    fn without_a_usable_record_the_baselines_say_what_a_repository_inside_had() {
        let w = with_an_inner_one();
        w.write(INNER_ALTERNATES, "/x\n");
        let left = ".git/refs/heads/x";
        w.run("r1", |w| link(w, "/x", &format!("nested/{left}")));
        fs::write(w.record(), "{").expect("a record that cannot be used");
        assert_eq!(refused_in(&w, "nested"), [left]);
        assert!(w.begin("r2").unusable.is_some());
        assert_eq!(refused_in(&w, "nested"), [left], "a new record");
        w.settle("r2");
        assert_eq!(refused_in(&w, "nested"), [left]);
        w.accept("r2");
        assert_eq!(refused_in(&w, "nested"), [left]);
    }

    #[test]
    fn worktrees_made_while_a_run_is_open_are_ordinary() {
        for is_usable in [true, false] {
            let w = World::new();
            w.begin("r1");
            if !is_usable {
                fs::write(w.record(), "{").expect("a record that cannot be used");
            }
            add_worktree(&w, ".git", "in", "trees/in");
            add_worktree(&w, ".git", "beside", "../beside");
            let is_silent = |when: &str| {
                for worktree in ["trees/in", "../beside"] {
                    assert_eq!(refused_in(&w, worktree), [""; 0], "{when}: {worktree}");
                }
            };
            is_silent("while it is open");
            w.settle("r1");
            is_silent("after it");
            // Below what a record made anew has open.
            add_worktree(&w, ".git", "later", "trees/later");
            assert_eq!(refused_in(&w, "trees/later"), [""; 0]);
        }
    }

    #[test]
    fn a_worktree_of_a_repository_that_a_run_made_is_ordinary() {
        let w = World::new();
        w.run("r1", |w| lay_out(w, "new/.git"));
        assert!(w.open().contains(&"new/.git".to_owned()));
        add_worktree(&w, "new/.git", "x", "trees/x");
        assert_eq!(refused_in(&w, "trees/x"), [""; 0]);
        // Nobody can say whether what is new in it was there before.
        w.write("new/.git/objects/info/alternates", "/x\n");
        assert_eq!(refused_in(&w, "new"), [ALTERNATES]);
        w.accept("r1");
        assert_eq!(refused_in(&w, "new"), [""; 0]);
    }

    #[test]
    fn what_a_walk_that_a_run_cut_short_does_not_show_is_not_known() {
        let w = with_an_inner_one();
        let mut known = Known::new(snapshot(&w.project));
        for n in 0..50 {
            w.write(&format!("a/f{n}"), "");
        }
        w.write(INNER_ALTERNATES, "/x\n");
        let cut = snapshot_with_limit(&w.project, 20);
        assert!(!known.cannot_see(INNER_ALTERNATES, &cut), "as at launch");
        known.advance(&cut, &w.project, true);
        assert!(known.cannot_see(INNER_ALTERNATES, &cut));
        let whole = snapshot(&w.project);
        assert!(!known.cannot_see(INNER_ALTERNATES, &whole));
    }

    #[test]
    fn a_git_directory_moved_to_the_submodules_of_the_project_is_ordinary() {
        let w = with_an_inner_one();
        w.begin("r1");
        fs::create_dir(w.project.join(".git/modules")).expect("folder");
        let own = w.project.join(".git/modules/nested");
        fs::rename(w.project.join("nested/.git"), own).expect("move");
        w.write("nested/.git", "gitdir: ../.git/modules/nested\n");
        let config = |to: &str| format!("{CONFIG}\tworktree = {to}\n");
        w.write(".git/modules/nested/config", &config("../../../nested"));
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
        w.settle("r1");
        assert_eq!(refused_in(&w, "nested"), [""; 0]);

        let w = with_an_inner_one();
        w.run("r1", |w| {
            lay_out(w, "store/x");
            fs::remove_dir_all(w.project.join("nested/.git")).expect("remove");
            w.write("nested/.git", "gitdir: ../store/x\n");
        });
        assert_eq!(refused_in(&w, "nested"), [".git"], "any other pointer");
    }

    #[test]
    fn a_link_on_the_way_through_the_project_around_is_asked_about() {
        let w = World::new();
        lay_out(&w, "store/x");
        w.write("nested/.git", "gitdir: ../store/x\n");
        w.run("r1", |_| {});
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
        w.run("r2", |w| {
            fs::rename(w.project.join("store"), w.project.join("../kept")).expect("move");
            link(w, "../kept", "store");
        });
        let store = path_key(&w.project.join("store"));
        assert_eq!(refused_in(&w, "nested"), [store]);
    }

    #[test]
    fn a_repository_that_takes_objects_from_the_project_around_it_asks_about_these() {
        let w = with_an_inner_one();
        fs::create_dir_all(w.project.join(".git/objects/info")).expect("folder");
        w.write(INNER_ALTERNATES, "../../../.git/objects\n");
        w.run("r1", |_| {});
        assert_eq!(refused_in(&w, "nested"), [""; 0]);
        w.run("r2", |w| w.write(ALTERNATES, "/x\n"));
        let theirs = path_key(&w.project.join(ALTERNATES));
        assert_eq!(refused_in(&w, "nested"), [theirs]);
        w.accept("r2");
        assert_eq!(refused(&w), [ALTERNATES]);
        assert_eq!(refused_in(&w, "nested").len(), 1);
    }

    #[test]
    fn a_folder_without_a_record_is_no_project_around() {
        let w = with_an_inner_one();
        w.write(INNER_ALTERNATES, "/x\n");
        let nested = w.project.join("nested");
        assert_eq!(around(&w.root(), &nested), [""; 0].map(PathBuf::from));
        let accepted = accepted_in(&w.root(), &nested, &[]);
        assert_eq!(accepted, Accepted::Everything);
        assert_eq!(live_beside(&w.root(), &nested, None), None);
        assert!(!w.root().exists(), "a reader creates nothing");
        // Runs of the inner project are none of the project around it.
        begin(&w.root(), &nested, "n1");
        assert_eq!(around(&w.root(), &nested), [""; 0].map(PathBuf::from));
        // A launch that could not write the record left a note.
        fs::create_dir_all(w.state_dir("r1")).expect("state folder");
        assert_eq!(around(&w.root(), &nested), [""; 0].map(PathBuf::from));
        fs::write(w.state_dir("r1").join(UNLISTED_FILE), "").expect("note");
        assert_eq!(around(&w.root(), &nested), [w.project.as_path()]);
    }

    #[test]
    fn a_run_of_the_project_around_counts_as_live() {
        let w = with_an_inner_one();
        let nested = w.project.join("nested");
        w.begin("r1");
        let lock = w.hold("r1");
        let named = format!("r1 of {}", w.project.display());
        // The id is another run's there.
        for except in [None, Some("r1")] {
            let live = live_beside(&w.root(), &nested, except);
            assert_eq!(live.as_deref(), Some(named.as_str()));
        }
        drop(lock);
        assert_eq!(live_beside(&w.root(), &nested, None), None);
    }

    #[test]
    fn a_run_that_moved_its_folder_away_is_at_work_while_its_launcher_is() {
        let w = with_an_inner_one();
        let nested = w.project.join("nested");
        let at_work = hold_at_work(&w.root(), &w.project, "r1").expect("lock");
        w.begin("r1");
        assert!(!w.project.join(DRIVERS_REL).exists());
        let beside = |project: &Path, except| live_beside(&w.root(), project, except);
        assert_eq!(beside(&w.project, None).as_deref(), Some("r1"));
        let named = format!("r1 of {}", w.project.display());
        assert_eq!(beside(&nested, None), Some(named));
        assert_eq!(beside(&w.project, Some("r1")), None);

        w.begin("r2");
        assert!(w.known().runs.contains("r1"), "it was not compared");
        // Without a record every run is asked about.
        fs::remove_file(w.record()).expect("remove");
        assert_eq!(beside(&w.project, Some("r2")).as_deref(), Some("r1"));

        drop(at_work);
        let lock = run_lock_path(&w.state_dir("r1"));
        assert_eq!(probe_after_release(&lock), LockProbe::Free);
        assert_eq!(
            beside(&w.project, None),
            None,
            "the folder of a run may be gone"
        );
        assert_eq!(beside(&nested, None), None);

        fs::remove_file(&lock).expect("remove");
        fs::create_dir(&lock).expect("folder");
        assert_eq!(beside(&w.project, None).as_deref(), Some("r1"), "not known");
    }

    #[test]
    fn a_project_without_runs_may_have_everything() {
        let w = World::new();
        w.write(ALTERNATES, "/x\n");
        assert_eq!(
            accepted_in(&w.root(), &w.project, &[]),
            Accepted::Everything
        );
        assert!(!w.root().exists(), "a reader creates nothing");
        w.begin("r1");
        assert_eq!(refused(&w), [""; 0]);
        w.settle("r1");
        assert_eq!(refused(&w), [""; 0]);
    }

    #[test]
    fn a_lead_a_run_leaves_stays_refused_until_it_is_gone() {
        let w = World::new();
        w.begin("r1");
        w.write(ALTERNATES, "/x\n");
        assert_eq!(refused(&w), [ALTERNATES], "while the run is on the list");
        w.settle("r1");
        w.accept("r1");
        w.run("r2", |_| {});
        w.begin("r3");
        assert_eq!(refused(&w), [ALTERNATES]);
        w.settle("r3");
        assert_eq!(refused(&w), [ALTERNATES]);
        w.remove(ALTERNATES);
        w.run("r4", |_| {});
        // Then it is the owner's.
        w.write(ALTERNATES, "/x\n");
        assert_eq!(refused(&w), [""; 0]);
        w.run("r5", |_| {});
        assert_eq!(refused(&w), [""; 0]);
    }

    #[test]
    fn a_lead_of_a_run_that_was_not_compared_is_not_the_owner_s() {
        let w = World::new();
        w.begin("killed");
        w.write(ALTERNATES, "/x\n");
        assert_eq!(refused(&w), [ALTERNATES]);
        w.run("r2", |_| {});
        assert_eq!(refused(&w), [ALTERNATES]);
    }

    #[test]
    fn a_run_s_link_is_refused_also_when_it_leads_to_another_place_later() {
        let w = World::new();
        let folder = w.project.join("docs");
        w.write("a/x", "");
        w.write("b/x", "");
        std::os::unix::fs::symlink("a", &folder).expect("link");
        let entry = ".git/refs/heads/x";
        w.run("r1", |w| {
            fs::create_dir_all(w.project.join(".git/refs/heads")).expect("folder");
            std::os::unix::fs::symlink("../../../docs/x", w.project.join(entry)).expect("link");
        });
        assert_eq!(refused(&w), [entry]);
        fs::remove_file(&folder).expect("remove");
        assert_eq!(refused(&w), [entry], "it leads nowhere");
        std::os::unix::fs::symlink("b", &folder).expect("link");
        assert_eq!(refused(&w), [entry]);
        w.run("r2", |_| {});
        assert_eq!(refused(&w), [entry]);
    }

    #[test]
    fn git_data_that_cannot_be_read_keeps_the_run_on_the_list() {
        let w = World::new();
        w.begin("r1");
        fs::create_dir(w.project.join(".git/commondir")).expect("folder");
        assert!(settle(&w.root(), &w.project, "r1").is_err());
        assert!(w.known().runs.contains("r1"));
    }

    #[test]
    fn a_run_nobody_can_say_is_over_stays_on_the_list_and_counts_as_live() {
        let w = World::new();
        let beside = |run: Option<&str>| live_beside(&w.root(), &w.project, run);
        assert_eq!(beside(None), None);
        w.begin("r1");
        assert_eq!(beside(Some("r1")), None, "a run is not beside itself");
        assert_eq!(
            beside(None),
            None,
            "its launcher is gone, and it had no scope"
        );
        let lock = w.hold("r1");
        assert_eq!(beside(None).as_deref(), Some("r1"));
        drop(lock);

        let state = format!("{DRIVERS_REL}/r1/{STATE_FILE}");
        w.write(&state, "{");
        w.begin("r2");
        assert!(w.known().runs.contains("r1"), "nobody knows its scopes");
        assert_eq!(beside(Some("r2")).as_deref(), Some("r1"));
        // Without a record every run is asked about.
        fs::remove_file(w.record()).expect("remove");
        assert_eq!(beside(Some("r2")).as_deref(), Some("r1"));
        w.remove(&state);
        assert_eq!(beside(Some("r2")), None);
    }

    #[test]
    fn without_a_record_of_leads_only_what_a_baseline_shows_is_the_owner_s() {
        let w = World::new();
        w.write(ALTERNATES, "/x\n");
        was_launched_once(&w, "r1");
        w.write("other/x", "");
        w.run("r1", |w| w.write(".git/commondir", "../other\n"));
        let forget = |w: &World| {
            let mut known = w.known();
            known.own = None;
            fs::write(w.record(), serde_json::to_vec(&known).expect("json")).expect("write");
        };
        forget(&w);
        assert_eq!(refused(&w), [".git/commondir"]);
        fs::write(w.record(), "{").expect("a record that cannot be used");
        assert_eq!(refused(&w), [".git/commondir"]);
        fs::remove_file(w.record()).expect("remove");
        assert_eq!(refused(&w), [".git/commondir"]);
        fs::remove_file(w.state_dir("r1").join(BASELINE_FILE)).expect("remove");
        assert_eq!(refused(&w), [".git/commondir", ALTERNATES]);
    }

    #[test]
    fn what_a_run_left_is_listed_by_that_run_only_and_stays_open() {
        let w = World::new();
        w.run("r1", |w| w.write(HOOK, "x"));
        assert_eq!(w.listed("r1"), [format!("created {HOOK}")]);
        assert_eq!(w.open(), [HOOK]);
        for run in ["r2", "r3"] {
            w.begin(run);
            assert_eq!(w.listed(run), [""; 0], "{run}");
            w.settle(run);
            assert_eq!(w.open(), [HOOK], "{run}");
            assert_eq!(w.open_now().expect("open"), [HOOK], "{run}");
        }
    }

    #[test]
    fn an_accepted_entry_is_open_again_when_a_run_changes_it() {
        let w = World::new();
        w.run("r1", |w| w.write(HOOK, "x"));
        let left = [format!("created {HOOK}")];
        assert_eq!(w.accept("r1"), left);
        assert_eq!(w.open(), [""; 0]);
        assert_eq!(w.listed("r1"), left, "the run still lists what it left");
        assert_eq!(w.accept("r1"), [""; 0]);
        w.run("r2", |w| w.write(HOOK, "y"));
        assert_eq!(w.listed("r2"), [format!("changed {HOOK}")]);
        assert_eq!(w.open(), [HOOK]);
        // As it was accepted.
        w.write(HOOK, "x");
        w.begin("r3");
        assert_eq!(w.open(), [""; 0]);
    }

    #[test]
    fn what_changes_while_no_run_is_open_is_normal() {
        let w = World::new();
        w.run("r1", |_| {});
        w.write(HOOK, "x");
        w.write(".git/config", OTHER_CONFIG);
        w.begin("r2");
        assert_eq!(w.open(), [""; 0]);
        assert_eq!(w.listed("r2"), [""; 0]);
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
        w.begin("r2");
        assert_eq!(w.open(), [".git/config"]);
        w.write(".git/config", CONFIG);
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
        let listed = w.listed("r1");
        assert!(listed.contains(&format!("created {HOOK}")), "{listed:?}");
        assert!(
            listed.contains(&"changed .git/config".to_owned()),
            "{listed:?}"
        );
        assert_eq!(w.open(), [HOOK]);
    }

    #[test]
    fn a_run_that_was_not_compared_is_compared_at_the_next_launch() {
        let w = World::new();
        w.begin("r1");
        w.write(HOOK, "x");
        w.begin("r2");
        assert_eq!(w.open(), [HOOK]);
        assert_eq!(w.listed("r2"), [""; 0]);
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
        // The record and the baseline of a version that does not look at every folder.
        let older = |snap: &mut Snapshot| {
            snap.every_folder = false;
            let is_new = |key: &str| key.starts_with("tests/") || key.starts_with("target/");
            snap.git_entries.retain(|key, _| !is_new(key));
            snap.git_dirs.retain(|key, _| !is_new(key));
        };
        let mut known = w.known();
        older(&mut known.normal);
        fs::write(w.record(), serde_json::to_vec(&known).expect("json")).expect("record");
        let baseline = serde_json::to_vec(&known.normal).expect("json");
        fs::write(w.state_dir("r1").join(BASELINE_FILE), baseline).expect("baseline");

        let keys = ["target/y/config", "tests/x.git/config"]
            .map(|config| format!("git-config-key:alias.st {config}"));
        assert_eq!(w.listed("r1"), keys);
        w.settle("r1");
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
        assert_eq!(w.open(), [""; 0]);
        let hook = "tests/x.git/hooks/post-receive";
        w.run("r2", |w| w.write(hook, "x"));
        assert_eq!(w.listed("r2"), [format!("created {hook}")]);
        assert_eq!(w.open(), [hook]);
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
            assert!(w.open_now().is_err(), "{what}");
            let begun = w.begin("r2");
            assert!(begun.unusable.is_some(), "{what}");
            assert_eq!(w.listed("r2"), [""; 0], "{what}");
            w.settle("r2");
            assert_eq!(w.open(), [".git", ".git/config", HOOK], "{what}");
            let accepted = w.accept("r2");
            for line in ["created .git/config".to_owned(), format!("created {HOOK}")] {
                assert!(accepted.contains(&line), "{what}: {accepted:?}");
            }
            assert!(w.begin("r3").unusable.is_none(), "{what}");
            assert_eq!(w.open(), [""; 0], "{what}");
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
        w.begin("r1");
        assert_eq!(w.open(), [HOOK], "at a relaunch too");
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    /// Whether files can be made in `folder` all the same, as the superuser can.
    fn takes_files(folder: &Path) -> bool {
        tempfile::NamedTempFile::new_in(folder).is_ok()
    }

    #[test]
    fn without_a_record_that_can_be_written_nothing_is_proved() {
        type Step = fn(&Path);
        let folder_at_the_record: Step =
            |folder| fs::create_dir_all(folder.join(RECORD_FILE).join("x")).expect("folder");
        let folder_at_the_lock: Step =
            |folder| fs::create_dir_all(folder.join(LOCK_FILE).join("x")).expect("folder");
        let read_only: Step = |folder| set_mode(folder, 0o500);
        for (what, block, unblock) in [
            (
                "a folder in the place of the record",
                folder_at_the_record,
                (|folder| fs::remove_dir_all(folder.join(RECORD_FILE)).expect("remove")) as Step,
            ),
            (
                "a folder in the place of its lock",
                folder_at_the_lock,
                |folder| fs::remove_dir_all(folder.join(LOCK_FILE)).expect("remove"),
            ),
            (
                "a project folder that takes no files",
                read_only,
                |folder| {
                    set_mode(folder, 0o700);
                },
            ),
        ] {
            let w = World::new();
            w.write(HOOK, "x");
            fs::create_dir_all(w.state_dir("r1")).expect("state folder");
            let folder = Record::folder(&w.root(), &w.project);
            block(&folder);
            if what.contains("no files") && takes_files(&folder) {
                unblock(&folder);
                continue;
            }
            let begun = w.begin("r1");
            assert!(begun.unusable.is_some(), "{what}");
            begun.baseline.expect("a baseline");
            let baseline = load_baseline(&w.state_dir("r1")).expect("read");
            assert_eq!(baseline, Some(look_at(&w.project)), "{what}");
            assert!(w.open_now().is_err(), "{what}");

            unblock(&folder);
            let why = w.open_now().expect_err(what).to_string();
            assert!(why.contains("launched: r1"), "{what}: {why}");
            assert!(w.begin("r2").unusable.is_some(), "{what}");
            assert_eq!(w.open(), [".git", ".git/config", HOOK], "{what}");
            assert_eq!(w.known().runs, ["r2".to_owned()].into(), "{what}");
            assert!(!w.accept("r2").is_empty(), "{what}");
            assert_eq!(w.open_now().expect(what), [""; 0], "{what}");
        }
    }

    #[test]
    fn a_run_that_is_not_in_the_record_is_not_forgotten_while_it_is_live() {
        let w = World::new();
        fs::create_dir_all(w.record().join("x")).expect("a folder in its place");
        let live = w.hold("r1");
        w.begin("r1");
        fs::remove_dir_all(w.record()).expect("remove");
        w.begin("r2");
        assert_eq!(w.known().runs, ["r1".to_owned(), "r2".to_owned()].into());
        w.accept("r2");
        w.write(HOOK, "x");
        assert_eq!(w.open_now().expect("open"), [HOOK]);
        drop(live);
    }

    #[test]
    fn open_in_is_an_error_while_the_folder_cannot_be_written() {
        let w = World::new();
        assert_eq!(w.open_now().expect("no run yet"), [""; 0]);
        let folder = Record::folder(&w.root(), &w.project);
        assert!(!folder.exists(), "it changes nothing");
        w.run("r1", |_| {});
        assert_eq!(w.open_now().expect("a good record"), [""; 0]);
        set_mode(&folder, 0o500);
        let is_checked = !takes_files(&folder);
        let open = w.open_now();
        set_mode(&folder, 0o700);
        assert!(!is_checked || open.is_err(), "{open:?}");
        assert_eq!(w.open_now().expect("as before"), [""; 0]);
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
    fn a_config_git_reads_without_an_entry_is_open_once_a_run_changes_what_it_says() {
        let w = World::new();
        // The folder of the project has the layout of a repository itself.
        fs::create_dir_all(w.project.join("objects")).expect("objects");
        fs::create_dir_all(w.project.join("refs")).expect("refs");
        w.write("HEAD", "ref: refs/heads/main\n");
        w.write("config", OTHER_CONFIG);
        w.run("r1", |_| {});
        assert_eq!(w.listed("r1"), [""; 0]);
        assert_eq!(w.open(), [""; 0]);
        // The owner changes it.
        w.write("config", &OTHER_CONFIG.replace("status", "diff"));
        w.run("r2", |_| {});
        assert_eq!(w.listed("r2"), [""; 0]);
        assert_eq!(w.open(), [""; 0]);

        w.run("r3", |w| {
            w.write("config", &OTHER_CONFIG.replace("status", "log"));
        });
        // The keys once for the entry and once for what git reads whatever has changed.
        let key = "git-config-key:alias.st config";
        assert_eq!(w.listed("r3"), ["changed config", key, key]);
        assert_eq!(w.open(), [format!("{STANDING}config"), "config".to_owned()]);
        assert_eq!(w.accept("r3"), ["changed config", key]);
        assert_eq!(w.open(), [""; 0]);
        w.run("r4", |_| {});
        assert_eq!(w.listed("r4"), [""; 0]);
        assert_eq!(w.open(), [""; 0]);

        // A record that says nothing about it, with every run compared.
        let mut known = w.known();
        known.normal.accepted.clear();
        fs::write(w.record(), serde_json::to_vec(&known).expect("json")).expect("record");
        w.begin("r5");
        assert_eq!(w.open(), [""; 0]);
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
        w.run("r2", |_| {});
        assert_eq!(w.listed("r2"), [""; 0]);
        assert_eq!(w.open(), ["include:shared.cfg"]);
        assert!(!w.accept("r2").is_empty());
        w.begin("r3");
        assert_eq!(w.open(), [""; 0]);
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
        save_baseline_if_absent(&w.state_dir("r1"), &older).expect("baseline");
        w.begin("r1");
        assert_eq!(w.open(), [".git/config"]);
        w.settle("r1");
        let said = ["git-config-key:symlinked-config .git/config"];
        assert_eq!(w.listed("r1"), said);
        assert_eq!(w.accept("r1"), said);
        w.begin("r2");
        assert_eq!(w.open(), [""; 0]);
        w.write("shared.cfg", OTHER_CONFIG);
        assert!(!w.listed("r2").is_empty(), "compared by its content now");
    }
}
