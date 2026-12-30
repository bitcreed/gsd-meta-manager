//! Where a one-off run lives and what the host records about it (C-06, C-13, C-14).
//!
//! Layout: `<data_local_dir>/gsd-meta-manager/oneoff/<hash8(canonical project)>/`
//! holds one directory per run, `<run-id>/`, which holds `run.lock` (the per-run lock,
//! [`super::RUN_LOCK_FILE`]), `run.json` (this module's [`RunRecord`]), `stream.jsonl`,
//! `launch.log`, the clone `work/`, the agent's `report/` and the per-run config dir. Beside
//! `work/`, here and in each `land/<n>/`, the launcher writes `own-git.json` (what may lead out
//! of the clone's git data) and, when its history is cut, `own-shallow` (where).
//! Any number of runs may be live at once (quick 261103-hx7). A run dir made before
//! per-run locks has no `run.lock`; it is judged by the legacy per-project lock
//! ([`super::LOCK_FILE`], probed only) exactly as before ([`live_seen`]).
//!
//! Everything in `run.json` is host-written. The commit range, the commit count, the
//! changed files and the SUMMARY path are derived on the host from git
//! ([`summary_path_from`]); the agent never supplies them.

use std::path::PathBuf;
use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::cancel::{StopKind, StopRecord};
use super::merge::clean_text;
use super::report::{Report, ReportStatus, MAX_HEADLINE};
use super::{AgentOutcome, Mode, TaskSpec, ASIDE_SUFFIX, RUN_ID_PREFIX};

/// The record schema version.
pub const RECORD_SCHEMA: u32 = 1;
/// The most changed file names recorded.
pub const MAX_CHANGED_FILES: usize = 200;

/// Where a run is in its life, as the host last recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordStatus {
    Preparing,
    Running,
    Finished,
}

/// Where the final report came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportSource {
    /// The agent's own `report.json`, re-validated.
    Agent,
    /// Synthesized from the outcome; `reason` says why the agent's report was not used.
    Synthesized { reason: String },
}

/// How a run's work left the clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LandingKind {
    Merged,
    Pushed,
    /// The run's head was already an ancestor of its target branch when the host looked
    /// (a manual merge or fast-forward outside the tool; quick 261103-pd7, D-02).
    #[serde(rename = "already-landed")]
    AlreadyLanded,
}

impl LandingKind {
    /// Whether the run's work is on the target branch after this landing. Every reader of
    /// "landed-ness" goes through this instead of comparing against `Merged`.
    pub fn puts_work_on_target(self) -> bool {
        matches!(self, LandingKind::Merged | LandingKind::AlreadyLanded)
    }

    /// The word `task list` shows.
    pub fn as_str(self) -> &'static str {
        match self {
            LandingKind::Merged => "merged",
            LandingKind::Pushed => "pushed",
            LandingKind::AlreadyLanded => "already-landed",
        }
    }
}

/// How a merge landing got into the target branch (quick 261103-hx7, C-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeHow {
    /// The target was an ancestor of the run's head: the user's own `git merge --ff-only`.
    Ff,
    /// A clean `--no-ff` merge commit made by the host.
    Merge,
    /// A merge whose conflicts a sandboxed agent session resolved.
    Resolved,
}

impl MergeHow {
    /// The word `task status` and the TUI show.
    pub fn as_str(self) -> &'static str {
        match self {
            MergeHow::Ff => "ff",
            MergeHow::Merge => "merge",
            MergeHow::Resolved => "resolved",
        }
    }
}

/// The `tracking_note` words that say the branch existed and was removed (klf, I-06,
/// I-07).
pub const NOTE_DELETED_AFTER_LANDING: &str = "deleted after landing";
pub const NOTE_ALREADY_GONE: &str = "already gone at landing";
pub const NOTE_DELETED_BY_DISCARD: &str = "deleted by discard";
const BRANCH_GONE_NOTES: &[&str] = &[
    NOTE_DELETED_AFTER_LANDING,
    NOTE_ALREADY_GONE,
    NOTE_DELETED_BY_DISCARD,
];

/// A run's tracked branch as it is displayed (quick 261103-klf, C-17, I-05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchState {
    /// `gsd-oneoff/<id>` (no `refs/heads/`) at the run's head. `note` says why the branch
    /// is still there although the run landed; `None` for a run that has not landed.
    Tracked {
        name: String,
        head: Option<String>,
        note: Option<String>,
    },
    /// The branch existed and a landing or a discard removed it.
    Gone { why: String },
    /// Never tracked; `note` is the host's reason, if it kept one.
    Untracked { note: String },
}

/// One landing of the run's work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landing {
    pub kind: LandingKind,
    pub at: String,
    /// The branch merged into, or `<dest> <sha>` for a push.
    pub detail: String,
    /// How a merge landed; `None` for a push and for a landing recorded before
    /// quick 261103-hx7 (those were all fast-forwards).
    #[serde(default)]
    pub how: Option<MergeHow>,
    /// The commit the target branch was advanced to by a merge landing.
    #[serde(default)]
    pub merge_sha: Option<String>,
    /// The files that conflicted and were resolved (control-cleaned, capped).
    #[serde(default)]
    pub conflicted: Vec<String>,
    /// The resolver attempt dirs under the run dir (`land/<n>`).
    #[serde(default)]
    pub attempts: Vec<String>,
    /// The git range the landing advanced the target over, `<old>..<new>`: for a
    /// fast-forward `<checkout HEAD before>..<head>`, for a merge or resolved landing
    /// `<target tip>..<merge_sha>` (quick 261103-klf, C-15). `None` for a push and for
    /// a landing recorded before klf.
    #[serde(default)]
    pub range: Option<String>,
    /// The target branch's tip when an already-landed head was detected (quick
    /// 261103-pd7); `None` for every other landing.
    #[serde(default)]
    pub target_tip: Option<String>,
    /// The hooks of the project that a fast-forward of the checkout did not run, each with
    /// the reason.
    #[serde(default)]
    pub hooks_not_run: Vec<String>,
}

impl Landing {
    /// A landing with no merge facts (a push, or a fast-forward before they were kept).
    pub fn plain(kind: LandingKind, at: String, detail: String) -> Self {
        Landing {
            kind,
            at,
            detail,
            how: None,
            merge_sha: None,
            conflicted: Vec::new(),
            attempts: Vec::new(),
            range: None,
            target_tip: None,
            hooks_not_run: Vec::new(),
        }
    }
}

/// Why the latest merge landing of a run did not land (quick 261103-hx7, D-07, I-19).
/// Only the latest failure is kept; a later success clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandFailure {
    pub at: String,
    pub reason: String,
    #[serde(default)]
    pub conflicted: Vec<String>,
    /// Every attempt dir the landing made (`land/<n>`), kept on disk.
    #[serde(default)]
    pub attempts: Vec<String>,
    /// Set when the landing ended because the user stopped, killed or paused it
    /// (quick 261103-klf, I-15). The TUI's `u` and `task resume` read this, never the
    /// reason text.
    #[serde(default)]
    pub stop: Option<StopKind>,
}

/// The merge a `task resume --from master` made in the new run's clone before the agent
/// session (quick 261103-klf, C-11, I-20).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeMerge {
    /// `merge` (clean) or `resolved`; `None` when the merge could not be made.
    #[serde(default)]
    pub how: Option<MergeHow>,
    /// The branch merged in (the checkout's branch at resume time).
    pub branch: String,
    /// The merge commit, which became the new run's `base`.
    #[serde(default)]
    pub merge_sha: Option<String>,
    #[serde(default)]
    pub conflicted: Vec<String>,
    /// The resolver attempt dirs under the new run dir (`land/<n>`).
    #[serde(default)]
    pub attempts: Vec<String>,
    /// Why the merge failed; the run then ended `failed` before the agent session.
    #[serde(default)]
    pub failure: Option<String>,
}

/// That a run's clone and bulky files were removed, and why (quick 261103-o2r, D-A,
/// I-03). Written to `run.json` BEFORE anything is deleted, so a record with it set
/// always lands from the tracked branch and a later scan can finish an interrupted slim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pruned {
    pub at: String,
    pub note: String,
}

/// A clone that outlived its run, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptClone {
    /// Its place in the run's folder: `work`, or `land/<n>/work` for a conflict resolver's.
    /// One that could not get its name back after it was set aside is `work.aside` there.
    pub clone: String,
    pub reason: String,
}

/// Where a run's work lands (quick 261103-o2r, D-C): the branch HEAD pointed at when it
/// was dispatched, or what a record written before that says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LandTarget {
    /// The branch the project's HEAD pointed at on dispatch.
    Branch(String),
    /// Dispatched on a detached HEAD at `tip`: landing needs `--into <branch>`.
    Detached { tip: String },
    /// A record from before the target was recorded: the checkout's current branch.
    Legacy,
}

/// The sandbox posture the run had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxRecord {
    pub posture: String,
    #[serde(default)]
    pub missing: Vec<String>,
}

