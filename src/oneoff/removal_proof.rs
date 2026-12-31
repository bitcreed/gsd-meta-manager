//! Proof that nothing a run made is lost: every operation is killed at every step, runs with a
//! git that fails and with a writer at every step, and random sequences of what the agent, the
//! owner and this program do are played.
//!
//! After each step every piece of work must be in the project (in a branch or tag, or in its
//! LFS store), or still be in the run's clone, which is then listed. A sequence is made from a seed. A failure names it, and
//! `GSDMM_PROOF_SEED=<seed>` plays that one alone; `GSDMM_PROOF_RUNS=<n>` plays more of them.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use chrono::{TimeDelta, Utc};
use sha2::{Digest, Sha256};

use super::land::{discard, merge, LandOptions};
use super::occupants::stand_in;
use super::recycle::recycle_project;
use super::removal::stops;
use super::store::{read_listed, read_record, rfc3339, RecordStatus};
use super::testing::{
    add_with_lfs, commit, commit_gitlink, git, printed_commands, put, try_git, World,
    OF_ANOTHER_RUN, RUN, UNANSWERED,
};
use super::{ASIDE_DIR, ASIDE_SUFFIX, BRANCH_PREFIX, LAND_LOCK_FILE, RUN_FILE, WORK_DIR};
use crate::launcher::push::agent_clone::own_clone_data;

/// A symbolic ref to `main`.
const ALIAS: &str = "refs/heads/alias";

/// A piece of the agent's work.
#[derive(Debug, Clone)]
enum Work {
    Commit(String),
    /// A file at this place in the clone, with this text and blob id.
    File {
        name: String,
        text: String,
        blob: String,
    },
    /// An LFS object at this place below `lfs/objects`, with this text.
    LfsObject {
        at: String,
        text: String,
    },
    Tag {
        name: String,
        object: String,
    },
}

/// One world with everything that must not be lost in it.
struct Scene {
    world: World,
    work: Vec<Work>,
    /// What was done, for a failure.
    log: Vec<String>,
    /// How many landings of the run's record were looked at.
    landings: usize,
    /// Makes names unique.
    made: usize,
    /// The project's git configuration while it is broken.
    config: Option<String>,
}

/// A project that ignores its planning files, keeps `*.bin` in LFS and has a submodule that
/// nobody checks out. `main` cannot be rebased onto `side` without a conflict, so a rebase
/// stops half-way. It has a second name, [`ALIAS`], and there is a branch of another run.
fn model() -> World {
    let world = World::with_ignore("build/\ntarget/\n.planning/\n");
    let project = &world.project;
    git(project, &["switch", "-q", "-c", "side"]);
    commit(project, "a.txt", "side\n");
    git(project, &["switch", "-q", "main"]);
    commit(project, "b.txt", "two\n");
    commit(project, "a.txt", "three\n");
    commit(project, ".gitattributes", "*.bin filter=lfs -text\n");
    // Whether the host has set up git-lfs makes no difference.
    for (key, value) in [("process", ""), ("required", "false")] {
        git(project, &["config", &format!("filter.lfs.{key}"), value]);
    }
    commit_gitlink(project, "vendor/lib");
    git(project, &["branch", "elsewhere"]);
    git(project, &["branch", OF_ANOTHER_RUN]);
    git(project, &["symbolic-ref", ALIAS, "refs/heads/main"]);
    world
}

impl Scene {
    /// A copy of the project `model` made.
    fn new(model: &World) -> Scene {
        Scene {
            world: World::copy_of(&model.project),
            work: Vec::new(),
            log: Vec::new(),
            landings: 0,
            made: 0,
            config: None,
        }
    }

    fn clone(&self) -> PathBuf {
        self.world.clone_of(RUN)
    }

    /// The run's clone under every name that a kill can leave it with and that keeps it.
    fn clones(&self) -> Vec<PathBuf> {
        let folders = [RUN.to_owned(), format!("{RUN}{ASIDE_SUFFIX}")];
        folders
            .iter()
            .flat_map(|id| [WORK_DIR, ASIDE_DIR].map(|name| self.world.dir(id).join(name)))
            .filter(|clone| clone.exists())
            .collect()
    }

    fn unique(&mut self, what: &str) -> String {
        self.made += 1;
        format!("{what}{}", self.made)
    }

    fn did_commit(&mut self, commit: String) {
        self.work.push(Work::Commit(commit));
    }

    /// The agent writes `name` in its clone.
    fn write(&mut self, name: &str) {
        let text = self.unique("text ");
        put(&self.clone(), name, &text);
        let blob = git(&self.clone(), &["hash-object", "--no-filters", name]);
        let name = name.to_owned();
        self.work
            .retain(|w| !matches!(w, Work::File { name: old, .. } if *old == name));
        self.work.push(Work::File { name, text, blob });
    }

