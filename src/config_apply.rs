//! Apply one GSD config value, or its unset state, to a project.
//!
//! `gsd-meta-manager config set|unset` and the key `a` on the Config tab both end in one
//! [`apply_to_project`] call per project. It never writes a GSD file itself: the change
//! is a `gsd-tools config-set` run by the function that the Config tab's save uses, and it
//! counts as done only after the file was read again and holds the value.
//!
//! Everything a [`Report`] or a refusal carries is escaped for a terminal, and a secret
//! value is masked in it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::state_reader::config_json::{parse_gsd_config, GsdConfig, ParallelizationSetting};
use crate::state_reader::config_secrets::{
    display_config_value, is_secret_key, redact_json_for_display, UNSET_LABEL,
};
use crate::state_reader::config_set::{
    cli_parse, json_equal, plan_config_set, plan_value, type_name, ConfigSetCall, ConfigSetRefusal,
};
use crate::text::terminal_capped;
use crate::ui::screens::owner_actions::active_workstream_is_set;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::ui::screens::detail::{read_project_config, run_config_calls};

/// How long gsd-tools may take in one project. One call takes about 150 ms, but much
/// longer on a loaded machine.
const PROJECT_BUDGET: Duration = Duration::from_secs(15);

/// Unset allows every source; a list, even an empty one, allows only what it names.
const STRICT_REGISTRIES: &str = "capabilities.strict_known_registries";

const PARALLELIZATION: &str = "parallelization";
/// gsd-tools stores `parallelization` without a check, so a misspelled member is caught
/// here.
const PARALLELIZATION_MEMBERS: [&str; 6] = [
    "enabled",
    "plan_level",
    "task_level",
    "skip_checkpoints",
    "max_concurrent_agents",
    "min_plans_for_parallel",
];

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const UNSUPPORTED: &str = "running gsd-tools is not supported on this platform";

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_project_config(_path: &Path) -> Result<Option<GsdConfig>, String> {
    Err(UNSUPPORTED.to_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn run_config_calls(
    _root: &Path,
    _plan: &[ConfigSetCall],
    _budget: Duration,
) -> Result<(), (usize, String)> {
    Err((0, UNSUPPORTED.to_owned()))
}

/// One key and the value it gets, or none to unset it.
#[derive(Clone)]
pub struct ConfigEdit {
    key: String,
    value: Option<Value>,
}

/// Written by hand so the value never prints: it may be an API key.
impl std::fmt::Debug for ConfigEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ConfigEdit({:?})", self.key)
    }
}

impl ConfigEdit {
    /// Set `key` to what gsd-tools makes of `text`. The error says why that cannot be sent
    /// to any project; it never holds the value.
    pub fn set(key: &str, text: &str) -> Result<Self, String> {
        // gsd-tools stores the profile in lower case.
        let lowered = (key == "model_profile").then(|| text.trim().to_lowercase());
        let value = cli_parse(key, lowered.as_deref().unwrap_or(text));
        if value.is_null() {
            let key = terminal_capped(key);
            return Err(format!(
                "null does not set {key}, it unsets it: use `config unset {key}`"
            ));
        }
        Self::checked(key.to_owned(), Some(value))
    }

    /// Remove `key`, so that GSD's default applies.
    pub fn unset(key: &str) -> Result<Self, String> {
        Self::checked(key.to_owned(), None)
    }

    /// What the row `key` of the Config tab shows of `config`: `shown` is its value as
    /// drawn, `modelled` is false for a row this build has no field for. The value comes
    /// from `config`, never from the drawn text. The error says why the row cannot be
    /// applied elsewhere.
    pub fn from_row(
        config: &GsdConfig,
        key: &str,
        modelled: bool,
        shown: &str,
    ) -> Result<Self, String> {
        let is_object = matches!(
            config.parallelization,
            Some(ParallelizationSetting::Block(_))
        );
        let path = match key {
            // On an object this row shows and edits `enabled` alone.
            PARALLELIZATION if modelled && is_object => "parallelization.enabled".to_owned(),
            _ if modelled => row_path(key),
            _ => key.to_owned(),
        };
        let value = value_at(config, &path);
        // A row without a field is `name` or `section.name`. More dots, or a top-level
        // name with one, are part of a name, and the path would lead to another key.
        let has_a_dotted_name = !modelled
            && (key.matches('.').count() > 1
                || (key.contains('.') && config.extra.contains_key(key)));
        let looks_unset = ["", "null", UNSET_LABEL].contains(&shown);
        if has_a_dotted_name || (value.is_none() && !looks_unset) {
            return Err(format!(
                "{} cannot be applied to other projects: gsd-tools has no path to it",
                terminal_capped(key)
            ));
        }
        if value.is_none() && path == STRICT_REGISTRIES {
            return Err(format!(
                "{path} is not unset with one key, because that allows capabilities from any \
                 source in every project: use `gsd-meta-manager config unset {path} --all`"
            ));
        }
        // GSD reads an empty `agent_skills` map like an absent key, and the row does too.
        if path == "agent_skills" {
            return Self::checked(path, without_empty(value.as_ref()));
        }
        Self::checked(path, value)
    }

