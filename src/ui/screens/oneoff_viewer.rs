//! **The one-off live viewer** (quick 261103-gt1, C-20..C-24): `v` in the `T` run list
//! opens a full-screen view that replays a run's `stream.jsonl` from the start and then
//! follows it, with a meter (notional spend and the rate limit) and, while the run is
//! live, a one-line composer (`i`) that sends a message through the host-only inbox.
//!
//! Runtime-neutral: the lines were classified and rendered by `oneoff::stream`. This
//! screen reads only the view cache (the bounded [`OneoffStream`] ring) and dispatches
//! actions; the tail itself runs on a thread that `App` starts and stops when the screen
//! drops. Every file-derived string is drawn through [`render_for_terminal`].

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::detail::fit_cells;
use super::driver_steer::tail_cells;
use super::oneoff::{merge_prompt, CutKey, OneoffScreen};
use super::owner_file_view::wrap_line;
use super::{AppContext, Screen, ScreenAction};
use crate::action::Action;
use crate::oneoff::inbox::{validate_message, InboxRequest};
use crate::oneoff::resume::{self, KeyPlan};
use crate::oneoff::session::validate_soft_cap;
use crate::oneoff::store::LiveState;
use crate::oneoff::stream::{meter_text, Meter};
use crate::oneoff::OneoffCommand;
use crate::oneoff::MAX_MESSAGE_CHARS;
use crate::text::render_for_terminal;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

/// The most rendered lines the viewer keeps; the oldest are dropped.
pub const ONEOFF_VIEWER_RING_LINES: usize = 10_000;

/// What the viewer knows about the run besides its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct RunInfo {
    pub live: LiveState,
    pub hard_usd: f64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub soft_cap_usd: Option<f64>,
    pub soft_cap_hit_at: Option<String>,
}

/// The bounded buffer of one viewed run, kept in the project's view cache.
#[derive(Debug, Clone)]
pub struct OneoffStream {
    pub run_id: String,
    /// Which `v` press filled this buffer: batches of an earlier viewer's loop that are
    /// still in flight are ignored.
    pub epoch: u64,
    pub run_dir: PathBuf,
    pub lines: VecDeque<String>,
    /// How many lines were dropped from the front of the ring.
    pub dropped: u64,
    pub meter: Meter,
    pub info: RunInfo,
    pub done: bool,
    /// The conflict-resolver attempt (`land/<n>`) this buffer follows, `None` for the
    /// run's own stream (quick 261103-hx7, C-30). A resolver session has no inbox, so
    /// the composer and the soft cap are refused on it.
    pub attempt: Option<u32>,
}

impl OneoffStream {
    pub fn new(run_id: String, epoch: u64, run_dir: PathBuf, info: RunInfo) -> Self {
        OneoffStream {
            run_id,
            epoch,
            run_dir,
            lines: VecDeque::new(),
            dropped: 0,
            meter: Meter::default(),
            info,
            done: false,
            attempt: None,
        }
    }

    /// The buffer of resolver attempt `attempt` (`None`: the run's own stream).
    pub fn with_attempt(mut self, attempt: Option<u32>) -> Self {
        self.attempt = attempt;
        self
    }

    /// Append rendered lines, dropping the oldest past [`ONEOFF_VIEWER_RING_LINES`].
    pub fn push(&mut self, lines: Vec<String>) {
        self.lines.extend(lines);
        while self.lines.len() > ONEOFF_VIEWER_RING_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
    }

    /// The absolute index one past the last line.
    fn end(&self) -> u64 {
        self.dropped + self.lines.len() as u64
    }
}

/// A drawn row: the absolute index of its line, and the row inside that line once it
/// is wrapped at the drawn width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
struct RowPos {
    line: u64,
    row: usize,
}

/// The most footer rows a message takes.
const MAX_MESSAGE_ROWS: usize = 3;

/// The viewer of one project's run.
pub struct OneoffViewerScreen {
    alias: String,
    epoch: u64,
    /// The top visible row while not following.
    top: RowPos,
    follow: bool,
    composer: Option<String>,
    /// The soft-cap USD input (`b`), and what is wrong with what was typed.
    soft_input: Option<String>,
    soft_error: Option<String>,
    notice: Option<String>,
    /// The body's height as last drawn, for paging and for the follow anchor.
    height: Cell<usize>,
    /// The width the lines were last wrapped at.
    width: Cell<usize>,
    /// Set on drop: the tail loop stops.
    cancel: Arc<AtomicBool>,
}

impl OneoffViewerScreen {
    pub fn new(alias: String, epoch: u64, cancel: Arc<AtomicBool>) -> Self {
        Self {
            alias,
            epoch,
            top: RowPos::default(),
            follow: true,
            composer: None,
            soft_input: None,
            soft_error: None,
            notice: None,
            height: Cell::new(20),
            width: Cell::new(80),
            cancel,
        }
    }

