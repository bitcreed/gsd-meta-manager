//! The Owner inbox screen (37-03, OWN-20, D-01..D-05).
//!
//! `i` on the dashboard opens one list of what waits on the owner across every
//! registered project: TEST that closes a phase, TEST that leaves the phase open,
//! DECIDE and FIX. `v` runs the selected group's GSD command in its project
//! ([`super::owner_actions`]). 37-04 completed the layout: the narrowing grid with
//! the FIX Command column, the header, fold-line and footer ladders, the lane
//! filters and the empty states; the expansion, opening the folds and the scroll
//! hint are 37-05.
//!
//! **Pure and in-memory (36 D-02, OWN-12).** Every frame is built from
//! `ctx.owner_digests` and `ctx.project_states`; nothing on the render path reads,
//! stats or parses a file. The rows are the Owner block's own rows
//! ([`owner_block::current_sources`], [`owner_block::row_cells`]), so the two
//! surfaces cannot disagree about what a row says.
//!
//! **The cursor is an identity (D-10).** It is the (alias, [`owner_block::GroupKey`])
//! of the selected row, resolved against the current rows on every frame and key,
//! so a digest refresh moves the selection to a neighbor instead of leaving it on
//! whatever row now sits at the old index.

use super::ack_confirm::AckHost;
use super::detail::{fit_cells, fit_spans, shown};
use super::driver::DRY_RUN_LOADING;
use super::owner::{owner_numbers, OWNER_SEP};
use super::owner_actions;
use super::owner_block::{self, blanks, cells, pad, Fold, GroupKey, RowCells, RowSrc, SubStop};
use super::owner_row_actions::{self, ActionMenu, Chrome, Enter, Host, MenuKey, RowAction};
use super::owner_settle;
use super::settle_pending;
use super::settle_popup::SettleStopScreen;
use super::{AppContext, Screen, ScreenAction};
use crate::inbox::phase_key;
use crate::state_reader::owner_items::{stale_totals, triage_entries, Lane, StaleTotals};
use crate::ui::glyphs;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashSet;

/// A row's identity across digest refreshes: the project and the group inside it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InboxKey {
    pub alias: String,
    pub key: GroupKey,
}

/// One cursor stop: a group row (current or in an open fold), or the pinned fold
/// line as a whole (its sub-cursor is `InboxViewState::fold_cursor`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum InboxStop {
    Row(InboxKey),
    FoldLine,
}

/// Which lanes the inbox lists (D-03): the default is the four actionable
/// sections; `1`-`4` narrow to one lane and `a` adds BLOCKED. Pressing the active
/// key again returns to the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LaneFilter {
    #[default]
    Default,
    Test,
    Decide,
    Fix,
    Blocked,
    All,
}

impl LaneFilter {
    /// Whether `section` is listed under this filter.
    fn shows(self, section: Section) -> bool {
        match self {
            LaneFilter::Default => section != Section::Blocked,
            LaneFilter::Test => matches!(section, Section::TestCloses | Section::TestOpen),
            LaneFilter::Decide => section == Section::Decide,
            LaneFilter::Fix => section == Section::Fix,
            LaneFilter::Blocked => section == Section::Blocked,
            LaneFilter::All => true,
        }
    }

    /// The index of the header token this filter highlights; `None` for the
    /// default, which is silent.
    fn token(self) -> Option<usize> {
        match self {
            LaneFilter::Default => None,
            LaneFilter::Test => Some(0),
            LaneFilter::Decide => Some(1),
            LaneFilter::Fix => Some(2),
            LaneFilter::Blocked => Some(3),
            LaneFilter::All => Some(4),
        }
    }

    fn of_key(key: char) -> Option<Self> {
        match key {
            '1' => Some(LaneFilter::Test),
            '2' => Some(LaneFilter::Decide),
            '3' => Some(LaneFilter::Fix),
            '4' => Some(LaneFilter::Blocked),
            'a' => Some(LaneFilter::All),
            _ => None,
        }
    }

    /// `No {lane} work`: what the lanes listed under this filter hold.
    fn empty_lane(self) -> &'static str {
        match self {
            LaneFilter::Default => " No owner work",
            LaneFilter::Test => " No test work",
            LaneFilter::Decide => " No decide work",
            LaneFilter::Fix => " No fix work",
            LaneFilter::Blocked => " No blocked work",
            LaneFilter::All => " No owner work in any lane",
        }
    }

    /// The key that brings the default lanes back, for a filter of one lane.
    fn empty_hint(self) -> String {
        let key = match self {
            LaneFilter::Test => '1',
            LaneFilter::Decide => '2',
            LaneFilter::Fix => '3',
            LaneFilter::Blocked => '4',
            LaneFilter::All | LaneFilter::Default => return String::new(),
        };
        format!("{OWNER_SEP}press {key} again for the default lanes")
    }
}

/// The inbox's view state: identities and offsets, never row indices alone.
#[derive(Debug, Clone, Default)]
pub struct InboxViewState {
    /// The lanes listed (D-03); in memory only.
    pub filter: LaneFilter,
    /// The stop the cursor rests on; `None` until the first key (the first row).
    pub cursor: Option<InboxStop>,
    /// The cursor's last index, so a vanished row clamps to its neighbor.
    pub cursor_index: usize,
    /// The first body line drawn.
    pub offset: usize,
    /// Groups whose lines are shown under their row (D-06); identities, never
    /// indices, in memory only.
    pub expanded: HashSet<InboxKey>,
    /// Open folds (D-02); Triage never opens.
    pub open_folds: HashSet<Fold>,
    /// The fold the fold line's sub-cursor rests on.
    pub fold_cursor: Option<Fold>,
    /// The item sub-cursor inside the cursor row's expansion (39-02, D-04): an
    /// `OwnerItem::id`, identity and never an index. `None` while the cursor rests
    /// on the row itself.
    pub item_cursor: Option<String>,
    /// The `file PATH` line the sub-cursor rests on (quick 261118-u4e, I-1): the
    /// path as the group carries it. Never set together with `item_cursor`;
    /// written only through [`SubStop::store`] ([`set_sub_stop`](Self::set_sub_stop)).
    pub file_cursor: Option<String>,
}

impl InboxViewState {
    /// The sub-stop the sub-cursor rests on, if any.
    pub(crate) fn sub_stop(&self) -> Option<SubStop> {
        SubStop::of(&self.item_cursor, &self.file_cursor)
    }

    /// Move the sub-cursor onto `to` (`None`: back onto the row).
    pub(crate) fn set_sub_stop(&mut self, to: Option<SubStop>) {
        SubStop::store(to, &mut self.item_cursor, &mut self.file_cursor);
    }
}

/// The sections in D-02 order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Section {
    TestCloses,
    TestOpen,
    Decide,
    Fix,
    Blocked,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::TestCloses => "TEST \u{2014} closes a phase",
            Section::TestOpen => "TEST \u{2014} phase stays open (also needs fix or unblock)",
            Section::Decide => "DECIDE",
            Section::Fix => "FIX \u{2014} code needed",
            Section::Blocked => "BLOCKED",
        }
    }

    fn of(src: &RowSrc) -> Self {
        match src.group.lane {
            Lane::Test if src.group.closes_phase => Section::TestCloses,
            Lane::Test => Section::TestOpen,
            Lane::Decide => Section::Decide,
            Lane::Fix => Section::Fix,
            // Deferred never reaches `current_sources`.
            Lane::Blocked | Lane::Deferred => Section::Blocked,
        }
    }
}

/// One group row before layout.
#[derive(Clone)]
pub(crate) struct InboxRow {
    pub alias: String,
    pub src: RowSrc,
    pub section: Section,
    /// The project's phase progress, `(done, total)`.
    pub progress: (u32, u32),
    /// Open current-milestone phases with plans (`closes_after.phases_open`).
    pub phases_open: usize,
    /// `Some` for a row listed by an open fold (Old debt, Acknowledged), `None`
    /// for a current row.
    pub fold: Option<Fold>,
}

impl InboxRow {
    pub(crate) fn key(&self) -> InboxKey {
        InboxKey {
            alias: self.alias.clone(),
            key: self.src.key.clone(),
        }
    }
}

/// The project's phase progress, `(done, total)`; `(0, 0)` without a state.
fn alias_progress(ctx: &AppContext, alias: &str) -> (u32, u32) {
    ctx.project_states
        .get(alias)
        .map(|state| {
            let p = state.phase_progress();
            (p.done, p.total)
        })
        .unwrap_or((0, 0))
}

/// Every current row, unsorted.
#[cfg(test)]
pub(crate) fn inbox_rows(ctx: &AppContext) -> Vec<InboxRow> {
    inbox_halves(ctx).0
}

/// The current rows and the rows of the Stale fold, of every registered project that
/// has a digest, both unsorted. Together, because building either one triages every
/// project's digest.
///
/// Built from [`owner_block::inbox_sources`] (the triage model the CLI uses): a
/// same-phase UAT and VERIFICATION pair is one row (D-08) and a phase older than
/// `preferences.owner.fold_days` is in the Stale fold (D-09). A project with no digest
/// yet (or whose folder is gone) has no rows: absent data is not clean data.
fn inbox_halves(ctx: &AppContext) -> (Vec<InboxRow>, Vec<InboxRow>) {
    let fold_days = ctx.config.preferences.owner_fold_days();
    let mut aliases: Vec<&String> = ctx.config.projects.keys().collect();
    aliases.sort();
    let mut rows = Vec::new();
    let mut stale = Vec::new();
    for alias in aliases {
        let Some(digest) = ctx.owner_digest(alias) else {
            continue;
        };
        let progress = alias_progress(ctx, alias);
        let phases_open = digest.closes_after.phases_open.len();
        let (current, folded) = owner_block::inbox_sources(digest, fold_days);
        rows.extend(current.into_iter().map(|src| InboxRow {
            alias: alias.clone(),
            section: Section::of(&src),
            src,
            progress,
            phases_open,
            fold: None,
        }));
        stale.extend(
            folded
                .into_iter()
                .map(|src| fold_row(alias, src, Fold::Stale)),
        );
    }
    (rows, stale)
}

/// The row of `src` in the open `fold`.
fn fold_row(alias: &str, src: RowSrc, fold: Fold) -> InboxRow {
    InboxRow {
        alias: alias.to_owned(),
        section: Section::of(&src),
        src,
        progress: (0, 0),
        phases_open: 0,
        fold: Some(fold),
    }
}

/// Oldest first, a row with no age after every row with one.
fn by_age(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Highest progress ratio first, by cross-multiplication (no float); a project
/// with no phases counts as ratio 0.
fn by_progress(a: (u32, u32), b: (u32, u32)) -> Ordering {
    let norm = |(done, total): (u32, u32)| {
        if total == 0 {
            (0u64, 1u64)
        } else {
            (u64::from(done), u64::from(total))
        }
    };
    let (ad, at) = norm(a);
    let (bd, bt) = norm(b);
    (bd * at).cmp(&(ad * bt))
}

/// D-05, one pure function: the sections in D-02 order; inside TEST the project
/// closest to its milestone close first (ties: fewer open phases), then oldest;
/// inside DECIDE, FIX and BLOCKED oldest first; every tie ends in alias, phase
/// key, kind, file and workstream, so the order is **total**: every permutation
/// of the same rows sorts to the same sequence.
pub(crate) fn sort_groups(rows: &mut [InboxRow]) {
    rows.sort_by(row_order);
}

/// The comparator [`sort_groups`] sorts by, named so a lingering row of a finished
/// settle can be placed among the rows it left (quick 261118-v6l, I-8).
fn row_order(a: &InboxRow, b: &InboxRow) -> Ordering {
    let test = matches!(a.section, Section::TestCloses | Section::TestOpen);
    a.section
        .cmp(&b.section)
        .then_with(|| {
            if test {
                by_progress(a.progress, b.progress).then_with(|| a.phases_open.cmp(&b.phases_open))
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| by_age(a.src.group.age_days, b.src.group.age_days))
        .then_with(|| a.alias.cmp(&b.alias))
        .then_with(|| phase_key(&a.src.group.phase).cmp(&phase_key(&b.src.group.phase)))
        .then_with(|| a.src.key.kind.cmp(b.src.key.kind))
        .then_with(|| a.src.key.file.cmp(&b.src.key.file))
        .then_with(|| a.src.key.workstream.cmp(&b.src.key.workstream))
        .then_with(|| a.src.key.scope_label.cmp(&b.src.key.scope_label))
}

/// The rows the screen lists, sorted and filtered.
#[cfg(test)]
pub(crate) fn visible_rows(ctx: &AppContext) -> Vec<InboxRow> {
    listed_rows(ctx, inbox_halves(ctx).0)
}

/// The current `rows` as the screen lists them, sorted and filtered: BLOCKED is not
/// shown by default (D-03).
fn listed_rows(ctx: &AppContext, mut rows: Vec<InboxRow>) -> Vec<InboxRow> {
    sort_groups(&mut rows);
    let filter = ctx.inbox_view.filter;
    rows.retain(|row| filter.shows(row.section));
    rows
}

/// The folds the fold line offers now ([`FoldTotals::folds`]).
pub(crate) fn fleet_folds(ctx: &AppContext) -> Vec<Fold> {
    fold_totals(ctx).folds()
}

/// The rows an open Old debt or Acknowledged `fold` lists over every project that has
/// a digest: Old debt by milestone (rank, then label) with each project's lane order
/// inside, the Acknowledged rows by project. Triage lists nothing, and the Stale rows
/// come from [`inbox_halves`].
fn fold_rows(ctx: &AppContext, fold: Fold) -> Vec<InboxRow> {
    let mut aliases: Vec<&String> = ctx.config.projects.keys().collect();
    aliases.sort();
    let mut rows = Vec::new();
    for alias in aliases {
        let Some(digest) = ctx.owner_digest(alias) else {
            continue;
        };
        let sources = match fold {
            Fold::OldDebt => owner_block::old_debt_sources(digest),
            Fold::Acknowledged => owner_block::acknowledged_sources(digest),
            Fold::Stale | Fold::Todos => Vec::new(),
        };
        rows.extend(sources.into_iter().map(|src| fold_row(alias, src, fold)));
    }
    if fold == Fold::OldDebt {
        // Stable: the alias and lane order inside one milestone label survives.
        rows.sort_by_key(|row| {
            (
                owner_block::archived_rank(&row.src.group),
                owner_block::scope_label(&row.src.group.scope),
            )
        });
    }
    rows
}

/// Every cursor stop that is a group row, in body order: the listed current rows,
/// then the rows of the open folds (D-02).
pub(crate) fn stop_rows(ctx: &AppContext) -> Vec<InboxRow> {
    stop_rows_of(ctx, inbox_halves(ctx), &fleet_folds(ctx))
}

/// [`stop_rows`] from the two halves of [`inbox_halves`] and the offered `folds`.
fn stop_rows_of(
    ctx: &AppContext,
    (current, mut stale): (Vec<InboxRow>, Vec<InboxRow>),
    folds: &[Fold],
) -> Vec<InboxRow> {
    let open = |fold| ctx.inbox_view.open_folds.contains(&fold) && folds.contains(&fold);
    let mut rows = listed_rows(ctx, current);
    if open(Fold::OldDebt) {
        rows.extend(fold_rows(ctx, Fold::OldDebt));
    }
    if open(Fold::Stale) {
        sort_groups(&mut stale);
        rows.extend(stale);
    }
    if open(Fold::Acknowledged) {
        rows.extend(fold_rows(ctx, Fold::Acknowledged));
    }
    rows
}

/// The cursor as an index over the stops: `0..rows.len()` for a group row,
/// `rows.len()` for the fold line (present when a fold is selectable). A vanished
/// identity falls to the row that took its index, else the one before (D-10); no
/// cursor yet is the first stop. `None` when there is no stop at all.
pub(crate) fn cursor_pos(ctx: &AppContext, rows: &[InboxRow]) -> Option<usize> {
    cursor_pos_of(ctx, rows, !fleet_folds(ctx).is_empty())
}

/// [`cursor_pos`], told whether a fold is offered.
fn cursor_pos_of(ctx: &AppContext, rows: &[InboxRow], has_fold: bool) -> Option<usize> {
    let count = rows.len() + usize::from(has_fold);
    if count == 0 {
        return None;
    }
    let view = &ctx.inbox_view;
    Some(match &view.cursor {
        Some(InboxStop::FoldLine) => count - 1,
        // A vanished row falls to the row that took its index, else the one
        // before it; the fold line only when no row is left (D-10).
        Some(InboxStop::Row(key)) => rows
            .iter()
            .position(|row| row.key() == *key)
            .unwrap_or_else(|| {
                if rows.is_empty() {
                    count - 1
                } else {
                    view.cursor_index.min(rows.len() - 1)
                }
            }),
        None => 0,
    })
}

/// Put the cursor on stop `to` (clamped): the row's identity, or the fold line.
fn set_cursor(ctx: &mut AppContext, rows: &[InboxRow], to: usize) {
    ctx.inbox_view.set_sub_stop(None);
    let folds = fleet_folds(ctx);
    let count = rows.len() + usize::from(!folds.is_empty());
    if count == 0 {
        ctx.inbox_view.cursor = None;
        ctx.inbox_view.cursor_index = 0;
        return;
    }
    let to = to.min(count - 1);
    if to < rows.len() {
        ctx.inbox_view.cursor = Some(InboxStop::Row(rows[to].key()));
    } else {
        ctx.inbox_view.cursor = Some(InboxStop::FoldLine);
        if !ctx
            .inbox_view
            .fold_cursor
            .is_some_and(|fold| folds.contains(&fold))
        {
            ctx.inbox_view.fold_cursor = folds.first().copied();
        }
    }
    ctx.inbox_view.cursor_index = to;
}

/// The fold the sub-cursor rests on: the stored one when it is still offered,
/// else the first.
fn sub_cursor(ctx: &AppContext) -> Option<Fold> {
    sub_cursor_of(ctx, &fleet_folds(ctx))
}

/// [`sub_cursor`] over the offered `folds`.
fn sub_cursor_of(ctx: &AppContext, folds: &[Fold]) -> Option<Fold> {
    ctx.inbox_view
        .fold_cursor
        .filter(|fold| folds.contains(fold))
        .or_else(|| folds.first().copied())
}

/// D-10: forget what a refresh made vanish. An expanded identity that no digest
/// lists any more leaves the set (even one a filter or a closed fold hides now,
/// which stays expanded while it exists); a fold with no content is closed.
fn prune_view(ctx: &mut AppContext) {
    let (current, stale) = inbox_halves(ctx);
    let mut live: HashSet<InboxKey> = current.iter().chain(&stale).map(InboxRow::key).collect();
    for fold in [Fold::OldDebt, Fold::Acknowledged] {
        live.extend(fold_rows(ctx, fold).iter().map(InboxRow::key));
    }
    ctx.inbox_view.expanded.retain(|key| live.contains(key));
    let folds = fleet_folds(ctx);
    ctx.inbox_view
        .open_folds
        .retain(|fold| *fold != Fold::Todos && folds.contains(fold));
    if !ctx
        .inbox_view
        .fold_cursor
        .is_some_and(|fold| folds.contains(&fold))
    {
        ctx.inbox_view.fold_cursor = None;
    }
    // D-04, T-39-11: the sub-cursor (a check, or a file line) survives only while
    // its row is the cursor row, still expanded, and still draws that stop.
    if let Some(stop) = ctx.inbox_view.sub_stop() {
        let keep = match ctx.inbox_view.cursor.clone() {
            Some(InboxStop::Row(key)) if ctx.inbox_view.expanded.contains(&key) => stop_rows(ctx)
                .iter()
                .find(|row| row.key() == key)
                .is_some_and(|row| owner_block::inbox_sub_stops(&row.src).contains(&stop)),
            _ => false,
        };
        if !keep {
            ctx.inbox_view.set_sub_stop(None);
        }
    }
}

/// After a digest update (a watcher refresh, a first fill, a failure) move the
/// cursor's identity onto what resolves now (D-10, SC3): the group itself when it
/// survives, else the row that took its place (the next one), else the previous
/// one, else the fold line, else nothing. Expansion and open folds of surviving
/// groups stay. Without a cursor there is nothing to anchor: the first stop is
/// implicit.
pub(crate) fn reanchor(ctx: &mut AppContext) {
    prune_view(ctx);
    if ctx.inbox_view.cursor.is_none() {
        return;
    }
    let rows = stop_rows(ctx);
    match cursor_pos(ctx, &rows) {
        Some(at) => {
            // `prune_view` kept the sub-stop only for a surviving cursor row; the
            // re-anchor itself does not move off it.
            let (before, sub) = (ctx.inbox_view.cursor.clone(), ctx.inbox_view.sub_stop());
            set_cursor(ctx, &rows, at);
            if ctx.inbox_view.cursor == before {
                ctx.inbox_view.set_sub_stop(sub);
            }
        }
        None => {
            ctx.inbox_view.cursor = None;
            ctx.inbox_view.cursor_index = 0;
        }
    }
}

/// What the screen knows about one registered project's owner data (37-04,
/// coordinator directive 2): absent data is either still expected or never
/// coming, and is never counted as clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigestState {
    /// A digest is held.
    Loaded,
    /// No digest yet; the first fill or the reparse is still expected.
    Loading,
    /// No digest and none will come: the reader panicked, or the folder or
    /// `.planning/` is gone.
    Unreadable,
}

pub(crate) fn digest_state(ctx: &AppContext, alias: &str) -> DigestState {
    if ctx.owner_digest(alias).is_some() {
        DigestState::Loaded
    } else if ctx.owner_state_unavailable(alias) || ctx.owner_digest_failed.contains(alias) {
        DigestState::Unreadable
    } else {
        DigestState::Loading
    }
}

/// How many registered projects are in each [`DigestState`]: `(loaded, loading,
/// unreadable)`.
fn state_counts(ctx: &AppContext) -> (usize, usize, usize) {
    let (mut loaded, mut loading, mut unreadable) = (0, 0, 0);
    for alias in ctx.config.projects.keys() {
        match digest_state(ctx, alias) {
            DigestState::Loaded => loaded += 1,
            DigestState::Loading => loading += 1,
            DigestState::Unreadable => unreadable += 1,
        }
    }
    (loaded, loading, unreadable)
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Narrowest the Checks column gets (`12 checks`); `120 checks` widens it.
const CHECKS_W: usize = 9;
/// Cells of the unit in a checks cell (` checks`): the digits take the rest.
const CHECKS_UNIT_W: usize = 7;
/// Width of the Age column (`203 d stale`).
const AGE_W: usize = 11;
/// The Age column shows from this width up (UI-SPEC narrowing order, step 2).
const AGE_MIN_W: usize = 80;
/// The FIX Command column's floor and cap (UI-SPEC "Row grid").
const COMMAND_MIN_W: usize = 12;
const COMMAND_MAX_W: usize = 44;
/// Cursor, marker and the space after them.
const GUTTER_W: usize = 3;
/// The phrase column's floor and cap (UI-SPEC "Row grid").
const PHRASE_MIN_W: usize = 12;
const PHRASE_MAX_W: usize = 32;
/// The cells a phrase keeps beside its extras before an extra gives way.
const PHRASE_KEEP_W: usize = 8;
/// The name column's cap where it does not grow.
const NAME_MAX_W: usize = 32;
/// The widest terminal at which [`NAME_MAX_W`] holds: on a wider one the names also
/// take the unused columns and those only a few long phrases need.
const NAME_CAPPED_TO_W: usize = 100;

/// One row's cells, escaped, for layout.
struct Cells {
    alias: String,
    section: Section,
    cells: RowCells,
    /// The checks count when the row's checks cell is drawn (aligned over the
    /// column by [`inbox::checks_cell`](crate::inbox::checks_cell)).
    checks_n: Option<usize>,
}

fn cells_of(ctx: &AppContext, row: &InboxRow) -> Option<Cells> {
    let digest = ctx.owner_digest(&row.alias)?;
    let mut cells = row.src.inbox_cells(digest);
    // Section 1 says "closes a phase" in its title: no per-row phrase there.
    if row.fold.is_none() && row.section == Section::TestCloses && !row.src.group.bookkeeping_only {
        cells.phrase.clear();
    }
    let checks_n = (!cells.checks.is_empty()).then_some(row.src.group.counts.checks);
    Some(Cells {
        alias: shown(&row.alias),
        section: row.section,
        cells,
        checks_n,
    })
}

/// The cells a pending settle's badge takes the place of: phrase, extras, age and
/// command (quick 261118-v6l, I-6).
fn clear_phrase_cells(c: &mut Cells) {
    c.cells.phrase.clear();
    c.cells.extras.clear();
    c.cells.age = None;
    c.cells.command.clear();
}

/// The column widths of one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Grid {
    pub alias_w: usize,
    pub phase_w: usize,
    pub name_w: usize,
    /// The checks column: [`CHECKS_W`], or wider for a count of three digits.
    pub checks_w: usize,
    pub phrase_w: usize,
    pub age_w: usize,
    /// The FIX rows' command, after the age; 0 when it does not fit.
    pub command_w: usize,
}

impl Grid {
    fn total(&self) -> usize {
        GUTTER_W
            + self.alias_w
            + 2
            + self.phase_w
            + 2
            + self.name_w
            + 2
            + self.checks_w
            + if self.phrase_w > 0 {
                2 + self.phrase_w
            } else {
                0
            }
            + if self.age_w > 0 { 2 + self.age_w } else { 0 }
            + if self.command_w > 0 {
                2 + self.command_w
            } else {
                0
            }
    }

    fn checks_x(&self) -> usize {
        GUTTER_W + self.alias_w + 2 + self.phase_w + 2 + self.name_w + 2
    }

    fn age_x(&self) -> usize {
        self.checks_x()
            + self.checks_w
            + if self.phrase_w > 0 {
                2 + self.phrase_w
            } else {
                0
            }
            + 2
    }
}

/// The widths over **every** current row, filtered or not, so a later filter or an
/// expansion never reflows the columns. Natural widths, then the UI-SPEC narrowing
/// order (D-04): the FIX Command column only when it fits without squeezing any
/// other column, Age by width, then the phrase toward the room its extras need
/// (38-UI-REVIEW fix 3: `2 files` and label counts stay whole), the alias toward
/// 8, the name toward 8 and the phase cell toward its floor, the phrase toward 12,
/// the phase cell toward 5; whatever is still too wide is cut by `fit_spans` per
/// row. Above [`NAME_CAPPED_TO_W`] a cut name then takes the unused columns, and
/// after them those of the phrase column that most rows leave blank, never at the
/// cost of the command, a label or another column.
fn grid_for_inbox(all: &[Cells], width: usize) -> Grid {
    let widest = |f: &dyn Fn(&Cells) -> usize| all.iter().map(f).max().unwrap_or(0);
    let phrase_nat = widest(&|c| phrase_cell_w(c));
    // Without the BLOCKED rows, whose tally spills over the columns to its right.
    let name_nat = all
        .iter()
        .filter(|c| c.section != Section::Blocked)
        .map(|c| cells(&c.cells.name))
        .max()
        .unwrap_or(0);
    let digits =
        crate::inbox::count_digits(all.iter().filter_map(|c| c.checks_n).max().unwrap_or(0));
    let mut grid = Grid {
        alias_w: widest(&|c| cells(&c.alias)).clamp(8, 18),
        phase_w: widest(&|c| c.cells.phase_cell_width()).clamp(5, 18),
        name_w: name_nat.clamp(8, NAME_MAX_W),
        checks_w: CHECKS_W.max(digits + CHECKS_UNIT_W),
        phrase_w: if phrase_nat == 0 {
            0
        } else {
            phrase_nat.max(PHRASE_MIN_W)
        },
        age_w: if width >= AGE_MIN_W { AGE_W } else { 0 },
        command_w: 0,
    };
    let command_natural = all
        .iter()
        .filter(|c| c.section == Section::Fix)
        .map(|c| cells(&c.cells.command))
        .max()
        .unwrap_or(0);
    if command_natural > 0 && grid.age_w > 0 {
        let natural = command_natural.clamp(COMMAND_MIN_W, COMMAND_MAX_W);
        // Measured with the phrase column at its pre-extras cap, so a row's labels
        // never cost the FIX rows their command.
        let capped = Grid {
            phrase_w: grid.phrase_w.min(PHRASE_MAX_W),
            ..grid
        };
        if capped.total() + 2 + natural <= width {
            grid.command_w = natural;
        }
    }
    // Phase identity outranks the other cells: the phase text must stay whole, so
    // the alias and the name give way before the phase cell does, and the phase
    // cell gives up workstream-name cells (never the phase number) before it
    // drops below the floor of 5.
    let floor = |keep: usize| {
        all.iter()
            .map(|c| c.cells.phase_cell_floor(keep))
            .max()
            .unwrap_or(0)
            .clamp(5, 18)
    };
    // (alias floor, name floor, workstream-name cells the phase cell keeps)
    let steps: [(usize, usize, usize); 4] = [(10, 16, 12), (8, 12, 8), (8, 8, 4), (8, 8, 2)];
    // The extras (`2 files`, label counts) keep their room until the other
    // columns have given way; only then does the phrase drop to its floor.
    let extras_nat = widest(&|c| extras_floor_w(c));
    let extras_floor = extras_nat.clamp(PHRASE_MIN_W, PHRASE_MAX_W);
    while grid.total() > width && grid.phrase_w > extras_floor {
        grid.phrase_w -= 1;
    }
    for (alias_min, name_min, keep) in steps {
        while grid.total() > width && grid.alias_w > alias_min {
            grid.alias_w -= 1;
        }
        while grid.total() > width && grid.name_w > name_min {
            grid.name_w -= 1;
        }
        let min_phase = floor(keep).min(grid.phase_w);
        while grid.total() > width && grid.phase_w > min_phase {
            grid.phase_w -= 1;
        }
    }
    while grid.total() > width && grid.phrase_w > PHRASE_MIN_W {
        grid.phrase_w -= 1;
    }
    while grid.total() > width && grid.phase_w > 5 {
        grid.phase_w -= 1;
    }
    // Last, so that the command column and the narrowing are decided with the capped
    // name: a long name never hides the command.
    if width > NAME_CAPPED_TO_W {
        let unused = width.saturating_sub(grid.total());
        grid.name_w += unused.min(name_nat.saturating_sub(grid.name_w));
        // The labels' whole need, also beyond `PHRASE_MAX_W`: no label gives way here.
        let phrase_floor = extras_nat.max(PHRASE_MIN_W).max(majority_phrase_w(all));
        let given = grid
            .phrase_w
            .saturating_sub(phrase_floor)
            .min(name_nat.saturating_sub(grid.name_w));
        grid.phrase_w -= given;
        grid.name_w += given;
    }
    grid
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// The phrase column's natural width: the phrase (capped at [`PHRASE_MAX_W`]),
/// then two cells and the extras (`2 files`, label counts) when the row has any.
fn phrase_cell_w(c: &Cells) -> usize {
    let extras = cells(&c.cells.extras);
    let phrase = cells(&c.cells.phrase).min(PHRASE_MAX_W);
    if extras == 0 {
        phrase
    } else if phrase == 0 {
        extras
    } else {
        phrase + 2 + extras
    }
}

/// The narrowest phrase column that shows the phrase cells of more than half of the
/// rows whole. The BLOCKED rows draw no such cell and do not count.
fn majority_phrase_w(all: &[Cells]) -> usize {
    let mut widths: Vec<usize> = all
        .iter()
        .filter(|c| c.section != Section::Blocked)
        .map(phrase_cell_w)
        .collect();
    widths.sort_unstable();
    widths.get(widths.len() / 2).copied().unwrap_or(0)
}

/// The phrase column a row needs to keep all its extras whole beside the first
/// [`PHRASE_KEEP_W`] cells of its phrase; 0 for a row without extras.
fn extras_floor_w(c: &Cells) -> usize {
    let extras = cells(&c.cells.extras);
    let phrase = cells(&c.cells.phrase);
    match (extras, phrase) {
        (0, _) => 0,
        (_, 0) => extras,
        _ => phrase.min(PHRASE_KEEP_W) + 2 + extras,
    }
}

/// A row's phrase cell in `w` cells: the phrase, then the extras that fit
/// **whole** (`2 files` first, then each label count), the phrase cut to the
/// rest. An extra that does not fit is dropped, never cut mid-label, and leaves
/// ` · …` after the last whole one (the expanded row lists each item's label);
/// the phrase keeps at least [`PHRASE_KEEP_W`] cells (or all of it) before an
/// extra gives way. Returns `(phrase, extras)`.
fn phrase_and_extras(c: &Cells, w: usize) -> (String, String) {
    let phrase = &c.cells.phrase;
    if c.cells.extras.is_empty() {
        return (fit_cells(phrase, w), String::new());
    }
    let phrase_w = cells(phrase);
    let (keep, gap) = if phrase_w == 0 {
        (0, 0)
    } else {
        (phrase_w.min(PHRASE_KEEP_W), 2)
    };
    let parts: Vec<&str> = c.cells.extras.split(OWNER_SEP).collect();
    // A dropped extra leaves a trace: ` · …` after the last whole one.
    let extras = (1..=parts.len())
        .rev()
        .map(|n| {
            let mut text = parts[..n].join(OWNER_SEP);
            if n < parts.len() {
                text.push_str(OWNER_SEP);
                text.push('\u{2026}');
            }
            text
        })
        .find(|text| keep + gap + cells(text) <= w)
        .unwrap_or_default();
    if extras.is_empty() {
        return (fit_cells(phrase, w), String::new());
    }
    let room = w.saturating_sub(gap + cells(&extras));
    (fit_cells(phrase, room), extras)
}

/// One group row as spans, cut to `width`, the cursor row Cyan + BOLD throughout.
fn row_line(c: &Cells, grid: &Grid, width: usize, cursor: bool, expanded: bool) -> Line<'static> {
    let plain = owner_block::style_for(&c.cells, Style::default());
    let mut spans: Vec<Span<'static>> = vec![
        Span::raw(if cursor { ">" } else { " " }),
        Span::raw(if expanded {
            glyphs::TRIANGLE_DOWN_SMALL
        } else {
            glyphs::TRIANGLE_RIGHT_SMALL
        }),
        Span::raw(" "),
        Span::styled(pad(&c.alias, grid.alias_w, false), plain),
        Span::raw("  "),
    ];
    let (prefix, rest) = owner_block::phase_cell(&c.cells, grid.phase_w);
    let gap = blanks(grid.phase_w.saturating_sub(cells(&prefix) + cells(&rest)));
    if !prefix.is_empty() {
        spans.push(Span::styled(
            prefix,
            owner_block::style_for(
                &c.cells,
                Style::default().fg(ratatui::style::Color::Magenta),
            ),
        ));
    }
    spans.push(Span::styled(format!("{rest}{gap}"), plain));
    spans.push(Span::raw("  "));
    if c.section == Section::Blocked {
        // The tally spills over the columns to its right.
        let used = GUTTER_W + grid.alias_w + 2 + grid.phase_w + 2;
        spans.push(Span::styled(
            fit_cells(&c.cells.name, width.saturating_sub(used)),
            plain,
        ));
    } else {
        spans.push(Span::styled(pad(&c.cells.name, grid.name_w, false), plain));
        spans.push(Span::raw("  "));
        let checks = c.checks_n.map_or_else(String::new, |n| {
            crate::inbox::checks_cell(n, grid.checks_w - CHECKS_UNIT_W)
        });
        spans.push(Span::styled(pad(&checks, grid.checks_w, true), plain));
        if grid.phrase_w > 0 {
            spans.push(Span::raw("  "));
            // The phrase, then its extras (`2 files`, label counts) DIM; the
            // extras are kept whole and the phrase gives way first.
            let (phrase, extras) = phrase_and_extras(c, grid.phrase_w);
            let mut used = cells(&phrase);
            spans.push(Span::styled(phrase, plain));
            if !extras.is_empty() {
                let gap = if used == 0 { 0 } else { 2 };
                spans.push(Span::raw(blanks(gap)));
                used += gap + cells(&extras);
                spans.push(Span::styled(extras, plain.add_modifier(Modifier::DIM)));
            }
            spans.push(Span::raw(blanks(grid.phrase_w.saturating_sub(used))));
        }
        if grid.age_w > 0 {
            spans.push(Span::raw("  "));
            match &c.cells.age {
                Some(age) => {
                    let age_spans = owner_block::age_spans(age, &c.cells);
                    let used: usize = age_spans.iter().map(Span::width).sum();
                    spans.extend(age_spans);
                    spans.push(Span::raw(blanks(grid.age_w.saturating_sub(used))));
                }
                None => spans.push(Span::raw(blanks(grid.age_w))),
            }
        }
        if grid.command_w > 0 && c.section == Section::Fix && !c.cells.command.is_empty() {
            spans.push(Span::raw("  "));
            spans.push(Span::styled(
                fit_cells(&c.cells.command, grid.command_w),
                plain,
            ));
        }
    }
    // Trailing blanks carry no meaning and are not drawn.
    while spans
        .last()
        .is_some_and(|span| span.content.trim().is_empty())
    {
        spans.pop();
    }
    if let Some(last) = spans.last_mut() {
        let trimmed = last.content.trim_end().to_owned();
        last.content = trimmed.into();
    }
    if cursor {
        for span in &mut spans {
            span.style = span.style.patch(owner_block::cursor_style());
        }
    }
    fit_spans(spans, width)
}

/// A section title: BOLD (DIM for BLOCKED). The first title also carries the DIM
/// column heads `checks` and `age`, when they fit after it.
fn title_line(section: Section, heads: Option<&Grid>, width: usize) -> Line<'static> {
    let style = if section == Section::Blocked {
        dim()
    } else {
        Style::default().add_modifier(Modifier::BOLD)
    };
    let title = format!(" {}", section.title());
    let mut spans = vec![Span::styled(title.clone(), style)];
    if let Some(grid) = heads {
        let at = cells(&title);
        if at < grid.checks_x().saturating_sub(1) {
            spans.push(Span::raw(blanks(grid.checks_x() - at)));
            spans.push(Span::styled(pad("checks", grid.checks_w, true), dim()));
            if grid.age_w > 0 {
                let used = grid.checks_x() + grid.checks_w;
                spans.push(Span::raw(blanks(grid.age_x().saturating_sub(used))));
                spans.push(Span::styled("age", dim()));
            }
        }
    }
    fit_spans(spans, width)
}

