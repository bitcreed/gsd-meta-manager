use super::fence;
use serde_yml::{Mapping, Value};

/// GSD's STATE.md frontmatter, read field-by-field rather than all-or-nothing.
///
/// **Why this is not `#[derive(Deserialize)]`.** A derived struct is a single
/// unit of failure: one value of an unexpected shape anywhere aborts the whole
/// deserialize, `parse_state_md` returns `None`, and *every* field is lost —
/// indistinguishably from an absent STATE.md. That is exactly how a
/// `gsd_state_version: "1.0"` (quoted, which is what GSD actually writes)
/// against a `f64` field blanked the phase label for every registered project.
///
/// `#[serde(default)]` does not prevent it: a default covers an **absent**
/// field, never a **present** field of the wrong shape.
///
/// So the frontmatter is read into a [`Mapping`] first and each field is pulled
/// out through the lenient accessors below ([`scalar_string`], [`scalar_u32`]).
/// A value that cannot be read degrades **that field** to its default and
/// nothing else. The tolerance is structural, not opt-in: reading a mapping is
/// the only way to populate a field, so a field added later is tolerant by
/// construction rather than by remembering an attribute.
#[derive(Debug, Default, Clone)]
pub struct StateFrontmatter {
    /// GSD's schema-version marker. Opaque and comparable — see [`StateVersion`].
    /// `None` when absent or unreadable; never a reason to reject the document.
    pub gsd_state_version: Option<StateVersion>,
    pub milestone: String,
    pub milestone_name: String,
    pub status: String,
    pub stopped_at: String,
    pub last_updated: String,
    pub last_activity: Option<String>,
    /// `paused_at`: the timestamp `/gsd-pause-work` writes when it records a
    /// pause. Read only for emptiness (gsd-core v1.23.0 `next` Gate 0, #6431).
    pub paused_at: Option<String>,
    /// ADR-2207: current phase number (GSD 1.8.0 frontmatter). Stored as a
    /// string but accepts a YAML string OR number.
    pub current_phase: Option<String>,
    /// ADR-2207: human-readable current phase name (GSD 1.8.0 frontmatter).
    pub current_phase_name: Option<String>,
    /// ADR-2207: current plan identifier (GSD 1.8.0 frontmatter). Accepts a
    /// YAML string OR number (e.g. `"0.3"` or `14`).
    pub current_plan: Option<String>,
    pub progress: ProgressInfo,
}

/// The `gsd_state_version` this reader was written against.
///
/// Not a floor and not a ceiling — only the point of reference for
/// [`StateVersion::is_newer_than_supported`]. A STATE.md above it still reads.
pub const SUPPORTED_STATE_VERSION: (u64, u64) = (1, 0);

/// GSD's `gsd_state_version`, kept as an **opaque, comparable** value.
///
/// GSD writes it quoted (`"1.0"`) in every STATE.md this tool has ever seen,
/// but has also written it bare (`1.0`); both are the same version and neither
/// is a reason to refuse the file. The raw text is preserved verbatim so an
/// unrecognised form round-trips into diagnostics unchanged, while the numeric
/// components — as many as the string carries — drive ordering.
///
/// A version this reader does not recognise is **not** an error. Refusing to
/// read a newer GSD's state file would reintroduce the very class of bug this
/// type exists to close; the reader degrades to whatever fields it understands.
///
/// Equality is **semantic, not textual**: `"1.0"`, `1.0` (which YAML normalises
/// to `1`) and `1.0.0` are one version, and comparing them by their spelling
/// would recreate the quoting sensitivity in a new place.
#[derive(Debug, Clone)]
pub struct StateVersion {
    raw: String,
    parts: Vec<u64>,
}

impl StateVersion {
    /// Read a version from its textual form. Infallible by design: a value that
    /// carries no numbers at all still yields a `StateVersion` that compares
    /// below every numbered one and prints its original text.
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

    /// The version as the YAML scalar delivered it — verbatim for a quoted
    /// value, YAML-normalised for a bare one (`1.0` arrives as `1`). Use it for
    /// diagnostics; use the comparison operators for decisions.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The leading numeric component, or 0 when the value carries none.
    pub fn major(&self) -> u64 {
        self.parts.first().copied().unwrap_or(0)
    }

