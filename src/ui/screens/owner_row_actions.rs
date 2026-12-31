//! The one action model behind the Owner rows of both screens, so their footers agree and list no
//! dead key.
//! [`row_actions`] is pure, callable while rendering: refusals that need I/O stay in the key arms,
//! the others are the very texts the hotkeys print. Screen differences are only [`INBOX_ONLY`] and
//! [`OWNER_BLOCK_ONLY`].

use super::detail::{fit_cells, fit_footer, fit_spans, shown, FooterToken};
use super::owner_actions;
use super::owner_block::{self, Fold, GroupKey, RowSrc, SubStop};
use super::owner_settle;
use super::settle_pending::PendingSettle;
use super::AppContext;
use crate::state_reader::owner_items::{Kind, Lane, OwnerGroup};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Inbox,
    OwnerBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ActionId {
    Run,
    Settle,
    Open,
    Acknowledge,
    Copy,
    GoToProject,
    Toggle,
}

/// `g` opens a row's project; in the Owner block you are already in it and `g` means "first row".
pub(crate) const INBOX_ONLY: &[ActionId] = &[ActionId::GoToProject];

/// Empty: the inbox offers every Owner block action.
pub(crate) const OWNER_BLOCK_ONLY: &[ActionId] = &[];

pub(crate) const SETTLE_FOLD_LINE_REFUSAL: &str = "Select a check or a group row to settle it";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    /// Applies to the kind but cannot run now; the text is what the hotkey prints.
    Blocked(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FooterHint {
    /// The bracketed key, `[v]`.
    pub(crate) key: String,
    /// The label after the key, `run`.
    pub(crate) short: String,
    /// The label when there is room, `run /gsd-verify-work 16`.
    pub(crate) long: Option<String>,
    /// Footer drop priority (1 is kept longest).
    pub(crate) priority: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowAction {
    pub(crate) id: ActionId,
    pub(crate) key: KeyCode,
    /// The key as the menu spells it: `v`, `A`, `Space`.
    pub(crate) key_label: &'static str,
    pub(crate) label: &'static str,
    /// The command, the target or what the action does, or, when blocked, the reason.
    pub(crate) detail: String,
    pub(crate) footer: FooterHint,
    pub(crate) availability: Availability,
}

impl RowAction {
    pub(crate) fn is_ready(&self) -> bool {
        self.availability == Availability::Ready
    }
}

/// Looked up by identity at key time: the digest's group, else a merged row's entry, else the row's
/// own (a BLOCKED aggregate has none; the run path refuses it by lane).
pub(crate) fn row_group(ctx: &AppContext, alias: &str, src: &RowSrc) -> OwnerGroup {
    let fold_days = ctx.config.preferences.owner_fold_days();
    ctx.owner_digest(alias)
        .and_then(|digest| {
            owner_block::group_for(digest, &src.key).or_else(|| {
                owner_block::entry_for(digest, &src.key, fold_days).map(|entry| entry.group)
            })
        })
        .unwrap_or_else(|| src.group.clone())
}

/// The covering [`PendingSettle`] that is not done, i.e. while the row shows `settling...`; `x`
/// then offers `stop waiting`.
pub(crate) fn pending_settle<'a>(
    ctx: &'a AppContext,
    alias: &str,
    src: &RowSrc,
) -> Option<&'a PendingSettle> {
    ctx.settle_pending
        .for_row(alias, src)
        .filter(|entry| !entry.is_done())
}

fn action(
    id: ActionId,
    key_label: &'static str,
    label: &'static str,
    footer_rest: &str,
    detail: String,
    availability: Availability,
) -> RowAction {
    let key = if id == ActionId::Toggle {
        KeyCode::Char(' ')
    } else {
        KeyCode::Char(key_label.chars().next().unwrap_or(' '))
    };
    RowAction {
        id,
        key,
        key_label,
        label,
        detail,
        footer: FooterHint {
            key: format!("[{key_label}]"),
            short: footer_rest.to_owned(),
            long: None,
            priority: if id == ActionId::Toggle { 2 } else { 1 },
        },
        availability,
    }
}

fn availability_of(refusal: Option<String>) -> Availability {
    refusal.map_or(Availability::Ready, Availability::Blocked)
}

/// In the order `v`, `x`, `o`, `A`, `y`, `g`, Space. On a `sub_stop`, `x` settles that one check.
pub(crate) fn row_actions(
    ctx: &AppContext,
    host: Host,
    alias: &str,
    src: &RowSrc,
    sub_stop: Option<&SubStop>,
    expanded: bool,
) -> Vec<RowAction> {
    let group = row_group(ctx, alias, src);
    let blocked = group.lane == Lane::Blocked || src.group.lane == Lane::Blocked;
    let file_name = src
        .files
        .iter()
        .find(|file| !file.is_empty())
        .map_or("", |file| owner_actions::basename(file));
    let mut out: Vec<RowAction> = Vec::new();

    // BLOCKED work and rows without a command never carry `v`; an unsafe token blocks it with
    // `run_plan`'s reason.
    if !blocked && group.run.is_some() {
        match owner_actions::run_plan(ctx, alias, &group) {
            Ok(plan) => {
                let command = shown(&plan.typed_command());
                let detail = if plan.live_session.is_some() {
                    format!("focus the live session, type {command}")
                } else {
                    command.clone()
                };
                let mut run = action(
                    ActionId::Run,
                    "v",
                    "run",
                    "run",
                    detail,
                    Availability::Ready,
                );
                run.footer.long = Some(format!("run {command}"));
                out.push(run);
            }
            Err(message) => out.push(action(
                ActionId::Run,
                "v",
                "run",
                "run",
                message.clone(),
                Availability::Blocked(message),
            )),
        }
    }

    // A pending settle turns `x` into `stop waiting`; else the lane and scope rule hides it and
    // other refusals block it.
    let fold_days = ctx.config.preferences.owner_fold_days();
    let groups = ctx
        .owner_digest(alias)
        .map(|digest| owner_settle::groups_behind(digest, &src.key, fold_days))
        .unwrap_or_default();
    let refusal = groups
        .iter()
        .find_map(|group| owner_settle::settle_group_refusal(group).err());
    if pending_settle(ctx, alias, src).is_some() {
        out.push(action(
            ActionId::Settle,
            "x",
            "stop waiting",
            "stop waiting",
            "settle may still run; clears the badge here, asks first".to_owned(),
            Availability::Ready,
        ));
    } else if !groups.is_empty() && !refusal.is_some_and(|refusal| !refusal.unreadable) {
        let item = match sub_stop {
            Some(SubStop::Item(id)) => Some(id.as_str()),
            _ => None,
        };
        let availability =
            availability_of(owner_settle::settle_refusal(ctx, alias, &src.key, item));
        let detail = match &availability {
            Availability::Blocked(message) => message.clone(),
            Availability::Ready if item.is_some() => {
                "record this check as skipped, asks first".to_owned()
            }
            Availability::Ready => "record whole phase as skipped, asks first".to_owned(),
        };
        out.push(action(
            ActionId::Settle,
            "x",
            "settle",
            "settle",
            detail,
            availability,
        ));
    }

    // `o` needs exactly one source file.
    let refusal = owner_actions::open_files_refusal(&src.files);
    let detail = match &refusal {
        Some(message) => message.clone(),
        None => format!("{}, read-only", shown(file_name)),
    };
    out.push(action(
        ActionId::Open,
        "o",
        "open",
        "pen",
        detail,
        availability_of(refusal),
    ));

    // A merged row is file-level, so `A` never picks one; kinds without a gsd-core category,
    // BLOCKED work and acknowledged files never carry it.
    if src.parts.len() > 1 {
        let message = owner_actions::merged_ack_refusal(src.parts.len());
        out.push(action(
            ActionId::Acknowledge,
            "A",
            "acknowledge",
            "ck",
            message.clone(),
            Availability::Blocked(message),
        ));
    } else if !blocked
        && !group.acknowledged
        && !matches!(
            group.kind,
            Kind::Handoff | Kind::Checkpoint | Kind::Deferred
        )
    {
        let availability = availability_of(owner_actions::ack_refusal(ctx, alias, &group));
        let detail = match &availability {
            Availability::Blocked(message) => message.clone(),
            Availability::Ready => "hide this file until it changes, asks first".to_owned(),
        };
        out.push(action(
            ActionId::Acknowledge,
            "A",
            "acknowledge",
            "ck",
            detail,
            availability,
        ));
    }

    out.push(action(
        ActionId::Copy,
        "y",
        "copy checklist",
        "copy",
        "as gsd-meta-manager inbox prints it".to_owned(),
        Availability::Ready,
    ));

    // `g`: [`INBOX_ONLY`] removes it from the Owner block.
    out.push(action(
        ActionId::GoToProject,
        "g",
        "go to project",
        "oto",
        format!("{}: Phases tab, same group", shown(alias)),
        Availability::Ready,
    ));

    let collapse = expanded || sub_stop.is_some();
    out.push(action(
        ActionId::Toggle,
        "Space",
        if collapse { "collapse" } else { "expand" },
        if collapse { "collapse" } else { "expand" },
        "checks and source file".to_owned(),
        Availability::Ready,
    ));
    out.retain(|action| offered(host, action.id));
    out
}