    fn stream<'a>(&self, ctx: &'a AppContext) -> Option<&'a OneoffStream> {
        ctx.view_cache
            .get(&self.alias)
            .and_then(|c| c.oneoff_stream.as_ref())
            .filter(|s| s.epoch == self.epoch)
    }

    /// The drawn rows of the line at the absolute index `abs`, at least one: the line
    /// escaped and wrapped, or the notice that stands for the dropped lines.
    fn rows_of(&self, stream: &OneoffStream, abs: u64) -> Vec<Line<'static>> {
        let line = match abs.checked_sub(stream.dropped) {
            Some(at) => usize::try_from(at)
                .ok()
                .and_then(|at| stream.lines.get(at))
                .map_or_else(Line::default, |line| Line::from(shown(line))),
            None => Line::from(Span::styled(
                format!("… {} earlier lines dropped", stream.dropped),
                Style::default().fg(Color::DarkGray),
            )),
        };
        wrap_line(&line, self.width.get())
    }

    /// The highest row the view can start at: the notice about dropped lines, else the
    /// first line.
    fn first(stream: &OneoffStream) -> RowPos {
        RowPos {
            line: stream.dropped.saturating_sub(1),
            row: 0,
        }
    }

    /// `by` rows up from `pos`, at most to the first row. Wraps only the lines it passes.
    fn back(&self, stream: &OneoffStream, mut pos: RowPos, mut by: usize) -> RowPos {
        let first = Self::first(stream);
        while by > pos.row {
            if pos.line <= first.line {
                return first;
            }
            by -= pos.row + 1;
            pos.line -= 1;
            pos.row = self.rows_of(stream, pos.line).len() - 1;
        }
        pos.row -= by;
        pos
    }

    /// `by` rows down from `pos`, at most to the end of the stream. Wraps only the lines
    /// it passes.
    fn forward(&self, stream: &OneoffStream, mut pos: RowPos, mut by: usize) -> RowPos {
        while pos.line < stream.end() {
            let below = self.rows_of(stream, pos.line).len() - 1 - pos.row;
            if by <= below {
                pos.row += by;
                return pos;
            }
            by -= below + 1;
            pos = RowPos {
                line: pos.line + 1,
                row: 0,
            };
        }
        pos
    }

    /// The top row that puts the last row of the newest line on the last body row.
    fn bottom(&self, stream: &OneoffStream) -> RowPos {
        let end = RowPos {
            line: stream.end(),
            row: 0,
        };
        self.back(stream, end, self.height.get())
    }

    /// The first row drawn.
    fn effective_top(&self, stream: &OneoffStream) -> RowPos {
        let bottom = self.bottom(stream);
        if self.follow {
            return bottom;
        }
        let mut top = self.top.max(Self::first(stream)).min(bottom);
        // A wider terminal gives the line fewer rows than the remembered one.
        top.row = top.row.min(self.rows_of(stream, top.line).len() - 1);
        top
    }

    fn scroll_up(&mut self, stream: &OneoffStream, by: usize) {
        self.top = self.back(stream, self.effective_top(stream), by);
        self.follow = false;
    }

    /// Down, at most to the end. Following is already there, and only `f` and `G` turn
    /// it on.
    fn scroll_down(&mut self, stream: &OneoffStream, by: usize) {
        if self.follow {
            return;
        }
        let down = self.forward(stream, self.effective_top(stream), by);
        self.top = down.min(self.bottom(stream));
    }

    fn soft_key(&mut self, code: KeyCode, ctx: &mut AppContext) -> ScreenAction {
        let Some(buffer) = self.soft_input.as_mut() else {
            return ScreenAction::None;
        };
        match code {
            KeyCode::Esc => {
                self.soft_input = None;
                self.soft_error = None;
            }
            KeyCode::Backspace => {
                buffer.pop();
                self.soft_error = None;
            }
            KeyCode::Char(c) if (c.is_ascii_digit() || c == '.') && buffer.len() < 12 => {
                buffer.push(c);
                self.soft_error = None;
            }
            KeyCode::Enter => {
                let typed = buffer.trim().to_owned();
                let usd = if typed.is_empty() {
                    None
                } else if let Ok(v) = typed.parse::<f64>() {
                    Some(v)
                } else {
                    self.soft_error = Some("not a number".to_owned());
                    return ScreenAction::None;
                };
                let Some(stream) = self.stream(ctx) else {
                    return ScreenAction::None;
                };
                if let Err(why) = validate_soft_cap(usd, stream.info.hard_usd) {
                    self.soft_error = Some(why);
                    return ScreenAction::None;
                }
                let action = Action::OneoffInjectRequested {
                    alias: self.alias.clone(),
                    run_dir: stream.run_dir.clone(),
                    request: InboxRequest::SoftCap { usd },
                };
                self.soft_input = None;
                self.soft_error = None;
                return ScreenAction::DispatchAction(Box::new(action));
            }
            _ => {}
        }
        ScreenAction::None
    }

    fn composer_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        let Some(buffer) = self.composer.as_mut() else {
            return ScreenAction::None;
        };
        match code {
            KeyCode::Esc => self.composer = None,
            KeyCode::Backspace => {
                buffer.pop();
            }
            KeyCode::Enter => {
                let text = buffer.trim().to_owned();
                self.composer = None;
                if text.is_empty() {
                    return ScreenAction::None;
                }
                if let Err(why) = validate_message(&text) {
                    self.notice = Some(why);
                    return ScreenAction::None;
                }
                let Some(stream) = self.stream(ctx) else {
                    return ScreenAction::None;
                };
                return ScreenAction::DispatchAction(Box::new(Action::OneoffInjectRequested {
                    alias: self.alias.clone(),
                    run_dir: stream.run_dir.clone(),
                    request: InboxRequest::Message { text },
                }));
            }
            KeyCode::Char(c)
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT)
                    && buffer.chars().count() < MAX_MESSAGE_CHARS =>
            {
                buffer.push(c);
            }
            _ => {}
        }
        ScreenAction::None
    }
}

impl OneoffViewerScreen {
    /// The footer: an open input, else what the last key could not do, else what became
    /// of a request (`ctx.status_message`), else the keys. The two messages wrap to at
    /// most `max` rows; an input and the keys take one.
    fn footer(&self, stream: &OneoffStream, ctx: &AppContext, max: usize) -> Vec<Line<'static>> {
        let dim = Style::default().fg(Color::DarkGray);
        let asks = Style::default().fg(Color::Yellow);
        if let Some(typed) = &self.soft_input {
            let after = self.soft_error.as_deref().map_or_else(
                || "   Enter set   Esc cancel".to_owned(),
                |e| format!("   {}", shown(e)),
            );
            return vec![Line::from(vec![
                Span::styled("soft cap USD (empty clears)> ", asks),
                Span::raw(shown(typed)),
                Span::raw("_"),
                Span::styled(after, dim),
            ])];
        }
        if let Some(typed) = &self.composer {
            let label = "message> ";
            let keys = "   Enter send   Esc cancel";
            let width = self.width.get();
            let typed = tail_cells(&shown(typed), width.saturating_sub(label.len() + 1));
            let mut row = vec![Span::styled(label, asks), Span::raw(typed), Span::raw("_")];
            if row.iter().map(Span::width).sum::<usize>() + keys.len() <= width {
                row.push(Span::styled(keys, dim));
            }
            return vec![Line::from(row)];
        }
        let status = ctx.status_message.as_ref().map(|(message, _)| message);
        if let Some(message) = self.notice.as_ref().or(status) {
            return message_rows(message, self.width.get(), max);
        }
        let follow = if self.follow { "[following] " } else { "" };
        let keys = if stream.attempt.is_some() {
            "PgUp/PgDn j/k scroll · f follow · G end · x stop · X kill · z pause · u resume · Esc close"
        } else {
            "PgUp/PgDn j/k scroll · f follow · G end · i message · b soft cap · x stop · X kill · z pause · u resume · Esc close"
        };
        vec![Line::from(Span::styled(format!("{follow}{keys}"), dim))]
    }
}