/// `run.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub schema: u32,
    pub run_id: String,
    pub alias: String,
    pub project: PathBuf,
    pub mode: Mode,
    pub task: TaskSpec,
    pub runtime: String,
    pub model: String,
    pub max_budget_usd: f64,
    pub cap_minutes: f64,
    #[serde(default)]
    pub sandbox: Option<SandboxRecord>,
    #[serde(default)]
    pub scope_unit: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    pub branch: String,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    pub status: RecordStatus,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub outcome: Option<AgentOutcome>,
    #[serde(default)]
    pub report: Option<Report>,
    #[serde(default)]
    pub report_source: Option<ReportSource>,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub commits: Option<u32>,
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub summary_path: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub landed: Vec<Landing>,
    /// The soft spend cap in force when the run ended or as last set (quick 261103-gt1).
    #[serde(default)]
    pub soft_cap_usd: Option<f64>,
    /// When the spend estimate first reached the soft cap.
    #[serde(default)]
    pub soft_cap_hit_at: Option<String>,
    /// The full ref (`refs/heads/gsd-oneoff/<run-id>`) the host tracks the run's work
    /// under in the user's project, when it was made at finish or already matched
    /// (quick 261103-hx7, C-05, C-06).
    #[serde(default)]
    pub tracked_branch: Option<String>,
    /// Why there is no tracked branch, why it was refused, or why it outlived a landing.
    #[serde(default)]
    pub tracking_note: Option<String>,
    /// The run's spend in notional dollars: the session's estimate at finish plus every
    /// conflict resolver's (quick 261103-hx7, C-23, I-17). `None` for a record written
    /// before it was kept; the landing folds it once from `stream.jsonl`.
    #[serde(default)]
    pub spend_usd: Option<f64>,
    /// Why the latest merge landing failed, if it did.
    #[serde(default)]
    pub land_failure: Option<LandFailure>,
    /// How the user stopped, killed or paused the run, if they did (klf, C-07).
    #[serde(default)]
    pub stop: Option<StopRecord>,
    /// The run this one continues (klf, C-09): set on the NEW record of a resume.
    #[serde(default)]
    pub resumed_from: Option<String>,
    /// The run that continues this one: set on the OLD record, under its land lock.
    #[serde(default)]
    pub resumed_by: Option<String>,
    /// The master merge of a `--from master` resume (klf, C-11).
    #[serde(default)]
    pub resume_merge: Option<ResumeMerge>,
    /// The branch the project's HEAD pointed at when the run was dispatched (short name
    /// from `symbolic-ref`); `None` on a detached HEAD and on a record from before
    /// quick 261103-o2r. A resume inherits the old run's value.
    #[serde(default)]
    pub dispatch_branch: Option<String>,
    /// The commit the clone started from at dispatch. `None` marks a legacy record.
    #[serde(default)]
    pub dispatch_tip: Option<String>,
    /// The project's HEAD was detached at dispatch.
    #[serde(default)]
    pub dispatch_detached: bool,
    /// Set once the clone and the bulky files were removed (o2r, D-A).
    #[serde(default)]
    pub pruned: Option<Pruned>,
    /// The clones the last look at this run kept, because something in them is saved
    /// nowhere else. A clone that is on disk but not named here was not looked at.
    #[serde(default)]
    pub kept: Vec<KeptClone>,
    /// Why git gave no answer about the run's work when the run was settled. What the record
    /// says of head, commits and changed files is not known to be true then, and the next
    /// scan asks again.
    #[serde(default)]
    pub unsettled: Option<String>,
}

impl RunRecord {
    /// A fresh `preparing` record.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        run_id: &str,
        alias: &str,
        project: PathBuf,
        mode: Mode,
        task: TaskSpec,
        runtime: &str,
        model: &str,
        max_budget_usd: f64,
        cap_minutes: f64,
        now: DateTime<Utc>,
    ) -> Self {
        RunRecord {
            schema: RECORD_SCHEMA,
            run_id: run_id.to_owned(),
            alias: alias.to_owned(),
            project,
            mode,
            task,
            runtime: runtime.to_owned(),
            model: model.to_owned(),
            max_budget_usd,
            cap_minutes,
            sandbox: None,
            scope_unit: None,
            base: None,
            branch: format!("{}{run_id}", super::BRANCH_PREFIX),
            started_at: rfc3339(now),
            ended_at: None,
            status: RecordStatus::Preparing,
            exit_code: None,
            outcome: None,
            report: None,
            report_source: None,
            head: None,
            commits: None,
            changed_files: Vec::new(),
            summary_path: None,
            warnings: Vec::new(),
            landed: Vec::new(),
            soft_cap_usd: None,
            soft_cap_hit_at: None,
            tracked_branch: None,
            tracking_note: None,
            spend_usd: None,
            land_failure: None,
            stop: None,
            resumed_from: None,
            resumed_by: None,
            resume_merge: None,
            dispatch_branch: None,
            dispatch_tip: None,
            dispatch_detached: false,
            pruned: None,
            kept: Vec::new(),
            unsettled: None,
        }
    }

    /// Why nobody knows yet what the run made, `None` when that is known. Whoever wants to
    /// land, push, resume or delete its work waits for the next scan then. An older record of
    /// a run that has not landed can have a head and a base without a count.
    pub fn unknown_work(&self) -> Option<String> {
        if let Some(why) = &self.unsettled {
            return Some(format!("git gave no answer: {why}"));
        }
        let not_counted = self.head.is_some()
            && self.commits.is_none()
            && self.base.is_some()
            && self.pruned.is_none()
            && self.landed.is_empty();
        not_counted.then(|| "its commits were not counted".to_owned())
    }

    /// How many commits the run made, for people.
    pub fn commits_text(&self) -> String {
        match self.commits {
            Some(n) => format!("{n} commit(s)"),
            None => "commits not counted".to_owned(),
        }
    }

    /// Where this run's work lands (quick 261103-o2r, D-C). A record without a
    /// `dispatch_tip` is legacy and lands into the checkout's branch as it always did.
    pub fn land_target(&self) -> LandTarget {
        match (&self.dispatch_tip, &self.dispatch_branch) {
            (None, _) => LandTarget::Legacy,
            (Some(_), Some(branch)) if !self.dispatch_detached => {
                LandTarget::Branch(branch.clone())
            }
            (Some(tip), _) => LandTarget::Detached { tip: tip.clone() },
        }
    }

    /// The land target as it is displayed, without the arrow: `main`,
    /// `detached @<sha7>` or `checked-out branch (legacy)`.
    pub fn land_target_text(&self) -> String {
        match self.land_target() {
            LandTarget::Branch(branch) => branch,
            LandTarget::Detached { tip } => format!("detached @{}", &tip[..tip.len().min(7)]),
            LandTarget::Legacy => "checked-out branch (legacy)".to_owned(),
        }
    }

    /// The latest merge landing that made a merge commit (a clean `merge` or a
    /// `resolved` one) and recorded its sha: the commit the TUI's `d` diffs against its
    /// first parent (quick 261103-hx7, D-06, C-30).
    pub fn last_merge_landing(&self) -> Option<&Landing> {
        self.landed.iter().rev().find(|l| {
            l.kind == LandingKind::Merged
                && matches!(l.how, Some(MergeHow::Merge | MergeHow::Resolved))
                && l.merge_sha.is_some()
        })
    }

    /// What the record says about the run's tracked branch, normalised for display
    /// (quick 261103-klf, C-17, I-05). An old record whose merge landing deleted the
    /// branch still carries the ref; that reads as gone here, so no migration rewrite
    /// is needed. A landing that could not delete the branch leaves the ref with a note
    /// that says why, and that reads as tracked. Every display uses this, never the raw
    /// field.
    pub fn branch_state(&self) -> BranchState {
        let landed = self.landed.iter().any(|l| l.kind.puts_work_on_target());
        if let (None, Some(why)) = (&self.tracked_branch, self.unknown_work()) {
            return BranchState::Untracked {
                note: asked_again(why),
            };
        }
        match &self.tracked_branch {
            Some(_) if landed && self.tracking_note.is_none() => BranchState::Gone {
                why: "deleted after landing".to_owned(),
            },
            Some(reference) => BranchState::Tracked {
                name: reference
                    .strip_prefix("refs/heads/")
                    .unwrap_or(reference)
                    .to_owned(),
                head: self.head.clone(),
                note: self.tracking_note.clone().filter(|_| landed),
            },
            None => match self.tracking_note.as_deref() {
                Some(note) if BRANCH_GONE_NOTES.contains(&note) => BranchState::Gone {
                    why: note.to_owned(),
                },
                Some(note) => BranchState::Untracked {
                    note: note.to_owned(),
                },
                None if landed => BranchState::Gone {
                    why: "deleted after landing".to_owned(),
                },
                None => BranchState::Untracked {
                    note: String::new(),
                },
            },
        }
    }

    /// The sha of the latest push landing, if any.
    pub fn last_pushed_sha(&self) -> Option<String> {
        self.landed
            .iter()
            .rev()
            .find(|l| l.kind == LandingKind::Pushed)
            .and_then(|l| l.detail.split_whitespace().nth(1).map(str::to_owned))
    }
}

/// `why` nobody knows yet what a run made, and when that is asked again.
pub(crate) fn asked_again(why: String) -> String {
    format!("{why}; the next `task list` asks again")
}

/// `now` as RFC 3339 to the second.
pub fn rfc3339(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

static SUMMARY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\.planning/quick/(?P<dir>[A-Za-z0-9][A-Za-z0-9._-]*)/(?P<id>[A-Za-z0-9][A-Za-z0-9._-]*)-SUMMARY\.md$",
    )
    .expect("static regex")
});

/// The SUMMARY path among `changes` (`(status letter, path)` from
/// `git diff --name-status`), per I-5: a path `.planning/quick/<dir>/<id>-SUMMARY.md`
/// whose `<dir>` starts with `<id>-`. Only added (`A`) and modified (`M`) paths count;
/// an added one beats a modified one, and among equals the last in byte order wins.
pub fn summary_path_from(changes: &[(char, String)]) -> Option<String> {
    changes
        .iter()
        .filter(|(status, _)| matches!(status, 'A' | 'M'))
        .filter(|(_, path)| {
            SUMMARY_RE.captures(path).is_some_and(|caps| {
                let id = &caps["id"];
                caps["dir"].starts_with(&format!("{id}-"))
            })
        })
        .max_by(|a, b| (a.0 == 'A', a.1.as_bytes()).cmp(&(b.0 == 'A', b.1.as_bytes())))
        .map(|(_, path)| path.clone())
}

static RUN_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^oneoff-[0-9]{8}-[0-9]{6}(-[0-9]{1,4})?$").expect("static regex")
});

/// The run id minted at `now` (UTC): `oneoff-YYYYMMDD-HHMMSS` (I-2). The caller adds
/// `-2`, `-3`... on a collision.
pub fn mint_run_id(now: DateTime<Utc>) -> String {
    format!("{RUN_ID_PREFIX}{}", now.format("%Y%m%d-%H%M%S"))
}

/// Whether `id` is a one-off run id (one safe path component, T-f5y-10).
pub fn valid_oneoff_run_id(id: &str) -> bool {
    RUN_ID_RE.is_match(id)
}

/// When the run `id` was started, as its id says.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn started_at_of(id: &str) -> Option<chrono::DateTime<Utc>> {
    let stamp = id.get("oneoff-".len().."oneoff-YYYYMMDD-HHMMSS".len())?;
    let at = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    Some(at.and_utc())
}

