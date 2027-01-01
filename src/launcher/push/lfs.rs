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
    first_set, first_set_by, git_mirror, git_mirror_files, git_mirror_only, git_with_env,
    is_hex_sha, os, plausible_url, redact_captured, NotServed, TipPush, GIT_QUICK, LFS_URL_KEY,
    TRANSPORT_ENV,
};
use crate::bounded_output::{BoundedFailure, BoundedOutput};
use crate::envelope::scan::{printable, scan_object, ScanLimits, ScanReport, SkipReason};
use crate::launcher::config_dir::shell_quote;
use crate::launcher::process::try_run_bounded_with_stderr_tail;
use crate::oneoff::lfs::{self, OutOfTime, Pointer};
use crate::state_reader::git_ops::GIT_REPO_ENV;

/// For all objects of a push together, to copy them and to upload them.
const COPY_BUDGET: Duration = Duration::from_secs(600);
const UPLOAD_BUDGET: Duration = Duration::from_secs(600);

/// [`COPY_BUDGET`] and [`UPLOAD_BUDGET`], or what a test set.
#[cfg(not(test))]
fn budgets() -> (Duration, Duration) {
    (COPY_BUDGET, UPLOAD_BUDGET)
}

#[cfg(test)]
fn budgets() -> (Duration, Duration) {
    let all = (COPY_BUDGET, UPLOAD_BUDGET);
    tests::LESS_TIME.get().unwrap_or(all)
}

/// Where a project can name the address of its LFS objects, in the order git-lfs asks for a push.
pub(super) const ADDRESS_KEYS: [&str; 4] = [
    "lfs.pushurl",
    "lfs.url",
    "remote.origin.lfspushurl",
    "remote.origin.lfsurl",
];

/// With literal placeholders: a file name is an agent's, and no command may hold one.
const UPLOAD_BY_HAND: &str =
    "upload each from where it is with `git lfs push --object-id <remote> <id>`";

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
    let address = address(req).map_err(|why| format!("{adds}, and {why}"))?;
    find_git_lfs(temp_dir).map_err(|why| format!("{adds}, and {why}"))?;
    // The scans took their time.
    (req.source)().map_err(NotSent::NotServed)?;

    let scratch = Scratch::new(req.scan_dir)?;
    let (copying, sending) = budgets();
    let end = Instant::now() + copying;
    let copied = match lfs::copy(req.lfs_sources, &pointers, &scratch.git_dir(), end) {
        Ok(copied) => copied,
        Err(OutOfTime) => {
            let seconds = copying.as_secs();
            let why = format!(
                "{adds}, and copying the objects did not end within {seconds} seconds; push again \
                 when the host has less to do, or {UPLOAD_BY_HAND}, then push again"
            );
            return Err(why.into());
        }
    };
    let report = scan(&scratch, &pointers, &copied)?;
    if !report.is_clean() {
        return Ok(report);
    }
    scratch.add_commit(req.dest, &pointers, temp_dir)?;
    scratch.configure(remote.destination(), address)?;
    upload(&scratch, req.dest, &pointers, &copied, sending)?;
    Ok(report)
}

/// The recorded address. `None` leaves it to git-lfs, which derives one from the push URL. An
/// address that the project names and nobody recorded is an error: an agent may have written it.
fn address(req: &TipPush<'_>) -> Result<Option<String>, String> {
    let args = ["config", "--local", "--default", "", "--get", LFS_URL_KEY];
    let recorded = git_mirror(req.mirror, &args, GIT_QUICK);
    if !recorded.success {
        let why = recorded.last_error;
        return Err(format!(
            "{LFS_URL_KEY} of the push mirror cannot be read: {why}"
        ));
    }
    let command = format!(
        "git --git-dir {} config {LFS_URL_KEY} <address>",
        shell_quote(req.mirror.as_os_str())
    );
    let way_out = format!("record the address for LFS objects with `{command}`, then push again");
    if !recorded.stdout.is_empty() {
        let usable = plausible_url(&recorded.stdout).then_some(recorded.stdout);
        let unusable = || format!("the recorded address is not usable; {way_out}");
        return usable.map(Some).ok_or_else(unusable);
    }
    let Named { key, value, place } = match named_address(req.mirror, req.project, req.scan_base) {
        Ok(None) => return Ok(None),
        Ok(Some(named)) => named,
        Err(why) => return Err(format!("could not {why}; fix that, or {way_out}")),
    };
    let fault = match plausible_url(&value) {
        true => "which is not recorded for a push",
        false => "which is not usable",
    };
    Err(format!(
        "{key} in {place} names the address {}, {fault}; {way_out}. An entry in the project's git \
         config that is not yours should be removed first",
        shown(&value)
    ))
}