impl Drop for OneoffViewerScreen {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

crate::ui::screens::adjudicate_screen!(
    OneoffViewerScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Draws the run id, the registry key, the rate-limit words, the status message and every \
     rendered stream line (agent-written text), all through render_for_terminal. Fixture \
     states: a hostile run id and hostile stream lines, the composer holding a hostile \
     typed message, and a hostile status message in the footer.",
);

/// What `i` and `b` say on a conflict-resolver stream (quick 261103-hx7, I-18).
pub const RESOLVER_NOTICE: &str = "not available for a resolver session";

/// Why the run takes no message and no soft cap right now, or `None` when it does.
fn input_refusal(live: LiveState) -> Option<&'static str> {
    match live {
        LiveState::Running => None,
        LiveState::Preparing => Some("the run is still starting"),
        LiveState::Finished | LiveState::Crashed | LiveState::Unknown => Some("run is not live"),
    }
}

/// `text` escaped and wrapped at `width` in at most `max` rows; the last one ends in an
/// ellipsis when text is left.
fn message_rows(text: &str, width: usize, max: usize) -> Vec<Line<'static>> {
    let style = Style::default().fg(Color::Yellow);
    let mut rows = wrap_line(&Line::from(Span::styled(shown(text), style)), width);
    let max = max.max(1);
    if rows.len() > max {
        rows.truncate(max);
        if let Some(last) = rows.last_mut() {
            *last = Line::from(Span::styled(fit_cells(&format!("{last}…"), width), style));
        }
    }
    rows
}

/// `text` escaped, on one line.
fn shown(text: &str) -> String {
    render_for_terminal(text).to_string()
}

fn elapsed_text(info: &RunInfo, now: chrono::DateTime<chrono::Utc>) -> String {
    let parse = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.with_timezone(&chrono::Utc))
    };
    let Some(start) = parse(&info.started_at) else {
        return "elapsed ?".to_owned();
    };
    let end = match info.live {
        LiveState::Running | LiveState::Preparing => now,
        _ => info.ended_at.as_deref().and_then(parse).unwrap_or(now),
    };
    let secs = (end - start).num_seconds().max(0);
    format!("elapsed {}m{:02}s", secs / 60, secs % 60)
}

