// ============================================================================
// Quick 261023-05i: the agents scan, scoped by workstream, against real
// repositories with real linked worktrees.
//
// A project's parallel workstreams live in `.planning/workstreams/<dir>/` and
// carry their own `phases/`. The scan used to key everything by bare phase
// number, so the project's Phase 16 and a workstream's Phase 16 were one
// thing. These tests pin the scoped scan: unmerged work, worktree-held plans
// and worktree-only phases land in the workstream whose directory holds them
// and never in the project (or another workstream), and agent rows resolve to
// the scope their plan belongs to.
//
// An integration test because building these worlds spawns git, and
// `src/agents/` is not on the spawn allowlist (tests/spawn_seam_guard.rs). The
// fixtures are MODELLED on sentriq's names (v0-13-public-beta,
// v0-14-voice-assistant) without reading sentriq.
// ============================================================================

mod common;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::git;
use gsd_meta_manager::agents::adapters::{AdapterReport, AgentAdapter, CoreSnapshot, Enrichment};
use gsd_meta_manager::agents::unmerged::UnmergedKey;
use gsd_meta_manager::agents::waves::{self, PlanRef};
use gsd_meta_manager::agents::{scan_project_with, ProjectAgents};
use gsd_meta_manager::state_reader::parse_project_state;
use gsd_meta_manager::text::Untrusted;
use tempfile::TempDir;

const WS13: &str = "v0-13-public-beta";
const WS14: &str = "v0-14-voice-assistant";

/// Write the nested `rel` under `dir` (creating parents). Untracked is fine:
/// the scan reads the filesystem, never git objects.
fn put(dir: &Path, rel: &str, body: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("fixture mkdir");
    std::fs::write(&path, body).expect("fixture write");
}

fn plan(n: &str) -> PlanRef {
    PlanRef::from_id(n).unwrap_or_else(|| panic!("{n} is a valid plan id"))
}

/// A sentriq-shaped repository: the project has Phase 16; v0.13 has Phase 16;
/// v0.14 lists 26, 27 and 28 with directories for 26 and 28 (28 holds three
/// plans and one summary). `None` when the sandbox forbids `git init`.
fn workstream_repo() -> Option<(TempDir, PathBuf)> {
    let tmp = TempDir::new().ok()?;
    let root = std::fs::canonicalize(tmp.path()).ok()?.join("project");
    std::fs::create_dir_all(&root).ok()?;
    if !git(&root, &["init", "--quiet"]) {
        return None;
    }
    assert!(git(&root, &["config", "user.email", "test@example.com"]));
    assert!(git(&root, &["config", "user.name", "Test User"]));
    assert!(git(&root, &["config", "commit.gpgsign", "false"]));

    let state = |milestone: &str, name: &str, phase: u32| {
        format!(
            "---\nmilestone: {milestone}\nmilestone_name: {name}\ncurrent_phase: {phase}\n\
             status: executing\n---\n\n# State\n"
        )
    };
    let planning = root.join(".planning");
    put(&planning, "STATE.md", &state("v0.12", "Actuation", 16));
    put(
        &planning,
        "ROADMAP.md",
        "# Roadmap\n\n## v0.12 — Actuation\n\n## Phases\n\n\
         - [ ] **Phase 16: Raw-CAN Button Replay PoC** - replay\n",
    );
    put(
        &planning,
        "phases/16-raw-can-button-replay-poc/16-01-PLAN.md",
        "# plan\n",
    );

    let ws13 = format!(".planning/workstreams/{WS13}");
    put(
        &root,
        &format!("{ws13}/STATE.md"),
        &state("v0.13", "Beta", 16),
    );
    put(
        &root,
        &format!("{ws13}/ROADMAP.md"),
        "# Roadmap\n\n## v0.13 — Public Beta\n\n## Phases\n\n\
         - [ ] **Phase 16: Beta Build Channel** - build\n",
    );
    put(
        &root,
        &format!("{ws13}/phases/16-beta-build-channel/16-01-PLAN.md"),
        "# plan\n",
    );

    let ws14 = format!(".planning/workstreams/{WS14}");
    put(
        &root,
        &format!("{ws14}/STATE.md"),
        &state("v0.14", "Voice", 28),
    );
    put(
        &root,
        &format!("{ws14}/ROADMAP.md"),
        "# Roadmap\n\n## v0.14 — Voice\n\n## Phases\n\n\
         - [ ] **Phase 26: Push-to-Talk Voice** - ptt\n\
         - [ ] **Phase 27: Parity** - parity\n\
         - [ ] **Phase 28: Mechanic Toolbox** - toolbox\n",
    );
    put(
        &root,
        &format!("{ws14}/phases/26-push-to-talk-voice/26-01-PLAN.md"),
        "# plan\n",
    );
    for n in 1..=3 {
        put(
            &root,
            &format!("{ws14}/phases/28-mechanic-toolbox/28-0{n}-PLAN.md"),
            "# plan\n",
        );
    }
    put(
        &root,
        &format!("{ws14}/phases/28-mechanic-toolbox/28-01-SUMMARY.md"),
        "# summary\n",
    );

    assert!(git(&root, &["add", "."]), "git add");
    assert!(
        git(&root, &["commit", "-m", "planning", "--quiet"]),
        "git commit"
    );
    Some((tmp, root))
}

