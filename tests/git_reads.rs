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
    echo uno > file.txt
    echo uno > "$worktree/file.txt"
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
            echo due > file.txt; cat "$tools/settings" >> .git/config"#,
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

/// What git says about a project, asked by us or by plain git.
#[derive(Debug, PartialEq, Eq)]
struct Answers {
    /// Abbreviated commit and subject, newest first.
    log: Vec<(String, String)>,
    /// The lines of the stat of each commit of the log.
    details: Vec<Vec<String>>,
    changed: Vec<String>,
    untracked: Vec<String>,
    dirty: bool,
}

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

const STAT: &[&str] = &[
    "show",
    "--root",
    "-m",
    "--first-parent",
    "--stat",
    "--format=",
];

impl Answers {
    fn of_plain_git(project: &Path) -> Answers {
        let born = common::git(project, &["rev-parse", "--verify", "-q", "HEAD"]);
        let read = |args: &[&str]| match born {
            true => lines(&git_says(project, args)),
            false => Vec::new(),
        };
        let log: Vec<(String, String)> = read(&["log", "--topo-order", "--format=%h %s"])
            .iter()
            .map(|line| line.split_once(' ').unwrap())
            .map(|(id, subject)| (id.to_owned(), subject.to_owned()))
            .collect();
        let detail = |(id, _): &(String, String)| {
            // The last line is the sum of the others.
            let mut stat = read(&[STAT, &[id.as_str()]].concat());
            stat.pop();
            stat
        };
        let status = git_says(project, &["status", "--porcelain"]);
        let others = ["ls-files", "--others", "--exclude-standard"];
        Answers {
            details: log.iter().map(detail).collect(),
            log,
            changed: read(&["diff", "--stat", "HEAD"]),
            untracked: lines(&git_says(project, &others)),
            dirty: !status.is_empty(),
        }
    }

    fn of_ours(project: &Path) -> Answers {
        let raw = |text: &gsd_meta_manager::text::Untrusted| {
            text.as_raw_for_logic_only().trim_end().to_owned()
        };
        let stat = working_tree_stat(project).expect("git can say");
        block_on(async {
            let log = load_git_log(project, false, 50).await.expect("the log");
            let mut details = Vec::new();
            for entry in &log {
                let id = entry.hash.as_raw_for_logic_only();
                let detail = load_commit_detail(project, id).await.expect("the detail");
                details.push(detail.stat.file_stats.iter().map(raw).collect());
            }
            Answers {
                log: log
                    .iter()
                    .map(|e| (raw(&e.hash), raw(&e.message)))
                    .collect(),
                details,
                changed: stat.stat_lines,
                untracked: stat.untracked,
                dirty: is_dirty(project).expect("git can say"),
            }
        })
    }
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

/// One layout: its name, how it is made in the project's folder, and which counts of its
/// agent worktree are read.
type Layout = (&'static str, &'static str, Counts);

/// Whether the commits ahead and the changed files are known.
type Counts = (bool, bool);
const BOTH_COUNTS: Counts = (true, true);

const LAYOUTS: &[Layout] = &[
    ("plain", "new; commits; agent; changes", BOTH_COUNTS),
    (
        "packed refs",
        "new; commits; agent; changes; git gc -q; git pack-refs --all",
        BOTH_COUNTS,
    ),
    (
        "a commit-graph",
        "new; commits; agent; changes; git commit-graph write --reachable",
        BOTH_COUNTS,
    ),
    (
        "a split index",
        "new; commits; agent; changes; git update-index --split-index",
        BOTH_COUNTS,
    ),
    (
        "a separate git directory",
        "new --separate-git-dir=../store; commits; agent; changes",
        BOTH_COUNTS,
    ),
    (
        "a repository with a submodule",
        r#"new; commits; agent
        (mkdir ../lib; cd ../lib; new; commits)
        git -c protocol.file.allow=always submodule --quiet add ../lib sub 2>/dev/null
        git commit -q -m sub; changes"#,
        BOTH_COUNTS,
    ),
    (
        "a submodule",
        r#"(mkdir ../lib ../super; cd ../lib; new; commits)
        cd ../super; new; commits
        git -c protocol.file.allow=always submodule --quiet add ../lib sub 2>/dev/null
        rmdir ../project; ln -s super/sub ../project; cd ../project; agent; changes"#,
        BOTH_COUNTS,
    ),
    (
        "relative alternates",
        r#"(mkdir ../lib; cd ../lib; new; commits)
        git clone -q -s ../lib .; echo ../../../lib/.git/objects > .git/objects/info/alternates
        agent; changes"#,
        BOTH_COUNTS,
    ),
    (
        "a shallow clone",
        r#"(mkdir ../lib; cd ../lib; new; commits)
        git clone -q --depth 2 "file://$(cd ../lib; pwd)" .; agent; changes"#,
        BOTH_COUNTS,
    ),
    // The commits ahead are counted from the main worktree, and a bare repository has none.
    (
        "a worktree of a bare repository",
        r#"(mkdir ../lib; cd ../lib; new; commits; git checkout -q --detach)
        git clone -q --bare ../lib ../bare; git -C ../bare worktree add -q "$PWD" main
        agent; changes"#,
        (false, true),
    ),
    (
        "a linked worktree",
        r#"(mkdir ../lib; cd ../lib; new; commits; git checkout -q --detach
        git worktree add -q ../project main); agent; changes"#,
        BOTH_COUNTS,
    ),
    (
        "replaced commits",
        r#"new; commits; agent; changes
        git replace HEAD~1 "$(git commit-tree -m other -p HEAD~2 'HEAD~1^{tree}')""#,
        BOTH_COUNTS,
    ),
    // git keeps the patterns in a configuration of the worktree, and an agent worktree is
    // read only where it can have none.
    (
        "a sparse checkout",
        "new; commits; mkdir more; echo m > more/m; git add more; git commit -q -m more
        git sparse-checkout set --cone dir; agent; changes",
        (false, false),
    ),
    (
        "a sparse index",
        "new; commits; mkdir more; echo m > more/m; git add more; git commit -q -m more
        git sparse-checkout set --cone --sparse-index dir; agent; changes",
        (false, false),
    ),
    (
        "sha256",
        "new --object-format=sha256; commits; agent; changes",
        BOTH_COUNTS,
    ),
    (
        "reftable",
        "new --ref-format=reftable; commits; agent; changes",
        BOTH_COUNTS,
    ),
    (
        "reftable with sha256",
        "new --ref-format=reftable --object-format=sha256; commits; agent; changes",
        BOTH_COUNTS,
    ),
    (
        "a linked worktree of a reftable repository",
        r#"(mkdir ../lib; cd ../lib; new --ref-format=reftable; commits
        git checkout -q --detach; git worktree add -q ../project main); agent; changes"#,
        BOTH_COUNTS,
    ),
    (
        "a path through a symlink",
        "mkdir ../real; rmdir ../project; ln -s real ../project; cd ../project
        new; commits; agent; changes",
        BOTH_COUNTS,
    ),
];

