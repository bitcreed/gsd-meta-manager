//! Whether somebody still works in a run's clone: a scope of the run, or a process.
//!
//! [`super::removal::judge`] asks before it sets a clone aside and again afterwards. The
//! look only reads: no process is signaled. An answer that is not whole is no answer, and
//! then the clone stays. To know that a look at the processes sees anything at all, this
//! process holds the clones open meanwhile and has to find itself.
//!
//! A process that cannot be looked at counts as one that may work there. The owner can say
//! that it has nothing to do with the run, by the text that [`shown`] gives it. That covers
//! nothing else: not a scope, not a process that certainly works in a clone, not a look that
//! is not whole.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::driverctl::serve::hash8;
use crate::launcher::process::run_bounded;
use crate::session_detector::parse_stat_starttime;
use crate::text::render_for_terminal;

use super::launch::scope_unit;
use super::merge::clean_text;
use super::store::{started_at_of, RunRecord};
use super::{LAND_DIR, REPORT_SUBDIR};

/// How long `systemctl --user is-active` may take.
const SCOPE_PROBE_BUDGET: Duration = Duration::from_secs(10);

/// How long `lsof` may take.
const LSOF_BUDGET: Duration = Duration::from_secs(30);

/// How long a process may take to leave before it counts: one that only reads for a moment
/// (an indexer, a backup, a `git status` of the owner) is in nobody's way.
const PATIENCE: Duration = Duration::from_secs(2);

/// The pause between two looks.
const LOOK_POLL: Duration = Duration::from_millis(50);

/// How many processes that cannot be looked at a reason names.
const NAMED: usize = 3;

/// Why the clones of a run cannot go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InUse {
    /// The reason, for the user.
    pub(crate) why: String,
    /// When nothing but processes that cannot be looked at is in the way: all of them, as
    /// [`shown`], those the owner has already named too. Empty for every other reason.
    pub(crate) unreadable: Vec<String>,
}

impl From<String> for InUse {
    fn from(why: String) -> Self {
        InUse {
            why,
            unreadable: Vec::new(),
        }
    }
}

/// The run whose clones are asked about.
#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    pub id: &'a str,
    /// `None` when it could not be read.
    pub record: Option<&'a RunRecord>,
}

// ------------------------------------------------------------------------------ scopes

/// What the run's systemd scope unit says (I-09).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeState {
    /// The record names no scope (an unsandboxed run, or one that died before it).
    NoScope,
    Inactive,
    Active,
    /// The probe did not answer, or the recorded unit is not the one this run would
    /// have: never read as inactive.
    Unprobeable,
}

/// The scope state `systemctl --user is-active` printed (`None`: it did not answer).
pub(crate) fn scope_state_from(printed: Option<&str>) -> ScopeState {
    match printed.map(str::trim) {
        Some("active" | "activating" | "deactivating" | "reloading") => ScopeState::Active,
        Some("inactive" | "failed") => ScopeState::Inactive,
        _ => ScopeState::Unprobeable,
    }
}

/// Probe the scope the record names. Only a unit equal to the one rebuilt from the run
/// id and the project hash is passed to `systemctl` (I-09, T-o2r-08).
pub(crate) fn probe_scope(project: &Path, record: &RunRecord) -> ScopeState {
    let Some(unit) = &record.scope_unit else {
        return ScopeState::NoScope;
    };
    if *unit != unit_of(project, &record.run_id) {
        return ScopeState::Unprobeable;
    }
    ask_systemd(unit)
}

/// The scope unit a session of `unit_id` has in this project.
fn unit_of(project: &Path, unit_id: &str) -> String {
    let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    format!("{}.scope", scope_unit(unit_id, &hash8(&project)))
}

fn ask_systemd(unit: &str) -> ScopeState {
    let printed = run_bounded(
        "systemctl",
        &["--user".into(), "is-active".into(), unit.into()],
        None,
        &[],
        SCOPE_PROBE_BUDGET,
    )
    .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    scope_state_from(printed.as_deref())
}

/// `Err` with the reason when the scope `unit` is active or did not answer.
pub(crate) fn refuse_scope(unit: &str, state: ScopeState) -> Result<(), String> {
    let unit = clean_text(unit, 200);
    match state {
        ScopeState::NoScope | ScopeState::Inactive => Ok(()),
        ScopeState::Active => Err(format!("the run's scope {unit} is still active")),
        ScopeState::Unprobeable => Err(format!(
            "cannot tell whether the run's scope {unit} is still active"
        )),
    }
}

