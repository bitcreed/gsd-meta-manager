//! `gsd-meta-manager config set` through the real binary, with a fake `gsd-tools`.
//!
//! Everything the binary may read or write is in a temporary folder: the registry
//! (`--config`), the home and XDG folders, the folders where it looks for gsd-core, and
//! the projects. `PATH` starts with a folder that holds the fake, a shell script that
//! notes its arguments in `argv.log` in its working directory. In a project, the file
//! `fail` makes it exit 1 with that text, and `after.json` is what it stores.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const KEY: &str = "workflow.auto_prune_state";
const ON: &str = r#"{"workflow":{"auto_prune_state":true}}"#;
const FAKE: &str = r#"#!/bin/sh
echo "$*" >> argv.log
if [ -f fail ]; then cat fail >&2; exit 1; fi
if [ -f after.json ]; then cp after.json .planning/config.json; fi
"#;

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Ran {
    /// The one stdout line about `label`.
    fn line(&self, label: &str) -> &str {
        let mut lines = self
            .stdout
            .lines()
            .filter(|line| line.split_whitespace().next() == Some(label));
        let line = lines.next().unwrap_or_else(|| {
            panic!("no line for {label}: {:?} / {:?}", self.stdout, self.stderr)
        });
        assert_eq!(lines.next(), None, "two lines for {label}");
        line
    }
}

