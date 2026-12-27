//! The help overlay — **the only place keys are documented**, and therefore the
//! only place a key this project binds is discoverable at all.
//!
//! ## Why this screen scrolls (Phase 18, UI-SPEC `## Keybindings`)
//!
//! It was a hardcoded `Vec<Line>` in a `centered_rect(area, 60, 70)` overlay
//! **with no scrolling**. It already held around thirty rows, and at an 80×24
//! terminal that popup is 48×16 — so roughly half of it was already invisible
//! before Phase 18 added a Driver key section, the sort toggle, two filter rows
//! and two legends. Adding rows to a screen that cannot show them is a
//! documentation change with no reader, which is why the scroll work is
//! required rather than nice to have.
//!
//! Three changes, all mandated: the popup grows to `centered_rect(area, 80, 90)`,
//! it scrolls with the **UIFIX-04 clamp ordering**, and its bottom border says
//! `more` while content extends below the viewport.
//!
//! **One copy of the clamp formula, not three.** [`clamp_scroll`] and
//! [`ViewportMetrics`] are imported from [`super::detail`], which is where the
//! Driver output pane and the markdown file views already clamp. A third
//! hand-rolled `total - visible` expression here is exactly how UIFIX-04 came
//! back the first time, so there is deliberately no arithmetic of that shape in
//! this file.
//!
//! ## Why the rows are wrapped here
//!
//! [`help_lines`] is the authored body, one line per row. [`wrap_body`] fits it to
//! the popup's text width, so every row can be read to its last word on a narrow
//! terminal too. Drawing, finding and scrolling count lines of the same wrapped
//! body ([`HelpScreen::body`]); a second width would scroll to the wrong row.
//!
//! ## Why the legends are built from constants
//!
//! The badge legend interpolates the `BADGE_*` constants `normal.rs`
//! renders. Retyping the glyphs as literals here would let
//! the documentation drift silently away from what the dashboard actually paints
//! (T-18-63); interpolating them means a renamed or re-pointed glyph fails a
//! test instead.
//!
//! Every legend row is a glyph plus a text label, so no meaning is carried by color
//! alone, and there is no spinner and no animation anywhere on this surface.
//!
//! ## Finding a key (quick 261118-tki)
//!
//! Pressing a key in the overlay marks every row whose **key column** lists it.
//! The current match carries `> ` and REVERSED|BOLD, every other match `* ` and
//! BOLD, and the popup title reads ` Help  x: 2/4 `. Pressing the same key again
//! moves to the next match and wraps from the last back to the first. A key no
//! row lists gives ` Help  no help entry for <key> ` and marks nothing.
//!
//! Matching reads key-column tokens only, never a description (so `n` does not
//! match every row that says "next"), and is case-sensitive (`g` and `G` differ).
//! The token grammar of [`key_tokens`]: whitespace-separated words, `/` between
//! alternatives (`j/k`, `q / Esc`), single chars, the names Enter, Esc, Tab, Up,
//! Down, Left, Right, Home, End, Space, PgUp, PgDn and Shift+Tab, `Shift+<letter>`,
//! `Ctrl+<char>` and a digit range such as `1-8`.
//!
//! Rows under [`NON_KEY_SECTIONS`] (legends and filter syntax) are never matched,
//! and inside key sections the labels in [`NON_KEY_LABELS`] (mouse gestures, the
//! inbox's pseudo-keys) name no key. Any other heading is a key section by
//! default, and a coverage test fails on any key row that is neither tokenizable
//! nor exempt, so a new row cannot silently become unfindable.
//!
//! **Keys that can never highlight:** `?` and Esc close the overlay, Ctrl+C is
//! taken by `app.rs` before any screen sees it, and Up, Down, PgUp and PgDn
//! scroll. Rows such as `Up` or `PgUp / PgDn` are therefore found through their
//! other tokens or not at all. `j` and `k` highlight like any other key.
//!
//! The markers are ASCII, and marker plus style carry the meaning, never color
//! alone. The key's name in the title is built from fixed names and ASCII-graphic
//! chars only; any other char is shown as `U+XXXX`. Every scroll a match causes
//! goes through [`clamp_scroll`] via `reveal_offset`.

use super::detail::{
    clamp_scroll, ViewportMetrics, PAGE_SCROLL_LINES, WAVES_GLYPH_BLOCKED, WAVES_GLYPH_DONE,
    WAVES_GLYPH_HALTED, WAVES_GLYPH_RUNNING, WAVES_GLYPH_STALLED,
};
use super::normal::{
    BADGE_CRASHED, BADGE_DRIVEN, BADGE_NEEDS_HUMAN, BADGE_SESSION, BADGE_STALE, BADGE_UNKNOWN,
};
use super::owner_block::cells;
use super::owner_file_view::wrap_line;
use super::{AppContext, Screen, ScreenAction};
use crate::agents::unmerged::{GLYPH_UNMERGED, LABEL_ACTIVE, LABEL_UNMERGED};
use crate::ui::roadmap_graph::GLYPH_DONE;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::cell::Cell;

/// The mark the popup's bottom border carries while content extends below it.
///
/// **Not decoration.** A popup that silently hides half its rows is the same
/// "looks complete but isn't" failure the Driver pane's ring-overflow notice
/// exists to prevent, one surface over.
pub(super) const MORE_INDICATOR: &str = "\u{25BE} more";

/// The popup's share of the frame, as percentages (UI-SPEC `## Keybindings`): most
/// of the frame, because the body is long and its rows are wide. On an 80×24
/// terminal it is 64×21, which leaves 19 rows of 62 cells inside the border.
const POPUP_WIDTH_PCT: u16 = 80;
const POPUP_HEIGHT_PCT: u16 = 90;

/// The narrowest text the help is wrapped to; a narrower popup cuts it.
const MIN_TEXT_WIDTH: usize = 30;

/// The frame width assumed until the first draw records the real one.
const DEFAULT_FRAME_WIDTH: u16 = 80;

/// The dashboard badges, in the priority order [`super::normal`] ranks them,
/// each paired with what it actually means.
///
/// The glyph column is the shipped constant rather than a retyped literal, so
/// the legend cannot drift from the dashboard (T-18-63). The glyphs in
/// [`DRIVER_ONLY_BADGES`] are the driver surface's own and are left out with the
/// experimental features off. A paused project and one that waits on an external job
/// both show the needs-a-human badge, so their own badges, which rank below it, are
/// never painted and have no row.
const BADGE_LEGEND: [(&str, &str); 6] = [
    (
        BADGE_CRASHED,
        "driver run crashed - its lock is free, never finished",
    ),
    (BADGE_DRIVEN, "an agent is driving this repo right now"),
    (
        BADGE_NEEDS_HUMAN,
        "waiting on a human: paused, an external job, or a parked driver run",
    ),
    (BADGE_STALE, "driver heartbeat stale - alive but silent"),
    (
        BADGE_UNKNOWN,
        "driver run liveness unknown - lock probe failed",
    ),
    (
        BADGE_SESSION,
        "an active Claude or Codex session in this directory",
    ),
];

/// The badge glyphs only the driver surface can paint: with the experimental
/// features off `row_badge` can never yield them, so documenting them would name
/// a glyph nothing renders. (`❢` stays: the legacy needs-a-human predicate paints
/// it with the flag off too.)
const DRIVER_ONLY_BADGES: [&str; 4] = [BADGE_CRASHED, BADGE_DRIVEN, BADGE_STALE, BADGE_UNKNOWN];

pub struct HelpScreen {
    /// How far the popup is scrolled, in rendered lines.
    ///
    /// Clamped against [`Self::viewport`] with the UIFIX-04 ordering: the
    /// down-direction arms add **then** clamp, the up-direction arms clamp
    /// **first** and subtract second.
    scroll_offset: u16,
    /// What the last render pass could show. Zero before the first pass, which
    /// yields a max scroll of zero — the correct pre-first-render floor.
    viewport: Cell<ViewportMetrics>,
    /// The frame width of the last render pass, which the body is wrapped for.
    width: Cell<u16>,
    /// What the last key press found (quick 261118-tki): the marked rows and the
    /// title hint. `None` until a key other than a scroll key or a closer is pressed.
    highlight: Option<Highlight>,
}

impl Default for HelpScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl HelpScreen {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0,
            viewport: Cell::new(ViewportMetrics::default()),
            width: Cell::new(DEFAULT_FRAME_WIDTH),
            highlight: None,
        }
    }

    /// Help opened scrolled to the section headed `heading` (the screen's own
    /// section), for a frame `frame_width` wide; the top when there is no such
    /// section.
    pub fn at_section(heading: &str, experimental: bool, frame_width: u16) -> Self {
        let mut screen = Self::new();
        screen.width.set(frame_width);
        if let Some(at) = screen
            .body(experimental)
            .iter()
            .position(|l| line_text(l) == heading)
        {
            screen.scroll_offset = u16::try_from(at).unwrap_or(u16::MAX);
        }
        screen
    }

    /// The help body as it is drawn: the authored rows wrapped to the popup.
    fn body(&self, experimental: bool) -> Vec<Line<'static>> {
        wrap_body(help_lines(experimental), text_width(self.width.get()))
    }

    /// Run one find for `key`: cycle when it repeats the active find, else start
    /// at the first match at or below the top row (wrapping to the first in the
    /// body), then scroll so the current match is visible.
    fn find(&mut self, key: HelpKey, experimental: bool) {
        let entries = help_entries(&self.body(experimental));
        let matched = matching_entries(&entries, key);
        if matched.is_empty() {
            self.highlight = Some(Highlight::Missing { key });
            return;
        }
        let vp = self.viewport.get();
        let current = match self.highlight {
            Some(Highlight::Found {
                key: active,
                current,
            }) if active == key => (current + 1) % matched.len(),
            _ => {
                let top = usize::from(clamp_scroll(
                    self.scroll_offset,
                    vp.total_lines,
                    vp.visible_height,
                ));
                matched
                    .iter()
                    .position(|&m| entries[m].first >= top)
                    .unwrap_or(0)
            }
        };
        self.highlight = Some(Highlight::Found { key, current });
        self.scroll_offset = reveal_offset(self.scroll_offset, entries[matched[current]].first, vp);
    }

    /// The first line of the current match, for the tests.
    #[cfg(test)]
    fn current_line(&self, experimental: bool) -> Option<usize> {
        let Some(Highlight::Found { key, current }) = self.highlight else {
            return None;
        };
        let entries = help_entries(&self.body(experimental));
        let matched = matching_entries(&entries, key);
        matched.get(current).map(|&m| entries[m].first)
    }

    /// The offset a test can read without rendering a frame.
    #[cfg(test)]
    pub(super) fn scroll_offset(&self) -> u16 {
        self.scroll_offset
    }
}

fn centered_rect(area: Rect, pct_width: u16, pct_height: u16) -> Rect {
    let width = (area.width as u32 * pct_width as u32 / 100) as u16;
    let height = (area.height as u32 * pct_height as u32 / 100) as u16;
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width, height)
}

/// The popup's frame, shared by the draw and [`text_width`].
fn popup_block() -> Block<'static> {
    Block::default().borders(Borders::ALL)
}

/// The cells a help row may use in a frame `frame_width` wide: the popup's inner
/// width, but at least [`MIN_TEXT_WIDTH`].
fn text_width(frame_width: u16) -> usize {
    let popup = centered_rect(
        Rect::new(0, 0, frame_width, 1),
        POPUP_WIDTH_PCT,
        POPUP_HEIGHT_PCT,
    );
    usize::from(popup_block().inner(popup).width).max(MIN_TEXT_WIDTH)
}

/// The lines one page moves: the visible rows minus one, which stays on screen so
/// the reader keeps his place.
fn page_lines(vp: ViewportMetrics) -> u16 {
    vp.visible_height
        .saturating_sub(1)
        .clamp(1, PAGE_SCROLL_LINES)
}

/// The `Work State` legend (quick 260929-szq, I-12): what finished, merged,
/// unmerged, running and stalled work looks like on the Waves pane, the
/// Roadmap and the dashboard. Every glyph and word is interpolated from the
/// constants those surfaces render (T-18-63), never retyped.
fn work_state_legend() -> Vec<(String, String)> {
    vec![
        (
            format!("{WAVES_GLYPH_DONE} {GLYPH_DONE} done"),
            "merged into the main branch".to_string(),
        ),
        (
            format!("{GLYPH_UNMERGED} {LABEL_UNMERGED}"),
            "finished on a worktree branch, not yet in main".to_string(),
        ),
        (
            format!("{WAVES_GLYPH_RUNNING} {LABEL_ACTIVE}"),
            format!(
                "after a {GLYPH_UNMERGED} hint: its worktree is still locked or has a live agent"
            ),
        ),
        (
            format!("{WAVES_GLYPH_RUNNING} running"),
            "a live agent is working on a worktree".to_string(),
        ),
        (
            format!("{WAVES_GLYPH_STALLED} stalled"),
            "locked/dirty worktree, no recent activity".to_string(),
        ),
        (
            format!("{WAVES_GLYPH_HALTED} halted"),
            "the plan stopped at a designed halt: its SUMMARY says status: halted".to_string(),
        ),
        (
            format!("{WAVES_GLYPH_BLOCKED} blocked"),
            "waits on a halted plan (depends_on), or its SUMMARY says status: blocked".to_string(),
        ),
        (
            "@a0973c1".to_string(),
            "worktree branch (agent id, 7 chars); +N commits ahead, ~N dirty paths".to_string(),
        ),
        (
            format!("Dashboard {GLYPH_UNMERGED}N"),
            "N plans or quick tasks waiting to be merged".to_string(),
        ),
    ]
}

/// The `s` row: the sort toggle and what attention first ranks (36 D-13).
const SORT_ROW: &str = "Toggle sort: alphabetical / attention first (waiting on a human, then owner work, then driven)";

fn heading(text: &str) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::default().add_modifier(Modifier::BOLD),
    ))
}

fn row(key: &str, description: &str) -> Line<'static> {
    Line::from(format!("  {key:<13} {description}"))
}