    /// True when this version sorts above [`SUPPORTED_STATE_VERSION`].
    ///
    /// Advisory only. It exists so a caller can *say* the file came from a
    /// newer GSD, never so a caller can decline to read it.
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

/// Read any YAML **scalar** as its string form.
///
/// String, integer, float and bool all have an unambiguous textual reading, and
/// GSD quotes fields inconsistently between versions, so accepting all of them
/// costs nothing. A sequence, mapping or null has no scalar reading and yields
/// `None` — the field degrades, the document does not.
fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// [`opt_string_field`] for an identifier that can look like a number: a phase, a plan
/// or a milestone. YAML reads a bare `15.10` as the number `15.1`, which is another
/// phase, and gsd-core reads every scalar as text, so a number is taken as `block`
/// writes it ([`written_number`]).
fn identifier_field(map: &Mapping, block: &str, key: &str) -> Option<String> {
    match field(map, key)? {
        Value::Number(number) => Some(
            written_number(block, key, number).map_or_else(|| number.to_string(), str::to_string),
        ),
        other => scalar_string(other),
    }
}

/// How `block` spells the number at the top-level `key`: the first token behind the last
/// `key:` line at column zero (of duplicate keys YAML keeps the last), with nothing or a
/// comment after it. `None` unless it is digits and dots of the same value.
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

/// Read any YAML scalar as a `u32` count.
///
/// Accepts integers, integral-valued floats (`4.0`), and numeric strings
/// (`"4"`) — the three shapes a count has been written in. A negative or
/// fractional number, or anything non-numeric, yields `None` rather than a
/// wrong count.
fn scalar_u32(value: &Value) -> Option<u32> {
    // Via the textual form deliberately: it is the one reading that is the same
    // for every scalar shape the value could arrive in, so this helper does not
    // have to track the YAML library's integer/float representation choices.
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

/// Look up a key in a frontmatter mapping, ignoring a null value the way an
/// absent key is ignored (GSD writes `field:` with no value for "not set").
fn field<'a>(map: &'a Mapping, key: &str) -> Option<&'a Value> {
    match map.get(key) {
        Some(Value::Null) | None => None,
        Some(v) => Some(v),
    }
}

/// A field read as a plain `String`, defaulting to empty.
fn string_field(map: &Mapping, key: &str) -> String {
    field(map, key).and_then(scalar_string).unwrap_or_default()
}

/// A field read as `Option<String>`; `None` when absent, null or unreadable.
fn opt_string_field(map: &Mapping, key: &str) -> Option<String> {
    field(map, key).and_then(scalar_string)
}

/// A YAML null spelling: `null`, `Null`, `NULL` or `~`, after trimming
/// (upstream `isYamlNullScalar`, `frontmatter.cts`, gsd-core #7010).
fn is_yaml_null_scalar(value: &str) -> bool {
    matches!(value.trim(), "null" | "Null" | "NULL" | "~")
}

/// `current_phase`, read the way gsd-core's `stateFieldValue` reads it (#7010):
/// trimmed, and a YAML null spelling or an empty value means no current phase.
///
/// serde_yml already decodes a BARE `null` / `~` / empty value to `Null`, which
/// [`field`] drops; a QUOTED `"null"` / `'~'` and `""` arrive here as strings
/// and used to become a `Phase null` label and an empty phase. Only
/// `current_phase` is scoped by the rule, as upstream scopes it
/// (`current_phase_name` and the other fields keep their text).
fn current_phase_field(map: &Mapping, block: &str) -> Option<String> {
    let raw = identifier_field(map, block, "current_phase")?;
    let value = raw.trim();
    (!value.is_empty() && !is_yaml_null_scalar(value)).then(|| value.to_string())
}

/// ADR-2207: true when `status` denotes milestone termination — the milestone
/// is fully done (`<version> milestone complete`) or the project is between
/// milestones (`Awaiting next milestone`). Case-insensitive.
pub fn is_milestone_terminal(status: &str) -> bool {
    let s = status.to_lowercase();
    s.contains("milestone complete") || s.contains("awaiting next milestone")
}

/// ADR-2207: true when `status` is the intermediate `All phases complete`
/// state — every phase is done but the milestone has NOT been terminated
/// (the project awaits its audit, `/gsd-audit-milestone`, then
/// `/gsd-complete-milestone`). Case-insensitive.
pub fn is_all_phases_complete(status: &str) -> bool {
    status.to_lowercase().contains("all phases complete")
}

