use super::fence;
use serde_yml::{Mapping, Value};

/// Read field by field from a mapping, not derived: with a derived struct one value of an
/// unexpected shape (a quoted `gsd_state_version` against a number) loses every field, and
/// `#[serde(default)]` covers only an absent one.
#[derive(Debug, Default, Clone)]
pub struct StateFrontmatter {
    /// GSD's schema-version marker. `None` when absent or unreadable; never a reason to reject the
    /// document.
    pub gsd_state_version: Option<StateVersion>,
    pub milestone: String,
    pub milestone_name: String,
    pub status: String,
    pub stopped_at: String,
    pub last_updated: String,
    pub last_activity: Option<String>,
    /// When `/gsd-pause-work` recorded a pause (`paused_at`). Read only for emptiness (gsd-core
    /// #6431).
    pub paused_at: Option<String>,
    /// Current phase number; a YAML string or number.
    pub current_phase: Option<String>,
    pub current_phase_name: Option<String>,
    /// Current plan identifier; a YAML string or number (`"0.3"`, `14`).
    pub current_plan: Option<String>,
    pub progress: ProgressInfo,
}

/// The `gsd_state_version` this reader was written against; neither floor nor ceiling, a newer
/// STATE.md still reads.
pub const SUPPORTED_STATE_VERSION: (u64, u64) = (1, 0);

/// GSD's `gsd_state_version`: the raw text is kept, equality is numeric (`"1.0"`, `1.0` and `1.0.0`
/// are one version), and an unrecognised version is not an error.
#[derive(Debug, Clone)]
pub struct StateVersion {
    raw: String,
    parts: Vec<u64>,
}

impl StateVersion {
    /// Infallible: a value without numbers sorts below every numbered one and keeps its text.
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        let parts = trimmed
            .split('.')
            .map(|seg| {
                let digits: String = seg.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().unwrap_or(0)
            })
            .collect();
        Self {
            raw: trimmed.to_string(),
            parts,
        }
    }

    /// Verbatim when quoted, YAML-normalised when bare (`1.0` arrives as `1`). For diagnostics, not
    /// decisions.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The leading numeric component, or 0 when the value carries none.
    pub fn major(&self) -> u64 {
        self.parts.first().copied().unwrap_or(0)
    }

    /// Advisory only: lets a caller say the file came from a newer GSD, never decline to read it.
    pub fn is_newer_than_supported(&self) -> bool {
        let (major, minor) = SUPPORTED_STATE_VERSION;
        *self > Self::from_parts(major, minor)
    }

    fn from_parts(major: u64, minor: u64) -> Self {
        Self {
            raw: format!("{}.{}", major, minor),
            parts: vec![major, minor],
        }
    }
}

impl PartialEq for StateVersion {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for StateVersion {}

impl PartialOrd for StateVersion {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for StateVersion {
    /// Component-wise, shorter forms zero-extended, so `1.0` == `1.0.0` and
    /// `1.10` > `1.9`.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let len = self.parts.len().max(other.parts.len());
        for i in 0..len {
            let a = self.parts.get(i).copied().unwrap_or(0);
            let b = other.parts.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        }
        std::cmp::Ordering::Equal
    }
}

impl std::fmt::Display for StateVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.raw)
    }
}

/// Any YAML scalar as text, since GSD quotes fields inconsistently; a sequence, mapping or null is
/// `None`, so only that field degrades.
fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// For identifiers that look like numbers: YAML reads a bare `15.10` as `15.1`, another phase, so a
/// number is taken as `block` writes it ([`written_number`]).
fn identifier_field(map: &Mapping, block: &str, key: &str) -> Option<String> {
    match field(map, key)? {
        Value::Number(number) => Some(
            written_number(block, key, number).map_or_else(|| number.to_string(), str::to_string),
        ),
        other => scalar_string(other),
    }
}

/// The spelling of the top-level `key`'s number on the last `key:` line at column zero (YAML keeps
/// the last duplicate). `None` unless digits and dots of the same value.
fn written_number<'a>(block: &'a str, key: &str, number: &serde_yml::Number) -> Option<&'a str> {
    let value = block
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?;
    let mut tokens = value.split_whitespace();
    let token = tokens.next()?;
    let alone = tokens.next().is_none_or(|next| next.starts_with('#'));
    let plain = token.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    (alone && plain && token.parse() == Ok(number.as_f64())).then_some(token)
}

/// A count written as integer, integral float (`4.0`) or numeric string; negative, fractional or
/// non-numeric is `None`, not a wrong count.
fn scalar_u32(value: &Value) -> Option<u32> {
    let text = scalar_string(value)?;
    let text = text.trim();
    if let Ok(n) = text.parse::<u32>() {
        return Some(n);
    }
    let f = text.parse::<f64>().ok()?;
    if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= f64::from(u32::MAX) {
        Some(f as u32)
    } else {
        None
    }
}

/// A null value counts as absent: GSD writes `field:` with no value for "not set".
fn field<'a>(map: &'a Mapping, key: &str) -> Option<&'a Value> {
    match map.get(key) {
        Some(Value::Null) | None => None,
        Some(v) => Some(v),
    }
}

fn string_field(map: &Mapping, key: &str) -> String {
    field(map, key).and_then(scalar_string).unwrap_or_default()
}

fn opt_string_field(map: &Mapping, key: &str) -> Option<String> {
    field(map, key).and_then(scalar_string)
}

/// As upstream `isYamlNullScalar` (`frontmatter.cts`, gsd-core #7010).
fn is_yaml_null_scalar(value: &str) -> bool {
    matches!(value.trim(), "null" | "Null" | "NULL" | "~")
}

/// `current_phase` as gsd-core's `stateFieldValue` reads it (#7010): a quoted YAML null spelling or
/// an empty value means no phase. Upstream scopes the rule to this field only.
fn current_phase_field(map: &Mapping, block: &str) -> Option<String> {
    let raw = identifier_field(map, block, "current_phase")?;
    let value = raw.trim();
    (!value.is_empty() && !is_yaml_null_scalar(value)).then(|| value.to_string())
}

