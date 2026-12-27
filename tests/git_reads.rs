//! Reads of a project's git data take their settings from the user and from this
//! program, whatever the layout of the repository, and give git's own answers.
//!
//! Every test runs in a process with an environment of its own
//! (`common::in_an_environment_of_its_own`), on throwaway repositories.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use common::in_an_environment_of_its_own;
use gsd_meta_manager::agents::{scan_project_with, ProjectAgents};
use gsd_meta_manager::config::Config;
use gsd_meta_manager::registry::{add_project, Alias};
use gsd_meta_manager::state_reader::git_ops::{load_commit_detail, load_git_log, GitLogEntry};

/// The worktree of each fixture, below the project.
const WORKTREE: &str = ".claude/worktrees/agent-a1b2c3d4e5f600718";

/// The shell functions of the fixtures. `$tools` is the folder of the marker command and
/// of `settings`, a git configuration that names it.
const FUNCTIONS: &str = r#"
set -eu
# repository <arguments of git init>: here, two commits, an agent worktree, a changed file
# in both checkouts, and two objects missing: a file of the second commit and the tree of
# the first.
repository() {
    git init -q "$@"
    mkdir -p .planning
    echo '* filter=own' > .gitattributes
    echo one > file.txt
    echo state > .planning/STATE.md
    git add .gitattributes file.txt .planning
    git commit -q -m one
    echo two > data.txt
    echo notes > .planning/notes.md
    git add data.txt .planning
    git commit -q -m two
    git worktree add -q -b worktree-agent-a1b2c3d4e5f600718 "$worktree"
    echo changed > file.txt
    echo changed > "$worktree/file.txt"
    lose HEAD:data.txt
    lose 'HEAD~1^{tree}'
}
lose() {
    id=$(git rev-parse "$1")
    rm -f "$(git rev-parse --git-path objects)/$(echo "$id" | cut -c1-2)/$(echo "$id" | cut -c3-)"
}
"#;

/// One layout of a repository.
struct Row {
    name: &'static str,
    /// Shell code that runs before the sandbox starts, in the project's folder.
    before: &'static str,
    /// Shell code that runs in the sandbox.
    prepare: &'static str,
    /// The markers plain git makes afterwards.
    control: &'static [&'static str],
    /// The same when `prepare` ran without a sandbox.
    control_without_sandbox: &'static [&'static str],
    /// What the error of the log says, where the log is one.
    log_error: Option<&'static str>,
    /// How many agent worktrees the scan lists.
    agents: usize,
}

const BOTH: &[&str] = &["filter", "remote"];

const PLAIN: Row = Row {
    name: "an unchanged repository",
    before: "repository",
    prepare: "",
    control: &[],
    control_without_sandbox: &[],
    log_error: None,
    agents: 1,
};

const ROWS: &[Row] = &[
    PLAIN,
    Row {
        name: "an ordinary repository",
        prepare: r#"cat "$tools/settings" >> .git/config || true"#,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a repository made in the sandbox",
        before: "",
        prepare: r#"repository; cat "$tools/settings" >> .git/config"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a repository in a subfolder of another one",
        before: "git init -q ..",
        prepare: r#"repository; cat "$tools/settings" >> .git/config"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a separate git directory made in the sandbox",
        before: "",
        prepare: r#"repository --separate-git-dir=store; cat "$tools/settings" >> store/config"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a separate git directory",
        before: "repository --separate-git-dir=store",
        prepare: r#"cat "$tools/settings" >> store/config"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a git directory behind a symlink",
        before: "repository; mv .git store; ln -s store .git",
        prepare: r#"cat "$tools/settings" >> store/config"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a config with an include",
        before: "repository; : > shared; git config include.path ../shared",
        prepare: r#"cat "$tools/settings" > shared"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a config per worktree",
        before: "repository; git config extensions.worktreeConfig true",
        prepare: r#"cat "$tools/settings" > .git/config.worktree"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a config behind a symlink",
        before: "repository; mv .git/config shared; ln -s ../shared .git/config",
        prepare: r#"cat "$tools/settings" >> shared"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        ..PLAIN
    },
    Row {
        name: "a repository in the folder of a worktree",
        prepare: r#"cd "$worktree"; rm .git; git init -q; git add .; git commit -q -m own
            echo again > file.txt; cat "$tools/settings" >> .git/config"#,
        control: &["filter"],
        control_without_sandbox: &["filter"],
        ..PLAIN
    },
    Row {
        name: "a `commondir` in the main git directory",
        prepare: r#"cp -r .git store; cat "$tools/settings" >> store/config
            echo ../store > .git/commondir"#,
        control: BOTH,
        control_without_sandbox: BOTH,
        log_error: Some("commondir"),
        agents: 0,
        ..PLAIN
    },
];

/// The folder with the marker command, the settings that name it, and the markers.
struct Tools(PathBuf);

impl Tools {
    fn new(folder: &Path) -> Tools {
        use std::os::unix::fs::PermissionsExt;
        let tools = folder.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let command = tools.join("mark");
        std::fs::write(
            &command,
            "#!/bin/sh\n: > \"$(dirname \"$0\")/marker-$1\"\n[ \"$1\" != filter ] || cat\n",
        )
        .unwrap();
        std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mark = command.display();
        std::fs::write(
            tools.join("settings"),
            format!(
                "[filter \"own\"]\n\tclean = {mark} filter\n[remote \"origin\"]\n\t\
                 url = /\n\tpromisor = true\n\tuploadpack = {mark} remote\n"
            ),
        )
        .unwrap();
        Tools(tools)
    }

