//! The non-fast-forward landing: a merge in a private clone, a sandboxed resolver session
//! for conflicts, the host's own checks, and the final fast-forward (quick 261103-hx7,
//! D-04, D-05, D-07, D-08, C-09..C-25, I-10..I-20).
//!
//! One attempt, from a fresh `--no-hardlinks` clone of the project at the target tip in
//! `<run-dir>/land/<n>/work`:
//!
//! 1. fetch the run's branch from the run's own clone (hardened, verified to be the
//!    recorded head) and `git merge --no-ff` it, hooks off and the host's global git
//!    config off, with the project's identity passed on the command line (I-10);
//! 2. a clean merge is committed by git with the host's subject (C-12). A conflicted one
//!    goes to ONE sandboxed resolver session that shares the run's session runner
//!    ([`super::launch::run_sandboxed_session`]), with the run's remaining budget and a
//!    15 minute wall clock (C-22, C-24);
//! 3. the host never trusts the resolver's report alone (C-15): a valid `done` report with a
//!    `--verified` item, HEAD's parents exactly `[target tip, run head]` in the text of the
//!    commit, a clean tree and no conflict marker left in the conflicted files. What the
//!    session left for git to act on is a note in the message and the record; no git that runs
//!    here starts it, and none writes into the clone any more;
//! 4. the merge commit is fetched into the project by its id, and its parents are read there
//!    once more. Then, while the checkout is still clean, on the same branch and at the target
//!    tip, the user's own `git merge --ff-only` lands it (C-17). A moved target redoes the
//!    whole merge in a new attempt dir, at most [`MAX_LAND_ATTEMPTS`] in total (C-18).
//!
//! The user's tree changes only at that last step. Every failure leaves the tracked branch
//! as it was, keeps every attempt dir and records `land_failure` in `run.json`. The checkout
//! is as it was too, unless the last step was cut short ([`Forwarded::HalfDone`]), or the
//! target branch has or may get the work and could not be read ([`Forwarded::Unrecorded`]).
//! Agent facts come only from [`AgentRuntime`]; this file names none.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::Utc;

use crate::launcher::config_dir::driver_root;
use crate::launcher::host::{detect, Posture};
use crate::launcher::push::agent_clone::{clone_project_without_files, own_clone_data};
use crate::launcher::push::{self, planted};
use crate::state_reader::driver_frontmatter::read_run_file_capped;

use super::cancel::{read_request, StopKind};
use super::land::{
    arrived_whole, checked_out_branch, clear_tracking_after_landing, fast_forward_checkout,
    fetch_from, findings_lines, from_agent_clone, git_relevant_planted, is_ancestor, is_in,
    landed_warning, no_baseline, note_findings, one_line, record_already_landed, ref_commit,
    status_in, tracked_ref, update_target, with_lines, write_or_say, Forwarded, LandOptions,
    NotLanded, RunSource, RunsGit, Target, MAX_REASON, RUN_CLONE,
};
use super::launch::{run_sandboxed_session, SessionEvent, SessionSpec};
use super::merge::{
    clean_text, has_conflict_markers, landed_line, merge_message, merge_parents_ok, parse_unmerged,
    recorded_names, resolver_budget, test_command_from, MARKER_READ_CAP, MAX_LAND_ATTEMPTS,
    RESOLVER_CAP_MINUTES,
};
use super::prompt::{resolver, ResolverPrompt};
use super::report::{read_validated, ReportStatus};
use super::runtime::{AgentRuntime, HostEnd};
use super::store::{
    rfc3339, LandFailure, Landing, LandingKind, MergeHow, OneoffView, ResumeMerge, RunRecord,
};
use super::stream::spend_of_file;
use super::{LAND_DIR, LAUNCH_LOG, REPORT_FILE, REPORT_SUBDIR, STREAM_FILE, WORK_DIR};

/// The clone of a large repository may take a while, and so may writing all of its files.
pub(super) const CLONE_BUDGET: Duration = Duration::from_secs(600);

/// The merge in the land clone.
const MERGE_BUDGET: Duration = Duration::from_secs(300);

/// The most conflicted files the host will check and the resolver be asked to resolve.
const MAX_RESOLVABLE_FILES: usize = 1000;

/// A merge that landed.
struct Merged {
    merge_sha: String,
    how: MergeHow,
    conflicted: Vec<String>,
    /// The target tip the attempt merged onto: the landed range starts here.
    tip: String,
    /// What git complained about although the target moved.
    complaint: Option<String>,
    /// The hooks of the project that did not run, each with the reason.
    hooks_not_run: Vec<String>,
    /// What to say about the entries the resolver left in the land clone, and about LFS objects.
    findings: Vec<String>,
}

/// What one attempt came to.
enum Step {
    /// The target branch now points at the merge commit.
    Landed(Merged),
    /// The run's head is already an ancestor of the target's tip (the target moved onto
    /// it while the landing ran): record it as landed instead of merging (quick
    /// 261103-pd7, D-02).
    AlreadyLanded { tip: String },
    /// The target moved while the merge was made: redo it on the new tip.
    Moved,
    /// Nothing landed, and trying again cannot help.
    Failed(String),
    /// The last step was cut short ([`Forwarded::HalfDone`]); the text says what to do.
    HalfDone(String),
    /// The target has or may have the merge commit ([`Forwarded::Unrecorded`]); the text says
    /// which.
    Unrecorded(String),
    /// The user stopped, killed or paused the landing (klf, C-13, C-14, I-15): nothing
    /// landed and no further attempt starts.
    Stopped(StopKind),
}

