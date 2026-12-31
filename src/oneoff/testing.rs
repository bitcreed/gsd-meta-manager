//! A project and its one-off runs in scratch directories, for the tests of this module.
//!
//! [`World`] points the one-off root of its thread at its own directory, so a test calls
//! the same functions the program calls. The clones are made as a launch makes them.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::Utc;

use super::launch::settle_work;
use super::store::{
    project_dir_for, read_record, rfc3339, set_test_root, write_record, RecordStatus, RunRecord,
};
use super::{AgentOutcome, Mode, TaskSpec, BRANCH_PREFIX, WORK_DIR};
use crate::launcher::process::run_bounded_with_stderr;
use crate::launcher::push::{self, planted};

/// The run most tests use.
pub(crate) const RUN: &str = "oneoff-20260101-100000";

pub(crate) struct World {
    pub root: tempfile::TempDir,
    pub project: PathBuf,
    /// Holds one directory per run.
    pub runs: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        set_test_root(None);
    }
}

/// Hardened git with the repository's own configuration, without the host's, with a fixed
/// identity.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let run = try_git(dir, args);
    assert!(run.success, "git {args:?}: {}", run.last_error);
    run.stdout
}

/// [`git`] for a command that may fail.
pub(crate) fn try_git(dir: &Path, args: &[&str]) -> push::GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    full.extend(identity.iter().chain(args).map(OsString::from));
    push::git_mirror_only(full, push::GIT_QUICK)
}

/// Make `at` in the working tree `dir` a submodule whose commit nobody has, and commit that.
/// Its directory is there and empty, as in a clone that was made without its submodules.
pub(crate) fn commit_gitlink(dir: &Path, at: &str) -> String {
    let entry = format!("160000,{},{at}", "1".repeat(40));
    git(dir, &["update-index", "--add", "--cacheinfo", &entry]);
    fs::create_dir_all(dir.join(at)).unwrap();
    git(dir, &["commit", "-qm", at]);
    git(dir, &["rev-parse", "HEAD"])
}

/// Write `text` to `name` in `dir` and stage `blob` for it, as a clean filter does. The file
/// is old enough that git trusts its time and size. The attributes of the name have to say
/// `filter=lfs`.
pub(crate) fn add_through_a_filter(dir: &Path, name: &str, text: &str, blob: &str) {
    put(dir, name, text);
    let old = SystemTime::now() - Duration::from_secs(3600);
    let file = fs::File::options().write(true).open(dir.join(name));
    file.unwrap().set_modified(old).unwrap();
    let mut said = tempfile::NamedTempFile::new().unwrap();
    std::io::Write::write_all(&mut said, blob.as_bytes()).unwrap();
    let clean = format!(
        "filter.lfs.clean=cat >/dev/null; cat '{}'",
        said.path().display()
    );
    let required = "filter.lfs.required=true";
    git(dir, &["-c", &clean, "-c", required, "add", name]);
}

/// Write `name` in `dir` and stage it as git-lfs does: the bytes go to the LFS objects of
/// `git_dir`, git gets the pointer. Returns the place of the object below `lfs/objects`.
pub(crate) fn add_with_lfs(dir: &Path, git_dir: &Path, name: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    let id: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let object = format!("{}/{}/{id}", &id[..2], &id[2..4]);
    put(&git_dir.join("lfs/objects"), &object, text);
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize {}\n",
        text.len()
    );
    add_through_a_filter(dir, name, text, &pointer);
    object
}

/// Write `name` in `dir`, its directories included.
pub(crate) fn put(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Commit everything that is not ignored in `dir` and return the commit.
pub(crate) fn commit(dir: &Path, name: &str, text: &str) -> String {
    put(dir, name, text);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", name]);
    git(dir, &["rev-parse", "HEAD"])
}

/// The commands in the lines of `text`, a failed landing's, that say how to undo it.
pub(crate) fn printed_commands(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with("to finish it"))
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .map(str::to_owned)
        .collect()
}

/// Something that is out of the way until [`Hidden::back`].
#[must_use]
pub(crate) struct Hidden {
    at: PathBuf,
    held: PathBuf,
}

impl Hidden {
    /// Put it back, unless the folder it was in is gone.
    pub(crate) fn back(self) {
        if self.at.parent().unwrap().is_dir() {
            fs::rename(self.held, self.at).unwrap();
        }
    }
}

/// The branch of a run that is not there.
pub(crate) const OF_ANOTHER_RUN: &str = "gsd-oneoff/oneoff-20260101-090000";