    /// The guards of a Config-tab save, and more for the value:
    ///
    /// - it must have the type that this build reads at `key`. gsd-tools stores nearly
    ///   anything, and one wrong value makes a project's whole config unreadable for this
    ///   app;
    /// - it must not have a member with a secret name. gsd-tools may quote the value in a
    ///   message, and only a whole value can be cut out of that.
    fn checked(key: String, value: Option<Value>) -> Result<Self, String> {
        plan_value(&key, value.as_ref()).map_err(refusal_text)?;
        if let Some(value) = &value {
            let shown = terminal_capped(&key);
            let member = parallelization_member(&key);
            if member.is_some_and(|member| !PARALLELIZATION_MEMBERS.contains(&member)) {
                return Err(format!("gsd-core has no setting {shown}"));
            }
            if redact_json_for_display(&key, value) != *value {
                return Err(format!(
                    "the value for {shown} has a member with a secret name: set that member alone"
                ));
            }
            if !has_the_type_of(&key, value) {
                return Err(format!(
                    "{shown} does not take this value: gsd-tools would store it as {}",
                    type_name(value)
                ));
            }
        }
        Ok(Self { key, value })
    }

    /// Why this edit may not go to more than one project, if so: it would copy an API key
    /// into many repositories, or remove one from them.
    pub fn refusal_for_many(&self) -> Option<String> {
        is_secret_key(&self.key).then(|| {
            format!(
                "{} can hold an API key, so it is only changed in one project at a time",
                self.shown_key()
            )
        })
    }

    pub fn is_unset(&self) -> bool {
        self.value.is_none()
    }

    /// Whether this build has a field for the key, so that its name is right. Asked of the
    /// config types: a null at the key vanishes in a field, and stays among the names
    /// nobody knows. False for a key they cannot tell.
    fn has_a_field(&self) -> bool {
        parse_gsd_config(&document_of(&self.key, Value::Null))
            .is_some_and(|config| value_or_null_at(&config, &self.key).is_none())
    }

    pub fn shown_key(&self) -> String {
        terminal_capped(&self.key)
    }

    /// The value the key gets, as it may be shown.
    pub fn shown_value(&self) -> String {
        shown_value(&self.key, self.value.as_ref())
    }

    /// The dotted paths of the nulls in `config` that this key names. The file holds them,
    /// although [`value_at`] reads them as unset: gsd-core ignores the global value where
    /// a project has one. `parallelization` and its member `enabled` are one setting.
    fn nulls(&self, config: &GsdConfig) -> Vec<String> {
        const ONE_SETTING: [&str; 2] = [PARALLELIZATION, "parallelization.enabled"];
        let names_it = |path: &str| {
            path == self.key
                || ONE_SETTING.contains(&self.key.as_str()) && ONE_SETTING.contains(&path)
        };
        let mut nulls = config.explicit_nulls.clone();
        nulls.retain(|path| names_it(path));
        // The config lists its nulls two levels deep.
        if nulls.is_empty() && value_or_null_at(config, &self.key).is_some_and(|v| v.is_null()) {
            nulls.push(self.key.clone());
        }
        nulls
    }

    /// The gsd-tools calls that bring `config` to this edit. None when it is there; a key
    /// is unset only when the file holds no null for it either.
    ///
    /// One key is one call, with two exceptions. gsd-tools takes `parallelization` only as
    /// a whole, so a change of one member sends the others along; and it takes
    /// `agent_skills` only per agent type. Any other object goes out as it is, and what
    /// gsd-tools does not take is its refusal to give: one call per member would let
    /// `config unset workflow` delete every workflow setting.
    fn plan(&self, config: &GsdConfig) -> Result<Vec<ConfigSetCall>, String> {
        // Only the key's own part is compared, so nothing else in the file adds a call.
        let mut before = GsdConfig::default();
        let mut after = GsdConfig::default();
        let nulls = if self.is_unset() {
            self.nulls(config)
        } else {
            Vec::new()
        };
        if self.key == PARALLELIZATION || parallelization_member(&self.key).is_some() {
            before.parallelization = config.parallelization.clone();
            before.explicit_nulls = nulls;
            after.parallelization = config.parallelization.clone();
            self.edit_parallelization(&mut after)?;
            return plan_config_set(&before, &after).map_err(refusal_text);
        }
        if self.key == "agent_skills" {
            before.agent_skills = without_empty(config.agent_skills.as_ref());
            before.explicit_nulls = nulls;
            after.agent_skills = without_empty(self.value.as_ref());
            return plan_config_set(&before, &after).map_err(refusal_text);
        }
        let there = match (value_at(config, &self.key), &self.value) {
            (None, None) => nulls.is_empty(),
            (Some(current), Some(wanted)) => json_equal(&current, wanted),
            _ => false,
        };
        if there {
            return Ok(Vec::new());
        }
        plan_value(&self.key, self.value.as_ref())
            .map(|call| vec![call])
            .map_err(refusal_text)
    }