/// The stop the user asked of this landing, if any (klf, I-15): the request file in
/// `<run-dir>/land/`, or a hard stop when the caller's own stop flag is set (Ctrl-C or
/// TERM of `task land merge`, the TUI's per-run flag).
pub(crate) fn stop_wanted(run_dir: &Path, user_stop: &AtomicBool) -> Option<StopKind> {
    let from_file = read_request(&run_dir.join(LAND_DIR))
        .ok()
        .flatten()
        .map(|r| r.kind);
    let from_flag = user_stop.load(Ordering::SeqCst).then_some(StopKind::Hard);
    match (from_file, from_flag) {
        (Some(a), Some(b)) => Some(a.stronger(b)),
        (a, b) => a.or(b),
    }
}

/// The `land_failure` reason of a landing the user ended (klf, C-13, C-14).
pub(crate) fn stop_reason(kind: StopKind) -> &'static str {
    match kind {
        StopKind::Hard => "stopped by user",
        StopKind::Kill => "killed by user",
        StopKind::Pause => "paused",
    }
}

/// What a landing the user ended prints.
pub(crate) fn stopped_line(kind: StopKind) -> String {
    format!(
        "the landing was {}; nothing was merged",
        match kind {
            StopKind::Pause => "paused",
            StopKind::Hard => "stopped",
            StopKind::Kill => "killed",
        }
    )
}

/// `git -C <project> <args>` (hardened, the user's configuration on).
fn pgit(project: &Path, args: &[&str]) -> push::GitRun {
    push::git_in(project, args, push::GIT_QUICK)
}

/// The commit a `git rev-parse --verify` run printed, if it succeeded.
fn rev_of(run: &push::GitRun) -> Option<String> {
    (run.success && push::is_hex_sha(&run.stdout)).then(|| run.stdout.clone())
}

/// The commit `name` in the repository in which `git` runs, when it is a merge with exactly the
/// parents `[first, second]` by its own text ([`merge_parents_ok`]); `None` when it is not. A
/// git that fails is an error with its words, never a no.
fn merge_of(
    git: RunsGit<'_>,
    name: &str,
    first: &str,
    second: &str,
) -> Result<Option<String>, String> {
    let failed = |run: &push::GitRun| {
        let why = match run.last_error.as_str() {
            "" => "git ended without a word",
            why => why,
        };
        format!(
            "could not read the merge commit: {}",
            push::redact_urls(why)
        )
    };
    let found = git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{name}^{{commit}}"),
    ]);
    let id = rev_of(&found).ok_or_else(|| failed(&found))?;
    let text = git(&["cat-file", "commit", &id]);
    if !text.success {
        return Err(failed(&text));
    }
    Ok(merge_parents_ok(&text.stdout, first, second).then_some(id))
}

/// Append one line to `<dir>/launch.log`, the host's step log of an attempt (I-18).
fn log_line(dir: &Path, text: &str) {
    let opened = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join(LAUNCH_LOG));
    if let Ok(mut file) = opened {
        let _ = writeln!(file, "{} {text}", rfc3339(Utc::now()));
    }
}

/// Claim `<run-dir>/land/<n>` with an atomic, non-recursive `mkdir`: the next free
/// number, never one a kept attempt already has (I-15).
pub(crate) fn claim_attempt(run_dir: &Path) -> Result<(u32, PathBuf), String> {
    let land = run_dir.join(LAND_DIR);
    match fs::DirBuilder::new().mode(0o700).create(&land) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("create {}: {e}", land.display())),
    }
    for n in 1..1000_u32 {
        let dir = land.join(n.to_string());
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok((n, dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("create {}: {e}", dir.display())),
        }
    }
    Err("too many landing attempts of this run".to_owned())
}

/// The project's merge identity, from its effective git config (I-10).
pub(crate) fn merge_identity(project: &Path) -> Result<(String, String), String> {
    let read = |key: &str| {
        let got = pgit(project, &["config", key]);
        if !got.success && !got.last_error.is_empty() {
            return Err(format!("could not read {key}: {}", got.last_error));
        }
        let usable = !got.stdout.is_empty() && !got.stdout.chars().any(char::is_control);
        Ok((got.success && usable).then_some(got.stdout))
    };
    match (read("user.name")?, read("user.email")?) {
        (Some(name), Some(email)) => Ok((name, email)),
        _ => Err("git has no user.name/user.email for this project".to_owned()),
    }
}

/// `workflow.test_command` of the LAND clone's `.planning/config.json` (the target
/// side), when usable (I-20).
fn test_command_of(work: &Path) -> Option<String> {
    let bytes = read_run_file_capped(&work.join(".planning/config.json")).ok()?;
    test_command_from(&String::from_utf8_lossy(&bytes))
}

/// Why a conflicted file cannot be handled by name: git's output is decoded lossily, so a
/// name that is not UTF-8 arrives with U+FFFD in it and names no file on disk.
fn undecodable(names: &[String]) -> Option<String> {
    names
        .iter()
        .any(|name| name.contains(char::REPLACEMENT_CHARACTER))
        .then(|| "file name is not UTF-8; resolve this merge by hand".to_owned())
}

/// Why `names` still conflict: the first conflicted file that is not a regular file, is
/// too large to check or still holds a marker (I-16), or a clone that cannot be read. A
/// deleted file passes.
fn first_unresolved(work: &Path, names: &[String]) -> Option<String> {
    if let Some(why) = undecodable(names) {
        return Some(why);
    }
    let canonical_work = match fs::canonicalize(work) {
        Ok(path) => path,
        Err(e) => return Some(format!("the clone cannot be read: {e}")),
    };
    for name in names {
        let shown = clean_text(name, 200);
        let relative = Path::new(name);
        if relative.is_absolute()
            || relative
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Some(format!("{shown}: not a path inside the repository"));
        }
        let path = work.join(relative);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Some(format!("{shown}: {e}")),
        };
        if !meta.file_type().is_file() {
            return Some(format!("{shown}: not a regular file"));
        }
        if meta.len() > MARKER_READ_CAP {
            return Some(format!("{shown}: too large to check"));
        }
        let inside = path
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .is_some_and(|parent| parent.starts_with(&canonical_work));
        if !inside {
            return Some(format!("{shown}: not a path inside the repository"));
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(&path)
            .and_then(|file| file.take(MARKER_READ_CAP + 1).read_to_end(&mut bytes));
        if let Err(e) = read {
            return Some(format!("{shown}: {e}"));
        }
        if has_conflict_markers(&String::from_utf8_lossy(&bytes)) {
            return Some(format!("{shown}: conflict markers remain"));
        }
    }
    None
}