/// One line of the body: a section title, a milestone sub-header, the row with
/// that index (over the stop rows), a line under an expanded row, or a lingering
/// row of a finished settle (an index over the ghosts, drawn only).
#[derive(Debug, Clone, PartialEq)]
enum BodyItem {
    Title(Section),
    /// The heading above rows of an open fold (DIM): an archived milestone's label
    /// in Old debt (escaped), the fold's name for Stale and Acknowledged.
    Sub(String),
    Row(usize),
    Extra(Line<'static>),
    /// A row whose settle just finished: `✓ phase 01 skipped` for about two
    /// seconds. Never a cursor stop (quick 261118-v6l, I-8).
    Ghost(usize),
}

/// A row that is already gone from the digest and still drawn for [`LINGER`], with
/// the settle that finished it.
///
/// [`LINGER`]: settle_pending::LINGER
struct Ghost {
    row: InboxRow,
    entry: settle_pending::PendingSettle,
}

/// The lingering rows of every project with a finished settle, as inbox rows (I-8):
/// each snapshot taken at Yes whose identity no current row has, kept when the lane
/// filter shows its section. A row in an open fold never lingers (only the
/// unfolded rows are snapshotted).
fn ghost_rows(ctx: &AppContext) -> Vec<Ghost> {
    let fold_days = ctx.config.preferences.owner_fold_days();
    let mut aliases: Vec<&String> = ctx.config.projects.keys().collect();
    aliases.sort();
    let mut out = Vec::new();
    for alias in aliases {
        if !ctx.settle_pending.has_done(alias) {
            continue;
        }
        let Some(digest) = ctx.owner_digest(alias) else {
            continue;
        };
        let (current, folded) = owner_block::inbox_sources(digest, fold_days);
        let live: std::collections::HashSet<GroupKey> = current
            .iter()
            .chain(&folded)
            .map(|src| src.key.clone())
            .collect();
        let progress = alias_progress(ctx, alias);
        let phases_open = digest.closes_after.phases_open.len();
        for (src, entry) in ctx.settle_pending.lingering_inbox(alias, &live) {
            let section = Section::of(src);
            if !ctx.inbox_view.filter.shows(section) {
                continue;
            }
            out.push(Ghost {
                row: InboxRow {
                    alias: alias.clone(),
                    src: src.clone(),
                    section,
                    progress,
                    phases_open,
                    fold: None,
                },
                entry: entry.clone(),
            });
        }
    }
    out
}

/// The line of a lingering row: the row's cells without phrase, extras, age and
/// command, DIM, then the `✓` badge (not dimmed) from the phrase column. Never the
/// cursor, never expanded.
fn ghost_line(ctx: &AppContext, ghost: &Ghost, grid: &Grid, width: usize) -> Line<'static> {
    let Some(mut c) = cells_of(ctx, &ghost.row) else {
        return Line::from("");
    };
    clear_phrase_cells(&mut c);
    let mut line = row_line(&c, grid, width, false, false);
    for span in &mut line.spans {
        span.style = span.style.add_modifier(Modifier::DIM);
    }
    settle_pending::badged_row(
        line,
        grid.checks_x() + grid.checks_w + 2,
        &ghost.entry,
        std::time::Instant::now(),
        width,
    )
}

/// A section's title in front of its first row, unless it is already the last.
fn push_title(plan: &mut Vec<BodyItem>, last: &mut Option<Section>, section: Section) {
    if *last != Some(section) {
        plan.push(BodyItem::Title(section));
        *last = Some(section);
    }
}

/// The body's lines over the stop rows: titles in front of each section, a
/// sub-header in front of each Old debt milestone and of the Stale (older than
/// `fold_days`) and Acknowledged rows, `extra(row)` under a row, and
/// the lingering `ghosts` merged into the current rows in [`row_order`] (never into
/// the folds), each with its section title when no stop row opens that section.
fn build_plan(
    rows: &[InboxRow],
    ghosts: &[Ghost],
    fold_days: u32,
    extra: &mut dyn FnMut(&InboxRow) -> Vec<Line<'static>>,
) -> Vec<BodyItem> {
    let mut plan = Vec::new();
    let mut last: Option<Section> = None;
    let mut last_fold: Option<Fold> = None;
    let mut last_label: Option<Option<String>> = None;
    let mut waiting: Vec<usize> = (0..ghosts.len()).collect();
    waiting.sort_by(|a, b| row_order(&ghosts[*a].row, &ghosts[*b].row));
    let mut waiting = waiting.into_iter().peekable();
    for (index, row) in rows.iter().enumerate() {
        // A ghost sorts before the first current row it orders ahead of; the
        // folds' rows come after every ghost.
        while let Some(&g) = waiting.peek() {
            if row.fold.is_none() && row_order(&ghosts[g].row, row) != Ordering::Less {
                break;
            }
            push_title(&mut plan, &mut last, ghosts[g].row.section);
            plan.push(BodyItem::Ghost(g));
            waiting.next();
        }
        if row.fold != last_fold {
            last_fold = row.fold;
            last_label = None;
            match row.fold {
                Some(Fold::Stale) => {
                    plan.push(BodyItem::Sub(format!("Stale (older than {fold_days} d)")));
                }
                Some(Fold::Acknowledged) => {
                    plan.push(BodyItem::Sub("Acknowledged".to_owned()));
                }
                _ => {}
            }
        }
        if row.fold.is_none() {
            push_title(&mut plan, &mut last, row.section);
        } else if row.fold == Some(Fold::OldDebt) {
            let label = owner_block::scope_label(&row.src.group.scope);
            if last_label.as_ref() != Some(&label) {
                plan.push(BodyItem::Sub(
                    label.as_deref().map(shown).unwrap_or_default(),
                ));
                last_label = Some(label);
            }
        }
        plan.push(BodyItem::Row(index));
        plan.extend(extra(row).into_iter().map(BodyItem::Extra));
    }
    for g in waiting {
        push_title(&mut plan, &mut last, ghosts[g].row.section);
        plan.push(BodyItem::Ghost(g));
    }
    plan
}

/// The body's lines with nothing expanded.
#[cfg(test)]
fn body_plan(rows: &[InboxRow]) -> Vec<BodyItem> {
    build_plan(rows, &[], 90, &mut |_| Vec::new())
}

/// The lines under an expanded row (D-06): the Owner block's own formatter one
/// cell further right (the inbox gutter is three cells), then, inbox only, the
/// exact command `v` would launch.
fn expansion_for(ctx: &AppContext, row: &InboxRow, width: usize) -> Vec<Line<'static>> {
    let (mut lines, map) = owner_block::inbox_expansion_lines_mapped(&row.src, width, 1);
    let group = owner_row_actions::row_group(ctx, &row.alias, &row.src);
    if let Ok(plan) = owner_actions::run_plan(ctx, &row.alias, &group) {
        lines.push(owner_block::dim_line(
            5,
            &format!("run {}", shown(&plan.command.to_string())),
            width,
        ));
    }
    if row.fold == Some(Fold::Acknowledged) {
        for line in &mut lines {
            for span in &mut line.spans {
                span.style = span.style.add_modifier(Modifier::DIM);
            }
        }
    }
    // D-04: the selected check or file line is highlighted in place, no gutter,
    // no new line, no change of text.
    if let Some(at) = selected_sub_line(ctx, row, &map) {
        for span in &mut lines[at].spans {
            span.style = span.style.patch(owner_block::cursor_style());
        }
    }
    lines
}

/// The expansion line of the sub-stop the sub-cursor rests on, when `row` is the
/// cursor row and draws that stop.
fn selected_sub_line(ctx: &AppContext, row: &InboxRow, map: &[(usize, SubStop)]) -> Option<usize> {
    let stop = ctx.inbox_view.sub_stop()?;
    match &ctx.inbox_view.cursor {
        Some(InboxStop::Row(key)) if *key == row.key() => owner_block::sub_line(map, &stop),
        _ => None,
    }
}

/// Move `offset` the least amount that shows the selected sub-stop with the lines
/// that belong to it: up to the next stop, or for the last stop to the end of the
/// row's expansion. When they do not fit, the stop's own line stays in view.
fn scroll_to_item(
    offset: usize,
    ctx: &AppContext,
    plan: &[BodyItem],
    rows: &[InboxRow],
    at: usize,
    width: usize,
    height: usize,
) -> usize {
    let Some(row) = rows.get(at).filter(|_| height > 0) else {
        return offset;
    };
    let map = owner_block::inbox_expansion_lines_mapped(&row.src, width, 1).1;
    let Some(line) = selected_sub_line(ctx, row, &map) else {
        return offset;
    };
    let Some(first) = plan
        .iter()
        .position(|item| matches!(item, BodyItem::Row(index) if *index == at))
        .map(|row_pos| row_pos + 1)
    else {
        return offset;
    };
    let pos = first + line;
    let end = match map.iter().map(|(next, _)| *next).find(|next| *next > line) {
        Some(next) => first + next - 1,
        None => {
            let extras = plan[first..]
                .iter()
                .take_while(|item| matches!(item, BodyItem::Extra(_)))
                .count();
            (first + extras).saturating_sub(1).max(pos)
        }
    };
    offset
        .max((end + 1).saturating_sub(height))
        .min(pos)
        .min(plan.len().saturating_sub(height))
}

/// [`build_plan`] with the expanded rows' lines at `width`.
fn full_plan(ctx: &AppContext, rows: &[InboxRow], width: usize) -> Vec<BodyItem> {
    full_plan_with(ctx, rows, &ghost_rows(ctx), width)
}

/// [`full_plan`] over lingering rows the caller already built.
fn full_plan_with(
    ctx: &AppContext,
    rows: &[InboxRow],
    ghosts: &[Ghost],
    width: usize,
) -> Vec<BodyItem> {
    let fold_days = ctx.config.preferences.owner_fold_days();
    build_plan(rows, ghosts, fold_days, &mut |row| {
        if ctx.inbox_view.expanded.contains(&row.key()) {
            expansion_for(ctx, row, width)
        } else {
            Vec::new()
        }
    })
}

/// The first body line drawn so the cursor row is visible, keeping `offset` when
/// it already is. A row that opens its section (or milestone) brings its title
/// with it, and its expansion stays in view when it fits.
fn scroll_for(offset: usize, plan: &[BodyItem], cursor_row: usize, height: usize) -> usize {
    if height == 0 {
        return 0;
    }
    let line = plan
        .iter()
        .position(|item| matches!(item, BodyItem::Row(index) if *index == cursor_row))
        .unwrap_or(0);
    let top = if line > 0 && matches!(plan[line - 1], BodyItem::Title(_) | BodyItem::Sub(_)) {
        line - 1
    } else {
        line
    };
    let mut end = line;
    while end + 1 < plan.len() && matches!(plan[end + 1], BodyItem::Extra(_)) {
        end += 1;
    }
    let end = end.min(line + height - 1);
    let mut offset = offset;
    if end >= offset + height {
        offset = end + 1 - height;
    }
    if top < offset {
        offset = top;
    }
    if line >= offset + height {
        offset = line + 1 - height;
    }
    offset.min(plan.len().saturating_sub(height))
}

/// The header's left text (D-02) over every registered project that has a digest.
/// The degenerate states have their own words: no project, or no digest at all.
fn header_left(ctx: &AppContext, with_projects: bool, with_blocked: bool) -> String {
    let count = ctx.config.projects.len();
    let projects = format!(
        "{count} {}",
        if count == 1 { "project" } else { "projects" }
    );
    let (loaded, loading, _) = state_counts(ctx);
    if count == 0 {
        return format!(" Owner inbox \u{2500}\u{2500} {projects}");
    }
    if loaded == 0 {
        return if loading > 0 {
            " Owner inbox \u{2500}\u{2500} loading".to_owned()
        } else {
            format!(" Owner inbox \u{2500}\u{2500} {projects}")
        };
    }
    let (mut test, mut decide, mut fix, mut blocked) = (0usize, 0usize, 0usize, 0usize);
    let mut phases_only = true;
    for alias in ctx.config.projects.keys() {
        let Some(digest) = ctx.owner_digest(alias) else {
            continue;
        };
        let numbers = owner_numbers(digest);
        test += numbers.test;
        decide += numbers.decide;
        fix += numbers.fix;
        phases_only &= numbers.fix_is_phases;
        blocked += digest.blocked;
    }
    let fix_text = if phases_only {
        format!("fix {fix} {}", if fix == 1 { "phase" } else { "phases" })
    } else {
        format!("fix {fix}")
    };
    let projects = if with_projects {
        format!("{projects}{OWNER_SEP}")
    } else {
        String::new()
    };
    let blocked = if with_blocked {
        format!("{OWNER_SEP}blocked {blocked}")
    } else {
        String::new()
    };
    format!(
        " Owner inbox \u{2500}\u{2500} {projects}test {test}{OWNER_SEP}decide {decide}\
         {OWNER_SEP}{fix_text}{blocked}"
    )
}

/// The lane keys on the right: `[n]` BOLD, the name plain; the active token
/// REVERSED (D-03).
fn lane_keys(short: bool, active: Option<usize>) -> Vec<Span<'static>> {
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let names: [(&str, &str, &str); 5] = [
        ("[1]", "Test", "T"),
        ("[2]", "Decide", "D"),
        ("[3]", "Fix", "F"),
        ("[4]", "Blocked", "B"),
        ("[a]", "ll", "ll"),
    ];
    let mut spans = Vec::new();
    for (index, (key, long, abbr)) in names.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw(" "));
        }
        let mark = if active == Some(index) {
            Modifier::REVERSED
        } else {
            Modifier::empty()
        };
        spans.push(Span::styled((*key).to_owned(), bold.add_modifier(mark)));
        spans.push(Span::styled(
            (if short { *abbr } else { *long }).to_owned(),
            Style::default().add_modifier(mark),
        ));
    }
    spans
}

/// The header (UI-SPEC "Header ladder", six rungs): the first rung that fits
/// wins. A rung first drops the DIM ` · {U} unreadable` clause, then
/// ` · {M} loading`, before the next rung is tried.
fn header_line(ctx: &AppContext, width: usize, active: Option<usize>) -> Line<'static> {
    let (_, loading, unreadable) = state_counts(ctx);
    let clause = |n: usize, word: &str| {
        (n > 0).then(|| Span::styled(format!("{OWNER_SEP}{n} {word}"), dim()))
    };
    let loading_clause = clause(loading, "loading");
    let unreadable_clause = clause(unreadable, "unreadable");
    let levels: [Vec<Span<'static>>; 3] = [
        loading_clause
            .iter()
            .chain(unreadable_clause.iter())
            .cloned()
            .collect(),
        loading_clause.iter().cloned().collect(),
        Vec::new(),
    ];
    // (project count, blocked clause, lane keys: Some(short) or none)
    let rungs: [(bool, bool, Option<bool>); 5] = [
        (true, true, Some(false)),
        (false, true, Some(false)),
        (false, true, Some(true)),
        (false, false, Some(true)),
        (false, false, None),
    ];
    for (with_projects, with_blocked, keys) in rungs {
        let left = header_left(ctx, with_projects, with_blocked);
        let right = keys.map(|short| lane_keys(short, active));
        let right_w = right
            .as_ref()
            .map_or(0, |r| r.iter().map(Span::width).sum::<usize>());
        for clauses in &levels {
            let left_w = cells(&left) + clauses.iter().map(Span::width).sum::<usize>();
            let fits = match &right {
                Some(_) => left_w + 2 + right_w <= width,
                None => left_w <= width,
            };
            if !fits {
                continue;
            }
            let mut spans = vec![Span::raw(left)];
            spans.extend(clauses.iter().cloned());
            if let Some(right) = right {
                spans.push(Span::raw(blanks(width - left_w - right_w)));
                spans.extend(right);
            }
            return Line::from(spans);
        }
    }
    fit_spans(vec![Span::raw(header_left(ctx, false, false))], width)
}

/// The body copy while no row is listed (UI-SPEC "Empty, loading and error
/// states"), all DIM. Absent data is `loading` or `unreadable`, never clean.
fn empty_copy(ctx: &AppContext) -> String {
    let (loaded, loading, unreadable) = state_counts(ctx);
    if ctx.config.projects.is_empty() {
        " No projects registered. Press Esc, then a to add one.".to_owned()
    } else if loaded == 0 && loading > 0 {
        format!(" {DRY_RUN_LOADING}")
    } else if loaded == 0 {
        format!(" No project could be read ({unreadable} unreadable)")
    } else {
        // The counts come before the key hint, so a narrow screen cuts only the hint.
        let filter = ctx.inbox_view.filter;
        let mut copy = filter.empty_lane().to_owned();
        if loading + unreadable > 0 {
            copy.push_str(" so far");
        }
        for (n, word) in [(loading, "loading"), (unreadable, "unreadable")] {
            if n > 0 {
                copy.push_str(&format!("{OWNER_SEP}{n} {word}"));
            }
        }
        copy + &filter.empty_hint()
    }
}

/// [`footer_line_at`] for the view as it is now.
#[cfg(test)]
fn footer_line(ctx: &AppContext, width: usize) -> Line<'static> {
    let (rows, folds) = (stop_rows(ctx), fleet_folds(ctx));
    let cursor = cursor_pos(ctx, &rows);
    footer_line_at(ctx, width, &rows, &folds, cursor)
}

/// The footer: the status message while one is live, else the hints of the row
/// the cursor rests on: only keys that act on it, from the shared row action model,
/// cut to `width` by its fit order. With no stop at all (an empty inbox) only `[Esc]`
/// and `[?]` remain. `rows`, `folds` and `cursor` are the frame's.
fn footer_line_at(
    ctx: &AppContext,
    width: usize,
    rows: &[InboxRow],
    folds: &[Fold],
    cursor: Option<usize>,
) -> Line<'static> {
    if let Some((message, _)) = &ctx.status_message {
        // The status line is composed from authored copy and project text in one
        // string, so the escape happens here, at the consumer (as on the dashboard).
        return Line::from(Span::raw(fit_cells(&shown(message), width)));
    }
    let Some(at) = cursor else {
        return Line::from(vec![
            Span::raw("  "),
            Span::styled("[Esc]", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw("back  "),
            Span::styled("[?]", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw("help"),
        ]);
    };
    let Some(row) = rows.get(at) else {
        // The fold line.
        let fold = sub_cursor_of(ctx, folds);
        let open = fold.is_some_and(|fold| ctx.inbox_view.open_folds.contains(&fold));
        let enter = match fold {
            Some(Fold::Todos) | None => Enter::Nothing,
            Some(_) if open => Enter::CloseFold,
            Some(_) => Enter::OpenFold,
        };
        let actions = owner_row_actions::fold_line_actions(fold, open);
        return owner_row_actions::footer_spans(
            Host::Inbox,
            &actions,
            enter,
            true,
            Chrome::Back,
            width,
        );
    };
    let expanded = ctx.inbox_view.expanded.contains(&row.key());
    let sub = ctx.inbox_view.sub_stop().filter(|_| expanded);
    let actions = owner_row_actions::row_actions(
        ctx,
        Host::Inbox,
        &row.alias,
        &row.src,
        sub.as_ref(),
        expanded,
    );
    let enter = if sub.is_some() {
        Enter::View
    } else {
        Enter::Actions
    };
    owner_row_actions::footer_spans(Host::Inbox, &actions, enter, false, Chrome::Back, width)
}

// ---------------------------------------------------------------------------
// Fold line (D-02, D-19), collapsed
// ---------------------------------------------------------------------------

/// The fleet totals behind the pinned fold line, over every registered project
/// that has a digest: what the CLI's folds count (`inbox::render_text`).
#[derive(Debug, Default, PartialEq, Eq)]
struct FoldTotals {
    old_debt: usize,
    old_projects: usize,
    /// Archived open questions are not checks: `items` once any are counted.
    old_unit_items: bool,
    /// The entries older than `fold_days`, summed over every project (D-09).
    stale: StaleTotals,
    acknowledged: usize,
    todos: usize,
    todo_projects: usize,
    todos_unreadable: usize,
}

fn fold_totals(ctx: &AppContext) -> FoldTotals {
    let fold_days = ctx.config.preferences.owner_fold_days();
    let mut totals = FoldTotals::default();
    let mut stale = Vec::new();
    for alias in ctx.config.projects.keys() {
        let Some(digest) = ctx.owner_digest(alias) else {
            continue;
        };
        let old = digest.archived.total();
        totals.old_debt += old;
        totals.old_projects += usize::from(old > 0);
        totals.old_unit_items |= digest.archived.decide > 0;
        stale.push(stale_totals(&triage_entries(digest, fold_days)));
        totals.acknowledged += owner_block::acknowledged_files(digest);
        totals.todos += digest.hidden.todos;
        totals.todo_projects += usize::from(digest.hidden.todos > 0);
        totals.todos_unreadable += usize::from(digest.hidden.todos_unreadable);
    }
    totals.stale = stale.into_iter().sum();
    totals
}

impl FoldTotals {
    /// The folds with content, in line order (D-02, D-19): Triage when todos were
    /// counted or could not be read (it is a stop so a refusal can reach it, but it
    /// never opens). Empty means there is no fold line.
    fn folds(&self) -> Vec<Fold> {
        [
            (Fold::OldDebt, self.old_debt > 0),
            (Fold::Stale, self.stale.entries > 0),
            (Fold::Acknowledged, self.acknowledged > 0),
            (Fold::Todos, self.todos > 0 || self.todos_unreadable > 0),
        ]
        .into_iter()
        .filter_map(|(fold, offered)| offered.then_some(fold))
        .collect()
    }
}

/// [`fold_line_at`] without the cursor.
#[cfg(test)]
fn fold_line(ctx: &AppContext, width: usize) -> Option<Line<'static>> {
    fold_line_at(ctx, width, &fold_totals(ctx), None)
}

/// The pinned fold line (UI-SPEC "Fold-line ladder"): the first of three rungs
/// that fits, folds without content omitted, then `fit_cells` on the shortest.
/// `None` when no fold has content. An open fold's marker is the down triangle. When
/// the cursor rests on the line (`cursor` is the sub-cursor's fold) it has the `>`
/// gutter and the sub-cursor's fold is Cyan + BOLD.
fn fold_line_at(
    ctx: &AppContext,
    width: usize,
    t: &FoldTotals,
    cursor: Option<Option<Fold>>,
) -> Option<Line<'static>> {
    if t.folds().is_empty() {
        return None;
    }
    let plural = crate::inbox::plural;
    let unit = |n: usize| {
        if t.old_unit_items {
            plural(n, "item", "items")
        } else {
            plural(n, "check", "checks")
        }
    };
    let projects = |n: usize| plural(n, "project", "projects");
    let all_unreadable = t.todos == 0;
    let fold_days = ctx.config.preferences.owner_fold_days();
    // (old debt, acknowledged, triage) texts of one rung; the third is DIM.
    let rung = |n: usize| -> Vec<(String, bool, Fold)> {
        let mut parts = Vec::new();
        if t.old_debt > 0 {
            parts.push((
                match n {
                    0 => format!(
                        "Old debt: {} in {} (archived milestones)",
                        unit(t.old_debt),
                        projects(t.old_projects)
                    ),
                    1 => format!(
                        "Old debt: {} in {}",
                        unit(t.old_debt),
                        projects(t.old_projects)
                    ),
                    _ => format!("Old debt ({})", t.old_debt),
                },
                false,
                Fold::OldDebt,
            ));
        }
        if t.stale.entries > 0 {
            parts.push((
                match n {
                    0 => crate::inbox::stale_fold_text(&t.stale, fold_days),
                    1 => format!(
                        "Stale: {}",
                        plural(
                            t.stale.items,
                            if t.stale.non_check { "item" } else { "check" },
                            if t.stale.non_check { "items" } else { "checks" }
                        )
                    ),
                    // Items, as Old debt counts checks (38-UI-REVIEW fix 6).
                    _ => format!("Stale ({})", t.stale.items),
                },
                false,
                Fold::Stale,
            ));
        }
        if t.acknowledged > 0 {
            parts.push((
                match n {
                    0 | 1 => format!("Acknowledged ({})", plural(t.acknowledged, "file", "files")),
                    _ => format!("Acknowledged ({})", t.acknowledged),
                },
                false,
                Fold::Acknowledged,
            ));
        }
        if t.todos > 0 || t.todos_unreadable > 0 {
            let text = match (n, all_unreadable) {
                (0 | 1, true) => "Triage: ?".to_owned(),
                (_, true) => "Triage ?".to_owned(),
                (0, false) => {
                    let mut text = format!(
                        "Triage: {} in {}",
                        plural(t.todos, "pending todo", "pending todos"),
                        projects(t.todo_projects)
                    );
                    if t.todos_unreadable > 0 {
                        text.push_str(&format!(" (+{} unreadable)", t.todos_unreadable));
                    }
                    text
                }
                (1, false) => format!(
                    "Triage: {} in {}",
                    plural(t.todos, "todo", "todos"),
                    projects(t.todo_projects)
                ),
                (_, false) => format!("Triage {}", t.todos),
            };
            parts.push((text, true, Fold::Todos));
        }
        parts
    };
    let build = |parts: Vec<(String, bool, Fold)>| -> Vec<Span<'static>> {
        let mut spans = vec![if cursor.is_some() {
            Span::styled(">", owner_block::cursor_style())
        } else {
            Span::raw(" ")
        }];
        for (index, (text, muted, fold)) in parts.into_iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("   "));
            }
            let mut style = if muted { dim() } else { Style::default() };
            if cursor == Some(Some(fold)) {
                style = style.patch(owner_block::cursor_style());
            }
            let marker = if ctx.inbox_view.open_folds.contains(&fold) {
                glyphs::TRIANGLE_DOWN_SMALL
            } else {
                glyphs::TRIANGLE_RIGHT_SMALL
            };
            spans.push(Span::styled(format!("{marker} {text}"), style));
        }
        spans
    };
    for n in 0..2 {
        let spans = build(rung(n));
        if spans.iter().map(Span::width).sum::<usize>() <= width {
            return Some(Line::from(spans));
        }
    }
    Some(fit_spans(build(rung(2)), width))
}

// ---------------------------------------------------------------------------
// The screen
// ---------------------------------------------------------------------------

/// The Owner inbox.
pub struct InboxScreen {
    /// The body height of the last frame, for `PageUp`/`PageDown` and the scroll.
    viewport: Cell<usize>,
    /// The width of the last frame: expansion lines are cut to it, the scroll
    /// counts them, and the help opened over this screen wraps to it.
    width: Cell<usize>,
    /// The open action menu (Enter on a group or debug row, quick 261119-f5b).
    /// Only the target and the selection live here; the entries are recomputed from
    /// the shared model every frame and every key.
    menu: RefCell<Option<ActionMenu>>,
    /// The cursor row's cells in the last frame: where the menu hangs from.
    anchor: Cell<Option<Rect>>,
}

/// What a frame draws from the digests. `render` computes it once and every part
/// reads it from here: building it copies every project's groups.
struct Drawn {
    totals: FoldTotals,
    folds: Vec<Fold>,
    /// The cursor stops ([`stop_rows`]).
    rows: Vec<InboxRow>,
    /// [`cursor_pos`] over `rows`.
    cursor: Option<usize>,
}

impl Drawn {
    /// The row under the cursor; `None` on the fold line and without a stop.
    fn cursor_row(&self) -> Option<&InboxRow> {
        self.cursor.and_then(|at| self.rows.get(at))
    }
}

/// The rows under the body.
#[derive(Clone)]
struct Pinned {
    rule: Rect,
    fold: Rect,
    footer: Rect,
    /// The cursor rests on the fold line.
    on_fold: bool,
    /// ` {first}-{last} of {total}` while body rows are clipped.
    hint: Option<String>,
}

impl InboxScreen {
    /// The open action menu, on top of everything else (drawn last).
    fn render_menu(&self, frame: &mut Frame, area: Rect, ctx: &AppContext, drawn: &Drawn) {
        let actions = self
            .menu
            .borrow()
            .as_ref()
            .and_then(|menu| Self::menu_actions_on(menu, ctx, drawn.cursor_row()));
        owner_row_actions::render_open_menu(frame, area, self.anchor.get(), &self.menu, actions);
    }

    /// The rule row, the pinned fold line and the footer under the body.
    fn render_pinned(
        &self,
        frame: &mut Frame,
        ctx: &AppContext,
        pinned: Pinned,
        drawn: &Drawn,
        width: usize,
    ) {
        if pinned.rule.height > 0 {
            let mut spans = Vec::new();
            let mut rule_w = width;
            if let Some(hint) = pinned.hint.as_deref().filter(|h| cells(h) < width) {
                rule_w = width - cells(hint);
                spans.push(Span::styled("\u{2500}".repeat(rule_w), dim()));
                spans.push(Span::styled(hint.to_owned(), dim()));
            } else {
                spans.push(Span::styled("\u{2500}".repeat(rule_w), dim()));
            }
            frame.render_widget(Paragraph::new(Line::from(spans)), pinned.rule);
        }
        if pinned.fold.height > 0 {
            let cursor = pinned.on_fold.then(|| sub_cursor_of(ctx, &drawn.folds));
            if let Some(fold) = fold_line_at(ctx, width, &drawn.totals, cursor) {
                frame.render_widget(Paragraph::new(fold), pinned.fold);
            }
        }
        let footer = super::error_footer(ctx).unwrap_or_else(|| {
            Paragraph::new(footer_line_at(
                ctx,
                width,
                &drawn.rows,
                &drawn.folds,
                drawn.cursor,
            ))
        });
        frame.render_widget(footer, pinned.footer);
    }

    pub fn new() -> Self {
        Self {
            viewport: Cell::new(0),
            width: Cell::new(80),
            menu: RefCell::new(None),
            anchor: Cell::new(None),
        }
    }

    /// The entries of the open menu, `None` when its row no longer resolves or the
    /// cursor left it (a refresh dropped it, I-9): the menu is then dropped.
    fn menu_actions(menu: &ActionMenu, ctx: &AppContext) -> Option<Vec<RowAction>> {
        let rows = stop_rows(ctx);
        let row = cursor_pos(ctx, &rows).and_then(|at| rows.get(at));
        Self::menu_actions_on(menu, ctx, row)
    }

    /// [`Self::menu_actions`] with the `row` under the cursor.
    fn menu_actions_on(
        menu: &ActionMenu,
        ctx: &AppContext,
        row: Option<&InboxRow>,
    ) -> Option<Vec<RowAction>> {
        let row = row?;
        if row.alias != menu.alias || row.src.key != menu.key {
            return None;
        }
        let expanded = ctx.inbox_view.expanded.contains(&row.key());
        Some(owner_row_actions::row_actions(
            ctx,
            Host::Inbox,
            &row.alias,
            &row.src,
            None,
            expanded,
        ))
    }

    /// Enter on a group or debug row: open its action menu.
    fn open_menu(&mut self, ctx: &mut AppContext, row: &InboxRow) {
        let expanded = ctx.inbox_view.expanded.contains(&row.key());
        let actions =
            owner_row_actions::row_actions(ctx, Host::Inbox, &row.alias, &row.src, None, expanded);
        *self.menu.get_mut() = ActionMenu::open(&row.alias, row.src.key.clone(), &actions);
        ctx.needs_redraw = true;
    }

    /// `Right` / `l` expand and `Left` / `h` collapse the row under the cursor (a
    /// collapse from a check or `file PATH` line puts the cursor back on the row,
    /// as Space does); on the fold line they step between the folds (I-3, I-4).
    fn expand_key(&self, ctx: &mut AppContext, expand: bool) {
        let rows = stop_rows(ctx);
        let Some(at) = cursor_pos(ctx, &rows) else {
            return;
        };
        let Some(row) = rows.get(at) else {
            self.fold_step(ctx, expand);
            return;
        };
        let key = row.key();
        let open = ctx.inbox_view.expanded.contains(&key);
        if open != expand {
            ctx.inbox_view.set_sub_stop(None);
            if expand {
                ctx.inbox_view.expanded.insert(key);
            } else {
                ctx.inbox_view.expanded.remove(&key);
            }
            self.follow(ctx, &rows, at);
        }
        ctx.needs_redraw = true;
    }

    /// Scroll so the row at stop `at` (with its expansion) is in view; the fold
    /// line is pinned and never scrolls.
    fn follow(&self, ctx: &mut AppContext, rows: &[InboxRow], at: usize) {
        if at >= rows.len() {
            return;
        }
        let plan = full_plan(ctx, rows, self.width.get());
        let height = self.viewport.get().max(1);
        let offset = scroll_for(ctx.inbox_view.offset, &plan, at, height);
        ctx.inbox_view.offset =
            scroll_to_item(offset, ctx, &plan, rows, at, self.width.get(), height);
    }

    /// Move the cursor to stop `to` (clamped) and keep it in view.
    fn move_to(&self, ctx: &mut AppContext, rows: &[InboxRow], to: usize) {
        set_cursor(ctx, rows, to);
        let at = ctx.inbox_view.cursor_index;
        self.follow(ctx, rows, at);
    }

    /// `1`-`4` and `a` (D-03): the same key again returns to the default lanes.
    /// The cursor keeps its identity when its row is still listed, else falls to
    /// the neighbor that took its index.
    fn filter_key(&self, ctx: &mut AppContext, key: char) {
        let Some(pressed) = LaneFilter::of_key(key) else {
            return;
        };
        ctx.inbox_view.filter = if ctx.inbox_view.filter == pressed {
            LaneFilter::Default
        } else {
            pressed
        };
        reanchor(ctx);
        ctx.inbox_view.offset = 0;
        ctx.needs_redraw = true;
    }

