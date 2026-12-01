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
//! **Read-only.** Markers and config are only ever read. Nothing here writes a
//! GSD file, and no function runs `gsd-tools`.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;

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
    /// The scan mode the ROADMAP parsers read under.
    pub fn scan_mode(&self) -> ScanMode {
        ScanMode {
            convention: self.convention,
            custom: self.naming == PhaseNaming::Custom,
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
#[derive(Debug, Clone, Default, PartialEq)]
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

impl IdentityContext {
    /// Resolve the context for one snapshot. `roadmap` is ROADMAP.md's text
    /// (`None` when unreadable); `planning_dir` is the directory holding
    /// `phases/` and `milestones/`. Declared ids and markers are read only when
    /// the project is custom; `state_milestone` is carried for the bracket
    /// convention (40-02) and unused here.
    pub fn build(
        config: IdentityConfig,
        roadmap: Option<&str>,
        planning_dir: &Path,
        state_milestone: &str,
    ) -> Self {
        let _ = state_milestone;
        let mut ctx = IdentityContext {
            config,
            ..Default::default()
        };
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
    /// always; ROADMAP, STATE and the marker directories only for a custom
    /// project.
    pub fn load(planning_dir: &Path) -> Self {
        let config = super::phase_identity_config(planning_dir);
        if config.naming != PhaseNaming::Custom {
            return IdentityContext {
                config,
                ..Default::default()
            };
        }
        let roadmap = std::fs::read_to_string(planning_dir.join("ROADMAP.md")).ok();
        let milestone = std::fs::read_to_string(planning_dir.join("STATE.md"))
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
    pub fn is_custom(&self) -> bool {
        self.config.naming == PhaseNaming::Custom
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
    fn strip_code_prefix<'a>(&self, query: &'a str) -> &'a str {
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
    pub fn resolve(&self, query: &str) -> Option<String> {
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
    pub fn command_spelling(&self, id: &str) -> Option<String> {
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
    pub fn cmp(&self, a: &str, b: &str) -> Ordering {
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

    /// Whether `id` is a backlog sentinel. A legacy-shaped id follows the
    /// numeric rule (`0`, `999`, `999.x`, `M-0`), exactly as today; a custom id
    /// of a custom project is never a sentinel (D-06).
    pub fn is_sentinel(&self, id: &str) -> bool {
        if self.is_custom() && is_custom_shaped(id.trim()) {
            return false;
        }
        super::roadmap_md::is_sentinel_phase(id.trim())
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
    pub fn phase_from_prose(&self, text: &str) -> Option<String> {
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
}
