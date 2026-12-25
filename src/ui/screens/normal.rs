use super::add_project::AddProjectScreen;
use super::create_project::CreateProjectScreen;
use super::delete_confirm::DeleteConfirmScreen;
use super::detail::DetailScreen;
use super::driver_run::MarkerClass;
use super::help::HelpScreen;
use super::text_prompt::edit_text;
use super::{AppContext, Screen, ScreenAction, SortMode};
use crate::app::{
    classify_status, format_workstream_display, project_status_category, DetailSubView,
    StatusCategory,
};
use crate::loader::LoadPhase;
use crate::state_reader::disk_status::DiskStatus;
use crate::state_reader::summary::ProjectSummary;
use crate::state_reader::{ProjectPresence, ProjectState};
use crate::ui::mouse::{ListRegion, MouseInput};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Cell as TableCell, Paragraph, Row, Table};
use ratatui::Frame;
use std::cell::{Cell, RefCell};

pub struct NormalScreen {
    pub searching: bool,
    /// The table's scroll offset, kept across frames (quick 260926-dyf, I-12):
    /// a fresh offset per frame would scroll a clicked row out from under the
    /// pointer.
    table_offset: Cell<usize>,
    /// The table's body rows as drawn in the last frame (no header), for the
    /// click hit test (D-04). `None` when no table was drawn.
    table_region: Cell<Option<ListRegion>>,
    /// The table's whole outer block as drawn in the last frame, for the wheel.
    table_area: Cell<Option<Rect>>,
    /// How many terminal rows each project's table row occupied in the last
    /// frame, in `filtered_aliases` order. A project with parallel workstreams
    /// draws one extra line per workstream, so the click hit test cannot assume
    /// one row per project.
    table_row_heights: RefCell<Vec<u16>>,
    /// Set by a single click that selected a row; a double-click runs Enter only
    /// while it is set (I-7).
    mouse_row_armed: bool,
}

impl Default for NormalScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl NormalScreen {
    pub fn new() -> Self {
        Self {
            searching: false,
            table_offset: Cell::new(0),
            table_region: Cell::new(None),
            table_area: Cell::new(None),
            table_row_heights: RefCell::new(Vec::new()),
            mouse_row_armed: false,
        }
    }
}

fn category_color(category: &StatusCategory) -> Color {
    match category {
        StatusCategory::Active => Color::Green,
        StatusCategory::Idle => Color::Yellow,
        StatusCategory::Blocked => Color::Red,
        StatusCategory::Complete => Color::DarkGray,
        StatusCategory::Unknown => Color::Magenta,
    }
}

fn status_color(status: &str) -> Color {
    category_color(&classify_status(status))
}

/// Return the DiskStatus one step below the given threshold.
///
/// "One step below" is the *declaration-order predecessor*, so this function has
/// to move whenever a variant is inserted into `DiskStatus`. `Executed` was
/// inserted between `Partial` and `Complete`, so `Complete`'s predecessor is now
/// `Executed` and not `Partial`. Leaving it at `Partial` would light the `V`
/// stage yellow for a partially-executed phase — claiming verification is next
/// up when execution has not finished — and leave it dark for the `Executed`
/// phase where verification genuinely IS the next step.
fn prev_status(threshold: DiskStatus) -> DiskStatus {
    match threshold {
        DiskStatus::Discussed => DiskStatus::Empty,
        DiskStatus::Researched => DiskStatus::Discussed,
        DiskStatus::Planned => DiskStatus::Researched,
        DiskStatus::Partial => DiskStatus::Planned,
        DiskStatus::Executed => DiskStatus::Partial,
        DiskStatus::Complete => DiskStatus::Executed,
        _ => DiskStatus::NoDirectory,
    }
}

// ── Dashboard badge glyphs (Phase 18 UI-SPEC `## Surface 6`, D-24) ─────────
//
// Every glyph is a fixed `&'static str` written as a `\u{…}` escape rather than
// a raw glyph in source (PATTERNS S7). Both properties are load-bearing:
//
// * `&'static str` is the *mechanism* enforcing "a badge is never derived from
//   file content". A HANDOFF body, an agent's prose summary, or any other byte
//   read off disk cannot be assigned to one of these, so it cannot reach a
//   dashboard row through the badge (D-13, D-24, T-18-32).
// * The escape form keeps the source readable in editors and diffs that render
//   these codepoints ambiguously, and makes the intended codepoint checkable by
//   eye against the UI-SPEC table.
//
// Each is one glyph plus one space — two terminal cells — and every glyph is a
// member of `crate::ui::glyphs::ALL`: East-Asian-Width Neutral, Narrow or
// Halfwidth, never emoji-capable, and 1 cell under both `unicode-width`
// measures (the rule and its rationale live in that module). That is what keeps
// the Alias column aligned at all three dashboard width tiers on any terminal
// and font. `badge_glyphs_are_width_stable` pins the membership.

/// Rank 1 — an agent is driving this repo *right now*. `⧫` U+29EB BLACK LOZENGE.
///
/// Shape-distinct from every other badge at a glance. `▲` (up triangle) was
/// rejected: it is the session `►` rotated, and two glyphs that differ only by
/// rotation fail the at-a-glance test that is this badge's whole purpose.
pub(super) const BADGE_DRIVEN: &str = "\u{29EB} ";

/// Rank 2 — this project is waiting on a human. `❢` U+2762 HEAVY EXCLAMATION MARK ORNAMENT.
///
/// An exclamation mark is the conventional "come look" mark and shares no
/// outline with the lozenge, the two pause bars, the clock or the pointer.
pub(super) const BADGE_NEEDS_HUMAN: &str = "\u{2762} ";

/// A launcher run of this project crashed: its run lock is free while the file says
/// it was running (30-03, D-12). `✗` BALLOT X, U+2717.
/// Dashboard rank 1: a false crash invites a relaunch over a live run, so only the
/// lock probe raises it (never a stale heartbeat, never an unknown probe).
pub(super) const BADGE_CRASHED: &str = "\u{2717} ";

/// A launcher run is live but its heartbeat is older than the file's own threshold
/// (30-03, D-12). `⬖` U+2B16 DIAMOND WITH LEFT HALF BLACK: filled = live, half = stale,
/// open = unknown, and shape-distinct from both.
pub(super) const BADGE_STALE: &str = "\u{2B16} ";

/// Whether a launcher run is alive could not be established: the lock probe failed
/// (30-03, D-12). `◊` U+25CA LOZENGE, the run list's own liveness-unknown glyph.
pub(super) const BADGE_UNKNOWN: &str = "\u{25CA} ";

/// Rank 3 — a non-empty HANDOFF. `ǁ` U+01C1 LATIN LETTER LATERAL CLICK, which draws as two bars. Shipped
/// in v1.4 as U+2016.
/// Was `⏸` U+23F8, which several terminals draw emoji-wide (2 cells) while
/// `unicode-width` reports 1 — see `badge_glyphs_are_width_stable`.
pub(super) const BADGE_PAUSED: &str = "\u{01C1} ";

/// Rank 4 — blocked on an external/async job, not stuck. `◷` clock face (WHITE
/// CIRCLE WITH UPPER RIGHT QUADRANT). Was `⏳` U+23F3, East-Asian-Width Wide.
/// Shipped in GSD 1.8.0.
pub(super) const BADGE_EXTERNAL_JOB: &str = "\u{25F7} ";

/// Rank 5 — an active Claude or Codex session in this project's directory. `►` U+25BA BLACK RIGHT-POINTING POINTER.
/// Shipped in v1.0 as U+25B6.
pub(super) const BADGE_SESSION: &str = "\u{25BA} ";

/// The single badge a dashboard alias cell leads with.
///
/// The glyph field is `&'static str` **by design, not by convenience** — see the
/// constants above. Widening it to `String` would silently remove the guarantee
/// that no file content can reach a dashboard row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliasBadge {
    pub glyph: &'static str,
    pub color: Color,
    pub modifier: Modifier,
}

/// The independent facts that select a badge, named rather than positional.
///
/// A positional `bool` parameter list is an ordering hazard at every call site
/// and in every test; a `Default`-able struct makes each fact self-labelling and
/// lets a test state one condition and mean it.
#[derive(Debug, Clone, Copy, Default)]
struct BadgeInputs {
    /// 18-04's `needs_human` predicate over evidence that exists today (D-14).
    needs_human: bool,
    /// `ProjectState::paused` — a non-empty HANDOFF that is not stale.
    is_paused: bool,
    /// `ProjectState::external_job_waiting`.
    external_job_waiting: bool,
    /// An active Claude or Codex session whose working dir is this project.
    has_session: bool,
    /// The class of this project's launcher-run marker (30-03, D-12), already gated
    /// on the experimental flag by [`row_badge`]. `None` before the project's first
    /// scan, with no launcher runs, or with the flag off.
    launcher: Option<MarkerClass>,
}

/// Select the single leading badge for a dashboard alias cell.
///
/// **Badge priority, highest first** (Phase 18 UI-SPEC `## Surface 6`, D-24;
/// extends the Phase 14 `### Badge Priority Rule`):
///
/// Launcher-run markers (Phase 30, D-12) are folded in; the shipped ranks keep
/// their relative order:
///
/// 1. a launcher run crashed — `BADGE_CRASHED`, Red + BOLD
/// 2. a launcher run parked — `BADGE_NEEDS_HUMAN`, Red + BOLD
/// 3. driven **and** live (a launcher run holding its lock with a fresh heartbeat)
///    — `BADGE_DRIVEN`, Magenta + BOLD
/// 4. needs a human (the paused / external-job predicate alone) — `BADGE_NEEDS_HUMAN`,
///    Red + BOLD
/// 5. a launcher run's heartbeat stale — `BADGE_STALE`, Yellow + BOLD
/// 6. a launcher run's liveness unknown — `BADGE_UNKNOWN`, Yellow
/// 7. paused — `BADGE_PAUSED`, Cyan
/// 8. external job waiting — `BADGE_EXTERNAL_JOB`, Yellow
/// 9. active Claude or Codex session — `BADGE_SESSION`, Green
/// 10. none of the above — no badge; the alias renders flush
///
/// **A crash outranks everything, and driven-and-live outranks the needs-a-human
/// flag, and the reason is the whole point of the ranks:** the user must never be unsure
/// whether something is driving their repo, nor whether a run died under them. The
/// last three keep their v1.0/v1.4/1.8.0 order beneath the rest.
///
/// **At most one badge ever renders**, and the single `Option` return is the
/// *mechanism* that enforces it, not a stylistic choice — badges never stack, so
/// the Alias column stays aligned at all three width tiers. Every glyph is a
/// fixed `&'static str`, which is the mechanism enforcing that no HANDOFF body
/// or agent prose can leak onto a dashboard row (D-13, D-24).
///
/// **No meaning is carried by colour alone.** Every badge is a glyph whose shape
/// differs from every other badge's shape, so the five ranks remain
/// distinguishable in a monochrome terminal or to a colour-blind reader. The two
/// new badges are additionally the only ones carrying `BOLD`, which lifts them
/// above the three shipped badges without needing a second cell. Magenta for
/// rank 1 because Cyan, Yellow and Green are taken by ranks 3–5, Red by rank 2,
/// DarkGray means inert and Blue means directory — Magenta is this codebase's
/// "this is not one of the ordinary states" colour, which an autonomous agent
/// driving the user's repo precisely is.
///
/// **Rank 3 is reachable but production-superseded, and that is intentional.**
/// `needs_human` (rank 2) counts `state.paused` among its four sources (D-14),
/// so a paused project on the live dashboard renders the red flag rather than
/// the cyan pause bars — the stronger "waiting on you" signal, which is what
/// OBS-02 asks for. The rank-3 arm stays because this function is pure over its
/// inputs: a caller passing a narrower predicate still gets the shipped v1.4
/// badge, and deleting the arm would make that impossible without noticing.
/// The external-job arm is superseded in the same way: `needs_human` counts a
/// waiting external job too, so the help's legend lists neither badge.
fn alias_badge(inputs: BadgeInputs) -> Option<AliasBadge> {
    let BadgeInputs {
        needs_human,
        is_paused,
        external_job_waiting,
        has_session,
        launcher,
    } = inputs;

    let bold = Modifier::BOLD;
    let plain = Modifier::empty();

    if launcher == Some(MarkerClass::Crashed) {
        // A launcher run died without a final status: its lock is free. The one
        // badge that outranks everything, because the user may be about to relaunch
        // or to trust a run that is not running.
        Some(AliasBadge {
            glyph: BADGE_CRASHED,
            color: Color::Red,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Parked) {
        // A launcher run stopped for a human, or is live with an item parked: the
        // shipped flag, from a new source.
        Some(AliasBadge {
            glyph: BADGE_NEEDS_HUMAN,
            color: Color::Red,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Driven) {
        // An agent is driving this repo right now; nothing below outranks that.
        Some(AliasBadge {
            glyph: BADGE_DRIVEN,
            color: Color::Magenta,
            modifier: bold,
        })
    } else if needs_human {
        // Waiting on the user, per 18-04's evidence predicate (D-14). Rank 4: the
        // legacy predicate alone, so a stale launcher project shows `⬖` below and
        // still sorts first (`needs_attention_for`).
        Some(AliasBadge {
            glyph: BADGE_NEEDS_HUMAN,
            color: Color::Red,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Stale) {
        // Alive by its lock, silent by its heartbeat. Never worded as a crash.
        Some(AliasBadge {
            glyph: BADGE_STALE,
            color: Color::Yellow,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Unknown) {
        // The lock probe failed: neither alive nor dead is claimed.
        Some(AliasBadge {
            glyph: BADGE_UNKNOWN,
            color: Color::Yellow,
            modifier: plain,
        })
    } else if is_paused {
        // Pause badge takes priority over the two lower indicators.
        Some(AliasBadge {
            glyph: BADGE_PAUSED,
            color: Color::Cyan,
            modifier: plain,
        })
    } else if external_job_waiting {
        // Hourglass: waiting on an async job, not stuck.
        Some(AliasBadge {
            glyph: BADGE_EXTERNAL_JOB,
            color: Color::Yellow,
            modifier: plain,
        })
    } else if has_session {
        Some(AliasBadge {
            glyph: BADGE_SESSION,
            color: Color::Green,
            modifier: plain,
        })
    } else {
        None
    }
}

/// The badge for one dashboard row, gathered from the context the row renders
/// from.
///
/// Separated from [`alias_badge`] so the production wiring — *which* state feeds
/// *which* input — is exercised by tests rather than living inline in a closure
/// inside `render_main`, where the only way to reach it is to render a frame.
///
/// Every input is a typed flag or a typed predicate. **No string read from disk
/// is inspected here**, so nothing an agent writes can decide what a badge says
/// (D-13). An unregistered alias, an alias with no parsed state, and an alias
/// that has never been driven all fall through to `None` without panicking.
pub(crate) fn row_badge(ctx: &AppContext, alias: &str) -> Option<AliasBadge> {
    let state = ctx.project_states.get(alias);

    let has_session = ctx
        .config
        .projects
        .get(alias)
        .map(|proj| {
            ctx.active_sessions
                .iter()
                .any(|s| s.working_dir == proj.path)
        })
        .unwrap_or(false);

    alias_badge(BadgeInputs {
        needs_human: ctx.needs_human_for(alias),
        // Root OR any workstream, matching the `needs_human` predicate above.
        is_paused: state
            .map(|s| s.paused || s.workstreams.iter().any(|ws| ws.state.paused))
            .unwrap_or(false),
        external_job_waiting: state
            .map(|s| {
                s.external_job_waiting
                    || s.workstreams.iter().any(|ws| ws.state.external_job_waiting)
            })
            .unwrap_or(false),
        has_session,
        // **The single gate for the whole driven surface on this screen**
        // (260917-fko D2): with the flag off no launcher marker reaches the badge,
        // whatever an earlier scan cached. That removes the driven badge, its
        // rank-1 slot in `alias_badge`, and therefore the attention-first sort's
        // driver-first ordering, without touching any consumer. Gating each
        // consumer instead is the version that gets half-applied.
        launcher: ctx
            .experimental
            .then(|| ctx.view_cache.get(alias))
            .flatten()
            .and_then(|cache| cache.launcher_marker)
            .and_then(|marker| marker.class),
    })
}

/// The status message when Tab finds no session for `alias`. The single
/// construction site of this text, shared by the dashboard and detail screens.
pub(super) fn no_active_session_status(alias: &str) -> String {
    format!("No active Claude or Codex session for {alias}")
}

/// The five stages of a phase, for the Status cell: a stage that is reached is a
/// capital, the next one a small letter, a later one a bullet. The text carries the
/// meaning and the color repeats it.
fn compact_pipeline(status: &DiskStatus) -> Line<'static> {
    let stages: [(&str, &str, DiskStatus); 5] = [
        ("D", "d", DiskStatus::Discussed),
        ("R", "r", DiskStatus::Researched),
        ("P", "p", DiskStatus::Planned),
        ("E", "e", DiskStatus::Partial),
        ("V", "v", DiskStatus::Complete),
    ];

    // The two-cell gap goes only *between* stages, so the cell aligns with sibling
    // Status values such as `executing` and `v1.0 Complete`. Each stage is its own
    // span, so it keeps its own color.
    let mut spans: Vec<Span> = Vec::with_capacity(stages.len() * 2 - 1);
    for (i, (reached, next, threshold)) in stages.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("  "));
        }
        let (text, color) = if *status >= threshold {
            (reached, Color::Green)
        } else if *status == prev_status(threshold) {
            (next, Color::Yellow)
        } else {
            (crate::ui::glyphs::BULLET_OPERATOR, Color::DarkGray)
        };
        spans.push(Span::styled(text, Style::default().fg(color)));
    }

    Line::from(spans)
}

/// The exact number of terminal cells `compact_pipeline` produces:
/// five one-cell stages plus four two-cell inter-stage gaps
/// (`D  R  P  E  V`). The Status column must never be allocated fewer
/// cells than this, or the trailing `V` is clipped and a fully-verified
/// project renders identically to a mid-pipeline one (UIFIX-02 / CR-01).
const STATUS_COLUMN_MIN_CELLS: u16 = 13;

/// The `You` column's fixed width in cells (36 D-05): wide enough for the widest
/// normal form, `decide 99 \u{b7} fix 99 ph`.
const YOU_COLUMN_CELLS: u16 = 21;

/// Resolve the dashboard's header cells and column constraints for a terminal width.
///
/// Single source of truth for the three width tiers, so the render-level tests
/// cannot drift from what `render_main` actually lays out.
///
/// `terminal_width` is the **outer** area width (borders included), which is what
/// selects the tier — but the returned constraints are resolved by `Table` against
/// the block's **inner** width, two cells narrower. That two-cell gap is exactly why
/// a percentage-based Status column clipped at width 80; the `Constraint::Min` floor
/// below is immune to it.
///
/// The `<60` tier is deliberately left on percentages (decision GD-02): its
/// `Percentage(30)` already yields 13+ cells from width 44 upward, and adding a floor
/// there would starve the Alias column at very narrow widths.
fn dashboard_columns(terminal_width: u16) -> (Vec<&'static str>, Vec<Constraint>) {
    if terminal_width >= 100 {
        // The `You` column (OWN-16). Status keeps its 13-cell floor and index 2.
        (
            vec!["Alias", "Phase", "Status", "You", "Progress", "Backlog"],
            vec![
                Constraint::Percentage(20),
                Constraint::Percentage(26),
                Constraint::Min(STATUS_COLUMN_MIN_CELLS),
                Constraint::Length(YOU_COLUMN_CELLS),
                Constraint::Percentage(12),
                Constraint::Percentage(9),
            ],
        )
    } else if terminal_width >= 80 {
        (
            vec!["Alias", "Phase", "Status", "Progress", "Backlog"],
            vec![
                Constraint::Percentage(25),
                Constraint::Percentage(30),
                Constraint::Min(STATUS_COLUMN_MIN_CELLS),
                Constraint::Percentage(15),
                Constraint::Percentage(15),
            ],
        )
    } else if terminal_width >= 60 {
        (
            vec!["Alias", "Phase", "Status", "Progress"],
            vec![
                Constraint::Percentage(30),
                Constraint::Percentage(35),
                Constraint::Min(STATUS_COLUMN_MIN_CELLS),
                Constraint::Percentage(15),
            ],
        )
    } else {
        (
            vec!["Alias", "Phase", "Status"],
            vec![
                Constraint::Percentage(35),
                Constraint::Percentage(35),
                Constraint::Percentage(30),
            ],
        )
    }
}

/// The Status column's rendered width, in cells, for a terminal width (D-C14).
///
/// Re-runs the layout `Table` itself runs — `Layout::horizontal` over
/// [`dashboard_columns`]' constraints, `Flex::Start`, one cell of column
/// spacing — so the answer comes from the same single source of truth the
/// render uses and never from a literal. The area is the block's inner width
/// (`terminal_width` minus the two border cells) minus the two-cell `"> "`
/// highlight symbol `Table` reserves while a row is selected. With no row
/// selected ratatui reserves no highlight column, the real column is two cells
/// wider, and this answer under-estimates — which is the safe direction for a
/// fit check.
///
/// Saturates at 0 for a terminal too narrow to hold the column at all.
fn status_column_cells(terminal_width: u16) -> u16 {
    let (_, widths) = dashboard_columns(terminal_width);
    let highlight =
        u16::try_from(Line::from(DASHBOARD_HIGHLIGHT_SYMBOL).width()).unwrap_or(u16::MAX);
    let inner = terminal_width.saturating_sub(2).saturating_sub(highlight);
    Layout::horizontal(widths)
        .flex(Flex::Start)
        .spacing(1)
        .split(Rect::new(0, 0, inner, 1))
        .get(DASHBOARD_STATUS_COLUMN)
        .map_or(0, |r| r.width)
}

/// The Status column's index in every [`dashboard_columns`] tier.
const DASHBOARD_STATUS_COLUMN: usize = 2;

/// The selected-row marker [`dashboard_table`] draws, and whose width
/// [`status_column_cells`] subtracts — one constant so the two cannot drift.
const DASHBOARD_HIGHLIGHT_SYMBOL: &str = "> ";

/// The running-agents summary for a Status cell `cells` wide (D-C14): the
/// first — widest — of [`AgentView::summary_forms`] whose display width fits,
/// so the cell always holds a whole ladder form and is never clipped
/// mid-segment. `None` when the view has no forms or none fits, and the cell
/// then renders exactly as it would without the view.
///
/// Widths are display cells from `Line::width`, never `str::len`: the `∙`
/// separator (U+2219) is three bytes and one cell.
///
/// Cyan while agents run or work waits to be merged; yellow for every form that names
/// stalled agents, with or without a suffix, which only a view with nothing running
/// does. The meaning is carried by the text (`13run`, `2 stalled`), never by the color alone.
///
/// [`AgentView::summary_forms`]: crate::agents::waves::AgentView::summary_forms
fn agent_summary_line(view: &crate::agents::waves::AgentView, cells: u16) -> Option<Line<'static>> {
    let form = view
        .summary_forms()
        .into_iter()
        .find(|form| Line::from(form.as_str()).width() <= usize::from(cells))?;
    let color = if form.contains("stalled") {
        Color::Yellow
    } else {
        Color::Cyan
    };
    Some(Line::from(Span::styled(form, Style::default().fg(color))))
}

/// The most lines one project's row grows by for its parallel workstreams.
///
/// A project can hold any number of workstreams and the table is a fixed-height
/// window; past this the last line becomes `ws +N more` instead of the rows
/// pushing every other project off the screen.
const MAX_WORKSTREAM_LINES: usize = 4;

/// How many workstream lines a project's row carries: one per workstream, up to
/// [`MAX_WORKSTREAM_LINES`].
///
/// The ONE count both the row's height and its cells are derived from, so a row
/// can never be taller or shorter than the lines it draws.
fn workstream_line_count(state: Option<&ProjectState>) -> usize {
    state.map_or(0, |s| s.workstreams.len().min(MAX_WORKSTREAM_LINES))
}

/// A project row's height in terminal rows: its own line plus its workstream
/// lines. `1` for every project without workstreams, which is what every row
/// was before they were drawn.
fn row_height(workstream_lines: usize) -> u16 {
    u16::try_from(1 + workstream_lines).unwrap_or(u16::MAX)
}

/// The lines drawn under a project's own, as `(Phase cell, Status cell)` pairs —
/// one per workstream, or `ws +N more` for the tail past
/// [`MAX_WORKSTREAM_LINES`].
///
/// The Phase cell reads `ws v0.14 P26: Push-to-Talk Voice`
/// ([`format_workstream_display`]), tinted by the workstream's own status. The
/// Status cell is the same D-R-P-E-V pipeline the project's row draws, for the
/// workstream's focus phase, so a parallel milestone reads in the vocabulary the
/// dashboard already teaches; a workstream with no phase to describe falls back
/// to its status text. Both are third-party text and go through
/// `render_for_terminal`.
fn workstream_lines(
    state: &ProjectState,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<(Line<'static>, Line<'static>)> {
    let total = state.workstreams.len();
    let shown = workstream_line_count(Some(state));
    // Past the cap, the last slot is the overflow line, so one fewer workstream
    // is listed and the line counts everything it replaced.
    let (listed, hidden) = if total > shown {
        (shown - 1, total - (shown - 1))
    } else {
        (shown, 0)
    };

    let mut lines: Vec<(Line<'static>, Line<'static>)> = state
        .workstreams
        .iter()
        .take(listed)
        .map(|ws| {
            let color = status_color(&ws.state.status);
            let phase_line = Line::from(Span::styled(
                crate::text::render_for_terminal(&format_workstream_display(ws, now)),
                Style::default().fg(color),
            ));
            let status_line = match ws.focus_inference(now) {
                Some(inference) => compact_pipeline(&inference.status),
                None => Line::from(Span::styled(
                    crate::text::render_for_terminal(&ws.state.status),
                    Style::default().fg(color),
                )),
            };
            (phase_line, status_line)
        })
        .collect();
    if hidden > 0 {
        lines.push((
            Line::from(Span::styled(
                format!("ws +{hidden} more"),
                Style::default().fg(Color::Magenta),
            )),
            Line::default(),
        ));
    }
    lines
}

/// The project index under (`column`, `row`) when rows differ in height.
///
/// [`ListRegion::row_at`] assumes one terminal row per item, which stopped
/// being true the moment a project could draw a line per workstream: every
/// click below such a project would have selected the project above the one
/// under the pointer. `heights` is [`NormalScreen::table_row_heights`], in
/// `filtered_aliases` order; the walk starts at the region's scroll offset and
/// stops at the last item, so the blank area under the table hits nothing.
fn dashboard_row_at(region: ListRegion, heights: &[u16], column: u16, row: u16) -> Option<usize> {
    if !region
        .rect
        .contains(ratatui::layout::Position::new(column, row))
    {
        return None;
    }
    let mut top = region.rect.y;
    for (index, height) in heights
        .iter()
        .enumerate()
        .skip(region.offset)
        .take(region.len.saturating_sub(region.offset))
    {
        let bottom = top.saturating_add(*height);
        if row < bottom {
            return Some(index);
        }
        top = bottom;
    }
    None
}

/// Build the dashboard `Table` for a terminal width from already-built rows.
///
/// Pairs with [`dashboard_columns`] so the header cells and the constraint vector
/// can never disagree. `terminal_width` is the outer area width — see
/// [`dashboard_columns`] for why.
fn dashboard_table<'a>(rows: Vec<Row<'a>>, terminal_width: u16) -> Table<'a> {
    let (header_cells, widths) = dashboard_columns(terminal_width);

    let header = Row::new(header_cells)
        .style(Style::default().add_modifier(Modifier::BOLD))
        .bottom_margin(0);

    Table::new(rows, widths)
        .header(header)
        .row_highlight_style(Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED))
        .highlight_symbol(DASHBOARD_HIGHLIGHT_SYMBOL)
}

crate::ui::screens::adjudicate_screen!(
    NormalScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "The dashboard. Draws every registered key in the name column together \
     with the phase, status and milestone parsed from each project's \
     `.planning/`, echoes the filter text in its search footer, and — the \
     surface no row named until 21-25 — draws `ctx.status_message` in its \
     STATUS FOOTER, or `ctx.error_message` in its place, wrapped, through \
     `super::error_footer`. The status message is built by six `status_message = Some(..)` \
     sites in `src/app.rs`; four of them interpolate a registry key or a run \
     id into a sentence this build wrote (`Auto-registered: {alias}`, \
     `Created project \"{alias}\"`, `Driving {alias} — run {run_id}`, \
     `Stopping {alias} — run {run_id}`), one is a literal, and the sixth \
     forwards whatever any screen handed to `ScreenAction::SetStatusMessage` \
     — so the producer set is not closed. **THE ESCAPE FOR THIS SURFACE \
     LIVES AT THE RENDER SITE, NOT AT THE PRODUCER**, and a reader who \
     assumes round 9's producer rule holds everywhere will look for it in \
     the wrong file: the trust boundary runs through the middle of a \
     `format!`, so there is no field a carrier could type. The argument, its \
     residual and what would remove it are written at \
     `src/ui/screens/normal.rs`'s status branch. `row_badge`'s lookup keys \
     off the RAW alias while the cell beside it goes through \
     `render_for_terminal` — the worked example of the split. Fixture states: the dashboard, the dashboard with \
     a status message, the dashboard with an error, the dashboard with the filter \
     footer active, and the \
     dashboard with owner work (a hostile digest behind the hostile alias).",
);

/// The summary row appears from this width (D-10).
const SUMMARY_MIN_WIDTH: u16 = 100;
/// The summary row appears from this height (D-10).
const SUMMARY_MIN_HEIGHT: u16 = 12;

/// Draw the `You:` summary row: the fleet totals of the visible rows on the
/// left, `[i] inbox` right-aligned (D-10, D-11). Reads only in-memory digests.
fn render_owner_summary(frame: &mut Frame, area: Rect, ctx: &AppContext) {
    use super::owner::{owner_totals, summary_left_line, summary_right_spans, INBOX_HINT_CELLS};
    let parts =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(INBOX_HINT_CELLS)]).split(area);
    let totals = owner_totals(ctx.summary_owner_rows());
    frame.render_widget(
        Paragraph::new(summary_left_line(&totals, parts[0].width.saturating_sub(2))),
        parts[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(summary_right_spans())).alignment(Alignment::Right),
        parts[1],
    );
}