/// `Err` when a scope of `run` is active, or cannot be asked. `holders` are the folders its
/// clones are in.
fn refuse_scopes(project: &Path, run: Run<'_>, holders: &[&Path]) -> Result<(), String> {
    match run.record {
        Some(record) => refuse_scope(
            record.scope_unit.as_deref().unwrap_or_default(),
            probe_scope(project, record),
        )?,
        None => {
            // Nobody knows whether the run had one: only a clear yes says something.
            let unit = unit_of(project, run.id);
            if ask_systemd(&unit) == ScopeState::Active {
                refuse_scope(&unit, ScopeState::Active)?;
            }
        }
    }
    for holder in holders {
        if let Some(attempt) = attempt_with_a_session(holder)? {
            let unit = unit_of(project, &format!("{}-land{attempt}", run.id));
            refuse_scope(&unit, ask_systemd(&unit))?;
        }
    }
    Ok(())
}

/// The number of the landing attempt in `holder` when a resolver session was started for it.
/// Such a session always has a scope, and its report folder is made right before.
fn attempt_with_a_session(holder: &Path) -> Result<Option<u32>, String> {
    let is_attempt = holder
        .parent()
        .is_some_and(|land| land.file_name().is_some_and(|name| name == LAND_DIR));
    let number = holder
        .file_name()
        .and_then(|name| name.to_str()?.parse().ok());
    let Some(number) = number.filter(|_| is_attempt) else {
        return Ok(None);
    };
    let report = holder.join(REPORT_SUBDIR);
    match fs::symlink_metadata(&report) {
        Ok(_) => Ok(Some(number)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("could not look at {}: {e}", report.display())),
    }
}

// --------------------------------------------------------------------------- processes

/// A process that has something of a clone open, works in it or was started from it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Person {
    pid: u32,
    name: String,
    /// When it started, as far as the system says: with the pid it tells one process from a
    /// later one.
    start: Option<u64>,
    /// `false` for one that cannot be read and may work there.
    is_certain: bool,
}

/// Who may be a process of the run although it cannot be read.
struct Suspects {
    /// The run was in a scope, and that is gone with everything that was in it.
    had_a_scope: bool,
    started: Option<DateTime<Utc>>,
}

impl Suspects {
    /// Whether a process of this user that cannot be read has to be taken for one of the
    /// run. `uptime` is the content of `/proc/uptime`, `start` the start of the process in
    /// clock ticks since the boot.
    fn include(&self, uptime: Option<&str>, start: Option<u64>, now: DateTime<Utc>) -> bool {
        /// The unit of the times in `/proc`, on every system this is built for.
        const TICKS_PER_SECOND: f64 = 100.0;
        /// The clocks behind the times differ by less than this many seconds.
        const SLACK: f64 = 2.0;
        if self.had_a_scope {
            return false;
        }
        let up = uptime.and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
        let (Some(up), Some(started)) = (up, self.started) else {
            return true;
        };
        // Seconds from the boot to the start of the run.
        #[allow(clippy::cast_precision_loss)]
        let run = up - (now - started).num_milliseconds() as f64 / 1000.0;
        if run < -SLACK {
            return false;
        }
        #[allow(clippy::cast_precision_loss)]
        let after = |ticks: u64| ticks as f64 / TICKS_PER_SECOND + SLACK >= run;
        start.is_none_or(after)
    }
}

/// `Err` when a process works in one of `clones` and does not leave within [`PATIENCE`], or
/// when nobody can tell. One that cannot be looked at is left out when the owner has named it
/// in `unrelated`.
fn refuse_processes(run: Run<'_>, clones: &[PathBuf], unrelated: &[String]) -> Result<(), InUse> {
    if clones.is_empty() {
        return Ok(());
    }
    let unknown = |why: String| format!("cannot tell who works in the run's clone: {why}");
    let mut folders = Vec::new();
    // Held until the last look is done.
    let mut open = Vec::new();
    for clone in clones {
        let failed = |e: io::Error| unknown(format!("could not open {}: {e}", clone.display()));
        folders.push(fs::canonicalize(clone).map_err(failed)?);
        open.push(File::open(clone).map_err(failed)?);
    }
    let suspects = Suspects {
        had_a_scope: run.record.is_some_and(|record| record.scope_unit.is_some()),
        started: started_at_of(run.id),
    };
    let look = || who_is_in(&folders, &suspects).map_err(unknown);
    wait_until_nobody_is_there(look, unrelated, PATIENCE)
}

