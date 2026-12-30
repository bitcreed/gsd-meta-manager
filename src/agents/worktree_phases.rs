//! Roadmap phases that exist only in a linked worktree (todo
//! 2026-10-01-show-worktree-only-roadmap-phases-in-project-view).
//!
//! **Read-only, names only** — the same contract as [`super::unmerged`]. A
//! phase is worktree-only when a non-main, non-prunable linked worktree's
//! `.planning/phases/` holds a `<number>-<slug>/` directory whose number main
//! holds in neither `.planning/phases/` nor `.planning/milestones/*-phases/`.
//! No file content is opened and no git is run, so a worktree's ROADMAP.md is
//! never parsed (a phase added to a worktree's ROADMAP but with no directory yet
//! is not shown; the directory is what `discuss-phase` creates first).
//!
//! The stage is a ladder over entry names: a plan with its summary (executing),
//! `PLAN.md` or `*-PLAN.md` (planned), `*-RESEARCH.md` (researched), `*-CONTEXT.md`
//! (context), else started. Main stays authoritative: the renderer additionally
//! drops any phase main's ROADMAP already lists. The directory slug is the name
//! and stays [`Untrusted`].
//!
//! The same rules apply inside a workstream's planning directory
//! ([`detect_in`] with `.planning/workstreams/<name>`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::unmerged::{
    item_state, names, short_ref, subdirs, summary_plan_with, summary_stem, UnmergedState,
};
use super::waves::{plan_ref_of_stem, PlanRef};
use super::worktree_plans::is_plan_name;
use super::{worktrees, AgentRow};
use crate::state_reader::phase_identity::{self, IdentityContext};
use crate::state_reader::phase_num::PhaseNum;
use crate::text::Untrusted;

/// How far a worktree-only phase has progressed, from entry names alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorktreeStage {
    Started,
    Context,
    Researched,
    Planned,
    Executing,
}

impl WorktreeStage {
    pub fn label(self) -> &'static str {
        match self {
            WorktreeStage::Started => "started",
            WorktreeStage::Context => "context",
            WorktreeStage::Researched => "researched",
            WorktreeStage::Planned => "planned",
            WorktreeStage::Executing => "executing",
        }
    }
}

/// One phase only a linked worktree holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreePhase {
    /// The phase id as the directory spells it (`12`, `11.1`); under a custom
    /// project the declared id that owns the directory (`AUTH`), under a bracket
    /// project the qualified key (`GSD.02-05`).
    pub id: String,
    /// The directory slug (`intake-throttle-output-test`), untrusted.
    pub name: Untrusted,
    pub stage: WorktreeStage,
    pub plans_done: u32,
    pub plans_total: u32,
    /// The worktree with the most advanced copy (see [`detect`]).
    pub worktree: PathBuf,
    pub short_ref: Untrusted,
    /// Whether any holder is still in use (same rule as unmerged work).
    pub state: UnmergedState,
}

/// Split `12-intake-throttle` into (`12`, `intake-throttle`); `None` when the
/// directory does not start with a numeric phase id followed by `-`.
///
/// The numeric-only form, kept for its tests: the detectors read directories
/// through [`split_dir_with`].
#[cfg(test)]
pub(super) fn split_dir(name: &str) -> Option<(&str, &str)> {
    let (id, slug) = name.split_once('-')?;
    PhaseNum::parse(id)?;
    Some((id, slug))
}

