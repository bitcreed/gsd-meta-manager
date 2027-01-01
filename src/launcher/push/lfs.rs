//! The LFS objects that a push's commits name, sent before the branch moves. git-lfs takes its
//! address, and programs to start, from the repository it runs in. So it runs in a scratch
//! repository made for one push, where the only bytes an agent wrote are those of checked objects.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::history::{label, small_blobs};
use super::remote::{Remote, REMOTE_NAME};
use super::{
    git_mirror_files, git_mirror_only, redact_captured, NotServed, TipPush, GIT_QUICK,
    TRANSPORT_ENV,
};
use crate::bounded_output::{BoundedFailure, BoundedOutput};
use crate::envelope::scan::{printable, scan_object, ScanLimits, ScanReport, SkipReason};
use crate::launcher::process::try_run_bounded_with_stderr_env;
use crate::oneoff::lfs::{self, OutOfTime, Pointer};
use crate::state_reader::git_ops::GIT_REPO_ENV;

/// For all objects of a push together, to copy them and to upload them.
const COPY_BUDGET: Duration = Duration::from_secs(600);
const UPLOAD_BUDGET: Duration = Duration::from_secs(600);

/// How many files a message names.
const NAMED: usize = 3;

#[derive(Debug)]
pub(super) enum NotSent {
    /// The source may not be read any more.
    NotServed(NotServed),
    Because(String),
}

impl From<String> for NotSent {
    fn from(why: String) -> NotSent {
        NotSent::Because(why)
    }
}

/// Send the LFS objects that `tip` and its commits name and the remote lacks, and return what the
/// credential scan of them found. With a finding nothing was sent. Without an LFS file in what the
/// push adds nothing is started, made or asked for.
pub(super) fn send(
    req: &TipPush<'_>,
    remote: &Remote,
    tip: &str,
    temp_dir: &Path,
) -> Result<ScanReport, NotSent> {
    let pointers = added_pointers(req.mirror, tip, &remote.known_ids(), temp_dir)?;
    if pointers.is_empty() {
        return Ok(ScanReport::default());
    }
    let adds = format!("the commits add {} in Git LFS", files_of(pointers.iter()));
    find_git_lfs(temp_dir).map_err(|why| format!("{adds}, and {why}"))?;
    // The scans took their time.
    (req.source)().map_err(NotSent::NotServed)?;

    let scratch = Scratch::new(req.scan_dir)?;
    let end = Instant::now() + COPY_BUDGET;
    let copied = match lfs::copy(req.lfs_sources, &pointers, &scratch.git_dir(), end) {
        Ok(copied) => copied,
        Err(OutOfTime) => {
            let minutes = COPY_BUDGET.as_secs() / 60;
            let why = format!("{adds}, and copying the objects took more than {minutes} minutes");
            return Err(why.into());
        }
    };
    let report = scan(&scratch, &pointers, &copied)?;
    if !report.is_clean() {
        return Ok(report);
    }
    scratch.add_commit(req.dest, &pointers, temp_dir)?;
    scratch.configure(remote.destination())?;
    upload(&scratch, req.dest, &pointers, &copied)?;
    Ok(report)
}

pub(super) fn add_report(all: &mut ScanReport, more: ScanReport) {
    all.findings.extend(more.findings);
    all.skipped.extend(more.skipped);
    all.files_scanned += more.files_scanned;
    all.bytes_scanned += more.bytes_scanned;
    all.sort();
}

/// Any small blob that is a pointer counts, as for git-lfs itself: attributes are not asked.
fn added_pointers(
    mirror: &Path,
    tip: &str,
    known: &[String],
    temp_dir: &Path,
) -> Result<Vec<Pointer>, String> {
    let mut pointers: Vec<Pointer> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let take = |path: &str, bytes: &[u8]| {
        let pointer = Pointer::read(bytes, path);
        pointers.extend(pointer.filter(|p| seen.insert(p.id.clone())));
    };
    small_blobs(mirror, tip, known, Pointer::MAX_BYTES, temp_dir, take)
        .map_err(|why| format!("could not look for LFS files in what the push adds: {why}"))?;
    Ok(pointers)
}