impl Screen for NormalScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        if self.searching {
            return self.handle_search_key(code, modifiers, ctx);
        }
        // No action here has a chord, so Ctrl+D is not `d`.
        if matches!(code, KeyCode::Char(_)) && !super::owner_actions::is_plain_action_key(modifiers)
        {
            return ScreenAction::None;
        }

        match code {
            KeyCode::Char('q') => ScreenAction::Quit,
            KeyCode::Char('j') | KeyCode::Down => {
                move_selection_down(ctx);
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                move_selection_up(ctx);
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Char('a') => {
                ctx.input_buffer.clear();
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(AddProjectScreen::new_alias()))
            }
            KeyCode::Char('c') => {
                ctx.input_buffer.clear();
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(CreateProjectScreen::new_name()))
            }
            KeyCode::Char('d') => {
                if let Some(alias) = ctx.selected_alias() {
                    ctx.needs_redraw = true;
                    ScreenAction::Push(Box::new(DeleteConfirmScreen::new(alias)))
                } else {
                    ScreenAction::None
                }
            }
            // ── The dashboard sort toggle (D-25, OBS-07) ──────────────────
            //
            // One key, one indicator, no new screen. `s` is free on this
            // screen: the match above claims `q`, `j`, `k`, `a`, `c`, `d`,
            // `b`, `M`, `/`, `?`, `i`, `Tab`, `Enter`, `Up` and `Down`, and the
            // search sub-mode is entered by `/` and handled separately. (`b`
            // is bound below, beside `Enter`.) The dashboard's `r`, `x` and `o`
            // were the legacy driver start, stop and opt-in keys; Phase 31
            // (D-03) retired them, and the Driver tab keeps `o` and `x`.
            //
            // **Alphabetical stays the default and that is load-bearing.** A
            // dashboard whose row order changes under the cursor while a run
            // progresses is a usability regression a demo will not catch, so
            // the alternative ordering is opt-in, announced in the status
            // message, and shown first in the footer for as long as it is on.
            //
            // The recompute is what applies the new order, and it is also what
            // re-pins the selection to the previously selected **alias** — so
            // toggling the sort does not move the cursor to a different
            // project (`AppContext::pin_selection_to_alias`, 18-04).
            KeyCode::Char('s') => {
                ctx.sort_mode = match ctx.sort_mode {
                    SortMode::Alphabetical => SortMode::AttentionFirst,
                    SortMode::AttentionFirst => SortMode::Alphabetical,
                };
                ctx.recompute_filtered_aliases();
                let msg = match ctx.sort_mode {
                    SortMode::AttentionFirst => "Sort: attention first",
                    SortMode::Alphabetical => "Sort: alphabetical",
                };
                ctx.status_message = Some((msg.to_string(), std::time::Instant::now()));
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            // The Owner inbox (37-03, D-01). `i` resets the inbox's view state so
            // every visit starts on the first row, and pushes the screen; `Esc`
            // and `q` pop back here with the selection, sort and filter as they
            // were. No status message: the 36 interim message is gone.
            KeyCode::Char('i') => {
                ctx.inbox_view = Default::default();
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(super::inbox::InboxScreen::new()))
            }
            // Mouse capture toggle (quick 260926-dyf, D-06 / I-2). Runtime
            // only; App flips the desired state and says so. Free: nothing in
            // src/ bound `M` before this.
            KeyCode::Char('M') => ScreenAction::ToggleMouseCapture,
            KeyCode::Enter => {
                if let Some(alias) = ctx.selected_alias() {
                    ctx.detail_scroll_offset = 0;
                    ctx.needs_redraw = true;
                    ScreenAction::Push(Box::new(DetailScreen::new(alias)))
                } else {
                    ScreenAction::None
                }
            }
            // ── Straight to the backlog (260916-vqz) ──────────────────────
            //
            // Placed beside `Enter` because it is a SECOND WAY TO OPEN THE SAME
            // SCREEN, not a fourth driver key: the only difference is which tab
            // the screen arrives on. The dashboard already shows a per-project
            // backlog count in its Backlog column, so one-key access to the
            // items behind that number belongs where the number is.
            //
            // Collision check, performed before this was written: this match
            // claims `q`, `j`, `k`, `a`, `c`, `d`, `r`, `x`, `o`, `s`, `M`,
            // `/`, `?`, `Tab`, `Enter`, `Up` and `Down`, and the search sub-mode is
            // entered by `/` and short-circuits at the top of this handler, so
            // a `b` typed into the filter never reaches here. `b` was free.
            //
            // The binding is DASHBOARD-SCOPED: `b` on the detail screen is that
            // screen's own business and this arm cannot claim it.
            //
            // Landing here makes Backlog that project's sub-view from now on, so
            // a later `Enter` returns to Backlog. That stickiness is not special
            // to this key — `switch_to_tab` records the tab for every switch in
            // the app — and it is what the todo asked for: land on Backlog
            // "instead of whatever tab was last active".
            KeyCode::Char('b') => {
                if let Some(alias) = ctx.selected_alias() {
                    ctx.detail_scroll_offset = 0;
                    ctx.needs_redraw = true;
                    ScreenAction::Push(Box::new(DetailScreen::opened_on(
                        alias,
                        DetailSubView::Backlog,
                        ctx,
                    )))
                } else {
                    ScreenAction::None
                }
            }
            KeyCode::Char('/') => {
                self.searching = true;
                ctx.input_buffer.clear();
                ctx.filter_text.clear();
                ctx.recompute_filtered_aliases();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            // A filter that was kept with Enter.
            KeyCode::Esc if !ctx.filter_text.is_empty() => {
                ctx.filter_text.clear();
                ctx.recompute_filtered_aliases();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Char('G') => {
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(super::preferences::PreferencesScreen::new()))
            }
            KeyCode::Char('?') => {
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(HelpScreen::new()))
            }
            KeyCode::Tab => {
                let alias = match ctx.selected_alias() {
                    Some(a) => a,
                    None => return ScreenAction::None,
                };
                let project_path = ctx.config.projects.get(&alias).map(|p| p.path.clone());
                let session = project_path.and_then(|path| {
                    ctx.active_sessions
                        .iter()
                        .find(|s| s.working_dir == path)
                        .cloned()
                });
                super::session_open::focus_session(ctx, session, &alias)
            }
            _ => ScreenAction::None,
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        // Regions are re-recorded every frame; a frame that draws no table
        // (too small, empty state) leaves nothing clickable (D-04).
        self.table_region.set(None);
        self.table_area.set(None);
        self.table_row_heights.borrow_mut().clear();
        // Minimum terminal size guard
        if area.width < 40 || area.height < 8 {
            let msg = Paragraph::new("Terminal too small. Resize to at least 40x8.")
                .alignment(Alignment::Center);
            frame.render_widget(msg, area);
            return;
        }

        // Split into main area and footer. From 100 columns and 12 rows a
        // one-row `You:` summary sits between them (D-10); narrower or shorter
        // frames keep the two-part split and render as before.
        let footer = if self.shows_error() {
            super::footer_rows(ctx, area)
        } else {
            1
        };
        if area.width >= SUMMARY_MIN_WIDTH && area.height >= SUMMARY_MIN_HEIGHT {
            let chunks = Layout::vertical([
                Constraint::Min(0),
                Constraint::Length(1),
                Constraint::Length(footer),
            ])
            .split(area);
            self.render_main(frame, chunks[0], ctx);
            render_owner_summary(frame, chunks[1], ctx);
            self.render_footer(frame, chunks[2], ctx);
        } else {
            let chunks =
                Layout::vertical([Constraint::Min(0), Constraint::Length(footer)]).split(area);
            self.render_main(frame, chunks[0], ctx);
            self.render_footer(frame, chunks[1], ctx);
        }
    }

    fn captures_text(&self, _ctx: &AppContext) -> bool {
        self.searching
    }

    /// Not while the search is being typed: its footer stays.
    fn shows_error(&self) -> bool {
        !self.searching
    }

    fn name(&self) -> &str {
        "normal"
    }

    /// Click selects a row, a double-click opens the row the first click
    /// selected (the Enter path), the wheel steps the selection and clamps at
    /// both ends (quick 260926-dyf: D-01, D-02, D-03, I-7, I-11). Everything is
    /// ignored while the `/` search is being typed (I-13).
    fn handle_mouse(&mut self, input: MouseInput, ctx: &mut AppContext) -> ScreenAction {
        if self.searching {
            return ScreenAction::None;
        }
        match input {
            MouseInput::Click { double: true, .. } if self.mouse_row_armed => {
                self.mouse_row_armed = false;
                self.handle_key(KeyCode::Enter, KeyModifiers::NONE, ctx)
            }
            MouseInput::Click { column, row, .. } => {
                let hit = self.table_region.get().and_then(|r| {
                    dashboard_row_at(r, &self.table_row_heights.borrow(), column, row)
                });
                match hit {
                    Some(index) => {
                        ctx.table_state.select(Some(index));
                        self.mouse_row_armed = true;
                        ctx.needs_redraw = true;
                    }
                    None => self.mouse_row_armed = false,
                }
                ScreenAction::None
            }
            MouseInput::Wheel { column, row, down } => {
                self.mouse_row_armed = false;
                let over_table = self
                    .table_area
                    .get()
                    .is_some_and(|a| a.contains(ratatui::layout::Position::new(column, row)));
                if over_table {
                    step_selection_clamped(ctx, down);
                    ctx.needs_redraw = true;
                }
                ScreenAction::None
            }
        }
    }
}

