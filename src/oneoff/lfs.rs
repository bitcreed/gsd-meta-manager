//! LFS objects of landed commits, copied into the project (no fetch brings them), the copies a push
//! sends, and the LFS files of a resumed run's new clone. An agent wrote the clones of runs:
//! git-lfs never starts there, and each object is a regular file reached without a link, checked
//! for size and sha256. In the project nothing is replaced, and nothing is written behind a link.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rustix::fs::{
    fsync, linkat, mkdirat, open, openat, renameat, renameat_with, unlinkat, AtFlags, Dir, Mode,
    OFlags, RenameFlags,
};
use rustix::io::Errno;
use sha2::{Digest, Sha256};

use crate::launcher::push;

use super::cancel::StopKind;
use super::hooks::own_project;
use super::land::{diff_args, DIFF_BUDGET};
use super::merge::clean_text;
use super::removal::{may_ask_git, status_names_with_entries, step};
use super::resolve::CLONE_BUDGET;
use super::unshown::{holds_lfs_content, is_absent, object_of, MAX_POINTER};

/// How long the objects of one landing or one resume may take, together: as long as a clone of the
/// project.
const BUDGET: Duration = CLONE_BUDGET;

/// Asked again and again while objects are read and copied.
#[derive(Clone, Copy)]
struct Limits<'a> {
    /// How the user wants the landing or the run to end.
    stop: &'a dyn Fn() -> Option<StopKind>,
    end: Instant,
}

impl Limits<'_> {
    fn ask(&self) -> Result<(), Not> {
        match (self.stop)() {
            Some(kind) => Err(Not::Stopped(kind)),
            None if Instant::now() >= self.end => Err(Not::InTime),
            None => Ok(()),
        }
    }
}

/// How many objects a message names.
const NAMED: usize = 3;

/// How many the reason of a failed landing names, which has less room.
const NAMED_MISSING: usize = 2;

/// The folders to the LFS objects, below a git directory.
const OBJECTS: [&str; 2] = ["lfs", "objects"];

/// An LFS object that a landed or pushed commit or a file of a clone names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pointer {
    /// Its sha256, as 64 hexadecimal digits.
    pub(crate) id: String,
    pub(crate) size: u64,
    /// A file it is the content of.
    pub(crate) file: String,
}

impl Pointer {
    pub(crate) const MAX_BYTES: u64 = MAX_POINTER;

    /// What the blob `bytes` of `file` says, when it is a pointer with a size.
    pub(crate) fn read(bytes: &[u8], file: &str) -> Option<Pointer> {
        if bytes.len() as u64 > MAX_POINTER {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let place = object_of(text)?;
        let size = text.lines().find_map(|line| line.strip_prefix("size "))?;
        let is_decimal = size.bytes().all(|b| b.is_ascii_digit());
        Some(Pointer {
            id: place.rsplit('/').next()?.to_owned(),
            size: size.parse().ok().filter(|_| is_decimal)?,
            file: file.to_owned(),
        })
    }

    /// The two folders below `lfs/objects` it lies in.
    fn folders(&self) -> [&str; 2] {
        [&self.id[..2], &self.id[2..4]]
    }

    fn place_in(&self, objects: &Path) -> PathBuf {
        let [two, four] = self.folders();
        objects.join(two).join(four).join(&self.id)
    }
}

/// A git directory that may have LFS objects: `names` below `root`, none of them a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    root: PathBuf,
    names: &'static [&'static str],
}

impl Source {
    pub(crate) fn of_clone(clone: &Path) -> Source {
        Source {
            root: clone.to_owned(),
            names: &[".git"],
        }
    }

    pub(crate) fn of_git_dir(git_dir: &Path) -> Source {
        Source {
            root: git_dir.to_owned(),
            names: &[],
        }
    }

    /// The file that is at the place of the object, with its size.
    fn object(&self, pointer: &Pointer) -> Result<Option<(File, u64)>, String> {
        let [two, four] = pointer.folders();
        let names = [self.names, &[OBJECTS[0], OBJECTS[1], two, four]].concat();
        match folder(&self.root, &names, Absent::Tell)? {
            Some(at) => regular_file(&at, &pointer.id)
                .map_err(|why| format!("in {}: {why}", self.root.display())),
            None => Ok(None),
        }
    }
}

/// Why an object was not put where it is needed.
#[derive(Debug)]
enum Not {
    Put(String),
    Stopped(StopKind),
    InTime,
}

impl From<String> for Not {
    fn from(why: String) -> Not {
        Not::Put(why)
    }
}

/// All commits count: a clone goes only once the project has its objects. Failed ones are lines to
/// say, no reason not to land; the error is the user's stop. Without objects in the clones no git
/// is started.
pub(super) fn carry(
    project: &Path,
    sources: &[PathBuf],
    tip: &str,
    new: &str,
    stop: &dyn Fn() -> Option<StopKind>,
) -> Result<Vec<String>, StopKind> {
    let sources: Vec<&PathBuf> = sources.iter().filter(|clone| may_have(clone)).collect();
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let not_looked_at = |why: String| {
        let why = clean_text(&why, 300);
        vec![format!(
            "the landed commits' LFS objects were not looked at: {why}"
        )]
    };
    let pointers = match pointers_of_commits(project, tip, new) {
        Ok(pointers) if pointers.is_empty() => return Ok(Vec::new()),
        Ok(pointers) => pointers,
        Err(why) => return Ok(not_looked_at(why)),
    };
    match storage(project) {
        Ok(None) => {}
        Ok(Some(_)) => {
            let why = "lfs.storage is set, so the project keeps its objects elsewhere, and \
                       nothing is written there";
            return Ok(not_looked_at(why.to_owned()));
        }
        Err(why) => return Ok(not_looked_at(why)),
    }
    let common = match own_project(project) {
        Ok(own) => own.common_dir,
        Err(why) => return Ok(not_looked_at(why)),
    };
    let limits = Limits {
        stop,
        end: Instant::now() + budget(),
    };
    let mut not_put = Vec::new();
    let mut late = None;
    for (n, pointer) in pointers.iter().enumerate() {
        match bring(project, &common, &sources, pointer, limits) {
            Ok(()) => {}
            Err(Not::Put(why)) => not_put.push((pointer, why)),
            Err(Not::Stopped(kind)) => return Err(kind),
            Err(Not::InTime) => {
                late = Some(pointers.len() - n);
                break;
            }
        }
    }
    let mut lines = lines_of(&not_put, "the project");
    lines.extend(late.map(|left| too_late(left, "LFS object(s) of the landed commits")));
    Ok(lines)
}

fn too_late(left: usize, what: &str) -> String {
    let minutes = BUDGET.as_secs() / 60;
    format!("{left} {what} were not looked at: the time for them, {minutes} minutes, was over")
}

/// [`BUDGET`], or what a test set.
#[cfg(not(test))]
fn budget() -> Duration {
    BUDGET
}

#[cfg(test)]
fn budget() -> Duration {
    tests::LESS_TIME.get().unwrap_or(BUDGET)
}

/// Where the project keeps its LFS objects when that is not in its git directory.
fn storage(project: &Path) -> Result<Option<String>, String> {
    may_ask_git("config")?;
    // An empty answer is no failure, so a failure is one.
    let args = ["config", "--default", "", "--get", "lfs.storage"];
    let asked = push::git_in(project, &args, push::GIT_QUICK);
    if !asked.success {
        let why = push::redact_urls(&asked.last_error);
        return Err(format!("git config failed: {why}"));
    }
    Ok(Some(asked.stdout).filter(|place| !place.is_empty()))
}

/// Where the project's LFS objects are: in its git directory, unless its owner set another place.
fn objects_of(project: &Path) -> Result<PathBuf, String> {
    // What is set is relative to the git directory, unless it is a whole path.
    let place = storage(project)?.unwrap_or_else(|| OBJECTS[0].to_owned());
    let common = own_project(project)?.common_dir;
    Ok(common.join(place).join(OBJECTS[1]))
}

/// What to say about objects that did not get into `place`.
fn lines_of(not_put: &[(&Pointer, String)], place: &str) -> Vec<String> {
    let line = |(pointer, why): &(&Pointer, String)| {
        format!(
            "LFS object {} ({}) was not put into {place}: {}",
            pointer.id,
            clean_text(&pointer.file, 100),
            clean_text(why, 300)
        )
    };
    let lines = not_put.iter().map(line).collect();
    first_of(lines, &format!("LFS object(s) were not put into {place}"))
}

/// The first [`NAMED`] of `lines`, and how many more there are of `what`.
fn first_of(mut lines: Vec<String>, what: &str) -> Vec<String> {
    let more = lines.len().saturating_sub(NAMED);
    lines.truncate(NAMED);
    if more > 0 {
        lines.push(format!("{more} more {what}"));
    }
    lines
}

/// After git could not take the checkout from `tip` to `new`: the LFS objects the project lacks,
/// `None` when it has all. The text fits into a reason with at least 80 characters of git's own
/// words.
pub(super) fn missing(project: &Path, tip: &str, new: &str) -> Option<String> {
    let pointers = match missing_pointers(project, tip, new) {
        Ok(pointers) => pointers,
        Err(why) => {
            let why = clean_text(&why, 200);
            return Some(format!(
                "LFS objects may be missing, which could not be read: {why}"
            ));
        }
    };
    if pointers.is_empty() {
        return None;
    }
    let shown = pointers.iter().take(NAMED_MISSING);
    let shown = shown.map(|p| format!("{} ({})", p.id, clean_text(&p.file, 40)));
    let mut text = format!(
        "git needs {} LFS object(s) that the project does not have: {}",
        pointers.len(),
        shown.collect::<Vec<_>>().join(", ")
    );
    if pointers.len() > NAMED_MISSING {
        text.push_str(&format!(" and {} more", pointers.len() - NAMED_MISSING));
    }
    Some(text)
}

fn missing_pointers(project: &Path, tip: &str, new: &str) -> Result<Vec<Pointer>, String> {
    let mut args = diff_args(project, &["--raw", "--no-abbrev"], tip, new);
    args.splice(2..2, ["-c".into(), "core.quotePath=false".into()]);
    let mut pointers = pointers_in(project, git_listing("diff", args, None)?)?;
    if pointers.is_empty() {
        return Ok(pointers);
    }
    let objects = objects_of(project)?;
    let mut unclear = None;
    pointers.retain(|pointer| {
        let at = pointer.place_in(&objects);
        match fs::metadata(&at) {
            Ok(meta) => !meta.is_file(),
            Err(e) if is_absent(&e) => true,
            Err(e) => {
                unclear = Some(format!("could not look at {}: {e}", at.display()));
                false
            }
        }
    });
    unclear.map_or(Ok(pointers), Err)
}

/// The LFS objects that files name which the commits from `tip` to `new` add or change. The
/// project has the commits.
fn pointers_of_commits(project: &Path, tip: &str, new: &str) -> Result<Vec<Pointer>, String> {
    let above = format!("^{tip}");
    let args = [
        // Against each parent of a merge.
        "-c",
        "log.diffMerges=separate",
        "-c",
        "core.quotePath=false",
        "log",
        "-m",
        "--root",
        "--raw",
        "--no-abbrev",
        // A renamed file so has its blob as an added one.
        "--no-renames",
        "--no-show-signature",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--format=",
        new,
        &above,
    ];
    let mut full: Vec<OsString> = vec!["-C".into(), project.into()];
    full.extend(args.iter().map(OsString::from));
    pointers_in(project, git_listing("log", full, None)?)
}

/// The pointers among the new blobs of `changes`, a listing in the `--raw` format of git.
fn pointers_in(project: &Path, changes: File) -> Result<Vec<Pointer>, String> {
    let blobs = new_blobs(BufReader::new(changes))?;
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    let sizes = cat_file(project, "--batch-check", blobs.iter().map(|(id, _)| id))?;
    let mut small = Vec::new();
    let mut sizes = BufReader::new(sizes).lines();
    for (id, file) in &blobs {
        let said = sizes.next().transpose().map_err(unreadable)?;
        let size = said.as_deref().and_then(|line| size_of_blob(line, id));
        let size = size.ok_or_else(|| format!("git did not find the file {file}, blob {id}"))?;
        if size <= MAX_POINTER {
            small.push((id, file, size));
        }
    }
    if small.is_empty() {
        return Ok(Vec::new());
    }

    let contents = cat_file(project, "--batch", small.iter().map(|(id, ..)| *id))?;
    let mut contents = BufReader::new(contents);
    let mut seen = HashSet::new();
    let mut pointers = Vec::new();
    for (id, file, size) in small {
        let mut header = String::new();
        contents.read_line(&mut header).map_err(unreadable)?;
        // The content and a line end.
        let mut bytes = vec![
            0;
            usize::try_from(size)
                .unwrap_or(usize::MAX)
                .saturating_add(1)
        ];
        let is_whole = size_of_blob(header.trim_end(), id) == Some(size)
            && contents.read_exact(&mut bytes).is_ok()
            && bytes.pop() == Some(b'\n');
        if !is_whole {
            return Err(format!("git did not return the file {file}, blob {id}"));
        }
        pointers.extend(Pointer::read(&bytes, file).filter(|p| seen.insert(p.id.clone())));
    }
    Ok(pointers)
}