/// Every way in which git gives no answer about the clone of a run, by what does not answer.
pub(crate) const UNANSWERED: [&str; 3] = ["the base", "the head", "the work branch"];

impl World {
    /// Move the file `at` out of the project and its clones.
    pub(crate) fn hide(&self, at: PathBuf) -> Hidden {
        let held = tempfile::NamedTempFile::new_in(self.root.path()).unwrap();
        let held = held.into_temp_path().keep().unwrap();
        fs::rename(&at, &held).unwrap();
        Hidden { at, held }
    }

    /// Hide the loose object `id` of the repository `dir`. Its refs are still listed, and
    /// whatever has to read the object fails.
    pub(crate) fn hide_object(&self, dir: &Path, id: &str) -> Hidden {
        self.hide(dir.join(".git/objects").join(&id[..2]).join(&id[2..]))
    }

    /// Take away git's answer about `what` ([`UNANSWERED`]) in the clone of the run `id`,
    /// which is at `head`.
    pub(crate) fn unanswered(&self, what: &str, id: &str, head: &str) -> Hidden {
        let work = self.clone_of(id);
        match what {
            "the base" => self.hide_object(&work, &self.record(id).base.unwrap()),
            "the head" => self.hide_object(&work, head),
            _ => {
                let reference = work.join(format!(".git/refs/heads/{BRANCH_PREFIX}{id}"));
                let hidden = self.hide(reference.clone());
                fs::write(reference, "").unwrap();
                hidden
            }
        }
    }

    /// Have the project pipe the files `pattern` names through a script when it checks them
    /// out. The first time, the script does `cut` before it passes the text on, with git as
    /// `$PPID`.
    pub(crate) fn pipe_checkouts(&self, pattern: &str, cut: &str) {
        use std::os::unix::fs::PermissionsExt;
        let script = self.root.path().join("smudge.sh");
        let first = self.root.path().join("first");
        let text = format!(
            "#!/bin/sh\nif [ -e '{0}' ]; then rm '{0}'; {cut}; fi\nexec cat\n",
            first.display()
        );
        fs::write(&first, "").unwrap();
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let attributes = format!("{pattern} filter=cut\n");
        put(&self.project, ".git/info/attributes", &attributes);
        for (key, value) in [
            ("smudge", script.to_str().unwrap()),
            ("clean", "cat"),
            ("required", "true"),
        ] {
            let key = format!("filter.cut.{key}");
            git(&self.project, &["config", &key, value]);
        }
    }

    /// A project whose `*.bin` files are LFS files, and a branch `elsewhere`. Its checkout
    /// writes the pointers, also where the host has set up git-lfs.
    pub(crate) fn with_lfs() -> World {
        let world = World::new();
        // An empty `process` turns the host's `smudge` and `clean` off as well.
        for (key, value) in [("process", ""), ("required", "false")] {
            let key = format!("filter.lfs.{key}");
            git(&world.project, &["config", &key, value]);
        }
        commit(&world.project, ".gitattributes", "*.bin filter=lfs -text\n");
        git(&world.project, &["branch", "elsewhere"]);
        world
    }

    /// Have the project need a filter for its LFS files, as `git lfs install` does. The
    /// stand-in takes a content from the project's LFS objects and fails when it is not there.
    /// It has a name of its own, so that a git-lfs that the host has set up does not run.
    pub(crate) fn require_lfs(&self) {
        let folder = self.root.path().display();
        let smudge = format!(
            "id=$(sed -n 's/^oid sha256://p')\n\
             two=$(echo \"$id\" | cut -c1-2); four=$(echo \"$id\" | cut -c3-4)\n\
             exec cat '{}/.git/lfs/objects'/\"$two/$four/$id\"\n",
            self.project.display()
        );
        let clean = format!(
            "f='{folder}'/clean.$$; cat >\"$f\"\n\
             if grep -q '^version https://git-lfs' \"$f\"; then cat \"$f\"; rm \"$f\"; exit; fi\n\
             if command -v sha256sum >/dev/null; then sum=$(sha256sum <\"$f\")\n\
             else sum=$(shasum -a 256 <\"$f\"); fi\n\
             printf 'version https://git-lfs.github.com/spec/v1\\noid sha256:%s\\nsize %d\\n' \\\n\
             \"${{sum%% *}}\" $(wc -c <\"$f\")\nrm \"$f\"\n"
        );
        for (name, text) in [("smudge", smudge), ("clean", clean)] {
            let script = self.root.path().join(format!("lfs-{name}.sh"));
            fs::write(&script, text).unwrap();
            let command = format!("sh '{}'", script.display());
            let key = format!("filter.stand-in.{name}");
            git(&self.project, &["config", &key, &command]);
        }
        let required = ["config", "filter.stand-in.required", "true"];
        git(&self.project, &required);
        let attributes = "*.bin filter=stand-in\n";
        put(&self.project, ".git/info/attributes", attributes);
    }

