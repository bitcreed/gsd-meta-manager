//! The TUI's render surface, checked by derivation: untrusted text must reach a cell through
//! [`crate::text::render_for_terminal`] or [`display_identity`]. The compiler forces every
//! [`Screen`](super::Screen) to be adjudicated ([`RenderAdjudicated`](super::RenderAdjudicated)), a
//! source walk finds screens without a probe fixture, and the probe inspects rendered cells, not
//! source.
//! Not bounded (silent under-detection): states no fixture builds (e.g. the Defaults dropdown),
//! homoglyphs, surfaces not drawn through `Screen::render`, screens from a proc macro or with an
//! `impl` header over [`IMPL_HEADER_JOIN_LINES`] lines. A `Paragraph` drops zero-width graphemes,
//! so the raw-absence assertion has no power there.

use super::{
    AppContext, RenderDisposition, Screen, RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY,
};
use crate::test_support::LOOK_ALIKE_PAIRS;
use crate::text::{display_identity, is_invisible_formatting_char};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// An adjudicated screen with no row here is rendered by no committed control; what it draws is
/// declared on the screen ([`RenderAdjudicated`](super::RenderAdjudicated)).
type FixtureRow = (&'static str, &'static str);

const SCREEN_IDENTITY_DISPOSITIONS: &[FixtureRow] = &[
    ("AckConfirmScreen", "src/ui/screens/ack_confirm.rs"),
    ("AddProjectScreen", "src/ui/screens/add_project.rs"),
    ("AnswerScreen", "src/ui/screens/driver_steer.rs"),
    (
        "ConfigApplyScreen",
        "src/ui/screens/config_apply_confirm.rs",
    ),
    ("ControlChooserScreen", "src/ui/screens/driver_steer.rs"),
    ("CreateProjectScreen", "src/ui/screens/create_project.rs"),
    ("DeleteConfirmScreen", "src/ui/screens/delete_confirm.rs"),
    ("DetailScreen", "src/ui/screens/detail.rs"),
    ("DriverConfirmScreen", "src/ui/screens/driver_confirm.rs"),
    ("EditChooserScreen", "src/ui/screens/driver_steer.rs"),
    ("EditLintConfirmScreen", "src/ui/screens/driver_steer.rs"),
    ("EnqueueScreen", "src/ui/screens/enqueue.rs"),
    ("HelpScreen", "src/ui/screens/help.rs"),
    ("InboxScreen", "src/ui/screens/inbox.rs"),
    ("LaunchFormScreen", "src/ui/screens/driver_launch.rs"),
    ("LintPopupScreen", "src/ui/screens/driver_launch.rs"),
    ("NormalScreen", "src/ui/screens/normal.rs"),
    ("OneoffScreen", "src/ui/screens/oneoff.rs"),
    ("OneoffViewerScreen", "src/ui/screens/oneoff_viewer.rs"),
    ("OwnerFileViewScreen", "src/ui/screens/owner_file_view.rs"),
    ("PoliteStopScreen", "src/ui/screens/driver_steer.rs"),
    ("PreferencesScreen", "src/ui/screens/preferences.rs"),
    (
        "QueueDeleteConfirmScreen",
        "src/ui/screens/queue_delete_confirm.rs",
    ),
    ("SettleChooserScreen", "src/ui/screens/settle_popup.rs"),
    ("SettleConfirmScreen", "src/ui/screens/settle_popup.rs"),
    ("SettlePhaseScreen", "src/ui/screens/settle_popup.rs"),
    ("SettleReasonScreen", "src/ui/screens/settle_popup.rs"),
    ("SettleStopScreen", "src/ui/screens/settle_popup.rs"),
    ("SlugInputScreen", "src/ui/screens/driver_launch.rs"),
    (
        "UnsandboxedConfirmScreen",
        "src/ui/screens/driver_launch.rs",
    ),
];

const SRC_ROOT: &str = "src";

/// Assembled at runtime from two halves, so this file's own source does not match the walk.
const IMPL_HEAD: &str = "Screen";
const IMPL_TAIL: &str = " for ";

/// Split for the same reason as [`IMPL_HEAD`].
const ADJ_HEAD: &str = "RenderAdj";
const ADJ_MID: &str = "udicated";

/// The macro's own body is the one legitimate match, recognised by `$crate`, which is valid only
/// there. Exempting a line or the whole file would go stale or blind the census.
const MACRO_BODY_MARKER: &str = "$crate";

/// One source file: its path relative to the crate root, and its numbered lines.
type SourceFile = (String, Vec<(usize, String)>);

/// `(type name, path)`: keyed by name alone, two screens of one name would collapse and one go
/// unchecked.
type ScreenSite = (String, String);

/// The sites the walk could name and those it could not, which are reported rather than skipped.
struct SourceCensus {
    implementors: std::collections::BTreeSet<ScreenSite>,
    /// `path:line` for every `impl` whose type name the scan could not extract.
    unnameable: Vec<String>,
}

/// Bounded so an unclosed brace cannot make the join swallow the file.
const IMPL_HEADER_JOIN_LINES: usize = 4;

/// A wrapped header is one unit to the compiler and must be one here. Stops at `{`, a blank line or
/// [`IMPL_HEADER_JOIN_LINES`] lines; comment lines are dropped so a doc comment cannot forge a
/// member.
fn join_logical_impl_header(lines: &[(usize, String)], start: usize) -> String {
    let mut logical = lines[start].1.trim().to_string();
    let mut taken = 1;
    let mut index = start;
    while !logical.contains('{') && taken < IMPL_HEADER_JOIN_LINES && index + 1 < lines.len() {
        index += 1;
        let next = lines[index].1.trim();
        if next.is_empty() {
            break;
        }
        taken += 1;
        if next.starts_with("//") {
            continue;
        }
        logical.push(' ');
        logical.push_str(next);
    }
    logical
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<SourceFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            collect(&path, base, out);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let relative = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let lines = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.to_string()))
            .collect();
        out.push((relative, lines));
    }
}

/// Every Rust file under `src/`, sorted, asserted non-empty; both censuses walk this one set.
fn walked_source_files() -> Vec<SourceFile> {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect(&base.join(SRC_ROOT), &base, &mut files);
    assert!(
        !files.is_empty(),
        "the census walked {SRC_ROOT}/ and found no Rust source at all, which \
         means it is enumerating nothing — a clean result here would be a walk \
         that never looked"
    );
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// `mod sealed` is `pub(crate)`, so any module could hand-write the adjudication impl; going
/// through the macro is convention, which this turns red.
fn adjudication_impl_offences(files: &[SourceFile]) -> Vec<String> {
    let needle = format!("{ADJ_HEAD}{ADJ_MID}{IMPL_TAIL}");
    let mut out = Vec::new();
    for (path, lines) in files {
        for (index, (number, line)) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || !trimmed.starts_with("impl") {
                continue;
            }
            let logical = join_logical_impl_header(lines, index);
            if !logical.contains(&needle) {
                continue;
            }
            if logical.contains(MACRO_BODY_MARKER) {
                continue;
            }
            out.push(format!("{path}:{number}"));
        }
    }
    out
}

/// The [`Screen`](super::Screen) implementors under `src/` with their files. Unreadable entries are
/// skipped, unnameable `impl`s reported, and an empty result fails, so a walk that saw nothing
/// cannot report clean.
fn screen_implementors_from_source() -> SourceCensus {
    let files = walked_source_files();

    let needle = format!("{IMPL_HEAD}{IMPL_TAIL}");
    let mut implementors: std::collections::BTreeSet<ScreenSite> =
        std::collections::BTreeSet::new();
    let mut unnameable: Vec<String> = Vec::new();
    for (path, lines) in &files {
        for (index, (number, line)) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || !trimmed.starts_with("impl") {
                continue;
            }
            let logical = join_logical_impl_header(lines, index);
            let Some(at) = logical.find(&needle) else {
                continue;
            };
            let name: String = logical[at + needle.len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                // Reported, never skipped: a silently short census is the harm this prevents.
                unnameable.push(format!("{path}:{number}"));
                continue;
            }
            implementors.insert((name, path.clone()));
        }
    }
    assert!(
        !implementors.is_empty(),
        "the census walked {} source files and found no trait implementors at \
         all. Either the trait was renamed or the needle stopped matching; \
         either way this census is now enumerating nothing.",
        files.len()
    );
    SourceCensus {
        implementors,
        unnameable,
    }
}

/// Pure, so synthetic pairs can prove that it still compares.
fn census_offences(
    derived: &std::collections::BTreeSet<ScreenSite>,
    table: &std::collections::BTreeSet<ScreenSite>,
    unnameable: &[String],
) -> Vec<String> {
    let mut offences = Vec::new();

    let paths_recorded_for = |name: &str, set: &std::collections::BTreeSet<ScreenSite>| {
        set.iter()
            .filter(|(candidate, _)| candidate == name)
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>()
    };

    for site in derived {
        if table.contains(site) {
            continue;
        }
        let (name, path) = site;
        let recorded = paths_recorded_for(name, table);
        if recorded.is_empty() {
            offences.push(format!(
                "UNFIXTURED IMPLEMENTOR: `{name}` (in {path}) implements the \
                 trait but no row gives it a probe fixture, so nothing renders \
                 it and its adjudication is never CHECKED against a real render. \
                 Add a row to SCREEN_IDENTITY_DISPOSITIONS and an arm to \
                 `fixture_for`. (Renamed 2026-08-27 from `UNADJUDICATED \
                 IMPLEMENTOR`: since 21-26 an unadjudicated screen does not \
                 compile at all, so this message can no longer be about \
                 adjudication without lying about which mechanism failed.)"
            ));
        } else {
            offences.push(format!(
                "RELOCATED IMPLEMENTOR: `{name}` has a fixture row at {recorded:?} \
                 but the walk found an implementation at {path}. Either the \
                 screen moved and the row's path outlived it, or there are TWO \
                 same-named implementors in different files and only one of them \
                 is fixtured. The census keys on (type name, path) precisely so \
                 the second case cannot collapse into the first and go unchecked \
                 (IN-01); re-read the render and re-state the row."
            ));
        }
    }

    for site in table {
        if derived.contains(site) {
            continue;
        }
        let (name, path) = site;
        if paths_recorded_for(name, derived).is_empty() {
            offences.push(format!(
                "STALE ROW: `{name}` has a fixture row at {path} but the walk found \
                 no such implementor. Either the screen was deleted and the row \
                 outlived it, or the walk stopped reaching it — and a table that \
                 outlives its subject is how a reader is told a surface is \
                 covered when it is not."
            ));
        }
    }

    for site in unnameable {
        offences.push(format!(
            "UNNAMEABLE IMPLEMENTATION: an implementation of the trait at {site} \
             has a type name this scan cannot extract — it is macro-generated, or \
             carries a generic parameter, or is spelled in some way the extractor \
             does not handle. It COMPILES, so it is adjudicated: the sealed \
             supertrait saw to that. What nobody has checked is whether it has a \
             probe fixture, which is this walk's whole remaining job. Give it a \
             row in SCREEN_IDENTITY_DISPOSITIONS and an arm in `fixture_for` by \
             hand, or this census is silently short by one."
        ));
    }

    offences
}

fn disposition_table() -> std::collections::BTreeSet<ScreenSite> {
    SCREEN_IDENTITY_DISPOSITIONS
        .iter()
        .map(|(name, path)| ((*name).to_string(), (*path).to_string()))
        .collect()
}

/// Imported from [`LOOK_ALIKE_PAIRS`](crate::test_support::LOOK_ALIKE_PAIRS), never respelled (the
/// `DEGENERATE` uniqueness scan). `hostile` carries `U+E0041` (tag character, ratatui passes it)
/// and `U+00AD` (ratatui drops it); the ASCII `clean` stem occurs in no authored text.
const TAG_PAIR: usize = 4;
const SOFT_HYPHEN_PAIR: usize = 5;

fn clean_identity() -> String {
    format!(
        "{}{}",
        LOOK_ALIKE_PAIRS[TAG_PAIR].0, LOOK_ALIKE_PAIRS[SOFT_HYPHEN_PAIR].0
    )
}

fn hostile_identity() -> String {
    format!(
        "{}{}",
        LOOK_ALIKE_PAIRS[TAG_PAIR].1, LOOK_ALIKE_PAIRS[SOFT_HYPHEN_PAIR].1
    )
}

/// Every invisible member is one a `Paragraph` drops (`U+200B`, `U+FEFF`, `U+00AD`): the `false`
/// direction of [`survives_a_rendered_buffer`]. Imported from [`LOOK_ALIKE_PAIRS`].
const ZERO_WIDTH_PAIRS: [usize; 3] = [0, 2, SOFT_HYPHEN_PAIR];

fn zero_width_only_identity() -> String {
    ZERO_WIDTH_PAIRS
        .iter()
        .map(|index| LOOK_ALIKE_PAIRS[*index].1)
        .collect()
}

/// One render state of a screen; `label` names it in a failure.
struct ProbeState {
    label: String,
    ctx: AppContext,
    screen: Box<dyn Screen>,
}

type Fixture = fn(&str) -> Vec<ProbeState>;

/// An id no GSD phase in that fixture uses; authored, not third-party text.
const PROBE_PLANNED_PHASE_ID: &str = "90";

/// Every `.planning/`-read field carries `identity`: all of it is attacker-influenced, so a raw
/// render of any one turns the probe red.
fn hostile_project_state(identity: &str) -> crate::state_reader::ProjectState {
    use crate::state_reader::disk_status::{DiskInference, DiskStatus, PlanMeta, PlanTokens};
    use crate::state_reader::plan_waves::PlanWave;
    use crate::state_reader::queue_md::QueuedAction;
    use crate::state_reader::roadmap_md::RoadmapPhase;
    use crate::state_reader::ProjectState;

    let phases = vec![RoadmapPhase {
        number: "1".to_string(),
        name: identity.to_string(),
        description: identity.to_string(),
        completed: false,
        total_plans: 1,
        completed_plans: 0,
        depends_on: vec![identity.to_string()],
    }];

    // Without this the right pane draws only `No disk data`, and the arrival check would not tell,
    // since the phase list draws the identity too.
    let phase_disk_statuses = phases
        .iter()
        .map(|phase| {
            (
                phase.number.clone(),
                DiskInference {
                    status: DiskStatus::Executed,
                    plan_count: 1,
                    summary_count: 1,
                    has_plans: true,
                    has_summaries: true,
                    // The plan id is a filename stem from a foreign `.planning/`: third-party text.
                    plan_tokens: vec![PlanTokens {
                        id: identity.to_string(),
                        estimate: Some(95_000),
                        actual: Some(12_846),
                    }],
                    // The Waves pane draws the plan's id and PLAN.md title, both third-party; one
                    // wave holds the plan so the default state draws its row.
                    plans: vec![PlanMeta {
                        id: identity.to_string(),
                        title: Some(crate::text::Untrusted::from_untrusted_source(
                            identity.to_string(),
                        )),
                        objective_line: Some(1),
                        wave: Some(1),
                    }],
                    plan_waves: vec![PlanWave {
                        wave: Some(1),
                        plans: vec![identity.to_string()],
                    }],
                    ..Default::default()
                },
            )
        })
        .collect();

    // Reader fields the Roadmap tab draws: the goal, a planned phase's name and `milestone_name`.
    // The build phase's id is one no GSD phase uses, so it stays its own row.
    let planned_phases = vec![RoadmapPhase {
        number: PROBE_PLANNED_PHASE_ID.to_string(),
        name: identity.to_string(),
        description: identity.to_string(),
        completed: false,
        total_plans: 0,
        completed_plans: 0,
        depends_on: Vec::new(),
    }];
    let phase_goals = phases
        .iter()
        .chain(&planned_phases)
        .map(|phase| {
            (
                crate::state_reader::phase_num::phase_key(&phase.number),
                crate::text::Untrusted::from_untrusted_source(identity.to_string()),
            )
        })
        .collect();

    ProjectState {
        status: identity.to_string(),
        current_phase_name: identity.to_string(),
        total_phases: 1,
        completed_phases: 0,
        total_plans: 1,
        completed_plans: 0,
        milestone: identity.to_string(),
        backlog_count: 1,
        phases,
        // Covers phase 1 and is active, so the graph's header band and row-end label draw it.
        milestones: vec![crate::state_reader::roadmap_md::RoadmapMilestone {
            label: crate::text::Untrusted::from_untrusted_source(identity.to_string()),
            first: crate::state_reader::phase_num::PhaseNum::parse("1"),
            last: crate::state_reader::phase_num::PhaseNum::parse("1"),
            scoped_phases: Vec::new(),
            in_progress: true,
        }],
        phase_disk_statuses,
        planned_phases,
        phase_goals,
        milestone_name: Some(crate::text::Untrusted::from_untrusted_source(
            identity.to_string(),
        )),
        queued_actions: vec![QueuedAction {
            command: identity.to_string(),
        }],
        paused: true,
        pause_context: Some(identity.to_string()),
        deferred_verification_phases: vec![identity.to_string()],
        ..Default::default()
    }
}