#[derive(Debug, PartialEq, Eq)]
struct Named {
    key: &'static str,
    value: String,
    place: &'static str,
}

/// An LFS address in the config of `project`, else in the `.lfsconfig` of the commit `start`.
fn named_address(
    mirror: &Path,
    project: &Path,
    start: Option<&str>,
) -> Result<Option<Named>, String> {
    let named = |(key, value), place| Named { key, value, place };
    if let Some(set) = first_set(project, &ADDRESS_KEYS)? {
        return Ok(Some(named(set, "your git config, project or global")));
    }
    let Some(start) = start else {
        return Ok(None);
    };
    let place = "`.lfsconfig` of the commit the run started from";
    if !is_hex_sha(start) {
        return Err(format!("read {place}: that is not a commit id"));
    }
    let ask = |args: &[&str]| {
        let mut all: Vec<OsString> = vec!["--git-dir".into(), mirror.into()];
        all.extend(os(args));
        git_mirror_only(all, GIT_QUICK)
    };
    let listed = ask(&["ls-tree", start, "--", ".lfsconfig"]);
    if !listed.success {
        return Err(format!("read {place}: {}", listed.last_error));
    }
    if listed.stdout.is_empty() {
        return Ok(None);
    }
    let blob = format!("{start}:.lfsconfig");
    let of_blob = ["config", "--no-includes", "--blob", &blob];
    let set = first_set_by(&ADDRESS_KEYS, place, |args| {
        ask(&[&of_blob[..], args].concat())
    })?;
    Ok(set.map(|set| named(set, place)))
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
        Ok((out, lines)) => Err(format!("`git-lfs version` failed: {}", fault(&out, &lines))),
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

/// What git-lfs gives as the reason: its last line, unless the note about its log follows.
fn reason(lines: &[String]) -> Option<&str> {
    let logged = lines.iter().position(|l| l.starts_with("Errors logged to"));
    let before = logged.and_then(|at| lines[..at].last());
    before.or(lines.last()).map(String::as_str)
}

fn fault(out: &BoundedOutput, lines: &[String]) -> String {
    reason(lines).map_or_else(|| out.status.to_string(), shown)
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
) -> Result<(BoundedOutput, Vec<String>), BoundedFailure> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let env = [&TRANSPORT_ENV[..], &[("LC_ALL", "C")], more_env()].concat();
    try_run_bounded_with_stderr_tail("git-lfs", &args, Some(cwd), GIT_REPO_ENV, &env, budget)
}

/// More variables for what reads the configuration of the host, which a test sets.
#[cfg(not(test))]
fn more_env() -> &'static [(&'static str, &'static str)] {
    &[]
}

