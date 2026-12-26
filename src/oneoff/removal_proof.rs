//! Proof that nothing a run made is lost: every operation is killed at every step, and random
//! sequences of what the agent, the owner and this program do are played.
//!
//! After each step every piece of work must be in a branch or tag of the project, or still be
//! in the run's clone. A sequence is made from a seed. A failure names it, and
//! `GSDMM_PROOF_SEED=<seed>` plays that one alone; `GSDMM_PROOF_RUNS=<n>` plays more of them.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use chrono::{TimeDelta, Utc};

use super::land::{discard, merge, LandOptions};
use super::recycle::recycle_project;
use super::removal::stops;
use super::store::{read_record, rfc3339, RecordStatus};
use super::testing::{commit, git, put, try_git, World, RUN};
use super::{ASIDE_DIR, ASIDE_SUFFIX, BRANCH_PREFIX, LAND_LOCK_FILE, RUN_FILE, WORK_DIR};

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

/// A project that ignores its planning files. `main` cannot be rebased onto `side` without a
/// conflict, so a rebase stops half-way.
fn model() -> World {
    let world = World::with_ignore("build/\ntarget/\n.planning/\n");
    let project = &world.project;
    git(project, &["switch", "-q", "-c", "side"]);
    commit(project, "a.txt", "side\n");
    git(project, &["switch", "-q", "main"]);
    commit(project, "b.txt", "two\n");
    commit(project, "a.txt", "three\n");
    git(project, &["branch", "elsewhere"]);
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

    // ----------------------------------------------------------- what the program does

    fn scan(&self) {
        recycle_project(&self.world.project);
    }

    fn land(&self) -> Result<String, String> {
        merge(&self.world.project, RUN, &LandOptions::new(Vec::new()))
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
        let lost = self.work.iter().find(|work| match work {
            Work::Commit(commit) => !clone_has(commit) && !self.world.has(commit),
            Work::File { name, text, blob } => {
                let on_disk = |clone: &PathBuf| fs::read_to_string(clone.join(name)).ok();
                let there = clones.iter().any(|c| on_disk(c).as_ref() == Some(text));
                !there && !clone_has(blob) && {
                    let args = ["rev-list", "--objects", "--branches", "--tags"];
                    !git(&self.world.project, &args).contains(blob)
                }
            }
        });
        lost.map(|work| format!("lost {work:?}"))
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
        discard(&scene.world.project, OTHER).unwrap();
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
    match dice.roll(10) {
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
    match dice.roll(9) {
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
    match dice.roll(10) {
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
            let mut said = Err(String::new());
            let killed = stops::before(n, || said = discard(&scene.world.project, RUN));
            if killed.is_some() || said.is_ok() {
                // The owner gave it up.
                scene.work.clear();
            }
            format!("a discard, killed before {killed:?}: {said:?}")
        }
    }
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
