//! `gsd-meta-manager config set|unset`: one GSD config value for every registered project,
//! or for the named ones.
//!
//! The work is [`gsd_meta_manager::config_apply`]'s, which the Config tab shares. This
//! module finds the projects, prints one line for each as soon as it is done, and then the
//! counts. The exit code is 1 when a project failed (or would) or the command was refused,
//! 2 for a usage error.

use std::path::PathBuf;

use crate::cli_targets::{fail, out_line, slots, Slot};
use gsd_meta_manager::cli::ConfigAction;
use gsd_meta_manager::config::{load_config, Config};
use gsd_meta_manager::config_apply::{
    apply_to_project, ConfigEdit, Counts, Outcome, Report, Target,
};

pub fn run(action: &ConfigAction, config: Option<PathBuf>) -> i32 {
    match apply(action, config) {
        Ok(code) => code,
        Err(message) => fail("config", &message),
    }
}

fn apply(action: &ConfigAction, config: Option<PathBuf>) -> Result<i32, String> {
    let (edit, scope) = match action {
        ConfigAction::Set { key, value, scope } => (ConfigEdit::set(key, value)?, scope),
        ConfigAction::Unset { key, scope } => (ConfigEdit::unset(key)?, scope),
    };
    if scope.all || scope.projects.len() > 1 {
        if let Some(refusal) = edit.refusal_for_many() {
            return Err(refusal);
        }
    }
    let path = config.unwrap_or_else(Config::default_path);
    let registry = load_config(&path).map_err(|e| format!("{e:#}"))?;
    if scope.all && registry.projects.is_empty() {
        return Err(format!("no project is registered in {}", path.display()));
    }
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let mut reports = Vec::new();
    // Without names, `slots` returns every registered project.
    for slot in slots(&registry, &cwd, &scope.projects) {
        let report = match slot {
            Slot::Project {
                target,
                alias,
                root,
            } => {
                let label = label(alias, target);
                apply_to_project(&edit, &Target { label, root }, scope.dry_run)
            }
            Slot::Failed {
                target,
                alias,
                message,
                ..
            } => Report::failed(&label(alias, target), &message),
        };
        out_line(&line(&edit, &report));
        reports.push(report);
    }
    let counts = Counts::of(&reports);
    out_line(&summary(&edit, counts, scope.dry_run));
    Ok(i32::from(counts.failed > 0))
}

/// The alias, else what was typed.
fn label(alias: Option<String>, target: Option<String>) -> String {
    alias.or(target).unwrap_or_default()
}

/// What a project that needs no change is.
fn already(edit: &ConfigEdit) -> &'static str {
    if edit.is_unset() {
        "already unset"
    } else {
        "already set"
    }
}

fn line(edit: &ConfigEdit, report: &Report) -> String {
    let outcome = match &report.outcome {
        Outcome::Changed => "changed".to_owned(),
        Outcome::WouldChange => "would change".to_owned(),
        Outcome::Unchanged => already(edit).to_owned(),
        Outcome::Failed(reason) => format!("failed: {reason}"),
    };
    format!(
        "{:<20} {} -> {}  {outcome}",
        report.label,
        report.current.as_deref().unwrap_or("unknown"),
        edit.shown_value()
    )
}

fn summary(edit: &ConfigEdit, counts: Counts, dry_run: bool) -> String {
    let (start, change) = if dry_run {
        ("Dry run: ", "would change")
    } else {
        ("", "changed")
    };
    format!(
        "{start}{} {change}, {} {}, {} failed",
        counts.changed,
        counts.unchanged,
        already(edit),
        counts.failed
    )
}