    fn edit_parallelization(&self, config: &mut GsdConfig) -> Result<(), String> {
        let malformed = matches!(
            config.parallelization,
            Some(ParallelizationSetting::Malformed(_))
        );
        match (parallelization_member(&self.key), &self.value) {
            (None, Some(Value::Bool(on))) => {
                if malformed {
                    config.parallelization = None;
                }
                config.set_parallelization_enabled(Some(*on));
            }
            (None, whole) => {
                config.parallelization = whole
                    .clone()
                    .and_then(|whole| serde_json::from_value(whole).ok());
            }
            (Some(_), _) if malformed => {
                return Err(
                    "parallelization is neither a boolean nor an object that this build can \
                     read: set or unset it as a whole"
                        .to_owned(),
                );
            }
            (Some("enabled"), on) => {
                config.set_parallelization_enabled(on.as_ref().and_then(Value::as_bool));
            }
            (Some(member), value) => {
                let is_object = matches!(
                    config.parallelization,
                    Some(ParallelizationSetting::Block(_))
                );
                if value.is_none() && !is_object {
                    // No object, so no member either: a boolean stays one.
                    return Ok(());
                }
                let Some(block) = config.parallelization_block_mut() else {
                    return Ok(());
                };
                let mut members = serde_json::to_value(&*block).unwrap_or_default();
                if let Some(members) = members.as_object_mut() {
                    match value {
                        Some(value) => members.insert(member.to_owned(), value.clone()),
                        None => members.remove(member),
                    };
                }
                *block = serde_json::from_value(members)
                    .map_err(|_| format!("{} does not take this value", self.shown_key()))?;
            }
        }
        Ok(())
    }

    /// The value of the key in `config`, as it may be shown; `null` when that is all the
    /// file holds for it.
    fn shown_current(&self, config: &GsdConfig) -> String {
        match value_at(config, &self.key) {
            None if !self.nulls(config).is_empty() => "null".to_owned(),
            value => shown_value(&self.key, value.as_ref()),
        }
    }
}

fn refusal_text(refusal: ConfigSetRefusal) -> String {
    format!(
        "{}: {}",
        terminal_capped(&refusal.key),
        refusal.reason_text()
    )
}

/// The config path of a Config-tab row. Some rows have a short key.
pub(crate) fn row_path(key: &str) -> String {
    match key {
        "auto_chain_active" => "workflow._auto_chain_active".to_owned(),
        "research"
        | "plan_check"
        | "pattern_mapper"
        | "nyquist_validation"
        | "ui_phase"
        | "ui_safety_gate"
        | "ai_integration_phase"
        | "subagent_timeout"
        | "verifier"
        | "tdd_mode"
        | "code_review"
        | "code_review_depth"
        | "ui_review"
        | "node_repair"
        | "node_repair_budget"
        | "auto_advance"
        | "skip_discuss"
        | "use_worktrees"
        | "text_mode"
        | "research_before_questions"
        | "discuss_mode" => format!("workflow.{key}"),
        "branching_strategy"
        | "base_branch"
        | "phase_branch_template"
        | "milestone_branch_template"
        | "quick_branch_template" => format!("git.{key}"),
        "intel_enabled" => "intel.enabled".to_owned(),
        "graphify_enabled" => "graphify.enabled".to_owned(),
        "graphify_build_timeout" => "graphify.build_timeout".to_owned(),
        "context_warnings" => "hooks.context_warnings".to_owned(),
        _ => key.to_owned(),
    }
}

/// `task_level` for `parallelization.task_level`.
fn parallelization_member(key: &str) -> Option<&str> {
    key.strip_prefix(PARALLELIZATION)?.strip_prefix('.')
}

/// gsd-core reads an empty `agent_skills` object like an absent one, and unsetting the
/// last agent type leaves one.
fn without_empty(skills: Option<&Value>) -> Option<Value> {
    skills
        .filter(|skills| !skills.as_object().is_some_and(serde_json::Map::is_empty))
        .cloned()
}

/// The text of a config that holds only `value` at the dotted `key`.
fn document_of(key: &str, value: Value) -> String {
    key.rsplit('.')
        .fold(value, |inner, segment| {
            Value::Object([(segment.to_owned(), inner)].into_iter().collect())
        })
        .to_string()
}

/// Whether a config that holds only `value` at `key` is one this build can read.
fn has_the_type_of(key: &str, value: &Value) -> bool {
    parse_gsd_config(&document_of(key, value.clone())).is_some_and(|config| {
        !matches!(
            config.parallelization,
            Some(ParallelizationSetting::Malformed(_))
        )
    })
}