/// The one place [`INBOX_ONLY`] and [`OWNER_BLOCK_ONLY`] take effect.
fn offered(host: Host, id: ActionId) -> bool {
    match host {
        Host::Inbox => !OWNER_BLOCK_ONLY.contains(&id),
        Host::OwnerBlock => !INBOX_ONLY.contains(&id),
    }
}

/// Old debt copies, Space opens or closes. What `y` copies (fleet or project) is decided in the
/// copy path.
pub(crate) fn fold_line_actions(fold: Option<Fold>, open: bool) -> Vec<RowAction> {
    let mut out = Vec::new();
    if fold == Some(Fold::OldDebt) {
        out.push(action(
            ActionId::Copy,
            "y",
            "copy checklist",
            "copy",
            "as gsd-meta-manager inbox prints it".to_owned(),
            Availability::Ready,
        ));
    }
    if matches!(fold, Some(Fold::OldDebt | Fold::Stale | Fold::Acknowledged)) {
        let word = if open { "close" } else { "open" };
        out.push(action(
            ActionId::Toggle,
            "Space",
            word,
            word,
            "the fold's rows".to_owned(),
            Availability::Ready,
        ));
    }
    out
}

/// What Enter does under the cursor, as the footer words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Enter {
    /// A group or debug row: Enter opens its action menu.
    Actions,
    /// A check or `file PATH` line: Enter opens the file there.
    View,
    OpenFold,
    CloseFold,
    /// Enter does nothing here (the Triage fold, an empty screen).
    Nothing,
}

/// Where Esc goes, in the footer's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chrome {
    /// The inbox: `[Esc]back`.
    Back,
    /// The Owner block, phase list below: `[Esc]phases` and `[q]uit`.
    Phases,
    /// The Owner block with an empty phase list: `[Esc]tab bar` and `[q]uit`.
    TabBar,
}

/// Only keys that act on the row. `[?]help` is appended after fitting and never dropped; the fit
/// order is [`fit_footer`]'s.
pub(crate) fn footer_spans(
    host: Host,
    actions: &[RowAction],
    enter: Enter,
    fold_nav: bool,
    chrome: Chrome,
    width: usize,
) -> Line<'static> {
    let mut tokens = vec![FooterToken::owned(
        "[j/k]".to_owned(),
        "move  ".to_owned(),
        3,
    )];
    if fold_nav {
        tokens.push(FooterToken::owned(
            "[\u{2190}/\u{2192}]".to_owned(),
            "fold  ".to_owned(),
            1,
        ));
    }
    let word = match enter {
        Enter::Actions => Some("actions"),
        Enter::View => Some("view"),
        Enter::OpenFold => Some("open"),
        Enter::CloseFold => Some("close"),
        Enter::Nothing => None,
    };
    if let Some(word) = word {
        tokens.push(FooterToken::owned(
            "[Enter]".to_owned(),
            format!("{word}  "),
            1,
        ));
    }
    for action in actions.iter().filter(|action| action.is_ready()) {
        // On the fold line Enter itself opens or closes, so Space is not repeated there.
        if action.id == ActionId::Toggle && !matches!(enter, Enter::Actions | Enter::View) {
            continue;
        }
        let hint = &action.footer;
        let token = match &hint.long {
            Some(long) => FooterToken::owned(hint.key.clone(), format!("{long}  "), hint.priority)
                .with_short(hint.key.clone(), format!("{}  ", hint.short)),
            None => {
                FooterToken::owned(hint.key.clone(), format!("{}  ", hint.short), hint.priority)
            }
        };
        tokens.push(token);
    }
    match chrome {
        Chrome::Back => tokens.push(FooterToken::owned(
            "[Esc]".to_owned(),
            "back  ".to_owned(),
            2,
        )),
        Chrome::Phases => {
            tokens.push(FooterToken::owned(
                "[Esc]".to_owned(),
                "phases  ".to_owned(),
                2,
            ));
        }
        Chrome::TabBar => {
            tokens.push(FooterToken::owned(
                "[Esc]".to_owned(),
                "tab bar  ".to_owned(),
                2,
            ));
        }
    }
    if host == Host::OwnerBlock {
        tokens.push(FooterToken::owned("[q]".to_owned(), "uit  ".to_owned(), 3));
    }
    fit_spans(fit_footer(tokens, width), width)
}

/// Entries are not kept: every frame and key recomputes them from [`row_actions`], so no command or
/// reason goes stale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionMenu {
    pub(crate) alias: String,
    /// Identity, never an index: a refresh may move it.
    pub(crate) key: GroupKey,
    selected: ActionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuKey {
    /// Swallowed: the menu stays as it is (or moved its selection).
    Stay,
    Close,
    /// The menu closes and the host handles this key as if it had been typed.
    Run(KeyCode),
}

impl ActionMenu {
    /// Preselects `v` when ready, else the first ready entry. `None` when the row has no entry.
    pub(crate) fn open(alias: &str, key: GroupKey, actions: &[RowAction]) -> Option<Self> {
        let selected = actions
            .iter()
            .find(|action| action.id == ActionId::Run && action.is_ready())
            .or_else(|| actions.iter().find(|action| action.is_ready()))
            .or_else(|| actions.first())?
            .id;
        Some(Self {
            alias: alias.to_owned(),
            key,
            selected,
        })
    }

    /// Moves the selection to the nearest listed (preferably ready) entry. Called before every key
    /// and frame, so Enter runs the entry the marker shows, whatever a refresh did.
    pub(crate) fn reconcile(&mut self, actions: &[RowAction]) {
        let ready = actions.iter().any(RowAction::is_ready);
        let pool = |action: &&RowAction| action.is_ready() || !ready;
        if actions
            .iter()
            .filter(pool)
            .any(|action| action.id == self.selected)
        {
            return;
        }
        let from = self.selected as i16;
        if let Some(near) = actions
            .iter()
            .filter(pool)
            .min_by_key(|action| (i16::abs(action.id as i16 - from), action.id as i16))
        {
            self.selected = near.id;
        }
    }

    pub(crate) fn selected(&self) -> ActionId {
        self.selected
    }