/// Ask `look` until nobody is there who counts, for as long as `patience`.
fn wait_until_nobody_is_there(
    mut look: impl FnMut() -> Looked,
    unrelated: &[String],
    patience: Duration,
) -> Result<(), InUse> {
    let deadline = Instant::now() + patience;
    let mut before: HashSet<(u32, Option<u64>)> = HashSet::new();
    loop {
        let people = look()?;
        let counts = |person: &&Person| person.is_certain || !unrelated.contains(&shown(person));
        let counted: Vec<&Person> = people.iter().filter(counts).collect();
        if counted.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let (stayed, new): (Vec<&Person>, Vec<&Person>) = counted
                .iter()
                .copied()
                .partition(|person| before.contains(&(person.pid, person.start)));
            let there = if stayed.is_empty() { new } else { stayed };
            if there.iter().any(|person| person.is_certain) {
                return Err(reason(&there).into());
            }
            // The owner is asked about all of them at once, so none is left for a next time.
            let is_unreadable = |person: &&Person| !person.is_certain;
            let named: Vec<&Person> = counted.into_iter().filter(is_unreadable).collect();
            return Err(InUse {
                why: reason(&named),
                unreadable: people.iter().filter(is_unreadable).map(shown).collect(),
            });
        }
        before.extend(counted.iter().map(|person| (person.pid, person.start)));
        std::thread::sleep(LOOK_POLL);
    }
}

/// What stands for a process, in a reason and in the owner's word about it: its name, cut and
/// with everything spelled out that a terminal would not show, and its pid.
fn shown(person: &Person) -> String {
    let name = clean_text(&person.name, 60);
    format!("{} (pid {})", render_for_terminal(&name), person.pid)
}

/// Why `people` are in the way.
fn reason(people: &[&Person]) -> String {
    let certain: Vec<&Person> = people.iter().copied().filter(|p| p.is_certain).collect();
    match certain.as_slice() {
        [only] => format!("{} works in the run's clone", shown(only)),
        [first, more @ ..] => format!(
            "{} works in the run's clone, and {} more",
            shown(first),
            more.len()
        ),
        [] => {
            let names: Vec<String> = people.iter().map(|person| shown(person)).collect();
            cannot_tell_about(&names)
        }
    }
}

/// The reason that names processes nobody can look at, each as [`shown`].
fn cannot_tell_about(names: &[String]) -> String {
    let (named, more) = names.split_at(names.len().min(NAMED));
    match (named, more.len()) {
        ([], _) => "cannot tell who works in the run's clone".to_owned(),
        ([only], _) => format!("cannot tell whether {only} works in the run's clone"),
        ([first @ .., last], 0) => format!(
            "cannot tell whether {} and {last} work in the run's clone",
            first.join(", ")
        ),
        (named, more) => format!(
            "cannot tell whether {} and {more} more work in the run's clone",
            named.join(", ")
        ),
    }
}

fn who_is_in(folders: &[PathBuf], suspects: &Suspects) -> Result<Vec<Person>, String> {
    let me = std::process::id();
    let uid = rustix::process::getuid().as_raw();
    if cfg!(target_os = "linux") {
        return people_in_proc(Path::new("/proc"), folders, me, uid, suspects);
    }
    let args = ["-n", "-P", "-w", "-F", "pcfn", "-u"].map(OsString::from);
    let args: Vec<OsString> = args.into_iter().chain([uid.to_string().into()]).collect();
    match run_bounded("lsof", &args, None, &[], LSOF_BUDGET) {
        Some(out) if out.status.success() => {
            people_in_lsof(&String::from_utf8_lossy(&out.stdout), folders, me)
        }
        Some(_) => Err("lsof failed".to_owned()),
        None => Err("lsof could not be started or did not finish in time".to_owned()),
    }
}

/// `people`, unless this process `me` was not seen with each of the `folders` open.
fn if_whole(seen: &HashSet<&Path>, folders: &[PathBuf], people: Vec<Person>) -> Looked {
    if folders.iter().all(|folder| seen.contains(&**folder)) {
        return Ok(people);
    }
    Err("the look at the processes did not find this program itself".to_owned())
}

type Looked = Result<Vec<Person>, String>;

/// Whether `path` is one of the `folders` or in one.
fn is_in(path: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| path.starts_with(folder))
}