    /// The agent commits an image that is kept in LFS, and with `and_removes` a commit that
    /// takes the file away again. The object is then all there is of it.
    fn commit_image(&mut self, and_removes: bool) {
        let (clone, name) = (self.clone(), self.unique("image") + ".bin");
        let text = format!("{name}\n");
        let at = add_with_lfs(&clone, &clone.join(".git"), &name, &text);
        git(&clone, &["commit", "-qm", &name]);
        if and_removes {
            git(&clone, &["rm", "-q", &name]);
            git(&clone, &["commit", "-qm", "without it"]);
        }
        self.did_commit(git(&clone, &["rev-parse", "HEAD"]));
        self.work.push(Work::LfsObject { at, text });
    }

    /// The agent leaves an object in its LFS store that nothing it commits points to.
    fn leave_an_lfs_object(&mut self) {
        let text = self.unique("object ") + "\n";
        let sum = Sha256::digest(text.as_bytes());
        let id: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
        let at = format!("{}/{}/{id}", &id[..2], &id[2..4]);
        put(&self.clone().join(".git/lfs/objects"), &at, &text);
        self.work.push(Work::LfsObject { at, text });
    }

    fn tag(&mut self) {
        let (clone, name) = (self.clone(), self.unique("v"));
        git(&clone, &["tag", &name]);
        let object = git(&clone, &["rev-parse", &name]);
        self.work.push(Work::Tag { name, object });
    }

    /// The agent makes a commit in a new worktree that nothing but a ref of that worktree
    /// names.
    fn commit_in_a_ref_of_a_worktree(&mut self) {
        let at = self.clone().join("build").join(self.unique("wt"));
        let place = at.to_str().unwrap();
        git(&self.clone(), &["worktree", "add", "-q", "--detach", place]);
        let tree = git(&at, &["rev-parse", "HEAD^{tree}"]);
        let made = git(&at, &["commit-tree", "-p", "HEAD", "-m", place, &tree]);
        git(&at, &["update-ref", "refs/worktree/keep", &made]);
        self.did_commit(made);
    }

    /// Do `operation`, and write a file by the clone's path right before its step `n`.
    /// Returns that step.
    fn write_during(&mut self, n: usize, operation: impl FnOnce(&Scene)) -> Option<String> {
        let name = format!("late/{}", self.unique("f"));
        let text = self.unique("text ");
        put(self.world.root.path(), "late", &text);
        let blob = git(
            self.world.root.path(),
            &["hash-object", "--no-filters", "late"],
        );
        let at = Rc::new(RefCell::new(None));
        let (clone, note, mut left) = (self.clone(), at.clone(), n);
        let hook = {
            let (name, text) = (name.clone(), text.clone());
            move |step: &str| {
                if left == 0 {
                    put(&clone, &name, &text);
                    note.replace(Some(step.to_owned()));
                }
                left = left.wrapping_sub(1);
            }
        };
        stops::during(hook, || operation(self));
        let step = at.take()?;
        self.work.push(Work::File { name, text, blob });
        Some(step)
    }

    /// Do `operation` while somebody works in the clone. Nothing may go.
    fn while_occupied(&mut self, operation: impl FnOnce(&Scene)) {
        let folders = [RUN.to_owned(), format!("{RUN}{ASIDE_SUFFIX}")];
        let there = |scene: &Scene| {
            let of = folders.iter().filter(|id| scene.world.dir(id).is_dir());
            (scene.clones().len(), of.count())
        };
        let before = there(self);
        let answer = || Err("somebody works there".to_owned());
        stand_in::says(answer, || operation(self));
        assert_eq!(there(self), before, "deleted: {:#?}", self.log);
    }

    // ----------------------------------------------------------- what the program does

    fn scan(&self) {
        recycle_project(&self.world.project);
    }

    fn land(&self) -> Result<String, String> {
        self.landing(None)
    }

    /// Land in `into`, or in the recorded branch. A checkout that was clean is clean after a
    /// landing.
    fn landing(&self, into: Option<&str>) -> Result<String, String> {
        let project = &self.world.project;
        let is_clean = || {
            let status = try_git(project, &["status", "--porcelain"]);
            status.success && status.stdout.is_empty()
        };
        let was_clean = is_clean();
        let opts = LandOptions {
            into: into.map(str::to_owned),
            ..LandOptions::new(Vec::new())
        };
        let said = merge(project, RUN, &opts).map_err(String::from);
        assert!(
            !was_clean || said.is_err() || is_clean(),
            "the checkout did not follow a landing in {into:?}: {:#?}",
            self.log
        );
        said
    }

    /// Do `operation` while git gives no answer about `what` in the run's clone. `None` when
    /// there is nothing there that could be hidden.
    fn unanswered(&self, what: &str, operation: impl FnOnce(&Scene)) -> Option<()> {
        let clone = self.clone();
        let reference = format!("refs/heads/{BRANCH_PREFIX}{RUN}");
        let head = try_git(&clone, &["rev-parse", "--verify", "--quiet", &reference]);
        let base = read_record(&self.world.dir(RUN)).ok()?.base?;
        let is_loose = |id: &str| {
            let objects = clone.join(".git/objects");
            id.len() == 40 && objects.join(&id[..2]).join(&id[2..]).is_file()
        };
        if !clone.join(".git").join(&reference).is_file()
            || !is_loose(&head.stdout)
            || !is_loose(&base)
        {
            return None;
        }
        let hidden = self.world.unanswered(what, RUN, &head.stdout);
        operation(self);
        hidden.back();
        Some(())
    }