/// Every free-text field carries `identity`; counts are non-zero in every lane, so the `You` column
/// and summary row draw numbers.
fn hostile_owner_digest(identity: &str) -> crate::state_reader::owner_items::OwnerDigest {
    use crate::state_reader::owner_items::{
        ArchivedCounts, Category, ClosesAfter, GroupCounts, Kind, Lane, LanePhases, OwnerDigest,
        OwnerGap, OwnerGroup, OwnerItem, Scope,
    };
    let item = || OwnerItem {
        id: identity.to_string(),
        test: Some(identity.to_string()),
        name: identity.to_string(),
        expected: Some(identity.to_string()),
        result: identity.to_string(),
        category: Category::Pending,
        reason: Some(identity.to_string()),
        blocked_by: Some(identity.to_string()),
        gaps: vec![OwnerGap {
            name: identity.to_string(),
            result: identity.to_string(),
            reason: Some(identity.to_string()),
        }],
        why_human: Some(identity.to_string()),
    };
    let group = |lane: Lane, scope: Scope, workstream: Option<String>| OwnerGroup {
        lane,
        kind: Kind::Uat,
        scope,
        workstream,
        phase: identity.to_string(),
        phase_name: identity.to_string(),
        file: identity.to_string(),
        file_status: identity.to_string(),
        closes_phase: true,
        bookkeeping_only: false,
        acknowledged: false,
        age_days: Some(3),
        stale: false,
        run: None,
        command: Some(identity.to_string()),
        supersedes: vec![identity.to_string()],
        counts: GroupCounts {
            checks: 1,
            failed: 1,
            gaps: 1,
            unreadable: 1,
        },
        items: vec![item()],
    };
    let hostile = || vec![identity.to_string()];
    // Same phase, workstream and lane as the first group: the inbox draws one merged row with
    // `file` sub-headings.
    let mut verification = group(Lane::Test, Scope::Current, None);
    verification.kind = Kind::Verification;
    // Older than the default fold, so in the Stale fold; its item name reads like a decision.
    let mut stale = OwnerGroup {
        age_days: Some(120),
        ..group(
            Lane::Test,
            Scope::Current,
            Some(format!("{identity}-stale")),
        )
    };
    stale.items[0].name = format!("{identity} review");
    OwnerDigest {
        groups: vec![
            group(Lane::Test, Scope::Current, None),
            verification,
            stale,
            group(Lane::Decide, Scope::Current, None),
            group(Lane::Fix, Scope::Current, None),
            group(Lane::Blocked, Scope::Current, None),
            group(Lane::Test, Scope::Current, Some(identity.to_string())),
            group(
                Lane::Test,
                Scope::Archived {
                    label: identity.to_string(),
                    rank: 0,
                },
                None,
            ),
        ],
        test: 7,
        decide: 3,
        fix_phases: 2,
        fix_debug: 1,
        blocked: 4,
        closeable_phases: 2,
        archived: ArchivedCounts {
            test: 3,
            blocked: 1,
            fix: 1,
            decide: 1,
        },
        closes_after: ClosesAfter {
            test: 2,
            decide: 1,
            fix: 1,
            blocked: 1,
            phases_open: hostile(),
            not_built: hostile(),
            lane_phases: LanePhases {
                test: hostile(),
                decide: hostile(),
                fix: hostile(),
                blocked: hostile(),
            },
        },
        ..OwnerDigest::default()
    }
}

/// Every text field carries `identity`.
fn hostile_settle_draft(identity: &str) -> super::owner_settle::SettleDraft {
    use super::owner_block::GroupKey;
    use super::owner_settle::{CheckRef, SettleDraft, SettleScope, SettleTarget};
    use crate::state_reader::owner_items::{RunCommand, RunVerb};
    SettleDraft {
        target: SettleTarget {
            alias: identity.to_string(),
            key: GroupKey {
                lane: "test",
                kind: "uat",
                scope_label: None,
                workstream: Some(identity.to_string()),
                phase: identity.to_string(),
                file: identity.to_string(),
            },
            command: RunCommand {
                verb: RunVerb::VerifyWork,
                phase: Some(identity.to_string()),
                workstream: Some(identity.to_string()),
                role: None,
            },
            scope: SettleScope::Phase,
            checks: vec![CheckRef {
                file: identity.to_string(),
                noun: "test",
                number: identity.to_string(),
                name: identity.to_string(),
            }],
        },
        cwd: std::path::PathBuf::from("/nonexistent").join(identity),
        live_session: None,
    }
}

/// Fills every cache a tab reads with `identity`, else the tab renders empty-state text and nothing
/// is probed. See [`DETAIL_TAB_ARRIVAL`] for where it arrives.
fn probe_ctx(identity: &str) -> AppContext {
    use crate::browser::{BrowserDepth, BrowserEntry};
    use crate::state_reader::backlog::BacklogItem;
    use crate::text::Untrusted;
    use std::path::PathBuf;

    let mut ctx = super::tests::ctx_with_aliases(&[identity]);
    ctx.project_states
        .insert(identity.to_string(), hostile_project_state(identity));

    // Derived from the registered path: the Sessions filter and the Browse breadcrumb depend on it.
    let project_path = ctx
        .config
        .projects
        .get(identity)
        .map(|project| project.path.clone())
        .unwrap_or_else(|| PathBuf::from("/nonexistent").join(identity));
    let planning_root = project_path.join(".planning");

    // `working_dir` must match the project, or the tab renders its empty branch.
    ctx.active_sessions = vec![crate::session_detector::ClaudeSession {
        pid: 4242,
        kind: crate::session_detector::SessionKind::Claude,
        session_id: Some(Untrusted::from_untrusted_source(identity.to_string())),
        working_dir: project_path.clone(),
        start_time: Some(1),
        tty: None,
    }];
    // The location cell draws tool output (tmux session name, herdr pane id), so both targets carry
    // the hostile identity.
    let hostile_pane = |backend: &'static str| crate::multiplexer::PaneLocation {
        backend,
        target: Untrusted::from_untrusted_source(identity.to_string()),
        by: crate::multiplexer::MatchedBy::Tty,
    };
    ctx.session_locations.entries.insert(
        4242,
        crate::multiplexer::LocatedEntry {
            start_time: Some(1),
            location: Some(crate::multiplexer::SessionLocation {
                pane: hostile_pane("herdr"),
                via: Some(hostile_pane("tmux")),
            }),
        },
    );

    // The Archive PhaseList and FileList depths read `ctx.archive_cache`, keyed by alias, then the
    // raw milestone string; both are `identity` here.
    ctx.archive_cache.insert(
        identity.to_string(),
        identity.to_string(),
        hostile_milestone_archive(identity),
    );

    let cache = ctx.view_cache.entry(identity.to_string()).or_default();
    cache.git_entries = vec![hostile_git_entry(identity)];
    cache.git_selected = 0;

    // Collapsed here; the expanded split pane is a separate state from `states_over_sub_views`.
    cache.backlog_items = vec![BacklogItem {
        dir_name: Untrusted::from_untrusted_source(identity.to_string()),
        number: Untrusted::from_untrusted_source(identity.to_string()),
        description: Untrusted::from_untrusted_source(identity.to_string()),
        content: Some(Untrusted::from_untrusted_source(identity.to_string())),
        path: Some(planning_root.join("phases").join(identity)),
    }];
    cache.backlog_selected = 0;

    // The Archive tab at its MilestoneList depth (the default), which reads
    // `archive_milestones` rather than `archive_cache`.
    cache.archive_milestones = vec![Untrusted::from_untrusted_source(identity.to_string())];
    cache.archive_file_name = Some(Untrusted::from_untrusted_source(identity.to_string()));

    // The breadcrumb needs both `browser_root` and `browser_current_dir`; the list draws
    // `browser_entries`.
    cache.browser_depth = BrowserDepth::List;
    cache.browser_root = Some(planning_root.clone());
    cache.browser_current_dir = Some(planning_root.join(identity));
    cache.browser_entry_dir = Some(planning_root.clone());
    cache.browser_entries = vec![
        BrowserEntry {
            name: Untrusted::from_untrusted_source(identity.to_string()),
            path: planning_root.join(identity),
            is_dir: true,
        },
        BrowserEntry {
            name: Untrusted::from_untrusted_source(format!("{identity}.md")),
            path: planning_root.join(format!("{identity}.md")),
            is_dir: false,
        },
    ];
    cache.browser_selected = 0;
    cache.browser_file_name = Some(Untrusted::from_untrusted_source(format!("{identity}.md")));

    // `None` would paint only "No config loaded"; the string-valued keys are the ones a fixture can
    // make hostile.
    cache.defaults_config = Some(hostile_gsd_config(identity));
    // Pass-through rows follow all authored ones, so with the cursor at zero a 60-row terminal
    // never draws one. The index is derived, never spelled.
    if let Some(idx) = super::detail::first_passthrough_entry(cache) {
        cache.defaults_selected = idx;
    }

    // The row key (a directory name) and the status word from `DIRECTION.md` are third-party text;
    // `sandbox: degraded` takes the badge branch.
    let mut launcher_frontmatter =
        crate::state_reader::driver_frontmatter::parse_driver_frontmatter(include_str!(
            "../../../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
    launcher_frontmatter.sandbox = Some("degraded".to_string());
    // The selected-run view draws text the driver, or a sibling run directory forging it, wrote.
    launcher_frontmatter.status_reason = Some(identity.to_string());
    launcher_frontmatter.current_item = Some(identity.to_string());
    launcher_frontmatter.current_phase = Some(identity.to_string());
    launcher_frontmatter.current_step = Some(identity.to_string());
    launcher_frontmatter.sandbox_missing = Some(vec![identity.to_string()]);
    launcher_frontmatter.prompt_version = Some(identity.to_string());
    // Header row 4 draws `auth`, `protections_absent` and `planted`; `egress_allow` only as a
    // count.
    launcher_frontmatter.auth = Some(identity.to_string());
    launcher_frontmatter.protections_absent = Some(vec![identity.to_string()]);
    launcher_frontmatter.egress_allow = Some(vec![identity.to_string()]);
    launcher_frontmatter.planted = Some(vec![identity.to_string()]);
    launcher_frontmatter.last_event = crate::state_reader::driver_frontmatter::LastEvent {
        at: Some(identity.to_string()),
        item: Some(identity.to_string()),
        event: Some(identity.to_string()),
        summary: Some(identity.to_string()),
    };
    launcher_frontmatter.caps.gap_rounds.phase = Some(identity.to_string());
    for connection in &mut launcher_frontmatter.connected {
        connection.role = identity.to_string();
        connection.state = identity.to_string();
        connection.model = Some(identity.to_string());
        connection.scope_unit = Some(identity.to_string());
        connection.session_id = Some(identity.to_string());
    }
    launcher_frontmatter.item_states = crate::state_reader::driver_frontmatter::ItemStates(vec![(
        identity.to_string(),
        crate::state_reader::driver_frontmatter::ItemStateEntry {
            state: crate::state_reader::driver_frontmatter::ItemState::Parked,
            dispatches: 1,
            outcome: Some(identity.to_string()),
        },
    )]);
    let launcher_view = crate::state_reader::driver_frontmatter::DriverRunView {
        frontmatter: launcher_frontmatter,
        derived: crate::state_reader::driver_frontmatter::DerivedStatus::AsWritten(
            crate::state_reader::driver_frontmatter::RunStatus::Unknown(identity.to_string()),
        ),
    };
    // The body's own item (title, hold, answer) and live control word, which the
    // item rows, the cursor-item row and header row 3 draw.
    cache.launcher_detail = Some(Box::new(super::driver_run::RunDetail {
        run_id: identity.to_string(),
        view: launcher_view.clone(),
        body_control: Some(identity.to_string()),
        items: vec![crate::driver::steer::BodyItem {
            id: identity.to_string(),
            title: identity.to_string(),
            hold: Some(identity.to_string()),
            answer: Some(identity.to_string()),
        }],
    }));
    cache.launcher_runs = vec![(identity.to_string(), Ok(launcher_view))];
    cache.launcher_selected_id = Some(identity.to_string());
    cache.launcher_item_cursor = Some(identity.to_string());
    cache.launcher_selected = 0;
    // An event with the identity, a worker-report detail and a non-event line, fed through the
    // production apply path (`push_record`).
    super::driver_run::apply_log_read(
        cache,
        super::driver_run::LogRead {
            run_id: identity.to_string(),
            from_offset: 0,
            cursor: crate::journal::reader::TailCursor { offset: 1 },
            ident: None,
            lines: vec![
                format!(
                    "- 2026-10-20T14:02:11Z | I-01 | status | state=parked | rule=needs-human | outcome={identity}"
                ),
                format!("    {identity}"),
                identity.to_string(),
            ],
            reset: true,
            missing: false,
            error: Some(identity.to_string()),
        },
    );
    // Without this the detail pane reads `Loading...` and the hostile rows are never reached.
    cache.launcher_listed = true;

    // Every agent-authored field carries the identity; see `hostile_agent_view`.
    ctx.agent_views.insert(
        identity.to_string(),
        hostile_agent_view(identity, &project_path),
    );

    ctx.recompute_filtered_aliases();
    ctx.table_state.select(Some(0));
    ctx
}

/// Every agent-authored string carries `identity`. `..Default::default()`, so new `AgentView`
/// fields don't break it. Shared by `probe_ctx` and the dashboard summary test.
fn hostile_agent_view(
    identity: &str,
    project_path: &std::path::Path,
) -> crate::agents::waves::AgentView {
    use crate::agents::adapters::ChildAgent;
    use crate::agents::{AgentLiveness, AgentRow};
    use crate::text::Untrusted;

    let text = || Some(Untrusted::from_untrusted_source(identity.to_string()));
    let worktrees = project_path.join(".claude").join("worktrees");
    crate::agents::waves::AgentView {
        agents: vec![
            AgentRow {
                path: worktrees.join("agent-live"),
                branch: text(),
                adapter: Some("claude-code"),
                agent_type: text(),
                description: text(),
                commits_ahead: Some(1),
                dirty: Some(0),
                last_activity: Some(std::time::UNIX_EPOCH),
                liveness: AgentLiveness::Live,
                children: vec![ChildAgent {
                    description: text(),
                    liveness: AgentLiveness::Live,
                    ..ChildAgent::default()
                }],
                ..AgentRow::default()
            },
            AgentRow {
                path: worktrees.join(identity),
                branch: text(),
                adapter: None,
                liveness: AgentLiveness::Unknown,
                ..AgentRow::default()
            },
        ],
        worktreeless: vec![ChildAgent {
            description: text(),
            liveness: AgentLiveness::Live,
            ..ChildAgent::default()
        }],
        scanned_at: Some(std::time::UNIX_EPOCH),
        ..Default::default()
    }
}

/// A token only the status branch of `render_footer` draws, so asserting it tells a reached branch
/// apart from a field the render never reads.
const STATUS_BRANCH_TOKEN: &str = "Driving ";

/// The message arrives as one composed `String`, so no field type can force the escape: the render
/// site is what is probed.
fn status_message_like_app_builds_it(identity: &str) -> String {
    format!("{STATUS_BRANCH_TOKEN}{identity} \u{2014} run {identity}")
}

/// [`probe_ctx`] with every tab-body source emptied but the alias kept: the baseline for per-tab
/// arrival. The block title draws the alias on every tab, so plain containment holds even with an
/// empty cache.
fn chrome_ctx(identity: &str) -> AppContext {
    let mut ctx = super::tests::ctx_with_aliases(&[identity]);
    ctx.recompute_filtered_aliases();
    ctx.table_state.select(Some(0));
    ctx
}

/// A top-level file and a phase with a file: `PhaseList` and `FileList` draw them through different
/// code paths.
fn hostile_milestone_archive(identity: &str) -> crate::archive::MilestoneArchive {
    use crate::archive::{ArchiveFile, MilestoneArchive, PhaseArchive};
    use crate::text::Untrusted;
    use std::path::PathBuf;

    let file = |name: &str| ArchiveFile {
        name: Untrusted::from_untrusted_source(name.to_string()),
        path: PathBuf::from("/nonexistent").join(name),
    };

    MilestoneArchive {
        version: identity.to_string(),
        top_level_files: vec![file(identity)],
        phases: vec![PhaseArchive {
            number: crate::state_reader::phase_num::PhaseNum::from(1),
            name: Untrusted::from_untrusted_source(identity.to_string()),
            display_name: Untrusted::from_untrusted_source(format!("Phase 01: {identity}")),
            files: vec![file(identity)],
        }],
    }
}

/// The free-form strings carry `identity`, and so does an unmodelled key: pass-through rows put a
/// project's key on screen, so the key is untrusted too.
fn hostile_gsd_config(identity: &str) -> crate::state_reader::config_json::GsdConfig {
    use crate::state_reader::config_json::{ExtraKeys, GsdConfig};

    let mut extra = ExtraKeys::new();
    extra.insert(
        format!("unmodelled_{identity}"),
        serde_json::Value::String(identity.to_string()),
    );

    GsdConfig {
        mode: identity.to_string(),
        granularity: identity.to_string(),
        project_code: Some(identity.to_string()),
        extra,
        ..Default::default()
    }
}

/// All five fields carry `identity`, each a slice of a third-party `git log` line; `co_authors` is
/// filled so its render site is reached.
fn hostile_git_entry(identity: &str) -> crate::state_reader::git_ops::GitLogEntry {
    use crate::state_reader::git_ops::GitLogEntry;
    use crate::text::Untrusted;
    let field = || Untrusted::from_untrusted_source(identity.to_string());
    GitLogEntry {
        hash: field(),
        date: field(),
        author: field(),
        co_authors: Some(field()),
        graph: String::new(),
        message: field(),
    }
}

/// Every sub-view is a render state. `Archive` (Docs' Milestones) and `Agents` share another tab's
/// index but render different values, so both are probed.
pub(super) const ALL_SUB_VIEWS: [crate::app::DetailSubView; 11] = {
    use crate::app::DetailSubView::*;
    [
        RoadmapViz, Pipeline, Backlog, GitHistory, Queue, Sessions, Agents, Defaults, Browse,
        Archive, Driver,
    ]
};

/// Per-state arrival, recorded: a cache the render never reads makes a tab's assertions pass by
/// silence. A `false` row says whether the fixture misses the render or the tab draws no identity.
/// Checked in both directions.
const DETAIL_TAB_ARRIVAL: &[(&str, bool, &str)] = &[
    (
        "RoadmapViz tab",
        true,
        "The header's summary line draws the alias, the active `RoadmapMilestone` label \
         and the status, then `Path:` and the Paused line with `pause_context` (the \
         lines the removed PhaseList tab also drew, D-B02/D-B08). The default list \
         view (`ui::roadmap_view::RoadmapView` over `roadmap_model_for`) draws each \
         phase row's id and name — truncatable with `…` — and the milestone label once, \
         on its band row; the detail pane, on the active phase by default, draws that \
         phase's name and `phase_goals` goal whole (wrapped, never cut at the probe's \
         width) and its external dependency ids under Needs.",
    ),
    (
        "Backlog tab",
        true,
        "Draws `backlog_items[..].number` and `.description` — populated by 21-25 T2; \
         before that this tab rendered `No backlog items found.`",
    ),
    (
        "GitHistory tab",
        true,
        "Draws all four `GitLogEntry` fields — populated by 21-23.",
    ),
    (
        "GitHistory tab, commit pane",
        true,
        "The open commit pane: the message pane draws `GitCommitDetail::body` and the \
         Files pane draws `GitDiffStat::file_stats`. That the identity reaches the Files \
         pane itself is asserted by \
         `the_files_pane_of_the_commit_detail_draws_the_identity`.",
    ),
    (
        "GitHistory tab, log failure",
        true,
        "With no entries and a `git_error`, the tab draws the mode line and git's reason.",
    ),
    (
        "GitHistory tab, failed reload",
        true,
        "With entries and a `git_error`, the mode line carries git's reason.",
    ),
    (
        "GitHistory tab, unreadable commit",
        true,
        "The commit pane of a commit `git show` failed on: it draws git's reason.",
    ),
    (
        "Phases tab with an Owner block",
        true,
        "The Phases tab drawn with `hostile_owner_digest` under the probed alias \
         (36-03, OWN-11). The Owner block's header (alias, milestone, the \
         `closes after` phase lists), its group rows (phase, workstream, phase \
         name, command, status phrases built from file status and categories) and \
         the Old debt label all reach cells through `shown()`; at the probe's 200 \
         columns every column draws.",
    ),
    (
        "Phases tab with the Owner action menu open",
        false,
        "Not a counted arrival, and why: this state is the \"Phases tab with an Owner \
         block\" picture with the action menu drawn OVER it (quick 261119-f5b), and \
         the overlay covers rows whose cells carried the identity, so the strictly-\
         more-than-baseline count cannot hold even though the menu itself draws it: \
         every entry's detail (the run command with the phase token and workstream, \
         the source file's name, the alias) and the reason of a blocked action reach \
         cells through `shown()`. The state is still probed: the clean stem \
         reaches the buffer (plain containment), so assertions 2 and 4 demand the \
         escaped form and no raw hostile one, and assertion 3 demands no invisible \
         character, over the overlay's cells.",
    ),
    (
        "Phases tab with an expanded Owner block",
        true,
        "The Phases tab drawn with `hostile_owner_digest` under the probed alias, \
         every current group expanded and Old debt open (36-04, OWN-11). On top of \
         the collapsed block's strings, the expansion lines (item test number and \
         name, expected, why, reason and blocked-by detail, gap name, result and \
         reason, the `file` path), the milestone sub-header and the archived row \
         with its command all reach cells through `shown()`.",
    ),
    (
        "Pipeline tab",
        true,
        "Draws the current phase name, status and pause context — and, since \
         `phase_disk_statuses` was populated (260916-vqx), the RIGHT pane's \
         `Some(inf)` branch too. Since quick 260926-2l4 that branch's third-party \
         text reaches cells through the Waves pane's plan rows: the plan id (a \
         filename stem out of a foreign `.planning/`) and its PLAN.md title, on \
         the fixture's one queued plan in its expanded current wave. The old \
         per-plan token table no longer exists. Before 260916-vqx this tab's right \
         pane returned at `No disk data` while this row already read `true` on \
         the left pane alone.",
    ),
    (
        "Pipeline tab, waves pane expanded",
        true,
        "The fixture's one plan marked done, so the phase is complete and its wave \
         folds into a merged row by default — and `waves_toggles` flipping that \
         wave open again, so the DONE plan row (glyph, id, PLAN.md title, tokens) \
         is drawn through the toggle-expanded path the default state never takes.",
    ),
    (
        "Queue tab",
        true,
        "Draws `queued_actions[..].command` from `.planning/queue.md`.",
    ),
    (
        "Sessions tab",
        true,
        "Draws the session id of a `ClaudeSession` whose `working_dir` matches the \
         registered project — populated by 21-25 T2; before that the tab's filter \
         admitted nothing and it rendered `No active Claude or Codex sessions`.",
    ),
    (
        "Agents sub-view",
        true,
        "The Sessions tab's Agents sub-view (D-C15). Draws each agent row's \
         description, agentType and branch, a no-metadata row's branch and worktree \
         path, a child's description and a worktree-less agent's description, all from \
         `ctx.agent_views[alias]` — populated by 25-05 through `hostile_agent_view`; \
         without it the sub-view renders `No running agents`. The Sessions sub-tab \
         strip above it, the summary line and the one-line wave strip (quick \
         260926-2l4) are authored words and numbers and draw no identity.",
    ),
    (
        "Archive tab",
        true,
        "Docs › Milestones (the `Archive` sub-view, D-B04). At its default \
         `MilestoneList` depth, draws `archive_milestones` — populated by 21-25 T2; \
         before that it rendered `No archived milestones found.` The Docs sub-tab \
         strip above it is authored text and draws no identity.",
    ),
    (
        "Defaults tab",
        true,
        "Draws `entry.value` for every key of `defaults_config` — populated by 21-25 T2; \
         before that it rendered `No config loaded`. Only the string-valued keys can \
         carry identity; the booleans and numbers cannot, which is why the fixture sets \
         `mode`, `granularity` and `project_code`.",
    ),
    (
        "Browse tab",
        true,
        "Draws the breadcrumb path relative to `.planning/` and `browser_entries[..].name` \
         — populated by 21-25 T2; before that it rendered `(empty directory)` and an \
         empty breadcrumb.",
    ),
    (
        "Driver tab",
        true,
        "Since 30-01 this is the LAUNCHER-FIRST composition: it draws the run list row \
         (`driver_run::run_row`: the run id, the unknown status word the fixture's \
         `DerivedStatus::AsWritten(Unknown(..))` carries, and the posture cell) and the \
         selected run's header rows 1-2 (`driver_run::header_row_1` / `header_row_2`: \
         the run id and the unknown status word) from `launcher_runs[0]` — populated by \
         `probe_ctx`, with `launcher_listed` set so the pane does not read `Loading...`. \
         Since 28.1-06 header row 4 also draws the posture words `auth`, \
         `protections_absent` (` absent: ..`) and `planted` (a count), each `auth` and \
         `protections_absent` value through `shown_capped`; `egress_allow` and \
         `inference_requests` reach the row only as counts. The Phase 17/18 legacy \
         surface (run list, run detail, live output pane, dry-run preview) is gone \
         (Phase 31, D-03), and so are its probe states.",
    ),
    (
        "Backlog tab, expanded",
        true,
        "The split pane: `Block::title` draws `item.dir_name` and the `Paragraph` below \
         draws `item.content`. Neither value is drawn at all in the collapsed state.",
    ),
    (
        "RoadmapViz tab, cursor on the planned phase",
        true,
        "With `roadmap_cursor` on `planned_phases[0]` (a ttbook-style build phase, \
         D-A12), the detail pane draws that planned phase's `name` as its head line and \
         its `phase_goals` goal, both whole at the probe's width, beside the list row \
         that draws the same name truncatable. The header lines draw as in the default \
         state.",
    ),
    (
        "RoadmapViz tab, synthetic band",
        true,
        "With the roadmap's milestones removed, no roadmap milestone is active, so the \
         summary line draws `{milestone} {milestone_name}` from STATE.md and \
         `roadmap_model_for` names the synthetic band row after the same two values \
         (sentriq's case) — the one render of `milestone_name`. The phase rows and the \
         detail pane draw as in the default state.",
    ),
    (
        "Archive tab, phase list",
        true,
        "Docs › Milestones drilled into a milestone. Draws \
         `archive_cache[..].top_level_files[..].name` and `phases[..].display_name`, \
         plus the milestone in the breadcrumb.",
    ),
    (
        "Archive tab, file list",
        true,
        "Docs › Milestones drilled into a phase. Draws `phases[0].files[..].name`, plus \
         the milestone and phase display name in the breadcrumb.",
    ),
    (
        "Browse tab, file view",
        true,
        "Draws `browser_file_name` in the breadcrumb and `browser_file_content` through \
         `archive::render_markdown_lines`.",
    ),
    (
        "Defaults tab, string edit",
        true,
        "Draws `defaults_text_buffer` and `entry.key` into a `Clear`ed `Paragraph` \
         popup that overlays the list. The buffer's bytes are a copy of \
         `entry.value` for a `ConfigValueKind::String` row of the project's \
         `.planning/config.json` — free-form text supplied by whoever wrote that \
         file, taken at the moment the operator pressed Enter on the row. The list \
         underneath keeps drawing `entry.value` for every row, so this state draws \
         the same bytes from two different sources through two different widget \
         families. The index and the seed are derived from `defaults_config` by \
         `detail::first_string_entry`, never spelled.",
    ),
    (
        "Detail view with an error",
        true,
        "The Queue tab with `ctx.error_message` set, drawn by `super::error_footer` in \
         place of the key hints. The arrange sets the error on the chrome baseline too, \
         so the measured arrival here is the body's; the footer's own reach is asserted \
         by `the_error_states_reach_the_footer`.",
    ),
    (
        "Detail view with a status message",
        true,
        "The Queue tab (its body draws `queued_actions[..].command`, as the Queue tab \
         row records) with `ctx.status_message` set the way `src/app.rs` builds it. \
         Since quick 260926-dyf the tab bar's TITLE ROW draws that message \
         right-aligned, escaped at the render site. The arrange sets the message on \
         the chrome baseline too, so the measured arrival here is the body's; the \
         title row's own reach is asserted by \
         `mouse_status_title_state_reaches_the_title`, and the hostile probe covers \
         its escape like every other state's.",
    ),
];

/// Chrome occurrences of `clean` per state, measured on this run; `None` for screens other than
/// `DetailScreen`.
fn detail_chrome_baseline(type_name: &str, clean: &str) -> Option<BTreeMap<String, usize>> {
    if type_name != "DetailScreen" {
        return None;
    }
    let states = states_over_sub_views_with(clean, chrome_ctx, &|identity, _ctx| {
        Box::new(super::detail::DetailScreen::new(identity.to_string()))
    });
    Some(
        states
            .iter()
            .map(|state| {
                let text = render_to_text(state.screen.as_ref(), &state.ctx);
                (state.label.clone(), text.matches(clean).count())
            })
            .collect(),
    )
}

fn detail_tabs_expected_to_arrive() -> std::collections::BTreeSet<String> {
    DETAIL_TAB_ARRIVAL
        .iter()
        .filter(|(_, arrives, _)| *arrives)
        .map(|(label, _, _)| (*label).to_string())
        .collect()
}

fn sub_view_label(view: &crate::app::DetailSubView) -> &'static str {
    use crate::app::DetailSubView::*;
    match view {
        RoadmapViz => "RoadmapViz tab",
        Backlog => "Backlog tab",
        GitHistory => "GitHistory tab",
        Pipeline => "Pipeline tab",
        Queue => "Queue tab",
        Sessions => "Sessions tab",
        Agents => "Agents sub-view",
        Archive => "Archive tab",
        Defaults => "Defaults tab",
        Browse => "Browse tab",
        Driver => "Driver tab",
    }
}