/// The processes of the user `uid` in `folders`, from the process table at `proc`.
fn people_in_proc(
    proc: &Path,
    folders: &[PathBuf],
    me: u32,
    uid: u32,
    suspects: &Suspects,
) -> Looked {
    let failed = |e: io::Error| format!("could not read {}: {e}", proc.display());
    let uptime = fs::read_to_string(proc.join("uptime")).ok();
    let mut people = Vec::new();
    let mut seen: HashSet<&Path> = HashSet::new();
    for entry in fs::read_dir(proc).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let dir = entry.path();
        if pid == me {
            let links = links_of(&dir).map_err(|()| "this program cannot look at itself")?;
            seen.extend(
                folders
                    .iter()
                    .map(PathBuf::as_path)
                    .filter(|folder| links.iter().any(|link| link == folder)),
            );
            continue;
        }
        let is_mine = match fs::read_to_string(dir.join("status")) {
            Ok(status) => is_of(&status, uid),
            Err(e) if is_gone(&e) => continue,
            Err(_) => None,
        };
        if is_mine == Some(false) {
            continue;
        }
        let start = || parse_stat_starttime(&fs::read_to_string(dir.join("stat")).ok()?);
        let is_certain = match links_of(&dir) {
            Ok(links) if links.iter().any(|link| is_in(link, folders)) => true,
            Ok(_) => continue,
            Err(()) if suspects.include(uptime.as_deref(), start(), Utc::now()) => false,
            Err(()) => continue,
        };
        let name = fs::read_to_string(dir.join("comm")).unwrap_or_default();
        people.push(Person {
            pid,
            name: match name.trim() {
                "" => "a process".to_owned(),
                name => name.to_owned(),
            },
            start: start(),
            is_certain,
        });
    }
    people.sort_by_key(|person| person.pid);
    if_whole(&seen, folders, people)
}

/// Whether the process with this `status` belongs to `uid`. `None` when that is not said.
fn is_of(status: &str, uid: u32) -> Option<bool> {
    let ids = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    let ids: Vec<u32> = ids
        .split_whitespace()
        .map(|id| id.parse().ok())
        .collect::<Option<_>>()?;
    (!ids.is_empty()).then(|| ids.contains(&uid))
}

/// What the process at `dir` of the process table works in, runs and has open: nothing when
/// it is gone, `Err` when it cannot be read.
fn links_of(dir: &Path) -> Result<Vec<PathBuf>, ()> {
    let mut links = Vec::new();
    let mut read = |link: PathBuf| match fs::read_link(link) {
        Ok(target) => {
            links.push(target);
            Ok(())
        }
        Err(e) if is_gone(&e) => Ok(()),
        Err(_) => Err(()),
    };
    read(dir.join("cwd"))?;
    read(dir.join("exe"))?;
    match fs::read_dir(dir.join("fd")) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) => read(entry.path())?,
                    Err(e) if is_gone(&e) => {}
                    Err(_) => return Err(()),
                }
            }
        }
        Err(e) if is_gone(&e) => {}
        Err(_) => return Err(()),
    }
    Ok(links)
}

/// Whether the error says that the process, or what it had open, is gone.
fn is_gone(e: &io::Error) -> bool {
    const ESRCH: i32 = 3;
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(ESRCH)
}

/// The processes in `folders`, from the output of `lsof -F pcfn`: a line per fact, its kind
/// first, those of a process behind its pid.
fn people_in_lsof(text: &str, folders: &[PathBuf], me: u32) -> Looked {
    let cut_short = || "the answer of lsof is cut short or not what it should be".to_owned();
    if !text.ends_with('\n') {
        return Err(cut_short());
    }
    let mut people: Vec<Person> = Vec::new();
    let mut seen: HashSet<&Path> = HashSet::new();
    let mut current: Option<(u32, String)> = None;
    for line in text.lines() {
        let kind = line.chars().next().ok_or_else(cut_short)?;
        let fact = &line[kind.len_utf8()..];
        match (kind, &mut current) {
            ('p', _) => {
                let pid = fact.parse().map_err(|_| cut_short())?;
                current = Some((pid, "a process".to_owned()));
            }
            ('c', Some((_, name))) => fact.clone_into(name),
            ('f', Some(_)) => {}
            ('n', Some((pid, _))) if *pid == me => {
                seen.extend(
                    folders
                        .iter()
                        .map(PathBuf::as_path)
                        .filter(|folder| *folder == Path::new(fact)),
                );
            }
            ('n', Some((pid, name))) => {
                let is_known = people.last().is_some_and(|person| person.pid == *pid);
                if !is_known && is_in(Path::new(fact), folders) {
                    people.push(Person {
                        pid: *pid,
                        name: name.clone(),
                        start: None,
                        is_certain: true,
                    });
                }
            }
            _ => return Err(cut_short()),
        }
    }
    if_whole(&seen, folders, people)
}

// ------------------------------------------------------------------------ the question

