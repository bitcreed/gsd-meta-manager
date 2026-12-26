use super::text_prompt;
use super::{AppContext, Screen, ScreenAction};
use crate::background::Job;
use crate::{project_creator, registry};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::Frame;
use std::path::PathBuf;

enum AddPhase {
    Alias,
    Path { alias: registry::Alias },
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
    "Draws the alias or path the operator is typing (`ctx.input_buffer`) and, below \
     it, `ctx.error_message` — which on this screen can be an `AliasRefusal` \
     whose Display embeds the alias it refused — or, without one, \
     `ctx.status_message`. The background is an empty bordered block and \
     draws nothing. Fixture states: the alias field, the alias field with a \
     real refusal for the hostile identity, and with a status message.",
);

impl Screen for AddProjectScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        if text_prompt::edit_text(&mut ctx.input_buffer, code, modifiers, |_, _| true) {
            ctx.error_message = None;
            ctx.needs_redraw = true;
            return ScreenAction::None;
        }
        if code == KeyCode::Esc {
            return text_prompt::leave(ctx);
        }
        match &self.phase {
            AddPhase::Alias => self.handle_alias_key(code, ctx),
            AddPhase::Path { alias } => handle_path_key(code, ctx, alias),
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        let label = match &self.phase {
            AddPhase::Alias => "Alias",
            AddPhase::Path { .. } => "Path (Tab to complete)",
        };
        let above = text_prompt::render_prompt(frame, area, ctx, label);
        text_prompt::render_empty_main(frame, above);
    }

    fn captures_text(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn shows_error(&self) -> bool {
        true
    }

    /// There is nothing to move to on it.
    fn spot(&self, _ctx: &AppContext) -> Option<String> {
        Some(String::new())
    }

    fn name(&self) -> &str {
        "add_project"
    }
}

impl AddProjectScreen {
    fn handle_alias_key(&mut self, code: KeyCode, ctx: &mut AppContext) -> ScreenAction {
        if code == KeyCode::Enter {
            ctx.needs_redraw = true;
            match judged_alias(ctx) {
                Ok(alias) => {
                    self.phase = AddPhase::Path { alias };
                    ctx.input_buffer.clear();
                    ctx.error_message = None;
                }
                Err(refusal) => ctx.error_message = Some(refusal),
            }
        }
        ScreenAction::None
    }
}

/// The alias in the input field, by the rules of the registry: the path is asked for only
/// when it can be registered.
fn judged_alias(ctx: &AppContext) -> Result<registry::Alias, String> {
    let typed = ctx.input_buffer.trim();
    if typed.is_empty() {
        return Err("Alias cannot be empty.".to_string());
    }
    let alias = registry::Alias::new(typed).map_err(|refusal| refusal.to_string())?;
    if ctx.config.projects.contains_key(alias.as_str()) {
        return Err(format!(
            "Alias \"{typed}\" already exists. Choose a different alias."
        ));
    }
    Ok(alias)
}

fn handle_path_key(code: KeyCode, ctx: &mut AppContext, alias: &registry::Alias) -> ScreenAction {
    match code {
        KeyCode::Tab => text_prompt::complete_path(ctx),
        // `resolve_path` would read an empty field as the current folder.
        KeyCode::Enter if ctx.input_buffer.trim().is_empty() => {
            ctx.error_message = Some("Path cannot be empty.".to_string());
            ctx.needs_redraw = true;
            ScreenAction::None
        }
        KeyCode::Enter => {
            let path = project_creator::resolve_path(&ctx.input_buffer);
            do_add_project(ctx, alias.clone(), path)
        }
        _ => ScreenAction::None,
    }
}