    /// A letter or Space naming an entry runs it even when blocked (the hotkey prints why).
    pub(crate) fn key(
        &mut self,
        actions: &[RowAction],
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> MenuKey {
        let plain = owner_actions::is_plain_action_key(modifiers);
        self.reconcile(actions);
        match code {
            KeyCode::Esc => MenuKey::Close,
            KeyCode::Char('q') if plain => MenuKey::Close,
            KeyCode::Char('j') | KeyCode::Down => {
                self.step(actions, true);
                MenuKey::Stay
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.step(actions, false);
                MenuKey::Stay
            }
            KeyCode::Enter => actions
                .iter()
                .find(|action| action.id == self.selected)
                .map_or(MenuKey::Stay, |action| MenuKey::Run(action.key)),
            KeyCode::Char(_) if plain => actions
                .iter()
                .find(|action| action.key == code)
                .map_or(MenuKey::Stay, |action| MenuKey::Run(action.key)),
            _ => MenuKey::Stay,
        }
    }

    /// [`reconcile`](Self::reconcile) has already put the selection on a ready entry, if any.
    fn step(&mut self, actions: &[RowAction], forward: bool) {
        let ready: Vec<ActionId> = actions
            .iter()
            .filter(|action| action.is_ready())
            .map(|action| action.id)
            .collect();
        let at = ready.iter().position(|id| *id == self.selected);
        let to = match (at, forward) {
            (Some(at), true) => (at + 1).min(ready.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
            (None, true) => 0,
            (None, false) => ready.len().saturating_sub(1),
        };
        if let Some(id) = ready.get(to) {
            self.selected = *id;
        }
    }
}

const MENU_LEAD: usize = 2 + 6 + 16;

/// A word wider than `room` is left for the caller's `fit_cells` to cut.
fn wrap_words(text: &str, room: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let wide =
            owner_block::cells(&row) + usize::from(!row.is_empty()) + owner_block::cells(word);
        if !row.is_empty() && wide > room {
            rows.push(std::mem::take(&mut row));
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(word);
    }
    rows.push(row);
    rows
}

/// A blocked entry wraps its reason, so it is whole at 80 columns. Also returns the selected
/// entry's line range.
fn menu_lines(
    actions: &[RowAction],
    selected: ActionId,
    inner: usize,
) -> (Vec<Line<'static>>, std::ops::Range<usize>) {
    let mut out = Vec::new();
    let mut at = 0..0;
    for action in actions {
        let pick = action.id == selected;
        let first = out.len();
        let marker = if pick { "> " } else { "  " };
        let lead = format!(
            "{marker}{:<6}{:<16}",
            fit_cells(action.key_label, 6),
            fit_cells(action.label, 16)
        );
        let mut style = Style::default();
        if !action.is_ready() {
            style = style.add_modifier(Modifier::DIM);
        }
        if pick {
            style = style
                .add_modifier(Modifier::BOLD)
                .fg(Color::Cyan)
                .remove_modifier(Modifier::DIM);
        }
        let room = inner.saturating_sub(MENU_LEAD);
        match &action.availability {
            Availability::Ready => out.push(Line::from(Span::styled(
                fit_cells(&format!("{lead}{}", action.detail), inner),
                style,
            ))),
            Availability::Blocked(reason) => {
                let rows = wrap_words(&format!("({})", shown(reason)), room.max(8));
                for (n, row) in rows.into_iter().enumerate() {
                    let head = if n == 0 {
                        lead.clone()
                    } else {
                        " ".repeat(MENU_LEAD)
                    };
                    out.push(Line::from(Span::styled(
                        fit_cells(&format!("{head}{row}"), inner),
                        style,
                    )));
                }
            }
        }
        if pick {
            at = first..out.len();
        }
    }
    (out, at)
}

/// The least scroll that shows the end of `selected`, never past its start.
fn scroll_to(selected: &std::ops::Range<usize>, total: usize, rows: usize) -> usize {
    if total <= rows {
        return 0;
    }
    selected
        .end
        .saturating_sub(rows)
        .min(selected.start)
        .min(total - rows)
}

/// Below `anchor`, flipped above when it does not fit, centered without one; entries scroll in a
/// short frame. Draw it last.
pub(crate) fn render_menu(
    frame: &mut Frame,
    area: Rect,
    anchor: Option<Rect>,
    actions: &[RowAction],
    selected: ActionId,
) {
    if actions.is_empty() || area.width < 8 || area.height < 3 {
        return;
    }
    let max_width = usize::from(area.width.saturating_sub(2)).clamp(1, 76);
    let longest = actions
        .iter()
        .map(|action| MENU_LEAD + owner_block::cells(&shown(&action.detail)))
        .max()
        .unwrap_or(0);
    let width = (longest + 4).clamp(30, 76).min(max_width.max(8));
    let inner = width.saturating_sub(2);
    let (lines, at) = menu_lines(actions, selected, inner);
    let width = u16::try_from(width).unwrap_or(u16::MAX).min(area.width);
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    // A frame shorter than the menu scrolls the entries, never the box.
    let scroll = scroll_to(&at, lines.len(), usize::from(height.saturating_sub(2)));
    let (x, y) = match anchor {
        Some(row) => {
            let x = (area.x + 2)
                .max(row.x + 2)
                .min(area.right().saturating_sub(width));
            let below = row.y.saturating_add(1);
            let y = if below + height <= area.bottom() {
                below
            } else if row.y >= area.y + height {
                row.y - height
            } else {
                area.bottom().saturating_sub(height)
            };
            (x, y)
        }
        None => (
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
        ),
    };
    let rect = Rect {
        x,
        y: y.max(area.y),
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(" Actions ")
        .title_bottom(" [Enter]run  [Esc]close ");
    let scroll = u16::try_from(scroll).unwrap_or(u16::MAX);
    frame.render_widget(Paragraph::new(lines).block(block).scroll((scroll, 0)), rect);
}

/// A menu whose row is gone (`None`) is cleared from `slot` here, so it can neither come back nor
/// swallow the next key.
pub(crate) fn render_open_menu(
    frame: &mut Frame,
    area: Rect,
    anchor: Option<Rect>,
    slot: &std::cell::RefCell<Option<ActionMenu>>,
    actions: Option<Vec<RowAction>>,
) {
    let mut slot = slot.borrow_mut();
    let Some(menu) = slot.as_mut() else {
        return;
    };
    let Some(actions) = actions else {
        *slot = None;
        return;
    };
    menu.reconcile(&actions);
    render_menu(frame, area, anchor, &actions, menu.selected());
}

/// One digest that holds every row kind the action table names, for the model,
/// footer and menu tests of both hosts.
#[cfg(test)]
pub(crate) mod fixture {
    use super::super::owner_block::sample_owner_digest;
    use crate::state_reader::owner_items::{
        GroupCounts, Kind, Lane, OwnerDigest, OwnerGroup, RunCommand, RunVerb, Scope,
    };

    pub(crate) const ALIAS: &str = "dune-app";

    /// `A` refuses a project with no known milestone version.
    pub(crate) fn known_milestone(ctx: &mut crate::ui::screens::AppContext, alias: &str) {
        if let Some(state) = ctx.project_states.get_mut(alias) {
            state.milestone = "v1.0".to_owned();
        }
    }

    fn run(verb: RunVerb, phase: Option<&str>, workstream: Option<&str>) -> Option<RunCommand> {
        Some(RunCommand {
            verb,
            phase: phase.map(str::to_owned),
            workstream: workstream.map(str::to_owned),
            role: None,
        })
    }

    /// The Phases-tab digest made faithful to the reader, plus a CONTEXT, an unreadable, a
    /// merged-pair and a two-file BLOCKED row.
    pub(crate) fn digest() -> OwnerDigest {
        let mut digest = sample_owner_digest();
        for group in &mut digest.groups {
            group.run = match (group.lane, group.kind, &group.scope) {
                (_, _, Scope::Archived { .. }) => None,
                (Lane::Blocked | Lane::Deferred, _, _) => None,
                (_, Kind::Debug, _) => run(RunVerb::Debug, None, None),
                (_, Kind::Handoff, _) => {
                    run(RunVerb::ResumeWork, None, group.workstream.as_deref())
                }
                (Lane::Fix, _, _) => run(RunVerb::PlanPhaseGaps, Some(&group.phase), None),
                (Lane::Test, _, _) => run(RunVerb::VerifyWork, Some(&group.phase), None),
                (Lane::Decide, _, _) => None,
            };
            group.command = group.run.as_ref().map(ToString::to_string);
            if group.kind == Kind::Debug {
                group.file = ".planning/debug/widget-tap-bug.md".to_owned();
            }
        }
        for group in &mut digest.groups {
            if group.lane == Lane::Blocked && group.kind == Kind::Verification {
                group.file = format!("phases/{0}/{0}-VERIFICATION.md", group.phase);
            }
        }
        let template = digest
            .groups
            .iter()
            .find(|group| group.lane == Lane::Test && group.phase == "25")
            .cloned()
            .expect("a current TEST group");
        let make = |lane: Lane, kind: Kind, phase: &str, file: &str| OwnerGroup {
            lane,
            kind,
            phase: phase.to_owned(),
            file: file.to_owned(),
            workstream: None,
            scope: Scope::Current,
            acknowledged: false,
            counts: GroupCounts::default(),
            items: Vec::new(),
            run: None,
            command: None,
            closes_phase: false,
            bookkeeping_only: false,
            ..template.clone()
        };
        let mut context = make(
            Lane::Decide,
            Kind::ContextQuestions,
            "27",
            "phases/27/27-CONTEXT.md",
        );
        context.phase_name = "ask-first".to_owned();
        let mut unreadable = make(Lane::Test, Kind::Uat, "28", "phases/28/28-UAT.md");
        unreadable.phase_name = "garbled".to_owned();
        unreadable.counts.unreadable = 1;
        let mut pair_uat = make(Lane::Test, Kind::Uat, "29", "phases/29/29-UAT.md");
        pair_uat.phase_name = "twin".to_owned();
        pair_uat.items = template.items.clone();
        pair_uat.counts.checks = template.items.len();
        pair_uat.run = run(RunVerb::VerifyWork, Some("29"), None);
        pair_uat.command = pair_uat.run.as_ref().map(ToString::to_string);
        let mut pair_ver = pair_uat.clone();
        pair_ver.kind = Kind::Verification;
        pair_ver.file = "phases/29/29-VERIFICATION.md".to_owned();
        digest
            .groups
            .extend([context, unreadable, pair_uat, pair_ver]);
        digest
    }

    pub(crate) const UNSAFE_TOKEN_REFUSAL: &str =
        "Refused: 24; rm -rf is not a safe phase token; nothing started";

    /// Give the commands of phase 24 an unsafe phase token, so that `v` is blocked there.
    pub(crate) fn break_token(digest: &mut OwnerDigest) {
        for group in &mut digest.groups {
            if group.phase == "24" {
                if let Some(run) = group.run.as_mut() {
                    run.phase = Some("24; rm -rf".to_owned());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{digest, ALIAS};
    use super::*;
    use crate::state_reader::owner_items::OwnerDigest;
    use crate::ui::screens::inbox::{self, InboxRow, LaneFilter};
    use crate::ui::screens::owner_block::{GroupKey, OwnerBlockState, Stop};
    use crate::ui::screens::settle_pending::{PendingSettle, Stage};
    use crate::ui::screens::tests::{ctx_with_aliases, owe};
    use ratatui::style::{Color, Modifier};

    fn ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&[ALIAS]);
        fixture::known_milestone(&mut ctx, ALIAS);
        owe(&mut ctx, ALIAS, digest());
        ctx.inbox_view.filter = LaneFilter::All;
        ctx.inbox_view.open_folds.insert(Fold::OldDebt);
        ctx.inbox_view.open_folds.insert(Fold::Acknowledged);
        ctx
    }

    fn unsafe_token_ctx() -> AppContext {
        let mut ctx = ctx();
        let mut broken = digest();
        fixture::break_token(&mut broken);
        owe(&mut ctx, ALIAS, broken);
        ctx
    }

    fn owner_rows(ctx: &AppContext) -> Vec<(GroupKey, RowSrc)> {
        let digest = ctx.owner_digest(ALIAS).expect("digest");
        let mut view = OwnerBlockState::default();
        view.open_folds.insert(Fold::OldDebt);
        view.open_folds.insert(Fold::Acknowledged);
        owner_block::skeleton(digest, &view)
            .stops
            .into_iter()
            .filter_map(|stop| match stop {
                Stop::Row(key) => owner_block::row_src_for(digest, &key).map(|src| (key, src)),
                Stop::FoldLine => None,
            })
            .collect()
    }

    fn inbox_rows(ctx: &AppContext) -> Vec<InboxRow> {
        inbox::stop_rows(ctx)
    }

    fn of_owner(
        ctx: &AppContext,
        src: &RowSrc,
        sub: Option<&SubStop>,
        expanded: bool,
    ) -> Vec<RowAction> {
        row_actions(ctx, Host::OwnerBlock, ALIAS, src, sub, expanded)
    }

    fn of_inbox(
        ctx: &AppContext,
        src: &RowSrc,
        sub: Option<&SubStop>,
        expanded: bool,
    ) -> Vec<RowAction> {
        row_actions(ctx, Host::Inbox, ALIAS, src, sub, expanded)
    }

    fn find(rows: &[(GroupKey, RowSrc)], pick: impl Fn(&RowSrc) -> bool) -> &RowSrc {
        rows.iter()
            .map(|(_, src)| src)
            .find(|src| pick(src))
            .expect("the fixture row")
    }

    fn get(actions: &[RowAction], id: ActionId) -> Option<&RowAction> {
        actions.iter().find(|action| action.id == id)
    }

    fn ready(actions: &[RowAction], id: ActionId, detail: &str) {
        let action = get(actions, id).unwrap_or_else(|| panic!("{id:?} is offered"));
        assert_eq!(action.availability, Availability::Ready, "{id:?}");
        assert_eq!(action.detail, detail, "{id:?}");
    }

    fn blocked(actions: &[RowAction], id: ActionId, reason: &str) {
        let action = get(actions, id).unwrap_or_else(|| panic!("{id:?} is offered"));
        assert_eq!(
            action.availability,
            Availability::Blocked(reason.to_owned()),
            "{id:?}"
        );
        assert_eq!(action.detail, reason, "{id:?}");
    }

    fn ids(actions: &[RowAction]) -> Vec<ActionId> {
        actions.iter().map(|action| action.id).collect()
    }

    #[test]
    fn the_model_matches_the_action_table_row_by_row() {
        use ActionId::{Acknowledge, Copy, Open, Run, Settle, Toggle};
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let copy = "as gsd-meta-manager inbox prints it";

        let test = find(&rows, |s| s.key.phase == "24");
        let a = of_owner(&ctx, test, None, false);
        assert_eq!(ids(&a), [Run, Settle, Open, Acknowledge, Copy, Toggle]);
        ready(&a, Run, "/gsd-verify-work 24");
        ready(&a, Settle, "record whole phase as skipped, asks first");
        ready(&a, Open, "24-UAT.md, read-only");
        ready(
            &a,
            Acknowledge,
            "hide this file until it changes, asks first",
        );
        ready(&a, Copy, copy);
        ready(&a, Toggle, "checks and source file");
        assert_eq!(get(&a, Toggle).map(|t| t.label), Some("expand"));
        let inbox_a = of_inbox(&ctx, test, None, false);
        ready(
            &inbox_a,
            ActionId::GoToProject,
            "dune-app: Phases tab, same group",
        );
        // A sub-stop collapses; a check line settles that one check.
        let check = SubStop::Item("check 0".to_owned());
        let a = of_owner(&ctx, test, Some(&check), true);
        ready(&a, Settle, "record this check as skipped, asks first");
        assert_eq!(get(&a, Toggle).map(|t| t.label), Some("collapse"));
        let a = of_owner(
            &ctx,
            test,
            Some(&SubStop::File(test.group.file.clone())),
            true,
        );
        ready(&a, Settle, "record whole phase as skipped, asks first");

        let fix = find(&rows, |s| {
            s.group.lane == Lane::Fix && !s.group.acknowledged && s.key.scope_label.is_none()
        });
        let a = of_owner(&ctx, fix, None, false);
        assert_eq!(ids(&a), [Run, Open, Acknowledge, Copy, Toggle]);
        ready(&a, Run, "/gsd-plan-phase 25 --gaps");

        // DECIDE: CONTEXT questions have no command and no settle.
        let ctx_q = find(&rows, |s| s.group.kind == Kind::ContextQuestions);
        let a = of_owner(&ctx, ctx_q, None, false);
        assert_eq!(ids(&a), [Open, Acknowledge, Copy, Toggle]);

        // DECIDE: a handoff resumes, and cannot be acknowledged.
        let handoff = find(&rows, |s| s.group.kind == Kind::Handoff);
        let a = of_owner(&ctx, handoff, None, false);
        assert_eq!(ids(&a), [Run, Open, Copy, Toggle]);
        ready(&a, Run, "/gsd-resume-work --ws v14");

        // A debug investigation runs /gsd-debug and acknowledges by slug.
        let debug = find(&rows, |s| s.group.kind == Kind::Debug);
        let a = of_owner(&ctx, debug, None, false);
        assert_eq!(ids(&a), [Run, Open, Acknowledge, Copy, Toggle]);
        ready(&a, Run, "/gsd-debug");
        ready(
            &a,
            Acknowledge,
            "hide this file until it changes, asks first",
        );

        // BLOCKED aggregate over two files: settle the phase, no command, no ack,
        // and `o` is blocked with the count text.
        let blocked_row = find(&rows, |s| {
            s.group.lane == Lane::Blocked && s.key.scope_label.is_none()
        });
        let a = of_owner(&ctx, blocked_row, None, false);
        assert_eq!(ids(&a), [Settle, Open, Copy, Toggle]);
        ready(&a, Settle, "record whole phase as skipped, asks first");
        blocked(
            &a,
            Open,
            "2 files behind this row: expand it and press Enter on a file line",
        );

        // An unreadable source has no command, and blocks `x`.
        let bad = find(&rows, |s| s.key.phase == "28");
        let a = of_owner(&ctx, bad, None, false);
        assert_eq!(ids(&a), [Settle, Open, Acknowledge, Copy, Toggle]);
        blocked(&a, Settle, owner_settle::UNREADABLE_REFUSAL);
        assert_eq!(get(&a, Open).map(RowAction::is_ready), Some(true));

        // Old debt rows carry no command and no settle; acknowledge targets the
        // archived milestone.
        let old = find(&rows, |s| {
            s.key.scope_label.is_some() && s.group.lane == Lane::Test
        });
        let a = of_owner(&ctx, old, None, false);
        assert_eq!(ids(&a), [Open, Acknowledge, Copy, Toggle]);

        // Acknowledged rows keep the group's command and offer neither settle nor ack.
        let acked = find(&rows, |s| {
            s.group.acknowledged && s.group.lane == Lane::Test
        });
        let a = of_owner(&ctx, acked, None, false);
        assert_eq!(ids(&a), [Run, Open, Copy, Toggle]);
    }

    #[test]
    fn the_run_action_spells_the_command_for_the_session_it_focuses() {
        use crate::session_detector::{ClaudeSession, SessionKind};
        let mut ctx = ctx();
        ctx.active_sessions = vec![ClaudeSession {
            pid: 4242,
            kind: SessionKind::Codex,
            session_id: None,
            working_dir: ctx.config.projects[ALIAS].path.clone(),
            start_time: Some(1),
            tty: None,
        }];
        let rows = owner_rows(&ctx);
        let row = find(&rows, |s| s.key.phase == "24");
        let a = of_owner(&ctx, row, None, false);
        ready(
            &a,
            ActionId::Run,
            "focus the live session, type $gsd-verify-work 24",
        );
        assert_eq!(
            get(&a, ActionId::Run).and_then(|run| run.footer.long.as_deref()),
            Some("run $gsd-verify-work 24")
        );
    }

    #[test]
    fn an_unsafe_phase_token_blocks_the_run_action() {
        let ctx = unsafe_token_ctx();
        let rows = owner_rows(&ctx);
        let row = find(&rows, |s| s.group.items.len() == 6 && s.key.phase == "24");
        let a = of_owner(&ctx, row, None, false);
        blocked(&a, ActionId::Run, fixture::UNSAFE_TOKEN_REFUSAL);
    }

    #[test]
    fn a_merged_inbox_row_blocks_open_and_acknowledge() {
        use ActionId::{Acknowledge, Open, Run, Settle};
        let ctx = ctx();
        let merged: Vec<InboxRow> = inbox_rows(&ctx)
            .into_iter()
            .filter(|row| row.src.parts.len() > 1)
            .collect();
        assert_eq!(merged.len(), 1, "one merged row");
        let src = &merged[0].src;
        let a = of_inbox(&ctx, src, None, false);
        blocked(
            &a,
            Open,
            "2 files behind this row: expand it and press Enter on a file line",
        );
        blocked(
            &a,
            Acknowledge,
            "2 files behind this row: press g to pick a file in the Owner block, then A",
        );
        ready(&a, Run, "/gsd-verify-work 29");
        ready(&a, Settle, "record whole phase as skipped, asks first");
        // The Owner block lists the two files as two rows, never the merged one.
        let rows = owner_rows(&ctx);
        assert!(rows.iter().all(|(key, _)| key.kind != "entry"));
    }

    /// Shared actions match in key, label, detail and availability; each screen resolves its rows
    /// its own way.
    #[test]
    fn both_screens_offer_the_same_action_under_the_same_key_and_label() {
        let ctx = ctx();
        let owner = owner_rows(&ctx);
        let inbox = inbox_rows(&ctx);
        let mut compared = 0;
        for (key, owner_src) in &owner {
            let Some(inbox_row) = inbox.iter().find(|row| row.src.key == *key) else {
                continue; // a row only one screen lists (data, not an exception)
            };
            compared += 1;
            let owner_actions = of_owner(&ctx, owner_src, None, false);
            let inbox_actions = of_inbox(&ctx, &inbox_row.src, None, false);
            for a in &owner_actions {
                let b = get(&inbox_actions, a.id)
                    .unwrap_or_else(|| panic!("{:?}: {:?} missing in the inbox", key, a.id));
                assert_eq!(a, b, "{key:?} {:?}", a.id);
            }
            let set = |actions: &[RowAction]| -> std::collections::HashSet<ActionId> {
                actions.iter().map(|a| a.id).collect()
            };
            let (o, i) = (set(&owner_actions), set(&inbox_actions));
            let only_inbox: std::collections::HashSet<ActionId> =
                i.difference(&o).copied().collect();
            let only_owner: std::collections::HashSet<ActionId> =
                o.difference(&i).copied().collect();
            assert_eq!(
                only_inbox,
                INBOX_ONLY.iter().copied().collect(),
                "{key:?}: the inbox-only actions are the documented ones"
            );
            assert_eq!(
                only_owner,
                OWNER_BLOCK_ONLY.iter().copied().collect(),
                "{key:?}: the Owner-block-only actions are the documented ones"
            );
        }
        assert!(
            compared >= 10,
            "the fixture covers every row kind: {compared}"
        );
        let (key, src) = owner.iter().find(|(key, _)| key.phase == "24").expect("24");
        let inbox_src = &inbox
            .iter()
            .find(|row| row.src.key == *key)
            .expect("inbox 24")
            .src;
        for sub in [
            SubStop::Item("check 0".to_owned()),
            SubStop::File(src.group.file.clone()),
        ] {
            let a = of_owner(&ctx, src, Some(&sub), true);
            let b = of_inbox(&ctx, inbox_src, Some(&sub), true);
            for action in &a {
                assert_eq!(Some(action), get(&b, action.id), "{sub:?}");
            }
        }
        // The fold line takes no host: both screens offer the same fold actions.
        assert_eq!(INBOX_ONLY, [ActionId::GoToProject]);
        assert!(OWNER_BLOCK_ONLY.is_empty());
    }

    #[test]
    fn the_fold_line_offers_copy_on_old_debt_only() {
        let copy_ids = |fold| ids(&fold_line_actions(fold, false));
        assert_eq!(
            copy_ids(Some(Fold::OldDebt)),
            [ActionId::Copy, ActionId::Toggle]
        );
        assert_eq!(copy_ids(Some(Fold::Acknowledged)), [ActionId::Toggle]);
        assert_eq!(copy_ids(Some(Fold::Stale)), [ActionId::Toggle]);
        assert!(copy_ids(Some(Fold::Todos)).is_empty());
        assert!(copy_ids(None).is_empty());
    }

    #[test]
    fn x_offers_stop_waiting_while_the_settle_runs() {
        let mut ctx = ctx();
        let rows = owner_rows(&ctx);
        let row = find(&rows, |s| s.key.phase == "24").clone();
        assert!(pending_settle(&ctx, ALIAS, &row).is_none());
        let mut entry = PendingSettle::for_alias_test(ALIAS);
        entry.phase = "24".to_owned();
        entry.files = row.files.clone();
        ctx.settle_pending.insert(entry);
        assert!(pending_settle(&ctx, ALIAS, &row).is_some());
        let a = of_owner(&ctx, &row, None, false);
        let x = get(&a, ActionId::Settle).expect("x is listed");
        assert!(x.is_ready(), "{x:?}");
        assert_eq!(x.label, "stop waiting");
        assert_eq!(x.footer.short, "stop waiting");
        assert_eq!(x.key, KeyCode::Char('x'));
        assert_eq!(
            x.detail,
            "settle may still run; clears the badge here, asks first"
        );
        assert!(get(&a, ActionId::Run).is_some_and(RowAction::is_ready));
        let mut done = PendingSettle::for_alias_test(ALIAS);
        done.phase = "24".to_owned();
        done.files = row.files.clone();
        done.stage = Stage::Done {
            since: std::time::Instant::now(),
        };
        ctx.settle_pending = Default::default();
        ctx.settle_pending.insert(done);
        assert!(pending_settle(&ctx, ALIAS, &row).is_none());
        let a = of_owner(&ctx, &row, None, false);
        assert_eq!(get(&a, ActionId::Settle).unwrap().label, "settle");
        ready(
            &a,
            ActionId::Settle,
            "record whole phase as skipped, asks first",
        );
        ctx.settle_pending = Default::default();
        ready(
            &of_owner(&ctx, &row, None, false),
            ActionId::Settle,
            "record whole phase as skipped, asks first",
        );
    }

    fn text(line: &Line<'static>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn the_footer_names_the_ready_keys_only() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let bad = find(&rows, |s| s.key.phase == "28");
        let a = of_inbox(&ctx, bad, None, false);
        let footer = text(&footer_spans(
            Host::Inbox,
            &a,
            Enter::Actions,
            false,
            Chrome::Back,
            250,
        ));
        assert_eq!(
            footer,
            "  [j/k]move  [Enter]actions  [o]pen  [A]ck  [y]copy  [g]oto  [Space]expand  [Esc]back  [?]help"
        );
        assert!(
            !footer.contains("[v]") && !footer.contains("[x]"),
            "{footer}"
        );
    }

    /// The fit order: priority 3, priority 2, short labels, then priority 1;
    /// `[?]help` is always last.
    #[test]
    fn the_footer_drops_in_the_documented_order() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let test = find(&rows, |s| s.key.phase == "24");
        let a = of_owner(&ctx, test, None, false);
        let at = |w| {
            text(&footer_spans(
                Host::OwnerBlock,
                &a,
                Enter::Actions,
                false,
                Chrome::Phases,
                w,
            ))
        };
        let full = "  [j/k]move  [Enter]actions  [v]run /gsd-verify-work 24  [x]settle  [o]pen  [A]ck  [y]copy  [Space]expand  [Esc]phases  [q]uit  [?]help";
        assert_eq!(at(250), full);
        let no_q = full.replace("[q]uit  ", "");
        assert_eq!(at(no_q.chars().count()), no_q, "[q]uit goes first");
        let no_jk = no_q.replace("[j/k]move  ", "");
        assert_eq!(at(no_jk.chars().count()), no_jk, "then [j/k]");
        let no_esc = no_jk.replace("[Esc]phases  ", "");
        assert_eq!(at(no_esc.chars().count()), no_esc, "then [Esc]");
        let no_space = no_esc.replace("[Space]expand  ", "");
        assert_eq!(at(no_space.chars().count()), no_space, "then [Space]");
        let short = no_space.replace(" /gsd-verify-work 24", "");
        assert_eq!(at(no_space.chars().count() - 1), short, "then v's command");
        assert_eq!(
            at(short.chars().count() - 1),
            short.replace("[y]copy  ", ""),
            "then the rightmost priority-1 token"
        );
        // Below nine cells not even the lead and `[?]help` fit and the line is cut.
        for width in 9..250 {
            let line = at(width);
            assert!(line.ends_with("[?]help"), "{width}: {line}");
            assert!(line.chars().count() <= width, "{width}: {line}");
        }
    }

    #[test]
    fn the_enter_and_space_tokens_follow_the_cursor() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let test = find(&rows, |s| s.key.phase == "24");
        let check = SubStop::Item("check 0".to_owned());
        let a = of_owner(&ctx, test, Some(&check), true);
        let line = text(&footer_spans(
            Host::OwnerBlock,
            &a,
            Enter::View,
            false,
            Chrome::TabBar,
            250,
        ));
        assert!(line.contains("[Enter]view"), "{line}");
        assert!(line.contains("[Space]collapse"), "{line}");
        assert!(line.contains("[Esc]tab bar"), "{line}");
        let a = of_owner(&ctx, test, None, false);
        let line = text(&footer_spans(
            Host::OwnerBlock,
            &a,
            Enter::Actions,
            false,
            Chrome::Phases,
            250,
        ));
        assert!(line.contains("[Enter]actions"), "{line}");
        assert!(line.contains("[Space]expand"), "{line}");
        let a = of_owner(&ctx, test, None, true);
        let line = text(&footer_spans(
            Host::OwnerBlock,
            &a,
            Enter::Actions,
            false,
            Chrome::Phases,
            250,
        ));
        assert!(line.contains("[Space]collapse"), "{line}");
        let folds = fold_line_actions(Some(Fold::OldDebt), true);
        let line = text(&footer_spans(
            Host::OwnerBlock,
            &folds,
            Enter::CloseFold,
            true,
            Chrome::Phases,
            250,
        ));
        assert_eq!(
            line,
            "  [j/k]move  [\u{2190}/\u{2192}]fold  [Enter]close  [y]copy  [Esc]phases  [q]uit  [?]help"
        );
        let line = text(&footer_spans(
            Host::Inbox,
            &[],
            Enter::Nothing,
            true,
            Chrome::Back,
            250,
        ));
        assert_eq!(
            line,
            "  [j/k]move  [\u{2190}/\u{2192}]fold  [Esc]back  [?]help"
        );
    }

    fn menu_on(ctx: &AppContext, pick: impl Fn(&RowSrc) -> bool) -> (ActionMenu, Vec<RowAction>) {
        let rows = owner_rows(ctx);
        let (key, src) = rows
            .iter()
            .find(|(_, src)| pick(src))
            .expect("the fixture row");
        let actions = of_owner(ctx, src, None, false);
        let menu = ActionMenu::open(ALIAS, key.clone(), &actions).expect("a menu");
        (menu, actions)
    }

    fn press(menu: &mut ActionMenu, actions: &[RowAction], code: KeyCode) -> MenuKey {
        menu.key(actions, code, KeyModifiers::NONE)
    }

    #[test]
    fn the_menu_preselects_v_else_the_first_ready_entry() {
        let ctx = ctx();
        let (menu, _) = menu_on(&ctx, |s| s.key.phase == "24");
        assert_eq!(menu.selected(), ActionId::Run);
        // No command: the first ready entry is `o`.
        let (menu, actions) = menu_on(&ctx, |s| s.group.kind == Kind::ContextQuestions);
        assert_eq!(ids(&actions)[0], ActionId::Open);
        assert_eq!(menu.selected(), ActionId::Open);
        // x blocked (unreadable): the first ready entry, `o`.
        let (menu, actions) = menu_on(&ctx, |s| s.key.phase == "28");
        assert!(!get(&actions, ActionId::Settle).expect("x").is_ready());
        assert_eq!(menu.selected(), ActionId::Open);
        // v blocked: the first ready entry, `x`.
        let ctx = unsafe_token_ctx();
        let (menu, actions) = menu_on(&ctx, |s| s.key.phase == "24");
        assert!(!get(&actions, ActionId::Run).expect("v").is_ready());
        assert_eq!(menu.selected(), ActionId::Settle);
    }

    #[test]
    fn the_menu_walks_ready_entries_and_enter_runs_the_selection() {
        let ctx = ctx();
        // The unreadable TEST row: no v, x blocked, o A y Space ready.
        let (mut menu, actions) = menu_on(&ctx, |s| s.key.phase == "28");
        assert_eq!(menu.selected(), ActionId::Open);
        assert_eq!(
            press(&mut menu, &actions, KeyCode::Char('k')),
            MenuKey::Stay
        );
        assert_eq!(menu.selected(), ActionId::Open, "clamped at the top");
        for (code, want) in [
            (KeyCode::Char('j'), ActionId::Acknowledge),
            (KeyCode::Down, ActionId::Copy),
            (KeyCode::Char('j'), ActionId::Toggle),
            (KeyCode::Char('j'), ActionId::Toggle),
            (KeyCode::Up, ActionId::Copy),
        ] {
            assert_eq!(press(&mut menu, &actions, code), MenuKey::Stay);
            assert_eq!(menu.selected(), want, "{code:?}");
        }
        assert_eq!(
            press(&mut menu, &actions, KeyCode::Enter),
            MenuKey::Run(KeyCode::Char('y'))
        );
    }

    #[test]
    fn the_menu_letters_run_and_everything_else_is_swallowed() {
        let ctx = unsafe_token_ctx();
        let (mut menu, actions) = menu_on(&ctx, |s| s.key.phase == "24");
        assert!(!get(&actions, ActionId::Run).expect("v").is_ready());
        for (code, want) in [
            (KeyCode::Char('v'), KeyCode::Char('v')),
            (KeyCode::Char('x'), KeyCode::Char('x')),
            (KeyCode::Char('o'), KeyCode::Char('o')),
            (KeyCode::Char('A'), KeyCode::Char('A')),
            (KeyCode::Char('y'), KeyCode::Char('y')),
            (KeyCode::Char(' '), KeyCode::Char(' ')),
        ] {
            assert_eq!(press(&mut menu, &actions, code), MenuKey::Run(want));
        }
        assert_eq!(press(&mut menu, &actions, KeyCode::Esc), MenuKey::Close);
        assert_eq!(
            press(&mut menu, &actions, KeyCode::Char('q')),
            MenuKey::Close
        );
        for code in [
            KeyCode::Char('1'),
            KeyCode::Char('a'),
            KeyCode::Char('?'),
            KeyCode::Char('g'),
            KeyCode::Char('h'),
            KeyCode::Char('l'),
            KeyCode::Char('D'),
            KeyCode::Char('['),
            KeyCode::Tab,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
        ] {
            assert_eq!(press(&mut menu, &actions, code), MenuKey::Stay, "{code:?}");
        }
        // A chorded letter (the Ctrl-V paste reflex) is swallowed, never run, and
        // Ctrl-q does not close.
        for code in ['v', 'x', 'o', 'y', 'q'] {
            assert_eq!(
                menu.key(&actions, KeyCode::Char(code), KeyModifiers::CONTROL),
                MenuKey::Stay,
                "Ctrl-{code}"
            );
        }
        let inbox = of_inbox(&ctx, &owner_rows(&ctx)[0].1.clone(), None, false);
        assert_eq!(
            menu.key(&inbox, KeyCode::Char('g'), KeyModifiers::NONE),
            MenuKey::Run(KeyCode::Char('g'))
        );
    }

    fn draw(
        actions: &[RowAction],
        selected: ActionId,
        anchor: Option<Rect>,
        w: u16,
        h: u16,
    ) -> (Vec<String>, ratatui::buffer::Buffer) {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal
            .draw(|frame| render_menu(frame, frame.area(), anchor, actions, selected))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let rows = (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buffer[(x, y)].symbol().to_owned())
                    .collect::<String>()
            })
            .collect();
        (rows, buffer)
    }

    #[test]
    fn the_menu_fits_80x24_with_every_entry_and_the_selection_marker() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let test = find(&rows, |s| s.key.phase == "24");
        let actions = of_inbox(&ctx, test, None, false);
        assert_eq!(actions.len(), 7);
        let anchor = Rect::new(0, 5, 80, 1);
        let (lines, _) = draw(&actions, ActionId::Run, Some(anchor), 80, 24);
        let top = lines
            .iter()
            .position(|line| line.contains("Actions"))
            .expect("title");
        assert_eq!(top, 6, "below the anchor row: {lines:#?}");
        let body: Vec<&String> = lines[top + 1..top + 8].iter().collect();
        for (line, want) in body.iter().zip([
            "> v     run             /gsd-verify-work 24",
            "  x     settle          record whole phase as skipped, asks first",
            "  o     open            24-UAT.md, read-only",
            "  A     acknowledge     hide this file until it changes, asks first",
            "  y     copy checklist  as gsd-meta-manager inbox prints it",
            "  g     go to project   dune-app: Phases tab, same group",
            "  Space expand          checks and source file",
        ]) {
            assert!(line.contains(want), "{line:?} lacks {want:?}");
        }
        assert!(
            lines[top + 8].contains("[Enter]run  [Esc]close"),
            "{lines:#?}"
        );
        assert!(lines[..top].iter().all(|line| line.trim().is_empty()));
    }