    /// Do `operation`, killed right before its step `n`. Returns that step.
    fn kill(&self, n: usize, operation: impl FnOnce(&Scene)) -> Option<String> {
        let killed = stops::before(n, || operation(self));
        // A killed process leaves its lock file behind, unlocked.
        let dir = self.world.dir(RUN);
        if killed.is_some() && dir.is_dir() {
            fs::write(dir.join(LAND_LOCK_FILE), "").unwrap();
        }
        killed
    }

    // ----------------------------------------------------------------- what must hold

    /// The first piece of work that is gone, or a landing that did not happen.
    fn wrong(&mut self) -> Option<String> {
        if self.config.is_some() {
            // Nothing can be asked of the project now. It is looked at once it can.
            return None;
        }
        if let Ok(record) = read_record(&self.world.dir(RUN)) {
            for landing in record.landed.iter().skip(self.landings) {
                let head = record.head.as_deref().unwrap_or("none");
                if landing.detail.starts_with(BRANCH_PREFIX) {
                    return Some(format!("landed in the run's branch {}", landing.detail));
                }
                let target = format!("refs/heads/{}", landing.detail);
                let args = ["merge-base", "--is-ancestor", head, &target];
                if landing.kind.puts_work_on_target()
                    && !try_git(&self.world.project, &args).success
                {
                    let target = &landing.detail;
                    return Some(format!(
                        "recorded as landed in {target}, which lacks {head}"
                    ));
                }
            }
            self.landings = record.landed.len();
        }
        let clones = self.clones();
        let clone_has = |object: &str| {
            let has = |clone: &PathBuf| try_git(clone, &["cat-file", "-e", object]).success;
            clones
                .iter()
                .any(|clone| clone.join(".git").is_dir() && has(clone))
        };
        if let Some(name) = self.unlisted() {
            return Some(format!("{name} is not listed"));
        }
        let project = &self.world.project;
        let lost = self.work.iter().find(|work| match work {
            Work::Commit(commit) => !clone_has(commit) && !self.world.has(commit),
            Work::File { name, text, blob } => {
                let on_disk = |clone: &PathBuf| fs::read_to_string(clone.join(name)).ok();
                let there = clones.iter().any(|c| on_disk(c).as_ref() == Some(text));
                !there && !clone_has(blob) && {
                    let args = ["rev-list", "--objects", "--branches", "--tags"];
                    !git(project, &args).contains(blob)
                }
            }
            Work::LfsObject { at, text } => {
                let is_in = |git_dir: PathBuf| {
                    let object = git_dir.join("lfs/objects").join(at);
                    fs::read_to_string(object).is_ok_and(|found| found == *text)
                };
                !is_in(project.join(".git")) && !clones.iter().any(|c| is_in(c.join(".git")))
            }
            Work::Tag { name, object } => {
                let tag = format!("refs/tags/{name}");
                let has = |dir: &PathBuf| {
                    let found = try_git(dir, &["rev-parse", "--verify", "--quiet", &tag]);
                    dir.join(".git").is_dir() && found.success && found.stdout == *object
                };
                !has(project) && !clones.iter().any(has)
            }
        });
        lost.map(|work| format!("lost {work:?}"))
    }

    /// A clone in the run folder that the listing of the project's runs does not have.
    fn unlisted(&self) -> Option<&'static str> {
        let (runs, folders) = read_listed(&self.world.project);
        if folders.iter().any(|folder| folder.id == RUN) {
            return None;
        }
        let listed: Vec<&String> = runs
            .iter()
            .filter(|view| view.record.run_id == RUN)
            .flat_map(|view| &view.clones)
            .collect();
        [WORK_DIR, ASIDE_DIR].into_iter().find(|name| {
            self.world.dir(RUN).join(name).is_dir() && !listed.iter().any(|clone| clone == name)
        })
    }

    /// What a finished run made that its record does not say, although git answers.
    fn unsettled(&self) -> Option<String> {
        let (dir, clone) = (self.world.dir(RUN), self.clone());
        let record = read_record(&dir).ok()?;
        let base = record.base.as_ref()?;
        let range = format!("{base}..refs/heads/{BRANCH_PREFIX}{RUN}");
        let is_open = record.status == RecordStatus::Finished
            && clone.join(".git").is_dir()
            && own_clone_data(&clone).is_ok();
        let made = is_open.then(|| try_git(&clone, &["rev-list", "--count", &range]))?;
        let known = record.head.is_some() && record.commits.is_some() && record.unsettled.is_none();
        (made.success && made.stdout != "0" && !known)
            .then(|| format!("{} commit(s) are not in {record:?}", made.stdout))
    }

    fn check(&mut self, after: &str) {
        if let Some(wrong) = self.wrong() {
            panic!("{wrong}\nafter {after}\nsequence: {:#?}", self.log);
        }
    }
}

