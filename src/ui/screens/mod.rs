pub mod ack_confirm;
pub mod add_project;
pub mod config_apply_confirm;
pub mod confirm_popup;
pub mod create_project;
pub mod delete_confirm;
pub mod detail;
pub mod driver;
pub mod driver_confirm;
pub mod driver_launch;
pub mod driver_run;
pub mod driver_steer;
pub mod enqueue;
mod file_views;
pub mod help;
pub mod inbox;
pub mod normal;
pub mod oneoff;
pub mod oneoff_viewer;
pub mod owner;
pub mod owner_actions;
pub mod owner_block;
pub mod owner_file_view;
pub mod owner_row_actions;
pub mod owner_settle;
pub mod preferences;
pub mod queue_delete_confirm;
mod queue_edit;
pub mod session_open;
pub mod settle_pending;
pub mod settle_popup;
mod text_prompt;

/// The render-surface census and its behavioural probe (CR-01).
///
/// Test-only, because it exists to hold the production modules above to an
/// invariant rather than to add behaviour of its own. It is declared HERE, in
/// the module that owns the [`Screen`] trait, because that trait is what it
/// enumerates.
#[cfg(test)]
mod render_escape_guard;

use crate::action::Action;
use crate::app::DetailSubView;
use crate::background::{spawn_detached, Job};
use crate::change_tracker::ChangeTracker;
use crate::config::Config;
use crate::state_reader::backlog::BacklogItem;
use crate::state_reader::git_ops::{GitCommitDetail, GitLogEntry};
use crate::state_reader::ProjectState;
use crate::watcher::FileWatcher;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, TableState, Wrap};
use ratatui::Frame;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use tokio::sync::mpsc::UnboundedSender;

// ---------------------------------------------------------------------------
// The render adjudication — a COMPILE-TIME obligation, not a source census
// ---------------------------------------------------------------------------

/// The seal.
///
/// It is what makes [`RenderAdjudicated`] un-implementable downstream: a
/// consumer of this crate cannot name `sealed::Sealed`, so it cannot satisfy the
/// supertrait, so it cannot declare its own screen adjudicated.
///
/// # CORRECTED 2026-08-27 (21-30, WR-02): this doc claimed as a type property something that was convention
///
/// **The sentence this corrects, verbatim:** *"Inside the crate the only route
/// is [`adjudicate_screen`], which is what keeps the disposition vocabulary to
/// the two constants below."*
///
/// Both halves of that sentence were wrong, in different ways, and they are
/// fixed differently.
///
/// * **"the only route" — STILL FALSE, and now narrowed to what it is.** `mod
///   sealed` is `pub(crate)`, which the paragraph below argues for and which is
///   right. But that is exactly what lets a screen inside this crate hand-write
///   `impl sealed::Sealed for X {}` and `impl RenderAdjudicated for X { .. }`
///   and skip the macro entirely. That is **convention, not a type property**,
///   and saying otherwise would repeat the defect WR-02 reports. It is given a
///   CONTROL instead of a claim: `render_escape_guard`'s
///   `no_hand_written_render_adjudicated_impl_skips_the_macro` census reports
///   any `impl .. RenderAdjudicated for` outside the macro's own definition
///   site, and was observed red by planting one.
/// * **"keeps the disposition vocabulary to the two constants" — now TRUE, and
///   by the type system rather than by the macro.** [`RenderDisposition`] has
///   exactly two variants, so a hand-written in-crate impl that skipped the
///   macro still could not invent a third disposition: there is no third value
///   to write. See that type's doc.
///
/// # What IS genuinely guaranteed here, restated as what it is
///
/// 1. **Adjudication is MANDATORY** — `Screen: RenderAdjudicated`, so an
///    unadjudicated implementor does not compile (E0277, quoted verbatim in
///    [`RenderAdjudicated`]'s doc and re-observed by planting each round).
/// 2. **`RenderAdjudicated` is un-implementable DOWNSTREAM** — the seal, above.
/// 3. **The vocabulary is exactly two values** — the enum, since 21-30.
///
/// Not guaranteed, and not claimed: that an in-crate screen goes through the
/// macro. That one has a census.
///
/// **`pub(crate)` rather than fully private, and the reason is the whole point
/// of the mechanism.** A `Screen` may be added in ANY module of this crate —
/// that is what the census walking all of `src/` is for — so the macro that
/// expands the seal has to be invocable from any module of this crate. A
/// private `mod sealed` is reachable only from `ui::screens` and its
/// descendants, which was measured: the macro-generated plant in
/// `src/driver/liveness.rs` failed with `error[E0603]: module `sealed` is
/// private`. A seal that only seals the directory the screens happen to live in
/// today would push the next screen outside the mechanism rather than into it.
/// `pub(crate)` keeps the downstream property intact — nothing outside this
/// crate can name it.
pub(crate) mod sealed {
    pub trait Sealed {}
}

/// **The disposition vocabulary, made a TYPE so a third value is not
/// EXPRESSIBLE** (WR-02, 21-30).
///
/// # The claim this closes, and why the doc was false as written
///
/// [`sealed`]'s doc used to say that the macro *"is what keeps the disposition
/// vocabulary to the two constants below"*. That was **false**: a screen inside
/// this crate can hand-write `impl Sealed` and `impl RenderAdjudicated` and
/// return any `&'static str` it likes, because `pub(crate) mod sealed` is
/// nameable from every module of this crate — which is exactly the property
/// that same doc argues for, one paragraph up. Only the probe's runtime
/// `panic!` caught a third spelling, and only for a screen the probe reaches.
///
/// Under this enum a third value cannot be WRITTEN, so there is nothing to
/// catch. The two constants below keep their names and become enum-valued,
/// which is what makes every one of the eleven `adjudicate_screen!` invocation
/// sites byte-identical: the macro takes `$disposition:expr`, and a const path
/// is still an expression.
///
/// **Declared `pub` inside a `pub(crate)` module, the same mechanism
/// [`sealed::Sealed`] already uses.** A `pub` trait method returning a
/// `pub(crate)` type trips `private_interfaces`; this keeps the type genuinely
/// crate-private (nothing outside can name the module path) without that.
///
/// # Deliberately an enum RETURN, never an associated const
///
/// The whole UI is `Box<dyn Screen>`. An associated const on a supertrait makes
/// `Screen` dyn-incompatible and would break every screen transition in the
/// tree. An enum return type is dyn-compatible, so round 9's prohibition on
/// associated consts still stands and this change does not touch it — re-proven
/// at runtime by `render_escape_guard`'s `the_screen_stays_object_safe_after_the_return_type_change`.
pub(crate) mod disposition {
    /// Exactly two variants. See the module doc.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum RenderDisposition {
        /// The screen draws at least one string this build did not author — a
        /// registry key, or a workspace/phase/file/entry name read from
        /// `.planning/`.
        RendersAttackerInfluencedIdentity,
        /// The screen draws only text this build authored itself.
        RendersNoAttackerInfluencedIdentity,
    }

    impl RenderDisposition {
        /// The stable snake_case spelling, following the `envelope/policy.rs`
        /// typed-reason idiom: the taxonomy is stated in one place and every
        /// consumer compares against it rather than respelling the string.
        ///
        /// **Byte-identical to the values the two `&'static str` constants held
        /// before 21-30**, so no reason, message or serialized disposition
        /// changed when the vocabulary became a type.
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::RendersAttackerInfluencedIdentity => "renders_attacker_influenced_identity",
                Self::RendersNoAttackerInfluencedIdentity => {
                    "renders_no_attacker_influenced_identity"
                }
            }
        }
    }
}

pub(crate) use disposition::RenderDisposition;

/// The screen draws at least one string this build did not author — a registry
/// key, or a workspace/phase/file/entry name read from `.planning/`.
///
/// **Enum-valued since 21-30 (WR-02), and it kept its name on purpose**: the
/// eleven `adjudicate_screen!` invocation sites naming it are byte-identical
/// across that change. Narrowed from `pub` to `pub(crate)` at the same time,
/// which is semver-breaking on a published crate and useless downstream anyway —
/// the trait it feeds is un-implementable there.
pub(crate) const RENDERS_ATTACKER_INFLUENCED_IDENTITY: RenderDisposition =
    RenderDisposition::RendersAttackerInfluencedIdentity;

/// The screen draws only text this build authored itself. Enum-valued since
/// 21-30; see the constant above.
pub(crate) const RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY: RenderDisposition =
    RenderDisposition::RendersNoAttackerInfluencedIdentity;

/// **What a screen says about the identity it renders — carried by the screen,
/// enforced by the compiler** (CR-05).
///
/// # Why this is a trait bound and not a better scan
///
/// Eight rounds of this phase closed the render surface by naming sites, and
/// each time the named set turned out to be a subset of the set that existed.
/// Round 8 moved the enumeration into a filesystem walk, which was better — and
/// the round-8 review then measured that walk short in TWO source spellings at
/// once: a `macro_rules!`-generated implementor, whose name no line-oriented
/// scan can extract, and an `impl` header wrapped across two physical lines,
/// which is not one line to match. The census reported ELEVEN while the tree
/// held THIRTEEN, and reported it green.
///
/// A scan's completeness is bounded by source FORMATTING. That is one level
/// below where anybody was looking, and it is exactly the level CR-05 found. So
/// the property moved into the type system:
///
/// ```text
/// pub trait Screen: RenderAdjudicated { … }
/// ```
///
/// An `impl Screen for X` where `X` carries no adjudication does not compile.
/// Observed, not argued — a throwaway implementor was added to
/// `src/driver/liveness.rs`, a file two directory levels down with nothing to do
/// with the UI, and `cargo build` said:
///
/// ```text
/// error[E0277]: the trait bound `TwelfthScreenNobodyAdjudicated: RenderAdjudicated` is not satisfied
///    --> src/driver/liveness.rs:349:18
///     |
/// 349 | impl Screen for TwelfthScreenNobodyAdjudicated {
///     |                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ the trait `RenderAdjudicated` is not implemented for `TwelfthScreenNobodyAdjudicated`
///     |
/// note: required by a bound in `Screen`
/// ```
///
/// Both of the round-8 reviewer's plants are covered by that one bound. The
/// macro-generated implementor must expand an adjudication or it does not
/// compile; the wrapped header is not a text pattern at all. And a third
/// spelling nobody has invented is covered too, because under a type bound there
/// is no spelling to be short of.
///
/// # Two shapes this deliberately is NOT
///
/// * **Methods, never associated consts.** The whole UI is `Box<dyn Screen>`,
///   and [`ScreenAction::Push`] and [`ScreenAction::Replace`] both carry one. An
///   associated const on a supertrait makes `Screen` dyn-incompatible and would
///   break every screen transition in the tree. Methods returning `&'static str`
///   keep the vtable, and the probe calls both of them through `&dyn Screen`.
/// * **Sealed, never publicly implementable.** See [`sealed`].
///
/// # What this buys beyond CR-05
///
/// The disposition stops being a row in another file that *restates* what a
/// screen does and becomes something the screen *carries*, beside the
/// [`Screen::render`] it describes. `render_escape_guard`'s probe reads
/// [`disposition`](RenderAdjudicated::disposition) off the constructed instance,
/// so the disposition it checks and the disposition the screen declares cannot
/// drift — a class of defect the both-ways set equality could only catch for
/// *membership*, never for *content*.
pub trait RenderAdjudicated: sealed::Sealed {
    /// One of [`RENDERS_ATTACKER_INFLUENCED_IDENTITY`] or
    /// [`RENDERS_NO_ATTACKER_INFLUENCED_IDENTITY`], and nothing else —
    /// **because since 21-30 (WR-02) there is no third value to return.**
    ///
    /// This used to read `&'static str` and end *"The probe `panic!`s on any
    /// third value."* That sentence described a runtime backstop for a hole the
    /// type system left open. [`RenderDisposition`] closes the hole, so the
    /// backstop has nothing left to catch and the probe's wildcard arm is gone.
    /// **That is a strengthening, not a relaxation**: a third value is no longer
    /// detectable at runtime because it is no longer writable.
    fn disposition(&self) -> RenderDisposition;

    /// **Which values this screen draws and where their bytes come from** —
    /// never "escaped" or "safe". It is what a future reader inherits, and it
    /// lives beside the `render` it describes rather than in another file.
    fn adjudication_reason(&self) -> &'static str;
}

/// The only route to an adjudication.
///
/// It emits the [`sealed::Sealed`] impl and the [`RenderAdjudicated`] impl
/// together, so a screen inside this crate cannot hand-write an adjudication
/// that skips the two-constant vocabulary, and a crate outside cannot write one
/// at all.
///
/// Invoked once per screen, beside that screen's `impl Screen`.
macro_rules! adjudicate_screen {
    ($type:ty, $disposition:expr, $reason:expr $(,)?) => {
        impl $crate::ui::screens::sealed::Sealed for $type {}

        impl $crate::ui::screens::RenderAdjudicated for $type {
            fn disposition(&self) -> $crate::ui::screens::RenderDisposition {
                $disposition
            }

            fn adjudication_reason(&self) -> &'static str {
                $reason
            }
        }
    };
}

// Path-addressable rather than textually scoped: the `pub mod` declarations at
// the top of this file come BEFORE the macro definition, so textual scoping
// would leave it invisible in every screen module that has to invoke it.
pub(crate) use adjudicate_screen;

/// A screen of the TUI.
///
/// **`RenderAdjudicated` is a supertrait and that is load-bearing** (CR-05): an
/// implementor with no adjudication does not compile. Read that trait's doc for
/// the E0277 this was observed producing and for why a source census could not
/// deliver the same property.
pub trait Screen: RenderAdjudicated {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction;
    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext);
    fn name(&self) -> &str;
    /// Whether a character typed now lands in a text field.
    ///
    /// Asked for keys that waited out a stall ([`crate::input::StaleGate`]): typed text
    /// is kept, everything else is dropped. A confirmation never says yes here, so a
    /// `y` typed before its question was on screen cannot answer it.
    fn captures_text(&self, _ctx: &AppContext) -> bool {
        false
    }
    /// Whether this screen draws `ctx.error_message`.
    ///
    /// `App` clears the error at a key only when the top screen draws it. An error can
    /// arrive while a popup or the help is on top, and the key that closes that one must
    /// not remove what nobody has seen.
    fn shows_error(&self) -> bool {
        false
    }
    /// One mouse input, already filtered and double-click-classified by `App`
    /// (quick 260926-dyf).
    ///
    /// **The default ignores it, and modal, overlay and text-entry screens rely
    /// on that default**: a click can never confirm a dialog or land in a text
    /// field (I-13, T-dyf-03).
    fn handle_mouse(
        &mut self,
        _input: crate::ui::mouse::MouseInput,
        _ctx: &mut AppContext,
    ) -> ScreenAction {
        ScreenAction::None
    }
}

/// The most rows a live error takes at the bottom of a screen.
const ERROR_ROWS: u16 = 3;

/// The live error as the footer of a screen: red, wrapped, and escaped here because its
/// text comes from many places. `None` without one.
pub(crate) fn error_footer(ctx: &AppContext) -> Option<Paragraph<'static>> {
    let error = ctx.error_message.as_deref()?;
    let text = String::from(crate::text::render_for_terminal(error));
    let line = Line::styled(text, Style::default().fg(Color::Red));
    Some(Paragraph::new(line).wrap(Wrap { trim: false }))
}

/// The rows the footer of a screen that covers `area` takes: one, or what
/// [`error_footer`] needs, up to [`ERROR_ROWS`] and half the area.
pub(crate) fn footer_rows(ctx: &AppContext, area: Rect) -> u16 {
    error_footer(ctx).map_or(1, |error| {
        let rows = u16::try_from(error.line_count(area.width.max(1))).unwrap_or(u16::MAX);
        rows.min(ERROR_ROWS).min(area.height / 2).max(1)
    })
}

pub enum ScreenAction {
    None,
    Push(Box<dyn Screen>),
    /// Pop the screen that returned this **and** push `screen` in its place, as
    /// one transition (WR-03).
    ///
    /// The difference from [`Push`](ScreenAction::Push) is what happens when the
    /// pushed screen pops: a `Push` returns the user to the screen that handed
    /// off, and a `Replace` returns them past it. That distinction is a safety
    /// property wherever the handed-off screen *dispatches* something, because a
    /// screen the user lands back on is a screen they can re-submit.
    ///
    /// The concrete bug: `DriverStartScreen`'s Step B pushed the confirmation
    /// and stayed on the stack, so confirming with `y` started a run and popped
    /// the user back onto Step B — with an empty input buffer and the preview
    /// closed, looking exactly as it had before they confirmed. A second `Enter`
    /// pushed a second confirmation for the same command and a second `y`
    /// started a **second run**. `admit` counts live runs across all projects
    /// and does not stop a second run of the same project; the child's `flock`
    /// refusal is invisible because its stdio is `/dev/null`; and the start handler
    /// (since retired, Phase 31) had already overwritten the observed run with the
    /// second driver's pid, so for up to five seconds `x` would signal the
    /// wrong, already-dead pid while the real run kept going.
    Replace(Box<dyn Screen>),
    Pop,
    Quit,
    SetStatusMessage(String),
    /// Suspend the TUI and open a file in $EDITOR — at a 1-based line when the
    /// second field is set and the editor is one `editor_args` knows how to
    /// position (quick-260924-drx).
    SuspendAndEdit(std::path::PathBuf, Option<usize>),
    /// Used by archive browser (Phase 12) to dispatch async load actions.
    #[allow(dead_code)]
    DispatchAction(Box<Action>),
    /// Flip terminal mouse capture (the `M` key, quick 260926-dyf D-06).
    ///
    /// `App` owns the desired state and shows the status message; the binary's
    /// main loop applies it to the terminal. Never written to `config.json`.
    ToggleMouseCapture,
    /// Ask the terminal to set its clipboard (37-07, D-09): the string is a
    /// complete OSC 52 sequence.
    ///
    /// Like [`ScreenAction::ToggleMouseCapture`], `App` only holds it
    /// (`App::pending_osc52`); the binary's main loop writes it to the terminal
    /// after the frame, never from `render` or a key handler.
    WriteOsc52(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefaultsEditTarget {
    #[default]
    Project,
    Global,
}

// ── Live driver output: the first bounded in-memory collection in this repo ──
//
// `grep -rn VecDeque src/` returned nothing before this block, so there was no
// precedent to imitate — only the conventions the three constants below and the
// sanitiser follow deliberately (D-18).

/// How many rendered lines one alias's live-output ring holds before the oldest
/// are dropped.
///
/// The bound is what stops a multi-hour run growing this buffer without limit:
/// a driven run emits stream events continuously for hours, and one 68-second
/// spike turn alone emitted 22 `thinking_tokens` events. At
/// [`DRIVER_OUTPUT_LINE_CELLS`] characters per line this bounds one alias to
/// roughly 400 KB.
///
/// 2000 is a defensible starting value with **no tuning data behind it**
/// It is a named constant so tuning is a one-line change.
pub const DRIVER_OUTPUT_RING_LINES: usize = 2_000;

/// How many launcher runs the Driver tab lists (28-07, D-30): the newest twenty.
/// A bound on the blocking read, not a paging scheme.
pub const LAUNCHER_RUNS_LISTED: usize = 20;

/// The hard per-line truncation applied at append time, by **character** count.
///
/// A line longer than this is cut and suffixed with a single ellipsis. The count
/// is in `char`s and never bytes: byte slicing panics on a multibyte boundary,
/// and every string in this buffer originated on disk in an agent's output,
/// where multibyte content is routine rather than exotic.
///
/// 512 is a defensible starting value with **no tuning data behind it** — it is
/// comfortably wider than any terminal this tool is used in, so the truncation
/// is a memory bound rather than a display decision. Named so tuning is a
/// one-line change.
pub const DRIVER_OUTPUT_LINE_CELLS: usize = 512;

/// How many lines one journal record may expand into before the rest is cut.
///
/// One record's text is split on newlines before it is buffered, so a single
/// pathological record could otherwise flush the whole ring in one append and
/// erase every line that preceded it. This cap is what makes that impossible.
///
/// 64 is a defensible starting value with **no tuning data behind it**; it is
/// generous for an assistant message and small against
/// [`DRIVER_OUTPUT_RING_LINES`]. Named so tuning is a one-line change.
pub const DRIVER_OUTPUT_RECORD_MAX_LINES: usize = 64;

// The control-class constants — `ESC`, `CONTROL_REPLACEMENT` and `TAB_WIDTH` —
// are **defined in `crate::text`** now, beside the one production spelling of
// the class, `crate::text::strip_terminal_controls` (D-21-9). This module has no
// definition of its own and no second spelling.
//
// They are re-imported here for the TESTS ONLY, and that is deliberate: the
// pre-existing `sanitize_render_line` tests below assert with these names, and a
// refactor that forced their bodies to be edited would not have been
// behaviour-preserving. Nothing in the production path of this module refers to
// them any more, which is why the import is `#[cfg(test)]` — an unconditional
// one would be an unused import under `-D warnings`.
#[cfg(test)]
use crate::text::{CONTROL_REPLACEMENT, ESC};

/// The truncation marker appended to a line cut at [`DRIVER_OUTPUT_LINE_CELLS`]: `…`.
///
/// **Stays here, and does not move to `text.rs` with the class.** A display cap
/// is a display concern; the class is a class. Hoisting the cap into a general
/// escaping helper would silently truncate every CLI echo, every error message
/// and every rendered name at [`DRIVER_OUTPUT_LINE_CELLS`], which is why the
/// round-8 review's proposed `display_identity(&sanitize_render_line(..))`
/// one-liner is wrong as a general composition (D-21-9).
const ELLIPSIS: char = '\u{2026}';

/// Which journal source a buffered line came from, and therefore how it renders.
///
/// The kind is carried on the line rather than re-derived at render time because
/// the record it came from is gone by then — the buffer holds owned `String`s
/// and plain data, never a borrow of the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverLineKind {
    /// An event on the assistant / user / turn streams — the common case.
    Output,
    /// An event on the `stderr` stream: present but secondary.
    Stderr,
    /// `Diagnostic`, `EventsDropped`, `JournalTruncated` — never silently swallowed.
    Diagnostic,
    /// The terminal record (`RunEnded` / `ExecFinished`): the visual full stop.
    Terminal,
}

/// One line of live driver output, control-stripped and capped at append time,
/// carried in a type that cannot reach a terminal cell unescaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverOutputLine {
    /// Which journal source produced it.
    pub kind: DriverLineKind,
    /// The line's text — **the agent's own prose, read back off disk**.
    ///
    /// **What the TYPE guarantees, replacing what a caller used to promise**
    /// (21-28 T1, CR-02). This field read `pub text: String` with a doc saying
    /// it was "already through [`sanitize_render_line`]". That was true and it
    /// was not enough: `sanitize_render_line` answers only the CONTROL class
    /// (`ESC` / C0 / `DEL` / C1), so `U+202E`, `U+00AD` and the
    /// `U+E0000..U+E007F` tag block passed through it untouched — and
    /// `driver.rs`'s `output_line` handed the `String` straight to
    /// `Span::styled`. The tag block SURVIVES a `Paragraph` (measured per widget
    /// family; see `render_escape_guard`'s LIMIT 4), so those characters reached
    /// cells in the pane that displays what the model wrote, in a phase named
    /// for prompt-injection hardening.
    ///
    /// The two halves now live where each can be enforced:
    ///
    /// * **Control class + display cap, at APPEND time**, in
    ///   [`push_record`](DriverOutput::push_record) — the cap has to be applied
    ///   where the ring is bounded, or the ring stores unbounded lines (D-21-38).
    /// * **Invisible-formatting class, at RENDER time**, because
    ///   [`crate::text::Untrusted`] implements no `Display`, no `AsRef<str>` and
    ///   no `Into<Cow<'_, str>>`. There is no way to hand this to a ratatui sink
    ///   except [`shown`](crate::text::Untrusted::shown), so the render site is
    ///   a compile error until it escapes. A reader working through a list of
    ///   sites is not what holds this; the compiler is.
    ///
    /// The split is behaviour-preserving and that is PINNED, not asserted:
    /// `driver::tests::the_wrapped_line_composition_equals_shown_capped` shows
    /// `Untrusted::from_untrusted_source(sanitize_render_line(raw)).shown()`
    /// equals `shown_capped(raw)` over every `LOOK_ALIKE_PAIRS` fixture and the
    /// tree's control-class fixtures, with a non-vacuity arm so an equality
    /// between two identity functions cannot pass forever.
    pub text: crate::text::Untrusted,
}