/// G11: true when a project's `status` is the hard-stop `error` or `failed`.
///
/// A **predicate over the existing field, not a new field.** Whether an error
/// status parks a run is the router's disposition to make; the reader's job is
/// only to make the fact readable as a gate rather than as ordinary status text
/// (`next.md:60-69`).
///
/// Matched exactly, case-insensitively, after trimming. Deliberately not a
/// substring test: a `stopped_at` of "failed to reach the registry" or a status
/// of "recovered from error" is prose about a past failure, not a project in
/// one, and a substring match would park on both.
pub fn is_error_status(status: &str) -> bool {
    let s = status.trim().to_ascii_lowercase();
    s == "error" || s == "failed"
}

/// G15: the phases named by the `## Deferred Verification` table in STATE.md.
///
/// GSD's autonomous workflow routes a `verification_deferred_human` row to
/// `handle_blocker` (`autonomous.md:478-481`). The table's first column is the
/// phase; the header row (first cell `Phase`) and the alignment row are skipped,
/// and a row with an empty first cell contributes nothing.
///
/// Fail-safe: an absent section, a malformed table or a table with no data rows
/// all yield an empty vector, never an error.
pub fn deferred_verification_phases(content: &str) -> Vec<String> {
    let mut phases: Vec<String> = Vec::new();
    let mut in_section = false;

    for line in content.lines() {
        let trimmed = line.trim();

        // Any heading opens or closes the section scope, so a table further
        // down the document is never read as this section's.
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

        // Alignment row (`|---|---|`).
        if cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':'))
        {
            continue;
        }

        let Some(first) = cells.first() else { continue };
        let phase = first.trim().trim_matches('*').trim();
        // Header row, identified by NAME rather than by position, so a table
        // written without a header still contributes its rows.
        if phase.eq_ignore_ascii_case("Phase") || phase.is_empty() {
            continue;
        }
        phases.push(phase.to_string());
    }

    phases
}

/// The `progress:` sub-mapping, read with the same per-field tolerance as its
/// parent: an unreadable count is 0, and it does not take the others with it.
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

/// The frontmatter block of a STATE.md and whether it closes. It closes by the crate's one
/// fence rule ([`fence::scan`]), but opens in two more cases, which gsd-core does not
/// accept: behind blank lines, and with blanks behind the opening `---`. Such a file would
/// otherwise read as `unknown` without a marker, and a pause recorded in it would not hold.
///
/// The block is a slice of `content`, which [`yaml_fault_position`] relies on.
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

/// Extract YAML frontmatter from a GSD STATE.md file, without the line ending in front
/// of the closing `---`. An empty block is an empty text; `None` when no block opens or
/// it never closes.
pub fn extract_frontmatter(content: &str) -> Option<&str> {
    state_block(content).and_then(|(block, closed)| closed.then_some(block))
}

/// What reading a STATE.md's frontmatter produced.
///
/// **`Absent` and `Unreadable` are separate on purpose.** Collapsing them into
/// one `None` is what let the original bug ship: a STATE.md that existed but
/// failed to parse was indistinguishable from a project that has none, so the
/// dashboard printed a plausible-looking wrong number instead of admitting it
/// could not read the file.
#[derive(Debug, Clone)]
pub enum FrontmatterOutcome {
    /// Frontmatter read. Individual fields may have degraded to their defaults;
    /// the document as a whole was understood.
    Parsed(Box<StateFrontmatter>),
    /// No frontmatter block at all: the file does not open with a `---` line.
    Absent,
    /// Frontmatter read, but only after [`repair_frontmatter_block`] rewrote
    /// `repaired_lines` of it **in memory**. The file on disk is unchanged.
    ///
    /// **The third state this enum's own argument demands.** `Absent` and
    /// `Unreadable` are separate because collapsing outcomes is what let the
    /// original bug ship; a repaired document is a third thing again — not
    /// clean, because this tool rewrote it before believing it, and not
    /// unreadable, because the values did arrive. A `bool` on `Parsed` would
    /// let a caller that never reads the flag present a repaired file as a
    /// clean one; a variant makes every exhaustive match site a compile error
    /// until it has classified the new state.
    Recovered {
        frontmatter: Box<StateFrontmatter>,
        /// How many lines the repair rewrote. Always ≥ 1 — a repair that
        /// changed nothing yields `Parsed`.
        repaired_lines: u32,
    },
    /// A frontmatter block is present but could not be read as a YAML mapping.
    Unreadable {
        fault: FrontmatterFault,
        /// Where the fault is, when the parser could say — FILE-relative.
        /// `None` for every fault this crate classified itself, and for the
        /// parser errors that carry no location.
        position: Option<FrontmatterFaultPosition>,
    },
}