#[test]
fn reads_give_gits_own_answers_in_every_layout() {
    let name = "reads_give_gits_own_answers_in_every_layout";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let tools = Tools::new(&folder);
    let mut not_made = Vec::new();
    for (number, (name, code, counts)) in LAYOUTS.iter().enumerate() {
        let project = folder.join(format!("layout-{number}/project"));
        std::fs::create_dir_all(&project).unwrap();
        let code = format!("{LAYOUT_FUNCTIONS}\n{code}");
        if !shell(&["env".to_owned()], &project, &tools, &code) {
            println!("this git cannot make the layout: {name}");
            not_made.push(*name);
            continue;
        }
        let plain = Answers::of_plain_git(&project);
        assert!(plain.log.len() >= 2 && plain.dirty, "{name}: {plain:?}");
        assert!(
            !plain.changed.is_empty() && !plain.untracked.is_empty(),
            "{name}"
        );
        assert_eq!(Answers::of_ours(&project), plain, "{name}");

        let of_worktree = plain_counts(&project, &project.join(WORKTREE));
        assert_eq!(of_worktree, (Some(1), Some(3)), "{name}");
        let (ahead, changed) = of_worktree;
        let wanted = (ahead.filter(|_| counts.0), changed.filter(|_| counts.1));
        assert_eq!(scanned_counts(&project), wanted, "{name}");
    }
    assert!(
        !not_made.contains(&"sha256"),
        "every supported git makes it"
    );
}

#[test]
fn a_branch_without_a_commit_and_a_subfolder_are_read() {
    let name = "a_branch_without_a_commit_and_a_subfolder_are_read";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let tools = Tools::new(&folder);
    let unborn = folder.join("unborn");
    prepare(&unborn, &tools, "git init -q; echo new > untracked.txt");
    let ours = Answers::of_ours(&unborn);
    assert_eq!(ours, Answers::of_plain_git(&unborn));
    assert_eq!(ours.untracked, ["untracked.txt"]);

    let code = format!("{LAYOUT_FUNCTIONS}\nnew; commits; changes; echo new > dir/new.txt");
    prepare(&folder.join("top"), &tools, &code);
    let sub = folder.join("top/dir");
    let ours = Answers::of_ours(&sub);
    assert_eq!(ours, Answers::of_plain_git(&sub));
    assert_eq!(ours.untracked, ["new.txt"]);
}