/// Write the record. A failure is logged and returned as a line for the message (the
/// landing outcome stands either way).
fn persist(run_dir: &Path, record: &RunRecord) -> Option<String> {
    write_or_say(run_dir, record, "could not update run.json")
}

/// Which way a conflicted merge runs (klf, C-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    /// A landing: the run's head is merged into the target branch's tip (parents
    /// `[tip, head]`).
    IntoTarget,
    /// A resume from master: the checkout's tip is merged into the run's head (parents
    /// `[head, tip]`).
    IntoRun,
}

/// What one resolver session needs, for a landing and for a resume merge alike.
pub(crate) struct ResolveJob<'a> {
    pub project: &'a Path,
    /// The run dir that holds the stream used for spend, and the record that is written.
    pub run_dir: &'a Path,
    pub run_id: &'a str,
    /// The checkout's branch.
    pub target_branch: &'a str,
    /// The checkout branch's tip.
    pub tip: &'a str,
    /// The run's head.
    pub head: &'a str,
    pub direction: Direction,
    pub egress_allow: &'a [String],
    pub user_stop: &'a AtomicBool,
    /// Where a stop request is read from while the resolver runs.
    pub control: &'a Path,
}

/// Everything one attempt shares.
struct Land<'a> {
    project: &'a Path,
    run_dir: &'a Path,
    run_id: &'a str,
    head: &'a str,
    target_branch: &'a str,
    /// The target branch is the project checkout's current branch (quick 261103-o2r,
    /// D-C): the final step is the user's `git merge --ff-only`. Otherwise it is an
    /// `update-ref` with the expected old value and the working tree is never touched.
    checked_out: bool,
    /// Where the run's work is fetched from: the run's clone, or the project itself when
    /// the clone was removed and `gsd-oneoff/<id>` holds the work.
    source: &'a RunSource,
    /// The clones that can have the LFS objects of the run's commits.
    clones: &'a [PathBuf],
    opts: &'a LandOptions,
}

impl Land<'_> {
    /// [`stop_wanted`] for this landing.
    fn stop_wanted(&self) -> Option<StopKind> {
        stop_wanted(self.run_dir, &self.opts.user_stop)
    }
}

/// Land the run's `head` into `target_branch` of `project` with a merge commit, a
/// resolver session resolving conflicts when there are any. `view` is the finished,
/// landable run; the caller holds the run's land lock and has made every precondition
/// check (the checkout is clean and on `target_branch` when `target.checked_out`). `clones`
/// are those that can have the LFS objects of the run's commits.
pub(crate) fn land_by_merge(
    project: &Path,
    view: &OneoffView,
    target: &Target,
    source: &RunSource,
    clones: &[PathBuf],
    opts: &LandOptions,
) -> Result<String, NotLanded> {
    let mut record = view.record.clone();
    let head = record
        .head
        .clone()
        .ok_or_else(|| "the run has no recorded head to merge".to_owned())?;
    let land = Land {
        project,
        run_dir: &view.run_dir,
        run_id: &view.record.run_id,
        head: &head,
        target_branch: &target.branch,
        checked_out: target.checked_out,
        source,
        clones,
        opts,
    };
    let mut attempts: Vec<String> = Vec::new();
    let mut conflicted: Vec<String> = Vec::new();

    let mut half_done = false;
    let mut is_unrecorded = false;
    let failure = 'tries: {
        for _ in 0..MAX_LAND_ATTEMPTS {
            match attempt(&land, &mut record, &mut attempts, &mut conflicted) {
                Step::Landed(merged) => return Ok(landed(&land, &mut record, attempts, merged)),
                Step::AlreadyLanded { tip } => {
                    match record_already_landed(
                        project,
                        land.run_dir,
                        &mut record,
                        land.target_branch,
                        &tip,
                    ) {
                        Ok(line) => return Ok(line),
                        Err(reason) => break 'tries (reason, None),
                    }
                }
                Step::Moved => {}
                Step::Failed(reason) => break 'tries (reason, None),
                Step::HalfDone(text) => {
                    half_done = true;
                    break 'tries (text, None);
                }
                Step::Unrecorded(text) => {
                    is_unrecorded = true;
                    break 'tries (text, None);
                }
                Step::Stopped(kind) => break 'tries (stopped_line(kind), Some(kind)),
            }
        }
        (
            "the target kept moving; nothing was merged".to_owned(),
            None,
        )
    };

    let (failure, stop) = failure;
    let reason = match stop {
        Some(kind) => stop_reason(kind).to_owned(),
        // Its commands are of no use when they are cut, and neither is what the branch has.
        None if half_done || is_unrecorded => one_line(&failure),
        None => clean_text(&failure, MAX_REASON),
    };
    record.land_failure = Some(LandFailure {
        at: rfc3339(Utc::now()),
        reason: reason.clone(),
        conflicted,
        attempts: attempts.clone(),
        stop,
    });
    let unrecorded = persist(land.run_dir, &record);
    let kept = if attempts.is_empty() {
        String::new()
    } else {
        format!(" ({} kept under land/)", attempts.join(", "))
    };
    let said = if stop.is_some() || half_done || is_unrecorded {
        failure
    } else {
        reason
    };
    let mut lines = vec![format!("{said}{kept}")];
    lines.extend(unrecorded);
    Err(NotLanded {
        why: lines.join("\n"),
        is_unrecorded,
    })
}