impl Fixture {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for dir in ["bin", "home", "projects"] {
            std::fs::create_dir(root.join(dir)).unwrap();
        }
        let tool = root.join("bin/gsd-tools");
        std::fs::write(&tool, FAKE).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fixture = Self { _tmp: tmp, root };
        fixture.register(&[]);
        fixture
    }

    fn register(&self, aliases: &[&str]) {
        let projects: serde_json::Map<String, serde_json::Value> = aliases
            .iter()
            .map(|alias| {
                let entry = serde_json::json!({"path": self.project(alias), "added": "2026-12-24"});
                ((*alias).to_owned(), entry)
            })
            .collect();
        let registry = serde_json::json!({"version": 2, "projects": projects});
        std::fs::write(self.root.join("registry.json"), registry.to_string()).unwrap();
    }

    fn project(&self, alias: &str) -> PathBuf {
        self.root.join("projects").join(alias)
    }

    /// Make the project `alias`, whose `config.json` holds `config`, if any.
    fn make(&self, alias: &str, config: Option<&str>) -> PathBuf {
        let project = self.project(alias);
        std::fs::create_dir_all(project.join(".planning")).unwrap();
        if let Some(config) = config {
            std::fs::write(config_file(&project), config).unwrap();
        }
        project
    }

    fn run(&self, args: &[&str]) -> Ran {
        let home = self.root.join("home");
        let out = Command::new(env!("CARGO_BIN_EXE_gsd-meta-manager"))
            .env("HOME", &home)
            .env("GSD_HOME", &home)
            .env("CLAUDE_CONFIG_DIR", home.join("claude"))
            .env("CODEX_HOME", home.join("codex"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .current_dir(&home)
            .arg("--config")
            .arg(self.root.join("registry.json"))
            .arg("config")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("the binary runs");
        Ran {
            code: out.status.code(),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    }
}

fn config_file(project: &Path) -> PathBuf {
    project.join(".planning/config.json")
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// The arguments of each gsd-tools run in `project`; `None` when there was none.
fn argv_log(project: &Path) -> Option<String> {
    std::fs::read_to_string(project.join("argv.log")).ok()
}

#[test]
fn set_changes_a_project_named_by_alias_or_path_through_gsd_tools() {
    for by_path in [false, true] {
        let fixture = Fixture::new();
        let project = fixture.make("good", Some("{}"));
        std::fs::write(project.join("after.json"), ON).unwrap();
        fixture.register(&["good"]);
        let path = project.display().to_string();

        let ran = fixture.run(&["set", KEY, "true", if by_path { &path } else { "good" }]);

        assert_eq!(ran.code, Some(0), "{}", ran.stderr);
        let line = ran.line("good");
        assert!(line.contains("(unset) -> true"), "{line}");
        assert!(line.ends_with("  changed"), "{line}");
        assert_eq!(
            argv_log(&project).as_deref(),
            Some("config-set workflow.auto_prune_state true\n")
        );
        assert_eq!(text(&config_file(&project)), ON);
    }
}

#[test]
fn a_value_that_is_there_already_runs_nothing() {
    let fixture = Fixture::new();
    let project = fixture.make("good", Some(ON));
    fixture.register(&["good"]);
    let ran = fixture.run(&["set", KEY, "true", "good"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    let line = ran.line("good");
    assert!(line.contains("true -> true"), "{line}");
    assert!(line.ends_with("  already set"), "{line}");
    assert_eq!(argv_log(&project), None);
}

#[test]
fn a_gsd_tools_that_fails_or_stores_nothing_is_never_reported_as_a_change() {
    let fixture = Fixture::new();
    let refused = fixture.make("refused", Some("{}"));
    std::fs::write(refused.join("fail"), "Error: no such thing\n").unwrap();
    let ignored = fixture.make("ignored", Some("{}"));
    fixture.register(&["refused", "ignored"]);

    let ran = fixture.run(&["set", KEY, "true", "refused"]);
    assert_eq!(ran.code, Some(1));
    let line = ran.line("refused");
    assert!(line.contains("failed: Error: no such thing"), "{line}");
    assert!(argv_log(&refused).is_some());

    let ran = fixture.run(&["set", KEY, "true", "ignored"]);
    assert_eq!(ran.code, Some(1));
    let line = ran.line("ignored");
    assert!(
        line.contains("failed: ") && line.contains("(unset)"),
        "{line}"
    );
    assert!(!line.contains("changed"), "{line}");
    assert!(argv_log(&ignored).is_some());
}

#[test]
fn a_project_without_a_config_file_fails_and_gets_none() {
    let fixture = Fixture::new();
    let project = fixture.make("bare", None);
    std::fs::write(project.join("after.json"), ON).unwrap();
    fixture.register(&["bare"]);
    let ran = fixture.run(&["set", KEY, "true", "bare"]);
    assert_eq!(ran.code, Some(1));
    let line = ran.line("bare");
    assert!(line.contains("unknown -> true  failed: "), "{line}");
    assert!(line.contains("does not exist"), "{line}");
    assert_eq!(argv_log(&project), None);
    assert!(!config_file(&project).exists());
}

/// gsd-tools would store both, and this app could then not read the file.
#[test]
fn a_value_of_the_wrong_type_is_refused_before_any_project_is_touched() {
    let fixture = Fixture::new();
    let project = fixture.make("good", Some("{}"));
    fixture.register(&["good"]);
    for (key, value) in [(KEY, "yes"), ("phase_naming", "12")] {
        let ran = fixture.run(&["set", key, value, "good"]);
        assert_eq!(ran.code, Some(1), "{key}");
        assert!(ran.stderr.starts_with("config: "), "{}", ran.stderr);
        assert!(ran.stderr.contains(key), "{}", ran.stderr);
        assert!(!ran.stderr.contains(value), "{}", ran.stderr);
        assert_eq!(ran.stdout, "");
        assert_eq!(argv_log(&project), None);
    }
}

const FIVE: [&str; 5] = ["a-good", "b-has", "c-gone", "d-broken", "e-refused"];

/// One project to change among one that has the value and three that fail.
fn five_projects(before: &str, after: &str) -> Fixture {
    let fixture = Fixture::new();
    let good = fixture.make("a-good", Some(before));
    std::fs::write(good.join("after.json"), after).unwrap();
    fixture.make("b-has", Some(after));
    fixture.make("d-broken", Some("{"));
    let refused = fixture.make("e-refused", Some(before));
    std::fs::write(refused.join("fail"), "Error: read-only\n").unwrap();
    fixture.register(&FIVE);
    fixture
}

impl Fixture {
    /// The `config.json` of each project, as bytes.
    fn configs(&self) -> Vec<Option<Vec<u8>>> {
        FIVE.iter()
            .map(|alias| std::fs::read(config_file(&self.project(alias))).ok())
            .collect()
    }
}

fn labels(ran: &Ran) -> Vec<&str> {
    let lines = ran.stdout.lines().count();
    ran.stdout
        .lines()
        .take(lines - 1)
        .map(|line| line.split_whitespace().next().unwrap())
        .collect()
}

#[test]
fn all_changes_what_it_can_and_counts_the_rest() {
    let fixture = five_projects("{}", ON);
    let ran = fixture.run(&["set", KEY, "true", "--all"]);
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    assert_eq!(labels(&ran), FIVE);
    assert!(ran.line("a-good").ends_with("  changed"));
    assert!(ran.line("b-has").ends_with("  already set"));
    assert!(ran.line("c-gone").contains("unknown -> true  failed: "));
    assert!(ran.line("d-broken").contains("unknown -> true  failed: "));
    assert!(ran.line("e-refused").contains("failed: Error: read-only"));
    assert_eq!(
        ran.stdout.lines().last(),
        Some("1 changed, 1 already set, 3 failed")
    );
    assert_eq!(text(&config_file(&fixture.project("a-good"))), ON);
    assert!(!fixture.project("c-gone").exists());
}

#[test]
fn unset_sends_null_and_leaves_a_project_without_the_key_alone() {
    let fixture = five_projects(ON, "{}");
    let ran = fixture.run(&["unset", KEY, "--all"]);
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    let changed = ran.line("a-good");
    assert!(changed.ends_with("true -> (unset)  changed"), "{changed}");
    assert_eq!(
        argv_log(&fixture.project("a-good")).as_deref(),
        Some("config-set workflow.auto_prune_state null\n")
    );
    assert!(ran.line("b-has").ends_with("  already unset"));
    assert_eq!(argv_log(&fixture.project("b-has")), None);
    assert_eq!(
        ran.stdout.lines().last(),
        Some("1 changed, 1 already unset, 3 failed")
    );
}

#[test]
fn unset_removes_a_null_and_shows_it() {
    let fixture = Fixture::new();
    let project = fixture.make("good", Some(r#"{"model_profile":null}"#));
    std::fs::write(project.join("after.json"), "{}").unwrap();
    fixture.register(&["good"]);
    let ran = fixture.run(&["unset", "model_profile", "--all"]);
    assert_eq!(ran.code, Some(0), "{} {}", ran.stdout, ran.stderr);
    let line = ran.line("good");
    assert!(line.ends_with("null -> (unset)  changed"), "{line}");
    assert_eq!(
        argv_log(&project).as_deref(),
        Some("config-set model_profile null\n")
    );
    assert_eq!(text(&config_file(&project)), "{}");
}

const MISSPELLED: &str = "workflow.reserch";
const QUESTION: &str = "config-set workflow.reserch null --dry-run\n";

/// Two projects without `workflow.reserch`. With `fail`, their gsd-tools fails with it.
fn two_projects(fail: Option<&str>) -> (Fixture, [PathBuf; 2]) {
    let fixture = Fixture::new();
    let projects = [("one", "{}"), ("two", ON)].map(|(alias, config)| {
        let project = fixture.make(alias, Some(config));
        if let Some(fail) = fail {
            std::fs::write(project.join("fail"), fail).unwrap();
        }
        project
    });
    fixture.register(&["one", "two"]);
    (fixture, projects)
}

#[test]
fn unset_fails_when_gsd_tools_does_not_know_an_absent_key() {
    for error in [
        "Error: Unknown config key: \"workflow.reserch\"",
        "Error: something else",
    ] {
        let (fixture, projects) = two_projects(Some(&format!("{error}\n")));
        let ran = fixture.run(&["unset", MISSPELLED, "--all"]);
        assert_eq!(ran.code, Some(1), "{}", ran.stdout);
        for (alias, project) in ["one", "two"].iter().zip(&projects) {
            let line = ran.line(alias);
            assert!(line.contains(&format!("failed: {error}")), "{line}");
            assert_eq!(argv_log(project).as_deref(), Some(QUESTION), "{alias}");
        }
        assert_eq!(
            ran.stdout.lines().last(),
            Some("0 changed, 0 already unset, 2 failed")
        );
    }
}

#[test]
fn unset_of_an_absent_key_that_gsd_tools_knows_changes_nothing() {
    let (fixture, projects) = two_projects(None);
    let ran = fixture.run(&["unset", MISSPELLED, "--all"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stdout);
    for (alias, (project, config)) in ["one", "two"].iter().zip(projects.iter().zip(["{}", ON])) {
        assert!(ran.line(alias).ends_with("  already unset"));
        assert_eq!(argv_log(project).as_deref(), Some(QUESTION), "{alias}");
        assert_eq!(text(&config_file(project)), config);
    }
}

/// gsd-tools refuses two of these names, which this app sets in another way.
#[test]
fn unset_of_an_absent_key_this_build_has_a_field_for_asks_nobody() {
    let (fixture, projects) = two_projects(Some("Error: Unknown config key\n"));
    for key in [
        "workflow.research",
        "parallelization.task_level",
        "agent_skills",
        "mode",
    ] {
        let ran = fixture.run(&["unset", key, "--all"]);
        assert_eq!(ran.code, Some(0), "{key}: {}", ran.stdout);
        for (alias, project) in ["one", "two"].iter().zip(&projects) {
            assert!(ran.line(alias).ends_with("  already unset"), "{key}");
            assert_eq!(argv_log(project), None, "{key}");
        }
    }
}

#[test]
fn neither_a_dry_run_nor_a_set_asks_whether_a_key_is_known() {
    let (fixture, projects) = two_projects(None);
    let ran = fixture.run(&["unset", MISSPELLED, "--all", "--dry-run"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stdout);
    assert_eq!(argv_log(&projects[0]), None);
    let stored = r#"{"workflow":{"reserch":true}}"#;
    std::fs::write(projects[0].join("after.json"), stored).unwrap();
    for ends_with in ["  changed", "  already set"] {
        let ran = fixture.run(&["set", MISSPELLED, "true", "one"]);
        assert_eq!(ran.code, Some(0), "{}", ran.stdout);
        assert!(ran.line("one").ends_with(ends_with), "{}", ran.stdout);
        assert_eq!(
            argv_log(&projects[0]).as_deref(),
            Some("config-set workflow.reserch true\n")
        );
    }
}

#[test]
fn a_dry_run_runs_nothing_and_changes_no_file() {
    let fixture = five_projects("{}", ON);
    let before = fixture.configs();
    let ran = fixture.run(&["set", KEY, "true", "--all", "--dry-run"]);
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    assert_eq!(labels(&ran), FIVE);
    assert!(ran
        .line("a-good")
        .ends_with("(unset) -> true  would change"));
    // A gsd-tools that would refuse is not known without running it.
    assert_eq!(
        ran.stdout.lines().last(),
        Some("Dry run: 2 would change, 1 already set, 2 failed")
    );
    assert_eq!(fixture.configs(), before);
    for alias in FIVE {
        assert_eq!(argv_log(&fixture.project(alias)), None, "{alias}");
    }

    let ran = fixture.run(&["set", KEY, "true", "a-good", "b-has", "--dry-run"]);
    assert_eq!(ran.code, Some(0), "{}", ran.stdout);
}

#[test]
fn the_projects_are_named_or_all() {
    let fixture = five_projects("{}", ON);
    for args in [
        &["set", KEY, "true"][..],
        &["unset", KEY],
        &["set", KEY, "true", "--all", "a-good"],
        &["unset", KEY, "a-good", "--all"],
    ] {
        let ran = fixture.run(args);
        assert_eq!(ran.code, Some(2), "{args:?}");
        assert_eq!(ran.stdout, "", "{args:?}");
    }
    assert_eq!(argv_log(&fixture.project("a-good")), None);
}

#[test]
fn all_without_a_registered_project_is_an_error() {
    let fixture = Fixture::new();
    let ran = fixture.run(&["set", KEY, "true", "--all"]);
    assert_eq!(ran.code, Some(1));
    assert_eq!(ran.stdout, "");
    assert!(
        ran.stderr.contains("no project is registered"),
        "{}",
        ran.stderr
    );
}

const API_KEY: &str = "sk-canary-0123";

#[test]
fn an_api_key_is_never_changed_in_more_than_one_project() {
    let fixture = five_projects("{}", ON);
    for args in [
        &["set", "brave_search", API_KEY, "--all"][..],
        &["set", "brave_search", API_KEY, "a-good", "b-has"],
        &["unset", "brave_search", "--all"],
    ] {
        let ran = fixture.run(args);
        assert_eq!(ran.code, Some(1), "{args:?}");
        assert_eq!(ran.stdout, "", "{args:?}");
        assert!(ran.stderr.contains("brave_search"), "{}", ran.stderr);
        assert!(!ran.stderr.contains(API_KEY), "{}", ran.stderr);
    }
    for alias in FIVE {
        assert_eq!(argv_log(&fixture.project(alias)), None, "{alias}");
    }
}

#[test]
fn an_api_key_set_in_one_project_is_not_shown() {
    let fixture = Fixture::new();
    let good = fixture.make("good", Some("{}"));
    let stored = format!(r#"{{"brave_search":"{API_KEY}"}}"#);
    std::fs::write(good.join("after.json"), &stored).unwrap();
    let refused = fixture.make("refused", Some("{}"));
    std::fs::write(refused.join("fail"), format!("Error: bad {API_KEY}\n")).unwrap();
    fixture.register(&["good", "refused"]);
    for (alias, code) in [("good", 0), ("refused", 1)] {
        let ran = fixture.run(&["set", "brave_search", API_KEY, alias]);
        assert_eq!(ran.code, Some(code), "{alias}: {}", ran.stdout);
        assert!(!ran.stdout.contains(API_KEY), "{}", ran.stdout);
        assert!(!ran.stderr.contains(API_KEY), "{}", ran.stderr);
        // It did reach gsd-tools.
        assert!(argv_log(&fixture.project(alias)).unwrap().contains(API_KEY));
    }
    assert_eq!(text(&config_file(&good)), stored);
}