    /// `j`/`k` (39-02, D-04; quick 261118-u4e, I-1): walk the drawn check lines and
    /// `file PATH` lines of an expanded cursor row first, then the rows. Leaving a
    /// row backward onto an expanded row lands on that row's last sub-stop.
    fn step_items(&self, ctx: &mut AppContext, forward: bool) {
        let rows = stop_rows(ctx);
        let Some(at) = cursor_pos(ctx, &rows) else {
            return;
        };
        if let Some(row) = rows
            .get(at)
            .filter(|row| ctx.inbox_view.expanded.contains(&row.key()))
        {
            // No key yet: the first stop is implicit, so make it the real cursor
            // before a sub-stop hangs off it.
            if ctx.inbox_view.cursor.is_none() {
                set_cursor(ctx, &rows, at);
            }
            let stops = owner_block::inbox_sub_stops(&row.src);
            let current = ctx.inbox_view.sub_stop();
            match owner_block::sub_step(&stops, current.as_ref(), forward) {
                owner_block::SubStep::Stop(stop) => {
                    ctx.inbox_view.set_sub_stop(Some(stop));
                    self.follow(ctx, &rows, at);
                    ctx.needs_redraw = true;
                    return;
                }
                owner_block::SubStep::Parent => {
                    ctx.inbox_view.set_sub_stop(None);
                    self.follow(ctx, &rows, at);
                    ctx.needs_redraw = true;
                    return;
                }
                owner_block::SubStep::Leave => {
                    // Nothing below the last stop: the press is a no-op, so the
                    // sub-stop stays selected (the Detail host's `PastLast` rule).
                    let count = rows.len() + usize::from(!fleet_folds(ctx).is_empty());
                    if forward && at + 1 >= count {
                        return;
                    }
                }
            }
        }
        self.step(ctx, if forward { 1 } else { -1 });
        if !forward {
            let rows = stop_rows(ctx);
            let now = cursor_pos(ctx, &rows);
            if let Some(row) = now
                .filter(|now| *now != at)
                .and_then(|now| rows.get(now))
                .filter(|row| ctx.inbox_view.expanded.contains(&row.key()))
            {
                let last = owner_block::inbox_sub_stops(&row.src).pop();
                ctx.inbox_view.set_sub_stop(last);
                if let Some(now) = now {
                    self.follow(ctx, &rows, now);
                }
            }
        }
    }

    fn step(&self, ctx: &mut AppContext, by: isize) {
        let rows = stop_rows(ctx);
        let Some(at) = cursor_pos(ctx, &rows) else {
            return;
        };
        let to = at.saturating_add_signed(by);
        self.move_to(ctx, &rows, to);
        ctx.needs_redraw = true;
    }

    /// The group row under the cursor, `Ok(None)` when the cursor is on the fold
    /// line, `Err(())` when there is no stop (the key is then ignored).
    fn selected(ctx: &AppContext) -> Result<Option<InboxRow>, ()> {
        let rows = stop_rows(ctx);
        match cursor_pos(ctx, &rows) {
            None => Err(()),
            Some(at) => Ok(rows.get(at).cloned()),
        }
    }

    fn say(ctx: &mut AppContext, message: String) {
        ctx.status_message = Some((message, std::time::Instant::now()));
        ctx.needs_redraw = true;
    }

    /// `Enter` (quick 261118-u4e, I-2, I-3): on a check line of the cursor row,
    /// open that file in the read-only viewer at the check; on a `file PATH` line,
    /// open that file at the group's place (its first listed check, else the phase
    /// heading, else the top); on a group or debug row it opens the action menu
    /// (quick 261119-f5b) and on the fold line it is
    /// [`toggle_key`](Self::toggle_key). A stop that a refresh made vanish falls
    /// back to the row's file (`o`). Opens the in-app viewer only, never an editor
    /// (T-37-16).
    fn enter_key(&mut self, ctx: &mut AppContext) -> ScreenAction {
        let rows = stop_rows(ctx);
        let row = cursor_pos(ctx, &rows).and_then(|at| rows.get(at));
        let (Some(row), Some(stop)) = (row, ctx.inbox_view.sub_stop()) else {
            // A group or debug row opens its action menu; the fold line toggles.
            match row.cloned() {
                Some(row) => self.open_menu(ctx, &row),
                None => self.toggle_key(ctx),
            }
            return ScreenAction::None;
        };
        let digest = ctx.owner_digest(&row.alias);
        let result = match stop {
            SubStop::Item(id) => match owner_block::item_source(digest, &row.src, &id) {
                Some((group, item)) => {
                    let file = owner_actions::item_open_file(&group, &item);
                    owner_actions::open_at(ctx, &row.alias, file, Some(&group), Some(&item))
                }
                None => owner_actions::open_target(ctx, &row.alias, &row.src.files),
            },
            SubStop::File(path) => {
                let group = owner_block::file_source(digest, &row.src, &path);
                owner_actions::open_at(ctx, &row.alias, &path, group.as_ref(), None)
            }
        };
        match result {
            Ok(job) => {
                ctx.needs_redraw = true;
                job(ctx)
            }
            Err(message) => {
                Self::say(ctx, message);
                ScreenAction::None
            }
        }
    }

    /// `Space` (D-06): toggle the group row's expansion; on the fold line, where
    /// `Enter` does the same, open or close the fold under the sub-cursor (Triage is
    /// refused). It never launches anything and never moves the cursor; an opened
    /// fold is scrolled to.
    fn toggle_key(&self, ctx: &mut AppContext) {
        let rows = stop_rows(ctx);
        let Some(at) = cursor_pos(ctx, &rows) else {
            return;
        };
        if let Some(row) = rows.get(at) {
            let key = row.key();
            ctx.inbox_view.set_sub_stop(None);
            if !ctx.inbox_view.expanded.remove(&key) {
                ctx.inbox_view.expanded.insert(key);
            }
            self.follow(ctx, &rows, at);
        } else {
            match sub_cursor(ctx) {
                Some(Fold::Todos) => Self::say(
                    ctx,
                    "Todos are only counted here: see gsd-meta-manager inbox --include todos"
                        .to_owned(),
                ),
                Some(fold) => {
                    let was_open = ctx.inbox_view.open_folds.remove(&fold);
                    if !was_open {
                        ctx.inbox_view.open_folds.insert(fold);
                        self.show_fold(ctx, fold);
                    }
                }
                None => {}
            }
        }
        ctx.needs_redraw = true;
    }

    /// Scroll to the first row of the open `fold`, with the heading above it. The
    /// cursor stays on the pinned fold line, so nothing else brings the rows in view.
    fn show_fold(&self, ctx: &mut AppContext, fold: Fold) {
        let rows = stop_rows(ctx);
        let plan = full_plan(ctx, &rows, self.width.get());
        let first = plan
            .iter()
            .position(|item| matches!(item, BodyItem::Row(at) if rows[*at].fold == Some(fold)));
        if let Some(line) = first {
            let headed = line > 0 && matches!(plan[line - 1], BodyItem::Sub(_));
            let last_page = plan.len().saturating_sub(self.viewport.get().max(1));
            ctx.inbox_view.offset = (line - usize::from(headed)).min(last_page);
        }
    }

    /// `Left` / `Right` on the fold line: move the sub-cursor between the
    /// folds; on a group row they are swallowed.
    fn fold_step(&self, ctx: &mut AppContext, forward: bool) {
        let rows = stop_rows(ctx);
        let Some(at) = cursor_pos(ctx, &rows) else {
            return;
        };
        if at < rows.len() {
            return;
        }
        let folds = fleet_folds(ctx);
        let here = sub_cursor(ctx).and_then(|fold| folds.iter().position(|f| *f == fold));
        let to = match (here, forward) {
            (Some(i), true) => (i + 1).min(folds.len().saturating_sub(1)),
            (Some(i), false) => i.saturating_sub(1),
            (None, _) => 0,
        };
        ctx.inbox_view.fold_cursor = folds.get(to).copied();
        ctx.needs_redraw = true;
    }

    /// `o` (D-08): the group's source file in the read-only viewer. No stop, no
    /// message; the fold line says what to select.
    fn open_key(&self, ctx: &mut AppContext) -> ScreenAction {
        let row = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => {
                Self::say(ctx, "Select a group row to open its file".to_owned());
                return ScreenAction::None;
            }
            Ok(Some(row)) => row,
        };
        match owner_actions::open_target(ctx, &row.alias, &row.src.files) {
            Ok(job) => {
                ctx.needs_redraw = true;
                job(ctx)
            }
            Err(message) => {
                Self::say(ctx, message);
                ScreenAction::None
            }
        }
    }

    /// `A` (D-14, D-16): the confirm popup for the group's file, or the status
    /// line that says why not. Nothing is written until Yes.
    fn ack_key(&self, ctx: &mut AppContext) -> ScreenAction {
        let row = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => {
                Self::say(ctx, "Select a group row to acknowledge it".to_owned());
                return ScreenAction::None;
            }
            Ok(Some(row)) => row,
        };
        // A same-phase merged row stands for several files (D-08): acknowledging
        // is file-level, so it never picks one for the owner (T-38-09).
        if row.src.parts.len() > 1 {
            Self::say(ctx, owner_actions::merged_ack_refusal(row.src.parts.len()));
            return ScreenAction::None;
        }
        // A BLOCKED aggregate has no single group: its row's own group stands in
        // and the request path refuses it by lane.
        let group = owner_row_actions::row_group(ctx, &row.alias, &row.src);
        match owner_actions::ack_open(ctx, &row.alias, &group, AckHost::Inbox) {
            Ok(job) => {
                ctx.needs_redraw = true;
                job(ctx)
            }
            Err(message) => {
                Self::say(ctx, message);
                ScreenAction::None
            }
        }
    }

    /// `x` (39, D-05): the settle chooser for the selected row, or the status line
    /// that says why not. Nothing starts until Yes in the popup. Merged rows are
    /// accepted (D-03): the phase target names every file's checks.
    fn settle_key(&self, ctx: &mut AppContext) -> ScreenAction {
        let row = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => {
                Self::say(ctx, owner_row_actions::SETTLE_FOLD_LINE_REFUSAL.to_owned());
                return ScreenAction::None;
            }
            Ok(Some(row)) => row,
        };
        match row.fold {
            Some(Fold::OldDebt) => {
                Self::say(
                    ctx,
                    "Cannot settle old debt: an archived phase is not reachable by /gsd-verify-work"
                        .to_owned(),
                );
                return ScreenAction::None;
            }
            Some(Fold::Acknowledged) => {
                Self::say(ctx, owner_settle::ACKNOWLEDGED_REFUSAL.to_owned());
                return ScreenAction::None;
            }
            _ => {}
        }
        // A row whose settle is still running offers to stop waiting (quick
        // 261125-khh, D-04): a default-No confirm, the entry the model lists.
        if let Some(words) = owner_row_actions::pending_settle(ctx, &row.alias, &row.src)
            .map(|entry| entry.words.clone())
        {
            ctx.needs_redraw = true;
            return ScreenAction::Push(Box::new(SettleStopScreen::new(
                AckHost::Inbox,
                row.alias.clone(),
                row.src.clone(),
                words,
            )));
        }
        // D-04: on an item line `x` settles that one check; on the row, the phase.
        let item = ctx.inbox_view.item_cursor.as_deref();
        match owner_settle::settle_open(ctx, &row.alias, &row.src.key, item, AckHost::Inbox) {
            Ok(job) => {
                ctx.needs_redraw = true;
                job(ctx)
            }
            Err(message) => {
                Self::say(ctx, message);
                ScreenAction::None
            }
        }
    }

    /// The 37 copy path (D-09): the checklist of the groups behind `row`, looked up
    /// by identity as the key is pressed; a BLOCKED aggregate covers every group of
    /// its (workstream, phase).
    fn copy_groups(ctx: &mut AppContext, row: &InboxRow) -> Result<ScreenAction, String> {
        let mut groups = ctx
            .owner_digest(&row.alias)
            .map(|digest| owner_block::groups_for_copy(digest, &row.src.key))
            .unwrap_or_default();
        if groups.is_empty() {
            groups.push(row.src.group.clone());
        }
        let convention = ctx
            .owner_digest(&row.alias)
            .map(|digest| digest.phase_convention)
            .unwrap_or_default();
        owner_actions::copy_text(&row.alias, convention, &groups)
            .map(|(text, lines)| owner_actions::copy(ctx, text, lines))
    }

    /// `y` (D-09): copy the selected group's checklist, exactly the lines
    /// `gsd-meta-manager inbox` prints for it. On the fold line Old debt copies its
    /// checklist and the other folds say why not; an empty inbox ignores the key.
    fn copy_key(&self, ctx: &mut AppContext) -> ScreenAction {
        let outcome = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => owner_actions::fold_copy(ctx, sub_cursor(ctx), None),
            Ok(Some(row))
                if matches!(row.fold, None | Some(Fold::Stale))
                    && row.src.group.lane != Lane::Blocked =>
            {
                // The entry is looked up by identity as the key is pressed and
                // copies the lines `inbox ALIAS` prints for it (38, D-08).
                let fold_days = ctx.config.preferences.owner_fold_days();
                let found = ctx.owner_digest(&row.alias).map(|digest| {
                    (
                        digest.phase_convention,
                        owner_block::entry_for(digest, &row.src.key, fold_days),
                    )
                });
                match found {
                    Some((convention, Some(entry))) => {
                        owner_actions::copy_entry_text(&row.alias, convention, &entry)
                            .map(|(text, lines)| owner_actions::copy(ctx, text, lines))
                    }
                    _ => Self::copy_groups(ctx, &row),
                }
            }
            Ok(Some(row)) => Self::copy_groups(ctx, &row),
        };
        ctx.needs_redraw = true;
        match outcome {
            Ok(action) => action,
            Err(message) => {
                Self::say(ctx, message);
                ScreenAction::None
            }
        }
    }

    /// `g` (D-07): the project's detail view on the Phases tab with the Owner
    /// block on the same group. The inbox pushes the screen itself: the App's
    /// project-open helper refuses once more than the dashboard is on the stack.
    /// The dashboard table is re-selected to the project when it is listed there,
    /// so the dashboard below shows the same project when the owner comes back
    /// all the way (RESEARCH Pitfall 6).
    fn goto_key(&self, ctx: &mut AppContext) -> ScreenAction {
        let row = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => {
                Self::say(ctx, "Select a group row to open its project".to_owned());
                return ScreenAction::None;
            }
            Ok(Some(row)) => row,
        };
        if let Some(index) = ctx.filtered_aliases.iter().position(|a| *a == row.alias) {
            ctx.table_state.select(Some(index));
        }
        ctx.needs_redraw = true;
        // A merged row opens the Owner block on its first file's group (D-08).
        let key = row
            .src
            .parts
            .first()
            .map_or_else(|| row.src.key.clone(), GroupKey::of);
        ScreenAction::Push(Box::new(super::detail::DetailScreen::opened_on_owner(
            row.alias.clone(),
            &key,
            ctx,
        )))
    }

    /// `v` (D-11, D-12): run the selected group's command through `launch`. No
    /// stop, no message, no action; on the fold line the status says what to do.
    pub(crate) fn run_key(
        &self,
        ctx: &mut AppContext,
        launch: &mut dyn FnMut(&owner_actions::RunPlan) -> String,
    ) -> ScreenAction {
        let row = match Self::selected(ctx) {
            Err(()) => return ScreenAction::None,
            Ok(None) => {
                Self::say(ctx, "Select a group row to run its command".to_owned());
                return ScreenAction::None;
            }
            Ok(Some(row)) => row,
        };
        // The group is looked up by its identity as the key is pressed; a BLOCKED
        // aggregate has no single group, so its row's own group stands in and the
        // run path refuses it by lane.
        let group = owner_row_actions::row_group(ctx, &row.alias, &row.src);
        let message = owner_actions::run_group(ctx, &row.alias, &group, launch);
        Self::say(ctx, message);
        ScreenAction::None
    }
}

impl Default for InboxScreen {
    fn default() -> Self {
        Self::new()
    }
}

crate::ui::screens::adjudicate_screen!(
    InboxScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Draws every registered alias (`shown`), each group's phase name, session \
     name, file-status phrase, workstream name and tally from the owner digests \
     read out of `.planning/` (`row_cells`, which escapes them through `shown`), \
     the header numbers, and the status line (`shown`, because it composes \
     authored copy with a project's phase token or workstream in one string) \
     or, in its place, `ctx.error_message` (`super::error_footer`), \
     and, since quick 261119-f5b, the Enter action menu over a row (its entries \
     carry the run command, the source file's name, the alias and the reason an \
     action is blocked, all through `shown()`). \
     Fixture states: the inbox over a hostile digest, with a status message, \
     with an error, and with the action menu open over a hostile row.",
);