/// True when the milestone is complete or the project is between milestones. Case-insensitive.
pub fn is_milestone_terminal(status: &str) -> bool {
    let s = status.to_lowercase();
    s.contains("milestone complete") || s.contains("awaiting next milestone")
}

/// True when every phase is done but the milestone is not yet terminated (audit and completion
/// pending). Case-insensitive.
pub fn is_all_phases_complete(status: &str) -> bool {
    status.to_lowercase().contains("all phases complete")
}

/// Exact match (trimmed, any case), not substring: prose such as "recovered from error" must not
/// park a project.
pub fn is_error_status(status: &str) -> bool {
    let s = status.trim().to_ascii_lowercase();
    s == "error" || s == "failed"
}

/// The phases in the first column of STATE.md's `## Deferred Verification` table. A missing or
/// malformed table gives an empty list, never an error.
pub fn deferred_verification_phases(content: &str) -> Vec<String> {
    let mut phases: Vec<String> = Vec::new();
    let mut in_section = false;

    for line in content.lines() {
        let trimmed = line.trim();

        // Any heading opens or closes the section, so a later table is never read as this one's.
        if trimmed.starts_with('#') {
            in_section = trimmed
                .trim_start_matches('#')
                .trim()
                .eq_ignore_ascii_case("Deferred Verification");
            continue;
        }
        if !in_section || !trimmed.starts_with('|') {
            continue;
        }

        let cells: Vec<String> = trimmed
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect();

        if cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':'))
        {
            continue;
        }

        let Some(first) = cells.first() else { continue };
        let phase = first.trim().trim_matches('*').trim();
        // By name, not position, so a table without a header still contributes its rows.
        if phase.eq_ignore_ascii_case("Phase") || phase.is_empty() {
            continue;
        }
        phases.push(phase.to_string());
    }

    phases
}

/// Per-field tolerance: an unreadable count is 0 and leaves the others.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ProgressInfo {
    pub total_phases: u32,
    pub completed_phases: u32,
    pub total_plans: u32,
    pub completed_plans: u32,
    pub percent: u32,
}

impl ProgressInfo {
    fn from_mapping(map: &Mapping) -> Self {
        let count = |key: &str| field(map, key).and_then(scalar_u32).unwrap_or(0);
        Self {
            total_phases: count("total_phases"),
            completed_phases: count("completed_phases"),
            total_plans: count("total_plans"),
            completed_plans: count("completed_plans"),
            percent: count("percent"),
        }
    }
}

/// The frontmatter block and whether it closes. Unlike gsd-core it also opens behind blank lines or
/// blanks after `---`: otherwise a pause recorded there would not hold. The block is a slice of
/// `content`, which [`yaml_fault_position`] relies on.
fn state_block(content: &str) -> Option<(&str, bool)> {
    let text = content.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    let opening = text.split_inclusive('\n').next()?;
    let line = opening.strip_suffix('\n')?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    if !line.strip_prefix("---").is_some_and(fence::only_blanks) {
        return None;
    }
    let block = fence::scan(text, opening.len());
    Some((&text[block.body], block.closed))
}

/// The frontmatter without the line ending before the closing `---`; `None` when no block opens or
/// it never closes.
pub fn extract_frontmatter(content: &str) -> Option<&str> {
    state_block(content).and_then(|(block, closed)| closed.then_some(block))
}

/// `Absent` and `Unreadable` stay separate so a broken STATE.md is never shown as a project without
/// one.
#[derive(Debug, Clone)]
pub enum FrontmatterOutcome {
    /// Individual fields may have degraded to their defaults.
    Parsed(Box<StateFrontmatter>),
    /// No frontmatter block at all: the file does not open with a `---` line.
    Absent,
    /// Read only after [`repair_frontmatter_block`] rewrote lines in memory (the file is
    /// unchanged). A variant, not a flag, so every match site must handle a repaired file.
    Recovered {
        frontmatter: Box<StateFrontmatter>,
        /// How many lines the repair rewrote. Always ≥ 1 — a repair that
        /// changed nothing yields `Parsed`.
        repaired_lines: u32,
    },
    /// A frontmatter block is present but could not be read as a YAML mapping.
    Unreadable {
        fault: FrontmatterFault,
        /// File-relative; `None` for faults this crate classified itself and parser errors without
        /// a location.
        position: Option<FrontmatterFaultPosition>,
    },
}

/// 1-based line and column in the file. Numbers only: the parser's message quotes third-party text
/// and must not reach a rendered string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontmatterFaultPosition {
    pub line: u32,
    pub column: u32,
}

/// A fixed classification, not the parser's message, which quotes third-party text; the full
/// message only goes to the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontmatterFault {
    Unterminated,
    NotAMapping,
    InvalidYaml,
    /// The file itself could not be read: no permission, not a regular file, over the
    /// read cap or not UTF-8.
    FileNotReadable,
}

impl FrontmatterFault {
    /// Never third-party text.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Unterminated => "frontmatter block is never closed by a `---` line",
            Self::NotAMapping => "frontmatter is not a YAML mapping",
            Self::InvalidYaml => "frontmatter is not valid YAML",
            Self::FileNotReadable => "the file could not be read",
        }
    }
}

impl std::fmt::Display for FrontmatterFault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.describe())
    }
}

/// Body-relative to file-relative. `None` for line 0, a line past the block's end or an overflow:
/// never a wrong number.
fn file_relative_position(
    first_body_file_line: u64,
    body_lines: u64,
    body_line: u64,
    column: u64,
) -> Option<FrontmatterFaultPosition> {
    if body_line == 0 {
        return None;
    }
    let file_line = body_line
        .checked_add(first_body_file_line)?
        .checked_sub(1)?;
    let last_file_line = body_lines
        .checked_add(first_body_file_line)?
        .checked_sub(1)?;
    if file_line > last_file_line {
        return None;
    }
    Some(FrontmatterFaultPosition {
        line: u32::try_from(file_line).ok()?,
        column: u32::try_from(column).ok()?,
    })
}

