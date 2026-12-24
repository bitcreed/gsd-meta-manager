//! The Config tab's `x` key: unset the selected row, so that the key follows GSD's default
//! (or the global file's value where GSD merges it) again.

use super::{
    entries_for_cache, shown, ConfigEntry, ConfigValueKind, InheritedFrom, PersistOutcome,
    PASSTHROUGH_CATEGORY,
};
use crate::state_reader::config_json::GsdConfig;
use crate::ui::screens::ProjectViewCache;

/// Does the config behind `entry` leave the key to GSD?
pub(super) fn is_unset(entry: &ConfigEntry) -> bool {
    matches!(
        entry.kind,
        ConfigValueKind::Unset(_) | ConfigValueKind::Null
    ) || entry.value.is_empty()
}

/// Unset the rows `clear_config_value` has no arm of its own for. `false` for a key that
/// has no arm here either.
pub(super) fn unset_row(config: &mut GsdConfig, key: &str) -> bool {
    match key {
        // Empty text is how the config holds an absent key of these three.
        "mode" => config.mode.clear(),
        "granularity" => config.granularity.clear(),
        "model_profile" => config.model_profile.clear(),
        _ => return false,
    }
    true
}

/// What the row draws beside `(unset)`, as the end of a sentence. Never the row's own
/// value.
fn applies(entry: &ConfigEntry) -> String {
    let (source, value) = if let Some(value) = entry.inherited.as_deref() {
        let source = match entry.inherited_from {
            InheritedFrom::GlobalFile | InheritedFrom::GlobalMembers => "global value applies",
            InheritedFrom::GitignoredPlanning => ".planning/ is gitignored, so GSD uses",
        };
        (source, value)
    } else if let Some(value) = entry.builtin_default.or(entry.derived_default.as_deref()) {
        ("GSD default applies", value)
    } else {
        return String::new();
    };
    format!("; {source}: {}", shown(value))
}

/// The status line after `x` on `key`, read from the row as the re-read config draws it.
/// `None` leaves the save's own status standing.
pub(super) fn status(
    outcome: PersistOutcome,
    cache: &ProjectViewCache,
    key: &str,
) -> Option<String> {
    if outcome == PersistOutcome::Failed {
        return None;
    }
    let entries = entries_for_cache(cache);
    let entry = entries
        .iter()
        .find(|e| e.category != PASSTHROUGH_CATEGORY && e.key == key)?;
    let key = shown(key);
    Some(match outcome {
        // The row still shows the config from before the save.
        PersistOutcome::Unverified => not_confirmed(&key),
        _ if is_unset(entry) => format!("{key} is unset{}", applies(entry)),
        PersistOutcome::Applied => not_confirmed(&key),
        PersistOutcome::NotApplied | PersistOutcome::Failed => {
            format!("{key} cannot be unset here")
        }
    })
}