/// `git worktree add -b <branch> <path>` in `root`, asserting it worked.
fn add_worktree(root: &Path, branch: &str, path: &str) -> PathBuf {
    assert!(
        git(root, &["worktree", "add", "--quiet", "-b", branch, path]),
        "git worktree add -b {branch} {path}"
    );
    root.join(path)
}

fn scan(root: &Path) -> ProjectAgents {
    scan_project_with(root, &[], SystemTime::now())
}

fn entry<'a>(
    scan: &'a ProjectAgents,
    name: &str,
) -> Option<&'a gsd_meta_manager::agents::WorkstreamAgents> {
    scan.workstreams.iter().find(|w| w.name == name)
}

fn unmerged_plans(items: &[gsd_meta_manager::agents::unmerged::UnmergedItem]) -> Vec<PlanRef> {
    items
        .iter()
        .filter_map(|i| match &i.key {
            UnmergedKey::Plan(p) => Some(p.clone()),
            UnmergedKey::Quick(_) => None,
        })
        .collect()
}

/// The tracer: a workstream's finished plans in a linked worktree travel
/// through the scan and `derive` into that workstream's own view, and the
/// project's same-numbered phase never shares them.
#[test]
fn a_workstream_worktree_finishing_plans_marks_its_own_phase_unmerged_end_to_end() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let lanes = add_worktree(&root, "gsd/v0.14-voice", ".claude/worktrees/lanes-v014");
    for n in [2, 3] {
        put(
            &lanes,
            &format!(".planning/workstreams/{WS14}/phases/28-mechanic-toolbox/28-0{n}-SUMMARY.md"),
            "# summary\n",
        );
    }

    let scan = scan(&root);
    assert!(scan.unmerged.is_empty(), "{:?}", scan.unmerged);
    let ws = entry(&scan, WS14).expect("v0.14 has unmerged work");
    assert_eq!(
        unmerged_plans(&ws.unmerged),
        vec![plan("28-02"), plan("28-03")]
    );
    assert!(entry(&scan, WS13).is_none());

    let state = parse_project_state(&root.join(".planning"));
    let view = waves::derive(&scan, &state);
    assert_eq!(view.unmerged_in_phase("28"), 0);
    let ws_view = view.workstreams.get(WS14).expect("a v0.14 view");
    assert_eq!(ws_view.unmerged_in_phase("28"), 2);
    assert!(!view.workstreams.contains_key(WS13));

    // A second worktree finishing the PROJECT's 16-01 lands in the project's
    // list and in neither workstream's.
    let other = add_worktree(&root, "gsd/phase-16", ".claude/worktrees/lanes-16");
    put(
        &other,
        ".planning/phases/16-raw-can-button-replay-poc/16-01-SUMMARY.md",
        "# summary\n",
    );
    let scan = scan_project_with(&root, &[], SystemTime::now());
    assert_eq!(unmerged_plans(&scan.unmerged), vec![plan("16-01")]);
    for ws in &scan.workstreams {
        assert!(
            !unmerged_plans(&ws.unmerged).contains(&plan("16-01")),
            "{}: {:?}",
            ws.name,
            ws.unmerged
        );
    }
    let view = waves::derive(&scan, &state);
    assert_eq!(view.unmerged_in_phase("16"), 1);
    assert!(view
        .workstreams
        .values()
        .all(|w| w.unmerged_in_phase("16") == 0));
}