/// The value at the dotted `key`. A null is what an absent key is; [`ConfigEdit::nulls`]
/// tells them apart.
fn value_at(config: &GsdConfig, key: &str) -> Option<Value> {
    value_or_null_at(config, key).filter(|value| !value.is_null())
}

/// The value at the dotted `key`, or the null there. A null that a field of the config
/// took is gone: only the ones under names this build does not know are found.
fn value_or_null_at(config: &GsdConfig, key: &str) -> Option<Value> {
    if parallelization_member(key) == Some("enabled") {
        // `parallelization: true` says it too.
        return config.parallelization_enabled().map(Value::Bool);
    }
    let config = serde_json::to_value(config).ok()?;
    key.split('.')
        .try_fold(&config, |at, segment| at.get(segment))
        .cloned()
}

fn shown_value(key: &str, value: Option<&Value>) -> String {
    match value {
        None => UNSET_LABEL.to_owned(),
        Some(value) => terminal_capped(&display_config_value(key, value)),
    }
}

/// One project to change.
#[derive(Debug, Clone)]
pub struct Target {
    /// What the user calls it.
    pub label: String,
    pub root: PathBuf,
}

/// What became of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// gsd-tools succeeded, and the file read again holds the value.
    Changed,
    /// A dry run found another value.
    WouldChange,
    /// The value was there already, or the key was absent; nothing was changed.
    Unchanged,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub label: String,
    /// The value before, as shown; none when it could not be read.
    pub current: Option<String>,
    pub outcome: Outcome,
}

impl Report {
    /// A project that could not even be looked up.
    pub fn failed(label: &str, reason: &str) -> Self {
        Self {
            label: terminal_capped(label),
            current: None,
            outcome: Outcome::Failed(terminal_capped(reason)),
        }
    }
}

/// How many projects were changed (or would be), had the value, and failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub changed: usize,
    pub unchanged: usize,
    pub failed: usize,
}

impl Counts {
    pub fn of(reports: &[Report]) -> Self {
        let mut counts = Self::default();
        for report in reports {
            match report.outcome {
                Outcome::Changed | Outcome::WouldChange => counts.changed += 1,
                Outcome::Unchanged => counts.unchanged += 1,
                Outcome::Failed(_) => counts.failed += 1,
            }
        }
        counts
    }
}

/// Bring `target` to `edit`, or say what that would do when `dry_run`. Reads files and
/// waits for gsd-tools, so it does not belong on the UI thread.
pub fn apply_to_project(edit: &ConfigEdit, target: &Target, dry_run: bool) -> Report {
    apply_within(edit, target, dry_run, PROJECT_BUDGET)
}

fn apply_within(edit: &ConfigEdit, target: &Target, dry_run: bool, budget: Duration) -> Report {
    let mut current = None;
    let outcome = attempt(edit, &target.root, dry_run, budget, &mut current)
        .unwrap_or_else(|reason| Outcome::Failed(terminal_capped(&reason)));
    Report {
        label: terminal_capped(&target.label),
        current,
        outcome,
    }
}

fn attempt(
    edit: &ConfigEdit,
    root: &Path,
    dry_run: bool,
    budget: Duration,
    current: &mut Option<String>,
) -> Result<Outcome, String> {
    let before = read_config(root)?;
    *current = Some(edit.shown_current(&before));
    let plan = edit.plan(&before)?;
    if plan.is_empty() {
        if edit.is_unset() && !dry_run && !edit.has_a_field() {
            // A misspelled key is absent everywhere, and only gsd-core knows all names:
            // installed capabilities add keys per project. Without its answer it is not
            // known whether the right key is unset.
            let question = [ConfigSetCall::CheckUnset {
                key: edit.key.clone(),
            }];
            run_config_calls(root, &question, budget)
                .map_err(|(_, reason)| without_tab_words(&reason).to_owned())?;
        }
        return Ok(Outcome::Unchanged);
    }
    if active_workstream_is_set(root) {
        return Err(
            "an active workstream is set (.planning/active-workstream), so gsd-tools would \
             write that workstream's config, not this one"
                .to_owned(),
        );
    }
    if dry_run {
        return Ok(Outcome::WouldChange);
    }
    run_config_calls(root, &plan, budget).map_err(|(done, reason)| match done {
        0 => without_tab_words(&reason).to_owned(),
        _ => format!(
            "{} ({done} of {} calls had succeeded)",
            without_tab_words(&reason),
            plan.len()
        ),
    })?;
    let after =
        read_config(root).map_err(|reason| format!("gsd-tools reported success, but {reason}"))?;
    if !edit.plan(&after)?.is_empty() {
        return Err(format!(
            "gsd-tools reported success, but the file holds {}",
            edit.shown_current(&after)
        ));
    }
    Ok(Outcome::Changed)
}