/// Each new blob of a regular file in a `--raw` listing once, with the name of the file. A line
/// is `:<mode> <mode> <id> <id> <letter><TAB><path>`, the new side second.
fn new_blobs(changes: impl BufRead) -> Result<Vec<(String, String)>, String> {
    let mut seen = HashSet::new();
    let mut blobs = Vec::new();
    for line in changes.split(b'\n') {
        let line = line.map_err(unreadable)?;
        if line.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(&line);
        let parsed = line.strip_prefix(':').and_then(|line| {
            let (facts, file) = line.split_once('\t')?;
            let facts: Vec<&str> = facts.split(' ').collect();
            let [_, mode, _, id, _] = facts[..] else {
                return None;
            };
            push::is_hex_sha(id).then_some((mode, id, file))
        });
        let Some((mode, id, file)) = parsed else {
            return Err("git listed the changed files in an unknown form".to_owned());
        };
        if mode.starts_with("100") && seen.insert(id.to_owned()) {
            blobs.push((id.to_owned(), file.to_owned()));
        }
    }
    Ok(blobs)
}

/// The size in `line`, what `cat-file` says about the blob `id`.
fn size_of_blob(line: &str, id: &str) -> Option<u64> {
    let size = line.strip_prefix(id)?.strip_prefix(" blob ")?;
    size.parse().ok()
}

fn cat_file<'a>(
    project: &Path,
    how: &str,
    ids: impl Iterator<Item = &'a String>,
) -> Result<File, String> {
    let list = || -> io::Result<File> {
        let mut list = tempfile::tempfile()?;
        let mut text = String::new();
        ids.for_each(|id| text.extend([id, "\n"]));
        list.write_all(text.as_bytes())?;
        list.rewind()?;
        Ok(list)
    };
    let list = list().map_err(|e| format!("could not write a list for git: {e}"))?;
    let args = vec!["-C".into(), project.into(), "cat-file".into(), how.into()];
    git_listing("cat-file", args, Some(list))
}

fn git_listing(command: &str, args: Vec<OsString>, input: Option<File>) -> Result<File, String> {
    may_ask_git(command)?;
    let made = tempfile::tempfile().and_then(|out| Ok((out.try_clone()?, out)));
    let (sink, mut out) = made.map_err(|e| format!("could not make a temporary file: {e}"))?;
    let run = match input {
        Some(input) => push::git_from_file(args, input, sink, DIFF_BUDGET),
        None => push::git_to_file(args, sink, DIFF_BUDGET),
    };
    if !run.success {
        let why = push::redact_urls(&run.last_error);
        return Err(format!("git {command} failed: {why}"));
    }
    out.rewind().map_err(unreadable)?;
    Ok(out)
}

fn unreadable(e: io::Error) -> String {
    format!("could not read what git listed: {e}")
}

/// Read a folder, which is not a link.
const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// What a folder that is not there means.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Absent {
    Make,
    Tell,
}

/// Opened one name at a time, each relative to the one before, so no link is followed, also one put
/// there meanwhile. `None` when one is not there.
fn folder(root: &Path, names: &[&str], absent: Absent) -> Result<Option<OwnedFd>, String> {
    let said = |shown: &str, e: Errno| {
        if [Errno::NOTDIR, Errno::LOOP].contains(&e) {
            format!("{shown} is a link or no folder")
        } else {
            format!("could not open {shown}: {}", io::Error::from(e))
        }
    };
    let mut shown = root.display().to_string();
    let mut at = match open(root, FOLDER, Mode::empty()) {
        Ok(at) => at,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(said(&shown, e)),
    };
    for name in names {
        shown = format!("{shown}/{name}");
        let mut opened = openat(&at, *name, FOLDER, Mode::empty());
        if absent == Absent::Make && opened.as_ref().is_err_and(|e| *e == Errno::NOENT) {
            match mkdirat(&at, *name, Mode::from_raw_mode(0o777)) {
                Ok(()) => synced(&at).map_err(|e| said(&shown, e))?,
                Err(Errno::EXIST) => {}
                Err(e) => {
                    let e = io::Error::from(e);
                    return Err(format!("could not make {shown}: {e}"));
                }
            }
            opened = openat(&at, *name, FOLDER, Mode::empty());
        }
        at = match opened {
            Ok(next) => next,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(said(&shown, e)),
        };
    }
    Ok(Some(at))
}

/// Bring the entries of `folder` to the disk, where its file system can do that.
fn synced(folder: &OwnedFd) -> Result<(), Errno> {
    match fsync(folder) {
        Err(e) if ![Errno::INVAL, Errno::NOTSUP].contains(&e) => Err(e),
        _ => Ok(()),
    }
}

/// The regular file `name` in `at`, with its size. `None` when nothing is there. Neither a link
/// is followed nor another end of a pipe waited for.
fn regular_file(at: &OwnedFd, name: &str) -> Result<Option<(File, u64)>, String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = match openat(at, name, flags, Mode::empty()) {
        Ok(file) => File::from(file),
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => return Err("it is a link".to_owned()),
        Err(e) => return Err(format!("could not open it: {}", io::Error::from(e))),
    };
    with_size(file).map(Some)
}

/// `file` and its size, when it is a regular file.
fn with_size(file: File) -> Result<(File, u64), String> {
    let meta = file.metadata();
    let meta = meta.map_err(|e| format!("could not look at it: {e}"))?;
    if !meta.is_file() {
        return Err("it is not a regular file".to_owned());
    }
    Ok((file, meta.len()))
}

/// Whether the clone at `clone` has LFS objects. Whatever cannot be looked at counts: the
/// message about each object then says why.
fn may_have(clone: &Path) -> bool {
    let objects = [".git", OBJECTS[0], OBJECTS[1]];
    let entries = match folder(clone, &objects, Absent::Tell) {
        Ok(Some(objects)) => Dir::new(objects),
        Ok(None) => return false,
        Err(_) => return true,
    };
    let is_own = |name: &[u8]| name == b"." || name == b"..";
    entries.map_or(true, |mut entries| {
        entries.any(|entry| entry.map_or(true, |entry| !is_own(entry.file_name().to_bytes())))
    })
}

/// See to it that the project, whose common git directory is `common`, has the object of
/// `pointer`. `Ok` also when nobody has it: git-lfs may fetch it from the remote.
fn bring(
    project: &Path,
    common: &Path,
    sources: &[&PathBuf],
    pointer: &Pointer,
    limits: Limits<'_>,
) -> Result<(), Not> {
    if has(common, pointer, limits)? {
        return Ok(());
    }
    // An entry that leads elsewhere may have come since the last answer.
    let common = || Ok(own_project(project)?.common_dir);
    let sources = sources.iter().map(|clone| Source::of_clone(clone));
    take(sources, pointer, &common, limits).map(drop)
}

/// Whether the git directory `common` has the object of `pointer`.
fn has(common: &Path, pointer: &Pointer, limits: Limits<'_>) -> Result<bool, Not> {
    let [two, four] = pointer.folders();
    let at = folder(common, &[OBJECTS[0], OBJECTS[1], two, four], Absent::Tell)?;
    at.map_or(Ok(false), |at| is_there(&at, pointer, limits))
}

/// Put the first good copy of the object that `sources` have into the git directory `target`.
/// `false` when none has one; a bad copy is an error only without a good one.
fn take(
    sources: impl Iterator<Item = Source>,
    pointer: &Pointer,
    target: &dyn Fn() -> Result<PathBuf, String>,
    limits: Limits<'_>,
) -> Result<bool, Not> {
    let mut first_reason = None;
    for source in sources {
        let put = match source.object(pointer) {
            Ok(None) => continue,
            Ok(Some((file, size))) if size == pointer.size => {
                put(&target()?, pointer, &file, limits)
            }
            Ok(Some((_, size))) => Err(Not::Put(wrong_size(size, pointer))),
            Err(why) => Err(Not::Put(why)),
        };
        match put {
            Err(Not::Put(why)) => _ = first_reason.get_or_insert(why),
            done => return done.map(|()| true),
        }
    }
    first_reason.map_or(Ok(false), |why| Err(Not::Put(why)))
}

/// The time was over before every object was copied.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OutOfTime;

/// Copy the objects of `pointers` into the git directory `to`, where nothing but this writes.
/// Says for each why it is not there, if so.
pub(crate) fn copy(
    sources: &[Source],
    pointers: &[Pointer],
    to: &Path,
    end: Instant,
) -> Result<Vec<Result<(), String>>, OutOfTime> {
    let limits = Limits {
        stop: &|| None,
        end,
    };
    let target = || Ok(to.to_owned());
    let nobody = match sources.len() {
        1 => "the project does not have it",
        _ => "neither the run's clone nor the project has it",
    };
    let copied = pointers.iter().map(|pointer| {
        match take(sources.iter().cloned(), pointer, &target, limits) {
            Ok(true) => Ok(Ok(())),
            Ok(false) => Ok(Err(nobody.to_owned())),
            Err(Not::Put(why)) => Ok(Err(why)),
            Err(Not::InTime | Not::Stopped(_)) => Err(OutOfTime),
        }
    });
    copied.collect()
}

fn wrong_size(found: u64, pointer: &Pointer) -> String {
    let named = pointer.size;
    format!("the file found for it has {found} byte(s), and the pointer says {named}")
}

/// Whether the object is in the folder `at` of the project. One with other bytes is an error: it
/// is the owner's, and stays as it is.
fn is_there(at: &OwnedFd, pointer: &Pointer, limits: Limits<'_>) -> Result<bool, Not> {
    let in_the_way = |why| format!("something else is at its place there: {why}");
    let Some((file, size)) = regular_file(at, &pointer.id).map_err(in_the_way)? else {
        return Ok(false);
    };
    let (read, id) = read_whole(&file, size, None, limits)?;
    if (read, id.as_str()) == (size, &pointer.id) {
        return Ok(true);
    }
    let why = "a file with other bytes is at its place there, and was left alone";
    Err(Not::Put(why.to_owned()))
}

/// Read `from`, up to one block more than `size` bytes, and write what was read `to` another
/// file. Returns how much that was, and its sha256.
fn read_whole(
    mut from: &File,
    size: u64,
    mut to: Option<&File>,
    limits: Limits<'_>,
) -> Result<(u64, String), Not> {
    const BLOCK: usize = 1024 * 1024;
    let mut hash = Sha256::new();
    let mut block = vec![0; BLOCK];
    let mut read = 0;
    while read <= size {
        limits.ask()?;
        let more = match from.read(&mut block) {
            Ok(0) => break,
            Ok(more) => more,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Not::Put(format!("could not read it: {e}"))),
        };
        read += more as u64;
        hash.update(&block[..more]);
        if let Some(to) = to.as_mut().filter(|_| read <= size) {
            let written = to.write_all(&block[..more]);
            written.map_err(|e| format!("could not write it: {e}"))?;
        }
    }
    let id = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((read, id))
}

/// Put the object, whose bytes `from` has, into the git directory `common`.
fn put(common: &Path, pointer: &Pointer, from: &File, limits: Limits<'_>) -> Result<(), Not> {
    with_copy(common, pointer, from, limits, |temporary, name, file| {
        let synced = file.sync_all();
        synced.map_err(|e| format!("could not write it to the disk: {e}"))?;
        let [two, four] = pointer.folders();
        let at = made_folder(common, &[OBJECTS[0], OBJECTS[1], two, four])?;
        step("put an LFS object into the project");
        give_name(temporary, name, &at, pointer, limits)
    })
}

/// A folder in the git directory `common`, made where it is not there.
fn made_folder(common: &Path, names: &[&str]) -> Result<OwnedFd, String> {
    let gone = || format!("{} is gone", common.display());
    folder(common, names, Absent::Make)?.ok_or_else(gone)
}

