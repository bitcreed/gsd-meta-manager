//! The Config tab's `x` key: unset the selected row, so that the key follows GSD's default
//! (or the global file's value where GSD merges it) again.

use super::{
    entries_for_cache, shown, ConfigEntry, ConfigValueKind, InheritedFrom, PersistOutcome,
    AUTOPAUSE_COMMAND_KEYS, PASSTHROUGH_CATEGORY,
};
use crate::config_apply::row_path;
use crate::state_reader::config_json::{GsdConfig, ParallelizationSetting};
use crate::state_reader::config_secrets::UNSET_LABEL;
use crate::ui::screens::{DefaultsEditTarget, ProjectViewCache};

/// Does the config behind `entry` leave the key to GSD?
pub(super) fn is_unset(entry: &ConfigEntry) -> bool {
    matches!(
        entry.kind,
        ConfigValueKind::Unset(_) | ConfigValueKind::Null
    ) || entry.value.is_empty()
        || match entry.key.as_ref() {
            // What gsd-tools leaves behind; GSD reads it like an absent key.
            "agent_skills" => entry.value == "{}",
            // GSD reads a stored `null` like an absent key.
            "capabilities.strict_known_registries" => entry.value == "null",
            // Read-only in the Project view also when unset. A project value has a prefix
            // there, so the label alone means there is none.
            key => {
                AUTOPAUSE_COMMAND_KEYS.contains(&key)
                    && matches!(entry.kind, ConfigValueKind::ReadOnly)
                    && entry.value == UNSET_LABEL
            }
        }
}

/// Why `x` leaves this set row alone; `None` when it can be unset, or is. Static text, so
/// that no value from the file can get into it.
fn refusal(
    entry: &ConfigEntry,
    config: &GsdConfig,
    target: DefaultsEditTarget,
) -> Option<&'static str> {
    // Before anything that goes by the key: it can be spelled like a typed row's.
    if entry.category == PASSTHROUGH_CATEGORY {
        return Some(
            "this build does not model it; unset it with gsd-tools config-set or in the file",
        );
    }
    if is_unset(entry) {
        return None;
    }
    // Only a project save goes through gsd-tools; the global file is written here.
    let project = target == DefaultsEditTarget::Project;
    match entry.key.as_ref() {
        "capabilities.strict_known_registries" => Some(
            "unsetting it would let capabilities install from any source; use gsd-tools config-set to lift it",
        ),
        "sub_repos" if project => Some(
            "gsd-tools config-set does not accept this key; GSD moves it to planning.sub_repos on its next run, unset it there",
        ),
        "review.reviewer_instances" if project => Some(
            "gsd-tools can only remove an instance's fields, and /gsd-review rejects the empty instance that leaves; delete it in .planning/config.json",
        ),
        "agent_skills" if project && !gsd_tools_can_address_skills(config) => Some(
            "it holds an entry gsd-tools config-set cannot address; edit .planning/config.json",
        ),
        key if key.starts_with("parallelization.")
            && matches!(
                config.parallelization,
                Some(ParallelizationSetting::Malformed(_))
            ) =>
        {
            Some("the parallelization value is malformed; unset the parallelization row instead")
        }
        _ => None,
    }
}