// ------------------------------------------------------------------- killed at every step

/// What the agent left in the clone besides its commit.
fn leave_everything(scene: &mut Scene) {
    scene.write("untracked.txt");
    scene.write(".planning/quick/PLAN.md");
    scene.write("a.txt");
    let clone = scene.clone();
    git(&clone, &["stash", "push", "-q", "--", "a.txt"]);
    let stash = git(&clone, &["rev-parse", "refs/stash"]);
    scene.did_commit(stash);
    for (_, leave) in UNSHOWN {
        leave(scene);
    }
}

type Leave = (&'static str, fn(&mut Scene));

/// Work that no listing of git's shows.
const UNSHOWN: &[Leave] = &[
    ("a file in a submodule", |s| s.write("vendor/lib/fix.c")),
    ("a file in .git", |s| s.write(".git/sdd/progress.md")),
    ("a tag", Scene::tag),
    (
        "an LFS object that no commit names",
        Scene::leave_an_lfs_object,
    ),
    (
        "a commit in a ref of a worktree",
        Scene::commit_in_a_ref_of_a_worktree,
    ),
];

/// An image in LFS is committed and removed again before the run ends.
fn with_an_image(scene: &mut Scene) {
    scene.world.dead_run(RUN);
    scene.commit_image(true);
    scene.world.finish(RUN);
}

/// An operation: what comes before it, the operation, and a step it must get to.
type Row = (&'static str, fn(&mut Scene), fn(&Scene), &'static str);

fn finished(scene: &mut Scene) {
    let clone = scene.world.dead_run(RUN);
    let head = commit(&clone, "agent.txt", "agent\n");
    scene.did_commit(head);
    scene.world.finish(RUN);
}

fn land(scene: &Scene) {
    let _ = scene.land();
}

const ROWS: &[Row] = &[
    (
        "a fast-forward landing",
        finished,
        land,
        "fast-forward the checkout",
    ),
    (
        "a landing with an LFS object",
        with_an_image,
        land,
        "put an LFS object into the project",
    ),
    (
        "a landing in a branch that is not checked out",
        |scene| {
            finished(scene);
            git(&scene.world.project, &["switch", "-q", "elsewhere"]);
        },
        land,
        "move the target branch",
    ),
    (
        "a landing with a merge commit",
        |scene| {
            finished(scene);
            commit(&scene.world.project, "owner.txt", "owner\n");
        },
        land,
        "fast-forward the checkout",
    ),
    (
        "the recovery of a crashed run",
        |scene| {
            let clone = scene.world.dead_run(RUN);
            let head = commit(&clone, "agent.txt", "agent\n");
            scene.did_commit(head);
        },
        Scene::scan,
        "track the run's branch",
    ),
    (
        "the slim of a landed run",
        |scene| {
            finished(scene);
            put(&scene.clone(), "in-the-way.txt", "x\n");
            scene.land().unwrap();
            fs::remove_file(scene.clone().join("in-the-way.txt")).unwrap();
        },
        Scene::scan,
        "write run.json",
    ),
    (
        "the scan of a run the owner merged",
        |scene| {
            finished(scene);
            let branch = format!("{BRANCH_PREFIX}{RUN}");
            git(&scene.world.project, &["merge", "-q", "--ff-only", &branch]);
        },
        Scene::scan,
        "delete the run's branch",
    ),
    (
        "the scan of a run folder without a record",
        |scene| {
            let clone = scene.world.dead_run(RUN);
            let head = commit(&clone, "agent.txt", "agent\n");
            scene.did_commit(head);
            fs::remove_file(scene.world.dir(RUN).join(RUN_FILE)).unwrap();
            scene.world.make_old(RUN);
        },
        Scene::scan,
        "set the run folder aside",
    ),
    (
        "ageing out",
        |scene| {
            finished(scene);
            scene.land().unwrap();
            let long_ago = rfc3339(Utc::now() - TimeDelta::days(400));
            scene.world.edit(RUN, |r| r.ended_at = Some(long_ago));
        },
        Scene::scan,
        "set the run folder aside",
    ),
];

/// Do `operation` and return its steps, each with whether it is worth a kill: of the files a
/// tree loses one after the other, only the first two are.
fn steps_of(operation: impl FnOnce()) -> Vec<(String, bool)> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let note = seen.clone();
    stops::during(
        move |step| note.borrow_mut().push(step.to_owned()),
        operation,
    );
    let plain = |name: &String| {
        name.starts_with("delete ")
            && !name.starts_with("delete the ")
            && !["delete run.json", "delete land.lock"].contains(&name.as_str())
    };
    let steps: Vec<String> = seen.take();
    let worth = |n: usize| n < 2 || !steps[n - 2..=n].iter().all(plain);
    let named = steps.iter().enumerate();
    named.map(|(n, step)| (step.clone(), worth(n))).collect()
}

