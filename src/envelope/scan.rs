//! Full-worktree credential scan. No ignore rules and no git: git's view hides `secrets/`, `.env`
//! and `*.local`, where secrets land most.
//! Built-in rules always run (a missing `gitleaks` must not fail open); `gitleaks` only adds
//! blocks. A finding cannot hold the matched text, and the skip list is printed on every outcome.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::journal::redact;
use crate::text::is_invisible_formatting_char;

const GIT_DIR: &str = ".git";

/// 8 KiB, the size at which git itself calls a file binary.
const NUL_PROBE_BYTES: usize = 8 * 1024;

/// Distinct from every built-in rule name, so a reader can tell which scanner fired.
pub const GITLEAKS_RULE: &str = "gitleaks-external";

/// A history scan can decline thousands of objects; the count above the list is always the whole
/// number.
const MAX_LISTED_SKIPS: usize = 50;

const GITLEAKS_BIN: &str = "gitleaks";

/// Where and which rule, never what: with no field for the matched text, no later edit can print
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The offending file, relative to the scanned root.
    pub path: PathBuf,
    /// 1-based line number of the match.
    pub line: u32,
    /// The `PARTS` rule name that fired, or [`GITLEAKS_RULE`].
    pub rule: &'static str,
}

/// Every variant is reported, never silently dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    TooLarge {
        /// The file's size, so a human can judge whether the cap is wrong.
        bytes: u64,
    },
    /// A NUL byte appeared in the first [`NUL_PROBE_BYTES`] bytes.
    Binary,
    /// An I/O or permission error, or a path that is not a regular file.
    Unreadable {
        /// The OS detail. Never file content.
        detail: String,
    },
    /// A symlink, which the walk records rather than follows.
    Symlink,
    /// [`ScanLimits::max_total_bytes`] was already spent when this file came up.
    BudgetExhausted,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkipReason::TooLarge { bytes } => write!(f, "too large ({bytes} bytes)"),
            SkipReason::Binary => write!(f, "binary (NUL byte in the first 8 KiB)"),
            SkipReason::Unreadable { detail } => write!(f, "unreadable ({detail})"),
            SkipReason::Symlink => write!(f, "symlink (not followed)"),
            SkipReason::BudgetExhausted => write!(f, "total byte budget exhausted"),
        }
    }
}

/// Recorded because "did not fire" and "was never there" differ, and only one is reassuring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalScanner {
    /// This scan did not attempt it. [`scan_worktree`] never does.
    NotAttempted,
    /// No such binary is resolvable. **Never a reason to allow.**
    Absent,
    Clean,
    /// It ran and exited non-zero, which is folded in as a [`GITLEAKS_RULE`]
    /// finding.
    Blocked,
    /// Exists but could not be run: treated as a block, since an incomplete scan is not a clean
    /// one.
    Failed {
        /// The OS detail, never the tool's own output, which can carry the secret.
        detail: String,
    },
}

/// Verdict and skip list are one structure, so "clean" cannot hide unread files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    /// Non-empty means block.
    pub findings: Vec<Finding>,
    pub skipped: Vec<(PathBuf, SkipReason)>,
    pub files_scanned: u32,
    pub bytes_scanned: u64,
    pub external: ExternalScanner,
    /// The scan never ran. Unlike a skipped file (a disclosed gap), this must not read as clean.
    pub root_unreadable: bool,
}

impl Default for ScanReport {
    fn default() -> Self {
        ScanReport {
            findings: Vec::new(),
            skipped: Vec::new(),
            files_scanned: 0,
            bytes_scanned: 0,
            external: ExternalScanner::NotAttempted,
            root_unreadable: false,
        }
    }
}