/// Where a YAML fault is, as **numbers**: 1-based line and column, counted in
/// the FILE rather than in the frontmatter body the parser was handed.
///
/// **The only thing the parser knows that may cross into a rendered string.**
/// The message it came from quotes the third-party document — that is the
/// reasoning [`FrontmatterFault`]'s own doc makes one field over, and the
/// reason this is a pair of `u32`s rather than the message that carried them.
/// A number cannot carry an instruction, and it cannot be prose an untrusted
/// repository wrote.
///
/// A position that cannot name a line in the block it came from is dropped
/// rather than clamped ([`file_relative_position`]), which also bounds the
/// width of any label built from it by the file's own line count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontmatterFaultPosition {
    pub line: u32,
    pub column: u32,
}

/// Why a STATE.md that is there could not be read: the file itself, or its frontmatter.
///
/// **A classification rather than the parser's message, deliberately.** A
/// serde error quotes the document that produced it, and that document is
/// third-party text (every such string this tool holds is `Untrusted` or a
/// fixed phrase this crate wrote). Carrying it as a `String` on `ProjectState` would
/// put unclassified third-party prose one field-access away from a model seam
/// to buy a line number. The full parser message still goes to the log; what
/// the UI carries is a fixed phrase this crate wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontmatterFault {
    /// Opened with `---` and never closed.
    Unterminated,
    /// Valid YAML, but a sequence or a bare scalar rather than a mapping.
    NotAMapping,
    /// Not valid YAML at all.
    InvalidYaml,
    /// The file itself could not be read: no permission, not a regular file, over the
    /// read cap or not UTF-8.
    FileNotReadable,
}

