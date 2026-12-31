//! Landing a finished one-off: merge, push or discard (C-18..C-21, I-4, I-10, I-11).
//!
//! * **merge** lands the recorded head in the user's checkout, only when the checkout is
//!   clean and on a branch. Clean is what plain `git status` says, except that changed files
//!   inside a submodule do not count ([`status_in`]). The fetch from the run's clone starts
//!   nothing the clone names ([`from_agent_clone`]). When the checkout's HEAD is an ancestor
//!   of the head it is the user's own `git merge --ff-only`, with the hooks the project had
//!   when the run was started ([`super::hooks`], C-19). Otherwise the merge is made
//!   in a private clone and, when it conflicts, resolved by a sandboxed agent session
//!   ([`super::resolve`]); the checkout changes only at the final fast-forward. A per-run
//!   land lock admits one landing of a run at a time (I-13).
//! * **push** sends the head only to `refs/heads/gsd-auto/<alias>/<run-id>`, from
//!   the launcher's mirror whose URL was pinned before any sandbox, after the SAFE-03
//!   scan, through the store-free core the driver's push uses. No pull request. When the
//!   clone of a partial clone lacks objects, it tries once more from the run's branch in the
//!   project, which the owner may have completed. It holds the land lock until the push is
//!   recorded, and it cannot be stopped.
//! * **discard** deletes the run folder once the run is not live, and the run's tracked
//!   branch `gsd-oneoff/<run-id>` while it still points at the recorded head. It holds the
//!   land lock through the removal and refuses while a worktree uses that branch. It also
//!   removes a folder whose record is missing or cannot be read; the branch then stays.
//!
//! Quick 261103-hx7: the daemon tracks every finished run that made commits as
//! `refs/heads/gsd-oneoff/<run-id>` in the project ([`track_branch`]). After a landing the
//! branch is deleted, once the target branch contains its head and no worktree uses it, and
//! only while it still points at that head ([`delete_tracked_branch_after_landing`]).
//!
//! What the planted-file check finds in a clone is a note, in the message
//! ([`findings_lines`]) and in the record ([`note_findings`]). It stops nothing: new files are
//! part of normal work, and no git that runs here starts what a clone names. A clone whose git
//! data is not its own is not read at all, and a merge or a push also needs a project whose git
//! data is its own ([`own_project`]).
//!
//! Every refusal changes nothing in the checkout. The one thing that can leave it half updated
//! is a fast-forward that ends before its branch moved: its filter failed or something killed
//! git. The answer and the record then say how to undo that; nothing here undoes it, because
//! an edit the owner made meanwhile may be among it ([`fast_forward_checkout`]).
//!
//! Nothing here or in [`super::resolve`] prints: the TUI runs both in its own process,
//! where stderr is the screen. What the user must know is a line of the returned message.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::driver::lock::{
    acquire_at, acquire_at_with_retry, probe_at, read_holder_at, LockProbe, RunLock,
};
use crate::driverctl::serve::stop_escalated;
use crate::error::LockError;
use crate::launch_target::shell_word;
use crate::launcher::process::{run_undisturbed, Undisturbed};
use crate::launcher::push::agent_clone::{
    adopt_clone, has_record, own_clone_data, upload_pack_of_clone,
};
use crate::launcher::push::own_git::{own_project_data, OwnGitData, UPLOAD_PACK_OF_PROJECT};
use crate::launcher::push::planted::across_runs;
use crate::launcher::push::{
    self, check_destination, dest_ref, mirror_path, pinned_push_url, planted, push_tip, NotServed,
    TipPush, TipPushed,
};

use super::cancel::StopKind;
use super::hooks::{own_project, ForMerge, MERGE_ENV};
use super::occupants::{probe_scope, refuse_scope, InUse, Run};
use super::removal::{
    finish_run_removals, first_of, give_names_back, has_clone, is_garbled, is_there, judge,
    may_ask_git, nobody_works_in, own_branch, refuse_a_used_branch, remove_host_file, status_names,
    step, Authority, Cleared, Subject,
};
use super::runtime::AgentRuntime;
use super::store::{
    list_command, load_view, project_dir_for, resume_predecessors, rfc3339, write_record,
    LandFailure, LandTarget, Landing, LandingKind, LockSeen, MergeHow, OneoffView, RecordStatus,
    RunPick, RunRecord, MAX_CHANGED_FILES, MAX_RESUME_CHAIN, NOTE_ALREADY_GONE,
    NOTE_DELETED_AFTER_LANDING, NOTE_DELETED_BY_DISCARD,
};
use super::BRANCH_PREFIX;
use super::LAND_LOCK_FILE;
use super::WORK_DIR;

/// The paths whose change the merge confirmation calls out (I-10), besides the agent's
/// own project config dir and instruction file ([`AgentRuntime::project_config_dir`],
/// [`AgentRuntime::project_instruction_file`]). The files count in any directory.
const SENSITIVE_DIRS: &[&str] = &[".github/", ".husky/"];
const SENSITIVE_FILES: &[&str] = &[
    ".gitattributes",
    ".gitmodules",
    ".envrc",
    ".mcp.json",
    ".vscode/tasks.json",
    "AGENTS.md",
];

/// How long the user's own `git merge --ff-only` runs before the branch is looked at: once
/// that moved, whatever git still does is not waited for.
const MERGE_BUDGET: Duration = Duration::from_secs(300);

/// How often a second Ctrl-C is looked for while that merge runs.
const MERGE_POLL: Duration = Duration::from_millis(200);

/// The longest reason for a failed landing with a merge that is shown and recorded, in
/// characters.
pub(super) const MAX_REASON: usize = 400;

/// How long a second landing of the same run waits for the land lock before refusing.
const LAND_LOCK_WAIT: Duration = Duration::from_millis(250);

/// What a landing needs besides the project and the run (quick 261103-hx7, I-12).
#[derive(Debug, Clone)]
pub struct LandOptions {
    /// The project's `driver.egress` CONNECT allowlist, for a conflict resolver session.
    pub egress_allow: Vec<String>,
    /// Set by the caller to stop a resolver session: by the CLI's signal handlers, and by
    /// the TUI for a hard stop or a kill, through the flag it keeps per landing in
    /// `App::oneoff_landings`. Quitting the TUI sets it too and waits for the answer: a
    /// landing stops before the target moves, and finishes once it is being moved. When
    /// the TUI is ended during that wait, the resolver ends with it, and a git that is
    /// updating the checkout finishes by itself.
    pub user_stop: Arc<AtomicBool>,
    /// `--into <branch>`: land into this existing local branch instead of the run's
    /// recorded dispatch branch (quick 261103-o2r, D-C).
    pub into: Option<String>,
}

impl LandOptions {
    /// Options with a fresh stop flag, which nothing sets until the caller replaces it with
    /// one it keeps.
    pub fn new(egress_allow: Vec<String>) -> Self {
        LandOptions {
            egress_allow,
            user_stop: Arc::new(AtomicBool::new(false)),
            into: None,
        }
    }

    /// Options whose stop flag Ctrl-C and TERM set, as they do for a run (the CLI).
    pub fn with_signal_handlers(egress_allow: Vec<String>) -> Result<Self, String> {
        let opts = Self::new(egress_allow);
        crate::driverctl::serve::install_signal_handlers(&opts.user_stop)
            .map_err(|e| e.to_string())?;
        Ok(opts)
    }
}

/// The per-run land lock inside `run_dir` (I-13).
pub(crate) fn land_lock_path(run_dir: &Path) -> PathBuf {
    run_dir.join(LAND_LOCK_FILE)
}

/// Whether a landing or push of the run in `run_dir` (or anything else that takes its land
/// lock) is in progress right now.
pub fn landing_in_progress(run_dir: &Path) -> bool {
    matches!(
        probe_at(&land_lock_path(run_dir)),
        LockProbe::Held | LockProbe::Unknown(_)
    )
}

/// What the holder record of a push's land lock starts with, before the run id.
const PUSH_HOLDER_PREFIX: &str = "push:";

/// Whether a push of the run in `run_dir` holds its land lock right now. The holder record
/// only words a refusal; the lock itself is what excludes.
pub(crate) fn push_in_progress(run_dir: &Path) -> bool {
    let path = land_lock_path(run_dir);
    probe_at(&path) == LockProbe::Held
        && read_holder_at(&path).is_some_and(|h| h.run_id.starts_with(PUSH_HOLDER_PREFIX))
}

/// The held land lock of a run. Dropping it releases the lock and removes the lock file
/// (quick 261103-pd7, D-05): every taker went through `acquire_at`, which creates the
/// file, and nothing but a successful slim ever unlinked it, so each landing, refusal and
/// scan left a `land.lock` behind.
///
/// This `Drop` releases nothing: it only unlinks. The release stays the fd close that
/// [`RunLock`] relies on. The unlink happens while the lock is still held, and only when
/// the path still names the inode this guard holds ([`RunLock::is_at`]), so a holder never
/// removes another holder's file; a taker that locked an inode somebody unlinked meanwhile
/// notices in [`take_land_lock`] and retries.
pub(crate) struct LandLock {
    path: PathBuf,
    lock: RunLock,
}

impl Drop for LandLock {
    fn drop(&mut self) {
        unlink_if_held(&self.lock, &self.path);
    }
}

/// Unlink the lock file at `path` while `lock` is still held, and only when `path` still
/// names the inode `lock` holds (quick 261103-qqm, I-06; the rule of [`LandLock`]'s drop,
/// shared with the launcher's `run.lock`). A failure is ignored: a file left behind is the
/// scan's to remove.
pub(crate) fn unlink_if_held(lock: &RunLock, path: &Path) {
    if lock.is_at(path) {
        let _ = remove_host_file(path);
    }
}

/// How many times a take re-opens the lock path after locking an unlinked inode.
const LAND_LOCK_REOPENS: usize = 16;

/// Take the land lock of the run, or say why not.
pub(crate) fn take_land_lock(run_dir: &Path, run_id: &str) -> Result<LandLock, String> {
    take_lock_as(run_dir, run_id)
}

/// [`take_land_lock`] for a push, whose holder record says so ([`push_in_progress`]).
pub(crate) fn take_push_lock(run_dir: &Path, run_id: &str) -> Result<LandLock, String> {
    take_lock_as(run_dir, &format!("{PUSH_HOLDER_PREFIX}{run_id}"))
}

fn take_lock_as(run_dir: &Path, holder: &str) -> Result<LandLock, String> {
    take_lock_with(run_dir, |path| {
        acquire_at_with_retry(path, holder, std::process::id(), LAND_LOCK_WAIT)
    })
}

/// Take the land lock with `acquire`, again when the file it locked is not at the path any
/// more. A clone that a holder before set aside, and was killed, gets its name back.
fn take_lock_with(
    run_dir: &Path,
    mut acquire: impl FnMut(&Path) -> Result<RunLock, LockError>,
) -> Result<LandLock, String> {
    let path = land_lock_path(run_dir);
    for _ in 0..LAND_LOCK_REOPENS {
        let lock = acquire(&path).map_err(land_lock_refusal)?;
        if lock.is_at(&path) {
            give_names_back(run_dir);
            return Ok(LandLock { path, lock });
        }
        // The holder before us unlinked the file this descriptor was opened on; locking
        // it excludes nobody. Drop it (without unlinking) and take the new file.
    }
    Err("land lock: the lock file kept changing under the take".to_owned())
}

/// [`take_land_lock`] without waiting: `None` when it is held or cannot be taken.
pub(crate) fn try_land_lock(run_dir: &Path, run_id: &str) -> Option<LandLock> {
    take_lock_with(run_dir, |path| acquire_at(path, run_id, std::process::id())).ok()
}

fn land_lock_refusal(e: LockError) -> String {
    match e {
        LockError::HeldBy { .. } | LockError::HeldByUnknownRun => {
            "a landing or push of this run is already in progress".to_owned()
        }
        LockError::Unavailable { detail } => format!("land lock: {detail}"),
    }
}

/// Everything the merge decision looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFacts {
    /// The run may still be live.
    pub live: bool,
    /// The run is finished and its head was recorded.
    pub finished_with_head: bool,
    pub commits: u32,
    /// `git status` lists a change ([`status_in`]). Changed files inside a submodule are none.
    pub dirty: bool,
    /// The landing target is the branch the project's checkout has checked out (quick
    /// 261103-o2r, D-C). Only then do a dirty checkout and a detached HEAD refuse: any
    /// other target is moved by `update-ref` and the working tree is never touched.
    pub target_checked_out: bool,
    /// The checkout's branch; `None` on a detached HEAD.
    pub branch: Option<String>,
    /// The checkout's HEAD is an ancestor of the recorded head: the landing is a
    /// fast-forward. Otherwise it is a merge.
    pub ancestor: bool,
}

/// Whether the merge may run (pure). Each refusal has its own reason.
pub fn merge_decision(facts: &MergeFacts) -> Result<(), String> {
    if facts.live {
        return Err("the run is still live; stop it or wait for it to finish".to_owned());
    }
    if !facts.finished_with_head {
        return Err("the run has no recorded head to merge".to_owned());
    }
    if facts.commits == 0 {
        return Err("the run made no commits; there is nothing to merge".to_owned());
    }
    if facts.target_checked_out && facts.dirty {
        return Err(
            "the checkout has uncommitted or untracked changes; commit or stash them first"
                .to_owned(),
        );
    }
    if facts.target_checked_out && facts.branch.is_none() {
        return Err("the checkout's HEAD is detached; check out a branch first".to_owned());
    }
    // `facts.ancestor` is not a refusal any more: it chooses between the fast-forward
    // and the merge landing (quick 261103-hx7, C-10).
    Ok(())
}

/// `why`, with what is known about it when a finished run has no head: the record's
/// `tracking_note`, and, while the clone is there, the command that looks at it again.
fn with_headless_note(why: String, view: &OneoffView) -> String {
    let record = &view.record;
    if record.status != RecordStatus::Finished || record.head.is_some() {
        return why;
    }
    let why = match &record.tracking_note {
        Some(note) => format!("{why} ({note})"),
        None => why,
    };
    match has_clone(&view.run_dir) {
        Ok(true) => format!(
            "{why}\n`{}` looks at the run's clone again",
            list_command(&record.alias)
        ),
        _ => why,
    }
}

/// Refuse to go by the record of a finished run while nobody knows what the run made.
fn refuse_unknown_work(record: &RunRecord) -> Result<(), String> {
    if let Some(why) = record.unknown_work() {
        return Err(format!(
            "nobody knows yet what the run made: {why}; `{}` asks again",
            list_command(&record.alias)
        ));
    }
    if record.head.is_some() && record.commits.is_none() {
        return Err(match record.base {
            None => "the run's commits cannot be counted: no base is recorded",
            Some(_) => "the run's commits were never counted, and its clone was removed",
        }
        .to_owned());
    }
    Ok(())
}

/// The changed paths the merge confirmation calls out (I-10).
pub fn sensitive_paths(paths: &[String]) -> Vec<String> {
    let runtime = AgentRuntime::default();
    let is_file = |p: &str, f: &str| p == f || p.ends_with(&format!("/{f}"));
    paths
        .iter()
        .filter(|p| {
            p.starts_with(runtime.project_config_dir())
                || SENSITIVE_DIRS.iter().any(|d| p.starts_with(d))
                || SENSITIVE_FILES.iter().any(|f| is_file(p, f))
                || is_file(p, runtime.project_instruction_file())
        })
        .cloned()
        .collect()
}

/// The warning lines for `paths`, at most [`MAX_CHANGED_FILES`] of them named.
pub fn sensitive_warning(paths: &[String]) -> Vec<String> {
    let found = sensitive_paths(paths);
    if found.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "warning: this landing changes {} sensitive path(s); review them before you rely on them:",
        found.len()
    )];
    let more = found.len().saturating_sub(MAX_CHANGED_FILES);
    lines.extend(
        found
            .into_iter()
            .take(MAX_CHANGED_FILES)
            .map(|p| format!("  {p}")),
    );
    if more > 0 {
        lines.push(format!("  +{more} more"));
    }
    lines
}

/// The recorded changed files of `record` and of the runs it continues, without
/// duplicates (pure). The runs come from `runs`, by the rule of [`resume_predecessors`]:
/// each link confirmed from both sides, at most [`MAX_RESUME_CHAIN`] of them.
pub fn chain_changed_files(record: &RunRecord, runs: &[OneoffView]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    let mut listed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut next = Some(record);
    while let Some(run) = next {
        for file in &run.changed_files {
            if listed.insert(file) {
                files.push(file.clone());
            }
        }
        seen.push(&run.run_id);
        next = run
            .resumed_from
            .as_deref()
            .filter(|id| seen.len() <= MAX_RESUME_CHAIN && !seen.contains(id))
            .and_then(|id| runs.iter().map(|v| &v.record).find(|r| r.run_id == id))
            .filter(|before| before.resumed_by.as_deref() == Some(&run.run_id));
    }
    files
}

/// The sensitive-path warning of a landing that moved its target from `old_tip` to
/// `new_tip`: git lists what that changed, so the runs a resumed run continues and a
/// conflict resolver's edits count, and what only the target branch had changed does not.
/// When git cannot list it all, the recorded files of the chain fill in and a line says so.
pub(crate) fn landed_warning(
    project: &Path,
    record: &RunRecord,
    old_tip: &str,
    new_tip: &str,
) -> Vec<String> {
    let (mut paths, complete) = landed_paths(project, old_tip, new_tip);
    if !complete {
        let predecessors = project_dir_for(project)
            .map(|dir| resume_predecessors(&dir, record))
            .unwrap_or_default();
        for file in chain_changed_files(record, &predecessors) {
            if !paths.contains(&file) {
                paths.push(file);
            }
        }
    }
    let mut lines = sensitive_warning(&paths);
    if !complete {
        lines.push(format!(
            "warning: the list of changed paths is incomplete; see all of them with \
             `git diff --name-only {old_tip} {new_tip}`"
        ));
    }
    lines
}

/// The view of `run_id`, or why not.
fn view_of(project: &Path, run_id: &str) -> Result<(PathBuf, OneoffView), String> {
    if !super::store::valid_oneoff_run_id(run_id) {
        return Err(format!("{run_id:?} is not a one-off run id"));
    }
    let project_dir = project_dir_for(project)
        .ok_or_else(|| "no one-off directory for this project".to_owned())?;
    let view = load_view(&project_dir, run_id).map_err(|pick| pick.detail())?;
    Ok((project_dir, view))
}

/// Git-relevant planted findings in `work` against the baseline saved in `run_dir`
/// (strict without one). File reads only. They are a note; only the automatic removal of a
/// clone goes by them ([`super::removal`]).
pub(crate) fn git_relevant_planted(run_dir: &Path, work: &Path) -> Vec<planted::Finding> {
    planted_findings(run_dir, work, &planted::snapshot(work))
}

/// [`git_relevant_planted`] for a look at `work` that was taken already.
pub(crate) fn planted_findings(
    run_dir: &Path,
    work: &Path,
    now: &planted::Snapshot,
) -> Vec<planted::Finding> {
    let baseline = planted::load_baseline(run_dir).ok().flatten();
    planted::findings(baseline.as_ref(), now, work)
        .into_iter()
        .filter(planted::Finding::is_git_relevant)
        .collect()
}

/// What a note calls a run's own clone. The clone of a landing attempt is `land/<n>`.
pub(crate) const RUN_CLONE: &str = "the run's clone";

/// How a note begins, in a message and in the record. The place and the count follow.
const NOTE_OF_FINDINGS: &str = "entries that git could act on in ";

/// How many findings the line in the record names.
const MAX_NOTED: usize = 10;

/// The lines of a message about what was `found` in `place`, none without a finding.
pub(crate) fn findings_lines(place: &str, found: &[planted::Finding]) -> Vec<String> {
    if found.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "note: {NOTE_OF_FINDINGS}{place}: {} new or changed; nothing here starts them",
        found.len()
    )];
    let named = planted::render_bounded(found);
    lines.extend(named.iter().map(|line| format!("planted: {line}")));
    lines
}

/// Keep one line about what was `found` in `place` among the warnings of `record`, none
/// without a finding. A line that says the same stays where it is, so that a scan has nothing
/// to write.
pub(crate) fn note_findings(record: &mut RunRecord, place: &str, found: &[planted::Finding]) {
    let start = format!("{NOTE_OF_FINDINGS}{place}: ");
    let now = (!found.is_empty()).then(|| {
        let names: Vec<String> = found.iter().map(planted::Finding::render).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        format!(
            "{start}{} new or changed ({}); nothing here starts them",
            found.len(),
            first_of(&names, MAX_NOTED)
        )
    });
    let of_place = |line: &&String| line.starts_with(&start);
    if record.warnings.iter().filter(of_place).eq(&now) {
        return;
    }
    record.warnings.retain(|line| !line.starts_with(&start));
    record.warnings.extend(now);
}

/// Says that the state of `place` before a session could not be saved.
pub(crate) fn no_baseline(place: &str, why: &std::io::Error) -> String {
    format!(
        "the state of {place} at the start could not be saved ({why}), so every entry there \
         that git could act on counts as new"
    )
}

/// Note in the record of `view` what is in the clone the landing reads, and return the lines
/// for its message. Reads files only. The project itself is no clone of an agent's.
fn note_findings_in_source(view: &mut OneoffView, source: &RunSource) -> Vec<String> {
    let RunSource::Clone(clone) = source else {
        return Vec::new();
    };
    let found = git_relevant_planted(&view.run_dir, clone);
    note_findings(&mut view.record, RUN_CLONE, &found);
    findings_lines(RUN_CLONE, &found)
}

/// Write the record, or log why it could not be written and return that as a line for the
/// message: `what` and the error. The outcome the record describes stands either way.
pub(crate) fn write_or_say(run_dir: &Path, record: &RunRecord, what: &str) -> Option<String> {
    let error = write_record(run_dir, record).err()?;
    let line = format!("{what}: {error}");
    tracing::warn!(run_dir = %run_dir.display(), "{line}");
    Some(line)
}

/// What is said of a landing whose record could not be written.
const LANDING_NOT_RECORDED: &str = "the landing succeeded but could not be recorded";

/// Whether `branch` is one of the branches this program keeps for its runs. They are deleted
/// once their work is elsewhere, so none of them counts as elsewhere: none is the target of a
/// landing, and none is a reason to delete another.
pub(crate) fn is_run_branch(branch: &str) -> bool {
    branch.starts_with(BRANCH_PREFIX)
}

/// Why nothing lands in the run's branch `branch`.
fn no_target(branch: &str) -> String {
    format!(
        "{branch:?} is a run's branch, which is never a target; name another with --into <branch>"
    )
}

/// The full ref a run's work is tracked under in the user's project.
pub(crate) fn tracked_ref(run_id: &str) -> String {
    format!("refs/heads/{BRANCH_PREFIX}{run_id}")
}

/// The commit the full ref `reference` points at in `project`; `None` when git says there
/// is no such ref. A git that fails, or prints a warning instead of an answer (a broken
/// ref), is an error: whoever asks keeps or refuses, and never takes it for "no such ref".
pub(crate) fn ref_commit(project: &Path, reference: &str) -> Result<Option<String>, String> {
    Ok(ref_commits(project, &[reference])?.remove(0))
}

/// [`ref_commit`] for each of `references`, from one answer.
pub(crate) fn ref_commits(
    project: &Path,
    references: &[&str],
) -> Result<Vec<Option<String>>, String> {
    ref_commits_with(&|args| git_in(project, args), references)
}

/// Runs git with these arguments: in the project, or in a clone an agent wrote.
pub(crate) type RunsGit<'a> = &'a dyn Fn(&[&str]) -> push::GitRun;