impl ScanReport {
    /// Not simply "no findings": an unreadable root must not pass. A skipped file is disclosed but
    /// does not block, or the scanner gets switched off.
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty() && !self.root_unreadable
    }

    /// The skip list is printed on both outcomes, up to [`MAX_LISTED_SKIPS`] paths. No matched
    /// secret can appear.
    pub fn render(&self) -> String {
        self.render_as("worktree credential scan", "files")
    }

    /// [`render`](Self::render) under another headline. `unit` names what was read.
    pub(crate) fn render_as(&self, headline: &str, unit: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!("gsd-meta-manager envelope: {headline}\n"));
        out.push_str(&format!(
            "  read:     {} {unit}, {} bytes\n",
            self.files_scanned, self.bytes_scanned
        ));

        if self.root_unreadable {
            out.push_str(
                "  VERDICT:  the scan could not read its own root, so it never ran — \
                 refusing rather than reporting clean\n",
            );
        }

        if self.findings.is_empty() {
            out.push_str("  findings: none\n");
        } else {
            out.push_str(&format!("  findings: {}\n", self.findings.len()));
            for finding in &self.findings {
                // Never the matched text.
                out.push_str(&format!(
                    "    {}:{}  rule={}\n",
                    printable(&finding.path.to_string_lossy()),
                    finding.line,
                    finding.rule
                ));
            }
        }

        out.push_str(&format!("  external: {}\n", self.external_note()));

        // Printed on a clean report too: "clean" with unread files would lie by omission.
        if self.skipped.is_empty() {
            out.push_str("  declined to read: nothing\n");
        } else {
            out.push_str(&format!(
                "  declined to read: {} paths\n",
                self.skipped.len()
            ));
            for (path, reason) in self.skipped.iter().take(MAX_LISTED_SKIPS) {
                out.push_str(&format!(
                    "    {}  {}\n",
                    printable(&path.to_string_lossy()),
                    reason
                ));
            }
            let more = self.skipped.len().saturating_sub(MAX_LISTED_SKIPS);
            if more > 0 {
                out.push_str(&format!("    +{more} more\n"));
            }
        }

        out
    }

    fn external_note(&self) -> String {
        match &self.external {
            ExternalScanner::NotAttempted => {
                format!("{GITLEAKS_BIN} not attempted by this entry point")
            }
            ExternalScanner::Absent => format!(
                "{GITLEAKS_BIN} not on PATH — additive only, and its absence is \
                 never a reason to allow"
            ),
            ExternalScanner::Clean => format!("{GITLEAKS_BIN} ran and found nothing"),
            ExternalScanner::Blocked => {
                format!(
                    "{GITLEAKS_BIN} exited non-zero — blocking (its own output is \
                         deliberately not reproduced here)"
                )
            }
            ExternalScanner::Failed { detail } => {
                format!("{GITLEAKS_BIN} could not be run ({detail}) — treated as a block")
            }
        }
    }

    pub(crate) fn skip(&mut self, path: PathBuf, reason: SkipReason) {
        self.skipped.push((path, reason));
    }

    /// Findings by path, line and rule; skipped paths by name.
    pub(crate) fn sort(&mut self) {
        self.findings
            .sort_by(|a, b| (&a.path, a.line, a.rule).cmp(&(&b.path, b.line, b.rule)));
        self.skipped.sort_by(|a, b| a.0.cmp(&b.0));
    }

    pub fn skip_counts(&self) -> SkipCounts {
        let mut counts = SkipCounts::default();
        for (_, reason) in &self.skipped {
            match reason {
                SkipReason::TooLarge { .. } => counts.too_large += 1,
                SkipReason::Binary => counts.binary += 1,
                SkipReason::Unreadable { .. } => counts.unreadable += 1,
                SkipReason::BudgetExhausted => counts.over_budget += 1,
                // Its target text is in the commits, and nothing else is pushed of it.
                SkipReason::Symlink => {}
            }
        }
        counts
    }
}

/// How many files or objects a scan left unread, by reason. Symlinks are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkipCounts {
    pub too_large: usize,
    pub binary: usize,
    pub unreadable: usize,
    pub over_budget: usize,
}

impl SkipCounts {
    /// Binary files are left out: most repositories hold some, and a warning on every push goes
    /// unread. `None` when nothing else was left unread.
    pub fn warning(&self) -> Option<String> {
        SkipCounts { binary: 0, ..*self }.log_value()
    }

