//! Estimates how many review findings parallel `gsd-code-fixer` agents have fixed, from ids named
//! in `fix(NN): …` subjects; approximate, so always drawn with `~`.
//! Writes nothing; agent text only selects a phase or id by regex, never reaching argv or a path.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use super::workstream_scope::{self, ScopeIdentities};
use super::{AgentLiveness, AgentRow};
use crate::state_reader::phase_num::{same_phase, PhaseNum};
use crate::state_reader::roadmap_md::fenced_line_mask;
use crate::state_reader::{disk_status, git_ops};
use crate::text::Untrusted;

/// The runtime agent type a code-fix run's agents report.
pub const FIXER_AGENT_TYPE: &str = "gsd-code-fixer";

/// At most this many of each fixer worktree's own commit subjects are read.
const FIXER_SUBJECTS: u32 = 200;

/// At most this many of the main worktree's commit subjects are read.
const MAIN_SUBJECTS: u32 = 300;

/// The frontmatter is at the top, so truncation loses nothing; a `*-REVIEW-CARRIED.md` over this is
/// not read at all.
pub const REVIEW_READ_CAP: u64 = 256 * 1024;

/// `fixed` and `total` are shown only when both are `Some`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FixerEstimate {
    /// Active (`Live`, `Idle`, `Finished`) unattributed fixers of this or no known phase;
    /// `Finished` ones never start an estimate.
    pub fixers: u32,
    /// The phase whose REVIEW.md the fixers are working through.
    pub phase: Option<PhaseNum>,
    /// Distinct ids from that phase's fix subjects that the review or carried file lists, at most
    /// `total`.
    pub fixed: Option<u32>,
    /// `findings.total` plus the findings only REVIEW-CARRIED.md lists.
    pub total: Option<u32>,
}

/// `fix(NN): …` or `fix(NN-anything): …`, capturing the phase, which can have several
/// decimal parts (`23.1.2`).
fn fix_subject_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^fix\((\d+(?:\.\d+)*)(?:-[^)]*)?\):").expect("static regex"))
}

/// `CR-01`, `WR-8`, `IN-003`; a review may label critical findings `BL` instead of `CR`.
fn finding_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:CR|BL|WR|IN)-\d+\b").expect("static regex"))
}

/// A finding heading of a REVIEW.md: `### WR-03: …`, capturing the kind and
/// the number.
fn finding_heading_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^###\s+(CR|BL|WR|IN)-(\d+)\b").expect("static regex"))
}

/// Padding is dropped, so `WR-1` and `WR-01` are one finding.
fn id_key(id: &str) -> Option<(String, u32)> {
    let (kind, number) = id.split_once('-')?;
    Some((kind.to_string(), number.parse().ok()?))
}

/// `phase 12`, `Phase 07.1`, `phase 23.1.2`, `FIX PHASE 12` in a fixer's description.
fn description_phase_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bphase (\d+(?:\.\d+)*)\b").expect("static regex"))
}

/// Ids from subjects opening `fix(NN…):` for this phase only (`05` equals `5`).
pub fn finding_ids(subjects: &[String], phase: &PhaseNum) -> BTreeSet<String> {
    let target = phase.to_string();
    let mut ids = BTreeSet::new();
    for subject in subjects {
        let Some(caps) = fix_subject_re().captures(subject) else {
            continue;
        };
        if !same_phase(&caps[1], &target) {
            continue;
        }
        let rest = &subject[caps.get(0).map_or(0, |m| m.end())..];
        ids.extend(
            finding_id_re()
                .find_iter(rest)
                .map(|m| m.as_str().to_string()),
        );
    }
    ids
}

/// `phase NN` from the description, else the scope of the newest own `fix(NN…)` subject.
pub fn fixer_phase(description: Option<&str>, own_subjects: &[String]) -> Option<PhaseNum> {
    description
        .and_then(|d| description_phase_re().captures(d))
        .and_then(|caps| PhaseNum::parse(&caps[1]))
        .or_else(|| {
            own_subjects.iter().find_map(|s| {
                fix_subject_re()
                    .captures(s)
                    .and_then(|caps| PhaseNum::parse(&caps[1]))
            })
        })
}

fn is_active_fixer(row: &AgentRow) -> bool {
    row.plan.is_none()
        && matches!(
            row.liveness,
            AgentLiveness::Live | AgentLiveness::Idle | AgentLiveness::Finished
        )
        && row
            .agent_type
            .as_ref()
            .is_some_and(|t| t.as_raw_for_logic_only() == FIXER_AGENT_TYPE)
}

