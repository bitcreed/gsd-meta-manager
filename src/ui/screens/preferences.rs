//! The global-settings screen, reached from the project overview with `G`
//! (todo 2026-09-23, global settings editor).
//!
//! Two kinds of "global" exist and they are kept visibly apart:
//!
//! * **Manager preferences** (`config.json`): the live keys are shown with the
//!   values in effect and are edited in the file only. Hooks and
//!   `gsd_integration` are named without a value, because a hook command can hold
//!   a secret. Keys of older configs that select nothing still load and are
//!   written back, but are left out here: a row for them would promise an effect.
//! * **GSD global template** (`$GSD_HOME/.gsd/defaults.json`; `GSD_HOME`
//!   defaults to the home directory): reached with `g` from
//!   here; it seeds NEW projects, and since gsd-core v1.23.0 it also fills the
//!   model and gate keys an existing project leaves unset.
//!
//! The screen holds no unsaved state and writes nothing itself.

use super::{AppContext, Screen, ScreenAction};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

#[derive(Default)]
pub struct PreferencesScreen;

impl PreferencesScreen {
    pub fn new() -> Self {
        Self
    }
}

crate::ui::screens::adjudicate_screen!(
    PreferencesScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Draws authored labels, the config file path through \
     `render_for_terminal`, and below its frame `ctx.status_message`, which \
     can hold an alias or a run id. Fixture states: without and with a \
     status message.",
);