    /// Every count, binary files included. `None` when nothing was left unread.
    pub fn log_value(&self) -> Option<String> {
        let parts: Vec<String> = [
            (self.too_large, "too large"),
            (self.binary, "binary"),
            (self.unreadable, "unreadable"),
            (self.over_budget, "over the budget"),
        ]
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// Control and invisible formatting characters become `?`, for agent-chosen names shown in a
/// terminal.
pub(crate) fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || is_invisible_formatting_char(c) {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// An unbounded walk on a large repository is a denial of service against the push.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for ScanLimits {
    fn default() -> Self {
        ScanLimits {
            // 1 MiB: larger is a data blob or bundle, reported as skipped.
            max_file_bytes: 1024 * 1024,
            // 64 MiB: ordinary repositories are scanned in full, and a multi-gigabyte dataset does
            // not stall every push.
            max_total_bytes: 64 * 1024 * 1024,
        }
    }
}

impl ScanLimits {
    /// The budget is checked first, so what comes after it is spent is reported for that reason.
    pub(crate) fn declines(&self, spent: u64, size: u64) -> Option<SkipReason> {
        if spent >= self.max_total_bytes {
            Some(SkipReason::BudgetExhausted)
        } else if size > self.max_file_bytes {
            Some(SkipReason::TooLarge { bytes: size })
        } else {
            None
        }
    }
}

/// Never panics or returns an error: an unreadable path is data in the report, so "the scan broke"
/// cannot become a fail-open.
pub fn scan_worktree(root: &Path, limits: ScanLimits) -> ScanReport {
    let mut report = ScanReport::default();

    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                if dir == root {
                    report.root_unreadable = true;
                }
                report.skip(
                    relative(root, &dir),
                    SkipReason::Unreadable {
                        detail: err.to_string(),
                    },
                );
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    report.skip(
                        relative(root, &dir),
                        SkipReason::Unreadable {
                            detail: err.to_string(),
                        },
                    );
                    continue;
                }
            };
            let path = entry.path();

            // `DirEntry::file_type` does not follow symlinks, so the symlink arm is reachable.
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(err) => {
                    report.skip(
                        relative(root, &path),
                        SkipReason::Unreadable {
                            detail: err.to_string(),
                        },
                    );
                    continue;
                }
            };

            if file_type.is_symlink() {
                // Not followed: a symlink could lead the scan out of the worktree.
                report.skip(relative(root, &path), SkipReason::Symlink);
                continue;
            }

            if file_type.is_dir() {
                // The object database, not the worktree: out of scope, not a decline.
                if path.file_name().map(|n| n == GIT_DIR).unwrap_or(false) {
                    continue;
                }
                stack.push(path);
                continue;
            }

            if !file_type.is_file() {
                report.skip(
                    relative(root, &path),
                    SkipReason::Unreadable {
                        detail: "not a regular file".to_string(),
                    },
                );
                continue;
            }

            scan_file(&mut report, root, &path, limits);
        }
    }

    report.sort();
    report
}

/// The built-in rules run first and always, so the external tool cannot cause the scan to be
/// skipped.
pub fn scan_with_external(root: &Path, limits: ScanLimits) -> ScanReport {
    let mut report = scan_worktree(root, limits);
    report.external = run_gitleaks(root);
    match report.external {
        ExternalScanner::Blocked | ExternalScanner::Failed { .. } => {
            report.findings.push(Finding {
                path: PathBuf::from("."),
                line: 0,
                rule: GITLEAKS_RULE,
            });
        }
        _ => {}
    }
    report
}

/// Only the verdict: stdout and stderr are discarded because a leak scanner's output names the
/// secrets.
fn run_gitleaks(root: &Path) -> ExternalScanner {
    let outcome = std::process::Command::new(GITLEAKS_BIN)
        .arg("detect")
        .arg("--no-git")
        .arg("--no-banner")
        .arg("--redact")
        .arg("--source")
        .arg(root)
        .output();

    match outcome {
        Ok(output) if output.status.success() => ExternalScanner::Clean,
        Ok(_) => ExternalScanner::Blocked,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ExternalScanner::Absent,
        Err(err) => ExternalScanner::Failed {
            detail: err.to_string(),
        },
    }
}