impl Screen for InboxScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        // An open action menu owns every key (quick 261119-f5b): a letter or Enter
        // closes it and is handled below as if typed, so a menu entry runs the exact
        // hotkey path; Esc and `q` only close it. A menu whose row vanished is
        // dropped and the key acts normally.
        if let Some(mut menu) = self.menu.get_mut().take() {
            if let Some(actions) = Self::menu_actions(&menu, ctx) {
                ctx.needs_redraw = true;
                return match menu.key(&actions, code, modifiers) {
                    MenuKey::Stay => {
                        *self.menu.get_mut() = Some(menu);
                        ScreenAction::None
                    }
                    MenuKey::Close => ScreenAction::None,
                    MenuKey::Run(key) => self.handle_key(key, KeyModifiers::NONE, ctx),
                };
            }
        }
        // The side-effecting letters act only unchorded (WR-01): Ctrl-V is the
        // paste reflex and arrives as `Char('v')` with CONTROL.
        let plain = owner_actions::is_plain_action_key(modifiers);
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            KeyCode::Char('?') => {
                ctx.needs_redraw = true;
                ScreenAction::Push(Box::new(super::help::HelpScreen::at_section(
                    "Owner Inbox",
                    ctx.experimental,
                    u16::try_from(self.width.get()).unwrap_or(u16::MAX),
                )))
            }
            KeyCode::Char('v') if plain => {
                owner_actions::run_in_background(ctx, |ctx, launch| self.run_key(ctx, launch))
            }
            KeyCode::Char('o') if plain => self.open_key(ctx),
            KeyCode::Char('A') if plain => self.ack_key(ctx),
            KeyCode::Char('y') if plain => self.copy_key(ctx),
            KeyCode::Char('x') if plain => self.settle_key(ctx),
            KeyCode::Char('g') if plain => self.goto_key(ctx),
            // Enter opens the row's action menu, or the file on a check line, or
            // toggles the fold; Space always toggles, so a check line can still
            // collapse its group (I-3).
            KeyCode::Enter => self.enter_key(ctx),
            KeyCode::Char(' ') => {
                self.toggle_key(ctx);
                ScreenAction::None
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.expand_key(ctx, false);
                ScreenAction::None
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.expand_key(ctx, true);
                ScreenAction::None
            }
            KeyCode::Char(key) if LaneFilter::of_key(key).is_some() => {
                self.filter_key(ctx, key);
                ScreenAction::None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.step_items(ctx, true);
                ScreenAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.step_items(ctx, false);
                ScreenAction::None
            }
            KeyCode::Home => {
                self.step(ctx, isize::MIN / 2);
                ScreenAction::None
            }
            KeyCode::End => {
                self.step(ctx, isize::MAX / 2);
                ScreenAction::None
            }
            KeyCode::PageDown => {
                let page =
                    isize::try_from(self.viewport.get().saturating_sub(1).max(1)).unwrap_or(1);
                self.step(ctx, page);
                ScreenAction::None
            }
            KeyCode::PageUp => {
                let page =
                    isize::try_from(self.viewport.get().saturating_sub(1).max(1)).unwrap_or(1);
                self.step(ctx, -page);
                ScreenAction::None
            }
            // Everything else is swallowed: no key reaches the dashboard below.
            _ => ScreenAction::None,
        }
    }

    fn spot(&self, ctx: &AppContext) -> Option<String> {
        let rows = stop_rows(ctx);
        let stop = cursor_pos(ctx, &rows).map(|at| match rows.get(at) {
            Some(row) => format!("{:?} {:?}", row.key(), ctx.inbox_view.sub_stop()),
            None => format!("{:?}", sub_cursor(ctx)),
        });
        let menu = self.menu.borrow().is_some();
        Some(format!("{:?} {stop:?} {menu}", ctx.inbox_view.filter))
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        self.width.set(width);
        self.anchor.set(None);
        let totals = fold_totals(ctx);
        let folds = totals.folds();
        let spacer = u16::from(area.height >= 7);
        // The spacer goes first on a short screen, then the fold line (UI-SPEC).
        let fold_height = u16::from(area.height >= 6 && !folds.is_empty());
        let [header, _, body, rule, fold, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(spacer),
            Constraint::Min(0),
            Constraint::Length(u16::from(area.height >= 3)),
            Constraint::Length(fold_height),
            Constraint::Length(super::footer_rows(ctx, area)),
        ])
        .areas(area);
        frame.render_widget(
            Paragraph::new(header_line(ctx, width, ctx.inbox_view.filter.token())),
            header,
        );

        let halves = inbox_halves(ctx);
        // The grid counts every current row, also one the lane filter hides.
        let mut every: Vec<Cells> = halves
            .0
            .iter()
            .filter_map(|row| cells_of(ctx, row))
            .collect();
        let rows = stop_rows_of(ctx, halves, &folds);
        let drawn = Drawn {
            cursor: cursor_pos_of(ctx, &rows, !folds.is_empty()),
            totals,
            folds,
            rows,
        };
        let (rows, cursor) = (&drawn.rows, drawn.cursor);
        let on_fold = cursor.is_some_and(|at| at >= rows.len());
        let ghosts = ghost_rows(ctx);
        if rows.is_empty() && ghosts.is_empty() {
            self.viewport.set(usize::from(body.height));
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    fit_cells(&empty_copy(ctx), width),
                    dim(),
                ))),
                body,
            );
            let pinned = Pinned {
                rule,
                fold,
                footer,
                on_fold,
                hint: None,
            };
            self.render_pinned(frame, ctx, pinned, &drawn, width);
            self.render_menu(frame, area, ctx, &drawn);
            return;
        }
        every.extend(
            rows.iter()
                .filter(|row| row.fold.is_some())
                .filter_map(|row| cells_of(ctx, row)),
        );
        // The grid ignores lingering rows so nothing reflows when one goes; with no
        // other row to size it they size it themselves.
        if every.is_empty() {
            every.extend(ghosts.iter().filter_map(|ghost| cells_of(ctx, &ghost.row)));
        }
        every.shrink_to_fit();
        let grid = grid_for_inbox(&every, width);
        let plan = full_plan_with(ctx, rows, &ghosts, width);
        let height = usize::from(body.height);
        self.viewport.set(height);
        let offset = match cursor.filter(|at| *at < rows.len()) {
            Some(at) => {
                let offset = scroll_for(ctx.inbox_view.offset, &plan, at, height);
                scroll_to_item(offset, ctx, &plan, rows, at, width, height)
            }
            None => ctx
                .inbox_view
                .offset
                .min(plan.len().saturating_sub(height.max(1))),
        };
        let mut lines: Vec<Line<'static>> = Vec::with_capacity(height);
        for (line_index, item) in plan.iter().enumerate().skip(offset).take(height) {
            if let (BodyItem::Row(index), Some(at)) = (item, cursor) {
                if *index == at {
                    self.anchor.set(Some(Rect {
                        y: body.y + u16::try_from(line_index - offset).unwrap_or(0),
                        height: 1,
                        ..body
                    }));
                }
            }
            lines.push(match item {
                BodyItem::Title(section) => {
                    title_line(*section, (line_index == 0).then_some(&grid), width)
                }
                BodyItem::Sub(label) => owner_block::dim_line(2, label, width),
                BodyItem::Extra(line) => line.clone(),
                BodyItem::Ghost(index) => ghost_line(ctx, &ghosts[*index], &grid, width),
                BodyItem::Row(index) => {
                    let row = &rows[*index];
                    match cells_of(ctx, row) {
                        Some(mut c) => {
                            let expanded = ctx.inbox_view.expanded.contains(&row.key());
                            // D-04: a selected item takes the cursor from its row.
                            let on_row =
                                cursor == Some(*index) && ctx.inbox_view.sub_stop().is_none();
                            let pending = ctx.settle_pending.for_row(&row.alias, &row.src);
                            if pending.is_some() {
                                clear_phrase_cells(&mut c);
                            }
                            let mut line = row_line(&c, &grid, width, on_row, expanded);
                            if let Some(entry) = pending {
                                line = settle_pending::badged_row(
                                    line,
                                    grid.checks_x() + grid.checks_w + 2,
                                    entry,
                                    std::time::Instant::now(),
                                    width,
                                );
                                if on_row {
                                    for span in &mut line.spans {
                                        span.style = span.style.patch(owner_block::cursor_style());
                                    }
                                }
                            }
                            if row.fold == Some(Fold::Acknowledged) {
                                for span in &mut line.spans {
                                    span.style = span.style.add_modifier(Modifier::DIM);
                                }
                            }
                            line
                        }
                        None => Line::from(""),
                    }
                }
            });
        }
        frame.render_widget(Paragraph::new(lines), body);
        let hint = (height > 0 && plan.len() > height).then(|| {
            format!(
                " {}-{} of {}",
                offset + 1,
                (offset + height).min(plan.len()),
                plan.len()
            )
        });
        let pinned = Pinned {
            rule,
            fold,
            footer,
            on_fold,
            hint,
        };
        self.render_pinned(frame, ctx, pinned, &drawn, width);
        self.render_menu(frame, area, ctx, &drawn);
    }

    fn shows_error(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "inbox"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiplexer::{
        Detected, Detection, EnvSnapshot, ExecArgv, LaunchPlan, MultiplexerBackend, MuxError,
    };
    use crate::state_reader::owner_items::{
        Category, GroupCounts, Kind, OwnerDigest, OwnerGroup, OwnerItem, RunCommand, RunVerb, Scope,
    };
    use crate::ui::screens::normal::NormalScreen;
    use crate::ui::screens::tests::{ctx_with_aliases, owe, said};
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
    use ratatui::Terminal;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    fn item(name: &str) -> OwnerItem {
        OwnerItem {
            id: name.to_owned(),
            test: None,
            name: name.to_owned(),
            expected: None,
            result: "pending".to_owned(),
            category: Category::HumanUat,
            reason: None,
            blocked_by: None,
            gaps: Vec::new(),
            why_human: None,
        }
    }

    struct G {
        lane: Lane,
        kind: Kind,
        phase: &'static str,
        name: &'static str,
        checks: usize,
        closes: bool,
        age: Option<i64>,
        stale: bool,
    }

    fn group(g: G) -> OwnerGroup {
        let run = match (g.lane, g.kind) {
            (Lane::Test, _) => Some(RunCommand {
                verb: RunVerb::VerifyWork,
                phase: Some(g.phase.to_owned()),
                workstream: None,
                role: None,
            }),
            (Lane::Fix, Kind::Verification) => Some(RunCommand {
                verb: RunVerb::PlanPhaseGaps,
                phase: Some(g.phase.to_owned()),
                workstream: None,
                role: None,
            }),
            (_, Kind::Debug) => Some(RunCommand {
                verb: RunVerb::Debug,
                phase: None,
                workstream: None,
                role: None,
            }),
            (_, Kind::Handoff) => Some(RunCommand {
                verb: RunVerb::ResumeWork,
                phase: None,
                workstream: None,
                role: None,
            }),
            _ => None,
        };
        OwnerGroup {
            lane: g.lane,
            kind: g.kind,
            scope: Scope::Current,
            workstream: None,
            phase: g.phase.to_owned(),
            phase_name: g.name.to_owned(),
            file: format!("phases/{0}/{0}-UAT.md", g.phase),
            file_status: "partial".to_owned(),
            closes_phase: g.closes,
            bookkeeping_only: false,
            acknowledged: false,
            age_days: g.age,
            stale: g.stale,
            command: run.as_ref().map(ToString::to_string),
            run,
            supersedes: Vec::new(),
            counts: GroupCounts {
                checks: g.checks,
                ..GroupCounts::default()
            },
            items: (0..g.checks).map(|i| item(&format!("check {i}"))).collect(),
        }
    }

    fn digest(groups: Vec<OwnerGroup>) -> OwnerDigest {
        let count = |lane: Lane| {
            groups
                .iter()
                .filter(|g| g.lane == lane)
                .map(|g| g.items.len().max(1))
                .sum::<usize>()
        };
        OwnerDigest {
            test: count(Lane::Test),
            decide: groups.iter().filter(|g| g.lane == Lane::Decide).count(),
            fix_phases: groups.iter().filter(|g| g.lane == Lane::Fix).count(),
            blocked: count(Lane::Blocked),
            groups,
            ..OwnerDigest::default()
        }
    }

    fn test_group(
        phase: &'static str,
        name: &'static str,
        checks: usize,
        closes: bool,
        age: i64,
        stale: bool,
    ) -> OwnerGroup {
        group(G {
            lane: Lane::Test,
            kind: Kind::Uat,
            phase,
            name,
            checks,
            closes,
            age: Some(age),
            stale,
        })
    }

    /// The fleet with a milestone version on every project, as a real one has:
    /// `A` refuses a project without (the footer then does not list it).
    fn inbox_fleet_ctx_with_milestones() -> AppContext {
        let mut ctx = inbox_fleet_ctx();
        let aliases: Vec<String> = ctx.project_states.keys().cloned().collect();
        for alias in aliases {
            fixture::known_milestone(&mut ctx, &alias);
        }
        ctx
    }

    /// The UI-SPEC "Fixture fleet": nine synthetic projects.
    pub(crate) fn inbox_fleet_ctx() -> AppContext {
        let aliases = [
            "alder-api",
            "birch-cli",
            "cedar-web",
            "dune-app",
            "elm-shop",
            "fir-sync",
            "holly-pics",
            "iris-gate",
            "lime-bug",
        ];
        let mut ctx = ctx_with_aliases(&aliases);
        // The fleet's oldest rows are 203 and 182 days old: a fold at 365 days keeps
        // them in their lanes, so the 37 snapshots keep their meaning. The fold has
        // its own context, `inbox_triage_ctx`, at the default 90.
        ctx.config
            .preferences
            .extra
            .insert("owner".to_owned(), serde_json::json!({"fold_days": 365}));
        let progress = |ctx: &mut AppContext, alias: &str, done: u32, total: u32| {
            let state = ctx.project_states.get_mut(alias).expect("registered");
            state.completed_phases = done;
            state.total_phases = total;
        };
        progress(&mut ctx, "dune-app", 24, 25);
        progress(&mut ctx, "alder-api", 9, 10);
        progress(&mut ctx, "birch-cli", 13, 18);
        owe(
            &mut ctx,
            "dune-app",
            digest(vec![test_group(
                "24",
                "widget-clock-faces",
                6,
                true,
                2,
                false,
            )]),
        );
        owe(
            &mut ctx,
            "alder-api",
            digest(vec![test_group("10", "cases-replay", 3, true, 10, false)]),
        );
        owe(
            &mut ctx,
            "birch-cli",
            digest(vec![test_group(
                "18",
                "visual-parity-gate",
                3,
                true,
                203,
                true,
            )]),
        );
        let mut cedar_fix = group(G {
            lane: Lane::Fix,
            kind: Kind::Verification,
            phase: "05",
            name: "login-flow",
            checks: 2,
            closes: false,
            age: Some(9),
            stale: false,
        });
        cedar_fix.counts.failed = 2;
        cedar_fix.counts.gaps = 1;
        let mut cedar_decide = group(G {
            lane: Lane::Decide,
            kind: Kind::ContextQuestions,
            phase: "07",
            name: "onboarding-copy",
            checks: 0,
            closes: false,
            age: Some(11),
            stale: false,
        });
        cedar_decide.file = "phases/07/07-CONTEXT.md".to_owned();
        cedar_decide.counts.checks = 1;
        let mut cedar = digest(vec![
            test_group("05", "login-flow", 1, false, 11, false),
            cedar_fix,
            cedar_decide,
        ]);
        cedar.hidden.todos = 7;
        cedar.hidden.todos_oldest_days = Some(96);
        owe(&mut ctx, "cedar-web", cedar);
        let mut elm_fix = group(G {
            lane: Lane::Fix,
            kind: Kind::Verification,
            phase: "16",
            name: "checkout-totals",
            checks: 3,
            closes: false,
            age: Some(18),
            stale: false,
        });
        elm_fix.counts.failed = 3;
        elm_fix.counts.gaps = 2;
        let mut elm = digest(vec![elm_fix]);
        elm.hidden.acknowledged_files = 8;
        owe(&mut ctx, "elm-shop", elm);
        let mut handoff = group(G {
            lane: Lane::Decide,
            kind: Kind::Handoff,
            phase: "",
            name: "release-prep",
            checks: 0,
            closes: false,
            age: Some(182),
            stale: true,
        });
        handoff.file_status = "paused".to_owned();
        handoff.items = vec![OwnerItem {
            result: "human_action".to_owned(),
            ..item("sign the form")
        }];
        owe(&mut ctx, "fir-sync", digest(vec![handoff]));
        let mut holly = OwnerDigest::default();
        holly.archived.test = 3;
        owe(&mut ctx, "holly-pics", holly);
        let mut blocked = group(G {
            lane: Lane::Blocked,
            kind: Kind::Uat,
            phase: "23",
            name: "store-listing",
            checks: 0,
            closes: false,
            age: None,
            stale: false,
        });
        blocked.items = vec![item("a"), item("b"), item("c")];
        owe(&mut ctx, "iris-gate", digest(vec![blocked]));
        let mut debug = group(G {
            lane: Lane::Decide,
            kind: Kind::Debug,
            phase: "",
            name: "tap-no-open-app",
            checks: 0,
            closes: false,
            age: Some(21),
            stale: false,
        });
        debug.file_status = "awaiting_human_verify".to_owned();
        let mut lime = digest(vec![debug]);
        lime.hidden.todos = 4;
        owe(&mut ctx, "lime-bug", lime);
        ctx
    }

    /// A real-shaped synthetic fleet: one long alias, many workstream rows with
    /// long names, decimal phases and long titles. No real project text.
    pub(crate) fn realistic_fleet_ctx() -> AppContext {
        let aliases = [
            "alpha-lab",
            "beta-platform-research-lab",
            "gamma-app",
            "delta-svc",
            "epsilon-ui",
        ];
        let mut ctx = ctx_with_aliases(&aliases);
        for (i, alias) in aliases.iter().enumerate() {
            let mut groups = Vec::new();
            for n in 0..6 {
                let mut g = test_group(
                    "42",
                    "long-descriptive-phase-title-number-one",
                    3,
                    true,
                    4,
                    false,
                );
                g.workstream = Some(format!("v0.{} P4{}", 10 + i, n));
                if n % 3 == 2 {
                    g.phase = "42.1".to_owned();
                    g.file = "phases/42.1/42.1-UAT.md".to_owned();
                }
                g.file = format!("{}-{n}", g.file);
                groups.push(g);
            }
            if i == 1 {
                let mut fix = group(G {
                    lane: Lane::Fix,
                    kind: Kind::Verification,
                    phase: "7",
                    name: "another-rather-long-fix-title",
                    checks: 2,
                    closes: false,
                    age: Some(9),
                    stale: false,
                });
                fix.counts.failed = 2;
                groups.push(fix);
            }
            owe(&mut ctx, alias, digest(groups));
        }
        ctx
    }

    /// Phase numbers of every workstream row stay readable at 100 and 80 columns.
    #[test]
    fn phase_identity_survives_on_a_realistic_fleet() {
        let ctx = realistic_fleet_ctx();
        for (w, h) in [(100u16, 30u16), (80, 24)] {
            let text = render_inbox_text(&ctx, w, h);
            let rule = text
                .iter()
                .position(|l| l.starts_with('\u{2500}'))
                .expect("rule");
            let rows = group_rows(&text);
            assert!(rows.len() >= 6, "{w}: {}", text.join("\n"));
            for y in rows {
                let l = &text[y];
                assert!(y < rule);
                assert!(
                    l.contains(" ph 42") || l.contains(" ph 7"),
                    "{w}x{h} row lost its phase number: {l:?}"
                );
            }
        }
    }

    /// The identities of the rows as `alias phase` in order, for the ordering tests.
    fn order(rows: &[InboxRow]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{} {}", r.alias, r.src.group.phase))
            .collect()
    }

    #[test]
    fn sort_groups_follows_d05() {
        let ctx = inbox_fleet_ctx();
        let mut rows = inbox_rows(&ctx);
        sort_groups(&mut rows);
        assert_eq!(
            order(&rows),
            [
                "dune-app 24",
                "alder-api 10",
                "birch-cli 18",
                "cedar-web 05",
                "fir-sync ",
                "lime-bug ",
                "cedar-web 07",
                "elm-shop 16",
                "cedar-web 05",
                "iris-gate 23",
            ]
        );
        let sections: Vec<Section> = rows.iter().map(|r| r.section).collect();
        assert_eq!(
            sections,
            [
                Section::TestCloses,
                Section::TestCloses,
                Section::TestCloses,
                Section::TestOpen,
                Section::Decide,
                Section::Decide,
                Section::Decide,
                Section::Fix,
                Section::Fix,
                Section::Blocked,
            ]
        );
        // Every permutation sorts to the same sequence (a total order).
        let want = order(&rows);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..200 {
            let mut shuffled = rows.clone();
            for i in (1..shuffled.len()).rev() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                shuffled.swap(i, (seed % (i as u64 + 1)) as usize);
            }
            sort_groups(&mut shuffled);
            assert_eq!(order(&shuffled), want);
        }
    }

    #[test]
    fn sort_groups_breaks_every_tie_the_same_way() {
        let ctx = inbox_fleet_ctx();
        let base = inbox_rows(&ctx)
            .into_iter()
            .find(|r| r.alias == "dune-app")
            .expect("dune-app row");
        // Two rows equal in progress, open phases and age: alias decides, then
        // phase key, then kind and file.
        let mut a = base.clone();
        a.alias = "zeta".to_owned();
        let mut b = base.clone();
        b.alias = "alpha".to_owned();
        let mut c = base.clone();
        c.alias = "alpha".to_owned();
        c.src.group.phase = "9".to_owned();
        let mut d = base.clone();
        d.alias = "alpha".to_owned();
        d.src.group.phase = "10".to_owned();
        let mut e = base.clone();
        e.alias = "alpha".to_owned();
        e.src.group.phase = "10".to_owned();
        e.src.key.file = "a.md".to_owned();
        let mut rows = vec![a, b, c, d, e];
        sort_groups(&mut rows);
        let files: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| {
                (
                    r.alias.clone(),
                    r.src.group.phase.clone(),
                    r.src.key.file.clone(),
                )
            })
            .collect();
        // Alias first; then the numeric phase key (9 before 10 before 24); then
        // the file.
        let want = [
            ("alpha", "9", "phases/24/24-UAT.md"),
            ("alpha", "10", "a.md"),
            ("alpha", "10", "phases/24/24-UAT.md"),
            ("alpha", "24", "phases/24/24-UAT.md"),
            ("zeta", "24", "phases/24/24-UAT.md"),
        ];
        let got: Vec<(&str, &str, &str)> = files
            .iter()
            .map(|(a, p, f)| (a.as_str(), p.as_str(), f.as_str()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn rows_without_an_age_sort_after_rows_with_one() {
        let ctx = inbox_fleet_ctx();
        let base = inbox_rows(&ctx)
            .into_iter()
            .find(|r| r.alias == "lime-bug")
            .expect("a DECIDE row");
        let mut none = base.clone();
        none.alias = "aaa".to_owned();
        none.src.group.age_days = None;
        let mut rows = vec![none, base];
        sort_groups(&mut rows);
        assert_eq!(rows[0].alias, "lime-bug");
        assert_eq!(rows[1].alias, "aaa");
    }

    // --- rendering --------------------------------------------------------

    fn draw(ctx: &AppContext, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("backend");
        let screen = InboxScreen::new();
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(&screen, frame, area, ctx);
            })
            .expect("draw the inbox");
        terminal.backend().buffer().clone()
    }

    /// Every terminal row as plain text, one char per cell.
    pub(crate) fn render_inbox_text(ctx: &AppContext, width: u16, height: u16) -> Vec<String> {
        let buffer = draw(ctx, width, height);
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer.cell((x, y)).expect("cell").symbol().to_owned())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn an_error_replaces_the_footer() {
        crate::ui::screens::tests::assert_error_footer(
            &InboxScreen::new(),
            &mut inbox_fleet_ctx_with_milestones(),
        );
    }

    #[test]
    fn the_inbox_renders_sections_in_order_at_100x30() {
        let ctx = inbox_fleet_ctx_with_milestones();
        let text = render_inbox_text(&ctx, 100, 30);
        let line = |needle: &str| {
            text.iter()
                .position(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("no {needle:?} in:\n{}", text.join("\n")))
        };
        assert!(
            text[0].starts_with(" Owner inbox \u{2500}\u{2500} test 13"),
            "{:?}",
            text[0]
        );
        assert!(text[0].contains("test "), "{:?}", text[0]);
        // At 100 columns the lane keys take their short rung; at 140 the long one.
        assert!(
            text[0].contains("[1]T [2]D [3]F [4]B [a]ll"),
            "{:?}",
            text[0]
        );
        let wide = render_inbox_text(&ctx, 140, 30);
        assert!(wide[0].contains("[1]Test [2]Decide [3]Fix [4]Blocked [a]ll"));
        assert!(wide[0].contains("9 projects"), "{:?}", wide[0]);
        assert!(text[1].trim().is_empty(), "the spacer row");
        let closes = line("TEST \u{2014} closes a phase");
        let open = line("TEST \u{2014} phase stays open");
        let decide = line("DECIDE");
        let fix = line("FIX \u{2014} code needed");
        assert!(closes < open && open < decide && decide < fix);
        assert!(!text.join("\n").contains("BLOCKED"), "BLOCKED is hidden");
        // The first row starts with `>` and carries the marker.
        assert!(
            text[closes + 1].starts_with(">\u{25b8} dune-app"),
            "{:?}",
            text[closes + 1]
        );
        assert!(text[closes + 2].starts_with(" \u{25b8} alder-api"));
        // The footer lists only the keys that work on the row, with `v`'s command
        // while there is room; the lower-priority hints are the first to go.
        assert_eq!(
            text[29].trim_end(),
            "  [Enter]actions  [v]run /gsd-verify-work 24  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [?]help"
        );
        // The first row is Cyan + BOLD, every cell of it.
        let buffer = draw(&ctx, 100, 30);
        let y = (closes + 1) as u16;
        for x in 0..20u16 {
            let cell = buffer.cell((x, y)).unwrap();
            assert_eq!(cell.fg, Color::Cyan, "x={x}");
            assert!(cell.modifier.contains(Modifier::BOLD), "x={x}");
        }
        let other = buffer.cell((4, y + 1)).unwrap();
        assert_ne!(other.fg, Color::Cyan);
    }

    #[test]
    fn the_header_sums_every_registered_project() {
        let ctx = inbox_fleet_ctx();
        let left = header_left(&ctx, true, true);
        assert!(left.contains("9 projects"), "{left}");
        assert!(left.contains("test 13"), "{left}");
        assert!(left.contains("decide 3"), "{left}");
        assert!(left.contains("fix 2 phases"), "{left}");
        assert!(left.contains("blocked 3"), "{left}");
    }

    #[test]
    fn the_inbox_never_panics_at_tiny_sizes() {
        let ctx = inbox_fleet_ctx();
        for (w, h) in [
            (80, 24),
            (79, 24),
            (40, 10),
            (20, 5),
            (1, 1),
            (0, 0),
            (3, 2),
        ] {
            let text = render_inbox_text(&ctx, w, h);
            for row in &text {
                assert!(
                    ratatui::text::Line::from(row.as_str()).width() <= usize::from(w),
                    "{row:?}"
                );
            }
        }
    }

    // --- loading, unreadable and the live cursor (37-04) --------------------

    /// The x of `needle` in terminal row `y` of a rendered buffer.
    fn x_of(text: &[String], y: usize, needle: &str) -> usize {
        let at = text[y]
            .find(needle)
            .unwrap_or_else(|| panic!("no {needle:?} in {:?}", text[y]));
        text[y][..at].chars().count()
    }

    #[test]
    fn a_failed_digest_reads_unreadable_not_loading() {
        let mut ctx = inbox_fleet_ctx();
        // One project is still loading, one will never load.
        ctx.owner_digests.remove("holly-pics");
        ctx.owner_digests.remove("iris-gate");
        ctx.owner_digest_failed.insert("iris-gate".to_owned());
        assert_eq!(digest_state(&ctx, "holly-pics"), DigestState::Loading);
        assert_eq!(digest_state(&ctx, "iris-gate"), DigestState::Unreadable);
        assert_eq!(digest_state(&ctx, "dune-app"), DigestState::Loaded);
        let text = render_inbox_text(&ctx, 160, 30);
        assert!(
            text[0].contains("blocked 0 \u{b7} 1 loading \u{b7} 1 unreadable"),
            "{:?}",
            text[0]
        );
        let buffer = draw(&ctx, 160, 30);
        let x = x_of(&text, 0, "1 loading");
        let y = x_of(&text, 0, "1 unreadable");
        for at in [x, x + 4, y, y + 8] {
            let cell = buffer.cell((at as u16, 0)).expect("cell");
            assert!(cell.modifier.contains(Modifier::DIM), "x={at}");
        }
        // The failed project is not counted as loading, and the numbers stay
        // plain: a project with no digest is never counted as clean.
        assert!(!text[0].contains("2 loading"));
        // The unreadable clause is the first thing a narrow header drops.
        let narrow = render_inbox_text(&ctx, 100, 30);
        assert!(narrow[0].contains("1 loading"), "{:?}", narrow[0]);
        assert!(!narrow[0].contains("unreadable"), "{:?}", narrow[0]);
        let tight = render_inbox_text(&ctx, 90, 30);
        assert!(!tight[0].contains("loading"), "{:?}", tight[0]);
        // A project whose `.planning/` is gone is unreadable without a mark.
        let mut gone = inbox_fleet_ctx();
        gone.project_states.get_mut("dune-app").unwrap().presence =
            crate::state_reader::ProjectPresence::NoPlanning;
        assert_eq!(digest_state(&gone, "dune-app"), DigestState::Unreadable);
        let text = render_inbox_text(&gone, 160, 30);
        assert!(text[0].contains("1 unreadable"), "{:?}", text[0]);
    }

    #[test]
    fn no_project_could_be_read() {
        let mut ctx = ctx_with_aliases(&["alder-api", "birch-cli"]);
        ctx.owner_digest_failed.insert("alder-api".to_owned());
        ctx.owner_digest_failed.insert("birch-cli".to_owned());
        let text = render_inbox_text(&ctx, 100, 30);
        assert!(text[0].contains("2 projects"), "{:?}", text[0]);
        assert!(text[0].contains("2 unreadable"), "{:?}", text[0]);
        assert!(!text[0].contains("loading"), "{:?}", text[0]);
        assert_eq!(text[2].trim(), "No project could be read (2 unreadable)");
        let buffer = draw(&ctx, 100, 30);
        assert!(buffer
            .cell((3, 2))
            .expect("cell")
            .modifier
            .contains(Modifier::DIM));
    }

    #[test]
    fn every_digest_missing_reads_loading() {
        let ctx = ctx_with_aliases(&["alder-api", "birch-cli"]);
        let text = render_inbox_text(&ctx, 100, 30);
        assert!(text[0].starts_with(" Owner inbox \u{2500}\u{2500} loading"));
        assert!(
            !text[0].contains("test "),
            "no numbers while nothing loaded"
        );
        assert_eq!(text[2].trim(), "Loading...");
        // One failed, one still loading: still `Loading...`, the failure is named.
        let mut ctx = ctx;
        ctx.owner_digest_failed.insert("birch-cli".to_owned());
        let text = render_inbox_text(&ctx, 100, 30);
        assert!(text[0].contains("1 unreadable"), "{:?}", text[0]);
        assert_eq!(text[2].trim(), "Loading...");
    }

    /// Select the row of `alias` in `ctx`, as a key press would.
    fn select(ctx: &mut AppContext, alias: &str) {
        let rows = visible_rows(ctx);
        let at = rows
            .iter()
            .position(|r| r.alias == alias)
            .expect("a row for the alias");
        ctx.inbox_view.cursor = Some(InboxStop::Row(rows[at].key()));
        ctx.inbox_view.cursor_index = at;
    }

    /// The alias under the cursor, read through the production `cursor_pos`
    /// (the fold line is `"<fold line>"`, no stop at all is `None`).
    fn cursor_alias(ctx: &AppContext) -> Option<String> {
        let rows = stop_rows(ctx);
        cursor_pos(ctx, &rows).map(|at| {
            rows.get(at)
                .map_or_else(|| "<fold line>".to_owned(), |row| row.alias.clone())
        })
    }

    #[test]
    fn selection_falls_to_the_next_row_then_previous_then_none() {
        let empty = |ctx: &mut AppContext, alias: &str| {
            ctx.owner_digests
                .insert(alias.to_owned(), OwnerDigest::default());
            reanchor(ctx);
        };
        // The middle row vanishes: the next one takes the cursor.
        let mut ctx = inbox_fleet_ctx();
        select(&mut ctx, "alder-api");
        empty(&mut ctx, "alder-api");
        assert_eq!(cursor_alias(&ctx).as_deref(), Some("birch-cli"));
        // It is a real identity now: a later refresh that reorders keeps it.
        assert_eq!(
            ctx.inbox_view.cursor,
            Some(InboxStop::Row(visible_rows(&ctx)[1].key()))
        );
        // The last row vanishes: the previous one.
        let mut ctx = inbox_fleet_ctx();
        let rows = visible_rows(&ctx);
        let last = rows.last().expect("rows");
        ctx.inbox_view.cursor = Some(InboxStop::Row(last.key()));
        ctx.inbox_view.cursor_index = rows.len() - 1;
        let alias = last.alias.clone();
        empty(&mut ctx, &alias);
        let rows = visible_rows(&ctx);
        assert_eq!(
            cursor_alias(&ctx).as_deref(),
            Some(rows.last().expect("rows").alias.as_str())
        );
        // Every row vanishes: no cursor, no stop, no panic.
        let mut ctx = inbox_fleet_ctx();
        select(&mut ctx, "dune-app");
        for alias in ctx.config.projects.keys().cloned().collect::<Vec<_>>() {
            empty(&mut ctx, &alias);
        }
        assert_eq!(ctx.inbox_view.cursor, None);
        assert_eq!(cursor_alias(&ctx), None);
        let text = render_inbox_text(&ctx, 100, 30);
        assert_eq!(text[2].trim(), "No owner work");
    }

    #[test]
    fn a_refresh_for_one_project_keeps_the_cursor_on_its_group() {
        let mut ctx = inbox_fleet_ctx();
        select(&mut ctx, "birch-cli");
        // Project B (alder-api) gets one more check and a new age: its rows
        // change, A's group keeps the cursor, wherever it now sits.
        let mut changed = ctx.owner_digests["alder-api"].clone();
        changed.groups[0].counts.checks = 9;
        changed.groups[0].age_days = Some(400);
        ctx.owner_digests.insert("alder-api".to_owned(), changed);
        reanchor(&mut ctx);
        assert_eq!(cursor_alias(&ctx).as_deref(), Some("birch-cli"));
        // Updates in any order, an empty stop list and a 0x0 area never panic.
        for alias in ["dune-app", "alder-api", "birch-cli", "cedar-web"] {
            ctx.owner_digests
                .insert(alias.to_owned(), OwnerDigest::default());
            reanchor(&mut ctx);
            let _ = render_inbox_text(&ctx, 100, 30);
            let _ = render_inbox_text(&ctx, 0, 0);
        }
        // fir-sync, lime-bug and elm-shop still hold rows; the cursor sits on one.
        assert!(cursor_alias(&ctx).is_some());
    }

    // --- the layout contract (37-04, D-02, D-03, D-04, D-22) --------------------

    fn every_cells(ctx: &AppContext) -> Vec<Cells> {
        inbox_rows(ctx)
            .iter()
            .filter_map(|row| cells_of(ctx, row))
            .collect()
    }

    fn line_text(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// `ctx` with `keys` pressed on a fresh inbox screen.
    fn press(ctx: &mut AppContext, keys: &str) {
        let mut screen = InboxScreen::new();
        for key in keys.chars() {
            screen.handle_key(KeyCode::Char(key), KeyModifiers::NONE, ctx);
        }
    }

    /// The body rows of a render: the group rows, which carry the `>`/space
    /// cursor column and the marker.
    fn group_rows(text: &[String]) -> Vec<usize> {
        let rule = text
            .iter()
            .position(|l| l.starts_with('\u{2500}'))
            .unwrap_or(text.len());
        (0..rule)
            .filter(|&y| text[y].chars().nth(1) == Some('\u{25b8}'))
            .collect()
    }

    #[test]
    fn grid_for_inbox_matches_the_ui_spec_table() {
        let ctx = inbox_fleet_ctx();
        let every = every_cells(&ctx);
        let grid = |w| grid_for_inbox(&every, w);
        // Natural widths: 3 + 9 + 2 + 7 + 2 + 18 + 2 + 9 + 2 + 32 + 2 + 11 = 99.
        let natural = grid(99);
        assert_eq!(
            (natural.alias_w, natural.phase_w, natural.name_w),
            (9, 7, 18)
        );
        assert_eq!((natural.phrase_w, natural.age_w), (32, 11));
        assert_eq!(natural.total(), 99);
        // The Command column (natural 25) shows from 126 up, not before.
        let wide = grid(140);
        assert_eq!(wide.command_w, 25);
        assert_eq!((wide.phrase_w, wide.name_w, wide.age_w), (32, 18, 11));
        assert_eq!(grid(126).command_w, 25);
        assert_eq!(grid(125).command_w, 0, "99 + 2 + 25 = 126 > 125");
        for w in [120, 100] {
            let g = grid(w);
            assert_eq!(g.command_w, 0, "W {w}");
            assert_eq!((g.phrase_w, g.name_w, g.age_w), (32, 18, 11), "W {w}");
        }
        // 80: the phrase gives way first, the name stays whole.
        let g80 = grid(80);
        assert_eq!((g80.phrase_w, g80.name_w, g80.age_w), (13, 18, 11));
        assert_eq!(g80.total(), 80);
        // 79: Age is gone, so the phrase has room again (UI-SPEC: "shrinks as
        // needed"); the plan's "12" at 79 is not what the arithmetic gives.
        let g79 = grid(79);
        assert_eq!((g79.age_w, g79.name_w), (0, 18));
        assert_eq!(g79.phrase_w, 25);
        assert_eq!(g79.total(), 79);
        // Narrower: phrase to 12, alias and name, the phase cell only down to its
        // phase text (fix 37-UI-REVIEW #1), then 5 as the last resort; always
        // within W, the name floored at 8.
        let g60 = grid(60);
        assert_eq!(g60.phrase_w, 12);
        assert!(g60.total() <= 60 && g60.name_w >= 8 && g60.name_w < 18);
        assert_eq!((g60.alias_w, g60.phase_w), (8, 7));
        let g20 = grid(20);
        assert_eq!(
            (g20.phrase_w, g20.phase_w, g20.alias_w, g20.name_w),
            (12, 5, 8, 8)
        );
        // No FIX row, no Command column, whatever the width.
        let mut no_fix = inbox_fleet_ctx();
        no_fix.owner_digests.remove("elm-shop");
        no_fix.owner_digests.remove("cedar-web");
        assert_eq!(grid_for_inbox(&every_cells(&no_fix), 200).command_w, 0);
    }

    /// Two projects with one TEST row each, no phrase and no command: the grid is 77
    /// wide with the name at its cap.
    fn long_name_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&["north-app", "south-app"]);
        owe(
            &mut ctx,
            "north-app",
            digest(vec![test_group("24", NAME_OF_54, 6, true, 2, false)]),
        );
        owe(
            &mut ctx,
            "south-app",
            digest(vec![test_group("25", "charging", 5, true, 2, false)]),
        );
        ctx
    }

    const NAME_OF_54: &str = "a-phase-name-wider-than-the-column-of-thirty-two-cells";

    const NAME_OF_45: &str = "a-phase-name-of-forty-five-cells-for-the-grid";

    /// A FIX row whose phrase and label need 38 cells makes the phrase column wide,
    /// while the TEST rows leave it blank and one of their names is 45 cells long.
    fn one_long_phrase_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&["north-app", "south-app", "west-app"]);
        owe(
            &mut ctx,
            "north-app",
            digest(vec![test_group("24", NAME_OF_45, 6, true, 2, false)]),
        );
        owe(
            &mut ctx,
            "south-app",
            digest(vec![test_group("25", "charging", 5, true, 2, false)]),
        );
        let mut fix = group(G {
            lane: Lane::Fix,
            kind: Kind::Verification,
            phase: "26",
            name: "ledger-export",
            checks: 2,
            closes: false,
            age: Some(6),
            stale: false,
        });
        fix.counts.failed = 10;
        fix.counts.gaps = 14;
        fix.items[0].name = "approve the layout".to_owned();
        owe(&mut ctx, "west-app", digest(vec![fix]));
        ctx
    }

    /// The fixture fleet, phrases and commands included, with one name of 45 cells.
    fn long_name_fleet_ctx() -> AppContext {
        let mut ctx = inbox_fleet_ctx();
        rename_group(&mut ctx, "dune-app", NAME_OF_45);
        ctx
    }

    /// Gives the first group of `alias` the name `name`.
    fn rename_group(ctx: &mut AppContext, alias: &str, name: &str) {
        let digest = ctx.owner_digests.get_mut(alias).expect("a digest");
        digest.groups[0].phase_name = name.to_owned();
    }

    #[test]
    fn names_stay_capped_up_to_100_columns() {
        let ctx = long_name_ctx();
        let every = every_cells(&ctx);
        for (w, h) in [(80u16, 24u16), (100, 30)] {
            assert_eq!(
                grid_for_inbox(&every, usize::from(w)),
                Grid {
                    alias_w: 9,
                    phase_w: 5,
                    name_w: 32,
                    checks_w: 9,
                    phrase_w: 0,
                    age_w: 11,
                    command_w: 0,
                },
                "W {w}"
            );
            let text = render_inbox_text(&ctx, w, h);
            line_of(&text, "a-phase-name-wider-than-the-col\u{2026}   6 checks");
        }
        let every = every_cells(&long_name_fleet_ctx());
        let long_phrase = every_cells(&one_long_phrase_ctx());
        for (w, alias_w, name_w) in [(80, 8, 13), (100, 9, 32)] {
            assert_eq!(
                grid_for_inbox(&long_phrase, w),
                Grid {
                    alias_w,
                    phase_w: 5,
                    name_w,
                    checks_w: 9,
                    phrase_w: 21,
                    age_w: 11,
                    command_w: 0,
                },
                "W {w}"
            );
        }
        for (w, name_w, phrase_w) in [(80, 19, 12), (100, 32, 19)] {
            assert_eq!(
                grid_for_inbox(&every, w),
                Grid {
                    alias_w: 9,
                    phase_w: 7,
                    name_w,
                    checks_w: 9,
                    phrase_w,
                    age_w: 11,
                    command_w: 0,
                },
                "W {w}"
            );
        }
    }

    #[test]
    fn names_take_the_free_columns_of_a_wide_terminal() {
        let ctx = long_name_ctx();
        let text = render_inbox_text(&ctx, 140, 40);
        let (long, _) = line_of(&text, &format!("{NAME_OF_54}   6 checks"));
        let (short, _) = line_of(&text, "south-app");
        assert_eq!(
            x_of(&text, long, "6 checks"),
            x_of(&text, short, "5 checks")
        );
        let (title, _) = line_of(&text, "TEST \u{2014} closes a phase");
        let grid = grid_for_inbox(&every_cells(&ctx), 140);
        assert_eq!(x_of(&text, title, "checks"), grid.checks_x() + 3);
    }

    #[test]
    fn a_long_phrase_gives_its_columns_to_a_cut_name_on_a_wide_terminal() {
        let ctx = one_long_phrase_ctx();
        let every = every_cells(&ctx);
        assert_eq!(
            grid_for_inbox(&every, 140),
            Grid {
                alias_w: 9,
                phase_w: 5,
                name_w: 45,
                checks_w: 9,
                phrase_w: 21,
                age_w: 11,
                command_w: 25,
            }
        );
        let text = render_inbox_text(&ctx, 140, 40);
        let (long, row) = line_of(&text, &format!("{NAME_OF_45}   6 checks"));
        // Only the text of the long phrase is cut; its label and the command are whole.
        let (fix, fix_row) = line_of(&text, "10 fail\u{2026}  1 decision?");
        assert!(
            fix_row.contains("/gsd-plan-phase 26 --gaps"),
            "{fix_row:?} in {row:?}"
        );
        assert_eq!(x_of(&text, long, "2 d"), x_of(&text, fix, "6 d"));
        assert_eq!(x_of(&text, long, "6 checks"), x_of(&text, fix, "2 checks"));
        // With room for everything nothing is cut.
        let text = render_inbox_text(&ctx, 160, 40);
        line_of(&text, NAME_OF_45);
        line_of(&text, "10 failed checks, 14 gaps  1 decision?");
    }

    #[test]
    fn a_wider_name_never_costs_the_command_or_a_label() {
        let fleet = long_name_fleet_ctx();
        let every = every_cells(&fleet);
        // Phrase cells of 0, 0, 0, 7, 22, 23, 26, 31 and 32: most rows need 22.
        for (w, name_w, phrase_w, command_w) in [
            (101, 32, 20, 0),
            (106, 35, 22, 0),
            (113, 42, 22, 0),
            (126, 45, 32, 0),
            (139, 45, 32, 0),
            (140, 42, 22, 25),
            (141, 43, 22, 25),
            (153, 45, 32, 25),
            (200, 45, 32, 25),
        ] {
            let g = grid_for_inbox(&every, w);
            assert_eq!(
                (g.name_w, g.phrase_w, g.command_w),
                (name_w, phrase_w, command_w),
                "W {w}"
            );
        }

        let mut extras = narrow_extras_ctx();
        rename_group(&mut extras, "fix-labels", NAME_OF_54);
        for (ctx, widest) in [
            (fleet, 45),
            (one_long_phrase_ctx(), 45),
            (extras, 54),
            (realistic_fleet_ctx(), 39),
        ] {
            let every = every_cells(&ctx);
            let drawn = || every.iter().filter(|c| c.section != Section::Blocked);
            assert_eq!(drawn().map(|c| cells(&c.cells.name)).max(), Some(widest));
            // The same cells with names that cannot grow.
            let mut cut = every_cells(&ctx);
            for c in &mut cut {
                c.cells.name = c.cells.name.chars().take(NAME_MAX_W).collect();
            }
            for w in 0..=220usize {
                let (g, capped) = (grid_for_inbox(&every, w), grid_for_inbox(&cut, w));
                if w <= 100 {
                    assert_eq!(g, capped, "W {w}");
                    continue;
                }
                assert_eq!(
                    Grid {
                        name_w: capped.name_w,
                        phrase_w: capped.phrase_w,
                        ..g
                    },
                    capped,
                    "W {w}: only the name and the phrase may differ"
                );
                assert!(g.total() <= w, "W {w}: {g:?}");
                assert!(g.name_w >= capped.name_w && g.name_w <= widest.max(capped.name_w));
                if g.name_w < widest {
                    assert_eq!(g.total(), w, "a name is cut beside unused columns: {g:?}");
                }
                if g.phrase_w < capped.phrase_w {
                    assert_eq!(g.total(), w, "a phrase gave more than needed: {g:?}");
                    let whole = drawn().filter(|c| phrase_cell_w(c) <= g.phrase_w).count();
                    assert!(whole * 2 > drawn().count(), "W {w}: most phrases are cut");
                }
                for c in drawn() {
                    assert_eq!(
                        phrase_and_extras(c, g.phrase_w).1,
                        phrase_and_extras(c, capped.phrase_w).1,
                        "W {w}: a label gave way to a name"
                    );
                }
            }
        }
    }

    #[test]
    fn layout_tiers_140_120_100_80() {
        let ctx = inbox_fleet_ctx();
        let every = every_cells(&ctx);
        for (w, h) in [(140u16, 40u16), (120, 40), (100, 30), (80, 24)] {
            let text = render_inbox_text(&ctx, w, h);
            let width = usize::from(w);
            let (header, fold, footer) = (
                &text[0],
                &text[usize::from(h) - 2],
                &text[usize::from(h) - 1],
            );
            // Header rung per width: 116 / 103 / 87 / 75 plus the leading space.
            match w {
                140 | 120 => {
                    assert!(header.contains("9 projects \u{b7} test 13"), "{header:?}");
                    assert!(header.contains("[1]Test [2]Decide [3]Fix [4]Blocked [a]ll"));
                }
                100 => {
                    assert!(!header.contains("projects"), "{header:?}");
                    assert!(header.contains("blocked 3"));
                    assert!(header.contains("[1]T [2]D [3]F [4]B [a]ll"));
                }
                _ => {
                    assert!(!header.contains("blocked"), "{header:?}");
                    assert!(header.contains("[1]T [2]D [3]F [4]B [a]ll"));
                    assert!(header.contains("fix 2 phases"));
                }
            }
            // Fold rung.
            match w {
                140 => assert!(
                    fold.contains(
                        "\u{25b8} Old debt: 3 checks in 1 project (archived milestones)   \
                         \u{25b8} Acknowledged (8 files)   \
                         \u{25b8} Triage: 11 pending todos in 2 projects"
                    ),
                    "{fold:?}"
                ),
                120 | 100 => {
                    assert!(
                        fold.contains(
                            "\u{25b8} Old debt: 3 checks in 1 project   \
                             \u{25b8} Acknowledged (8 files)   \
                             \u{25b8} Triage: 11 todos in 2 projects"
                        ),
                        "{fold:?}"
                    );
                    assert!(!fold.contains("archived milestones"));
                }
                _ => assert!(
                    fold.contains(
                        "\u{25b8} Old debt (3)   \u{25b8} Acknowledged (8)   \u{25b8} Triage 11"
                    ),
                    "{fold:?}"
                ),
            }
            assert!(footer.contains("[?]help"), "{footer:?}");
            // Command column: FIX rows at 140 only.
            let commands = text
                .iter()
                .filter(|l| l.contains("/gsd-plan-phase"))
                .count();
            assert_eq!(commands, if w == 140 { 2 } else { 0 }, "W {w}");
            if w == 140 {
                assert!(text.iter().any(|l| l.contains("/gsd-plan-phase 16 --gaps")));
                assert!(text.iter().any(|l| l.contains("/gsd-plan-phase 05 --gaps")));
            }
            // Age at all four widths, and every column starts where the grid says.
            let grid = grid_for_inbox(&every, width);
            assert!(grid.age_w > 0);
            assert!(text.iter().any(|l| l.contains("203 d stale")), "W {w}");
            let rows = group_rows(&text);
            assert_eq!(rows.len(), 9, "W {w}: nine group rows");
            for y in rows {
                let chars: Vec<char> = text[y].chars().collect();
                let at = |x: usize, n: usize| -> String {
                    chars.iter().skip(x).take(n).collect::<String>()
                };
                // Checks right-aligned: the cell ends with `check(s)` or is blank.
                let checks = at(grid.checks_x(), CHECKS_W);
                assert!(
                    checks.trim().is_empty()
                        || checks.trim_end().ends_with("checks")
                        || checks.trim_end().ends_with("check"),
                    "W {w} row {y}: {checks:?}"
                );
                assert_eq!(checks.chars().count(), CHECKS_W.min(checks.chars().count()));
                // Age starts with its digits at the grid's x.
                let age = at(grid.age_x(), 3);
                let digits = age.chars().next().is_some_and(|c| c.is_ascii_digit());
                assert!(digits || age.trim().is_empty(), "W {w} row {y}: {age:?}");
            }
        }
        // The footer follows the selected row (quick 261119-f5b); the whole strings
        // are asserted by `footer_ladder_matches_the_ui_spec`.
        let ctx = inbox_fleet_ctx();
        let footer = |w: usize| line_text(&footer_line(&ctx, w));
        assert!(
            footer(250).ends_with("[g]oto  [Space]expand  [Esc]back  [?]help"),
            "{}",
            footer(250)
        );
        assert!(footer(100).ends_with("[g]oto  [?]help"));
        assert_eq!(
            footer(10),
            "  [?]help",
            "the lead and [?]help are never dropped"
        );
        // The cursor on the fold line has its own hints.
        let mut on_fold = inbox_fleet_ctx();
        let rows = stop_rows(&on_fold);
        set_cursor(&mut on_fold, &rows, rows.len());
        assert_eq!(
            line_text(&footer_line(&on_fold, 80)),
            "  [j/k]move  [\u{2190}/\u{2192}]fold  [Enter]open  [y]copy  [Esc]back  [?]help"
        );
        assert_eq!(
            line_text(&footer_line(&on_fold, 60)),
            "  [\u{2190}/\u{2192}]fold  [Enter]open  [y]copy  [Esc]back  [?]help"
        );
        let empty = ctx_with_aliases(&["lone"]);
        assert_eq!(
            line_text(&footer_line(&empty, 80)),
            "  [Esc]back  [?]help",
            "no stops, no movement or run key"
        );
    }

    /// The footer's goldens: the first TEST row of the fixture (dune-app, phase 24),
    /// at the widths the screen is laid out for.
    #[test]
    fn footer_ladder_matches_the_ui_spec() {
        let ctx = inbox_fleet_ctx_with_milestones();
        let footer = |w: usize| line_text(&footer_line(&ctx, w));
        let wide = "  [j/k]move  [Enter]actions  [v]run /gsd-verify-work 24  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [Space]expand  [Esc]back  [?]help";
        let w100 = "  [Enter]actions  [v]run /gsd-verify-work 24  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [?]help";
        let w80 = "  [Enter]actions  [v]run  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [?]help";
        assert_eq!(footer(140), wide);
        assert_eq!(footer(100), w100);
        assert_eq!(footer(80), w80);
        assert_eq!(footer(wide.chars().count()), wide);
        assert_eq!(
            footer(wide.chars().count() - 1),
            wide.replace("[j/k]move  ", ""),
            "priority 3 (`[j/k]`) goes first"
        );
    }

    fn wayland_probes() -> crate::clipboard::ClipboardProbes {
        crate::clipboard::ClipboardProbes {
            os: "linux",
            wayland_display: true,
            display: true,
            on_path: vec!["wl-copy"],
        }
    }

    fn press_y(ctx: &mut AppContext) -> ScreenAction {
        InboxScreen::new().handle_key(KeyCode::Char('y'), KeyModifiers::NONE, ctx)
    }

    fn status(ctx: &AppContext) -> String {
        ctx.status_message
            .as_ref()
            .map(|(m, _)| m.clone())
            .unwrap_or_default()
    }

    /// The first row is dune-app's TEST group of six checks: seven lines.
    fn dune_checklist() -> (String, usize) {
        let ctx = inbox_fleet_ctx();
        let digest = ctx.owner_digest("dune-app").expect("digest");
        owner_actions::copy_text("dune-app", digest.phase_convention, &digest.groups).expect("text")
    }

    #[test]
    fn y_copies_or_falls_back_to_osc52() {
        // With a native tool: nothing is claimed yet, the runner gets (tool, text) once.
        let mut ctx = inbox_fleet_ctx();
        let (text, lines) = dune_checklist();
        assert_eq!(lines, 7);
        owner_actions::force_clipboard(Some(wayland_probes()));
        let action = press_y(&mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            owner_actions::seam_ran(),
            [(crate::clipboard::Tool::WlCopy, text.clone(), 7)]
        );
        assert_eq!(status(&ctx), "", "no copy claim before the tool answered");

        // Without one: OSC 52, and the status says only what is true.
        owner_actions::force_clipboard(None);
        let mut ctx = inbox_fleet_ctx();
        let ScreenAction::WriteOsc52(sequence) = press_y(&mut ctx) else {
            panic!("no tool means OSC 52");
        };
        assert_eq!(sequence, crate::clipboard::osc52(&text));
        assert_eq!(
            status(&ctx),
            "Sent 7 lines to the terminal clipboard (OSC 52; the terminal must allow it)"
        );
        assert!(owner_actions::seam_ran().is_empty());
        owner_actions::force_clipboard(None);
    }

    #[test]
    fn y_is_ignored_on_an_empty_inbox() {
        let mut ctx = ctx_with_aliases(&["a"]);
        owner_actions::force_clipboard(Some(wayland_probes()));
        assert!(matches!(press_y(&mut ctx), ScreenAction::None));
        assert!(owner_actions::seam_ran().is_empty());
        assert_eq!(status(&ctx), "");
        owner_actions::force_clipboard(None);
    }

    #[test]
    fn y_on_the_folds() {
        let mut ctx = inbox_fleet_ctx();
        let mut old = test_group("03", "old-checks", 2, false, 400, false);
        old.scope = Scope::Archived {
            label: "v0.9".to_owned(),
            rank: 0,
        };
        let mut holly = digest(vec![old.clone()]);
        holly.archived.test = 2;
        owe(&mut ctx, "holly-pics", holly);
        owner_actions::force_clipboard(Some(wayland_probes()));
        let mut screen = InboxScreen::new();
        let key = |screen: &mut InboxScreen, ctx: &mut AppContext, code| {
            screen.handle_key(code, KeyModifiers::NONE, ctx)
        };
        key(&mut screen, &mut ctx, KeyCode::End);
        // Old debt first: the OLD DEBT lines the CLI prints.
        key(&mut screen, &mut ctx, KeyCode::Char('y'));
        let mut want = String::from("OLD DEBT\n");
        for line in crate::inbox::group_checklist(
            "holly-pics",
            crate::state_reader::phase_num::PhaseIdConvention::Legacy,
            &old,
        ) {
            want.push_str(&line);
            want.push('\n');
        }
        let ran = owner_actions::seam_ran();
        assert_eq!(ran.len(), 1);
        assert_eq!(ran[0].1, want);
        assert_eq!(ran[0].2, 4, "heading, group line, two checks");
        // Acknowledged, then Triage: refusals, nothing more copied.
        key(&mut screen, &mut ctx, KeyCode::Right);
        key(&mut screen, &mut ctx, KeyCode::Char('y'));
        assert_eq!(
            status(&ctx),
            "Nothing to copy: acknowledged items are hidden until their file changes"
        );
        key(&mut screen, &mut ctx, KeyCode::Right);
        key(&mut screen, &mut ctx, KeyCode::Char('y'));
        assert_eq!(status(&ctx), "Nothing to copy: todos are only counted here");
        assert_eq!(owner_actions::seam_ran().len(), 1);
        owner_actions::force_clipboard(None);
    }

    #[test]
    fn sc2_legible_at_100x30() {
        let ctx = inbox_fleet_ctx();
        let text = render_inbox_text(&ctx, 100, 30);
        // The body: from the title row to the rule row.
        let rule = text
            .iter()
            .position(|l| l.starts_with('\u{2500}'))
            .expect("the rule row");
        for (y, line) in text.iter().enumerate().take(rule).skip(2) {
            assert!(!line.contains('\u{2026}'), "row {y} is cut: {line:?}");
        }
        let every = every_cells(&ctx);
        let grid = grid_for_inbox(&every, 100);
        let rows = group_rows(&text);
        assert_eq!(rows.len(), 9);
        // Every group row has its columns at the same x.
        for y in &rows {
            let chars: Vec<char> = text[*y].chars().collect();
            assert_ne!(chars[3], ' ', "the alias starts here, row {y}");
            assert!(chars.len() >= grid.checks_x());
            assert_eq!(chars[grid.checks_x() - 1], ' ', "row {y}");
            assert_eq!(chars[grid.checks_x() - 2], ' ', "row {y}");
        }
        // Titles in D-02 order, with the DIM heads on the first title.
        let first_title = text
            .iter()
            .position(|l| l.contains("TEST \u{2014} closes a phase"))
            .expect("the first title");
        assert!(text[first_title].contains("checks"));
        assert!(text[first_title].contains("age"));
        let checks_at = x_of(&text, first_title, "checks");
        assert_eq!(checks_at, grid.checks_x() + 3, "right-aligned over Checks");
        let age_at = text[first_title]
            .rfind("age")
            .map(|i| text[first_title][..i].chars().count())
            .expect("the age head");
        assert_eq!(age_at, grid.age_x());
        let buffer = draw(&ctx, 100, 30);
        for x in [checks_at, checks_at + 5, age_at, age_at + 2] {
            let cell = buffer.cell((x as u16, first_title as u16)).expect("cell");
            assert!(cell.modifier.contains(Modifier::DIM), "x={x}");
        }
        // The second title carries no heads.
        let second = text
            .iter()
            .position(|l| l.contains("phase stays open"))
            .expect("the second title");
        assert!(!text[second].contains("checks") && !text[second].contains("age"));
    }

    #[test]
    fn degrade_never_panics() {
        let ctx = inbox_fleet_ctx();
        for (w, h) in [
            (80u16, 24u16),
            (79, 24),
            (60, 20),
            (40, 10),
            (20, 5),
            (1, 1),
            (0, 0),
            (3, 2),
            (100, 6),
            (100, 7),
            (10, 40),
        ] {
            let text = render_inbox_text(&ctx, w, h);
            assert_eq!(text.len(), usize::from(h));
        }
        // The lines themselves, before the buffer clips them: never wider than W,
        // and no Age below 80 columns.
        let every = every_cells(&ctx);
        let rows = visible_rows(&ctx);
        for w in 0..=150usize {
            let grid = grid_for_inbox(&every, w);
            if w < AGE_MIN_W {
                assert_eq!(grid.age_w, 0, "W {w}");
            }
            assert!(
                grid.total() <= w
                    || (grid.phrase_w, grid.phase_w, grid.alias_w, grid.name_w) == (12, 5, 8, 8),
                "W {w}: {grid:?}"
            );
            assert!(header_line(&ctx, w, None).width() <= w, "header W {w}");
            assert!(
                footer_line(&ctx, w).width() <= w,
                "footer W {w}: {:?}",
                footer_line(&ctx, w)
            );
            if let Some(fold) = fold_line(&ctx, w) {
                assert!(fold.width() <= w, "fold W {w}");
            }
            for row in &rows {
                let c = cells_of(&ctx, row).expect("cells");
                for cursor in [false, true] {
                    assert!(
                        row_line(&c, &grid, w, cursor, false).width() <= w,
                        "row W {w}"
                    );
                }
            }
            for section in [Section::TestCloses, Section::Blocked] {
                assert!(title_line(section, Some(&grid), w).width() <= w);
            }
        }
        // The name is the last column to be cut: at 60 the phrase is at its floor
        // before the name loses a cell.
        let g = grid_for_inbox(&every, 60);
        assert_eq!(g.phrase_w, 12);
        // 80x24: phrases cut to 13 cells, names whole.
        let text = render_inbox_text(&ctx, 80, 24);
        assert!(text.iter().any(|l| l.contains("paused \u{b7} 1 h\u{2026}")));
        assert!(text.iter().any(|l| l.contains("visual-parity-gate")));
        assert!(text.iter().any(|l| l.contains("widget-clock-faces")));
    }

    #[test]
    fn filters_show_their_sections_and_highlight_one_key() {
        let titles = [
            "TEST \u{2014} closes a phase",
            "TEST \u{2014} phase stays open",
            "DECIDE",
            "FIX \u{2014} code needed",
            "BLOCKED",
        ];
        // (keys pressed, sections shown, the REVERSED token)
        let states: [(&str, [bool; 5], &str); 6] = [
            ("", [true, true, true, true, false], ""),
            ("1", [true, true, false, false, false], "[1]Test"),
            ("2", [false, false, true, false, false], "[2]Decide"),
            ("3", [false, false, false, true, false], "[3]Fix"),
            ("4", [false, false, false, false, true], "[4]Blocked"),
            ("a", [true, true, true, true, true], "[a]ll"),
        ];
        let pos = |text: &[String], needle: &str| {
            text.iter()
                .skip(2)
                .find_map(|l| l.find(needle).map(|i| l[..i].chars().count()))
        };
        let probes = [
            "widget-clock-faces",
            "6 checks",
            "tap-no-open-app",
            "awaiting your",
            "checkout-totals",
            "3 failed checks",
            "182 d stale",
            "20",
        ];
        let reference = {
            let mut ctx = inbox_fleet_ctx();
            press(&mut ctx, "a");
            render_inbox_text(&ctx, 140, 40)
        };
        let left_of = |text: &[String]| {
            let end = text[0].find("[1]").expect("the lane keys");
            text[0][..end].trim_end().to_owned()
        };
        let numbers = left_of(&reference);
        for (keys, shown, token) in states {
            let mut ctx = inbox_fleet_ctx();
            press(&mut ctx, keys);
            let text = render_inbox_text(&ctx, 140, 40);
            for (title, want) in titles.iter().zip(shown) {
                let got = text.iter().skip(2).any(|l| l.contains(title));
                assert_eq!(got, want, "keys {keys:?} title {title}");
            }
            // Header numbers and column starts never move with the filter.
            assert_eq!(left_of(&text), numbers, "keys {keys:?}");
            for probe in probes {
                if let (Some(a), Some(b)) = (pos(&text, probe), pos(&reference, probe)) {
                    assert_eq!(a, b, "keys {keys:?} probe {probe:?}");
                }
            }
            // Exactly one REVERSED token, and none for the default.
            let buffer = draw(&ctx, 140, 40);
            let reversed: String = (0..140u16)
                .filter_map(|x| buffer.cell((x, 0)))
                .filter(|c| c.modifier.contains(Modifier::REVERSED))
                .map(|c| c.symbol().to_owned())
                .collect();
            assert_eq!(reversed, token, "keys {keys:?}");
            for y in 2..40u16 {
                for x in 0..140u16 {
                    assert!(
                        !buffer
                            .cell((x, y))
                            .expect("cell")
                            .modifier
                            .contains(Modifier::REVERSED),
                        "REVERSED only in the header"
                    );
                }
            }
        }
        // BLOCKED: one DIM row per project and phase, the tally from the name column.
        let mut ctx = inbox_fleet_ctx();
        // A second blocked project, sorted first, takes the cursor: the iris-gate
        // row is then a plain DIM row.
        let mut second = ctx.owner_digests["iris-gate"].clone();
        second.groups[0].phase = "09".to_owned();
        ctx.owner_digests.insert("dune-app".to_owned(), second);
        press(&mut ctx, "4");
        let text = render_inbox_text(&ctx, 140, 40);
        let blocked = text
            .iter()
            .position(|l| l.contains("iris-gate"))
            .expect("the blocked row");
        assert!(text[blocked].contains("ph 23"), "{:?}", text[blocked]);
        let buffer = draw(&ctx, 140, 40);
        let y = blocked as u16;
        assert!(buffer
            .cell((6, y))
            .unwrap()
            .modifier
            .contains(Modifier::DIM));
        let title = text
            .iter()
            .position(|l| l.contains("BLOCKED"))
            .expect("the BLOCKED title") as u16;
        assert!(buffer
            .cell((3, title))
            .unwrap()
            .modifier
            .contains(Modifier::DIM));
        // The same key twice returns to the default.
        let mut ctx = inbox_fleet_ctx();
        press(&mut ctx, "22");
        assert_eq!(ctx.inbox_view.filter, LaneFilter::Default);
        press(&mut ctx, "3a");
        assert_eq!(ctx.inbox_view.filter, LaneFilter::All);
        // A lane key is a filter, not a run: nothing is launched or messaged.
        assert!(ctx.status_message.is_none());
        // The cursor row survives a filter that still lists it, and falls to a
        // neighbor otherwise.
        let mut ctx = inbox_fleet_ctx();
        select(&mut ctx, "elm-shop");
        press(&mut ctx, "3");
        assert_eq!(cursor_alias(&ctx).as_deref(), Some("elm-shop"));
        press(&mut ctx, "2");
        assert!(cursor_alias(&ctx).is_some());
    }

    #[test]
    fn empty_and_loading_states() {
        let dimmed = |ctx: &AppContext, y: u16, x: u16| {
            draw(ctx, 100, 30)
                .cell((x, y))
                .expect("cell")
                .modifier
                .contains(Modifier::DIM)
        };
        // No registered project.
        let ctx = ctx_with_aliases(&[]);
        let text = render_inbox_text(&ctx, 100, 30);
        assert!(text[0].starts_with(" Owner inbox \u{2500}\u{2500} 0 projects"));
        assert_eq!(
            text[2].trim(),
            "No projects registered. Press Esc, then a to add one."
        );
        assert!(dimmed(&ctx, 2, 3));
        assert_eq!(text[29].trim(), "[Esc]back  [?]help");

        // Partial: some digests missing; the rest renders and is counted.
        let mut partial = inbox_fleet_ctx();
        partial.owner_digests.remove("lime-bug");
        let text = render_inbox_text(&partial, 140, 30);
        assert!(text[0].contains("\u{b7} 1 loading"), "{:?}", text[0]);
        assert!(text.iter().any(|l| l.contains("dune-app")));
        assert!(text[0].contains("decide 2"), "absent data is not counted");

        // Loaded and clean: `No owner work`, and the folds are still drawn.
        let mut clean = ctx_with_aliases(&["alder-api"]);
        let mut digest = OwnerDigest::default();
        digest.hidden.todos = 1;
        owe(&mut clean, "alder-api", digest);
        let text = render_inbox_text(&clean, 140, 30);
        assert!(text[0].contains("1 project \u{b7} test 0"), "{:?}", text[0]);
        assert_eq!(text[2].trim(), "No owner work");
        assert!(dimmed(&clean, 2, 3));
        assert!(
            text[28].contains("\u{25b8} Triage: 1 pending todo in 1 project"),
            "{:?}",
            text[28]
        );
        // An empty lane says so, and which key brings the default back.
        for (keys, copy) in [
            (
                "1",
                "No test work \u{b7} press 1 again for the default lanes",
            ),
            (
                "2",
                "No decide work \u{b7} press 2 again for the default lanes",
            ),
            (
                "3",
                "No fix work \u{b7} press 3 again for the default lanes",
            ),
            (
                "4",
                "No blocked work \u{b7} press 4 again for the default lanes",
            ),
            ("a", "No owner work in any lane"),
        ] {
            let mut ctx = ctx_with_aliases(&["alder-api"]);
            owe(&mut ctx, "alder-api", OwnerDigest::default());
            press(&mut ctx, keys);
            let text = render_inbox_text(&ctx, 100, 30);
            assert_eq!(text[2].trim(), copy, "keys {keys:?}");
            assert!(dimmed(&ctx, 2, 3));
        }
        // A lane that is empty while another is not.
        let mut ctx = inbox_fleet_ctx();
        ctx.owner_digests.remove("iris-gate");
        press(&mut ctx, "4");
        let text = render_inbox_text(&ctx, 100, 30);
        assert_eq!(
            text[2].trim(),
            "No blocked work so far \u{b7} 1 loading \u{b7} press 4 again for the default lanes"
        );
        // Absent data is never counted as clean: a project with no digest at all.
        let loading = ctx_with_aliases(&["alder-api", "birch-cli"]);
        let text = render_inbox_text(&loading, 100, 30);
        assert!(!text.iter().any(|l| l.contains("No owner work")));
    }

    /// One project is read and clean, another is loading, unreadable, or there is
    /// one of each: no lane claims to be empty without saying so.
    #[test]
    fn a_partly_read_fleet_never_reads_as_no_work() {
        for (loading, unreadable, counts) in [
            (true, false, "\u{b7} 1 loading"),
            (false, true, "\u{b7} 1 unreadable"),
            (true, true, "\u{b7} 1 loading \u{b7} 1 unreadable"),
        ] {
            for (key, lane) in [
                ("", "No owner work"),
                ("1", "No test work"),
                ("2", "No decide work"),
                ("3", "No fix work"),
                ("4", "No blocked work"),
                ("a", "No owner work in any lane"),
            ] {
                let mut aliases = vec!["alder-api"];
                aliases.extend(loading.then_some("birch-cli"));
                aliases.extend(unreadable.then_some("cedar-web"));
                let mut ctx = ctx_with_aliases(&aliases);
                owe(&mut ctx, "alder-api", OwnerDigest::default());
                if unreadable {
                    ctx.owner_digest_failed.insert("cedar-web".to_owned());
                }
                assert_eq!(
                    state_counts(&ctx),
                    (1, usize::from(loading), usize::from(unreadable))
                );
                press(&mut ctx, key);
                let text = render_inbox_text(&ctx, 80, 24);
                assert!(
                    text[2].starts_with(&format!(" {lane} so far {counts}")),
                    "{:?}",
                    text[2]
                );
            }
        }
    }

    #[test]
    fn quiet_color_at_100x30() {
        // The fixture fleet plus one workstream group, so the Magenta prefix exists.
        let fleet = || {
            let mut ctx = inbox_fleet_ctx();
            let mut ws = test_group("30", "ws-gate", 2, true, 5, false);
            ws.workstream = Some("w1".to_owned());
            let mut dune = ctx.owner_digests["dune-app"].clone();
            dune.groups.push(ws);
            ctx.owner_digests.insert("dune-app".to_owned(), dune);
            ctx
        };
        for cursor_on in ["dune-app", "birch-cli", "ws"] {
            let mut ctx = fleet();
            let rows = visible_rows(&ctx);
            let at = if cursor_on == "ws" {
                rows.iter()
                    .position(|r| r.src.group.workstream.is_some())
                    .expect("the workstream row")
            } else {
                rows.iter()
                    .position(|r| r.alias == cursor_on && r.src.group.workstream.is_none())
                    .expect("the row")
            };
            ctx.inbox_view.cursor = Some(InboxStop::Row(rows[at].key()));
            ctx.inbox_view.cursor_index = at;
            let text = render_inbox_text(&ctx, 100, 30);
            let buffer = draw(&ctx, 100, 30);
            let cursor_y = group_rows(&text)
                .into_iter()
                .find(|&y| text[y].starts_with('>'))
                .expect("the cursor row");
            let (mut cyan, mut yellow, mut magenta) = (Vec::new(), Vec::new(), Vec::new());
            for y in 0..30u16 {
                for x in 0..100u16 {
                    let cell = buffer.cell((x, y)).expect("cell");
                    match cell.fg {
                        Color::Cyan => cyan.push((x, y)),
                        Color::Yellow => yellow.push((x, y)),
                        Color::Magenta => magenta.push((x, y)),
                        Color::Reset => {}
                        other => panic!("({x},{y}) has the color {other:?}"),
                    }
                }
            }
            // Cyan: only on the cursor row, on every visible character of it.
            assert!(cyan.iter().all(|&(_, y)| usize::from(y) == cursor_y));
            let row: Vec<char> = text[cursor_y].chars().collect();
            for (x, ch) in row.iter().enumerate() {
                if *ch != ' ' {
                    assert!(cyan.contains(&(x as u16, cursor_y as u16)), "x={x} {ch}");
                }
            }
            // Yellow: exactly the `stale` words of the other rows.
            let mut want_yellow = Vec::new();
            let mut want_magenta = Vec::new();
            for (y, line) in text.iter().enumerate() {
                if y == cursor_y || y < 2 {
                    continue;
                }
                if let Some(i) = line.find("stale") {
                    let x = line[..i].chars().count();
                    want_yellow.extend((x..x + 5).map(|x| (x as u16, y as u16)));
                }
                if group_rows(&text).contains(&y) {
                    if let Some(i) = line.find("ws w1 ") {
                        let x = line[..i].chars().count();
                        want_magenta.extend((x..x + 6).map(|x| (x as u16, y as u16)));
                    }
                }
            }
            assert_eq!(yellow, want_yellow, "cursor on {cursor_on}");
            assert_eq!(magenta, want_magenta, "cursor on {cursor_on}");
            assert!(!yellow.is_empty(), "a stale word is on screen");
            assert!(
                cursor_on == "ws" || !magenta.is_empty(),
                "the ws prefix is on screen"
            );
        }
    }

    #[test]
    fn the_fold_line_ladder() {
        let ctx = inbox_fleet_ctx();
        let at = |ctx: &AppContext, w: usize| fold_line(ctx, w).map(|l| line_text(&l));
        let rung1 = " \u{25b8} Old debt: 3 checks in 1 project (archived milestones)   \
                     \u{25b8} Acknowledged (8 files)   \
                     \u{25b8} Triage: 11 pending todos in 2 projects";
        let rung2 = " \u{25b8} Old debt: 3 checks in 1 project   \
                     \u{25b8} Acknowledged (8 files)   \
                     \u{25b8} Triage: 11 todos in 2 projects";
        let rung3 = " \u{25b8} Old debt (3)   \u{25b8} Acknowledged (8)   \u{25b8} Triage 11";
        assert_eq!(cells(rung1), 126);
        assert_eq!(cells(rung2), 96);
        assert_eq!(cells(rung3), 50);
        assert_eq!(at(&ctx, 126).as_deref(), Some(rung1));
        assert_eq!(at(&ctx, 125).as_deref(), Some(rung2));
        assert_eq!(at(&ctx, 96).as_deref(), Some(rung2));
        assert_eq!(at(&ctx, 95).as_deref(), Some(rung3));
        assert_eq!(at(&ctx, 50).as_deref(), Some(rung3));
        assert_eq!(
            at(&ctx, 20).as_deref().map(cells),
            Some(20),
            "the last rung is cut to W"
        );
        // The Triage fold is DIM, the others are not.
        let line = fold_line(&ctx, 140).expect("a fold line");
        let styles: Vec<bool> = line
            .spans
            .iter()
            .filter(|s| s.content.contains('\u{25b8}'))
            .map(|s| s.style.add_modifier.contains(Modifier::DIM))
            .collect();
        assert_eq!(styles, [false, false, true]);

        // A fold with no content is omitted; none at all, no line.
        let mut some = inbox_fleet_ctx();
        some.owner_digests
            .get_mut("elm-shop")
            .unwrap()
            .hidden
            .acknowledged_files = 0;
        assert_eq!(
            at(&some, 140).as_deref(),
            Some(
                " \u{25b8} Old debt: 3 checks in 1 project (archived milestones)   \
                 \u{25b8} Triage: 11 pending todos in 2 projects"
            )
        );
        let mut none = ctx_with_aliases(&["alder-api"]);
        owe(&mut none, "alder-api", OwnerDigest::default());
        assert_eq!(at(&none, 140), None);
        let text = render_inbox_text(&none, 100, 30);
        assert!(text[28].starts_with('\u{2500}'), "the rule, no fold line");
        assert!(text[29].contains("[Esc]back"));

        // Archived open questions are not checks: `items`, as the CLI says.
        let mut items = inbox_fleet_ctx();
        items
            .owner_digests
            .get_mut("holly-pics")
            .unwrap()
            .archived
            .decide = 2;
        assert!(at(&items, 140)
            .unwrap()
            .contains("Old debt: 5 items in 1 project (archived milestones)"));
        let mut one = inbox_fleet_ctx();
        one.owner_digests
            .get_mut("holly-pics")
            .unwrap()
            .archived
            .test = 1;
        assert!(at(&one, 140)
            .unwrap()
            .contains("Old debt: 1 check in 1 project"));

        // Unreadable todos: counted at rung 1 only; all unreadable is `?`.
        let mut unreadable = inbox_fleet_ctx();
        unreadable
            .owner_digests
            .get_mut("fir-sync")
            .unwrap()
            .hidden
            .todos_unreadable = true;
        assert!(at(&unreadable, 160)
            .unwrap()
            .contains("11 pending todos in 2 projects (+1 unreadable)"));
        assert!(!at(&unreadable, 126).unwrap().contains("unreadable"));
        let mut all = ctx_with_aliases(&["alder-api"]);
        let mut digest = OwnerDigest::default();
        digest.hidden.todos_unreadable = true;
        owe(&mut all, "alder-api", digest);
        assert_eq!(at(&all, 140).as_deref(), Some(" \u{25b8} Triage: ?"));
        assert_eq!(at(&all, 5).as_deref().map(cells), Some(5));
        // Only one pending todo in one project.
        let mut single = ctx_with_aliases(&["alder-api"]);
        let mut digest = OwnerDigest::default();
        digest.hidden.todos = 1;
        owe(&mut single, "alder-api", digest);
        assert_eq!(
            at(&single, 140).as_deref(),
            Some(" \u{25b8} Triage: 1 pending todo in 1 project")
        );
        assert_eq!(
            at(&single, 36).as_deref(),
            Some(" \u{25b8} Triage: 1 todo in 1 project")
        );
    }

    // --- keys -------------------------------------------------------------

    /// A backend that records the opens it receives.
    struct Recorder {
        opened: Mutex<Vec<(PathBuf, Vec<String>)>>,
    }

    impl MultiplexerBackend for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }
        fn detect(&self, _env: &EnvSnapshot) -> Option<Detection> {
            Some(Detection {
                inside: true,
                reachable: Ok(()),
            })
        }
        fn open(&self, _env: &EnvSnapshot, cwd: &Path, argv: &ExecArgv) -> Result<(), MuxError> {
            self.opened
                .lock()
                .unwrap()
                .push((cwd.to_path_buf(), argv.as_slice().to_vec()));
            Ok(())
        }
    }

    fn recorder() -> (&'static Recorder, LaunchPlan) {
        let backend: &'static Recorder = Box::leak(Box::new(Recorder {
            opened: Mutex::new(Vec::new()),
        }));
        let plan = LaunchPlan {
            env: EnvSnapshot::default(),
            backends: vec![Detected {
                backend,
                detection: Detection {
                    inside: true,
                    reachable: Ok(()),
                },
            }],
            gui: None,
        };
        (backend, plan)
    }

    /// `v` through the real multiplexer seam over the recording backend.
    fn launch_via(plan: &LaunchPlan, run: &owner_actions::RunPlan) -> String {
        crate::multiplexer::launch_with(
            plan,
            &run.cwd,
            crate::ui::screens::detail::owner_mux_argv(&run.command),
            &|term| crate::ui::screens::detail::owner_terminal_argv(term, &run.command),
            &mut |_, _, _| Err(std::io::Error::other("no GUI in tests")),
            &format!("Launched {} in {}", run.command, run.alias),
        )
    }

    /// Dashboard `i`, then the keys, then `v`: the screen the `i` arm pushed.
    fn open_inbox_and(ctx: &mut AppContext, keys: &[KeyCode]) -> Box<dyn Screen> {
        let mut normal = NormalScreen::new();
        let ScreenAction::Push(mut screen) =
            normal.handle_key(KeyCode::Char('i'), KeyModifiers::NONE, ctx)
        else {
            panic!("`i` must push the inbox");
        };
        for code in keys {
            screen.handle_key(*code, KeyModifiers::NONE, ctx);
        }
        screen
    }

    /// `v` on the pushed screen's own `run_key`, which is what the key arm calls
    /// with `launch_real`, over the recording backend.
    fn press_v(ctx: &mut AppContext, plan: &LaunchPlan) {
        InboxScreen::new().run_key(ctx, &mut |run| launch_via(plan, run));
    }

    #[test]
    fn i_v_launches_the_top_row() {
        let mut ctx = inbox_fleet_ctx();
        let _screen = open_inbox_and(&mut ctx, &[]);
        assert!(ctx.status_message.is_none(), "`i` shows no message");
        let (backend, plan) = recorder();
        press_v(&mut ctx, &plan);
        let opened = backend.opened.lock().unwrap().clone();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, PathBuf::from("/nonexistent/dune-app"));
        assert_eq!(
            opened[0].1,
            [
                crate::ui::screens::detail::scrubbed_program(),
                vec!["/gsd-verify-work 24".to_owned()]
            ]
            .concat()
        );
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Launched /gsd-verify-work 24 in dune-app")
        );
    }

    #[test]
    fn sc1_i_j_v_launches_verify_work_in_the_project() {
        let mut ctx = inbox_fleet_ctx();
        let _screen = open_inbox_and(&mut ctx, &[KeyCode::Char('j')]);
        let (backend, plan) = recorder();
        press_v(&mut ctx, &plan);
        let opened = backend.opened.lock().unwrap().clone();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, PathBuf::from("/nonexistent/alder-api"));
        assert_eq!(
            opened[0].1,
            [
                crate::ui::screens::detail::scrubbed_program(),
                vec!["/gsd-verify-work 10".to_owned()]
            ]
            .concat()
        );
    }

    #[test]
    fn v_on_a_row_with_a_live_session_carries_it_in_the_plan() {
        owner_actions::take_run_launches();
        let mut ctx = inbox_fleet_ctx();
        let project = ctx.config.projects["dune-app"].path.clone();
        ctx.active_sessions = vec![crate::session_detector::ClaudeSession {
            pid: 4242,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir: project.clone(),
            start_time: Some(1),
            tty: None,
        }];
        let _screen = open_inbox_and(&mut ctx, &[KeyCode::Char('v')]);
        let launches = owner_actions::take_run_launches();
        assert_eq!(launches.len(), 1);
        let session = launches[0].live_session.as_ref();
        assert_eq!(session.map(|s| s.pid), Some(4242), "the session to focus");
        assert_eq!(launches[0].alias, "dune-app");
        assert_eq!(launches[0].command.to_string(), "/gsd-verify-work 24");
        assert_eq!(
            owner_actions::focus_status(
                "Switched to tmux pane %3".to_owned(),
                &launches[0].typed_command()
            ),
            "Switched to tmux pane %3 \u{b7} type /gsd-verify-work 24"
        );
    }

    #[test]
    fn the_cursor_follows_its_row_through_a_digest_refresh() {
        let mut ctx = inbox_fleet_ctx();
        let mut screen = open_inbox_and(&mut ctx, &[KeyCode::Char('j')]);
        // The cursor is on alder-api. A refresh removes the row above it.
        ctx.owner_digests
            .insert("dune-app".to_owned(), OwnerDigest::default());
        let rows = visible_rows(&ctx);
        let at = cursor_pos(&ctx, &rows).expect("a cursor");
        assert_eq!(rows[at].alias, "alder-api");
        // The row under the cursor vanishes: the selection clamps to a neighbor.
        ctx.owner_digests
            .insert("alder-api".to_owned(), OwnerDigest::default());
        let rows = visible_rows(&ctx);
        let at = cursor_pos(&ctx, &rows).expect("a cursor");
        assert!(at < rows.len(), "a row, not the fold line");
        screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
    }

    #[test]
    fn j_k_home_end_and_paging_move_the_cursor() {
        let mut ctx = inbox_fleet_ctx();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let rows = stop_rows(&ctx);
        let at = |ctx: &AppContext| cursor_pos(ctx, &rows).unwrap();
        assert_eq!(at(&ctx), 0);
        // The fold line is the last stop: `End` and `j` past the last row reach it.
        screen.handle_key(KeyCode::End, KeyModifiers::NONE, &mut ctx);
        assert_eq!(at(&ctx), rows.len(), "End lands on the fold line");
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(at(&ctx), rows.len(), "stays on the fold line");
        screen.handle_key(KeyCode::Char('k'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(at(&ctx), rows.len() - 1);
        screen.handle_key(KeyCode::Home, KeyModifiers::NONE, &mut ctx);
        assert_eq!(at(&ctx), 0);
        screen.handle_key(KeyCode::Char('k'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(at(&ctx), 0, "stays on the first row");
    }

    #[test]
    fn v_on_an_empty_inbox_does_nothing() {
        let mut ctx = ctx_with_aliases(&["alder-api"]);
        let screen = InboxScreen::new();
        let mut launched = 0;
        let action = screen.run_key(&mut ctx, &mut |_| {
            launched += 1;
            String::new()
        });
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(launched, 0);
        assert!(ctx.status_message.is_none());
    }

    #[test]
    fn the_scroll_keeps_the_cursor_and_its_section_title_in_view() {
        let rows = visible_rows(&inbox_fleet_ctx());
        let plan = body_plan(&rows);
        // Titles and rows interleave: 4 titles + 9 rows... never panics, always in view.
        for height in 1..plan.len() + 2 {
            for (cursor, start) in
                (0..rows.len()).flat_map(|c| [0, plan.len() / 2, plan.len()].map(|s| (c, s)))
            {
                let offset = scroll_for(start, &plan, cursor, height);
                let line = plan
                    .iter()
                    .position(|i| *i == BodyItem::Row(cursor))
                    .unwrap();
                assert!(
                    line >= offset && line < offset + height,
                    "h={height} c={cursor} from {start}"
                );
                if height >= 2 && line > 0 && matches!(plan[line - 1], BodyItem::Title(_)) {
                    assert!(
                        line > offset,
                        "the title is cut: h={height} c={cursor} from {start}"
                    );
                }
            }
        }
    }

    // --- drill-in: expand, folds, scroll, `o`, `g` (37-05) -------------------

    /// Draw `screen` itself (so it learns the width and the body height, as in the
    /// app, where a frame always precedes a key) and return the rows as text.
    fn render_with(screen: &dyn Screen, ctx: &AppContext, w: u16, h: u16) -> Vec<String> {
        let buffer = draw_screen(screen, ctx, (w, h));
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buffer.cell((x, y)).expect("cell").symbol().to_owned())
                    .collect::<String>()
            })
            .collect()
    }

    /// Each key after a frame, as the app delivers them.
    fn keys_on(
        screen: &mut dyn Screen,
        ctx: &mut AppContext,
        codes: &[KeyCode],
        (w, h): (u16, u16),
    ) -> Vec<ScreenAction> {
        codes
            .iter()
            .map(|code| {
                let _ = render_with(&*screen, ctx, w, h);
                screen.handle_key(*code, KeyModifiers::NONE, ctx)
            })
            .collect()
    }

    fn line_of<'a>(text: &'a [String], needle: &str) -> (usize, &'a String) {
        text.iter()
            .enumerate()
            .find(|(_, l)| l.contains(needle))
            .unwrap_or_else(|| panic!("no row with {needle:?} in {text:#?}"))
    }

    /// The fleet plus archived and acknowledged groups, so the folds have rows.
    fn fleet_with_folds() -> AppContext {
        let mut ctx = inbox_fleet_ctx();
        let archived = |phase: &'static str, name: &'static str, label: &str, rank: usize| {
            let mut g = test_group(phase, name, 2, false, 40, false);
            g.scope = Scope::Archived {
                label: label.to_owned(),
                rank,
            };
            g.file = format!("milestones/{label}/{phase}-UAT.md");
            g
        };
        let holly = ctx.owner_digests.get_mut("holly-pics").unwrap();
        holly.groups.push(archived("03", "old-gate", "v1.0", 0));
        holly.groups.push(archived("02", "older-gate", "v0.9", 1));
        let mut ack = test_group("08", "signed-off", 1, false, 5, false);
        ack.acknowledged = true;
        ctx.owner_digests
            .get_mut("elm-shop")
            .unwrap()
            .groups
            .push(ack);
        ctx
    }

    fn key_of(ctx: &AppContext, alias: &str, phase: &str) -> InboxKey {
        stop_rows(ctx)
            .iter()
            .find(|row| row.alias == alias && row.src.group.phase == phase)
            .unwrap_or_else(|| panic!("no row {alias} {phase}"))
            .key()
    }

    fn put_cursor_on(ctx: &mut AppContext, alias: &str, phase: &str) {
        let rows = stop_rows(ctx);
        let at = rows
            .iter()
            .position(|row| row.alias == alias && row.src.group.phase == phase)
            .expect("a row");
        ctx.inbox_view.cursor = Some(InboxStop::Row(rows[at].key()));
        ctx.inbox_view.cursor_index = at;
    }

    fn press_key(ctx: &mut AppContext, code: KeyCode) -> ScreenAction {
        InboxScreen::new().handle_key(code, KeyModifiers::NONE, ctx)
    }

    /// `x` on the fold line, an Old debt row and an Acknowledged row says why not
    /// and pushes nothing (39 D-03).
    #[test]
    fn x_refuses_the_fold_line_and_the_folds_rows() {
        let mut ctx = fleet_with_folds();
        // The fold line.
        ctx.inbox_view.cursor = Some(InboxStop::FoldLine);
        let action = press_key(&mut ctx, KeyCode::Char('x'));
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(status(&ctx), "Select a check or a group row to settle it");
        // An Old debt row and an Acknowledged row, with their folds open.
        for (fold, want) in [
            (
                Fold::OldDebt,
                "Cannot settle old debt: an archived phase is not reachable by /gsd-verify-work",
            ),
            (
                Fold::Acknowledged,
                "Cannot settle an acknowledged file: it is hidden until it changes",
            ),
        ] {
            ctx.status_message = None;
            ctx.inbox_view.open_folds.insert(fold);
            let rows = stop_rows(&ctx);
            let at = rows
                .iter()
                .position(|row| row.fold == Some(fold))
                .expect("a fold row");
            ctx.inbox_view.cursor = Some(InboxStop::Row(rows[at].key()));
            ctx.inbox_view.cursor_index = at;
            let action = press_key(&mut ctx, KeyCode::Char('x'));
            assert!(matches!(action, ScreenAction::None), "{fold:?}");
            assert_eq!(status(&ctx), want);
        }
    }

    /// A current row opens the chooser; `v`, `o`, `A`, `y` and `g` keep their
    /// own behavior on it and never reach settle.
    #[test]
    fn x_opens_the_chooser_and_leaves_the_other_keys_alone() {
        let mut ctx = inbox_fleet_ctx();
        put_cursor_on(&mut ctx, "dune-app", "24");
        let action = press_key(&mut ctx, KeyCode::Char('x'));
        let ScreenAction::Push(chooser) = action else {
            panic!("`x` on a TEST row pushes the chooser");
        };
        assert_eq!(chooser.name(), "settle_chooser");
        for key in ['o', 'y', 'A'] {
            ctx.status_message = None;
            let action = press_key(&mut ctx, KeyCode::Char(key));
            let said = status(&ctx);
            assert!(
                !said.contains("settle")
                    && !matches!(&action, ScreenAction::Push(s) if s.name().starts_with("settle")),
                "{key}: {said}"
            );
        }
        // Ctrl-x and Alt-x do nothing.
        for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            let action = InboxScreen::new().handle_key(KeyCode::Char('x'), modifiers, &mut ctx);
            assert!(matches!(action, ScreenAction::None));
        }
    }

    #[test]
    fn space_expands_a_group_with_its_run_line() {
        let mut ctx = inbox_fleet_ctx();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let (at, row) = line_of(&text, "dune-app");
        assert!(row.starts_with(">\u{25be} dune-app"), "{row:?}");
        // Items at column 5, five of six, then `... 1 more`; the file and the
        // command at column 5.
        for i in 0..5 {
            assert_eq!(text[at + 1 + i].trim_end(), format!("     check {i}"));
        }
        assert_eq!(text[at + 6].trim_end(), "     \u{2026} 1 more");
        assert_eq!(text[at + 7].trim_end(), "     file phases/24/24-UAT.md");
        assert_eq!(text[at + 8].trim_end(), "     run /gsd-verify-work 24");
        assert!(
            text[at + 9].starts_with(" \u{25b8} alder-api"),
            "{:?}",
            text[at + 9]
        );
        // Everything under the row but the items is DIM.
        let buffer = draw_screen(&*screen, &ctx, size);
        let dim_at = |y: usize| {
            buffer
                .cell((6, y as u16))
                .unwrap()
                .modifier
                .contains(Modifier::DIM)
        };
        assert!(!dim_at(at + 1), "the item line is not DIM");
        assert!(dim_at(at + 6) && dim_at(at + 7) && dim_at(at + 8));
        // The cursor stays on the row; `j` walks the five item lines (D-04) and
        // then moves into the next group row.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(item_of(&ctx).as_deref(), Some("check 0"));
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j'); 4], size);
        assert_eq!(item_of(&ctx).as_deref(), Some("check 4"));
        // The sixth stop is the group's `file PATH` line (quick 261118-u4e).
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(item_of(&ctx), None);
        assert!(ctx.inbox_view.file_cursor.is_some());
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(item_of(&ctx), None);
        assert!(ctx.inbox_view.file_cursor.is_none());
        let text = render_with(&*screen, &ctx, size.0, size.1);
        assert!(line_of(&text, "alder-api")
            .1
            .starts_with(">\u{25b8} alder-api"));
        assert!(line_of(&text, "dune-app")
            .1
            .starts_with(" \u{25be} dune-app"));
        // `Space` toggles on the row (Enter opens the action menu there and the
        // file on a check line, quick 261118-u4e); collapsing shows nothing under it.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('k'); 7], size);
        assert_eq!(item_of(&ctx), None);
        assert!(ctx.inbox_view.file_cursor.is_none());
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        let text = render_with(&*screen, &ctx, size.0, size.1);
        assert!(!text.join("\n").contains("check 0"));
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        assert!(render_with(&*screen, &ctx, size.0, size.1)
            .join("\n")
            .contains("check 0"));
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        assert!(ctx.inbox_view.expanded.is_empty());
    }

    fn draw_screen(
        screen: &dyn Screen,
        ctx: &AppContext,
        (w, h): (u16, u16),
    ) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("backend");
        terminal
            .draw(|frame| {
                let area = frame.area();
                screen.render(frame, area, ctx);
            })
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    #[test]
    fn a_group_without_a_command_has_no_run_line_and_a_blocked_row_lists_its_files() {
        let mut ctx = inbox_fleet_ctx();
        // iris-gate's BLOCKED row over two files; cedar's DECIDE row has no command.
        let mut second = ctx.owner_digests["iris-gate"].groups[0].clone();
        second.file = "phases/23/23-VERIFICATION.md".to_owned();
        second.items = vec![item("d")];
        ctx.owner_digests
            .get_mut("iris-gate")
            .unwrap()
            .groups
            .push(second);
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 40);
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('4')], size);
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        let text = render_with(&*screen, &ctx, size.0, size.1).join("\n");
        assert!(text.contains("file phases/23/23-UAT.md"), "{text}");
        assert!(text.contains("file phases/23/23-VERIFICATION.md"));
        assert!(!text.contains("run /"), "BLOCKED has no command");
        keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::Char('4'), KeyCode::Char('2')],
            size,
        );
        put_cursor_on(&mut ctx, "cedar-web", "07");
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        let text = render_with(&*screen, &ctx, size.0, size.1).join("\n");
        assert!(text.contains("file phases/07/07-CONTEXT.md"), "{text}");
        assert!(!text.contains("run /"), "a DECIDE question has no command");
    }

    #[test]
    fn expansion_survives_a_refresh_and_a_vanished_group_is_dropped() {
        let mut ctx = fleet_with_folds();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 40);
        // Expand dune-app and alder-api, open Old debt from the fold line.
        keys_on(
            &mut *screen,
            &mut ctx,
            &[
                KeyCode::Char(' '),
                // Five item lines, the file line, then the next row (D-04).
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char('j'),
                KeyCode::Char(' '),
                KeyCode::End,
                KeyCode::Enter,
            ],
            size,
        );
        let dune = key_of(&ctx, "dune-app", "24");
        let alder = key_of(&ctx, "alder-api", "10");
        assert_eq!(ctx.inbox_view.expanded.len(), 2);
        assert!(ctx.inbox_view.open_folds.contains(&Fold::OldDebt));
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        // dune-app's group vanishes on a refresh: it leaves the set, the rest stays.
        ctx.owner_digests
            .insert("dune-app".to_owned(), OwnerDigest::default());
        reanchor(&mut ctx);
        assert!(!ctx.inbox_view.expanded.contains(&dune));
        assert!(ctx.inbox_view.expanded.contains(&alder));
        assert!(ctx.inbox_view.open_folds.contains(&Fold::OldDebt));
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        let _ = render_with(&*screen, &ctx, size.0, size.1);
        // The same group coming back is not expanded again.
        ctx.owner_digests.insert(
            "dune-app".to_owned(),
            digest(vec![test_group(
                "24",
                "widget-clock-faces",
                6,
                true,
                2,
                false,
            )]),
        );
        reanchor(&mut ctx);
        assert!(!ctx.inbox_view.expanded.contains(&dune));
        // A fold whose content vanishes is closed, and the cursor leaves the fold
        // line only when no fold is left at all.
        ctx.owner_digests
            .insert("holly-pics".to_owned(), OwnerDigest::default());
        reanchor(&mut ctx);
        assert!(!ctx.inbox_view.open_folds.contains(&Fold::OldDebt));
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        for alias in ["cedar-web", "elm-shop", "lime-bug"] {
            ctx.owner_digests
                .insert(alias.to_owned(), OwnerDigest::default());
        }
        reanchor(&mut ctx);
        assert_ne!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        let _ = render_with(&*screen, &ctx, size.0, size.1);
    }

    #[test]
    fn the_fold_line_walks_and_opens_old_debt_and_acknowledged() {
        let mut ctx = fleet_with_folds();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 44);
        // `j` past the last group reaches the fold line, sub-cursor on Old debt.
        let rows = stop_rows(&ctx).len();
        let downs = vec![KeyCode::Char('j'); rows];
        keys_on(&mut *screen, &mut ctx, &downs, size);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        assert_eq!(sub_cursor(&ctx), Some(Fold::OldDebt));
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let (_, fold) = line_of(&text, "Old debt");
        assert!(fold.starts_with(">\u{25b8} Old debt"), "{fold:?}");
        // `\u{2192}` and `\u{2190}` move the sub-cursor and clamp at the ends.
        let seen: Vec<Option<Fold>> = [
            KeyCode::Right,
            KeyCode::Right,
            KeyCode::Right,
            KeyCode::Left,
            KeyCode::Left,
            KeyCode::Left,
        ]
        .iter()
        .map(|code| {
            keys_on(&mut *screen, &mut ctx, &[*code], size);
            sub_cursor(&ctx)
        })
        .collect();
        assert_eq!(
            seen,
            [
                Some(Fold::Acknowledged),
                Some(Fold::Todos),
                Some(Fold::Todos),
                Some(Fold::Acknowledged),
                Some(Fold::OldDebt),
                Some(Fold::OldDebt),
            ]
        );
        // Enter opens Old debt: archived rows under DIM milestone sub-headers.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Enter], size);
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let v10 = line_of(&text, "  v1.0").0;
        let v09 = line_of(&text, "  v0.9").0;
        assert!(v10 < v09, "rank 0 before rank 1");
        assert!(text[v10 + 1].contains("holly-pics") && text[v10 + 1].contains("03"));
        assert!(text[v09 + 1].contains("holly-pics") && text[v09 + 1].contains("02"));
        assert!(line_of(&text, "Old debt").1.contains("\u{25be} Old debt"));
        let buffer = draw_screen(&*screen, &ctx, size);
        assert!(buffer
            .cell((2, v10 as u16))
            .unwrap()
            .modifier
            .contains(Modifier::DIM));
        // The fold rows are stops: `k` from the fold line lands on the last.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('k')], size);
        let last = stop_rows(&ctx).last().unwrap().key();
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(last)));
        assert_eq!(last_alias(&ctx), "holly-pics");
        // Expanding a fold row shows its lines; `j` walks them (D-04) and then
        // returns to the fold line.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(' ')], size);
        for _ in 0..8 {
            if ctx.inbox_view.cursor == Some(InboxStop::FoldLine) {
                break;
            }
            keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
        }
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        // Enter again closes Old debt.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Enter], size);
        assert!(ctx.inbox_view.open_folds.is_empty());
        assert!(!render_with(&*screen, &ctx, size.0, size.1)
            .join("\n")
            .contains("v1.0"));
        // Acknowledged: all rows DIM.
        keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::Right, KeyCode::Enter],
            size,
        );
        assert!(ctx.inbox_view.open_folds.contains(&Fold::Acknowledged));
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let (ack_line, _) = text
            .iter()
            .enumerate()
            .rev()
            .find(|(_, l)| l.contains("elm-shop"))
            .unwrap();
        let buffer = draw_screen(&*screen, &ctx, size);
        for x in 3..11u16 {
            assert!(
                buffer
                    .cell((x, ack_line as u16))
                    .unwrap()
                    .modifier
                    .contains(Modifier::DIM),
                "x={x}"
            );
        }
        line_of(&text, "\u{25be} Acknowledged");
    }

    /// Every fold's rows stand under a heading: a milestone label inside Old debt,
    /// the fold's name for Stale and Acknowledged.
    #[test]
    fn the_rows_of_an_open_fold_stand_under_a_heading_that_names_it() {
        let mut ctx = fleet_with_folds();
        let fold_after = |ctx: &mut AppContext, days: u32| {
            ctx.config
                .preferences
                .extra
                .insert("owner".to_owned(), serde_json::json!({"fold_days": days}));
        };
        fold_after(&mut ctx, 90);
        let subs = |ctx: &AppContext| -> Vec<(String, Option<Fold>)> {
            let rows = stop_rows(ctx);
            let plan = full_plan(ctx, &rows, 100);
            plan.windows(2)
                .filter_map(|pair| match (&pair[0], &pair[1]) {
                    (BodyItem::Sub(text), BodyItem::Row(at)) => {
                        Some((text.clone(), rows[*at].fold))
                    }
                    (BodyItem::Sub(text), other) => panic!("{text:?} heads {other:?}"),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(subs(&ctx), [], "a closed fold has no heading");
        ctx.inbox_view.open_folds = [Fold::OldDebt, Fold::Stale, Fold::Acknowledged].into();
        // The heading and the fold line name the same age.
        let totals = StaleTotals::default();
        let line = crate::inbox::stale_fold_text(&totals, 90);
        let age = &line[line.find("older than").expect("the age clause")..];
        assert_eq!(
            subs(&ctx),
            [
                ("v1.0".to_owned(), Some(Fold::OldDebt)),
                ("v0.9".to_owned(), Some(Fold::OldDebt)),
                (format!("Stale ({age})"), Some(Fold::Stale)),
                ("Acknowledged".to_owned(), Some(Fold::Acknowledged)),
            ]
        );
        // The configured days, and a fold that is open and empty.
        ctx.inbox_view.open_folds.remove(&Fold::OldDebt);
        fold_after(&mut ctx, 60);
        assert_eq!(subs(&ctx)[0].0, "Stale (older than 60 d)");
        fold_after(&mut ctx, 3650);
        assert_eq!(
            subs(&ctx),
            [("Acknowledged".to_owned(), Some(Fold::Acknowledged))]
        );
    }

    #[test]
    fn opening_a_fold_on_a_full_screen_shows_its_first_rows() {
        // The body is 9 lines and the default lanes already fill 13.
        let size = (100, 14);
        for (steps, heading) in [(0, "  v1.0"), (1, "  Acknowledged")] {
            let mut ctx = fleet_with_folds();
            let mut screen = open_inbox_and(&mut ctx, &[]);
            keys_on(&mut *screen, &mut ctx, &[KeyCode::End], size);
            ctx.inbox_view.offset = 0;
            keys_on(&mut *screen, &mut ctx, &vec![KeyCode::Right; steps], size);
            let fold = sub_cursor(&ctx).expect("a fold");
            keys_on(&mut *screen, &mut ctx, &[KeyCode::Enter], size);
            assert!(ctx.inbox_view.open_folds.contains(&fold));
            let text = render_with(&*screen, &ctx, size.0, size.1);
            let body = &text[2..11];
            let at = body
                .iter()
                .position(|l| l.trim_end() == heading)
                .unwrap_or_else(|| panic!("{heading:?} is not on screen:\n{text:#?}"));
            assert!(
                body[at + 1].starts_with(" \u{25b8} "),
                "the first row of the fold follows: {body:#?}"
            );
            assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
            assert_eq!(sub_cursor(&ctx), Some(fold));
            // Closing it leaves a full body.
            keys_on(&mut *screen, &mut ctx, &[KeyCode::Enter], size);
            let text = render_with(&*screen, &ctx, size.0, size.1);
            assert!(text.iter().any(|l| l.ends_with(" 5-13 of 13")), "{text:#?}");
        }
    }

    fn last_alias(ctx: &AppContext) -> String {
        stop_rows(ctx).last().unwrap().alias.clone()
    }

    #[test]
    fn triage_never_expands() {
        let mut ctx = fleet_with_folds();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::End, KeyCode::Right, KeyCode::Right],
            size,
        );
        assert_eq!(sub_cursor(&ctx), Some(Fold::Todos));
        ctx.status_message = None;
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Enter], size);
        assert!(ctx.inbox_view.open_folds.is_empty(), "Triage never opens");
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Todos are only counted here: see gsd-meta-manager inbox --include todos")
        );
        // `Space` is refused the same way; `v`, `o` and `g` name what to select.
        for (key, want) in [
            ('v', "Select a group row to run its command"),
            ('o', "Select a group row to open its file"),
            ('g', "Select a group row to open its project"),
        ] {
            ctx.status_message = None;
            let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char(key)], size).remove(0);
            assert!(matches!(action, ScreenAction::None), "{key}");
            assert_eq!(
                ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
                Some(want)
            );
        }
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
    }

    #[test]
    fn the_inbox_scrolls_with_the_cursor() {
        let mut ctx = inbox_fleet_ctx();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        // 14 rows: the body is 9 lines for 13 plan lines (4 titles, 9 rows).
        let size = (100, 14);
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let rule = text.iter().position(|l| l.starts_with('\u{2500}')).unwrap();
        assert!(text[rule].ends_with(" 1-9 of 13"), "{:?}", text[rule]);
        assert!(text[rule].starts_with("\u{2500}\u{2500}"));
        // The fold line is pinned under the rule, whatever scrolls.
        assert!(text[rule + 1].contains("Old debt"));
        // Walking down scrolls whole rows; the cursor row is always drawn.
        for step in 0..8 {
            keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
            let text = render_with(&*screen, &ctx, size.0, size.1);
            let rows = stop_rows(&ctx);
            let at = cursor_pos(&ctx, &rows).unwrap();
            let alias = &rows[at].alias;
            assert!(
                text.iter()
                    .any(|l| l.starts_with(&format!(">\u{25b8} {alias}"))),
                "step {step}: {alias} not drawn\n{text:#?}"
            );
            assert!(text.iter().any(|l| l.contains("Old debt")), "fold pinned");
        }
        let text = render_with(&*screen, &ctx, size.0, size.1);
        let rule = text.iter().position(|l| l.starts_with('\u{2500}')).unwrap();
        assert!(text[rule].ends_with(" 5-13 of 13"), "{:?}", text[rule]);
        // Home brings the first section's title back with the first row.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Home], size);
        let text = render_with(&*screen, &ctx, size.0, size.1);
        assert!(text
            .iter()
            .any(|l| l.contains("TEST \u{2014} closes a phase")));
        assert_eq!(ctx.inbox_view.offset, 0);
        // A section's first row brings its own title along.
        put_cursor_on(&mut ctx, "cedar-web", "07");
        keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::Char('j'), KeyCode::Char('k')],
            size,
        );
        let text = render_with(&*screen, &ctx, size.0, size.1);
        assert!(text.iter().any(|l| l.trim() == "DECIDE"), "{text:#?}");
        // `PgDn` moves by the body height minus 1 (8 stops), clamped to the end.
        keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::Home, KeyCode::PageDown],
            size,
        );
        assert_eq!(ctx.inbox_view.cursor_index, 8);
        keys_on(&mut *screen, &mut ctx, &[KeyCode::PageDown], size);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
        keys_on(&mut *screen, &mut ctx, &[KeyCode::PageUp], size);
        assert_eq!(ctx.inbox_view.cursor_index, 1);
        // No hint when nothing is clipped; zero-height and zero-stop never panic.
        let text = render_with(&*screen, &ctx, 100, 40);
        assert!(!text.iter().any(|l| l.contains(" of ")));
        let empty = ctx_with_aliases(&["alder-api"]);
        let _ = render_with(&*screen, &empty, 100, 3);
    }

    // --- `o` and `g` ----------------------------------------------------------

    /// `dune-app`'s project folder is a real temp dir holding its UAT file, and
    /// its group points at it.
    fn with_real_uat(ctx: &mut AppContext) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let phase = dir.path().join(".planning/phases/24-clock");
        std::fs::create_dir_all(&phase).unwrap();
        std::fs::write(phase.join("24-UAT.md"), "# Phase 24 UAT\n\n- check one\n").unwrap();
        ctx.config.projects.get_mut("dune-app").unwrap().path = dir.path().to_path_buf();
        ctx.owner_digests.get_mut("dune-app").unwrap().groups[0].file =
            ".planning/phases/24-clock/24-UAT.md".to_owned();
        dir
    }

    /// WR-01: Ctrl or Alt with an action letter (Ctrl-V is the paste reflex, and
    /// a terminal in raw mode delivers it as `Char('v')` with CONTROL) is not the
    /// action: nothing opens, starts or says anything. Shift stays allowed because
    /// `A` arrives shifted.
    #[test]
    fn a_control_or_alt_chord_is_not_an_action_key() {
        let mut ctx = inbox_fleet_ctx();
        let _dir = with_real_uat(&mut ctx);
        let mut screen = open_inbox_and(&mut ctx, &[]);
        for modifiers in [
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ] {
            for key in ['o', 'g', 'v', 'A', 'y'] {
                let action = screen.handle_key(KeyCode::Char(key), modifiers, &mut ctx);
                assert!(
                    matches!(action, ScreenAction::None),
                    "{modifiers:?}+{key} must do nothing"
                );
                assert!(ctx.status_message.is_none(), "{modifiers:?}+{key}");
            }
        }
        // The plain key still works, and so does a shifted one.
        let action = screen.handle_key(KeyCode::Char('o'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Push(_)));
        let action = screen.handle_key(KeyCode::Char('g'), KeyModifiers::SHIFT, &mut ctx);
        assert!(matches!(action, ScreenAction::Push(_)));
    }

    #[test]
    fn o_opens_the_viewer_and_never_the_editor() {
        let mut ctx = inbox_fleet_ctx();
        let _dir = with_real_uat(&mut ctx);
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        let before = ctx.inbox_view.cursor.clone();
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('o')], size).remove(0);
        let ScreenAction::Push(mut viewer) = action else {
            panic!("`o` pushes the viewer, never SuspendAndEdit");
        };
        assert_eq!(viewer.name(), "owner_file_view");
        assert!(ctx.status_message.is_none(), "opening shows no message");
        let text = render_with(&*viewer, &ctx, 100, 12).join("\n");
        assert!(
            text.contains("dune-app \u{b7} .planning/phases/24-clock/24-UAT.md"),
            "{text}"
        );
        assert!(text.contains("Phase 24 UAT"));
        // `Esc` returns; the inbox cursor is where it was.
        let back = viewer.handle_key(KeyCode::Esc, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(back, ScreenAction::Pop));
        assert_eq!(ctx.inbox_view.cursor, before);
        // A missing file is a status line, no push.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('j')], size);
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('o')], size).remove(0);
        let action = said(&mut ctx, action);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Cannot open phases/10/10-UAT.md: not readable")
        );
        // An empty inbox ignores the key and says nothing.
        let mut empty = ctx_with_aliases(&["alder-api"]);
        let mut screen = open_inbox_and(&mut empty, &[]);
        let action = keys_on(&mut *screen, &mut empty, &[KeyCode::Char('o')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert!(empty.status_message.is_none());
    }

    /// `A` (37-06): a refusal is a status line, a good row opens the confirm popup
    /// (nothing runs), and the fold line says what to select.
    #[test]
    fn a_opens_the_acknowledge_popup_and_refuses_in_the_status_line() {
        let mut ctx = inbox_fleet_ctx();
        owner_actions::force_launcher(Some(owner_actions::test_launcher()));
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        // No milestone version: refused, no popup.
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('A')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Cannot acknowledge: dune-app has no known milestone version")
        );
        // With one: the popup, and no status message.
        ctx.project_states.get_mut("dune-app").unwrap().milestone = "v2.0".to_owned();
        ctx.status_message = None;
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('A')], size).remove(0);
        let ScreenAction::Push(popup) = action else {
            panic!("`A` opens the confirm popup");
        };
        assert_eq!(popup.name(), "ack_confirm");
        assert!(ctx.status_message.is_none(), "opening the popup is silent");
        assert!(ctx.owner_ack_busy.is_empty(), "nothing runs before Yes");
        // A busy file is never offered again.
        ctx.owner_ack_busy
            .insert(("dune-app".to_owned(), "phases/24/24-UAT.md".to_owned()));
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('A')], size).remove(0);
        let action = said(&mut ctx, action);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Already acknowledging 24-UAT.md")
        );
        // The fold line is not a group.
        keys_on(&mut *screen, &mut ctx, &[KeyCode::End], size);
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('A')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("Select a group row to acknowledge it")
        );
        // An empty inbox ignores the key and says nothing.
        let mut empty = ctx_with_aliases(&["alder-api"]);
        let mut screen = open_inbox_and(&mut empty, &[]);
        let action = keys_on(&mut *screen, &mut empty, &[KeyCode::Char('A')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert!(empty.status_message.is_none());
    }

    #[test]
    fn o_on_a_blocked_row_over_two_files_points_at_g() {
        let mut ctx = inbox_fleet_ctx();
        let mut second = ctx.owner_digests["iris-gate"].groups[0].clone();
        second.file = "phases/23/23-VERIFICATION.md".to_owned();
        ctx.owner_digests
            .get_mut("iris-gate")
            .unwrap()
            .groups
            .push(second);
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        let action = keys_on(
            &mut *screen,
            &mut ctx,
            &[KeyCode::Char('4'), KeyCode::Char('o')],
            size,
        )
        .remove(1);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            ctx.status_message.as_ref().map(|(m, _)| m.as_str()),
            Some("2 files behind this row: expand it and press Enter on a file line")
        );
    }

    #[test]
    fn g_opens_the_project_on_the_same_group() {
        use super::super::owner_block::Stop;
        let mut ctx = inbox_fleet_ctx();
        let mut screen = open_inbox_and(&mut ctx, &[]);
        let size = (100, 30);
        put_cursor_on(&mut ctx, "cedar-web", "05");
        let fix_key = stop_rows(&ctx)
            .iter()
            .find(|r| r.alias == "cedar-web" && r.src.group.lane == Lane::Fix)
            .unwrap()
            .key();
        ctx.inbox_view.cursor = Some(InboxStop::Row(fix_key.clone()));
        let at = ctx
            .filtered_aliases
            .iter()
            .position(|a| a == "cedar-web")
            .unwrap();
        ctx.table_state.select(Some(0));
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('g')], size).remove(0);
        let ScreenAction::Push(detail) = action else {
            panic!("`g` pushes the detail view itself");
        };
        assert_eq!(detail.name(), "detail");
        assert_eq!(
            ctx.table_state.selected(),
            Some(at),
            "the dashboard follows"
        );
        assert_eq!(
            ctx.view_cache["cedar-web"].owner_block.cursor,
            Some(Stop::Row(fix_key.key.clone()))
        );
        assert!(ctx.status_message.is_none());
        // The detail view holds the keyboard on the Owner block.
        let opened = super::super::detail::DetailScreen::opened_on_owner(
            "cedar-web".to_owned(),
            &fix_key.key,
            &mut ctx,
        );
        assert!(opened.owner_focused());
        // A project the dashboard filter hides still opens, and the table stays.
        ctx.filtered_aliases = vec!["alder-api".to_owned()];
        ctx.table_state.select(Some(0));
        put_cursor_on(&mut ctx, "dune-app", "24");
        let action = keys_on(&mut *screen, &mut ctx, &[KeyCode::Char('g')], size).remove(0);
        assert!(matches!(action, ScreenAction::Push(_)));
        assert_eq!(ctx.table_state.selected(), Some(0));
    }

    #[test]
    fn g_on_a_group_the_block_does_not_list_lands_on_the_tab_top() {
        let mut ctx = fleet_with_folds();
        // holly-pics' archived group is not a stop while its Old debt fold is closed.
        let key = key_of_all(&ctx, "holly-pics", "03");
        let opened = super::super::detail::DetailScreen::opened_on_owner(
            "holly-pics".to_owned(),
            &key,
            &mut ctx,
        );
        assert!(!opened.owner_focused(), "the tab top, focus on the content");
        assert_eq!(ctx.view_cache["holly-pics"].owner_block.cursor, None);
        // An alias with no digest at all opens the same way.
        let none = super::super::detail::DetailScreen::opened_on_owner(
            "alder-api".to_owned(),
            &key,
            &mut ctx,
        );
        assert!(!none.owner_focused());
    }

    fn key_of_all(ctx: &AppContext, alias: &str, phase: &str) -> GroupKey {
        ctx.owner_digests[alias]
            .groups
            .iter()
            .find(|g| g.phase == phase)
            .map(GroupKey::of)
            .expect("a group")
    }

    #[test]
    fn q_from_the_detail_view_returns_to_the_inbox() {
        let mut ctx = inbox_fleet_ctx();
        let mut stack: Vec<Box<dyn Screen>> = vec![Box::new(NormalScreen::new())];
        let ScreenAction::Push(inbox) =
            stack[0].handle_key(KeyCode::Char('i'), KeyModifiers::NONE, &mut ctx)
        else {
            panic!("`i` pushes the inbox");
        };
        stack.push(inbox);
        let size = (120, 40);
        // Move to the third row, then `g`.
        for code in [KeyCode::Char('j'), KeyCode::Char('j'), KeyCode::Char('g')] {
            let _ = render_with(&**stack.last().unwrap(), &ctx, size.0, size.1);
            match stack
                .last_mut()
                .unwrap()
                .handle_key(code, KeyModifiers::NONE, &mut ctx)
            {
                ScreenAction::Push(screen) => stack.push(screen),
                ScreenAction::None => {}
                _ => panic!("unexpected action"),
            }
        }
        assert_eq!(stack.len(), 3);
        assert_eq!(stack[2].name(), "detail");
        let cursor = ctx.inbox_view.cursor.clone();
        // A frame first (the app always draws before the next key), then `q`.
        let _ = render_with(&**stack.last().unwrap(), &ctx, size.0, size.1);
        let action =
            stack
                .last_mut()
                .unwrap()
                .handle_key(KeyCode::Char('q'), KeyModifiers::NONE, &mut ctx);
        assert!(
            matches!(action, ScreenAction::Pop),
            "`q` leaves the detail view"
        );
        stack.pop();
        assert_eq!(stack.last().unwrap().name(), "inbox");
        assert_eq!(
            ctx.inbox_view.cursor, cursor,
            "the inbox cursor did not move"
        );
    }

    #[test]
    fn a_hostile_drilled_in_inbox_has_no_raw_control_cell_and_nothing_past_the_width() {
        let hostile = "a\u{1b}[31m\u{202e}b\u{200b}c\u{7}";
        let long = format!("{hostile}{}", "x".repeat(300));
        let mut ctx = ctx_with_aliases(&[long.as_str()]);
        let mut g = test_group("24", "widget", 6, true, 2, false);
        g.phase_name = long.clone();
        g.file = long.clone();
        for item in &mut g.items {
            item.name = long.clone();
            item.expected = Some(long.clone());
        }
        let mut old = g.clone();
        old.scope = Scope::Archived {
            label: long.clone(),
            rank: 0,
        };
        let mut d = digest(vec![g, old]);
        d.archived.test = 1;
        owe(&mut ctx, &long, d);
        ctx.status_message = Some((
            format!("Cannot open {long}: not readable"),
            std::time::Instant::now(),
        ));
        let key = key_of(&ctx, &long, "24");
        ctx.inbox_view.expanded.insert(key);
        ctx.inbox_view.open_folds.insert(Fold::OldDebt);
        for width in [80u16, 120] {
            let rows = stop_rows(&ctx);
            for line in full_plan(&ctx, &rows, usize::from(width)) {
                if let BodyItem::Extra(line) = line {
                    assert!(
                        line.width() <= usize::from(width),
                        "{width}: {}",
                        line.width()
                    );
                }
            }
            let screen = InboxScreen::new();
            let buffer = draw_screen(&screen, &ctx, (width, 40));
            for cell in buffer.content() {
                assert!(
                    !cell.symbol().chars().any(char::is_control),
                    "{:?}",
                    cell.symbol()
                );
            }
            let text = render_with(&screen, &ctx, width, 40).join("\n");
            assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'));
        }
    }

    // -----------------------------------------------------------------------
    // Phase 38: the triage model in the TUI (D-06, D-08, D-09)
    // -----------------------------------------------------------------------

    /// A Test-lane group of `phase` in workstream `market`, `kind` UAT or
    /// VERIFICATION, with its own file and item names.
    fn market_group(kind: Kind, checks: usize, age: i64) -> OwnerGroup {
        let mut g = group(G {
            lane: Lane::Test,
            kind,
            phase: "43",
            name: "ledger-export",
            checks,
            closes: false,
            age: Some(age),
            stale: false,
        });
        g.workstream = Some("market".to_owned());
        let run = RunCommand {
            verb: RunVerb::VerifyWork,
            phase: Some("43".to_owned()),
            workstream: Some("market".to_owned()),
            role: None,
        };
        g.command = Some(run.to_string());
        g.run = Some(run);
        let tag = if kind == Kind::Uat {
            "UAT"
        } else {
            "VERIFICATION"
        };
        g.file = format!("phases/43/43-{tag}.md");
        g.items = (0..checks)
            .map(|i| item(&format!("{tag} item {i}")))
            .collect();
        g
    }

    /// `inbox_triage_ctx` (default fold of 90 days): `market-app` holds a UAT and a
    /// VERIFICATION of one phase and workstream; `ledger` one group 120 days old and
    /// one 5 days old; `script` one UAT of 51 checks.
    fn inbox_triage_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&["ledger", "market-app", "script"]);
        owe(
            &mut ctx,
            "market-app",
            digest(vec![
                market_group(Kind::Uat, 2, 9),
                market_group(Kind::Verification, 1, 4),
            ]),
        );
        owe(
            &mut ctx,
            "ledger",
            digest(vec![
                test_group("11", "old-checks", 2, false, 120, false),
                test_group("12", "new-checks", 1, false, 5, false),
            ]),
        );
        owe(
            &mut ctx,
            "script",
            digest(vec![test_group("7", "scripted", 51, false, 3, false)]),
        );
        ctx
    }

    fn rows_of(ctx: &AppContext, alias: &str) -> Vec<InboxRow> {
        stop_rows(ctx)
            .into_iter()
            .filter(|row| row.alias == alias)
            .collect()
    }

    #[test]
    fn a_same_phase_pair_is_one_row() {
        let mut ctx = inbox_triage_ctx();
        let rows = rows_of(&ctx, "market-app");
        assert_eq!(rows.len(), 1, "UAT and VERIFICATION are one row");
        assert_eq!(rows[0].src.group.counts.checks, 3);
        assert_eq!(rows[0].src.parts.len(), 2);
        let text = render_inbox_text(&ctx, 120, 40);
        let (_, row) = line_of(&text, "market-app");
        assert!(row.contains("3 checks"), "{row:?}");
        // Space lists each file's items under its own sub-heading.
        ctx.inbox_view.expanded.insert(rows[0].key());
        let text = render_inbox_text(&ctx, 120, 40);
        let at = |needle: &str| line_of(&text, needle).0;
        assert!(at("file phases/43/43-UAT.md") < at("UAT item 0"));
        assert!(at("UAT item 1") < at("file phases/43/43-VERIFICATION.md"));
        assert!(at("file phases/43/43-VERIFICATION.md") < at("VERIFICATION item 0"));
    }

    /// Walking the checks of a merged row that is taller than the body keeps each
    /// selected check on screen with its `expected:` and `why:` lines, and the
    /// row's `run` line with the last one.
    #[test]
    fn a_selected_check_is_on_screen_with_its_detail_lines() {
        let long = |kind: Kind| {
            let mut g = market_group(kind, 5, 4);
            for item in &mut g.items {
                item.expected = Some(format!("{} looks right", item.name));
                item.why_human = Some("only a person can judge it".to_owned());
            }
            g
        };
        let mut ctx = ctx_with_aliases(&["market-app"]);
        owe(
            &mut ctx,
            "market-app",
            digest(vec![long(Kind::Uat), long(Kind::Verification)]),
        );
        let row = stop_rows(&ctx).remove(0);
        for size in [(80, 24), (80, 9), (80, 6)] {
            ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
            ctx.inbox_view.set_sub_stop(None);
            ctx.inbox_view.expanded.insert(row.key());
            ctx.inbox_view.offset = 0;
            let mut screen = InboxScreen::new();
            let stops = owner_block::inbox_sub_stops(&row.src);
            assert_eq!(stops.len(), 12, "two files of five checks");
            let (lines, map) = owner_block::inbox_expansion_lines_mapped(&row.src, 80, 1);
            let lines: Vec<String> = lines.iter().map(line_text).collect();
            for (n, stop) in stops.iter().enumerate() {
                keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j')], size);
                assert_eq!(ctx.inbox_view.sub_stop().as_ref(), Some(stop));
                let text = render_with(&screen, &ctx, size.0, size.1);
                let height = screen.viewport.get();
                let start = map[n].0;
                let end = map.get(n + 1).map_or(lines.len(), |(line, _)| *line);
                let mut block: Vec<&str> = lines[start..end].iter().map(|l| l.trim_end()).collect();
                if n + 1 == stops.len() {
                    block.push("run ");
                }
                for line in block.iter().take(height) {
                    assert!(
                        text.iter().any(|l| l.contains(line)),
                        "{size:?}, stop {n}: {line:?} is not on screen:\n{}",
                        text.join("\n")
                    );
                }
            }
        }
    }

    #[test]
    fn stale_entries_leave_the_lanes_for_the_stale_fold() {
        let mut ctx = inbox_triage_ctx();
        let rows = rows_of(&ctx, "ledger");
        assert_eq!(rows.len(), 1, "only the 5-day row is listed");
        assert_eq!(rows[0].src.group.phase, "12");
        assert!(fleet_folds(&ctx).contains(&Fold::Stale));
        let line = line_text(&fold_line(&ctx, 140).expect("a fold line"));
        assert!(
            line.contains("Stale: 2 checks in 1 phase older than 90 d"),
            "{line:?}"
        );
        // The narrow rung counts checks like Old debt, not phases.
        let narrow = line_text(&fold_line(&ctx, 12).expect("a fold line"));
        assert_eq!(narrow, " \u{25b8} Stale (2)");
        ctx.inbox_view.open_folds.insert(Fold::Stale);
        let rows = rows_of(&ctx, "ledger");
        assert_eq!(rows.len(), 2, "the open fold lists the 120-day row");
        assert_eq!(rows[1].src.group.phase, "11");
        assert_eq!(rows[1].fold, Some(Fold::Stale));
        // The header numbers stay those of the digest.
        let closed = inbox_triage_ctx();
        let mut wide = inbox_triage_ctx();
        wide.config
            .preferences
            .extra
            .insert("owner".to_owned(), serde_json::json!({"fold_days": 3650}));
        assert_eq!(
            render_inbox_text(&closed, 120, 40)[0],
            render_inbox_text(&wide, 120, 40)[0]
        );
        assert!(
            !fleet_folds(&wide).contains(&Fold::Stale),
            "no stale entry, no Stale fold"
        );
    }

    #[test]
    fn a_frame_triages_each_project_twice() {
        use crate::state_reader::owner_items::TRIAGE_CALLS;
        let calls = |projects: usize| {
            let aliases: Vec<String> = (0..projects).map(|n| format!("p{n:02}")).collect();
            let aliases: Vec<&str> = aliases.iter().map(String::as_str).collect();
            let mut ctx = ctx_with_aliases(&aliases);
            for alias in &aliases {
                let groups = vec![
                    test_group("1", "alpha", 1, false, 5, false),
                    test_group("2", "beta", 1, false, 200, true),
                ];
                owe(&mut ctx, alias, digest(groups));
            }
            ctx.inbox_view.open_folds.insert(Fold::Stale);
            let before = TRIAGE_CALLS.with(Cell::get);
            let text = render_inbox_text(&ctx, 120, 40);
            assert!(text.iter().any(|l| l.contains("beta")), "the open fold");
            TRIAGE_CALLS.with(Cell::get) - before
        };
        // The difference leaves out what the selected row costs.
        assert_eq!(calls(10) - calls(5), 2 * 5);
    }

    #[test]
    fn a_scripted_checklist_is_one_row() {
        let ctx = inbox_triage_ctx();
        assert_eq!(rows_of(&ctx, "script").len(), 1);
        let text = render_inbox_text(&ctx, 120, 40);
        assert!(line_of(&text, "script").1.contains("51 checks"));
    }

    #[test]
    fn a_merged_row_refuses_acknowledge() {
        let mut ctx = inbox_triage_ctx();
        ctx.project_states.get_mut("market-app").unwrap().milestone = "v2.0".to_owned();
        put_cursor_on(&mut ctx, "market-app", "43");
        let action =
            InboxScreen::new().handle_key(KeyCode::Char('A'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::None), "no popup");
        assert_eq!(
            status(&ctx),
            "2 files behind this row: press g to pick a file in the Owner block, then A"
        );
        assert!(ctx.owner_ack_busy.is_empty());
    }

    #[test]
    fn g_on_a_merged_row_opens_the_first_file_group() {
        let mut ctx = inbox_triage_ctx();
        put_cursor_on(&mut ctx, "market-app", "43");
        let action =
            InboxScreen::new().handle_key(KeyCode::Char('g'), KeyModifiers::NONE, &mut ctx);
        let ScreenAction::Push(detail) = action else {
            panic!("`g` pushes the detail view");
        };
        assert_eq!(detail.name(), "detail");
        let uat = GroupKey::of(&ctx.owner_digests["market-app"].groups[0]);
        assert_eq!(
            ctx.view_cache["market-app"].owner_block.cursor,
            Some(owner_block::Stop::Row(uat))
        );
    }

    #[test]
    fn v_on_a_merged_row_runs_the_shared_command() {
        let mut ctx = inbox_triage_ctx();
        put_cursor_on(&mut ctx, "market-app", "43");
        let (backend, plan) = recorder();
        press_v(&mut ctx, &plan);
        let opened = backend.opened.lock().unwrap().clone();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, PathBuf::from("/nonexistent/market-app"));
        assert_eq!(
            opened[0].1,
            [
                crate::ui::screens::detail::scrubbed_program(),
                vec!["/gsd-verify-work 43 --ws market".to_owned()]
            ]
            .concat()
        );
    }

    #[test]
    fn y_on_a_merged_row_copies_the_entry_checklist() {
        let mut ctx = inbox_triage_ctx();
        put_cursor_on(&mut ctx, "market-app", "43");
        owner_actions::force_clipboard(Some(wayland_probes()));
        let _ = press_y(&mut ctx);
        let entry = owner_block::entry_for(
            &ctx.owner_digests["market-app"],
            &rows_of(&ctx, "market-app")[0].src.key,
            90,
        )
        .expect("the entry");
        let mut want = crate::inbox::entry_checklist(
            "market-app",
            crate::state_reader::phase_num::PhaseIdConvention::Legacy,
            &entry,
        )
        .join("\n");
        want.push('\n');
        let ran = owner_actions::seam_ran();
        assert_eq!(ran.last().expect("a copy").1, want);
        assert!(want.contains("file 43-UAT.md") && want.contains("file 43-VERIFICATION.md"));
        owner_actions::force_clipboard(None);
        // `o` keeps its refusal.
        let action =
            InboxScreen::new().handle_key(KeyCode::Char('o'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(
            status(&ctx),
            "2 files behind this row: expand it and press Enter on a file line"
        );
    }

    #[test]
    fn y_on_the_stale_fold_says_why_not() {
        let mut ctx = inbox_triage_ctx();
        let mut screen = InboxScreen::new();
        screen.handle_key(KeyCode::End, KeyModifiers::NONE, &mut ctx);
        assert_eq!(sub_cursor(&ctx), Some(Fold::Stale));
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(
            status(&ctx),
            "Nothing to copy: open Stale and copy one phase"
        );
    }

    #[test]
    fn a_merge_appearing_keeps_the_cursor_on_its_row() {
        let mut ctx = ctx_with_aliases(&["market-app"]);
        owe(
            &mut ctx,
            "market-app",
            digest(vec![market_group(Kind::Uat, 2, 9)]),
        );
        put_cursor_on(&mut ctx, "market-app", "43");
        owe(
            &mut ctx,
            "market-app",
            digest(vec![
                market_group(Kind::Uat, 2, 9),
                market_group(Kind::Verification, 1, 4),
            ]),
        );
        reanchor(&mut ctx);
        let rows = stop_rows(&ctx);
        assert_eq!(rows.len(), 1);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[0].key())));
        // And back: the merge vanishes, the cursor rests on the row that took its index.
        owe(
            &mut ctx,
            "market-app",
            digest(vec![market_group(Kind::Uat, 2, 9)]),
        );
        reanchor(&mut ctx);
        let rows = stop_rows(&ctx);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[0].key())));
    }

    /// Every permutation of `items` (Heap's algorithm).
    fn permutations<T: Clone>(items: &mut Vec<T>, k: usize, out: &mut Vec<Vec<T>>) {
        if k <= 1 {
            out.push(items.clone());
            return;
        }
        for i in 0..k {
            permutations(items, k - 1, out);
            let swap = if k.is_multiple_of(2) { i } else { 0 };
            items.swap(swap, k - 1);
        }
    }

    #[test]
    fn a_partly_folded_blocked_phase_is_one_row() {
        let blocked = |kind: Kind, file: &str, age: i64| {
            let mut g = group(G {
                lane: Lane::Blocked,
                kind,
                phase: "23",
                name: "store-listing",
                checks: 0,
                closes: false,
                age: Some(age),
                stale: false,
            });
            g.file = file.to_owned();
            g.items = vec![item("a")];
            g
        };
        let d = digest(vec![
            blocked(Kind::Uat, "phases/23/23-UAT.md", 3),
            blocked(Kind::Checkpoint, "phases/23/.continue-here.md", 200),
        ]);
        let (lane, stale) = owner_block::inbox_sources(&d, 90);
        let keys: Vec<_> = lane.iter().chain(stale.iter()).map(|s| &s.key).collect();
        assert_eq!(keys.len(), 1, "one aggregate row for the phase: {keys:?}");
        // The newest sibling decides the placement: the fresh file keeps it in the lane.
        assert_eq!(lane.len(), 1);
        assert_eq!(lane[0].files.len(), 2);
    }

    #[test]
    fn inbox_sources_sort_is_total() {
        let mut stale_a = test_group("11", "old-a", 2, false, 120, false);
        stale_a.file = "phases/11/11-UAT.md".to_owned();
        let stale_b = test_group("13", "old-b", 1, false, 130, false);
        let mut groups = vec![
            market_group(Kind::Uat, 2, 9),
            market_group(Kind::Verification, 1, 4),
            test_group("44", "fresh", 1, false, 3, false),
            stale_a,
            stale_b,
        ];
        let mut all = Vec::new();
        let n = groups.len();
        permutations(&mut groups, n, &mut all);
        assert_eq!(all.len(), 120);
        let listing = |groups: Vec<OwnerGroup>| {
            let mut ctx = ctx_with_aliases(&["market-app"]);
            owe(&mut ctx, "market-app", digest(groups));
            ctx.inbox_view.open_folds.insert(Fold::Stale);
            stop_rows(&ctx)
                .iter()
                .map(|row| format!("{:?}", row.src.key))
                .collect::<Vec<_>>()
        };
        let first = listing(all[0].clone());
        assert_eq!(first.len(), 4, "merged row, fresh row, two stale rows");
        for perm in all {
            assert_eq!(listing(perm), first);
        }
    }

    #[test]
    fn the_checks_column_lines_up() {
        let mut ctx = ctx_with_aliases(&["p-one", "p-two", "p-twelve", "p-many"]);
        for (alias, checks, phase) in [
            ("p-one", 1, "1"),
            ("p-two", 2, "2"),
            ("p-twelve", 12, "3"),
            ("p-many", 120, "4"),
        ] {
            owe(
                &mut ctx,
                alias,
                digest(vec![test_group(phase, "counted", checks, false, 3, false)]),
            );
        }
        let text = render_inbox_text(&ctx, 140, 40);
        assert!(text.iter().any(|l| l.contains("120 checks")), "uncut");
        // The digit before the unit sits in one column for every row.
        let digit_x = |alias: &str, unit: &str| {
            let (_, line) = line_of(&text, alias);
            line[..line.find(unit).unwrap()].chars().count() - 1
        };
        let xs: Vec<usize> = [
            ("p-one", " check "),
            ("p-two", " checks"),
            ("p-twelve", " checks"),
        ]
        .iter()
        .map(|(a, u)| digit_x(a, u))
        .collect();
        assert!(xs.iter().all(|x| *x == xs[0]), "{xs:?}");
        // `120 checks` pushes its digits left of the others, unit-aligned: the
        // unit's first letter is in the same column on every row.
        let unit_x = |alias: &str, unit: &str| {
            let (_, line) = line_of(&text, alias);
            line[..line.find(unit).unwrap()].chars().count()
        };
        assert_eq!(unit_x("p-one", " check "), unit_x("p-many", " checks"));
        // The `checks` head ends where the cells end.
        let (_, head) = line_of(&text, "checks  ");
        let head_end = head[..head.find("checks").unwrap()].chars().count() + "checks".len();
        let many_end = unit_x("p-many", " checks") + " checks".len();
        assert_eq!(head_end, many_end, "{head:?}");
    }

    /// Whether the buffer cell at `(x, y)` is drawn DIM.
    fn dim_at(buffer: &ratatui::buffer::Buffer, x: usize, y: usize) -> bool {
        buffer
            .cell((x as u16, y as u16))
            .expect("cell")
            .style()
            .add_modifier
            .contains(Modifier::DIM)
    }

    /// `inbox_triage_ctx` plus `fix-labels`, a FIX row whose phrase and two labels
    /// compete for the phrase column, with the Stale fold open: the 38-UI-REVIEW
    /// fix 3 fleet.
    fn narrow_extras_ctx() -> AppContext {
        let mut ctx = inbox_triage_ctx();
        let mut fix = group(G {
            lane: Lane::Fix,
            kind: Kind::Verification,
            phase: "21",
            name: "settlement-ledger-export",
            checks: 2,
            closes: false,
            age: Some(6),
            stale: false,
        });
        fix.counts.failed = 1;
        fix.counts.gaps = 1;
        fix.items[0].name = "approve the layout".to_owned();
        fix.items[1].name = "bug resolved in 41".to_owned();
        ctx.config.projects.insert(
            "fix-labels".to_owned(),
            ctx.config.projects["ledger"].clone(),
        );
        owe(&mut ctx, "fix-labels", digest(vec![fix]));
        ctx.inbox_view.open_folds.insert(Fold::Stale);
        ctx
    }

    #[test]
    fn extras_stay_whole_at_80_and_100_columns() {
        // A cut label (`4 deci`, `1 looks res`) says nothing: every fragment of a
        // label on a row is the whole label.
        let no_cut_label = |row: &str| {
            for label in ["decision?", "looks resolved", "files"] {
                for n in 2..label.len() {
                    let stub = format!("{}\u{2026}", &label[..n]);
                    assert!(!row.contains(&stub), "{label:?} cut in {row:?}");
                }
            }
        };
        for (w, h) in [(80u16, 24u16), (100, 30)] {
            let ctx = narrow_extras_ctx();
            let text = render_inbox_text(&ctx, w, h);
            let all = text.join("\n");
            for line in &text {
                assert!(line.chars().count() <= w as usize, "{w}: {line:?}");
                no_cut_label(line);
            }
            // The merged row keeps `2 files` whole, its age on the age column.
            let (_, merged) = line_of(&text, "market-");
            assert!(merged.contains("3 checks  2 files"), "{w}: {merged:?}");
            let age_x = |row: &str, age: &str| row[..row.find(age).unwrap()].chars().count();
            let (_, fix) = line_of(&text, "fix-lab");
            assert_eq!(age_x(merged, "4 d"), age_x(fix, "6 d"), "{w}:\n{all}");
            assert!(fix.contains("1 failed check"), "{w}: {fix:?}");
            // The open Stale fold lists its row and the fold line stays pinned.
            assert!(
                line_of(&text, "ph 11").1.contains("2 checks"),
                "{w}:\n{all}"
            );
            assert!(all.contains("\u{25be} Stale"), "{w}:\n{all}");
            if w >= 100 {
                // One label whole, the dropped one traced by ` · …`.
                assert!(fix.contains("1 decision? \u{b7} \u{2026}"), "{fix:?}");
                let buffer = draw(&ctx, w, h);
                let (y, _) = line_of(&text, "fix-lab");
                let x = fix[..fix.find("1 decision?").unwrap()].chars().count();
                assert!(dim_at(&buffer, x, y), "the label count is DIM");
            }
        }
        // With room for both, both labels show and no trace is drawn.
        let text = render_inbox_text(&narrow_extras_ctx(), 140, 30);
        let (_, fix) = line_of(&text, "fix-lab");
        assert!(
            fix.contains("1 failed check, 1 gap  1 decision? \u{b7} 1 looks resolved"),
            "{fix:?}"
        );
    }

    #[test]
    fn labels_are_dim_and_never_move_a_row() {
        let build = |names: [&str; 2]| {
            let mut ctx = ctx_with_aliases(&["lab-a", "lab-b"]);
            let mut a = test_group("5", "labels", 2, false, 4, false);
            a.items[0].name = names[0].to_owned();
            a.items[1].name = names[1].to_owned();
            owe(&mut ctx, "lab-a", digest(vec![a]));
            owe(
                &mut ctx,
                "lab-b",
                digest(vec![test_group("6", "plain", 1, false, 9, false)]),
            );
            ctx
        };
        let plain = build(["first check", "second check"]);
        let mut labeled = build(["approve the layout", "bug resolved in 41"]);
        let key_rows = |ctx: &AppContext| {
            stop_rows(ctx)
                .iter()
                .map(|r| {
                    (
                        r.alias.clone(),
                        r.section,
                        r.src.group.counts.checks,
                        r.fold,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            key_rows(&plain),
            key_rows(&labeled),
            "labels never move a row"
        );
        let text = render_inbox_text(&labeled, 120, 40);
        let (y, row) = line_of(&text, "lab-a");
        assert!(
            row.contains("1 decision? \u{b7} 1 looks resolved"),
            "{row:?}"
        );
        let buffer = draw(&labeled, 120, 40);
        let x = row[..row.find("1 decision?").unwrap()].chars().count();
        assert!(dim_at(&buffer, x, y), "the label count is DIM");
        assert!(!render_inbox_text(&plain, 120, 40)[y].contains("decision?"));
        // An expanded item line ends in its DIM `(label)`.
        let key = rows_of(&labeled, "lab-a")[0].key();
        labeled.inbox_view.expanded.insert(key);
        let text = render_inbox_text(&labeled, 120, 40);
        let (y, line) = line_of(&text, "approve the layout");
        assert!(line.trim_end().ends_with("(decision?)"), "{line:?}");
        let buffer = draw(&labeled, 120, 40);
        let x = line.find("(decision?)").unwrap();
        assert!(dim_at(&buffer, line[..x].chars().count(), y));
        assert!(line_of(&text, "bug resolved in 41")
            .1
            .trim_end()
            .ends_with("(looks resolved)"));
    }

    // ── The item sub-cursor (39-02, D-04) ───────────────────────────────────

    use crate::ui::screens::owner_settle::test_support::{fixture_ctx, temp_fixture};

    /// A context over a throwaway copy of fixture `name`, registered as `alias`.
    fn walk_ctx(name: &str, alias: &str) -> (tempfile::TempDir, AppContext) {
        let (dir, root) = temp_fixture(name);
        let ctx = fixture_ctx(&root, alias);
        (dir, ctx)
    }

    fn item_of(ctx: &AppContext) -> Option<String> {
        ctx.inbox_view.item_cursor.clone()
    }

    fn describe(action: &ScreenAction) -> String {
        match action {
            ScreenAction::None => "none".to_owned(),
            ScreenAction::Pop => "pop".to_owned(),
            ScreenAction::Push(screen) => format!("push {}", screen.name()),
            ScreenAction::Replace(screen) => format!("replace {}", screen.name()),
            ScreenAction::WriteOsc52(sequence) => format!("osc52 {sequence}"),
            _ => "other".to_owned(),
        }
    }

    #[test]
    fn item_walk_visits_the_drawn_items_in_order() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let first = stop_rows(&ctx).remove(0);
        assert_eq!(first.src.group.phase, "01");
        let mut screen = InboxScreen::new();
        let press = |screen: &mut InboxScreen, ctx: &mut AppContext, code| {
            screen.handle_key(code, KeyModifiers::NONE, ctx);
        };
        press(&mut screen, &mut ctx, KeyCode::Char(' '));
        for n in 1..=5 {
            press(&mut screen, &mut ctx, KeyCode::Char('j'));
            assert_eq!(item_of(&ctx), Some(format!("01-UAT.md#{n}")));
            assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(first.key())));
        }
        // The sixth `j` lands on the row's `file PATH` line (quick 261118-u4e), a
        // sub-stop of its own: the file cursor is set, the item cursor is not.
        press(&mut screen, &mut ctx, KeyCode::Char('j'));
        let file = ".planning/phases/01-pricing/01-UAT.md".to_owned();
        assert_eq!(item_of(&ctx), None);
        assert_eq!(ctx.inbox_view.file_cursor.as_deref(), Some(file.as_str()));
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(first.key())));
        // The seventh leaves for the next row (the 6th and 7th checks are only
        // reachable through the phase-level `x`).
        press(&mut screen, &mut ctx, KeyCode::Char('j'));
        assert_eq!(item_of(&ctx), None);
        assert_eq!(ctx.inbox_view.file_cursor, None);
        assert_ne!(ctx.inbox_view.cursor, Some(InboxStop::Row(first.key())));
        // `k` from there lands on the expanded row's last sub-stop, its file
        // line, and `k` again on the last drawn item.
        press(&mut screen, &mut ctx, KeyCode::Char('k'));
        assert_eq!(item_of(&ctx), None);
        assert_eq!(ctx.inbox_view.file_cursor.as_deref(), Some(file.as_str()));
        press(&mut screen, &mut ctx, KeyCode::Char('k'));
        assert_eq!(item_of(&ctx), Some("01-UAT.md#5".to_owned()));
        assert_eq!(ctx.inbox_view.file_cursor, None);
        // From the first item `k` goes to its own row, and `k` again leaves up.
        for _ in 0..4 {
            press(&mut screen, &mut ctx, KeyCode::Up);
        }
        assert_eq!(item_of(&ctx), Some("01-UAT.md#1".to_owned()));
        press(&mut screen, &mut ctx, KeyCode::Char('k'));
        assert_eq!(item_of(&ctx), None);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(first.key())));
        // Home, End, PgUp, PgDn clear an item; so does Space on the item line
        // (Enter opens the file there instead, quick 261118-u4e).
        for code in [
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
        ] {
            ctx.inbox_view.cursor = Some(InboxStop::Row(first.key()));
            ctx.inbox_view.item_cursor = Some("01-UAT.md#2".to_owned());
            press(&mut screen, &mut ctx, code);
            assert_eq!(item_of(&ctx), None, "{code:?}");
            ctx.inbox_view.cursor = Some(InboxStop::Row(first.key()));
            ctx.inbox_view
                .set_sub_stop(Some(SubStop::File(file.clone())));
            press(&mut screen, &mut ctx, code);
            assert_eq!(ctx.inbox_view.file_cursor, None, "{code:?}");
        }
        ctx.inbox_view.cursor = Some(InboxStop::Row(first.key()));
        ctx.inbox_view.cursor_index = 0;
        ctx.inbox_view.item_cursor = Some("01-UAT.md#2".to_owned());
        press(&mut screen, &mut ctx, KeyCode::Char(' '));
        assert_eq!(item_of(&ctx), None);
        assert!(!ctx.inbox_view.expanded.contains(&first.key()));
    }

    #[test]
    fn item_walk_crosses_empty_and_collapsed_rows() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let rows = stop_rows(&ctx);
        assert!(rows.len() >= 2);
        let mut screen = InboxScreen::new();
        // Collapsed: row to row, no item.
        screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[1].key())));
        assert_eq!(item_of(&ctx), None);
        // Expanded but without a drawn check: its `file PATH` line is its only
        // sub-stop (quick 261118-u4e), then the walk moves on, both ways.
        let digest = ctx.owner_digests.get_mut("pricing-app").unwrap();
        for group in &mut digest.groups {
            if group.phase == rows[1].src.group.phase && group.lane == rows[1].src.group.lane {
                group.items.clear();
            }
        }
        let rows = stop_rows(&ctx);
        ctx.inbox_view.expanded.insert(rows[1].key());
        assert!(owner_block::inbox_item_ids(&rows[1].src).is_empty());
        ctx.inbox_view.cursor = Some(InboxStop::Row(rows[1].key()));
        ctx.inbox_view.cursor_index = 1;
        screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[1].key())));
        assert!(ctx.inbox_view.file_cursor.is_some());
        screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(ctx.inbox_view.cursor_index, 2.min(rows.len() - 1));
        assert_eq!(ctx.inbox_view.sub_stop(), None);
        screen.handle_key(KeyCode::Char('k'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[1].key())));
        assert!(
            ctx.inbox_view.file_cursor.is_some(),
            "lands on the file line"
        );
        screen.handle_key(KeyCode::Char('k'), KeyModifiers::NONE, &mut ctx);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(rows[1].key())));
        assert_eq!(ctx.inbox_view.sub_stop(), None, "then the row itself");
    }

    #[test]
    fn merged_rows_walk_parts_in_order() {
        let (_dir, mut ctx) = walk_ctx("same-phase-merge", "market-app");
        let merged = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.parts.len() > 1)
            .expect("a merged row");
        let want = owner_block::inbox_sub_stops(&merged.src);
        let items = owner_block::inbox_item_ids(&merged.src);
        assert!(items.len() >= 2, "{items:?}");
        // The ids come part by part, each file's own.
        let files: Vec<&str> = items
            .iter()
            .map(|id| id.split('#').next().unwrap())
            .collect();
        assert!(
            files.iter().any(|f| f.contains("UAT"))
                && files.iter().any(|f| f.contains("VERIFICATION"))
        );
        // Each part's file line comes before that part's checks (I-1).
        assert!(matches!(&want[0], SubStop::File(f) if f.contains("UAT")));
        assert!(want
            .iter()
            .any(|s| matches!(s, SubStop::File(f) if f.contains("VERIFICATION"))));
        ctx.inbox_view.cursor = Some(InboxStop::Row(merged.key()));
        ctx.inbox_view.expanded.insert(merged.key());
        let mut screen = InboxScreen::new();
        let mut seen = Vec::new();
        for _ in 0..want.len() {
            screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
            seen.push(ctx.inbox_view.sub_stop().expect("a sub-stop"));
        }
        assert_eq!(seen, want);
    }

    /// What a row key left behind: the action, the status line, the commands `v`
    /// ran, what reached the clipboard seam, and the cursor.
    type RowKeyOutcome = (
        String,
        String,
        Vec<String>,
        Vec<(crate::clipboard::Tool, String, usize)>,
        Option<InboxStop>,
    );

    /// Press `code` on the expanded first row of a fresh context, with the
    /// sub-cursor on `sub`, or on the row itself.
    fn row_key_outcome(code: char, sub: Option<SubStop>) -> RowKeyOutcome {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        ctx.inbox_view.set_sub_stop(sub);
        owner_actions::force_clipboard(Some(wayland_probes()));
        let mut screen = InboxScreen::new();
        let mut ran: Vec<String> = Vec::new();
        let action = if code == 'v' {
            screen.run_key(&mut ctx, &mut |run| {
                ran.push(format!("{} in {}", run.command, run.alias));
                "ran".to_owned()
            })
        } else {
            screen.handle_key(KeyCode::Char(code), KeyModifiers::NONE, &mut ctx)
        };
        let seam = owner_actions::seam_ran();
        owner_actions::force_clipboard(None);
        (
            describe(&action),
            status(&ctx),
            ran,
            seam,
            ctx.inbox_view.cursor.clone(),
        )
    }

    /// Every row key does the same on the sub-stop `sub` as on its row.
    fn row_keys_act_on_the_parent_from(sub: &SubStop) {
        for code in ['v', 'o', 'A', 'y', 'g', 'x'] {
            let on_row = row_key_outcome(code, None);
            assert_eq!(on_row, row_key_outcome(code, Some(sub.clone())), "{code}");
            let did_something = on_row.0 != "none"
                || !on_row.1.is_empty()
                || !on_row.2.is_empty()
                || !on_row.3.is_empty();
            assert!(did_something, "{code} did something");
        }
    }

    /// D-04: on an item line `v`, `o`, `A`, `y`, `g` and `x` act on the parent group
    /// exactly as on the row: same action, same status, same seam record.
    #[test]
    fn row_keys_on_an_item_act_on_the_parent() {
        row_keys_act_on_the_parent_from(&SubStop::Item("01-UAT.md#2".to_owned()));
    }

    #[test]
    fn the_inbox_item_highlight_changes_no_text() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        let screen = InboxScreen::new();
        let on_row = draw_screen(&screen, &ctx, (100, 30));
        ctx.inbox_view.item_cursor = Some("01-UAT.md#2".to_owned());
        let on_item = draw_screen(&screen, &ctx, (100, 30));
        let rows = |buffer: &ratatui::buffer::Buffer, y: u16| -> String {
            (0..100)
                .map(|x| buffer[(x, y)].symbol().to_owned())
                .collect()
        };
        let mut row_y = None;
        // The footer (the last row) names the selected line's keys: it is the one
        // row that may differ in text.
        for y in 0..29u16 {
            let (a, b) = (rows(&on_row, y), rows(&on_item, y));
            if a != b {
                // Only the row's `> ` gutter differs.
                assert_eq!(
                    a.chars().skip(2).collect::<String>(),
                    b.chars().skip(2).collect::<String>(),
                    "line {y}"
                );
                row_y = Some(y);
            }
        }
        let row_y = row_y.expect("the row line lost its gutter");
        assert!(on_row[(0, row_y)].symbol() == ">" && on_item[(0, row_y)].symbol() == " ");
        // The item line is the one whose cells are Cyan and BOLD.
        let cyan: Vec<u16> = (0..30u16)
            .filter(|y| {
                *y != row_y
                    && on_item[(8, *y)].fg == Color::Cyan
                    && on_item[(8, *y)]
                        .modifier
                        .contains(ratatui::style::Modifier::BOLD)
            })
            .collect();
        assert_eq!(
            cyan.len(),
            1,
            "exactly one item line is highlighted: {cyan:?}"
        );
        assert_ne!(on_item[(0, cyan[0])].symbol(), ">", "no gutter on an item");
        assert_ne!(
            on_item[(8, row_y)].fg,
            Color::Cyan,
            "the row is not highlighted"
        );
    }

    #[test]
    fn the_selected_item_stays_in_view() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        let mut screen = InboxScreen::new();
        // A short terminal: the header, a few body rows and the pinned footer.
        let (w, h) = (100, 12);
        for n in 1..=5 {
            let _ = render_with(&screen, &ctx, w, h);
            screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
            let text = render_with(&screen, &ctx, w, h);
            let name = format!("01-UAT.md#{n}");
            assert_eq!(item_of(&ctx), Some(name));
            let buffer = draw_screen(&screen, &ctx, (w, h));
            let highlighted = (0..h).any(|y| {
                buffer[(8, y)].fg == Color::Cyan && y != 0 && !text[usize::from(y)].starts_with('>')
            });
            assert!(highlighted, "item {n} is on screen:\n{}", text.join("\n"));
        }
    }

    /// Quick 261118-u4e (I-2, I-5): Enter on a selected check line opens the
    /// read-only viewer on that check's heading, marked in the gutter and in
    /// REVERSED+BOLD, and the inbox keeps its cursor, sub-cursor and expansion.
    #[test]
    fn enter_on_a_check_line_opens_the_viewer_at_that_check() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        let keys = [KeyCode::Char(' '), KeyCode::Char('j'), KeyCode::Char('j')];
        keys_on(&mut screen, &mut ctx, &keys, size);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(item_of(&ctx), Some("01-UAT.md#3".to_owned()));
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size).remove(0);
        let ScreenAction::Push(mut viewer) = action else {
            panic!(
                "Enter on a check line pushes the viewer, got {}",
                describe(&action)
            );
        };
        assert_eq!(viewer.name(), "owner_file_view");
        assert!(ctx.status_message.is_none(), "opening shows no message");
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("backend");
        terminal
            .draw(|frame| viewer.render(frame, frame.area(), &ctx))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let text: Vec<String> = (0..24u16)
            .map(|y| {
                (0..80u16)
                    .map(|x| buffer[(x, y)].symbol().to_owned())
                    .collect()
            })
            .collect();
        let (y, line) = line_of(&text, "3. Review the export screen");
        let marked = format!(
            "{} 3. Review the export screen",
            crate::ui::glyphs::POINTER_RIGHT
        );
        assert!(line.contains(&marked), "{line:?}");
        let x = u16::try_from(line.chars().position(|c| c == '3').unwrap()).unwrap();
        let cell = &buffer[(x, u16::try_from(y).unwrap())];
        assert!(
            cell.modifier.contains(ratatui::style::Modifier::REVERSED),
            "{cell:?}"
        );
        assert!(
            cell.modifier.contains(ratatui::style::Modifier::BOLD),
            "{cell:?}"
        );
        let back = viewer.handle_key(KeyCode::Esc, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(back, ScreenAction::Pop));
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(row.key())));
        assert_eq!(item_of(&ctx), Some("01-UAT.md#3".to_owned()));
        assert!(ctx.inbox_view.expanded.contains(&row.key()));
    }

    /// The viewer drawn at 80x24, as rows of text.
    fn viewer_rows(viewer: &dyn Screen, ctx: &AppContext) -> Vec<String> {
        render_with(viewer, ctx, 80, 24)
    }

    /// Quick 261118-u4e (I-1, I-2): the sixth `j` selects the `file PATH` line and
    /// Enter opens that file marked on the group's first check.
    #[test]
    fn enter_on_a_file_line_opens_the_file_at_the_groups_first_check() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char(' ')], size);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j'); 6], size);
        assert_eq!(item_of(&ctx), None);
        assert!(ctx.inbox_view.file_cursor.is_some());
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size).remove(0);
        let ScreenAction::Push(viewer) = action else {
            panic!(
                "Enter on a file line pushes the viewer, got {}",
                describe(&action)
            );
        };
        assert_eq!(viewer.name(), "owner_file_view");
        let text = viewer_rows(&*viewer, &ctx);
        let marker = crate::ui::glyphs::POINTER_RIGHT;
        let (_, line) = line_of(&text, "1. Owner decision: trial length");
        assert!(
            line.contains(&format!("{marker} 1. Owner decision")),
            "{line:?}"
        );
        assert_eq!(text.iter().filter(|l| l.contains(marker)).count(), 1);
        // Nothing changed in the inbox.
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(row.key())));
        assert!(ctx.inbox_view.file_cursor.is_some());
        assert!(ctx.inbox_view.expanded.contains(&row.key()));
        // Space on the file line still collapses the group.
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char(' ')], size);
        assert!(!ctx.inbox_view.expanded.contains(&row.key()));
        assert_eq!(ctx.inbox_view.sub_stop(), None);
    }

    /// Merged rows draw each file before its checks; Enter on the second file
    /// line opens the VERIFICATION file.
    #[test]
    fn enter_on_a_merged_rows_second_file_line_opens_that_file() {
        let (_dir, mut ctx) = walk_ctx("same-phase-merge", "market-app");
        let merged = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.parts.len() > 1)
            .expect("a merged row");
        ctx.inbox_view.cursor = Some(InboxStop::Row(merged.key()));
        ctx.inbox_view.expanded.insert(merged.key());
        let stops = owner_block::inbox_sub_stops(&merged.src);
        let second = stops
            .iter()
            .position(|s| matches!(s, SubStop::File(f) if f.contains("VERIFICATION")))
            .expect("the second file line");
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(
            &mut screen,
            &mut ctx,
            &vec![KeyCode::Char('j'); second + 1],
            size,
        );
        assert!(ctx
            .inbox_view
            .file_cursor
            .as_deref()
            .is_some_and(|f| f.contains("VERIFICATION")));
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size).remove(0);
        let ScreenAction::Push(viewer) = action else {
            panic!("pushes the viewer, got {}", describe(&action));
        };
        let text = render_with(&*viewer, &ctx, 120, 24);
        assert!(text[0].contains("43-VERIFICATION.md"), "{}", text[0]);
    }

    /// Selecting a file line only re-styles that line.
    #[test]
    fn a_selected_file_line_changes_no_text_and_stays_in_view() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        let mut screen = InboxScreen::new();
        let (w, h) = (100u16, 30u16);
        let draw = |screen: &InboxScreen, ctx: &AppContext| {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("backend");
            terminal
                .draw(|frame| screen.render(frame, frame.area(), ctx))
                .expect("draw");
            terminal.backend().buffer().clone()
        };
        let rows = |buffer: &ratatui::buffer::Buffer| -> Vec<String> {
            (0..h)
                .map(|y| (0..w).map(|x| buffer[(x, y)].symbol().to_owned()).collect())
                .collect()
        };
        let on_row = draw(&screen, &ctx);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j'); 6], (w, h));
        assert!(ctx.inbox_view.file_cursor.is_some());
        let on_file = draw(&screen, &ctx);
        let (before, after) = (rows(&on_row), rows(&on_file));
        // The footer (the last row) names the selected line's keys, so it may differ.
        let body = usize::from(h) - 1;
        for (y, (a, b)) in before.iter().zip(&after).enumerate().take(body) {
            let skip = if a == b { 0 } else { 2 };
            assert_eq!(
                a.chars().skip(skip).collect::<String>(),
                b.chars().skip(skip).collect::<String>(),
                "line {y}"
            );
        }
        let cyan: Vec<usize> = (0..usize::from(h))
            .filter(|y| {
                let cell = &on_file[(8, u16::try_from(*y).unwrap())];
                cell.fg == Color::Cyan && cell.modifier.contains(ratatui::style::Modifier::BOLD)
            })
            .collect();
        assert_eq!(cyan.len(), 1, "one highlighted line: {cyan:?}");
        assert!(
            after[cyan[0]].contains("file .planning/phases/01-pricing/01-UAT.md"),
            "{}",
            after[cyan[0]]
        );
        assert!(!after[cyan[0]].starts_with('>'), "no gutter on a sub-stop");
        // A short terminal keeps the selected file line in view.
        let (w, h) = (100u16, 12u16);
        let mut short = InboxScreen::new();
        let mut ctx2 = walk_ctx("heuristic-labels", "pricing-app");
        let row2 = stop_rows(&ctx2.1).remove(0);
        ctx2.1.inbox_view.cursor = Some(InboxStop::Row(row2.key()));
        ctx2.1.inbox_view.expanded.insert(row2.key());
        keys_on(&mut short, &mut ctx2.1, &[KeyCode::Char('j'); 6], (w, h));
        let text = render_with(&short, &ctx2.1, w, h);
        assert!(
            text.iter()
                .any(|l| l.contains("file .planning/phases/01-pricing")),
            "{text:#?}"
        );
    }

    /// `v o A y g` and `x` on a file line act on the parent row, as on a check.
    #[test]
    fn row_keys_on_a_file_line_act_on_the_parent() {
        let (_dir, ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        let file = owner_block::inbox_sub_stops(&row.src).pop();
        let Some(file @ SubStop::File(_)) = file else {
            panic!("the last stop is the file line: {file:?}");
        };
        row_keys_act_on_the_parent_from(&file);
    }

    /// A refresh that drops the file, or a collapse, clears the file cursor.
    #[test]
    fn a_vanished_file_line_falls_back_to_its_row() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        let file = row.src.files[0].clone();
        ctx.inbox_view.set_sub_stop(Some(SubStop::File(file)));
        reanchor(&mut ctx);
        assert!(ctx.inbox_view.file_cursor.is_some(), "a refresh keeps it");
        ctx.inbox_view
            .set_sub_stop(Some(SubStop::File("gone.md".to_owned())));
        reanchor(&mut ctx);
        assert_eq!(ctx.inbox_view.file_cursor, None);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(row.key())));
        ctx.inbox_view
            .set_sub_stop(Some(SubStop::File(row.src.files[0].clone())));
        ctx.inbox_view.expanded.remove(&row.key());
        reanchor(&mut ctx);
        assert_eq!(ctx.inbox_view.file_cursor, None);
    }

    #[test]
    fn a_vanished_item_falls_back_to_its_row() {
        let (_dir, mut ctx) = walk_ctx("heuristic-labels", "pricing-app");
        let row = stop_rows(&ctx).remove(0);
        ctx.inbox_view.cursor = Some(InboxStop::Row(row.key()));
        ctx.inbox_view.expanded.insert(row.key());
        let mut screen = InboxScreen::new();
        for _ in 0..3 {
            screen.handle_key(KeyCode::Char('j'), KeyModifiers::NONE, &mut ctx);
        }
        assert_eq!(item_of(&ctx), Some("01-UAT.md#3".to_owned()));
        // A refresh that keeps the item keeps it.
        reanchor(&mut ctx);
        assert_eq!(item_of(&ctx), Some("01-UAT.md#3".to_owned()));
        // A refresh that drops it: the cursor stays on the row and `x` settles it.
        for group in &mut ctx.owner_digests.get_mut("pricing-app").unwrap().groups {
            group.items.retain(|i| i.id != "01-UAT.md#3");
        }
        reanchor(&mut ctx);
        assert_eq!(item_of(&ctx), None);
        assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(row.key())));
        // A collapse removes it as well.
        ctx.inbox_view.item_cursor = Some("01-UAT.md#2".to_owned());
        ctx.inbox_view.expanded.remove(&row.key());
        reanchor(&mut ctx);
        assert_eq!(item_of(&ctx), None);
    }

    // ── Row action footer and hotkeys (quick 261119-f5b) ───────────────────────

    use crate::ui::screens::owner_row_actions::{
        self as row_actions, fixture, ActionId, Availability,
    };

    /// A context over the row-action fixture digest: every lane listed, both folds
    /// open, a project path that is not on disk (nothing launches).
    fn actions_ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&[fixture::ALIAS]);
        fixture::known_milestone(&mut ctx, fixture::ALIAS);
        owe(&mut ctx, fixture::ALIAS, fixture::digest());
        ctx.inbox_view.filter = LaneFilter::All;
        ctx.inbox_view.open_folds.insert(Fold::OldDebt);
        ctx.inbox_view.open_folds.insert(Fold::Acknowledged);
        ctx
    }

    /// Put the cursor on `row`, expanded or not, and on `sub` when given.
    fn park(ctx: &mut AppContext, row: &InboxRow, expanded: bool, sub: Option<SubStop>) {
        let rows = stop_rows(ctx);
        let at = rows.iter().position(|r| r.key() == row.key()).expect("row");
        set_cursor(ctx, &rows, at);
        if expanded {
            ctx.inbox_view.expanded.insert(row.key());
        } else {
            ctx.inbox_view.expanded.remove(&row.key());
        }
        ctx.inbox_view.set_sub_stop(sub);
    }

    /// The `[key]` tokens a footer draws, in order.
    fn drawn_keys(footer: &str) -> Vec<String> {
        let mut keys = Vec::new();
        let mut rest = footer;
        while let Some(open) = rest.find('[') {
            let Some(close) = rest[open..].find(']') else {
                break;
            };
            keys.push(rest[open + 1..open + close].to_owned());
            rest = &rest[open + close + 1..];
        }
        keys
    }

    /// The letter keys of the ready actions of `row` (Space is named by its own
    /// token and is not a letter).
    fn ready_letters(
        ctx: &AppContext,
        row: &InboxRow,
        sub: Option<&SubStop>,
        expanded: bool,
    ) -> Vec<String> {
        row_actions::row_actions(ctx, Host::Inbox, &row.alias, &row.src, sub, expanded)
            .iter()
            .filter(|a| a.is_ready() && a.id != ActionId::Toggle)
            .map(|a| a.key_label.to_owned())
            .collect()
    }

    fn action_letters(keys: &[String]) -> Vec<String> {
        keys.iter()
            .filter(|k| matches!(k.as_str(), "v" | "x" | "o" | "A" | "y" | "g"))
            .cloned()
            .collect()
    }

    /// Every row kind and sub-stop of the fixture: the footer names exactly the
    /// ready actions (no blocked or never-applicable key), the Enter word of what
    /// Enter does there, and ends with `[?]help`.
    #[test]
    fn the_footer_names_exactly_what_works_on_every_row() {
        let mut ctx = actions_ctx();
        let rows = stop_rows(&ctx);
        assert!(rows.len() >= 10, "{}", rows.len());
        for row in &rows {
            // Collapsed: Enter opens the menu, Space expands.
            park(&mut ctx, row, false, None);
            let footer = line_text(&footer_line(&ctx, 250));
            let keys = drawn_keys(&footer);
            assert_eq!(
                action_letters(&keys),
                ready_letters(&ctx, row, None, false),
                "{:?}: {footer}",
                row.src.key
            );
            assert!(keys.contains(&"Enter".to_owned()), "{footer}");
            assert!(footer.contains("[Enter]actions"), "{footer}");
            assert!(footer.contains("[Space]expand"), "{footer}");
            assert!(footer.ends_with("[?]help"), "{footer}");
            // Expanded: Enter still opens the menu, Space collapses; a check and a
            // file line view.
            park(&mut ctx, row, true, None);
            let footer = line_text(&footer_line(&ctx, 250));
            assert!(footer.contains("[Enter]actions"), "{footer}");
            assert!(footer.contains("[Space]collapse"), "{footer}");
            let stops = owner_block::inbox_sub_stops(&row.src);
            for sub in stops.iter().take(1).chain(stops.last()) {
                park(&mut ctx, row, true, Some(sub.clone()));
                let footer = line_text(&footer_line(&ctx, 250));
                assert!(footer.contains("[Enter]view"), "{sub:?}: {footer}");
                assert!(footer.contains("[Space]collapse"), "{sub:?}: {footer}");
                assert_eq!(
                    action_letters(&drawn_keys(&footer)),
                    ready_letters(&ctx, row, Some(sub), true),
                    "{sub:?}: {footer}"
                );
            }
        }
    }

    /// At 100 and 80 columns the footer fits, ends with `[?]help` and names only
    /// ready keys; `v`'s command is shown at 100 and dropped at 80 for a TEST row.
    #[test]
    fn the_footer_fits_100_and_80_columns_on_every_row() {
        let mut ctx = actions_ctx();
        for row in &stop_rows(&ctx) {
            park(&mut ctx, row, false, None);
            let ready = ready_letters(&ctx, row, None, false);
            for width in [100usize, 80] {
                let line = footer_line(&ctx, width);
                let text = line_text(&line);
                assert!(line.width() <= width, "{width}: {text}");
                assert!(text.ends_with("[?]help"), "{width}: {text}");
                let drawn = action_letters(&drawn_keys(&text));
                assert!(
                    drawn.iter().all(|k| ready.contains(k)),
                    "{width}: {drawn:?} not within {ready:?}: {text}"
                );
            }
        }
        let test = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.key.phase == "24")
            .expect("TEST 24");
        park(&mut ctx, &test, false, None);
        assert_eq!(
            line_text(&footer_line(&ctx, 100)),
            "  [Enter]actions  [v]run /gsd-verify-work 24  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [?]help"
        );
        assert_eq!(
            line_text(&footer_line(&ctx, 80)),
            "  [Enter]actions  [v]run  [x]settle  [o]pen  [A]ck  [y]copy  [g]oto  [?]help"
        );
    }

    /// `y` on an acknowledged BLOCKED row copies that row, also while its phase has a
    /// current BLOCKED file.
    #[test]
    fn y_on_an_acknowledged_blocked_row_copies_its_own_checklist() {
        let (digest, folded) = owner_block::blocked_fold_digest();
        let mut ctx = actions_ctx();
        ctx.owner_digests.insert(fixture::ALIAS.to_owned(), digest);
        for group in folded.iter().filter(|g| g.acknowledged) {
            let row = stop_rows(&ctx)
                .into_iter()
                .find(|row| row.src.key == GroupKey::of(group))
                .expect("listed in the open fold");
            park(&mut ctx, &row, false, None);
            owner_actions::force_clipboard(Some(wayland_probes()));
            press_key(&mut ctx, KeyCode::Char('y'));
            let copied = owner_actions::seam_ran();
            owner_actions::force_clipboard(None);
            assert_eq!(copied.len(), 1);
            let (_, text, _) = &copied[0];
            assert!(text.contains(&group.items[0].name), "{text}");
            assert!(!text.contains("phases/23/"), "{text}");
        }
    }

    /// Every blocked cell the fixture produces: the hotkey prints exactly the
    /// reason the model carries, and pushes nothing.
    #[test]
    fn a_blocked_reason_is_what_the_hotkey_prints() {
        let mut ctx = actions_ctx();
        let mut broken = ctx.owner_digest(fixture::ALIAS).expect("digest").clone();
        fixture::break_token(&mut broken);
        ctx.owner_digests.insert(fixture::ALIAS.to_owned(), broken);
        let by_phase = |ctx: &AppContext, phase: &str, merged: bool, lane: Option<Lane>| {
            stop_rows(ctx)
                .into_iter()
                .find(|row| {
                    row.src.key.phase == phase
                        && (row.src.parts.len() > 1) == merged
                        && lane.is_none_or(|lane| row.src.group.lane == lane)
                        && row.fold.is_none()
                })
                .expect("fixture row")
        };
        let cases = [
            (
                by_phase(&ctx, "24", false, Some(Lane::Test)),
                ActionId::Run,
                'v',
            ),
            (by_phase(&ctx, "28", false, None), ActionId::Settle, 'x'),
            (
                by_phase(&ctx, "23", false, Some(Lane::Blocked)),
                ActionId::Open,
                'o',
            ),
            (by_phase(&ctx, "29", true, None), ActionId::Open, 'o'),
            (by_phase(&ctx, "29", true, None), ActionId::Acknowledge, 'A'),
        ];
        for (row, id, key) in cases {
            park(&mut ctx, &row, false, None);
            let actions =
                row_actions::row_actions(&ctx, Host::Inbox, &row.alias, &row.src, None, false);
            let Some(Availability::Blocked(reason)) = actions
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.availability.clone())
            else {
                panic!("{id:?} is blocked on {:?}", row.src.key);
            };
            ctx.status_message = None;
            let action = press_key(&mut ctx, KeyCode::Char(key));
            assert!(matches!(action, ScreenAction::None), "{id:?}");
            assert_eq!(status(&ctx), reason, "{id:?} on {:?}", row.src.key);
        }
    }

    /// Quick 261125-khh, D-04: `x` on a row that shows the settling badge opens the
    /// stop-waiting confirm and starts nothing; the footer lists `[x]stop waiting`;
    /// once the settle is done (or gone) it opens the chooser again.
    #[test]
    fn x_on_a_settling_row_offers_stop_waiting() {
        use crate::ui::screens::settle_pending::{PendingSettle, Stage};
        owner_settle::take_settle_launches();
        let mut ctx = actions_ctx();
        let row = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.key.phase == "24")
            .expect("TEST 24");
        park(&mut ctx, &row, false, None);
        assert!(line_text(&footer_line(&ctx, 250)).contains("[x]settle"));
        let mut entry = PendingSettle::for_alias_test(fixture::ALIAS);
        entry.phase = "24".to_owned();
        entry.files = row.src.files.clone();
        ctx.settle_pending.insert(entry.clone());
        let footer = line_text(&footer_line(&ctx, 250));
        assert!(footer.contains("[x]stop waiting"), "{footer}");
        ctx.status_message = None;
        let action = press_key(&mut ctx, KeyCode::Char('x'));
        let ScreenAction::Push(screen) = action else {
            panic!("x pushes the stop-waiting confirm");
        };
        assert_eq!(screen.name(), "settle_stop");
        assert!(status(&ctx).is_empty(), "nothing is said before Yes");
        assert!(owner_settle::take_settle_launches().is_empty());
        assert_eq!(ctx.settle_pending.len(), 1, "nothing is dropped before Yes");
        // Done (or gone): the chooser opens again.
        entry.stage = Stage::Done {
            since: std::time::Instant::now(),
        };
        ctx.settle_pending = Default::default();
        ctx.settle_pending.insert(entry);
        let action = press_key(&mut ctx, KeyCode::Char('x'));
        let ScreenAction::Push(screen) = action else {
            panic!("the chooser");
        };
        assert_eq!(screen.name(), "settle_chooser");
        ctx.settle_pending = Default::default();
        let action = press_key(&mut ctx, KeyCode::Char('x'));
        assert!(matches!(action, ScreenAction::Push(_)), "the chooser");
    }

    /// `v` through the key arm records the plan under test and launches nothing.
    #[test]
    fn v_through_the_key_arm_records_the_plan() {
        owner_actions::take_run_launches();
        let mut ctx = actions_ctx();
        let row = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.key.phase == "24")
            .expect("TEST 24");
        park(&mut ctx, &row, false, None);
        press_key(&mut ctx, KeyCode::Char('v'));
        let launches = owner_actions::take_run_launches();
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0].command.to_string(), "/gsd-verify-work 24");
        assert_eq!(status(&ctx), "Launched /gsd-verify-work 24 in dune-app");
    }

    // -----------------------------------------------------------------
    // The Enter action menu (quick 261119-f5b)
    // -----------------------------------------------------------------

    /// Everything a key sequence left behind that a menu entry must reproduce.
    #[derive(Debug, PartialEq)]
    struct Left {
        action: String,
        status: String,
        runs: Vec<String>,
        settles: usize,
        copies: Vec<String>,
        expanded: usize,
        cursor: Option<InboxStop>,
    }

    fn tag(action: &ScreenAction) -> String {
        match action {
            ScreenAction::None => "none".to_owned(),
            ScreenAction::Push(screen) => format!("push:{}", screen.name()),
            ScreenAction::WriteOsc52(text) => format!("osc52:{text}"),
            ScreenAction::Pop => "pop".to_owned(),
            _ => "other".to_owned(),
        }
    }

    /// A context parked on the TEST row of phase 24, collapsed, nothing pending.
    fn parked_24() -> (AppContext, InboxRow) {
        let mut ctx = actions_ctx();
        if let Some(state) = ctx.project_states.get_mut(fixture::ALIAS) {
            state.milestone = "v2.0".to_owned();
        }
        let row = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.key.phase == "24" && row.fold.is_none())
            .expect("TEST 24");
        park(&mut ctx, &row, false, None);
        (ctx, row)
    }

    /// Press `keys` one frame at a time on a fresh context and report what is left.
    fn left_by(keys: &[KeyCode]) -> Left {
        owner_actions::take_run_launches();
        owner_settle::take_settle_launches();
        owner_actions::force_launcher(Some(owner_actions::test_launcher()));
        owner_actions::force_clipboard(Some(wayland_probes()));
        let copies_before = owner_actions::seam_ran().len();
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let mut last = ScreenAction::None;
        for code in keys {
            let _ = render_with(&screen, &ctx, 100, 30);
            last = screen.handle_key(*code, KeyModifiers::NONE, &mut ctx);
        }
        let copies = owner_actions::seam_ran()
            .into_iter()
            .skip(copies_before)
            .map(|(_, text, _)| text)
            .collect();
        owner_actions::force_clipboard(None);
        owner_actions::force_launcher(None);
        Left {
            action: tag(&last),
            status: status(&ctx),
            runs: owner_actions::take_run_launches()
                .iter()
                .map(|plan| plan.command.to_string())
                .collect(),
            settles: owner_settle::take_settle_launches().len(),
            copies,
            expanded: ctx.inbox_view.expanded.len(),
            cursor: ctx.inbox_view.cursor.clone(),
        }
    }

    /// Quick 261119-f5b: Enter opens the menu on a group row, expands nothing and
    /// draws its box; Esc closes only the menu.
    #[test]
    fn enter_opens_the_menu_without_expanding_and_esc_closes_only_it() {
        let (mut ctx, row) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (80, 24);
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert!(screen.menu.borrow().is_some());
        assert!(!ctx.inbox_view.expanded.contains(&row.key()));
        let text = render_with(&screen, &ctx, size.0, size.1);
        let joined = text.join("\n");
        assert!(joined.contains(" Actions "), "{joined}");
        assert!(joined.contains("> v     run             /gsd-verify-work 24"));
        for want in [
            "x     settle",
            "o     open",
            "A     acknowledge",
            "g     go to project",
        ] {
            assert!(joined.contains(want), "{want}: {joined}");
        }
        // Every drawn row stays inside the 80 columns.
        assert!(text.iter().all(|line| line.chars().count() <= 80));
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Esc], size).remove(0);
        assert!(matches!(action, ScreenAction::None), "Esc did not pop");
        assert!(screen.menu.borrow().is_none());
        assert!(!render_with(&screen, &ctx, size.0, size.1)
            .join("\n")
            .contains(" Actions "));
        // `q` closes the menu too and does not leave the screen.
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Char('q')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert!(screen.menu.borrow().is_none());
    }

    /// A menu entry is the hotkey: for every action the letter in the menu leaves
    /// exactly what the typed key leaves (action variant, pushed screen, status,
    /// launches, clipboard, expansion), and so does `j`..`Enter` onto it.
    #[test]
    fn a_menu_entry_is_the_hotkey_path() {
        let menu = KeyCode::Enter;
        for letter in ['v', 'x', 'o', 'A', 'y', 'g', ' '] {
            let hotkey = left_by(&[KeyCode::Char(letter)]);
            let via_letter = left_by(&[menu, KeyCode::Char(letter)]);
            assert_eq!(hotkey, via_letter, "{letter:?} through the menu");
        }
        // `v` records the plan and `y` copies, so the comparison is not vacuous.
        let v = left_by(&[menu, KeyCode::Char('v')]);
        assert_eq!(v.runs, ["/gsd-verify-work 24"]);
        assert_eq!(v.status, "Launched /gsd-verify-work 24 in dune-app");
        assert_eq!(left_by(&[menu, KeyCode::Char('y')]).copies.len(), 1);
        assert_eq!(
            left_by(&[menu, KeyCode::Char('x')]).action,
            "push:settle_chooser"
        );
        assert_eq!(
            left_by(&[menu, KeyCode::Char('A')]).action,
            "push:ack_confirm"
        );
        assert_eq!(left_by(&[menu, KeyCode::Char('g')]).action, "push:detail");
        assert_eq!(left_by(&[menu, KeyCode::Char(' ')]).expanded, 1);
        // j/k + Enter reaches the same entries: v x o A y g Space in order.
        let down = |n: usize| {
            let mut keys = vec![menu];
            keys.extend(std::iter::repeat_n(KeyCode::Char('j'), n));
            keys.push(KeyCode::Enter);
            keys
        };
        for (n, letter) in ['v', 'x', 'o', 'A', 'y', 'g', ' '].into_iter().enumerate() {
            assert_eq!(
                left_by(&down(n)),
                left_by(&[KeyCode::Char(letter)]),
                "{n} x j then Enter is {letter:?}"
            );
        }
        // `k` walks back up.
        assert_eq!(
            left_by(&[
                menu,
                KeyCode::Down,
                KeyCode::Down,
                KeyCode::Up,
                KeyCode::Enter
            ]),
            left_by(&[KeyCode::Char('x')])
        );
    }

    /// `x` through the menu opens the settle chooser (nothing launches before the
    /// flow ends) and the menu is not on the popup's backdrop.
    #[test]
    fn the_menu_closes_before_a_popup_draws_its_backdrop() {
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Char('x')], size).remove(0);
        let ScreenAction::Push(chooser) = action else {
            panic!("x opens the settle chooser");
        };
        assert_eq!(chooser.name(), "settle_chooser");
        assert!(screen.menu.borrow().is_none());
        assert!(owner_settle::take_settle_launches().is_empty());
        let text = render_with(&*chooser, &ctx, size.0, size.1).join("\n");
        assert!(!text.contains(" Actions "), "{text}");
        assert!(!render_with(&screen, &ctx, size.0, size.1)
            .join("\n")
            .contains(" Actions "));
    }

    /// A blocked entry's letter closes the menu and prints exactly the reason the
    /// menu drew; `j`/`k` never land on it.
    #[test]
    fn a_blocked_menu_entry_prints_the_reason_the_menu_drew() {
        let mut ctx = actions_ctx();
        let row = stop_rows(&ctx)
            .into_iter()
            .find(|row| row.src.parts.len() > 1)
            .expect("the merged row");
        park(&mut ctx, &row, false, None);
        let mut screen = InboxScreen::new();
        let size = (80, 24);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        let text = render_with(&screen, &ctx, size.0, size.1).join("\n");
        assert!(text.contains("(2 files behind this row"), "{text}");
        // Down from `v` skips the blocked `o` and `A`: v, x, then y.
        let menu_at =
            |screen: &InboxScreen| screen.menu.borrow().as_ref().map(ActionMenu::selected);
        assert_eq!(menu_at(&screen), Some(ActionId::Run));
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(menu_at(&screen), Some(ActionId::Settle));
        keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j')], size);
        assert_eq!(menu_at(&screen), Some(ActionId::Copy));
        // The letter of a blocked entry runs the hotkey, which prints the reason.
        let reason = "2 files behind this row: press g to pick a file in the Owner block, then A";
        let action = keys_on(&mut screen, &mut ctx, &[KeyCode::Char('A')], size).remove(0);
        assert!(matches!(action, ScreenAction::None));
        assert!(screen.menu.borrow().is_none(), "the menu closed");
        assert_eq!(status(&ctx), reason);
    }

    /// An open menu swallows everything that would act under it.
    #[test]
    fn an_open_menu_swallows_filters_help_and_navigation() {
        let (mut ctx, row) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        let before = (
            ctx.inbox_view.filter,
            ctx.inbox_view.cursor.clone(),
            ctx.inbox_view.expanded.clone(),
        );
        for code in [
            KeyCode::Char('1'),
            KeyCode::Char('2'),
            KeyCode::Char('4'),
            KeyCode::Char('a'),
            KeyCode::Char('?'),
            KeyCode::Tab,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Char('h'),
            KeyCode::Char('l'),
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageDown,
            KeyCode::Char('z'),
        ] {
            let action = keys_on(&mut screen, &mut ctx, &[code], size).remove(0);
            assert!(matches!(action, ScreenAction::None), "{code:?}");
            assert!(
                screen.menu.borrow().is_some(),
                "{code:?} left the menu open"
            );
        }
        assert_eq!(
            before,
            (
                ctx.inbox_view.filter,
                ctx.inbox_view.cursor.clone(),
                ctx.inbox_view.expanded.clone()
            )
        );
        assert!(ctx.status_message.is_none());
        assert!(!ctx.inbox_view.expanded.contains(&row.key()));
        // Ctrl-V (the paste reflex) neither runs `v` nor closes the menu.
        let action = screen.handle_key(KeyCode::Char('v'), KeyModifiers::CONTROL, &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert!(screen.menu.borrow().is_some());
        assert!(owner_actions::take_run_launches().is_empty());
    }

    /// A refresh that drops the menu's row closes it silently; the next key acts
    /// as if no menu had been open.
    #[test]
    fn a_refresh_that_drops_the_target_closes_the_menu_silently() {
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        assert!(screen.menu.borrow().is_some());
        ctx.owner_digests
            .insert(fixture::ALIAS.to_owned(), OwnerDigest::default());
        // No frame in between: the key itself finds the target gone. `q` is then
        // the screen's own pop, not a menu close.
        let action = screen.handle_key(KeyCode::Char('q'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Pop));
        assert!(screen.menu.borrow().is_none());
        assert!(!render_with(&screen, &ctx, size.0, size.1)
            .join("\n")
            .contains(" Actions "));
    }

    /// Review WR-04: a frame over a menu whose row vanished clears the menu, so it
    /// never draws again when the row comes back and the next key is not swallowed.
    #[test]
    fn a_frame_clears_a_menu_whose_row_vanished_for_good() {
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        assert!(screen.menu.borrow().is_some());
        let digest = ctx.owner_digests[fixture::ALIAS].clone();
        ctx.owner_digests
            .insert(fixture::ALIAS.to_owned(), OwnerDigest::default());
        let drawn = render_with(&screen, &ctx, size.0, size.1).join("\n");
        assert!(!drawn.contains(" Actions "), "{drawn}");
        assert!(screen.menu.borrow().is_none(), "the frame dropped the menu");
        // The row comes back under the cursor: no menu, no stale selection.
        ctx.owner_digests.insert(fixture::ALIAS.to_owned(), digest);
        let drawn = render_with(&screen, &ctx, size.0, size.1).join("\n");
        assert!(!drawn.contains(" Actions "), "{drawn}");
        // The next key acts on the screen at once: `q` leaves it, nothing is swallowed.
        owner_actions::take_run_launches();
        let action = screen.handle_key(KeyCode::Char('q'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Pop), "q is the screen's own");
    }

    /// Review WR-02: when a refresh removed the selected entry, the frame draws the
    /// marker on the nearest ready entry and Enter runs that one.
    #[test]
    fn enter_runs_the_marked_entry_after_the_selected_one_vanished() {
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        assert_eq!(
            screen.menu.borrow().as_ref().map(ActionMenu::selected),
            Some(ActionId::Run)
        );
        // The group loses its command: `v` leaves the menu.
        let mut digest = ctx.owner_digests[fixture::ALIAS].clone();
        for group in &mut digest.groups {
            if group.phase == "24" {
                group.run = None;
                group.command = None;
            }
        }
        ctx.owner_digests.insert(fixture::ALIAS.to_owned(), digest);
        let drawn = render_with(&screen, &ctx, size.0, size.1).join("\n");
        assert!(
            drawn.contains("> x     settle"),
            "the marker is drawn: {drawn}"
        );
        let action = screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut ctx);
        let ScreenAction::Push(popup) = action else {
            panic!("Enter runs the marked entry, `x`");
        };
        assert_eq!(popup.name(), "settle_chooser");
    }

    /// Right/`l` expand, Left/`h` collapse a row (from a check line too); on the
    /// fold line they step between folds (I-3, I-4).
    #[test]
    fn right_and_left_expand_and_collapse_rows_and_step_folds() {
        for (expand, collapse) in [
            (KeyCode::Right, KeyCode::Left),
            (KeyCode::Char('l'), KeyCode::Char('h')),
        ] {
            let (mut ctx, row) = parked_24();
            let mut screen = InboxScreen::new();
            let size = (100, 30);
            // Left on a collapsed row, Right on an expanded one: nothing happens.
            keys_on(&mut screen, &mut ctx, &[collapse], size);
            assert!(ctx.inbox_view.expanded.is_empty(), "{collapse:?}");
            keys_on(&mut screen, &mut ctx, &[expand], size);
            assert!(ctx.inbox_view.expanded.contains(&row.key()), "{expand:?}");
            keys_on(&mut screen, &mut ctx, &[expand], size);
            assert!(ctx.inbox_view.expanded.contains(&row.key()));
            // From a check line, collapse puts the cursor back on the row.
            keys_on(&mut screen, &mut ctx, &[KeyCode::Char('j')], size);
            assert!(ctx.inbox_view.sub_stop().is_some());
            keys_on(&mut screen, &mut ctx, &[collapse], size);
            assert!(ctx.inbox_view.expanded.is_empty());
            assert_eq!(ctx.inbox_view.sub_stop(), None);
            assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::Row(row.key())));
            // On the fold line they step folds and never expand anything.
            keys_on(&mut screen, &mut ctx, &[KeyCode::End], size);
            assert_eq!(ctx.inbox_view.cursor, Some(InboxStop::FoldLine));
            let folds = fleet_folds(&ctx);
            assert!(folds.len() >= 2, "{folds:?}");
            keys_on(&mut screen, &mut ctx, &[expand], size);
            assert_eq!(ctx.inbox_view.fold_cursor, Some(folds[1]), "{expand:?}");
            keys_on(&mut screen, &mut ctx, &[collapse], size);
            assert_eq!(ctx.inbox_view.fold_cursor, Some(folds[0]), "{collapse:?}");
            assert!(ctx.inbox_view.expanded.is_empty());
        }
    }

    /// Enter on the fold line still opens and closes the fold, and never opens a
    /// menu.
    #[test]
    fn enter_on_the_fold_line_toggles_the_fold_not_a_menu() {
        let (mut ctx, _) = parked_24();
        let mut screen = InboxScreen::new();
        let size = (100, 30);
        keys_on(&mut screen, &mut ctx, &[KeyCode::End], size);
        let was_open = ctx.inbox_view.open_folds.len();
        keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
        assert!(screen.menu.borrow().is_none());
        assert_ne!(ctx.inbox_view.open_folds.len(), was_open);
    }

    /// For every row kind of the fixture the menu at 80x24 stays inside the frame,
    /// shows each entry's key and label unclipped, and its footer row is intact.
    #[test]
    fn the_menu_fits_80x24_on_every_row() {
        let mut ctx = actions_ctx();
        let size = (80, 24);
        for row in stop_rows(&ctx) {
            park(&mut ctx, &row, false, None);
            let mut screen = InboxScreen::new();
            keys_on(&mut screen, &mut ctx, &[KeyCode::Enter], size);
            let actions =
                row_actions::row_actions(&ctx, Host::Inbox, &row.alias, &row.src, None, false);
            let text = render_with(&screen, &ctx, size.0, size.1);
            assert!(text.iter().all(|line| line.chars().count() <= 80));
            let joined = text.join("\n");
            assert!(joined.contains(" Actions "), "{:?}: {joined}", row.src.key);
            assert!(joined.contains("[Enter]run  [Esc]close"), "{joined}");
            for action in &actions {
                let want = format!("{:<6}{:<16}", action.key_label, action.label);
                assert!(
                    joined.contains(&want),
                    "{:?} {:?} lacks {want:?}: {joined}",
                    row.src.key,
                    action.id
                );
            }
        }
    }

    /// Every way to move on gives another spot, and moving back gives the same one again.
    #[test]
    fn the_spot_changes_with_what_the_keys_act_on() {
        use KeyCode::{Char, Enter, Esc, Left, Right};
        let mut ctx = inbox_fleet_ctx_with_milestones();
        let mut screen = InboxScreen::new();
        let mut check = |ctx: &mut AppContext, away: &[KeyCode], back: &[KeyCode]| {
            let here = screen.spot(ctx).expect("a spot");
            for (keys, same) in [(away, false), (back, true)] {
                for code in keys {
                    screen.handle_key(*code, KeyModifiers::NONE, ctx);
                }
                let now = screen.spot(ctx).expect("a spot");
                assert_eq!(now == here, same, "{keys:?}: {here} and {now}");
            }
        };
        // The row, the lane and the menu.
        check(&mut ctx, &[Char('j')], &[Char('k')]);
        check(&mut ctx, &[Char('2')], &[Char('2'), KeyCode::Home]);
        check(&mut ctx, &[Enter], &[Esc]);
        // A check of an open row, and the fold line at the end.
        check(&mut ctx, &[Right, Char('j')], &[Char('k')]);
        check(&mut ctx, &[KeyCode::End], &[KeyCode::Home]);
        check(&mut ctx, &[Char('j')], &[Left]);
    }
}