/// One alias's bounded live-output ring (D-18).
///
/// * A **sibling map value** on [`AppContext`], shaped like `last_refresh`.
///   It deliberately does NOT live on `ProjectState`: that
///   type derives `PartialEq`, and `app.rs` uses the derived equality to
///   suppress the "Updated: {alias}" status message. Live output changes every
///   few seconds, so a field there would flood the status bar for an entire
///   multi-hour run — defeating a deliberate v1.4 feature for the whole duration
///   of the thing it is meant to report (ARCHITECTURE AP1).
/// * It holds owned `String`s, an enum and two counters — **never a file handle
///   and never a join handle**. `Action` derives `Clone` and a handle is not
///   `Clone` (D-20).
/// * **The map is pruned**, on the same 20-tick block as the reconciliation
///   probe, in `App::prune_driver_maps`. A new per-alias map that is not pruned
///   reintroduces the Phase 16 leak under a new name; this is the phase's only
///   remaining carry-forward obligation and it is a negative one.
///
/// The inner collection is **private on purpose**: the cap is enforced in
/// [`push_record`](DriverOutput::push_record) and a caller able to push directly
/// could bypass it, which is exactly the "a `Vec` that grows" failure the phase
/// context names.
///
/// `Clone` because one of these travels as an `Action` payload from the
/// background scan that read a selected run's journal off disk. It holds
/// owned strings, an enum and two counters — **never a file handle and never a
/// join handle** — so cloning it copies data and nothing else (D-20).
#[derive(Debug, Default, Clone)]
pub struct DriverOutput {
    /// **Which run this ring is speaking for** (CR-02).
    ///
    /// The map is keyed by alias alone, so without this field the buffer
    /// outlives the run it was filled for: run A finishes, run B starts in the
    /// same project, and B's pane paints A's assistant output, A's diagnostics
    /// and — worst — A's `run ended: succeeded_with_changes` terminal record,
    /// which [`crate::ui::screens::driver`] deliberately renders **last** and in
    /// the *currently selected* run's terminal colour. A live run would display
    /// a previous run's success as its own visual full stop, which is the
    /// display disagreeing with the disk in the direction that flatters the run.
    /// `DriverRunTally` and `DriverRunJournal` both carry a run id for exactly
    /// this reason; this is the one map that needed it and did not have it.
    ///
    /// Empty on a freshly defaulted buffer, which is a run id nothing can equal
    /// — so the first [`retarget`](DriverOutput::retarget) always adopts.
    run_id: String,
    lines: VecDeque<DriverOutputLine>,
    dropped: u64,
    record_truncated: bool,
}

impl DriverOutput {
    /// A buffer that already knows which run it speaks for.
    ///
    /// The scan builds one of these off disk for a *named* run; the live tail
    /// reaches its run id through [`retarget`](DriverOutput::retarget).
    pub fn for_run(run_id: &str) -> Self {
        Self {
            run_id: run_id.to_string(),
            ..Self::default()
        }
    }

    /// Which run this buffer's lines came from.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Point the buffer at `run_id`, **clearing it if that is a different run**.
    ///
    /// Called before the first push of every tail batch, mirroring what
    /// [`crate::app::update_driver_tally`] already does for the tally. Both
    /// overflow signals reset with the lines: `dropped` and `record_truncated`
    /// describe *this* buffer's shortfall, and carrying run A's dropped-line
    /// count into run B reports one run's loss as another's.
    pub fn retarget(&mut self, run_id: &str) {
        if self.run_id != run_id {
            self.clear();
            self.run_id = run_id.to_string();
        }
    }
    /// Sanitise one journal record's text and append it, dropping the oldest
    /// lines while over [`DRIVER_OUTPUT_RING_LINES`].
    ///
    /// **The cap asymmetry follows the legacy journal writer's:** the counter is
    /// the mechanism, not a per-drop log. Every dropped line increments
    /// [`dropped`](DriverOutput::dropped) and nothing else happens; the render
    /// layer shows one first line naming the count. A per-drop notice would
    /// itself be a line, and the buffer would spend its whole capacity
    /// announcing its own overflow.
    pub fn push_record(&mut self, kind: DriverLineKind, raw: &str) {
        let (lines, truncated) = sanitize_record_lines(raw);
        if truncated {
            self.record_truncated = true;
        }
        for text in lines {
            // **The ONE wrap site.** `push_record` is the only place a
            // `DriverOutputLine` is constructed, so wrapping here is what makes
            // the carrier's guarantee hold for every line in the ring rather
            // than for the lines one caller remembered to wrap (21-28 T1).
            let text = crate::text::Untrusted::from_untrusted_source(text);
            self.lines.push_back(DriverOutputLine { kind, text });
            while self.lines.len() > DRIVER_OUTPUT_RING_LINES {
                self.lines.pop_front();
                self.dropped = self.dropped.saturating_add(1);
            }
        }
    }

    /// The buffered lines, oldest first.
    pub fn lines(&self) -> impl Iterator<Item = &DriverOutputLine> {
        self.lines.iter()
    }

    /// How many lines the ring has dropped over this alias's whole session.
    ///
    /// Monotonic: it counts drops, not the current shortfall, so the rendered
    /// notice reads "{N} earlier lines dropped" truthfully after any number of
    /// wraps.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Whether **any** record appended to this buffer was cut at
    /// [`DRIVER_OUTPUT_RECORD_MAX_LINES`].
    ///
    /// Deliberately sticky rather than tracking only the most recent record: a
    /// pane that silently loses lines is precisely the "looks done but isn't"
    /// failure the phase context enumerates, and a flag that a later ordinary
    /// record clears would lose the signal.
    pub fn record_truncated(&self) -> bool {
        self.record_truncated
    }

    /// How many lines are currently buffered. Never exceeds
    /// [`DRIVER_OUTPUT_RING_LINES`].
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether nothing has been buffered yet.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Drop every buffered line and reset both overflow signals.
    ///
    /// **Private, and reached only through [`retarget`](DriverOutput::retarget)**
    /// (CR-02, WR-09). While this was `pub` it had zero call sites in the whole
    /// tree, and that absence *was* the stale-output defect. A public `clear`
    /// invites a caller that empties the ring without moving the run id, which
    /// leaves the buffer claiming a run whose lines it no longer holds.
    fn clear(&mut self) {
        self.lines.clear();
        self.dropped = 0;
        self.record_truncated = false;
    }
}

/// The live tail of the selected launcher run's `LOG.md` (30-02, D-23).
///
/// One per project view, on [`ProjectViewCache::launcher_log`]. It holds the byte
/// cursor of the last read, the identity of the file that cursor belongs to, the
/// bounded ring of lines already shown, and the park rules the log recorded. Owned
/// strings and plain numbers only: **never a file handle**, so it clones and moves
/// across threads freely.
///
/// A read result is applied only when it started where this cursor now stands, so a
/// stale or duplicated read can never show a line twice
/// ([`driver_run::apply_log_read`]).
#[derive(Debug, Default, Clone)]
pub struct LauncherLogTail {
    /// The run this tail speaks for; empty before the first read.
    pub run_id: String,
    /// Where the next read starts.
    pub cursor: crate::journal::reader::TailCursor,
    /// `(dev, ino)` of the `LOG.md` the cursor belongs to; a different one means the
    /// file was replaced (unix; `None` elsewhere, where truncation alone is detected).
    pub ident: Option<(u64, u64)>,
    /// The lines shown, through the one sanitising append.
    pub ring: DriverOutput,
    /// Item id to the `rule` of its last `status state=parked` event in the log
    /// (D-16). `item_states` carries no rule, so the log is the only tool-written
    /// source of why an item parked. Only rules from the log template's closed set
    /// are recorded.
    pub park_rules: std::collections::BTreeMap<String, String>,
    /// The log was truncated or replaced and is being read again from the start.
    pub reset_notice: bool,
    /// The run has no `LOG.md`.
    pub missing: bool,
    /// Why the last read of the log failed; the lines already shown stay. A good read
    /// clears it.
    pub error: Option<String>,
}

/// Make one string from disk safe to hand to the terminal.
///
/// **Every string this phase renders that originated on disk is untrusted**, and
/// this is the single append-time gate all of them pass through (18-UI-SPEC,
/// `## Untrusted Input Boundary`). Agent prose lands in an event's `text`,
/// `Diagnostic.detail`, the legacy `RunRecord.goal` on re-read and `gsd_command`.
///
/// **This function is now the CLASS plus the CAP, and nothing else** (D-21-9).
/// The character-class rules moved verbatim in behaviour to
/// [`crate::text::strip_terminal_controls`], which is the ONE production
/// spelling of them; what remains here is the display cap. Read that function's
/// doc for rules 1-3, including why C1 is not covered by the `ESC` rule.
///
/// 4. The result is truncated by **`char`** count to
///    [`DRIVER_OUTPUT_LINE_CELLS`] and suffixed with [`ELLIPSIS`]. Byte slicing
///    panics on a multibyte boundary, so the truncation is a `char` operation
///    and there is a test for exactly that.
///
/// **The refactor is behaviour-preserving and that is certified, not asserted.**
/// Every pre-existing test below passes with an UNMODIFIED body, and
/// [`the_capped_and_uncapped_compositions_agree_below_the_cap`](tests::the_capped_and_uncapped_compositions_agree_below_the_cap)
/// pins in both directions that the only difference between this and
/// `strip_terminal_controls` is the cap: they agree on every input whose
/// expansion is shorter than the cap, and they diverge above it.
///
/// **What it does NOT do, restated because the composition matters.** It answers
/// only the CONTROL class. The invisible-formatting class — `U+202E`, `U+00AD`,
/// `U+E0041` — passes through untouched.
///
/// **CORRECTED 2026-08-27 (21-28), with the falsified sentence quoted verbatim
/// beside its replacement.** The paragraph above used to end:
///
/// > *"…passes through untouched, which is why `driver.rs` and
/// > `driver_confirm.rs` compose `display_identity(&sanitize_render_line(..))`."*
///
/// That clause was offered as this function's own justification for answering
/// one class — and it was FALSE for four sites at the moment it was written:
/// the driver output pane (through [`DriverOutput::push_record`], reaching
/// `driver.rs`'s `output_line`), the injection rows, the dry-run preview, and
/// `driver_confirm.rs`'s opt-in disclosure. All four applied this function
/// alone. A reader who believed the clause had no reason to re-check the files,
/// which is how the gap survived a round whose entire subject was this
/// composition.
///
/// **What is true after 21-28, stated so a reader can check it rather than
/// trust it.** The two classes are held in two different ways, and the
/// difference is the point:
///
/// * The **output pane is held by a TYPE.** [`DriverOutputLine::text`] is
///   [`crate::text::Untrusted`], so its render site does not compile until it is
///   `shown()`. A new render of that value is a compile error.
/// * The **remaining site is held by a CALL** — `driver.rs`'s `shown_capped`.
///   (The injection rows and the dry-run preview that used to be two more were
///   retired in Phase 31, and `driver_confirm.rs`'s opt-in disclosure
///   renderer in 31-08.) Their carriers are bare `String`s, so a NEW render of
///   one would not fail to compile. What bounds that is the render-escape probe
///   and a census, not the compiler — **under-protection, silent** (D-21-39).
///
/// This function itself still answers exactly one class; the uncapped
/// composition of both is [`crate::text::render_for_terminal`].
///
/// This is built **beside** [`crate::journal::redact`] rather than on top of it:
/// that module redacts secrets in what is written to disk, which is a different job
/// from making bytes already on disk safe to paint.
///
/// Pure, which is what makes it testable at all.
pub fn sanitize_render_line(raw: &str) -> String {
    let cap = DRIVER_OUTPUT_LINE_CELLS;
    let expanded = crate::text::strip_terminal_controls(raw);

    if expanded.chars().count() <= cap {
        return expanded;
    }

    // Give the marker a cell of its own so the result stays within the cap:
    // `cap - 1` surviving characters plus the ellipsis is exactly `cap`.
    let mut out: String = expanded.chars().take(cap - 1).collect();
    out.push(ELLIPSIS);
    out
}

/// Split one journal record's text into buffered lines, sanitising each.
///
/// The split on `\n` happens **first**, before anything else: assistant output
/// is genuinely multi-line and is more readable split than collapsed onto one
/// truncated row. Returns the lines and whether the record was cut at
/// [`DRIVER_OUTPUT_RECORD_MAX_LINES`] — the caller surfaces the cut rather than
/// swallowing it.
pub fn sanitize_record_lines(raw: &str) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut truncated = false;
    for segment in raw.split('\n') {
        if lines.len() >= DRIVER_OUTPUT_RECORD_MAX_LINES {
            truncated = true;
            break;
        }
        lines.push(sanitize_render_line(segment));
    }
    (lines, truncated)
}

/// **The Defaults tab's in-progress edit text — a TYPE, because the defect it
/// closes is not an unescaped render** (CR-03, 21-30).
///
/// # What was actually wrong
///
/// `entry.value` for a `ConfigValueKind::String` row of the project's
/// `.planning/config.json` IS escaped where the Defaults list draws it:
/// `detail.rs`'s list render calls `shown(&entry.value)`. Pressing Enter on that
/// row copied **the same `entry.value`** into a plain `String` field and the
/// edit popup one render away drew that field raw, through a `Clear`ed
/// `Paragraph` where this tree measured the tag block surviving into cells.
///
/// So this was never a site that nobody escaped. It was **an escape that
/// existed and was laundered by a round trip through an untyped buffer** — and
/// escaping at the second render would have fixed this field while leaving the
/// mechanism intact for the next one. Wrapping [`crate::text::Untrusted`] is
/// what makes the round trip impossible instead of merely repaired: this type
/// has no `Display`, no `AsRef<str>` and no `Into<Cow<'static, str>>`, and the
/// only route to a cell is [`shown`](Self::shown).
///
/// # The construction that actually fails, MEASURED (WR-04, T-21-33-03)
///
/// `21-33`'s executor wrote the failing call into a scratch edit and captured
/// the compiler's answer verbatim. Handing the buffer to ratatui directly —
/// `Span::styled(buffer, Style::default())` — is refused at the bound the three
/// absences are about:
///
/// ```text
/// error[E0277]: the trait bound `Cow<'_, str>: std::convert::From<screens::EditBuffer>` is not satisfied
///     --> src/ui/screens/mod.rs:1774:37
///      |
/// 1774 |         ratatui::text::Span::styled(buffer, ratatui::style::Style::default())
///      |         --------------------------- ^^^^^^ the trait `std::convert::From<screens::EditBuffer>` is not implemented for `Cow<'_, str>`
///      |         |
///      |         required by a bound introduced by this call
///      |
///      = note: required for `screens::EditBuffer` to implement `Into<Cow<'_, str>>`
/// note: required by a bound in `ratatui::prelude::Span::<'a>::styled`
///     --> ratatui-core-0.1.2/src/text/span.rs:163:12
///      |
///  161 |     pub fn styled<T, S>(content: T, style: S) -> Self
///      |            ------ required by a bound in this associated function
///  162 |     where
///  163 |         T: Into<Cow<'a, str>>,
///      |            ^^^^^^^^^^^^^^^^^^ required by this bound in `Span::<'a>::styled`
/// ```
///
/// **Correction, dated and left legible rather than made silently.** Until
/// `21-33` this paragraph argued from `Span::styled(buffer.clone(), ..)`. That
/// example named a method this type does not have — `EditBuffer` derives
/// nothing at all, `Clone` included — so it never described a reachable call.
/// Measured, it fails at a different error entirely, before the trait bound is
/// ever consulted:
///
/// ```text
/// error[E0599]: no method named `clone` found for struct `screens::EditBuffer` in the current scope
///     --> src/ui/screens/mod.rs:1778:44
///      |
///  787 | pub struct EditBuffer(crate::text::Untrusted);
///      | --------------------- method `clone` not found for this struct
/// ```
///
/// The old example therefore demonstrated a missing `Clone`, not the three
/// absences it was cited for. A maintainer who tested the claim would have
/// found the example wrong and might reasonably have concluded the claim was
/// too — which is why this is corrected in place with both errors on the
/// record rather than quietly rewritten.
///
/// # The absences are CERTIFIED, not asserted in prose
///
/// Verification pass 11 measured this doc's trait-absence claim as prose-only
/// (`grep -c "implements_"` in this file returned **0**), the same standard
/// 21-27 had already applied to [`crate::text::Untrusted`]. All three absences
/// are now driven by
/// [`an_edit_buffer_implements_none_of_the_string_conversions`](tests::an_edit_buffer_implements_none_of_the_string_conversions),
/// an autoref-specialization probe with a matching `String` presence arm per
/// absence, each observed RED by planting its impl. Adding any one of the three
/// now fails that test instead of passing silently.
///
/// # The thing this fix could have made WORSE, and why there is exactly one raw take
///
/// The escape is for READING. What the operator types must be what gets
/// PERSISTED. The safest-LOOKING implementation — escape once, keep the escaped
/// form — would write a `U+XXXX` spelling into the operator's `config.json`,
/// silently rewriting their file with a rendering of itself. That is strictly
/// worse than the popup this closes, and it would pass every escaping assertion
/// in this tree. Hence [`take_raw_for_persistence`](Self::take_raw_for_persistence):
/// one take, named for the one question it answers, pinned byte-identical by
/// `tests::what_the_operator_types_is_what_is_persisted`.
///
/// # Character operations, not byte operations
///
/// [`edit`](Self::edit) adds and removes whole characters, never bytes. A
/// byte-indexed edit buffer is the same shape as the `&sid[..8]` panic round 9
/// replaced one file over, and it is asserted over a multibyte edit by
/// `tests::the_edit_buffer_pushes_and_pops_whole_characters` rather than assumed
/// from `String::pop`'s documentation.
///
/// # Why a wrapper rather than a bare `Untrusted` field
///
/// [`ProjectViewCache`] derives `Default`. A bare `Untrusted` field would need
/// `impl Default for Untrusted` — a trait ADDITION to the carrier in the same
/// round that certified its trait surface at six absences (21-27, WR-01), made
/// in a file this change does not own. A hand-written `Default` on the wrapper
/// costs nothing and leaves the carrier exactly where it was certified
/// (D-21-48).
pub struct EditBuffer(crate::text::Untrusted);

/// Hand-written rather than derived, so [`crate::text::Untrusted`] does not have
/// to grow a `Default` — see the type's doc, D-21-48.
impl Default for EditBuffer {
    fn default() -> Self {
        Self(crate::text::Untrusted::from_untrusted_source(String::new()))
    }
}

impl EditBuffer {
    /// Seed the buffer with a value this build did not author — the
    /// `entry.value` the operator pressed Enter on.
    pub fn seed_from_untrusted_source(raw: String) -> Self {
        Self(crate::text::Untrusted::from_untrusted_source(raw))
    }

    /// Apply a key the operator pressed, by the rules of every text prompt
    /// ([`text_prompt::edit_text`]). Returns whether it was an editing key, never what
    /// it changed.
    pub fn edit(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let mut raw = self.0.as_raw_for_logic_only().to_string();
        let edited = text_prompt::edit_text(&mut raw, code, modifiers, |_, _| true);
        self.0 = crate::text::Untrusted::from_untrusted_source(raw);
        edited
    }

    /// Discard the edit (Esc).
    pub fn clear(&mut self) {
        self.0 = crate::text::Untrusted::from_untrusted_source(String::new());
    }

    /// **What a human READS** — both classes escaped, via
    /// [`crate::text::render_for_terminal`]. The only route from this type to a
    /// terminal cell.
    pub fn shown(&self) -> crate::text::Rendered {
        self.0.shown()
    }

    /// How many CHARACTERS the buffer holds. A count, never content.
    pub fn char_count(&self) -> usize {
        self.0.as_raw_for_logic_only().chars().count()
    }

    /// **The SECRET prompt's only render route** (quick task 260926-jnf,
    /// T-jnf-02): one `•` per typed character and nothing of the content, so
    /// the operator can see keystrokes and Backspace land while an API key
    /// being typed never reaches a cell. A secret prompt must draw this, never
    /// [`shown`](Self::shown).
    pub fn masked(&self) -> String {
        "•".repeat(self.char_count())
    }

    /// **The one raw take, and the one question it answers: what gets WRITTEN
    /// BACK to the operator's `.planning/config.json`.**
    ///
    /// Takes by value and leaves the buffer empty, the way
    /// `std::mem::take(&mut cache.defaults_text_buffer)` did — the Enter handler
    /// both persists the value and closes the overlay in one step. Deliberately
    /// unattractive to type: reaching for it is a choice a reviewer sees in a
    /// diff. There is no second raw accessor and no `Display`, so a display
    /// escape has no route to disk.
    pub fn take_raw_for_persistence(&mut self) -> String {
        let raw = self.0.as_raw_for_logic_only().to_string();
        self.clear();
        raw
    }
}

/// What the Phases-tab Waves-pane cursor rests on (quick 260926-2l4,
/// [inferred I-6]): a wave header (or a merged row, which answers to any wave
/// in its range) by wave number — `None` is the `w?` bucket — or a plan by its
/// scanned stem. An identity, never an index: when its target disappears the
/// cursor falls to the first row at or after it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WavesCursor {
    Wave(Option<u32>),
    Plan(String),
}

