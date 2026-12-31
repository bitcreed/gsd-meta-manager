//! Completed-but-unmerged worktree work. Read-only, directory names only.
//! A plan or quick task is unmerged when a linked worktree holds its SUMMARY and main (live or
//! archived) does not; commit ancestry is not used, as squash-merged branches stay "ahead" forever.
//! Quick dirs compare by whole name: two sessions can draw one id (gsd-core #6530).
//! Limits: a SUMMARY main deleted still flags, a renumbered phase colliding with an archived key
//! reads as merged, and a quick dir renamed on main reads as unmerged.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::waves::{plan_of_bracket_stem, plan_ref_of_stem, PlanPhase, PlanRef};
use super::worktree_phases::split_dir_marked;
use super::{worktrees, AgentLiveness, AgentRow};
use crate::state_reader::phase_identity::{split_canonical, IdentityContext};
use crate::text::Untrusted;

/// The glyph every surface draws for unmerged work (U+2206 INCREMENT, one cell).
pub const GLYPH_UNMERGED: &str = "\u{2206}";
/// The word every surface pairs with [`GLYPH_UNMERGED`].
pub const LABEL_UNMERGED: &str = "unmerged";
/// Appended while the holder worktree is still in use.
pub const LABEL_ACTIVE: &str = "active";

/// A plan, or a quick task by its directory name (from the project, never drawn).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnmergedKey {
    Plan(PlanRef),
    Quick(String),
}

/// Whether the worktree holding unmerged work is still in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnmergedState {
    /// Unlocked (or its lock is stale) and no live agent: waiting to merge.
    AwaitingMerge,
    /// Locked by an agent that is not `Ended`, or its agent is `Live`/`Idle`.
    InProgress,
}

/// One unmerged key, with the first worktree (by path) that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedItem {
    pub key: UnmergedKey,
    pub worktree: PathBuf,
    pub branch: Option<Untrusted>,
    /// Drawn only through `shown()`.
    pub short_ref: Untrusted,
    pub commits_ahead: Option<u32>,
    pub dirty: Option<u32>,
    pub state: UnmergedState,
}

/// Every entry name of `dir`, as UTF-8; an unreadable dir is empty.
pub(super) fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect()
}

/// Sub-directory entries of `dir` (following symlinks), with their names.
pub(super) fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            Some((name, e.path()))
        })
        .collect()
}

/// FIX and GAPCLOSURE summaries never complete a plan.
pub(super) fn summary_stem(name: &str) -> Option<&str> {
    if name.contains("-FIX-") || name.ends_with("-GAPCLOSURE-SUMMARY.md") {
        return None;
    }
    name.strip_suffix("-SUMMARY.md")
}

/// A phase-level or remediation summary has no plan index.
#[cfg(test)]
fn summary_plan(name: &str) -> Option<PlanRef> {
    summary_plan_with(name, &IdentityContext::default())
}

/// [`summary_plan`] under the project's identity (custom and bracket ids).
pub(super) fn summary_plan_with(name: &str, identity: &IdentityContext) -> Option<PlanRef> {
    plan_ref_of_stem(identity, summary_stem(name)?)
}

/// The plan that the SUMMARY `name` in the bracket phase directory `key` completes.
fn bracket_summary_plan(name: &str, key: &str) -> Option<PlanRef> {
    Some(PlanRef {
        phase: PlanPhase::from_id(key),
        plan: plan_of_bracket_stem(key, summary_stem(name)?)?,
    })
}

/// Six digits, a dash, three `[a-z0-9]`, then the end or a dash.
fn is_quick_dir(dir_name: &str) -> bool {
    let b = dir_name.as_bytes();
    b.len() >= 10
        && b[..6].iter().all(u8::is_ascii_digit)
        && b[6] == b'-'
        && b[7..10]
            .iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        && (b.len() == 10 || b[10] == b'-')
}

fn holds_summary(dir: &Path) -> bool {
    names(dir).iter().any(|n| n.ends_with("-SUMMARY.md"))
}

