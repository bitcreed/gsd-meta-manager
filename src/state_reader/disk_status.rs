use super::fence;
use super::owner_items::markdown::split_table_row;
use super::phase_identity::{
    bracket_dir_token, bracket_key, custom_fold, is_custom_shaped, IdentityConfig, IdentityContext,
};
use super::phase_num::{letter_phase_key, PhaseIdConvention, PhaseNum};
use super::plan_waves;
use super::review_ledger;
use super::roadmap_md::{
    active_milestone_index, label_names_milestone, live_milestone_index_of, parse_roadmap_phases,
    parse_shipped_phases, roadmap_milestones_in, RoadmapMilestone, RoadmapPhase,
};
use super::state_md::declared_milestone;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// GSD's eight-state phase vocabulary, in workflow order (matching `init.cjs`). `Ord` is derived
/// and comparisons read the rank: insert a new variant at its semantic position, never append it
/// (`test_disk_status_ordering` pins this).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum DiskStatus {
    #[default]
    NoDirectory,
    Empty,
    Discussed,
    Researched,
    Planned,
    Partial,
    /// Implementation complete, verification not yet passed: GSD's `executed`. Sits between
    /// [`DiskStatus::Partial`] and [`DiskStatus::Complete`].
    Executed,
    /// Implementation complete AND verification passed: GSD's `complete`.
    Complete,
}

/// `status` of a phase's `*-VERIFICATION.md`, matching gsd-core 1.15.0's
/// `VERIFICATION_ROUTING_TABLE` keys. Unknown values are kept, so a new GSD status stays visible.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VerificationStatus {
    /// No report, no closed leading frontmatter or no `status` key: never an error, never a pass.
    #[default]
    Missing,
    /// The only value that admits `DiskStatus::Complete`.
    Passed,
    /// Upstream reads a `gaps_found` report whose input fingerprint moved as `stale`; not modelled
    /// here.
    GapsFound,
    /// The verifier needs a human judgement.
    HumanNeeded,
    /// Read only from a literal `status: stale` (remedy: `/gsd-execute-phase N`); upstream's
    /// derived staleness is not modelled.
    Stale,
    /// The leading block is closed but not YAML (or says `unparseable`): a surviving `status:
    /// passed` line must never be believed.
    Unparseable,
    /// Carried verbatim; never counts as passing.
    Unknown(String),
}

impl VerificationStatus {
    /// Case-insensitive on the known values.
    pub fn from_raw(raw: &str) -> Self {
        let trimmed = frontmatter_scalar(raw);
        match trimmed.to_ascii_lowercase().as_str() {
            "passed" => VerificationStatus::Passed,
            "gaps_found" => VerificationStatus::GapsFound,
            "human_needed" => VerificationStatus::HumanNeeded,
            "stale" => VerificationStatus::Stale,
            "unparseable" => VerificationStatus::Unparseable,
            "missing" => VerificationStatus::Missing,
            _ => VerificationStatus::Unknown(trimmed.to_string()),
        }
    }

    /// A stable identifier: later readers grep for it.
    pub fn as_str(&self) -> &str {
        match self {
            VerificationStatus::Missing => "missing",
            VerificationStatus::Passed => "passed",
            VerificationStatus::GapsFound => "gaps_found",
            VerificationStatus::HumanNeeded => "human_needed",
            VerificationStatus::Stale => "stale",
            VerificationStatus::Unparseable => "unparseable",
            VerificationStatus::Unknown(observed) => observed,
        }
    }

    /// The one definition of the completion rule.
    pub fn is_passed(&self) -> bool {
        matches!(self, VerificationStatus::Passed)
    }
}

/// UAT statuses: `uat-predicate.cjs`'s outstanding set plus tolerant ones; unknown values are
/// carried verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UatStatus {
    /// No `*-UAT.md`, no leading frontmatter block, or no `status` key.
    #[default]
    Missing,
    Partial,
    Diagnosed,
    Pending,
    Blocked,
    InProgress,
    Failed,
    /// Written by `/gsd-verify-work` while items are open: outstanding for the owner, but never
    /// gates the router.
    Testing,
    /// Not outstanding: `deferred`, for one, is a human's decision to proceed.
    Other(String),
}

impl UatStatus {
    /// Case-insensitive on the known values.
    pub fn from_raw(raw: &str) -> Self {
        let trimmed = frontmatter_scalar(raw);
        match trimmed.to_ascii_lowercase().as_str() {
            "partial" => UatStatus::Partial,
            "diagnosed" => UatStatus::Diagnosed,
            "pending" => UatStatus::Pending,
            "blocked" => UatStatus::Blocked,
            "in_progress" => UatStatus::InProgress,
            "failed" => UatStatus::Failed,
            "testing" => UatStatus::Testing,
            _ => UatStatus::Other(trimmed.to_string()),
        }
    }

    /// A stable identifier: later readers grep for it.
    pub fn as_str(&self) -> &str {
        match self {
            UatStatus::Missing => "missing",
            UatStatus::Partial => "partial",
            UatStatus::Diagnosed => "diagnosed",
            UatStatus::Pending => "pending",
            UatStatus::Blocked => "blocked",
            UatStatus::InProgress => "in_progress",
            UatStatus::Failed => "failed",
            UatStatus::Testing => "testing",
            UatStatus::Other(observed) => observed,
        }
    }

    /// `uat-predicate.cjs`'s `BLOCKING_UAT_FM_STATUSES`, as written: the router's outstanding-UAT
    /// gate.
    pub fn is_upstream_blocking(&self) -> bool {
        matches!(
            self,
            UatStatus::Partial
                | UatStatus::Diagnosed
                | UatStatus::Pending
                | UatStatus::Blocked
                | UatStatus::InProgress
                | UatStatus::Failed
        )
    }

    /// The upstream set plus [`UatStatus::Testing`]. The open-item check lives in the owner reader.
    pub fn is_owner_outstanding(&self) -> bool {
        self.is_upstream_blocking() || matches!(self, UatStatus::Testing)
    }
}

fn strip_one_quote_pair(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.trim();
        }
    }
    value
}

/// Planned and realised token cost of one plan; a row exists only if at least one number was found.
/// `id` is third-party filename text: render [`PlanTokens::label`] through `shown()`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanTokens {
    pub id: String,
    pub estimate: Option<u64>,
    pub actual: Option<u64>,
}

impl PlanTokens {
    /// Zero-padded `NN-MM` when indexed, else the raw id, `PLAN` for the empty id.
    pub fn label(&self) -> String {
        if let Some((phase, plan)) = plan_index(&self.id) {
            return format!("{}-{plan:02}", phase.padded());
        }
        if self.id.is_empty() {
            return "PLAN".to_string();
        }
        self.id.clone()
    }
}

/// One surviving plan. `title` is another project's text; `objective_line` is 1-based, for
/// `$EDITOR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanMeta {
    pub id: String,
    pub title: Option<crate::text::Untrusted>,
    pub objective_line: Option<usize>,
    pub wave: Option<u32>,
}

/// A plan waiting on halted plans; ids as in [`DiskInference::plans`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanBlockedBy {
    pub id: String,
    pub blocked_by: Vec<String>,
}

/// In characters.
const MAX_PLAN_TITLE_CHARS: usize = 160;

/// The frontmatter `title:`, else the first sentence after `<objective>`. H1 headings are
/// deliberately not consulted.
fn plan_title(content: &str) -> Option<String> {
    let cap = |s: &str| -> Option<String> {
        let t: String = s.trim().chars().take(MAX_PLAN_TITLE_CHARS).collect();
        let t = t.trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    if let Some(title) = leading_frontmatter_value(content, "title") {
        let title = title.trim().trim_matches(|c| c == '"' || c == '\'');
        if let Some(t) = cap(title) {
            return Some(t);
        }
    }
    let line = objective_line(content)?;
    let mut rest = content.lines().skip(line - 1);
    let tag_line = rest.next()?;
    let after_tag = tag_line
        .split_once("<objective>")
        .map(|(_, r)| r)
        .unwrap_or("");
    let first = std::iter::once(after_tag)
        .chain(rest)
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    if first.starts_with("</objective>") {
        return None;
    }
    let text = first.replace("**", "").replace('`', "");
    let cut = [": ", ". "]
        .iter()
        .filter_map(|b| text.find(b))
        .min()
        .unwrap_or(text.len());
    let sentence = text[..cut].trim().trim_end_matches(['.', ':']);
    cap(sentence)
}

/// 1-based; a tag inside a code fence does not count.
fn objective_line(content: &str) -> Option<usize> {
    let mut in_fence = false;
    for (index, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence && trimmed.starts_with("<objective>") {
            return Some(index + 1);
        }
    }
    None
}

/// Finding counts of a phase's `*-REVIEW-DISPOSITION.md`; see
/// [`DiskInference::review_disposition`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReviewDisposition {
    pub open: u32,
    pub fixed: u32,
    pub skipped: u32,
    pub deferred: u32,
}

impl ReviewDisposition {
    pub fn total(&self) -> u32 {
        self.open + self.fixed + self.skipped + self.deferred
    }
}

/// Same value as `crate::agents::fixers::REVIEW_READ_CAP`; not imported, since `state_reader` does
/// not depend on `agents`.
const REVIEW_DISPOSITION_READ_CAP: u64 = 256 * 1024;

/// Counts the table's rows, not the frontmatter, because a person edits the table. An unknown
/// disposition counts as open, so a typo never hides a finding.
fn parse_review_disposition(content: &str) -> Option<ReviewDisposition> {
    let mut counts = ReviewDisposition::default();
    let mut seen: HashSet<&str> = HashSet::new();
    for row in review_ledger::table_rows(content) {
        if !review_ledger::row_id(row).is_some_and(|id| seen.insert(id)) {
            continue;
        }
        match review_ledger::row_disposition(row) {
            Some("fixed") => counts.fixed += 1,
            Some("skipped") => counts.skipped += 1,
            Some("deferred") => counts.deferred += 1,
            _ => counts.open += 1,
        }
    }
    (counts.total() > 0).then_some(counts)
}

/// Reads a file of a possibly foreign project: never blocks on a FIFO, errors on non-regular files
/// and above [`READ_TEXT_CAP`]. Follows symlinks. Growing documents use [`read_document`].
pub(crate) fn read_text_file(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_text_file_capped(path, READ_TEXT_CAP)
}

/// Exactly `cap` bytes are read; one byte more is an error.
pub(crate) fn read_text_file_capped(path: impl AsRef<Path>, cap: u64) -> std::io::Result<String> {
    use std::io::Read;
    let file = open_regular_file(path.as_ref())?;
    let too_large =
        || std::io::Error::new(std::io::ErrorKind::InvalidInput, "larger than the read cap");
    let len = file.metadata()?.len();
    if len > cap {
        return Err(too_large());
    }
    // Bound the read too, as the file can grow after the check. Pre-sized: `Take` gives no size
    // hint.
    let mut text = String::with_capacity(len as usize + 1);
    file.take(cap + 1).read_to_string(&mut text)?;
    if text.len() as u64 > cap {
        return Err(too_large());
    }
    Ok(text)
}

/// Never blocks on a writerless FIFO and refuses non-regular files, checked on the open handle.
/// Follows symlinks.
pub(crate) fn open_regular_file(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NONBLOCK.bits();
        let custom = i32::try_from(flags)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "open flags"))?;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(custom)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// The most [`read_text_file`] reads: 1 MiB, the cap of the owner-items reader.
const READ_TEXT_CAP: u64 = 1 << 20;

/// [`read_text_file`] for the documents that grow with a project, under
/// [`DOCUMENT_READ_CAP`].
pub(crate) fn read_document(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_text_file_capped(path, DOCUMENT_READ_CAP)
}

/// Far above a real STATE.md, ROADMAP.md or queue file (STATE.md nears 1 MiB); a queue over it can
/// be neither shown nor edited.
pub(crate) const DOCUMENT_READ_CAP: u64 = 16 << 20;

/// Only the sorted-first ledger in `names` is counted.
fn read_review_disposition(phase_dir: &Path, mut names: Vec<String>) -> Option<ReviewDisposition> {
    use std::io::Read;
    names.sort();
    let file = open_regular_file(&phase_dir.join(names.first()?)).ok()?;
    let mut bytes = Vec::new();
    file.take(REVIEW_DISPOSITION_READ_CAP)
        .read_to_end(&mut bytes)
        .ok()?;
    parse_review_disposition(&String::from_utf8_lossy(&bytes))
}

const MAX_WAVES_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskInference {
    pub status: DiskStatus,
    /// Directories claiming this phase number if more than one, else 0; none was read (gsd-core
    /// refuses). Live ones give `NoDirectory`, archived ones `Complete`.
    pub ambiguous_dirs: u32,
    pub plan_count: u32,
    pub summary_count: u32,
    pub has_plans: bool,
    pub has_summaries: bool,
    pub has_context: bool,
    /// A `*-CONTEXT-DRAFT.md` without CONTEXT.md: a set-aside discussion, which GSD sends back to
    /// discuss-phase.
    pub has_context_draft: bool,
    pub has_research: bool,
    pub has_verification: bool,
    /// What the report concluded; `has_verification` only says it exists and must not be read as
    /// completion.
    pub verification_status: VerificationStatus,
    pub has_security: bool,
    pub has_uat: bool,
    /// The gate predicate is [`UatStatus::is_upstream_blocking`].
    pub uat_status: UatStatus,
    /// `.continue-here.md` with a blocking-severity row. Never a file-existence or substring check:
    /// stale all-advisory markers exist and would park every run.
    pub continue_here_blocking: bool,
    pub has_spec: bool,
    pub has_eval_review: bool,
    /// Sub-stage artifacts (per /gsd-settings Planning + Execution toggles).
    pub has_patterns: bool,
    pub has_plan_check: bool,
    pub has_validation: bool,
    pub has_ui_spec: bool,
    pub has_ui_check: bool,
    pub has_ai_spec: bool,
    pub has_review: bool,
    /// Counted from the ledger's table (what a human edits), not its frontmatter. Display only;
    /// never sets `has_review`.
    pub review_disposition: Option<ReviewDisposition>,
    pub has_ui_review: bool,
    /// GSD 1.8.0 informational artifacts — never affect plan/summary counts.
    pub has_coverage: bool,
    pub has_windows: bool,
    pub has_deferred_items: bool,
    pub has_skeleton: bool,
    /// One row per surviving plan with an estimate or actual. Sorted by plan index: `PartialEq`
    /// suppresses spurious "Updated", and `HashSet` order is unstable.
    pub plan_tokens: Vec<PlanTokens>,
    /// Surviving plans grouped by their `wave:`; empty if none declares one. Sorted, as
    /// [`DiskInference::plan_tokens`] is.
    pub plan_waves: Vec<plan_waves::PlanWave>,
    /// Ids of plans with a paired summary, as in [`DiskInference::plan_waves`]; the length is
    /// `summary_count`. Sorted.
    pub summarized_plans: Vec<String>,
    /// Summarized plans whose SUMMARY says `status: halted`, a designed stop; still counted.
    /// Sorted.
    pub halted_plans: Vec<String>,
    /// Plans whose only summaries say `status: blocked`: still open and in no count. Sorted.
    pub blocked_plans: Vec<String>,
    /// Plans downstream of a halted plan through `depends_on`; surviving ids only, sorted.
    pub blocked_by: Vec<PlanBlockedBy>,
    /// Every surviving plan, sorted by plan index, as [`DiskInference::plan_tokens`] is.
    pub plans: Vec<PlanMeta>,
    /// `waves.json`, parsed once here; `None` if absent, unparsable, over 1 MiB or without waves.
    /// The Waves pane never reads disk.
    pub waves_manifest: Option<plan_waves::WavesManifest>,
}

