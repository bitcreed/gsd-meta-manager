//! `a` on the Config tab: the selected value, or its unset state, for every registered
//! project.
//!
//! [`open`] looks at every project in the background and then asks. Yes applies the edit
//! in the background too. Both go through [`crate::config_apply`], which the `config`
//! command shares.

use super::confirm_popup::{self, ConfirmOutcome, ConfirmPopup};
use super::{file_views, AppContext, Screen, ScreenAction};
use crate::background::Job;
use crate::config_apply::{apply_to_project, ConfigEdit, Counts, Outcome, Report, Target};
use crate::ui::mouse::MouseInput;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

/// Takes its turn after the saves, so it sees one that is still under way.
const LOOK: Job = Job::read_in_order("look at all configs")
    .one_at_a_time("Still looking at the projects")
    .answers_in_place("Looking at the projects");
const APPLY: Job = Job::write("apply config to all projects");

/// The popup cannot be confirmed when it is cut off, so what it names is kept short.
const VALUE_CELLS: usize = 60;
const ALIAS_CELLS: usize = 30;
const ALIASES_NAMED: usize = 3;

/// The key: look what `edit` would do in every registered project, then ask, or say why
/// there is nothing to ask. `alias` is the project whose tab is open.
pub(super) fn open(ctx: &mut AppContext, alias: &str, edit: ConfigEdit) -> ScreenAction {
    if let Some(refusal) = edit.refusal_for_many() {
        return ScreenAction::SetStatusMessage(refusal);
    }
    let targets: Vec<Target> = crate::registry::list_projects(&ctx.config)
        .into_iter()
        .map(|(alias, project)| Target {
            label: alias.clone(),
            root: project.path.clone(),
        })
        .collect();
    let alias = alias.to_owned();
    ctx.run_in_background(LOOK, move || {
        let reports: Vec<Report> = targets
            .iter()
            .map(|target| apply_to_project(&edit, target, true))
            .collect();
        Box::new(move |_| {
            if Counts::of(&reports).changed == 0 {
                return ScreenAction::SetStatusMessage(format!(
                    "Nothing to change. {}",
                    summary(&edit, &reports)
                ));
            }
            let screen = ConfigApplyScreen::new(alias, edit, targets, &reports);
            ScreenAction::Push(Box::new(screen))
        })
    })
}

/// The edit, the counts, every failing project and the reason of the first.
fn summary(edit: &ConfigEdit, reports: &[Report]) -> String {
    let counts = Counts::of(reports);
    let mut text = format!(
        "{} {}: {} changed, {} unchanged, {} failed",
        cut(&edit.shown_key(), VALUE_CELLS),
        cut(&edit.shown_value(), VALUE_CELLS),
        counts.changed,
        counts.unchanged,
        counts.failed
    );
    let mut reasons = reports.iter().filter_map(|report| match &report.outcome {
        Outcome::Failed(reason) => Some((report.label.as_str(), reason)),
        _ => None,
    });
    if let Some((first, reason)) = reasons.next() {
        let others: String = reasons.map(|(label, _)| format!(", {label}")).collect();
        text.push_str(&format!(": {first}{others} ({first}: {reason})"));
    }
    text
}