/// A bracket directory's key decides the milestone: gsd-core names its summaries without it.
fn phase_keys(phases_root: &Path, out: &mut BTreeSet<UnmergedKey>, identity: &IdentityContext) {
    for (dir_name, dir) in subdirs(phases_root) {
        let key = identity
            .is_bracket()
            .then(|| split_dir_marked(&dir_name, &dir, identity))
            .flatten()
            .map(|(id, _)| id)
            .filter(|id| split_canonical(id).is_some());
        out.extend(
            names(&dir)
                .iter()
                .filter_map(|n| {
                    key.as_deref()
                        .and_then(|key| bracket_summary_plan(n, key))
                        .or_else(|| summary_plan_with(n, identity))
                })
                .map(UnmergedKey::Plan),
        );
    }
}

fn quick_keys(quick_root: &Path, out: &mut BTreeSet<UnmergedKey>) {
    for (name, dir) in subdirs(quick_root) {
        if is_quick_dir(&name) && holds_summary(&dir) {
            out.insert(UnmergedKey::Quick(name));
        }
    }
}

/// Includes gsd-core's archives (`milestones/*-phases/`, `*-quick/`).
pub fn main_done_keys(main_planning: &Path) -> BTreeSet<UnmergedKey> {
    main_done_keys_with(main_planning, &IdentityContext::default())
}

/// [`main_done_keys`] under the project's identity.
pub fn main_done_keys_with(
    main_planning: &Path,
    identity: &IdentityContext,
) -> BTreeSet<UnmergedKey> {
    let mut keys = BTreeSet::new();
    phase_keys(&main_planning.join("phases"), &mut keys, identity);
    for (name, dir) in subdirs(&main_planning.join("milestones")) {
        if name.ends_with("-phases") {
            phase_keys(&dir, &mut keys, identity);
        } else if name.ends_with("-quick") {
            quick_keys(&dir, &mut keys);
        }
    }
    quick_keys(&main_planning.join("quick"), &mut keys);
    keys
}

/// A quick dir main already holds is skipped without listing it.
pub fn worktree_done_keys(wt_planning: &Path, main: &BTreeSet<UnmergedKey>) -> Vec<UnmergedKey> {
    worktree_done_keys_with(wt_planning, main, &IdentityContext::default())
}

/// [`worktree_done_keys`] under the project's identity.
pub fn worktree_done_keys_with(
    wt_planning: &Path,
    main: &BTreeSet<UnmergedKey>,
    identity: &IdentityContext,
) -> Vec<UnmergedKey> {
    let mut keys = BTreeSet::new();
    phase_keys(&wt_planning.join("phases"), &mut keys, identity);
    for (name, dir) in subdirs(&wt_planning.join("quick")) {
        if !is_quick_dir(&name) {
            continue;
        }
        let key = UnmergedKey::Quick(name);
        if !main.contains(&key) && holds_summary(&dir) {
            keys.insert(key);
        }
    }
    keys.retain(|k| !main.contains(k));
    keys.into_iter().collect()
}

/// The shortest prefix of `id` (at least 7 chars) no other id shares.
fn unique_prefix<'a>(id: &'a str, agent_ids: &[&str]) -> &'a str {
    let mut n = 7.min(id.len());
    while n < id.len()
        && agent_ids
            .iter()
            .any(|other| *other != id && other.starts_with(&id[..n]))
    {
        n += 1;
    }
    &id[..n]
}

