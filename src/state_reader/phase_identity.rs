//! gsd-core's custom and bracket phase ids, read-only. Text from outside the readers goes through
//! [`IdentityContext::resolve`] first.
//! Numeric projects keep [`phase_key`] and [`PhaseNum`] order. The display form `[GSD.02] 05` is
//! never an identity, key, path or argument.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::phase_num::{phase_key, PhaseIdConvention, PhaseNum};

/// The marker file naming the id that owns a phase directory.
pub const PHASE_ID_MARKER: &str = ".phase-id";

/// Upstream's cap.
const MARKER_CAP: u64 = 1024;

/// Custom iff `phase_naming` lower-cases to `custom`, as upstream folds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhaseNaming {
    /// Numeric, decimal and `M-NN` ids only.
    #[default]
    Sequential,
    /// Free-form ids declared by `### Phase <id>:` headings.
    Custom,
}

impl PhaseNaming {
    pub fn from_config_value(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.to_lowercase() == "custom" => Self::Custom,
            _ => Self::Sequential,
        }
    }
}

/// Never read from global defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityConfig {
    pub convention: PhaseIdConvention,
    pub naming: PhaseNaming,
    /// `project_code`, verbatim when it is a non-empty string, else `None`.
    pub project_code: Option<String>,
}

impl IdentityConfig {
    /// Bracket wins over `phase_naming`.
    pub fn scan_mode(&self) -> ScanMode {
        ScanMode {
            convention: self.convention,
            custom: self.naming == PhaseNaming::Custom
                && self.convention != PhaseIdConvention::Bracket,
        }
    }
}

/// A struct, not a convention variant, so the regex caches stay keyed by [`PhaseIdConvention`]
/// alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanMode {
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

/// Resolved once per parse. Declared ids, markers and archive fields are filled only for a custom
/// project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityContext {
    pub config: IdentityConfig,
    /// In document order, deduplicated by [`custom_fold`]; legacy-shaped ids (`2`) are included, as
    /// they take part in ordering.
    pub declared: Vec<String>,
    /// `phases/<dir>/.phase-id` values keyed by the directory's name.
    pub markers: BTreeMap<String, String>,
    /// Every marker value found under the archive roots (`milestones/*/`), in
    /// sorted order. They count toward ordering only.
    pub archive_marker_ids: Vec<String>,
    /// The markers under each archive root, keyed by the root's name then the
    /// directory's name (read once per snapshot, like [`Self::markers`]).
    pub archive_markers: BTreeMap<String, BTreeMap<String, String>>,
    /// Unmarked `phases/` subdirectories, sorted; [`Self::resolve`] looks basenames up here.
    pub unmarked_dirs: Vec<String>,
    /// `CODE.MM`; `None` without a project code or a parsable STATE milestone, and then a bare
    /// token resolves to nothing.
    pub active_milestone: Option<String>,
}

/// `^\d+[A-Z]?(?:\.\d+)*(?:-\d+)*$`, case-insensitive (upstream `LEGACY_PHASE_ID_RE`).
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

/// Neither legacy-shaped nor `[`-led (upstream `isCustomPhaseId`).
pub fn is_custom_shaped(id: &str) -> bool {
    !is_legacy_shaped(id) && !id.starts_with('[')
}

/// `normalizePhaseName` for one digit-led segment: the digit run padded to two, letter and decimals
/// kept.
fn normalize_legacy_segment(segment: &str) -> String {
    let digits = segment.bytes().take_while(u8::is_ascii_digit).count();
    format!("{:0>2}{}", &segment[..digits], &segment[digits..])
}

/// Upstream `recordedPhaseKey`: legacy segments are padded (`2` = `02`, `2A-2` never aliases `2A`),
/// then Unicode lower-case.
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

/// Refuses path parts (`/`, `\`, NUL, `..`) and, unlike upstream, control and invisible characters:
/// the TUI renders ids raw.
pub fn is_clean_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains("..")
        && !id
            .chars()
            .any(|c| matches!(c, '/' | '\\') || c.is_control())
        && !crate::text::carries_invisible_formatting(id)
}

/// Only a regular file of at most 1024 bytes, never a symlink; an empty, non-UTF-8 or
/// [`is_clean_id`]-refused value leaves the directory unmarked.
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