#[derive(Default)]
pub struct ProjectViewCache {
    pub backlog_items: Vec<BacklogItem>,
    pub backlog_selected: usize,
    /// The Backlog content pane is open AND focused: while set, j/k and
    /// PgUp/PgDn scroll the pane instead of moving the selection
    /// (quick-260924-drx). Enter or Esc clears it.
    pub backlog_expanded: bool,
    /// First visible row of the open Backlog content pane. Reset whenever the
    /// pane opens or closes; clamped through `clamp_scroll` against the
    /// metrics the last render recorded.
    pub backlog_scroll: u16,
    pub git_entries: Vec<GitLogEntry>,
    /// Why the last load of the log failed. `None` after a load that succeeded. The rows of
    /// the load before it stay.
    pub git_error: Option<crate::text::Untrusted>,
    pub git_selected: usize,
    pub git_planning_only: bool,
    /// The selected commit's message AND file stat, or why git could not show the
    /// commit — **and its presence IS "the pane is open"** (QD-09).
    ///
    /// There is deliberately no separate `git_detail_open` flag beside it. A
    /// value plus an active flag is two fields that can disagree, and this pane
    /// is closed from SIX different key arms; six sites setting two fields is
    /// six chances for one of them to set only one. Every transition goes
    /// through [`ProjectViewCache::open_git_commit_detail`],
    /// [`ProjectViewCache::close_git_commit_detail`] or
    /// [`ProjectViewCache::apply_loaded_commit_detail`], so the three fields
    /// below cannot drift apart.
    pub git_commit_detail: Option<Result<GitCommitDetail, crate::text::Untrusted>>,
    /// Scroll offset into [`Self::git_commit_detail`]'s body.
    ///
    /// **Meaningless while the Option is `None`** and zeroed on both
    /// transitions, so a newly opened commit starts at its first line rather
    /// than inheriting the previous commit's offset.
    pub git_commit_scroll: u16,
    pub loading_backlog: bool,
    /// Something changed while the Backlog was being read, so it is read once more.
    pub reload_backlog: bool,
    /// The Backlog tab was opened, so changes of the project have to reach its list.
    pub backlog_opened: bool,
    /// How many reads of a backlog item's text were started; an answer of any but the
    /// last one is dropped.
    pub backlog_text_reads: u64,
    pub loading_git: bool,
    /// The raw hash of the commit the pane waits for, while its load runs. It is only
    /// compared, never drawn.
    pub pending_commit_detail: Option<String>,
    pub pipeline_selected: usize,
    /// The Phases tab's Waves-pane cursor (quick 260926-2l4, [inferred I-6]):
    /// a row IDENTITY, never an index, so it survives refreshes and folds.
    /// `None` until the pane is entered; cleared whenever the phase selection
    /// moves on the list.
    pub waves_cursor: Option<WavesCursor>,
    /// The Waves-pane waves whose fold state differs from the default, keyed
    /// by `(phase_key, wave)` — `None` is the `w?` bucket. Toggled by
    /// `Enter`/`Space` on a wave or merged row; per project, in memory only,
    /// the `roadmap_fold_toggles` pattern ([inferred I-4]).
    pub waves_toggles: std::collections::HashSet<(String, Option<u32>)>,
    /// The Phases tab's Owner block view state (36-04, D-18): the expanded
    /// groups, open folds, cursor stop and fold sub-cursor, all row IDENTITIES
    /// (`GroupKey`, `Fold`, `Stop`), never indices, so they survive a digest
    /// refresh the way `waves_cursor` survives a roadmap reload. Per project, in
    /// memory only; a restart resets it.
    pub owner_block: owner_block::OwnerBlockState,
    /// What the Roadmap tab's cursor rests on: a phase (by `phase_key`) or a
    /// band row. `None` means "resolve to the default" (the active phase,
    /// else the first phase not done). A reader-generated key, not
    /// third-party prose, and never an index: it survives ROADMAP reloads and
    /// folds (D-A05). The Phases tab writes it back when its selection moves,
    /// so the two tabs share one selected phase (D-B03).
    pub roadmap_cursor: Option<crate::ui::roadmap_graph::CursorTarget>,
    /// The Roadmap bands whose fold state differs from the default (the
    /// shipped summary folded, every other band open). Toggled per project by
    /// `Space` / `Enter` on that tab; in memory only (D-B09).
    pub roadmap_fold_toggles: std::collections::HashSet<crate::ui::roadmap_graph::BandKey>,
    /// The `h` / `l` edge walk in progress: repeating the key cycles the
    /// ORIGIN phase's edges. Cleared by every other Roadmap key.
    pub roadmap_edge_walk: Option<crate::ui::roadmap_graph::EdgeWalk>,
    pub queue_selected: usize,
    pub sessions_selected: usize,
    /// The highlighted line of the Sessions tab's Agents sub-view list,
    /// clamped against `detail::agent_list_len` at every key and render.
    pub agents_selected: usize,
    /// The last-used sub-view of each tab that has two (Sessions › Agents,
    /// Docs › Milestones), keyed by `detail::tab_index` — so the tab's digit
    /// re-opens the sub-tab the operator left it on (quick 260926-1t1, D-04).
    /// Written by every arrival through `detail::switch_to_sub_view`, read by
    /// `detail::switch_to_tab`. Per project and in memory only, like
    /// `detail_sub_view_per_project`.
    pub last_sub_view_per_tab: HashMap<usize, DetailSubView>,
    pub archive_depth: crate::archive::ArchiveDepth,
    /// Milestone version strings scanned out of `.planning/archive/`.
    ///
    /// **`Untrusted`, not `String`** (D-21-20). These are directory-derived
    /// names read off disk, drawn by the Archive tab's `MilestoneList` depth
    /// through a `ListItem`. Leaving this one a bare `String` while
    /// `ArchiveFile::name` and `PhaseArchive::{name, display_name}` carry the
    /// type would put one raw carrier in the middle of a set that is otherwise
    /// closed — which is the shape that let one of three `display_identity`
    /// call sites be dead for four rounds.
    pub archive_milestones: Vec<crate::text::Untrusted>,
    /// Whether a listing of the milestones has arrived, an empty one included.
    pub archive_listed: bool,
    /// The release-map badge per milestone key (`<version>-RELEASE-MAP.json`,
    /// quick task 261201-89k), replaced wholesale by each discovery so a deleted
    /// map drops its badge. Plain counts and authored words, so not `Untrusted`
    /// (I-89k-2).
    pub archive_release_maps: HashMap<String, crate::archive::ReleaseMapBadge>,
    pub archive_selected: [usize; 4],
    pub archive_scroll_offset: u16,
    pub archive_loading: bool,
    /// The BODY of the archive file being viewed.
    ///
    /// Deliberately still a `String`, and this is a disclosure rather than an
    /// omission: a file body is not a name. It is rendered through
    /// `archive::render_markdown_lines`, a whole markdown pipeline with its own
    /// question about what escaping means for a document, and half-retyping it
    /// here would claim a bound this plan does not deliver. Named in the
    /// remainder instead. **Direction: under-protection, silent.**
    pub archive_file_content: Option<String>,
    /// Path `archive_file_content` was read from; lets the `$EDITOR` return
    /// path re-read the body after an edit (mirrors `browser_file_path`).
    pub archive_file_path: Option<PathBuf>,
    /// The NAME of the archive file being viewed, drawn into the tab header.
    ///
    /// **`Untrusted`** (D-21-20), for the same reason as `archive_milestones`.
    pub archive_file_name: Option<crate::text::Untrusted>,
    pub defaults_config: Option<crate::state_reader::config_json::GsdConfig>,
    /// Parsed contents of ~/.gsd/defaults.json — layered under
    /// `defaults_config` for display and editable via the `g` scope switch
    /// (`d` is its alias; quick 260927-t3s D-01, I-2).
    pub defaults_user_config: Option<crate::state_reader::config_json::GsdConfig>,
    /// Why the project's `config.json` could not be used at the last load: it reads on
    /// from the file's name. `None` when it was loaded or does not exist. Both reasons
    /// hold only our own words, positions and the operating system's error text, never
    /// file content, because these files can hold API keys.
    pub defaults_config_error: Option<String>,
    /// The same for the global defaults file.
    pub defaults_user_config_error: Option<String>,
    /// The global-defaults file resolved at Config arrival and on `r`
    /// (`~/.gsd/defaults.json` in production). The Config tab reads it and
    /// writes to it, so the file that was loaded is the file that gets
    /// written; `None` means global edits are not persisted (quick
    /// 260927-t3s, I-7). Tests point it at a TempDir.
    pub defaults_user_path: Option<std::path::PathBuf>,
    /// The answer of `git check-ignore -q --no-index -- .planning` in the
    /// project root: `None` until the probe answers (and while it runs); only
    /// the Project view's `commit_docs` rows read it, to show gsd-core's
    /// gitignored-`.planning/` rung (quick task 261201-89j).
    pub defaults_planning_gitignored: Option<bool>,
    /// Which file the Defaults tab is currently editing.
    pub defaults_edit_target: DefaultsEditTarget,
    pub defaults_selected: usize,
    /// When `Some(entry_idx)`, a dropdown OR text input is open for that entry.
    /// The render code decides which UI to show based on the entry's kind.
    pub defaults_editing: Option<usize>,
    /// Cursor position inside the open dropdown (only used for Bool/Enum).
    pub defaults_dropdown_selected: usize,
    /// In-progress text the user is typing for a String-kind entry.
    ///
    /// **[`EditBuffer`], not `String`** (CR-03, 21-30). It is seeded with a copy
    /// of an `entry.value` the list render already escapes, so as a bare
    /// `String` it laundered that escape into a raw popup one render away. Read
    /// the type's doc for why the fix is a type rather than a `shown()` at the
    /// popup.
    pub defaults_text_buffer: EditBuffer,
    /// The operator-typed `/` filter for the Config tab (quick 260922-hdi).
    ///
    /// Matched raw (case-insensitively) against each row's key and category,
    /// and only ever drawn through `shown()`. It narrows what the tab SHOWS;
    /// `defaults_selected` / `defaults_editing` stay indices into the
    /// UNFILTERED entry list.
    pub defaults_filter: String,
    /// True while the Config tab's filter input line has focus: every
    /// character key edits `defaults_filter` instead of firing a shortcut.
    pub defaults_filter_typing: bool,
    // ── Docs browser tab state ────────────────────────────────────────
    pub browser_depth: crate::browser::BrowserDepth,
    /// `None` until the user first activates the Docs tab; then set to the
    /// initial active-phase dir (or `.planning/` root if milestone complete).
    pub browser_current_dir: Option<PathBuf>,
    /// Root directory of the browse session (the project's `.planning/`).
    /// Used as the boundary for "navigate up" — Backspace at this dir is a no-op.
    pub browser_root: Option<PathBuf>,
    /// Entry directory the browser opened on (active phase or root). `g` jumps
    /// to `browser_root`; `p` jumps back here.
    pub browser_entry_dir: Option<PathBuf>,
    pub browser_entries: Vec<crate::browser::BrowserEntry>,
    pub browser_selected: usize,
    pub browser_scroll_offset: u16,
    /// The BODY of the browsed file. Still a `String`, for the same reason and
    /// with the same disclosed direction as `archive_file_content` above.
    pub browser_file_content: Option<String>,
    /// Path the current `browser_file_content` was read from; lets the
    /// `$EDITOR` return path re-read the body after an edit.
    pub browser_file_path: Option<PathBuf>,
    /// The NAME of the browsed file, drawn into the Browse tab's breadcrumb
    /// header. **`Untrusted`** (D-21-20).
    pub browser_file_name: Option<crate::text::Untrusted>,
    // ── Driver tab view state (D-18) ──────────────────────────────────
    //
    // View state lives here rather than beside the ring buffer on
    // `AppContext` because `ProjectViewCache` is `#[derive(Default)]`: these
    // five fields are additive with zero constructor churn, while a field on
    // `AppContext` costs an edit at all four construction sites.
    /// Scroll offset of the live-output pane, in lines.
    ///
    /// Clamped in the key handler against the viewport metrics the render pass
    /// records — PageDown adds *then* clamps, PageUp/Up clamps *first* then
    /// subtracts (UIFIX-04).
    pub driver_scroll_offset: u16,
    /// Whether the output pane is following the tail.
    ///
    /// The one behaviour a `Paragraph::scroll` viewer does not give for free
    /// (D-19). `false` by default, which is correct: an unselected Driver tab
    /// has nothing to follow, and the tab sets it when a run is selected.
    pub driver_follow: bool,
    /// The project's **launcher** runs (`.planning/meta-manager/drivers/<run-id>/`),
    /// newest first, at most 20 (28-07, D-30).
    ///
    /// Filled by its own off-thread listing
    /// ([`AppContext::schedule_launcher_refresh`], 30-01) from
    /// [`crate::state_reader::driver_frontmatter::list_driver_runs`], and replaced
    /// wholesale by `Action::LauncherRunsRefreshed`. Each row carries the status
    /// `read_driver_run` derived from the run lock, never the raw `status:` word.
    /// An unreadable `DIRECTION.md` is that row's `Err`.
    pub launcher_runs: Vec<crate::state_reader::driver_frontmatter::DriverRunEntry>,
    /// Index into `launcher_runs` of the highlighted row (28-07, D-11); re-pinned to
    /// [`Self::launcher_selected_id`] whenever `Action::LauncherRunsRefreshed`
    /// replaces the rows.
    pub launcher_selected: usize,
    /// Whether the first `Action::LauncherRunsRefreshed` for this alias has landed.
    /// Until it has, the detail pane shows `Loading...` rather than an empty state
    /// that would claim there are no runs.
    pub launcher_listed: bool,
    /// Alive while a listing of this project's launcher runs is running
    /// ([`AppContext::schedule_launcher_refresh`]): every running listing holds the other
    /// end, which goes away with its thread however that ends, so the mark cannot stick.
    /// Per project, so one on a dead disk does not stop the listing of another.
    pub(crate) launcher_listing: std::sync::Weak<()>,
    /// The id of the run the selection is pinned to. A refresh that adds a newer run
    /// above the selected one keeps this run selected; if the run is gone the index
    /// is clamped into range instead.
    pub launcher_selected_id: Option<String>,
    /// This project's launcher-run marker for the dashboard (30-03, D-12, D-13): the
    /// highest of crashed, parked, driven, stale and unknown across its launcher runs,
    /// and whether any holds its run lock.
    ///
    /// `None` until the project's first marker scan lands, so before that there is no
    /// driver-derived badge and no attention contribution, never a guessed class. Set
    /// wholesale by `Action::LauncherMarkersRescanned` (the 20-tick scan), by
    /// `Action::LauncherMarkerScanned` (a `DriverRun` event for a project whose Driver
    /// tab is not on top) and by the launcher-run refresh handlers (tab on top).
    pub launcher_marker: Option<driver_run::LauncherMarker>,
    /// What the last read of the **selected** launcher run's `DIRECTION.md` found:
    /// the frontmatter, the live body `control` and the body's items (30-02, D-06).
    ///
    /// Filled off the render thread by `schedule_launcher_refresh` and
    /// `schedule_selected_run_refresh` and stored only when its `run_id` is still the
    /// selected run's, so a late result for a run the user has moved off is dropped.
    /// The renderer shows it only under the run it names ([`RunDetail::run_id`]).
    ///
    /// [`RunDetail::run_id`]: driver_run::RunDetail::run_id
    pub launcher_detail: Option<Box<driver_run::RunDetail>>,
    /// The live tail of the selected launcher run's `LOG.md` (30-02, D-23).
    pub launcher_log: LauncherLogTail,
    /// The id of the item the item cursor is on (`[` / `]`), an identity rather than
    /// an index so a refresh that reorders rows keeps it. Re-defaulted to the first
    /// parked item, else `current_item`, else the first row when the selection
    /// changes or the id is no longer listed.
    pub launcher_item_cursor: Option<String>,
    /// Answers that could not be written while the user was somewhere else, by run id
    /// and item id. The next `a` on that item of that run takes the text into its input.
    pub answer_drafts: HashMap<(String, String), String>,
    /// The launch form's host check and `driver check` verdict for the run the form is
    /// open on (30-05, D-20): the run id it was computed for, and the plain-data result.
    ///
    /// Written by `Action::DriverLaunchPreflighted` and read by the form, which ignores
    /// a result whose run id is not its own. The R key clears it before it opens a form,
    /// so a form never shows the verdict of an earlier one.
    pub launch_preflight: Option<(String, driver_launch::LaunchPreflight)>,
    /// What the new-run slug input shows besides its preview (30-05, D-18): today only
    /// that the run it asked for already exists. Cleared when the input opens and on
    /// every edit of the slug.
    pub new_run_status: Option<driver_launch::NewRunStatus>,
    /// The pending todos the one-off picker lists (quick 261103-f5y): `None` while
    /// the listing is in flight, filled by `Action::OneoffTodosListed`.
    pub oneoff_todos: Option<Result<crate::oneoff::todos::PendingTodos, String>>,
    /// The project's newest one-off runs, newest first, read by the Driver tab's
    /// slow-tick refresh (`Action::OneoffStatusRefreshed`). Empty when the project has
    /// none (quick 261103-hx7, C-27).
    pub oneoff_runs: Vec<crate::oneoff::store::OneoffView>,
    /// The merge diff the `T` list's `d` asked for, keyed by the run it belongs to
    /// (`Action::OneoffDiffLoaded`); never shown for another run (I-22).
    pub oneoff_diff: Option<(String, Result<Vec<String>, String>)>,
    /// The live viewer's bounded line buffer (quick 261103-gt1), filled by
    /// `Action::OneoffStreamBatch` from the background tail.
    pub oneoff_stream: Option<oneoff_viewer::OneoffStream>,
}

impl ProjectViewCache {
    /// Whether the browser or the archive viewer shows the file at `path`.
    pub fn shows_file(&self, path: &std::path::Path) -> bool {
        self.browser_shows(path) || self.archive_shows(path)
    }

    fn browser_shows(&self, path: &std::path::Path) -> bool {
        self.browser_file_content.is_some() && self.browser_file_path.as_deref() == Some(path)
    }

    /// Milestone `milestone` was read again: move the open phase and file from its `old`
    /// listing to their places in the `new` one. A phase that is gone leaves the phase list,
    /// a file that is gone the file list of its phase.
    pub(crate) fn follow_archive_listing(
        &mut self,
        milestone: &str,
        old: Option<&crate::archive::MilestoneArchive>,
        new: &crate::archive::MilestoneArchive,
    ) {
        use crate::archive::{ArchiveDepth, ArchiveFile};
        let (open, phase_idx, viewing) = match &self.archive_depth {
            ArchiveDepth::MilestoneList => return,
            ArchiveDepth::PhaseList { milestone } => (milestone, None, false),
            ArchiveDepth::FileList {
                milestone,
                phase_idx,
            } => (milestone, Some(*phase_idx), false),
            ArchiveDepth::FileView {
                milestone,
                phase_idx,
                ..
            } => (milestone, *phase_idx, true),
        };
        if open != milestone {
            return;
        }
        let milestone = open.clone();
        let shown = self.archive_file_path.as_deref().filter(|_| viewing);
        let place = |files: &[ArchiveFile]| files.iter().position(|f| Some(&*f.path) == shown);
        let top = new.top_level_files.len();
        let phase = phase_idx.and_then(|idx| {
            let name = &old?.phases.get(idx)?.display_name;
            new.phases.iter().position(|p| p.display_name == *name)
        });
        let file = match phase {
            Some(phase) => place(&new.phases[phase].files),
            None if phase_idx.is_none() => place(&new.top_level_files),
            None => None,
        };
        if let Some(row) = phase.map(|phase| top + phase).or(file) {
            self.archive_selected[1] = row;
        }
        if let (Some(file), true) = (file, phase.is_some()) {
            self.archive_selected[2] = file;
        }
        let last_row = (top + new.phases.len()).saturating_sub(1);
        self.archive_selected[1] = self.archive_selected[1].min(last_row);
        if let Some(phase) = phase {
            let last_file = new.phases[phase].files.len().saturating_sub(1);
            self.archive_selected[2] = self.archive_selected[2].min(last_file);
        }
        self.archive_depth = match (phase, file) {
            (phase_idx, Some(file_idx)) => ArchiveDepth::FileView {
                milestone,
                phase_idx,
                file_idx,
            },
            (Some(phase_idx), None) => ArchiveDepth::FileList {
                milestone,
                phase_idx,
            },
            (None, None) => ArchiveDepth::PhaseList { milestone },
        };
    }

    fn archive_shows(&self, path: &std::path::Path) -> bool {
        self.archive_file_content.is_some() && self.archive_file_path.as_deref() == Some(path)
    }

    /// Show the new text of the file at `path` in each viewer that has it open, as that
    /// viewer reads it. For a return from `$EDITOR`.
    pub fn replace_file_text(&mut self, path: &std::path::Path, browser: &str, archive: &str) {
        if self.browser_shows(path) {
            self.browser_file_content = Some(browser.to_string());
        }
        if self.archive_shows(path) {
            self.archive_file_content = Some(archive.to_string());
        }
    }

    /// Open the Git tab's commit pane on `detail`.
    ///
    /// The ONE place the pane opens (QD-09): it sets the Option, zeroes the
    /// scroll offset so the new commit starts at its first line, and ends the
    /// waiting, because the thing that was loading has just arrived.
    pub fn open_git_commit_detail(
        &mut self,
        detail: Result<GitCommitDetail, crate::text::Untrusted>,
    ) {
        self.git_commit_detail = Some(detail);
        self.git_commit_scroll = 0;
        self.pending_commit_detail = None;
    }

    /// Put a newly read log on the Git tab, with the cursor on the commit it was on. When
    /// that commit is no longer listed, its pane closes.
    pub(crate) fn show_git_log(&mut self, entries: Vec<GitLogEntry>) {
        let raw = |entry: &GitLogEntry| entry.hash.as_raw_for_logic_only().to_string();
        let selected = self.git_entries.get(self.git_selected).map(raw);
        match entries
            .iter()
            .position(|entry| Some(raw(entry)) == selected)
        {
            Some(index) => self.git_selected = index,
            None => {
                self.close_git_commit_detail();
                self.git_selected = self.git_selected.min(entries.len().saturating_sub(1));
            }
        }
        self.git_entries = entries;
        self.git_error = None;
    }

    /// Close the Git tab's commit pane.
    ///
    /// The ONE place the pane closes, called from all six key arms that dismiss
    /// it — Esc, `j`, `k`, PageUp, PageDown and the `p` filter toggle. Six arms
    /// each clearing three fields by hand is six chances for one of them to
    /// clear two.
    pub fn close_git_commit_detail(&mut self) {
        self.git_commit_detail = None;
        self.git_commit_scroll = 0;
        self.pending_commit_detail = None;
    }

    /// Whether the commit pane is on screen: a commit is open, or one is loading.
    pub(crate) fn commit_pane_on_screen(&self) -> bool {
        self.git_commit_detail.is_some() || self.pending_commit_detail.is_some()
    }