/// Exactly `<NN>-REVIEW.md`: a suffix match would take `NN-EVAL-REVIEW.md` or `NN-UI-REVIEW.md`.
fn is_code_review_name(name: &str, phase: &PhaseNum) -> bool {
    is_phase_file(name, "-REVIEW.md", phase)
}

fn is_carried_name(name: &str, phase: &PhaseNum) -> bool {
    is_phase_file(name, "-REVIEW-CARRIED.md", phase)
}

fn is_phase_file(name: &str, suffix: &str, phase: &PhaseNum) -> bool {
    name.strip_suffix(suffix)
        .is_some_and(|stem| PhaseNum::parse(stem).is_some() && same_phase(stem, &phase.to_string()))
}

/// The files of `phase_dir` whose name `wanted` accepts, sorted. `None` when the
/// directory cannot be listed.
fn phase_files(phase_dir: &Path, wanted: impl Fn(&str) -> bool) -> Option<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(phase_dir).ok()? {
        let entry = entry.ok()?;
        if entry.file_name().to_str().is_some_and(&wanted) {
            files.push(entry.path());
        }
    }
    files.sort();
    Some(files)
}

/// A `*-REVIEW-FIX.md` beside it does not end the estimate, as an earlier iteration may have left
/// one; only the running-fixer gate decides.
fn review_file(phase_dir: &Path, phase: &PhaseNum) -> Option<PathBuf> {
    phase_files(phase_dir, |name| is_code_review_name(name, phase))?
        .into_iter()
        .next()
}

/// What the run is working through: one REVIEW.md and the findings carried over to it.
struct Review {
    /// `findings.total` plus carried findings the review does not list.
    total: u32,
    /// Finding heading ids, padding dropped.
    findings: BTreeSet<(String, u32)>,
}

impl Review {
    /// gsd-core gives the carried file to the same fixers (gsd-core #6699).
    fn carry(&mut self, content: &str) {
        for id in listed_findings(content) {
            if self.findings.insert(id) {
                self.total = self.total.saturating_add(1);
            }
        }
    }
}

/// Headings outside code fences only: a finding may quote another report.
fn listed_findings(content: &str) -> BTreeSet<(String, u32)> {
    let lines: Vec<&str> = content.lines().collect();
    let fenced = fenced_line_mask(&lines);
    lines
        .iter()
        .zip(fenced)
        .filter(|(_, fenced)| !fenced)
        .filter_map(|(line, _)| finding_heading_re().captures(line))
        .filter_map(|caps| Some((caps[1].to_string(), caps[2].parse().ok()?)))
        .collect()
}

/// A trailing ` # comment` and quotes are dropped; a non-`u32` total is `None`.
fn parse_review(content: &str) -> Option<Review> {
    let value = disk_status::leading_frontmatter_nested_value(content, "findings", "total")?;
    let value = value.split(" #").next().unwrap_or_default().trim();
    let total = value.trim_matches(['"', '\'']).parse::<u32>().ok()?;
    Some(Review {
        total,
        findings: listed_findings(content),
    })
}

fn read_review(path: &Path) -> Option<Review> {
    let file = disk_status::open_regular_file(path).ok()?;
    let mut bytes = Vec::new();
    file.take(REVIEW_READ_CAP).read_to_end(&mut bytes).ok()?;
    parse_review(&String::from_utf8_lossy(&bytes))
}

/// `None` also when a carried file exists but cannot be read whole (or is a link, which gsd-core
/// never writes): the total would be too small.
fn phase_review(phase_dir: &Path, phase: &PhaseNum) -> Option<Review> {
    let mut review = read_review(&review_file(phase_dir, phase)?)?;
    for path in phase_files(phase_dir, |name| is_carried_name(name, phase))? {
        if !std::fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        review.carry(&disk_status::read_text_file_capped(&path, REVIEW_READ_CAP).ok()?);
    }
    Some(review)
}

/// Only ids the review lists count, as ids of earlier passes repeat; never above `total`. With no
/// readable headings all ids count, still clamped.
fn fixed_count(ids: &BTreeSet<String>, review: &Review) -> u32 {
    let keys: BTreeSet<(String, u32)> = ids.iter().filter_map(|id| id_key(id)).collect();
    let counted = if review.findings.is_empty() {
        keys.len()
    } else {
        keys.intersection(&review.findings).count()
    };
    u32::try_from(counted).unwrap_or(u32::MAX).min(review.total)
}

