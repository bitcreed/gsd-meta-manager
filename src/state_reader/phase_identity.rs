//! Phase identity beyond the numeric [`PhaseNum`]: gsd-core's *custom* ids.
//!
//! A project with `phase_naming: "custom"` names its phases by free-form ids
//! (`### Phase PRODUCT-BOUNDARY:`), keeps the owning id of a directory in an
//! optional `.phase-id` marker, and names directories `CCM-PRODUCT-BOUNDARY-slug`
//! (`project_code` `CCM`). This module ports the reader half of that grammar from
//! gsd-core v1.24.0 (`src/phase-id.cts`, `src/phase-locator.cts`) and carries it
//! as one per-snapshot [`IdentityContext`], the way upstream carries its
//! `PhaseDirectoryContext`.
//!
//! **Add alongside, never replace (D-01).** [`PhaseNum`], [`phase_key`] and
//! [`super::phase_num::same_phase`] keep their exact behavior and their ~120
//! call sites. A phase's stored identity stays a `String`: the readers store ONE
//! spelling per phase (the id as the ROADMAP heading declares it), so two ids a
//! reader produced compare correctly with `phase_key` already. Only text that
//! enters from outside the readers (STATE.md, argv, directory names, prose)
//! goes through [`IdentityContext::resolve`] first. For every numeric,
//! decimal and `M-NN` id, and for every project that is not custom,
//! [`IdentityContext::key`] is exactly [`phase_key`] and
//! [`IdentityContext::cmp`] is the [`PhaseNum`] order; a test pins that.
//!
//! **Bracket ids (ADR-612).** Under `phase_id_convention: "bracket"` a phase
//! is `[GSD.02] 05` in a heading and `GSD.02-05-real-work` on disk. Its stored
//! identity (what `RoadmapPhase::number` and every map key hold) is the
//! canonical qualified key `GSD.02-05` ([`qualified_key`]); two spellings of one
//! phase compare equal through [`bracket_key`], which folds the code's case and
//! the padding (`GSD.02-05` = `gsd.02-05` = `GSD.02-5`). The display form
//! `[GSD.02] 05` is produced only by [`display_for`] / [`IdentityContext::display_id`]
//! and is never an identity, a map key, a path or a command argument.
//! Segments are de-padded as text and compared by length then digits, never
//! through an integer parse, so a hostile digit run cannot wrap or panic.
//!
//! **Read-only.** Markers and config are only ever read. Nothing here writes a
//! GSD file, and no function runs `gsd-tools`.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::phase_num::{phase_key, PhaseIdConvention, PhaseNum};

/// The name of the marker file that records the id owning a phase directory
/// (upstream `CUSTOM_PHASE_ID_FILE`, `phase-id.cts:1769`, v1.24.0).
pub const PHASE_ID_MARKER: &str = ".phase-id";

/// The most bytes of a marker read (upstream's cap, D-10).
const MARKER_CAP: u64 = 1024;

/// The phase-naming axis, orthogonal to [`PhaseIdConvention`] (D-02).
///
/// Custom iff `config.json`'s `phase_naming` lower-cases to `custom`, as
/// upstream's `phaseDirectoryContext` folds it (`phase-id.cts:1773-1775`):
/// `"Custom"` counts. Any other value, an absent key or a non-string is
/// [`Self::Sequential`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhaseNaming {
    /// Numeric, decimal and `M-NN` ids only (what every project had before).
    #[default]
    Sequential,
    /// Free-form ids declared by `### Phase <id>:` headings.
    Custom,
}

impl PhaseNaming {
    /// See the type docs.
    pub fn from_config_value(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.to_lowercase() == "custom" => Self::Custom,
            _ => Self::Sequential,
        }
    }
}

/// What `.planning/config.json` says about phase identity: the convention, the
/// naming mode and the project code, read together with one federation rule
/// (see [`super::phase_identity_config`]). Never read from global defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityConfig {
    /// The id convention (`phase_id_convention`).
    pub convention: PhaseIdConvention,
    /// The naming mode (`phase_naming`).
    pub naming: PhaseNaming,
    /// `project_code`, verbatim when it is a non-empty string, else `None`.
    pub project_code: Option<String>,
}

impl IdentityConfig {
    /// The scan mode the ROADMAP parsers read under. **Bracket wins** (D-02):
    /// under the bracket convention custom headings are not read, whatever
    /// `phase_naming` says.
    pub fn scan_mode(&self) -> ScanMode {
        ScanMode {
            convention: self.convention,
            custom: self.naming == PhaseNaming::Custom
                && self.convention != PhaseIdConvention::Bracket,
        }
    }
}

/// Which text a ROADMAP scanner reads as a phase id: the convention (what the
/// numeric token looks like) and whether custom headings are read as well.
///
/// A two-field `Copy` struct rather than a fourth convention variant, so the
/// regex caches stay keyed by [`PhaseIdConvention`] alone and the Legacy and
/// `M-NN` pattern strings stay byte-identical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanMode {
    /// The numeric token convention.
    pub convention: PhaseIdConvention,
    /// Also read `### Phase <custom id>:` headings.
    pub custom: bool,
}

impl From<PhaseIdConvention> for ScanMode {
    fn from(convention: PhaseIdConvention) -> Self {
        ScanMode {
            convention,
            custom: false,
        }
    }
}

/// The per-snapshot identity context: everything equality, ordering, directory
/// ownership and command spelling need to know about a project's phase ids.
/// Resolved once per [`super::parse_project_state`] and stored on
/// `ProjectState::identity`; mirrors upstream's `PhaseDirectoryContext`.
///
/// `declared`, `markers` and the archive fields are filled only for a custom
/// project; for every other project the context is just its [`IdentityConfig`]
/// and every method is the numeric rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityContext {
    /// The config this context was resolved under.
    pub config: IdentityConfig,
    /// The ids the ROADMAP's custom-grammar headings declare, in document order,
    /// de-duplicated by [`custom_fold`]. Includes legacy-shaped ids (`2`), as
    /// upstream's index does, because they take part in ordering.
    pub declared: Vec<String>,
    /// `phases/<dir>/.phase-id` values keyed by the directory's name.
    pub markers: BTreeMap<String, String>,
    /// Every marker value found under the archive roots (`milestones/*/`), in
    /// sorted order. They count toward ordering only.
    pub archive_marker_ids: Vec<String>,
    /// The markers under each archive root, keyed by the root's name then the
    /// directory's name (read once per snapshot, like [`Self::markers`]).
    pub archive_markers: BTreeMap<String, BTreeMap<String, String>>,
    /// The names of `phases/` subdirectories that carry no marker, sorted. The
    /// directory-basename step of [`Self::resolve`] looks queries up here.
    pub unmarked_dirs: Vec<String>,
    /// The active bracket milestone as `CODE.MM` (`GSD.02`), under the bracket
    /// convention only: `project_code` upper-cased plus STATE.md's `milestone:`
    /// major padded to two digits (`v2.0` -> `02`, upstream
    /// `renderBracketPhaseDisplay`'s `milestoneToken`, `phase-id-display.cts:20-47`).
    /// `None` without a project code, or when the STATE milestone does not parse:
    /// a bare bracket token then resolves to nothing (readers abstain).
    pub active_milestone: Option<String>,
}

/// Whether `id` has the legacy numeric shape upstream calls
/// `LEGACY_PHASE_ID_RE`: `^\d+[A-Z]?(?:\.\d+)*(?:-\d+)*$`, case-insensitive
/// (`phase-id.cts:1756`, v1.24.0). `7`, `07.1`, `3-01`, `4a`, `2A-2` are;
/// `AUTH`, `AB-29`, `M-2` are not.
fn is_legacy_shaped(id: &str) -> bool {
    let mut segments = id.split('-');
    let Some(first) = segments.next() else {
        return false;
    };
    let bytes = first.as_bytes();
    let mut i = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if i == 0 {
        return false;
    }
    if bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        i += 1;
    }
    while i < bytes.len() {
        if bytes[i] != b'.' {
            return false;
        }
        let digits = bytes[i + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits == 0 {
            return false;
        }
        i += 1 + digits;
    }
    segments.all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `id` is a custom-shaped phase id: not legacy-shaped and not a
/// bracket display (`[`-led) token. Port of `isCustomPhaseId`
/// (`phase-id.cts:1757-1760`, v1.24.0).
pub fn is_custom_shaped(id: &str) -> bool {
    !is_legacy_shaped(id) && !id.starts_with('[')
}

/// `normalizePhaseName` for one digit-led legacy segment: the leading digit
/// run padded to two, any letter and decimal tail kept (`phase-id.cts:546-569`).
fn normalize_legacy_segment(segment: &str) -> String {
    let digits = segment.bytes().take_while(u8::is_ascii_digit).count();
    format!("{:0>2}{}", &segment[..digits], &segment[digits..])
}

/// The identity fold of a custom project: two spellings of one id fold equal.
/// Port of `recordedPhaseKey` (`phase-id.cts:1763-1767`, v1.24.0): a
/// legacy-shaped id has each `-` segment normalized like `normalizePhaseName`
/// (so `2` and `02` agree, and `2A-2` never aliases `2A`), then every id is
/// lower-cased with Unicode `to_lowercase` (upstream `toLowerCase`), so
/// `ÉTAPE-1` and `étape-1` are one id.
pub fn custom_fold(id: &str) -> String {
    if is_legacy_shaped(id) {
        id.split('-')
            .map(normalize_legacy_segment)
            .collect::<Vec<_>>()
            .join("-")
            .to_lowercase()
    } else {
        id.to_lowercase()
    }
}

/// Whether `id` may be read as a custom phase id at all: non-empty, free of the
/// path parts upstream refuses (`/`, `\`, NUL, `..`, `UNSAFE_PHASE_DIRECTORY_PART_RE`,
/// `phase-id.cts:1737`) and free of control and invisible-formatting characters.
///
/// The control/invisible guard is this build's [inferred, T-40-03]: the TUI
/// renders phase ids raw at many sites, so abstaining at the reader is the one
/// guard that covers them all. Upstream reads such ids.
pub fn is_clean_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains("..")
        && !id
            .chars()
            .any(|c| matches!(c, '/' | '\\') || c.is_control())
        && !crate::text::carries_invisible_formatting(id)
}

/// The id a directory's `.phase-id` marker records, or `None` when the
/// directory is unmarked (D-10, T-40-01, T-40-02).
///
/// Port of `phaseDirectoryOptions` (`phase-locator.cts:340-409`, v1.24.0) with
/// this build's hardening: `symlink_metadata` must say *regular file* of at most
/// 1024 bytes (no symlink is followed, a FIFO or directory named `.phase-id` is
/// ignored), then [`super::disk_status::read_text_file`] reads it (non-blocking
/// open, regular-file recheck, size cap; it has a `cfg(not(unix))` twin). The
/// value is trimmed of whitespace and U+FEFF; an empty value, invalid UTF-8, or
/// an id [`is_clean_id`] refuses leaves the directory unmarked.
///
/// A marker removed or replaced between the listing and this read simply reads
/// as no marker for that snapshot.
pub fn read_marker(dir: &Path) -> Option<String> {
    let path = dir.join(PHASE_ID_MARKER);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MARKER_CAP {
        return None;
    }
    let text = super::disk_status::read_text_file(&path).ok()?;
    let id = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    is_clean_id(id).then(|| id.to_string())
}

/// The UTF-8 names of the real (non-symlink) subdirectories of `root`, sorted.
fn sorted_subdirs(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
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

/// `(markers, unmarked directory names)` of one listing root, in sorted
/// directory order.
fn scan_root(root: &Path) -> (BTreeMap<String, String>, Vec<String>) {
    let mut markers = BTreeMap::new();
    let mut unmarked = Vec::new();
    for name in sorted_subdirs(root) {
        match read_marker(&root.join(&name)) {
            Some(id) => {
                markers.insert(name, id);
            }
            None => unmarked.push(name),
        }
    }
    (markers, unmarked)
}

/// Every marker under the subdirectories of `root`, keyed by directory name,
/// read once each in sorted directory order.
pub fn read_markers(root: &Path) -> BTreeMap<String, String> {
    scan_root(root).0
}

// ---------------------------------------------------------------------------
// Bracket ids (ADR-612)
// ---------------------------------------------------------------------------

/// The pieces of a `CODE.MM-PP[.SS]` bracket token, as written.
struct BracketParts<'a> {
    code: &'a str,
    milestone: &'a str,
    phase: &'a str,
    sub: Option<&'a str>,
}

/// `BRACKET_DIR_TOKEN_RE` / `BRACKET_QUALIFIED_KEY_RE` (gsd-core v1.24.0
/// `src/phase-id.cts:295`, `:301-303`): `^CODE.MM-PP[.SS](?:-|$)`, the code
/// `[A-Z][A-Z0-9_]*` (ASCII, case-insensitive), the milestone the canonical
/// width `(?:[1-9]\d{2,}|\d{2})` (`BRACKET_CANONICAL_NUMERIC_SOURCE`, `:150`),
/// the phase digits of any width with at most one `.SS` sub-phase and no letter
/// suffix. The upstream lookahead `(?=-|$)` becomes a consumed `(?:-|$)`; only
/// the groups are read. Groups: 1=code, 2=milestone, 3=the phase token.
fn bracket_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^([A-Za-z][A-Za-z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})-([0-9]+(?:\.[0-9]+)?)(?:-|$)",
        )
        .unwrap()
    })
}