    /// The clone of a finished run ([`RUN`]) with the image `img.bin` in LFS, and where its
    /// object is below `lfs/objects`.
    pub(crate) fn run_with_an_image(&self) -> (PathBuf, String) {
        let work = self.dead_run(RUN);
        let object = add_with_lfs(&work, &work.join(".git"), "img.bin", "an image\n");
        git(&work, &["commit", "-qm", "image"]);
        self.finish(RUN);
        assert_eq!(git(&work, &["status", "--porcelain"]), "");
        (work, object)
    }

    /// Run `command` in a shell as the owner does, from another folder.
    pub(crate) fn type_in(&self, command: &str) {
        let home = self.root.path();
        let env = [
            ("HOME", home.to_str().unwrap()),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ];
        let args = ["-c".into(), command.into()];
        let budget = Duration::from_secs(60);
        let ended = run_bounded_with_stderr("sh", &args, Some(home), &env, budget);
        let (out, line) = ended.unwrap_or_else(|| panic!("{command}: did not end"));
        assert!(out.status.success(), "{command}: {line}");
    }

    /// A project whose `main` holds `a.txt` and a `.gitignore` with `ignore` in it.
    pub(crate) fn with_ignore(ignore: &str) -> World {
        let root = tempfile::TempDir::new().unwrap();
        let project = root.path().join("project");
        fs::create_dir(&project).unwrap();
        let project = fs::canonicalize(project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        for (key, value) in [("user.name", "o"), ("user.email", "o@example.com")] {
            git(&project, &["config", key, value]);
        }
        put(&project, ".gitignore", ignore);
        commit(&project, "a.txt", "one\n");
        World::around(root, project)
    }

    /// A world whose project is a copy of `project`.
    pub(crate) fn copy_of(project: &Path) -> World {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &to);
                } else {
                    fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let root = tempfile::TempDir::new().unwrap();
        let to = fs::canonicalize(root.path()).unwrap().join("project");
        copy(project, &to);
        World::around(root, to)
    }

    fn around(root: tempfile::TempDir, project: PathBuf) -> World {
        set_test_root(Some(root.path().join("oneoff")));
        let runs = project_dir_for(&project).unwrap();
        fs::create_dir_all(&runs).unwrap();
        World {
            root,
            project,
            runs,
        }
    }

    pub(crate) fn new() -> World {
        World::with_ignore("build/\ntarget/\n*.local\n")
    }

    pub(crate) fn dir(&self, id: &str) -> PathBuf {
        self.runs.join(id)
    }

    pub(crate) fn clone_of(&self, id: &str) -> PathBuf {
        self.dir(id).join(WORK_DIR)
    }

    pub(crate) fn record(&self, id: &str) -> RunRecord {
        read_record(&self.dir(id)).unwrap()
    }

    pub(crate) fn main(&self) -> String {
        git(&self.project, &["rev-parse", "refs/heads/main"])
    }

    /// The tip of the run's branch in the project.
    pub(crate) fn tracked(&self, id: &str) -> Option<String> {
        let name = format!("refs/heads/{BRANCH_PREFIX}{id}");
        let run = try_git(&self.project, &["rev-parse", "--verify", "--quiet", &name]);
        run.success.then_some(run.stdout)
    }

    /// A run whose launcher has died: the clone at the project's HEAD, the record still
    /// says `running` and nothing holds a lock. Returns the clone.
    pub(crate) fn dead_run(&self, id: &str) -> PathBuf {
        let dir = self.dir(id);
        fs::create_dir(&dir).unwrap();
        let work = dir.join(WORK_DIR);
        let base = git(&self.project, &["rev-parse", "HEAD"]);
        let (from, to) = (self.project.to_str().unwrap(), work.to_str().unwrap());
        git(&dir, &["clone", "-q", "--no-hardlinks", from, to]);
        git(
            &work,
            &["switch", "-q", "-c", &format!("{BRANCH_PREFIX}{id}")],
        );
        planted::save_baseline_if_absent(&dir, &planted::snapshot(&work)).unwrap();
        self.record_hooks(id);
        let mut record = RunRecord::new(
            id,
            "p",
            self.project.clone(),
            Mode::Quick,
            TaskSpec::Text("x".to_owned()),
            "agent",
            "m",
            10.0,
            60.0,
            Utc::now(),
        );
        record.status = RecordStatus::Running;
        record.base = Some(base.clone());
        record.dispatch_tip = Some(base);
        record.dispatch_branch = push::head_branch(&self.project);
        record.dispatch_detached = record.dispatch_branch.is_none();
        write_record(&dir, &record).unwrap();
        work
    }

