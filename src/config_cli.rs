//! `gsd-meta-manager config set`: one GSD config value for the named projects.
//!
//! The work is [`gsd_meta_manager::config_apply`]'s, which the Config tab shares. This
//! module finds the projects and prints one line for each as soon as it is done. The exit
//! code is 1 when a project failed or the command was refused, 2 for a usage error.

use std::path::PathBuf;

use crate::cli_targets::{fail, out_line, slots, Slot};
use gsd_meta_manager::cli::ConfigAction;
use gsd_meta_manager::config::{load_config, Config};
use gsd_meta_manager::config_apply::{apply_to_project, ConfigEdit, Outcome, Report, Target};

pub fn run(action: &ConfigAction, config: Option<PathBuf>) -> i32 {
    match apply(action, config) {
        Ok(code) => code,
        Err(message) => fail("config", &message),
    }
}

fn apply(action: &ConfigAction, config: Option<PathBuf>) -> Result<i32, String> {
    let ConfigAction::Set {
        key,
        value,
        projects,
    } = action;
    let edit = ConfigEdit::set(key, value)?;
    let registry =
        load_config(&config.unwrap_or_else(Config::default_path)).map_err(|e| format!("{e:#}"))?;
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let mut failed = false;
    for slot in slots(&registry, &cwd, projects) {
        let report = match slot {
            Slot::Project {
                target,
                alias,
                root,
            } => {
                let label = label(alias, target);
                apply_to_project(&edit, &Target { label, root }, false)
            }
            Slot::Failed {
                target,
                alias,
                message,
                ..
            } => Report::failed(&label(alias, target), &message),
        };
        failed |= matches!(report.outcome, Outcome::Failed(_));
        out_line(&line(&edit, &report));
    }
    Ok(i32::from(failed))
}

/// The alias, else what was typed.
fn label(alias: Option<String>, target: Option<String>) -> String {
    alias.or(target).unwrap_or_default()
}

fn line(edit: &ConfigEdit, report: &Report) -> String {
    let outcome = match &report.outcome {
        Outcome::Changed => "changed".to_owned(),
        Outcome::WouldChange => "would change".to_owned(),
        Outcome::Unchanged => "already set".to_owned(),
        Outcome::Failed(reason) => format!("failed: {reason}"),
    };
    format!(
        "{:<20} {} -> {}  {outcome}",
        report.label,
        report.current.as_deref().unwrap_or("unknown"),
        edit.shown_value()
    )
}