/// `EnqueueScreen` and `QueueDeleteConfirmScreen` paint the detail body too, so all share this.
fn states_over_sub_views(
    identity: &str,
    build: &dyn Fn(&str, &mut AppContext) -> Box<dyn Screen>,
) -> Vec<ProbeState> {
    states_over_sub_views_with(identity, probe_ctx, build)
}

/// The context builder is a parameter, so the [`chrome_ctx`] baseline is built through the very
/// same states.
fn states_over_sub_views_with(
    identity: &str,
    make_ctx: fn(&str) -> AppContext,
    build: &dyn Fn(&str, &mut AppContext) -> Box<dyn Screen>,
) -> Vec<ProbeState> {
    let mut states: Vec<ProbeState> = ALL_SUB_VIEWS
        .iter()
        .map(|view| {
            let mut ctx = make_ctx(identity);
            ctx.detail_sub_view_per_project
                .insert(identity.to_string(), view.clone());
            let screen = build(identity, &mut ctx);
            ProbeState {
                label: sub_view_label(view).to_string(),
                ctx,
                screen,
            }
        })
        .collect();

    // Tabs dispatch on a second field to a different render of different values; each needs its own
    // state.
    for (label, arrange) in DETAIL_SUB_STATES {
        let mut ctx = make_ctx(identity);
        arrange(identity, &mut ctx);
        let screen = build(identity, &mut ctx);
        states.push(ProbeState {
            label: (*label).to_string(),
            ctx,
            screen,
        });
    }

    states
}

type SubStateArrange = fn(&str, &mut AppContext);

/// Extra within-tab states, named after the field each dispatches on; each draws values no default
/// state does.
const DETAIL_SUB_STATES: &[(&str, SubStateArrange)] = &[
    // Derived from the fixture's state; `chrome_ctx` has none, so it returns early there.
    ("Pipeline tab, waves pane expanded", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Pipeline);
        let Some(state) = ctx.project_states.get_mut(identity) else {
            return;
        };
        let Some(phase) = state.phases.first() else {
            return;
        };
        let key = crate::state_reader::phase_num::phase_key(&phase.number);
        let number = phase.number.clone();
        let Some(inf) = state.phase_disk_statuses.get_mut(&number) else {
            return;
        };
        inf.summarized_plans = inf.plans.iter().map(|p| p.id.clone()).collect();
        let waves: Vec<Option<u32>> = inf.plan_waves.iter().map(|w| w.wave).collect();
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        for wave in waves {
            cache.waves_toggles.insert((key.clone(), wave));
        }
    }),
    // Header, group rows and fold line draw digest strings (the command at 200 columns).
    // `chrome_ctx` draws no block.
    ("Phases tab with an Owner block", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Pipeline);
        ctx.owner_digests
            .insert(identity.to_string(), hostile_owner_digest(identity));
    }),
    // Everything expanded and Old debt open, so item, gap, file and archived rows draw.
    (
        "Phases tab with an expanded Owner block",
        |identity, ctx| {
            use crate::ui::screens::owner_block::{skeleton, Fold, OwnerBlockState, Stop};
            ctx.detail_sub_view_per_project
                .insert(identity.to_string(), crate::app::DetailSubView::Pipeline);
            let digest = hostile_owner_digest(identity);
            let mut view = OwnerBlockState::default();
            view.open_folds.insert(Fold::OldDebt);
            for stop in skeleton(&digest, &view).stops {
                if let Stop::Row(key) = stop {
                    view.expanded.insert(key);
                }
            }
            ctx.owner_digests.insert(identity.to_string(), digest);
            ctx.view_cache
                .entry(identity.to_string())
                .or_default()
                .owner_block = view;
        },
    ),
    // Only `DetailScreen`'s builder opens the menu (it reads the parked cursor); `render_main_only`
    // screens draw no overlay.
    (
        "Phases tab with the Owner action menu open",
        |identity, ctx| {
            use crate::ui::screens::owner_block::{skeleton, OwnerBlockState, Stop};
            ctx.detail_sub_view_per_project
                .insert(identity.to_string(), crate::app::DetailSubView::Pipeline);
            let digest = hostile_owner_digest(identity);
            let mut view = OwnerBlockState::default();
            view.cursor = skeleton(&digest, &view)
                .stops
                .into_iter()
                .find(|stop| matches!(stop, Stop::Row(_)));
            ctx.owner_digests.insert(identity.to_string(), digest);
            ctx.view_cache
                .entry(identity.to_string())
                .or_default()
                .owner_block = view;
        },
    ),
    // `chrome_ctx` has no log entries, so its baseline draws neither pane nor reason.
    ("GitHistory tab, commit pane", |identity, ctx| {
        use crate::state_reader::git_ops::{GitCommitDetail, GitDiffStat};
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::GitHistory);
        let hostile = || crate::text::Untrusted::from_untrusted_source(identity.to_string());
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        if cache.git_entries.is_empty() {
            return;
        }
        cache.open_git_commit_detail(Ok(GitCommitDetail {
            hash: hostile(),
            body: vec![hostile()],
            stat: GitDiffStat {
                files_changed: 1,
                insertions: 1,
                deletions: 0,
                file_stats: vec![hostile()],
            },
        }));
    }),
    ("GitHistory tab, failed reload", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::GitHistory);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        if cache.git_entries.is_empty() {
            return;
        }
        cache.git_error = Some(crate::text::Untrusted::from_untrusted_source(
            identity.to_string(),
        ));
    }),
    ("GitHistory tab, unreadable commit", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::GitHistory);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        if cache.git_entries.is_empty() {
            return;
        }
        cache.open_git_commit_detail(Err(crate::text::Untrusted::from_untrusted_source(
            identity.to_string(),
        )));
    }),
    ("GitHistory tab, log failure", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::GitHistory);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        if cache.git_entries.is_empty() {
            return;
        }
        cache.git_entries.clear();
        cache.git_error = Some(crate::text::Untrusted::from_untrusted_source(
            identity.to_string(),
        ));
    }),
    ("Backlog tab, expanded", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Backlog);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        cache.backlog_expanded = true;
    }),
    // The default cursor is on the active phase, so only here is the planned phase's name drawn
    // whole and its goal at all.
    (
        "RoadmapViz tab, cursor on the planned phase",
        |identity, ctx| {
            ctx.detail_sub_view_per_project
                .insert(identity.to_string(), crate::app::DetailSubView::RoadmapViz);
            let Some(planned) = ctx
                .project_states
                .get(identity)
                .and_then(|state| state.planned_phases.first())
            else {
                return;
            };
            let key = crate::state_reader::phase_num::phase_key(&planned.number);
            ctx.view_cache
                .entry(identity.to_string())
                .or_default()
                .roadmap_cursor = Some(crate::ui::roadmap_graph::CursorTarget::Phase(key));
        },
    ),
    // Only a project without an active roadmap milestone draws `milestone_name`.
    ("RoadmapViz tab, synthetic band", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::RoadmapViz);
        if let Some(state) = ctx.project_states.get_mut(identity) {
            state.milestones.clear();
        }
    }),
    ("Archive tab, phase list", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Archive);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        cache.archive_depth = crate::archive::ArchiveDepth::PhaseList {
            milestone: identity.to_string(),
        };
    }),
    ("Archive tab, file list", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Archive);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        cache.archive_depth = crate::archive::ArchiveDepth::FileList {
            milestone: identity.to_string(),
            phase_idx: 0,
        };
    }),
    ("Browse tab, file view", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Browse);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        cache.browser_depth = crate::browser::BrowserDepth::View;
        cache.browser_file_content = Some(format!("# {identity}\n"));
    }),
    // The string-edit overlay draws a copy of `entry.value`, so it needs the same escape. Index and
    // seed are derived from the config; `chrome_ctx` has none.
    ("Defaults tab, string edit", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Defaults);
        let cache = ctx.view_cache.entry(identity.to_string()).or_default();
        let Some((idx, value)) = super::detail::first_string_entry(cache) else {
            return;
        };
        cache.defaults_editing = Some(idx);
        cache.defaults_text_buffer = super::EditBuffer::seed_from_untrusted_source(value);
    }),
    ("Detail view with an error", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Queue);
        ctx.error_message = Some(status_message_like_app_builds_it(identity));
    }),
    // The detail tab bar's status title: a second site for `ctx.status_message`, whose producers
    // are open-ended.
    ("Detail view with a status message", |identity, ctx| {
        ctx.detail_sub_view_per_project
            .insert(identity.to_string(), crate::app::DetailSubView::Queue);
        ctx.status_message = Some((
            status_message_like_app_builds_it(identity),
            std::time::Instant::now(),
        ));
    }),
];

