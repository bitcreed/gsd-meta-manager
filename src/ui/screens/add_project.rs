use super::{AppContext, Screen, ScreenAction};
use crate::config;
use crate::registry;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::path::Path;
use std::path::PathBuf;

enum AddPhase {
    Alias,
    Path { alias: String },
}

pub struct AddProjectScreen {
    phase: AddPhase,
}

impl AddProjectScreen {
    pub fn new_alias() -> Self {
        Self {
            phase: AddPhase::Alias,
        }
    }
}

crate::ui::screens::adjudicate_screen!(
    AddProjectScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Draws the alias the operator is typing (`ctx.input_buffer`) and, beside \
     it, `ctx.error_message` — which on this screen is an `AliasRefusal` \
     whose Display embeds the alias it refused. The background is an empty \
     bordered block and draws nothing. Fixture states: the alias field, and \
     the alias field with a real refusal for the hostile identity echoed \
     beside it.",
);

impl Screen for AddProjectScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        _modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        match &self.phase {
            AddPhase::Alias => self.handle_alias_key(code, ctx),
            AddPhase::Path { alias } => {
                let alias = alias.clone();
                self.handle_path_key(code, ctx, &alias)
            }
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        // This screen renders only a footer - the main area shows the normal screen behind
        // Since we're on the stack, the normal screen won't render. We need to render footer only.
        // Actually, for add_project, the old code showed the project list with a footer prompt.
        // The simplest approach: render just the footer area in the last row.
        // The parent NormalScreen is not visible (screen stack renders only top).
        // So we render the project list ourselves + our footer.

        // For simplicity, delegate main rendering to the normal screen pattern
        // but just render the footer prompt.
        let chunks = ratatui::layout::Layout::vertical([
            ratatui::layout::Constraint::Min(0),
            ratatui::layout::Constraint::Length(1),
        ])
        .split(area);

        // Render a minimal project-list block in the main area.
        //
        // This used to say "the old code rendered project_list in the
        // background", citing `src/ui/project_list.rs`. That file was deleted in
        // 21-21 — it had been orphaned from the module tree since `c297631` (the
        // commit that introduced the `Screen` trait and `screens/normal.rs`) and
        // the build never compiled it, so the "old code" being deferred to had
        // not shipped for the whole of its citation's life.
        render_project_list_background(frame, chunks[0], ctx);

        // Footer
        let label = match &self.phase {
            AddPhase::Alias => "Alias",
            AddPhase::Path { .. } => "Path",
        };
        render_input_footer(frame, chunks[1], ctx, label);
    }

    fn captures_text(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn name(&self) -> &str {
        "add_project"
    }
}

