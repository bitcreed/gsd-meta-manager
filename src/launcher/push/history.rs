//! The credential scan of what a push adds: every commit and every blob the remote
//! would receive, not only the files of the tip.
//!
//! The tip scan of [`super::push_tip`] reads the final tree. A push also sends the
//! commits before it, so a credential that a later commit removed again would leave
//! with them. This scan lists every object reachable from the tip that the remote does
//! not have, and runs the same matcher over each whole object, and over the path of every
//! file those commits add.
//!
//! * What the remote has is what it named in this push and the mirror holds
//!   ([`super::remote`]), given by commit id. Nothing else narrows the scan, no ref of
//!   the mirror either, so it does not matter who made a commit, or in which run.
//! * It reads the launcher-owned mirror only, never the checkout, with the host's git
//!   configuration off.
//! * Paths are stored in trees, which are not read themselves. A name counts as added when
//!   no parent of the commit has it, also for a content the remote has.
//! * It matches whole objects, never diff text: the prefix of each diff line would
//!   break the rule for a key that spans lines.
//! * An object it declines to read is counted in the report. A git call that fails is
//!   an error, never a clean result.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{git_mirror_files, git_mirror_only, is_hex_sha, GitRun, GIT_FETCH, GIT_QUICK};
use crate::envelope::scan::{printable, scan_object, ScanLimits, ScanReport, SkipReason};
use crate::journal::redact::credential_alternation;

/// How many blobs with a finding get their commit looked up. Each lookup walks the
/// added commits once more; past this the blob id has to do.
const MAX_COMMIT_LOOKUPS: usize = 20;

/// How many characters of an object id a label shows.
const SHORT_ID_CHARS: usize = 12;

/// One object chosen for reading.
struct Picked {
    id: String,
    is_commit: bool,
    size: u64,
    /// The path the listing gave a blob, fit for a report ([`path_for_report`]).
    path: String,
}

impl Picked {
    fn kind(&self) -> &'static str {
        if self.is_commit {
            "commit"
        } else {
            "blob"
        }
    }

    /// What a report calls the object. For a blob it is the blob's id; a finding gets
    /// the id of the commit that added it ([`name_the_commits`]).
    fn label(&self) -> PathBuf {
        label(
            &self.id,
            if self.is_commit {
                "(commit message)"
            } else {
                &self.path
            },
        )
    }
}

/// `path` as a report may show it: without what the credential rules match in it, and
/// printable. The replacement comes first and on the path alone, because in the text around
/// it a rule could take an ordinary name for a part of a credential.
pub(super) fn path_for_report(path: &str) -> String {
    printable(&credential_alternation().replace_all(path, "[REDACTED:credential]"))
}

fn label(id: &str, what: &str) -> PathBuf {
    let short: String = id.chars().take(SHORT_ID_CHARS).collect();
    PathBuf::from(format!("{short}:{what}"))
}

/// Scan every commit and blob reachable from `tip` that is not reachable from one of
/// `known`, and the paths these commits add. `known` are ids the remote named and the
/// mirror holds.
///
/// `own_work_after` only sets the order: what was added after that commit is read before
/// the older history, so the budget goes to it first. A commit the mirror does not have
/// changes nothing. `temp_dir` is a private directory for unnamed temporary files.
///
/// The total budget is applied to the sizes before anything is read, so binary objects
/// count toward it here.
pub(super) fn scan_commits(
    mirror: &Path,
    tip: &str,
    own_work_after: Option<&str>,
    known: &[String],
    limits: ScanLimits,
    temp_dir: &Path,
) -> Result<ScanReport, String> {
    let added = range(tip, known);
    let mut report = ScanReport::default();
    let mut plan = Plan::new(limits);
    if let Some(start) = own_work_after.filter(|sha| mirror_has(mirror, sha)) {
        let mut own_work = added.clone();
        own_work.push(format!("^{start}"));
        let listed = list_objects(mirror, &own_work, temp_dir)?;
        plan.pick(listed, true, &mut report)?;
    }
    // The whole range, whatever was listed before: the order decides nothing else.
    let listed = list_objects(mirror, &added, temp_dir)?;
    plan.pick(listed, false, &mut report)?;
    let hits = read_objects(mirror, &plan.picked, temp_dir, &mut report)?;
    name_the_commits(mirror, &added, &hits, temp_dir, &mut report);
    scan_names(mirror, &added, temp_dir, &mut report)?;
    report.sort();
    Ok(report)
}