/// Record the landing and render the success lines.
fn landed(
    land: &Land<'_>,
    record: &mut RunRecord,
    attempts: Vec<String>,
    merged: Merged,
) -> String {
    let Merged {
        merge_sha,
        how,
        conflicted,
        tip,
        complaint,
        hooks_not_run,
        findings,
    } = merged;
    let hooks = super::hooks::message(&hooks_not_run);
    let mut extra_line = None;
    // klf I-06: the delete runs BEFORE the one write, so the record never says the
    // branch is still there once it is not.
    record.landed.push(Landing {
        kind: LandingKind::Merged,
        target_tip: None,
        at: rfc3339(Utc::now()),
        detail: land.target_branch.to_owned(),
        how: Some(how),
        merge_sha: Some(merge_sha.clone()),
        conflicted: conflicted.clone(),
        attempts: if how == MergeHow::Resolved {
            attempts.clone()
        } else {
            Vec::new()
        },
        range: Some(format!("{tip}..{merge_sha}")),
        hooks_not_run,
    });
    // A later success clears the latest failure (I-19).
    record.land_failure = None;
    // C-07: the merge made the run's head reachable from the target.
    if let Some(line) = clear_tracking_after_landing(
        land.project,
        land.run_id,
        land.head,
        land.target_branch,
        record,
    ) {
        extra_line = Some(line);
    }
    let unrecorded = persist(land.run_dir, record);
    let mut lines = vec![landed_line(
        land.run_id,
        land.target_branch,
        &merge_sha,
        how == MergeHow::Resolved,
        &conflicted,
    )];
    if how == MergeHow::Resolved {
        // The resolver may have edited more than the conflicted files.
        let short = &merge_sha[..merge_sha.len().min(12)];
        lines.push(format!("review it: git diff {short}^1 {short}"));
    }
    if !land.checked_out {
        lines.push(not_checked_out_line(land.target_branch));
    }
    lines.extend(extra_line);
    lines.extend(unrecorded);
    // Everything the merge brought into the branch, the resolver's edits included.
    lines.extend(landed_warning(land.project, record, &tip, &merge_sha));
    lines.extend(complaint.into_iter().chain(hooks).chain(findings));
    lines.join("\n")
}

/// The line a landing into a branch that is not checked out ends with (o2r, D-C).
pub(crate) fn not_checked_out_line(branch: &str) -> String {
    format!("{branch} is not checked out: it was advanced by update-ref; the working tree was not touched")
}