/// `body` is a slice into `content`, so the start-pointer distance is the prefix before it (a
/// length difference would also count the document after the block). A fault reported one line past
/// the block belongs to its last line.
fn yaml_fault_position(
    content: &str,
    body: &str,
    error: &serde_yml::Error,
) -> Option<FrontmatterFaultPosition> {
    let location = error.location()?;
    let prefix_len = (body.as_ptr() as usize).checked_sub(content.as_ptr() as usize)?;
    let prefix = content.get(..prefix_len)?;
    let first_body_file_line = u64::try_from(prefix.chars().filter(|&c| c == '\n').count())
        .ok()?
        .checked_add(1)?;
    let last_line = body.rsplit('\n').next().unwrap_or(body);
    let body_lines = u64::try_from(body.split('\n').count()).ok()?;
    let mut line = u64::try_from(location.line()).ok()?;
    let mut column = u64::try_from(location.column()).ok()?;
    if line == body_lines.checked_add(1)? {
        line = body_lines;
        column = u64::try_from(last_line.chars().count())
            .ok()?
            .checked_add(1)?;
    }
    file_relative_position(first_body_file_line, body_lines, line, column)
}

/// One quote-in-place pass over unparsable frontmatter: only a top-level plain scalar with a
/// colon-space or trailing colon is rewritten. `None` when nothing changed, so a valid file is
/// never altered. Char-wise: the value is third-party text.
pub(crate) fn repair_frontmatter_block(yaml: &str) -> Option<(String, u32)> {
    let mut repaired_lines = 0u32;
    let mut out = String::with_capacity(yaml.len() + 16);
    for (index, raw_line) in yaml.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        // `\r` is part of the line ending: stripped for the decision, restored on output.
        let (line, carriage_return) = match raw_line.strip_suffix('\r') {
            Some(stripped) => (stripped, true),
            None => (raw_line, false),
        };
        match repair_line(line) {
            Some(fixed) => {
                repaired_lines += 1;
                out.push_str(&fixed);
            }
            None => out.push_str(line),
        }
        if carriage_return {
            out.push('\r');
        }
    }
    (repaired_lines > 0).then_some((out, repaired_lines))
}

fn repair_line(line: &str) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let first = *chars.first()?;
    if first.is_whitespace() || first == '#' || first == '-' {
        return None;
    }
    let split_at = chars
        .iter()
        .position(|&c| c == ':')
        .filter(|&i| chars.get(i + 1).is_none_or(|&c| c == ' '))?;
    let key: String = chars[..split_at].iter().collect();
    // Not respelled here: the identity alphabet has exactly one spelling, held by
    // `text::exactly_one_executable_spelling_of_the_identity_alphabet_exists_under_src`.
    if key.is_empty() || !key.chars().all(crate::text::is_identity_char) {
        return None;
    }
    let value: String = chars[split_at + 1..].iter().collect();
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let opener = value.chars().next()?;
    if matches!(
        opener,
        '"' | '\'' | '|' | '>' | '[' | '{' | '&' | '*' | '!' | '#'
    ) {
        return None;
    }
    // Already a legal plain scalar: rewriting it would change a line that is not at fault.
    if !value.contains(": ") && !value.ends_with(':') {
        return None;
    }
    Some(format!("{key}: {}", yaml_double_quoted(value)))
}

/// Char-wise: byte indexing panics on multi-byte values.
fn yaml_double_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The one construction site for clean and repaired reads. The block as written is right for both:
/// a repaired line is a string, never a number.
fn frontmatter_from_mapping(map: &Mapping, block: &str) -> StateFrontmatter {
    let progress = match field(map, "progress") {
        Some(Value::Mapping(m)) => ProgressInfo::from_mapping(m),
        _ => ProgressInfo::default(),
    };
    StateFrontmatter {
        gsd_state_version: opt_string_field(map, "gsd_state_version")
            .as_deref()
            .map(StateVersion::parse),
        milestone: identifier_field(map, block, "milestone").unwrap_or_default(),
        milestone_name: string_field(map, "milestone_name"),
        status: string_field(map, "status"),
        stopped_at: string_field(map, "stopped_at"),
        last_updated: string_field(map, "last_updated"),
        last_activity: opt_string_field(map, "last_activity"),
        paused_at: opt_string_field(map, "paused_at"),
        current_phase: current_phase_field(map, block),
        current_phase_name: opt_string_field(map, "current_phase_name"),
        current_plan: identifier_field(map, block, "current_plan"),
        progress,
    }
}

/// Only an unterminated block or non-mapping YAML makes it unreadable; anything else degrades the
/// single field.
pub fn read_frontmatter(content: &str) -> FrontmatterOutcome {
    let Some((yaml, closed)) = state_block(content) else {
        return FrontmatterOutcome::Absent;
    };
    if !closed {
        let fault = FrontmatterFault::Unterminated;
        tracing::warn!("Unreadable STATE.md frontmatter: {}", fault);
        // No parser ran, so there is nothing to locate.
        return FrontmatterOutcome::Unreadable {
            fault,
            position: None,
        };
    }

    // One repair attempt, never a loop: each further rewrite widens what is silently changed in a
    // document not understood.
    let (value, repaired_lines) = match fence::parse(yaml) {
        Ok(parsed) => parsed,
        Err(e) => {
            // The parser's message quotes the document, so it goes only to the log.
            tracing::warn!("Unreadable STATE.md frontmatter: {}", e);
            return FrontmatterOutcome::Unreadable {
                fault: FrontmatterFault::InvalidYaml,
                position: yaml_fault_position(content, yaml, &e),
            };
        }
    };

    let map = match value {
        // `---\n---` is an empty block, not a broken one.
        Value::Null => Mapping::new(),
        Value::Mapping(m) => m,
        _ => {
            let fault = FrontmatterFault::NotAMapping;
            tracing::warn!("Unreadable STATE.md frontmatter: {}", fault);
            // This crate's own classification: no fault position.
            return FrontmatterOutcome::Unreadable {
                fault,
                position: None,
            };
        }
    };

    let frontmatter = Box::new(frontmatter_from_mapping(&map, yaml));
    if repaired_lines > 0 {
        FrontmatterOutcome::Recovered {
            frontmatter,
            repaired_lines,
        }
    } else {
        FrontmatterOutcome::Parsed(frontmatter)
    }
}