/// `text` cut to `max` characters, with control characters replaced by spaces.
fn fit(text: &str, max: usize) -> String {
    let cleaned = clean_text(text, usize::MAX);
    if cleaned.chars().count() <= max {
        return cleaned;
    }
    let mut cut: String = cleaned.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// The report a run without a valid agent report ends with (C-14, I-6). It passes
/// [`Report::validate`].
pub fn synthesize(outcome: &AgentOutcome, max_budget_usd: f64, cap_minutes: f64) -> Report {
    let (status, headline) = match outcome {
        AgentOutcome::Finished => (
            ReportStatus::Partial,
            "The agent finished without reporting; check the commits".to_owned(),
        ),
        AgentOutcome::Failed { detail } => (
            ReportStatus::Failed,
            format!("The run failed without a report: {detail}"),
        ),
        AgentOutcome::RateLimited { detail } => (
            ReportStatus::Blocked,
            format!("Rate limited before the agent reported: {detail}"),
        ),
        AgentOutcome::OverBudget => (
            ReportStatus::Failed,
            format!("The run hit its ${max_budget_usd:.2} spend ceiling before reporting"),
        ),
        AgentOutcome::TimedOut => (
            ReportStatus::Failed,
            format!("The run hit its {cap_minutes} min wall clock before reporting"),
        ),
        AgentOutcome::Stopped => (
            ReportStatus::Failed,
            "The run was stopped before the agent reported".to_owned(),
        ),
        AgentOutcome::Paused => (
            ReportStatus::Partial,
            "The run was paused before the agent reported".to_owned(),
        ),
        AgentOutcome::Killed => (
            ReportStatus::Failed,
            "The run was killed before the agent reported".to_owned(),
        ),
        AgentOutcome::Crashed { detail } => (
            ReportStatus::Failed,
            format!("The launcher died before the run finished: {detail}"),
        ),
    };
    let headline = fit(&headline, MAX_HEADLINE);
    Report::validate(status, &headline, &[], &[], &[]).unwrap_or_else(|_| {
        Report::validate(status, outcome.word(), &[], &[], &[])
            .expect("a fixed one-word headline is valid")
    })
}

/// What the per-project lock says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockSeen {
    /// Held by the run with this id.
    HeldBy(String),
    /// Nothing holds it.
    Free,
    /// The probe could not tell.
    Unknown,
}

/// Whether a run is live, derived from its record and the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveState {
    Preparing,
    Running,
    Finished,
    /// The record says live but nothing holds the lock: the daemon is gone.
    Crashed,
    /// The lock could not be probed. Never treated as finished.
    Unknown,
}

impl LiveState {
    /// Whether the run may still be live (landing and discard are refused).
    pub fn may_be_live(self) -> bool {
        matches!(
            self,
            LiveState::Preparing | LiveState::Running | LiveState::Unknown
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LiveState::Preparing => "preparing",
            LiveState::Running => "running",
            LiveState::Finished => "finished",
            LiveState::Crashed => "crashed",
            LiveState::Unknown => "unknown",
        }
    }
}

/// The live state of `record` given what the lock says (pure).
pub fn derive_live(record: &RunRecord, seen: &LockSeen) -> LiveState {
    match seen {
        LockSeen::Unknown => LiveState::Unknown,
        LockSeen::HeldBy(id) if *id == record.run_id => match record.status {
            RecordStatus::Preparing => LiveState::Preparing,
            // The lock is released last, so a finished record under a held lock is
            // still wrapping up.
            RecordStatus::Running | RecordStatus::Finished => LiveState::Running,
        },
        LockSeen::HeldBy(_) | LockSeen::Free => match record.status {
            RecordStatus::Finished => LiveState::Finished,
            RecordStatus::Preparing | RecordStatus::Running => LiveState::Crashed,
        },
    }
}

/// The latest run of a project as the TUI and `task status` see it.
#[derive(Debug, Clone, PartialEq)]
pub struct OneoffView {
    pub record: RunRecord,
    pub live: LiveState,
    pub run_dir: PathBuf,
    /// A landing of this run is in progress: its `land.lock` is held (or could not be
    /// probed, which is never read as free) (quick 261103-hx7, I-21).
    pub landing: bool,
    /// The resolver attempt dirs `land/<n>` that exist, ascending (D-08, C-25).
    pub land_attempts: Vec<u32>,
    /// The clones on disk, named as in [`KeptClone::clone`].
    pub clones: Vec<String>,
    /// The SUMMARY.md the TUI may open (T-f5y-13): `<run-dir>/work/<summary_path>`,
    /// checked off the render thread to be a regular file whose canonical path sits
    /// under the clone. `None` when there is no such file.
    pub summary_file: Option<PathBuf>,
    /// The run named by `resumed_by` still stands for this one, so this one is not resumed
    /// again. Judged by the loader, off the render thread.
    pub successor_blocks: bool,
}

impl OneoffView {
    /// The clones of a run that no longer runs and is not being landed, each with why it is
    /// still there.
    pub fn kept_clones(&self) -> Vec<KeptClone> {
        if self.live.may_be_live() || self.landing {
            return Vec::new();
        }
        let not_looked_at = if self.record.landed.is_empty() && self.record.pruned.is_none() {
            "the run has not landed yet"
        } else {
            "nobody has checked yet that everything in it is saved elsewhere"
        };
        let reason = |clone: &String| {
            // The reason names both when the name of a clone that was set aside is taken.
            let name = clone.strip_suffix(ASIDE_SUFFIX).unwrap_or(clone);
            let recorded = self.record.kept.iter().find(|kept| kept.clone == name);
            recorded.map_or(not_looked_at, |kept| kept.reason.as_str())
        };
        self.clones
            .iter()
            .map(|clone| KeptClone {
                clone: clone.clone(),
                reason: reason(clone).to_owned(),
            })
            .collect()
    }
}

/// A run folder whose record is missing or cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFolder {
    pub id: String,
    pub path: PathBuf,
    /// Why it is not listed as a run.
    pub reason: String,
}

/// The command that shows the run `run_id` of `alias`, to be pasted into a shell.
pub fn status_command(alias: &str, run_id: &str) -> String {
    use crate::launch_target::shell_word;
    format!(
        "gsd-meta-manager task status {} --run-id {}",
        shell_word(alias),
        shell_word(run_id)
    )
}

/// The command that lists the runs of `alias` and scans them first, to be pasted into a shell.
pub fn list_command(alias: &str) -> String {
    let alias = crate::launch_target::shell_word(alias);
    format!("gsd-meta-manager task list {alias}")
}

/// The command that removes the run `run_id` of `alias`, to be pasted into a shell.
pub fn discard_command(alias: &str, run_id: &str) -> String {
    use crate::launch_target::shell_word;
    format!(
        "gsd-meta-manager task land discard {} {}",
        shell_word(alias),
        shell_word(run_id)
    )
}

/// [`discard_command`] with the owner's word that the processes `unrelated`, each by its name
/// and pid as the refusal named it, have nothing to do with the run.
pub fn discard_despite_command(alias: &str, run_id: &str, unrelated: &[String]) -> String {
    let mut command = discard_command(alias, run_id);
    for process in unrelated {
        command.push_str(" --unrelated-process ");
        command.push_str(&crate::launch_target::shell_word(process));
    }
    command
}

/// The newest runs the Driver tab reads and lists. An older run is listed too while it
/// still has a clone.
pub const ONEOFF_RUNS_LISTED: usize = 20;

/// What the Driver tab's one-off status line counts (quick 261103-hx7, C-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunCounts {
    /// Runs that may still be live.
    pub running: usize,
    /// Runs with a landing in progress.
    pub landing: usize,
    /// Finished runs with commits that no merge has landed yet.
    pub to_land: usize,
    /// Every run counted.
    pub total: usize,
}

impl RunCounts {
    /// `one-offs: 2 running, 1 to land (T)`, zero parts omitted; `3 finished` when
    /// there is nothing else to say.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if self.running > 0 {
            parts.push(format!("{} running", self.running));
        }
        if self.landing > 0 {
            parts.push(format!("{} landing", self.landing));
        }
        if self.to_land > 0 {
            parts.push(format!("{} to land", self.to_land));
        }
        if parts.is_empty() {
            parts.push(format!("{} finished", self.total));
        }
        format!("one-offs: {} (T)", parts.join(", "))
    }
}

/// The counts of `runs` (pure). A run is *to land* when it is not live, has a head and
/// commits, or nobody knows yet whether it has, has no merge landing recorded and is not
/// being landed right now.
pub fn run_counts(runs: &[OneoffView]) -> RunCounts {
    let mut counts = RunCounts {
        running: 0,
        landing: 0,
        to_land: 0,
        total: runs.len(),
    };
    for view in runs {
        if view.live.may_be_live() {
            counts.running += 1;
        } else if view.landing {
            counts.landing += 1;
        } else if (view.record.unknown_work().is_some()
            || view.record.head.is_some() && view.record.commits.is_some_and(|n| n > 0))
            // klf C-09: a run another run continues is landed through its successor.
            && view.record.resumed_by.is_none()
            && !view
                .record
                .landed
                .iter()
                .any(|l| l.kind.puts_work_on_target())
        {
            counts.to_land += 1;
        }
    }
    counts
}

/// Why a run could not be picked (quick 261103-hx7, I-03).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPick {
    /// The project has no run at all.
    NoRuns,
    /// The id is not a run of this project (or is not a run id).
    NotFound(String),
    /// The run's directory is there, but its record cannot be read: the id and why.
    Unreadable(String, String),
    /// Several runs may be live and no id was given: the live ids, newest first.
    SeveralLive(Vec<String>),
}

impl RunPick {
    /// The refusal without a verb (the ids are the host's own validated names, a
    /// user-given one is escaped by its debug form).
    pub fn detail(&self) -> String {
        match self {
            RunPick::NoRuns => "this project has no one-off runs".to_owned(),
            RunPick::NotFound(id) => format!("no one-off run {id:?} for this project"),
            RunPick::Unreadable(id, why) => {
                format!("the record of one-off run {id} cannot be read: {why}")
            }
            RunPick::SeveralLive(ids) => format!(
                "several one-offs may be live; pass --run-id: {}",
                ids.join(", ")
            ),
        }
    }