impl Screen for OneoffViewerScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        ctx.needs_redraw = true;
        if self.composer.is_some() {
            return self.composer_key(code, modifiers, ctx);
        }
        if self.soft_input.is_some() {
            return self.soft_key(code, ctx);
        }
        self.notice = None;
        let page = self.height.get().max(2) - 1;
        let Some(stream) = self.stream(ctx) else {
            return match code {
                KeyCode::Esc | KeyCode::Char('q') => ScreenAction::Pop,
                _ => ScreenAction::None,
            };
        };
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return ScreenAction::Pop,
            KeyCode::PageUp => self.scroll_up(stream, page),
            KeyCode::PageDown => self.scroll_down(stream, page),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_up(stream, 1),
            KeyCode::Char('j') | KeyCode::Down => self.scroll_down(stream, 1),
            KeyCode::Char('f') => {
                if self.follow {
                    self.top = self.effective_top(stream);
                    self.follow = false;
                } else {
                    self.follow = true;
                }
            }
            KeyCode::Char('G') | KeyCode::End => self.follow = true,
            // klf C-01, I-16: stop, kill now and pause, asked first. The resolver viewer
            // always aims at the landing; the run viewer at the agent while it is live,
            // at the landing when it is not live but its landing runs.
            KeyCode::Char('x' | 'X' | 'z') => {
                let key = CutKey::from_key(code).unwrap_or(CutKey::Stop);
                let landing_runs = ctx
                    .view_cache
                    .get(&self.alias)
                    .and_then(|c| {
                        c.oneoff_runs
                            .iter()
                            .find(|v| v.record.run_id == stream.run_id)
                    })
                    .is_some_and(|v| v.landing);
                let judged = if stream.attempt.is_some() {
                    Ok(key.ask(&stream.run_id, true))
                } else {
                    key.judge(&stream.run_id, stream.info.live, landing_runs)
                };
                match judged {
                    Ok((command, prompt)) => {
                        return ScreenAction::Push(Box::new(OneoffScreen::ask_for(
                            self.alias.clone(),
                            stream.run_id.clone(),
                            command,
                            prompt,
                        )));
                    }
                    Err(refusal) => self.notice = Some(refusal),
                }
            }
            // klf C-01, I-16: `u` resumes a paused, stopped or killed run, or retries its
            // paused landing; the same question the run list asks.
            KeyCode::Char('u') => {
                let runs = ctx
                    .view_cache
                    .get(&self.alias)
                    .map_or(&[][..], |c| &c.oneoff_runs);
                let Some(view) = runs.iter().find(|v| v.record.run_id == stream.run_id) else {
                    self.notice = Some("this run is not in the run list".to_owned());
                    return ScreenAction::None;
                };
                match resume::key_plan(view) {
                    KeyPlan::Resume => {
                        return ScreenAction::Push(Box::new(OneoffScreen::resume_ask_for(
                            self.alias.clone(),
                            stream.run_id.clone(),
                        )));
                    }
                    KeyPlan::RetryLanding => match merge_prompt(view, runs) {
                        Ok(prompt) => {
                            return ScreenAction::Push(Box::new(OneoffScreen::ask_for(
                                self.alias.clone(),
                                stream.run_id.clone(),
                                OneoffCommand::Merge,
                                prompt,
                            )));
                        }
                        Err(refusal) => self.notice = Some(refusal),
                    },
                    KeyPlan::Refused(why) => {
                        self.notice = Some(format!("cannot be resumed: {why}"));
                    }
                }
            }
            KeyCode::Char('i' | 'b') if stream.attempt.is_some() => {
                self.notice = Some(RESOLVER_NOTICE.to_owned());
            }
            KeyCode::Char('i') => match input_refusal(stream.info.live) {
                None => self.composer = Some(String::new()),
                Some(why) => self.notice = Some(why.to_owned()),
            },
            KeyCode::Char('b') => match input_refusal(stream.info.live) {
                None => self.soft_input = Some(String::new()),
                Some(why) => self.notice = Some(why.to_owned()),
            },
            _ => {}
        }
        ScreenAction::None
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        frame.render_widget(Clear, area);
        let title = format!(" one-off live view - {} ", shown(&self.alias));
        let block = Block::default().borders(Borders::ALL).title(title);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let Some(stream) = self.stream(ctx) else {
            frame.render_widget(Paragraph::new("Loading the run's stream..."), inner);
            return;
        };

        let state = match stream.info.live {
            LiveState::Running => "live",
            other => other.as_str(),
        };
        let (kind, elapsed) = match stream.attempt {
            Some(n) => (
                format!("  resolver land/{n}"),
                // A resolver session's clock is not the run's.
                String::new(),
            ),
            None => (
                String::new(),
                elapsed_text(&stream.info, chrono::Utc::now()),
            ),
        };
        let header = [
            Line::from(vec![
                Span::raw(shown(&stream.run_id)),
                Span::styled(
                    format!("{kind}  {state}  "),
                    Style::default().fg(Color::Cyan),
                ),
                Span::raw(elapsed),
            ]),
            Line::from(Span::raw(shown(&meter_text(
                &stream.meter,
                stream.info.hard_usd,
                stream.info.soft_cap_usd,
                stream.info.soft_cap_hit_at.as_deref(),
                stream.info.live.may_be_live() || !stream.meter.exact,
            )))),
        ];
        self.width.set(usize::from(inner.width).max(1));
        let head_rows = header.len() as u16;
        // A message may take the body's rows, but never the last one.
        let spare = usize::from(inner.height.saturating_sub(head_rows + 1));
        let footer = self.footer(stream, ctx, spare.min(MAX_MESSAGE_ROWS));
        let footer_rows = footer.len() as u16;
        let body_rows = inner.height.saturating_sub(head_rows + footer_rows);
        self.height.set(usize::from(body_rows).max(1));

        let RowPos { mut line, row } = self.effective_top(stream);
        let mut skip = row;
        let mut body: Vec<Line> = Vec::new();
        while body.len() < usize::from(body_rows) && line < stream.end() {
            body.extend(self.rows_of(stream, line).into_iter().skip(skip));
            skip = 0;
            line += 1;
        }
        body.truncate(usize::from(body_rows));

        let mut rows: Vec<Line> = header.to_vec();
        rows.extend(body);
        frame.render_widget(
            Paragraph::new(rows),
            Rect {
                height: inner.height.saturating_sub(footer_rows),
                ..inner
            },
        );
        frame.render_widget(
            Paragraph::new(footer),
            Rect {
                y: inner.y + inner.height.saturating_sub(footer_rows),
                height: footer_rows.min(inner.height),
                ..inner
            },
        );
    }

    fn captures_text(&self, _ctx: &AppContext) -> bool {
        self.composer.is_some() || self.soft_input.is_some()
    }

    fn name(&self) -> &str {
        "oneoff_viewer"
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ui::screens::driver_confirm::tests::{ctx_with_project, ALIAS};

    pub(crate) fn info(live: LiveState) -> RunInfo {
        RunInfo {
            live,
            hard_usd: 10.0,
            started_at: "2026-11-03T10:00:00Z".to_owned(),
            ended_at: Some("2026-11-03T10:05:00Z".to_owned()),
            soft_cap_usd: None,
            soft_cap_hit_at: None,
        }
    }

    /// Seed `ctx` with a buffer of `lines` for `run_id` under `alias`, and return a
    /// viewer on it.
    pub(crate) fn seed(
        ctx: &mut AppContext,
        alias: &str,
        run_id: &str,
        lines: Vec<String>,
        live: LiveState,
    ) -> OneoffViewerScreen {
        let mut stream =
            OneoffStream::new(run_id.to_owned(), 7, PathBuf::from("/run/dir"), info(live));
        stream.push(lines);
        ctx.view_cache
            .entry(alias.to_owned())
            .or_default()
            .oneoff_stream = Some(stream);
        OneoffViewerScreen::new(alias.to_owned(), 7, Arc::new(AtomicBool::new(false)))
    }

    /// A context whose cache holds a buffer of `lines` for `run_id`, and a viewer on it.
    pub(crate) fn viewer_over(
        run_id: &str,
        lines: Vec<String>,
        live: LiveState,
    ) -> (AppContext, OneoffViewerScreen) {
        let dir = tempfile::tempdir().unwrap();
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let screen = seed(&mut ctx, ALIAS, run_id, lines, live);
        (ctx, screen)
    }

    fn text(screen: &OneoffViewerScreen, ctx: &AppContext, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut t = Terminal::new(TestBackend::new(width, height)).unwrap();
        t.draw(|f| screen.render(f, f.area(), ctx)).unwrap();
        let buf = t.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn key(screen: &mut OneoffViewerScreen, ctx: &mut AppContext, code: KeyCode) -> ScreenAction {
        screen.handle_key(code, KeyModifiers::NONE, ctx)
    }

    fn numbered(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("line {i}")).collect()
    }

    #[test]
    fn the_header_the_meter_and_the_tail_are_drawn_following_by_default() {
        let (mut ctx, screen) =
            viewer_over("oneoff-20261103-100000", numbered(100), LiveState::Running);
        if let Some(s) = ctx
            .view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.as_mut())
        {
            s.meter.estimate = 1.5;
        }
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(drawn.contains("oneoff-20261103-100000"), "{drawn}");
        assert!(drawn.contains("live"), "{drawn}");
        assert!(drawn.contains("elapsed"), "{drawn}");
        assert!(
            drawn.contains("spend ≥ $1.50 (lower bound) / soft off / hard $10.00 (notional)"),
            "{drawn}"
        );
        assert!(drawn.contains("line 99"), "{drawn}");
        assert!(!drawn.contains("line 0 "), "{drawn}");
        assert!(drawn.contains("[following]"), "{drawn}");
    }

    #[test]
    fn paging_and_follow_keys_move_the_window() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(100), LiveState::Finished);
        text(&screen, &ctx, 100, 20);
        key(&mut screen, &mut ctx, KeyCode::PageUp);
        assert!(!screen.follow);
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(!drawn.contains("line 99"), "{drawn}");
        assert!(!drawn.contains("[following]"), "{drawn}");
        let before = screen.effective_top(screen.stream(&ctx).unwrap());
        key(&mut screen, &mut ctx, KeyCode::Char('k'));
        assert_eq!(
            screen.effective_top(screen.stream(&ctx).unwrap()),
            RowPos {
                line: before.line - 1,
                row: 0
            }
        );
        key(&mut screen, &mut ctx, KeyCode::Char('j'));
        assert_eq!(screen.effective_top(screen.stream(&ctx).unwrap()), before);
        key(&mut screen, &mut ctx, KeyCode::Char('G'));
        assert!(screen.follow);
        assert!(text(&screen, &ctx, 100, 20).contains("line 99"));
        key(&mut screen, &mut ctx, KeyCode::Char('f'));
        assert!(!screen.follow);
        key(&mut screen, &mut ctx, KeyCode::Char('f'));
        assert!(screen.follow);
    }

    #[test]
    fn a_scrolled_view_stays_put_while_lines_arrive() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(100), LiveState::Running);
        // No start, no clock that ticks between two renders.
        let cache = ctx.view_cache.get_mut(ALIAS).unwrap();
        cache
            .oneoff_stream
            .as_mut()
            .unwrap()
            .info
            .started_at
            .clear();
        text(&screen, &ctx, 100, 20);
        key(&mut screen, &mut ctx, KeyCode::PageUp);
        let before = text(&screen, &ctx, 100, 20);
        ctx.view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.as_mut())
            .unwrap()
            .push(numbered(5));
        assert_eq!(text(&screen, &ctx, 100, 20), before);
    }

    #[test]
    fn the_composer_owns_every_key_and_sends_through_the_inbox() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        key(&mut screen, &mut ctx, KeyCode::Char('i'));
        assert!(screen.composer.is_some());
        for c in "quit it".chars() {
            key(&mut screen, &mut ctx, KeyCode::Char(c));
        }
        key(&mut screen, &mut ctx, KeyCode::Backspace);
        assert!(text(&screen, &ctx, 100, 20).contains("message> quit i_"));
        match key(&mut screen, &mut ctx, KeyCode::Enter) {
            ScreenAction::DispatchAction(action) => match *action {
                Action::OneoffInjectRequested {
                    alias,
                    run_dir,
                    request,
                } => {
                    assert_eq!(alias, ALIAS);
                    assert_eq!(run_dir, PathBuf::from("/run/dir"));
                    assert_eq!(
                        request,
                        InboxRequest::Message {
                            text: "quit i".into()
                        }
                    );
                }
                other => panic!("{other:?}"),
            },
            _ => panic!("expected a dispatch"),
        }
        assert!(screen.composer.is_none());
        key(&mut screen, &mut ctx, KeyCode::Char('i'));
        key(&mut screen, &mut ctx, KeyCode::Esc);
        assert!(screen.composer.is_none(), "Esc cancels, it does not pop");
    }

    #[test]
    fn the_composer_shows_the_end_of_a_long_message_on_one_row() {
        let (ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        for typed in [
            "x".repeat(296),
            "漢字".repeat(148),
            "a\u{1b}[2J\u{202e}".repeat(50),
        ] {
            screen.composer = Some(format!("{typed} END"));
            let drawn = text(&screen, &ctx, 100, 20);
            let rows: Vec<&str> = drawn.lines().collect();
            assert!(rows[18].contains("message> "), "{drawn}");
            assert!(rows[18].contains(" END_"), "{drawn}");
            assert!(!drawn.contains('\u{1b}') && !drawn.contains('\u{202e}'));
        }
        // The keys are named while there is room for them.
        screen.composer = Some("short".to_owned());
        assert!(text(&screen, &ctx, 100, 20).contains("short_   Enter send   Esc cancel"));
    }

    #[test]
    fn a_run_whose_state_could_not_be_read_is_not_called_not_running() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Unknown);
        for code in ['x', 'X', 'z'] {
            let action = key(&mut screen, &mut ctx, KeyCode::Char(code));
            assert!(matches!(action, ScreenAction::None), "{code}");
            assert_eq!(
                screen.notice.as_deref(),
                Some("The state of oneoff-x could not be read; try again or use task stop")
            );
        }
        let mut view = crate::ui::screens::oneoff::tests::finished_view("x");
        view.record.run_id = "oneoff-x".to_owned();
        view.live = LiveState::Unknown;
        view.landing = true;
        ctx.view_cache.get_mut(ALIAS).unwrap().oneoff_runs = vec![view];
        for code in ['x', 'X', 'z'] {
            let action = key(&mut screen, &mut ctx, KeyCode::Char(code));
            let ScreenAction::Push(asked) = action else {
                panic!("{code} asks about the landing");
            };
            let (rows, _) = crate::ui::screens::tests::drawn(asked.as_ref(), &ctx);
            assert!(
                rows.join("").contains("the landing of oneoff-x"),
                "{rows:#?}"
            );
        }
    }

    #[test]
    fn a_run_that_is_not_live_takes_no_message() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Finished);
        key(&mut screen, &mut ctx, KeyCode::Char('i'));
        assert!(screen.composer.is_none());
        assert!(text(&screen, &ctx, 100, 20).contains("run is not live"));
    }

    #[test]
    fn esc_and_q_pop_and_dropping_stops_the_tail() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Esc),
            ScreenAction::Pop
        ));
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('q')),
            ScreenAction::Pop
        ));
        let cancel = Arc::clone(&screen.cancel);
        assert!(!cancel.load(Ordering::SeqCst));
        drop(screen);
        assert!(cancel.load(Ordering::SeqCst));
    }

    #[test]
    fn the_ring_is_bounded_and_says_what_it_dropped() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(10_005), LiveState::Finished);
        let stream = screen.stream(&ctx).unwrap();
        assert_eq!(stream.lines.len(), ONEOFF_VIEWER_RING_LINES);
        assert_eq!(stream.dropped, 5);
        text(&screen, &ctx, 100, 20);
        key(&mut screen, &mut ctx, KeyCode::PageUp);
        for _ in 0..900 {
            key(&mut screen, &mut ctx, KeyCode::PageUp);
        }
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(drawn.contains("… 5 earlier lines dropped"), "{drawn}");
        assert!(drawn.contains("line 5"), "{drawn}");
    }

    #[test]
    fn hostile_text_is_drawn_escaped() {
        let hostile = "evil\u{1b}[31m\u{202e}txt".to_owned();
        let (ctx, screen) = viewer_over(&hostile, vec![hostile.clone()], LiveState::Running);
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(!drawn.contains('\u{1b}'), "{drawn:?}");
        assert!(!drawn.contains('\u{202e}'), "{drawn:?}");
    }

    #[test]
    fn a_batch_of_another_viewer_is_not_shown() {
        let (mut ctx, screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        ctx.view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.as_mut())
            .unwrap()
            .epoch = 8;
        assert!(text(&screen, &ctx, 100, 20).contains("Loading"));
    }

    #[test]
    fn b_sets_or_clears_the_soft_cap_and_a_bad_number_stays_inline() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        key(&mut screen, &mut ctx, KeyCode::Char('b'));
        assert!(screen.soft_input.is_some());
        for c in "20".chars() {
            key(&mut screen, &mut ctx, KeyCode::Char(c));
        }
        // 20 is above the 10.00 hard ceiling: inline error, nothing dispatched.
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Enter),
            ScreenAction::None
        ));
        assert!(screen.soft_input.is_some());
        assert!(text(&screen, &ctx, 110, 20).contains("hard ceiling $10.00"));
        key(&mut screen, &mut ctx, KeyCode::Backspace);
        key(&mut screen, &mut ctx, KeyCode::Backspace);
        for c in "2.5".chars() {
            key(&mut screen, &mut ctx, KeyCode::Char(c));
        }
        match key(&mut screen, &mut ctx, KeyCode::Enter) {
            ScreenAction::DispatchAction(action) => match *action {
                Action::OneoffInjectRequested { request, .. } => {
                    assert_eq!(request, InboxRequest::SoftCap { usd: Some(2.5) });
                }
                other => panic!("{other:?}"),
            },
            _ => panic!("expected a dispatch"),
        }
        // Empty clears.
        key(&mut screen, &mut ctx, KeyCode::Char('b'));
        match key(&mut screen, &mut ctx, KeyCode::Enter) {
            ScreenAction::DispatchAction(action) => match *action {
                Action::OneoffInjectRequested { request, .. } => {
                    assert_eq!(request, InboxRequest::SoftCap { usd: None });
                }
                other => panic!("{other:?}"),
            },
            _ => panic!("expected a dispatch"),
        }
        key(&mut screen, &mut ctx, KeyCode::Char('b'));
        key(&mut screen, &mut ctx, KeyCode::Esc);
        assert!(screen.soft_input.is_none());
    }

    #[test]
    fn b_needs_a_live_run_and_the_meter_shows_the_cap() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Finished);
        key(&mut screen, &mut ctx, KeyCode::Char('b'));
        assert!(screen.soft_input.is_none());
        assert!(text(&screen, &ctx, 110, 20).contains("run is not live"));
        let stream = ctx
            .view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.as_mut())
            .unwrap();
        stream.info.soft_cap_usd = Some(3.0);
        stream.info.soft_cap_hit_at = Some("2026-11-03T10:02:00Z".to_owned());
        let drawn = text(&screen, &ctx, 130, 20);
        assert!(drawn.contains("soft $3.00 (hit "), "{drawn}");
    }

    #[test]
    fn the_launchers_wrap_up_renders_as_launcher_not_you() {
        let runtime = crate::oneoff::runtime::AgentRuntime::default();
        let mut r = crate::oneoff::stream::Renderer::default();
        let replay =
            |text: &str| crate::oneoff::stream::StreamEvent::UserReplay { text: text.into() };
        r.render(&replay("go"));
        assert!(
            r.render(&replay(runtime.wrap_up_message()))[0].starts_with("launcher: Budget reached")
        );
        assert!(
            r.render(&replay(runtime.pause_message()))[0].starts_with("launcher: Pause requested")
        );
    }
    #[test]
    fn a_resolver_stream_refuses_the_composer_and_the_soft_cap_and_names_the_attempt() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        ctx.view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.take())
            .map(|s| {
                let s = s.with_attempt(Some(2));
                ctx.view_cache.get_mut(ALIAS).unwrap().oneoff_stream = Some(s);
            })
            .unwrap();
        let drawn = text(&screen, &ctx, 120, 20);
        assert!(drawn.contains("resolver land/2"), "{drawn}");
        assert!(!drawn.contains("elapsed"), "{drawn}");
        for k in ['i', 'b'] {
            key(&mut screen, &mut ctx, KeyCode::Char(k));
            assert!(
                screen.composer.is_none() && screen.soft_input.is_none(),
                "{k}"
            );
            assert!(
                text(&screen, &ctx, 120, 20).contains(RESOLVER_NOTICE),
                "{k}"
            );
        }
        // The run's own stream still opens the composer while it is live.
        let (mut ctx, mut own) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        key(&mut own, &mut ctx, KeyCode::Char('i'));
        assert!(own.composer.is_some());
        assert!(!text(&own, &ctx, 120, 20).contains("resolver land"));
    }

    #[test]
    fn x_big_x_and_z_push_a_confirmation_for_the_viewed_run() {
        use crate::oneoff::OneoffCommand;
        for (code, expected) in [
            ('x', OneoffCommand::Stop),
            ('X', OneoffCommand::Kill),
            ('z', OneoffCommand::Pause),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut ctx, mut rx) = ctx_with_project(dir.path());
            let mut screen = seed(&mut ctx, ALIAS, "oneoff-x", numbered(3), LiveState::Running);
            let ScreenAction::Push(mut ask) = key(&mut screen, &mut ctx, KeyCode::Char(code))
            else {
                panic!("{code}: a confirmation is pushed");
            };
            // n pops back to the viewer; y dispatches the command and pops.
            assert!(matches!(
                ask.handle_key(KeyCode::Char('n'), KeyModifiers::NONE, &mut ctx),
                ScreenAction::Pop
            ));
            let ScreenAction::Push(mut ask) = key(&mut screen, &mut ctx, KeyCode::Char(code))
            else {
                panic!("pushed again");
            };
            assert!(matches!(
                ask.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx),
                ScreenAction::Pop
            ));
            match rx.try_recv() {
                Ok(Action::OneoffCommandRequested {
                    command, run_id, ..
                }) => {
                    assert_eq!(command, expected);
                    assert_eq!(run_id.as_deref(), Some("oneoff-x"));
                }
                other => panic!("{other:?}"),
            }
        }
        // A finished run with no landing refuses with a notice.
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Finished);
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('z')),
            ScreenAction::None
        ));
        assert!(text(&screen, &ctx, 120, 20).contains("nothing to pause"));
    }

    #[test]
    fn the_composer_keeps_x_big_x_and_z_as_typed_text() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        key(&mut screen, &mut ctx, KeyCode::Char('i'));
        for k in ['x', 'X', 'z'] {
            assert!(matches!(
                key(&mut screen, &mut ctx, KeyCode::Char(k)),
                ScreenAction::None
            ));
        }
        assert_eq!(screen.composer.as_deref(), Some("xXz"));
        // The soft-cap input takes only digits and a dot; the keys do not escape it.
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Running);
        key(&mut screen, &mut ctx, KeyCode::Char('b'));
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('x')),
            ScreenAction::None
        ));
        assert_eq!(screen.soft_input.as_deref(), Some(""));
    }

    #[test]
    fn in_the_resolver_viewer_the_keys_target_the_landing() {
        use crate::oneoff::OneoffCommand;
        let dir = tempfile::tempdir().unwrap();
        let (mut ctx, mut rx) = ctx_with_project(dir.path());
        let mut screen = seed(&mut ctx, ALIAS, "oneoff-x", numbered(3), LiveState::Running);
        let stream = ctx
            .view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.take())
            .unwrap()
            .with_attempt(Some(2));
        ctx.view_cache.get_mut(ALIAS).unwrap().oneoff_stream = Some(stream);
        for (code, expected) in [
            ('x', OneoffCommand::StopLanding),
            ('X', OneoffCommand::KillLanding),
            ('z', OneoffCommand::PauseLanding),
        ] {
            let ScreenAction::Push(mut ask) = key(&mut screen, &mut ctx, KeyCode::Char(code))
            else {
                panic!("{code}");
            };
            ask.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
            match rx.try_recv() {
                Ok(Action::OneoffCommandRequested { command, .. }) => {
                    assert_eq!(command, expected, "{code}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn u_in_the_viewer_pushes_the_resume_question_for_a_resumable_run_only() {
        use crate::oneoff::AgentOutcome;
        // The run is in the list, paused with a tracked branch: u pushes the question.
        let dir = tempfile::tempdir().unwrap();
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = seed(
            &mut ctx,
            ALIAS,
            "oneoff-20261103-100000",
            numbered(3),
            LiveState::Finished,
        );
        let mut view = crate::ui::screens::oneoff::tests::finished_view("x");
        view.record.run_id = "oneoff-20261103-100000".to_owned();
        view.record.outcome = Some(AgentOutcome::Paused);
        view.record.head = Some("a".repeat(40));
        view.record.commits = Some(1);
        view.record.tracked_branch =
            Some("refs/heads/gsd-oneoff/oneoff-20261103-100000".to_owned());
        view.record.landed.clear();
        view.live = LiveState::Finished;
        ctx.view_cache
            .entry(ALIAS.to_owned())
            .or_default()
            .oneoff_runs = vec![view];
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('u')),
            ScreenAction::Push(_)
        ));
        // A run that finished on its own is refused with a notice.
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Finished);
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('u')),
            ScreenAction::None
        ));
        let drawn = text(&screen, &ctx, 120, 20);
        assert!(
            drawn.contains("not in the run list") || drawn.contains("cannot be resumed"),
            "{drawn}"
        );
    }

    /// Line `i`: `words` numbered words of seven cells and a space each.
    fn long_line(i: usize, words: usize) -> String {
        (0..words)
            .map(|w| format!("L{i:02}w{w:03}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn long_lines(n: usize, words: usize) -> Vec<String> {
        (0..n).map(|i| long_line(i, words)).collect()
    }

    fn stream_mut(ctx: &mut AppContext) -> &mut OneoffStream {
        ctx.view_cache
            .get_mut(ALIAS)
            .and_then(|c| c.oneoff_stream.as_mut())
            .unwrap()
    }

    /// The body rows of a drawn frame: without the borders, the two header rows and a
    /// one-row footer.
    fn body_of(drawn: &str) -> Vec<String> {
        let rows: Vec<&str> = drawn.lines().collect();
        rows[3..rows.len() - 2]
            .iter()
            .map(|r| r.trim_matches('│').trim_end().to_owned())
            .collect()
    }

    #[test]
    fn a_long_line_is_readable_to_its_end() {
        let (ctx, screen) = viewer_over("oneoff-x", long_lines(1, 38), LiveState::Running);
        let drawn = text(&screen, &ctx, 100, 20);
        for word in long_line(0, 38).split(' ') {
            assert!(drawn.contains(word), "{word} is missing:\n{drawn}");
        }
    }

    #[test]
    fn following_keeps_the_end_of_the_newest_line_on_screen() {
        let (mut ctx, screen) = viewer_over("oneoff-x", long_lines(50, 38), LiveState::Running);
        let last = |drawn: &str| body_of(drawn).pop().unwrap_or_default();
        let drawn = text(&screen, &ctx, 60, 20);
        assert!(last(&drawn).ends_with("L49w037"), "{drawn}");
        stream_mut(&mut ctx).push(vec![long_line(50, 38), long_line(51, 38)]);
        let drawn = text(&screen, &ctx, 60, 20);
        assert!(last(&drawn).ends_with("L51w037"), "{drawn}");
        for (width, height) in [(43, 12), (100, 30)] {
            let drawn = text(&screen, &ctx, width, height);
            assert!(last(&drawn).ends_with("L51w037"), "{drawn}");
        }
    }

    #[test]
    fn paging_shows_every_row() {
        let (mut ctx, mut screen) =
            viewer_over("oneoff-x", long_lines(30, 38), LiveState::Finished);
        stream_mut(&mut ctx).info.started_at.clear();
        let words: Vec<String> = long_lines(30, 38)
            .iter()
            .flat_map(|l| l.split(' ').map(str::to_owned).collect::<Vec<_>>())
            .collect();
        text(&screen, &ctx, 40, 12);
        // To the top, one row at a time, then down and up again by pages.
        for _ in 0..1000 {
            key(&mut screen, &mut ctx, KeyCode::Char('k'));
        }
        for code in [KeyCode::PageDown, KeyCode::PageUp] {
            let mut seen = String::new();
            let mut frame = text(&screen, &ctx, 40, 12);
            loop {
                seen.push_str(&frame);
                key(&mut screen, &mut ctx, code);
                let next = text(&screen, &ctx, 40, 12);
                if next == frame {
                    break;
                }
                frame = next;
            }
            let missing: Vec<&String> = words.iter().filter(|w| !seen.contains(*w)).collect();
            assert!(missing.is_empty(), "{code:?} jumped over {missing:?}");
        }
    }

    #[test]
    fn a_line_taller_than_the_body_is_read_to_its_end_row_by_row() {
        let (mut ctx, mut screen) =
            viewer_over("oneoff-x", long_lines(1, 100), LiveState::Finished);
        text(&screen, &ctx, 40, 10);
        for _ in 0..100 {
            key(&mut screen, &mut ctx, KeyCode::Char('k'));
        }
        assert!(text(&screen, &ctx, 40, 10).contains("L00w000"));
        let mut seen = String::new();
        for _ in 0..100 {
            seen.push_str(&text(&screen, &ctx, 40, 10));
            key(&mut screen, &mut ctx, KeyCode::Char('j'));
        }
        for word in long_line(0, 100).split(' ') {
            assert!(seen.contains(word), "{word} was never drawn");
        }
    }

    #[test]
    fn a_scrolled_view_over_wrapped_lines_keeps_its_place() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", long_lines(50, 38), LiveState::Running);
        stream_mut(&mut ctx).info.started_at.clear();
        text(&screen, &ctx, 60, 20);
        for _ in 0..4 {
            key(&mut screen, &mut ctx, KeyCode::PageUp);
        }
        let before = text(&screen, &ctx, 60, 20);
        stream_mut(&mut ctx).push(long_lines(5, 38));
        assert_eq!(text(&screen, &ctx, 60, 20), before, "lines arrived");
        // The first row still shows the line it showed, whatever the width.
        let line = |drawn: &str| body_of(drawn)[0][..3].to_owned();
        let at = line(&before);
        for width in [100, 30, 60] {
            assert_eq!(line(&text(&screen, &ctx, width, 20)), at, "{width}");
        }
        assert_eq!(text(&screen, &ctx, 60, 20), before, "back at the old width");
    }

    #[test]
    fn scrolling_down_while_following_keeps_following() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", long_lines(50, 38), LiveState::Running);
        stream_mut(&mut ctx).info.started_at.clear();
        let following = text(&screen, &ctx, 100, 20);
        for code in [KeyCode::PageDown, KeyCode::Char('j')] {
            key(&mut screen, &mut ctx, code);
            assert_eq!(text(&screen, &ctx, 100, 20), following, "{code:?}");
        }
        assert!(following.contains("[following]"), "{following}");
        // Scrolled up, too many pages down stop at the end and follow nothing.
        key(&mut screen, &mut ctx, KeyCode::PageUp);
        for _ in 0..5 {
            key(&mut screen, &mut ctx, KeyCode::PageDown);
        }
        let end = text(&screen, &ctx, 100, 20);
        assert!(!end.contains("[following]"), "{end}");
        assert_eq!(body_of(&end), body_of(&following));
        key(&mut screen, &mut ctx, KeyCode::Char('k'));
        let up = body_of(&text(&screen, &ctx, 100, 20));
        assert_eq!(up[1..], body_of(&end)[..up.len() - 1], "one row up");
    }

    fn say(ctx: &mut AppContext, message: &str) {
        ctx.status_message = Some((message.to_owned(), std::time::Instant::now()));
    }

    #[test]
    fn a_status_message_is_drawn_in_the_footer() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(60), LiveState::Running);
        let sent = "Not sent to demo: the run has ended";
        say(&mut ctx, sent);
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(drawn.contains(sent), "{drawn}");
        assert!(drawn.contains("line 59"), "the newest line stays: {drawn}");
        // An open input and a notice of the screen itself come first.
        key(&mut screen, &mut ctx, KeyCode::Char('i'));
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(
            drawn.contains("message> ") && !drawn.contains(sent),
            "{drawn}"
        );
        key(&mut screen, &mut ctx, KeyCode::Esc);
        key(&mut screen, &mut ctx, KeyCode::Char('u'));
        let drawn = text(&screen, &ctx, 100, 20);
        assert!(
            drawn.contains("not in the run list") && !drawn.contains(sent),
            "{drawn}"
        );
        // Without a message the keys come back.
        ctx.status_message = None;
        key(&mut screen, &mut ctx, KeyCode::Char('j'));
        assert!(text(&screen, &ctx, 100, 20).contains("f follow"));
    }

    #[test]
    fn a_long_status_message_wraps_and_a_hostile_one_is_escaped() {
        let (mut ctx, screen) = viewer_over("oneoff-x", numbered(60), LiveState::Running);
        let message = format!("{} the-end", "word ".repeat(28).trim_end());
        assert!(message.len() >= 145, "{}", message.len());
        say(&mut ctx, &message);
        let drawn = text(&screen, &ctx, 80, 20);
        assert!(drawn.contains("the-end"), "{drawn}");
        assert!(drawn.contains("line 59"), "{drawn}");
        // More than three rows end in an ellipsis, and the body keeps a row.
        say(&mut ctx, &"word ".repeat(200));
        for height in [20, 6] {
            let drawn = text(&screen, &ctx, 80, height);
            assert!(drawn.contains('…'), "{drawn}");
            assert!(drawn.contains("line 59"), "{drawn}");
        }
        assert_eq!(
            text(&screen, &ctx, 80, 20).matches("word word").count(),
            3 * 7
        );
        say(&mut ctx, "evil\u{1b}[31m\u{202e}txt");
        let drawn = text(&screen, &ctx, 80, 20);
        assert!(!drawn.contains(['\u{1b}', '\u{202e}']), "{drawn:?}");
    }

    #[test]
    fn a_preparing_run_says_so() {
        let (mut ctx, mut screen) = viewer_over("oneoff-x", numbered(3), LiveState::Preparing);
        assert!(text(&screen, &ctx, 100, 20).contains("oneoff-x  preparing"));
        for k in ['i', 'b'] {
            key(&mut screen, &mut ctx, KeyCode::Char(k));
            assert!(screen.composer.is_none() && screen.soft_input.is_none());
            let drawn = text(&screen, &ctx, 100, 20);
            assert!(drawn.contains("the run is still starting"), "{k}: {drawn}");
        }
    }

    #[test]
    fn u_on_a_paused_landing_asks_what_the_run_list_asks() {
        use crate::oneoff::cancel::StopKind;
        let id = "oneoff-20261103-100000";
        let mut view = crate::ui::screens::oneoff::tests::finished_view("x");
        view.record.run_id = id.to_owned();
        view.record.dispatch_tip = Some("a".repeat(40));
        view.record.dispatch_branch = Some("release".to_owned());
        view.record.changed_files = vec![".github/workflows/ci.yml".to_owned()];
        view.record.land_failure = Some(crate::oneoff::store::LandFailure {
            at: "2026-11-03T11:00:00Z".to_owned(),
            reason: "paused".to_owned(),
            conflicted: Vec::new(),
            attempts: Vec::new(),
            stop: Some(StopKind::Pause),
        });
        let (mut ctx, mut screen) = viewer_over(id, numbered(3), LiveState::Finished);
        let set = |ctx: &mut AppContext, view: &crate::oneoff::store::OneoffView| {
            ctx.view_cache.get_mut(ALIAS).unwrap().oneoff_runs = vec![view.clone()];
        };
        set(&mut ctx, &view);
        let ScreenAction::Push(ask) = key(&mut screen, &mut ctx, KeyCode::Char('u')) else {
            panic!("the question is pushed");
        };
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        t.draw(|f| ask.render(f, f.area(), &ctx)).unwrap();
        let drawn: String = t
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(drawn.contains("into release"), "{drawn}");
        assert!(drawn.contains(".github/workflows/ci.yml"), "{drawn}");

        // Dispatched on a detached HEAD: nothing is asked, and the notice says what to run.
        view.record.dispatch_branch = None;
        view.record.dispatch_detached = true;
        set(&mut ctx, &view);
        assert!(matches!(
            key(&mut screen, &mut ctx, KeyCode::Char('u')),
            ScreenAction::None
        ));
        let drawn = text(&screen, &ctx, 80, 20);
        assert!(drawn.contains("--into"), "{drawn}");
        assert!(drawn.contains("<branch>`"), "to its end: {drawn}");
    }
}