/// Raw value (quotes and comment kept) of a column-zero key in the leading frontmatter; use
/// [`leading_frontmatter_scalar`] to compare or parse.
/// Deliberately no whole-file search or indent trimming: a fenced example or nested `status:
/// passed` would count as verification.
pub(crate) fn leading_frontmatter_value(content: &str, key: &str) -> Option<String> {
    for line in fence::leading_lines(content)? {
        // Column zero only: an indented `status:` is another key.
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        if let Some((found, value)) = line.split_once(':') {
            if found == key {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

/// GSD slugs a plan's stem (`13-01-slug`) but not its summary's (`13-01`), so they pair on the
/// numeric `NN-MM` index; `None` falls back to the exact stem.
/// Deliberately no `M-NN` grammar: gsd-core has none either.
pub(crate) fn plan_index(stem: &str) -> Option<(super::phase_num::PhaseNum, u32)> {
    let mut parts = stem.splitn(3, '-');
    let phase = super::phase_num::PhaseNum::parse(parts.next()?)?;
    let plan = parts.next()?.parse::<u32>().ok()?;
    Some((phase, plan))
}

/// [`plan_index`] for a bracket stem (`GSD.02-05-01`), only when its key is the directory's own, so
/// another milestone's stem pairs with nothing.
fn bracket_plan_index(
    stem: &str,
    dir_key: Option<&str>,
) -> Option<(super::phase_num::PhaseNum, u32)> {
    let dir_key = dir_key?;
    if bracket_key(stem)? != dir_key {
        return None;
    }
    let (_, rest) = stem.split_once('-')?;
    plan_index(rest)
}

/// Plan number of a custom owner's stem (`AUTH-01` is 1; `SETUP-2` also writes `02-01`). Used only
/// where [`plan_index`] abstains.
pub(crate) fn plan_pair_key(stem: &str, owner: &str) -> Option<u32> {
    let mut prefixes = vec![owner.to_string()];
    let normalized = upstream_normalize_phase_name(owner);
    if normalized != owner {
        prefixes.push(normalized);
    }
    prefixes.iter().find_map(|prefix| {
        let rest = stem.strip_prefix(prefix.as_str())?.strip_prefix('-')?;
        let number = rest.split('-').next()?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
            .then(|| number.parse::<u32>().ok())
            .flatten()
    })
}

/// `key` as a direct child of `parent` in the leading frontmatter; blank and comment lines end
/// nothing, deeper nesting is another key. Any miss is `None`.
pub(crate) fn leading_frontmatter_nested_value(
    content: &str,
    parent: &str,
    key: &str,
) -> Option<String> {
    let mut in_block = false;
    let mut block_indent: Option<usize> = None;
    for line in fence::leading_lines(content)? {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            if in_block {
                return None;
            }
            if let Some((found, value)) = line.split_once(':') {
                if found == parent && value.trim().is_empty() {
                    in_block = true;
                }
            }
            continue;
        }
        if !in_block {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let level = *block_indent.get_or_insert(indent);
        if indent != level {
            continue;
        }
        if let Some((found, value)) = trimmed.split_once(':') {
            if found.trim() == key {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

/// `tokens` of the `estimate` or `actuals` block; anything unparsable is `None`, as a guess is
/// worse than nothing. `raw_tokens` is a different key.
fn frontmatter_token_count(content: &str, parent: &str) -> Option<u64> {
    let raw = leading_frontmatter_nested_value(content, parent, "tokens")?;
    strip_trailing_yaml_comment(&raw)
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim()
        .parse::<u64>()
        .ok()
}

/// A `status: superseded` plan (GSD 1.8.0) never gets a summary, so it is left out of both counts.
fn plan_frontmatter_superseded(content: &str) -> bool {
    leading_frontmatter_scalar(content, "status")
        .is_some_and(|value| value.eq_ignore_ascii_case("superseded"))
}

/// A `#` starts a comment only at the start or after whitespace (`halted#nospace` keeps it), and
/// not inside quotes.
fn strip_trailing_yaml_comment(raw: &str) -> &str {
    if let Some(quote) = raw.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        if let Some(inner_len) = raw[1..].find(quote) {
            let (quoted, rest) = raw.split_at(inner_len + 2);
            let rest = rest.trim_start();
            if rest.is_empty() || rest.starts_with('#') {
                return quoted;
            }
        }
    }
    let mut at_comment_start = true;
    for (index, ch) in raw.char_indices() {
        if ch == '#' && at_comment_start {
            return raw[..index].trim_end();
        }
        at_comment_start = ch.is_whitespace();
    }
    raw
}

/// Trimmed, without the trailing comment and one quote pair.
fn frontmatter_scalar(raw: &str) -> &str {
    strip_one_quote_pair(strip_trailing_yaml_comment(raw.trim()))
}

/// `2 # c`, `"2"` and `2` all read as `2`; a comment-only value is empty.
pub(crate) fn leading_frontmatter_scalar(content: &str, key: &str) -> Option<String> {
    leading_frontmatter_value(content, key).map(|raw| frontmatter_scalar(&raw).to_string())
}

/// Lowercased, as gsd-core reads a halt or a block.
fn summary_status(content: &str) -> Option<String> {
    leading_frontmatter_scalar(content, "status").map(|value| value.to_ascii_lowercase())
}

/// A designed stop: the plan still has a completion record, so it stays summarized.
fn summary_is_halted(content: &str) -> bool {
    summary_status(content).as_deref() == Some("halted")
}

/// A failure record, not a completion record: it counts toward nothing.
fn summary_is_blocked(content: &str) -> bool {
    summary_status(content).as_deref() == Some("blocked")
}

const MAX_DEPENDS_ON_TOKENS: usize = 256;

/// Line scan of the leading block's column-zero `depends_on:`: flow list, `- item` lines or one
/// scalar. Of a flow list spanning lines only the first is read.
fn plan_depends_on(content: &str) -> Vec<String> {
    let Some(mut lines) = fence::leading_lines(content) else {
        return Vec::new();
    };
    let clean = |raw: &str| -> Option<String> {
        let token = frontmatter_scalar(raw);
        (!token.is_empty()).then(|| token.to_string())
    };
    let mut tokens: Vec<String> = Vec::new();
    while let Some(line) = lines.next() {
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key != "depends_on" {
            continue;
        }
        let value = strip_trailing_yaml_comment(value.trim()).trim();
        if let Some(inner) = value.strip_prefix('[') {
            let inner = inner.rsplit_once(']').map_or(inner, |(head, _)| head);
            tokens.extend(inner.split(',').filter_map(clean));
        } else if value.is_empty() {
            for item in lines.by_ref() {
                let indented = item.starts_with(char::is_whitespace);
                let item = item.trim();
                if item.is_empty() || item.starts_with('#') || item == "-" {
                    continue;
                }
                let entry = item.strip_prefix("- ");
                if !indented && entry.is_none() {
                    break;
                }
                if let Some(rest) = entry {
                    tokens.extend(clean(rest));
                    if tokens.len() >= MAX_DEPENDS_ON_TOKENS {
                        break;
                    }
                }
            }
        } else {
            tokens.extend(clean(value));
        }
        break;
    }
    tokens.truncate(MAX_DEPENDS_ON_TOKENS);
    tokens
}

struct HaltNode {
    id: String,
    depends_on: Vec<String>,
    halted: bool,
}

/// Port of upstream `computeHaltPropagation`: id to the halted plans blocking it. A node in or
/// behind a cycle, not halted itself, fails closed: its direct dependencies, or itself.
fn halt_propagation(nodes: &[HaltNode]) -> HashMap<String, Vec<String>> {
    let by_id: HashMap<&str, &HaltNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut in_degree: HashMap<&str, usize> = HashMap::new();
    let mut adjacent: HashMap<&str, Vec<&str>> = HashMap::new();
    for node in nodes {
        in_degree.entry(node.id.as_str()).or_insert(0);
        adjacent.entry(node.id.as_str()).or_default();
        for dep in &node.depends_on {
            if !by_id.contains_key(dep.as_str()) {
                continue;
            }
            adjacent
                .entry(dep.as_str())
                .or_default()
                .push(node.id.as_str());
            *in_degree.entry(node.id.as_str()).or_insert(0) += 1;
        }
    }
    let mut order: Vec<&str> = nodes
        .iter()
        .filter(|n| in_degree.get(n.id.as_str()).copied().unwrap_or(0) == 0)
        .map(|n| n.id.as_str())
        .collect();
    let mut head = 0;
    while head < order.len() {
        let current = order[head];
        head += 1;
        for dependent in adjacent.get(current).cloned().unwrap_or_default() {
            if let Some(degree) = in_degree.get_mut(dependent) {
                *degree -= 1;
                if *degree == 0 {
                    order.push(dependent);
                }
            }
        }
    }

    let mut blocked_by: HashMap<String, Vec<String>> = HashMap::new();
    for id in &order {
        let Some(node) = by_id.get(id) else { continue };
        let mut causes: Vec<String> = Vec::new();
        for dep in &node.depends_on {
            let Some(dep_node) = by_id.get(dep.as_str()) else {
                continue;
            };
            if dep_node.halted && !causes.contains(dep) {
                causes.push(dep.clone());
            }
            for cause in blocked_by.get(dep).into_iter().flatten() {
                if !causes.contains(cause) {
                    causes.push(cause.clone());
                }
            }
        }
        if !causes.is_empty() {
            blocked_by.insert((*id).to_string(), causes);
        }
    }
    if order.len() < nodes.len() {
        let in_order: HashSet<&str> = order.iter().copied().collect();
        for node in nodes {
            if in_order.contains(node.id.as_str()) || node.halted {
                continue;
            }
            let mut causes: Vec<String> = node
                .depends_on
                .iter()
                .filter(|dep| by_id.contains_key(dep.as_str()))
                .cloned()
                .collect();
            causes.sort();
            causes.dedup();
            if causes.is_empty() {
                causes.push(node.id.clone());
            }
            blocked_by.insert(node.id.clone(), causes);
        }
    }
    blocked_by
}

/// Status of the report [`select_phase_report`] chose. A closed non-YAML block is `Unparseable`,
/// checked before the line scan so a surviving `status: passed` is never believed; an unterminated
/// block is `Missing`.
fn read_verification_status(phase_dir: &Path, picked: Option<&str>) -> VerificationStatus {
    let Some(content) = picked.and_then(|name| read_text_file(phase_dir.join(name)).ok()) else {
        return VerificationStatus::Missing;
    };
    verification_status_of(&content)
}

/// Port of gsd-core's `resolvePhaseArtifactFile`: the report named by the directory's phase token
/// (as written, then normalized), else the first dashed one of this phase, else `<bare>`.
/// Another phase's report is never picked, and only listed names are returned, never a path built
/// from the untrusted directory name.
fn select_phase_report<'a>(
    phase_dir: &Path,
    names: &'a [String],
    bare: &str,
    convention: PhaseIdConvention,
) -> Option<&'a str> {
    let suffix = format!("-{bare}");
    let mut dashed: Vec<&'a str> = names
        .iter()
        .map(String::as_str)
        .filter(|n| n.ends_with(&suffix))
        .collect();
    dashed.sort_unstable();
    if !dashed.is_empty() {
        let dir_name = phase_dir.file_name().and_then(|n| n.to_str());
        if let Some(dir_name) = dir_name {
            let token = match convention {
                PhaseIdConvention::Bracket => {
                    bracket_dir_token(dir_name).unwrap_or_else(|| upstream_dir_token(dir_name))
                }
                PhaseIdConvention::Legacy | PhaseIdConvention::MilestonePrefixed => {
                    upstream_dir_token(dir_name)
                }
            };
            let normalized = upstream_normalize_phase_name(&token);
            for spelling in [token, normalized] {
                let wanted = format!("{spelling}{suffix}");
                if let Some(hit) = dashed.iter().copied().find(|n| *n == wanted) {
                    return Some(hit);
                }
            }
        }
        let own = dashed.iter().copied().find(|n| {
            dir_name.is_none_or(|dir| upstream_is_phase_artifact_with(n, dir, convention))
        });
        if own.is_some() {
            return own;
        }
    }
    names.iter().map(String::as_str).find(|n| *n == bare)
}

/// Anchors and aliases are accepted, unlike in gsd-core: who can plant such a file can write a
/// clean one, and `serde_yml`'s expansion limit ends an alias bomb.
fn verification_status_of(content: &str) -> VerificationStatus {
    match fence::locate(content) {
        Some(block) if block.closed => {
            if fence::parse(&content[block.body]).is_err() {
                return VerificationStatus::Unparseable;
            }
            leading_frontmatter_value(content, "status")
                .map(|raw| VerificationStatus::from_raw(&raw))
                .unwrap_or_default()
        }
        _ => VerificationStatus::Missing,
    }
}

/// Same selection and parse as [`read_verification_status`]; every failure is `Missing`.
fn read_uat_status(phase_dir: &Path, picked: Option<&str>) -> UatStatus {
    picked
        .and_then(|name| read_text_file(phase_dir.join(name)).ok())
        .and_then(|content| leading_frontmatter_value(&content, "status"))
        .map(|raw| UatStatus::from_raw(&raw))
        .unwrap_or_default()
}

fn normalize_cell(cell: &str) -> String {
    cell.trim()
        .trim_matches('*')
        .trim_matches('`')
        .trim()
        .to_ascii_lowercase()
}

fn is_alignment_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':')
        })
}

/// A blocking row, never a mention: a `severity: blocking` line or a `Severity` table cell. A
/// substring search would hit prose such as `async_blocking_guard.rs`.
fn continue_here_has_blocking_row(content: &str) -> bool {
    let mut severity_column: Option<usize> = None;

    for line in content.lines() {
        let trimmed = line.trim();

        if trimmed.starts_with('|') {
            let cells = split_table_row(trimmed);
            if is_alignment_row(&cells) {
                continue;
            }
            match severity_column {
                Some(index) => {
                    if cells.get(index).map(|c| normalize_cell(c)).as_deref() == Some("blocking") {
                        return true;
                    }
                }
                None => {
                    severity_column = cells
                        .iter()
                        .position(|cell| normalize_cell(cell) == "severity");
                }
            }
            continue;
        }

        // A non-table line ends the table, so later rows are never read against an earlier column
        // index.
        severity_column = None;

        if let Some((key, value)) = trimmed.split_once(':') {
            let key = key.trim_start_matches(['-', '*', ' ']).trim();
            if key.eq_ignore_ascii_case("severity") && normalize_cell(value) == "blocking" {
                return true;
            }
        }
    }

    false
}

/// An absent or unreadable marker is no gate.
fn phase_continue_here_blocking(phase_dir: &Path) -> bool {
    read_text_file(phase_dir.join(".continue-here.md"))
        .map(|content| continue_here_has_blocking_row(&content))
        .unwrap_or(false)
}

/// Infers the status from the directory's artifacts, following GSD's `roadmap.cjs`.
pub fn infer_disk_status(phase_dir: &Path) -> DiskInference {
    infer_disk_status_with(phase_dir, PhaseIdConvention::Legacy)
}

pub(crate) fn infer_disk_status_with(
    phase_dir: &Path,
    convention: PhaseIdConvention,
) -> DiskInference {
    infer_disk_status_owned(phase_dir, convention, None)
}

/// Plans and summaries of a custom-owned directory may also pair by the `<owner>-NN` stem; `None`
/// is the numeric scan.
pub(crate) fn infer_disk_status_owned(
    phase_dir: &Path,
    convention: PhaseIdConvention,
    owner: Option<&str>,
) -> DiskInference {
    if !phase_dir.is_dir() {
        return DiskInference {
            status: DiskStatus::NoDirectory,
            ..Default::default()
        };
    }

    let entries = match std::fs::read_dir(phase_dir) {
        Ok(entries) => entries,
        Err(_) => {
            return DiskInference {
                status: DiskStatus::NoDirectory,
                ..Default::default()
            }
        }
    };

    // Surviving plan ids first, then only summaries that match one. Summaries lack the plan's slug,
    // hence `plan_indices` as a second key.
    let mut plan_ids: HashSet<String> = HashSet::new();
    let mut plan_indices: HashMap<(super::phase_num::PhaseNum, u32), Vec<String>> = HashMap::new();
    // Consulted only where `plan_index` abstains: it reads no custom stem.
    let mut owner_plan_indices: HashMap<u32, Vec<String>> = HashMap::new();
    let mut summary_names: Vec<String> = Vec::new();
    let mut plan_estimates: HashMap<String, u64> = HashMap::new();
    // An unreadable plan gets a `None` wave rather than disappearing.
    let mut plan_wave_entries: Vec<(String, Option<u32>)> = Vec::new();
    let mut plans: Vec<PlanMeta> = Vec::new();
    let mut plan_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut waves_manifest: Option<plan_waves::WavesManifest> = None;
    // Collected, not flagged: the status is inside the file, and which file is read is decided
    // after the scan.
    let mut verification_names: Vec<String> = Vec::new();
    let mut uat_names: Vec<String> = Vec::new();
    let mut disposition_names: Vec<String> = Vec::new();
    // Scopes CONTEXT, RESEARCH and the report picks to this phase; non-UTF-8 means unscoped.
    // PLAN/SUMMARY numbers are plan sequences, so counting stays unscoped.
    let phase_dir_name = phase_dir.file_name().and_then(|n| n.to_str());
    let is_own =
        |name: &str| phase_dir_name.is_none_or(|dir| upstream_is_phase_artifact(name, dir));
    // Bracket plans may use `GSD.02-05-01` or `05-01` stems; both pair through one `(phase, plan)`
    // index.
    let dir_bracket_key = (convention == PhaseIdConvention::Bracket)
        .then(|| phase_dir_name.and_then(bracket_key))
        .flatten();
    let index_of = |stem: &str| {
        plan_index(stem).or_else(|| bracket_plan_index(stem, dir_bracket_key.as_deref()))
    };
    let mut has_context = false;
    let mut has_draft = false;
    let mut has_research = false;
    let mut has_patterns = false;
    let mut has_plan_check = false;
    let mut has_validation = false;
    let mut has_ui_spec = false;
    let mut has_ui_check = false;
    let mut has_ai_spec = false;
    let mut has_review = false;
    let mut has_ui_review = false;
    let mut has_security = false;
    let mut has_spec = false;
    let mut has_eval_review = false;
    let mut has_coverage = false;
    let mut has_windows = false;
    let mut has_deferred_items = false;
    let mut has_skeleton = false;

    for entry in entries.flatten() {
        let name = match entry.file_name().into_string() {
            Ok(n) => n,
            Err(_) => continue,
        };

        if entry.file_type().map(|t| t.is_dir()).unwrap_or(true) {
            continue;
        }

        // `waves.json`, parsed once per refresh rather than per frame; oversized or empty reads as
        // none.
        if name == "waves.json" {
            let small = entry
                .metadata()
                .map(|m| m.len() <= MAX_WAVES_MANIFEST_BYTES)
                .unwrap_or(false);
            if small {
                waves_manifest = read_text_file(entry.path())
                    .ok()
                    .and_then(|raw| plan_waves::parse_waves_manifest(&raw))
                    .filter(|m| !m.waves.is_empty());
            }
            continue;
        }

        // Must precede the `*REVIEW` arms and never set `has_review`: it records findings, it is
        // not a review.
        if name == "REVIEW-DISPOSITION.md" || name.ends_with("-REVIEW-DISPOSITION.md") {
            disposition_names.push(name);
            continue;
        }
        // Matched before the generic SUMMARY/PLAN arms so nothing is counted twice.
        if name == "UI-REVIEW.md" || name.ends_with("-UI-REVIEW.md") {
            has_ui_review = true;
            continue;
        }
        if name == "EVAL-REVIEW.md" || name.ends_with("-EVAL-REVIEW.md") {
            has_eval_review = true;
            continue;
        }
        // PLAN-REVIEW is neither a plan nor a code review but shares their suffixes: skip it first.
        if name == "PLAN-REVIEW.md" || name.ends_with("-PLAN-REVIEW.md") {
            continue;
        }
        if name == "REVIEW.md" || name.ends_with("-REVIEW.md") {
            has_review = true;
            continue;
        }
        if name == "UI-SPEC.md" || name.ends_with("-UI-SPEC.md") {
            has_ui_spec = true;
            continue;
        }
        if name == "UI-CHECK.md" || name.ends_with("-UI-CHECK.md") {
            has_ui_check = true;
            continue;
        }
        if name == "AI-SPEC.md" || name.ends_with("-AI-SPEC.md") {
            has_ai_spec = true;
            continue;
        }
        if name == "SPEC.md" || name.ends_with("-SPEC.md") {
            has_spec = true;
            continue;
        }
        if name == "PATTERNS.md" || name.ends_with("-PATTERNS.md") {
            has_patterns = true;
            continue;
        }
        if name == "PLAN-CHECK.md" || name.ends_with("-PLAN-CHECK.md") {
            has_plan_check = true;
            continue;
        }
        if name == "VALIDATION.md" || name.ends_with("-VALIDATION.md") {
            has_validation = true;
            continue;
        }
        if name == "SECURITY.md" || name.ends_with("-SECURITY.md") {
            has_security = true;
            continue;
        }
        if name == "UAT.md" || name.ends_with("-UAT.md") {
            uat_names.push(name);
            continue;
        }
        // GSD 1.8.0 informational artifacts — flagged only, never counted.
        if name == "COVERAGE.md" || name.ends_with("-COVERAGE.md") {
            has_coverage = true;
            continue;
        }
        if name == "WINDOWS.md" || name.ends_with("-WINDOWS.md") {
            has_windows = true;
            continue;
        }
        if name == "deferred-items.md" || name.ends_with("-deferred-items.md") {
            has_deferred_items = true;
            continue;
        }
        if name == "SKELETON.md" || name.ends_with("-SKELETON.md") {
            has_skeleton = true;
            continue;
        }

        // Pass 1: surviving plans only, so a superseded plan's summary pairs with nothing. A bare
        // `PLAN.md` has the empty id.
        if name == "PLAN.md" || name.ends_with("-PLAN.md") {
            let content = read_text_file(entry.path()).ok();
            if let Some(content) = content.as_deref() {
                if plan_frontmatter_superseded(content) {
                    continue;
                }
            }
            let id = name
                .strip_suffix("-PLAN.md")
                .map(str::to_string)
                .unwrap_or_default();
            if let Some(index) = index_of(&id) {
                plan_indices.entry(index).or_default().push(id.clone());
            } else if let Some(index) = owner.and_then(|o| plan_pair_key(&id, o)) {
                owner_plan_indices
                    .entry(index)
                    .or_default()
                    .push(id.clone());
            }
            if let Some(estimate) = content
                .as_deref()
                .and_then(|c| frontmatter_token_count(c, "estimate"))
            {
                plan_estimates.insert(id.clone(), estimate);
            }
            if let Some(deps) = content
                .as_deref()
                .map(plan_depends_on)
                .filter(|deps| !deps.is_empty())
            {
                plan_deps.insert(id.clone(), deps);
            }
            let wave = content.as_deref().and_then(plan_waves::plan_wave_number);
            plan_wave_entries.push((id.clone(), wave));
            plans.push(PlanMeta {
                id: id.clone(),
                title: content
                    .as_deref()
                    .and_then(plan_title)
                    .map(crate::text::Untrusted::from_untrusted_source),
                objective_line: content.as_deref().and_then(objective_line),
                wave,
            });
            plan_ids.insert(id);
            continue;
        }

        // FIX and GAPCLOSURE summaries are never plan partners.
        if name == "SUMMARY.md" || name.ends_with("-SUMMARY.md") {
            if name.contains("-FIX-") || name.ends_with("-GAPCLOSURE-SUMMARY.md") {
                continue;
            }
            summary_names.push(name);
            continue;
        }

        if (name == "CONTEXT.md" || name.ends_with("-CONTEXT.md")) && is_own(&name) {
            has_context = true;
        }
        if (name == "CONTEXT-DRAFT.md" || name.ends_with("-CONTEXT-DRAFT.md")) && is_own(&name) {
            has_draft = true;
        }

        if (name == "RESEARCH.md" || name.ends_with("-RESEARCH.md")) && is_own(&name) {
            has_research = true;
        }

        if name == "VERIFICATION.md" || name.ends_with("-VERIFICATION.md") {
            verification_names.push(name);
        }
    }

    // The convention applies to this pick only; CONTEXT and RESEARCH stay convention-less, as in
    // upstream's router.
    let verification_pick = select_phase_report(
        phase_dir,
        &verification_names,
        "VERIFICATION.md",
        convention,
    );
    let has_verification = verification_pick.is_some();
    let verification_status = read_verification_status(phase_dir, verification_pick);
    let uat_pick = select_phase_report(phase_dir, &uat_names, "UAT.md", convention);
    let has_uat = uat_pick.is_some();
    let uat_status = read_uat_status(phase_dir, uat_pick);
    let continue_here_blocking = phase_continue_here_blocking(phase_dir);
    let review_disposition = read_review_disposition(phase_dir, disposition_names);

    // A summary counts only for a surviving plan: identical stems, else the same `NN-MM` index
    // (summaries lack the slug). An ambiguous index pairs with nothing.
    // Under `milestone-prefixed` the index tier takes only `<phase>-<plan>-SUMMARY.md`, as
    // upstream's `summaryCandidates`. Plans are counted, not summary files.
    let plan_count: u32 = plan_ids.len() as u32;
    let mut matched_plans: HashSet<String> = HashSet::new();
    // Actuals follow the same pairing as `summary_count`, so an ambiguous index shows none rather
    // than a neighbour's.
    let mut plan_actuals: HashMap<String, u64> = HashMap::new();
    // Whether the last counted summary of a plan declares a halt (#2830).
    let mut halted_verdict: HashMap<String, bool> = HashMap::new();
    let mut blocked_verdict: HashSet<String> = HashSet::new();
    // Byte order, so "the last paired summary wins" is the same on every read.
    summary_names.sort();
    for name in &summary_names {
        let id = name.strip_suffix("-SUMMARY.md").unwrap_or("");
        let matched = if let Some(exact) = plan_ids.get(id) {
            Some(exact.clone())
        } else if let Some(index) = index_of(id).filter(|_| {
            convention != PhaseIdConvention::MilestonePrefixed || id.matches('-').count() == 1
        }) {
            match plan_indices.get(&index).map(Vec::as_slice) {
                Some([only]) => Some(only.clone()),
                _ => None,
            }
        } else if let Some(index) = owner.and_then(|o| plan_pair_key(id, o)) {
            // Custom owner stems (`AUTH-01`, or the `02-01` that `SETUP-2` writes); ambiguity
            // abstains here too.
            match owner_plan_indices.get(&index).map(Vec::as_slice) {
                Some([only]) => Some(only.clone()),
                _ => None,
            }
        } else {
            None
        };
        let Some(plan_id) = matched else { continue };
        // A `blocked` summary only marks its plan blocked. An unreadable one still counts and is
        // not halted (fail-open, as upstream).
        match read_text_file(phase_dir.join(name)) {
            Ok(content) => {
                if summary_is_blocked(&content) {
                    blocked_verdict.insert(plan_id);
                    continue;
                }
                if let Some(actual) = frontmatter_token_count(&content, "actuals") {
                    plan_actuals.insert(plan_id.clone(), actual);
                }
                halted_verdict.insert(plan_id.clone(), summary_is_halted(&content));
            }
            Err(_) => {
                halted_verdict.insert(plan_id.clone(), false);
            }
        }
        matched_plans.insert(plan_id);
    }
    let summary_count: u32 = matched_plans.len() as u32;

    // Sorted so `DiskInference` stays comparable across refreshes.
    let mut plan_tokens: Vec<PlanTokens> = plan_ids
        .iter()
        .filter_map(|id| {
            let estimate = plan_estimates.get(id).copied();
            let actual = plan_actuals.get(id).copied();
            if estimate.is_none() && actual.is_none() {
                return None;
            }
            Some(PlanTokens {
                id: id.clone(),
                estimate,
                actual,
            })
        })
        .collect();
    plan_tokens.sort_by(|a, b| plan_id_order(&a.id, &b.id));

    let mut blocked_plans: Vec<String> = blocked_verdict
        .into_iter()
        .filter(|id| !matched_plans.contains(id))
        .collect();
    blocked_plans.sort_by(|a, b| plan_id_order(a, b));

    let mut summarized_plans: Vec<String> = matched_plans.into_iter().collect();
    summarized_plans.sort_by(|a, b| plan_id_order(a, b));
    let halted_plans: Vec<String> = summarized_plans
        .iter()
        .filter(|id| halted_verdict.get(*id).copied().unwrap_or(false))
        .cloned()
        .collect();

    // `depends_on` resolves against surviving plans only, in upstream's three tiers.
    let mut ordered_ids: Vec<String> = plan_ids.iter().cloned().collect();
    ordered_ids.sort_by(|a, b| plan_id_order(a, b));
    let by_lower: HashMap<String, &String> = ordered_ids
        .iter()
        .rev()
        .map(|id| (id.to_lowercase(), id))
        .collect();
    // Tier 3: a bare plan number (`03`) names the first plan whose second dash segment is that
    // text.
    let mut short_form: HashMap<&str, &String> = HashMap::new();
    for id in &ordered_ids {
        if let Some(segment) = id.split('-').nth(1) {
            if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
                short_form.entry(segment).or_insert(id);
            }
        }
    }
    let resolve_dependency = |token: &str| -> Option<String> {
        if let Some(id) = by_lower.get(&token.to_lowercase()) {
            return Some((*id).clone());
        }
        let paired = if let Some(index) = index_of(token) {
            plan_indices.get(&index)
        } else {
            owner
                .and_then(|o| plan_pair_key(token, o))
                .and_then(|index| owner_plan_indices.get(&index))
        };
        if let Some([only]) = paired.map(Vec::as_slice) {
            return Some(only.clone());
        }
        if !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) {
            return short_form.get(token).map(|id| (*id).clone());
        }
        None
    };
    let halt_nodes: Vec<HaltNode> = ordered_ids
        .iter()
        .map(|id| {
            let mut depends_on: Vec<String> = Vec::new();
            for token in plan_deps.get(id).into_iter().flatten() {
                if let Some(resolved) = resolve_dependency(token) {
                    if !depends_on.contains(&resolved) {
                        depends_on.push(resolved);
                    }
                }
            }
            HaltNode {
                id: id.clone(),
                depends_on,
                halted: halted_plans.contains(id),
            }
        })
        .collect();
    let mut propagated = halt_propagation(&halt_nodes);
    let blocked_by: Vec<PlanBlockedBy> = ordered_ids
        .iter()
        .filter_map(|id| {
            let mut causes = propagated.remove(id)?;
            causes.sort_by(|a, b| plan_id_order(a, b));
            Some(PlanBlockedBy {
                id: id.clone(),
                blocked_by: causes,
            })
        })
        .collect();

    let plan_waves = plan_waves::group_into_waves(plan_wave_entries);
    plans.sort_by(|a, b| plan_id_order(&a.id, &b.id));

    // `implementation_complete` is GSD's `executed`; `Complete` also needs a passed verification.
    let implementation_complete = summary_count >= plan_count && plan_count > 0;
    let status = if implementation_complete && verification_status.is_passed() {
        DiskStatus::Complete
    } else if implementation_complete {
        DiskStatus::Executed
    } else if summary_count > 0 {
        DiskStatus::Partial
    } else if plan_count > 0 {
        DiskStatus::Planned
    } else if has_research {
        DiskStatus::Researched
    } else if has_context {
        DiskStatus::Discussed
    } else {
        DiskStatus::Empty
    };

    DiskInference {
        status,
        plan_count,
        summary_count,
        has_plans: plan_count > 0,
        has_summaries: summary_count > 0,
        ambiguous_dirs: 0,
        has_context,
        has_context_draft: has_draft && !has_context,
        has_research,
        has_verification,
        verification_status,
        has_security,
        has_uat,
        uat_status,
        continue_here_blocking,
        has_spec,
        has_eval_review,
        has_patterns,
        has_plan_check,
        has_validation,
        has_ui_spec,
        has_ui_check,
        has_ai_spec,
        has_review,
        review_disposition,
        has_ui_review,
        has_coverage,
        has_windows,
        has_deferred_items,
        has_skeleton,
        plan_tokens,
        plan_waves,
        summarized_plans,
        halted_plans,
        blocked_plans,
        blocked_by,
        plans,
        waves_manifest,
    }
}

/// Numeric plan index, unindexed ids last, the id as tie-break: a total order.
fn plan_id_order(a: &str, b: &str) -> std::cmp::Ordering {
    let key_a = plan_index(a);
    let key_b = plan_index(b);
    (key_a.is_none(), key_a, a).cmp(&(key_b.is_none(), key_b, b))
}

/// Whether `dir_name` belongs to the phase, pad-insensitive, with `-` as the boundary (`1` must not
/// match `14-foo`).
/// Milestone-prefixed follows gsd-core's `phaseTokenMatches`; project codes and the bare-integer
/// fallback are [`select_phase_dir`]'s.
fn phase_dir_matches(dir_name: &str, phase_number: &str, convention: PhaseIdConvention) -> bool {
    if convention == PhaseIdConvention::MilestonePrefixed && PhaseNum::parse(phase_number).is_some()
    {
        return dir_token_is_phase(dir_name, phase_number);
    }
    let mut candidates: Vec<String> = vec![phase_number.to_string()];
    if !phase_number.is_empty() && phase_number.chars().all(|c| c.is_ascii_digit()) {
        if phase_number.len() < 2 {
            candidates.push(format!("{:0>2}", phase_number));
        }
        let stripped = phase_number.trim_start_matches('0');
        candidates.push(if stripped.is_empty() {
            "0".to_string()
        } else {
            stripped.to_string()
        });
    } else if let Some(num) = super::phase_num::PhaseNum::parse(phase_number) {
        // `7.1` finds `07.1-foo` and the reverse; the `-` boundary keeps it off `7.10-foo`.
        let canonical = num.to_string();
        let padded = match canonical.split_once('.') {
            Some((major, rest)) => format!("{major:0>2}.{rest}"),
            None => format!("{canonical:0>2}"),
        };
        candidates.push(canonical);
        candidates.push(padded);
    } else if let Some(key) = letter_phase_key(phase_number) {
        let head = dir_name.split('-').next().unwrap_or_default();
        return letter_phase_key(head) == Some(key);
    }
    candidates
        .iter()
        .any(|c| dir_name == c || dir_name.starts_with(&format!("{c}-")))
}

/// gsd-core's `phaseTokenMatches` outside the bracket convention, with or without project code.
fn dir_token_is_phase(dir_name: &str, phase_number: &str) -> bool {
    let want = upstream_normalize_phase_name(phase_number);
    if upstream_dir_token(dir_name).eq_ignore_ascii_case(&want) {
        return true;
    }
    let stripped = strip_project_code_prefix(dir_name);
    stripped != dir_name && upstream_dir_token(stripped).eq_ignore_ascii_case(&want)
}

/// JS `padStart(2, '0')`: `007` stays `007`.
fn pad2(digits: &str) -> String {
    format!("{digits:0>2}")
}

/// Port of gsd-core's `normalizePhaseName`; custom ids pass unchanged. Deliberately not
/// [`PhaseNum::padded`], which renders `007` as `07`.
pub(crate) fn upstream_normalize_phase_name(phase: &str) -> String {
    static PREFIX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static MILESTONE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static STANDARD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let phase = phase.trim();
    let prefix = PREFIX.get_or_init(|| regex::Regex::new(r"^[A-Z][A-Z0-9_]*-[0-9]").unwrap());
    // Case-sensitive, as upstream's `stripProjectCodePrefix(str, false)`.
    let stripped = match prefix.find(phase) {
        Some(m) => &phase[m.end() - 1..],
        None => phase,
    };
    let milestone = MILESTONE.get_or_init(|| {
        regex::Regex::new(r"(?i)^([0-9]+)((?:-[0-9]+)+)([A-Z]?(?:\.[0-9]+)*)$").unwrap()
    });
    if let Some(caps) = milestone.captures(stripped) {
        let subs: Vec<String> = caps[2][1..].split('-').map(pad2).collect();
        return format!("{}-{}{}", pad2(&caps[1]), subs.join("-"), &caps[3]);
    }
    let standard = STANDARD
        .get_or_init(|| regex::Regex::new(r"(?i)^([0-9]+)([A-Z])?((?:\.[0-9]+)*)").unwrap());
    if let Some(caps) = standard.captures(stripped) {
        let letter = caps.get(2).map_or("", |m| m.as_str());
        let decimal = caps.get(3).map_or("", |m| m.as_str());
        return format!("{}{letter}{decimal}", pad2(&caps[1]));
    }
    phase.to_string()
}

/// Removes a leading `[A-Za-z][A-Za-z0-9_]*-` only when a digit follows.
pub(crate) fn strip_project_code_prefix(name: &str) -> &str {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?is)^[A-Z][A-Z0-9_]*-([0-9].*)$").unwrap());
    re.captures(name)
        .and_then(|caps| caps.get(1))
        .map_or(name, |m| m.as_str())
}

/// gsd-core's `derivePhaseTokenSegments`; no segments means no phase token. The untrusted name is
/// never byte-indexed.
struct TokenSegments {
    prefix: String,
    segments: Vec<String>,
    first_letter_prefixed: bool,
}

fn derive_phase_token_segments(name: &str) -> TokenSegments {
    static CAPTURE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let capture =
        CAPTURE.get_or_init(|| regex::Regex::new(r"(?is)^([A-Z][A-Z0-9_]*)-([0-9].*)$").unwrap());
    let (prefix, rest) = match capture.captures(name) {
        Some(caps) => (format!("{}-", &caps[1]), caps[2].to_string()),
        None => (String::new(), name.to_string()),
    };

    let mut segments: Vec<String> = Vec::new();
    let mut first_letter_prefixed = false;
    for (i, seg) in rest.split('-').enumerate() {
        let mut chars = seg.chars();
        if i == 0 {
            if chars.next().is_some_and(|c| c.is_ascii_digit()) {
                segments.push(seg.to_string());
            } else if is_short_letter_digit_start(seg) {
                segments.push(seg.to_string());
                first_letter_prefixed = true;
            } else {
                break;
            }
        } else if (first_letter_prefixed && chars.next().is_some_and(|c| c.is_ascii_digit()))
            || (!first_letter_prefixed && is_continuation_segment(seg))
        {
            segments.push(seg.to_string());
        } else {
            break;
        }
    }
    TokenSegments {
        prefix,
        segments,
        first_letter_prefixed,
    }
}

/// gsd-core's non-bracket `extractPhaseToken`.
pub(crate) fn upstream_dir_token(name: &str) -> String {
    let TokenSegments {
        prefix,
        mut segments,
        first_letter_prefixed,
    } = derive_phase_token_segments(name);
    if segments.is_empty() {
        return name.to_string();
    }
    // A lowercase digit+letter slug word admitted as a continuation ("10x") is removed again.
    if !first_letter_prefixed && segments.len() > 1 {
        if let Some(last) = segments.last() {
            let mut c = last.chars();
            let two_digits = c.next().is_some_and(|x| x.is_ascii_digit())
                && c.next().is_some_and(|x| x.is_ascii_digit());
            let tail: Vec<char> = c.collect();
            if two_digits
                && tail.first().is_some_and(|x| x.is_ascii_lowercase())
                && tail
                    .iter()
                    .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit())
            {
                segments.pop();
            }
        }
    }
    format!("{prefix}{}", segments.join("-"))
}

/// Port of gsd-core's convention-less `isPhaseArtifact`, erring toward inclusion: a directory
/// without a phase token admits all, as does a token-less file name.
pub(crate) fn upstream_is_phase_artifact(file: &str, dir: &str) -> bool {
    upstream_is_phase_artifact_with(file, dir, PhaseIdConvention::Legacy)
}

/// Under [`PhaseIdConvention::Bracket`] a qualified stem must carry the directory's [`bracket_key`]
/// or a dotted sub-phase of it; otherwise the non-bracket rules apply.
pub(crate) fn upstream_is_phase_artifact_with(
    file: &str,
    dir: &str,
    convention: PhaseIdConvention,
) -> bool {
    if convention == PhaseIdConvention::Bracket {
        if let Some(token) = bracket_dir_token(dir) {
            if let (Some(file_key), Some(dir_key)) = (bracket_key(file), bracket_key(dir)) {
                return file_key == dir_key || file_key.starts_with(&format!("{dir_key}."));
            }
            return matches_phase_token_candidates(file, &[token]);
        }
    }
    let dir_segments = derive_phase_token_segments(dir);
    if dir_segments.segments.is_empty() {
        return true;
    }
    let literal = upstream_dir_token(dir);
    let stripped_dir = strip_project_code_prefix(dir);
    let stripped_token = if stripped_dir != dir {
        upstream_dir_token(stripped_dir)
    } else {
        literal.clone()
    };
    // gsd-core's `LEADING_DIGIT_RUN_RE`.
    let digits = stripped_dir
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    let leading_run: String = stripped_dir.chars().take(digits).collect();
    let run_ends = stripped_dir.chars().nth(digits).is_none_or(|c| c == '-');
    let leading_run = if digits > 0 && run_ends {
        leading_run
    } else {
        String::new()
    };

    matches_phase_token_candidates(file, &[literal, stripped_token, leading_run])
        || dir_segments.first_letter_prefixed
}

