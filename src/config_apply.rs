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
use crate::state_reader::config_secrets::{display_config_value, UNSET_LABEL};
use crate::state_reader::config_set::{
    cli_parse, json_equal, plan_value, type_name, ConfigSetCall, ConfigSetRefusal,
};
use crate::text::terminal_capped;
use crate::ui::screens::owner_actions::active_workstream_is_set;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::ui::screens::detail::{read_project_config, run_config_calls};

/// How long gsd-tools may take in one project. One call takes about 150 ms, but much
/// longer on a loaded machine.
const PROJECT_BUDGET: Duration = Duration::from_secs(15);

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

    /// The guards of a Config-tab save, and one more: the value must have the type that
    /// this build reads at `key`. gsd-tools stores nearly anything, and one wrong value
    /// makes a project's whole config unreadable for this app.
    fn checked(key: String, value: Option<Value>) -> Result<Self, String> {
        plan_value(&key, value.as_ref()).map_err(refusal_text)?;
        if let Some(value) = &value {
            if !has_the_type_of(&key, value) {
                return Err(format!(
                    "{} does not take this value: gsd-tools would store it as {}",
                    terminal_capped(&key),
                    type_name(value)
                ));
            }
        }
        Ok(Self { key, value })
    }

    /// The value the key gets, as it may be shown.
    pub fn shown_value(&self) -> String {
        shown_value(&self.key, self.value.as_ref())
    }

    /// The gsd-tools calls that bring `config` to this edit. None when it is there.
    fn plan(&self, config: &GsdConfig) -> Result<Vec<ConfigSetCall>, String> {
        let there = match (value_at(config, &self.key), &self.value) {
            (None, None) => true,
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

    /// The value of the key in `config`, as it may be shown.
    fn shown_current(&self, config: &GsdConfig) -> String {
        shown_value(&self.key, value_at(config, &self.key).as_ref())
    }
}

fn refusal_text(refusal: ConfigSetRefusal) -> String {
    format!(
        "{}: {}",
        terminal_capped(&refusal.key),
        refusal.reason_text()
    )
}

/// Whether a config that holds only `value` at `key` is one this build can read.
fn has_the_type_of(key: &str, value: &Value) -> bool {
    let only_this = key.rsplit('.').fold(value.clone(), |inner, segment| {
        Value::Object([(segment.to_owned(), inner)].into_iter().collect())
    });
    parse_gsd_config(&only_this.to_string()).is_some_and(|config| {
        !matches!(
            config.parallelization,
            Some(ParallelizationSetting::Malformed(_))
        )
    })
}

/// The value at the dotted `key`. A null is what an absent key is.
fn value_at(config: &GsdConfig, key: &str) -> Option<Value> {
    let config = serde_json::to_value(config).ok()?;
    key.split('.')
        .try_fold(&config, |at, segment| at.get(segment))
        .filter(|value| !value.is_null())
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
    /// The value was there already; nothing ran.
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