/// Do the operation of `row` once, and then kill it before each of its steps, with two scans
/// after each time. Returns the steps.
fn kill_at_every_step(model: &World, row: &Row, dirty: bool) -> Vec<String> {
    let (name, before, operation, _) = row;
    let prepared = || {
        let mut scene = Scene::new(model);
        before(&mut scene);
        if dirty && scene.clone().is_dir() {
            leave_everything(&mut scene);
        }
        scene
    };
    let check = |mut scene: Scene, killed: &str| {
        let at = format!("{name}, {killed}, dirty: {dirty}");
        scene.check(&at);
        for _ in 0..2 {
            scene.scan();
            scene.check(&format!("{at}, and a scan"));
        }
    };

    let scene = prepared();
    let steps = steps_of(|| operation(&scene));
    check(scene, "not killed");
    let mut scene = prepared();
    scene.while_occupied(operation);
    check(scene, "somebody works there");
    for (n, (step, _)) in steps.iter().enumerate().filter(|(_, (_, worth))| *worth) {
        let scene = prepared();
        let killed = scene.kill(n, operation);
        assert_eq!(killed.as_ref(), Some(step), "{name}: other steps");
        check(scene, &format!("killed before {step:?}"));
    }
    steps.into_iter().map(|(step, _)| step).collect()
}

#[test]
fn an_operation_that_is_killed_at_any_step_loses_nothing() {
    let model = &model();
    std::thread::scope(|scope| {
        for row in ROWS {
            scope.spawn(move || {
                let (name, .., step) = row;
                let steps = kill_at_every_step(model, row, false);
                assert!(steps.iter().any(|s| s == step), "{name}: {steps:?}");
                kill_at_every_step(model, row, true);
            });
        }
    });
}

#[test]
fn work_that_git_does_not_show_is_not_lost_by_any_operation() {
    let model = &model();
    std::thread::scope(|scope| {
        for (name, before, operation, _) in ROWS {
            scope.spawn(move || {
                for (what, leave) in UNSHOWN {
                    let mut scene = Scene::new(model);
                    before(&mut scene);
                    if !scene.clone().is_dir() {
                        continue;
                    }
                    leave(&mut scene);
                    operation(&scene);
                    scene.check(&format!("{name} with {what}"));
                    scene.scan();
                    scene.check(&format!("{name} with {what}, and a scan"));
                }
            });
        }
    });
}

#[test]
fn a_file_written_at_any_step_of_any_operation_is_not_lost() {
    let model = &model();
    std::thread::scope(|scope| {
        for (name, before, operation, _) in ROWS {
            scope.spawn(move || {
                let mut scene = Scene::new(model);
                before(&mut scene);
                let steps = steps_of(|| operation(&scene));
                for (n, (step, _)) in steps.iter().enumerate().filter(|(_, (_, worth))| *worth) {
                    let mut scene = Scene::new(model);
                    before(&mut scene);
                    let at = scene.write_during(n, operation);
                    assert_eq!(at.as_ref(), Some(step), "{name}: other steps");
                    scene.check(&format!("{name}, written before {step:?}"));
                    scene.scan();
                    scene.check(&format!("{name}, written before {step:?}, and a scan"));
                }
            });
        }
    });
}

/// Do `operation` with a git that fails at its call `n`. Returns the command that failed.
fn fail_at(n: usize, operation: impl FnOnce()) -> Option<String> {
    let failed = Rc::new(RefCell::new(None));
    let (note, mut left) = (failed.clone(), n);
    let fails = move |command: &str| {
        let is_it = left == 0;
        if is_it {
            note.replace(Some(command.to_owned()));
        }
        left = left.wrapping_sub(1);
        is_it
    };
    stops::failing(fails, operation);
    failed.take()
}

#[test]
fn a_git_that_fails_at_any_call_of_a_landing_loses_nothing() {
    let model = &model();
    let mut failed = Vec::new();
    for n in 0.. {
        let mut scene = Scene::new(model);
        finished(&mut scene);
        let Some(command) = fail_at(n, || land(&scene)) else {
            break;
        };
        scene.check(&format!("a landing whose git {command} fails (call {n})"));
        scene.scan();
        scene.check(&format!("a landing whose git {command} fails, and a scan"));
        failed.push(command);
    }
    for command in ["for-each-ref", "rev-list", "status", "ls-files"] {
        assert!(failed.iter().any(|f| f == command), "{command}: {failed:?}");
    }
}

