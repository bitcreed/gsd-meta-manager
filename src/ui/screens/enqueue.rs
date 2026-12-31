use super::driver_steer::tail_cells;
use super::queue_edit::{self, QueueEdit};
use super::text_prompt::edit_text;
use super::{AppContext, Screen, ScreenAction};
use crate::background::Job;
use crate::state_reader::queue_md;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::time::Instant;

pub struct EnqueueScreen {
    pub alias: String,
}

impl EnqueueScreen {
    pub fn new(alias: String) -> Self {
        Self { alias }
    }
}

const PROMPT: &str = "  Enqueue> ";
const HINT: &str = "  [Tab] suggestions  [Enter] queue  [Esc] cancel";

/// Below this the text also takes the key hint's place; 20 are left at 80 columns.
const MIN_TEXT_CELLS: usize = 20;

const SUGGEST: Job = Job::read("suggest commands").one_at_a_time("Still looking for suggestions");

/// Only if the field is still empty and on screen when the suggestion arrives.
pub(super) fn suggest_first(ctx: &mut AppContext, alias: &str) {
    if !ctx.project_states.contains_key(alias) {
        if let ScreenAction::SetStatusMessage(why) = ctx.not_loaded(alias) {
            ctx.status_message = Some((why, Instant::now()));
        }
        return;
    }
    let _ = suggest(ctx, alias, 1);
}

fn suggest_next(ctx: &mut AppContext, alias: &str) -> ScreenAction {
    suggest(ctx, alias, 0)
}

/// Puts the next suggestion (else the first) into the field; dropped if the field changed or more
/// than `opens` screens opened or closed.
fn suggest(ctx: &mut AppContext, alias: &str, opens: u64) -> ScreenAction {
    if !ctx.config.projects.contains_key(alias) {
        return ScreenAction::None;
    }
    let Some(state) = ctx.project_states.get(alias) else {
        return ctx.not_loaded(alias);
    };
    let look_up = queue_md::suggest_next_commands(state);
    let field = ctx.input_buffer.clone();
    let screens = ctx.background.screen_changes();
    ctx.run_in_background(SUGGEST, move || {
        let suggestions = look_up();
        Box::new(move |ctx| {
            let same_screen = ctx.background.screen_changes() - screens <= opens;
            if same_screen && ctx.input_buffer == field && !suggestions.is_empty() {
                let shown = ctx.suggestion_index;
                ctx.suggestion_index = if suggestions.get(shown) == Some(&field) {
                    (shown + 1) % suggestions.len()
                } else {
                    0
                };
                ctx.input_buffer = suggestions[ctx.suggestion_index].clone();
                ctx.needs_redraw = true;
            }
            ScreenAction::None
        })
    })
}

crate::ui::screens::adjudicate_screen!(
    EnqueueScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Paints its body with `DetailScreen::render_main_only`, and its footer \
     echoes `ctx.input_buffer` — which Tab-completion fills from \
     `queue_md::suggest_next_commands`, a function of the project's parsed \
     `.planning/` state, so the buffer is not always something the operator \
     typed. Fixture states: one per sub-view.",
);

