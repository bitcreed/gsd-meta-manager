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
    /// Kept across frames: a fresh offset would scroll a clicked row out from under the pointer.
    table_offset: Cell<usize>,
    /// Body rows drawn last frame (no header), for click hit tests; `None` when no table was drawn.
    table_region: Cell<Option<ListRegion>>,
    /// The whole outer block, for the wheel.
    table_area: Cell<Option<Rect>>,
    /// Terminal rows per project in `filtered_aliases` order: workstreams add lines, so hit tests
    /// cannot assume one.
    table_row_heights: RefCell<Vec<u16>>,
    /// Set by a single click that selected a row; a double-click runs Enter only while it is set.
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

/// The declaration-order predecessor, so it must move whenever a variant is inserted into
/// `DiskStatus`.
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

// Badge glyphs are `&'static str` so file content can never reach a dashboard row. Each is a
// width-safe `crate::ui::glyphs::ALL` glyph plus a space (2 cells), which keeps the Alias column
// aligned.

/// Rank 3, driven and live (U+29EB). A triangle would read as the session pointer rotated.
pub(super) const BADGE_DRIVEN: &str = "\u{29EB} ";

/// Ranks 2 (parked run) and 4: waiting on a human (U+2762).
pub(super) const BADGE_NEEDS_HUMAN: &str = "\u{2762} ";

/// Rank 1: a run's lock is free while its file says running (U+2717). Only the lock probe raises
/// it: a false crash invites a relaunch over a live run.
pub(super) const BADGE_CRASHED: &str = "\u{2717} ";

/// Rank 5: live by its lock, heartbeat stale (U+2B16, half-filled).
pub(super) const BADGE_STALE: &str = "\u{2B16} ";

/// Rank 6: the lock probe failed (U+25CA).
pub(super) const BADGE_UNKNOWN: &str = "\u{25CA} ";

/// Rank 7: a non-stale HANDOFF (U+01C1). Not U+23F8: several terminals draw it 2 cells while
/// `unicode-width` says 1.
pub(super) const BADGE_PAUSED: &str = "\u{01C1} ";

/// Rank 8: blocked on an external job (U+25F7). Not U+23F3, which is East-Asian-Width Wide.
pub(super) const BADGE_EXTERNAL_JOB: &str = "\u{25F7} ";

/// Rank 9: an active Claude or Codex session (U+25BA).
pub(super) const BADGE_SESSION: &str = "\u{25BA} ";

/// The glyph stays `&'static str`, never `String`: that keeps file content off dashboard rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliasBadge {
    pub glyph: &'static str,
    pub color: Color,
    pub modifier: Modifier,
}

/// Named facts: positional bools are an ordering hazard at call sites.
#[derive(Debug, Clone, Copy, Default)]
struct BadgeInputs {
    needs_human: bool,
    /// `ProjectState::paused` — a non-empty HANDOFF that is not stale.
    is_paused: bool,
    external_job_waiting: bool,
    has_session: bool,
    /// Gated on the experimental flag by [`row_badge`]; `None` before the first scan, without runs,
    /// or with the flag off.
    launcher: Option<MarkerClass>,
}

/// At most one badge, first match wins: crashed, parked, driven and live, needs human, stale,
/// unknown, paused, external job, session. Shape, not color alone, tells them apart.
/// Paused and external job never show on the dashboard (`needs_human` covers them); the arms stay
/// because this is pure over its inputs.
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
        // Outranks everything: the user may be about to relaunch or trust a run that is not
        // running.
        Some(AliasBadge {
            glyph: BADGE_CRASHED,
            color: Color::Red,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Parked) {
        // A run stopped for a human, or live with a parked item.
        Some(AliasBadge {
            glyph: BADGE_NEEDS_HUMAN,
            color: Color::Red,
            modifier: bold,
        })
    } else if launcher == Some(MarkerClass::Driven) {
        Some(AliasBadge {
            glyph: BADGE_DRIVEN,
            color: Color::Magenta,
            modifier: bold,
        })
    } else if needs_human {
        // The legacy predicate alone, so a stale launcher project shows the stale badge and still
        // sorts first (`needs_attention_for`).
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
        Some(AliasBadge {
            glyph: BADGE_PAUSED,
            color: Color::Cyan,
            modifier: plain,
        })
    } else if external_job_waiting {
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

/// Separate from [`alias_badge`] so tests cover which state feeds which input. No string read from
/// disk is inspected.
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
        // The single gate for the driven surface on this screen: with the flag off no marker
        // reaches the badge or the attention sort. Gating each consumer gets half-applied.
        launcher: ctx
            .experimental
            .then(|| ctx.view_cache.get(alias))
            .flatten()
            .and_then(|cache| cache.launcher_marker)
            .and_then(|marker| marker.class),
    })
}

