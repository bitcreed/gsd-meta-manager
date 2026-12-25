//! What the one-line text prompts share: the editing keys, the path completion, and the
//! frame, the footer and the way out of the Add and Create prompts.

use super::driver_steer::tail_cells;
use super::{AppContext, ScreenAction};
use crate::background::Job;
use crate::project_creator;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;

/// Apply an editing key to `text`, whose caret is always at the end. Returns whether the
/// key was one.
///
/// A character is appended when `accept` takes it after the present text, Backspace
/// removes one, Ctrl+U clears and Ctrl+W deletes the last word. Another character with
/// only Ctrl or only Alt is a command, not text. With both it is text: Windows reports
/// AltGr that way.
pub(super) fn edit_text(
    text: &mut String,
    code: KeyCode,
    modifiers: KeyModifiers,
    accept: impl Fn(&str, char) -> bool,
) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    match code {
        KeyCode::Backspace => {
            text.pop();
        }
        KeyCode::Char('u' | 'U') if ctrl && !alt => text.clear(),
        KeyCode::Char('w' | 'W') if ctrl && !alt => delete_word(text),
        KeyCode::Char(c) if ctrl == alt && accept(text, c) => text.push(c),
        _ => return false,
    }
    true
}

/// Remove the last word and what separates it from the end. A word ends at white space
/// or at `/`, so one part of a path goes at a time.
fn delete_word(text: &mut String) {
    let separates = |c: char| c.is_whitespace() || c == '/';
    let word_end = text.trim_end_matches(separates).len();
    let word_start = text[..word_end]
        .rfind(separates)
        .and_then(|at| text[at..].chars().next().map(|c| at + c.len_utf8()));
    text.truncate(word_start.unwrap_or(0));
}

/// Leave the prompt: nothing typed and no error stays for the next one.
pub(super) fn leave(ctx: &mut AppContext) -> ScreenAction {
    ctx.input_buffer.clear();
    ctx.error_message = None;
    ctx.needs_redraw = true;
    ScreenAction::Pop
}

const COMPLETE: Job = Job::read("complete path").one_at_a_time("Still completing the path");

/// `Tab` in a path field: complete `ctx.input_buffer` as far as it is certain, and say how
/// many folders match when it is more than one.
pub(super) fn complete_path(ctx: &mut AppContext) -> ScreenAction {
    let typed = ctx.input_buffer.clone();
    let screens = ctx.background.screen_changes();
    ctx.run_in_background(COMPLETE, move || {
        let completion = project_creator::tab_complete_path(&typed);
        Box::new(move |ctx| {
            // Typed on or left: the answer is for another text.
            let same_screen = ctx.background.screen_changes() == screens;
            if !same_screen || ctx.input_buffer != typed {
                return ScreenAction::None;
            }
            let Some(completion) = completion else {
                return ScreenAction::None;
            };
            if ctx.input_buffer != completion.text {
                ctx.input_buffer = completion.text;
                ctx.needs_redraw = true;
            }
            match completion.matches {
                0 | 1 => ScreenAction::None,
                n => ScreenAction::SetStatusMessage(format!("{n} matches")),
            }
        })
    })
}

/// Draw the main area of a prompt screen: an empty frame, because only the top screen is
/// drawn.
pub(super) fn render_empty_main(frame: &mut Frame, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" GSD Manager ");
    frame.render_widget(block, area);
}

/// `note` with the rows it takes at the width of `area`, up to half of its height.
fn with_rows(note: Paragraph<'static>, area: Rect) -> (Paragraph<'static>, u16) {
    let rows = u16::try_from(note.line_count(area.width.max(1))).unwrap_or(u16::MAX);
    (note, rows.min(area.height / 2))
}