/// [`ref_commits`] of the repository in which `git` runs.
pub(crate) fn ref_commits_with(
    git: RunsGit<'_>,
    references: &[&str],
) -> Result<Vec<Option<String>>, String> {
    may_ask_git("for-each-ref")?;
    let mut args = vec!["for-each-ref", "--format=%(objectname) %(refname)"];
    args.extend_from_slice(references);
    let listed = git(&args);
    // A pattern also matches refs below `<reference>/`.
    let commit = |reference: &&str| {
        listed.stdout.lines().find_map(|line| {
            let (sha, name) = line.split_once(' ')?;
            (name == *reference && push::is_hex_sha(sha)).then(|| sha.to_owned())
        })
    };
    let found: Vec<Option<String>> = references.iter().map(commit).collect();
    let missing = found.iter().any(Option::is_none);
    if !listed.success || (missing && !listed.last_error.is_empty()) {
        return Err(format!(
            "could not read {}: {}",
            references.join(" or "),
            listed.last_error
        ));
    }
    Ok(found)
}

/// Says that git did not answer `question`, with its text.
fn no_answer(question: &str, run: &push::GitRun) -> String {
    let text = super::merge::clean_text(&push::redact_urls(&run.last_error), 200);
    let text = match text.as_str() {
        "" => "it ended without a word",
        text => text,
    };
    format!("git gave no answer to whether {question}: {text}")
}

/// Whether `new` has the commit `old` in its history, in the repository in which `git` runs.
/// A commit that is proved missing there is in no history. Whatever else git does not
/// answer is an error: whoever asks keeps or refuses, and never takes it for a no.
pub(crate) fn is_ancestor(git: RunsGit<'_>, old: &str, new: &str) -> Result<bool, String> {
    may_ask_git("merge-base")?;
    let asked = git(&["merge-base", "--is-ancestor", old, new]);
    if asked.success {
        return Ok(true);
    }
    let short = |name: &str| match push::is_hex_sha(name) {
        true => name[..12].to_owned(),
        false => name.to_owned(),
    };
    let question = format!("{} is in {}", short(old), short(new));
    if asked.last_error.is_empty() {
        // A git that a signal ended is as silent as one that says no.
        let outside = git(&["rev-list", "--max-count=1", old, "--not", new]);
        return match outside.success && !outside.stdout.is_empty() {
            true => Ok(false),
            false => Err(no_answer(&question, &outside)),
        };
    }
    if push::is_hex_sha(old) {
        let there = git(&["cat-file", "-e", old]);
        if !there.success && there.last_error.is_empty() {
            return Ok(false);
        }
    }
    Err(no_answer(&question, &asked))
}

/// [`is_ancestor`] in `project`.
pub(crate) fn is_in(project: &Path, old: &str, new: &str) -> Result<bool, String> {
    is_ancestor(&|args| git_in(project, args), old, new)
}

/// The branch the checkout `project` is on, `None` when its HEAD is detached.
pub(crate) fn checked_out_branch(project: &Path) -> Result<Option<String>, String> {
    may_ask_git("symbolic-ref")?;
    let head = git_in(project, &["symbolic-ref", "-q", "HEAD"]);
    if head.success {
        let branch = head.stdout.strip_prefix("refs/heads/");
        return Ok(branch.map(str::to_owned));
    }
    let mut last = head;
    if last.last_error.is_empty() {
        // The name of a detached HEAD is `HEAD`.
        last = git_in(project, &["rev-parse", "--symbolic-full-name", "HEAD"]);
        if last.success && last.stdout == "HEAD" {
            return Ok(None);
        }
    }
    Err(no_answer("the checkout is on a branch", &last))
}

/// How a fetch names a run clone or land clone as its source: an option and the git directory,
/// the last arguments before the refspec. Every fetch from such a clone takes them from here.
///
/// A fetch starts a git in its source, which reads the configuration there. With the option
/// that git has no transport, so it starts nothing the clone names, and it takes the cuts in
/// the clone's history from the launcher's record. It would follow a `.git` that leads to
/// another repository, so the git data has to be the clone's own.
pub(crate) fn from_agent_clone(clone: &Path) -> Result<[OsString; 2], String> {
    let own = own_clone_data(clone).map_err(not_readable)?;
    let option = upload_pack_of_clone(&own.root).map_err(not_readable)?;
    Ok([option, own.git_dir.into()])
}

/// Give the existing `clone` of a run a record of what leads out of its git data, unless it
/// has one ([`adopt_clone`]). The project has to be asked for first: what it takes objects
/// from may be in the clone too.
pub(crate) fn adopt(project: &Path, clone: &Path) -> Result<(), String> {
    if has_record(clone) {
        return Ok(());
    }
    own_project(project)?;
    adopt_clone(project, clone).map_err(not_readable)
}

fn not_readable(why: String) -> String {
    format!("the clone cannot be read: {why}")
}

/// The arguments of a hardened fetch of `refspec` from `source`, the arguments that name it. A
/// refspec may be the id of a commit: from the second version of the protocol on, a source
/// gives every commit it has, without a ref that names it.
pub(crate) fn fetch_from(
    source: impl IntoIterator<Item = OsString>,
    refspec: &str,
) -> Vec<OsString> {
    let options = ["--quiet", "--no-tags", "--no-recurse-submodules"];
    let mut args: Vec<OsString> = vec!["-c".into(), "protocol.version=2".into(), "fetch".into()];
    args.extend(options.map(OsString::from));
    args.extend(source);
    args.push(refspec.into());
    args
}

/// Whether `commit` is in `project` with everything before it. A fetch from a source that
/// leaves history out can bring a commit without its parents and still end well.
///
/// The branches and tags of the project are taken to be whole, up to where the project itself
/// is cut.
pub(crate) fn arrived_whole(project: &Path, commit: &str) -> Result<(), String> {
    let args = [
        "rev-list",
        "--count",
        commit,
        "--not",
        "--branches",
        "--tags",
    ];
    let counted = git_in(project, &args);
    if counted.success && counted.stdout.parse::<u64>().is_ok() {
        return Ok(());
    }
    let short = &commit[..commit.len().min(12)];
    let why = match counted.last_error.as_str() {
        "" => "git ended without a word".to_owned(),
        why => push::redact_urls(why),
    };
    Err(format!(
        "{short} did not arrive with its whole history: {why}"
    ))
}

/// Track the run's `head` in `project` as `refs/heads/gsd-oneoff/<run-id>` so that
/// `git branch --no-merged` shows unmerged work (quick 261103-hx7, D-02, C-06).
///
/// `Ok(ref)` when the branch was made or already pointed at `head`; `Err(note)` says why not.
/// The commit is fetched by its id, so that no fetch writes a ref, and the fetch starts nothing
/// that the clone names ([`from_agent_clone`]). The branch is then made only where nothing has
/// its name: one that is there is not overwritten, and no symbolic ref is followed.
pub(crate) fn track_branch(
    project: &Path,
    work: &Path,
    run_id: &str,
    head: &str,
) -> Result<String, String> {
    let reference = tracked_ref(run_id);
    let taken = |at: &str| {
        format!(
            "a branch {BRANCH_PREFIX}{run_id} already exists at {}; not overwritten",
            &at[..at.len().min(12)]
        )
    };
    if let Some(existing) = own_branch(project, run_id)? {
        return if existing == head {
            // The name may have been read through a link.
            own_project(project).map(|_| reference)
        } else {
            Err(taken(&existing))
        };
    }
    let not_fetched = |why: &str| {
        let why = push::redact_urls(why);
        format!("could not fetch the run's branch into the project: {why}")
    };
    let source = from_agent_clone(work).map_err(|why| not_fetched(&why))?;
    step("track the run's branch");
    let args = fetch_from(source, head);
    let fetch = super::hooks::git_for_run(project, run_id, &args, push::GIT_FETCH);
    if !fetch.success {
        return Err(not_fetched(&fetch.last_error));
    }
    // FETCH_HEAD is not asked: another run of the project may settle at the same time.
    arrived_whole(project, head).map_err(|why| not_fetched(&why))?;
    step("make the run's branch");
    let message = format!("gsd-meta-manager: track {run_id}");
    // The empty old value says that there is no ref of this name yet.
    let args = [
        "update-ref",
        "--no-deref",
        "-m",
        &message,
        &reference,
        head,
        "",
    ];
    let made = super::hooks::git_for_run(project, run_id, &args, push::GIT_QUICK);
    let not_made = || {
        let why = push::redact_urls(&made.last_error);
        format!("could not make the branch {BRANCH_PREFIX}{run_id}: {why}")
    };
    match ref_commit(project, &reference)? {
        // When git failed, the name may have been read through a link in another repository.
        Some(sha) if sha == head && (made.success || own_project(project).is_ok()) => Ok(reference),
        Some(sha) if sha == head => Err(not_made()),
        Some(sha) => Err(taken(&sha)),
        None => Err(not_made()),
    }
}

fn git_in(dir: &Path, args: &[&str]) -> push::GitRun {
    push::git_in(dir, args, push::GIT_QUICK)
}

/// The longest `git diff` of a landed merge may run.
pub(super) const DIFF_BUDGET: Duration = Duration::from_secs(60);

/// The longest the full diff export may run.
const EXPORT_BUDGET: Duration = Duration::from_secs(120);

/// The `git diff` arguments every read of a merge's diff shares, so the shortstat, the
/// numstat, the hunks and the export agree (klf, I-03): [`diff_args`], first parent
/// against the merge.
fn merge_diff_args(project: &Path, flags: &[&str], merge_sha: &str) -> Vec<OsString> {
    diff_args(project, flags, &format!("{merge_sha}^1"), merge_sha)
}

/// `git diff <flags> <from> <to>` in `project`: no external driver, no textconv, no
/// color, no rename detection. A submodule is shown as its two commit ids: for more than that
/// git starts another git in it, which uses the settings there, and a run can write those.
pub(super) fn diff_args(project: &Path, flags: &[&str], from: &str, to: &str) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-C".into(), project.as_os_str().to_owned(), "diff".into()];
    args.extend(
        [
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--submodule=short",
        ]
        .iter()
        .map(OsString::from),
    );
    args.extend(flags.iter().map(OsString::from));
    args.push(from.into());
    args.push(to.into());
    args
}

/// The longest path [`landed_paths`] returns, in characters.
const MAX_LANDED_PATH: usize = 4096;

/// The paths that differ between the commits `from` and `to` of `project`,
/// control-cleaned: what a landing that moved a branch from one to the other brought in,
/// a conflict resolver's own edits included. The flag is `false` when git could not list
/// them all: it failed, or the list was cut at its cap.
fn landed_paths(project: &Path, from: &str, to: &str) -> (Vec<String>, bool) {
    if !push::is_hex_sha(from) || !push::is_hex_sha(to) {
        return (Vec::new(), false);
    }
    let diff = push::git_capped(
        diff_args(project, &["--name-only", "-z"], from, to),
        super::merge::NUMSTAT_MAX_BYTES,
        usize::MAX,
        DIFF_BUDGET,
    );
    // Every path ends with a NUL; what follows the last one was cut.
    let listed = diff.stdout.rsplit_once('\0').map_or("", |(all, _)| all);
    let paths = listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| super::merge::clean_text(path, MAX_LANDED_PATH))
        .collect();
    (paths, diff.success && !diff.truncated)
}

/// The diff of a landed merge commit against its first parent, for the TUI's `d`
/// (quick 261103-klf, L-6, C-19, C-20, I-03). Three bounded reads through hardened git
/// in the project, none of which holds more than its cap in memory: the totals
/// (`--shortstat`), the per-file summary (`--numstat -z`, 2000 files / 1 MiB) and the
/// hunks (5000 lines / 512 KiB, after which git is killed). The view is headed by the
/// conflicted files and, when the hunks were cut, closed by a `truncated — ` marker.
/// Blocking: the caller runs it on `spawn_blocking`.
pub fn merge_diff(
    project: &Path,
    merge_sha: &str,
    conflicted: &[String],
) -> Result<Vec<String>, String> {
    use super::merge::{
        diff_view, parse_numstat_z, parse_shortstat, DIFF_MAX_BYTES, DIFF_MAX_FILES,
        DIFF_MAX_LINES, NUMSTAT_MAX_BYTES,
    };
    if !push::is_hex_sha(merge_sha) {
        return Err("the recorded merge commit is not a commit id".to_owned());
    }
    let fail =
        |what: &str, why: &str| format!("git could not diff {} ({what}): {why}", &merge_sha[..12]);
    let stat = push::git_capped(
        merge_diff_args(project, &["--shortstat"], merge_sha),
        4096,
        16,
        DIFF_BUDGET,
    );
    if !stat.success {
        return Err(fail("totals", &stat.last_error));
    }
    let numstat = push::git_capped(
        merge_diff_args(project, &["--numstat", "-z"], merge_sha),
        NUMSTAT_MAX_BYTES,
        usize::MAX,
        DIFF_BUDGET,
    );
    if !numstat.success {
        return Err(fail("files", &numstat.last_error));
    }
    let hunks = push::git_capped(
        merge_diff_args(project, &[], merge_sha),
        DIFF_MAX_BYTES,
        DIFF_MAX_LINES,
        DIFF_BUDGET,
    );
    if !hunks.success {
        return Err(fail("hunks", &hunks.last_error));
    }
    let rows = parse_numstat_z(&numstat.stdout);
    let rows_truncated = numstat.truncated || rows.len() > DIFF_MAX_FILES;
    Ok(diff_view(
        conflicted,
        &parse_shortstat(&stat.stdout),
        &rows,
        rows_truncated,
        &hunks.stdout,
        hunks.truncated,
    ))
}

/// Write the full diff of a landed merge commit to
/// `<run-dir>/land/merge-<sha12>.diff` and return the path (klf, C-21, I-04, T-klf-02).
///
/// git's stdout goes straight into the file, never through memory. `land/` is created
/// `0700` if missing; the file is opened `O_NOFOLLOW | O_CREAT | O_TRUNC` with mode
/// `0600`, so a symlink planted at that path fails the export instead of being followed.
/// Blocking: the caller runs it on `spawn_blocking`.
pub fn export_merge_diff(
    project: &Path,
    run_dir: &Path,
    merge_sha: &str,
) -> Result<PathBuf, String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if !push::is_hex_sha(merge_sha) {
        return Err("the recorded merge commit is not a commit id".to_owned());
    }
    let land = run_dir.join(super::LAND_DIR);
    match fs::DirBuilder::new().mode(0o700).create(&land) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("create {}: {e}", land.display())),
    }
    let path = land.join(format!("merge-{}.diff", &merge_sha[..12]));
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(i32::try_from(rustix::fs::OFlags::NOFOLLOW.bits()).unwrap_or(0))
        .open(&path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let run = push::git_to_file(
        merge_diff_args(project, &[], merge_sha),
        file,
        EXPORT_BUDGET,
    );
    if run.success {
        Ok(path)
    } else {
        Err(format!(
            "git could not write the diff to {}: {}",
            path.display(),
            run.last_error
        ))
    }
}

/// Record a landing on the run. Returns the line that says it could not be recorded.
fn record_landing(view: &OneoffView, landing: Landing) -> Option<String> {
    let mut record = view.record.clone();
    record.landed.push(landing);
    // A later success clears the latest failure (I-19).
    record.land_failure = None;
    write_or_say(&view.run_dir, &record, LANDING_NOT_RECORDED)
}

/// The branch a landing moves, and whether the project's checkout has it checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub branch: String,
    pub checked_out: bool,
}

/// Which branch a landing aims at before it is looked up (pure, quick 261103-o2r, D-C).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TargetChoice {
    /// A named local branch (`--into`, or the one recorded at dispatch).
    Branch { name: String, explicit: bool },
    /// A legacy record: the checkout's current branch, as before.
    Checkout,
}

/// `--into` beats the recorded dispatch branch; a legacy record lands into the checkout's
/// branch; a detached dispatch needs `--into`.
pub(crate) fn choose_target(
    into: Option<&str>,
    recorded: &LandTarget,
) -> Result<TargetChoice, String> {
    match (into, recorded) {
        (Some(name), _) => Ok(TargetChoice::Branch {
            name: name.to_owned(),
            explicit: true,
        }),
        (None, LandTarget::Branch(name)) => Ok(TargetChoice::Branch {
            name: name.clone(),
            explicit: false,
        }),
        (None, LandTarget::Legacy) => Ok(TargetChoice::Checkout),
        (None, LandTarget::Detached { tip }) => Err(format!(
            "the run was dispatched on a detached HEAD (@{}); pass --into <branch> to say \
             where to land it",
            &tip[..tip.len().min(7)]
        )),
    }
}

/// The branch a record names, as a name below `refs/heads/`, or the one it stands for
/// ([`real_branch`]). Runs dispatched while a tag had the branch's name recorded git's
/// lengthened short form `heads/<name>`: that prefix goes unless a branch of the recorded
/// name exists.
pub(crate) fn recorded_branch(project: &Path, name: &str) -> Result<String, String> {
    match name.strip_prefix("heads/") {
        Some(rest) if ref_commit(project, &format!("refs/heads/{name}"))?.is_none() => {
            real_branch(project, rest)
        }
        _ => real_branch(project, name),
    }
}

/// The branch `name` stands for: where a symbolic ref below `refs/heads/` ends, and `name`
/// itself for anything else, a branch that does not exist included. git moves the branch a
/// symbolic ref ends at, so everything that is checked of a target, and everything that is
/// recorded of it, is about that one.
pub(crate) fn real_branch(project: &Path, name: &str) -> Result<String, String> {
    may_ask_git("symbolic-ref")?;
    let reference = format!("refs/heads/{name}");
    let question = format!("{name} is a symbolic ref");
    let ends_at = git_in(project, &["symbolic-ref", "-q", &reference]);
    if ends_at.success {
        let branch = ends_at.stdout.strip_prefix("refs/heads/");
        return branch.map(str::to_owned).ok_or_else(|| {
            format!(
                "{name:?} stands for {}, which is not a branch",
                ends_at.stdout
            )
        });
    }
    if !ends_at.last_error.is_empty() {
        return Err(no_answer(&question, &ends_at));
    }
    // A git that a signal ended is as silent as one that says no.
    let args = ["for-each-ref", "--format=%(refname) %(symref)", &*reference];
    let listed = git_in(project, &args);
    let points_on = |line: &str| {
        let (found, target) = line.split_once(' ').unwrap_or((line, ""));
        found == reference && !target.is_empty()
    };
    if !listed.success || listed.stdout.lines().any(points_on) {
        return Err(no_answer(&question, &listed));
    }
    Ok(name.to_owned())
}

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub path: PathBuf,
    /// The full ref the worktree has checked out; `None` when detached or bare.
    pub branch: Option<String>,
}

/// Parse `git worktree list --porcelain` output, with `-z` (NUL-separated fields) or
/// without (newline-separated). Pure.
pub(crate) fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut found: Vec<Worktree> = Vec::new();
    for field in text.split(['\0', '\n']) {
        if let Some(path) = field.strip_prefix("worktree ") {
            found.push(Worktree {
                path: PathBuf::from(path),
                branch: None,
            });
        } else if let (Some(reference), Some(last)) =
            (field.strip_prefix("branch "), found.last_mut())
        {
            last.branch = Some(reference.to_owned());
        }
    }
    found
}

/// Why a worktree needs a branch to stay as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UseKind {
    CheckedOut,
    /// An unfinished rebase moves the branch when it ends, and puts it back when aborted.
    Rebase,
    /// An unfinished bisect returns to the branch.
    Bisect,
}

/// One use of a branch by a worktree of the project ([`branches_in_use`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BranchUse {
    /// The full ref.
    pub reference: String,
    pub path: PathBuf,
    /// The worktree is the project itself.
    pub own: bool,
    pub kind: UseKind,
}

impl BranchUse {
    pub(crate) fn verb(&self) -> &'static str {
        match self.kind {
            UseKind::CheckedOut => "is checked out in",
            UseKind::Rebase => "is held by a rebase in",
            UseKind::Bisect => "is held by a bisect in",
        }
    }

    pub(crate) fn remedy(&self) -> &'static str {
        match self.kind {
            UseKind::CheckedOut => "check out another branch there first",
            UseKind::Rebase | UseKind::Bisect => "finish or abort it there first",
        }
    }
}

/// The text of a state file in a git directory, `None` when there is none.
fn read_state(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("could not read {}: {e}", path.display())),
    }
}

/// The branches the unfinished rebase or bisect in the git directory `git_dir` holds.
/// `git worktree list` calls such a worktree detached.
fn held_in(git_dir: &Path) -> Result<Vec<(String, UseKind)>, String> {
    let mut held = Vec::new();
    // `update-refs` has three lines for every branch the rebase moves: ref, old, new.
    for file in [
        "rebase-merge/head-name",
        "rebase-merge/update-refs",
        "rebase-apply/head-name",
    ] {
        for line in read_state(&git_dir.join(file))?.unwrap_or_default().lines() {
            if line.starts_with("refs/heads/") {
                held.push((line.trim_end().to_owned(), UseKind::Rebase));
            }
        }
    }
    // The name below `refs/heads/`, or the commit of a detached start.
    if let Some(start) = read_state(&git_dir.join("BISECT_START"))? {
        held.push((format!("refs/heads/{}", start.trim()), UseKind::Bisect));
    }
    Ok(held)
}

