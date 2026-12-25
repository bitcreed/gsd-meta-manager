//! Binary-level checks for the positional launch target (quick 260930-vvk), and for
//! what `add`, `remove` and `list` print.
//!
//! A refused target must exit 1 BEFORE any terminal setup (D-03). The exit
//! code is itself evidence of that: a run that reached `tui::init()` with no
//! TTY dies differently, so `Some(1)` plus an empty alternate-screen trace on
//! stdout pins the refusal to the pre-TUI branch.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The alternate-screen enter sequence `tui::init()` writes.
const ALT_SCREEN_ENTER: &str = "\x1b[?1049h";

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().expect("canonicalize")
}

/// Run the freshly built binary against a scratch config, with XDG dirs inside
/// the tempdir so the developer's real config and log dir are never touched,
/// and stdin from /dev/null so a run that wrongly reached the TUI cannot hang.
fn run_bin(tmp: &Path, config: &Path, args: &[&str]) -> std::process::Output {
    command(tmp, config, args)
        .output()
        .expect("the binary runs")
}

/// What [`run_bin`] runs.
fn command(tmp: &Path, config: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gsd-meta-manager"));
    command
        .env("XDG_DATA_HOME", tmp.join("xdg-data"))
        .env("XDG_CONFIG_HOME", tmp.join("xdg-config"))
        .arg("--config")
        .arg(config)
        .args(args)
        .stdin(Stdio::null());
    command
}

fn assert_refused_before_the_tui(out: &std::process::Output, needle: &str, hint: &str) {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(1),
        "a refused target must exit exactly 1 before terminal setup; stderr: {stderr}"
    );
    assert!(
        stderr.contains(needle),
        "stderr does not name {needle:?}: {stderr}"
    );
    assert!(
        stderr.contains(hint),
        "stderr lacks the hint {hint:?}: {stderr}"
    );
    assert!(
        !stdout.contains(ALT_SCREEN_ENTER),
        "the alternate screen was entered before the refusal: {stdout:?}"
    );
}

#[test]
fn an_existing_unregistered_path_is_refused_before_the_tui() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let unregistered = root.join("unregistered");
    std::fs::create_dir_all(&unregistered).expect("dir");
    let config = root.join("config.json");

    let out = run_bin(&root, &config, &[unregistered.to_str().unwrap()]);
    let path = unregistered.display().to_string();
    assert_refused_before_the_tui(&out, &path, "not a GSD project");
}

#[test]
fn a_registered_alias_named_list_still_runs_the_list_subcommand() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let project = root.join("list");
    std::fs::create_dir_all(project.join(".planning")).expect("project dir");
    let config = root.join("config.json");

    let added = run_bin(&root, &config, &["add", project.to_str().unwrap()]);
    assert!(
        added.status.success(),
        "registering <tmp>/list failed: {}",
        String::from_utf8_lossy(&added.stderr)
    );

    let out = run_bin(&root, &config, &["list"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "`list` must run the subcommand even with a project aliased `list` (D-01); stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("ALIAS"), "no list table header: {stdout}");
    assert!(
        stdout.contains("list"),
        "the `list` project is not listed: {stdout}"
    );
    assert!(
        !stdout.contains(ALT_SCREEN_ENTER),
        "the TUI started: {stdout:?}"
    );
}

#[test]
fn an_unknown_alias_is_refused_before_the_tui() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");

    let out = run_bin(&root, &config, &["no-such-alias-vvk"]);
    assert_refused_before_the_tui(&out, "no-such-alias-vvk", "gsd-meta-manager add");
}

/// Make a GSD project of the folder `name` in `root`.
fn project(root: &Path, name: &str) -> String {
    let project = root.join(name);
    std::fs::create_dir_all(project.join(".planning")).expect("project dir");
    std::fs::write(project.join(".planning/STATE.md"), "state\n").expect("STATE.md");
    project.to_str().expect("a UTF-8 path").to_string()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Two projects in folders of the same name. The command is run by a shell, as if copied.
#[cfg(unix)]
#[test]
fn the_add_command_suggested_for_a_taken_folder_name_works() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    let first = run_bin(&root, &config, &["add", &project(&root, "demo")]);
    assert!(first.status.success(), "{}", stderr(&first));

    let second = project(&root, "my work/demo");
    let refused = run_bin(&root, &config, &[&second]);
    let hint = format!("gsd-meta-manager add '{second}' demo-2");
    assert_refused_before_the_tui(&refused, &second, &hint);

    let arguments = hint.strip_prefix("gsd-meta-manager ").expect("the program");
    let added = Command::new("sh")
        .args(["-c", &format!("\"$0\" --config \"$1\" {arguments}")])
        .arg(env!("CARGO_BIN_EXE_gsd-meta-manager"))
        .arg(&config)
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .output()
        .expect("sh runs");
    assert!(added.status.success(), "{}", stderr(&added));
    let list = stdout(&run_bin(&root, &config, &["list"]));
    assert!(list.contains("demo-2") && list.contains(&second), "{list}");
}