/// The bytes are proved in a temporary file, which `place` then gives its name. It lies and is
/// named like git-lfs's own, so git-lfs clears away what a killed launcher leaves.
fn with_copy(
    common: &Path,
    pointer: &Pointer,
    from: &File,
    limits: Limits<'_>,
    place: impl FnOnce(&OwnedFd, &str, &File) -> Result<Placed, Not>,
) -> Result<(), Not> {
    let temporary = made_folder(common, &[OBJECTS[0], "tmp"])?;
    let random = RandomState::new().build_hasher().finish();
    let name = format!("{}-{random:016x}", pointer.id);
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = openat(&temporary, &name, flags, Mode::from_raw_mode(0o666));
    let file = file.map_err(|e| {
        let e = io::Error::from(e);
        format!("could not make a temporary file: {e}")
    })?;
    let placed = || -> Result<Placed, Not> {
        let file = File::from(file);
        let (read, id) = read_whole(from, pointer.size, Some(&file), limits)?;
        if read != pointer.size {
            return Err(Not::Put(wrong_size(read, pointer)));
        }
        if id != pointer.id {
            return Err(Not::Put("the file found for it has other bytes".to_owned()));
        }
        place(&temporary, &name, &file)
    };
    let placed = placed();
    if !matches!(placed, Ok(Placed::Renamed)) {
        if let Err(e) = unlinkat(&temporary, &name, AtFlags::empty()) {
            let why = match placed {
                Err(Not::Put(why)) => why,
                Err(stopped) => return Err(stopped),
                Ok(_) => "it is there".to_owned(),
            };
            let e = io::Error::from(e);
            let left =
                format!("{why}; the temporary file lfs/tmp/{name} could not be deleted: {e}");
            return Err(Not::Put(left));
        }
    }
    placed.map(drop)
}

enum Placed {
    Renamed,
    /// The temporary file still has its own name.
    Otherwise,
}

/// Give the file `name` in `temporary` the name of the object in the folder `at`, unless
/// something has that name. An object that is there by now is as good.
fn give_name(
    temporary: &OwnedFd,
    name: &str,
    at: &OwnedFd,
    pointer: &Pointer,
    limits: Limits<'_>,
) -> Result<Placed, Not> {
    let id = pointer.id.as_str();
    let mut placed = Placed::Renamed;
    let mut named = renameat_with(temporary, name, at, id, RenameFlags::NOREPLACE);
    // Not every file system can rename without replacing. A link never replaces.
    let cannot = [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP];
    if named.is_err_and(|e| cannot.contains(&e)) {
        placed = Placed::Otherwise;
        named = linkat(temporary, name, at, id, AtFlags::empty());
    }
    match named {
        Ok(()) => {}
        Err(Errno::EXIST) if is_there(at, pointer, limits)? => return Ok(Placed::Otherwise),
        Err(e) => {
            let e = io::Error::from(e);
            return Err(Not::Put(format!("could not give it its name: {e}")));
        }
    }
    if let Err(e) = synced(at) {
        // The clone may go once the object is here, so it has to be on the disk.
        let _ = unlinkat(at, id, AtFlags::empty());
        let e = io::Error::from(e);
        return Err(Not::Put(format!(
            "could not write its name to the disk: {e}"
        )));
    }
    Ok(placed)
}

/// Chooses the files that the attributes put into LFS.
const IN_LFS: &str = ":(attr:filter=lfs)";

/// The tracked regular files of `clone` that are in LFS.
fn lfs_files(clone: &Path) -> Result<Vec<String>, String> {
    may_ask_git("ls-files")?;
    // The output is trimmed: without the facts in front, a name would lose a space it begins with.
    let args = ["ls-files", "--stage", "-z", "--", IN_LFS];
    let listed = push::git_in_clone(clone, &args, DIFF_BUDGET);
    if !listed.success {
        let why = push::redact_urls(&listed.last_error);
        return Err(format!("git ls-files failed: {why}"));
    }
    let mut files = Vec::new();
    for entry in listed.stdout.split_terminator('\0') {
        let parsed = entry.split_once('\t').and_then(|(facts, file)| {
            let mut facts = facts.split(' ');
            let (mode, stage) = (facts.next()?, facts.nth(1)?);
            Some((mode, stage, file))
        });
        let Some((mode, stage, file)) = parsed else {
            return Err("git listed the files in an unknown form".to_owned());
        };
        if mode.starts_with("100") && stage == "0" {
            files.push(file.to_owned());
        }
    }
    Ok(files)
}

/// What git, which has no filter in a clone, calls changed there.
pub(super) struct Changed {
    /// The LFS files that only have the content of the pointer they are committed as.
    contents: Vec<String>,
    /// Whether anything else is changed.
    pub beyond_lfs: bool,
}

/// What `git status` with `options` calls changed in `clone`.
pub(super) fn changed(clone: &Path, options: &[&str]) -> Result<Changed, String> {
    let ask = |args: &[&str]| {
        may_ask_git(args[0])?;
        let run = push::git_in_clone(clone, args, DIFF_BUDGET);
        let why = || {
            format!(
                "git {} failed: {}",
                args[0],
                push::redact_urls(&run.last_error)
            )
        };
        run.success.then_some(run.stdout).ok_or_else(why)
    };
    let mut args = vec!["status", "--porcelain=v2", "-z", "--no-renames"];
    args.push("--ignore-submodules=all");
    args.extend(options);
    let listed = ask(&args)?;
    let mut changed = Changed {
        contents: Vec::new(),
        beyond_lfs: false,
    };
    for (entry, name) in status_names_with_entries(&listed) {
        if holds_lfs_content(clone, entry, ask)? {
            changed.contents.push(name.to_owned());
        } else {
            changed.beyond_lfs = true;
        }
    }
    Ok(changed)
}

/// Write the LFS files that git takes for changed back as pointers. git works in the clone without
/// the host's filter, where a content is a change and keeps it from a switch or a merge. This
/// overwrites, so it is only for a clone that no agent has worked in.
pub(super) fn as_pointers(clone: &Path) -> Result<(), String> {
    // The checkout fails when nothing matches.
    if lfs_files(clone)?.is_empty() {
        return Ok(());
    }
    let written = push::git_in_clone(clone, &["checkout", "--", IN_LFS], CLONE_BUDGET);
    if !written.success {
        let why = push::redact_urls(&written.last_error);
        return Err(format!("git checkout failed: {why}"));
    }
    Ok(())
}

/// Whether the owner's git gives LFS files their contents in the new clone `clone`, whose own
/// configuration no agent has written.
pub(super) fn host_fills(clone: &Path) -> Result<bool, String> {
    let set = |key: &str| -> Result<Option<String>, String> {
        may_ask_git("config")?;
        let asked = push::git_in(clone, &["config", "--get", key], push::GIT_QUICK);
        if !asked.success && !asked.last_error.is_empty() {
            let why = push::redact_urls(&asked.last_error);
            return Err(format!("git config failed: {why}"));
        }
        Ok(asked.success.then_some(asked.stdout))
    };
    let process = set("filter.lfs.process")?;
    let smudge = match process {
        Some(_) => None,
        None => set("filter.lfs.smudge")?,
    };
    let skip = std::env::var("GIT_LFS_SKIP_SMUDGE").unwrap_or_default();
    Ok(gives_contents(process.as_deref(), smudge.as_deref(), &skip))
}

/// Whether a filter with these commands writes contents. With a `process`, git asks no `smudge`,
/// also when it is empty. `skip` is git-lfs's variable for pointers instead of contents.
fn gives_contents(process: Option<&str>, smudge: Option<&str>, skip: &str) -> bool {
    let is_skipped = ["1", "t", "true", "on", "yes"]
        .iter()
        .any(|yes| skip.eq_ignore_ascii_case(yes));
    let mut words = process.or(smudge).unwrap_or_default().split_whitespace();
    let is_set = words.clone().next().is_some();
    is_set && !is_skipped && !words.any(|word| word == "--skip")
}

/// Give the LFS files of a resumed run's new clone their contents, once the launcher's git has made
/// its last commit there. The objects come from the clone itself, from `earlier`, the clones of the
/// runs it continues, or from the project. Only a file whose bytes are a pointer is replaced.
/// Without contents (the owner's git leaves pointers) only objects that the project lacks are brought.
/// Returns what to say: a missing object is no reason not to go on.
pub(super) fn supply(
    project: &Path,
    clone: &Path,
    earlier: &[PathBuf],
    with_contents: bool,
    stop: &dyn Fn() -> Option<StopKind>,
) -> Vec<String> {
    let not_looked_at = |why: String| {
        let why = clean_text(&why, 300);
        vec![format!(
            "the LFS files of the new clone were not looked at: {why}"
        )]
    };
    let files = match lfs_files(clone) {
        Ok(files) if files.is_empty() => return Vec::new(),
        Ok(files) => files,
        Err(why) => return not_looked_at(why),
    };
    let objects = match objects_of(project) {
        Ok(objects) => objects,
        Err(why) => return not_looked_at(why),
    };
    // A resolver with git-lfs leaves such contents.
    let contents = match changed(clone, &["--untracked-files=no", "--", IN_LFS]) {
        Ok(changed) => changed.contents,
        Err(why) => return not_looked_at(why),
    };
    let mut left = Vec::new();
    let mut pointers = Vec::new();
    for file in &files {
        match pointer_in(clone, file) {
            Ok(pointer) => pointers.extend(pointer),
            Err(why) => left.push(format!(
                "the LFS file {} of the new clone was left as it is: {}",
                clean_text(file, 100),
                clean_text(&why, 300)
            )),
        }
    }

    let supply = Supply {
        clone,
        git_dir: clone.join(".git"),
        earlier: earlier.iter().collect(),
        objects,
        limits: Limits {
            stop,
            end: Instant::now() + budget(),
        },
    };
    let is_dated = |file: &&str| make_older(clone, file).is_ok();
    let mut written: Vec<&str> = contents
        .iter()
        .map(String::as_str)
        .filter(is_dated)
        .collect();
    let mut not_put = Vec::new();
    let mut late = None;
    for (n, pointer) in pointers.iter().enumerate() {
        let done = if with_contents {
            let wrote = supply.write_content(pointer);
            wrote.map(|()| written.push(pointer.file.as_str()))
        } else {
            supply.bring_what_the_project_lacks(pointer)
        };
        match done {
            Ok(()) => {}
            Err(Not::Put(why)) => not_put.push((pointer, why)),
            Err(Not::Stopped(_)) => break,
            Err(Not::InTime) => {
                late = Some(pointers.len() - n);
                break;
            }
        }
    }
    let mut lines = first_of(left, "LFS file(s) of the new clone were left as they are");
    lines.extend(lines_of(&not_put, "the new clone"));
    lines.extend(late.map(|left| too_late(left, "LFS file(s) of the new clone")));
    lines.extend(note_as_unchanged(clone, &written));
    lines
}

/// The folders and the name of the tracked file `file` in its working tree.
fn place_of(file: &str) -> Result<(Vec<&str>, &str), String> {
    // What git printed was decoded with this character for bytes that are no text.
    if file.contains(char::REPLACEMENT_CHARACTER) {
        return Err("its name is not valid UTF-8".to_owned());
    }
    let mut names: Vec<&str> = file.split('/').collect();
    let leads_out =
        |name: &&str| ["", ".", ".."].contains(name) || name.eq_ignore_ascii_case(".git");
    if names.iter().any(leads_out) {
        return Err("its name is no place in the working tree".to_owned());
    }
    let name = names.pop().unwrap_or_default();
    Ok((names, name))
}

/// The pointer that the file `file` of the clone is, `None` when it has other bytes or is gone.
fn pointer_in(clone: &Path, file: &str) -> Result<Option<Pointer>, String> {
    let (folders, name) = place_of(file)?;
    let Some(at) = folder(clone, &folders, Absent::Tell)? else {
        return Ok(None);
    };
    let Some((from, size)) = regular_file(&at, name)? else {
        return Ok(None);
    };
    if size > MAX_POINTER {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let read = from.take(MAX_POINTER + 1).read_to_end(&mut bytes);
    read.map_err(|e| format!("could not read it: {e}"))?;
    Ok(Pointer::read(&bytes, file))
}

/// Give the file the time that [`note_as_unchanged`] needs.
fn make_older(clone: &Path, file: &str) -> Result<(), String> {
    let (folders, name) = place_of(file)?;
    let gone = || "it is gone".to_owned();
    let at = folder(clone, &folders, Absent::Tell)?.ok_or_else(gone)?;
    let (file, _) = regular_file(&at, name)?.ok_or_else(gone)?;
    let dated = file.set_modified(SystemTime::now() - OLDER_THAN_THE_INDEX);
    dated.map_err(|e| format!("could not set its time: {e}"))
}

/// Brings LFS objects into the new clone `clone` of a resumed run.
struct Supply<'a> {
    clone: &'a Path,
    git_dir: PathBuf,
    earlier: Vec<&'a PathBuf>,
    /// The project's LFS objects.
    objects: PathBuf,
    limits: Limits<'a>,
}