/// Every use of a branch by a worktree of `project`, the project's own checkout included:
/// checked out, or held by an unfinished rebase or bisect. What cannot be read is an error,
/// never "none": moving or deleting a branch a worktree uses would desync that worktree.
pub(crate) fn branches_in_use(project: &Path) -> Result<Vec<BranchUse>, String> {
    may_ask_git("worktree")?;
    let mut listed = git_in(project, &["worktree", "list", "--porcelain", "-z"]);
    if !listed.success {
        listed = git_in(project, &["worktree", "list", "--porcelain"]);
    }
    if !listed.success {
        return Err(format!(
            "could not list the project's worktrees: {}",
            listed.last_error
        ));
    }
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let own = real(project);
    let mut uses = Vec::new();
    let mut add = |reference: String, path: &Path, kind| {
        uses.push(BranchUse {
            reference,
            path: path.to_path_buf(),
            own: real(path) == own,
            kind,
        });
    };
    let mut worktrees = parse_worktrees(&listed.stdout);
    // Two questions, because a path may hold a line end.
    let asked = |which: &str| {
        let dir = git_in(project, &["rev-parse", which]);
        if !dir.success || dir.stdout.is_empty() {
            return Err(format!(
                "could not find the project's git directory: {}",
                dir.last_error
            ));
        }
        let dir = project.join(&dir.stdout);
        fs::canonicalize(&dir).map_err(|e| format!("could not read {}: {e}", dir.display()))
    };
    let common = asked("--git-common-dir")?;
    // The main worktree is the first in the list. git finds its path from that of the git
    // directory, and names the git directory itself when that is not in the checkout. The
    // project is the main worktree when it has no git directory of its own beside the common one.
    if let (true, Some(main)) = (asked("--git-dir")? == common, worktrees.first_mut()) {
        main.path = own.clone();
    }
    for worktree in &worktrees {
        if let Some(reference) = &worktree.branch {
            add(reference.clone(), &worktree.path, UseKind::CheckedOut);
        }
    }

    let main = worktrees.first().map_or(project, |w| w.path.as_path());
    let mut git_dirs = vec![(common.clone(), main.to_path_buf())];
    let linked = common.join("worktrees");
    let unreadable = |e: std::io::Error| format!("could not read {}: {e}", linked.display());
    match fs::read_dir(&linked) {
        Ok(entries) => {
            for entry in entries {
                let dir = entry.map_err(unreadable)?.path();
                let gitfile = read_state(&dir.join("gitdir"))?;
                let path = gitfile
                    .and_then(|text| Some(dir.join(text.trim_end()).parent()?.to_path_buf()))
                    .unwrap_or_else(|| dir.clone());
                git_dirs.push((dir, path));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(e)),
    }
    for (git_dir, path) in git_dirs {
        for (reference, kind) in held_in(&git_dir)? {
            add(reference, &path, kind);
        }
    }
    Ok(uses)
}

/// The uses of `branch` ([`branches_in_use`]).
fn uses_of(project: &Path, branch: &str) -> Result<Vec<BranchUse>, String> {
    let wanted = format!("refs/heads/{branch}");
    let mut uses = branches_in_use(project)?;
    uses.retain(|u| u.reference == wanted);
    Ok(uses)
}

/// The rebase or bisect that holds `branch`. What such a branch points at now is no proof
/// that work landed in it: ending or aborting the operation moves it.
pub(crate) fn held_by(project: &Path, branch: &str) -> Result<Option<BranchUse>, String> {
    Ok(uses_of(project, branch)?
        .into_iter()
        .find(|u| u.kind != UseKind::CheckedOut))
}

/// A branch name `--into` or a record names, checked before it reaches any git argv.
fn check_branch_name(project: &Path, name: &str) -> Result<(), String> {
    if name.starts_with('-') || !push::plausible_branch(name) {
        return Err(format!("{name:?} is not a usable branch name"));
    }
    let checked = git_in(project, &["check-ref-format", "--branch", name]);
    if !checked.success || checked.stdout != name {
        return Err(format!("{name:?} is not a usable branch name"));
    }
    Ok(())
}

/// Look the chosen target up in `project` (D-C): the name is validated and followed to its
/// branch ([`real_branch`]), a run's own branch and one that is gone refuse with the
/// `--into` hint, and a branch that another worktree has checked out, or that a rebase or bisect in any worktree
/// holds, refuses naming that worktree.
fn resolve_target(
    project: &Path,
    choice: TargetChoice,
    checkout_branch: Option<&str>,
) -> Result<Target, String> {
    let (branch, explicit) = match choice {
        TargetChoice::Checkout => (checkout_branch.unwrap_or_default().to_owned(), false),
        TargetChoice::Branch { name, explicit } => {
            check_branch_name(project, &name)?;
            (real_branch(project, &name)?, explicit)
        }
    };
    if is_run_branch(&branch) {
        return Err(no_target(&branch));
    }
    // An empty name is a detached HEAD, which the merge decision refuses.
    let checked_out = branch.is_empty() || checkout_branch == Some(branch.as_str());
    if !checked_out && ref_commit(project, &format!("refs/heads/{branch}"))?.is_none() {
        return Err(if explicit {
            format!("there is no local branch {branch:?} to land into")
        } else {
            format!(
                "the branch {branch:?} the run was dispatched from no longer exists; pass \
                 --into <branch>"
            )
        });
    }
    refuse_a_used_target(project, &branch)?;
    Ok(Target {
        branch,
        checked_out,
    })
}

/// The line that says which branch a landing went into when its target was named `given`.
fn stands_for(given: Option<&str>, branch: &str) -> Option<String> {
    let given = given.filter(|given| *given != branch)?;
    Some(format!("{given} stands for {branch}"))
}

/// Refuse a landing target that anything but the project's own plain checkout uses.
fn refuse_a_used_target(project: &Path, branch: &str) -> Result<(), String> {
    let used = uses_of(project, branch)?
        .into_iter()
        .find(|u| !u.own || u.kind != UseKind::CheckedOut);
    let Some(used) = used else {
        return Ok(());
    };
    let or_there = match used.kind {
        UseKind::CheckedOut => "land from that worktree or ",
        UseKind::Rebase | UseKind::Bisect => "",
    };
    Err(format!(
        "{branch:?} {} the worktree {}; {or_there}{}",
        used.verb(),
        used.path.display(),
        used.remedy()
    ))
}

/// Why [`merge`] did not end with a recorded landing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotLanded {
    /// The reason, for the user.
    pub why: String,
    /// git was asked to move the target branch and the branch could not be read at the new
    /// commit: it has the run's work or may have it, and nothing was recorded. For every
    /// other reason the branch is known not to have moved.
    pub is_unrecorded: bool,
}

impl From<String> for NotLanded {
    fn from(why: String) -> Self {
        NotLanded {
            why,
            is_unrecorded: false,
        }
    }
}

impl From<NotLanded> for String {
    fn from(not_landed: NotLanded) -> Self {
        not_landed.why
    }
}

/// What is said when git was asked to move the target branch, did not say that it did, and
/// the branch could not be read afterwards because of `why`.
fn may_have_landed(why: &str) -> String {
    format!("{why}; it may have landed, and nothing was recorded")
}

/// Move `branch` of `project` from `old` to `new` with `git update-ref` and the expected
/// old value, never touching a working tree or an index (quick 261103-o2r, D-C, I-05).
/// The tip and the uses of the branch are read again right before; any change refuses
/// with nothing changed. A symbolic ref is not followed: `branch` is the name of a branch.
pub(crate) fn update_target(
    project: &Path,
    branch: &str,
    new: &str,
    old: &str,
    run_id: &str,
) -> Result<Forwarded, String> {
    let reference = format!("refs/heads/{branch}");
    let moved = || format!("the target branch {branch} moved during the landing; nothing changed");
    if ref_commit(project, &reference)?.as_deref() != Some(old) {
        return Err(moved());
    }
    if let Some(used) = uses_of(project, branch)?.first() {
        return Err(if used.own && used.kind == UseKind::CheckedOut {
            format!(
                "the target branch {branch} was checked out during the landing; nothing changed"
            )
        } else {
            format!(
                "{branch:?} {} the worktree {}; nothing changed",
                used.verb(),
                used.path.display()
            )
        });
    }
    step("move the target branch");
    let message = format!("gsd-meta-manager: land {run_id}");
    let updated = super::hooks::git_for_run(
        project,
        run_id,
        &[
            "update-ref",
            "--no-deref",
            "-m",
            &message,
            &reference,
            new,
            old,
        ],
        push::GIT_QUICK,
    );
    // The branch itself says whether the landing happened, not git's exit status. That only
    // tells what to say when the branch cannot be read.
    match ref_commit(project, &reference) {
        Ok(found) if found.as_deref() == Some(new) => Ok(Forwarded::Landed {
            complaint: None,
            hooks_not_run: Vec::new(),
        }),
        Ok(found) if !updated.success && found.as_deref() == Some(old) => Err(format!(
            "git did not update the target branch {branch}: {}; nothing changed",
            push::redact_urls(&updated.last_error)
        )),
        Ok(_) => Err(moved()),
        Err(why) if updated.success => Ok(Forwarded::Unrecorded(format!(
            "the branch {branch} was updated and has the run's work; only reading it back \
             failed: {why}; the landing was not recorded; land the run again to record it"
        ))),
        Err(why) => Ok(Forwarded::Unrecorded(may_have_landed(&why))),
    }
}

/// `git status` in the checkout of `project`, for the run `run_id`. The answer is empty for a
/// clean checkout ([`checkout_status`], [`without_ignored_submodules`]). It starts the owner's
/// filters, so git is not kept from writing elsewhere ([`super::hooks::status_for_run`]).
pub(crate) fn status_in(project: &Path, run_id: &str) -> push::GitRun {
    let args = checkout_status(&[]);
    let status = super::hooks::status_for_run(project, run_id, &args, push::GIT_QUICK);
    without_ignored_submodules(project, status)
}

/// The arguments of a `git status` in the user's checkout, `more` behind them. git leaves the
/// index as it is, also when that is out of date.
///
/// Of a submodule or a nested repository git compares only the commit. To look at the files
/// it would start another git in there, which uses the settings there, and a run can write
/// those. Only an option has priority over the `ignore` of the submodule itself.
fn checkout_status(more: &[&'static str]) -> Vec<&'static str> {
    let args = [
        "--no-optional-locks",
        "status",
        "--porcelain=v2",
        "-z",
        "--no-renames",
        "--no-show-stash",
        "--ignore-submodules=dirty",
    ];
    [&args, more].concat()
}

/// `status`, the answer to [`checkout_status`], without the submodules that the owner told git
/// to ignore wholly: plain `git status` does not list them either, unless the change is staged.
/// While his settings cannot be read nothing is left out.
fn without_ignored_submodules(project: &Path, mut status: push::GitRun) -> push::GitRun {
    let mut entries: Vec<&str> = status.stdout.split('\0').collect();
    if !status.success || !entries.iter().any(|entry| moved_submodule(entry).is_some()) {
        return status;
    }
    let Some(settings) = SubmoduleSettings::read(project) else {
        return status;
    };
    entries.retain(|entry| !moved_submodule(entry).is_some_and(|at| settings.ignore(at)));
    status.stdout = entries.join("\0");
    status
}

/// The path of the submodule in an entry of [`checkout_status`] that says it is not at the
/// commit in the index, or not there. `None` for a staged change and for everything else.
fn moved_submodule(entry: &str) -> Option<&str> {
    let fields: Vec<&str> = entry.splitn(9, ' ').collect();
    let ["1", changed, submodule, _, _, _, _, _, path] = fields[..] else {
        return None;
    };
    (changed.starts_with('.') && submodule.starts_with('S')).then_some(path)
}

/// What a project says about its submodules, as pairs of key and value in git's order.
struct SubmoduleSettings {
    config: Vec<(String, String)>,
    gitmodules: Vec<(String, String)>,
}

impl SubmoduleSettings {
    /// `None` when git does not list them.
    fn read(project: &Path) -> Option<SubmoduleSettings> {
        let list = |args: &[&str]| {
            let listed = git_in(project, args);
            let entries = listed.stdout.split('\0').filter(|entry| !entry.is_empty());
            let pairs = entries.map(|entry| {
                let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
                (key.to_owned(), value.to_owned())
            });
            listed.success.then(|| pairs.collect())
        };
        let config = list(&["config", "--null", "--list"])?;
        let gitmodules = match is_there(&project.join(".gitmodules")) {
            Ok(false) => Vec::new(),
            Ok(true) => list(&["config", "--null", "--file", ".gitmodules", "--list"])?,
            Err(_) => return None,
        };
        Some(SubmoduleSettings { config, gitmodules })
    }

    /// Whether the submodule at `path` is ignored wholly. The config decides before
    /// `.gitmodules`, and that before `diff.ignoreSubmodules`, the only one that counts for a
    /// repository without a name in `.gitmodules`.
    fn ignore(&self, path: &str) -> bool {
        // Two names that are not UTF-8 can look the same here.
        if path.contains('\u{fffd}') {
            return false;
        }
        let last = |settings: &[(String, String)], key: &str| {
            let mut found = settings.iter().rev().filter(|(name, _)| name == key);
            found.next().map(|(_, value)| value == "all")
        };
        let everywhere = last(&self.config, "diff.ignoresubmodules").unwrap_or(false);
        let names = self.gitmodules.iter().filter_map(|(key, value)| {
            let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
            (value == path).then_some(name)
        });
        let mut ignored = names.map(|name| {
            let key = format!("submodule.{name}.ignore");
            let own = last(&self.config, &key).or_else(|| last(&self.gitmodules, &key));
            own.unwrap_or(everywhere)
        });
        match ignored.next() {
            Some(first) => first && ignored.all(|is_ignored| is_ignored),
            None => everywhere,
        }
    }
}

/// How [`fast_forward_checkout`] or [`update_target`] ended when it did not fail before it
/// asked git to move the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Forwarded {
    /// The branch was read at the new commit.
    Landed {
        /// The line that says what git complained about.
        complaint: Option<String>,
        /// The hooks of the project that did not run, each with the reason.
        hooks_not_run: Vec<String>,
    },
    /// The branch has the run's work, or may have it or get it, and it could not be read at
    /// the new commit. The text says which.
    Unrecorded(String),
    /// The branch was not at its expected tip any more; nothing was merged.
    Moved,
    /// The user asked for a stop before the merge began; nothing was merged.
    Stopped(StopKind),
    /// git was cut short: the branch is where it was, and the checkout is not. The text has a
    /// few lines that say what is half done and how to undo or finish it.
    HalfDone(String),
}

/// The most files in the way that a refusal names.
const NAMED_OBSTACLES: usize = 5;

/// The untracked and ignored files of the checkout `project` at paths that `new` adds to
/// `tip`. git's own check calls an ignored file expendable.
fn files_in_the_way(project: &Path, tip: &str, new: &str) -> Result<Vec<String>, String> {
    let mut args = diff_args(project, &["--name-only", "-z", "--diff-filter=A"], tip, new);
    args.insert(2, "--literal-pathspecs".into());
    let added = push::git(args, DIFF_BUDGET);
    if !added.success {
        return Err(format!(
            "could not list the files the landing adds: {}",
            added.last_error
        ));
    }
    let mut suspects: Vec<String> = Vec::new();
    for path in added.stdout.split('\0').filter(|p| !p.is_empty()) {
        // The path itself, or the file that stands where one of its directories goes.
        let taken = Path::new(path)
            .ancestors()
            .filter(|a| !a.as_os_str().is_empty())
            .find_map(|a| match fs::symlink_metadata(project.join(a)) {
                Ok(meta) if a == Path::new(path) || !meta.is_dir() => Some(Ok(a)),
                Ok(_) => None,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    None
                }
                Err(e) => Some(Err(format!("could not look at {path}: {e}"))),
            })
            .transpose()?;
        if let Some(taken) = taken.and_then(Path::to_str) {
            if !suspects.iter().any(|s| s == taken) {
                suspects.push(taken.to_owned());
            }
        }
    }
    let mut found = Vec::new();
    for path in &suspects {
        // Empty for a path that git tracks: the merge replaces or removes that one.
        let others = git_in(
            project,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--others",
                "-z",
                "--",
                path,
            ],
        );
        if !others.success {
            return Err(format!("could not look at {path}: {}", others.last_error));
        }
        found.extend(
            others
                .stdout
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_owned),
        );
    }
    Ok(found)
}

/// Fast-forward the checkout of `project`, which has `branch` checked out at `tip`, to its
/// descendant `new` with the user's own git. The branch's merge options cannot turn it into a
/// merge that leaves the branch where it was.
///
/// It stashes nothing and stays out of submodules, whatever the user's settings say: a stash
/// starts another git in each of them, which uses the settings there, and a run can write
/// those. A changed file that the merge would touch stops git.
///
/// It starts the hooks the project had when the run with the run dir `run_dir` was started
/// ([`ForMerge`]), and no other.
///
/// git is not cut off half-way: neither Ctrl-C nor a time limit ends it. It is left to itself
/// when the branch is at `new` and a hook does not end, and after a second Ctrl-C.
///
/// Afterwards the branch alone decides: it is read, and unless it is at `new` nothing
/// landed, whatever git's exit status was. When git ended by itself or was killed, what it
/// left in the checkout is looked at ([`Leftovers`]), and whether it lacked an LFS object. `Err`
/// says why trying again cannot help.
pub(crate) fn fast_forward_checkout(
    project: &Path,
    run_dir: &Path,
    branch: &str,
    tip: &str,
    new: &str,
    stop: &dyn Fn() -> Option<StopKind>,
) -> Result<Forwarded, String> {
    let refused = |why| format!("{why}; nothing was merged");
    own_project(project).map_err(refused)?;
    let reference = format!("refs/heads/{branch}");
    if checked_out_branch(project)?.as_deref() != Some(branch) {
        return Err("the checkout switched branches; nothing was merged".to_owned());
    }
    refuse_a_used_target(project, branch)?;
    if ref_commit(project, &reference)?.as_deref() != Some(tip) {
        return Ok(Forwarded::Moved);
    }
    let in_the_way = files_in_the_way(project, tip, new)?;
    if !in_the_way.is_empty() {
        return Err(format!(
            "the landing would overwrite files in the checkout that git does not track: \
             {}; move them away first; nothing was merged",
            some_names(&in_the_way)
        ));
    }
    let hooks = ForMerge::prepare(project, run_dir, tip, new)
        .map_err(|why| format!("{why}; nothing was merged"))?;
    if let Some(kind) = stop() {
        return Ok(Forwarded::Stopped(kind));
    }
    let mut args = hooks.args.clone();
    // The hooks of the merge see this setting too.
    args.extend(["-c".into(), "submodule.recurse=false".into()]);
    args.extend(["-C".into(), project.into()]);
    let merge = [
        "merge",
        "--ff-only",
        "--no-squash",
        "--commit",
        "--no-overwrite-ignore",
        // `-c merge.autoStash=false` would lose against the branch's merge options.
        "--no-autostash",
        "--quiet",
        new,
    ];
    args.extend(merge.iter().map(OsString::from));
    step("fast-forward the checkout");
    // Once more right before git writes.
    own_project(project).map_err(refused)?;
    let began = Instant::now();
    let mut look_at = merge_budget();
    // Asked every MERGE_POLL while git runs.
    let mut may_leave = || {
        if stop_escalated() {
            return true;
        }
        if began.elapsed() < look_at {
            return false;
        }
        look_at += merge_budget();
        ref_commit(project, &reference).is_ok_and(|at| at.as_deref() == Some(new))
    };
    let ended = run_undisturbed("git", &args, MERGE_ENV, MERGE_POLL, &mut may_leave);
    let is_left = matches!(ended, Undisturbed::Left);
    let hooks_not_run = if is_left { hooks.keep() } else { hooks.not_run };
    let complaint = match ended {
        Undisturbed::Ended { status, .. } if status.success() => None,
        Undisturbed::Ended {
            status,
            stderr_line,
        } => Some(match stderr_line.as_str() {
            "" => format!("failed: {status}"),
            line => format!("failed: {}", push::redact_urls(line)),
        }),
        Undisturbed::NotStarted(why) => Some(format!("did not start: {why}")),
        Undisturbed::Left => Some("is still at work, for example in a hook".to_owned()),
    };
    let found = ref_commit(project, &reference);
    if found.as_ref().is_ok_and(|at| at.as_deref() == Some(new)) {
        let complaint =
            complaint.map(|why| format!("warning: {branch} was advanced, but git merge {why}"));
        return Ok(Forwarded::Landed {
            complaint,
            hooks_not_run,
        });
    }
    // Whatever the branch says now, git may still move it.
    if is_left {
        return Ok(Forwarded::Unrecorded(format!(
            "git merge is still at work on {branch}, so the landing is not recorded yet. The \
             next `task list` or landing records it once {branch} has the run's work"
        )));
    }
    let found = match found {
        Ok(found) => found,
        // A git that ended well is no proof here: the checkout may have switched branches.
        Err(why) => return Ok(Forwarded::Unrecorded(may_have_landed(&why))),
    };
    if found.as_deref() != Some(tip) {
        return Ok(Forwarded::Moved);
    }
    let complaint = complaint.map(|why| match super::lfs::missing(project, tip, new) {
        Some(missing) => with_missing_objects(&why, &missing),
        None => why,
    });
    let left = Leftovers::of(project, branch, tip, new);
    if left.is_half_done() {
        let why = complaint.unwrap_or_else(|| "did not advance the branch".to_owned());
        return Ok(Forwarded::HalfDone(
            left.advice(project, branch, tip, &why).join("\n"),
        ));
    }
    let locks = left.locks.unwrap_or_default();
    let locks = match locks.first() {
        Some(lock) => format!("; {} is there", lock.display()),
        None => String::new(),
    };
    Err(match complaint {
        Some(why) => format!("git merge --ff-only {why}{locks}"),
        None => format!(
            "git merge --ff-only did not advance {branch} (did the checkout switch branches?); \
             nothing was recorded"
        ),
    })
}

/// `why`, git's words about the merge, with `missing` behind it, which says what LFS objects it
/// needs. git's words are cut where the whole would not fit into a reason: a cut id is of no use.
fn with_missing_objects(why: &str, missing: &str) -> String {
    let around = "git merge --ff-only ...; ".len();
    let room = MAX_REASON.saturating_sub(around + missing.chars().count());
    let mut said = super::merge::clean_text(why, room);
    if said.chars().count() < why.chars().count() {
        said.push_str("...");
    }
    format!("{said}; {missing}")
}

/// [`MERGE_BUDGET`], or what a test set.
#[cfg(not(test))]
fn merge_budget() -> Duration {
    MERGE_BUDGET
}

#[cfg(test)]
fn merge_budget() -> Duration {
    tests::BUDGET.get().unwrap_or(MERGE_BUDGET)
}

/// The most files a command that undoes a landing names.
const NAMED_IN_A_COMMAND: usize = 100;

/// The first of `names` as they are shown, and how many more there are.
fn some_names(names: &[String]) -> String {
    let mut shown: Vec<String> = names
        .iter()
        .take(NAMED_OBSTACLES)
        .map(|name| super::merge::clean_text(name, 200))
        .collect();
    if names.len() > NAMED_OBSTACLES {
        shown.push(format!("and {} more", names.len() - NAMED_OBSTACLES));
    }
    shown.join(", ")
}

/// `text` as a word of a command, `None` when the word would not be the text.
fn exact_word(text: &str) -> Option<String> {
    let is_shown = crate::text::render_for_terminal(text).to_string() == text;
    (is_shown && !is_garbled(text)).then(|| shell_word(text))
}

/// `rm` for `paths`, in backquotes, and what has to be said of those it cannot name.
fn delete_command(paths: &[PathBuf]) -> String {
    let named = |path: &PathBuf| path.to_str().and_then(exact_word);
    let (words, unnamed): (Vec<_>, Vec<_>) = paths.iter().map(named).partition(Option::is_some);
    let more = words.len().saturating_sub(NAMED_IN_A_COMMAND) + unnamed.len();
    let words: Vec<String> = words
        .into_iter()
        .flatten()
        .take(NAMED_IN_A_COMMAND)
        .collect();
    let mut said = Vec::new();
    if !words.is_empty() {
        said.push(format!("`rm -f -- {}`", words.join(" ")));
    }
    if more > 0 {
        said.push(format!("{more} more whose names are not in a command here"));
    }
    said.join(", and ")
}

/// What a fast-forward that was cut short left in the checkout. Each part is an error when it
/// could not be read.
struct Leftovers {
    /// The files that are neither as they were nor as a commit has them.
    files: Result<Vec<String>, String>,
    /// Of those, the ones that a .gitignore covers: `git stash` leaves them.
    ignored: Result<Vec<String>, String>,
    /// git's lock files.
    locks: Result<Vec<PathBuf>, String>,
}

impl Leftovers {
    /// Look at the checkout `project`, which was clean on `branch` at `tip` before git began
    /// to take it to `new`. Only the files the landing changes are looked for: an edit the
    /// owner made meanwhile elsewhere is his.
    fn of(project: &Path, branch: &str, tip: &str, new: &str) -> Leftovers {
        let status = git_in(project, &checkout_status(&["--untracked-files=all"]));
        // A submodule the owner ignores may have been at another commit before the landing.
        let status = without_ignored_submodules(project, status);
        let changed: Result<Vec<String>, String> = match status.success {
            true => Ok(status_names(&status.stdout)
                .into_iter()
                .map(str::to_owned)
                .collect()),
            false => Err(format!("git status failed: {}", status.last_error)),
        };
        let (touched, is_whole) = landed_paths(project, tip, new);
        let is_touched = |name: &String| {
            !is_whole || touched.contains(&super::merge::clean_text(name, MAX_LANDED_PATH))
        };
        // Before the landing began none of these was there.
        let ignored = files_in_the_way(project, tip, new).map(|mut there| {
            let is_changed =
                |name: &String| changed.as_ref().is_ok_and(|changed| changed.contains(name));
            there.retain(|name| is_touched(name) && !is_changed(name));
            there
        });
        let files = changed.map(|mut files| {
            files.retain(is_touched);
            files.extend(ignored.iter().flatten().cloned());
            files
        });
        Leftovers {
            files,
            ignored,
            locks: locks_in(project, branch),
        }
    }

    /// Whether the checkout is, or may be, neither the old one nor the new one.
    fn is_half_done(&self) -> bool {
        let is_clean = |read: &Result<Vec<String>, String>| read == &Ok(Vec::new());
        !is_clean(&self.files) || !is_clean(&self.ignored)
    }