/// The pieces of a `CODE.MM-PP[.SS]` bracket token, as written.
struct BracketParts<'a> {
    code: &'a str,
    milestone: &'a str,
    phase: &'a str,
    sub: Option<&'a str>,
}

/// `^CODE.MM-PP[.SS](?:-|$)` (upstream `BRACKET_DIR_TOKEN_RE`), no letter suffix. Groups: 1=code,
/// 2=milestone, 3=phase token.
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

/// `^(\d+[A-Z]?(?:\.\d+)*)`, case-insensitive, as written; `None` without a leading digit.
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

/// The canonical spelling of a numeric scope head `PP[.SS]`, or `M-NN` under milestone-prefixed;
/// else `None`.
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

/// Upstream `bracketQualifiedKey`, for equality and ordering only: `gsd.02-5` equals `GSD.02-05`.
/// Digit runs stay text, so hostile ids neither collide nor panic.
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

/// The `PP[.SS]` token of a bracket directory name, as written; `None` for any other name.
pub fn bracket_dir_token(dir: &str) -> Option<String> {
    let caps = bracket_token_re().captures(dir)?;
    Some(caps.get(3)?.as_str().to_string())
}

/// `None` unless every segment is canonical, so a key is only ever built from canonical segments.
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

/// `(CODE.MM, PP[.SS])` of a canonical key, else `None`.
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

/// `[GSD.02] 05`, for a canonical key under bracket only. Display only: never an identity, key,
/// path or argument.
pub fn display_for(convention: PhaseIdConvention, id: &str) -> Option<String> {
    if convention != PhaseIdConvention::Bracket {
        return None;
    }
    let (milestone, token) = split_canonical(id)?;
    Some(format!("[{milestone}] {token}"))
}

/// The whole value, as upstream's `milestoneToken` reads it: optional `v`, one or two digit runs;
/// `v2.0 Foundation` is no milestone.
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

/// Variants order as declared, one total order, so `sort_by` over a mixed list is sound.
#[derive(Debug)]
enum BracketRank<'a> {
    /// A numeric id while no milestone is active: the [`PhaseNum`] order.
    Numeric(PhaseNum),
    /// A qualified key, or a numeric id read into the active milestone: by milestone, token, then
    /// code.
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

/// [`PhaseNum`] order when both parse; a parsable token comes first, and two unparsable ones
/// compare by digit runs without an integer parse.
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