/// Worktree-held plans and worktree-only phases are found under the
/// workstream whose directory holds them, never under the project.
#[test]
fn workstream_worktree_plans_and_phases_are_found_under_the_workstream_only() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let lanes = add_worktree(&root, "gsd/v0.14-voice", ".claude/worktrees/lanes-v014");
    let phases = format!(".planning/workstreams/{WS14}/phases");
    for n in [1, 2] {
        put(
            &lanes,
            &format!("{phases}/27-parity/27-0{n}-PLAN.md"),
            "---\nwave: 1\n---\n<objective>Parity.</objective>\n",
        );
    }
    put(
        &lanes,
        &format!("{phases}/29-wake-word/29-CONTEXT.md"),
        "ctx\n",
    );

    let scan = scan(&root);
    assert!(scan.worktree_plans.is_empty(), "{:?}", scan.worktree_plans);
    assert!(scan.worktree_phases.is_empty());
    let ws = entry(&scan, WS14).expect("v0.14 holds worktree work");
    assert_eq!(ws.worktree_plans.len(), 1, "{:?}", ws.worktree_plans);
    let wp = &ws.worktree_plans[0];
    assert_eq!(wp.key, "27");
    assert!(
        wp.phase_dir
            .ends_with(format!("workstreams/{WS14}/phases/27-parity")),
        "{:?}",
        wp.phase_dir
    );
    assert_eq!(wp.inference.plan_count, 2);
    let ids: Vec<&str> = ws.worktree_phases.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["27", "29"]);
    assert!(entry(&scan, WS13).is_none());
}

/// `git worktree add -b worktree-<name> .claude/worktrees/<name>`.
fn add_agent_worktree(root: &Path, name: &str) -> PathBuf {
    add_worktree(
        root,
        &format!("worktree-{name}"),
        &format!(".claude/worktrees/{name}"),
    )
}

/// The row whose worktree directory is `name`.
fn row_of<'a>(scan: &'a ProjectAgents, name: &str) -> &'a gsd_meta_manager::agents::AgentRow {
    scan.rows
        .iter()
        .find(|r| r.path.file_name().is_some_and(|n| n == name))
        .unwrap_or_else(|| panic!("no row for {name}: {:?}", scan.rows))
}

/// Each agent row resolves to the scope its worktree works in: path evidence
/// picks v0.13 or the project, an ambiguous plan stays with the project, and a
/// plan only one scope holds goes to that scope.
#[test]
fn agent_rows_resolve_to_the_workstream_their_worktree_works_in() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let in_ws13 = add_agent_worktree(&root, "agent-p16-01-1790386401");
    put(
        &in_ws13,
        &format!(".planning/workstreams/{WS13}/phases/16-beta-build-channel/16-01-SUMMARY.md"),
        "# summary\n",
    );
    let in_project = add_agent_worktree(&root, "agent-p16-01-1790386402");
    put(
        &in_project,
        ".planning/phases/16-raw-can-button-replay-poc/16-01-SUMMARY.md",
        "# summary\n",
    );
    add_agent_worktree(&root, "agent-p16-01-1790386403");
    add_agent_worktree(&root, "agent-p26-01-1790386404");

    let scan = scan(&root);
    let ws13 = row_of(&scan, "agent-p16-01-1790386401");
    assert_eq!(ws13.workstream.as_deref(), Some(WS13));
    assert!(ws13.summary_in_worktree, "checked in v0.13's own copy");

    let project = row_of(&scan, "agent-p16-01-1790386402");
    assert_eq!(project.workstream, None);
    assert!(project.summary_in_worktree);

    let bare = row_of(&scan, "agent-p16-01-1790386403");
    assert_eq!(bare.workstream, None, "ambiguous stays with the project");
    assert!(!bare.summary_in_worktree);

    let voice = row_of(&scan, "agent-p26-01-1790386404");
    assert_eq!(voice.workstream.as_deref(), Some(WS14));
    assert!(!voice.summary_in_worktree);

    // derive: the project's view lists all four rows but counts only its own.
    let view = waves::derive(&scan, &parse_project_state(&root.join(".planning")));
    assert_eq!(view.agents.len(), 4);
    assert_eq!(view.workstreams[WS13].agents.len(), 1);
    assert_eq!(view.workstreams[WS14].agents.len(), 1);
}