impl Supply<'_> {
    fn write_content(&self, pointer: &Pointer) -> Result<(), Not> {
        if self.fill(pointer)? {
            return Ok(());
        }
        if self.fetch(pointer)? && self.fill(pointer)? {
            return Ok(());
        }
        let why = "neither the project nor an earlier clone of this work has it, so the file \
                   there is its pointer";
        Err(Not::Put(why.to_owned()))
    }

    /// One that nobody has is not missed: a first run finds no objects at all.
    fn bring_what_the_project_lacks(&self, pointer: &Pointer) -> Result<(), Not> {
        let at = pointer.place_in(&self.objects);
        let in_project =
            fs::metadata(at).is_ok_and(|meta| meta.is_file() && meta.len() == pointer.size);
        if in_project || has(&self.git_dir, pointer, self.limits)? {
            return Ok(());
        }
        self.take_from_clones(pointer).map(drop)
    }

    fn take_from_clones(&self, pointer: &Pointer) -> Result<bool, Not> {
        let into = || Ok(self.git_dir.clone());
        let earlier = self.earlier.iter().map(|clone| Source::of_clone(clone));
        take(earlier, pointer, &into, self.limits)
    }

    /// Put the object into the new clone. `false` when nobody has it.
    fn fetch(&self, pointer: &Pointer) -> Result<bool, Not> {
        let first_reason = match self.take_from_clones(pointer) {
            Ok(false) => None,
            Err(Not::Put(why)) => Some(why),
            ended => return ended,
        };
        match (self.take_from_project(pointer), first_reason) {
            (Ok(false) | Err(Not::Put(_)), Some(why)) => Err(Not::Put(why)),
            (ended, _) => ended,
        }
    }

    /// Links on the way are followed, as the owner's git-lfs does.
    fn take_from_project(&self, pointer: &Pointer) -> Result<bool, Not> {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let in_project = |why: String| Not::Put(format!("in the project: {why}"));
        let file = match open(pointer.place_in(&self.objects), flags, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(Errno::NOENT | Errno::NOTDIR) => return Ok(false),
            Err(e) => {
                let e = io::Error::from(e);
                return Err(in_project(format!("could not open it: {e}")));
            }
        };
        let (file, size) = with_size(file).map_err(in_project)?;
        if size != pointer.size {
            return Err(in_project(wrong_size(size, pointer)));
        }
        put(&self.git_dir, pointer, &file, self.limits).map(|()| true)
    }

    /// Put a copy of the new clone's own object at the place of the pointer file. `false` when the
    /// clone has no such object.
    fn fill(&self, pointer: &Pointer) -> Result<bool, Not> {
        let [two, four] = pointer.folders();
        let stored = [OBJECTS[0], OBJECTS[1], two, four];
        let Some(at) = folder(&self.git_dir, &stored, Absent::Tell)? else {
            return Ok(false);
        };
        let Some((from, size)) = regular_file(&at, &pointer.id)? else {
            return Ok(false);
        };
        if size != pointer.size {
            return Err(Not::Put(wrong_size(size, pointer)));
        }
        let (folders, name) = place_of(&pointer.file)?;
        let gone = || "the pointer file is gone".to_owned();
        let at = folder(self.clone, &folders, Absent::Tell)?.ok_or_else(gone)?;
        let (old, _) = regular_file(&at, name)?.ok_or_else(gone)?;
        let finish = |file: &File| {
            let mode = old.metadata()?.permissions().mode() & 0o777;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
            file.set_modified(SystemTime::now() - OLDER_THAN_THE_INDEX)
        };
        let place = |temporary: &OwnedFd, temporary_name: &str, file: &File| {
            finish(file).map_err(|e| format!("could not finish the file: {e}"))?;
            // Writing into the pointer file would also change what else is linked to it.
            let named = renameat(temporary, temporary_name, &at, name);
            named.map_err(|e| {
                let e = io::Error::from(e);
                format!("could not replace the pointer file: {e}")
            })?;
            Ok(Placed::Renamed)
        };
        with_copy(&self.git_dir, pointer, &from, self.limits, place).map(|()| true)
    }
}

/// git reads a file again when its time is not older than the index, and would find a change.
const OLDER_THAN_THE_INDEX: Duration = Duration::from_secs(10);

const FILES_PER_CALL: usize = 200;