/// `None` when no scope has the phase or it is unclear which. Milestone-prefixed and custom phases
/// are not resolved, as the regexes read only a number.
fn phase_dir(
    planning: &Path,
    phase: &PhaseNum,
    fixers: &[&AgentRow],
    workstreams: &[String],
    scopes: &ScopeIdentities,
) -> Option<PathBuf> {
    let padded = phase.padded();
    let (found, mut dirs): (Vec<Option<&str>>, Vec<PathBuf>) = std::iter::once(None)
        .chain(workstreams.iter().map(|name| Some(name.as_str())))
        .filter_map(|scope| {
            let planning = workstream_scope::scope_planning(planning, scope);
            let dir = disk_status::find_phase_dir_with(&planning, &padded, scopes.get(scope))?;
            Some((scope, dir))
        })
        .unzip();
    let index = if found.len() == 1 {
        0
    } else {
        let texts: Vec<&str> = fixers
            .iter()
            .flat_map(|row| row.description.iter().chain(&row.branch))
            .map(Untrusted::as_raw_for_logic_only)
            .collect();
        let named = workstream_scope::named(&found, &texts)?;
        found.iter().position(|scope| *scope == Some(named))?
    };
    Some(dirs.swap_remove(index))
}

/// `None`, with no git or file read, unless a running unattributed fixer exists. The phase is the
/// running fixers' majority (ties to the higher); `fixed` unites the ids of every fixer and of
/// main's last 300 subjects.
/// `fixed`/`total` are absent when the scope is ambiguous or git or the total cannot be read.
/// `total` includes `info` findings that fixers often skip, so the estimate can read low.
pub fn estimate(
    project_root: &Path,
    main_worktree: Option<&Path>,
    base_sha: Option<&str>,
    rows: &[AgentRow],
    workstreams: &[String],
    scopes: &ScopeIdentities,
) -> Option<FixerEstimate> {
    let fixers: Vec<&AgentRow> = rows.iter().filter(|r| is_active_fixer(r)).collect();
    // A finished fixer never switches the estimate on: an orphaned run is over.
    if !fixers.iter().any(|r| r.liveness.is_running()) {
        return None;
    }
    let own_subjects: Vec<Option<Vec<String>>> = fixers
        .iter()
        .map(|row| {
            if row.prunable {
                return Some(Vec::new());
            }
            let range = format!("{}..HEAD", base_sha?);
            git_ops::worktree_log_subjects(project_root, &row.path, &range, FIXER_SUBJECTS)
        })
        .collect();

    let phases: Vec<Option<PhaseNum>> = fixers
        .iter()
        .zip(&own_subjects)
        .map(|(row, subjects)| {
            let description = row
                .description
                .as_ref()
                .map(Untrusted::as_raw_for_logic_only);
            fixer_phase(description, subjects.as_deref().unwrap_or_default())
        })
        .collect();

    // Running fixers vote first, so finished orphans on another phase cannot outvote the working
    // one.
    let vote_over = |counts: fn(AgentLiveness) -> bool| -> Option<PhaseNum> {
        let mut votes: BTreeMap<&PhaseNum, u32> = BTreeMap::new();
        for (row, phase) in fixers.iter().zip(&phases) {
            if let Some(phase) = phase.as_ref().filter(|_| counts(row.liveness)) {
                *votes.entry(phase).or_default() += 1;
            }
        }
        // `max_by_key` keeps the last maximum of an ascending map: ties go to the higher phase.
        votes
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(phase, _)| phase.clone())
    };
    let phase = vote_over(AgentLiveness::is_running).or_else(|| vote_over(|_| true));

    // Only the fixers of the chosen or an unknown phase are this run.
    let (fixers, own_subjects): (Vec<&AgentRow>, Vec<Option<Vec<String>>>) = fixers
        .into_iter()
        .zip(own_subjects)
        .zip(&phases)
        .filter(|(_, own)| own.is_none() || **own == phase)
        .map(|(pair, _)| pair)
        .unzip();
    let mut estimate = FixerEstimate {
        fixers: u32::try_from(fixers.len()).unwrap_or(u32::MAX),
        ..FixerEstimate::default()
    };
    let Some(phase) = phase else {
        return Some(estimate);
    };
    estimate.phase = Some(phase.clone());

    let planning = project_root.join(".planning");
    let Some(phase_dir) = phase_dir(&planning, &phase, &fixers, workstreams, scopes) else {
        return Some(estimate);
    };
    let Some(review) = phase_review(&phase_dir, &phase) else {
        return Some(estimate);
    };

    let of_main = main_worktree.map(|main| git_ops::log_subjects(main, "HEAD", MAIN_SUBJECTS));
    let ids: Option<BTreeSet<String>> = own_subjects
        .iter()
        .chain(&of_main)
        .map(|subjects| Some(finding_ids(subjects.as_deref()?, &phase)))
        .try_fold(BTreeSet::new(), |mut all, ids| {
            all.extend(ids?);
            Some(all)
        });
    estimate.fixed = ids.map(|ids| fixed_count(&ids, &review));
    estimate.total = Some(review.total);
    Some(estimate)
}