fn with_status(mut ctx: AppContext, identity: &str) -> AppContext {
    let message = status_message_like_app_builds_it(identity);
    ctx.status_message = Some((message, std::time::Instant::now()));
    ctx
}

/// `ctx` with an error beside a status message, so the state also draws which one wins.
fn with_error(mut ctx: AppContext, identity: &str) -> AppContext {
    ctx.status_message = Some(("a status".to_string(), std::time::Instant::now()));
    ctx.error_message = Some(status_message_like_app_builds_it(identity));
    ctx
}

fn one_state(label: &str, ctx: AppContext, screen: Box<dyn Screen>) -> ProbeState {
    ProbeState {
        label: label.to_string(),
        ctx,
        screen,
    }
}

/// A mapping from derived names to constructors, not an enumeration: a disposition row without an
/// arm is a red test.
fn fixture_for(type_name: &str) -> Option<Fixture> {
    match type_name {
        "DeleteConfirmScreen" => Some(|identity| {
            vec![one_state(
                "confirm prompt",
                probe_ctx(identity),
                Box::new(super::delete_confirm::DeleteConfirmScreen::new(
                    identity.to_string(),
                )),
            )]
        }),

        // Both footer modes, since the search footer echoes the typed filter. The agent summary
        // draws no agent-authored text (pinned by `the_dashboard_agent_summary_draws_no_identity`).
        "NormalScreen" => Some(|identity| {
            let plain = probe_ctx(identity);
            let mut filtering = probe_ctx(identity);
            filtering.filter_text = identity.to_string();
            filtering.recompute_filtered_aliases();
            let mut kept_filter = probe_ctx(identity);
            kept_filter.filter_text = identity.to_string();
            kept_filter.recompute_filtered_aliases();
            let mut no_match = probe_ctx(identity);
            no_match.filter_text = format!("{identity} matches nothing");
            no_match.recompute_filtered_aliases();
            // At 200x60 the `You` column and the summary row both draw.
            let mut with_owner = probe_ctx(identity);
            with_owner
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            let mut with_status = probe_ctx(identity);
            with_status.status_message = Some((
                status_message_like_app_builds_it(identity),
                std::time::Instant::now(),
            ));
            vec![
                one_state(
                    "dashboard",
                    plain,
                    Box::new(super::normal::NormalScreen::new()),
                ),
                // `render_footer` dispatches on `searching` first, so this state sets the message
                // and leaves `searching` false.
                one_state(
                    "dashboard with owner work",
                    with_owner,
                    Box::new(super::normal::NormalScreen::new()),
                ),
                one_state(
                    "dashboard with an error",
                    with_error(probe_ctx(identity), identity),
                    Box::new(super::normal::NormalScreen::new()),
                ),
                one_state(
                    "dashboard with a status message",
                    with_status,
                    Box::new(super::normal::NormalScreen::new()),
                ),
                one_state(
                    "dashboard with a kept filter",
                    kept_filter,
                    Box::new(super::normal::NormalScreen::new()),
                ),
                one_state(
                    "dashboard with a filter that matches nothing",
                    no_match,
                    Box::new(super::normal::NormalScreen::new()),
                ),
                // `render_footer` dispatches on `searching`: without it the filter never reaches
                // the search footer.
                one_state(
                    "dashboard with filter footer",
                    filtering,
                    Box::new({
                        let mut s = super::normal::NormalScreen::new();
                        s.searching = true;
                        s
                    }),
                ),
            ]
        }),

        // An overlay of authored text, checked: a hostile project state is behind it and the clean
        // stem must not reach the buffer.
        "HelpScreen" => Some(|identity| {
            vec![one_state(
                "help overlay",
                probe_ctx(identity),
                Box::new(super::help::HelpScreen::new()),
            )]
        }),

        // The identity is every value the popup shows, the whole argv included; drawn over the
        // inbox and the detail view.
        "AckConfirmScreen" => Some(|identity| {
            use super::ack_confirm::{AckConfirmScreen, AckHost};
            use super::owner_actions::{AckRequest, AckTarget};
            let request = || AckRequest {
                alias: identity.to_string(),
                cwd: std::path::PathBuf::from("/nonexistent").join(identity),
                program: "node".to_string(),
                argv: vec![
                    identity.to_string(),
                    "--category".to_string(),
                    "uat_gaps".to_string(),
                    "--milestone".to_string(),
                    identity.to_string(),
                    "--phase".to_string(),
                    identity.to_string(),
                    "--file".to_string(),
                    identity.to_string(),
                    "--archived-milestone".to_string(),
                    identity.to_string(),
                    "--ws".to_string(),
                    identity.to_string(),
                ],
                target: AckTarget {
                    category: "uat_gaps",
                    milestone: identity.to_string(),
                    phase: Some(identity.to_string()),
                    file: Some(identity.to_string()),
                    slug: None,
                    archived_milestone: Some(identity.to_string()),
                    workstream: Some(identity.to_string()),
                    rel_file: identity.to_string(),
                    items: 3,
                },
                phase_argument: Some(identity.to_string()),
                key: super::inbox::InboxKey {
                    alias: identity.to_string(),
                    key: super::owner_block::GroupKey {
                        lane: "test",
                        kind: "uat",
                        scope_label: None,
                        workstream: None,
                        phase: identity.to_string(),
                        file: identity.to_string(),
                    },
                },
            };
            let mut over_inbox = probe_ctx(identity);
            over_inbox
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            vec![
                one_state(
                    "popup over the inbox",
                    over_inbox,
                    Box::new(AckConfirmScreen::new(AckHost::Inbox, request())),
                ),
                one_state(
                    "popup over the detail view",
                    probe_ctx(identity),
                    Box::new(AckConfirmScreen::new(
                        AckHost::Detail(identity.to_string()),
                        request(),
                    )),
                ),
            ]
        }),

        // The identity is every value of the draft and, on the reason field, the buffer; drawn over
        // the inbox and the detail view.
        "SettleChooserScreen" => Some(|identity| {
            use super::ack_confirm::AckHost;
            use super::settle_popup::SettleChooserScreen;
            let mut over_inbox = probe_ctx(identity);
            over_inbox
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            vec![
                one_state(
                    "chooser over the inbox",
                    over_inbox,
                    Box::new(SettleChooserScreen::new(
                        AckHost::Inbox,
                        hostile_settle_draft(identity),
                    )),
                ),
                one_state(
                    "chooser over the detail view",
                    probe_ctx(identity),
                    Box::new(SettleChooserScreen::new(
                        AckHost::Detail(identity.to_string()),
                        hostile_settle_draft(identity),
                    )),
                ),
            ]
        }),

        "SettlePhaseScreen" => Some(|identity| {
            use super::ack_confirm::AckHost;
            use super::owner_settle::MoveTarget;
            use super::settle_popup::SettlePhaseScreen;
            use crossterm::event::{KeyCode, KeyModifiers};
            // Candidate numbers are safe tokens by construction; the names are the
            // roadmap's own text and carry the identity.
            let candidates = || {
                vec![
                    MoveTarget {
                        number: "2".to_owned(),
                        name: Some(identity.to_string()),
                        known: true,
                    },
                    MoveTarget {
                        number: "999.1".to_owned(),
                        name: Some(identity.to_string()),
                        known: true,
                    },
                ]
            };
            let build = |ctx: &mut AppContext, host: AckHost, typed: &str, refuse: bool| {
                let mut screen = SettlePhaseScreen::with_candidates(
                    host,
                    hostile_settle_draft(identity),
                    candidates(),
                    0,
                );
                for ch in typed.chars() {
                    screen.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, ctx);
                }
                if refuse {
                    // The hostile text is not a phase number: the error row draws
                    // the cleaned echo.
                    screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, ctx);
                }
                Box::new(screen) as Box<dyn Screen>
            };
            let mut over_inbox = probe_ctx(identity);
            over_inbox
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            let inbox = build(&mut over_inbox, AckHost::Inbox, "", false);
            let mut over_detail = probe_ctx(identity);
            let detail = build(
                &mut over_detail,
                AckHost::Detail(identity.to_string()),
                // The field takes digits, letters and dots only, so nothing hostile can be
                // typed. This state is there for the drawn entry.
                "12a",
                false,
            );
            let mut refused_ctx = probe_ctx(identity);
            let refused = build(&mut refused_ctx, AckHost::Inbox, "1x\u{1b}[2J", true);
            vec![
                one_state("candidates over the inbox", over_inbox, inbox),
                one_state("typed entry over the detail view", over_detail, detail),
                one_state("refused entry with its error row", refused_ctx, refused),
            ]
        }),

        "SettleReasonScreen" => Some(|identity| {
            use super::ack_confirm::AckHost;
            use super::owner_settle::Outcome;
            use super::settle_popup::SettleReasonScreen;
            use crossterm::event::{KeyCode, KeyModifiers};
            let build = |identity: &str,
                         ctx: &mut AppContext,
                         host: AckHost,
                         outcome: Outcome,
                         refuse: bool|
             -> Box<dyn Screen> {
                let mut screen =
                    SettleReasonScreen::new(host, hostile_settle_draft(identity), outcome);
                if !refuse {
                    for ch in identity.chars() {
                        screen.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, ctx);
                    }
                } else {
                    screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, ctx);
                }
                Box::new(screen)
            };
            let mut over_inbox = probe_ctx(identity);
            over_inbox
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            let inbox = build(
                identity,
                &mut over_inbox,
                AckHost::Inbox,
                Outcome::WontDo,
                false,
            );
            let mut over_detail = probe_ctx(identity);
            let detail = build(
                identity,
                &mut over_detail,
                AckHost::Detail(identity.to_string()),
                Outcome::DeferPermanently,
                false,
            );
            let mut refused_ctx = probe_ctx(identity);
            let refused = build(
                identity,
                &mut refused_ctx,
                AckHost::Detail(identity.to_string()),
                Outcome::WontDo,
                true,
            );
            vec![
                one_state("reason field over the inbox", over_inbox, inbox),
                one_state("optional reason over the detail view", over_detail, detail),
                one_state(
                    "refused empty reason, with its error row",
                    refused_ctx,
                    refused,
                ),
            ]
        }),

        // The alias and badge words carry the identity; the row comes from the hostile digest.
        "SettleStopScreen" => Some(|identity| {
            use super::ack_confirm::AckHost;
            use super::owner_block::{self, GroupKey};
            use super::settle_popup::SettleStopScreen;
            let digest = hostile_owner_digest(identity);
            let row = owner_block::row_src_for(&digest, &GroupKey::of(&digest.groups[0]))
                .expect("the hostile digest lists a row");
            let ctx_with_digest = || {
                let mut ctx = probe_ctx(identity);
                ctx.owner_digests
                    .insert(identity.to_string(), hostile_owner_digest(identity));
                ctx
            };
            vec![
                one_state(
                    "stop popup over the inbox",
                    ctx_with_digest(),
                    Box::new(SettleStopScreen::new(
                        AckHost::Inbox,
                        identity.to_string(),
                        row.clone(),
                        identity.to_string(),
                    )),
                ),
                one_state(
                    "stop popup over the detail view",
                    ctx_with_digest(),
                    Box::new(SettleStopScreen::new(
                        AckHost::Detail(identity.to_string()),
                        identity.to_string(),
                        row,
                        identity.to_string(),
                    )),
                ),
            ]
        }),

        "SettleConfirmScreen" => Some(|identity| {
            use super::ack_confirm::AckHost;
            use super::owner_settle::MoveTarget;
            use super::owner_settle::{Outcome, SettleChoice, SettlePlan};
            use super::settle_popup::SettleConfirmScreen;
            let plan = || SettlePlan {
                draft: hostile_settle_draft(identity),
                choice: SettleChoice {
                    outcome: Outcome::WontDo,
                    reason: identity.to_string(),
                    move_to: None,
                },
            };
            // A Move whose target name (and number) carry the identity, known or not.
            let move_plan = |known: bool| SettlePlan {
                draft: hostile_settle_draft(identity),
                choice: SettleChoice {
                    outcome: Outcome::Move,
                    reason: identity.to_string(),
                    move_to: Some(MoveTarget {
                        number: identity.to_string(),
                        name: known.then(|| identity.to_string()),
                        known,
                    }),
                },
            };
            let mut over_inbox = probe_ctx(identity);
            over_inbox
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            vec![
                one_state(
                    "popup over the inbox",
                    over_inbox,
                    Box::new(SettleConfirmScreen::new(AckHost::Inbox, plan())),
                ),
                one_state(
                    "move popup with a named phase",
                    probe_ctx(identity),
                    Box::new(SettleConfirmScreen::new(AckHost::Inbox, move_plan(true))),
                ),
                one_state(
                    "move popup with the unknown-phase warning",
                    probe_ctx(identity),
                    Box::new(SettleConfirmScreen::new(
                        AckHost::Detail(identity.to_string()),
                        move_plan(false),
                    )),
                ),
                one_state(
                    "popup over the detail view",
                    probe_ctx(identity),
                    Box::new(SettleConfirmScreen::new(
                        AckHost::Detail(identity.to_string()),
                        plan(),
                    )),
                ),
                one_state(
                    "popup in the full-command view",
                    probe_ctx(identity),
                    Box::new(
                        SettleConfirmScreen::new(AckHost::Inbox, plan()).showing_full_command(),
                    ),
                ),
            ]
        }),

        // The identity is the alias and every digest string behind it; a second state adds a status
        // message carrying it, as `v`'s refusals do.
        "InboxScreen" => Some(|identity| {
            let mut with_owner = probe_ctx(identity);
            with_owner
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            let mut with_status = probe_ctx(identity);
            with_status
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            with_status.status_message = Some((
                status_message_like_app_builds_it(identity),
                std::time::Instant::now(),
            ));
            // Every row expanded, Old debt open, cursor on the fold line, plus a status message
            // from the `o` refusals.
            let mut drilled = probe_ctx(identity);
            drilled
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            // The merged row expands to its `file` sub-headings; the Stale fold is open with its
            // hostile row expanded.
            drilled
                .inbox_view
                .open_folds
                .insert(super::owner_block::Fold::OldDebt);
            drilled
                .inbox_view
                .open_folds
                .insert(super::owner_block::Fold::Stale);
            let keys: Vec<_> = super::inbox::stop_rows(&drilled)
                .iter()
                .map(super::inbox::InboxRow::key)
                .collect();
            drilled.inbox_view.expanded.extend(keys);
            drilled.inbox_view.cursor = Some(super::inbox::InboxStop::FoldLine);
            drilled.inbox_view.fold_cursor = Some(super::owner_block::Fold::OldDebt);
            drilled.status_message = Some((
                format!("Cannot open {identity}: not readable"),
                std::time::Instant::now(),
            ));
            // A failed acknowledge carries gsd-core's output line and the file name.
            let mut acknowledge_failed = probe_ctx(identity);
            acknowledge_failed
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            acknowledge_failed.status_message = Some((
                format!("Acknowledge failed: {identity}"),
                std::time::Instant::now(),
            ));
            // The action menu draws the command, file name, alias and blocked reasons.
            let mut menu_open = probe_ctx(identity);
            menu_open
                .owner_digests
                .insert(identity.to_string(), hostile_owner_digest(identity));
            let mut menu_screen = super::inbox::InboxScreen::new();
            let _ = menu_screen.handle_key(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
                &mut menu_open,
            );
            vec![
                one_state(
                    "inbox with the action menu open over a hostile row",
                    menu_open,
                    Box::new(menu_screen),
                ),
                one_state(
                    "inbox after a failed acknowledge",
                    acknowledge_failed,
                    Box::new(super::inbox::InboxScreen::new()),
                ),
                one_state(
                    "inbox over hostile owner digests",
                    with_owner,
                    Box::new(super::inbox::InboxScreen::new()),
                ),
                one_state(
                    "inbox with an error",
                    with_error(probe_ctx(identity), identity),
                    Box::new(super::inbox::InboxScreen::new()),
                ),
                one_state(
                    "inbox with a status message",
                    with_status,
                    Box::new(super::inbox::InboxScreen::new()),
                ),
                one_state(
                    "inbox expanded, Old debt open, fold line selected",
                    drilled,
                    Box::new(super::inbox::InboxScreen::new()),
                ),
            ]
        }),

        // The identity is the alias, the path and every line, as markdown and as plain text.
        "OwnerFileViewScreen" => Some(|identity| {
            let text = format!("{identity}\n```\n{identity}\n```\n- {identity}");
            vec![
                one_state(
                    "viewer over a markdown file",
                    probe_ctx(identity),
                    Box::new(super::owner_file_view::OwnerFileViewScreen::new(
                        identity, identity, &text,
                    )),
                ),
                one_state(
                    "viewer over a plain file",
                    probe_ctx(identity),
                    Box::new(super::owner_file_view::OwnerFileViewScreen::new(
                        identity,
                        "HANDOFF.json",
                        &text,
                    )),
                ),
            ]
        }),

        "PreferencesScreen" => Some(|identity| {
            vec![
                one_state(
                    "preferences screen",
                    probe_ctx(identity),
                    Box::new(super::preferences::PreferencesScreen::new()),
                ),
                one_state(
                    "preferences screen with a status message",
                    with_status(probe_ctx(identity), identity),
                    Box::new(super::preferences::PreferencesScreen::new()),
                ),
            ]
        }),

        "DetailScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, ctx| {
                let screen = super::detail::DetailScreen::new(identity.to_string());
                // The menu opens only once the cursor is parked on a row, which needs a project
                // state: the chrome baseline has none.
                let parked = ctx.project_states.contains_key(identity)
                    && ctx
                        .view_cache
                        .get(identity)
                        .is_some_and(|cache| cache.owner_block.cursor.is_some());
                Box::new(if parked {
                    screen.with_owner_menu_open(ctx)
                } else {
                    screen
                })
            })
        }),

        "EnqueueScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, ctx| {
                ctx.input_buffer = identity.to_string();
                Box::new(super::enqueue::EnqueueScreen::new(identity.to_string()))
            })
        }),

        "QueueDeleteConfirmScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::queue_delete_confirm::QueueDeleteConfirmScreen::new(
                    identity.to_string(),
                    0,
                    identity.to_string(),
                ))
            })
        }),

        // The popup draws the value and the alias of a project that cannot be changed;
        // the reason is only for the status line.
        "ConfigApplyScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                use crate::config_apply::{ConfigEdit, Outcome, Report, Target};
                let target = |label: &str| Target {
                    label: label.to_string(),
                    root: std::path::PathBuf::from("/nonexistent").join(identity),
                };
                let mut change = Report::failed("other", "");
                change.outcome = Outcome::WouldChange;
                Box::new(super::config_apply_confirm::ConfigApplyScreen::new(
                    identity.to_string(),
                    ConfigEdit::set("response_language", identity)
                        .expect("an alias is a text value"),
                    vec![target("other"), target(identity)],
                    &[change, Report::failed(identity, identity)],
                ))
            })
        }),

        // The only file content its footer draws is the control word; the run id is never drawn.
        "ControlChooserScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::driver_steer::ControlChooserScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    Some(identity.to_string()),
                ))
            })
        }),

        // The stale-temp footer draws a path, so the identity is that path; the fixed-copy reasons
        // draw nothing hostile.
        "EditChooserScreen" => Some(|identity| {
            use super::driver_steer::{ChooserReason, EditChooserScreen};
            let mut states = states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(EditChooserScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    std::path::PathBuf::from(identity),
                    ChooserReason::Stale,
                ))
            });
            for (label, reason) in [
                ("conflict", ChooserReason::Conflict),
                ("insane body", ChooserReason::Insane),
                ("declined lint", ChooserReason::NotApplied),
            ] {
                states.push(one_state(
                    label,
                    probe_ctx(identity),
                    Box::new(EditChooserScreen::new(
                        identity.to_string(),
                        identity.to_string(),
                        std::path::PathBuf::from(identity),
                        reason,
                    )),
                ));
            }
            states
        }),

        // A finding quotes the edited body, so it carries the identity.
        "EditLintConfirmScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::driver_steer::EditLintConfirmScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    std::path::PathBuf::from(identity),
                    vec![format!("DIRECTION.md:3: {identity}"), identity.to_string()],
                ))
            })
        }),

        // The identity is every run-derived value the form draws; extra states draw the claude
        // refusal and a field being typed, which echoes the buffer.
        "LaunchFormScreen" => Some(|identity| {
            use super::driver_launch::{LaunchForm, LaunchFormScreen, LaunchKind, LaunchPreflight};
            use crossterm::event::{KeyCode, KeyModifiers};
            let seed = |identity: &str, ctx: &mut AppContext, preflight: LaunchPreflight| {
                ctx.view_cache
                    .entry(identity.to_string())
                    .or_default()
                    .launch_preflight = Some((identity.to_string(), preflight));
            };
            let hostile_form = |identity: &str| {
                let mut form = LaunchForm::fresh();
                form.args.model = identity.to_string();
                form
            };
            let degraded = |identity: &str| LaunchPreflight {
                missing: vec![identity.to_string()],
                claude_refusal: None,
                control: Some(identity.to_string()),
                lint_problems: vec![format!("DIRECTION.md:3: {identity}")],
                lint_warnings: vec![format!("DIRECTION.md:4: warning: {identity}")],
                protections_absent: vec![identity.to_string()],
                unsandboxed_absent: vec![identity.to_string()],
            };
            let mut states = states_over_sub_views(identity, &|identity, ctx| {
                seed(identity, ctx, degraded(identity));
                Box::new(LaunchFormScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    LaunchKind::Relaunch,
                    hostile_form(identity),
                ))
            });
            let mut refused_ctx = probe_ctx(identity);
            seed(
                identity,
                &mut refused_ctx,
                LaunchPreflight {
                    claude_refusal: Some(identity.to_string()),
                    ..LaunchPreflight::default()
                },
            );
            states.push(one_state(
                "claude refusal",
                refused_ctx,
                Box::new(LaunchFormScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    LaunchKind::Launch,
                    hostile_form(identity),
                )),
            ));
            // The form's `; absent: ..` suffix draws `protections_absent`.
            let mut absent_ctx = probe_ctx(identity);
            seed(
                identity,
                &mut absent_ctx,
                LaunchPreflight {
                    protections_absent: vec![identity.to_string()],
                    ..LaunchPreflight::default()
                },
            );
            states.push(one_state(
                "sandbox with an absent protection",
                absent_ctx,
                Box::new(LaunchFormScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    LaunchKind::Launch,
                    hostile_form(identity),
                )),
            ));
            let mut typing_ctx = probe_ctx(identity);
            seed(identity, &mut typing_ctx, LaunchPreflight::default());
            let mut typing = LaunchFormScreen::new(
                identity.to_string(),
                identity.to_string(),
                LaunchKind::Launch,
                LaunchForm::fresh(),
            );
            typing.handle_key(KeyCode::Char('e'), KeyModifiers::NONE, &mut typing_ctx);
            for ch in identity.chars() {
                typing.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, &mut typing_ctx);
            }
            states.push(one_state("model being typed", typing_ctx, Box::new(typing)));
            states
        }),

        // Every sub-state of the popup, with hostile todo titles, file names, input, agent report
        // and merge diff.
        "OneoffScreen" => Some(|identity| {
            use super::oneoff::OneoffScreen;
            use crossterm::event::{KeyCode, KeyModifiers};
            let seed = |identity: &str, ctx: &mut AppContext| {
                let cache = ctx.view_cache.entry(identity.to_string()).or_default();
                cache.oneoff_todos = Some(Ok(crate::oneoff::todos::PendingTodos {
                    todos: vec![crate::oneoff::todos::PendingTodo {
                        file_name: format!("{identity}.md"),
                        title: identity.to_string(),
                    }],
                    older: 1,
                }));
                // A finished, agent-resolved run with the identity in every run-derived field, and
                // a live one.
                let mut view = super::oneoff::tests::finished_view(identity);
                view.record.run_id = identity.to_string();
                // The dispatch branch and the prune note are run-derived.
                view.record.dispatch_branch = Some(identity.to_string());
                view.record.dispatch_tip = Some("a".repeat(40));
                view.record.pruned = Some(crate::oneoff::store::Pruned {
                    at: identity.to_string(),
                    note: identity.to_string(),
                });
                view.land_attempts = vec![1];
                // A tracked branch that outlived the landing, with git's reason.
                view.record.tracked_branch = Some(format!("refs/heads/gsd-oneoff/{identity}"));
                view.record.tracking_note = Some(identity.to_string());
                // An already-landed record, every field run-derived.
                view.record.landed.push(crate::oneoff::store::Landing {
                    merge_sha: Some(identity.to_string()),
                    target_tip: Some(identity.to_string()),
                    ..crate::oneoff::store::Landing::plain(
                        crate::oneoff::store::LandingKind::AlreadyLanded,
                        identity.to_string(),
                        identity.to_string(),
                    )
                });
                view.record.landed.push(crate::oneoff::store::Landing {
                    kind: crate::oneoff::store::LandingKind::Merged,
                    at: "2026-11-03T11:00:00Z".to_string(),
                    detail: identity.to_string(),
                    how: Some(crate::oneoff::store::MergeHow::Resolved),
                    merge_sha: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
                    conflicted: vec![identity.to_string()],
                    attempts: vec![identity.to_string()],
                    range: Some(identity.to_string()),
                    target_tip: None,
                    hooks_not_run: vec![identity.to_string()],
                });
                view.record.stop = Some(crate::oneoff::cancel::StopRecord {
                    kind: crate::oneoff::cancel::StopKind::Pause,
                    requested_at: identity.to_string(),
                    ended_at: Some(identity.to_string()),
                    escalated: true,
                    by: crate::oneoff::cancel::StopBy::Tui,
                    refused: Some(identity.to_string()),
                });
                view.record.resumed_from = Some(identity.to_string());
                view.record.resumed_by = Some(identity.to_string());
                view.record.resume_merge = Some(crate::oneoff::store::ResumeMerge {
                    how: Some(crate::oneoff::store::MergeHow::Resolved),
                    branch: identity.to_string(),
                    merge_sha: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
                    conflicted: vec![identity.to_string()],
                    attempts: vec![identity.to_string()],
                    failure: Some(identity.to_string()),
                });
                view.record.land_failure = Some(crate::oneoff::store::LandFailure {
                    at: "2026-11-03T11:00:00Z".to_string(),
                    reason: identity.to_string(),
                    conflicted: vec![identity.to_string()],
                    attempts: vec![identity.to_string()],
                    stop: None,
                });
                let mut live = super::oneoff::tests::finished_view(identity);
                live.record.run_id = format!("{identity}-2");
                live.live = crate::oneoff::store::LiveState::Running;
                view.clones = vec!["work".to_string()];
                view.run_dir = std::path::PathBuf::from(identity);
                view.record.kept = vec![crate::oneoff::store::KeptClone {
                    clone: "work".to_string(),
                    reason: identity.to_string(),
                }];
                cache.oneoff_runs = vec![live, view];
                cache.oneoff_folders = vec![crate::oneoff::store::RunFolder {
                    id: identity.to_string(),
                    path: std::path::PathBuf::from(identity),
                    reason: identity.to_string(),
                }];
                // A process that a discard was refused for: anybody can name one.
                cache.oneoff_unreadable =
                    Some((identity.to_string(), vec![format!("{identity} (pid 7)")]));
            };
            let mut states = states_over_sub_views(identity, &|identity, ctx| {
                seed(identity, ctx);
                Box::new(OneoffScreen::picker(identity.to_string()))
            });
            let mut input_ctx = probe_ctx(identity);
            seed(identity, &mut input_ctx);
            let mut input = OneoffScreen::picker(identity.to_string());
            // Down to the `type a task...` row, then `q` opens the input.
            input.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut input_ctx);
            input.handle_key(KeyCode::Char('q'), KeyModifiers::NONE, &mut input_ctx);
            for ch in identity.chars() {
                input.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, &mut input_ctx);
            }
            states.push(one_state("task input", input_ctx, Box::new(input)));
            let mut confirm_ctx = probe_ctx(identity);
            seed(identity, &mut confirm_ctx);
            let mut confirm = OneoffScreen::picker(identity.to_string());
            confirm.handle_key(KeyCode::Char('q'), KeyModifiers::NONE, &mut confirm_ctx);
            states.push(one_state("confirm", confirm_ctx, Box::new(confirm)));
            let mut result_ctx = probe_ctx(identity);
            seed(identity, &mut result_ctx);
            let mut result = OneoffScreen::list(identity.to_string());
            // Down to the resolved run, then Enter opens its summary.
            result.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut result_ctx);
            result.handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut result_ctx);
            states.push(one_state("result", result_ctx, Box::new(result)));
            let mut list_ctx = probe_ctx(identity);
            seed(identity, &mut list_ctx);
            states.push(one_state(
                "run list",
                list_ctx,
                Box::new(OneoffScreen::list(identity.to_string())),
            ));
            // The resume question for a resumable run.
            let mut resume_ctx = probe_ctx(identity);
            seed(identity, &mut resume_ctx);
            {
                let cache = resume_ctx
                    .view_cache
                    .entry(identity.to_string())
                    .or_default();
                if let Some(view) = cache.oneoff_runs.get_mut(1) {
                    view.record.outcome = Some(crate::oneoff::AgentOutcome::Paused);
                    view.record.head = Some("a".repeat(40));
                    view.record.commits = Some(1);
                    view.record.tracked_branch = Some(format!("refs/heads/gsd-oneoff/{identity}"));
                    view.record.landed.clear();
                    view.record.resumed_by = None;
                    view.land_attempts.clear();
                }
            }
            let mut resume = OneoffScreen::list(identity.to_string());
            resume.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut resume_ctx);
            resume.handle_key(KeyCode::Char('u'), KeyModifiers::NONE, &mut resume_ctx);
            states.push(one_state("resume ask", resume_ctx, Box::new(resume)));
            // The merge question names the hostile dispatch branch.
            let mut merge_ctx = probe_ctx(identity);
            seed(identity, &mut merge_ctx);
            {
                let cache = merge_ctx
                    .view_cache
                    .entry(identity.to_string())
                    .or_default();
                if let Some(view) = cache.oneoff_runs.get_mut(1) {
                    view.record.landed.clear();
                    view.record.land_failure = None;
                    view.record.resumed_by = None;
                }
            }
            let mut merge_ask = OneoffScreen::list(identity.to_string());
            merge_ask.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut merge_ctx);
            merge_ask.handle_key(KeyCode::Char('m'), KeyModifiers::NONE, &mut merge_ctx);
            states.push(one_state("merge ask", merge_ctx, Box::new(merge_ask)));
            // The question of a discard names the process.
            let mut discard_ctx = probe_ctx(identity);
            seed(identity, &mut discard_ctx);
            let mut discard_ask = OneoffScreen::list(identity.to_string());
            for key in ['j', 'D'] {
                discard_ask.handle_key(KeyCode::Char(key), KeyModifiers::NONE, &mut discard_ctx);
            }
            states.push(one_state("discard ask", discard_ctx, Box::new(discard_ask)));
            // The stop, kill and pause confirmations name the hostile run id.
            for (key, name) in [('x', "ask stop"), ('X', "ask kill"), ('z', "ask pause")] {
                let mut ask_ctx = probe_ctx(identity);
                seed(identity, &mut ask_ctx);
                let mut ask = OneoffScreen::list(identity.to_string());
                // The first row is the live run.
                ask.handle_key(KeyCode::Char(key), KeyModifiers::NONE, &mut ask_ctx);
                states.push(one_state(name, ask_ctx, Box::new(ask)));
            }
            let mut diff_ctx = probe_ctx(identity);
            seed(identity, &mut diff_ctx);
            let mut diff = OneoffScreen::list(identity.to_string());
            diff.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut diff_ctx);
            diff.handle_key(KeyCode::Char('d'), KeyModifiers::NONE, &mut diff_ctx);
            diff_ctx
                .view_cache
                .entry(identity.to_string())
                .or_default()
                .oneoff_diff = Some((
                identity.to_string(),
                Ok(vec![
                    format!("conflicted: {identity}"),
                    format!("+1 -1  {identity}"),
                    format!("bin  {identity}"),
                    format!("... 3 more files {identity}"),
                    String::new(),
                    format!("diff --git a/{identity} b/{identity}"),
                    format!("@@ -1 +1 @@ {identity}"),
                    format!("+{identity}"),
                    format!("-{identity}"),
                    format!("truncated — 1 more file, ~2 more lines {identity}"),
                ]),
            ));
            diff_ctx.status_message = Some((
                format!("merge diff export failed: {identity}"),
                std::time::Instant::now(),
            ));
            states.push(one_state("merge diff", diff_ctx, Box::new(diff)));
            let mut error_ctx = probe_ctx(identity);
            seed(identity, &mut error_ctx);
            let mut error = OneoffScreen::list(identity.to_string());
            error.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut error_ctx);
            error.handle_key(KeyCode::Char('d'), KeyModifiers::NONE, &mut error_ctx);
            error_ctx
                .view_cache
                .entry(identity.to_string())
                .or_default()
                .oneoff_diff = Some((identity.to_string(), Err(identity.to_string())));
            states.push(one_state("merge diff error", error_ctx, Box::new(error)));
            states
        }),

        // The one-off live viewer: the identity is the run id, a ring line and, in one
        // state each, the typed message in the composer and the status message.
        "OneoffViewerScreen" => Some(|identity| {
            use super::oneoff_viewer::tests::seed;
            use crossterm::event::{KeyCode, KeyModifiers};
            let live = crate::oneoff::store::LiveState::Running;
            let lines = vec![identity.to_string(), format!("you: {identity}")];
            let mut viewer_ctx = probe_ctx(identity);
            let viewer = seed(&mut viewer_ctx, identity, identity, lines.clone(), live);
            let mut composer_ctx = probe_ctx(identity);
            let mut composing = seed(&mut composer_ctx, identity, identity, lines.clone(), live);
            composing.handle_key(KeyCode::Char('i'), KeyModifiers::NONE, &mut composer_ctx);
            for ch in identity.chars() {
                composing.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, &mut composer_ctx);
            }
            let mut status_ctx = probe_ctx(identity);
            let told = seed(&mut status_ctx, identity, identity, lines, live);
            status_ctx.status_message = Some((
                format!("Not sent to {identity}: {identity}"),
                std::time::Instant::now(),
            ));
            vec![
                one_state("status message", status_ctx, Box::new(told)),
                one_state("viewer", viewer_ctx, Box::new(viewer)),
                one_state("composer", composer_ctx, Box::new(composing)),
            ]
        }),

        // The identity is the typed buffer (through the real key handler, so a reachable state) and
        // the id the App says already exists.
        "SlugInputScreen" => Some(|identity| {
            use super::driver_launch::{NewRunStatus, SlugInputScreen};
            use crossterm::event::{KeyCode, KeyModifiers};
            let mut states = states_over_sub_views(identity, &|identity, ctx| {
                let mut screen = SlugInputScreen::new(identity.to_string());
                for ch in identity.chars() {
                    screen.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, ctx);
                }
                Box::new(screen)
            });
            let mut ctx = probe_ctx(identity);
            ctx.view_cache
                .entry(identity.to_string())
                .or_default()
                .new_run_status = Some(NewRunStatus::Exists(identity.to_string()));
            states.push(one_state(
                "the run already exists",
                ctx,
                Box::new(SlugInputScreen::new(identity.to_string())),
            ));
            states
        }),

        // A finding quotes the edited body; the run id is dispatched, never drawn.
        "LintPopupScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::driver_launch::LintPopupScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    vec![format!("DIRECTION.md:3: {identity}"), identity.to_string()],
                ))
            })
        }),

        // The identity is the run id, the alias and a missing sandbox piece, over every detail tab.
        "UnsandboxedConfirmScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::driver_launch::UnsandboxedConfirmScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    crate::cli::launch_defaults(),
                    vec![identity.to_string()],
                    vec![identity.to_string()],
                ))
            })
        }),

        // The identity is the run id the prompt names, over every detail tab.
        "PoliteStopScreen" => Some(|identity| {
            states_over_sub_views(identity, &|identity, _ctx| {
                Box::new(super::driver_steer::PoliteStopScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                ))
            })
        }),

        // The identity is the item id, park rule and typed buffer (through the real key handler); a
        // second set presses Enter on a refused buffer for the error row.
        "AnswerScreen" => Some(|identity| {
            use crossterm::event::{KeyCode, KeyModifiers};
            let build = |identity: &str, ctx: &mut AppContext, refused: bool| -> Box<dyn Screen> {
                let mut screen = super::driver_steer::AnswerScreen::new(
                    identity.to_string(),
                    identity.to_string(),
                    identity.to_string(),
                    Some(identity.to_string()),
                );
                for ch in identity.chars() {
                    screen.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, ctx);
                }
                if refused {
                    for ch in "<!--".chars() {
                        screen.handle_key(KeyCode::Char(ch), KeyModifiers::NONE, ctx);
                    }
                    screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, ctx);
                }
                Box::new(screen)
            };
            let mut states =
                states_over_sub_views(identity, &|identity, ctx| build(identity, ctx, false));
            let mut ctx = probe_ctx(identity);
            let refused = build(identity, &mut ctx, true);
            states.push(one_state(
                "refused answer, with its error row",
                ctx,
                refused,
            ));
            states
        }),

        // All three prompts: the launcher stop (which also names a run id), and
        // both directions of the opt-in toggle. Each names the alias.
        "DriverConfirmScreen" => Some(|identity| {
            use super::driver_confirm::{DriverAction, DriverConfirmScreen};
            let opted_in = {
                let mut ctx = probe_ctx(identity);
                crate::registry::record_opt_in(&mut ctx.config, identity).ok();
                ctx
            };
            vec![
                one_state(
                    "launcher stop prompt",
                    probe_ctx(identity),
                    Box::new(DriverConfirmScreen::new_launcher_stop(
                        identity.to_string(),
                        identity.to_string(),
                    )),
                ),
                one_state(
                    "opt-in grant prompt",
                    probe_ctx(identity),
                    Box::new(DriverConfirmScreen::new(
                        identity.to_string(),
                        DriverAction::ToggleOptIn,
                    )),
                ),
                one_state(
                    "opt-in withdrawal prompt",
                    opted_in,
                    Box::new(DriverConfirmScreen::new(
                        identity.to_string(),
                        DriverAction::ToggleOptIn,
                    )),
                ),
            ]
        }),

        // The refusal path carries an identity this build did not author: `AliasRefusal`'s
        // `Display` embeds the refused alias.
        "AddProjectScreen" => Some(|identity| {
            let mut refused = probe_ctx(identity);
            refused.input_buffer = identity.to_string();
            refused.error_message = Some(
                crate::registry::Alias::new(identity)
                    .map(|_| String::new())
                    .unwrap_or_else(|refusal| refusal.to_string()),
            );
            let mut typing = probe_ctx(identity);
            typing.input_buffer = identity.to_string();
            vec![
                one_state(
                    "alias field",
                    typing,
                    Box::new(super::add_project::AddProjectScreen::new_alias()),
                ),
                one_state(
                    "alias field with the refusal echoed beside it",
                    refused,
                    Box::new(super::add_project::AddProjectScreen::new_alias()),
                ),
                one_state(
                    "alias field with a status message",
                    with_status(probe_ctx(identity), identity),
                    Box::new(super::add_project::AddProjectScreen::new_alias()),
                ),
            ]
        }),

        "CreateProjectScreen" => Some(|identity| {
            let mut typing = probe_ctx(identity);
            typing.input_buffer = identity.to_string();
            let mut errored = probe_ctx(identity);
            errored.input_buffer = identity.to_string();
            errored.error_message = Some(identity.to_string());
            vec![
                one_state(
                    "name field",
                    typing,
                    Box::new(super::create_project::CreateProjectScreen::new_name()),
                ),
                one_state(
                    "name field with an error echoed beside it",
                    errored,
                    Box::new(super::create_project::CreateProjectScreen::new_name()),
                ),
                one_state(
                    "name field with a status message",
                    with_status(probe_ctx(identity), identity),
                    Box::new(super::create_project::CreateProjectScreen::new_name()),
                ),
            ]
        }),

        _ => None,
    }
}

