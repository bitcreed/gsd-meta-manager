//! Workstream scopes for the agents scan: bare phase numbers repeat across the project and its
//! workstreams. Read-only, directory names only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use super::waves::{plan_ref_of_stem, PlanRef};
use super::{unmerged, worktree_phases, worktrees};
use crate::state_reader::disk_status;
use crate::state_reader::owner_items::is_workstream_name;
use crate::state_reader::phase_identity::IdentityContext;

/// Sorted sub-directory names, none if unreadable; matches `load_workstreams`. In a linked worktree
/// an agent may have chosen a name.
pub fn names(planning: &Path) -> Vec<String> {
    let mut out: Vec<String> = unmerged::subdirs(&planning.join("workstreams"))
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    out.sort();
    out
}

/// Workstreams only a live linked worktree holds: not in `known` or main (the project may be
/// registered at a worktree), not archived, a GSD-accepted name, no link. None when main cannot be
/// listed: unknown is not absent.
/// Limits: a reused archived name stays hidden, one main deleted without archiving still shows, and
/// phases only in the worktree's ROADMAP.md are not seen.
pub fn worktree_only_names(
    core: &worktrees::CoreScan,
    project_root: &Path,
    known: &[String],
) -> Vec<String> {
    let live = live_worktrees(core, project_root);
    if live.is_empty() {
        return Vec::new();
    }
    let main_root = core.main_worktree.as_deref().unwrap_or(project_root);
    let main_planning = core.in_checkout(main_root, Path::new(".planning"));
    let (Some(in_main), Some(milestones)) = (
        entries_if_known(&main_planning.join("workstreams")),
        entries_if_known(&main_planning.join("milestones")),
    ) else {
        return Vec::new();
    };
    let found: BTreeSet<String> = live
        .into_iter()
        .flat_map(|path| real_subdirs(&core.in_checkout(path, Path::new(".planning/workstreams"))))
        .filter(|name| is_workstream_name(name))
        .filter(|name| !known.contains(name) && !in_main.contains(name))
        .filter(|name| !milestones.iter().any(|entry| is_archive_of(entry, name)))
        .collect();
    found.into_iter().collect()
}

fn live_worktrees<'a>(core: &'a worktrees::CoreScan, project_root: &Path) -> Vec<&'a Path> {
    let main_root = core.main_worktree.as_deref().unwrap_or(project_root);
    core.worktrees
        .iter()
        .filter(|wt| !wt.prunable && wt.path != main_root)
        .map(|wt| wt.path.as_path())
        .collect()
}

/// The entry names of `dir`; empty when there is no `dir`, and `None` when what it
/// holds cannot be told.
fn entries_if_known(dir: &Path) -> Option<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut names = Vec::new();
    for entry in entries {
        // A name that is not UTF-8 equals no workstream name.
        names.extend(entry.ok()?.file_name().into_string().ok());
    }
    Some(names)
}