/// Register `path` as `alias`. The prompt closes only when that succeeded; otherwise the
/// error stands below the path as it was typed.
fn do_add_project(ctx: &mut AppContext, alias: registry::Alias, path: PathBuf) -> ScreenAction {
    const ADD: Job = Job::write("add project").one_at_a_time("Still adding the project");

    ctx.error_message = None;
    let name = alias.as_str().to_string();
    ctx.status_message = Some((format!("Adding \"{name}\""), std::time::Instant::now()));
    // Applied to `config.json` as it is on disk now, then adopted (quick
    // 261125-kfc): an entry another process added or removed meanwhile is kept,
    // and the new project's state is loaded and its `.planning/` watched.
    ctx.update_registry(
        ADD,
        move |config| {
            let canonical = path.canonicalize().unwrap_or(path);
            registry::add_project(config, &alias, &canonical)
        },
        move |ctx, ()| {
            ctx.status_message = Some((format!("Added \"{name}\""), std::time::Instant::now()));
            ctx.recompute_filtered_aliases();
            // The field belongs to another prompt by now, and the next key acts on the row
            // the user is on.
            if ctx.background.answer_is_late() {
                return ScreenAction::None;
            }
            ctx.input_buffer.clear();
            if let Some(pos) = ctx.filtered_aliases.iter().position(|a| *a == name) {
                ctx.table_state.select(Some(pos));
            }
            ScreenAction::Pop
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::app::App;
    use crate::background::testing::{connect, next_done};
    use crate::registry::worktree_fixture::fake_linked_worktree;
    use crate::ui::screens::tests::drawn;
    use std::path::Path;

    fn alias(name: &str) -> registry::Alias {
        registry::Alias::new(name).expect("a valid alias")
    }

    fn press(app: &mut App, code: KeyCode) {
        app.update(Action::RawKey(crossterm::event::KeyEvent::new(
            code,
            KeyModifiers::NONE,
        )));
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    /// The frame with every run of white space as one space.
    fn frame(app: &App) -> String {
        let (rows, _) = drawn(app.screen_stack.last().unwrap().as_ref(), &app.ctx);
        let text = rows.join(" ");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// An app with an empty registry in `root`, on the path field for `name`.
    fn on_the_path_field(root: &Path, name: &str) -> App {
        let mut app = App::new(root.join("config.json")).unwrap();
        press(&mut app, KeyCode::Char('a'));
        type_text(&mut app, name);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.top_screen_name(), "add_project");
        assert_eq!(app.ctx.input_buffer, "");
        app
    }

    fn status(app: &App) -> Option<&str> {
        app.ctx.status_message.as_ref().map(|(m, _)| m.as_str())
    }

    #[test]
    fn a_refused_alias_stays_in_the_alias_field() {
        let mut app = App::new_for_test();
        for typed in ["caf\u{e9}", "foo/bar"] {
            press(&mut app, KeyCode::Char('a'));
            type_text(&mut app, typed);
            press(&mut app, KeyCode::Enter);
            let refusal = registry::Alias::new(typed).unwrap_err().to_string();
            assert_eq!(app.ctx.error_message, Some(refusal));
            assert_eq!(app.ctx.input_buffer, typed);
            assert!(frame(&app).contains("Alias: "), "{}", frame(&app));
            assert!(frame(&app).contains("the alias \""), "{}", frame(&app));
            press(&mut app, KeyCode::Esc);
            assert_eq!(app.top_screen_name(), "normal");
        }
    }

    #[tokio::test]
    async fn a_refused_add_keeps_the_path() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("proj/good/.planning")).unwrap();
        let typed = tmp.path().join("proj").display().to_string();
        let mut app = on_the_path_field(tmp.path(), "foo");
        let mut rx = connect(&mut app.ctx);
        type_text(&mut app, &typed);
        press(&mut app, KeyCode::Enter);
        assert_eq!(status(&app), Some("Adding \"foo\""));
        assert!(frame(&app).contains("Adding \"foo\""));

        let done = next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));
        assert_eq!(app.top_screen_name(), "add_project");
        assert_eq!(app.ctx.input_buffer, typed);
        assert!(frame(&app).contains("No .planning/ directory found at"));
        assert!(!frame(&app).contains("Adding"), "{}", frame(&app));

        type_text(&mut app, "/good");
        assert!(!frame(&app).contains("No .planning/"), "{}", frame(&app));
        press(&mut app, KeyCode::Enter);
        let done = next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));
        assert_eq!(app.top_screen_name(), "normal");
        assert_eq!(app.ctx.selected_alias().as_deref(), Some("foo"));
        assert_eq!(status(&app), Some("Added \"foo\""));
        assert_eq!(app.ctx.input_buffer, "");
    }

    #[tokio::test]
    async fn an_answer_after_esc_leaves_the_next_prompt_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("good/.planning")).unwrap();
        for (folder, added) in [("missing", false), ("good", true)] {
            let mut app = on_the_path_field(tmp.path(), "foo");
            let mut rx = connect(&mut app.ctx);
            type_text(&mut app, &tmp.path().join(folder).display().to_string());
            press(&mut app, KeyCode::Enter);
            press(&mut app, KeyCode::Esc);
            press(&mut app, KeyCode::Char('a'));
            type_text(&mut app, "other");

            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
            assert_eq!(app.top_screen_name(), "add_project");
            assert_eq!(app.ctx.input_buffer, "other");
            assert_eq!(app.ctx.config.projects.contains_key("foo"), added);
            assert_eq!(status(&app) == Some("Added \"foo\""), added);
        }
    }

    /// The dashboard has two projects, and the user is on the second one when the third is
    /// added.
    #[tokio::test]
    async fn an_add_that_answers_late_leaves_the_cursor_where_it_is() {
        for left in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            for folder in ["one", "two", "good"] {
                std::fs::create_dir_all(tmp.path().join(folder).join(".planning")).unwrap();
            }
            let mut app = App::new(tmp.path().join("config.json")).unwrap();
            for folder in ["one", "two"] {
                let _ = do_add_project(&mut app.ctx, alias(folder), tmp.path().join(folder));
            }
            assert_eq!(app.ctx.selected_alias().as_deref(), Some("two"));
            press(&mut app, KeyCode::Char('a'));
            type_text(&mut app, "zero");
            press(&mut app, KeyCode::Enter);
            let mut rx = connect(&mut app.ctx);
            type_text(&mut app, &tmp.path().join("good").display().to_string());
            press(&mut app, KeyCode::Enter);
            if left {
                press(&mut app, KeyCode::Esc);
            }

            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
            assert_eq!(app.top_screen_name(), "normal");
            assert_eq!(status(&app), Some("Added \"zero\""));
            let row = if left { "two" } else { "zero" };
            assert_eq!(app.ctx.selected_alias().as_deref(), Some(row));
        }
    }

    #[tokio::test]
    async fn a_second_enter_starts_no_second_add() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("good/.planning")).unwrap();
        let mut app = on_the_path_field(tmp.path(), "foo");
        let mut rx = connect(&mut app.ctx);
        type_text(&mut app, &tmp.path().join("good").display().to_string());
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert_eq!(status(&app), Some("Still adding the project"));

        let done = next_done(&mut rx).await;
        app.update(Action::BackgroundDone(done));
        assert_eq!(app.top_screen_name(), "normal");
        assert_eq!(status(&app), Some("Added \"foo\""));
        assert_eq!(app.ctx.error_message, None);
    }

    #[test]
    fn a_path_from_the_home_folder_is_expanded_and_an_empty_one_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = on_the_path_field(tmp.path(), "foo");
        type_text(&mut app, "  ");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.ctx.error_message.as_deref(),
            Some("Path cannot be empty.")
        );
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Backspace);

        let missing = "~/no-such-folder-of-a-gsdmm-test";
        type_text(&mut app, missing);
        press(&mut app, KeyCode::Enter);
        let expanded = project_creator::resolve_path(missing);
        assert!(expanded.is_absolute() && !expanded.starts_with("~"));
        let error = app.ctx.error_message.as_deref().expect("a refusal");
        assert!(error.contains(&expanded.display().to_string()), "{error}");
        assert_eq!(app.ctx.input_buffer, missing);
    }

    #[test]
    fn tab_completes_the_path() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("projects")).unwrap();
        let mut app = on_the_path_field(tmp.path(), "foo");
        type_text(&mut app, &tmp.path().join("proj").display().to_string());
        press(&mut app, KeyCode::Tab);
        let completed = format!("{}/", tmp.path().join("projects").display());
        assert_eq!(app.ctx.input_buffer, completed);
        assert!(frame(&app).contains("Path (Tab to complete): "));
    }

    #[test]
    fn the_tui_add_route_refuses_a_linked_worktree_naming_the_main() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        let mut app = App::new_for_test();
        let _ = do_add_project(&mut app.ctx, alias("agent-x"), worktree);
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

        let mut app = App::new(config_path.clone()).unwrap();
        // Another process adds `ext` while this TUI runs.
        seeded
            .projects
            .insert("ext".to_owned(), entry("ext", "2026-02-02"));
        crate::config::save_config(&seeded, &config_path).unwrap();

        let mut rx = crate::loader::testing::connect(&mut app);
        let _ = do_add_project(&mut app.ctx, alias("new"), tmp.path().join("new"));

        assert_eq!(app.ctx.error_message, None);
        let on_disk = crate::config::load_config(&config_path).unwrap();
        for config in [&on_disk, &app.ctx.config] {
            let mut keys: Vec<&String> = config.projects.keys().collect();
            keys.sort();
            assert_eq!(keys, ["ext", "new", "x"]);
        }
        assert_eq!(on_disk.projects["ext"].added, "2026-02-02");
        crate::loader::testing::wait_loaded(&mut app, &mut rx, &["new", "ext"]);
    }
}