/// A stored (canonical) bracket key, whole string: `CODE.MM-PP[.SS]` with every
/// segment the canonical width. Groups: 1=code, 2=milestone, 3=phase, 4=sub.
fn canonical_key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^([A-Za-z][A-Za-z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})-([1-9][0-9]{2,}|[0-9]{2})(?:\.([1-9][0-9]{2,}|[0-9]{2}))?$",
        )
        .unwrap()
    })
}

fn bracket_parts(text: &str) -> Option<BracketParts<'_>> {
    let caps = bracket_token_re().captures(text)?;
    let token = caps.get(3)?.as_str();
    let (phase, sub) = match token.split_once('.') {
        Some((phase, sub)) => (phase, Some(sub)),
        None => (token, None),
    };
    Some(BracketParts {
        code: caps.get(1)?.as_str(),
        milestone: caps.get(2)?.as_str(),
        phase,
        sub,
    })
}

/// The leading phase token of a directory name under the legacy rule:
/// `^(\d+[A-Z]?(?:\.\d+)*)`, case-insensitive, as written. `None` when the name
/// does not start with a digit. `owner_items::scan::dir_token` calls it and gives the
/// whole name instead of `None`.
pub(crate) fn legacy_dir_token(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut end = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if end == 0 {
        return None;
    }
    if bytes.get(end).is_some_and(u8::is_ascii_alphabetic) {
        end += 1;
    }
    while bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    Some(name[..end].to_string())
}

/// The canonical [`PhaseNum`] spelling of a numeric scope head, `PP[.SS]` (one
/// segment before the decimal tail). Under milestone-prefixed the head may be the
/// whole `M-NN` (`03-01`, from `03-01-02`). `None` for anything else.
fn numeric_scope_phase(head: &str, convention: PhaseIdConvention) -> Option<String> {
    let milestone_prefixed =
        convention == PhaseIdConvention::MilestonePrefixed && head.contains('-');
    let single = !head.contains('-')
        && head
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if !milestone_prefixed && !single {
        return None;
    }
    PhaseNum::parse(head).map(|num| num.to_string())
}

/// Leading zeros stripped as text, never through an integer parse, so a digit
/// run of any length neither wraps nor panics. An all-zero run is `0`.
pub(crate) fn depad(digits: &str) -> &str {
    let stripped = digits.trim_start_matches('0');
    if stripped.is_empty() {
        "0"
    } else {
        stripped
    }
}

/// Order two de-padded digit runs numerically without parsing them: by length,
/// then by text.
fn cmp_digits(a: &str, b: &str) -> Ordering {
    let (a, b) = (depad(a), depad(b));
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Whether `s` is one canonical bracket numeric segment: `^(?:[1-9]\d{2,}|\d{2})$`
/// (two digits, or three or more with no leading zero; upstream's `pad2` output).
fn is_canonical_segment(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
        && match s.len() {
            0 | 1 => false,
            2 => true,
            _ => !s.starts_with('0'),
        }
}

/// The padded canonical spelling of a digit run: zeros stripped, then padded to
/// two (`5` -> `05`, `105` -> `105`, `0` -> `00`).
pub(crate) fn canonical_pad(digits: &str) -> String {
    format!("{:0>2}", depad(digits))
}

/// The canonical spelling of a `PP[.SS]` token: every digit run through [`canonical_pad`]
/// (`5.3` -> `05.03`).
fn canonical_token(token: &str) -> String {
    token
        .split('.')
        .map(canonical_pad)
        .collect::<Vec<_>>()
        .join(".")
}

/// Whether `code` is a project code: an ASCII letter, then letters, digits and `_`.
fn is_project_code(code: &str) -> bool {
    code.starts_with(|c: char| c.is_ascii_alphabetic())
        && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The comparison key of a bracket id or directory name: the code upper-cased,
/// the milestone, phase and sub-phase de-padded, so `GSD.02-05-real-work`,
/// `gsd.02-5` and `GSD.02-05` share `GSD.2-5`. Port of `bracketQualifiedKey`
/// (`src/phase-id.cts:1672-1683`, v1.24.0), which gives `None` for an
/// unqualified or malformed id (`05`, `GSD.2-05-x`, `GSD.02-12A-x`,
/// `GSD.002-01`, `GSD.02-05.03.07`).
///
/// Unlike upstream, a digit run past `Number.MAX_SAFE_INTEGER` still gets a key
/// (it is de-padded as text), so two hostile ids neither collide nor panic.
/// The key is for equality and ordering only; it is not itself a stored id.
pub fn bracket_key(s: &str) -> Option<String> {
    let parts = bracket_parts(s)?;
    let mut key = format!(
        "{}.{}-{}",
        parts.code.to_ascii_uppercase(),
        depad(parts.milestone),
        depad(parts.phase)
    );
    if let Some(sub) = parts.sub {
        key.push('.');
        key.push_str(depad(sub));
    }
    Some(key)
}

/// The phase token (`PP` or `PP.SS`, as written) of a bracket directory name:
/// group 1 of `BRACKET_DIR_TOKEN_RE` (`src/phase-id.cts:295`, v1.24.0). `None`
/// for a name that is not a bracket directory (`GSD.2-05-x`, `GSD.02-12A-x`,
/// `GSD.002-01`, `GSD.02-05.03.07-x`, `05-real-work`).
pub fn bracket_dir_token(dir: &str) -> Option<String> {
    let caps = bracket_token_re().captures(dir)?;
    Some(caps.get(3)?.as_str().to_string())
}

/// The canonical stored spelling `CODE.MM-PP[.SS]` of a phase: the code
/// upper-cased, every segment as written. `None` unless the code is a project
/// code and the milestone, the phase and the optional sub-phase are all
/// canonical ([`is_canonical_segment`]), so a qualified key is only ever built
/// from canonical segments (an unpadded `[GSD.2] 5:` is no bracket id).
pub fn qualified_key(code: &str, milestone: &str, token: &str) -> Option<String> {
    if !is_project_code(code) || !is_canonical_segment(milestone) {
        return None;
    }
    let mut segments = token.split('.');
    let phase = segments.next()?;
    let sub = segments.next();
    if segments.next().is_some() || !is_canonical_segment(phase) {
        return None;
    }
    if sub.is_some_and(|sub| !is_canonical_segment(sub)) {
        return None;
    }
    let mut key = format!("{}.{milestone}-{phase}", code.to_ascii_uppercase());
    if let Some(sub) = sub {
        key.push('.');
        key.push_str(sub);
    }
    Some(key)
}

/// The `[CODE.MM]` display form's `(CODE.MM, PP[.SS])` of a canonical stored
/// key, code upper-cased; `None` for anything that is not a canonical key.
pub(crate) fn split_canonical(id: &str) -> Option<(String, String)> {
    let caps = canonical_key_re().captures(id.trim())?;
    let code = caps.get(1)?.as_str().to_ascii_uppercase();
    let milestone = caps.get(2)?.as_str();
    let mut token = caps.get(3)?.as_str().to_string();
    if let Some(sub) = caps.get(4) {
        token.push('.');
        token.push_str(sub.as_str());
    }
    Some((format!("{code}.{milestone}"), token))
}

/// The display form of a bracket phase id: `[GSD.02] 05`, `[GSD.02] 05.03`,
/// rendered from the canonical (upper-cased) key. Port of `renderPhaseId`'s
/// display branch (`src/phase-id-display.cts:48-63`, v1.24.0). `None` unless the
/// convention is [`PhaseIdConvention::Bracket`] and `id` is a canonical key.
///
/// **Display only (T-40-06).** The result holds brackets and a space; it is
/// never an identity, a map key, a path or a command argument.
pub fn display_for(convention: PhaseIdConvention, id: &str) -> Option<String> {
    if convention != PhaseIdConvention::Bracket {
        return None;
    }
    let (milestone, token) = split_canonical(id)?;
    Some(format!("[{milestone}] {token}"))
}

/// The active bracket milestone `CODE.MM` from `project_code` and STATE.md's
/// `milestone:` (see [`IdentityContext::active_milestone`]). The milestone is
/// read whole as upstream's `milestoneToken` does: an optional `v`, one or two
/// dot-separated digit runs, the first padded to two digits; anything else
/// (`v2.0 Foundation`, `next`) is no milestone.
fn active_bracket_milestone(project_code: Option<&str>, state_milestone: &str) -> Option<String> {
    let code = project_code?.trim();
    if !is_project_code(code) {
        return None;
    }
    let raw = state_milestone.trim();
    let raw = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
    let mut parts = raw.split('.');
    let major = parts.next()?;
    let minor = parts.next();
    if parts.next().is_some()
        || major.is_empty()
        || !major.bytes().all(|b| b.is_ascii_digit())
        || minor.is_some_and(|m| m.is_empty() || !m.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!(
        "{}.{}",
        code.to_ascii_uppercase(),
        canonical_pad(major)
    ))
}

/// The sort rank of an id under the bracket convention
/// ([`IdentityContext::cmp`]). Variants order as declared: numeric ids of a
/// project with no active milestone, then every milestone-scoped id, then text.
/// One total order for every pair, so `sort_by` over a mixed list is sound.
#[derive(Debug)]
enum BracketRank<'a> {
    /// A numeric id while no milestone is active: the [`PhaseNum`] order.
    Numeric(PhaseNum),
    /// A qualified key, or a numeric id read as a phase of the active
    /// milestone: by milestone ([`cmp_digits`]), then token ([`cmp_token`]),
    /// then the upper-cased code.
    Milestone {
        milestone: &'a str,
        token: String,
        code: String,
    },
    /// Anything else, by its trimmed text.
    Text(&'a str),
}

impl BracketRank<'_> {
    fn class(&self) -> u8 {
        match self {
            BracketRank::Numeric(_) => 0,
            BracketRank::Milestone { .. } => 1,
            BracketRank::Text(_) => 2,
        }
    }

    fn order(&self, other: &Self) -> Ordering {
        match (self, other) {
            (BracketRank::Numeric(x), BracketRank::Numeric(y)) => x.cmp(y),
            (
                BracketRank::Milestone {
                    milestone: m1,
                    token: t1,
                    code: c1,
                },
                BracketRank::Milestone {
                    milestone: m2,
                    token: t2,
                    code: c2,
                },
            ) => cmp_digits(m1, m2)
                .then_with(|| cmp_token(t1, t2))
                .then_with(|| c1.cmp(c2)),
            (BracketRank::Text(x), BracketRank::Text(y)) => x.cmp(y),
            _ => self.class().cmp(&other.class()),
        }
    }
}

/// Order two phase tokens of one milestone: the [`PhaseNum`] order when both
/// parse (so the numeric rule is unchanged), a parsable token ahead of one that
/// does not, and two unparsable ones (a digit run too long for [`PhaseNum`],
/// only ever a bracket key's `PP[.SS]`) by their digit runs without an integer
/// parse (T-40-07).
fn cmp_token(a: &str, b: &str) -> Ordering {
    match (PhaseNum::parse(a), PhaseNum::parse(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => {
            let split = |t: &'_ str| -> (String, Option<String>) {
                match t.split_once('.') {
                    Some((phase, sub)) => (phase.to_string(), Some(sub.to_string())),
                    None => (t.to_string(), None),
                }
            };
            let ((pa, sa), (pb, sb)) = (split(a), split(b));
            cmp_digits(&pa, &pb).then_with(|| match (sa, sb) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(x), Some(y)) => cmp_digits(&x, &y),
            })
        }
    }
}

/// Whether `id` is a backlog sentinel under the bracket convention. Port of
/// `isSentinelPhaseId(x, 'bracket')` (`src/phase-id.cts:968-1010`, v1.24.0):
///
/// - a **tagged** id (`GSD.00-02`, `GSD.999-01`, `gsd.999-07`) is a sentinel iff
///   its milestone integer is `0` (backlog) or `999` (icebox), the code folded
///   to upper case first (`foldBracketId`). The milestone is compared as de-padded
///   text, never through a fixed-width integer parse (T-40-07);
/// - an **untagged** id (`999.1`, `0999`, a bare `0`) is a sentinel only when its
///   leading integer is `999`: under the bracket convention milestone `0` is
///   expressed only through a tag, so a bare `0` is a real phase.
///
/// A stored key whose tag is non-canonical (`GSD.002-01`) is not tagged here and
/// reads as the untagged text it is (its leading digits are not a leading
/// integer, so it is no sentinel).
pub fn is_bracket_sentinel(id: &str) -> bool {
    let id = id.trim();
    if let Some(parts) = bracket_parts(id) {
        let milestone = depad(parts.milestone);
        return milestone == "0" || milestone == "999";
    }
    // `stripProjectCodePrefix`: `^[A-Z][A-Z0-9_]*-(?=\d)`, case-insensitive.
    let rest = match id.split_once('-') {
        Some((prefix, rest))
            if prefix.starts_with(|c: char| c.is_ascii_alphabetic())
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                && rest.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            rest
        }
        _ => id,
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    !digits.is_empty() && depad(&digits) == "999"
}