/// Branch with `refs/heads/`, `worktree-` and `gsd/` stripped (directory name if detached);
/// `agent-<id>` becomes a unique prefix of at least 7. Untrusted: a hostile clone chooses it.
pub fn short_ref(branch: Option<&Untrusted>, worktree: &Path, agent_ids: &[&str]) -> Untrusted {
    let name = match branch {
        Some(b) => {
            let raw = b.as_raw_for_logic_only();
            let raw = raw.strip_prefix("refs/heads/").unwrap_or(raw);
            let raw = raw.strip_prefix("worktree-").unwrap_or(raw);
            raw.strip_prefix("gsd/").unwrap_or(raw).to_string()
        }
        None => worktree
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    let name = match name.strip_prefix("agent-") {
        Some(id) if worktrees::valid_agent_id(id) => unique_prefix(id, agent_ids).to_string(),
        _ => name,
    };
    Untrusted::from_untrusted_source(name)
}

/// `InProgress` for a running agent or a lock whose owner is not `Ended`; anything else awaits
/// merge.
pub(super) fn item_state(row: Option<&AgentRow>) -> UnmergedState {
    match row {
        Some(r) if r.liveness.is_running() => UnmergedState::InProgress,
        Some(r) if r.locked && r.liveness != AgentLiveness::Ended => UnmergedState::InProgress,
        _ => UnmergedState::AwaitingMerge,
    }
}

/// `InProgress` when any holder is; the item's worktree is the first by path. Without linked
/// worktrees main is not read.
pub fn detect(
    core: &worktrees::CoreScan,
    rows: &[AgentRow],
    project_root: &Path,
) -> Vec<UnmergedItem> {
    detect_in(core, rows, project_root, Path::new(".planning"))
}

/// [`detect`] for one scope: `planning_rel` is `.planning` or `.planning/workstreams/<name>`.
pub fn detect_in(
    core: &worktrees::CoreScan,
    rows: &[AgentRow],
    project_root: &Path,
    planning_rel: &Path,
) -> Vec<UnmergedItem> {
    let mut live: Vec<&worktrees::CoreWorktree> =
        core.worktrees.iter().filter(|wt| !wt.prunable).collect();
    if live.is_empty() {
        return Vec::new();
    }
    live.sort_by(|a, b| a.path.cmp(&b.path));
    let main_root = core.main_worktree.as_deref().unwrap_or(project_root);
    // One identity read per scan, the main project's.
    let main_planning = core.in_checkout(main_root, planning_rel);
    let identity = IdentityContext::load(&main_planning);
    let main = main_done_keys_with(&main_planning, &identity);
    let agent_ids: Vec<&str> = core
        .worktrees
        .iter()
        .filter_map(|wt| wt.agent_id.as_deref())
        .collect();

    let mut items: Vec<UnmergedItem> = Vec::new();
    for wt in live {
        let keys =
            worktree_done_keys_with(&core.in_checkout(&wt.path, planning_rel), &main, &identity);
        if keys.is_empty() {
            continue;
        }
        let row = rows.iter().find(|r| r.path == wt.path);
        let state = item_state(row);
        let (commits_ahead, dirty) = match row {
            Some(r) => (r.commits_ahead, r.dirty),
            None => worktrees::worktree_counts(project_root, wt, core.base_sha.as_deref()),
        };
        let short = short_ref(wt.branch.as_ref(), &wt.path, &agent_ids);
        for key in keys {
            if let Some(existing) = items.iter_mut().find(|i| i.key == key) {
                if state == UnmergedState::InProgress {
                    existing.state = UnmergedState::InProgress;
                }
                continue;
            }
            items.push(UnmergedItem {
                key,
                worktree: wt.path.clone(),
                branch: wt.branch.clone(),
                short_ref: short.clone(),
                commits_ahead,
                dirty,
                state,
            });
        }
    }
    items.sort_by(|a, b| a.key.cmp(&b.key));
    if !items.is_empty() {
        // Counts only: never a branch, path or directory name.
        tracing::debug!(items = items.len(), "unmerged worktree work detected");
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Untrusted {
        Untrusted::from_untrusted_source(s.to_string())
    }

    fn raw(value: Untrusted) -> String {
        value.as_raw_for_logic_only().to_string()
    }

    #[test]
    fn short_refs_strip_prefixes_and_shorten_agent_ids() {
        let id = "a486395e992a58454";
        assert_eq!(
            raw(short_ref(
                Some(&u(&format!("worktree-agent-{id}"))),
                Path::new("/x"),
                &[id]
            )),
            "a486395"
        );
        assert_eq!(
            raw(short_ref(
                Some(&u("refs/heads/gsd/foo")),
                Path::new("/x"),
                &[]
            )),
            "foo"
        );
        assert_eq!(
            raw(short_ref(Some(&u("feature/x")), Path::new("/x"), &[])),
            "feature/x"
        );
        assert_eq!(
            raw(short_ref(None, Path::new("/tmp/wts/hotfix-dir"), &[])),
            "hotfix-dir",
            "a detached HEAD uses its directory name"
        );
        let twin = "a486395f00000000";
        assert_eq!(
            raw(short_ref(
                Some(&u(&format!("worktree-agent-{id}"))),
                Path::new("/x"),
                &[id, twin]
            )),
            "a486395e",
            "two ids sharing 7 chars extend to 8"
        );
    }

    #[test]
    fn quick_dir_names_are_validated() {
        for name in ["260929-abc-slug", "260929-a0c"] {
            assert!(is_quick_dir(name), "{name}");
        }
        for name in ["2609-abc", "260929-ABC", "260929-abcd", "../../etc"] {
            assert!(!is_quick_dir(name), "{name}");
        }
    }

    #[test]
    fn fix_and_gapclosure_summaries_are_never_keys() {
        assert!(summary_plan("13-01-FIX-SUMMARY.md").is_none());
        assert!(summary_plan("13-01-GAPCLOSURE-SUMMARY.md").is_none());
        assert!(summary_plan("13-SUMMARY.md").is_none());
        assert!(summary_plan("14-REMEDIATION-SUMMARY.md").is_none());
        assert!(summary_plan("13-01-PLAN.md").is_none());
        assert_eq!(summary_plan("13-1-SUMMARY.md"), PlanRef::from_id("13-01"));
    }

    /// A project whose `.planning/` holds `config` and `roadmap`.
    fn identity_of(
        config: &str,
        roadmap: &str,
        state: &str,
    ) -> (tempfile::TempDir, IdentityContext) {
        let tmp = tempfile::tempdir().unwrap();
        let planning = tmp.path().join(".planning");
        std::fs::create_dir_all(&planning).unwrap();
        std::fs::write(planning.join("config.json"), config).unwrap();
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
        std::fs::write(planning.join("STATE.md"), state).unwrap();
        let identity = IdentityContext::load(&planning);
        (tmp, identity)
    }

    #[test]
    fn a_custom_summary_is_a_plan_of_its_owner_and_auth_stays_apart_from_auth_2() {
        let (_tmp, custom) = identity_of(
            r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            "### Phase AUTH: A\n\n### Phase AUTH-2: B\n\n### Phase PRODUCT-BOUNDARY: C\n",
            "",
        );
        let plan = |name: &str| summary_plan_with(name, &custom);
        let expect = |id: &str, n: u32| {
            Some(PlanRef {
                phase: crate::agents::waves::PlanPhase::Id(id.to_string()),
                plan: n,
            })
        };
        assert_eq!(
            plan("PRODUCT-BOUNDARY-01-SUMMARY.md"),
            expect("PRODUCT-BOUNDARY", 1)
        );
        assert_eq!(plan("AUTH-02-SUMMARY.md"), expect("AUTH", 2));
        assert_eq!(plan("AUTH-2-02-more-SUMMARY.md"), expect("AUTH-2", 2));
        assert_eq!(plan("PRODUCT-BOUNDARY-01-FIX-SUMMARY.md"), None);
        assert_eq!(plan("PRODUCT-BOUNDARY-SUMMARY.md"), None);
        // A numeric stem keeps its number in a custom project.
        assert_eq!(plan("13-01-SUMMARY.md"), PlanRef::from_id("13-01"));
    }

    #[test]
    fn a_bracket_summary_is_a_plan_of_the_active_milestone_phase() {
        let (_tmp, bracket) = identity_of(
            r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            "## v2.0\n\n### [GSD.02] 05: Real work\n",
            "---\nstatus: executing\nmilestone: v2.0\n---\n",
        );
        let expect = |id: &str, n: u32| {
            Some(PlanRef {
                phase: crate::agents::waves::PlanPhase::Id(id.to_string()),
                plan: n,
            })
        };
        assert_eq!(
            summary_plan_with("05-01-SUMMARY.md", &bracket),
            expect("GSD.02-05", 1)
        );
        assert_eq!(
            summary_plan_with("GSD.01-05-02-SUMMARY.md", &bracket),
            expect("GSD.01-05", 2)
        );
    }

    #[test]
    fn done_keys_read_custom_summaries_under_the_project_identity() {
        let (tmp, custom) = identity_of(
            r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            "### Phase AUTH: A\n\n### Phase PRODUCT-BOUNDARY: C\n",
            "",
        );
        let planning = tmp.path().join(".planning");
        let phase = planning.join("phases/CCM-PRODUCT-BOUNDARY-edges");
        std::fs::create_dir_all(&phase).unwrap();
        std::fs::write(phase.join("PRODUCT-BOUNDARY-01-SUMMARY.md"), "x").unwrap();
        let keys = main_done_keys_with(&planning, &custom);
        assert_eq!(keys.len(), 1);
        assert!(matches!(
            keys.iter().next(),
            Some(UnmergedKey::Plan(PlanRef { plan: 1, .. }))
        ));
        // A numeric reading of the same tree finds nothing.
        assert!(main_done_keys(&planning).is_empty());
        // No `.planning/phases/` at all: nothing, and no panic.
        let empty = tempfile::tempdir().unwrap();
        assert!(main_done_keys_with(empty.path(), &custom).is_empty());
    }

    /// Two plans of one milestone-prefixed phase are two keys.
    #[test]
    fn a_milestone_prefixed_summary_does_not_stand_for_its_neighbor() {
        let (_tmp, prefixed) =
            identity_of(r#"{"phase_id_convention":"milestone-prefixed"}"#, "", "");
        let tmp = tempfile::tempdir().unwrap();
        let touch = |rel: &str| {
            let path = tmp.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        touch("main/phases/03-01-alpha/03-01-01-SUMMARY.md");
        touch("wt/phases/03-01-alpha/03-01-01-SUMMARY.md");
        touch("wt/phases/03-01-alpha/03-01-02-SUMMARY.md");
        let main = main_done_keys_with(&tmp.path().join("main"), &prefixed);
        assert_eq!(
            worktree_done_keys_with(&tmp.path().join("wt"), &main, &prefixed),
            vec![UnmergedKey::Plan(PlanRef {
                phase: crate::agents::waves::PlanPhase::from_id("3-01"),
                plan: 2,
            })]
        );
    }

    fn row(locked: bool, liveness: AgentLiveness) -> AgentRow {
        AgentRow {
            locked,
            liveness,
            ..AgentRow::default()
        }
    }

    #[test]
    fn the_state_rule_reads_the_holder_row() {
        use AgentLiveness::*;
        use UnmergedState::*;
        assert_eq!(item_state(Some(&row(false, Live))), InProgress);
        assert_eq!(item_state(Some(&row(false, Idle))), InProgress);
        assert_eq!(item_state(Some(&row(true, Stalled))), InProgress);
        assert_eq!(item_state(Some(&row(true, Unknown))), InProgress);
        assert_eq!(item_state(Some(&row(true, Ended))), AwaitingMerge);
        assert_eq!(item_state(Some(&row(false, Finished))), AwaitingMerge);
        assert_eq!(item_state(Some(&row(false, Stalled))), AwaitingMerge);
        assert_eq!(item_state(None), AwaitingMerge);
    }

    #[test]
    fn main_and_worktree_key_sets_read_names_only() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let touch = |rel: &str| {
            let p = tmp.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        };
        touch("main/phases/13-x/13-01-SUMMARY.md");
        touch("main/phases/13-x/13-02-PLAN.md");
        touch("main/milestones/v1.0-phases/04-y/04-03-SUMMARY.md");
        touch("main/milestones/v1.0-notes/05-01-SUMMARY.md");
        touch("main/quick/260929-abc-a/260929-abc-SUMMARY.md");
        touch("main/quick/260929-def-b/260929-def-PLAN.md");
        // Archived quick tasks, one that never got a summary among them.
        touch("main/milestones/v1.0-quick/260901-aaa-x/260901-aaa-SUMMARY.md");
        touch("main/milestones/v1.0-quick/260901-bbb-y/260901-bbb-PLAN.md");
        touch("wt/phases/13-x/13-01-SUMMARY.md");
        touch("wt/phases/13-x/13-02-SUMMARY.md");
        touch("wt/phases/13-x/13-REVIEW.md");
        touch("wt/phases/04-y/04-03-SUMMARY.md");
        touch("wt/quick/260929-abc-a/260929-abc-SUMMARY.md");
        touch("wt/quick/260929-def-b/260929-def-SUMMARY.md");
        // Another task that drew the id of one main has done.
        touch("wt/quick/260929-abc-other/260929-abc-SUMMARY.md");
        touch("wt/quick/260901-aaa-x/260901-aaa-SUMMARY.md");
        touch("wt/quick/260901-bbb-y/260901-bbb-SUMMARY.md");
        touch("wt/quick-batches/260929-ghi/260929-ghi-SUMMARY.md");

        let main = main_done_keys(&tmp.path().join("main"));
        assert!(main.contains(&UnmergedKey::Plan(PlanRef::from_id("13-01").unwrap())));
        assert!(main.contains(&UnmergedKey::Plan(PlanRef::from_id("04-03").unwrap())));
        assert!(!main.contains(&UnmergedKey::Plan(PlanRef::from_id("05-01").unwrap())));
        assert!(main.contains(&UnmergedKey::Quick("260929-abc-a".into())));
        assert!(!main.contains(&UnmergedKey::Quick("260929-def-b".into())));

        assert_eq!(
            worktree_done_keys(&tmp.path().join("wt"), &main),
            vec![
                UnmergedKey::Plan(PlanRef::from_id("13-02").unwrap()),
                UnmergedKey::Quick("260901-bbb-y".into()),
                UnmergedKey::Quick("260929-abc-other".into()),
                UnmergedKey::Quick("260929-def-b".into()),
            ]
        );
    }

    fn touch(root: &Path, rel: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    /// Both milestones have a phase 05. A summary is named without the milestone, but
    /// its directory says which one it belongs to.
    #[test]
    fn a_summary_of_an_older_milestone_does_not_hide_the_active_ones_work() {
        let (_tmp, bracket) = identity_of(
            r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            "## v2.0\n\n### [GSD.02] 05: Real work\n",
            "---\nstatus: executing\nmilestone: v2.0\n---\n",
        );
        let tmp = tempfile::tempdir().unwrap();
        let (main, wt) = (tmp.path().join("main"), tmp.path().join("wt"));
        let unmerged = || {
            let done = main_done_keys_with(&main, &bracket);
            worktree_done_keys_with(&wt, &done, &bracket)
        };
        let plan = |phase: &str, plan| {
            UnmergedKey::Plan(PlanRef {
                phase: crate::agents::waves::PlanPhase::Id(phase.to_string()),
                plan,
            })
        };
        touch(
            &main,
            "milestones/v1.0-phases/GSD.01-05-old/05-01-SUMMARY.md",
        );
        touch(&wt, "phases/GSD.02-05-real-work/05-01-SUMMARY.md");
        // Main has archived this one; the worktree still has it among the active phases.
        touch(&wt, "phases/GSD.01-05-old/05-01-SUMMARY.md");
        assert_eq!(unmerged(), [plan("GSD.02-05", 1)]);

        // Archived for the active milestone, it is done.
        touch(
            &main,
            "milestones/v2.0-phases/GSD.02-05-real-work/05-01-SUMMARY.md",
        );
        assert_eq!(unmerged(), []);
        touch(&wt, "phases/GSD.02-05-real-work/GSD.02-05-02-SUMMARY.md");
        touch(&wt, "phases/GSD.02-05-real-work/05-03-FIX-SUMMARY.md");
        assert_eq!(unmerged(), [plan("GSD.02-05", 2)]);
    }
}