impl NormalScreen {
    fn handle_search_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        if edit_text(&mut ctx.filter_text, code, modifiers, |_, _| true) {
            ctx.recompute_filtered_aliases();
            if !ctx.filtered_aliases.is_empty() {
                ctx.table_state.select(Some(0));
            } else {
                ctx.table_state.select(None);
            }
            ctx.needs_redraw = true;
            return ScreenAction::None;
        }
        match code {
            KeyCode::Esc => {
                self.searching = false;
                ctx.filter_text.clear();
                // Keeps the cursor on the selected project.
                ctx.recompute_filtered_aliases();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Enter => {
                // Confirm filter and return to normal mode (filter stays active)
                self.searching = false;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn render_main(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        const TITLE: &str = " GSD Manager ";
        let mut outer_block = Block::default().borders(Borders::ALL).title(TITLE);
        // Quick 260926-j0a (inferred I-8): warn on the outer border ONLY when
        // some project's effective gsd-core is newer than the synced version.
        // An in-memory scan of already-parsed state, no I/O; with no Newer
        // install nothing is drawn and the dashboard is byte-identical.
        if let Some(newest) = crate::state_reader::gsd_install::newest_newer_than_synced(
            ctx.project_states.values().map(|state| &state.gsd_install),
        ) {
            let room = usize::from(area.width).saturating_sub(Line::from(TITLE).width() + 3);
            if room >= 8 {
                let label = format!(
                    " GSD {newest} newer than synced {} ",
                    crate::state_reader::config_json::GSD_CORE_SYNCED_TREE_VERSION
                );
                let text = super::detail::fit_cells(
                    crate::text::render_for_terminal(&label).as_ref(),
                    room,
                );
                outer_block = outer_block.title_top(
                    Line::from(Span::styled(text, Style::default().fg(Color::Yellow)))
                        .right_aligned(),
                );
            }
        }

        if ctx.config.projects.is_empty() && !self.searching {
            // Empty state
            let inner = outer_block.inner(area);
            frame.render_widget(outer_block, area);

            let empty_text = vec![
                Line::from(Span::styled(
                    "No projects registered",
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from("Press [a] to add your first GSD project"),
            ];

            let paragraph = Paragraph::new(empty_text).alignment(Alignment::Center);

            let y_offset = if inner.height > 3 {
                (inner.height - 3) / 2
            } else {
                0
            };
            let centered_area = Rect {
                x: inner.x,
                y: inner.y + y_offset,
                width: inner.width,
                height: 3.min(inner.height),
            };

            frame.render_widget(paragraph, centered_area);
        } else {
            // Project table
            let inner = outer_block.inner(area);
            frame.render_widget(outer_block, area);

            let terminal_width = area.width;
            // Measured once per frame, from the same layout the table runs.
            let status_cells = status_column_cells(terminal_width);

            // One clock reading per frame: every workstream's claim is judged
            // live or expired against the same instant.
            let now = chrono::Utc::now();

            let rows: Vec<Row> = ctx
                .filtered_aliases
                .iter()
                .map(|alias| {
                    let state = ctx.project_states.get(alias);

                    // No state is not an unknown state (quick 261222-ih3, D-04): the
                    // cells it would fill say the project is still loading, and a
                    // project that failed to load leaves them blank beside its
                    // `load failed`. The early summary fills Phase and Status with
                    // what the full state will say too.
                    let load = ctx.load_phase(alias);
                    let summary = ctx.summary(alias);
                    let texts = ctx.row_texts(alias);
                    let missing = match load {
                        LoadPhase::Loading => {
                            Span::styled(PENDING_GLYPH, Style::default().fg(Color::DarkGray))
                        }
                        LoadPhase::Failed | LoadPhase::Settled => Span::raw(""),
                    };

                    let status_str = if texts.status.is_empty() {
                        "unknown".to_string()
                    } else {
                        texts.status
                    };

                    // Every cell below carries values parsed out of the
                    // project's `.planning/` — third-party text under SAFE-07 —
                    // so each is escaped on the way to a cell while the raw
                    // value keeps serving the lookups and comparisons around it
                    // (the row colour below is the clearest case: it classifies
                    // the RAW parsed status, never the ESCAPED display text).
                    //
                    // **Both classes, through the ONE composition (WR-05).**
                    // These cells used to call `crate::text::display_identity`
                    // alone, which answers only the invisible-formatting
                    // question (`Cf` ∪ `Default_Ignorable`) and says nothing
                    // about `ESC` / C0 / `DEL`. A `.planning/` file can carry a
                    // raw `ESC` exactly as easily as a `U+202E`, so this file
                    // no longer decides which halves apply — it inherits
                    // `crate::text::render_for_terminal`'s resolution, the same
                    // way `detail.rs`, `main.rs`'s CLI echoes and
                    // `LegacyRegistryKey`'s display already do. The census in
                    // `crate::ui::tests` is what keeps that true of the tree.
                    let phase_cell: Span = match &texts.phase {
                        Some(label) => Span::raw(crate::text::render_for_terminal(label)),
                        None => missing.clone(),
                    };

                    // Parallel workstreams (GSD 1.8.0): one extra line each,
                    // under the project's own, in the Phase and Status cells —
                    // see `workstream_lines`. This used to be a `[N ws]` count
                    // appended to the phase label itself, which a long label
                    // clipped off the screen.
                    let ws_lines = state.map(|s| workstream_lines(s, now)).unwrap_or_default();
                    let ws_height = ws_lines.len();
                    let (ws_phase_lines, ws_status_lines): (Vec<Line>, Vec<Line>) =
                        ws_lines.into_iter().unzip();
                    let phase_line: Text = Text::from(
                        std::iter::once(Line::from(phase_cell))
                            .chain(ws_phase_lines)
                            .collect::<Vec<_>>(),
                    );

                    // The one phase-count definition the Roadmap header also
                    // uses (quick 260926-16t), not the `## Progress` table.
                    let progress_cell = match state {
                        Some(s) => {
                            let progress = s.phase_progress();
                            Span::raw(format!("{}/{} phases", progress.done, progress.total))
                        }
                        None => missing.clone(),
                    };

                    let backlog_cell = match state {
                        Some(s) if s.backlog_count > 0 => Span::raw(s.backlog_count.to_string()),
                        Some(_) => Span::raw("-"),
                        None => missing.clone(),
                    };

                    // A registered project that is no longer a working GSD
                    // project on disk is red whatever its (default) status
                    // says. Presence was decided at parse time; never stat here.
                    //
                    // Otherwise the colour is the project's AGGREGATE status
                    // across the root and every workstream (most-attention /
                    // most-active wins), so a project whose root says
                    // `phase_complete` while a workstream is `executing` is not
                    // painted as finished. Without a state a failed load is red, a
                    // summary has its own status's color, and nothing yet is dim.
                    let row_color = match state {
                        Some(s) if s.presence != ProjectPresence::Present => Color::Red,
                        Some(s) => category_color(&project_status_category(s)),
                        None if load == LoadPhase::Failed => Color::Red,
                        None => match summary {
                            Some(s) if s.presence != ProjectPresence::Present => Color::Red,
                            Some(s) => status_color(&s.status),
                            None => Color::DarkGray,
                        },
                    };

                    // Build status cell: milestone complete, pipeline, or expanded
                    // Deliberately the bookkeeping, not `phase_progress()`:
                    // "Milestone Complete" is GSD's own closing statement, not a count.
                    let is_milestone_complete = match state {
                        Some(s) => s.completed_phases >= s.total_phases && s.total_phases > 0,
                        None => {
                            load != LoadPhase::Failed
                                && summary.is_some_and(ProjectSummary::milestone_complete)
                        }
                    };
                    let milestone = state
                        .map(|s| &s.milestone)
                        .or(summary.map(|s| &s.milestone))
                        .filter(|milestone| !milestone.is_empty());

                    // While a project has agents to report, the running-agents
                    // summary wins the Status cell (D-C14) — no new column, no
                    // badge change. Otherwise, including a view with no form
                    // that fits, the expression below runs exactly as before.
                    let agent_summary = ctx
                        .agent_views
                        .get(alias)
                        .and_then(|view| agent_summary_line(view, status_cells));
                    let status_cell: Line = if let Some(summary) = agent_summary {
                        summary
                    } else if is_milestone_complete {
                        // D-03: Show milestone name for completed milestones
                        let milestone_text = match milestone {
                            Some(milestone) => {
                                format!("{} Complete", crate::text::render_for_terminal(milestone))
                            }
                            None => "Complete".to_string(),
                        };
                        Line::from(Span::styled(
                            milestone_text,
                            Style::default().fg(Color::DarkGray),
                        ))
                    } else {
                        // The stages of the phase the label names. A phase the
                        // roadmap does not know has none, so the first unfinished
                        // phase on disk stands in.
                        match state.and_then(|s| {
                            s.disk_status_for(&s.active_phase_id())
                                .or(s.current_phase_status.as_ref())
                        }) {
                            Some(inference) => compact_pipeline(&inference.status),
                            None => Line::from(Span::styled(
                                crate::text::render_for_terminal(&status_str),
                                Style::default().fg(row_color),
                            )),
                        }
                    };

                    // Badge priority (D-24): driven-and-live > needs-human >
                    // pause > external-job-waiting > session. At most one.
                    //
                    // **The worked example of the identity split (CR-01).**
                    // `row_badge(ctx, alias)` is handed the RAW key, because it
                    // is a LOOKUP — it indexes `view_cache` and `project_states`
                    // by that exact string, and an escaped key would miss both. The cell rendered beside the
                    // badge is what a HUMAN READS, so it carries the escaped
                    // form. Same value, two questions, and the answer differs.
                    let alias_read = crate::text::render_for_terminal(alias);
                    let alias_cell: Line = match row_badge(ctx, alias) {
                        Some(badge) => Line::from(vec![
                            Span::styled(
                                badge.glyph,
                                Style::default()
                                    .fg(badge.color)
                                    .add_modifier(badge.modifier),
                            ),
                            Span::raw(alias_read),
                        ]),
                        // `Span::raw` rather than `Line::from(alias_read)`:
                        // `Rendered` converts into `Cow<'static, str>`, which is
                        // what `Span` takes, and `text.rs` deliberately does not
                        // implement `Into<Line>` (that would put ratatui under
                        // the module every identity seam consults). No
                        // `.to_string()` is added at this site.
                        None => Line::from(Span::raw(alias_read)),
                    };

                    // The project's own status line, then one per workstream. A
                    // single-line project builds a one-line `Text` and a
                    // height-1 row, exactly what it drew before.
                    let status_text: Text = Text::from(
                        std::iter::once(status_cell)
                            .chain(ws_status_lines)
                            .collect::<Vec<_>>(),
                    );

                    let cells: Vec<TableCell> = if terminal_width >= 100 {
                        // Built from the digest map only: no read, no parse here.
                        let you_cell = match ctx.owner_digest(alias) {
                            None if state.is_none() => Line::from(missing),
                            digest => super::owner::you_cell_line(
                                digest.map(super::owner::owner_numbers).as_ref(),
                                YOU_COLUMN_CELLS,
                            ),
                        };
                        vec![
                            TableCell::from(alias_cell),
                            TableCell::from(phase_line),
                            TableCell::from(status_text),
                            TableCell::from(you_cell),
                            TableCell::from(Line::from(progress_cell)),
                            TableCell::from(Line::from(backlog_cell)),
                        ]
                    } else if terminal_width >= 80 {
                        vec![
                            TableCell::from(alias_cell),
                            TableCell::from(phase_line),
                            TableCell::from(status_text),
                            TableCell::from(Line::from(progress_cell)),
                            TableCell::from(Line::from(backlog_cell)),
                        ]
                    } else if terminal_width >= 60 {
                        vec![
                            TableCell::from(alias_cell),
                            TableCell::from(phase_line),
                            TableCell::from(status_text),
                            TableCell::from(Line::from(progress_cell)),
                        ]
                    } else {
                        vec![
                            TableCell::from(alias_cell),
                            TableCell::from(phase_line),
                            TableCell::from(status_text),
                        ]
                    };

                    Row::new(cells)
                        .height(row_height(ws_height))
                        .style(Style::default().fg(row_color))
                })
                .collect();

            // The heights the table just drew, for the click hit test: with
            // workstream lines a project is no longer always one terminal row.
            *self.table_row_heights.borrow_mut() = ctx
                .filtered_aliases
                .iter()
                .map(|alias| row_height(workstream_line_count(ctx.project_states.get(alias))))
                .collect();

            let table = dashboard_table(rows, terminal_width);

            // A copy of the selection, seeded with the offset the previous frame
            // left, so a list scrolled by the keyboard stays where it is and a
            // clicked row stays under the pointer (quick 260926-dyf, I-12).
            let mut table_state = ctx.table_state.with_offset(self.table_offset.get());
            frame.render_stateful_widget(table, inner, &mut table_state);
            // Note: table_state selection is managed by ctx directly through handle_key
            self.table_offset.set(table_state.offset());
            // The body rows start below the one-row header (bottom_margin 0).
            let body = Rect {
                y: inner.y.saturating_add(1),
                height: inner.height.saturating_sub(1),
                ..inner
            };
            self.table_region.set(Some(ListRegion {
                rect: body,
                offset: table_state.offset(),
                len: ctx.filtered_aliases.len(),
            }));
            self.table_area.set(Some(area));
            if ctx.filtered_aliases.is_empty() && !ctx.config.projects.is_empty() {
                render_no_match(frame, body, ctx);
            }
        }
    }

    fn render_footer(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        if self.searching {
            render_search_footer(frame, area, ctx);
            return;
        }

        if let Some(error) = super::error_footer(ctx) {
            frame.render_widget(error, area);
        } else if let Some((msg, _)) = &ctx.status_message {
            let color = if msg.starts_with("Added") || msg.starts_with("Removed") {
                Color::Green
            } else {
                Color::default()
            };
            // ── WR-03: THE ONE PLACE ROUND 9 ESCAPES AT THE CONSUMER ─────────
            //
            // Everywhere else in this round the escape lives at the PRODUCER:
            // the value gets a `crate::text::Untrusted` field, and the compiler
            // then names every site that draws it. That is not available here,
            // and the reason is structural rather than a matter of effort.
            //
            // `ctx.status_message` is built by six `status_message = Some(..)`
            // sites in `src/app.rs` (measured at the time this landed).
            // `:943` builds `format!("Auto-registered: {}", alias)`, `:1218`
            // `format!("Created project \"{}\"", alias)`, `:1870`
            // `format!("Driving {alias} — run {run_id}")` and `:2007`
            // `format!("Stopping {alias} — run {run_id}")`. Each of those is
            // half a sentence THIS BUILD WROTE and half a registry key or run
            // id it did not: **the trust boundary runs through the middle of a
            // format string.** There is no field to give a carrier, because the
            // thing that reaches this render is one already-composed `String`.
            //
            // Escaping at those producers would be wrong in two directions. It
            // would escape the authored half too — `display_identity` is a
            // no-op on ASCII, so that is harmless today and becomes wrong the
            // moment a producer writes a non-ASCII sentence. And it would still
            // miss a seventh producer, because `:2054` forwards whatever ANY
            // screen handed to `ScreenAction::SetStatusMessage`, so the
            // producer set is not closed and cannot be closed by inspection.
            //
            // WHAT THIS COSTS, stated so it is not inherited as a full closure.
            // A seventh producer of `status_message` inherits this escape for
            // free. A producer that puts a registry key somewhere OTHER than
            // `status_message` does NOT — it gets whatever its own render site
            // does. **Direction: under-protection, silent, outside this field.**
            //
            // WHAT WOULD REMOVE THE RESIDUAL: a `StatusMessage` type carrying
            // its authored and untrusted halves separately, so the composition
            // happens at the render and the carrier survives to it. That is the
            // real answer and it is deliberately not built here (D-21-21,
            // accepted debt). What would force it is a seventh producer, or a
            // second untrusted value in this footer.
            //
            // Covered by `render_escape_guard`'s `NormalScreen` fixture state
            // "dashboard with a status message", which was observed RED against
            // this exact line before the escape landed.
            let line = Line::from(Span::styled(
                crate::text::render_for_terminal(msg),
                Style::default().fg(color),
            ));
            frame.render_widget(Paragraph::new(line), area);
        } else {
            render_normal_footer(frame, area, ctx);
        }
    }
}

/// Say in the table's `body` that the filter matches nothing.
fn render_no_match(frame: &mut Frame, body: Rect, ctx: &AppContext) {
    const LEAD: &str = "No project matches ";
    let filter = crate::text::render_for_terminal(&ctx.filter_text).to_string();
    let room = usize::from(body.width).saturating_sub(LEAD.len());
    let lines = vec![
        Line::from(""),
        Line::from(format!("{LEAD}{}", super::detail::fit_cells(&filter, room))),
        Line::from("Press [Esc] to clear the filter"),
    ];
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), body);
}

/// What a cell shows while the project state that fills it is still loading.
const PENDING_GLYPH: &str = crate::ui::glyphs::MIDLINE_ELLIPSIS;

/// The summary-row label for the non-default sort mode.
///
/// There is deliberately no constant for the default mode: it renders nothing.
const SORT_INDICATOR: &str = "sort: attention";

/// Build the left half of the footer: a kept filter, the sort indicator, then the
/// counts, so that what changes the list is the last thing a narrow row loses.
///
/// Split out of [`render_normal_footer`] so the sort indicator is assertable on
/// the spans themselves rather than only through a rendered buffer, where a
/// missing indicator and a clipped one look identical.
///
/// Every count has the color of the rows it counts. The categories, the failed projects
/// and the loading ones without a summary add up to the total.
///
/// **Nothing here is derived from an agent's prose (D-13).** Every count comes
/// from `project_status_category` over `ProjectState` (the aggregate of the root
/// and every workstream: most-attention / most-active wins, so a project is
/// counted `done` only when every scope is Complete), and the sort indicator is a fixed
/// literal selected by a typed enum. No `ResultMessage.result`, no HANDOFF body
/// and no journal text may ever reach this row: a summary the user reads as a
/// fleet-wide fact must be telemetry, not testimony.
///
/// **The indicator renders only in the non-default sort mode, and the silence in
/// the default mode is deliberate.** A permanent `sort: alphabetical` label
/// would be noise on every dashboard forever to communicate the state the user
/// already assumes; what needs saying is that the order is *not* the one they
/// assume (UI-SPEC Surface 7, mitigation 2). Do not add an `else` branch here.
fn summary_spans(ctx: &AppContext) -> Vec<Span<'static>> {
    let all_count = ctx.config.projects.len();
    let (mut active, mut blocked, mut idle, mut complete, mut unknown) =
        (0usize, 0usize, 0usize, 0usize, 0usize);

    // A project without a full state counts as loading, and in the category of its
    // summary's status once that is there (quick 261222-ih3).
    let loading: Vec<&String> = ctx
        .config
        .projects
        .keys()
        .filter(|alias| ctx.load_phase(alias) == LoadPhase::Loading)
        .collect();
    let early = loading
        .iter()
        .filter_map(|alias| ctx.summary(alias))
        .map(|summary| classify_status(&summary.status));
    let loading = loading.len();

    for category in ctx
        .project_states
        .values()
        .map(project_status_category)
        .chain(early)
    {
        match category {
            StatusCategory::Active => active += 1,
            StatusCategory::Blocked => blocked += 1,
            StatusCategory::Idle => idle += 1,
            StatusCategory::Complete => complete += 1,
            StatusCategory::Unknown => unknown += 1,
        }
    }

    let failed = ctx
        .config
        .projects
        .keys()
        .filter(|alias| ctx.load_phase(alias) == LoadPhase::Failed)
        .count();

    let accent = Style::default().fg(Color::Cyan);
    let mut spans: Vec<Span> = Vec::new();
    if !ctx.filter_text.is_empty() {
        // Escaped before it is measured, so the cut counts what is drawn.
        let shown = crate::text::render_for_terminal(&ctx.filter_text).to_string();
        spans.push(Span::styled(
            format!(
                "filter: {} ({} of {all_count})",
                super::detail::fit_cells(&shown, FILTER_CELLS),
                ctx.filtered_aliases.len()
            ),
            accent,
        ));
        spans.push(Span::raw("  "));
    }
    if ctx.sort_mode == SortMode::AttentionFirst {
        spans.push(Span::styled(SORT_INDICATOR, accent));
        spans.push(Span::raw("  "));
    }
    spans.push(Span::raw(format!("{all_count} projects ")));
    let of = |category| category_color(&category);
    for (count, word, color) in [
        (active, "active", of(StatusCategory::Active)),
        (blocked, "blocked", of(StatusCategory::Blocked)),
        (idle, "idle", of(StatusCategory::Idle)),
        (complete, "done", of(StatusCategory::Complete)),
        (unknown, "unknown", of(StatusCategory::Unknown)),
        (failed, "failed", Color::Red),
        (loading, "loading", Color::DarkGray),
    ] {
        if count > 0 {
            spans.push(Span::styled(
                format!("{count} {word} "),
                Style::default().fg(color),
            ));
        }
    }
    spans
}

/// The cells of the filter text in the footer.
const FILTER_CELLS: usize = 20;

/// The dashboard's key hints in drawing order. When the row is too narrow the hint with
/// the lowest number goes first; `None` always stays.
const KEY_HINTS: [(&str, &str, Option<u8>); 7] = [
    ("[/]", "search", Some(4)),
    ("[Tab]", "session", Some(3)),
    ("[?]", "help", None),
    ("[a]", "dd", Some(2)),
    ("[c]", "reate", Some(1)),
    ("[d]", "el", Some(0)),
    ("[q]", "uit", None),
];

/// The hints left after the `dropped` least needed ones.
fn key_hint_spans(dropped: u8) -> Vec<Span<'static>> {
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut spans = Vec::new();
    for (key, rest, rank) in KEY_HINTS {
        if rank.is_some_and(|rank| rank < dropped) {
            continue;
        }
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(key, bold));
        spans.push(Span::raw(rest));
    }
    spans
}

fn cells(spans: &[Span<'_>]) -> usize {
    spans.iter().map(Span::width).sum()
}

/// `spans` in at most `room` cells: whole spans leave from the end, with `…` in their
/// place. A first span that is wider than the room is cut instead.
fn fit_spans(mut spans: Vec<Span<'static>>, room: usize) -> Vec<Span<'static>> {
    if cells(&spans) <= room {
        return spans;
    }
    while spans.len() > 1 && cells(&spans) >= room {
        spans.pop();
    }
    if cells(&spans) >= room {
        if let Some(first) = spans.first_mut() {
            *first = Span::styled(super::detail::fit_cells(&first.content, room), first.style);
        }
    } else {
        spans.push(Span::raw("\u{2026}"));
    }
    spans
}

/// The footer without a message: the summary gets its width first and the key hints the
/// rest.
fn render_normal_footer(frame: &mut Frame, area: Rect, ctx: &AppContext) {
    let width = usize::from(area.width);
    let left = summary_spans(ctx);
    let needed = cells(&left) + 1;
    let most = KEY_HINTS
        .iter()
        .filter(|(_, _, rank)| rank.is_some())
        .count() as u8;
    let right = (0..most)
        .map(key_hint_spans)
        .find(|hints| needed + cells(hints) <= width)
        .unwrap_or_else(|| key_hint_spans(most));
    let left = fit_spans(left, width.saturating_sub(cells(&right) + 1));

    frame.render_widget(Paragraph::new(Line::from(left)), area);
    let hints = u16::try_from(cells(&right))
        .unwrap_or(u16::MAX)
        .min(area.width);
    let right_area = Rect {
        x: area.right() - hints,
        width: hints,
        ..area
    };
    frame.render_widget(Paragraph::new(Line::from(right)), right_area);
}

fn render_search_footer(frame: &mut Frame, area: Rect, ctx: &AppContext) {
    // Read, not matched: `recompute_filtered_aliases` matches against
    // `ctx.filter_text` RAW, so what the filter selects is unchanged. Only the
    // echo is escaped — and it must be, because a filter term the operator
    // cannot fully see is a filter whose result they cannot explain.
    let left_spans = vec![
        Span::raw("/ "),
        Span::styled(
            crate::text::render_for_terminal(&ctx.filter_text),
            Style::default().add_modifier(Modifier::UNDERLINED),
        ),
        Span::raw("_"),
    ];

    let right_text = "[Esc]clear [Enter]keep";

    let footer_chunks = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(right_text.len() as u16 + 1),
    ])
    .split(area);

    let left = Paragraph::new(Line::from(left_spans));
    let right = Paragraph::new(Line::from(Span::raw(right_text))).alignment(Alignment::Right);

    frame.render_widget(left, footer_chunks[0]);
    frame.render_widget(right, footer_chunks[1]);
}

fn move_selection_down(ctx: &mut AppContext) {
    let count = ctx.filtered_aliases.len();
    if count == 0 {
        return;
    }
    let current = ctx.table_state.selected().unwrap_or(0);
    let next = if current >= count - 1 { 0 } else { current + 1 };
    ctx.table_state.select(Some(next));
}

/// One wheel step: like `j`/`k` but CLAMPED at both ends, where the keyboard
/// wraps — a wheel flick past the end must not cycle to the top (I-11).
fn step_selection_clamped(ctx: &mut AppContext, down: bool) {
    let count = ctx.filtered_aliases.len();
    if count == 0 {
        return;
    }
    let current = ctx.table_state.selected().unwrap_or(0);
    let next = if down {
        (current + 1).min(count - 1)
    } else {
        current.saturating_sub(1)
    };
    ctx.table_state.select(Some(next));
}