/// gsd-core's `matchesPhaseTokenCandidates`: a candidate followed by `-`, `.` or `_`; a token-less
/// file name is admitted too.
fn matches_phase_token_candidates(file: &str, raw_candidates: &[String]) -> bool {
    let upper = file.to_uppercase();
    for raw in raw_candidates {
        if raw.is_empty() {
            continue;
        }
        let normalized = upstream_normalize_phase_name(raw);
        let depadded = if raw.chars().all(|c| c.is_ascii_digit()) {
            unpad(raw).to_string()
        } else {
            raw.clone()
        };
        for candidate in [raw.clone(), normalized, depadded] {
            let candidate = candidate.to_uppercase();
            if let Some(rest) = upper.strip_prefix(candidate.as_str()) {
                if ["-", ".", "_"].iter().any(|sep| rest.starts_with(sep)) {
                    return true;
                }
            }
        }
    }
    derive_phase_token_segments(file).segments.is_empty()
}

fn is_short_letter_digit_start(seg: &str) -> bool {
    let letters = seg.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    (1..=3).contains(&letters) && seg.chars().nth(letters).is_some_and(|c| c.is_ascii_digit())
}

/// gsd-core's `isPhaseContinuationSegment`.
fn is_continuation_segment(seg: &str) -> bool {
    let mut c = seg.chars();
    c.next().is_some_and(|x| x.is_ascii_digit())
        && c.next().is_some_and(|x| x.is_ascii_digit())
        && !c.next().is_some_and(|x| x.is_ascii_digit())
}

/// Strips leading zeros, keeping the last character. Strings, so a long run cannot overflow.
fn unpad(digits: &str) -> &str {
    let keep = digits.len().saturating_sub(1);
    let zeros = digits.bytes().take(keep).take_while(|b| *b == b'0').count();
    &digits[zeros..]
}

#[derive(Debug, PartialEq, Eq)]
enum DirSelection {
    One(String),
    /// Upstream refuses an ambiguous phase, and so does the caller.
    Ambiguous(u32),
    Missing,
}

impl DirSelection {
    /// One hit is the directory, several are ambiguous.
    fn of(hits: &[&String]) -> Self {
        match hits {
            [] => Self::Missing,
            [one] => Self::One((*one).clone()),
            _ => Self::Ambiguous(hits.len() as u32),
        }
    }
}

/// Legacy matches as written or with the project code stripped; among several, exact phase tokens
/// beat digit-leading slugs, and what is left over is ambiguous.
/// Milestone-prefixed follows `matchPhaseDirs`: the primary match, else the bare-integer fallback
/// for an all-digit query.
fn select_phase_dir(
    names: &[String],
    phase_number: &str,
    convention: PhaseIdConvention,
) -> DirSelection {
    let m_nn = convention == PhaseIdConvention::MilestonePrefixed
        && PhaseNum::parse(phase_number).is_some();
    if !m_nn {
        let own_code = strip_project_code_prefix(phase_number) != phase_number;
        let hits: Vec<&String> = names
            .iter()
            .filter(|n| {
                if phase_dir_matches(n, phase_number, convention) {
                    return true;
                }
                let stripped = strip_project_code_prefix(n);
                !own_code
                    && stripped != n.as_str()
                    && phase_dir_matches(stripped, phase_number, convention)
            })
            .collect();
        let exact: Vec<&String> = hits
            .iter()
            .copied()
            .filter(|n| dir_token_is_phase(n, phase_number))
            .collect();
        return DirSelection::of(if exact.is_empty() { &hits } else { &exact });
    }
    let primary: Vec<&String> = names
        .iter()
        .filter(|n| phase_dir_matches(n, phase_number, convention))
        .collect();
    if !primary.is_empty() {
        return DirSelection::of(&primary);
    }
    let want = upstream_normalize_phase_name(phase_number);
    if want.is_empty() || !want.bytes().all(|b| b.is_ascii_digit()) {
        return DirSelection::Missing;
    }
    let want = unpad(&want);
    static LEADING_RUN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let leading = LEADING_RUN.get_or_init(|| regex::Regex::new(r"^([0-9]+)(?:-|$)").unwrap());
    let leading_run: Vec<&String> = names
        .iter()
        .filter(|n| {
            leading
                .captures(strip_project_code_prefix(n))
                .is_some_and(|caps| unpad(&caps[1]) == want)
        })
        .collect();
    DirSelection::of(&leading_run)
}

/// Sorted, so no reader depends on file system order.
fn subdir_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// A closed workstream's `ws-<name>-<date>` keeps phase directories in `phases/`, other archives
/// hold them directly.
pub(super) fn archive_phases_root(archive: &Path, name: &str) -> PathBuf {
    if name.starts_with("ws-") {
        archive.join("phases")
    } else {
        archive.to_path_buf()
    }
}

struct ArchiveListing {
    /// `v1.0-phases` or `ws-api-2026-01-02`; also keys the `.phase-id` markers.
    name: String,
    root: PathBuf,
    dirs: Vec<String>,
}

/// Lists `phases/` and the archives lazily, once per parse (relisting per phase was a tenth of the
/// parse). A snapshot: never keep it across parses or ask it under two identities.
pub struct PhaseListings<'a> {
    planning_dir: &'a Path,
    live: OnceCell<Vec<String>>,
    archived: OnceCell<Vec<ArchiveListing>>,
    roadmap: OnceCell<RoadmapNumbers>,
}

/// What ROADMAP.md and STATE.md say about whose phase an archived directory is. Empty
/// when ROADMAP.md cannot be read.
#[derive(Default)]
struct RoadmapNumbers {
    /// The numbers of the phases listed as shipped.
    shipped: Vec<String>,
    /// The phases listed as live, with their ticks.
    live: Vec<RoadmapPhase>,
    milestones: Vec<RoadmapMilestone>,
    /// The index of the current milestone in `milestones`.
    active: Option<usize>,
    /// STATE.md's, else the active milestone's label, else empty.
    current: String,
}

struct LocatedDir {
    path: PathBuf,
    name: String,
    archived: bool,
}

enum Located {
    Found(LocatedDir),
    /// Live directories, or archived ones when no live one claims the phase.
    Ambiguous {
        count: u32,
        archived: bool,
    },
    Missing,
}

impl<'a> PhaseListings<'a> {
    pub fn new(planning_dir: &'a Path) -> Self {
        Self {
            planning_dir,
            live: OnceCell::new(),
            archived: OnceCell::new(),
            roadmap: OnceCell::new(),
        }
    }

    fn live(&self) -> &[String] {
        self.live
            .get_or_init(|| subdir_names(&self.planning_dir.join("phases")))
    }

    fn archived(&self) -> &[ArchiveListing] {
        self.archived.get_or_init(|| {
            let milestones = self.planning_dir.join("milestones");
            subdir_names(&milestones)
                .into_iter()
                .map(|name| {
                    let root = archive_phases_root(&milestones.join(&name), &name);
                    let dirs = subdir_names(&root);
                    ArchiveListing { name, root, dirs }
                })
                .collect()
        })
    }

    /// Whether any phase directory, active or archived, holds a regular file `name`.
    pub(super) fn any_dir_holds(&self, name: &str) -> bool {
        let phases = self.planning_dir.join("phases");
        let holds = |parent: &Path, dirs: &[String]| {
            dirs.iter().any(|dir| {
                std::fs::symlink_metadata(parent.join(dir).join(name))
                    .is_ok_and(|meta| meta.is_file())
            })
        };
        holds(&phases, self.live())
            || self
                .archived()
                .iter()
                .any(|archive| holds(&archive.root, &archive.dirs))
    }

    /// Read once, on first use.
    fn roadmap(&self, identity: &IdentityContext) -> &RoadmapNumbers {
        self.roadmap.get_or_init(|| {
            let Ok(content) = read_document(self.planning_dir.join("ROADMAP.md")) else {
                return RoadmapNumbers::default();
            };
            let mode = identity.config.scan_mode();
            let declared = declared_milestone(self.planning_dir).unwrap_or_default();
            let milestones = roadmap_milestones_in(&content, mode, &declared);
            let active = active_milestone_index(&milestones, &declared);
            let current = match active {
                Some(at) if declared.trim().is_empty() => {
                    milestones[at].label.as_raw_for_logic_only().to_string()
                }
                _ => declared,
            };
            RoadmapNumbers {
                shipped: parse_shipped_phases(&content, mode)
                    .into_iter()
                    .map(|p| p.number)
                    .collect(),
                live: parse_roadmap_phases(&content, mode),
                milestones,
                active,
                current,
            }
        })
    }

    /// gsd-core names it `<version>-phases`, and STATE.md keeps the version until the next
    /// milestone starts.
    fn is_current_archive(&self, archive: &str, identity: &IdentityContext) -> bool {
        let current = &self.roadmap(identity).current;
        let milestone = archive.strip_suffix("-phases").unwrap_or(archive);
        !current.trim().is_empty() && label_names_milestone(milestone, current)
    }

    /// `--reset-phase-numbers` reuses numbers, so a live phase gets an archived directory only on
    /// evidence: a wrong Complete lets later phases start, a wrong NoDirectory only offers the
    /// phase again.
    fn number_was_reused(
        &self,
        phase_number: &str,
        archive: &str,
        identity: &IdentityContext,
    ) -> bool {
        let numbers = self.roadmap(identity);
        let Some(phase) = numbers
            .live
            .iter()
            .find(|p| identity.same(&p.number, phase_number))
        else {
            return false;
        };
        if numbers
            .shipped
            .iter()
            .any(|id| identity.same(id, phase_number))
        {
            return true;
        }
        if identity.config.convention != PhaseIdConvention::Legacy
            || is_custom_shaped(&phase.number)
        {
            return false;
        }
        if self.is_current_archive(archive, identity) {
            return false;
        }
        if let Some(active) = numbers
            .active
            .filter(|&at| numbers.milestones[at].declares_phases())
        {
            let own = live_milestone_index_of(&numbers.milestones, Some(active), &phase.number);
            if let Some(own) = own {
                return own == active;
            }
        }
        !phase.completed
    }

    /// `phases/` first, then all archives together, skipping reused numbers; among several hits
    /// only the current milestone's archive settles it.
    fn locate(&self, phase_number: &str, identity: &IdentityContext) -> Located {
        match select_dir(self.live(), None, phase_number, identity) {
            DirSelection::One(name) => {
                return Located::Found(LocatedDir {
                    path: self.planning_dir.join("phases").join(&name),
                    name,
                    archived: false,
                });
            }
            DirSelection::Ambiguous(count) => {
                return Located::Ambiguous {
                    count,
                    archived: false,
                }
            }
            DirSelection::Missing => {}
        }
        let mut hits: Vec<(&ArchiveListing, Option<String>)> = Vec::new();
        let mut count = 0;
        for archive in self.archived() {
            let (name, claims) =
                match select_dir(&archive.dirs, Some(&archive.name), phase_number, identity) {
                    DirSelection::One(name) => (Some(name), 1),
                    DirSelection::Ambiguous(claims) => (None, claims),
                    DirSelection::Missing => continue,
                };
            if !self.number_was_reused(phase_number, &archive.name, identity) {
                hits.push((archive, name));
                count += claims;
            }
        }
        if count > 1 {
            hits.retain(|(archive, _)| self.is_current_archive(&archive.name, identity));
        }
        match hits.as_slice() {
            [(archive, Some(name))] => Located::Found(LocatedDir {
                path: archive.root.join(name),
                name: name.clone(),
                archived: true,
            }),
            _ if count == 0 => Located::Missing,
            _ => Located::Ambiguous {
                count,
                archived: true,
            },
        }
    }

    /// `None` also when several directories claim the phase.
    fn find(&self, phase_number: &str, identity: &IdentityContext) -> Option<PathBuf> {
        match self.locate(phase_number, identity) {
            Located::Found(dir) => Some(dir.path),
            Located::Ambiguous { .. } | Located::Missing => None,
        }
    }

    /// An archived directory is Complete without a scan, as its milestone shipped;
    /// `verification_status` stays `Missing` because nothing was read.
    fn infer(&self, phase_number: &str, identity: &IdentityContext) -> DiskInference {
        let unread = |archived: bool, ambiguous_dirs: u32| DiskInference {
            status: if archived {
                DiskStatus::Complete
            } else {
                DiskStatus::NoDirectory
            },
            ambiguous_dirs,
            ..Default::default()
        };
        match self.locate(phase_number, identity) {
            Located::Found(dir) if dir.archived => unread(true, 0),
            Located::Found(dir) => infer_disk_status_owned(
                &dir.path,
                identity.config.convention,
                identity.dir_owner(&dir.name).as_deref(),
            ),
            Located::Ambiguous { count, archived } => unread(archived, count),
            Located::Missing => unread(false, 0),
        }
    }
}

/// `archive` is the archived listing's milestone directory name, `None` for `phases/`.
fn select_dir(
    names: &[String],
    archive: Option<&str>,
    phase_number: &str,
    identity: &IdentityContext,
) -> DirSelection {
    if identity.is_bracket() {
        return select_bracket_dir(names, phase_number, identity);
    }
    let convention = identity.config.convention;
    if !identity.is_custom() {
        return select_phase_dir(names, phase_number, convention);
    }
    let markers = match archive {
        Some(name) => archive_markers(identity, name),
        None => &identity.markers,
    };
    select_custom_dir(names, phase_number, identity, markers, convention)
}

/// `phases/` first, then the archives, skipping another phase's reused number; `None` also when
/// ambiguous. A caller holding a snapshot uses [`find_phase_dir_with`].
pub fn find_phase_dir(planning_dir: &Path, phase_number: &str) -> Option<PathBuf> {
    find_phase_dir_with(
        planning_dir,
        phase_number,
        &IdentityContext::load(planning_dir),
    )
}

/// Under custom naming a custom or marked id goes to its marker owners, else the exactly named
/// directory; a numeric id matches unmarked directories only.
pub fn find_phase_dir_with(
    planning_dir: &Path,
    phase_number: &str,
    identity: &IdentityContext,
) -> Option<PathBuf> {
    PhaseListings::new(planning_dir).find(phase_number, identity)
}

/// Port of `matchPhaseDirs`' bracket handling. A bare query is qualified with the active milestone
/// and never reaches another's directories; only unqualified directories are tried after it
/// (mid-migration). A foreign qualified query stays missing.
fn select_bracket_dir(
    names: &[String],
    phase_number: &str,
    identity: &IdentityContext,
) -> DirSelection {
    if let Some(want) = identity.bracket_query_key(phase_number) {
        let hits: Vec<&String> = names
            .iter()
            .filter(|name| bracket_key(name).as_deref() == Some(want.as_str()))
            .collect();
        if !hits.is_empty() {
            return DirSelection::of(&hits);
        }
    }
    let query = phase_number.trim();
    if bracket_key(query).is_some() && identity.bracket_bare_token(query).is_none() {
        // A qualified query of another milestone has no unqualified spelling.
        return DirSelection::Missing;
    }
    let Some(token) = identity.bracket_bare_token(query) else {
        return DirSelection::Missing;
    };
    let legacy: Vec<String> = names
        .iter()
        .filter(|name| bracket_key(name).is_none())
        .cloned()
        .collect();
    select_phase_dir(&legacy, &token, PhaseIdConvention::Bracket)
}

fn archive_markers<'a>(
    identity: &'a IdentityContext,
    archive: &str,
) -> &'a std::collections::BTreeMap<String, String> {
    static NONE: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    identity.archive_markers.get(archive).unwrap_or(&NONE)
}

fn select_custom_dir(
    names: &[String],
    phase_number: &str,
    identity: &IdentityContext,
    markers: &std::collections::BTreeMap<String, String>,
    convention: PhaseIdConvention,
) -> DirSelection {
    let want = custom_fold(phase_number.trim());
    let shaped = is_custom_shaped(phase_number.trim());
    let recorded = markers.values().any(|m| custom_fold(m) == want);
    if shaped || recorded {
        let owned: Vec<&String> = names
            .iter()
            .filter(|name| {
                identity
                    .dir_owner_marked(name, markers.get(name.as_str()).map(String::as_str))
                    .is_some_and(|owner| custom_fold(&owner) == want)
            })
            .collect();
        if !owned.is_empty() {
            return DirSelection::of(&owned);
        }
        if shaped {
            // A full basename names that directory when nothing owns the query.
            return names
                .iter()
                .find(|name| name.as_str() == phase_number.trim())
                .map_or(DirSelection::Missing, |name| {
                    DirSelection::One(name.clone())
                });
        }
    }
    // `AUTH-2-login` belongs to phase `AUTH-2`: the numeric fallback must not hand it to phase `2`.
    let another_phases = |name: &str| {
        strip_project_code_prefix(name) != name
            && identity
                .dir_owner_marked(name, None)
                .is_some_and(|owner| custom_fold(&owner) != want)
    };
    let unmarked: Vec<String> = names
        .iter()
        .filter(|name| !markers.contains_key(name.as_str()) && !another_phases(name))
        .cloned()
        .collect();
    select_phase_dir(&unmarked, phase_number, convention)
}

/// Custom ids follow [`find_phase_dir_with`]'s ownership rules.
pub fn infer_phase_status_with(
    planning_dir: &Path,
    phase_number: &str,
    identity: &IdentityContext,
) -> DiskInference {
    infer_phase_status_in(&PhaseListings::new(planning_dir), phase_number, identity)
}

/// [`infer_phase_status_with`] over listings that several lookups share.
pub fn infer_phase_status_in(
    listings: &PhaseListings,
    phase_number: &str,
    identity: &IdentityContext,
) -> DiskInference {
    listings.infer(phase_number, identity)
}