/// Upstream `isSentinelPhaseId(x, 'bracket')`: a tagged id is a sentinel at milestone `0` or `999`,
/// an untagged one only with a leading `999` (a bare `0` is real).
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
    /// Declared ids and markers are read only for a custom project.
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
                let found = read_markers(&super::disk_status::archive_phases_root(&path, &name));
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

    /// For a consumer that holds no [`super::ProjectState`].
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
        let milestone = super::state_md::declared_milestone(planning_dir).unwrap_or_default();
        Self::build(config, roadmap.as_deref(), planning_dir, &milestone)
    }

    /// Bracket wins: a bracket project that also says `phase_naming: "custom"` is not custom.
    pub fn is_custom(&self) -> bool {
        self.config.naming == PhaseNaming::Custom && !self.is_bracket()
    }

    pub fn is_bracket(&self) -> bool {
        self.config.convention == PhaseIdConvention::Bracket
    }

    /// Whether ids are read under the milestone-prefixed convention, where `03-01` is
    /// a whole phase and `03-01-02` its plan 2.
    pub fn is_milestone_prefixed(&self) -> bool {
        self.config.convention == PhaseIdConvention::MilestonePrefixed
    }

    /// Display only: see [`display_for`].
    pub fn display_id(&self, id: &str) -> Option<String> {
        display_for(self.config.convention, id)
    }

    /// Whether a label draws `id` behind `P` (`P5`): not for a bracket display form or a non-legacy
    /// custom id (`AUTH`). Display only.
    pub fn is_numbered(&self, id: &str) -> bool {
        if self.is_bracket() {
            return self.display_id(id).is_none();
        }
        if self.is_custom() {
            return is_legacy_shaped(id);
        }
        true
    }

    /// `P` plus the id for a numbered phase, else the project's own form. Unescaped: callers escape
    /// it.
    pub fn phase_label(&self, id: &str) -> String {
        if self.is_numbered(id) {
            format!("P{id}")
        } else {
            self.display_id(id).unwrap_or_else(|| id.to_string())
        }
    }

    /// A qualified query as itself, a bare token qualified with the active milestone; folded and
    /// de-padded.
    pub fn bracket_query_key(&self, query: &str) -> Option<String> {
        self.resolve_bracket(query)
            .and_then(|resolved| bracket_key(&resolved))
    }

    /// The bare `PP[.SS]` of a query, for the migration window; a qualified one only when it names
    /// the active milestone.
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

    /// A qualified query padded canonically, or a bare token qualified with
    /// [`Self::active_milestone`].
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

    /// Upstream's `ids` set (`customIdentityIndex`), deduplicated exactly.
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

    /// `query` without a leading `{project_code}-`, compared case-insensitively (upstream
    /// `customPhaseQuery`).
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

    /// Stripped form first; the strip is case-sensitive, as upstream's `startsWith`.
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

    /// Longest first; the sort is stable, so equal lengths keep declared order (upstream
    /// `customIdentityIndex.prefixes`).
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

    /// A marker claims only a directory whose name carries its id; unmarked, the longest id
    /// prefixing the name wins. `None` outside custom naming.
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

    /// The declared spelling `query` names; `None` when ambiguous, path-unsafe or outside custom
    /// naming. A numeric query no heading declares stays `None`.
    /// Under bracket: the canonical qualified key.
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

    /// [`phase_key`], except that a custom id folds by [`custom_fold`] and a bracket id by
    /// [`bracket_key`].
    pub fn key(&self, id: &str) -> String {
        if self.is_bracket() {
            // The NUL prefix keeps any written id (`GSD.2-5`, malformed) from equaling a real
            // bracket key.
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

    /// `None` means no command may be launched: a custom id is spelled only within `[A-Za-z0-9._-]`
    /// and not `-`-led (no quoting is invented). A display form never reaches a command line.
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

    /// Headings, then archive markers, then `phases/` markers, sorted: a deterministic reading of
    /// upstream's unspecified readdir order.
    fn order_ids(&self) -> impl Iterator<Item = &str> {
        self.declared
            .iter()
            .chain(self.archive_marker_ids.iter())
            .chain(self.markers.values())
            .map(String::as_str)
    }

    /// Declared order applies only with a custom-shaped id or a marker.
    fn has_custom_order(&self) -> bool {
        self.is_custom()
            && (self.declared.iter().any(|id| is_custom_shaped(id))
                || !self.markers.is_empty()
                || !self.archive_marker_ids.is_empty())
    }

    fn position(&self, id: &str) -> Option<usize> {
        let fold = custom_fold(id);
        self.order_ids()
            .position(|candidate| custom_fold(candidate) == fold)
    }

    /// Port of upstream `comparePhaseNum`, a total preorder: declared custom order first, else
    /// [`PhaseNum`] order with non-numeric ids last. Bracket keys order by (milestone, phase,
    /// sub-phase).
    pub fn cmp(&self, a: &str, b: &str) -> Ordering {
        if self.is_bracket() {
            // One total order for every pair: mixing rules per pair would give a cycle (`GSD.01-05
            // < 09 < 12A < GSD.01-05`).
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

    /// A numeric id reads as a phase of the active milestone (the migration window); upstream's
    /// `localeCompare` gives no meaningful order.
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

    /// A custom id is never a sentinel; bracket projects use [`is_bracket_sentinel`].
    pub fn is_sentinel(&self, id: &str) -> bool {
        if self.is_bracket() {
            return is_bracket_sentinel(id);
        }
        if self.is_custom() && is_custom_shaped(id.trim()) {
            return false;
        }
        super::roadmap_md::is_sentinel_phase(id.trim())
    }

    /// The one directory-to-phase helper outside the state reader; `None` means the name carries no
    /// phase id. By convention: leading token, whole `M-NN`, custom owner or bracket key.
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

    /// The phase and plan a commit scope or plan id names (`05-01` is phase 5, plan 1). Abstains
    /// (`None`) when ambiguous or when the text is not exactly the id.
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

    /// Port of upstream `parsePhaseFromProse`. Custom: only an id [`Self::resolve`] finds;
    /// otherwise the numeric rule, qualified under bracket.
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

    /// `cmp` is one total order over a mixed list, so `sort_by` is sound.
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
        // `AUTH-2-01` is plan 1 of `AUTH-2`, never of `AUTH`.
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