impl Screen for EnqueueScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        if edit_text(&mut ctx.input_buffer, code, modifiers, |_, _| true) {
            ctx.needs_redraw = true;
            return ScreenAction::None;
        }
        match code {
            KeyCode::Enter => {
                let command = ctx.input_buffer.trim().to_owned();
                if command.is_empty() {
                    return ScreenAction::None;
                }
                let done = Some(format!("Queued: {command}"));
                let _ = queue_edit::edit_queue(ctx, &self.alias, QueueEdit::Append(command), done);
                ctx.input_buffer.clear();
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            KeyCode::Tab => suggest_next(ctx, &self.alias),
            KeyCode::Esc => {
                ctx.input_buffer.clear();
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            _ => ScreenAction::None,
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        let [main_area, footer_area] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);

        let detail = super::detail::DetailScreen::new(self.alias.clone());
        detail.render_main_only(frame, main_area, ctx);

        // The command written to `.planning/queue.md` is the raw `ctx.input_buffer`; only the echo
        // is escaped, since `Tab` can fill it from third-party `.planning/` text.
        let prompt = Span::styled(PROMPT, Style::default().add_modifier(Modifier::BOLD));
        let hint = Span::styled(HINT, Style::default().fg(Color::DarkGray));
        let caret = Span::raw("_");
        let room = usize::from(footer_area.width).saturating_sub(prompt.width() + caret.width());
        let beside_hint = room.saturating_sub(hint.width());
        let (room, hint) = if beside_hint < MIN_TEXT_CELLS {
            (room, None)
        } else {
            (beside_hint, Some(hint))
        };
        let typed = String::from(crate::text::render_for_terminal(&ctx.input_buffer));
        // Keep the end of a long command, where typing goes on.
        let mut spans = vec![prompt, Span::raw(tail_cells(&typed, room)), caret];
        spans.extend(hint);
        frame.render_widget(Paragraph::new(Line::from(spans)), footer_area);
    }

    fn captures_text(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn name(&self) -> &str {
        "enqueue"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::testing::{connect, next_done};
    use crate::config::RegisteredProject;
    use crate::ui::screens::tests::ctx_with_aliases;

    const ALIAS: &str = "alpha";

    fn ctx() -> AppContext {
        let mut ctx = ctx_with_aliases(&[ALIAS]);
        ctx.config.projects.insert(
            ALIAS.to_string(),
            RegisteredProject {
                path: "/nonexistent/alpha".into(),
                added: "2026-12-22".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        ctx
    }

    #[tokio::test]
    async fn a_late_suggestion_fills_only_the_empty_field_it_was_asked_for() {
        for (typed, screens, fits) in [("", 1, true), ("x", 1, false), ("", 2, false)] {
            let mut ctx = ctx();
            let mut rx = connect(&mut ctx);
            suggest_first(&mut ctx, ALIAS);
            assert_eq!(ctx.input_buffer, "", "the screen opens empty");
            for _ in 0..screens {
                ctx.background.screens_changed();
            }
            ctx.input_buffer.push_str(typed);
            next_done(&mut rx).await.apply(&mut ctx);
            if fits {
                assert!(
                    ctx.input_buffer.starts_with("/gsd-"),
                    "{}",
                    ctx.input_buffer
                );
            } else {
                assert_eq!(ctx.input_buffer, typed, "{screens} changes");
            }
        }
    }

    #[test]
    fn ctrl_u_empties_the_field_and_another_chord_types_nothing() {
        let mut ctx = ctx();
        let mut screen = EnqueueScreen::new(ALIAS.to_string());
        ctx.input_buffer = "/gsd-quick fix it".to_owned();
        for (key, left) in [
            ('x', "/gsd-quick fix it"),
            ('w', "/gsd-quick fix "),
            ('u', ""),
        ] {
            screen.handle_key(KeyCode::Char(key), KeyModifiers::CONTROL, &mut ctx);
            assert_eq!(ctx.input_buffer, left);
        }
    }

    #[test]
    fn tab_goes_through_the_suggestions() {
        let mut ctx = ctx();
        let mut screen = EnqueueScreen::new(ALIAS.to_string());
        let suggestions = queue_md::suggest_next_commands(&ctx.project_states[ALIAS])();
        assert!(suggestions.len() > 1);
        let mut press = |ctx: &mut AppContext, code, modifiers| {
            screen.handle_key(code, modifiers, ctx);
            ctx.input_buffer.clone()
        };
        for expected in suggestions.iter().chain([&suggestions[0]]) {
            assert_eq!(&press(&mut ctx, KeyCode::Tab, KeyModifiers::NONE), expected);
        }

        ctx.input_buffer = "/gsd-review-backlog 999.1-idea".to_owned();
        ctx.suggestion_index = 1;
        let first = &suggestions[0];
        assert_eq!(&press(&mut ctx, KeyCode::Tab, KeyModifiers::NONE), first);
        for (code, modifiers) in [
            (KeyCode::Char('x'), KeyModifiers::NONE),
            (KeyCode::Backspace, KeyModifiers::NONE),
            (KeyCode::Char('u'), KeyModifiers::CONTROL),
        ] {
            let second = press(&mut ctx, KeyCode::Tab, KeyModifiers::NONE);
            assert_eq!(second, suggestions[1]);
            assert_ne!(press(&mut ctx, code, modifiers), second);
            assert_eq!(&press(&mut ctx, KeyCode::Tab, KeyModifiers::NONE), first);
        }
    }

    #[test]
    fn spaces_alone_are_not_queued() {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        std::fs::create_dir(&planning).unwrap();
        let mut ctx = ctx();
        ctx.config.projects.get_mut(ALIAS).unwrap().path = dir.path().to_path_buf();
        let mut screen = EnqueueScreen::new(ALIAS.to_string());

        screen.handle_key(KeyCode::Char(' '), KeyModifiers::NONE, &mut ctx);
        let action = screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert_eq!(std::fs::read_dir(&planning).unwrap().count(), 0);

        ctx.input_buffer = "  /gsd-progress  ".to_owned();
        let action = screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Pop));
        let queued = queue_md::try_load_queue(&planning).unwrap();
        let commands: Vec<&str> = queued.iter().map(|a| a.command.as_str()).collect();
        assert_eq!(commands, ["/gsd-progress"]);
        let status = &ctx.status_message.as_ref().unwrap().0;
        assert_eq!(status, "Queued: /gsd-progress");
    }

    fn footer(ctx: &AppContext, width: u16) -> String {
        use ratatui::{backend::TestBackend, Terminal};
        let screen = EnqueueScreen::new(ALIAS.to_string());
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        terminal
            .draw(|frame| screen.render(frame, frame.area(), ctx))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..width).map(|x| buffer[(x, 23)].symbol()).collect()
    }

    #[test]
    fn the_end_of_a_long_command_and_the_caret_stay_on_screen() {
        let mut ctx = ctx();
        for part in ["x", "\u{4e16}"] {
            for (width, hint) in [(80, true), (60, false), (40, false)] {
                ctx.input_buffer = part.repeat(117) + "END";
                let row = footer(&ctx, width);
                assert!(row.contains("END_"), "{width}: {row}");
                for key in ["[Enter] queue", "[Esc] cancel"] {
                    assert_eq!(row.contains(key), hint, "{width}: {row}");
                }
                let mut screen = EnqueueScreen::new(ALIAS.to_string());
                screen.handle_key(KeyCode::Backspace, KeyModifiers::NONE, &mut ctx);
                let row = footer(&ctx, width);
                assert!(row.contains("EN_"), "{width}: {row}");
            }
        }
        ctx.input_buffer = "/gsd-progress".to_owned();
        let row = "  Enqueue> /gsd-progress_  [Tab] suggestions  [Enter] queue  [Esc] cancel";
        assert_eq!(footer(&ctx, 120).trim_end(), row);
    }
}