    /// Apply a commit detail that has just finished loading.
    ///
    /// `hash` is the raw hash the load was asked for. Only the answer the pane waits for
    /// counts: any other one belongs to a commit the user has left, or to a pane he has
    /// closed, and changes nothing. The awaited answer ends the waiting, and opens the pane
    /// if its row is still selected, so one commit's text never stands under the row of
    /// another.
    pub fn apply_loaded_commit_detail(
        &mut self,
        hash: &str,
        detail: Result<GitCommitDetail, crate::text::Untrusted>,
    ) {
        if self.pending_commit_detail.as_deref() != Some(hash) {
            return;
        }
        self.pending_commit_detail = None;

        let selected_hash = self
            .git_entries
            .get(self.git_selected)
            // RAW: a hash is a lookup, not something a human reads here. An
            // escaped hash would compare equal to nothing.
            .map(|entry| entry.hash.as_raw_for_logic_only());

        if selected_hash == Some(hash) {
            self.open_git_commit_detail(detail);
        }
    }
}

pub struct AppContext {
    pub config: Config,
    pub config_path: PathBuf,
    pub project_states: HashMap<String, ProjectState>,
    pub table_state: TableState,
    pub filtered_aliases: Vec<String>,
    pub filter_text: String,
    pub change_tracker: ChangeTracker,
    pub detail_sub_view_per_project: HashMap<String, DetailSubView>,
    pub view_cache: HashMap<String, ProjectViewCache>,
    pub status_message: Option<(String, std::time::Instant)>,
    pub error_message: Option<String>,
    pub event_tx: Option<UnboundedSender<Action>>,
    /// Count of full `parse_project_state` dispatches this process has issued.
    ///
    /// * **Load-bearing for OBS-06.** A driver journal append must never
    ///   increment it. `App::schedule_reparse` is the only writer, which is
    ///   what makes the assertion "zero re-parses" mean anything.
    /// * It is deliberately **not** `#[cfg(test)]`-gated, for two reasons: a
    ///   gated counter means the test exercises a different binary than
    ///   production, and the count is a legitimate diagnostic in its own right
    ///   that Phase 18's driver surface may want to render.
    pub reparse_dispatches: u64,
    /// Per-alias owner digest: what waits on the human, in the current milestone
    /// and archived (36 D-02).
    ///
    /// * A **sibling map**, like `agent_views` below, and for the same reason: it
    ///   must not live on `ProjectState`. That type's derived `PartialEq` drives
    ///   the `Updated: {alias}` message and is compared by the driver loop, `next`
    ///   and the router; a digest field there would make every UAT row flipped to
    ///   `pass` look like a project change.
    /// * Filled by a re-parse (`ProjectStateLoaded.digest`) and, once per
    ///   alias, by the digest-only first fill (`OwnerDigestLoaded`); never on the
    ///   render path. An alias without an entry renders a blank `You` cell, never
    ///   `·` (absent data must not read as clean, D-09). A project whose folder or
    ///   `.planning/` is gone holds no entry (WR-01); surfaces read through
    ///   [`AppContext::owner_digest`], never this map directly.
    /// * Removed with the project's state when it is removed from the dashboard
    ///   (WR-02), and pruned with the other alias-keyed maps in
    ///   `App::prune_driver_maps` as the backstop.
    pub owner_digests: HashMap<String, crate::state_reader::owner_items::OwnerDigest>,
    /// Aliases whose owner digest cannot arrive until a new trigger (37-04,
    /// coordinator directive 2): the reader panicked in the reparse task
    /// (`ProjectStateLoaded { digest: None }`) or in the first fill
    /// (`Action::OwnerDigestFailed`). The inbox shows them as `unreadable`
    /// instead of `loading`, so absent data is never counted as clean and never
    /// loads forever; there is no timer. A later digest for the alias clears the
    /// entry and `App::prune_driver_maps` drops an unregistered alias.
    pub owner_digest_failed: std::collections::HashSet<String>,
    /// The `(alias, project-relative file)` pairs whose acknowledge child is running
    /// (37 D-16): a second `A` for the same file says so instead of starting
    /// another writer. Inserted when Yes starts the child, removed by the
    /// `OwnerAcknowledged` handler; a child that never answers is bounded by its
    /// 10 s budget, and the runner always sends a result.
    pub owner_ack_busy: std::collections::HashSet<(String, String)>,
    /// A clipboard tool is running (37-07, IN-06): a second `y` says so instead of
    /// stacking another `wl-copy` or `xclip`. Set when the copy starts, cleared by
    /// the `ClipboardCopied` handler; the runner always answers.
    pub owner_copy_busy: bool,
    /// The Owner inbox's view state (37-03, D-10): the cursor identity and the
    /// scroll offset. It lives on the context rather than on `InboxScreen` so a
    /// popup pushed above the inbox can repaint it as its background, and `i`
    /// on the dashboard resets it so every visit starts on the first row.
    pub inbox_view: inbox::InboxViewState,
    /// What each settle Yes left behind: the `settling…` badge on the settled row
    /// until its checks leave the list (quick 261118-v6l).
    ///
    /// * **In memory only**: the app writes nothing to a project. It survives
    ///   refreshes, screen switches and the inbox's `i` reset (which is why it is
    ///   not in `inbox_view`), and is gone after a restart. It is not on
    ///   `ProjectState` either, whose `PartialEq` drives `Updated:`.
    /// * Alias-keyed: `App::prune_driver_maps` drops the entries of an
    ///   unregistered alias.
    /// * Written by `owner_settle::launch_and_track` (Yes) and by the App's refresh
    ///   (`ProjectStateLoaded`) and tick; read by the inbox and the Owner block.
    pub settle_pending: settle_pending::PendingSettles,
    /// Per-alias running-agents view, from the agents scan (AGENT-05, D-C01).
    ///
    /// * A **sibling map**, shaped like `driver_output` above, for the same
    ///   reason: it must not live on `ProjectState`. That type derives
    ///   `PartialEq` and `app.rs` uses the derived equality to suppress the
    ///   "Updated: {alias}" status message; agent state moves on every scan, so
    ///   a field there would flood the status bar for as long as a wave runs
    ///   (ARCHITECTURE AP1).
    /// * It holds ids, counts, strings and times — **never a file handle, a
    ///   child process or a join handle** (D-20).
    /// * It is **replaced wholesale** by every scan, and every scan covers the
    ///   registered projects and nothing else (the `AgentsScanned` handler also
    ///   drops any alias the registry does not hold). That replacement is its
    ///   prune: an unregistered project's entry cannot outlive the next scan,
    ///   so this map cannot reintroduce the Phase 16 leak and needs no entry in
    ///   `App::prune_driver_maps`.
    /// * A project with no agent rows and no worktree-less agents has **no
    ///   entry**, which is what keeps its dashboard row byte-identical to one
    ///   the scan never saw (D-C14).
    /// * Derived in the handler, never at render time: the render reads
    ///   [`AgentView::summary_forms`](crate::agents::waves::AgentView::summary_forms)
    ///   and the view's fields only.
    pub agent_views: HashMap<String, crate::agents::waves::AgentView>,
    /// Whether an agents scan is running in the background (RESEARCH
    /// Pitfall 6).
    ///
    /// Set on the `Action::Tick` path **with** the start of its thread, and
    /// cleared — first thing, unconditionally — by the `AgentsScanned`
    /// handler. While it is set no second scan is spawned, so a slow scan (a
    /// cold page cache, a fleet of worktrees) can never stack up behind
    /// itself. The blocking closure always sends a result, an empty one after
    /// a panic, so the flag cannot stick.
    pub agents_scan_in_flight: bool,
    /// How the dashboard orders its rows (D-25, OBS-07).
    ///
    /// [`SortMode::Alphabetical`] is the default and that is load-bearing — see
    /// the type's own doc.
    pub sort_mode: SortMode,
    pub watcher: Option<FileWatcher>,
    pub last_refresh: HashMap<String, std::time::Instant>,
    /// The project loader and what is still loading (quick 261222-ih3). Read
    /// through [`AppContext::load_phase`]; the per-alias entries go with the
    /// project in [`AppContext::forget_project`] and `App::prune_driver_maps`.
    pub loads: crate::loader::Loads,
    pub detail_scroll_offset: u16,
    pub suggestion_index: usize,
    pub input_buffer: String,
    pub needs_redraw: bool,
    pub active_sessions: Vec<crate::session_detector::ClaudeSession>,
    /// Where each session lives in a terminal multiplexer: PID-keyed, written
    /// only by the `SessionLocationsResolved` handler, read by the Sessions tab,
    /// never resolved at render time.
    pub session_locations: crate::multiplexer::SessionLocationCache,
    /// Parsed milestone archives, keyed alias first, milestone second — see
    /// [`crate::archive::ArchiveCache`] for why that is a type.
    pub archive_cache: crate::archive::ArchiveCache,
    /// Whether the experimental surfaces — today, every driver surface plus the
    /// Backlog tab's one-off `t` — exist
    /// at all in this TUI session (quick task 260917-fko, D1/D2).
    ///
    /// **Resolved exactly once, at startup**, in `App::from_config` from
    /// [`crate::experimental::experimental_features_enabled`], and read from
    /// here by every gate point thereafter. One field rather than a call at
    /// each site, because two sites re-reading the environment could disagree
    /// mid-session and leave a tab that cannot be navigated to or a key that
    /// acts on a surface the user cannot see (threat T-fko-02).
    ///
    /// `false` is the default and that is load-bearing: the driver spawns a
    /// real agent against a real repository, and a user who never asked for
    /// that must not be able to discover it by pressing a key. It is a
    /// **discovery** gate, not an authorisation boundary — `driver_opt_in` is
    /// untouched by it (D4) and gates no launch; it only shapes the push policy.
    pub experimental: bool,
    /// The work handed off the UI thread ([`crate::background`]).
    pub background: crate::background::Background,
}

/// How the dashboard orders its rows (D-25, OBS-07).
///
/// **Alphabetical is the default and keeping it so is load-bearing.** A
/// dashboard whose row order changes under the cursor while a run progresses is
/// a usability regression a demo will not catch: the user looks away, a run
/// finishes, the ranking shifts, and the next keystroke acts on a different
/// project than the one that was under the cursor. The attention-first mode is
/// opt-in, is announced in the summary row while it is active, and pins the
/// selection to the **alias** rather than the index for exactly that reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    /// Case-insensitive alphabetical. Unchanged from v1.0.
    #[default]
    Alphabetical,
    /// Stable sort by [`attention_rank`], alphabetical within each rank.
    AttentionFirst,
}

/// Whether a project is waiting on a human (D-14, OBS-02, OBS-07).
///
/// **A predicate over evidence that exists today, not a fabricated state.** The
/// sources, each of which something already writes:
///
/// * `state.paused` — a non-empty HANDOFF, the existing v1.4 signal that is
///   already badged elsewhere. A stale HANDOFF is not `paused` (the parser
///   decides, quick 260926-16t), so it does not summon anyone.
/// * `state.external_job_waiting` — an external job the project is blocked on.
/// * `parked`, a launcher run stopped for a human.
///
/// The finished-run-outcome source (a legacy `drive` run that ended
/// `PermissionDenied`, `Failed`, `Stalled` or `TimedOut`) went with the legacy
/// run reader in Phase 31: nothing in the TUI can observe such a run any more.
/// Launcher crashes and parked runs reach the dashboard through the launcher
/// marker ([`AppContext::needs_attention_for`]), not through this predicate.
///
/// The paused and external-job sources are read for the project's root AND for
/// each of its workstreams: a workstream is its own planning directory with its
/// own HANDOFF and `async-jobs/`, so a human-waiting workstream must raise the
/// project's badge, rank and `/h` membership. Launcher markers are keyed by
/// alias with no workstream identity and stay project-level.
///
/// Pure, and that is what makes it testable at all.
pub fn needs_human(state: &ProjectState, parked: bool) -> bool {
    parked || state_has_attention_evidence(state)
}

/// Whether the project's root, or any of its workstreams, is paused (a live,
/// non-stale HANDOFF) or waiting on an external job. Typed flags only; no text.
pub(crate) fn state_has_attention_evidence(state: &ProjectState) -> bool {
    state.paused
        || state.external_job_waiting
        || state
            .workstreams
            .iter()
            .any(|ws| ws.state.paused || ws.state.external_job_waiting)
}

/// Where a project sorts under [`SortMode::AttentionFirst`]: lower is sooner.
///
/// Four ranks and no more, because the sort is stable and alphabetical order is
/// preserved within each: rank 0 is a project waiting on a human, rank 1 is one
/// with owner work (decide, test or fix in the current milestone, 36 D-13),
/// rank 2 is one being driven right now, and rank 3 is everything else.
/// Driven-and-live ranks **below** needs-a-human deliberately — a live run needs
/// nothing from the user, while a parked one does. Owner work ranks above a
/// driven run because it is the user's own to-do list. The owner rank needs no
/// experimental flag; the driven rank keeps its gate in `attention_rank_for`.
///
/// Pure, so the ordering is testable without a dashboard.
pub fn attention_rank(needs_human: bool, has_owner_work: bool, driven_and_live: bool) -> u8 {
    if needs_human {
        0
    } else if has_owner_work {
        1
    } else if driven_and_live {
        2
    } else {
        3
    }
}

impl AppContext {
    /// The active sessions that run in the folder of project `alias`, in detection order.
    pub(crate) fn sessions_of(&self, alias: &str) -> Vec<&crate::session_detector::ClaudeSession> {
        let Some(project) = self.config.projects.get(alias) else {
            return Vec::new();
        };
        self.active_sessions
            .iter()
            .filter(|session| session.working_dir == project.path)
            .collect()
    }