#[cfg(test)]
fn more_env() -> &'static [(&'static str, &'static str)] {
    tests::MORE_ENV.get()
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

    fn configure(&self, destination: &str, address: Option<String>) -> Result<(), String> {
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
        if let Some(address) = address {
            self.set("lfs.pushurl", address.into())?;
        }
        // A rule of the host for exactly the destination still wins.
        let env = [&[("LC_ALL", "C")], more_env()].concat();
        for ask in [&["get-url"][..], &["get-url", "--push"]] {
            let mut args: Vec<OsString> = vec!["-C".into(), self.0.clone().into()];
            args.extend(os(&[&["remote"], ask, &[REMOTE_NAME]].concat()));
            let used = git_with_env(args, GIT_QUICK, &env);
            if !used.success {
                return Err(format!("git remote failed: {}", used.last_error));
            }
            if used.stdout != destination {
                return Err(
                    "an `insteadOf` or `pushInsteadOf` rule in your git configuration leads on \
                     from the address of the remote, so its LFS objects would go elsewhere; have \
                     one rule name the final address, then push again"
                        .to_owned(),
                );
            }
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
    budget: Duration,
) -> Result<(), String> {
    let all = || files_of(pointers.iter());
    let (out, lines) = match git_lfs(&["push", REMOTE_NAME, reference], &scratch.0, budget) {
        Ok((out, _)) if out.status.success() => return Ok(()),
        Ok(ended) => ended,
        Err(BoundedFailure::TimedOut) => {
            return Err(format!(
                "sending the LFS object(s) of {} did not end within {} seconds; what arrived \
                 stays on the remote, so push again to go on",
                all(),
                budget.as_secs()
            ));
        }
        Err(failure) => {
            let why = said_by(failure);
            return Err(format!(
                "git-lfs could not send the object(s) of {}: {why}; push again",
                all()
            ));
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    // An object that the remote wants and that is not in the scratch repository: git-lfs lists it
    // on stdout, an older version (3.4.1) names it on stderr.
    let listed = stdout.lines().filter(|l| l.contains("(missing)"));
    let named = lines.iter().map(String::as_str);
    let named = named.filter(|l| l.contains("Unable to find source for object"));
    let wanted: Vec<&str> = listed.chain(named).collect();
    let missing: Vec<String> = pointers
        .iter()
        .zip(copied)
        .filter(|(pointer, _)| wanted.iter().any(|line| line.contains(&pointer.id)))
        .map(|(pointer, copied)| {
            let why = copied.as_ref().err().map_or("it is gone", String::as_str);
            format!("{} ({}): {}", pointer.file, pointer.id, shown(why))
        })
        .collect();
    if !missing.is_empty() {
        let more = match missing.len().saturating_sub(NAMED) {
            0 => String::new(),
            more => format!("; and {more} more"),
        };
        let named = missing[..missing.len().min(NAMED)].join("; ");
        return Err(format!(
            "the remote lacks LFS object(s) that cannot be sent: {named}{more}. Get each into the \
             project with `git lfs fetch` there, or {UPLOAD_BY_HAND}, then push again"
        ));
    }
    let is_named = |pointer: &&Pointer| lines.iter().any(|line| line.contains(&pointer.id));
    let refused: Vec<&Pointer> = pointers.iter().filter(is_named).collect();
    let files = match refused.is_empty() {
        true => all(),
        false => files_of(refused.into_iter()),
    };
    Err(format!(
        "the LFS object(s) of {files} were not sent: {}; solve that, then push again",
        fault(&out, &lines)
    ))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{BufRead, BufReader, Read};
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use sha2::{Digest, Sha256};

    use super::super::tests::{git_ok, git_says, PushSetup, RUN_REF};
    use super::super::{pinned_push_url, prepare_mirror, NotScanned, TipPushed};
    use super::*;
    use crate::launcher::process::run_bounded;

    thread_local! {
        /// Stands in for `COPY_BUDGET` and `UPLOAD_BUDGET`.
        pub(super) static LESS_TIME: Cell<Option<(Duration, Duration)>> = const { Cell::new(None) };
        /// More variables for git-lfs, and for git when it is asked which rules of the host apply.
        pub(super) static MORE_ENV: Cell<&'static [(&'static str, &'static str)]> =
            const { Cell::new(&[]) };
    }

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

    /// A server on `127.0.0.1` that notes every connection and answers each request with what
    /// `answers` says about its path and body: a status and a text.
    struct Server {
        at: std::net::SocketAddr,
        seen: Arc<Seen>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    #[derive(Default)]
    struct Seen {
        connections: AtomicUsize,
        /// Connections that were never answered and that the other side closed.
        given_up: AtomicUsize,
        uploads: Mutex<Vec<(String, Vec<u8>)>>,
        ends: AtomicBool,
    }

    type Answers = Box<dyn Fn(&str, &[u8]) -> Option<(u16, String)> + Send>;

    impl Server {
        /// `None` from `answers` is no answer at all.
        fn new(answers: impl Fn(&str, &[u8]) -> Option<(u16, String)> + Send + 'static) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let at = listener.local_addr().expect("address");
            let seen = Arc::new(Seen::default());
            let (note, answers) = (Arc::clone(&seen), Box::new(answers) as Answers);
            let thread = std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if note.ends.load(Ordering::SeqCst) {
                        return;
                    }
                    note.connections.fetch_add(1, Ordering::SeqCst);
                    // An error is one of the other side, which its own exit says.
                    let _ = stream.and_then(|stream| serve(&stream, &note, &answers));
                }
            });
            Server {
                at,
                seen,
                thread: Some(thread),
            }
        }

        /// One that nobody should ask.
        fn unasked() -> Server {
            Server::new(|_, _| Some((404, "{}".to_owned())))
        }

        fn url(&self) -> String {
            format!("http://{}/lfs", self.at)
        }

        fn connections(&self) -> usize {
            self.seen.connections.load(Ordering::SeqCst)
        }

        fn uploads(&self) -> Vec<(String, Vec<u8>)> {
            self.seen.uploads.lock().expect("uploads").clone()
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.seen.ends.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.at);
            if let Some(thread) = self.thread.take() {
                let ended = thread.join();
                assert!(ended.is_ok() || std::thread::panicking());
            }
        }
    }

    /// Answer the one request of a connection.
    fn serve(mut stream: &TcpStream, seen: &Seen, answers: &Answers) -> io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let mut words = first.split(' ');
        let method = words.next().unwrap_or_default().to_owned();
        let path = words.next().unwrap_or_default().to_owned();
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').unwrap_or_default();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let answer = answers(&path, &body);
        if method == "PUT" {
            seen.uploads.lock().expect("uploads").push((path, body));
        }
        let Some((status, text)) = answer else {
            if matches!(reader.read(&mut [0]), Ok(0)) {
                seen.given_up.fetch_add(1, Ordering::SeqCst);
            }
            return Ok(());
        };
        let length = text.len();
        write!(
            stream,
            "HTTP/1.1 {status} x\r\nContent-Type: application/vnd.git-lfs+json\r\n\
             Content-Length: {length}\r\nConnection: close\r\n\r\n{text}"
        )
    }

    /// Run git-lfs in `dir` as its owner does, with the settings of that repository.
    fn plain_git_lfs(dir: &Path, args: &[&str]) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let env = [("GIT_TERMINAL_PROMPT", "0")];
        run_bounded("git-lfs", &args, Some(dir), &env, Duration::from_secs(60)).expect("ends");
    }

    impl Bench {
        /// A clone of the project with its branch and its LFS object `pointer`.
        fn clone_with(&self, pointer: &Pointer, bytes: &[u8]) -> PathBuf {
            let (root, project) = (self.0.dir.path(), self.0.project());
            let from = project.to_str().expect("path");
            git_ok(root, &["clone", "--quiet", from, "clone"]);
            let clone = root.join("clone");
            store(&clone.join(".git"), pointer, bytes);
            clone
        }

        /// Make the push mirror anew, as at a first launch.
        fn make_the_mirror_again(&self) {
            fs::remove_dir_all(&self.0.mirror).expect("remove");
            let root = self.0.dir.path().join("driver");
            prepare_mirror(&root, &self.0.project()).expect("mirror");
        }

        fn recorded(&self) -> String {
            let args = ["config", "--default", "", "--get", LFS_URL_KEY];
            git_says(&self.0.mirror, &args)
        }

        /// Set `key` in a committed `.lfsconfig`, and have the run start from that commit.
        fn start_with_lfsconfig(&mut self, key: &str, value: &str) {
            let project = self.0.project();
            git_ok(&project, &["config", "--file", ".lfsconfig", key, value]);
            git_ok(&project, &["add", ".lfsconfig"]);
            git_ok(&project, &["commit", "--quiet", "-m", key]);
            self.0.start = git_says(&project, &["rev-parse", "HEAD"]);
        }

        /// Another bare repository, for LFS objects only, and its URL.
        fn place_for_objects(&self) -> (PathBuf, String) {
            git_ok(self.0.dir.path(), &["init", "--bare", "--quiet", "lfs.git"]);
            let at = self.0.dir.path().join("lfs.git");
            let url = format!("file://{}", at.display());
            (at, url)
        }
    }

    #[test]
    fn an_lfsconfig_that_the_run_committed_is_not_followed() {
        let bench = Bench::new();
        let project = bench.0.project();
        let server = Server::unasked();
        for key in ["lfs.url", "lfs.pushurl", "remote.origin.lfsurl"] {
            let args = ["config", "--file", ".lfsconfig", key, &server.url()];
            git_ok(&project, &args);
        }
        git_ok(&project, &["add", ".lfsconfig"]);
        let image = bench.commit("img.bin", b"an image\n");
        let clone = bench.clone_with(&image, b"an image\n");
        let Some(pushed) = bench.push(std::slice::from_ref(&clone)) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(bench.sent(&image).is_some());
        assert_eq!(server.connections(), 0);
        plain_git_lfs(&clone, &["push", "--object-id", "origin", &image.id]);
        assert!(server.connections() > 0, "the control");
    }

    #[test]
    fn settings_of_the_clone_neither_choose_the_address_nor_start_a_program() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        let clone = bench.clone_with(&image, b"an image\n");
        let server = Server::unasked();
        let marker = bench.0.dir.path().join("marker");
        let program = bench.0.dir.path().join("x.sh");
        fs::write(&program, format!("touch '{}'\n", marker.display())).expect("program");
        let origin = format!("file://{}", bench.0.remote().display());
        let rule = format!("url.{}.insteadOf", server.url());
        let url = server.url();
        git_ok(&clone, &["remote", "set-url", "origin", &origin]);
        for (key, value) in [
            ("lfs.url", url.as_str()),
            ("lfs.pushurl", &url),
            ("remote.origin.lfsurl", &url),
            ("remote.gsdmm.lfsurl", &url),
            (&rule, &origin),
            ("lfs.standalonetransferagent", "x"),
            ("lfs.customtransfer.x.path", "sh"),
            ("lfs.customtransfer.x.args", program.to_str().expect("path")),
        ] {
            git_ok(&clone, &["config", key, value]);
        }
        let Some(pushed) = bench.push(std::slice::from_ref(&clone)) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(bench.sent(&image).is_some());
        assert_eq!(server.connections(), 0);
        assert!(!marker.exists());

        plain_git_lfs(&clone, &["push", "--object-id", "origin", &image.id]);
        assert!(marker.exists(), "the control");
        git_ok(
            &clone,
            &["config", "--unset", "lfs.standalonetransferagent"],
        );
        plain_git_lfs(&clone, &["push", "--object-id", "origin", &image.id]);
        assert!(server.connections() > 0, "the control");
    }

    #[test]
    fn the_address_that_the_project_names_is_recorded_with_the_push_url() {
        let keys = [
            "lfs.pushurl",
            "lfs.url",
            "remote.origin.lfspushurl",
            "remote.origin.lfsurl",
        ];
        for (n, key) in keys.iter().enumerate() {
            let bench = Bench::new();
            bench.make_the_mirror_again();
            assert_eq!(bench.recorded(), "");
            // Those after it in the order count less.
            for (m, key) in keys.iter().enumerate().skip(n) {
                let url = format!("https://example.invalid/{m}");
                git_ok(&bench.0.project(), &["config", key, &url]);
            }
            bench.make_the_mirror_again();
            let url = format!("https://example.invalid/{n}");
            assert_eq!(bench.recorded(), url, "{key}");
        }
        // No later one in place of an unusable one.
        let bench = Bench::new();
        git_ok(
            &bench.0.project(),
            &["config", "lfs.pushurl", "ext::sh -c id"],
        );
        let usable = ["config", "lfs.url", "https://example.invalid/"];
        git_ok(&bench.0.project(), &usable);
        bench.make_the_mirror_again();
        assert_eq!(bench.recorded(), "");
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let pushed = bench.0.push_with_objects_of(&[], "work", None);
        let why = bench.refusal(pushed);
        assert!(
            why.contains("lfs.pushurl") && why.contains("not usable"),
            "{why}"
        );
    }

    #[test]
    fn objects_go_to_the_recorded_address_also_after_the_project_names_another() {
        let bench = Bench::new();
        let (place, url) = bench.place_for_objects();
        let project = bench.0.project();
        git_ok(&project, &["config", "lfs.url", &url]);
        bench.make_the_mirror_again();
        let server = Server::unasked();
        git_ok(&project, &["config", "lfs.url", &server.url()]);
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(place_in(&place, &image).is_file());
        assert_eq!(bench.sent(&image), None);
        assert_eq!(server.connections(), 0);
    }

    /// The push is refused, and goes after the command of the refusal, which records `url`.
    fn assert_goes_once_recorded(bench: &Bench, image: &Pointer, key: &str, place: &str) {
        let pushed = bench.0.push_with_objects_of(&[], "work", None);
        let why = bench.refusal(pushed);
        for part in ["img.bin", key, place, "<address>"] {
            assert!(why.contains(part), "{part}: {why}");
        }
        assert!(!why.contains("user:pw") && !why.contains('\u{1b}'), "{why}");
        let (objects, url) = bench.place_for_objects();
        let command = why
            .split('`')
            .find(|part| part.starts_with("git --git-dir"));
        let command = command.expect("a command").replace("<address>", &url);
        let ran = run_bounded("sh", &["-c".into(), command.into()], None, &[], GIT_QUICK);
        assert!(ran.is_some_and(|out| out.status.success()));
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(place_in(&objects, image).is_file());
    }

    #[test]
    fn an_address_that_the_project_names_and_nobody_recorded_refuses_the_push() {
        let bench = Bench::new();
        let server = Server::unasked();
        let url = server.url().replace("http://", "http://user:pw@");
        git_ok(&bench.0.project(), &["config", "lfs.url", &url]);
        PushSetup::commit(&bench.0.project(), "ordinary");
        let pushed = bench.0.push_with_objects_of(&[], "work", None);
        bench.assert_pushed(&pushed);
        let delete = ["update-ref", "-d", RUN_REF];
        git_ok(&bench.0.remote(), &delete);

        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        assert_goes_once_recorded(
            &bench,
            &image,
            "lfs.url",
            "your git config, project or global",
        );
        assert_eq!(server.connections(), 0);
    }

    #[test]
    fn an_address_in_the_lfsconfig_of_the_start_refuses_the_push() {
        let mut bench = Bench::new();
        let project = bench.0.project();
        let server = Server::unasked();
        // What an included file says does not count, and it is not read.
        let included = project.join(".git/included");
        fs::write(&included, "[lfs\n").expect("file");
        bench.start_with_lfsconfig("include.path", included.to_str().expect("path"));
        let from = ["fetch", "--quiet", project.to_str().expect("path"), "work"];
        git_ok(&bench.0.mirror, &from);
        let named = named_address(&bench.0.mirror, &project, Some(&bench.0.start));
        assert_eq!(named, Ok(None));

        bench.start_with_lfsconfig("lfs.url", &format!("{}\u{1b}[31m", server.url()));
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let place = "`.lfsconfig` of the commit the run started from";
        assert_goes_once_recorded(&bench, &image, "lfs.url", place);
        assert_eq!(server.connections(), 0);
    }

    #[test]
    fn settings_that_cannot_be_read_are_an_error() {
        let bench = Bench::new();
        let project = bench.0.project();
        let mirror = &bench.0.mirror;
        assert_eq!(named_address(mirror, &project, None), Ok(None));
        for base in ["0".repeat(40), "HEAD".to_owned()] {
            let why = named_address(mirror, &project, Some(&base)).expect_err("not there");
            assert!(why.contains(".lfsconfig"), "{why}");
        }
        fs::write(project.join(".git/config"), "[core\n").expect("config");
        let why = named_address(mirror, &project, None).expect_err("broken");
        assert!(why.contains("lfs.pushurl of the project"), "{why}");
        assert!(first_set(&project, &ADDRESS_KEYS).is_err());
    }

    #[test]
    fn a_rule_of_the_host_does_not_lead_on_from_the_destination() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let config = bench.0.dir.path().join("host.config");
        // It lives as long as the thread, so the test leaks it.
        let path: &'static str = config.to_str().expect("path").to_owned().leak();
        let push_with = |rule: &str, from: &str| {
            let text = format!("[url \"file:///elsewhere\"]\n\t{rule} = {from}\n");
            fs::write(&config, text).expect("config");
            MORE_ENV.set(vec![("GIT_CONFIG_GLOBAL", path)].leak());
            let pushed = bench.push(&[]);
            MORE_ENV.set(&[]);
            pushed
        };
        let destination = pinned_push_url(&bench.0.mirror).expect("pinned");
        let folder = bench.0.dir.path().display().to_string();
        let (prefix, _) = destination.split_at(destination.find(&folder).expect("there"));
        for rule in ["pushInsteadOf", "insteadOf"] {
            let Some(pushed) = push_with(rule, &destination) else {
                return;
            };
            let why = bench.refusal(pushed);
            assert!(why.contains("rule in your git configuration"), "{why}");
            assert_eq!(bench.sent(&image), None);
        }
        for rule in ["pushInsteadOf", "insteadOf"] {
            let pushed = push_with(rule, &format!("{prefix}{folder}/")).expect("git-lfs is there");
            bench.assert_pushed(&pushed);
            assert!(bench.sent(&image).is_some());
            git_ok(&bench.0.remote(), &["update-ref", "-d", RUN_REF]);
            fs::remove_dir_all(bench.0.remote().join("lfs")).expect("remove");
        }
    }

    /// The answer of a server to the question what to do with the objects of `body`: `says` has
    /// it for each id.
    fn batch(body: &[u8], says: impl Fn(&str) -> serde_json::Value) -> Option<(u16, String)> {
        let asked: serde_json::Value = serde_json::from_slice(body).expect("a question");
        let objects = asked["objects"].as_array().expect("objects").iter();
        let objects: Vec<_> = objects
            .map(|object| {
                let id = object["oid"].as_str().expect("an id");
                let mut answer = says(id);
                answer["oid"] = object["oid"].clone();
                answer["size"] = object["size"].clone();
                answer
            })
            .collect();
        let answer = serde_json::json!({"transfer": "basic", "objects": objects});
        Some((200, answer.to_string()))
    }

    /// The server wants every object, and takes each at a path that ends with its id.
    fn takes_all(at: &str, path: &str, body: &[u8]) -> Option<(u16, String)> {
        if !path.ends_with("/batch") {
            return Some((200, "{}".to_owned()));
        }
        batch(body, |id| {
            let to = format!("{at}/{id}");
            serde_json::json!({"actions": {"upload": {"href": to}}})
        })
    }

    impl Bench {
        /// Record the address of `server`.
        fn records(&self, server: &Server) {
            git_ok(&self.0.mirror, &["config", LFS_URL_KEY, &server.url()]);
        }

        /// Why the push was refused. `None` without git-lfs, where the reason is another.
        fn refused(&self) -> Option<String> {
            self.push(&[]).map(|pushed| self.refusal(pushed))
        }
    }

    #[test]
    fn the_branch_moves_only_after_the_server_has_the_object() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let remote = bench.0.remote();
        let early = Arc::new(AtomicBool::new(false));
        let note = Arc::clone(&early);
        let at = Arc::new(Mutex::new(String::new()));
        let own = Arc::clone(&at);
        let server = Server::new(move |path, body| {
            let refs = git_says(&remote, &["for-each-ref", RUN_REF]);
            note.fetch_or(!refs.is_empty(), Ordering::SeqCst);
            takes_all(&own.lock().expect("address"), path, body)
        });
        *at.lock().expect("address") = server.url();
        bench.records(&server);
        let Some(pushed) = bench.push(&[]) else {
            return;
        };
        bench.assert_pushed(&pushed);
        assert!(!early.load(Ordering::SeqCst));
        let path = format!("/lfs/{}", image.id);
        assert_eq!(server.uploads(), [(path, b"an image\n".to_vec())]);
        assert_eq!(bench.sent(&image), None, "the remote itself got none");
    }

    #[test]
    fn an_object_that_nobody_here_has_is_needed_only_when_the_server_lacks_it() {
        for has_it in [true, false] {
            let bench = Bench::new();
            let image = bench.commit("img.bin", b"an image\n");
            let server = Server::new(move |path, body| match has_it {
                true => batch(body, |_| serde_json::json!({})),
                false => takes_all("http://127.0.0.1:9", path, body),
            });
            bench.records(&server);
            let clone = bench.0.dir.path().join("clone");
            fs::create_dir_all(clone.join(".git")).expect("folders");
            let Some(pushed) = bench.push(&[clone]) else {
                continue;
            };
            assert!(server.uploads().is_empty());
            if has_it {
                bench.assert_pushed(&pushed);
                continue;
            }
            let why = bench.refusal(pushed);
            for part in [
                format!("img.bin ({})", image.id).as_str(),
                "neither the run's clone nor the project has it",
                "`git lfs fetch`",
                "`git lfs push --object-id <remote> <id>`",
                "then push again",
            ] {
                assert!(why.contains(part), "{part}: {why}");
            }
        }
    }

    #[test]
    fn a_refusal_of_the_server_is_told_in_its_words() {
        // Assembled here so this file holds no token-shaped literal.
        let token = format!("ghp_{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345");
        for status in [403, 500] {
            let bench = Bench::new();
            let image = bench.commit("img.bin", b"an image\n");
            store(&bench.store_of_the_project(), &image, b"an image\n");
            let text = format!("no room \u{1b}[31m for {token}");
            let answer = serde_json::json!({ "message": text }).to_string();
            let server = Server::new(move |_, _| Some((status, answer.clone())));
            bench.records(&server);
            let Some(why) = bench.refused() else {
                continue;
            };
            for part in ["img.bin", "no room ?[31m for [REDACTED", "then push again"] {
                assert!(why.contains(part), "{status}: {part}: {why}");
            }
            for part in [token.as_str(), "\u{1b}", "lfs logs last", "Errors logged"] {
                assert!(!why.contains(part), "{status}: {part}: {why}");
            }
        }
    }

    #[test]
    fn only_the_object_that_the_server_refuses_is_named() {
        let bench = Bench::new();
        for (file, bytes) in [("good.bin", b"good\n"), ("evil.bin", b"evil\n")] {
            let pointer = bench.commit(file, bytes);
            store(&bench.store_of_the_project(), &pointer, bytes);
        }
        let refused = pointer_to("evil.bin", b"evil\n").id;
        let server = Server::new(move |path, body| match path.ends_with("/batch") {
            false => Some((200, "{}".to_owned())),
            true => batch(body, |id| match id == refused {
                false => serde_json::json!({}),
                true => serde_json::json!({"error": {"code": 422, "message": "not this one"}}),
            }),
        });
        bench.records(&server);
        let Some(why) = bench.refused() else {
            return;
        };
        assert!(
            why.contains("evil.bin") && why.contains("not this one"),
            "{why}"
        );
        assert!(!why.contains("good.bin"), "{why}");
    }

    #[test]
    fn a_server_that_never_answers_is_left_when_the_time_is_over() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let server = Server::new(|_, _| None);
        bench.records(&server);
        LESS_TIME.set(Some((COPY_BUDGET, Duration::from_secs(2))));
        let why = bench.refused();
        LESS_TIME.set(None);
        let Some(why) = why else {
            return;
        };
        for part in ["img.bin", "within 2 seconds", "push again to go on"] {
            assert!(why.contains(part), "{part}: {why}");
        }
        // git-lfs held the connection, so it is gone as well.
        let end = Instant::now() + Duration::from_secs(20);
        while server.seen.given_up.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < end, "git-lfs still runs");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_server_that_wants_a_login_is_not_waited_for() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        let server = Server::new(|_, _| Some((401, "{}".to_owned())));
        bench.records(&server);
        // A host may have a program that asks its owner.
        MORE_ENV.set(&[
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_ASKPASS", ""),
            ("SSH_ASKPASS", ""),
        ]);
        let began = Instant::now();
        let why = bench.refused();
        MORE_ENV.set(&[]);
        assert!(began.elapsed() < UPLOAD_BUDGET / 2);
        let Some(why) = why else {
            return;
        };
        assert!(
            why.contains("img.bin") && why.contains("credentials"),
            "{why}"
        );
    }

    #[test]
    fn a_copy_that_takes_too_long_refuses_the_push() {
        let bench = Bench::new();
        let image = bench.commit("img.bin", b"an image\n");
        store(&bench.store_of_the_project(), &image, b"an image\n");
        LESS_TIME.set(Some((Duration::ZERO, UPLOAD_BUDGET)));
        let why = bench.refused();
        LESS_TIME.set(None);
        let Some(why) = why else {
            return;
        };
        for part in ["img.bin", "copying", "within 0 seconds"] {
            assert!(why.contains(part), "{part}: {why}");
        }
    }

    #[test]
    fn the_reason_is_what_stands_before_the_hint_about_the_log() {
        let lines = |text: &str| -> Vec<String> { text.lines().map(str::to_owned).collect() };
        let logged = "first\nno room\nErrors logged to '/x.log'.\nUse `git lfs logs last`";
        assert_eq!(reason(&lines(logged)), Some("no room"));
        assert_eq!(reason(&lines("first\nlast")), Some("last"));
        assert_eq!(
            reason(&lines("Errors logged to '/x.log'.\nend")),
            Some("end")
        );
        assert_eq!(reason(&[]), None);
    }
}