impl AddProjectScreen {
    fn handle_alias_key(&mut self, code: KeyCode, ctx: &mut AppContext) -> ScreenAction {
        match code {
            KeyCode::Char(c) => {
                ctx.input_buffer.push(c);
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Backspace => {
                ctx.input_buffer.pop();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Enter => {
                let alias = ctx.input_buffer.trim().to_string();
                if alias.is_empty() {
                    ctx.error_message = Some("Alias cannot be empty.".to_string());
                    ctx.needs_redraw = true;
                    return ScreenAction::None;
                }
                if alias.contains(char::is_whitespace) {
                    ctx.error_message = Some("Alias cannot contain whitespace.".to_string());
                    ctx.needs_redraw = true;
                    return ScreenAction::None;
                }
                if ctx.config.projects.contains_key(&alias) {
                    ctx.error_message = Some(format!(
                        "Alias \"{}\" already exists. Choose a different alias.",
                        alias
                    ));
                    ctx.needs_redraw = true;
                    return ScreenAction::None;
                }
                self.phase = AddPhase::Path { alias };
                ctx.input_buffer.clear();
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Esc => {
                ctx.input_buffer.clear();
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            _ => ScreenAction::None,
        }
    }

    fn handle_path_key(
        &mut self,
        code: KeyCode,
        ctx: &mut AppContext,
        alias: &str,
    ) -> ScreenAction {
        match code {
            KeyCode::Char(c) => {
                ctx.input_buffer.push(c);
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Backspace => {
                ctx.input_buffer.pop();
                ctx.needs_redraw = true;
                ScreenAction::None
            }
            KeyCode::Enter => {
                let path = PathBuf::from(ctx.input_buffer.trim());
                do_add_project(ctx, alias, &path);
                ScreenAction::Pop
            }
            KeyCode::Esc => {
                ctx.input_buffer.clear();
                ctx.error_message = None;
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            _ => ScreenAction::None,
        }
    }
}

fn do_add_project(ctx: &mut AppContext, alias: &str, path: &Path) {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

    // The TUI registration path gets the SAME refusal as the CLI, with the same
    // message (D-17-2). A screen that admitted an alias the command line refuses
    // would be the second registration route, which is how a fourth predicate
    // came to exist in the first place.
    let judged = match registry::Alias::new(alias) {
        Ok(judged) => judged,
        Err(refusal) => {
            ctx.error_message = Some(refusal.to_string());
            ctx.needs_redraw = true;
            return;
        }
    };

    // Applied to `config.json` as it is on disk now, then adopted (quick
    // 261125-kfc): an entry another process added or removed meanwhile is kept,
    // and `adopt_config` loads the new project's state and watches its
    // `.planning/`.
    match config::update_config(&ctx.config_path, |config| {
        registry::add_project(config, &judged, &canonical)
    }) {
        Err(e) => {
            ctx.error_message = Some(format!("Failed to save config: {}", e));
            ctx.needs_redraw = true;
        }
        Ok((fresh, Err(e))) => {
            ctx.adopt_config(fresh);
            ctx.error_message = Some(e.to_string());
            ctx.needs_redraw = true;
        }
        Ok((fresh, Ok(()))) => {
            ctx.adopt_config(fresh);

            ctx.status_message = Some((format!("Added \"{}\"", alias), std::time::Instant::now()));
            ctx.input_buffer.clear();
            ctx.error_message = None;

            ctx.recompute_filtered_aliases();
            if let Some(pos) = ctx.filtered_aliases.iter().position(|a| a == alias) {
                ctx.table_state.select(Some(pos));
            }
            ctx.needs_redraw = true;
        }
    }
}

fn render_project_list_background(frame: &mut Frame, area: Rect, _ctx: &AppContext) {
    use ratatui::widgets::{Block, Borders};

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" GSD Manager ");
    frame.render_widget(block, area);
}

fn render_input_footer(frame: &mut Frame, area: Rect, ctx: &AppContext, label: &str) {
    // The split, at the site: what a HUMAN READS is escaped, what is COMMITTED
    // is raw. `ctx.input_buffer` is still handed to `registry::Alias::new` and
    // to the path canonicaliser byte-for-byte by the key handler above; only the
    // echo changes. An invisible character pasted into this field would
    // otherwise be invisible in the one place the operator could still catch it.
    //
    // Both halves, through the ONE composition (WR-05): a paste can carry a raw
    // `ESC` as easily as a `U+202E`, and `ctx.error_message` is also produced by
    // non-TUI paths. See `crate::ui::tests` for the census that keeps this true.
    let mut spans = vec![
        Span::raw(format!("{}: ", label)),
        Span::styled(
            crate::text::render_for_terminal(&ctx.input_buffer),
            Style::default().add_modifier(Modifier::UNDERLINED),
        ),
        Span::raw("_"),
    ];

    if let Some(err) = &ctx.error_message {
        // `AliasRefusal`'s own Display embeds the alias it refused, so this row
        // carries a value this build did not author. Escaped whole: no
        // invisible-class character may reach a cell whatever part of the
        // sentence it came from.
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            crate::text::render_for_terminal(err),
            Style::default().fg(Color::Red),
        ));
    }

    let line = Line::from(spans);
    frame.render_widget(Paragraph::new(line), area);
}

// State-only tests: no rendering function is called (the src/ui census counts
// rendering call sites per file) and no process is spawned (this file is not on
// the spawn allowlist). Quick 260925-x0v.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::worktree_fixture::fake_linked_worktree;

    #[test]
    fn the_tui_add_route_refuses_a_linked_worktree_naming_the_main() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        let mut app = crate::app::App::new_for_test();
        do_add_project(&mut app.ctx, "agent-x", &worktree);
        assert!(app.ctx.config.projects.is_empty());
        let err = app.ctx.error_message.as_deref().expect("an error is shown");
        assert!(
            err.contains(&main.display().to_string()),
            "error lacks the main path: {err}"
        );
    }

    #[test]
    fn the_add_screen_keeps_an_entry_another_process_added() {
        let tmp = tempfile::tempdir().unwrap();
        let config_path = tmp.path().join("config.json");
        let entry = |dir: &str, added: &str| crate::config::RegisteredProject {
            path: tmp.path().join(dir),
            added: added.to_owned(),
            driver_opt_in: None,
            extra: Default::default(),
        };
        for dir in ["x", "ext", "new"] {
            std::fs::create_dir_all(tmp.path().join(dir).join(".planning")).unwrap();
        }
        let mut seeded = crate::config::Config::new();
        seeded
            .projects
            .insert("x".to_owned(), entry("x", "2026-01-01"));
        crate::config::save_config(&seeded, &config_path).unwrap();

        let mut app = crate::app::App::new(config_path.clone()).unwrap();
        // Another process adds `ext` while this TUI runs.
        seeded
            .projects
            .insert("ext".to_owned(), entry("ext", "2026-02-02"));
        crate::config::save_config(&seeded, &config_path).unwrap();

        do_add_project(&mut app.ctx, "new", &tmp.path().join("new"));

        assert_eq!(app.ctx.error_message, None);
        let on_disk = crate::config::load_config(&config_path).unwrap();
        for config in [&on_disk, &app.ctx.config] {
            let mut keys: Vec<&String> = config.projects.keys().collect();
            keys.sort();
            assert_eq!(keys, ["ext", "new", "x"]);
        }
        assert_eq!(on_disk.projects["ext"].added, "2026-02-02");
        assert!(app.ctx.project_states.contains_key("new"));
        assert!(app.ctx.project_states.contains_key("ext"));
    }
}