/// The project's config, or which of the four things is wrong: no folder, no file, a file
/// that cannot be read, or one that cannot be understood. gsd-tools would create a missing
/// file, so none of them may reach it.
fn read_config(root: &Path) -> Result<GsdConfig, String> {
    match std::fs::metadata(root) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Err("the project path is not a folder".to_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("the project folder does not exist".to_owned())
        }
        Err(e) => return Err(format!("the project folder cannot be read: {}", e.kind())),
    }
    match read_project_config(&root.join(".planning").join("config.json")) {
        Ok(Some(config)) => Ok(config),
        Ok(None) => Err(".planning/config.json does not exist".to_owned()),
        Err(reason) => Err(format!(
            ".planning/config.json cannot be read: {}",
            without_tab_words(&reason)
        )),
    }
}

/// A reason written for the status line of the Config tab, without what only fits there.
fn without_tab_words(reason: &str) -> &str {
    let reason = reason.strip_prefix("Config NOT saved: ").unwrap_or(reason);
    reason
        .strip_suffix(" — press r to reload")
        .unwrap_or(reason)
}

// The fake gsd-tools is a shell script, and gsd-tools runs nowhere else.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::screens::owner_actions::force_launcher;

    /// A project whose `config.json` holds `config`.
    fn project(config: &str) -> (tempfile::TempDir, Target) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        std::fs::write(dir.path().join(".planning/config.json"), config).unwrap();
        let target = Target {
            label: "demo".to_owned(),
            root: dir.path().to_owned(),
        };
        (dir, target)
    }

    /// A gsd-tools that notes its arguments in `argv.log` and then runs `script`.
    fn fake(script: &str) {
        force_launcher(Some(crate::state_reader::queue_md::GsdToolsCmd {
            program: "sh".to_owned(),
            prefix_args: vec![
                "-c".to_owned(),
                r#"script=$1; shift; echo "$*" >> argv.log; eval "$script""#.to_owned(),
                "gsd-tools".to_owned(),
                script.to_owned(),
            ],
        }));
    }

    /// A gsd-tools that leaves `config` in the file.
    fn fake_that_stores(config: &str) {
        fake(&format!("printf '%s' '{config}' > .planning/config.json"));
    }

    fn calls(target: &Target) -> String {
        std::fs::read_to_string(target.root.join("argv.log")).unwrap_or_default()
    }

    fn set(key: &str, text: &str) -> ConfigEdit {
        ConfigEdit::set(key, text).unwrap()
    }

    fn unset(key: &str) -> ConfigEdit {
        ConfigEdit::unset(key).unwrap()
    }

    fn reason(report: &Report) -> &str {
        match &report.outcome {
            Outcome::Failed(reason) => reason,
            other => panic!("not a failure: {other:?}"),
        }
    }

    #[test]
    fn each_thing_that_is_wrong_with_a_project_has_its_own_reason() {
        fake("");
        let edit = set("commit_docs", "false");
        let (_dir, target) = project("{}");
        let file = target.root.join(".planning/config.json");
        let run = |target: &Target| {
            let report = apply_to_project(&edit, target, false);
            assert_eq!(report.current, None);
            assert_eq!(calls(target), "");
            reason(&report).to_owned()
        };
        std::fs::write(&file, "{").unwrap();
        let broken = run(&target);
        assert!(broken.contains("no longer parses"), "{broken}");
        std::fs::remove_file(&file).unwrap();
        let missing = run(&target);
        assert!(missing.ends_with("config.json does not exist"), "{missing}");
        assert!(!file.exists());
        // A folder can be opened but not read as a file, also by root.
        std::fs::create_dir(&file).unwrap();
        let unreadable = run(&target);
        assert!(unreadable.contains("cannot be read"), "{unreadable}");
        assert!(!unreadable.contains("no longer parses"), "{unreadable}");
        let gone = run(&Target {
            label: "gone".to_owned(),
            root: target.root.join("gone"),
        });
        assert!(gone.contains("folder does not exist"), "{gone}");
    }

    #[test]
    fn a_success_that_left_another_value_is_a_failure_that_names_it() {
        let (_dir, target) = project(r#"{"commit_docs":true}"#);
        fake_that_stores(r#"{"commit_docs":true,"mode":"yolo"}"#);
        let report = apply_to_project(&set("commit_docs", "false"), &target, false);
        assert_eq!(report.current.as_deref(), Some("true"));
        assert!(
            reason(&report).ends_with("the file holds true"),
            "{report:?}"
        );
        assert_eq!(calls(&target), "config-set commit_docs false\n");
    }

    #[test]
    fn a_project_with_an_active_workstream_is_not_changed() {
        let (_dir, target) = project("{}");
        std::fs::write(target.root.join(".planning/active-workstream"), "api").unwrap();
        fake_that_stores(r#"{"commit_docs":false}"#);
        let report = apply_to_project(&set("commit_docs", "false"), &target, false);
        assert!(reason(&report).contains("workstream"), "{report:?}");
        assert_eq!(calls(&target), "");
    }

    #[test]
    fn a_dry_run_changes_nothing() {
        let (_dir, target) = project("{}");
        fake_that_stores(r#"{"commit_docs":false}"#);
        let report = apply_to_project(&set("commit_docs", "false"), &target, true);
        assert_eq!(report.outcome, Outcome::WouldChange);
        assert_eq!(calls(&target), "");
    }

    #[test]
    fn a_gsd_tools_that_hangs_is_stopped() {
        let (_dir, target) = project("{}");
        fake("exec sleep 30");
        let started = std::time::Instant::now();
        let edit = set("commit_docs", "false");
        let report = apply_within(&edit, &target, false, Duration::from_secs(1));
        assert!(
            reason(&report).contains("timed out after 1 s"),
            "{report:?}"
        );
        assert!(!reason(&report).contains("press r"), "{report:?}");
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn parallelization_keeps_the_members_nobody_named() {
        let object = r#"{"parallelization":{"enabled":false,"max_concurrent_agents":3}}"#;
        for (edit, wanted) in [
            (
                set("parallelization", "true"),
                r#"{"enabled":true,"max_concurrent_agents":3}"#,
            ),
            (
                set("parallelization.enabled", "true"),
                r#"{"enabled":true,"max_concurrent_agents":3}"#,
            ),
            (
                set("parallelization.task_level", "true"),
                r#"{"enabled":false,"task_level":true,"max_concurrent_agents":3}"#,
            ),
            (
                unset("parallelization.enabled"),
                r#"{"max_concurrent_agents":3}"#,
            ),
        ] {
            let (_dir, target) = project(object);
            fake_that_stores(&format!(r#"{{"parallelization":{wanted}}}"#));
            let report = apply_to_project(&edit, &target, false);
            assert_eq!(report.outcome, Outcome::Changed, "{edit:?}");
            let sent = calls(&target);
            let sent = sent.trim_end().strip_prefix("config-set parallelization ");
            let sent: Value = serde_json::from_str(sent.expect("one whole-value call")).unwrap();
            assert_eq!(sent, serde_json::from_str::<Value>(wanted).unwrap());

            std::fs::remove_file(target.root.join("argv.log")).unwrap();
            let again = apply_to_project(&edit, &target, false);
            assert_eq!(again.outcome, Outcome::Unchanged, "{edit:?}");
            assert_eq!(calls(&target), "");
        }
    }

    #[test]
    fn parallelization_in_its_other_shapes() {
        let planned = |edit: &ConfigEdit, config: &str| {
            edit.plan(&parse_gsd_config(config).unwrap())
                .map(|calls| calls.iter().map(ConfigSetCall::args).collect::<Vec<_>>())
        };
        let whole = |value: &str| {
            Ok(vec![vec![
                "config-set".to_owned(),
                PARALLELIZATION.to_owned(),
                value.to_owned(),
            ]])
        };
        let task_level = set("parallelization.task_level", "true");
        let flag = r#"{"parallelization":true}"#;
        assert_eq!(
            planned(&task_level, flag),
            whole(r#"{"enabled":true,"task_level":true}"#)
        );
        assert_eq!(planned(&task_level, "{}"), whole(r#"{"task_level":true}"#));
        // Nothing to unset, so the boolean stays one and no object appears.
        for config in [flag, "{}"] {
            let edit = unset("parallelization.task_level");
            assert_eq!(planned(&edit, config), Ok(Vec::new()));
        }
        assert_eq!(planned(&unset(PARALLELIZATION), flag), whole("null"));
        let malformed = r#"{"parallelization":"yes"}"#;
        assert!(planned(&task_level, malformed).is_err());
        assert_eq!(
            planned(&set(PARALLELIZATION, "true"), malformed),
            whole("true")
        );
        assert_eq!(planned(&unset(PARALLELIZATION), malformed), whole("null"));
    }

    #[test]
    fn agent_skills_are_unset_one_type_after_the_other() {
        let (_dir, target) = project(r#"{"agent_skills":{"one":["a"],"two":["b"]}}"#);
        fake(
            r#"case "$2" in
                 agent_skills.one) printf '{"agent_skills":{"two":["b"]}}' > .planning/config.json ;;
                 agent_skills.two) printf '{"agent_skills":{}}' > .planning/config.json ;;
               esac"#,
        );
        let edit = unset("agent_skills");
        let report = apply_to_project(&edit, &target, false);
        assert_eq!(report.outcome, Outcome::Changed);
        assert_eq!(
            calls(&target),
            "config-set agent_skills.one null\nconfig-set agent_skills.two null\n"
        );
        let again = apply_to_project(&edit, &target, false);
        assert_eq!(again.outcome, Outcome::Unchanged);

        let (_dir, target) = project(r#"{"agent_skills":{"one":["a"],"two":["b"]}}"#);
        fake(r#"[ "$2" = agent_skills.one ] || { echo "Error: nope" >&2; exit 1; }"#);
        let report = apply_to_project(&edit, &target, false);
        assert_eq!(
            reason(&report),
            "Error: nope (1 of 2 calls had succeeded)",
            "{report:?}"
        );
    }

    #[test]
    fn a_section_is_one_call_that_gsd_tools_may_refuse() {
        let (_dir, target) = project(r#"{"workflow":{"research":true,"verifier":true}}"#);
        fake("echo 'Error: Unknown config key: workflow' >&2; exit 1");
        let report = apply_to_project(&unset("workflow"), &target, false);
        assert!(reason(&report).contains("Unknown config key"), "{report:?}");
        assert_eq!(calls(&target), "config-set workflow null\n");
    }

    #[test]
    fn a_value_is_refused_without_being_shown() {
        for (key, value) in [
            ("commit_docs", "canary"),
            ("phase_naming", "7123"),
            ("parallelization", "canary"),
            ("parallelization.max_concurrent_agents", "canary"),
            ("parallelization.task_levle", "true"),
            ("review.models", r#"{"x":{"api_key":"canary"}}"#),
            ("brave_search", r#"{"key":"canary"}"#),
            ("mode", "-canary"),
            ("mode", "null"),
        ] {
            let refusal = ConfigEdit::set(key, value).expect_err(key);
            assert!(refusal.contains(key), "{key}: {refusal}");
            assert!(!refusal.contains("canary"), "{key}: {refusal}");
            assert!(!refusal.contains("7123"), "{key}: {refusal}");
        }
        assert!(ConfigEdit::set("mode", "null")
            .unwrap_err()
            .contains("config unset mode"));
        let secret = set("brave_search", "sk-canary");
        assert!(!format!("{secret:?} {}", secret.shown_value()).contains("canary"));
        assert!(secret.refusal_for_many().is_some());
        assert!(unset("brave_search").refusal_for_many().is_some());
        assert!(set("commit_docs", "true").refusal_for_many().is_none());
    }

    #[test]
    fn a_row_gives_the_value_in_the_config_not_the_text_on_screen() {
        let config = parse_gsd_config(
            r#"{"workflow":{"research":true,"brand_new":[1]},
                "parallelization":{"enabled":false,"task_level":true},
                "autopause":{"enabled":true},"autopause.enabled":false,
                "git":{"a.b":1,"a":{"b":2}},
                "models":{"api_key":"canary"}}"#,
        )
        .unwrap();
        let row = |key: &str, modelled, shown: &str| {
            ConfigEdit::from_row(&config, key, modelled, shown).map(|edit| (edit.key, edit.value))
        };
        let gives = |path: &str, value: Option<Value>| Ok((path.to_owned(), value));
        let yes = || Some(Value::Bool(true));
        assert_eq!(
            row("research", true, "on screen"),
            gives("workflow.research", yes())
        );
        assert_eq!(
            row("plan_check", true, UNSET_LABEL),
            gives("workflow.plan_check", None)
        );
        assert_eq!(
            row(PARALLELIZATION, true, "false"),
            gives("parallelization.enabled", Some(Value::Bool(false)))
        );
        assert_eq!(
            row("autopause.enabled", true, "true"),
            gives("autopause.enabled", yes())
        );
        assert_eq!(
            row("workflow.brand_new", false, "[1]"),
            gives("workflow.brand_new", Some(serde_json::json!([1])))
        );
        for (key, shown) in [
            ("autopause.enabled", "false"),
            ("git.a.b", "1"),
            ("not_there", "1"),
            ("models", "{}"),
        ] {
            let refusal = row(key, false, shown).expect_err(key);
            assert!(refusal.contains(key), "{refusal}");
            assert!(!refusal.contains("canary"), "{refusal}");
        }
    }

    /// `a` must not lift an allowlist everywhere; the command, where the key is typed out,
    /// can.
    #[test]
    fn an_unset_allowlist_row_is_refused() {
        for config in ["{}", r#"{"capabilities":{"strict_known_registries":null}}"#] {
            let config = parse_gsd_config(config).unwrap();
            for shown in [UNSET_LABEL, "null"] {
                let refusal = ConfigEdit::from_row(&config, STRICT_REGISTRIES, true, shown);
                let refusal = refusal.unwrap_err();
                assert!(refusal.contains("config unset"), "{refusal}");
            }
        }
        let config = r#"{"capabilities":{"strict_known_registries":[]}}"#;
        let config = parse_gsd_config(config).unwrap();
        assert!(ConfigEdit::from_row(&config, STRICT_REGISTRIES, true, "[]").is_ok());
        assert!(ConfigEdit::unset(STRICT_REGISTRIES).is_ok());
    }

    #[test]
    fn an_empty_agent_skills_row_applies_as_unset() {
        let config = parse_gsd_config(r#"{"agent_skills":{}}"#).unwrap();
        let edit = ConfigEdit::from_row(&config, "agent_skills", true, "{}").unwrap();
        assert!(edit.is_unset());
    }

    #[test]
    fn an_unset_takes_a_null_out_of_the_file() {
        let planned = |key: &str, config: &str| {
            let config = parse_gsd_config(config).unwrap();
            let edit = unset(key);
            let calls = edit.plan(&config).unwrap();
            let calls: Vec<String> = calls.iter().map(|call| call.args().join(" ")).collect();
            (calls, edit.shown_current(&config))
        };
        for (key, config, call) in [
            ("mode", r#"{"mode":null}"#, "mode null"),
            (
                "model_profile",
                r#"{"model_profile":null}"#,
                "model_profile null",
            ),
            (
                "workflow.research",
                r#"{"workflow":{"research":null}}"#,
                "workflow.research null",
            ),
            (
                "brand_new.section.name",
                r#"{"brand_new":{"section":{"name":null}}}"#,
                "brand_new.section.name null",
            ),
            (
                "parallelization",
                r#"{"parallelization":null}"#,
                "parallelization null",
            ),
            (
                "parallelization.enabled",
                r#"{"parallelization":null}"#,
                "parallelization null",
            ),
            (
                "parallelization.task_level",
                r#"{"parallelization":{"enabled":true,"task_level":null}}"#,
                r#"parallelization {"enabled":true}"#,
            ),
            (
                "agent_skills",
                r#"{"agent_skills":null}"#,
                "agent_skills null",
            ),
        ] {
            assert_eq!(
                planned(key, config),
                (vec![format!("config-set {call}")], "null".to_owned()),
                "{key} in {config}"
            );
        }
        // A null elsewhere is not the key's.
        for (key, config) in [
            ("workflow.research", r#"{"mode":null}"#),
            ("workflow.research", r#"{"workflow":null}"#),
            ("mode", r#"{"workflow":{"mode":null}}"#),
            (
                "parallelization.task_level",
                r#"{"parallelization":{"enabled":null}}"#,
            ),
        ] {
            assert_eq!(
                planned(key, config),
                (Vec::new(), UNSET_LABEL.to_owned()),
                "{key} in {config}"
            );
        }
    }

    #[test]
    fn a_success_that_left_the_null_is_a_failure() {
        for (key, config) in [
            ("model_profile", r#"{"model_profile":null}"#),
            (
                "parallelization.task_level",
                r#"{"parallelization":{"enabled":true,"task_level":null}}"#,
            ),
        ] {
            let (_dir, target) = project(config);
            fake("");
            let report = apply_to_project(&unset(key), &target, false);
            assert_eq!(report.current.as_deref(), Some("null"), "{key}");
            assert!(
                reason(&report).ends_with("the file holds null"),
                "{report:?}"
            );
        }
    }

    /// A section whose struct drops names it does not know would hide a misspelled key.
    #[test]
    fn a_name_no_section_has_is_left_to_gsd_tools() {
        for (section, name) in [
            ("audit", "enabled"),
            ("autopause", "enabled"),
            ("capabilities", "auto_update"),
            ("claude_orchestration", "enabled"),
            ("dynamic_routing", "max_escalations"),
            ("external_job", "poll_timeout_ms"),
            ("features", "thinking_partner"),
            ("gates", "confirm_transition"),
            ("git", "base_branch"),
            ("graphify", "enabled"),
            ("hooks", "workflow_guard"),
            ("intel", "enabled"),
            ("parallelization", "task_level"),
            ("plan_review", "source_grounding"),
            ("planner", "stall_detection_enabled"),
            ("planning", "commit_docs"),
            ("refactor", "trigger_enabled"),
            ("review", "default_reviewers"),
            ("security", "injection_blocking"),
            ("statusline", "state_format"),
            ("workflow", "research"),
        ] {
            let edit = |name: &str| unset(&format!("{section}.{name}"));
            assert!(edit(name).has_a_field(), "{section}");
            assert!(!edit("no_such_name").has_a_field(), "{section}");
        }
        for key in ["mode", "agent_skills", "workflow", "parallelization"] {
            assert!(unset(key).has_a_field(), "{key}");
        }
        for key in ["no_such_name", "agent_skills.planner", "a.b.c"] {
            assert!(!unset(key).has_a_field(), "{key}");
        }
    }

    #[test]
    fn a_gsd_tools_that_cannot_be_asked_leaves_the_key_unknown() {
        let (_dir, target) = project("{}");
        fake("exec sleep 30");
        let edit = unset("workflow.reserch");
        let report = apply_within(&edit, &target, false, Duration::from_secs(1));
        assert_eq!(
            reason(&report),
            "gsd-tools timed out after 1 s; nothing is confirmed"
        );
        assert_eq!(
            calls(&target),
            "config-set workflow.reserch null --dry-run\n"
        );
    }

    #[test]
    fn a_model_profile_is_compared_as_gsd_tools_stores_it() {
        let (_dir, target) = project(r#"{"model_profile":"quality"}"#);
        let report = apply_to_project(&set("model_profile", "Quality"), &target, false);
        assert_eq!(report.outcome, Outcome::Unchanged);
    }
}