impl FrontmatterFault {
    /// A fixed, this-crate-authored description. Never third-party text.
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

/// Translate a parser-reported, BODY-relative position into a FILE-relative
/// one, or drop it.
///
/// - `first_body_file_line` is the FILE line that body line 1 occupies — 2 for
///   an ordinary `---\n…` file, more when the file opens with blank lines.
/// - `body_lines` is how many lines the frontmatter block itself has, which is
///   what makes the validity test a check against measured reality rather than
///   an invented ceiling.
///
/// Yields `None` for a 0 line, for a line past the block's own end, and on any
/// narrowing overflow — a position that wrapped would be a confident wrong
/// number, which is the class of answer this whole module refuses to give.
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
    // The last nameable line of the block, in file coordinates.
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

/// The FILE-relative position of a `serde_yml` error raised against `body`, a
/// subslice of `content`.
///
/// The derivation, written down because it is the part that is easy to get
/// subtly wrong: `body` is a slice **into** `content`, so the distance between
/// their start pointers is the byte length of everything before it — the
/// leading whitespace, the opening `---` and its newline. Counting the `\n` in
/// that prefix and adding 1 gives the FILE line that body line 1 occupies.
/// (`content.len() - body.len()` would NOT do: it also counts the document
/// body after the closing `---`, which is most of the file.)
///
/// The parser was handed the body plus a newline, so a fault at the end of the block
/// is reported on the line right behind it. That line is not in the block: the fault
/// is at the end of the block's last line.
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

/// One conservative quote-in-place pass over a frontmatter block that failed to
/// parse.
///
/// Returns the rewritten block and the number of lines it changed, or `None`
/// when it changed nothing. **`None` is the contract that protects every valid
/// file**: a block this function declines is byte-identical to the one it was
/// given, so no valid document's meaning can be altered by the repair path
/// existing. The tests assert `None` directly rather than merely observing that
/// the error branch never fired.
///
/// The fault it exists for is the one measured on a real foreign STATE.md: a
/// top-level PLAIN scalar containing a colon followed by a space, which YAML
/// reads as a nested mapping key and then refuses ("mapping values are not
/// allowed in this context"). Quoting that one value makes the whole document
/// parse.
///
/// A line is a candidate only when EVERY one of these holds. Anything uncertain
/// is left exactly as it is — the repair may only ever fix the one shape it
/// understands:
///
/// - no leading whitespace (a top-level mapping entry; an indented key is out
///   of scope, and an indented line may be the continuation of a quoted scalar);
/// - it does not open with `#` (a comment) or `-` (a list item);
/// - it splits on the FIRST `:` that is followed by a space or ends the line;
/// - the key is a plain identifier-shaped token — this is what keeps a
///   continuation line of a multi-line quoted scalar from being rewritten;
/// - the value, trimmed, is non-empty (so `progress:` opening a nested mapping
///   is never touched);
/// - the value does not open with a quote (`"` `'`), a block-scalar indicator
///   (`|` `>`), a flow opener (`[` `{`), a comment (`#`) or an anchor/alias/tag
///   sigil (`&` `*` `!`);
/// - and the value is genuinely not a legal plain scalar: it carries a
///   colon-space, or it ends on a bare colon.
///
/// All of it is done over `char`s. The value is third-party text and a
/// multi-byte character is exactly what arrives without warning — the defect
/// class the retired Phase 21 `untrusted::bounded` helper documented.
pub(crate) fn repair_frontmatter_block(yaml: &str) -> Option<(String, u32)> {
    let mut repaired_lines = 0u32;
    let mut out = String::with_capacity(yaml.len() + 16);
    for (index, raw_line) in yaml.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        // A `\r` belongs to the line terminator, not to the value; it is
        // stripped for the decision and restored verbatim on re-emission.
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

/// The candidate rule for a single line. `None` means "leave it alone".
fn repair_line(line: &str) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let first = *chars.first()?;
    if first.is_whitespace() || first == '#' || first == '-' {
        return None;
    }
    // The FIRST `:` that is followed by a space or ends the line.
    let split_at = chars
        .iter()
        .position(|&c| c == ':')
        .filter(|&i| chars.get(i + 1).is_none_or(|&c| c == ' '))?;
    let key: String = chars[..split_at].iter().collect();
    // DELEGATED to the one spelling of the identity alphabet rather than
    // respelled here — `text::exactly_one_executable_spelling_of_the_identity_alphabet_exists_under_src`
    // holds the claim that there is exactly one, and a second spelling is a
    // boundary that can stop agreeing with the boundary.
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
    // A value with none of these is a legal plain scalar; rewriting it would
    // change a document that was never at fault on this line.
    if !value.contains(": ") && !value.ends_with(':') {
        return None;
    }
    Some(format!("{key}: {}", yaml_double_quoted(value)))
}

/// A value wrapped as a YAML double-quoted scalar.
///
/// Char-wise, never byte-wise: a naive byte scan for `"` or `\` over a value
/// carrying em-dashes and 4-byte characters is the panic class this crate has
/// already paid for twice (the retired Phase 21 bounded-truncation helper, the
/// since-deleted Roadmap boxes widget).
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

/// Build a [`StateFrontmatter`] from a frontmatter mapping and the block it was read
/// from. A line the in-memory repair rewrote is a string, never a number, so the block
/// as written is the right source for both.
///
/// One construction site for both the clean and the repaired path, so a field
/// added to one cannot go missing from the other.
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

/// Read STATE.md content, distinguishing "no frontmatter" from "broken
/// frontmatter".
///
/// Only two things can make frontmatter unreadable now: an unterminated block,
/// or YAML that is not a mapping. Everything else — an unknown key, a value of
/// an unexpected shape, a version from a newer GSD — degrades the individual
/// field and leaves the rest intact.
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

