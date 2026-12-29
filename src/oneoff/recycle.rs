//! Slimming a landed run and recycling dead ones (quick 261103-o2r, D-A, D-B).
//!
//! A run that landed (merge or push) no longer needs its ~100 MB `--no-hardlinks` clone,
//! its resolver clones or the per-run config dir. [`slim_run`] removes them and keeps a
//! small record: `run.json` (with `pruned {at, note}` and the spend folded in), the
//! agent's report, `injections.jsonl`, a copy of the run's SUMMARY.md, and the tails of
//! `stream.jsonl` and `launch.log`.
//!
//! One rule decides about every deletion of a clone, a run folder and a run's branch:
//! [`super::removal`]. A clone that holds anything the project does not have is kept, and
//! the user is told why. `pruned` is written to `run.json` after the clone was proved and
//! before anything is deleted, so a record with it set lands from the tracked branch.
//!
//! Slimming is an allowlist (I-02): everything not named below is deleted, a symlink as a
//! link and never followed.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::Utc;

use crate::atomic_file::write_atomic;
use crate::driver::lock::{probe_at, LockProbe};
use crate::launcher::push;

use super::hooks::{RECORD_FILE as HOOKS_FILE, SCRIPTS_PREFIX};
use super::land::{
    clear_tracking_after_landing, git_relevant_planted, held_by, is_in, is_run_branch,
    land_lock_path, record_already_landed, recorded_branch, ref_commit, ref_commits_with,
    scan_base, take_land_lock, track_branch, tracked_ref, try_land_lock,
};
use super::launch::settle_work;
use super::occupants::{probe_scope, refuse_scope, Run, ScopeState};
use super::removal::{
    finish_clone_removal, finish_run_removals, give_branches_back, has_clone,
    has_clone_by_any_name, is_real_dir, judge, nobody_works_in, remove_host_file, remove_litter,
    run_branch, step, written_meanwhile, Authority, Cleared, Subject, REMOVING_DIR,
};
use super::report::read_validated;
use super::store::{
    asked_again, project_dir_for, read_record, read_runs_in, read_view, resume_predecessors,
    resume_successors, rfc3339, run_ids_newest_first, synthesize, verified_summary, write_record,
    KeptClone, LandingKind, LiveState, OneoffView, Pruned, RecordStatus, ReportSource, RunRecord,
    NOTE_DELETED_AFTER_LANDING, NOTE_DELETED_BY_DISCARD,
};
use super::stream::spend_of_file;
use super::{
    AgentOutcome, ASIDE_DIR, INBOX_CLOSED_DIR, INBOX_DIR, INJECTIONS_FILE, KEPT_SUMMARY_FILE,
    LAND_DIR, LAND_LOCK_FILE, LAUNCH_LOG, REPORT_FILE, REPORT_SUBDIR, RUN_FILE, RUN_LOCK_FILE,
    STREAM_FILE, WORK_DIR,
};

/// How much of `stream.jsonl` a slimmed run keeps (D-A).
pub const STREAM_KEEP_BYTES: u64 = 256 * 1024;
/// How much of `launch.log` a slimmed run keeps.
pub const LAUNCH_KEEP_BYTES: u64 = 64 * 1024;
/// The same two for the resolver attempts a landing names (I-02).
pub const ATTEMPT_STREAM_KEEP_BYTES: u64 = 64 * 1024;
pub const ATTEMPT_LAUNCH_KEEP_BYTES: u64 = 16 * 1024;
/// The largest report or SUMMARY copy that is kept (I-13).
const SMALL_FILE_MAX: u64 = 256 * 1024;

/// What slimming a run came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlimOutcome {
    /// The clone and the bulky files are gone; `kept_bytes` is what the run dir holds
    /// now and `notes` are lines about anything deliberately left (a resolver clone the
    /// preservation rule kept).
    Slimmed { kept_bytes: u64, notes: Vec<String> },
    /// The preservation rule kept the clone, and nothing was deleted.
    Kept(String),
    /// Nothing was done (a landing in progress, a live run, a failure); a later scan
    /// retries.
    Skipped(String),
}

impl SlimOutcome {
    /// The line the landing prints for this outcome.
    pub fn line(&self) -> String {
        match self {
            SlimOutcome::Slimmed { kept_bytes, notes } => {
                let mut line = format!(
                    "removed the run's clone; kept its record ({})",
                    human_size(*kept_bytes)
                );
                for note in notes {
                    line.push('\n');
                    line.push_str(note);
                }
                line
            }
            SlimOutcome::Kept(reason) => format!("kept the run's clone: {reason}"),
            SlimOutcome::Skipped(reason) => format!(
                "warning: the run's clone was not removed ({reason}); the next `task list` retries"
            ),
        }
    }
}

/// `bytes` as `123 KiB` / `1.2 MiB`.
pub fn human_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else {
        format!("{} KiB", bytes.div_ceil(KIB).max(1))
    }
}

/// The total size of everything under `path`, links counted as links.
pub fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    let mut total = meta.len();
    if meta.file_type().is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            total += tree_size(&entry.path());
        }
    }
    total
}

/// Cut a regular file down to its last `keep` bytes, at a line boundary, behind one
/// marker line `{"type":"gsdmm_truncated","dropped_bytes":N}` (I-14). The cut file is
/// written to a temp file in the same directory and renamed over the original, 0600.
/// Returns the number of bytes dropped, or `None` when the file is short enough or is
/// not a regular file (a symlink is never followed).
pub fn tail_cut(path: &Path, keep: u64) -> io::Result<Option<u64>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Ok(None);
    }
    let len = meta.len();
    if len <= keep {
        return Ok(None);
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(i32::try_from(rustix::fs::OFlags::NOFOLLOW.bits()).unwrap_or(0))
        .open(path)?;
    // One byte before the cut tells whether the cut falls on a line start.
    file.seek(SeekFrom::Start(len - keep - 1))?;
    let mut window = Vec::with_capacity(usize::try_from(keep + 1).unwrap_or(0));
    file.take(keep + 1).read_to_end(&mut window)?;
    if window.is_empty() {
        return Ok(None);
    }
    let body = if window[0] == b'\n' {
        1
    } else {
        window[1..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(window.len(), |at| at + 2)
    };
    let kept = &window[body.min(window.len())..];
    let dropped = len - kept.len() as u64;
    let mut cut =
        format!("{{\"type\":\"gsdmm_truncated\",\"dropped_bytes\":{dropped}}}\n").into_bytes();
    cut.extend_from_slice(kept);
    write_atomic(path, &cut, 0o600)?;
    Ok(Some(dropped))
}

/// Keep only the regular, small `report.json` of a `report/` directory.
fn slim_report_dir(dir: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return remove_litter(dir);
    }
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        let keep = entry.file_name() == REPORT_FILE
            && fs::symlink_metadata(&path)
                .is_ok_and(|m| m.file_type().is_file() && m.len() <= SMALL_FILE_MAX);
        if !keep {
            remove_litter(&path)?;
        }
    }
    Ok(())
}

/// The clone in `holder` of the run with this `record`.
fn clone_of<'a>(holder: &'a Path, record: &'a RunRecord) -> Subject<'a> {
    Subject::Clone {
        holder,
        run: Run {
            id: &record.run_id,
            record: Some(record),
        },
        base: scan_base(record),
    }
}

/// Remove the clone of the run folder or attempt dir `holder`, if there is one and it may
/// go ([`judge`]). Returns whether there was one; `Err` says why it stays.
fn remove_clone_in(project: &Path, holder: &Path, record: &RunRecord) -> Result<bool, String> {
    let had_rest = finish_clone_removal(holder)
        .map_err(|e| format!("remove {}: {e}", holder.join(REMOVING_DIR).display()))?;
    if !has_clone_by_any_name(holder)? {
        return Ok(had_rest);
    }
    judge(project, clone_of(holder, record), Authority::Proof)?.remove()?;
    written_meanwhile(holder)?;
    Ok(true)
}

/// Slim one resolver attempt dir whose clone is gone: its small files stay (stream tail,
/// launch log tail, report), everything else goes.
fn slim_attempt(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let regular = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
        if name == STREAM_FILE && regular {
            tail_cut(&path, ATTEMPT_STREAM_KEEP_BYTES)?;
        } else if name == LAUNCH_LOG && regular {
            tail_cut(&path, ATTEMPT_LAUNCH_KEEP_BYTES)?;
        } else if name == REPORT_SUBDIR {
            slim_report_dir(&path)?;
        } else {
            remove_litter(&path)?;
        }
    }
    Ok(())
}

/// Copy the run's SUMMARY from its clone, which is at `clone` now, to
/// `<run-dir>/summary.md` (at most 256 KiB, 0600, temp file + rename), unless a copy is
/// already there.
fn keep_summary(view: &OneoffView, clone: &Path) -> io::Result<()> {
    let target = view.run_dir.join(KEPT_SUMMARY_FILE);
    if fs::symlink_metadata(&target).is_ok() {
        return Ok(());
    }
    let Some(rel) = view.record.summary_path.as_deref() else {
        return Ok(());
    };
    // `verified_summary` falls back to the kept copy, which does not exist yet.
    let Some(source) = verified_summary(&view.run_dir, clone, rel) else {
        return Ok(());
    };
    let mut bytes = Vec::new();
    fs::File::open(&source)?
        .take(SMALL_FILE_MAX)
        .read_to_end(&mut bytes)?;
    write_atomic(&target, &bytes, 0o600)
}

/// Slim the run `run_id` of `project` after a landing: take the run's land lock, slim and
/// release it (the guard unlinks `land.lock` while still holding it, I-15, pd7 D-05).
/// `note` is the reason recorded in `pruned`. Never an error: the outcome says what
/// happened.
pub fn slim_run(project: &Path, run_id: &str, note: &str) -> SlimOutcome {
    let Some(project_dir) = project_dir_for(project) else {
        return SlimOutcome::Skipped("no one-off directory for this project".to_owned());
    };
    if !super::store::valid_oneoff_run_id(run_id) {
        return SlimOutcome::Skipped(format!("{run_id:?} is not a one-off run id"));
    }
    let run_dir = project_dir.join(run_id);
    let lock = match take_land_lock(&run_dir, run_id) {
        Ok(lock) => lock,
        Err(why) => return SlimOutcome::Skipped(why),
    };
    let outcome = match read_view(&project_dir, run_id) {
        Some(view) => slim_or_note(project, &view, note, true),
        None => SlimOutcome::Skipped("the run's record could not be read".to_owned()),
    };
    // Dropping the guard unlinks the lock file, only while it is held (I-15).
    drop(lock);
    outcome
}

/// [`slim_locked`], and a clone that stays is written down with its reason.
fn slim_or_note(
    project: &Path,
    view: &OneoffView,
    note: &str,
    require_landing: bool,
) -> SlimOutcome {
    let outcome = slim_locked(project, view, note, require_landing);
    let SlimOutcome::Kept(why) = outcome else {
        return outcome;
    };
    // Nobody looked at the clones of the attempts: what is known of them still holds.
    let mut kept = view.record.kept.clone();
    kept.retain(|kept| kept.clone != WORK_DIR);
    kept.push(kept_clone(WORK_DIR, &why));
    SlimOutcome::Kept(match note_kept(&view.run_dir, &view.record.kept, kept) {
        Ok(()) => why,
        Err(e) => format!("{why}; {e}"),
    })
}

fn kept_clone(clone: &str, reason: &str) -> KeptClone {
    KeptClone {
        clone: clone.to_owned(),
        reason: reason.to_owned(),
    }
}

/// Record the clones that were `kept` in `run_dir`, unless its record says so already
/// (`recorded`). The caller holds the land lock.
fn note_kept(
    run_dir: &Path,
    recorded: &[KeptClone],
    mut kept: Vec<KeptClone>,
) -> Result<(), String> {
    // The attempts were found in no particular order.
    kept.sort_by(|a, b| a.clone.cmp(&b.clone));
    if kept == recorded {
        return Ok(());
    }
    let failed = |why: String| format!("could not record why a clone was kept: {why}");
    let mut record = read_record(run_dir).map_err(failed)?;
    record.kept = kept;
    write_record(run_dir, &record).map_err(|e| failed(e.to_string()))
}

/// How long the scripts that start the project's hooks are kept for a git that was left
/// running.
const HOOK_SCRIPTS_KEPT: Duration = Duration::from_secs(3600);

/// Whether slimming leaves the top-level entry `name` of a run dir to others (I-02): the
/// files it keeps, and a clone under any of its names, which only [`super::removal`] deletes.
fn slim_keeps(run_dir: &Path, name: &str) -> bool {
    match name {
        WORK_DIR | ASIDE_DIR | REMOVING_DIR => true,
        REPORT_SUBDIR | RUN_FILE | LAND_DIR | LAND_LOCK_FILE | RUN_LOCK_FILE => true,
        INJECTIONS_FILE | KEPT_SUMMARY_FILE | STREAM_FILE | LAUNCH_LOG | HOOKS_FILE => {
            fs::symlink_metadata(run_dir.join(name)).is_ok_and(|m| m.file_type().is_file())
        }
        // A git that was left running takes its hooks from there.
        name if name.starts_with(SCRIPTS_PREFIX) => fs::symlink_metadata(run_dir.join(name))
            .and_then(|meta| meta.modified())
            .is_ok_and(|made| made.elapsed().is_ok_and(|age| age < HOOK_SCRIPTS_KEPT)),
        _ => false,
    }
}

/// Whether the run dir holds anything a finished slim would have removed, or may do so.
fn has_leftovers(run_dir: &Path) -> bool {
    has_clone_by_any_name(run_dir) != Ok(false)
        || fs::symlink_metadata(run_dir.join(REMOVING_DIR)).is_ok()
        || fs::read_dir(run_dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| !slim_keeps(run_dir, &entry.file_name().to_string_lossy()))
}

/// Why the file at `path`, which is there, cannot be opened.
fn unreadable(path: &Path) -> Option<io::Error> {
    let e = fs::File::open(path).err()?;
    (e.kind() != io::ErrorKind::NotFound).then_some(e)
}