/// One attempt, start to finish (steps 1-4 of the module header).
fn attempt(
    land: &Land<'_>,
    record: &mut RunRecord,
    attempts: &mut Vec<String>,
    conflicted_out: &mut Vec<String>,
) -> Step {
    let project = land.project;
    let fail = |why: String| Step::Failed(why);

    // klf I-15: a stop between attempts ends the landing here.
    if let Some(kind) = land.stop_wanted() {
        return Step::Stopped(kind);
    }

    // The target branch and its tip, read again for every attempt. A checked-out target
    // is the checkout's current branch; any other is read from its ref (o2r, D-C).
    let tip = if land.checked_out {
        match checked_out_branch(project) {
            Ok(Some(branch)) if branch == land.target_branch => {}
            Ok(_) => {
                return fail("the checkout switched branches; nothing was merged".to_owned());
            }
            Err(why) => return fail(why),
        }
        let Some(tip) = rev_of(&pgit(
            project,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )) else {
            return fail("could not read the checkout's HEAD".to_owned());
        };
        tip
    } else {
        let reference = format!("refs/heads/{}", land.target_branch);
        match ref_commit(project, &reference) {
            Ok(Some(tip)) => tip,
            Ok(None) => {
                return fail(format!(
                    "the target branch {} no longer exists; nothing was merged",
                    land.target_branch
                ))
            }
            Err(why) => return fail(why),
        }
    };
    // pd7 D-02: the target moved onto the head while the landing ran.
    match is_in(project, land.head, &tip) {
        Ok(true) => return Step::AlreadyLanded { tip },
        Ok(false) => {}
        Err(why) => return fail(why),
    }
    let (name, email) = match merge_identity(project) {
        Ok(identity) => identity,
        Err(why) => return fail(why),
    };

    let (n, dir) = match claim_attempt(land.run_dir) {
        Ok(claimed) => claimed,
        Err(why) => return fail(why),
    };
    let label = format!("{LAND_DIR}/{n}");
    attempts.push(label.clone());
    let work = dir.join(WORK_DIR);
    log_line(
        &dir,
        &format!("attempt {n}: target {} at {tip}", land.target_branch),
    );

    // C-11: a fresh clone of the target tip. The checkout writes the files as the commit has
    // them, a file in LFS as its pointer.
    let root = driver_root().ok_or_else(|| "the data directory is unknown".to_owned());
    let cloned =
        root.and_then(|root| clone_project_without_files(&root, project, &work, CLONE_BUDGET));
    if let Err(why) = cloned {
        return fail(format!("could not clone the project: {why}"));
    }
    let switch = push::git_in_clone(
        &work,
        &["checkout", "--quiet", "-B", land.target_branch, &tip],
        CLONE_BUDGET,
    );
    if !switch.success {
        return fail(format!(
            "could not check out the target tip: {}",
            switch.last_error
        ));
    }

    // The run's branch. This git needs a transport and reads the configuration of the land
    // clone, which no session has written to yet.
    let reference = tracked_ref(land.run_id);
    let not_fetched = |why: &str| fail(format!("could not fetch the run's branch: {why}"));
    let from = match land.source.fetch_args(project) {
        Ok(from) => from,
        Err(why) => return not_fetched(&why),
    };
    let mut args = vec!["-C".into(), work.as_os_str().to_owned()];
    args.extend(fetch_from(from, &format!("{reference}:{reference}")));
    let fetch = push::git(args, push::GIT_FETCH);
    if !fetch.success {
        return not_fetched(&fetch.last_error);
    }
    if rev_of(&push::git_in_clone(
        &work,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        push::GIT_QUICK,
    ))
    .as_deref()
        != Some(land.head)
    {
        return fail("the fetched tip is not the recorded head; nothing was merged".to_owned());
    }

    // C-11, C-12: the merge. Git commits a clean one with the host's subject.
    let headline = record
        .report
        .as_ref()
        .map(|r| r.headline.as_str())
        .unwrap_or_default();
    let subject = merge_message(land.run_id, headline);
    let merge = push::git_in_clone(
        &work,
        &[
            "-c",
            &format!("user.name={name}"),
            "-c",
            &format!("user.email={email}"),
            "merge",
            "--no-ff",
            "--no-edit",
            "-m",
            &subject,
            land.head,
        ],
        MERGE_BUDGET,
    );
    let how;
    let names;
    let mut findings = Vec::new();
    if merge.success {
        let head_now = rev_of(&push::git_in_clone(
            &work,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
            push::GIT_QUICK,
        ));
        if head_now.as_deref() == Some(tip.as_str()) {
            return Step::AlreadyLanded { tip };
        }
        how = MergeHow::Merge;
        names = Vec::new();
        log_line(&dir, "the merge was clean");
    } else {
        let unmerged = push::git_in_clone(&work, &["ls-files", "-u", "-z"], push::GIT_QUICK);
        let found = if unmerged.success {
            parse_unmerged(&unmerged.stdout)
        } else {
            Vec::new()
        };
        if found.is_empty() {
            return fail(format!("the merge failed: {}", merge.last_error));
        }
        if found.len() > MAX_RESOLVABLE_FILES {
            return fail(format!(
                "{} files conflict; that is too many to resolve in one session",
                found.len()
            ));
        }
        *conflicted_out = recorded_names(&found);
        log_line(&dir, &format!("{} file(s) conflict", found.len()));
        let control = land.run_dir.join(LAND_DIR);
        let job = ResolveJob {
            project: land.project,
            run_dir: land.run_dir,
            run_id: land.run_id,
            target_branch: land.target_branch,
            tip: &tip,
            head: land.head,
            direction: Direction::IntoTarget,
            egress_allow: &land.opts.egress_allow,
            user_stop: &land.opts.user_stop,
            control: &control,
        };
        match resolve_conflicts(&job, record, n, &dir, &work, &found) {
            Ok(left) => findings = findings_lines(&label, &left),
            // A stop the user asked for explains the failure better than the session's.
            Err(why) => {
                return match land.stop_wanted() {
                    Some(kind) => Step::Stopped(kind),
                    None => fail(why),
                }
            }
        }
        how = MergeHow::Resolved;
        names = found;
    }

    // C-15 for both kinds: HEAD is a merge of exactly [target tip, run head], so the
    // final fast-forward brings in no other history. It says nothing about the merge's
    // content: a resolver may have edited any file, which `landed` reports.
    let git = |args: &[&str]| push::git_in_clone(&work, args, push::GIT_QUICK);
    let merge_sha = match merge_of(&git, "HEAD", &tip, land.head) {
        Ok(Some(merge_sha)) => merge_sha,
        Ok(None) => {
            return fail(
                "the merge commit does not have exactly the target tip and the run's head as \
                 parents"
                    .to_owned(),
            )
        }
        Err(why) => return fail(why),
    };
    if how == MergeHow::Resolved {
        if let Some(why) = first_unresolved(&work, &names) {
            return fail(format!("the resolution is not clean: {why}"));
        }
    }
    log_line(&dir, &format!("merge commit {merge_sha}"));

    // klf I-15: nothing lands once a stop was asked, even a merge that resolved or was
    // clean; the attempt dir is kept.
    if let Some(kind) = land.stop_wanted() {
        return Step::Stopped(kind);
    }
    let (forwarded, carried) = match fast_forward(land, &work, &label, &tip, &merge_sha) {
        Ok(ended) => ended,
        Err(why) => return fail(why),
    };
    match forwarded {
        Forwarded::Landed {
            complaint,
            hooks_not_run,
        } => Step::Landed(Merged {
            merge_sha,
            how,
            conflicted: recorded_names(&names),
            tip,
            complaint,
            hooks_not_run,
            findings: findings.into_iter().chain(carried).collect(),
        }),
        Forwarded::Stopped(kind) => Step::Stopped(kind),
        Forwarded::HalfDone(text) => Step::HalfDone(text),
        Forwarded::Unrecorded(text) => Step::Unrecorded(text),
        Forwarded::Moved => {
            log_line(&dir, "the target moved; starting a new attempt");
            Step::Moved
        }
    }
}

/// What a `--from master` resume needs (quick 261103-klf, C-11, I-20).
pub(crate) struct ResumeMergeJob<'a> {
    pub project: &'a Path,
    /// The NEW run's dir (its `land/<n>` holds the one resolver attempt).
    pub run_dir: &'a Path,
    pub run_id: &'a str,
    pub old_run_id: &'a str,
    /// The new run's clone, switched to its branch at the old head.
    pub work: &'a Path,
    pub old_head: &'a str,
    /// The checkout's branch and its tip, merged into the old head.
    pub branch: &'a str,
    pub tip: &'a str,
    pub egress_allow: &'a [String],
    pub user_stop: &'a AtomicBool,
}