/// A key of the project's configuration that changes an answer here: its name, how the
/// project is made, and the value.
const KEYS: &[(&str, &str, &str)] = &[
    ("core.fileMode", "chmod +x a.txt", "false"),
    ("core.symlinks", "rm link; printf a.txt > link", "false"),
    ("core.autocrlf", r"printf 'one\r\ntwo\r\n' > a.txt", "true"),
    ("core.quotePath", "", "false"),
    (
        "core.excludesFile",
        "echo new > b.txt; echo b.txt > ../list",
        "../list",
    ),
    (
        "core.attributesFile",
        "echo more >> a.txt; echo '*.txt -diff' > ../list",
        "../list",
    ),
    ("core.abbrev", "", "13"),
    ("status.showUntrackedFiles", "echo new > b.txt", "no"),
    ("diff.renames", "", "false"),
];

#[test]
fn a_copied_key_gives_gits_own_answer() {
    let Some(folder) = in_an_environment_of_its_own("a_copied_key_gives_gits_own_answer") else {
        return;
    };
    let tools = Tools::new(&folder);
    for (number, (key, code, value)) in KEYS.iter().enumerate() {
        let project = folder.join(format!("key-{number}/project"));
        let made = format!(
            "git init -q; printf 'one\ntwo\n' > a.txt; ln -s a.txt link; seq 1 40 > ü.txt
             git add .; git commit -q -m one; git mv ü.txt ö.txt; git commit -q -m two
             {code}"
        );
        prepare(&project, &tools, &made);
        let without = Answers::of_ours(&project);
        // git reads a relative path from the folder it runs in.
        let value = match value.strip_prefix("../") {
            Some(name) => project.parent().unwrap().join(name).display().to_string(),
            None => (*value).to_owned(),
        };
        git_says(&project, &["config", key, &value]);
        let with = Answers::of_ours(&project);
        assert_eq!(with, Answers::of_plain_git(&project), "{key}");
        assert_ne!(with, without, "{key} changes no answer here");
    }
}

// ---------------------------------------------------------------------------
// What cannot be answered
// ---------------------------------------------------------------------------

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
        mkdir .planning; echo first > .planning/a; echo later > dir/side.txt
        git add .planning dir; git commit -q -m plan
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
fn the_diff_of_a_merge_a_partial_clone_lacks_is_an_error_that_names_the_object() {
    use gsd_meta_manager::oneoff::land::merge_diff;
    let name = "the_diff_of_a_merge_a_partial_clone_lacks_is_an_error_that_names_the_object";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let project = partial_clone(&folder, "blob:none");
    let objects = project.join(".git/objects");
    // The merge brought this file, and HEAD has another version of it.
    let merge = git_says(&project, &["rev-parse", "HEAD~2"]);
    let lacked = git_says(&project, &["rev-parse", "HEAD~2:dir/side.txt"]);
    let before = files_below(&objects);
    let error = merge_diff(&project, merge.trim(), &[]).unwrap_err();
    assert!(error.contains(lacked.trim()), "{error}");
    assert_eq!(files_below(&objects), before, "nothing was fetched");
}

