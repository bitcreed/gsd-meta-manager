//! The credential scan of what a push adds: every commit and every blob the remote
//! would receive, not only the files of the tip.
//!
//! The tip scan of [`super::push_tip`] reads the final tree. A push also sends the
//! commits before it, so a credential that a later commit removed again would leave
//! with them. This scan lists the objects between the commits known to be out of scope
//! and the tip, and runs the same matcher over each whole object.
//!
//! * It reads the launcher-owned mirror only, never the checkout, with the host's git
//!   configuration off.
//! * It matches whole objects, never diff text: the prefix of each diff line would
//!   break the rule for a key that spans lines.
//! * An object it declines to read is counted in the report. A git call that fails is
//!   an error, never a clean result.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{git_mirror_files, git_mirror_only, is_hex_sha, GitRun, GIT_FETCH, GIT_QUICK};
use crate::envelope::scan::{printable, scan_object, ScanLimits, ScanReport, SkipReason};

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
    /// The path the listing gave a blob, printable.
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

fn label(id: &str, what: &str) -> PathBuf {
    let short: String = id.chars().take(SHORT_ID_CHARS).collect();
    PathBuf::from(format!("{short}:{what}"))
}

/// Scan every commit and blob reachable from `tip` but not from `exclude`.
///
/// A commit of `exclude` that the mirror does not have is left out of the exclusion,
/// which can only make the scan read more. `temp_dir` is a private directory for
/// unnamed temporary files.
///
/// The total budget is applied to the sizes before anything is read, so binary objects
/// count toward it here.
pub(super) fn scan_commits(
    mirror: &Path,
    tip: &str,
    exclude: &[&str],
    limits: ScanLimits,
    temp_dir: &Path,
) -> Result<ScanReport, String> {
    let range = range_of(mirror, tip, exclude);
    let mut report = ScanReport::default();
    let picked = pick_objects(mirror, &range, limits, temp_dir, &mut report)?;
    let hits = read_objects(mirror, &picked, temp_dir, &mut report)?;
    name_the_commits(mirror, &range, &hits, &mut report);
    report.sort();
    Ok(report)
}

/// `<tip> [--not <commit>...]`.
fn range_of(mirror: &Path, tip: &str, exclude: &[&str]) -> Vec<String> {
    let known: Vec<String> = exclude
        .iter()
        .filter(|sha| is_hex_sha(sha))
        .filter(|sha| {
            let commit = format!("{sha}^{{commit}}");
            mirror_git(mirror, &["cat-file", "-e", &commit], GIT_QUICK).success
        })
        .map(|sha| (*sha).to_owned())
        .collect();
    let mut range = vec![tip.to_owned()];
    if !known.is_empty() {
        range.push("--not".to_owned());
        range.extend(known);
    }
    range
}