/// The whole help body, as a pure function of one startup-resolved flag.
///
/// **Extracted from `render` on purpose**, for the reason `footer_spans` was
/// split out of `build_footer`: a `Paragraph` exposes no public text accessor,
/// so content assertions against a rendered buffer cannot tell a missing row
/// from a clipped one. A `Vec<Line>` concatenates cleanly and every content test
/// below reads this instead.
///
/// `experimental` decides whether the driver is documented here at all
/// (260917-fko D2/D3). **The help screen is the only place keys are documented**,
/// which is exactly why it has to be gated: leaving the driver rows in while the
/// surface is hidden would teach a user about a tab they cannot open and keys
/// that do nothing, and leaving the driver's badge rows in would name glyphs the
/// dashboard does not paint then. With the flag on, the Driver
/// section's heading carries the EXPERIMENTAL marker (D3).
pub(super) fn help_lines(experimental: bool) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> =
        vec![
        heading("Keybindings"),
        Line::from(""),
        row("j / Down", "Move down"),
        row("k / Up", "Move up"),
        row("Enter", "Open project detail"),
        // Directly under `Enter`, because the two are the same action differing
        // only in which tab it lands on. The wording must not be byte-identical
        // to any other row in this body: the whole-row assertions below cannot
        // tell two identical rows apart, which the `o` rows' comment records.
        row("b", "Open project detail on the backlog tab"),
        row("/", "Filter projects: Enter keeps the filter, Esc clears it"),
        row("s", SORT_ROW),
        row(
            "i",
            "Owner inbox: one list of what waits on you across every project (decide, test, fix)",
        ),
        row("a", "Add project"),
        row("c", "Create new project"),
        row("d", "Remove project from the list (its files stay)"),
        row("G", "Global settings: the GSD global template"),
        row("?", "Toggle this help"),
    ];

    // The dashboard's `r`, `x` and `o` driver keys were retired in Phase 31 (D-03): the
    // Driver tab below documents the `x` kill and `o` opt-in keys that remain.

    lines.extend([
        row("e", "Enqueue next action (detail view)"),
        // The Roadmap tab's cursor keys. Each wording is unique in this body, so the
        // whole-row assertions can tell them from the dashboard's `Enter`.
        row(
            "j/k g/G",
            "Roadmap tab: move the phase cursor / top / bottom (detail view)",
        ),
        row(
            "h / l",
            "Roadmap tab: jump to a dependency / to a phase it unblocks (detail view)",
        ),
        row(
            "[ / ]",
            "Roadmap tab: previous / next phase in the same wave (detail view)",
        ),
        row(
            "Space",
            "Roadmap tab: fold / unfold a milestone (detail view)",
        ),
        row(
            "Enter",
            "Roadmap tab: open the phase in Phases (detail view)",
        ),
        row(
            "Enter",
            "Backlog tab: open / close the item's content pane (detail view)",
        ),
        row(
            "j/k PgUp/PgDn",
            "Backlog tab: scroll the open content pane (detail view)",
        ),
        row(
            "e",
            "Backlog tab: edit the open item where it lives, e.g. ROADMAP.md (detail view)",
        ),
    ]);
    // Quick 261103-ubn: the Backlog tab's one-key one-off. Documented only with the
    // experimental flag on, because the key is inert without it (the 260917-fko
    // discovery gate: a help row for a dead key would advertise it).
    if experimental {
        lines.push(row(
            "t",
            "Backlog tab: start the selected item as a one-off /gsd-quick run (experimental)",
        ));
    }
    // The keys of the Queue, Sessions, Git, Docs and Config tabs. Each description
    // starts with its tab, so a found row says where the key works.
    lines.extend([
        row("a", "Queue tab: add a command (detail view)"),
        row(
            "e",
            "Queue tab: edit the selected command; Esc there removes it (detail view)",
        ),
        row(
            "d / x",
            "Queue tab: delete the selected command, asks first (detail view)",
        ),
        row(
            "J / K",
            "Queue tab: move the selected command down / up (detail view)",
        ),
        row(
            "Enter / Space",
            "Queue tab: mark the selected command done, which removes it (detail view)",
        ),
        row("n", "Sessions tab: start a new Claude session (detail view)"),
        row("Enter", "Git tab: open the selected commit (detail view)"),
        row(
            "p",
            "Git tab: show only commits that touch .planning/, or all (detail view)",
        ),
        row("Enter", "Docs tab: open the selected folder or file (detail view)"),
        row(
            "e",
            "Docs tab: edit the selected Markdown file in $EDITOR; archived files are read-only (detail view)",
        ),
        row("g", "Docs tab, Files: go to the .planning/ folder (detail view)"),
        row(
            "p",
            "Docs tab, Files: go back to the phase folder it opened with (detail view)",
        ),
        row("/", "Config tab: filter the settings (detail view)"),
        row("Enter / Space", "Config tab: edit the selected setting (detail view)"),
        row("r", "Config tab: reload the settings (detail view)"),
    ]);
    lines.extend([
        // Phase 24-07 (D-B04) made `m` the Docs / Sessions sub-tab switch;
        // since quick 260926-1t1 it is an alias of the arrows and `[` / `]`,
        // documented here only (the strip and footer no longer show it).
        row("m", "Docs / Sessions tab: switch sub-tab (alias of Left / Right) (detail view)"),
        row("a", "Config tab: apply the selected value, or its unset state, to every registered project; asks first (detail view)"),
        // Quick 260927-t3s (D-01): `g` switches the Config tab's editing
        // scope. `d`, the old key, is a working alias documented here only
        // (I-2), as `m` is.
        row("g", "Config tab: switch between project and global ($GSD_HOME/.gsd/defaults.json; GSD_HOME defaults to ~) settings; d is an alias (detail view)"),
        row("x", "Config tab: unset the selected value, so GSD's default applies, also when GSD changes it (detail view)"),
        // Still true on the dashboard; the detail view's split of the two is
        // documented in the navigation block below.
        row("q / Esc", "Quit / Back"),
        row("Ctrl+C", "Force quit"),
        row("Ctrl+U/Ctrl+W", "In a text field: clear it / delete the last word"),
        Line::from(""),
        // ── The detail view's navigation model (quick 260926-1t1, D-07): a
        // tab-bar level above each tab's content. Every description is unique
        // in this body, so the whole-row assertions can tell the rows apart
        // from the dashboard's `Enter` and the Roadmap's `[ / ]`. Ends with
        // exactly one blank row, whichever section follows.
        heading("Detail View Navigation"),
        Line::from(""),
        row("1-8", "Detail view: jump straight into a tab's content"),
        row(
            "Left / Right",
            "Detail view: previous / next tab on the tab bar; sub-tab inside Sessions / Docs",
        ),
        row("[ / ]", "Sessions / Docs tab: previous / next sub-tab (detail view)"),
        // Quick 260929-g9u (I-9): the Config scope strip is a focus level of
        // its own, where the arrows switch scope.
        row(
            "Left / Right",
            "Config tab scope strip: Project / Global (Down from the tab bar, Up from the first row)",
        ),
        row("Down / Enter", "Detail view tab bar: enter the tab's content (no action)"),
        row("Up", "Detail view: back to the tab bar from the first row"),
        row("Esc", "Detail view: close a pane or level; then tab bar; then dashboard"),
        row("q", "Detail view: back to the dashboard from anywhere"),
        row("Tab", "Dashboard and detail view: switch the terminal to the project's session"),
        row("Enter", "Sessions tab: resume the selected session (detail view)"),
        Line::from(""),
        // ── The Phases tab's Waves pane and the Agents cross-jump (quick
        // 260926-2l4, D-01, D-05). Every description is unique in this body,
        // so the whole-row assertions can tell them from the Roadmap's
        // `j/k g/G` and the Driver's `PgUp / PgDn`. Ends with one blank row.
        heading("Phases Waves Pane (detail view)"),
        Line::from(""),
        row("Right / Enter", "Phases tab: focus the Waves pane (detail view)"),
        row("j/k g/G", "Waves pane: move the row cursor / top / bottom"),
        row("PgUp / PgDn", "Waves pane: page the rows"),
        row("Enter / Space", "Waves pane: fold / unfold a wave; on a plan, jump to its agent"),
        row("e", "Waves pane: edit the plan's PLAN.md at its objective"),
        row("Left / Esc", "Waves pane: back to the phase list"),
        row("Enter", "Agents sub-tab: open the agent's plan in the Phases Waves pane"),
        Line::from(""),
        // ── The Phases tab's Owner block (36-04, D-21; 37-07). Expanding and
        // folding, plus the four inbox actions `v o A y` on the selected group
        // (37-03, 37-05, 37-06, 37-07), listed as one row. Every description is
        // unique in this body and ends in `(detail view)`. Ends with one blank row.
        heading("Phases Owner Block (detail view)"),
        Line::from(""),
        row("Up / k", "Phases tab: from the first phase, enter the Owner block above it (detail view)"),
        row("j/k g/G", "Owner block: move the row cursor / top / bottom (detail view)"),
        row("PgUp / PgDn", "Owner block: page the rows (detail view)"),
        row("Enter", "Owner block: open the selected group's action menu; on a check or file line open the file there; on the fold line open or close the fold (detail view)"),
        row("Space", "Owner block: expand or collapse the selected group or fold (detail view)"),
        row("Left / Right", "Owner block: collapse / expand the selected group; on the fold line move between the folds (detail view)"),
        row("h / l", "Owner block: the same as Left / Right (detail view)"),
        row("j/k Enter Esc", "Owner block action menu: move, run the selected action, close; a key letter runs its action at once (detail view)"),
        row("v o A y x", "Owner block: run, open, acknowledge, copy or settle the selected group or check, as in the inbox (detail view)"),
        row("Esc", "Owner block: back to the phase list, or the tab bar when it is empty (detail view)"),
        Line::from(""),
        // ── The mouse (quick 260926-dyf, D-07). Every description is unique
        // in this body. Ends with one blank row.
        heading("Mouse"),
        Line::from(""),
        // Quick 260926-kes: row clicks on every tab, the Config value click,
        // the Roadmap fold glyph (escaped, per the house rule), the band
        // double-click, and the wheel over text panes.
        row("Click", "Mouse: switch tab / sub-tab; select a row on any tab and focus its pane"),
        row("Click value", "Mouse: Config tab: on the selected row, the same as Enter"),
        row("Click \u{25B8}/\u{25BE}", "Mouse: Roadmap: fold / unfold that milestone band"),
        row("Double-click", "Mouse: open the row, the same as Enter (Space on a Roadmap band)"),
        row("Wheel", "Mouse: move the selection, or scroll the pane, under the pointer"),
        row("M", "Toggle mouse capture on / off (dashboard and detail view)"),
        row(
            "Shift+drag",
            "Select and copy text while mouse capture is on (terminal-dependent)",
        ),
        Line::from(""),
    ]);

    // ── The Driver tab (Phase 18). There is deliberately no pane-focus
    // mode: the output pane's default is to follow its tail, so scrolling
    // is the exception rather than a second mode the user has to track.
    //
    // The whole section — heading, blank line, its rows and its trailing
    // blank — goes together when the experimental surfaces are off; the
    // blank line above is the one that survives, so the Filter Syntax
    // heading below has exactly one blank before it either way.
    if experimental {
        lines.extend([
            // D3: the literal word EXPERIMENTAL on the help screen's Driver
            // heading, one of the two places it must appear. The em dash is
            // the separator `app.rs` already uses in its status strings.
            heading("Driver Tab (detail view) \u{2014} EXPERIMENTAL"),
            Line::from(""),
            row("Shift+D", "Jump to the Driver tab from any detail tab"),
            row("j / k", "Move the run selection"),
            row("[ / ]", "Move the item cursor in the selected run"),
            row("PgUp / PgDn", "Scroll the LOG.md tail"),
            row("f", "Toggle following the LOG.md tail"),
            row("G", "Jump to the LOG.md tail and follow again"),
            row("c", "Set control: run, pause or stop (writes DIRECTION.md)"),
            row(
                "a",
                "Answer the item under the cursor (also sets hold: false)",
            ),
            row("u", "Take the item under the cursor off hold"),
            row("e", "Edit this run's DIRECTION.md in $EDITOR"),
            // The continuation of the `e` row (RESEARCH Pitfall 7, `[inferred —
            // audit]`): a GUI editor that returns at once leaves the file unchanged.
            row("", "$VISUAL/$EDITOR must be a terminal editor or"),
            row("", "a blocking wrapper script; a GUI editor that"),
            row("", "returns at once sees an unchanged file."),
            row(
                "s",
                "Start a new run: name it, edit it, check it, launch it",
            ),
            row(
                "R",
                "Launch or relaunch this run (asks first, shows the spend ceiling)",
            ),
            row("x", "Kill this run's sandbox now (asks first)"),
            // The Driver tab's `o` is the only opt-in key (the dashboard's was retired
            // in Phase 31, D-03).
            row("o", "Toggle driver opt-in for this project"),
            // Quick 261103-f5y: one-off sandboxed tasks, no driver run needed.
            row(
                "t",
                "One-off task: pick a todo or type one; q = /gsd-quick, f = /gsd-fast (asks first); starts another run even while one is live",
            ),
            row(
                "T",
                "One-off runs: j/k select, Enter details; m merge, p push, D discard, x stop (TERM, then KILL), X kill now, z pause, u resume (b from its branch, M merge checkout's branch first), e SUMMARY, d merge diff (o: full diff in $EDITOR)",
            ),
            row(
                "v",
                "In T: v live view of the selected run (r: its newest conflict-resolver session; PgUp/PgDn, j/k, f, G; Esc closes)",
            ),
            row(
                "x",
                "In T or the live view: x stop (TERM, then KILL after 10 s), X kill now, z pause (commit, report partial, end), u resume a paused, stopped or killed run (or retry a paused landing); each asks first. On a run being landed x/X/z act on its conflict resolver",
            ),
            row("i", "In the live view: send a message to the running agent"),
            row(
                "b",
                "In the live view: set or clear the soft spend cap (judged against the lower-bound estimate; asks the agent to wrap up, then stops it)",
            ),
            Line::from(""),
            // ── The run-state legend (30-01, D-04): glyph, word and gloss for every
            // status the run list can show, glyphs from the `driver_run` constants.
            heading("Driver Run States"),
            Line::from(""),
        ]);
        for (glyph, word, gloss) in super::driver_run::RUN_STATES_LEGEND {
            lines.push(Line::from(format!("  {glyph} {word:<16} {gloss}")));
        }
        lines.push(Line::from(""));
        // ── The item-state legend (30-02, D-06): every state an item row can show,
        // glyphs from the `driver_run` constants.
        lines.push(heading("Driver Item States"));
        lines.push(Line::from(""));
        for (glyph, word, gloss) in super::driver_run::ITEM_STATES_LEGEND {
            lines.push(Line::from(format!("  {glyph} {word:<16} {gloss}")));
        }
        lines.push(Line::from(""));
    }

    lines.extend([
        heading("Filter Syntax"),
        Line::from(""),
        row("/term", "Search all columns"),
        row("/term/n", "Search name only"),
        row("/term/p", "Search phase only"),
        row("/term/s", "Search status only"),
        row("/term/h", "Search all columns, needs-a-human rows only"),
        row("//h", "Every project waiting on a human"),
        row("/term/y", "Search all columns, owner-work rows only"),
        row("//y", "Every project with owner work (decide, test or fix)"),
        row(
            "//y test",
            "Owner work in one lane: test, decide or fix (short: //yt //yd //yf)",
        ),
        Line::from(""),
        // ── What the You column and the summary line say (36 D-21). Only
        // surfaces this build has; the inbox screen's own section follows.
        heading("Owner Work"),
        Line::from(""),
        row(
            "You",
            "Dashboard column, 100+ columns wide: what waits on you in the current milestone",
        ),
        row(
            "decide N",
            "N rulings wait on you (confirmations, handoffs, open questions)",
        ),
        row(
            "test N",
            "N checks only you can run; \u{2192} closes M = M phases that close by testing alone",
        ),
        row(
            "fix N ph",
            "N phases need code (failed checks, gaps, unreadable checks); without ph, a debug investigation counts too",
        ),
        row(
            "\u{b7}",
            "Nothing waits on you here (blocked work is not yours to act on)",
        ),
        row("(+N old)", "N more test, decide or fix items in archived milestones (detail Old debt adds blocked ones)"),
        row("(blank)", "No owner data: not loaded yet, or the folder or its .planning/ is gone"),
        Line::from(""),
        // ── The inbox screen (37-07, D-20). Keys in the overlay's ASCII
        // vocabulary (the glyph scan forbids raw arrows under src/ui/). Every
        // description is unique in this body, so the whole-row assertions can
        // tell a row from a same-key row elsewhere. Ends with one blank row.
        heading("Owner Inbox"),
        Line::from(""),
        row("1 2 3 4", "Show one lane: Test, Decide, Fix, Blocked (press the key again for the default view)"),
        row("a", "Show all four lanes, Blocked included"),
        row("j/k Up/Down", "Move the cursor; PgUp/PgDn page, Home/End jump to the first or last row"),
        row("Enter", "Open the selected group's action menu: its keys, commands and why an action is unavailable; on a check or file line, open the file there, read-only; on the fold line, open or close a fold (inbox)"),
        row("Space", "Expand or collapse the selected group or fold (inbox)"),
        row("Left / Right", "Collapse / expand the selected group; on the fold line, move between Old debt, Stale, Acknowledged and Triage (inbox)"),
        row("h / l", "The same as Left / Right (inbox)"),
        row("j/k Enter Esc", "In the action menu: move, run the selected action, close; a key letter runs its action at once (inbox)"),
        row("g", "Go to the project: detail view, Phases tab, on the same group when visible there"),
        row("o", "Open the group's source file, read-only (never your editor)"),
        row("v", "Run the group's command in its project through your multiplexer; a live session is focused instead and you type the command there"),
        row("A", "Acknowledge = hide, not resolve: gsd-core marks the group's file and all its items leave the lanes until the file changes; no result is recorded and the phase stays open; uncommitted, asks first"),
        row("x", "Settle = record as skipped: the selected check or phase becomes won't do, deferred permanently or moved to phase M (via /gsd-verify-work), so the phase can close; asks first"),
        row("y", "Copy the group as a plain checklist (wl-copy, xclip, xsel, pbcopy, clip.exe, else OSC 52)"),
        row("Stale", "Fold of entries idle for longer than preferences.owner.fold_days (default 90); still counted, Enter lists them"),
        // One row per label, the label as its pseudo-key under `Labels` (the
        // 14-cell `looks resolved` does not fit the 13-cell key column).
        row("Labels", "Label only, never moves or hides a row:"),
        row("", "decision?       the text reads like a ruling"),
        row("", "looks resolved  the text says it is fixed"),
        row("Esc / q", "Back to the dashboard (the dashboard selection is unchanged)"),
        Line::from(""),
        heading("Status Column"),
        Line::from(""),
        row(
            "D R P E V",
            &format!(
                "Discuss, Research, Plan, Execute, Verify of the phase the row names: capital = reached, small = next, {} = later",
                crate::ui::glyphs::BULLET_OPERATOR
            ),
        ),
        Line::from(""),
        // ── The badge legend. Glyph plus text label on every row, so nothing
        // is carried by color alone.
        heading("Dashboard Badges"),
        Line::from(""),
    ]);

    for (glyph, meaning) in BADGE_LEGEND {
        // The driven, crashed, stale and unknown badges are the dashboard's
        // driver surface; with the experimental features off `row_badge` can
        // never yield them, so documenting them would name a glyph nothing
        // paints.
        if !experimental && DRIVER_ONLY_BADGES.contains(&glyph) {
            continue;
        }
        lines.push(Line::from(format!("  {glyph} {meaning}")));
    }
    lines.push(Line::from(""));

    // ── The work-state legend (quick 260929-szq): merged vs unmerged work.
    lines.push(heading("Work State"));
    lines.push(Line::from(""));
    for (key, meaning) in work_state_legend() {
        lines.push(row(&key, &meaning));
    }
    lines.push(Line::from(""));

    // Two lines, each within the 62-cell inner width of the 80x24 popup.
    for hint in [
        "Press ? or Esc to close   Up/Down, PgUp/PgDn scroll",
        "Any other key: highlight its rows (again: next match)",
    ] {
        lines.push(Line::from(Span::styled(
            hint.to_string(),
            Style::default().add_modifier(Modifier::DIM),
        )));
    }

    lines
}