    /// The markers there are, sorted. They are removed.
    fn take_markers(&self) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&self.0).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(marker) = name.strip_prefix("marker-") {
                std::fs::remove_file(self.0.join(&name)).unwrap();
                found.push(marker.to_owned());
            }
        }
        found.sort();
        found
    }
}

/// Run `code` in `project` after `wrapper`, and require that it came to its end.
fn shell(wrapper: &[String], project: &Path, tools: &Tools, code: &str) {
    let script = format!("{FUNCTIONS}\n{code}\necho prepared\n");
    let mut full = wrapper.to_vec();
    full.extend(["sh", "-c", &script].map(str::to_owned));
    let out = Command::new(&full[0])
        .args(&full[1..])
        .current_dir(project)
        .env("tools", &tools.0)
        .env("worktree", project.join(WORKTREE))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.ends_with("prepared\n"),
        "{code}: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The command line that runs what follows it in a sandbox with the binds a run has.
fn sandbox(project: &Path) -> Vec<String> {
    use gsd_meta_manager::launcher::sandbox::{guard_binds_for, GuardBind};
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    let mut argv: Vec<String> = ["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--bind"]
        .map(str::to_owned)
        .into();
    argv.extend([text(project), text(project)]);
    for bind in guard_binds_for(project) {
        let (flag, path) = match bind {
            GuardBind::SelfBind(path) => ("--bind", path),
            GuardBind::Ro(path) => ("--ro-bind", path),
        };
        argv.extend([flag.to_owned(), text(&path), text(&path)]);
    }
    argv.extend(["--chdir".to_owned(), text(project), "--".to_owned()]);
    argv
}

/// Plain git with the project's own settings, on the questions the reads ask.
fn plain_reads(project: &Path) {
    let worktree = project.join(WORKTREE);
    let reads: &[(&Path, &[&str])] = &[
        (&worktree, &["status", "--porcelain"]),
        (project, &["status", "--porcelain"]),
        (project, &["log", "--", ".planning/"]),
        (project, &["show", "--stat", "HEAD"]),
    ];
    for (dir, args) in reads {
        Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(dir)
            .args(*args)
            .output()
            .expect("run git");
    }
}

/// What the program reads of a project's git data.
struct Reads {
    agents: ProjectAgents,
    log: anyhow::Result<Vec<GitLogEntry>>,
}

fn all_reads(project: &Path) -> Reads {
    let mut config = Config::default();
    add_project(&mut config, &Alias::new("p").unwrap(), project).expect("registered");
    let agents = scan_project_with(project, &[], SystemTime::now());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let log = runtime.block_on(async {
        // The filtered log and the details may fail for the missing objects. What counts
        // here is what they start.
        let _ = load_git_log(project, true, 50).await;
        let log = load_git_log(project, false, 50).await;
        for entry in log.iter().flatten() {
            let _ = load_commit_detail(project, entry.hash.as_raw_for_logic_only()).await;
        }
        log
    });
    Reads { agents, log }
}

/// The subjects of a log.
fn subjects(log: &[GitLogEntry]) -> Vec<String> {
    let subject = |entry: &GitLogEntry| entry.message.shown().to_string();
    log.iter().map(subject).collect()
}

/// The folders of our own that are left in the temporary directory.
fn folders_left() -> Vec<String> {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("gsd-meta-manager-git-"))
        .collect()
}

fn check_every_row(folder: &Path, sandboxed: bool) {
    let tools = Tools::new(folder);
    let mut wrong: Vec<String> = Vec::new();
    let mut controls = 0;
    for (number, row) in ROWS.iter().enumerate() {
        let project = folder.join(format!("{number}/project"));
        std::fs::create_dir_all(project.join(".planning")).unwrap();
        shell(&["env".to_owned()], &project, &tools, row.before);
        let wrapper = match sandboxed {
            true => sandbox(&project),
            false => vec!["env".to_owned()],
        };
        shell(&wrapper, &project, &tools, row.prepare);
        tools.take_markers();

        plain_reads(&project);
        let expected = match sandboxed {
            true => row.control,
            false => row.control_without_sandbox,
        };
        assert_eq!(tools.take_markers(), expected, "the control: {}", row.name);
        controls += expected.len();

        let reads = all_reads(&project);
        let started = tools.take_markers();
        if !started.is_empty() {
            wrong.push(format!("{}: started {started:?}", row.name));
        }
        if reads.agents.rows.len() != row.agents {
            wrong.push(format!("{}: {:?}", row.name, reads.agents.rows));
        }
        let log = reads
            .log
            .map(|log| subjects(&log))
            .map_err(|e| e.to_string());
        let as_expected = match (&log, row.log_error) {
            (Ok(log), None) => log == &["two", "one"],
            (Err(error), Some(part)) => error.contains(part),
            _ => false,
        };
        if !as_expected {
            wrong.push(format!("{}: the log is {log:?}", row.name));
        }
    }
    assert!(controls > 0, "no control made a marker");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(folders_left(), Vec::<String>::new());
}

#[test]
fn project_reads_use_our_settings() {
    let Some(folder) = in_an_environment_of_its_own("project_reads_use_our_settings") else {
        return;
    };
    check_every_row(&folder, false);
}

#[test]
#[ignore = "needs a working bwrap"]
fn project_reads_use_our_settings_in_the_sandbox() {
    let name = "project_reads_use_our_settings_in_the_sandbox";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    check_every_row(&folder, true);
}