/// The revisions that select what is reachable from `tip` and from none of `known`, as
/// git reads them from its stdin. A remote can have more refs than fit on a command line.
fn range(tip: &str, known: &[String]) -> Vec<String> {
    let mut range = vec![tip.to_owned()];
    range.extend(known.iter().map(|id| format!("^{id}")));
    range
}

/// Whether `commit` is reachable from one of `from`. An `Err` when git could not say, also
/// because the mirror does not have `commit`.
pub(super) fn is_reached(
    mirror: &Path,
    commit: &str,
    from: &[String],
    temp_dir: &Path,
) -> Result<bool, String> {
    const STEP: &str = "look for a commit in what the remote has";
    if !is_hex_sha(commit) {
        return Err(format!("{STEP}: it is not a commit id"));
    }
    if from.is_empty() {
        return Ok(false);
    }
    let mut left = run_into_temp(
        mirror,
        &["rev-list", "--max-count=1", "--stdin"],
        Some(lines_file(temp_dir, range(commit, from))?),
        temp_dir,
        STEP,
    )?;
    let mut text = String::new();
    left.read_to_string(&mut text)
        .map_err(|e| format!("{STEP}: {e}"))?;
    Ok(text.is_empty())
}

/// Whether `sha` is a commit of the mirror.
fn mirror_has(mirror: &Path, sha: &str) -> bool {
    let commit = format!("{sha}^{{commit}}");
    is_hex_sha(sha) && mirror_git(mirror, &["cat-file", "-e", &commit], GIT_QUICK).success
}

/// List the objects of `range`, one `<type> <id> <size> <path>` line each.
fn list_objects(mirror: &Path, range: &[String], temp_dir: &Path) -> Result<File, String> {
    let listed = run_into_temp(
        mirror,
        &["rev-list", "--objects", "--stdin"],
        Some(lines_file(temp_dir, range)?),
        temp_dir,
        "list the added objects",
    )?;
    run_into_temp(
        mirror,
        &[
            "cat-file",
            "--batch-check=%(objecttype) %(objectname) %(objectsize) %(rest)",
        ],
        Some(listed),
        temp_dir,
        "size the added objects",
    )
}

/// The objects to read, under one budget over every list.
struct Plan {
    limits: ScanLimits,
    picked: Vec<Picked>,
    /// The bytes of the picked objects.
    planned: u64,
    /// The commits and blobs of the lists a later one can repeat.
    listed: HashSet<String>,
}

impl Plan {
    fn new(limits: ScanLimits) -> Plan {
        Plan {
            limits,
            picked: Vec::new(),
            planned: 0,
            listed: HashSet::new(),
        }
    }

    /// Choose from a list of [`list_objects`] the objects to read, in its order. What the
    /// limits leave out goes into the report; trees are neither read nor counted, and an
    /// object of an earlier list is passed over. `more_follow` says that another list
    /// comes after this one.
    fn pick(
        &mut self,
        list: impl Read,
        more_follow: bool,
        report: &mut ScanReport,
    ) -> Result<(), String> {
        let mut reader = BufReader::new(list);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader
                .read_until(b'\n', &mut line)
                .map_err(|e| format!("read the list of added objects: {e}"))?;
            if read == 0 {
                return Ok(());
            }
            let text = String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(&line));
            let mut fields = text.splitn(4, ' ');
            let (kind, id) = (
                fields.next().unwrap_or_default(),
                fields.next().unwrap_or_default(),
            );
            if is_hex_sha(kind) && id == "missing" {
                if self.is_new(kind, more_follow) {
                    report.skip(label(kind, "(object)"), missing());
                }
                continue;
            }
            let is_commit = match kind {
                "commit" => true,
                "blob" => false,
                "tree" => continue,
                _ => return Err("the list of added objects has an unknown line".to_owned()),
            };
            let size = fields.next().and_then(|size| size.parse::<u64>().ok());
            let (true, Some(size)) = (is_hex_sha(id), size) else {
                return Err("the list of added objects has an unknown line".to_owned());
            };
            if !self.is_new(id, more_follow) {
                continue;
            }
            let object = Picked {
                id: id.to_owned(),
                is_commit,
                size,
                path: path_for_report(fields.next().unwrap_or_default()),
            };
            match self.limits.declines(self.planned, size) {
                Some(reason) => report.skip(object.label(), reason),
                None => {
                    self.planned += size;
                    self.picked.push(object);
                }
            }
        }
    }

    /// Whether no earlier list had `id`. Remembers it when another list follows; within
    /// one list git names an object once.
    fn is_new(&mut self, id: &str, more_follow: bool) -> bool {
        if more_follow {
            self.listed.insert(id.to_owned())
        } else {
            !self.listed.contains(id)
        }
    }
}