/// [`slim_run`]'s work. The caller holds the run's land lock. `require_landing` demands a
/// recorded merge or push (a landed run), or a slim that already began (`pruned` is set);
/// crash recovery passes `false`.
pub(crate) fn slim_locked(
    project: &Path,
    view: &OneoffView,
    note: &str,
    require_landing: bool,
) -> SlimOutcome {
    let record = &view.record;
    if record.status != RecordStatus::Finished || view.live.may_be_live() {
        return SlimOutcome::Skipped("the run may still be live".to_owned());
    }
    let merged = record.landed.iter().any(|l| l.kind.puts_work_on_target());
    if require_landing && record.landed.is_empty() && record.pruned.is_none() {
        return SlimOutcome::Skipped("the run has not landed".to_owned());
    }
    let run_dir = &view.run_dir;

    let failed = |what: &str, e: io::Error| SlimOutcome::Skipped(format!("{what}: {e}"));
    if let Err(e) = finish_clone_removal(run_dir) {
        return failed("remove the clone", e);
    }
    // The run's clone is deleted only when nothing in it is lost. It is set aside first, and
    // gets its name back when anything before the deletion fails.
    let holder = run_dir.as_path();
    let has_clone = match has_clone_by_any_name(holder) {
        Ok(has_clone) => has_clone,
        Err(why) => return SlimOutcome::Kept(why),
    };
    let cleared = if has_clone {
        if let Some(why) = record.unknown_work() {
            return SlimOutcome::Kept(why);
        }
        match judge(project, clone_of(holder, record), Authority::Proof) {
            Ok(cleared) => Some(cleared),
            Err(why) => return SlimOutcome::Kept(why),
        }
    } else {
        None
    };
    let give_up = |cleared: Option<Cleared>, why: String| {
        SlimOutcome::Skipped(match cleared {
            Some(cleared) => cleared.keep(why),
            None => why,
        })
    };

    // Nothing is derived from the stream after the cut: fold the spend first (T-o2r-10).
    let mut updated = record.clone();
    if updated.spend_usd.is_none() {
        let stream = run_dir.join(STREAM_FILE);
        if let Some(e) = unreadable(&stream) {
            return give_up(cleared, format!("could not read {STREAM_FILE}: {e}"));
        }
        updated.spend_usd = Some(spend_of_file(&stream));
    }
    if let Some(clone) = cleared.as_ref().map(Cleared::path) {
        if let Err(e) = keep_summary(view, &clone) {
            return give_up(cleared, format!("could not keep the SUMMARY: {e}"));
        }
    }
    // I-03: `pruned` first, then the deletion.
    if updated.pruned.is_none() {
        updated.pruned = Some(Pruned {
            at: rfc3339(Utc::now()),
            note: note.to_owned(),
        });
    }
    updated.kept.clear();
    if let Err(e) = write_record(run_dir, &updated) {
        return give_up(cleared, format!("could not write run.json: {e}"));
    }

    let mut notes: Vec<String> = Vec::new();
    let mut kept: Vec<KeptClone> = Vec::new();
    if let Some(cleared) = cleared {
        if let Err(why) = cleared.remove() {
            return SlimOutcome::Skipped(why);
        }
        if let Err(why) = written_meanwhile(holder) {
            notes.push(format!("kept {}: {why}", run_dir.join(WORK_DIR).display()));
            kept.push(kept_clone(WORK_DIR, &why));
        }
    }
    for (file, keep) in [
        (STREAM_FILE, STREAM_KEEP_BYTES),
        (LAUNCH_LOG, LAUNCH_KEEP_BYTES),
    ] {
        if let Err(e) = tail_cut(&run_dir.join(file), keep) {
            if e.kind() != io::ErrorKind::NotFound {
                return failed(&format!("cut {file}"), e);
            }
        }
    }

    // Resolver attempts: every clone is judged like the run's own (I-11). Once it is gone,
    // the attempts the latest resolved landing names keep their small files; with a merge
    // landing the rest are superseded and go entirely.
    let named: Vec<String> = record
        .landed
        .iter()
        .rev()
        .find(|l| l.kind == LandingKind::Merged)
        .map(|l| l.attempts.clone())
        .unwrap_or_default();
    let land = run_dir.join(LAND_DIR);
    let attempts = match fs::symlink_metadata(&land) {
        Ok(meta) if meta.file_type().is_dir() => fs::read_dir(&land).map(Some),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let attempts = match attempts {
        Ok(attempts) => attempts,
        Err(e) => {
            // Nobody knows which resolver clones are there: what was noted of them stands.
            let mut noted = record.kept.clone();
            noted.retain(|kept| kept.clone != WORK_DIR);
            noted.extend(kept);
            return match note_kept(run_dir, &updated.kept, noted) {
                Ok(()) => failed(&format!("read {LAND_DIR}"), e),
                Err(why) => SlimOutcome::Skipped(format!("read {LAND_DIR}: {e}; {why}")),
            };
        }
    };
    if let Some(attempts) = attempts {
        for entry in attempts.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_attempt = name.parse::<u32>().is_ok()
                && fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_dir());
            if is_attempt {
                if let Err(why) = remove_clone_in(project, &path, record) {
                    notes.push(format!("kept the resolver clone {LAND_DIR}/{name}: {why}"));
                    kept.push(kept_clone(&format!("{LAND_DIR}/{name}/{WORK_DIR}"), &why));
                    continue;
                }
            }
            let is_named = named.iter().any(|n| *n == format!("{LAND_DIR}/{name}"));
            let result = if is_attempt && (is_named || !merged) {
                slim_attempt(&path)
            } else {
                remove_litter(&path)
            };
            if let Err(e) = result {
                return failed(&format!("clean {LAND_DIR}/{name}"), e);
            }
        }
    }

    if !kept.is_empty() {
        notes.extend(note_kept(run_dir, &updated.kept, kept).err());
    }

    // The top level is an allowlist (I-02), an older interrupted slim's leftovers included.
    let entries = match fs::read_dir(run_dir) {
        Ok(entries) => entries,
        Err(e) => return failed("read the run dir", e),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let result = if name == REPORT_SUBDIR {
            slim_report_dir(&path)
        } else if slim_keeps(run_dir, &name) {
            Ok(())
        } else {
            remove_litter(&path)
        };
        if let Err(e) = result {
            return failed(&format!("remove {name}"), e);
        }
    }
    // I-15: a free run lock of a finished record is unlinked.
    if probe_at(&run_dir.join(RUN_LOCK_FILE)) == LockProbe::Free {
        let _ = remove_host_file(&run_dir.join(RUN_LOCK_FILE));
    }
    SlimOutcome::Slimmed {
        kept_bytes: tree_size(run_dir),
        notes,
    }
}

// ---------------------------------------------------------------- the recycle scan

/// How long a finished record is kept at the latest (I-01).
pub const RETENTION_DAYS: i64 = 30;
/// How many finished records a project keeps at the most (I-01).
pub const RETENTION_MAX_FINISHED: usize = 50;
/// An orphan run dir younger than this is never touched: the daemon creates its dir
/// before it takes its lock (T-o2r-04).
pub const ORPHAN_MIN_AGE: Duration = Duration::from_secs(3600);
/// Whether a run is dead and may be recovered (pure, D-B): the record says live, its
/// run lock is free, no landing holds its land lock and its scope, if it has one, is
/// not active. A lock probe that could not tell is [`LiveState::Unknown`] and never
/// qualifies.
pub(crate) fn is_dead(live: LiveState, land_lock_free: bool, scope: ScopeState) -> bool {
    live == LiveState::Crashed
        && land_lock_free
        && matches!(scope, ScopeState::NoScope | ScopeState::Inactive)
}

/// A finished record as the retention policy sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Aging {
    pub run_id: String,
    /// Terminal and clean: finished, not live, not landing, no clone and no
    /// `gsd-oneoff/<id>` branch. Only such a record ever ages out.
    pub clean: bool,
    pub age_days: i64,
}

/// The ids to remove (pure, I-01): of the finished records, newest first, the clean ones
/// older than `days` or beyond the newest `max`.
pub(crate) fn retention_picks(newest_first: &[Aging], days: i64, max: usize) -> Vec<String> {
    newest_first
        .iter()
        .enumerate()
        .filter(|(rank, aging)| aging.clean && (aging.age_days > days || *rank >= max))
        .map(|(_, aging)| aging.run_id.clone())
        .collect()
}

/// Whether retention could remove a record of this age at this rank (0 is the newest
/// finished one). Only then is it worth asking git about the record's branch.
pub(crate) fn past_retention(age_days: i64, rank: usize) -> bool {
    age_days > RETENTION_DAYS || rank >= RETENTION_MAX_FINISHED
}

/// Why a finished run is slimmed now, if it is (pure, D-B): its slim began (`pruned` is
/// set) and was cut short, so `leftovers` ([`has_leftovers`]) are still there, or it
/// landed and was never slimmed. A slim that began is finished with or without a landing: a
/// crash-recovered run has none. A run that a successor continues is not slimmed here: it
/// waits for a landing in its chain, which closes it out through [`contained_candidate`]
/// (quick 261103-qqm, I-03).
pub(crate) fn leftover_slim_note(record: &RunRecord, leftovers: bool) -> Option<String> {
    if let Some(pruned) = &record.pruned {
        return leftovers.then(|| pruned.note.clone());
    }
    let landing = record.landed.last()?;
    Some(match landing.kind {
        LandingKind::Merged | LandingKind::AlreadyLanded => {
            format!("removed after landing in {}", landing.detail)
        }
        LandingKind::Pushed => "removed after push".to_owned(),
    })
}

/// What one scan did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecycleReport {
    /// Dead runs finished as `crashed`.
    pub recovered: usize,
    /// Landed or pushed runs whose clone was removed.
    pub slimmed: usize,
    /// Crashed runs whose clone was removed: their commits are in their tracked branch.
    pub slimmed_crashed: usize,
    /// Finished runs found already contained in their target branch and recorded as
    /// landed (quick 261103-pd7, D-03).
    pub already_landed: usize,
    /// The run folders without a record that were looked at and kept: the id and why.
    pub kept_folders: Vec<(String, String)>,
    /// Runs whose clone was kept because something in it is not in a project branch.
    pub kept_clones: usize,
    /// Orphan run dirs removed (their work, if any, preserved first).
    pub orphans_removed: usize,
    /// Orphan run dirs whose work was tracked as `gsd-oneoff/<dirname>`.
    pub orphans_preserved: usize,
    /// Stale temp, request, inbox and lock files removed.
    pub stale_files: usize,
    /// Finished records aged out.
    pub aged_out: usize,
    /// Lines for the user: what was kept and why, what failed.
    pub warnings: Vec<String>,
}

impl RecycleReport {
    /// Record what slimming the run `id` came to. `landed`: it was merged or pushed.
    fn note_slim(&mut self, id: &str, landed: bool, outcome: SlimOutcome) {
        match outcome {
            SlimOutcome::Slimmed { notes, .. } => {
                if landed {
                    self.slimmed += 1;
                } else {
                    self.slimmed_crashed += 1;
                }
                self.warnings.extend(notes);
            }
            SlimOutcome::Kept(why) => {
                self.kept_clones += 1;
                self.warnings.push(format!("{id}: kept the clone: {why}"));
            }
            SlimOutcome::Skipped(why) => self.warnings.push(format!("{id}: {why}")),
        }
    }

    /// One line naming what was done, or `None` when nothing was.
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.recovered, "recovered {} crashed run(s)"),
            (
                self.already_landed,
                "recorded {} run(s) already in their target as landed",
            ),
            (self.slimmed, "removed the clone of {} landed run(s)"),
            (
                self.slimmed_crashed,
                "removed the clone of {} crashed run(s)",
            ),
            (self.orphans_removed, "removed {} orphan run dir(s)"),
            (self.orphans_preserved, "tracked the work of {} orphan(s)"),
            (self.stale_files, "removed {} stale file(s)"),
            (self.aged_out, "aged out {} old record(s)"),
            (self.kept_clones, "kept {} clone(s) with unpreserved work"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, text)| text.replace("{}", &n.to_string()))
        .collect();
        (!parts.is_empty()).then(|| format!("one-off cleanup: {}", parts.join(", ")))
    }

    /// Fold `other` into `self` (the TUI scans every project).
    pub fn absorb(&mut self, other: RecycleReport) {
        self.recovered += other.recovered;
        self.slimmed += other.slimmed;
        self.slimmed_crashed += other.slimmed_crashed;
        self.kept_folders.extend(other.kept_folders);
        self.already_landed += other.already_landed;
        self.kept_clones += other.kept_clones;
        self.orphans_removed += other.orphans_removed;
        self.orphans_preserved += other.orphans_preserved;
        self.stale_files += other.stale_files;
        self.aged_out += other.aged_out;
        self.warnings.extend(other.warnings);
    }
}

/// Whether a lock file may be treated as free: absent or not held.
fn lock_is_free(path: &Path) -> bool {
    matches!(probe_at(path), LockProbe::Free | LockProbe::Absent)
}

/// Scan one project's one-off directory and put it in order (quick 261103-o2r, D-B):
/// finish dead runs as `crashed` and preserve their work, slim landed runs that still
/// carry a clone, remove stale files, orphan dirs and aged-out records. Blocking and
/// cheap by default (a directory listing and lock probes; git only for a run that needs
/// it). It never touches a run whose lock could not be probed, whose land lock is held
/// or whose scope may be active, and it deletes nothing that holds work the project does
/// not have ([`judge`]).
pub fn recycle_project(project: &Path) -> RecycleReport {
    let mut report = RecycleReport::default();
    let Ok(project) = fs::canonicalize(project) else {
        return report;
    };
    let Some(project_dir) = project_dir_for(&project) else {
        return report;
    };
    if !fs::symlink_metadata(&project_dir).is_ok_and(|m| m.file_type().is_dir()) {
        return report;
    }
    let (finished, failed) =
        finish_run_removals(&project_dir, |dir, id| take_land_lock(dir, id).ok());
    report.warnings.extend(
        finished
            .iter()
            .map(|id| format!("{id}: finished its removal")),
    );
    report.warnings.extend(failed);
    let ids = run_ids_newest_first(&project_dir);
    if !ids.is_empty() {
        let lock = |dir: &Path, id: &str| try_land_lock(dir, id);
        report
            .warnings
            .extend(give_branches_back(&project, &project_dir, lock));
    }
    for id in ids {
        match read_view(&project_dir, &id) {
            Some(view) => tend_run(&project, &project_dir, &view, &mut report),
            None => tend_orphan(&project, &project_dir, &id, &mut report),
        }
    }
    age_out(&project, &project_dir, &mut report);
    report
}

/// A run with a valid record: recover it when it is dead, otherwise put a finished one
/// in order. A run whose successor has not landed keeps its clone and branch (qqm I-03); one
/// whose head a landing in its chain contains is closed out like a landed run. What git did
/// not answer about a finished run is asked again first, and a crashed run's clone is judged
/// every time, like that of a landed one.
fn tend_run(project: &Path, project_dir: &Path, view: &OneoffView, report: &mut RecycleReport) {
    let id = view.record.run_id.clone();
    let run_dir = &view.run_dir;
    if view.live == LiveState::Crashed {
        let scope = probe_scope(project, &view.record);
        let free = lock_is_free(&land_lock_path(run_dir));
        let unit = view.record.scope_unit.as_deref().unwrap_or_default();
        if is_dead(view.live, free, scope) {
            recover_dead(project, project_dir, &id, report);
        } else if let (true, Err(why)) = (free, refuse_scope(unit, scope)) {
            report.warnings.push(format!("{id}: left alone: {why}"));
        }
        return;
    }
    if view.live != LiveState::Finished || view.landing {
        return;
    }
    // qqm I-06: a finished run needs no run lock, whatever else happens to it below.
    clear_stale_run_lock(run_dir, report);
    let Some(settled) = settle_again(project, project_dir, view, report) else {
        return;
    };
    let mut view = &settled;
    if let Some(branch) = contained_candidate(project_dir, &view.record) {
        if tend_contained(project, project_dir, &id, &branch, report) {
            return;
        }
    }
    let leftovers = view.record.pruned.is_some() && has_leftovers(run_dir);
    if let Some(note) = leftover_slim_note(&view.record, leftovers) {
        let landed = !view.record.landed.is_empty();
        report.note_slim(&id, landed, slim_run(project, &id, &note));
        return;
    }
    let slimmed;
    if is_crashed_with_a_clone(view) {
        let Some(lock) = try_land_lock(run_dir, &id) else {
            return;
        };
        slim_crashed(project, project_dir, &id, report);
        drop(lock);
        let Some(now) = read_view(project_dir, &id) else {
            return;
        };
        slimmed = now;
        view = &slimmed;
    }
    tidy_finished(project, view, report);
}