/// [`split_dir`] under the project's phase identity (D-15): the id the
/// identity layer reads from the directory name and the slug after it. `03-01-alpha`
/// of a milestone-prefixed project is (`03-01`, `alpha`), `CCM-AUTH-login` of a
/// custom one (`AUTH`, `login`), `GSD.02-05-real-work` of a bracket one
/// (`GSD.02-05`, `real-work`); a numeric project answers exactly as
/// [`split_dir`]. `None` when the name carries no phase id.
pub(super) fn split_dir_with(name: &str, identity: &IdentityContext) -> Option<(String, String)> {
    let id = identity.dir_phase_id(name)?;
    // A numeric project reads only a parseable number (as `split_dir`); a
    // custom or bracket id counts only when the layer vouches for it.
    let readable = PhaseNum::parse(&id).is_some()
        || phase_identity::split_canonical(&id).is_some()
        || (identity.is_custom() && identity.dir_owner(name).as_deref() == Some(id.as_str()));
    if !readable {
        return None;
    }
    let slug = crate::archive::phase_dir_slug(name, &id, identity)?;
    Some((id, slug))
}

/// [`split_dir_with`] for a directory whose own `.phase-id` marker is not in the
/// context (a linked worktree's or an archived one): a custom marker is read
/// from `dir` (lstat, size capped) and decides the owner first.
pub(super) fn split_dir_marked(
    name: &str,
    dir: &Path,
    identity: &IdentityContext,
) -> Option<(String, String)> {
    if identity.is_custom() {
        let marker = phase_identity::read_marker(dir);
        if let Some(owner) = identity.dir_owner_marked(name, marker.as_deref()) {
            let slug = crate::archive::phase_dir_slug(name, &owner, identity)?;
            return Some((owner, slug));
        }
    }
    split_dir_with(name, identity)
}

#[cfg(test)]
fn main_keys(main_planning: &Path) -> BTreeSet<String> {
    main_keys_with(main_planning, &IdentityContext::default())
}

/// The phase keys main holds under `main_planning` ([`phase_dirs`]).
fn main_keys_with(main_planning: &Path, identity: &IdentityContext) -> BTreeSet<String> {
    let dirs = phase_dirs(main_planning, identity).into_iter();
    dirs.map(|(key, _)| key).collect()
}

/// The phases that have a directory under `planning` (its `phases/` and every
/// `milestones/*-phases/`): the key, compared through the identity key, and the slug.
pub(super) fn phase_dirs(
    planning: &Path,
    identity: &IdentityContext,
) -> BTreeSet<(String, String)> {
    let mut found = BTreeSet::new();
    let mut add = |root: &Path| {
        for (name, dir) in subdirs(root) {
            if let Some((id, slug)) = split_dir_marked(&name, &dir, identity) {
                found.insert((identity.key(&id), slug));
            }
        }
    };
    add(&planning.join("phases"));
    for (name, dir) in subdirs(&planning.join("milestones")) {
        if name.ends_with("-phases") {
            add(&dir);
        }
    }
    found
}

/// Classify a phase directory's entry names.
///
/// A plan is finished when a summary of the directory names it: by the plan it
/// resolves to, by the same stem (a stem that carries no plan index), or as the bare
/// `SUMMARY.md` of a bare `PLAN.md`. Plans are counted, not summaries, so a
/// gap-closure, remediation or phase-level summary finishes nothing and the finished
/// count never exceeds the total. Fix plans are not counted.
fn stage_of(entries: &[String], identity: &IdentityContext) -> (WorktreeStage, u32, u32) {
    let any = |suffix: &str| entries.iter().any(|n| n.ends_with(suffix));
    let plans: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|n| is_plan_name(n) && !n.contains("-FIX-"))
        .collect();
    let summarized: BTreeSet<PlanRef> = entries
        .iter()
        .filter_map(|n| summary_plan_with(n, identity))
        .collect();
    let finished = |plan: &str| match plan.strip_suffix("-PLAN.md") {
        Some(stem) => {
            plan_ref_of_stem(identity, stem).is_some_and(|plan| summarized.contains(&plan))
                || entries.iter().any(|n| summary_stem(n) == Some(stem))
        }
        None => entries.iter().any(|n| n == "SUMMARY.md"),
    };
    let done = plans.iter().filter(|plan| finished(plan)).count();
    let stage = if done > 0 {
        WorktreeStage::Executing
    } else if !plans.is_empty() {
        WorktreeStage::Planned
    } else if any("-RESEARCH.md") {
        WorktreeStage::Researched
    } else if any("-CONTEXT.md") {
        WorktreeStage::Context
    } else {
        WorktreeStage::Started
    };
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    (stage, count(done), count(plans.len()))
}