/// List the objects of `range` and choose the ones to read, in listing order. What the
/// limits leave out goes into the report; trees are neither read nor counted.
fn pick_objects(
    mirror: &Path,
    range: &[String],
    limits: ScanLimits,
    temp_dir: &Path,
    report: &mut ScanReport,
) -> Result<Vec<Picked>, String> {
    let mut args = vec!["rev-list", "--objects"];
    args.extend(range.iter().map(String::as_str));
    let listed = run_into_temp(mirror, &args, None, temp_dir, "list the added objects")?;
    let sized = run_into_temp(
        mirror,
        &[
            "cat-file",
            "--batch-check=%(objecttype) %(objectname) %(objectsize) %(rest)",
        ],
        Some(listed),
        temp_dir,
        "size the added objects",
    )?;

    let mut picked = Vec::new();
    let mut planned = 0u64;
    let mut reader = BufReader::new(sized);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("read the list of added objects: {e}"))?;
        if read == 0 {
            return Ok(picked);
        }
        let text = String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(&line));
        let mut fields = text.splitn(4, ' ');
        let (kind, id) = (
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
        );
        if is_hex_sha(kind) && id == "missing" {
            report.skip(label(kind, "(object)"), missing());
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
        let object = Picked {
            id: id.to_owned(),
            is_commit,
            size,
            path: printable(fields.next().unwrap_or_default()),
        };
        match limits.declines(planned, size) {
            Some(reason) => report.skip(object.label(), reason),
            None => {
                planned += size;
                picked.push(object);
            }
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
    let ids: String = picked.iter().map(|o| format!("{}\n", o.id)).collect();
    let mut wanted = temp_file(temp_dir)?;
    std::io::Write::write_all(&mut wanted, ids.as_bytes())
        .and_then(|()| wanted.seek(SeekFrom::Start(0)).map(drop))
        .map_err(|e| format!("write the list of objects to read: {e}"))?;
    let bodies = run_into_temp(
        mirror,
        &["cat-file", "--batch"],
        Some(wanted),
        temp_dir,
        "read the added objects",
    )?;

    let mut reader = BufReader::new(bodies);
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
    report: &mut ScanReport,
) {
    for (blob, findings) in hits.iter().take(MAX_COMMIT_LOOKUPS) {
        let find = format!("--find-object={}", blob.id);
        let mut args = vec![
            "log",
            "--no-ext-diff",
            "--no-textconv",
            "-m",
            "--root",
            "--format=%H",
            &find,
        ];
        args.extend(range.iter().map(String::as_str));
        let log = mirror_git(mirror, &args, GIT_FETCH);
        // Newest first: the last line is the commit that added the blob.
        let Some(commit) = log.stdout.lines().last().map(str::trim) else {
            return;
        };
        if !log.success || !is_hex_sha(commit) {
            return;
        }
        for finding in &mut report.findings[findings.clone()] {
            finding.path = label(commit, &blob.path);
        }
    }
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

/// Run git against the mirror with its stdout in a temporary file, rewound for reading.
fn run_into_temp(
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
    use super::super::git_in;
    use super::*;
    use std::fs;

    /// A repository whose own `.git` stands in for the mirror.
    struct Repo(tempfile::TempDir);

    impl Repo {
        fn new() -> Repo {
            let repo = Repo(tempfile::tempdir().expect("repo"));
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

        fn scan(&self, tip: &str, exclude: &[&str], limits: ScanLimits) -> ScanReport {
            self.try_scan(tip, exclude, limits).expect("scan")
        }

        fn try_scan(
            &self,
            tip: &str,
            exclude: &[&str],
            limits: ScanLimits,
        ) -> Result<ScanReport, String> {
            let temp = tempfile::tempdir().expect("temp");
            scan_commits(
                &self.0.path().join(".git"),
                tip,
                exclude,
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

        let report = repo.scan(&tip, &[&base], ScanLimits::default());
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
        let report = repo.scan(&tip, &[&base], ScanLimits::default());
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

        assert!(repo
            .scan(&tip, &[&pushed], ScanLimits::default())
            .is_clean());
        let since_base = repo.scan(&tip, &[&old], ScanLimits::default());
        assert_eq!(
            labels(&since_base),
            [format!("{}:pushed.txt", &pushed[..12])]
        );
        // Excluding both is excluding the later one.
        assert!(repo
            .scan(&tip, &[&old, &pushed], ScanLimits::default())
            .is_clean());
        let unknown = "1".repeat(40);
        for exclude in [&[][..], &[unknown.as_str()][..]] {
            assert_eq!(
                repo.scan(&tip, exclude, ScanLimits::default())
                    .findings
                    .len(),
                2,
                "everything reachable is read"
            );
        }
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
        let counts = repo.scan(&tip, &[], limits).skip_counts();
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
        let report = repo.scan(&tip, &[], limits);
        assert_eq!(report.files_scanned, 1);
        assert_eq!(report.skip_counts().over_budget, 3);
        assert_eq!(report.skipped.len(), 3);
    }

    #[test]
    fn a_failing_object_listing_is_an_error() {
        let repo = Repo::new();
        repo.commit("base", &[]);
        let absent = "2".repeat(40);
        let err = repo
            .try_scan(&absent, &[], ScanLimits::default())
            .expect_err("no such tip");
        assert!(err.contains("list the added objects"), "{err}");
    }
}