/// gsd-core accepts `agent_skills.<type>` for a type of `[A-Za-z0-9_-]+` only, and a
/// leading `-` would be read as a flag.
fn gsd_tools_can_address_skills(config: &GsdConfig) -> bool {
    let Some(skills) = config.agent_skills.as_ref() else {
        return true;
    };
    skills.as_object().is_some_and(|types| {
        types.keys().all(|name| {
            !name.is_empty()
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
    })
}

/// The status line of an `x` that must not run, or `None` when it may.
pub(super) fn refused(
    entry: &ConfigEntry,
    config: &GsdConfig,
    target: DefaultsEditTarget,
) -> Option<String> {
    let reason = refusal(entry, config, target)?;
    let key = shown(&entry.key);
    // A `Not modelled` row that only the global file carries: the project sets nothing.
    let global_only = entry.category == PASSTHROUGH_CATEGORY
        && entry.inherited.is_some()
        && entry.inherited_from == InheritedFrom::GlobalFile;
    Some(if global_only {
        format!("{key} is unset{}", applies(entry))
    } else {
        format!("{key} stays set: {reason}")
    })
}

/// Does the file hold a `null` for the row `key`? The shorthand and the `enabled` row of
/// `parallelization` are one setting.
fn is_null_of(path: &str, key: &str) -> bool {
    match key {
        "parallelization" | "parallelization.enabled" => {
            matches!(path, "parallelization" | "parallelization.enabled")
        }
        _ => path == row_path(key),
    }
}

/// Take the `null` of the row `key` out of the ones the file holds; the save then removes it.
pub(super) fn forget_null(config: &mut GsdConfig, key: &str) {
    config.explicit_nulls.retain(|path| !is_null_of(path, key));
}

/// Unset the rows `clear_config_value` has no arm of its own for. `false` for a key that
/// has no arm here either.
pub(super) fn unset_row(config: &mut GsdConfig, key: &str) -> bool {
    match key {
        // Empty text is how the config holds an absent key of these three.
        "mode" => config.mode.clear(),
        "granularity" => config.granularity.clear(),
        "model_profile" => config.model_profile.clear(),
        "agent_skills" => config.agent_skills = None,
        "sub_repos" => config.sub_repos = None,
        "git.protected_branches" => {
            if let Some(git) = config.git.as_mut() {
                git.protected_branches = None;
            }
        }
        "hooks.secret_read_exempt" => {
            if let Some(hooks) = config.hooks.as_mut() {
                hooks.secret_read_exempt = None;
            }
        }
        "planning.sub_repos" => {
            if let Some(planning) = config.planning.as_mut() {
                planning.sub_repos = None;
            }
        }
        "review.default_reviewers"
        | "review.max_prompt_tokens_per_reviewer"
        | "review.reviewer_instances" => {
            if let Some(review) = config.review.as_mut() {
                match key {
                    "review.default_reviewers" => review.default_reviewers = None,
                    "review.reviewer_instances" => review.reviewer_instances = None,
                    _ => review.max_prompt_tokens_per_reviewer = None,
                }
            }
        }
        "workflow.code_review_depth_overrides"
        | "workflow.security_asvs_level"
        | "workflow.security_block_on" => {
            if let Some(workflow) = config.workflow.as_mut() {
                match key {
                    "workflow.security_asvs_level" => workflow.security_asvs_level = None,
                    "workflow.security_block_on" => workflow.security_block_on = None,
                    _ => workflow.code_review_depth_overrides = None,
                }
            }
        }
        // `capabilities.strict_known_registries` has no arm on purpose: see [`refusal`].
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
    let config = match cache.defaults_edit_target {
        DefaultsEditTarget::Project => cache.defaults_config.as_ref(),
        DefaultsEditTarget::Global => cache.defaults_user_config.as_ref(),
    };
    let null_left =
        config.is_some_and(|c| c.explicit_nulls.iter().any(|path| is_null_of(path, key)));
    let key = shown(key);
    Some(match outcome {
        // The row still shows the config from before the save.
        PersistOutcome::Unverified => not_confirmed(&key),
        PersistOutcome::Applied if null_left => not_confirmed(&key),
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
    use super::super::clear_config_value;
    use super::super::tests::populated_gsd_config;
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
    use crate::ui::screens::DefaultsEditTarget;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use crossterm::event::KeyCode;

    /// A temp project holding `project` and a global file holding `global`, with the
    /// Config tab open on it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    struct Tab {
        ctx: AppContext,
        screen: DetailScreen,
        project: tempfile::TempDir,
        home: tempfile::TempDir,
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
                home,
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

    fn cache_of(config: GsdConfig, target: DefaultsEditTarget) -> ProjectViewCache {
        let mut cache = ProjectViewCache {
            defaults_edit_target: target,
            ..Default::default()
        };
        match target {
            DefaultsEditTarget::Project => cache.defaults_config = Some(config),
            DefaultsEditTarget::Global => cache.defaults_user_config = Some(config),
        }
        cache
    }

    /// Every row this build models either unsets or says why not, in both scopes.
    #[test]
    fn every_typed_row_unsets_or_names_its_reason() {
        for (target, stay_set) in [
            (
                DefaultsEditTarget::Project,
                vec![
                    "capabilities.strict_known_registries",
                    "review.reviewer_instances",
                    "sub_repos",
                ],
            ),
            (
                DefaultsEditTarget::Global,
                vec!["capabilities.strict_known_registries"],
            ),
        ] {
            let mut config = populated_gsd_config();
            config.agent_skills = Some(serde_json::json!({"gsd-planner": ["skills/x"]}));
            let entries = entries_for_cache(&cache_of(config.clone(), target));
            let mut refused = Vec::new();
            for entry in entries
                .iter()
                .filter(|e| e.category != PASSTHROUGH_CATEGORY)
            {
                let key = entry.key.as_ref();
                assert!(!is_unset(entry), "{key} is set in the fixture");
                if refusal(entry, &config, target).is_some() {
                    refused.push(key);
                    continue;
                }
                let mut edited = config.clone();
                assert!(clear_config_value(&mut edited, key), "{key}");
                assert!(
                    is_unset(&typed_row(&cache_of(edited, target), key)),
                    "{key} still shows a value"
                );
            }
            refused.sort_unstable();
            assert_eq!(refused, stay_set, "{target:?}");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_refused_row_says_why_and_runs_nothing() {
        for (key, project, reason) in [
            (
                "capabilities.strict_known_registries",
                r#"{"capabilities":{"strict_known_registries":[]}}"#,
                "install from any source",
            ),
            (
                "sub_repos",
                r#"{"sub_repos":["marker"]}"#,
                "planning.sub_repos",
            ),
            (
                "review.reviewer_instances",
                r#"{"review":{"reviewer_instances":{"marker":{"cli":"codex"}}}}"#,
                "delete it in .planning/config.json",
            ),
            (
                "agent_skills",
                r#"{"agent_skills":{"gsd-planner":["marker"],"a b":[]}}"#,
                "cannot address",
            ),
            (
                "agent_skills",
                r#"{"agent_skills":{"-marker":[]}}"#,
                "cannot address",
            ),
            (
                "agent_skills",
                r#"{"agent_skills":["marker"]}"#,
                "cannot address",
            ),
            (
                "parallelization.enabled",
                r#"{"parallelization":{"enabled":"marker"}}"#,
                "unset the parallelization row instead",
            ),
        ] {
            let mut tab = Tab::open(project, None);
            gsd_tools_writing("{}");
            let status = tab.unset(key);
            assert!(
                status.starts_with(&format!("{key} stays set: ")),
                "{project}: {status}"
            );
            assert!(status.contains(reason), "{project}: {status}");
            assert!(!status.contains("marker"), "{project}: {status}");
            assert_eq!(tab.calls(), None, "{project}");
            assert_eq!(tab.on_disk(), project);
        }
    }

    /// The global file is written by this app, which can remove any key.
    #[test]
    fn the_global_scope_refuses_only_the_install_lockdown() {
        let config = parse_gsd_config(
            r#"{"sub_repos":["a"],"agent_skills":["x"],"review":{"reviewer_instances":{"a":{}}},
                "capabilities":{"strict_known_registries":[]}}"#,
        )
        .unwrap();
        let target = DefaultsEditTarget::Global;
        let cache = cache_of(config.clone(), target);
        let refused = |key: &str| refusal(&typed_row(&cache, key), &config, target).is_some();
        assert!(refused("capabilities.strict_known_registries"));
        for key in ["sub_repos", "agent_skills", "review.reviewer_instances"] {
            assert!(!refused(key), "{key}");
        }
    }

    /// gsd-core reads these leftovers like an absent key.
    #[test]
    fn an_empty_skill_map_and_a_null_allowlist_count_as_unset() {
        let cache =
            |text: &str| cache_of(parse_gsd_config(text).unwrap(), DefaultsEditTarget::Project);
        let registries = "capabilities.strict_known_registries";
        assert!(is_unset(&typed_row(
            &cache(r#"{"agent_skills":{}}"#),
            "agent_skills"
        )));
        assert!(is_unset(&typed_row(
            &cache(r#"{"capabilities":{"strict_known_registries":null}}"#),
            registries
        )));
        assert!(!is_unset(&typed_row(
            &cache(r#"{"capabilities":{"strict_known_registries":[]}}"#),
            registries
        )));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_security_rows_name_their_defaults() {
        for (key, default) in [
            ("workflow.security_asvs_level", "1"),
            ("workflow.security_block_on", "high"),
        ] {
            let mut tab = Tab::open(
                r#"{"workflow":{"security_asvs_level":3,"security_block_on":"low"}}"#,
                None,
            );
            gsd_tools_writing(r#"{"workflow":{}}"#);
            assert_eq!(
                tab.unset(key),
                format!("{key} is unset; GSD default applies: {default}")
            );
            assert_eq!(tab.calls(), Some(format!("config-set {key} null\n")));
        }
    }

    /// GSD reads a `null` in the project's file as a value: it keeps the global one and the
    /// default out.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn clearing_an_explicit_null_removes_it() {
        for (key, before, call, after) in [
            (
                "commit_docs",
                r#"{"commit_docs":null,"mode":"yolo"}"#,
                "commit_docs null",
                r#"{"mode":"yolo"}"#,
            ),
            (
                "research",
                r#"{"workflow":{"research":null,"verifier":true}}"#,
                "workflow.research null",
                r#"{"workflow":{"verifier":true}}"#,
            ),
            (
                "parallelization",
                r#"{"parallelization":null}"#,
                "parallelization null",
                "{}",
            ),
            (
                "parallelization.enabled",
                r#"{"parallelization":{"enabled":null}}"#,
                "parallelization null",
                "{}",
            ),
            (
                "parallelization.enabled",
                r#"{"parallelization":{"enabled":null,"plan_level":true}}"#,
                r#"parallelization {"plan_level":true}"#,
                r#"{"parallelization":{"plan_level":true}}"#,
            ),
        ] {
            let mut tab = Tab::open(before, None);
            gsd_tools_writing(after);
            let status = tab.unset(key);
            assert_eq!(tab.calls(), Some(format!("config-set {call}\n")), "{key}");
            assert!(
                status.starts_with(&format!("{key} is unset; GSD default applies: ")),
                "{status}"
            );

            // The same key again: there is nothing left to remove.
            tab.unset(key);
            assert_eq!(tab.calls(), Some(format!("config-set {call}\n")), "{key}");

            // gsd-tools that leaves the null is not believed.
            let mut tab = Tab::open(before, None);
            gsd_tools_writing(before);
            let status = tab.unset(key);
            assert!(
                status.starts_with(&format!("{key} is not confirmed unset: ")),
                "{status}"
            );
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_null_in_the_global_file_is_removed_too() {
        let mut tab = Tab::open("{}", Some("{}"));
        let file = tab.home.path().join(".gsd/defaults.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = r#"{"workflow":{"research":null,"verifier":true}}"#;
        std::fs::write(&file, text).unwrap();
        let cache = tab.ctx.view_cache.get_mut(TEST_ALIAS).unwrap();
        cache.defaults_edit_target = DefaultsEditTarget::Global;
        cache.defaults_user_config = parse_gsd_config(text);
        let status = tab.unset("research");
        assert!(status.starts_with("research is unset"), "{status}");
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved, serde_json::json!({"workflow": {"verifier": true}}));
    }

    /// A family only the global file sets has a read-only row here, but nothing of it is
    /// set in the project.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_row_only_the_global_file_sets_is_not_called_set() {
        let mut tab = Tab::open("{}", Some(r#"{"model_overrides":{"gsd-planner":"opus"}}"#));
        gsd_tools_writing("{}");
        let at = entries_for_cache(tab.cache())
            .iter()
            .position(|e| e.key == "model_overrides")
            .expect("the inherited row");
        tab.ctx
            .view_cache
            .get_mut(TEST_ALIAS)
            .unwrap()
            .defaults_selected = at;
        press(&mut tab.screen, &mut tab.ctx, KeyCode::Char('x'));
        let status = status_text(&tab.ctx);
        assert!(
            status.starts_with("model_overrides is unset; global value applies: "),
            "{status}"
        );
        assert_eq!(tab.calls(), None);
    }
}