/// Every worktree-only phase across a project's linked worktrees, one per
/// phase key, sorted by phase number. Empty without reading main when no linked
/// worktree exists.
///
/// Of several holders the most advanced copy is shown: the highest stage, then the
/// most finished plans, then a worktree without the agent pattern, then the smallest
/// path. The state is `InProgress` when any holder is.
pub fn detect(
    core: &worktrees::CoreScan,
    rows: &[AgentRow],
    project_root: &std::path::Path,
) -> Vec<WorktreePhase> {
    detect_in(core, rows, project_root, std::path::Path::new(".planning"))
}

/// [`detect`] over one scope's planning directory: `planning_rel` is joined
/// onto the project's folder in the main root and in each worktree (`.planning` is
/// the project, `.planning/workstreams/<name>` one workstream; quick 261023-05i).
pub fn detect_in(
    core: &worktrees::CoreScan,
    rows: &[AgentRow],
    project_root: &std::path::Path,
    planning_rel: &std::path::Path,
) -> Vec<WorktreePhase> {
    let main_root = core.main_worktree.as_deref().unwrap_or(project_root);
    let mut live: Vec<&worktrees::CoreWorktree> = core
        .worktrees
        .iter()
        .filter(|wt| !wt.prunable && wt.path != main_root)
        .collect();
    if live.is_empty() {
        return Vec::new();
    }
    live.sort_by(|a, b| a.path.cmp(&b.path));
    // One identity read per scan (T-40-11), the main project's: a worktree-only
    // custom phase is owned through a declared id or its own marker.
    let main_planning = core.in_checkout(main_root, planning_rel);
    let identity = IdentityContext::load(&main_planning);
    let main = main_keys_with(&main_planning, &identity);
    let agent_ids: Vec<&str> = core
        .worktrees
        .iter()
        .filter_map(|wt| wt.agent_id.as_deref())
        .collect();

    // Per phase the copy shown so far, and whether an agent worktree holds it.
    let mut found: Vec<(WorktreePhase, bool)> = Vec::new();
    for wt in live {
        for (dir_name, dir) in subdirs(&core.in_checkout(&wt.path, planning_rel).join("phases")) {
            let Some((id, slug)) = split_dir_marked(&dir_name, &dir, &identity) else {
                continue;
            };
            let key = identity.key(&id);
            if main.contains(&key) {
                continue;
            }
            let (stage, plans_done, plans_total) = stage_of(&names(&dir), &identity);
            let row = rows.iter().find(|r| r.path == wt.path);
            let mut phase = WorktreePhase {
                id,
                name: Untrusted::from_untrusted_source(slug),
                stage,
                plans_done,
                plans_total,
                worktree: wt.path.clone(),
                short_ref: short_ref(wt.branch.as_ref(), &wt.path, &agent_ids),
                state: item_state(row),
            };
            let Some((shown, by_agent)) = found
                .iter_mut()
                .find(|(shown, _)| identity.key(&shown.id) == key)
            else {
                found.push((phase, wt.agent_pattern));
                continue;
            };
            let state = shown.state.max(phase.state);
            // `live` is path-sorted, so an equal copy keeps the smaller path.
            let rank = |p: &WorktreePhase, agent: bool| (p.stage, p.plans_done, !agent);
            if rank(&phase, wt.agent_pattern) > rank(shown, *by_agent) {
                std::mem::swap(shown, &mut phase);
                *by_agent = wt.agent_pattern;
            }
            shown.state = state;
        }
    }
    let mut found: Vec<WorktreePhase> = found.into_iter().map(|(phase, _)| phase).collect();
    // Declared order for a custom project, (milestone, phase, subphase) for a
    // bracket one, phase number otherwise (D-05).
    found.sort_by(|a, b| identity.cmp(&a.id, &b.id));
    if !found.is_empty() {
        // Counts only: never a branch, path or directory name (D-C13).
        tracing::debug!(phases = found.len(), "worktree-only phases detected");
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_stage_ladder_reads_names() {
        let numeric = IdentityContext::default();
        let stage = |names: &[&str]| stage_of(&n(names), &numeric);
        assert_eq!(stage(&["14-CONTEXT.md"]).0, WorktreeStage::Context);
        assert_eq!(
            stage(&["13-CONTEXT.md", "13-RESEARCH.md"]).0,
            WorktreeStage::Researched
        );
        assert_eq!(
            stage(&["12-RESEARCH.md", "12-01-PLAN.md", "12-02-PLAN.md"]),
            (WorktreeStage::Planned, 0, 2)
        );
        for (plan, summary) in [
            ("12-01-PLAN.md", "12-01-SUMMARY.md"),
            ("12-01-setup-PLAN.md", "12-01-SUMMARY.md"),
            ("12A-01-PLAN.md", "12A-01-SUMMARY.md"),
            ("PLAN.md", "SUMMARY.md"),
        ] {
            assert_eq!(
                stage(&[plan, summary]),
                (WorktreeStage::Executing, 1, 1),
                "{plan}"
            );
            assert_eq!(stage(&[plan]), (WorktreeStage::Planned, 0, 1), "{plan}");
            assert_eq!(
                stage(&[summary]),
                (WorktreeStage::Started, 0, 0),
                "{summary}"
            );
        }
        assert_eq!(stage(&[]).0, WorktreeStage::Started);
    }

    #[test]
    fn only_a_summary_of_a_plan_counts_as_done() {
        let numeric = IdentityContext::default();
        let stage = |names: &[&str]| stage_of(&n(names), &numeric);
        assert_eq!(
            stage(&[
                "30-01-PLAN.md",
                "30-02-PLAN.md",
                "30-01-SUMMARY.md",
                "30-02-SUMMARY.md",
                "30-GAPCLOSURE-SUMMARY.md",
            ]),
            (WorktreeStage::Executing, 2, 2)
        );
        let phase_level = [
            "14-SUMMARY.md",
            "14-REMEDIATION-SUMMARY.md",
            "14-GAPCLOSURE-SUMMARY.md",
        ];
        for name in phase_level {
            assert_eq!(stage(&[name]).0, WorktreeStage::Started, "{name}");
        }
        let mut with_plan = phase_level.to_vec();
        with_plan.push("14-01-PLAN.md");
        assert_eq!(stage(&with_plan), (WorktreeStage::Planned, 0, 1));
        // Another plan's summary finishes nothing.
        assert_eq!(
            stage(&["14-01-PLAN.md", "14-02-SUMMARY.md"]),
            (WorktreeStage::Planned, 0, 1)
        );

        let (_t, custom) = identity_of(CUSTOM, CUSTOM_ROADMAP);
        assert_eq!(
            stage_of(
                &n(&["AUTH-2-01-login-PLAN.md", "AUTH-2-01-SUMMARY.md"]),
                &custom
            ),
            (WorktreeStage::Executing, 1, 1)
        );
    }

    #[test]
    fn dir_names_split_on_a_numeric_id() {
        assert_eq!(split_dir("11.1-hotfix"), Some(("11.1", "hotfix")));
        assert_eq!(
            split_dir("12-intake-throttle"),
            Some(("12", "intake-throttle"))
        );
        assert_eq!(split_dir("notes-x"), None);
        assert_eq!(split_dir("12"), None);
    }

    /// A planning directory with `config` and `roadmap` under `root/.planning`.
    fn project(root: &Path, config: &str, roadmap: &str) {
        let planning = root.join(".planning");
        std::fs::create_dir_all(planning.join("phases")).unwrap();
        std::fs::write(planning.join("config.json"), config).unwrap();
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
    }

    fn identity_of(config: &str, roadmap: &str) -> (tempfile::TempDir, IdentityContext) {
        let tmp = tempfile::tempdir().unwrap();
        project(tmp.path(), config, roadmap);
        let identity = IdentityContext::load(&tmp.path().join(".planning"));
        (tmp, identity)
    }

    const CUSTOM: &str = r#"{"phase_naming":"custom","project_code":"CCM"}"#;
    const CUSTOM_ROADMAP: &str =
        "### Phase AUTH: Login\n\n### Phase AUTH-2: More\n\n### Phase PRODUCT-BOUNDARY: Edges\n";
    const BRACKET: &str = r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#;

    #[test]
    fn splitting_a_dir_reads_the_identity_layer_spelling() {
        // Numeric: exactly `split_dir`.
        let (_t, legacy) = identity_of("{}", "");
        for name in [
            "11.1-hotfix",
            "12-intake-throttle",
            "notes-x",
            "12",
            "03-01-a",
        ] {
            assert_eq!(
                split_dir_with(name, &legacy),
                split_dir(name).map(|(i, s)| (i.to_string(), s.to_string())),
                "{name}"
            );
        }
        // The M-NN misread: id `03-01`, slug `alpha`.
        let (_t, mnn) = identity_of(r#"{"phase_id_convention":"milestone-prefixed"}"#, "");
        assert_eq!(
            split_dir_with("03-01-alpha", &mnn),
            Some(("03-01".to_string(), "alpha".to_string()))
        );
        let (_t, custom) = identity_of(CUSTOM, CUSTOM_ROADMAP);
        assert_eq!(
            split_dir_with("CCM-AUTH-login", &custom),
            Some(("AUTH".to_string(), "login".to_string()))
        );
        assert_eq!(
            split_dir_with("CCM-AUTH-2-more", &custom),
            Some(("AUTH-2".to_string(), "more".to_string()))
        );
        assert_eq!(split_dir_with("CCM-ZETA-x", &custom), None);
        let (_t, bracket) = identity_of(BRACKET, "");
        assert_eq!(
            split_dir_with("GSD.02-05-real-work", &bracket),
            Some(("GSD.02-05".to_string(), "real-work".to_string()))
        );
        assert_eq!(split_dir_with("GSD.2-07-bad", &bracket), None);
    }

    fn core(main: &Path, others: &[&Path]) -> worktrees::CoreScan {
        worktrees::CoreScan {
            main_worktree: Some(main.to_path_buf()),
            base_sha: None,
            worktrees: others
                .iter()
                .map(|path| worktrees::CoreWorktree {
                    path: path.to_path_buf(),
                    branch: None,
                    locked: None,
                    prunable: false,
                    agent_pattern: false,
                    agent_id: None,
                    branch_plan: None,
                    ledger_plans: Vec::new(),
                })
                .collect(),
            project_rel: PathBuf::new(),
        }
    }

    fn mkdir(root: &Path, rel: &str) {
        std::fs::create_dir_all(root.join(rel)).unwrap();
    }

    fn ids(found: &[WorktreePhase]) -> Vec<&str> {
        found.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn custom_worktree_phases_list_in_declared_order_and_stay_separate() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        project(&main, CUSTOM, CUSTOM_ROADMAP);
        // Main already holds AUTH, so only AUTH-2 and PRODUCT-BOUNDARY are new.
        mkdir(&main, ".planning/phases/CCM-AUTH-login");
        mkdir(&wt, ".planning/phases/CCM-PRODUCT-BOUNDARY-edges");
        mkdir(&wt, ".planning/phases/CCM-AUTH-2-more");
        mkdir(&wt, ".planning/phases/CCM-AUTH-login");
        mkdir(&wt, ".planning/phases/misc");
        let found = detect(&core(&main, &[&wt]), &[], &main);
        assert_eq!(ids(&found), ["AUTH-2", "PRODUCT-BOUNDARY"]);
    }

    #[test]
    fn bracket_worktree_phases_order_by_milestone_phase_subphase() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        project(&main, BRACKET, "");
        mkdir(&main, ".planning/phases/GSD.02-05-real-work");
        mkdir(&wt, ".planning/phases/GSD.02-10-late");
        mkdir(&wt, ".planning/phases/GSD.02-06-next");
        mkdir(&wt, ".planning/phases/GSD.02-06.03-sub");
        mkdir(&wt, ".planning/phases/GSD.02-05-real-work");
        mkdir(&wt, ".planning/phases/GSD.01-05-old");
        let found = detect(&core(&main, &[&wt]), &[], &main);
        assert_eq!(
            ids(&found),
            ["GSD.01-05", "GSD.02-06", "GSD.02-06.03", "GSD.02-10"]
        );
    }

    #[test]
    fn the_most_advanced_copy_of_a_phase_is_shown() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        project(&main, "{}", "");
        let agent = tmp.path().join("agent-1a");
        let lanes = tmp.path().join("lanes-15");
        let later = tmp.path().join("later-15");
        let put = |root: &Path, name: &str| {
            let dir = root.join(".planning/phases/15-lanes");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), "").unwrap();
        };
        let mut scan = core(&main, &[&later, &lanes, &agent]);
        scan.worktrees[2].agent_pattern = true;
        let shown = |rows: &[AgentRow]| {
            let mut found = detect(&scan, rows, &main);
            assert_eq!(found.len(), 1, "{found:?}");
            found.remove(0)
        };
        let in_progress = |path: &Path| AgentRow {
            path: path.to_path_buf(),
            liveness: super::super::AgentLiveness::Live,
            ..AgentRow::default()
        };

        // Equal copies: no agent worktree if possible, then the smaller path.
        put(&agent, "15-CONTEXT.md");
        put(&later, "15-CONTEXT.md");
        assert_eq!(shown(&[]).worktree, later);
        put(&lanes, "15-CONTEXT.md");
        assert_eq!(shown(&[]).worktree, lanes);

        put(&lanes, "15-01-PLAN.md");
        put(&lanes, "15-01-SUMMARY.md");
        let phase = shown(&[]);
        assert_eq!(phase.worktree, lanes);
        assert_eq!(phase.stage, WorktreeStage::Executing);
        assert_eq!((phase.plans_done, phase.plans_total), (1, 1));
        assert_eq!(phase.short_ref.as_raw_for_logic_only(), "lanes-15");
        assert_eq!(phase.state, UnmergedState::AwaitingMerge);

        // Any holder in use makes the phase in progress.
        let phase = shown(&[in_progress(&agent)]);
        assert_eq!(phase.worktree, lanes);
        assert_eq!(phase.state, UnmergedState::InProgress);
    }

    #[test]
    fn a_custom_project_with_no_phases_has_no_worktree_phase() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(main.join(".planning")).unwrap();
        std::fs::write(main.join(".planning/config.json"), CUSTOM).unwrap();
        mkdir(&wt, ".planning/phases/anything");
        assert!(detect(&core(&main, &[&wt]), &[], &main).is_empty());
    }

    #[test]
    fn main_keys_cover_phases_and_archives_and_pad_insensitive() {
        let tmp = tempfile::tempdir().unwrap();
        for rel in [
            "phases/09-a",
            "phases/11.1-b",
            "milestones/v1-phases/03-c",
            "milestones/v1-notes/04-d",
        ] {
            std::fs::create_dir_all(tmp.path().join(rel)).unwrap();
        }
        let keys = main_keys(tmp.path());
        assert!(keys.contains("9") && keys.contains("11.1") && keys.contains("3"));
        assert!(!keys.contains("4"));
    }
}