/// A test-only adapter giving every agent worktree one scripted description.
struct Described(&'static str);

impl AgentAdapter for Described {
    fn name(&self) -> &'static str {
        "described"
    }

    fn enrich(&self, snap: &CoreSnapshot<'_>) -> AdapterReport {
        let per_worktree = snap
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, wt)| wt.agent_pattern)
            .map(|(index, _)| {
                (
                    index,
                    Enrichment {
                        description: Some(Untrusted::from_untrusted_source(self.0.into())),
                        last_activity: Some(snap.now),
                        lock_released: Some(false),
                        ..Enrichment::default()
                    },
                )
            })
            .collect();
        AdapterReport {
            per_worktree,
            worktreeless: Vec::new(),
        }
    }
}

/// An agent whose description names a workstream picks it among the candidate
/// scopes, where path evidence alone would leave it with the project.
#[test]
fn an_agent_description_naming_a_workstream_picks_it_among_candidates() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    add_agent_worktree(&root, "agent-a1b2c3d4e5f60718");
    let adapters: Vec<Box<dyn AgentAdapter>> = vec![Box::new(Described(
        "Execute plan 1 of phase 16 --ws v0-13-public-beta",
    ))];
    let scan = scan_project_with(&root, &adapters, SystemTime::now());
    let row = row_of(&scan, "agent-a1b2c3d4e5f60718");
    assert_eq!(row.plan, Some(plan("16-01")));
    assert_eq!(row.workstream.as_deref(), Some(WS13));

    // The same agent without the naming stays with the project.
    let adapters: Vec<Box<dyn AgentAdapter>> =
        vec![Box::new(Described("Execute plan 1 of phase 16"))];
    let scan = scan_project_with(&root, &adapters, SystemTime::now());
    assert_eq!(row_of(&scan, "agent-a1b2c3d4e5f60718").workstream, None);
}

/// A workstream no other fixture has: main never holds it unless a test says so.
const TIDE: &str = "v3-tide-tables";

/// Put `v3-tide-tables` under `root`: phase 71 with two finished plans, phase 72 with
/// one open plan.
fn put_tide_tables(root: &Path) {
    let phases = format!(".planning/workstreams/{TIDE}/phases");
    for n in [1, 2] {
        let at = format!("{phases}/71-harbor-map/71-0{n}");
        put(root, &format!("{at}-PLAN.md"), "---\nwave: 1\n---\n");
        put(root, &format!("{at}-SUMMARY.md"), "# summary\n");
    }
    put(
        root,
        &format!("{phases}/72-surge-alerts/72-01-PLAN.md"),
        "---\nwave: 1\n---\n",
    );
}

fn phase_ids(entry: &gsd_meta_manager::agents::WorkstreamAgents) -> Vec<&str> {
    let phases = entry.worktree_phases.iter();
    phases.map(|p| p.id.as_str()).collect()
}

/// A workstream that only a linked worktree holds is scanned with its phases and plans.
#[test]
fn a_worktree_only_workstream_is_scanned_with_its_phases() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let tide = add_worktree(&root, "gsd/tide-tables", ".claude/worktrees/tide");
    put_tide_tables(&tide);

    let scan = scan(&root);
    let ws = entry(&scan, TIDE).expect("the worktree's workstream has an entry");
    assert!(ws.worktree_only);
    assert_eq!(phase_ids(ws), ["71", "72"]);
    let keys: Vec<&str> = ws.worktree_plans.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["71", "72"]);
    assert!(scan.worktree_phases.is_empty());
    assert!(scan.worktree_plans.is_empty());
    assert!(scan.unmerged.is_empty());

    let state = parse_project_state(&root.join(".planning"));
    let before = state.clone();
    let view = waves::derive(&scan, &state);
    let scopes: Vec<&str> = view
        .worktree_workstreams
        .iter()
        .map(|ws| ws.name.as_str())
        .collect();
    assert_eq!(scopes, [TIDE]);
    let ids: Vec<&str> = view.workstreams[TIDE]
        .worktree_phases
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ids, ["71", "72"]);
    assert_eq!(state, before);

    // Before the state is loaded main's own workstreams are not in it, and still are not
    // taken for worktree-only ones.
    put(
        &tide,
        &format!(".planning/workstreams/{WS14}/phases/29-wake-word/29-CONTEXT.md"),
        "ctx\n",
    );
    let scan = scan_project_with(&root, &[], SystemTime::now());
    assert!(
        !entry(&scan, WS14)
            .expect("v0.14 has a new phase")
            .worktree_only
    );
    let view = waves::derive(&scan, &Default::default());
    assert_eq!(view.worktree_workstreams.len(), 1);
    assert_eq!(view.worktree_workstreams[0].name, TIDE);
}