/// Have git in `clone` take the LFS files `written`, which have their contents, for unchanged, also
/// a git without a filter.
fn note_as_unchanged(clone: &Path, written: &[&str]) -> Option<String> {
    // It prints the committed pointer, so the blob stays and git notes only the size and the time.
    let clean = "filter.lfs.clean=git cat-file blob :0:%f";
    let required = "filter.lfs.required=true";
    let mut failed = None;
    for files in written.chunks(FILES_PER_CALL) {
        let mut args = vec!["-c", clean, "-c", required, "update-index", "--"];
        args.extend(files);
        let run = match may_ask_git("update-index") {
            Ok(()) => push::git_in_clone(clone, &args, CLONE_BUDGET),
            Err(why) => push::GitRun::not_run(&why),
        };
        if !run.success {
            let (count, _) = failed.get_or_insert((0, run.last_error));
            *count += files.len();
        }
    }
    failed.map(|(count, why)| {
        format!(
            "git may show {count} LFS file(s) of the new clone as changed: {}",
            clean_text(&push::redact_urls(&why), 300)
        )
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::{symlink, MetadataExt};
    use std::rc::Rc;
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::launcher::process::run_bounded;
    use crate::oneoff::land::{merge, LandOptions};
    use crate::oneoff::removal::stops;
    use crate::oneoff::testing::{add_with_lfs, commit, git, put as write, World, RUN};

    const PUT: &str = "put an LFS object into the project";

    thread_local! {
        /// Stands in for `BUDGET`.
        pub(super) static LESS_TIME: Cell<Option<Duration>> = const { Cell::new(None) };
    }

    /// Limits that nothing reaches.
    fn no_limits() -> Limits<'static> {
        Limits {
            stop: &|| None,
            end: Instant::now() + Duration::from_secs(600),
        }
    }

    fn pointer_to(bytes: &[u8]) -> Pointer {
        let sum = Sha256::digest(bytes);
        Pointer {
            id: sum.iter().map(|b| format!("{b:02x}")).collect(),
            size: bytes.len() as u64,
            file: "img.bin".to_owned(),
        }
    }

    /// A project, and a folder that stands in for a clone and has the object of `pointer`.
    struct Bench {
        world: World,
        clone: PathBuf,
        pointer: Pointer,
    }

    impl Bench {
        fn new() -> Bench {
            Bench::with(b"an image\n")
        }

        fn with(bytes: &[u8]) -> Bench {
            let world = World::new();
            let clone = world.root.path().join("clone");
            let bench = Bench {
                clone,
                pointer: pointer_to(bytes),
                world,
            };
            bench.put_in(&bench.source(), bytes);
            bench
        }

        fn place(&self, git_dir: &Path) -> PathBuf {
            let [two, four] = self.pointer.folders();
            let folder = git_dir.join("lfs/objects").join(two).join(four);
            folder.join(&self.pointer.id)
        }

        fn source(&self) -> PathBuf {
            self.place(&self.clone.join(".git"))
        }

        fn common(&self) -> PathBuf {
            self.world.project.join(".git")
        }

        fn target(&self) -> PathBuf {
            self.place(&self.common())
        }

        fn put_in(&self, at: &Path, bytes: &[u8]) {
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, bytes).unwrap();
        }

        fn bring(&self) -> Result<(), String> {
            self.bring_from(&[&self.clone])
        }

        fn bring_from(&self, sources: &[&PathBuf]) -> Result<(), String> {
            let (project, common) = (&self.world.project, &self.common());
            said(bring(project, common, sources, &self.pointer, no_limits()))
        }

        /// The names in the folder for temporary files.
        fn temporary(&self) -> Vec<String> {
            let Ok(entries) = fs::read_dir(self.common().join("lfs/tmp")) else {
                return Vec::new();
            };
            let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
            entries.map(|entry| name(entry.unwrap())).collect()
        }

        /// The object is refused with `reason`, and nothing of it is in the project.
        fn assert_refused(&self, reason: &str) {
            let why = self.bring().expect_err(reason);
            assert!(why.contains(reason), "{reason}: {why}");
            assert!(fs::symlink_metadata(self.target()).is_err(), "{reason}");
            assert_eq!(self.temporary(), [""; 0], "{reason}");
        }
    }

    fn said(done: Result<(), Not>) -> Result<(), String> {
        done.map_err(|not| match not {
            Not::Put(why) => why,
            Not::Stopped(kind) => format!("stopped: {kind:?}"),
            Not::InTime => "too late".to_owned(),
        })
    }

    #[test]
    fn an_object_arrives_whole() {
        let large: Vec<u8> = (0..2_500_000_u32).map(|n| (n % 251) as u8).collect();
        for bytes in [b"an image\n".as_slice(), b"", &large] {
            let bench = Bench::with(bytes);
            assert_eq!(bench.bring(), Ok(()));
            assert!(fs::read(bench.target()).unwrap() == bytes);
            assert_eq!(bench.temporary(), [""; 0]);
            let mode = fs::metadata(bench.target()).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0, "{mode:o}");
        }
    }

    #[test]
    fn an_object_with_other_bytes_or_another_size_is_refused() {
        for (bytes, reason) in [
            (b"an imagE\n".as_slice(), "has other bytes"),
            (b"an im", "has 5 byte(s), and the pointer says 9"),
            (b"an image\nmore", "has 13 byte(s), and the pointer says 9"),
        ] {
            let bench = Bench::new();
            bench.put_in(&bench.source(), bytes);
            bench.assert_refused(reason);
        }
    }

    #[test]
    fn an_object_that_grows_while_it_is_copied_is_refused() {
        let bench = Bench::new();
        bench.put_in(&bench.source(), b"an image\nmore");
        let file = File::open(bench.source()).unwrap();
        let why = said(put(&bench.common(), &bench.pointer, &file, no_limits()));
        let why = why.expect_err("it is longer");
        assert!(why.contains("the pointer says 9"), "{why}");
        assert_eq!(bench.temporary(), [""; 0]);
        assert!(!bench.target().exists());
        // It is not read to its end, so a file without one ends as well.
        let (read, _) =
            read_whole(&File::open("/dev/zero").unwrap(), 9, None, no_limits()).unwrap();
        assert!(read > 9);
    }

    #[test]
    fn an_object_behind_a_link_is_refused() {
        let bench = Bench::new();
        let owners = bench.world.root.path().join("owners");
        fs::rename(bench.source(), &owners).unwrap();
        symlink(&owners, bench.source()).unwrap();
        bench.assert_refused("it is a link");

        let [two, four] = Bench::new().pointer.folders().map(str::to_owned);
        let folders = [".git", "lfs", "objects", &two, &four];
        for depth in 1..=folders.len() {
            let bench = Bench::new();
            let folder = bench.clone.join(folders[..depth].join("/"));
            let owners = bench.world.root.path().join("owners");
            fs::rename(&folder, &owners).unwrap();
            symlink(&owners, &folder).unwrap();
            assert!(bench.source().is_file(), "the control");
            assert!(may_have(&bench.clone), "it is looked for, and named");
            bench.assert_refused(&format!("{} is a link or no folder", folder.display()));
        }
    }

    #[test]
    fn an_object_that_is_no_regular_file_is_refused() {
        let bench = Bench::new();
        fs::remove_file(bench.source()).unwrap();
        fs::create_dir(bench.source()).unwrap();
        bench.assert_refused("not a regular file");
        fs::remove_dir(bench.source()).unwrap();
        let args = [bench.source().into_os_string()];
        let made = run_bounded("mkfifo", &args, None, &[], Duration::from_secs(60));
        assert!(made.unwrap().status.success());
        bench.assert_refused("not a regular file");
    }

    #[test]
    fn a_clone_with_a_bad_object_does_not_hide_that_of_another() {
        let bench = Bench::new();
        let bad = bench.world.root.path().join("bad");
        bench.put_in(&bench.place(&bad.join(".git")), b"an imagE\n");
        let none = bench.world.root.path().join("none");
        assert_eq!(bench.bring_from(&[&none, &bad, &bench.clone]), Ok(()));
        assert_eq!(fs::read(bench.target()).unwrap(), b"an image\n");
    }

    #[test]
    fn an_object_that_nobody_has_is_no_reason_to_say_something() {
        let bench = Bench::new();
        fs::remove_file(bench.source()).unwrap();
        assert_eq!(bench.bring(), Ok(()));
        assert!(!bench.target().exists());
    }

    #[test]
    fn what_the_project_has_stays_as_it_is() {
        let bench = Bench::new();
        bench.put_in(&bench.target(), b"an image\n");
        let before = fs::metadata(bench.target()).unwrap().ino();
        let not_copied = |step: &str| panic!("it is there: {step}");
        assert_eq!(stops::during(not_copied, || bench.bring()), Ok(()));
        assert_eq!(fs::metadata(bench.target()).unwrap().ino(), before);

        fs::write(bench.target(), b"an imagE\n").unwrap();
        let why = bench.bring().expect_err("it has other bytes");
        assert!(why.contains("a file with other bytes"), "{why}");
        assert_eq!(fs::read(bench.target()).unwrap(), b"an imagE\n");
        assert_eq!(fs::metadata(bench.target()).unwrap().ino(), before);

        fs::remove_file(bench.target()).unwrap();
        symlink("/no/such/place", bench.target()).unwrap();
        let why = bench.bring().expect_err("it is a link");
        assert!(why.contains("something else is at its place"), "{why}");
        assert!(fs::symlink_metadata(bench.target()).unwrap().is_symlink());
        assert_eq!(bench.temporary(), [""; 0]);
    }

    #[test]
    fn nothing_is_made_behind_a_link_in_the_project() {
        let [two, four] = Bench::new().pointer.folders().map(str::to_owned);
        let below = format!("lfs/objects/{two}");
        let deepest = format!("{below}/{four}");
        for place in ["lfs", "lfs/tmp", "lfs/objects", &below, &deepest] {
            let bench = Bench::new();
            let elsewhere = bench.world.root.path().join("elsewhere");
            fs::create_dir(&elsewhere).unwrap();
            let link = bench.common().join(place);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&elsewhere, &link).unwrap();
            let file = File::open(bench.source()).unwrap();
            let why = said(put(&bench.common(), &bench.pointer, &file, no_limits()));
            let why = why.expect_err(place);
            let reason = format!("{} is a link or no folder", link.display());
            assert!(why.contains(&reason), "{place}: {why}");
            let made = fs::read_dir(&elsewhere).unwrap().count();
            assert_eq!(made, 0, "{place}");
            if place != "lfs" {
                assert_eq!(bench.temporary(), [""; 0], "{place}");
            }
            // The same for the whole way, which asks first whose git data it is.
            let why = bench.bring().expect_err(place);
            assert!(why.contains("link"), "{place}: {why}");
            assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "{place}");
        }
    }

    #[test]
    fn the_git_data_is_asked_for_again_before_something_is_written() {
        let bench = Bench::new();
        let (project, before) = (&bench.world.project, bench.common());
        let moved = bench.world.root.path().join("moved");
        fs::rename(before, &moved).unwrap();
        let done = bring(
            project,
            &moved,
            &[&bench.clone],
            &bench.pointer,
            no_limits(),
        );
        let why = said(done).expect_err("the project has no git data");
        assert!(why.contains(".git"), "{why}");
        assert!(!moved.join("lfs").exists());
    }

    #[test]
    fn an_object_that_appears_meanwhile_is_not_replaced() {
        for (theirs, is_whole) in [(b"an image\n", true), (b"an imagE\n", false)] {
            let bench = Bench::new();
            let inode = Rc::new(RefCell::new(None));
            let (target, note) = (bench.target(), inode.clone());
            let appears = move |step: &str| {
                assert_eq!(step, PUT);
                fs::write(&target, theirs).unwrap();
                note.replace(Some(fs::metadata(&target).unwrap().ino()));
            };
            let brought = stops::during(appears, || bench.bring());
            assert_eq!(brought.is_ok(), is_whole, "{brought:?}");
            assert_eq!(fs::read(bench.target()).unwrap(), theirs);
            let found = fs::metadata(bench.target()).unwrap().ino();
            assert_eq!(Some(found), inode.take());
            assert_eq!(bench.temporary(), [""; 0]);
        }
    }

    #[test]
    fn a_temporary_file_that_cannot_be_deleted_is_named() {
        let bench = Bench::new();
        let (folder, target) = (bench.common().join("lfs/tmp"), bench.target());
        let takes = move |_: &str| {
            fs::write(&target, "other\n").unwrap();
            fs::remove_dir_all(&folder).unwrap();
        };
        let why = stops::during(takes, || bench.bring()).expect_err("something is there");
        assert!(why.contains("could not be deleted"), "{why}");
        assert!(
            why.contains(&format!("lfs/tmp/{}-", bench.pointer.id)),
            "{why}"
        );
    }

    #[test]
    fn a_stop_or_the_end_of_the_time_during_a_copy_leaves_nothing() {
        let large = vec![7; 5_000_000];
        for is_stop in [true, false] {
            let bench = Bench::with(&large);
            let file = File::open(bench.source()).unwrap();
            let asked = Cell::new(0);
            let common = bench.common();
            let seen = Cell::new(false);
            let stop = || {
                asked.set(asked.get() + 1);
                seen.set(seen.get() || !bench.temporary().is_empty());
                (is_stop && asked.get() == 3).then_some(StopKind::Hard)
            };
            let mut limits = Limits {
                stop: &stop,
                ..no_limits()
            };
            if !is_stop {
                limits.end = Instant::now();
            }
            let ended = put(&common, &bench.pointer, &file, limits);
            match is_stop {
                true => assert!(matches!(ended, Err(Not::Stopped(StopKind::Hard)))),
                false => assert!(matches!(ended, Err(Not::InTime))),
            }
            assert!(seen.get(), "the copy had begun");
            assert_eq!(bench.temporary(), [""; 0]);
            assert!(!bench.target().exists());
        }
    }

    #[test]
    fn a_pointer_needs_a_size_and_is_small() {
        let head = "version https://git-lfs.github.com/spec/v1";
        let id = "ab".repeat(32);
        let pointer = |size: &str| format!("{head}\noid sha256:{id}\n{size}");
        let found = Pointer::read(pointer("size 12\n").as_bytes(), "a").unwrap();
        assert_eq!((found.id.as_str(), found.size), (id.as_str(), 12));
        for size in [
            "",
            "size\n",
            "size x\n",
            "size +1\n",
            "size -1\n",
            "size \n",
        ] {
            assert_eq!(Pointer::read(pointer(size).as_bytes(), "a"), None, "{size}");
        }
        let too_large = format!("size {}0\n", u64::MAX);
        assert_eq!(Pointer::read(pointer(&too_large).as_bytes(), "a"), None);
        let pad = |to: usize| {
            let text = pointer("size 12\n");
            let rest = "x".repeat(to - text.len());
            text + &rest
        };
        assert!(Pointer::read(pad(1024).as_bytes(), "a").is_some());
        assert_eq!(Pointer::read(pad(1025).as_bytes(), "a"), None);
        assert_eq!(Pointer::read(b"\xff\xfe", "a"), None);
    }

    #[test]
    fn a_listing_in_another_form_is_an_error() {
        let id = "1".repeat(40);
        let line = |mode: &str| format!(":000000 {mode} {} {id} A\ta b.bin\n", "0".repeat(40));
        let read = |text: String| new_blobs(text.as_bytes());
        let blob = vec![(id.clone(), "a b.bin".to_owned())];
        assert_eq!(read(line("100644") + "\n" + &line("100755")), Ok(blob));
        for mode in ["000000", "120000", "160000"] {
            assert_eq!(read(line(mode)), Ok(Vec::new()), "{mode}");
        }
        for text in ["warning: x\n", ":1 2 3\ta\n", ":100644 100644 1 2 M\ta\n"] {
            assert!(read(text.to_owned()).is_err(), "{text}");
        }
    }

    fn land(world: &World) -> Result<String, String> {
        merge(&world.project, RUN, &LandOptions::new(Vec::new())).map_err(String::from)
    }

    fn stored(world: &World, object: &str) -> PathBuf {
        world.project.join(".git/lfs/objects").join(object)
    }

    /// The image of [`World::run_with_an_image`] is in the checkout of the project and in its
    /// LFS objects, and nothing is changed.
    fn assert_has_the_image(world: &World, object: &str, said: &str) {
        let landed = fs::read(world.project.join("img.bin")).unwrap();
        assert_eq!(landed, b"an image\n", "{said}");
        assert_eq!(fs::read(stored(world, object)).unwrap(), b"an image\n");
        assert_eq!(git(&world.project, &["status", "--porcelain"]), "");
    }

    #[test]
    fn a_run_that_adds_an_lfs_file_lands_with_its_object() {
        let world = World::with_lfs();
        world.require_lfs();
        let (work, object) = world.run_with_an_image();
        let said = land(&world).unwrap();
        assert_has_the_image(&world, &object, &said);
        assert!(!work.exists(), "{said}");
        assert!(!said.contains("LFS"), "{said}");
    }

    #[test]
    fn a_branch_that_is_not_checked_out_gets_the_objects_too() {
        let world = World::with_lfs();
        world.require_lfs();
        let (work, object) = world.run_with_an_image();
        git(&world.project, &["switch", "-q", "elsewhere"]);
        let said = land(&world).unwrap();
        assert!(!work.exists(), "{said}");
        assert!(!world.project.join("img.bin").exists());
        git(&world.project, &["switch", "-q", "main"]);
        assert_has_the_image(&world, &object, &said);
    }

    #[test]
    fn a_landing_with_a_merge_commit_brings_the_objects() {
        for elsewhere in [false, true] {
            let world = World::with_lfs();
            world.require_lfs();
            let (work, object) = world.run_with_an_image();
            commit(&world.project, "owner.txt", "owner\n");
            if elsewhere {
                git(&world.project, &["switch", "-q", "elsewhere"]);
            }
            let said = land(&world).unwrap();
            assert!(said.contains("merge commit"), "{said}");
            assert!(!work.exists(), "{said}");
            git(&world.project, &["switch", "-q", "main"]);
            assert_has_the_image(&world, &object, &said);
        }
    }

    #[test]
    fn a_resumed_run_brings_the_objects_of_the_run_it_continues() {
        for diverged in [false, true] {
            let world = World::with_lfs();
            world.require_lfs();
            let (old, object) = world.run_with_an_image();
            let next = "oneoff-20260101-110000";
            let work = world.dead_run(next);
            let head = world.record(RUN).head.unwrap();
            git(&work, &["reset", "-q", "--hard", &head]);
            commit(&work, "more.txt", "more\n");
            world.edit(next, |r| {
                r.base = Some(head);
                r.resumed_from = Some(RUN.to_owned());
            });
            world.edit(RUN, |r| r.resumed_by = Some(next.to_owned()));
            world.finish(next);
            if diverged {
                commit(&world.project, "owner.txt", "owner\n");
            }
            assert!(!work.join(".git/lfs").exists(), "only the old clone has it");
            let said = merge(&world.project, next, &LandOptions::new(Vec::new()));
            let said = said.map_err(String::from).unwrap();
            assert_has_the_image(&world, &object, &said);
            assert!(world.project.join("more.txt").is_file());
            assert!(!old.exists() && !work.exists(), "{said}");
        }
    }

    #[test]
    fn the_object_of_a_file_that_was_removed_again_comes_along() {
        let world = World::with_lfs();
        world.require_lfs();
        let (work, object) = world.run_with_an_image();
        git(&work, &["rm", "-q", "img.bin"]);
        git(&work, &["commit", "-qm", "without it"]);
        world.finish(RUN);
        let said = land(&world).unwrap();
        assert!(!world.project.join("img.bin").exists());
        assert_eq!(fs::read(stored(&world, &object)).unwrap(), b"an image\n");
        assert!(!work.exists(), "{said}");
    }

    #[test]
    fn an_object_with_other_bytes_is_not_landed_with() {
        let world = World::with_lfs();
        world.require_lfs();
        let (work, object) = world.run_with_an_image();
        write(&work, &format!(".git/lfs/objects/{object}"), "an imagE\n");
        let main = world.main();
        let why = land(&world).expect_err("the object is missing");
        assert!(why.contains("smudge filter stand-in failed"), "{why}");
        let id = object.rsplit('/').next().unwrap();
        let line = format!("LFS object {id} (img.bin) was not put into the project: ");
        assert!(why.contains(&line), "{why}");
        assert_eq!(world.main(), main);
        assert!(!stored(&world, &object).exists());
        assert!(work.is_dir());
    }

    #[test]
    fn an_object_that_no_landed_commit_names_stays_in_the_clone() {
        let world = World::with_lfs();
        world.require_lfs();
        let (work, object) = world.run_with_an_image();
        let other = pointer_to(b"another\n").id;
        let place = format!("{}/{}/{other}", &other[..2], &other[2..4]);
        write(&work.join(".git/lfs/objects"), &place, "another\n");
        let said = land(&world).unwrap();
        assert_has_the_image(&world, &object, &said);
        assert!(!stored(&world, &place).exists());
        assert!(work.is_dir(), "gone: {said}");
        let reason = format!("1 LFS object(s) are not in the project: {other}");
        assert!(said.contains(&reason), "{said}");
    }

    #[test]
    fn without_lfs_objects_in_the_clone_no_git_is_started() {
        let world = World::with_lfs();
        let tip = world.main();
        let (work, _) = world.run_with_an_image();
        let head = world.record(RUN).head.unwrap();
        let objects = work.join(".git/lfs/objects");
        let asked = || {
            let asked = Rc::new(RefCell::new(Vec::new()));
            let note = asked.clone();
            let notes = move |command: &str| {
                note.borrow_mut().push(command.to_owned());
                false
            };
            let sources = [work.clone()];
            let carry = || carry(&world.project, &sources, &tip, &head, &|| None);
            assert_eq!(stops::failing(notes, carry), Ok(Vec::new()));
            asked.take()
        };
        assert_eq!(
            asked(),
            ["log", "cat-file", "cat-file", "config"],
            "the control"
        );
        // git-lfs leaves the empty folder when a hook of its runs.
        fs::remove_dir_all(&objects).unwrap();
        fs::create_dir(&objects).unwrap();
        assert_eq!(asked(), [""; 0]);
        fs::remove_dir_all(&objects).unwrap();
        assert_eq!(asked(), [""; 0]);
    }

    #[test]
    fn a_listing_that_fails_is_said_and_does_not_stop_the_landing() {
        for command in ["log", "cat-file"] {
            let world = World::with_lfs();
            let (work, object) = world.run_with_an_image();
            let said = stops::failing(move |c| c == command, || land(&world)).unwrap();
            let line = format!("LFS objects were not looked at: git {command} failed");
            assert!(said.contains(&line), "{said}");
            assert!(!stored(&world, &object).exists());
            assert!(work.is_dir(), "gone: {said}");
        }
    }

    /// A finished run that commits `names`, each with its name as the content. Those that end
    /// with `.bin` are in LFS.
    fn run_with(world: &World, names: &[&str]) -> PathBuf {
        let work = world.dead_run(RUN);
        for name in names {
            if name.ends_with(".bin") {
                add_with_lfs(&work, &work.join(".git"), name, name);
            } else {
                write(&work, name, name);
                git(&work, &["add", name]);
            }
        }
        git(&work, &["commit", "-qm", "files"]);
        world.finish(RUN);
        work
    }

    #[test]
    fn an_object_that_neither_side_has_is_named_with_its_file() {
        let id = pointer_to(b"img.bin").id;
        for (first, is_half) in [("img.bin", false), ("a new file.txt", true)] {
            let world = World::with_lfs();
            world.require_lfs();
            let work = run_with(&world, &[first, "img.bin"][usize::from(!is_half)..]);
            fs::remove_dir_all(work.join(".git/lfs")).unwrap();
            let why = land(&world).expect_err("the object is missing");
            assert_eq!(why.contains("half updated"), is_half, "{why}");
            let line = format!(
                "img.bin: smudge filter stand-in failed; git needs 1 LFS object(s) that the project \
                 does not have: {id} (img.bin)"
            );
            assert!(why.contains(&line), "{why}");
            assert!(work.is_dir());
        }
    }

    #[test]
    fn a_missing_object_is_named_whole_where_the_reason_is_cut() {
        let long = "x".repeat(200) + ".bin";
        for names in [&[long.as_str()][..], &[&long, "y.bin", "z.bin"]] {
            let world = World::with_lfs();
            world.require_lfs();
            let work = run_with(&world, names);
            fs::remove_dir_all(work.join(".git/lfs")).unwrap();
            commit(&world.project, "owner.txt", "owner\n");
            let why = land(&world).expect_err("the object is missing");
            let reason = world.record(RUN).land_failure.unwrap().reason;
            assert!(reason.chars().count() <= 400, "{reason}");
            for said in [&why, &reason] {
                assert!(said.contains("git merge --ff-only failed: "), "{said}");
                for name in names.iter().take(2) {
                    let id = pointer_to(name.as_bytes()).id;
                    let named = format!("{id} ({}", &name[..name.len().min(40)]);
                    assert!(said.contains(&named), "{named}: {said}");
                }
                assert_eq!(said.contains("and 1 more"), names.len() == 3, "{said}");
            }
        }
    }

    #[test]
    fn another_failure_says_nothing_about_lfs() {
        let world = World::with_lfs();
        world.require_lfs();
        world.run_with_an_image();
        let lock = world.project.join(".git/index.lock");
        let locks = move |step: &str| {
            if step == "fast-forward the checkout" {
                fs::write(&lock, "").unwrap();
            }
        };
        let why = stops::during(locks, || land(&world)).expect_err("the index is locked");
        assert!(why.contains("index.lock"), "{why}");
        assert!(!why.contains("LFS"), "{why}");
    }

    #[test]
    fn a_look_for_missing_objects_that_fails_says_so() {
        let world = World::with_lfs();
        let tip = world.main();
        let (_, _) = world.run_with_an_image();
        let head = world.record(RUN).head.unwrap();
        let look = |world: &World| missing(&world.project, &tip, &head);
        for command in ["diff", "cat-file", "config"] {
            let said = stops::failing(move |c| c == command, || look(&world)).unwrap();
            assert!(said.contains(&format!("git {command} failed")), "{said}");
        }
        assert!(look(&world).unwrap().contains("(img.bin)"), "the control");
        // A place that cannot be looked at is not an object that is not there.
        let folder = pointer_to(b"an image\n").folders()[0].to_owned();
        let objects = world.project.join(".git/lfs/objects");
        fs::create_dir_all(&objects).unwrap();
        std::os::unix::fs::symlink(&folder, objects.join(&folder)).unwrap();
        let said = look(&world).unwrap();
        assert!(said.contains("could not look at "), "{said}");
    }

    #[test]
    fn a_stop_while_objects_are_copied_ends_the_landing_before_the_branch_moves() {
        for diverged in [false, true] {
            let world = World::with_lfs();
            world.require_lfs();
            let work = run_with(&world, &["one.bin", "two.bin"]);
            if diverged {
                commit(&world.project, "owner.txt", "owner\n");
            }
            let main = world.main();
            let opts = LandOptions::new(Vec::new());
            let flag = opts.user_stop.clone();
            let stops_at_the_first = move |step: &str| {
                if step == PUT {
                    flag.store(true, Ordering::SeqCst);
                }
            };
            let landing = || merge(&world.project, RUN, &opts).map_err(String::from);
            let why = stops::during(stops_at_the_first, landing).expect_err("stopped");
            assert!(why.contains("the landing was stopped"), "{why}");
            assert_eq!(world.main(), main);
            let left = fs::read_dir(world.project.join(".git/lfs/tmp")).unwrap();
            assert_eq!(left.count(), 0);
            let is_stored = |name: &str| {
                let pointer = pointer_to(name.as_bytes());
                let [two, four] = pointer.folders();
                stored(&world, &format!("{two}/{four}/{}", pointer.id)).exists()
            };
            assert_eq!(["one.bin", "two.bin"].map(is_stored), [true, false]);
            let said = land(&world).unwrap();
            assert_eq!(["one.bin", "two.bin"].map(is_stored), [true, true]);
            assert_eq!(fs::read(world.project.join("two.bin")).unwrap(), b"two.bin");
            assert!(!work.exists(), "{said}");
        }
    }

    #[test]
    fn a_landing_goes_on_without_the_objects_when_their_time_is_over() {
        let world = World::with_lfs();
        let (work, object) = world.run_with_an_image();
        LESS_TIME.set(Some(Duration::ZERO));
        let said = land(&world);
        LESS_TIME.set(None);
        let said = said.unwrap();
        assert!(
            said.contains("1 LFS object(s) of the landed commits were not looked at: the time"),
            "{said}"
        );
        assert!(!stored(&world, &object).exists());
        assert!(work.is_dir(), "gone: {said}");
    }

    #[test]
    fn a_store_that_is_kept_elsewhere_is_left_alone() {
        let world = World::with_lfs();
        let (work, object) = world.run_with_an_image();
        let tip = world.main();
        let elsewhere = world.root.path().join("elsewhere");
        let place = elsewhere.to_str().unwrap();
        git(&world.project, &["config", "lfs.storage", place]);
        let said = land(&world).unwrap();
        assert!(said.contains("lfs.storage is set"), "{said}");
        assert!(!elsewhere.exists() && !stored(&world, &object).exists());
        assert!(work.is_dir(), "gone: {said}");
        // It is where a missing object is looked for.
        let look = || missing(&world.project, &tip, "main");
        assert!(look().unwrap().contains("(img.bin)"));
        write(&elsewhere.join("objects"), &object, "an image\n");
        assert_eq!(look(), None);
        git(&world.project, &["config", "lfs.storage", "kept"]);
        assert!(look().is_some());
        write(&world.project.join(".git/kept/objects"), &object, "x");
        assert_eq!(look(), None);
    }

    #[test]
    fn a_message_names_a_few_objects_and_counts_the_rest() {
        let pointers = [1, 2, 3, 4, 5].map(|n| Pointer {
            file: format!("{n}\n.bin"),
            ..pointer_to(b"x")
        });
        let not_put: Vec<_> = pointers
            .iter()
            .map(|p| (p, "why\nnot".to_owned()))
            .collect();
        let lines = lines_of(&not_put, "the project");
        assert_eq!(lines.len(), 4);
        let id = &pointers[0].id;
        let first = format!("LFS object {id} (1 .bin) was not put into the project: why not");
        assert_eq!(lines[0], first);
        assert_eq!(
            lines[3],
            "2 more LFS object(s) were not put into the project"
        );
    }

    #[test]
    fn the_new_side_of_every_kind_of_commit_is_read() {
        let world = World::new();
        let project = &world.project;
        let tip = commit(project, ".gitattributes", "*.bin filter=lfs -text\n");
        let add = |name: &str, text: &str| {
            add_with_lfs(project, &project.join(".git"), name, text);
            git(project, &["commit", "-qm", name]);
        };
        add("changed.bin", "one\n");
        add("changed.bin", "second\n");
        git(project, &["switch", "-q", "-c", "side", &tip]);
        add("caf\u{e9} \"x\".bin", "three\n");
        git(project, &["switch", "-q", "main"]);
        // A file that the merge commit alone adds, as a resolver can.
        git(project, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        add("own.bin", "four\n");
        git(project, &["mv", "changed.bin", "moved.bin"]);
        git(project, &["commit", "-qm", "moved"]);
        let found = |from: &str| -> Vec<String> {
            let found = pointers_of_commits(project, from, "main").unwrap();
            let mut files: Vec<String> = found.into_iter().map(|p| p.file).collect();
            files.sort();
            files
        };
        let all = found(&tip);
        assert_eq!(all.len(), 4, "{all:?}");
        assert!(all[0].contains("caf\u{e9}"), "{all:?}");
        assert_eq!(all[1..], ["changed.bin", "moved.bin", "own.bin"]);
        assert_eq!(found("main~1"), ["moved.bin"]);
        assert_eq!(found("main"), [""; 0]);
        let unknown = "0".repeat(40);
        let why = pointers_of_commits(project, &unknown, "main").map(|found| found.len());
        assert!(why.expect_err("git fails").starts_with("git log failed: "));
    }

    #[test]
    fn a_pushed_run_sends_the_objects_of_the_run_it_continues() {
        let world = World::with_lfs();
        let (project, driver_root) = (&world.project, world.driver_root());
        let origin = world.root.path().join("origin.git");
        git(
            world.root.path(),
            &["init", "-q", "--bare", origin.to_str().unwrap()],
        );
        let url = format!("file://{}", origin.display());
        git(project, &["remote", "add", "origin", &url]);
        push::prepare_mirror(&driver_root, project).unwrap();
        let (_, object) = world.run_with_an_image();
        let next = "oneoff-20260101-110000";
        let work = world.dead_run(next);
        let head = world.record(RUN).head.unwrap();
        git(&work, &["reset", "-q", "--hard", &head]);
        commit(&work, "more.txt", "more\n");
        world.edit(next, |r| {
            r.base = Some(head);
            r.resumed_from = Some(RUN.to_owned());
        });
        world.edit(RUN, |r| r.resumed_by = Some(next.to_owned()));
        world.finish(next);
        assert!(
            !work.join(".git/lfs").exists() && !project.join(".git/lfs").exists(),
            "only the old clone has it"
        );

        let said = crate::oneoff::land::push(project, "p", next, &driver_root);
        let refs = git(&origin, &["for-each-ref", "--format=%(refname)"]);
        let has_lfs = run_bounded("git-lfs", &["version".into()], None, &[], push::GIT_QUICK);
        if !has_lfs.is_some_and(|out| out.status.success()) {
            let why = said.expect_err("it cannot be sent");
            assert!(
                why.contains("img.bin") && why.contains("git-lfs was not found"),
                "{why}"
            );
            assert_eq!(refs, "");
            return;
        }
        said.unwrap();
        assert_eq!(refs, format!("refs/heads/gsd-auto/p/{next}"));
        let sent = fs::read(origin.join("lfs/objects").join(object)).unwrap();
        assert_eq!(sent, b"an image\n");
    }

    fn text_of(pointer: &Pointer) -> String {
        let (id, size) = (&pointer.id, pointer.size);
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize {size}\n")
    }

    /// The new clone of a resumed run, with pointers at the places of its LFS files.
    struct NewClone {
        world: World,
        clone: PathBuf,
        /// Stands in for the clone of the run it continues.
        earlier: PathBuf,
    }

    impl NewClone {
        /// The project's last commit has `files`. Nobody has the objects.
        fn with(files: &[(&str, &[u8])]) -> NewClone {
            let world = World::with_lfs();
            for (name, bytes) in files {
                write(&world.project, name, &text_of(&pointer_to(bytes)));
            }
            commit(&world.project, "readme.txt", "read\n");
            let clone = world.dead_run(RUN);
            let earlier = world.root.path().join("earlier");
            NewClone {
                world,
                clone,
                earlier,
            }
        }

        fn store(root: &Path) -> PathBuf {
            root.join(".git/lfs/objects")
        }

        fn put(root: &Path, bytes: &[u8]) -> PathBuf {
            let at = pointer_to(bytes).place_in(&NewClone::store(root));
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(&at, bytes).unwrap();
            at
        }

        fn supply(&self) -> Vec<String> {
            self.supply_with(true, &|| None)
        }

        fn supply_with(&self, contents: bool, stop: &dyn Fn() -> Option<StopKind>) -> Vec<String> {
            let earlier = [self.world.root.path().join("none"), self.earlier.clone()];
            supply(&self.world.project, &self.clone, &earlier, contents, stop)
        }

        fn read(&self, name: &str) -> Vec<u8> {
            fs::read(self.clone.join(name)).unwrap()
        }

        fn is_pointer_to(&self, name: &str, bytes: &[u8]) -> bool {
            self.read(name) == text_of(&pointer_to(bytes)).as_bytes()
        }

        fn has_object(&self, bytes: &[u8]) -> bool {
            let at = pointer_to(bytes).place_in(&NewClone::store(&self.clone));
            fs::read(at).is_ok_and(|found| found == bytes)
        }

        /// What a git without any filter shows as changed.
        fn status(&self) -> String {
            let args = ["status", "--porcelain"];
            let run = push::git_in_clone(&self.clone, &args, push::GIT_QUICK);
            assert!(run.success, "{}", run.last_error);
            run.stdout
        }

        fn temporary(&self) -> usize {
            fs::read_dir(self.clone.join(".git/lfs/tmp")).map_or(0, |files| files.count())
        }
    }

    #[test]
    fn a_clone_with_lfs_contents_can_switch_once_they_are_pointers() {
        let new = NewClone::with(&[("a.bin", b"first\n"), ("b.bin", b"same\n")]);
        let (old, clone) = (new.world.main(), &new.clone);
        write(clone, "a.bin", &text_of(&pointer_to(b"second\n")));
        commit(clone, "more.txt", "more\n");
        fs::write(clone.join("a.bin"), "second\n").unwrap();
        fs::write(clone.join("b.bin"), "same\n").unwrap();
        fs::write(clone.join("readme.txt"), "changed\n").unwrap();
        let switch = || {
            let args = ["switch", "--quiet", "-c", "next", &old];
            push::git_in_clone(clone, &args, push::GIT_QUICK)
        };
        let refused = switch();
        assert!(!refused.success, "the control");

        assert_eq!(as_pointers(clone), Ok(()));
        assert!(new.is_pointer_to("a.bin", b"second\n"));
        assert!(new.is_pointer_to("b.bin", b"same\n"));
        assert_eq!(new.status(), "M readme.txt");
        assert_eq!(new.read("readme.txt"), b"changed\n");
        let switched = switch();
        assert!(switched.success, "{}", switched.last_error);
        assert!(new.is_pointer_to("a.bin", b"first\n"));
    }

    #[test]
    fn contents_that_git_takes_for_unchanged_stay_and_are_no_hindrance() {
        let new = NewClone::with(&[("a.bin", b"first\n")]);
        let (old, clone) = (new.world.main(), &new.clone);
        for name in ["a.bin", "b.bin"] {
            add_with_lfs(clone, &clone.join(".git"), name, "second\n");
        }
        git(clone, &["commit", "-qm", "second"]);
        let second = git(clone, &["rev-parse", "HEAD"]);
        git(clone, &["switch", "-q", "--detach", &old]);
        git(clone, &["switch", "-q", "--detach", &second]);
        add_with_lfs(clone, &clone.join(".git"), "b.bin", "second\n");
        assert_eq!(as_pointers(clone), Ok(()));
        assert_eq!(new.read("b.bin"), b"second\n");
        NewClone::put(&new.earlier, b"second\n");
        assert_eq!(new.supply(), [""; 0]);
        assert_eq!(new.read("a.bin"), b"second\n");
        assert_eq!(new.read("b.bin"), b"second\n");
        assert_eq!(new.status(), "");
    }

    #[test]
    fn a_content_that_git_takes_for_a_change_is_noted_as_unchanged() {
        let new = NewClone::with(&[("img.bin", b"an image\n")]);
        for name in ["own.bin", "changed.bin"] {
            add_with_lfs(&new.clone, &new.clone.join(".git"), name, "its content\n");
        }
        git(&new.clone, &["commit", "-qm", "by a resolver"]);
        fs::write(new.clone.join("own.bin"), "its content\n").unwrap();
        fs::write(new.clone.join("changed.bin"), "its c0ntent\n").unwrap();
        NewClone::put(&new.earlier, b"an image\n");
        assert_eq!(new.status(), "M changed.bin\n M own.bin", "the control");
        for contents in [true, false] {
            assert_eq!(new.supply_with(contents, &|| None), [""; 0]);
            assert_eq!(new.status(), "M changed.bin");
        }
        assert_eq!(new.read("own.bin"), b"its content\n");
        assert_eq!(new.read("changed.bin"), b"its c0ntent\n");
    }

    #[test]
    fn a_clone_without_lfs_files_stays_as_it_is() {
        let world = World::new();
        let clone = world.dead_run(RUN);
        fs::write(clone.join("a.txt"), "changed\n").unwrap();
        assert_eq!(as_pointers(&clone), Ok(()));
        let none = supply(&world.project, &clone, &[], true, &|| None);
        assert_eq!(none, [""; 0]);
        assert_eq!(fs::read(clone.join("a.txt")).unwrap(), b"changed\n");
        assert!(!clone.join(".git/lfs").exists());
    }

    #[test]
    fn a_pointer_gets_its_content_from_wherever_the_object_is() {
        for source in ["earlier", "project", "clone"] {
            let new = NewClone::with(&[("img.bin", b"an image\n")]);
            let root = match source {
                "earlier" => &new.earlier,
                "project" => &new.world.project,
                _ => &new.clone,
            };
            let at = NewClone::put(root, b"an image\n");
            assert_eq!(new.supply(), [""; 0], "{source}");
            assert_eq!(new.read("img.bin"), b"an image\n", "{source}");
            assert!(new.has_object(b"an image\n"), "{source}");
            assert_eq!(new.status(), "", "{source}");
            assert_eq!(new.temporary(), 0, "{source}");
            assert_eq!(fs::read(at).unwrap(), b"an image\n", "{source}");
        }
    }

    #[test]
    fn contents_of_every_kind_arrive_whole() {
        let large: Vec<u8> = (0..3_500_000_u32).map(|n| (n % 251) as u8).collect();
        let names = [
            "large.bin",
            "twin.bin",
            "in/a folder/deep.bin",
            " it's \"a\" name; touch x; '.bin",
            "-c.bin",
            ":0:1:odd.bin",
            "caf\u{e9}.bin",
        ];
        let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (*n, n.as_bytes())).collect();
        files[0].1 = &large;
        files[1].1 = &large;
        let new = NewClone::with(&files);
        let script = new.clone.join("twin.bin");
        let linked = new.world.root.path().join("linked");
        fs::hard_link(&script, &linked).unwrap();
        for (_, bytes) in &files {
            NewClone::put(&new.earlier, bytes);
        }
        assert_eq!(new.supply(), [""; 0]);
        for (name, bytes) in &files {
            assert!(new.read(name) == *bytes, "{name}");
            let mode = fs::metadata(new.clone.join(name)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o111, 0, "{name}");
        }
        assert_eq!(new.status(), "");
        let linked = fs::read_to_string(linked).unwrap();
        assert_eq!(linked, text_of(&pointer_to(&large)), "another name of it");
        // A git without a filter stages nothing either.
        git(&new.clone, &["add", "-A"]);
        assert_eq!(git(&new.clone, &["status", "--porcelain"]), "");
    }

    #[test]
    fn an_executable_file_stays_one_and_an_empty_content_arrives() {
        let new = NewClone::with(&[("tool.bin", b"a tool\n"), ("empty.bin", b"")]);
        git(&new.clone, &["update-index", "--chmod=+x", "tool.bin"]);
        git(&new.clone, &["commit", "-qm", "executable"]);
        fs::remove_file(new.clone.join("tool.bin")).unwrap();
        git(&new.clone, &["checkout", "--", "tool.bin"]);
        NewClone::put(&new.earlier, b"a tool\n");
        NewClone::put(&new.earlier, b"");
        assert_eq!(new.supply(), [""; 0]);
        assert_eq!(new.read("tool.bin"), b"a tool\n");
        assert_eq!(new.read("empty.bin"), b"");
        let mode = fs::metadata(new.clone.join("tool.bin"))
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o111, 0o111);
        assert!(!new.status().contains("tool.bin"), "{}", new.status());
    }

    #[test]
    fn only_a_pointer_in_lfs_is_replaced() {
        let new = NewClone::with(&[("img.bin", b"an image\n"), ("gone.bin", b"gone\n")]);
        let text = text_of(&pointer_to(b"an image\n"));
        write(&new.clone, "notes.txt", &text);
        write(&new.clone, "untracked.bin", &text);
        git(&new.clone, &["add", "notes.txt"]);
        fs::write(new.clone.join("img.bin"), "the agent's\n").unwrap();
        fs::remove_file(new.clone.join("gone.bin")).unwrap();
        for bytes in [b"an image\n".as_slice(), b"gone\n"] {
            NewClone::put(&new.earlier, bytes);
        }
        assert_eq!(new.supply(), [""; 0]);
        assert_eq!(new.read("img.bin"), b"the agent's\n");
        for name in ["notes.txt", "untracked.bin"] {
            assert_eq!(new.read(name), text.as_bytes(), "{name}");
        }
        assert!(!new.clone.join("gone.bin").exists());
    }

    /// What is wrong with an object of `b"an image\n"`, and the reason not to take it.
    const BAD_OBJECTS: [(&str, &str); 4] = [
        ("other bytes", "the file found for it has other bytes"),
        (
            "another size",
            "the file found for it has 13 byte(s), and the pointer says 9",
        ),
        ("a link", "it is a link"),
        ("a pipe", "not a regular file"),
    ];

    /// Make the object at `at` a bad one. `owners` is a place for a file that a link leads to.
    fn make_bad(kind: &str, at: &Path, owners: &Path) {
        match kind {
            "other bytes" => fs::write(at, "an imagE\n").unwrap(),
            "another size" => fs::write(at, "an image\nmore").unwrap(),
            "a link" => {
                fs::rename(at, owners).unwrap();
                symlink(owners, at).unwrap();
            }
            _ => {
                fs::remove_file(at).unwrap();
                let args = [at.as_os_str().to_owned()];
                let made = run_bounded("mkfifo", &args, None, &[], Duration::from_secs(60));
                assert!(made.unwrap().status.success());
            }
        }
    }

    #[test]
    fn a_bad_object_of_an_earlier_clone_is_not_taken() {
        for (kind, reason) in BAD_OBJECTS {
            let new = NewClone::with(&[("img.bin", b"an image\n")]);
            let at = NewClone::put(&new.earlier, b"an image\n");
            make_bad(kind, &at, &new.world.root.path().join("owners"));
            let said = new.supply();
            assert_eq!(said.len(), 1, "{kind}: {said:?}");
            assert!(said[0].contains("(img.bin)"), "{kind}: {said:?}");
            assert!(said[0].contains(reason), "{kind}: {said:?}");
            assert!(new.is_pointer_to("img.bin", b"an image\n"), "{kind}");
            assert!(!new.has_object(b"an image\n"), "{kind}");
            assert_eq!(new.temporary(), 0, "{kind}");

            NewClone::put(&new.world.project, b"an image\n");
            assert_eq!(new.supply(), [""; 0], "{kind}");
            assert_eq!(new.read("img.bin"), b"an image\n", "{kind}");
        }
    }

    #[test]
    fn a_bad_object_of_the_project_is_not_taken() {
        for (kind, reason) in BAD_OBJECTS {
            if kind == "a link" {
                // The owner's git-lfs follows one too.
                continue;
            }
            let new = NewClone::with(&[("img.bin", b"an image\n")]);
            let at = NewClone::put(&new.world.project, b"an image\n");
            make_bad(kind, &at, &new.world.root.path().join("owners"));
            let said = new.supply();
            assert!(said[0].contains(reason), "{kind}: {said:?}");
            assert!(new.is_pointer_to("img.bin", b"an image\n"), "{kind}");
        }
    }

    #[test]
    fn nothing_is_written_behind_a_link_in_the_new_clone() {
        let left = "the LFS file in/deep/img.bin of the new clone was left as it is: ";
        // git does not even run where the whole folder leads elsewhere.
        let whole = "git ls-files failed: .git/lfs in the clone is a link to ";
        let not_put = "(in/deep/img.bin) was not put into the new clone: ";
        for (place, named) in [
            ("in", left),
            ("in/deep", left),
            (".git/lfs", whole),
            (".git/lfs/tmp", not_put),
            (".git/lfs/objects", not_put),
        ] {
            let new = NewClone::with(&[("in/deep/img.bin", b"an image\n")]);
            NewClone::put(&new.earlier, b"an image\n");
            let elsewhere = new.world.root.path().join("elsewhere");
            let at = new.clone.join(place);
            if at.exists() {
                fs::rename(&at, &elsewhere).unwrap();
            } else {
                fs::create_dir(&elsewhere).unwrap();
                fs::create_dir_all(at.parent().unwrap()).unwrap();
            }
            symlink(&elsewhere, &at).unwrap();
            let count = |root: &Path| fs::read_dir(root).unwrap().count();
            let before = count(&elsewhere);
            let said = new.supply();
            assert_eq!(said.len(), 1, "{place}: {said:?}");
            assert!(said[0].contains(named), "{place}: {said:?}");
            assert!(new.is_pointer_to("in/deep/img.bin", b"an image\n"));
            assert_eq!(count(&elsewhere), before, "{place}");
        }
    }

    #[test]
    fn a_name_that_leads_out_of_the_working_tree_is_refused() {
        for name in [
            "/a", "a//b", "../a", "a/../b", "./a", ".git/a", "a/.GiT/b", "a/", "",
        ] {
            assert!(place_of(name).is_err(), "{name}");
        }
        let odd = [("a", 0), ("a/b.git/.gitx", 2), (" /...", 1), ("-c", 0)];
        for (name, folders) in odd {
            assert_eq!(place_of(name).unwrap().0.len(), folders, "{name}");
        }
    }

    #[test]
    fn a_filter_gives_contents_unless_it_is_told_to_skip() {
        let (process, smudge) = ("git-lfs filter-process", "git-lfs smudge -- %f");
        let skipping = (
            "git-lfs filter-process --skip",
            "git-lfs smudge --skip -- %f",
        );
        for (process, smudge, expected) in [
            (None, None, false),
            (Some(process), None, true),
            (Some(process), Some(skipping.1), true),
            (None, Some(smudge), true),
            (None, Some(""), false),
            (Some(""), Some(smudge), false),
            (Some(skipping.0), Some(smudge), false),
            (None, Some(skipping.1), false),
            (Some("x --skipped"), None, true),
        ] {
            let gives = gives_contents(process, smudge, "");
            assert_eq!(gives, expected, "{process:?} {smudge:?}");
        }
        for (skip, expected) in [
            ("1", false),
            ("True", false),
            ("t", false),
            ("ON", false),
            ("yes", false),
            ("0", true),
            ("false", true),
            ("2", true),
        ] {
            assert_eq!(
                gives_contents(Some(process), None, skip),
                expected,
                "{skip}"
            );
        }
    }

    #[test]
    fn the_filter_is_the_one_git_has_in_the_clone() {
        let world = World::new();
        let clone = world.dead_run(RUN);
        let sets = |process: &str| git(&clone, &["config", "filter.lfs.process", process]);
        for (process, expected) in [("x", true), ("x --skip", false), ("", false)] {
            sets(process);
            assert_eq!(host_fills(&clone), Ok(expected), "{process}");
        }
        assert!(stops::failing(|c| c == "config", || host_fills(&clone)).is_err());
        sets("x");
        let config = clone.join(".git/config");
        let broken = fs::read_to_string(&config).unwrap() + "[broken\n";
        fs::write(config, broken).unwrap();
        let why = host_fills(&clone).expect_err("git cannot read its configuration");
        assert!(why.contains("git config failed: "), "{why}");
    }

    /// Plain git in `dir`, with its own configuration and hooks. It may fail: the filters are no
    /// real ones.
    fn plain_git(dir: &Path, args: &[&str]) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let env = [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ];
        let ended = run_bounded("git", &args, Some(dir), &env, Duration::from_secs(60));
        assert!(ended.is_some(), "git {args:?}");
    }

    #[test]
    fn no_program_that_the_clone_names_is_started() {
        let new = NewClone::with(&[("img.bin", b"an image\n")]);
        let (clone, base) = (&new.clone, new.world.main());
        write(
            clone,
            ".gitattributes",
            "*.bin filter=lfs -text\n*.txt filter=other\n",
        );
        write(clone, "img.bin", &text_of(&pointer_to(b"another\n")));
        commit(clone, "a.txt", "changed\n");
        let head = git(clone, &["rev-parse", "HEAD"]);
        git(clone, &["switch", "-q", "--detach", &base]);
        let marks = new.world.root.path().join("marks");
        fs::create_dir(&marks).unwrap();
        let leaves = |name: &str| format!("touch '{}/{name}'; cat", marks.display());
        for key in [
            "filter.lfs.clean",
            "filter.lfs.smudge",
            "filter.lfs.process",
            "filter.other.clean",
            "filter.other.smudge",
            "core.fsmonitor",
        ] {
            git(clone, &["config", key, &leaves(key)]);
        }
        let hook = clone.join(".git/hooks/post-checkout");
        write(
            clone,
            ".git/hooks/post-checkout",
            &format!("#!/bin/sh\n{}\n", leaves("hook")),
        );
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        NewClone::put(&new.earlier, b"another\n");
        let copy = new.world.root.path().join("copy");
        let args = ["-a".into(), clone.into(), copy.clone().into()];
        let copied = run_bounded("cp", &args, None, &[], Duration::from_secs(60));
        assert!(copied.unwrap().status.success());

        fs::write(clone.join("img.bin"), "an image\n").unwrap();
        assert_eq!(as_pointers(clone), Ok(()));
        let args = ["switch", "--quiet", "-c", "next", &head];
        let switched = push::git_in_clone(clone, &args, push::GIT_QUICK);
        assert!(switched.success, "{}", switched.last_error);
        assert_eq!(new.supply(), [""; 0]);
        assert_eq!(new.read("img.bin"), b"another\n");
        assert_eq!(new.status(), "");
        let ran = || {
            let marks = fs::read_dir(&marks).unwrap();
            let name = |mark: fs::DirEntry| mark.file_name().into_string().unwrap();
            let mut marks: Vec<String> = marks.map(|mark| name(mark.unwrap())).collect();
            marks.sort();
            marks
        };
        assert_eq!(ran(), [""; 0]);

        // The control: a git that reads the configuration starts every one of them.
        plain_git(&copy, &["switch", "-q", "-f", "-c", "next", &head]);
        plain_git(&copy, &["config", "--unset", "filter.lfs.process"]);
        plain_git(&copy, &["switch", "-q", "-f", "--detach", &base]);
        plain_git(&copy, &["switch", "-q", "-f", "next"]);
        for name in ["img.bin", "a.txt"] {
            fs::write(copy.join(name), "x").unwrap();
        }
        plain_git(&copy, &["add", "-A"]);
        let all = [
            "core.fsmonitor",
            "filter.lfs.clean",
            "filter.lfs.process",
            "filter.lfs.smudge",
            "filter.other.clean",
            "filter.other.smudge",
            "hook",
        ];
        assert_eq!(ran(), all, "the control");
    }

    #[test]
    fn without_contents_only_an_object_the_project_lacks_is_brought() {
        let named = |name: &'static str| (name, name.as_bytes());
        let files = ["both.bin", "earlier.bin", "nobody.bin", "project.bin"].map(named);
        let new = NewClone::with(&files);
        for name in ["both.bin", "project.bin"] {
            NewClone::put(&new.world.project, name.as_bytes());
        }
        for name in ["both.bin", "earlier.bin"] {
            NewClone::put(&new.earlier, name.as_bytes());
        }
        for _ in 0..2 {
            assert_eq!(new.supply_with(false, &|| None), [""; 0]);
            for (name, bytes) in &files {
                assert!(new.is_pointer_to(name, bytes), "{name}");
                assert_eq!(new.has_object(bytes), *name == "earlier.bin", "{name}");
            }
            assert_eq!(new.status(), "");
        }
        let at = NewClone::put(&new.earlier, b"nobody.bin");
        make_bad("another size", &at, &at);
        let said = new.supply_with(false, &|| None);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0]
            .contains("(nobody.bin) was not put into the new clone: the file found for it has"));
    }

    #[test]
    fn a_few_missing_objects_are_named_and_the_rest_counted() {
        let names = ["1.bin", "2\n.bin", "3.bin", "4.bin", "5.bin"];
        let new = NewClone::with(&names.map(|name| (name, name.as_bytes())));
        let said = new.supply();
        assert_eq!(said.len(), 4, "{said:?}");
        let id = pointer_to(b"1.bin").id;
        let first = format!(
            "LFS object {id} (1.bin) was not put into the new clone: neither the project nor an \
             earlier clone of this work has it, so the file there is its pointer"
        );
        assert_eq!(said[0], first);
        assert!(said[1].contains("(2 .bin)"), "{said:?}");
        let rest = "2 more LFS object(s) were not put into the new clone";
        assert_eq!(said[3], rest);
    }

    #[test]
    fn a_stop_during_a_copy_leaves_the_pointer_and_what_was_written() {
        let large = vec![7; 5_000_000];
        for source in ["earlier", "clone"] {
            let new = NewClone::with(&[("a.bin", b"first\n"), ("b.bin", &large)]);
            let root = if source == "clone" {
                &new.clone
            } else {
                &new.earlier
            };
            NewClone::put(root, b"first\n");
            NewClone::put(root, &large);
            let stop = || {
                let is_second = new.read("a.bin") == b"first\n";
                (is_second && new.temporary() > 0).then_some(StopKind::Hard)
            };
            assert_eq!(new.supply_with(true, &stop), [""; 0], "{source}");
            assert_eq!(new.read("a.bin"), b"first\n", "{source}");
            assert!(new.is_pointer_to("b.bin", &large), "{source}");
            assert_eq!(new.temporary(), 0, "{source}");
            assert_eq!(new.status(), "", "{source}");
        }
    }

    #[test]
    fn the_end_of_the_time_says_how_many_files_are_left() {
        let new = NewClone::with(&[("a.bin", b"a\n"), ("b.bin", b"b\n")]);
        NewClone::put(&new.earlier, b"a\n");
        LESS_TIME.set(Some(Duration::ZERO));
        let said = [true, false].map(|contents| new.supply_with(contents, &|| None));
        LESS_TIME.set(None);
        let line = "2 LFS file(s) of the new clone were not looked at: the time for them, 10 \
                    minutes, was over";
        assert_eq!(said[0], [line]);
        // Nothing is read for an object that is not there.
        assert_eq!(said[1], [line]);
        assert!(new.is_pointer_to("a.bin", b"a\n"));
    }

    #[test]
    fn what_cannot_be_looked_at_is_said() {
        for command in ["ls-files", "config", "status"] {
            let new = NewClone::with(&[("img.bin", b"an image\n")]);
            NewClone::put(&new.earlier, b"an image\n");
            let said = stops::failing(move |c| c == command, || new.supply());
            let line = format!("the LFS files of the new clone were not looked at: git {command} ");
            assert_eq!(said.len(), 1, "{said:?}");
            assert!(said[0].starts_with(&line), "{said:?}");
        }
        let new = NewClone::with(&[("img.bin", b"an image\n")]);
        let fails = || stops::failing(|c| c == "ls-files", || as_pointers(&new.clone));
        assert!(fails().is_err());
    }

    #[test]
    fn a_git_that_does_not_take_the_contents_for_unchanged_is_said() {
        let new = NewClone::with(&[("img.bin", b"an image\n")]);
        NewClone::put(&new.earlier, b"an image\n");
        let said = stops::failing(|c| c == "update-index", || new.supply());
        let line = "git may show 1 LFS file(s) of the new clone as changed: git update-index ";
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with(line), "{said:?}");
        assert_eq!(new.read("img.bin"), b"an image\n");
    }

    /// Other systems do not store such a name.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_no_text_is_named_and_left_alone() {
        use std::os::unix::ffi::OsStrExt;
        let new = NewClone::with(&[("img.bin", b"an image\n")]);
        NewClone::put(&new.earlier, b"an image\n");
        let odd = new.clone.join(std::ffi::OsStr::from_bytes(b"\xff.bin"));
        let text = text_of(&pointer_to(b"an image\n"));
        fs::write(&odd, &text).unwrap();
        git(&new.clone, &["add", "-A"]);
        git(&new.clone, &["commit", "-qm", "odd"]);
        let said = new.supply();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("its name is not valid UTF-8"), "{said:?}");
        assert_eq!(fs::read_to_string(odd).unwrap(), text);
        assert_eq!(new.read("img.bin"), b"an image\n");
    }
}