#[test]
fn a_taken_alias_is_refused_with_a_command_that_exists() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    run_bin(&root, &config, &["add", &project(&root, "demo")]);
    let other = project(&root, "my work/demo");
    let out = run_bin(&root, &config, &["add", &other]);
    assert_eq!(out.status.code(), Some(1));
    let hint = format!("gsd-meta-manager add '{other}' <alias>");
    assert!(stderr(&out).contains(&hint), "{}", stderr(&out));
}

#[test]
fn adding_a_project_twice_says_that_it_is_registered() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    let path = project(&root, "demo");
    run_bin(&root, &config, &["add", &path]);
    let out = run_bin(&root, &config, &["add", &path]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out).trim_end(),
        "Error: this project is already registered as 'demo'"
    );
}

/// One folder is one project: a second alias is refused with the one it has.
#[cfg(unix)]
#[test]
fn a_registered_folder_is_refused_under_another_alias() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    let demo = project(&root, "demo");
    let second = project(&root, "my work/demo");
    let link = root.join("link");
    std::os::unix::fs::symlink(&demo, &link).expect("symlink");
    let link = link.to_str().expect("a UTF-8 path");
    assert_eq!(
        run_bin(&root, &config, &["add", &demo]).status.code(),
        Some(0)
    );
    let refused = |args: &[&str], alias: &str| {
        let before = std::fs::read(&config).expect("config.json");
        let out = run_bin(&root, &config, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stdout(&out));
        assert_eq!(
            stderr(&out).trim_end(),
            format!("Error: this project is already registered as '{alias}'"),
            "{args:?}"
        );
        assert_eq!(std::fs::read(&config).expect("config.json"), before);
    };
    refused(&["add", &demo, "other"], "demo");
    refused(&["add", link, "other"], "demo");

    // The alias that follows from the folder name belongs to another project.
    let added = run_bin(&root, &config, &["add", &second, "demo-2"]);
    assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
    refused(&["add", &second], "demo-2");

    // A config from before this rule may hold two aliases of one folder.
    let text = std::fs::read_to_string(&config).expect("config.json");
    let mut json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let entry = json["projects"]["demo"].clone();
    json["projects"]["also"] = entry;
    std::fs::write(&config, json.to_string()).expect("config.json");
    refused(&["add", &demo, "third"], "also");
}

#[test]
fn an_empty_list_and_an_unknown_alias_say_how_to_go_on() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let config = tmp.path().join("config.json");
    let list = run_bin(tmp.path(), &config, &["list"]);
    assert_eq!(list.status.code(), Some(0));
    assert_eq!(
        stdout(&list).trim_end(),
        "No projects registered. Add one: gsd-meta-manager add <path>"
    );
    assert_eq!(stderr(&list), "", "also not about a missing log folder");
    let remove = run_bin(tmp.path(), &config, &["remove", "nope"]);
    assert_eq!(remove.status.code(), Some(1));
    assert_eq!(
        stderr(&remove).trim_end(),
        "Error: Project not found: nope (registered aliases: gsd-meta-manager list)"
    );
}

#[cfg(unix)]
#[test]
fn control_characters_in_a_path_do_not_reach_the_terminal() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    let path = project(&root, "ev\u{1b}[31mil/demo");
    let other = project(&root, "also\u{1b}[31m/demo");
    let bare = root.join("no\u{1b}[31m/project");
    std::fs::create_dir_all(&bare).expect("dir");
    for (args, code) in [
        (vec!["add", &path], 0),
        (vec!["list"], 0),
        (vec!["add", &other], 1),
        (vec!["add", bare.to_str().unwrap()], 1),
    ] {
        let out = run_bin(&root, &config, &args);
        let shown = stdout(&out) + &stderr(&out);
        assert_eq!(out.status.code(), Some(code), "{shown:?}");
        assert!(shown.contains("[31m"), "the path is missing: {shown:?}");
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn list_survives_a_stdout_that_cannot_be_written() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = canon(tmp.path());
    let config = root.join("config.json");
    run_bin(&root, &config, &["add", &project(&root, "demo")]);
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full");
    let out = command(&root, &config, &["list"])
        .stdout(full)
        .output()
        .expect("the binary runs");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
}

#[cfg(target_os = "linux")]
#[test]
fn old_log_files_are_deleted() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let logs = tmp.path().join("xdg-data/gsd-meta-manager");
    std::fs::create_dir_all(&logs).expect("log dir");
    std::fs::write(logs.join("notes.txt"), "mine").expect("notes");
    for day in 1..=20 {
        let name = format!("gsd-meta-manager.log.2026-01-{day:02}");
        std::fs::write(logs.join(name), "old").expect("log");
    }
    let out = run_bin(tmp.path(), &tmp.path().join("config.json"), &["list"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let files: Vec<_> = std::fs::read_dir(&logs)
        .expect("log dir")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(files.contains(&"notes.txt".into()), "{files:?}");
    assert_eq!(files.len(), 15, "{files:?}");
}