    /// What is half done after git `why`, how to undo it, and how to finish it.
    fn advice(&self, project: &Path, branch: &str, tip: &str, why: &str) -> Vec<String> {
        let state = match &self.files {
            Ok(files) => format!(
                "the checkout, which was clean, is half updated, {} file(s): {}",
                files.len(),
                some_names(files)
            ),
            Err(e) => format!("the checkout may be half updated and could not be read ({e})"),
        };
        let mut lines = vec![format!(
            "git merge --ff-only {}. It was cut short: {branch} is still at {}, and {state}",
            super::merge::clean_text(why, MAX_REASON),
            &tip[..tip.len().min(12)]
        )];
        let if_alone = "if no other git is at work in the project";
        match &self.locks {
            Ok(locks) if locks.is_empty() => {}
            Ok(locks) => lines.push(format!(
                "to undo it, first delete git's lock files, {if_alone}: {}",
                delete_command(locks)
            )),
            Err(e) => lines.push(format!(
                "to undo it, first delete git's lock files (index.lock, HEAD.lock and the \
                 branch's), {if_alone}; they could not be looked for: {e}"
            )),
        }
        let (place, git) = match project.to_str().and_then(exact_word) {
            Some(word) => (String::new(), format!("git -C {word}")),
            None => (" (in the project's folder)".to_owned(), "git".to_owned()),
        };
        let then = if lines.len() > 1 {
            "then"
        } else {
            "to undo it,"
        };
        lines.push(format!(
            "{then} put the half-done state away{place}: `{git} stash push --include-untracked`"
        ));
        match &self.ignored {
            Ok(names) if names.is_empty() => {}
            Ok(names) => {
                let paths: Vec<PathBuf> = names.iter().map(|name| project.join(name)).collect();
                lines.push(format!(
                    "then delete what the landing added and a .gitignore covers, which is not \
                     in the stash: {}",
                    delete_command(&paths)
                ));
            }
            Err(e) => lines.push(format!(
                "then delete what the landing added and a .gitignore covers, which is not in \
                 the stash; it could not be listed: {e}"
            )),
        }
        lines.push(format!(
            "to finish it, undo it and land the run again; `{git} stash drop`{place} removes the \
             half-done state once a look at the stash shows nothing of yours"
        ));
        lines
    }
}

/// git's lock files that a merge into `branch` of `project` can leave behind.
fn locks_in(project: &Path, branch: &str) -> Result<Vec<PathBuf>, String> {
    let branch_lock = format!("refs/heads/{branch}.lock");
    let mut found = Vec::new();
    for name in ["index.lock", "HEAD.lock", &branch_lock] {
        let asked = git_in(project, &["rev-parse", "--git-path", name]);
        if !asked.success || asked.stdout.is_empty() {
            return Err(format!("git rev-parse failed: {}", asked.last_error));
        }
        let path = project.join(&asked.stdout);
        if is_there(&path).map_err(|e| format!("{}: {e}", path.display()))? {
            found.push(path);
        }
    }
    Ok(found)
}

/// Where a landing takes the run's work from (quick 261103-o2r, D-A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunSource {
    /// The run's own clone, which an agent wrote.
    Clone(PathBuf),
    /// The clone was removed: `refs/heads/gsd-oneoff/<id>` in the project holds the work.
    Tracked,
}

impl RunSource {
    /// How a fetch names this source: [`from_agent_clone`], or the git directory of `project`.
    /// That one is the user's own repository, so the git there keeps its transports.
    pub(crate) fn fetch_args(&self, project: &Path) -> Result<Vec<OsString>, String> {
        match self {
            RunSource::Clone(clone) => from_agent_clone(clone).map(Vec::from),
            RunSource::Tracked => {
                let own = own_project(project)?;
                Ok(vec![UPLOAD_PACK_OF_PROJECT.into(), own.git_dir.into()])
            }
        }
    }
}

/// What [`choose_source`] looks at.
pub(crate) struct SourceFacts<'a> {
    pub run_id: &'a str,
    /// The record says the clone was removed.
    pub pruned_note: Option<&'a str>,
    /// `<run-dir>/work` is a real directory.
    pub clone_present: bool,
    /// `refs/heads/gsd-oneoff/<id>` in the project is at the recorded head.
    pub tracked_at_head: bool,
    /// The branch the latest merge landing went into, if there is one.
    pub merged_into: Option<&'a str>,
}

/// Choose where the work comes from (pure). The clone only for a record that was not
/// pruned and still has it; otherwise the tracked branch at the head; otherwise a refusal
/// that says where the work is.
pub(crate) fn choose_source(facts: &SourceFacts<'_>, clone: &Path) -> Result<RunSource, String> {
    if facts.pruned_note.is_none() && facts.clone_present {
        return Ok(RunSource::Clone(clone.to_path_buf()));
    }
    if facts.tracked_at_head {
        return Ok(RunSource::Tracked);
    }
    Err(match (facts.merged_into, facts.pruned_note) {
        (Some(target), _) => format!(
            "the run's clone was removed after it landed in {target}; its work is in {target}"
        ),
        (None, Some(note)) => format!(
            "the run's clone was removed ({note}) and {BRANCH_PREFIX}{} is not at its head; \
             there is nothing to land",
            facts.run_id
        ),
        (None, None) => format!(
            "the run's clone is gone and {BRANCH_PREFIX}{} is not at its head; there is \
             nothing to land",
            facts.run_id
        ),
    })
}

/// [`choose_source`] for `view`, with the facts read from disk and the project.
fn run_source(project: &Path, view: &OneoffView, head: &str) -> Result<RunSource, String> {
    let record = &view.record;
    let clone = view.run_dir.join(WORK_DIR);
    let clone_present = has_clone(&view.run_dir)?;
    if clone_present {
        let unit = record.scope_unit.as_deref().unwrap_or_default();
        refuse_scope(unit, probe_scope(project, record))?;
        adopt(project, &clone)?;
    }
    let merged_into = record
        .landed
        .iter()
        .rev()
        .find(|l| l.kind.puts_work_on_target())
        .map(|l| l.detail.as_str());
    choose_source(
        &SourceFacts {
            run_id: &record.run_id,
            pruned_note: record.pruned.as_ref().map(|p| p.note.as_str()),
            clone_present,
            tracked_at_head: own_branch(project, &record.run_id)?.as_deref() == Some(head),
            merged_into,
        },
        &clone,
    )
}

/// The clones that can have the LFS objects of the landed commits: the run's own, and those of
/// the runs it continues, whose commits land with it. One that is gone only went because the
/// project has its objects.
fn clones_with_lfs_objects(project: &Path, record: &RunRecord, source: &RunSource) -> Vec<PathBuf> {
    let own = match source {
        RunSource::Clone(clone) => Some(clone.clone()),
        RunSource::Tracked => None,
    };
    let continued = project_dir_for(project)
        .map(|dir| resume_predecessors(&dir, record))
        .unwrap_or_default();
    let continued = continued.iter().map(|view| view.run_dir.join(WORK_DIR));
    own.into_iter().chain(continued).collect()
}

/// Land the run's recorded head in the branch the run was dispatched from (or `--into`):
/// a fast-forward when that branch's tip is an ancestor of it, otherwise a merge commit
/// made in a private clone (with a sandboxed agent session resolving conflicts). Never a
/// rebase (D-04). A target that is not checked out is moved by `update-ref` with the
/// expected old value; the working tree is never touched (quick 261103-o2r, D-C). When
/// the landing succeeds the run's clone and bulky files are removed (D-A); a cleanup
/// problem is a line of the output, never a failure.
pub fn merge(project: &Path, run_id: &str, opts: &LandOptions) -> Result<String, NotLanded> {
    let project = fs::canonicalize(project).map_err(|e| format!("project: {e}"))?;
    // The land lock is released when `merge_locked` returns; the slim takes it again.
    let (message, branch) = merge_locked(&project, run_id, opts)?;
    let slim = super::recycle::slim_run(
        &project,
        run_id,
        &format!("removed after landing in {branch}"),
    );
    // qqm I-04: the runs this one continued landed with it.
    let mut lines = vec![message, slim.line()];
    lines.extend(super::recycle::close_out_predecessors(&project, run_id));
    Ok(lines.join("\n"))
}

/// [`merge`] under the run's land lock. Returns the output and the branch landed into.
fn merge_locked(
    project: &Path,
    run_id: &str,
    opts: &LandOptions,
) -> Result<(String, String), NotLanded> {
    let (_, first_view) = view_of(project, run_id)?;
    // I-13: one landing of a run at a time; the view is read again under the lock.
    let _land_lock = take_land_lock(&first_view.run_dir, run_id)?;
    // klf I-09: a stop request left by an earlier landing must not stop this one.
    super::cancel::clear_request(&first_view.run_dir.join(super::LAND_DIR));
    let (_, mut view) = view_of(project, run_id)?;
    let record = &view.record;
    let live = view.live.may_be_live();
    if !live {
        refuse_unknown_work(record)?;
    }
    let head = record.head.clone();
    let mut facts = MergeFacts {
        live,
        finished_with_head: record.status == RecordStatus::Finished && head.is_some(),
        commits: record.commits.unwrap_or(0),
        dirty: false,
        target_checked_out: true,
        branch: Some(String::new()),
        ancestor: true,
    };
    merge_decision(&facts).map_err(|why| with_headless_note(why, &view))?;
    let head = head.unwrap_or_default();

    own_project(project)?;
    // D-C: where to land, looked up in the project.
    let checkout_branch = checked_out_branch(project)?.filter(|name| push::plausible_branch(name));
    let mut given = opts.into.clone();
    let choice = match choose_target(opts.into.as_deref(), &record.land_target())? {
        TargetChoice::Branch {
            name,
            explicit: false,
        } => {
            let branch = recorded_branch(project, &name)?;
            given = Some(name);
            TargetChoice::Branch {
                name: branch,
                explicit: false,
            }
        }
        other => other,
    };
    let target = resolve_target(project, choice, checkout_branch.as_deref())?;
    let stands_for = stands_for(given.as_deref(), &target.branch);
    let said = |message: String| match &stands_for {
        Some(line) => format!("{message}\n{line}"),
        None => message,
    };
    facts.target_checked_out = target.checked_out;
    facts.branch = checkout_branch;

    // pd7 D-02: a head the target already contains is recorded as landed. This reads only
    // the project's own objects (a head never fetched fails the ancestry test), so it does
    // not need the clone, and a dirty checkout does not block it: nothing in the checkout
    // changes.
    if !target.branch.is_empty()
        && !view
            .record
            .landed
            .iter()
            .any(|l| l.kind.puts_work_on_target())
    {
        if let Some(tip) = ref_commit(project, &format!("refs/heads/{}", target.branch))? {
            if is_in(project, &head, &tip)? {
                let mut updated = view.record.clone();
                let message = record_already_landed(
                    project,
                    &view.run_dir,
                    &mut updated,
                    &target.branch,
                    &tip,
                )?;
                return Ok((said(message), target.branch));
            }
        }
    }

    // D-A: the run's clone, or, once it was removed, the tracked branch.
    let source = run_source(project, &view, &head)?;
    // Before the fetch, so that every later write of the record has the note.
    let findings = note_findings_in_source(&mut view, &source);
    let record = &view.record;
    if target.checked_out {
        let status = status_in(project, run_id);
        if !status.success {
            return Err(format!("git status failed: {}", status.last_error).into());
        }
        facts.dirty = !status.stdout.is_empty();
    }
    merge_decision(&facts)?;

    let not_fetched = |why: &str| format!("could not fetch the run's branch: {why}");
    let from = source
        .fetch_args(project)
        .map_err(|why| not_fetched(&why))?;
    let args = fetch_from(from, &tracked_ref(run_id));
    let fetch = super::hooks::git_for_run(project, run_id, &args, push::GIT_FETCH);
    if !fetch.success {
        return Err(not_fetched(&fetch.last_error).into());
    }
    let fetched = git_in(
        project,
        &["rev-parse", "--verify", "--quiet", "FETCH_HEAD^{commit}"],
    );
    if !fetched.success || fetched.stdout != head {
        let why = "the fetched tip is not the recorded head; nothing was merged";
        return Err(why.to_owned().into());
    }
    arrived_whole(project, &head).map_err(|why| format!("{why}; nothing was merged"))?;
    let Some(tip) = ref_commit(project, &format!("refs/heads/{}", target.branch))? else {
        return Err(format!("the branch {:?} no longer exists", target.branch).into());
    };
    facts.ancestor = is_in(project, &tip, &head)?;
    merge_decision(&facts)?;
    let branch = target.branch.clone();
    let clones = clones_with_lfs_objects(project, record, &source);
    if !facts.ancestor {
        // I-24: a head the target already contains would make a `--no-ff` merge that
        // creates nothing.
        if is_in(project, &head, &tip)? {
            return Err(format!("the run already landed in {branch}; nothing to merge").into());
        }
        let mut lines = vec![super::resolve::land_by_merge(
            project, &view, &target, &source, &clones, opts,
        )?];
        lines.extend(findings);
        return Ok((said(lines.join("\n")), branch));
    }

    let stop = || super::resolve::stop_wanted(&view.run_dir, &opts.user_stop);
    // Also for a branch that is not checked out: its next checkout needs the objects, and the
    // clone goes now.
    let carried = match super::lfs::carry(project, &clones, &tip, &head, &stop) {
        Ok(lines) => lines,
        Err(kind) => return Err(record_stop(&view, kind).into()),
    };
    let forwarded = if target.checked_out {
        fast_forward_checkout(project, &view.run_dir, &branch, &tip, &head, &stop)
    } else if let Some(kind) = stop() {
        Ok(Forwarded::Stopped(kind))
    } else {
        // D-C, I-05: not checked out, so nothing but the ref moves.
        update_target(project, &target.branch, &head, &tip, run_id)
    };
    let forwarded = forwarded.map_err(|why| with_lines(why, &carried))?;
    let (complaint, hooks_not_run) = match forwarded {
        Forwarded::Landed {
            complaint,
            hooks_not_run,
        } => (complaint, hooks_not_run),
        Forwarded::Unrecorded(why) => {
            return Err(NotLanded {
                why,
                is_unrecorded: true,
            })
        }
        Forwarded::Moved => {
            let why = format!(
                "the target branch {branch} moved during the landing; nothing was recorded; \
                 land it again"
            );
            return Err(why.into());
        }
        Forwarded::Stopped(kind) => return Err(record_stop(&view, kind).into()),
        Forwarded::HalfDone(text) => {
            let text = with_lines(text, &carried);
            return Err(record_half_done(&view, &text).into());
        }
    };
    // mnr D-04: name what actually landed. The target advanced from `tip` to
    // `head`, which can be more than the agent's own commits: a resumed run carries the
    // commits of the runs it continued (the agent's too, qqm I-05) and a host merge commit
    // (not the agent's).
    let counted = git_in(project, &["rev-list", "--count", &format!("{tip}..{head}")]);
    let landed = counted
        .success
        .then(|| counted.stdout.trim().parse::<u32>().ok())
        .flatten();
    let agent = chain_agent_commits(project, record, &tip);
    let mut lines = vec![landed_message(
        landed,
        agent,
        run_id,
        &branch,
        &head[..head.len().min(12)],
    )];
    lines.extend(complaint);
    lines.extend(carried);
    lines.extend(super::hooks::message(&hooks_not_run));
    if !target.checked_out {
        lines.push(super::resolve::not_checked_out_line(&branch));
    }
    // klf I-06: the delete first, then ONE write with the landing and the branch fields.
    let mut updated = view.record.clone();
    updated.landed.push(Landing {
        how: Some(MergeHow::Ff),
        merge_sha: Some(head.clone()),
        range: Some(format!("{tip}..{head}")),
        hooks_not_run,
        ..Landing::plain(LandingKind::Merged, rfc3339(Utc::now()), branch.clone())
    });
    updated.land_failure = None;
    if let Some(line) = clear_tracking_after_landing(project, run_id, &head, &branch, &mut updated)
    {
        lines.push(line);
    }
    lines.extend(write_or_say(&view.run_dir, &updated, LANDING_NOT_RECORDED));
    lines.extend(landed_warning(project, record, &tip, &head));
    lines.extend(findings);
    Ok((said(lines.join("\n")), branch))
}

/// `text` with `lines` behind it.
pub(super) fn with_lines(mut text: String, lines: &[String]) -> String {
    for line in lines {
        text.push('\n');
        text.push_str(line);
    }
    text
}

/// Record that the user ended the landing before anything was merged. Returns the lines to
/// print.
fn record_stop(view: &OneoffView, kind: StopKind) -> String {
    let mut record = view.record.clone();
    record.land_failure = Some(LandFailure {
        at: rfc3339(Utc::now()),
        reason: super::resolve::stop_reason(kind).to_owned(),
        conflicted: Vec::new(),
        attempts: Vec::new(),
        stop: Some(kind),
    });
    let mut lines = vec![super::resolve::stopped_line(kind)];
    lines.extend(write_or_say(
        &view.run_dir,
        &record,
        "the stop could not be recorded",
    ));
    lines.join("\n")
}

/// Record that the fast-forward was cut short. `text` says what is half done. Returns the
/// lines to print.
fn record_half_done(view: &OneoffView, text: &str) -> String {
    let mut record = view.record.clone();
    record.land_failure = Some(LandFailure {
        at: rfc3339(Utc::now()),
        reason: one_line(text),
        conflicted: Vec::new(),
        attempts: Vec::new(),
        stop: None,
    });
    let mut lines = vec![text.to_owned()];
    lines.extend(write_or_say(
        &view.run_dir,
        &record,
        "the failure could not be recorded",
    ));
    lines.join("\n")
}

/// The lines of `text` as one, for the record.
pub(crate) fn one_line(text: &str) -> String {
    text.lines().collect::<Vec<_>>().join("; ")
}

/// The agent's commits in this landing (quick 261103-qqm, I-05): the sum, over the landed
/// run and the runs it continues, of the commits in `<head> ^<base> ^<old_tip>`, so only
/// what this landing brought in is counted and a host merge commit (the base of a
/// `--from master` resume) is not. A member that lacks a base or a head contributes its
/// recorded `commits`. `None` when one of them cannot be counted.
fn chain_agent_commits(project: &Path, record: &RunRecord, old_tip: &str) -> Option<u32> {
    let counted = |member: &RunRecord| -> Option<u32> {
        let (Some(head), Some(base)) = (member.head.as_deref(), member.base.as_deref()) else {
            return member.commits;
        };
        let base = format!("^{base}");
        let tip = format!("^{old_tip}");
        let out = git_in(project, &["rev-list", "--count", head, &base, &tip]);
        out.success.then(|| out.stdout.trim().parse().ok())?
    };
    let predecessors = super::store::project_dir_for(project)
        .map(|dir| resume_predecessors(&dir, record))
        .unwrap_or_default();
    predecessors
        .iter()
        .map(|view| counted(&view.record))
        .try_fold(counted(record)?, |sum, n| Some(sum.saturating_add(n?)))
}

/// The commit on `tip`'s first-parent history that brought `head` in: the oldest commit
/// of `head..tip` along the first-parent line that has `head` as an ancestor (the merge
/// commit of a `--no-ff` merge). `head` itself when it sits on that line (a fast-forward,
/// or a head that is the tip). `None` when git cannot say (quick 261103-pd7, D-02).
pub(crate) fn containing_commit(project: &Path, head: &str, tip: &str) -> Option<String> {
    may_ask_git("rev-list").ok()?;
    let range = format!("{head}..{tip}");
    let first = git_in(project, &["rev-list", "--first-parent", &range]);
    let path = git_in(project, &["rev-list", "--ancestry-path", &range]);
    if !first.success || !path.success {
        return None;
    }
    let on_path: std::collections::HashSet<&str> = path.stdout.lines().collect();
    let oldest = first.stdout.lines().rev().find(|c| on_path.contains(c));
    let Some(oldest) = oldest else {
        return Some(head.to_owned());
    };
    let parent = git_in(project, &["rev-parse", "--verify", &format!("{oldest}^1")]);
    if !parent.success {
        return None;
    }
    if parent.stdout == head {
        return Some(head.to_owned());
    }
    Some(oldest.to_owned())
}

/// Record that the run's head is already in `branch` (whose tip is `tip`): an
/// `already-landed` landing, `land_failure` cleared, the tracked branch deleted, and one
/// write of the record. The caller holds the land lock and slims afterwards. The ancestry
/// is checked again here, on the project's own objects. Returns the line to print.
pub(crate) fn record_already_landed(
    project: &Path,
    run_dir: &Path,
    record: &mut RunRecord,
    branch: &str,
    tip: &str,
) -> Result<String, String> {
    let head = record
        .head
        .clone()
        .ok_or_else(|| "the run has no recorded head".to_owned())?;
    if is_run_branch(branch) {
        return Err(no_target(branch));
    }
    if !is_in(project, &head, tip)? {
        return Err(format!("the run's head is not in {branch}"));
    }
    if let Some(used) = held_by(project, branch)? {
        return Err(format!(
            "{branch:?} {} the worktree {}; {}",
            used.verb(),
            used.path.display(),
            used.remedy()
        ));
    }
    let merge_sha = containing_commit(project, &head, tip);
    let short = |sha: &str| sha[..sha.len().min(7)].to_owned();
    let place = match &merge_sha {
        Some(sha) => short(sha),
        None => format!("whose tip is {}", short(tip)),
    };
    record.landed.push(Landing {
        merge_sha,
        target_tip: Some(tip.to_owned()),
        ..Landing::plain(
            LandingKind::AlreadyLanded,
            rfc3339(Utc::now()),
            branch.to_owned(),
        )
    });
    record.land_failure = None;
    let run_id = record.run_id.clone();
    let mut lines = vec![format!(
        "the run's head is already in {branch} ({place}); recorded as landed"
    )];
    if let Some(line) = clear_tracking_after_landing(project, &run_id, &head, branch, record) {
        lines.push(line);
    }
    lines.extend(write_or_say(
        run_dir,
        record,
        "the landing was found but could not be recorded",
    ));
    Ok(lines.join("\n"))
}

/// The line a fast-forward landing prints (mnr, D-04): `landed` is what the branch
/// advanced by (`git rev-list --count old..new`), `agent` the run's own commit count.
/// The line says nothing about a count that is not known.
pub(crate) fn landed_message(
    landed: Option<u32>,
    agent: Option<u32>,
    run_id: &str,
    branch: &str,
    short: &str,
) -> String {
    match (landed, agent) {
        (Some(n), Some(agent)) if n != agent => format!(
            "landed {n} commit(s) of {run_id} on {branch} ({agent} by the agent; now at {short})"
        ),
        (Some(n), _) => format!("landed {n} commit(s) of {run_id} on {branch} (now at {short})"),
        (None, Some(agent)) => format!(
            "landed {agent} commit(s) by the agent of {run_id} on {branch} (now at {short})"
        ),
        (None, None) => format!("landed {run_id} on {branch} (now at {short})"),
    }
}

/// What deleting the tracked branch after a landing came to (klf, I-06).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrackedDelete {
    /// It is gone.
    Deleted,
    /// There was no such branch, or it points elsewhere (nothing of ours to delete).
    Absent,
    /// The delete failed or was refused; the ref stays, and this line says why.
    Left(String),
}

/// After a landing the tracked branch's work is reachable from `target`, the branch the
/// run landed in, so the branch goes (C-07). Only a branch that points at `head` is
/// touched, and only when the rule for deletions allows it ([`super::removal`]): no
/// worktree uses the branch, `target` is no run's branch and contains `head`, and no rebase
/// or bisect holds `target`. A failure is one line, never an error.
pub(crate) fn delete_tracked_branch_after_landing(
    project: &Path,
    run_id: &str,
    head: &str,
    target: &str,
) -> TrackedDelete {
    let left =
        |why: &str| TrackedDelete::Left(format!("the tracked branch was not deleted: {why}"));
    match own_branch(project, run_id) {
        Err(why) => return left(&why),
        Ok(found) if found.as_deref() != Some(head) => return TrackedDelete::Absent,
        Ok(_) => {}
    }
    let subject = Subject::TrackedBranch {
        run_id,
        head,
        landed_in: Some(target),
    };
    match judge(project, subject, Authority::Proof).and_then(Cleared::remove) {
        Ok(()) => TrackedDelete::Deleted,
        Err(why) => left(&why),
    }
}

/// Delete the tracked branch after a landing and bring `record`'s branch fields in line
/// with what happened (klf, C-15, I-06). `target` is the branch the run landed in. The
/// caller writes the record once afterwards. Returns the one line to print when the branch
/// was left in place; the record keeps it as the note, and a later scan tries again.
pub(crate) fn clear_tracking_after_landing(
    project: &Path,
    run_id: &str,
    head: &str,
    target: &str,
    record: &mut RunRecord,
) -> Option<String> {
    match delete_tracked_branch_after_landing(project, run_id, head, target) {
        TrackedDelete::Deleted => {
            record.tracked_branch = None;
            record.tracking_note = Some(NOTE_DELETED_AFTER_LANDING.to_owned());
            None
        }
        TrackedDelete::Absent => {
            if record.tracked_branch.is_some() {
                record.tracked_branch = None;
                record.tracking_note = Some(NOTE_ALREADY_GONE.to_owned());
            }
            None
        }
        TrackedDelete::Left(line) => {
            record.tracking_note = Some(line.clone());
            Some(line)
        }
    }
}