/// The names of a few files, and how many more there are. They are fit for a report already.
fn files_of<'a>(pointers: impl ExactSizeIterator<Item = &'a Pointer>) -> String {
    let more = pointers.len().saturating_sub(NAMED);
    let named: Vec<&str> = pointers.take(NAMED).map(|p| p.file.as_str()).collect();
    let named = named.join(", ");
    match more {
        0 => named,
        more => format!("{named} and {more} more file(s)"),
    }
}

fn find_git_lfs(any_dir: &Path) -> Result<(), String> {
    match git_lfs(&["version"], any_dir, GIT_QUICK) {
        Ok((out, _)) if out.status.success() => Ok(()),
        Ok((_, line)) => Err(format!("`git-lfs version` failed: {}", shown(&line))),
        Err(BoundedFailure::Spawn(io::ErrorKind::NotFound)) => Err(
            "git-lfs was not found on the PATH of this host; install it, then push again"
                .to_owned(),
        ),
        Err(failure) => Err(format!("git-lfs could not be run: {}", said_by(failure))),
    }
}

fn said_by(failure: BoundedFailure) -> String {
    match failure {
        BoundedFailure::TimedOut => "it did not end in time".to_owned(),
        BoundedFailure::Spawn(kind) | BoundedFailure::Io(kind) | BoundedFailure::Sink(kind) => {
            kind.to_string()
        }
    }
}

/// Text of git-lfs or a server, fit for a terminal and a log.
fn shown(text: &str) -> String {
    printable(&redact_captured(text))
}

/// Not as `git lfs`: a time limit would then end git and leave git-lfs running. `GIT_DIR` is not
/// set, because git-lfs hands it on to the programs by which it sends to a `file://` remote, which
/// then take it for the remote.
fn git_lfs(
    args: &[&str],
    cwd: &Path,
    budget: Duration,
) -> Result<(BoundedOutput, String), BoundedFailure> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let env = [&TRANSPORT_ENV[..], &[("LC_ALL", "C")]].concat();
    try_run_bounded_with_stderr_env("git-lfs", &args, Some(cwd), GIT_REPO_ENV, &env, budget)
}

/// A repository of the launcher, deleted when this is dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    fn new(scan_dir: &Path) -> Result<Scratch, String> {
        let mut name = OsString::from("lfs-");
        name.push(scan_dir.file_name().unwrap_or_default());
        let scratch = Scratch(scan_dir.with_file_name(name));
        let at = scratch.0.display();
        // A push that was killed leaves one.
        match fs::remove_dir_all(&scratch.0) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(format!("could not delete {at}: {e}"));
            }
            _ => {}
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&scratch.0)
            .map_err(|e| format!("could not make {at}: {e}"))?;
        let mut args: Vec<OsString> = vec!["init".into(), "--quiet".into(), "--template=".into()];
        args.push(scratch.0.clone().into());
        let made = git_mirror_only(args, GIT_QUICK);
        if !made.success {
            return Err(format!("git init {at} failed: {}", made.last_error));
        }
        Ok(scratch)
    }

    fn git_dir(&self) -> PathBuf {
        self.0.join(".git")
    }

    fn storage(&self) -> PathBuf {
        self.git_dir().join("lfs")
    }

    fn object(&self, pointer: &Pointer) -> PathBuf {
        let (two, four) = (&pointer.id[..2], &pointer.id[2..4]);
        let folder = self.storage().join("objects").join(two).join(four);
        folder.join(&pointer.id)
    }

    /// One commit on `reference` with a pointer file for each object, written anew and named by
    /// the object's id.
    fn add_commit(
        &self,
        reference: &str,
        pointers: &[Pointer],
        temp_dir: &Path,
    ) -> Result<(), String> {
        let mut text = format!(
            "commit {reference}\ncommitter gsd-meta-manager <gsd-meta-manager@localhost> 0 +0000\n\
             data 0\n"
        );
        for Pointer { id, size, .. } in pointers {
            let pointer = format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize {size}\n"
            );
            let length = pointer.len();
            text.push_str(&format!("M 100644 inline {id}\ndata {length}\n{pointer}"));
        }
        let files = || -> io::Result<(File, File)> {
            let mut stream = tempfile::tempfile_in(temp_dir)?;
            stream.write_all(text.as_bytes())?;
            stream.rewind()?;
            Ok((stream, tempfile::tempfile_in(temp_dir)?))
        };
        let (stream, out) = files().map_err(|e| format!("could not write a list for git: {e}"))?;
        let args = ["fast-import", "--quiet"];
        let made = git_mirror_files(&self.git_dir(), &args, Some(stream), out, GIT_QUICK);
        if !made.success {
            return Err(format!("git fast-import failed: {}", made.last_error));
        }
        Ok(())
    }

    fn configure(&self, destination: &str) -> Result<(), String> {
        // The destination is resolved, and the host's rules apply once: a rule that maps the whole
        // URL to itself wins over every other.
        let keep = |rule: &str| (format!("url.{destination}.{rule}"), destination.into());
        let settings: [(String, OsString); 6] = [
            (format!("remote.{REMOTE_NAME}.url"), destination.into()),
            keep("insteadOf"),
            keep("pushInsteadOf"),
            ("lfs.storage".to_owned(), self.storage().into()),
            ("lfs.allowincompletepush".to_owned(), "false".into()),
            ("lfs.locksverify".to_owned(), "false".into()),
        ];
        for (key, value) in settings {
            self.set(&key, value)?;
        }
        Ok(())
    }

    fn set(&self, key: &str, value: OsString) -> Result<(), String> {
        let mut args: Vec<OsString> = vec!["--git-dir".into(), self.git_dir().into()];
        args.extend(["config".into(), "--local".into(), key.into(), value]);
        let set = git_mirror_only(args, GIT_QUICK);
        if !set.success {
            return Err(format!("git config failed: {}", set.last_error));
        }
        Ok(())
    }
}

