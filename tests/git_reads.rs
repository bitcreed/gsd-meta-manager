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
use gsd_meta_manager::state_reader::git_ops::{
    is_dirty, load_commit_detail, load_git_log, working_tree_stat, GitLogEntry,
};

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

/// How a fixture says that this git cannot make its layout.
const NOT_WITH_THIS_GIT: i32 = 77;

/// Run `code` in `project` after `wrapper`, and require that it came to its end. `false`
/// when it ended with [`NOT_WITH_THIS_GIT`].
fn shell(wrapper: &[String], project: &Path, tools: &Tools, code: &str) -> bool {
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
    if out.status.code() == Some(NOT_WITH_THIS_GIT) {
        return false;
    }
    assert!(
        out.status.success() && stdout.ends_with("prepared\n"),
        "{code}: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

/// [`shell`] without a sandbox, for code every git can run.
fn prepare(project: &Path, tools: &Tools, code: &str) {
    std::fs::create_dir_all(project).unwrap();
    assert!(shell(&["env".to_owned()], project, tools, code), "{code}");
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

fn block_on<T>(read: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(read)
}

fn all_reads(project: &Path) -> Reads {
    let mut config = Config::default();
    add_project(&mut config, &Alias::new("p").unwrap(), project).expect("registered");
    let agents = scan_project_with(project, &[], SystemTime::now());
    let log = block_on(async {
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
        prepare(&project, &tools, row.before);
        let wrapper = match sandboxed {
            true => sandbox(&project),
            false => vec!["env".to_owned()],
        };
        assert!(shell(&wrapper, &project, &tools, row.prepare));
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

// ---------------------------------------------------------------------------
// The answers are git's own
// ---------------------------------------------------------------------------

/// The shell functions of the layouts, after [`FUNCTIONS`].
const LAYOUT_FUNCTIONS: &str = r#"
# new <arguments of git init>: an empty repository here, if this git can make it.
new() {
    git init -q "$@" 2>/dev/null || exit 77
}
# commits: three commits, the second one a rename and a merge the last.
commits() {
    mkdir -p dir
    seq 1 40 > file.txt
    echo old > dir/old.txt
    git add file.txt dir
    git commit -q -m one
    git mv file.txt moved.txt
    git commit -q -m two
    git checkout -q -b side HEAD~1
    echo side > dir/side.txt
    git add dir
    git commit -q -m side
    git checkout -q main
    git merge -q --no-ff -m merge side
}
# changes: a changed, a staged and an untracked file here.
changes() {
    echo changed >> dir/old.txt
    echo staged > staged.txt
    git add staged.txt
    echo new > untracked.txt
}
# agent: an agent worktree that is one commit ahead, with changes of its own.
agent() {
    git worktree add -q -b worktree-agent-a1b2c3d4e5f600718 "$worktree"
    (cd "$worktree"; echo ahead > ahead.txt; git add ahead.txt; git commit -q -m ahead; changes)
}
"#;

/// What plain git prints for `args` in `dir`.
fn git_says(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {stderr}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn lines(text: &str) -> Vec<String> {
    let lines = text.lines().map(|line| line.trim_end().to_owned());
    lines.filter(|line| !line.is_empty()).collect()
}

/// Commits ahead and changed files of the agent worktree at `worktree`, by plain git.
fn plain_counts(project: &Path, worktree: &Path) -> (Option<u32>, Option<u32>) {
    let base = git_says(project, &["rev-parse", "HEAD"]);
    let range = format!("{}..HEAD", base.trim());
    let ahead = git_says(worktree, &["rev-list", "--count", &range]);
    let changed = lines(&git_says(worktree, &["status", "--porcelain"])).len();
    (ahead.trim().parse().ok(), u32::try_from(changed).ok())
}

/// The same from the agents scan, which has to list one agent worktree.
fn scanned_counts(project: &Path) -> (Option<u32>, Option<u32>) {
    let scan = scan_project_with(project, &[], SystemTime::now());
    assert_eq!(scan.rows.len(), 1, "{:?}", scan.rows);
    (scan.rows[0].commits_ahead, scan.rows[0].dirty)
}

/// The names below `folder`, sorted.
fn files_below(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => open.push(path),
                false => found.push(path),
            }
        }
    }
    found.sort();
    found
}

/// A partial clone of a repository with [`LAYOUT_FUNCTIONS`]' commits in `folder/project`.
fn partial_clone(folder: &Path, filter: &str) -> PathBuf {
    let tools = Tools::new(folder);
    let project = folder.join("project");
    let code = format!(
        r#"{LAYOUT_FUNCTIONS}
        mkdir ../lib; cd ../lib; new; commits
        mkdir .planning; echo first > .planning/a; git add .planning; git commit -q -m plan
        echo second > .planning/a; git commit -q -a -m "plan again"
        git config uploadpack.allowFilter true; git config uploadpack.allowAnySHA1InWant true
        cd ../project; git clone -q --filter={filter} "file://$(cd ../lib; pwd)" ."#
    );
    prepare(&project, &tools, &code);
    project
}

#[test]
fn an_object_a_partial_clone_lacks_is_an_error_that_says_so() {
    let name = "an_object_a_partial_clone_lacks_is_an_error_that_says_so";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let project = partial_clone(&folder, "blob:none");
    let objects = project.join(".git/objects");
    let before = files_below(&objects);

    let log = block_on(load_git_log(&project, false, 50)).expect("every commit is there");
    assert_eq!(
        lines(&git_says(&project, &["log", "--format=%s"])).len(),
        log.len()
    );
    // The commit before HEAD has a file that HEAD does not have.
    let lacked = git_says(&project, &["rev-parse", "HEAD~1:.planning/a"]);
    let error = block_on(load_commit_detail(&project, "HEAD~1"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("partial clone"), "{error}");
    assert!(error.contains(lacked.trim()), "{error}");
    assert_eq!(files_below(&objects), before, "nothing was fetched");

    git_says(&project, &["show", "--stat", "HEAD~1"]);
    assert_ne!(files_below(&objects), before, "plain git fetches it");
    assert!(block_on(load_commit_detail(&project, "HEAD~1")).is_ok());
}

#[test]
fn a_tree_a_partial_clone_lacks_is_an_error_of_the_filtered_log() {
    let name = "a_tree_a_partial_clone_lacks_is_an_error_of_the_filtered_log";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let project = partial_clone(&folder, "tree:0");
    let objects = project.join(".git/objects");
    let before = files_below(&objects);

    assert!(block_on(load_git_log(&project, false, 50)).is_ok());
    let error = block_on(load_git_log(&project, true, 50))
        .unwrap_err()
        .to_string();
    assert!(error.contains("partial clone"), "{error}");
    assert_eq!(files_below(&objects), before, "nothing was fetched");

    git_says(&project, &["log", "--", ".planning/"]);
    assert_ne!(files_below(&objects), before, "plain git fetches it");
    let log = block_on(load_git_log(&project, true, 50)).expect("now it is there");
    assert_eq!(subjects(&log), ["plan again", "plan"]);
}

#[test]
fn a_filter_of_the_project_makes_the_change_count_unknown() {
    let name = "a_filter_of_the_project_makes_the_change_count_unknown";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let tools = Tools::new(&folder);
    let project = folder.join("project");
    // Committed in upper case and checked out in lower case, as the filter wants it.
    let code = r#"git init -q; echo '*.txt filter=case' > .gitattributes; echo ABC > a.txt
        git add .; git commit -q -m one
        git config filter.case.clean 'tr a-z A-Z'; git config filter.case.smudge 'tr A-Z a-z'
        git worktree add -q -b worktree-agent-a1b2c3d4e5f600718 "$worktree"
        for dir in . "$worktree"; do echo abc > "$dir/a.txt"; done
        echo new > "$worktree/new.txt""#;
    prepare(&project, &tools, code);
    let worktree = project.join(WORKTREE);
    assert_eq!(plain_counts(&project, &worktree), (Some(0), Some(1)));

    assert_eq!(scanned_counts(&project), (Some(0), None));
    assert_eq!(is_dirty(&project), None);
    assert_eq!(working_tree_stat(&project), None);
    let log = block_on(load_git_log(&project, false, 50)).expect("the log needs no filter");
    assert_eq!(subjects(&log), ["one"]);

    // The same filter in the user's own configuration.
    for (key, command) in [("clean", "tr a-z A-Z"), ("smudge", "tr A-Z a-z")] {
        let key = format!("filter.case.{key}");
        git_says(&project, &["config", "--global", &key, command]);
    }
    git_says(&project, &["config", "--remove-section", "filter.case"]);
    assert_eq!(plain_counts(&project, &worktree), (Some(0), Some(1)));
    assert_eq!(scanned_counts(&project), (Some(0), Some(1)));
    // The worktree of the fixture lies in the project's folder.
    assert_eq!(
        working_tree_stat(&project).unwrap().stat_lines,
        Vec::<String>::new()
    );
}