/// The owner's word covers the run he named and nothing else.
#[test]
fn a_killed_discard_loses_nothing_of_the_other_runs() {
    let model = &model();
    const OTHER: &str = "oneoff-20260101-090000";
    let prepared = || {
        let mut scene = Scene::new(model);
        finished(&mut scene);
        leave_everything(&mut scene);
        let other = scene.world.dead_run(OTHER);
        commit(&other, "other.txt", "other\n");
        scene.world.finish(OTHER);
        scene
    };
    let discard_other = |scene: &Scene| {
        discard(&scene.world.project, OTHER, &[]).unwrap();
    };
    let scene = prepared();
    let steps = steps_of(|| discard_other(&scene));
    assert!(steps.len() > 4, "{steps:?}");
    for (n, (step, _)) in steps.iter().enumerate().filter(|(_, (_, worth))| *worth) {
        let mut scene = prepared();
        let killed = stops::before(n, || discard_other(&scene));
        assert_eq!(killed.as_ref(), Some(step));
        for _ in 0..2 {
            scene.scan();
            scene.check(&format!("a discard, killed before {step:?}, and a scan"));
        }
    }
}

// ---------------------------------------------------------------------- random sequences

/// A small generator (splitmix64), so that a seed always gives the same sequence.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) % sides as u64).unwrap()
    }
}

/// Something the agent does in its clone. Returns what.
fn agent(scene: &mut Scene, dice: &mut Dice) -> &'static str {
    let clone = scene.clone();
    let name = scene.unique("f");
    match dice.roll(15) {
        14 => {
            scene.commit_in_a_ref_of_a_worktree();
            "commits in a ref of a linked worktree"
        }
        10 => {
            scene.write(&format!("vendor/lib/{name}"));
            "leaves a file in the directory of a submodule"
        }
        11 => {
            scene.write(&format!(".git/sdd/{name}.md"));
            "leaves a file in .git"
        }
        12 => {
            scene.tag();
            "tags its commit"
        }
        13 => {
            scene.commit_image(dice.roll(2) == 0);
            "commits an image in LFS"
        }
        0 | 1 => {
            let made = commit(&clone, &name, "x\n");
            scene.did_commit(made);
            "commits"
        }
        2 => {
            let at = git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]);
            git(&clone, &["switch", "-q", "--detach"]);
            let made = commit(&clone, &name, "x\n");
            scene.did_commit(made);
            git(&clone, &["switch", "-q", &at]);
            "commits on a detached HEAD"
        }
        3 => {
            let at = git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]);
            git(&clone, &["switch", "-q", "-c", &format!("branch-{name}")]);
            let made = commit(&clone, &name, "x\n");
            scene.did_commit(made);
            git(&clone, &["switch", "-q", &at]);
            "commits on another branch"
        }
        4 => {
            scene.write("a.txt");
            "edits a file"
        }
        5 => {
            scene.write(&name);
            "leaves an untracked file"
        }
        6 => {
            scene.write(&format!(".planning/quick/{name}/PLAN.md"));
            "leaves an ignored planning file"
        }
        7 => {
            scene.write(&name);
            git(&clone, &["stash", "push", "-q", "--include-untracked"]);
            let stash = git(&clone, &["rev-parse", "refs/stash"]);
            scene.did_commit(stash);
            "stashes"
        }
        8 => {
            let at = format!("build/{name}");
            git(&clone, &["worktree", "add", "-q", "--detach", &at]);
            scene.write(&format!("{at}/new.txt"));
            "leaves a file in a linked worktree"
        }
        _ => {
            let at = format!("target/{name}");
            git(&clone, &["init", "-q", &at]);
            scene.write(&format!("{at}/new.txt"));
            "leaves another repository"
        }
    }
}

/// Something the owner does in his project. Whatever git refuses changes nothing.
fn owner(scene: &mut Scene, dice: &mut Dice) -> &'static str {
    let project = scene.world.project.clone();
    let config = project.join(".git/config");
    if let Some(whole) = scene.config.take() {
        fs::write(config, whole).unwrap();
        return "the owner repairs his git configuration";
    }
    match dice.roll(14) {
        11 => {
            // A run's branch that is there stays: git makes a symbolic ref of any name.
            let name = ["alias", &format!("{BRANCH_PREFIX}{RUN}")][dice.roll(2)].to_owned();
            let to =
                ["main", "elsewhere", &format!("{BRANCH_PREFIX}{RUN}")][dice.roll(3)].to_owned();
            let (name, to) = (format!("refs/heads/{name}"), format!("refs/heads/{to}"));
            let is_there = try_git(&project, &["show-ref", "--verify", "--quiet", &name]);
            if !is_there.success && name != to {
                try_git(&project, &["symbolic-ref", &name, &to]);
            }
            "the owner gives a branch a second name"
        }
        12 => {
            for name in ["alias", &format!("{BRANCH_PREFIX}{RUN}")] {
                // This refuses an ordinary branch.
                let name = format!("refs/heads/{name}");
                try_git(&project, &["symbolic-ref", "--delete", &name]);
            }
            "the owner takes the second names away"
        }
        13 => {
            let branch = format!("refs/heads/{BRANCH_PREFIX}{RUN}");
            try_git(&project, &["branch", "-f", OF_ANOTHER_RUN, &branch]);
            "the branch of another run gets the work"
        }
        9 => {
            for clone in scene.clones() {
                let tags = "refs/tags/*:refs/tags/*";
                try_git(&project, &["fetch", "-q", clone.to_str().unwrap(), tags]);
            }
            "the owner fetches the tags of the clone"
        }
        10 => {
            for work in &scene.work {
                if let Work::LfsObject { at, text } = work {
                    put(&project.join(".git/lfs/objects"), at, text);
                }
            }
            "the owner fetches the LFS objects"
        }
        0 | 1 => {
            try_git(&project, &["switch", "-q", "main"]);
            try_git(&project, &["rebase", "-q", "side"]);
            "the owner starts to rebase main"
        }
        2 | 3 => {
            try_git(&project, &["rebase", "--abort"]);
            "the owner aborts his rebase"
        }
        4 => {
            try_git(&project, &["bisect", "start", "HEAD", "HEAD~2"]);
            "the owner starts a bisect"
        }
        5 => {
            try_git(&project, &["bisect", "reset"]);
            "the owner ends his bisect"
        }
        6 => {
            let to = ["main", "elsewhere"][dice.roll(2)];
            try_git(&project, &["switch", "-q", to]);
            "the owner switches branches"
        }
        7 => {
            let branch = format!("{BRANCH_PREFIX}{RUN}");
            try_git(&project, &["merge", "-q", "--ff-only", &branch]);
            "the owner merges the run's branch"
        }
        _ => {
            let whole = fs::read_to_string(&config).unwrap();
            fs::write(&config, format!("{whole}\n[broken")).unwrap();
            scene.config = Some(whole);
            "the owner breaks his git configuration"
        }
    }
}