    /// The same context with [`AppContext::experimental`] set to `on`.
    ///
    /// Every test fixture in the tree builds its context with the flag ON, so
    /// the roughly thirty driver tests written before quick task 260917-fko
    /// keep asserting exactly what they always asserted. The flag-off tests
    /// flip this one field rather than growing a second full-field `AppContext`
    /// literal beside each fixture.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_experimental(mut self, on: bool) -> Self {
        self.experimental = on;
        self
    }

    /// Re-read `alias`'s Archive tab from disk **in place** after a change
    /// under its `.planning/`.
    ///
    /// The milestone list is re-discovered if the tab has listed it, and every
    /// milestone archive already loaded for the alias is re-loaded. Neither
    /// sets `archive_loading`: the current listing stays on screen until the
    /// new one lands through the same `ArchiveMilestonesDiscovered` /
    /// `ArchiveLoaded` handlers the first load uses, which replace it whole.
    ///
    /// Not gated on the changed path naming `milestones/`. The watcher sends
    /// one `Planning` event per project per debounce batch carrying the FIRST
    /// path in the batch, so a complete-milestone write sharing a batch with a
    /// `STATE.md` write would arrive named `STATE.md`. The cost is bounded by
    /// what the user has opened: an alias whose Archive tab was never visited
    /// schedules nothing.
    ///
    /// A missing channel returns silently rather than through
    /// `error_message`: this runs on watcher events the user did not ask for,
    /// and the view it would refresh is still correct as of its last load.
    pub fn schedule_archive_refresh(&self, alias: &str, project_path: &std::path::Path) {
        let Some(tx) = &self.event_tx else {
            return;
        };
        let rediscover = self
            .view_cache
            .get(alias)
            .is_some_and(|cache| cache.archive_listed);
        let loaded = self.archive_cache.loaded_milestones(alias);
        if !rediscover && loaded.is_empty() {
            return;
        }

        let tx = tx.clone();
        let alias = alias.to_string();
        // The project's `.planning/`: discovery spans the root's archives and
        // each workstream's milestones, and a loaded key (a bare version,
        // `<ws>/` or `<ws>/<version>`) is resolved by
        // `archive::parse_milestone_key` rather than as a path segment.
        let root = project_path.to_path_buf();
        let planning_dir = root.join(".planning");
        let _ = spawn_detached("archive", move || {
            if rediscover {
                let milestones = crate::archive::discover_all_milestones(&planning_dir);
                let release_maps = crate::archive::release_map_badges(&planning_dir, &milestones);
                let _ = tx.send(Action::ArchiveMilestonesDiscovered {
                    alias: alias.clone(),
                    root: root.clone(),
                    milestones,
                    release_maps,
                });
            }
            for milestone in loaded {
                let data = crate::archive::load_milestone_by_key(&planning_dir, &milestone);
                let _ = tx.send(Action::ArchiveLoaded {
                    alias: alias.clone(),
                    root: root.clone(),
                    milestone,
                    data,
                });
            }
        });
    }

    /// Read `alias`'s Backlog again after a change under its `.planning/`, if its tab has
    /// been opened. The present list stays on screen until the new one is there.
    pub fn schedule_backlog_refresh(&mut self, alias: &str) {
        file_views::reload_backlog(self, alias);
    }

    /// Ask git, off the UI thread, whether `.planning` is ignored in
    /// `project_root`, and deliver the answer as
    /// [`Action::PlanningGitignoreProbed`] (quick task 261201-89j).
    ///
    /// The probe is [`crate::state_reader::git_ops::planning_dir_gitignored`]
    /// under its budget; a missing channel (tests) returns silently, so the
    /// cache keeps `None` and the Project view shows no rung.
    pub fn schedule_planning_gitignore_probe(&self, alias: &str, project_root: &std::path::Path) {
        let Some(tx) = &self.event_tx else {
            return;
        };
        let tx = tx.clone();
        let alias = alias.to_string();
        let root = project_root.to_path_buf();
        let _ = spawn_detached("gitignore", move || {
            let ignored = crate::state_reader::git_ops::planning_dir_gitignored(&root);
            let _ = tx.send(Action::PlanningGitignoreProbed { alias, ignored });
        });
    }

    /// Get sorted project aliases for consistent ordering in the table.
    ///
    /// Alphabetical order is computed first in **both** modes, which is what
    /// makes [`SortMode::AttentionFirst`] stable: `sort_by_key` is a stable
    /// sort, so projects of equal rank keep the case-insensitive alphabetical
    /// order established here.
    ///
    /// `sort_by_key` rather than `sort_by` is not stylistic — commit 1984a6c
    /// changed it for clippy 1.97's `unnecessary_sort_by`, and the lint returns
    /// if that is undone.
    pub fn sorted_aliases(&self) -> Vec<String> {
        let mut aliases: Vec<String> = self.config.projects.keys().cloned().collect();
        aliases.sort_by_key(|a| a.to_lowercase());
        // While the startup batch loads, ranking on what happens to have arrived would
        // move rows under the cursor with every result (quick 261222-ih3, D-04): it
        // is done once, when the last rank is known.
        if self.sort_mode == SortMode::AttentionFirst && self.loads.unranked.is_empty() {
            aliases.sort_by_key(|a| self.attention_rank_for(a));
        }
        aliases
    }

    /// Whether `alias` is waiting on a human, from the state this context holds.
    ///
    /// The `parked` argument is `false` because nothing parks
    /// a legacy journal run on this path: a parked launcher run reaches the
    /// dashboard through the launcher marker ([`needs_attention_for`](Self::needs_attention_for)),
    /// not through here.
    pub fn needs_human_for(&self, alias: &str) -> bool {
        self.project_states
            .get(alias)
            .is_some_and(|state| needs_human(state, false))
    }

    /// Whether `alias` needs attention: the shipped needs-a-human predicate **or** a
    /// launcher-run marker in {crashed, parked, stale} (30-03, OBS-07, D-12).
    ///
    /// This is what the `h` filter and the `AttentionFirst` rank 0 read. `unknown` does
    /// not count (a failed lock probe is not a call for a human), and neither does a
    /// healthy `driven` run. The launcher half is gated on the experimental flag like
    /// every other driver surface, and on the marker having landed at all: before the
    /// first scan nothing is guessed. The badge's rank-4 input stays
    /// [`needs_human_for`](Self::needs_human_for) alone, so a stale project shows `⬖`
    /// and still sorts first.
    pub fn needs_attention_for(&self, alias: &str) -> bool {
        self.needs_human_for(alias)
            || (self.experimental
                && self
                    .view_cache
                    .get(alias)
                    .and_then(|cache| cache.launcher_marker)
                    .is_some_and(|marker| marker.needs_attention()))
    }

    /// Recompute `alias`'s marker from its cached launcher rows (30-03, D-13): what the
    /// refresh handlers call while the Driver tab is open, so the dashboard behind it
    /// agrees with the tab without a second listing. A no-op with the flag off. Returns
    /// whether the marker changed.
    pub fn refresh_launcher_marker_from_cache(&mut self, alias: &str) -> bool {
        if !self.experimental {
            return false;
        }
        let Some(cache) = self.view_cache.get_mut(alias) else {
            return false;
        };
        let marker =
            driver_run::launcher_marker(&cache.launcher_runs, std::time::SystemTime::now());
        if cache.launcher_marker == Some(marker) {
            return false;
        }
        cache.launcher_marker = Some(marker);
        true
    }

    /// Replace every registered project's launcher marker from one scan (30-03, D-13).
    ///
    /// Authoritative, so a registered alias absent from `markers` gets `None` (and an
    /// alias with no cache entry yet is not given one to hold a `None`). Returns whether
    /// any marker changed, so the caller recomputes the filtered rows and redraws only
    /// then: a scan lands every ~5 s for the life of the process.
    pub fn apply_launcher_markers(
        &mut self,
        markers: &HashMap<String, driver_run::LauncherMarker>,
    ) -> bool {
        let mut changed = false;
        for alias in self.config.projects.keys() {
            let marker = markers.get(alias).copied();
            if marker.is_none() && !self.view_cache.contains_key(alias) {
                continue;
            }
            let cache = self.view_cache.entry(alias.clone()).or_default();
            if cache.launcher_marker != marker {
                cache.launcher_marker = marker;
                changed = true;
            }
        }
        changed
    }

    /// Schedule the off-thread listing of `alias`'s launcher runs (30-01, D-13, D-25).
    ///
    /// The listing, every `DIRECTION.md` read inside it and every run-lock probe are
    /// blocking file work, so they run on a background thread and come back as
    /// [`crate::action::Action::LauncherRunsRefreshed`]; no render function and no
    /// key handler on the Driver tab opens a file. This is the **single producer** of
    /// launcher rows. Its callers are the Driver tab's `switch_to_tab` arm, a
    /// `ChangeKind::DriverRun` watcher event for the open tab, and the slow-tick
    /// rescan, which is what turns a lock released by `SIGKILL` into `crashed`
    /// without any file event.
    ///
    /// Its thread holds `ProjectViewCache::launcher_listing` until it ends. Only the slow
    /// tick skips a listing for that mark: the other callers list because something has just
    /// changed, and one that already runs may have read the old state.
    ///
    /// With no event channel it refuses visibly (S4), like its sibling.
    pub fn schedule_launcher_refresh(&mut self, alias: &str, project_path: &std::path::Path) {
        let Some(tx) = &self.event_tx else {
            self.error_message = Some(format!(
                "Could not list the driver runs for '{alias}': no event channel."
            ));
            self.needs_redraw = true;
            return;
        };
        let tx = tx.clone();
        let project = project_path.to_path_buf();
        let (pinned_id, old_index) = self.view_cache.get(alias).map_or((None, 0), |cache| {
            (cache.launcher_selected_id.clone(), cache.launcher_selected)
        });
        // The LOG tail's place, copied now: the task decides below which run it is
        // for, and reads from here only if that is the run the tail belongs to.
        let (tail_run, tail_cursor, tail_ident) = self
            .view_cache
            .get(alias)
            .map(|cache| {
                let tail = &cache.launcher_log;
                (tail.run_id.clone(), tail.cursor, tail.ident)
            })
            .unwrap_or_default();
        // Quick 261103-f5y: whether a one-off is cached, so a project with none (the
        // common case) is sent no `OneoffStatusRefreshed` at all.
        let had_oneoff = self
            .view_cache
            .get(alias)
            .is_some_and(|cache| !cache.oneoff_runs.is_empty());
        let alias = alias.to_string();
        // Listings that run at once share the mark.
        let mark = &mut self
            .view_cache
            .entry(alias.clone())
            .or_default()
            .launcher_listing;
        let listing = mark.upgrade().unwrap_or_default();
        *mark = std::sync::Arc::downgrade(&listing);
        let _ = spawn_detached("runs", move || {
            // Named, so that the thread owns it: `let _` would not capture it.
            let _running = listing;
            let launcher_runs = crate::state_reader::driver_frontmatter::list_driver_runs(
                &project,
                LAUNCHER_RUNS_LISTED,
            );
            // The run the app will select once this listing lands (the same rule),
            // read once more for its items: the list's own read did not keep the body.
            let selected =
                driver_run::pinned_index(&launcher_runs, pinned_id.as_deref(), old_index);
            let selected = launcher_runs
                .get(selected)
                .map(|(run_id, _)| run_id.as_str());
            let dir = |run_id: &str| {
                project
                    .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
                    .join(run_id)
            };
            let detail = selected.and_then(|run_id| {
                driver_run::load_run_detail(&dir(run_id), run_id)
                    .ok()
                    .map(Box::new)
            });
            let log = selected.map(|run_id| {
                let (cursor, ident) =
                    driver_run::log_place(&tail_run, tail_cursor, tail_ident, run_id);
                Box::new(driver_run::read_log_delta(
                    &dir(run_id),
                    run_id,
                    cursor,
                    ident,
                ))
            });
            let _ = tx.send(crate::action::Action::LauncherRunsRefreshed {
                alias: alias.clone(),
                launcher_runs,
                detail,
                log,
            });
            // Quick 261103-f5y: the one-offs ride the same slow-tick rescan (quick
            // 261103-hx7: the newest runs, not only the latest).
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let runs = crate::oneoff::store::read_runs(
                &project,
                Some(crate::oneoff::store::ONEOFF_RUNS_LISTED),
            );
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let runs: Vec<crate::oneoff::store::OneoffView> = Vec::new();
            if !runs.is_empty() || had_oneoff {
                let _ = tx.send(crate::action::Action::OneoffStatusRefreshed { alias, runs });
            }
        });
    }

    /// Schedule the re-read of **one** launcher run (30-02, D-24, D-25): its
    /// `DIRECTION.md` (one read, the lock probe) on a background thread, answered by
    /// [`crate::action::Action::LauncherRunRefreshed`].
    ///
    /// For a `DriverRun` watcher event that names the selected run, so a heartbeat
    /// rate stream of events costs one small read each rather than a re-listing of
    /// twenty runs. `run_id` may come from a watcher path, so it is checked to be one
    /// plain path component before it is joined onto the drivers directory.
    pub fn schedule_selected_run_refresh(
        &mut self,
        alias: &str,
        project_path: &std::path::Path,
        run_id: &str,
    ) {
        if !crate::state_reader::driver_frontmatter::is_plain_run_id(run_id) {
            return;
        }
        let Some(tx) = &self.event_tx else {
            self.error_message = Some(format!(
                "Could not read the driver run for '{alias}': no event channel."
            ));
            self.needs_redraw = true;
            return;
        };
        let tx = tx.clone();
        let dir = project_path
            .join(crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL)
            .join(run_id);
        let (cursor, ident) = self
            .view_cache
            .get(alias)
            .map_or((Default::default(), None), |cache| {
                driver_run::log_cursor_for(cache, run_id)
            });
        let alias = alias.to_string();
        let run_id = run_id.to_string();
        let _ = spawn_detached("run", move || {
            let detail = driver_run::load_run_detail(&dir, &run_id).map(Box::new);
            let log = Some(Box::new(driver_run::read_log_delta(
                &dir, &run_id, cursor, ident,
            )));
            let _ = tx.send(crate::action::Action::LauncherRunRefreshed {
                alias,
                run_id,
                detail,
                log,
            });
        });
    }

    /// Schedule the one-project launcher-marker scan (30-03, D-13): `list_driver_runs`
    /// for `project_path` reduced by [`driver_run::launcher_marker`], on a background thread,
    /// answered by [`crate::action::Action::LauncherMarkerScanned`].
    ///
    /// For a `DriverRun` watcher event on a project whose Driver tab is not on top, so a
    /// run that parks or ends while the user is elsewhere changes the dashboard badge at
    /// once instead of at the next slow tick. A no-op with the experimental flag off (no
    /// launcher surface exists then) and with no event channel, silently: it runs on
    /// watcher events the user did not ask for, and the badge is still right as of the
    /// last 20-tick scan.
    pub fn schedule_launcher_marker(&self, alias: &str, project_path: &std::path::Path) {
        if !self.experimental {
            return;
        }
        let Some(tx) = &self.event_tx else {
            return;
        };
        let tx = tx.clone();
        let alias = alias.to_string();
        let project = project_path.to_path_buf();
        let _ = spawn_detached("marker", move || {
            let entries = crate::state_reader::driver_frontmatter::list_driver_runs(
                &project,
                LAUNCHER_RUNS_LISTED,
            );
            let marker = driver_run::launcher_marker(&entries, std::time::SystemTime::now());
            let _ = tx.send(crate::action::Action::LauncherMarkerScanned { alias, marker });
        });
    }

    /// Run gsd-core's acknowledge writer for `req` on a blocking task (37 D-15,
    /// D-16) and answer with [`crate::action::Action::OwnerAcknowledged`].
    ///
    /// `run` is [`owner_actions::run_ack`], or a stand-in, so a test never starts a real
    /// child.
    ///
    /// Refuses visibly without an event channel (the result could not be reported),
    /// refuses a second run for the same `(alias, project-relative file)`, then marks the file busy,
    /// sets `Acknowledging {file} via gsd-core...` and runs `run` on
    /// `spawn_blocking`. The task always answers, even when the runner panics, so
    /// the busy entry cannot stick.
    pub(crate) fn start_owner_acknowledge_with<F>(&mut self, req: owner_actions::AckRequest, run: F)
    where
        F: FnOnce(&owner_actions::AckRequest) -> String + Send + 'static,
    {
        let file = req.target.name().to_owned();
        // Busy is keyed by the project-relative path: two workstreams or a
        // current and an archived milestone share a basename (IN-01).
        let busy_key = req.target.rel_file.clone();
        let Some(tx) = self.event_tx.clone() else {
            self.status_message = Some((
                format!("Cannot acknowledge {file}: this session has no event channel"),
                std::time::Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        };
        if !self
            .owner_ack_busy
            .insert((req.alias.clone(), busy_key.clone()))
        {
            self.status_message = Some((
                format!("Already acknowledging {file}"),
                std::time::Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        self.status_message = Some((
            format!("Acknowledging {file} via gsd-core..."),
            std::time::Instant::now(),
        ));
        self.needs_redraw = true;
        let alias = req.alias.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&req)))
                .unwrap_or_else(|_| {
                    "Acknowledge failed: the runner stopped unexpectedly".to_owned()
                });
            let _ = tx.send(crate::action::Action::OwnerAcknowledged {
                alias,
                file: busy_key,
                outcome,
            });
        });
    }

    /// Copy `text` (`lines` lines) with the native clipboard `tool` on a blocking
    /// task (37-07, D-09) and answer with [`crate::action::Action::ClipboardCopied`].
    // The unit tests go through the `owner_actions` seam instead of this wrapper.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn start_copy(&mut self, tool: crate::clipboard::Tool, text: String, lines: usize) {
        self.start_copy_with(tool, text, lines, |tool, text| {
            crate::clipboard::copy_with_tool(tool, text, std::time::Duration::from_secs(2))
        });
    }

    /// [`Self::start_copy`] with the runner injected, so no test starts a real
    /// clipboard tool.
    ///
    /// Refuses visibly without an event channel (the result could not be
    /// reported). It claims nothing before the tool answered: the status line
    /// says `Copied ...` only from the answer. The task always answers, even when
    /// the runner panics.
    pub(crate) fn start_copy_with<F>(
        &mut self,
        tool: crate::clipboard::Tool,
        text: String,
        lines: usize,
        run: F,
    ) where
        F: FnOnce(crate::clipboard::Tool, &str) -> Result<(), String> + Send + 'static,
    {
        let Some(tx) = self.event_tx.clone() else {
            self.status_message = Some((
                "Copy failed: this session has no event channel".to_owned(),
                std::time::Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        };
        if std::mem::replace(&mut self.owner_copy_busy, true) {
            self.status_message = Some((
                "Already copying; wait for it to finish".to_owned(),
                std::time::Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        tokio::task::spawn_blocking(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(tool, &text)))
                    .unwrap_or_else(|_| Err("stopped unexpectedly".to_owned()));
            let outcome = match result {
                Ok(()) => format!(
                    "Copied {} via {}",
                    owner_actions::line_count(lines),
                    tool.name()
                ),
                Err(why) => format!("Copy failed: {} {why}", tool.name()),
            };
            let _ = tx.send(crate::action::Action::ClipboardCopied { outcome });
        });
    }

    /// Re-read the selected launcher run when the cache holds no detail **for it**
    /// (30-02): after the highlight moved onto a run, or back from the legacy rows.
    /// A no-op when the selection is not a launcher run or its detail is present.
    pub fn refresh_selected_run_if_missing(&mut self, alias: &str) {
        let Some(cache) = self.view_cache.get(alias) else {
            return;
        };
        let driver_run::Selection::Launcher(index) = driver_run::selection(Some(cache)) else {
            return;
        };
        let run_id = cache.launcher_runs[index].0.clone();
        if driver_run::detail_for(Some(cache), &run_id).is_some() {
            return;
        }
        let Some(path) = self.config.projects.get(alias).map(|p| p.path.clone()) else {
            return;
        };
        self.schedule_selected_run_refresh(alias, &path, &run_id);
    }

    /// Have the loader compute one project's owner digest and send it back as
    /// [`Action::OwnerDigestLoaded`] (36 D-03, the first fill).
    ///
    /// Digest-only: it clones the state already parsed for `alias` and never calls
    /// `parse_project_state`, so `reparse_dispatches` and the OBS-06 guarantee keep
    /// their meaning. Like `App::schedule_reparse` it runs on the loader pool
    /// ([`crate::loader`]). Silent without an event channel or a stored state. A
    /// reader panic is answered with [`Action::OwnerDigestFailed`]: the row keeps no
    /// digest, which reads as unreadable, never as clean and never as loading
    /// forever (D-09, WR-04, 37-04).
    pub(crate) fn schedule_owner_digest(&mut self, alias: &str, project_path: &std::path::Path) {
        let Some(state) = self.project_states.get(alias).cloned() else {
            return;
        };
        // A gone folder or a missing `.planning/` has no owner state to read; the
        // handler would refuse the empty digest anyway (WR-01).
        if state.presence != crate::state_reader::ProjectPresence::Present {
            return;
        }
        let stale_days = self.config.preferences.owner_stale_days();
        if let Some(loader) = self.loader() {
            loader.submit(|queue| queue.request_digest(alias, project_path, stale_days, state));
        }
    }

    /// Run the owner reader `read` for `alias` behind `catch_unwind` (WR-04).
    ///
    /// The reader parses project-authored files, the same class of input the
    /// agents scan and the session-location task already guard this way. Inside a
    /// re-parse a panic would otherwise end the job before its send and
    /// lose the freshly parsed `ProjectState` with it. `None` means the reader
    /// panicked; the panic is logged.
    pub(crate) fn guarded_owner_digest(
        alias: &str,
        read: impl FnOnce() -> crate::state_reader::owner_items::OwnerDigest,
    ) -> Option<crate::state_reader::owner_items::OwnerDigest> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
            Ok(digest) => Some(digest),
            Err(_) => {
                tracing::error!(alias, "the owner reader panicked; no owner digest");
                None
            }
        }
    }

    /// This alias's [`attention_rank`], from the state this context holds.
    ///
    /// **`driven_and_live` is gated here as well as in `row_badge`, and the
    /// duplication is deliberate** (260917-fko). Rank 1 is derived from the
    /// launcher marker on this path, not from the badge, so gating only the badge
    /// would have left the attention-first sort floating driven projects to the
    /// top of the dashboard — an ordering that discloses "something is driving
    /// this repo" just as plainly as the badge it was supposed to replace, and
    /// does so without painting a single glyph the flag-off tests could look for.
    ///
    /// The marker scan keeps running with the flag off only as an empty map; it
    /// is the surfaces that display its result that are gated, and a sort order
    /// is such a surface.
    fn attention_rank_for(&self, alias: &str) -> u8 {
        let driven_and_live = self.experimental
            && self
                .view_cache
                .get(alias)
                .and_then(|cache| cache.launcher_marker)
                .is_some_and(|marker| marker.class == Some(driver_run::MarkerClass::Driven));
        let has_owner_work = self
            .owner_digest(alias)
            .map(owner::owner_numbers)
            .is_some_and(|n| owner::has_owner_work(&n));
        attention_rank(
            self.needs_attention_for(alias),
            has_owner_work,
            driven_and_live,
        )
    }

    /// Whether `alias`'s last parsed state says its folder or its `.planning/` is
    /// gone. No state yet is not "unavailable": it is still loading.
    pub(crate) fn owner_state_unavailable(&self, alias: &str) -> bool {
        self.project_states
            .get(alias)
            .is_some_and(|state| state.presence != crate::state_reader::ProjectPresence::Present)
    }

    /// Whether a digest for `alias` may be stored (WR-01): the alias is registered
    /// and its folder and `.planning/` are not known to be gone.
    ///
    /// For a missing folder or a project without `.planning/` the reader finds
    /// nothing and returns an empty digest, which every owner surface would read as
    /// "nothing waits on you". Absent data must not read as clean (D-09), so such a
    /// project holds no digest: its `You` cell stays empty, it has no owner rank,
    /// `/y` never matches it, and the summary leaves it out.
    pub(crate) fn owner_digest_storable(&self, alias: &str) -> bool {
        self.config.projects.contains_key(alias) && !self.owner_state_unavailable(alias)
    }

    /// `alias`'s owner digest as every owner surface reads it (cell, summary, rank,
    /// `/y`, Owner block): `None` while it loads, and `None` for a project whose
    /// folder or `.planning/` is gone even if an older digest is still in the map
    /// (WR-01). The store refuses such digests too; this is the read-side half, so a
    /// state written by another path cannot leave a clean-looking digest showing.
    pub(crate) fn owner_digest(
        &self,
        alias: &str,
    ) -> Option<&crate::state_reader::owner_items::OwnerDigest> {
        if self.owner_state_unavailable(alias) {
            return None;
        }
        self.owner_digests.get(alias)
    }

    /// The visible rows the `You:` summary sums (D-11), each with its digest or
    /// `None` while one is loading. A row whose folder or `.planning/` is gone, or
    /// whose first load failed, has no owner state and is left out rather than
    /// counted as loading forever or as a clean project (WR-01).
    pub(crate) fn summary_owner_rows(
        &self,
    ) -> impl Iterator<Item = Option<&crate::state_reader::owner_items::OwnerDigest>> {
        self.filtered_aliases
            .iter()
            .filter(|alias| {
                !self.owner_state_unavailable(alias)
                    && self.load_phase(alias) != crate::loader::LoadPhase::Failed
            })
            .map(|alias| self.owner_digests.get(alias))
    }

    /// Whether `alias` passes the `/y [lane]` filter (D-14): no digest never
    /// matches; no lane means any owner work; a lane means its count is above 0.
    pub(crate) fn owner_work_matches(&self, alias: &str, lane: Option<owner::OwnerLane>) -> bool {
        let Some(digest) = self.owner_digest(alias) else {
            return false;
        };
        let numbers = owner::owner_numbers(digest);
        match lane {
            None => owner::has_owner_work(&numbers),
            Some(lane) => owner::lane_count(&numbers, lane) > 0,
        }
    }

    /// Get the alias of the currently selected project, if any.
    pub fn selected_alias(&self) -> Option<String> {
        self.table_state
            .selected()
            .and_then(|i| self.filtered_aliases.get(i).cloned())
    }

    /// Re-derive [`table_state`](AppContext::table_state) from the alias that
    /// was selected before the row set changed.
    ///
    /// **Pinned to the alias, never to the index.** Under
    /// [`SortMode::AttentionFirst`] a run finishing re-ranks its project, and an
    /// index-preserving selection would move the row out from under the cursor
    /// — so the next keystroke would act on a project the user never chose.
    /// When the previously selected alias is gone the index is clamped into
    /// range rather than left dangling, and an empty list selects nothing.
    fn pin_selection_to_alias(&mut self, previous: Option<String>) {
        if self.filtered_aliases.is_empty() {
            self.table_state.select(None);
            return;
        }
        let last = self.filtered_aliases.len() - 1;
        let index = previous
            .and_then(|alias| self.filtered_aliases.iter().position(|a| *a == alias))
            .unwrap_or_else(|| self.table_state.selected().unwrap_or(0).min(last));
        self.table_state.select(Some(index));
    }

    /// Start tracking a project that just entered the registry: watch its
    /// `.planning/` directory, then have the loader read it. Its answer brings the state
    /// and schedules the owner digest. No I/O here.
    ///
    /// The order matters: the watcher reports every change from the request on, so one
    /// made while the loader reads is not missed.
    pub(crate) fn track_project(&mut self, alias: &str, path: &std::path::Path) {
        let planning_dir = path.join(".planning");
        if let Some(ref mut watcher) = self.watcher {
            if let Err(e) = watcher.watch(&planning_dir) {
                tracing::warn!(
                    alias = %alias,
                    path = %planning_dir.display(),
                    error = %e,
                    "registry: watcher.watch failed",
                );
            }
        }

        self.request_first_load(alias, path);
    }

    /// Stop tracking a project that left the registry: unwatch its `.planning/`
    /// directory and drop every per-alias map entry.
    pub(crate) fn forget_project(&mut self, alias: &str, path: &std::path::Path) {
        // Unwatch the project's .planning/ directory
        if let Some(ref mut watcher) = self.watcher {
            let planning_dir = path.join(".planning");
            let _ = watcher.unwatch(&planning_dir);
        }

        self.loads.forget(alias);
        self.project_states.remove(alias);
        self.detail_sub_view_per_project.remove(alias);
        self.last_refresh.remove(alias);
        self.change_tracker.forget(alias);
        self.settle_pending.forget(alias);
        // The tabs load most of what they show only when they have nothing yet.
        self.view_cache.remove(alias);
        self.archive_cache.retain_aliases(|other| other != alias);
        // The handler refuses a first fill for an alias that already holds a digest.
        self.owner_digests.remove(alias);
        self.owner_digest_failed.remove(alias);

        // `App::prune_driver_maps` is the backstop for a removal that does not come
        // through here. It never fires for an alias that got another path, because that
        // one is still registered, so for it only this function forgets.
    }

    /// Make `fresh` the registry the TUI works with and bring the per-project
    /// state in line with it.
    ///
    /// The one way the TUI's registry changes after startup is by adopting a
    /// config that was read from or written to disk (quick 261125-kfc): an alias
    /// new to the TUI gets a `.planning/` watch and is loaded; an alias that vanished
    /// (or now points elsewhere) loses both. Entries whose other fields changed (a
    /// driver opt-in) are simply replaced.
    ///
    /// No I/O: a new project reads as loading until the loader has answered.
    pub fn adopt_config(&mut self, fresh: Config) {
        let old = std::mem::replace(&mut self.config, fresh);

        let vanished: Vec<(String, std::path::PathBuf)> = old
            .projects
            .iter()
            .filter(|(alias, entry)| {
                self.config
                    .projects
                    .get(*alias)
                    .is_none_or(|now| now.path != entry.path)
            })
            .map(|(alias, entry)| (alias.clone(), entry.path.clone()))
            .collect();
        let added: Vec<(String, std::path::PathBuf)> = self
            .config
            .projects
            .iter()
            .filter(|(alias, entry)| {
                old.projects
                    .get(*alias)
                    .is_none_or(|before| before.path != entry.path)
            })
            .map(|(alias, entry)| (alias.clone(), entry.path.clone()))
            .collect();

        for (alias, path) in &vanished {
            self.forget_project(alias, path);
        }
        for (alias, path) in &added {
            self.track_project(alias, path);
        }

        if !vanished.is_empty() || !added.is_empty() {
            self.recompute_filtered_aliases();
            if self.filtered_aliases.is_empty() {
                self.table_state.select(None);
            } else {
                let selected = self
                    .table_state
                    .selected()
                    .unwrap_or(0)
                    .min(self.filtered_aliases.len() - 1);
                self.table_state.select(Some(selected));
            }
        }
        self.needs_redraw = true;
    }

    /// The status and phase texts of `alias`'s dashboard row: from the full state,
    /// else from the early summary, else what the row says while it has neither.
    /// Raw third-party text: the row escapes it, the filter matches it.
    pub(crate) fn row_texts(&self, alias: &str) -> RowTexts {
        use crate::loader::LoadPhase;
        if let Some(state) = self.project_states.get(alias) {
            return RowTexts {
                status: state.status.clone(),
                phase: Some(crate::app::format_phase_display(state)),
            };
        }
        let summary = self.summary(alias);
        let status = match (self.load_phase(alias), summary) {
            (LoadPhase::Failed, _) => "load failed".to_string(),
            (_, Some(summary)) => summary.status.clone(),
            (_, None) => "loading".to_string(),
        };
        RowTexts {
            status,
            phase: summary.and_then(crate::app::summary_phase_display),
        }
    }

    /// Apply `change` to `config.json` as it is on disk, off the UI thread and after
    /// every write asked for earlier. The TUI then adopts the result, also when `change`
    /// refused, and `done` runs with what it returned and says what the app does next. A
    /// failure or a refusal becomes the error line instead.
    ///
    /// The returned action is for the caller to hand on
    /// ([`AppContext::run_in_background`]).
    pub(crate) fn update_registry<T: Send + 'static>(
        &mut self,
        job: Job,
        change: impl FnOnce(&mut crate::config::Config) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut AppContext, T) -> ScreenAction + Send + 'static,
    ) -> ScreenAction {
        let path = self.config_path.clone();
        self.needs_redraw = true;
        self.run_in_background(job, move || {
            let updated = crate::config::update_config(&path, change);
            Box::new(move |ctx| {
                ctx.needs_redraw = true;
                let error = match updated {
                    Err(e) => format!("Failed to save config: {e:#}"),
                    Ok((fresh, outcome)) => {
                        ctx.adopt_config(fresh);
                        match outcome {
                            Err(e) => format!("{e:#}"),
                            Ok(value) => return done(ctx, value),
                        }
                    }
                };
                ctx.error_message = Some(error);
                // "Adding ..." and "Removing ..." are no longer true.
                ctx.status_message = None;
                ScreenAction::None
            })
        })
    }

    pub fn recompute_filtered_aliases(&mut self) {
        use crate::app::{parse_filter, FilterColumn};

        let previously_selected = self.selected_alias();
        let all = self.sorted_aliases();
        if self.filter_text.is_empty() {
            self.filtered_aliases = all;
            self.pin_selection_to_alias(previously_selected);
            return;
        }
        let (term, column) = parse_filter(&self.filter_text);
        let term_lower = term.to_lowercase();
        // One clock reading per recompute, like the dashboard's one per frame:
        // the drawn workstream line (and so what the filter matches) depends on
        // whether a milestone claim is live at this instant.
        let now = chrono::Utc::now();
        self.filtered_aliases = all
            .into_iter()
            .filter(|alias| {
                let state = self.project_states.get(alias);
                // What the row draws, whichever source it draws from, so a project
                // that is still loading matches what is on screen.
                let shown = self.row_texts(alias);
                let status_matches = || shown.status.to_lowercase().contains(&term_lower);
                let phase_matches = || {
                    shown
                        .phase
                        .as_ref()
                        .is_some_and(|label| label.to_lowercase().contains(&term_lower))
                        || state.is_some_and(|s| workstream_text_matches(s, &term_lower, now))
                };
                // Every column at once: alias, root status, root phase label and
                // workstream text. Shared by the All and NeedsHuman arms so the
                // two cannot drift apart.
                let matches_any_column = || {
                    alias.to_lowercase().contains(&term_lower)
                        || status_matches()
                        || phase_matches()
                };
                match column {
                    FilterColumn::Name => alias.to_lowercase().contains(&term_lower),
                    // Workstream lines are drawn inside the Phase cell, so `/p`
                    // sees their text too.
                    FilterColumn::Phase => phase_matches(),
                    FilterColumn::Status => status_matches(),
                    FilterColumn::All => matches_any_column(),
                    // `term` still applies across every column, so `/term/h` is
                    // "matches term AND needs a human". The all-rows form needs
                    // no special case: an empty term makes `contains` true for
                    // every alias, so `needs_human` alone decides (OBS-07).
                    FilterColumn::NeedsHuman => {
                        matches_any_column() && self.needs_attention_for(alias)
                    }
                    // Same shape: the term narrows across every column and the
                    // owner-work predicate (optionally one lane) decides alone
                    // when the term is empty (OWN-18).
                    FilterColumn::OwnerWork(lane) => {
                        matches_any_column() && self.owner_work_matches(alias, lane)
                    }
                }
            })
            .collect();
        self.pin_selection_to_alias(previously_selected);
    }
}