/// Whether the scan judges the clone of a run that did not land: its launcher died, and no
/// other run continues it.
fn is_crashed_with_a_clone(view: &OneoffView) -> bool {
    matches!(view.record.outcome, Some(AgentOutcome::Crashed { .. }))
        && view.record.landed.is_empty()
        && view.record.pruned.is_none()
        && view.record.resumed_by.is_none()
        && has_clone_by_any_name(&view.run_dir) != Ok(false)
}

/// Slim the finished run `id` whose launcher died. The caller holds its land lock.
fn slim_crashed(project: &Path, project_dir: &Path, id: &str, report: &mut RecycleReport) {
    let Some(view) = read_view(project_dir, id).filter(|v| v.live == LiveState::Finished) else {
        return;
    };
    let slim = slim_or_note(project, &view, "removed after crash recovery", false);
    report.note_slim(id, false, slim);
}

/// Whether something about the work of a finished run is missing in its `record` that its
/// clone may tell: git gave no answer, or it said that there is nothing to land, or the
/// project has no branch with the work.
fn is_worth_settling_again(record: &RunRecord) -> bool {
    record.status == RecordStatus::Finished
        && record.pruned.is_none()
        && record.landed.is_empty()
        && (record.unknown_work().is_some()
            || record.head.is_none()
            || match record.commits {
                None => true,
                Some(n) => {
                    // The owner's discard deleted that branch.
                    let by_the_owner =
                        record.tracking_note.as_deref() == Some(NOTE_DELETED_BY_DISCARD);
                    n > 0 && record.tracked_branch.is_none() && !by_the_owner
                }
            })
}

/// Settle the finished run of `view` again when that may tell more ([`settle_work`]), under its
/// land lock. Returns the view to go on with; `None` leaves the run to the next scan, because
/// its lock is held or its folder cannot be read.
fn settle_again(
    project: &Path,
    project_dir: &Path,
    view: &OneoffView,
    report: &mut RecycleReport,
) -> Option<OneoffView> {
    let (run_dir, id) = (&view.run_dir, view.record.run_id.as_str());
    let has_nothing_to_tell = has_clone_by_any_name(run_dir) == Ok(false);
    if !is_worth_settling_again(&view.record)
        || (has_nothing_to_tell && view.record.unknown_work().is_none())
    {
        return Some(view.clone());
    }
    let lock = try_land_lock(run_dir, id)?;
    let before = read_view(project_dir, id).filter(|v| v.live == LiveState::Finished)?;
    if !is_worth_settling_again(&before.record) {
        drop(lock);
        return read_view(project_dir, id);
    }
    let mut record = before.record.clone();
    // The lock gave a clone that was set aside its name back, or that name is taken.
    match (has_clone(run_dir), has_clone_by_any_name(run_dir)) {
        (Ok(true), _) => {
            let work = run_dir.join(WORK_DIR);
            settle_work(project, run_dir, &work, id, record.mode, &mut record);
        }
        (Ok(false), Ok(false)) if record.unknown_work().is_some() => {
            let head = record.head.as_deref().map_or_else(String::new, |head| {
                format!("; its branch was at {}", &head[..head.len().min(12)])
            });
            record.tracking_note = Some(format!(
                "the clone was gone before git said what the run made{head}"
            ));
            record.unsettled = None;
            if record.commits.is_none() {
                // Without a count this is no head to land.
                record.head = None;
            }
        }
        (Err(why), _) | (_, Err(why)) => {
            report.warnings.push(format!("{id}: {why}"));
            return None;
        }
        (Ok(false), Ok(_)) => {}
    }
    if record != before.record {
        if let Err(e) = write_record(run_dir, &record) {
            report
                .warnings
                .push(format!("{id}: could not record what git said: {e}"));
            return None;
        }
        let (was, now) = (before.record.unknown_work(), record.unknown_work());
        match now {
            Some(why) if was.as_ref() != Some(&why) => report
                .warnings
                .push(format!("{id}: not settled: {}", asked_again(why))),
            None if was.is_some() => report
                .warnings
                .push(format!("{id}: settled now: {}", record.commits_text())),
            _ => {}
        }
    }
    drop(lock);
    read_view(project_dir, id)
}

/// The branch a finished run's head may already be in, if the scan should look (pure,
/// quick 261103-pd7, D-03): a finished run with commits and a recorded head, not paused,
/// not continued by another run, with no landing that put its work on the target, and a
/// recorded target branch that is no run's own. A detached or legacy target has no branch to
/// look in.
pub(crate) fn already_landed_candidate(record: &RunRecord) -> Option<String> {
    if record.status != RecordStatus::Finished
        || record.head.is_none()
        || record.unknown_work().is_some()
        || !record.commits.is_some_and(|n| n > 0)
        || record.resumed_by.is_some()
        || matches!(record.outcome, Some(AgentOutcome::Paused))
        || record.landed.iter().any(|l| l.kind.puts_work_on_target())
    {
        return None;
    }
    match record.land_target() {
        super::store::LandTarget::Branch(branch) => Some(branch).filter(|b| !is_run_branch(b)),
        super::store::LandTarget::Detached { .. } | super::store::LandTarget::Legacy => None,
    }
}

/// The branch a resumed run's work reached through a run that continues it, if the scan
/// should look (pure, quick 261103-qqm, I-02): a finished run with a recorded head that a
/// successor continues, no landing of its own that put work on the target, and a run later
/// in its chain (`successors`, in chain order) with such a landing. Returns the branch of
/// the first such landing's latest entry, when it is a plausible branch name. Every link is
/// confirmed from both sides. A pause and a commit count of 0 do not disqualify the run: once
/// the chain has landed, its clone is as dead as any landed run's. One that git has yet to
/// tell about does not qualify. A push puts nothing on a
/// project branch and so never qualifies, nor does a landing in a run's own branch.
pub(crate) fn successor_landing_branch(
    record: &RunRecord,
    successors: &[RunRecord],
) -> Option<String> {
    if record.status != RecordStatus::Finished
        || record.unknown_work().is_some()
        || record.head.is_none()
        || record.landed.iter().any(|l| l.kind.puts_work_on_target())
    {
        return None;
    }
    let mut expected = record.resumed_by.clone()?;
    let mut previous = record.run_id.as_str();
    for next in successors {
        if next.run_id != expected || next.resumed_from.as_deref() != Some(previous) {
            return None;
        }
        if let Some(landing) = next
            .landed
            .iter()
            .rev()
            .find(|l| l.kind.puts_work_on_target() && !is_run_branch(&l.detail))
        {
            return push::plausible_branch(&landing.detail).then(|| landing.detail.clone());
        }
        expected = next.resumed_by.clone()?;
        previous = next.run_id.as_str();
    }
    None
}

/// The branch the run's head may already be in, by either rule: a plain run
/// ([`already_landed_candidate`]) or a predecessor whose successor landed
/// ([`successor_landing_branch`]).
pub(crate) fn contained_candidate(project_dir: &Path, record: &RunRecord) -> Option<String> {
    already_landed_candidate(record)
        .or_else(|| successor_landing_branch(record, &resume_successors(project_dir, record)))
}

/// After the run `run_id` landed, close out every predecessor in its resume chain whose
/// head is in the branch a later run landed in (quick 261103-qqm, I-04): the same routine
/// the scan uses, with each predecessor's land lock taken without waiting (a held lock
/// leaves that predecessor to the next scan). Returns the lines to print. Never an error.
pub fn close_out_predecessors(project: &Path, run_id: &str) -> Vec<String> {
    let mut report = RecycleReport::default();
    let Some(project_dir) = project_dir_for(project) else {
        return report.warnings;
    };
    let Some(view) = read_view(&project_dir, run_id) else {
        return report.warnings;
    };
    for predecessor in resume_predecessors(&project_dir, &view.record) {
        let id = predecessor.record.run_id.clone();
        let Some(branch) = contained_candidate(&project_dir, &predecessor.record) else {
            continue;
        };
        let slimmed = report.slimmed;
        if tend_contained(project, &project_dir, &id, &branch, &mut report)
            && report.slimmed > slimmed
        {
            report.warnings.push(format!("{id}: removed its clone"));
        }
    }
    report.warnings
}

/// Record the run `id` as already landed when its head is an ancestor of `branch`'s tip,
/// then slim it and delete its tracked branch (pd7 D-03). Takes the land lock without
/// waiting. `branch` is the name as recorded ([`recorded_branch`]). Returns `true` when the
/// run was dealt with this scan (recorded, or its lock is held by a landing or push),
/// `false` when it is not contained and the normal tidy applies.
fn tend_contained(
    project: &Path,
    project_dir: &Path,
    id: &str,
    branch: &str,
    report: &mut RecycleReport,
) -> bool {
    let Some(view) = read_view(project_dir, id) else {
        return false;
    };
    let Some(head) = view.record.head.clone() else {
        return false;
    };
    let read = recorded_branch(project, branch).and_then(|target| {
        let tip = ref_commit(project, &format!("refs/heads/{target}"))?;
        Ok((target, tip))
    });
    let (target, tip) = match read {
        Ok((target, Some(tip))) if !is_run_branch(&target) => (target, tip),
        Ok(_) => return false,
        // Nothing is known about the project's branches: this run waits for the next scan.
        Err(why) => {
            report.warnings.push(format!("{id}: {why}"));
            return true;
        }
    };
    match is_in(project, &head, &tip) {
        Ok(true) => {}
        Ok(false) => return false,
        Err(why) => {
            report.warnings.push(format!("{id}: {why}"));
            return true;
        }
    }
    match held_by(project, &target) {
        Ok(None) => {}
        // The end of the rebase or bisect decides where the branch goes.
        Ok(Some(_)) => return false,
        Err(why) => {
            report.warnings.push(format!("{id}: {why}"));
            return true;
        }
    }
    let Some(lock) = try_land_lock(&view.run_dir, id) else {
        return true;
    };
    // Judged again under the lock: the run and the branch may have changed.
    let Some(view) = read_view(project_dir, id) else {
        return true;
    };
    let Ok(Some(tip)) = ref_commit(project, &format!("refs/heads/{target}")) else {
        return true;
    };
    if view.live != LiveState::Finished
        || contained_candidate(project_dir, &view.record).as_deref() != Some(branch)
    {
        return true;
    }
    let mut record = view.record.clone();
    if let Err(why) = record_already_landed(project, &view.run_dir, &mut record, &target, &tip) {
        report.warnings.push(format!("{id}: {why}"));
        return true;
    }
    report.already_landed += 1;
    report.warnings.push(format!(
        "{id}: its head is already in {target}; recorded as landed"
    ));
    if let Some(view) = read_view(project_dir, id) {
        let note = format!("removed after landing in {target}");
        report.note_slim(id, true, slim_or_note(project, &view, &note, true));
    }
    drop(lock);
    true
}

/// Remove the free `run.lock` of a finished run (quick 261103-qqm, I-06): the launcher
/// unlinks its own at the end of a run, and an older run left it behind. Only a lock that
/// probes as free goes; a held, unprobeable or absent one is left alone. A symlink is
/// removed as a link.
fn clear_stale_run_lock(run_dir: &Path, report: &mut RecycleReport) {
    let path = run_dir.join(RUN_LOCK_FILE);
    if probe_at(&path) == LockProbe::Free && remove_host_file(&path).is_ok() {
        report.stale_files += 1;
    }
}

/// Delete the tracked branch a landing left behind: it was checked out somewhere, or an
/// older version could not delete it. The record is read again, because the caller holds
/// the land lock now. A run without such a branch starts no git process.
fn clear_leftover_branch(project: &Path, view: &OneoffView, report: &mut RecycleReport) {
    let id = &view.record.run_id;
    let Ok(before) = read_record(&view.run_dir) else {
        return;
    };
    let landing = before
        .landed
        .iter()
        .rev()
        .find(|l| l.kind.puts_work_on_target());
    let (Some(landing), Some(head), Some(_)) = (landing, &before.head, &before.tracked_branch)
    else {
        return;
    };
    let target = match recorded_branch(project, &landing.detail) {
        Ok(target) => target,
        Err(why) => {
            report.warnings.push(format!("{id}: {why}"));
            return;
        }
    };
    let mut record = before.clone();
    let left = clear_tracking_after_landing(project, id, head, &target, &mut record);
    if record == before {
        return;
    }
    if let Err(e) = write_record(&view.run_dir, &record) {
        report.warnings.push(format!(
            "{id}: could not record what became of its tracked branch: {e}"
        ));
    } else if left.is_none() && record.tracking_note.as_deref() == Some(NOTE_DELETED_AFTER_LANDING)
    {
        report
            .warnings
            .push(format!("{id}: deleted its tracked branch"));
    }
}

/// Stale small files of a finished run that keeps its clone, the resolver clones of its
/// failed attempts that hold nothing the project lacks (I-11), and the tracked branch a
/// landing left behind. Under the land lock.
fn tidy_finished(project: &Path, view: &OneoffView, report: &mut RecycleReport) {
    let run_dir = &view.run_dir;
    let id = &view.record.run_id;
    let Ok(_lock) = take_land_lock(run_dir, id) else {
        return;
    };
    clear_leftover_branch(project, view, report);
    let removed = std::cell::Cell::new(0_usize);
    let remove = |path: &Path| {
        if fs::symlink_metadata(path).is_ok() && remove_litter(path).is_ok() {
            removed.set(removed.get() + 1);
        }
    };
    if let Ok(entries) = fs::read_dir(run_dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(".tmp") {
                remove(&entry.path());
            }
        }
    }
    remove(&run_dir.join(INBOX_DIR));
    // Left by a launcher that died while it closed the inbox.
    remove(&run_dir.join(INBOX_CLOSED_DIR));
    // A stop request left in a finished run's dir is stale: nothing is left to stop.
    if super::cancel::read_request(run_dir)
        .ok()
        .flatten()
        .is_some()
    {
        super::cancel::clear_request(run_dir);
        removed.set(removed.get() + 1);
    }
    let land = run_dir.join(LAND_DIR);
    if super::cancel::read_request(&land).ok().flatten().is_some() {
        super::cancel::clear_request(&land);
        removed.set(removed.get() + 1);
    }
    let mut kept: Vec<KeptClone> = view.record.kept.clone();
    kept.retain(|kept| kept.clone == WORK_DIR);
    let attempts = match fs::read_dir(&land) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            report
                .warnings
                .push(format!("{id}: could not read {}: {e}", land.display()));
            // Nobody knows which resolver clones are there: what was noted of them stands.
            kept.clone_from(&view.record.kept);
            None
        }
    };
    for entry in attempts.into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.parse::<u32>().is_err() || !is_real_dir(&entry.path()) {
            continue;
        }
        match remove_clone_in(project, &entry.path(), &view.record) {
            Ok(true) => removed.set(removed.get() + 1),
            Ok(false) => {}
            Err(why) => {
                kept.push(kept_clone(&format!("{LAND_DIR}/{name}/{WORK_DIR}"), &why));
                report
                    .warnings
                    .push(format!("{id}: kept the resolver clone {name}: {why}"));
            }
        }
    }
    if let Err(why) = note_kept(run_dir, &view.record.kept, kept) {
        report.warnings.push(format!("{id}: {why}"));
    }
    report.stale_files += removed.get();
}