/// Merge the checkout's tip into the old head inside the new run's clone, with parents
/// `[old head, tip]` (quick 261103-klf, C-11, I-20). `Ok(None)`: the tip is already in
/// the old head, nothing to merge. `Ok(Some(..))`: a host-made merge commit, or ONE
/// resolver attempt whose result the host re-checked (valid `done` report with `--verified`,
/// exact parents, clean tree, no markers). `Err(..)`: the failure is set and the caller ends
/// the run before the agent session.
#[allow(clippy::result_large_err)]
pub(crate) fn merge_master_into_run(
    job: &ResumeMergeJob<'_>,
    record: &mut RunRecord,
) -> Result<Option<ResumeMerge>, ResumeMerge> {
    let failed = |why: String, attempts: Vec<String>, conflicted: Vec<String>| ResumeMerge {
        how: None,
        branch: clean_text(job.branch, 200),
        merge_sha: None,
        conflicted,
        attempts,
        failure: Some(clean_text(&why, 400)),
    };
    let work = job.work;
    let (name, email) =
        merge_identity(job.project).map_err(|why| failed(why, Vec::new(), Vec::new()))?;
    let git = |args: &[&str]| push::git_in_clone(work, args, push::GIT_QUICK);
    match is_ancestor(&git, job.tip, "HEAD") {
        Ok(true) => return Ok(None),
        Ok(false) => {}
        Err(why) => return Err(failed(why, Vec::new(), Vec::new())),
    }
    let subject = format!(
        "Merge {} into one-off {} (resume {})",
        clean_text(job.branch, 120),
        job.old_run_id,
        job.run_id
    );
    let merge = push::git_in_clone(
        work,
        &[
            "-c",
            &format!("user.name={name}"),
            "-c",
            &format!("user.email={email}"),
            "merge",
            "--no-ff",
            "--no-edit",
            "-m",
            &subject,
            job.tip,
        ],
        MERGE_BUDGET,
    );
    let mut attempts = Vec::new();
    let mut conflicted = Vec::new();
    let how;
    let mut names = Vec::new();
    if merge.success {
        how = MergeHow::Merge;
    } else {
        let unmerged = push::git_in_clone(work, &["ls-files", "-u", "-z"], push::GIT_QUICK);
        let found = if unmerged.success {
            parse_unmerged(&unmerged.stdout)
        } else {
            Vec::new()
        };
        if found.is_empty() {
            return Err(failed(
                format!("the merge of {} failed: {}", job.branch, merge.last_error),
                attempts,
                conflicted,
            ));
        }
        if found.len() > MAX_RESOLVABLE_FILES {
            return Err(failed(
                format!(
                    "{} files conflict; that is too many to resolve in one session",
                    found.len()
                ),
                attempts,
                conflicted,
            ));
        }
        conflicted = recorded_names(&found);
        let (n, dir) = match claim_attempt(job.run_dir) {
            Ok(claimed) => claimed,
            Err(why) => return Err(failed(why, attempts, conflicted)),
        };
        attempts.push(format!("{LAND_DIR}/{n}"));
        log_line(
            &dir,
            &format!("resume merge: {} file(s) conflict", found.len()),
        );
        let resolve = ResolveJob {
            project: job.project,
            run_dir: job.run_dir,
            run_id: job.run_id,
            target_branch: job.branch,
            tip: job.tip,
            head: job.old_head,
            direction: Direction::IntoRun,
            egress_allow: job.egress_allow,
            user_stop: job.user_stop,
            control: job.run_dir,
        };
        if let Err(why) = resolve_conflicts(&resolve, record, n, &dir, work, &found) {
            return Err(failed(why, attempts, conflicted));
        }
        how = MergeHow::Resolved;
        names = found;
    }
    let merge_sha =
        match merge_of(&git, "HEAD", job.old_head, job.tip) {
            Ok(Some(merge_sha)) => merge_sha,
            Ok(None) => return Err(failed(
                "the merge commit does not have exactly the run's head and the checkout's tip as \
                 parents"
                    .to_owned(),
                attempts,
                conflicted,
            )),
            Err(why) => return Err(failed(why, attempts, conflicted)),
        };
    if how == MergeHow::Resolved {
        if let Some(why) = first_unresolved(work, &names) {
            return Err(failed(
                format!("the resolution is not clean: {why}"),
                attempts,
                conflicted,
            ));
        }
    }
    Ok(Some(ResumeMerge {
        how: Some(how),
        branch: clean_text(job.branch, 200),
        merge_sha: Some(merge_sha),
        conflicted,
        attempts,
        failure: None,
    }))
}