fn move_selection_up(ctx: &mut AppContext) {
    let count = ctx.filtered_aliases.len();
    if count == 0 {
        return;
    }
    let current = ctx.table_state.selected().unwrap_or(0);
    let next = if current == 0 { count - 1 } else { current - 1 };
    ctx.table_state.select(Some(next));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::DetailSubView;
    use crate::state_reader::owner_items::OwnerDigest;
    use crate::state_reader::{parse_project_state, ProjectState};
    use crate::ui::screens::driver_run::LauncherMarker;
    use std::collections::HashMap;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    /// The five badges, as `(glyph, color, modifier)` expectations.
    ///
    /// Spelled out here rather than reusing the production constants for the
    /// glyph *and* the colour together: an assertion built entirely from the
    /// thing it is checking cannot fail, and the badge table is exactly the
    /// place a silent swap (two ranks trading colours) would go unnoticed.
    const DRIVEN_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{29EB} ",
        color: Color::Magenta,
        modifier: Modifier::BOLD,
    };
    const NEEDS_HUMAN_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{2762} ",
        color: Color::Red,
        modifier: Modifier::BOLD,
    };
    const PAUSE_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{01C1} ",
        color: Color::Cyan,
        modifier: Modifier::empty(),
    };
    const ASYNC_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{25F7} ",
        color: Color::Yellow,
        modifier: Modifier::empty(),
    };
    /// Cross-terminal alignment guard (todo 2026-07-29-badge-glyph-display-width-
    /// alignment). A glyph whose width the terminal and `unicode-width` disagree
    /// on shifts a badged row one cell against an unbadged one. Every badge glyph
    /// must be a member of the width-safe registry (`crate::ui::glyphs::ALL`,
    /// whose own test checks the rule) plus one space, render as exactly 2 cells,
    /// and sit on the pinned registry constant.
    #[test]
    fn badge_glyphs_are_width_stable() {
        use crate::ui::glyphs as g;
        // Former glyphs, kept as regression witnesses (Wide, emoji-default or
        // East-Asian-Ambiguous).
        const FORBIDDEN: [char; 8] = [
            '\u{23F8}', '\u{23F3}', '\u{25C6}', '\u{2691}', '\u{2016}', '\u{25B6}', '\u{25C8}',
            '\u{25C7}',
        ];
        let pinned = [
            (BADGE_DRIVEN, g::LOZENGE_BLACK),
            (BADGE_NEEDS_HUMAN, g::ATTENTION),
            (BADGE_PAUSED, g::DOUBLE_BAR),
            (BADGE_STALE, g::DIAMOND_HALF_BLACK),
            (BADGE_UNKNOWN, g::LOZENGE_WHITE),
            (BADGE_SESSION, g::POINTER_RIGHT),
            (BADGE_CRASHED, g::BALLOT_X),
            (BADGE_EXTERNAL_JOB, g::CLOCK),
        ];
        for (badge, registry) in pinned {
            assert_eq!(
                badge,
                format!("{registry} "),
                "badge must be its registry glyph + a space"
            );
        }
        let badges = [
            BADGE_DRIVEN,
            BADGE_NEEDS_HUMAN,
            BADGE_PAUSED,
            BADGE_EXTERNAL_JOB,
            BADGE_SESSION,
            BADGE_CRASHED,
            BADGE_STALE,
            BADGE_UNKNOWN,
        ];
        for b in badges {
            let mut chars = b.chars();
            let glyph = chars.next().expect("glyph");
            assert_eq!(chars.next(), Some(' '), "{b:?} must be glyph + one space");
            assert_eq!(chars.next(), None, "{b:?} must be exactly two chars");
            assert!(
                crate::ui::glyphs::ALL
                    .iter()
                    .any(|(_, r)| *r == glyph.to_string()),
                "{glyph:?} is not a registry glyph"
            );
            assert!(!FORBIDDEN.contains(&glyph));
            assert_eq!(Span::raw(b).width(), 2, "{b:?} must render 2 cells");
            assert_eq!(Span::raw(glyph.to_string()).width(), 1);
        }
        for (i, a) in badges.iter().enumerate() {
            for b in &badges[i + 1..] {
                assert_ne!(a, b, "badge glyphs must be distinct");
            }
        }
    }

    const SESSION_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{25BA} ",
        color: Color::Green,
        modifier: Modifier::empty(),
    };

    /// Every badge, highest rank first — the order [`alias_badge`] documents.
    const ALL_BADGES: [AliasBadge; 5] = [
        DRIVEN_BADGE,
        NEEDS_HUMAN_BADGE,
        PAUSE_BADGE,
        ASYNC_BADGE,
        SESSION_BADGE,
    ];

    /// The three badges Phase 30 adds for launcher-run markers (D-12). `⧫` and `❢`
    /// are reused from the shipped table with new sources, so they are not here.
    const CRASHED_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{2717} ",
        color: Color::Red,
        modifier: Modifier::BOLD,
    };
    const STALE_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{2B16} ",
        color: Color::Yellow,
        modifier: Modifier::BOLD,
    };
    const UNKNOWN_BADGE: AliasBadge = AliasBadge {
        glyph: "\u{25CA} ",
        color: Color::Yellow,
        modifier: Modifier::empty(),
    };
    const LAUNCHER_BADGES: [AliasBadge; 3] = [CRASHED_BADGE, STALE_BADGE, UNKNOWN_BADGE];

    /// An `AppContext` with `aliases` registered, default state, nothing driven.
    ///
    /// The sixth full-field `AppContext` construction in the tree. It lives here
    /// rather than being borrowed from `screens::tests` because that module is a
    /// sibling of this one, not an ancestor, so its private fixture is
    /// unreachable — and because the behaviour under test (badges, the `s`
    /// toggle, the dashboard's filter wiring) is this screen's.
    fn ctx_with_aliases(aliases: &[&str]) -> AppContext {
        use crate::change_tracker::ChangeTracker;
        use crate::config::{Config, RegisteredProject};
        use ratatui::widgets::TableState;

        let mut config = Config::new();
        for alias in aliases {
            config.projects.insert(
                (*alias).to_string(),
                RegisteredProject {
                    path: PathBuf::from("/nonexistent").join(alias),
                    added: "2026-07-29".to_string(),
                    driver_opt_in: None,
                    extra: Default::default(),
                },
            );
        }

        let mut ctx = AppContext {
            config,
            config_path: PathBuf::from("/nonexistent/config.json"),
            project_states: aliases
                .iter()
                .map(|a| ((*a).to_string(), ProjectState::default()))
                .collect(),
            table_state: TableState::default(),
            filtered_aliases: Vec::new(),
            filter_text: String::new(),
            change_tracker: ChangeTracker::new(),
            detail_sub_view_per_project: HashMap::new(),
            view_cache: HashMap::new(),
            status_message: None,
            error_message: None,
            event_tx: None,
            reparse_dispatches: 0,
            owner_digests: HashMap::new(),
            owner_digest_failed: Default::default(),
            owner_ack_busy: Default::default(),
            owner_copy_busy: false,
            inbox_view: Default::default(),
            settle_pending: Default::default(),
            agent_views: HashMap::new(),
            agents_scan_in_flight: false,
            sort_mode: crate::ui::screens::SortMode::default(),
            watcher: None,
            last_refresh: HashMap::new(),
            loads: Default::default(),
            detail_scroll_offset: 0,
            suggestion_index: 0,
            input_buffer: String::new(),
            needs_redraw: false,
            active_sessions: Vec::new(),
            session_locations: Default::default(),
            archive_cache: crate::archive::ArchiveCache::default(),
            // Fixtures default the experimental flag ON, so every driver test
            // written before 260917-fko keeps asserting what it always did;
            // the flag-off tests call `with_experimental(false)`.
            experimental: true,
            background: Default::default(),
        };
        ctx.recompute_filtered_aliases();
        ctx
    }

    /// Mark `alias` as being driven right now by a live launcher run: its dashboard
    /// marker is `Driven` and holds the run lock.
    fn drive(ctx: &mut AppContext, alias: &str) {
        ctx.view_cache
            .entry(alias.to_string())
            .or_default()
            .launcher_marker = Some(LauncherMarker {
            class: Some(MarkerClass::Driven),
            any_live: true,
        });
    }

    /// Mark `alias` as paused — one of `needs_human`'s four evidence sources.
    fn pause(ctx: &mut AppContext, alias: &str) {
        ctx.project_states
            .get_mut(alias)
            .expect("the fixture registered this alias")
            .paused = true;
    }

    /// Give `alias` an owner digest, as the reparse task would.
    pub(super) fn owe(ctx: &mut AppContext, alias: &str, digest: OwnerDigest) {
        ctx.owner_digests.insert(alias.to_string(), digest);
    }

    /// Drive the real key handler, exactly as the event loop does.
    ///
    /// The `detail.rs:5041` idiom, and the lesson that produced it applies here
    /// too: a test that calls the toggle helper directly cannot catch a key that
    /// was never bound, and a test that hand-computes the filtered set cannot
    /// catch a handler that forgot to recompute it.
    fn press(screen: &mut NormalScreen, ctx: &mut AppContext, code: KeyCode) {
        screen.handle_key(code, KeyModifiers::NONE, ctx);
    }

    /// Type `text` into the dashboard's search prompt, from a standing start.
    ///
    /// **The leading `/` is the prompt, not part of the filter.** `handle_key`
    /// clears `filter_text` on `/` and never stores it, so the UI-SPEC's `//h`
    /// is stored as `"/h"` and `/x/h` as `"x/h"` — which is what makes the
    /// all-rows form fall out of the `/term/x` grammar with no special case
    /// (18-04 deviation 6). Typing through this helper is the only way to assert
    /// that rather than assume it.
    fn search(screen: &mut NormalScreen, ctx: &mut AppContext, text: &str) {
        press(screen, ctx, KeyCode::Char('/'));
        for c in text.chars() {
            press(screen, ctx, KeyCode::Char(c));
        }
        press(screen, ctx, KeyCode::Enter);
    }

    /// The plain text of a span vector, concatenated.
    fn spans_text(spans: &[Span<'_>]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// Build a temp project with a `.planning/` dir holding the given files.
    /// Returns the TempDir (keep it alive) — mirrors the `make_planning`
    /// fixture in `state_reader::tests`.
    fn make_planning(files: &[(&str, &str)]) -> TempDir {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(&planning).unwrap();
        for (rel, content) in files {
            let path = planning.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        td
    }

    // --- UIFIX-01: end-to-end tracer -------------------------------------

    #[test]
    fn test_paused_project_shows_pause_badge_end_to_end() {
        // A real HANDOFF.md on disk → state reader → ProjectState → badge.
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "HANDOFF.md",
                "# Handoff\n\nResume with /gsd-execute-phase 14\n",
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));

        assert!(state.paused);
        assert_eq!(
            state.pause_context.as_deref(),
            Some("Resume with /gsd-execute-phase 14")
        );

        // The same flag the dashboard row reads selects the cyan pause badge
        // whenever the caller's needs-human answer is `false`.
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );

        // On the live dashboard the needs-human predicate counts `paused` among
        // its four sources (D-14), so the same project renders the *rank 2* red
        // flag — the stronger "waiting on you" signal OBS-02 asks for. Asserted
        // here so the supersession is a stated behaviour, not a surprise.
        assert!(crate::ui::screens::needs_human(&state, false));
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
    }

    // --- quick-261201-89h: a per-session handoff pauses the dashboard ------

    #[test]
    fn a_per_session_handoff_shows_the_pause_badge_end_to_end() {
        // gsd-core v1.24.0 `/gsd-pause-work` writes `HANDOFF.<session_id>.json`
        // for a session with an id; the dashboard reads it as a pause of the
        // project while the router's `pause_recorded` stays false.
        let td = make_planning(&[
            ("STATE.md", "---\nstatus: executing\n---\n"),
            (
                "HANDOFF.sess-abc123.json",
                r#"{"next_action":"Resume with /gsd-execute-phase 14"}"#,
            ),
        ]);
        let state = parse_project_state(&td.path().join(".planning"));

        assert!(state.paused);
        assert_eq!(
            state.pause_context.as_deref(),
            Some("Resume with /gsd-execute-phase 14")
        );
        assert!(
            !state.pause_recorded,
            "a keyed handoff never parks the driver (the router owns gate_paused)"
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );
        assert!(crate::ui::screens::needs_human(&state, false));
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
    }

    // --- quick-260926-16t: a stale HANDOFF raises no badge and no flag ----

    #[test]
    fn stale_handoff_raises_no_pause_badge_and_no_needs_human_end_to_end() {
        // ttbook-shaped: STATE.md executing phase 13, HANDOFF.json for phase 12.
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::write_ttbook_phase13_fixture(&planning);
        let state = parse_project_state(&planning);

        assert!(!state.paused);
        assert!(state.stale_handoff.is_some());
        let inputs = BadgeInputs {
            is_paused: state.paused,
            ..Default::default()
        };
        assert!(!inputs.is_paused);
        assert_eq!(alias_badge(inputs), None);
        assert!(!crate::ui::screens::needs_human(&state, false));
    }

    // --- UIFIX-01: badge priority (flag -> badge) -------------------------

    #[test]
    fn test_pause_badge_wins_over_session() {
        // UI-SPEC UIFIX-01 row 5: pause replaces the session glyph.
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: true,
                has_session: true,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );
    }

    #[test]
    fn test_pause_badge_wins_over_async_job() {
        // UI-SPEC UIFIX-01 row 6: pause replaces the hourglass...
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: true,
                external_job_waiting: true,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );
        // ...and still wins when every lower-priority indicator is also set.
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: true,
                external_job_waiting: true,
                has_session: true,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );
    }

    #[test]
    fn test_async_job_badge_when_not_paused() {
        // UI-SPEC UIFIX-01 row 7: hourglass outranks the session glyph.
        assert_eq!(
            alias_badge(BadgeInputs {
                external_job_waiting: true,
                has_session: true,
                ..Default::default()
            }),
            Some(ASYNC_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                has_session: true,
                ..Default::default()
            }),
            Some(SESSION_BADGE)
        );
    }

    #[test]
    fn test_no_badge_when_nothing_active() {
        // UI-SPEC UIFIX-01 row 4/9: the alias renders flush.
        assert!(alias_badge(BadgeInputs::default()).is_none());
    }

    // --- OBS-02 / D-24: the five-rank badge table ------------------------

    #[test]
    fn each_badge_rank_selects_its_own_glyph_in_isolation() {
        // One condition at a time, so nothing about the priority chain can make
        // a rank pass for the wrong reason.
        let cases: [(BadgeInputs, AliasBadge); 5] = [
            (
                BadgeInputs {
                    launcher: Some(MarkerClass::Driven),
                    ..Default::default()
                },
                DRIVEN_BADGE,
            ),
            (
                BadgeInputs {
                    needs_human: true,
                    ..Default::default()
                },
                NEEDS_HUMAN_BADGE,
            ),
            (
                BadgeInputs {
                    is_paused: true,
                    ..Default::default()
                },
                PAUSE_BADGE,
            ),
            (
                BadgeInputs {
                    external_job_waiting: true,
                    ..Default::default()
                },
                ASYNC_BADGE,
            ),
            (
                BadgeInputs {
                    has_session: true,
                    ..Default::default()
                },
                SESSION_BADGE,
            ),
        ];

        for (inputs, expected) in cases {
            assert_eq!(
                alias_badge(inputs),
                Some(expected),
                "rank mis-selected for {inputs:?}"
            );
        }
    }

    #[test]
    fn the_driven_badge_outranks_every_other_condition() {
        // D-24's top rank exists because the user must never be unsure whether
        // something is driving their repo. Every lower condition set at once
        // must still yield exactly the driven badge.
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: Some(MarkerClass::Driven),
                is_paused: true,
                ..Default::default()
            }),
            Some(DRIVEN_BADGE),
            "ranks 1 and 3 together must yield rank 1"
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                is_paused: true,
                external_job_waiting: true,
                has_session: true,
                launcher: Some(MarkerClass::Driven),
            }),
            Some(DRIVEN_BADGE),
            "every condition at once must still yield rank 1"
        );
    }

    #[test]
    fn the_needs_human_badge_outranks_an_active_session() {
        // Ranks 2 and 5 together yield rank 2 only: a project waiting on the
        // user must not be reported as merely "has a session open".
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                has_session: true,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                external_job_waiting: true,
                has_session: true,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
    }

    #[test]
    fn test_badge_is_never_two_glyphs() {
        // Zero-one-many: every Some badge is exactly one glyph plus one space,
        // so two glyphs can never appear in the alias cell, and every alias cell
        // that carries a badge is indented by the same two cells regardless of
        // which rank won.
        for badge in ALL_BADGES {
            assert_eq!(badge.glyph.chars().count(), 2, "{badge:?}");
            assert!(badge.glyph.ends_with(' '), "{badge:?}");
        }

        // The same property through the production selector, over the full
        // 2^4 input space crossed with every launcher class (and none): no
        // combination can produce a wider cell.
        let launchers = [
            None,
            Some(MarkerClass::Crashed),
            Some(MarkerClass::Parked),
            Some(MarkerClass::Driven),
            Some(MarkerClass::Stale),
            Some(MarkerClass::Unknown),
        ];
        for launcher in launchers {
            for bits in 0u8..16 {
                let inputs = BadgeInputs {
                    needs_human: bits & 1 != 0,
                    is_paused: bits & 2 != 0,
                    external_job_waiting: bits & 4 != 0,
                    has_session: bits & 8 != 0,
                    launcher,
                };
                if let Some(badge) = alias_badge(inputs) {
                    assert_eq!(badge.glyph.chars().count(), 2, "{inputs:?}");
                    assert!(
                        ALL_BADGES.contains(&badge) || LAUNCHER_BADGES.contains(&badge),
                        "{inputs:?} produced a badge outside the documented table"
                    );
                } else {
                    assert!(
                        bits == 0 && launcher.is_none(),
                        "only the all-false input may yield no badge"
                    );
                }
            }
        }
    }

    /// The UI-SPEC rank table, one pair at a time: each rung beats every rung below
    /// it, with the shipped inputs in the order the spec gives them.
    #[test]
    fn launcher_marker_badge_ranks_follow_the_ui_spec_table() {
        // (launcher class, shipped needs-human, expected), highest rank first.
        let crashed = Some(MarkerClass::Crashed);
        let parked = Some(MarkerClass::Parked);
        let driven = Some(MarkerClass::Driven);
        let stale = Some(MarkerClass::Stale);
        let unknown = Some(MarkerClass::Unknown);
        let all_shipped = BadgeInputs {
            needs_human: true,
            is_paused: true,
            external_job_waiting: true,
            has_session: true,
            launcher: None,
        };

        // 1 crashed beats everything.
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: crashed,
                ..all_shipped
            }),
            Some(CRASHED_BADGE)
        );
        // 2 parked beats the needs-human flag and everything below it.
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: parked,
                ..all_shipped
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
        // 3 a launcher-driven run reads as driven...
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: driven,
                ..BadgeInputs::default()
            }),
            Some(DRIVEN_BADGE)
        );
        // ...and outranks the needs-human flag (rank 4).
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: driven,
                needs_human: true,
                ..BadgeInputs::default()
            }),
            Some(DRIVEN_BADGE)
        );
        // 4 the needs-human flag outranks stale and unknown.
        for launcher in [stale, unknown] {
            assert_eq!(
                alias_badge(BadgeInputs {
                    launcher,
                    needs_human: true,
                    ..BadgeInputs::default()
                }),
                Some(NEEDS_HUMAN_BADGE),
                "{launcher:?}"
            );
        }
        // 5 stale, 6 unknown, then the shipped paused / external job / session.
        let shipped_below = BadgeInputs {
            is_paused: true,
            external_job_waiting: true,
            has_session: true,
            ..BadgeInputs::default()
        };
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: stale,
                ..shipped_below
            }),
            Some(STALE_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: unknown,
                ..shipped_below
            }),
            Some(UNKNOWN_BADGE)
        );
        assert_eq!(alias_badge(shipped_below), Some(PAUSE_BADGE));
    }

    #[test]
    fn every_badge_shape_is_distinct_so_no_meaning_rides_on_colour_alone() {
        // A monochrome terminal, or a colour-blind reader, must still be able to
        // tell the five ranks apart (UI-SPEC `## Colour`).
        let mut glyphs: Vec<&str> = ALL_BADGES.iter().map(|b| b.glyph).collect();
        glyphs.sort_unstable();
        let distinct = glyphs.len();
        glyphs.dedup();
        assert_eq!(glyphs.len(), distinct, "two badges share a glyph");

        let mut colors: Vec<String> = ALL_BADGES
            .iter()
            .map(|b| format!("{:?}", b.color))
            .collect();
        colors.sort_unstable();
        let distinct_colors = colors.len();
        colors.dedup();
        assert_eq!(colors.len(), distinct_colors, "two badges share a colour");

        // Only the two new badges carry BOLD, which is what lifts them above the
        // three shipped badges without needing a second cell.
        assert!(DRIVEN_BADGE.modifier.contains(Modifier::BOLD));
        assert!(NEEDS_HUMAN_BADGE.modifier.contains(Modifier::BOLD));
        for badge in [PAUSE_BADGE, ASYNC_BADGE, SESSION_BADGE] {
            assert!(
                !badge.modifier.contains(Modifier::BOLD),
                "{badge:?} must not compete with the two new ranks"
            );
        }
    }

    #[test]
    fn an_empty_registry_and_a_never_driven_project_both_yield_no_badge() {
        // Zero-one-many at the wiring layer, through the real `row_badge`.
        let empty = ctx_with_aliases(&[]);
        assert!(empty.filtered_aliases.is_empty());
        assert!(
            row_badge(&empty, "absent").is_none(),
            "an alias that is not registered at all must not panic or badge"
        );

        let never_driven = ctx_with_aliases(&["alpha"]);
        assert!(
            never_driven
                .view_cache
                .get("alpha")
                .and_then(|cache| cache.launcher_marker)
                .is_none(),
            "the fixture must genuinely have no launcher marker"
        );
        assert!(
            row_badge(&never_driven, "alpha").is_none(),
            "a registered project that has never been driven renders flush"
        );
    }

    #[test]
    fn the_tab_miss_status_names_both_agents() {
        assert_eq!(
            no_active_session_status("alpha"),
            "No active Claude or Codex session for alpha"
        );
    }

    /// A paused project and one waiting on an external job both wait on a human, at
    /// the root and in a workstream, so the badges of the two causes never show.
    #[test]
    fn a_paused_or_externally_waiting_project_shows_the_needs_human_badge() {
        let set: [fn(&mut ProjectState); 2] =
            [|s| s.paused = true, |s| s.external_job_waiting = true];
        for (cause, set) in set.into_iter().enumerate() {
            for in_workstream in [false, true] {
                let mut ctx = ctx_with_aliases(&["alpha"]);
                let mut state = ProjectState::default();
                if in_workstream {
                    let mut inner = ProjectState::default();
                    set(&mut inner);
                    state.workstreams = vec![crate::state_reader::workstreams::WorkstreamState {
                        name: "ws".to_string(),
                        active: false,
                        state: inner,
                        claim: None,
                    }];
                } else {
                    set(&mut state);
                }
                ctx.project_states.insert("alpha".to_string(), state);
                assert_eq!(
                    row_badge(&ctx, "alpha"),
                    Some(NEEDS_HUMAN_BADGE),
                    "cause {cause}, in_workstream={in_workstream}"
                );
            }
        }
    }

    #[test]
    fn a_codex_session_lights_the_session_badge() {
        // 260923-lr9: a Codex session arrives through the same
        // `ctx.active_sessions` as a Claude one and badges its project alike.
        let mut ctx = ctx_with_aliases(&["alpha"]);
        ctx.active_sessions = vec![crate::session_detector::ClaudeSession {
            pid: 4242,
            kind: crate::session_detector::SessionKind::Codex,
            session_id: None,
            working_dir: PathBuf::from("/nonexistent").join("alpha"),
            start_time: None,
            tty: Some("pts/3".to_string()),
        }];
        assert_eq!(
            row_badge(&ctx, "alpha").map(|b| b.glyph),
            Some(BADGE_SESSION)
        );
    }

    #[test]
    fn the_driven_badge_is_wired_to_the_marker_class_not_to_a_marker_merely_being_present() {
        // T-18-33: a badge claiming an agent is driving the repo when the run is
        // gone is the spoofing failure this rank exists to avoid. The launcher
        // marker's class owns that call: a marker with no class, or a crashed one,
        // must not light the driven badge.
        let mut ctx = ctx_with_aliases(&["alpha"]);
        drive(&mut ctx, "alpha");
        assert_eq!(row_badge(&ctx, "alpha"), Some(DRIVEN_BADGE));

        for (class, expected) in [
            (None, None),
            (Some(MarkerClass::Crashed), Some(CRASHED_BADGE)),
        ] {
            ctx.view_cache
                .get_mut("alpha")
                .expect("driven above")
                .launcher_marker = Some(LauncherMarker {
                class,
                any_live: false,
            });
            assert_eq!(
                row_badge(&ctx, "alpha"),
                expected,
                "{class:?} must not light the driven badge"
            );
        }
    }

    // ── 260917-fko group 6: the dashboard's driver surface, flag off ──────

    /// The driven badge is gated at its ONE computation site, so a genuinely
    /// live run still yields no badge with the experimental surfaces off.
    ///
    /// This is the hostile case on purpose: a marker really is cached for a
    /// driven run, and the dashboard still must not disclose that a driver
    /// exists.
    #[test]
    fn a_live_run_lights_no_driven_badge_when_experimental_is_off() {
        let mut ctx = ctx_with_aliases(&["alpha"]).with_experimental(false);
        drive(&mut ctx, "alpha");
        assert!(
            ctx.view_cache
                .get("alpha")
                .and_then(|cache| cache.launcher_marker)
                .is_some_and(|marker| marker.class == Some(MarkerClass::Driven)),
            "the fixture must really be driving, or this test passes by \
             accident"
        );
        assert_eq!(
            row_badge(&ctx, "alpha"),
            None,
            "a driven badge is the dashboard telling the user a driver exists"
        );
    }

    /// The same live run, flag on — so the test above cannot be passing
    /// because `drive` stopped working.
    #[test]
    fn the_same_live_run_lights_the_driven_badge_when_experimental_is_on() {
        let mut ctx = ctx_with_aliases(&["alpha"]).with_experimental(true);
        drive(&mut ctx, "alpha");
        assert_eq!(row_badge(&ctx, "alpha"), Some(DRIVEN_BADGE));
    }

    /// Gating the launcher marker at its source also removes rank 1, so the
    /// attention-first ordering is driver-free rather than merely un-badged.
    #[test]
    fn attention_first_does_not_float_a_driven_project_when_experimental_is_off() {
        let mut ctx = ctx_with_aliases(&["alpha", "zulu"]).with_experimental(false);
        drive(&mut ctx, "zulu");
        ctx.sort_mode = SortMode::AttentionFirst;
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["alpha".to_string(), "zulu".to_string()],
            "with the flag off the driven project must not jump the queue — \
             that ordering is itself a disclosure"
        );

        // The control: with the flag on, the same live run does float.
        ctx.experimental = true;
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["zulu".to_string(), "alpha".to_string()]
        );
    }

    /// The retired dashboard driver keys (`r`, `x`, `o`), driven through the real
    /// `handle_key`.
    ///
    /// Phase 31 (D-03) removed the legacy start, stop and opt-in arms. A key that
    /// is still bound would push a screen for a selected project, so the check
    /// selects one and asserts nothing happens, with the experimental surfaces on
    /// and off: the Driver tab, not the dashboard, owns `o` and `x` now.
    #[test]
    fn the_retired_dashboard_driver_keys_push_nothing_with_the_flag_on_or_off() {
        for experimental in [true, false] {
            for key in ['r', 'x', 'o'] {
                let mut ctx = ctx_with_aliases(&["alpha"]).with_experimental(experimental);
                ctx.table_state.select(Some(0));
                let mut screen = NormalScreen::new();

                let action = screen.handle_key(KeyCode::Char(key), KeyModifiers::NONE, &mut ctx);

                assert!(
                    matches!(action, ScreenAction::None),
                    "`{key}` must fall through unhandled (experimental={experimental}), and a \
                     project IS selected so a bound key would have pushed"
                );
            }
        }
    }

    #[test]
    fn computing_badges_never_reorders_rows() {
        // Two projects with identical driven/parked state keep their relative
        // order: badge computation is a per-row read, not a sort.
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie"]);
        drive(&mut ctx, "alpha");
        drive(&mut ctx, "bravo");
        pause(&mut ctx, "charlie");

        let before = ctx.filtered_aliases.clone();
        let badges: Vec<Option<AliasBadge>> = ctx
            .filtered_aliases
            .iter()
            .map(|alias| row_badge(&ctx, alias))
            .collect();

        assert_eq!(ctx.filtered_aliases, before, "row order must not move");
        assert_eq!(
            badges,
            vec![
                Some(DRIVEN_BADGE),
                Some(DRIVEN_BADGE),
                Some(NEEDS_HUMAN_BADGE)
            ]
        );
    }

    // --- UIFIX-02: D-R-P-E-V has no leading blank -------------------------

    const ALL_DISK_STATUSES: [DiskStatus; 8] = [
        DiskStatus::NoDirectory,
        DiskStatus::Empty,
        DiskStatus::Discussed,
        DiskStatus::Researched,
        DiskStatus::Planned,
        DiskStatus::Partial,
        DiskStatus::Executed,
        DiskStatus::Complete,
    ];

    /// Concatenate a rendered `Line`'s span contents into a plain String.
    fn rendered(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// The `(text, color)` pairs of the stage spans, without the gaps between them.
    fn stage_colors(line: &Line<'_>) -> Vec<(String, Option<Color>)> {
        line.spans
            .iter()
            .filter(|s| !s.content.trim().is_empty())
            .map(|s| (s.content.to_string(), s.style.fg))
            .collect()
    }

    /// Every state has its own text at the same width, so a capture without color still
    /// tells a finished phase from one that is not started.
    #[test]
    fn every_stage_state_has_its_own_text_and_its_colors() {
        let (green, yellow, gray) = (Color::Green, Color::Yellow, Color::DarkGray);
        let expected = [
            (
                "\u{2219}  \u{2219}  \u{2219}  \u{2219}  \u{2219}",
                [gray; 5],
            ),
            (
                "d  \u{2219}  \u{2219}  \u{2219}  \u{2219}",
                [yellow, gray, gray, gray, gray],
            ),
            (
                "D  r  \u{2219}  \u{2219}  \u{2219}",
                [green, yellow, gray, gray, gray],
            ),
            (
                "D  R  p  \u{2219}  \u{2219}",
                [green, green, yellow, gray, gray],
            ),
            ("D  R  P  e  \u{2219}", [green, green, green, yellow, gray]),
            ("D  R  P  E  \u{2219}", [green, green, green, green, gray]),
            ("D  R  P  E  v", [green, green, green, green, yellow]),
            ("D  R  P  E  V", [green; 5]),
        ];
        let mut seen = std::collections::HashSet::new();
        for (status, (text, colors)) in ALL_DISK_STATUSES.iter().zip(expected) {
            let line = compact_pipeline(status);
            assert_eq!(rendered(&line), text, "{status:?}");
            assert_eq!(line.width(), usize::from(STATUS_COLUMN_MIN_CELLS));
            let drawn: Vec<Option<Color>> =
                stage_colors(&line).into_iter().map(|(_, fg)| fg).collect();
            assert_eq!(drawn, colors.map(Some), "{status:?}");
            assert!(seen.insert(text), "{status:?} looks like another state");
        }
    }

    #[test]
    fn test_compact_pipeline_executed_lights_v_as_next_up() {
        // Implementation is done, verification is not: `E` reads as reached and `V` as
        // the next step, never as reached.
        let line = compact_pipeline(&DiskStatus::Executed);
        assert_eq!(
            stage_colors(&line)[3..],
            [
                ("E".to_string(), Some(Color::Green)),
                ("v".to_string(), Some(Color::Yellow)),
            ],
            "an executed phase renders V green only if `prev_status` was left \
             pointing at Partial — which would also mean the dashboard shows a \
             phase awaiting human verification as verified"
        );
    }

    /// A project with phases 4 to 6 where phase 4 is planned and phase 6 discussed, and
    /// STATE.md names `current`.
    fn state_ahead_of_disk(current: &str) -> ProjectState {
        let state_md = format!("---\nstatus: executing\ncurrent_phase: {current}\n---\n");
        let td = make_planning(&[
            ("STATE.md", state_md.as_str()),
            (
                "ROADMAP.md",
                "# Roadmap\n\n- [ ] **Phase 4: Four** - a\n- [ ] **Phase 5: Five** - b\n\
                 - [ ] **Phase 6: Six** - c\n",
            ),
            ("phases/04-four/04-01-PLAN.md", "# Plan\n"),
            ("phases/06-six/06-CONTEXT.md", "# Context\n"),
        ]);
        parse_project_state(&td.path().join(".planning"))
    }

    #[test]
    fn the_status_cell_is_about_the_phase_the_row_names() {
        for (current, label, letters) in [
            ("6", "P6: Six", "D  r  \u{2219}  \u{2219}  \u{2219}"),
            // Not on the roadmap: nothing is known about it but the frontier.
            ("9", "P9:", "D  R  P  e  \u{2219}"),
        ] {
            let mut ctx = ctx_with_aliases(&["orbit"]);
            ctx.project_states
                .insert("orbit".to_string(), state_ahead_of_disk(current));
            for width in [80, 120] {
                let rows = render_dashboard_cells(&ctx, width, 12);
                let row = row_with(&rows, "orbit");
                assert!(find_in_row(row, label).is_some(), "{width}: {row:?}");
                assert!(find_in_row(row, letters).is_some(), "{width}: {row:?}");
            }
        }
    }

    // --- UIFIX-02: rendered-frame regression (gap closure, 14-04) ----------
    //
    // Every test above asserts the *isolated* `Line` object. That is exactly
    // why the clipping defect was invisible: `compact_pipeline` was always
    // correct, and the column holding it was not. The tests below render a
    // real frame through the production `dashboard_table` and read the cells
    // back out of the buffer.

    /// The literal 13-cell string the Status column must never clip.
    const PIPELINE: &str = "D  R  P  E  V";

    /// Build the interior (inside the borders) text lines of a rendered
    /// dashboard, from the top border downward: index 0 is the header row,
    /// index 1 onward are the data rows.
    ///
    /// The x range is restricted to the columns strictly inside the left and
    /// right border, so every returned string is pure ASCII and byte offsets
    /// equal column offsets — which is what makes the alignment assertion in
    /// `test_status_column_aligns_with_plain_status_text` sound.
    fn render_dashboard_interior(width: u16, rows: Vec<Vec<Line<'static>>>) -> Vec<String> {
        render_dashboard_interior_selecting(width, rows, None)
    }

    /// [`render_dashboard_interior`] with row `selected` highlighted, so the
    /// table reserves its `"> "` highlight column as it does in the app.
    fn render_dashboard_interior_selecting(
        width: u16,
        rows: Vec<Vec<Line<'static>>>,
        selected: Option<usize>,
    ) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::widgets::TableState;
        use ratatui::Terminal;

        let row_count = rows.len() as u16;
        // top border + header + data rows + bottom border, plus slack.
        let height = row_count + 4;
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("TestBackend terminal");

        terminal
            .draw(|frame| {
                let area = frame.area();
                // The same bordered block `render_main` builds, and the same
                // outer-width/inner-rect relationship: the tier is selected
                // from the OUTER width while the columns are laid out over
                // the INNER width, two cells narrower.
                let outer_block = Block::default()
                    .borders(Borders::ALL)
                    .title(" GSD Manager ");
                let inner = outer_block.inner(area);
                frame.render_widget(outer_block, area);

                let table_rows: Vec<Row> = rows.into_iter().map(Row::new).collect();
                let table = dashboard_table(table_rows, area.width);
                let mut table_state = TableState::default();
                table_state.select(selected);
                frame.render_stateful_widget(table, inner, &mut table_state);
            })
            .expect("draw dashboard frame");

        let buffer = terminal.backend().buffer().clone();
        (0..row_count + 1)
            .map(|i| {
                let y = 1 + i;
                (1..width.saturating_sub(1))
                    .map(|x| {
                        buffer
                            .cell((x, y))
                            .map(|cell| cell.symbol())
                            .unwrap_or(" ")
                            .to_string()
                    })
                    .collect::<String>()
            })
            .collect()
    }

    /// The rendered data rows only — the header line dropped.
    fn render_dashboard_rows(width: u16, rows: Vec<Vec<Line<'static>>>) -> Vec<String> {
        let mut lines = render_dashboard_interior(width, rows);
        lines.remove(0);
        lines
    }

    /// One dashboard row whose Status cell is the full D-R-P-E-V pipeline.
    fn pipeline_row() -> Vec<Line<'static>> {
        vec![
            Line::from("proj"),
            Line::from("14 ui-fixes"),
            compact_pipeline(&DiskStatus::Complete),
            Line::from("3/7 phases"),
            Line::from("-"),
        ]
    }

    #[test]
    fn test_dashboard_columns_status_floor_at_upper_tiers() {
        // The Status column carries a hard 13-cell floor at both upper tiers,
        // so no percentage arithmetic can ever starve it below what
        // `compact_pipeline` produces. `Constraint` is `PartialEq`, so this is
        // a direct equality check against the production constraint.
        let (headers_80, widths_80) = dashboard_columns(80);
        assert_eq!(headers_80.len(), 5);
        assert_eq!(widths_80.len(), 5);
        assert_eq!(widths_80[2], Constraint::Min(STATUS_COLUMN_MIN_CELLS));

        let (headers_60, widths_60) = dashboard_columns(60);
        assert_eq!(headers_60.len(), 4);
        assert_eq!(widths_60.len(), 4);
        assert_eq!(widths_60[2], Constraint::Min(STATUS_COLUMN_MIN_CELLS));

        // The narrowest tier is deliberately left on percentages (GD-02): it
        // already holds all five stages from width 44 up, and a floor there
        // would starve the Alias column instead.
        let (headers_40, widths_40) = dashboard_columns(40);
        assert_eq!(headers_40.len(), 3);
        assert_eq!(widths_40.len(), 3);
        assert_eq!(widths_40[2], Constraint::Percentage(30));
    }

    #[test]
    fn the_you_column_shows_owner_numbers_at_100_columns_and_up() {
        let mut ctx = ctx_with_aliases(&["alpha"]);
        owe(
            &mut ctx,
            "alpha",
            OwnerDigest {
                test: 2,
                ..OwnerDigest::default()
            },
        );
        let wide = rendered_text(&render_dashboard_cells(&ctx, 120, 20)).join("\n");
        assert!(wide.contains("You"), "the header names the column:\n{wide}");
        assert!(wide.contains("test 2"), "the cell shows the lane:\n{wide}");
        let narrow = rendered_text(&render_dashboard_cells(&ctx, 99, 20)).join("\n");
        assert!(!narrow.contains("You"), "no column below 100:\n{narrow}");
        assert!(!narrow.contains("test 2"), "no cell below 100:\n{narrow}");
    }

    /// Counts-only digest, as the fleet literals need it.
    fn counts(test: usize, closeable: usize, decide: usize, fix_phases: usize) -> OwnerDigest {
        OwnerDigest {
            test,
            closeable_phases: closeable,
            decide,
            fix_phases,
            ..OwnerDigest::default()
        }
    }

    /// The 15-project fleet of the UI-SPEC "Fixture fleet" table (synthetic
    /// names, counts only). `juno-pending` gets no digest; `fir-sync` is paused.
    /// Statuses and one missing folder spread the rows over Green, Yellow, Red
    /// and the default color, for the quiet-color test.
    pub(super) fn owner_fleet_ctx() -> AppContext {
        let aliases = [
            "alder-api",
            "birch-cli",
            "cedar-web",
            "dune-app",
            "elm-shop",
            "fir-sync",
            "gum-tool",
            "holly-pics",
            "iris-blocked",
            "juno-pending",
            "kale-triple",
            "lime-debug",
            "maple-mixed",
            "nettle-old",
            "oak-flat",
        ];
        let mut ctx = ctx_with_aliases(&aliases);
        pause(&mut ctx, "fir-sync");
        ctx.project_states.get_mut("alder-api").unwrap().status = "executing".to_string();
        ctx.project_states.get_mut("birch-cli").unwrap().status = "verifying".to_string();
        ctx.project_states.get_mut("dune-app").unwrap().status = "blocked".to_string();

        owe(&mut ctx, "alder-api", counts(3, 1, 0, 0));
        owe(&mut ctx, "birch-cli", counts(10, 4, 0, 0));
        owe(&mut ctx, "cedar-web", counts(6, 0, 0, 4));
        owe(&mut ctx, "dune-app", counts(12, 3, 0, 0));
        owe(&mut ctx, "elm-shop", counts(0, 0, 1, 2));
        owe(&mut ctx, "fir-sync", counts(0, 0, 1, 0));
        owe(&mut ctx, "gum-tool", OwnerDigest::default());
        let mut holly = OwnerDigest::default();
        holly.archived.test = 3;
        owe(&mut ctx, "holly-pics", holly);
        owe(
            &mut ctx,
            "iris-blocked",
            OwnerDigest {
                blocked: 4,
                ..OwnerDigest::default()
            },
        );
        owe(&mut ctx, "kale-triple", counts(5, 0, 2, 1));
        owe(
            &mut ctx,
            "lime-debug",
            OwnerDigest {
                fix_debug: 2,
                ..OwnerDigest::default()
            },
        );
        owe(
            &mut ctx,
            "maple-mixed",
            OwnerDigest {
                fix_phases: 1,
                fix_debug: 1,
                ..OwnerDigest::default()
            },
        );
        let mut nettle = counts(0, 0, 1, 0);
        nettle.archived.test = 2;
        owe(&mut ctx, "nettle-old", nettle);
        owe(&mut ctx, "oak-flat", counts(4, 0, 0, 0));
        ctx.recompute_filtered_aliases();
        ctx
    }

    /// The fleet's expected `You` cell per alias (UI-SPEC "Fixture fleet").
    const FLEET_CELLS: [(&str, &str); 15] = [
        ("alder-api", "test 3 \u{2192} closes 1"),
        ("birch-cli", "test 10 \u{2192} closes 4"),
        ("cedar-web", "test 6 \u{b7} fix 4 ph"),
        ("dune-app", "test 12 \u{2192} closes 3"),
        ("elm-shop", "decide 1 \u{b7} fix 2 ph"),
        ("fir-sync", "decide 1"),
        ("gum-tool", "\u{b7}"),
        ("holly-pics", "\u{b7} (+3 old)"),
        ("iris-blocked", "\u{b7}"),
        ("juno-pending", ""),
        ("kale-triple", "decide 2 \u{b7} test 5"),
        ("lime-debug", "fix 2"),
        ("maple-mixed", "fix 2"),
        ("nettle-old", "decide 1 (+2 old)"),
        ("oak-flat", "test 4"),
    ];

    /// The trimmed text of `row` between the `You` and `Progress` header columns,
    /// measured from the rendered header like [`status_cell_text`].
    pub(super) fn you_cell_text(rows: &[Vec<(String, Color)>], row: &[(String, Color)]) -> String {
        let (start, end) = you_span(rows);
        row[start..end]
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    /// The `You` column's [start, end) cell range, from the rendered header.
    fn you_span(rows: &[Vec<(String, Color)>]) -> (usize, usize) {
        let header = row_with(rows, "Progress");
        let start = find_in_row(header, "You").expect("You header");
        let end = find_in_row(header, "Progress").expect("Progress header");
        (start, end)
    }

    #[test]
    fn the_you_tier_resolves_the_specified_column_widths() {
        // UI-SPEC "Resolved column widths": Alias, Phase, Status, You, Progress, Backlog.
        let table: [(u16, [u16; 6]); 5] = [
            (100, [18, 19, 13, 21, 11, 9]),
            (120, [23, 30, 13, 21, 14, 10]),
            (140, [27, 36, 18, 21, 17, 12]),
            (160, [31, 41, 25, 21, 19, 14]),
            (200, [39, 51, 39, 21, 23, 18]),
        ];
        for (width, expected) in table {
            let (headers, constraints) = dashboard_columns(width);
            assert_eq!(headers.len(), 6, "six columns at {width}");
            let inner = width - 2 - 2;
            let got: Vec<u16> = Layout::horizontal(constraints)
                .flex(Flex::Start)
                .spacing(1)
                .split(Rect::new(0, 0, inner, 1))
                .iter()
                .map(|r| r.width)
                .collect();
            assert_eq!(got, expected, "resolved widths at {width}");
        }
        assert_eq!(status_column_cells(100), 13);
        assert_eq!(status_column_cells(120), 13);
        assert!(status_column_cells(200) >= 22);
        // The boundary: the cell vector and the header agree at 99 and 100.
        assert_eq!(dashboard_columns(99).0.len(), 5);
        assert_eq!(dashboard_columns(100).0.len(), 6);
    }

    const FLEET_SUMMARY: &str =
        "You: test 40 (8 close) \u{b7} decide 5 \u{b7} fix 11 \u{b7} 11 of 15 projects \u{b7} 1 loading";

    /// The row directly above the footer, as text.
    fn summary_row(rows: &[Vec<(String, Color)>]) -> String {
        rendered_text(rows)[rows.len() - 2].clone()
    }

    #[test]
    fn the_summary_row_sits_above_the_footer_at_100_120_and_140() {
        let ctx = owner_fleet_ctx();
        for width in [100u16, 120, 140] {
            let rows = render_dashboard_cells(&ctx, width, 20);
            let row = summary_row(&rows);
            assert!(
                row.starts_with(FLEET_SUMMARY),
                "the D-11 fleet text at {width}: {row:?}"
            );
            assert!(
                row.trim_end().ends_with("[i] inbox"),
                "[i] inbox right-aligned at {width}: {row:?}"
            );
            assert_eq!(row.trim_end().chars().count(), usize::from(width));
        }
        for (width, height) in [(99u16, 20u16), (120, 11)] {
            let text = rendered_text(&render_dashboard_cells(&ctx, width, height)).join("\n");
            assert!(!text.contains("You:"), "no summary at {width}x{height}");
        }
    }

    #[test]
    fn summary_totals_equal_the_sum_of_the_visible_cells() {
        use super::super::owner::{owner_numbers, owner_totals};
        let mut ctx = owner_fleet_ctx();
        for filter in ["", "e/n", "-/n", "/y", "/y test"] {
            ctx.filter_text = filter.to_string();
            ctx.recompute_filtered_aliases();
            let totals = owner_totals(
                ctx.filtered_aliases
                    .iter()
                    .map(|alias| ctx.owner_digests.get(alias)),
            );
            let numbers: Vec<_> = ctx
                .filtered_aliases
                .iter()
                .filter_map(|alias| ctx.owner_digests.get(alias))
                .map(owner_numbers)
                .collect();
            assert_eq!(totals.visible, ctx.filtered_aliases.len(), "{filter:?}");
            assert_eq!(totals.pending, totals.visible - numbers.len(), "{filter:?}");
            assert_eq!(totals.test, numbers.iter().map(|n| n.test).sum::<usize>());
            assert_eq!(
                totals.decide,
                numbers.iter().map(|n| n.decide).sum::<usize>()
            );
            assert_eq!(totals.fix, numbers.iter().map(|n| n.fix).sum::<usize>());
            assert_eq!(
                totals.closeable,
                numbers.iter().map(|n| n.closeable).sum::<usize>()
            );
            assert_eq!(
                totals.with_work,
                numbers
                    .iter()
                    .filter(|n| super::super::owner::has_owner_work(n))
                    .count()
            );
        }
        // The two fleet texts of the D-11 truth for the filtered subsets.
        for (filter, expected) in [
            (
                "/y",
                "You: test 40 (8 close) \u{b7} decide 5 \u{b7} fix 11 \u{b7} 11 of 11 projects",
            ),
            (
                "/y test",
                "You: test 40 (8 close) \u{b7} decide 2 \u{b7} fix 5 phases \u{b7} 6 of 6 projects",
            ),
        ] {
            ctx.filter_text = filter.to_string();
            ctx.recompute_filtered_aliases();
            let rows = render_dashboard_cells(&ctx, 120, 20);
            assert!(
                summary_row(&rows).starts_with(expected),
                "{filter:?}: {:?}",
                summary_row(&rows)
            );
        }
    }

    #[test]
    fn the_summary_reads_loading_until_a_digest_arrives() {
        let mut ctx = owner_fleet_ctx();
        ctx.owner_digests.clear();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        assert!(summary_row(&rows).starts_with("You: Loading..."));
    }

    #[test]
    fn a_fleet_without_owner_work_reads_a_dim_dot() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut ctx = ctx_with_aliases(&["alpha", "bravo"]);
        owe(&mut ctx, "alpha", OwnerDigest::default());
        owe(&mut ctx, "bravo", OwnerDigest::default());
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
        let screen = NormalScreen::new();
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(&screen, frame, area, &ctx);
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let row: String = (0..120)
            .map(|x| buffer.cell((x, 18)).unwrap().symbol().to_string())
            .collect();
        assert!(row.starts_with("You: \u{b7}"), "{row:?}");
        let dot = buffer.cell((5, 18)).unwrap();
        assert_eq!(dot.symbol(), "\u{b7}");
        assert!(dot.modifier.contains(Modifier::DIM));
        assert!(!buffer
            .cell((0, 18))
            .unwrap()
            .modifier
            .contains(Modifier::DIM));
        assert!(buffer
            .cell((0, 18))
            .unwrap()
            .modifier
            .contains(Modifier::BOLD));
    }

    #[test]
    fn the_i_key_opens_the_inbox_screen() {
        let mut ctx = owner_fleet_ctx();
        let mut screen = NormalScreen::new();
        let action = screen.handle_key(KeyCode::Char('i'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Push(_)));
        assert!(ctx.status_message.is_none(), "`i` shows no message");
        let action = screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert!(
            matches!(action, ScreenAction::None),
            "a bare y stays unbound"
        );
    }

    #[test]
    fn esc_and_q_leave_the_inbox_with_the_dashboard_unchanged() {
        for leave in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut ctx = owner_fleet_ctx();
            let mut screen = NormalScreen::new();
            screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
            let before = (
                ctx.selected_alias(),
                ctx.sort_mode,
                ctx.filter_text.clone(),
                ctx.filtered_aliases.clone(),
            );
            let ScreenAction::Push(mut inbox) =
                screen.handle_key(KeyCode::Char('i'), KeyModifiers::NONE, &mut ctx)
            else {
                panic!("`i` must push the inbox");
            };
            let action = inbox.handle_key(leave, KeyModifiers::NONE, &mut ctx);
            assert!(matches!(action, ScreenAction::Pop), "{leave:?}");
            let after = (
                ctx.selected_alias(),
                ctx.sort_mode,
                ctx.filter_text.clone(),
                ctx.filtered_aliases.clone(),
            );
            assert_eq!(before, after, "{leave:?}");
        }
    }

    #[test]
    fn the_summary_line_takes_no_color() {
        let ctx = owner_fleet_ctx();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        for (symbol, fg) in &rows[rows.len() - 2] {
            assert_eq!(*fg, Color::Reset, "summary cell {symbol:?}");
        }
    }

    #[test]
    fn sort_and_filter_by_owner_work_at_120() {
        let mut ctx = owner_fleet_ctx();
        let order = |ctx: &AppContext| -> Vec<String> {
            let text = rendered_text(&render_dashboard_cells(ctx, 120, 20));
            let mut seen: Vec<(usize, String)> = ctx
                .project_states
                .keys()
                .filter_map(|alias| {
                    text.iter()
                        .position(|row| row.contains(alias.as_str()))
                        .map(|y| (y, alias.clone()))
                })
                .collect();
            seen.sort();
            seen.into_iter().map(|(_, alias)| alias).collect()
        };
        ctx.sort_mode = SortMode::AttentionFirst;
        ctx.recompute_filtered_aliases();
        assert_eq!(
            order(&ctx),
            [
                "fir-sync",
                "alder-api",
                "birch-cli",
                "cedar-web",
                "dune-app",
                "elm-shop",
                "kale-triple",
                "lime-debug",
                "maple-mixed",
                "nettle-old",
                "oak-flat",
                "gum-tool",
                "holly-pics",
                "iris-blocked",
                "juno-pending",
            ]
        );

        ctx.filter_text = "/y".to_string();
        ctx.recompute_filtered_aliases();
        let listed = order(&ctx);
        assert_eq!(listed.len(), 11);
        for hidden in ["gum-tool", "holly-pics", "iris-blocked", "juno-pending"] {
            assert!(!listed.iter().any(|a| a == hidden), "{hidden} is hidden");
        }

        ctx.filter_text = "/y bogus".to_string();
        ctx.recompute_filtered_aliases();
        assert!(order(&ctx).is_empty(), "no project row renders");
        let rows = render_dashboard_cells(&ctx, 120, 20);
        assert!(summary_row(&rows).starts_with("You: \u{b7}"), "{rows:?}");
    }

    #[test]
    fn below_100_columns_the_dashboard_ignores_owner_digests() {
        let loaded = owner_fleet_ctx();
        let mut bare = owner_fleet_ctx();
        bare.owner_digests.clear();
        for width in [60u16, 80, 99] {
            let with = rendered_text(&render_dashboard_cells(&loaded, width, 20));
            let without = rendered_text(&render_dashboard_cells(&bare, width, 20));
            assert_eq!(with, without, "byte-identical at {width}");
            assert!(
                !with.iter().any(|line| line.contains("You")),
                "no You header at {width}"
            );
        }
        let wide = rendered_text(&render_dashboard_cells(&loaded, 100, 20));
        assert!(wide.iter().any(|line| line.contains("You")));
    }

    #[test]
    fn the_you_column_shows_every_fleet_cell_at_100_120_and_140() {
        let ctx = owner_fleet_ctx();
        for width in [100u16, 120, 140] {
            let rows = render_dashboard_cells(&ctx, width, 20);
            for (alias, expected) in FLEET_CELLS {
                let row = row_with(&rows, alias);
                assert_eq!(
                    you_cell_text(&rows, row),
                    expected,
                    "{alias} at width {width}"
                );
            }
        }
    }

    #[test]
    fn sc1_the_three_closeable_test_projects_read_legibly_at_120() {
        let ctx = owner_fleet_ctx();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        for (alias, form) in [
            ("alder-api", "test 3 \u{2192} closes 1"),
            ("birch-cli", "test 10 \u{2192} closes 4"),
            ("dune-app", "test 12 \u{2192} closes 3"),
        ] {
            let row = row_with(&rows, alias);
            assert_eq!(you_cell_text(&rows, row), form, "{alias} is unclipped");
        }
        // Every non-blank value starts in the same column.
        let (start, _) = you_span(&rows);
        for (alias, expected) in FLEET_CELLS {
            if expected.is_empty() {
                continue;
            }
            let row = row_with(&rows, alias);
            let first = expected.chars().next().unwrap().to_string();
            assert_eq!(row[start].0, first, "{alias} starts at column {start}");
        }
    }

    #[test]
    fn sc2_blocked_and_archived_only_projects_show_no_lane_text() {
        let ctx = owner_fleet_ctx();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        let blocked = you_cell_text(&rows, row_with(&rows, "iris-blocked"));
        let archived = you_cell_text(&rows, row_with(&rows, "holly-pics"));
        assert_eq!(blocked, "\u{b7}");
        assert_eq!(archived, "\u{b7} (+3 old)");
        for cell in [blocked, archived] {
            for word in ["test", "decide", "fix"] {
                assert!(!cell.contains(word), "{cell:?} holds {word}");
            }
        }
    }

    #[test]
    fn the_you_cell_is_quiet_on_every_row_color() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let ctx = owner_fleet_ctx();
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).expect("terminal");
        let screen = NormalScreen::new();
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(&screen, frame, area, &ctx);
            })
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        let (start, end) = you_span(&rows);

        let mut row_colors = std::collections::HashSet::new();
        for (alias, expected) in FLEET_CELLS {
            let y = rows
                .iter()
                .position(|r| find_in_row(r, alias).is_some())
                .expect("row") as u16;
            // The status cell's row color shows on the alias column's text.
            let alias_x = find_in_row(&rows[y as usize], alias).unwrap() as u16;
            row_colors.insert(format!("{:?}", buffer.cell((alias_x, y)).unwrap().fg));
            if expected.is_empty() {
                continue;
            }
            let dim_expected = expected == "\u{b7}" || expected == "\u{b7} (+3 old)";
            for x in start..end {
                let cell = buffer.cell((x as u16, y)).unwrap();
                if cell.symbol().trim().is_empty() {
                    continue;
                }
                assert_eq!(
                    cell.fg,
                    Color::Reset,
                    "{alias} cell {x} {:?}",
                    cell.symbol()
                );
                if dim_expected {
                    assert!(
                        cell.modifier.contains(Modifier::DIM),
                        "{alias} {:?} is dim",
                        cell.symbol()
                    );
                }
            }
            if expected == "decide 1 (+2 old)" {
                let old_x = start + expected.find('(').unwrap();
                assert!(buffer
                    .cell((old_x as u16, y))
                    .unwrap()
                    .modifier
                    .contains(Modifier::DIM));
            }
        }
        assert!(
            row_colors.len() >= 3,
            "the fleet must cover several row colors, got {row_colors:?}"
        );
    }

    #[test]
    fn a_project_without_a_digest_has_a_blank_you_cell() {
        let ctx = owner_fleet_ctx();
        let rows = render_dashboard_cells(&ctx, 120, 20);
        let juno = row_with(&rows, "juno-pending");
        assert_eq!(you_cell_text(&rows, juno), "");
        let (start, end) = you_span(&rows);
        assert!(juno[start..end].iter().all(|(s, _)| s == " "));
    }

    /// WR-01 (D-09): a project whose folder or `.planning/` is gone shows no owner
    /// value, even with an older digest still in the map. Its `You` cell is blank
    /// (never the clean `·`), it has no owner rank, `/y` skips it, and the summary
    /// neither counts it nor reports it loading.
    #[test]
    fn a_missing_project_shows_no_owner_value() {
        for presence in [ProjectPresence::FolderMissing, ProjectPresence::NoPlanning] {
            let mut ctx = owner_fleet_ctx();
            ctx.project_states.get_mut("cedar-web").unwrap().presence = presence;
            ctx.recompute_filtered_aliases();
            let rows = render_dashboard_cells(&ctx, 120, 20);
            let cedar = row_with(&rows, "cedar-web");
            assert_eq!(you_cell_text(&rows, cedar), "", "{presence:?}");
            assert!(
                summary_row(&rows).starts_with(
                    "You: test 34 (8 close) \u{b7} decide 5 \u{b7} fix 7 \u{b7} 10 of 14 projects \u{b7} 1 loading"
                ),
                "{presence:?}: {:?}",
                summary_row(&rows)
            );
            assert!(!ctx.owner_work_matches("cedar-web", None), "{presence:?}");
            ctx.filter_text = "/y".to_string();
            ctx.recompute_filtered_aliases();
            assert!(
                !ctx.filtered_aliases.iter().any(|a| a == "cedar-web"),
                "{presence:?}"
            );

            // Absent data never reads as the clean dot: a gone project with an
            // empty digest stays blank too.
            ctx.filter_text.clear();
            ctx.owner_digests
                .insert("cedar-web".to_string(), OwnerDigest::default());
            ctx.recompute_filtered_aliases();
            let rows = render_dashboard_cells(&ctx, 120, 20);
            assert_eq!(you_cell_text(&rows, row_with(&rows, "cedar-web")), "");
        }
    }

    #[test]
    fn test_dashboard_columns_header_and_width_counts_match() {
        // Header vector and width vector must stay the same length at every
        // tier, with Status always at index 2 — the invariant that keeps the
        // per-row cell vector in `render_main` from drifting out of step.
        for width in [200u16, 120, 100, 99, 80, 79, 60, 59, 40, 20] {
            let (headers, widths) = dashboard_columns(width);
            assert_eq!(
                headers.len(),
                widths.len(),
                "header/width count mismatch at width {}",
                width
            );
            assert_eq!(
                headers[2], "Status",
                "Status not at index 2 at width {}",
                width
            );
        }
    }

    #[test]
    fn test_status_column_renders_all_five_stages_from_44_to_200() {
        // The gap: a fully-verified project and a mid-pipeline project must
        // never render an identical Status cell. Sweep every supported width.
        let mut clipped: Vec<u16> = Vec::new();
        for width in 44u16..=200 {
            let rows = render_dashboard_rows(width, vec![pipeline_row()]);
            if !rows[0].contains(PIPELINE) {
                clipped.push(width);
            }
        }
        assert!(
            clipped.is_empty(),
            "Status column clipped at widths {:?}",
            clipped
        );
    }

    #[test]
    fn test_status_column_not_clipped_at_reproduced_widths() {
        // The eleven widths the verifier and the code reviewer independently
        // reproduced as clipping the trailing `V`, plus 59, 86 and 120 as
        // controls. Named for the reproduction so the gap traces to this test.
        const REPRODUCED: [u16; 11] = [60, 61, 62, 63, 66, 80, 81, 82, 83, 84, 85];
        const CONTROLS: [u16; 3] = [59, 86, 120];

        for width in REPRODUCED.iter().chain(CONTROLS.iter()) {
            let rows = render_dashboard_rows(*width, vec![pipeline_row()]);
            assert!(
                rows[0].contains(PIPELINE),
                "width {} clipped the pipeline: {:?}",
                width,
                rows[0]
            );
        }
    }

    #[test]
    fn test_status_column_aligns_with_plain_status_text() {
        // The pipeline cell must begin at the same buffer column as a sibling
        // plain-text Status value, at the default 80-column terminal.
        let mut plain_row = pipeline_row();
        plain_row[2] = Line::from("executing");

        let rows = render_dashboard_rows(80, vec![pipeline_row(), plain_row]);

        let pipeline_at = rows[0]
            .find(PIPELINE)
            .expect("pipeline present in the rendered row");
        let plain_at = rows[1]
            .find("executing")
            .expect("plain status present in the rendered row");
        assert_eq!(
            pipeline_at, plain_at,
            "pipeline starts at {} but plain status starts at {}",
            pipeline_at, plain_at
        );
    }

    #[test]
    fn a_badged_row_and_an_unbadged_row_keep_every_later_column_aligned() {
        // D-24's reason for the "at most one badge" rule, asserted where it is
        // observable: whatever badge a row wins, the alias cell consumes the
        // same allocation and every column after it starts at the same buffer
        // column as an unbadged row's. Badge stacking is what would break this.
        let mut badged = pipeline_row();
        badged[0] = Line::from(vec![
            Span::styled(BADGE_DRIVEN, Style::default().fg(Color::Magenta)),
            Span::raw("proj"),
        ]);
        let mut flagged = pipeline_row();
        flagged[0] = Line::from(vec![
            Span::styled(BADGE_NEEDS_HUMAN, Style::default().fg(Color::Red)),
            Span::raw("proj"),
        ]);

        let rows = render_dashboard_rows(80, vec![pipeline_row(), badged, flagged]);

        // Column offsets, not byte offsets: a badged row is no longer pure
        // ASCII, and `\u{29EB}` is three bytes wide but one cell wide. Every
        // badge glyph is East-Asian-Width narrow, so one buffer cell is one
        // char and a char count *is* the column.
        fn column_of(row: &str, needle: &str) -> usize {
            let byte = row
                .find(needle)
                .unwrap_or_else(|| panic!("{needle:?} missing from rendered row {row:?}"));
            row[..byte].chars().count()
        }

        let phase_at: Vec<usize> = rows
            .iter()
            .map(|row| column_of(row, "14 ui-fixes"))
            .collect();
        assert_eq!(
            phase_at[0], phase_at[1],
            "a driven-badged row shifted the Phase column"
        );
        assert_eq!(
            phase_at[0], phase_at[2],
            "a needs-human-badged row shifted the Phase column"
        );

        // And the badge occupies exactly the two leading cells of the alias
        // cell, so the alias text itself is indented identically by either rank.
        let alias_at: Vec<usize> = rows.iter().map(|row| column_of(row, "proj")).collect();
        assert_eq!(alias_at[1], alias_at[0] + 2);
        assert_eq!(alias_at[2], alias_at[0] + 2);
    }

    #[test]
    fn test_dashboard_table_with_no_rows_renders_header() {
        // Zero registered projects must still lay out the header, at all
        // three tiers, without panicking.
        for width in [80u16, 60, 40] {
            let lines = render_dashboard_interior(width, Vec::new());
            assert!(
                lines[0].contains("Status"),
                "Status header missing at width {}: {:?}",
                width,
                lines[0]
            );
        }
    }

    // --- OBS-07 / D-25: the sort toggle, its indicator, and the filter ----

    #[test]
    fn s_toggles_the_sort_mode_and_confirms_with_the_pinned_copy() {
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "bravo"]);

        assert_eq!(
            ctx.sort_mode,
            SortMode::Alphabetical,
            "alphabetical must stay the default: a dashboard whose row order \
             changes under the cursor mid-run is the regression D-25 names"
        );

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert_eq!(ctx.sort_mode, SortMode::AttentionFirst);
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Sort: attention first"),
            "the non-default mode must be announced, not silently entered"
        );
        assert!(ctx.needs_redraw);

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert_eq!(ctx.sort_mode, SortMode::Alphabetical);
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Sort: alphabetical")
        );
    }

    #[test]
    fn the_sort_indicator_renders_only_in_the_non_default_mode() {
        // Asserted on the built spans rather than a rendered buffer: a missing
        // indicator and one clipped off the end of the row look identical once
        // painted.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha"]);

        let quiet = summary_spans(&ctx);
        assert!(
            !spans_text(&quiet).contains("sort"),
            "the default mode must render nothing — a permanent \
             `sort: alphabetical` label is noise: {:?}",
            spans_text(&quiet)
        );

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        let loud = summary_spans(&ctx);
        let indicator = loud
            .iter()
            .find(|s| s.content.contains("sort:"))
            .expect("the non-default mode must be visible in the summary row");
        assert_eq!(indicator.content.as_ref(), "sort: attention");
        assert_eq!(indicator.style.fg, Some(Color::Cyan));
        assert!(
            !spans_text(&loud).contains("alphabetical"),
            "there is no label for the default mode anywhere"
        );

        // ...and toggling back removes it again.
        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert!(!spans_text(&summary_spans(&ctx)).contains("sort"));
    }

    #[test]
    fn a_needs_human_filter_with_a_term_narrows_to_the_matching_needs_human_rows() {
        // `/x/h` — the term still applies across every column, so this is
        // "matches x AND needs a human".
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "xenon", "xylo"]);
        pause(&mut ctx, "alpha");
        pause(&mut ctx, "xenon");

        search(&mut screen, &mut ctx, "x/h");

        assert_eq!(ctx.filter_text, "x/h", "the prompt's `/` is not stored");
        assert_eq!(
            ctx.filtered_aliases,
            vec!["xenon".to_string()],
            "alpha needs a human but does not match the term; xylo matches the \
             term but needs nobody"
        );
    }

    #[test]
    fn a_bare_needs_human_filter_yields_every_needs_human_project() {
        // `//h` — the all-rows form, which falls out of the existing `/term/x`
        // grammar with no special case because an empty term matches everything.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "xenon", "xylo"]);
        pause(&mut ctx, "alpha");
        pause(&mut ctx, "xenon");

        search(&mut screen, &mut ctx, "/h");

        assert_eq!(ctx.filter_text, "/h");
        assert_eq!(
            ctx.filtered_aliases,
            vec!["alpha".to_string(), "xenon".to_string()],
            "every needs-human project, still in alphabetical order"
        );
    }

    #[test]
    fn a_needs_human_filter_matching_nothing_leaves_an_empty_list_and_no_panic() {
        // Zero-one-many: the empty result is the one a fleet spends most of its
        // time in — nobody is waiting on the user — so it must be the calm case.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "bravo"]);

        search(&mut screen, &mut ctx, "/h");

        assert!(ctx.filtered_aliases.is_empty());
        assert_eq!(
            ctx.table_state.selected(),
            None,
            "an empty list selects nothing rather than a dangling index"
        );
        assert_eq!(ctx.selected_alias(), None);

        // Every key that acts on a selection must be a no-op here.
        for code in [
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Down,
            KeyCode::Up,
            KeyCode::Enter,
            KeyCode::Char('s'),
        ] {
            press(&mut screen, &mut ctx, code);
            assert_eq!(ctx.selected_alias(), None, "{code:?} invented a selection");
        }
    }

    #[test]
    fn a_project_that_is_both_driven_and_needs_human_appears_exactly_once() {
        // The two new badge conditions are independent, so a project can hold
        // both. It is still one row, under either form of the filter.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["other", "solo"]);
        drive(&mut ctx, "solo");
        pause(&mut ctx, "solo");
        assert_eq!(
            row_badge(&ctx, "solo"),
            Some(DRIVEN_BADGE),
            "both conditions hold, and exactly one badge renders"
        );

        search(&mut screen, &mut ctx, "/h");
        assert_eq!(ctx.filtered_aliases, vec!["solo".to_string()]);

        press(&mut screen, &mut ctx, KeyCode::Esc);
        search(&mut screen, &mut ctx, "s/h");
        assert_eq!(ctx.filtered_aliases, vec!["solo".to_string()]);
    }

    #[test]
    fn an_attention_sort_keeps_the_cursor_on_the_same_alias_when_a_run_finishes() {
        // The mitigation that makes `AttentionFirst` safe rather than actively
        // dangerous (D-25). Without it, a run finishing re-ranks its project,
        // the row moves, and the next keystroke acts on a project the user
        // never chose. The logic lives in `screens/mod.rs`, but the failure the
        // user experiences is a dashboard failure, so it is asserted here.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "mid", "zebra"]);
        drive(&mut ctx, "zebra");

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert_eq!(
            ctx.filtered_aliases,
            vec!["zebra".to_string(), "alpha".to_string(), "mid".to_string()],
            "the driven project sorts first, the rest stay alphabetical"
        );

        // Put the cursor on the driven project.
        press(&mut screen, &mut ctx, KeyCode::Up);
        assert_eq!(ctx.selected_alias().as_deref(), Some("zebra"));
        assert_eq!(ctx.table_state.selected(), Some(0));

        // The run finishes and the rows are recomputed.
        ctx.view_cache
            .get_mut("zebra")
            .expect("driven above")
            .launcher_marker = None;
        ctx.recompute_filtered_aliases();

        assert_eq!(
            ctx.filtered_aliases,
            vec!["alpha".to_string(), "mid".to_string(), "zebra".to_string()],
            "the re-rank really did move the row"
        );
        assert_eq!(
            ctx.selected_alias().as_deref(),
            Some("zebra"),
            "the cursor is pinned to the alias, not to the index"
        );
        assert_eq!(
            ctx.table_state.selected(),
            Some(2),
            "index 0 would now be `alpha` — a project the user never chose"
        );
    }

    // --- 260916-vqz: `b` opens the Backlog tab ---------------------------

    /// A context with one registered project whose `.planning/phases/` really
    /// holds one backlog item, plus the `TempDir` that owns those files.
    ///
    /// [`ctx_with_aliases`] hardcodes `/nonexistent/<alias>` as every project's
    /// path, so any test that needs the backlog parser to find something has to
    /// overwrite that entry — and hold the returned `TempDir` for the whole
    /// test, or the directory is removed before the reader looks at it (the
    /// lesson [`make_planning`]'s doc comment already records).
    fn ctx_with_backlog(alias: &str) -> (AppContext, TempDir) {
        let td = TempDir::new().unwrap();
        let item_dir = td.path().join(".planning/phases/999.1-queue-editor");
        fs::create_dir_all(&item_dir).unwrap();
        fs::write(
            item_dir.join("999.1-BACKLOG.md"),
            "# Queue editor and reorder\n\nMake the queue reorderable.\n",
        )
        .unwrap();

        let mut ctx = ctx_with_aliases(&[alias]);
        ctx.config
            .projects
            .get_mut(alias)
            .expect("the fixture registered this alias")
            .path = td.path().to_path_buf();
        (ctx, td)
    }

    /// The tracer: one key, the whole way to loaded rows.
    ///
    /// Driven through the real `handle_key` rather than through the constructor
    /// it calls, because a test that calls the constructor directly cannot
    /// catch a key that was never bound.
    #[test]
    fn b_on_the_dashboard_opens_the_detail_screen_on_a_populated_backlog_tab() {
        let (mut ctx, _td) = ctx_with_backlog("proj");
        let mut screen = NormalScreen::new();

        let action = screen.handle_key(KeyCode::Char('b'), KeyModifiers::NONE, &mut ctx);

        match action {
            ScreenAction::Push(pushed) => assert_eq!(
                pushed.name(),
                DetailScreen::NAME,
                "`b` must open the detail screen, not some other screen"
            ),
            _ => panic!("`b` with a project selected must push the detail screen"),
        }
        assert_eq!(
            ctx.detail_sub_view_per_project.get("proj"),
            Some(&DetailSubView::Backlog),
            "the pushed screen must already be parked on Backlog, not on \
             whatever tab was last active for this project"
        );
        assert!(
            !ctx.view_cache
                .get("proj")
                .expect("the tab switch must have created this project's cache")
                .backlog_items
                .is_empty(),
            "landing on the tab is not the feature — the tab has to be \
             POPULATED on first paint"
        );
    }

    /// The property that survives the Backlog arm being rewritten: `b` and `3`
    /// must load through the same code, so whatever one reads, the other reads.
    ///
    /// A count-only comparison would be satisfied by two empty vectors, which is
    /// precisely the broken state 260916-vr0 fixed — so the non-emptiness is
    /// asserted here too.
    #[test]
    fn b_and_the_3_key_reach_the_backlog_through_one_load_path() {
        let (mut via_b, _td_b) = ctx_with_backlog("proj");
        let mut dashboard = NormalScreen::new();
        dashboard.handle_key(KeyCode::Char('b'), KeyModifiers::NONE, &mut via_b);

        let (mut via_3, _td_3) = ctx_with_backlog("proj");
        let mut detail = DetailScreen::new("proj".to_string());
        detail.handle_key(KeyCode::Char('3'), KeyModifiers::NONE, &mut via_3);

        assert_eq!(
            via_b.detail_sub_view_per_project.get("proj"),
            via_3.detail_sub_view_per_project.get("proj"),
            "both entry paths must record the same sub-view"
        );

        let names = |ctx: &AppContext| -> Vec<String> {
            ctx.view_cache
                .get("proj")
                .map(|cache| {
                    cache
                        .backlog_items
                        .iter()
                        .map(|item| item.dir_name.as_raw_for_logic_only().to_string())
                        .collect()
                })
                .unwrap_or_default()
        };
        let from_b = names(&via_b);
        assert!(
            !from_b.is_empty(),
            "two empty vectors compare equal — this test must not be \
             satisfiable by both paths being broken"
        );
        assert_eq!(
            from_b,
            names(&via_3),
            "`b` and `3` must read the same items, in the same order"
        );
    }

    /// `b` is alias-scoped like every other dashboard key that acts on a row.
    #[test]
    fn b_with_no_project_selected_does_nothing() {
        let mut ctx = ctx_with_aliases(&[]);
        let mut screen = NormalScreen::new();

        let action = screen.handle_key(KeyCode::Char('b'), KeyModifiers::NONE, &mut ctx);

        assert!(
            matches!(action, ScreenAction::None),
            "with nothing selected there is no project to open"
        );
        assert!(
            ctx.detail_sub_view_per_project.is_empty(),
            "no per-project sub-view may be recorded for a project that was \
             never selected"
        );
    }

    // --- quick-260922-hdh: registered folders that are gone ---------------

    /// Render the dashboard through the real [`Screen::render`] into a
    /// `TestBackend` and return every terminal row as `(symbol, fg)` cells.
    ///
    /// Cells, not a joined string: the border glyph is multi-byte, so a byte
    /// offset into a joined row would not be a column. Text is located by cell
    /// column with [`find_in_row`].
    fn render_dashboard_cells(
        ctx: &AppContext,
        width: u16,
        height: u16,
    ) -> Vec<Vec<(String, Color)>> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("TestBackend terminal");
        let screen = NormalScreen::new();
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(&screen, frame, area, ctx);
            })
            .expect("draw the dashboard");
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        let cell = buffer.cell((x, y)).expect("cell inside the buffer");
                        (cell.symbol().to_string(), cell.fg)
                    })
                    .collect()
            })
            .collect()
    }

    /// The starting column of `text` in `row`, matching one char per cell.
    fn find_in_row(row: &[(String, Color)], text: &str) -> Option<usize> {
        let want: Vec<String> = text.chars().map(|c| c.to_string()).collect();
        (0..row.len().saturating_sub(want.len() - 1))
            .find(|&x| want.iter().enumerate().all(|(i, w)| row[x + i].0 == *w))
    }

    /// Every rendered terminal row as plain text (borders included).
    fn rendered_text(cells: &[Vec<(String, Color)>]) -> Vec<String> {
        cells
            .iter()
            .map(|row| row.iter().map(|(symbol, _)| symbol.as_str()).collect())
            .collect()
    }

    /// A dashboard context holding the parsed sentriq-shaped fixture.
    fn sentriq_ctx(planning: &std::path::Path) -> AppContext {
        let mut ctx = ctx_with_aliases(&["sentriq"]);
        ctx.project_states
            .insert("sentriq".to_string(), parse_project_state(planning));
        ctx
    }

    /// Debug session `workstreams-not-surfaced`: a project with parallel
    /// workstreams must SHOW them — each workstream's milestone and the phase it
    /// is working — at every layout width.
    ///
    /// The workstreams used to reach the screen only as a trailing `[2 ws]`
    /// count appended after the root's phase label. sentriq's root label is 54
    /// cells wide and the Phase column is a percentage of the terminal, so the
    /// count was clipped off at every ordinary width and no workstream milestone
    /// or phase was drawn anywhere. The fixture is sentriq's layout: see
    /// [`crate::state_reader::workstreams::write_sentriq_workstreams_fixture`].
    #[test]
    fn sentriq_parallel_workstreams_are_drawn_with_their_milestone_and_active_phase() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let ctx = sentriq_ctx(&planning);

        for width in [60u16, 80, 120, 200] {
            let text = rendered_text(&render_dashboard_cells(&ctx, width, 20)).join("\n");
            assert!(
                text.contains("v0.14 P26"),
                "at {width} columns the v0.14 workstream's milestone and ACTIVE phase (26, \
                 the live milestone.lock claim) are not drawn:\n{text}"
            );
            assert!(
                text.contains("v0.13 P22"),
                "at {width} columns the v0.13 workstream's milestone and phase are not \
                 drawn:\n{text}"
            );
        }
    }

    /// A flat project parked at `phase_complete` (no workstreams).
    fn flat_complete_state() -> ProjectState {
        ProjectState {
            status: "phase_complete".to_string(),
            ..Default::default()
        }
    }

    /// quick 261023-05j: the footer must not count a project `done` while one of
    /// its workstreams is still executing.
    #[test]
    fn ws_aggregate_footer_counts_sentriq_active_not_done() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );

        let mut ctx = ctx_with_aliases(&["flat", "sentriq"]);
        ctx.project_states
            .insert("flat".to_string(), flat_complete_state());
        ctx.project_states
            .insert("sentriq".to_string(), parse_project_state(&planning));
        let text = spans_text(&summary_spans(&ctx));
        assert!(text.contains("1 active"), "footer: {text}");
        assert!(text.contains("1 done"), "the flat project is done: {text}");

        let alone = sentriq_ctx(&planning);
        let text = spans_text(&summary_spans(&alone));
        assert!(text.contains("1 active"), "footer: {text}");
        assert!(!text.contains("done"), "sentriq must not be done: {text}");
    }

    /// quick 261023-05j: the row's alias cell takes the aggregate colour.
    #[test]
    fn ws_aggregate_row_colour_is_green_for_sentriq_and_dark_gray_for_flat_complete() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let mut ctx = ctx_with_aliases(&["flatproj", "sentriq"]);
        ctx.project_states
            .insert("flatproj".to_string(), flat_complete_state());
        ctx.project_states
            .insert("sentriq".to_string(), parse_project_state(&planning));

        let rows = render_dashboard_cells(&ctx, 120, 20);
        let sentriq = row_with(&rows, "sentriq");
        assert!(
            text_is_colored(sentriq, "sentriq", Color::Green),
            "sentriq's own line must be the Active colour"
        );
        let flat = row_with(&rows, "flatproj");
        assert!(text_is_colored(flat, "flatproj", Color::DarkGray));
    }

    /// The sentriq fixture, parsed, with an async-jobs manifest in the v0.14
    /// workstream when `external_job` is set.
    fn sentriq_state_with_job(external_job: bool) -> (TempDir, ProjectState) {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        // The shared fixture's v0.13 HANDOFF.json declares no `phase` or
        // `timestamp`, so the parser reads it as a CURRENT pause (written =
        // mtime, newer than STATE.md). Real sentriq's is behind the workstream's
        // current phase; declare phase 16 (< current_phase 20) so this fixture
        // carries a genuinely stale HANDOFF and only the async-jobs file differs.
        fs::write(
            planning
                .join("workstreams")
                .join("v0-13-public-beta")
                .join("HANDOFF.json"),
            "{\"phase\": \"16\", \"next_action\": \"verify\"}\n",
        )
        .unwrap();
        if external_job {
            let jobs = planning
                .join("workstreams")
                .join("v0-14-voice-assistant")
                .join("async-jobs");
            fs::create_dir_all(&jobs).unwrap();
            fs::write(jobs.join("job.json"), "{}").unwrap();
        }
        let state = parse_project_state(&planning);
        (td, state)
    }

    /// quick 261023-05j: a workstream waiting on an external job raises the
    /// badge, the attention-first rank and survives the `/h` filter.
    #[test]
    fn ws_aggregate_workstream_external_job_raises_badge_sort_and_filter() {
        let (_td, state) = sentriq_state_with_job(true);
        let ws = state
            .workstreams
            .iter()
            .find(|w| w.name == "v0-14-voice-assistant")
            .expect("v0.14 workstream");
        assert!(ws.state.external_job_waiting, "fixture sanity");
        assert!(!state.external_job_waiting, "the root itself is quiet");

        let mut ctx = ctx_with_aliases(&["alpha", "sentriq"]);
        ctx.project_states.insert("sentriq".to_string(), state);
        assert_eq!(row_badge(&ctx, "sentriq"), Some(NEEDS_HUMAN_BADGE));

        ctx.sort_mode = SortMode::AttentionFirst;
        ctx.recompute_filtered_aliases();
        assert_eq!(
            ctx.filtered_aliases,
            vec!["sentriq".to_string(), "alpha".to_string()]
        );

        let mut screen = NormalScreen::new();
        search(&mut screen, &mut ctx, "/h");
        assert_eq!(ctx.filtered_aliases, vec!["sentriq".to_string()]);
    }

    /// The control: a STALE workstream HANDOFF is not a pause, so with no
    /// async-jobs file the project raises nothing and sorts alphabetically.
    #[test]
    fn ws_aggregate_stale_workstream_handoff_does_not_raise_attention() {
        let (_td, state) = sentriq_state_with_job(false);
        let stale = state
            .workstreams
            .iter()
            .find(|w| w.name == "v0-13-public-beta")
            .expect("v0.13 workstream");
        assert!(!stale.state.paused, "a stale HANDOFF is not paused");

        let mut ctx = ctx_with_aliases(&["alpha", "sentriq"]);
        ctx.project_states.insert("sentriq".to_string(), state);
        assert_eq!(row_badge(&ctx, "sentriq"), None);

        ctx.sort_mode = SortMode::AttentionFirst;
        ctx.recompute_filtered_aliases();
        assert_eq!(
            ctx.filtered_aliases,
            vec!["alpha".to_string(), "sentriq".to_string()]
        );
    }

    /// quick-260926-16t: the dashboard `k/n phases` cell is
    /// `ProjectState::phase_progress()`, not the lagging `## Progress` table.
    #[test]
    fn ttbook_phase13_dashboard_row_counts_current_milestone_implementation() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::write_ttbook_phase13_fixture(&planning);
        let state = parse_project_state(&planning);
        // The bookkeeping still says 4 of 6; the cell must not.
        assert_eq!((state.completed_phases, state.total_phases), (4, 6));
        let progress = state.phase_progress();

        let mut ctx = ctx_with_aliases(&["ttbook"]);
        ctx.config.projects.get_mut("ttbook").unwrap().path = td.path().to_path_buf();
        ctx.project_states.insert("ttbook".to_string(), state);
        let rows = render_dashboard_cells(&ctx, 120, 12);
        let row = row_with(&rows, "ttbook");
        let want = format!("{}/{} phases", progress.done, progress.total);
        assert_eq!(want, "5/6 phases");
        assert!(find_in_row(row, &want).is_some(), "row lacks {want}");
        assert!(find_in_row(row, "4/6 phases").is_none());
    }

    /// The single rendered row holding `text`, as its cells.
    fn row_with<'a>(rows: &'a [Vec<(String, Color)>], text: &str) -> &'a [(String, Color)] {
        let hits: Vec<&Vec<(String, Color)>> = rows
            .iter()
            .filter(|r| find_in_row(r, text).is_some())
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "expected exactly one rendered row holding {text:?}"
        );
        hits[0]
    }

    /// Every cell of `text` in `row` is drawn with foreground `color`.
    fn text_is_colored(row: &[(String, Color)], text: &str, color: Color) -> bool {
        let x = find_in_row(row, text).expect("text is on the row");
        (x..x + text.chars().count()).all(|c| row[c].1 == color)
    }

    #[test]
    fn folder_presence_missing_folder_row_renders_red_end_to_end() {
        // A real project folder, parsed after it genuinely disappeared.
        let td = TempDir::new().unwrap();
        let vanished = td.path().join("vanished");
        fs::create_dir_all(vanished.join(".planning")).unwrap();
        fs::write(
            vanished.join(".planning").join("STATE.md"),
            "---\nstatus: executing\n---\n",
        )
        .unwrap();
        fs::remove_dir_all(&vanished).unwrap();

        let mut ctx = ctx_with_aliases(&["vanished", "intact"]);
        ctx.config.projects.get_mut("vanished").unwrap().path = vanished.clone();
        ctx.project_states.insert(
            "vanished".to_string(),
            parse_project_state(&vanished.join(".planning")),
        );

        let rows = render_dashboard_cells(&ctx, 100, 12);

        let gone = row_with(&rows, "vanished");
        assert!(
            find_in_row(gone, "(missing)").is_some(),
            "the row of a project whose folder is gone must read (missing)"
        );
        assert!(
            text_is_colored(gone, "vanished", Color::Red),
            "the alias of a missing project must be red"
        );
        assert!(
            text_is_colored(gone, "(missing)", Color::Red),
            "the (missing) marker must be red"
        );

        // Control: `intact` also has a nonexistent fixture path, but its state
        // came from `ProjectState::default()`, not a parse. Presence is decided
        // at parse time, never by a stat at render time.
        let intact = row_with(&rows, "intact");
        assert!(
            find_in_row(intact, "(missing)").is_none(),
            "a row whose state was not parsed as missing shows no marker"
        );
        assert!(
            !text_is_colored(intact, "intact", Color::Red),
            "a present project's alias must not be red"
        );
    }

    #[test]
    fn folder_presence_no_planning_row_renders_red_with_its_marker() {
        let mut ctx = ctx_with_aliases(&["bare"]);
        ctx.project_states.get_mut("bare").unwrap().presence = ProjectPresence::NoPlanning;

        let rows = render_dashboard_cells(&ctx, 100, 12);

        let bare = row_with(&rows, "bare");
        assert!(
            find_in_row(bare, "(no .planning)").is_some(),
            "a folder without .planning/ must read (no .planning)"
        );
        assert!(
            find_in_row(bare, "(missing)").is_none(),
            "a folder that exists must not read as missing"
        );
        assert!(
            text_is_colored(bare, "bare", Color::Red),
            "the alias of a folder without .planning/ must be red"
        );
    }

    #[test]
    fn folder_presence_filter_slash_missing_lists_only_missing_rows() {
        let mut ctx = ctx_with_aliases(&["vanished", "intact"]);
        ctx.project_states.get_mut("vanished").unwrap().presence = ProjectPresence::FolderMissing;
        ctx.recompute_filtered_aliases();

        search(&mut NormalScreen::new(), &mut ctx, "missing");

        assert_eq!(ctx.filtered_aliases, vec!["vanished".to_string()]);
    }

    // --- 25-04: the running-agents summary in the Status cell (D-C14) -------

    use crate::agents::waves::{AgentView, PlanRef};
    use crate::agents::{AgentLiveness, AgentRow};
    use crate::state_reader::phase_num::PhaseNum;

    /// The widths the Status-cell ladder is checked at; RESEARCH Pattern 6
    /// measured 13/13/13/13/19/25 at 60/80/100/120/160/200.
    const LADDER_WIDTHS: [u16; 5] = [60, 80, 120, 160, 200];

    /// One agent worktree row in `liveness`, attributed to plan `id`.
    fn agent_row(n: usize, liveness: AgentLiveness, id: Option<&str>) -> AgentRow {
        AgentRow {
            path: PathBuf::from(format!("/nonexistent/.claude/worktrees/agent-{n:08x}")),
            liveness,
            plan: id.and_then(PlanRef::from_id),
            ..Default::default()
        }
    }

    /// The observed 13-executor shape: wave 2 of 11, 8 of 35 plans done, 13
    /// executors live on phase 13. A literal, so fields later plans add to
    /// `AgentView` cannot break it.
    fn thirteen_executor_view() -> AgentView {
        AgentView {
            active_phase: PhaseNum::parse("13"),
            current_wave: Some(2),
            max_wave: Some(11),
            plan_total: 35,
            done: 8,
            running: 13,
            agents: (0..13)
                .map(|i| {
                    let id = format!("13-{:02}", i + 9);
                    agent_row(i, AgentLiveness::Live, Some(&id))
                })
                .collect(),
            ..Default::default()
        }
    }

    /// Render the real dashboard with row 0 selected, as the app does.
    fn render_selected(ctx: &mut AppContext, width: u16) -> Vec<Vec<(String, Color)>> {
        ctx.recompute_filtered_aliases();
        ctx.table_state.select(Some(0));
        render_dashboard_cells(ctx, width, 12)
    }

    /// The trimmed text of `row` between the `Status` and `Progress` headers'
    /// columns — measured from the rendered header, not from
    /// `status_column_cells`, so the two are independent.
    fn status_cell_text(rows: &[Vec<(String, Color)>], row: &[(String, Color)]) -> String {
        let header = row_with(rows, "Status");
        let start = find_in_row(header, "Status").expect("Status header");
        let end = find_in_row(header, "Progress").expect("Progress header");
        row[start..end]
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    /// The form `agent_summary_line` must pick: the first that fits.
    fn expected_form(view: &AgentView, cells: u16) -> String {
        view.summary_forms()
            .into_iter()
            .find(|f| Line::from(f.as_str()).width() <= usize::from(cells))
            .expect("some form fits")
    }

    fn line_text(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn status_column_cells_matches_the_rendered_status_column() {
        for width in [50u16, 60, 80, 100, 120, 160, 200] {
            let (headers, _) = dashboard_columns(width);
            let mut row: Vec<Line<'static>> = vec![Line::from("a"), Line::from("b")];
            row.push(Line::from("X".repeat(200)));
            row.extend((3..headers.len()).map(|_| Line::from("-")));

            let rendered = render_dashboard_interior_selecting(width, vec![row], Some(0));
            let data = &rendered[1];
            let run = data.split(|c| c != 'X').map(str::len).max().unwrap_or(0);
            assert_eq!(
                data.matches('X').count(),
                run,
                "the Status cell's X cells must be contiguous at width {width}: {data:?}"
            );
            assert_eq!(
                usize::from(status_column_cells(width)),
                run,
                "status_column_cells disagrees with the rendered column at width {width}: {data:?}"
            );
        }
    }

    #[test]
    fn the_agent_summary_is_a_whole_ladder_form_at_every_width() {
        let view = thirteen_executor_view();
        for width in LADDER_WIDTHS {
            let mut ctx = ctx_with_aliases(&["orbit"]);
            ctx.agent_views.insert("orbit".to_string(), view.clone());
            let rows = render_selected(&mut ctx, width);
            let row = row_with(&rows, "orbit");

            let want = expected_form(&view, status_column_cells(width));
            assert_eq!(
                status_cell_text(&rows, row),
                want,
                "width {width} must show one whole ladder form"
            );
            if width == 80 || width == 120 {
                assert_eq!(want, "w2/11 13run", "the common-case form at {width}");
            }
        }
    }

    #[test]
    fn a_form_exactly_as_wide_as_the_column_is_chosen() {
        let view = thirteen_executor_view();
        let forms = view.summary_forms();
        for (k, form) in forms.iter().enumerate() {
            let cells = u16::try_from(Line::from(form.as_str()).width()).expect("narrow");
            let exact = agent_summary_line(&view, cells).expect("the form fits exactly");
            assert_eq!(&line_text(&exact), form, "form {k} at exactly its width");

            let narrower = agent_summary_line(&view, cells - 1).map(|l| line_text(&l));
            assert_eq!(
                narrower,
                forms.get(k + 1).cloned(),
                "one cell narrower than form {k} must choose the next form"
            );
        }
    }

    #[test]
    fn a_row_without_active_agents_is_byte_identical() {
        let baseline = {
            let mut ctx = ctx_with_aliases(&["alpha", "beta"]);
            render_selected(&mut ctx, 120)
        };

        // A view with only `Unknown` rows has no summary form: the frame must
        // be the one the scan never touched.
        let mut ctx = ctx_with_aliases(&["alpha", "beta"]);
        let unknown_only = AgentView {
            agents: vec![
                agent_row(0, AgentLiveness::Unknown, None),
                agent_row(1, AgentLiveness::Unknown, Some("13-02")),
            ],
            ..Default::default()
        };
        assert!(unknown_only.summary_forms().is_empty());
        ctx.agent_views.insert("alpha".to_string(), unknown_only);
        assert_eq!(
            render_selected(&mut ctx, 120),
            baseline,
            "an Unknown-only view must not change a single cell"
        );

        // A project with no entry at all is unchanged while its neighbour
        // shows a summary.
        let mut ctx = ctx_with_aliases(&["alpha", "beta"]);
        ctx.agent_views
            .insert("alpha".to_string(), thirteen_executor_view());
        let with_neighbour = render_selected(&mut ctx, 120);
        assert_eq!(
            row_with(&with_neighbour, "beta"),
            row_with(&baseline, "beta"),
            "a row with no agent view must render exactly as before"
        );
        assert_ne!(
            row_with(&with_neighbour, "alpha"),
            row_with(&baseline, "alpha"),
            "control arm: the row with a view does change"
        );
    }

    #[test]
    fn the_stalled_form_replaces_the_status_cell() {
        let mut ctx = ctx_with_aliases(&["orbit"]);
        ctx.agent_views.insert(
            "orbit".to_string(),
            AgentView {
                agents: vec![
                    agent_row(0, AgentLiveness::Stalled, Some("13-02")),
                    agent_row(1, AgentLiveness::Stalled, None),
                ],
                ..Default::default()
            },
        );
        let rows = render_selected(&mut ctx, 120);
        let row = row_with(&rows, "orbit");
        assert_eq!(status_cell_text(&rows, row), "2 stalled");
        assert!(
            text_is_colored(row, "2 stalled", Color::Yellow),
            "the all-stalled form is yellow; its text carries the meaning"
        );
    }

    #[test]
    fn stalled_agents_are_yellow_whatever_follows_the_count() {
        use crate::agents::worktree_phases::{WorktreePhase, WorktreeStage};
        let drawn = |liveness| {
            let view = AgentView {
                agents: vec![agent_row(0, liveness, None), agent_row(1, liveness, None)],
                worktree_phases: vec![WorktreePhase {
                    id: "14".to_string(),
                    name: crate::text::Untrusted::from_untrusted_source("next".to_string()),
                    stage: WorktreeStage::Planned,
                    plans_done: 0,
                    plans_total: 1,
                    worktree: std::path::PathBuf::from("/wt/a"),
                    short_ref: crate::text::Untrusted::from_untrusted_source("a".to_string()),
                    state: crate::agents::unmerged::UnmergedState::AwaitingMerge,
                }],
                ..Default::default()
            };
            let line = super::agent_summary_line(&view, 60).expect("it fits");
            (line.to_string(), line.spans[0].style.fg)
        };
        assert_eq!(
            drawn(AgentLiveness::Stalled),
            (
                "2 stalled \u{2219} 1 wt phase".to_string(),
                Some(Color::Yellow)
            )
        );
        assert_eq!(
            drawn(AgentLiveness::Live),
            (
                "2 agents \u{2219} 1 wt phase".to_string(),
                Some(Color::Cyan)
            )
        );
    }

    #[test]
    fn the_agent_summary_replaces_a_milestone_complete_cell() {
        let mut ctx = ctx_with_aliases(&["orbit"]);
        let state = ctx.project_states.get_mut("orbit").expect("state");
        state.completed_phases = 3;
        state.total_phases = 3;
        state.milestone = "v1.0".to_string();

        let before = render_selected(&mut ctx, 120);
        assert_eq!(
            status_cell_text(&before, row_with(&before, "orbit")),
            "v1.0 Complete",
            "control arm: without agents the milestone cell renders"
        );

        ctx.agent_views
            .insert("orbit".to_string(), thirteen_executor_view());
        let after = render_selected(&mut ctx, 120);
        let row = row_with(&after, "orbit");
        assert_eq!(status_cell_text(&after, row), "w2/11 13run");
        assert!(text_is_colored(row, "w2/11 13run", Color::Cyan));
    }

    /// 25-07: `ctx_with_aliases(["orbit", "beta"])` with orbit milestone-complete.
    fn milestone_complete_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&["orbit", "beta"]);
        let state = ctx.project_states.get_mut("orbit").expect("state");
        state.completed_phases = 3;
        state.total_phases = 3;
        state.milestone = "v1.0".to_string();
        ctx
    }

    /// 25-07: the verdict the real public classifier gives an agent whose last
    /// activity is `age` old and whose lock is `lock_released`.
    fn classified(
        now: std::time::SystemTime,
        age: std::time::Duration,
        lock_released: Option<bool>,
    ) -> AgentLiveness {
        crate::agents::classify_liveness(
            Some(&crate::agents::adapters::Enrichment {
                last_activity: Some(now - age),
                lock_released,
                ..Default::default()
            }),
            false,
            now,
        )
    }

    /// 25-07: derive orbit's view from `rows` through the real wave model.
    fn orbit_view(ctx: &AppContext, rows: Vec<AgentRow>, now: std::time::SystemTime) -> AgentView {
        crate::agents::waves::derive(
            &crate::agents::ProjectAgents {
                rows,
                scanned_at: Some(now),
                ..Default::default()
            },
            ctx.project_states.get("orbit").expect("orbit state"),
        )
    }

    /// 25-07 (CR-01, AGENT-05): an aborted run's worktrees, three days silent,
    /// read `Ended` whatever their locks say, and a milestone-complete
    /// project's frame is byte-identical to the frame with no agent view.
    #[test]
    fn an_aged_out_orphan_leaves_the_status_cell_byte_identical() {
        use std::time::{Duration, SystemTime};

        let baselines: Vec<_> = [80u16, 120]
            .into_iter()
            .map(|w| render_selected(&mut milestone_complete_ctx(), w))
            .collect();

        let now = SystemTime::now();
        let three_days = Duration::from_secs(3 * 86_400);
        let released = classified(now, three_days, Some(true));
        let held = classified(now, three_days, Some(false));
        assert_eq!(released, AgentLiveness::Ended, "released lock, days stale");
        assert_eq!(held, AgentLiveness::Ended, "held lock, days stale");

        let mut ctx = milestone_complete_ctx();
        let view = orbit_view(
            &ctx,
            vec![
                agent_row(0, released, Some("13-02")),
                agent_row(1, held, None),
            ],
            now,
        );
        assert!(!view.is_active());
        assert_eq!(view.summary_forms(), Vec::<String>::new());
        ctx.agent_views.insert("orbit".to_string(), view);
        for (width, baseline) in [80u16, 120].into_iter().zip(&baselines) {
            let rows = render_selected(&mut ctx, width);
            assert_eq!(
                &rows, baseline,
                "an aged-out orphan must not change a single cell at {width}"
            );
            assert_eq!(
                status_cell_text(&rows, row_with(&rows, "orbit")),
                "v1.0 Complete"
            );
        }

        // Control arm: inside the bound a crashed run's alert still reaches
        // the cell, so the view is wired to it.
        let two_hours = Duration::from_secs(7_200);
        assert_eq!(
            classified(now, two_hours, Some(true)),
            AgentLiveness::Finished
        );
        let held = classified(now, two_hours, Some(false));
        assert_eq!(held, AgentLiveness::Stalled);
        let mut ctx = milestone_complete_ctx();
        let view = orbit_view(&ctx, vec![agent_row(1, held, None)], now);
        ctx.agent_views.insert("orbit".to_string(), view);
        let rows = render_selected(&mut ctx, 120);
        assert_eq!(
            status_cell_text(&rows, row_with(&rows, "orbit")),
            "1 stalled"
        );
    }

    /// 25-07 (CR-01): a released-lock orphan two hours silent reads `Finished`
    /// (inside the age bound), and `Finished` alone never switches the summary
    /// on, so the milestone-complete frame is byte-identical.
    #[test]
    fn a_finished_orphan_within_the_age_bound_leaves_the_status_cell_byte_identical() {
        use std::time::{Duration, SystemTime};

        let now = SystemTime::now();
        let finished = classified(now, Duration::from_secs(7_200), Some(true));
        assert_eq!(finished, AgentLiveness::Finished);

        let mut ctx = milestone_complete_ctx();
        let view = orbit_view(&ctx, vec![agent_row(0, finished, Some("13-02"))], now);
        assert!(!view.is_active());
        ctx.agent_views.insert("orbit".to_string(), view);
        for width in [80u16, 120] {
            let baseline = render_selected(&mut milestone_complete_ctx(), width);
            let rows = render_selected(&mut ctx, width);
            assert_eq!(
                rows, baseline,
                "a finished orphan must not change a single cell at {width}"
            );
            assert_eq!(
                status_cell_text(&rows, row_with(&rows, "orbit")),
                "v1.0 Complete"
            );
        }
    }

    /// 25-06 (D-C12, D-C14): three live code fixers that fixed an estimated
    /// five of 48 findings read as the compact fixer form in the 13-cell
    /// column and as the widest form — which keeps `fixed` — at 200.
    #[test]
    fn the_fixer_estimate_is_a_whole_ladder_form_at_80_120_and_200() {
        use crate::agents::fixers::FixerEstimate;
        use crate::text::Untrusted;

        let fixer = |n: usize| AgentRow {
            agent_type: Some(Untrusted::from_untrusted_source("gsd-code-fixer".into())),
            ..agent_row(n, AgentLiveness::Live, None)
        };
        let view = AgentView {
            agents: (0..3).map(fixer).collect(),
            fixers: Some(FixerEstimate {
                fixers: 3,
                phase: PhaseNum::parse("12"),
                fixed: Some(5),
                total: Some(48),
            }),
            ..Default::default()
        };
        for (width, want) in [
            (80u16, "3fix ~5/48"),
            (120, "3fix ~5/48"),
            (200, "3 fixers \u{2219} ~5/48 fixed"),
        ] {
            let mut ctx = ctx_with_aliases(&["orbit"]);
            ctx.agent_views.insert("orbit".to_string(), view.clone());
            let rows = render_selected(&mut ctx, width);
            let row = row_with(&rows, "orbit");
            assert_eq!(
                status_cell_text(&rows, row),
                want,
                "width {width} must show one whole fixer form"
            );
            assert_eq!(want, expected_form(&view, status_column_cells(width)));
            assert!(text_is_colored(row, want, Color::Cyan));
        }
    }

    /// U+2219 BULLET OPERATOR, the Status-cell separator, is one cell under
    /// `unicode-width`, which is what `Line::width` and ratatui's layout use.
    /// It is East Asian Width Neutral and present in Ubuntu Sans Mono and DejaVu
    /// Sans Mono. The earlier inference (keep U+00B7 MIDDLE DOT here) was
    /// reversed by quick 261111-ixj, because U+00B7 is East-Asian-Ambiguous and
    /// a fixed-width table cell must not hold an Ambiguous char.
    #[test]
    fn the_status_cell_separator_is_one_cell() {
        assert_eq!(Line::from("\u{2219}").width(), 1);
        assert_eq!(
            "\u{2219}".len(),
            3,
            "three bytes, one cell: never measure with len"
        );
    }

    #[test]
    fn a_chord_on_the_dashboard_runs_no_letter_key() {
        let mut ctx = ctx_with_aliases(&["alpha", "beta"]);
        ctx.table_state.select(Some(0));
        let mut screen = NormalScreen::new();
        for (key, modifiers) in [
            ('d', KeyModifiers::CONTROL),
            ('a', KeyModifiers::CONTROL),
            ('q', KeyModifiers::CONTROL),
            ('c', KeyModifiers::ALT),
        ] {
            let action = screen.handle_key(KeyCode::Char(key), modifiers, &mut ctx);
            assert!(matches!(action, ScreenAction::None), "{modifiers:?} {key}");
        }
        let action = screen.handle_key(KeyCode::Char('d'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Push(_)));
    }

    #[test]
    fn ctrl_u_and_ctrl_w_edit_the_search() {
        let mut ctx = ctx_with_aliases(&["alpha", "beta"]);
        let mut screen = NormalScreen::new();
        screen.searching = true;
        for key in "beta x".chars() {
            screen.handle_key(KeyCode::Char(key), KeyModifiers::NONE, &mut ctx);
        }
        assert!(ctx.filtered_aliases.is_empty());
        for (key, filter, shown) in [
            ('x', "beta x", vec![]),
            ('w', "beta ", vec![]),
            ('w', "", vec!["alpha", "beta"]),
        ] {
            screen.handle_key(KeyCode::Char(key), KeyModifiers::CONTROL, &mut ctx);
            assert_eq!(ctx.filter_text, filter);
            assert_eq!(ctx.filtered_aliases, shown);
        }
        ctx.filter_text = "beta".to_owned();
        ctx.recompute_filtered_aliases();
        assert_eq!(ctx.filtered_aliases, ["beta"]);
        screen.handle_key(KeyCode::Char('u'), KeyModifiers::CONTROL, &mut ctx);
        assert_eq!(ctx.filter_text, "");
        assert_eq!(ctx.filtered_aliases, ["alpha", "beta"]);
        assert_eq!(ctx.table_state.selected(), Some(0));
    }

    fn type_text(screen: &mut NormalScreen, ctx: &mut AppContext, text: &str) {
        for c in text.chars() {
            press(screen, ctx, KeyCode::Char(c));
        }
    }

    /// The drawn rows as text, borders included.
    fn drawn_at(ctx: &AppContext, width: u16, height: u16) -> Vec<String> {
        rendered_text(&render_dashboard_cells(ctx, width, height))
    }

    #[test]
    fn esc_in_the_search_keeps_the_selected_project() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie"]);
        let mut screen = NormalScreen::new();
        ctx.table_state.select(Some(2));
        press(&mut screen, &mut ctx, KeyCode::Char('/'));
        press(&mut screen, &mut ctx, KeyCode::Esc);
        assert!(!screen.searching);
        assert_eq!(ctx.selected_alias().as_deref(), Some("charlie"));

        press(&mut screen, &mut ctx, KeyCode::Char('/'));
        type_text(&mut screen, &mut ctx, "brav");
        assert_eq!(ctx.selected_alias().as_deref(), Some("bravo"));
        press(&mut screen, &mut ctx, KeyCode::Esc);
        assert_eq!(ctx.filtered_aliases.len(), 3);
        assert_eq!(ctx.selected_alias().as_deref(), Some("bravo"));
    }

    #[test]
    fn a_kept_filter_is_named_in_the_footer_and_esc_clears_it() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie"]);
        let mut screen = NormalScreen::new();
        search(&mut screen, &mut ctx, "charl");
        let rows = drawn_at(&ctx, 80, 12);
        assert!(rows[11].starts_with("filter: charl (1 of 3)"), "{rows:#?}");
        assert!(!rows.join("").contains("No project matches"), "{rows:#?}");

        press(&mut screen, &mut ctx, KeyCode::Esc);
        assert_eq!(ctx.filter_text, "");
        assert_eq!(ctx.filtered_aliases.len(), 3);
        assert_eq!(ctx.selected_alias().as_deref(), Some("charlie"));
        assert!(!drawn_at(&ctx, 80, 12)[11].contains("filter"));

        // Without a filter Esc does nothing.
        ctx.needs_redraw = false;
        let action = screen.handle_key(KeyCode::Esc, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert!(!ctx.needs_redraw);
    }

    #[test]
    fn a_filter_without_a_match_says_so() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo"]);
        let mut screen = NormalScreen::new();
        press(&mut screen, &mut ctx, KeyCode::Char('/'));
        type_text(&mut screen, &mut ctx, "zz");
        let typing = mouse_render(&screen, &ctx, 80, 12).join("\n");
        press(&mut screen, &mut ctx, KeyCode::Enter);
        let kept = mouse_render(&screen, &ctx, 80, 12).join("\n");
        for text in [&typing, &kept] {
            assert!(text.contains("No project matches zz"), "{text}");
            assert!(text.contains("[Esc]"), "{text}");
        }
        assert!(kept.contains("filter: zz (0 of 2)"), "{kept}");
        press(&mut screen, &mut ctx, KeyCode::Esc);
        assert_eq!(ctx.filtered_aliases.len(), 2);
        assert!(ctx.selected_alias().is_some());

        // Nothing registered is not a filter that matches nothing.
        let mut empty = ctx_with_aliases(&[]);
        press(&mut screen, &mut empty, KeyCode::Char('/'));
        type_text(&mut screen, &mut empty, "zz");
        let text = mouse_render(&screen, &empty, 80, 12).join("\n");
        assert!(!text.contains("No project matches"), "{text}");
    }

    #[test]
    fn a_long_or_hostile_filter_is_escaped_and_cut_in_the_footer() {
        let mut ctx = ctx_with_aliases(&["alpha"]);
        ctx.filter_text = format!("\u{1b}[31m\u{202e}{}", "x".repeat(60));
        ctx.recompute_filtered_aliases();
        let rows = drawn_at(&ctx, 100, 12);
        let text = rows.join("\n");
        assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'));
        let shown = rows[11]
            .strip_prefix("filter: ")
            .and_then(|rest| rest.split(" (0 of 1)").next())
            .expect("the filter");
        assert_eq!(Span::raw(shown).width(), 20, "{shown:?}");
        assert!(shown.ends_with('\u{2026}'), "{shown:?}");
    }

    /// 15 projects: 5 active, 3 blocked, 2 idle and 5 done.
    fn footer_fleet() -> AppContext {
        let names: Vec<String> = (0..15).map(|n| format!("proj-{n:02}")).collect();
        let mut ctx = ctx_with_aliases(&names.iter().map(String::as_str).collect::<Vec<_>>());
        for (n, name) in names.iter().enumerate() {
            ctx.project_states.get_mut(name).unwrap().status = match n {
                0..5 => "executing",
                5..8 => "blocked",
                8..10 => "ready to plan",
                _ => "complete",
            }
            .to_string();
        }
        ctx
    }

    #[test]
    fn the_footer_shows_the_sort_the_filter_and_the_help_at_every_width() {
        let mut ctx = footer_fleet();
        ctx.sort_mode = SortMode::AttentionFirst;
        let footer = |ctx: &AppContext, width| drawn_at(ctx, width, 24).pop().unwrap();
        for filter in ["", "proj"] {
            ctx.filter_text = filter.to_string();
            ctx.recompute_filtered_aliases();
            for width in [80, 100, 160] {
                let row = footer(&ctx, width);
                for part in ["sort: attention", "[?]help", "[q]uit"] {
                    assert!(row.contains(part), "{width} {filter:?}: {row}");
                }
                assert_eq!(
                    row.starts_with("filter: proj (15 of 15)"),
                    !filter.is_empty(),
                    "{width}: {row}"
                );
            }
        }
        ctx.filter_text.clear();
        ctx.recompute_filtered_aliases();
        let row = footer(&ctx, 100);
        for part in ["15 projects", "5 active", "3 blocked", "2 idle", "5 done"] {
            assert!(row.contains(part), "{row}");
        }
        assert!(
            footer(&ctx, 160)
                .ends_with("[/]search  [Tab]session  [?]help  [a]dd  [c]reate  [d]el  [q]uit"),
            "a wide terminal keeps every key"
        );
        // The keys go one by one, the least needed first.
        assert!(
            footer(&ctx, 115).contains("[a]dd  [q]uit"),
            "{}",
            footer(&ctx, 115)
        );
        // What does not fit even then is left out whole, with a mark.
        let narrow = footer(&ctx, 50);
        assert!(
            narrow.starts_with("sort: attention  15 projects \u{2026}"),
            "{narrow}"
        );
        assert!(narrow.ends_with("[?]help  [q]uit"), "{narrow}");
    }

    #[test]
    fn the_footer_counts_have_the_colors_of_their_rows_and_add_up() {
        let mut ctx = footer_fleet();
        for alias in ["proj-03", "proj-04"] {
            ctx.project_states.get_mut(alias).unwrap().status = "whatever".to_string();
        }
        ctx.project_states.remove("proj-00");
        ctx.loads.failed.insert("proj-00".to_string());
        for alias in ["proj-01", "proj-02"] {
            ctx.project_states.remove(alias);
            ctx.loads.pending.insert(alias.to_string());
        }
        ctx.project_states.get_mut("proj-05").unwrap().status = "executing".to_string();
        let spans = summary_spans(&ctx);
        let mut sum = 0;
        for (word, number, color) in [
            ("active", 1, category_color(&StatusCategory::Active)),
            ("blocked", 2, category_color(&StatusCategory::Blocked)),
            ("idle", 2, category_color(&StatusCategory::Idle)),
            ("done", 5, category_color(&StatusCategory::Complete)),
            ("unknown", 2, category_color(&StatusCategory::Unknown)),
            ("failed", 1, Color::Red),
            ("loading", 2, Color::DarkGray),
        ] {
            let span = spans
                .iter()
                .find(|span| span.content.contains(word))
                .unwrap_or_else(|| panic!("no {word}: {:?}", spans_text(&spans)));
            assert_eq!(span.content.trim(), format!("{number} {word}"));
            assert_eq!(span.style.fg, Some(color), "{word}");
            sum += number;
        }
        assert_eq!(sum, ctx.config.projects.len());
    }

    #[test]
    fn an_error_replaces_the_footer_but_not_that_of_the_search() {
        use crate::ui::screens::tests::{assert_error_footer, drawn};
        let mut ctx = ctx_with_aliases(&["demo"]);
        let mut screen = NormalScreen::new();
        assert_error_footer(&screen, &mut ctx);

        ctx.error_message = Some("the disk is full".to_owned());
        screen.searching = true;
        ctx.filter_text = "dem".to_owned();
        let (rows, _) = drawn(&screen, &ctx);
        assert!(!screen.shows_error());
        assert!(rows[23].contains("dem"), "{rows:?}");
        assert!(!rows.join("").contains("the disk is full"), "{rows:?}");
    }

    // ── Mouse (quick 260926-dyf) ────────────────────────────────────────

    /// Render `screen` into a `w`x`h` TestBackend, as the app does, and return
    /// the rows as text.
    fn mouse_render(screen: &NormalScreen, ctx: &AppContext, w: u16, h: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("TestBackend terminal");
        terminal
            .draw(|frame| screen.render(frame, frame.area(), ctx))
            .expect("draw");
        let buf = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
            .collect()
    }

    // ── Installed GSD (quick 260926-j0a) ────────────────────────────────

    fn with_gsd_install(
        runtime: crate::state_reader::gsd_install::InstallRuntime,
        scope: crate::state_reader::gsd_install::InstallScope,
        version: &str,
    ) -> crate::state_reader::gsd_install::GsdInstallStatus {
        use crate::state_reader::gsd_install::*;
        GsdInstallStatus::Found(DetectedInstall {
            runtime,
            scope,
            gsd_core_dir: PathBuf::from("/not/drawn"),
            version: InstalledVersion::Parsed(GsdVersion::parse(version).expect("fixture")),
        })
    }

    #[test]
    fn dashboard_border_warns_when_a_gsd_install_is_newer() {
        use crate::state_reader::config_json::GSD_CORE_SYNCED_TREE_VERSION;
        use crate::state_reader::gsd_install::{GsdVersion, InstallRuntime, InstallScope};
        let major = GsdVersion::parse(GSD_CORE_SYNCED_TREE_VERSION)
            .unwrap()
            .major
            + 1;
        let (low, high) = (format!("{major}.0.0"), format!("{major}.2.0"));
        let mut ctx = mouse_ctx(3);
        let states = &mut ctx.project_states;
        states.get_mut("proj00").unwrap().gsd_install =
            with_gsd_install(InstallRuntime::Claude, InstallScope::Global, &low);
        states.get_mut("proj01").unwrap().gsd_install =
            with_gsd_install(InstallRuntime::Codex, InstallScope::ProjectLocal, &high);

        let rows = mouse_render(&NormalScreen::new(), &ctx, 120, 20);
        let top = &rows[0];
        assert!(top.contains(" GSD Manager "), "{top:?}");
        assert!(
            top.contains(&format!(
                "GSD {high} newer than synced {GSD_CORE_SYNCED_TREE_VERSION}"
            )),
            "the HIGHEST newer version is named: {top:?}"
        );
        assert!(!rows.join("\n").contains("/not/drawn"));
    }

    #[test]
    fn dashboard_border_is_unchanged_without_a_newer_gsd_install() {
        use crate::state_reader::config_json::GSD_CORE_SYNCED_TREE_VERSION;
        use crate::state_reader::gsd_install::{InstallRuntime, InstallScope};
        let plain = mouse_render(&NormalScreen::new(), &mouse_ctx(3), 120, 20);

        let mut ctx = mouse_ctx(3);
        let states = &mut ctx.project_states;
        states.get_mut("proj00").unwrap().gsd_install = with_gsd_install(
            InstallRuntime::Claude,
            InstallScope::Global,
            GSD_CORE_SYNCED_TREE_VERSION,
        );
        states.get_mut("proj01").unwrap().gsd_install =
            with_gsd_install(InstallRuntime::Codex, InstallScope::ProjectLocal, "0.1.0");
        let rows = mouse_render(&NormalScreen::new(), &ctx, 120, 20);
        assert!(rows[0].contains(" GSD Manager "), "{:?}", rows[0]);
        assert_eq!(
            rows, plain,
            "no Newer install: the dashboard is byte-identical"
        );
    }

    fn mouse_aliases(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("proj{i:02}")).collect()
    }

    fn mouse_ctx(n: usize) -> AppContext {
        let names = mouse_aliases(n);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut ctx = ctx_with_aliases(&refs);
        ctx.table_state.select(Some(0));
        ctx
    }

    fn click(column: u16, row: u16) -> MouseInput {
        MouseInput::Click {
            column,
            row,
            double: false,
        }
    }

    #[test]
    fn mouse_dashboard_click_selects_the_row_under_the_pointer() {
        let mut ctx = mouse_ctx(5);
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let region = screen.table_region.get().expect("the table was drawn");
        let centre = region.rect.x + region.rect.width / 2;

        let action = screen.handle_mouse(click(centre, region.rect.y + 2), &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(ctx.table_state.selected(), Some(2));
        let rows = mouse_render(&screen, &ctx, 100, 30);
        assert!(
            rows[usize::from(region.rect.y + 2)].contains("> proj02"),
            "the clicked row is the highlighted one: {:?}",
            rows[usize::from(region.rect.y + 2)]
        );

        // The header row and the footer are inert.
        screen.handle_mouse(click(centre, region.rect.y - 1), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(2));
        screen.handle_mouse(click(centre, 29), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(2));
    }

    /// A project with parallel workstreams is several terminal rows tall, and
    /// the click hit test used to assume one row per project: every click below
    /// such a project selected the project ABOVE the one under the pointer.
    #[test]
    fn mouse_click_below_a_project_with_workstreams_selects_the_project_under_the_pointer() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        let mut ctx = ctx_with_aliases(&["sentriq", "tail"]);
        ctx.project_states
            .insert("sentriq".to_string(), parse_project_state(&planning));
        ctx.recompute_filtered_aliases();
        ctx.table_state.select(Some(0));
        assert_eq!(ctx.filtered_aliases, ["sentriq", "tail"]);

        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let region = screen.table_region.get().expect("the table was drawn");
        let col = region.rect.x + 4;

        // sentriq's own line and its two workstream lines all hit sentriq.
        for dy in 0..3 {
            screen.handle_mouse(click(col, region.rect.y + dy), &mut ctx);
            assert_eq!(
                ctx.table_state.selected(),
                Some(0),
                "line {dy} of the sentriq row must select sentriq"
            );
        }
        // The fourth line is `tail`.
        screen.handle_mouse(click(col, region.rect.y + 3), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(1));
        let rows = mouse_render(&screen, &ctx, 100, 30);
        assert!(
            rows[usize::from(region.rect.y + 3)].contains("> tail"),
            "the clicked row is the highlighted one: {:?}",
            rows[usize::from(region.rect.y + 3)]
        );
        // Below the last project there is nothing to hit.
        screen.handle_mouse(click(col, region.rect.y + 4), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(1));
        assert!(!screen.mouse_row_armed, "a miss disarms the double-click");
    }

    /// Past the cap the last line counts the rest instead of the rows growing
    /// without bound; at exactly the cap every workstream is listed.
    #[test]
    fn workstreams_past_the_cap_end_in_an_overflow_line() {
        use crate::state_reader::workstreams::WorkstreamState;

        let mut state = ProjectState {
            workstreams: (0..6)
                .map(|i| WorkstreamState {
                    name: format!("ws{i}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let text = |lines: &[(Line<'static>, Line<'static>)]| -> Vec<String> {
            lines
                .iter()
                .map(|(phase, _)| phase.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect()
        };

        assert_eq!(workstream_line_count(Some(&state)), MAX_WORKSTREAM_LINES);
        let lines = workstream_lines(&state, chrono::Utc::now());
        assert_eq!(lines.len(), MAX_WORKSTREAM_LINES);
        assert_eq!(
            text(&lines),
            ["ws ws0", "ws ws1", "ws ws2", "ws +3 more"],
            "3 listed + an overflow line standing for the other 3"
        );

        state.workstreams.truncate(MAX_WORKSTREAM_LINES);
        let lines = workstream_lines(&state, chrono::Utc::now());
        assert_eq!(text(&lines), ["ws ws0", "ws ws1", "ws ws2", "ws ws3"]);
    }

    /// A project without workstreams is exactly the one row it always was.
    #[test]
    fn a_project_without_workstreams_is_one_row_tall() {
        let state = ProjectState::default();
        assert_eq!(workstream_line_count(Some(&state)), 0);
        assert_eq!(workstream_line_count(None), 0);
        assert!(workstream_lines(&state, chrono::Utc::now()).is_empty());
        assert_eq!(row_height(0), 1);
        assert_eq!(row_height(3), 4);
    }

    #[test]
    fn mouse_dashboard_double_click_opens_the_first_clicks_row() {
        let mut ctx = mouse_ctx(5);
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let region = screen.table_region.get().expect("the table was drawn");
        let (col, row) = (region.rect.x + 4, region.rect.y + 2);

        screen.handle_mouse(click(col, row), &mut ctx);
        let action = screen.handle_mouse(
            MouseInput::Click {
                column: col,
                row,
                double: true,
            },
            &mut ctx,
        );
        match action {
            ScreenAction::Push(pushed) => assert_eq!(pushed.name(), DetailScreen::NAME),
            _ => panic!("a double-click on a row must open its detail view"),
        }
        assert_eq!(ctx.table_state.selected(), Some(2));

        // A double whose first click hit the header is a single click.
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let header = region.rect.y - 1;
        screen.handle_mouse(click(col, header), &mut ctx);
        let action = screen.handle_mouse(
            MouseInput::Click {
                column: col,
                row: header,
                double: true,
            },
            &mut ctx,
        );
        assert!(
            matches!(action, ScreenAction::None),
            "no Enter without an armed row"
        );
    }

    #[test]
    fn mouse_dashboard_wheel_moves_and_clamps() {
        let mut ctx = mouse_ctx(3);
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let region = screen.table_region.get().expect("the table was drawn");
        let wheel = |down| MouseInput::Wheel {
            column: region.rect.x + 3,
            row: region.rect.y,
            down,
        };

        screen.handle_mouse(wheel(true), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(1));
        screen.handle_mouse(wheel(true), &mut ctx);
        screen.handle_mouse(wheel(true), &mut ctx);
        assert_eq!(
            ctx.table_state.selected(),
            Some(2),
            "the wheel stops at the last row"
        );
        for _ in 0..4 {
            screen.handle_mouse(wheel(false), &mut ctx);
        }
        assert_eq!(
            ctx.table_state.selected(),
            Some(0),
            "the wheel stops at the first row"
        );

        // Over the footer: nothing.
        screen.handle_mouse(
            MouseInput::Wheel {
                column: 5,
                row: 29,
                down: true,
            },
            &mut ctx,
        );
        assert_eq!(ctx.table_state.selected(), Some(0));
    }

    #[test]
    fn mouse_dashboard_keeps_its_scroll_offset() {
        let mut ctx = mouse_ctx(40);
        ctx.table_state.select(Some(30));
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 20);
        let region = screen.table_region.get().expect("the table was drawn");
        assert!(region.offset > 0, "row 30 of 40 needs a scrolled table");

        screen.handle_mouse(click(region.rect.x + 4, region.rect.y), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(region.offset));
        let rows = mouse_render(&screen, &ctx, 100, 20);
        let after = screen.table_region.get().expect("the table was drawn");
        assert_eq!(
            after.offset, region.offset,
            "the click must not scroll the table"
        );
        assert!(
            rows[usize::from(region.rect.y)].contains(&format!("> proj{:02}", region.offset)),
            "the clicked project is still under the pointer: {:?}",
            rows[usize::from(region.rect.y)]
        );
    }

    #[test]
    fn mouse_dashboard_ignores_the_mouse_while_searching() {
        let mut ctx = mouse_ctx(5);
        let mut screen = NormalScreen::new();
        mouse_render(&screen, &ctx, 100, 30);
        let region = screen.table_region.get().expect("the table was drawn");
        press(&mut screen, &mut ctx, KeyCode::Char('/'));
        assert!(screen.searching);
        let before = ctx.table_state.selected();
        screen.handle_mouse(click(region.rect.x + 4, region.rect.y + 2), &mut ctx);
        screen.handle_mouse(
            MouseInput::Wheel {
                column: region.rect.x + 4,
                row: region.rect.y,
                down: true,
            },
            &mut ctx,
        );
        assert_eq!(ctx.table_state.selected(), before);
    }

    /// Sets `alias`'s launcher-run marker as the 20-tick scan would.
    fn mark(ctx: &mut AppContext, alias: &str, class: Option<MarkerClass>) {
        ctx.view_cache
            .entry(alias.to_string())
            .or_default()
            .launcher_marker = Some(crate::ui::screens::driver_run::LauncherMarker {
            class,
            any_live: matches!(
                class,
                Some(MarkerClass::Driven | MarkerClass::Stale | MarkerClass::Parked)
            ),
        });
    }

    /// A stale project sorts first (it needs attention) while its badge is `⬖`, and an
    /// unknown project gets `◊` without moving: a failed probe is not a call for a human.
    #[test]
    fn launcher_marker_attention_first_sorts_a_stale_project_first_and_unknown_not_at_all() {
        let mut ctx = ctx_with_aliases(&["alpha", "mike", "zulu"]).with_experimental(true);
        ctx.sort_mode = SortMode::AttentionFirst;
        mark(&mut ctx, "zulu", Some(MarkerClass::Stale));
        mark(&mut ctx, "mike", Some(MarkerClass::Unknown));
        assert_eq!(row_badge(&ctx, "zulu"), Some(STALE_BADGE));
        assert_eq!(row_badge(&ctx, "mike"), Some(UNKNOWN_BADGE));
        assert!(ctx.needs_attention_for("zulu"));
        assert!(!ctx.needs_attention_for("mike"), "unknown never counts");
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["zulu".to_string(), "alpha".to_string(), "mike".to_string()]
        );

        // Crashed and parked count; a healthy driven run does not.
        mark(&mut ctx, "mike", Some(MarkerClass::Crashed));
        mark(&mut ctx, "alpha", Some(MarkerClass::Parked));
        assert!(ctx.needs_attention_for("mike") && ctx.needs_attention_for("alpha"));
        assert_eq!(row_badge(&ctx, "alpha"), Some(NEEDS_HUMAN_BADGE));
        assert_eq!(row_badge(&ctx, "mike"), Some(CRASHED_BADGE));
        mark(&mut ctx, "zulu", Some(MarkerClass::Driven));
        assert!(!ctx.needs_attention_for("zulu"));
        assert_eq!(row_badge(&ctx, "zulu"), Some(DRIVEN_BADGE));
    }

    /// With the experimental flag off no cached marker reaches the badge, the filter
    /// or the sort, whatever an earlier scan stored.
    #[test]
    fn launcher_marker_flag_off_hides_the_badge_the_attention_flag_and_the_sort() {
        let mut ctx = ctx_with_aliases(&["alpha", "zulu"]).with_experimental(false);
        ctx.sort_mode = SortMode::AttentionFirst;
        mark(&mut ctx, "zulu", Some(MarkerClass::Crashed));
        assert_eq!(row_badge(&ctx, "zulu"), None);
        assert!(!ctx.needs_attention_for("zulu"));
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["alpha".to_string(), "zulu".to_string()]
        );
    }

    /// Before the first scan lands (no marker at all) and with a scan that found no
    /// launcher runs, the badge falls through to the legacy ranks.
    #[test]
    fn launcher_marker_no_marker_and_an_empty_marker_fall_through_to_the_legacy_ranks() {
        let mut ctx = ctx_with_aliases(&["alpha"]).with_experimental(true);
        assert_eq!(row_badge(&ctx, "alpha"), None, "loading: nothing guessed");
        mark(&mut ctx, "alpha", None);
        assert_eq!(row_badge(&ctx, "alpha"), None, "empty: no new glyph");
        ctx.project_states
            .entry("alpha".to_string())
            .or_default()
            .paused = true;
        assert_eq!(
            row_badge(&ctx, "alpha"),
            Some(NEEDS_HUMAN_BADGE),
            "the legacy ranks answer as before"
        );
    }
}