/// The names of the directories in `dir` that are no links; empty when it cannot be read.
fn real_subdirs(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// gsd-core's `workstream complete` moves one to `ws-<name>-<YYYY-MM-DD>[-N]`; matched from the
/// name, which can hold dashes and dates itself.
fn is_archive_of(entry: &str, name: &str) -> bool {
    static DATED: OnceLock<Regex> = OnceLock::new();
    let dated = DATED.get_or_init(|| {
        Regex::new(r"^-[0-9]{4}-[0-9]{2}-[0-9]{2}(-[0-9]+)?$").expect("static regex")
    });
    entry
        .strip_prefix("ws-")
        .and_then(|rest| rest.strip_prefix(name))
        .is_some_and(|rest| dated.is_match(rest))
}

/// Phases a worktree only moved into `name` (gsd-core's `workstream create`), which would show
/// twice. Number and slug must match, as workstreams number on their own.
pub fn moved_phases(
    core: &worktrees::CoreScan,
    project_root: &Path,
    name: &str,
    identity: &IdentityContext,
) -> BTreeSet<String> {
    let planning = Path::new(".planning");
    let main_root = core.main_worktree.as_deref().unwrap_or(project_root);
    let in_main = worktree_phases::phase_dirs(&core.in_checkout(main_root, planning), identity);
    let mut moved = BTreeSet::new();
    for path in live_worktrees(core, project_root) {
        let base = core.in_checkout(path, planning);
        let own = worktree_phases::phase_dirs(&base, identity);
        let held = worktree_phases::phase_dirs(&scope_planning(&base, Some(name)), identity);
        let missing = held
            .into_iter()
            .filter(|dir| in_main.contains(dir) && !own.contains(dir));
        moved.extend(missing.map(|(key, _)| key));
    }
    moved
}

/// `base/workstreams/<name>`, or `base` for the project.
pub fn scope_planning(base: &Path, workstream: Option<&str>) -> PathBuf {
    match workstream {
        None => base.to_path_buf(),
        Some(name) => base.join("workstreams").join(name),
    }
}

/// Read once per scan; each scope's phase directories are looked up under its own identity.
#[derive(Default)]
pub struct ScopeIdentities {
    project: IdentityContext,
    workstreams: BTreeMap<String, IdentityContext>,
}

impl ScopeIdentities {
    pub fn load(planning: &Path, names: &[String]) -> Self {
        ScopeIdentities {
            project: IdentityContext::load(planning),
            workstreams: names
                .iter()
                .map(|name| {
                    (
                        name.clone(),
                        IdentityContext::load(&scope_planning(planning, Some(name))),
                    )
                })
                .collect(),
        }
    }

    /// `None` is the project; an unknown workstream reads as the project.
    pub fn get(&self, scope: Option<&str>) -> &IdentityContext {
        scope
            .and_then(|name| self.workstreams.get(name))
            .unwrap_or(&self.project)
    }
}

/// FIX and GAPCLOSURE entries are never plan partners.
fn plan_entries(dir: &Path, plan: &PlanRef, identity: &IdentityContext) -> Vec<String> {
    unmerged::names(dir)
        .into_iter()
        .filter(|name| {
            if name.contains("-FIX-") || name.ends_with("-GAPCLOSURE-SUMMARY.md") {
                return false;
            }
            let stem = name
                .strip_suffix("-PLAN.md")
                .or_else(|| name.strip_suffix("-SUMMARY.md"));
            stem.and_then(|stem| plan_ref_of_stem(identity, stem))
                .is_some_and(|found| found == *plan)
        })
        .collect()
}

/// A token is a run of [`crate::text::is_identity_char`] characters; trailing sentence dots are
/// ignored.
fn names_token(text: &str, name: &str) -> bool {
    text.split(|c: char| !crate::text::is_identity_char(c))
        .any(|token| token == name || token.trim_end_matches('.') == name)
}

/// `None` when none or several are named; a name only chooses among candidates, never builds a
/// path.
pub(super) fn named<'a>(candidates: &[Option<&'a str>], texts: &[&str]) -> Option<&'a str> {
    let mut named = candidates
        .iter()
        .flatten()
        .copied()
        .filter(|name| texts.iter().any(|text| names_token(text, name)));
    let only = named.next()?;
    named.next().is_none().then_some(only)
}

/// Candidates are the project and each workstream with a directory for the plan's phase: one named
/// in `texts` wins, else the only one whose worktree copy has a plan entry main lacks, else the
/// only candidate, else the project.
/// Names come from `read_dir`, never from `texts`.
#[cfg(test)]
pub fn resolve(
    plan: &PlanRef,
    texts: &[&str],
    wt_planning: &Path,
    main_planning: &Path,
    names: &[String],
) -> Option<String> {
    resolve_with(
        plan,
        texts,
        wt_planning,
        main_planning,
        names,
        &ScopeIdentities::default(),
    )
}