fn not_confirmed(key: &str) -> String {
    format!(
        "{key} is not confirmed unset: config.json still shows a value or could not be re-read; press r to reload"
    )
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use super::super::tests::{
        argv_log, config_save_fixture, force_fake_gsd_tools, press, status_text, TEST_ALIAS,
    };
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use super::super::DetailScreen;
    use super::*;
    use crate::state_reader::config_json::parse_gsd_config;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use crate::ui::screens::AppContext;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use crossterm::event::KeyCode;

    /// A temp project holding `project` and a global file holding `global`, with the
    /// Config tab open on it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    struct Tab {
        ctx: AppContext,
        screen: DetailScreen,
        project: tempfile::TempDir,
        _home: tempfile::TempDir,
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    impl Tab {
        fn open(project: &str, global: Option<&str>) -> Self {
            let (mut ctx, screen, project_dir, home) = config_save_fixture();
            std::fs::write(project_dir.path().join(".planning/config.json"), project).unwrap();
            let cache = ctx.view_cache.get_mut(TEST_ALIAS).unwrap();
            cache.defaults_config = parse_gsd_config(project);
            cache.defaults_user_config = global.map(|text| parse_gsd_config(text).unwrap());
            Self {
                ctx,
                screen,
                project: project_dir,
                _home: home,
            }
        }

        fn cache(&self) -> &ProjectViewCache {
            &self.ctx.view_cache[TEST_ALIAS]
        }

        fn row(&self, key: &str) -> ConfigEntry {
            typed_row(self.cache(), key)
        }

        /// Select `key`'s row, press `x` and return the status line.
        fn unset(&mut self, key: &str) -> String {
            let at = entries_for_cache(self.cache())
                .iter()
                .position(|e| e.category != PASSTHROUGH_CATEGORY && e.key == key)
                .unwrap_or_else(|| panic!("no typed {key} row"));
            self.ctx
                .view_cache
                .get_mut(TEST_ALIAS)
                .unwrap()
                .defaults_selected = at;
            press(&mut self.screen, &mut self.ctx, KeyCode::Char('x'));
            status_text(&self.ctx)
        }

        fn on_disk(&self) -> String {
            std::fs::read_to_string(self.project.path().join(".planning/config.json")).unwrap()
        }

        fn calls(&self) -> Option<String> {
            argv_log(self.project.path())
        }
    }

    fn typed_row(cache: &ProjectViewCache, key: &str) -> ConfigEntry {
        entries_for_cache(cache)
            .into_iter()
            .find(|e| e.category != PASSTHROUGH_CATEGORY && e.key == key)
            .unwrap_or_else(|| panic!("no typed {key} row"))
    }

    /// A gsd-tools that logs its arguments and leaves `after` in the project's config.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn gsd_tools_writing(after: &str) {
        force_fake_gsd_tools(&format!(
            r#"echo "$*" >> argv.log; printf '%s' '{after}' > .planning/config.json"#
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    const ALL_THREE: &str =
        r#"{"mode":"yolo","granularity":"fine","model_profile":"quality","commit_docs":true}"#;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn x_unsets_the_three_plain_text_keys_and_names_the_default() {
        for (key, default, after) in [
            (
                "mode",
                "interactive",
                r#"{"granularity":"fine","model_profile":"quality","commit_docs":true}"#,
            ),
            (
                "granularity",
                "standard",
                r#"{"mode":"yolo","model_profile":"quality","commit_docs":true}"#,
            ),
            (
                "model_profile",
                "balanced",
                r#"{"mode":"yolo","granularity":"fine","commit_docs":true}"#,
            ),
        ] {
            let mut tab = Tab::open(ALL_THREE, None);
            gsd_tools_writing(after);
            assert_eq!(
                tab.unset(key),
                format!("{key} is unset; GSD default applies: {default}")
            );
            assert_eq!(tab.calls(), Some(format!("config-set {key} null\n")));
            let row = tab.row(key);
            assert_eq!(row.value, "(unset)", "{key}");
            assert_eq!(row.builtin_default, Some(default), "{key}");
            // Enter still opens the chooser of an unset row.
            press(&mut tab.screen, &mut tab.ctx, KeyCode::Enter);
            assert!(tab.cache().defaults_editing.is_some(), "{key}");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_status_names_the_global_value_where_gsd_merges_it() {
        let mut tab = Tab::open(ALL_THREE, Some(r#"{"model_profile":"budget"}"#));
        gsd_tools_writing(r#"{"mode":"yolo","granularity":"fine","commit_docs":true}"#);
        assert_eq!(
            tab.unset("model_profile"),
            "model_profile is unset; global value applies: budget"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_failing_gsd_tools_leaves_the_value_and_says_so() {
        let mut tab = Tab::open(ALL_THREE, None);
        force_fake_gsd_tools("echo 'Error: nope' >&2; exit 1");
        let status = tab.unset("mode");
        assert_eq!(status, "Config NOT saved: Error: nope");
        assert_eq!(tab.row("mode").value, "yolo");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_value_that_is_still_there_is_not_reported_as_unset() {
        let mut tab = Tab::open(ALL_THREE, None);
        force_fake_gsd_tools(r#"echo "$*" >> argv.log"#);
        let status = tab.unset("mode");
        assert_eq!(tab.calls().as_deref(), Some("config-set mode null\n"));
        assert!(
            status.starts_with("mode is not confirmed unset: "),
            "{status}"
        );
        assert!(status.contains("press r"), "{status}");
        assert!(!status.contains("yolo"), "{status}");
        assert_eq!(tab.row("mode").value, "yolo");
    }

    /// The tab shows the key unset already, the file still has it, and the file cannot be
    /// read back after gsd-tools ran: the tab's own row proves nothing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_file_that_cannot_be_read_back_is_not_reported_as_unset() {
        let mut tab = Tab::open(ALL_THREE, None);
        tab.ctx
            .view_cache
            .get_mut(TEST_ALIAS)
            .unwrap()
            .defaults_config = parse_gsd_config("{}");
        gsd_tools_writing("{not json");
        let status = tab.unset("mode");
        assert_eq!(tab.calls().as_deref(), Some("config-set mode null\n"));
        assert!(
            status.starts_with("mode is not confirmed unset: "),
            "{status}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn an_unparseable_config_is_refused_before_anything_runs() {
        let mut tab = Tab::open(ALL_THREE, None);
        std::fs::write(
            tab.project.path().join(".planning/config.json"),
            "{not json",
        )
        .unwrap();
        gsd_tools_writing("{}");
        let status = tab.unset("mode");
        assert!(status.contains("no longer parses"), "{status}");
        assert_eq!(tab.calls(), None);
        assert_eq!(tab.on_disk(), "{not json");
    }

    /// A hostile global value reaches the status line escaped.
    #[test]
    fn the_status_escapes_the_value_it_names() {
        let mut global = serde_json::Map::new();
        global.insert("model_profile".into(), "bud\u{1b}[31mget\u{202e}".into());
        let global = serde_json::Value::Object(global).to_string();
        let cache = ProjectViewCache {
            defaults_config: parse_gsd_config("{}"),
            defaults_user_config: parse_gsd_config(&global),
            ..Default::default()
        };
        let text = status(PersistOutcome::Applied, &cache, "model_profile").unwrap();
        assert!(
            text.starts_with("model_profile is unset; global value applies: bud"),
            "{text}"
        );
        assert!(!text.contains(['\u{1b}', '\u{202e}']), "{text:?}");
    }
}