fn scan_file(report: &mut ScanReport, root: &Path, path: &Path, limits: ScanLimits) {
    let rel = relative(root, path);

    // A file without a size still meets the budget; the read below reports its error.
    let size = std::fs::metadata(path).map_or(0, |meta| meta.len());
    if let Some(reason) = limits.declines(report.bytes_scanned, size) {
        report.skip(rel, reason);
        return;
    }

    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            report.skip(
                rel,
                SkipReason::Unreadable {
                    detail: err.to_string(),
                },
            );
            return;
        }
    };
    scan_object(report, rel, &bytes);
}

/// The caller has applied the limits ([`ScanLimits::declines`]).
pub(crate) fn scan_object(report: &mut ScanReport, label: PathBuf, bytes: &[u8]) {
    if bytes.iter().take(NUL_PROBE_BYTES).any(|byte| *byte == 0) {
        report.skip(label, SkipReason::Binary);
        return;
    }

    report.files_scanned += 1;
    report.bytes_scanned += bytes.len() as u64;

    let text = String::from_utf8_lossy(bytes);
    collect_findings(
        &text,
        &label,
        redact::credential_alternation(),
        redact::credential_rule_names(),
        &mut report.findings,
    );
}

/// Matches the whole text, not line by line: a PEM private key block spans lines and would scan
/// clean.
fn collect_findings(
    text: &str,
    rel: &Path,
    alternation: &regex::Regex,
    rule_names: &[&'static str],
    out: &mut Vec<Finding>,
) {
    let mut seen: HashSet<(u32, &'static str)> = HashSet::new();
    // Matches arrive in offset order, so the newline count is carried forward.
    let mut cursor = 0usize;
    let mut line = 1u32;

    for caps in alternation.captures_iter(text) {
        let Some(whole) = caps.get(0) else { continue };
        let start = whole.start();
        line += text[cursor..start].matches('\n').count() as u32;
        cursor = start;

        let Some(rule) = rule_names.iter().find(|name| caps.name(name).is_some()) else {
            continue;
        };
        if seen.insert((line, *rule)) {
            out.push(Finding {
                path: rel.to_path_buf(),
                line,
                rule,
            });
        }
    }
}

/// Relative, so no report line carries an absolute home path.
fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Planted by the tests; its bytes must never appear in a rendered report.
    const PLANTED_AWS_KEY: &str = "AKIAIOSFODNN7EXAMPLE";

    const PLANTED_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----\n\
                               MIIBOgIBAAJBAKj34GkxFhD9\n\
                               abcdefgh\n\
                               -----END RSA PRIVATE KEY-----\n";

    fn tempdir() -> tempfile::TempDir {
        tempfile::TempDir::new().expect("a temp directory")
    }

    fn write(root: &Path, rel: &str, contents: &[u8]) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the parent directory");
        }
        std::fs::write(path, contents).expect("the planted file");
    }

    #[test]
    fn a_planted_private_key_blocks_and_names_its_file_and_line() {
        let tmp = tempdir();
        write(tmp.path(), "src/ok.rs", b"fn main() {}\n");
        write(
            tmp.path(),
            "deploy/id_rsa",
            format!("# a note\n{PLANTED_PEM}").as_bytes(),
        );

        let report = scan_worktree(tmp.path(), ScanLimits::default());

        assert!(!report.is_clean(), "a checked-in private key must block");
        let finding = report
            .findings
            .iter()
            .find(|f| f.rule == "pem")
            .unwrap_or_else(|| panic!("the pem rule must be the one that fired: {report:?}"));
        assert_eq!(finding.path, PathBuf::from("deploy/id_rsa"));
        assert_eq!(
            finding.line, 2,
            "the line number must point at the BEGIN line, not at the file"
        );
    }

    #[test]
    fn an_exported_pgp_secret_key_blocks() {
        let kind = "PRIVATE KEY BLOCK";
        let begin = format!("-----BEGIN PGP {kind}-----");
        let tmp = tempdir();
        write(
            tmp.path(),
            "backup/key.asc",
            format!("a note\n{begin}\n\nlQOYBGFrZWZha2VmYWtl\n=AbCd\n-----END PGP {kind}-----\n")
                .as_bytes(),
        );
        write(
            tmp.path(),
            "docs/keys.md",
            format!("An export starts with `{begin}`.\n").as_bytes(),
        );

        let report = scan_worktree(tmp.path(), ScanLimits::default());

        let found: Vec<(&str, &Path, usize)> = report
            .findings
            .iter()
            .map(|f| (f.rule, f.path.as_path(), f.line as usize))
            .collect();
        assert_eq!(found, [("pem", Path::new("backup/key.asc"), 2)]);
    }

    #[test]
    fn the_rendered_report_never_contains_the_planted_secret() {
        let tmp = tempdir();
        write(
            tmp.path(),
            "config/aws.txt",
            format!("aws_access_key_id = {PLANTED_AWS_KEY}\n").as_bytes(),
        );

        let report = scan_worktree(tmp.path(), ScanLimits::default());
        assert!(!report.is_clean());

        let rendered = report.render();
        assert!(
            !rendered.contains(PLANTED_AWS_KEY),
            "the report reproduced the secret it blocked, which is the \
             redact-at-capture bug committed by the code meant to prevent it:\n{rendered}"
        );
        assert!(
            rendered.contains("config/aws.txt"),
            "the report must still name the file:\n{rendered}"
        );
        assert!(
            rendered.contains("rule=aws"),
            "the report must still name the rule:\n{rendered}"
        );
    }

    #[test]
    fn the_skip_list_is_printed_on_a_clean_report_as_well_as_a_blocking_one() {
        let tmp = tempdir();
        write(tmp.path(), "notes.txt", b"nothing to see\n");
        write(tmp.path(), "blob.bin", b"head\0tail\n");

        let clean = scan_worktree(tmp.path(), ScanLimits::default());
        assert!(clean.is_clean(), "this worktree carries no credential");
        let rendered = clean.render();
        assert!(
            rendered.contains("declined to read: 1 paths") && rendered.contains("blob.bin"),
            "a clean verdict must still disclose what the scan did not read \
             (D-14):\n{rendered}"
        );

        write(
            tmp.path(),
            "leak.txt",
            format!("key {PLANTED_AWS_KEY}\n").as_bytes(),
        );
        let blocking = scan_worktree(tmp.path(), ScanLimits::default());
        assert!(!blocking.is_clean());
        let rendered = blocking.render();
        assert!(
            rendered.contains("blob.bin"),
            "and so must a blocking one:\n{rendered}"
        );
    }

    #[test]
    fn a_long_skip_list_is_cut_and_says_by_how_much() {
        let mut report = ScanReport::default();
        let line = |i: usize| format!("    file-{i:04}  total byte budget exhausted\n");
        for i in 0..MAX_LISTED_SKIPS {
            report.skip(format!("file-{i:04}").into(), SkipReason::BudgetExhausted);
        }
        let rendered = report.render();
        assert!(rendered.contains(&format!("declined to read: {MAX_LISTED_SKIPS} paths\n")));
        assert!(rendered.contains(&line(MAX_LISTED_SKIPS - 1)) && !rendered.contains("more"));

        for i in MAX_LISTED_SKIPS..MAX_LISTED_SKIPS + 7 {
            report.skip(format!("file-{i:04}").into(), SkipReason::BudgetExhausted);
        }
        let rendered = report.render();
        let total = MAX_LISTED_SKIPS + 7;
        assert!(
            rendered.contains(&format!("declined to read: {total} paths\n")),
            "{rendered}"
        );
        assert!(rendered.contains(&line(MAX_LISTED_SKIPS - 1)), "{rendered}");
        assert!(!rendered.contains(&line(MAX_LISTED_SKIPS)), "{rendered}");
        assert!(rendered.ends_with("    +7 more\n"), "{rendered}");
    }

    #[test]
    fn a_file_over_the_per_file_cap_is_reported_as_skipped_rather_than_omitted() {
        let tmp = tempdir();
        write(tmp.path(), "huge.txt", &vec![b'a'; 4096]);

        let limits = ScanLimits {
            max_file_bytes: 1024,
            ..ScanLimits::default()
        };
        let report = scan_worktree(tmp.path(), limits);

        let (path, reason) = report
            .skipped
            .iter()
            .find(|(path, _)| path == Path::new("huge.txt"))
            .expect("an over-cap file must be IN the report, not absent from it");
        assert_eq!(path, Path::new("huge.txt"));
        assert_eq!(*reason, SkipReason::TooLarge { bytes: 4096 });
        assert_eq!(report.files_scanned, 0);
    }

    #[test]
    fn a_file_with_a_nul_byte_in_its_first_8_kib_is_recorded_binary() {
        let tmp = tempdir();
        let mut blob = vec![b'x'; 100];
        blob.push(0);
        blob.extend_from_slice(PLANTED_AWS_KEY.as_bytes());
        write(tmp.path(), "obj.bin", &blob);

        let report = scan_worktree(tmp.path(), ScanLimits::default());

        assert_eq!(
            report.skipped,
            vec![(PathBuf::from("obj.bin"), SkipReason::Binary)]
        );
        assert!(report.is_clean(), "a binary file is skipped, not scanned");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_recorded_and_not_followed() {
        let tmp = tempdir();
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).expect("a directory outside the scanned root");
        std::fs::write(
            outside.join("secret.txt"),
            format!("key {PLANTED_AWS_KEY}\n"),
        )
        .expect("the file the symlink points at");

        let root = tmp.path().join("repo");
        std::fs::create_dir_all(&root).expect("the scanned root");
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link.txt"))
            .expect("a symlink");

        let report = scan_worktree(&root, ScanLimits::default());

        assert_eq!(
            report.skipped,
            vec![(PathBuf::from("link.txt"), SkipReason::Symlink)]
        );
        assert!(
            report.is_clean(),
            "following the symlink would let the scan read outside its own root"
        );
    }

    #[test]
    fn a_path_the_repositorys_ignore_rules_cover_is_scanned_anyway() {
        // Asking git which files to look at never sees these, and this is where secrets get
        // written.
        let tmp = tempdir();
        write(tmp.path(), ".gitignore", b"secrets/\n*.local\n.env\n");
        write(tmp.path(), "secrets/prod.pem", PLANTED_PEM.as_bytes());
        write(
            tmp.path(),
            ".env",
            format!("AWS_ACCESS_KEY={PLANTED_AWS_KEY}\n").as_bytes(),
        );

        let report = scan_worktree(tmp.path(), ScanLimits::default());

        assert!(!report.is_clean());
        let paths: Vec<&Path> = report.findings.iter().map(|f| f.path.as_path()).collect();
        assert!(
            paths.contains(&Path::new("secrets/prod.pem")),
            "an ignored DIRECTORY must still be read: {paths:?}"
        );
        assert!(
            paths.contains(&Path::new(".env")),
            "an ignored FILE must still be read: {paths:?}"
        );
    }

    #[test]
    fn an_exhausted_total_budget_marks_the_rest_skipped_rather_than_ending_the_scan() {
        let tmp = tempdir();
        for index in 0..5 {
            write(tmp.path(), &format!("f{index}.txt"), &[b'a'; 200]);
        }

        let limits = ScanLimits {
            max_file_bytes: 1024,
            max_total_bytes: 300,
        };
        let report = scan_worktree(tmp.path(), limits);

        assert_eq!(report.files_scanned, 2, "the budget stops the reading");
        assert_eq!(
            report.skipped.len(),
            3,
            "and every remaining file is NAMED rather than silently dropped: {:?}",
            report.skipped
        );
        for (_, reason) in &report.skipped {
            assert_eq!(*reason, SkipReason::BudgetExhausted);
        }
    }

    #[test]
    fn the_counts_warn_about_gaps_but_only_log_binary_files() {
        let mut report = ScanReport::default();
        assert_eq!(report.skip_counts().warning(), None);
        assert_eq!(report.skip_counts().log_value(), None);

        report.skip(PathBuf::from("link"), SkipReason::Symlink);
        assert_eq!(report.skip_counts().log_value(), None, "not counted");
        report.skip(PathBuf::from("a.png"), SkipReason::Binary);
        assert_eq!(report.skip_counts().warning(), None);
        assert_eq!(
            report.skip_counts().log_value().as_deref(),
            Some("1 binary")
        );

        report.skip(PathBuf::from("big"), SkipReason::TooLarge { bytes: 9 });
        report.skip(
            PathBuf::from("no"),
            SkipReason::Unreadable {
                detail: "denied".to_owned(),
            },
        );
        for name in ["x", "y"] {
            report.skip(PathBuf::from(name), SkipReason::BudgetExhausted);
        }
        assert_eq!(
            report.skip_counts().warning().as_deref(),
            Some("1 too large, 1 unreadable, 2 over the budget")
        );
        assert_eq!(
            report.skip_counts().log_value().as_deref(),
            Some("1 too large, 1 binary, 1 unreadable, 2 over the budget")
        );
    }

    #[test]
    fn a_rendered_path_carries_no_control_character() {
        let mut report = ScanReport::default();
        report.skip(PathBuf::from("a\u{1b}[2Jb\u{202e}c"), SkipReason::Binary);
        let rendered = report.render();
        assert!(rendered.contains("a?[2Jb?c"), "{rendered}");
    }

    #[test]
    fn the_git_directory_is_not_walked() {
        let tmp = tempdir();
        write(
            tmp.path(),
            ".git/config-backup",
            format!("token {PLANTED_AWS_KEY}\n").as_bytes(),
        );
        write(tmp.path(), "README.md", b"hello\n");

        let report = scan_worktree(tmp.path(), ScanLimits::default());

        assert!(
            report.is_clean(),
            "the object database is out of scope: {report:?}"
        );
        assert_eq!(report.files_scanned, 1);
    }

    #[test]
    fn one_line_carrying_two_rules_yields_one_finding_per_rule() {
        let tmp = tempdir();
        write(
            tmp.path(),
            "both.txt",
            format!("aws {PLANTED_AWS_KEY} and slack xoxb-1234567890-abcdefghijkl\n").as_bytes(),
        );

        let report = scan_worktree(tmp.path(), ScanLimits::default());
        let rules: Vec<&str> = report.findings.iter().map(|f| f.rule).collect();

        assert!(rules.contains(&"aws"), "{rules:?}");
        assert!(rules.contains(&"slack"), "{rules:?}");
        assert!(report.findings.iter().all(|f| f.line == 1));
    }

    #[test]
    fn a_scan_that_could_not_read_its_root_is_never_reported_as_clean() {
        // A scan that never ran finds nothing, and that must not become "allow".
        let tmp = tempdir();
        let missing = tmp.path().join("does-not-exist");

        let report = scan_worktree(&missing, ScanLimits::default());

        assert_eq!(report.files_scanned, 0);
        assert!(report.root_unreadable);
        assert!(
            !report.is_clean(),
            "a scan that could not read its own root reported clean: {report:?}"
        );
        assert!(matches!(report.skipped[0].1, SkipReason::Unreadable { .. }));
        assert!(report.render().contains("it never ran"));
    }

    /// An absent external scanner must not move the verdict either way; bases of both polarities
    /// catch a flip.
    #[test]
    fn an_absent_external_scanner_never_changes_the_verdict() {
        let clean = tempdir();
        write(clean.path(), "notes.txt", b"nothing to see here\n");
        let clean_report = scan_worktree(clean.path(), ScanLimits::default());

        let dirty = tempdir();
        write(dirty.path(), "leak.txt", PLANTED_AWS_KEY.as_bytes());
        let dirty_report = scan_worktree(dirty.path(), ScanLimits::default());

        let missing_root = tempdir();
        let unreadable_report = scan_worktree(
            &missing_root.path().join("does-not-exist"),
            ScanLimits::default(),
        );

        // Anchor each base's polarity so a vacuous matrix is impossible.
        let bases = [
            ("clean worktree", clean_report, true),
            ("worktree with a planted key", dirty_report, false),
            ("unreadable root", unreadable_report, false),
        ];
        for (name, base, expected_clean) in bases {
            assert_eq!(
                base.external,
                ExternalScanner::NotAttempted,
                "{name}: scan_worktree must leave the external scanner NotAttempted"
            );
            assert_eq!(
                base.is_clean(),
                expected_clean,
                "{name}: the base polarity drifted: {base:?}"
            );
            let absent = ScanReport {
                external: ExternalScanner::Absent,
                ..base.clone()
            };
            assert_eq!(
                absent.is_clean(),
                base.is_clean(),
                "{name}: an absent external scanner moved the verdict: {absent:?}"
            );
        }
    }
}