/// Something this program does, killed half of the time. Returns what.
fn program(scene: &mut Scene, dice: &mut Dice) -> String {
    let n = match dice.roll(2) {
        0 => dice.roll(12),
        _ => usize::MAX,
    };
    let operation = |scene: &Scene, is_scan: bool| match is_scan {
        true => scene.scan(),
        false => land(scene),
    };
    match dice.roll(21) {
        19 | 20 => cut_short(scene, dice),
        15 | 16 => {
            let own = format!("{BRANCH_PREFIX}{RUN}");
            let into = [&own, OF_ANOTHER_RUN, "alias", "alias", "elsewhere"][dice.roll(5)];
            format!("a landing in {into}: {:?}", scene.landing(Some(into)))
        }
        17 | 18 => {
            let what = UNANSWERED[dice.roll(UNANSWERED.len())];
            let is_scan = dice.roll(3) > 0;
            let done = scene.unanswered(what, |scene| operation(scene, is_scan));
            format!("a scan ({is_scan}) or a landing, no answer about {what}: {done:?}")
        }
        10 | 11 => {
            let (is_scan, at) = (dice.roll(2) == 0, dice.roll(25));
            let failed = fail_at(at, || operation(scene, is_scan));
            format!("a scan ({is_scan}) or a landing, whose git fails at {failed:?}")
        }
        12 | 13 => {
            let (is_scan, at) = (dice.roll(2) == 0, dice.roll(12));
            let step = scene.write_during(at, |scene| operation(scene, is_scan));
            format!("a scan ({is_scan}) or a landing, with a write before {step:?}")
        }
        14 => {
            let is_scan = dice.roll(2) == 0;
            scene.while_occupied(|scene| operation(scene, is_scan));
            format!("a scan ({is_scan}) or a landing, while somebody works there")
        }
        0..=4 => format!("a scan, killed before {:?}", scene.kill(n, Scene::scan)),
        5..=7 => format!("a landing, killed before {:?}", scene.kill(n, land)),
        8 => {
            // The owner switches branches while the landing is under way.
            let project = scene.world.project.clone();
            let switch = move |step: &str| {
                if step == "fast-forward the checkout" {
                    try_git(&project, &["switch", "-q", "elsewhere"]);
                }
            };
            let said = stops::during(switch, || scene.land());
            format!("a landing during a switch: {said:?}")
        }
        _ => {
            let mut said = Err(String::new().into());
            let killed = stops::before(n, || said = discard(&scene.world.project, RUN, &[]));
            if killed.is_some() || said.is_ok() {
                // The owner gave it up.
                scene.work.clear();
            }
            format!("a discard, killed before {killed:?}: {said:?}")
        }
    }
}