/// Wide and tall enough that nothing under probe is clipped or wrapped.
const PROBE_WIDTH: u16 = 200;
const PROBE_HEIGHT: u16 = 60;

fn render_to_text(screen: &dyn Screen, ctx: &AppContext) -> String {
    render_into_probe_buffer(|frame, area| screen.render(frame, area, ctx))
}

/// Shared with [`survives_a_rendered_buffer`], so the precondition and the assertions measure
/// through the same harness.
fn render_into_probe_buffer(
    draw: impl FnOnce(&mut ratatui::Frame, ratatui::layout::Rect),
) -> String {
    let mut terminal =
        Terminal::new(TestBackend::new(PROBE_WIDTH, PROBE_HEIGHT)).expect("TestBackend terminal");
    terminal
        .draw(|frame| {
            let area = frame.area();
            draw(frame, area);
        })
        .expect("draw the widget under probe");
    let buffer = terminal.backend().buffer().clone();
    (0..PROBE_HEIGHT)
        .map(|y| {
            (0..PROBE_WIDTH)
                .map(|x| {
                    buffer
                        .cell((x, y))
                        .map(|cell| cell.symbol())
                        .unwrap_or(" ")
                        .to_string()
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn invisible_chars(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| is_invisible_formatting_char(*c))
        .collect()
}

/// ratatui 0.30.2: `Paragraph` drops `U+202E`, `U+200B`, `U+00AD`, `U+2062`, `U+2065` and `U+FEFF`,
/// `ListItem` keeps them all; both keep the tag block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeSink {
    /// Keeps every invisible character.
    ListItem,
    /// The family that drops zero-width graphemes before a cell exists.
    Paragraph,
}

/// Whether an invisible-class character of `value` reaches a cell through `sink`. Measured by
/// rendering: pinning `TAG_PAIR` would be red on a harmless reorder and green on a harmful content
/// change.
fn survives_a_rendered_buffer(sink: ProbeSink, value: &str) -> bool {
    use ratatui::text::Line;
    use ratatui::widgets::{List, ListItem, Paragraph};

    let owned = value.to_string();
    let rendered = render_into_probe_buffer(|frame, area| match sink {
        ProbeSink::ListItem => {
            frame.render_widget(List::new(vec![ListItem::new(Line::from(owned))]), area)
        }
        ProbeSink::Paragraph => frame.render_widget(Paragraph::new(owned), area),
    });
    !invisible_chars(&rendered).is_empty()
}

/// Every fixture state, as (screen, state, takes text).
fn text_entry_states() -> Vec<(&'static str, String, bool)> {
    let mut found = Vec::new();
    for (name, _) in SCREEN_IDENTITY_DISPOSITIONS {
        let Some(fixture) = fixture_for(name) else {
            continue;
        };
        for state in fixture("probe") {
            let takes_text = state.screen.captures_text(&state.ctx);
            found.push((*name, state.label, takes_text));
        }
    }
    found
}

/// The screens whose every state takes text, and the single states of the others.
const TEXT_ENTRY_SCREENS: &[&str] = &[
    "AddProjectScreen",
    "AnswerScreen",
    "CreateProjectScreen",
    "EnqueueScreen",
    "SettlePhaseScreen",
    "SettleReasonScreen",
    "SlugInputScreen",
];
const TEXT_ENTRY_STATES: &[(&str, &str)] = &[
    ("DetailScreen", "Defaults tab, string edit"),
    ("LaunchFormScreen", "model being typed"),
    ("NormalScreen", "dashboard with filter footer"),
    ("OneoffScreen", "task input"),
    ("OneoffViewerScreen", "composer"),
];

fn expects_text(name: &str, label: &str) -> bool {
    TEXT_ENTRY_SCREENS.contains(&name) || TEXT_ENTRY_STATES.contains(&(name, label))
}

/// Text typed during a stall is kept only where the screen says it takes text
/// ([`Screen::captures_text`]).
#[test]
fn every_text_entry_screen_says_so() {
    let states = text_entry_states();
    let missing: Vec<_> = states
        .iter()
        .filter(|(name, label, takes)| expects_text(name, label) && !takes)
        .collect();
    assert!(missing.is_empty(), "text entry not declared: {missing:?}");
    for name in TEXT_ENTRY_SCREENS {
        assert!(
            states.iter().any(|(n, _, _)| n == name),
            "no state of {name}"
        );
    }
    for (name, label) in TEXT_ENTRY_STATES {
        assert!(
            states.iter().any(|(n, l, _)| n == name && l == label),
            "no state {label:?} of {name}"
        );
    }
}

/// A list or a confirmation that claimed to take text would act on keys typed before
/// it was on screen.
#[test]
fn text_entry_is_not_claimed_by_other_screens() {
    let wrong: Vec<_> = text_entry_states()
        .into_iter()
        .filter(|(name, label, takes)| *takes && !expects_text(name, label))
        .collect();
    assert!(wrong.is_empty(), "text entry claimed by: {wrong:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drives [`census_offences`] with a missing member on each side, so a clean live census cannot
    /// mean it stopped comparing.
    #[test]
    fn the_census_reports_an_unadjudicated_screen_and_a_stale_row() {
        use std::collections::BTreeSet;

        let site = |name: &str, path: &str| (name.to_string(), path.to_string());

        let derived: BTreeSet<ScreenSite> = [
            site("Fixtured", "src/a.rs"),
            site("NobodyFixturedMe", "src/b.rs"),
            // One type name in a second file: keyed on the pair, it is reported.
            site("Fixtured", "src/twin.rs"),
        ]
        .into_iter()
        .collect();
        let table: BTreeSet<ScreenSite> = [
            site("Fixtured", "src/a.rs"),
            site("IOutlivedMySubject", "src/c.rs"),
        ]
        .into_iter()
        .collect();
        let unnameable = vec!["src/macro_generated.rs:42".to_string()];

        let offences = census_offences(&derived, &table, &unnameable);

        assert_eq!(
            offences.len(),
            4,
            "the comparison must report all four harms and only those four, \
             got: {offences:#?}"
        );
        assert!(
            offences
                .iter()
                .any(|o| o.starts_with("UNFIXTURED IMPLEMENTOR") && o.contains("NobodyFixturedMe")),
            "a derived pair whose NAME the table does not carry at all is a \
             screen with no probe fixture and must be reported as that, got: \
             {offences:#?}"
        );
        assert!(
            offences
                .iter()
                .any(|o| o.starts_with("RELOCATED IMPLEMENTOR") && o.contains("src/twin.rs")),
            "a SECOND implementor with the same type name in a different file \
             must be reported. Under the old bare-name key it collapsed into the \
             first and went silently unchecked — that is IN-01, and this arm is \
             the control for it. Got: {offences:#?}"
        );
        assert!(
            offences
                .iter()
                .any(|o| o.starts_with("STALE ROW") && o.contains("IOutlivedMySubject")),
            "a table member absent from the tree is a stale row and must be \
             reported as that — the harms are different and a message that \
             conflates them tells the reader to fix the wrong end, got: \
             {offences:#?}"
        );
        assert!(
            offences
                .iter()
                .any(|o| o.starts_with("UNNAMEABLE IMPLEMENTATION")
                    && o.contains("src/macro_generated.rs:42")),
            "an `impl` whose type name the scan cannot extract must be REPORTED \
             with its file and line, never `continue`d. A census that skips what \
             it cannot name is a census that is silently short, which is the harm \
             this module exists to prevent one level down. Got: {offences:#?}"
        );

        // The clean direction, so "reports something" is not mistaken for "reports everything".
        assert!(
            census_offences(&derived, &derived, &[]).is_empty(),
            "a set compared against itself, with nothing unnameable, must report \
             nothing"
        );
    }

    /// The `false` direction (absent from the first physical line) keeps a join that concatenates
    /// the whole file from passing.
    #[test]
    fn a_wrapped_impl_header_is_one_logical_unit() {
        let needle = format!("{IMPL_HEAD}{IMPL_TAIL}");

        let numbered = |source: &[&str]| -> Vec<(usize, String)> {
            source
                .iter()
                .enumerate()
                .map(|(index, line)| (index + 1, (*line).to_string()))
                .collect()
        };

        for wrapped in [
            vec!["impl Screen for", "    WrappedScreen {", "}"],
            vec!["impl", "    Screen for WrappedScreen {", "}"],
            vec!["impl Screen", "    for WrappedScreen {", "}"],
        ] {
            let lines = numbered(&wrapped);
            assert!(
                !lines[0].1.contains(&needle) || !lines[0].1.contains("WrappedScreen"),
                "the first physical line of {wrapped:?} must not carry the whole \
                 header, or this case is not testing a wrap at all"
            );
            let logical = join_logical_impl_header(&lines, 0);
            let at = logical.find(&needle).unwrap_or_else(|| {
                panic!("the joined header {logical:?} from {wrapped:?} does not carry the needle")
            });
            let name: String = logical[at + needle.len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            assert_eq!(
                name, "WrappedScreen",
                "the joined header {logical:?} from {wrapped:?} must yield the \
                 implementor's name"
            );
        }

        // The bound, so the join cannot swallow a file. A header that never
        // opens a body stops after IMPL_HEADER_JOIN_LINES physical lines.
        let runaway: Vec<&str> = std::iter::once("impl")
            .chain(std::iter::repeat_n("    filler", 20))
            .collect();
        let joined = join_logical_impl_header(&numbered(&runaway), 0);
        assert_eq!(
            joined.matches("filler").count(),
            IMPL_HEADER_JOIN_LINES - 1,
            "the join must stop after {IMPL_HEADER_JOIN_LINES} physical lines; \
             an unbounded join would let one unclosed brace make the census \
             read the rest of the file as one header. Joined: {joined:?}"
        );
    }

    /// The precondition's control in both directions: all-ASCII [`clean_identity`] and
    /// [`zero_width_only_identity`] through [`ProbeSink::Paragraph`] answer `false`, the latter
    /// through [`ProbeSink::ListItem`] `true`. Red if ratatui changes what either drops.
    #[test]
    fn the_teeth_precondition_answers_false_when_the_class_cannot_reach_a_cell() {
        assert!(
            survives_a_rendered_buffer(ProbeSink::ListItem, &hostile_identity()),
            "the live fixture must have teeth, or the precondition guarding \
             assertion 3 is itself vacuous"
        );

        assert!(
            !survives_a_rendered_buffer(ProbeSink::ListItem, &clean_identity()),
            "an all-ASCII identity carries no invisible-class character, so \
             nothing can arrive and the precondition must answer false — a \
             helper that answered true here would be reporting on something \
             other than the fixture"
        );

        let zero_width = zero_width_only_identity();
        assert!(
            !survives_a_rendered_buffer(ProbeSink::Paragraph, &zero_width),
            "{zero_width:?} carries only class members a `Paragraph` DROPS \
             before a cell exists, so the precondition must answer false \
             through that family. If this went true, `Paragraph` has started \
             preserving zero-width graphemes and the STANDING ratatui entry in \
             deferred-items.md needs re-measuring."
        );
        assert!(
            survives_a_rendered_buffer(ProbeSink::ListItem, &zero_width),
            "{zero_width:?} is the SAME value, and through a `ListItem` every \
             one of its class members reaches a cell. One value, two answers: \
             that is what proves this helper measures the render rather than \
             the string, and it is the per-widget correction re-derived inside \
             this tree. If this went false, `ListItem` has started dropping \
             zero-width graphemes and LIMIT 4 must be re-stated."
        );
    }

    /// The live census: the walk's derived set equals the disposition table,
    /// both ways.
    #[test]
    fn the_screen_census_matches_the_tree() {
        let census = screen_implementors_from_source();
        let table = disposition_table();

        let offences = census_offences(&census.implementors, &table, &census.unnameable);
        assert!(
            offences.is_empty(),
            "the derived render surface and the fixture map disagree:\n\n{}",
            offences.join("\n\n")
        );

        assert_eq!(
            census.implementors, table,
            "the walk's set of (type name, path) pairs and the fixture map's set \
             must be equal in both directions"
        );
    }

    /// The macro being the only route to an adjudication is convention (`mod sealed` is
    /// `pub(crate)`); this goes red on a hand-written impl.
    #[test]
    fn no_hand_written_render_adjudicated_impl_skips_the_macro() {
        let files = walked_source_files();
        let offences = adjudication_impl_offences(&files);
        assert_eq!(
            offences.len(),
            0,
            "these sites implement `RenderAdjudicated` by hand rather than \
             through `crate::ui::screens::adjudicate_screen!`: {offences:?}. \
             That is possible — `mod sealed` is `pub(crate)` so any module of \
             this crate can satisfy the supertrait — which is exactly why this \
             is a census and not a claim in a doc. The macro is the route \
             because it emits the seal and the adjudication together and cannot \
             be given a partial one. If a site here is legitimate, it belongs in \
             the macro; if the macro cannot express it, say so at the site and \
             widen this census deliberately."
        );

        // Non-vacuity: the walk saw files and the needle matches the one legitimate site.
        assert!(!files.is_empty());
        let needle = format!("{ADJ_HEAD}{ADJ_MID}{IMPL_TAIL}");
        let macro_sites = files
            .iter()
            .flat_map(|(path, lines)| lines.iter().map(move |(n, l)| (path, n, l)))
            .filter(|(_, _, line)| {
                let t = line.trim_start();
                !t.starts_with("//") && t.contains(&needle) && t.contains(MACRO_BODY_MARKER)
            })
            .count();
        assert_eq!(
            macro_sites, 1,
            "the needle {needle:?} matched {macro_sites} macro-body sites, not \
             the one `adjudicate_screen!` definition. Zero would mean the needle \
             matches nothing and the equality above is vacuous; more than one \
             would mean a second macro emits adjudications and this census's \
             structural exemption is now hiding it."
        );
    }

    /// The census cannot report its OWN definition, and does not report the
    /// macro's.
    #[test]
    fn the_adjudication_census_cannot_report_itself() {
        let files = walked_source_files();
        let this_file: Vec<SourceFile> = files
            .iter()
            .filter(|(path, _)| path.ends_with("render_escape_guard.rs"))
            .cloned()
            .collect();
        assert_eq!(
            this_file.len(),
            1,
            "the walk did not find this module's own source, so the self-match \
             control below is checking nothing"
        );
        assert!(
            adjudication_impl_offences(&this_file).is_empty(),
            "the census reports its own definition site. The needle is assembled \
             at runtime from halves meaningless apart for exactly this reason; \
             something in this file now spells it whole on a line starting with \
             `impl`."
        );
    }

    /// `Screen` is object-safe with `disposition()`: proven by calling both supertrait methods
    /// through `Box<dyn Screen>`.
    #[test]
    fn the_screen_stays_object_safe_after_the_return_type_change() {
        let alias = clean_identity();
        let screens: Vec<Box<dyn Screen>> = vec![
            Box::new(crate::ui::screens::detail::DetailScreen::new(alias.clone())),
            Box::new(crate::ui::screens::help::HelpScreen::new()),
        ];
        assert_eq!(screens.len(), 2);

        for boxed in &screens {
            let as_dyn: &dyn Screen = boxed.as_ref();
            let disposition: RenderDisposition = as_dyn.disposition();
            let reason: &'static str = as_dyn.adjudication_reason();
            assert!(
                matches!(
                    disposition,
                    RENDERS_ATTACKER_INFLUENCED_IDENTITY | RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY
                ),
                "{} reported a disposition outside the two-variant vocabulary, \
                 which the enum makes unrepresentable",
                as_dyn.name()
            );
            assert!(
                !reason.is_empty(),
                "{} adjudicated itself with an empty reason",
                as_dyn.name()
            );
            assert!(disposition.as_str().starts_with("renders_"));
        }
    }

    /// A reason names what a value is, never that it is "escaped" or "safe": that would tell a
    /// reader not to look at the render.
    #[test]
    fn every_adjudication_reason_is_non_empty_and_names_values_not_verdicts() {
        // From `RenderAdjudicated::adjudication_reason`'s own doc.
        const FORBIDDEN: [&str; 2] = ["escaped", "safe"];

        // Whole tokens (alphanumerics, `-`, `_`), not substrings, so a hyphenated id that starts
        // with `safe` does not count.
        fn forbidden_tokens(reason: &str) -> Vec<String> {
            reason
                .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                .map(|token| token.to_ascii_lowercase())
                .filter(|token| FORBIDDEN.contains(&token.as_str()))
                .collect()
        }

        // The control's own control: a bare verdict word must still fire.
        assert_eq!(
            forbidden_tokens("every value here is escaped before it reaches a cell"),
            vec!["escaped".to_string()],
            "the token check no longer fires for a bare verdict word, so every \
             assertion below passes vacuously"
        );
        assert!(
            forbidden_tokens("third-party text under SAFE-07 and DRIVE-01").is_empty(),
            "the token check still reports a requirement ID as a verdict word — \
             the substring defect this formulation exists to fix"
        );

        let clean = clean_identity();
        let mut checked = 0usize;
        for (name, path) in SCREEN_IDENTITY_DISPOSITIONS {
            let Some(build) = fixture_for(name) else {
                panic!("{name} ({path}) has no probe fixture");
            };
            let states = build(&clean);
            let Some(first) = states.first() else {
                panic!("{name} ({path}) built no states");
            };
            let as_dyn: &dyn Screen = first.screen.as_ref();
            let reason = as_dyn.adjudication_reason();
            checked += 1;

            assert!(
                !reason.trim().is_empty(),
                "{name} ({path}) adjudicated itself with an EMPTY reason. The \
                 reason is what a future reader inherits about which values this \
                 screen draws and where their bytes come from; empty, the \
                 adjudication is a disposition with no argument behind it."
            );
            let found = forbidden_tokens(reason);
            assert!(
                found.is_empty(),
                "{name} ({path})'s adjudication reason uses {found:?} as a \
                 whole word, which its own doc forbids: the reason must say \
                 WHICH values the screen draws and WHERE THEIR BYTES COME \
                 FROM, never that they are escaped or safe. A verdict tells \
                 the next reader not to look; a provenance tells them where \
                 to look. Reason: {reason:?}"
            );

            // Printed too, so a `--nocapture` run is the record.
            println!(
                "ADJUDICATION REASON: {name} ({path}) — {} chars, forbidden \
                 tokens: {found:?}",
                reason.chars().count()
            );
        }
        assert_eq!(
            checked,
            SCREEN_IDENTITY_DISPOSITIONS.len(),
            "not every adjudicated screen's reason was read, so this control is \
             narrower than it claims"
        );
        assert!(
            checked >= 11,
            "only {checked} screens were checked; the tree has eleven adjudicated \
             screens, so a smaller number means the fixture map shrank and this \
             control silently narrowed with it"
        );
    }

    /// Every adjudicated implementor can actually be built and rendered.
    #[test]
    fn every_adjudicated_screen_has_a_probe_fixture() {
        let missing: Vec<&str> = SCREEN_IDENTITY_DISPOSITIONS
            .iter()
            .filter(|(name, _)| fixture_for(name).is_none())
            .map(|(name, _)| *name)
            .collect();
        assert!(
            missing.is_empty(),
            "these adjudicated screens have no probe fixture, so their \
             disposition is a claim rather than a check: {missing:?}"
        );
    }

    /// Requires the escaped form, not just no raw one: ratatui 0.30.2's `Paragraph` drops
    /// zero-width characters (`U+00AD`, `U+202E`), turning a hostile key into another name.
    /// `Block::title` and `ListItem` keep them; tag characters survive everywhere.
    #[test]
    fn the_screen_renders_identity_escaped() {
        let clean = clean_identity();
        let hostile = hostile_identity();
        let escaped = display_identity(&hostile);

        // 0. Teeth first: assertion 3 means nothing unless the hostile fixture can put an invisible
        // character in a cell. Checked by rendering, not by pinning `TAG_PAIR`.
        assert!(
            survives_a_rendered_buffer(ProbeSink::ListItem, &hostile),
            "assertion 3 has lost its teeth: no character of the hostile \
             fixture {hostile:?} both satisfies `text::is_invisible_formatting_char` \
             AND survives into a rendered cell, so `invisible_chars` can only \
             ever return empty and assertion 3 passes vacuously while staying \
             green. Look at `LOOK_ALIKE_PAIRS` in src/test_support.rs and at \
             `TAG_PAIR`/`SOFT_HYPHEN_PAIR` above: a reorder that put a pair \
             whose hostile member is dropped before a cell exists at index \
             {TAG_PAIR} is enough to cause this."
        );

        for (name, path) in SCREEN_IDENTITY_DISPOSITIONS {
            let Some(build) = fixture_for(name) else {
                panic!("{name} ({path}) has no probe fixture");
            };

            let clean_states = build(&clean);
            let hostile_states = build(&hostile);
            assert_eq!(
                clean_states.len(),
                hostile_states.len(),
                "{name} ({path}): the fixture must build the same states for a \
                 clean identity as for a hostile one, or the two renders being \
                 compared are not the same picture"
            );
            assert!(
                !clean_states.is_empty(),
                "{name} ({path}): the fixture built no render states, so nothing \
                 about this screen was checked"
            );

            let mut arrived_anywhere = false;
            let mut drew_anything = false;
            // Measured against the chrome baseline: see `chrome_ctx` for why containment cannot
            // tell a tab body from a block title.
            let baseline = detail_chrome_baseline(name, &clean);
            let mut arrived_labels: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            let mut all_labels: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();

            // Read off the constructed instance, so declaration and behaviour cannot drift apart.
            let screen_disposition: RenderDisposition = {
                let as_dyn: &dyn Screen = clean_states[0].screen.as_ref();
                as_dyn.disposition()
            };

            // Quoted in the failure messages below, so a red shows what the screen claims beside
            // what it drew.
            let screen_reason: &'static str = {
                let as_dyn: &dyn Screen = clean_states[0].screen.as_ref();
                as_dyn.adjudication_reason()
            };

            for (clean_state, hostile_state) in clean_states.iter().zip(hostile_states.iter()) {
                let where_ = format!("{name} ({path}) [{}]", clean_state.label);
                let disposition: &dyn Screen = clean_state.screen.as_ref();
                let disposition = disposition.disposition();
                assert_eq!(
                    disposition, screen_disposition,
                    "{where_}: two instances of the same screen reported \
                     different dispositions, which the sealed macro makes \
                     impossible — so the fixture is building a different type \
                     for this state than for the first one"
                );
                let clean_text = render_to_text(clean_state.screen.as_ref(), &clean_state.ctx);
                let hostile_text =
                    render_to_text(hostile_state.screen.as_ref(), &hostile_state.ctx);

                let arrived = clean_text.contains(clean.as_str());
                arrived_anywhere |= arrived;
                drew_anything |= clean_text.chars().any(|c| !c.is_whitespace());
                all_labels.insert(clean_state.label.clone());
                // Strictly more occurrences than the chrome baseline: the block title draws the
                // alias on every tab.
                if let Some(baseline) = baseline.as_ref() {
                    let occurrences = clean_text.matches(clean.as_str()).count();
                    let chrome = baseline.get(&clean_state.label).copied().unwrap_or(0);
                    if occurrences > chrome {
                        arrived_labels.insert(clean_state.label.clone());
                    }
                } else if arrived {
                    arrived_labels.insert(clean_state.label.clone());
                }

                match disposition {
                    RENDERS_ATTACKER_INFLUENCED_IDENTITY => {
                        // 2. Per state, gated on arrival: where the clean identity arrived, the
                        // hostile one must arrive escaped.
                        if arrived {
                            assert!(
                                hostile_text.contains(escaped.as_str()),
                                "{where_} rendered a clean identity but did not \
                                 render {escaped:?} for the hostile one. Route \
                                 what a human READS through \
                                 crate::text::display_identity; the value used \
                                 for lookups, map keys, path segments, \
                                 comparisons and persistence stays RAW.\n\
                                 \n\
                                 What this screen CLAIMS to draw \
                                 (adjudication_reason): {screen_reason}"
                            );

                            // 4. The raw form is absent. Has power for `Block::title` and
                            // `ListItem` only; gated on arrival.
                            assert!(
                                !hostile_text.contains(hostile.as_str()),
                                "{where_} rendered the RAW hostile identity \
                                 {hostile:?} into the terminal buffer. What the \
                                 operator reads is therefore a value the \
                                 terminal may reorder, hide characters in, or \
                                 render as a different string entirely — this is \
                                 Trojan Source (CVE-2021-42574) in a cell. Route \
                                 what a human READS through \
                                 crate::text::render_for_terminal; the raw value \
                                 belongs only in lookups, map keys, path \
                                 segments, subprocess arguments and persistence.\n\
                                 \n\
                                 What this screen CLAIMS to draw \
                                 (adjudication_reason): {screen_reason}"
                            );
                        }
                    }
                    RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY => {
                        // Checked, not claimed: the ASCII clean stem cannot be dropped, so it must
                        // not be in the buffer.
                        assert!(
                            !arrived,
                            "{where_} is adjudicated as rendering no identity, \
                             but it drew one. The row is wrong: re-read the \
                             render, re-state the adjudication, and escape what \
                             a human reads."
                        );
                    }
                }

                // 3. Every state of every screen: the tag block reaches a cell intact, where the
                // operator cannot see it. This forces breadth: any raw value goes red.
                assert!(
                    invisible_chars(&hostile_text).is_empty(),
                    "{where_} rendered {:?} into the terminal buffer. Those \
                     characters render as nothing, so what the operator reads is \
                     not what the value is.\n\
                     \n\
                     What this screen CLAIMS to draw (adjudication_reason): \
                     {screen_reason}",
                    invisible_chars(&hostile_text)
                );
            }

            // 1b. The whole-screen check passes when any one state draws the identity, so each
            // `DetailScreen` state is checked alone. Other screens painting the detail body draw it
            // in their own footer regardless.
            if *name == "DetailScreen" {
                let expected = detail_tabs_expected_to_arrive();
                let missing: Vec<&String> = expected.difference(&arrived_labels).collect();
                let unexpected: Vec<&String> = arrived_labels.difference(&expected).collect();
                let unlisted: Vec<&String> = all_labels
                    .iter()
                    .filter(|label| {
                        !DETAIL_TAB_ARRIVAL
                            .iter()
                            .any(|(recorded, _, _)| *recorded == label.as_str())
                    })
                    .collect();

                assert!(
                    unlisted.is_empty(),
                    "{name} ({path}) was probed in states DETAIL_TAB_ARRIVAL does not \
                     record: {unlisted:?}. A state nobody adjudicated is a state whose \
                     arrival nobody checked; add a row saying whether the identity is \
                     expected to reach that render and why."
                );
                assert!(
                    missing.is_empty(),
                    "{name} ({path}): DETAIL_TAB_ARRIVAL claims the clean identity \
                     reaches {missing:?}, and it did not. TWO CAUSES, in order of \
                     likelihood. (1) The fixture does not reach that render — the cache \
                     `probe_ctx` populates is not the one the tab reads, or a second \
                     field gates the branch (`backlog_expanded`, `archive_depth`, \
                     `browser_depth`, `searching`). Tell this apart by rendering the \
                     state and looking for the tab's EMPTY-branch string in the buffer; \
                     if it is there, the fixture is the problem. (2) The tab genuinely \
                     draws no identity — then the row is wrong and must be flipped to \
                     `false` with that reason. Do NOT delete the row: a populated cache \
                     whose render is never reached is a fixture that proved nothing, and \
                     it must be reported rather than counted as coverage. Arrived: \
                     {arrived_labels:?}"
                );
                assert!(
                    unexpected.is_empty(),
                    "{name} ({path}): the clean identity reached {unexpected:?}, which \
                     DETAIL_TAB_ARRIVAL records as drawing none. The row was written \
                     about a render that has since changed; re-read it, say which value \
                     the tab now draws and where its bytes come from, and flip the row \
                     to `true`."
                );
            }

            // 1. Arrival for the screen as a whole, so one that draws nothing fails instead of
            // passing by silence.
            match screen_disposition {
                RENDERS_ATTACKER_INFLUENCED_IDENTITY => assert!(
                    arrived_anywhere,
                    "{name} ({path}) is adjudicated as rendering identity, but a \
                     clean identity handed to its fixture never reached the \
                     buffer in ANY of its {} states. Either the disposition is \
                     wrong or the fixture does not put the screen in a state \
                     that renders it — and until this passes, every assertion \
                     above it passed by silence.",
                    clean_states.len()
                ),
                _ => assert!(
                    drew_anything,
                    "{name} ({path}) rendered a blank buffer in every state, so \
                     its absence assertions proved nothing"
                ),
            }
        }
    }

    /// The dashboard's agent summary is built from counts, numbers and authored words only: over
    /// the hostile view no form carries the identity.
    #[test]
    fn the_dashboard_agent_summary_draws_no_identity() {
        for identity in [clean_identity(), hostile_identity()] {
            let view = hostile_agent_view(&identity, std::path::Path::new("/nonexistent"));
            let forms = view.summary_forms();
            assert!(
                !forms.is_empty(),
                "the hostile view is active, so it must have summary forms to check"
            );
            for form in &forms {
                assert!(
                    !form.contains(identity.as_str()),
                    "summary form {form:?} carries the agent-authored identity {identity:?}"
                );
            }
        }
    }

    /// `render_footer` dispatches on `searching` before `status_message`, so the branch is
    /// asserted, and with `searching` set the token must be absent.
    #[test]
    fn the_status_footer_state_reaches_the_status_branch() {
        let clean = clean_identity();
        let message = status_message_like_app_builds_it(&clean);

        let mut reached = probe_ctx(&clean);
        reached.status_message = Some((message.clone(), std::time::Instant::now()));
        let reached_text =
            render_to_text(&crate::ui::screens::normal::NormalScreen::new(), &reached);

        assert!(
            reached_text.contains(STATUS_BRANCH_TOKEN),
            "the `dashboard with a status message` state did not reach \
             `render_footer`'s status branch: {STATUS_BRANCH_TOKEN:?} is absent \
             from the rendered buffer. Nothing else on this screen draws that \
             token, so what rendered is `render_normal_footer` and every \
             assertion the probe makes about the status footer is passing by \
             silence. Check that the state leaves `searching` false. \
             Rendered:\n{reached_text}"
        );

        let mut shadowed = probe_ctx(&clean);
        shadowed.status_message = Some((message, std::time::Instant::now()));
        let shadowed_text = render_to_text(
            &{
                let mut s = crate::ui::screens::normal::NormalScreen::new();
                s.searching = true;
                s
            },
            &shadowed,
        );

        assert!(
            !shadowed_text.contains(STATUS_BRANCH_TOKEN),
            "with `searching: true` the same context still drew \
             {STATUS_BRANCH_TOKEN:?}, so the token is not specific to the status \
             branch and the assertion above proves nothing about which branch \
             ran. Find a token only `render_footer`'s status arm can produce."
        );
    }

    /// The two states with a kept filter draw it: the clean text is on the footer row,
    /// and the empty result names it in the table.
    #[test]
    fn the_kept_filter_states_reach_the_footer_and_the_empty_result() {
        let clean = clean_identity();
        let build = fixture_for("NormalScreen").expect("a fixture");
        for (label, matches) in [
            ("dashboard with a kept filter", true),
            ("dashboard with a filter that matches nothing", false),
        ] {
            let state = build(&clean)
                .into_iter()
                .find(|state| state.label == label)
                .expect("the state");
            let text = render_to_text(state.screen.as_ref(), &state.ctx);
            assert!(text.contains("filter: "), "{label}:\n{text}");
            assert_eq!(text.contains("No project matches "), !matches, "{text}");
        }
    }

    /// The probe states with an error draw it: the token is there with the error and
    /// gone without it.
    #[test]
    fn the_error_states_reach_the_footer() {
        let clean = clean_identity();
        for name in ["NormalScreen", "InboxScreen", "DetailScreen"] {
            let build = fixture_for(name).expect("a fixture");
            let mut state = build(&clean)
                .into_iter()
                .find(|state| state.label.ends_with("with an error"))
                .expect("a state with an error");
            let text = render_to_text(state.screen.as_ref(), &state.ctx);
            assert!(text.contains(STATUS_BRANCH_TOKEN), "{name}:\n{text}");
            state.ctx.error_message = None;
            let text = render_to_text(state.screen.as_ref(), &state.ctx);
            assert!(!text.contains(STATUS_BRANCH_TOKEN), "{name}:\n{text}");
        }
    }

    /// The status message must render in the tab bar's title row, and the token must be absent
    /// without it.
    #[test]
    fn mouse_status_title_state_reaches_the_title() {
        let clean = clean_identity();
        let arrange = DETAIL_SUB_STATES
            .iter()
            .find(|(label, _)| *label == "Detail view with a status message")
            .map(|(_, arrange)| *arrange)
            .expect("the state is in DETAIL_SUB_STATES");
        let mut ctx = probe_ctx(&clean);
        arrange(&clean, &mut ctx);
        let screen = crate::ui::screens::detail::DetailScreen::new(clean.clone());
        let text = render_to_text(&screen, &ctx);
        let title_row = text.lines().next().unwrap_or_default();
        assert!(
            title_row.contains(STATUS_BRANCH_TOKEN),
            "the status title did not reach the tab bar's title row: {title_row:?}\n{text}"
        );

        ctx.status_message = None;
        let without = render_to_text(&screen, &ctx);
        assert!(
            !without.contains(STATUS_BRANCH_TOKEN),
            "the token is drawn without a status message, so it proves nothing"
        );
    }

    /// The log rows and the message pane also draw the identity, so the state's arrival
    /// alone says nothing about the Files pane.
    #[test]
    fn the_files_pane_of_the_commit_detail_draws_the_identity() {
        let clean = clean_identity();
        let arrange = DETAIL_SUB_STATES
            .iter()
            .find(|(label, _)| *label == "GitHistory tab, commit pane")
            .map(|(_, arrange)| *arrange)
            .expect("the state is in DETAIL_SUB_STATES");
        let mut ctx = probe_ctx(&clean);
        arrange(&clean, &mut ctx);
        let screen = crate::ui::screens::detail::DetailScreen::new(clean.clone());
        let text = render_to_text(&screen, &ctx);
        let (_, files) = text
            .split_once(" Files ")
            .unwrap_or_else(|| panic!("no Files pane:\n{text}"));
        let first_row = files.lines().nth(1).unwrap_or_default();
        assert!(first_row.contains(&clean), "{first_row:?}\n{text}");
    }

    /// Each section must be drawn, or the escape assertions pass over it in silence.
    #[test]
    fn the_selected_run_view_sites_are_reached() {
        let clean = clean_identity();
        let build = |identity: &str, _ctx: &mut AppContext| -> Box<dyn Screen> {
            Box::new(crate::ui::screens::detail::DetailScreen::new(
                identity.to_string(),
            ))
        };
        let state = states_over_sub_views(&clean, &build)
            .into_iter()
            .find(|s| s.label == "Driver tab")
            .expect("the Driver tab state exists");
        let text = render_to_text(state.screen.as_ref(), &state.ctx);
        for token in [
            "\u{2500}\u{2500} items ",
            "\u{2500}\u{2500} caps ",
            "\u{2500}\u{2500} connected ",
            // Header rows 3-6, each by its label.
            "control ",
            // The list follows the security groups when the run has any.
            "UNSANDBOXED",
            "missing: ",
            "prompt ",
            "  at ",
            "  last ",
            // The gap-round phase and the audit.
            " phase ",
            "audit ",
            // An item row (`parked` from the closed enum) and the cursor-item row.
            "\u{2762} parked",
            "parked: ",
            "answer: ",
            // The LOG pane: its rule, the reset notice, and a rewritten header.
            "\u{2500}\u{2500} log ",
            "! LOG.md was truncated or replaced",
            " I-01 status state=parked rule=needs-human",
        ] {
            assert!(
                text.contains(token),
                "the `Driver tab` state did not reach {token:?}: a new render site is not \
                 probed, so its escape assertion passes by silence. Rendered:\n{text}"
            );
        }
        // Both connections draw the hostile role, state and model.
        assert!(
            text.lines()
                .filter(|line| line.contains(&clean) && line.contains("pid "))
                .count()
                >= 2,
            "the connection rows were not drawn:\n{text}"
        );
    }

    /// The default `Driver tab` state draws only the FULL tier; 14 rows give the SUMMARY tier and
    /// 22 the MEDIUM one, whose rows must arrive escaped.
    #[test]
    fn the_summary_row_and_the_medium_token_row_render_escaped() {
        let clean = clean_identity();
        let hostile = hostile_identity();
        let escaped = display_identity(&hostile);
        let state_for = |identity: &str| {
            let build = |identity: &str, _ctx: &mut AppContext| -> Box<dyn Screen> {
                Box::new(crate::ui::screens::detail::DetailScreen::new(
                    identity.to_string(),
                ))
            };
            states_over_sub_views(identity, &build)
                .into_iter()
                .find(|s| s.label == "Driver tab")
                .expect("the Driver tab state exists")
        };
        for (rows, token_marker, tier) in [(14u16, "ctl ", "SUMMARY"), (22u16, "  ctl ", "MEDIUM")]
        {
            let draw = |state: &ProbeState| {
                render_into_probe_buffer(|frame, area| {
                    state.screen.render(
                        frame,
                        ratatui::layout::Rect {
                            height: rows,
                            ..area
                        },
                        &state.ctx,
                    )
                })
            };
            let clean_text = draw(&state_for(&clean));
            // The row this tier adds carries the identity (run id and status word)
            // and the `ctl` token (the body's control word is the identity).
            assert!(
                clean_text
                    .lines()
                    .any(|line| line.contains(&clean) && line.contains(token_marker)),
                "the {tier} tier did not reach its row with {token_marker:?}: a new render \
                 site is not probed, so its escape assertion passes by silence. \
                 Rendered:\n{clean_text}"
            );
            assert!(
                !clean_text.contains("\u{2500}\u{2500} caps "),
                "the {tier} tier drew the FULL tier's caps rule"
            );

            let hostile_text = draw(&state_for(&hostile));
            assert!(
                invisible_chars(&hostile_text).is_empty(),
                "{tier} tier: an invisible-class character reached a cell: {:?}",
                invisible_chars(&hostile_text)
            );
            assert!(
                !hostile_text.contains(hostile.as_str()),
                "{tier} tier: the RAW hostile identity reached the buffer:\n{hostile_text}"
            );
            assert!(
                hostile_text
                    .lines()
                    .any(|line| line.contains(escaped.as_str()) && line.contains(token_marker)),
                "{tier} tier: the escaped identity {escaped:?} is not on the row with \
                 {token_marker:?}:\n{hostile_text}"
            );
        }
    }

    /// Reaches the popup, not just the field: an index on a non-`String` row would set
    /// `defaults_editing` and render something else. `detail::DEFAULTS_EDIT_BRANCH_TOKEN` is drawn
    /// only by the popup.
    #[test]
    fn the_defaults_string_edit_state_reaches_the_popup_branch() {
        let clean = clean_identity();
        let token = crate::ui::screens::detail::DEFAULTS_EDIT_BRANCH_TOKEN;

        let build = |identity: &str, _ctx: &mut AppContext| -> Box<dyn Screen> {
            Box::new(crate::ui::screens::detail::DetailScreen::new(
                identity.to_string(),
            ))
        };
        let edit_state = states_over_sub_views(&clean, &build)
            .into_iter()
            .find(|s| s.label == "Defaults tab, string edit")
            .expect("no probe state labelled \"Defaults tab, string edit\"");
        let edited = render_to_text(edit_state.screen.as_ref(), &edit_state.ctx);

        assert!(
            edited.contains(token),
            "the `Defaults tab, string edit` state did not reach the popup \
             branch: {token:?} is absent, so `render_defaults_tab` did NOT \
             dispatch into the string-input overlay and every assertion about \
             what the popup renders is passing by silence. Check that \
             `detail::first_string_entry` found a `ConfigValueKind::String` row \
             — it returns `None` for a cache with no `defaults_config`. \
             Rendered:\n{edited}"
        );

        // The other direction: with the overlay closed the token must be absent.
        let mut closed = probe_ctx(&clean);
        closed
            .detail_sub_view_per_project
            .insert(clean.clone(), crate::app::DetailSubView::Defaults);
        closed
            .view_cache
            .entry(clean.clone())
            .or_default()
            .defaults_editing = None;
        let closed_text = render_to_text(
            &crate::ui::screens::detail::DetailScreen::new(clean.clone()),
            &closed,
        );
        assert!(
            !closed_text.contains(token),
            "with `defaults_editing` left `None` the same tab still drew \
             {token:?}, so the token is not specific to the string-edit overlay \
             and the assertion above proves nothing about which branch ran."
        );
    }

    /// Shares no substring with the fixture pair, or the alias's own render would satisfy the
    /// arrival assertion.
    const ECHO_SPOT_CHECK_ALIAS: &str = "s1-spot-check-project";

    /// Type `typed` into the Enqueue screen and return the rendered buffer's
    /// cell symbols, through the real [`super::super::Screen::render`].
    fn enqueue_echo_text(typed: &str) -> String {
        let mut ctx = super::super::tests::ctx_with_aliases(&[ECHO_SPOT_CHECK_ALIAS]);
        ctx.input_buffer = typed.to_string();
        let screen =
            crate::ui::screens::enqueue::EnqueueScreen::new(ECHO_SPOT_CHECK_ALIAS.to_string());
        render_to_text(&screen, &ctx)
    }

    /// The footer is a `Paragraph`, which drops zero-width characters itself, so only
    /// [`TAG_PAIR`]'s `U+E0041` shows the escape ran.
    /// Covers `EnqueueScreen` only; other input screens get no clean-value check.
    #[test]
    fn an_input_echo_screen_escapes_a_hostile_value_and_leaves_a_clean_one_alone() {
        // Imported by index, never respelled (the `DEGENERATE` uniqueness scan).
        let (clean, hostile) = LOOK_ALIKE_PAIRS[TAG_PAIR];

        // The fixture is only meaningful if the hostile member actually carries
        // a member of the class. Asserted, not assumed.
        assert!(
            !invisible_chars(hostile).is_empty(),
            "the hostile member of LOOK_ALIKE_PAIRS[{TAG_PAIR}] ({hostile:?}) \
             carries no character satisfying `text::is_invisible_formatting_char`, \
             so the hostile direction below would pass on an empty property. \
             LOOK_ALIKE_PAIRS is addressed positionally and a reorder is enough \
             to cause this."
        );

        // Arrival first: a clean value must reach the cells unchanged, or the escape rewrites
        // ordinary typing.
        let clean_text = enqueue_echo_text(clean);
        assert!(
            clean_text.contains(clean),
            "the clean value {clean:?} did not reach the rendered buffer at \
             all, so nothing below is evidence of anything. Either the fixture \
             never arrived — the echo stopped rendering `ctx.input_buffer`, or \
             the footer moved — or the escape REWROTE a clean value that \
             needed no rewriting. Those are different defects and both are \
             failures; check the buffer to tell them apart."
        );

        let hostile_text = enqueue_echo_text(hostile);
        let survivors = invisible_chars(&hostile_text);
        assert!(
            survivors.is_empty(),
            "EnqueueScreen rendered {} invisible-formatting character(s) into \
             the buffer: {survivors:?}. What the operator typed reached a \
             terminal cell unescaped, through the footer of \
             EnqueueScreen::render.",
            survivors.len()
        );

        // The escape must have acted; `display_identity` is the oracle.
        let expected = display_identity(hostile);
        assert!(
            hostile_text.contains(&expected),
            "the buffer carries no invisible-formatting character, but it does \
             not carry the expected escaped form {expected:?} either. That \
             combination means the hostile value was DROPPED rather than \
             escaped, and an absence assertion over a dropped value is vacuous. \
             Buffer excerpt: {:?}",
            hostile_text
                .lines()
                .find(|line| line.contains("Enqueue>"))
                .unwrap_or("<no footer line found>")
        );
    }

    /// The escaped hostile form is narrow enough that the name line needs no wrap at 200 columns.
    #[test]
    fn the_planned_phase_arrives_whole_in_the_roadmap_detail_pane() {
        let arrange = DETAIL_SUB_STATES
            .iter()
            .find(|(label, _)| *label == "RoadmapViz tab, cursor on the planned phase")
            .map(|(_, arrange)| *arrange)
            .expect("the planned-phase sub-state exists");
        for identity in [clean_identity(), hostile_identity()] {
            let mut ctx = probe_ctx(&identity);
            arrange(&identity, &mut ctx);
            let screen = super::super::detail::DetailScreen::new(identity.clone());
            let text = render_to_text(&screen, &ctx);
            let lines: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
            let title: Vec<char> = format!("┌ Phase {PROBE_PLANNED_PHASE_ID} ")
                .chars()
                .collect();
            let (top, left) = lines
                .iter()
                .enumerate()
                .find_map(|(y, l)| {
                    l.windows(title.len())
                        .position(|w| w == title.as_slice())
                        .map(|x| (y, x))
                })
                .unwrap_or_else(|| panic!("no planned-phase detail pane:\n{text}"));
            let pane: Vec<String> = lines[top + 1..]
                .iter()
                .take_while(|l| l.get(left) == Some(&'│'))
                .map(|l| l[left..].iter().collect())
                .collect();
            let shown = crate::text::render_for_terminal(&identity).to_string();
            assert!(
                pane[0].contains(&shown),
                "name line cut: {:?}\n{text}",
                pane[0]
            );
            assert!(
                pane.iter().skip(1).any(|l| l.contains(&shown)),
                "goal not drawn whole:\n{text}"
            );
            assert!(
                pane.iter().any(|l| l.contains("planned (not a GSD phase)")),
                "{text}"
            );
        }
    }
}