/// At most `cells` characters of a text that is escaped already.
fn cut(text: &str, cells: usize) -> String {
    if text.chars().count() <= cells {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(cells - 1).collect();
    cut.push('…');
    cut
}

pub struct ConfigApplyScreen {
    alias: String,
    edit: ConfigEdit,
    targets: Vec<Target>,
    counts: Counts,
    /// The projects that cannot be changed, as shown.
    failing: Vec<String>,
    popup: ConfirmPopup,
}

impl ConfigApplyScreen {
    /// `reports` are what a dry run said about `targets`.
    pub fn new(alias: String, edit: ConfigEdit, targets: Vec<Target>, reports: &[Report]) -> Self {
        let failing = reports
            .iter()
            .filter(|report| matches!(report.outcome, Outcome::Failed(_)))
            .map(|report| report.label.clone())
            .collect();
        Self {
            alias,
            edit,
            targets,
            counts: Counts::of(reports),
            failing,
            popup: ConfirmPopup::default(),
        }
    }

    fn body(&self) -> Vec<Line<'static>> {
        let key = cut(&self.edit.shown_key(), VALUE_CELLS);
        let what = if self.edit.is_unset() {
            format!("Unset {key}")
        } else {
            let value = cut(&self.edit.shown_value(), VALUE_CELLS);
            format!("Set {key} to {value}")
        };
        let (change, all) = (self.counts.changed, self.targets.len());
        let mut body = vec![Line::from(Span::styled(
            format!("{what} in {change} of {all} registered projects?"),
            Style::default().add_modifier(Modifier::BOLD),
        ))];
        if self.counts.unchanged > 0 {
            let same = self.counts.unchanged;
            let need = if same == 1 { "needs" } else { "need" };
            body.push(Line::from(format!("{same} {need} no change.")));
        }
        if !self.failing.is_empty() {
            let mut named: Vec<String> = self
                .failing
                .iter()
                .take(ALIASES_NAMED)
                .map(|label| cut(label, ALIAS_CELLS))
                .collect();
            if self.failing.len() > ALIASES_NAMED {
                named.push(format!("and {} more", self.failing.len() - ALIASES_NAMED));
            }
            body.push(Line::from(format!(
                "{} cannot be changed: {}.",
                self.failing.len(),
                named.join(", ")
            )));
        }
        body.push(Line::from(""));
        body.push(Line::from(
            "gsd-tools changes each project's .planning/config.json. Nothing is committed.",
        ));
        body
    }

    /// Apply the edit to every project, also to those that failed or had it when the popup
    /// opened: what is on disk now counts.
    fn apply(&self, ctx: &mut AppContext) {
        ctx.status_message = Some((
            format!(
                "Applying {} to all projects",
                cut(&self.edit.shown_key(), VALUE_CELLS)
            ),
            std::time::Instant::now(),
        ));
        let (edit, targets) = (self.edit.clone(), self.targets.clone());
        let _ = ctx.run_in_background(APPLY, move || {
            let reports: Vec<Report> = targets
                .iter()
                .map(|target| apply_to_project(&edit, target, false))
                .collect();
            Box::new(move |ctx| {
                for (target, report) in targets.iter().zip(&reports) {
                    let loaded = ctx
                        .view_cache
                        .get(&target.label)
                        .is_some_and(|cache| cache.defaults_config.is_some());
                    if loaded && report.outcome == Outcome::Changed {
                        file_views::open_settings(ctx, &target.label, None);
                    }
                }
                ctx.status_message = Some((summary(&edit, &reports), std::time::Instant::now()));
                ctx.needs_redraw = true;
                ScreenAction::None
            })
        });
    }
}

crate::ui::screens::adjudicate_screen!(
    ConfigApplyScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Paints its body with `DetailScreen::render_main_only`, and its popup draws a config \
     key and value read from a project's `.planning/config.json` and the aliases of the \
     projects that cannot be changed. Fixture states: one per sub-view.",
);

impl Screen for ConfigApplyScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        _modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        ctx.needs_redraw = true;
        match self.popup.on_key(code) {
            ConfirmOutcome::Confirm => {
                self.apply(ctx);
                ScreenAction::Pop
            }
            ConfirmOutcome::Cancel => ScreenAction::Pop,
            ConfirmOutcome::Pending => ScreenAction::None,
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        let detail = super::detail::DetailScreen::new(self.alias.clone());
        detail.render_main_only(frame, area, ctx);
        confirm_popup::dim_background(frame, area);
        self.popup.record(confirm_popup::render_confirm_popup(
            frame,
            area,
            "Apply to all projects",
            self.body(),
            Color::Yellow,
            self.popup.focus,
        ));
    }

    fn handle_mouse(&mut self, input: MouseInput, ctx: &mut AppContext) -> ScreenAction {
        confirm_popup::click_as_key(&self.popup, input).map_or(ScreenAction::None, |code| {
            self.handle_key(code, KeyModifiers::NONE, ctx)
        })
    }

    fn name(&self) -> &str {
        "config_apply_confirm"
    }
}