/// A limit of its own, as each scan of a push has.
fn scan(
    scratch: &Scratch,
    pointers: &[Pointer],
    copied: &[Result<(), String>],
) -> Result<ScanReport, String> {
    let mut report = ScanReport::default();
    let limits = ScanLimits::default();
    let mut spent = 0;
    for (pointer, _) in pointers.iter().zip(copied).filter(|(_, c)| c.is_ok()) {
        let label = label(&pointer.id, &pointer.file);
        if let Some(reason) = limits.declines(spent, pointer.size) {
            report.skip(label, reason);
            continue;
        }
        spent += pointer.size;
        match fs::read(scratch.object(pointer)) {
            Ok(bytes) => scan_object(&mut report, label, &bytes),
            Err(e) => {
                let detail = e.to_string();
                report.skip(label, SkipReason::Unreadable { detail });
            }
        }
    }
    Ok(report)
}

/// Only exit status 0 says that the remote has every object.
fn upload(
    scratch: &Scratch,
    reference: &str,
    pointers: &[Pointer],
    copied: &[Result<(), String>],
) -> Result<(), String> {
    let (out, line) = match git_lfs(&["push", REMOTE_NAME, reference], &scratch.0, UPLOAD_BUDGET) {
        Ok(ended) => ended,
        Err(failure) => {
            let files = files_of(pointers.iter());
            let why = said_by(failure);
            return Err(format!("the LFS object(s) of {files} were not sent: {why}"));
        }
    };
    if out.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    // git-lfs lists an object that the remote wants and that is not in the scratch repository.
    let is_missing = |pointer: &Pointer| {
        let mut lines = stdout.lines().filter(|line| line.contains("(missing)"));
        lines.any(|line| line.contains(&pointer.id))
    };
    let missing: Vec<String> = pointers
        .iter()
        .zip(copied)
        .filter(|(pointer, _)| is_missing(pointer))
        .map(|(pointer, copied)| {
            let why = copied.as_ref().err().map_or("it is gone", String::as_str);
            format!("{} ({}): {}", pointer.file, pointer.id, shown(why))
        })
        .collect();
    if missing.is_empty() {
        let files = files_of(pointers.iter());
        let why = shown(&line);
        return Err(format!("the LFS object(s) of {files} were not sent: {why}"));
    }
    let more = match missing.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!("; and {more} more"),
    };
    let named: Vec<String> = missing.into_iter().take(NAMED).collect();
    Err(format!(
        "the remote lacks LFS object(s) that cannot be sent: {}{more}",
        named.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use sha2::{Digest, Sha256};

    use super::super::tests::{git_ok, git_says, PushSetup, RUN_REF};
    use super::super::{NotScanned, TipPushed};
    use super::*;
    use crate::launcher::process::run_bounded;

    fn has_git_lfs() -> bool {
        let asked = run_bounded("git-lfs", &["version".into()], None, &[], GIT_QUICK);
        asked.is_some_and(|out| out.status.success())
    }

    fn pointer_to(file: &str, bytes: &[u8]) -> Pointer {
        let sum = Sha256::digest(bytes);
        Pointer {
            id: sum.iter().map(|byte| format!("{byte:02x}")).collect(),
            size: bytes.len() as u64,
            file: file.to_owned(),
        }
    }

    fn place_in(git_dir: &Path, pointer: &Pointer) -> PathBuf {
        let (two, four) = (&pointer.id[..2], &pointer.id[2..4]);
        let objects = git_dir.join("lfs/objects");
        objects.join(two).join(four).join(&pointer.id)
    }

    fn store(git_dir: &Path, pointer: &Pointer, bytes: &[u8]) {
        let at = place_in(git_dir, pointer);
        fs::create_dir_all(at.parent().expect("folder")).expect("folders");
        fs::write(at, bytes).expect("object");
    }

    /// A push from a project to a `file://` remote.
    struct Bench(PushSetup);

    impl Bench {
        fn new() -> Bench {
            Bench(PushSetup::new())
        }

        fn store_of_the_project(&self) -> PathBuf {
            self.0.project().join(".git")
        }

        /// Commit a pointer file to the object `bytes`, which nobody gets.
        fn commit(&self, file: &str, bytes: &[u8]) -> Pointer {
            let pointer = pointer_to(file, bytes);
            let text = format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {}\n",
                pointer.id, pointer.size
            );
            let project = self.0.project();
            fs::write(project.join(file), text).expect("pointer");
            // The host may have a filter for LFS files, which takes a pointer as it is.
            git_ok(&project, &["add", file]);
            git_ok(&project, &["commit", "--quiet", "-m", file]);
            pointer
        }

        fn scratch(&self) -> PathBuf {
            self.0.mirror.with_file_name("lfs-scan-r")
        }

        /// `None` on a host without git-lfs, where the push has to be refused for that.
        fn push(&self, clones: &[PathBuf]) -> Option<TipPushed> {
            let was_there = self.scratch().exists();
            let pushed = self.0.push_with_objects_of(clones, "work", None);
            let is_there = self.scratch().exists();
            assert!(!is_there || (was_there && !has_git_lfs()), "{pushed:?}");
            if has_git_lfs() {
                return Some(pushed);
            }
            let why = self.refusal(pushed);
            assert!(why.contains("git-lfs was not found"), "{why}");
            None
        }

        /// Why no LFS object was sent. The remote did not get the branch.
        fn refusal(&self, pushed: TipPushed) -> String {
            let TipPushed::LfsNotSent { detail } = pushed else {
                panic!("not refused for an LFS object: {pushed:?}");
            };
            assert!(detail.starts_with("nothing was pushed: "), "{detail}");
            assert!(!self.has_the_branch(), "{detail}");
            detail
        }

        fn has_the_branch(&self) -> bool {
            let refs = ["for-each-ref", "--format=%(refname)", RUN_REF];
            !git_says(&self.0.remote(), &refs).is_empty()
        }

        fn sent(&self, pointer: &Pointer) -> Option<Vec<u8>> {
            fs::read(place_in(&self.0.remote(), pointer)).ok()
        }

        fn assert_pushed(&self, pushed: &TipPushed) -> NotScanned {
            let TipPushed::Pushed { not_scanned, .. } = pushed else {
                panic!("not pushed: {pushed:?}");
            };
            assert!(self.has_the_branch());
            *not_scanned
        }
    }

    #[test]
    fn the_objects_of_every_commit_arrive_also_of_a_file_that_was_removed_again() {
        let bench = Bench::new();
        let project = bench.0.project();
        let first = bench.commit("first.bin", b"one\n");
        store(&bench.store_of_the_project(), &first, b"one\n");
        git_ok(&project, &["rm", "--quiet", "first.bin"]);
        let second = bench.commit("second.bin", b"two\n");
        store(&bench.store_of_the_project(), &second, b"two\n");
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert_eq!(bench.sent(&first).as_deref(), Some(&b"one\n"[..]));
        assert_eq!(bench.sent(&second).as_deref(), Some(&b"two\n"[..]));
    }

    #[test]
    fn a_push_that_adds_no_lfs_file_looks_for_no_object_and_makes_no_folder() {
        let bench = Bench::new();
        bench.commit("old.bin", b"in the history of the remote\n");
        git_ok(&bench.0.project(), &["push", "--quiet", "origin", "work"]);
        PushSetup::commit(&bench.0.project(), "ordinary");
        // A scratch folder would be made in place of this one and deleted.
        fs::create_dir(bench.scratch()).expect("folder");
        let pushed = bench.0.push_with_objects_of(&[], "work", None);
        assert_eq!(bench.assert_pushed(&pushed), NotScanned::default());
        assert!(bench.scratch().is_dir());

        fs::remove_dir(bench.scratch()).expect("remove");
        bench.commit("new.bin", b"nobody has it\n");
        git_ok(&bench.0.remote(), &["update-ref", "-d", RUN_REF]);
        if let Some(pushed) = bench.push(&[]) {
            let why = bench.refusal(pushed);
            assert!(why.contains("new.bin") && !why.contains("old.bin"), "{why}");
        }
    }

    /// Ways in which the file in a store is not the object, each with the reason that is given.
    type Spoils = fn(&Path);
    const SPOILED: [(&str, Spoils); 4] = [
        ("it is a link", |at| {
            let owners = at.with_file_name("owners");
            fs::rename(at, &owners).expect("rename");
            symlink(owners, at).expect("link");
        }),
        ("not a regular file", |at| {
            fs::remove_file(at).expect("remove");
            let made = run_bounded("mkfifo", &[at.into()], None, &[], GIT_QUICK);
            assert!(made.is_some_and(|out| out.status.success()));
        }),
        ("has 4 byte(s), and the pointer says 9", |at| {
            fs::write(at, "an i").expect("write");
        }),
        ("has other bytes", |at| {
            fs::write(at, "an imagE\n").expect("write");
        }),
    ];

    #[test]
    fn a_file_that_is_not_the_object_is_not_sent() {
        for (reason, spoil) in SPOILED {
            let bench = Bench::new();
            let clone = bench.0.dir.path().join("clone");
            let image = bench.commit("img.bin", b"an image\n");
            store(&clone.join(".git"), &image, b"an image\n");
            spoil(&place_in(&clone.join(".git"), &image));
            let clones = [clone];
            let Some(pushed) = bench.push(&clones) else {
                continue;
            };
            let why = bench.refusal(pushed);
            assert!(why.contains("img.bin") && why.contains(reason), "{why}");
            assert!(why.contains(&image.id), "{why}");
            assert_eq!(bench.sent(&image), None, "{reason}");

            store(&bench.store_of_the_project(), &image, b"an image\n");
            let pushed = bench.push(&clones).expect("git-lfs is there");
            bench.assert_pushed(&pushed);
            assert_eq!(bench.sent(&image).as_deref(), Some(&b"an image\n"[..]));
        }
    }

    #[test]
    fn a_credential_in_an_object_stops_the_push() {
        let bench = Bench::new();
        // Assembled here so this file holds no token-shaped literal.
        let token = format!("ghp_{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345");
        let text = format!("a dump\ntoken {token}\n");
        let dump = bench.commit("dump.bin", text.as_bytes());
        store(&bench.store_of_the_project(), &dump, text.as_bytes());
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        let TipPushed::SecretFound(found) = pushed else {
            panic!("not stopped: {pushed:?}");
        };
        assert_eq!((found.in_tip, found.in_commits), (0, 1));
        let line = format!("{}:dump.bin:2", &dump.id[..12]);
        assert!(found.rendered.contains(&line), "{}", found.rendered);
        assert!(!found.rendered.contains(&token));
        assert!(!bench.has_the_branch());
        assert_eq!(bench.sent(&dump), None);
    }

    #[test]
    fn an_object_too_large_to_scan_is_sent_and_counted() {
        let bench = Bench::new();
        let large = vec![b'x'; 1024 * 1024 + 1];
        let pointer = bench.commit("large.bin", &large);
        store(&bench.store_of_the_project(), &pointer, &large);
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        let unread = bench.assert_pushed(&pushed);
        assert_eq!((unread.tip.too_large, unread.commits.too_large), (0, 1));
        assert!(bench.sent(&pointer) == Some(large));
    }

    #[test]
    fn what_a_killed_push_left_does_no_harm() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let left = bench.scratch().join(".git");
        fs::create_dir_all(&left).expect("folders");
        fs::write(left.join("config"), "[lfs\n").expect("config");
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(bench.sent(&image).is_some());
    }
}