impl IdentityContext {
    /// Resolve the context for one snapshot. `roadmap` is ROADMAP.md's text
    /// (`None` when unreadable); `planning_dir` is the directory holding
    /// `phases/` and `milestones/`. Declared ids and markers are read only when
    /// the project is custom; `state_milestone` (STATE.md's `milestone:`) names
    /// the active milestone of a bracket project ([`Self::active_milestone`]).
    pub fn build(
        config: IdentityConfig,
        roadmap: Option<&str>,
        planning_dir: &Path,
        state_milestone: &str,
    ) -> Self {
        let mut ctx = IdentityContext {
            config,
            ..Default::default()
        };
        if ctx.is_bracket() {
            ctx.active_milestone =
                active_bracket_milestone(ctx.config.project_code.as_deref(), state_milestone);
        }
        if !ctx.is_custom() {
            return ctx;
        }
        if let Some(content) = roadmap {
            ctx.declared = super::roadmap_md::custom_heading_ids(content);
        }
        let (markers, unmarked) = scan_root(&planning_dir.join("phases"));
        ctx.markers = markers;
        ctx.unmarked_dirs = unmarked;
        if let Ok(entries) = std::fs::read_dir(planning_dir.join("milestones")) {
            let mut roots: Vec<(String, std::path::PathBuf)> = entries
                .flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .filter_map(|e| {
                    e.file_name()
                        .to_str()
                        .map(|name| (name.to_string(), e.path()))
                })
                .collect();
            roots.sort();
            for (name, path) in roots {
                let found = read_markers(&path);
                if !found.is_empty() {
                    ctx.archive_markers.insert(name, found);
                }
            }
        }
        for found in ctx.archive_markers.values() {
            for id in found.values() {
                if !ctx.archive_marker_ids.contains(id) {
                    ctx.archive_marker_ids.push(id.clone());
                }
            }
        }
        ctx
    }

    /// The context of the project in `planning_dir`, resolved from its files:
    /// for a consumer that holds no [`super::ProjectState`]. Reads the config
    /// always; STATE for a bracket project (its active milestone); ROADMAP,
    /// STATE and the marker directories only for a custom project.
    pub fn load(planning_dir: &Path) -> Self {
        let config = super::phase_identity_config(planning_dir);
        let bracket = config.convention == PhaseIdConvention::Bracket;
        if config.naming != PhaseNaming::Custom && !bracket {
            return IdentityContext {
                config,
                ..Default::default()
            };
        }
        let roadmap = if bracket {
            None
        } else {
            super::disk_status::read_document(planning_dir.join("ROADMAP.md")).ok()
        };
        let milestone = super::disk_status::read_document(planning_dir.join("STATE.md"))
            .ok()
            .and_then(
                |content| match super::state_md::read_frontmatter(&content) {
                    super::state_md::FrontmatterOutcome::Parsed(fm) => Some(fm.milestone),
                    super::state_md::FrontmatterOutcome::Recovered { frontmatter, .. } => {
                        Some(frontmatter.milestone)
                    }
                    _ => None,
                },
            )
            .unwrap_or_default();
        Self::build(config, roadmap.as_deref(), planning_dir, &milestone)
    }

    /// Whether ids are read under custom naming (and so every custom path runs).
    /// **Bracket wins** (D-02): under the bracket convention every custom path is
    /// skipped, as upstream skips them (`phase-id.cts:2045-2074`, `:2173`), so a
    /// bracket project that also says `phase_naming: "custom"` is not custom.
    pub fn is_custom(&self) -> bool {
        self.config.naming == PhaseNaming::Custom && !self.is_bracket()
    }

    /// Whether ids are read under the bracket convention (ADR-612).
    pub fn is_bracket(&self) -> bool {
        self.config.convention == PhaseIdConvention::Bracket
    }

    /// Whether ids are read under the milestone-prefixed convention, where `03-01` is
    /// a whole phase and `03-01-02` its plan 2.
    pub fn is_milestone_prefixed(&self) -> bool {
        self.config.convention == PhaseIdConvention::MilestonePrefixed
    }

    /// The `[CODE.MM] PP[.SS]` display form of a bracket phase id, rendered from
    /// its canonical (upper-cased) key; `None` outside a bracket project and for
    /// a non-canonical id. Display only: see [`display_for`].
    pub fn display_id(&self, id: &str) -> Option<String> {
        display_for(self.config.convention, id)
    }

    /// Whether a label draws `id` as a phase number behind `P` (`P5`, `P07.1`).
    /// False for a bracket project's id that has a display form and for a custom
    /// project's id that is not legacy-shaped (`AUTH`, `PRODUCT-PRICING`); true
    /// for every other id, so a numeric project's labels never change and a
    /// legacy-shaped id declared in a custom project still reads `P2` (quick
    /// 261201-nhc, phase-40 UAT test 14). Display only, never an identity, key,
    /// path or command argument.
    pub fn is_numbered(&self, id: &str) -> bool {
        if self.is_bracket() {
            return self.display_id(id).is_none();
        }
        if self.is_custom() {
            return is_legacy_shaped(id);
        }
        true
    }

    /// The label form of a phase id: `P` followed by the id when it is a phase
    /// number ([`Self::is_numbered`]), else the project's own form bare
    /// (`AUTH`, `[GSD.02] 05`). Unescaped, like [`Self::display_id`], so callers
    /// keep escaping it. Display only, never an identity, key, path or command
    /// argument (quick 261201-nhc, T-40-06).
    pub fn phase_label(&self, id: &str) -> String {
        if self.is_numbered(id) {
            format!("P{id}")
        } else {
            self.display_id(id).unwrap_or_else(|| id.to_string())
        }
    }

    /// The comparison key of the bracket phase `query` names, folded and de-padded
    /// ([`bracket_key`]): a qualified query (`GSD.02-05`, `gsd.02-5`) as itself, a
    /// bare token (`5`, `05`, `05.03`) qualified with the active milestone. `None` outside a bracket project, for a display-form or
    /// malformed query, and for a bare token when there is no active milestone.
    pub fn bracket_query_key(&self, query: &str) -> Option<String> {
        self.resolve_bracket(query)
            .and_then(|resolved| bracket_key(&resolved))
    }

    /// The bare `PP[.SS]` token a bracket query reads in the migration window: a
    /// bare query as written, a qualified one only when it names the active
    /// milestone (a phase of any other milestone has no unqualified spelling).
    /// `None` for a display-form query.
    pub fn bracket_bare_token(&self, query: &str) -> Option<String> {
        let query = query.trim();
        if query.is_empty() || query.starts_with('[') {
            return None;
        }
        match bracket_parts(query) {
            Some(parts) => {
                let milestone = format!("{}.{}", parts.code.to_ascii_uppercase(), parts.milestone);
                (self.active_milestone.as_deref() == Some(milestone.as_str())).then(|| match parts
                    .sub
                {
                    Some(sub) => format!("{}.{sub}", parts.phase),
                    None => parts.phase.to_string(),
                })
            }
            None => Some(query.to_string()),
        }
    }

    /// The canonical qualified spelling of the bracket phase `query` names: a
    /// qualified query with its phase segments padded canonically, a bare
    /// `PP[.SS]` token qualified with [`Self::active_milestone`].
    fn resolve_bracket(&self, query: &str) -> Option<String> {
        let query = query.trim();
        if query.is_empty() || query.starts_with('[') {
            return None;
        }
        if let Some(caps) = bracket_token_re().captures(query) {
            return Some(format!(
                "{}.{}-{}",
                caps[1].to_ascii_uppercase(),
                &caps[2],
                canonical_token(&caps[3])
            ));
        }
        // A bare token: digits, at most one sub-phase level, no letter suffix.
        let mut segments = query.split('.');
        let phase = segments.next()?;
        let sub = segments.next();
        if segments.next().is_some()
            || phase.is_empty()
            || !phase.bytes().all(|b| b.is_ascii_digit())
            || sub.is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let active = self.active_milestone.as_deref()?;
        Some(format!("{active}-{}", canonical_token(query)))
    }

    /// The declared ids and the phases-root marker values: upstream's `ids`
    /// set (`customIdentityIndex`, `phase-id.cts:1810`), deduplicated exactly.
    fn ids(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for id in self
            .declared
            .iter()
            .map(String::as_str)
            .chain(self.markers.values().map(String::as_str))
        {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// `query` without a leading `{project_code}-` (compared case-insensitively,
    /// upstream `customPhaseQuery` `phase-id.cts:1859-1860`).
    pub(crate) fn strip_code_prefix<'a>(&self, query: &'a str) -> &'a str {
        let Some(code) = self
            .config
            .project_code
            .as_deref()
            .filter(|c| !c.is_empty())
        else {
            return query;
        };
        let prefix = format!("{code}-");
        match query.get(..prefix.len()) {
            Some(head) if head.to_lowercase() == prefix.to_lowercase() => &query[prefix.len()..],
            _ => query,
        }
    }