/// The setting is the user's own, and the programs are those of the submodule.
#[test]
fn a_diff_view_starts_no_program_of_a_submodule() {
    use gsd_meta_manager::oneoff::land::{export_merge_diff, merge_diff};
    let name = "a_diff_view_starts_no_program_of_a_submodule";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let project = folder.join("project");
    std::fs::create_dir(&project).unwrap();
    let marks = folder.join("marks");
    std::fs::create_dir(&marks).unwrap();
    let made = Command::new("sh")
        .current_dir(&folder)
        .arg("-euc")
        .arg(
            r#"for name in external ssh; do
                printf '#!/bin/sh\n: > "%s"\nexit 1\n' "$PWD/marks/$name" > "$name"
                chmod +x "$name"
            done
            top=$PWD
            git init -q library; cd library
            echo one > lib.txt; git add .; git commit -q -m one; cd ../project
            git init -q; echo a > a.txt; git add .; git commit -q -m a
            git -c protocol.file.allow=always submodule --quiet add ../library lib
            git commit -q -m "add a submodule"
            git switch -q -c side
            echo two > lib/lib.txt; git -C lib commit -q -a -m two
            git add lib; git commit -q -m "move the submodule"
            git switch -q main; git merge -q --no-ff -m merged side
            git -C lib config diff.external "$top/external""#,
        )
        .output()
        .expect("sh");
    assert!(made.status.success(), "{made:?}");
    let id = |of: &str| git_says(&project, &["rev-parse", of]).trim().to_owned();
    let (merge, before, after) = (id("HEAD"), id("HEAD~1:lib"), id("HEAD:lib"));
    let marks_left = || {
        let found = files_below(&marks);
        for mark in &found {
            std::fs::remove_file(mark).unwrap();
        }
        let names = found.iter().map(|mark| mark.file_name().unwrap());
        names.map(|name| name.to_owned()).collect::<Vec<_>>()
    };
    marks_left();
    let plain_diff = || {
        Command::new("git")
            .current_dir(&project)
            .args(["diff", &before_and_after(&merge)])
            .output()
            .expect("git runs");
    };
    let run_dir = folder.join("run");
    std::fs::create_dir(&run_dir).unwrap();

    for (setting, program) in [("diff", "external"), ("log", "ssh")] {
        git_says(&project, &["config", "--global", "diff.submodule", setting]);
        if program == "ssh" {
            // The submodule lacks the commit and names a way to get it.
            let lib = project.join("lib");
            for (key, value) in [
                ("core.repositoryFormatVersion", "1"),
                ("extensions.partialClone", "origin"),
                ("remote.origin.promisor", "true"),
                ("remote.origin.url", "ssh://host.invalid/library"),
                ("core.sshCommand", folder.join("ssh").to_str().unwrap()),
            ] {
                git_says(&lib, &["config", key, value]);
            }
            let object = format!(".git/modules/lib/objects/{}/{}", &after[..2], &after[2..]);
            std::fs::remove_file(project.join(object)).unwrap();
        }
        let shown = merge_diff(&project, &merge, &[]).expect("the diff of the merge");
        let file = export_merge_diff(&project, &run_dir, &merge).expect("the exported diff");
        let exported = std::fs::read_to_string(file).unwrap();
        for diff in [shown.join("\n"), exported] {
            for id in [&before, &after] {
                assert!(
                    diff.contains(id.as_str()),
                    "{setting}: {id} is not in {diff}"
                );
            }
        }
        let detail = block_on(load_commit_detail(&project, &merge));
        assert!(detail.is_ok(), "{setting}: {detail:?}");
        assert!(marks_left().is_empty(), "{setting}");
        plain_diff();
        assert_eq!(marks_left(), [program], "the control");
    }
}

/// The range from the first parent of `merge` to it.
fn before_and_after(merge: &str) -> String {
    format!("{merge}^1..{merge}")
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

#[test]
fn a_repository_that_is_not_read_is_an_error_with_the_reason() {
    let name = "a_repository_that_is_not_read_is_an_error_with_the_reason";
    let Some(folder) = in_an_environment_of_its_own(name) else {
        return;
    };
    let tools = Tools::new(&folder);
    let rows = [
        ("an unchanged repository", ":", ""),
        (
            "an extension git does not know",
            "git config core.repositoryFormatVersion 1
            git config extensions.nosuch x",
            "nosuch",
        ),
        (
            "an extension git leaves to us",
            "git config extensions.nosuch x",
            "nosuch",
        ),
        ("no config file", "rm .git/config", ".git/config"),
        (
            "a config that is no configuration",
            "echo '[core' > .git/config",
            "config",
        ),
        (
            "a config that is a folder",
            "rm .git/config; mkdir .git/config",
            ".git/config",
        ),
        (
            "a list of excluded files that is a pipe",
            "rm -f .git/info/exclude
            mkfifo .git/info/exclude",
            "info/exclude: not a regular file",
        ),
        (
            "a `.git` file that names nothing",
            "mv .git store; echo nothing > .git",
            ".git",
        ),
    ];
    for (number, (name, code, reason)) in rows.iter().enumerate() {
        let project = folder.join(format!("{number}/project"));
        prepare(
            &project,
            &tools,
            &format!("{LAYOUT_FUNCTIONS}\nnew; commits; agent\n{code}"),
        );
        let log = block_on(load_git_log(&project, false, 50));
        let scan = scan_project_with(&project, &[], SystemTime::now());
        let counted = |row: &gsd_meta_manager::agents::AgentRow| {
            row.commits_ahead.is_some() || row.dirty.is_some()
        };
        if reason.is_empty() {
            assert_eq!(log.expect(name).len(), 4, "{name}");
            assert!(scan.rows.iter().any(counted), "{name}: {:?}", scan.rows);
            continue;
        }
        let error = log.expect_err(name).to_string();
        assert!(error.contains(reason), "{name}: {error}");
        assert!(!scan.rows.iter().any(counted), "{name}: {:?}", scan.rows);
        assert_eq!(is_dirty(&project), None, "{name}");
        assert_eq!(working_tree_stat(&project), None, "{name}");
    }
}