/// `Err` with the reason when a scope or a process of `run` may still work in its clones.
/// Each comes with the folder it is in. The run's clones need not have their own names.
/// `unrelated` are the processes, as a refusal named them, that have nothing to do with the
/// run by the owner's word.
pub(crate) fn refuse_occupants(
    project: &Path,
    run: Run<'_>,
    clones: &[(PathBuf, PathBuf)],
    unrelated: &[String],
) -> Result<(), InUse> {
    #[cfg(test)]
    if let Some(answer) = stand_in::answer(unrelated) {
        return answer;
    }
    let holders: Vec<&Path> = clones.iter().map(|(holder, _)| holder.as_path()).collect();
    refuse_scopes(project, run, &holders)?;
    let folders: Vec<PathBuf> = clones
        .iter()
        .map(|(_, clone)| clone.clone())
        .filter(|clone| super::removal::is_real_dir(clone))
        .collect();
    refuse_processes(run, &folders, unrelated)
}

/// What a test makes [`refuse_occupants`] answer. Nobody works in the clones of a test
/// unless it says so: a test that does not ask about this does not depend on what else runs
/// on the machine.
#[cfg(test)]
pub(crate) mod stand_in {
    use super::{cannot_tell_about, InUse};
    use std::cell::RefCell;

    type Answer = Box<dyn FnMut() -> Result<(), String>>;

    enum Mode {
        Nobody,
        Real,
        Says(Answer),
        Unreadable(Vec<String>),
    }

    thread_local! {
        static MODE: RefCell<Mode> = const { RefCell::new(Mode::Nobody) };
    }

    /// `None` when the test wants the real look.
    pub(super) fn answer(unrelated: &[String]) -> Option<Result<(), InUse>> {
        MODE.with_borrow_mut(|mode| match mode {
            Mode::Nobody => Some(Ok(())),
            Mode::Real => None,
            Mode::Says(answer) => Some(answer().map_err(InUse::from)),
            Mode::Unreadable(there) => {
                let mut left = there.clone();
                left.retain(|name| !unrelated.contains(name));
                Some(if left.is_empty() {
                    Ok(())
                } else {
                    Err(InUse {
                        why: cannot_tell_about(&left),
                        unreadable: there.clone(),
                    })
                })
            }
        })
    }