    /// The candidate bodies of a directory name, stripped form first
    /// (`customDirectoryBodies`, `phase-id.cts:1896-1903`). The strip is
    /// case-sensitive, as upstream's `startsWith`.
    fn dir_bodies<'a>(&self, dir: &'a str) -> Vec<&'a str> {
        let mut bodies = vec![dir];
        if let Some(code) = self
            .config
            .project_code
            .as_deref()
            .filter(|c| !c.is_empty())
        {
            let prefix = format!("{code}-");
            if let Some(rest) = dir.strip_prefix(&prefix) {
                bodies.insert(0, rest);
            }
        }
        bodies
    }

    /// The ids that can own an unmarked directory by prefix, longest first
    /// (`customIdentityIndex.prefixes`, `phase-id.cts:1816-1818`; the sort is
    /// stable, so equal lengths keep declared order).
    fn prefix_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self
            .ids()
            .into_iter()
            .filter(|id| !id.contains("..") && !id.contains(['/', '\\', '\0']))
            .collect();
        ids.sort_by_key(|id| std::cmp::Reverse(id.encode_utf16().count()));
        ids
    }

    /// The id owning a directory of `phases/`, by its marker when it has one,
    /// else by the longest declared id that prefixes its name. See
    /// [`Self::dir_owner_marked`].
    pub fn dir_owner(&self, dir_name: &str) -> Option<String> {
        self.dir_owner_marked(dir_name, self.markers.get(dir_name).map(String::as_str))
    }

    /// The owner of directory `dir_name` whose marker (read by the caller, for a
    /// directory outside `phases/` such as an archived one) is `marker`.
    /// Port of `customDirectoryOwner` (`phase-id.cts:1906-1929`, v1.24.0):
    ///
    /// - **marked**: the marker id owns the directory only if some body (the
    ///   `{project_code}-`-stripped name, then the raw name) starts with
    ///   `{id}-` or, for a legacy-shaped id, `{normalized id}-`. A marker never
    ///   claims a directory whose name does not carry its id (a marker is a
    ///   disambiguator, not a rename);
    /// - **unmarked**: the longest declared (or marker) id whose `{id}-`
    ///   prefixes a body.
    ///
    /// `None` outside custom naming.
    pub fn dir_owner_marked(&self, dir_name: &str, marker: Option<&str>) -> Option<String> {
        if !self.is_custom() {
            return None;
        }
        let bodies = self.dir_bodies(dir_name);
        if let Some(id) = marker {
            if !is_clean_id(id) {
                return None;
            }
            let mut prefixes = vec![format!("{id}-")];
            if is_legacy_shaped(id) {
                prefixes.push(format!(
                    "{}-",
                    super::disk_status::upstream_normalize_phase_name(id)
                ));
            }
            let owned = prefixes
                .iter()
                .any(|prefix| bodies.iter().any(|body| body.starts_with(prefix.as_str())));
            return owned.then(|| id.to_string());
        }
        for body in &bodies {
            for id in self.prefix_ids() {
                if body.starts_with(&format!("{id}-")) {
                    return Some(id.to_string());
                }
            }
        }
        None
    }

    /// The declared (or marker) spelling of the phase `query` names, or `None`.
    ///
    /// Port of `customPhaseQuery` (`phase-id.cts:1855-1893`, v1.24.0) for a
    /// custom project: strip a case-insensitive leading `{project_code}-`; take
    /// an exact declared or marker id; else the unique declared id with an equal
    /// [`custom_fold`] (two or more is ambiguous: `None`); else the owner of a
    /// directory whose basename is `query`; else, for a numeric query, the
    /// declared id with the same [`phase_key`]. Always `None` outside custom
    /// naming and for a `[`-led or path-unsafe query. A numeric query that no
    /// heading declares stays numeric (`None`).
    ///
    /// **Under the bracket convention** it is the canonical qualified spelling
    /// (`GSD.02-05`): a qualified query as itself with its phase padded, a bare
    /// token (`5`, `05`, `05.03`) qualified with the active milestone. A
    /// display-form (`[GSD.02] 05`) or malformed query, and a bare token without
    /// an active milestone, resolve to `None`.
    pub fn resolve(&self, query: &str) -> Option<String> {
        if self.is_bracket() {
            return self.resolve_bracket(query);
        }
        if !self.is_custom() {
            return None;
        }
        let query = query.trim();
        if query.is_empty() || query.starts_with('[') || !is_clean_id(query) {
            return None;
        }
        let body = self.strip_code_prefix(query);
        let ids = self.ids();
        for candidate in [query, body] {
            if let Some(id) = ids.iter().find(|id| **id == candidate) {
                return Some((*id).to_string());
            }
        }
        let want = custom_fold(body);
        let aliases: Vec<&&str> = ids.iter().filter(|id| custom_fold(id) == want).collect();
        match aliases.as_slice() {
            [one] => return Some((**one).to_string()),
            [] => {}
            _ => return None,
        }
        // A complete directory basename names the directory's owner.
        if self.markers.contains_key(query) || self.unmarked_dirs.iter().any(|d| d == query) {
            if let Some(owner) = self.dir_owner(query) {
                return Some(owner);
            }
        }
        if PhaseNum::parse(body).is_some() {
            let key = phase_key(body);
            return ids
                .iter()
                .find(|id| phase_key(id) == key)
                .map(|id| (*id).to_string());
        }
        None
    }

    /// The identity key two spellings of one phase share. For a numeric id
    /// (`07.1` -> `7.1`) and for every project that is not custom this is exactly
    /// [`phase_key`]; for a custom id it is the [`custom_fold`] of the declared
    /// spelling [`Self::resolve`] finds (or of the text itself).
    pub fn key(&self, id: &str) -> String {
        if self.is_bracket() {
            // A qualified bracket id folds case and padding ([`bracket_key`]);
            // every other id (a legacy numeric one in the migration window, a
            // display form, text) keeps [`phase_key`]. The folded key carries a
            // NUL prefix, so no written id (`GSD.2-5`, which is malformed and
            // names nothing, T-40-06) can ever equal the key of a real one.
            return match bracket_key(id.trim()) {
                Some(folded) => format!("\u{0}{folded}"),
                None => phase_key(id),
            };
        }
        if !self.is_custom() {
            return phase_key(id);
        }
        let text = id.trim();
        let resolved = self.resolve(text);
        let text = resolved.as_deref().unwrap_or(text);
        if PhaseNum::parse(text).is_some() {
            phase_key(text)
        } else {
            custom_fold(text)
        }
    }

    /// Whether two written ids name the same phase: [`super::phase_num::same_phase`]
    /// for every non-custom project, the folded declared id for a custom one.
    pub fn same(&self, a: &str, b: &str) -> bool {
        self.key(a) == self.key(b)
    }

    /// The spelling to put on a command line for the phase `id`.
    ///
    /// A numeric id is returned unchanged. A custom id is returned as the
    /// declared spelling, verbatim, only when every character is in
    /// `[A-Za-z0-9._-]` ([`crate::text::is_identity_char`]) and it does not
    /// start with `-`; otherwise `None`, and a caller must not launch a command
    /// (D-12, D-13, T-40-04: no quoting is invented).
    ///
    /// **Under the bracket convention** a canonical key in the active milestone
    /// is spelled by its bare token as written (`GSD.02-05` -> `05`,
    /// `GSD.02-05.03` -> `05.03`, byte-equal to what gsd-core prints), a canonical
    /// key of any other milestone by the key itself (`GSD.01-05`), and a legacy
    /// numeric id (the migration window) as it is. A sentinel, a display form
    /// (`[GSD.02] 05`) and anything malformed get `None`: the display form never
    /// reaches a command line (D-12, T-40-06).
    pub fn command_spelling(&self, id: &str) -> Option<String> {
        if self.is_bracket() {
            let id = id.trim();
            if self.is_sentinel(id) {
                return None;
            }
            if let Some((milestone, token)) = split_canonical(id) {
                let spelled = if self.active_milestone.as_deref() == Some(milestone.as_str()) {
                    token
                } else {
                    let (code, mm) = milestone.split_once('.')?;
                    format!("{code}.{mm}-{token}")
                };
                return Some(spelled);
            }
            return PhaseNum::parse(id).map(|_| id.to_string());
        }
        if PhaseNum::parse(id).is_some() || !self.is_custom() {
            return Some(id.to_string());
        }
        let declared = self.resolve(id).unwrap_or_else(|| id.trim().to_string());
        let safe = !declared.is_empty()
            && !declared.starts_with('-')
            && declared.chars().all(crate::text::is_identity_char);
        safe.then_some(declared)
    }

    /// Whether `id` is exactly a declared or marker id (not an alias of one).
    pub fn is_declared(&self, id: &str) -> bool {
        self.is_custom() && self.ids().contains(&id)
    }

    /// The ids in declared order for ordering: the ROADMAP's headings, then the
    /// archive markers, then the `phases/` markers (each in sorted directory
    /// order, the deterministic reading of upstream's unspecified readdir order,
    /// [inferred, D-05]).
    fn order_ids(&self) -> impl Iterator<Item = &str> {
        self.declared
            .iter()
            .chain(self.archive_marker_ids.iter())
            .chain(self.markers.values())
            .map(String::as_str)
    }

    /// Whether declared order applies: some declared id is custom-shaped, or any
    /// marker exists (`customIdentityIndex.hasCustom`, `phase-id.cts:1815`). A
    /// project with only numeric ids and no marker keeps the numeric order.
    fn has_custom_order(&self) -> bool {
        self.is_custom()
            && (self.declared.iter().any(|id| is_custom_shaped(id))
                || !self.markers.is_empty()
                || !self.archive_marker_ids.is_empty())
    }

    /// The declared position of `id` under the [`custom_fold`], when it has one.
    fn position(&self, id: &str) -> Option<usize> {
        let fold = custom_fold(id);
        self.order_ids()
            .position(|candidate| custom_fold(candidate) == fold)
    }

    /// Order two phase ids, a total preorder fit for `sort_by`.
    ///
    /// Port of `comparePhaseNum` (`phase-id.cts:1093-1163`, v1.24.0). When the
    /// project declares a custom id or has any marker, an id sorts by its
    /// declared position (ROADMAP heading order, then archive-marker ids, then
    /// marker-only ids in sorted directory order) and ahead of every undeclared
    /// one; two spellings of one id compare `Equal`. Undeclared ids, and every id
    /// of any other project, order as [`PhaseNum`] does (`7 < 7.1 < 7.10 < 8`,
    /// `3-01` after `3.1`), a non-numeric id after every numeric one, and two
    /// non-numeric ids by their trimmed text.
    ///
    /// **Bracket keys** order by (milestone, phase, sub-phase) numerically
    /// ([`cmp_digits`]: by length, then text, so no integer parse can wrap):
    /// `GSD.01-99 < GSD.02-05 < GSD.02-05.03 < GSD.02-10 < GSD.100-01`. A bracket
    /// key against a numeric id orders the numeric id as a phase of the active
    /// milestone (the migration window: `09` after `GSD.02-05`, before
    /// `GSD.02-10`; [inferred, D-05]). Every pair of a bracket project ranks
    /// through one total order, [`BracketRank`]: with no active milestone the
    /// numeric ids sort ahead of every milestone-scoped id, and an id that is
    /// neither sorts last by its text.
    pub fn cmp(&self, a: &str, b: &str) -> Ordering {
        if self.is_bracket() {
            // Every pair ranks through one total order (WR-01 of the phase-40
            // review): mixing the bracket rule for some pairs with the numeric
            // rule for others made `GSD.01-05 < 09 < 12A < GSD.01-05` a cycle.
            // Two numeric ids and two other ids keep the order they had.
            return self.bracket_rank(a).order(&self.bracket_rank(b));
        }
        if self.has_custom_order() {
            let identity = |text: &str| {
                self.resolve(text)
                    .unwrap_or_else(|| text.trim().to_string())
            };
            let (first, second) = (identity(a), identity(b));
            match (self.position(&first), self.position(&second)) {
                (Some(left), Some(right)) => return left.cmp(&right),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => {}
            }
        }
        match (PhaseNum::parse(a), PhaseNum::parse(b)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.trim().cmp(b.trim()),
        }
    }

    /// Where `id` sorts under the bracket convention: a qualified key by its
    /// (milestone, phase, sub-phase); a numeric id (`09`, `9.1`, `9.1.2`: the
    /// migration window) as a phase of the active milestone [inferred, D-05], or,
    /// with no active milestone, by the numeric rule ahead of every key; anything
    /// else last, by its text. See [`BracketRank`].
    ///
    /// Upstream sorts a mixed list with `localeCompare`, which is not a
    /// meaningful order; reading a legacy-numbered phase as a phase of the
    /// milestone the project is in is the one reading the migration window
    /// supports (`roadmap upgrade` relabels the active milestone's phases).
    fn bracket_rank<'a>(&'a self, id: &'a str) -> BracketRank<'a> {
        let id = id.trim();
        if let Some(parts) = bracket_parts(id) {
            let token = match parts.sub {
                Some(sub) => format!("{}.{sub}", parts.phase),
                None => parts.phase.to_string(),
            };
            return BracketRank::Milestone {
                milestone: parts.milestone,
                token,
                code: parts.code.to_ascii_uppercase(),
            };
        }
        let Some(num) = PhaseNum::parse(id) else {
            return BracketRank::Text(id);
        };
        match self
            .active_milestone
            .as_deref()
            .and_then(|active| active.split_once('.'))
        {
            Some((code, milestone)) => BracketRank::Milestone {
                milestone,
                token: id.to_string(),
                code: code.to_string(),
            },
            None => BracketRank::Numeric(num),
        }
    }

    /// Whether `id` is a backlog sentinel. A legacy-shaped id follows the
    /// numeric rule (`0`, `999`, `999.x`, `M-0`), exactly as today; a custom id
    /// of a custom project is never a sentinel (D-06). **Under the bracket
    /// convention** the rule is [`is_bracket_sentinel`] (milestone `00` and `999`
    /// of a tagged id, a leading `999` of an untagged one), so a sentinel key
    /// gets no command spelling and is left out of phases, progress and counts.
    pub fn is_sentinel(&self, id: &str) -> bool {
        if self.is_bracket() {
            return is_bracket_sentinel(id);
        }
        if self.is_custom() && is_custom_shaped(id.trim()) {
            return false;
        }
        super::roadmap_md::is_sentinel_phase(id.trim())
    }

    /// The phase a directory of `phases/` (or an archive root) belongs to: **the
    /// one shared directory-to-phase helper** every consumer outside the state
    /// reader uses instead of re-deriving an id from a directory name (D-15). It
    /// reads only the name; `None` means the name carries no phase id and the
    /// caller abstains.
    ///
    /// - **Legacy** (and a custom project's non-custom names): exactly the token
    ///   `owner_items::scan::dir_token` returns, `^(\d+[A-Z]?(?:\.\d+)*)`, as
    ///   written (`07.1-alpha` is `07.1`, `03-01-alpha` is `03`), and `None` for a
    ///   name with no leading digit. The configured project code is stripped first,
    ///   in either letter case (`XR-03-demo` is `03`); any other prefix is part of
    ///   the name (`AB-29-x` is `None`). A custom project strips nothing here:
    ///   there the code names a directory whose id nobody declared.
    /// - **Milestone-prefixed**: the whole `M-NN` token upstream's
    ///   `extractPhaseToken` reads (`03-01-alpha` is `03-01`, `03-alpha` is `03`,
    ///   `14-2026-photos` is `14`: a continuation of three or more digits is a slug
    ///   word, #2232), after an optional project-code prefix. This is the rule
    ///   `phase_dir_matches` uses, and it fixes the five places that read
    ///   `03-01-alpha` as phase `3`.
    /// - **Custom**: the id [`Self::dir_owner`] finds (the marker, else the longest
    ///   declared prefix: `CCM-AUTH-login` is `AUTH`); a name no id owns falls to
    ///   the numeric rule.
    /// - **Bracket**: the canonical qualified key of a bracket directory
    ///   (`GSD.02-05-real-work` is `GSD.02-05`, `GSD.02-05.03-sub` is
    ///   `GSD.02-05.03`; the phase segments are padded canonically, as
    ///   [`bracket_key`] folds them); a malformed one (`GSD.2-07-bad`,
    ///   `GSD.02-12A-x`) is `None`; a legacy-named directory in the migration
    ///   window (`12-legacy`) is its numeric token.
    ///
    /// Consumed by 40-04 (owner items, browser) and 40-05 (agents, worktrees).
    pub fn dir_phase_id(&self, dir_name: &str) -> Option<String> {
        if self.is_bracket() {
            return match bracket_token_re().captures(dir_name) {
                Some(caps) => qualified_key(&caps[1], &caps[2], &canonical_token(&caps[3])),
                None => legacy_dir_token(dir_name),
            };
        }
        if self.is_custom() {
            if let Some(owner) = self.dir_owner(dir_name) {
                return Some(owner);
            }
        }
        match self.config.convention {
            PhaseIdConvention::MilestonePrefixed => {
                let stripped = super::disk_status::strip_project_code_prefix(dir_name);
                let token = super::disk_status::upstream_dir_token(stripped);
                token
                    .starts_with(|c: char| c.is_ascii_digit())
                    .then_some(token)
            }
            PhaseIdConvention::Legacy | PhaseIdConvention::Bracket => {
                legacy_dir_token(if self.is_custom() {
                    dir_name
                } else {
                    self.strip_code_prefix(dir_name)
                })
            }
        }
    }

    /// The phase and plan a commit scope or plan id names (D-16): `05-01` is
    /// phase `5`, plan `1`. **Best effort that abstains** (`None`) rather than
    /// guess, which is what makes it safe for attribution that is display-only:
    ///
    /// - **numeric** (Legacy; and MilestonePrefixed for the two-part form):
    ///   `PP[.SS]-NN`, the phase as the canonical [`PhaseNum`] spelling
    ///   (`05-01` is (`5`, 1), `07.1-03` is (`7.1`, 3)). Under MilestonePrefixed
    ///   the three-part `03-01-02` is plan 2 of phase `3-01`;
    /// - **custom**: `{id}-NN` for the declared (or marker) id that owns the head,
    ///   exactly (so the longest id wins: `AUTH-2-01` is `AUTH-2`, never `AUTH`),
    ///   also spelled as upstream's `normalizePhaseName` writes it (`SETUP-2`
    ///   writes `02-01`). When two declared ids could own the text (`02-01` in a
    ///   project that declares both `SETUP-2` and `2`) it is **ambiguous: `None`**
    ///   (T-40-19); text no declared id owns is read numerically;
    /// - **bracket**: a qualified `CODE.MM-PP[.SS]-NN` is that phase's key
    ///   (`GSD.01-05-02` is (`GSD.01-05`, 2)); an unqualified `PP[.SS]-NN` is a
    ///   phase of the active milestone (`05-01` is (`GSD.02-05`, 1)), and `None`
    ///   when no milestone is active, because gsd-core always spells scopes and
    ///   plan stems unqualified (a phase of another milestone cannot be told
    ///   from the active one).
    ///
    /// The text must be exactly the id: a slug, a path or a trailing word makes it
    /// `None`. The phase is a reader-validated spelling (`resolve`, `qualified_key`
    /// or a canonical [`PhaseNum`]), never the text itself. Consumed by 40-05
    /// (agent and fixer attribution).
    pub fn plan_scope(&self, text: &str) -> Option<(String, u32)> {
        let text = text.trim();
        let (head, plan) = text.rsplit_once('-')?;
        if plan.is_empty() || !plan.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let plan: u32 = plan.parse().ok()?;
        if self.is_bracket() {
            return self.bracket_scope_phase(head).map(|phase| (phase, plan));
        }
        if self.is_custom() {
            let mut owners: Vec<&str> = Vec::new();
            for id in self.ids() {
                let writes = custom_fold(id) == custom_fold(head)
                    || (is_legacy_shaped(id) || id.contains('-'))
                        && super::disk_status::upstream_normalize_phase_name(id) == head;
                if writes
                    && !owners
                        .iter()
                        .any(|seen| custom_fold(seen) == custom_fold(id))
                {
                    owners.push(id);
                }
            }
            return match owners.as_slice() {
                [one] => Some(((*one).to_string(), plan)),
                [] => numeric_scope_phase(head, self.config.convention).map(|p| (p, plan)),
                _ => None,
            };
        }
        numeric_scope_phase(head, self.config.convention).map(|p| (p, plan))
    }

    /// The qualified key of the bracket phase a scope head (`05`, `05.03`,
    /// `GSD.01-05`) names: see [`Self::plan_scope`].
    fn bracket_scope_phase(&self, head: &str) -> Option<String> {
        // A head is the id and nothing else, and `resolve_bracket` is more lenient: it
        // trims its text, and it reads a directory name, so it would accept a slug.
        if head.trim() != head {
            return None;
        }
        if let Some(caps) = bracket_token_re().captures(head) {
            if caps.get(3)?.end() != head.len() {
                return None;
            }
        }
        self.resolve_bracket(head)
    }

    /// The phase a prose field (STATE.md's `current_phase`, a handoff, a
    /// Deferred Verification cell) names.
    ///
    /// Port of `parsePhaseFromProse` (`phase-id.cts:2248-2263`, v1.24.0). In a
    /// custom project the candidate is the text without a leading `Phase `, cut
    /// at the first space, tab or colon, with one trailing `.` removed; it is the
    /// phase only if [`Self::resolve`] finds it (a declared or recorded id — an
    /// ordinary word such as `complete` is not one). Anything else, and every
    /// non-custom project, reads the numeric rule
    /// ([`super::roadmap_md::extract_phase_id`] under the convention).
    ///
    /// **Under the bracket convention** STATE.md's `current_phase: 05` stays bare
    /// upstream and names a phase of the active milestone: the numeric rule reads
    /// the token and [`Self::resolve`] qualifies it (`05` with active `GSD.02` is
    /// `GSD.02-05`). A token that cannot be qualified (no active milestone) is
    /// returned as the numeric id it is. The display form (`[GSD.02] 05`) is read by
    /// `extract_phase_id` as well.
    pub fn phase_from_prose(&self, text: &str) -> Option<String> {
        if self.is_bracket() {
            let id = super::roadmap_md::extract_phase_id(text, self.config.convention)?;
            return Some(self.resolve_bracket(&id).unwrap_or(id));
        }
        if self.is_custom() {
            let trimmed = text.trim();
            let body = match trimmed.get(..5) {
                Some(head)
                    if head.eq_ignore_ascii_case("phase")
                        && trimmed[5..].starts_with([' ', '\t']) =>
                {
                    trimmed[5..].trim_start_matches([' ', '\t'])
                }
                _ => trimmed,
            };
            let candidate = body.split([' ', '\t', ':']).next().unwrap_or("");
            let candidate = candidate.strip_suffix('.').unwrap_or(candidate);
            if !candidate.is_empty() && PhaseNum::parse(candidate).is_none() {
                if let Some(id) = self.resolve(candidate) {
                    return Some(id);
                }
            }
        }
        super::roadmap_md::extract_phase_id(text, self.config.convention)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn custom_config(code: Option<&str>) -> IdentityConfig {
        IdentityConfig {
            convention: PhaseIdConvention::Legacy,
            naming: PhaseNaming::Custom,
            project_code: code.map(str::to_string),
        }
    }

    #[test]
    fn naming_folds_case_and_defaults_to_sequential() {
        assert_eq!(
            PhaseNaming::from_config_value(Some("custom")),
            PhaseNaming::Custom
        );
        assert_eq!(
            PhaseNaming::from_config_value(Some("Custom")),
            PhaseNaming::Custom
        );
        for other in [None, Some(""), Some("sequential"), Some("customs")] {
            assert_eq!(
                PhaseNaming::from_config_value(other),
                PhaseNaming::Sequential,
                "{other:?}"
            );
        }
    }

    #[test]
    fn legacy_shape_follows_upstream() {
        for legacy in ["7", "07.1", "3-01", "999.2", "4a", "2A-2", "0", "3-1-2"] {
            assert!(is_legacy_shaped(legacy), "{legacy}");
            assert!(!is_custom_shaped(legacy), "{legacy}");
        }
        // `LEGACY_PHASE_ID_RE` has the decimal tail BEFORE the dash segments,
        // so a decimal after one (`03-01.1`) is not legacy-shaped upstream.
        for custom in [
            "AUTH", "AB-29", "M-2", "SETUP-2", "2FA", "1-", "-1", "", "03-01.1",
        ] {
            assert!(!is_legacy_shaped(custom), "{custom:?}");
        }
        assert!(is_custom_shaped("AUTH"));
        assert!(!is_custom_shaped("[GSD.02] 05"));
    }

    #[test]
    fn fold_equates_spellings_of_one_id() {
        assert_eq!(custom_fold("2"), custom_fold("02"));
        assert_eq!(custom_fold("2A-2"), "02a-02");
        assert_ne!(custom_fold("2A-2"), custom_fold("2A"));
        assert_eq!(custom_fold("ÉTAPE-1"), custom_fold("étape-1"));
        assert_eq!(custom_fold("AUTH"), custom_fold("auth"));
    }

    #[test]
    fn a_marker_names_the_directory_that_carries_its_id() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(
            &planning.join("phases/CCM-PRODUCT-BOUNDARY-product-boundary/.phase-id"),
            "PRODUCT-BOUNDARY\n",
        );
        write(&planning.join("phases/CCM-AUTH-login/PLAN.md"), "");
        let roadmap = "### Phase PRODUCT-BOUNDARY: Product boundary\n\n### Phase AUTH: Login\n";
        let ctx = IdentityContext::build(custom_config(Some("CCM")), Some(roadmap), &planning, "");
        assert_eq!(ctx.declared, vec!["PRODUCT-BOUNDARY", "AUTH"]);
        assert_eq!(
            ctx.dir_owner("CCM-PRODUCT-BOUNDARY-product-boundary")
                .as_deref(),
            Some("PRODUCT-BOUNDARY")
        );
        assert_eq!(
            ctx.dir_owner("CCM-AUTH-login").as_deref(),
            Some("AUTH"),
            "an unmarked directory is owned by the heading that prefixes it"
        );
        assert_eq!(ctx.dir_owner("elsewhere"), None);
        assert_eq!(ctx.unmarked_dirs, vec!["CCM-AUTH-login"]);
    }

    #[test]
    fn a_marker_never_claims_a_directory_that_does_not_carry_its_id() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(&planning.join("phases/weird-dir-name/.phase-id"), "AUTH\n");
        let ctx = IdentityContext::build(
            custom_config(Some("CCM")),
            Some("### Phase AUTH: Login\n"),
            &planning,
            "",
        );
        assert_eq!(
            ctx.markers.get("weird-dir-name").map(String::as_str),
            Some("AUTH")
        );
        assert_eq!(ctx.dir_owner("weird-dir-name"), None);
    }

    #[test]
    fn longest_declared_prefix_owns_an_unmarked_directory_and_a_marker_disambiguates() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(
            &planning.join("phases/CCM-AUTH-2-login/AUTH-01-PLAN.md"),
            "",
        );
        let roadmap = "### Phase AUTH: A\n\n### Phase AUTH-2: B\n";
        let unmarked =
            IdentityContext::build(custom_config(Some("CCM")), Some(roadmap), &planning, "");
        assert_eq!(
            unmarked.dir_owner("CCM-AUTH-2-login").as_deref(),
            Some("AUTH-2")
        );
        write(
            &planning.join("phases/CCM-AUTH-2-login/.phase-id"),
            "AUTH\n",
        );
        let marked =
            IdentityContext::build(custom_config(Some("CCM")), Some(roadmap), &planning, "");
        assert_eq!(
            marked.dir_owner("CCM-AUTH-2-login").as_deref(),
            Some("AUTH")
        );
        // No code: `AUTH-login` belongs to `AUTH`.
        let td = TempDir::new().unwrap();
        let bare = IdentityContext::build(
            custom_config(None),
            Some("### Phase AUTH: A\n"),
            &td.path().join(".planning"),
            "",
        );
        assert_eq!(bare.dir_owner("AUTH-login").as_deref(), Some("AUTH"));
    }

    #[test]
    fn queries_resolve_case_and_code_aliases_to_the_declared_id() {
        let ctx = IdentityContext {
            config: custom_config(Some("CCM")),
            declared: vec!["PRODUCT-BOUNDARY".into(), "2".into()],
            ..Default::default()
        };
        for query in [
            "PRODUCT-BOUNDARY",
            "product-boundary",
            "CCM-PRODUCT-BOUNDARY",
        ] {
            assert_eq!(
                ctx.resolve(query).as_deref(),
                Some("PRODUCT-BOUNDARY"),
                "{query}"
            );
        }
        assert_eq!(ctx.resolve("02").as_deref(), Some("2"));
        assert_eq!(
            ctx.resolve("7"),
            None,
            "an undeclared numeric id stays numeric"
        );
        assert_eq!(ctx.resolve("[GSD.02] 05"), None);
        assert_eq!(ctx.resolve("../x"), None);
        assert!(ctx.same("product-boundary", "CCM-PRODUCT-BOUNDARY"));
        assert!(ctx.same("2", "02"));
        assert!(!ctx.same("PRODUCT-BOUNDARY", "2"));
    }

    #[test]
    fn a_query_that_folds_to_two_declared_ids_resolves_to_nothing() {
        let ctx = IdentityContext {
            config: custom_config(None),
            declared: vec!["auth".into(), "AUTH".into()],
            ..Default::default()
        };
        assert_eq!(ctx.resolve("Auth"), None);
        assert_eq!(ctx.resolve("AUTH").as_deref(), Some("AUTH"), "exact wins");
    }

    #[test]
    fn command_spelling_is_the_declared_id_or_nothing() {
        let ctx = IdentityContext {
            config: custom_config(Some("CCM")),
            declared: vec!["AUTH".into(), "AUTH$X".into(), "-rf".into()],
            ..Default::default()
        };
        assert_eq!(ctx.command_spelling("auth").as_deref(), Some("AUTH"));
        assert_eq!(ctx.command_spelling("AUTH$X"), None);
        assert_eq!(ctx.command_spelling("-rf"), None);
        assert_eq!(ctx.command_spelling("5").as_deref(), Some("5"));
        assert_eq!(
            IdentityContext::default()
                .command_spelling("M-2")
                .as_deref(),
            Some("M-2"),
            "a non-custom project's id is unchanged"
        );
    }

    #[test]
    fn markers_are_read_with_a_cap_and_never_followed() {
        let td = TempDir::new().unwrap();
        let root = td.path();
        let marker = |dir: &str, body: &[u8]| {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(PHASE_ID_MARKER), body).unwrap();
        };
        marker("exact", "x".repeat(1024).as_bytes());
        marker("over", "x".repeat(1025).as_bytes());
        marker("bom", "\u{feff}AUTH\n".as_bytes());
        marker("empty", b"");
        marker("blank", b" \n\t ");
        marker("bad-utf8", &[0xff, 0xfe, 0x41]);
        marker("dotdot", b"../x");
        marker("slash", b"a/b");
        marker("backslash", b"a\\b");
        marker("bell", "a\u{7}b".as_bytes());
        marker("zwsp", "a\u{200b}b".as_bytes());
        fs::create_dir_all(root.join("dir-marker").join(PHASE_ID_MARKER)).unwrap();
        let found = read_markers(root);
        assert_eq!(found.get("exact").map(String::len), Some(1024));
        assert_eq!(found.get("bom").map(String::as_str), Some("AUTH"));
        let mut names: Vec<&str> = found.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(names, vec!["bom", "exact"], "everything else is unmarked");
        assert!(read_markers(&root.join("missing")).is_empty());
    }

    /// A custom project with one marked phase, as the oracle reads it.
    fn tracer_tree() -> TempDir {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(
            &planning.join("config.json"),
            "{\"phase_naming\":\"custom\",\"project_code\":\"CCM\"}",
        );
        write(
            &planning.join("ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n\
             - [ ] **Phase PRODUCT-BOUNDARY: Product boundary** - d\n\n\
             ### Phase PRODUCT-BOUNDARY: Product boundary\n\n\
             **Goal**: g\n**Depends on**: Nothing\n",
        );
        write(
            &planning.join("STATE.md"),
            "---\nstatus: in_progress\n---\n\n# State\n",
        );
        let dir = planning.join("phases/CCM-PRODUCT-BOUNDARY-product-boundary");
        write(&dir.join(PHASE_ID_MARKER), "PRODUCT-BOUNDARY\n");
        write(
            &dir.join("PRODUCT-BOUNDARY-01-PLAN.md"),
            "---\nphase: x\n---\n",
        );
        td
    }

    #[test]
    fn a_marked_custom_phase_is_read_end_to_end_and_routes_to_its_id() {
        use crate::driver::router::{decide, Decision};
        use crate::state_reader::disk_status::DiskStatus;
        let td = tracer_tree();
        let state = crate::state_reader::parse_project_state(&td.path().join(".planning"));
        assert!(state.identity.is_custom());
        assert_eq!(state.phases.len(), 1);
        assert_eq!(state.phases[0].number, "PRODUCT-BOUNDARY");
        assert_eq!(state.phases[0].name, "Product boundary");
        assert_eq!(
            state.disk_status_for("PRODUCT-BOUNDARY").map(|d| d.status),
            Some(DiskStatus::Planned)
        );
        assert!(state.roadmap_phase("product-boundary").is_some());
        assert!(state.roadmap_phase("CCM-PRODUCT-BOUNDARY").is_some());
        match decide(&state, "PRODUCT-BOUNDARY") {
            Decision::Run { command, .. } => {
                assert_eq!(command, "/gsd-execute-phase PRODUCT-BOUNDARY")
            }
            other => panic!("expected a Run, got {other:?}"),
        }
        // The alias on argv still launches the declared spelling.
        match decide(&state, "product-boundary") {
            Decision::Run { command, .. } => {
                assert_eq!(command, "/gsd-execute-phase PRODUCT-BOUNDARY")
            }
            other => panic!("expected a Run, got {other:?}"),
        }
    }

    #[test]
    fn without_custom_naming_the_same_tree_reads_no_custom_phase() {
        let td = tracer_tree();
        write(
            &td.path().join(".planning/config.json"),
            "{\"project_code\":\"CCM\"}",
        );
        let state = crate::state_reader::parse_project_state(&td.path().join(".planning"));
        assert!(!state.identity.is_custom());
        assert!(state.phases.is_empty());
        assert!(
            state.identity.markers.is_empty(),
            "markers are read only in custom mode"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_marker_is_ignored() {
        let td = TempDir::new().unwrap();
        let root = td.path();
        fs::create_dir_all(root.join("linked")).unwrap();
        fs::write(root.join("target.txt"), "AUTH").unwrap();
        std::os::unix::fs::symlink(
            root.join("target.txt"),
            root.join("linked").join(PHASE_ID_MARKER),
        )
        .unwrap();
        assert!(read_markers(root).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_marker_is_ignored_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let td = TempDir::new().unwrap();
        let root = td.path().to_path_buf();
        fs::create_dir_all(root.join("fifo")).unwrap();
        mkfifo(&root.join("fifo").join(PHASE_ID_MARKER));
        let found = within_5s(move || read_markers(&root));
        assert!(found.is_empty());
    }

    #[test]
    fn identity_key_equals_phase_key_for_numeric_ids() {
        let ids = [
            "7", "07", "07.1", "7.10", "3-01", "03-01.1", "999.2", "0", "AB-29", "M-2", "4a",
        ];
        let ctx = IdentityContext::default();
        for id in ids {
            assert_eq!(ctx.key(id), phase_key(id), "{id}");
        }
        assert!(ctx.same("07.1", "7.1") && !ctx.same("7.1", "7"));
        // The same table through a custom project that declares nothing.
        let custom = IdentityContext {
            config: custom_config(None),
            ..Default::default()
        };
        for id in ["7", "07", "07.1", "7.10", "3-01", "03-01.1", "999.2", "0"] {
            assert_eq!(custom.key(id), phase_key(id), "custom: {id}");
        }
        // `cmp` is the PhaseNum order, a non-numeric id after every numeric one.
        let mut sorted: Vec<&str> = ids.to_vec();
        sorted.sort_by(|a, b| ctx.cmp(a, b));
        let mut expected: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| PhaseNum::parse(id).is_some())
            .collect();
        expected.sort_by(|a, b| PhaseNum::parse(a).cmp(&PhaseNum::parse(b)));
        let mut texts: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| PhaseNum::parse(id).is_none())
            .collect();
        texts.sort();
        expected.extend(texts);
        assert_eq!(sorted, expected);
        for a in ids {
            for b in ids {
                if let (Some(x), Some(y)) = (PhaseNum::parse(a), PhaseNum::parse(b)) {
                    assert_eq!(ctx.cmp(a, b), x.cmp(&y), "{a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn declared_order_sorts_custom_ids_by_position_ahead_of_undeclared_ones() {
        let ctx = IdentityContext {
            config: custom_config(Some("CCM")),
            declared: vec!["AUTH".into(), "2".into(), "PRODUCT-BOUNDARY".into()],
            markers: [("CCM-ZETA-x".to_string(), "ZETA".to_string())].into(),
            ..Default::default()
        };
        let mut ids = vec!["X", "1", "ZETA", "PRODUCT-BOUNDARY", "2", "AUTH"];
        ids.sort_by(|a, b| ctx.cmp(a, b));
        assert_eq!(ids, ["AUTH", "2", "PRODUCT-BOUNDARY", "ZETA", "1", "X"]);
        assert_eq!(
            ctx.cmp("auth", "AUTH"),
            Ordering::Equal,
            "two spellings, one id"
        );
        assert_eq!(ctx.cmp("CCM-AUTH", "AUTH"), Ordering::Equal);
        assert_eq!(ctx.cmp("02", "2"), Ordering::Equal);
        // Every run gives the heading order.
        for _ in 0..3 {
            let mut again = vec!["PRODUCT-BOUNDARY", "AUTH", "2"];
            again.sort_by(|a, b| ctx.cmp(a, b));
            assert_eq!(again, ["AUTH", "2", "PRODUCT-BOUNDARY"]);
        }
    }

    #[test]
    fn a_numeric_only_custom_project_orders_numerically() {
        let ctx = IdentityContext {
            config: custom_config(None),
            declared: vec!["10".into(), "9".into(), "2".into()],
            ..Default::default()
        };
        let mut ids = vec!["10", "2", "9"];
        ids.sort_by(|a, b| ctx.cmp(a, b));
        assert_eq!(ids, ["2", "9", "10"]);
    }

    #[test]
    fn an_archive_marker_orders_but_never_owns() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(
            &planning.join("milestones/v1.0-phases/CCM-OLD-thing/.phase-id"),
            "OLD\n",
        );
        fs::create_dir_all(planning.join("phases")).unwrap();
        let ctx = IdentityContext::build(
            custom_config(Some("CCM")),
            Some("### Phase NEW: New\n"),
            &planning,
            "",
        );
        assert_eq!(ctx.archive_marker_ids, ["OLD"]);
        assert!(ctx.markers.is_empty());
        assert_eq!(ctx.cmp("NEW", "OLD"), Ordering::Less);
        assert_eq!(ctx.cmp("OLD", "UNKNOWN"), Ordering::Less);
        assert_eq!(
            ctx.dir_owner_marked("CCM-OLD-thing", Some("OLD"))
                .as_deref(),
            Some("OLD"),
            "a caller that read the archive marker passes it in"
        );
    }

    #[test]
    fn sentinels_follow_the_numeric_rule_and_custom_ids_are_never_sentinels() {
        let custom = IdentityContext {
            config: custom_config(None),
            ..Default::default()
        };
        for sentinel in ["999", "999.2", "0", "00"] {
            assert!(custom.is_sentinel(sentinel), "{sentinel}");
        }
        for real in ["0.5", "AUTH", "999-ICE", "0-BOX", "7"] {
            assert!(!custom.is_sentinel(real), "{real}");
        }
        assert!(IdentityContext::default().is_sentinel("M-999"));
    }

    #[test]
    fn prose_names_a_declared_id_and_nothing_else_in_a_custom_project() {
        let ctx = IdentityContext {
            config: custom_config(Some("CCM")),
            declared: vec!["AUTH".into(), "PRODUCT-BOUNDARY".into(), "2".into()],
            ..Default::default()
        };
        for text in [
            "AUTH",
            "auth",
            "Phase AUTH",
            "Phase AUTH: Login",
            "phase auth.",
            "CCM-AUTH — executing",
        ] {
            assert_eq!(
                ctx.phase_from_prose(text).as_deref(),
                Some("AUTH"),
                "{text}"
            );
        }
        assert_eq!(ctx.phase_from_prose("Phase 2: Two").as_deref(), Some("2"));
        assert_eq!(ctx.phase_from_prose("complete"), None, "an ordinary word");
        assert_eq!(ctx.phase_from_prose("TBD"), None);
        // Another project reads the numeric rule only.
        assert_eq!(IdentityContext::default().phase_from_prose("AUTH"), None);
        assert_eq!(
            IdentityContext::default()
                .phase_from_prose("Phase 7.1")
                .as_deref(),
            Some("7.1")
        );
    }

    // ---- bracket ids (ADR-612) ---------------------------------------------

    /// A bracket context for project code `GSD` and STATE milestone `milestone`.
    fn bracket_ctx(milestone: &str) -> IdentityContext {
        let config = IdentityConfig {
            convention: PhaseIdConvention::Bracket,
            naming: PhaseNaming::Sequential,
            project_code: Some("GSD".to_string()),
        };
        IdentityContext::build(config, None, Path::new("/nonexistent"), milestone)
    }

    #[test]
    fn a_phase_label_prefixes_numbers_and_shows_custom_and_bracket_ids_bare() {
        let plain = IdentityContext::default();
        for (id, label) in [
            ("5", "P5"),
            ("07.1", "P07.1"),
            ("3-01", "P3-01"),
            ("AUTH", "PAUTH"),
        ] {
            assert_eq!(plain.phase_label(id), label);
            assert!(plain.is_numbered(id));
        }

        let custom = IdentityContext {
            config: custom_config(Some("CCM")),
            ..Default::default()
        };
        for (id, label, numbered) in [
            ("AUTH", "AUTH", false),
            ("PRODUCT-PRICING", "PRODUCT-PRICING", false),
            ("2", "P2", true),
            ("07.1", "P07.1", true),
        ] {
            assert_eq!(custom.phase_label(id), label);
            assert_eq!(custom.is_numbered(id), numbered);
        }

        let bracket = bracket_ctx("v2.0");
        for (id, label) in [("GSD.02-05", "[GSD.02] 05"), ("GSD.01-05", "[GSD.01] 05")] {
            assert_eq!(bracket.phase_label(id), label);
            assert!(!bracket.is_numbered(id));
        }
    }

    #[test]
    fn a_bracket_key_folds_case_and_padding_and_rejects_malformed_ids() {
        for (text, key) in [
            ("GSD.02-05-real-work", "GSD.2-5"),
            ("gsd.02-05.03-x", "GSD.2-5.3"),
            ("GSD.02-5", "GSD.2-5"),
            ("GSD.02-05", "GSD.2-5"),
            ("GSD.100-01", "GSD.100-1"),
            ("GSD.02-005-x", "GSD.2-5"),
            ("GSD.00-00", "GSD.0-0"),
        ] {
            assert_eq!(bracket_key(text).as_deref(), Some(key), "{text}");
        }
        // Unqualified, or malformed: a non-canonical milestone, a letter suffix,
        // a second sub-phase level, a leading-zero 3-digit milestone.
        for text in [
            "05",
            "GSD.2-05-x",
            "GSD.02-12A-x",
            "GSD.002-01",
            "GSD.02-05.03.07-x",
            "[GSD.02] 05",
            "",
        ] {
            assert_eq!(bracket_key(text), None, "{text:?}");
        }
        assert_eq!(
            bracket_dir_token("GSD.02-05-real-work").as_deref(),
            Some("05")
        );
        assert_eq!(
            bracket_dir_token("GSD.02-05.03-sub").as_deref(),
            Some("05.03")
        );
        assert_eq!(bracket_dir_token("05-real-work"), None);
        assert_eq!(bracket_dir_token("GSD.02-05.03.07-x"), None);
    }

    #[test]
    fn a_hostile_digit_run_gets_a_key_without_a_panic_and_orders_by_length() {
        let wide = "9".repeat(30);
        let long_phase = format!("GSD.02-{}", "9".repeat(20));
        assert_eq!(
            bracket_key(&long_phase),
            Some(format!("GSD.2-{}", "9".repeat(20)))
        );
        let long_milestone = format!("GSD.{wide}-01");
        assert_eq!(bracket_key(&long_milestone), Some(format!("GSD.{wide}-1")));
        assert!(qualified_key("GSD", &wide, "05").is_some());
        let ctx = bracket_ctx("v2.0");
        let ordered: [&str; 7] = [
            "GSD.01-99",
            "GSD.02-05",
            "GSD.02-05.03",
            "GSD.02-10",
            &long_phase,
            "GSD.100-01",
            &long_milestone,
        ];
        for pair in ordered.windows(2) {
            assert_eq!(ctx.cmp(pair[0], pair[1]), Ordering::Less, "{pair:?}");
            assert_eq!(ctx.cmp(pair[1], pair[0]), Ordering::Greater, "{pair:?}");
        }
        // Two spellings of one key compare equal.
        assert_eq!(ctx.cmp("GSD.02-05", "gsd.02-5"), Ordering::Equal);
        assert!(ctx.same("GSD.02-05", "gsd.02-5"));
        assert!(!ctx.same("GSD.01-05", "GSD.02-05"));
    }

    #[test]
    fn a_qualified_key_is_only_built_from_canonical_segments() {
        assert_eq!(
            qualified_key("gsd", "02", "05").as_deref(),
            Some("GSD.02-05")
        );
        assert_eq!(
            qualified_key("GSD", "02", "05.03").as_deref(),
            Some("GSD.02-05.03")
        );
        assert_eq!(
            qualified_key("GSD", "100", "105").as_deref(),
            Some("GSD.100-105")
        );
        for (code, mm, token) in [
            ("GSD", "2", "05"),
            ("GSD", "002", "05"),
            ("GSD", "02", "5"),
            ("GSD", "02", "005"),
            ("GSD", "02", "05.3"),
            ("GSD", "02", "05.03.07"),
            ("GSD", "02", "12A"),
            ("GSD", "02", ""),
            ("", "02", "05"),
            ("1SD", "02", "05"),
            ("G.D", "02", "05"),
        ] {
            assert_eq!(qualified_key(code, mm, token), None, "{code}.{mm}-{token}");
        }
    }

    #[test]
    fn the_display_form_is_rendered_from_the_canonical_key_for_bracket_only() {
        let bracket = PhaseIdConvention::Bracket;
        assert_eq!(
            display_for(bracket, "GSD.02-05").as_deref(),
            Some("[GSD.02] 05")
        );
        assert_eq!(
            display_for(bracket, "gsd.02-05.03").as_deref(),
            Some("[GSD.02] 05.03"),
            "rendered from the upper-cased key"
        );
        for id in ["05", "GSD.2-5", "[GSD.02] 05", "GSD.02-05-x"] {
            assert_eq!(display_for(bracket, id), None, "{id}");
        }
        for other in [
            PhaseIdConvention::Legacy,
            PhaseIdConvention::MilestonePrefixed,
        ] {
            assert_eq!(display_for(other, "GSD.02-05"), None);
        }
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.display_id("GSD.02-05").as_deref(), Some("[GSD.02] 05"));
        assert_eq!(IdentityContext::default().display_id("GSD.02-05"), None);
    }

    #[test]
    fn the_active_milestone_is_the_project_code_and_the_padded_state_major() {
        for (state, active) in [
            ("v2.0", Some("GSD.02")),
            ("2.0", Some("GSD.02")),
            ("V10.1", Some("GSD.10")),
            ("v002", Some("GSD.02")),
            ("v100.0", Some("GSD.100")),
            ("v0.9", Some("GSD.00")),
            ("v2.0 Foundation", None),
            ("next", None),
            ("", None),
            ("v1.2.3", None),
            ("v.", None),
        ] {
            assert_eq!(
                bracket_ctx(state).active_milestone.as_deref(),
                active,
                "{state:?}"
            );
        }
        // No project code, or one that is no project code: no active milestone.
        for code in [None, Some(""), Some("1X"), Some("G.D")] {
            let config = IdentityConfig {
                convention: PhaseIdConvention::Bracket,
                naming: PhaseNaming::Sequential,
                project_code: code.map(str::to_string),
            };
            let ctx = IdentityContext::build(config, None, Path::new("/nonexistent"), "v2.0");
            assert_eq!(ctx.active_milestone, None, "{code:?}");
        }
        // Lower-case project codes are folded; other conventions carry none.
        let config = IdentityConfig {
            convention: PhaseIdConvention::Bracket,
            naming: PhaseNaming::Sequential,
            project_code: Some("gsd".to_string()),
        };
        let ctx = IdentityContext::build(config, None, Path::new("/nonexistent"), "v2.0");
        assert_eq!(ctx.active_milestone.as_deref(), Some("GSD.02"));
        assert_eq!(IdentityContext::default().active_milestone, None);
    }

    #[test]
    fn a_bracket_query_resolves_against_the_active_milestone() {
        let ctx = bracket_ctx("v2.0");
        for (query, resolved) in [
            ("05", Some("GSD.02-05")),
            ("5", Some("GSD.02-05")),
            ("05.03", Some("GSD.02-05.03")),
            ("GSD.02-05", Some("GSD.02-05")),
            ("gsd.02-5", Some("GSD.02-05")),
            ("GSD.01-05", Some("GSD.01-05")),
            ("  05  ", Some("GSD.02-05")),
            // Display form, malformed and non-bracket text name nothing.
            ("[GSD.02] 05", None),
            ("GSD.2-05", None),
            ("05A", None),
            ("05.03.07", None),
            ("AUTH", None),
            ("", None),
        ] {
            assert_eq!(ctx.resolve(query).as_deref(), resolved, "{query:?}");
        }
        // Without an active milestone a bare token names nothing; a qualified
        // one still does.
        let none = bracket_ctx("not a milestone");
        assert_eq!(none.resolve("05"), None);
        assert_eq!(none.resolve("GSD.02-05").as_deref(), Some("GSD.02-05"));
        // Key: bracket ids fold, everything else is `phase_key`.
        assert_eq!(ctx.key("GSD.02-05"), ctx.key("gsd.02-5"));
        assert_ne!(
            ctx.key("GSD.02-05"),
            ctx.key("GSD.2-5"),
            "a folded key is never re-spellable as a written id"
        );
        assert!(!ctx.same("GSD.02-05", "GSD.2-5"));
        assert_eq!(ctx.key("07.1"), "7.1");
        assert_eq!(ctx.key("[GSD.02] 05"), "[GSD.02] 05");
    }

    #[test]
    fn bracket_commands_are_spelled_bare_in_the_active_milestone_and_qualified_elsewhere() {
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.command_spelling("GSD.02-05").as_deref(), Some("05"));
        assert_eq!(
            ctx.command_spelling("gsd.02-05.03").as_deref(),
            Some("05.03")
        );
        assert_eq!(
            ctx.command_spelling("GSD.01-05").as_deref(),
            Some("GSD.01-05")
        );
        // A legacy numeric id keeps its spelling; the display form and
        // malformed text are never launched.
        assert_eq!(ctx.command_spelling("09").as_deref(), Some("09"));
        for never in ["[GSD.02] 05", "GSD.2-5", "05A", "$(x)", "--x", ""] {
            assert_eq!(ctx.command_spelling(never), None, "{never:?}");
        }
        // No active milestone: every qualified key spells itself.
        let none = bracket_ctx("next");
        assert_eq!(
            none.command_spelling("GSD.02-05").as_deref(),
            Some("GSD.02-05")
        );
        // Every spelling is inside the command-safe alphabet.
        for id in ["GSD.02-05", "GSD.01-05.03", "GSD.100-105"] {
            let spelled = ctx.command_spelling(id).unwrap();
            assert!(
                spelled.chars().all(crate::text::is_identity_char),
                "{spelled}"
            );
            assert!(!spelled.contains('['), "{spelled}");
        }
    }

    #[test]
    fn bracket_prose_names_the_active_milestone_s_phase() {
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.phase_from_prose("05").as_deref(), Some("GSD.02-05"));
        assert_eq!(
            ctx.phase_from_prose("Phase 05").as_deref(),
            Some("GSD.02-05")
        );
        assert_eq!(ctx.phase_from_prose("5.3").as_deref(), Some("GSD.02-05.03"));
        assert_eq!(ctx.phase_from_prose("complete"), None);
        // Nothing to qualify with: the numeric id is returned as written.
        assert_eq!(
            bracket_ctx("next").phase_from_prose("05").as_deref(),
            Some("05")
        );
    }

    #[test]
    fn bracket_wins_over_custom_naming_in_the_scan_mode_and_the_context() {
        let config = IdentityConfig {
            convention: PhaseIdConvention::Bracket,
            naming: PhaseNaming::Custom,
            project_code: Some("GSD".to_string()),
        };
        assert!(!config.scan_mode().custom);
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(&planning.join("phases/GSD.02-05-x/.phase-id"), "AUTH\n");
        let ctx =
            IdentityContext::build(config, Some("### Phase AUTH: Login\n"), &planning, "v2.0");
        assert!(!ctx.is_custom());
        assert!(ctx.markers.is_empty());
        assert!(ctx.declared.is_empty());
        assert_eq!(ctx.active_milestone.as_deref(), Some("GSD.02"));
        // A custom project that is not bracket is unchanged.
        let custom = IdentityConfig {
            convention: PhaseIdConvention::Legacy,
            naming: PhaseNaming::Custom,
            project_code: None,
        };
        assert!(custom.scan_mode().custom);
        assert_eq!(
            IdentityContext::build(custom, None, &planning, "v2.0").active_milestone,
            None
        );
    }

    #[test]
    fn bracket_sentinels_follow_is_sentinel_phase_id_for_bracket() {
        let ctx = bracket_ctx("v2.0");
        for sentinel in [
            "GSD.00-02",
            "GSD.999-01",
            "gsd.999-07",
            "999",
            "999.1",
            "0999.1",
            "M-999",
        ] {
            assert!(ctx.is_sentinel(sentinel), "{sentinel}");
        }
        for real in [
            "GSD.02-999",
            "GSD.02-05",
            "GSD.100-01",
            "GSD.002-01",
            "GSD.0-02-x",
            "0",
            "00",
            "0.5",
            "09",
            "12",
        ] {
            assert!(!ctx.is_sentinel(real), "{real}");
        }
        // A sentinel key gets no command spelling, a real one does.
        assert_eq!(ctx.command_spelling("GSD.999-01"), None);
        assert_eq!(ctx.command_spelling("GSD.00-02"), None);
        assert_eq!(ctx.command_spelling("GSD.02-05").as_deref(), Some("05"));
        // A non-bracket project keeps the numeric rule: a bare `0` is a sentinel.
        let legacy = IdentityContext::default();
        assert!(legacy.is_sentinel("0"));
        assert!(legacy.is_sentinel("999.2"));
    }

    #[test]
    fn a_numeric_id_in_the_migration_window_orders_as_a_phase_of_the_active_milestone() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.cmp("GSD.02-05", "09"), Less);
        assert_eq!(ctx.cmp("09", "GSD.02-10"), Less);
        assert_eq!(ctx.cmp("09", "GSD.02-09"), Equal);
        assert_eq!(ctx.cmp("9.1", "GSD.02-09"), Greater);
        // Another milestone's keys order by milestone first.
        assert_eq!(ctx.cmp("GSD.01-99", "09"), Less);
        assert_eq!(ctx.cmp("09", "GSD.03-01"), Less);
        // Two numeric ids keep the numeric rule.
        assert_eq!(ctx.cmp("9", "10"), Less);
        assert_eq!(ctx.cmp("7.10", "7.1"), Greater);
        // A 30-digit phase orders after `GSD.02-99` and does not panic.
        let long = format!("GSD.02-{}", "9".repeat(30));
        assert_eq!(ctx.cmp(&long, "GSD.02-99"), Greater);
        assert_eq!(ctx.cmp("GSD.02-99", &long), Less);
        // With no active milestone a numeric id keeps the numeric rule (first).
        assert_eq!(bracket_ctx("next").cmp("09", "GSD.02-05"), Less);
    }

    /// WR-01 (phase-40 review): `cmp` is one total order over a mixed list, so
    /// `sort_by` is sound. It used to be `GSD.01-05 < 09 < 12A < GSD.01-05`.
    #[test]
    fn the_bracket_order_is_transitive_over_a_mixed_list() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let long = format!("GSD.02-{}", "9".repeat(30));
        let ids = [
            "GSD.01-05",
            "GSD.02-05",
            "gsd.02-5",
            "GSD.02-05.03",
            "GSD.02-10",
            "GSD.03-01",
            "GSD.100-01",
            long.as_str(),
            "09",
            "9.1",
            "9.1.2",
            "3-01",
            "12A",
            "AAA",
            "zeta",
        ];
        for milestone in ["v2.0", "next"] {
            let ctx = bracket_ctx(milestone);
            for a in ids {
                assert_eq!(ctx.cmp(a, a), Equal, "{milestone}: {a}");
                for b in ids {
                    let ab = ctx.cmp(a, b);
                    assert_eq!(ab, ctx.cmp(b, a).reverse(), "{milestone}: {a} vs {b}");
                    for c in ids {
                        let (bc, ac) = (ctx.cmp(b, c), ctx.cmp(a, c));
                        if ab != Greater && bc != Greater {
                            assert_ne!(ac, Greater, "{milestone}: {a} <= {b} <= {c}");
                        }
                    }
                }
            }
            let mut sorted: Vec<&str> = ids.repeat(3);
            sorted.sort_by(|a, b| ctx.cmp(a, b));
            assert!(
                sorted.windows(2).all(|w| ctx.cmp(w[0], w[1]) != Greater),
                "{milestone}: {sorted:?}"
            );
        }
        // Text sorts after every phase; a two-level decimal joins the active milestone.
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.cmp("12A", "GSD.01-05"), Greater);
        assert_eq!(ctx.cmp("GSD.01-05", "9.1.2"), Less);
        assert_eq!(ctx.cmp("9.1.2", "GSD.02-10"), Less);
        assert_eq!(ctx.cmp("12A", "AAA"), Less);
    }

    // ---- dir_phase_id and plan_scope (D-15, D-16) ---------------------------

    fn mp_ctx() -> IdentityContext {
        IdentityContext {
            config: IdentityConfig {
                convention: PhaseIdConvention::MilestonePrefixed,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_legacy_directory_reads_the_leading_token_as_written() {
        let ctx = IdentityContext::default();
        for (dir, expected) in [
            ("07.1-alpha", Some("07.1")),
            ("03-01-alpha", Some("03")),
            ("14-2026-photos", Some("14")),
            ("12A.1-x", Some("12A.1")),
            ("5", Some("5")),
            ("999.1-backlog", Some("999.1")),
            ("alpha", None),
            ("AB-29-x", None),
            (".gitkeep", None),
            ("", None),
        ] {
            assert_eq!(ctx.dir_phase_id(dir).as_deref(), expected, "{dir}");
        }
    }

    #[test]
    fn a_legacy_directory_reads_past_the_configured_project_code_only() {
        let coded = IdentityContext {
            config: IdentityConfig {
                project_code: Some("XR".to_owned()),
                ..Default::default()
            },
            ..Default::default()
        };
        for (dir, expected) in [
            ("XR-03-demo", Some("03")),
            ("xr-03-demo", Some("03")),
            ("XR-12A.1-x", Some("12A.1")),
            ("03-demo", Some("03")),
            ("XR-demo", None),
            ("AB-29-x", None),
        ] {
            assert_eq!(coded.dir_phase_id(dir).as_deref(), expected, "{dir}");
        }
        let custom = IdentityContext {
            config: custom_config(Some("CCM")),
            ..Default::default()
        };
        assert_eq!(custom.dir_phase_id("CCM-2024-x"), None);
    }

    #[test]
    fn a_milestone_prefixed_directory_reads_the_whole_m_nn_token() {
        let ctx = mp_ctx();
        for (dir, expected) in [
            ("03-01-alpha", Some("03-01")),
            ("03-alpha", Some("03")),
            ("14-2026-photos", Some("14")),
            ("CK-03-01-alpha", Some("03-01")),
            // A leading project code is stripped, as `phase_dir_matches` does.
            ("M1-2-slug", Some("2")),
            ("alpha", None),
        ] {
            assert_eq!(ctx.dir_phase_id(dir).as_deref(), expected, "{dir}");
        }
    }

    #[test]
    fn a_custom_directory_belongs_to_its_owner_id() {
        let td = TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        write(
            &planning.join("phases/CCM-PRODUCT-BOUNDARY-product-boundary/.phase-id"),
            "PRODUCT-BOUNDARY\n",
        );
        write(&planning.join("phases/CCM-AUTH-login/PLAN.md"), "");
        write(&planning.join("phases/02-two/PLAN.md"), "");
        let roadmap = "### Phase PRODUCT-BOUNDARY: Product boundary\n\n### Phase AUTH: Login\n";
        let ctx = IdentityContext::build(custom_config(Some("CCM")), Some(roadmap), &planning, "");
        assert_eq!(ctx.dir_phase_id("CCM-AUTH-login").as_deref(), Some("AUTH"));
        assert_eq!(
            ctx.dir_phase_id("CCM-PRODUCT-BOUNDARY-product-boundary")
                .as_deref(),
            Some("PRODUCT-BOUNDARY")
        );
        // A name no id owns falls to the numeric rule, or to nothing.
        assert_eq!(ctx.dir_phase_id("02-two").as_deref(), Some("02"));
        assert_eq!(ctx.dir_phase_id("elsewhere"), None);
    }

    #[test]
    fn a_bracket_directory_is_its_qualified_key_and_a_malformed_one_is_none() {
        let ctx = bracket_ctx("v2.0");
        for (dir, expected) in [
            ("GSD.02-05-real-work", Some("GSD.02-05")),
            ("GSD.02-05.03-sub", Some("GSD.02-05.03")),
            ("gsd.02-05-x", Some("GSD.02-05")),
            ("GSD.02-5-x", Some("GSD.02-05")),
            ("GSD.100-01-big", Some("GSD.100-01")),
            ("GSD.999-01-ice", Some("GSD.999-01")),
            ("GSD.2-07-bad", None),
            ("GSD.002-01-bad", None),
            ("GSD.02-12A-x", None),
            ("GSD.02-05.03.07-x", None),
            ("12-legacy", Some("12")),
            ("alpha", None),
        ] {
            assert_eq!(ctx.dir_phase_id(dir).as_deref(), expected, "{dir}");
        }
    }

    #[test]
    fn a_numeric_scope_names_its_phase_and_plan() {
        let ctx = IdentityContext::default();
        for (text, expected) in [
            ("05-01", Some(("5", 1))),
            ("07.1-03", Some(("7.1", 3))),
            ("13-1", Some(("13", 1))),
            ("05", None),
            ("feat", None),
            ("05-01-slug", None),
            ("05-x", None),
            ("", None),
            ("99999999999-1", Some(("99999999999", 1))),
        ] {
            // The phase is a canonical `PhaseNum` spelling; an overflowing
            // number is no phase.
            let got = ctx.plan_scope(text);
            match expected {
                Some((phase, plan)) if phase.len() < 10 => {
                    assert_eq!(got, Some((phase.to_string(), plan)), "{text}")
                }
                Some(_) => assert_eq!(got, None, "{text}"),
                None => assert_eq!(got, None, "{text}"),
            }
        }
        // Milestone-prefixed: the three-part form is plan 2 of phase `3-01`.
        assert_eq!(
            mp_ctx().plan_scope("03-01-02"),
            Some(("3-01".to_string(), 2))
        );
        assert_eq!(mp_ctx().plan_scope("05-01"), Some(("5".to_string(), 1)));
    }

    #[test]
    fn a_custom_scope_names_the_longest_owning_id_and_abstains_when_ambiguous() {
        let custom = |declared: &[&str]| IdentityContext {
            config: custom_config(Some("CCM")),
            declared: declared.iter().map(|d| (*d).to_string()).collect(),
            ..Default::default()
        };
        let ctx = custom(&["PRODUCT-BOUNDARY", "AUTH", "AUTH-2"]);
        assert_eq!(
            ctx.plan_scope("PRODUCT-BOUNDARY-01"),
            Some(("PRODUCT-BOUNDARY".to_string(), 1))
        );
        assert_eq!(
            ctx.plan_scope("auth-03"),
            Some(("AUTH".to_string(), 3)),
            "an id is folded as the directory ownership folds it"
        );
        // `AUTH-2-01` is plan 1 of `AUTH-2`, never plan 1 of... `AUTH` (whose
        // plan would be `AUTH-2`'s own number).
        assert_eq!(ctx.plan_scope("AUTH-2-01"), Some(("AUTH-2".to_string(), 1)));
        // `SETUP-2` writes `02-01`; `2` writes the same: ambiguous when both
        // are declared, owned when only one is.
        assert_eq!(custom(&["SETUP-2", "2"]).plan_scope("02-01"), None);
        assert_eq!(
            custom(&["SETUP-2"]).plan_scope("02-01"),
            Some(("SETUP-2".to_string(), 1))
        );
        assert_eq!(
            custom(&["AUTH", "2"]).plan_scope("02-01"),
            Some(("2".to_string(), 1))
        );
        // No declared id owns it: the numeric reading.
        assert_eq!(
            custom(&["AUTH"]).plan_scope("05-01"),
            Some(("5".to_string(), 1))
        );
        assert_eq!(custom(&["AUTH"]).plan_scope("GHOST-01"), None);
    }

    #[test]
    fn a_bracket_scope_resolves_against_the_active_milestone_or_names_its_own() {
        let ctx = bracket_ctx("v2.0");
        assert_eq!(ctx.plan_scope("05-01"), Some(("GSD.02-05".to_string(), 1)));
        assert_eq!(
            ctx.plan_scope("5.3-02"),
            Some(("GSD.02-05.03".to_string(), 2))
        );
        assert_eq!(
            ctx.plan_scope("GSD.01-05-02"),
            Some(("GSD.01-05".to_string(), 2))
        );
        assert_eq!(
            ctx.plan_scope("gsd.02-5.3-01"),
            Some(("GSD.02-05.03".to_string(), 1))
        );
        assert_eq!(ctx.plan_scope("5-01"), Some(("GSD.02-05".to_string(), 1)));
        assert_eq!(
            ctx.plan_scope("GSD.02-005-01"),
            Some(("GSD.02-05".to_string(), 1))
        );
        for none in [
            "05",
            "GSD.01-05-02-03",
            "GSD.2-05-01",
            "GSD.02-05-x-01",
            "x-01",
            "05 -01",
            "GSD.02-05 -01",
            "GSD.02-05--01",
            "[GSD.02] 05-01",
            "05.-01",
            "05.03.07-01",
        ] {
            assert_eq!(ctx.plan_scope(none), None, "{none}");
        }
        // No active milestone: an unqualified scope is attributed to nothing,
        // a qualified one still names its phase.
        let none = bracket_ctx("next");
        assert_eq!(none.plan_scope("05-01"), None);
        assert_eq!(
            none.plan_scope("GSD.01-05-02"),
            Some(("GSD.01-05".to_string(), 2))
        );
    }

    #[test]
    fn bracket_prose_reads_the_display_form_and_abstains_when_it_cannot_qualify() {
        let ctx = bracket_ctx("v2.0");
        assert_eq!(
            ctx.phase_from_prose("[GSD.01] 01: Alpha review").as_deref(),
            Some("GSD.01-01")
        );
        assert_eq!(
            ctx.phase_from_prose("Phase [GSD.02] 05").as_deref(),
            Some("GSD.02-05")
        );
        assert_eq!(
            ctx.phase_from_prose("Phase 05").as_deref(),
            Some("GSD.02-05")
        );
        assert_eq!(ctx.phase_from_prose("[GSD.2] 05: x"), None);
        assert_eq!(ctx.phase_from_prose("[GSD.02] Foundation"), None);
    }
}