/// Commit everything in `root`.
fn commit_all(root: &Path, message: &str) {
    assert!(git(root, &["add", "-A", ".planning"]), "git add");
    assert!(
        git(root, &["commit", "-m", message, "--quiet"]),
        "git commit"
    );
}

/// Main archived the workstream; a worktree from before still has it, with one phase more.
/// It stays archived, also under the name `workstream complete` gives a second archive.
#[test]
fn an_archived_workstream_does_not_return_as_a_worktree_only_workstream() {
    for archive in [
        "ws-v3-tide-tables-2026-03-14",
        "ws-v3-tide-tables-2026-03-14-2",
    ] {
        let Some((_tmp, root)) = workstream_repo() else {
            return;
        };
        put_tide_tables(&root);
        commit_all(&root, "tide tables");
        let stale = add_worktree(&root, "gsd/tide-tables", ".claude/worktrees/tide");
        put(
            &stale,
            &format!(".planning/workstreams/{TIDE}/phases/73-moon-dial/73-01-PLAN.md"),
            "# plan\n",
        );
        let milestones = root.join(".planning/milestones");
        std::fs::create_dir_all(&milestones).expect("milestones");
        std::fs::rename(
            root.join(".planning/workstreams").join(TIDE),
            milestones.join(archive),
        )
        .expect("archive");
        commit_all(&root, "archive");

        let scan = scan(&root);
        assert!(entry(&scan, TIDE).is_none(), "{archive}: {scan:?}");
    }
}

/// Once main has the workstream too, it is main's.
#[test]
fn a_merged_workstream_is_no_worktree_only_workstream() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let tide = add_worktree(&root, "gsd/tide-tables", ".claude/worktrees/tide");
    put_tide_tables(&tide);
    commit_all(&tide, "tide tables");
    assert!(entry(&scan(&root), TIDE).is_some_and(|ws| ws.worktree_only));

    assert!(git(
        &root,
        &["merge", "--quiet", "--ff-only", "gsd/tide-tables"]
    ));
    let scan = scan(&root);
    assert!(entry(&scan, TIDE).is_none(), "{scan:?}");
    let state = parse_project_state(&root.join(".planning"));
    let view = waves::derive(&scan, &state);
    assert!(view.worktree_workstreams.is_empty());

    // The worktree goes on: main's workstream has a phase only the worktree holds.
    put(
        &tide,
        &format!(".planning/workstreams/{TIDE}/phases/73-moon-dial/73-01-PLAN.md"),
        "# plan\n",
    );
    let scan = scan_project_with(&root, &[], SystemTime::now());
    let ws = entry(&scan, TIDE).expect("a phase main lacks");
    assert!(!ws.worktree_only);
    assert_eq!(phase_ids(ws), ["73"]);
    assert!(waves::derive(&scan, &state).worktree_workstreams.is_empty());
}

/// Two worktrees hold the same workstream: it is there once, and its phase is the copy
/// that is further along.
#[test]
fn a_worktree_only_workstream_in_two_worktrees_is_listed_once() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let dir = format!(".planning/workstreams/{TIDE}/phases/71-harbor-map");
    let behind = add_worktree(&root, "gsd/behind", ".claude/worktrees/behind");
    let further = add_worktree(&root, "gsd/further", ".claude/worktrees/further");
    for wt in [&behind, &further] {
        put(wt, &format!("{dir}/71-01-PLAN.md"), "# plan\n");
    }
    put(&further, &format!("{dir}/71-01-SUMMARY.md"), "# summary\n");

    let scan = scan(&root);
    let entries = scan.workstreams.iter().filter(|ws| ws.name == TIDE);
    assert_eq!(entries.count(), 1);
    let ws = entry(&scan, TIDE).expect("an entry");
    assert_eq!(phase_ids(ws), ["71"]);
    let phase = &ws.worktree_phases[0];
    assert_eq!(phase.short_ref.as_raw_for_logic_only(), "further");
    assert_eq!((phase.plans_done, phase.plans_total), (1, 1));
}