// Pure tests only: this directory is not on the spawn allowlist; git-backed proofs are in
// `tests/agents_fixers.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    fn strs(subjects: &[&str]) -> Vec<String> {
        subjects.iter().map(|s| s.to_string()).collect()
    }

    fn phase(text: &str) -> PhaseNum {
        PhaseNum::parse(text).unwrap_or_else(|| panic!("{text} is a phase number"))
    }

    fn ids(found: &[&str]) -> BTreeSet<String> {
        found.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finding_ids_accepts_only_fix_subjects_of_the_phase() {
        assert_eq!(
            finding_ids(&strs(&["fix(12): WR-08 and CR-01"]), &phase("12")),
            ids(&["CR-01", "WR-08"])
        );
        assert_eq!(
            finding_ids(
                &strs(&[
                    "fix(13): WR-02 another phase",
                    "feat(12): WR-03 not a fix",
                    "docs(12): CR-09 not a fix",
                    "fix(12): XX-01 not a finding id",
                    "fix: WR-04 no scope",
                    "refix(12): WR-05 not at the start",
                    "fix(12): WR-06x not a whole id",
                ]),
                &phase("12")
            ),
            BTreeSet::new(),
            "none of these is a fix subject of phase 12 naming a finding"
        );
        assert_eq!(
            finding_ids(&strs(&["fix(12-sec): IN-03 z"]), &phase("12")),
            ids(&["IN-03"]),
            "a dashed scope tail keeps the phase"
        );
        assert_eq!(finding_ids(&[], &phase("12")), BTreeSet::new());
    }

    #[test]
    fn finding_ids_match_the_phase_pad_insensitively() {
        assert_eq!(
            finding_ids(&strs(&["fix(05): IN-2"]), &phase("5")),
            ids(&["IN-2"])
        );
        assert_eq!(
            finding_ids(&strs(&["fix(5): WR-01"]), &phase("05")),
            ids(&["WR-01"])
        );
        assert_eq!(
            finding_ids(&strs(&["fix(07.1-02): CR-03"]), &phase("7.1")),
            ids(&["CR-03"])
        );
        assert_eq!(
            finding_ids(&strs(&["fix(07): CR-03"]), &phase("7.1")),
            BTreeSet::new(),
            "7 is not 7.1"
        );
    }

    /// A phase inserted into an inserted phase has two decimal parts.
    #[test]
    fn a_nested_inserted_phase_is_its_own_phase() {
        let subjects = strs(&["fix(23.1.2): CR-01 x", "fix(23.1.2-sec): WR-02 y"]);
        assert_eq!(
            finding_ids(&subjects, &phase("23.1.2")),
            ids(&["CR-01", "WR-02"])
        );
        assert_eq!(finding_ids(&subjects, &phase("23.1")), BTreeSet::new());
        assert_eq!(
            fixer_phase(Some("Fix phase 23.1.2 findings."), &[]),
            Some(phase("23.1.2"))
        );
        assert_eq!(fixer_phase(None, &subjects), Some(phase("23.1.2")));
    }

    /// A review may label its critical findings BL (blocker) as well as CR.
    #[test]
    fn blocker_findings_count_in_subjects_and_headings() {
        let collected = finding_ids(&strs(&["fix(12): BL-1 and WR-02"]), &phase("12"));
        assert_eq!(collected, ids(&["BL-1", "WR-02"]));
        let review = parse_review(
            "---\nfindings:\n  total: 3\n---\n\n### BL-01: a\n\n### BL-02: b\n\n### WR-02: c\n",
        )
        .expect("the total parses");
        assert_eq!(review.findings.len(), 3);
        assert_eq!(fixed_count(&collected, &review), 2);
    }

    #[test]
    fn fixer_phase_from_description_or_own_commits() {
        assert_eq!(
            fixer_phase(Some("Fix phase 05 review findings"), &[]),
            Some(phase("5"))
        );
        assert_eq!(fixer_phase(Some("FIX PHASE 12"), &[]), Some(phase("12")));
        assert_eq!(
            fixer_phase(Some("Fix review findings"), &strs(&["fix(07.1): WR-01"])),
            Some(phase("7.1"))
        );
        assert_eq!(
            fixer_phase(
                None,
                &strs(&["feat(09): x", "fix(08-sec): WR-01", "fix(07): WR-02"])
            ),
            Some(phase("8")),
            "the first fix subject, newest first, not the first subject"
        );
        assert_eq!(
            fixer_phase(Some("Fix phase 12 findings"), &strs(&["fix(13): WR-01"])),
            Some(phase("12")),
            "the description outranks the commits"
        );
        assert_eq!(fixer_phase(Some("Fix review findings"), &[]), None);
        assert_eq!(fixer_phase(None, &strs(&["docs(12): x"])), None);
        assert_eq!(
            fixer_phase(Some("phase ../../etc"), &[]),
            None,
            "only digits are ever a phase"
        );
    }

    #[test]
    fn only_the_phases_own_code_review_is_the_review() {
        assert!(is_code_review_name("12-REVIEW.md", &phase("12")));
        assert!(is_code_review_name("05-REVIEW.md", &phase("5")));
        assert!(is_code_review_name("07.1-REVIEW.md", &phase("7.1")));
        for other in [
            "12-EVAL-REVIEW.md",
            "12-UI-REVIEW.md",
            "12-REVIEW-FIX.md",
            // gsd-core 1.15.0's per-finding ledger, a sibling of the review.
            "12-REVIEW-DISPOSITION.md",
            "13-REVIEW.md",
            "07-REVIEW.md",
            "REVIEW.md",
            "-REVIEW.md",
            "x12-REVIEW.md",
        ] {
            let target = if other.starts_with("07") {
                phase("7.1")
            } else {
                phase("12")
            };
            assert!(!is_code_review_name(other, &target), "{other}");
        }
    }

    #[test]
    fn carried_findings_join_the_review() {
        let base = "---\nfindings:\n  total: 2\n---\n\n### CR-08: a\n\n### WR-09: b\n";
        let mut review = parse_review(base).expect("the total parses");
        review.carry(
            "# Findings carried from earlier review passes\n\n### WR-07: old\n\n```\n### WR-55: quoted\n```\n\n### WR-9: listed in both\n",
        );
        assert_eq!(
            review.total, 3,
            "WR-07 joins; WR-09 is in the review already"
        );
        assert_eq!(fixed_count(&ids(&["WR-07", "CR-08", "WR-55"]), &review), 2);
    }

    #[test]
    fn only_the_phases_own_carried_file_is_read() {
        assert!(is_carried_name("05-REVIEW-CARRIED.md", &phase("5")));
        for other in ["06-REVIEW-CARRIED.md", "05-REVIEW.md", "REVIEW-CARRIED.md"] {
            assert!(!is_carried_name(other, &phase("5")), "{other}");
        }
    }

    #[test]
    fn only_the_current_reviews_findings_count_and_never_past_the_total() {
        let review = parse_review(
            "---\nfindings:\n  total: 3\n---\n\n### CR-01: a\n\n### WR-01: b\n\n#### WR-09: not a finding heading\n### WR-2: c\n",
        )
        .expect("the total parses");
        assert_eq!(review.total, 3);
        let collected = ids(&["CR-01", "WR-1", "WR-01", "WR-05", "IN-07"]);
        assert_eq!(
            fixed_count(&collected, &review),
            2,
            "CR-01 and WR-01 (in either padding); WR-05 and IN-07 are an earlier review's"
        );

        let headless = parse_review("---\nfindings:\n  total: 2\n---\n").expect("the total parses");
        assert!(headless.findings.is_empty());
        assert_eq!(
            fixed_count(&ids(&["CR-01", "WR-01", "WR-05"]), &headless),
            2,
            "no headings to intersect with: every id, clamped to the total"
        );
    }
}