/// A landing whose fast-forward of the checkout is cut short. The owner then does what the
/// message says, or only deletes the lock of the git that is gone.
fn cut_short(scene: &mut Scene, dice: &mut Dice) -> String {
    let project = scene.world.project.clone();
    let landings = || scene.world.record(RUN).landed.len();
    if read_record(&scene.world.dir(RUN)).is_err() || scene.config.is_some() {
        return "no landing: the record or the configuration cannot be read".to_owned();
    }
    let (before, main) = (landings(), scene.world.main());
    let how = ["kill -KILL $PPID", "kill -TERM $PPID", "exit 1"][dice.roll(3)];
    scene.world.pipe_checkouts("*", how);
    let said = scene.land();
    let first = scene.world.root.path().join("first");
    let was_cut = !first.exists();
    if was_cut {
        let why = said.as_ref().expect_err("git was cut short");
        assert_eq!(landings(), before, "recorded as landed: {:#?}", scene.log);
        assert_eq!(scene.world.main(), main, "{:#?}", scene.log);
        if dice.roll(2) == 0 {
            for command in printed_commands(why) {
                scene.world.type_in(&command);
            }
            let status = git(&project, &["status", "--porcelain"]);
            assert_eq!(status, "", "{why}: {:#?}", scene.log);
        }
        let _ = fs::remove_file(project.join(".git/index.lock"));
    }
    git(&project, &["config", "--remove-section", "filter.cut"]);
    fs::remove_file(project.join(".git/info/attributes")).unwrap();
    format!("a landing, cut short {was_cut} by {how}: {said:?}")
}

/// The record ages or breaks. Returns what.
fn time(scene: &mut Scene, dice: &mut Dice) -> &'static str {
    let dir = scene.world.dir(RUN);
    let Ok(record) = read_record(&dir) else {
        scene.world.make_old(RUN);
        return "the run folder gets old";
    };
    match dice.roll(6) {
        0..=2 if record.status != RecordStatus::Finished => {
            let what = UNANSWERED[dice.roll(UNANSWERED.len())];
            let finish = |scene: &Scene| scene.world.finish(RUN);
            if dice.roll(2) == 0 && scene.unanswered(what, finish).is_some() {
                return "the run finishes while git gives no answer";
            }
            scene.world.finish(RUN);
            "the run finishes"
        }
        0..=3 => {
            let long_ago = rfc3339(Utc::now() - TimeDelta::days(400));
            scene.world.edit(RUN, |r| r.ended_at = Some(long_ago));
            "the record gets old"
        }
        4 => {
            fs::write(dir.join(RUN_FILE), "{\"schema\":").unwrap();
            "the record is cut short"
        }
        _ => {
            fs::remove_file(dir.join(RUN_FILE)).unwrap();
            "the record is gone"
        }
    }
}

/// Play the sequence of `seed`.
fn play(model: &World, seed: u64) {
    let mut dice = Dice(seed);
    let mut scene = Scene::new(model);
    scene.log.push(format!("GSDMM_PROOF_SEED={seed}"));
    for _ in 0..12 {
        if scene.world.dir(&format!("{RUN}{ASIDE_SUFFIX}")).exists() {
            scene.scan();
        }
        let run_is_there = scene.world.dir(RUN).is_dir();
        let did = if !run_is_there && scene.config.is_none() {
            // Whatever became of the run before, its work was looked at.
            scene.landings = 0;
            if scene.world.runs.join(format!("{RUN}.removing")).exists() {
                scene.scan();
            }
            let branch = format!("{BRANCH_PREFIX}{RUN}");
            let old = scene.unique("old");
            let name = format!("refs/heads/{branch}");
            try_git(&scene.world.project, &["symbolic-ref", "--delete", &name]);
            try_git(&scene.world.project, &["branch", "-m", &branch, &old]);
            let clone = scene.world.dead_run(RUN);
            let head = commit(&clone, &scene.unique("agent"), "agent\n");
            scene.did_commit(head);
            if dice.roll(3) > 0 {
                scene.world.finish(RUN);
            }
            "a run".to_owned()
        } else {
            match dice.roll(10) {
                0..=2 if scene.clone().join(".git").is_dir() => {
                    format!("the agent {}", agent(&mut scene, &mut dice))
                }
                0..=4 => owner(&mut scene, &mut dice).to_owned(),
                5 if run_is_there => time(&mut scene, &mut dice).to_owned(),
                _ => program(&mut scene, &mut dice),
            }
        };
        scene.log.push(did.clone());
        scene.check(&did);
    }
    // Whatever the owner left half-way he ends now, and nothing may go with it.
    if let Some(whole) = scene.config.take() {
        fs::write(scene.world.project.join(".git/config"), whole).unwrap();
    }
    try_git(&scene.world.project, &["rebase", "--abort"]);
    try_git(&scene.world.project, &["bisect", "reset"]);
    scene.check("the end of the owner's rebase");
    for _ in 0..2 {
        scene.scan();
        scene.check("a scan at the end");
    }
    if let Some(wrong) = scene.unsettled() {
        panic!("{wrong}\nat the end\nsequence: {:#?}", scene.log);
    }
}

#[test]
fn random_sequences_lose_nothing() {
    let model = &model();
    let number = |name: &str| std::env::var(name).ok().map(|v| v.parse::<u64>().unwrap());
    if let Some(seed) = number("GSDMM_PROOF_SEED") {
        return play(model, seed);
    }
    let runs = number("GSDMM_PROOF_RUNS").unwrap_or(24);
    std::thread::scope(|scope| {
        for first in 0..4 {
            scope.spawn(move || (first..runs).step_by(4).for_each(|seed| play(model, seed)));
        }
    });
}