/// [`resolve`] under each scope's phase identity.
pub fn resolve_with(
    plan: &PlanRef,
    texts: &[&str],
    wt_planning: &Path,
    main_planning: &Path,
    names: &[String],
    identities: &ScopeIdentities,
) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let padded = plan.phase.padded();
    let find = |base: &Path, scope: Option<&str>| {
        disk_status::find_phase_dir_with(
            &scope_planning(base, scope),
            &padded,
            identities.get(scope),
        )
    };
    let scopes = std::iter::once(None).chain(names.iter().map(|n| Some(n.as_str())));
    let candidates: Vec<Option<&str>> = scopes
        .filter(|s| find(main_planning, *s).is_some() || find(wt_planning, *s).is_some())
        .collect();
    let owned = |scope: Option<&str>| scope.map(str::to_string);

    if let Some(only) = named(&candidates, texts) {
        return Some(only.to_string());
    }

    let with_evidence: Vec<Option<&str>> = candidates
        .iter()
        .copied()
        .filter(|scope| {
            let Some(wt_dir) = find(wt_planning, *scope) else {
                return false;
            };
            let main_has: Vec<String> = find(main_planning, *scope)
                .map(|dir| plan_entries(&dir, plan, identities.get(*scope)))
                .unwrap_or_default();
            plan_entries(&wt_dir, plan, identities.get(*scope))
                .iter()
                .any(|entry| !main_has.contains(entry))
        })
        .collect();
    if let [only] = with_evidence.as_slice() {
        return owned(*only);
    }

    if let [only] = candidates.as_slice() {
        return owned(*only);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lists_workstream_directories_sorted_and_skips_files() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let ws = tmp.path().join("workstreams");
        std::fs::create_dir_all(ws.join("v0-14-voice")).unwrap();
        std::fs::create_dir_all(ws.join("v0-13-beta")).unwrap();
        std::fs::write(ws.join("README.md"), "").unwrap();
        assert_eq!(names(tmp.path()), vec!["v0-13-beta", "v0-14-voice"]);
        assert!(names(&tmp.path().join("missing")).is_empty());
    }

    const WS13: &str = "v0-13-public-beta";
    const WS14: &str = "v0-14-voice-assistant";

    /// A main and a worktree `.planning`: project 16-01, v0.13 16-01, v0.14 26-01.
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("temp dir");
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        for base in [&main, &wt] {
            for rel in [
                "phases/16-raw-can/16-01-PLAN.md",
                &format!("workstreams/{WS13}/phases/16-beta/16-01-PLAN.md"),
                &format!("workstreams/{WS14}/phases/26-ptt/26-01-PLAN.md"),
            ] {
                touch(base, rel);
            }
        }
        (tmp, main, wt)
    }

    fn touch(base: &Path, rel: &str) {
        let path = base.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    fn ws_names() -> Vec<String> {
        vec![WS13.to_string(), WS14.to_string()]
    }

    fn pr(id: &str) -> PlanRef {
        PlanRef::from_id(id).expect("valid id")
    }

    #[test]
    fn resolve_picks_the_scope_by_naming_then_evidence_then_uniqueness() {
        let (_tmp, main, wt) = fixture();
        let names = ws_names();
        let resolve = |id: &str, texts: &[&str]| resolve(&pr(id), texts, &wt, &main, &names);

        // Evidence: the worktree's v0.13 copy holds a SUMMARY main's lacks.
        touch(
            &wt,
            &format!("workstreams/{WS13}/phases/16-beta/16-01-SUMMARY.md"),
        );
        assert_eq!(resolve("16-01", &[]), Some(WS13.to_string()));

        // Naming outranks evidence, among candidates only.
        assert_eq!(
            resolve(
                "16-01",
                &["Execute plan 1 of phase 16 --ws v0-13-public-beta"]
            ),
            Some(WS13.to_string())
        );
        // A token naming a workstream that holds no phase-16 directory is
        // ignored: v0.14 has none, so evidence still decides.
        assert_eq!(
            resolve("16-01", &["gsd run v0-14-voice-assistant"]),
            Some(WS13.to_string())
        );

        // Uniqueness: only v0.14 holds a phase 26.
        assert_eq!(resolve("26-01", &[]), Some(WS14.to_string()));
        // No scope holds phase 99.
        assert_eq!(resolve("99-01", &[]), None);
        // No workstreams: never a workstream, and nothing is read.
        assert_eq!(super::resolve(&pr("26-01"), &[], &wt, &main, &[]), None);
    }

    /// A custom plan finds its phase directory in a workstream through that
    /// workstream's own identity (its config and ROADMAP), and not without it.
    #[test]
    fn resolve_with_finds_a_custom_phase_through_the_scope_identity() {
        use crate::agents::waves::PlanPhase;
        let tmp = tempfile::tempdir().expect("temp dir");
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        for base in [&main, &wt] {
            touch(
                base,
                "workstreams/ws-a/phases/CCM-AUTH-login/AUTH-01-PLAN.md",
            );
            touch(base, "workstreams/ws-b/phases/CCM-OTHER-x/OTHER-01-PLAN.md");
        }
        std::fs::write(
            main.join("workstreams/ws-a/config.json"),
            r#"{"phase_naming":"custom","project_code":"CCM"}"#,
        )
        .unwrap();
        std::fs::write(
            main.join("workstreams/ws-a/ROADMAP.md"),
            "### Phase AUTH: Login\n",
        )
        .unwrap();
        let names = vec!["ws-a".to_string(), "ws-b".to_string()];
        let plan = PlanRef {
            phase: PlanPhase::Id("AUTH".to_string()),
            plan: 1,
        };
        let identities = ScopeIdentities::load(&main, &names);
        assert!(identities.get(Some("ws-a")).is_custom());
        assert!(!identities.get(None).is_custom());
        assert_eq!(
            resolve_with(&plan, &[], &wt, &main, &names, &identities),
            Some("ws-a".to_string())
        );
        // Without the identity layer no scope holds that phase.
        assert_eq!(
            resolve_with(&plan, &[], &wt, &main, &names, &ScopeIdentities::default()),
            None
        );
        // No workstreams: never a workstream.
        assert_eq!(resolve_with(&plan, &[], &wt, &main, &[], &identities), None);
    }

    #[test]
    fn resolve_leaves_an_ambiguous_plan_with_the_project() {
        let (_tmp, main, wt) = fixture();
        let names = ws_names();
        let resolve = |id: &str, texts: &[&str]| resolve(&pr(id), texts, &wt, &main, &names);

        // No evidence and two candidate scopes with a phase 16: the project.
        assert_eq!(resolve("16-01", &[]), None);
        // Evidence in the PROJECT's copy only: the project.
        touch(&wt, "phases/16-raw-can/16-01-SUMMARY.md");
        assert_eq!(resolve("16-01", &[]), None);
        // Evidence in both copies is ambiguous again: the project.
        touch(
            &wt,
            &format!("workstreams/{WS13}/phases/16-beta/16-01-SUMMARY.md"),
        );
        assert_eq!(resolve("16-01", &[]), None);
        // FIX and GAPCLOSURE entries are never plan evidence.
        let (_tmp2, main2, wt2) = fixture();
        touch(
            &wt2,
            &format!("workstreams/{WS13}/phases/16-beta/16-01-FIX-SUMMARY.md"),
        );
        touch(
            &wt2,
            &format!("workstreams/{WS13}/phases/16-beta/16-01-GAPCLOSURE-SUMMARY.md"),
        );
        assert_eq!(resolve_in(&main2, &wt2, "16-01"), None);
        // Two candidate workstreams named at once is not a naming win.
        touch(
            &main,
            &format!("workstreams/{WS14}/phases/16-x/16-01-PLAN.md"),
        );
        touch(
            &wt,
            &format!("workstreams/{WS14}/phases/16-x/16-01-PLAN.md"),
        );
        assert_eq!(
            resolve("16-01", &["v0-13-public-beta v0-14-voice-assistant"]),
            None
        );
    }

    fn resolve_in(main: &Path, wt: &Path, id: &str) -> Option<String> {
        resolve(&pr(id), &[], wt, main, &ws_names())
    }

    #[test]
    fn a_workstream_named_at_the_end_of_a_sentence_is_recognized() {
        assert!(names_token(
            "Execute plan 01 of phase 16 in workstream v0-13-public-beta.",
            WS13
        ));
        assert!(names_token("in v0-13-public-beta...", WS13));
        assert!(!names_token("in v0-13-public-beta-2.", WS13));
        assert!(!names_token("in v0-13-public-beta.2", WS13));
        assert!(names_token("in beta.", "beta."), "a name may end in a dot");
    }

    #[test]
    fn scope_planning_joins_the_workstream_only_for_a_workstream() {
        let base = Path::new("/p/.planning");
        assert_eq!(scope_planning(base, None), base);
        assert_eq!(
            scope_planning(base, Some("v1")),
            Path::new("/p/.planning/workstreams/v1")
        );
    }

    const TIDE: &str = "v3-tide-tables";

    /// `main` and one live linked worktree of it.
    fn core(main: &Path, holder: &Path) -> worktrees::CoreScan {
        worktrees::CoreScan {
            main_worktree: Some(main.to_path_buf()),
            base_sha: None,
            worktrees: vec![worktrees::CoreWorktree {
                path: holder.to_path_buf(),
                branch: None,
                locked: None,
                prunable: false,
                agent_pattern: false,
                agent_id: None,
                branch_plan: None,
                ledger_plans: Vec::new(),
            }],
            project_rel: PathBuf::new(),
        }
    }

    /// A main without workstreams and a worktree with `v3-tide-tables`.
    fn tide_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("temp dir");
        let main = tmp.path().join("main");
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(main.join(".planning/phases")).unwrap();
        std::fs::create_dir_all(wt.join(".planning/workstreams").join(TIDE)).unwrap();
        (tmp, main, wt)
    }

    fn held(main: &Path, wt: &Path) -> Vec<String> {
        worktree_only_names(&core(main, wt), main, &[])
    }

    #[test]
    fn the_archive_of_a_worktree_only_workstream_is_told_from_that_of_another() {
        for (archive, hidden) in [
            ("ws-v3-tide-tables-2026-03-14", true),
            ("ws-v3-tide-tables-2026-03-14-2", true),
            ("ws-v3-tide-tables-2026-03-14-12", true),
            // Of `v3-tide-tables-beta` and of `v3-tide-tables-2026-03-14`.
            ("ws-v3-tide-tables-beta-2026-03-14", false),
            ("ws-v3-tide-tables-2026-03-14-2026-05-01", false),
            ("ws-v3-tide-tables", false),
            ("ws-v3-tide-tables-2026-03", false),
            ("ws-v3-tide-tables-2026-03-14-b", false),
            ("v3-tide-tables-2026-03-14", false),
            ("ws-other-2026-03-14", false),
        ] {
            let (_tmp, main, wt) = tide_fixture();
            std::fs::create_dir_all(main.join(".planning/milestones").join(archive)).unwrap();
            let expected: &[&str] = if hidden { &[] } else { &[TIDE] };
            assert_eq!(held(&main, &wt), expected, "{archive}");
        }
    }

    /// What main cannot say is not "main does not have it".
    #[test]
    fn an_unreadable_main_reports_no_worktree_only_workstream() {
        for unreadable in ["milestones", "workstreams"] {
            let (_tmp, main, wt) = tide_fixture();
            assert_eq!(held(&main, &wt), [TIDE]);
            std::fs::write(main.join(".planning").join(unreadable), "").unwrap();
            assert!(held(&main, &wt).is_empty(), "{unreadable}");
        }
    }

    #[test]
    fn a_worktree_only_workstream_needs_a_name_gsd_accepts() {
        let (_tmp, main, wt) = tide_fixture();
        let workstreams = wt.join(".planning/workstreams");
        for name in ["bad name", "-x", "a\u{1b}[31mb", "caf\u{e9}"] {
            // A file system can refuse such a name; then there is nothing to report.
            let _ = std::fs::create_dir(workstreams.join(name));
        }
        std::fs::write(workstreams.join("README.md"), "").unwrap();
        assert_eq!(held(&main, &wt), [TIDE]);
    }

    /// A link would show one workstream under two names.
    #[cfg(unix)]
    #[test]
    fn a_link_is_no_worktree_only_workstream() {
        let (_tmp, main, wt) = tide_fixture();
        let link = wt.join(".planning/workstreams/v4-alias");
        std::os::unix::fs::symlink(TIDE, &link).unwrap();
        assert!(link.is_dir());
        assert_eq!(held(&main, &wt), [TIDE]);
    }

    /// The project can be registered at a linked worktree: main's workstreams are not the
    /// project's then, and are still not worktree-only.
    #[test]
    fn main_is_asked_for_a_worktree_only_workstream_besides_the_project() {
        let (_tmp, main, wt) = tide_fixture();
        let known = vec![TIDE.to_string()];
        assert!(worktree_only_names(&core(&main, &wt), &wt, &known).is_empty());
        std::fs::create_dir_all(main.join(".planning/workstreams").join(TIDE)).unwrap();
        assert!(worktree_only_names(&core(&main, &wt), &wt, &[]).is_empty());
    }
}