/// Read the chosen objects and match each one whole. Returns, for every blob with a
/// finding, the blob and the range of its findings in the report.
fn read_objects<'a>(
    mirror: &Path,
    picked: &'a [Picked],
    temp_dir: &Path,
    report: &mut ScanReport,
) -> Result<Vec<(&'a Picked, Range<usize>)>, String> {
    let bodies = run_into_temp(
        mirror,
        &["cat-file", "--batch"],
        Some(lines_file(temp_dir, picked.iter().map(|o| &o.id))?),
        temp_dir,
        "read the added objects",
    )?;

    match_bodies(BufReader::new(bodies), picked, report)
}

/// [`read_objects`] on the output of `git cat-file --batch` for `picked`.
fn match_bodies<'a>(
    mut reader: impl BufRead,
    picked: &'a [Picked],
    report: &mut ScanReport,
) -> Result<Vec<(&'a Picked, Range<usize>)>, String> {
    let mut hits = Vec::new();
    for object in picked {
        let mut header = String::new();
        reader
            .read_line(&mut header)
            .map_err(|e| format!("read an added object: {e}"))?;
        let header = header.trim_end();
        if header == format!("{} missing", object.id) {
            report.skip(object.label(), missing());
            continue;
        }
        if header != format!("{} {} {}", object.id, object.kind(), object.size) {
            return Err(format!("git did not return the object {}", object.id));
        }
        // The size passed the per-object limit, so this allocation is bounded.
        let mut bytes = Vec::new();
        let read = reader
            .by_ref()
            .take(object.size)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("read the object {}: {e}", object.id))?;
        let mut end = [0u8; 1];
        if read as u64 != object.size || reader.read_exact(&mut end).is_err() || end != *b"\n" {
            return Err(format!("git returned only a part of {}", object.id));
        }
        let before = report.findings.len();
        scan_object(report, object.label(), &bytes);
        if report.findings.len() > before && !object.is_commit {
            hits.push((object, before..report.findings.len()));
        }
    }
    Ok(hits)
}

/// Relabel the findings of the first [`MAX_COMMIT_LOOKUPS`] blobs with the commit that
/// added each. A failed lookup keeps the blob id and ends the lookups.
fn name_the_commits(
    mirror: &Path,
    range: &[String],
    hits: &[(&Picked, Range<usize>)],
    temp_dir: &Path,
    report: &mut ScanReport,
) {
    for (blob, findings) in hits.iter().take(MAX_COMMIT_LOOKUPS) {
        let find = format!("--find-object={}", blob.id);
        let args = [
            "log",
            "--stdin",
            "--no-ext-diff",
            "--no-textconv",
            "-m",
            "--root",
            "--format=%H",
            &find,
        ];
        let commits = lines_file(temp_dir, range).and_then(|range| {
            run_into_temp(mirror, &args, Some(range), temp_dir, "look up a commit")
        });
        // Newest first: the last line is the commit that added the blob.
        let Some(commit) = commits.ok().and_then(last_line) else {
            return;
        };
        if !is_hex_sha(&commit) {
            return;
        }
        for finding in &mut report.findings[findings.clone()] {
            finding.path = label(&commit, &blob.path);
        }
    }
}

/// What precedes the commit id in the list of added names. No path in a commit begins with
/// a slash.
const COMMIT_MARK: &[u8] = b"//";

/// Match the path of every file the commits of `range` add. A finding names the oldest of
/// these commits that added the path.
///
/// For a merge (`-c`) that is a path none of its parents has: what came in from one of them
/// is listed there, or the remote has it. Without `--no-renames` a new name for an old
/// content would be left out.
fn scan_names(
    mirror: &Path,
    range: &[String],
    temp_dir: &Path,
    report: &mut ScanReport,
) -> Result<(), String> {
    let listed = run_into_temp(
        mirror,
        &[
            "log",
            "--stdin",
            "--topo-order",
            "--reverse",
            "-c",
            "--root",
            "--no-renames",
            "--diff-filter=A",
            "--name-only",
            "-z",
            "--format=//%H",
        ],
        Some(lines_file(temp_dir, range)?),
        temp_dir,
        "list the added names",
    )?;
    match_names(BufReader::new(listed), report)
}