    /// Have the project's hooks as they are now for those it had when the run `id` was started.
    pub(crate) fn record_hooks(&self, id: &str) {
        let _ = fs::remove_file(self.dir(id).join(super::hooks::RECORD_FILE));
        super::hooks::record(&self.project, &self.dir(id), &self.driver_root()).unwrap();
    }

    /// Where the driver keeps its records.
    pub(crate) fn driver_root(&self) -> PathBuf {
        self.root.path().join("driver")
    }

    /// Finish the run `id` as its launcher does: its facts are read and its branch tracked.
    pub(crate) fn finish(&self, id: &str) {
        let mut record = self.record(id);
        let (dir, work) = (self.dir(id), self.clone_of(id));
        settle_work(&self.project, &dir, &work, id, Mode::Quick, &mut record);
        record.outcome = Some(AgentOutcome::Finished);
        record.status = RecordStatus::Finished;
        record.ended_at = Some(rfc3339(Utc::now()));
        write_record(&dir, &record).unwrap();
    }

    /// A finished run whose agent committed `agent.txt`. Returns the clone and the head.
    pub(crate) fn finished_run(&self, id: &str) -> (PathBuf, String) {
        let work = self.dead_run(id);
        let head = commit(&work, "agent.txt", "agent\n");
        self.finish(id);
        (work, head)
    }

    /// Change the record of `id` on disk.
    pub(crate) fn edit(&self, id: &str, edit: impl FnOnce(&mut RunRecord)) {
        let mut record = self.record(id);
        edit(&mut record);
        write_record(&self.dir(id), &record).unwrap();
    }

    /// Make the directory of `id` look two hours old.
    pub(crate) fn make_old(&self, id: &str) {
        let old = SystemTime::now() - Duration::from_secs(2 * 3600);
        let dir = self.dir(id);
        fs::File::open(dir).unwrap().set_modified(old).unwrap();
    }

    /// Whether `commit` is in a branch or tag of the project.
    pub(crate) fn has(&self, commit: &str) -> bool {
        let found = try_git(
            &self.project,
            &[
                "for-each-ref",
                "--contains",
                commit,
                "refs/heads",
                "refs/tags",
            ],
        );
        found.success && !found.stdout.is_empty()
    }

    /// A process that works in `dir` until the returned [`Worker`] is dropped, or, with
    /// `open`, one that works elsewhere and has that file open.
    pub(crate) fn worker(&self, dir: &Path, open: Option<&Path>) -> Worker {
        let own = tempfile::TempDir::new_in(self.root.path()).unwrap();
        let (up, stop) = (own.path().join("up"), own.path().join("stop"));
        let script = "if [ -n \"$3\" ]; then exec 9>>\"$3\"; fi; echo $$ >\"$1.new\"; \
                      mv \"$1.new\" \"$1\"; while [ ! -e \"$2\" ]; do sleep 0.02; done";
        let mut args: Vec<std::ffi::OsString> = vec!["-c".into(), script.into(), "sh".into()];
        args.extend([up.clone().into(), stop.clone().into()]);
        args.push(open.map_or_else(Default::default, |file| file.as_os_str().to_owned()));
        let cwd = if open.is_some() { own.path() } else { dir }.to_path_buf();
        let thread = std::thread::spawn(move || {
            let budget = Duration::from_secs(300);
            let ended = crate::launcher::process::run_bounded("sh", &args, Some(&cwd), &[], budget);
            assert!(ended.is_some_and(|out| out.status.success()));
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let pid = loop {
            if let Ok(pid) = fs::read_to_string(&up) {
                break pid.trim().to_owned();
            }
            assert!(std::time::Instant::now() < deadline, "the worker started");
            std::thread::yield_now();
        };
        Worker {
            own,
            pid,
            thread: Some(thread),
        }
    }
}

/// A process a test started ([`World::worker`]). It ends when this is dropped.
pub(crate) struct Worker {
    own: tempfile::TempDir,
    pub pid: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        fs::write(self.own.path().join("stop"), "").unwrap();
        let ended = self.thread.take().unwrap().join();
        assert!(
            ended.is_ok() || std::thread::panicking(),
            "the worker ended"
        );
    }
}