/// See [`AppContext::row_texts`].
pub(crate) struct RowTexts {
    pub(crate) status: String,
    /// `None` while the label is not decided yet.
    pub(crate) phase: Option<String>,
}

/// Does any parallel workstream of `state` match the already-lowercased filter
/// term?
///
/// The haystack per workstream is what the dashboard draws plus the
/// workstream's two identifying names: its directory name, its STATE.md
/// milestone id and milestone name, and the drawn line itself
/// ([`crate::app::format_workstream_display`]), which carries the marker, the
/// milestone label and the *focus* phase as `P<n>: <name>`. Only the focus
/// phase is searched, never every phase on the workstream's roadmap, so the
/// filter finds exactly the words the user can see.
///
/// Every workstream is checked, including any past the dashboard's line cap.
/// The match is raw and logic-only: the milestone name is read through
/// `as_raw_for_logic_only` and nothing here is ever rendered, consistent with
/// the existing filter matching the raw `filter_text`.
fn workstream_text_matches(
    state: &ProjectState,
    term_lower: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    state.workstreams.iter().any(|ws| {
        ws.name.to_lowercase().contains(term_lower)
            || ws.state.milestone.to_lowercase().contains(term_lower)
            || ws.state.milestone_name.as_ref().is_some_and(|name| {
                name.as_raw_for_logic_only()
                    .to_lowercase()
                    .contains(term_lower)
            })
            || crate::app::format_workstream_display(ws, now)
                .to_lowercase()
                .contains(term_lower)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::ProjectState;

    // -----------------------------------------------------------------------
    // WR-04: the certificate [`EditBuffer`]'s doc claimed and nothing checked
    // -----------------------------------------------------------------------

    /// Autoref specialization, asking the COMPILER whether a type implements a
    /// trait and getting a `bool` back.
    ///
    /// `impl<T: Trait> Yes for &Wrap<T>` and `impl<T> No for Wrap<T>` both
    /// apply to `&&Wrap(value)`; method resolution prefers the one needing
    /// fewer autorefs, so the `Yes` arm wins exactly when the bound holds.
    ///
    /// **Replicated here rather than imported (D-21-58).** The identical
    /// pattern lives at `src/text.rs`'s `mod trait_probe`, but that module is
    /// private and `src/text.rs` belongs to `21-32` in this same wave, so
    /// importing it would need a visibility change in a file this plan may not
    /// edit. Forty test-only lines keep the wave parallel.
    ///
    /// # What it certifies, and its direction — disclosed
    ///
    /// It answers the question for the type **as the test binary sees it**, so
    /// it certifies the absence of an inherent or in-crate impl. An impl added
    /// behind a Cargo feature this test build does not enable would be
    /// invisible to it. **Direction: under-detection, disclosed.** What bounds
    /// it is coherence: [`EditBuffer`] is defined in this crate and all three
    /// traits are foreign, so any impl of them for it MUST live in this crate
    /// — the orphan rule leaves nowhere else to put one.
    mod trait_probe {
        pub struct Wrap<T>(pub T);

        pub trait DisplayYes {
            fn implements_display(&self) -> bool;
        }
        impl<T: std::fmt::Display> DisplayYes for &Wrap<T> {
            fn implements_display(&self) -> bool {
                true
            }
        }
        pub trait DisplayNo {
            fn implements_display(&self) -> bool;
        }
        impl<T> DisplayNo for Wrap<T> {
            fn implements_display(&self) -> bool {
                false
            }
        }

        pub trait AsRefStrYes {
            fn implements_as_ref_str(&self) -> bool;
        }
        impl<T: AsRef<str>> AsRefStrYes for &Wrap<T> {
            fn implements_as_ref_str(&self) -> bool {
                true
            }
        }
        pub trait AsRefStrNo {
            fn implements_as_ref_str(&self) -> bool;
        }
        impl<T> AsRefStrNo for Wrap<T> {
            fn implements_as_ref_str(&self) -> bool {
                false
            }
        }

        pub trait IntoCowYes {
            fn implements_into_cow_str(&self) -> bool;
        }
        impl<T: Into<std::borrow::Cow<'static, str>>> IntoCowYes for &Wrap<T> {
            fn implements_into_cow_str(&self) -> bool {
                true
            }
        }
        pub trait IntoCowNo {
            fn implements_into_cow_str(&self) -> bool;
        }
        impl<T> IntoCowNo for Wrap<T> {
            fn implements_into_cow_str(&self) -> bool {
                false
            }
        }
    }

    /// Does the value's type implement [`std::fmt::Display`]?
    macro_rules! implements_display {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::ui::screens::tests::trait_probe::{DisplayNo, DisplayYes, Wrap};
            (&&Wrap($value)).implements_display()
        }};
    }

    /// Does the value's type implement `AsRef<str>`?
    macro_rules! implements_as_ref_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::ui::screens::tests::trait_probe::{AsRefStrNo, AsRefStrYes, Wrap};
            (&&Wrap($value)).implements_as_ref_str()
        }};
    }

    /// Does the value's type implement `Into<Cow<'static, str>>`?
    macro_rules! implements_into_cow_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::ui::screens::tests::trait_probe::{IntoCowNo, IntoCowYes, Wrap};
            (&&Wrap($value)).implements_into_cow_str()
        }};
    }

    /// **`EditBuffer`'s three claimed absences, CERTIFIED — and three presences
    /// for `String`, which is what stops the certificate going vacuous**
    /// (WR-04, T-21-33-02).
    ///
    /// [`EditBuffer`]'s doc has claimed since 21-30 that the type has no
    /// `Display`, no `AsRef<str>` and no `Into<Cow<'static, str>>`, and that
    /// this is what makes the laundering round trip CR-03 closed impossible
    /// rather than merely repaired. Verification pass 11 measured that claim as
    /// **prose only**: `grep -c "implements_" src/ui/screens/mod.rs` returned
    /// **0**. The identical standard had been applied to
    /// [`crate::text::Untrusted`] in the same round (21-27, WR-01) and simply
    /// was not applied here.
    ///
    /// That is not a theoretical gap. Adding `impl Display for EditBuffer`
    /// tomorrow restores the laundering path — the value becomes interpolable
    /// into a `format!`, a `Span`, a `Paragraph` — and **every existing test in
    /// this repository stays green while it does**, because nothing asserts the
    /// absence. A one-line addition, invisible in review as a "convenience
    /// impl", reopens a closed defect class.
    ///
    /// # Why the `String` arms are not padding
    ///
    /// A probe can break silently: a wrong receiver, a bound that never
    /// selects, a trait not in scope. Every one of those failure modes makes
    /// the probe answer `false` to EVERYTHING, and a test asserting only the
    /// absences would then pass forever while checking nothing. `String`
    /// implements all three, so the presence arms fail if the mechanism is
    /// broken. Three absences and three presences, driven through the same
    /// macros.
    ///
    /// # Three committed REDs, each observed by planting the impl
    ///
    /// Captured by `21-33`'s executor, one trait at a time, each impl removed
    /// and `git status --porcelain` confirmed clean before the next was
    /// planted. Verbatim — note the panic line numbers are offset by the
    /// planted impl's own lines, which is why they differ between the three
    /// and from this file as committed:
    ///
    /// ```text
    /// ---- 1. `impl std::fmt::Display for EditBuffer` planted ----
    /// thread 'ui::screens::tests::an_edit_buffer_implements_none_of_the_string_conversions' (2968942) panicked at src/ui/screens/mod.rs:1857:9:
    /// EditBuffer implements Display. That restores the round trip CR-03 closed: the value becomes interpolable into a format!, a Span or a Paragraph with no escape, which is exactly the laundering path the type exists to make impossible. If this impl is wanted, the type's doc and this control must both be revised deliberately — not left green.
    ///
    /// ---- 2. `impl AsRef<str> for EditBuffer` planted ----
    /// thread 'ui::screens::tests::an_edit_buffer_implements_none_of_the_string_conversions' (2970294) panicked at src/ui/screens/mod.rs:1866:9:
    /// EditBuffer implements AsRef<str>. Anything taking `impl AsRef<str>` then accepts the raw buffer directly, so the escape is bypassed at every such call site at once.
    ///
    /// ---- 3. `impl From<EditBuffer> for Cow<'static, str>` planted ----
    /// thread 'ui::screens::tests::an_edit_buffer_implements_none_of_the_string_conversions' (2971327) panicked at src/ui/screens/mod.rs:1872:9:
    /// EditBuffer implements Into<Cow<'static, str>>. ratatui's Span, Line and Paragraph constructors take exactly that bound, so this impl alone would let the raw buffer reach a terminal cell.
    /// ```
    ///
    /// The third plant is written as `From<EditBuffer> for Cow` rather than as
    /// `Into` directly, because the blanket `impl<T, U: From<T>> Into<U> for T`
    /// is how such an impl would actually arrive in this crate — and the probe
    /// caught it through the blanket, which is the arrival route that matters.
    #[test]
    fn an_edit_buffer_implements_none_of_the_string_conversions() {
        // ---- The three ABSENCES, for the type that must not convert. ----
        assert!(
            !implements_display!(EditBuffer::default()),
            "EditBuffer implements Display. That restores the round trip CR-03 \
             closed: the value becomes interpolable into a format!, a Span or a \
             Paragraph with no escape, which is exactly the laundering path the \
             type exists to make impossible. If this impl is wanted, the type's \
             doc and this control must both be revised deliberately — not left \
             green."
        );
        assert!(
            !implements_as_ref_str!(EditBuffer::default()),
            "EditBuffer implements AsRef<str>. Anything taking `impl \
             AsRef<str>` then accepts the raw buffer directly, so the escape is \
             bypassed at every such call site at once."
        );
        assert!(
            !implements_into_cow_str!(EditBuffer::default()),
            "EditBuffer implements Into<Cow<'static, str>>. ratatui's Span, \
             Line and Paragraph constructors take exactly that bound, so this \
             impl alone would let the raw buffer reach a terminal cell."
        );

        // ---- The three PRESENCES, so a broken probe cannot pass. ----
        assert!(
            implements_display!(String::new()),
            "String does not implement Display, which cannot be true. The probe \
             is broken — a wrong receiver, a bound that never selects, or a \
             trait not in scope — and the three absence assertions above are \
             therefore vacuous rather than certified."
        );
        assert!(
            implements_as_ref_str!(String::new()),
            "String does not implement AsRef<str>, which cannot be true. The \
             absence arm for AsRef<str> above is vacuous."
        );
        assert!(
            implements_into_cow_str!(String::new()),
            "String does not implement Into<Cow<'static, str>>, which cannot be \
             true. The absence arm for Into<Cow<'static, str>> above is vacuous."
        );
    }

    /// **What the operator TYPES is what gets PERSISTED — byte-identical**
    /// (21-30 T1, prohibition 1, T-21-30-02).
    ///
    /// The escape [`EditBuffer`] adds exists for READING. This is the assertion
    /// that stops it reaching the operator's `.planning/config.json`: the
    /// safest-looking implementation — escape once, keep the escaped form —
    /// would write a `U+XXXX` spelling of the value into the user's config file,
    /// silently rewriting it with a rendering of itself. That outcome is
    /// strictly worse than the unescaped popup this round closed, and it would
    /// pass every escaping assertion in this tree.
    ///
    /// The oracle is the PRE-TYPE formulation: the same edit applied to a plain
    /// `String`, which is exactly what `defaults_text_buffer` was. Comparing the
    /// new code to itself would prove nothing.
    #[test]
    fn what_the_operator_types_is_what_is_persisted() {
        for (clean, hostile) in crate::test_support::LOOK_ALIKE_PAIRS {
            // NON-VACUITY FIRST. If the escaped form equalled the raw form, the
            // byte-identity below would be an identity between two identical
            // strings and would pass forever, for every implementation.
            let seeded = EditBuffer::seed_from_untrusted_source(hostile.to_string());
            let shown: String = seeded.shown().into();
            assert_ne!(
                shown, hostile,
                "the fixture {hostile:?} renders to itself, so this test's \
                 byte-identity assertion below cannot distinguish a raw take \
                 from an escaped one and passes vacuously. LOOK_ALIKE_PAIRS' \
                 second member is supposed to be the hostile one."
            );

            // The edit sequence: type two characters, take one back.
            let mut buffer = EditBuffer::seed_from_untrusted_source(hostile.to_string());
            type_char(&mut buffer, 'a');
            type_char(&mut buffer, 'b');
            assert!(buffer.edit(KeyCode::Backspace, KeyModifiers::NONE));
            let persisted = buffer.take_raw_for_persistence();

            // THE ORACLE: the same edit on the plain `String` the field used to
            // be. Not on `persisted`, and not through `EditBuffer` again.
            let mut oracle = hostile.to_string();
            oracle.push('a');
            oracle.push('b');
            oracle.pop();

            assert_eq!(
                persisted, oracle,
                "editing {hostile:?} through EditBuffer and taking it for \
                 persistence produced {persisted:?}, but the same edit on a raw \
                 String produces {oracle:?}. A display escape has reached the \
                 value written back to the operator's .planning/config.json, \
                 which rewrites their config file with a rendering of itself."
            );
            assert!(
                !persisted.contains("U+"),
                "the persisted value {persisted:?} carries this project's own \
                 display notation, so an escape leaked into the bytes going to \
                 disk. The escape is for reading only."
            );
            let _ = clean;

            // And the take leaves the buffer empty, the way `std::mem::take`
            // did — the Enter handler persists and closes in one step.
            let mut emptied = EditBuffer::seed_from_untrusted_source(hostile.to_string());
            let _ = emptied.take_raw_for_persistence();
            assert_eq!(
                emptied.take_raw_for_persistence(),
                String::new(),
                "take_raw_for_persistence did not leave the buffer empty, so \
                 the overlay would reopen carrying the value just written"
            );
        }
    }

    /// **IN-02: the Defaults edit popup is sized in CHARACTERS, not bytes**
    /// (21-30 T2).
    ///
    /// `detail.rs`'s popup width read `.len()` on a value out of the project's
    /// `.planning/config.json`. `str::len` is BYTES, so a CJK value (3 bytes per
    /// character in UTF-8) sized the popup three times wider than its text, and
    /// an emoji one four times. The measurement is now `chars().count()`,
    /// matching `section_rule` here.
    ///
    /// This drives the same two expressions the render does, over a fixture that
    /// makes the two DIFFER — a fixture where they agreed would assert nothing.
    ///
    /// **The residual, stated because it is real: a character count is still not
    /// DISPLAY width.** A CJK character occupies two terminal cells and a
    /// combining mark occupies none. Closing that needs `unicode-width`, a
    /// transitive dependency of ratatui rather than a direct one; the residual is
    /// recorded beside the existing IN-02/IN-03 entry in this phase's
    /// `deferred-items.md` rather than closed with a new dependency.
    #[test]
    fn the_edit_popup_is_measured_in_characters_not_bytes() {
        // Twelve characters; 36 bytes in UTF-8.
        let cjk = "\u{4e16}\u{754c}\u{4e16}\u{754c}\u{4e16}\u{754c}\u{4e16}\u{754c}\u{4e16}\u{754c}\u{4e16}\u{754c}";
        let buffer = EditBuffer::seed_from_untrusted_source(cjk.to_string());
        let rendered: String = buffer.shown().into();

        let bytes = rendered.len();
        let chars = rendered.chars().count();

        assert_eq!(chars, 12, "the fixture should be twelve characters");
        assert_eq!(
            bytes, 36,
            "…and thirty-six bytes, or the two agree and this proves nothing"
        );
        assert!(
            bytes > chars,
            "the fixture must be one where a byte count and a character count \
             DIFFER, or an assertion that the render uses the second is vacuous"
        );

        // A clean ASCII value must be unaffected: the change is a no-op wherever
        // the two measurements already agreed, which is every value that made
        // the old arithmetic look correct for nine rounds.
        let ascii = EditBuffer::seed_from_untrusted_source("interactive".to_string());
        let ascii_rendered: String = ascii.shown().into();
        assert_eq!(
            ascii_rendered.len(),
            ascii_rendered.chars().count(),
            "an ASCII value must measure the same either way"
        );
    }

    fn type_char(buffer: &mut EditBuffer, c: char) {
        assert!(buffer.edit(KeyCode::Char(c), KeyModifiers::NONE));
    }

    /// **Push and pop are CHARACTER operations** (21-30 T1, T-21-30-03).
    ///
    /// A byte-indexed edit buffer is the same family as the `&sid[..8]` panic
    /// round 9 replaced in `detail.rs`: it panics mid-character on any multibyte
    /// edit, and a `.planning/config.json` value is exactly where a CJK or emoji
    /// string comes from. `String::pop` is char-wise by documentation; this
    /// asserts it over real multibyte input rather than inheriting the claim.
    #[test]
    fn the_edit_buffer_pushes_and_pops_whole_characters() {
        // Two, three and four UTF-8 bytes, plus a combining mark: every width
        // a `char` can occupy in this encoding.
        for c in ['\u{00e9}', '\u{4e16}', '\u{1f600}', '\u{0301}'] {
            assert!(
                c.len_utf8() > 1,
                "{c:?} is one byte, so it cannot exercise a byte/character \
                 confusion and this fixture proves nothing"
            );

            // Round trip: push then pop returns the buffer to where it was.
            let seed = "\u{4e16}\u{754c}cfg";
            let mut buffer = EditBuffer::seed_from_untrusted_source(seed.to_string());
            type_char(&mut buffer, c);
            assert_eq!(buffer.char_count(), 6);
            assert!(buffer.edit(KeyCode::Backspace, KeyModifiers::NONE));
            assert_eq!(
                buffer.take_raw_for_persistence(),
                seed,
                "pushing {c:?} and popping it did not leave the buffer \
                 byte-identical to its pre-push state, so the pop is not a \
                 character operation"
            );

            // Popping a buffer whose LAST character is multibyte must not
            // panic and must remove the whole character.
            let mut trailing = EditBuffer::seed_from_untrusted_source(format!("cfg{c}"));
            trailing.edit(KeyCode::Backspace, KeyModifiers::NONE);
            assert_eq!(trailing.take_raw_for_persistence(), "cfg");
        }

        // Nothing to remove is not a panic.
        let mut empty = EditBuffer::default();
        empty.edit(KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(empty.take_raw_for_persistence(), String::new());
    }

    /// What the app does with a message that `action` carries: it goes to the status
    /// line.
    pub(super) fn said(ctx: &mut AppContext, action: ScreenAction) -> ScreenAction {
        match action {
            ScreenAction::SetStatusMessage(message) => {
                ctx.status_message = Some((message, std::time::Instant::now()));
                ScreenAction::None
            }
            action => action,
        }
    }

    /// An `AppContext` with `aliases` registered, default state, nothing driven: the
    /// one full literal for the tests of the screens, which take what they do not set
    /// from here with struct update syntax.
    pub(super) fn ctx_with_aliases(aliases: &[&str]) -> AppContext {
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
            owner_digest_failed: std::collections::HashSet::new(),
            owner_ack_busy: std::collections::HashSet::new(),
            owner_copy_busy: false,
            inbox_view: inbox::InboxViewState::default(),
            settle_pending: Default::default(),
            agent_views: HashMap::new(),
            agents_scan_in_flight: false,
            sort_mode: SortMode::default(),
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
            // Fixtures default the experimental flag ON so every driver test
            // written before 260917-fko keeps asserting what it always did;
            // the flag-off tests call `with_experimental(false)`.
            experimental: true,
            background: Default::default(),
        };
        ctx.recompute_filtered_aliases();
        ctx
    }

    /// `screen` at 80x24: the rows as text, and whether a cell of each row is red.
    pub(super) fn drawn(screen: &dyn Screen, ctx: &AppContext) -> (Vec<String>, Vec<bool>) {
        use ratatui::{backend::TestBackend, Terminal};
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
        terminal
            .draw(|frame| screen.render(frame, frame.area(), ctx))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        (0..24u16)
            .map(|y| {
                let cells = (0..80u16).map(|x| &buffer[(x, y)]);
                let red = cells.clone().any(|cell| cell.fg == Color::Red);
                (cells.map(|cell| cell.symbol()).collect::<String>(), red)
            })
            .unzip()
    }

    /// With a status message and an error both live, `screen` ends in the whole error,
    /// in red, and without the status there; with neither its frame is as before.
    pub(super) fn assert_error_footer(screen: &dyn Screen, ctx: &mut AppContext) {
        assert!(screen.shows_error());
        let (before, _) = drawn(screen, ctx);
        // 150 characters: two rows at 80 cells.
        let error = format!("Refused: {}the end.", "a word ".repeat(19));
        assert_eq!(error.len(), 150);
        ctx.error_message = Some(error.clone());
        ctx.status_message = Some(("a status".to_owned(), std::time::Instant::now()));
        let (rows, red) = drawn(screen, ctx);
        let footer = rows[22..].join(" ");
        assert_eq!(
            footer.split_whitespace().collect::<Vec<_>>().join(" "),
            error
        );
        assert!(red[22] && red[23], "{red:?}");

        ctx.error_message = None;
        ctx.status_message = None;
        assert_eq!(drawn(screen, ctx).0, before);
    }

    #[test]
    fn an_error_takes_at_most_three_rows_and_half_the_screen() {
        let mut ctx = ctx_with_aliases(&["demo"]);
        assert_eq!(footer_rows(&ctx, Rect::new(0, 0, 80, 24)), 1);
        ctx.error_message = Some("word ".repeat(200));
        for (height, rows) in [(24, 3), (6, 3), (5, 2), (3, 1), (1, 1)] {
            assert_eq!(footer_rows(&ctx, Rect::new(0, 0, 80, height)), rows);
        }
    }

    /// Mark `alias` as driven by a live launcher run: its dashboard marker is
    /// `Driven` and holds the run lock (the Phase 30 source of the driven badge and
    /// of attention rank 1).
    fn drive(ctx: &mut AppContext, alias: &str) {
        ctx.view_cache
            .entry(alias.to_string())
            .or_default()
            .launcher_marker = Some(driver_run::LauncherMarker {
            class: Some(driver_run::MarkerClass::Driven),
            any_live: true,
        });
    }

    /// Give `alias` an owner digest, as the reparse task would.
    pub(super) fn owe(
        ctx: &mut AppContext,
        alias: &str,
        digest: crate::state_reader::owner_items::OwnerDigest,
    ) {
        ctx.owner_digests.insert(alias.to_string(), digest);
    }

    /// Mark `alias` as paused, which is one of the needs-human sources.
    fn pause(ctx: &mut AppContext, alias: &str) {
        ctx.project_states
            .get_mut(alias)
            .expect("the fixture registered this alias")
            .paused = true;
    }

    #[test]
    fn pushing_past_the_ring_cap_keeps_exactly_the_cap_and_counts_every_drop() {
        let mut buf = DriverOutput::default();
        let overshoot = 50;
        for i in 0..(DRIVER_OUTPUT_RING_LINES + overshoot) {
            buf.push_record(DriverLineKind::Output, &format!("line {i}"));
        }

        assert_eq!(
            buf.len(),
            DRIVER_OUTPUT_RING_LINES,
            "the ring must hold exactly its cap — a buffer that keeps growing is \
             the 'a Vec that grows' failure this cap exists to prevent"
        );
        assert_eq!(
            buf.dropped(),
            overshoot as u64,
            "every dropped line must be counted, because the count is the whole \
             mechanism the render layer has for admitting the loss"
        );
        let first = buf
            .lines()
            .next()
            .expect("the ring is at its cap, so it has a first line");
        assert_eq!(
            // `as_raw_for_logic_only`: this asks WHICH line survived the ring's
            // eviction, an append-time identity question, not what it renders as.
            first.text.as_raw_for_logic_only(),
            "line 50",
            "the oldest lines are the ones dropped, so the survivor at the front \
             is the first line past the overshoot"
        );
    }

    #[test]
    fn a_record_with_more_newlines_than_the_record_cap_is_cut_and_reports_the_cut() {
        let raw = (0..200)
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let (lines, truncated) = sanitize_record_lines(&raw);
        assert_eq!(
            lines.len(),
            DRIVER_OUTPUT_RECORD_MAX_LINES,
            "one record must not expand past the record cap, or a single giant \
             record flushes the whole ring in one append"
        );
        assert!(
            truncated,
            "the cut must be reported, not swallowed — the render layer shows a \
             trailing notice and cannot infer the cut from the line count alone"
        );

        let mut buf = DriverOutput::default();
        buf.push_record(DriverLineKind::Output, &raw);
        assert!(
            buf.record_truncated(),
            "the buffer must carry the truncation flag forward from the record"
        );
        assert_eq!(buf.len(), DRIVER_OUTPUT_RECORD_MAX_LINES);
    }

    #[test]
    fn a_line_of_multibyte_characters_longer_than_the_cap_truncates_without_panicking() {
        // U+1F680 ROCKET is four bytes per char, so a byte-based truncation at
        // the cap would land inside a scalar and panic.
        let raw: String =
            std::iter::repeat_n('\u{1F680}', DRIVER_OUTPUT_LINE_CELLS + 100).collect();

        let out = sanitize_render_line(&raw);
        assert_eq!(
            out.chars().count(),
            DRIVER_OUTPUT_LINE_CELLS,
            "truncation counts chars, never bytes"
        );
        assert!(
            out.ends_with(ELLIPSIS),
            "a truncated line must say so, or the reader cannot tell it was cut"
        );
        assert!(
            out.chars().all(|c| c == '\u{1F680}' || c == ELLIPSIS),
            "no scalar may be split: every surviving char is a whole rocket"
        );
    }

    #[test]
    fn an_escape_bearing_string_never_reaches_the_buffer_with_its_escape() {
        // A colour SGR, a cursor move, and an OSC window-title set — the three
        // shapes that repaint, reposition, and retitle.
        let hostile = "\u{1b}[31mred\u{1b}[0m \u{1b}[2J \u{1b}]0;pwned\u{7}";

        let out = sanitize_render_line(hostile);
        assert!(
            !out.contains(ESC),
            "ESC must be stripped unconditionally — with it, agent prose can \
             repaint the screen, forge a status line, move the cursor, or set \
             the window title. Got: {out:?}"
        );

        let mut buf = DriverOutput::default();
        buf.push_record(DriverLineKind::Output, hostile);
        assert!(
            // `as_raw_for_logic_only` deliberately: the claim is that no ESC
            // ENTERS the buffer. Asserting on `shown()` would let an ESC sit in
            // the ring and pass because the render escaped it, which is a
            // weaker property than the one this test is named for.
            buf.lines()
                .all(|l| !l.text.as_raw_for_logic_only().contains(ESC)),
            "no ESC may enter the buffer through the append path either"
        );
        assert!(
            out.contains("red"),
            "the prose itself is still shown — only the introducer is removed"
        );
    }

    #[test]
    fn every_c0_control_and_del_becomes_the_replacement_glyph() {
        // Every C0 except TAB (expanded) and ESC (stripped), plus DEL.
        let raw: String = (0u32..0x20)
            .filter(|c| *c != 0x09 && *c != 0x1b)
            .chain(std::iter::once(0x7f))
            .map(|c| char::from_u32(c).expect("C0 and DEL are valid scalars"))
            .collect();

        let out = sanitize_render_line(&raw);
        assert!(
            out.chars().all(|c| c == CONTROL_REPLACEMENT),
            "every C0 control and DEL renders as the replacement glyph — present \
             and visible, never executable. Got: {out:?}"
        );
        assert_eq!(
            out.chars().count(),
            raw.chars().count(),
            "replacement is one-for-one, so nothing is silently dropped"
        );
    }

    /// WR-06: the C1 block is a second spelling of the same capability.
    ///
    /// `U+009B` is the single-character CSI, `U+009D` is OSC and `U+0090` is
    /// DCS. Each is a one-codepoint equivalent of an `ESC`-led introducer, so a
    /// filter that strips `ESC` and passes C1 leaves the repaint-the-screen and
    /// forge-a-status-line capability reachable by another route. ratatui writes
    /// each grapheme's bytes straight to the terminal, so these arrive as
    /// `0xC2 0x9B` and terminals that honour 8-bit controls decoded from UTF-8
    /// act on what follows.
    #[test]
    fn every_c1_control_becomes_the_replacement_glyph() {
        let raw: String = (0x80u32..=0x9f)
            .map(|c| char::from_u32(c).expect("C1 is a valid scalar range"))
            .collect();

        let out = sanitize_render_line(&raw);
        assert!(
            out.chars().all(|c| c == CONTROL_REPLACEMENT),
            "every C1 control renders as the replacement glyph. Got: {out:?}"
        );
        assert_eq!(out.chars().count(), raw.chars().count());

        // The two sequences an attacker would actually write, whole.
        for hostile in ["\u{9b}31m", "\u{9d}0;title\u{9c}", "\u{90}payload\u{9c}"] {
            let out = sanitize_render_line(hostile);
            assert!(
                !out.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c)),
                "no C1 introducer may survive: {hostile:?} -> {out:?}"
            );
            let mut buf = DriverOutput::default();
            buf.push_record(DriverLineKind::Output, hostile);
            assert!(
                // `as_raw_for_logic_only` for the same reason as the ESC arm
                // above: the claim is that no C1 introducer ENTERS the buffer.
                buf.lines().all(|l| {
                    !l.text
                        .as_raw_for_logic_only()
                        .chars()
                        .any(|c| ('\u{80}'..='\u{9f}').contains(&c))
                }),
                "nor through the append path: {hostile:?}"
            );
        }

        // The control arm: printable non-ASCII above the C1 block is untouched,
        // so the widened range did not become a mojibake filter.
        assert_eq!(
            sanitize_render_line("caf\u{e9} \u{4e2d}\u{6587} \u{1f680}"),
            "caf\u{e9} \u{4e2d}\u{6587} \u{1f680}"
        );
    }

    #[test]
    fn a_tab_expands_to_four_spaces() {
        assert_eq!(
            sanitize_render_line("a\tb"),
            "a    b",
            "a tab is expanded rather than replaced, because indentation carries \
             meaning in the output this pane shows"
        );
    }

    /// **The difference between the two compositions is the CAP, and never the
    /// CLASS** (D-21-9).
    ///
    /// [`sanitize_render_line`] is [`crate::text::strip_terminal_controls`] plus
    /// the [`DRIVER_OUTPUT_LINE_CELLS`] display cap. That sentence is the entire
    /// justification for `driver.rs` / `driver_confirm.rs` keeping their
    /// `display_identity(&sanitize_render_line(..))` composition while every
    /// other consumer moves to the uncapped
    /// [`crate::text::render_for_terminal`] — so it is pinned rather than
    /// asserted.
    ///
    /// **Both directions, because either alone is vacuous.** Agreement below the
    /// cap alone would pass if the cap were removed entirely; divergence above
    /// it alone would pass if the two functions disagreed about the class as
    /// well. The corpus is drawn BY IMPORT from `LOOK_ALIKE_PAIRS` (D-21-6) plus
    /// one value made of every control class this boundary judges, so a corpus
    /// of clean ASCII could not make the agreement half pass by silence.
    #[test]
    fn the_capped_and_uncapped_compositions_agree_below_the_cap() {
        use crate::text::strip_terminal_controls;

        // Every control class this boundary judges, in one value: ESC, a tab,
        // the remaining C0, DEL and the whole C1 block.
        let every_control: String = std::iter::once('\u{1b}')
            .chain(std::iter::once('\t'))
            .chain((0u32..0x20).filter_map(char::from_u32))
            .chain(std::iter::once('\u{7f}'))
            .chain((0x80u32..=0x9f).filter_map(char::from_u32))
            .collect();

        let mut short_corpus: Vec<String> = Vec::new();
        for (clean, hostile) in crate::test_support::LOOK_ALIKE_PAIRS {
            short_corpus.push(clean.to_string());
            short_corpus.push(hostile.to_string());
        }
        short_corpus.push(every_control.clone());
        short_corpus.push(String::new());

        let mut exercised_a_difference_from_the_input = false;
        for value in &short_corpus {
            let uncapped = strip_terminal_controls(value);
            assert!(
                uncapped.chars().count() < DRIVER_OUTPUT_LINE_CELLS,
                "the agreement corpus must stay BELOW the cap or this half of \
                 the pin proves nothing; {value:?} expands to {} chars",
                uncapped.chars().count()
            );
            exercised_a_difference_from_the_input |= uncapped != *value;
            assert_eq!(
                sanitize_render_line(value),
                uncapped,
                "below the cap the capped and uncapped compositions must agree \
                 exactly — any difference here is a difference in the CLASS, \
                 which is the thing that must have exactly one spelling. Input: \
                 {value:?}"
            );
        }
        assert!(
            exercised_a_difference_from_the_input,
            "no member of the corpus was changed by the control class at all, so \
             the agreement above is agreement about the identity function"
        );

        // And the other direction: above the cap they MUST diverge, or the cap
        // has quietly been removed and every CLI echo is now uncapped.
        let over_long: String = std::iter::repeat_n('x', DRIVER_OUTPUT_LINE_CELLS + 10).collect();
        let capped = sanitize_render_line(&over_long);
        let uncapped = strip_terminal_controls(&over_long);
        assert_ne!(
            capped, uncapped,
            "above the cap the two compositions must diverge; if they agree, \
             `sanitize_render_line` has stopped capping"
        );
        assert_eq!(
            capped.chars().count(),
            DRIVER_OUTPUT_LINE_CELLS,
            "and the capped one is capped"
        );
        assert_eq!(
            uncapped.chars().count(),
            over_long.chars().count(),
            "while the uncapped one is not — which is the whole reason \
             `render_for_terminal` does not reuse this function"
        );
    }

    #[test]
    fn splitting_on_newlines_happens_before_any_other_rule() {
        let (lines, truncated) = sanitize_record_lines("first\nsecond\nthird");
        assert_eq!(lines, vec!["first", "second", "third"]);
        assert!(!truncated);

        // And a newline reaching the single-line sanitiser directly — a header
        // interpolation, say — is a control character like any other.
        assert_eq!(
            sanitize_render_line("first\nsecond"),
            format!("first{CONTROL_REPLACEMENT}second"),
            "a newline that did not go through the record split must not be able \
             to forge a second row"
        );
    }

    // ── needs_human, the sort mode, and the filter ────────────────────

    /// quick 261023-05j: the paused / external-job evidence is read from every
    /// workstream, not only the root. An empty `workstreams` vec is the flat case.
    #[test]
    fn ws_aggregate_needs_human_reads_workstream_evidence() {
        use crate::state_reader::workstreams::WorkstreamState;

        let with_ws = |ws: ProjectState| ProjectState {
            workstreams: vec![
                WorkstreamState::default(),
                WorkstreamState {
                    state: ws,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let paused = with_ws(ProjectState {
            paused: true,
            ..Default::default()
        });
        assert!(needs_human(&paused, false));

        let waiting = with_ws(ProjectState {
            external_job_waiting: true,
            ..Default::default()
        });
        assert!(needs_human(&waiting, false));

        let quiet = with_ws(ProjectState::default());
        assert!(!needs_human(&quiet, false));
        assert!(!needs_human(&ProjectState::default(), false));
    }

    #[test]
    fn needs_human_is_true_for_each_of_the_evidence_sources() {
        let quiet = ProjectState::default();
        assert!(
            !needs_human(&quiet, false),
            "a registered project with no evidence at all is not waiting on \
             anyone — a predicate that is always true is not a predicate"
        );

        let paused = ProjectState {
            paused: true,
            ..Default::default()
        };
        assert!(
            needs_human(&paused, false),
            "a non-empty HANDOFF is the existing v1.4 signal and must count"
        );

        let waiting = ProjectState {
            external_job_waiting: true,
            ..Default::default()
        };
        assert!(
            needs_human(&waiting, false),
            "an external job the phase is blocked on needs a human"
        );

        assert!(
            needs_human(&quiet, true),
            "the forward-compatible Parked arm must fire when something \
             eventually sets it (Phase 20 owns the producer)"
        );
    }

    #[test]
    fn alphabetical_is_the_default_sort_mode() {
        let ctx = ctx_with_aliases(&["Zebra", "apple", "Mango"]);
        assert_eq!(
            ctx.sort_mode,
            SortMode::Alphabetical,
            "alphabetical must stay the default: a dashboard whose row order \
             changes under the cursor while a run progresses is a usability \
             regression a demo will not catch (D-25)"
        );
        assert_eq!(ctx.sorted_aliases(), vec!["apple", "Mango", "Zebra"]);
    }

    #[test]
    fn attention_first_is_stable_across_projects_of_equal_rank() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie", "delta"]);
        pause(&mut ctx, "bravo");
        pause(&mut ctx, "delta");
        drive(&mut ctx, "charlie");
        ctx.sort_mode = SortMode::AttentionFirst;

        assert_eq!(
            ctx.sorted_aliases(),
            vec!["bravo", "delta", "charlie", "alpha"],
            "rank 0 (needs a human) then rank 1 (driven and live) then the rest, \
             with the alphabetical order preserved *within* each rank — an \
             unstable sort would let equal-rank rows shuffle on every scan"
        );

        assert_eq!(
            attention_rank(true, false, true),
            0,
            "needs-a-human outranks driven-and-live: a live run needs nothing \
             from the user, a parked one does"
        );
        assert_eq!(attention_rank(false, false, true), 2);
        assert_eq!(attention_rank(false, false, false), 3);
    }

    use crate::state_reader::owner_items::{ArchivedCounts, OwnerDigest};

    /// A counts-only digest for the owner-work tests.
    fn digest(test: usize, decide: usize, fix_phases: usize, fix_debug: usize) -> OwnerDigest {
        OwnerDigest {
            test,
            decide,
            fix_phases,
            fix_debug,
            ..OwnerDigest::default()
        }
    }

    #[test]
    fn the_attention_rank_table_covers_every_combination() {
        for driven in [false, true] {
            for owner in [false, true] {
                assert_eq!(attention_rank(true, owner, driven), 0, "{owner} {driven}");
            }
        }
        assert_eq!(attention_rank(false, true, true), 1);
        assert_eq!(attention_rank(false, true, false), 1);
        assert_eq!(attention_rank(false, false, true), 2);
        assert_eq!(attention_rank(false, false, false), 3);
    }

    #[test]
    fn attention_first_puts_owner_work_between_humans_and_driven_runs() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie", "delta", "echo"]);
        ctx.experimental = true;
        pause(&mut ctx, "echo");
        owe(&mut ctx, "delta", digest(1, 0, 0, 0));
        owe(&mut ctx, "bravo", digest(0, 2, 0, 0));
        drive(&mut ctx, "charlie");
        ctx.sort_mode = SortMode::AttentionFirst;
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["echo", "bravo", "delta", "charlie", "alpha"],
            "needs a human, then owner work, then driven, then the rest"
        );
        // Owner work plus driven ranks 1; needs a human plus owner work ranks 0.
        drive(&mut ctx, "delta");
        owe(&mut ctx, "echo", digest(4, 0, 0, 0));
        assert_eq!(ctx.attention_rank_for("delta"), 1);
        assert_eq!(ctx.attention_rank_for("echo"), 0);
        assert_eq!(ctx.attention_rank_for("charlie"), 2);
        assert_eq!(ctx.attention_rank_for("alpha"), 3);
        // The owner rank does not depend on the experimental flag.
        ctx.experimental = false;
        assert_eq!(ctx.attention_rank_for("bravo"), 1);
        assert_eq!(
            ctx.attention_rank_for("charlie"),
            3,
            "the driven gate holds"
        );
    }

    #[test]
    fn blocked_and_archived_debt_alone_is_not_owner_work() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo"]);
        owe(
            &mut ctx,
            "alpha",
            OwnerDigest {
                blocked: 4,
                archived: ArchivedCounts {
                    test: 3,
                    ..ArchivedCounts::default()
                },
                ..OwnerDigest::default()
            },
        );
        assert_eq!(ctx.attention_rank_for("alpha"), 3);
        drive(&mut ctx, "alpha");
        ctx.experimental = true;
        assert_eq!(ctx.attention_rank_for("alpha"), 2);
        owe(
            &mut ctx,
            "alpha",
            OwnerDigest {
                blocked: 4,
                archived: ArchivedCounts {
                    test: 3,
                    ..ArchivedCounts::default()
                },
                test: 1,
                ..OwnerDigest::default()
            },
        );
        assert_eq!(ctx.attention_rank_for("alpha"), 1);
    }

    #[test]
    fn owner_work_ordering_is_stable_inside_a_rank() {
        let mut ctx = ctx_with_aliases(&["delta", "alpha", "charlie", "bravo"]);
        for alias in ["delta", "charlie", "alpha"] {
            owe(&mut ctx, alias, digest(1, 0, 0, 0));
        }
        ctx.sort_mode = SortMode::AttentionFirst;
        assert_eq!(
            ctx.sorted_aliases(),
            vec!["alpha", "charlie", "delta", "bravo"]
        );
    }

    #[test]
    fn an_empty_registry_sorts_and_filters_to_an_empty_list() {
        let mut ctx = ctx_with_aliases(&[]);
        ctx.sort_mode = SortMode::AttentionFirst;
        ctx.filter_text = "/y".to_string();
        ctx.recompute_filtered_aliases();
        assert!(ctx.filtered_aliases.is_empty());
        assert!(ctx.sorted_aliases().is_empty());
    }

    #[test]
    fn the_owner_work_filter_parses_every_form() {
        use crate::app::{parse_filter, FilterColumn};
        use crate::ui::screens::owner::OwnerLane::{Decide, Fix, Test};
        let f = |term: &str, lane| (term.to_string(), FilterColumn::OwnerWork(lane));
        assert_eq!(parse_filter("api/y"), f("api", None));
        assert_eq!(parse_filter("/y"), f("", None));
        assert_eq!(parse_filter("/y test"), f("", Some(Test)));
        assert_eq!(parse_filter("api/yt"), f("api", Some(Test)));
        assert_eq!(parse_filter("/y decide"), f("", Some(Decide)));
        assert_eq!(parse_filter("/yd"), f("", Some(Decide)));
        assert_eq!(parse_filter("/y fix"), f("", Some(Fix)));
        assert_eq!(parse_filter("/yf"), f("", Some(Fix)));
        assert_eq!(
            parse_filter("/y bogus"),
            ("/y bogus".to_string(), FilterColumn::All)
        );
        assert_eq!(
            parse_filter("/h"),
            (String::new(), FilterColumn::NeedsHuman)
        );
        assert_eq!(parse_filter("x/n"), ("x".to_string(), FilterColumn::Name));
        assert_eq!(parse_filter("x/p"), ("x".to_string(), FilterColumn::Phase));
        assert_eq!(parse_filter("x/s"), ("x".to_string(), FilterColumn::Status));
    }

    #[test]
    fn owner_work_filters_select_by_lane() {
        let mut ctx = ctx_with_aliases(&["lime-debug", "maple", "nettle", "oak", "pine"]);
        owe(&mut ctx, "lime-debug", digest(0, 0, 0, 2));
        owe(&mut ctx, "maple", digest(3, 0, 1, 0));
        owe(&mut ctx, "nettle", digest(0, 1, 0, 0));
        owe(
            &mut ctx,
            "oak",
            OwnerDigest {
                blocked: 5,
                ..OwnerDigest::default()
            },
        );
        // `pine` has no digest and never matches.
        for (filter, expected) in [
            ("/y", vec!["lime-debug", "maple", "nettle"]),
            ("/y test", vec!["maple"]),
            ("/yt", vec!["maple"]),
            ("/y decide", vec!["nettle"]),
            ("/yd", vec!["nettle"]),
            ("/y fix", vec!["lime-debug", "maple"]),
            ("/yf", vec!["lime-debug", "maple"]),
            ("lime/y", vec!["lime-debug"]),
            ("/y bogus", vec![]),
            ("/y blocked", vec![]),
        ] {
            ctx.filter_text = filter.to_string();
            ctx.recompute_filtered_aliases();
            assert_eq!(ctx.filtered_aliases, expected, "{filter:?}");
        }
        ctx.owner_digests.clear();
        ctx.filter_text = "/y".to_string();
        ctx.recompute_filtered_aliases();
        assert!(ctx.filtered_aliases.is_empty(), "no digests, no match");
    }

    #[test]
    fn the_needs_human_filter_parses_with_and_without_a_term() {
        use crate::app::{parse_filter, FilterColumn};

        assert_eq!(
            parse_filter("api/h"),
            ("api".to_string(), FilterColumn::NeedsHuman)
        );
        // The all-rows form. The search prompt supplies its own leading `/`, so
        // this renders as `//h` on screen. No special case in the grammar: an
        // empty term makes the column match true for every row.
        assert_eq!(
            parse_filter("/h"),
            (String::new(), FilterColumn::NeedsHuman)
        );
        assert_eq!(
            parse_filter("api"),
            ("api".to_string(), FilterColumn::All),
            "the existing grammar is untouched"
        );

        let mut ctx = ctx_with_aliases(&["api", "web", "apidocs"]);
        pause(&mut ctx, "api");
        pause(&mut ctx, "web");

        ctx.filter_text = "/h".to_string();
        ctx.recompute_filtered_aliases();
        assert_eq!(
            ctx.filtered_aliases,
            vec!["api", "web"],
            "an empty term must match every alias and leave needs_human to decide"
        );

        ctx.filter_text = "api/h".to_string();
        ctx.recompute_filtered_aliases();
        assert_eq!(
            ctx.filtered_aliases,
            vec!["api"],
            "the term still narrows across columns; `apidocs` matches the term \
             but does not need a human"
        );
    }

    #[test]
    fn a_needs_human_filter_matching_nothing_yields_an_empty_list_and_no_selection() {
        let mut ctx = ctx_with_aliases(&["api", "web"]);
        ctx.table_state.select(Some(1));

        ctx.filter_text = "/h".to_string();
        ctx.recompute_filtered_aliases();

        assert!(
            ctx.filtered_aliases.is_empty(),
            "no project needs a human, so the filter yields nothing rather than \
             falling back to everything"
        );
        assert_eq!(
            ctx.table_state.selected(),
            None,
            "a selection pointing past an empty list is how a render panics; the \
             clamp must reach None"
        );
        assert_eq!(ctx.selected_alias(), None);
    }

    #[test]
    fn a_project_that_is_both_driven_and_needs_a_human_appears_exactly_once() {
        let mut ctx = ctx_with_aliases(&["alpha", "busy"]);
        pause(&mut ctx, "busy");
        drive(&mut ctx, "busy");

        ctx.sort_mode = SortMode::AttentionFirst;
        let sorted = ctx.sorted_aliases();
        assert_eq!(
            sorted.iter().filter(|a| *a == "busy").count(),
            1,
            "satisfying two predicates must not duplicate a row"
        );
        assert_eq!(sorted, vec!["busy", "alpha"]);

        ctx.filter_text = "/h".to_string();
        ctx.recompute_filtered_aliases();
        assert_eq!(
            ctx.filtered_aliases,
            vec!["busy"],
            "and the filter yields it once, not twice"
        );
    }

    #[test]
    fn the_selection_is_pinned_to_the_alias_when_a_rerank_moves_its_row() {
        let mut ctx = ctx_with_aliases(&["alpha", "zulu"]);
        ctx.sort_mode = SortMode::AttentionFirst;
        ctx.recompute_filtered_aliases();
        ctx.table_state.select(Some(1));
        assert_eq!(ctx.selected_alias().as_deref(), Some("zulu"));

        // A run parks; `zulu` jumps to rank 0 and its row index changes.
        pause(&mut ctx, "zulu");
        ctx.recompute_filtered_aliases();

        assert_eq!(ctx.filtered_aliases, vec!["zulu", "alpha"]);
        assert_eq!(
            ctx.table_state.selected(),
            Some(0),
            "the selection follows the alias, not the index — otherwise a run \
             finishing moves the row out from under the cursor and the next \
             keystroke acts on a project the user never chose"
        );
        assert_eq!(ctx.selected_alias().as_deref(), Some("zulu"));
    }

    #[test]
    fn a_selection_whose_alias_is_gone_is_clamped_rather_than_left_dangling() {
        let mut ctx = ctx_with_aliases(&["alpha", "bravo", "charlie"]);
        ctx.table_state.select(Some(2));
        assert_eq!(ctx.selected_alias().as_deref(), Some("charlie"));

        ctx.filter_text = "a".to_string();
        ctx.recompute_filtered_aliases();

        assert_eq!(ctx.filtered_aliases, vec!["alpha", "bravo", "charlie"]);
        // Now narrow to a set that no longer holds the selected alias.
        ctx.filter_text = "bravo".to_string();
        ctx.recompute_filtered_aliases();
        assert_eq!(ctx.filtered_aliases, vec!["bravo"]);
        assert_eq!(
            ctx.table_state.selected(),
            Some(0),
            "an index past the end of the new list must be clamped into range"
        );
    }

    // -----------------------------------------------------------------------
    // The git commit-detail pane: one Option, two methods (260916-vr1, QD-09)
    // -----------------------------------------------------------------------

    fn log_entry(hash: &str) -> GitLogEntry {
        let field = |s: &str| crate::text::Untrusted::from_untrusted_source(s.to_string());
        GitLogEntry {
            hash: field(hash),
            date: field("2026-09-17"),
            author: field("Human"),
            co_authors: None,
            graph: String::new(),
            message: field("a subject"),
        }
    }

    fn commit_detail(hash: &str) -> crate::state_reader::git_ops::GitCommitDetail {
        crate::state_reader::git_ops::GitCommitDetail {
            hash: crate::text::Untrusted::from_untrusted_source(hash.to_string()),
            body: vec![crate::text::Untrusted::from_untrusted_source(
                "a body line".to_string(),
            )],
            stat: crate::state_reader::git_ops::GitDiffStat::default(),
        }
    }

    /// Two commits, `selected` under the cursor, and the pane waiting for `b`.
    fn waiting_for_b(selected: usize) -> ProjectViewCache {
        ProjectViewCache {
            git_entries: vec![log_entry("a"), log_entry("b")],
            git_selected: selected,
            pending_commit_detail: Some("b".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn a_commit_detail_for_an_unselected_hash_is_discarded() {
        let mut cache = waiting_for_b(1);

        cache.apply_loaded_commit_detail("a", Ok(commit_detail("a")));
        assert!(
            cache.git_commit_detail.is_none(),
            "a detail for the UNSELECTED commit must not open the pane"
        );
        assert_eq!(cache.pending_commit_detail.as_deref(), Some("b"));

        cache.apply_loaded_commit_detail("b", Ok(commit_detail("b")));
        assert!(cache.git_commit_detail.is_some());
        assert_eq!(cache.pending_commit_detail, None);
    }

    #[test]
    fn a_commit_whose_row_lost_the_selection_ends_the_waiting() {
        let mut cache = waiting_for_b(0);
        cache.apply_loaded_commit_detail("b", Ok(commit_detail("b")));
        assert!(cache.git_commit_detail.is_none());
        assert_eq!(cache.pending_commit_detail, None);
    }

    #[test]
    fn an_answer_after_the_pane_was_closed_leaves_it_closed() {
        let mut cache = waiting_for_b(1);
        cache.close_git_commit_detail();
        cache.apply_loaded_commit_detail("b", Ok(commit_detail("b")));
        assert!(cache.git_commit_detail.is_none());
    }

    #[test]
    fn a_reloaded_log_keeps_the_selected_commit_and_its_pane() {
        let log = |hashes: &[&str]| hashes.iter().map(|hash| log_entry(hash)).collect();
        let mut cache = ProjectViewCache {
            git_entries: log(&["b", "a"]),
            git_selected: 1,
            ..Default::default()
        };
        cache.open_git_commit_detail(Ok(commit_detail("a")));
        cache.git_commit_scroll = 3;

        cache.show_git_log(log(&["d", "c", "b", "a"]));
        assert_eq!(cache.git_selected, 3, "the cursor follows its commit");
        assert!(cache.git_commit_detail.is_some());
        assert_eq!(cache.git_commit_scroll, 3);

        cache.show_git_log(log(&["d", "c"]));
        assert_eq!(cache.git_selected, 1, "a row that exists");
        assert!(
            cache.git_commit_detail.is_none(),
            "the pane never shows one commit under the name of another"
        );
        cache.show_git_log(Vec::new());
        assert_eq!(cache.git_selected, 0);
    }

    #[test]
    fn opening_and_closing_the_commit_pane_reset_the_scroll_offset() {
        let mut cache = ProjectViewCache {
            git_commit_scroll: 42,
            pending_commit_detail: Some("aaaaaaa".to_string()),
            ..Default::default()
        };

        cache.open_git_commit_detail(Ok(commit_detail("aaaaaaa")));
        assert!(cache.git_commit_detail.is_some());
        assert_eq!(
            cache.git_commit_scroll, 0,
            "a new commit's pane starts at its first line, never at the \
             previous commit's offset"
        );
        assert_eq!(cache.pending_commit_detail, None);

        cache.git_commit_scroll = 17;
        cache.close_git_commit_detail();
        assert!(cache.git_commit_detail.is_none());
        assert_eq!(
            cache.git_commit_scroll, 0,
            "the offset has no meaning while the Option is None, so it is not \
             left holding a stale number for the next open to inherit"
        );
        assert_eq!(cache.pending_commit_detail, None);
    }

    // -----------------------------------------------------------------------
    // Dashboard `/` filter matches parallel-workstream text (261023-05k)
    // -----------------------------------------------------------------------

    /// A dashboard holding a flat control project and the sentriq-shaped
    /// fixture (see `write_sentriq_workstreams_fixture`).
    fn sentriq_filter_ctx(
        td: &tempfile::TempDir,
        now: chrono::DateTime<chrono::Utc>,
    ) -> AppContext {
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(&planning, now);
        let mut ctx = ctx_with_aliases(&["flatproj", "sentriq"]);
        ctx.project_states.insert(
            "sentriq".to_string(),
            crate::state_reader::parse_project_state(&planning),
        );
        ctx
    }

    fn filtered_for(ctx: &mut AppContext, filter: &str) -> Vec<String> {
        ctx.filter_text = filter.to_string();
        ctx.recompute_filtered_aliases();
        ctx.filtered_aliases.clone()
    }

    #[test]
    fn sentriq_dashboard_filter_matches_workstream_milestone_dir_and_focus_phase() {
        let td = tempfile::TempDir::new().unwrap();
        let mut ctx = sentriq_filter_ctx(&td, chrono::Utc::now());
        let cases = [
            ("voice", "dir / milestone name / focus phase name"),
            ("v0.14", "milestone id"),
            ("push-to-talk", "focus phase name"),
            ("PUSH-TO-TALK", "focus phase name, case-insensitive"),
            ("assistant", "workstream directory name only"),
            ("mechanic", "milestone name only"),
            ("p26", "focus phase number"),
            ("v0.13", "milestone id of the unclaimed workstream"),
            ("public beta", "milestone name of the unclaimed workstream"),
            ("play release", "focus phase of the unclaimed workstream"),
        ];
        for (query, source) in cases {
            assert_eq!(
                filtered_for(&mut ctx, query),
                vec!["sentriq".to_string()],
                "/{query} must keep sentriq (exercises: {source})"
            );
        }
    }

    #[test]
    fn sentriq_dashboard_filter_ignores_non_focus_phases_and_keeps_root_matches() {
        let td = tempfile::TempDir::new().unwrap();
        let mut ctx = sentriq_filter_ctx(&td, chrono::Utc::now());
        assert!(
            filtered_for(&mut ctx, "conversation memory").is_empty(),
            "P25 is not the focus phase of any workstream, so its name is not drawn \
             and must not match"
        );
        assert!(filtered_for(&mut ctx, "zz-no-such-text").is_empty());
        assert_eq!(
            filtered_for(&mut ctx, "ram catalog"),
            vec!["sentriq".to_string()],
            "the root phase label still matches"
        );
        assert_eq!(
            filtered_for(&mut ctx, "phase_complete"),
            vec!["sentriq".to_string()],
            "the root status still matches"
        );
    }

    #[test]
    fn sentriq_dashboard_filter_column_forms_apply_workstream_text_to_phase_and_needs_human() {
        let td = tempfile::TempDir::new().unwrap();
        let mut ctx = sentriq_filter_ctx(&td, chrono::Utc::now());
        // The fixture's v0.13 workstream carries a live HANDOFF, which since
        // 261023-05j makes the whole project need a human. Clear every attention
        // signal so the `/h` half of this test controls that input itself.
        {
            let state = ctx.project_states.get_mut("sentriq").unwrap();
            assert!(
                state_has_attention_evidence(state),
                "premise: the fixture's HANDOFF workstream flags the project"
            );
            state.paused = false;
            state.external_job_waiting = false;
            for ws in &mut state.workstreams {
                ws.state.paused = false;
                ws.state.external_job_waiting = false;
            }
        }
        assert_eq!(
            filtered_for(&mut ctx, "v0.14/p"),
            vec!["sentriq".to_string()],
            "workstream lines are drawn in the Phase cell, so /p sees them"
        );
        assert!(
            filtered_for(&mut ctx, "v0.14/n").is_empty(),
            "/n matches the alias only"
        );
        assert!(
            filtered_for(&mut ctx, "v0.14/s").is_empty(),
            "/s matches the root status only"
        );
        assert!(
            filtered_for(&mut ctx, "voice/h").is_empty(),
            "sentriq does not need a human yet"
        );
        pause(&mut ctx, "sentriq");
        assert_eq!(
            filtered_for(&mut ctx, "voice/h"),
            vec!["sentriq".to_string()],
            "term half of /h includes workstream text once the project needs a human"
        );
    }

    #[test]
    fn sentriq_dashboard_filter_matches_a_workstream_hidden_behind_the_line_cap() {
        let td = tempfile::TempDir::new().unwrap();
        let mut ctx = sentriq_filter_ctx(&td, chrono::Utc::now());
        let state = ctx.project_states.get_mut("sentriq").unwrap();
        let v013 = state
            .workstreams
            .iter()
            .find(|w| w.name == "v0-13-public-beta")
            .unwrap()
            .clone();
        let v014 = state
            .workstreams
            .iter()
            .find(|w| w.name == "v0-14-voice-assistant")
            .unwrap()
            .clone();
        // The dashboard draws at most 4 workstream lines (`MAX_WORKSTREAM_LINES`,
        // private to normal.rs). Six entries put v0.14 last, behind `ws +N more`.
        let mut rebuilt = Vec::new();
        for i in 1..=4 {
            let mut copy = v013.clone();
            copy.name = format!("v0-13-copy-{i}");
            rebuilt.push(copy);
        }
        rebuilt.push(v013);
        rebuilt.push(v014);
        assert_eq!(rebuilt.len(), 6);
        state.workstreams = rebuilt;
        for query in ["push-to-talk", "assistant"] {
            assert_eq!(
                filtered_for(&mut ctx, query),
                vec!["sentriq".to_string()],
                "/{query} must match a workstream hidden behind the line cap"
            );
        }
    }

    #[test]
    fn sentriq_dashboard_filter_follows_the_drawn_workstream_line_at_live_and_lapsed_instants() {
        let td = tempfile::TempDir::new().unwrap();
        let now = chrono::Utc::now();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(&planning, now);
        let state = crate::state_reader::parse_project_state(&planning);
        assert!(!state.workstreams.is_empty());
        for t in [now, now + chrono::Duration::hours(5)] {
            for ws in &state.workstreams {
                let line = crate::app::format_workstream_display(ws, t).to_lowercase();
                assert!(
                    workstream_text_matches(&state, &line, t),
                    "the filter must match the drawn line {line:?} for {} at {t}",
                    ws.name
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // adopt_config (quick 261125-kfc)
    // -----------------------------------------------------------------------

    #[test]
    fn adopting_a_registry_tracks_new_aliases_and_forgets_vanished_ones() {
        use crate::config::RegisteredProject;

        let mut ctx = ctx_with_aliases(&["keep", "gone"]);
        ctx.last_refresh
            .insert("gone".to_string(), std::time::Instant::now());
        ctx.owner_digests.insert(
            "gone".to_string(),
            crate::state_reader::owner_items::OwnerDigest::default(),
        );
        ctx.detail_sub_view_per_project
            .insert("gone".to_string(), crate::app::DetailSubView::default());
        // The row of `gone` is selected, and it is the last one on screen.
        ctx.filtered_aliases.sort_by_key(|a| a == "gone");
        let last = ctx.filtered_aliases.len() - 1;
        assert_eq!(ctx.filtered_aliases[last], "gone");
        ctx.table_state.select(Some(last));

        let mut fresh = ctx.config.clone();
        fresh.projects.remove("gone");
        fresh.projects.insert(
            "new".to_string(),
            RegisteredProject {
                path: PathBuf::from("/nonexistent/new"),
                added: "2026-08-01".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        ctx.adopt_config(fresh);

        assert_eq!(ctx.load_phase("new"), crate::loader::LoadPhase::Loading);
        assert!(!ctx.project_states.contains_key("gone"));
        assert!(!ctx.last_refresh.contains_key("gone"));
        assert!(!ctx.owner_digests.contains_key("gone"));
        assert!(!ctx.detail_sub_view_per_project.contains_key("gone"));
        assert_eq!(ctx.filtered_aliases, ["keep", "new"]);
        let selected = ctx.table_state.selected().expect("a row stays selected");
        assert!(selected < ctx.filtered_aliases.len());
        assert!(ctx.needs_redraw);
    }

    #[test]
    fn adopting_a_changed_path_forgets_the_old_project() {
        let mut ctx = ctx_with_aliases(&["keep", "moved"]);
        for alias in ["keep", "moved"] {
            let cache = ctx.view_cache.entry(alias.to_string()).or_default();
            cache.git_entries = vec![log_entry("a")];
            let archive = crate::archive::MilestoneArchive {
                version: "v1.0".to_string(),
                top_level_files: Vec::new(),
                phases: Vec::new(),
            };
            ctx.archive_cache
                .insert(alias.to_string(), "v1.0".to_string(), archive);
            ctx.settle_pending
                .insert(settle_pending::PendingSettle::for_alias_test(alias));
            let changed = ProjectState {
                status: "executing".to_string(),
                ..Default::default()
            };
            ctx.change_tracker
                .detect_changes(alias, &ProjectState::default(), &changed);
            ctx.detail_sub_view_per_project
                .insert(alias.to_string(), crate::app::DetailSubView::Browse);
        }
        ctx.table_state.select(Some(1));
        assert_eq!(ctx.selected_alias().as_deref(), Some("moved"));

        let mut fresh = ctx.config.clone();
        fresh.projects.get_mut("moved").unwrap().path = PathBuf::from("/nonexistent/elsewhere");
        ctx.adopt_config(fresh);

        let settles = |alias| {
            let entries = ctx.settle_pending.entries().iter();
            entries.filter(|entry| entry.alias == alias).count()
        };
        for (alias, kept) in [("keep", true), ("moved", false)] {
            assert_eq!(ctx.view_cache.contains_key(alias), kept, "view of {alias}");
            assert_eq!(
                ctx.archive_cache.has_alias(alias),
                kept,
                "archive of {alias}"
            );
            assert_eq!(settles(alias), usize::from(kept), "settle of {alias}");
            let change = ctx.change_tracker.latest_change(alias);
            assert_eq!(change.is_some(), kept, "change of {alias}");
            assert_eq!(ctx.project_states.contains_key(alias), kept);
            assert_eq!(ctx.detail_sub_view_per_project.contains_key(alias), kept);
        }
        assert_eq!(ctx.load_phase("moved"), crate::loader::LoadPhase::Loading);
        assert_eq!(ctx.selected_alias().as_deref(), Some("moved"));
    }

    /// Adopting a registry reads nothing itself: it asks the loader, and the project is
    /// loading until that answers.
    #[test]
    fn adopting_a_registry_has_the_loader_read_the_new_project() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        let mut ctx = ctx_with_aliases(&[]);
        let mut rx = crate::background::testing::connect(&mut ctx);
        // Reads nothing and names the job it was given.
        let reader = std::sync::Arc::new(|job: &crate::loader::Job| {
            Some(Action::ClipboardCopied {
                outcome: format!("{} {} {:?}", job.alias, job.root.display(), job.kind),
            })
        });
        let tx = ctx.event_tx.clone().unwrap();
        ctx.loads.pool = Some(crate::loader::LoaderPool::spawn(1, reader, tx));
        let mut config = ctx.config.clone();
        config.projects.insert(
            "new".to_string(),
            crate::config::RegisteredProject {
                path: dir.path().to_path_buf(),
                added: "2026-08-01".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        ctx.adopt_config(config);

        assert!(!ctx.project_states.contains_key("new"));
        assert_eq!(ctx.load_phase("new"), crate::loader::LoadPhase::Loading);
        for kind in ["Summary", "Full { initial: true }"] {
            match rx.blocking_recv() {
                Some(Action::ClipboardCopied { outcome }) => {
                    assert_eq!(outcome, format!("new {} {kind}", dir.path().display()));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn adopting_an_empty_registry_clears_the_selection() {
        let mut ctx = ctx_with_aliases(&["only"]);
        ctx.table_state.select(Some(0));
        let mut fresh = ctx.config.clone();
        fresh.projects.clear();
        ctx.adopt_config(fresh);
        assert!(ctx.filtered_aliases.is_empty());
        assert_eq!(ctx.table_state.selected(), None);
    }
}