    // One repair attempt inside, never a loop: every further rewrite would widen what
    // this tool can silently change in a document it failed to understand.
    let (value, repaired_lines) = match fence::parse(yaml) {
        Ok(parsed) => parsed,
        Err(e) => {
            // The parser's message quotes the document, so it goes to the log and stops
            // there; the caller gets the classification and where the document as
            // written broke.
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
            // This crate's own classification of a document the parser
            // accepted; there is no fault position to report.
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

/// Parse STATE.md content into a [`StateFrontmatter`].
///
/// Returns `None` only when there is no readable frontmatter block at all.
/// Callers that must tell an absent block from a broken one want
/// [`read_frontmatter`].
pub fn parse_state_md(content: &str) -> Option<StateFrontmatter> {
    match read_frontmatter(content) {
        FrontmatterOutcome::Parsed(fm) => Some(*fm),
        // A repaired file IS readable through this entry point — the caller
        // that needs to know it was repaired uses `read_frontmatter`.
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

    /// The shape GSD actually writes, copied from a real `.planning/STATE.md`:
    /// `gsd_state_version` is QUOTED, `current_phase` is bare. The fixture below
    /// this one keeps the unquoted-version form, so both are covered.
    ///
    /// This is the fixture the original bug needed and did not have — every
    /// pre-existing test wrote a version form GSD never emits, so they all
    /// passed while every real project's phase label was blank.
    const REAL_GSD_STATE_MD: &str = "---\ngsd_state_version: \"1.0\"\nmilestone: v2.0\nmilestone_name: Autonomous Orchestration\ncurrent_phase: 19\ncurrent_phase_name: GITSAFE — Git & Blast-Radius Envelope\nstatus: verifying\nstopped_at: Completed 19-33-PLAN.md\nlast_updated: \"2026-09-10T02:35:05.863Z\"\nlast_activity: 2026-09-08\nstate_head: ae76ce98b0b6ecd90cb48efa68cb624b8d4e3c57\nprogress:\n  total_phases: 10\n  completed_phases: 6\n  total_plans: 112\n  completed_plans: 112\n  percent: 60\n---\n\n# Project State\n";

    #[test]
    fn the_quoted_version_gsd_actually_writes_does_not_discard_the_frontmatter() {
        let fm = parse_state_md(REAL_GSD_STATE_MD).expect("real GSD frontmatter must parse");
        // The field that used to abort the whole parse.
        assert_eq!(fm.gsd_state_version.as_ref().unwrap().raw(), "1.0");
        // And everything that used to be lost along with it.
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
        // Unquoted version — the older form. Still accepted.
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
        // Degrading sensibly means the fields it DOES understand still arrive.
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
        // Every field the tool reads, each given a shape it cannot possibly
        // want. Each must degrade alone.
        let content = "---\ngsd_state_version: \"1.0\"\nstatus: executing\nmilestone:\n  nested: mapping\ncurrent_phase_name: [a, list]\ncurrent_phase: 12\nstopped_at: 42\nprogress:\n  total_phases: 8\n  completed_phases: not-a-number\n  percent: 12.5\n---\n";
        let fm = parse_state_md(content).expect("one bad field must not discard the rest");
        assert_eq!(fm.status, "executing");
        assert_eq!(fm.current_phase.as_deref(), Some("12"));
        assert_eq!(fm.progress.total_phases, 8);
        // Degraded, individually.
        assert_eq!(fm.milestone, "");
        assert_eq!(fm.current_phase_name, None);
        assert_eq!(fm.progress.completed_phases, 0);
        // A scalar of the wrong primitive type is still readable as text.
        assert_eq!(fm.stopped_at, "42");
        // ...and an integral float count reads as the count it plainly is.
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
        // Opened but never closed.
        assert!(matches!(
            read_frontmatter("---\nstatus: executing\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        // Closed, but not a mapping.
        assert!(matches!(
            read_frontmatter("---\n- one\n- two\n---\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        // Genuinely malformed YAML.
        assert!(matches!(
            read_frontmatter("---\nstatus: [unclosed\n---\n"),
            FrontmatterOutcome::Unreadable { .. }
        ));
        // And the real thing still parses.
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
        // A value carrying no numbers sorts below everything and keeps its text.
        let junk = StateVersion::parse("beta");
        assert_eq!(junk.raw(), "beta");
        assert_eq!(junk.major(), 0);
        assert!(!junk.is_newer_than_supported());
    }

    #[test]
    fn the_real_planning_state_md_of_this_repository_parses() {
        // Reads the repo's OWN STATE.md — the fixture that cannot drift from
        // what GSD writes, because GSD writes it.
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
        assert_eq!(fm.progress.total_phases, 0); // default
        assert_eq!(fm.milestone, ""); // default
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
        // A bare (unquoted) numeric current_phase / current_plan must NOT abort
        // frontmatter parsing — it is coerced to its string form.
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
        // gsd-core #7010: a quoted YAML null spelling and an empty or blank
        // string are "no current phase", as `stateFieldValue` reads them.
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
        assert!(is_milestone_terminal("V1.5.0 MILESTONE COMPLETE")); // case-insensitive
        assert!(!is_milestone_terminal("All phases complete"));
        assert!(!is_milestone_terminal("executing"));
    }

    #[test]
    fn test_is_all_phases_complete() {
        assert!(is_all_phases_complete("All phases complete"));
        assert!(is_all_phases_complete("all phases complete")); // case-insensitive
        assert!(!is_all_phases_complete("v1.5.0 milestone complete"));
        assert!(!is_all_phases_complete("Awaiting next milestone"));
        assert!(!is_all_phases_complete("executing"));
    }

    // ========================================================================
    // The quote-in-place repair pass
    // ========================================================================

    /// The one fault the repair exists for: a top-level PLAIN scalar carrying a
    /// colon-space, which YAML reads as a nested mapping key and then refuses.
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

    /// Everything the candidate rule must decline to touch. Each of these is a
    /// line shape the real sentriq STATE.md contains, and quoting any of them
    /// would change a valid document's meaning.
    #[test]
    fn every_uncertain_line_shape_is_left_exactly_as_it_was() {
        for untouched in [
            "k: \"x: y\"\n",         // already double-quoted
            "k: 'x: y'\n",           // already single-quoted
            "k: |\n  a: b\n",        // block scalar (literal)
            "k: >\n  a: b\n",        // block scalar (folded)
            "k: [a, b]\n",           // flow sequence
            "k: {a: 1}\n",           // flow mapping
            "- x: y\n",              // list item
            "# a: comment\n",        // comment
            "k:\n  nested: 1\n",     // empty value opening a nested mapping
            "  k: a: b\n",           // indented (not a top-level entry)
            "k: &anchor\n",          // anchor
            "k: *alias\n",           // alias
            "k: !tag a: b\n",        // tag
            "k: plain value\n",      // a legal plain scalar
            "k: 2026-09-11T02:30\n", // a timestamp: colon, but no colon-SPACE
        ] {
            assert!(
                repair_frontmatter_block(untouched).is_none(),
                "the repair must decline {untouched:?} — quoting it would change a \
                 valid document's meaning"
            );
        }
    }

    /// A repaired value carrying the two characters a double-quoted YAML scalar
    /// gives meaning to must come back byte-identical. Without this an escape
    /// bug degrades to `Unreadable` and reads as "not recoverable".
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

    /// The sentriq shape, carrying the structural features measured on the real
    /// file: ONE plain `stopped_at` carrying `. Earlier: ` and em-dashes, an
    /// ALREADY-QUOTED sibling whose quoted value also carries a colon-space, a
    /// bare `progress:` opening an indented mapping, and a plain numeric
    /// `current_phase`.
    ///
    /// **The key order is the real file's**, so `stopped_at` — the one faulty
    /// line — sits on FILE LINE 7 exactly as it does in the file this was
    /// measured from. That is what lets the position tests pin the
    /// body-relative-to-file-relative arithmetic against real geometry instead
    /// of restating it.
    const SENTRIQ_SHAPED_STATE_MD: &str = "---\ngsd_state_version: 1.0\nmilestone: v0.12\ncurrent_phase: 9\ncurrent_phase_name: Routine Event Logging\nstatus: planning\nstopped_at: Completed 260910-p8v (DTC history is vehicle-scoped — the trace recorder covers the connect path) and a follow-up. Earlier: 260910-x8d — the discovery keystone.\nlast_updated: \"2026-09-11T02:30:00.000Z\"\nlast_activity: 2026-09-10\nlast_activity_desc: \"260910-x8d, the discovery keystone: Phase 5 builds its worklist PER MODULE\"\nstate_head: a3a060725c82eb2a8fa1b5324ba4c13085e4c86f\nprogress:\n  total_phases: 4\n  completed_phases: 0\n  total_plans: 2\n  completed_plans: 0\nmilestone_name: Actuation Routines\n---\n\n# Project State\n";

    /// The FILE line `SENTRIQ_SHAPED_STATE_MD` puts its one fault on — counted
    /// in the fixture itself rather than restated, so the offset arithmetic is
    /// pinned by the fixture's own geometry.
    fn sentriq_fault_file_line() -> u32 {
        let line = SENTRIQ_SHAPED_STATE_MD
            .lines()
            .position(|l| l.starts_with("stopped_at:"))
            .expect("the fixture carries the faulty line")
            + 1;
        assert_eq!(line, 7, "the real file puts this line at file line 7");
        u32::try_from(line).unwrap()
    }

    /// The exact `stopped_at` the fixture above carries. Asserted by equality
    /// rather than by `contains`, so a repair that mangled or truncated the
    /// value fails here instead of passing on a surviving substring.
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

    /// The already-quoted sibling must arrive byte-identical — it is the line
    /// the candidate rule exists to decline.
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

    /// A file with no fault must never take the repair path — `Recovered` is a
    /// claim about the document, and claiming it falsely is the spoofing risk
    /// the distinct variant exists to close.
    #[test]
    fn a_clean_block_is_parsed_and_never_recovered() {
        assert!(matches!(
            read_frontmatter(REAL_GSD_STATE_MD),
            FrontmatterOutcome::Parsed(_)
        ));
    }

    // ========================================================================
    // The YAML fault position — FILE-relative numbers, and nothing else
    // ========================================================================

    fn fault_position(content: &str) -> Option<FrontmatterFaultPosition> {
        match read_frontmatter(content) {
            FrontmatterOutcome::Unreadable { position, .. } => position,
            other => panic!("expected Unreadable, got {other:?}"),
        }
    }

    /// The body handed to the YAML parser starts AFTER the opening `---`, so
    /// every line the parser names is one line short of the file's own count.
    /// Here the fault is on the file's line 2, and the parser calls it line 1.
    #[test]
    fn a_reported_line_is_translated_from_the_body_to_the_file() {
        assert_eq!(
            fault_position("---\nstatus: [unclosed\n---\n").map(|p| p.line),
            Some(2)
        );
    }

    /// The same translation against the real file's geometry: the one fault
    /// sits on file line 7, which the parser reports as body line 6.
    #[test]
    fn the_sentriq_shape_made_unrecoverable_names_file_line_seven() {
        // The repair rewrites the `stopped_at` line, but the document carries a
        // second fault the repair is not allowed to touch (an unclosed flow
        // collection on an indented line), so it stays unreadable — and the
        // position still names the FIRST fault, where the parser stopped.
        let unrecoverable =
            SENTRIQ_SHAPED_STATE_MD.replace("  total_phases: 4", "  total_phases: [4");
        let position = fault_position(&unrecoverable).expect("a located fault");
        assert_eq!(position.line, sentriq_fault_file_line());
        assert!(position.column > 0, "columns are 1-based");
    }

    /// Not every fault has a location, and an invented one would be worse than
    /// none: the label falls back to its bare form.
    #[test]
    fn a_fault_the_parser_cannot_locate_carries_no_position() {
        // Not a mapping — this crate's own classification, never the parser's.
        assert_eq!(fault_position("---\n- one\n- two\n---\n"), None);
        // Unterminated — the block never reaches the parser at all.
        assert_eq!(fault_position("---\nstatus: executing\n"), None);
    }

    // ========================================================================
    // The proofs: the repair is a no-op on valid files, and char-safe on the
    // multi-byte content that actually arrives
    // ========================================================================

    /// **The property that protects every valid STATE.md**, asserted by the
    /// repair's own contract and not merely by observing that the error branch
    /// did not fire.
    ///
    /// `read_frontmatter` returning `Parsed` would be satisfied by a repair
    /// that mangles documents it is never handed. `repair_frontmatter_block`
    /// returning `None` is the stronger statement: the block comes back
    /// byte-identical because the function declined every line in it.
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
        // The repo's OWN STATE.md — the fixture that cannot drift from what
        // GSD writes, because GSD writes it. Self-skipping, as its sibling
        // `the_real_planning_state_md_of_this_repository_parses` is.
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

    /// A repaired value is rebuilt from its characters, never from its bytes.
    ///
    /// The fixture puts a 4-byte character and two em-dashes in the value and
    /// then asserts the PRECONDITION that the classic byte-index-equals-
    /// character-count confusion lands INSIDE a character — following
    /// the retired `truncation_inside_a_multibyte_character_lands_on_a_character_boundary`
    /// test, because without it the test would pass against a byte-indexing
    /// implementation and prove nothing.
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

    /// A line number that cannot name a line in the block it came from is not
    /// information. It is DROPPED rather than clamped to an invented ceiling.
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