/// A branch without a worktree, and a worktree whose directory is gone, hold nothing.
#[test]
fn a_worktree_only_workstream_goes_with_its_worktree() {
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let path = ".claude/worktrees/tide";
    let tide = add_worktree(&root, "gsd/tide-tables", path);
    put_tide_tables(&tide);
    commit_all(&tide, "tide tables");
    assert!(entry(&scan(&root), TIDE).is_some());

    // git lists a worktree whose directory was deleted by hand as prunable.
    std::fs::remove_dir_all(&tide).expect("delete the worktree's directory");
    assert!(entry(&scan(&root), TIDE).is_none());

    assert!(git(&root, &["worktree", "prune"]));
    assert!(git(
        &root,
        &["worktree", "add", "--quiet", path, "gsd/tide-tables"]
    ));
    assert!(entry(&scan(&root), TIDE).is_some());
    assert!(git(&root, &["worktree", "remove", "--force", path]));
    assert!(git(
        &root,
        &["rev-parse", "--verify", "--quiet", "gsd/tide-tables"]
    ));
    assert!(entry(&scan(&root), TIDE).is_none());
}

/// A branch that moved the project's own phases into a workstream (`workstream create`
/// does that to a project without workstreams) adds none of them a second time, and an
/// agent there stays with the project. A new phase next to them shows, and so does one
/// that only shares its number with a phase of the project.
#[test]
fn a_worktree_only_workstream_leaves_out_phases_moved_from_the_project() {
    const PHASE: &str = "16-raw-can-button-replay-poc";
    let Some((_tmp, root)) = workstream_repo() else {
        return;
    };
    let mover = add_agent_worktree(&root, "agent-p16-01-1790386401");
    let phases = format!(".planning/workstreams/{TIDE}/phases");
    std::fs::create_dir_all(mover.join(&phases)).expect("the workstream");
    std::fs::rename(
        mover.join(".planning/phases").join(PHASE),
        mover.join(&phases).join(PHASE),
    )
    .expect("move the phase");
    put(
        &mover,
        &format!("{phases}/{PHASE}/16-01-SUMMARY.md"),
        "# summary\n",
    );

    let moved_only = scan(&root);
    assert!(entry(&moved_only, TIDE).is_none(), "{moved_only:?}");
    let row = row_of(&moved_only, "agent-p16-01-1790386401");
    assert_eq!(row.plan, Some(plan("16-01")));
    assert_eq!(row.workstream, None);

    put(
        &mover,
        &format!("{phases}/73-moon-dial/73-01-PLAN.md"),
        "# plan\n",
    );
    let with_new = scan(&root);
    let ws = entry(&with_new, TIDE).expect("the new phase");
    assert_eq!(phase_ids(ws), ["73"]);
    let keys: Vec<&str> = ws.worktree_plans.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["73"]);
    assert!(ws.unmerged.is_empty(), "{:?}", ws.unmerged);

    // Main archives the phase: it still has it.
    let archive = root.join(".planning/milestones/v0.12-phases");
    std::fs::create_dir_all(&archive).expect("archive");
    std::fs::rename(
        root.join(".planning/phases").join(PHASE),
        archive.join(PHASE),
    )
    .expect("archive the phase");
    assert_eq!(
        phase_ids(entry(&scan(&root), TIDE).expect("an entry")),
        ["73"]
    );

    // Another worktree's workstream has a phase 16 of its own.
    let other = add_worktree(&root, "gsd/other", ".claude/worktrees/other");
    put(
        &other,
        ".planning/workstreams/v5-dry-dock/phases/16-crane-plan/16-01-PLAN.md",
        "# plan\n",
    );
    let ws = scan(&root);
    let ws = entry(&ws, "v5-dry-dock").expect("a workstream of its own");
    assert_eq!(phase_ids(ws), ["16"]);
}