/// Finish a dead run as `crashed`, preserve its work and slim it (D-B). Everything runs
/// under the run's land lock, and the death is judged again under it.
fn recover_dead(project: &Path, project_dir: &Path, id: &str, report: &mut RecycleReport) {
    let run_dir = project_dir.join(id);
    let Ok(lock) = take_land_lock(&run_dir, id) else {
        return;
    };
    let Some(view) = read_view(project_dir, id) else {
        return;
    };
    // `view.landing` is our own lock; the run lock and the scope are what matter.
    if !is_dead(view.live, true, probe_scope(project, &view.record)) {
        return;
    }
    let run = Run {
        id,
        record: Some(&view.record),
    };
    if let Err(in_use) = nobody_works_in(project, run, &run_dir, &[]) {
        report
            .warnings
            .push(format!("{id}: left alone: {}", in_use.why));
        return;
    }
    // The lock gave a clone that was set aside its name back, or that name is taken.
    let clone = match (has_clone(&run_dir), has_clone_by_any_name(&run_dir)) {
        (Ok(true), _) => true,
        (Ok(false), Ok(false)) => false,
        (Err(why), _) | (_, Err(why)) => {
            report.warnings.push(format!("{id}: left alone: {why}"));
            return;
        }
        (Ok(false), Ok(true)) => {
            let aside = run_dir.join(ASIDE_DIR);
            report.warnings.push(format!(
                "{id}: left alone: its clone is at {}",
                aside.display()
            ));
            return;
        }
    };
    let mut record = view.record.clone();
    let was = if record.status == RecordStatus::Preparing {
        "preparing"
    } else {
        "running"
    };
    let outcome = AgentOutcome::Crashed {
        detail: format!("the launcher died while the run was {was}"),
    };
    match read_validated(&run_dir.join(REPORT_SUBDIR).join(REPORT_FILE)) {
        Ok(agent_report) => {
            record.report = Some(agent_report);
            record.report_source = Some(ReportSource::Agent);
        }
        Err(_) => {
            record.report = Some(synthesize(
                &outcome,
                record.max_budget_usd,
                record.cap_minutes,
            ));
            record.report_source = Some(ReportSource::Synthesized {
                reason: "the launcher died before the run finished".to_owned(),
            });
        }
    }
    record.outcome = Some(outcome);
    record.status = RecordStatus::Finished;
    record.ended_at = Some(rfc3339(Utc::now()));
    record
        .warnings
        .push("the launcher died before the run finished; recovered by a later scan".to_owned());
    let stream = run_dir.join(STREAM_FILE);
    if let Some(e) = unreadable(&stream) {
        record.warnings.push(format!(
            "its stream could not be read, so its spend is not counted: {e}"
        ));
    }
    record.spend_usd = Some(record.spend_usd.unwrap_or(0.0) + spend_of_file(&stream));
    if clone {
        let work = run_dir.join(WORK_DIR);
        settle_work(project, &run_dir, &work, id, record.mode, &mut record);
    } else {
        record.tracking_note = Some("no clone: nothing to track".to_owned());
    }
    if let Err(e) = write_record(&run_dir, &record) {
        report
            .warnings
            .push(format!("{id}: could not record the crash: {e}"));
        return;
    }
    report.recovered += 1;
    slim_crashed(project, project_dir, id, report);
    drop(lock);
}

/// The newest of the modification times of `paths` that exist.
fn newest_mtime(paths: &[PathBuf]) -> Option<SystemTime> {
    paths
        .iter()
        .filter_map(|p| fs::symlink_metadata(p).ok()?.modified().ok())
        .max()
}

/// A run-id-named directory without a `run.json` (I-10): left alone while any lock in it
/// is held or it is younger than an hour; otherwise its work is preserved as
/// `gsd-oneoff/<dirname>` (behind the planted-file gate) and the directory removed. A
/// directory whose work cannot be preserved is kept and a warning says why. A directory
/// that has a `run.json` this build cannot read is a run, not an orphan: nothing in it is
/// touched, and a warning names the file.
fn tend_orphan(project: &Path, project_dir: &Path, id: &str, report: &mut RecycleReport) {
    let dir = project_dir.join(id);
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_dir()) {
        return;
    }
    if !matches!(
        fs::symlink_metadata(dir.join(RUN_FILE)),
        Err(e) if e.kind() == io::ErrorKind::NotFound
    ) {
        // Readable by now: the run was starting when the scan first looked.
        if let Err(why) = read_record(&dir) {
            report.warnings.push(format!(
                "{id}: kept the run dir: its record cannot be read: {why}"
            ));
        }
        return;
    }
    let locks = [
        dir.join(RUN_LOCK_FILE),
        dir.join(LAND_LOCK_FILE),
        project_dir.join(super::LOCK_FILE),
    ];
    // Older versions held one lock per project instead of a run lock: it judges a dir without
    // a run lock of its own.
    let judged = match fs::symlink_metadata(&locks[0]) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => &locks[1..],
        _ => &locks[..2],
    };
    if !judged.iter().all(|l| lock_is_free(l)) {
        return;
    }
    let newest = newest_mtime(&[dir.clone(), dir.join(RUN_LOCK_FILE), dir.join(LAUNCH_LOG)]);
    let old_enough = newest
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > ORPHAN_MIN_AGE);
    if !old_enough {
        return;
    }
    let made = fs::metadata(&dir).and_then(|m| m.modified());
    let Some(lock) = try_land_lock(&dir, id) else {
        return;
    };
    remove_orphan(project, project_dir, id, report);
    drop(lock);
    // The lock file came and went: without this a kept orphan would look young again.
    if let (Ok(made), Ok(dir)) = (made, fs::File::open(&dir)) {
        let _ = dir.set_modified(made);
    }
}

/// Preserve the commits of the orphan `id` in the project and remove it, or say why it
/// stays. Under its land lock.
fn remove_orphan(project: &Path, project_dir: &Path, id: &str, report: &mut RecycleReport) {
    let dir = project_dir.join(id);
    let mut keep = |why: &str| {
        report.kept_folders.push((id.to_owned(), why.to_owned()));
        report
            .warnings
            .push(format!("{id}: kept the orphan dir: {why}"));
    };
    let work = dir.join(WORK_DIR);
    let has_clone = match has_clone(&dir) {
        Ok(has_clone) => has_clone,
        Err(why) => return keep(&why),
    };
    if has_clone {
        let findings = git_relevant_planted(&dir, &work);
        if !findings.is_empty() {
            return keep(&format!(
                "{} git-relevant planted finding(s) in its clone",
                findings.len()
            ));
        }
        let git = |args: &[&str]| push::git_in_clone(&work, args, push::GIT_QUICK);
        let tip = match ref_commits_with(&git, &[&tracked_ref(id)]) {
            Ok(found) => found.into_iter().next().flatten(),
            Err(why) => return keep(&why),
        };
        if let Some(tip) = tip.filter(|tip| !in_a_branch(project, tip)) {
            match track_branch(project, &work, id, &tip) {
                Ok(_) => report.orphans_preserved += 1,
                Err(why) => return keep(&why),
            }
        }
    }
    let run = Run { id, record: None };
    let subject = Subject::RunDir { project_dir, run };
    match judge(project, subject, Authority::Proof) {
        Err(why) => keep(&why),
        Ok(cleared) => match cleared.remove() {
            Ok(()) => report.orphans_removed += 1,
            Err(why) => keep(&why),
        },
    }
}

/// Whether a branch or tag of `project` has `commit`. `false` when git cannot say.
fn in_a_branch(project: &Path, commit: &str) -> bool {
    let args = [
        "rev-list",
        "--max-count=1",
        commit,
        "--not",
        "--branches",
        "--tags",
    ];
    let outside = push::git_in(project, &args, push::GIT_QUICK);
    outside.success && outside.stdout.is_empty()
}