/// The resolver session of one attempt and the host's checks on what it left. Returns what
/// the planted-file check finds of it, which is also noted in `record` and stops nothing.
fn resolve_conflicts(
    job: &ResolveJob<'_>,
    record: &mut RunRecord,
    n: u32,
    dir: &Path,
    work: &Path,
    names: &[String],
) -> Result<Vec<planted::Finding>, String> {
    let tip = job.tip;
    // Such a file cannot be checked afterwards, so no budget is spent on it.
    if let Some(why) = undecodable(names) {
        return Err(why);
    }
    // C-22: the run's remaining budget, folded from a legacy stream when unrecorded.
    let spent = record
        .spend_usd
        .unwrap_or_else(|| spend_of_file(&job.run_dir.join(STREAM_FILE)));
    let budget = resolver_budget(record.max_budget_usd, spent)?;

    // The clone as it is before the session, with what the merge brought in. The clone of a
    // resumed run is that run's own, so this is its baseline: what the resolver writes there
    // is a finding of the run.
    let (place, holder) = match job.direction {
        Direction::IntoTarget => (format!("{LAND_DIR}/{n}"), dir),
        Direction::IntoRun => (RUN_CLONE.to_owned(), job.run_dir),
    };
    if let Err(e) = planted::save_baseline_if_absent(holder, &planted::snapshot(work)) {
        let said = no_baseline(&place, &e);
        log_line(dir, &said);
        record.warnings.push(said);
    }

    // I-11: the resolver never runs unsandboxed.
    let runtime = AgentRuntime::default();
    let credential = runtime
        .credential(Utc::now())
        .map_err(|e| format!("no credential for the conflict resolver: {e}"))?;
    let posture = runtime
        .decide_posture(&detect(), false)
        .map_err(|e| format!("the conflict resolver needs the sandbox: {e}"))?;
    if !matches!(posture, Posture::BwrapScope) {
        return Err("the conflict resolver needs the sandbox".to_owned());
    }
    let home = dirs::home_dir().ok_or_else(|| "the home directory is unknown".to_owned())?;

    let recorded = recorded_names(names);
    let test_command = test_command_of(work);
    let headline = record
        .report
        .as_ref()
        .map(|r| r.headline.clone())
        .unwrap_or_default();
    let prompt = resolver(&ResolverPrompt {
        run_id: job.run_id,
        target_branch: job.target_branch,
        target_tip: tip,
        run_head: job.head,
        headline: &headline,
        conflicted: &recorded,
        test_command: test_command.as_deref(),
        into_run: job.direction == Direction::IntoRun,
    })?;

    let report_dir = dir.join(REPORT_SUBDIR);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&report_dir)
        .map_err(|e| format!("create {}: {e}", report_dir.display()))?;
    let unit_id = format!("{}-land{n}", job.run_id);
    log_line(
        dir,
        &format!(
            "resolver session {unit_id}: budget ${budget:.2}, {RESOLVER_CAP_MINUTES} min wall clock"
        ),
    );
    let spec = SessionSpec {
        runtime,
        session_dir: dir,
        work,
        report_dir: &report_dir,
        unit_id: &unit_id,
        prompt: &prompt,
        model: &record.model,
        budget_usd: budget,
        cap_minutes: RESOLVER_CAP_MINUTES,
        egress_allow: job.egress_allow,
        posture: &posture,
        credential: &credential,
        overlay: detect().overlay,
        home: &home,
        project: job.project,
        user_stop: job.user_stop,
        inbox: false,
        // klf C-14: the resolver is not asked to pause; its attempt may finish within
        // the pause grace and is then not landed.
        control: Some(job.control),
        pause_message: None,
    };
    let session = run_sandboxed_session(&spec, &mut |event| match event {
        SessionEvent::ScopeUnit(Some(unit)) => log_line(dir, &format!("scope unit {unit}")),
        SessionEvent::Notice(notice) => log_line(dir, notice),
        _ => {}
    });

    // C-23, D-08: the resolver's spend counts against the run, kept even when the
    // session failed to run.
    let session_spend = match &session {
        Ok(run) => run.spend_usd,
        Err(_) => spend_of_file(&dir.join(STREAM_FILE)),
    };
    record.spend_usd = Some(spent + session_spend);
    // However the session ended. Reads files only.
    let findings = git_relevant_planted(holder, work);
    note_findings(record, &place, &findings);
    // No message to join here; the end of the attempt writes the record again.
    let _ = persist(job.run_dir, record);
    let session = session.map_err(|e| format!("the resolver session could not run: {e}"))?;
    log_line(
        dir,
        &format!(
            "resolver ended: {:?}, exit {:?}, spend ${:.2}",
            session.end, session.rc, session_spend
        ),
    );
    match session.end {
        HostEnd::Exited => {}
        HostEnd::UserStop => return Err("the landing was stopped; nothing was merged".to_owned()),
        HostEnd::Killed { .. } => {
            return Err("the landing was killed; nothing was merged".to_owned())
        }
        HostEnd::Paused => return Err("the landing was paused; nothing was merged".to_owned()),
        HostEnd::WallClock => {
            return Err(format!(
                "the resolver hit its {RESOLVER_CAP_MINUTES} minute wall clock; nothing was merged"
            ))
        }
        HostEnd::SoftCap => {
            return Err("the resolver hit its spend limit; nothing was merged".to_owned())
        }
    }

    session.gone?;
    // C-15, in this order.
    let report_file = report_dir.join(REPORT_FILE);
    let report = match read_validated(&report_file) {
        Ok(report) => report,
        Err(why) => {
            let looked = report_file.symlink_metadata();
            let is_missing = matches!(looked, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
            return Err(if is_missing {
                "the resolver wrote no report".to_owned()
            } else {
                format!(
                    "the resolver's report was refused: {}",
                    clean_text(&why, 200)
                )
            });
        }
    };
    if report.status != ReportStatus::Done {
        return Err(format!(
            "the resolver's report says {}: {}",
            report.status.as_str(),
            clean_text(&report.headline, 200)
        ));
    }
    if report.verified.is_empty() {
        return Err("the resolver's report has no --verified item".to_owned());
    }
    own_clone_data(work).map_err(|why| format!("the resolver's clone cannot be read: {why}"))?;
    let (first, second) = match job.direction {
        Direction::IntoTarget => (tip, job.head),
        Direction::IntoRun => (job.head, tip),
    };
    let git = |args: &[&str]| push::git_in_clone(work, args, push::GIT_QUICK);
    if merge_of(&git, "HEAD", first, second)?.is_none() {
        return Err("the resolver did not commit a merge of the two heads it was given".to_owned());
    }
    let status = push::git_in_clone(
        work,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
        push::GIT_QUICK,
    );
    if !status.success || !status.stdout.is_empty() {
        return Err("the resolver left uncommitted or untracked changes".to_owned());
    }
    Ok(findings)
}