/// Shared by the dashboard and detail screens.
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

    // Gaps go only between stages, so the cell aligns with other Status values.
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

/// Five one-cell stages plus four two-cell gaps. The column must never be narrower, or the `V` is
/// clipped and a verified project looks mid-pipeline.
const STATUS_COLUMN_MIN_CELLS: u16 = 13;

/// Fits the widest normal form, `decide 99 \u{b7} fix 99 ph`.
const YOU_COLUMN_CELLS: u16 = 21;

/// `terminal_width` is the outer width, which picks the tier, while `Table` lays out over the inner
/// width (two cells narrower): hence a `Min` floor for Status, not a percentage. The `<60` tier
/// keeps percentages so Alias is not starved.
fn dashboard_columns(terminal_width: u16) -> (Vec<&'static str>, Vec<Constraint>) {
    if terminal_width >= 100 {
        // Status keeps its 13-cell floor and index 2.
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

/// Reruns the `Table` layout over [`dashboard_columns`], assuming the highlight column is reserved:
/// that under-estimates when nothing is selected, the safe direction. 0 when too narrow.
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

const DASHBOARD_STATUS_COLUMN: usize = 2;

/// One constant shared with [`status_column_cells`] so they cannot drift.
const DASHBOARD_HIGHLIGHT_SYMBOL: &str = "> ";

/// The widest [`crate::agents::waves::AgentView::summary_forms`] entry that fits, so nothing is
/// clipped mid-segment; `None` if none. Widths are cells, not `str::len`.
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

/// Past this the last line is `ws +N more`, so one project cannot push the others off screen.
const MAX_WORKSTREAM_LINES: usize = 4;

/// The one count both row height and cells derive from.
fn workstream_line_count(state: Option<&ProjectState>) -> usize {
    state.map_or(0, |s| s.workstreams.len().min(MAX_WORKSTREAM_LINES))
}

fn row_height(workstream_lines: usize) -> u16 {
    u16::try_from(1 + workstream_lines).unwrap_or(u16::MAX)
}

/// `(Phase cell, Status cell)` per workstream, or `ws +N more`. Third-party text, so it goes
/// through `render_for_terminal`.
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

/// [`ListRegion::row_at`] assumes one terminal row per item; workstream lines break that. `heights`
/// is in `filtered_aliases` order; blank space hits nothing.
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

/// `terminal_width` is the outer width; see [`dashboard_columns`].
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
     `.planning/`, the filter text in its search footer, in its normal footer \
     and in the table when nothing matches, and `ctx.status_message` in its \
     status footer or `ctx.error_message` in its place, wrapped, through \
     `super::error_footer`. The status message mixes this build's words with \
     values from projects, and any screen can set it, so it goes through \
     `render_for_terminal` where it is drawn. `row_badge`'s lookup keys off \
     the RAW alias while the cell beside it goes through \
     `render_for_terminal`. Fixture states: the dashboard, with owner work (a \
     hostile digest behind the hostile alias), with an error, with a status \
     message, with a kept filter, with a filter that matches nothing, and with \
     the search footer active.",
);

const SUMMARY_MIN_WIDTH: u16 = 100;
const SUMMARY_MIN_HEIGHT: u16 = 12;

/// Reads only in-memory digests.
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
            // Alphabetical stays the default: rows moving under the cursor during a run is a
            // regression. The recompute also re-pins the selection to the alias.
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
            // `i` resets the inbox's view state, so every visit starts on the first row.
            KeyCode::Char('i') => {
                ctx.inbox_view = Default::default();
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(super::inbox::InboxScreen::new()))
            }
            KeyCode::Char('M') => ScreenAction::ToggleMouseCapture,
            KeyCode::Enter => {
                if let Some(alias) = ctx.selected_alias() {
                    ctx.needs_redraw = true;
                    ScreenAction::Push(Box::new(DetailScreen::new(alias)))
                } else {
                    ScreenAction::None
                }
            }
            // Opens the detail screen on Backlog; dashboard-scoped. `switch_to_tab` records the
            // tab, so a later `Enter` returns there.
            KeyCode::Char('b') => {
                if let Some(alias) = ctx.selected_alias() {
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
        // Re-recorded every frame; a frame without a table leaves nothing clickable.
        self.table_region.set(None);
        self.table_area.set(None);
        self.table_row_heights.borrow_mut().clear();
        if area.width < 40 || area.height < 8 {
            let msg = Paragraph::new("Terminal too small. Resize to at least 40x8.")
                .alignment(Alignment::Center);
            frame.render_widget(msg, area);
            return;
        }

        // From 100 columns and 12 rows a one-row `You:` summary sits between main area and footer.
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

    fn spot(&self, ctx: &AppContext) -> Option<String> {
        Some(ctx.selected_alias().unwrap_or_default())
    }

    fn name(&self) -> &str {
        "normal"
    }

    /// Click selects, double-click opens the row the first click selected, the wheel steps and
    /// clamps. Ignored while the `/` search is being typed.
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
                ctx.recompute_filtered_aliases();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Enter => {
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
        // Warns on the border only when some project's gsd-core is newer than the synced version;
        // in-memory, no I/O.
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
            let inner = outer_block.inner(area);
            frame.render_widget(outer_block, area);

            let terminal_width = area.width;
            let status_cells = status_column_cells(terminal_width);

            // One clock reading per frame: every workstream's claim is judged
            // live or expired against the same instant.
            let now = chrono::Utc::now();

            let rows: Vec<Row> = ctx
                .filtered_aliases
                .iter()
                .map(|alias| {
                    let state = ctx.project_states.get(alias);

                    // No state means still loading, not unknown; a failed load leaves the cells
                    // blank beside `load failed`.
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

                    // Third-party text from `.planning/`: every cell is escaped with
                    // `crate::text::render_for_terminal` (controls and invisible formatting both);
                    // the raw value serves lookups and color.
                    let phase_cell: Span = match &texts.phase {
                        Some(label) => Span::raw(crate::text::render_for_terminal(label)),
                        None => missing.clone(),
                    };

                    let ws_lines = state.map(|s| workstream_lines(s, now)).unwrap_or_default();
                    let ws_height = ws_lines.len();
                    let (ws_phase_lines, ws_status_lines): (Vec<Line>, Vec<Line>) =
                        ws_lines.into_iter().unzip();
                    let phase_line: Text = Text::from(
                        std::iter::once(Line::from(phase_cell))
                            .chain(ws_phase_lines)
                            .collect::<Vec<_>>(),
                    );

                    // The same phase count as the Roadmap header, not the `## Progress` table.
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

                    // A project missing on disk is red (presence is decided at parse time, never
                    // stat here); else the color is the most active status across root and
                    // workstreams.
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

                    // The bookkeeping, not `phase_progress()`: "Milestone Complete" is GSD's own
                    // closing statement, not a count.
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

                    // While agents are reporting, their summary wins the Status cell, unless no
                    // form fits.
                    let agent_summary = ctx
                        .agent_views
                        .get(alias)
                        .and_then(|view| agent_summary_line(view, status_cells));
                    let status_cell: Line = if let Some(summary) = agent_summary {
                        summary
                    } else if is_milestone_complete {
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
                        // A phase the roadmap does not know has no stages, so the first unfinished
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

                    // `row_badge` gets the raw key, which is a lookup; the cell beside it shows the
                    // escaped form.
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
                        // `Span::raw`, not `Line`: `text.rs` deliberately does not implement
                        // `Into<Line>`, which would put ratatui under it.
                        None => Line::from(Span::raw(alias_read)),
                    };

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

            // For the click hit test: a project may be several rows tall.
            *self.table_row_heights.borrow_mut() = ctx
                .filtered_aliases
                .iter()
                .map(|alias| row_height(workstream_line_count(ctx.project_states.get(alias))))
                .collect();

            let table = dashboard_table(rows, terminal_width);

            // Seeded with last frame's offset, so a keyboard-scrolled list stays put and a clicked
            // row stays under the pointer.
            let mut table_state = ctx.table_state.with_offset(self.table_offset.get());
            frame.render_stateful_widget(table, inner, &mut table_state);
            self.table_offset.set(table_state.offset());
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
            // Escaped here and not where it is built: the message mixes our own words
            // with values from projects, and any screen can set it.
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

const PENDING_GLYPH: &str = crate::ui::glyphs::MIDLINE_ELLIPSIS;

/// The default sort mode renders nothing.
const SORT_INDICATOR: &str = "sort: attention";

/// Ordered so that what changes the list is cut last. Counts come only from `ProjectState`, never
/// agent prose: a fleet-wide fact must be telemetry, not testimony. The sort indicator shows only
/// in the non-default mode; add no `else`.
fn summary_spans(ctx: &AppContext) -> Vec<Span<'static>> {
    let all_count = ctx.config.projects.len();
    let (mut active, mut blocked, mut idle, mut complete, mut unknown) =
        (0usize, 0usize, 0usize, 0usize, 0usize);

    // Without a full state a project counts as loading, and in its summary status's category once
    // there.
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
    // Matching uses the raw filter text; only the echo is escaped.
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

/// Like `j`/`k` but clamped, not wrapping: a wheel flick must not cycle to the top.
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
    use crate::ui::screens::tests::ctx_with_aliases;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    /// Glyph and color spelled out rather than taken from production, so swapped ranks fail.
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
    /// Every badge glyph is in the width-safe registry (`crate::ui::glyphs::ALL`) plus a space and
    /// renders as 2 cells, or badged rows misalign.
    #[test]
    fn badge_glyphs_are_width_stable() {
        use crate::ui::glyphs as g;
        // Glyphs that must not return: Wide, emoji-default or East-Asian-Ambiguous.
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

    /// Marks `alias` driven: marker `Driven`, holding the run lock.
    fn drive(ctx: &mut AppContext, alias: &str) {
        ctx.view_cache
            .entry(alias.to_string())
            .or_default()
            .launcher_marker = Some(LauncherMarker {
            class: Some(MarkerClass::Driven),
            any_live: true,
        });
    }

    fn pause(ctx: &mut AppContext, alias: &str) {
        ctx.project_states
            .get_mut(alias)
            .expect("the fixture registered this alias")
            .paused = true;
    }

    pub(super) fn owe(ctx: &mut AppContext, alias: &str, digest: OwnerDigest) {
        ctx.owner_digests.insert(alias.to_string(), digest);
    }

    /// Drives the real key handler: calling helpers directly misses an unbound key or a missing
    /// recompute.
    fn press(screen: &mut NormalScreen, ctx: &mut AppContext, code: KeyCode) {
        screen.handle_key(code, KeyModifiers::NONE, ctx);
    }

    /// The leading `/` is the prompt and is not stored, so `//h` is the all-rows form.
    fn search(screen: &mut NormalScreen, ctx: &mut AppContext, text: &str) {
        press(screen, ctx, KeyCode::Char('/'));
        for c in text.chars() {
            press(screen, ctx, KeyCode::Char(c));
        }
        press(screen, ctx, KeyCode::Enter);
    }

    fn spans_text(spans: &[Span<'_>]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// Keep the returned TempDir alive.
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

    #[test]
    fn test_paused_project_shows_pause_badge_end_to_end() {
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

        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );

        // The live predicate counts `paused`, so the dashboard shows the red flag instead.
        assert!(crate::ui::screens::needs_human(&state));
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
    }

    #[test]
    fn a_per_session_handoff_shows_the_pause_badge_end_to_end() {
        // gsd-core v1.24.0 `/gsd-pause-work` writes `HANDOFF.<session_id>.json`: a pause on the
        // dashboard, while the router's `pause_recorded` stays false.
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
        assert!(crate::ui::screens::needs_human(&state));
        assert_eq!(
            alias_badge(BadgeInputs {
                needs_human: true,
                is_paused: state.paused,
                ..Default::default()
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
    }

    #[test]
    fn stale_handoff_raises_no_pause_badge_and_no_needs_human_end_to_end() {
        // STATE.md executing phase 13, HANDOFF.json for phase 12.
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
        assert!(!crate::ui::screens::needs_human(&state));
    }

    #[test]
    fn test_pause_badge_wins_over_session() {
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
        assert_eq!(
            alias_badge(BadgeInputs {
                is_paused: true,
                external_job_waiting: true,
                ..Default::default()
            }),
            Some(PAUSE_BADGE)
        );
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
        assert!(alias_badge(BadgeInputs::default()).is_none());
    }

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
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: Some(MarkerClass::Driven),
                is_paused: true,
                ..Default::default()
            }),
            Some(DRIVEN_BADGE),
            "driven outranks paused"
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
            "driven outranks every condition below it at once"
        );
    }

    #[test]
    fn the_needs_human_badge_outranks_an_active_session() {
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
        // Every badge is exactly 2 cells, so alias text is indented alike whatever rank wins.
        for badge in ALL_BADGES {
            assert_eq!(badge.glyph.chars().count(), 2, "{badge:?}");
            assert!(badge.glyph.ends_with(' '), "{badge:?}");
        }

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

        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: crashed,
                ..all_shipped
            }),
            Some(CRASHED_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: parked,
                ..all_shipped
            }),
            Some(NEEDS_HUMAN_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: driven,
                ..BadgeInputs::default()
            }),
            Some(DRIVEN_BADGE)
        );
        assert_eq!(
            alias_badge(BadgeInputs {
                launcher: driven,
                needs_human: true,
                ..BadgeInputs::default()
            }),
            Some(DRIVEN_BADGE)
        );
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

        assert!(DRIVEN_BADGE.modifier.contains(Modifier::BOLD));
        assert!(NEEDS_HUMAN_BADGE.modifier.contains(Modifier::BOLD));
        for badge in [PAUSE_BADGE, ASYNC_BADGE, SESSION_BADGE] {
            assert!(
                !badge.modifier.contains(Modifier::BOLD),
                "{badge:?} must not compete with the bold badges"
            );
        }
    }

    #[test]
    fn an_empty_registry_and_a_never_driven_project_both_yield_no_badge() {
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
        // A Codex session badges its project like a Claude one.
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
        // A driven badge for a run that is gone is spoofing: a marker with no class or a crashed
        // one must not light it.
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

    /// The hostile case: a marker is cached for a driven run, yet with the experimental surfaces
    /// off the driver must not be disclosed.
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

    /// Gating at the source also removes rank 1, so the sort is driver-free, not merely un-badged.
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

        ctx.experimental = true;
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["zulu".to_string(), "alpha".to_string()]
        );
    }

    /// `r`, `x` and `o` are unbound on the dashboard, flag on or off: the Driver tab owns `o` and
    /// `x`.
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

    fn rendered(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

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

    // Renders real frames through `dashboard_table`: testing the `Line` alone cannot see column
    // clipping.

    const PIPELINE: &str = "D  R  P  E  V";

    /// Only columns strictly inside the borders, so strings are ASCII and byte offsets equal
    /// columns.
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
        let height = row_count + 4;
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("TestBackend terminal");

        terminal
            .draw(|frame| {
                let area = frame.area();
                // The same block `render_main` builds: the tier comes from the outer width, columns
                // are laid out over the inner one.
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

    fn render_dashboard_rows(width: u16, rows: Vec<Vec<Line<'static>>>) -> Vec<String> {
        let mut lines = render_dashboard_interior(width, rows);
        lines.remove(0);
        lines
    }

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
        // A hard 13-cell floor, so percentage arithmetic cannot starve `compact_pipeline`.
        let (headers_80, widths_80) = dashboard_columns(80);
        assert_eq!(headers_80.len(), 5);
        assert_eq!(widths_80.len(), 5);
        assert_eq!(widths_80[2], Constraint::Min(STATUS_COLUMN_MIN_CELLS));

        let (headers_60, widths_60) = dashboard_columns(60);
        assert_eq!(headers_60.len(), 4);
        assert_eq!(widths_60.len(), 4);
        assert_eq!(widths_60[2], Constraint::Min(STATUS_COLUMN_MIN_CELLS));

        // The narrowest tier keeps percentages: it holds all stages from width 44, and a floor
        // would starve Alias.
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

    fn counts(test: usize, closeable: usize, decide: usize, fix_phases: usize) -> OwnerDigest {
        OwnerDigest {
            test,
            closeable_phases: closeable,
            decide,
            fix_phases,
            ..OwnerDigest::default()
        }
    }

    /// Synthetic 15-project fleet: `juno-pending` has no digest, `fir-sync` is paused; statuses and
    /// a missing folder vary the row colors.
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

    pub(super) fn you_cell_text(rows: &[Vec<(String, Color)>], row: &[(String, Color)]) -> String {
        let (start, end) = you_span(rows);
        row[start..end]
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    fn you_span(rows: &[Vec<(String, Color)>]) -> (usize, usize) {
        let header = row_with(rows, "Progress");
        let start = find_in_row(header, "You").expect("You header");
        let end = find_in_row(header, "Progress").expect("Progress header");
        (start, end)
    }

    #[test]
    fn the_you_tier_resolves_the_specified_column_widths() {
        // Alias, Phase, Status, You, Progress, Backlog.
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
        assert_eq!(dashboard_columns(99).0.len(), 5);
        assert_eq!(dashboard_columns(100).0.len(), 6);
    }

    const FLEET_SUMMARY: &str =
        "You: test 40 (8 close) \u{b7} decide 5 \u{b7} fix 11 \u{b7} 11 of 15 projects \u{b7} 1 loading";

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

    /// A gone project shows no owner value, even with an older digest still mapped.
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
        // Header and width vectors must stay equal in length, Status at index 2.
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
        // A verified and a mid-pipeline project must never render identical Status cells.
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
        // Widths that clip the trailing `V` without the floor, plus 59, 86 and 120 as controls.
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
        // Badge stacking would shift the later columns.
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

        // Column, not byte offset: `\u{29EB}` is three bytes but one cell.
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

        let alias_at: Vec<usize> = rows.iter().map(|row| column_of(row, "proj")).collect();
        assert_eq!(alias_at[1], alias_at[0] + 2);
        assert_eq!(alias_at[2], alias_at[0] + 2);
    }

    #[test]
    fn test_dashboard_table_with_no_rows_renders_header() {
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
        // On the spans: a missing indicator and a clipped one look identical when painted.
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

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert!(!spans_text(&summary_spans(&ctx)).contains("sort"));
    }

    #[test]
    fn a_needs_human_filter_with_a_term_narrows_to_the_matching_needs_human_rows() {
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
        // Without the alias pin a finishing run re-ranks its row and the next key acts on another
        // project.
        let mut screen = NormalScreen::new();
        let mut ctx = ctx_with_aliases(&["alpha", "mid", "zebra"]);
        drive(&mut ctx, "zebra");

        press(&mut screen, &mut ctx, KeyCode::Char('s'));
        assert_eq!(
            ctx.filtered_aliases,
            vec!["zebra".to_string(), "alpha".to_string(), "mid".to_string()],
            "the driven project sorts first, the rest stay alphabetical"
        );

        press(&mut screen, &mut ctx, KeyCode::Up);
        assert_eq!(ctx.selected_alias().as_deref(), Some("zebra"));
        assert_eq!(ctx.table_state.selected(), Some(0));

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

    /// [`ctx_with_aliases`] uses `/nonexistent/<alias>` paths; keep the returned `TempDir` alive
    /// for the whole test.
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

    /// Through the real `handle_key`: calling the constructor would not catch an unbound key.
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

    /// `b` and `3` must load through the same code; non-emptiness is asserted so two empty vectors
    /// cannot pass.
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

    /// Cells, not a joined string: the border glyph is multi-byte, so byte offsets are not columns.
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

    fn find_in_row(row: &[(String, Color)], text: &str) -> Option<usize> {
        let want: Vec<String> = text.chars().map(|c| c.to_string()).collect();
        (0..row.len().saturating_sub(want.len() - 1))
            .find(|&x| want.iter().enumerate().all(|(i, w)| row[x + i].0 == *w))
    }

    fn rendered_text(cells: &[Vec<(String, Color)>]) -> Vec<String> {
        cells
            .iter()
            .map(|row| row.iter().map(|(symbol, _)| symbol.as_str()).collect())
            .collect()
    }

    fn sentriq_ctx(planning: &std::path::Path) -> AppContext {
        let mut ctx = ctx_with_aliases(&["sentriq"]);
        ctx.project_states
            .insert("sentriq".to_string(), parse_project_state(planning));
        ctx
    }

    /// Each workstream's milestone and phase must show at every width.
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

    fn flat_complete_state() -> ProjectState {
        ProjectState {
            status: "phase_complete".to_string(),
            ..Default::default()
        }
    }

    /// A project must not count `done` while a workstream is executing.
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

    /// The workstreams fixture, parsed, with an async-jobs manifest in v0.14 when `external_job`.
    fn sentriq_state_with_job(external_job: bool) -> (TempDir, ProjectState) {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        // The fixture's v0.13 HANDOFF.json has no `phase` or `timestamp`, so it reads as current;
        // phase 16 (< current_phase 20) makes it stale, leaving only the async-jobs file to differ.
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

    /// Control: a stale workstream HANDOFF is not a pause.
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

    /// The cell is `ProjectState::phase_progress()`, not the lagging `## Progress` table.
    #[test]
    fn ttbook_phase13_dashboard_row_counts_current_milestone_implementation() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::write_ttbook_phase13_fixture(&planning);
        let state = parse_project_state(&planning);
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

    fn text_is_colored(row: &[(String, Color)], text: &str, color: Color) -> bool {
        let x = find_in_row(row, text).expect("text is on the row");
        (x..x + text.chars().count()).all(|c| row[c].1 == color)
    }

    #[test]
    fn folder_presence_missing_folder_row_renders_red_end_to_end() {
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

        // `intact`'s path does not exist either, but presence is decided at parse time, never at
        // render.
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

    use crate::agents::waves::{AgentView, PlanRef};
    use crate::agents::{AgentLiveness, AgentRow};
    use crate::state_reader::phase_num::PhaseNum;

    /// Status cells measure 13/13/13/13/19/25 at widths 60/80/100/120/160/200.
    const LADDER_WIDTHS: [u16; 5] = [60, 80, 120, 160, 200];

    fn agent_row(n: usize, liveness: AgentLiveness, id: Option<&str>) -> AgentRow {
        AgentRow {
            path: PathBuf::from(format!("/nonexistent/.claude/worktrees/agent-{n:08x}")),
            liveness,
            plan: id.and_then(PlanRef::from_id),
            ..Default::default()
        }
    }

    /// Wave 2 of 11, 8 of 35 plans done, 13 executors on phase 13. A literal, so new `AgentView`
    /// fields cannot break it.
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

    fn render_selected(ctx: &mut AppContext, width: u16) -> Vec<Vec<(String, Color)>> {
        ctx.recompute_filtered_aliases();
        ctx.table_state.select(Some(0));
        render_dashboard_cells(ctx, width, 12)
    }

    /// Measured from the header, independent of `status_column_cells`.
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

    fn milestone_complete_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&["orbit", "beta"]);
        let state = ctx.project_states.get_mut("orbit").expect("state");
        state.completed_phases = 3;
        state.total_phases = 3;
        state.milestone = "v1.0".to_string();
        ctx
    }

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

    /// An aborted run's days-old worktrees read `Ended` whatever their locks say.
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

    /// A released-lock orphan two hours silent reads `Finished`, which alone never switches the
    /// summary on.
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

    /// U+2219 is one cell and East Asian Width Neutral; U+00B7 is Ambiguous and must not go in a
    /// fixed-width cell.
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
        assert!(
            footer(&ctx, 115).contains("[a]dd  [q]uit"),
            "{}",
            footer(&ctx, 115)
        );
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

        screen.handle_mouse(click(centre, region.rect.y - 1), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(2));
        screen.handle_mouse(click(centre, 29), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(2));
    }

    /// A click below a multi-line project must select the row under the pointer, not the one above.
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

        for dy in 0..3 {
            screen.handle_mouse(click(col, region.rect.y + dy), &mut ctx);
            assert_eq!(
                ctx.table_state.selected(),
                Some(0),
                "line {dy} of the sentriq row must select sentriq"
            );
        }
        screen.handle_mouse(click(col, region.rect.y + 3), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(1));
        let rows = mouse_render(&screen, &ctx, 100, 30);
        assert!(
            rows[usize::from(region.rect.y + 3)].contains("> tail"),
            "the clicked row is the highlighted one: {:?}",
            rows[usize::from(region.rect.y + 3)]
        );
        screen.handle_mouse(click(col, region.rect.y + 4), &mut ctx);
        assert_eq!(ctx.table_state.selected(), Some(1));
        assert!(!screen.mouse_row_armed, "a miss disarms the double-click");
    }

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

        mark(&mut ctx, "mike", Some(MarkerClass::Crashed));
        mark(&mut ctx, "alpha", Some(MarkerClass::Parked));
        assert!(ctx.needs_attention_for("mike") && ctx.needs_attention_for("alpha"));
        assert_eq!(row_badge(&ctx, "alpha"), Some(NEEDS_HUMAN_BADGE));
        assert_eq!(row_badge(&ctx, "mike"), Some(CRASHED_BADGE));
        mark(&mut ctx, "zulu", Some(MarkerClass::Driven));
        assert!(!ctx.needs_attention_for("zulu"));
        assert_eq!(row_badge(&ctx, "zulu"), Some(DRIVEN_BADGE));
    }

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