/// The character a row's text starts at under `heading`; the continuation rows
/// hang under it. Key rows are built by [`row`], the legends by [`help_lines`].
fn text_column(heading: &str, text: &str) -> usize {
    if !text.starts_with("  ") {
        return 0;
    }
    match heading {
        // Two blanks, the badge (a glyph and a blank), a blank.
        "Dashboard Badges" => 5,
        // Two blanks, the glyph, the 16-cell state word, a blank after each.
        "Driver Run States" | "Driver Item States" => 21,
        _ => 16,
    }
}

/// `lines` with every line wider than `width` cells wrapped at spaces, each
/// continuation indented to its row's text column. No text is dropped.
fn wrap_body(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::with_capacity(lines.len() * 2);
    let mut heading = String::new();
    for line in lines {
        let text = line_text(&line);
        if !text.is_empty() && !text.starts_with("  ") {
            heading.clone_from(&text);
        }
        if cells(&text) <= width {
            out.push(line);
            continue;
        }
        let column = text_column(&heading, &text);
        let head: String = text.chars().take(column).collect();
        let indent = cells(&head);
        let style = line.spans.first().map_or(Style::default(), |s| s.style);
        let mut skip = column;
        let rest: Vec<Span<'static>> = line
            .spans
            .iter()
            .map(|span| {
                let cut = skip.min(span.content.chars().count());
                skip -= cut;
                Span::styled(
                    span.content.chars().skip(cut).collect::<String>(),
                    span.style,
                )
            })
            .collect();
        let pieces = wrap_line(&Line::from(rest), width.saturating_sub(indent));
        for (i, piece) in pieces.into_iter().enumerate() {
            let lead = if i == 0 {
                head.clone()
            } else {
                " ".repeat(indent)
            };
            let mut spans = vec![Span::styled(lead, style)];
            spans.extend(piece.spans);
            out.push(Line::from(spans));
        }
    }
    out
}

crate::ui::screens::adjudicate_screen!(
    HelpScreen,
    crate::ui::screens::RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY,
    "Draws `help_lines(ctx.experimental)`: keybindings, the filter grammar \
     and two legends, every byte of it authored in this repository. The one \
     value it takes from `AppContext` is a startup-resolved bool that selects \
     between two authored bodies — no borrowed text, no identity, no project \
     state. It `Clear`s its popup area and paints no background, so nothing \
     attacker-influenced reaches a cell. Checked, not claimed: the fixture \
     registers the hostile identity and puts a hostile project state behind \
     it, and the probe asserts the clean stem is absent from the buffer. The \
     title also names the key the user pressed: `key_label` builds that name \
     from fixed names and ASCII-graphic chars only, and shows any other char \
     as its U+XXXX code.",
);