    fn with<T>(mode: Mode, work: impl FnOnce() -> T) -> T {
        /// Back to nobody, also when `work` panics.
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                MODE.set(Mode::Nobody);
            }
        }
        MODE.set(mode);
        let _over = Over;
        work()
    }

    /// Run `work` with the real look at scopes and processes.
    pub(crate) fn real<T>(work: impl FnOnce() -> T) -> T {
        with(Mode::Real, work)
    }

    /// Run `work` with `answer` to every question.
    pub(crate) fn says<T>(
        answer: impl FnMut() -> Result<(), String> + 'static,
        work: impl FnOnce() -> T,
    ) -> T {
        with(Mode::Says(Box::new(answer)), work)
    }

    /// Run `work` while the processes `there`, each with its name and pid, cannot be looked
    /// at and nothing else is in the way.
    pub(crate) fn unreadable<T>(there: &[&str], work: impl FnOnce() -> T) -> T {
        let there = there.iter().map(|&name| name.to_owned()).collect();
        with(Mode::Unreadable(there), work)
    }

    /// One more for the rest of the work of [`unreadable`].
    pub(crate) fn add_unreadable(name: &str) {
        MODE.with_borrow_mut(|mode| match mode {
            Mode::Unreadable(there) => there.push(name.to_owned()),
            _ => panic!("only during `unreadable`"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oneoff::testing::{put, World};
    use std::os::unix::fs::{symlink, PermissionsExt};

    const ME: u32 = 10;
    const UID: u32 = 1000;
    /// The run was started 1000 seconds after the boot, 9000 seconds ago.
    const UPTIME: &str = "10000.00 5000.00\n";

    /// A process table of a test's making.
    struct Table {
        root: tempfile::TempDir,
    }

    impl Table {
        /// With this program in it, which has `folder` open.
        fn new(folder: &Path) -> Table {
            let root = tempfile::TempDir::new().unwrap();
            put(root.path(), "uptime", UPTIME);
            put(root.path(), "meminfo", "x\n");
            let table = Table { root };
            table.add(ME, "gsd-meta-manager", 5, Path::new("/"));
            table.open(ME, folder);
            table
        }

        fn dir(&self, pid: u32) -> PathBuf {
            self.root.path().join(pid.to_string())
        }

        /// A process that was started `start` seconds after the boot and works in `cwd`.
        fn add(&self, pid: u32, name: &str, start: u64, cwd: &Path) {
            let dir = self.dir(pid);
            let stat = format!("{pid} ({name}) S {}{} 0 0\n", "0 ".repeat(18), start * 100);
            put(&dir, "stat", &stat);
            put(&dir, "comm", &format!("{name}\n"));
            put(
                &dir,
                "status",
                &format!("Name:\tx\nUid:\t{UID}\t{UID}\t{UID}\t{UID}\n"),
            );
            fs::create_dir(dir.join("fd")).unwrap();
            symlink("/usr/bin/x", dir.join("exe")).unwrap();
            symlink(cwd, dir.join("cwd")).unwrap();
        }

        fn open(&self, pid: u32, file: &Path) {
            symlink(file, self.dir(pid).join("fd/3")).unwrap();
        }

        /// Nobody can read what `pid` has open.
        fn lock_up(&self, pid: u32) {
            let none = fs::Permissions::from_mode(0o000);
            fs::set_permissions(self.dir(pid).join("fd"), none).unwrap();
        }

        fn look(&self, folder: &Path, suspects: &Suspects) -> Looked {
            people_in_proc(self.root.path(), &[folder.to_path_buf()], ME, UID, suspects)
        }
    }

    impl Drop for Table {
        fn drop(&mut self) {
            for entry in fs::read_dir(self.root.path()).unwrap().flatten() {
                let whole = fs::Permissions::from_mode(0o700);
                let _ = fs::set_permissions(entry.path().join("fd"), whole);
            }
        }
    }

    /// A run without a scope that was started 9000 seconds ago.
    fn unscoped() -> Suspects {
        Suspects {
            had_a_scope: false,
            started: Some(Utc::now() - chrono::TimeDelta::seconds(9000)),
        }
    }

    fn names(looked: Looked) -> Vec<(String, bool)> {
        let people = looked.unwrap().into_iter();
        people.map(|p| (p.name, p.is_certain)).collect()
    }

    #[test]
    fn the_process_table_tells_who_is_in_a_clone() {
        let folder = Path::new("/runs/r/work");
        let table = Table::new(folder);
        table.add(21, "works (there)", 2000, &folder.join("sub"));
        table.add(22, "next door", 2000, Path::new("/runs/r/work.aside"));
        table.add(23, "above", 2000, Path::new("/runs/r"));
        table.add(24, "reads", 2000, Path::new("/"));
        table.open(24, &folder.join("a.txt"));
        table.add(25, "another user", 2000, folder);
        put(&table.dir(25), "status", "Uid:\t7\t7\t7\t7\n");
        // One that ended while the look was under way.
        fs::create_dir(table.dir(26)).unwrap();
        table.add(27, "ended", 2000, folder);
        fs::remove_file(table.dir(27).join("cwd")).unwrap();
        fs::remove_file(table.dir(27).join("exe")).unwrap();
        fs::remove_dir(table.dir(27).join("fd")).unwrap();
        let found = names(table.look(folder, &unscoped()));
        let wanted = [("works (there)", true), ("reads", true)];
        assert_eq!(found, wanted.map(|(name, sure)| (name.to_owned(), sure)));
    }

    #[test]
    fn a_process_that_cannot_be_read_counts_when_it_may_be_of_the_run() {
        if rustix::process::getuid().is_root() {
            return; // nothing is unreadable for a superuser
        }
        let folder = Path::new("/runs/r/work");
        let look = |started: u64, suspects: &Suspects| {
            let table = Table::new(folder);
            table.add(21, "secret", started, Path::new("/"));
            table.lock_up(21);
            names(table.look(folder, suspects))
        };
        let secret = [("secret".to_owned(), false)];
        assert_eq!(look(2000, &unscoped()), secret, "after the run started");
        assert_eq!(look(500, &unscoped()), [], "before the run started");
        let mut suspects = unscoped();
        suspects.started = Some(Utc::now() - chrono::TimeDelta::seconds(11_000));
        assert_eq!(look(2000, &suspects), [], "the run is older than the boot");
        suspects.started = None;
        assert_eq!(look(500, &suspects), secret, "nobody knows when it started");
        suspects.had_a_scope = true;
        assert_eq!(look(2000, &suspects), [], "the scope took everything along");
        // One that is there for certain counts whatever is known of the run.
        let table = Table::new(folder);
        table.add(21, "there", 500, folder);
        assert_eq!(
            names(table.look(folder, &suspects)),
            [("there".to_owned(), true)]
        );
    }

    #[test]
    fn what_is_not_known_of_the_times_makes_a_suspect() {
        let now = Utc::now();
        assert!(!unscoped().include(Some(UPTIME), Some(50_000), now));
        assert!(unscoped().include(Some(UPTIME), Some(200_000), now));
        assert!(unscoped().include(Some(UPTIME), None, now));
        assert!(unscoped().include(None, Some(50_000), now));
        assert!(unscoped().include(Some("x"), Some(50_000), now));
    }

    #[test]
    fn a_look_that_does_not_find_this_program_or_has_no_table_is_no_answer() {
        let folder = Path::new("/runs/r/work");
        let table = Table::new(Path::new("/runs/another/work"));
        let why = table.look(folder, &unscoped()).unwrap_err();
        assert!(why.contains("did not find this program"), "{why}");
        fs::remove_dir_all(table.dir(ME)).unwrap();
        assert!(table.look(folder, &unscoped()).is_err());
        let none = table.root.path().join("none");
        let folders = [folder.to_path_buf()];
        let why = people_in_proc(&none, &folders, ME, UID, &unscoped()).unwrap_err();
        assert!(why.contains("could not read"), "{why}");
    }

    #[test]
    fn the_answer_of_lsof_tells_who_is_in_a_clone() {
        let folders = [PathBuf::from("/runs/r/my work")];
        let me = "p10\ncgsd-meta-manager\nfcwd\nn/\nf3\nn/runs/r/my work\n";
        let others = "p21\ncvim\nfcwd\nn/runs/r/my work/sub dir\nf4\nn/runs/r/my work/a b.txt\n\
                      p22\nctail -f\nfcwd\nn/\nf3\nn/runs/r/my work/log\n\
                      p23\nczsh\nfcwd\nn/runs/r/my work.aside\n";
        let text = format!("{me}{others}");
        let found = people_in_lsof(&text, &folders, ME).unwrap();
        let found: Vec<_> = found.iter().map(|p| (p.pid, p.name.as_str())).collect();
        assert_eq!(found, [(21, "vim"), (22, "tail -f")]);
        assert_eq!(people_in_lsof(me, &folders, ME), Ok(Vec::new()));
        for (what, text) in [
            ("cut short", &text[..text.len() - 1]),
            ("empty", ""),
            ("without this program", others),
            ("a fact of no process", "n/runs/r/my work\n"),
            ("another form", "COMMAND PID\nvim 21\n"),
            ("no number", "pxx\n"),
        ] {
            assert!(people_in_lsof(text, &folders, ME).is_err(), "{what}");
        }
    }

    #[test]
    fn a_reason_names_the_process_and_how_sure_it_is() {
        let person = |pid, is_certain| Person {
            pid,
            name: "sl\u{7}eep".to_owned(),
            start: None,
            is_certain,
        };
        let reason = |people: &[Person]| reason(&people.iter().collect::<Vec<_>>());
        let works = "sl eep (pid 1) works in the run's clone";
        assert_eq!(reason(&[person(7, false), person(1, true)]), works);
        assert_eq!(
            reason(&[person(1, true), person(2, true), person(3, true)]),
            format!("{works}, and 2 more")
        );
        assert_eq!(
            reason(&[person(7, false)]),
            "cannot tell whether sl eep (pid 7) works in the run's clone"
        );
    }

    /// The refusal for the processes 21 and up, which nobody can look at, with the owner's
    /// word about `unrelated`.
    fn ask_about(names: &[&str], unrelated: &[&str]) -> Result<(), InUse> {
        let folder = Path::new("/runs/r/work");
        let table = Table::new(folder);
        for (pid, name) in (21..).zip(names) {
            table.add(pid, name, 2000, Path::new("/"));
            table.lock_up(pid);
        }
        ask_table(&table, unrelated)
    }

    fn ask_table(table: &Table, unrelated: &[&str]) -> Result<(), InUse> {
        let unrelated: Vec<String> = unrelated.iter().map(|&name| name.to_owned()).collect();
        let look = || table.look(Path::new("/runs/r/work"), &unscoped());
        wait_until_nobody_is_there(look, &unrelated, Duration::ZERO)
    }

    #[test]
    fn a_process_nobody_can_look_at_is_left_out_by_its_name_and_pid() {
        if rustix::process::getuid().is_root() {
            return; // nothing is unreadable for a superuser
        }
        let refusal = |why: &str, unreadable: &[&str]| {
            Err(InUse {
                why: why.to_owned(),
                unreadable: unreadable.iter().map(|&name| name.to_owned()).collect(),
            })
        };
        let (a, b) = ("agent (pid 21)", "my shell (pid 22)");
        let both = &["agent", "my shell"];
        assert_eq!(ask_about(both, &[a, b]), Ok(()));
        assert_eq!(ask_about(both, &[b, "gone (pid 7)", a]), Ok(()));
        assert_eq!(
            ask_about(both, &[a]),
            refusal(
                "cannot tell whether my shell (pid 22) works in the run's clone",
                &[a, b]
            )
        );
        let about_both = "cannot tell whether agent (pid 21) and my shell (pid 22) work in the \
                          run's clone";
        for nothing in [
            &[][..],
            &["agent (pid 22)", "my shell (pid 21)"],
            &["agent"],
        ] {
            assert_eq!(ask_about(both, nothing), refusal(about_both, &[a, b]));
        }
        // A name is spelled out the same way in the refusal and in the owner's word.
        let hidden = "xU+202Ey (pid 21)";
        assert_eq!(
            ask_about(&["x\u{202e}y"], &[]),
            refusal(
                &format!("cannot tell whether {hidden} works in the run's clone"),
                &[hidden]
            )
        );
        assert_eq!(ask_about(&["x\u{202e}y"], &[hidden]), Ok(()));
    }

    #[test]
    fn a_refusal_names_three_processes_and_lists_them_all() {
        if rustix::process::getuid().is_root() {
            return; // nothing is unreadable for a superuser
        }
        let refused = ask_about(&["a", "b", "c", "d", "e"], &["b (pid 22)"]).unwrap_err();
        assert_eq!(
            refused.why,
            "cannot tell whether a (pid 21), c (pid 23), d (pid 24) and 1 more work in the \
             run's clone"
        );
        let all = [
            "a (pid 21)",
            "b (pid 22)",
            "c (pid 23)",
            "d (pid 24)",
            "e (pid 25)",
        ];
        assert_eq!(refused.unreadable, all);
    }

    #[test]
    fn nothing_but_a_process_nobody_can_look_at_is_left_out() {
        let folder = Path::new("/runs/r/work");
        let table = Table::new(folder);
        table.add(21, "there", 2000, folder);
        table.add(22, "agent", 2000, Path::new("/"));
        table.lock_up(22);
        let named = &["there (pid 21)", "agent (pid 22)"];
        let there = "there (pid 21) works in the run's clone".to_owned();
        assert_eq!(ask_table(&table, named), Err(there.into()));
        // A look that is not whole.
        fs::remove_dir_all(table.dir(ME)).unwrap();
        let refused = ask_table(&table, named).unwrap_err();
        assert!(refused.why.contains("did not find"), "{refused:?}");
        assert_eq!(refused.unreadable, [""; 0]);
    }

    #[test]
    fn a_scope_refuses_whatever_the_owner_says_of_processes() {
        let world = World::new();
        world.dead_run(crate::oneoff::testing::RUN);
        let mut record = world.record(crate::oneoff::testing::RUN);
        record.scope_unit = Some("another.scope".to_owned());
        let run = Run {
            id: crate::oneoff::testing::RUN,
            record: Some(&record),
        };
        let word = ["sleep (pid 21)".to_owned()];
        let refused = stand_in::real(|| refuse_occupants(&world.project, run, &[], &word));
        let why = "cannot tell whether the run's scope another.scope is still active";
        assert_eq!(refused, Err(why.to_owned().into()));
    }

    #[test]
    fn the_real_look_finds_a_child_and_not_this_program() {
        const ID: &str = "oneoff-20260101-100000";
        let world = World::new();
        let clone = world.root.path().join("clone");
        fs::create_dir(&clone).unwrap();
        let run = Run {
            id: ID,
            record: None,
        };
        let look =
            |unrelated: &[String]| refuse_processes(run, std::slice::from_ref(&clone), unrelated);
        assert_eq!(look(&[]), Ok(()));
        let worker = world.worker(&clone, None);
        let word = format!("sh (pid {})", worker.pid);
        let who = InUse::from(format!("{word} works in the run's clone"));
        assert_eq!(look(&[]), Err(who.clone()));
        assert_eq!(look(&[word]), Err(who.clone()));
        // A renamed folder is still the one it works in.
        let aside = world.root.path().join("clone.aside");
        fs::rename(&clone, &aside).unwrap();
        assert_eq!(
            refuse_processes(run, std::slice::from_ref(&aside), &[]),
            Err(who)
        );
        drop(worker);
        assert_eq!(refuse_processes(run, &[aside], &[]), Ok(()));
        assert!(
            refuse_processes(run, &[clone], &[]).is_err(),
            "nothing is there"
        );
    }

    #[test]
    fn a_resolver_session_is_known_by_its_report_folder() {
        let dir = tempfile::TempDir::new().unwrap();
        let holder = dir.path().join("land/3");
        fs::create_dir_all(&holder).unwrap();
        assert_eq!(attempt_with_a_session(&holder), Ok(None));
        fs::create_dir(holder.join(REPORT_SUBDIR)).unwrap();
        assert_eq!(attempt_with_a_session(&holder), Ok(Some(3)));
        fs::create_dir(dir.path().join(REPORT_SUBDIR)).unwrap();
        assert_eq!(attempt_with_a_session(dir.path()), Ok(None));
    }
}