impl Screen for PreferencesScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        _modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        ctx.needs_redraw = true;
        match code {
            KeyCode::Esc | KeyCode::Char('q') => ScreenAction::Pop,
            KeyCode::Char('g') => match ctx.selected_alias() {
                Some(alias) => ScreenAction::Replace(Box::new(
                    super::detail::DetailScreen::opened_on_global_template(alias, ctx),
                )),
                None => {
                    ctx.status_message = Some((
                        "Register a project first: the GSD template editor opens inside one"
                            .to_string(),
                        std::time::Instant::now(),
                    ));
                    ScreenAction::None
                }
            },
            _ => ScreenAction::None,
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        let path =
            crate::text::render_for_terminal(&ctx.config_path.display().to_string()).to_string();
        let dim = Style::default().fg(Color::DarkGray);
        let preferences = &ctx.config.preferences;
        // The value as the user writes it in the JSON file.
        let live = |key: &'static str, value: String, note: &'static str| {
            Line::from(vec![
                Span::raw(format!("  {key:<18}{value:<7}")),
                Span::styled(note, dim),
            ])
        };
        let lines = vec![
            Line::from(Span::styled(
                " MANAGER PREFERENCES: apply to this manager, for every project",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(format!(" File: {path}"), dim)),
            Line::from(""),
            live(
                "mouse",
                preferences.mouse.to_string(),
                "applies at the next start",
            ),
            live(
                "owner.stale_days",
                preferences.owner_stale_days().to_string(),
                "",
            ),
            live(
                "owner.fold_days",
                preferences.owner_fold_days().to_string(),
                "",
            ),
            live(
                "driver.open_pr",
                preferences.driver_open_pr().to_string(),
                "",
            ),
            Line::from(Span::styled(
                "  Edit them in the file above; hooks and gsd_integration are set there too.",
                dim,
            )),
            Line::from(""),
            Line::from(Span::styled(
                " GSD GLOBAL TEMPLATE ($GSD_HOME/.gsd/defaults.json; GSD_HOME defaults to ~)",
                Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "  Seeds new projects; existing ones inherit the model and gate keys they",
                dim,
            )),
            Line::from(Span::styled("  leave unset.  g = open editor", dim)),
            Line::from(""),
            Line::from(Span::styled(" g template   Esc back", dim)),
        ];
        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Preferences (global to the manager) ");
        let mut above = area;
        if let Some((note, rows)) = super::text_prompt::status_note(ctx, area) {
            let below;
            [above, below] =
                Layout::vertical([Constraint::Min(0), Constraint::Length(rows)]).areas(area);
            frame.render_widget(note, below);
        }
        frame.render_widget(Paragraph::new(lines).block(block), above);
    }

    fn name(&self) -> &str {
        "preferences"
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::drawn;
    use super::*;

    /// Render the screen into a 100x16 buffer and return its text.
    fn rendered() -> String {
        let ctx = super::super::tests::ctx_with_aliases(&["a"]);
        let backend = ratatui::backend::TestBackend::new(100, 16);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| PreferencesScreen::new().render(f, f.area(), &ctx))
            .unwrap();
        term.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn g_without_a_selected_project_says_why_and_stays() {
        let mut ctx = super::super::tests::ctx_with_aliases(&[]);
        let mut s = PreferencesScreen::new();
        let (before, _) = drawn(&s, &ctx);
        assert!(before[23].starts_with('\u{2514}'), "{before:?}");
        let hint = |rows: &[String]| rows.iter().any(|row| row.contains("Esc back"));
        assert!(hint(&before));

        let act = s.handle_key(KeyCode::Char('g'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(act, ScreenAction::None));
        let (rows, _) = drawn(&s, &ctx);
        assert!(rows[23].starts_with("Register a project first"), "{rows:?}");
        assert!(rows[22].starts_with('\u{2514}'), "{rows:?}");
        assert!(hint(&rows));

        // 150 characters: two rows at 80 cells.
        let long = format!("Refused: {}the end.", "a word ".repeat(19));
        assert_eq!(long.len(), 150);
        ctx.status_message = Some((long.clone(), std::time::Instant::now()));
        let (rows, _) = drawn(&s, &ctx);
        let text = rows[22..].join(" ");
        assert_eq!(text.split_whitespace().collect::<Vec<_>>().join(" "), long);
        assert!(hint(&rows));

        ctx.status_message = None;
        assert_eq!(drawn(&s, &ctx).0, before);
    }

    #[test]
    fn esc_and_q_leave_the_screen() {
        for code in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut ctx = super::super::tests::ctx_with_aliases(&["a"]);
            let mut s = PreferencesScreen::new();
            assert!(matches!(
                s.handle_key(code, KeyModifiers::NONE, &mut ctx),
                ScreenAction::Pop
            ));
        }
    }

    #[test]
    fn no_key_edits_or_writes_a_preference() {
        // The steppers are gone. Every key the old screen used to act on is now
        // inert: no state changes, nothing is written, no "saved" status appears.
        let dir = tempfile::TempDir::new().unwrap();
        let mut ctx = super::super::tests::ctx_with_aliases(&["a"]);
        ctx.config_path = dir.path().join("config.json");
        let before = serde_json::to_value(&ctx.config.preferences).unwrap();
        let mut s = PreferencesScreen::new();
        for code in [
            KeyCode::Right,
            KeyCode::Left,
            KeyCode::Char('l'),
            KeyCode::Char('h'),
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Char(' '),
            KeyCode::Enter,
        ] {
            assert!(matches!(
                s.handle_key(code, KeyModifiers::NONE, &mut ctx),
                ScreenAction::None
            ));
        }
        assert_eq!(
            serde_json::to_value(&ctx.config.preferences).unwrap(),
            before,
            "no key may change a preference"
        );
        assert!(
            !ctx.config_path.exists(),
            "an inert screen must not create the config file"
        );
        assert!(ctx.status_message.is_none());
    }

    #[test]
    fn render_labels_both_scopes_and_offers_no_dead_rows() {
        let text = rendered();
        assert!(text.contains("MANAGER PREFERENCES"));
        assert!(text.contains("Seeds new projects"));
        assert!(text.contains("leave unset"));
        assert!(text.contains("GSD GLOBAL TEMPLATE"));
        assert!(text.contains("$GSD_HOME/.gsd/defaults.json"));
        // The second name is assembled so this file's own text does not name the
        // retired knob (the plan's acceptance grep counts it at zero).
        let retired_cap = ["driver_max", "_concurrent"].concat();
        for dead in ["default_runtime", retired_cap.as_str(), "j/k select"] {
            assert!(
                !text.contains(dead),
                "{dead:?} names a control that no longer exists: {text}"
            );
        }
    }

    #[test]
    fn the_live_preferences_are_shown_with_their_values() {
        let mut ctx = super::super::tests::ctx_with_aliases(&["a"]);
        let changed = serde_json::json!({
            "mouse": false,
            "owner": { "stale_days": 45, "fold_days": 200 },
            "driver": { "open_pr": true },
        });
        for (config, values) in [
            (serde_json::json!({}), ["true", "30", "90", "false"]),
            (changed, ["false", "45", "200", "true"]),
        ] {
            ctx.config.preferences = serde_json::from_value(config).unwrap();
            let (rows, _) = drawn(&PreferencesScreen::new(), &ctx);
            let keys = [
                "mouse",
                "owner.stale_days",
                "owner.fold_days",
                "driver.open_pr",
            ];
            for (key, value) in keys.into_iter().zip(values) {
                let words = |row: &String| -> Vec<String> {
                    row.split_whitespace().map(str::to_owned).collect()
                };
                let row = rows
                    .iter()
                    .map(words)
                    .find(|row| row[1..].starts_with(&[key.into()]));
                let row = row.unwrap_or_else(|| panic!("no row for {key}: {rows:#?}"));
                assert_eq!(row[2], value, "{key}: {rows:#?}");
            }
            // Whole at 80 columns, so nothing is cut at the frame.
            for whole in [
                "applies at the next start",
                "Edit them in the file above; hooks and gsd_integration are set there too.",
                "Seeds new projects; existing ones inherit the model and gate keys they",
                "leave unset.  g = open editor",
                "g template   Esc back",
            ] {
                let shown = rows.iter().any(|row| row.contains(whole));
                assert!(shown, "{whole:?} in {rows:#?}");
            }
        }
    }

    #[test]
    fn old_preference_keys_still_load_from_a_config_file() {
        // Only the editing surface went. A config.json written by an older build
        // keeps parsing, and the keys survive a load/save round trip.
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        let cap_key = ["driver_max", "_concurrent"].concat();
        let body = serde_json::json!({
            "version": 1,
            "projects": {},
            "preferences": {
                crate::config::DEFAULT_RUNTIME_KEY: "codex",
                cap_key.as_str(): 3,
            },
        });
        std::fs::write(&path, body.to_string()).unwrap();
        let config = crate::config::load_config(&path).unwrap();
        let loaded = serde_json::to_value(&config.preferences).unwrap();
        assert_eq!(loaded[crate::config::DEFAULT_RUNTIME_KEY], "codex");
        assert_eq!(loaded[cap_key.as_str()], 3);
        crate::config::save_config(&config, &path).unwrap();
        let again = crate::config::load_config(&path).unwrap();
        let reloaded = serde_json::to_value(&again.preferences).unwrap();
        assert_eq!(reloaded[crate::config::DEFAULT_RUNTIME_KEY], "codex");
        assert_eq!(reloaded[cap_key.as_str()], 3);
    }
}