// The fake gsd-tools is a shell script, and gsd-tools runs nowhere else.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::app::{App, DetailSubView};
    use crate::background::testing::{connect, next_done};
    use crate::state_reader::config_json::parse_gsd_config;
    use crate::state_reader::queue_md::GsdToolsCmd;
    use crate::ui::screens::detail::{select_config_row, DetailScreen};
    use crate::ui::screens::owner_actions::force_launcher;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;
    use tokio::sync::mpsc::UnboundedReceiver;

    /// A gsd-tools that notes its arguments in `argv.log`, runs `first`, and stores
    /// `after.json`, all in its working directory.
    fn fake(first: &str) -> GsdToolsCmd {
        GsdToolsCmd {
            program: "sh".to_owned(),
            prefix_args: vec![
                "-c".to_owned(),
                r#"first=$1; shift; echo "$*" >> argv.log; eval "$first"
                   cp after.json .planning/config.json"#
                    .to_owned(),
                "gsd-tools".to_owned(),
                first.to_owned(),
            ],
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        ctx: AppContext,
        detail: DetailScreen,
    }

    impl Fixture {
        /// Projects with these configs, where a none has no `config.json`. The Config tab
        /// of the first, `open`, is on screen.
        fn new(projects: &[(&str, Option<&str>)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_owned();
            let aliases: Vec<&str> = projects.iter().map(|(alias, _)| *alias).collect();
            let mut ctx = crate::ui::screens::tests::ctx_with_aliases(&aliases);
            for (alias, config) in projects {
                let project = root.join(alias);
                std::fs::create_dir_all(project.join(".planning")).unwrap();
                if let Some(config) = config {
                    std::fs::write(project.join(".planning/config.json"), config).unwrap();
                }
                ctx.config.projects.get_mut(*alias).unwrap().path = project;
            }
            let (open, config) = projects[0];
            ctx.detail_sub_view_per_project
                .insert(open.to_owned(), DetailSubView::Defaults);
            let cache = ctx.view_cache.entry(open.to_owned()).or_default();
            cache.defaults_config = parse_gsd_config(config.unwrap());
            force_launcher(Some(fake("")));
            Self {
                _dir: dir,
                root,
                ctx,
                detail: DetailScreen::new(open.to_owned()),
            }
        }

        /// What gsd-tools will leave in the project.
        fn will_store(&self, alias: &str, config: &str) {
            std::fs::write(self.root.join(alias).join("after.json"), config).unwrap();
        }

        fn select(&mut self, key: &str) {
            let cache = self.ctx.view_cache.get_mut("open").unwrap();
            select_config_row(cache, key);
        }

        fn press_a(&mut self) -> ScreenAction {
            self.detail
                .handle_key(KeyCode::Char('a'), KeyModifiers::NONE, &mut self.ctx)
        }

        /// `a` on the row `key`, which has to ask.
        fn popup(&mut self, key: &str) -> Box<dyn Screen> {
            self.select(key);
            pushed(self.press_a())
        }

        /// `a` on the row `key`, which has to answer in the status line.
        fn status(&mut self, key: &str) -> String {
            self.select(key);
            match self.press_a() {
                ScreenAction::SetStatusMessage(text) => text,
                _ => panic!("no status message for {key}"),
            }
        }

        fn shown_status(&self) -> &str {
            let status = self.ctx.status_message.as_ref();
            status.map(|(text, _)| text.as_str()).unwrap_or_default()
        }

        fn text(&self, screen: &dyn Screen, width: u16, height: u16) -> String {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| screen.render(frame, frame.area(), &self.ctx))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row = |y| (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            (0..height).map(row).collect::<Vec<String>>().join("\n")
        }

        fn config(&self, alias: &str) -> String {
            std::fs::read_to_string(self.root.join(alias).join(".planning/config.json")).unwrap()
        }

        /// The gsd-tools calls in all projects.
        fn calls(&self) -> Vec<String> {
            let mut projects: Vec<_> = self.ctx.config.projects.keys().collect();
            projects.sort();
            projects
                .into_iter()
                .filter_map(|alias| {
                    let log = std::fs::read_to_string(self.root.join(alias).join("argv.log"));
                    log.ok().map(|log| format!("{alias}: {}", log.trim_end()))
                })
                .collect()
        }
    }

    fn pushed(action: ScreenAction) -> Box<dyn Screen> {
        match action {
            ScreenAction::Push(screen) => screen,
            ScreenAction::SetStatusMessage(text) => panic!("no popup: {text}"),
            _ => panic!("no popup"),
        }
    }

    const OFF: &str = r#"{"commit_docs":false}"#;
    const ON: &str = r#"{"commit_docs":true}"#;

    /// One project that has the value of the open tab, one that differs, and one without a
    /// config.
    fn three() -> Fixture {
        let fixture = Fixture::new(&[("open", Some(OFF)), ("differs", Some(ON)), ("bare", None)]);
        fixture.will_store("differs", OFF);
        fixture
    }

    #[test]
    fn the_popup_says_what_will_happen_and_only_yes_does_it() {
        for code in [KeyCode::Enter, KeyCode::Esc, KeyCode::Char('n')] {
            let mut fixture = three();
            let mut popup = fixture.popup("commit_docs");
            let text = fixture.text(popup.as_ref(), 100, 30);
            for part in [
                "commit_docs",
                "to false",
                "1 of 3",
                "1 cannot be changed: bare",
            ] {
                assert!(text.contains(part), "{part}:\n{text}");
            }
            let action = popup.handle_key(code, KeyModifiers::NONE, &mut fixture.ctx);
            assert!(matches!(action, ScreenAction::Pop));
            assert_eq!(fixture.calls(), Vec::<String>::new());
            assert_eq!(fixture.config("differs"), ON);
        }

        let mut fixture = three();
        let mut popup = fixture.popup("commit_docs");
        fixture.text(popup.as_ref(), 100, 30);
        let action = popup.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut fixture.ctx);
        assert!(matches!(action, ScreenAction::Pop));
        assert_eq!(fixture.calls(), ["differs: config-set commit_docs false"]);
        assert_eq!(fixture.config("differs"), OFF);
        let status = fixture.shown_status();
        assert!(
            status.starts_with("commit_docs false: 1 changed, 1 unchanged, 1 failed: bare ("),
            "{status}"
        );
        assert!(!fixture.root.join("bare/.planning/config.json").exists());
    }

    #[test]
    fn an_unset_row_unsets_the_key_everywhere() {
        let mut fixture = Fixture::new(&[("open", Some("{}")), ("differs", Some(ON))]);
        fixture.will_store("differs", "{}");
        let mut popup = fixture.popup("commit_docs");
        let text = fixture.text(popup.as_ref(), 100, 30);
        assert!(text.contains("Unset commit_docs in 1 of 2"), "{text}");
        popup.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut fixture.ctx);
        assert_eq!(fixture.calls(), ["differs: config-set commit_docs null"]);
        assert_eq!(
            fixture.shown_status(),
            "commit_docs (unset): 1 changed, 1 unchanged, 0 failed"
        );
    }

    /// The tab of a changed project shows what is on disk now.
    #[test]
    fn a_config_tab_that_was_open_before_is_read_again() {
        let mut fixture = three();
        let cache = fixture.ctx.view_cache.entry("differs".to_owned());
        cache.or_default().defaults_config = parse_gsd_config(ON);
        let mut popup = fixture.popup("commit_docs");
        popup.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut fixture.ctx);
        let config = fixture.ctx.view_cache["differs"].defaults_config.as_ref();
        assert_eq!(config.unwrap().commit_docs, Some(false));
        assert!(!fixture.ctx.view_cache.contains_key("bare"));
    }

    #[test]
    fn without_anything_to_change_nothing_is_asked() {
        let mut fixture = Fixture::new(&[("open", Some(OFF)), ("same", Some(OFF))]);
        let status = fixture.status("commit_docs");
        assert!(status.starts_with("Nothing to change."), "{status}");
        assert!(status.contains("2 unchanged"), "{status}");
    }

    #[test]
    fn an_unset_allowlist_is_not_spread() {
        let locked = r#"{"capabilities":{"strict_known_registries":[]}}"#;
        let mut fixture = Fixture::new(&[("open", Some("{}")), ("locked", Some(locked))]);
        let status = fixture.status("capabilities.strict_known_registries");
        assert!(status.contains("config unset"), "{status}");
        assert_eq!(fixture.config("locked"), locked);
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }

    #[test]
    fn an_api_key_row_is_refused_without_its_value() {
        let secret = r#"{"brave_search":"sk-canary"}"#;
        let mut fixture = Fixture::new(&[("open", Some(secret)), ("other", Some("{}"))]);
        let status = fixture.status("brave_search");
        assert!(status.contains("brave_search"), "{status}");
        assert!(!status.contains("canary"), "{status}");
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }

    #[test]
    fn nothing_happens_while_a_chooser_is_open_or_the_row_is_hidden() {
        let mut fixture = three();
        fixture.select("commit_docs");
        fixture
            .detail
            .handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut fixture.ctx);
        let cache = fixture.ctx.view_cache.get_mut("open").unwrap();
        assert!(cache.defaults_editing.is_some());
        assert!(matches!(fixture.press_a(), ScreenAction::None));

        let mut fixture = three();
        fixture.select("commit_docs");
        let cache = fixture.ctx.view_cache.get_mut("open").unwrap();
        cache.defaults_filter = "response_language".to_owned();
        assert!(matches!(fixture.press_a(), ScreenAction::None));
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_screen_waits_for_neither_the_look_nor_the_change() {
        let mut fixture = three();
        fixture.select("commit_docs");
        let mut rx = connect(&mut fixture.ctx);
        assert!(matches!(fixture.press_a(), ScreenAction::None));
        assert!(fixture.ctx.background.is_running(LOOK));
        let mut popup = pushed(next_done(&mut rx).await.apply(&mut fixture.ctx));

        // gsd-tools ends only once the test lets it. The launcher is forced per thread, so
        // that has to happen on the one that writes.
        let _ = fixture
            .ctx
            .run_in_background(Job::write("force the launcher"), || {
                force_launcher(Some(fake("until [ -e go ]; do sleep 0.05; done")));
                Box::new(|_| ScreenAction::None)
            });
        next_done(&mut rx).await.apply(&mut fixture.ctx);
        let action = popup.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut fixture.ctx);
        assert!(matches!(action, ScreenAction::Pop));
        assert_eq!(
            fixture.shown_status(),
            "Applying commit_docs to all projects"
        );
        assert_eq!(fixture.config("differs"), ON);
        std::fs::write(fixture.root.join("differs/go"), "").unwrap();
        next_done(&mut rx).await.apply(&mut fixture.ctx);
        assert!(fixture.shown_status().contains("1 changed"));
        assert_eq!(fixture.config("differs"), OFF);
    }

    /// The Config tab of `open` in an `App`, on the row `key`, with the folder of the
    /// projects. The open project has a value for a text row, too.
    fn app_on(key: &str) -> (App, UnboundedReceiver<Action>, tempfile::TempDir) {
        let config = r#"{"commit_docs":false,"response_language":"en"}"#;
        let mut fixture = Fixture::new(&[("open", Some(config)), ("differs", Some(ON))]);
        fixture.will_store("differs", OFF);
        fixture.select(key);
        let mut app = App::new_for_test();
        app.ctx = fixture.ctx;
        app.screen_stack.push(Box::new(fixture.detail));
        let rx = connect(&mut app.ctx);
        (app, rx, fixture._dir)
    }

    fn press(app: &mut App, keys: &[KeyCode]) {
        for code in keys {
            let key = crossterm::event::KeyEvent::new(*code, KeyModifiers::NONE);
            app.update(Action::RawKey(key));
        }
    }

    fn status_of(app: &App) -> &str {
        let status = app.ctx.status_message.as_ref();
        status.map(|(text, _)| text.as_str()).unwrap_or_default()
    }

    #[tokio::test]
    async fn apply_to_all_asks_only_while_the_user_is_where_he_pressed_a() {
        use KeyCode::{Char, Enter, Esc};
        let filter = [Char('/'), Char('c'), Char('o'), Char('m')];
        // What is typed after `a`, and whether the question still belongs there.
        let cases: [(&str, &str, &[KeyCode], bool); 13] = [
            ("nothing", "commit_docs", &[], true),
            ("a again", "commit_docs", &[Char('a')], true),
            (
                "away and back",
                "commit_docs",
                &[Char('j'), Char('k')],
                true,
            ),
            ("a filter", "commit_docs", &filter, false),
            ("a field", "response_language", &[Enter], false),
            ("a chooser", "commit_docs", &[Enter], false),
            ("a row further", "commit_docs", &[Char('j')], false),
            ("the global scope", "commit_docs", &[Char('g')], false),
            ("another tab", "commit_docs", &[Char('1')], false),
            ("help", "commit_docs", &[Char('?')], false),
            ("help and back", "commit_docs", &[Char('?'), Esc], false),
            ("the dashboard", "commit_docs", &[Char('q')], false),
            ("a filter again", "response_language", &filter[..1], false),
        ];
        for (case, row, keys, asks) in cases {
            let (mut app, mut rx, dir) = app_on(row);
            press(&mut app, &[Char('a')]);
            press(&mut app, keys);
            let top = app.top_screen_name().to_owned();
            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
            if asks {
                assert_eq!(app.top_screen_name(), "config_apply_confirm", "{case}");
                let again = "Still looking at the projects";
                let said = if case == "a again" { again } else { "" };
                assert_eq!(status_of(&app), said, "{case}");
                continue;
            }
            assert_eq!(app.top_screen_name(), top, "{case}");
            assert_eq!(
                status_of(&app),
                "Looking at the projects: you moved on, nothing was done",
                "{case}"
            );

            press(&mut app, &[Char('y')]);
            assert_ne!(app.top_screen_name(), "config_apply_confirm", "{case}");
            let cache = &app.ctx.view_cache["open"];
            if case == "a filter" {
                assert_eq!(cache.defaults_filter, "comy");
            }
            assert!(!app.ctx.background.is_running(APPLY), "{case}");
            assert!(!dir.path().join("differs/argv.log").exists(), "{case}");
        }
    }

    #[tokio::test]
    async fn the_screen_says_it_is_looking_at_the_projects_until_the_answer() {
        const LINE: &str = "Looking at the projects...";
        let (mut app, mut rx, _dir) = app_on("commit_docs");
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let save = Job::write("a slow save");
        let _ = app.ctx.run_in_background(save, move || {
            gate.recv().unwrap();
            Box::new(|_| ScreenAction::None)
        });
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(status_of(&app), LINE);
        let top = app.screen_stack.last().unwrap();
        let frame = crate::ui::screens::tests::drawn(top.as_ref(), &app.ctx).0;
        assert!(frame.join("\n").contains(LINE), "{}", frame.join("\n"));

        let long_ago = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(60))
            .unwrap();
        for text in [LINE, "something else"] {
            app.ctx.status_message = Some((text.to_owned(), long_ago));
            app.update(Action::Tick);
            assert_eq!(status_of(&app), LINE, "after {text}");
        }

        open.send(()).unwrap();
        for _ in 0..2 {
            let done = next_done(&mut rx).await;
            app.update(Action::BackgroundDone(done));
        }
        assert_eq!(app.top_screen_name(), "config_apply_confirm");
        assert_eq!(status_of(&app), "");
        app.update(Action::Tick);
        assert_eq!(status_of(&app), "");
    }

    #[test]
    fn a_long_value_and_many_failures_fit_a_small_terminal() {
        let long = "word ".repeat(60);
        let config = serde_json::json!({ "response_language": long }).to_string();
        let names: Vec<String> = (0..9).map(|n| format!("{n}{}", "x".repeat(60))).collect();
        let mut projects = vec![("open", Some(config.as_str())), ("other", Some("{}"))];
        projects.extend(names.iter().map(|name| (name.as_str(), None)));
        let mut fixture = Fixture::new(&projects);
        let popup = fixture.popup("response_language");
        let text = fixture.text(popup.as_ref(), 80, 24);
        assert!(
            text.contains("9 cannot be changed") && text.contains("and 6"),
            "{text}"
        );
        assert!(text.contains("[ Yes ]"), "{text}");
        assert!(!text.contains("Cut off"), "{text}");
    }
}