/// `None` only without a readable frontmatter block; [`read_frontmatter`] tells absent from broken.
pub fn parse_state_md(content: &str) -> Option<StateFrontmatter> {
    match read_frontmatter(content) {
        FrontmatterOutcome::Parsed(fm) => Some(*fm),
        // Repaired files read too; only `read_frontmatter` tells them apart.
        FrontmatterOutcome::Recovered { frontmatter, .. } => Some(*frontmatter),
        FrontmatterOutcome::Absent | FrontmatterOutcome::Unreadable { .. } => None,
    }
}

/// The `milestone:` of the STATE.md in `planning_dir`, or `None` when the file or its
/// frontmatter cannot be read. Empty when the frontmatter names none.
pub(super) fn declared_milestone(planning_dir: &std::path::Path) -> Option<String> {
    let content = super::disk_status::read_document(planning_dir.join("STATE.md")).ok()?;
    parse_state_md(&content).map(|frontmatter| frontmatter.milestone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_frontmatter_basic() {
        let content = "---\nstatus: planning\n---\n# Body";
        let fm = extract_frontmatter(content).unwrap();
        assert!(fm.contains("status: planning"));
    }

    #[test]
    fn test_extract_frontmatter_with_hr_in_body() {
        let content = "---\nstatus: planning\n---\n# Body\n\n---\n\nMore content";
        let fm = extract_frontmatter(content).unwrap();
        assert!(fm.contains("status: planning"));
        assert!(!fm.contains("More content"));
    }

    #[test]
    fn test_extract_frontmatter_empty() {
        assert!(extract_frontmatter("").is_none());
    }

    #[test]
    fn test_extract_frontmatter_no_delimiters() {
        assert!(extract_frontmatter("# Just markdown").is_none());
    }

    /// The shape GSD writes: `gsd_state_version` quoted, `current_phase` bare.
    const REAL_GSD_STATE_MD: &str = "---\ngsd_state_version: \"1.0\"\nmilestone: v2.0\nmilestone_name: Autonomous Orchestration\ncurrent_phase: 19\ncurrent_phase_name: GITSAFE — Git & Blast-Radius Envelope\nstatus: verifying\nstopped_at: Completed 19-33-PLAN.md\nlast_updated: \"2026-09-10T02:35:05.863Z\"\nlast_activity: 2026-09-08\nstate_head: ae76ce98b0b6ecd90cb48efa68cb624b8d4e3c57\nprogress:\n  total_phases: 10\n  completed_phases: 6\n  total_plans: 112\n  completed_plans: 112\n  percent: 60\n---\n\n# Project State\n";

    #[test]
    fn the_quoted_version_gsd_actually_writes_does_not_discard_the_frontmatter() {
        let fm = parse_state_md(REAL_GSD_STATE_MD).expect("real GSD frontmatter must parse");
        assert_eq!(fm.gsd_state_version.as_ref().unwrap().raw(), "1.0");
        assert_eq!(fm.status, "verifying");
        assert_eq!(fm.current_phase.as_deref(), Some("19"));
        assert_eq!(
            fm.current_phase_name.as_deref(),
            Some("GITSAFE — Git & Blast-Radius Envelope")
        );
        assert_eq!(fm.milestone, "v2.0");
        assert_eq!(fm.milestone_name, "Autonomous Orchestration");
        assert_eq!(fm.progress.total_phases, 10);
        assert_eq!(fm.progress.completed_phases, 6);
    }

    #[test]
    fn a_paused_at_frontmatter_key_is_read() {
        let paused =
            parse_state_md("---\nstatus: executing\npaused_at: 2026-11-20\n---\n").unwrap();
        assert_eq!(paused.paused_at.as_deref(), Some("2026-11-20"));
        let plain = parse_state_md(REAL_GSD_STATE_MD).unwrap();
        assert_eq!(plain.paused_at, None);
    }

    #[test]
    fn test_parse_state_md_real_content() {
        let content = "---\ngsd_state_version: 1.0\nmilestone: v1.0\nmilestone_name: milestone\nstatus: planning\nstopped_at: Phase 1 context gathered\nlast_updated: \"2026-03-25T04:22:49.224Z\"\nprogress:\n  total_phases: 4\n  completed_phases: 0\n  total_plans: 0\n  completed_plans: 0\n  percent: 0\n---\n# Project State\n\n---\n\nSome body content";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.status, "planning");
        assert_eq!(fm.progress.total_phases, 4);
        assert_eq!(fm.progress.completed_phases, 0);
        assert_eq!(fm.milestone, "v1.0");
        assert_eq!(
            fm.gsd_state_version,
            Some(StateVersion::parse("1.0")),
            "the bare form is the same version as the quoted one"
        );
    }

    #[test]
    fn quoted_and_unquoted_versions_are_the_same_version() {
        let quoted = parse_state_md("---\ngsd_state_version: \"1.0\"\nstatus: a\n---\n").unwrap();
        let bare = parse_state_md("---\ngsd_state_version: 1.0\nstatus: a\n---\n").unwrap();
        assert_eq!(quoted.gsd_state_version, bare.gsd_state_version);
    }

    #[test]
    fn a_version_from_a_newer_gsd_is_read_not_refused() {
        let fm = parse_state_md(
            "---\ngsd_state_version: \"2.4\"\nstatus: executing\ncurrent_phase: 7\n---\n",
        )
        .expect("an unrecognised version must not abort the parse");
        let v = fm.gsd_state_version.as_ref().unwrap();
        assert_eq!(v.raw(), "2.4");
        assert!(v.is_newer_than_supported());
        assert_eq!(fm.status, "executing");
        assert_eq!(fm.current_phase.as_deref(), Some("7"));
    }

    #[test]
    fn a_missing_version_is_not_a_failure() {
        let fm = parse_state_md("---\nstatus: executing\ncurrent_phase: 3\n---\n").unwrap();
        assert!(fm.gsd_state_version.is_none());
        assert_eq!(fm.current_phase.as_deref(), Some("3"));
    }

    #[test]
    fn a_garbage_version_leaves_every_other_field_intact() {
        let fm = parse_state_md(
            "---\ngsd_state_version: [1, 0]\nstatus: executing\ncurrent_phase: 5\nmilestone: v3.0\n---\n",
        )
        .expect("a garbage version must degrade itself, not the document");
        assert!(fm.gsd_state_version.is_none());
        assert_eq!(fm.status, "executing");
        assert_eq!(fm.current_phase.as_deref(), Some("5"));
        assert_eq!(fm.milestone, "v3.0");
    }

    #[test]
    fn a_garbage_value_in_one_field_does_not_take_the_others_with_it() {
        // Every field in an impossible shape: each degrades alone.
        let content = "---\ngsd_state_version: \"1.0\"\nstatus: executing\nmilestone:\n  nested: mapping\ncurrent_phase_name: [a, list]\ncurrent_phase: 12\nstopped_at: 42\nprogress:\n  total_phases: 8\n  completed_phases: not-a-number\n  percent: 12.5\n---\n";
        let fm = parse_state_md(content).expect("one bad field must not discard the rest");
        assert_eq!(fm.status, "executing");
        assert_eq!(fm.current_phase.as_deref(), Some("12"));
        assert_eq!(fm.progress.total_phases, 8);
        assert_eq!(fm.milestone, "");
        assert_eq!(fm.current_phase_name, None);
        assert_eq!(fm.progress.completed_phases, 0);
        assert_eq!(fm.stopped_at, "42");
        assert_eq!(fm.progress.percent, 0); // 12.5 is not a whole percent
    }

    #[test]
    fn counts_written_as_quoted_strings_or_whole_floats_still_count() {
        let fm = parse_state_md(
            "---\nprogress:\n  total_phases: \"8\"\n  completed_phases: 3.0\n  total_plans: 31\n---\n",
        )
        .unwrap();
        assert_eq!(fm.progress.total_phases, 8);
        assert_eq!(fm.progress.completed_phases, 3);
        assert_eq!(fm.progress.total_plans, 31);
    }

    #[test]
    fn an_absent_frontmatter_and_a_broken_one_are_distinguishable() {
        assert!(matches!(
            read_frontmatter("# Just a heading\n"),
            FrontmatterOutcome::Absent
        ));
        assert!(matches!(read_frontmatter(""), FrontmatterOutcome::Absent));
        assert!(matches!(
            read_frontmatter("---\nstatus: executing\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        assert!(matches!(
            read_frontmatter("---\n- one\n- two\n---\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        assert!(matches!(
            read_frontmatter("---\nstatus: [unclosed\n---\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        assert!(matches!(
            read_frontmatter(REAL_GSD_STATE_MD),
            FrontmatterOutcome::Parsed(_)
        ));
    }

    #[test]
    fn an_empty_frontmatter_block_is_empty_not_broken() {
        assert!(matches!(
            read_frontmatter("---\n---\n# Body"),
            FrontmatterOutcome::Parsed(_)
        ));
    }

    fn parsed(content: &str) -> StateFrontmatter {
        match read_frontmatter(content) {
            FrontmatterOutcome::Parsed(fm) => *fm,
            other => panic!("expected Parsed for {content:?}, got {other:?}"),
        }
    }

    #[test]
    fn an_empty_last_key_leaves_the_other_values_readable() {
        let fm = parsed("---\nstatus: executing\nmilestone:\n---\n");
        assert_eq!(
            (fm.status.as_str(), fm.milestone.as_str()),
            ("executing", "")
        );
        let fm = parsed(
            "---\r\nstatus: executing\r\nprogress:\r\n  total_phases: 4\r\n  percent:\r\n---\r\n",
        );
        assert_eq!((fm.progress.total_phases, fm.progress.percent), (4, 0));
    }

    #[test]
    fn a_byte_order_mark_and_leading_blank_lines_are_accepted() {
        for lead in ["\u{feff}", "\n\n", "\u{feff}\n\n"] {
            let fm = parsed(&format!("{lead}---\nstatus: executing\n---\n"));
            assert_eq!(fm.status, "executing", "{lead:?}");
        }
        assert_eq!(
            fault_position("\u{feff}---\nstatus: [unclosed\n---\n"),
            fault_position("---\nstatus: [unclosed\n---\n")
        );
        assert_eq!(
            fault_position("\u{feff}\n\n---\nstatus: [unclosed\n---\n").map(|p| p.line),
            Some(4)
        );
    }

    #[test]
    fn blanks_behind_the_opening_line_are_accepted() {
        let read = |content: &str| format!("{:?}", read_frontmatter(content));
        for (lead, blanks, end) in [("", " ", "\n"), ("", "\t", "\r\n"), ("\n\n", " ", "\n")] {
            for lines in [
                &["milestone: v2.0", "status: executing", "---", "# Body", ""][..],
                &["milestone: v2.0", "status: [unclosed", "---", "# Body", ""],
            ] {
                let rest = lines.join(end);
                assert_eq!(
                    read(&format!("{lead}---{blanks}{end}{rest}")),
                    read(&format!("{lead}---{end}{rest}")),
                    "{lead:?} {blanks:?} {end:?}"
                );
            }
            assert_eq!(
                parsed(&format!(
                    "{lead}---{blanks}{end}status: executing{end}---{end}"
                ))
                .status,
                "executing"
            );
        }
    }

    #[test]
    fn only_dashes_and_blanks_open_a_block_and_an_open_one_is_unreadable() {
        for first in ["--- text", "---foo", "----", "--- "] {
            for lead in ["", "\n"] {
                let outcome = read_frontmatter(&format!("{lead}{first}\nstatus: executing\n"));
                let unterminated = matches!(
                    outcome,
                    FrontmatterOutcome::Unreadable {
                        fault: FrontmatterFault::Unterminated,
                        position: None
                    }
                );
                assert_eq!(unterminated, first == "--- ", "{first:?}: {outcome:?}");
                assert!(
                    unterminated || matches!(outcome, FrontmatterOutcome::Absent),
                    "{first:?}: {outcome:?}"
                );
            }
        }
    }

    #[test]
    fn bare_numbers_of_a_phase_a_plan_and_a_milestone_keep_their_spelling() {
        for (value, expected) in [
            ("15.10", "15.10"),
            ("15.10 # the tenth", "15.10"),
            ("05", "05"),
            ("1.0", "1.0"),
            ("\"15.10\"", "15.10"),
            ("14", "14"),
        ] {
            for end in ["\n", "\r\n"] {
                let content = [
                    "---",
                    &format!("current_phase: {value}"),
                    &format!("current_plan: {value}"),
                    &format!("milestone: {value}"),
                    "status: a",
                    "---",
                    "",
                ]
                .join(end);
                let fm = parsed(&content);
                assert_eq!(fm.current_phase.as_deref(), Some(expected), "{content:?}");
                assert_eq!(fm.current_plan.as_deref(), Some(expected), "{content:?}");
                assert_eq!(fm.milestone, expected, "{content:?}");
            }
        }
        // YAML keeps the last of two equal keys, and an indented key is another one.
        let fm = parsed(
            "---\ncurrent_phase: 2.10\ncurrent_phase: 3.10\nx:\n  current_phase: 4.10\n---\n",
        );
        assert_eq!(fm.current_phase.as_deref(), Some("3.10"));
        // A spelling that is not digits and dots reads as the number it is.
        let number = parsed("---\nmilestone: 1e3\n---\n").milestone;
        assert_eq!(number.parse::<f64>(), Ok(1000.0), "{number}");
    }

    #[test]
    fn dashes_with_text_behind_them_do_not_close_the_block() {
        let block = "note: |\n  x\n# rule\n---foo: 1\nstatus: executing";
        assert_eq!(
            extract_frontmatter(&format!("---\n{block}\n---\n")),
            Some(block)
        );
        assert_eq!(extract_frontmatter("---\n---\n"), Some(""));
    }

    #[test]
    fn a_fault_at_the_end_of_the_block_is_on_its_last_line() {
        assert_eq!(
            fault_position("---\na: 1\nstatus: [unclosed\n---\n"),
            Some(FrontmatterFaultPosition {
                line: 3,
                column: 18
            })
        );
    }

    #[test]
    fn state_versions_order_component_wise() {
        assert!(StateVersion::parse("1.10") > StateVersion::parse("1.9"));
        assert_eq!(StateVersion::parse("1.0"), StateVersion::parse("1.0"));
        assert!(StateVersion::parse("1.0.0") == StateVersion::parse("1.0"));
        assert!(StateVersion::parse("2.0").is_newer_than_supported());
        assert!(!StateVersion::parse("1.0").is_newer_than_supported());
        assert!(!StateVersion::parse("0.9").is_newer_than_supported());
        let junk = StateVersion::parse("beta");
        assert_eq!(junk.raw(), "beta");
        assert_eq!(junk.major(), 0);
        assert!(!junk.is_newer_than_supported());
    }

    #[test]
    fn the_real_planning_state_md_of_this_repository_parses() {
        // The repo's own STATE.md, written by GSD, so the fixture cannot drift.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".planning/STATE.md");
        let Ok(content) = std::fs::read_to_string(&path) else {
            return; // not a checkout with planning artifacts; nothing to assert
        };
        let fm = parse_state_md(&content).expect("this repo's own STATE.md must parse");
        // No assertion on the current phase: GSD writes a new milestone's file without one.
        assert!(!fm.status.is_empty(), "a real STATE.md carries a status");
    }

    #[test]
    fn test_parse_state_md_empty() {
        assert!(parse_state_md("").is_none());
    }

    #[test]
    fn test_parse_state_md_no_frontmatter() {
        assert!(parse_state_md("# Just a heading").is_none());
    }

    #[test]
    fn test_parse_state_md_missing_optional_fields() {
        let content = "---\nstatus: active\n---\n";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.status, "active");
        assert_eq!(fm.progress.total_phases, 0);
        assert_eq!(fm.milestone, "");
    }

    #[test]
    fn test_frontmatter_current_phase_keys_string_form() {
        let content = "---\nstatus: executing\ncurrent_phase: \"14\"\ncurrent_phase_name: Dashboard\ncurrent_plan: \"0.3\"\n---\n";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.current_phase.as_deref(), Some("14"));
        assert_eq!(fm.current_phase_name.as_deref(), Some("Dashboard"));
        assert_eq!(fm.current_plan.as_deref(), Some("0.3"));
    }

    #[test]
    fn test_frontmatter_current_phase_numeric_form() {
        let content = "---\nstatus: executing\ncurrent_phase: 14\ncurrent_plan: 2\n---\n";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.status, "executing");
        assert_eq!(fm.current_phase.as_deref(), Some("14"));
        assert_eq!(fm.current_plan.as_deref(), Some("2"));
    }

    #[test]
    fn test_frontmatter_current_phase_absent_is_none() {
        let content = "---\nstatus: active\n---\n";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.current_phase, None);
        assert_eq!(fm.current_phase_name, None);
        assert_eq!(fm.current_plan, None);
    }

    #[test]
    fn test_frontmatter_current_phase_yaml_null_spellings_are_no_phase() {
        // gsd-core #7010: a quoted null spelling or a blank string is no current phase.
        for value in [
            "\"null\"", "'~'", "\"NULL\"", "\"Null\"", "null", "~", "Null", "NULL", "\"\"",
            "\"   \"", "",
        ] {
            let content = format!("---\nstatus: active\ncurrent_phase: {value}\n---\n");
            let fm = parse_state_md(&content).unwrap();
            assert_eq!(fm.current_phase, None, "current_phase: {value}");
        }
    }

    #[test]
    fn test_frontmatter_current_phase_near_null_spellings_stay_phases() {
        for (value, want) in [
            ("nullx", "nullx"),
            ("\"none\"", "none"),
            ("\" 12 \"", "12"),
            ("12", "12"),
            ("\"nuLL\"", "nuLL"),
        ] {
            let content = format!("---\nstatus: active\ncurrent_phase: {value}\n---\n");
            let fm = parse_state_md(&content).unwrap();
            assert_eq!(fm.current_phase.as_deref(), Some(want), "{value}");
        }
    }

    #[test]
    fn test_frontmatter_null_rule_is_scoped_to_current_phase() {
        let content = "---\nstatus: active\ncurrent_phase_name: \"null\"\n---\n";
        let fm = parse_state_md(content).unwrap();
        assert_eq!(fm.current_phase_name.as_deref(), Some("null"));
    }

    #[test]
    fn test_is_yaml_null_scalar() {
        for yes in ["null", "Null", "NULL", "~", "  null  ", " ~ "] {
            assert!(is_yaml_null_scalar(yes), "{yes:?}");
        }
        for no in ["nUll", "nullx", "none", "0", "", "~~"] {
            assert!(!is_yaml_null_scalar(no), "{no:?}");
        }
    }

    #[test]
    fn test_is_milestone_terminal() {
        assert!(is_milestone_terminal("v1.5.0 milestone complete"));
        assert!(is_milestone_terminal("Awaiting next milestone"));
        assert!(is_milestone_terminal("V1.5.0 MILESTONE COMPLETE"));
        assert!(!is_milestone_terminal("All phases complete"));
        assert!(!is_milestone_terminal("executing"));
    }

    #[test]
    fn test_is_all_phases_complete() {
        assert!(is_all_phases_complete("All phases complete"));
        assert!(is_all_phases_complete("all phases complete"));
        assert!(!is_all_phases_complete("v1.5.0 milestone complete"));
        assert!(!is_all_phases_complete("Awaiting next milestone"));
        assert!(!is_all_phases_complete("executing"));
    }

    #[test]
    fn a_plain_value_carrying_a_colon_space_is_quoted_in_place() {
        let (repaired, count) =
            repair_frontmatter_block("stopped_at: a. Earlier: b\n").expect("a repairable line");
        assert_eq!(count, 1);
        let value: Value = serde_yml::from_str(&repaired).expect("the repair must reparse");
        let map = value.as_mapping().expect("a mapping");
        assert_eq!(
            map.get("stopped_at").and_then(Value::as_str),
            Some("a. Earlier: b"),
            "the value must round-trip with its colon intact"
        );
    }

    /// Line shapes of a real STATE.md that the repair must leave alone.
    #[test]
    fn every_uncertain_line_shape_is_left_exactly_as_it_was() {
        for untouched in [
            "k: \"x: y\"\n",
            "k: 'x: y'\n",
            "k: |\n  a: b\n",
            "k: >\n  a: b\n",
            "k: [a, b]\n",
            "k: {a: 1}\n",
            "- x: y\n",
            "# a: comment\n",
            "k:\n  nested: 1\n",
            "  k: a: b\n",
            "k: &anchor\n",
            "k: *alias\n",
            "k: !tag a: b\n",
            "k: plain value\n",
            "k: 2026-09-11T02:30\n", // a timestamp: colon, but no colon-SPACE
        ] {
            assert!(
                repair_frontmatter_block(untouched).is_none(),
                "the repair must decline {untouched:?} — quoting it would change a \
                 valid document's meaning"
            );
        }
    }

    /// An escaping bug here would show as `Unreadable` and read as "not recoverable".
    #[test]
    fn a_value_containing_a_quote_and_a_backslash_round_trips_through_the_repair() {
        let original = r#"he said "no": C:\path\to"#;
        let block = format!("stopped_at: {original}\n");
        let (repaired, _) = repair_frontmatter_block(&block).expect("a repairable line");
        let value: Value = serde_yml::from_str(&repaired).expect("the repair must reparse");
        assert_eq!(
            value
                .as_mapping()
                .unwrap()
                .get("stopped_at")
                .and_then(Value::as_str),
            Some(original)
        );
    }

    /// Shaped like a real file: one faulty plain `stopped_at` on file line 7 (the position tests
    /// depend on it), an already-quoted sibling with a colon-space, a nested `progress:`, a bare
    /// `current_phase`.
    const SENTRIQ_SHAPED_STATE_MD: &str = "---\ngsd_state_version: 1.0\nmilestone: v0.12\ncurrent_phase: 9\ncurrent_phase_name: Routine Event Logging\nstatus: planning\nstopped_at: Completed 260910-p8v (DTC history is vehicle-scoped — the trace recorder covers the connect path) and a follow-up. Earlier: 260910-x8d — the discovery keystone.\nlast_updated: \"2026-09-11T02:30:00.000Z\"\nlast_activity: 2026-09-10\nlast_activity_desc: \"260910-x8d, the discovery keystone: Phase 5 builds its worklist PER MODULE\"\nstate_head: a3a060725c82eb2a8fa1b5324ba4c13085e4c86f\nprogress:\n  total_phases: 4\n  completed_phases: 0\n  total_plans: 2\n  completed_plans: 0\nmilestone_name: Actuation Routines\n---\n\n# Project State\n";

    /// Counted in the fixture, not restated.
    fn sentriq_fault_file_line() -> u32 {
        let line = SENTRIQ_SHAPED_STATE_MD
            .lines()
            .position(|l| l.starts_with("stopped_at:"))
            .expect("the fixture carries the faulty line")
            + 1;
        assert_eq!(line, 7, "the real file puts this line at file line 7");
        u32::try_from(line).unwrap()
    }

    /// Compared by equality, so a mangled or truncated repair fails.
    const SENTRIQ_STOPPED_AT: &str = "Completed 260910-p8v (DTC history is vehicle-scoped — the trace recorder covers the connect path) and a follow-up. Earlier: 260910-x8d — the discovery keystone.";

    #[test]
    fn the_sentriq_shape_recovers_with_every_value_intact() {
        let FrontmatterOutcome::Recovered {
            frontmatter,
            repaired_lines,
        } = read_frontmatter(SENTRIQ_SHAPED_STATE_MD)
        else {
            panic!("the sentriq shape must recover, not fail and not read as clean");
        };
        assert_eq!(repaired_lines, 1, "exactly one line was at fault");
        assert_eq!(frontmatter.stopped_at, SENTRIQ_STOPPED_AT);
        assert_eq!(
            frontmatter.stopped_at.matches('—').count(),
            2,
            "the em-dashes must survive a char-wise repair"
        );
        assert_eq!(
            frontmatter.last_activity.as_deref(),
            Some("2026-09-10"),
            "every sibling of the repaired line arrives as it was written"
        );
        assert_eq!(frontmatter.last_updated, "2026-09-11T02:30:00.000Z");
        assert_eq!(frontmatter.milestone, "v0.12");
        assert_eq!(frontmatter.milestone_name, "Actuation Routines");
        assert_eq!(
            frontmatter.current_phase_name.as_deref(),
            Some("Routine Event Logging")
        );
        assert_eq!(frontmatter.status, "planning");
        assert_eq!(frontmatter.current_phase.as_deref(), Some("9"));
        assert_eq!(frontmatter.progress.total_phases, 4);
        assert_eq!(frontmatter.progress.total_plans, 2);
    }

    #[test]
    fn the_already_quoted_sibling_of_a_repaired_line_is_untouched() {
        let yaml = extract_frontmatter(SENTRIQ_SHAPED_STATE_MD).unwrap();
        let (repaired, count) = repair_frontmatter_block(yaml).expect("one repairable line");
        assert_eq!(count, 1);
        let value: Value = serde_yml::from_str(&repaired).unwrap();
        assert_eq!(
            value
                .as_mapping()
                .unwrap()
                .get("last_activity_desc")
                .and_then(Value::as_str),
            Some("260910-x8d, the discovery keystone: Phase 5 builds its worklist PER MODULE")
        );
    }

    /// A false `Recovered` claim about a document is a spoofing risk.
    #[test]
    fn a_clean_block_is_parsed_and_never_recovered() {
        assert!(matches!(
            read_frontmatter(REAL_GSD_STATE_MD),
            FrontmatterOutcome::Parsed(_)
        ));
    }

    fn fault_position(content: &str) -> Option<FrontmatterFaultPosition> {
        match read_frontmatter(content) {
            FrontmatterOutcome::Unreadable { position, .. } => position,
            other => panic!("expected Unreadable, got {other:?}"),
        }
    }

    /// The parser sees the block after the opening `---`, so its line numbers are one short of the
    /// file's.
    #[test]
    fn a_reported_line_is_translated_from_the_body_to_the_file() {
        assert_eq!(
            fault_position("---\nstatus: [unclosed\n---\n").map(|p| p.line),
            Some(2)
        );
    }

    #[test]
    fn the_sentriq_shape_made_unrecoverable_names_file_line_seven() {
        // A second fault the repair must not touch: it stays unreadable, and the position names the
        // first.
        let unrecoverable =
            SENTRIQ_SHAPED_STATE_MD.replace("  total_phases: 4", "  total_phases: [4");
        let position = fault_position(&unrecoverable).expect("a located fault");
        assert_eq!(position.line, sentriq_fault_file_line());
        assert!(position.column > 0, "columns are 1-based");
    }

    /// An invented location would be worse than none.
    #[test]
    fn a_fault_the_parser_cannot_locate_carries_no_position() {
        assert_eq!(fault_position("---\n- one\n- two\n---\n"), None);
        assert_eq!(fault_position("---\nstatus: executing\n"), None);
    }

    /// `None` is stronger than reading `Parsed`: the function declined every line.
    #[test]
    fn the_repair_is_a_no_op_on_every_valid_frontmatter_this_module_knows() {
        let own_state_md = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".planning/STATE.md"),
        )
        .ok();
        let mut fixtures: Vec<(&str, &str)> = vec![
            ("REAL_GSD_STATE_MD", REAL_GSD_STATE_MD),
            (
                "the unquoted-version form",
                "---\ngsd_state_version: 1.0\nmilestone: v1.0\nstatus: planning\nstopped_at: Phase 1 context gathered\nlast_updated: \"2026-03-25T04:22:49.224Z\"\nprogress:\n  total_phases: 4\n---\n# Project State\n",
            ),
        ];
        if let Some(ref content) = own_state_md {
            fixtures.push(("this repository's .planning/STATE.md", content));
        }

        for (name, content) in fixtures {
            assert!(
                matches!(read_frontmatter(content), FrontmatterOutcome::Parsed(_)),
                "{name} must read as Parsed — never Recovered"
            );
            let block = extract_frontmatter(content).expect("{name} has a frontmatter block");
            assert!(
                repair_frontmatter_block(block).is_none(),
                "the repair must return None for {name}: a valid document has to come \
                 back BYTE-IDENTICAL by the function's own contract, not merely because \
                 the error branch was never entered"
            );
        }
    }

    /// Asserts first that a byte-index slip would land inside a character; otherwise a
    /// byte-indexing repair would pass too.
    #[test]
    fn a_multibyte_value_survives_the_repair_without_a_byte_index_panic() {
        let value = "Completed 260910-p8v. Earlier: ———🚗 vehicle";
        assert_ne!(
            value.chars().count(),
            value.len(),
            "the fixture must be multi-byte or it proves nothing"
        );
        assert!(
            !value.is_char_boundary(value.chars().count()),
            "the fixture must put the naive byte index (a character COUNT used as \
             a byte offset) inside a character, or a byte-indexing implementation \
             would pass this test"
        );

        let block = format!("stopped_at: {value}\n");
        let (repaired, count) = repair_frontmatter_block(&block).expect("a repairable line");
        assert_eq!(count, 1);
        let parsed: Value = serde_yml::from_str(&repaired).expect("the repair must reparse");
        assert_eq!(
            parsed
                .as_mapping()
                .unwrap()
                .get("stopped_at")
                .and_then(Value::as_str),
            Some(value),
            "every character must come back exactly as it went in"
        );
    }

    #[test]
    fn a_position_beyond_the_blocks_own_line_count_is_dropped_not_clamped() {
        // body line 1 is file line 2; the block has 3 lines, so file lines 2-4
        // are the only nameable ones.
        assert_eq!(
            file_relative_position(2, 3, 3, 5),
            Some(FrontmatterFaultPosition { line: 4, column: 5 })
        );
        assert_eq!(file_relative_position(2, 3, 4, 5), None, "one past the end");
        assert_eq!(file_relative_position(2, 3, 0, 5), None, "a 0 line");
        assert_eq!(
            file_relative_position(2, 3, u64::from(u32::MAX) + 9, 5),
            None,
            "no wrap on overflow"
        );
    }
}