/// The final step (C-17, C-19, I-14): fetch the merge commit into the project by its id, ask
/// the project's own object for its parents, re-check the checkout, and fast-forward it
/// ([`fast_forward_checkout`]). Nothing is written into the land clone.
///
/// Before the branch moves the project gets the LFS objects of the landed commits, those of the
/// resolver included. What there is to say about them is returned beside the outcome, and is
/// in the text of one that failed.
///
/// `Err` means nothing landed and no retry helps.
fn fast_forward(
    land: &Land<'_>,
    work: &Path,
    label: &str,
    tip: &str,
    merge_sha: &str,
) -> Result<(Forwarded, Vec<String>), String> {
    let project = land.project;
    let not_fetched = |why: &str| format!("could not fetch the merge commit: {why}");
    let from = from_agent_clone(work).map_err(|why| not_fetched(&why))?;
    let args = fetch_from(from, merge_sha);
    let fetch = super::hooks::git_for_run(project, land.run_id, &args, push::GIT_FETCH);
    if !fetch.success {
        return Err(not_fetched(&fetch.last_error));
    }
    if rev_of(&pgit(
        project,
        &["rev-parse", "--verify", "--quiet", "FETCH_HEAD^{commit}"],
    ))
    .as_deref()
        != Some(merge_sha)
    {
        return Err("the fetched merge commit is not the one that was checked".to_owned());
    }
    arrived_whole(project, merge_sha).map_err(|why| format!("{why}; nothing was merged"))?;
    let git = |args: &[&str]| pgit(project, args);
    if merge_of(&git, merge_sha, tip, land.head)?.is_none() {
        return Err(
            "the commit that arrived in the project is not a merge of the target tip and the \
             run's head; nothing was merged"
                .to_owned(),
        );
    }

    if land.checked_out {
        let status = status_in(project, land.run_id);
        if !status.success {
            return Err(format!("git status failed: {}", status.last_error));
        }
        if !status.stdout.is_empty() {
            return Err(format!(
                "the checkout has uncommitted changes; the merge is kept in {label}"
            ));
        }
    }
    let stop = || land.stop_wanted();
    let mut clones = land.clones.to_vec();
    clones.push(work.to_path_buf());
    let carried = match super::lfs::carry(project, &clones, tip, merge_sha, &stop) {
        Ok(lines) => lines,
        Err(kind) => return Ok((Forwarded::Stopped(kind), Vec::new())),
    };
    let forwarded = if land.checked_out {
        fast_forward_checkout(
            project,
            land.run_dir,
            land.target_branch,
            tip,
            merge_sha,
            &stop,
        )
    } else {
        // o2r D-C, I-05: the branch is moved by `update-ref` with the expected old value.
        // A tip that changed, or a worktree that took the branch, refuses with nothing
        // changed; there is no retry.
        update_target(project, land.target_branch, merge_sha, tip, land.run_id)
    };
    match forwarded {
        Ok(Forwarded::HalfDone(text)) => {
            let text = with_lines(text, &carried);
            Ok((Forwarded::HalfDone(text), Vec::new()))
        }
        Ok(forwarded) => Ok((forwarded, carried)),
        Err(why) => Err(one_line(&with_lines(why, &carried))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_resolved_file_passes_and_a_leftover_marker_fails() {
        let dir = tempfile::TempDir::new().unwrap();
        let work = dir.path();
        fs::write(work.join("ok.txt"), "merged\nTitle\n=======\n").unwrap();
        fs::write(
            work.join("bad.txt"),
            "a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> b\n",
        )
        .unwrap();
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(first_unresolved(work, &names(&["ok.txt"])), None);
        let why = first_unresolved(work, &names(&["ok.txt", "bad.txt"])).unwrap();
        assert!(
            why.contains("bad.txt") && why.contains("conflict markers"),
            "{why}"
        );
        // A deleted file passes.
        assert_eq!(first_unresolved(work, &names(&["gone.txt"])), None);
    }

    #[test]
    fn a_name_that_is_not_utf8_is_never_clean() {
        let dir = tempfile::TempDir::new().unwrap();
        let why = first_unresolved(dir.path(), &["caf\u{FFFD}.txt".to_owned()]);
        assert_eq!(
            why.as_deref(),
            Some("file name is not UTF-8; resolve this merge by hand")
        );
    }

    #[test]
    fn an_unreadable_land_clone_is_never_clean() {
        let dir = tempfile::TempDir::new().unwrap();
        let why = first_unresolved(&dir.path().join("gone"), &["a.txt".to_owned()]);
        assert!(why.is_some(), "a missing clone passed as clean");
    }

    #[test]
    fn a_symlink_a_directory_and_an_escape_fail() {
        let dir = tempfile::TempDir::new().unwrap();
        let work = dir.path().join("w");
        fs::create_dir(&work).unwrap();
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, "x").unwrap();
        symlink(&outside, work.join("link.txt")).unwrap();
        fs::create_dir(work.join("sub")).unwrap();
        let one = |name: &str| first_unresolved(&work, &[name.to_owned()]).unwrap();
        assert!(one("link.txt").contains("not a regular file"));
        assert!(one("sub").contains("not a regular file"));
        assert!(one("../outside.txt").contains("not a path inside"));
        assert!(one("/etc/passwd").contains("not a path inside"));
        // A parent that is a symlink out of the clone is refused too.
        symlink(dir.path(), work.join("up")).unwrap();
        assert!(one("up/outside.txt").contains("not a path inside"));
    }

    #[test]
    fn a_file_over_the_cap_is_too_large_to_check() {
        let dir = tempfile::TempDir::new().unwrap();
        let big = fs::File::create(dir.path().join("big.txt")).unwrap();
        big.set_len(MARKER_READ_CAP + 1).unwrap();
        let why = first_unresolved(dir.path(), &["big.txt".to_owned()]).unwrap();
        assert!(why.contains("too large to check"), "{why}");
    }

    #[test]
    fn attempt_dirs_are_numbered_and_never_reused() {
        let run = tempfile::TempDir::new().unwrap();
        let (one, first) = claim_attempt(run.path()).unwrap();
        let (two, second) = claim_attempt(run.path()).unwrap();
        assert_eq!((one, two), (1, 2));
        assert!(first.is_dir() && second.is_dir());
        fs::remove_dir(&first).unwrap();
        // A removed number is still skipped only if it exists; the next free one is used.
        let (next, _) = claim_attempt(run.path()).unwrap();
        assert_eq!(next, 1, "the lowest free number, never an existing one");
    }
}
