use super::{AppContext, Screen, ScreenAction};
use crate::background::Job;
use crate::state_reader::{self, queue_md};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub struct EnqueueScreen {
    pub alias: String,
}

impl EnqueueScreen {
    pub fn new(alias: String) -> Self {
        Self { alias }
    }
}

const SUGGEST: Job = Job::read("suggest commands").one_at_a_time("Still looking for suggestions");

/// Fill the empty field of the enqueue screen that is about to be opened for `alias`
/// with the first suggestion, unless the user has typed something or left by the time it
/// arrives.
pub(super) fn suggest_first(ctx: &mut AppContext, alias: &str) {
    // The screen itself is the one change of the stack to expect.
    let _ = suggest(ctx, alias, 1, |_| 0);
}

/// `Tab`: the suggestion after the one shown last.
fn suggest_next(ctx: &mut AppContext, alias: &str) -> ScreenAction {
    suggest(ctx, alias, 0, |shown| shown + 1)
}

/// Look up the suggestions for `alias` and show the one `pick` makes of the last index.
/// The answer is dropped when the field changed since, or when more than `opens` screens
/// were opened or closed: then it is another field.
fn suggest(
    ctx: &mut AppContext,
    alias: &str,
    opens: u64,
    pick: fn(usize) -> usize,
) -> ScreenAction {
    if !ctx.config.projects.contains_key(alias) {
        return ScreenAction::None;
    }
    let Some(state) = ctx.project_states.get(alias) else {
        return ScreenAction::None;
    };
    let look_up = queue_md::suggest_next_commands(state);
    let field = ctx.input_buffer.clone();
    let screens = ctx.background.screen_changes();
    ctx.run_in_background(SUGGEST, move || {
        let suggestions = look_up();
        Box::new(move |ctx| {
            let same_screen = ctx.background.screen_changes() - screens <= opens;
            if same_screen && ctx.input_buffer == field && !suggestions.is_empty() {
                ctx.suggestion_index = pick(ctx.suggestion_index) % suggestions.len();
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
        _modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        match code {
            KeyCode::Enter => {
                if !ctx.input_buffer.is_empty() {
                    if let Some(project) = ctx.config.projects.get(&self.alias) {
                        let planning_dir = project.path.join(".planning");
                        let mut actions = queue_md::load_queue(&planning_dir);
                        actions.push(queue_md::QueuedAction {
                            command: ctx.input_buffer.clone(),
                        });
                        if let Err(e) = queue_md::save_queue(&planning_dir, &actions) {
                            ctx.status_message =
                                Some((format!("Queue error: {}", e), std::time::Instant::now()));
                        } else {
                            ctx.status_message = Some((
                                format!("Queued: {}", ctx.input_buffer),
                                std::time::Instant::now(),
                            ));
                            // Reload project state so queued_actions is updated
                            let new_state = state_reader::parse_project_state(&planning_dir);
                            ctx.project_states.insert(self.alias.clone(), new_state);
                        }
                    }
                    ctx.input_buffer.clear();
                    ctx.needs_redraw = true;
                    ScreenAction::Pop
                } else {
                    ScreenAction::None
                }
            }
            KeyCode::Tab => suggest_next(ctx, &self.alias),
            KeyCode::Esc => {
                ctx.input_buffer.clear();
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            KeyCode::Backspace => {
                ctx.input_buffer.pop();
                ctx.suggestion_index = 0;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Char(c) => {
                ctx.input_buffer.push(c);
                ctx.suggestion_index = 0;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        // The enqueue screen renders over the detail view.
        // We delegate the main area to the detail screen's render but override the footer.
        // For simplicity, we render the detail view content + our enqueue footer.

        let chunks = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
        let footer_area = chunks[1];

        // Render the detail view content in main area
        // We reuse the detail screen rendering by creating a temporary one
        let detail = super::detail::DetailScreen::new(self.alias.clone());
        // Render detail main area only (we handle footer)
        let main_chunks = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
        detail.render_main_only(frame, main_chunks[0], ctx);

        // Enqueue input footer.
        //
        // Read, not queued: the command written to `.planning/queue.md` is
        // `ctx.input_buffer` raw. Only the echo is escaped — and this field is
        // not always something the operator typed, because `Tab` fills it from
        // `queue_md::suggest_next_commands`, a function of the project's parsed
        // `.planning/` state — which is third-party text under SAFE-07 and can
        // carry a raw `ESC` as easily as a `U+202E`.
        //
        // Both halves, through the ONE composition (WR-05). See
        // `crate::ui::tests` for the census that keeps this true.
        let footer = Paragraph::new(Line::from(vec![
            Span::styled("  Enqueue> ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(crate::text::render_for_terminal(&ctx.input_buffer)),
            Span::styled(
                "  [Tab] suggestions  [Enter] queue  [Esc] cancel",
                Style::default().fg(Color::DarkGray),
            ),
        ]));
        frame.render_widget(footer, footer_area);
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
        // What the user does before the suggestion arrives, and whether it still fits.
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
    fn tab_goes_through_the_suggestions() {
        let mut ctx = ctx();
        let mut screen = EnqueueScreen::new(ALIAS.to_string());
        let mut seen = Vec::new();
        for _ in 0..2 {
            screen.handle_key(KeyCode::Tab, KeyModifiers::NONE, &mut ctx);
            seen.push(ctx.input_buffer.clone());
        }
        assert!(seen.iter().all(|command| command.starts_with("/gsd-")));
        assert_ne!(seen[0], seen[1]);
    }
}