/// The commit up to which the history of a run is the user's own: where the first
/// clone of its resume chain started. A resumed run's own `base` is the head of the run
/// it continues, whose commits an agent wrote.
pub(crate) fn scan_base(record: &RunRecord) -> Option<&str> {
    record.dispatch_tip.as_deref().or(record.base.as_deref())
}

/// Push the run's recorded head to `refs/heads/gsd-auto/<alias>/<run-id>`. Once the head is
/// there the run's clone is removed when the preservation rule agrees (o2r, D-A).
pub fn push(
    project: &Path,
    alias: &str,
    run_id: &str,
    driver_root: &Path,
) -> Result<String, String> {
    let project = fs::canonicalize(project).map_err(|e| format!("project: {e}"))?;
    // The land lock is released when `push_locked` returns; the slim takes it again.
    let (message, dest) = push_locked(&project, alias, run_id, driver_root)?;
    let Some(dest) = dest else {
        return Ok(message);
    };
    // o2r D-A: the work is on the remote and in `gsd-oneoff/<id>`; the clone goes when the
    // preservation rule agrees, otherwise it stays and the line says why.
    let slim = super::recycle::slim_run(&project, run_id, &format!("removed after push to {dest}"));
    Ok(format!("{message}\n{}", slim.line()))
}

/// [`push`] under the run's land lock, up to the record of the push. Returns the output,
/// and the remote ref when it has the run's head.
fn push_locked(
    project: &Path,
    alias: &str,
    run_id: &str,
    driver_root: &Path,
) -> Result<(String, Option<String>), String> {
    let (_, first_view) = view_of(project, run_id)?;
    // The record is read again under the lock, so nothing a landing wrote is overwritten.
    let _land_lock = take_push_lock(&first_view.run_dir, run_id)?;
    let (_, mut view) = view_of(project, run_id)?;
    let record = &view.record;
    if view.live.may_be_live() {
        return Err("the run is still live; stop it or wait for it to finish".to_owned());
    }
    refuse_unknown_work(record)?;
    if record.status != RecordStatus::Finished || record.head.is_none() {
        return Err(with_headless_note(
            "the run has no recorded head to push".to_owned(),
            &view,
        ));
    }
    if record.commits == Some(0) {
        return Err("the run made no commits; there is nothing to push".to_owned());
    }
    let mirror = mirror_path(driver_root, project);
    let url = pinned_push_url(&mirror).ok_or_else(|| push::no_push_remote_detail(&mirror))?;
    let dest = dest_ref(alias, run_id);
    let private_ref = format!("refs/gsdmm/{run_id}");
    for name in [&dest, &private_ref] {
        let check = push::git_mirror(&mirror, &["check-ref-format", name], push::GIT_QUICK);
        if !check.success {
            return Err(format!("{name:?} is not a valid ref name"));
        }
    }
    check_destination(&dest, alias).map_err(|reason| format!("{dest} is refused: {reason}"))?;
    // o2r D-A: the run's clone, or, once it was removed, the project's tracked branch
    // (the same branch name).
    let head = record.head.clone().unwrap_or_default();
    own_project_data(driver_root, project)?;
    let source = run_source(project, &view, &head)?;
    let findings = note_findings_in_source(&mut view, &source);
    let record = &view.record;
    let project_as_source = || {
        if let Some(other) = across_runs::live_beside(driver_root, project, None) {
            let again = format!("gsd-meta-manager task land push {alias} {run_id}");
            return Err(NotServed::beside(&other, &again));
        }
        own_project_data(driver_root, project).map_err(NotServed::git_data)
    };
    let own_git = || match &source {
        RunSource::Clone(clone) => own_clone_data(clone)
            .map_err(not_readable)
            .map_err(NotServed::git_data),
        RunSource::Tracked => project_as_source(),
    };
    let upload_pack = match &source {
        RunSource::Clone(clone) => Some(upload_pack_of_clone(clone).map_err(not_readable)?),
        RunSource::Tracked => None,
    };
    let branch = format!("{BRANCH_PREFIX}{run_id}");
    let prior = record.last_pushed_sha();
    let scan_dir = mirror
        .parent()
        .unwrap_or(driver_root)
        .join(format!("scan-{run_id}"));
    let push_from = |own_git: &dyn Fn() -> Result<OwnGitData, NotServed>,
                     upload_pack: Option<&OsStr>| {
        push_tip(&TipPush {
            mirror: &mirror,
            url: &url,
            source: own_git,
            may_complete_itself: false,
            upload_pack,
            branch: &branch,
            private_ref: &private_ref,
            dest: &dest,
            start_sha: record.base.as_deref(),
            scan_base: scan_base(record),
            prior_pushed_sha: prior.as_deref(),
            scan_dir: &scan_dir,
        })
    };
    let mut pushed = push_from(&own_git, upload_pack.as_deref());
    if let TipPushed::FetchFailed { detail } = &mut pushed {
        let is_known =
            across_runs::open_in(driver_root, project, run_id).is_ok_and(|open| open.is_empty());
        let hint = push::missing_objects_hint(project, is_known);
        detail.push_str(&hint);
        // The clone of a partial clone lacks the same objects, and the owner completes only
        // the project. So once more from the run's branch there, if it is at the head.
        if !hint.is_empty() && source != RunSource::Tracked {
            let at_the_head = || {
                let own = project_as_source()?;
                match own_branch(project, run_id) {
                    Ok(Some(at)) if at == head => Ok(own),
                    _ => Err(NotServed::git_data(format!("{branch} is not at the head"))),
                }
            };
            match push_from(&at_the_head, None) {
                TipPushed::FetchFailed { .. } | TipPushed::NotServed(_) => {}
                again => pushed = again,
            }
        }
    }
    let (mut lines, dest) = match pushed {
        TipPushed::Pushed { sha, not_scanned } => {
            let unrecorded = record_landing(
                &view,
                Landing::plain(
                    LandingKind::Pushed,
                    rfc3339(Utc::now()),
                    format!("{dest} {sha}"),
                ),
            );
            let mut lines = vec![format!("pushed {} to {dest}", &sha[..sha.len().min(12)])];
            lines.extend(unrecorded);
            lines.extend(not_scanned.warning());
            (lines, Some(dest))
        }
        TipPushed::AlreadyPushed => {
            let said = format!("already pushed: {dest} has this run's head");
            (vec![said], Some(dest))
        }
        TipPushed::NothingToPush => {
            let said = "nothing to push: the branch is at its start".to_owned();
            (vec![said], None)
        }
        // The report names file, line and rule, never the secret.
        TipPushed::SecretFound(found) => {
            return Err(format!(
                "{}\n{}",
                found.refusal(),
                found.rendered.trim_end()
            ))
        }
        TipPushed::NotServed(NotServed { detail, .. })
        | TipPushed::FetchFailed { detail }
        | TipPushed::ScanFailed { detail }
        | TipPushed::PushFailed { detail } => return Err(detail),
    };
    lines.extend(findings);
    Ok((lines.join("\n"), dest))
}

/// How long after its start a run folder without a readable record is taken for a run that
/// is still starting: the folder is there before its lock.
const START_GRACE: chrono::TimeDelta = chrono::TimeDelta::minutes(2);

/// Why [`discard`] deleted nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotDiscarded {
    /// The reason, for the user.
    pub why: String,
    /// When nothing but processes that cannot be looked at is in the way: all of them, each
    /// by its name and pid. A discard that is given these goes on, when the owner says that
    /// none of them has anything to do with the run. Empty for every other reason.
    pub unreadable: Vec<String>,
}

impl From<String> for NotDiscarded {
    fn from(why: String) -> Self {
        NotDiscarded {
            why,
            unreadable: Vec::new(),
        }
    }
}

/// Delete the run's folder, clone included, and its branch, once the run is not live: the
/// owner's word is the authority, so nothing has to be in the project. A folder whose record
/// is missing or cannot be read goes too; its branch then stays, because nobody knows the
/// head it should be at.
///
/// `unrelated` are processes that a refusal named ([`NotDiscarded::unreadable`]) and that have
/// nothing to do with the run by the owner's word. A scope or a process that certainly works
/// in a clone is in the way whatever is in it.
pub fn discard(project: &Path, run_id: &str, unrelated: &[String]) -> Result<String, NotDiscarded> {
    if !super::store::valid_oneoff_run_id(run_id) {
        return Err(format!("{run_id:?} is not a one-off run id").into());
    }
    let project_dir = project_dir_for(project)
        .ok_or_else(|| "no one-off directory for this project".to_owned())?;
    let run_dir = project_dir.join(run_id);
    if let Err(pick @ RunPick::NotFound(_)) = load_view(&project_dir, run_id) {
        // A discard that was cut short left the folder, or the rest of it, under another name.
        let (finished, failed) =
            finish_run_removals(&project_dir, |dir, id| take_land_lock(dir, id).ok());
        if finished.iter().any(|id| id == run_id) {
            return Ok(format!("discarded {run_id}"));
        }
        if let Some(failed) = failed.into_iter().find(|line| line.starts_with(run_id)) {
            return Err(failed.into());
        }
        if fs::symlink_metadata(&run_dir).is_err() {
            return Err(pick.detail().into());
        }
    }
    // Held through the removal; its drop copes with the vanished file. Declared before the
    // folder is set aside, so that it is released after the folder has its name back.
    let _land_lock = take_land_lock(&run_dir, run_id)?;
    let view = match load_view(&project_dir, run_id) {
        Ok(view) if view.live.may_be_live() => {
            return Err("the run is still live; stop it first".to_owned().into());
        }
        Ok(view) => Some(view),
        Err(RunPick::Unreadable(..)) => {
            refuse_a_starting_run(&project_dir, run_id)?;
            None
        }
        Err(pick) => return Err(pick.detail().into()),
    };
    let run = Run {
        id: run_id,
        record: view.as_ref().map(|view| &view.record),
    };
    let nobody_is_there = || {
        nobody_works_in(project, run, &run_dir, unrelated).map_err(|in_use| {
            let InUse { why, unreadable } = in_use;
            let then = if unreadable.is_empty() {
                ". Try again once it has ended"
            } else {
                ""
            };
            NotDiscarded {
                why: format!("{why}; nothing was discarded{then}"),
                unreadable,
            }
        })
    };
    nobody_is_there()?;
    let authority = Authority::Discard { unrelated };
    let judged = || {
        let subject = Subject::RunDir {
            project_dir: &project_dir,
            run,
        };
        judge(project, subject, authority)
    };
    let nothing = |why: String| format!("{why}; nothing was discarded");
    // `judge` looks at the processes again, and any that is about to end cannot be looked at
    // for a moment. One that stays is named like one that was there before; when nobody is
    // there any more, the folder is judged once more from the start.
    let cleared = match judged() {
        Ok(cleared) => cleared,
        Err(_) => {
            nobody_is_there()?;
            judged().map_err(nothing)?
        }
    };
    // The branch goes first, and its fate is recorded before the folder goes, so a removal
    // that fails half-way leaves no stale ref in run.json.
    let branch = match &view {
        Some(view) => discard_branch(project, &view.record, &cleared.path(), authority),
        None => Ok(branch_left_behind(project, run_id)),
    };
    let mut lines = match branch {
        Ok(lines) => lines,
        Err(why) => return Err(nothing(cleared.keep(why)).into()),
    };
    cleared.remove()?;
    lines.insert(0, format!("discarded {run_id}"));
    Ok(lines.join("\n"))
}

/// Delete the tracked branch of a run that is discarded, while it still points at the
/// recorded head, and record in `run_dir` what became of it. Returns the lines to print. An
/// error means that nothing was deleted.
fn discard_branch(
    project: &Path,
    record: &RunRecord,
    run_dir: &Path,
    authority: Authority<'_>,
) -> Result<Vec<String>, String> {
    let run_id = record.run_id.as_str();
    let Some(head) = record.head.as_deref() else {
        return Ok(branch_left_behind(project, run_id));
    };
    let Some(found) = own_branch(project, run_id)? else {
        return Ok(Vec::new());
    };
    let used = |why| format!("the run's branch {why}");
    refuse_a_used_branch(project, run_id, None).map_err(used)?;
    let deleted = if found == head {
        let subject = Subject::TrackedBranch {
            run_id,
            head,
            landed_in: None,
        };
        judge(project, subject, authority).and_then(Cleared::remove)
    } else {
        Err("it no longer points at the run's head".to_owned())
    };
    let mut updated = record.clone();
    let line = match deleted {
        Ok(()) => {
            updated.tracked_branch = None;
            updated.tracking_note = Some(NOTE_DELETED_BY_DISCARD.to_owned());
            format!("deleted branch {BRANCH_PREFIX}{run_id}")
        }
        Err(why) => {
            updated.tracking_note = Some(format!("left by discard: {why}"));
            format!("left branch {BRANCH_PREFIX}{run_id}: {why}")
        }
    };
    let mut lines = vec![line];
    lines.extend(write_or_say(
        run_dir,
        &updated,
        "could not record the branch's fate",
    ));
    Ok(lines)
}

/// What is said of the branch of a run whose head nobody recorded: it stays.
fn branch_left_behind(project: &Path, run_id: &str) -> Vec<String> {
    let name = format!("{BRANCH_PREFIX}{run_id}");
    match own_branch(project, run_id) {
        Ok(None) => Vec::new(),
        Ok(Some(_)) => vec![format!(
            "left branch {name}: the run's head is not recorded; delete it in the project with \
             `git branch -D {name}`"
        )],
        Err(why) => vec![format!("could not look for the branch {name}: {why}")],
    }
}