/// An archived own directory is Complete; an open phase merely sharing an archived number has none.
pub fn infer_phase_status(
    planning_dir: &Path,
    phase_number: &str,
    convention: PhaseIdConvention,
) -> DiskInference {
    let identity = IdentityContext {
        config: IdentityConfig {
            convention,
            ..Default::default()
        },
        ..Default::default()
    };
    infer_phase_status_with(planning_dir, phase_number, &identity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn read_text_file_refuses_a_file_over_one_mib_and_reads_exactly_one_mib() {
        let dir = tempdir().unwrap();
        let exact = dir.path().join("exact.md");
        fs::write(&exact, "x".repeat(READ_TEXT_CAP as usize)).unwrap();
        assert_eq!(
            read_text_file(&exact).unwrap().len() as u64,
            READ_TEXT_CAP,
            "exactly the cap is read"
        );
        let over = dir.path().join("over.md");
        fs::write(&over, "x".repeat(READ_TEXT_CAP as usize + 1)).unwrap();
        assert!(read_text_file(&over).is_err(), "one byte over is refused");
        // A sparse file: the length is huge, no byte of it is read.
        let sparse = dir.path().join("sparse.md");
        fs::File::create(&sparse).unwrap().set_len(1 << 32).unwrap();
        assert!(
            read_text_file(&sparse).is_err(),
            "a sparse giant is refused"
        );

        // The same edge at a cap of the caller's choice.
        let small = dir.path().join("small.md");
        fs::write(&small, "x".repeat(10)).unwrap();
        assert_eq!(read_text_file_capped(&small, 10).unwrap().len(), 10);
        assert!(read_text_file_capped(&small, 9).is_err());
    }

    #[test]
    fn test_empty_directory_returns_empty() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Empty);
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
    }

    #[test]
    fn test_context_only_returns_discussed() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-CONTEXT.md"), "context").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Discussed);
        assert!(result.has_context);
    }

    #[test]
    fn test_context_and_research_returns_researched() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-CONTEXT.md"), "context").unwrap();
        fs::write(dir.path().join("05-RESEARCH.md"), "research").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Researched);
        assert!(result.has_context);
        assert!(result.has_research);
    }

    #[test]
    fn test_plans_only_returns_planned() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Planned);
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 0);
        assert!(result.has_plans);
        assert!(!result.has_summaries);
    }

    #[test]
    fn test_partial_summaries_returns_partial() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Partial);
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 1);
    }

    #[test]
    fn test_all_summaries_returns_executed_not_complete() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        fs::write(dir.path().join("05-02-SUMMARY.md"), "summary2").unwrap();
        let result = infer_disk_status(dir.path());
        // GSD calls that `executed`, not `complete`.
        assert_eq!(result.status, DiskStatus::Executed);
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 2);
        assert!(result.has_plans);
        assert!(result.has_summaries);
    }

    #[test]
    fn test_standalone_plan_counted() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("PLAN.md"), "plan").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Planned);
        assert_eq!(result.plan_count, 1);
    }

    #[test]
    fn test_nonexistent_directory_returns_no_directory() {
        let result = infer_disk_status(Path::new("/nonexistent/path/does/not/exist"));
        assert_eq!(result.status, DiskStatus::NoDirectory);
    }

    #[test]
    fn test_has_plans_and_has_summaries_booleans() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            result.has_plans,
            "has_plans should be true when plans exist"
        );
        assert!(
            result.has_summaries,
            "has_summaries should be true when summaries exist"
        );
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 1);
    }

    #[test]
    fn test_empty_dir_has_no_plans_or_summaries() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert!(!result.has_plans);
        assert!(!result.has_summaries);
    }

    const APPEND_HAZARD: &str = "DiskStatus derives Ord from DECLARATION ORDER. A variant \
         APPENDED rather than INSERTED at its semantic position still compiles, still passes \
         every equality test, and silently reorders every `<`/`>=` comparison in the tree — \
         including the dashboard pipeline's stage thresholds. Insert; never append.";

    #[test]
    fn test_disk_status_ordering() {
        assert!(
            DiskStatus::NoDirectory < DiskStatus::Empty,
            "{APPEND_HAZARD}"
        );
        assert!(DiskStatus::Empty < DiskStatus::Discussed, "{APPEND_HAZARD}");
        assert!(
            DiskStatus::Discussed < DiskStatus::Researched,
            "{APPEND_HAZARD}"
        );
        assert!(
            DiskStatus::Researched < DiskStatus::Planned,
            "{APPEND_HAZARD}"
        );
        assert!(DiskStatus::Planned < DiskStatus::Partial, "{APPEND_HAZARD}");
        // An appended `Executed` would sort above `Complete`.
        assert!(
            DiskStatus::Partial < DiskStatus::Executed,
            "{APPEND_HAZARD}"
        );
        assert!(
            DiskStatus::Executed < DiskStatus::Complete,
            "{APPEND_HAZARD}"
        );
    }

    /// Meets GSD's `implementation_complete` predicate and nothing more.
    fn implementation_complete_dir() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("19-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("19-01-SUMMARY.md"), "summary1").unwrap();
        dir
    }

    #[test]
    fn test_implementation_complete_without_verification_is_executed() {
        let dir = implementation_complete_dir();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.status,
            DiskStatus::Executed,
            "every plan has a summary and no verification artifact exists — that is \
             GSD's `executed`, not its `complete`. Reading it as Complete is the \
             vocabulary collapse DRIVE-05 exists to prevent"
        );
        assert_ne!(result.status, DiskStatus::Complete);
        assert_eq!(result.verification_status, VerificationStatus::Missing);
        assert!(!result.has_verification);
    }

    #[test]
    fn test_passing_verification_makes_it_complete() {
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nphase: 19\nstatus: passed\n---\nbody\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.status, DiskStatus::Complete);
        assert_eq!(result.verification_status, VerificationStatus::Passed);
        assert!(result.has_verification);
    }

    #[test]
    fn test_gating_verification_statuses_stay_executed_and_carry_the_value() {
        for (raw, expected) in [
            ("human_needed", VerificationStatus::HumanNeeded),
            ("gaps_found", VerificationStatus::GapsFound),
            ("stale", VerificationStatus::Stale),
        ] {
            let dir = implementation_complete_dir();
            fs::write(
                dir.path().join("19-VERIFICATION.md"),
                format!("---\nstatus: {raw}\n---\nbody\n"),
            )
            .unwrap();
            let result = infer_disk_status(dir.path());
            assert_eq!(
                result.status,
                DiskStatus::Executed,
                "a `{raw}` verification is a gate; a phase carrying one must never \
                 read as Complete anywhere in the tree"
            );
            assert_eq!(result.verification_status, expected);
            // Presence and status answer different questions, and both are kept.
            assert!(result.has_verification);
        }
    }

    #[test]
    fn test_unrecognised_verification_status_is_carried_verbatim() {
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nstatus: reticulating_splines\n---\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::Unknown("reticulating_splines".to_string()),
            "an unrecognised status must be carried verbatim, never mapped onto a \
             known arm and never dropped: it is not a passing status, and the bytes \
             are what tell a reader which unknown it was"
        );
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_status_key_below_the_leading_block_is_never_matched() {
        let dir = implementation_complete_dir();
        // No leading frontmatter, but a fenced block documents a passing status.
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "# Verification\n\nThe verifier writes:\n\n```yaml\nstatus: passed\n```\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::Missing,
            "the parse is anchored at byte zero and reads only the leading delimited \
             block. A broad search would read the fenced example as a real status and \
             mark an unverified phase Complete"
        );
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_closed_frontmatter_block_does_not_leak_into_the_body() {
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nphase: 19\n---\n\n```yaml\nstatus: passed\n```\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::Missing,
            "the scan stops at the closing delimiter; a key below it is body text"
        );
    }

    #[test]
    fn test_a_nested_status_key_is_not_the_documents_status() {
        let dir = implementation_complete_dir();
        // A nested `status` ahead of the real one must not win.
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nphase: 19\nverification:\n  status: passed\nstatus: human_needed\n---\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::HumanNeeded,
            "the document's status is the key at column zero. Reading the nested \
             one produces a false `passed`, which is a false Decision::GoalMet \
             and a run routed straight past the human_needed gate DRIVE-05 exists \
             to park at"
        );
        assert_eq!(
            result.status,
            DiskStatus::Executed,
            "and Complete stays out of reach, since it requires a passing \
             verification"
        );
    }

    #[test]
    fn test_a_top_level_status_after_a_nested_one_is_still_found() {
        // Non-vacuity: a `status` after nested keys still counts.
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nprogress:\n  status: draft\n  items: 3\nstatus: passed\n---\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.verification_status, VerificationStatus::Passed);
        assert_eq!(result.status, DiskStatus::Complete);
    }

    #[test]
    fn test_two_verification_artifacts_always_yield_the_sorted_first() {
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-01-VERIFICATION.md"),
            "---\nstatus: human_needed\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("19-02-VERIFICATION.md"),
            "---\nstatus: passed\n---\n",
        )
        .unwrap();
        // Repeated reads: directory iteration order need not differ on a single one.
        for read in 0..8 {
            let result = infer_disk_status(dir.path());
            assert_eq!(
                result.verification_status,
                VerificationStatus::HumanNeeded,
                "read {read}: names are sorted and the first is read, the same \
                 tie-break GSD's own reader uses. Taking whichever the filesystem \
                 offered first would make the same directory report two different \
                 statuses on two different days"
            );
            assert_eq!(result.status, DiskStatus::Executed, "read {read}");
        }
    }

    #[test]
    fn a_project_coded_or_unpadded_phase_dir_reads_its_own_reports() {
        let base = tempdir().unwrap();
        let coded = base.path().join("XR-03-demo");
        fs::create_dir(&coded).unwrap();
        let put = |dir: &Path, name: &str, status: &str| {
            fs::write(dir.join(name), format!("---\nstatus: {status}\n---\n")).unwrap();
        };
        put(&coded, "03-CORRECTION-VERIFICATION.md", "gaps_found");
        put(&coded, "03-VERIFICATION.md", "passed");
        put(&coded, "03-HUMAN-UAT.md", "failed");
        put(&coded, "03-UAT.md", "partial");
        let result = infer_disk_status(&coded);
        assert_eq!(result.verification_status, VerificationStatus::Passed);
        assert_eq!(result.uat_status, UatStatus::Partial);

        let unpadded = base.path().join("5-demo");
        fs::create_dir(&unpadded).unwrap();
        put(&unpadded, "05-CORRECTION-VERIFICATION.md", "gaps_found");
        put(&unpadded, "05-VERIFICATION.md", "passed");
        let result = infer_disk_status(&unpadded);
        assert_eq!(result.verification_status, VerificationStatus::Passed);
    }

    #[test]
    fn the_phase_token_report_outranks_a_sibling_that_sorts_first() {
        let base = tempdir().unwrap();
        let put = |dir: &Path, name: &str, status: &str| {
            fs::write(dir.join(name), format!("---\nstatus: {status}\n---\n")).unwrap();
        };
        let plain = base.path().join("03-demo");
        fs::create_dir(&plain).unwrap();
        put(&plain, "03-CORRECTION-VERIFICATION.md", "gaps_found");
        put(&plain, "03-VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&plain).verification_status,
            VerificationStatus::Passed
        );

        let coded = base.path().join("XR-03-demo");
        fs::create_dir(&coded).unwrap();
        put(&coded, "XR-03-VERIFICATION.md", "passed");
        put(&coded, "03-VERIFICATION.md", "gaps_found");
        assert_eq!(
            infer_disk_status(&coded).verification_status,
            VerificationStatus::Passed,
            "the literal token wins over the normalized spelling"
        );
    }

    #[test]
    fn a_bare_report_is_read_only_when_no_dashed_report_exists() {
        let base = tempdir().unwrap();
        let put = |dir: &Path, name: &str, status: &str| {
            fs::write(dir.join(name), format!("---\nstatus: {status}\n---\n")).unwrap();
        };
        let both = base.path().join("XR-03-demo");
        fs::create_dir(&both).unwrap();
        put(&both, "VERIFICATION.md", "gaps_found");
        put(&both, "XR-03-VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&both).verification_status,
            VerificationStatus::Passed
        );
        let bare = base.path().join("04-demo");
        fs::create_dir(&bare).unwrap();
        put(&bare, "VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&bare).verification_status,
            VerificationStatus::Passed
        );
    }

    fn put_report(dir: &Path, name: &str, status: &str) {
        fs::write(dir.join(name), format!("---\nstatus: {status}\n---\n")).unwrap();
    }

    /// Never the tempdir root: `.tmpXXXX` has no phase token, so the include-all fail-safe would
    /// hide the defect.
    fn phase_subdir(base: &Path, name: &str) -> std::path::PathBuf {
        let dir = base.join(name);
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn phase_scope_stray_report_of_another_phase_is_not_this_phases_report() {
        let base = tempdir().unwrap();
        let dir = phase_subdir(base.path(), "03-foo");
        fs::write(dir.join("03-01-PLAN.md"), "# plan").unwrap();
        fs::write(dir.join("03-01-SUMMARY.md"), "# summary").unwrap();
        put_report(&dir, "04-VERIFICATION.md", "passed");
        let result = infer_disk_status(&dir);
        assert_eq!(
            result.verification_status,
            VerificationStatus::Missing,
            "04-VERIFICATION.md belongs to phase 04, not 03-foo"
        );
        assert!(
            !result.has_verification,
            "04-VERIFICATION.md is not 03-foo's report"
        );
        assert_eq!(
            result.status,
            DiskStatus::Executed,
            "a stray passed report must not promote 03-foo to Complete"
        );
    }

    #[test]
    fn phase_scope_stray_sorted_first_report_yields_to_this_phases_own_or_the_bare_one() {
        let base = tempdir().unwrap();
        let own = phase_subdir(base.path(), "03-foo");
        put_report(&own, "02-VERIFICATION.md", "passed");
        put_report(&own, "03-CORRECTION-VERIFICATION.md", "gaps_found");
        assert_eq!(
            infer_disk_status(&own).verification_status,
            VerificationStatus::GapsFound,
            "02-VERIFICATION.md sorts first but is phase 02's; the phase's own \
             03-CORRECTION-VERIFICATION.md is the pick"
        );

        let bare = phase_subdir(base.path(), "03-bar");
        put_report(&bare, "04-VERIFICATION.md", "passed");
        put_report(&bare, "VERIFICATION.md", "gaps_found");
        let result = infer_disk_status(&bare);
        assert_eq!(
            result.verification_status,
            VerificationStatus::GapsFound,
            "with no dashed report of its own, 03-bar reads the bare VERIFICATION.md, \
             never phase 04's"
        );
        assert!(result.has_verification);
    }

    #[test]
    fn phase_scope_stray_uat_of_another_phase_is_not_this_phases_uat() {
        let base = tempdir().unwrap();
        let only = phase_subdir(base.path(), "03-foo");
        put_report(&only, "04-UAT.md", "partial");
        let result = infer_disk_status(&only);
        assert_eq!(
            result.uat_status,
            UatStatus::Missing,
            "04-UAT.md is phase 04's"
        );
        assert!(!result.has_uat, "04-UAT.md is not 03-foo's UAT");

        let bare = phase_subdir(base.path(), "03-bar");
        put_report(&bare, "02-UAT.md", "partial");
        put_report(&bare, "UAT.md", "failed");
        assert_eq!(
            infer_disk_status(&bare).uat_status,
            UatStatus::Failed,
            "02-UAT.md is phase 02's; 03-bar reads the bare UAT.md"
        );
    }

    #[test]
    fn phase_scope_stray_context_or_research_does_not_advance_this_phase() {
        let base = tempdir().unwrap();
        let ctx = phase_subdir(base.path(), "03-foo");
        fs::write(ctx.join("04-CONTEXT.md"), "# context").unwrap();
        let result = infer_disk_status(&ctx);
        assert!(!result.has_context, "04-CONTEXT.md is phase 04's");
        assert_eq!(result.status, DiskStatus::Empty);

        let res = phase_subdir(base.path(), "03-bar");
        fs::write(res.join("04-RESEARCH.md"), "# research").unwrap();
        let result = infer_disk_status(&res);
        assert!(!result.has_research, "04-RESEARCH.md is phase 04's");
        assert_eq!(result.status, DiskStatus::Empty);
    }

    #[test]
    fn phase_scope_guard_keeps_this_phases_own_noncanonical_report() {
        let base = tempdir().unwrap();
        let plain = phase_subdir(base.path(), "03-foo");
        put_report(&plain, "03-CORRECTION-VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&plain).verification_status,
            VerificationStatus::Passed
        );
        let unpadded = phase_subdir(base.path(), "5-demo");
        put_report(&unpadded, "05-CORRECTION-VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&unpadded).verification_status,
            VerificationStatus::Passed
        );
        let coded = phase_subdir(base.path(), "CK-01-foundation");
        put_report(&coded, "01-HUMAN-UAT.md", "partial");
        assert_eq!(infer_disk_status(&coded).uat_status, UatStatus::Partial);
    }

    #[test]
    fn phase_scope_guard_keeps_every_report_when_the_dir_has_no_reliable_token() {
        let base = tempdir().unwrap();
        let none = phase_subdir(base.path(), "foo-bar");
        put_report(&none, "04-VERIFICATION.md", "passed");
        let result = infer_disk_status(&none);
        assert_eq!(result.verification_status, VerificationStatus::Passed);
        assert!(result.has_verification);
        let lettered = phase_subdir(base.path(), "P0.3-2-slug");
        put_report(&lettered, "04-VERIFICATION.md", "passed");
        assert_eq!(
            infer_disk_status(&lettered).verification_status,
            VerificationStatus::Passed
        );
    }

    /// Rows measured against gsd-core 1.24.0's `isPhaseArtifact`.
    #[test]
    fn phase_scope_membership_matches_gsd_core_v1_24_0() {
        let member = [
            ("03-VERIFICATION.md", "03-foo"),
            ("3-VERIFICATION.md", "03-foo"),
            ("03-CORRECTION-VERIFICATION.md", "03-foo"),
            ("VERIFICATION.md", "03-foo"),
            ("CORRECTION-VERIFICATION.md", "03-foo"),
            ("03.1-VERIFICATION.md", "03-foo"),
            ("03_VERIFICATION.md", "03-foo"),
            ("03a-VERIFICATION.md", "03A-foo"),
            ("03-VERIFICATION.md", "XR-03-demo"),
            ("xr-03-VERIFICATION.md", "XR-03-demo"),
            ("05-VERIFICATION.md", "5-demo"),
            ("05-UAT.md", "05-80-20-cleanup"),
            ("04-VERIFICATION.md", "foo-bar"),
            ("04-VERIFICATION.md", "P0.3-2-slug"),
            ("01.1-VERIFICATION.md", "01.1-foo"),
            ("03-02-VERIFICATION.md", "03-01-alpha"),
            ("14-VERIFICATION.md", "14-2026-photos"),
            ("7-VERIFICATION.md", "007-demo"),
            ("07.1-UAT.md", "7.1-foo"),
            ("CK-01-VERIFICATION.md", "CK-01-foundation"),
            ("01-VERIFICATION.md", "CK-01-foundation"),
            ("01-VERIFICATION.md", "1-unpadded"),
            ("10-24-VERIFICATION.md", "10-24-7-autonomy"),
            ("03-VERIFICATION.md", ".tmpAbC123"),
        ];
        let stray = [
            ("04-VERIFICATION.md", "03-foo"),
            ("04-VERIFICATION.md", "XR-03-demo"),
            ("06-VERIFICATION.md", "5-demo"),
            ("80-UAT.md", "05-80-20-cleanup"),
            ("01-VERIFICATION.md", "01.1-foo"),
            ("X1-VERIFICATION.md", "03-foo"),
            ("01-bg-VERIFICATION.md", "gsd-651-broad-grep-a1b2"),
            ("2026-VERIFICATION.md", "14-2026-photos"),
            ("007-VERIFICATION.md", "7-demo"),
            ("7-UAT.md", "7.1-foo"),
            ("07-UAT.md", "07.1-foo"),
            ("03A-VERIFICATION.md", "03-foo"),
            ("02-VERIFICATION.md", "CK-01-foundation"),
            ("24-VERIFICATION.md", "10-24-7-autonomy"),
            ("04-CONTEXT.md", "03-foo"),
            ("04-HUMAN-UAT.md", "03-foo"),
        ];
        for (file, dir) in member {
            assert!(
                upstream_is_phase_artifact(file, dir),
                "{file} belongs to {dir} upstream"
            );
        }
        for (file, dir) in stray {
            assert!(
                !upstream_is_phase_artifact(file, dir),
                "{file} does not belong to {dir} upstream"
            );
        }
    }

    #[test]
    fn test_unreadable_verification_artifact_is_fail_safe() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("19-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("19-01-SUMMARY.md"), "summary1").unwrap();
        // A *directory* named like the artifact: `read_to_string` fails.
        fs::create_dir(dir.path().join("19-VERIFICATION.md")).unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::Missing,
            "an unreadable artifact yields the absent value, never an error and \
             never a panic — the reader runs against other people's repositories"
        );
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_verification_on_an_incomplete_phase_does_not_complete_it() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("19-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("19-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("19-01-SUMMARY.md"), "summary1").unwrap();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nstatus: passed\n---\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.status,
            DiskStatus::Partial,
            "Complete is a CONJUNCTION: a passing verification over an unfinished \
             implementation is still unfinished"
        );
        assert_eq!(result.verification_status, VerificationStatus::Passed);
    }

    /// Closed non-YAML blocks with a `status: passed` line a line scan would believe.
    const UNPARSEABLE_BLOCKS: &[(&str, &str)] = &[
        ("unclosed flow", "---\nstatus: passed\nscore: [unclosed\n---\nbody\n"),
        ("bad indent", "---\nstatus: passed\n  bad: indent\n---\nbody\n"),
        ("tab indent", "---\nstatus: passed\n\tbad: tab\n---\nbody\n"),
        (
            "re_verification + indented children (v1.1-phases/06)",
            "---\nphase: 06\nstatus: passed\nre_verification: true\n  previous_status: gaps_found\n  previous_score: 3/5\n---\n# V\n",
        ),
    ];

    #[test]
    fn test_broken_yaml_verification_is_unparseable_and_never_complete() {
        for (label, content) in UNPARSEABLE_BLOCKS {
            assert_eq!(
                verification_status_of(content),
                VerificationStatus::Unparseable,
                "{label}: a closed block that is not YAML is upstream 1.15.0's \
                 `unparseable`; the surviving `status: passed` line must not be read"
            );
            let dir = implementation_complete_dir();
            fs::write(dir.path().join("19-VERIFICATION.md"), content).unwrap();
            let result = infer_disk_status(dir.path());
            assert_eq!(
                result.verification_status,
                VerificationStatus::Unparseable,
                "{label}"
            );
            assert_eq!(
                result.status,
                DiskStatus::Executed,
                "{label}: both 1.14.0 and 1.15.0 read this `executed`, never `complete`"
            );
            assert!(result.has_verification, "{label}");
        }
    }

    #[test]
    fn test_crlf_broken_block_is_still_unparseable() {
        assert_eq!(
            verification_status_of("---\r\nstatus: passed\r\n  bad: indent\r\n---\r\n"),
            VerificationStatus::Unparseable
        );
        assert_eq!(
            verification_status_of("---\r\nstatus: passed\r\n---\r\n"),
            VerificationStatus::Passed
        );
    }

    #[test]
    fn test_unterminated_verification_block_is_missing_not_passed() {
        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("19-VERIFICATION.md"),
            "---\nphase: 19\nstatus: passed\n\n# Verification\n",
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.verification_status,
            VerificationStatus::Missing,
            "upstream's extractFrontmatter returns {{}} for an unterminated block, \
             i.e. `missing`; the `status:` line is not frontmatter"
        );
        assert!(result.has_verification);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_literal_unparseable_status_is_unparseable() {
        assert_eq!(
            verification_status_of("---\nstatus: unparseable\n---\n"),
            VerificationStatus::Unparseable
        );
        assert_eq!(
            VerificationStatus::from_raw("UNPARSEABLE"),
            VerificationStatus::Unparseable
        );
        assert_eq!(VerificationStatus::Unparseable.as_str(), "unparseable");
        assert!(!VerificationStatus::Unparseable.is_passed());
    }

    #[test]
    fn test_repairable_and_duplicate_key_blocks_stay_passed() {
        // `5/5: all verified` needs the ambiguous-colon repair; serde_yml accepts duplicate keys.
        for content in [
            "---\nstatus: passed\nscore: 5/5: all verified\n---\n",
            "---\nstatus: passed\nstatus: passed\n---\n",
        ] {
            assert_eq!(
                verification_status_of(content),
                VerificationStatus::Passed,
                "{content}"
            );
            let dir = implementation_complete_dir();
            fs::write(dir.path().join("19-VERIFICATION.md"), content).unwrap();
            assert_eq!(
                infer_disk_status(dir.path()).status,
                DiskStatus::Complete,
                "{content}"
            );
        }
    }

    #[test]
    fn test_closed_empty_block_is_missing_not_unparseable() {
        assert_eq!(
            verification_status_of("---\n---\nbody\n"),
            VerificationStatus::Missing
        );
        assert_eq!(
            verification_status_of("---\nphase: 19\n---\n\nstatus: passed\n"),
            VerificationStatus::Missing,
            "a body `status:` below a correctly closed block is still body text"
        );
    }

    #[test]
    fn a_report_with_an_empty_last_key_or_a_byte_order_mark_keeps_its_status() {
        for content in [
            "---\nstatus: passed\ngaps:\n---\n",
            "\u{feff}---\nstatus: passed\n---\n",
        ] {
            assert_eq!(
                verification_status_of(content),
                VerificationStatus::Passed,
                "{content:?}"
            );
        }
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("19-UAT.md"),
            "\u{feff}---\nstatus: partial\n---\n",
        )
        .unwrap();
        assert_eq!(infer_disk_status(dir.path()).uat_status.as_str(), "partial");
    }

    #[test]
    fn a_block_that_never_closes_is_scanned_to_the_end() {
        let open = "---\nstatus: halted\nestimate:\n  tokens: 5\ndepends_on: [16-01]\n";
        assert_eq!(
            leading_frontmatter_value(open, "status").as_deref(),
            Some("halted")
        );
        assert_eq!(
            leading_frontmatter_nested_value(open, "estimate", "tokens").as_deref(),
            Some("5")
        );
        assert_eq!(plan_depends_on(open), ["16-01"]);
    }

    #[test]
    fn test_uat_blocking_statuses_set_the_outstanding_gate() {
        // `uat-predicate.cjs`'s set, as written.
        for raw in [
            "partial",
            "diagnosed",
            "pending",
            "blocked",
            "in_progress",
            "failed",
        ] {
            let dir = tempdir().unwrap();
            fs::write(
                dir.path().join("19-UAT.md"),
                format!("---\nstatus: {raw}\n---\n"),
            )
            .unwrap();
            let result = infer_disk_status(dir.path());
            assert!(
                result.uat_status.is_upstream_blocking(),
                "`{raw}` is in GSD's blocking UAT set and must set the gate"
            );
            assert_eq!(result.uat_status.as_str(), raw);
            assert!(
                result.has_uat,
                "presence is still recorded alongside status"
            );
        }
    }

    #[test]
    fn test_uat_statuses_outside_the_blocking_set_do_not_gate() {
        // `deferred` is a human's decision to proceed, not an unanswered gate.
        for raw in ["passed", "deferred", "complete"] {
            let dir = tempdir().unwrap();
            fs::write(
                dir.path().join("19-UAT.md"),
                format!("---\nstatus: {raw}\n---\n"),
            )
            .unwrap();
            let result = infer_disk_status(dir.path());
            assert!(
                !result.uat_status.is_upstream_blocking(),
                "`{raw}` is outside GSD's blocking set; a gate that fires on \
                 everything is as useless as one that fires on nothing"
            );
            assert_eq!(result.uat_status, UatStatus::Other(raw.to_string()));
            assert!(
                !result.uat_status.is_owner_outstanding(),
                "`{raw}` is terminal for the owner too (D-03)"
            );
        }
    }

    #[test]
    fn test_testing_uat_is_owner_outstanding_but_not_upstream_blocking() {
        for raw in [
            "testing",
            "TESTING",
            "\"testing\"",
            "'testing'",
            " Testing ",
        ] {
            let status = UatStatus::from_raw(raw);
            assert_eq!(status, UatStatus::Testing, "{raw}");
            assert!(status.is_owner_outstanding(), "{raw}");
            assert!(!status.is_upstream_blocking(), "{raw}");
            assert_eq!(status.as_str(), "testing");
        }
        for raw in ["testing2", "test", "\"testing'"] {
            assert!(
                matches!(UatStatus::from_raw(raw), UatStatus::Other(_)),
                "{raw}"
            );
        }
        for raw in [
            "partial",
            "diagnosed",
            "pending",
            "blocked",
            "in_progress",
            "failed",
        ] {
            assert!(UatStatus::from_raw(raw).is_owner_outstanding(), "{raw}");
        }
    }

    #[test]
    fn test_quoted_statuses_classify_like_bare_ones() {
        assert_eq!(
            VerificationStatus::from_raw("\"gaps_found\""),
            VerificationStatus::GapsFound
        );
        assert_eq!(
            VerificationStatus::from_raw("'human_needed'"),
            VerificationStatus::HumanNeeded
        );
        assert_eq!(UatStatus::from_raw("\"pending\""), UatStatus::Pending);
        // A lone quote is kept, and a value in Other is the unquoted text.
        assert_eq!(
            UatStatus::from_raw("\""),
            UatStatus::Other("\"".to_string())
        );
        assert_eq!(
            UatStatus::from_raw("'deferred'"),
            UatStatus::Other("deferred".to_string())
        );
    }

    #[test]
    fn a_commented_or_quoted_status_reads_like_a_bare_one() {
        for raw in [
            "passed",
            "passed # ok",
            "\"passed\" # ok",
            "\"passed\"# x",
            "'passed'",
        ] {
            assert_eq!(
                VerificationStatus::from_raw(raw),
                VerificationStatus::Passed,
                "{raw}"
            );
        }
        assert_eq!(UatStatus::from_raw("pending # x"), UatStatus::Pending);
        // No comment: a `#` with no space before it, and one inside the quotes.
        for (raw, text) in [("passed#ok", "passed#ok"), ("\"a # b\"", "a # b")] {
            assert_eq!(
                VerificationStatus::from_raw(raw),
                VerificationStatus::Unknown(text.to_string())
            );
            assert_eq!(UatStatus::from_raw(raw), UatStatus::Other(text.to_string()));
        }

        let dir = implementation_complete_dir();
        fs::write(
            dir.path().join("05-VERIFICATION.md"),
            "---\nstatus: passed # ok\n---\n",
        )
        .unwrap();
        assert_eq!(infer_disk_status(dir.path()).status, DiskStatus::Complete);
    }

    #[test]
    fn test_absent_uat_artifact_yields_the_missing_status() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.uat_status, UatStatus::Missing);
        assert!(!result.uat_status.is_upstream_blocking());
        assert!(!result.has_uat);
    }

    #[test]
    fn test_continue_here_with_a_blocking_row_sets_the_phase_gate() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(".continue-here.md"),
            "## Anti-Patterns\n\n| Pattern | Severity |\n|---|---|\n| Something | advisory |\n| \
             Something else | blocking |\n",
        )
        .unwrap();
        assert!(infer_disk_status(dir.path()).continue_here_blocking);
    }

    #[test]
    fn a_continue_here_row_with_an_escaped_pipe_is_read_by_column() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(".continue-here.md"),
            "| Pattern | Severity |\n|---|---|\n| a \\| b | blocking |\n",
        )
        .unwrap();
        assert!(infer_disk_status(dir.path()).continue_here_blocking);
    }

    #[test]
    fn test_continue_here_key_line_form_sets_the_phase_gate() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join(".continue-here.md"),
            "---\ncontext: phase\n---\n\n- item: do the thing\n- severity: blocking\n",
        )
        .unwrap();
        assert!(infer_disk_status(dir.path()).continue_here_blocking);
    }

    #[test]
    fn test_continue_here_with_no_blocking_row_does_not_set_the_phase_gate() {
        let dir = tempdir().unwrap();
        // No blocking row, but "blocking" in prose and in a filename.
        fs::write(
            dir.path().join(".continue-here.md"),
            "## Anti-Patterns\n\n| Pattern | Severity |\n|---|---|\n| Plan 19-08: \
             `tests/async_blocking_guard.rs` | advisory |\n| Another blocking-sounding note | \
             advisory |\n",
        )
        .unwrap();
        assert!(
            !infer_disk_status(dir.path()).continue_here_blocking,
            "the gate is a blocking-severity ROW, never the file's existence and \
             never the word appearing in prose. A substring match parks every run \
             against a project carrying a stale advisory marker forever"
        );
    }

    #[test]
    fn test_absent_or_unreadable_continue_here_does_not_set_the_phase_gate() {
        let empty = tempdir().unwrap();
        assert!(!infer_disk_status(empty.path()).continue_here_blocking);

        // A directory where the marker should be: read_to_string fails.
        let unreadable = tempdir().unwrap();
        fs::create_dir(unreadable.path().join(".continue-here.md")).unwrap();
        assert!(
            !infer_disk_status(unreadable.path()).continue_here_blocking,
            "an unreadable marker is 'no gate observed', never an error and never \
             a panic"
        );
    }

    #[test]
    fn test_blocking_row_in_a_table_without_a_severity_column_is_not_a_gate() {
        let dir = tempdir().unwrap();
        // "blocking" in a table without a Severity column.
        fs::write(
            dir.path().join(".continue-here.md"),
            "| Item | Description |\n|---|---|\n| One | blocking |\n",
        )
        .unwrap();
        assert!(!infer_disk_status(dir.path()).continue_here_blocking);
    }

    #[test]
    fn test_phase_19_stale_continue_here_marker_is_not_blocking() {
        // Reads this project's own planning directory, which most checkouts lack.
        let planning = Path::new(env!("CARGO_MANIFEST_DIR")).join(".planning");
        let Some(phase_19) = find_phase_dir(&planning, "19") else {
            // Without it the fixtures above still cover the property.
            return;
        };
        if !phase_19.join(".continue-here.md").exists() {
            return;
        }
        assert!(
            !infer_disk_status(&phase_19).continue_here_blocking,
            "phase 19's marker is left over from a completed phase and every one \
             of its severity rows reads `advisory`. If this fires, the gate has \
             been simplified back into an existence check or a substring search, \
             and every run against this project parks forever"
        );
    }

    #[test]
    fn test_verification_status_round_trips_through_its_identifier() {
        for status in [
            VerificationStatus::Missing,
            VerificationStatus::Passed,
            VerificationStatus::GapsFound,
            VerificationStatus::HumanNeeded,
            VerificationStatus::Stale,
        ] {
            assert_eq!(
                VerificationStatus::from_raw(status.as_str()),
                status,
                "as_str and from_raw must name the same value, or a park record \
                 and the state that produced it disagree"
            );
        }
        assert!(VerificationStatus::Passed.is_passed());
        assert!(!VerificationStatus::HumanNeeded.is_passed());
        assert!(!VerificationStatus::Unknown("passed_ish".to_string()).is_passed());
    }

    #[test]
    fn test_archived_phase_returns_complete() {
        let dir = tempdir().unwrap();
        let milestone_dir = dir
            .path()
            .join("milestones")
            .join("v1.0")
            .join("05-state-reader");
        fs::create_dir_all(&milestone_dir).unwrap();
        fs::write(milestone_dir.join("05-01-PLAN.md"), "plan").unwrap();

        fs::create_dir_all(dir.path().join("phases")).unwrap();

        let result = infer_phase_status(dir.path(), "05", PhaseIdConvention::Legacy);
        assert_eq!(result.status, DiskStatus::Complete);
    }

    /// Renumbered by `--reset-phase-numbers`: closed v1.0 and open v2.0 both have phases 1 and 2.
    const RENUMBERED_ROADMAP: &str = "# Roadmap\n\n## Milestones\n\n\
        - \u{2705} **v1.0 Old** - Phases 1-2 (shipped 2026-01-01)\n\
        - \u{1F6A7} **v2.0 New** - Phases 1-2 (in progress)\n\n\
        ## Phases\n\n<details>\n\
        <summary>\u{2705} v1.0 Old (Phases 1-2) - SHIPPED 2026-01-01</summary>\n\n\
        - [x] Phase 1: Old One (1/1 plans) \u{2014} completed 2026-01-01\n\
        - [x] Phase 2: Old Two (1/1 plans) \u{2014} completed 2026-01-01\n\n</details>\n\n\
        - [ ] **Phase 1: New One** - fresh\n\
        - [ ] **Phase 2: New Two** - fresh\n";

    fn renumbered_project() -> (tempfile::TempDir, PathBuf) {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        for old in ["01-old", "02-old"] {
            fs::create_dir_all(planning.join("milestones/v1.0-phases").join(old)).unwrap();
        }
        fs::write(planning.join("ROADMAP.md"), RENUMBERED_ROADMAP).unwrap();
        fs::write(
            planning.join("STATE.md"),
            "---\nmilestone: v2.0\nstatus: executing\n---\n# Project State\n",
        )
        .unwrap();
        (td, planning)
    }

    fn parsed(planning: &Path) -> super::super::ProjectState {
        super::super::parse_project_state_with(planning, &Default::default())
    }

    #[test]
    fn a_renumbered_phase_reads_its_own_directory() {
        let (_td, planning) = renumbered_project();
        let new_one = planning.join("phases/01-new");
        fs::create_dir_all(&new_one).unwrap();
        fs::write(new_one.join("01-01-PLAN.md"), "plan").unwrap();

        let state = parsed(&planning);
        let one = &state.phase_disk_statuses["1"];
        assert_eq!((one.status, one.plan_count), (DiskStatus::Planned, 1));
        assert_eq!(
            state.phase_disk_statuses["2"].status,
            DiskStatus::NoDirectory,
            "a new phase without a directory is not the old one"
        );
        assert_eq!(state.phase_progress().done, 0);
        assert_eq!(
            crate::browser::resolve_active_phase_dir(&planning, &state),
            new_one
        );
    }

    #[test]
    fn a_renumbered_phase_without_a_directory_does_not_open_the_old_one() {
        let (_td, planning) = renumbered_project();
        for id in ["1", "01", "2"] {
            assert_eq!(find_phase_dir(&planning, id), None, "{id}");
        }
        assert_eq!(
            crate::browser::resolve_active_phase_dir(&planning, &parsed(&planning)),
            planning
        );
    }

    #[test]
    fn an_archive_counts_when_its_number_was_not_reused() {
        let dir = tempdir().unwrap();
        let old = dir.path().join("milestones/v1.0-phases/01-old");
        fs::create_dir_all(&old).unwrap();
        let flat = "# Roadmap\n\n- [x] **Phase 1: Old One** - done\n- [ ] **Phase 3: New** - x\n";
        let continued = RENUMBERED_ROADMAP
            .replace("**Phase 1: New One**", "**Phase 3: New One**")
            .replace("**Phase 2: New Two**", "**Phase 4: New Two**");
        for roadmap in [None, Some(flat), Some(continued.as_str())] {
            if let Some(text) = roadmap {
                fs::write(dir.path().join("ROADMAP.md"), text).unwrap();
            }
            assert_eq!(
                infer_phase_status(dir.path(), "1", PhaseIdConvention::Legacy).status,
                DiskStatus::Complete,
                "{roadmap:?}"
            );
            assert_eq!(
                find_phase_dir(dir.path(), "1").as_ref(),
                Some(&old),
                "{roadmap:?}"
            );
        }
    }

    /// A planning directory with the archive of v1.0 (three phases), no `phases/`,
    /// STATE.md at `milestone` and ROADMAP.md with `roadmap` below its title.
    fn archived_v1(milestone: &str, roadmap: &str) -> (tempfile::TempDir, PathBuf) {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        for old in ["01-old", "02-old", "03-old"] {
            fs::create_dir_all(planning.join("milestones/v1.0-phases").join(old)).unwrap();
        }
        fs::write(
            planning.join("STATE.md"),
            format!("---\nmilestone: {milestone}\nstatus: executing\n---\n# Project State\n"),
        )
        .unwrap();
        fs::write(
            planning.join("ROADMAP.md"),
            format!("# Roadmap\n\n{roadmap}"),
        )
        .unwrap();
        (td, planning)
    }

    /// The shipped v1.0 as a bullet, with its range.
    const V1_BULLET: &str = "- \u{2705} **v1.0 Old** - Phases 1-3 (shipped 2026-01-01)\n";
    /// The open v2.0 as a bullet, with the range it restarted.
    const V2_RESTARTED: &str = "- \u{1F6A7} **v2.0 New** - Phases 1-2 (in progress)\n";
    const TWO_OPEN_PHASES: &str =
        "- [ ] **Phase 1: New One** - fresh\n- [ ] **Phase 2: New Two** - fresh\n";

    #[test]
    fn an_open_phase_does_not_take_a_shipped_phases_archive() {
        let bullets =
            |list: &str, phases: &str| format!("## Milestones\n\n{list}\n## Phases\n\n{phases}");
        let ticked = TWO_OPEN_PHASES.replace("- [ ] **Phase 1", "- [x] **Phase 1");
        let link = "[v1.0 archive](milestones/v1.0-ROADMAP.md)\n\n## Phases\n\n";
        for (case, roadmap, done) in [
            (
                "both ranges",
                bullets(&format!("{V1_BULLET}{V2_RESTARTED}"), TWO_OPEN_PHASES),
                0,
            ),
            (
                "the shipped bullet alone",
                bullets(V1_BULLET, TWO_OPEN_PHASES),
                0,
            ),
            (
                "a link to the archive",
                format!("{link}{TWO_OPEN_PHASES}"),
                0,
            ),
            ("no word about v1.0", TWO_OPEN_PHASES.to_string(), 0),
            (
                "the current bullet without a range",
                bullets(
                    &format!("{V1_BULLET}- \u{1F6A7} **v2.0 New** (in progress)\n"),
                    TWO_OPEN_PHASES,
                ),
                0,
            ),
            // The tick alone makes the phase done, not the other phase's directory.
            (
                "both ranges, phase 1 ticked",
                bullets(&format!("{V1_BULLET}{V2_RESTARTED}"), &ticked),
                1,
            ),
            (
                "a collapsed list of v1.0, phase 1 ticked",
                format!(
                    "<details>\n<summary>v1.0 Old - SHIPPED 2026-01-01</summary>\n\n\
                     - [x] Phase 1: Old One\n\n</details>\n\n{ticked}"
                ),
                1,
            ),
        ] {
            let (_td, planning) = archived_v1("v2.0", &roadmap);
            let state = parsed(&planning);
            for id in ["1", "2"] {
                assert_eq!(
                    state.phase_disk_statuses[id].status,
                    DiskStatus::NoDirectory,
                    "{case}: {id}"
                );
            }
            let progress = state.phase_progress();
            assert_eq!((progress.done, progress.total), (done, 2), "{case}");
            for id in ["1", "01"] {
                assert_eq!(find_phase_dir(&planning, id), None, "{case}: {id}");
            }
        }
    }

    #[test]
    fn an_archive_stays_the_phases_own_on_the_roadmaps_or_the_archives_word() {
        let later = "- [ ] **Phase 4: New** - fresh\n";
        for (case, milestone, roadmap) in [
            (
                "a ticked phase of a flat list",
                "v2.0",
                format!("- [x] **Phase 1: Old One** - done\n{later}"),
            ),
            (
                "a phase under the heading of v1.0",
                "v2.0",
                "## v1.0 Old\n\n### Phase 1: Old One\n\n**Goal**: a\n\n\
                 ## v2.0 New\n\n### Phase 4: New\n\n**Goal**: b\n"
                    .to_string(),
            ),
            (
                "the archive of the milestone STATE.md names",
                "v1.0",
                format!("- [ ] **Phase 1: Old One** - done\n{later}"),
            ),
            (
                "a phase in the range of v1.0",
                "v2.0",
                format!(
                    "## Milestones\n\n{V1_BULLET}\
                     - \u{1F6A7} **v2.0 New** - Phases 4-5 (in progress)\n\n\
                     ## Phases\n\n- [ ] **Phase 1: Old One** - done\n{later}"
                ),
            ),
        ] {
            let (_td, planning) = archived_v1(milestone, &roadmap);
            assert_eq!(
                parsed(&planning).phase_disk_statuses["1"].status,
                DiskStatus::Complete,
                "{case}"
            );
            assert_eq!(
                find_phase_dir(&planning, "1"),
                Some(planning.join("milestones/v1.0-phases/01-old")),
                "{case}"
            );
        }
    }

    #[test]
    fn a_phase_finds_its_own_archive_behind_another_phases() {
        let roadmap =
            format!("## Milestones\n\n{V1_BULLET}{V2_RESTARTED}\n## Phases\n\n{TWO_OPEN_PHASES}");
        let (_td, planning) = archived_v1("v2.0", &roadmap);
        let identity = IdentityContext::default();
        let own = planning.join("milestones/v2.0-phases/01-new");
        let listing = |name: &str, dir: &str| ArchiveListing {
            name: name.to_string(),
            root: planning.join("milestones").join(name),
            dirs: vec![dir.to_string()],
        };
        for own_first in [false, true] {
            let mut archives = vec![
                listing("v1.0-phases", "01-old"),
                listing("v2.0-phases", "01-new"),
            ];
            if own_first {
                archives.reverse();
            }
            let listings = PhaseListings::new(&planning);
            assert!(listings.archived.set(archives).is_ok());
            assert_eq!(
                listings.find("1", &identity),
                Some(own.clone()),
                "own first: {own_first}"
            );
        }
    }

    /// Ids naming their milestone or phase never restart, so they need no evidence.
    #[test]
    fn an_archive_belongs_to_an_open_phase_whose_id_never_restarts() {
        for (config, heading, id, dir) in [
            (
                r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
                "### [GSD.01] 05: Old",
                "GSD.01-05",
                "GSD.01-05-old",
            ),
            (
                r#"{"phase_id_convention":"milestone-prefixed"}"#,
                "### Phase 1-05: Old",
                "1-05",
                "01-05-old",
            ),
            (
                r#"{"phase_naming":"custom"}"#,
                "### Phase AUTH: Old",
                "AUTH",
                "AUTH",
            ),
        ] {
            let (_td, planning) = archived_v1("v2.0", &format!("{heading}\n\n**Goal**: a\n"));
            fs::write(planning.join("config.json"), config).unwrap();
            let own = planning.join("milestones/v1.0-phases").join(dir);
            fs::create_dir_all(&own).unwrap();
            let state = parsed(&planning);
            assert_eq!(state.phases.len(), 1, "{config}");
            assert_eq!(
                (state.phases[0].number.as_str(), state.phases[0].completed),
                (id, false)
            );
            assert_eq!(
                state.phase_disk_statuses[id].status,
                DiskStatus::Complete,
                "{id}"
            );
            assert_eq!(find_phase_dir(&planning, id), Some(own), "{id}");
        }
    }

    /// One parse lists each root once and shares it.
    #[test]
    fn shared_listings_read_each_phase_root_once() {
        let dir = tempdir().unwrap();
        let live = dir.path().join("phases/02-live");
        let shipped = dir.path().join("milestones/v1.0-phases/01-shipped");
        fs::create_dir_all(&live).unwrap();
        fs::create_dir_all(&shipped).unwrap();
        let identity = IdentityContext::default();
        let listings = PhaseListings::new(dir.path());
        let status = |id: &str| infer_phase_status_in(&listings, id, &identity).status;
        assert_eq!(status("1"), DiskStatus::Complete);
        assert_eq!(status("2"), DiskStatus::Empty);

        // Gone from disk, still in the listing: neither root is listed again.
        fs::remove_dir(&shipped).unwrap();
        fs::create_dir(dir.path().join("phases/03-late")).unwrap();
        assert_eq!(status("1"), DiskStatus::Complete);
        assert_eq!(status("3"), DiskStatus::NoDirectory);
        assert_eq!(
            infer_phase_status_with(dir.path(), "3", &identity).status,
            DiskStatus::Empty,
            "a lookup of its own lists again"
        );
    }

    #[test]
    fn test_find_phase_dir_in_phases() {
        let dir = tempdir().unwrap();
        let phase_dir = dir.path().join("phases").join("05-state-reader");
        fs::create_dir_all(&phase_dir).unwrap();

        let found = find_phase_dir(dir.path(), "05");
        assert!(found.is_some());
        assert_eq!(found.unwrap(), phase_dir);
    }

    #[test]
    fn test_security_md_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-SECURITY.md"), "security").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            result.has_security,
            "has_security should be true for *-SECURITY.md"
        );
        // SECURITY.md is informational — must not affect plan/summary/status counts.
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
        assert_eq!(result.status, DiskStatus::Empty);
    }

    #[test]
    fn test_standalone_security_md_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("SECURITY.md"), "security").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            result.has_security,
            "has_security should be true for bare SECURITY.md"
        );
    }

    #[test]
    fn test_empty_dir_has_no_security() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert!(!result.has_security);
    }

    #[test]
    fn test_uat_md_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-UAT.md"), "uat").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_uat, "has_uat should be true for *-UAT.md");
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
        assert_eq!(result.status, DiskStatus::Empty);
    }

    #[test]
    fn test_standalone_uat_md_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("UAT.md"), "uat").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_uat, "has_uat should be true for bare UAT.md");
    }

    #[test]
    fn test_empty_dir_has_no_uat() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert!(!result.has_uat);
    }

    #[test]
    fn test_spec_md_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-SPEC.md"), "spec").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_spec);
        assert!(!result.has_ui_spec);
        assert!(!result.has_ai_spec);
        assert_eq!(result.status, DiskStatus::Empty);
    }

    #[test]
    fn test_ai_spec_does_not_trigger_spec() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-AI-SPEC.md"), "ai-spec").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_ai_spec);
        assert!(
            !result.has_spec,
            "AI-SPEC.md must not be misclassified as SPEC.md"
        );
    }

    #[test]
    fn test_eval_review_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-EVAL-REVIEW.md"), "eval").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_eval_review);
        assert!(
            !result.has_review,
            "EVAL-REVIEW.md must not be misclassified as REVIEW.md"
        );
    }

    /// As `code-review-disposition.md` renders it; `open: 2` is deliberately stale, since the table
    /// is what a human edits.
    const LEDGER_SAMPLE: &str = "---\nphase: 05\nreview: 05-REVIEW.md\ntitles: json\nfindings:\n  - id: CR-01\n    severity: critical\n    disposition: open\n    title: \"Parser: loses data\"\nopen: 2\ntotal: 4\nrecorded: 2026-09-26T10:00:00.000Z\n---\n\n# Phase 05: Code Review Disposition\n\n| Finding | Severity | Disposition | Source |\n|---------|----------|-------------|--------|\n| CR-01 | critical | open | - |\n| WR-02 | warning | fixed | 05-REVIEW-FIX.md |\n| WR-03 | warning | deferred | waiting on team A \\| team B |\n| IN-01 | info | skipped | 05-REVIEW-FIX.md (not in the current review) |\n\nDispositions: `open` (recorded, not yet triaged), `fixed`, `skipped`, `deferred`.\n";

    fn disposition(open: u32, fixed: u32, skipped: u32, deferred: u32) -> ReviewDisposition {
        ReviewDisposition {
            open,
            fixed,
            skipped,
            deferred,
        }
    }

    #[test]
    fn test_review_disposition_ledger_alone_is_not_a_review() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-REVIEW-DISPOSITION.md"), LEDGER_SAMPLE).unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            !result.has_review,
            "the ledger is a sibling of REVIEW.md, never the review itself"
        );
        assert_eq!(result.review_disposition, Some(disposition(1, 1, 1, 1)));
        assert_eq!(result.status, DiskStatus::Empty);
        assert_eq!((result.plan_count, result.summary_count), (0, 0));
        for (flag, set) in [
            ("has_plans", result.has_plans),
            ("has_summaries", result.has_summaries),
            ("has_context", result.has_context),
            ("has_research", result.has_research),
            ("has_verification", result.has_verification),
            ("has_eval_review", result.has_eval_review),
            ("has_ui_review", result.has_ui_review),
            ("has_uat", result.has_uat),
            ("has_security", result.has_security),
        ] {
            assert!(!set, "the ledger must set no other flag: {flag}");
        }
    }

    #[test]
    fn test_review_disposition_counts_come_from_the_table() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-REVIEW.md"), "---\nphase: 05\n---\n").unwrap();
        fs::write(dir.path().join("05-REVIEW-DISPOSITION.md"), LEDGER_SAMPLE).unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_review);
        let counts = result.review_disposition.expect("a ledger with rows");
        assert_eq!(
            counts,
            disposition(1, 1, 1, 1),
            "the TABLE wins over the frontmatter `open: 2`"
        );
        assert_eq!(counts.total(), 4);
    }

    #[test]
    fn test_review_disposition_row_grammar() {
        let table = |rows: &str| {
            format!(
                "# Ledger\n\n| Finding | Severity | Disposition | Source |\n|---|---|---|---|\n{rows}"
            )
        };
        // Case-insensitive; any other word leaves the finding open.
        assert_eq!(
            parse_review_disposition(&table(
                "| WR-07 | warning | Deferred | x |\n| WR-08 | warning | FIXED | x |\n| WR-09 | warning | later | x |\n"
            )),
            Some(disposition(1, 1, 0, 1))
        );
        // A duplicate id counts once; the first occurrence wins.
        assert_eq!(
            parse_review_disposition(&table(
                "| CR-01 | critical | fixed | a |\n| CR-01 | critical | open | b |\n"
            )),
            Some(disposition(0, 1, 0, 0))
        );
        // BL ids count; prose, non-finding rows and fenced rows do not.
        assert_eq!(
            parse_review_disposition(&table(
                "| BL-01 | blocker | deferred | later |\n| Note | - | open | - |\n\nSee | CR-09 | x | open |\n```\n| CR-02 | critical | open | - |\n```\n~~~\n| CR-03 | critical | open | - |\n~~~\n"
            )),
            Some(disposition(0, 0, 0, 1))
        );
        assert_eq!(
            parse_review_disposition(&table("")),
            None,
            "zero rows is None"
        );
        assert_eq!(parse_review_disposition(""), None);
    }

    /// Only the ledger's own table counts, not text around it or fenced.
    #[test]
    fn test_review_disposition_reads_only_the_ledger_table() {
        const FOREIGN: &str = "| Id | Severity | State |\n|---|---|---|\n| CR-01 | critical | fixed |\n| CR-77 | critical | fixed |\n";
        let counted = Some(disposition(1, 1, 1, 1));
        let (frontmatter, body) = LEDGER_SAMPLE
            .split_once("# Phase 05")
            .expect("the sample has a title");
        for (case, ledger) in [
            (
                "after the legend",
                format!("{LEDGER_SAMPLE}\n## Notes\n\n{FOREIGN}"),
            ),
            (
                "before the title",
                format!("{frontmatter}{FOREIGN}\n# Phase 05{body}"),
            ),
            (
                "in a fence between the title and the table",
                LEDGER_SAMPLE.replace(
                    "Disposition\n\n| Finding",
                    &format!("Disposition\n\n```\n{FOREIGN}```\n\n| Finding"),
                ),
            ),
            (
                "a table without a disposition above the ledger",
                LEDGER_SAMPLE.replace(
                    "Disposition\n\n| Finding",
                    "Disposition\n\n| Id | Owner |\n|---|---|\n| CR-88 | Ann |\n\n| Finding",
                ),
            ),
        ] {
            assert_ne!(ledger, LEDGER_SAMPLE, "{case}");
            assert_eq!(parse_review_disposition(&ledger), counted, "{case}");
            let crlf = ledger.replace('\n', "\r\n");
            assert_eq!(parse_review_disposition(&crlf), counted, "{case}, CRLF");
        }
        assert_eq!(
            parse_review_disposition("# Notes\n\n| Id | Owner |\n|---|---|\n| CR-01 | Ann |\n"),
            None,
            "a person's own table is no ledger"
        );
    }

    /// Without its legend a ledger has no end but the file's.
    #[test]
    fn test_review_disposition_without_a_legend_is_read_to_the_end() {
        let (table, _) = LEDGER_SAMPLE
            .split_once("Dispositions: ")
            .expect("the sample has a legend");
        assert_eq!(
            parse_review_disposition(&format!("{table}| CR-02 | critical | fixed | - |\n")),
            Some(disposition(1, 2, 1, 1))
        );
        // A fence that is opened and never closed hides nothing.
        assert_eq!(
            parse_review_disposition(&format!("{table}```\n| CR-02 | critical | fixed | - |\n")),
            Some(disposition(1, 2, 1, 1))
        );
    }

    /// Archives, earlier iterations and fix reports that gsd-core keeps beside a review.
    #[test]
    fn test_review_siblings_are_not_the_review() {
        let dir = tempdir().unwrap();
        for name in [
            "05-REVIEW.pass-1.md",
            "05-REVIEW.iter2.md",
            "05-REVIEW-FIX.previous.md",
            "05-REVIEW-CARRIED.md",
        ] {
            fs::write(dir.path().join(name), "# x\n").unwrap();
        }
        let result = infer_disk_status(dir.path());
        assert!(!result.has_review);
        assert_eq!(result.review_disposition, None);
        fs::write(dir.path().join("05-REVIEW.md"), "# x\n").unwrap();
        assert!(infer_disk_status(dir.path()).has_review);
    }

    #[test]
    fn test_review_disposition_absent_is_none() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-REVIEW.md"), "review").unwrap();
        assert_eq!(infer_disk_status(dir.path()).review_disposition, None);
        fs::write(dir.path().join("05-REVIEW-DISPOSITION.md"), "# no table\n").unwrap();
        assert_eq!(infer_disk_status(dir.path()).review_disposition, None);
    }

    #[cfg(unix)]
    #[test]
    fn test_unreadable_review_disposition_is_none() {
        let dir = tempdir().unwrap();
        // A dangling symlink: collected by name, and the open fails.
        std::os::unix::fs::symlink(
            dir.path().join("missing-target"),
            dir.path().join("05-REVIEW-DISPOSITION.md"),
        )
        .unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.review_disposition, None);
        assert!(!result.has_review);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_named_like_a_ledger_does_not_block_the_scan() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempdir().unwrap();
        mkfifo(&dir.path().join("05-REVIEW-DISPOSITION.md"));
        let path = dir.path().to_path_buf();
        let result = within_5s(move || infer_disk_status(&path));
        assert_eq!(result.review_disposition, None);
    }

    #[test]
    fn test_review_disposition_read_is_capped() {
        let dir = tempdir().unwrap();
        let mut content = String::from("| CR-01 | critical | open | - |\n");
        // Padding past the cap, then a row that must never be read.
        content.push_str(&"x".repeat(REVIEW_DISPOSITION_READ_CAP as usize + 1024));
        content.push_str("\n| WR-01 | warning | fixed | - |\n");
        fs::write(dir.path().join("05-REVIEW-DISPOSITION.md"), content).unwrap();
        assert_eq!(
            infer_disk_status(dir.path()).review_disposition,
            Some(disposition(1, 0, 0, 0)),
            "only the capped prefix is read"
        );
    }

    #[test]
    fn test_review_disposition_sorted_first_ledger_is_read() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("05-REVIEW-DISPOSITION.md"),
            "| CR-01 | critical | deferred | - |\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("REVIEW-DISPOSITION.md"),
            "| CR-01 | critical | fixed | - |\n",
        )
        .unwrap();
        for _ in 0..4 {
            assert_eq!(
                infer_disk_status(dir.path()).review_disposition,
                Some(disposition(0, 0, 0, 1))
            );
        }
    }

    #[test]
    fn test_empty_dir_has_no_spec_or_eval_review() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert!(!result.has_spec);
        assert!(!result.has_eval_review);
    }

    #[test]
    fn test_fix_summary_not_counted() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        // A FIX summary must not inflate the count or flip status.
        fs::write(dir.path().join("05-01-FIX-01-SUMMARY.md"), "fix").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(
            result.summary_count, 1,
            "FIX summary must not be counted in summary_count"
        );
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_gapclosure_summary_not_counted() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        // GAPCLOSURE summary must not flip a still-incomplete phase to Complete.
        fs::write(dir.path().join("05-GAPCLOSURE-SUMMARY.md"), "gap").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(
            result.summary_count, 1,
            "GAPCLOSURE summary must not be counted"
        );
        assert_eq!(result.status, DiskStatus::Partial);
    }

    #[test]
    fn test_plan_review_not_counted_as_plan() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-01-PLAN-REVIEW.md"), "review").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.plan_count, 1,
            "PLAN-REVIEW.md must not be counted as a plan"
        );
        assert_eq!(result.status, DiskStatus::Planned);
        assert!(!result.has_review, "a plan review is not a code review");
        fs::write(dir.path().join("PLAN-REVIEW.md"), "review").unwrap();
        assert!(!infer_disk_status(dir.path()).has_review);
        fs::write(dir.path().join("05-REVIEW.md"), "review").unwrap();
        assert!(infer_disk_status(dir.path()).has_review);
    }

    #[test]
    fn test_superseded_plan_excluded_from_counts() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        // A superseded plan and its summary are not counted.
        fs::write(
            dir.path().join("05-02-PLAN.md"),
            "---\nstatus: superseded\n---\nbody",
        )
        .unwrap();
        fs::write(dir.path().join("05-02-SUMMARY.md"), "summary2").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.plan_count, 1,
            "superseded plan must be excluded from plan_count"
        );
        assert_eq!(
            result.summary_count, 1,
            "summary of a superseded plan must not be counted"
        );
        assert_eq!(result.status, DiskStatus::Executed);
        // A comment or quotes around the status change nothing.
        for (plan, status) in [
            ("05-03-PLAN.md", "superseded # moved to 05"),
            ("05-04-PLAN.md", "\"superseded\""),
        ] {
            fs::write(
                dir.path().join(plan),
                format!("---\nstatus: {status}\n---\nbody"),
            )
            .unwrap();
            assert_eq!(infer_disk_status(dir.path()).plan_count, 1, "{status}");
        }
    }

    #[test]
    fn test_unmatched_summary_not_counted() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        // A summary with no matching plan ID must not be counted.
        fs::write(dir.path().join("05-99-SUMMARY.md"), "orphan").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(
            result.summary_count, 0,
            "summary without a matching plan must not be counted"
        );
        assert_eq!(result.status, DiskStatus::Planned);
    }

    /// Four slugged plans, four bare `NN-MM-SUMMARY.md` partners and a passing verification.
    #[test]
    fn slugged_plans_pair_with_the_slugless_summaries_gsd_writes() {
        let dir = tempdir().unwrap();
        for (plan, summary) in [
            (
                "13-01-verse-pipeline-fourteen-translations-PLAN.md",
                "13-01-SUMMARY.md",
            ),
            (
                "13-02-translation-registry-native-twins-PLAN.md",
                "13-02-SUMMARY.md",
            ),
            (
                "13-03-book-name-registry-vendoring-PLAN.md",
                "13-03-SUMMARY.md",
            ),
            (
                "13-04-registry-derived-call-sites-PLAN.md",
                "13-04-SUMMARY.md",
            ),
        ] {
            fs::write(dir.path().join(plan), "plan").unwrap();
            fs::write(dir.path().join(summary), "summary").unwrap();
        }
        fs::write(dir.path().join("13-CONTEXT.md"), "ctx").unwrap();
        fs::write(dir.path().join("13-RESEARCH.md"), "res").unwrap();
        fs::write(
            dir.path().join("13-VERIFICATION.md"),
            "---\nstatus: passed\n---\nbody",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 4);
        assert_eq!(
            result.summary_count, 4,
            "a slugless summary must pair with the slugged plan sharing its index"
        );
        assert_eq!(result.status, DiskStatus::Complete);
    }

    /// Inserted (decimal) phases pair too, pad-insensitively.
    #[test]
    fn slugged_decimal_phase_plans_pair_with_their_summaries() {
        let dir = tempdir().unwrap();
        for (plan, summary) in [
            ("07.1-01-apply-owner-rulings-PLAN.md", "07.1-01-SUMMARY.md"),
            ("07.1-02-booking-har-PLAN.md", "7.1-2-SUMMARY.md"),
        ] {
            fs::write(dir.path().join(plan), "---\nestimate:\n  tokens: 5\n---\n").unwrap();
            fs::write(dir.path().join(summary), "summary").unwrap();
        }
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 2);
        let labels: Vec<String> = result.plan_tokens.iter().map(PlanTokens::label).collect();
        assert_eq!(labels, ["07.1-01", "07.1-02"]);
    }

    /// Same shape with gaps found: executed, not complete, and never `Planned`.
    #[test]
    fn a_slugged_phase_with_gaps_found_reads_executed_not_planned() {
        let dir = tempdir().unwrap();
        for (plan, summary) in [
            (
                "16-01-widget-strings-reader-tracer-PLAN.md",
                "16-01-SUMMARY.md",
            ),
            (
                "16-02-fallback-ladder-and-language-gates-PLAN.md",
                "16-02-SUMMARY.md",
            ),
        ] {
            fs::write(dir.path().join(plan), "plan").unwrap();
            fs::write(dir.path().join(summary), "summary").unwrap();
        }
        fs::write(
            dir.path().join("16-VERIFICATION.md"),
            "---\nstatus: gaps_found\n---\nbody",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());
        assert_eq!(result.summary_count, 2);
        assert_eq!(result.status, DiskStatus::Executed);
        assert_eq!(result.verification_status, VerificationStatus::GapsFound);
    }

    /// A phase-level `NN-SUMMARY.md` has no `NN-MM` index and pairs with nothing.
    #[test]
    fn a_phase_level_summary_pairs_with_no_plan() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("13-01-verse-pipeline-PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("13-SUMMARY.md"), "phase-level").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(
            result.summary_count, 0,
            "a phase-level NN-SUMMARY.md has no plan index and must pair with nothing"
        );
        assert_eq!(result.status, DiskStatus::Planned);
    }

    /// A slugless summary for an index two plans share satisfies neither.
    #[test]
    fn one_summary_cannot_satisfy_two_plans_sharing_an_index() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-alpha-PLAN.md"), "plan a").unwrap();
        fs::write(dir.path().join("05-01-beta-PLAN.md"), "plan b").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(
            result.summary_count, 0,
            "an index naming two surviving plans must pair with neither"
        );
        assert_ne!(
            result.status,
            DiskStatus::Executed,
            "an ambiguous pairing must never read as executed"
        );
    }

    /// Exact stems win, so plans sharing an index still pair by slug.
    #[test]
    fn an_exact_stem_match_pairs_even_when_the_index_is_ambiguous() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-alpha-PLAN.md"), "plan a").unwrap();
        fs::write(dir.path().join("05-01-beta-PLAN.md"), "plan b").unwrap();
        fs::write(dir.path().join("05-01-alpha-SUMMARY.md"), "sum a").unwrap();
        fs::write(dir.path().join("05-01-beta-SUMMARY.md"), "sum b").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 2);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    /// Two summaries of one plan count once.
    #[test]
    fn two_summaries_for_one_plan_count_once() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("13-01-verse-pipeline-PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("13-01-SUMMARY.md"), "bare").unwrap();
        fs::write(
            dir.path().join("13-01-verse-pipeline-SUMMARY.md"),
            "slugged",
        )
        .unwrap();
        fs::write(dir.path().join("13-02-second-PLAN.md"), "plan2").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(
            result.summary_count, 1,
            "both summaries name plan 13-01; that is one plan executed, not two"
        );
        assert_eq!(result.status, DiskStatus::Partial);
    }

    /// `5-1` and `05-01` are one index.
    #[test]
    fn the_pairing_index_is_numeric_not_lexical() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("5-1-unpadded-slug-PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(result.summary_count, 1);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    /// A superseded plan is excluded from both keys.
    #[test]
    fn a_superseded_slugged_plan_still_drops_its_slugless_summary() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-alpha-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        fs::write(
            dir.path().join("05-02-beta-PLAN.md"),
            "---\nstatus: superseded\n---\nbody",
        )
        .unwrap();
        fs::write(dir.path().join("05-02-SUMMARY.md"), "summary2").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(
            result.summary_count, 1,
            "the superseded plan's index must not be a pairing target"
        );
        assert_eq!(result.status, DiskStatus::Executed);
    }

    /// `14-REMEDIATION-SUMMARY.md` parses to no index and stays uncounted.
    #[test]
    fn a_non_numeric_suffixed_summary_pairs_with_nothing() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("14-01-l10n-infrastructure-PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("14-01-SUMMARY.md"), "summary").unwrap();
        fs::write(dir.path().join("14-REMEDIATION-SUMMARY.md"), "remediation").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(result.summary_count, 1);
    }

    /// Bare `PLAN.md` and `SUMMARY.md` pair on their empty stems; the index tier must not disturb
    /// that.
    #[test]
    fn the_bare_plan_summary_pair_is_untouched_by_the_index_tier() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("SUMMARY.md"), "summary").unwrap();
        // An indexed summary finds no partner in the bare plan.
        fs::write(dir.path().join("07-03-SUMMARY.md"), "orphan").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(result.summary_count, 1);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_normal_two_plan_two_summary_is_executed() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-02-PLAN.md"), "plan2").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        fs::write(dir.path().join("05-02-SUMMARY.md"), "summary2").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 2);
        assert_eq!(result.summary_count, 2);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_standalone_summary_requires_standalone_plan() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("PLAN.md"), "plan").unwrap();
        fs::write(dir.path().join("SUMMARY.md"), "summary").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 1);
        assert_eq!(result.summary_count, 1);
        assert_eq!(result.status, DiskStatus::Executed);
    }

    #[test]
    fn test_standalone_summary_without_plan_not_counted() {
        let dir = tempdir().unwrap();
        // Standalone SUMMARY.md with no PLAN.md must not be counted.
        fs::write(dir.path().join("SUMMARY.md"), "summary").unwrap();
        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
        assert_eq!(result.status, DiskStatus::Empty);
    }

    #[test]
    fn test_find_phase_dir_in_milestones() {
        let dir = tempdir().unwrap();
        let milestone_phase = dir
            .path()
            .join("milestones")
            .join("v1.0")
            .join("03-something");
        fs::create_dir_all(&milestone_phase).unwrap();
        fs::create_dir_all(dir.path().join("phases")).unwrap();

        let found = find_phase_dir(dir.path(), "03");
        assert!(found.is_some());
        assert_eq!(found.unwrap(), milestone_phase);
    }

    #[test]
    fn test_phase_dir_matches_year_prefixed() {
        assert!(phase_dir_matches(
            "14-2026-foo",
            "14",
            PhaseIdConvention::Legacy
        ));
    }

    #[test]
    fn test_phase_dir_matches_decimal() {
        assert!(phase_dir_matches(
            "0.3-slug",
            "0.3",
            PhaseIdConvention::Legacy
        ));
    }

    #[test]
    fn test_phase_dir_matches_letter_prefixed_id() {
        assert!(phase_dir_matches(
            "M1-2-slug",
            "M1-2",
            PhaseIdConvention::Legacy
        ));
    }

    #[test]
    fn test_phase_dir_matches_project_code_prefixed() {
        assert!(phase_dir_matches(
            "AB-29-slug",
            "AB-29",
            PhaseIdConvention::Legacy
        ));
    }

    #[test]
    fn test_phase_dir_matches_pad_insensitive() {
        assert!(phase_dir_matches("3-foo", "3", PhaseIdConvention::Legacy));
        assert!(phase_dir_matches("03-foo", "3", PhaseIdConvention::Legacy));
    }

    #[test]
    fn test_phase_dir_matches_rejects_longer_number() {
        assert!(!phase_dir_matches("14-foo", "1", PhaseIdConvention::Legacy));
    }

    #[test]
    fn test_phase_dir_matches_rejects_decimal_boundary() {
        assert!(!phase_dir_matches(
            "1.2-foo",
            "1",
            PhaseIdConvention::Legacy
        ));
    }

    /// The checklist says `7.1`, the directory is `07.1-slug`.
    #[test]
    fn test_phase_dir_matches_decimal_pad_insensitive() {
        assert!(phase_dir_matches(
            "07.1-apply-owner-rulings",
            "7.1",
            PhaseIdConvention::Legacy
        ));
        assert!(phase_dir_matches(
            "07.1-apply-owner-rulings",
            "07.1",
            PhaseIdConvention::Legacy
        ));
        assert!(phase_dir_matches(
            "7.1-apply",
            "07.1",
            PhaseIdConvention::Legacy
        ));
        assert!(!phase_dir_matches(
            "07.10-foo",
            "7.1",
            PhaseIdConvention::Legacy
        ));
        assert!(!phase_dir_matches(
            "07-consolidation",
            "7.1",
            PhaseIdConvention::Legacy
        ));
        assert!(!phase_dir_matches(
            "07.1-apply",
            "7",
            PhaseIdConvention::Legacy
        ));
    }

    #[test]
    fn test_find_phase_dir_year_prefixed() {
        let dir = tempdir().unwrap();
        let phase_dir = dir.path().join("phases").join("14-2026-foo");
        fs::create_dir_all(&phase_dir).unwrap();

        let found = find_phase_dir(dir.path(), "14");
        assert!(found.is_some());
        assert_eq!(found.unwrap(), phase_dir);
    }

    #[test]
    fn test_find_phase_dir_decimal() {
        let dir = tempdir().unwrap();
        let phase_dir = dir.path().join("phases").join("0.3-foo");
        fs::create_dir_all(&phase_dir).unwrap();

        let found = find_phase_dir(dir.path(), "0.3");
        assert!(found.is_some());
        assert_eq!(found.unwrap(), phase_dir);
    }

    #[test]
    fn a_project_code_prefix_is_ignored_for_a_plain_number() {
        let dir = tempdir().unwrap();
        let planning = dir.path();
        let make = |rel: &str| fs::create_dir_all(planning.join(rel)).unwrap();
        make("phases/CK-01-foundation");
        make("phases/CK-07.1-inserted");
        make("phases/CK-14-later");
        make("milestones/v1.0-phases/CK-03-shipped");
        fs::write(planning.join("phases/CK-01-foundation/01-01-PLAN.md"), "").unwrap();
        let found = |id: &str| dir_name(find_phase_dir(planning, id));
        let status = |id: &str| infer_phase_status(planning, id, PhaseIdConvention::Legacy).status;
        for id in ["1", "01"] {
            assert_eq!(found(id).as_deref(), Some("CK-01-foundation"), "{id}");
            assert_eq!(status(id), DiskStatus::Planned, "{id}");
        }
        assert_eq!(found("7.1").as_deref(), Some("CK-07.1-inserted"));
        assert_eq!(found("7"), None, "7.1 is another phase");
        assert_eq!(found("3").as_deref(), Some("CK-03-shipped"));
        assert_eq!(status("3"), DiskStatus::Complete);
        // Without its own directory, phase 1 does not take phase 14's.
        fs::remove_dir_all(planning.join("phases/CK-01-foundation")).unwrap();
        assert_eq!(found("1"), None);
        assert_eq!(status("1"), DiskStatus::NoDirectory);

        // The code does not tell two directories of one number apart.
        let select = |names: &[&str], id: &str| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            select_phase_dir(&names, id, PhaseIdConvention::Legacy)
        };
        let one = |name: &str| DirSelection::One(name.to_string());
        let two = DirSelection::Ambiguous(2);
        assert_eq!(select(&["CK-01-a", "01-b"], "1"), two);
        assert_eq!(select(&["01-b", "CK-01-a"], "1"), two);
        assert_eq!(select(&["CK-01-a"], "1"), one("CK-01-a"));
        // A prefix in the query is part of the phase's name.
        assert_eq!(
            select(&["29-slug", "AB-29-slug"], "AB-29"),
            one("AB-29-slug")
        );
        assert_eq!(
            select(&["29-slug", "CK-29-slug"], "AB-29"),
            DirSelection::Missing
        );
    }

    #[test]
    fn test_coverage_md_detected() {
        let bare = tempdir().unwrap();
        fs::write(bare.path().join("COVERAGE.md"), "coverage").unwrap();
        assert!(infer_disk_status(bare.path()).has_coverage);

        let prefixed = tempdir().unwrap();
        fs::write(prefixed.path().join("05-COVERAGE.md"), "coverage").unwrap();
        assert!(infer_disk_status(prefixed.path()).has_coverage);
    }

    #[test]
    fn test_windows_md_detected() {
        let bare = tempdir().unwrap();
        fs::write(bare.path().join("WINDOWS.md"), "windows").unwrap();
        assert!(infer_disk_status(bare.path()).has_windows);

        let prefixed = tempdir().unwrap();
        fs::write(prefixed.path().join("05-WINDOWS.md"), "windows").unwrap();
        assert!(infer_disk_status(prefixed.path()).has_windows);
    }

    #[test]
    fn test_deferred_items_md_detected() {
        let bare = tempdir().unwrap();
        fs::write(bare.path().join("deferred-items.md"), "deferred").unwrap();
        assert!(infer_disk_status(bare.path()).has_deferred_items);

        let prefixed = tempdir().unwrap();
        fs::write(prefixed.path().join("05-deferred-items.md"), "deferred").unwrap();
        assert!(infer_disk_status(prefixed.path()).has_deferred_items);
    }

    #[test]
    fn test_skeleton_md_detected() {
        let bare = tempdir().unwrap();
        fs::write(bare.path().join("SKELETON.md"), "skeleton").unwrap();
        assert!(infer_disk_status(bare.path()).has_skeleton);

        let prefixed = tempdir().unwrap();
        fs::write(prefixed.path().join("05-01-SKELETON.md"), "skeleton").unwrap();
        assert!(infer_disk_status(prefixed.path()).has_skeleton);
    }

    #[test]
    fn test_new_artifacts_do_not_affect_counts_or_status() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("COVERAGE.md"), "coverage").unwrap();
        fs::write(dir.path().join("WINDOWS.md"), "windows").unwrap();
        fs::write(dir.path().join("deferred-items.md"), "deferred").unwrap();
        fs::write(dir.path().join("SKELETON.md"), "skeleton").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(result.has_coverage);
        assert!(result.has_windows);
        assert!(result.has_deferred_items);
        assert!(result.has_skeleton);
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
        assert_eq!(
            result.status,
            DiskStatus::Empty,
            "informational artifacts must not change status"
        );
    }

    #[test]
    fn test_per_plan_security_still_detected() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-SECURITY.md"), "security").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            result.has_security,
            "05-01-SECURITY.md must still set has_security"
        );
        assert_eq!(result.plan_count, 0);
        assert_eq!(result.summary_count, 0);
    }

    #[test]
    fn test_empty_dir_has_no_new_artifacts() {
        let dir = tempdir().unwrap();
        let result = infer_disk_status(dir.path());
        assert!(!result.has_coverage);
        assert!(!result.has_windows);
        assert!(!result.has_deferred_items);
        assert!(!result.has_skeleton);
    }

    // The summary block has `#` comments above its parent and before the key; a reader ending the
    // block there loses every summary.

    /// Verbatim block of a real plan.
    const PLAN_22_01_SHAPE: &str = "\
---
phase: 22
plan: 01
type: execute
wave: 1
depends_on: []