impl Screen for HelpScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        let vp = self.viewport.get();
        match code {
            KeyCode::Char('?') | KeyCode::Esc => {
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            // Down-direction: add the delta, **then** clamp (UIFIX-04).
            KeyCode::Down => {
                self.scroll_offset = clamp_scroll(
                    self.scroll_offset.saturating_add(1),
                    vp.total_lines,
                    vp.visible_height,
                );
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::PageDown => {
                self.scroll_offset = clamp_scroll(
                    self.scroll_offset.saturating_add(page_lines(vp)),
                    vp.total_lines,
                    vp.visible_height,
                );
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            // Up-direction: clamp **first**, subtract second. The other order is
            // the UIFIX-04 defect — an offset parked past the end swallows the
            // first press and the viewport appears frozen.
            KeyCode::Up => {
                self.scroll_offset =
                    clamp_scroll(self.scroll_offset, vp.total_lines, vp.visible_height)
                        .saturating_sub(1);
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::PageUp => {
                self.scroll_offset =
                    clamp_scroll(self.scroll_offset, vp.total_lines, vp.visible_height)
                        .saturating_sub(page_lines(vp));
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            // Every other key is a find (quick 261118-tki): mark the rows whose key
            // column lists it. Modifier-only and null events change nothing.
            _ => {
                if let Some(key) = HelpKey::pressed(code, modifiers) {
                    self.find(key, ctx.experimental);
                    ctx.needs_redraw = true;
                }
                ScreenAction::None
            }
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        // Help renders as an overlay on top of whatever is below
        let popup_area = centered_rect(area, POPUP_WIDTH_PCT, POPUP_HEIGHT_PCT);
        frame.render_widget(Clear, popup_area);

        self.width.set(area.width);
        let mut help_text = self.body(ctx.experimental);
        let mut title = " Help ".to_string();
        match self.highlight {
            Some(Highlight::Found { key, current }) => {
                let entries = help_entries(&help_text);
                let matched = matching_entries(&entries, key);
                if !matched.is_empty() {
                    let current = current.min(matched.len() - 1);
                    title = format!(
                        " Help  {}: {}/{} ",
                        key_label(key),
                        current + 1,
                        matched.len()
                    );
                    help_text = apply_highlight(help_text, &entries, &matched, current);
                }
            }
            Some(Highlight::Missing { key }) => {
                title = format!(" Help  no help entry for {} ", key_label(key));
            }
            None => {}
        }
        let mut block = popup_block().title(title);
        let inner = block.inner(popup_area);

        // Record for the key handler, which cannot see this pass.
        let total_lines = help_text.len() as u16;
        self.viewport.set(ViewportMetrics {
            total_lines,
            visible_height: inner.height,
        });
        let offset = clamp_scroll(self.scroll_offset, total_lines, inner.height);

        if more_below(offset, total_lines, inner.height) {
            block = block.title_bottom(Line::styled(
                format!(" {MORE_INDICATOR} "),
                Style::default().fg(Color::DarkGray),
            ));
        }
        let paragraph = Paragraph::new(help_text).block(block).scroll((offset, 0));
        frame.render_widget(paragraph, popup_area);
    }

    fn name(&self) -> &str {
        "help"
    }
}

/// Whether content extends below the viewport at `offset`.
///
/// Split out so the indicator's condition is assertable without a frame, and
/// expressed as a comparison rather than as a second max-scroll subtraction —
/// the one arithmetic shape this file must not grow a copy of.
pub(super) fn more_below(offset: u16, total_lines: u16, visible_height: u16) -> bool {
    offset.saturating_add(visible_height) < total_lines
}

/// The marker a row carries when it is the current match (ASCII, so the
/// `src/ui` glyph scan never sees it). It replaces the row's two-space indent.
const CURRENT_MATCH_MARKER: &str = "> ";
/// The marker every other matching row carries.
const MATCH_MARKER: &str = "* ";

/// A key as the help body names it, or as a key press reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HelpKey {
    code: KeyCode,
    ctrl: bool,
}

impl HelpKey {
    fn plain(c: char) -> Self {
        Self {
            code: KeyCode::Char(c),
            ctrl: false,
        }
    }

    fn of(code: KeyCode) -> Self {
        Self { code, ctrl: false }
    }

    /// A key press as the help body would name it. Shift is ignored (chars carry
    /// their case), except that an ASCII lowercase char reported with SHIFT is
    /// uppercased, since some keyboard protocols send Shift+d that way. Ctrl is
    /// part of the key. Alt is ignored. Modifier-only and null events are not keys.
    fn pressed(code: KeyCode, modifiers: KeyModifiers) -> Option<Self> {
        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
        let code = match code {
            KeyCode::Modifier(_) | KeyCode::Null => return None,
            KeyCode::Char(c) if ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            KeyCode::Char(c) if modifiers.contains(KeyModifiers::SHIFT) => {
                KeyCode::Char(c.to_ascii_uppercase())
            }
            other => other,
        };
        Some(Self { code, ctrl })
    }
}

/// The headings whose rows never name a key: their first column holds filter
/// syntax, a counter label or a glyph. Every other heading is a key section.
const NON_KEY_SECTIONS: [&str; 7] = [
    "Filter Syntax",
    "Owner Work",
    "Status Column",
    "Dashboard Badges",
    "Work State",
    "Driver Run States",
    "Driver Item States",
];

/// The keys one key-column label lists, or the first piece that is not a key.
fn key_tokens(label: &str) -> Result<Vec<HelpKey>, String> {
    if label.trim() == "/" {
        return Ok(vec![HelpKey::plain('/')]);
    }
    let mut keys = Vec::new();
    for word in label.split_whitespace().filter(|w| *w != "/") {
        for piece in word.split('/').filter(|p| !p.is_empty()) {
            keys.extend(piece_keys(piece)?);
        }
    }
    Ok(keys)
}

/// The keys one `/`-free piece of a key column names. Case-sensitive.
fn piece_keys(piece: &str) -> Result<Vec<HelpKey>, String> {
    let mut chars = piece.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Ok(vec![HelpKey::plain(c)]);
    }
    let code = match piece {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "Space" => KeyCode::Char(' '),
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "Shift+Tab" => KeyCode::BackTab,
        _ => return composite_keys(piece).ok_or_else(|| piece.to_string()),
    };
    Ok(vec![HelpKey::of(code)])
}

/// `Shift+<letter>`, `Ctrl+<char>` and `<digit>-<digit>` pieces.
fn composite_keys(piece: &str) -> Option<Vec<HelpKey>> {
    let single = |rest: &str| {
        let mut chars = rest.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    };
    if let Some(c) = piece.strip_prefix("Shift+").and_then(single) {
        return c
            .is_ascii_alphabetic()
            .then(|| vec![HelpKey::plain(c.to_ascii_uppercase())]);
    }
    if let Some(c) = piece.strip_prefix("Ctrl+").and_then(single) {
        return Some(vec![HelpKey {
            code: KeyCode::Char(c.to_ascii_lowercase()),
            ctrl: true,
        }]);
    }
    let b = piece.as_bytes();
    if b.len() == 3
        && b[0].is_ascii_digit()
        && b[1] == b'-'
        && b[2].is_ascii_digit()
        && b[0] <= b[2]
    {
        return Some(
            (b[0]..=b[2])
                .map(|d| HelpKey::plain(char::from(d)))
                .collect(),
        );
    }
    None
}

/// The first words of key-section labels that are not keys: the mouse gestures
/// and the inbox's pseudo-keys. Anything else must tokenize (the coverage test).
const NON_KEY_LABELS: [&str; 6] = [
    "Click",
    "Double-click",
    "Wheel",
    "Shift+drag",
    "Stale",
    "Labels",
];

/// One key-section row of the help body (with its continuation rows).
#[derive(Clone, Debug)]
struct HelpEntry {
    /// The first and last line of the entry.
    first: usize,
    last: usize,
    keys: Vec<HelpKey>,
    /// The label is one of [`NON_KEY_LABELS`]: it names no key on purpose. Only the
    /// coverage test reads it (it tells an exempt entry from one that failed to
    /// tokenize), hence the allow.
    #[cfg_attr(not(test), allow(dead_code))]
    exempt: bool,
}

fn line_text(line: &Line<'static>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

/// The key rows of a help body, read from the key column only (never from a
/// description). Indexed by chars: `row()` pads by chars.
fn help_entries(lines: &[Line<'static>]) -> Vec<HelpEntry> {
    let mut entries: Vec<HelpEntry> = Vec::new();
    let mut key_section = false;
    let mut open = false;
    for (i, line) in lines.iter().enumerate() {
        let text = line_text(line);
        if text.is_empty() {
            open = false;
        } else if !text.starts_with("  ") {
            key_section = !NON_KEY_SECTIONS.contains(&text.as_str());
            open = false;
        } else if key_section {
            let label: String = text.chars().skip(2).take(13).collect();
            let label = label.trim();
            if label.is_empty() {
                if let (true, Some(entry)) = (open, entries.last_mut()) {
                    entry.last = i;
                }
            } else {
                let exempt = label
                    .split_whitespace()
                    .next()
                    .is_some_and(|w| NON_KEY_LABELS.contains(&w));
                let keys = if exempt {
                    Vec::new()
                } else {
                    key_tokens(label).unwrap_or_default()
                };
                entries.push(HelpEntry {
                    first: i,
                    last: i,
                    keys,
                    exempt,
                });
                open = true;
            }
        } else {
            open = false;
        }
    }
    entries
}

/// The indexes of the entries that list `key`, in body order.
fn matching_entries(entries: &[HelpEntry], key: HelpKey) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.keys.contains(&key))
        .map(|(i, _)| i)
        .collect()
}

/// What the last key press found.
#[derive(Clone, Copy, Debug)]
enum Highlight {
    /// `current` indexes the matching entries, in body order.
    Found { key: HelpKey, current: usize },
    /// No key column lists `key`.
    Missing { key: HelpKey },
}

/// The offset that shows `line`: the current one when the line is already
/// visible, else [`clamp_scroll`] with the line on the top row, or at the view's
/// maximum near the end.
fn reveal_offset(offset: u16, line: usize, vp: ViewportMetrics) -> u16 {
    let top = clamp_scroll(offset, vp.total_lines, vp.visible_height);
    let line = u16::try_from(line).unwrap_or(u16::MAX);
    if (top..top.saturating_add(vp.visible_height)).contains(&line) {
        top
    } else {
        clamp_scroll(line, vp.total_lines, vp.visible_height)
    }
}

/// `lines` with every row of every matched entry marked: `> ` plus
/// REVERSED|BOLD on the current one, `* ` plus BOLD on the others. The marker
/// replaces the two-space indent, so the key column stays aligned and the line
/// count does not change. Style and marker carry the meaning, never color.
fn apply_highlight(
    lines: Vec<Line<'static>>,
    entries: &[HelpEntry],
    matched: &[usize],
    current: usize,
) -> Vec<Line<'static>> {
    let mut out = lines;
    for (pos, &entry) in matched.iter().enumerate() {
        let (marker, style) = if pos == current {
            (
                CURRENT_MATCH_MARKER,
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
            )
        } else {
            (MATCH_MARKER, Style::default().add_modifier(Modifier::BOLD))
        };
        let e = &entries[entry];
        for line in out.iter_mut().take(e.last + 1).skip(e.first) {
            let text = line_text(line);
            let rest = text.strip_prefix("  ").unwrap_or(&text);
            *line = Line::from(Span::styled(format!("{marker}{rest}"), style));
        }
    }
    out
}

/// A key's name for the popup title: fixed names and ASCII-graphic chars only,
/// so no control or wide char from a key press ever reaches a cell (T-tki-01).
fn key_label(key: HelpKey) -> String {
    let base = match key.code {
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char(c) if c.is_ascii_graphic() => c.to_string(),
        KeyCode::Char(c) => format!("U+{:04X}", u32::from(c)),
        KeyCode::Enter => "Enter".to_string(),
        KeyCode::Esc => "Esc".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::BackTab => "Shift+Tab".to_string(),
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Delete => "Del".to_string(),
        KeyCode::Insert => "Ins".to_string(),
        KeyCode::Home => "Home".to_string(),
        KeyCode::End => "End".to_string(),
        KeyCode::Up => "Up".to_string(),
        KeyCode::Down => "Down".to_string(),
        KeyCode::Left => "Left".to_string(),
        KeyCode::Right => "Right".to_string(),
        KeyCode::PageUp => "PgUp".to_string(),
        KeyCode::PageDown => "PgDn".to_string(),
        KeyCode::F(n) => format!("F{n}"),
        _ => "that key".to_string(),
    };
    if key.ctrl {
        format!("Ctrl+{base}")
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::screens::driver_confirm::tests::ctx_with_project;

    /// Every rendered row, joined — the form a content assertion can search
    /// without caring which line a phrase landed on.
    fn body() -> String {
        body_with(true)
    }

    /// The same, at a chosen `experimental` flag — the form the 260917-fko
    /// flag-off assertions read.
    fn body_with(experimental: bool) -> String {
        help_lines(experimental)
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The body with every run of whitespace collapsed, so a gloss wrapped
    /// across two rows still reads as one sentence.
    fn flowed() -> String {
        body().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn press(screen: &mut HelpScreen, ctx: &mut AppContext, code: KeyCode) {
        screen.handle_key(code, KeyModifiers::NONE, ctx);
    }

    /// The rows of the screen's cells after drawing `screen` on a `w`x`h` terminal.
    fn drawn(screen: &HelpScreen, ctx: &AppContext, w: u16, h: u16) -> Vec<String> {
        use ratatui::{backend::TestBackend, Terminal};
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("backend");
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(screen, frame, area, ctx);
            })
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buffer.cell((x, y)).expect("cell").symbol().to_owned())
                    .collect::<String>()
            })
            .collect()
    }

    /// Paging down from the top shows every line of the body whole, and the lines
    /// together say every word that was written.
    #[test]
    fn paging_through_the_help_shows_every_row_whole_at_every_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut problems: Vec<String> = Vec::new();
        for experimental in [true, false] {
            ctx.experimental = experimental;
            let authored: Vec<String> = help_lines(experimental).iter().map(line_text).collect();
            for (w, h) in [(80, 24), (100, 30), (50, 10)] {
                let at = format!("{w}x{h} experimental={experimental}");
                let mut screen = HelpScreen::new();
                let mut seen: std::collections::BTreeMap<usize, String> = Default::default();
                loop {
                    let rows = drawn(&screen, &ctx, w, h);
                    let popup =
                        centered_rect(Rect::new(0, 0, w, h), POPUP_WIDTH_PCT, POPUP_HEIGHT_PCT);
                    let vp = screen.viewport.get();
                    let offset = usize::from(screen.scroll_offset());
                    for (i, row) in rows
                        .iter()
                        .skip(usize::from(popup.y) + 1)
                        .take(usize::from(vp.visible_height))
                        .enumerate()
                    {
                        let text: String = row
                            .chars()
                            .skip(usize::from(popup.x) + 1)
                            .take(usize::from(popup.width) - 2)
                            .collect();
                        let text = text.trim_end().to_owned();
                        let line = offset + i;
                        if let Some(before) = seen.insert(line, text.clone()) {
                            if before != text {
                                problems.push(format!("{at}: covered: {before:?} / {text:?}"));
                            }
                        }
                    }
                    let bottom = &rows[usize::from(popup.y + popup.height) - 1];
                    if bottom.contains(MORE_INDICATOR)
                        != more_below(offset as u16, vp.total_lines, vp.visible_height)
                    {
                        problems.push(format!("{at}: wrong mark on the border: {bottom}"));
                    }
                    press(&mut screen, &mut ctx, KeyCode::PageDown);
                    if usize::from(screen.scroll_offset()) == offset {
                        break;
                    }
                }
                let total = usize::from(screen.viewport.get().total_lines);
                let skipped: Vec<usize> = (0..total).filter(|i| !seen.contains_key(i)).collect();
                if !skipped.is_empty() {
                    problems.push(format!("{at}: lines never shown: {skipped:?}"));
                }
                let shown: Vec<String> = seen.into_values().collect();
                // At 50 columns a path is longer than the text column and is split.
                let words = |lines: &[String]| -> Vec<String> {
                    let words = lines.iter().flat_map(|l| l.split_whitespace());
                    if w >= 80 {
                        words.map(str::to_owned).collect()
                    } else {
                        vec![words.collect()]
                    }
                };
                if words(&shown) != words(&authored) {
                    problems.push(format!("{at}: a row is cut"));
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// A screen whose viewport says the content is `total` lines in a `visible`
    /// row window, as a render pass would have recorded.
    fn screen_with_viewport(total: u16, visible: u16) -> HelpScreen {
        let screen = HelpScreen::new();
        screen.viewport.set(ViewportMetrics {
            total_lines: total,
            visible_height: visible,
        });
        screen
    }

    /// The Backlog tab's one-off row (quick 261103-ubn), built through `row()`.
    fn backlog_t_row() -> String {
        row(
            "t",
            "Backlog tab: start the selected item as a one-off /gsd-quick run (experimental)",
        )
        .spans[0]
            .content
            .to_string()
    }

    #[test]
    fn the_backlog_one_off_row_is_documented_only_with_the_flag_on() {
        let on = body_with(true);
        assert_eq!(
            on.lines().filter(|line| *line == backlog_t_row()).count(),
            1,
            "{on}"
        );
        let off = body_with(false);
        assert!(
            !off.lines().any(|line| line == backlog_t_row()),
            "a row for a key that is inert with the flag off:\n{off}"
        );
        assert!(!off.contains("start the selected item as a one-off"));
    }

    #[test]
    fn help_lines_documents_every_key_this_phase_binds() {
        let text = body();
        // Asserted as **whole rows**, not as substrings. `text.contains("x")`
        // is satisfied by the word "next" and `contains("s")` by almost
        // anything, so a substring check on a one-letter key is vacuous —
        // exactly the shape of gate this phase exists to stop shipping.
        // Building the expected row through the same `row()` helper the body
        // uses means the assertion is "this key is documented, with this
        // meaning, on its own row".
        for expected in driver_rows() {
            assert!(
                text.lines().any(|line| line == expected),
                "the help screen is the ONLY place keys are documented, and \
                 the row {expected:?} is missing from it:\n{text}"
            );
        }
        // 37-07 D-20: the inbox screen's section and the Owner block's `v o A y`
        // row, each asserted as a whole row.
        let heading_at = text
            .lines()
            .position(|line| line == "Owner Inbox")
            .expect("the Owner Inbox heading");
        let after_work = text
            .lines()
            .position(|line| line == "Owner Work")
            .expect("the Owner Work heading");
        assert!(
            after_work < heading_at,
            "the inbox section follows Owner Work"
        );
        for (key, description) in [
            (
                "1 2 3 4",
                "Show one lane: Test, Decide, Fix, Blocked (press the key again for the default view)",
            ),
            ("a", "Show all four lanes, Blocked included"),
            (
                "j/k Up/Down",
                "Move the cursor; PgUp/PgDn page, Home/End jump to the first or last row",
            ),
            (
                "Enter",
                "Open the selected group's action menu: its keys, commands and why an action is unavailable; on a check or file line, open the file there, read-only; on the fold line, open or close a fold (inbox)",
            ),
            (
                "Space",
                "Expand or collapse the selected group or fold (inbox)",
            ),
            (
                "Left / Right",
                "Collapse / expand the selected group; on the fold line, move between Old debt, Stale, Acknowledged and Triage (inbox)",
            ),
            ("h / l", "The same as Left / Right (inbox)"),
            (
                "j/k Enter Esc",
                "In the action menu: move, run the selected action, close; a key letter runs its action at once (inbox)",
            ),
            (
                "g",
                "Go to the project: detail view, Phases tab, on the same group when visible there",
            ),
            ("o", "Open the group's source file, read-only (never your editor)"),
            (
                "v",
                "Run the group's command in its project through your multiplexer; a live session is focused instead and you type the command there",
            ),
            (
                "A",
                "Acknowledge = hide, not resolve: gsd-core marks the group's file and all its items leave the lanes until the file changes; no result is recorded and the phase stays open; uncommitted, asks first",
            ),
            (
                "x",
                "Settle = record as skipped: the selected check or phase becomes won't do, deferred permanently or moved to phase M (via /gsd-verify-work), so the phase can close; asks first",
            ),
            (
                "y",
                "Copy the group as a plain checklist (wl-copy, xclip, xsel, pbcopy, clip.exe, else OSC 52)",
            ),
            (
                "Stale",
                "Fold of entries idle for longer than preferences.owner.fold_days (default 90); still counted, Enter lists them",
            ),
            ("Labels", "Label only, never moves or hides a row:"),
            ("", "decision?       the text reads like a ruling"),
            ("", "looks resolved  the text says it is fixed"),
            (
                "Esc / q",
                "Back to the dashboard (the dashboard selection is unchanged)",
            ),
            (
                "v o A y x",
                "Owner block: run, open, acknowledge, copy or settle the selected group or check, as in the inbox (detail view)",
            ),
        ] {
            let lines: Vec<&str> = text.lines().collect();
            let expected = line_text(&row(key, description));
            assert_eq!(
                lines.iter().filter(|line| **line == expected).count(),
                1,
                "the row {expected:?} must appear exactly once:\n{text}"
            );
            assert!(key.chars().count() <= 13, "{key:?} fits the key column");
        }
        // The dashboard sort toggle and the two needs-a-human filter forms.
        assert!(
            text.contains("Toggle sort"),
            "the dashboard sort toggle must be documented:\n{text}"
        );
        // The dashboard's backlog shortcut (260916-vqz). Asserted beside the
        // sort toggle rather than appended to the list above, which is the
        // Driver TAB's section — `b` is a dashboard key and widening that list
        // would misfile it. Still a WHOLE ROW: `text.contains("b")` is
        // satisfied by the word "backlog" itself, by "Toggle", and by most of
        // this file.
        let backlog_row = row("b", "Open project detail on the backlog tab").spans[0]
            .content
            .to_string();
        assert!(
            text.lines().any(|line| line == backlog_row),
            "the dashboard's backlog shortcut must be documented, and the row \
             {backlog_row:?} is missing:\n{text}"
        );
        // Quick 261103-ubn: the Backlog tab's one-off key, flag-on, and directly
        // under the Backlog tab's `e` row.
        let lines: Vec<&str> = text.lines().collect();
        let edit = row(
            "e",
            "Backlog tab: edit the open item where it lives, e.g. ROADMAP.md (detail view)",
        )
        .spans[0]
            .content
            .to_string();
        let at = lines
            .iter()
            .position(|line| *line == edit)
            .expect("the Backlog `e` row");
        assert_eq!(lines[at + 1], backlog_t_row(), "{text}");
        assert!(
            text.contains("/term/h") && text.contains("//h"),
            "both needs-a-human filter forms must be documented:\n{text}"
        );
    }

    #[test]
    fn help_documents_the_owner_block_keys() {
        let text = body();
        let rows: [(&str, &str); 10] = [
            (
                "Up / k",
                "Phases tab: from the first phase, enter the Owner block above it (detail view)",
            ),
            (
                "j/k g/G",
                "Owner block: move the row cursor / top / bottom (detail view)",
            ),
            ("PgUp / PgDn", "Owner block: page the rows (detail view)"),
            (
                "Enter",
                "Owner block: open the selected group's action menu; on a check or file line open the file there; on the fold line open or close the fold (detail view)",
            ),
            (
                "Space",
                "Owner block: expand or collapse the selected group or fold (detail view)",
            ),
            (
                "Left / Right",
                "Owner block: collapse / expand the selected group; on the fold line move between the folds (detail view)",
            ),
            ("h / l", "Owner block: the same as Left / Right (detail view)"),
            (
                "j/k Enter Esc",
                "Owner block action menu: move, run the selected action, close; a key letter runs its action at once (detail view)",
            ),
            (
                "v o A y x",
                "Owner block: run, open, acknowledge, copy or settle the selected group or check, as in the inbox (detail view)",
            ),
            ("Esc", "Owner block: back to the phase list, or the tab bar when it is empty (detail view)"),
        ];
        let lines: Vec<&str> = text.lines().collect();
        for (key, description) in rows {
            let expected = line_text(&row(key, description));
            assert_eq!(
                lines.iter().filter(|l| **l == expected).count(),
                1,
                "the row {expected:?} must appear exactly once:\n{text}"
            );
        }
        // Only what the block binds (37-07, OWN-23): nothing this phase does not
        // build is advertised for it (no mouse action, no injection into a session,
        // no per-item result, no native acknowledge writer).
        let block: String = lines
            .iter()
            .filter(|l| l.contains("Owner block"))
            .copied()
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        for forbidden in ["mouse", "click", "inject", "pass", "fail", "native"] {
            assert!(!block.contains(forbidden), "{forbidden}: {block}");
        }
    }

    /// The frame widths the wrap is checked at: 80 and 100 columns, a narrow one,
    /// and one below the smallest text width.
    const FRAME_WIDTHS: [u16; 4] = [80, 100, 50, 20];

    #[test]
    fn no_wrapped_row_is_wider_than_the_popup_and_continuations_hang_under_the_text() {
        for frame_width in FRAME_WIDTHS {
            let width = text_width(frame_width);
            for experimental in [true, false] {
                let lines = wrap_body(help_lines(experimental), width);
                for line in &lines {
                    assert!(cells(&line_text(line)) <= width, "{frame_width}: {line:?}");
                }
            }
        }
        assert_eq!(text_width(100), 78);
        assert_eq!(text_width(0), MIN_TEXT_WIDTH);
        // Key rows, badge rows and state rows each hang under their own text.
        let width = text_width(50);
        let body: Vec<String> = wrap_body(help_lines(true), width)
            .iter()
            .map(line_text)
            .collect();
        let (state, gloss) = crate::ui::screens::driver_run::RUN_STATES_LEGEND
            .iter()
            .map(|(glyph, word, gloss)| (format!("  {glyph} {word:<16} "), gloss))
            .find(|(start, gloss)| cells(start) + cells(gloss) > width)
            .expect("a state row that wraps");
        assert!(!gloss.is_empty());
        for (start, column) in [
            (format!("  {:<13} Run the group", "v"), 16),
            (format!("  {BADGE_SESSION} an active"), 5),
            (state, 21),
        ] {
            let at = body
                .iter()
                .position(|l| l.starts_with(&start))
                .unwrap_or_else(|| panic!("no row {start:?}"));
            let next = &body[at + 1];
            assert_eq!(next.len() - next.trim_start().len(), column, "{next:?}");
        }
    }

    #[test]
    fn help_opened_on_a_section_starts_at_its_heading() {
        use KeyCode::Char;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for (w, h) in [(80, 24), (100, 30)] {
            let mut inbox = crate::ui::screens::inbox::InboxScreen::new();
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).expect("backend");
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    Screen::render(&inbox, frame, area, &ctx);
                })
                .expect("draw");
            let action = Screen::handle_key(&mut inbox, Char('?'), KeyModifiers::NONE, &mut ctx);
            let ScreenAction::Push(help) = action else {
                panic!("? opens the help");
            };
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    Screen::render(help.as_ref(), frame, area, &ctx);
                })
                .expect("draw");
            let popup = centered_rect(Rect::new(0, 0, w, h), POPUP_WIDTH_PCT, POPUP_HEIGHT_PCT);
            let first: String = (popup.x + 1..popup.x + popup.width - 1)
                .map(|x| {
                    let cell = terminal.backend().buffer().cell((x, popup.y + 1));
                    cell.expect("cell").symbol().to_owned()
                })
                .collect();
            assert_eq!(first.trim_end(), "Owner Inbox", "{w}x{h}");
        }
        assert_eq!(
            HelpScreen::at_section("No such heading", false, 100).scroll_offset(),
            0
        );
    }

    #[test]
    fn help_documents_the_owner_work_column_sort_and_filter() {
        let text = body();
        let rows: [(&str, &str); 12] = [
            (
                "s",
                SORT_ROW,
            ),
            (
                "i",
                "Owner inbox: one list of what waits on you across every project (decide, test, fix)",
            ),
            ("/term/y", "Search all columns, owner-work rows only"),
            ("//y", "Every project with owner work (decide, test or fix)"),
            (
                "//y test",
                "Owner work in one lane: test, decide or fix (short: //yt //yd //yf)",
            ),
            (
                "You",
                "Dashboard column, 100+ columns wide: what waits on you in the current milestone",
            ),
            (
                "decide N",
                "N rulings wait on you (confirmations, handoffs, open questions)",
            ),
            (
                "test N",
                "N checks only you can run; \u{2192} closes M = M phases that close by testing alone",
            ),
            (
                "fix N ph",
                "N phases need code (failed checks, gaps, unreadable checks); without ph, a debug investigation counts too",
            ),
            (
                "\u{b7}",
                "Nothing waits on you here (blocked work is not yours to act on)",
            ),
            ("(+N old)", "N more test, decide or fix items in archived milestones (detail Old debt adds blocked ones)"),
            ("(blank)", "No owner data: not loaded yet, or the folder or its .planning/ is gone"),
        ];
        let lines: Vec<&str> = text.lines().collect();
        for (key, description) in rows {
            let expected = line_text(&row(key, description));
            assert_eq!(
                lines.iter().filter(|l| **l == expected).count(),
                1,
                "the row {expected:?} must appear exactly once:\n{text}"
            );
        }
        let at = |heading: &str| {
            lines
                .iter()
                .position(|l| *l == heading)
                .unwrap_or_else(|| panic!("no {heading} heading:\n{text}"))
        };
        assert!(at("Owner Work") > at("Filter Syntax"));
        assert!(at("Owner Work") < at("Dashboard Badges"));
    }

    #[test]
    fn the_session_badge_legend_names_both_agents() {
        // 260923-lr9: a Codex session lights the same badge as a Claude one.
        assert!(
            flowed().contains("Claude or Codex session"),
            "the session badge legend must name both agents"
        );
    }

    /// The rows of the badge legend, without its heading.
    fn badge_rows(experimental: bool) -> Vec<String> {
        body_with(experimental)
            .lines()
            .skip_while(|line| *line != "Dashboard Badges")
            .skip(2)
            .take_while(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_status_column_section_explains_the_stage_letters() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            let mut rows = text.lines().skip_while(|line| *line != "Status Column");
            let row = rows.nth(2).expect("the stage row");
            assert!(row.starts_with("  D R P E V "), "{row}");
            for part in ["capital = reached", "small = next", "\u{2219} = later"] {
                assert!(row.contains(part), "{row}");
            }
        }
    }

    /// A paused project and one that waits on an external job show the
    /// needs-a-human badge, so the legend names both causes there and has no row
    /// for a badge the dashboard never paints.
    #[test]
    fn the_badge_legend_lists_only_badges_the_dashboard_can_paint() {
        for experimental in [true, false] {
            let rows = badge_rows(experimental);
            assert!(!rows.is_empty());
            for glyph in [
                crate::ui::screens::normal::BADGE_PAUSED,
                crate::ui::screens::normal::BADGE_EXTERNAL_JOB,
            ] {
                assert!(
                    !rows.iter().any(|row| row.contains(glyph.trim())),
                    "{glyph:?}: {rows:#?}"
                );
            }
            let human = rows
                .iter()
                .find(|row| row.contains(BADGE_NEEDS_HUMAN.trim()))
                .expect("the needs-a-human row");
            assert!(
                human.contains("paused") && human.contains("external job"),
                "{human}"
            );
        }
    }

    #[test]
    fn the_badge_legend_names_the_dashboard_glyphs_by_their_constants() {
        let text = body();
        // Compared against the exported constants rather than against literals
        // retyped here: a renamed or re-pointed glyph must fail this test
        // instead of silently making the documentation wrong (T-18-63).
        for glyph in [BADGE_DRIVEN, BADGE_NEEDS_HUMAN, BADGE_SESSION] {
            assert!(
                text.contains(glyph.trim()),
                "the badge legend must name {glyph:?}, which the dashboard \
                 actually paints:\n{text}"
            );
        }
        // Glyph plus text label on every row: nothing is carried by color
        // alone, which a monochrome terminal is the test for.
        for (_, meaning) in BADGE_LEGEND {
            assert!(text.contains(meaning), "missing the meaning {meaning:?}");
        }
    }

    #[test]
    fn the_work_state_legend_is_built_from_the_rendered_glyphs() {
        for experimental in [false, true] {
            let text = body_with(experimental);
            let lines: Vec<&str> = text.lines().collect();
            let at = lines
                .iter()
                .position(|l| *l == "Work State")
                .unwrap_or_else(|| panic!("no Work State heading:\n{text}"));
            let badges = lines
                .iter()
                .position(|l| *l == "Dashboard Badges")
                .expect("the badge legend");
            assert!(at > badges, "Work State follows Dashboard Badges");
            // Whole rows, built from the same constants the surfaces paint
            // (T-18-63): a re-pointed glyph fails here, never silently.
            for (key, meaning) in [
                (
                    format!("{WAVES_GLYPH_DONE} {GLYPH_DONE} done"),
                    "merged into the main branch".to_string(),
                ),
                (
                    format!("{GLYPH_UNMERGED} {LABEL_UNMERGED}"),
                    "finished on a worktree branch, not yet in main".to_string(),
                ),
                (
                    format!("{WAVES_GLYPH_RUNNING} {LABEL_ACTIVE}"),
                    format!(
                        "after a {GLYPH_UNMERGED} hint: its worktree is still locked or has a live agent"
                    ),
                ),
                (
                    format!("{WAVES_GLYPH_RUNNING} running"),
                    "a live agent is working on a worktree".to_string(),
                ),
                (
                    format!("{WAVES_GLYPH_STALLED} stalled"),
                    "locked/dirty worktree, no recent activity".to_string(),
                ),
                (
                    format!("{WAVES_GLYPH_HALTED} halted"),
                    "the plan stopped at a designed halt: its SUMMARY says status: halted"
                        .to_string(),
                ),
                (
                    format!("{WAVES_GLYPH_BLOCKED} blocked"),
                    "waits on a halted plan (depends_on), or its SUMMARY says status: blocked".to_string(),
                ),
                (
                    "@a0973c1".to_string(),
                    "worktree branch (agent id, 7 chars); +N commits ahead, ~N dirty paths"
                        .to_string(),
                ),
                (
                    format!("Dashboard {GLYPH_UNMERGED}N"),
                    "N plans or quick tasks waiting to be merged".to_string(),
                ),
            ] {
                let expected = row(&key, &meaning).spans[0].content.to_string();
                assert!(
                    lines[at..].iter().any(|l| *l == expected),
                    "missing {expected:?}:\n{text}"
                );
                assert_eq!(
                    text.matches(meaning.as_str()).count(),
                    1,
                    "{meaning:?} must be unique in the body"
                );
            }
        }
    }

    /// Phase 31 retired the Driver tab's read-only legacy runs section (D-03): the help
    /// names neither the section nor its `L` toggle, with the experimental features on
    /// or off.
    #[test]
    fn the_help_names_no_legacy_runs_section_and_no_toggle_key() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert!(
                !text.to_lowercase().contains("legacy runs"),
                "experimental={experimental}:\n{text}"
            );
            let toggle_row = row("L", "Show or hide legacy runs (read-only)").spans[0]
                .content
                .to_string();
            assert!(
                !text.lines().any(|line| line == toggle_row),
                "experimental={experimental}:\n{text}"
            );
            assert!(!text.contains("Legacy runs are"), "{text}");
        }
    }

    /// Phase 30 retired message injection (D-02): there is no `i` row and no
    /// `Injected Message States` legend, with the experimental features on or off.
    #[test]
    fn launcher_steer_the_help_has_no_injection_row_and_no_injected_message_legend() {
        use crate::ui::glyphs::{BALLOT_X, CIRCLE_FILLED, CIRCLE_OPEN, INCREMENT};
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert!(
                !text.contains("Injected Message States"),
                "experimental={experimental}:\n{text}"
            );
            let inject_row = row("i", "Inject a message into the live run").spans[0]
                .content
                .to_string();
            assert!(
                !text.lines().any(|line| line == inject_row),
                "experimental={experimental}:\n{text}"
            );
            assert!(!text.contains("Inject a message"), "{text}");
            for (glyph, label) in [
                (CIRCLE_OPEN, "queued"),
                (INCREMENT, "delivered"),
                (CIRCLE_FILLED, "acted-on"),
                (BALLOT_X, "missed"),
            ] {
                let legend_form = format!("{glyph} {label}");
                assert!(
                    !text.contains(&legend_form),
                    "the legend row {legend_form:?} survived (experimental={experimental}):\n{text}"
                );
            }
        }
    }

    /// The Driver section documents the steering keys, in the UI-SPEC order, with the
    /// flag on, and none of them with it off.
    #[test]
    fn launcher_steer_the_help_documents_c_a_and_u_only_with_the_flag_on() {
        let on = body_with(true);
        let lines: Vec<&str> = on.lines().collect();
        let at = |description: &str| {
            lines
                .iter()
                .position(|l| l.contains(description))
                .unwrap_or_else(|| panic!("no row says {description:?}:\n{on}"))
        };
        let g = at("Jump to the LOG.md tail and follow again");
        let c = at("Set control: run, pause or stop (writes DIRECTION.md)");
        let a = at("Answer the item under the cursor (also sets hold: false)");
        let u = at("Take the item under the cursor off hold");
        let e = at("Edit this run's DIRECTION.md in $EDITOR");
        let s = at("Start a new run: name it, edit it, check it, launch it");
        let r = at("Launch or relaunch this run (asks first, shows the spend ceiling)");
        assert!(
            g < c && c < a && a < u && u < e && e < s && s < r,
            "UI-SPEC order:\n{on}"
        );
        // The old start row is gone: `s` no longer asks for a command and a goal.
        assert!(
            !on.contains("Start a run: command, then optional goal"),
            "{on}"
        );
        // The continuation rows warn that the editor must block (Pitfall 7).
        let flow = flowed();
        assert!(
            flow.contains("terminal editor or a blocking wrapper script"),
            "{flow}"
        );
        assert!(flow.contains("GUI editor that returns at once"), "{flow}");
        let off = body_with(false);
        for description in [
            "Set control: run, pause or stop",
            "Answer the item under the cursor",
            "Take the item under the cursor off hold",
            "Edit this run's DIRECTION.md in $EDITOR",
            "Start a new run: name it, edit it, check it, launch it",
            "Launch or relaunch this run",
        ] {
            assert!(!off.contains(description), "{description}:\n{off}");
        }
    }

    #[test]
    fn the_help_screen_never_says_sent_received_or_acknowledged() {
        // `Acknowledged` is also the name of the inbox's fold (37-07), so the fold
        // list is taken out before the word check.
        let text = flowed()
            .to_lowercase()
            .replace("old debt, stale, acknowledged and triage", "");
        // The steering rows must not promise an observation the protocol cannot
        // make: a write to DIRECTION.md is not the driver having applied it (D-28).
        for forbidden in ["sent", "received", "acknowledged"] {
            assert!(
                !text.contains(forbidden),
                "the word {forbidden:?} is forbidden on this surface (D-28):\n{text}"
            );
        }
    }

    #[test]
    fn page_down_then_page_up_returns_to_the_top() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = screen_with_viewport(200, 20);

        press(&mut screen, &mut ctx, KeyCode::PageDown);
        assert_eq!(screen.scroll_offset(), 19, "one row stays on screen");
        press(&mut screen, &mut ctx, KeyCode::PageUp);
        assert_eq!(
            screen.scroll_offset(),
            0,
            "one page down and one page up is a round trip"
        );
        // A page moves at least one row and at most `PAGE_SCROLL_LINES`.
        for (visible, step) in [(0, 1), (1, 1), (2, 1), (19, 18), (60, PAGE_SCROLL_LINES)] {
            let mut screen = screen_with_viewport(200, visible);
            press(&mut screen, &mut ctx, KeyCode::PageDown);
            assert_eq!(screen.scroll_offset(), step, "{visible} rows");
        }
    }

    #[test]
    fn page_up_at_the_top_stays_at_the_top() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = screen_with_viewport(200, 20);

        press(&mut screen, &mut ctx, KeyCode::PageUp);
        press(&mut screen, &mut ctx, KeyCode::Up);
        assert_eq!(screen.scroll_offset(), 0, "u16 must not wrap under zero");
    }

    #[test]
    fn j_and_k_highlight_rows_instead_of_scrolling() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = screen_with_viewport(200, 20);

        let title = find_char(&mut screen, &mut ctx, 'j');
        let total = matches_of(&ctx, HelpKey::plain('j')).len();
        assert!(total >= 2);
        assert!(title.contains(&format!("j: 1/{total} ")), "{title}");
        assert_eq!(screen.scroll_offset(), 0, "the first `j` row is visible");
        // The arrows still scroll.
        press(&mut screen, &mut ctx, KeyCode::Down);
        assert_eq!(screen.scroll_offset(), 1);
        let title = find_char(&mut screen, &mut ctx, 'k');
        assert!(title.starts_with("\u{250c} Help  k: "), "{title}");
    }

    #[test]
    fn esc_and_question_mark_close_the_overlay_while_a_highlight_is_active() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for closer in [KeyCode::Esc, KeyCode::Char('?')] {
            let mut screen = HelpScreen::new();
            press(&mut screen, &mut ctx, KeyCode::Char('s'));
            assert!(screen.highlight.is_some());
            let action = Screen::handle_key(&mut screen, closer, KeyModifiers::NONE, &mut ctx);
            assert!(matches!(action, ScreenAction::Pop), "{closer:?}");
        }
    }

    #[test]
    fn the_closing_hint_names_the_scroll_keys_and_the_find() {
        let lines = body();
        let tail: Vec<&str> = lines.lines().rev().take(2).collect();
        assert_eq!(
            tail,
            [
                "Any other key: highlight its rows (again: next match)",
                "Press ? or Esc to close   Up/Down, PgUp/PgDn scroll",
            ]
        );
        for line in &tail {
            assert!(line.chars().count() <= 62, "{line}");
        }
    }

    #[test]
    fn scrolling_past_the_end_clamps_and_the_first_page_up_still_moves() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        // 50 lines in a 20-row window: the last page starts at 30.
        let mut screen = screen_with_viewport(50, 20);

        for _ in 0..10 {
            press(&mut screen, &mut ctx, KeyCode::PageDown);
        }
        assert_eq!(
            screen.scroll_offset(),
            30,
            "the offset clamps to total - visible and does not grow past it"
        );

        // The UIFIX-04 backstop: because the up arm clamps FIRST and subtracts
        // second, the very first PageUp after repeated over-scrolling moves.
        press(&mut screen, &mut ctx, KeyCode::PageUp);
        assert_eq!(screen.scroll_offset(), 30 - 19);
    }

    #[test]
    fn the_more_indicator_appears_only_while_content_extends_below_the_viewport() {
        assert!(
            more_below(0, 60, 20),
            "sixty lines in a twenty-row window has more below"
        );
        assert!(
            !more_below(40, 60, 20),
            "at the last page there is nothing below, so the indicator must go"
        );
        assert!(
            !more_below(0, 12, 20),
            "content shorter than the viewport never shows the indicator"
        );
        assert!(
            !more_below(0, 20, 20),
            "content exactly filling the viewport never shows the indicator"
        );
    }

    // ── 260917-fko group 5: the help screen in both flag states ───────────
    //
    // The help screen is the ONLY place keys are documented, which is why it
    // is gated rather than trimmed: with the driver hidden, a driver row would
    // document a tab the user cannot open.

    /// Every driver row this screen carries, built through the same `row()`
    /// helper the body uses — so the flag-off assertion is the absence of
    /// WHOLE ROWS, never the absence of a one-letter key. `text.contains("x")`
    /// is satisfied by the word "next"; a letter-level check here would be
    /// vacuous in exactly the way this repo already refuses.
    fn driver_rows() -> Vec<String> {
        [
            ("Shift+D", "Jump to the Driver tab from any detail tab"),
            ("j / k", "Move the run selection"),
            ("[ / ]", "Move the item cursor in the selected run"),
            ("PgUp / PgDn", "Scroll the LOG.md tail"),
            ("f", "Toggle following the LOG.md tail"),
            ("G", "Jump to the LOG.md tail and follow again"),
            ("c", "Set control: run, pause or stop (writes DIRECTION.md)"),
            (
                "a",
                "Answer the item under the cursor (also sets hold: false)",
            ),
            ("u", "Take the item under the cursor off hold"),
            ("e", "Edit this run's DIRECTION.md in $EDITOR"),
            (
                "s",
                "Start a new run: name it, edit it, check it, launch it",
            ),
            (
                "R",
                "Launch or relaunch this run (asks first, shows the spend ceiling)",
            ),
            ("x", "Kill this run's sandbox now (asks first)"),
            ("o", "Toggle driver opt-in for this project"),
            (
                "t",
                "One-off task: pick a todo or type one; q = /gsd-quick, f = /gsd-fast (asks first); starts another run even while one is live",
            ),
            (
                "T",
                "One-off runs: j/k select, Enter details; m merge, p push, D discard, x stop (TERM, then KILL), X kill now, z pause, u resume (b from its branch, M merge checkout's branch first), e SUMMARY, d merge diff (o: full diff in $EDITOR)",
            ),
            (
                "v",
                "In T: v live view of the selected run (r: its newest conflict-resolver session; PgUp/PgDn, j/k, f, G; Esc closes)",
            ),
            (
                "x",
                "In T or the live view: x stop (TERM, then KILL after 10 s), X kill now, z pause (commit, report partial, end), u resume a paused, stopped or killed run (or retry a paused landing); each asks first. On a run being landed x/X/z act on its conflict resolver",
            ),
            ("i", "In the live view: send a message to the running agent"),
            (
                "b",
                "In the live view: set or clear the soft spend cap (judged against the lower-bound estimate; asks the agent to wrap up, then stops it)",
            ),
        ]
        .into_iter()
        .map(|(key, description)| row(key, description).spans[0].content.to_string())
        .collect()
    }

    #[test]
    fn the_help_screen_documents_no_driver_row_when_experimental_is_off() {
        let on = body_with(true);
        let text = body_with(false);
        for expected in driver_rows() {
            // Present with the flag on, so a reworded row cannot pass by being
            // absent from both bodies.
            assert!(on.lines().any(|line| line == expected), "{expected:?}");
            assert!(
                !text.lines().any(|line| line == expected),
                "the row {expected:?} documents a surface the user cannot \
                 reach with the flag off:\n{text}"
            );
        }
    }

    /// 30-01: the Driver tab's run-state legend names every status the run list
    /// can show, with its glyph, and the glyphs are the `driver_run` constants.
    #[test]
    fn the_driver_run_states_legend_names_every_run_status_with_its_glyph() {
        use crate::ui::screens::driver_run::{
            GLYPH_RUN_CRASHED, GLYPH_RUN_DONE, GLYPH_RUN_LIVE, GLYPH_RUN_PARKED, GLYPH_RUN_STALE,
            GLYPH_RUN_UNKNOWN, GLYPH_RUN_UNLAUNCHED, RUN_STATES_LEGEND,
        };
        let text = body_with(true);
        assert!(
            text.lines().any(|line| line == "Driver Run States"),
            "the legend heading is missing:\n{text}"
        );
        for (glyph, word, _) in RUN_STATES_LEGEND {
            let form = format!("  {glyph} {word:<16} ");
            assert!(
                text.lines().any(|line| line.starts_with(&form)),
                "the legend row for {word:?} is missing:\n{text}"
            );
        }
        // The rows the failing and the waiting states live on, by glyph and word.
        for (glyph, word) in [
            (GLYPH_RUN_LIVE, "running"),
            (GLYPH_RUN_STALE, "stale"),
            (GLYPH_RUN_CRASHED, "crashed"),
            (GLYPH_RUN_UNKNOWN, "liveness unknown"),
            (GLYPH_RUN_UNLAUNCHED, "not launched"),
            (GLYPH_RUN_PARKED, "parked"),
            (GLYPH_RUN_DONE, "done"),
        ] {
            assert!(
                text.contains(&format!("{glyph} {word}")),
                "{glyph} {word}:\n{text}"
            );
        }
        // Glyph, word and gloss: no row carries its meaning in a glyph alone.
        assert!(RUN_STATES_LEGEND
            .iter()
            .all(|(_, word, gloss)| !word.is_empty() && !gloss.is_empty()));
    }

    /// 30-02: the item-state legend names every state an item row can show, with the
    /// glyph the row draws, and goes with the Driver section when the flag is off.
    #[test]
    fn the_driver_item_states_legend_names_every_item_state_with_its_glyph() {
        use crate::ui::screens::driver_run::ITEM_STATES_LEGEND;
        let text = body_with(true);
        assert!(
            text.lines().any(|line| line == "Driver Item States"),
            "the legend heading is missing:\n{text}"
        );
        assert_eq!(
            ITEM_STATES_LEGEND.len(),
            7,
            "the seven item rows of the UI-SPEC"
        );
        for (glyph, word, gloss) in ITEM_STATES_LEGEND {
            assert!(!word.is_empty() && !gloss.is_empty());
            let form = format!("  {glyph} {word:<16} ");
            assert!(
                text.lines().any(|line| line.starts_with(&form)),
                "the legend row for {word:?} is missing:\n{text}"
            );
        }
        for word in ["pending", "running", "done", "parked", "failed", "unseen"] {
            assert!(
                ITEM_STATES_LEGEND.iter().any(|(_, w, _)| *w == word),
                "{word}"
            );
        }
        let off = body_with(false);
        assert!(
            !off.contains("Driver Item States"),
            "the item legend documents a tab the user cannot open:\n{off}"
        );
    }

    #[test]
    fn the_help_screen_has_no_driver_run_states_legend_when_off() {
        let text = body_with(false);
        assert!(
            !text.contains("Driver Run States"),
            "the run-state legend documents a tab the user cannot open:\n{text}"
        );
        assert!(
            !text.contains("liveness unknown") && !text.contains("not launched"),
            "a legend row survived:\n{text}"
        );
    }

    #[test]
    fn the_help_screen_has_no_driver_heading_and_no_injection_legend_when_off() {
        let text = body_with(false);
        assert!(
            !text.contains("Driver Tab"),
            "the Driver section heading must go with its rows:\n{text}"
        );
        assert!(
            !text.contains("Injected Message States"),
            "no injection legend exists any more:\n{text}"
        );
        assert!(
            !text.contains(BADGE_DRIVEN.trim()),
            "the driven badge cannot be painted with the flag off, so naming \
             it in the legend would document a glyph nothing renders:\n{text}"
        );
        // The badges that do not need the driver stay.
        for glyph in [BADGE_NEEDS_HUMAN, BADGE_SESSION] {
            assert!(
                text.contains(glyph.trim()),
                "{glyph:?} is not a driver badge and must stay:\n{text}"
            );
        }
    }

    /// D3's help-screen half: with the flag ON the Driver heading carries the
    /// literal word EXPERIMENTAL.
    #[test]
    fn the_driver_heading_is_marked_experimental_when_the_flag_is_on() {
        let text = body_with(true);
        let heading_line = text
            .lines()
            .find(|line| line.contains("Driver Tab"))
            .unwrap_or_else(|| panic!("the Driver section must be present:\n{text}"));
        assert!(
            heading_line.contains("EXPERIMENTAL"),
            "the Driver section heading must say EXPERIMENTAL in so many \
             letters (D3), and reads {heading_line:?}"
        );
    }

    /// The gating must not leave the seam it cut visible: no run of two blank
    /// lines, and no trailing blank run before the closing hint.
    #[test]
    fn neither_flag_state_leaves_a_double_blank_line_where_a_section_was_cut() {
        for experimental in [false, true] {
            let lines = help_lines(experimental);
            let text: Vec<String> = lines.iter().map(line_text).collect();
            for pair in text.windows(2) {
                assert!(
                    !(pair[0].is_empty() && pair[1].is_empty()),
                    "experimental={experimental}: a removed section left two \
                     blank rows behind:\n{text:#?}"
                );
            }
            assert!(
                !text.last().expect("a non-empty body").is_empty(),
                "experimental={experimental}: the body must not end on a blank \
                 row:\n{text:#?}"
            );
        }
    }

    /// The flag-off body is genuinely shorter — the negative assertions above
    /// cannot all be passing because `body_with` returned nothing.
    #[test]
    fn the_flag_off_help_body_is_shorter_but_still_documents_the_other_keys() {
        let off = help_lines(false).len();
        let on = help_lines(true).len();
        assert!(
            off < on,
            "the flag-off body ({off} rows) must be shorter than the flag-on \
             one ({on} rows)"
        );
        let text = body_with(false);
        for (key, description) in [
            ("j / Down", "Move down"),
            ("b", "Open project detail on the backlog tab"),
            ("e", "Enqueue next action (detail view)"),
            (
                "Space",
                "Roadmap tab: fold / unfold a milestone (detail view)",
            ),
            ("q / Esc", "Quit / Back"),
        ] {
            let expected = row(key, description).spans[0].content.to_string();
            assert!(
                text.lines().any(|line| line == expected),
                "{expected:?} is not a driver row and must survive the \
                 gate:\n{text}"
            );
        }
        assert!(text.contains("Filter Syntax") && text.contains("Dashboard Badges"));
    }

    #[test]
    fn the_body_is_long_enough_that_the_scroll_work_was_required() {
        // The premise of the whole change, pinned: at an 80x24 terminal the
        // grown popup's inner height is 24*90/100 - 2 = 19 rows, and the body is
        // far longer than that. If this ever stops being true the scrolling is
        // still correct, but the claim in the module doc would not be.
        let total = help_lines(true).len();
        assert!(
            total > 19,
            "the help body is {total} rows; the 80x24 popup shows 19, so the \
             popup must scroll"
        );
    }

    /// Phase 24-05: every Roadmap cursor key is documented as a WHOLE row,
    /// exactly once, with the flag on and off (they are not driver keys).
    #[test]
    fn the_roadmap_cursor_keys_are_documented_as_whole_rows() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            for (key, description) in [
                (
                    "j/k g/G",
                    "Roadmap tab: move the phase cursor / top / bottom (detail view)",
                ),
                (
                    "h / l",
                    "Roadmap tab: jump to a dependency / to a phase it unblocks (detail view)",
                ),
                (
                    "[ / ]",
                    "Roadmap tab: previous / next phase in the same wave (detail view)",
                ),
                (
                    "Space",
                    "Roadmap tab: fold / unfold a milestone (detail view)",
                ),
                (
                    "Enter",
                    "Roadmap tab: open the phase in Phases (detail view)",
                ),
            ] {
                let expected = row(key, description).spans[0].content.to_string();
                assert_eq!(
                    text.lines().filter(|line| *line == expected).count(),
                    1,
                    "experimental={experimental}: the row {expected:?} must appear \
                     exactly once:\n{text}"
                );
            }
        }
    }

    /// One whole row, exactly once, with the flag on and off.
    #[test]
    fn the_a_key_of_the_config_tab_is_documented() {
        let expected = row(
            "a",
            "Config tab: apply the selected value, or its unset state, to every registered project; asks first (detail view)",
        )
        .spans[0]
            .content
            .to_string();
        for experimental in [true, false] {
            let text = body_with(experimental);
            let rows = text.lines().filter(|line| *line == expected).count();
            assert_eq!(rows, 1, "experimental={experimental}: {expected:?}");
        }
    }

    /// Quick 260927-t3s (D-01, I-2): `g` switches the Config tab between
    /// project and global settings; `d` is its alias, named only here. One
    /// WHOLE row, exactly once, with the flag on and off.
    #[test]
    fn the_g_config_scope_switch_is_documented() {
        let expected = row(
            "g",
            "Config tab: switch between project and global ($GSD_HOME/.gsd/defaults.json; GSD_HOME defaults to ~) settings; d is an alias (detail view)",
        )
        .spans[0]
            .content
            .to_string();
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines().filter(|line| *line == expected).count(),
                1,
                "experimental={experimental}: the row {expected:?} must appear \
                 exactly once:\n{text}"
            );
        }
    }

    /// The Config tab's `x`: one whole row, exactly once, with the flag on and off.
    #[test]
    fn the_x_config_unset_key_is_documented() {
        let expected = row(
            "x",
            "Config tab: unset the selected value, so GSD's default applies, also when GSD changes it (detail view)",
        )
        .spans[0]
            .content
            .to_string();
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines().filter(|line| *line == expected).count(),
                1,
                "experimental={experimental}: the row {expected:?} must appear \
                 exactly once:\n{text}"
            );
        }
    }

    /// Quick 260929-g9u (I-9): the Config scope strip's arrows. One WHOLE
    /// row, exactly once, with the flag on and off.
    #[test]
    fn the_config_scope_strip_arrows_are_documented() {
        let expected = row(
            "Left / Right",
            "Config tab scope strip: Project / Global (Down from the tab bar, Up from the first row)",
        )
        .spans[0]
            .content
            .to_string();
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines().filter(|line| *line == expected).count(),
                1,
                "experimental={experimental}: the row {expected:?} must appear \
                 exactly once:\n{text}"
            );
        }
    }

    #[test]
    fn the_dashboards_d_key_removes_a_project_from_the_list_only() {
        let expected = line_text(&row("d", "Remove project from the list (its files stay)"));
        assert!(body().lines().any(|line| line == expected));
    }

    /// `m` switches the sub-tab on the Docs tab (Files / Milestones) and on the
    /// Sessions tab (Sessions / Agents), as an alias of the arrows. One shared row
    /// documents both, as a WHOLE row, exactly once, with the flag on and off (it
    /// is not a driver key).
    #[test]
    fn the_m_sub_view_switch_is_documented() {
        let expected = row(
            "m",
            "Docs / Sessions tab: switch sub-tab (alias of Left / Right) (detail view)",
        )
        .spans[0]
            .content
            .to_string();
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines().filter(|line| *line == expected).count(),
                1,
                "experimental={experimental}: the row {expected:?} must appear \
                 exactly once:\n{text}"
            );
        }
    }

    /// Quick 260926-1t1 (D-07): the detail view's navigation model — digits,
    /// the arrows, `[ / ]`, Up / Down / Enter between levels, the Esc vs q
    /// split and Tab — is documented under its own heading as WHOLE rows,
    /// each exactly once, with the flag on and off (none is a driver key).
    #[test]
    fn the_detail_navigation_block_is_documented_as_whole_rows() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines()
                    .filter(|line| *line == "Detail View Navigation")
                    .count(),
                1,
                "experimental={experimental}: the heading must appear once:\n{text}"
            );
            for (key, description) in [
                ("1-8", "Detail view: jump straight into a tab's content"),
                (
                    "Left / Right",
                    "Detail view: previous / next tab on the tab bar; sub-tab inside Sessions / Docs",
                ),
                ("[ / ]", "Sessions / Docs tab: previous / next sub-tab (detail view)"),
                ("Down / Enter", "Detail view tab bar: enter the tab's content (no action)"),
                ("Up", "Detail view: back to the tab bar from the first row"),
                ("Esc", "Detail view: close a pane or level; then tab bar; then dashboard"),
                ("q", "Detail view: back to the dashboard from anywhere"),
                (
                    "Tab",
                    "Dashboard and detail view: switch the terminal to the project's session",
                ),
                ("Enter", "Sessions tab: resume the selected session (detail view)"),
            ] {
                let expected = row(key, description).spans[0].content.to_string();
                assert_eq!(
                    text.lines().filter(|line| *line == expected).count(),
                    1,
                    "experimental={experimental}: the row {expected:?} must appear \
                     exactly once:\n{text}"
                );
            }
        }
    }

    /// Phase 24-05: the stale `r` row ("Toggle roadmap visualization") is
    /// gone — `r` toggles nothing on the Roadmap tab.
    #[test]
    fn the_stale_roadmap_toggle_row_is_gone() {
        for line in help_lines(true) {
            let text = line_text(&line);
            let Some(rest) = text.strip_prefix("  r ") else {
                continue;
            };
            assert!(
                !rest.to_lowercase().contains("roadmap"),
                "a stale `r` Roadmap row survives: {text:?}"
            );
        }
        assert!(!body().contains("Toggle roadmap visualization"));
    }

    /// Quick 260926-2l4 (D-01, D-05): the Phases Waves pane's keys and the
    /// Agents `Enter` cross-jump are documented under their own heading as
    /// WHOLE rows, each exactly once, with the flag on and off.
    #[test]
    fn the_waves_pane_block_is_documented_as_whole_rows() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines()
                    .filter(|line| *line == "Phases Waves Pane (detail view)")
                    .count(),
                1,
                "experimental={experimental}: the heading must appear once:\n{text}"
            );
            for (key, description) in [
                (
                    "Right / Enter",
                    "Phases tab: focus the Waves pane (detail view)",
                ),
                ("j/k g/G", "Waves pane: move the row cursor / top / bottom"),
                ("PgUp / PgDn", "Waves pane: page the rows"),
                (
                    "Enter / Space",
                    "Waves pane: fold / unfold a wave; on a plan, jump to its agent",
                ),
                ("e", "Waves pane: edit the plan's PLAN.md at its objective"),
                ("Left / Esc", "Waves pane: back to the phase list"),
                (
                    "Enter",
                    "Agents sub-tab: open the agent's plan in the Phases Waves pane",
                ),
            ] {
                let expected = row(key, description).spans[0].content.to_string();
                assert_eq!(
                    text.lines().filter(|line| *line == expected).count(),
                    1,
                    "experimental={experimental}: the row {expected:?} must appear \
                     exactly once:\n{text}"
                );
            }
        }
    }

    /// quick 260926-dyf D-07: the mouse block, as whole rows, in both flag
    /// states.
    #[test]
    fn mouse_help_block_is_documented_as_whole_rows() {
        for experimental in [true, false] {
            let text = body_with(experimental);
            assert_eq!(
                text.lines().filter(|line| *line == "Mouse").count(),
                1,
                "experimental={experimental}: the heading must appear once:\n{text}"
            );
            for (key, description) in [
                (
                    "Click",
                    "Mouse: switch tab / sub-tab; select a row on any tab and focus its pane",
                ),
                (
                    "Click value",
                    "Mouse: Config tab: on the selected row, the same as Enter",
                ),
                (
                    "Click \u{25B8}/\u{25BE}",
                    "Mouse: Roadmap: fold / unfold that milestone band",
                ),
                (
                    "Double-click",
                    "Mouse: open the row, the same as Enter (Space on a Roadmap band)",
                ),
                (
                    "Wheel",
                    "Mouse: move the selection, or scroll the pane, under the pointer",
                ),
                (
                    "M",
                    "Toggle mouse capture on / off (dashboard and detail view)",
                ),
                (
                    "Shift+drag",
                    "Select and copy text while mouse capture is on (terminal-dependent)",
                ),
            ] {
                let expected = row(key, description).spans[0].content.to_string();
                assert_eq!(
                    text.lines().filter(|line| *line == expected).count(),
                    1,
                    "experimental={experimental}: the row {expected:?} must appear \
                     exactly once:\n{text}"
                );
                assert_eq!(
                    text.matches(description).count(),
                    1,
                    "{description:?} must be unique in the body"
                );
            }
            assert!(text.contains("terminal-dependent"));
        }
    }

    /// 30-03: the legend names the crashed, stale and unknown launcher badges by their
    /// constants with the flag on, and none of the three glyphs appears with it off.
    #[test]
    fn launcher_marker_the_badge_legend_gains_three_rows_gated_on_the_flag() {
        let on = body_with(true);
        let off = body_with(false);
        for glyph in [BADGE_CRASHED, BADGE_STALE, BADGE_UNKNOWN] {
            assert!(on.contains(glyph.trim()), "{glyph:?} missing:\n{on}");
            assert!(
                !off.contains(glyph.trim()),
                "{glyph:?} documented with the flag off:\n{off}"
            );
        }
        // The shipped flag glyph stays: the legacy predicate paints it either way.
        assert!(off.contains(BADGE_NEEDS_HUMAN.trim()));
    }

    // ── Quick 261118-tki: pressing a key highlights the rows that list it ──

    fn plain_keys(chars: &str) -> Vec<HelpKey> {
        chars.chars().map(HelpKey::plain).collect()
    }

    #[test]
    fn key_tokens_reads_plain_char_labels() {
        assert_eq!(key_tokens("v o A y x"), Ok(plain_keys("voAyx")));
        assert_eq!(key_tokens("j/k g/G"), Ok(plain_keys("jkgG")));
        assert_eq!(key_tokens("/"), Ok(plain_keys("/")));
        assert_eq!(key_tokens("[ / ]"), Ok(plain_keys("[]")));
        assert_eq!(key_tokens("?"), Ok(plain_keys("?")));
        assert!(key_tokens("Click value").is_err());
    }

    #[test]
    fn help_entries_find_the_s_rows_and_the_e_continuation() {
        let lines = help_lines(true);
        let entries = help_entries(&lines);
        let s = HelpKey::plain('s');
        let matched = matching_entries(&entries, s);
        assert_eq!(matched.len(), 2);
        assert_eq!(
            line_text(&lines[entries[matched[0]].first]),
            row("s", SORT_ROW).spans[0].content
        );
        assert_eq!(
            line_text(&lines[entries[matched[1]].first]),
            row(
                "s",
                "Start a new run: name it, edit it, check it, launch it"
            )
            .spans[0]
                .content
        );
        // The Driver `e` entry spans its three continuation rows.
        let e = entries
            .iter()
            .find(|e| {
                line_text(&lines[e.first])
                    == row("e", "Edit this run's DIRECTION.md in $EDITOR").spans[0].content
            })
            .expect("the driver e row");
        assert_eq!(e.last - e.first, 3);
    }

    #[test]
    fn apply_highlight_marks_exactly_the_matched_rows() {
        let lines = help_lines(true);
        let entries = help_entries(&lines);
        let matched = matching_entries(&entries, HelpKey::plain('s'));
        let marked = apply_highlight(lines.clone(), &entries, &matched, 0);
        assert_eq!(marked.len(), lines.len());
        let changed: Vec<usize> = (0..lines.len())
            .filter(|&i| marked[i] != lines[i])
            .collect();
        assert_eq!(changed.len(), 2);
        assert_eq!(
            line_text(&marked[changed[0]]),
            format!("{CURRENT_MATCH_MARKER}{:<13} {SORT_ROW}", "s")
        );
        assert_eq!(
            line_text(&marked[changed[1]]),
            format!(
                "{MATCH_MARKER}{:<13} Start a new run: name it, edit it, check it, launch it",
                "s"
            )
        );
    }

    #[test]
    fn pressing_s_marks_its_rows_and_counts_them_in_the_title_at_100x30() {
        use ratatui::{backend::TestBackend, Terminal};
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        assert!(ctx.experimental, "the fixture default");
        let mut screen = HelpScreen::new();
        Screen::handle_key(
            &mut screen,
            KeyCode::Char('s'),
            KeyModifiers::NONE,
            &mut ctx,
        );
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("backend");
        terminal
            .draw(|frame| {
                let area = frame.area();
                Screen::render(&screen, frame, area, &ctx);
            })
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        let rows: Vec<String> = (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| buffer.cell((x, y)).expect("cell").symbol().to_owned())
                    .collect::<String>()
            })
            .collect();
        assert!(rows.iter().any(|r| r.contains("s: 1/2")), "{rows:#?}");
        let at = rows
            .iter()
            .position(|r| r.contains("> s") && r.contains("Toggle sort"))
            .unwrap_or_else(|| panic!("no current-match row:\n{}", rows.join("\n")));
        let x = rows[at].find("> s").expect("marker") as u16;
        let cell = buffer.cell((x, at as u16)).expect("cell");
        assert!(cell.modifier.contains(Modifier::REVERSED));
    }

    fn keys(codes: &[KeyCode]) -> Vec<HelpKey> {
        codes.iter().copied().map(HelpKey::of).collect()
    }

    fn ctrl_key(c: char) -> HelpKey {
        HelpKey {
            code: KeyCode::Char(c),
            ctrl: true,
        }
    }

    #[test]
    fn key_tokens_covers_every_spelling_the_help_uses() {
        use KeyCode::{Down, Enter, Esc, Left, PageDown, PageUp, Right, Tab, Up};
        let space = HelpKey::plain(' ');
        let cases: Vec<(&str, Vec<HelpKey>)> = vec![
            ("j / Down", vec![HelpKey::plain('j'), HelpKey::of(Down)]),
            (
                "j/k PgUp/PgDn",
                [plain_keys("jk"), keys(&[PageUp, PageDown])].concat(),
            ),
            ("q / Esc", vec![HelpKey::plain('q'), HelpKey::of(Esc)]),
            ("Esc / q", vec![HelpKey::of(Esc), HelpKey::plain('q')]),
            ("Ctrl+C", vec![ctrl_key('c')]),
            ("1-8", plain_keys("12345678")),
            ("Enter / Space", vec![HelpKey::of(Enter), space]),
            ("Shift+D", plain_keys("D")),
            ("Shift+Tab", keys(&[KeyCode::BackTab])),
            ("1 2 3 4", plain_keys("1234")),
            (
                "j/k Up/Down",
                [plain_keys("jk"), keys(&[Up, Down])].concat(),
            ),
            ("Up / k", vec![HelpKey::of(Up), HelpKey::plain('k')]),
            ("Left / Esc", keys(&[Left, Esc])),
            ("Right / Enter", keys(&[Right, Enter])),
            ("Down / Enter", keys(&[Down, Enter])),
            ("Tab", keys(&[Tab])),
            ("Left / Right", keys(&[Left, Right])),
            ("Space", vec![space]),
            ("PgUp / PgDn", keys(&[PageUp, PageDown])),
            ("Home / End", keys(&[KeyCode::Home, KeyCode::End])),
        ];
        for (label, expected) in cases {
            assert_eq!(key_tokens(label), Ok(expected), "{label}");
        }
        assert!(key_tokens("8-1").is_err());
        assert!(key_tokens("Click value").is_err());
        assert_eq!(key_tokens("Click value"), Err("Click".to_string()));
    }

    #[test]
    fn every_key_row_names_a_key_or_is_explicitly_exempt() {
        for experimental in [true, false] {
            let lines = help_lines(experimental);
            let entries = help_entries(&lines);
            assert!(!entries.is_empty());
            for e in &entries {
                let text = line_text(&lines[e.first]);
                assert_eq!(text.chars().nth(15), Some(' '), "label overflows: {text:?}");
                let label: String = text.chars().skip(2).take(13).collect();
                let label = label.trim();
                if e.exempt {
                    assert!(e.keys.is_empty(), "{text:?}");
                    continue;
                }
                match key_tokens(label) {
                    Ok(k) => assert!(!k.is_empty(), "no key in {text:?}"),
                    Err(piece) => panic!(
                        "experimental={experimental}: {piece:?} in {text:?} is neither a key \
                         nor in NON_KEY_LABELS"
                    ),
                }
            }
        }
        let on = body_with(true);
        for heading in NON_KEY_SECTIONS {
            assert!(on.lines().any(|l| l == heading), "no heading {heading}");
        }
        let lines = help_lines(true);
        let entries = help_entries(&lines);
        for word in NON_KEY_LABELS {
            assert!(
                entries.iter().any(|e| {
                    let t = line_text(&lines[e.first]);
                    let label: String = t.chars().skip(2).take(13).collect();
                    e.exempt && label.split_whitespace().next() == Some(word)
                }),
                "stale exemption {word}"
            );
        }
    }

    /// The popup's title row, trimmed to what sits between the border corners.
    fn title_of(screen: &HelpScreen, ctx: &AppContext) -> String {
        drawn(screen, ctx, 100, 30)
            .into_iter()
            .find(|r| r.contains(" Help "))
            .expect("a title row")
            .trim()
            .to_string()
    }

    /// The entries of the authored body that list `key`, in body order.
    fn matches_of(ctx: &AppContext, key: HelpKey) -> Vec<usize> {
        let lines = help_lines(ctx.experimental);
        matching_entries(&help_entries(&lines), key)
    }

    fn find_with(
        screen: &mut HelpScreen,
        ctx: &mut AppContext,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> String {
        Screen::handle_key(screen, code, modifiers, ctx);
        title_of(screen, ctx)
    }

    fn find_char(screen: &mut HelpScreen, ctx: &mut AppContext, c: char) -> String {
        find_with(screen, ctx, KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn line_of(screen: &HelpScreen) -> String {
        let lines = screen.body(true);
        line_text(&lines[screen.current_line(true).expect("a current match")])
    }

    #[test]
    fn repeating_a_key_cycles_through_its_matches_and_wraps() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = HelpScreen::new();
        let owner_block = row(
            "v o A y x",
            "Owner block: run, open, acknowledge, copy or settle the selected group or check, as in the inbox (detail view)",
        );
        let total = matches_of(&ctx, HelpKey::plain('x')).len();
        assert!(total >= 2);
        let mut found = Vec::new();
        for n in 1..=total {
            let title = find_char(&mut screen, &mut ctx, 'x');
            assert!(title.contains(&format!("x: {n}/{total} ")), "{title}");
            found.push(line_of(&screen));
        }
        assert!(
            found
                .iter()
                .any(|l| line_text(&owner_block).starts_with(l.as_str())),
            "{found:#?}"
        );
        found.dedup();
        assert_eq!(found.len(), total, "each press moves to another row");
        let title = find_char(&mut screen, &mut ctx, 'x');
        assert!(title.contains(&format!("x: 1/{total} ")), "{title}");
        ctx.experimental = false;
        let off = matches_of(&ctx, HelpKey::plain('x')).len();
        assert!(off < total, "the Driver rows go with the flag");
        let mut screen = HelpScreen::new();
        let title = find_char(&mut screen, &mut ctx, 'x');
        assert!(title.contains(&format!("x: 1/{off} ")), "{title}");
    }

    #[test]
    fn case_matters_and_ranges_expand() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for c in ['m', 'M', '3', '8', 's', 'g', 'c', 'D'] {
            let total = matches_of(&ctx, HelpKey::plain(c)).len();
            assert!(total >= 1, "{c} has a row");
            let mut screen = HelpScreen::new();
            let title = find_char(&mut screen, &mut ctx, c);
            assert!(title.contains(&format!("{c}: 1/{total} ")), "{c}: {title}");
        }
        let lower = matches_of(&ctx, HelpKey::plain('m'));
        let upper = matches_of(&ctx, HelpKey::plain('M'));
        assert!(lower.iter().all(|e| !upper.contains(e)), "case matters");
        let mut screen = HelpScreen::new();
        find_char(&mut screen, &mut ctx, '3');
        assert!(line_of(&screen).contains("jump straight into a tab"));
    }

    /// The keys the detail view's tabs bind, each with the tab its row names.
    #[test]
    fn every_key_of_the_detail_tabs_is_found_under_its_tab() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let (enter, space) = (KeyCode::Enter, KeyCode::Char(' '));
        let c = KeyCode::Char;
        let cases: Vec<(&str, Vec<KeyCode>)> = vec![
            (
                "Queue tab: ",
                vec![c('a'), c('e'), c('d'), c('x'), c('J'), c('K'), enter, space],
            ),
            ("Sessions tab: ", vec![c('n'), enter]),
            ("Git tab: ", vec![c('p'), enter]),
            ("Docs tab: ", vec![c('e'), enter]),
            ("Docs tab, Files: ", vec![c('g'), c('p')]),
            (
                "Config tab: ",
                vec![c('/'), c('r'), c('a'), c('x'), c('g'), enter, space],
            ),
        ];
        let mut missing = Vec::new();
        for experimental in [true, false] {
            ctx.experimental = experimental;
            for (tab, keys) in &cases {
                for &code in keys {
                    let mut screen = HelpScreen::new();
                    let total = matches_of(&ctx, HelpKey::of(code)).len();
                    let found = (0..total).any(|_| {
                        press(&mut screen, &mut ctx, code);
                        let at = screen.current_line(experimental).expect("a match");
                        let row = line_text(&screen.body(experimental)[at]);
                        row.chars().skip(16).collect::<String>().starts_with(tab)
                    });
                    if !found {
                        missing.push(format!("{tab}{code:?}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "keys without a row: {missing:#?}");
    }

    #[test]
    fn keys_no_row_lists_give_the_no_entry_notice_and_mark_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let plain = KeyModifiers::NONE;
        let cases: Vec<(KeyCode, &str)> = vec![
            (KeyCode::Char('9'), "no help entry for 9"),
            (KeyCode::Char('w'), "no help entry for w"),
            (KeyCode::Char('N'), "no help entry for N"),
            (KeyCode::F(5), "no help entry for F5"),
            (KeyCode::BackTab, "no help entry for Shift+Tab"),
            (KeyCode::Char('\u{e9}'), "no help entry for U+00E9"),
            (KeyCode::Char('\u{1b}'), "no help entry for U+001B"),
            (KeyCode::Home, "no help entry for Home"),
        ];
        for (code, expected) in cases {
            let mut screen = HelpScreen::new();
            let title = find_with(&mut screen, &mut ctx, code, plain);
            assert!(title.contains(expected), "{code:?}: {title}");
            assert!(screen.current_line(true).is_none());
            let rows = drawn(&screen, &ctx, 100, 30);
            assert!(
                !rows
                    .iter()
                    .any(|r| r.contains("\u{2502}> ") || r.contains("\u{2502}* ")),
                "nothing is marked:\n{}",
                rows.join("\n")
            );
        }
    }

    #[test]
    fn named_keys_find_their_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for (code, expected) in [
            (KeyCode::Tab, "Tab"),
            (KeyCode::Char(' '), "Space"),
            (KeyCode::Left, "Left"),
        ] {
            let total = matches_of(&ctx, HelpKey::of(code)).len();
            assert!(total >= 1, "{expected} has a row");
            let mut screen = HelpScreen::new();
            let title = find_with(&mut screen, &mut ctx, code, KeyModifiers::NONE);
            let expected = format!("{expected}: 1/{total} ");
            assert!(title.contains(&expected), "{code:?}: {title}");
        }
    }

    #[test]
    fn shift_and_control_are_part_of_the_key() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for c in ['D', 'd'] {
            let mut screen = HelpScreen::new();
            let title = find_with(&mut screen, &mut ctx, KeyCode::Char(c), KeyModifiers::SHIFT);
            assert!(title.contains("D: 1/1"), "{title}");
            assert!(line_of(&screen).contains("Jump to the Driver tab"));
        }
        let mut screen = HelpScreen::new();
        let title = find_with(
            &mut screen,
            &mut ctx,
            KeyCode::Char('c'),
            KeyModifiers::CONTROL,
        );
        assert!(title.contains("Ctrl+c: 1/1"), "{title}");
        assert!(line_of(&screen).contains("Force quit"));
        // Plain `c` never marks the Ctrl+C row.
        let mut screen = HelpScreen::new();
        find_char(&mut screen, &mut ctx, 'c');
        for _ in 0..2 {
            assert!(!line_of(&screen).contains("Force quit"));
            find_char(&mut screen, &mut ctx, 'c');
        }
        // Modifier-only and null events change nothing.
        let mut screen = HelpScreen::new();
        find_with(&mut screen, &mut ctx, KeyCode::Null, KeyModifiers::NONE);
        assert!(screen.highlight.is_none());
    }

    #[test]
    fn a_fresh_key_starts_at_the_first_match_at_or_below_the_top_row() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut screen = HelpScreen::at_section("Owner Inbox", true, 100);
        let total = screen.body(true).len() as u16;
        screen.viewport.set(ViewportMetrics {
            total_lines: total,
            visible_height: 20,
        });
        let title = find_char(&mut screen, &mut ctx, 'g');
        let count = matches_of(&ctx, HelpKey::plain('g')).len();
        assert!(count >= 2);
        assert!(title.contains(&format!("g: {count}/{count} ")), "{title}");
        assert!(line_of(&screen).contains("Go to the project"));
        let mut screen = HelpScreen::new();
        let title = find_char(&mut screen, &mut ctx, 'g');
        assert!(title.contains(&format!("g: 1/{count} ")), "{title}");
        assert!(line_of(&screen).contains("move the phase cursor"));
    }

    #[test]
    fn reveal_offset_keeps_a_visible_line_and_moves_the_view_otherwise() {
        let vp = ViewportMetrics {
            total_lines: 100,
            visible_height: 20,
        };
        assert_eq!(reveal_offset(10, 15, vp), 10, "inside the view");
        assert_eq!(reveal_offset(10, 10, vp), 10, "on the top row");
        assert_eq!(reveal_offset(10, 29, vp), 10, "on the last visible row");
        assert_eq!(reveal_offset(10, 30, vp), clamp_scroll(30, 100, 20));
        assert_eq!(reveal_offset(10, 50, vp), clamp_scroll(50, 100, 20));
        assert_eq!(reveal_offset(10, 5, vp), 5, "above the view");
        assert_eq!(reveal_offset(10, 99, vp), clamp_scroll(99, 100, 20));
        // At the last page nothing is below, so the last row is visible.
        assert_eq!(reveal_offset(80, 99, vp), 80);
        let none = ViewportMetrics {
            total_lines: 100,
            visible_height: 0,
        };
        assert_eq!(reveal_offset(10, 40, none), clamp_scroll(40, 100, 0));
    }

    #[test]
    fn finding_a_key_scrolls_the_current_match_into_view() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        for (w, h) in [(80, 24), (100, 30), (50, 10)] {
            let mut screen = HelpScreen::new();
            drawn(&screen, &ctx, w, h);
            for _ in 0..6 {
                press(&mut screen, &mut ctx, KeyCode::Char('x'));
                let rows = drawn(&screen, &ctx, w, h);
                let vp = screen.viewport.get();
                let at = screen.current_line(true).expect("a match");
                let offset = screen.scroll_offset();
                assert!(
                    (usize::from(offset)..usize::from(offset + vp.visible_height)).contains(&at),
                    "{w}x{h}: line {at} outside the view at {offset}"
                );
                assert_eq!(
                    offset,
                    clamp_scroll(offset, vp.total_lines, vp.visible_height)
                );
                // The marked row and its continuation rows, as far as they fit.
                let entry = help_entries(&screen.body(true))
                    .into_iter()
                    .find(|e| e.first == at)
                    .expect("the match is an entry");
                let marked = rows.iter().filter(|r| r.contains("\u{2502}> ")).count();
                let room = usize::from(offset + vp.visible_height) - at;
                assert_eq!(marked, (entry.last - entry.first + 1).min(room), "{w}x{h}");
            }
        }
    }
}