    /// The refusal as one line for `verb`.
    pub fn message(&self, verb: &str) -> String {
        format!("{verb}: {}", self.detail())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use self::fs_store::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod fs_store {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use crate::atomic_file::write_atomic;
    use crate::driver::lock::{probe_at, read_holder_at, LockProbe};
    use crate::driverctl::serve::hash8;
    use crate::state_reader::driver_frontmatter::read_run_file_capped;

    use super::{
        derive_live, summary_path_from, valid_oneoff_run_id, LockSeen, OneoffView, RecordStatus,
        RunFolder, RunPick, RunRecord, ONEOFF_RUNS_LISTED,
    };
    use crate::oneoff::removal::{is_real_dir, step};
    use crate::oneoff::{
        ASIDE_DIR, KEPT_SUMMARY_FILE, LAND_DIR, LAND_LOCK_FILE, LOCK_FILE, RUN_FILE, RUN_LOCK_FILE,
        WORK_DIR,
    };

    /// `dirs::data_local_dir()/gsd-meta-manager/oneoff`, or `None` without a data dir.
    /// Never a `/tmp` fallback.
    pub fn oneoff_root() -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(root) = TEST_ROOT.with_borrow(Clone::clone) {
            return Some(root);
        }
        dirs::data_local_dir().map(|d| d.join("gsd-meta-manager").join("oneoff"))
    }

    #[cfg(test)]
    thread_local! {
        static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Point [`oneoff_root`] at a scratch directory for the calls of this thread.
    #[cfg(test)]
    pub(crate) fn set_test_root(root: Option<PathBuf>) {
        TEST_ROOT.set(root);
    }

    /// `<root>/<hash8(canonical project)>`.
    pub fn project_dir_in(root: &Path, canonical_project: &Path) -> PathBuf {
        root.join(hash8(canonical_project))
    }

    /// The per-project lock under `project_dir`.
    pub fn lock_path(project_dir: &Path) -> PathBuf {
        project_dir.join(LOCK_FILE)
    }

    /// The per-run lock inside `run_dir` (quick 261103-hx7, C-01).
    pub fn run_lock_path(run_dir: &Path) -> PathBuf {
        run_dir.join(RUN_LOCK_FILE)
    }

    /// What the lock that judges the run in `run_dir` says (I-02): its own `run.lock`
    /// when that exists, otherwise the LEGACY per-project lock under `project_dir`, so a
    /// run dir made before per-run locks reads exactly as it did.
    pub fn live_seen(project_dir: &Path, run_dir: &Path) -> LockSeen {
        let own = run_lock_path(run_dir);
        if fs::symlink_metadata(&own).is_ok() {
            probe(&own)
        } else {
            probe(&lock_path(project_dir))
        }
    }

    /// The lock file [`live_seen`] judges the run in `run_dir` by: the same choice,
    /// for callers that must signal the holder (`stop`).
    pub fn live_lock_path(project_dir: &Path, run_dir: &Path) -> PathBuf {
        let own = run_lock_path(run_dir);
        if fs::symlink_metadata(&own).is_ok() {
            own
        } else {
            lock_path(project_dir)
        }
    }

    /// Write `record` to `<run_dir>/run.json` atomically, 0600.
    pub fn write_record(run_dir: &Path, record: &RunRecord) -> io::Result<()> {
        let mut rendered = serde_json::to_vec_pretty(record)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        rendered.push(b'\n');
        step("write run.json");
        write_atomic(&run_dir.join(RUN_FILE), &rendered, 0o600)
    }

    /// Read `<run_dir>/run.json` capped (symlinks refused).
    pub fn read_record(run_dir: &Path) -> Result<RunRecord, String> {
        let path = run_dir.join(RUN_FILE);
        let bytes = read_run_file_capped(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Sort key: the timestamp, then the numeric collision suffix.
    fn run_id_order(id: &str) -> (String, u32) {
        let base: String = id.chars().take("oneoff-YYYYMMDD-HHMMSS".len()).collect();
        let n = id
            .get(base.len()..)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|n| n.parse().ok())
            .unwrap_or(1);
        (base, n)
    }

    /// What the lock at `lock` says.
    pub fn probe(lock: &Path) -> LockSeen {
        match probe_at(lock) {
            LockProbe::Held => match read_holder_at(lock) {
                Some(holder) => LockSeen::HeldBy(holder.run_id),
                None => LockSeen::Unknown,
            },
            LockProbe::Free | LockProbe::Absent => LockSeen::Free,
            LockProbe::Unknown(_) => LockSeen::Unknown,
        }
    }

    /// The project dir of `project` under the one-off root, `None` without a data dir
    /// or when `project` cannot be canonicalized.
    pub fn project_dir_for(project: &Path) -> Option<PathBuf> {
        let canonical = fs::canonicalize(project).ok()?;
        Some(project_dir_in(&oneoff_root()?, &canonical))
    }

    /// `<work>/<rel>` when `rel` has the SUMMARY shape and names a regular file (never a
    /// symlink) whose canonical path sits under the canonical clone `work`, otherwise the
    /// copy in `run_dir`.
    pub fn verified_summary(run_dir: &Path, work: &Path, rel: &str) -> Option<PathBuf> {
        summary_path_from(&[('A', rel.to_owned())])?;
        let candidate = work.join(rel);
        let Ok(meta) = fs::symlink_metadata(&candidate) else {
            // o2r D-A: with the clone gone the slimmed run keeps a copy of its SUMMARY.
            return kept_summary(run_dir);
        };
        if !meta.file_type().is_file() {
            return None;
        }
        let canonical = fs::canonicalize(&candidate).ok()?;
        let root = fs::canonicalize(work).ok()?;
        canonical.starts_with(&root).then_some(candidate)
    }

    /// The SUMMARY copy a slimmed run keeps (`<run-dir>/summary.md`): a regular file,
    /// never a symlink (quick 261103-o2r, D-A).
    pub fn kept_summary(run_dir: &Path) -> Option<PathBuf> {
        let path = run_dir.join(KEPT_SUMMARY_FILE);
        fs::symlink_metadata(&path)
            .ok()
            .filter(|m| m.file_type().is_file())
            .map(|_| path)
    }

    /// The view of one run, or why there is none: [`RunPick::NotFound`] for an invalid id
    /// or a missing directory, [`RunPick::Unreadable`] for a directory whose record cannot
    /// be read.
    pub fn load_view(project_dir: &Path, run_id: &str) -> Result<OneoffView, RunPick> {
        if !valid_oneoff_run_id(run_id) {
            return Err(RunPick::NotFound(run_id.to_owned()));
        }
        let run_dir = project_dir.join(run_id);
        let record = read_record(&run_dir).map_err(|why| {
            if fs::symlink_metadata(&run_dir).is_ok() {
                RunPick::Unreadable(run_id.to_owned(), why)
            } else {
                RunPick::NotFound(run_id.to_owned())
            }
        })?;
        let live = derive_live(&record, &live_seen(project_dir, &run_dir));
        let summary_file = record
            .summary_path
            .as_deref()
            .and_then(|rel| verified_summary(&run_dir, &run_dir.join(WORK_DIR), rel));
        let landing = landing_held(&run_dir);
        let land_attempts = land_attempts_of(&run_dir);
        let clones = clones_in(&run_dir, &land_attempts);
        let successor_blocks = successor_blocks(project_dir, &record);
        Ok(OneoffView {
            record,
            live,
            run_dir,
            landing,
            land_attempts,
            clones,
            summary_file,
            successor_blocks,
        })
    }

    /// Whether the run that `old` was resumed as still stands for it, so that `old` cannot
    /// be resumed again (I-18). It does while it starts, runs or holds work. It does not
    /// once it is gone, failed its resume merge or finished without a recorded head: such
    /// a run can be neither landed nor resumed, and must not strand its predecessor. While
    /// git has yet to say whether there is a head, it does.
    ///
    /// A successor whose record cannot be read blocks as long as its directory exists,
    /// because a new run claims its directory before it writes the record. That ends by
    /// itself: a start that fails clears `resumed_by`, and the scan removes the directory
    /// a killed starter left behind.
    ///
    /// Reads the one record only, never a view, so a chain or a cycle of resumed runs is
    /// not followed.
    fn successor_blocks(project_dir: &Path, old: &RunRecord) -> bool {
        let Some(id) = old
            .resumed_by
            .as_deref()
            .filter(|id| valid_oneoff_run_id(id))
        else {
            return false;
        };
        let run_dir = project_dir.join(id);
        match read_record(&run_dir) {
            Ok(next) => {
                let merge_failed = next
                    .resume_merge
                    .as_ref()
                    .is_some_and(|m| m.failure.is_some());
                let ended_empty = next.status == RecordStatus::Finished
                    && next.head.is_none()
                    && next.unsettled.is_none();
                !merge_failed && !ended_empty
            }
            Err(_) => fs::symlink_metadata(&run_dir).is_ok(),
        }
    }

    /// [`load_view`] for a caller that does not need the reason.
    pub fn read_view(project_dir: &Path, run_id: &str) -> Option<OneoffView> {
        load_view(project_dir, run_id).ok()
    }

    /// How many links a walk over a resume chain follows at most (quick 261103-qqm, I-07).
    pub const MAX_RESUME_CHAIN: usize = 32;

    /// The runs that continue `record`, in chain order (qqm, I-07): `resumed_by`, then
    /// that run's `resumed_by`, and so on. Each link is confirmed from both sides (the
    /// next record's `resumed_from` names the run it was reached from). The walk stops at
    /// a missing or unreadable record (a discarded successor), at a link that is not
    /// confirmed, at an id seen before and after [`MAX_RESUME_CHAIN`] links. Ids reach
    /// the filesystem only through [`read_view`], which validates them.
    pub fn resume_successors(project_dir: &Path, record: &RunRecord) -> Vec<RunRecord> {
        let mut seen: Vec<String> = vec![record.run_id.clone()];
        let mut found: Vec<RunRecord> = Vec::new();
        let mut next = record.resumed_by.clone();
        let mut from = record.run_id.clone();
        while let Some(id) = next {
            if found.len() >= MAX_RESUME_CHAIN || seen.contains(&id) {
                break;
            }
            let Some(view) = read_view(project_dir, &id) else {
                break;
            };
            if view.record.run_id != id || view.record.resumed_from.as_deref() != Some(&from) {
                break;
            }
            seen.push(id.clone());
            next = view.record.resumed_by.clone();
            from = id;
            found.push(view.record);
        }
        found
    }

    /// The runs `record` continues, the immediate predecessor first (qqm, I-07): the
    /// same bounded walk through `resumed_from`, each predecessor's `resumed_by` naming
    /// the run it was reached from.
    pub fn resume_predecessors(project_dir: &Path, record: &RunRecord) -> Vec<OneoffView> {
        let mut seen: Vec<String> = vec![record.run_id.clone()];
        let mut found: Vec<OneoffView> = Vec::new();
        let mut next = record.resumed_from.clone();
        let mut child = record.run_id.clone();
        while let Some(id) = next {
            if found.len() >= MAX_RESUME_CHAIN || seen.contains(&id) {
                break;
            }
            let Some(view) = read_view(project_dir, &id) else {
                break;
            };
            if view.record.run_id != id || view.record.resumed_by.as_deref() != Some(&child) {
                break;
            }
            seen.push(id.clone());
            next = view.record.resumed_from.clone();
            child = id;
            found.push(view);
        }
        found
    }

    /// Whether the run's `land.lock` is held. A lock that cannot be probed counts as
    /// held, never as free (the same rule as `land::landing_in_progress`).
    fn landing_held(run_dir: &Path) -> bool {
        matches!(
            probe_at(&run_dir.join(LAND_LOCK_FILE)),
            LockProbe::Held | LockProbe::Unknown(_)
        )
    }

    /// The numbered attempt dirs under `<run_dir>/land`, ascending. Symlinks and
    /// non-numeric names are ignored.
    pub fn land_attempts_of(run_dir: &Path) -> Vec<u32> {
        let mut found: Vec<u32> = fs::read_dir(run_dir.join(LAND_DIR))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|name| name.parse::<u32>().ok())
            .collect();
        found.sort_unstable();
        found
    }

    /// The clones in `run_dir`: its own and those of the resolver `attempts`, each under the
    /// names it has. Two are there when the name of one that was set aside was taken again.
    fn clones_in(run_dir: &Path, attempts: &[u32]) -> Vec<String> {
        let of_attempts = attempts.iter().map(|n| format!("{LAND_DIR}/{n}/"));
        std::iter::once(String::new())
            .chain(of_attempts)
            .flat_map(|at| [WORK_DIR, ASIDE_DIR].map(|name| format!("{at}{name}")))
            .filter(|clone| is_real_dir(&run_dir.join(clone)))
            .collect()
    }

    /// The run folders under `project_dir` whose record is missing or cannot be read,
    /// newest first.
    pub fn folders_without_a_record(project_dir: &Path) -> Vec<RunFolder> {
        run_ids_newest_first(project_dir)
            .into_iter()
            .filter_map(|id| folder_without_a_record(project_dir, &id))
            .collect()
    }

    /// The folder of the run `id`, when it is there without a readable record.
    pub fn folder_without_a_record(project_dir: &Path, id: &str) -> Option<RunFolder> {
        let Err(RunPick::Unreadable(id, why)) = load_view(project_dir, id) else {
            return None;
        };
        let path = project_dir.join(&id);
        let missing = matches!(
            fs::symlink_metadata(path.join(RUN_FILE)),
            Err(e) if e.kind() == io::ErrorKind::NotFound
        );
        let reason = if missing {
            "it has no record".to_owned()
        } else {
            format!("its record cannot be read: {why}")
        };
        Some(RunFolder { id, path, reason })
    }

    /// What the Driver tab lists of `project`: its newest [`ONEOFF_RUNS_LISTED`] runs, the
    /// older ones that still have a clone, and the folders without a readable record.
    pub fn read_listed(project: &Path) -> (Vec<OneoffView>, Vec<RunFolder>) {
        let Some(project_dir) = project_dir_for(project) else {
            return Default::default();
        };
        let mut runs = Vec::new();
        let mut folders = Vec::new();
        for id in run_ids_newest_first(&project_dir) {
            match read_view(&project_dir, &id) {
                Some(view) => {
                    if runs.len() < ONEOFF_RUNS_LISTED || !view.clones.is_empty() {
                        runs.push(view);
                    }
                }
                None => folders.extend(folder_without_a_record(&project_dir, &id)),
            }
        }
        (runs, folders)
    }

    /// Every valid run id under `project_dir`, newest first.
    pub fn run_ids_newest_first(project_dir: &Path) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(project_dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| valid_oneoff_run_id(name))
            .collect();
        ids.sort_by_key(|id| std::cmp::Reverse(run_id_order(id)));
        ids
    }

    /// The views of the runs under `project_dir` that have a readable `run.json`,
    /// newest first, at most `limit`.
    pub fn read_runs_in(project_dir: &Path, limit: Option<usize>) -> Vec<OneoffView> {
        let views = run_ids_newest_first(project_dir)
            .into_iter()
            .filter_map(|id| read_view(project_dir, &id));
        match limit {
            Some(n) => views.take(n).collect(),
            None => views.collect(),
        }
    }

    /// The run a verb acts on (quick 261103-hx7, I-03). `Some(id)` is that run, or
    /// `NotFound` or `Unreadable`. `None` is the newest run, except when `refuse_several_live` is set:
    /// then exactly one live run is that run (even when a newer one has finished), and
    /// more than one run that may be live is `SeveralLive` (newest first), never a
    /// guess `[inferred — audit]`.
    pub fn resolve_run(
        project_dir: &Path,
        run_id: Option<&str>,
        refuse_several_live: bool,
    ) -> Result<OneoffView, RunPick> {
        if let Some(id) = run_id {
            return load_view(project_dir, id);
        }
        let views = read_runs_in(project_dir, None);
        if refuse_several_live {
            let live: Vec<&OneoffView> = views.iter().filter(|v| v.live.may_be_live()).collect();
            match live.len() {
                0 => {}
                1 => return Ok(live[0].clone()),
                _ => {
                    return Err(RunPick::SeveralLive(
                        live.iter().map(|v| v.record.run_id.clone()).collect(),
                    ))
                }
            }
        }
        views.into_iter().next().ok_or(RunPick::NoRuns)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use tempfile::TempDir;

        #[test]
        fn the_list_has_older_runs_with_a_clone_and_folders_without_a_record() {
            let world = crate::oneoff::testing::World::new();
            let id = |n: usize| format!("oneoff-20260101-1000{n:02}");
            for n in 0..30 {
                let mut record = crate::oneoff::store::tests::record();
                record.run_id = id(n);
                fs::create_dir(world.dir(&id(n))).unwrap();
                write_record(&world.dir(&id(n)), &record).unwrap();
            }
            fs::create_dir(world.clone_of(&id(1))).unwrap();
            fs::create_dir_all(world.dir(&id(3)).join("land/2/work")).unwrap();
            fs::write(world.dir(&id(2)).join(RUN_FILE), "{").unwrap();
            fs::remove_file(world.dir(&id(0)).join(RUN_FILE)).unwrap();

            let (runs, folders) = read_listed(&world.project);
            let listed: Vec<String> = runs.iter().map(|v| v.record.run_id.clone()).collect();
            let expected: Vec<String> = (10..30).rev().chain([3, 1]).map(id).collect();
            assert_eq!(listed, expected);
            assert_eq!(runs[20].clones, ["land/2/work"]);
            assert_eq!(runs[21].clones, ["work"]);
            let ids: Vec<&str> = folders.iter().map(|f| f.id.as_str()).collect();
            assert_eq!(ids, [id(2), id(0)]);
            assert!(folders[0].reason.contains("cannot be read"), "{folders:?}");
            assert_eq!(folders[1].reason, "it has no record");
            assert_eq!(folders[1].path, world.dir(&id(0)));
        }

        #[test]
        fn the_newest_run_id_honors_the_collision_suffix() {
            let root = TempDir::new().unwrap();
            for id in [
                "oneoff-20261103-100000",
                "oneoff-20261103-100000-2",
                "oneoff-20261103-100000-10",
                "oneoff-20261102-235959",
                "not-a-run",
            ] {
                fs::create_dir(root.path().join(id)).unwrap();
            }
            assert_eq!(
                run_ids_newest_first(root.path()),
                [
                    "oneoff-20261103-100000-10",
                    "oneoff-20261103-100000-2",
                    "oneoff-20261103-100000",
                    "oneoff-20261102-235959",
                ]
            );
        }

        #[test]
        fn an_unreadable_run_is_named_with_its_reason() {
            let root = TempDir::new().unwrap();
            let id = "oneoff-20261103-100000";
            let dir = root.path().join(id);
            fs::create_dir(&dir).unwrap();
            // Damaged, then a landing kind of a newer build.
            let mut record =
                serde_json::to_value(crate::ui::screens::oneoff::tests::finished_view(id).record)
                    .unwrap();
            record["landed"] = serde_json::json!([
                {"kind": "teleported", "at": "2026-11-03T10:00:00Z", "detail": "main"}
            ]);
            for (text, reason) in [
                ("{\"schema\": 1,".to_owned(), "EOF"),
                (record.to_string(), "teleported"),
            ] {
                fs::write(dir.join(RUN_FILE), text).unwrap();
                let pick = resolve_run(root.path(), Some(id), true).unwrap_err();
                let RunPick::Unreadable(named, why) = &pick else {
                    panic!("{pick:?}");
                };
                assert_eq!(named, id);
                assert!(why.contains(reason), "{why}");
                assert!(pick.detail().contains("cannot be read"), "{pick:?}");
            }
            for unknown in ["oneoff-20261103-100001", "../x"] {
                assert_eq!(
                    resolve_run(root.path(), Some(unknown), true),
                    Err(RunPick::NotFound(unknown.to_owned()))
                );
            }
        }

        #[test]
        fn only_a_regular_summary_file_inside_the_clone_is_offered() {
            let root = TempDir::new().unwrap();
            let rel = ".planning/quick/261103-abc-x/261103-abc-SUMMARY.md";
            let dir = root.path().join("work/.planning/quick/261103-abc-x");
            fs::create_dir_all(&dir).unwrap();
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                None,
                "missing"
            );
            fs::write(dir.join("261103-abc-SUMMARY.md"), "s").unwrap();
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                Some(root.path().join("work").join(rel))
            );
            fs::remove_file(dir.join("261103-abc-SUMMARY.md")).unwrap();
            let outside = root.path().join("secret.txt");
            fs::write(&outside, "x").unwrap();
            std::os::unix::fs::symlink(&outside, dir.join("261103-abc-SUMMARY.md")).unwrap();
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                None,
                "symlink"
            );
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), "../secret.txt"),
                None
            );
        }

        #[test]
        fn a_slimmed_run_offers_its_kept_summary_copy() {
            let root = TempDir::new().unwrap();
            let rel = ".planning/quick/261103-abc-x/261103-abc-SUMMARY.md";
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                None
            );
            fs::write(root.path().join("summary.md"), "kept").unwrap();
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                Some(root.path().join("summary.md"))
            );
            // A symlink at the kept path is not offered.
            fs::remove_file(root.path().join("summary.md")).unwrap();
            let outside = root.path().join("secret.txt");
            fs::write(&outside, "x").unwrap();
            std::os::unix::fs::symlink(&outside, root.path().join("summary.md")).unwrap();
            assert_eq!(
                verified_summary(root.path(), &root.path().join(WORK_DIR), rel),
                None
            );
        }

        use crate::driver::lock::acquire_at;

        fn running(run_id: &str) -> RunRecord {
            let mut record = super::super::tests::record();
            record.run_id = run_id.to_owned();
            record.status = crate::oneoff::store::RecordStatus::Running;
            record
        }

        /// A run dir under `project_dir` with a record and, when `held`, a held lock.
        fn run_in(
            project_dir: &Path,
            id: &str,
            held: bool,
        ) -> Option<crate::driver::lock::RunLock> {
            let run_dir = project_dir.join(id);
            fs::create_dir(&run_dir).unwrap();
            let lock = held.then(|| acquire_at(&run_lock_path(&run_dir), id, 1).unwrap());
            write_record(&run_dir, &running(id)).unwrap();
            lock
        }

        #[test]
        fn a_run_lock_is_preferred_and_the_legacy_project_lock_is_the_fallback() {
            let project_dir = TempDir::new().unwrap();
            let legacy = "oneoff-20261103-100000";
            let modern = "oneoff-20261103-100001";
            // A legacy run: no run.lock, judged by the project lock.
            let legacy_dir = project_dir.path().join(legacy);
            fs::create_dir(&legacy_dir).unwrap();
            write_record(&legacy_dir, &running(legacy)).unwrap();
            let project_lock =
                acquire_at(&lock_path(project_dir.path()), legacy, 1).expect("legacy lock");
            assert_eq!(
                read_view(project_dir.path(), legacy).unwrap().live,
                crate::oneoff::store::LiveState::Running
            );
            // A modern run whose own lock is free is Crashed even while the project
            // lock is held by the legacy run.
            let _ = run_in(project_dir.path(), modern, false);
            fs::write(project_dir.path().join(modern).join("run.lock"), "").unwrap();
            assert_eq!(
                read_view(project_dir.path(), modern).unwrap().live,
                crate::oneoff::store::LiveState::Crashed
            );
            drop(project_lock);
            // A process another test forks at this very moment holds a copy of the
            // lock's file description until its exec, so a read right after the drop
            // can still see the lock held: poll briefly instead of asserting once.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut seen = read_view(project_dir.path(), legacy).unwrap().live;
            while seen != crate::oneoff::store::LiveState::Crashed
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
                seen = read_view(project_dir.path(), legacy).unwrap().live;
            }
            assert_eq!(seen, crate::oneoff::store::LiveState::Crashed);
        }

        #[test]
        fn resolve_run_picks_the_newest_and_refuses_when_several_are_live() {
            use crate::oneoff::store::RunPick;
            let project_dir = TempDir::new().unwrap();
            let (a, b, c) = (
                "oneoff-20261103-100000",
                "oneoff-20261103-100001",
                "oneoff-20261103-100002",
            );
            assert_eq!(
                resolve_run(project_dir.path(), None, true).unwrap_err(),
                RunPick::NoRuns
            );
            let _lock_a = run_in(project_dir.path(), a, true);
            let picked = resolve_run(project_dir.path(), None, true).unwrap();
            assert_eq!(picked.record.run_id, a, "the only live run");
            let _lock_b = run_in(project_dir.path(), b, true);
            assert_eq!(
                resolve_run(project_dir.path(), None, true).unwrap_err(),
                RunPick::SeveralLive(vec![b.to_owned(), a.to_owned()])
            );
            // Without the refusal the newest run is picked.
            assert_eq!(
                resolve_run(project_dir.path(), None, false)
                    .unwrap()
                    .record
                    .run_id,
                b
            );
            // An id picks that run, and an unknown or invalid one is NotFound.
            assert_eq!(
                resolve_run(project_dir.path(), Some(a), true)
                    .unwrap()
                    .record
                    .run_id,
                a
            );
            for bad in [c, "../x", "r1"] {
                assert_eq!(
                    resolve_run(project_dir.path(), Some(bad), true).unwrap_err(),
                    RunPick::NotFound(bad.to_owned())
                );
            }
            let listed: Vec<String> = read_runs_in(project_dir.path(), None)
                .into_iter()
                .map(|v| v.record.run_id)
                .collect();
            assert_eq!(listed, [b, a]);
            assert_eq!(read_runs_in(project_dir.path(), Some(1)).len(), 1);
        }

        /// A chain of finished runs `ids[0] -> ids[1] -> ...`, every link set both ways.
        fn chain_in(project_dir: &Path, ids: &[&str]) {
            for (i, id) in ids.iter().enumerate() {
                let run_dir = project_dir.join(id);
                fs::create_dir(&run_dir).unwrap();
                let mut record = running(id);
                record.status = crate::oneoff::store::RecordStatus::Finished;
                record.resumed_from = i.checked_sub(1).map(|p| ids[p].to_owned());
                record.resumed_by = ids.get(i + 1).map(|n| (*n).to_owned());
                write_record(&run_dir, &record).unwrap();
            }
        }

        fn ids_of(records: &[RunRecord]) -> Vec<&str> {
            records.iter().map(|r| r.run_id.as_str()).collect()
        }

        #[test]
        fn resume_chain_walk_follows_the_links_both_ways() {
            let dir = TempDir::new().unwrap();
            let ids = [
                "oneoff-20261103-100000",
                "oneoff-20261103-100001",
                "oneoff-20261103-100002",
            ];
            chain_in(dir.path(), &ids);
            let first = read_view(dir.path(), ids[0]).unwrap().record;
            assert_eq!(
                ids_of(&resume_successors(dir.path(), &first)),
                [ids[1], ids[2]]
            );
            let last = read_view(dir.path(), ids[2]).unwrap().record;
            let back: Vec<String> = resume_predecessors(dir.path(), &last)
                .into_iter()
                .map(|v| v.record.run_id)
                .collect();
            assert_eq!(back, [ids[1], ids[0]], "the immediate predecessor first");
            assert!(resume_successors(dir.path(), &last).is_empty());
        }

        #[test]
        fn resume_chain_walk_stops_at_a_missing_run() {
            let dir = TempDir::new().unwrap();
            let ids = [
                "oneoff-20261103-100000",
                "oneoff-20261103-100001",
                "oneoff-20261103-100002",
            ];
            chain_in(dir.path(), &ids);
            fs::remove_dir_all(dir.path().join(ids[1])).unwrap();
            let first = read_view(dir.path(), ids[0]).unwrap().record;
            assert!(resume_successors(dir.path(), &first).is_empty());
            let last = read_view(dir.path(), ids[2]).unwrap().record;
            assert!(resume_predecessors(dir.path(), &last).is_empty());
        }

        #[test]
        fn resume_chain_walk_stops_at_an_unconfirmed_link() {
            let dir = TempDir::new().unwrap();
            let ids = [
                "oneoff-20261103-100000",
                "oneoff-20261103-100001",
                "oneoff-20261103-100002",
            ];
            chain_in(dir.path(), &ids);
            // The second run claims another origin: the first run's `resumed_by` is a
            // claim nobody confirms.
            let run_dir = dir.path().join(ids[1]);
            let mut record = read_record(&run_dir).unwrap();
            record.resumed_from = Some("oneoff-20261103-999999".to_owned());
            write_record(&run_dir, &record).unwrap();
            let first = read_view(dir.path(), ids[0]).unwrap().record;
            assert!(resume_successors(dir.path(), &first).is_empty());
            let last = read_view(dir.path(), ids[2]).unwrap().record;
            let back: Vec<String> = resume_predecessors(dir.path(), &last)
                .into_iter()
                .map(|v| v.record.run_id)
                .collect();
            assert_eq!(
                back,
                [ids[1]],
                "the walk ends where the claim has no origin"
            );
            // A forged id never reaches the filesystem.
            let mut forged = running(ids[0]);
            forged.resumed_by = Some("../escape".to_owned());
            assert!(resume_successors(dir.path(), &forged).is_empty());
        }

        #[test]
        fn resume_chain_walk_is_bounded_on_a_cycle_and_on_a_long_chain() {
            let dir = TempDir::new().unwrap();
            let (a, b) = ("oneoff-20261103-100000", "oneoff-20261103-100001");
            chain_in(dir.path(), &[a, b]);
            // b resumes a, and a resumes b.
            for (id, from, by) in [(a, b, b), (b, a, a)] {
                let run_dir = dir.path().join(id);
                let mut record = read_record(&run_dir).unwrap();
                record.resumed_from = Some(from.to_owned());
                record.resumed_by = Some(by.to_owned());
                write_record(&run_dir, &record).unwrap();
            }
            let first = read_view(dir.path(), a).unwrap().record;
            assert_eq!(ids_of(&resume_successors(dir.path(), &first)), [b]);
            assert_eq!(resume_predecessors(dir.path(), &first).len(), 1);

            let long = TempDir::new().unwrap();
            let owned: Vec<String> = (0..MAX_RESUME_CHAIN + 8)
                .map(|n| format!("oneoff-20261103-1{n:05}"))
                .collect();
            let ids: Vec<&str> = owned.iter().map(String::as_str).collect();
            chain_in(long.path(), &ids);
            let head = read_view(long.path(), ids[0]).unwrap().record;
            assert_eq!(
                resume_successors(long.path(), &head).len(),
                MAX_RESUME_CHAIN
            );
            let tail = read_view(long.path(), ids[ids.len() - 1]).unwrap().record;
            assert_eq!(
                resume_predecessors(long.path(), &tail).len(),
                MAX_RESUME_CHAIN
            );
        }

        #[test]
        fn a_record_round_trips_on_disk_and_an_absent_lock_is_free() {
            let root = TempDir::new().unwrap();
            let record = super::super::tests::record();
            write_record(root.path(), &record).unwrap();
            assert_eq!(read_record(root.path()).unwrap(), record);
            assert_eq!(probe(&root.path().join("oneoff.lock")), LockSeen::Free);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn record() -> RunRecord {
        RunRecord::new(
            "oneoff-20261103-142233",
            "p28",
            PathBuf::from("/work/p"),
            Mode::Quick,
            TaskSpec::Text("fix x".to_owned()),
            "agent",
            "opus",
            10.0,
            60.0,
            DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        )
    }

    fn changes(list: &[(char, &str)]) -> Vec<(char, String)> {
        list.iter().map(|(c, p)| (*c, (*p).to_owned())).collect()
    }

    #[test]
    fn the_summary_path_follows_the_quick_layout() {
        let path = ".planning/quick/261103-em6-slug/261103-em6-SUMMARY.md";
        assert_eq!(
            summary_path_from(&changes(&[('M', "src/a.rs"), ('A', path)])).as_deref(),
            Some(path)
        );
        let irregular = ".planning/quick/261006-badge-x/261006-SUMMARY.md";
        assert_eq!(
            summary_path_from(&changes(&[('A', irregular)])).as_deref(),
            Some(irregular)
        );
    }

    #[test]
    fn an_added_summary_beats_a_modified_one() {
        let added = ".planning/quick/261103-aaa-x/261103-aaa-SUMMARY.md";
        let modified = ".planning/quick/261103-zzz-x/261103-zzz-SUMMARY.md";
        assert_eq!(
            summary_path_from(&changes(&[('A', added), ('M', modified)])).as_deref(),
            Some(added)
        );
        let later = ".planning/quick/261103-bbb-x/261103-bbb-SUMMARY.md";
        assert_eq!(
            summary_path_from(&changes(&[('A', later), ('A', added)])).as_deref(),
            Some(later)
        );
    }

    #[test]
    fn no_match_or_an_odd_path_gives_none() {
        for odd in [
            "src/SUMMARY.md",
            ".planning/quick/../261103-abc-SUMMARY.md",
            ".planning/quick/x y/x-SUMMARY.md",
            ".planning/quick/261103-abc-x/261103-abd-SUMMARY.md",
            ".planning/quick/261103-abc-x/sub/261103-abc-SUMMARY.md",
        ] {
            assert_eq!(summary_path_from(&changes(&[('A', odd)])), None, "{odd}");
        }
        let deleted = ".planning/quick/261103-abc-x/261103-abc-SUMMARY.md";
        assert_eq!(summary_path_from(&changes(&[('D', deleted)])), None);
    }

    #[test]
    fn run_ids_are_minted_and_checked() {
        let now = DateTime::parse_from_rfc3339("2026-11-03T14:22:33Z")
            .unwrap()
            .with_timezone(&Utc);
        let id = mint_run_id(now);
        assert_eq!(id, "oneoff-20261103-142233");
        assert!(valid_oneoff_run_id(&id));
        assert!(valid_oneoff_run_id("oneoff-20261103-142233-2"));
        for bad in [
            "oneoff-..",
            "oneoff-",
            "r1",
            "oneoff-20261103-142233/x",
            "../oneoff-20261103-142233",
        ] {
            assert!(!valid_oneoff_run_id(bad), "{bad}");
        }
    }

    #[test]
    fn live_state_is_derived_from_record_and_lock() {
        let mut running = record();
        running.status = RecordStatus::Running;
        let held = LockSeen::HeldBy(running.run_id.clone());
        assert_eq!(derive_live(&running, &held), LiveState::Running);
        assert_eq!(derive_live(&running, &LockSeen::Free), LiveState::Crashed);
        let mut finished = record();
        finished.status = RecordStatus::Finished;
        assert_eq!(derive_live(&finished, &LockSeen::Free), LiveState::Finished);
        for r in [&running, &finished] {
            assert_eq!(derive_live(r, &LockSeen::Unknown), LiveState::Unknown);
        }
        assert!(LiveState::Unknown.may_be_live());
        assert!(!LiveState::Finished.may_be_live());
    }

    #[test]
    fn every_synthesized_report_is_valid_and_carries_its_status() {
        for (outcome, status) in [
            (AgentOutcome::Finished, ReportStatus::Partial),
            (
                AgentOutcome::Failed {
                    detail: "x".repeat(400),
                },
                ReportStatus::Failed,
            ),
            (
                AgentOutcome::RateLimited {
                    detail: "window=five_hour\nresets".to_owned(),
                },
                ReportStatus::Blocked,
            ),
            (AgentOutcome::OverBudget, ReportStatus::Failed),
            (AgentOutcome::TimedOut, ReportStatus::Failed),
            (AgentOutcome::Stopped, ReportStatus::Failed),
            (AgentOutcome::Paused, ReportStatus::Partial),
            (AgentOutcome::Killed, ReportStatus::Failed),
            (
                AgentOutcome::Crashed {
                    detail: "no launcher".to_owned(),
                },
                ReportStatus::Failed,
            ),
        ] {
            let report = synthesize(&outcome, 10.0, 60.0);
            assert_eq!(report.status, status, "{outcome:?}");
            assert!(
                Report::validate(
                    report.status,
                    &report.headline,
                    &report.changed,
                    &report.verified,
                    &report.followups
                )
                .is_ok(),
                "{report:?}"
            );
        }
        assert!(synthesize(&AgentOutcome::OverBudget, 10.0, 60.0)
            .headline
            .contains("$10.00"));
    }

    #[test]
    fn a_record_round_trips_through_serde() {
        let mut record = record();
        record.outcome = Some(AgentOutcome::OverBudget);
        record.report_source = Some(ReportSource::Synthesized {
            reason: "none".to_owned(),
        });
        record.landed.push(Landing::plain(
            LandingKind::Pushed,
            "2026-11-03T10:00:00Z".to_owned(),
            "refs/heads/gsd-auto/p/x abc123".to_owned(),
        ));
        let text = serde_json::to_string(&record).unwrap();
        let back: RunRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, record);
        assert_eq!(back.last_pushed_sha().as_deref(), Some("abc123"));
    }

    #[test]
    fn the_tracking_fields_are_optional_on_read_and_round_trip() {
        let mut value = serde_json::to_value(record()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("tracked_branch");
        object.remove("tracking_note");
        let old: RunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(old.tracked_branch, None);
        assert_eq!(old.tracking_note, None);
        let mut tracked = record();
        tracked.tracked_branch = Some("refs/heads/gsd-oneoff/x".to_owned());
        tracked.tracking_note = Some("note".to_owned());
        let back: RunRecord =
            serde_json::from_str(&serde_json::to_string(&tracked).unwrap()).unwrap();
        assert_eq!(back, tracked);
    }

    #[test]
    fn the_soft_cap_fields_are_optional_on_read_and_round_trip() {
        let mut value = serde_json::to_value(record()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("soft_cap_usd");
        object.remove("soft_cap_hit_at");
        let old: RunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(old.soft_cap_usd, None);
        assert_eq!(old.soft_cap_hit_at, None);
        let mut capped = record();
        capped.soft_cap_usd = Some(1.5);
        capped.soft_cap_hit_at = Some("2026-11-03T10:00:00Z".to_owned());
        let back: RunRecord =
            serde_json::from_str(&serde_json::to_string(&capped).unwrap()).unwrap();
        assert_eq!(back, capped);
    }

    #[test]
    fn a_clone_that_is_still_there_has_a_reason() {
        let mut old = serde_json::to_value(record()).unwrap();
        old.as_object_mut().unwrap().remove("kept");
        let mut view = OneoffView {
            record: serde_json::from_value(old).unwrap(),
            live: LiveState::Finished,
            run_dir: PathBuf::from("/runs/x"),
            landing: false,
            land_attempts: vec![1],
            clones: vec!["work".to_owned(), "land/1/work".to_owned()],
            summary_file: None,
            successor_blocks: false,
        };
        let reasons = |view: &OneoffView| -> Vec<String> {
            view.kept_clones().into_iter().map(|k| k.reason).collect()
        };
        assert_eq!(reasons(&view), ["the run has not landed yet"; 2]);
        view.record.kept = vec![KeptClone {
            clone: "work".to_owned(),
            reason: "1 file".to_owned(),
        }];
        assert_eq!(reasons(&view), ["1 file", "the run has not landed yet"]);
        // A version that kept no reasons may have landed it.
        view.record.landed.push(Landing::plain(
            LandingKind::Merged,
            "t".to_owned(),
            "main".to_owned(),
        ));
        assert!(reasons(&view)[1].contains("nobody has checked"));
        // A clone in use is not a leftover.
        view.landing = true;
        assert!(view.kept_clones().is_empty());
        view.landing = false;
        view.live = LiveState::Running;
        assert!(view.kept_clones().is_empty());
        // What is recorded about a clone that is gone is not shown.
        view.live = LiveState::Finished;
        view.clones.clear();
        assert!(view.kept_clones().is_empty());
    }

    #[test]
    fn the_printed_commands_can_be_pasted() {
        let id = "oneoff-20260101-100000";
        assert_eq!(
            discard_command("p", id),
            format!("gsd-meta-manager task land discard p {id}")
        );
        let processes = ["bash (pid 7)", "it's (pid 8)"].map(str::to_owned);
        assert_eq!(
            discard_despite_command("p", id, &processes),
            format!(
                "gsd-meta-manager task land discard p {id} --unrelated-process 'bash (pid 7)' \
                 --unrelated-process 'it'\\''s (pid 8)'"
            )
        );
        assert_eq!(
            status_command("my app", id),
            format!("gsd-meta-manager task status 'my app' --run-id {id}")
        );
    }

    #[test]
    fn the_landing_and_spend_fields_are_optional_on_read_and_round_trip() {
        let mut value = serde_json::to_value(record()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("spend_usd");
        object.remove("land_failure");
        let old: RunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(old.spend_usd, None);
        assert_eq!(old.land_failure, None);

        let legacy: Landing = serde_json::from_str(
            r#"{"kind":"merged","at":"2026-11-03T10:00:00Z","detail":"main"}"#,
        )
        .unwrap();
        assert_eq!(legacy.how, None);
        assert_eq!(legacy.merge_sha, None);
        assert!(legacy.conflicted.is_empty() && legacy.attempts.is_empty());

        let mut full = record();
        full.spend_usd = Some(2.5);
        full.land_failure = Some(LandFailure {
            at: "2026-11-03T10:00:00Z".to_owned(),
            reason: "the resolver's report was failed".to_owned(),
            conflicted: vec!["shared.txt".to_owned()],
            attempts: vec!["land/1".to_owned()],
            stop: None,
        });
        full.landed.push(Landing {
            kind: LandingKind::Merged,
            at: "2026-11-03T10:00:00Z".to_owned(),
            detail: "main".to_owned(),
            how: Some(MergeHow::Resolved),
            merge_sha: Some("abc".to_owned()),
            conflicted: vec!["shared.txt".to_owned()],
            attempts: vec!["land/1".to_owned()],
            range: Some("aaa..abc".to_owned()),
            target_tip: None,
            hooks_not_run: vec!["post-merge: x".to_owned()],
        });
        let text = serde_json::to_string(&full).unwrap();
        assert!(text.contains(r#""how":"resolved""#), "{text}");
        let back: RunRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, full);
    }
    #[test]
    fn already_landed_is_a_landing_that_puts_work_on_the_target() {
        assert_eq!(
            serde_json::to_string(&LandingKind::AlreadyLanded).unwrap(),
            r#""already-landed""#
        );
        let back: LandingKind = serde_json::from_str(r#""already-landed""#).unwrap();
        assert_eq!(back, LandingKind::AlreadyLanded);
        assert!(LandingKind::Merged.puts_work_on_target());
        assert!(LandingKind::AlreadyLanded.puts_work_on_target());
        assert!(!LandingKind::Pushed.puts_work_on_target());
        assert_eq!(LandingKind::AlreadyLanded.as_str(), "already-landed");
        assert_eq!(LandingKind::Merged.as_str(), "merged");
        assert_eq!(LandingKind::Pushed.as_str(), "pushed");

        let mut view = view_of(LiveState::Finished, 2, false, false);
        view.record.tracked_branch = Some("refs/heads/gsd-oneoff/x".to_owned());
        assert_eq!(run_counts(std::slice::from_ref(&view)).to_land, 1);
        view.record.landed.push(Landing::plain(
            LandingKind::AlreadyLanded,
            "2026-11-03T10:00:00Z".to_owned(),
            "main".to_owned(),
        ));
        assert_eq!(run_counts(std::slice::from_ref(&view)).to_land, 0);
        assert!(matches!(
            view.record.branch_state(),
            BranchState::Gone { .. }
        ));
        assert!(
            view.record.last_merge_landing().is_none(),
            "the merge diff stays Merged-only"
        );
        let text = serde_json::to_string(&view.record).unwrap();
        let again: RunRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(again, view.record);
    }

    fn view_of(live: LiveState, commits: u32, landed: bool, landing: bool) -> OneoffView {
        let mut record = record();
        record.head = Some("a".repeat(40));
        record.commits = Some(commits);
        if landed {
            record.landed.push(Landing::plain(
                LandingKind::Merged,
                "2026-11-03T10:00:00Z".to_owned(),
                "main".to_owned(),
            ));
        }
        OneoffView {
            record,
            live,
            run_dir: PathBuf::from("/r"),
            landing,
            land_attempts: Vec::new(),
            summary_file: None,
            clones: Vec::new(),
            successor_blocks: false,
        }
    }

    #[test]
    fn the_counts_name_running_landing_and_to_land_runs() {
        let runs = [
            view_of(LiveState::Running, 0, false, false),
            view_of(LiveState::Preparing, 0, false, false),
            view_of(LiveState::Finished, 2, false, false),
            view_of(LiveState::Finished, 2, false, true),
            view_of(LiveState::Finished, 2, true, false),
            view_of(LiveState::Finished, 0, false, false),
        ];
        let counts = run_counts(&runs);
        assert_eq!(
            counts,
            RunCounts {
                running: 2,
                landing: 1,
                to_land: 1,
                total: 6
            }
        );
        assert_eq!(
            counts.text(),
            "one-offs: 2 running, 1 landing, 1 to land (T)"
        );
    }

    #[test]
    fn the_counts_omit_zero_parts_and_fall_back_to_finished() {
        let runs = [
            view_of(LiveState::Running, 0, false, false),
            view_of(LiveState::Running, 0, false, false),
            view_of(LiveState::Finished, 3, false, false),
        ];
        assert_eq!(
            run_counts(&runs).text(),
            "one-offs: 2 running, 1 to land (T)"
        );
        let done = [
            view_of(LiveState::Finished, 1, true, false),
            view_of(LiveState::Finished, 0, false, false),
            view_of(LiveState::Crashed, 0, false, false),
        ];
        assert_eq!(run_counts(&done).text(), "one-offs: 3 finished (T)");
    }

    /// A literal `run.json` as hx7 wrote it: a Merged `merge` landing with its sha and
    /// no `range`, `tracked_branch` still set, none of the klf fields.
    const PRE_KLF_RECORD: &str = r#"{
        "schema": 1, "run_id": "oneoff-20261103-142233", "alias": "p",
        "project": "/p", "mode": "quick",
        "task": {"kind": "text", "spec": "do it"},
        "runtime": "agent", "model": "m", "max_budget_usd": 5.0, "cap_minutes": 30.0,
        "branch": "gsd-oneoff/oneoff-20261103-142233",
        "started_at": "2026-11-03T10:00:00Z", "status": "finished",
        "head": "0123456789abcdef0123456789abcdef01234567", "commits": 2,
        "landed": [{"kind": "merged", "at": "2026-11-03T11:00:00Z", "detail": "main",
                    "how": "merge",
                    "merge_sha": "abcdef0123456789abcdef0123456789abcdef01"}],
        "tracked_branch": "refs/heads/gsd-oneoff/oneoff-20261103-142233"
    }"#;

    #[test]
    fn a_pre_klf_record_reads_as_landed_with_no_live_branch() {
        let record: RunRecord = serde_json::from_str(PRE_KLF_RECORD).expect("pre-klf parses");
        assert!(record.landed[0].range.is_none());
        assert_eq!(
            record.branch_state(),
            BranchState::Gone {
                why: NOTE_DELETED_AFTER_LANDING.to_owned()
            }
        );
    }

    #[test]
    fn the_land_target_maps_the_three_field_shapes() {
        let mut r = record();
        assert_eq!(r.land_target(), LandTarget::Legacy);
        assert_eq!(r.land_target_text(), "checked-out branch (legacy)");
        r.dispatch_tip = Some("0123456789abcdef0123456789abcdef01234567".to_owned());
        r.dispatch_branch = Some("main".to_owned());
        assert_eq!(r.land_target(), LandTarget::Branch("main".to_owned()));
        assert_eq!(r.land_target_text(), "main");
        r.dispatch_branch = None;
        r.dispatch_detached = true;
        assert!(matches!(r.land_target(), LandTarget::Detached { .. }));
        assert_eq!(r.land_target_text(), "detached @0123456");
        // An old run.json without the fields deserializes as legacy.
        let old: RunRecord = serde_json::from_str(PRE_KLF_RECORD).expect("parses");
        assert_eq!(old.land_target(), LandTarget::Legacy);
        assert!(old.pruned.is_none() && !old.dispatch_detached);
        let mut pruned = record();
        pruned.pruned = Some(Pruned {
            at: "2026-11-03T10:00:00Z".to_owned(),
            note: "removed after landing in main".to_owned(),
        });
        let back: RunRecord =
            serde_json::from_str(&serde_json::to_string(&pruned).unwrap()).unwrap();
        assert_eq!(back, pruned);
    }

    #[test]
    fn a_record_and_a_land_failure_without_a_stop_read_back_as_none() {
        let record: RunRecord = serde_json::from_str(PRE_KLF_RECORD).expect("parses");
        assert!(record.stop.is_none());
        let failure: LandFailure =
            serde_json::from_str(r#"{"at":"t","reason":"r"}"#).expect("parses");
        assert!(failure.stop.is_none());
        let with: LandFailure =
            serde_json::from_str(r#"{"at":"t","reason":"paused","stop":"pause"}"#).unwrap();
        assert_eq!(with.stop, Some(StopKind::Pause));
    }

    #[test]
    fn the_branch_state_names_a_tracked_branch_and_a_gone_one() {
        let mut r = record();
        r.head = Some("a".repeat(40));
        r.tracked_branch = Some(format!("refs/heads/gsd-oneoff/{}", r.run_id));
        assert_eq!(
            r.branch_state(),
            BranchState::Tracked {
                name: format!("gsd-oneoff/{}", r.run_id),
                head: Some("a".repeat(40)),
                note: None,
            }
        );
        // Landed: gone without a note, still there with one.
        let mut landed = r.clone();
        landed.landed.push(Landing::plain(
            LandingKind::Merged,
            "t".to_owned(),
            "main".to_owned(),
        ));
        assert!(matches!(landed.branch_state(), BranchState::Gone { .. }));
        landed.tracking_note = Some("the tracked branch was not deleted: why".to_owned());
        assert_eq!(
            landed.branch_state(),
            BranchState::Tracked {
                name: format!("gsd-oneoff/{}", r.run_id),
                head: Some("a".repeat(40)),
                note: Some("the tracked branch was not deleted: why".to_owned()),
            }
        );
        r.tracked_branch = None;
        r.tracking_note = Some(NOTE_DELETED_AFTER_LANDING.to_owned());
        assert!(matches!(r.branch_state(), BranchState::Gone { .. }));
        r.tracking_note = Some(NOTE_DELETED_BY_DISCARD.to_owned());
        assert!(matches!(r.branch_state(), BranchState::Gone { .. }));
        r.tracking_note = Some("the run made no commits; no branch tracked".to_owned());
        assert!(matches!(r.branch_state(), BranchState::Untracked { .. }));
        r.tracking_note = None;
        assert_eq!(
            r.branch_state(),
            BranchState::Untracked {
                note: String::new()
            }
        );
    }

    #[test]
    fn a_count_that_is_not_known_is_never_a_zero() {
        let mut view = view_of(LiveState::Finished, 2, false, false);
        view.record.commits = Some(0);
        assert_eq!(view.record.commits_text(), "0 commit(s)");
        assert_eq!(view.record.unknown_work(), None);
        assert_eq!(run_counts(std::slice::from_ref(&view)).to_land, 0);
        view.record.commits = None;
        assert_eq!(view.record.commits_text(), "commits not counted");
        assert_eq!(view.record.unknown_work(), None, "no base to count from");
        view.record.base = Some("b".repeat(40));
        let why = "its commits were not counted";
        assert_eq!(view.record.unknown_work().as_deref(), Some(why));
        assert_eq!(run_counts(std::slice::from_ref(&view)).to_land, 1);
        // An older settling wrote that there were none.
        view.record.tracking_note = Some("the run made no commits; no branch tracked".to_owned());
        let note = format!("{why}; the next `task list` asks again");
        let shown = BranchState::Untracked { note };
        assert_eq!(view.record.branch_state(), shown);
        view.record.unsettled = Some("x".to_owned());
        let why = view.record.unknown_work();
        assert_eq!(why.as_deref(), Some("git gave no answer: x"));
    }

    #[test]
    fn a_record_without_the_reason_reads_as_settled() {
        let mut json = serde_json::to_value(record()).unwrap();
        json.as_object_mut().unwrap().remove("unsettled").unwrap();
        let read: RunRecord = serde_json::from_value(json).unwrap();
        assert_eq!(read.unsettled, None);
    }

    #[test]
    fn a_run_another_run_continues_does_not_count_as_to_land() {
        let mut resumed = view_of(LiveState::Finished, 2, false, false);
        let plain = view_of(LiveState::Finished, 2, false, false);
        assert_eq!(run_counts(std::slice::from_ref(&plain)).to_land, 1);
        resumed.record.resumed_by = Some("oneoff-20261103-120000".to_owned());
        assert_eq!(run_counts(&[resumed, plain]).to_land, 1);
    }
}