estimate:
  tokens: 95000
  raw_tokens: 95000
  tasks: 3
  confidence: low

must_haves:
  truths:
    - \"something true\"
---

# Plan body
";

    /// Verbatim block, comments included.
    const SUMMARY_19_12_SHAPE: &str = "\
---
phase: 19
plan: 12
status: complete

# Actuals (#2632)
actuals:
  # chars/4 over the realized diff, which is the whole of the one created file
  # (51 383 chars / 4). The plan estimated 80 000 on the same scale.
  tokens: 12846
  tasks: 3
  commits: 3
---

# Summary body
";

    #[test]
    fn test_clean_nested_estimate_block_is_read() {
        assert_eq!(
            frontmatter_token_count(PLAN_22_01_SHAPE, "estimate"),
            Some(95_000),
            "the clean nested block GSD writes into a *-PLAN.md must read"
        );
    }

    #[test]
    fn test_commented_nested_actuals_block_is_read() {
        assert_eq!(
            frontmatter_token_count(SUMMARY_19_12_SHAPE, "actuals"),
            Some(12_846),
            "a column-zero `#` heading above the parent and indented `#` comments \
             inside the block end nothing; a reader that stops at them reads every \
             plan and no summary"
        );
    }

    #[test]
    fn test_raw_tokens_sibling_is_not_the_tokens_key() {
        // `raw_tokens` and `tokens` disagree, so a `contains("tokens")` reader fails.
        let content = "---\nestimate:\n  raw_tokens: 2\n  tokens: 1\n---\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            Some(1),
            "`raw_tokens` is a sibling of `tokens`, not a spelling of it: the key \
             is compared for EQUALITY after the first `:`, never by substring"
        );
    }

    #[test]
    fn test_column_zero_twin_is_a_different_key() {
        let content = "---\nphase: 22\ntokens: 999\n---\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            None,
            "a `tokens:` at column zero is a DIFFERENT key from `estimate.tokens` \
             — WR-05's doctrine inverted"
        );
    }

    #[test]
    fn test_key_under_the_wrong_parent_is_a_different_key() {
        let actuals_only = "---\nactuals:\n  tokens: 5\n---\n";
        let estimate_only = "---\nestimate:\n  tokens: 5\n---\n";
        assert_eq!(frontmatter_token_count(actuals_only, "estimate"), None);
        assert_eq!(frontmatter_token_count(estimate_only, "actuals"), None);
        // Non-vacuity: each still reads under its own parent.
        assert_eq!(frontmatter_token_count(actuals_only, "actuals"), Some(5));
        assert_eq!(frontmatter_token_count(estimate_only, "estimate"), Some(5));
    }

    #[test]
    fn test_two_levels_in_is_a_different_key() {
        let content = "---\nestimate:\n  breakdown:\n    tokens: 7\n---\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            None,
            "only a DIRECT child at the block's own indent level counts; a deeper \
             nesting is a different key one level further in"
        );
    }

    #[test]
    fn test_nested_block_ends_at_the_next_column_zero_key() {
        let content = "---\nestimate:\n  tasks: 3\nmust_haves:\n  tokens: 9\n---\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            None,
            "an unindented key line closes the open block; the next block's \
             children are not this block's"
        );
    }

    #[test]
    fn test_nested_block_ends_at_the_closing_fence() {
        let content = "---\nphase: 22\n---\n\nestimate:\n  tokens: 500\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            None,
            "nothing below the closing `---` is frontmatter, matching \
             test_status_key_below_the_leading_block_is_never_matched"
        );
    }

    #[test]
    fn test_non_frontmatter_file_yields_no_token_count() {
        let content = "# A document\n\nestimate:\n  tokens: 500\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            None,
            "the byte-zero anchor is load-bearing: a document DESCRIBING an \
             estimate does not HAVE one"
        );
    }

    #[test]
    fn test_inline_comment_is_not_part_of_the_value() {
        // The GSD plan template writes exactly this.
        let content = "---\nestimate:\n  tokens: 60000             # calibrated projection\n---\n";
        assert_eq!(
            frontmatter_token_count(content, "estimate"),
            Some(60_000),
            "the value is truncated at the first whitespace-preceded `#`"
        );
    }

    #[test]
    fn test_junk_token_values_are_none_never_a_panic() {
        // No blank-shape characters: `test_support::DEGENERATE` owns them (`spawn_seam_guard`
        // census). The non-ASCII case is a digit that `u64` parsing refuses.
        for value in [
            "soon",
            "",
            "-5",
            "1e5",
            "9_000",
            "\u{0661}\u{0662}",
            "99999999999999999999999999",
        ] {
            let content = format!("---\nestimate:\n  tokens: {value}\n---\n");
            assert_eq!(
                frontmatter_token_count(&content, "estimate"),
                None,
                "a malformed `tokens` value is absent, never an error and never a \
                 guess: value was {value:?}"
            );
        }
    }

    #[test]
    fn test_quoted_token_value_is_read() {
        let content = "---\nestimate:\n  tokens: \"4200\"\n---\n";
        assert_eq!(frontmatter_token_count(content, "estimate"), Some(4_200));
    }

    #[test]
    fn test_nested_value_reads_a_non_numeric_sibling_too() {
        assert_eq!(
            leading_frontmatter_nested_value(PLAN_22_01_SHAPE, "estimate", "confidence"),
            Some("low".to_string())
        );
    }

    #[test]
    fn test_plan_tokens_collected_end_to_end_over_a_phase_directory() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("07-01-slug-PLAN.md"),
            "---\nestimate:\n  tokens: 95000\n---\nbody",
        )
        .unwrap();
        fs::write(
            dir.path().join("07-01-SUMMARY.md"),
            "---\nactuals:\n  tokens: 12846\n---\nbody",
        )
        .unwrap();
        fs::write(
            dir.path().join("07-02-slug-PLAN.md"),
            "---\nestimate:\n  tokens: 40000\n---\nbody",
        )
        .unwrap();
        // No `estimate` and no summary: no row.
        fs::write(
            dir.path().join("07-03-slug-PLAN.md"),
            "---\nphase: 7\n---\n",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());

        assert_eq!(
            result.plan_tokens.len(),
            2,
            "a plan carrying neither number contributes no row (D-INF-02)"
        );
        assert_eq!(result.plan_tokens[0].id, "07-01-slug");
        assert_eq!(result.plan_tokens[0].label(), "07-01");
        assert_eq!(result.plan_tokens[0].estimate, Some(95_000));
        assert_eq!(result.plan_tokens[0].actual, Some(12_846));
        assert_eq!(result.plan_tokens[1].id, "07-02-slug");
        assert_eq!(result.plan_tokens[1].estimate, Some(40_000));
        assert_eq!(result.plan_tokens[1].actual, None);

        assert_eq!(result.plan_count, 3);
        assert_eq!(result.summary_count, 1);
    }

    #[test]
    fn test_summarized_plans_collected_and_sorted_by_pass_2() {
        let dir = tempdir().unwrap();
        let plan = "---\nphase: 13\n---\nbody";
        fs::write(dir.path().join("13-02-PLAN.md"), plan).unwrap();
        fs::write(dir.path().join("13-10-PLAN.md"), plan).unwrap();
        fs::write(dir.path().join("13-01-slug-PLAN.md"), plan).unwrap();
        fs::write(dir.path().join("13-10-SUMMARY.md"), "done").unwrap();
        fs::write(dir.path().join("13-01-SUMMARY.md"), "done").unwrap();
        // A superseded plan's summary pairs with nothing (#2349).
        fs::write(
            dir.path().join("13-03-PLAN.md"),
            "---\nstatus: superseded\n---\n",
        )
        .unwrap();
        fs::write(dir.path().join("13-03-SUMMARY.md"), "done").unwrap();

        let result = infer_disk_status(dir.path());

        // Stores the plan's stem, ordered numerically.
        assert_eq!(
            result.summarized_plans,
            vec!["13-01-slug".to_string(), "13-10".to_string()]
        );
        assert_eq!(result.summary_count, 2, "the field IS the count");
        assert_eq!(result.plan_count, 3, "superseded 13-03 excluded");
        assert_eq!(
            infer_disk_status(dir.path()),
            result,
            "two scans of one directory compare equal"
        );
    }

    #[test]
    fn test_plan_tokens_order_is_numeric_and_the_inference_is_reproducible() {
        let dir = tempdir().unwrap();
        // `07-10` sorts BEFORE `07-2` lexically and AFTER it numerically.
        fs::write(
            dir.path().join("07-10-slug-PLAN.md"),
            "---\nestimate:\n  tokens: 10\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("07-2-slug-PLAN.md"),
            "---\nestimate:\n  tokens: 2\n---\n",
        )
        .unwrap();

        let first = infer_disk_status(dir.path());
        let labels: Vec<String> = first.plan_tokens.iter().map(PlanTokens::label).collect();
        assert_eq!(
            labels,
            vec!["07-02".to_string(), "07-10".to_string()],
            "the order is by numeric plan INDEX; a lexical order would put 07-10 first"
        );

        let second = infer_disk_status(dir.path());
        assert_eq!(
            first, second,
            "two scans of an unchanged directory must produce EQUAL inferences — \
             `plan_ids` is a HashSet, and an unsorted plan_tokens would make every \
             refresh compare unequal and defeat the 260512-eyv change suppression"
        );
    }

    #[test]
    fn test_superseded_plan_contributes_no_token_row() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("05-01-PLAN.md"),
            "---\nestimate:\n  tokens: 111\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("05-02-PLAN.md"),
            "---\nstatus: superseded\nestimate:\n  tokens: 222\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("05-02-SUMMARY.md"),
            "---\nactuals:\n  tokens: 333\n---\n",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_tokens.len(), 1);
        assert_eq!(result.plan_tokens[0].id, "05-01");
        assert_eq!(result.plan_tokens[0].estimate, Some(111));
        assert_eq!(
            result.plan_tokens[0].actual, None,
            "the superseded plan's summary pairs with nothing, so it contributes \
             no actual to anyone"
        );
    }

    #[test]
    fn test_ambiguous_plan_index_abstains_on_the_actual_too() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("07-01-alpha-PLAN.md"),
            "---\nestimate:\n  tokens: 1\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("07-01-beta-PLAN.md"),
            "---\nestimate:\n  tokens: 2\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("07-01-SUMMARY.md"),
            "---\nactuals:\n  tokens: 999\n---\n",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());
        assert_eq!(
            result.summary_count, 0,
            "the existing two-tier pairing abstains on an ambiguous index"
        );
        assert_eq!(result.plan_tokens.len(), 2);
        for row in &result.plan_tokens {
            assert_eq!(
                row.actual, None,
                "the actual is attributed ONLY through that same pairing — a plan \
                 with an unpaired summary shows no actual rather than a neighbour's"
            );
        }
    }

    #[test]
    fn test_standalone_plan_and_summary_pair_and_label_as_plan() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("PLAN.md"),
            "---\nestimate:\n  tokens: 70000\n---\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("SUMMARY.md"),
            "---\nactuals:\n  tokens: 65000\n---\n",
        )
        .unwrap();

        let result = infer_disk_status(dir.path());
        assert_eq!(result.plan_tokens.len(), 1);
        assert_eq!(result.plan_tokens[0].id, "");
        assert_eq!(
            result.plan_tokens[0].label(),
            "PLAN",
            "the standalone case has an empty id and would otherwise render a blank label"
        );
        assert_eq!(result.plan_tokens[0].estimate, Some(70_000));
        assert_eq!(result.plan_tokens[0].actual, Some(65_000));
    }

    #[test]
    fn test_plans_without_the_keys_leave_plan_tokens_empty() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "plan1").unwrap();
        fs::write(dir.path().join("05-01-SUMMARY.md"), "summary1").unwrap();
        let result = infer_disk_status(dir.path());
        assert!(
            result.plan_tokens.is_empty(),
            "a project predating GSD's estimate/actuals keys renders exactly what \
             it rendered before this field existed: absence degrades to silence, \
             never to a column of dashes"
        );
    }

    #[test]
    fn plan_meta_title_comes_from_the_objective_first_sentence() {
        let content = "---\nphase: 25\nplan: 02\nwave: 1\n---\n\n# not a title source\n\n<objective>\nImplement the adapter (D-A04) against 25-01's seam: find the\nrest of it.\n</objective>\n";
        assert_eq!(
            plan_title(content).as_deref(),
            Some("Implement the adapter (D-A04) against 25-01's seam")
        );
        assert_eq!(objective_line(content), Some(9), "1-based line of the tag");

        // Text on the tag's own line, a `. ` boundary, emphasis stripped.
        assert_eq!(
            plan_title("<objective>Build the **Waves pane** first. Then more.\n").as_deref(),
            Some("Build the Waves pane first")
        );
        // A frontmatter title wins, quotes stripped.
        let titled =
            "---\ntitle: \"The real title\"\n---\n<objective>\nOther words.\n</objective>\n";
        assert_eq!(plan_title(titled).as_deref(), Some("The real title"));
        assert_eq!(objective_line(titled), Some(4));
        // No title, no objective: None. An empty objective: None.
        assert_eq!(plan_title("---\nphase: 1\n---\nbody\n"), None);
        assert_eq!(objective_line("---\nphase: 1\n---\nbody\n"), None);
        assert_eq!(plan_title("<objective>\n\n</objective>\n"), None);
        // A tag inside a code fence is not the objective.
        assert_eq!(objective_line("```\n<objective>\n```\n"), None);
        let long = format!("<objective>\n{}\n", "x".repeat(400));
        assert_eq!(
            plan_title(&long).map(|t| t.chars().count()),
            Some(MAX_PLAN_TITLE_CHARS)
        );
    }

    #[test]
    fn plan_meta_lists_every_surviving_plan_sorted_with_its_wave() {
        let dir = tempdir().unwrap();
        let hostile = "Evil \u{1b}[31mred\u{202e} title";
        fs::write(
            dir.path().join("05-10-late-PLAN.md"),
            "---\nwave: 2\n---\n<objective>\nTen comes after two.\n</objective>\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("05-02-early-PLAN.md"),
            format!("---\nwave: 1\n---\n<objective>\n{hostile}\n</objective>\n"),
        )
        .unwrap();
        fs::write(dir.path().join("05-03-nowave-PLAN.md"), "no frontmatter\n").unwrap();
        fs::write(
            dir.path().join("05-04-gone-PLAN.md"),
            "---\nstatus: superseded\nwave: 1\n---\n",
        )
        .unwrap();

        let inf = infer_disk_status(dir.path());
        let ids: Vec<&str> = inf.plans.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["05-02-early", "05-03-nowave", "05-10-late"]);
        let waves: Vec<Option<u32>> = inf.plans.iter().map(|p| p.wave).collect();
        assert_eq!(waves, vec![Some(1), None, Some(2)]);
        let title = inf.plans[0].title.as_ref().expect("a title");
        assert_eq!(title.as_raw_for_logic_only(), hostile, "stored raw");
        let shown = title.shown().to_string();
        assert!(
            !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
            "{shown:?}"
        );
        assert_eq!(inf.plans[0].objective_line, Some(4));
        assert_eq!(inf.plans[1].title, None);
        assert_eq!(inf.plans[1].objective_line, None);
        assert_eq!(
            inf.plans[2]
                .title
                .as_ref()
                .map(|t| t.as_raw_for_logic_only().to_string()),
            Some("Ten comes after two".to_string())
        );
    }

    #[test]
    fn waves_manifest_is_read_in_the_scan() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("05-01-PLAN.md"), "x\n").unwrap();
        assert_eq!(infer_disk_status(dir.path()).waves_manifest, None, "absent");

        fs::write(
            dir.path().join("waves.json"),
            r#"{"waves":[{"id":"w1","plans":[{"id":"05-01","files_modified":["a","b"]}]}]}"#,
        )
        .unwrap();
        assert_eq!(
            infer_disk_status(dir.path()).waves_manifest,
            Some(plan_waves::WavesManifest {
                waves: vec![plan_waves::ManifestWave {
                    label: "w1".to_string(),
                    plans: vec![plan_waves::ManifestPlan {
                        id: "05-01".to_string(),
                        files: 2
                    }],
                }]
            })
        );

        fs::write(dir.path().join("waves.json"), "{ not json").unwrap();
        assert_eq!(
            infer_disk_status(dir.path()).waves_manifest,
            None,
            "unparsable"
        );
        fs::write(dir.path().join("waves.json"), r#"{"waves":[]}"#).unwrap();
        assert_eq!(infer_disk_status(dir.path()).waves_manifest, None, "empty");

        // Over 1 MiB: skipped, even though it would parse.
        let padding = " ".repeat(MAX_WAVES_MANIFEST_BYTES as usize + 1);
        fs::write(
            dir.path().join("waves.json"),
            format!(r#"{{"waves":[{{"id":"w1","plans":[]}}]}}{padding}"#),
        )
        .unwrap();
        assert_eq!(
            infer_disk_status(dir.path()).waves_manifest,
            None,
            "oversized"
        );
    }

    #[test]
    fn phase_dir_matches_milestone_prefixed_reads_the_m_nn_token() {
        // The PRIMARY pass of upstream's matchPhaseDirs (phaseTokenMatches).
        let mp = PhaseIdConvention::MilestonePrefixed;
        for (dir, phase) in [
            ("03-01-alpha", "3-01"),
            ("03-01", "3-01"),
            ("03-alpha", "3"),
            ("07.1-x", "7.1"),
            // Oracle-measured: a >= 3-digit continuation is a slug word, so this is phase 14.
            ("14-2026-foo", "14"),
            ("CK-03-01-alpha", "3-01"),
            ("AB-29-slug", "AB-29"),
        ] {
            assert!(phase_dir_matches(dir, phase, mp), "{dir} ~ {phase}");
        }
        for (dir, phase) in [
            ("03-02-beta", "3"),
            // The bare-integer fallback is a set rule; it lives in select.
            ("3-alpha", "3"),
            ("03-01.1-x", "3-01"),
            ("03-01-alpha", "3-02"),
            ("3-01-alpha", "3-01"),
        ] {
            assert!(!phase_dir_matches(dir, phase, mp), "{dir} !~ {phase}");
        }
    }

    #[test]
    fn milestone_prefixed_dir_token_and_query_match_upstream() {
        // Vectors from gsd-core 1.20.1's `extractPhaseToken` / `normalizePhaseName`.
        for (input, token) in [
            ("03-02-beta", "03-02"),
            ("03-01-alpha", "03-01"),
            ("03-01", "03-01"),
            ("3-01-alpha", "3-01"),
            ("14-2026-photos", "14"),
            ("03-01.1-x", "03-01.1"),
            ("07.1-x", "07.1"),
            ("3-alpha", "3"),
            ("CK-03-01-alpha", "CK-03-01"),
            ("03-01-10x-foo", "03-01"),
            ("03-01-02-foo", "03-01-02"),
            ("03-012-x", "03"),
            ("AB-29-slug", "AB-29"),
            ("003-alpha", "003"),
        ] {
            assert_eq!(upstream_dir_token(input), token, "token of {input}");
        }
        for (input, name) in [
            ("3", "03"),
            ("03", "03"),
            ("3-01", "03-01"),
            ("3-1", "03-01"),
            ("03-01", "03-01"),
            ("7.1", "07.1"),
            ("07.01", "07.01"),
            ("3-01.1", "03-01.1"),
            ("14", "14"),
            ("007", "007"),
        ] {
            assert_eq!(
                upstream_normalize_phase_name(input),
                name,
                "normalize {input}"
            );
        }
        assert_eq!(unpad("007"), "7");
        assert_eq!(unpad("00"), "0");
        assert_eq!(unpad("0"), "0");
        assert_eq!(unpad("12"), "12");
        assert_eq!(strip_project_code_prefix("CK-03-01"), "03-01");
        assert_eq!(strip_project_code_prefix("CK-alpha"), "CK-alpha");
        // A non-ASCII name is handled by captures and splits, never indexing.
        assert_eq!(upstream_dir_token("é-03"), "é-03");
    }

    #[test]
    fn milestone_prefixed_dir_selection_ports_match_phase_dirs() {
        let mp = PhaseIdConvention::MilestonePrefixed;
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let one = |s: &str| DirSelection::One(s.to_string());
        for (dirs, query, want) in [
            (&["03-02-beta"][..], "3", one("03-02-beta")),
            (
                &["03-01-alpha", "03-02-beta"][..],
                "3",
                DirSelection::Ambiguous(2),
            ),
            (&["03-alpha", "03-02-beta"][..], "3", one("03-alpha")),
            (&["3-alpha"][..], "3", one("3-alpha")),
            (&["14-2026-photos"][..], "14", one("14-2026-photos")),
            (&["3-01-alpha"][..], "3-01", DirSelection::Missing),
            (&["CK-03-01-alpha"][..], "3-01", one("CK-03-01-alpha")),
            (&["03-01.1-x"][..], "3-01", DirSelection::Missing),
            (&["07.1-x"][..], "7.1", one("07.1-x")),
            (&["03-01"][..], "3-01", one("03-01")),
            (&["03-01-alpha"][..], "3-02", DirSelection::Missing),
            (
                &["03-alpha", "03-beta"][..],
                "3",
                DirSelection::Ambiguous(2),
            ),
            (&["AB-29-slug"][..], "AB-29", one("AB-29-slug")),
            (&["CK-03-02-beta"][..], "3", one("CK-03-02-beta")),
        ] {
            assert_eq!(
                select_phase_dir(&names(dirs), query, mp),
                want,
                "{dirs:?} ~ {query}"
            );
        }
    }

    #[test]
    fn a_padded_letter_directory_is_its_phase() {
        let legacy = PhaseIdConvention::Legacy;
        for (dir, phase) in [
            ("04A-demo", "4A"),
            ("4a-demo", "4A"),
            ("4A-demo", "04a"),
            ("04A", "4A"),
            ("04A.1-demo", "4A.1"),
        ] {
            assert!(phase_dir_matches(dir, phase, legacy), "{dir} ~ {phase}");
        }
        for dir in ["04B-x", "4AB-x", "04A.1-x", "4-x", "4", "x"] {
            assert!(!phase_dir_matches(dir, "4A", legacy), "{dir}");
        }
    }

    #[test]
    fn a_coded_directory_has_the_status_of_its_phase() {
        let tmp = tempdir().unwrap();
        let planning = tmp.path().join(".planning");
        let write = |rel: &str, text: &str| {
            let path = planning.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("config.json", r#"{"project_code":"XR"}"#);
        write(
            "ROADMAP.md",
            "# Roadmap\n\n### Phase 3: Demo\n\n**Goal**: a\n\n### Phase 4A: Letter\n\n**Goal**: b\n",
        );
        write("STATE.md", "---\nstatus: in_progress\n---\n");
        write("phases/XR-03-demo/03-01-PLAN.md", "# plan\n");
        write("phases/XR-04A-demo/04A-01-PLAN.md", "# plan\n");
        assert_eq!(
            find_phase_dir(&planning, "4A"),
            Some(planning.join("phases/XR-04A-demo"))
        );
        let state = crate::state_reader::parse_project_state(&planning);
        for phase in ["3", "4A"] {
            let disk = state.disk_status_for(phase).expect("a disk status");
            assert_eq!(disk.status, DiskStatus::Planned, "{phase}");
        }
    }

    #[test]
    fn milestone_prefixed_dir_rule_is_off_by_default() {
        let legacy = PhaseIdConvention::Legacy;
        assert!(phase_dir_matches("03-02-beta", "3", legacy));
        assert_eq!(
            legacy_pick(&["03-02-beta"], "3"),
            DirSelection::One("03-02-beta".into())
        );
        assert_eq!(
            legacy_pick(&["03-01-alpha", "03-02-beta"], "3"),
            DirSelection::Ambiguous(2)
        );
    }

    fn legacy_pick(names: &[&str], id: &str) -> DirSelection {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        select_phase_dir(&names, id, PhaseIdConvention::Legacy)
    }

    /// An exact phase token beats a digit-leading slug; two exact ones are refused.
    #[test]
    fn legacy_selection_refuses_two_directories_of_one_number() {
        let one = |name: &str| DirSelection::One(name.to_string());
        for (names, id, want) in [
            (
                &["01-alpha", "01-beta"][..],
                "1",
                DirSelection::Ambiguous(2),
            ),
            (
                &["01-a", "01-b", "CK-01-c"][..],
                "1",
                DirSelection::Ambiguous(3),
            ),
            (&["01-a", "01.1-b"][..], "1", one("01-a")),
            (
                &["01.1-a", "CK-01.1-b"][..],
                "1.1",
                DirSelection::Ambiguous(2),
            ),
            (&["04A-a", "04A-b"][..], "4A", DirSelection::Ambiguous(2)),
            (&["03-alpha", "03-02-beta"][..], "3", one("03-alpha")),
            (&["1-a", "01-b"][..], "1", one("01-b")),
            (
                &["AB-29-a", "AB-29-b"][..],
                "AB-29",
                DirSelection::Ambiguous(2),
            ),
            (&["29-x"][..], "AB-29", DirSelection::Missing),
        ] {
            assert_eq!(legacy_pick(names, id), want, "{names:?} ~ {id}");
            let reversed: Vec<&str> = names.iter().rev().copied().collect();
            assert_eq!(legacy_pick(&reversed, id), want, "{reversed:?} ~ {id}");
        }
    }

    #[test]
    fn a_number_that_two_live_directories_hold_has_no_directory() {
        for pair in [["01-alpha", "01-beta"], ["CK-01-a", "01-b"]] {
            for order in [[pair[0], pair[1]], [pair[1], pair[0]]] {
                let dir = tempdir().unwrap();
                for name in order {
                    let phase = dir.path().join("phases").join(name);
                    fs::create_dir_all(&phase).unwrap();
                    fs::write(phase.join("01-01-PLAN.md"), "plan").unwrap();
                }
                // A live match wins over an archive, also when it is refused.
                fs::create_dir_all(dir.path().join("milestones/v1.0-phases/01-old")).unwrap();
                for id in ["1", "01"] {
                    assert_eq!(find_phase_dir(dir.path(), id), None, "{order:?} {id}");
                    let inf = infer_phase_status(dir.path(), id, PhaseIdConvention::Legacy);
                    assert_eq!(
                        (inf.status, inf.ambiguous_dirs, inf.plan_count),
                        (DiskStatus::NoDirectory, 2, 0),
                        "{order:?} {id}"
                    );
                }
            }
        }
        // One directory: no count.
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("phases/CK-01-a")).unwrap();
        fs::create_dir_all(dir.path().join("milestones/v1.0-phases/01-old")).unwrap();
        let inf = infer_phase_status(dir.path(), "1", PhaseIdConvention::Legacy);
        assert_eq!((inf.status, inf.ambiguous_dirs), (DiskStatus::Empty, 0));
        assert_eq!(
            find_phase_dir(dir.path(), "1"),
            Some(dir.path().join("phases/CK-01-a"))
        );
    }

    #[test]
    fn every_convention_counts_the_directories_it_refuses() {
        let dir = tempdir().unwrap();
        for name in ["03-01-a", "03-01-b"] {
            fs::create_dir_all(dir.path().join("phases").join(name)).unwrap();
        }
        let inf = infer_phase_status(dir.path(), "3-01", PhaseIdConvention::MilestonePrefixed);
        assert_eq!(
            (inf.status, inf.ambiguous_dirs),
            (DiskStatus::NoDirectory, 2)
        );

        let (_td, planning, identity) = bracket_tree(&[
            ("phases/GSD.02-05-a/x.md", ""),
            ("phases/GSD.02-05-b/x.md", ""),
        ]);
        let inf = infer_phase_status_with(&planning, "GSD.02-05", &identity);
        assert_eq!(
            (inf.status, inf.ambiguous_dirs),
            (DiskStatus::NoDirectory, 2)
        );

        for marked in [false, true] {
            let mut files = vec![
                ("phases/CCM-AUTH-login/x.md", ""),
                ("phases/CCM-AUTH-logout/x.md", ""),
            ];
            if marked {
                files.push(("phases/CCM-AUTH-login/.phase-id", "AUTH\n"));
                files.push(("phases/CCM-AUTH-logout/.phase-id", "AUTH\n"));
            }
            let (_td, planning, identity) = custom_tree("### Phase AUTH: A\n", Some("CCM"), &files);
            let inf = infer_phase_status_with(&planning, "AUTH", &identity);
            assert_eq!(
                (inf.status, inf.ambiguous_dirs),
                (DiskStatus::NoDirectory, 2),
                "marked: {marked}"
            );
            assert_eq!(find_phase_dir_with(&planning, "AUTH", &identity), None);
        }
    }

    #[test]
    fn a_phase_is_found_in_a_suffixed_and_in_a_workstream_archive() {
        for archive in [
            "milestones/v1.0-rc1-phases",
            "milestones/ws-api-2026-01-02/phases",
        ] {
            let td = tempdir().unwrap();
            let planning = td.path().join(".planning");
            let own = planning.join(archive).join("01-x");
            fs::create_dir_all(&own).unwrap();
            fs::write(
                planning.join("ROADMAP.md"),
                "# Roadmap\n\n- [x] **Phase 1: X** - done\n- [ ] **Phase 2: Y** - open\n",
            )
            .unwrap();
            assert_eq!(find_phase_dir(&planning, "1"), Some(own), "{archive}");
            let inf = infer_phase_status(&planning, "1", PhaseIdConvention::Legacy);
            assert_eq!(
                (inf.status, inf.ambiguous_dirs),
                (DiskStatus::Complete, 0),
                "{archive}"
            );
        }
    }

    #[test]
    fn a_marker_below_a_workstream_archive_names_its_phase() {
        let archived = "milestones/ws-api-2026-01-02/phases/CCM-AUTH-2-login";
        let (_td, planning, identity) = custom_tree(
            "### Phase AUTH: A\n\n### Phase AUTH-2: B\n",
            Some("CCM"),
            &[(&format!("{archived}/.phase-id"), "AUTH\n")],
        );
        assert_eq!(
            find_phase_dir_with(&planning, "AUTH", &identity),
            Some(planning.join(archived)),
            "without the marker the directory would be AUTH-2's"
        );
        assert_eq!(find_phase_dir_with(&planning, "AUTH-2", &identity), None);
    }

    #[test]
    fn among_several_archives_the_current_milestones_wins_else_none() {
        let build = |milestone: &str, dirs: &[&str]| {
            let td = tempdir().unwrap();
            let planning = td.path().join(".planning");
            for dir in dirs {
                fs::create_dir_all(planning.join("milestones").join(dir)).unwrap();
            }
            fs::write(
                planning.join("ROADMAP.md"),
                "# Roadmap\n\n- [x] **Phase 1: X** - done\n- [ ] **Phase 2: Y** - open\n",
            )
            .unwrap();
            fs::write(
                planning.join("STATE.md"),
                format!("---\nmilestone: {milestone}\nstatus: executing\n---\n"),
            )
            .unwrap();
            (td, planning)
        };
        let dirs = ["v1.0-phases/01-old", "v1.1-phases/01-newer"];
        for order in [dirs, [dirs[1], dirs[0]]] {
            let (_td, planning) = build("v1.0", &order);
            assert_eq!(
                find_phase_dir(&planning, "1"),
                Some(planning.join("milestones/v1.0-phases/01-old")),
                "{order:?}"
            );
            let (_td, planning) = build("v2.0", &order);
            assert_eq!(find_phase_dir(&planning, "1"), None, "{order:?}");
            let inf = infer_phase_status(&planning, "1", PhaseIdConvention::Legacy);
            assert_eq!(
                (inf.status, inf.ambiguous_dirs),
                (DiskStatus::Complete, 2),
                "{order:?}"
            );
        }
        // Two directories in the current milestone's archive settle nothing.
        let (_td, planning) = build(
            "v1.0",
            &["v1.0-phases/01-a", "v1.0-phases/01-b", "v1.1-phases/01-c"],
        );
        let inf = infer_phase_status(&planning, "1", PhaseIdConvention::Legacy);
        assert_eq!((inf.status, inf.ambiguous_dirs), (DiskStatus::Complete, 3));
        assert_eq!(find_phase_dir(&planning, "1"), None);
    }

    #[test]
    fn an_archive_of_a_reused_number_is_no_candidate() {
        let (_td, planning) = renumbered_project();
        fs::create_dir_all(planning.join("milestones/v0.9-phases/01-older")).unwrap();
        let inf = infer_phase_status(&planning, "1", PhaseIdConvention::Legacy);
        assert_eq!(
            (inf.status, inf.ambiguous_dirs),
            (DiskStatus::NoDirectory, 0)
        );
    }

    fn pairing_dir(files: &[&str]) -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        for f in files {
            fs::write(dir.path().join(f), "---\nphase: x\n---\n\n# x\n").unwrap();
        }
        dir
    }

    #[test]
    fn milestone_prefixed_summaries_pair_by_exact_stem_or_canonical_id() {
        let mp = PhaseIdConvention::MilestonePrefixed;
        let slugged = pairing_dir(&["03-01-01-setup-PLAN.md", "03-01-01-SUMMARY.md"]);
        let r = infer_disk_status_with(slugged.path(), mp);
        assert_eq!((r.plan_count, r.summary_count), (1, 0));
        assert_eq!(r.status, DiskStatus::Planned);

        let canonical = pairing_dir(&["03-01-01-setup-PLAN.md", "03-01-SUMMARY.md"]);
        let r = infer_disk_status_with(canonical.path(), mp);
        assert_eq!(r.summary_count, 1);
        assert_eq!(r.status, DiskStatus::Executed);

        let exact = pairing_dir(&["03-01-01-PLAN.md", "03-01-01-SUMMARY.md"]);
        assert_eq!(infer_disk_status_with(exact.path(), mp).summary_count, 1);

        let partial = pairing_dir(&[
            "03-01-01-PLAN.md",
            "03-01-02-PLAN.md",
            "03-01-01-SUMMARY.md",
        ]);
        let r = infer_disk_status_with(partial.path(), mp);
        assert_eq!((r.plan_count, r.summary_count), (2, 1));
        assert_eq!(r.status, DiskStatus::Partial);

        let r = infer_disk_status_with(slugged.path(), PhaseIdConvention::Legacy);
        assert_eq!(r.summary_count, 1);
        assert_eq!(infer_disk_status(slugged.path()).summary_count, 1);
    }

    use super::super::phase_identity::PhaseNaming;

    /// A custom project's planning dir with `files` under `.planning/`, and its snapshot context.
    fn custom_tree(
        roadmap: &str,
        code: Option<&str>,
        files: &[(&str, &str)],
    ) -> (tempfile::TempDir, std::path::PathBuf, IdentityContext) {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("phases")).unwrap();
        for (rel, body) in files {
            let path = planning.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let config = IdentityConfig {
            convention: PhaseIdConvention::Legacy,
            naming: PhaseNaming::Custom,
            project_code: code.map(str::to_string),
        };
        let identity = IdentityContext::build(config, Some(roadmap), &planning, "");
        (td, planning, identity)
    }

    fn dir_name(found: Option<std::path::PathBuf>) -> Option<String> {
        found.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
    }

    #[test]
    fn a_marker_disambiguates_adjacent_custom_ids_and_a_sibling_stays_without_a_directory() {
        let roadmap = "### Phase AUTH: A\n\n### Phase AUTH-2: B\n";
        let plan = (
            "phases/CCM-AUTH-2-login/AUTH-01-PLAN.md",
            "---\nphase: x\n---\n",
        );
        // No marker: the longest declared prefix, `AUTH-2`, owns the directory.
        let (_td, planning, identity) = custom_tree(roadmap, Some("CCM"), &[plan]);
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "AUTH-2", &identity)).as_deref(),
            Some("CCM-AUTH-2-login")
        );
        assert_eq!(find_phase_dir_with(&planning, "AUTH", &identity), None);
        assert_eq!(
            infer_phase_status_with(&planning, "AUTH", &identity).status,
            DiskStatus::NoDirectory
        );
        // With a marker `AUTH`: the directory is AUTH's, AUTH-2 has none.
        let (_td, planning, identity) = custom_tree(
            roadmap,
            Some("CCM"),
            &[plan, ("phases/CCM-AUTH-2-login/.phase-id", "AUTH\n")],
        );
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "AUTH", &identity)).as_deref(),
            Some("CCM-AUTH-2-login")
        );
        assert_eq!(find_phase_dir_with(&planning, "AUTH-2", &identity), None);
        assert_eq!(
            infer_phase_status_with(&planning, "AUTH", &identity).status,
            DiskStatus::Planned
        );
        assert_eq!(
            infer_phase_status_with(&planning, "AUTH-2", &identity).status,
            DiskStatus::NoDirectory,
            "AUTH and AUTH-2 stay two phases with two disk statuses"
        );
    }

    #[test]
    fn a_marker_in_an_oddly_named_directory_claims_nothing_and_blocks_the_legacy_fallback() {
        let roadmap = "### Phase AUTH: A\n\n### Phase 2: Two\n";
        let (_td, planning, identity) = custom_tree(
            roadmap,
            Some("CCM"),
            &[
                ("phases/weird-dir-name/.phase-id", "AUTH\n"),
                ("phases/02-marked/.phase-id", "OTHER\n"),
                ("phases/02-marked/02-01-PLAN.md", ""),
            ],
        );
        assert_eq!(find_phase_dir_with(&planning, "AUTH", &identity), None);
        assert_eq!(
            find_phase_dir_with(&planning, "2", &identity),
            None,
            "a directory carrying a marker never reaches the numeric fallback"
        );
        // Unmarked, the numeric fallback finds it.
        let (_td, planning, identity) = custom_tree(
            roadmap,
            Some("CCM"),
            &[("phases/02-plain/02-01-PLAN.md", "")],
        );
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "2", &identity)).as_deref(),
            Some("02-plain")
        );
    }

    #[test]
    fn a_plain_number_does_not_take_a_custom_phases_directory() {
        let roadmap = "### Phase AUTH-2: A\n\n### Phase 2: Two\n";
        let (_td, planning, identity) = custom_tree(
            roadmap,
            None,
            &[("phases/AUTH-2-login/AUTH-2-01-PLAN.md", "")],
        );
        assert_eq!(find_phase_dir_with(&planning, "2", &identity), None);
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "AUTH-2", &identity)).as_deref(),
            Some("AUTH-2-login")
        );
        // A project code in front of the number is no phase of its own.
        let (_td, planning, identity) = custom_tree(
            roadmap,
            Some("CCM"),
            &[("phases/CCM-02-setup/02-01-PLAN.md", "")],
        );
        for id in ["2", "02"] {
            assert_eq!(
                dir_name(find_phase_dir_with(&planning, id, &identity)).as_deref(),
                Some("CCM-02-setup"),
                "{id}"
            );
        }
    }

    #[test]
    fn a_directory_without_a_code_prefix_belongs_to_the_heading_that_prefixes_it() {
        let (_td, planning, identity) = custom_tree(
            "### Phase AUTH: A\n",
            None,
            &[("phases/AUTH-login/AUTH-01-PLAN.md", "")],
        );
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "auth", &identity)).as_deref(),
            Some("AUTH-login")
        );
    }

    #[test]
    fn an_archived_custom_phase_is_complete() {
        let (_td, planning, identity) = custom_tree(
            "### Phase AUTH: A\n",
            Some("CCM"),
            &[("milestones/v1.0-phases/CCM-AUTH-login/AUTH-01-PLAN.md", "")],
        );
        assert_eq!(
            infer_phase_status_with(&planning, "AUTH", &identity).status,
            DiskStatus::Complete
        );
        assert!(find_phase_dir_with(&planning, "AUTH", &identity).is_some());
    }

    #[test]
    fn custom_plans_and_summaries_pair_by_the_owners_stem_and_the_normalized_one() {
        let plan = "---\nphase: x\n---\n";
        let summary = "---\nphase: x\nstatus: complete\n---\n";
        // `AUTH-01-login-PLAN.md` beside `AUTH-01-SUMMARY.md`.
        let (_td, planning, identity) = custom_tree(
            "### Phase AUTH: A\n",
            Some("CCM"),
            &[
                ("phases/CCM-AUTH-login/AUTH-01-login-PLAN.md", plan),
                ("phases/CCM-AUTH-login/AUTH-01-SUMMARY.md", summary),
            ],
        );
        let r = infer_phase_status_with(&planning, "AUTH", &identity);
        assert_eq!((r.plan_count, r.summary_count), (1, 1));
        assert_eq!(r.status, DiskStatus::Executed);
        // `SETUP-2` pairs under both stems it writes.
        let (_td, planning, identity) = custom_tree(
            "### Phase SETUP-2: S\n",
            Some("CCM"),
            &[
                ("phases/CCM-SETUP-2-two/SETUP-2-01-PLAN.md", plan),
                ("phases/CCM-SETUP-2-two/SETUP-2-01-SUMMARY.md", summary),
                ("phases/CCM-SETUP-2-two/02-01-PLAN.md", plan),
                ("phases/CCM-SETUP-2-two/02-01-SUMMARY.md", summary),
            ],
        );
        let r = infer_phase_status_with(&planning, "SETUP-2", &identity);
        assert_eq!((r.plan_count, r.summary_count), (2, 2));
        assert_eq!(r.status, DiskStatus::Executed);
        // A slugged custom plan and an unrelated summary stay unpaired.
        let (_td, planning, identity) = custom_tree(
            "### Phase AUTH: A\n",
            Some("CCM"),
            &[
                ("phases/CCM-AUTH-login/AUTH-01-login-PLAN.md", plan),
                ("phases/CCM-AUTH-login/AUTH-02-SUMMARY.md", summary),
            ],
        );
        let r = infer_phase_status_with(&planning, "AUTH", &identity);
        assert_eq!((r.plan_count, r.summary_count), (1, 0));
        assert_eq!(r.status, DiskStatus::Planned);
    }

    #[test]
    fn plan_pair_key_reads_the_owners_stems_only() {
        assert_eq!(plan_pair_key("AUTH-01-login", "AUTH"), Some(1));
        assert_eq!(plan_pair_key("AUTH-12", "AUTH"), Some(12));
        assert_eq!(plan_pair_key("02-03-x", "SETUP-2"), Some(3));
        assert_eq!(plan_pair_key("SETUP-2-04", "SETUP-2"), Some(4));
        assert_eq!(plan_pair_key("AUTH-login", "AUTH"), None);
        assert_eq!(plan_pair_key("AUTHX-01", "AUTH"), None);
        assert_eq!(plan_pair_key("OTHER-01", "AUTH"), None);
        assert_eq!(plan_pair_key("AUTH", "AUTH"), None);
    }

    #[test]
    fn a_custom_directory_keeps_upstreams_include_everything_fail_safe() {
        // `upstream_is_phase_artifact` has no custom branch: a custom directory's CONTEXT is its
        // own.
        let (_td, planning, identity) = custom_tree(
            "### Phase SETUP-2: S\n",
            Some("CCM"),
            &[("phases/CCM-SETUP-2-two/SETUP-2-CONTEXT.md", "# Context\n")],
        );
        assert_eq!(
            infer_phase_status_with(&planning, "SETUP-2", &identity).status,
            DiskStatus::Discussed
        );
        assert!(upstream_is_phase_artifact(
            "SETUP-2-CONTEXT.md",
            "CCM-SETUP-2-two"
        ));
    }

    #[test]
    fn outside_custom_naming_the_context_is_the_convention_only_scan() {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("phases/05-x")).unwrap();
        let identity = IdentityContext::default();
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "5", &identity)).as_deref(),
            Some("05-x")
        );
        assert_eq!(
            infer_phase_status_with(&planning, "5", &identity),
            infer_phase_status(&planning, "5", PhaseIdConvention::Legacy)
        );
    }

    const BRACKET: PhaseIdConvention = PhaseIdConvention::Bracket;

    /// A bracket planning dir (`GSD`, milestone `v2.0`, so `GSD.02` is active) with `files` under
    /// `.planning/`.
    fn bracket_tree(
        files: &[(&str, &str)],
    ) -> (tempfile::TempDir, std::path::PathBuf, IdentityContext) {
        let td = tempdir().unwrap();
        let planning = td.path().join(".planning");
        fs::create_dir_all(planning.join("phases")).unwrap();
        for (rel, body) in files {
            let path = planning.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let config = IdentityConfig {
            convention: BRACKET,
            naming: PhaseNaming::Sequential,
            project_code: Some("GSD".to_string()),
        };
        let identity = IdentityContext::build(config, None, &planning, "v2.0");
        (td, planning, identity)
    }

    fn report(status: &str) -> String {
        format!("---\nstatus: {status}\n---\n\n# Report\n")
    }

    #[test]
    fn the_bracket_branch_of_is_phase_artifact_scopes_on_the_qualified_key() {
        let dir = "GSD.02-05-real-work";
        for own in [
            "05-VERIFICATION.md",
            "5-VERIFICATION.md",
            "05.1-CONTEXT.md",
            "GSD.02-05-VERIFICATION.md",
            "gsd.02-5-VERIFICATION.md",
            "GSD.02-05.1-UAT.md",
            "VERIFICATION.md",
            "05-01-PLAN.md",
        ] {
            assert!(upstream_is_phase_artifact_with(own, dir, BRACKET), "{own}");
        }
        for foreign in [
            "03-VERIFICATION.md",
            "GSD.01-05-VERIFICATION.md",
            "GSD.02-06-VERIFICATION.md",
            "02-01-VERIFICATION.md",
        ] {
            assert!(
                !upstream_is_phase_artifact_with(foreign, dir, BRACKET),
                "{foreign}"
            );
        }
        // A sub-phase directory owns its own dotted files, not its parent's.
        assert!(upstream_is_phase_artifact_with(
            "05.03-VERIFICATION.md",
            "GSD.02-05.03-sub",
            BRACKET
        ));
        assert!(!upstream_is_phase_artifact_with(
            "05-VERIFICATION.md",
            "GSD.02-05.03-sub",
            BRACKET
        ));
    }

    #[test]
    fn the_bracket_convention_changes_nothing_for_a_directory_that_is_not_a_bracket_one() {
        for (file, dir) in [
            ("03-VERIFICATION.md", "05-real-work"),
            ("05-VERIFICATION.md", "05-real-work"),
            ("VERIFICATION.md", "XR-03-x"),
            ("02-VERIFICATION.md", "P0.3-2-slug"),
            ("03-VERIFICATION.md", "GSD.2-05-malformed"),
        ] {
            let legacy = upstream_is_phase_artifact(file, dir);
            assert_eq!(
                upstream_is_phase_artifact_with(file, dir, PhaseIdConvention::Legacy),
                legacy
            );
            assert_eq!(
                upstream_is_phase_artifact_with(file, dir, BRACKET),
                legacy,
                "{file} in {dir}"
            );
        }
        // Without the convention a bracket directory keeps the include-everything fail-safe.
        assert!(upstream_is_phase_artifact(
            "03-VERIFICATION.md",
            "GSD.02-05-real-work"
        ));
    }

    #[test]
    fn a_bracket_directory_picks_its_own_report_and_ignores_a_foreign_one() {
        let (_td, planning, identity) = bracket_tree(&[
            ("phases/GSD.02-05-real-work/05-01-PLAN.md", "---\n---\n"),
            ("phases/GSD.02-05-real-work/05-01-SUMMARY.md", "---\n---\n"),
            (
                "phases/GSD.02-05-real-work/05-VERIFICATION.md",
                &report("gaps_found"),
            ),
            (
                "phases/GSD.02-05-real-work/03-VERIFICATION.md",
                &report("passed"),
            ),
        ]);
        let r = infer_phase_status_with(&planning, "05", &identity);
        assert_eq!(r.status, DiskStatus::Executed);
        assert!(r.has_verification);
        assert_eq!(r.verification_status, VerificationStatus::GapsFound);

        // Only another phase's passed report: the phase has none of its own.
        let (_td, planning, identity) = bracket_tree(&[
            ("phases/GSD.02-05-real-work/05-01-PLAN.md", "---\n---\n"),
            ("phases/GSD.02-05-real-work/05-01-SUMMARY.md", "---\n---\n"),
            (
                "phases/GSD.02-05-real-work/03-VERIFICATION.md",
                &report("passed"),
            ),
        ]);
        let r = infer_phase_status_with(&planning, "GSD.02-05", &identity);
        assert_eq!(r.status, DiskStatus::Executed);
        assert!(!r.has_verification);
        assert_eq!(r.verification_status, VerificationStatus::Missing);

        // The qualified artifact of the phase itself is its own.
        let (_td, planning, identity) = bracket_tree(&[
            ("phases/GSD.02-05-real-work/05-01-PLAN.md", "---\n---\n"),
            ("phases/GSD.02-05-real-work/05-01-SUMMARY.md", "---\n---\n"),
            (
                "phases/GSD.02-05-real-work/GSD.02-05-VERIFICATION.md",
                &report("passed"),
            ),
            (
                "phases/GSD.02-05-real-work/GSD.01-05-VERIFICATION.md",
                &report("gaps_found"),
            ),
        ]);
        let r = infer_phase_status_with(&planning, "05", &identity);
        assert_eq!(r.verification_status, VerificationStatus::Passed);
        assert_eq!(r.status, DiskStatus::Complete);
    }

    #[test]
    fn a_foreign_context_still_makes_a_bracket_phase_discussed() {
        // CONTEXT stays convention-less, as in gsd-core's router, so a foreign `03-CONTEXT.md`
        // counts.
        let (_td, planning, identity) =
            bracket_tree(&[("phases/GSD.02-05-real-work/03-CONTEXT.md", "# C\n")]);
        let r = infer_phase_status_with(&planning, "05", &identity);
        assert!(r.has_context);
        assert_eq!(r.status, DiskStatus::Discussed);
    }

    #[test]
    fn bracket_plans_and_summaries_pair_by_unqualified_and_qualified_stem() {
        let plan = "---\n---\n";
        let counts = |query: &str, dir: &str, files: &[&str]| {
            let owned: Vec<(String, &str)> = files
                .iter()
                .map(|f| (format!("phases/{dir}/{f}"), plan))
                .collect();
            let borrowed: Vec<(&str, &str)> = owned.iter().map(|(p, b)| (p.as_str(), *b)).collect();
            let (_td, planning, identity) = bracket_tree(&borrowed);
            let r = infer_phase_status_with(&planning, query, &identity);
            (r.plan_count, r.summary_count)
        };
        let dir = "GSD.02-05-real-work";
        let phase = "GSD.02-05";
        assert_eq!(
            counts(phase, dir, &["05-01-PLAN.md", "05-01-SUMMARY.md"]),
            (1, 1)
        );
        assert_eq!(
            counts(
                phase,
                dir,
                &["GSD.02-05-01-PLAN.md", "GSD.02-05-01-SUMMARY.md"]
            ),
            (1, 1)
        );
        // Mixed spellings of one plan index pair.
        assert_eq!(
            counts(
                phase,
                dir,
                &["05-01-login-PLAN.md", "GSD.02-05-01-SUMMARY.md"]
            ),
            (1, 1)
        );
        // A summary qualified for another milestone or phase pairs with nothing.
        assert_eq!(
            counts(phase, dir, &["05-01-PLAN.md", "GSD.01-05-01-SUMMARY.md"]),
            (1, 0)
        );
        assert_eq!(
            counts(phase, dir, &["05-01-PLAN.md", "GSD.02-06-01-SUMMARY.md"]),
            (1, 0)
        );
        // A sub-phase directory counts its own dotted plans, qualified or not.
        assert_eq!(
            counts(
                "GSD.02-05.03",
                "GSD.02-05.03-sub",
                &["05.03-01-PLAN.md", "GSD.02-05.03-01-SUMMARY.md"]
            ),
            (1, 1)
        );
    }

    #[test]
    fn a_bracket_query_selects_the_directory_of_its_own_milestone() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (_td, _planning, identity) = bracket_tree(&[]);
        let one = |s: &str| DirSelection::One(s.to_string());
        let dirs = names(&[
            "GSD.01-05-old",
            "GSD.02-05-real-work",
            "GSD.02-05.03-sub",
            "GSD.2-05-malformed",
            "GSD.02-12A-letter",
        ]);
        for (query, want) in [
            ("05", one("GSD.02-05-real-work")),
            ("5", one("GSD.02-05-real-work")),
            ("GSD.02-05", one("GSD.02-05-real-work")),
            ("gsd.02-5", one("GSD.02-05-real-work")),
            ("GSD.01-05", one("GSD.01-05-old")),
            ("05.03", one("GSD.02-05.03-sub")),
            ("GSD.02-05.03", one("GSD.02-05.03-sub")),
            // No directory of its own, and no borrowing across milestones.
            ("07", DirSelection::Missing),
            ("GSD.01-07", DirSelection::Missing),
            ("GSD.03-05", DirSelection::Missing),
            ("12", DirSelection::Missing),
            // The display form names nothing.
            ("[GSD.02] 05", DirSelection::Missing),
        ] {
            assert_eq!(select_bracket_dir(&dirs, query, &identity), want, "{query}");
        }
        // Two directories of one phase refuse, as `searchPhaseInDir` does.
        let two = names(&["GSD.02-05-a", "GSD.02-05-b"]);
        assert_eq!(
            select_bracket_dir(&two, "05", &identity),
            DirSelection::Ambiguous(2)
        );
    }

    #[test]
    fn a_bracket_project_in_the_migration_window_still_finds_a_numbered_directory() {
        let (_td, _planning, identity) = bracket_tree(&[]);
        let dirs: Vec<String> = ["05-legacy", "GSD.01-05-old", "GSD.01-07-old"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let one = |s: &str| DirSelection::One(s.to_string());
        // A bare token, and the active milestone's own key, reach the legacy
        // directory; another milestone's key (or bare token) never does.
        for query in ["05", "GSD.02-05"] {
            assert_eq!(
                select_bracket_dir(&dirs, query, &identity),
                one("05-legacy")
            );
        }
        assert_eq!(
            select_bracket_dir(&dirs, "GSD.01-05", &identity),
            one("GSD.01-05-old")
        );
        assert_eq!(
            select_bracket_dir(&dirs, "GSD.01-06", &identity),
            DirSelection::Missing
        );
        assert_eq!(
            select_bracket_dir(&dirs, "07", &identity),
            DirSelection::Missing,
            "07 is GSD.02-07, not GSD.01-07"
        );
    }

    #[test]
    fn an_archived_bracket_phase_is_complete_and_never_borrowed_by_a_bare_token() {
        let (_td, planning, identity) = bracket_tree(&[(
            "milestones/v1.0-phases/GSD.01-05-old/05-01-PLAN.md",
            "---\n---\n",
        )]);
        assert_eq!(
            infer_phase_status_with(&planning, "GSD.01-05", &identity).status,
            DiskStatus::Complete
        );
        assert_eq!(
            infer_phase_status_with(&planning, "05", &identity).status,
            DiskStatus::NoDirectory
        );
        assert_eq!(
            dir_name(find_phase_dir_with(&planning, "GSD.01-05", &identity)).as_deref(),
            Some("GSD.01-05-old")
        );
    }

    #[test]
    fn a_context_draft_counts_only_as_the_phases_own_unfinished_discussion() {
        for (files, draft, context, status) in [
            (&["01-CONTEXT-DRAFT.md"][..], true, false, DiskStatus::Empty),
            (&["CONTEXT-DRAFT.md"][..], true, false, DiskStatus::Empty),
            (
                &["01-CONTEXT-DRAFT.md", "01-RESEARCH.md"][..],
                true,
                false,
                DiskStatus::Researched,
            ),
            (
                &["01-CONTEXT-DRAFT.md", "01-01-PLAN.md"][..],
                true,
                false,
                DiskStatus::Planned,
            ),
            (
                &["01-CONTEXT-DRAFT.md", "01-CONTEXT.md"][..],
                false,
                true,
                DiskStatus::Discussed,
            ),
            // Phase 2's draft and phase 2's context say nothing about phase 1.
            (
                &["02-CONTEXT-DRAFT.md"][..],
                false,
                false,
                DiskStatus::Empty,
            ),
            (
                &["01-CONTEXT-DRAFT.md", "02-CONTEXT.md"][..],
                true,
                false,
                DiskStatus::Empty,
            ),
            (&["01-DRAFT.md"][..], false, false, DiskStatus::Empty),
        ] {
            let dir = tempdir().unwrap();
            let phase = dir.path().join("01-x");
            fs::create_dir(&phase).unwrap();
            for file in files {
                fs::write(phase.join(file), "# x\n").unwrap();
            }
            let inf = infer_disk_status(&phase);
            assert_eq!(
                (inf.has_context_draft, inf.has_context, inf.status),
                (draft, context, status),
                "{files:?}"
            );
        }
    }

    #[test]
    fn a_plan_is_blocked_until_a_summary_completes_it() {
        let dir = tempdir().unwrap();
        for stem in ["16-01-setup", "16-02", "16-03", "16-04", "16-10"] {
            write_plan(dir.path(), stem, "[]");
        }
        write_summary(dir.path(), "16-10", "blocked");
        write_summary(dir.path(), "16-02", "blocked");
        // Paired by its index with the slugged plan, and by the exact stem below.
        write_summary(dir.path(), "16-01", "blocked");
        write_summary(dir.path(), "16-01-setup", "complete");
        write_summary(dir.path(), "16-03", "complete");
        // Pairs with no plan.
        write_summary(dir.path(), "16-09", "blocked");

        let inf = infer_disk_status(dir.path());

        assert_eq!(inf.blocked_plans, ["16-02", "16-10"]);
        assert_eq!(inf.summarized_plans, ["16-01-setup", "16-03"]);
        assert_eq!((inf.plan_count, inf.summary_count), (5, 2));
        assert_eq!(inf.status, DiskStatus::Partial);
        assert!(inf.halted_plans.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_summary_is_a_summary_and_not_a_blocked_one() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        std::os::unix::fs::symlink("gone.md", dir.path().join("16-01-SUMMARY.md")).unwrap();
        let inf = infer_disk_status(dir.path());
        assert_eq!(inf.summarized_plans, ["16-01"]);
        assert!(inf.blocked_plans.is_empty());
    }

    #[test]
    fn plan_depends_on_reads_every_frontmatter_spelling() {
        let flow = |v: &str| plan_depends_on(&format!("---\ndepends_on: {v}\n---\nbody"));
        assert_eq!(flow("[]"), Vec::<String>::new());
        assert_eq!(flow("[\"16-01\", \"16-02\"]"), ["16-01", "16-02"]);
        assert_eq!(flow("[16-01, 03]"), ["16-01", "03"]);
        assert_eq!(flow("16-01"), ["16-01"]);
        assert_eq!(flow("'16-01' # note"), ["16-01"]);
        assert_eq!(flow(""), Vec::<String>::new());
        let block = "---\nphase: 16\ndepends_on:\n  - 16-03\n  - \"16-04\" # c\n\n  # note\n  -   03\nwave: 2\n---\n";
        assert_eq!(plan_depends_on(block), ["16-03", "16-04", "03"]);
        // The block stops at the next column-zero key.
        let stops = "---\ndepends_on:\n  - 16-03\nfiles_modified:\n  - src/a.rs\n---\n";
        assert_eq!(plan_depends_on(stops), ["16-03"]);
        // Items at column zero, with a blank and a comment line between them.
        let unindented = "---\ndepends_on:\n- 16-03\n\n# note\n- \"16-04\" # c\n---\n- 16-05\n";
        assert_eq!(plan_depends_on(unindented), ["16-03", "16-04"]);
        let unindented_stops = "---\ndepends_on:\n- 16-03\nfiles_modified:\n- src/a.rs\n---\n";
        assert_eq!(plan_depends_on(unindented_stops), ["16-03"]);
        // A comment on the key's line opens the list like an empty value.
        for item in ["  - 16-03", "- 16-03"] {
            let commented = format!("---\ndepends_on: # x\n{item}\nwave: 2\n---\n");
            assert_eq!(plan_depends_on(&commented), ["16-03"], "{item:?}");
        }
    }

    #[test]
    fn plan_depends_on_ignores_an_indented_late_or_unfenced_key() {
        assert!(plan_depends_on("---\nnested:\n  depends_on: [16-01]\n---\n").is_empty());
        assert!(plan_depends_on("---\nphase: 1\n---\ndepends_on: [16-01]\n").is_empty());
        assert!(plan_depends_on("depends_on: [16-01]\n").is_empty());
    }

    #[test]
    fn plan_depends_on_caps_the_token_count() {
        let many = (0..1000).map(|n| format!("p{n}")).collect::<Vec<_>>();
        let flow = format!("---\ndepends_on: [{}]\n---\n", many.join(", "));
        assert_eq!(plan_depends_on(&flow).len(), MAX_DEPENDS_ON_TOKENS);
        let block = format!(
            "---\ndepends_on:\n{}---\n",
            many.iter()
                .map(|m| format!("  - {m}\n"))
                .collect::<String>()
        );
        assert_eq!(plan_depends_on(&block).len(), MAX_DEPENDS_ON_TOKENS);
    }

    #[test]
    fn halted_status_reads_every_spelling_gsd_core_reads() {
        let with = |v: &str| format!("---\nstatus: {v}\n---\nbody");
        for halted in [
            "halted",
            "Halted",
            "\"halted\"",
            "'HALTED'",
            "halted # designed stop",
            "  halted   ",
        ] {
            assert!(summary_is_halted(&with(halted)), "{halted:?}");
            assert!(!summary_is_blocked(&with(halted)), "{halted:?}");
        }
        for not in ["halted#nospace", "halt", "complete", "", "haltedx"] {
            assert!(!summary_is_halted(&with(not)), "{not:?}");
        }
        assert!(summary_is_blocked(&with("Blocked # why")));
        assert!(!summary_is_blocked(&with("blocked#x")));
        // A nested or late key is somebody else's.
        assert!(!summary_is_halted("---\nx:\n  status: halted\n---\n"));
        assert!(!summary_is_halted("---\n---\nstatus: halted\n"));
    }

    #[test]
    fn halted_reads_the_status_at_the_end_of_a_long_frontmatter() {
        // Comment lines and nested lists come before `status`.
        let mut summary = String::from("---\nphase: 16\nplan: 02\n# a comment\nrequires:\n");
        for n in 0..100 {
            summary.push_str(&format!("  - item {n}\n"));
        }
        summary.push_str("key-files:\n  created:\n    - a.rs\nstatus: halted\n---\n# Body\n");
        assert!(summary_is_halted(&summary));
    }

    fn write_plan(dir: &Path, stem: &str, depends_on: &str) {
        fs::write(
            dir.join(format!("{stem}-PLAN.md")),
            format!("---\nphase: 16\ndepends_on: {depends_on}\n---\n<objective>x</objective>\n"),
        )
        .unwrap();
    }

    fn write_summary(dir: &Path, stem: &str, status: &str) {
        fs::write(
            dir.join(format!("{stem}-SUMMARY.md")),
            format!("---\nphase: 16\nstatus: {status}\n---\nbody\n"),
        )
        .unwrap();
    }

    fn blocked_of<'a>(inf: &'a DiskInference, id: &str) -> Option<&'a [String]> {
        inf.blocked_by
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.blocked_by.as_slice())
    }

    #[test]
    fn halted_plan_stays_summarized_and_propagates_to_dependents() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        write_plan(dir.path(), "16-02-halting", "[\"16-01\"]");
        write_plan(dir.path(), "16-03", "[\"16-02\"]");
        write_plan(dir.path(), "16-04", "[\"03\"]");
        write_summary(dir.path(), "16-01", "complete");
        write_summary(dir.path(), "16-02", "halted");

        let inf = infer_disk_status(dir.path());

        assert_eq!(inf.summary_count, 2, "a halted plan stays summarized");
        assert_eq!(inf.status, DiskStatus::Partial);
        assert_eq!(inf.halted_plans, ["16-02-halting"]);
        assert_eq!(
            inf.summarized_plans,
            ["16-01", "16-02-halting"],
            "halted is a subset of summarized"
        );
        assert_eq!(
            blocked_of(&inf, "16-03"),
            Some(&["16-02-halting".to_string()][..])
        );
        assert_eq!(
            blocked_of(&inf, "16-04"),
            Some(&["16-02-halting".to_string()][..])
        );
        assert_eq!(blocked_of(&inf, "16-01"), None);
        assert_eq!(blocked_of(&inf, "16-02-halting"), None);
    }

    #[test]
    fn a_halted_dependency_in_an_unindented_list_blocks_its_plan() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "01-01", "[]");
        fs::write(
            dir.path().join("01-02-PLAN.md"),
            "---\nphase: 1\ndepends_on:\n- 01-01\n---\n",
        )
        .unwrap();
        write_summary(dir.path(), "01-01", "halted");
        let inf = infer_disk_status(dir.path());
        assert_eq!(blocked_of(&inf, "01-02"), Some(&["01-01".to_string()][..]));
    }

    #[test]
    fn blocked_by_lists_every_halted_ancestor_and_a_halted_upstream() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        write_plan(dir.path(), "16-02", "[]");
        write_plan(dir.path(), "16-03", "[16-01, 16-02]");
        write_plan(dir.path(), "16-04", "[16-03]");
        write_plan(dir.path(), "16-05", "[16-01]");
        write_summary(dir.path(), "16-01", "halted");
        write_summary(dir.path(), "16-02", "halted");
        write_summary(dir.path(), "16-05", "halted");

        let inf = infer_disk_status(dir.path());

        assert_eq!(inf.halted_plans, ["16-01", "16-02", "16-05"]);
        assert_eq!(
            blocked_of(&inf, "16-03"),
            Some(&["16-01".to_string(), "16-02".to_string()][..])
        );
        assert_eq!(
            blocked_of(&inf, "16-04"),
            Some(&["16-01".to_string(), "16-02".to_string()][..]),
            "transitive: the halted ancestors, not the intermediate plan"
        );
        assert_eq!(
            blocked_of(&inf, "16-05"),
            Some(&["16-01".to_string()][..]),
            "a halted plan downstream of another halted plan lists it"
        );
    }

    #[test]
    fn blocked_by_fails_closed_on_a_cycle_and_a_self_dependency() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[16-02]");
        write_plan(dir.path(), "16-02", "[16-01]");
        write_plan(dir.path(), "16-03", "[16-03]");
        write_plan(dir.path(), "16-04", "[]");
        let inf = infer_disk_status(dir.path());
        assert_eq!(blocked_of(&inf, "16-01"), Some(&["16-02".to_string()][..]));
        assert_eq!(blocked_of(&inf, "16-02"), Some(&["16-01".to_string()][..]));
        assert_eq!(blocked_of(&inf, "16-03"), Some(&["16-03".to_string()][..]));
        assert_eq!(blocked_of(&inf, "16-04"), None);
        assert!(inf.halted_plans.is_empty());
    }

    #[test]
    fn blocked_by_resolves_tokens_in_three_tiers_and_ignores_the_rest() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01-Setup", "[]");
        write_plan(dir.path(), "16-02", "[16-01-setup]"); // tier 1, case-folded stem
        write_plan(dir.path(), "16-03", "[16-1]"); // tier 2, numeric index
        write_plan(dir.path(), "16-04", "[\"01\"]"); // tier 3, short form
        write_plan(dir.path(), "16-05", "[\"1\"]"); // `1` is no short form
        write_plan(dir.path(), "16-06", "[15-01, typo]"); // cross-phase, typo
        write_summary(dir.path(), "16-01", "halted");

        let inf = infer_disk_status(dir.path());

        let want = Some(&["16-01-Setup".to_string()][..]);
        assert_eq!(blocked_of(&inf, "16-02"), want);
        assert_eq!(blocked_of(&inf, "16-03"), want);
        assert_eq!(blocked_of(&inf, "16-04"), want);
        assert_eq!(blocked_of(&inf, "16-05"), None);
        assert_eq!(blocked_of(&inf, "16-06"), None);
    }

    #[test]
    fn a_blocked_summary_is_no_completion_record() {
        let dir = tempdir().unwrap();
        let actuals = |status: &str, tokens: u64| {
            format!("---\nstatus: {status}\nactuals:\n  tokens: {tokens}\n---\n")
        };
        write_plan(dir.path(), "16-01", "[]");
        write_plan(dir.path(), "16-02", "[]");
        fs::write(dir.path().join("16-01-SUMMARY.md"), actuals("complete", 10)).unwrap();
        fs::write(dir.path().join("16-02-SUMMARY.md"), actuals("blocked", 99)).unwrap();

        let inf = infer_disk_status(dir.path());

        assert_eq!(inf.summary_count, 1);
        assert_eq!(inf.summarized_plans, ["16-01"]);
        assert!(
            inf.halted_plans.is_empty(),
            "a blocked summary is not halted"
        );
        let tokens: Vec<_> = inf
            .plan_tokens
            .iter()
            .map(|t| (&t.id[..], t.actual))
            .collect();
        assert_eq!(
            tokens,
            [("16-01", Some(10))],
            "no actual for the blocked plan"
        );
    }

    #[test]
    fn halted_the_last_paired_summary_in_byte_order_wins() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        // `16-01-SUMMARY.md` sorts before `16-01-zz-SUMMARY.md` (`S` < `z`).
        write_summary(dir.path(), "16-01", "halted");
        write_summary(dir.path(), "16-01-zz", "complete");
        let inf = infer_disk_status(dir.path());
        // Both pair with 16-01 through the index; the later name wins.
        assert!(inf.halted_plans.is_empty());
        assert_eq!(inf.summary_count, 1);
    }

    #[test]
    fn halted_an_unreadable_summary_still_counts_and_is_not_halted() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        fs::write(
            dir.path().join("16-01-SUMMARY.md"),
            "x".repeat(READ_TEXT_CAP as usize + 1),
        )
        .unwrap();
        let inf = infer_disk_status(dir.path());
        assert_eq!(inf.summary_count, 1);
        assert!(inf.halted_plans.is_empty());
    }

    #[test]
    fn halted_is_stable_across_two_scans() {
        let dir = tempdir().unwrap();
        write_plan(dir.path(), "16-01", "[]");
        write_plan(dir.path(), "16-02", "[16-01]");
        write_plan(dir.path(), "16-03", "[16-01]");
        write_summary(dir.path(), "16-01", "halted");
        assert_eq!(infer_disk_status(dir.path()), infer_disk_status(dir.path()));
    }

    #[test]
    fn an_inserted_phase_plan_pairs_with_its_three_segment_summary() {
        // gsd-core #5583: `15.2.1-01-SUMMARY.md` pairs with
        // `15.2.1-01-hotfix-PLAN.md` in a `15.2.1-hotfix` directory.
        let root = tempdir().unwrap();
        let dir = root.path().join("15.2.1-hotfix");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("15.2.1-01-hotfix-PLAN.md"),
            "---\nphase: 15.2.1\n---\n",
        )
        .unwrap();
        fs::write(
            dir.join("15.2.1-01-SUMMARY.md"),
            "---\nstatus: complete\n---\n",
        )
        .unwrap();
        let inf = infer_disk_status(&dir);
        assert_eq!(inf.plan_count, 1);
        assert_eq!(inf.summary_count, 1);
        assert_eq!(inf.summarized_plans, ["15.2.1-01-hotfix"]);
    }

    #[test]
    fn halt_propagation_port_matches_upstream_on_a_chain() {
        let node = |id: &str, deps: &[&str], halted: bool| HaltNode {
            id: id.to_string(),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
            halted,
        };
        let nodes = [
            node("01", &[], false),
            node("02", &["01"], true),
            node("03", &["02"], false),
            node("04", &["03"], false),
        ];
        let blocked = halt_propagation(&nodes);
        assert_eq!(blocked.get("03"), Some(&vec!["02".to_string()]));
        assert_eq!(blocked.get("04"), Some(&vec!["02".to_string()]));
        assert_eq!(blocked.get("01"), None);
        assert_eq!(blocked.get("02"), None);
    }
}