/// [`scan_names`] on the output of git: for each commit [`COMMIT_MARK`] and its id, then
/// the paths it adds, each entry ending in NUL.
fn match_names(mut reader: impl BufRead, report: &mut ScanReport) -> Result<(), String> {
    let unknown = || "the list of added names has an unknown entry".to_owned();
    // Of its own, because a name is not an object that was read.
    let mut names = ScanReport::default();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut commit: Option<String> = None;
    let mut after_commit = false;
    let mut entry = Vec::new();
    loop {
        entry.clear();
        let read = reader
            .read_until(0, &mut entry)
            .map_err(|e| format!("read the list of added names: {e}"))?;
        if read == 0 {
            break;
        }
        let mut name = entry.strip_suffix(b"\0").ok_or_else(unknown)?;
        if let Some(id) = name.strip_prefix(COMMIT_MARK) {
            let id = String::from_utf8_lossy(id).into_owned();
            if !is_hex_sha(&id) {
                return Err(unknown());
            }
            commit = Some(id);
            after_commit = true;
            continue;
        }
        let commit = commit.as_deref().ok_or_else(unknown)?;
        // git sets the names off from the commit: with a line feed before the first one, for
        // a merge with an empty entry.
        if std::mem::take(&mut after_commit) {
            if name.is_empty() {
                continue;
            }
            name = name.strip_prefix(b"\n").unwrap_or(name);
        }
        if name.is_empty() {
            return Err(unknown());
        }
        if seen.insert(name.to_vec()) {
            let shown = path_for_report(&String::from_utf8_lossy(name));
            let label = label(commit, &format!("(file name) {shown}"));
            scan_object(&mut names, label, name);
        }
    }
    report
        .findings
        .extend(names.findings.into_iter().map(|mut finding| {
            finding.line = 0;
            finding
        }));
    Ok(())
}

/// The last line of `file`, `None` when it is empty or cannot be read to its end.
fn last_line(file: File) -> Option<String> {
    let lines: Result<Vec<String>, _> = BufReader::new(file).lines().collect();
    lines.ok()?.pop()
}

fn missing() -> SkipReason {
    SkipReason::Unreadable {
        detail: "the object is missing".to_owned(),
    }
}

/// `git --git-dir <mirror> <args...>` with the host's git configuration off.
fn mirror_git(mirror: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("--git-dir"), mirror.as_os_str().to_owned()];
    full.extend(args.iter().map(OsString::from));
    git_mirror_only(full, budget)
}

fn temp_file(dir: &Path) -> Result<File, String> {
    tempfile::tempfile_in(dir).map_err(|e| format!("create a temporary file: {e}"))
}

/// A temporary file with one line for each of `lines`, rewound for reading.
pub(super) fn lines_file(
    dir: &Path,
    lines: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<File, String> {
    let mut text = String::new();
    for line in lines {
        text.push_str(line.as_ref());
        text.push('\n');
    }
    let mut file = temp_file(dir)?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.seek(SeekFrom::Start(0)).map(drop))
        .map_err(|e| format!("write a list for git: {e}"))?;
    Ok(file)
}