/// The live status message for the bottom of `area`, escaped and wrapped, and the rows it
/// takes, up to half of `area`. `None` without one.
pub(crate) fn status_note(ctx: &AppContext, area: Rect) -> Option<(Paragraph<'static>, u16)> {
    let (message, _) = ctx.status_message.as_ref()?;
    let text = String::from(crate::text::render_for_terminal(message));
    Some(with_rows(
        Paragraph::new(text).wrap(Wrap { trim: false }),
        area,
    ))
}

/// Draw the prompt `{label}: {ctx.input_buffer}_` at the bottom of `area` and return what
/// is left above it. A long input shows its end. Below it stands the live error, or else
/// the live status message, on as many rows as it needs, up to half of `area`.
///
/// Only the echo is escaped: what is typed is used as it is. An invisible character in it
/// can still be noticed here.
pub(super) fn render_prompt(frame: &mut Frame, area: Rect, ctx: &AppContext, label: &str) -> Rect {
    let note = super::error_footer(ctx)
        .map(|error| with_rows(error, area))
        .or_else(|| status_note(ctx, area));
    let note_rows = note.as_ref().map_or(0, |(_, rows)| *rows);
    let [above, input, below] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(note_rows),
    ])
    .areas(area);

    let label = Span::raw(format!("{label}: "));
    let room = usize::from(area.width).saturating_sub(label.width() + 1);
    let typed = String::from(crate::text::render_for_terminal(&ctx.input_buffer));
    let line = Line::from(vec![
        label,
        Span::styled(
            tail_cells(&typed, room),
            Style::default().add_modifier(Modifier::UNDERLINED),
        ),
        Span::raw("_"),
    ]);
    frame.render_widget(Paragraph::new(line), input);
    if let Some((note, _)) = note {
        frame.render_widget(note, below);
    }
    above
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::screens::tests::ctx_with_aliases;
    use ratatui::{backend::TestBackend, Terminal};

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const ALT: KeyModifiers = KeyModifiers::ALT;

    /// `text` after `code`, and whether the key did something.
    fn edited(text: &str, code: KeyCode, modifiers: KeyModifiers) -> (String, bool) {
        let mut text = text.to_owned();
        let done = edit_text(&mut text, code, modifiers, |_, c| c != '!');
        (text, done)
    }

    #[test]
    fn the_editing_keys() {
        let key = KeyCode::Char;
        for (text, code, modifiers, after) in [
            ("a", key('b'), NONE, "ab"),
            ("a", key('B'), KeyModifiers::SHIFT, "aB"),
            ("a", key('@'), CTRL | ALT, "a@"),
            ("caf\u{e9}\u{4e16}", KeyCode::Backspace, NONE, "caf\u{e9}"),
            ("", KeyCode::Backspace, NONE, ""),
            ("one two", key('u'), CTRL, ""),
            ("/gsd-quick fix it", key('w'), CTRL, "/gsd-quick fix "),
            ("/gsd-quick fix ", key('w'), CTRL, "/gsd-quick "),
            ("~/projects/foo/", key('w'), CTRL, "~/projects/"),
            ("~/projects/f\u{4e16}o", key('w'), CTRL, "~/projects/"),
            ("one\u{3000}two", key('w'), CTRL, "one\u{3000}"),
            ("one", key('w'), CTRL, ""),
            ("/", key('w'), CTRL, ""),
            ("", key('w'), CTRL, ""),
        ] {
            let expected = (after.to_owned(), true);
            assert_eq!(edited(text, code, modifiers), expected, "{text:?} {code:?}");
        }
    }

    #[test]
    fn other_chords_and_refused_characters_change_nothing() {
        for (code, modifiers) in [
            (KeyCode::Char('x'), CTRL),
            (KeyCode::Char('x'), ALT),
            (KeyCode::Char('u'), ALT),
            (KeyCode::Char('w'), ALT),
            (KeyCode::Char('!'), NONE),
            (KeyCode::Enter, NONE),
            (KeyCode::Left, NONE),
        ] {
            let expected = ("one two".to_owned(), false);
            assert_eq!(edited("one two", code, modifiers), expected, "{code:?}");
        }
    }

    /// Both path fields call this. Without an event channel the job runs at once.
    #[test]
    fn tab_fills_in_what_is_certain_and_counts_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["project-a", "project-b", "project-c", "solo"] {
            std::fs::create_dir(tmp.path().join(name)).unwrap();
        }
        std::fs::write(tmp.path().join("solo.txt"), "").unwrap();
        let path = |name: &str| format!("{}/{name}", tmp.path().display());
        let mut ctx = ctx_with_aliases(&[]);
        for (typed, after, status) in [
            ("p", "project-", Some("3 matches")),
            ("project-", "project-", Some("3 matches")),
            ("s", "solo/", None),
            ("x", "x", None),
        ] {
            ctx.input_buffer = path(typed);
            let shown = match complete_path(&mut ctx) {
                ScreenAction::SetStatusMessage(text) => Some(text),
                ScreenAction::None => None,
                _ => panic!("another action"),
            };
            assert_eq!(ctx.input_buffer, path(after), "{typed}");
            assert_eq!(shown.as_deref(), status, "{typed}");
        }
    }

    /// The prompt drawn at 80 cells and `height` rows.
    fn drawn(ctx: &AppContext, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(80, height)).unwrap();
        terminal
            .draw(|frame| {
                let above = render_prompt(frame, frame.area(), ctx, "Path");
                assert!(above.height < height);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    fn joined(rows: &[String]) -> String {
        let text = rows.join(" ");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_end_of_a_long_input_and_the_caret_stay_visible() {
        let mut ctx = ctx_with_aliases(&[]);
        for part in ["abcdefghi/", "\u{4e16}\u{754c}/"] {
            ctx.input_buffer = part.repeat(200 / part.chars().count()) + "END";
            let row = drawn(&ctx, 24).pop().unwrap();
            assert!(row.starts_with("Path: \u{2026}"), "{row:?}");
            assert!(row.trim_end().ends_with("/END_"), "{row:?}");
        }
        ctx.input_buffer = "short".to_owned();
        assert_eq!(drawn(&ctx, 24)[23].trim_end(), "Path: short_");
    }

    #[test]
    fn an_error_is_whole_below_the_input_and_hides_the_status() {
        let mut ctx = ctx_with_aliases(&[]);
        ctx.input_buffer = "x".repeat(200) + "END";
        ctx.status_message = Some(("a status".to_owned(), std::time::Instant::now()));
        let rows = drawn(&ctx, 24);
        assert!(rows[22].contains("END_"), "{rows:?}");
        assert_eq!(rows[23].trim_end(), "a status");

        let error = "because ".repeat(24) + "it ends.";
        assert_eq!(error.len(), 200);
        ctx.error_message = Some(error.clone());
        let rows = drawn(&ctx, 24);
        assert!(rows[20].contains("END_"), "{rows:?}");
        assert_eq!(joined(&rows[21..]), error);
        // On a low screen the input stays and the error gives way.
        let rows = drawn(&ctx, 2);
        assert!(rows[0].contains("END_"), "{rows:?}");
    }

    #[test]
    fn a_hostile_input_and_a_hostile_error_are_escaped() {
        let mut ctx = ctx_with_aliases(&[]);
        ctx.input_buffer = "in\u{202e}put".to_owned();
        ctx.error_message = Some("err\u{e0041}or\u{1b}[31m".to_owned());
        let text = drawn(&ctx, 24).join("\n");
        for raw in ['\u{202e}', '\u{e0041}', '\u{1b}'] {
            assert!(!text.contains(raw), "{text}");
        }
        for value in [&ctx.input_buffer, ctx.error_message.as_ref().unwrap()] {
            let shown = String::from(crate::text::render_for_terminal(value));
            assert!(text.contains(&shown), "{shown:?} in {text}");
        }
    }
}