    #[test]
    fn a_blocked_entry_is_dim_with_its_whole_reason_and_the_menu_flips_above() {
        let ctx = ctx();
        let inbox = inbox_rows(&ctx);
        let merged = inbox
            .iter()
            .find(|row| row.src.parts.len() > 1)
            .expect("merged row");
        let actions = of_inbox(&ctx, &merged.src, None, false);
        let anchor = Rect::new(0, 21, 80, 1);
        let (lines, buffer) = draw(&actions, ActionId::Run, Some(anchor), 80, 24);
        let flat = lines.join("\n");
        let top = lines
            .iter()
            .position(|line| line.contains("Actions"))
            .expect("title");
        assert!(top + actions.len() + 2 <= 21 + 1, "flipped above: {top}");
        let squashed: String = flat
            .split_whitespace()
            .filter(|word| !word.starts_with('\u{2502}') || word.len() > 3)
            .collect::<Vec<_>>()
            .join(" ");
        for word in ["behind", "Owner", "block,", "then", "A)"] {
            assert!(squashed.contains(word), "{word} lost: {flat}");
        }
        let row = lines
            .iter()
            .position(|line| line.contains("(2 files behind"))
            .expect("blocked row");
        let at = lines[row].find('(').expect("paren");
        let x = u16::try_from(lines[row][..at].chars().count()).expect("x");
        let cell = &buffer[(x, u16::try_from(row).expect("row"))];
        assert!(cell.modifier.contains(Modifier::DIM), "{cell:?}");
        let row = lines
            .iter()
            .position(|line| line.contains("> v"))
            .expect("selected row");
        let at = lines[row].find("> v").expect("marker");
        let x = u16::try_from(lines[row][..at].chars().count()).expect("x");
        let cell = &buffer[(x + 2, u16::try_from(row).expect("row"))];
        assert_eq!(cell.fg, Color::Cyan);
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn the_menu_centers_without_an_anchor_and_shrinks_on_a_narrow_frame() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let test = find(&rows, |s| s.key.phase == "24");
        let actions = of_owner(&ctx, test, None, false);
        let (lines, _) = draw(&actions, ActionId::Run, None, 80, 24);
        let top = lines.iter().position(|l| l.contains("Actions")).expect("t");
        let height = actions.len() + 2;
        assert_eq!(top, (24 - height) / 2);
        let (lines, _) = draw(&actions, ActionId::Run, None, 40, 24);
        for line in &lines {
            assert!(line.chars().count() <= 40);
        }
        assert!(lines.iter().any(|l| l.contains("Space")));
    }