/// Refuse a run folder without a readable record while its run may be live or starting.
fn refuse_a_starting_run(project_dir: &Path, run_id: &str) -> Result<(), String> {
    let run_dir = project_dir.join(run_id);
    if super::store::live_seen(project_dir, &run_dir) != LockSeen::Free {
        return Err("the run is still live; stop it first".to_owned());
    }
    let started = super::store::started_at_of(run_id);
    let old = started.is_some_and(|at| Utc::now() - at > START_GRACE);
    if !old {
        return Err("the run may still be starting; try again in two minutes".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_landing_message_counts_what_landed() {
        use super::landed_message;
        let sha = "0123456789ab";
        assert_eq!(
            landed_message(Some(3), Some(1), "r", "main", sha),
            "landed 3 commit(s) of r on main (1 by the agent; now at 0123456789ab)"
        );
        assert_eq!(
            landed_message(Some(2), Some(2), "r", "main", sha),
            "landed 2 commit(s) of r on main (now at 0123456789ab)"
        );
        assert_eq!(
            landed_message(None, Some(4), "r", "main", sha),
            "landed 4 commit(s) by the agent of r on main (now at 0123456789ab)"
        );
        assert_eq!(
            landed_message(Some(4), None, "r", "main", sha),
            "landed 4 commit(s) of r on main (now at 0123456789ab)"
        );
        assert_eq!(
            landed_message(None, None, "r", "main", sha),
            "landed r on main (now at 0123456789ab)"
        );
    }

    use super::*;

    fn ok_facts() -> MergeFacts {
        MergeFacts {
            live: false,
            finished_with_head: true,
            commits: 2,
            dirty: false,
            target_checked_out: true,
            branch: Some("main".to_owned()),
            ancestor: true,
        }
    }

    #[test]
    fn findings_are_a_bounded_note_for_each_place() {
        let dir = tempfile::TempDir::new().unwrap();
        let hooks = dir.path().join("work/.git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let work = dir.path().join("work");
        planted::save_baseline_if_absent(dir.path(), &planted::snapshot(&work)).unwrap();
        for n in 0..500 {
            fs::write(hooks.join(format!("{n:03}{}", "x".repeat(200))), "").unwrap();
        }
        let found = git_relevant_planted(dir.path(), &work);
        assert_eq!(found.len(), 500);
        assert!(findings_lines(RUN_CLONE, &[]).is_empty());
        let lines = findings_lines(RUN_CLONE, &found[..2]);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains("2 new or changed"), "{lines:?}");
        let second = "planted: created .git/hooks/001x";
        assert!(lines[2].starts_with(second), "{lines:?}");
        let lines = findings_lines(RUN_CLONE, &found);
        assert_eq!(lines.len(), 1 + planted::MAX_RECORDED);
        assert!(lines.last().unwrap().ends_with(" more"), "{lines:?}");

        let mut record = crate::oneoff::store::tests::record();
        record.warnings = vec!["another warning".to_owned()];
        note_findings(&mut record, RUN_CLONE, &[]);
        assert_eq!(record.warnings, ["another warning"]);
        note_findings(&mut record, RUN_CLONE, &found[..1]);
        note_findings(&mut record, "land/1", &found);
        note_findings(&mut record, "land/10", &found[..1]);
        let notes = record.warnings.clone();
        assert_eq!(notes.len(), 4, "{notes:?}");
        assert!(notes[2].contains("500 new or changed"), "{}", notes[2]);
        assert!(notes[2].len() < 100 * (MAX_NOTED + 3), "{}", notes[2]);
        // The same again changes nothing, not even the order.
        note_findings(&mut record, RUN_CLONE, &found[..1]);
        assert_eq!(record.warnings, notes);
        note_findings(&mut record, "land/1", &found[..1]);
        assert_eq!(record.warnings.len(), 4);
        note_findings(&mut record, "land/1", &[]);
        note_findings(&mut record, RUN_CLONE, &[]);
        assert_eq!(record.warnings, [notes[0].clone(), notes[3].clone()]);
    }

    #[test]
    fn the_scan_base_is_where_the_first_clone_started() {
        let mut record = crate::oneoff::store::tests::record();
        assert_eq!(scan_base(&record), None);
        record.base = Some("b".repeat(40));
        assert_eq!(scan_base(&record), record.base.as_deref());
        // A resumed run: its base is the head of the run it continues.
        record.dispatch_tip = Some("d".repeat(40));
        assert_eq!(scan_base(&record), record.dispatch_tip.as_deref());
    }

    #[test]
    fn a_target_that_is_not_checked_out_ignores_a_dirty_or_detached_checkout() {
        let elsewhere = MergeFacts {
            target_checked_out: false,
            dirty: true,
            branch: None,
            ..ok_facts()
        };
        assert!(merge_decision(&elsewhere).is_ok());
        // The other refusals still apply.
        let live = MergeFacts {
            live: true,
            ..elsewhere
        };
        assert!(merge_decision(&live).is_err());
    }

    #[test]
    fn the_target_is_into_then_the_recorded_branch_then_the_checkout() {
        let branch = |name: &str, explicit: bool| TargetChoice::Branch {
            name: name.to_owned(),
            explicit,
        };
        let recorded = LandTarget::Branch("main".to_owned());
        assert_eq!(choose_target(None, &recorded), Ok(branch("main", false)));
        assert_eq!(
            choose_target(Some("dev"), &recorded),
            Ok(branch("dev", true))
        );
        assert_eq!(
            choose_target(None, &LandTarget::Legacy),
            Ok(TargetChoice::Checkout)
        );
        assert_eq!(
            choose_target(Some("dev"), &LandTarget::Legacy),
            Ok(branch("dev", true))
        );
        let detached = LandTarget::Detached {
            tip: "0123456789abcdef".to_owned(),
        };
        let why = choose_target(None, &detached).unwrap_err();
        assert!(why.contains("--into") && why.contains("@0123456"), "{why}");
        assert_eq!(
            choose_target(Some("dev"), &detached),
            Ok(branch("dev", true))
        );
    }

    #[test]
    fn worktree_listings_parse_with_and_without_nul_separators() {
        let z = "worktree /p\0HEAD aaa\0branch refs/heads/side\0\0\
                 worktree /other wt\0HEAD bbb\0branch refs/heads/main\0\0\
                 worktree /detached\0HEAD ccc\0detached\0\0";
        let plain = "worktree /p\nHEAD aaa\nbranch refs/heads/side\n\n\
                     worktree /other wt\nHEAD bbb\nbranch refs/heads/main\n\n\
                     worktree /detached\nHEAD ccc\ndetached\n";
        for text in [z, plain] {
            let found = parse_worktrees(text);
            assert_eq!(found.len(), 3, "{found:?}");
            assert_eq!(found[0].path, PathBuf::from("/p"));
            assert_eq!(found[0].branch.as_deref(), Some("refs/heads/side"));
            assert_eq!(found[1].path, PathBuf::from("/other wt"));
            assert_eq!(found[1].branch.as_deref(), Some("refs/heads/main"));
            assert_eq!(found[2].branch, None);
        }
    }

    #[test]
    fn the_run_source_is_the_clone_the_tracked_branch_or_a_refusal() {
        let clone = Path::new("/r/work");
        let facts = |pruned: Option<&'static str>, present, tracked, merged| SourceFacts {
            run_id: "oneoff-1",
            pruned_note: pruned,
            clone_present: present,
            tracked_at_head: tracked,
            merged_into: merged,
        };
        // An existing clone of a record that was not pruned wins, even with a branch.
        assert_eq!(
            choose_source(&facts(None, true, true, None), clone),
            Ok(RunSource::Clone(clone.to_path_buf()))
        );
        // A pruned record never reads a (half-deleted) clone.
        assert_eq!(
            choose_source(&facts(Some("after push"), true, true, None), clone),
            Ok(RunSource::Tracked)
        );
        assert_eq!(
            choose_source(&facts(None, false, true, None), clone),
            Ok(RunSource::Tracked)
        );
        let why = choose_source(&facts(Some("after push"), false, false, None), clone).unwrap_err();
        assert!(why.contains("gsd-oneoff/oneoff-1"), "{why}");
        let merged = choose_source(
            &facts(Some("after landing"), false, false, Some("main")),
            clone,
        )
        .unwrap_err();
        assert!(merged.contains("its work is in main"), "{merged}");
    }

    #[test]
    fn a_clean_branch_ancestor_with_commits_merges() {
        assert!(merge_decision(&ok_facts()).is_ok());
    }

    #[test]
    fn a_non_ancestor_passes_the_decision_and_takes_the_merge_path() {
        let facts = MergeFacts {
            ancestor: false,
            ..ok_facts()
        };
        assert!(merge_decision(&facts).is_ok());
        // The other refusals still win over it.
        let dirty = MergeFacts {
            ancestor: false,
            dirty: true,
            ..ok_facts()
        };
        assert!(merge_decision(&dirty).is_err());
    }

    #[test]
    fn each_refusal_has_its_own_reason() {
        let cases: Vec<(MergeFacts, &str)> = vec![
            (
                MergeFacts {
                    live: true,
                    ..ok_facts()
                },
                "live",
            ),
            (
                MergeFacts {
                    commits: 0,
                    ..ok_facts()
                },
                "no commits",
            ),
            (
                MergeFacts {
                    dirty: true,
                    ..ok_facts()
                },
                "uncommitted",
            ),
            (
                MergeFacts {
                    branch: None,
                    ..ok_facts()
                },
                "detached",
            ),
            (
                MergeFacts {
                    finished_with_head: false,
                    ..ok_facts()
                },
                "no recorded head",
            ),
        ];
        for (facts, needle) in cases {
            let why = merge_decision(&facts).unwrap_err();
            assert!(why.contains(needle), "{needle}: {why}");
        }
    }

    /// The module's hardened git with a fixed identity and default branch.
    fn tgit(dir: &Path, args: &[&str]) -> String {
        let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
        full.extend_from_slice(args);
        let run = push::git_in(dir, &full, push::GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
        run.stdout
    }

    /// A repo with `main` holding one commit, and a side branch `run` one commit ahead.
    fn two_branch_repo() -> (tempfile::TempDir, PathBuf, String) {
        let root = tempfile::TempDir::new().unwrap();
        let repo = root.path().join("repo");
        fs::create_dir(&repo).unwrap();
        tgit(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a").unwrap();
        tgit(&repo, &["add", "-A"]);
        tgit(&repo, &["commit", "-qm", "init"]);
        tgit(&repo, &["switch", "-q", "-c", "run"]);
        fs::write(repo.join("b.txt"), "b").unwrap();
        tgit(&repo, &["add", "-A"]);
        tgit(&repo, &["commit", "-qm", "run work"]);
        let head = tgit(&repo, &["rev-parse", "HEAD"]);
        tgit(&repo, &["switch", "-q", "main"]);
        (root, repo, head)
    }

    fn commit_file(repo: &Path, name: &str) -> String {
        fs::write(repo.join(name), name).unwrap();
        tgit(repo, &["add", "-A"]);
        tgit(repo, &["commit", "-qm", name]);
        tgit(repo, &["rev-parse", "HEAD"])
    }

    #[test]
    fn containing_commit_names_the_merge_that_brought_the_head_in() {
        let (_root, repo, head) = two_branch_repo();
        commit_file(&repo, "c.txt");
        tgit(&repo, &["merge", "--no-ff", "-q", "-m", "m", "run"]);
        let merge = tgit(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(containing_commit(&repo, &head, &merge), Some(merge.clone()));
        // More commits after the merge: still the merge.
        commit_file(&repo, "d.txt");
        let tip = commit_file(&repo, "e.txt");
        assert_eq!(containing_commit(&repo, &head, &tip), Some(merge));
    }

    #[test]
    fn containing_commit_is_the_head_when_it_sits_on_the_first_parent_line() {
        let (_root, repo, head) = two_branch_repo();
        // The tip is the head.
        tgit(&repo, &["merge", "--ff-only", "-q", "run"]);
        assert_eq!(containing_commit(&repo, &head, &head), Some(head.clone()));
        // Later commits on top of the head.
        let tip = commit_file(&repo, "later.txt");
        assert_eq!(containing_commit(&repo, &head, &tip), Some(head));
    }

    #[test]
    fn containing_commit_is_none_for_an_unknown_head() {
        let (_root, repo, _) = two_branch_repo();
        let tip = tgit(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(containing_commit(&repo, &"f".repeat(40), &tip), None);
    }

    #[test]
    fn a_tag_named_like_the_branch_does_not_hide_that_it_is_checked_out() {
        let (_root, repo, head) = two_branch_repo();
        let old = tgit(&repo, &["rev-parse", "refs/heads/main"]);
        tgit(&repo, &["tag", "main"]);
        let moved = update_target(&repo, "main", &head, &old, "oneoff-x");
        assert!(
            moved.as_ref().is_err_and(|e| e.contains("was checked out")),
            "{moved:?}"
        );
        assert_eq!(tgit(&repo, &["rev-parse", "refs/heads/main"]), old);
    }

    #[test]
    fn head_branch_is_the_name_below_refs_heads_or_nothing() {
        let (_root, repo, _) = two_branch_repo();
        assert_eq!(push::head_branch(&repo).as_deref(), Some("main"));
        tgit(&repo, &["tag", "main"]);
        assert_eq!(push::head_branch(&repo).as_deref(), Some("main"));
        let recorded = push::current_branch_and_sha(&repo).unwrap().0;
        assert_eq!(recorded.as_deref(), Some("main"));
        tgit(&repo, &["checkout", "-q", "--detach"]);
        assert_eq!(push::head_branch(&repo), None);
    }

    #[test]
    fn a_recorded_heads_prefix_goes_unless_a_branch_has_that_name() {
        let (_root, repo, _) = two_branch_repo();
        let recorded = |name: &str| recorded_branch(&repo, name).unwrap();
        assert_eq!(recorded("main"), "main");
        assert_eq!(recorded("heads/main"), "main");
        tgit(&repo, &["branch", "heads/main"]);
        assert_eq!(recorded("heads/main"), "heads/main");
    }

    #[test]
    fn the_land_lock_file_is_unlinked_when_released() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = land_lock_path(dir.path());
        let held = take_land_lock(dir.path(), "oneoff-x").unwrap();
        assert!(path.exists(), "the file exists while the lock is held");
        assert!(landing_in_progress(dir.path()));
        // A second take waits its bounded time and refuses; try_ refuses at once.
        let sleeps = || crate::driver::lock::RETRY_SLEEPS.with(std::cell::Cell::get);
        let before = sleeps();
        assert!(try_land_lock(dir.path(), "oneoff-x").is_none());
        assert_eq!(
            sleeps(),
            before,
            "try_land_lock refuses at once: no retry sleep"
        );
        assert!(take_land_lock(dir.path(), "oneoff-x").is_err());
        assert!(sleeps() > before, "the take waited its bounded time");
        assert!(
            path.exists(),
            "a refused take leaves the holder's file alone"
        );
        drop(held);
        assert!(!path.exists(), "the file is gone after the release");
        assert!(!landing_in_progress(dir.path()), "a probe never creates it");
        assert!(!path.exists());
        // A try that wins unlinks too, and the path can be taken again.
        drop(try_land_lock(dir.path(), "oneoff-x").expect("free"));
        assert!(!path.exists());
        drop(take_land_lock(dir.path(), "oneoff-x").unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn a_guard_whose_file_was_replaced_does_not_unlink_the_new_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = land_lock_path(dir.path());
        let held = take_land_lock(dir.path(), "oneoff-x").unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"").unwrap();
        drop(held);
        assert!(path.exists(), "somebody else's file is not ours to unlink");
    }

    #[test]
    fn the_landed_paths_include_what_only_the_merge_commit_changed() {
        let (_root, repo, head) = two_branch_repo();
        let tip = commit_file(&repo, "c.txt");
        tgit(&repo, &["merge", "-q", "--no-ff", "--no-commit", &head]);
        fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        fs::write(repo.join(".github/workflows/x.yml"), "on: push\n").unwrap();
        tgit(&repo, &["add", "-A"]);
        tgit(&repo, &["commit", "-qm", "merge"]);
        let merge = tgit(&repo, &["rev-parse", "HEAD"]);
        let (paths, complete) = landed_paths(&repo, &tip, &merge);
        assert!(complete, "git lists the paths");
        assert_eq!(paths, [".github/workflows/x.yml", "b.txt"]);
        let warning = sensitive_warning(&paths).join("\n");
        assert!(warning.contains(".github/workflows/x.yml"), "{warning}");
        let unknown = (Vec::new(), false);
        assert_eq!(
            landed_paths(&repo, "HEAD", &merge),
            unknown,
            "not a commit id"
        );
        assert_eq!(landed_paths(&repo, &"0".repeat(40), &merge), unknown);
    }

    #[test]
    fn sensitive_paths_are_called_out() {
        let agent_settings = format!(
            "{}settings.json",
            AgentRuntime::default().project_config_dir()
        );
        let instructions = AgentRuntime::default().project_instruction_file();
        let nested_instructions = format!("sub/{instructions}");
        let paths: Vec<String> = [
            agent_settings.as_str(),
            ".github/workflows/x.yml",
            ".gitattributes",
            ".envrc",
            "src/a.rs",
            ".husky/pre-commit",
            "sub/.gitmodules",
            ".mcp.json",
            "sub/.vscode/tasks.json",
            "AGENTS.md",
            "sub/AGENTS.md",
            "docs/MY-AGENTS.md",
            instructions,
            nested_instructions.as_str(),
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let found = sensitive_paths(&paths);
        assert!(!found.contains(&"src/a.rs".to_owned()));
        assert!(!found.contains(&"docs/MY-AGENTS.md".to_owned()));
        assert_eq!(found.len(), 12, "{found:?}");
    }

    #[test]
    fn a_long_sensitive_list_is_cut_and_counted() {
        let paths: Vec<String> = (0..MAX_CHANGED_FILES + 3)
            .map(|n| format!(".github/{n}.yml"))
            .collect();
        let lines = sensitive_warning(&paths);
        assert_eq!(lines.len(), 1 + MAX_CHANGED_FILES + 1);
        assert_eq!(lines.last().map(String::as_str), Some("  +3 more"));
    }

    const WORKFLOW: &str = ".github/workflows/ci.yml";

    /// A record whose own file list names `src.txt` only.
    fn record_of_the_last_run() -> RunRecord {
        let mut record = super::super::store::tests::record();
        record.changed_files = vec!["src.txt".to_owned()];
        record
    }

    #[test]
    fn a_fast_forward_warns_about_the_files_of_every_commit_it_lands() {
        let (_root, repo, _) = two_branch_repo();
        let old = tgit(&repo, &["rev-parse", "HEAD"]);
        fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        commit_file(&repo, WORKFLOW);
        let new = commit_file(&repo, "src.txt");
        let lines = landed_warning(&repo, &record_of_the_last_run(), &old, &new);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("this landing changes 1 sensitive"));
        assert_eq!(lines[1].trim(), WORKFLOW);
    }

    #[test]
    fn a_merge_does_not_warn_about_what_only_the_target_changed() {
        let (_root, repo, _) = two_branch_repo();
        tgit(&repo, &["switch", "-q", "run"]);
        fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        commit_file(&repo, WORKFLOW);
        tgit(&repo, &["switch", "-q", "main"]);
        let tip = commit_file(&repo, ".envrc");
        tgit(&repo, &["merge", "--no-ff", "-q", "-m", "m", "run"]);
        let merge = tgit(&repo, &["rev-parse", "HEAD"]);
        let lines = landed_warning(&repo, &record_of_the_last_run(), &tip, &merge);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1].trim(), WORKFLOW);
    }

    #[test]
    fn a_landing_git_cannot_list_falls_back_to_the_record_and_says_so() {
        let (_root, repo, head) = two_branch_repo();
        let mut record = record_of_the_last_run();
        record.changed_files.push(WORKFLOW.to_owned());
        let unknown = "f".repeat(40);
        let lines = landed_warning(&repo, &record, &unknown, &head);
        assert_eq!(lines[1].trim(), WORKFLOW, "{lines:?}");
        let last = lines.last().unwrap();
        assert!(
            last.contains("incomplete")
                && last.contains(&format!("git diff --name-only {unknown} {head}")),
            "{lines:?}"
        );
    }

    #[test]
    fn the_changed_files_of_a_chain_follow_confirmed_links_only() {
        let view = |id: &str, from: Option<&str>, by: Option<&str>, file: &str| {
            let mut record = super::super::store::tests::record();
            record.run_id = id.to_owned();
            record.resumed_from = from.map(str::to_owned);
            record.resumed_by = by.map(str::to_owned);
            record.changed_files = vec![file.to_owned(), "shared".to_owned()];
            OneoffView {
                record,
                live: super::super::store::LiveState::Finished,
                run_dir: PathBuf::from("/r"),
                landing: false,
                land_attempts: Vec::new(),
                summary_file: None,
                clones: Vec::new(),
                successor_blocks: false,
            }
        };
        let last = view("c", Some("b"), None, "c.txt");
        let runs = [
            view("b", Some("a"), Some("c"), "b.txt"),
            view("a", None, Some("b"), "a.txt"),
        ];
        assert_eq!(
            chain_changed_files(&last.record, &runs),
            ["c.txt", "shared", "b.txt", "a.txt"]
        );
        // A predecessor another run continues is not part of this chain.
        let elsewhere = [view("b", None, Some("other"), "b.txt")];
        assert_eq!(
            chain_changed_files(&last.record, &elsewhere),
            ["c.txt", "shared"]
        );
        // A loop ends.
        let looped = [view("b", Some("c"), Some("c"), "b.txt")];
        assert_eq!(
            chain_changed_files(&last.record, &looped),
            ["c.txt", "shared", "b.txt"]
        );
    }

    use crate::oneoff::occupants::stand_in;
    use crate::oneoff::removal::stops;
    use crate::oneoff::testing::{self, World, OF_ANOTHER_RUN, RUN};

    #[test]
    fn discard_with_a_git_that_fails_changes_nothing() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        let config = world.project.join(".git/config");
        let good = fs::read_to_string(&config).unwrap();
        fs::write(&config, "[broken").unwrap();
        let why = discard(&world.project, RUN, &[])
            .expect_err("the branch cannot be read")
            .why;
        fs::write(&config, good).unwrap();
        assert!(why.contains("nothing was discarded"), "{why}");
        assert!(work.is_dir());
        assert_eq!(world.tracked(RUN), Some(head));
    }

    #[test]
    fn a_ref_is_read_by_its_exact_name_and_a_broken_one_is_an_error() {
        let world = World::new();
        testing::git(&world.project, &["branch", "side/x"]);
        let read = |name: &str| ref_commit(&world.project, name);
        assert_eq!(read("refs/heads/main"), Ok(Some(world.main())));
        assert_eq!(read("refs/heads/side"), Ok(None), "only side/x exists");
        fs::write(world.project.join(".git/refs/heads/broken"), "xx\n").unwrap();
        let why = read("refs/heads/broken").unwrap_err();
        assert!(why.contains("refs/heads/broken"), "{why}");
    }

    fn land(world: &World) -> Result<String, String> {
        merge(&world.project, RUN, &LandOptions::new(Vec::new())).map_err(String::from)
    }

    /// Put `dir`, which has `branch` checked out, into a rebase that stopped half-way.
    fn stop_in_a_rebase(dir: &Path) {
        let run = testing::try_git(dir, &["rebase", "-q", "--exec", "false", "HEAD~1"]);
        assert!(!run.success, "the rebase stops at the failing command");
    }

    fn start_a_bisect(dir: &Path) {
        testing::git(dir, &["bisect", "start"]);
        testing::git(dir, &["bisect", "bad", "HEAD"]);
        testing::git(dir, &["bisect", "good", "HEAD~2"]);
    }

    #[test]
    fn a_landing_on_a_branch_that_a_rebase_or_bisect_holds_is_refused() {
        type Hold = fn(&Path);
        let holds: [(&str, Hold); 2] = [("rebase", stop_in_a_rebase), ("bisect", start_a_bisect)];
        for (what, hold) in holds {
            for linked in [false, true] {
                let world = World::new();
                testing::commit(&world.project, "b.txt", "two\n");
                testing::commit(&world.project, "c.txt", "three\n");
                let (work, head) = world.finished_run(RUN);
                let holder = if linked {
                    let other = world.root.path().join("other");
                    testing::git(&world.project, &["switch", "-q", "-c", "side"]);
                    let path = other.to_str().unwrap();
                    testing::git(&world.project, &["worktree", "add", "-q", path, "main"]);
                    other
                } else {
                    world.project.clone()
                };
                hold(&holder);
                let main = world.main();
                let why = land(&world).expect_err(what);
                assert!(why.contains(what), "{what}, linked {linked}: {why}");
                assert_eq!(world.main(), main, "{what}: the target moved");
                assert_eq!(world.tracked(RUN), Some(head), "{what}: the run's branch");
                assert!(work.is_dir(), "{what}: the clone went");
                assert!(world.record(RUN).landed.is_empty(), "{what}: recorded");
            }
        }
    }

    /// Move the git directory of the project out of it, as each `layout` has it.
    fn put_the_git_directory_elsewhere(world: &World, layout: &str) {
        let around = fs::canonicalize(world.root.path()).unwrap();
        let (dot_git, place) = (world.project.join(".git"), around.join("git-data"));
        match layout {
            "a link" => {
                fs::rename(&dot_git, &place).unwrap();
                std::os::unix::fs::symlink(&place, &dot_git).unwrap();
            }
            "a separate git directory" => {
                let place = place.to_str().unwrap();
                testing::git(&world.project, &["init", "-q", "--separate-git-dir", place]);
            }
            _ => {
                testing::git(&around, &["init", "-q"]);
                let add = ["submodule", "--quiet", "add", "./project", "project"];
                testing::git(&around, &add);
                let absorb = ["submodule", "--quiet", "absorbgitdirs", "project"];
                testing::git(&around, &absorb);
            }
        }
        let is_a_folder = fs::symlink_metadata(&dot_git).unwrap().is_dir();
        assert!(!is_a_folder, "{layout}");
    }

    #[test]
    fn another_worktree_with_the_branch_is_in_the_way_wherever_the_git_directory_is() {
        for layout in ["a link", "a separate git directory", "a submodule"] {
            let world = World::new();
            testing::commit(&world.project, "b.txt", "two\n");
            put_the_git_directory_elsewhere(&world, layout);
            let project = &world.project;
            let (_, head) = world.finished_run(RUN);
            let main = world.main();

            stop_in_a_rebase(project);
            let why = land(&world).expect_err(layout);
            let held = format!("is held by a rebase in the worktree {};", project.display());
            assert!(why.contains(&held), "{layout}: {why}");
            assert_eq!(world.main(), main, "{layout}");
            testing::git(project, &["rebase", "--abort"]);

            let second = fs::canonicalize(world.root.path()).unwrap().join("second");
            let path = second.to_str().unwrap();
            testing::git(project, &["worktree", "add", "-q", "--force", path, "main"]);
            let why = land(&world).expect_err(layout);
            let there = format!("is checked out in the worktree {path};");
            assert!(why.contains(&there), "{layout}: {why}");
            assert_eq!(world.main(), main, "{layout}");
            for asked_from in [project, &second] {
                let uses = branches_in_use(asked_from).unwrap();
                let own: Vec<&PathBuf> = uses.iter().filter(|u| u.own).map(|u| &u.path).collect();
                assert_eq!(own, [asked_from], "{layout}: {uses:?}");
                let of_main = uses.iter().filter(|u| u.reference == "refs/heads/main");
                assert_eq!(of_main.count(), 2, "{layout}: {uses:?}");
            }

            testing::git(project, &["worktree", "remove", "--force", path]);
            land(&world).expect(layout);
            assert_eq!(world.main(), head, "{layout}");
        }
    }

    #[test]
    fn a_branch_that_a_rebase_of_another_branch_updates_is_in_use() {
        let world = World::new();
        testing::commit(&world.project, "b.txt", "two\n");
        world.finished_run(RUN);
        testing::git(&world.project, &["switch", "-q", "-c", "top"]);
        testing::commit(&world.project, "c.txt", "three\n");
        let run = testing::try_git(
            &world.project,
            &["rebase", "-q", "--update-refs", "--exec", "false", "HEAD~2"],
        );
        assert!(!run.success, "the rebase stops at the failing command");
        let main = world.main();
        let why = land(&world).expect_err("the rebase will move main");
        assert!(why.contains("rebase"), "{why}");
        assert_eq!(world.main(), main);
    }

    #[test]
    fn a_rebase_state_that_cannot_be_read_refuses_a_landing() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        testing::git(&world.project, &["switch", "-q", "-c", "side"]);
        fs::create_dir_all(world.project.join(".git/rebase-merge/head-name")).unwrap();
        let main = world.main();
        let why = land(&world).expect_err("nobody knows what the rebase holds");
        assert!(why.contains("head-name"), "{why}");
        assert_eq!(world.main(), main);
        assert!(work.is_dir());
    }

    /// A record that says "landed" needs the target at the landed commit.
    fn landed_only_at_the_target(world: &World, head: &str) {
        let landed = &world.record(RUN).landed;
        if landed.is_empty() {
            assert!(
                world.clone_of(RUN).is_dir(),
                "not landed, but the clone went"
            );
        } else {
            assert_eq!(landed[0].merge_sha, Some(world.main()), "{landed:?}");
            assert!(
                world.has(head),
                "recorded as landed, but not in the project"
            );
        }
    }

    #[test]
    fn the_merge_options_of_the_branch_do_not_change_what_a_landing_does() {
        for diverged in [false, true] {
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            if diverged {
                testing::commit(&world.project, "b.txt", "two\n");
            }
            let args = ["config", "branch.main.mergeoptions", "--squash --no-commit"];
            testing::git(&world.project, &args);
            let said = land(&world);
            landed_only_at_the_target(&world, &head);
            assert!(said.is_ok(), "diverged {diverged}: {said:?}");
            let status = testing::git(&world.project, &["status", "--porcelain"]);
            assert_eq!(status, "", "diverged {diverged}");
        }
    }

    /// A project with the submodule `lib`, whose own configuration names a filter that leaves
    /// a mark.
    struct WithASubmodule {
        world: World,
        lib: PathBuf,
        mark: PathBuf,
    }

    impl WithASubmodule {
        fn new() -> WithASubmodule {
            use std::os::unix::fs::PermissionsExt;
            let world = World::new();
            let source = world.root.path().join("source");
            fs::create_dir(&source).unwrap();
            testing::git(&source, &["init", "-q", "-b", "main"]);
            testing::commit(&source, "lib.txt", "one\n");
            let source = source.to_str().unwrap();
            testing::git(
                &world.project,
                &["submodule", "--quiet", "add", source, "lib"],
            );
            testing::git(&world.project, &["commit", "-qm", "add a submodule"]);
            let (program, mark) = (world.root.path().join("clean"), world.root.path());
            let mark = mark.join("mark");
            let text = format!("#!/bin/sh\n: >'{}'\nexec cat\n", mark.display());
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let lib = world.project.join("lib");
            let program = program.to_str().unwrap();
            testing::git(&lib, &["config", "filter.mark.clean", program]);
            let attributes = ".git/modules/lib/info/attributes";
            testing::put(&world.project, attributes, "* filter=mark\n");
            WithASubmodule { world, lib, mark }
        }

        /// Have git read the submodule's file again when it looks at it, and forget the mark.
        fn arm(&self) {
            let file = fs::File::options()
                .write(true)
                .open(self.lib.join("lib.txt"))
                .unwrap();
            // git may compare whole seconds only.
            let was = file.metadata().unwrap().modified().unwrap();
            file.set_modified(was - Duration::from_secs(60)).unwrap();
            let _ = fs::remove_file(&self.mark);
        }

        /// Nothing left the mark since [`Self::arm`], and a plain `git status` does.
        fn assert_not_entered(&self, what: &str) {
            assert!(!self.mark.exists(), "{what}");
            status_of(&self.world);
            assert!(self.mark.exists(), "{what}: the control");
        }

        fn status(&self) -> String {
            let status = status_in(&self.world.project, RUN);
            assert!(status.success, "{}", status.last_error);
            status.stdout
        }
    }

    #[test]
    fn a_fast_forward_with_a_changed_file_starts_no_program_of_a_submodule() {
        for (key, value) in [
            ("merge.autoStash", "true"),
            ("branch.main.mergeOptions", "--autostash"),
        ] {
            let with = WithASubmodule::new();
            let world = &with.world;
            let (_, head) = world.finished_run(RUN);
            let tip = world.main();
            testing::git(&world.project, &["config", key, value]);
            testing::put(&world.project, "a.txt", "the owner's\n");
            with.arm();
            let (dir, none) = (world.dir(RUN), || None);
            let ended = fast_forward_checkout(&world.project, &dir, "main", &tip, &head, &none);
            assert!(
                matches!(ended, Ok(Forwarded::Landed { .. })),
                "{key}: {ended:?}"
            );
            with.assert_not_entered(key);
            assert_eq!(world.main(), head, "{key}");
            let kept = fs::read_to_string(world.project.join("a.txt")).unwrap();
            assert_eq!(kept, "the owner's\n", "{key}");
            assert_eq!(testing::git(&world.project, &["stash", "list"]), "");
        }
    }

    #[test]
    fn what_counts_as_a_changed_checkout() {
        // Where `ignore` stands: in .gitmodules, in the config, in `diff.ignoreSubmodules`.
        const IGNORES: [[Option<&str>; 3]; 10] = [
            [None, None, None],
            [None, Some("none"), None],
            [None, Some("dirty"), None],
            [None, Some("all"), None],
            [Some("all"), None, None],
            [None, None, Some("all")],
            [Some("all"), Some("none"), None],
            [Some("none"), None, Some("all")],
            [Some("none"), Some("all"), None],
            [Some("all"), None, Some("none")],
        ];
        type Change = fn(&WithASubmodule);
        const CHANGES: [(&str, Change); 7] = [
            ("nothing", |_| {}),
            ("moved", |with| {
                testing::commit(&with.lib, "more.txt", "more\n");
            }),
            ("moved and staged", |with| {
                testing::commit(&with.lib, "more.txt", "more\n");
                testing::git(&with.world.project, &["add", "lib"]);
            }),
            ("its folder is gone", |with| {
                fs::remove_dir_all(&with.lib).unwrap()
            }),
            ("a file stands there", |with| {
                fs::remove_dir_all(&with.lib).unwrap();
                fs::write(&with.lib, "a file\n").unwrap();
            }),
            ("moved, and another file changed", |with| {
                testing::commit(&with.lib, "more.txt", "more\n");
                testing::put(&with.world.project, "a.txt", "changed\n");
            }),
            ("one without a name moved", |with| {
                let nested = with.world.project.join("nested");
                fs::create_dir(&nested).unwrap();
                testing::git(&nested, &["init", "-q", "-b", "main"]);
                testing::commit(&nested, "n.txt", "n\n");
                testing::git(&with.world.project, &["add", "nested"]);
                testing::git(&with.world.project, &["commit", "-qm", "nested"]);
                testing::commit(&nested, "n.txt", "more\n");
            }),
        ];
        let mut hidden = Vec::new();
        for (change, make) in CHANGES {
            let with = WithASubmodule::new();
            with.world.dead_run(RUN);
            make(&with);
            let project = &with.world.project;
            let key = "submodule.lib.ignore";
            let mut is_seen = Vec::new();
            for ignores in IGNORES {
                let [listed, own, everywhere] = ignores;
                let keys: [(&[&str], _); 3] = [
                    (&["-f", ".gitmodules", key], listed),
                    (&[key], own),
                    (&["diff.ignoreSubmodules"], everywhere),
                ];
                for (key, value) in keys {
                    let unset = [&["config", "--unset"], key].concat();
                    testing::try_git(project, &unset);
                    if let Some(value) = value {
                        testing::git(project, &[&["config"], key, &[value]].concat());
                    }
                }
                let commit = ["commit", "-qm", "ignore", "--allow-empty", ".gitmodules"];
                testing::git(project, &commit);
                let expected = !status_of(&with.world).is_empty();
                let found = with.status();
                assert_eq!(
                    !found.is_empty(),
                    expected,
                    "{change}, {ignores:?}: {found}"
                );
                is_seen.push(expected);
            }
            if is_seen.contains(&true) && is_seen.contains(&false) {
                hidden.push(change);
            }
        }
        let by_a_setting = [
            "moved",
            "its folder is gone",
            "a file stands there",
            "one without a name moved",
        ];
        assert_eq!(hidden, by_a_setting);
    }

    #[test]
    fn a_stash_is_no_change_of_the_checkout() {
        let world = World::new();
        world.dead_run(RUN);
        testing::put(&world.project, "a.txt", "changed\n");
        testing::git(&world.project, &["stash", "push", "-q"]);
        testing::git(&world.project, &["config", "status.showStash", "true"]);
        let status = status_in(&world.project, RUN);
        assert!(status.success, "{}", status.last_error);
        assert_eq!(status.stdout, "");
    }

    #[test]
    fn an_unreadable_ignore_setting_hides_no_moved_submodule() {
        let with = WithASubmodule::new();
        let project = &with.world.project;
        let modules = "[submodule \"lib\"]\n\tpath = lib\n\tignore = all\n";
        testing::put(project, ".gitmodules", modules);
        testing::git(project, &["commit", "-qam", "ignore it"]);
        testing::git(project, &["config", "diff.ignoreSubmodules", "all"]);
        with.world.dead_run(RUN);
        testing::commit(&with.lib, "more.txt", "more\n");
        assert_eq!(with.status(), "", "it is ignored");
        testing::put(project, ".gitmodules", &format!("{modules}[sub"));
        testing::git(project, &["commit", "-qm", "broken", ".gitmodules"]);
        let status = with.status();
        assert!(status.ends_with(" lib\0"), "{status}");
        assert_eq!(status.matches('\0').count(), 1, "{status}");
    }

    #[test]
    fn leftovers_are_listed_without_entering_a_submodule() {
        let with = WithASubmodule::new();
        let project = &with.world.project;
        let tip = with.world.main();
        // What lands names another commit of the submodule.
        testing::git(project, &["switch", "-q", "-c", "next"]);
        testing::commit(&with.lib, "more.txt", "more\n");
        let new = testing::commit(project, "b.txt", "new\n");
        testing::git(project, &["switch", "-q", "main"]);
        testing::git(&with.lib, &["checkout", "-q", "HEAD~1"]);
        let files = |what: &str| {
            with.arm();
            let left = Leftovers::of(project, "main", &tip, &new);
            with.assert_not_entered(what);
            left.files.unwrap()
        };
        assert_eq!(files("unchanged"), [""; 0]);
        testing::put(project, "b.txt", "new\n");
        assert_eq!(files("a file is there"), ["b.txt"]);

        // The owner's own move, of a submodule he has git ignore.
        testing::commit(&with.lib, "own.txt", "own\n");
        assert_eq!(files("moved"), ["lib", "b.txt"]);
        let ignore = ["config", "submodule.lib.ignore", "all"];
        testing::git(project, &ignore);
        with.arm();
        let left = Leftovers::of(project, "main", &tip, &new);
        assert_eq!(left.files.unwrap(), ["b.txt"]);
        assert!(!with.mark.exists());
    }

    #[test]
    fn a_landing_leaves_an_ignored_file_of_the_owner_alone() {
        for diverged in [false, true] {
            let world = World::new();
            let work = world.dead_run(RUN);
            testing::put(&work, "conf/app.local", "from the run\n");
            testing::git(&work, &["add", "-f", "conf/app.local"]);
            testing::git(&work, &["commit", "-qm", "conf"]);
            world.finish(RUN);
            if diverged {
                testing::commit(&world.project, "b.txt", "two\n");
            }
            testing::put(&world.project, "conf/app.local", "the owner's\n");
            let main = world.main();
            let why = land(&world).expect_err("the file is in the way");
            assert!(why.contains("conf/app.local"), "diverged {diverged}: {why}");
            let kept = fs::read_to_string(world.project.join("conf/app.local")).unwrap();
            assert_eq!(kept, "the owner's\n", "diverged {diverged}");
            assert_eq!(world.main(), main);
            assert!(work.is_dir());
        }
    }

    #[test]
    fn only_files_that_git_does_not_track_are_in_the_way() {
        let world = World::with_ignore("mine\n");
        testing::commit(&world.project, "tool", "a file\n");
        testing::commit(&world.project, "lib/x.txt", "x\n");
        let tip = world.main();
        testing::git(&world.project, &["switch", "-q", "-c", "next"]);
        // A tracked file turns into a directory, and a tracked directory into a file.
        testing::git(&world.project, &["rm", "-qr", "tool", "lib"]);
        testing::put(&world.project, "tool/new.txt", "new\n");
        testing::put(&world.project, "lib", "now a file\n");
        testing::put(&world.project, "mine/a.txt", "from the run\n");
        testing::git(&world.project, &["add", "-f", "."]);
        testing::git(&world.project, &["commit", "-qm", "next"]);
        let next = testing::git(&world.project, &["rev-parse", "HEAD"]);
        testing::git(&world.project, &["switch", "-q", "main"]);
        let found = || files_in_the_way(&world.project, &tip, &next).unwrap();
        assert_eq!(found(), Vec::<String>::new());
        // An ignored file of the owner's stands where the landing needs a directory.
        testing::put(&world.project, "mine", "the owner's\n");
        assert_eq!(found(), ["mine"]);
        let none = || None;
        let why =
            fast_forward_checkout(&world.project, &world.dir(RUN), "main", &tip, &next, &none)
                .unwrap_err();
        assert!(why.contains("mine"), "{why}");
        assert_eq!(world.main(), tip);
    }

    #[test]
    fn a_checkout_that_switches_branches_before_the_merge_is_no_landing() {
        for diverged in [false, true] {
            let world = World::new();
            let (work, head) = world.finished_run(RUN);
            if diverged {
                testing::commit(&world.project, "b.txt", "two\n");
            }
            testing::git(&world.project, &["branch", "side"]);
            let main = world.main();
            let project = world.project.clone();
            let switch = move |step: &str| {
                if step == "fast-forward the checkout" {
                    testing::git(&project, &["switch", "-q", "side"]);
                }
            };
            let why = stops::during(switch, || land(&world)).expect_err("main did not move");
            assert!(why.contains("main"), "diverged {diverged}: {why}");
            assert_eq!(world.main(), main);
            assert!(world.record(RUN).landed.is_empty(), "diverged {diverged}");
            assert_eq!(world.tracked(RUN), Some(head));
            assert!(work.is_dir());
        }
    }

    /// Land the run of `world` with a git that lists no ref any more once it is asked to move
    /// the target branch. `before` is called right before that.
    fn land_and_do_not_read_back(world: &World, before: impl Fn() + 'static) -> NotLanded {
        let is_moving = std::rc::Rc::new(std::cell::Cell::new(false));
        let moves = is_moving.clone();
        let hook = move |step: &str| {
            if ["move the target branch", "fast-forward the checkout"].contains(&step) {
                before();
                moves.set(true);
            }
        };
        let fails = move |command: &str| is_moving.get() && command == "for-each-ref";
        let opts = LandOptions::new(Vec::new());
        let landing = || merge(&world.project, RUN, &opts);
        stops::failing(fails, || stops::during(hook, landing)).expect_err("nobody read the branch")
    }

    #[test]
    fn a_landing_that_is_not_read_back_says_what_the_branch_has() {
        let no_answer = "git for-each-ref failed because a test wants it to";
        let updated = format!(
            "the branch main was updated and has the run's work; only reading it back failed: \
             {no_answer}; the landing was not recorded; land the run again to record it"
        );
        let unknown = format!("{no_answer}; it may have landed, and nothing was recorded");
        for (diverged, fails, checked_out) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (false, false, true),
            (true, false, true),
        ] {
            let case = format!("{diverged}, {fails}, {checked_out}");
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            if diverged {
                testing::commit(&world.project, "b.txt", "two\n");
            }
            if !checked_out {
                testing::git(&world.project, &["switch", "-q", "-c", "side"]);
            }
            let main = world.main();
            let lock = world.project.join(".git/refs/heads/main.lock");
            let in_the_way = lock.clone();
            let refused = land_and_do_not_read_back(&world, move || {
                if fails {
                    fs::write(&in_the_way, "").unwrap();
                }
            });
            let mut said = match fails || checked_out {
                true => unknown.clone(),
                false => updated.clone(),
            };
            if diverged {
                said.push_str(" (land/1 kept under land/)");
            }
            assert_eq!(refused.why, said, "{case}");
            assert!(refused.is_unrecorded, "{case}");
            let has_the_work = is_in(&world.project, &head, "refs/heads/main");
            assert_eq!(has_the_work, Ok(!fails), "{case}");
            assert_eq!(world.main() == main, fails, "{case}");
            assert_eq!(world.record(RUN).landed, [], "{case}");

            if fails {
                fs::remove_file(&lock).unwrap();
            }
            let again = land(&world);
            assert!(again.is_ok(), "{case}: {again:?}");
            assert_eq!(world.record(RUN).landed.len(), 1, "{case}");
            assert_eq!(world.record(RUN).landed[0].detail, "main", "{case}");
        }
    }

    #[test]
    fn a_landing_that_moved_nothing_is_not_called_unrecorded() {
        let world = World::new();
        world.finished_run(RUN);
        testing::put(&world.project, "a.txt", "edited\n");
        let refused = merge(&world.project, RUN, &LandOptions::new(Vec::new())).unwrap_err();
        assert!(refused.why.contains("uncommitted"), "{refused:?}");
        assert!(!refused.is_unrecorded, "{refused:?}");
    }

    #[test]
    fn a_stop_before_the_fast_forward_ends_the_landing() {
        for checked_out in [true, false] {
            let world = World::new();
            let (work, head) = world.finished_run(RUN);
            if !checked_out {
                testing::git(&world.project, &["switch", "-q", "-c", "side"]);
            }
            let opts = LandOptions::new(Vec::new());
            opts.user_stop
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let main = world.main();
            let why = merge(&world.project, RUN, &opts).expect_err("stopped").why;
            assert!(why.contains("the landing was stopped"), "{why}");
            assert_eq!(world.main(), main);
            assert_eq!(world.tracked(RUN), Some(head));
            assert!(work.is_dir());
            let failure = world
                .record(RUN)
                .land_failure
                .expect("the stop is recorded");
            assert_eq!(failure.stop, Some(StopKind::Hard));
        }
    }

    #[test]
    fn discard_removes_an_orphan_and_a_run_with_an_unreadable_record() {
        for record in [None, Some("{ not json")] {
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            let file = world.dir(RUN).join(crate::oneoff::RUN_FILE);
            match record {
                None => fs::remove_file(&file).unwrap(),
                Some(text) => fs::write(&file, text).unwrap(),
            }
            let said = discard(&world.project, RUN, &[]).unwrap();
            assert!(!world.dir(RUN).exists(), "{said}");
            assert_eq!(world.tracked(RUN), Some(head), "no recorded head: it stays");
            assert!(
                said.contains(&format!("git branch -D {BRANCH_PREFIX}{RUN}")),
                "{said}"
            );
        }
    }

    #[test]
    fn a_discard_that_is_killed_at_any_step_never_comes_back() {
        let mut seen: Vec<String> = Vec::new();
        for n in 0.. {
            let world = World::new();
            let (work, head) = world.finished_run(RUN);
            let project = world.project.clone();
            let killed = stops::before(n, || {
                discard(&project, RUN, &[]).unwrap();
            });
            let run_dir = world.dir(RUN);
            // Not begun: at most set aside, so it is a listed run again after the scan.
            let whole = run_dir.is_dir() || world.runs.join(format!("{RUN}.aside")).is_dir();
            for _ in 0..2 {
                let report = crate::oneoff::recycle::recycle_project(&world.project);
                assert!(report.warnings.len() < 2, "{killed:?}: {report:?}");
            }
            assert_eq!(work.is_dir(), whole, "{killed:?}");
            assert_eq!(run_dir.is_dir(), whole, "{killed:?}");
            if whole {
                assert_eq!(world.record(RUN).head, Some(head.clone()), "{killed:?}");
                assert_eq!(testing::git(&work, &["status", "--porcelain"]), "");
                let deleted = ["write run.json", "mark the run folder as cleared"];
                let branch = !killed
                    .as_deref()
                    .is_some_and(|step| deleted.contains(&step));
                assert_eq!(world.tracked(RUN), branch.then_some(head), "{killed:?}");
            } else {
                assert_eq!(world.tracked(RUN), None, "{killed:?}: the branch is back");
                let left: Vec<_> = fs::read_dir(&world.runs).unwrap().collect();
                assert!(left.is_empty(), "{killed:?}: {left:?}");
            }
            match killed {
                Some(step) => seen.push(step),
                None => break,
            }
        }
        for step in [
            "set the run folder aside",
            "set the run's branch aside",
            "delete the run's branch",
            "write run.json",
            "mark the run folder as cleared",
            "delete .git",
            "delete run.json",
        ] {
            assert!(
                seen.iter().any(|s| s == step),
                "{step} not reached: {seen:?}"
            );
        }
    }

    #[test]
    fn a_discard_that_fails_after_the_branch_went_leaves_no_stale_ref() {
        use std::os::unix::fs::PermissionsExt;
        let world = World::new();
        world.finished_run(RUN);
        let runs = world.runs.clone();
        let mode = |dir: &Path, mode| {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        };
        let lock_up = move |step: &str| {
            if step == "mark the run folder as cleared" {
                mode(&runs, 0o500);
            }
        };
        let discarded = stops::during(lock_up, || discard(&world.project, RUN, &[]));
        mode(&world.runs, 0o700);
        if discarded.is_ok() {
            return; // a superuser is not stopped by a read-only folder
        }
        assert_eq!(world.tracked(RUN), None, "the branch is gone");
        crate::oneoff::recycle::recycle_project(&world.project);
        let record = world.record(RUN);
        assert_eq!(record.tracked_branch, None);
        assert_eq!(
            record.tracking_note.as_deref(),
            Some(NOTE_DELETED_BY_DISCARD)
        );
        assert!(discard(&world.project, RUN, &[]).is_ok());
        assert!(!world.dir(RUN).exists());
    }

    #[test]
    fn discard_finishes_one_that_was_cut_short() {
        let world = World::new();
        world.finished_run(RUN);
        let aside = world.runs.join(format!("{RUN}.removing"));
        fs::rename(world.dir(RUN), &aside).unwrap();
        let said = discard(&world.project, RUN, &[]);
        assert_eq!(said, Ok(format!("discarded {RUN}")));
        assert!(!aside.exists());
        let again = discard(&world.project, RUN, &[]);
        assert!(again.is_err(), "nothing is left");
    }

    #[test]
    fn discard_goes_on_when_every_process_nobody_can_look_at_is_named() {
        let world = World::new();
        let (work, head) = world.finished_run(RUN);
        let file = world.dir(RUN).join(crate::oneoff::RUN_FILE);
        let record = fs::read(&file).unwrap();
        let (one, other) = ("agent (pid 21)", "my shell (pid 22)");
        let with = |unrelated: &[&str]| {
            let unrelated: Vec<String> = unrelated.iter().map(|&name| name.to_owned()).collect();
            stand_in::unreadable(&[one, other], || discard(&world.project, RUN, &unrelated))
        };
        for (unrelated, who) in [
            (&[][..], format!("{one} and {other} work")),
            (&[other], format!("{one} works")),
            (&["agent (pid 22)", other], format!("{one} works")),
        ] {
            let why =
                format!("cannot tell whether {who} in the run's clone; nothing was discarded");
            let unreadable = vec![one.to_owned(), other.to_owned()];
            assert_eq!(with(unrelated), Err(NotDiscarded { why, unreadable }));
            assert!(work.is_dir());
            assert_eq!(fs::read(&file).unwrap(), record);
            assert_eq!(world.tracked(RUN), Some(head.clone()));
        }
        with(&[other, one]).unwrap();
        assert!(!world.dir(RUN).exists());
        assert_eq!(world.tracked(RUN), None);
    }

    /// The owner's word is as good after the folder was set aside as before, and covers
    /// nobody who came in between.
    #[test]
    fn a_process_that_comes_during_a_discard_is_in_the_way_unless_it_is_named() {
        let world = World::new();
        let (work, _) = world.finished_run(RUN);
        let word = ["agent (pid 21)".to_owned()];
        let discarded = stand_in::unreadable(&["agent (pid 21)"], || {
            let comes = |step: &str| {
                if step == "set the run folder aside" {
                    stand_in::add_unreadable("new (pid 23)");
                }
            };
            stops::during(comes, || discard(&world.project, RUN, &word))
        });
        let refused = discarded.unwrap_err();
        assert_eq!(
            refused.why,
            "cannot tell whether new (pid 23) works in the run's clone; nothing was discarded"
        );
        assert!(work.is_dir(), "it has its name back");
        // The owner can be asked about it like about one that was there from the start.
        assert_eq!(refused.unreadable, ["agent (pid 21)", "new (pid 23)"]);
    }

    /// On a busy machine there is nearly always a process that is about to end and cannot be
    /// looked at for that moment.
    #[test]
    fn a_process_that_comes_and_goes_during_a_discard_does_not_stop_it() {
        let world = World::new();
        world.finished_run(RUN);
        let mut looks = 0;
        let answer = move || {
            looks += 1;
            match looks {
                3 => Err("cannot tell whether new (pid 23) works in the run's clone".to_owned()),
                _ => Ok(()),
            }
        };
        let said = stand_in::says(answer, || discard(&world.project, RUN, &[]));
        assert!(said.is_ok(), "{said:?}");
        assert!(!world.dir(RUN).exists());
        assert_eq!(world.tracked(RUN), None);
    }

    #[test]
    fn discard_leaves_a_run_without_a_record_alone_while_it_may_be_starting() {
        let world = World::new();
        let id = crate::oneoff::store::mint_run_id(Utc::now());
        fs::create_dir(world.dir(&id)).unwrap();
        let why = discard(&world.project, &id, &[]).unwrap_err().why;
        assert!(why.contains("starting"), "{why}");
        assert!(world.dir(&id).is_dir());
    }

    #[test]
    fn a_tracked_branch_stays_while_its_target_lacks_the_head() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let delete = || delete_tracked_branch_after_landing(&world.project, RUN, &head, "main");
        let TrackedDelete::Left(why) = delete() else {
            panic!("the only branch with the run's work went");
        };
        assert!(why.contains("not in main"), "{why}");
        assert_eq!(world.tracked(RUN), Some(head.clone()));
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        assert_eq!(delete(), TrackedDelete::Deleted);
        assert_eq!(world.tracked(RUN), None);
    }

    #[test]
    fn a_lock_on_a_file_that_was_replaced_is_taken_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = land_lock_path(dir.path());
        let mut takes = 0;
        let held = take_lock_with(dir.path(), |path| {
            let lock = acquire_at(path, "oneoff-x", std::process::id())?;
            takes += 1;
            if takes == 1 {
                // The holder before removed its file after this one was opened.
                fs::remove_file(path).unwrap();
                fs::write(path, b"").unwrap();
            }
            Ok(lock)
        })
        .unwrap();
        assert_eq!(takes, 2);
        assert!(held.lock.is_at(&path));
        assert!(landing_in_progress(dir.path()), "the lock excludes others");
    }

    #[test]
    fn an_ancestor_that_git_cannot_tell_is_no_no() {
        let world = World::new();
        let first = world.main();
        let middle = testing::commit(&world.project, "b.txt", "two\n");
        let last = testing::commit(&world.project, "c.txt", "three\n");
        let ask = |old: &str, new: &str| is_in(&world.project, old, new);
        assert_eq!(ask(&first, &last), Ok(true));
        assert_eq!(ask(&last, &first), Ok(false));
        let nowhere = "f".repeat(40);
        assert_eq!(ask(&nowhere, &last), Ok(false), "in no history");
        assert!(ask(&last, &nowhere).is_err());
        let hidden = world.hide_object(&world.project, &middle);
        let why = ask(&first, &last).unwrap_err();
        assert!(why.contains("git gave no answer"), "{why}");
        hidden.back();
        assert_eq!(ask(&first, &last), Ok(true));
        // What a signal ended says nothing.
        let ended = |_: &[&str]| push::GitRun {
            success: false,
            stdout: String::new(),
            last_error: String::new(),
        };
        let why = is_ancestor(&ended, &first, &last).unwrap_err();
        assert!(why.contains("git gave no answer"), "{why}");
    }

    #[test]
    fn a_commit_arrived_only_with_everything_before_it() {
        let world = World::new();
        testing::commit(&world.project, "b.txt", "two\n");
        let parent = world.main();
        testing::commit(&world.project, "c.txt", "three\n");
        let head = world.main();
        testing::git(&world.project, &["switch", "-q", "-c", "old", "HEAD~2"]);
        testing::git(&world.project, &["branch", "-q", "-D", "main"]);
        assert_eq!(arrived_whole(&world.project, &head), Ok(()));
        let object = format!(".git/objects/{}/{}", &parent[..2], &parent[2..]);
        fs::remove_file(world.project.join(object)).unwrap();
        let why = arrived_whole(&world.project, &head).unwrap_err();
        assert!(
            why.contains("did not arrive with its whole history"),
            "{why}"
        );
        assert!(why.contains("revision walk"), "git's words: {why}");
    }

    #[test]
    fn a_run_whose_history_did_not_arrive_is_not_tracked() {
        let world = World::new();
        let work = world.dead_run(RUN);
        testing::commit(&work, "one.txt", "one\n");
        let head = testing::commit(&work, "two.txt", "two\n");
        // The clone gives only the last commit, and a fetch of that ends well.
        let record = push::agent_clone::SHALLOW_RECORD_FILE;
        fs::write(work.with_file_name(record), format!("{head}\n")).unwrap();
        let why = track_branch(&world.project, &work, RUN, &head).unwrap_err();
        assert!(
            why.contains("did not arrive with its whole history"),
            "{why}"
        );
        assert_eq!(world.tracked(RUN), None);
    }

    #[test]
    fn the_status_of_the_checkout_writes_nothing() {
        let world = World::new();
        world.dead_run(RUN);
        let file = fs::File::options()
            .write(true)
            .open(world.project.join("a.txt"));
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        file.unwrap().set_modified(old).unwrap();
        let index = || fs::read(world.project.join(".git/index")).unwrap();
        let before = index();
        let status = status_in(&world.project, RUN);
        assert!(status.success, "{}", status.last_error);
        assert_eq!(status.stdout, "");
        assert!(index() == before, "the index was written");
        testing::git(&world.project, &["status"]);
        assert!(index() != before, "the control");
    }

    #[test]
    fn a_landing_that_git_gives_no_answer_about_refuses_and_merges_nothing() {
        for (diverged, questions) in [(false, 2_usize), (true, 4)] {
            for n in 0..questions {
                let world = World::new();
                let (work, head) = world.finished_run(RUN);
                if diverged {
                    testing::commit(&world.project, "b.txt", "two\n");
                }
                let main = world.main();
                let mut left = n;
                let nth = move |command: &str| {
                    let is_it = command == "merge-base" && left == 0;
                    if command == "merge-base" {
                        left = left.wrapping_sub(1);
                    }
                    is_it
                };
                let at = format!("diverged {diverged}, question {n}");
                let why = stops::failing(nth, || land(&world)).expect_err(&at);
                assert!(why.contains("merge-base"), "{at}: {why}");
                assert_eq!(world.main(), main, "{at}");
                assert!(!world.dir(RUN).join("land/1").exists(), "{at}: an attempt");
                assert!(world.record(RUN).landed.is_empty(), "{at}");
                assert_eq!(world.tracked(RUN), Some(head), "{at}");
                assert!(work.is_dir(), "{at}");
                assert!(land(&world).is_ok(), "{at}, and again");
            }
        }
    }

    #[test]
    fn a_checkout_whose_branch_git_does_not_tell_is_not_called_detached() {
        let world = World::new();
        world.finished_run(RUN);
        let on = || checked_out_branch(&world.project);
        assert_eq!(on(), Ok(Some("main".to_owned())));
        let fails = |command: &str| command == "symbolic-ref";
        let why = stops::failing(fails, || land(&world)).unwrap_err();
        assert!(why.contains("symbolic-ref"), "{why}");
        testing::git(&world.project, &["switch", "-q", "--detach"]);
        assert_eq!(on(), Ok(None));
    }

    #[test]
    fn a_landing_that_is_found_names_the_tip_when_git_does_not_tell_the_commit() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let tip = testing::commit(&world.project, "b.txt", "two\n");
        let fails = |command: &str| command == "rev-list";
        let said = stops::failing(fails, || land(&world)).unwrap();
        assert!(
            said.contains(&format!("whose tip is {}", &tip[..7])),
            "{said}"
        );
        let landed = &world.record(RUN).landed[0];
        assert_eq!(landed.merge_sha, None);
        assert_eq!(landed.target_tip, Some(tip));
    }

    #[test]
    fn a_branch_that_is_gone_after_a_failed_deletion_counts_as_deleted() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        testing::git(&world.project, &["merge", "-q", "--ff-only", &head]);
        let project = world.project.clone();
        let first = move |step: &str| {
            if step == "delete the run's branch" {
                let name = format!("refs/heads/{BRANCH_PREFIX}{RUN}.aside");
                testing::git(&project, &["update-ref", "-d", &name]);
            }
        };
        let done = stops::during(first, || {
            delete_tracked_branch_after_landing(&world.project, RUN, &head, "main")
        });
        assert_eq!(done, TrackedDelete::Deleted);
        assert_eq!(world.tracked(RUN), None);
    }

    fn land_into(world: &World, branch: &str) -> Result<String, String> {
        let into = Some(branch.to_owned());
        let opts = LandOptions {
            into,
            ..LandOptions::new(Vec::new())
        };
        merge(&world.project, RUN, &opts).map_err(String::from)
    }

    /// Make `name` below `refs/heads/` of the project a symbolic ref to `target`.
    fn alias(world: &World, name: &str, target: &str) {
        let name = format!("refs/heads/{name}");
        testing::git(&world.project, &["symbolic-ref", &name, target]);
    }

    /// `main` was landed in under another name: the checkout went with it, and the record
    /// says `main`.
    fn landed_in_main_as(world: &World, head: &str, said: &str) {
        assert_eq!(world.main(), head, "{said}");
        let status = testing::git(&world.project, &["status", "--porcelain"]);
        assert_eq!(status, "", "{said}");
        let landed = &world.record(RUN).landed;
        assert_eq!(landed.len(), 1, "{said}");
        assert_eq!(landed[0].detail, "main", "{said}");
        assert!(said.contains("master stands for main"), "{said}");
    }

    #[test]
    fn a_symbolic_ref_is_landed_in_as_the_branch_it_points_to() {
        for recorded in [false, true] {
            for diverged in [false, true] {
                let world = World::new();
                let (_, head) = world.finished_run(RUN);
                if diverged {
                    testing::commit(&world.project, "b.txt", "two\n");
                }
                alias(&world, "master", "refs/heads/main");
                let said = if recorded {
                    world.edit(RUN, |r| r.dispatch_branch = Some("master".to_owned()));
                    land(&world)
                } else {
                    land_into(&world, "master")
                };
                let said = said.unwrap();
                let head = if diverged { world.main() } else { head };
                landed_in_main_as(&world, &head, &said);
            }
        }
    }

    #[test]
    fn a_target_that_becomes_a_symbolic_ref_is_not_followed() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let base = world.main();
        for name in ["next", "other"] {
            testing::git(&world.project, &["branch", name]);
        }
        let project = world.project.clone();
        let alias = move |step: &str| {
            if step == "move the target branch" {
                let to = ["symbolic-ref", "refs/heads/next", "refs/heads/other"];
                testing::git(&project, &to);
            }
        };
        stops::during(alias, || land_into(&world, "next")).unwrap();
        let at = |name: &str| testing::git(&world.project, &["rev-parse", name]);
        assert_eq!(at("refs/heads/other"), base);
        assert_eq!(at("refs/heads/next"), head);
    }

    #[test]
    fn a_landing_in_a_symbolic_ref_to_a_branch_a_rebase_holds_is_refused() {
        let world = World::new();
        testing::commit(&world.project, "b.txt", "two\n");
        let (_, head) = world.finished_run(RUN);
        alias(&world, "master", "refs/heads/main");
        stop_in_a_rebase(&world.project);
        let main = world.main();
        let why = land_into(&world, "master").expect_err("the rebase holds main");
        assert!(why.contains("rebase"), "{why}");
        assert_eq!(world.main(), main);
        assert_eq!(world.tracked(RUN), Some(head));
    }

    #[test]
    fn a_symbolic_ref_that_ends_at_no_branch_is_no_target() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let main = world.main();
        testing::git(&world.project, &["tag", "v1"]);
        testing::git(&world.project, &["update-ref", "refs/remotes/o/x", &main]);
        alias(&world, "to-a-tag", "refs/tags/v1");
        alias(&world, "to-a-remote", "refs/remotes/o/x");
        for (from, to) in [("round", "about"), ("about", "round")] {
            let file = world.project.join(".git/refs/heads").join(from);
            fs::write(file, format!("ref: refs/heads/{to}\n")).unwrap();
        }
        for (name, wanted) in [
            ("to-a-tag", "refs/tags/v1"),
            ("to-a-remote", "refs/remotes/o/x"),
            ("round", "round"),
        ] {
            let why = land_into(&world, name).expect_err(name);
            assert!(why.contains(wanted), "{name}: {why}");
        }
        assert_eq!(world.main(), main);
        assert_eq!(testing::git(&world.project, &["rev-parse", "v1"]), main);
        assert_eq!(world.tracked(RUN), Some(head));
        assert!(world.record(RUN).landed.is_empty());
    }

    #[test]
    fn a_chain_of_symbolic_refs_ends_at_a_branch() {
        let world = World::new();
        alias(&world, "master", "refs/heads/main");
        alias(&world, "old", "refs/heads/master");
        let ends_at = |name: &str| real_branch(&world.project, name);
        for name in ["main", "master", "old"] {
            assert_eq!(ends_at(name), Ok("main".to_owned()), "{name}");
        }
        assert_eq!(ends_at("nowhere"), Ok("nowhere".to_owned()));
        let fails = |command: &str| command == "symbolic-ref";
        assert!(stops::failing(fails, || ends_at("main")).is_err());
    }

    /// The clone of a crashed run went when the run was recovered: its work is in its branch
    /// and nowhere else. Returns the head.
    fn recovered(world: &World) -> String {
        let work = world.dead_run(RUN);
        let head = testing::commit(&work, "agent.txt", "agent\n");
        crate::oneoff::recycle::recycle_project(&world.project);
        assert!(!work.exists(), "the clone went");
        assert_eq!(world.tracked(RUN), Some(head.clone()));
        head
    }

    #[test]
    fn a_runs_branch_is_never_the_target_of_a_landing() {
        let own = format!("{BRANCH_PREFIX}{RUN}");
        let cases = [
            "own",
            "another run's",
            "another run's without the head",
            "alias",
            "recorded",
            "checked out",
        ];
        for case in cases {
            let world = World::new();
            let head = recovered(&world);
            let project = &world.project;
            let said = match case {
                "own" => land_into(&world, &own),
                "another run's" => {
                    testing::git(project, &["branch", OF_ANOTHER_RUN, &head]);
                    land_into(&world, OF_ANOTHER_RUN)
                }
                "another run's without the head" => {
                    testing::git(project, &["branch", OF_ANOTHER_RUN, "main"]);
                    land_into(&world, OF_ANOTHER_RUN)
                }
                "alias" => {
                    let to = format!("refs/heads/{own}");
                    testing::git(project, &["symbolic-ref", "refs/heads/mine", &to]);
                    land_into(&world, "mine")
                }
                "recorded" => {
                    world.edit(RUN, |r| r.dispatch_branch = Some(own.clone()));
                    land(&world)
                }
                _ => {
                    world.edit(RUN, |r| r.dispatch_branch = None);
                    testing::git(project, &["switch", "-q", &own]);
                    let said = land(&world);
                    testing::git(project, &["switch", "-q", "main"]);
                    said
                }
            };
            let why = said.expect_err(case);
            assert!(why.contains("--into"), "{case}: {why}");
            assert!(world.record(RUN).landed.is_empty(), "{case}: recorded");
            assert_eq!(world.tracked(RUN), Some(head.clone()), "{case}");
            let said = land_into(&world, "main");
            assert!(said.is_ok(), "{case}, then in main: {said:?}");
            assert_eq!(world.main(), head, "{case}");
        }
    }

    #[test]
    fn a_runs_branch_stays_when_only_another_runs_branch_has_its_head() {
        let world = World::new();
        let head = recovered(&world);
        testing::git(&world.project, &["branch", OF_ANOTHER_RUN, &head]);
        let own = format!("{BRANCH_PREFIX}{RUN}");
        for landed_in in [own.as_str(), OF_ANOTHER_RUN] {
            let done = delete_tracked_branch_after_landing(&world.project, RUN, &head, landed_in);
            let TrackedDelete::Left(why) = done else {
                panic!("{landed_in}: {done:?}");
            };
            assert!(why.contains("a run's branch"), "{landed_in}: {why}");
            assert_eq!(world.tracked(RUN), Some(head.clone()), "{landed_in}");
        }
    }

    #[test]
    fn a_symbolic_ref_with_the_name_of_a_runs_branch_never_costs_the_branch_behind_it() {
        for discards in [false, true] {
            let world = World::new();
            let (_, head) = world.finished_run(RUN);
            let own = format!("{BRANCH_PREFIX}{RUN}");
            testing::git(&world.project, &["merge", "-q", "--ff-only", &own]);
            testing::git(&world.project, &["branch", "-D", &own]);
            testing::git(&world.project, &["branch", "work", &head]);
            alias(&world, &own, "refs/heads/work");
            if discards {
                let said = discard(&world.project, RUN, &[]).unwrap();
                assert!(said.contains(&format!("left branch {own}")), "{said}");
            } else {
                let done = delete_tracked_branch_after_landing(&world.project, RUN, &head, "main");
                assert!(matches!(done, TrackedDelete::Left(_)), "{done:?}");
            }
            let work = testing::try_git(&world.project, &["rev-parse", "refs/heads/work"]);
            assert_eq!(work.stdout, head, "discards: {discards}");
        }
    }

    /// A finished run whose landing adds, changes and removes files and adds an ignored
    /// one, in a project that pipes `m.txt` through a script ([`World::pipe_checkouts`]). The
    /// names have a quote, a blank and a dash at the start in them.
    fn with_a_filter(cut: &str) -> (World, String) {
        let world = World::new();
        let project = &world.project;
        for name in ["b it's.txt", "gone.txt", "m.txt", "z.txt"] {
            testing::commit(project, name, "old\n");
        }
        let work = world.dead_run(RUN);
        testing::git(&work, &["rm", "-q", "gone.txt"]);
        for name in ["-a new.txt", "b it's.txt", "c c.local", "m.txt", "z.txt"] {
            testing::put(&work, name, "new\n");
        }
        testing::git(&work, &["add", "-f", "--", "c c.local"]);
        let head = testing::commit(&work, "z.txt", "new\n");
        world.finish(RUN);
        world.pipe_checkouts("m.txt", cut);
        (world, head)
    }

    /// What is in the checkout of `world`, by name.
    fn checkout(world: &World) -> std::collections::BTreeMap<String, String> {
        fs::read_dir(&world.project)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().unwrap().is_file())
            .map(|entry| {
                let text = fs::read_to_string(entry.path()).unwrap();
                (entry.file_name().into_string().unwrap(), text)
            })
            .collect()
    }

    fn status_of(world: &World) -> String {
        testing::git(&world.project, &["status", "--porcelain"])
    }

    #[test]
    fn a_fast_forward_that_is_cut_short_says_how_to_undo_it_and_then_lands() {
        let kill_from_a_hook = "exit 0";
        for (case, cut) in [
            ("ended by TERM", "kill -TERM $PPID"),
            ("ended by KILL", "kill -KILL $PPID"),
            ("the filter fails", "exit 1"),
            ("ended before the branch moves", kill_from_a_hook),
        ] {
            for diverged in [false, true] {
                let case = format!("{case}, diverged {diverged}");
                let (world, head) = with_a_filter(cut);
                let hook = world.project.join(".git/hooks/reference-transaction");
                if cut == kill_from_a_hook {
                    use std::os::unix::fs::PermissionsExt;
                    fs::remove_file(world.root.path().join("first")).unwrap();
                    let text = "#!/bin/sh\nif [ \"$1\" = prepared ] && grep -q refs/heads/main; \
                                then kill -KILL $PPID; fi\n";
                    fs::create_dir_all(hook.parent().unwrap()).unwrap();
                    fs::write(&hook, text).unwrap();
                    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
                    world.record_hooks(RUN);
                }
                if diverged {
                    testing::commit(&world.project, "x.txt", "the owner's\n");
                }
                let (main, before) = (world.main(), checkout(&world));
                let why = land(&world).expect_err(&case);
                let _ = fs::remove_file(&hook);
                assert_eq!(world.main(), main, "{case}");
                assert_ne!(checkout(&world), before, "{case}: nothing was half done");
                assert!(why.contains("half updated"), "{case}: {why}");
                assert!(why.contains("land the run again"), "{case}: {why}");
                let record = world.record(RUN);
                assert!(record.landed.is_empty(), "{case}");
                let reason = record.land_failure.expect("recorded").reason;
                let commands = testing::printed_commands(&why);
                assert!(!commands.is_empty(), "{case}: {why}");
                for command in &commands {
                    assert!(reason.contains(command.as_str()), "{case}: {reason}");
                    world.type_in(command);
                }
                assert_eq!(status_of(&world), "", "{case}: {why}");
                assert_eq!(checkout(&world), before, "{case}: {why}");
                assert_eq!(world.main(), main, "{case}");
                let said = land(&world);
                assert!(said.is_ok(), "{case}: {said:?}");
                assert_eq!(status_of(&world), "", "{case}");
                assert!(is_in(&world.project, &head, &world.main()).unwrap());
                let new = "new\n".to_owned();
                assert_eq!(checkout(&world).get("c c.local"), Some(&new), "{case}");
            }
        }
    }

    #[test]
    fn an_edit_of_the_owner_during_a_broken_landing_is_in_the_stash() {
        let (world, _) = with_a_filter("echo mine >\"$OWNER\"; kill -KILL $PPID");
        let script = world.root.path().join("smudge.sh");
        let owners = world.project.join("z.txt");
        let text = fs::read_to_string(&script).unwrap();
        fs::write(&script, text.replace("$OWNER", owners.to_str().unwrap())).unwrap();
        let why = land(&world).expect_err("git was killed");
        for command in testing::printed_commands(&why) {
            world.type_in(&command);
        }
        assert_eq!(fs::read_to_string(&owners).unwrap(), "old\n");
        let kept = testing::git(&world.project, &["show", "stash@{0}:z.txt"]);
        assert_eq!(kept, "mine");
    }

    #[test]
    fn a_merge_that_changed_nothing_gives_its_reason_and_no_advice() {
        let (world, _) = with_a_filter("exit 0");
        let lock = world.project.join(".git/index.lock");
        let put_lock = lock.clone();
        let locks = move |step: &str| {
            if step == "fast-forward the checkout" {
                fs::write(&put_lock, "").unwrap();
            }
        };
        let before = checkout(&world);
        let why = stops::during(locks, || land(&world)).expect_err("the index is locked");
        assert!(why.contains("index.lock"), "{why}");
        assert!(!why.contains("stash"), "{why}");
        assert_eq!(checkout(&world), before);
        fs::remove_file(lock).unwrap();
        assert!(land(&world).is_ok());
    }

    thread_local! {
        /// Stands in for `MERGE_BUDGET`.
        pub(super) static BUDGET: std::cell::Cell<Option<Duration>> =
            const { std::cell::Cell::new(None) };
    }

    #[test]
    fn a_landing_whose_hook_does_not_end_is_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let (go, done) = (world.root.path().join("go"), world.root.path().join("done"));
        let hook = world.project.join(".git/hooks/post-merge");
        let text = format!(
            "#!/bin/sh\nwhile [ -d '{}' ] && [ ! -e '{}' ]; do sleep 0.02; done\necho >'{}'\n",
            world.root.path().display(),
            go.display(),
            done.display()
        );
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, text).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        world.record_hooks(RUN);
        BUDGET.set(Some(Duration::from_millis(50)));
        let said = land(&world);
        BUDGET.set(None);
        fs::write(&go, "").unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while !done.exists() {
            assert!(Instant::now() < end, "the hook was not left running");
            std::thread::yield_now();
        }
        let said = said.expect("the branch is there");
        assert!(said.contains("still at work"), "{said}");
        assert_eq!(world.main(), head);
        assert_eq!(world.record(RUN).landed.len(), 1);
    }

    /// The clone of the run is gone, and the project, a partial clone, lacks an object of its
    /// history. No step before the user's own merge needs that object.
    #[test]
    fn a_landing_from_the_projects_own_branch_asks_no_other_repository() {
        use std::os::unix::fs::PermissionsExt;
        for diverged in [false, true] {
            let world = World::new();
            let project = &world.project;
            let first = testing::git(project, &["rev-parse", "HEAD:a.txt"]);
            testing::commit(project, "a.txt", "two\n");
            recovered(&world);
            if diverged {
                testing::commit(project, "x.txt", "the owner's\n");
            }
            let root = world.root.path();
            let (lender, asked) = (root.join("lender.git"), root.join("asked"));
            let (from, to) = (project.to_str().unwrap(), lender.to_str().unwrap());
            testing::git(root, &["clone", "-q", "--bare", from, to]);
            let program = root.join("lend.sh");
            let text = format!(
                "#!/bin/sh\necho >'{}'\nexec git-upload-pack \"$@\"\n",
                asked.display()
            );
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            for (key, value) in [
                ("core.repositoryFormatVersion", "1"),
                ("extensions.partialClone", "lender"),
                ("remote.lender.promisor", "true"),
                ("remote.lender.url", to),
                ("remote.lender.uploadpack", program.to_str().unwrap()),
            ] {
                testing::git(project, &["config", key, value]);
            }
            let _hidden = world.hide_object(project, &first);
            let said = land(&world);
            assert!(said.is_ok(), "diverged {diverged}: {said:?}");
            assert!(!asked.exists(), "diverged {diverged}: {said:?}");
        }
    }

    /// The clone of the run lacks an object that the project has.
    #[test]
    fn a_push_goes_once_more_from_the_tracked_branch_of_a_partial_clone() {
        use crate::driver::lock::run_lock_path;
        use crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL;
        const MISSING: &str = "objects may be missing";
        let tracked = format!("refs/heads/{BRANCH_PREFIX}{RUN}");
        for (case, is_pushed, has_a_hint) in [
            ("a partial clone", true, true),
            ("a branch elsewhere", false, true),
            ("a live driver run", false, true),
            ("a complete clone", false, false),
        ] {
            let world = World::new();
            let (project, driver_root) = (&world.project, world.driver_root());
            let origin = world.root.path().join("origin.git");
            let url = origin.to_str().unwrap();
            testing::git(world.root.path(), &["init", "-q", "--bare", "origin.git"]);
            testing::git(project, &["remote", "add", "origin", url]);
            push::prepare_mirror(&driver_root, project).unwrap();
            let (work, head) = world.finished_run(RUN);
            let blob = testing::git(&work, &["rev-parse", "HEAD:agent.txt"]);
            let _hidden = world.hide_object(&work, &blob);
            if has_a_hint {
                testing::git(project, &["config", "remote.origin.promisor", "true"]);
            }
            let mut driver = None;
            match case {
                "a branch elsewhere" => {
                    testing::git(project, &["update-ref", &tracked, "main"]);
                }
                "a live driver run" => {
                    let folder = project.join(DRIVER_RUNS_REL).join("r1");
                    fs::create_dir_all(&folder).unwrap();
                    driver = Some(acquire_at(&run_lock_path(&folder), "r1", 1).unwrap());
                }
                _ => {}
            }
            let said = push(project, "p", RUN, &driver_root);
            drop(driver);
            let there = testing::git(&origin, &["for-each-ref", "--format=%(objectname)"]);
            if is_pushed {
                assert!(said.is_ok(), "{case}: {said:?}");
                assert_eq!(there, head, "{case}");
                continue;
            }
            let why = said.expect_err(case);
            assert!(why.contains("could not fetch branch"), "{case}: {why}");
            assert_eq!(why.contains(MISSING), has_a_hint, "{case}: {why}");
            assert!(!why.contains("r1"), "{case}: {why}");
            assert_eq!(there, "", "{case}");
        }
    }

    #[test]
    fn a_name_that_a_command_cannot_hold_is_counted_and_not_named() {
        let names = ["/p/plain.txt", "/p/it's", "/p/line\nbreak", "/p/\u{fffd}"];
        let paths: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
        let said = delete_command(&paths);
        assert!(said.starts_with("`rm -f -- /p/plain.txt "), "{said}");
        assert!(
            said.ends_with("and 2 more whose names are not in a command here"),
            "{said}"
        );
        let many = vec![PathBuf::from("/p/a"); NAMED_IN_A_COMMAND + 3];
        assert!(delete_command(&many).contains("and 3 more"));
    }

    #[test]
    fn a_checkout_that_cannot_be_read_after_a_broken_landing_is_not_called_clean() {
        let world = World::new();
        let (_, head) = world.finished_run(RUN);
        let main = world.main();
        let index = world.hide(world.project.join(".git/index"));
        fs::write(world.project.join(".git/index"), "no index").unwrap();
        let left = Leftovers::of(&world.project, "main", &main, &head);
        assert!(left.is_half_done());
        let said = left
            .advice(&world.project, "main", &main, "was ended")
            .join("\n");
        assert!(said.contains("could not be read"), "{said}");
        assert!(said.contains("stash push"), "{said}");
        index.back();
        assert!(!Leftovers::of(&world.project, "main", &main, &head).is_half_done());
    }
}