/// Run git against the mirror with its stdout in a temporary file, rewound for reading.
pub(super) fn run_into_temp(
    mirror: &Path,
    args: &[&str],
    input: Option<File>,
    temp_dir: &Path,
    step: &str,
) -> Result<File, String> {
    let mut out = temp_file(temp_dir)?;
    let sink = out
        .try_clone()
        .map_err(|e| format!("create a temporary file: {e}"))?;
    let run = git_mirror_files(mirror, args, input, sink, GIT_FETCH);
    if !run.success {
        return Err(format!("{step}: {}", run.last_error));
    }
    out.seek(SeekFrom::Start(0))
        .map_err(|e| format!("{step}: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{git_in, remote::REMOTE_REFS};
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    /// A repository whose own `.git` stands in for the mirror, and the ids its remote
    /// named.
    struct Repo(tempfile::TempDir, RefCell<Vec<String>>);

    impl Repo {
        fn new() -> Repo {
            let repo = Repo(tempfile::tempdir().expect("repo"), RefCell::default());
            repo.git(&["init", "--quiet", "-b", "work"]);
            repo.git(&["config", "user.name", "t"]);
            repo.git(&["config", "user.email", "t@example.invalid"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let run = git_in(self.0.path(), args, GIT_QUICK);
            assert!(run.success, "git {args:?}: {}", run.last_error);
            run.stdout
        }

        /// Write `files`, commit everything and return the commit id.
        fn commit(&self, message: &str, files: &[(&str, &[u8])]) -> String {
            for (name, content) in files {
                fs::write(self.0.path().join(name), content).expect("file");
            }
            self.git(&["add", "-A"]);
            self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        /// The remote names `object`, and the mirror holds it.
        fn remote_has(&self, object: &str) {
            self.1.borrow_mut().push(object.to_owned());
        }

        fn scan(&self, tip: &str, limits: ScanLimits) -> ScanReport {
            self.try_scan(tip, None, limits).expect("scan")
        }

        fn try_scan(
            &self,
            tip: &str,
            own_work_after: Option<&str>,
            limits: ScanLimits,
        ) -> Result<ScanReport, String> {
            let temp = tempfile::tempdir().expect("temp");
            scan_commits(
                &self.0.path().join(".git"),
                tip,
                own_work_after,
                &self.1.borrow(),
                limits,
                temp.path(),
            )
        }
    }

    /// A key block, assembled here so this file holds no key shape.
    fn key() -> String {
        let kind = "PRIVATE KEY";
        format!("-----BEGIN RSA {kind}-----\nMIIBOgIBAAJB\nabcdefgh\n-----END RSA {kind}-----\n")
    }

    fn token() -> String {
        format!("ghp_{}", "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345")
    }

    fn labels(report: &ScanReport) -> Vec<String> {
        report
            .findings
            .iter()
            .map(|f| f.path.display().to_string())
            .collect()
    }

    #[test]
    fn a_key_that_a_later_commit_deletes_is_found_and_names_its_commit() {
        let repo = Repo::new();
        let base = repo.commit("base", &[("README", b"base\n")]);
        let adding = repo.commit("work", &[("my key.pem", key().as_bytes())]);
        repo.git(&["rm", "--quiet", "my key.pem"]);
        let tip = repo.commit("clean", &[]);
        repo.remote_has(&base);

        let report = repo.scan(&tip, ScanLimits::default());
        assert_eq!(labels(&report), [format!("{}:my key.pem", &adding[..12])]);
        assert_eq!(report.findings[0].rule, "pem");
        assert_eq!(report.findings[0].line, 1);
        assert!(!report.is_clean());
    }

    #[test]
    fn a_key_in_a_commit_message_is_found() {
        let repo = Repo::new();
        let base = repo.commit("base", &[]);
        let tip = repo.commit(&format!("use {}", token()), &[]);
        repo.remote_has(&base);
        let report = repo.scan(&tip, ScanLimits::default());
        assert_eq!(
            labels(&report),
            [format!("{}:(commit message)", &tip[..12])]
        );
    }

    #[test]
    fn excluded_commits_are_not_read_and_an_unknown_one_excludes_nothing() {
        let repo = Repo::new();
        let old = repo.commit("old", &[("old.txt", token().as_bytes())]);
        let pushed = repo.commit("pushed", &[("pushed.txt", (token() + "x").as_bytes())]);
        let tip = repo.commit("new", &[("new.txt", b"clean\n")]);

        // Naming a commit to start with excludes nothing, whether the mirror has it or not.
        let unknown = "1".repeat(40);
        for start in [None, Some(unknown.as_str()), Some(old.as_str()), Some(&tip)] {
            let everything = repo
                .try_scan(&tip, start, ScanLimits::default())
                .expect("scan");
            assert_eq!(
                everything.findings.len(),
                2,
                "everything reachable is read with {start:?}"
            );
        }
        // Nor does a ref the caller did not name, whatever a fetch stored it for.
        for name in ["refs/remotes/origin", &format!("{REMOTE_REFS}/heads")] {
            repo.git(&["update-ref", &format!("{name}/work"), &pushed]);
            assert_eq!(repo.scan(&tip, ScanLimits::default()).findings.len(), 2);
        }

        repo.remote_has(&old);
        assert_eq!(
            labels(&repo.scan(&tip, ScanLimits::default())),
            [format!("{}:pushed.txt", &pushed[..12])]
        );
        // Excluding both is excluding the later one.
        repo.remote_has(&pushed);
        assert!(repo.scan(&tip, ScanLimits::default()).is_clean());
    }

    #[test]
    fn commits_reachable_only_from_a_tag_of_the_remote_are_excluded() {
        let repo = Repo::new();
        let old = repo.commit("old", &[("old.txt", token().as_bytes())]);
        let tip = repo.commit("new", &[("new.txt", b"clean\n")]);
        repo.git(&["tag", "-a", "-m", "release", "v1", &old]);
        let tag = repo.git(&["rev-parse", "refs/tags/v1"]);
        assert_ne!(tag, old, "an annotated tag is an object of its own");
        // A tag need not lead to a commit.
        let blob = repo.git(&["rev-parse", &format!("{tip}:new.txt")]);

        let found = [format!("{}:old.txt", &old[..12])];
        assert_eq!(labels(&repo.scan(&tip, ScanLimits::default())), found);
        repo.remote_has(&blob);
        assert_eq!(labels(&repo.scan(&tip, ScanLimits::default())), found);
        repo.remote_has(&tag);
        assert!(repo.scan(&tip, ScanLimits::default()).is_clean());
    }

    #[test]
    fn the_budget_goes_to_the_runs_own_work_first() {
        let repo = Repo::new();
        repo.commit("older", &[("older.txt", &[b'o'; 3000])]);
        let start = repo.commit("start", &[("start.txt", &[b's'; 3000])]);
        let work = format!("{}\n{}\n", token(), "w".repeat(3000));
        let adding = repo.commit("work", &[("work.txt", work.as_bytes())]);
        let tip = repo.commit("more work", &[("more.txt", &[b'm'; 3000])]);
        // Either of the two files after the start still begins below the budget, and
        // both together use it up.
        let limits = ScanLimits {
            max_file_bytes: 10_000,
            max_total_bytes: 5000,
        };

        let report = repo.try_scan(&tip, Some(&start), limits).expect("scan");
        assert_eq!(labels(&report), [format!("{}:work.txt", &adding[..12])]);
        let left: Vec<String> = report
            .skipped
            .iter()
            .map(|(path, _)| path.display().to_string())
            .collect();
        assert_eq!(
            report.files_scanned, 4,
            "two commits and two files: {left:?}"
        );
        assert_eq!(report.skip_counts().over_budget, 4, "{left:?}");
        assert!(
            left.iter().any(|path| path.ends_with(":older.txt"))
                && left.iter().any(|path| path.ends_with(":start.txt")),
            "the older files are named as not scanned: {left:?}"
        );
    }

    #[test]
    fn an_object_in_both_lists_is_read_once() {
        let repo = Repo::new();
        let start = repo.commit("start", &[("start.txt", b"start\n")]);
        let tip = repo.commit(
            "work",
            &[("work.txt", b"work\n"), ("big.txt", &[b'b'; 3000])],
        );
        let limits = ScanLimits {
            max_file_bytes: 1000,
            ..ScanLimits::default()
        };
        let plain = repo.scan(&tip, limits);
        assert_eq!(plain.files_scanned, 4, "two commits and two files");
        assert_eq!(plain.skipped.len(), 1);
        let ordered = repo.try_scan(&tip, Some(&start), limits).expect("scan");
        assert_eq!(ordered.files_scanned, plain.files_scanned);
        assert_eq!(ordered.bytes_scanned, plain.bytes_scanned);
        assert_eq!(ordered.skipped, plain.skipped, "nor is it counted twice");
    }

    #[test]
    fn objects_left_unread_are_counted_by_reason() {
        let repo = Repo::new();
        let tip = repo.commit(
            "work",
            &[
                ("big.txt", &[b'a'; 4000]),
                ("bin.dat", b"head\0tail"),
                ("small.txt", b"small\n"),
            ],
        );
        let limits = ScanLimits {
            max_file_bytes: 1000,
            max_total_bytes: 100_000,
        };
        let counts = repo.scan(&tip, limits).skip_counts();
        assert_eq!(
            (counts.too_large, counts.binary, counts.over_budget),
            (1, 1, 0)
        );
        assert_eq!(counts.unreadable, 0);

        // The commit itself uses the budget up; the three files are past it.
        let limits = ScanLimits {
            max_total_bytes: 1,
            ..limits
        };
        let report = repo.scan(&tip, limits);
        assert_eq!(report.files_scanned, 1);
        assert_eq!(report.skip_counts().over_budget, 3);
        assert_eq!(report.skipped.len(), 3);
    }

    /// git exits 0 for such an object and says so in its place.
    #[test]
    fn a_missing_object_is_counted_as_unreadable() {
        let (listed, gone) = ("a".repeat(40), "b".repeat(40));
        let mut report = ScanReport::default();
        let mut plan = Plan::new(ScanLimits::default());
        let list = format!("blob {listed} 4 a.txt\n{gone} missing\n");
        plan.pick(list.as_bytes(), false, &mut report)
            .expect("list");
        assert_eq!(plan.picked.len(), 1);
        assert_eq!(report.skip_counts().unreadable, 1);

        let hits = match_bodies(
            format!("{listed} missing\n").as_bytes(),
            &plan.picked,
            &mut report,
        )
        .expect("bodies");
        assert!(hits.is_empty());
        assert_eq!(report.skip_counts().unreadable, 2);
        assert_eq!(report.files_scanned, 0);
    }

    #[test]
    fn a_body_that_is_not_all_there_is_an_error() {
        let id = "a".repeat(40);
        let picked = [Picked {
            id: id.clone(),
            is_commit: false,
            size: 10,
            path: "a.txt".to_owned(),
        }];
        let read = |body: &str| {
            let output = format!("{id} blob 10\n{body}");
            let mut report = ScanReport::default();
            match_bodies(output.as_bytes(), &picked, &mut report).map(|_| report.files_scanned)
        };
        assert_eq!(read("0123456789\n"), Ok(1));
        for part in ["", "0123", "0123456789", "0123456789x"] {
            let err = read(part).expect_err(part);
            assert!(err.contains("returned only a part of"), "{part:?}: {err}");
        }
    }

    /// The label of a finding in the name `shown`, added by `commit`.
    fn name_label(commit: &str, shown: &str) -> String {
        format!("{}:(file name) {shown}", &commit[..12])
    }

    const HIDDEN: &str = "[REDACTED:credential]";

    #[test]
    fn a_credential_in_an_added_name_is_found_where_no_content_is_new() {
        let repo = Repo::new();
        let base = repo.commit("base", &[("old", b"known\n"), ("empty", b"")]);
        repo.remote_has(&base);

        let renamed = format!("renamed-{}", token());
        repo.git(&["mv", "old", &renamed]);
        let renaming = repo.commit("rename", &[]);
        let empty = repo.commit("empty", &[(&format!("empty-{}", token()), b"")]);
        let folder = format!("folder-{}", token());
        fs::create_dir(repo.0.path().join(&folder)).expect("folder");
        let nested = repo.commit("folder", &[(&format!("{folder}/plain"), b"")]);
        let gone = format!("gone-{}", token());
        let adding = repo.commit("add", &[(&gone, b"")]);
        repo.git(&["rm", "--quiet", &gone]);
        repo.commit("remove", &[]);
        // Added once more: the finding stays with the first commit.
        let tip = repo.commit("again", &[(&gone, b"")]);

        let report = repo.scan(&tip, ScanLimits::default());
        let mut expected = [
            name_label(&renaming, &format!("renamed-{HIDDEN}")),
            name_label(&empty, &format!("empty-{HIDDEN}")),
            name_label(&nested, &format!("folder-{HIDDEN}/plain")),
            name_label(&adding, &format!("gone-{HIDDEN}")),
        ];
        expected.sort();
        assert_eq!(labels(&report), expected);
        assert!(report
            .findings
            .iter()
            .all(|f| (f.rule, f.line) == ("gh", 0)));
        assert_eq!(
            report.files_scanned, 6,
            "six commits, and no name is a file"
        );
        assert!(!report
            .render_as("commit credential scan", "objects")
            .contains(&token()));
    }

    #[test]
    fn a_merge_counts_only_with_the_names_it_adds_itself() {
        let repo = Repo::new();
        repo.commit("base", &[("base", b"")]);
        repo.git(&["checkout", "--quiet", "-b", "theirs"]);
        let known = format!("known-{}", token());
        let theirs = repo.commit("theirs", &[(&known, b"")]);
        repo.git(&["checkout", "--quiet", "work"]);
        repo.commit("ours", &[("ours", b"")]);
        repo.git(&["merge", "--quiet", "--no-commit", "theirs"]);
        let merge = repo.commit("merge", &[(&format!("evil-{}", token()), b"")]);
        let evil = name_label(&merge, &format!("evil-{HIDDEN}"));

        let mut both = [
            evil.clone(),
            name_label(&theirs, &format!("known-{HIDDEN}")),
        ];
        both.sort();
        assert_eq!(labels(&repo.scan(&merge, ScanLimits::default())), both);
        repo.remote_has(&theirs);
        assert_eq!(labels(&repo.scan(&merge, ScanLimits::default())), [evil]);
    }

    #[test]
    fn known_and_ordinary_names_are_no_finding() {
        let repo = Repo::new();
        let known = format!("known-{}", token());
        let base = repo.commit("base", &[(&known, b"one\n")]);
        repo.remote_has(&base);
        fs::create_dir(repo.0.path().join("a home-page")).expect("folder");
        let tip = repo.commit(
            "work",
            &[
                (&known, b"two\n"),
                ("id_rsa", b""),
                ("token.rs", b""),
                ("api_key.rs", b""),
                ("bearer-authentication.md", b""),
                ("task-list-with-a-long-name.md", b""),
                ("a home-page/\u{fc}ber uns.html", b""),
                ("\nline", b""),
            ],
        );
        let report = repo.scan(&tip, ScanLimits::default());
        assert!(report.is_clean(), "{:?}", labels(&report));
    }

    #[test]
    fn a_name_and_a_content_with_a_credential_are_two_findings_without_it() {
        let repo = Repo::new();
        let base = repo.commit("base", &[]);
        repo.remote_has(&base);
        let name = format!("{}.pem", token());
        let tip = repo.commit("work", &[(&name, key().as_bytes())]);
        let report = repo.scan(&tip, ScanLimits::default());
        let shown = format!("{HIDDEN}.pem");
        assert_eq!(
            labels(&report),
            [name_label(&tip, &shown), format!("{}:{shown}", &tip[..12])]
        );
    }

    #[test]
    fn a_list_of_names_that_is_not_understood_is_an_error() {
        let id = "a".repeat(40);
        let read = |list: &str| match_names(list.as_bytes(), &mut ScanReport::default());
        for good in [
            String::new(),
            format!("//{id}\0"),
            format!("//{id}\0\none\0two\0//{id}\0\0three\0"),
        ] {
            assert_eq!(read(&good), Ok(()), "{good:?}");
        }
        for bad in [
            "one\0".to_owned(),
            "//main\0".to_owned(),
            format!("//{id}"),
            format!("//{id}\0\none"),
            format!("//{id}\0\none\0\0two\0"),
        ] {
            assert!(read(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_commit_is_reached_only_when_git_says_so() {
        let repo = Repo::new();
        let old = repo.commit("old", &[("file", b"old\n")]);
        let new = repo.commit("new", &[("file", b"new\n")]);
        let blob = repo.git(&["rev-parse", &format!("{new}:file")]);
        let temp = tempfile::tempdir().expect("temp");
        let git_dir = repo.0.path().join(".git");
        let reached = |commit: &str, from: &[&String]| {
            let from: Vec<String> = from.iter().map(|id| (*id).clone()).collect();
            is_reached(&git_dir, commit, &from, temp.path())
        };
        assert_eq!(reached(&old, &[&blob, &new]), Ok(true));
        assert_eq!(reached(&new, &[&new]), Ok(true));
        assert_eq!(reached(&new, &[&old]), Ok(false));
        assert_eq!(reached(&new, &[&blob]), Ok(false));
        assert_eq!(reached(&new, &[]), Ok(false));
        let absent = "3".repeat(40);
        assert!(reached(&absent, &[&new]).is_err());
        assert!(reached(&old, &[&absent]).is_err());
        assert!(reached("--all", &[&new]).is_err());
    }

    #[test]
    fn a_failing_object_listing_is_an_error() {
        let repo = Repo::new();
        repo.commit("base", &[]);
        let absent = "2".repeat(40);
        let err = repo
            .try_scan(&absent, None, ScanLimits::default())
            .expect_err("no such tip");
        assert!(err.contains("list the added objects"), "{err}");
    }
}