    fn ctx_edited(edit: impl FnOnce(&mut OwnerDigest, &mut AppContext)) -> AppContext {
        let mut ctx = ctx();
        let mut d = digest();
        edit(&mut d, &mut ctx);
        owe(&mut ctx, ALIAS, d);
        ctx
    }

    fn row_of<'a>(rows: &'a [(GroupKey, RowSrc)], phase: &str) -> &'a RowSrc {
        find(rows, |s| s.key.phase == phase && s.group.lane == Lane::Test)
    }

    /// `x` and `A` are blocked for every pure refusal of their target builders, never listed as
    /// ready.
    #[test]
    fn x_and_a_are_blocked_with_the_key_text_for_every_pure_refusal() {
        let ctx = ctx_edited(|d, _| {
            for group in &mut d.groups {
                if group.phase == "24" {
                    group.phase = "24; rm -rf".to_owned();
                }
            }
        });
        let rows = owner_rows(&ctx);
        let row = row_of(&rows, "24; rm -rf");
        let a = of_owner(&ctx, row, None, false);
        let refusal = "Refused: 24; rm -rf is not a safe phase token; nothing started";
        blocked(&a, ActionId::Settle, refusal);
        blocked(&a, ActionId::Acknowledge, refusal);
        assert_eq!(
            owner_settle::resolve_draft(&ctx, ALIAS, &row.key, None)().err(),
            Some(refusal.to_owned()),
            "the key prints the model's text"
        );
        assert_eq!(
            owner_actions::ack_request_now(&ctx, ALIAS, &row.group).err(),
            Some(refusal.to_owned())
        );
        let footer = text(&footer_spans(
            Host::Inbox,
            &of_inbox(&ctx, row, None, false),
            Enter::Actions,
            false,
            Chrome::Back,
            250,
        ));
        assert!(
            !footer.contains("[x]") && !footer.contains("[A]"),
            "{footer}"
        );

        let ctx = ctx_edited(|d, _| {
            for group in &mut d.groups {
                if group.phase == "24" {
                    group.workstream = Some("bad ws!".to_owned());
                }
            }
        });
        let rows = owner_rows(&ctx);
        let row = row_of(&rows, "24");
        let a = of_owner(&ctx, row, None, false);
        let refusal = "Refused: bad ws! is not a safe workstream name; nothing started";
        blocked(&a, ActionId::Settle, refusal);
        blocked(&a, ActionId::Acknowledge, refusal);
        assert_eq!(
            owner_settle::resolve_draft(&ctx, ALIAS, &row.key, None)().err(),
            Some(refusal.to_owned())
        );
        assert_eq!(
            owner_actions::ack_request_now(&ctx, ALIAS, &row.group).err(),
            Some(refusal.to_owned())
        );

        // Only `A` needs the milestone version.
        let ctx = ctx_edited(|_, ctx| {
            if let Some(state) = ctx.project_states.get_mut(ALIAS) {
                state.milestone = String::new();
            }
        });
        let rows = owner_rows(&ctx);
        let row = row_of(&rows, "24");
        let a = of_owner(&ctx, row, None, false);
        let refusal = "Cannot acknowledge: dune-app has no known milestone version";
        blocked(&a, ActionId::Acknowledge, refusal);
        ready(
            &a,
            ActionId::Settle,
            "record whole phase as skipped, asks first",
        );
        assert_eq!(
            owner_actions::ack_request_now(&ctx, ALIAS, &row.group).err(),
            Some(refusal.to_owned())
        );

        let ctx = self::ctx();
        let rows = owner_rows(&ctx);
        let row = row_of(&rows, "24");
        let gone = SubStop::Item("check 99".to_owned());
        let a = of_owner(&ctx, row, Some(&gone), true);
        blocked(
            &a,
            ActionId::Settle,
            "Check is no longer listed; nothing started",
        );
        assert_eq!(
            owner_settle::resolve_draft(&ctx, ALIAS, &row.key, Some("check 99"))().err(),
            Some("Check is no longer listed; nothing started".to_owned())
        );
    }

    #[test]
    fn a_vanished_selection_is_reconciled_to_a_visible_entry() {
        let ctx = ctx();
        let (mut menu, _) = menu_on(&ctx, |s| s.key.phase == "24");
        assert_eq!(menu.selected(), ActionId::Run);
        // A refresh left the row without `v`.
        let (_, without_run) = menu_on(&ctx, |s| s.group.kind == Kind::ContextQuestions);
        assert!(get(&without_run, ActionId::Run).is_none());
        assert_eq!(
            press(&mut menu, &without_run, KeyCode::Enter),
            MenuKey::Run(KeyCode::Char('o')),
            "Enter runs the nearest visible entry, never nothing"
        );
        assert_eq!(menu.selected(), ActionId::Open);

        let (_, with_run) = menu_on(&ctx, |s| s.key.phase == "24");
        menu.reconcile(&with_run);
        assert_eq!(menu.selected(), ActionId::Open, "still listed: kept");

        // `g` is not offered by the Owner block; `y` and Space are equally near, the earlier wins.
        menu.selected = ActionId::GoToProject;
        menu.reconcile(&with_run);
        assert_eq!(menu.selected(), ActionId::Copy);

        let (_, bad) = menu_on(&unsafe_token_ctx(), |s| s.key.phase == "24");
        menu.selected = ActionId::Run;
        menu.reconcile(&bad);
        assert_eq!(menu.selected(), ActionId::Settle, "v is blocked there");
        let all_blocked: Vec<RowAction> = bad
            .iter()
            .filter(|a| a.id == ActionId::Run)
            .cloned()
            .collect();
        menu.selected = ActionId::Run;
        menu.reconcile(&all_blocked);
        assert_eq!(menu.selected(), ActionId::Run);
    }

    #[test]
    fn a_short_frame_scrolls_the_menu_to_keep_the_selection_visible() {
        let ctx = ctx();
        let rows = owner_rows(&ctx);
        let test = find(&rows, |s| s.key.phase == "24");
        let actions = of_inbox(&ctx, test, None, false);
        assert_eq!(actions.len(), 7);
        for height in [5_u16, 7, 9] {
            for action in &actions {
                let anchor = Rect::new(0, 1, 80, 1);
                let (lines, _) = draw(&actions, action.id, Some(anchor), 80, height);
                let want = format!("> {}", action.key_label);
                assert!(
                    lines.iter().any(|line| line.contains(&want)),
                    "{want} hidden at height {height}: {lines:#?}"
                );
                assert!(
                    lines
                        .iter()
                        .any(|line| line.contains("[Enter]run  [Esc]close")),
                    "the hint stays at height {height}: {lines:#?}"
                );
            }
        }
        let merged = inbox_rows(&ctx)
            .into_iter()
            .find(|row| row.src.parts.len() > 1)
            .expect("merged row");
        let actions = of_inbox(&ctx, &merged.src, None, false);
        let (lines, _) = draw(&actions, ActionId::Acknowledge, None, 80, 6);
        let flat = lines.join("\n");
        assert!(flat.contains("> A"), "{flat}");
        assert!(flat.contains("then A)"), "the whole reason: {flat}");
    }

    /// The model is pure: its non-test source reaches no file, process or launcher.
    #[test]
    fn the_model_source_reads_no_file_and_starts_nothing() {
        let source = include_str!("owner_row_actions.rs");
        let production = source
            .split("#[cfg(test)]\npub(crate) mod fixture")
            .next()
            .expect("production part");
        for forbidden in [
            "std::fs",
            "File::",
            "Command::new",
            "ack_request",
            "resolve_draft",
            "active_workstream_is_set",
            "resolve_launcher",
            "settle_open",
            "ack_open",
            "launch_real",
        ] {
            let hits = production
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains(forbidden))
                .count();
            assert_eq!(hits, 0, "`{forbidden}` in the model's production code");
        }
    }
}