/// Retention (I-01): finished records that are terminal and clean age out after
/// [`RETENTION_DAYS`] days or beyond the newest [`RETENTION_MAX_FINISHED`].
fn age_out(project: &Path, project_dir: &Path, report: &mut RecycleReport) {
    let now = Utc::now();
    // A branch that cannot be read may be there: the record stays.
    let has_no_branch = |id: &str| matches!(run_branch(project, id), Ok(None));
    let agings: Vec<Aging> = read_runs_in(project_dir, None)
        .into_iter()
        .filter(|v| v.live == LiveState::Finished)
        .enumerate()
        .map(|(rank, v)| {
            let id = v.record.run_id.clone();
            let stamp = v.record.ended_at.as_deref().unwrap_or(&v.record.started_at);
            let age_days = chrono::DateTime::parse_from_rfc3339(stamp)
                .map(|t| (now - t.with_timezone(&Utc)).num_days())
                .unwrap_or(0);
            // git is asked last, and only about a record that could go.
            let clean = past_retention(age_days, rank)
                && !v.landing
                && v.record.unsettled.is_none()
                && has_clone_by_any_name(&v.run_dir) == Ok(false)
                && has_no_branch(&id);
            Aging {
                run_id: id,
                clean,
                age_days,
            }
        })
        .collect();
    for id in retention_picks(&agings, RETENTION_DAYS, RETENTION_MAX_FINISHED) {
        let run_dir = project_dir.join(&id);
        step("take the lock of an old record");
        let Ok(_lock) = take_land_lock(&run_dir, &id) else {
            continue;
        };
        // Looked at again under the lock: the run may have come to life since the listing.
        let Some(view) = read_view(project_dir, &id).filter(|v| v.live == LiveState::Finished)
        else {
            continue;
        };
        let run = Run {
            id: &id,
            record: Some(&view.record),
        };
        let subject = Subject::RunDir { project_dir, run };
        match judge(project, subject, Authority::Proof).and_then(Cleared::remove) {
            Ok(()) => report.aged_out += 1,
            Err(why) => report
                .warnings
                .push(format!("{id}: kept the old run folder: {why}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::occupants::{scope_state_from, stand_in};
    use super::super::{Mode, BRANCH_PREFIX};
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// What the rule says about the clone `<holder>/work`.
    fn clone_preserved(
        project: &Path,
        holder: &Path,
        clone: &Path,
        base: Option<&str>,
    ) -> Result<(), String> {
        assert_eq!(clone, holder.join(WORK_DIR));
        let run = Run {
            id: "oneoff-20260101-100000",
            record: None,
        };
        let subject = Subject::Clone { holder, run, base };
        judge(project, subject, Authority::Proof).map(|_| ())
    }

    #[test]
    fn the_tail_cut_keeps_the_last_bytes_from_a_line_start_behind_a_marker() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("stream.jsonl");
        let lines: Vec<String> = (0..50).map(|i| format!("line-{i:03}-xxxxxxxx")).collect();
        let text = format!("{}\n", lines.join("\n"));
        fs::write(&path, &text).unwrap();
        let dropped = tail_cut(&path, 100).unwrap().expect("cut");
        let cut = fs::read_to_string(&path).unwrap();
        let mut rows = cut.lines();
        let marker = rows.next().unwrap();
        assert_eq!(
            marker,
            format!("{{\"type\":\"gsdmm_truncated\",\"dropped_bytes\":{dropped}}}")
        );
        let kept: Vec<&str> = rows.collect();
        assert!(kept.iter().all(|l| l.starts_with("line-")), "{kept:?}");
        assert_eq!(kept.last().copied(), Some(lines[49].as_str()));
        let kept_bytes: usize = kept.iter().map(|l| l.len() + 1).sum();
        assert!(kept_bytes <= 100, "{kept_bytes}");
        assert_eq!(dropped as usize + kept_bytes, text.len());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_short_file_or_a_symlink_is_left_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        let short = dir.path().join("short.log");
        fs::write(&short, "a\nb\n").unwrap();
        assert_eq!(tail_cut(&short, 100).unwrap(), None);
        assert_eq!(fs::read_to_string(&short).unwrap(), "a\nb\n");
        let big = dir.path().join("big.log");
        fs::write(&big, "x\n".repeat(500)).unwrap();
        let link = dir.path().join("link.log");
        std::os::unix::fs::symlink(&big, &link).unwrap();
        assert_eq!(tail_cut(&link, 10).unwrap(), None);
        assert_eq!(fs::read_to_string(&big).unwrap(), "x\n".repeat(500));
    }

    /// The repo's own hardened git, with a fixed identity (no `Command` here: process
    /// spawns are confined to the launcher's seam).
    fn git(dir: &Path, args: &[&str]) -> String {
        let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
        full.extend_from_slice(args);
        let run = push::git_in(dir, &full, push::GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
        run.stdout
    }

    /// A project with one commit, a clone of it in `<run>/work`, and the run dir.
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, String) {
        let root = tempfile::TempDir::new().unwrap();
        let project = root.path().join("project");
        fs::create_dir(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        fs::write(project.join("a.txt"), "a").unwrap();
        fs::write(project.join(".gitignore"), "cache/\n").unwrap();
        git(&project, &["add", "-A"]);
        git(&project, &["commit", "-qm", "init"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        let run_dir = root.path().join("run");
        fs::create_dir(&run_dir).unwrap();
        let clone = run_dir.join("work");
        git(
            root.path(),
            &[
                "clone",
                "-q",
                "--no-hardlinks",
                &project.display().to_string(),
                &clone.display().to_string(),
            ],
        );
        // A baseline of the clone, so the planted gate runs in normal (not strict) mode.
        push::planted::save_baseline_if_absent(&run_dir, &push::planted::snapshot(&clone)).unwrap();
        (root, project, run_dir, clone, base)
    }

    #[test]
    fn a_clone_with_a_commit_outside_the_project_is_kept_and_a_contained_one_is_not() {
        let (_root, project, run_dir, clone, base) = fixture();
        // Nothing beyond the base: preserved.
        assert_eq!(
            clone_preserved(&project, &run_dir, &clone, Some(&base)),
            Ok(())
        );
        // A commit on the clone's work branch that no project branch has.
        git(&clone, &["switch", "-q", "-c", "gsd-oneoff/x"]);
        fs::write(clone.join("b.txt"), "b").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-qm", "work"]);
        let why = clone_preserved(&project, &run_dir, &clone, Some(&base)).unwrap_err();
        assert!(why.contains("not in any branch of the project"), "{why}");
        // Tracked in the project: preserved.
        git(
            &project,
            &[
                "fetch",
                "-q",
                &clone.display().to_string(),
                "refs/heads/gsd-oneoff/x:refs/heads/gsd-oneoff/x",
            ],
        );
        assert_eq!(
            clone_preserved(&project, &run_dir, &clone, Some(&base)),
            Ok(())
        );
    }

    #[test]
    fn a_planted_file_keeps_the_clone() {
        let (_root, project, run_dir, clone, base) = fixture();
        fs::write(clone.join(".gitattributes"), "* filter=x\n").unwrap();
        let why = clone_preserved(&project, &run_dir, &clone, Some(&base)).unwrap_err();
        assert!(why.contains("planted"), "{why}");
    }

    #[test]
    fn settling_a_clone_with_a_finding_reads_it_and_notes_the_finding() {
        let (_root, project, run_dir, clone, base) = fixture();
        let mut record = super::super::store::tests::record();
        record.base = Some(base);
        let id = record.run_id.clone();
        git(
            &clone,
            &["switch", "-q", "-c", &format!("{BRANCH_PREFIX}{id}")],
        );
        fs::write(clone.join("b.txt"), "b").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-qm", "work"]);
        fs::write(clone.join(".gitattributes"), "* text=auto\n").unwrap();
        settle_work(&project, &run_dir, &clone, &id, Mode::Quick, &mut record);
        let head = git(&clone, &["rev-parse", "HEAD"]);
        assert_eq!(record.head.as_ref(), Some(&head));
        assert_eq!(record.commits, Some(1));
        assert_eq!(record.changed_files, ["b.txt"]);
        assert_eq!(record.tracked_branch, Some(tracked_ref(&id)));
        assert_eq!(record.tracking_note, None);
        assert_eq!(ref_commit(&project, &tracked_ref(&id)), Ok(Some(head)));
        let [note] = &record.warnings[..] else {
            panic!("{:?}", record.warnings);
        };
        assert!(note.contains("created .gitattributes"), "{note}");
        // Settling again changes nothing, and without the file the note goes.
        let before = record.clone();
        settle_work(&project, &run_dir, &clone, &id, Mode::Quick, &mut record);
        assert_eq!(record, before);
        fs::remove_file(clone.join(".gitattributes")).unwrap();
        settle_work(&project, &run_dir, &clone, &id, Mode::Quick, &mut record);
        assert_eq!(record.warnings, [""; 0]);
    }

    #[test]
    fn sizes_read_in_kib_and_mib() {
        assert_eq!(human_size(0), "1 KiB");
        assert_eq!(human_size(2048), "2 KiB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.0 MiB");
    }

    // ------------------------------------------------------------ the recycle scan

    #[test]
    fn only_a_dead_run_is_recovered() {
        let free = |live, land_free, scope| is_dead(live, land_free, scope);
        assert!(free(LiveState::Crashed, true, ScopeState::NoScope));
        assert!(free(LiveState::Crashed, true, ScopeState::Inactive));
        // A probe that could not tell, a held land lock, an active, unprobeable or
        // mismatched scope, and a finished run are never touched.
        assert!(!free(LiveState::Unknown, true, ScopeState::NoScope));
        assert!(!free(LiveState::Crashed, false, ScopeState::NoScope));
        assert!(!free(LiveState::Crashed, true, ScopeState::Active));
        assert!(!free(LiveState::Crashed, true, ScopeState::Unprobeable));
        assert!(!free(LiveState::Finished, true, ScopeState::NoScope));
        assert!(!free(LiveState::Running, true, ScopeState::NoScope));
        assert!(!free(LiveState::Preparing, true, ScopeState::NoScope));
    }

    #[test]
    fn the_scope_probe_reads_systemctl_words_and_distrusts_anything_else() {
        for active in ["active", "activating\n", "deactivating", "reloading"] {
            assert_eq!(
                scope_state_from(Some(active)),
                ScopeState::Active,
                "{active}"
            );
        }
        for gone in ["inactive\n", "failed"] {
            assert_eq!(scope_state_from(Some(gone)), ScopeState::Inactive, "{gone}");
        }
        assert_eq!(scope_state_from(Some("")), ScopeState::Unprobeable);
        assert_eq!(scope_state_from(Some("what")), ScopeState::Unprobeable);
        assert_eq!(scope_state_from(None), ScopeState::Unprobeable);
    }

    #[test]
    fn a_scope_unit_that_is_not_this_runs_is_never_probed() {
        let mut record = super::super::store::tests::record();
        assert_eq!(probe_scope(Path::new("/p"), &record), ScopeState::NoScope);
        record.scope_unit = Some("--user-evil.scope".to_owned());
        assert_eq!(
            probe_scope(Path::new("/p"), &record),
            ScopeState::Unprobeable
        );
    }

    fn aging(id: &str, clean: bool, age_days: i64) -> Aging {
        Aging {
            run_id: id.to_owned(),
            clean,
            age_days,
        }
    }

    #[test]
    fn retention_ages_out_only_clean_records_by_age_or_rank() {
        let list = [
            aging("a", true, 1),
            aging("b", false, 90),
            aging("c", true, 31),
            aging("d", true, 2),
            aging("e", false, 3),
            aging("f", true, 4),
        ];
        // Old and clean: c. Beyond the newest 3 and clean: d?, f (index 3 and 5), never e.
        assert_eq!(retention_picks(&list, 30, 100), ["c"]);
        assert_eq!(retention_picks(&list, 30, 3), ["c", "d", "f"]);
        // A record with a clone or a branch (not clean) is never picked, however old.
        assert!(retention_picks(&[aging("x", false, 400)], 30, 0).is_empty());
    }

    #[test]
    fn only_old_or_surplus_records_are_checked_for_a_branch() {
        assert!(!past_retention(1, 0));
        assert!(!past_retention(RETENTION_DAYS, 0));
        assert!(past_retention(RETENTION_DAYS + 1, 0));
        assert!(!past_retention(1, RETENTION_MAX_FINISHED - 1));
        assert!(past_retention(1, RETENTION_MAX_FINISHED));
    }

    #[test]
    fn a_landed_run_that_still_has_a_clone_is_slimmed_and_an_unlanded_one_is_not() {
        let mut record = super::super::store::tests::record();
        assert_eq!(leftover_slim_note(&record, true), None, "unlanded");
        record.landed.push(super::super::store::Landing::plain(
            LandingKind::Merged,
            "2026-11-03T10:00:00Z".to_owned(),
            "main".to_owned(),
        ));
        assert_eq!(
            leftover_slim_note(&record, true).as_deref(),
            Some("removed after landing in main")
        );
        // Landed before this change: no clone, never pruned -> the record is marked.
        assert!(leftover_slim_note(&record, false).is_some());
        // Pruned and clean: nothing to do; pruned with leftovers: finish the slim.
        record.pruned = Some(Pruned {
            at: "t".to_owned(),
            note: "n".to_owned(),
        });
        assert_eq!(leftover_slim_note(&record, false), None);
        assert!(leftover_slim_note(&record, true).is_some());
        // qqm I-03: a resumed run waits for its successor's landing, whatever its
        // tracked branch says.
        let mut resumed = super::super::store::tests::record();
        resumed.resumed_by = Some("oneoff-20261103-150000".to_owned());
        assert_eq!(leftover_slim_note(&resumed, true), None);
    }

    #[test]
    fn the_report_names_what_was_done_and_nothing_when_idle() {
        let mut report = RecycleReport::default();
        assert_eq!(report.summary(), None);
        report.recovered = 1;
        report.slimmed = 2;
        report.kept_clones = 1;
        let text = report.summary().unwrap();
        assert!(text.contains("recovered 1 crashed run(s)"), "{text}");
        assert!(
            text.contains("removed the clone of 2 landed run(s)"),
            "{text}"
        );
        assert!(text.contains("kept 1 clone(s)"), "{text}");
        let other = RecycleReport {
            aged_out: 3,
            warnings: vec!["w".to_owned()],
            ..RecycleReport::default()
        };
        report.absorb(other);
        assert_eq!(report.aged_out, 3);
        assert_eq!(report.warnings, ["w"]);
    }

    /// A finished, landed record of a run whose clone is `<run_dir>/work`.
    fn landed_view(run_dir: &Path, base: &str) -> OneoffView {
        let mut record = super::super::store::tests::record();
        record.status = RecordStatus::Finished;
        record.base = Some(base.to_owned());
        record.head = Some(base.to_owned());
        record.commits = Some(0);
        record.landed.push(super::super::store::Landing::plain(
            LandingKind::Merged,
            "2026-11-03T10:00:00Z".to_owned(),
            "main".to_owned(),
        ));
        OneoffView {
            record,
            live: LiveState::Finished,
            run_dir: run_dir.to_path_buf(),
            landing: false,
            land_attempts: Vec::new(),
            summary_file: None,
            clones: Vec::new(),
            successor_blocks: false,
        }
    }

    #[test]
    fn slimming_refuses_a_clone_whose_commits_are_not_in_the_project() {
        let (_root, project, run_dir, clone, base) = fixture();
        git(&clone, &["switch", "-q", "-c", "gsd-oneoff/x"]);
        fs::write(clone.join("b.txt"), "b").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-qm", "work"]);
        fs::write(run_dir.join("stream.jsonl"), "{}\n").unwrap();
        let view = landed_view(&run_dir, &base);
        let outcome = slim_locked(&project, &view, "removed after landing in main", true);
        assert!(matches!(outcome, SlimOutcome::Kept(_)), "{outcome:?}");
        assert!(clone.join("b.txt").is_file(), "nothing was deleted");
        assert!(!run_dir.join("run.json").exists(), "nothing was written");
        // Once the work is in a project branch the same call slims the run.
        git(
            &project,
            &[
                "fetch",
                "-q",
                &clone.display().to_string(),
                "refs/heads/gsd-oneoff/x:refs/heads/gsd-oneoff/x",
            ],
        );
        let outcome = slim_locked(&project, &view, "removed after landing in main", true);
        assert!(
            matches!(outcome, SlimOutcome::Slimmed { .. }),
            "{outcome:?}"
        );
        assert!(!clone.exists());
        assert!(run_dir.join("stream.jsonl").is_file());
        let kept = super::super::store::read_record(&run_dir).unwrap();
        assert!(kept.pruned.is_some());
    }

    #[test]
    fn a_run_that_has_not_landed_is_not_slimmed_unless_recovering() {
        let (_root, project, run_dir, _clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        view.record.landed.clear();
        assert!(matches!(
            slim_locked(&project, &view, "n", true),
            SlimOutcome::Skipped(_)
        ));
        assert!(matches!(
            slim_locked(&project, &view, "n", false),
            SlimOutcome::Slimmed { .. }
        ));
    }

    #[test]
    fn an_interrupted_slim_is_finished_by_a_later_scan() {
        let (_root, project, run_dir, clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        // A crash-recovered run: slimmed without a landing, and cut short after its clone
        // was renamed and partly deleted.
        view.record.landed.clear();
        view.record.pruned = Some(Pruned {
            at: "t".to_owned(),
            note: "removed after crash recovery".to_owned(),
        });
        fs::rename(&clone, run_dir.join(REMOVING_DIR)).unwrap();
        fs::remove_dir_all(run_dir.join("work.removing/.git")).unwrap();
        fs::create_dir(run_dir.join("agent-config")).unwrap();
        fs::write(run_dir.join("stream.jsonl"), "{}\n").unwrap();
        assert!(has_leftovers(&run_dir));
        let note = leftover_slim_note(&view.record, has_leftovers(&run_dir));
        assert_eq!(note.as_deref(), Some("removed after crash recovery"));
        let outcome = slim_locked(&project, &view, "removed after crash recovery", true);
        assert!(
            matches!(outcome, SlimOutcome::Slimmed { .. }),
            "{outcome:?}"
        );
        let mut names: Vec<String> = fs::read_dir(&run_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["run.json", "stream.jsonl"]);
        assert_eq!(
            leftover_slim_note(&view.record, has_leftovers(&run_dir)),
            None
        );
    }

    #[test]
    fn a_pruned_run_with_an_intact_clone_is_judged_again() {
        let (_root, project, run_dir, clone, base) = fixture();
        git(&clone, &["switch", "-q", "-c", "gsd-oneoff/x"]);
        fs::write(clone.join("b.txt"), "b").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-qm", "work"]);
        let mut view = landed_view(&run_dir, &base);
        view.record.pruned = Some(Pruned {
            at: "t".to_owned(),
            note: "n".to_owned(),
        });
        let outcome = slim_locked(&project, &view, "n", true);
        assert!(matches!(outcome, SlimOutcome::Kept(_)), "{outcome:?}");
        assert!(clone.join("b.txt").is_file(), "nothing was deleted");
        assert!(run_dir.join("planted-baseline.json").is_file());
    }

    #[test]
    fn an_attempts_half_deleted_clone_goes_without_a_second_look() {
        let (_root, project, run_dir, _clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        view.record.landed.clear();
        let attempt = run_dir.join("land/1");
        fs::create_dir_all(attempt.join("work.removing/src")).unwrap();
        fs::write(attempt.join("launch.log"), "x\n").unwrap();
        let mut report = RecycleReport::default();
        tidy_finished(&project, &view, &mut report);
        assert!(!attempt.join(REMOVING_DIR).exists());
        assert!(attempt.join("launch.log").is_file());
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn a_resolver_clone_of_an_unlanded_run_goes_only_when_its_commits_are_preserved() {
        let (_root, project, run_dir, _clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        view.record.landed.clear();
        let attempt = run_dir.join("land/1");
        fs::create_dir_all(&attempt).unwrap();
        let land_clone = attempt.join("work");
        git(
            &run_dir,
            &[
                "clone",
                "-q",
                "--no-hardlinks",
                &project.display().to_string(),
                &land_clone.display().to_string(),
            ],
        );
        push::planted::save_baseline_if_absent(
            &run_dir,
            &push::planted::snapshot(&run_dir.join("work")),
        )
        .unwrap();
        // The attempt's merge commit exists only in the land clone.
        fs::write(land_clone.join("m.txt"), "merge").unwrap();
        git(&land_clone, &["add", "-A"]);
        git(&land_clone, &["commit", "-qm", "merge"]);
        let mut report = RecycleReport::default();
        tidy_finished(&project, &view, &mut report);
        assert!(land_clone.is_dir(), "an unpreserved commit keeps the clone");
        assert!(report.warnings.iter().any(|w| w.contains("resolver clone")));
        // Reset the attempt to the project's commit: nothing is lost, the clone goes
        // and the attempt dir stays.
        git(&land_clone, &["reset", "-q", "--hard", &base]);
        git(&land_clone, &["reflog", "expire", "--expire=now", "--all"]);
        tidy_finished(&project, &view, &mut report);
        assert!(!land_clone.exists());
        assert!(attempt.is_dir());
    }

    #[test]
    fn a_resolver_clone_goes_once_its_commit_is_on_a_project_branch() {
        // pd7 D-04: the verdict is judged afresh on every scan, never stored.
        let (_root, project, run_dir, _clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        view.record.landed.clear();
        let attempt = run_dir.join("land/1");
        fs::create_dir_all(&attempt).unwrap();
        let land_clone = attempt.join("work");
        git(
            &run_dir,
            &[
                "clone",
                "-q",
                "--no-hardlinks",
                &project.display().to_string(),
                &land_clone.display().to_string(),
            ],
        );
        push::planted::save_baseline_if_absent(
            &run_dir,
            &push::planted::snapshot(&run_dir.join("work")),
        )
        .unwrap();
        fs::write(land_clone.join("m.txt"), "merge").unwrap();
        git(&land_clone, &["add", "-A"]);
        git(&land_clone, &["commit", "-qm", "merge"]);
        let mut first = RecycleReport::default();
        tidy_finished(&project, &view, &mut first);
        assert!(land_clone.is_dir(), "an unreachable commit keeps the clone");
        assert!(first.warnings.iter().any(|w| w.contains("resolver clone")));

        // The commit reaches a project branch (what a fast-forward of the target does).
        git(
            &project,
            &[
                "fetch",
                "-q",
                &land_clone.display().to_string(),
                "HEAD:refs/heads/reached",
            ],
        );
        let mut second = RecycleReport::default();
        tidy_finished(&project, &view, &mut second);
        assert!(!land_clone.exists(), "the preservation is obsolete");
        assert!(attempt.is_dir(), "the attempt dir stays");
        assert!(second.warnings.is_empty(), "{:?}", second.warnings);
    }

    #[test]
    fn a_clone_with_a_read_only_directory_is_removed() {
        let (root, project, run_dir, clone, base) = fixture();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        // A build cache that is ignored by git, holds a read-only directory and a link to
        // a read-only directory outside the clone.
        let outside = root.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("f"), "x").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).unwrap();
        let cache = clone.join("cache/mod");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("f"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, cache.join("link")).unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o555)).unwrap();
        let outcome = slim_locked(&project, &landed_view(&run_dir, &base), "n", true);
        assert!(
            matches!(outcome, SlimOutcome::Slimmed { .. }),
            "{outcome:?}"
        );
        assert!(!clone.exists());
        assert_eq!(mode(&outside), 0o555, "a link was followed");
        assert!(outside.join("f").is_file());
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_resolver_clone_is_judged_against_its_own_baseline() {
        let (_root, project, run_dir, _clone, base) = fixture();
        let mut view = landed_view(&run_dir, &base);
        view.record.landed.clear();
        // The project moved to another branch after the run's clone was made, so the land
        // clone's config names another branch than the run's baseline has.
        git(&project, &["switch", "-q", "-c", "other"]);
        for (attempt, with_baseline) in [("land/1", false), ("land/2", true)] {
            let attempt = run_dir.join(attempt);
            fs::create_dir_all(&attempt).unwrap();
            let land_clone = attempt.join("work");
            git(
                &run_dir,
                &[
                    "clone",
                    "-q",
                    "--no-hardlinks",
                    &project.display().to_string(),
                    &land_clone.display().to_string(),
                ],
            );
            assert_ne!(
                fs::read(run_dir.join("work/.git/config")).unwrap(),
                fs::read(land_clone.join(".git/config")).unwrap(),
                "the two clones' configs differ"
            );
            if with_baseline {
                push::planted::save_baseline_if_absent(
                    &attempt,
                    &push::planted::snapshot(&land_clone),
                )
                .unwrap();
            }
            let mut report = RecycleReport::default();
            tidy_finished(&project, &view, &mut report);
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);
            assert!(!land_clone.exists(), "baseline: {with_baseline}");
        }
    }

    fn chain_record(
        id: &str,
        from: Option<&str>,
        by: Option<&str>,
    ) -> super::super::store::RunRecord {
        let mut record = super::super::store::tests::record();
        record.run_id = id.to_owned();
        record.status = RecordStatus::Finished;
        record.head = Some("a".repeat(40));
        record.resumed_from = from.map(str::to_owned);
        record.resumed_by = by.map(str::to_owned);
        record
    }

    fn landing(kind: LandingKind, detail: &str) -> super::super::store::Landing {
        super::super::store::Landing::plain(kind, "t".to_owned(), detail.to_owned())
    }

    #[test]
    fn resume_chain_branch_is_the_landing_of_a_successor_that_put_work_on_the_target() {
        const P1: &str = "oneoff-20261103-100000";
        const P2: &str = "oneoff-20261103-100001";
        const S: &str = "oneoff-20261103-100002";
        let pred = chain_record(P1, None, Some(P2));
        let mut middle = chain_record(P2, Some(P1), Some(S));
        let mut last = chain_record(S, Some(P2), None);
        // Nothing landed yet.
        assert_eq!(
            successor_landing_branch(&pred, &[middle.clone(), last.clone()]),
            None
        );
        assert_eq!(
            successor_landing_branch(&pred, &[]),
            None,
            "no successor read"
        );
        last.landed.push(landing(LandingKind::Merged, "main"));
        assert_eq!(
            successor_landing_branch(&pred, &[middle.clone(), last.clone()]).as_deref(),
            Some("main"),
            "two hops away"
        );
        // A push puts nothing on a project branch.
        last.landed = vec![landing(LandingKind::Pushed, "origin abc")];
        assert_eq!(
            successor_landing_branch(&pred, &[middle.clone(), last.clone()]),
            None
        );
        // An already-landed successor counts, and the latest landing names the branch.
        middle.landed = vec![
            landing(LandingKind::Merged, "old"),
            landing(LandingKind::AlreadyLanded, "main"),
        ];
        assert_eq!(
            successor_landing_branch(&pred, &[middle.clone()]).as_deref(),
            Some("main")
        );
        // A paused predecessor with no commits still qualifies (I-02).
        let mut paused = pred.clone();
        paused.outcome = Some(AgentOutcome::Paused);
        paused.commits = Some(0);
        assert_eq!(
            successor_landing_branch(&paused, &[middle.clone()]).as_deref(),
            Some("main")
        );
        // A successor whose `resumed_from` names another run is not a link.
        let mut stranger = middle.clone();
        stranger.resumed_from = Some("oneoff-20261103-999999".to_owned());
        assert_eq!(successor_landing_branch(&pred, &[stranger]), None);
        // The wrong run in the list is not a link either.
        assert_eq!(successor_landing_branch(&pred, &[last.clone()]), None);
        // An implausible landing detail is no branch.
        let mut odd = middle.clone();
        odd.landed = vec![landing(LandingKind::Merged, "--upload-pack=evil")];
        assert_eq!(successor_landing_branch(&pred, &[odd]), None);
        // The run itself must be finished, have a head, be continued and not landed.
        let mut running = pred.clone();
        running.status = RecordStatus::Running;
        assert_eq!(successor_landing_branch(&running, &[middle.clone()]), None);
        let mut headless = pred.clone();
        headless.head = None;
        assert_eq!(successor_landing_branch(&headless, &[middle.clone()]), None);
        let mut alone = pred.clone();
        alone.resumed_by = None;
        assert_eq!(successor_landing_branch(&alone, &[middle.clone()]), None);
        let mut landed = pred;
        landed.landed = vec![landing(LandingKind::Merged, "main")];
        assert_eq!(successor_landing_branch(&landed, &[middle]), None);
    }

    #[test]
    fn stale_run_lock_removal_takes_a_free_lock_and_leaves_a_held_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join(RUN_LOCK_FILE);
        let mut report = RecycleReport::default();
        clear_stale_run_lock(dir.path(), &mut report);
        assert_eq!(report.stale_files, 0, "no lock, nothing to count");
        fs::write(&path, "").unwrap();
        clear_stale_run_lock(dir.path(), &mut report);
        assert!(!path.exists());
        assert_eq!(report.stale_files, 1);
        let held = crate::driver::lock::acquire_at(&path, "oneoff-20261103-100000", 1).unwrap();
        clear_stale_run_lock(dir.path(), &mut report);
        assert!(path.exists(), "a held lock stays");
        assert_eq!(report.stale_files, 1);
        drop(held);
    }

    #[test]
    fn already_landed_candidates_are_finished_branch_targeted_runs_with_work() {
        use super::super::store::{Landing, RunRecord};
        let (_root, _project, run_dir, _clone, base) = fixture();
        let candidate = |edit: &dyn Fn(&mut RunRecord)| {
            let mut record = landed_view(&run_dir, &base).record;
            record.landed.clear();
            record.commits = Some(2);
            record.dispatch_branch = Some("main".to_owned());
            record.dispatch_tip = Some(base.clone());
            record.dispatch_detached = false;
            edit(&mut record);
            already_landed_candidate(&record)
        };
        assert_eq!(candidate(&|_| {}), Some("main".to_owned()));
        assert_eq!(candidate(&|r| r.commits = Some(0)), None);
        assert_eq!(candidate(&|r| r.commits = None), None);
        assert_eq!(candidate(&|r| r.head = None), None);
        assert_eq!(candidate(&|r| r.outcome = Some(AgentOutcome::Paused)), None);
        assert_eq!(candidate(&|r| r.status = RecordStatus::Running), None);
        assert_eq!(
            candidate(&|r| r.landed.push(Landing::plain(
                LandingKind::Merged,
                "t".to_owned(),
                "main".to_owned()
            ))),
            None
        );
        assert_eq!(
            candidate(&|r| r.landed.push(Landing::plain(
                LandingKind::AlreadyLanded,
                "t".to_owned(),
                "main".to_owned()
            ))),
            None
        );
        assert_eq!(
            candidate(&|r| r.landed.push(Landing::plain(
                LandingKind::Pushed,
                "t".to_owned(),
                "o abc".to_owned()
            ))),
            Some("main".to_owned()),
            "a push does not put the work on the target"
        );
        assert_eq!(candidate(&|r| r.dispatch_detached = true), None);
        assert_eq!(
            candidate(&|r| {
                r.dispatch_branch = None;
                r.dispatch_tip = None;
            }),
            None,
            "a legacy record has no branch to look in"
        );
        assert_eq!(
            candidate(&|r| r.resumed_by = Some("oneoff-x".to_owned())),
            None
        );
    }

    use crate::oneoff::removal::stops;
    use crate::oneoff::testing::{self, World, RUN};

    #[test]
    fn a_git_that_fails_ages_nothing_out() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        fs::remove_dir_all(&work).unwrap();
        world.edit(RUN, |r| {
            r.ended_at = Some("2020-01-01T00:00:00Z".to_owned());
            r.pruned = Some(Pruned {
                at: "2020-01-01T00:00:00Z".to_owned(),
                note: "removed after push".to_owned(),
            });
        });
        let config = world.project.join(".git/config");
        let good = fs::read_to_string(&config).unwrap();
        fs::write(&config, "[broken").unwrap();
        let report = recycle_project(&world.project);
        fs::write(&config, good).unwrap();
        assert!(world.dir(RUN).is_dir(), "{report:?}");
        assert_eq!(report.aged_out, 0);
    }

    #[test]
    fn a_target_that_a_rebase_holds_is_no_proof_of_a_landing() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let stopped = testing::try_git(
            &world.project,
            &["rebase", "-q", "--exec", "false", "HEAD~1"],
        );
        assert!(!stopped.success, "the rebase stops at the failing command");
        let report = recycle_project(&world.project);
        assert_eq!(report.already_landed, 0, "{report:?}");
        assert_eq!(world.tracked(RUN), Some(head));
        assert!(work.is_dir());
        testing::git(&world.project, &["rebase", "--abort"]);
        assert_eq!(recycle_project(&world.project).already_landed, 1);
        assert!(!work.exists());
    }

    /// Something in a clone that no commit holds.
    type Leave = fn(&Path);

    fn leave_an_edit(work: &Path) {
        testing::put(work, "a.txt", "edited\n");
    }

    fn leave_an_untracked_file(work: &Path) {
        testing::put(work, "notes/new.txt", "new\n");
    }

    fn leave_a_stash(work: &Path) {
        testing::put(work, "a.txt", "stashed\n");
        testing::git(work, &["stash", "push", "-q"]);
    }

    const UNCOMMITTED: [(&str, Leave); 3] = [
        ("1 uncommitted", leave_an_edit),
        ("1 untracked", leave_an_untracked_file),
        ("not in any branch of the project", leave_a_stash),
    ];

    #[test]
    fn a_crashed_run_with_uncommitted_work_keeps_its_clone() {
        for (reason, leave) in UNCOMMITTED {
            let world = World::new();
            let work = world.dead_run(RUN);
            testing::commit(&work, "agent.txt", "agent\n");
            leave(&work);
            let report = recycle_project(&world.project);
            assert!(work.is_dir(), "{reason}: {report:?}");
            assert_eq!(report.recovered, 1, "{report:?}");
            let said = report.warnings.join("\n");
            assert!(said.contains(reason), "{reason}: {said}");
            assert!(world.tracked(RUN).is_some(), "its commits are tracked");
        }
    }

    #[test]
    fn a_landed_run_with_uncommitted_work_keeps_its_clone() {
        for (reason, leave) in UNCOMMITTED {
            let world = World::new();
            let (work, head) = world.finished_run(RUN);
            leave(&work);
            let opts = super::super::land::LandOptions::new(Vec::new());
            let said = super::super::land::merge(&world.project, RUN, &opts).unwrap();
            assert_eq!(world.main(), head);
            assert!(work.is_dir(), "{reason}: {said}");
            assert!(said.contains("kept the run's clone"), "{said}");
            assert!(said.contains(reason), "{reason}: {said}");
            recycle_project(&world.project);
            assert!(work.is_dir(), "{reason}: a later scan removed it");
        }
    }

    #[test]
    fn the_scan_does_not_call_a_crashed_run_landed() {
        let world = World::new();
        let work = world.dead_run(RUN);
        testing::commit(&work, "agent.txt", "agent\n");
        let report = recycle_project(&world.project);
        assert!(!work.exists(), "{report:?}");
        let said = report.summary().unwrap();
        assert!(
            said.contains("removed the clone of 1 crashed run"),
            "{said}"
        );
        assert!(!said.contains("landed"), "{said}");
    }

    #[test]
    fn the_record_says_why_each_clone_was_kept() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let holder = world.dir(RUN).join("land/1");
        fs::create_dir_all(&holder).unwrap();
        let attempt = holder.join("work");
        let (from, to) = (work.to_str().unwrap(), attempt.to_str().unwrap());
        testing::git(&holder, &["clone", "-q", "--no-hardlinks", from, to]);
        testing::put(&attempt, "half.txt", "half resolved\n");
        testing::put(&work, "extra.txt", "extra\n");
        let kept = || -> Vec<(String, String)> {
            let kept = world.record(RUN).kept;
            kept.into_iter().map(|k| (k.clone, k.reason)).collect()
        };
        let named = |found: &(String, String), clone: &str, file: &str| {
            assert!(found.0 == clone && found.1.contains(file), "{found:?}");
        };

        // Not landed: only the resolver's clone is looked at.
        recycle_project(&world.project);
        assert_eq!(kept().len(), 1, "{:?}", kept());
        named(&kept()[0], "land/1/work", "half.txt");
        // Landed: the run's own is, and what is known of the other stays.
        let opts = super::super::land::LandOptions::new(Vec::new());
        super::super::land::merge(&world.project, RUN, &opts).unwrap();
        assert_eq!(kept().len(), 2, "{:?}", kept());
        named(&kept()[0], "land/1/work", "half.txt");
        named(&kept()[1], "work", "extra.txt");
        // The run's own is gone, the other is not.
        fs::remove_file(work.join("extra.txt")).unwrap();
        recycle_project(&world.project);
        assert!(!work.exists());
        assert_eq!(kept().len(), 1, "{:?}", kept());
        named(&kept()[0], "land/1/work", "half.txt");
        fs::remove_file(attempt.join("half.txt")).unwrap();
        recycle_project(&world.project);
        assert!(!attempt.exists());
        assert_eq!(kept(), []);
    }

    /// What a scan with the real look at scopes and processes says.
    fn real_scan(world: &World) -> RecycleReport {
        stand_in::real(|| recycle_project(&world.project))
    }

    #[test]
    fn a_dead_run_is_left_as_it_is_while_somebody_works_in_its_clone() {
        for with_open_file in [false, true] {
            let world = World::new();
            let work = world.dead_run(RUN);
            testing::commit(&work, "agent.txt", "agent\n");
            testing::put(&work, "log.txt", "log\n");
            let file = world.dir(RUN).join(RUN_FILE);
            let record = fs::read(&file).unwrap();
            let log = work.join("log.txt");
            let worker = world.worker(&work, with_open_file.then_some(&*log));
            let report = real_scan(&world);
            let who = format!(
                "{RUN}: left alone: sh (pid {}) works in the run's clone",
                worker.pid
            );
            assert_eq!(report.warnings, [who]);
            assert_eq!(report.recovered, 0);
            assert_eq!(fs::read(&file).unwrap(), record);
            assert_eq!(world.tracked(RUN), None);
            assert!(work.join("log.txt").is_file());
            drop(worker);
            let report = real_scan(&world);
            assert_eq!(report.recovered, 1, "{report:?}");
            assert!(world.tracked(RUN).is_some());
            assert_eq!(
                world.record(RUN).kept[0].reason,
                "1 untracked file(s) in the clone: log.txt"
            );
        }
    }

    /// A landing and a scan do not ask the owner.
    #[test]
    fn a_process_nobody_can_look_at_keeps_what_goes_without_a_question() {
        let there = &["agent (pid 21)", "ssh-agent (pid 22)"];
        let why = "cannot tell whether agent (pid 21) and ssh-agent (pid 22) work in the run's \
                   clone";
        let world = World::new();
        let work = world.dead_run(RUN);
        let file = world.dir(RUN).join(RUN_FILE);
        let record = fs::read(&file).unwrap();
        let scan = || recycle_project(&world.project);
        let report = stand_in::unreadable(there, scan);
        assert_eq!(report.warnings, [format!("{RUN}: left alone: {why}")]);
        assert_eq!(fs::read(&file).unwrap(), record);
        assert!(work.is_dir());

        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let opts = super::super::land::LandOptions::new(Vec::new());
        let landing = || super::super::land::merge(&world.project, RUN, &opts);
        let said = stand_in::unreadable(there, landing).unwrap();
        assert!(said.contains(why), "{said}");
        let kept = || {
            let kept = world.record(RUN).kept;
            assert_eq!(kept.len(), 1, "{kept:?}");
            assert_eq!(kept[0].reason, why);
            assert!(work.is_dir());
        };
        kept();
        stand_in::unreadable(there, || recycle_project(&world.project));
        kept();
    }

    #[test]
    fn a_landed_clone_goes_only_when_nobody_works_in_it() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let holder = world.dir(RUN).join("land/1");
        fs::create_dir_all(&holder).unwrap();
        let attempt = holder.join("work");
        let (from, to) = (work.to_str().unwrap(), attempt.to_str().unwrap());
        testing::git(&holder, &["clone", "-q", "--no-hardlinks", from, to]);
        let in_attempt = world.worker(&attempt, None);
        let in_work = world.worker(&work, None);
        let opts = super::super::land::LandOptions::new(Vec::new());
        let landed =
            stand_in::real(|| super::super::land::merge(&world.project, RUN, &opts)).unwrap();
        let reason = |pid: &str| format!("sh (pid {pid}) works in the run's clone");
        assert!(landed.contains(&reason(&in_work.pid)), "{landed}");
        let kept = || -> Vec<(String, String)> {
            let kept = world.record(RUN).kept;
            kept.into_iter().map(|k| (k.clone, k.reason)).collect()
        };
        assert_eq!(kept(), [("work".to_owned(), reason(&in_work.pid))]);
        drop(in_work);
        real_scan(&world);
        assert!(!work.exists());
        assert_eq!(
            kept(),
            [("land/1/work".to_owned(), reason(&in_attempt.pid))]
        );
        drop(in_attempt);
        real_scan(&world);
        assert!(!attempt.exists());
        assert_eq!(kept(), []);
    }

    #[test]
    fn a_clone_somebody_works_in_is_not_even_renamed() {
        use super::super::removal::stops;
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let note = steps.clone();
        let hook = move |step: &str| note.borrow_mut().push(step.to_owned());
        let opts = super::super::land::LandOptions::new(Vec::new());
        let landing = || super::super::land::merge(&world.project, RUN, &opts);
        let occupied = || Err("somebody works there".to_owned());
        let said = stops::during(hook, || stand_in::says(occupied, landing)).unwrap();
        assert!(said.contains("somebody works there"), "{said}");
        assert!(work.is_dir());
        let steps = steps.take();
        assert!(!steps.is_empty());
        assert!(
            !steps.iter().any(|s| s == "set the clone aside"),
            "{steps:?}"
        );
    }

    #[test]
    fn a_process_that_comes_right_before_the_rename_gives_the_name_back() {
        use super::super::removal::stops;
        let world = std::rc::Rc::new(World::new());
        let (work, _) = world.finished_run(RUN);
        let comes = std::rc::Rc::new(std::cell::RefCell::new(None));
        let hook = {
            let (world, work, comes) = (world.clone(), work.clone(), comes.clone());
            move |step: &str| {
                if step == "set the clone aside" {
                    comes.replace(Some(world.worker(&work, None)));
                }
            }
        };
        let opts = super::super::land::LandOptions::new(Vec::new());
        let landing = || super::super::land::merge(&world.project, RUN, &opts);
        let said = stops::during(hook, || stand_in::real(landing)).unwrap();
        let worker = comes.take().expect("the clone was set aside");
        let reason = format!("sh (pid {}) works in the run's clone", worker.pid);
        assert!(said.contains(&reason), "{said}");
        assert!(work.is_dir());
        assert!(!world.dir(RUN).join(ASIDE_DIR).exists());
        drop(worker);
        real_scan(&world);
        assert!(!work.exists());
    }

    #[test]
    fn an_old_record_is_looked_at_again_under_its_lock() {
        type Change = fn(&World);
        let changes: [(&str, Change); 2] = [
            ("its branch is back", |world| {
                let name = format!("{BRANCH_PREFIX}{RUN}");
                testing::git(&world.project, &["branch", &name, "main"]);
            }),
            ("it runs again", |world| {
                world.edit(RUN, |r| r.status = RecordStatus::Running);
            }),
        ];
        for (what, change) in changes {
            let world = World::new();
            let work = world.dead_run(RUN);
            world.finish(RUN);
            fs::remove_dir_all(&work).unwrap();
            world.edit(RUN, |r| {
                r.ended_at = Some("2020-01-01T00:00:00Z".to_owned());
                r.pruned = Some(Pruned {
                    at: "2020-01-01T00:00:00Z".to_owned(),
                    note: "removed".to_owned(),
                });
            });
            let world = std::rc::Rc::new(world);
            let changed = std::rc::Rc::new(std::cell::Cell::new(false));
            let hook = {
                let (world, changed) = (world.clone(), changed.clone());
                move |step: &str| {
                    if step == "take the lock of an old record" {
                        changed.set(true);
                        change(&world);
                    }
                }
            };
            let report = stops::during(hook, || {
                let mut report = RecycleReport::default();
                age_out(&world.project, &world.runs, &mut report);
                report
            });
            assert!(changed.get(), "{what}: the record was not old enough");
            assert!(world.dir(RUN).is_dir(), "{what}: {report:?}");
            assert_eq!(report.aged_out, 0, "{what}");
        }
    }

    fn land(world: &World) -> Result<String, String> {
        let opts = super::super::land::LandOptions::new(Vec::new());
        super::super::land::merge(&world.project, RUN, &opts).map_err(String::from)
    }

    /// What the record says about the run's branch.
    fn said_of_the_branch(record: &RunRecord) -> String {
        let note = record.tracking_note.as_deref().unwrap_or_default();
        format!("{note}\n{}", record.warnings.join("\n"))
    }

    #[test]
    fn a_run_that_git_gave_no_answer_about_is_settled_by_the_next_scan_and_lands() {
        for what in testing::UNANSWERED {
            for crashed in [true, false] {
                let world = World::new();
                let work = world.dead_run(RUN);
                let head = testing::commit(&work, "agent.txt", "agent\n");
                let hidden = world.unanswered(what, RUN, &head);
                if crashed {
                    recycle_project(&world.project);
                } else {
                    world.finish(RUN);
                }
                let said = said_of_the_branch(&world.record(RUN));
                let at = format!("{what}, crashed {crashed}: {said}");
                assert!(!said.contains("no commits"), "{at}");
                assert!(!said.contains("gone"), "{at}");
                assert!(work.is_dir(), "{at}");
                let why = land(&world).expect_err("nobody knows what the run made");
                let reason = match what {
                    "the work branch" => "git gave no answer: could not read ",
                    _ => "git gave no answer: could not count the run's commits: fatal: ",
                };
                assert!(why.contains(reason), "{at}: {why}");
                hidden.back();
                recycle_project(&world.project);
                let record = world.record(RUN);
                let at = format!("{what}, crashed {crashed}: {}", said_of_the_branch(&record));
                assert_eq!(record.head.as_ref(), Some(&head), "{at}");
                assert_eq!(record.commits, Some(1), "{at}");
                assert_eq!(record.changed_files, ["agent.txt"], "{at}");
                assert_eq!(world.tracked(RUN), Some(head.clone()), "{at}");
                let landed = land(&world);
                assert!(landed.is_ok(), "{at}: {landed:?}");
                assert_eq!(world.main(), head, "{at}");
            }
        }
    }

    #[test]
    fn an_older_record_without_a_head_or_a_count_is_settled_by_one_scan() {
        type Old = fn(&mut RunRecord);
        let olds: [(&str, Old); 2] = [
            ("the work branch is gone", |r| {
                r.head = None;
                r.commits = None;
                r.tracking_note =
                    Some("no head: the work branch is gone; no branch tracked".to_owned());
                r.warnings.push(format!(
                    "the work branch refs/heads/{BRANCH_PREFIX}{RUN} is gone; nothing can be landed"
                ));
            }),
            ("no commits", |r| {
                r.commits = None;
                r.tracking_note = Some("the run made no commits; no branch tracked".to_owned());
            }),
        ];
        for (what, old) in olds {
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            let branch = format!("{BRANCH_PREFIX}{RUN}");
            testing::git(&world.project, &["branch", "-D", &branch]);
            world.edit(RUN, |r| {
                r.tracked_branch = None;
                r.warnings.push("somebody else's warning".to_owned());
                old(r);
            });
            recycle_project(&world.project);
            let record = world.record(RUN);
            assert_eq!(record.head, Some(head.clone()), "{what}");
            assert_eq!(record.commits, Some(1), "{what}");
            assert_eq!(world.tracked(RUN), Some(head), "{what}");
            assert_eq!(record.warnings, ["somebody else's warning"], "{what}");
            assert_eq!(record.tracking_note, None, "{what}");
            land(&world).unwrap();
        }
    }

    #[test]
    fn a_run_with_a_finding_is_settled_once_and_its_clone_goes_after_the_finding() {
        let world = World::new();
        let work = world.dead_run(RUN);
        let head = testing::commit(&work, "agent.txt", "agent\n");
        testing::put(&work, ".gitattributes", "* text=auto\n");
        recycle_project(&world.project);
        let record = world.record(RUN);
        assert_eq!(record.head.as_ref(), Some(&head));
        assert_eq!(record.commits, Some(1));
        assert_eq!(world.tracked(RUN), Some(head));
        assert!(work.is_dir(), "it cannot be checked");
        recycle_project(&world.project);
        assert_eq!(world.record(RUN), record);
        fs::remove_file(work.join(".gitattributes")).unwrap();
        recycle_project(&world.project);
        assert!(!work.exists(), "a crashed run's clone holds nothing now");
    }

    #[test]
    fn a_finished_run_whose_tracking_failed_gets_its_branch_from_the_scan() {
        let world = World::new();
        let work = world.dead_run(RUN);
        let head = testing::commit(&work, "agent.txt", "agent\n");
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        testing::git(&world.project, &["branch", &branch, "main"]);
        world.finish(RUN);
        assert_eq!(world.record(RUN).tracked_branch, None);
        testing::git(&world.project, &["branch", "-D", &branch]);
        recycle_project(&world.project);
        assert_eq!(world.tracked(RUN), Some(head.clone()));
        assert_eq!(world.record(RUN).tracked_branch, Some(tracked_ref(RUN)));
        assert_eq!(world.record(RUN).tracking_note, None);
        assert!(work.is_dir(), "it has not landed");
        // A tracking that is still refused does not block the landing.
        testing::git(&world.project, &["branch", "-f", &branch, "main"]);
        world.edit(RUN, |r| r.tracked_branch = None);
        recycle_project(&world.project);
        assert!(said_of_the_branch(&world.record(RUN)).contains("not overwritten"));
        land(&world).unwrap();
        assert_eq!(world.main(), head);
    }

    #[test]
    fn a_crashed_runs_kept_clone_goes_as_soon_as_nothing_in_it_would_be_lost() {
        for successor in [false, true] {
            let world = World::new();
            let work = world.dead_run(RUN);
            testing::commit(&work, "agent.txt", "agent\n");
            testing::put(&work, "notes.txt", "notes\n");
            recycle_project(&world.project);
            assert!(work.is_dir());
            if successor {
                let next = "oneoff-20260101-110000";
                world.dead_run(next);
                world.finish(next);
                world.edit(next, |r| r.resumed_from = Some(RUN.to_owned()));
                world.edit(RUN, |r| r.resumed_by = Some(next.to_owned()));
            }
            recycle_project(&world.project);
            assert!(work.is_dir(), "the file is still there");
            fs::remove_file(work.join("notes.txt")).unwrap();
            let report = recycle_project(&world.project);
            assert_eq!(work.is_dir(), successor, "{report:?}");
            assert_eq!(world.record(RUN).pruned.is_none(), successor);
        }
    }

    /// The commands git is asked with while a run is settled in its clone.
    const READS: [&str; 4] = ["for-each-ref", "rev-list", "diff", "rev-parse"];

    #[test]
    fn a_git_that_fails_at_any_read_leaves_the_run_unsettled() {
        for command in READS {
            for crashed in [true, false] {
                let world = World::new();
                let work = world.dead_run(RUN);
                let head = testing::commit(&work, "agent.txt", "agent\n");
                let mut left = 1;
                // The first call with it: the reads of the clone come before the project's.
                let fails = move |asked: &str| {
                    let fails = asked == command && left > 0;
                    left -= i32::from(fails);
                    fails
                };
                stops::failing(fails, || {
                    if crashed {
                        let id = RUN;
                        let mut report = RecycleReport::default();
                        recover_dead(&world.project, &world.runs, id, &mut report);
                        assert_eq!(report.recovered, 1, "{report:?}");
                    } else {
                        world.finish(RUN);
                    }
                });
                let record = world.record(RUN);
                let at = format!("{command}, crashed {crashed}: {record:?}");
                let why = format!("git {command} failed because a test wants it to");
                assert_eq!(record.unsettled, Some(why.clone()), "{at}");
                assert_eq!((&record.head, record.commits), (&None, None), "{at}");
                let note = format!("git gave no answer: {why}; the next `task list` asks again");
                assert_eq!(record.tracking_note, Some(note), "{at}");
                assert!(work.is_dir(), "{at}");
                let refused = land(&world).unwrap_err();
                assert!(refused.contains(&why), "{refused}");
                assert!(
                    refused.contains("`gsd-meta-manager task list p` asks again"),
                    "{refused}"
                );
                let report = recycle_project(&world.project);
                assert!(
                    report
                        .warnings
                        .contains(&format!("{RUN}: settled now: 1 commit(s)")),
                    "{report:?}"
                );
                assert_eq!(world.record(RUN).unsettled, None);
                assert_eq!(world.tracked(RUN), Some(head));
                land(&world).unwrap();
            }
        }
    }

    #[test]
    fn a_question_that_stays_open_changes_the_record_once() {
        let world = World::new();
        let work = world.dead_run(RUN);
        let head = testing::commit(&work, "agent.txt", "agent\n");
        let _hidden = world.unanswered("the base", RUN, &head);
        let first = recycle_project(&world.project);
        let file = world.dir(RUN).join(RUN_FILE);
        let written = fs::read(&file).unwrap();
        let times = || fs::metadata(&file).unwrap().modified().unwrap();
        let at = times();
        for _ in 0..2 {
            let report = recycle_project(&world.project);
            assert!(
                !report.warnings.iter().any(|w| w.contains("settled")),
                "{report:?}"
            );
            assert_eq!(fs::read(&file).unwrap(), written);
            assert_eq!(times(), at, "it was written again");
        }
        assert_eq!(first.recovered, 1);
        let record = world.record(RUN);
        let mut once = record.warnings.clone();
        once.dedup();
        assert_eq!(record.warnings, once);
        assert!(
            record.kept[0].reason.contains("git gave no answer"),
            "{record:?}"
        );
        assert!(work.is_dir());
    }

    #[test]
    fn a_missing_branch_and_no_commits_are_recorded_as_such_after_a_clean_answer() {
        let world = World::new();
        let work = world.dead_run(RUN);
        testing::git(&work, &["switch", "-q", "--detach"]);
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        testing::git(&work, &["branch", "-D", &branch]);
        testing::put(&work, "notes.txt", "notes\n");
        recycle_project(&world.project);
        let gone = world.record(RUN);
        assert!(said_of_the_branch(&gone).contains("is gone; nothing can be landed"));
        assert_eq!((&gone.unsettled, &gone.head), (&None, &None));
        for _ in 0..2 {
            recycle_project(&world.project);
            assert_eq!(world.record(RUN), gone);
        }

        let world = World::new();
        world.dead_run(RUN);
        world.finish(RUN);
        let none = world.record(RUN);
        assert_eq!(none.commits, Some(0));
        assert_eq!(
            none.tracking_note.as_deref(),
            Some("the run made no commits; no branch tracked")
        );
        recycle_project(&world.project);
        assert_eq!(world.record(RUN), none);
    }

    #[test]
    fn a_crashed_run_without_a_base_does_not_claim_that_there_were_no_commits() {
        let world = World::new();
        let work = world.dead_run(RUN);
        world.edit(RUN, |r| {
            r.status = RecordStatus::Preparing;
            r.base = None;
            r.dispatch_tip = None;
        });
        recycle_project(&world.project);
        let record = world.record(RUN);
        let said = said_of_the_branch(&record);
        assert!(said.contains("no base is recorded"), "{said}");
        assert_eq!(record.unknown_work(), None);
        assert!(!work.exists(), "nothing in it would be lost");
        let why = land(&world).unwrap_err();
        assert!(why.contains("no base is recorded"), "{why}");
    }

    #[test]
    fn an_unsettled_run_keeps_its_clone_and_its_record() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let why = "could not count the run's commits: x";
        world.edit(RUN, |r| {
            r.unsettled = Some(why.to_owned());
            r.outcome = Some(AgentOutcome::Stopped);
            r.ended_at = Some("2020-01-01T00:00:00Z".to_owned());
        });
        let view = read_view(&world.runs, RUN).unwrap();
        let kept = slim_locked(&world.project, &view, "n", false);
        assert_eq!(
            kept,
            SlimOutcome::Kept(format!("git gave no answer: {why}"))
        );
        let refused = super::super::resume::resume_refusal(&view).unwrap_err();
        assert!(refused.contains(why), "{refused}");
        let root = world.root.path();
        let refused = super::super::land::push(&world.project, "p", RUN, root).unwrap_err();
        assert!(refused.contains(why), "{refused}");
        // Its clone is gone from the disk, and so is the branch: it does not age out before
        // a scan took the mark away.
        fs::remove_dir_all(&work).unwrap();
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        testing::git(&world.project, &["branch", "-D", &branch]);
        let mut report = RecycleReport::default();
        age_out(&world.project, &world.runs, &mut report);
        assert_eq!(report.aged_out, 0);
        let settled = settle_again(&world.project, &world.runs, &view, &mut report).unwrap();
        assert_eq!(settled.record.unsettled, None);
        let note = settled.record.tracking_note.unwrap();
        assert!(
            note.contains("the clone was gone before git said"),
            "{note}"
        );
        age_out(&world.project, &world.runs, &mut report);
        assert_eq!(report.aged_out, 1, "{report:?}");
    }

    #[test]
    fn an_unsettled_successor_still_stands_for_its_predecessor() {
        let world = World::new();
        world.finished_run(RUN);
        let next = "oneoff-20260101-110000";
        world.dead_run(next);
        world.edit(next, |r| {
            r.status = RecordStatus::Finished;
            r.resumed_from = Some(RUN.to_owned());
            r.unsettled = Some("x".to_owned());
        });
        world.edit(RUN, |r| r.resumed_by = Some(next.to_owned()));
        let blocks = || read_view(&world.runs, RUN).unwrap().successor_blocks;
        assert!(blocks());
        world.edit(next, |r| r.unsettled = None);
        assert!(!blocks(), "it ended without a head");
    }

    #[test]
    fn a_clone_that_cannot_be_looked_at_is_not_taken_for_a_missing_one() {
        let world = World::new();
        let work = world.dead_run(RUN);
        let elsewhere = world.root.path().join("elsewhere");
        fs::rename(&work, &elsewhere).unwrap();
        fs::write(&work, "in the way\n").unwrap();
        let before = world.record(RUN);
        let report = recycle_project(&world.project);
        assert_eq!(report.recovered, 0, "{report:?}");
        assert!(
            report.warnings[0].contains("is not a directory"),
            "{report:?}"
        );
        assert_eq!(world.record(RUN), before);
        fs::remove_file(&work).unwrap();
        fs::rename(&elsewhere, &work).unwrap();
        testing::commit(&work, "agent.txt", "agent\n");
        world.finish(RUN);
        fs::rename(&work, &elsewhere).unwrap();
        fs::write(&work, "in the way\n").unwrap();
        let why = land(&world).unwrap_err();
        assert!(why.contains("is not a directory"), "{why}");
        world.edit(RUN, |r| {
            r.ended_at = Some("2020-01-01T00:00:00Z".to_owned());
            r.landed.clear();
        });
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        testing::git(&world.project, &["branch", "-D", &branch]);
        assert_eq!(recycle_project(&world.project).aged_out, 0);
        assert!(world.dir(RUN).is_dir());
    }

    #[test]
    fn a_later_settling_takes_back_what_the_one_before_warned_about() {
        let world = World::new();
        let work = world.dead_run(RUN);
        testing::commit(&work, "agent.txt", "agent\n");
        testing::git(&work, &["switch", "-q", "--detach", "HEAD~1"]);
        world.finish(RUN);
        let elsewhere = world.record(RUN);
        assert_eq!(elsewhere.warnings.len(), 1, "{elsewhere:?}");
        assert!(elsewhere.warnings[0].contains("only the branch tip is recorded"));
        world.finish(RUN);
        assert_eq!(world.record(RUN).warnings, elsewhere.warnings);
        let branch = format!("{BRANCH_PREFIX}{RUN}");
        testing::git(&work, &["switch", "-q", &branch]);
        world.finish(RUN);
        assert_eq!(world.record(RUN).warnings, Vec::<String>::new());
    }

    #[test]
    fn a_scan_that_git_gives_no_answer_leaves_the_landing_to_the_next_one() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let fails = |command: &str| command == "merge-base";
        let report = stops::failing(fails, || recycle_project(&world.project));
        assert!(
            report.warnings.iter().any(|w| w.contains("merge-base")),
            "{report:?}"
        );
        assert!(world.record(RUN).landed.is_empty());
        assert!(work.is_dir());
        recycle_project(&world.project);
        assert_eq!(world.record(RUN).landed.len(), 1);
        assert!(!work.exists());
    }

    #[test]
    fn an_orphan_whose_branch_cannot_be_read_is_kept_and_says_why() {
        let world = World::new();
        let work = world.dead_run(RUN);
        let head = testing::commit(&work, "agent.txt", "agent\n");
        fs::remove_file(world.dir(RUN).join(RUN_FILE)).unwrap();
        world.make_old(RUN);
        let hidden = world.unanswered("the work branch", RUN, &head);
        let report = recycle_project(&world.project);
        let (_, why) = &report.kept_folders[0];
        assert!(!why.is_empty(), "{report:?}");
        assert!(work.is_dir());
        assert_eq!(world.tracked(RUN), None);
        hidden.back();
        world.make_old(RUN);
        let report = recycle_project(&world.project);
        assert_eq!(report.orphans_removed, 1, "{report:?}");
        assert_eq!(world.tracked(RUN), Some(head));
    }

    #[test]
    fn a_stream_that_cannot_be_read_is_no_spend_of_zero() {
        let world = World::new();
        world.dead_run(RUN);
        // A link to itself can neither be opened nor called missing.
        let stream = world.dir(RUN).join(STREAM_FILE);
        std::os::unix::fs::symlink(&stream, &stream).unwrap();
        recycle_project(&world.project);
        let warnings = world.record(RUN).warnings;
        assert!(
            warnings.iter().any(|w| w.contains("spend is not counted")),
            "{warnings:?}"
        );
    }

    #[test]
    fn what_was_noted_of_resolver_clones_stands_while_their_folder_cannot_be_read() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        testing::put(&work, "new.txt", "x\n");
        fs::write(world.dir(RUN).join(LAND_DIR), "no folder").unwrap();
        world.edit(RUN, |r| r.kept = vec![kept_clone("land/1/work", "a file")]);
        let report = recycle_project(&world.project);
        assert!(
            report.warnings.iter().any(|w| w.contains("could not read")),
            "{report:?}"
        );
        let kept = world.record(RUN).kept;
        assert!(kept.iter().any(|k| k.clone == "land/1/work"), "{kept:?}");
    }

    #[test]
    fn a_run_in_the_branch_behind_its_recorded_symbolic_ref_is_found() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        let args = ["symbolic-ref", "refs/heads/master", "refs/heads/main"];
        testing::git(&world.project, &args);
        world.edit(RUN, |r| r.dispatch_branch = Some("master".to_owned()));
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        recycle_project(&world.project);
        let landed = world.record(RUN).landed;
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].detail, "main");
        assert!(!work.exists());
        assert_eq!(world.tracked(RUN), None);
    }

    #[test]
    fn an_orphan_without_a_run_lock_stays_while_the_project_lock_is_held() {
        let world = World::new();
        let work = world.dead_run(RUN);
        fs::remove_file(world.dir(RUN).join(RUN_FILE)).unwrap();
        world.make_old(RUN);
        let path = world.runs.join(super::super::LOCK_FILE);
        let held = crate::driver::lock::acquire_at(&path, RUN, std::process::id()).unwrap();
        recycle_project(&world.project);
        assert!(work.is_dir(), "it went while the lock was held");
        drop(held);
        // A process another test starts has the lock's file open until it runs its program.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !lock_is_free(&path) {
            assert!(std::time::Instant::now() < deadline, "the lock is free");
            std::thread::yield_now();
        }
        recycle_project(&world.project);
        assert!(!world.dir(RUN).exists(), "it stays after the lock is free");
    }

    #[test]
    fn a_landed_run_whose_stream_or_attempts_cannot_be_read_is_not_done_with() {
        use std::os::unix::fs::PermissionsExt;
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        testing::put(&work, "in-the-way.txt", "x\n");
        land(&world).unwrap();
        fs::remove_file(work.join("in-the-way.txt")).unwrap();
        // A link to itself can neither be opened nor called missing.
        let stream = world.dir(RUN).join(STREAM_FILE);
        std::os::unix::fs::symlink(&stream, &stream).unwrap();
        world.edit(RUN, |r| r.spend_usd = None);
        let slim = || slim_run(&world.project, RUN, "again");
        let SlimOutcome::Skipped(why) = slim() else {
            panic!("slimmed without the spend");
        };
        assert!(why.contains(STREAM_FILE), "{why}");
        assert!(work.is_dir(), "the clone went");
        assert_eq!(world.record(RUN).spend_usd, None);
        fs::remove_file(&stream).unwrap();

        let attempts = world.dir(RUN).join(LAND_DIR);
        fs::create_dir_all(attempts.join("1")).unwrap();
        world.edit(RUN, |r| r.kept = vec![kept_clone("land/1/work", "a file")]);
        let mode = |mode| fs::set_permissions(&attempts, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        let slimmed = slim();
        let is_superuser = fs::read_dir(&attempts).is_ok();
        mode(0o700);
        if is_superuser {
            return;
        }
        assert!(
            matches!(&slimmed, SlimOutcome::Skipped(why) if why.contains(LAND_DIR))
                || matches!(&slimmed, SlimOutcome::Kept(why) if why.contains(LAND_DIR)),
            "{slimmed:?}"
        );
        let kept = world.record(RUN).kept;
        assert!(kept.iter().any(|k| k.clone == "land/1/work"), "{kept:?}");
    }
}
